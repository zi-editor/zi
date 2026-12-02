//! nvim-treesitter's `get_indent` (`lua/nvim-treesitter/indent.lua` at revision
//! d3b72927d068ca6d30a7e2abf2eea660a14414a9), ported close to the Lua so upstream changes can be
//! followed: the same order of checks, 1-based `lnum`, and Lua's string and integer semantics
//! where they matter.
//!
//! nvim picks the smallest language tree around the line, skipping comment parsers, and starts
//! from the indent of an injected tree's first line. zi parses a single tree per buffer without
//! injections, so that is always the buffer's tree. The `root_start ~= 0` check is kept, as it
//! also holds for a buffer whose first token is not at its start.

use std::collections::{HashMap, HashSet};

use tree_sitter::{Node, Point, QueryCursor, StreamingIterator, Tree};
use zi_text::{AnyText, AnyTextSlice, Text};

use crate::query::{IndentCapture, IndentProperties, IndentQuery};

/// The indent `get_indent` gives a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreeIndent {
    /// Indent the line this many columns.
    Columns(usize),
    /// Keep the indent `autoindent` gave the line. nvim-treesitter returns -1 for this, and vim
    /// keeps the line's indent for any negative `indentexpr`.
    Auto,
}

impl TreeIndent {
    fn from_lua(indent: i64) -> Self {
        usize::try_from(indent).map_or(TreeIndent::Auto, TreeIndent::Columns)
    }
}

/// The buffer options `get_indent` reads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct IndentOptions {
    /// vim's `shiftwidth()`: the width of one indent level.
    pub(crate) shiftwidth: usize,
    /// vim's `tabstop`, which `indent()` measures tabs with.
    pub(crate) tabstop: usize,
}

