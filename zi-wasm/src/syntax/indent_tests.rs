use streaming_iterator::StreamingIterator;
use zi::tree_sitter::{Language, QueryCursor};
use zi::{FileType, IndentQuery, IndentQueryError, dirs};

use super::{PARSER, load_language};

fn language(name: &str) -> Language {
    let path = dirs::grammar().join(name).join("language.wasm");
    let wasm = std::fs::read(&path).unwrap_or_else(|err| {
        panic!("missing {name} grammar at {}: {err}, set ZI_GRAMMAR_DIR", path.display())
    });
    load_language(FileType::from_name(name), &wasm).unwrap()
}

/// The text of each `@x`'s parent in the matches of `query` in `text` that satisfy its
/// predicates.
fn matched_parents(lang: &str, query: &str, text: &str) -> Vec<String> {
    let language = language(lang);
    let query = IndentQuery::new(&language, query).unwrap();
    let tree = PARSER.with(|parser| {
        let mut parser = parser.borrow_mut();
        parser.set_language(&language).unwrap();
        parser.parse(text, None).unwrap()
    });
    let x = query.query().capture_index_for_name("x").unwrap();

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
    let query =
        r#"((for_statement body: (_) @_body) @x (#not-kind-eq? @_body "compound_statement"))"#;
    assert_eq!(
        matched_parents("c", query, "void f() { for (;;) x++; for (;;) { x++; } }"),
        ["{ for (;;) x++; for (;;) { x++; } }"],
    );
}

#[test]
fn not_kind_eq_several_kinds() {
    let query = r#"((variable_declarator value: (_) @_value) @x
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
        matched_parents("lua", r#"(")" @x (#not-has-parent? @x parameters))"#, text),
        ["(b)", "(c)"],
    );
    assert_eq!(
        matched_parents("lua", r#"(")" @x (#not-has-parent? @x parameters arguments))"#, text),
        ["(c)"],
    );
}

#[test]
fn predicate_errors() {
    let language = language("lua");
    for (query, operator) in [
        ("((identifier) @x (#not-kind-eq? @x))", "not-kind-eq?"),
        (r#"((identifier) @x (#not-has-parent? "parameters" @x))"#, "not-has-parent?"),
        ("((identifier) @x (#not-kind-eq? @x @x))", "not-kind-eq?"),
    ] {
        match IndentQuery::new(&language, query) {
            Err(IndentQueryError::PredicateArgs { pattern: 0, operator: op }) => {
                assert_eq!(&*op, operator, "{query}");
            }
            res => panic!("expected an argument error for {query}, got {:?}", res.err()),
        }
    }

    match IndentQuery::new(&language, r#"((identifier) @x (#kind-eq? @x "identifier"))"#) {
        Err(IndentQueryError::UnknownPredicate { pattern: 0, operator }) => {
            assert_eq!(&*operator, "kind-eq?");
        }
        res => panic!("expected an unknown predicate error, got {:?}", res.err()),
    }
}

/// Every indents.scm in the grammar bundle compiles against the bundle's grammar for its
/// language, predicates included.
#[test]
fn bundled_indent_queries_compile() {
    let mut compiled = vec![];
    let mut failed = vec![];
    for entry in std::fs::read_dir(dirs::grammar()).unwrap() {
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
        dirs::grammar().display()
    );
}
