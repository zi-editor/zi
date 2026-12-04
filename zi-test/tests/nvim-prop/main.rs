use std::sync::OnceLock;

use tokio::sync::OnceCell;
use zi::buffer::IndentSettings;
use zi_nvim::{BufferOptions, CompareFlags, Fixture, Nvim, TestCase, spawn};

#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap())
}

// Use a single nvim instance for all tests (and by extension a tokio runtime) as spawning is slow.
async fn nvim(fixture: &Fixture) -> &'static Nvim {
    let size = fixture.size();
    static NVIM: OnceCell<zi_nvim::Nvim> = OnceCell::const_new();
    NVIM.get_or_init(|| spawn(size.width, size.height)).await
}

macro_rules! t {
    ( $text:expr, $inputs:tt, $name:ident) => {
        t!($text, $inputs, $name, ::zi_nvim::CompareFlags::empty());
    };
    ( $text:expr, $inputs:tt, $name:ident, $flags:expr) => {
        ::proptest::proptest! {
            #[test]
            fn $name(inputs in $inputs, text in $text) {
                // `:help cw`
                // stupid special case in neovim that I can't find a good workaround for.
                // Also don't want to implement it as it's not a good default behaviour.
                proptest::prop_assume!(!inputs.contains("cw") && !inputs.contains("cW"));

                // `cb` and `db` have some interesting (undocumented?) behaviour (repro with text="a\nb" input="wcb") where the first newline is not removed.
                // Not sure how to go about matching this behaviour so skip these cases for now
                proptest::prop_assume!(!inputs.contains("cb") && !inputs.contains("cB"));

                run(text, &inputs, $flags)
            }
        }
    };
}

// Too many annoying cases here for word motions :)
// Also the default behaviour is not great anyway so leave this for later.
// We probably want to implement something closer to vim-wordmotion by default
// t!(r"(?s)[ -~]*", "[wbjk]+", nvim_word_motions);

const I: &str = r"(?s)[A-z][ -~\n]*[A-z]";
const I_NO_TRAILING_SPACE: &str = r"(?s)[A-z][!-~\n]*[A-z]";

t!(I, "<ESC>", nvim_test);
t!(I, "[WBhjkl]+", nvim_token_motions);
t!(I, "(E|gE|[hjkl])+", nvim_token_end_motions);
t!(I, "(e|ge|[hjkl])+", nvim_word_end_motions);
t!(I, "([1-3]?(E|gE)|[dhjkl])+", nvim_delete_token_end);
t!(I, "([1-3]?(e|ge)|[dhjkl])+", nvim_delete_word_end);
// No `l`, `j`, `k` or `E` (zi-editor/zi-tracking#39), and no `c` (zi-editor/zi-tracking#40).
t!(I, "v([1-3]?(e|ge|gE)|h)+[yd]<ESC>", nvim_visual_word_end);
t!(I, "[dWBhjkl]+", nvim_delete_operator);
// t!(INPUT, "[cWBjk]+<ESC>", nvim_change_operator);
// TODO add hjkl motions to undo tests
t!(I, "d([uWB]|(<ESC>))+<ESC>", nvim_undo_delete_word);
t!(I, "([ucdWB]|(<ESC>))+<ESC>", nvim_undo);
t!(I, "[CDWBhjkl]", nvim_big_cd);
t!(I, "v[jk]+y", nvim_visual_yank);
t!(I, "v[jk]+d", nvim_visual_delete);
t!(I_NO_TRAILING_SPACE, "v[jk]+c<ESC>", nvim_visual_change);
t!(I, "V[jk]*d", nvim_visual_line_delete);
t!(I, "V[jk]*y", nvim_visual_line_yank);
t!(I_NO_TRAILING_SPACE, "V[jk]*c<ESC>", nvim_visual_line_change);