/// The indent nvim-treesitter's `indentexpr` gives line `lnum` (1-based, as in vim), where
/// `tree` is the syntax tree of `text`.
pub(crate) fn get_indent(
    tree: &Tree,
    query: &IndentQuery,
    text: &dyn AnyText,
    lnum: i64,
    options: IndentOptions,
) -> TreeIndent {
    let lines = Lines { text, tabstop: options.tabstop };

    let root = tree.root_node();
    if !is_in_node_range(root, lnum - 1, 0) {
        // Not likely, but just in case...
        return TreeIndent::Columns(0);
    }

    let mut q = get_indents(query, root, text);
    let mut node: Option<Node<'_>>;
    if is_blank(&lines.getline(lnum)) {
        let prevlnum = lines.prevnonblank(lnum);
        let indentcols = lines.get_indentcols_at_line(prevlnum);
        let mut prevline = trim(&lines.getline(prevlnum)).to_vec();
        // The final position can be trailing spaces, which should not affect indentation
        node = get_last_node_at_line(root, prevlnum, indentcols + len(&prevline) - 1);
        if let Some(n) = node.filter(|n| n.kind().contains("comment")) {
            // The final node we capture of the previous line can be a comment node, which should
            // also be ignored. Unless the last line is an entire line of comment, ignore the
            // comment range and find the last node again.
            let first_node = lines.get_first_node_at_line(root, prevlnum, Some(indentcols));
            let scol = n.start_position().column as i64;
            if first_node.is_some_and(|first_node| first_node.id() != n.id()) {
                // In case the last captured node is a trailing comment node, re-trim the string
                prevline = trim(lua_sub(&prevline, 1, scol - indentcols)).to_vec();
                // Add back indent as indent of prevline was trimmed away
                let col = indentcols + len(&prevline) - 1;
                node = get_last_node_at_line(root, prevlnum, col);
            }
        }
        if node.is_some_and(|n| q.get(IndentCapture::End, n).is_some()) {
            node = lines.get_first_node_at_line(root, lnum, None);
        }
    } else {
        node = lines.get_first_node_at_line(root, lnum, None);
    }

    let indent_size = options.shiftwidth as i64;
    let mut indent = 0;
    let root_start = root.start_byte();
    if root_start != 0 {
        // injected tree
        indent = lines.indent(root.start_position().row as i64 + 1);
    }

    // tracks to ensure multiple indent levels are not applied for same line
    let mut is_processed_by_row = HashSet::<usize>::new();

    if node.is_some_and(|n| q.get(IndentCapture::Zero, n).is_some()) {
        return TreeIndent::Columns(0);
    }

    while let Some(n) = node {
        let starts_before_and_contains_line = || {
            (n.start_position().row as i64) < lnum - 1 && lnum - 1 <= n.end_position().row as i64
        };

        // do 'autoindent' if not marked as @indent
        if q.get(IndentCapture::Begin, n).is_none()
            && q.get(IndentCapture::Align, n).is_none()
            && q.get(IndentCapture::Auto, n).is_some()
            && starts_before_and_contains_line()
        {
            return TreeIndent::Auto;
        }

        // Do not indent if we are inside an @ignore block.
        // If a node spans from L1,C1 to L2,C2, we know that lines where L1 < line <= L2 would
        // have their indentations contained by the node.
        if q.get(IndentCapture::Begin, n).is_none()
            && q.get(IndentCapture::Ignore, n).is_some()
            && starts_before_and_contains_line()
        {
            return TreeIndent::Columns(0);
        }

        let (srow, erow) = (n.start_position().row, n.end_position().row);
        let on_line = srow as i64 == lnum - 1;

        let mut is_processed = false;

        if !is_processed_by_row.contains(&srow)
            && ((q.get(IndentCapture::Branch, n).is_some() && on_line)
                || (q.get(IndentCapture::Dedent, n).is_some() && !on_line))
        {
            indent -= indent_size;
            is_processed = true;
        }

        // do not indent for nodes that starts-and-ends on same line and starts on target line
        // (lnum)
        let should_process = !is_processed_by_row.contains(&srow);
        let mut is_in_err = false;
        if should_process {
            is_in_err = n.parent().is_some_and(|parent| parent.has_error());
        }
        if should_process
            && q.get(IndentCapture::Begin, n).is_some_and(|begin| {
                (srow != erow || is_in_err || begin.immediate)
                    && (!on_line || begin.start_at_same_line)
            })
        {
            indent += indent_size;
            is_processed = true;
        }

        if is_in_err && q.get(IndentCapture::Align, n).is_none() {
            // only when the node is in error, promote the first child's aligned indent to the
            // error node to work around ((ERROR "X" . (_)) @aligned_indent (#set! "delimiter"
            // "AB")) matching for all X, instead set do (ERROR "X" @aligned_indent (#set!
            // "delimiter" "AB") . (_)) and we will fish it out here.
            let mut cursor = n.walk();
            let aligned = n.children(&mut cursor).find_map(|c| q.get(IndentCapture::Align, c));
            if let Some(metadata) = aligned {
                q.insert(IndentCapture::Align, n, metadata);
            }
        }
        // do not indent for nodes that starts-and-ends on same line and starts on target line
        // (lnum)
        let align = q.get(IndentCapture::Align, n);
        if let Some(metadata) =
            align.filter(|_| should_process && (srow != erow || is_in_err) && !on_line)
        {
            let (o_delim_node, o_is_last_in_line) = match &metadata.open_delimiter {
                Some(delimiter) => lines.find_delimiter(n, delimiter),
                None => (Some(n), false),
            };
            let (c_delim_node, c_is_last_in_line) = match &metadata.close_delimiter {
                Some(delimiter) => lines.find_delimiter(n, delimiter),
                None => (Some(n), false),
            };
            let mut indent_is_absolute = false;

            if let Some(o_delim_node) = o_delim_node {
                let Point { row: o_srow, column: o_scol } = o_delim_node.start_position();
                let (o_srow, o_scol) = (o_srow as i64, o_scol as i64);
                let c_srow = c_delim_node.map(|c| c.start_position().row as i64);
                if o_is_last_in_line {
                    // hanging indent (previous line ended with starting delimiter)
                    // should be processed like indent
                    if should_process {
                        indent += indent_size;
                        if c_is_last_in_line {
                            // If current line is outside the range of a node marked with
                            // `@aligned_indent`, then its indent level shouldn't be affected by
                            // `@aligned_indent` node
                            if c_srow.is_some_and(|c_srow| c_srow < lnum - 1) {
                                indent = (indent - indent_size).max(0);
                            }
                        }
                    }
                } else {
                    // aligned indent
                    if c_is_last_in_line
                        && c_srow.is_some_and(|c_srow| o_srow != c_srow && c_srow < lnum - 1)
                    {
                        // If current line is outside the range of a node marked with
                        // `@aligned_indent`, then its indent level shouldn't be affected by
                        // `@aligned_indent` node
                        indent = (indent - indent_size).max(0);
                    } else {
                        indent = o_scol + metadata.increment.map_or(1, |inc| inc as i64);
                        indent_is_absolute = true;
                    }
                }
                // deal with the final line
                let mut avoid_last_matching_next = false;
                if c_srow.is_some_and(|c_srow| c_srow != o_srow && c_srow == lnum - 1) {
                    // delims end on current line, and are not open and closed same line.
                    // then this last line may need additional indent to avoid clashes
                    // with the next. `indent.avoid_last_matching_next` controls this behavior,
                    // for example this is needed for function parameters.
                    avoid_last_matching_next = metadata.avoid_last_matching_next;
                }
                if avoid_last_matching_next {
                    // last line must be indented more in cases where
                    // it would be same indent as next line (we determine this as one
                    // width more than the open indent to avoid confusing with any
                    // hanging indents)
                    if indent <= lines.indent(o_srow + 1) + indent_size {
                        indent += indent_size;
                    }
                }
                is_processed = true;
                if indent_is_absolute {
                    // don't allow further indenting by parent nodes, this is an absolute position
                    return TreeIndent::from_lua(indent);
                }
            }
        }

        if is_processed {
            is_processed_by_row.insert(srow);
        }

        node = n.parent();
    }

    TreeIndent::from_lua(indent)
}

