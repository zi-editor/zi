use std::fs::File;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{anyhow, bail};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio_util::compat::FuturesAsyncReadCompatExt;
use zi_text::{AnyText, ReadonlyText, Rope, RopeBuilder, Text};

use super::db::BufferQueries as _;
use super::{Active, Client, OpenFlags, SaveFlags, Selector, file_io};
use crate::buffer::{self, Buffer, BufferFlags, SnapshotFlags, TextBuffer};
use crate::syntax::Syntax;
use crate::{BufferId, Editor, FileType, FileTypeError, Result, Setting, Theme, event};

pub(super) enum OpenPlan {
    Reuse(BufferId),
    Load { replace: Option<BufferId> },
}

pub(super) struct OpenFile {
    pub(super) path: PathBuf,
    pub(super) ft: FileType,
    pub(super) syntax: Option<Box<dyn Syntax>>,
    pub(super) theme: Setting<Theme>,
}

impl OpenFile {
    pub(super) async fn load(
        self,
        client: &Client,
        replace: Option<BufferId>,
        flags: OpenFlags,
    ) -> io::Result<BufferId> {
        let id = if flags.contains(OpenFlags::READONLY) {
            debug_assert!(self.path.exists() && self.path.is_file());
            // TODO: consider taking an advisory lock while the file is mapped.
            let text = unsafe { ReadonlyText::open(&self.path) }?;
            let settings = buffer::Settings { readonly: Setting::new(true), ..Default::default() };
            self.install(client, replace, text, settings).await
        } else {
            let text = if self.path.exists() {
                rope_from_reader(tokio::fs::File::open(&self.path).await?).await?
            } else {
                Rope::new()
            };
            self.install(client, replace, text, Default::default()).await
        };
        Ok(id)
    }

    async fn install<T: Text + Clone + 'static>(
        self,
        client: &Client,
        replace: Option<BufferId>,
        text: T,
        settings: buffer::Settings,
    ) -> BufferId {
        let Self { path, ft, syntax, theme } = self;
        client
            .with(move |editor| {
                let make_buffer = |id| {
                    Buffer::new(TextBuffer::new(
                        id,
                        settings,
                        ft,
                        &path,
                        text,
                        &theme.read(),
                        syntax,
                    ))
                };
                // The previous buffer can disappear while file I/O is in flight.
                if let Some(id) = replace.filter(|&id| editor.has_buffer(id)) {
                    *editor.db.buffer_mut(id) = make_buffer(id);
                    id
                } else {
                    editor.db.insert_buffer(make_buffer)
                }
            })
            .await
    }
}

pub(super) async fn write_buffer(path: &Path, text: &dyn AnyText) -> io::Result<()> {
    let mut file = tokio::fs::File::create(path).await?;
    let mut reader = futures_util::io::AllowStdIo::new(text.reader()).compat();
    let mut writer = tokio::io::BufWriter::new(&mut file);
    tokio::io::copy(&mut reader, &mut writer).await?;
    writer.flush().await?;
    file.flush().await
}

async fn rope_from_reader(reader: impl tokio::io::AsyncRead + Unpin) -> io::Result<Rope> {
    let mut reader = tokio::io::BufReader::new(reader);
    let mut builder = RopeBuilder::new();

    // Handle utf-8 byte order mark.
    // Not supporting other encodings for now.
    let buf = reader.fill_buf().await?;
    if let [0xEF, 0xBB, 0xBF, ..] = buf {
        // Skip the BOM before decoding. This means we won't preserve it on save but we don't care.
        reader.consume(3);
    }

    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            break;
        }

        let s = match std::str::from_utf8(buf) {
            Ok(s) => s,
            Err(err) => {
                let n = err.valid_up_to();
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, err));
                }
                unsafe { std::str::from_utf8_unchecked(&buf[..n]) }
            }
        };

        builder.append(s);
        let n = s.len();
        reader.consume(n);
    }

    Ok(builder.build())
}

impl Editor {
    fn check_open(path: &mut PathBuf, open_flags: OpenFlags) -> io::Result<()> {
        use std::io::Read;

        if path.exists() && !path.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
        }

