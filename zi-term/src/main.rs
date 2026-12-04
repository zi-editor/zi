use std::backtrace::Backtrace;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::OnceLock;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use clap::Parser;
use crossterm::event::EventStream;
use futures_util::StreamExt;
use tokio::sync::Notify;
use tracing::Level;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::time::Uptime;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer as _};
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
    /// Write how long each startup step took to this file.
    #[clap(long)]
    startuptime: Option<PathBuf>,
    path: Option<PathBuf>,
    #[clap(long)]
    readonly: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    let start = Instant::now();
    let opts = Opts::parse();
    init_logging(start, opts.log, opts.startuptime)?;
    tracing::info!(target: zi::STARTUP_TARGET, "starting");

    let stdout = io::stdout().lock();
    let term = Terminal::new(CrosstermBackend::new(stdout))?;
    let size = term.size()?;
    let (mut editor, tasks) =
        zi::Editor::new(zi_wasm::WasmBackend::default(), (size.width, size.height));
    tracing::debug!(target: zi::STARTUP_TARGET, "created editor");

    assert!(editor.register_plugin_manager(zi_wasm::PluginManager::default()).is_none());

    let init_path = zi::dirs::config().join("init.zi");
    if init_path.exists() {
        for cmd in std::fs::read_to_string(init_path)?.parse::<zi::Commands>()? {
            editor.execute(cmd)?;
        }
        tracing::debug!(target: zi::STARTUP_TARGET, "ran init.zi");
    }

    let signal = exit_signal()?;
    let panic_rx = install_panic_hook();
    tokio::spawn(quit_on_exit_request(editor.client(), signal));

    let mut app = zi_term::App::new(term, panic_rx)?;
    app.enter()?;

    let events = EventStream::new()
        .filter_map(|ev| async { ev.map(|ev| Event::try_from(ev).ok()).transpose() });

    let mut flags = zi::OpenFlags::LANGUAGE_SERVICES;
    if opts.readonly {
        flags.insert(zi::OpenFlags::READONLY);
    }
    let client = editor.client();
    let start_view = editor.view(zi::Active).id();
    if let Some(path) = opts.path {
        tokio::spawn(async move {
            let res = open(client, start_view, path, flags).await;
            tracing::info!(target: zi::STARTUP_TARGET, "opened startup path");
            res
        });
    }

    tokio::task::yield_now().await;

    app.run(&mut editor, events, tasks).await?;

    Ok(ExitCode::from(EXIT_CODE.get().copied().unwrap_or(0)))
}

fn init_logging(
    start: Instant,
    log: Option<PathBuf>,
    startuptime: Option<PathBuf>,
) -> io::Result<()> {
    let log = match log {
        Some(log) => Some(log),
        None if std::env::var(ZI_LOG).is_ok() => {
            let state = zi::dirs::state();
            std::fs::create_dir_all(&state)?;
            Some(state.join("zi.log"))
        }
        None => None,
    };

    let log = match log {
        Some(log) => {
            let file = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
            let layer = tracing_subscriber::fmt::layer().with_writer(file).with_ansi(false);
            Some(layer.with_filter(EnvFilter::from_env(ZI_LOG)))
        }
        None => None,
    };

    let startuptime = match startuptime {
        Some(path) => {
            let layer = tracing_subscriber::fmt::layer()
                .with_writer(std::fs::File::create(path)?)
                .with_timer(Uptime::from(start))
                .with_ansi(false)
                .with_level(false)
                .with_target(false);
            Some(layer.with_filter(Targets::new().with_target(zi::STARTUP_TARGET, Level::TRACE)))
        }
        None => None,
    };

    tracing_subscriber::registry().with(log).with(startuptime).init();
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
    client.quit();
}

async fn open(
    client: zi::Client,
    view: zi::ViewId,
    path: PathBuf,
    flags: zi::OpenFlags,
) -> zi::Result<()> {
    if path.is_dir() {
        std::env::set_current_dir(&path)?;
        client.with(move |editor| editor.open_file_explorer_in(target(editor, view), ".")).await;
        return Ok(());
    }

    let buf = client
        .with(move |editor| editor.open(path, flags | zi::OpenFlags::BACKGROUND))
        .await?
        .await?;
    client.with(move |editor| editor.set_buffer(target(editor, view), buf)).await;
    Ok(())
}

fn target(editor: &zi::Editor, view: zi::ViewId) -> zi::ViewId {
    if editor.has_view(view) { view } else { editor.view(zi::Active).id() }
}