/// nvim-treesitter's `q`: the properties of each node captured by each `@indent.*` capture.
struct Indents<'q> {
    map: HashMap<(IndentCapture, usize), &'q IndentProperties>,
}

impl<'q> Indents<'q> {
    fn get(&self, capture: IndentCapture, node: Node<'_>) -> Option<&'q IndentProperties> {
        self.map.get(&(capture, node.id())).copied()
    }

    fn insert(&mut self, capture: IndentCapture, node: Node<'_>, properties: &'q IndentProperties) {
        self.map.insert((capture, node.id()), properties);
    }
}

fn get_indents<'q>(query: &'q IndentQuery, root: Node<'_>, text: &dyn AnyText) -> Indents<'q> {
    let mut indents = Indents { map: HashMap::new() };
    let mut cursor = QueryCursor::new();
    // nvim's `iter_captures` default.
    cursor.set_match_limit(256);
    let mut captures = cursor.captures(query.query(), root, TextProvider(text));
    while let Some((m, idx)) = captures.next() {
        if !query.satisfies_predicates(m) {
            continue;
        }
        let capture = m.captures()[*idx];
        if let Some(name) = query.capture(capture.index) {
            indents.insert(name, capture.node, query.properties(m.pattern_index));
        }
    }
    indents
}

struct TextProvider<'a>(&'a dyn AnyText);

impl<'a> tree_sitter::TextProvider<&'a [u8]> for TextProvider<'a> {
    type I =
        std::iter::Map<Box<dyn DoubleEndedIterator<Item = &'a str> + 'a>, fn(&'a str) -> &'a [u8]>;

    fn text(&mut self, node: Node<'_>) -> Self::I {
        let slice: Box<dyn AnyTextSlice<'a> + 'a> = self.0.byte_slice(node.byte_range());
        slice.dyn_chunks().map(str::as_bytes)
    }
}

/// The buffer as the Lua sees it, through `getline`, `prevnonblank` and `indent`.
struct Lines<'a> {
    text: &'a dyn AnyText,
    tabstop: usize,
}

