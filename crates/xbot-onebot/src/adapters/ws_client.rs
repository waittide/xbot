use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{Semaphore, broadcast, mpsc};
use tokio::task::JoinSet;
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use super::util::now_unix_ms;
use super::{StatusNotifier, set_adapter_status};
use crate::config::WsClientConfig;
use crate::converter::{make_heartbeat_event, make_lifecycle_event, shape_event_for_adapter};
use crate::engine::Engine;
use crate::types::{AdapterStatus, ApiResponse, RETCODE_BAD_REQUEST};

const MAX_CONCURRENT_WS_API_TASKS: usize = 64;

pub fn spawn_ws_client(
    engine: Arc<Engine>,
    cfg: WsClientConfig,
    statuses: Arc<DashMap<String, AdapterStatus>>,
    on_change: StatusNotifier,
    mut shutdown: broadcast::Receiver<()>,
    tasks: &mut JoinSet<()>,
) {
    let key = format!("wsClients:{}", cfg.name);
    statuses.insert(
        key.clone(),
        AdapterStatus {
            name: cfg.name.clone(),
            kind: "wsClients".to_string(),
            status: "warn".to_string(),
            detail: format!("connecting {}", cfg.url),
            last_error: None,
            last_error_at: None,
        },
    );

    tasks.spawn(async move {
        let retry_delay = Duration::from_millis(cfg.reconnect_interval_ms.max(1_000));
        loop {
            let sess = engine.state();
            let mut req = match cfg.url.as_str().into_client_request() {
                Ok(r) => r,
                Err(e) => {
                    set_adapter_status(
                        &statuses,
                        &on_change,
                        key.clone(),
                        AdapterStatus {
                            name: cfg.name.clone(),
                            kind: "wsClients".to_string(),
                            status: "down".to_string(),
                            detail: cfg.url.clone(),
                            last_error: Some(format!("invalid URL: {e}")),
                            last_error_at: Some(now_unix_ms()),
                        },
                    );
                    break;
                }
            };

            let headers = req.headers_mut();
            headers.insert("User-Agent", HeaderValue::from_static("OneBot/11"));
            if let Ok(hv) = HeaderValue::from_str(&sess.bot_id.to_string()) {
                headers.insert("X-Self-ID", hv);
            }
            headers.insert(
                "X-Client-Role",
                HeaderValue::from_static(cfg.role.header_value()),
            );
            if !cfg.access_token.is_empty()
                && let Ok(hv) = HeaderValue::from_str(&format!("Bearer {}", cfg.access_token))
            {
                headers.insert("Authorization", hv);
            }

            let ws_cfg = WebSocketConfig::default()
                .max_message_size(Some(cfg.max_payload_bytes))
                .max_frame_size(Some(cfg.max_payload_bytes));

            let conn_res = tokio::select! {
                _ = shutdown.recv() => break,
                r = connect_async_with_config(req, Some(ws_cfg), false) => r,
            };

            match conn_res {
                Ok((ws_stream, _)) => {
                    set_adapter_status(
                        &statuses,
                        &on_change,
                        key.clone(),
                        AdapterStatus {
                            name: cfg.name.clone(),
                            kind: "wsClients".to_string(),
                            status: "ok".to_string(),
                            detail: format!("connected {}", cfg.url),
                            last_error: None,
                            last_error_at: None,
                        },
                    );

                    let (mut sink, mut stream) = ws_stream.split();
                    let (out_tx, mut out_rx) = mpsc::channel::<WsMessage>(256);

                    if cfg.role.pushes_events() {
                        let cur = engine.state();
                        for ev in [
                            make_lifecycle_event(cur.bot_id, "connect", cur.online),
                            make_lifecycle_event(cur.bot_id, "enable", cur.online),
                            make_heartbeat_event(cur.bot_id, cur.online, 30_000),
                        ] {
                            let _ = out_tx.send(WsMessage::Text(ev.to_string().into())).await;
                        }
                    }

                    let mut event_rx = engine.subscribe_events();
                    let fmt = cfg.message_format;
                    let report_self = cfg.report_self_message;
                    let role = cfg.role;
                    let out_ev = out_tx.clone();
                    let ev_task = tokio::spawn(async move {
                        let mut ping = tokio::time::interval(Duration::from_secs(30));
                        ping.tick().await;
                        loop {
                            tokio::select! {
                                _ = ping.tick() => {
                                    if out_ev.send(WsMessage::Ping(Vec::new().into())).await.is_err() {
                                        break;
                                    }
                                }
                                res = event_rx.recv(), if role.pushes_events() => {
                                    let ev = match res {
                                        Ok(ev) => ev,
                                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                        Err(broadcast::error::RecvError::Closed) => break,
                                    };
                                    if let Some(shaped) = shape_event_for_adapter(&ev, fmt, report_self)
                                        && out_ev
                                            .send(WsMessage::Text(shaped.to_string().into()))
                                            .await
                                            .is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                        }
                    });

                    let sink_task = tokio::spawn(async move {
                        while let Some(m) = out_rx.recv().await {
                            if sink.send(m).await.is_err() {
                                break;
                            }
                        }
                    });

                    let api_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_WS_API_TASKS));
                    let mut api_tasks = JoinSet::new();
                    let mut should_exit = false;
                    loop {
                        tokio::select! {
                            _ = shutdown.recv() => {
                                should_exit = true;
                                break;
                            }
                            Some(_) = api_tasks.join_next(), if !api_tasks.is_empty() => {}
                            maybe_msg = stream.next() => {
                                let raw_text = match maybe_msg {
                                    Some(Ok(WsMessage::Text(text))) => {
                                        if !cfg.role.accepts_api() {
                                            continue;
                                        }
                                        text.to_string()
                                    }
                                    Some(Ok(WsMessage::Binary(bin))) => {
                                        if !cfg.role.accepts_api() {
                                            continue;
                                        }
                                        match std::str::from_utf8(&bin) {
                                            Ok(s) => s.to_string(),
                                            Err(e) => {
                                                let resp = ApiResponse::failed(
                                                    RETCODE_BAD_REQUEST,
                                                    format!("invalid UTF-8 binary frame: {e}"),
                                                    None,
                                                );
                                                if let Ok(s) = serde_json::to_string(&resp) {
                                                    let _ = out_tx.send(WsMessage::Text(s.into())).await;
                                                }
                                                continue;
                                            }
                                        }
                                    }
                                    Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => break,
                                    _ => continue,
                                };

                                let permit = tokio::select! {
                                    _ = shutdown.recv() => {
                                        should_exit = true;
                                        break;
                                    }
                                    res = Arc::clone(&api_sem).acquire_owned() => match res {
                                        Ok(p) => p,
                                        Err(_) => break,
                                    },
                                };

                                let eng = Arc::clone(&engine);
                                let reply_tx = out_tx.clone();
                                api_tasks.spawn(async move {
                                    let _permit = permit;
                                    let resp = eng.invoke_json(&raw_text).await;
                                    if let Ok(s) = serde_json::to_string(&resp) {
                                        let _ = reply_tx.send(WsMessage::Text(s.into())).await;
                                    }
                                });
                            }
                        }
                    }

                    ev_task.abort();
                    let _ = ev_task.await;
                    api_tasks.abort_all();
                    while api_tasks.join_next().await.is_some() {}
                    sink_task.abort();
                    let _ = sink_task.await;
                    if should_exit {
                        break;
                    }
                    set_adapter_status(
                        &statuses,
                        &on_change,
                        key.clone(),
                        AdapterStatus {
                            name: cfg.name.clone(),
                            kind: "wsClients".to_string(),
                            status: "warn".to_string(),
                            detail: format!("reconnecting {}", cfg.url),
                            last_error: Some("connection closed".to_string()),
                            last_error_at: Some(now_unix_ms()),
                        },
                    );
                }
                Err(e) => {
                    set_adapter_status(
                        &statuses,
                        &on_change,
                        key.clone(),
                        AdapterStatus {
                            name: cfg.name.clone(),
                            kind: "wsClients".to_string(),
                            status: "down".to_string(),
                            detail: cfg.url.clone(),
                            last_error: Some(e.to_string()),
                            last_error_at: Some(now_unix_ms()),
                        },
                    );
                }
            }

            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(retry_delay) => {}
            }
        }
    });
}
