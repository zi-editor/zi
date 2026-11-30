use std::any::Any;
use std::future::Future;
use std::sync::Arc;

use tokio::sync::mpsc::Sender;
use tokio::sync::{Notify, oneshot};

use super::event_loop::{CallbacksSender, callback};
use crate::{Editor, Result};

pub(super) struct Request {
    #[expect(clippy::type_complexity, reason = "spelled out once, here")]
    pub(super) f: Box<dyn FnOnce(&mut Editor) -> Box<dyn Any + Send> + Send>,
    pub(super) tx: oneshot::Sender<Box<dyn Any + Send>>,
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

impl Editor {
    pub fn client(&self) -> Client {
        Client {
            requests_tx: self.requests_tx.clone(),
            callbacks_tx: self.callbacks_tx.clone(),
            notify_quit: Arc::clone(&self.notify_quit),
        }
    }
}
