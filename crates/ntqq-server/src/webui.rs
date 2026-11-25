use std::collections::HashMap;
use std::convert::Infallible;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use dashmap::DashMap;
use futures_util::StreamExt;
use ntqq_core::{BotEvent, IncomingMessage, MessageElement};
use ntqq_onebot::{OneBotConfig, action_catalog};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::wrappers::BroadcastStream;
use tower_http::cors::CorsLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::{ServeDir, ServeFile};

use crate::auth::{
    AuthService, GlobalGatewayConfig, LoginOutcome, UiAppearance, check_password_strength,
};
use crate::logging::LogHub;
use crate::manager::BotManager;
use crate::system::{collect_system_snapshot, dir_size_bytes};

pub struct AppState {
    pub auth: AuthService,
    pub manager: Arc<BotManager>,
    pub logs: Arc<LogHub>,
    pub work_dir: PathBuf,
    pub webui_dist: PathBuf,
    pub avatar_cache: DashMap<String, (String, Vec<u8>)>,
    pub http_client: reqwest::Client,
}

fn extract_token(headers: &HeaderMap) -> Option<String> {
    if let Some(t) = headers
        .get("x-snowluma-token")
        .and_then(|v| v.to_str().ok())
        && !t.trim().is_empty()
    {
        return Some(t.trim().to_string());
    }
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        && let Some(stripped) = auth.strip_prefix("Bearer ")
        && !stripped.trim().is_empty()
    {
        return Some(stripped.trim().to_string());
    }
    if let Some(cookie_hdr) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        for part in cookie_hdr.split(';') {
            if let Some((k, v)) = part.trim().split_once('=')
                && k.trim() == "snowluma_avatar_session"
                && !v.trim().is_empty()
            {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

async fn require_webui_auth(
    State(st): State<Arc<AppState>>,
    req: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let token = extract_token(req.headers()).unwrap_or_default();
    if !st.auth.validate_session(&token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "success": false, "message": "未登录或会话已过期" })),
        )
            .into_response();
    }
    next.run(req).await
}

pub fn build_webui_router(state: Arc<AppState>) -> Router {
    let public_api = Router::new()
        .route("/api/ui/public", get(get_public_ui))
        .route("/api/login", post(post_login))
        .route("/api/status", get(get_status));

    let protected_api = Router::new()
        .route("/api/logout", post(post_logout))
        .route("/api/auth/state", get(get_auth_state))
        .route("/api/auth/check-strength", post(post_check_strength))
        .route("/api/auth/change-password", post(post_change_password))
        .route("/api/auth/totp", get(get_totp_status))
        .route("/api/auth/totp/begin", post(post_totp_begin))
        .route("/api/auth/totp/confirm", post(post_totp_confirm))
        .route("/api/auth/totp/disable", post(post_totp_disable))
        .route("/api/ui", get(get_ui_prefs).post(post_ui_prefs))
        .route("/api/qq-list", get(get_qq_list))
        .route("/api/accounts", get(get_accounts))
        .route("/api/accounts/sandbox", post(post_create_sandbox))
        .route("/api/accounts/qrcode/create", post(post_create_qrcode))
        .route("/api/accounts/qrcode/{session_id}", get(get_qrcode_status))
        .route("/api/accounts/{uin}/connect", post(post_connect_account))
        .route(
            "/api/accounts/{uin}/disconnect",
            post(post_disconnect_account),
        )
        .route("/api/accounts/{uin}", delete(delete_account))
        .route("/api/connections", get(get_connections))
        .route("/api/state/stream", get(get_state_stream))
        .route(
            "/api/config/{uin}",
            get(get_onebot_config).post(post_onebot_config),
        )
        .route(
            "/api/global-config",
            get(get_global_config).post(post_global_config),
        )
        .route("/api/logs", get(get_logs))
        .route("/api/logs/stream", get(get_logs_stream))
        .route("/api/logs/level", get(get_logs_level).post(post_logs_level))
        .route("/api/logs/export/trace", get(get_logs_export))
        .route("/api/debug/actions", get(get_debug_actions))
        .route("/api/debug/invoke", post(post_debug_invoke))
        .route("/api/debug/simulate-event", post(post_debug_simulate_event))
        .route("/api/debug/upload", post(post_debug_upload))
        .route("/api/debug/stream", get(get_debug_stream))
        .route("/api/system", get(get_system_info))
        .route("/api/system/storage", get(get_storage_info))
        .route("/api/system/storage/cleanup", post(post_storage_cleanup))
        .route("/avatar/{uin}", get(get_avatar))
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            require_webui_auth,
        ));

    let index_file = state.webui_dist.join("index.html");
    let app = Router::new()
        .merge(public_api)
        .merge(protected_api)
        .layer(RequestBodyLimitLayer::new(64 * 1024 * 1024))
        .layer(CorsLayer::permissive())
        .with_state(Arc::clone(&state));

    if index_file.is_file() {
        let spa = ServeDir::new(&state.webui_dist).not_found_service(ServeFile::new(index_file));
        app.fallback_service(spa)
    } else {
        app.fallback(get(|| async {
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                "<!doctype html><html><body style='font-family:sans-serif;padding:2rem'>\
                 <h2>ntqq_protocol_rs WebUI Backend Running</h2>\
                 <p>Build frontend assets in <code>webui/</code> via <code>pnpm build</code>.</p>\
                 </body></html>",
            )
        }))
    }
}

