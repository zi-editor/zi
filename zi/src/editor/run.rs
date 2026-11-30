use std::any::Any;
use std::future::Future;
use std::ops::Deref;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use std::{fmt, io, mem};

use anyhow::anyhow;
use futures_util::stream::{self, FuturesUnordered};
use futures_util::{Stream, StreamExt};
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

const MAX_EVENTS_PER_FRAME: usize = 32;

enum Work {
    Input(io::Result<Event>),
    Redraw,
    Callback(Result<EditorCallback>),
    Request(Request),
    PluginExit(Result<Result<()>, tokio::task::JoinError>),
    Quit,
}

fn notifications(
    notify: impl Deref<Target = Notify>,
    work: impl Fn() -> Work,
) -> impl Stream<Item = Work> {
    stream::unfold(notify, move |notify| {
        let work = work();
        async move {
            notify.notified().await;
            Some((work, notify))
        }
    })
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

    #[doc(hidden)]
    pub async fn test_run(mut self, tasks: Tasks) -> io::Result<()> {
        self.run(futures_util::stream::empty(), tasks, ()).await
    }

    pub async fn run(
        &mut self,
        events: impl Stream<Item = io::Result<Event>> + Send,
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
        events: impl Stream<Item = io::Result<Event>> + Send,
        Tasks { requests, callbacks, notify_redraw }: Tasks,
        frontend: &mut impl Frontend,
    ) -> io::Result<()> {
        Self::subscribe_async_hooks().await;

        frontend.render(self)?;

        let plugin_manager_handles = self
            .plugin_managers
            .values()
            .cloned()
            .map(|m| tokio::spawn(m.start(self.client())))
            .collect::<FuturesUnordered<_>>();

        let mut work = stream::select_all([
            events.map(Work::Input).boxed(),
            notifications(notify_redraw, || Work::Redraw).boxed(),
            callbacks.buffer_unordered(128).map(Work::Callback).boxed(),
            requests.map(Work::Request).boxed(),
            plugin_manager_handles.map(Work::PluginExit).boxed(),
            notifications(Arc::clone(&self.notify_quit), || Work::Quit).boxed(),
        ])
        .ready_chunks(MAX_EVENTS_PER_FRAME);

        while let Some(batch) = work.next().await {
            for item in batch {
                match item {
                    Work::Input(event) => self.handle_input(event?),
                    Work::Redraw => tracing::trace!("redrawing due to request"),
                    Work::Callback(res) => self.handle_callback_result(res),
                    // If the receiver dropped then we just ignore the request.
                    Work::Request(req) => drop(req.tx.send((req.f)(self))),
                    Work::PluginExit(res) => self.handle_plugin_exit(res),
                    Work::Quit => return Ok(()),
                }

                if self.tree.is_empty() {
                    return Ok(());
                }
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
