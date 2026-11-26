use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use dashmap::DashMap;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, broadcast, mpsc};
use tokio::task::JoinSet;

use crate::adapters::check_access_token;
use crate::config::{MessageFormat, WsRole, WsServerConfig};
use crate::converter::{make_heartbeat_event, make_lifecycle_event, shape_event_for_adapter};
use crate::runtime::OneBotRuntime;
use crate::types::{AdapterRuntimeStatus, ApiResponse, RETCODE_BAD_REQUEST};

const MAX_CONCURRENT_WS_API_TASKS: usize = 64;

#[derive(Clone)]
struct WsServerState {
    runtime: Arc<OneBotRuntime>,
    cfg: WsServerConfig,
    shutdown_tx: broadcast::Sender<()>,
}

pub async fn spawn_ws_server(
    runtime: Arc<OneBotRuntime>,
    cfg: WsServerConfig,
    statuses: Arc<DashMap<String, AdapterRuntimeStatus>>,
    shutdown_tx: broadcast::Sender<()>,
) -> Result<(), String> {
    let bind_addr = format!("{}:{}", cfg.host, cfg.port);
    let listener = TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| format!("bind {bind_addr} failed: {e}"))?;
    let actual_addr = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or(bind_addr);

    let key = format!("wsServers:{}", cfg.name);
    statuses.insert(
        key,
        AdapterRuntimeStatus {
            name: cfg.name.clone(),
            kind: "wsServers".to_string(),
            status: "ok".to_string(),
            detail: format!("ws://{actual_addr}{}", cfg.path),
            last_error: None,
            last_error_at: None,
        },
    );

    let mut shutdown_rx = shutdown_tx.subscribe();
    let state = WsServerState {
        runtime,
        cfg: cfg.clone(),
        shutdown_tx,
    };
    let app = Router::new()
        .fallback(get(ws_upgrade_entry))
        .with_state(state);

    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.recv().await;
            })
            .await;
    });

    Ok(())
}

fn resolve_ws_role(base_path: &str, configured_role: WsRole, req_path: &str) -> Option<WsRole> {
    let base = base_path.trim_end_matches('/');
    let req = req_path.trim_end_matches('/');
    if req == base {
        return Some(configured_role);
    }
    if configured_role == WsRole::Universal {
        if req == format!("{base}/api") {
            return Some(WsRole::Api);
        }
        if req == format!("{base}/event") {
            return Some(WsRole::Event);
        }
    }
    None
}

async fn ws_upgrade_entry(
    State(st): State<WsServerState>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    ws: WebSocketUpgrade,
) -> Response {
    let hdr = headers.get("authorization").and_then(|v| v.to_str().ok());
    let q = query.get("access_token").map(|s| s.as_str());
    if !check_access_token(&st.cfg.access_token, hdr.or(q)) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }

    let Some(role) = resolve_ws_role(&st.cfg.path, st.cfg.role, uri.path()) else {
        return (StatusCode::BAD_REQUEST, "invalid OneBot WebSocket path").into_response();
    };

    let rt = Arc::clone(&st.runtime);
    let fmt = st.cfg.message_format;
    let report_self = st.cfg.report_self_message;
    let shut_tx = st.shutdown_tx.clone();
    ws.max_message_size(st.cfg.max_payload_bytes)
        .on_upgrade(move |socket| handle_ws_socket(socket, rt, role, fmt, report_self, shut_tx))
}

pub async fn handle_ws_socket(
    socket: WebSocket,
    runtime: Arc<OneBotRuntime>,
    role: WsRole,
    format: MessageFormat,
    report_self: bool,
    shutdown_tx: broadcast::Sender<()>,
) {
    let mut shutdown_rx = shutdown_tx.subscribe();
    drop(shutdown_tx);

    let (mut sink, mut stream) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<Message>(256);

    if role.pushes_events() {
        let self_id = runtime.session.bot_id();
        let online = runtime.session.is_online();
        for ev in [
            make_lifecycle_event(self_id, "connect", online),
            make_lifecycle_event(self_id, "enable", online),
            make_heartbeat_event(self_id, online, 30_000),
        ] {
            let _ = out_tx.send(Message::Text(ev.to_string().into())).await;
        }
    }

    let mut event_rx = runtime.subscribe_events();
    let out_events = out_tx.clone();
    let event_task = tokio::spawn(async move {
        if !role.pushes_events() {
            return;
        }
        let mut ping_ticker = tokio::time::interval(Duration::from_secs(30));
        ping_ticker.tick().await;
        loop {
            tokio::select! {
                _ = ping_ticker.tick() => {
                    if out_events.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break;
                    }
                }
                res = event_rx.recv() => {
                    let ev = match res {
                        Ok(ev) => ev,
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    };
                    let Some(shaped) = shape_event_for_adapter(&ev, format, report_self) else {
                        continue;
                    };
                    if out_events.send(Message::Text(shaped.to_string().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut sink_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let is_close = matches!(msg, Message::Close(_));
            if sink.send(msg).await.is_err() || is_close {
                break;
            }
        }
        let _ = sink.close().await;
    });

    let api_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_WS_API_TASKS));
    let mut api_tasks = JoinSet::new();
    let mut shutting_down = false;

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                shutting_down = true;
                break;
            }
            Some(_) = api_tasks.join_next(), if !api_tasks.is_empty() => {}
            maybe_frame = stream.next() => {
                let raw_text = match maybe_frame {
                    Some(Ok(Message::Text(text))) => {
                        if !role.accepts_api() {
                            continue;
                        }
                        text.to_string()
                    }
                    Some(Ok(Message::Binary(bin))) => {
                        if !role.accepts_api() {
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
                                if let Ok(json_str) = serde_json::to_string(&resp) {
                                    let _ = out_tx.send(Message::Text(json_str.into())).await;
                                }
                                continue;
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => continue,
                };

                let permit = tokio::select! {
                    _ = shutdown_rx.recv() => {
                        shutting_down = true;
                        break;
                    }
                    res = Arc::clone(&api_sem).acquire_owned() => match res {
                        Ok(p) => p,
                        Err(_) => break,
                    },
                };

                let rt = Arc::clone(&runtime);
                let reply_tx = out_tx.clone();
                api_tasks.spawn(async move {
                    let _permit = permit;
                    let resp = process_ws_api_text(&rt, &raw_text).await;
                    if let Ok(json_str) = serde_json::to_string(&resp) {
                        let _ = reply_tx.send(Message::Text(json_str.into())).await;
                    }
                });
            }
        }
    }

    event_task.abort();
    let _ = event_task.await;
    api_tasks.abort_all();
    while api_tasks.join_next().await.is_some() {}

    let sent_close = shutting_down && out_tx.try_send(Message::Close(None)).is_ok();
    drop(out_tx);
    if sent_close {
        let _ = tokio::time::timeout(Duration::from_millis(200), &mut sink_task).await;
    }
    sink_task.abort();
    let _ = sink_task.await;
}

pub async fn process_ws_api_text(runtime: &OneBotRuntime, raw: &str) -> ApiResponse {
    let parsed: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => {
            return ApiResponse::failed(RETCODE_BAD_REQUEST, format!("invalid JSON: {e}"), None);
        }
    };
    let echo = parsed.get("echo").cloned();
    let Some(action) = parsed.get("action").and_then(|v| v.as_str()) else {
        return ApiResponse::failed(RETCODE_BAD_REQUEST, "missing `action`", echo);
    };
    let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));
    runtime.invoke_action(action, params, echo).await
}
