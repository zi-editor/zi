use std::any::Any;
use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use std::{fmt, io, mem};

use anyhow::anyhow;
use futures_util::stream::FuturesUnordered;
use futures_util::{Stream, StreamExt};
use tokio::select;
use tokio::sync::mpsc::{Receiver, Sender, UnboundedReceiver, UnboundedSender};
use tokio::sync::{Notify, oneshot};
use zi_input::Event;

use super::Frontend;
use crate::{Editor, Error, Result};

pub(crate) type EditorCallback = Box<dyn FnOnce(&mut Editor) -> Result<(), Error> + Send>;

type CallbackFuture = Pin<Box<dyn Future<Output = Result<EditorCallback, Error>> + Send>>;

pub(super) type CallbacksSender = UnboundedSender<CallbackFuture>;

// Adaptor for tokio's channel to be a futures Stream
pub(super) struct ChannelStream<T>(pub(super) Receiver<T>);

impl<T> Stream for ChannelStream<T> {
    type Item = T;

    #[inline]
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

// Adaptor for tokio's unbounded channel to be a futures Stream
pub(super) struct UnboundedChannelStream<T>(pub(super) UnboundedReceiver<T>);

impl<T> Stream for UnboundedChannelStream<T> {
    type Item = T;

    #[inline]
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

pub(super) struct Request {
    #[expect(clippy::type_complexity, reason = "spelled out once, here")]
    f: Box<dyn FnOnce(&mut Editor) -> Box<dyn Any + Send> + Send>,
    tx: oneshot::Sender<Box<dyn Any + Send>>,
}

/// An async client to the editor.
#[derive(Clone)]
pub struct Client {
    requests_tx: Sender<Request>,
    callbacks_tx: CallbacksSender,
    notify_quit: Arc<Notify>,
}

impl Client {
    pub async fn with<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Editor) -> T + Send + 'static,
    ) -> T {
        let (tx, rx) = oneshot::channel();
        self.requests_tx
            .send(Request { tx, f: Box::new(|editor| Box::new(f(editor))) })
            .await
            .expect("request receiver should be alive");
        *rx.await.expect("server did not send response").downcast().unwrap()
    }

    pub async fn spawn(
        &self,
        desc: &'static str,
        fut: impl Future<Output = Result<()>> + Send + 'static,
    ) {
        self.with(move |editor| editor.spawn(desc, fut)).await;
    }

    pub fn quit(&self) {
        self.notify_quit.notify_one();
    }

    /// Send a callback to the editor to be executed.
    /// This is a sync operation with the limitation that we can't return a value.
    pub fn send(&self, f: impl FnOnce(&mut Editor) -> Result<()> + Send + 'static) {
        // no description needed as `ready()` will never timeout
        callback(&self.callbacks_tx, "", std::future::ready(Ok(())), |editor, ()| f(editor));
    }
}

pub struct Tasks {
    pub(super) requests: ChannelStream<Request>,
    pub(super) callbacks: UnboundedChannelStream<CallbackFuture>,
    pub(super) notify_redraw: &'static Notify,
}

fn callback<R: Send + 'static>(
    tx: &CallbacksSender,
    desc: impl fmt::Display + Send + 'static,
    fut: impl Future<Output = Result<R, Error>> + Send + 'static,
    f: impl FnOnce(&mut Editor, R) -> Result<(), Error> + Send + 'static,
) {
    callback_with_timeout(tx, desc, Duration::from_secs(3), fut, f);
}

pub(super) fn callback_with_timeout<R: Send + 'static>(
    tx: &CallbacksSender,
    desc: impl fmt::Display + Send + 'static,
    timeout: Duration,
    fut: impl Future<Output = Result<R, Error>> + Send + 'static,
    f: impl FnOnce(&mut Editor, R) -> Result<(), Error> + Send + 'static,
) {
    tx.send(Box::pin(async move {
        let res = tokio::time::timeout(timeout, fut).await.map_err(
            |_: tokio::time::error::Elapsed| anyhow!("{desc} timed out after {timeout:?}"),
        )??;

        Ok(Box::new(move |editor: &mut Editor| f(editor, res))
            as Box<dyn FnOnce(&mut Editor) -> Result<(), Error> + Send>)
    }))
    .expect("send failed");
}

impl Editor {
    pub fn client(&self) -> Client {
        Client {
            requests_tx: self.requests_tx.clone(),
            callbacks_tx: self.callbacks_tx.clone(),
            notify_quit: Arc::clone(&self.notify_quit),
        }
    }

