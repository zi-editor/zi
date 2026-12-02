use std::error::Error;
use std::fmt;

use tree_sitter::{
    Language, Node, Query, QueryError, QueryMatch, QueryPredicateArg, QueryProperty,
};

/// A tree-sitter indent query (nvim-treesitter's `indents.scm`) with its general predicates
/// parsed. tree-sitter checks `#eq?`, `#match?` and `#any-of?` itself while matching; filter
/// matches through `IndentQuery::satisfies_predicates` for the rest.
pub struct IndentQuery {
    query: Query,
    /// The general predicates of each pattern, by pattern index.
    predicates: Box<[Box<[Predicate]>]>,
    /// What each capture is, by capture index, or `None` for the `_` captures predicates use.
    captures: Box<[Option<IndentCapture>]>,
    /// The `#set!` properties of each pattern, by pattern index.
    properties: Box<[IndentProperties]>,
}

/// The captures of an indent query, nvim-treesitter's `@indent.*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum IndentCapture {
    Auto,
    Begin,
    End,
    Dedent,
    Branch,
    Ignore,
    Align,
    Zero,
}

impl IndentCapture {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "indent.auto" => IndentCapture::Auto,
            "indent.begin" => IndentCapture::Begin,
            "indent.end" => IndentCapture::End,
            "indent.dedent" => IndentCapture::Dedent,
            "indent.branch" => IndentCapture::Branch,
            "indent.ignore" => IndentCapture::Ignore,
            "indent.align" => IndentCapture::Align,
            "indent.zero" => IndentCapture::Zero,
            _ => return None,
        })
    }
}

/// The `(#set! indent.* ...)` properties of a pattern that `get_indent` reads. nvim reads a
/// property without a value as `true`, so the flags only need the key.
#[derive(Debug, Default)]
pub(crate) struct IndentProperties {
    pub(crate) immediate: bool,
    pub(crate) start_at_same_line: bool,
    pub(crate) open_delimiter: Option<Box<str>>,
    pub(crate) close_delimiter: Option<Box<str>>,
    pub(crate) avoid_last_matching_next: bool,
    pub(crate) increment: Option<isize>,
}

/// A general predicate from an indent query, with nvim's semantics.
#[derive(Debug)]
enum Predicate {
    /// `(#not-kind-eq? @capture kind...)`: not every node captured is one of `kinds`.
    NotKindEq { capture: u32, kinds: Box<[Box<str>]> },
    /// `(#not-has-parent? @capture kind...)`: no node captured has a parent of one of `kinds`.
    NotHasParent { capture: u32, kinds: Box<[Box<str>]> },
}

#[derive(Debug)]
pub enum IndentQueryError {
    Query(QueryError),
    UnknownPredicate {
        pattern: usize,
        operator: Box<str>,
    },
    /// The predicate takes a capture and then one or more node kinds.
    PredicateArgs {
        pattern: usize,
        operator: Box<str>,
    },
    /// A capture that isn't one of the `@indent.*` captures and doesn't start with `_`.
    UnknownCapture {
        name: Box<str>,
    },
    /// A `#set!` property that needs a value (a delimiter, or a number for `indent.increment`)
    /// lacks one or has one that doesn't parse.
    PropertyValue {
        pattern: usize,
        key: Box<str>,
    },
}

impl fmt::Display for IndentQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IndentQueryError::Query(_) => write!(f, "invalid indent query"),
            IndentQueryError::UnknownPredicate { pattern, operator } => {
                write!(f, "unknown predicate #{operator} in pattern {pattern}")
            }
            IndentQueryError::PredicateArgs { pattern, operator } => write!(
                f,
                "#{operator} in pattern {pattern} takes a capture and one or more node kinds"
            ),
            IndentQueryError::UnknownCapture { name } => write!(f, "unknown capture @{name}"),
            IndentQueryError::PropertyValue { pattern, key } => {
                write!(f, "missing or invalid value for #set! {key} in pattern {pattern}")
            }
        }
    }
}

impl Error for IndentQueryError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            IndentQueryError::Query(err) => Some(err),
            IndentQueryError::UnknownPredicate { .. }
            | IndentQueryError::PredicateArgs { .. }
            | IndentQueryError::UnknownCapture { .. }
            | IndentQueryError::PropertyValue { .. } => None,
        }
    }
}

impl From<QueryError> for IndentQueryError {
    fn from(err: QueryError) -> Self {
        IndentQueryError::Query(err)
    }
}