// --- Handlers ---

async fn get_public_ui(State(st): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({ "appearance": st.auth.get_appearance() }))
}

async fn get_status() -> Json<Value> {
    Json(json!({ "status": "running", "version": env!("CARGO_PKG_VERSION") }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginPayload {
    password: String,
    totp: Option<String>,
    recovery_code: Option<String>,
}

async fn post_login(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<LoginPayload>,
) -> Response {
    let ip_key = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("local");

    match st.auth.login(
        ip_key,
        &body.password,
        body.totp.as_deref(),
        body.recovery_code.as_deref(),
    ) {
        LoginOutcome::Success {
            token,
            must_change_password,
        } => {
            let cookie =
                format!("snowluma_avatar_session={token}; HttpOnly; SameSite=Strict; Path=/avatar");
            (
                StatusCode::OK,
                [(header::SET_COOKIE, cookie)],
                Json(json!({
                    "success": true,
                    "token": token,
                    "mustChangePassword": must_change_password,
                })),
            )
                .into_response()
        }
        LoginOutcome::NeedsTotp => Json(json!({
            "success": false,
            "needsTotp": true,
            "message": "请输入双因素动态验证码",
        }))
        .into_response(),
        LoginOutcome::RateLimited => (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "success": false,
                "message": "登录失败次数过多，请 15 分钟后再试",
            })),
        )
            .into_response(),
        LoginOutcome::InvalidCredentials(msg) => (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn post_logout(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Json<Value> {
    if let Some(tok) = extract_token(&headers) {
        st.auth.logout(&tok);
    }
    Json(json!({ "success": true }))
}

async fn get_auth_state(State(st): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({
        "mustChangePassword": st.auth.must_change_password(),
        "totpEnabled": st.auth.totp_status(),
    }))
}

#[derive(Deserialize)]
struct StrengthReq {
    password: String,
}

async fn post_check_strength(Json(req): Json<StrengthReq>) -> Json<Value> {
    let (valid, rules) = check_password_strength(&req.password);
    Json(json!({ "valid": valid, "rules": rules }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordReq {
    old_password: String,
    new_password: String,
}

async fn post_change_password(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<ChangePasswordReq>,
) -> Response {
    let token = extract_token(&headers).unwrap_or_default();
    match st
        .auth
        .change_password(&token, &req.old_password, &req.new_password)
    {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_totp_status(State(st): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({ "enabled": st.auth.totp_status() }))
}

async fn post_totp_begin(State(st): State<Arc<AppState>>) -> Json<Value> {
    let (secret, otpauth_url) = st.auth.begin_totp();
    let svg = ntqq_core::wtlogin::render_qr_svg(&otpauth_url);
    Json(json!({
        "secret": secret,
        "otpauthUrl": otpauth_url,
        "qrSvg": svg,
    }))
}

#[derive(Deserialize)]
struct TotpConfirmReq {
    code: String,
}

async fn post_totp_confirm(
    State(st): State<Arc<AppState>>,
    Json(req): Json<TotpConfirmReq>,
) -> Response {
    match st.auth.confirm_totp(&req.code) {
        Ok(codes) => Json(json!({ "success": true, "recoveryCodes": codes })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn post_totp_disable(State(st): State<Arc<AppState>>) -> Json<Value> {
    st.auth.disable_totp();
    Json(json!({ "success": true }))
}

async fn get_ui_prefs(State(st): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({ "appearance": st.auth.get_appearance() }))
}

#[derive(Deserialize)]
struct UiPrefsUpdate {
    appearance: UiAppearance,
}

async fn post_ui_prefs(
    State(st): State<Arc<AppState>>,
    Json(body): Json<UiPrefsUpdate>,
) -> Json<Value> {
    let updated = st.auth.set_appearance(body.appearance);
    Json(json!({ "success": true, "appearance": updated }))
}

async fn get_qq_list(State(st): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({ "list": st.manager.qq_list().await }))
}

async fn get_accounts(State(st): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({ "list": st.manager.accounts_list().await }))
}

#[derive(Deserialize)]
struct CreateSandboxReq {
    uin: Option<i64>,
    nickname: Option<String>,
}

async fn post_create_sandbox(
    State(st): State<Arc<AppState>>,
    Json(req): Json<CreateSandboxReq>,
) -> Response {
    match st
        .manager
        .create_sandbox_account(req.uin, req.nickname)
        .await
    {
        Ok(acc) => Json(json!({ "success": true, "account": acc })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct CreateQrReq {
    protocol: Option<String>,
}

async fn post_create_qrcode(
    State(st): State<Arc<AppState>>,
    Json(req): Json<CreateQrReq>,
) -> Response {
    let proto = req.protocol.unwrap_or_else(|| "Linux".to_string());
    match st.manager.start_qr_login(&proto).await {
        Ok(snap) => Json(json!({ "success": true, "session": snap })).into_response(),
        Err(msg) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_qrcode_status(
    State(st): State<Arc<AppState>>,
    Path(session_id): Path<String>,
) -> Response {
    match st.manager.get_qr_session(&session_id) {
        Some(snap) => Json(json!({ "success": true, "session": snap })).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "message": "二维码会话不存在" })),
        )
            .into_response(),
    }
}

async fn post_connect_account(State(st): State<Arc<AppState>>, Path(uin): Path<i64>) -> Response {
    match st.manager.connect_account(uin).await {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn post_disconnect_account(
    State(st): State<Arc<AppState>>,
    Path(uin): Path<i64>,
) -> Response {
    match st.manager.disconnect_account(uin).await {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn delete_account(State(st): State<Arc<AppState>>, Path(uin): Path<i64>) -> Response {
    match st.manager.remove_account(uin).await {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_connections(State(st): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({ "list": st.manager.connections_list().await }))
}

async fn get_state_stream(State(st): State<Arc<AppState>>) -> Response {
    let qq_list = st.manager.qq_list().await;
    let accounts = st.manager.accounts_list().await;
    let conns = st.manager.connections_list().await;

    let boot = vec![
        Ok::<Event, Infallible>(Event::default().data(json!({ "kind": "ready" }).to_string())),
        Ok::<Event, Infallible>(
            Event::default().data(json!({ "resource": "qq-list", "data": qq_list }).to_string()),
        ),
        Ok::<Event, Infallible>(
            Event::default().data(json!({ "resource": "accounts", "data": accounts }).to_string()),
        ),
        Ok::<Event, Infallible>(
            Event::default().data(json!({ "resource": "connections", "data": conns }).to_string()),
        ),
    ];

    let rx = st.manager.subscribe_state();
    let live = BroadcastStream::new(rx).filter_map(|res| async move {
        let ev = res.ok()?;
        Some(Ok::<Event, Infallible>(
            Event::default().data(ev.to_string()),
        ))
    });

    Sse::new(futures_util::stream::iter(boot).chain(live))
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("ping"),
        )
        .into_response()
}

async fn get_onebot_config(State(st): State<Arc<AppState>>, Path(uin): Path<i64>) -> Response {
    let Some(acc) = st.manager.get_account(uin) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "message": "账号不存在" })),
        )
            .into_response();
    };
    let cfg = acc.onebot.get_config().await;
    Json(json!({ "config": cfg })).into_response()
}

async fn post_onebot_config(
    State(st): State<Arc<AppState>>,
    Path(uin): Path<i64>,
    Json(cfg): Json<OneBotConfig>,
) -> Response {
    match st.manager.update_account_config(uin, cfg.clone()).await {
        Ok((errors, adapters)) => Json(json!({
            "success": errors.is_empty(),
            "saved": true,
            "applied": errors.is_empty(),
            "reloaded": true,
            "message": if errors.is_empty() { "配置已保存并热重载生效" } else { "配置已保存，部分监听器绑定失败" },
            "errors": errors,
            "adapters": adapters,
            "config": cfg,
        }))
        .into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_global_config(State(st): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({ "config": st.auth.get_global_config() }))
}

async fn post_global_config(
    State(st): State<Arc<AppState>>,
    Json(cfg): Json<GlobalGatewayConfig>,
) -> Json<Value> {
    let saved = st.auth.set_global_config(cfg);
    st.manager.set_sign_url(Some(saved.sign_url.clone())).await;
    Json(json!({ "success": true, "config": saved }))
}

async fn get_logs(
    State(st): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let limit = query
        .get("limit")
        .and_then(|s| s.parse().ok())
        .unwrap_or(500);
    Json(json!({ "list": st.logs.recent(limit) }))
}

async fn get_logs_stream(State(st): State<Arc<AppState>>) -> Response {
    let boot = vec![Ok::<Event, Infallible>(
        Event::default().data(json!({ "type": "ready" }).to_string()),
    )];
    let rx = st.logs.subscribe();
    let live = BroadcastStream::new(rx).filter_map(|res| async move {
        let entry = res.ok()?;
        let s = serde_json::to_string(&entry).ok()?;
        Some(Ok::<Event, Infallible>(Event::default().data(s)))
    });
    Sse::new(futures_util::stream::iter(boot).chain(live))
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("ping"),
        )
        .into_response()
}

async fn get_logs_level(State(st): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({
        "level": st.logs.get_level(),
        "levels": ["trace", "debug", "info", "warn", "error"],
    }))
}

#[derive(Deserialize)]
struct SetLogLevelReq {
    level: String,
}

async fn post_logs_level(
    State(st): State<Arc<AppState>>,
    Json(req): Json<SetLogLevelReq>,
) -> Response {
    match st.logs.set_level(&req.level) {
        Ok(()) => Json(json!({ "success": true, "level": st.logs.get_level() })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_logs_export(State(st): State<Arc<AppState>>) -> Response {
    let content = st.logs.export_text();
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"ntqq_protocol_rs.log\"",
            ),
        ],
        content,
    )
        .into_response()
}

async fn get_debug_actions() -> Json<Value> {
    let actions = action_catalog();
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    let mut order: Vec<&'static str> = Vec::new();
    for a in &actions {
        if !counts.contains_key(a.category) {
            order.push(a.category);
        }
        *counts.entry(a.category).or_insert(0) += 1;
    }
    let categories: Vec<Value> = order
        .into_iter()
        .map(|cat| json!({ "category": cat, "count": counts[cat] }))
        .collect();

    Json(json!({
        "categories": categories,
        "actions": actions,
    }))
}

#[derive(Deserialize)]
struct DebugInvokeReq {
    uin: String,
    action: String,
    #[serde(default)]
    params: Value,
}

async fn post_debug_invoke(
    State(st): State<Arc<AppState>>,
    Json(req): Json<DebugInvokeReq>,
) -> Response {
    let Ok(uin) = req.uin.parse::<i64>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "failed", "retcode": 1400, "message": "无效账号 UIN" })),
        )
            .into_response();
    };
    let Some(acc) = st.manager.get_account(uin) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "status": "failed", "retcode": 1404, "message": "所选账号未加载" })),
        )
            .into_response();
    };
    let resp = acc
        .onebot
        .invoke_action(&req.action, req.params, None)
        .await;
    Json(resp).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimulateEventReq {
    uin: String,
    message_type: String,
    group_id: Option<i64>,
    sender_id: i64,
    sender_name: Option<String>,
    text: String,
}

