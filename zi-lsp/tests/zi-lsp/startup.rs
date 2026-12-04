use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use zi::{LanguageConfig, LanguageServiceId, Url};
use zi_lsp::LanguageServerConfig;

use super::*;

async fn wait_for_error(cx: &TestContext) -> String {
    loop {
        if let Some(err) = cx.with(|editor| editor.get_error().map(str::to_owned)).await {
            return err;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn lsp_concurrent_open_spawns_once() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("startup-concurrent");

    let (init_tx, init_rx) = watch::channel(false);
    let inits = Arc::new(AtomicUsize::new(0));
    let opened = Arc::new(Mutex::new(Vec::<Url>::new()));

    cx.setup_lang_server(zi::filetype!(text), service_id, (), {
        let inits = Arc::clone(&inits);
        let opened = Arc::clone(&opened);
        move |builder| {
            builder
                .request::<request::Initialize, _>(move |(), _| {
                    inits.fetch_add(1, atomic::Ordering::SeqCst);
                    let mut rx = init_rx.clone();
                    async move {
                        let _ = rx.wait_for(|&ready| ready).await;
                        Ok(lsp_types::InitializeResult::default())
                    }
                })
                .notification::<notification::DidOpenTextDocument>(move |_st, params| {
                    opened.lock().unwrap().push(params.text_document.uri);
                    Ok(())
                })
        }
    })
    .await;

    let initialized = cx.with(move |editor| editor.language_service_initialized(service_id)).await;
    let a = cx.tempfile("a")?;
    let b = cx.tempfile("b")?;
    cx.open(&a, zi::OpenFlags::LANGUAGE_SERVICES).await?;
    cx.open(&b, zi::OpenFlags::LANGUAGE_SERVICES).await?;

    init_tx.send(true).unwrap();
    initialized.await;
    let initialized = cx.with(move |editor| editor.language_service_initialized(service_id)).await;
    tokio::time::timeout(Duration::from_secs(1), initialized)
        .await
        .expect("an initialized service should resolve at once");

    assert_eq!(inits.load(atomic::Ordering::SeqCst), 1, "expected exactly one server spawn");
    let opened = opened.lock().unwrap().clone();
    for path in [&a, &b] {
        let url = Url::from_file_path(path).unwrap();
        assert!(opened.contains(&url), "missing didOpen for {url}: {opened:?}");
    }

    cx.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn lsp_shared_service_across_filetypes() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("startup-shared");

    let inits = Arc::new(AtomicUsize::new(0));
    let definitions = Arc::new(Mutex::new(Vec::<Url>::new()));

    let server = FakeLanguageServer::builder()
        .request::<request::Initialize, _>({
            let inits = Arc::clone(&inits);
            move |(), _| {
                inits.fetch_add(1, atomic::Ordering::SeqCst);
                async {
                    Ok(lsp_types::InitializeResult {
                        capabilities: lsp_types::ServerCapabilities {
                            definition_provider: Some(OneOf::Left(true)),
                            ..Default::default()
                        },
                        ..Default::default()
                    })
                }
            }
        })
        .notification::<notification::Initialized>(|_st, _params| Ok(()))
        .notification::<notification::DidOpenTextDocument>(|_st, _params| Ok(()))
        .request::<request::GotoDefinition, _>({
            let definitions = Arc::clone(&definitions);
            move |_st: &mut (), params| {
                let uri = params.text_document_position_params.text_document.uri;
                definitions.lock().unwrap().push(uri.clone());
                async move {
                    Ok(Some(lsp_types::GotoDefinitionResponse::Scalar(lsp_types::Location {
                        uri,
                        range: lsp_range!(0:0..0:0),
                    })))
                }
            }
        })
        .finish(());

    cx.with(move |editor| {
        editor
            .language_config_mut()
            .add_language(zi::filetype!(javascript), LanguageConfig::new([service_id]))
            .add_language(zi::filetype!(typescript), LanguageConfig::new([service_id]))
            .add_language_service(service_id, server);
    })
    .await;

    let dir = cx.tempdir()?;
    let js = dir.join("a.js");
    let ts = dir.join("b.ts");
    std::fs::write(&js, "a")?;
    std::fs::write(&ts, "b")?;

    let initialized = cx.with(move |editor| editor.language_service_initialized(service_id)).await;
    cx.open(&js, zi::OpenFlags::LANGUAGE_SERVICES).await?;
    initialized.await;

    cx.open(&ts, zi::OpenFlags::LANGUAGE_SERVICES).await?;
    cx.with(move |editor| editor.goto_definition(zi::Active))
        .await
        .await
        .expect("goto definition in the typescript buffer should reach the shared server");

    assert_eq!(inits.load(atomic::Ordering::SeqCst), 1);
    assert_eq!(*definitions.lock().unwrap(), [Url::from_file_path(&ts).unwrap()]);

    cx.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn lsp_undefined_service_is_error() -> zi::Result<()> {
    let cx = new("").await;

    cx.with(|editor| {
        editor
            .language_config_mut()
            .add_language(zi::filetype!(text), LanguageConfig::new(["startup-undefined".into()]));
    })
    .await;

    let err = cx
        .open_tmp("", zi::OpenFlags::LANGUAGE_SERVICES)
        .await
        .expect_err("opening with an undefined language service should fail");
    assert!(err.to_string().contains("startup-undefined"), "{err}");

    cx.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn lsp_failed_initialize_can_retry() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("startup-retry");
    let inits = Arc::new(AtomicUsize::new(0));

    cx.setup_lang_server(zi::filetype!(text), service_id, (), {
        let inits = Arc::clone(&inits);
        move |builder| {
            builder.request::<request::Initialize, _>(move |(), _| {
                let n = inits.fetch_add(1, atomic::Ordering::SeqCst);
                async move {
                    if n == 0 {
                        Err(ResponseError::new(ErrorCode::INTERNAL_ERROR, "first init fails")
                            .into())
                    } else {
                        Ok(lsp_types::InitializeResult::default())
                    }
                }
            })
        }
    })
    .await;

    let initialized = cx.with(move |editor| editor.language_service_initialized(service_id)).await;
    cx.open_tmp("", zi::OpenFlags::LANGUAGE_SERVICES).await?;
    let err = wait_for_error(&cx).await;
    assert!(err.contains("first init fails"), "{err}");

    cx.open_tmp("", zi::OpenFlags::LANGUAGE_SERVICES).await?;
    initialized.await;
    assert_eq!(inits.load(atomic::Ordering::SeqCst), 2);

    cx.cleanup().await;
    Ok(())
}

fn process_exists(pid: &str) -> bool {
    std::process::Command::new("sh")
        .args(["-c", r#"kill -0 "$0""#, pid])
        .stderr(std::process::Stdio::null())
        .status()
        .expect("failed to run kill")
        .success()
}

// A real process that never answers `initialize`. Time is paused, so the init timeout fires as
// soon as the editor is idle, and the test checks the process is killed rather than leaked.
#[tokio::test(start_paused = true)]
async fn lsp_initialize_timeout_kills_server() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("startup-hang");
    let pidfile: PathBuf = cx.tempdir()?.join("pid");

    cx.with({
        let pidfile = pidfile.clone();
        move |editor| {
            editor
                .language_config_mut()
                .add_language(zi::filetype!(text), LanguageConfig::new([service_id]))
                .add_language_service(
                    service_id,
                    LanguageServerConfig::new(
                        "sh",
                        [
                            "-c".into(),
                            r#"echo $$ > "$0.tmp" && mv "$0.tmp" "$0" && exec sleep 600"#.into(),
                            pidfile.into(),
                        ],
                    ),
                );
        }
    })
    .await;

    cx.open_tmp("", zi::OpenFlags::LANGUAGE_SERVICES).await?;

    // Block the runtime (so paused time can't advance) until the server has written its pid.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let pid = loop {
        if let Ok(pid) = std::fs::read_to_string(&pidfile) {
            break pid.trim().to_owned();
        }
        assert!(std::time::Instant::now() < deadline, "server never wrote its pid");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(process_exists(&pid));

    let err = wait_for_error(&cx).await;
    assert!(err.contains("timed out"), "{err}");

    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while process_exists(&pid) {
        assert!(std::time::Instant::now() < deadline, "timed out server {pid} is still running");
        std::thread::sleep(Duration::from_millis(10));
    }

    cx.cleanup().await;
    Ok(())
}

struct StopFlag(Arc<AtomicBool>);

impl zi::Frontend for StopFlag {
    fn render(&mut self, _editor: &mut zi::Editor) -> std::io::Result<()> {
        Ok(())
    }

    fn stop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test(start_paused = true)]
async fn lsp_shutdown_finishes_when_a_server_does_not_reply() -> zi::Result<()> {
    let (mut editor, tasks) = zi::Editor::new(zi::DummyBackend, (80, 24));
    let service_id = LanguageServiceId::from("shutdown-hang");
    let initialized = editor.language_service_initialized(service_id);
    let (shutdown_tx, mut shutdown_rx) = mpsc::unbounded_channel();
    let stopped = Arc::new(AtomicBool::new(false));
    let frontend = StopFlag(Arc::clone(&stopped));

    let server = FakeLanguageServer::builder()
        .request::<request::Initialize, _>(|(), _| async {
            Ok(lsp_types::InitializeResult::default())
        })
        .notification::<notification::Initialized>(|(), _| Ok(()))
        .notification::<notification::DidOpenTextDocument>(|(), _| Ok(()))
        .request::<request::Shutdown, _>(move |(), ()| {
            shutdown_tx.send(stopped.load(Ordering::SeqCst)).unwrap();
            std::future::pending()
        })
        .finish(());
    editor
        .language_config_mut()
        .add_language(zi::filetype!(toml), LanguageConfig::new([service_id]))
        .add_language_service(service_id, server);

    let client = editor.client();
    let editor =
        tokio::spawn(
            async move { editor.run(futures_util::stream::empty(), tasks, frontend).await },
        );

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    client.with(move |editor| editor.open(path, zi::OpenFlags::LANGUAGE_SERVICES)).await?.await?;
    initialized.await;
    client.quit();
    assert!(shutdown_rx.recv().await.unwrap(), "frontend should stop before servers shut down");
    tokio::time::timeout(Duration::from_secs(3), editor).await???;
    Ok(())
}

fn fake_server(opened: Arc<Mutex<Vec<Url>>>) -> impl zi::LanguageServiceConfig + Send {
    FakeLanguageServer::builder()
        .request::<request::Initialize, _>(|(), _| async {
            Ok(lsp_types::InitializeResult::default())
        })
        .notification::<notification::Initialized>(|_st, _params| Ok(()))
        .notification::<notification::DidOpenTextDocument>(move |_st, params| {
            opened.lock().unwrap().push(params.text_document.uri);
            Ok(())
        })
        .finish(())
}

#[tokio::test]
async fn lsp_language_added_after_open_starts_services() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("startup-added-later");
    let opened = Arc::new(Mutex::new(Vec::<Url>::new()));

    let path = cx.tempfile("a")?;
    cx.open(&path, zi::OpenFlags::LANGUAGE_SERVICES).await?;

    let initialized = cx.with(move |editor| editor.language_service_initialized(service_id)).await;
    let server = fake_server(Arc::clone(&opened));
    cx.with(move |editor| {
        editor.language_config_mut().add_language_service(service_id, server);
        editor.add_language(zi::filetype!(text), LanguageConfig::new([service_id]))
    })
    .await?;
    initialized.await;

    assert_eq!(*opened.lock().unwrap(), [Url::from_file_path(&path).unwrap()]);

    cx.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn lsp_language_added_after_open_without_services_does_not_start() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("startup-added-later-unwanted");

    let path = cx.tempfile("a")?;
    cx.open(&path, zi::OpenFlags::empty()).await?;

    let server = fake_server(Default::default());
    let state = cx
        .with(move |editor| {
            editor.language_config_mut().add_language_service(service_id, server);
            editor.add_language(zi::filetype!(text), LanguageConfig::new([service_id]))?;
            Ok::<_, zi::Error>(editor.language_service_info(service_id).state)
        })
        .await?;
    assert!(matches!(state, zi::LanguageServiceState::NotStarted), "{state:?}");

    cx.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn lsp_reload_keeps_language_services() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("startup-reloaded");
    let opened = Arc::new(Mutex::new(Vec::<Url>::new()));

    let path = cx.tempfile("a")?;
    cx.open(&path, zi::OpenFlags::LANGUAGE_SERVICES).await?;
    let client = cx.with(|editor| editor.client()).await;
    zi::command::reload(&client).await?;

    let initialized = cx.with(move |editor| editor.language_service_initialized(service_id)).await;
    let server = fake_server(Arc::clone(&opened));
    cx.with(move |editor| {
        editor.language_config_mut().add_language_service(service_id, server);
        editor.add_language(zi::filetype!(text), LanguageConfig::new([service_id]))
    })
    .await?;
    initialized.await;

    assert_eq!(*opened.lock().unwrap(), [Url::from_file_path(&path).unwrap()]);

    cx.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn lsp_set_languageservices_starts_services() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("startup-set");
    let opened = Arc::new(Mutex::new(Vec::<Url>::new()));

    let server = fake_server(Arc::clone(&opened));
    cx.with(move |editor| {
        editor
            .language_config_mut()
            .add_language(zi::filetype!(text), LanguageConfig::new([service_id]))
            .add_language_service(service_id, server);
    })
    .await;

    let path = cx.tempfile("a")?;
    cx.open(&path, zi::OpenFlags::empty()).await?;

    let initialized = cx.with(move |editor| editor.language_service_initialized(service_id)).await;
    cx.with(|editor| zi::command::set_option(editor, "languageservices", "true")).await?;
    initialized.await;

    assert_eq!(*opened.lock().unwrap(), [Url::from_file_path(&path).unwrap()]);

    cx.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn lsp_starts_for_buffer_whose_file_type_is_added() -> zi::Result<()> {
    let cx = new("").await;
    let ft = zi::FileType::from_name("zitest");
    let service_id = LanguageServiceId::from("startup-added-file-type");
    let (opened_tx, mut opened_rx) = mpsc::unbounded_channel();
    cx.setup_lang_server(ft, service_id, (), move |builder| {
        builder.notification::<notification::DidOpenTextDocument>(move |_st, params| {
            let lsp_types::TextDocumentItem { uri, language_id, .. } = params.text_document;
            opened_tx.send((uri, language_id)).unwrap();
            Ok(())
        })
    })
    .await;

    let dir = cx.tempdir()?;
    let path = dir.join("a.zt");
    std::fs::write(&path, "a")?;
    let buf = cx.open(&path, zi::OpenFlags::LANGUAGE_SERVICES).await?;
    assert_eq!(cx.with(move |editor| editor[buf].file_type()).await, zi::filetype!(text));

    let initialized = cx.with(move |editor| editor.language_service_initialized(service_id)).await;
    cx.with(move |editor| editor.add_file_type(ft, &["zt"], &[] as &[&str])).await.unwrap();
    initialized.await;

    let (uri, language_id) = opened_rx.recv().await.unwrap();
    assert_eq!(uri, Url::from_file_path(&path).unwrap());
    assert_eq!(language_id, "zitest");

    cx.cleanup().await;
    Ok(())
}