    async fn shutdown(&mut self) {
        const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

        let shutdowns = mem::take(&mut self.active_language_services).into_iter().map(
            |(service_id, mut server)| async move {
                match tokio::time::timeout(SHUTDOWN_TIMEOUT, server.shutdown()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        tracing::error!(%service_id, error = &*err, "language server shutdown failed");
                    }
                    Err(_) => tracing::warn!(%service_id, "language server shutdown timed out"),
                }

                if let Err(err) = server.wait().await {
                    tracing::error!(%service_id, error = &*err, "language server wait failed");
                }
            },
        );

        futures_util::future::join_all(shutdowns).await;
    }

    fn should_quit(&self) -> bool {
        if self.tree.is_empty() {
            self.notify_quit.notify_one();
            return true;
        }

        false
    }

    #[doc(hidden)]
    pub async fn test_run(mut self, tasks: Tasks) -> io::Result<()> {
        self.run(futures_util::stream::empty(), tasks, ()).await
    }

    pub async fn run(
        &mut self,
        events: impl Stream<Item = io::Result<Event>>,
        tasks: Tasks,
        mut frontend: impl Frontend,
    ) -> io::Result<()> {
        let res = self.event_loop(events, tasks, &mut frontend).await;
        frontend.stop();
        self.shutdown().await;
        res
    }

    async fn event_loop(
        &mut self,
        events: impl Stream<Item = io::Result<Event>>,
        Tasks { requests, callbacks, notify_redraw }: Tasks,
        frontend: &mut impl Frontend,
    ) -> io::Result<()> {
        Self::subscribe_async_hooks().await;

        frontend.render(self)?;

        let mut plugin_manager_handles = self
            .plugin_managers
            .values()
            .cloned()
            .map(|m| tokio::spawn(m.start(self.client())))
            .collect::<FuturesUnordered<_>>()
            .fuse();

        let mut requests = pin!(requests.fuse().peekable());
        let mut callbacks = pin!(callbacks.buffer_unordered(128).peekable());

        let mut events = pin!(events);
        loop {
            select! {
                biased;
                Some(event) = events.next() => self.handle_input(event?),
                () = notify_redraw.notified() => tracing::trace!("redrawing due to request"),
                result = callbacks.select_next_some() => self.handle_callback_result(result),
                req = requests.select_next_some() => {
                    // If the receiver dropped then we just ignore the request.
                    let _ = req.tx.send((req.f)(self));
                },
                Some(result) = plugin_manager_handles.next() => self.handle_plugin_exit(result),
                // Put the quit case last to ensure we handle all events first
                () = self.notify_quit.notified() => break,
            }

            // Don't immediately break here as we want to finish handling any events first
            if self.should_quit() {
                // TODO if we don't break here some assertions fail
                break;
            }

            frontend.render(self)?;
        }

        Ok(())
    }

    fn handle_callback_result(&mut self, result: Result<EditorCallback>) {
        match result {
            Ok(callback) => {
                if let Err(err) = callback(self) {
                    tracing::error!(error = &*err, "task callback failed");
                    self.set_error(err);
                }
            }
            Err(err) => {
                tracing::error!(error = &*err, "task failed");
                self.set_error(err);
            }
        }
    }

    fn handle_plugin_exit(&mut self, result: Result<Result<()>, tokio::task::JoinError>) {
        match result {
            Ok(Ok(())) => (),
            Ok(Err(err)) => {
                tracing::error!(error = &*err, "plugin manager failed");
                self.set_error(err);
            }
            Err(err) => {
                tracing::error!(error = &err as &dyn std::error::Error, "plugin manager died");
                self.set_error(err);
            }
        }
    }

    pub(crate) fn spawn(
        &self,
        desc: impl fmt::Display + Send + 'static,
        fut: impl Future<Output = Result<(), Error>> + Send + 'static,
    ) {
        self.callback(desc, fut, |_, ()| Ok(()));
    }

    pub(crate) fn callback<R: Send + 'static>(
        &self,
        desc: impl fmt::Display + Send + 'static,
        fut: impl Future<Output = Result<R, Error>> + Send + 'static,
        f: impl FnOnce(&mut Editor, R) -> Result<(), Error> + Send + 'static,
    ) {
        callback(&self.callbacks_tx, desc, fut, f);
    }
}