async fn post_debug_simulate_event(
    State(st): State<Arc<AppState>>,
    Json(req): Json<SimulateEventReq>,
) -> Response {
    let Ok(uin) = req.uin.parse::<i64>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": "无效账号 UIN" })),
        )
            .into_response();
    };
    let Some(acc) = st.manager.get_account(uin) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "message": "账号不存在" })),
        )
            .into_response();
    };

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let is_group = req.message_type == "group";
    let seq = rand::random::<u32>() as u64;
    let nick = req
        .sender_name
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("User-{}", req.sender_id));

    acc.bot.emit_event(BotEvent::Message(IncomingMessage {
        is_group,
        group_id: if is_group {
            Some(req.group_id.unwrap_or(888_001))
        } else {
            None
        },
        group_name: "联调测试群".to_string(),
        sender_uin: req.sender_id,
        sender_uid: format!("u_sim_{}", req.sender_id),
        sender_name: nick.clone(),
        sender_card: nick,
        sender_level: 20,
        target_uin: uin,
        target_uid: String::new(),
        sequence: seq,
        client_sequence: seq,
        random: rand::random(),
        msg_uid: seq,
        time: now,
        elements: vec![MessageElement::Text { text: req.text }],
    }));

    Json(json!({ "success": true })).into_response()
}

