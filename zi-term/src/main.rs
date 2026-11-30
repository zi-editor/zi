use std::backtrace::Backtrace;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::OnceLock;
use std::sync::mpsc::Receiver;

use clap::Parser;
use crossterm::event::EventStream;
use futures_util::StreamExt;
use tokio::sync::Notify;
use tracing_subscriber::EnvFilter;
use tui::Terminal;
use tui::backend::CrosstermBackend;
use zi::input::Event;

const ZI_LOG: &str = "ZI_LOG";

static PANICKED: Notify = Notify::const_new();
static EXIT_CODE: OnceLock<u8> = OnceLock::new();

#[derive(Parser)]
struct Opts {
    #[clap(long)]
    log: Option<PathBuf>,
    path: Option<PathBuf>,
    #[clap(long)]
    readonly: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    let opts = Opts::parse();
    init_logging(opts.log)?;

    let stdout = io::stdout().lock();
    let term = Terminal::new(CrosstermBackend::new(stdout))?;
    let size = term.size()?;
    let (mut editor, tasks) =
        zi::Editor::new(zi_wasm::WasmBackend::default(), (size.width, size.height));

    let plugins = zi_wasm::PluginManager::default();
    let plugins_initialized = plugins.initialized();
    assert!(editor.register_plugin_manager(plugins).is_none());

    let init_path = zi::dirs::config().join("init.zi");
    if init_path.exists() {
        for cmd in std::fs::read_to_string(init_path)?.parse::<zi::Commands>()? {
            editor.execute(cmd)?;
        }
    }

    let signal = exit_signal()?;
    let panic_rx = install_panic_hook();
    tokio::spawn(quit_on_exit_request(editor.client(), signal));

    let mut app = zi_term::App::new(term, panic_rx)?;
    app.enter()?;

    let events = EventStream::new()
        .filter_map(|ev| async { ev.map(|ev| Event::try_from(ev).ok()).transpose() });

    let mut flags = zi::OpenFlags::SPAWN_LANGUAGE_SERVICES;
    if opts.readonly {
        flags.insert(zi::OpenFlags::READONLY);
    }
    let client = editor.client();
    tokio::spawn(async move {
        plugins_initialized.await;
        match opts.path {
            Some(path) => open(client, path, flags).await,
            None => Ok(()),
        }
    });

    tokio::task::yield_now().await;

    app.run(&mut editor, events, tasks).await?;

    Ok(ExitCode::from(EXIT_CODE.get().copied().unwrap_or(0)))
}

fn init_logging(log: Option<PathBuf>) -> io::Result<()> {
    let log = match log {
        Some(log) => log,
        None if std::env::var(ZI_LOG).is_ok() => {
            let state = zi::dirs::state();
            std::fs::create_dir_all(&state)?;
            state.join("zi.log")
        }
        None => return Ok(()),
    };

    let file = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    tracing_subscriber::fmt()
        .with_writer(file)
        .with_ansi(false)
        .with_env_filter(EnvFilter::from_env(ZI_LOG))
        .init();
    Ok(())
}

#[cfg(unix)]
fn exit_signal() -> io::Result<impl Future<Output = u8>> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => 143,
            _ = hangup.recv() => 129,
        }
    })
}

#[cfg(not(unix))]
fn exit_signal() -> io::Result<impl Future<Output = u8>> {
    Ok(std::future::pending())
}

fn install_panic_hook() -> Receiver<(String, Backtrace)> {
    let (panic_tx, panic_rx) = std::sync::mpsc::sync_channel(1);
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::sync::mpsc::TrySendError;

        match panic_tx.try_send((info.to_string(), Backtrace::capture())) {
            Ok(()) => PANICKED.notify_one(),
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => previous_hook(info),
        }
    }));
    panic_rx
}

async fn quit_on_exit_request(client: zi::Client, signal: impl Future<Output = u8>) {
    let code = tokio::select! {
        () = PANICKED.notified() => 101,
        code = signal => code,
    };
    _ = EXIT_CODE.set(code);
    client.quit().await;
}

async fn open(client: zi::Client, path: PathBuf, flags: zi::OpenFlags) -> zi::Result<()> {
    if path.is_dir() {
        std::env::set_current_dir(&path)?;
        client.with(|editor| editor.open_file_explorer(".")).await;
        return Ok(());
    }

    client.with(move |editor| editor.open(path, flags)).await?.await?;
    Ok(())
}
