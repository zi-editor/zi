//! Tests against the Wasm grammars in `ZI_GRAMMAR_DIR`.

use std::path::PathBuf;

use tree_sitter::wasmtime::Engine;
use tree_sitter::{Language, Parser, QueryCursor, StreamingIterator, Tree, WasmStore};

use crate::{IndentQuery, IndentQueryError};

fn grammar_dir() -> PathBuf {
    std::env::var_os("ZI_GRAMMAR_DIR")
        .expect("ZI_GRAMMAR_DIR must point at the grammar bundle (run the tests in `nix develop`)")
        .into()
}

/// A parser with `name`'s grammar, and the grammar.
fn parser(name: &str) -> (Parser, Language) {
    let path = grammar_dir().join(name).join("language.wasm");
    let wasm = std::fs::read(&path)
        .unwrap_or_else(|err| panic!("missing {name} grammar at {}: {err}", path.display()));
    let mut store = WasmStore::new(&Engine::default()).unwrap();
    let language = store.load_language(name, &wasm).unwrap();
    let mut parser = Parser::new();
    parser.set_wasm_store(store).unwrap();
    parser.set_language(&language).unwrap();
    (parser, language)
}

fn language(name: &str) -> Language {
    parser(name).1
}

fn parse(name: &str, text: &str) -> (Tree, Language) {
    let (mut parser, language) = parser(name);
    (parser.parse(text, None).unwrap(), language)
}

/// The text of each `@indent.begin`'s parent in the matches of `query` in `text` that satisfy its
/// predicates.
fn matched_parents(lang: &str, query: &str, text: &str) -> Vec<String> {
    let (tree, language) = parse(lang, text);
    let query = IndentQuery::new(&language, query).unwrap();
    let x = query.query().capture_index_for_name("indent.begin").unwrap();

    let mut cursor = QueryCursor::new();
    let mut matches = cursor
        .matches(query.query(), tree.root_node(), text.as_bytes())
        .filter(|m| query.satisfies_predicates(m));
    let mut parents = vec![];
    while let Some(m) = matches.next() {
        for node in m.nodes_for_capture_index(x) {
            let parent = node.parent().unwrap();
            parents.push(text[parent.byte_range()].to_owned());
        }
    }
    parents
}

#[test]
fn not_kind_eq() {
    let query = r#"((for_statement body: (_) @_body) @indent.begin (#not-kind-eq? @_body "compound_statement"))"#;
    assert_eq!(
        matched_parents("c", query, "void f() { for (;;) x++; for (;;) { x++; } }"),
        ["{ for (;;) x++; for (;;) { x++; } }"],
    );
}

#[test]
fn not_kind_eq_several_kinds() {
    let query = r#"((variable_declarator value: (_) @_value) @indent.begin
        (#not-kind-eq? @_value "arrow_function" "call_expression"))"#;
    assert_eq!(
        matched_parents("javascript", query, "let a = 1; let b = () => 1; let c = f();"),
        ["let a = 1;"],
    );
}

#[test]
fn not_has_parent() {
    let text = "function f(a) g(b) end local x = (c)";
    assert_eq!(
        matched_parents(
            "lua",
            r#"(")" @indent.begin (#not-has-parent? @indent.begin parameters))"#,
            text
        ),
        ["(b)", "(c)"],
    );
    assert_eq!(
        matched_parents(
            "lua",
            r#"(")" @indent.begin (#not-has-parent? @indent.begin parameters arguments))"#,
            text
        ),
        ["(c)"],
    );
}

#[test]
fn predicate_errors() {
    let language = language("lua");
    for (query, operator) in [
        ("((identifier) @indent.begin (#not-kind-eq? @indent.begin))", "not-kind-eq?"),
        (
            r#"((identifier) @indent.begin (#not-has-parent? "parameters" @indent.begin))"#,
            "not-has-parent?",
        ),
        (
            "((identifier) @indent.begin (#not-kind-eq? @indent.begin @indent.begin))",
            "not-kind-eq?",
        ),
    ] {
        match IndentQuery::new(&language, query) {
            Err(IndentQueryError::PredicateArgs { pattern: 0, operator: op }) => {
                assert_eq!(&*op, operator, "{query}");
            }
            res => panic!("expected an argument error for {query}, got {:?}", res.err()),
        }
    }

    match IndentQuery::new(
        &language,
        r#"((identifier) @indent.begin (#kind-eq? @indent.begin "identifier"))"#,
    ) {
        Err(IndentQueryError::UnknownPredicate { pattern: 0, operator }) => {
            assert_eq!(&*operator, "kind-eq?");
        }
        res => panic!("expected an unknown predicate error, got {:?}", res.err()),
    }
}

#[test]
fn capture_and_property_errors() {
    let language = language("lua");
    match IndentQuery::new(&language, "(identifier) @indent.bogus") {
        Err(IndentQueryError::UnknownCapture { name }) => assert_eq!(&*name, "indent.bogus"),
        res => panic!("expected an unknown capture error, got {:?}", res.err()),
    }
    for query in [
        "((identifier) @indent.align (#set! indent.open_delimiter))",
        r#"((identifier) @indent.align (#set! indent.increment "x"))"#,
    ] {
        match IndentQuery::new(&language, query) {
            Err(IndentQueryError::PropertyValue { pattern: 0, .. }) => {}
            res => panic!("expected a property error for {query}, got {:?}", res.err()),
        }
    }

    let query = r#"((identifier) @indent.align @_x
        (#set! indent.open_delimiter "(")
        (#set! indent.increment 2)
        (#set! indent.immediate)
        (#set! @indent.align indent.avoid_last_matching_next 1))"#;
    let query = IndentQuery::new(&language, query).unwrap();
    let properties = query.properties(0);
    assert_eq!(properties.open_delimiter.as_deref(), Some("("));
    assert_eq!(properties.increment, Some(2));
    assert!(properties.immediate);
    // nvim-treesitter reads only properties set on the match, not on a capture.
    assert!(!properties.avoid_last_matching_next);
}

/// Every indents.scm in the grammar bundle compiles against the bundle's grammar for its
/// language, predicates included.
#[test]
fn bundled_indent_queries_compile() {
    let mut compiled = vec![];
    let mut failed = vec![];
    for entry in std::fs::read_dir(grammar_dir()).unwrap() {
        let dir = entry.unwrap().path();
        let Ok(source) = std::fs::read_to_string(dir.join("indents.scm")) else { continue };
        let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
        match IndentQuery::new(&language(&name), &source) {
            Ok(_) => compiled.push(name),
            Err(err) => failed.push(format!("{name}: {err:?}")),
        }
    }
    compiled.sort();
    failed.sort();

    assert!(failed.is_empty(), "indent queries that don't compile:\n{}", failed.join("\n"));
    assert!(
        compiled.iter().any(|name| name == "rust"),
        "no rust/indents.scm in {}, run `just install-grammars` or set ZI_GRAMMAR_DIR",
        grammar_dir().display()
    );
}
