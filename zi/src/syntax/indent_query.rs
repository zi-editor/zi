use std::error::Error;
use std::fmt;

use tree_sitter::{Language, Node, Query, QueryError, QueryMatch, QueryPredicateArg};

/// A tree-sitter indent query (nvim-treesitter's `indents.scm`) with its general predicates
/// parsed. tree-sitter checks `#eq?`, `#match?` and `#any-of?` itself while matching; filter
/// matches through [`IndentQuery::satisfies_predicates`] for the rest.
pub struct IndentQuery {
    query: Query,
    /// The general predicates of each pattern, by pattern index.
    predicates: Box<[Box<[Predicate]>]>,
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
        }
    }
}

impl Error for IndentQueryError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            IndentQueryError::Query(err) => Some(err),
            IndentQueryError::UnknownPredicate { .. } | IndentQueryError::PredicateArgs { .. } => {
                None
            }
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
        Ok(Self { query, predicates })
    }

    pub fn query(&self) -> &Query {
        &self.query
    }

    /// Whether the match satisfies its pattern's general predicates.
    pub fn satisfies_predicates(&self, m: &QueryMatch<'_, '_>) -> bool {
        self.predicates[m.pattern_index].iter().all(|predicate| predicate.holds(m))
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