async fn post_debug_upload(
    State(st): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
    body: axum::body::Bytes,
) -> Response {
    let raw_name = query
        .get("filename")
        .cloned()
        .unwrap_or_else(|| "upload.bin".to_string());
    let safe_name: String = raw_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '_' || *c == '-')
        .collect();
    let final_name = if safe_name.is_empty() {
        "upload.bin".to_string()
    } else {
        safe_name
    };

    let tmp_dir = st.work_dir.join("data").join("tmp_uploads");
    if let Err(e) = fs::create_dir_all(&tmp_dir) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "status": "failed", "message": e.to_string() })),
        )
            .into_response();
    }
    let path = tmp_dir.join(format!("{}_{}", rand::random::<u32>(), final_name));
    if let Err(e) = fs::write(&path, &body) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "status": "failed", "message": e.to_string() })),
        )
            .into_response();
    }

    Json(json!({
        "status": "ok",
        "path": path.to_string_lossy(),
        "size": body.len(),
    }))
    .into_response()
}

async fn get_debug_stream(State(st): State<Arc<AppState>>) -> Response {
    let boot = vec![Ok::<Event, Infallible>(
        Event::default().data(json!({ "kind": "ready" }).to_string()),
    )];
    let rx = st.manager.subscribe_debug();
    let live = BroadcastStream::new(rx).filter_map(|res| async move {
        let frame = res.ok()?;
        let s = serde_json::to_string(&frame).ok()?;
        Some(Ok::<Event, Infallible>(Event::default().data(s)))
    });
    Sse::new(futures_util::stream::iter(boot).chain(live))
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("ping"),
        )
        .into_response()
}

