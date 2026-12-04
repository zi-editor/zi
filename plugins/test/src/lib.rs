use api::command::{self, Arity, Command, CommandError, CommandFlags};
use api::dependency;
use api::lifecycle::{self, InitializeResult};
use bindings::zi::api::editor::*;
use bindings::zi::api::{language, lsp};

use self::bindings::exports::zi::api;

struct Component;

#[allow(warnings)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../zi-wasm/wit/zi.wit",
        additional_derives: [PartialEq, Eq],
        ownership: Borrowing { duplicate_if_necessary: true },
    });
}

impl bindings::exports::zi::api::command::Guest for Component {
    type Handler = CommandHandler;
}

struct CommandHandler;

impl command::GuestHandler for CommandHandler {
    fn new() -> Self {
        Self
    }

    fn exec(&self, cmd: String, _args: Vec<String>, _force: bool) -> Result<(), CommandError> {
        match cmd.as_str() {
            "foo" => Ok(()),
            "stale-view" => {
                use_closed_view();
                Ok(())
            }
            "readonly-without-edit-support" => {
                clear_readonly_without_edit_support();
                Ok(())
            }
            "scratch" => {
                open_scratch();
                Ok(())
            }
            _ => Err(CommandError::Message(format!("unexpected command: `{cmd}`"))),
        }
    }
}

impl lifecycle::Guest for Component {
    fn initialize() -> InitializeResult {
        test_cursor();
        test_insert_delete_undo_redo();
        test_buffer_apis();
        test_view_scroll_align_focus();
        test_mode();
        test_languages();
        test_filetypes();
        test_create_buffer();

        InitializeResult {
            commands: vec![
                Command {
                    name: "foo".into(),
                    arity: Arity { min: 0, max: 1 },
                    opts: CommandFlags::RANGE,
                },
                Command {
                    name: "stale-view".into(),
                    arity: Arity { min: 0, max: 0 },
                    opts: CommandFlags::empty(),
                },
                Command {
                    name: "readonly-without-edit-support".into(),
                    arity: Arity { min: 0, max: 0 },
                    opts: CommandFlags::empty(),
                },
                Command {
                    name: "scratch".into(),
                    arity: Arity { min: 0, max: 0 },
                    opts: CommandFlags::empty(),
                },
            ],
        }
    }

    fn shutdown() {}
}

fn test_cursor() {
    let view = get_active_view();
    assert_eq!(view.get_cursor(), Point { line: 0, byte_col: 0 });
    view.set_cursor(Point { line: 0, byte_col: 1 });
    assert_eq!(view.get_cursor(), Point { line: 0, byte_col: 0 });
    insert("abc").unwrap();
    view.set_cursor(Point { line: 0, byte_col: 1 });
    assert_eq!(view.get_cursor(), Point { line: 0, byte_col: 1 });
}

fn test_insert_delete_undo_redo() {
    let view = get_active_view();
    view.set_cursor(Point { line: 0, byte_col: 0 });

    view.insert("hello").unwrap();

    let buf = view.get_buffer();
    assert!(buf.len_lines() >= 1);

    view.set_cursor(Point { line: 0, byte_col: 4 });
    view.delete_char().unwrap();

    let undone = view.undo().unwrap();
    assert!(undone);

    let redone = view.redo().unwrap();
    assert!(redone);
}

fn test_buffer_apis() {
    let view = get_active_view();
    let buf = view.get_buffer();

    let _path = buf.get_file_path();

    let flags = buf.get_flags();
    assert!(flags.contains(BufferFlags::DIRTY));

    let lines = buf.len_lines();
    assert!(lines >= 1);
}

fn test_create_buffer() {
    let buf = create_buffer("[created]", "one\ntwo\n");
    assert!(buf.exists());
    assert_eq!(buf.get_file_path(), None);
    assert_eq!(buf.len_lines(), 2);

    assert_eq!(buf.set_readonly(false), Ok(()));
    assert_eq!(buf.set_readonly(true), Ok(()));
    buf.set_buf_hidden(BufHidden::Wipe);
}

fn clear_readonly_without_edit_support() {
    open_file_explorer(".");
    let buf = get_active_view().get_buffer();
    assert_eq!(buf.set_readonly(true), Ok(()));
    assert!(buf.set_readonly(false).is_err(), "the explorer's text doesn't support edits");
}

