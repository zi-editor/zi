use std::fs::File;
use std::future::Future;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use asciicast::Asciicast;
use tui::backend::CrosstermBackend;
use tui::{DynFrame as _, Rect, Terminal, TerminalOptions, ToTui as _, Viewport};
use zi::OpenFlags;

#[tokio::test]
async fn it_works() -> zi::Result<()> {
    snapshot("empty", |_| async { Ok(()) }).await?;

    snapshot_path("numbers", "tests/zi-term/testdata/numbers.txt").await?;
    Ok(())
}

#[tokio::test]
async fn buffer_search() -> zi::Result<()> {
    snapshot("buffer search", |client| async move {
        client
            .with(move |editor| editor.open("tests/zi-term/testdata/main.rs", OpenFlags::empty()))
            .await?
            .await?;
        client.with(|editor| editor.input("/use").unwrap()).await;

        Ok(())
    })
    .await
}

#[tokio::test]
async fn syntax_highlight() -> anyhow::Result<()> {
    snapshot_path("go", "tests/zi-term/testdata/main.go").await?;
    snapshot_path("rust", "tests/zi-term/testdata/main.rs").await?;
    snapshot_path("multiline highlight", "tests/zi-term/testdata/multiline-highlight.rs").await?;
    snapshot_path("multiline highlight 2", "tests/zi-term/testdata/multiline-highlight-2.rs")
        .await?;

    Ok(())
}

