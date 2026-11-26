use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha1::Sha1;
use tokio::sync::{Semaphore, broadcast};
use tokio::task::JoinSet;

use crate::actions::execute_quick_operation;
use crate::adapters::now_unix_ms;
use crate::config::HttpClientConfig;
use crate::converter::shape_event_for_adapter;
use crate::runtime::OneBotRuntime;
use crate::types::AdapterRuntimeStatus;

type HmacSha1 = Hmac<Sha1>;

const MAX_CONCURRENT_WEBHOOKS: usize = 16;
const MAX_WEBHOOK_RESPONSE_BYTES: usize = 1024 * 1024;

pub fn compute_hmac_sha1_signature(secret: &str, body: &[u8]) -> String {
    let mut mac = HmacSha1::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(body);
    format!("sha1={}", hex::encode(mac.finalize().into_bytes()))
}

async fn read_bounded_body(mut resp: reqwest::Response, max_bytes: usize) -> Option<Vec<u8>> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        return None;
    }
    let mut buf = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if buf.len().saturating_add(chunk.len()) > max_bytes {
                    return None;
                }
                buf.extend_from_slice(&chunk);
            }
            Ok(None) => return Some(buf),
            Err(_) => return None,
        }
    }
}

pub fn spawn_http_post_worker(
    runtime: Arc<OneBotRuntime>,
    cfg: HttpClientConfig,
    statuses: Arc<DashMap<String, AdapterRuntimeStatus>>,
    mut shutdown: broadcast::Receiver<()>,
) {
    let key = format!("httpClients:{}", cfg.name);
    statuses.insert(
        key.clone(),
        AdapterRuntimeStatus {
            name: cfg.name.clone(),
            kind: "httpClients".to_string(),
            status: "ok".to_string(),
            detail: cfg.url.clone(),
            last_error: None,
            last_error_at: None,
        },
    );

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(cfg.timeout_ms.max(500)))
        .build()
        .unwrap_or_default();
    let mut event_rx = runtime.subscribe_events();

    tokio::spawn(async move {
        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_WEBHOOKS));
        let mut tasks = JoinSet::new();

        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
                res = event_rx.recv() => {
                    let ev = match res {
                        Ok(ev) => ev,
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    };
                    let Some(shaped) = shape_event_for_adapter(&ev, cfg.message_format, cfg.report_self_message) else {
                        continue;
                    };

                    let permit = tokio::select! {
                        _ = shutdown.recv() => break,
                        res = Arc::clone(&semaphore).acquire_owned() => match res {
                            Ok(p) => p,
                            Err(_) => break,
                        },
                    };

                    let client = client.clone();
                    let cfg = cfg.clone();
                    let statuses = Arc::clone(&statuses);
                    let key = key.clone();
                    let runtime = Arc::clone(&runtime);

                    tasks.spawn(async move {
                        let _permit = permit;
                        let body_bytes = shaped.to_string().into_bytes();
                        let self_id = runtime.session.bot_id();

                        let mut req = client
                            .post(&cfg.url)
                            .header("Content-Type", "application/json")
                            .header("User-Agent", "OneBot/11")
                            .header("X-Self-ID", self_id.to_string());

                        if !cfg.access_token.is_empty() {
                            let sig = compute_hmac_sha1_signature(&cfg.access_token, &body_bytes);
                            req = req.header("X-Signature", sig);
                        }

                        match req.body(body_bytes).send().await {
                            Ok(resp) if resp.status().is_success() => {
                                statuses.insert(
                                    key,
                                    AdapterRuntimeStatus {
                                        name: cfg.name,
                                        kind: "httpClients".to_string(),
                                        status: "ok".to_string(),
                                        detail: cfg.url,
                                        last_error: None,
                                        last_error_at: None,
                                    },
                                );
                                if let Some(bytes) =
                                    read_bounded_body(resp, MAX_WEBHOOK_RESPONSE_BYTES).await
                                    && let Ok(text) = std::str::from_utf8(&bytes)
                                {
                                    let trimmed = text.trim();
                                    if trimmed.starts_with('{')
                                        && let Ok(op_json) = serde_json::from_str::<Value>(trimmed)
                                    {
                                        let exec_ctx = runtime.exec_context();
                                        let _ =
                                            execute_quick_operation(&exec_ctx, &shaped, &op_json)
                                                .await;
                                    }
                                }
                            }
                            Ok(resp) => {
                                let err_msg = format!("HTTP {}", resp.status());
                                statuses.insert(
                                    key,
                                    AdapterRuntimeStatus {
                                        name: cfg.name,
                                        kind: "httpClients".to_string(),
                                        status: "warn".to_string(),
                                        detail: cfg.url,
                                        last_error: Some(err_msg),
                                        last_error_at: Some(now_unix_ms()),
                                    },
                                );
                            }
                            Err(e) => {
                                statuses.insert(
                                    key,
                                    AdapterRuntimeStatus {
                                        name: cfg.name,
                                        kind: "httpClients".to_string(),
                                        status: "down".to_string(),
                                        detail: cfg.url,
                                        last_error: Some(e.to_string()),
                                        last_error_at: Some(now_unix_ms()),
                                    },
                                );
                            }
                        }
                    });
                }
            }
        }

        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    });
}
