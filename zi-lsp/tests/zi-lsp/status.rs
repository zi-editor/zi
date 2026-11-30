use std::time::Duration;

use zi::lstypes::PositionEncoding;
use zi::{
    LanguageConfig, LanguageServiceId, LanguageServiceInfo, LanguageServiceState,
    ServiceCapabilities, ServiceDetails,
};
use zi_lsp::EditorExt as _;

use super::*;

async fn state(cx: &TestContext, id: LanguageServiceId) -> LanguageServiceState {
    cx.with(move |editor| editor.language_service_info(id).state).await
}

/// The server's process id and reported name, read from zi-lsp rather than the editor.
async fn server_process(cx: &TestContext, id: LanguageServiceId) -> (Option<u32>, Option<String>) {
    cx.with(move |editor| {
        let server = editor.language_server(id).expect("the server was started");
        (server.process_id(), server.server_info().map(|info| info.name.clone()))
    })
    .await
}

async fn wait_for_state(
    cx: &TestContext,
    id: LanguageServiceId,
    done: impl Fn(&LanguageServiceState) -> bool,
) -> LanguageServiceState {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let state = state(cx, id).await;
        if done(&state) {
            return state;
        }
        assert!(std::time::Instant::now() < deadline, "service `{id}` is still {state:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn lsp_status_running_service() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("status-running");

    cx.setup_lang_server(zi::filetype!(text), service_id, (), |builder| {
        builder.request::<request::Initialize, _>(|(), _| async {
            Ok(lsp_types::InitializeResult {
                capabilities: lsp_types::ServerCapabilities {
                    position_encoding: Some(lsp_types::PositionEncodingKind::UTF8),
                    definition_provider: Some(OneOf::Left(true)),
                    references_provider: Some(OneOf::Left(true)),
                    ..Default::default()
                },
                server_info: Some(lsp_types::ServerInfo {
                    name: "fake".into(),
                    version: Some("1.2.3".into()),
                }),
            })
        })
    })
    .await;
    cx.with(|editor| {
        editor
            .language_config_mut()
            .add_language(zi::filetype!(json), LanguageConfig::new(["undefined".into()]));
    })
    .await;

    let services = cx.with(|editor| editor.language_services()).await;
    assert_eq!(
        services,
        [
            LanguageServiceInfo {
                id: service_id,
                state: LanguageServiceState::NotStarted,
                filetypes: [zi::filetype!(text)].into(),
            },
            LanguageServiceInfo {
                id: "undefined".into(),
                state: LanguageServiceState::Undefined,
                filetypes: [zi::filetype!(json)].into(),
            },
        ]
    );

    let mut initialized = on_initialized(service_id);
    cx.open_tmp("abc", zi::OpenFlags::SPAWN_LANGUAGE_SERVICES).await?;
    initialized.recv().await.unwrap();

    assert_eq!(
        state(&cx, service_id).await,
        LanguageServiceState::Running(ServiceDetails {
            root: std::env::current_dir()?,
            capabilities: ServiceCapabilities::DEFINITION | ServiceCapabilities::REFERENCES,
        })
    );
    let (server_info, encoding, pid) = cx
        .with(move |editor| {
            let server = editor.language_server(service_id).expect("the server was started");
            (server.server_info().cloned(), server.position_encoding(), server.process_id())
        })
        .await;
    assert_eq!(
        server_info,
        Some(lsp_types::ServerInfo { name: "fake".into(), version: Some("1.2.3".into()) })
    );
    assert_eq!(encoding, PositionEncoding::Utf8);
    assert_eq!(pid, None, "the fake server runs in process");

    cx.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn lsp_status_failed_initialize() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("status-failing");

    cx.setup_lang_server(zi::filetype!(text), service_id, (), |builder| {
        builder.request::<request::Initialize, _>(|(), _| async {
            Err(ResponseError::new(ErrorCode::INTERNAL_ERROR, "no workspace").into())
        })
    })
    .await;

    cx.open_tmp("", zi::OpenFlags::SPAWN_LANGUAGE_SERVICES).await?;
    let state =
        wait_for_state(&cx, service_id, |state| matches!(state, LanguageServiceState::Failed(_)))
            .await;
    let LanguageServiceState::Failed(err) = state else { unreachable!() };
    assert!(err.contains("no workspace"), "{err}");

    cx.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn lsp_status_detects_exited_server() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("gopls");
    start_gopls(&cx, &[]).await?;

    assert!(matches!(state(&cx, service_id).await, LanguageServiceState::Running(_)));
    let (pid, name) = server_process(&cx, service_id).await;
    let pid = pid.expect("gopls runs as a process");
    assert_eq!(name.as_deref(), Some("gopls"));

    let killed = std::process::Command::new("kill").args(["-9", &pid.to_string()]).status()?;
    assert!(killed.success());

    wait_for_state(&cx, service_id, |state| matches!(state, LanguageServiceState::Exited(_))).await;
    let (exited_pid, _) = server_process(&cx, service_id).await;
    assert_eq!(exited_pid, Some(pid));

    cx.cleanup().await;
    Ok(())
}
