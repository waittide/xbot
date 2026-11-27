use std::collections::HashMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use dashmap::DashMap;
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::task::JoinSet;

use super::util::{check_access_token, normalize_mount_path};
use super::ws_conn::handle_ws_socket;
use crate::config::{WsRole, WsServerConfig};
use crate::engine::Engine;
use crate::types::AdapterStatus;

#[derive(Clone)]
struct WsServerState {
    engine: Arc<Engine>,
    cfg: WsServerConfig,
    shutdown_tx: broadcast::Sender<()>,
}

pub async fn spawn_ws_server(
    engine: Arc<Engine>,
    cfg: WsServerConfig,
    statuses: Arc<DashMap<String, AdapterStatus>>,
    shutdown_tx: broadcast::Sender<()>,
    tasks: &mut JoinSet<()>,
) -> Result<(), String> {
    let bind_addr = format!("{}:{}", cfg.host, cfg.port);
    let listener = TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| format!("bind {bind_addr} failed: {e}"))?;
    let actual_addr = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or(bind_addr);

    let base = normalize_mount_path(&cfg.path);
    let display_path = if base.is_empty() { "/" } else { base.as_str() };

    statuses.insert(
        format!("wsServers:{}", cfg.name),
        AdapterStatus {
            name: cfg.name.clone(),
            kind: "wsServers".to_string(),
            status: "ok".to_string(),
            detail: format!("ws://{actual_addr}{display_path}"),
            last_error: None,
            last_error_at: None,
        },
    );

    let mut shutdown_rx = shutdown_tx.subscribe();
    let state = WsServerState {
        engine,
        cfg,
        shutdown_tx,
    };
    let app = Router::new()
        .fallback(get(ws_upgrade_entry))
        .with_state(state);

    tasks.spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.recv().await;
            })
            .await;
    });

    Ok(())
}

fn resolve_ws_role(base_path: &str, configured_role: WsRole, req_path: &str) -> Option<WsRole> {
    let base = normalize_mount_path(base_path);
    let req = normalize_mount_path(req_path);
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
    let q = query.get("access_token").map(String::as_str);
    if !check_access_token(&st.cfg.access_token, hdr.or(q)) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }

    let Some(role) = resolve_ws_role(&st.cfg.path, st.cfg.role, uri.path()) else {
        return (StatusCode::BAD_REQUEST, "invalid OneBot WebSocket path").into_response();
    };

    let eng = Arc::clone(&st.engine);
    let fmt = st.cfg.message_format;
    let report_self = st.cfg.report_self_message;
    let shut_tx = st.shutdown_tx.clone();
    ws.max_message_size(st.cfg.max_payload_bytes)
        .on_upgrade(move |socket| handle_ws_socket(socket, eng, role, fmt, report_self, shut_tx))
}