        if !path.exists() && open_flags.contains(OpenFlags::READONLY) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "file not found"));
        }

        if path.exists() {
            // Try ensure that the file does not contains non-utf8 data.
            let mut buf = [0u8; 1024];
            let n = File::open(path.as_path())?.read(&mut buf)?;
            match content_inspector::inspect(&buf[..n]) {
                content_inspector::ContentType::UTF_8
                | content_inspector::ContentType::UTF_8_BOM => {}
                content_inspector::ContentType::BINARY
                | content_inspector::ContentType::UTF_16LE
                | content_inspector::ContentType::UTF_16BE
                | content_inspector::ContentType::UTF_32LE
                | content_inspector::ContentType::UTF_32BE => {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "non-utf8 data"));
                }
            }

            *path = path.canonicalize()?;
        }

        Ok(())
    }

    pub(super) fn buffer_at_path(&self, path: &Path) -> Option<BufferId> {
        self.db.buffers.by_path(&Some(path.to_path_buf())).next().map(|b| b.id())
    }

    pub fn open(
        &mut self,
        path: impl AsRef<Path>,
        open_flags: OpenFlags,
    ) -> io::Result<impl Future<Output = Result<BufferId>> + 'static> {
        let theme = self.theme();
        let mut path = path.as_ref().to_path_buf();
        Self::check_open(&mut path, open_flags)?;

        let ft = self.language_config.file_types.detect(&path);
        let syntax = self.backend.new_syntax(ft)?;

        let plan = self.plan_open(&path, open_flags);
        let client = self.client();
        Ok(async move {
            let start = Instant::now();
            let buf = match plan {
                OpenPlan::Reuse(buf) => buf,
                OpenPlan::Load { replace } => {
                    let file = OpenFile { path: path.clone(), ft, syntax, theme };
                    file.load(&client, replace, open_flags).await?
                }
            };
            client.with(move |editor| editor.finish_open(buf, open_flags)).await?;
            tracing::debug!(?path, %ft, time = ?start.elapsed(), "opened buffer");
            Ok(buf)
        })
    }

    fn plan_open(&self, path: &Path, flags: OpenFlags) -> OpenPlan {
        let Some(buf) = self.buffer_at_path(path) else {
            return OpenPlan::Load { replace: None };
        };

        // Reopen readonly buffers in place when the caller requests a writable one.
        if self[buf].is_readonly() && !flags.contains(OpenFlags::READONLY)
            || flags.contains(OpenFlags::FORCE)
        {
            OpenPlan::Load { replace: Some(buf) }
        } else {
            OpenPlan::Reuse(buf)
        }
    }

    fn finish_open(&mut self, buf: BufferId, flags: OpenFlags) -> Result<()> {
        if !self.has_buffer(buf) {
            bail!("buffer {buf:?} was removed while it was opening");
        }
        // File types may have been added while the file loaded.
        self.redetect_file_type(buf)?;
        let ft = self[buf].file_type();
        if !flags.contains(OpenFlags::BACKGROUND) {
            self.set_buffer(Active, buf);
        }
        if flags.contains(OpenFlags::LANGUAGE_SERVICES) {
            self[buf].settings().language_services.write(true);
            self.spawn_language_services_for_ft(ft)?;
        }
        self.dispatch(event::DidOpenBuffer { buf });
        Ok(())
    }

    /// Detect files with any of `extensions`, `filenames` or `patterns` as `ft`, as
    /// [`FileTypes::add`](crate::FileTypes::add), and switch open buffers whose file type that
    /// changes.
    pub fn add_file_type(
        &mut self,
        ft: FileType,
        extensions: &[&str],
        filenames: &[&str],
        patterns: &[&str],
    ) -> Result<(), FileTypeError> {
        self.language_config.file_types.add(ft, extensions, filenames, patterns)?;
        let bufs = self.buffers().map(Buffer::id).collect::<Vec<_>>();
        for buf in bufs {
            if let Err(err) = self.redetect_file_type(buf) {
                tracing::error!(?buf, %ft, error = &*err, "couldn't switch buffer's file type");
                self.set_error(err);
            }
        }
        Ok(())
    }

    /// Switch a file's buffer to the file type its path is detected as now, if that changed.
    fn redetect_file_type(&mut self, buf: BufferId) -> Result<()> {
        let Some(path) = self[buf].file_path() else { return Ok(()) };
        let ft = self.language_config.file_types.detect(&path);
        let old = self[buf].file_type();
        if ft == old {
            return Ok(());
        }

        tracing::debug!(?buf, ?path, %old, new = %ft, "switching buffer's file type");
        let syntax = self.backend.new_syntax(ft)?;
        let theme = self.theme();
        self.buffer_mut(buf).set_file_type(ft, syntax, &theme.read());
        if *self[buf].settings().language_services.read() {
            self.spawn_language_services_for_ft(ft)?;
            // Services that are already running learn of the buffer from this.
            self.dispatch(event::DidOpenBuffer { buf });
        }
        Ok(())
    }

    // Manual `impl Future` as we don't want to capture the `'self`
    pub fn save(
        &mut self,
        selector: impl Selector<BufferId>,
        save_flags: SaveFlags,
    ) -> impl Future<Output = crate::Result<()>> + Send + 'static {
        let buf = selector.select(self);

        let buffer = &self[buf];
        let readonly = buffer.is_readonly();
        let flags = buffer.flags();
        let url = buffer.url().clone();
        let path = buffer.file_path();
        self[buf].snapshot(SnapshotFlags::empty());

        let client = self.client();
        async move {
            if readonly {
                assert!(!flags.contains(BufferFlags::DIRTY), "readonly buffer should not be dirty");
                return Err(
                    io::Error::new(io::ErrorKind::PermissionDenied, "buffer is readonly").into()
                );
            }

            let Some(path) = path else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("buffer `{url}` is not backed by a file"),
                )
                .into());
            };

            let span = tracing::info_span!("save", ?path);
            let _guard = span.enter();

            event::dispatch_async(&client, event::WillSaveBuffer { buf }).await?;

            // Need to refetch flags as the hooks may have updated them
            let (flags, text) = client
                .with(move |editor| {
                    let buf = editor.db.buffers.get(buf)?;
                    Some((buf.flags(), dyn_clone::clone_box(buf.text())))
                })
                .await
                .ok_or_else(|| anyhow!("buffer `{url}` was removed before it was saved"))?;

            if !flags.contains(BufferFlags::DIRTY) && !save_flags.contains(SaveFlags::FORCE) {
                tracing::debug!("buffer is not dirty, skipping write");
                return Ok(());
            }

            file_io::write_buffer(&path, &*text).await?;

            tracing::debug!("buffer written to disk");

            client
                .with(move |editor| {
                    if let Some(b) = editor.db.buffers.get_mut(buf) {
                        b.buffer.flushed();
                        editor.dispatch(event::DidSaveBuffer { buf });
                    }
                })
                .await;
            Ok(())
        }
    }
}