impl Lines<'_> {
    /// `getline`: the line's bytes, or nothing for a line outside the buffer.
    fn getline(&self, lnum: i64) -> Vec<u8> {
        usize::try_from(lnum - 1)
            .ok()
            .and_then(|idx| self.text.line(idx))
            .map_or_else(Vec::new, |line| line.to_string().into_bytes())
    }

    fn get_indentcols_at_line(&self, lnum: i64) -> i64 {
        self.getline(lnum).iter().take_while(|&&b| is_lua_space(b)).count() as i64
    }

    fn get_first_node_at_line<'t>(
        &self,
        root: Node<'t>,
        lnum: i64,
        col: Option<i64>,
    ) -> Option<Node<'t>> {
        let col = col.unwrap_or_else(|| self.get_indentcols_at_line(lnum));
        descendant_for_range(root, lnum - 1, col, lnum - 1, col + 1)
    }

    /// vim's `prevnonblank()`: the last line at or above `lnum` with more than spaces and tabs,
    /// or 0.
    fn prevnonblank(&self, lnum: i64) -> i64 {
        (1..=lnum)
            .rev()
            .find(|&lnum| self.getline(lnum).iter().any(|&b| !matches!(b, b' ' | b'\t')))
            .unwrap_or(0)
    }

    /// vim's `indent()`: the width of the line's indent, with tabs to the next `tabstop`.
    fn indent(&self, lnum: i64) -> i64 {
        let tabstop = self.tabstop.max(1);
        let width = self.getline(lnum).iter().take_while(|&&b| matches!(b, b' ' | b'\t')).fold(
            0,
            |width, &b| match b {
                b'\t' => width + tabstop - width % tabstop,
                _ => width + 1,
            },
        );
        width as i64
    }

    /// The first child of `node` of kind `delimiter`, and whether only whitespace and
    /// `delimiter`'s characters follow it on its line.
    fn find_delimiter<'t>(&self, node: Node<'t>, delimiter: &str) -> (Option<Node<'t>>, bool) {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() == delimiter {
                let linenr = child.start_position().row as i64;
                let line = self.getline(linenr + 1);
                let end_char = child.end_position().column as i64;
                // Lua's `gsub('[%s' .. escaped_delimiter .. ']*', '')` removes every whitespace
                // character and every character of the delimiter.
                let trimmed_after_delim = lua_sub(&line, end_char + 1, -1)
                    .iter()
                    .filter(|&&b| !is_lua_space(b) && !delimiter.as_bytes().contains(&b))
                    .count();
                return (Some(child), trimmed_after_delim == 0);
            }
        }
        (None, false)
    }
}

fn get_last_node_at_line(root: Node<'_>, lnum: i64, col: i64) -> Option<Node<'_>> {
    descendant_for_range(root, lnum - 1, col, lnum - 1, col + 1)
}

/// `node:descendant_for_range`. nvim casts the Lua integers to `uint32_t`, so a negative row or
/// column wraps around, as it does here.
fn descendant_for_range(
    node: Node<'_>,
    start_row: i64,
    start_col: i64,
    end_row: i64,
    end_col: i64,
) -> Option<Node<'_>> {
    let point = |row: i64, col: i64| Point::new(row as u32 as usize, col as u32 as usize);
    node.descendant_for_point_range(point(start_row, start_col), point(end_row, end_col))
}

/// `vim.treesitter.is_in_node_range`: whether the node contains `(line, col)..(line, col + 1)`.
fn is_in_node_range(node: Node<'_>, line: i64, col: i64) -> bool {
    let pos = |p: Point| (p.row as i64, p.column as i64);
    pos(node.start_position()) <= (line, col) && (line, col + 1) <= pos(node.end_position())
}

/// Lua's `%s`.
fn is_lua_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `line:find('^%s*$')`.
fn is_blank(line: &[u8]) -> bool {
    line.iter().all(|&b| is_lua_space(b))
}

/// `vim.trim`.
fn trim(s: &[u8]) -> &[u8] {
    let start = s.iter().position(|&b| !is_lua_space(b)).unwrap_or(s.len());
    let end = s.iter().rposition(|&b| !is_lua_space(b)).map_or(start, |end| end + 1);
    &s[start..end]
}

/// Lua's `#s`.
fn len(s: &[u8]) -> i64 {
    s.len() as i64
}

/// Lua's `s:sub(i, j)`: 1-based and inclusive, with negative indices counting from the end.
fn lua_sub(s: &[u8], i: i64, j: i64) -> &[u8] {
    let l = len(s);
    let posrelat = |pos: i64| if pos < 0 { l + pos + 1 } else { pos };
    let (start, end) = (posrelat(i).max(1), posrelat(j).min(l));
    if start <= end { &s[(start - 1) as usize..end as usize] } else { &[] }
}

#[cfg(test)]
mod tests {
    use super::{lua_sub, trim};

    #[test]
    fn lua_sub_matches_lua() {
        let s = b"abcde";
        assert_eq!(lua_sub(s, 1, 2), b"ab");
        assert_eq!(lua_sub(s, 1, 0), b"");
        assert_eq!(lua_sub(s, 1, -2), b"abcd");
        assert_eq!(lua_sub(s, 4, -1), b"de");
        assert_eq!(lua_sub(s, 6, -1), b"");
        assert_eq!(lua_sub(s, 0, 9), b"abcde");
    }

    #[test]
    fn trim_matches_vim_trim() {
        assert_eq!(trim(b"  a b \t"), b"a b");
        assert_eq!(trim(b" \t "), b"");
    }
}
