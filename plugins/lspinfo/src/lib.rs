//! `:lsp` shows the configured language services, whether they are running, and what they support.

use std::fmt::{self, Write as _};

use api::command::{self, Arity, Command, CommandError, CommandFlags};
use api::dependency;
use api::lifecycle::{self, InitializeResult};
use bindings::zi::api::editor::{self, Direction};
use bindings::zi::api::lsp::{
    self, Capabilities, LanguageService, PositionEncoding, ServerInfo, ServiceState, StartError,
};

use self::bindings::exports::zi::api;

struct Component;

#[allow(warnings)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../zi-wasm/wit/zi.wit",
        ownership: Borrowing { duplicate_if_necessary: true },
    });
}

impl command::Guest for Component {
    type Handler = CommandHandler;
}

struct CommandHandler;

impl command::GuestHandler for CommandHandler {
    fn new() -> Self {
        Self
    }

    fn exec(&self, cmd: String, _args: Vec<String>, _force: bool) -> Result<(), CommandError> {
        match cmd.as_str() {
            "lsp" => {
                let report = report().map_err(|err| CommandError::Message(err.to_string()))?;
                let buf = editor::create_buffer("[lsp]", &report);
                buf.set_readonly(true).expect("setting readonly can't fail");
                buf.set_buf_hidden(editor::BufHidden::Wipe);
                let view = editor::get_active_view().split(Direction::Up);
                view.set_buffer(&buf);
                Ok(())
            }
            _ => Err(CommandError::Message(format!("unexpected command: `{cmd}`"))),
        }
    }
}

fn report() -> Result<String, fmt::Error> {
    let services = lsp::get_services();
    let buffers = editor::get_buffers()
        .into_iter()
        .filter_map(|buf| Some((buf.get_filetype(), buf.get_file_path()?)))
        .collect::<Vec<_>>();

    let mut out = String::new();
    if services.is_empty() {
        writeln!(out, "No language services are configured.")?;
    }

    for service in &services {
        write_service(&mut out, service, &buffers)?;
        writeln!(out)?;
    }

    writeln!(
        out,
        "Language server stderr is logged at debug level under the `zi_lsp::stderr` target."
    )?;
    writeln!(out, "Enable it with ZI_LOG=zi_lsp=debug.")?;
    Ok(out)
}

fn write_service(
    out: &mut String,
    service: &LanguageService,
    buffers: &[(String, String)],
) -> fmt::Result {
    let state = match service.get_state() {
        ServiceState::Running => "running",
        ServiceState::Exited => "exited",
        ServiceState::Starting => "starting",
        ServiceState::Failed => "failed to start",
        ServiceState::NotStarted => "not started",
        ServiceState::Undefined => "not defined",
    };
    writeln!(out, "{}: {state}", service.get_id())?;

    if let Some(command) = service.get_command() {
        write!(out, "  command: {}", command.command)?;
        for arg in &command.args {
            write!(out, " {arg}")?;
        }
        writeln!(out)?;
    }

    match service.get_error() {
        Some(StartError::Spawn(err)) => writeln!(out, "  error: couldn't start: {err}")?,
        Some(StartError::Initialize(err)) => writeln!(out, "  error: initialize failed: {err}")?,
        Some(StartError::Timeout(ms)) => {
            writeln!(out, "  error: initialize timed out after {ms}ms")?;
        }
        None => {}
    }

    let filetypes = service.get_filetypes();
    writeln!(out, "  filetypes: {}", filetypes.join(" "))?;

    if let Some(ServerInfo { name, version }) = service.get_server_info() {
        match version {
            Some(version) => writeln!(out, "  server: {name} {version}")?,
            None => writeln!(out, "  server: {name}")?,
        }
    }

    if let Some(pid) = service.get_pid() {
        writeln!(out, "  pid: {pid}")?;
    }

    let Some(root) = service.get_root() else { return Ok(()) };
    writeln!(out, "  root: {root}")?;

    if let Some(encoding) = service.get_position_encoding() {
        let encoding = match encoding {
            PositionEncoding::Utf8 => "utf-8",
            PositionEncoding::Utf16 => "utf-16",
        };
        writeln!(out, "  position encoding: {encoding}")?;
    }

    if let Some(capabilities) = service.get_capabilities() {
        let capabilities = [
            (Capabilities::DEFINITION, "definition"),
            (Capabilities::DECLARATION, "declaration"),
            (Capabilities::IMPLEMENTATION, "implementation"),
            (Capabilities::TYPE_DEFINITION, "type definition"),
            (Capabilities::REFERENCES, "references"),
            (Capabilities::COMPLETION, "completion"),
            (Capabilities::DIAGNOSTICS, "diagnostics"),
            (Capabilities::SEMANTIC_TOKENS, "semantic tokens"),
            (Capabilities::FORMATTING, "formatting"),
        ]
        .into_iter()
        .filter(|&(flag, _)| capabilities.contains(flag))
        .map(|(_, name)| name)
        .collect::<Vec<_>>();
        writeln!(out, "  capabilities: {}", capabilities.join(", "))?;
    }

    writeln!(out, "  buffers:")?;
    for (_, path) in buffers.iter().filter(|(ft, _)| filetypes.contains(ft)) {
        writeln!(out, "    {path}")?;
    }

    Ok(())
}

impl lifecycle::Guest for Component {
    fn initialize() -> InitializeResult {
        InitializeResult {
            commands: vec![Command {
                name: "lsp".into(),
                arity: Arity { min: 0, max: 0 },
                opts: CommandFlags::empty(),
            }],
        }
    }

    fn shutdown() {}
}

impl dependency::Guest for Component {
    fn get_name() -> String {
        "lspinfo".into()
    }

    fn dependencies() -> Vec<String> {
        vec![]
    }
}

bindings::export!(Component with_types_in bindings);