fn use_closed_view() {
    let view = get_active_view();
    view.inspect();
    let buf = view.get_buffer();
    assert!(view.exists());
    assert!(buf.exists());

    view.close();
    assert!(!view.exists());
    assert!(!buf.exists());

    view.get_cursor();
}

fn test_view_scroll_align_focus() {
    let view = get_active_view();
    view.scroll_by(Direction::Down, 1);
    view.scroll_by(Direction::Up, 1);
    view.align(VerticalAlignment::Center);
    view.align(VerticalAlignment::Top);
    view.align(VerticalAlignment::Bottom);
    view.focus();
}

fn test_mode() {
    assert_eq!(get_mode(), Mode::Normal);
    set_mode(Mode::Insert);
    assert_eq!(get_mode(), Mode::Insert);
    set_mode(Mode::Normal);
    assert_eq!(get_mode(), Mode::Normal);
}

fn test_languages() {
    assert_eq!(
        language::add("rust", &["test-ls"]),
        Err("language server `test-ls` for language `rust` is not defined".into())
    );
    lsp::add_server("test-ls", lsp::ServerParam { command: "test-ls", args: &["--stdio"] });
    assert_eq!(
        language::add("rust", &["test-ls", "test-ls"]),
        Err("language server `test-ls` is listed more than once for language `rust`".into())
    );
    language::add("rust", &["test-ls"]).unwrap();

    let [service] = &lsp::get_services()[..] else { panic!("expected one language service") };
    assert_eq!(service.get_id(), "test-ls");
    assert_eq!(service.get_state(), lsp::ServiceState::NotStarted);
    assert_eq!(service.get_error(), None);
    assert_eq!(
        service.get_command(),
        Some(lsp::ServerResult { command: "test-ls".into(), args: vec!["--stdio".into()] })
    );
    assert_eq!(service.get_filetypes(), ["rust"]);
    assert_eq!(service.get_server_info(), None);
    assert_eq!(service.get_pid(), None);
    assert_eq!(service.get_root(), None);
    assert_eq!(service.get_position_encoding(), None);
    assert_eq!(service.get_capabilities(), None);
}

fn test_filetypes() {
    assert_eq!(
        language::add_filetype("zitest", &["zt", "d.zt"], &[], &[]),
        Err(language::FiletypeError::InvalidExtension("d.zt".into()))
    );
    assert_eq!(
        language::add_filetype("zitest", &["zt"], &["dir/Ztfile"], &[]),
        Err(language::FiletypeError::InvalidFilename("dir/Ztfile".into()))
    );
    assert_eq!(
        language::add_filetype("zitest", &["zt"], &[], &[""]),
        Err(language::FiletypeError::InvalidPattern(language::InvalidPattern {
            pattern: String::new(),
            reason: None,
        }))
    );
    let Err(language::FiletypeError::InvalidPattern(language::InvalidPattern {
        pattern,
        reason: Some(_),
    })) = language::add_filetype("zitest", &["zt"], &[], &["zt["])
    else {
        panic!("an unclosed `[` should be rejected with a reason");
    };
    assert_eq!(pattern, "zt[");
    language::add_filetype("zitest", &["zt", ".zu"], &["Ztfile"], &["Ztfile.*"]).unwrap();
}

fn open_scratch() {
    let view = get_active_view();
    let original = view.get_buffer().get_file_path();
    let buffers = get_buffers().len();

    let buf = create_buffer("[scratch]", "three\nfour\n");
    buf.set_buf_hidden(BufHidden::Wipe);
    assert_eq!(buf.get_file_path(), None, "a scratch buffer is not backed by a file");
    assert_eq!(buf.get_filetype(), "text");
    assert_eq!(buf.len_lines(), 2);
    assert_eq!(get_buffers().len(), buffers + 1);

    let split = view.split(Direction::Up);
    split.set_buffer(&buf);
    assert_eq!(get_active_view().get_buffer().len_lines(), 2);
    assert_eq!(view.get_buffer().get_file_path(), original);

    split.close();
    assert!(!buf.exists(), "a scratch buffer is removed once no view shows it");
}

impl dependency::Guest for Component {
    fn get_name() -> String {
        "test".into()
    }

    fn dependencies() -> Vec<String> {
        vec![]
    }
}

bindings::export!(Component with_types_in bindings);
