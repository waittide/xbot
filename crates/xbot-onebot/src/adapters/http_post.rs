use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha1::Sha1;
use tokio::sync::broadcast;

use crate::actions::execute_quick_operation;
use crate::adapters::now_unix_ms;
use crate::config::HttpClientConfig;
use crate::converter::shape_event_for_adapter;
use crate::runtime::OneBotRuntime;
use crate::types::AdapterRuntimeStatus;

type HmacSha1 = Hmac<Sha1>;

pub fn compute_hmac_sha1_signature(secret: &str, body: &[u8]) -> String {
    let mut mac = HmacSha1::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(body);
    format!("sha1={}", hex::encode(mac.finalize().into_bytes()))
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
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                res = event_rx.recv() => {
                    let ev = match res {
                        Ok(ev) => ev,
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    };
                    let Some(shaped) = shape_event_for_adapter(&ev, cfg.message_format, cfg.report_self_message) else {
                        continue;
                    };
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
                            if let Ok(text) = resp.text().await {
                                let trimmed = text.trim();
                                if trimmed.starts_with('{')
                                    && let Ok(op_json) = serde_json::from_str::<Value>(trimmed)
                                {
                                    let exec_ctx = runtime.exec_context();
                                    let _ = execute_quick_operation(&exec_ctx, &shaped, &op_json).await;
                                }
                            }
                        }
                        Ok(resp) => {
                            let err_msg = format!("HTTP {}", resp.status());
                            statuses.insert(
                                key.clone(),
                                AdapterRuntimeStatus {
                                    name: cfg.name.clone(),
                                    kind: "httpClients".to_string(),
                                    status: "warn".to_string(),
                                    detail: cfg.url.clone(),
                                    last_error: Some(err_msg),
                                    last_error_at: Some(now_unix_ms()),
                                },
                            );
                        }
                        Err(e) => {
                            statuses.insert(
                                key.clone(),
                                AdapterRuntimeStatus {
                                    name: cfg.name.clone(),
                                    kind: "httpClients".to_string(),
                                    status: "down".to_string(),
                                    detail: cfg.url.clone(),
                                    last_error: Some(e.to_string()),
                                    last_error_at: Some(now_unix_ms()),
                                },
                            );
                        }
                    }
                }
            }
        }
    });
}
