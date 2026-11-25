use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::{DefaultBodyLimit, Path, Query, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use dashmap::DashMap;
use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;

use crate::adapters::check_access_token;
use crate::adapters::ws_server::handle_ws_socket;
use crate::config::{HttpServerConfig, WsRole};
use crate::converter::{make_heartbeat_event, make_lifecycle_event, shape_event_for_adapter};
use crate::instance::OneBotInstance;
use crate::types::{AdapterRuntimeStatus, ApiResponse, RETCODE_BAD_REQUEST, RETCODE_UNAUTHORIZED};

#[derive(Clone)]
struct HttpAdapterState {
    instance: Arc<OneBotInstance>,
    cfg: HttpServerConfig,
}

fn unauthorized_response(
    cfg: &HttpServerConfig,
    headers: &HeaderMap,
    query: &HashMap<String, String>,
) -> Option<Response> {
    let hdr = headers.get("authorization").and_then(|v| v.to_str().ok());
    let q = query.get("access_token").map(|s| s.as_str());
    let candidate = hdr.or(q);

    if check_access_token(&cfg.access_token, candidate) {
        None
    } else {
        let body = ApiResponse::failed(RETCODE_UNAUTHORIZED, "unauthorized", None);
        Some((StatusCode::UNAUTHORIZED, Json(body)).into_response())
    }
}

pub async fn spawn_http_server(
    instance: Arc<OneBotInstance>,
    cfg: HttpServerConfig,
    statuses: Arc<DashMap<String, AdapterRuntimeStatus>>,
    mut shutdown: broadcast::Receiver<()>,
) -> Result<(), String> {
    let bind_addr = format!("{}:{}", cfg.host, cfg.port);
    let listener = TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| format!("bind {bind_addr} failed: {e}"))?;
    let actual_addr = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or(bind_addr);

    let key = format!("httpServers:{}", cfg.name);
    statuses.insert(
        key.clone(),
        AdapterRuntimeStatus {
            name: cfg.name.clone(),
            kind: "httpServers".to_string(),
            status: "ok".to_string(),
            detail: format!("http://{actual_addr}{}", cfg.path),
            last_error: None,
            last_error_at: None,
        },
    );

    let state = HttpAdapterState {
        instance,
        cfg: cfg.clone(),
    };

    let inner = Router::new()
        .route("/", get(handle_root_get).post(handle_root_post))
        .route("/_events", get(handle_sse_events))
        .route("/{action}", get(handle_action_get).post(handle_action_post))
        .layer(DefaultBodyLimit::max(cfg.max_payload_bytes))
        .with_state(state);

    let base = cfg.path.trim_end_matches('/');
    let app = if base.is_empty() {
        inner
    } else {
        Router::new().nest(base, inner)
    };

    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown.recv().await;
            })
            .await;
    });

    Ok(())
}

async fn handle_root_get(
    State(st): State<HttpAdapterState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    if let Some(resp) = unauthorized_response(&st.cfg, &headers, &query) {
        return resp;
    }
    if st.cfg.enable_web_socket
        && let Ok(upgrade) = ws
    {
        let inst = Arc::clone(&st.instance);
        let fmt = st.cfg.message_format;
        let report_self = st.cfg.report_self_message;
        return upgrade
            .max_message_size(st.cfg.max_payload_bytes)
            .on_upgrade(move |socket| {
                handle_ws_socket(socket, inst, WsRole::Universal, fmt, report_self)
            });
    }
    let online = st.instance.bot.is_online();
    Json(ApiResponse::ok(json!({ "online": online }), None)).into_response()
}

async fn handle_root_post(
    State(st): State<HttpAdapterState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(resp) = unauthorized_response(&st.cfg, &headers, &query) {
        return resp;
    }
    let echo = body.get("echo").cloned();
    let Some(action) = body.get("action").and_then(|v| v.as_str()) else {
        return Json(ApiResponse::failed(
            RETCODE_BAD_REQUEST,
            "missing `action` field",
            echo,
        ))
        .into_response();
    };
    let params = body.get("params").cloned().unwrap_or_else(|| json!({}));
    let resp = st.instance.invoke_action(action, params, echo).await;
    Json(resp).into_response()
}

async fn handle_action_get(
    State(st): State<HttpAdapterState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    if let Some(resp) = unauthorized_response(&st.cfg, &headers, &query) {
        return resp;
    }
    if st.cfg.enable_web_socket
        && (action == "api" || action == "event" || action == "ws")
        && let Ok(upgrade) = ws
    {
        let role = match action.as_str() {
            "api" => WsRole::Api,
            "event" => WsRole::Event,
            _ => WsRole::Universal,
        };
        let inst = Arc::clone(&st.instance);
        let fmt = st.cfg.message_format;
        let report_self = st.cfg.report_self_message;
        return upgrade
            .max_message_size(st.cfg.max_payload_bytes)
            .on_upgrade(move |socket| handle_ws_socket(socket, inst, role, fmt, report_self));
    }

    let mut params = Map::new();
    let mut echo = None;
    for (k, v) in query {
        if k == "access_token" {
            continue;
        }
        if k == "echo" {
            echo = Some(Value::String(v));
            continue;
        }
        let parsed = serde_json::from_str::<Value>(&v).unwrap_or(Value::String(v));
        params.insert(k, parsed);
    }
    let resp = st
        .instance
        .invoke_action(&action, Value::Object(params), echo)
        .await;
    Json(resp).into_response()
}

async fn handle_action_post(
    State(st): State<HttpAdapterState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    body: axum::body::Bytes,
) -> Response {
    if let Some(resp) = unauthorized_response(&st.cfg, &headers, &query) {
        return resp;
    }

    let parsed: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => {
                return Json(ApiResponse::failed(
                    RETCODE_BAD_REQUEST,
                    format!("invalid JSON body: {e}"),
                    None,
                ))
                .into_response();
            }
        }
    };

    let echo = parsed.get("echo").cloned();
    let params = if let Some(inner) = parsed.get("params")
        && inner.is_object()
    {
        inner.clone()
    } else {
        parsed
    };

    let resp = st.instance.invoke_action(&action, params, echo).await;
    Json(resp).into_response()
}

async fn handle_sse_events(
    State(st): State<HttpAdapterState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Some(resp) = unauthorized_response(&st.cfg, &headers, &query) {
        return resp;
    }
    if !st.cfg.enable_sse {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::failed(
                404,
                "SSE disabled on this adapter",
                None,
            )),
        )
            .into_response();
    }

    let self_id = st.instance.bot.uin().await;
    let online = st.instance.bot.is_online();
    let fmt = st.cfg.message_format;
    let report_self = st.cfg.report_self_message;

    let boot = vec![
        Ok::<Event, Infallible>(
            Event::default().data(make_lifecycle_event(self_id, "connect", online).to_string()),
        ),
        Ok::<Event, Infallible>(
            Event::default().data(make_lifecycle_event(self_id, "enable", online).to_string()),
        ),
        Ok::<Event, Infallible>(
            Event::default().data(make_heartbeat_event(self_id, online, 30_000).to_string()),
        ),
    ];

    let rx = st.instance.subscribe_events();
    let live = BroadcastStream::new(rx).filter_map(move |res| async move {
        let ev = res.ok()?;
        let shaped = shape_event_for_adapter(&ev, fmt, report_self)?;
        Some(Ok::<Event, Infallible>(
            Event::default().data(shaped.to_string()),
        ))
    });

    let combined = futures_util::stream::iter(boot).chain(live);
    Sse::new(combined)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("ping"),
        )
        .into_response()
}
