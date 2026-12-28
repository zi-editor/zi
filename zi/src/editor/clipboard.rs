use std::env;
use std::fmt;
use std::io::{self, Write as _};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;

pub(super) enum Clipboard {
    System(arboard::Clipboard),
    /// tmux forwards the text to the terminal it runs in, which works without a display.
    Tmux,
    Unavailable(Arc<arboard::Error>),
}

#[derive(Debug)]
pub(super) enum ClipboardError {
    System(arboard::Error),
    Unavailable(Arc<arboard::Error>),
    TmuxIo(io::Error),
    TmuxFailed { status: ExitStatus, stderr: Box<str> },
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClipboardError::System(err) => err.fmt(f),
            ClipboardError::Unavailable(err) => err.fmt(f),
            ClipboardError::TmuxIo(err) => write!(f, "could not copy through tmux: {err}"),
            ClipboardError::TmuxFailed { status, stderr } => {
                write!(f, "could not copy through tmux: {status}: {stderr}")
            }
        }
    }
}

impl std::error::Error for ClipboardError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ClipboardError::System(err) => Some(err),
            ClipboardError::Unavailable(err) => Some(err),
            ClipboardError::TmuxIo(err) => Some(err),
            ClipboardError::TmuxFailed { .. } => None,
        }
    }
}

impl Clipboard {
    pub(super) fn new() -> Self {
        match arboard::Clipboard::new() {
            Ok(clipboard) => Clipboard::System(clipboard),
            Err(err) if env::var_os("TMUX").is_some_and(|tmux| !tmux.is_empty()) => {
                tracing::debug!(%err, "no system clipboard, copying through tmux");
                Clipboard::Tmux
            }
            Err(err) => Clipboard::Unavailable(Arc::new(err)),
        }
    }

    pub(super) fn set_text(&mut self, text: String) -> Result<(), ClipboardError> {
        match self {
            Clipboard::System(clipboard) => {
                clipboard.set_text(text).map_err(ClipboardError::System)
            }
            Clipboard::Tmux => tmux_load_buffer(&text),
            Clipboard::Unavailable(err) => Err(ClipboardError::Unavailable(Arc::clone(err))),
        }
    }
}

fn tmux_load_buffer(text: &str) -> Result<(), ClipboardError> {
    let mut child = Command::new("tmux")
        .args(["load-buffer", "-w", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ClipboardError::TmuxIo)?;
    let written = child.stdin.take().map_or(Ok(()), |mut stdin| stdin.write_all(text.as_bytes()));
    let output = child.wait_with_output().map_err(ClipboardError::TmuxIo)?;
    if !output.status.success() {
        return Err(ClipboardError::TmuxFailed {
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).trim().into(),
        });
    }
    written.map_err(ClipboardError::TmuxIo)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmux(socket: &std::path::Path, args: &[&str]) -> Vec<u8> {
        let output = Command::new("tmux")
            .args(["-f", "/dev/null", "-S"])
            .arg(socket)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        output.stdout
    }

    #[test]
    fn copies_through_tmux() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("tmux");
        tmux(&socket, &["new-session", "-d"]);
        env::set_var("TMUX", format!("{},0,0", socket.display()));

        let copied = Clipboard::Tmux.set_text("héllo\nworld\n".to_owned());
        let buffer = tmux(&socket, &["save-buffer", "-"]);
        tmux(&socket, &["kill-server"]);

        copied.unwrap();
        assert_eq!(String::from_utf8(buffer).unwrap(), "héllo\nworld\n");
    }

    #[test]
    fn reports_tmux_failure() {
        let dir = tempfile::tempdir().unwrap();
        env::set_var("TMUX", format!("{},0,0", dir.path().join("missing").display()));

        let err = Clipboard::Tmux.set_text("text".to_owned()).unwrap_err();
        assert!(matches!(err, ClipboardError::TmuxFailed { .. }), "{err:?}");
    }
}
