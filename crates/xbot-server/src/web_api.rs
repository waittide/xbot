use std::collections::HashMap;
use std::convert::Infallible;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::rejection::ExtensionRejection;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use dashmap::DashMap;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::wrappers::BroadcastStream;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use xbot_adapter_qq::{
    PasswordStartRequest, PasswordStepResult, QqLoginManager, QrStartRequest, ReadyQqAccount,
};
use xbot_app::{AccountSummary, BotOrchestrator, CreateAccountCommand};
use xbot_domain::DomainError;
use xbot_infra::{
    AuthService, LogHub, LoginOutcome, UiAppearance, check_password_strength,
    collect_system_snapshot, dir_size_bytes,
};
use xbot_onebot::{OneBotConfig, action_catalog};

const MAX_AVATAR_CACHE_ENTRIES: usize = 512;

pub struct WebAppState {
    pub auth: AuthService,
    pub orchestrator: Arc<BotOrchestrator>,
    pub qq_login: Arc<QqLoginManager>,
    pub logs: Arc<LogHub>,
    pub work_dir: PathBuf,
    pub web_dist: PathBuf,
    pub avatar_cache: DashMap<String, (String, Vec<u8>)>,
    pub http_client: reqwest::Client,
}

fn extract_token(headers: &HeaderMap) -> Option<String> {
    for hdr_name in ["x-xbot-token", "x-snowluma-token"] {
        if let Some(t) = headers.get(hdr_name).and_then(|v| v.to_str().ok())
            && !t.trim().is_empty()
        {
            return Some(t.trim().to_string());
        }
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
                && k.trim() == "xbot_avatar_session"
                && !v.trim().is_empty()
            {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

async fn require_web_auth(
    State(st): State<Arc<WebAppState>>,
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

    if st.auth.must_change_password() {
        let method = req.method();
        let path = req.uri().path();
        let allowed = method == Method::GET
            || method == Method::HEAD
            || method == Method::OPTIONS
            || path.starts_with("/api/auth/")
            || path == "/api/logout"
            || path.starts_with("/api/ui");
        if !allowed {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "success": false,
                    "mustChangePassword": true,
                    "message": "请先修改初始管理员密码",
                })),
            )
                .into_response();
        }
    }

    next.run(req).await
}

fn build_cors_layer() -> Option<CorsLayer> {
    let raw = std::env::var("XBOT_CORS_ORIGIN").ok()?;
    let origins: Vec<HeaderValue> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "*")
        .filter_map(|s| HeaderValue::from_str(s).ok())
        .collect();
    if origins.is_empty() {
        return None;
    }
    Some(
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(origins))
            .allow_methods([
                Method::GET,
                Method::POST,
                Method::PUT,
                Method::DELETE,
                Method::OPTIONS,
            ])
            .allow_headers([
                header::CONTENT_TYPE,
                header::AUTHORIZATION,
                HeaderName::from_static("x-xbot-token"),
                HeaderName::from_static("x-snowluma-token"),
            ])
            .allow_credentials(true),
    )
}

pub fn build_web_router(state: Arc<WebAppState>) -> Router {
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
        .route("/api/protocols", get(get_protocols))
        .route("/api/accounts", get(get_accounts).post(post_create_account))
        .route("/api/accounts/sandbox", post(post_create_sandbox))
        .route("/api/accounts/qq/qrcode/start", post(post_qq_qrcode_start))
        .route(
            "/api/accounts/qq/qrcode/{session_id}",
            get(get_qq_qrcode_poll),
        )
        .route(
            "/api/accounts/qq/password/start",
            post(post_qq_password_start),
        )
        .route(
            "/api/accounts/qq/password/{session_id}/captcha",
            post(post_qq_password_captcha),
        )
        .route(
            "/api/accounts/qq/password/{session_id}/poll",
            get(get_qq_password_poll),
        )
        .route("/api/accounts/{id}/connect", post(post_connect_account))
        .route(
            "/api/accounts/{id}/disconnect",
            post(post_disconnect_account),
        )
        .route("/api/accounts/{id}", delete(delete_account))
        .route("/api/connections", get(get_connections))
        .route("/api/state/stream", get(get_state_stream))
        .route(
            "/api/config/{id}",
            get(get_onebot_config).post(post_onebot_config),
        )
        .route("/api/logs", get(get_logs))
        .route("/api/logs/stream", get(get_logs_stream))
        .route("/api/logs/level", get(get_logs_level).post(post_logs_level))
        .route("/api/logs/export/trace", get(get_logs_export))
        .route("/api/debug/actions", get(get_debug_actions))
        .route("/api/debug/invoke", post(post_debug_invoke))
        .route("/api/debug/simulate-event", post(post_debug_simulate_event))
        .route(
            "/api/debug/upload",
            post(post_debug_upload).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/debug/stream", get(get_debug_stream))
        .route("/api/system", get(get_system_info))
        .route("/api/system/storage", get(get_storage_info))
        .route("/api/system/storage/cleanup", post(post_storage_cleanup))
        .route("/avatar/{id}", get(get_avatar))
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            require_web_auth,
        ));

    let index_file = state.web_dist.join("index.html");
    let mut app = Router::new()
        .merge(public_api)
        .merge(protected_api)
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(Arc::clone(&state));

    if let Some(cors) = build_cors_layer() {
        app = app.layer(cors);
    }

    if index_file.is_file() {
        let spa = ServeDir::new(&state.web_dist).not_found_service(ServeFile::new(index_file));
        app.fallback_service(spa)
    } else {
        app.fallback(get(|| async {
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                "<!doctype html><html><body style='font-family:sans-serif;padding:2rem'>\
                 <h2>XBot Web Backend Running</h2>\
                 <p>Build frontend assets in <code>web/</code> via <code>pnpm run build</code>.</p>\
                 </body></html>",
            )
        }))
    }
}

async fn get_public_ui(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    Json(json!({ "appearance": st.auth.get_appearance() }))
}

