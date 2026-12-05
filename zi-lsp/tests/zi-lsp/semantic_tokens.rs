use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::mpsc;
use zi::{LanguageServiceId, Url};

use super::*;

async fn setup(
    cx: &TestContext,
    service_id: LanguageServiceId,
) -> mpsc::UnboundedReceiver<(Url, bool)> {
    let (tx, rx) = mpsc::unbounded_channel();
    let opened = Arc::new(Mutex::new(Vec::<Url>::new()));
    cx.setup_lang_server(zi::filetype!(text), service_id, (), move |builder| {
        builder
            .request::<request::Initialize, _>(|(), _| async {
                Ok(lsp_types::InitializeResult {
                    capabilities: lsp_types::ServerCapabilities {
                        semantic_tokens_provider: Some(
                            lsp_types::SemanticTokensOptions {
                                legend: lsp_types::SemanticTokensLegend {
                                    token_types: vec![lsp_types::SemanticTokenType::KEYWORD],
                                    token_modifiers: vec![],
                                },
                                full: Some(lsp_types::SemanticTokensFullOptions::Bool(true)),
                                ..Default::default()
                            }
                            .into(),
                        ),
                        ..Default::default()
                    },
                    ..Default::default()
                })
            })
            .notification::<notification::DidOpenTextDocument>({
                let opened = Arc::clone(&opened);
                move |(), params| {
                    opened.lock().unwrap().push(params.text_document.uri);
                    Ok(())
                }
            })
            .request::<request::SemanticTokensFullRequest, _>(move |(), params| {
                let url = params.text_document.uri;
                let was_open = opened.lock().unwrap().contains(&url);
                tx.send((url, was_open)).unwrap();
                async { Ok(None) }
            })
    })
    .await;
    rx
}

async fn next_request(rx: &mut mpsc::UnboundedReceiver<(Url, bool)>) -> (Url, bool) {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("no semantic tokens request")
        .unwrap()
}

#[tokio::test]
async fn lsp_semantic_tokens_on_open() -> zi::Result<()> {
    let cx = new("").await;
    let service_id = LanguageServiceId::from("semantic-tokens-open");
    let mut rx = setup(&cx, service_id).await;

    let initialized = cx.with(move |editor| editor.language_service_initialized(service_id)).await;
    let a = cx.tempfile("a")?;
    cx.open(&a, zi::OpenFlags::LANGUAGE_SERVICES).await?;
    initialized.await;
    assert_eq!(next_request(&mut rx).await, (Url::from_file_path(&a).unwrap(), true));

    let b = cx.tempfile("b")?;
    cx.open(&b, zi::OpenFlags::LANGUAGE_SERVICES).await?;
    assert_eq!(next_request(&mut rx).await, (Url::from_file_path(&b).unwrap(), true));

    cx.cleanup().await;
    Ok(())
}