impl IndentQuery {
    pub fn new(language: &Language, source: &str) -> Result<Self, IndentQueryError> {
        let query = Query::new(language, source)?;
        let predicates = (0..query.pattern_count())
            .map(|pattern| {
                query
                    .general_predicates(pattern)
                    .iter()
                    .map(|predicate| {
                        Predicate::parse(pattern, &predicate.operator, &predicate.args)
                    })
                    .collect::<Result<Box<[_]>, _>>()
            })
            .collect::<Result<_, _>>()?;
        let captures = query
            .capture_names()
            .iter()
            .map(|name| match IndentCapture::from_name(name) {
                Some(capture) => Ok(Some(capture)),
                None if name.starts_with('_') => Ok(None),
                None => Err(IndentQueryError::UnknownCapture { name: (*name).into() }),
            })
            .collect::<Result<_, _>>()?;
        let properties = (0..query.pattern_count())
            .map(|pattern| IndentProperties::parse(pattern, query.property_settings(pattern)))
            .collect::<Result<_, _>>()?;
        Ok(Self { query, predicates, captures, properties })
    }

    /// What the capture with index `index` is, or `None` for a `_` capture.
    pub(crate) fn capture(&self, index: u32) -> Option<IndentCapture> {
        self.captures[index as usize]
    }

    /// The `#set!` properties of the pattern with index `pattern`.
    pub(crate) fn properties(&self, pattern: usize) -> &IndentProperties {
        &self.properties[pattern]
    }

    pub(crate) fn query(&self) -> &Query {
        &self.query
    }

    /// Whether the match satisfies its pattern's general predicates.
    pub(crate) fn satisfies_predicates(&self, m: &QueryMatch<'_, '_>) -> bool {
        self.predicates[m.pattern_index].iter().all(|predicate| predicate.holds(m))
    }
}

impl IndentProperties {
    /// Properties set on a capture (`(#set! @capture key value)`) are not ones nvim-treesitter
    /// reads, nor are keys other than its own; later settings of a key win, as in nvim.
    fn parse(pattern: usize, settings: &[QueryProperty]) -> Result<Self, IndentQueryError> {
        let mut properties = IndentProperties::default();
        for setting in settings.iter().filter(|setting| setting.capture_id.is_none()) {
            let value = || {
                setting.value.clone().ok_or_else(|| IndentQueryError::PropertyValue {
                    pattern,
                    key: setting.key.clone(),
                })
            };
            match &*setting.key {
                "indent.immediate" => properties.immediate = true,
                "indent.start_at_same_line" => properties.start_at_same_line = true,
                "indent.avoid_last_matching_next" => properties.avoid_last_matching_next = true,
                "indent.open_delimiter" => properties.open_delimiter = Some(value()?),
                "indent.close_delimiter" => properties.close_delimiter = Some(value()?),
                "indent.increment" => {
                    let increment = value()?.parse().map_err(|_| {
                        IndentQueryError::PropertyValue { pattern, key: setting.key.clone() }
                    })?;
                    properties.increment = Some(increment);
                }
                _ => {}
            }
        }
        Ok(properties)
    }
}

impl Predicate {
    fn parse(
        pattern: usize,
        operator: &str,
        args: &[QueryPredicateArg],
    ) -> Result<Self, IndentQueryError> {
        let make: fn(u32, Box<[Box<str>]>) -> Self = match operator {
            "not-kind-eq?" => |capture, kinds| Predicate::NotKindEq { capture, kinds },
            "not-has-parent?" => |capture, kinds| Predicate::NotHasParent { capture, kinds },
            _ => {
                return Err(IndentQueryError::UnknownPredicate {
                    pattern,
                    operator: operator.into(),
                });
            }
        };
        let args_error = || IndentQueryError::PredicateArgs { pattern, operator: operator.into() };
        let [QueryPredicateArg::Capture(capture), kinds @ ..] = args else {
            return Err(args_error());
        };
        if kinds.is_empty() {
            return Err(args_error());
        }
        let kinds = kinds
            .iter()
            .map(|arg| match arg {
                QueryPredicateArg::String(kind) => Ok(kind.clone()),
                QueryPredicateArg::Capture(_) => Err(args_error()),
            })
            .collect::<Result<_, _>>()?;
        Ok(make(*capture, kinds))
    }

    // nvim's `kind-eq?` and `has-parent?` hold when nothing is captured, so their `not-`
    // forms don't.
    fn holds(&self, m: &QueryMatch<'_, '_>) -> bool {
        let is_one_of =
            |kinds: &[Box<str>], node: Node<'_>| kinds.iter().any(|kind| **kind == *node.kind());
        match self {
            Predicate::NotKindEq { capture, kinds } => {
                m.nodes_for_capture_index(*capture).any(|node| !is_one_of(kinds, node))
            }
            Predicate::NotHasParent { capture, kinds } => {
                let mut nodes = m.nodes_for_capture_index(*capture).peekable();
                nodes.peek().is_some()
                    && nodes
                        .all(|node| !node.parent().is_some_and(|parent| is_one_of(kinds, parent)))
            }
        }
    }
}