/// Opens lines in `lang` buffers made of `$lines`, comparing the tree-sitter indent with nvim
/// running nvim-treesitter's indentexpr.
macro_rules! indent {
    ($lang:literal, $indent:expr, $lines:literal, $name:ident) => {
        indent!($lang, $indent, $lines, r"([jk]|ox<ESC>|Ox<ESC>|A<CR>x<ESC>)+", $name);
    };
    ($lang:literal, $indent:expr, $lines:literal, $inputs:literal, $name:ident) => {
        ::proptest::proptest! {
            // Fewer cases than the default, to stay under nextest's local timeout.
            #![proptest_config(::proptest::prelude::ProptestConfig::with_cases(64))]
            #[test]
            fn $name(inputs in $inputs, text in $lines) {
                let options = BufferOptions {
                    file_type: Some(zi::FileType::from_name($lang)),
                    indent: $indent,
                    ..BufferOptions::default()
                };
                // A final newline would be an extra empty line to nvim.
                let text = text.strip_suffix('\n').unwrap_or(&text).to_owned();
                run_case(TestCase::new(text, inputs.as_str()).with_options(options), CompareFlags::empty())
            }
        }
    };
}

indent!(
    "rust",
    IndentSettings::Spaces(4),
    r"(fn f\(\) \{\n|    let x = 1;\n|\}\n|    if x \{\n|    g\(\n|        a,\n|    \);\n|    // c\n|    match x \{\n|        _ => \{\}\n){1,8}",
    nvim_indent_rust
);
indent!(
    "python",
    IndentSettings::Spaces(4),
    r"(def f\(\):\n|    x = 1\n|    return x\n|    if x:\n|        pass\n|    else:\n|x = g\(\n|    a,\n|\)\n|class C:\n){1,8}",
    nvim_indent_python
);
indent!(
    "c",
    IndentSettings::Spaces(4),
    r"(int f\(void\) \{\n|    int x = 1;\n|\}\n|    if \(x\)\n|        g\(\);\n|    switch \(x\) \{\n|    case 1:\n|    /\* c \*/\n|    g\(a,\n){1,8}",
    nvim_indent_c
);
indent!(
    "lua",
    IndentSettings::Spaces(2),
    r"(local function f\(\)\n|  local x = 1\n|end\n|  if x then\n|  else\n|local t = \{\n|  a = 1,\n|\}\n|  for i = 1, 2 do\n){1,8}",
    nvim_indent_lua
);
indent!(
    "go",
    IndentSettings::Tabs,
    r"(func f\(\) \{\n|\tx := 1\n|\}\n|\tif x \{\n|\tswitch x \{\n|\tcase 1:\n|\t\tg\(\)\n|\tg\(\n){1,8}",
    // No `j` or `k`: from a tab, vim's cursor keeps the tab's last column and zi's its first.
    r"(ox<ESC>|Ox<ESC>|A<CR>x<ESC>)+",
    nvim_indent_go
);
indent!(
    "javascript",
    IndentSettings::Spaces(2),
    r"(function f\(\) \{\n|  const x = 1;\n|\}\n|  if \(x\) \{\n|const o = \{\n|  a: 1,\n|\};\n|  g\(\n|  \]\);\n){1,8}",
    nvim_indent_javascript
);
indent!(
    "nix",
    IndentSettings::Spaces(2),
    r"(\{\n|  a = 1;\n|\}\n|let\n|in\n|  b = \{\n|  \};\n|\[\n|\]\n){1,8}",
    nvim_indent_nix
);

/// Useful to test a particular case
#[test]
fn scratch() {
    fn test(text: &str, inputs: &str) {
        run(text, inputs, CompareFlags::empty());
    }

    test("abcde", "Vy");
    test("abcde\nfghij", "vjd");
    test("first\nsecond\nthird", "Vjc<ESC>");
}

#[track_caller]
fn run(text: impl Into<String>, inputs: &str, flags: CompareFlags) {
    run_case(TestCase::new(text, inputs), flags);
}

#[track_caller]
fn run_case(case: TestCase, flags: CompareFlags) {
    rt().block_on(async move {
        let fixture = Fixture::new([case]);
        let nvim = nvim(&fixture).await;
        fixture.nvim_vs_zi_with(nvim, flags).await.unwrap();
    });
}
