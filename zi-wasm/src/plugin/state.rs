use wasmtime::component::{Resource, ResourceTable};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};
use zi::{BufferId, Client, Editor, LanguageServiceId, LanguageServiceStatus, ViewId};

pub(super) struct HostState {
    client: Client,
    wasi: WasiCtx,
    table: ResourceTable,
}

impl HostState {
    pub(super) fn new(client: Client) -> Self {
        Self { client, wasi: WasiCtx::builder().build(), table: ResourceTable::new() }
    }

    pub(super) fn client(&self) -> &Client {
        &self.client
    }

    /// A new handle to `value`, owned by the guest.
    pub(super) fn push<T: Send + 'static>(&mut self, value: T) -> wasmtime::Result<Resource<T>> {
        Ok(self.table.push(value)?)
    }

    pub(super) fn get<T: Copy + 'static>(&self, res: &Resource<T>) -> wasmtime::Result<T> {
        Ok(*self.table.get(res)?)
    }

    pub(super) fn delete<T: 'static>(&mut self, res: Resource<T>) -> wasmtime::Result<()> {
        self.table.delete(res)?;
        Ok(())
    }

    pub(super) async fn with_view<T: Send + 'static>(
        &mut self,
        res: &Resource<ViewId>,
        f: impl FnOnce(&mut Editor, ViewId) -> T + Send + 'static,
    ) -> wasmtime::Result<T> {
        let view = self.get(res)?;
        self.client
            .with(move |editor| editor.has_view(view).then(|| f(editor, view)))
            .await
            .ok_or_else(|| wasmtime::Error::msg(format!("view {view:?} no longer exists")))
    }

    pub(super) async fn with_buffer<T: Send + 'static>(
        &mut self,
        res: &Resource<BufferId>,
        f: impl FnOnce(&mut Editor, BufferId) -> T + Send + 'static,
    ) -> wasmtime::Result<T> {
        let buf = self.get(res)?;
        self.client
            .with(move |editor| editor.has_buffer(buf).then(|| f(editor, buf)))
            .await
            .ok_or_else(|| wasmtime::Error::msg(format!("buffer {buf:?} no longer exists")))
    }

    /// Apply `f` to the current status of the language service behind `res`.
    pub(super) async fn with_language_service<T: Send + 'static>(
        &mut self,
        res: &Resource<LanguageServiceId>,
        f: impl FnOnce(LanguageServiceStatus) -> T + Send + 'static,
    ) -> wasmtime::Result<T> {
        let id = self.get(res)?;
        Ok(self.client.with(move |editor| f(editor.language_service_status(id))).await)
    }
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}