async fn get_system_info() -> Json<Value> {
    Json(serde_json::to_value(collect_system_snapshot()).unwrap_or_else(|_| json!({})))
}

async fn get_storage_info(State(st): State<Arc<AppState>>) -> Json<Value> {
    let tmp_dir = st.work_dir.join("data").join("tmp_uploads");
    let temp_bytes = dir_size_bytes(&tmp_dir);
    let logs_bytes = st.logs.export_text().len() as u64;

    let mut account_rows = Vec::new();
    let mut account_total = 0u64;
    for acc in st.manager.all_accounts() {
        let stats = acc.onebot.store.storage_stats();
        account_total += stats.total_bytes;
        let nick = acc.bot.nickname().await;
        account_rows.push(json!({
            "uin": acc.uin.to_string(),
            "nickname": nick,
            "online": acc.bot.is_online(),
            "totalBytes": stats.total_bytes,
            "messagesBytes": stats.messages_bytes,
            "mediaBytes": stats.media_bytes,
            "reactionsBytes": stats.reactions_bytes,
            "messageCount": stats.message_count,
        }));
    }

    Json(json!({
        "totals": {
            "managedBytes": account_total + temp_bytes + logs_bytes,
            "accountDataBytes": account_total,
            "temporaryBytes": temp_bytes,
            "logsBytes": logs_bytes,
        },
        "accounts": account_rows,
    }))
}

#[derive(Deserialize)]
struct StorageCleanupReq {
    scope: String,
    uin: Option<String>,
    category: Option<String>,
}

async fn post_storage_cleanup(
    State(st): State<Arc<AppState>>,
    Json(req): Json<StorageCleanupReq>,
) -> Response {
    match req.scope.as_str() {
        "logs" => {
            st.logs.clear();
            Json(json!({ "success": true })).into_response()
        }
        "temporary" => {
            let tmp_dir = st.work_dir.join("data").join("tmp_uploads");
            if tmp_dir.exists() {
                let _ = fs::remove_dir_all(&tmp_dir);
            }
            Json(json!({ "success": true })).into_response()
        }
        "account" => {
            let uin: i64 = req.uin.as_deref().and_then(|s| s.parse().ok()).unwrap_or(0);
            let cat = req.category.as_deref().unwrap_or("messages");
            let Some(acc) = st.manager.get_account(uin) else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "success": false, "message": "账号不存在" })),
                )
                    .into_response();
            };
            match acc.onebot.store.cleanup_category(cat) {
                Ok(()) => Json(json!({ "success": true })).into_response(),
                Err(e) => (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "success": false, "message": e.to_string() })),
                )
                    .into_response(),
            }
        }
        _ => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": "不支持的清理范围" })),
        )
            .into_response(),
    }
}