#[test]
fn bundled_grammars_load() -> anyhow::Result<()> {
    use zi::Backend as _;

    let mut backend = zi_wasm::WasmBackend::default();
    let file_types = zi::FileTypes::default();
    let mut failures = Vec::new();
    for (filename, expected) in [
        (".bashrc", "bash"),
        ("App.cs", "c_sharp"),
        ("CMakeLists.txt", "cmake"),
        ("main.hpp", "cpp"),
        ("style.css", "css"),
        ("main.dart", "dart"),
        ("changes.patch", "diff"),
        ("Dockerfile.dev", "dockerfile"),
        ("app.exs", "elixir"),
        ("program.fsx", "fsharp"),
        ("schema.graphql", "graphql"),
        ("build.gradle", "groovy"),
        ("Main.hs", "haskell"),
        ("index.html", "html"),
        ("settings.ini", "ini"),
        ("Main.java", "java"),
        ("main.jsx", "javascript"),
        ("build.kts", "kotlin"),
        ("init.lua", "lua"),
        ("Makefile", "make"),
        ("README.md", "markdown"),
        ("main.m", "objc"),
        ("main.ml", "ocaml"),
        ("main.pl", "perl"),
        ("index.php", "php"),
        ("setup.ps1", "powershell"),
        ("schema.proto", "proto"),
        ("main.R", "r"),
        ("Gemfile", "ruby"),
        ("Main.scala", "scala"),
        ("query.sql", "sql"),
        ("App.svelte", "svelte"),
        ("main.swift", "swift"),
        ("App.tsx", "tsx"),
        ("App.vue", "vue"),
        ("config.xml", "xml"),
        ("main.zig", "zig"),
    ] {
        let file_type = file_types.detect(Path::new(filename));
        if file_type.as_str() != expected {
            failures.push(format!("{filename}: detected {file_type}, expected {expected}"));
            continue;
        }
        match backend.new_syntax(file_type) {
            Ok(Some(_)) => {}
            Ok(None) => failures.push(format!("{filename}: no bundled grammar for {file_type}")),
            Err(error) => failures.push(format!("{filename}: {error}")),
        }
    }

    anyhow::ensure!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// The last matching pattern wins, as in nvim, so each bundled query has to have its general
/// patterns before its specific ones.
#[tokio::test]
async fn bundled_highlights() -> anyhow::Result<()> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bundled-highlights");
    std::fs::create_dir_all(&dir)?;

    let mut failures = Vec::new();
    for (filename, text, expected) in [
        (
            "main.c",
            "int add(int a) { return sub(a); }",
            &[("add", "function"), ("sub", "function")],
        ),
        (
            "main.cpp",
            "int add(int a) { return sub(a); }",
            &[("add", "function"), ("sub", "function")],
        ),
        (
            "App.cs",
            "class Foo { int Add(int a) { return Sub(a); } }",
            &[("Foo", "type"), ("Add", "function")],
        ),
        ("a.css", "p { --gap: 1; color: red; }", &[("--gap", "variable"), ("color", "property")]),
        (
            "a.exs",
            "defmodule M do def add(a), do: sub(a) end",
            &[("defmodule", "keyword"), ("add", "function")],
        ),
        ("main.go", "func add(a T) { L: sub(a.b) }", &[("add", "function"), ("L", "label")]),
        ("main.go", "func add(a T) { sub(a.b) }", &[("sub", "function"), ("b)", "property")]),
        ("Main.hs", "add x = sub x", &[("add", "function"), ("sub", "function")]),
        (
            "Main.java",
            "class Foo { int add(int a) { return sub(a); } }",
            &[("add", "function"), ("sub", "function")],
        ),
        (
            "main.js",
            "function add(a) { return sub(`x${a}`) }",
            &[("add", "function"), ("a}", "variable")],
        ),
        (
            "init.lua",
            "local function add(a) return sub(a) end",
            &[("add", "function"), ("sub", "function")],
        ),
        ("main.ml", "let add x y = sub x y", &[("add", "function"), ("sub", "function")]),
        (
            "main.m",
            "int add(int a) { return sub(a); }",
            &[("add", "function"), ("sub", "function")],
        ),
        ("a.nix", "{ add = a: sub a; }", &[("add", "function"), ("sub", "function")]),
        (
            "main.py",
            "def add(a): return sub(len(a))",
            &[("add", "function"), ("len", "function.builtin")],
        ),
        ("main.R", "add <- function(a) { sub(a) }", &[("add", "function"), ("sub", "function")]),
        ("main.rb", "def add(a) = sub(a)", &[("add", "function"), ("sub", "function")]),
        ("main.rs", "fn add(a: T) { sub(a) }", &[("add", "function"), ("sub", "function")]),
        ("a.swift", "func add(a: Int) { sub(a) }", &[("add", "function"), ("sub", "function")]),
        (
            "a.tsx",
            "function add(a: T) { return sub(a) }",
            &[("add", "function"), ("sub", "function")],
        ),
        ("a.yaml", "key: value", &[("key", "property"), ("value", "string")]),
        ("a.zig", "fn add(a: T) void { sub(a); }", &[("add", "function"), ("sub", "function")]),
    ] {
        let path = dir.join(filename);
        std::fs::write(&path, text)?;
        for &(word, highlight) in expected {
            let (actual, expected) = drawn_and_theme_color(path.clone(), word, highlight).await?;
            if actual != expected {
                failures.push(format!("{filename}: `{word}` is not drawn as {highlight}: {text}"));
            }
        }
    }

    anyhow::ensure!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// The color that the first `word` in the file is drawn in, and that of `highlight` in the theme.
async fn drawn_and_theme_color(
    path: PathBuf,
    word: &'static str,
    highlight: &'static str,
) -> anyhow::Result<(tui::Color, tui::Color)> {
    let size = (100, 10);
    let (mut editor, tasks) = zi::Editor::new(zi_wasm::WasmBackend::default(), size);
    let client = editor.client();
    tokio::spawn(async move {
        editor.run(futures_util::stream::empty(), tasks, ()).await.unwrap();
    });
    client.with(move |editor| editor.open(path, OpenFlags::empty())).await?.await?;
    client
        .with(move |editor| {
            let mut frame = tui::TestFrame::new(size.0, size.1);
            editor.render(&mut frame);
            let cells = &frame.buffer_mut().content()[..usize::from(size.0)];
            let line = cells.iter().map(tui::Cell::symbol).collect::<String>();
            let column = line.find(word).ok_or_else(|| anyhow::anyhow!("no {word} in {line}"))?;
            let theme = zi::Theme::default();
            let style = theme.highlight_id_by_name(highlight).style(&theme).unwrap();
            Ok((cells[column].fg, style.to_tui().fg.unwrap()))
        })
        .await
}

#[tokio::test]
async fn scroll() -> anyhow::Result<()> {
    snapshot("scroll text", |client| async move {
        client
            .with(|editor| editor.open("tests/zi-term/testdata/numbers.txt", OpenFlags::empty()))
            .await?
            .await?;
        client.with(|editor| editor.scroll_by(zi::Active, zi::Direction::Down, 50)).await;
        Ok(())
    })
    .await?;

    // The above doesn't test highlighting works with scroll
    snapshot("scroll rust minimal", |client| async move {
        client
            .with(|editor| editor.open("tests/zi-term/testdata/minimal.rs", OpenFlags::empty()))
            .await?
            .await?;
        client.with(|editor| editor.scroll_by(zi::Active, zi::Direction::Down, 1)).await;
        Ok(())
    })
    .await?;

    snapshot("scroll go", |client| async move {
        client
            .with(|editor| editor.open("tests/zi-term/testdata/main.go", OpenFlags::empty()))
            .await?
            .await?;

        client.with(|editor| editor.scroll_by(zi::Active, zi::Direction::Down, 9)).await;

        Ok(())
    })
    .await?;

    Ok(())
}

async fn snapshot_path(name: &'static str, path: impl AsRef<Path>) -> anyhow::Result<()> {
    let path = path.as_ref().to_path_buf();
    snapshot(name, |client| async move {
        client.with(move |editor| editor.open(path, OpenFlags::empty())).await?.await?;
        Ok(())
    })
    .await
}

async fn snapshot<Fut>(name: &'static str, f: impl FnOnce(zi::Client) -> Fut) -> anyhow::Result<()>
where
    Fut: Future<Output = zi::Result<()>>,
{
    for lang in ["rust", "go"] {
        let dir = zi::dirs::grammar().join(lang);
        anyhow::ensure!(
            dir.join("language.wasm").exists() && dir.join("highlights.scm").exists(),
            "missing {lang} tree-sitter grammar in {}, run `just build-grammars` and `just install-grammars` or set ZI_GRAMMAR_DIR",
            dir.display()
        );
    }

    let (width, height) = (150, 32);
    let (mut editor, tasks) = zi::Editor::new(zi_wasm::WasmBackend::default(), (width, height));

    let client = editor.client();
    tokio::spawn(async move {
        editor.run(futures_util::stream::empty(), tasks, ()).await.unwrap();
    });
    f(client.clone()).await?;

    let bytes = client
        .with(move |editor| {
            let mut bytes = vec![];
            let mut term = Terminal::with_options(
                CrosstermBackend::new(&mut bytes),
                TerminalOptions { viewport: Viewport::Fixed(Rect::new(0, 0, width, height)) },
            )?;
            term.draw(|f| editor.render(f)).unwrap();
            drop(term);
            Ok::<_, zi::Error>(bytes)
        })
        .await?;

    let name = name.replace(|c: char| c.is_whitespace(), "-");
    let dir = PathBuf::from("tests/zi-term/asciicasts");

    let cast = Asciicast::new(
        width,
        height,
        [
            asciicast::Event {
                kind: asciicast::EventKind::Output(normalize_paths(
                    &String::from_utf8(bytes).unwrap(),
                )),
                time_us: 0,
            },
            asciicast::Event { kind: asciicast::EventKind::Output(String::from("\n")), time_us: 1 },
        ],
    );

    let path = dir.join(format!("{name}.cast"));

    if std::env::var("UPDATE_EXPECT").is_ok() {
        cast.write_to(File::create(&path)?)?;
    } else {
        anyhow::ensure!(
            path.exists(),
            "missing snapshot {}, rerun with UPDATE_EXPECT=1 to create it",
            path.display()
        );
        let existing = Asciicast::read_from(BufReader::new(File::open(&path)?))?;
        assert_eq!(existing, cast);
    }

    Ok(())
}

fn normalize_paths(output: &str) -> String {
    const PLACEHOLDER: &str = "<zi-term>/";
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).canonicalize().unwrap();
    let dir = format!("{}/", dir.display());
    assert!(dir.len() >= PLACEHOLDER.len());

    let mut normalized = String::with_capacity(output.len());
    let mut rest = output;
    while let Some(i) = rest.find(&dir) {
        normalized.push_str(&rest[..i]);
        normalized.push_str(PLACEHOLDER);
        rest = &rest[i + dir.len()..];
        let end = rest.find(' ').unwrap_or(rest.len());
        normalized.push_str(&rest[..end]);
        normalized.push_str(&" ".repeat(dir.len() - PLACEHOLDER.len()));
        rest = &rest[end..];
    }
    normalized.push_str(rest);
    normalized
}