async fn get_status() -> Json<Value> {
    Json(json!({
        "name": "xbot",
        "status": "running",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginPayload {
    password: String,
    totp: Option<String>,
    recovery_code: Option<String>,
}

fn extract_client_ip(headers: &HeaderMap, connect_info: Option<ConnectInfo<SocketAddr>>) -> String {
    let trust_proxy = std::env::var("XBOT_TRUST_PROXY")
        .map(|v| {
            let t = v.trim();
            t == "1" || t.eq_ignore_ascii_case("true")
        })
        .unwrap_or(false);

    if trust_proxy
        && let Some(xff) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return xff.to_string();
    }

    connect_info
        .map(|ConnectInfo(addr)| addr.ip().to_string())
        .unwrap_or_else(|| "local".to_string())
}

async fn post_login(
    State(st): State<Arc<WebAppState>>,
    connect_info: Result<ConnectInfo<SocketAddr>, ExtensionRejection>,
    headers: HeaderMap,
    Json(body): Json<LoginPayload>,
) -> Response {
    let ip_key = extract_client_ip(&headers, connect_info.ok());

    match st
        .auth
        .login(
            &ip_key,
            &body.password,
            body.totp.as_deref(),
            body.recovery_code.as_deref(),
        )
        .await
    {
        LoginOutcome::Success {
            token,
            must_change_password,
        } => {
            let cookie =
                format!("xbot_avatar_session={token}; HttpOnly; SameSite=Strict; Path=/avatar");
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

async fn post_logout(State(st): State<Arc<WebAppState>>, headers: HeaderMap) -> Response {
    if let Some(tok) = extract_token(&headers) {
        st.auth.logout(&tok);
    }
    let clear_cookie = "xbot_avatar_session=; Max-Age=0; HttpOnly; SameSite=Strict; Path=/avatar";
    (
        StatusCode::OK,
        [(header::SET_COOKIE, clear_cookie)],
        Json(json!({ "success": true })),
    )
        .into_response()
}

async fn get_auth_state(State(st): State<Arc<WebAppState>>) -> Json<Value> {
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
    State(st): State<Arc<WebAppState>>,
    headers: HeaderMap,
    Json(req): Json<ChangePasswordReq>,
) -> Response {
    let token = extract_token(&headers).unwrap_or_default();
    match st
        .auth
        .change_password(&token, &req.old_password, &req.new_password)
        .await
    {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_totp_status(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    Json(json!({ "enabled": st.auth.totp_status() }))
}

async fn post_totp_begin(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    let (secret, otpauth_url, svg) = st.auth.begin_totp();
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
    State(st): State<Arc<WebAppState>>,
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

#[derive(Default, Deserialize)]
#[serde(default)]
struct TotpDisableReq {
    password: Option<String>,
    code: Option<String>,
}

async fn post_totp_disable(
    State(st): State<Arc<WebAppState>>,
    payload: Option<Json<TotpDisableReq>>,
) -> Response {
    let req = payload.map(|Json(r)| r).unwrap_or_default();
    match st
        .auth
        .disable_totp(req.password.as_deref(), req.code.as_deref())
        .await
    {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_ui_prefs(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    Json(json!({ "appearance": st.auth.get_appearance() }))
}

#[derive(Deserialize)]
struct UiPrefsUpdate {
    appearance: UiAppearance,
}

async fn post_ui_prefs(
    State(st): State<Arc<WebAppState>>,
    Json(body): Json<UiPrefsUpdate>,
) -> Json<Value> {
    let updated = st.auth.set_appearance(body.appearance);
    Json(json!({ "success": true, "appearance": updated }))
}

pub fn redact_account_settings(settings: &Value) -> Value {
    match settings {
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                let is_secret = matches!(
                    k.as_str(),
                    "signServerToken"
                        | "sign_server_token"
                        | "signToken"
                        | "sign_token"
                        | "secret"
                        | "token"
                        | "accessToken"
                        | "access_token"
                        | "password"
                );
                if is_secret {
                    match v {
                        Value::String(s) if s.is_empty() => {
                            out.insert(k.clone(), Value::String(String::new()));
                        }
                        Value::Null => {
                            out.insert(k.clone(), Value::Null);
                        }
                        _ => {
                            out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                        }
                    }
                } else {
                    out.insert(k.clone(), redact_account_settings(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_account_settings).collect()),
        other => other.clone(),
    }
}

fn account_summary_json(orchestrator: &BotOrchestrator, summary: &AccountSummary) -> Value {
    let mut val = serde_json::to_value(summary).unwrap_or_else(|_| json!({}));
    if let Value::Object(ref mut map) = val {
        if let Some(existing_settings) = map.get("settings").cloned() {
            map.insert(
                "settings".to_string(),
                redact_account_settings(&existing_settings),
            );
        } else if let Ok(bot_id) = summary.bot_id.parse::<i64>()
            && let Some(bot) = orchestrator.get_bot(bot_id)
        {
            map.insert(
                "settings".to_string(),
                redact_account_settings(&bot.settings),
            );
        }
    }
    val
}

async fn accounts_list_json(orchestrator: &BotOrchestrator) -> Vec<Value> {
    let summaries = orchestrator.accounts_list().await;
    summaries
        .iter()
        .map(|s| account_summary_json(orchestrator, s))
        .collect()
}

fn redact_state_event_json(orchestrator: &BotOrchestrator, ev: &Value) -> Value {
    if ev.get("resource").and_then(Value::as_str) != Some("accounts") {
        return ev.clone();
    }
    let Some(arr) = ev.get("data").and_then(Value::as_array) else {
        return ev.clone();
    };
    let redacted_items: Vec<Value> = arr
        .iter()
        .map(|item| {
            let mut cloned = item.clone();
            if let Value::Object(ref mut map) = cloned {
                if let Some(existing) = map.get("settings").cloned() {
                    map.insert("settings".to_string(), redact_account_settings(&existing));
                } else if let Some(bot_id) = map
                    .get("botId")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse::<i64>().ok())
                    && let Some(bot) = orchestrator.get_bot(bot_id)
                {
                    map.insert(
                        "settings".to_string(),
                        redact_account_settings(&bot.settings),
                    );
                }
            }
            cloned
        })
        .collect();
    json!({
        "resource": "accounts",
        "data": redacted_items,
    })
}

async fn get_protocols(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    Json(json!({ "list": st.orchestrator.protocols() }))
}

async fn get_accounts(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    Json(json!({ "list": accounts_list_json(&st.orchestrator).await }))
}

async fn post_create_account(
    State(st): State<Arc<WebAppState>>,
    Json(cmd): Json<CreateAccountCommand>,
) -> Response {
    match st.orchestrator.create_account(cmd).await {
        Ok(acc) => Json(json!({
            "success": true,
            "account": account_summary_json(&st.orchestrator, &acc),
        }))
        .into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

fn qq_domain_err_status(err: &DomainError) -> StatusCode {
    match err {
        DomainError::InvalidInput { .. } => StatusCode::BAD_REQUEST,
        DomainError::NotFound(_) => StatusCode::NOT_FOUND,
        DomainError::Protocol(_) | DomainError::Offline(_) | DomainError::Storage(_) => {
            StatusCode::BAD_GATEWAY
        }
        DomainError::NotImplemented(_) | DomainError::UnsupportedOperation(_) => {
            StatusCode::NOT_IMPLEMENTED
        }
    }
}

async fn mount_ready_qq_account(
    orchestrator: &Arc<BotOrchestrator>,
    ready: ReadyQqAccount,
) -> Result<AccountSummary, String> {
    let session = ready.as_protocol_session();
    orchestrator
        .mount_authenticated_session(
            ready.bot_id,
            ready.nickname,
            "qq".to_string(),
            ready.auto_connect,
            ready.settings,
            session,
        )
        .await
}

async fn post_qq_qrcode_start(
    State(st): State<Arc<WebAppState>>,
    Json(req): Json<QrStartRequest>,
) -> Response {
    if req.bot_id.is_some_and(|id| id <= 0) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "message": "指定实例 ID 必须为正整数",
            })),
        )
            .into_response();
    }

    match st.qq_login.start_qr_login(req).await {
        Ok(res) => Json(json!({
            "success": true,
            "sessionId": res.session_id,
            "qrSvg": res.qr_svg,
            "qrUrl": res.qr_url,
            "expiresIn": res.expires_in,
        }))
        .into_response(),
        Err(err) => (
            qq_domain_err_status(&err),
            Json(json!({
                "success": false,
                "message": err.to_string(),
            })),
        )
            .into_response(),
    }
}

async fn get_qq_qrcode_poll(
    State(st): State<Arc<WebAppState>>,
    Path(session_id): Path<String>,
) -> Response {
    match st.qq_login.poll_qr_login(&session_id).await {
        Ok(mut poll) => {
            if let Some(ready) = poll.ready_account.take() {
                match mount_ready_qq_account(&st.orchestrator, ready).await {
                    Ok(summary) => {
                        let mut body = json!({
                            "success": true,
                            "sessionId": poll.session_id,
                            "state": "confirmed",
                            "account": account_summary_json(&st.orchestrator, &summary),
                        });
                        if let Some(uin) = poll.uin {
                            body["uin"] = json!(uin);
                        }
                        if let Some(nick) = poll.nickname {
                            body["nickname"] = json!(nick);
                        }
                        if let Some(msg) = poll.message {
                            body["message"] = json!(msg);
                        }
                        Json(body).into_response()
                    }
                    Err(msg) => (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({
                            "success": false,
                            "sessionId": poll.session_id,
                            "state": "error",
                            "message": msg,
                        })),
                    )
                        .into_response(),
                }
            } else {
                let mut body = json!({
                    "success": poll.state != "error",
                    "sessionId": poll.session_id,
                    "state": poll.state,
                });
                if let Some(uin) = poll.uin {
                    body["uin"] = json!(uin);
                }
                if let Some(nick) = poll.nickname {
                    body["nickname"] = json!(nick);
                }
                if let Some(msg) = poll.message {
                    body["message"] = json!(msg);
                }
                Json(body).into_response()
            }
        }
        Err(err) => (
            qq_domain_err_status(&err),
            Json(json!({
                "success": false,
                "sessionId": session_id,
                "state": "error",
                "message": err.to_string(),
            })),
        )
            .into_response(),
    }
}

async fn finalize_password_step_response(
    st: &Arc<WebAppState>,
    mut step: PasswordStepResult,
) -> Response {
    if let Some(ready) = step.ready_account.take() {
        return match mount_ready_qq_account(&st.orchestrator, ready).await {
            Ok(summary) => {
                let mut body = json!({
                    "success": true,
                    "state": "online",
                    "account": account_summary_json(&st.orchestrator, &summary),
                });
                if let Some(sid) = step.session_id {
                    body["sessionId"] = json!(sid);
                }
                if let Some(uin) = step.uin {
                    body["uin"] = json!(uin);
                }
                if let Some(nick) = step.nickname {
                    body["nickname"] = json!(nick);
                }
                if let Some(msg) = step.message {
                    body["message"] = json!(msg);
                }
                Json(body).into_response()
            }
            Err(msg) => {
                let mut body = json!({
                    "success": false,
                    "state": "failed",
                    "message": msg,
                });
                if let Some(sid) = step.session_id {
                    body["sessionId"] = json!(sid);
                }
                (StatusCode::INTERNAL_SERVER_ERROR, Json(body)).into_response()
            }
        };
    }

    let mut body = json!({
        "success": true,
        "state": step.state,
    });
    if let Some(sid) = step.session_id {
        body["sessionId"] = json!(sid);
    }
    if let Some(uin) = step.uin {
        body["uin"] = json!(uin);
    }
    if let Some(nick) = step.nickname {
        body["nickname"] = json!(nick);
    }
    if let Some(captcha_url) = step.captcha_url {
        body["captchaUrl"] = json!(captcha_url);
    }
    if let Some(verify_url) = step.verify_url {
        body["verifyUrl"] = json!(verify_url);
    }
    if let Some(qr_svg) = step.qr_svg {
        body["qrSvg"] = json!(qr_svg);
    }
    if let Some(msg) = step.message {
        body["message"] = json!(msg);
    }
    Json(body).into_response()
}

async fn post_qq_password_start(
    State(st): State<Arc<WebAppState>>,
    Json(req): Json<PasswordStartRequest>,
) -> Response {
    match st.qq_login.start_password_login(req).await {
        Ok(step) => finalize_password_step_response(&st, step).await,
        Err(err) => (
            qq_domain_err_status(&err),
            Json(json!({
                "success": false,
                "state": "failed",
                "message": err.to_string(),
            })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PasswordCaptchaRequest {
    ticket: String,
    #[serde(default, alias = "randstr")]
    rand_str: String,
}

async fn post_qq_password_captcha(
    State(st): State<Arc<WebAppState>>,
    Path(session_id): Path<String>,
    Json(req): Json<PasswordCaptchaRequest>,
) -> Response {
    match st
        .qq_login
        .submit_captcha(&session_id, &req.ticket, &req.rand_str)
        .await
    {
        Ok(step) => finalize_password_step_response(&st, step).await,
        Err(err) => (
            qq_domain_err_status(&err),
            Json(json!({
                "success": false,
                "sessionId": session_id,
                "state": "failed",
                "message": err.to_string(),
            })),
        )
            .into_response(),
    }
}

async fn get_qq_password_poll(
    State(st): State<Arc<WebAppState>>,
    Path(session_id): Path<String>,
) -> Response {
    match st.qq_login.poll_new_device(&session_id).await {
        Ok(step) => finalize_password_step_response(&st, step).await,
        Err(err) => (
            qq_domain_err_status(&err),
            Json(json!({
                "success": false,
                "sessionId": session_id,
                "state": "failed",
                "message": err.to_string(),
            })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct LegacySandboxReq {
    #[serde(alias = "uin")]
    bot_id: Option<i64>,
    nickname: Option<String>,
}

async fn post_create_sandbox(
    State(st): State<Arc<WebAppState>>,
    Json(req): Json<LegacySandboxReq>,
) -> Response {
    let cmd = CreateAccountCommand {
        protocol: "sandbox".to_string(),
        bot_id: req.bot_id,
        nickname: req.nickname,
        auto_connect: true,
        settings: json!({}),
    };
    match st.orchestrator.create_account(cmd).await {
        Ok(acc) => Json(json!({
            "success": true,
            "account": account_summary_json(&st.orchestrator, &acc),
        }))
        .into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn post_connect_account(State(st): State<Arc<WebAppState>>, Path(id): Path<i64>) -> Response {
    match st.orchestrator.connect_account(id).await {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn post_disconnect_account(
    State(st): State<Arc<WebAppState>>,
    Path(id): Path<i64>,
) -> Response {
    match st.orchestrator.disconnect_account(id).await {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn delete_account(State(st): State<Arc<WebAppState>>, Path(id): Path<i64>) -> Response {
    match st.orchestrator.remove_account(id).await {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_connections(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    Json(json!({ "list": st.orchestrator.connections_list().await }))
}

async fn get_state_stream(State(st): State<Arc<WebAppState>>) -> Response {
    let accounts = accounts_list_json(&st.orchestrator).await;
    let conns = st.orchestrator.connections_list().await;

    let boot = vec![
        Ok::<Event, Infallible>(Event::default().data(json!({ "kind": "ready" }).to_string())),
        Ok::<Event, Infallible>(
            Event::default().data(json!({ "resource": "accounts", "data": accounts }).to_string()),
        ),
        Ok::<Event, Infallible>(
            Event::default().data(json!({ "resource": "connections", "data": conns }).to_string()),
        ),
    ];

    let rx = st.orchestrator.subscribe_state();
    let orch = Arc::clone(&st.orchestrator);
    let live = BroadcastStream::new(rx).filter_map(move |res| {
        let orch = Arc::clone(&orch);
        async move {
            let ev = res.ok()?;
            let redacted = redact_state_event_json(&orch, &ev);
            Some(Ok::<Event, Infallible>(
                Event::default().data(redacted.to_string()),
            ))
        }
    });

    Sse::new(futures_util::stream::iter(boot).chain(live))
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("ping"),
        )
        .into_response()
}

async fn get_onebot_config(State(st): State<Arc<WebAppState>>, Path(id): Path<i64>) -> Response {
    let Some(bot) = st.orchestrator.get_bot(id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "message": "实例不存在" })),
        )
            .into_response();
    };
    let cfg = bot.onebot.get_config().await;
    Json(json!({ "config": cfg })).into_response()
}

async fn post_onebot_config(
    State(st): State<Arc<WebAppState>>,
    Path(id): Path<i64>,
    Json(cfg): Json<OneBotConfig>,
) -> Response {
    match st.orchestrator.update_gateway_config(id, cfg.clone()).await {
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

async fn get_logs(
    State(st): State<Arc<WebAppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let limit = query
        .get("limit")
        .and_then(|s| s.parse().ok())
        .unwrap_or(500);
    Json(json!({ "list": st.logs.recent(limit) }))
}

async fn get_logs_stream(State(st): State<Arc<WebAppState>>) -> Response {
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

async fn get_logs_level(State(st): State<Arc<WebAppState>>) -> Json<Value> {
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
    State(st): State<Arc<WebAppState>>,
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

async fn get_logs_export(State(st): State<Arc<WebAppState>>) -> Response {
    let content = st.logs.export_text();
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"xbot.log\"",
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
    #[serde(alias = "uin")]
    bot_id: String,
    action: String,
    #[serde(default)]
    params: Value,
}

async fn post_debug_invoke(
    State(st): State<Arc<WebAppState>>,
    Json(req): Json<DebugInvokeReq>,
) -> Response {
    let Ok(id) = req.bot_id.parse::<i64>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "failed", "retcode": 1400, "message": "无效机器人实例 ID" })),
        )
            .into_response();
    };
    let Some(bot) = st.orchestrator.get_bot(id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "status": "failed", "retcode": 1404, "message": "所选实例未加载" })),
        )
            .into_response();
    };
    let resp = bot
        .onebot
        .invoke_action(&req.action, req.params, None)
        .await;
    Json(resp).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimulateEventReq {
    #[serde(alias = "uin")]
    bot_id: String,
    message_type: String,
    group_id: Option<i64>,
    sender_id: i64,
    sender_name: Option<String>,
    text: String,
}

async fn post_debug_simulate_event(
    State(st): State<Arc<WebAppState>>,
    Json(req): Json<SimulateEventReq>,
) -> Response {
    let Ok(id) = req.bot_id.parse::<i64>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": "无效实例 ID" })),
        )
            .into_response();
    };
    match st.orchestrator.simulate_inbound_message(
        id,
        req.message_type == "group",
        req.group_id,
        req.sender_id,
        req.sender_name,
        req.text,
    ) {
        Ok(()) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn post_debug_upload(
    State(st): State<Arc<WebAppState>>,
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

async fn get_debug_stream(State(st): State<Arc<WebAppState>>) -> Response {
    let boot = vec![Ok::<Event, Infallible>(
        Event::default().data(json!({ "kind": "ready" }).to_string()),
    )];
    let rx = st.orchestrator.subscribe_debug();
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

async fn get_storage_info(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    let tmp_dir = st.work_dir.join("data").join("tmp_uploads");
    let temp_bytes = dir_size_bytes(&tmp_dir);
    let logs_bytes = st.logs.export_text().len() as u64;

    let mut account_rows = Vec::new();
    let mut account_total = 0u64;
    for bot in st.orchestrator.all_bots() {
        let stats = bot.store.storage_stats();
        account_total += stats.total_bytes;
        let nick = bot.session.nickname().await;
        account_rows.push(json!({
            "botId": bot.bot_id.to_string(),
            "nickname": nick,
            "protocol": bot.protocol,
            "online": bot.session.is_online(),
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
#[serde(rename_all = "camelCase")]
struct StorageCleanupReq {
    scope: String,
    #[serde(alias = "uin")]
    bot_id: Option<String>,
    category: Option<String>,
}

async fn post_storage_cleanup(
    State(st): State<Arc<WebAppState>>,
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
            let id: i64 = req
                .bot_id
                .as_deref()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let cat = req.category.as_deref().unwrap_or("messages");
            let Some(bot) = st.orchestrator.get_bot(id) else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "success": false, "message": "实例不存在" })),
                )
                    .into_response();
            };
            match bot.store.cleanup_category(cat) {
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

fn escape_svg_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

async fn get_avatar(State(st): State<Arc<WebAppState>>, Path(id): Path<String>) -> Response {
    if let Some(cached) = st.avatar_cache.get(&id) {
        let (ct, bytes) = cached.value().clone();
        if ct.contains("svg") {
            return (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, ct),
                    (
                        header::CONTENT_SECURITY_POLICY,
                        "default-src 'none'; style-src 'unsafe-inline'".to_string(),
                    ),
                ],
                bytes,
            )
                .into_response();
        }
        return (StatusCode::OK, [(header::CONTENT_TYPE, ct)], bytes).into_response();
    }

    if let Ok(id_i64) = id.parse::<i64>()
        && id_i64 > 0
        && st
            .orchestrator
            .get_bot(id_i64)
            .is_some_and(|bot| bot.protocol == "qq")
        && st.avatar_cache.len() < MAX_AVATAR_CACHE_ENTRIES
    {
        let qlogo_url = format!("https://q1.qlogo.cn/g?b=qq&nk={id_i64}&s=640");
        if let Ok(resp) = st
            .http_client
            .get(&qlogo_url)
            .timeout(Duration::from_secs(3))
            .send()
            .await
            && resp.status().is_success()
        {
            let ct = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| s.starts_with("image/") && !s.contains("svg"))
                .unwrap_or("image/jpeg")
                .to_string();
            if let Ok(bytes) = resp.bytes().await
                && !bytes.is_empty()
                && bytes.len() <= 2 * 1024 * 1024
            {
                let vec_bytes = bytes.to_vec();
                if st.avatar_cache.len() < MAX_AVATAR_CACHE_ENTRIES {
                    st.avatar_cache
                        .insert(id.clone(), (ct.clone(), vec_bytes.clone()));
                }
                return (StatusCode::OK, [(header::CONTENT_TYPE, ct)], vec_bytes).into_response();
            }
        }
    }

    let raw_label: String = id
        .chars()
        .rev()
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let label = escape_svg_text(&raw_label);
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
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'unsafe-inline'",
            ),
        ],
        svg,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use xbot_adapter_qq::QqProtocolFactory;
    use xbot_adapter_sandbox::SandboxProtocolFactory;
    use xbot_app::ProtocolRegistry;
    use xbot_infra::FileAccountRepository;

    #[tokio::test]
    async fn test_xbot_multi_protocol_registry_and_onebot_pipeline() {
        let tmp = std::env::temp_dir().join(format!("xbot_e2e_test_{}", rand::random::<u32>()));
        let cfg_dir = tmp.join("config");
        let data_dir = tmp.join("data");
        let dist_dir = tmp.join("web_dist");
        fs::create_dir_all(dist_dir.join("assets")).unwrap();
        fs::write(
            dist_dir.join("index.html"),
            "<!doctype html><html><head><title>XBot</title></head>\
             <body><div id=\"app\"></div></body></html>",
        )
        .unwrap();

        let (auth, bootstrap_pwd) = AuthService::load_or_init(&cfg_dir).unwrap();
        let pwd = bootstrap_pwd.unwrap();

        let registry = ProtocolRegistry::new();
        registry.register(SandboxProtocolFactory);
        registry.register(QqProtocolFactory::new(data_dir.clone()));

        let qq_login = QqLoginManager::new(data_dir.clone());
        let repo = Arc::new(FileAccountRepository::new(data_dir, cfg_dir));
        let orchestrator = BotOrchestrator::new(repo, registry);
        let logs = LogHub::new_standalone();

        let state = Arc::new(WebAppState {
            auth,
            orchestrator: Arc::clone(&orchestrator),
            qq_login,
            logs,
            work_dir: tmp.clone(),
            web_dist: dist_dir,
            avatar_cache: DashMap::new(),
            http_client: reqwest::Client::new(),
        });
        let router = build_web_router(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let web_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ob_port = probe.local_addr().unwrap().port();
        drop(probe);

        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{web_port}");

        // 1. SPA `/` & `/debug` serve `web_dist/index.html`
        let spa_html = client
            .get(format!("{base}/debug"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(spa_html.contains("<title>XBot</title>"));

        // 2. Login
        let login_res: Value = client
            .post(format!("{base}/api/login"))
            .json(&json!({ "password": pwd }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(login_res["mustChangePassword"], true);
        let token = login_res["token"].as_str().unwrap().to_string();

        // 3. Query registered DDD southbound protocols (`sandbox` + `qq`) - GET is allowed while mustChangePassword=true
        let protos_res: Value = client
            .get(format!("{base}/api/protocols"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let protos_list = protos_res["list"].as_array().unwrap();
        assert_eq!(protos_list.len(), 2);
        let qq_proto = protos_list.iter().find(|p| p["id"] == "qq").unwrap();
        assert_eq!(qq_proto["implemented"], true);
        assert_eq!(qq_proto["displayName"], "QQ (NTQQ Linux/PC)");

        // 3b. Verify mutating endpoints return 403 Forbidden while mustChangePassword=true
        let blocked_resp = client
            .post(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "protocol": "sandbox",
                "botId": 99999,
                "nickname": "Blocked",
                "autoConnect": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked_resp.status(), StatusCode::FORBIDDEN);
        let blocked_json: Value = blocked_resp.json().await.unwrap();
        assert_eq!(blocked_json["success"], false);
        assert_eq!(blocked_json["mustChangePassword"], true);

        // 3c. Change initial admin password via `/api/auth/change-password`
        let chg_resp = client
            .post(format!("{base}/api/auth/change-password"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "oldPassword": pwd,
                "newPassword": "NewAdminPassword#2026"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(chg_resp.status(), StatusCode::OK);
        let chg_json: Value = chg_resp.json().await.unwrap();
        assert_eq!(chg_json["success"], true);

        // 4. Create offline QQ account (`autoConnect: false` -> `"offline"`) and missing-keystore QQ account (`autoConnect: true` -> `"error"`)
        let qq_offline_res: Value = client
            .post(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "protocol": "qq",
                "botId": 10000,
                "nickname": "QQ-Offline",
                "autoConnect": false,
                "settings": {
                    "subProtocol": "Linux",
                    "deviceName": "XBot-Linux",
                    "signServerUrl": "http://127.0.0.1:13006/sign/sec-sign",
                    "signServerToken": "plain_bearer_token_do_not_leak",
                    "secret": "webhook_secret_do_not_leak"
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(qq_offline_res["success"], true);
        assert_eq!(qq_offline_res["account"]["protocol"], "qq");
        assert_eq!(qq_offline_res["account"]["protocolImplemented"], true);
        assert_eq!(qq_offline_res["account"]["status"], "offline");
        assert_eq!(
            qq_offline_res["account"]["settings"]["signServerUrl"],
            "http://127.0.0.1:13006/sign/sec-sign"
        );
        assert_eq!(
            qq_offline_res["account"]["settings"]["signServerToken"],
            "[REDACTED]"
        );
        assert_eq!(
            qq_offline_res["account"]["settings"]["secret"],
            "[REDACTED]"
        );

        let accounts_list_res: Value = client
            .get(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let qq_offline_in_list = accounts_list_res["list"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["botId"] == "10000")
            .expect("offline qq account listed");
        assert_eq!(
            qq_offline_in_list["settings"]["signServerToken"],
            "[REDACTED]"
        );
        assert_eq!(
            orchestrator
                .get_bot(10000)
                .unwrap()
                .settings
                .get("signServerToken")
                .and_then(Value::as_str),
            Some("plain_bearer_token_do_not_leak")
        );

        let qq_res: Value = client
            .post(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "protocol": "qq",
                "botId": 10001,
                "nickname": "QQ-NoKeystore",
                "autoConnect": true,
                "settings": { "subProtocol": "Linux" }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(qq_res["success"], true);
        assert_eq!(qq_res["account"]["protocol"], "qq");
        assert_eq!(qq_res["account"]["protocolImplemented"], true);
        assert_eq!(qq_res["account"]["status"], "error");

        // 5. Create Sandbox account and hot-reload OneBot v11 HTTP server
        let sb_res: Value = client
            .post(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "protocol": "sandbox",
                "botId": 10086777,
                "nickname": "XBot-Sandbox",
                "autoConnect": true
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sb_res["account"]["status"], "online");

        let cfg_res: Value = client
            .post(format!("{base}/api/config/10086777"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "networks": {
                    "httpServers": [{
                        "name": "xbot-http",
                        "enabled": true,
                        "host": "127.0.0.1",
                        "port": ob_port,
                        "path": "/",
                        "enableWebSocket": false,
                        "enableSse": true,
                        "maxPayloadBytes": 10485760,
                        "accessToken": "xbot_secret",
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

        // 6. Call live Northbound OneBot v11 HTTP endpoint
        let ob_base = format!("http://127.0.0.1:{ob_port}");
        let send_res: Value = client
            .post(format!("{ob_base}/send_group_msg"))
            .bearer_auth("xbot_secret")
            .json(&json!({
                "group_id": 888_001,
                "message": "[CQ:at,qq=20001] XBot DDD 网关消息"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(send_res["retcode"], 0);

        orchestrator.shutdown_all().await;
        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_web_security_rate_limit_totp_disable_limits_logout_and_avatar_csp() {
        let tmp = std::env::temp_dir().join(format!("xbot_sec_test_{}", rand::random::<u32>()));
        let cfg_dir = tmp.join("config");
        let data_dir = tmp.join("data");
        let dist_dir = tmp.join("web_dist");
        fs::create_dir_all(&dist_dir).unwrap();

        let (auth, bootstrap_pwd) = AuthService::load_or_init(&cfg_dir).unwrap();
        let pwd = bootstrap_pwd.unwrap();

        let registry = ProtocolRegistry::new();
        registry.register(SandboxProtocolFactory);
        let qq_login = QqLoginManager::new(data_dir.clone());
        let repo = Arc::new(FileAccountRepository::new(data_dir, cfg_dir));
        let orchestrator = BotOrchestrator::new(repo, registry);
        let logs = LogHub::new_standalone();

        let state = Arc::new(WebAppState {
            auth,
            orchestrator: Arc::clone(&orchestrator),
            qq_login,
            logs,
            work_dir: tmp.clone(),
            web_dist: dist_dir,
            avatar_cache: DashMap::new(),
            http_client: reqwest::Client::new(),
        });
        let router = build_web_router(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let web_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{web_port}");

        // 1. Default restrictive CORS emits no wildcard Access-Control-Allow-Origin
        let status_resp = client
            .get(format!("{base}/api/status"))
            .header("Origin", "https://evil.example")
            .send()
            .await
            .unwrap();
        assert!(
            status_resp
                .headers()
                .get("access-control-allow-origin")
                .is_none()
        );

        // 2. Login and change initial password so protected POST endpoints are unlocked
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

        let new_pwd = "SecTestPassword#2026";
        let chg = client
            .post(format!("{base}/api/auth/change-password"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "oldPassword": pwd, "newPassword": new_pwd }))
            .send()
            .await
            .unwrap();
        assert_eq!(chg.status(), StatusCode::OK);

        // 3. Body size limits: >64 KiB rejected on standard JSON endpoint (413), >64 KiB allowed on /api/debug/upload
        let big_str = "A".repeat(80 * 1024);
        let too_large_resp = client
            .post(format!("{base}/api/auth/check-strength"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "password": big_str }))
            .send()
            .await
            .unwrap();
        assert_eq!(too_large_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let upload_bytes = vec![0x42u8; 100 * 1024];
        let upload_resp = client
            .post(format!("{base}/api/debug/upload?filename=test.bin"))
            .header("X-XBot-Token", &token)
            .body(upload_bytes)
            .send()
            .await
            .unwrap();
        assert_eq!(upload_resp.status(), StatusCode::OK);

        // 4. Avatar SVG escapes XML characters and sets strict CSP header
        let avatar_resp = client
            .get(format!("{base}/avatar/id%3C%22"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(avatar_resp.status(), StatusCode::OK);
        assert_eq!(
            avatar_resp
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("default-src 'none'; style-src 'unsafe-inline'")
        );
        let svg_body = avatar_resp.text().await.unwrap();
        assert!(svg_body.contains("&lt;&quot;"));
        assert!(!svg_body.contains("<\""));

        // 5. POST /api/auth/totp/disable requires valid password or non-replayed TOTP code (400 otherwise)
        let dis_empty = client
            .post(format!("{base}/api/auth/totp/disable"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(dis_empty.status(), StatusCode::BAD_REQUEST);

        let dis_bad = client
            .post(format!("{base}/api/auth/totp/disable"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "password": "wrong" }))
            .send()
            .await
            .unwrap();
        assert_eq!(dis_bad.status(), StatusCode::BAD_REQUEST);

        let dis_ok = client
            .post(format!("{base}/api/auth/totp/disable"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "password": new_pwd }))
            .send()
            .await
            .unwrap();
        assert_eq!(dis_ok.status(), StatusCode::OK);

        // 6. Logout clears xbot_avatar_session cookie with Max-Age=0 and invalidates session
        let logout_resp = client
            .post(format!("{base}/api/logout"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(logout_resp.status(), StatusCode::OK);
        let set_cookie = logout_resp
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        assert!(set_cookie.contains("xbot_avatar_session="));
        assert!(set_cookie.contains("Max-Age=0"));

        let after_logout = client
            .get(format!("{base}/api/auth/state"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);

        // 7. Spoofed X-Forwarded-For headers do NOT bypass peer-IP rate limiting when XBOT_TRUST_PROXY is unset
        for idx in 0..5 {
            let r = client
                .post(format!("{base}/api/login"))
                .header("X-Forwarded-For", format!("203.0.113.{idx}"))
                .json(&json!({ "password": "wrong_password" }))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        }
        let blocked_login = client
            .post(format!("{base}/api/login"))
            .header("X-Forwarded-For", "198.51.100.99")
            .json(&json!({ "password": new_pwd }))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked_login.status(), StatusCode::TOO_MANY_REQUESTS);

        orchestrator.shutdown_all().await;
        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_qq_protocol_session_mounting_remount_and_login_endpoints() {
        use xbot_adapter_sandbox::SandboxSession;
        use xbot_domain::ProtocolSession;

        let tmp = std::env::temp_dir().join(format!("xbot_qq_api_test_{}", rand::random::<u32>()));
        let cfg_dir = tmp.join("config");
        let data_dir = tmp.join("data");
        let dist_dir = tmp.join("web_dist");
        fs::create_dir_all(&dist_dir).unwrap();

        // Pick a local closed port so MSF connect failures return immediately without external network I/O
        let closed_probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_msf_addr = closed_probe.local_addr().unwrap().to_string();
        drop(closed_probe);

        let (auth, bootstrap_pwd) = AuthService::load_or_init(&cfg_dir).unwrap();
        let pwd = bootstrap_pwd.unwrap();

        let registry = ProtocolRegistry::new();
        registry.register(SandboxProtocolFactory);
        registry.register(QqProtocolFactory::new(data_dir.clone()));

        let qq_login = QqLoginManager::with_options(
            data_dir.clone(),
            Duration::from_secs(300),
            32,
            Some(closed_msf_addr),
            None,
        );
        let repo = Arc::new(FileAccountRepository::new(data_dir, cfg_dir));
        let orchestrator = BotOrchestrator::new(repo, registry);
        let logs = LogHub::new_standalone();

        let state = Arc::new(WebAppState {
            auth,
            orchestrator: Arc::clone(&orchestrator),
            qq_login,
            logs,
            work_dir: tmp.clone(),
            web_dist: dist_dir,
            avatar_cache: DashMap::new(),
            http_client: reqwest::Client::new(),
        });
        let router = build_web_router(Arc::clone(&state));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let web_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let ob_probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ob_port = ob_probe.local_addr().unwrap().port();
        drop(ob_probe);

        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{web_port}");

        // 1. Login and verify /api/protocols advertises qq (implemented: true) with expected fields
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

        let protos: Value = client
            .get(format!("{base}/api/protocols"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let qq_desc = protos["list"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "qq")
            .expect("qq protocol registered");
        assert_eq!(qq_desc["implemented"], true);
        assert_eq!(qq_desc["displayName"], "QQ (NTQQ Linux/PC)");
        assert_eq!(qq_desc["badge"], "Linux / PC");
        let field_keys: Vec<&str> = qq_desc["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["key"].as_str())
            .collect();
        assert_eq!(
            field_keys,
            vec![
                "subProtocol",
                "signServerUrl",
                "signServerToken",
                "deviceName"
            ]
        );

        // 2. Verify must_change_password blocks mutating QQ login routes with 403 Forbidden
        let blocked_qr = client
            .post(format!("{base}/api/accounts/qq/qrcode/start"))
            .header("X-XBot-Token", &token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked_qr.status(), StatusCode::FORBIDDEN);

        // Unlock by updating initial admin password
        let chg = client
            .post(format!("{base}/api/auth/change-password"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "oldPassword": pwd,
                "newPassword": "QqIntegrationPwd#2026"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(chg.status(), StatusCode::OK);

        // 3. Verify invalid inputs & missing/unreachable QR and password login sessions return clean errors
        let bad_qr_id = client
            .post(format!("{base}/api/accounts/qq/qrcode/start"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "botId": -1 }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_qr_id.status(), StatusCode::BAD_REQUEST);
        let bad_qr_json: Value = bad_qr_id.json().await.unwrap();
        assert_eq!(bad_qr_json["success"], false);

        let unreach_qr = client
            .post(format!("{base}/api/accounts/qq/qrcode/start"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "subProtocol": "Linux" }))
            .send()
            .await
            .unwrap();
        assert_eq!(unreach_qr.status(), StatusCode::BAD_GATEWAY);
        let unreach_qr_json: Value = unreach_qr.json().await.unwrap();
        assert_eq!(unreach_qr_json["success"], false);

        let missing_qr = client
            .get(format!("{base}/api/accounts/qq/qrcode/missing_qr_sid"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(missing_qr.status(), StatusCode::NOT_FOUND);
        let missing_qr_json: Value = missing_qr.json().await.unwrap();
        assert_eq!(missing_qr_json["success"], false);
        assert_eq!(missing_qr_json["sessionId"], "missing_qr_sid");
        assert_eq!(missing_qr_json["state"], "error");

        let bad_pwd = client
            .post(format!("{base}/api/accounts/qq/password/start"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "uin": 0, "password": "" }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_pwd.status(), StatusCode::BAD_REQUEST);
        let bad_pwd_json: Value = bad_pwd.json().await.unwrap();
        assert_eq!(bad_pwd_json["success"], false);
        assert_eq!(bad_pwd_json["state"], "failed");

        let empty_captcha = client
            .post(format!(
                "{base}/api/accounts/qq/password/missing_pwd_sid/captcha"
            ))
            .header("X-XBot-Token", &token)
            .json(&json!({ "ticket": "", "randStr": "@abc" }))
            .send()
            .await
            .unwrap();
        assert_eq!(empty_captcha.status(), StatusCode::BAD_REQUEST);

        let missing_captcha = client
            .post(format!(
                "{base}/api/accounts/qq/password/missing_pwd_sid/captcha"
            ))
            .header("X-XBot-Token", &token)
            .json(&json!({ "ticket": "t_123", "randStr": "@abc" }))
            .send()
            .await
            .unwrap();
        assert_eq!(missing_captcha.status(), StatusCode::NOT_FOUND);
        let missing_captcha_json: Value = missing_captcha.json().await.unwrap();
        assert_eq!(missing_captcha_json["success"], false);
        assert_eq!(missing_captcha_json["state"], "failed");

        let missing_poll = client
            .get(format!(
                "{base}/api/accounts/qq/password/missing_pwd_sid/poll"
            ))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(missing_poll.status(), StatusCode::NOT_FOUND);
        let missing_poll_json: Value = missing_poll.json().await.unwrap();
        assert_eq!(missing_poll_json["success"], false);
        assert_eq!(missing_poll_json["state"], "failed");

        // 4. Verify mount_authenticated_session mounts & re-mounts while preserving OneBot gateway config
        let sess1 = SandboxSession::new(600_123_456, "QQ-Initial".to_string(), 888_001);
        sess1.connect().await.unwrap();
        let mounted = orchestrator
            .mount_authenticated_session(
                600_123_456,
                "QQ-Initial".to_string(),
                "qq".to_string(),
                true,
                json!({ "subProtocol": "Linux", "deviceName": "XBot-Linux" }),
                sess1.clone(),
            )
            .await
            .unwrap();
        assert_eq!(mounted.bot_id, "600123456");
        assert_eq!(mounted.status, "online");
        assert_eq!(mounted.protocol, "qq");
        assert!(mounted.protocol_implemented);

        let cfg_res: Value = client
            .post(format!("{base}/api/config/600123456"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "networks": {
                    "httpServers": [{
                        "name": "qq-ob-http",
                        "enabled": true,
                        "host": "127.0.0.1",
                        "port": ob_port,
                        "path": "/",
                        "enableWebSocket": false,
                        "enableSse": false,
                        "maxPayloadBytes": 1048576,
                        "accessToken": "qq_remount_secret",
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

        let ob_base = format!("http://127.0.0.1:{ob_port}");
        let info1: Value = client
            .post(format!("{ob_base}/get_login_info"))
            .bearer_auth("qq_remount_secret")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(info1["retcode"], 0);
        assert_eq!(info1["data"]["nickname"], "QQ-Initial");

        // Re-mount a refreshed session on the same bot_id and verify old session shuts down while OneBot config stays live
        let sess2 = SandboxSession::new(600_123_456, "QQ-ReloggedIn".to_string(), 888_001);
        sess2.connect().await.unwrap();
        let remounted = orchestrator
            .mount_authenticated_session(
                600_123_456,
                "QQ-ReloggedIn".to_string(),
                "qq".to_string(),
                true,
                json!({ "subProtocol": "MacOs", "deviceName": "XBot-MacOs" }),
                sess2,
            )
            .await
            .unwrap();
        assert_eq!(remounted.status, "online");
        assert_eq!(remounted.nickname, "QQ-ReloggedIn");
        assert!(!sess1.is_online());

        let info2: Value = client
            .post(format!("{ob_base}/get_login_info"))
            .bearer_auth("qq_remount_secret")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(info2["retcode"], 0);
        assert_eq!(info2["data"]["nickname"], "QQ-ReloggedIn");

        // 5. Verify cached raster avatar response on /avatar/{id}
        state.avatar_cache.insert(
            "600123456".to_string(),
            ("image/jpeg".to_string(), vec![0xff, 0xd8, 0xff, 0xd9]),
        );
        let cached_av = client
            .get(format!("{base}/avatar/600123456"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(cached_av.status(), StatusCode::OK);
        assert_eq!(
            cached_av
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("image/jpeg")
        );
        assert_eq!(
            cached_av.bytes().await.unwrap().as_ref(),
            &[0xff, 0xd8, 0xff, 0xd9]
        );

        orchestrator.shutdown_all().await;
        let _ = fs::remove_dir_all(&tmp);
    }
}