async fn get_avatar(State(st): State<Arc<AppState>>, Path(uin): Path<String>) -> Response {
    if let Some(cached) = st.avatar_cache.get(&uin) {
        let (ct, bytes) = cached.value().clone();
        return (StatusCode::OK, [(header::CONTENT_TYPE, ct)], bytes).into_response();
    }

    let url = format!("https://q1.qlogo.cn/g?b=qq&nk={uin}&s=100");
    if let Ok(resp) =
        tokio::time::timeout(Duration::from_secs(3), st.http_client.get(&url).send()).await
        && let Ok(r) = resp
        && r.status().is_success()
    {
        let ct = r
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/jpeg")
            .to_string();
        if let Ok(bytes) = r.bytes().await {
            let vec = bytes.to_vec();
            st.avatar_cache.insert(uin, (ct.clone(), vec.clone()));
            return (StatusCode::OK, [(header::CONTENT_TYPE, ct)], vec).into_response();
        }
    }

    // Crisp fallback SVG avatar
    let label: String = uin
        .chars()
        .rev()
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 80 80'>\
         <defs><linearGradient id='g' x1='0' y1='0' x2='1' y2='1'>\
         <stop offset='0%' stop-color='#0b57d0'/><stop offset='100%' stop-color='#6750a4'/>\
         </linearGradient></defs>\
         <rect width='80' height='80' rx='40' fill='url(#g)'/>\
         <text x='50%' y='54%' dominant-baseline='middle' text-anchor='middle' \
         fill='#fff' font-family='sans-serif' font-weight='700' font-size='28'>{label}</text>\
         </svg>"
    );
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "image/svg+xml")],
        svg,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn test_webui_auth_sandbox_and_debug_invoke() {
        let tmp = std::env::temp_dir().join(format!("ntqq_srv_test_{}", rand::random::<u32>()));
        let cfg_dir = tmp.join("config");
        let data_dir = tmp.join("data");

        let (auth, bootstrap_pwd) = AuthService::load_or_init(&cfg_dir).unwrap();
        let pwd = bootstrap_pwd.expect("fresh init must emit bootstrap password");
        let manager = BotManager::new(data_dir, cfg_dir);
        let logs = LogHub::new_standalone();

        let state = Arc::new(AppState {
            auth,
            manager: Arc::clone(&manager),
            logs,
            work_dir: tmp.clone(),
            webui_dist: tmp.join("dist"),
            avatar_cache: DashMap::new(),
            http_client: reqwest::Client::new(),
        });
        let router = build_webui_router(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{port}");

        // 1. Protected endpoint rejects unauthenticated request
        let unauth = client
            .get(format!("{base}/api/accounts"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status().as_u16(), 401);

        // 2. Login with bootstrap password
        let login_res: Value = client
            .post(format!("{base}/api/login"))
            .json(&json!({ "password": pwd }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(login_res["success"], true);
        let token = login_res["token"].as_str().unwrap().to_string();

        // 3. Create Sandbox Bot via WebUI API
        let sb_res: Value = client
            .post(format!("{base}/api/accounts/sandbox"))
            .header("X-SnowLuma-Token", &token)
            .json(&json!({ "uin": 10086999, "nickname": "VueBot" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sb_res["success"], true);
        assert_eq!(sb_res["account"]["status"], "online");

        // 4. Invoke OneBot action through `/api/debug/invoke`
        let inv_res: Value = client
            .post(format!("{base}/api/debug/invoke"))
            .header("X-SnowLuma-Token", &token)
            .json(&json!({
                "uin": "10086999",
                "action": "get_group_list",
                "params": {}
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(inv_res["retcode"], 0);
        assert_eq!(inv_res["data"][0]["group_id"], 888_001);

        manager.shutdown_all().await;
        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_e2e_spa_serving_and_onebot_http_pipeline() {
        let tmp = std::env::temp_dir().join(format!("ntqq_e2e_test_{}", rand::random::<u32>()));
        let cfg_dir = tmp.join("config");
        let data_dir = tmp.join("data");
        let dist_dir = tmp.join("dist");
        fs::create_dir_all(dist_dir.join("assets")).unwrap();
        fs::write(
            dist_dir.join("index.html"),
            "<!doctype html><html><head><title>SnowLagrange</title></head>\
             <body><div id=\"app\"></div></body></html>",
        )
        .unwrap();
        fs::write(dist_dir.join("assets").join("app.js"), "console.log('ok');").unwrap();

        let (auth, bootstrap_pwd) = AuthService::load_or_init(&cfg_dir).unwrap();
        let pwd = bootstrap_pwd.unwrap();
        let manager = BotManager::new(data_dir, cfg_dir);
        let logs = LogHub::new_standalone();

        let state = Arc::new(AppState {
            auth,
            manager: Arc::clone(&manager),
            logs,
            work_dir: tmp.clone(),
            webui_dist: dist_dir,
            avatar_cache: DashMap::new(),
            http_client: reqwest::Client::new(),
        });
        let router = build_webui_router(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let web_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ob_port = probe.local_addr().unwrap().port();
        drop(probe);

        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{web_port}");

        // 1. Root `/` and SPA deep route `/debug` serve built Vue index.html
        let root_html = client
            .get(format!("{base}/"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(root_html.contains("<div id=\"app\"></div>"));

        let spa_html = client
            .get(format!("{base}/debug"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(spa_html.contains("SnowLagrange"));

        // 2. Login and create Sandbox bot
        let login_res: Value = client
            .post(format!("{base}/api/login"))
            .json(&json!({ "password": pwd }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let token = login_res["token"].as_str().unwrap().to_string();

        let _sb: Value = client
            .post(format!("{base}/api/accounts/sandbox"))
            .header("X-SnowLuma-Token", &token)
            .json(&json!({ "uin": 10086777, "nickname": "E2EBot" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        // 3. Hot-reload OneBot v11 HTTP Server adapter via WebUI API
        let cfg_res: Value = client
            .post(format!("{base}/api/config/10086777"))
            .header("X-SnowLuma-Token", &token)
            .json(&json!({
                "networks": {
                    "httpServers": [{
                        "name": "e2e-http",
                        "enabled": true,
                        "host": "127.0.0.1",
                        "port": ob_port,
                        "path": "/",
                        "enableWebSocket": false,
                        "enableSse": true,
                        "maxPayloadBytes": 10485760,
                        "accessToken": "ob_secret_123",
                        "messageFormat": "array",
                        "reportSelfMessage": false
                    }],
                    "httpClients": [],
                    "wsServers": [],
                    "wsClients": []
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cfg_res["applied"], true);

        // 4. Call live OneBot v11 HTTP endpoint (`send_group_msg` + `get_msg`)
        let ob_base = format!("http://127.0.0.1:{ob_port}");
        let send_res: Value = client
            .post(format!("{ob_base}/send_group_msg"))
            .header("Authorization", "Bearer ob_secret_123")
            .json(&json!({
                "group_id": 888_001,
                "message": "[CQ:at,qq=20001] 端到端联调消息"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(send_res["retcode"], 0);
        let msg_id = send_res["data"]["message_id"].as_i64().unwrap();

        let get_res: Value = client
            .post(format!("{ob_base}/get_msg"))
            .header("Authorization", "Bearer ob_secret_123")
            .json(&json!({ "message_id": msg_id }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(get_res["retcode"], 0);
        assert_eq!(get_res["data"]["group_id"], 888_001);

        // 5. Simulate incoming group event and verify history storage
        let sim_res: Value = client
            .post(format!("{base}/api/debug/simulate-event"))
            .header("X-SnowLuma-Token", &token)
            .json(&json!({
                "uin": "10086777",
                "messageType": "group",
                "groupId": 888_001,
                "senderId": 20001,
                "senderName": "Alice",
                "text": "收到请回答"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sim_res["success"], true);
        tokio::time::sleep(Duration::from_millis(60)).await;

        let hist_res: Value = client
            .post(format!("{ob_base}/get_group_msg_history"))
            .header("Authorization", "Bearer ob_secret_123")
            .json(&json!({ "group_id": 888_001, "count": 10 }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(hist_res["retcode"], 0);
        assert!(hist_res["data"]["messages"].as_array().unwrap().len() >= 2);

        manager.shutdown_all().await;
        let _ = fs::remove_dir_all(&tmp);
    }
}
