use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::rejection::ExtensionRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use xbot_infra::{LoginOutcome, UiAppearance, check_password_strength};

use crate::state::WebAppState;

pub(crate) fn public_routes() -> Router<Arc<WebAppState>> {
    Router::new()
        .route("/api/ui/public", get(get_public_ui))
        .route("/api/login", post(post_login))
        .route("/api/status", get(get_status))
}

pub(crate) fn protected_routes() -> Router<Arc<WebAppState>> {
    Router::new()
        .route("/api/logout", post(post_logout))
        .route("/api/auth/state", get(get_auth_state))
        .route("/api/auth/check-strength", post(post_check_strength))
        .route("/api/auth/change-password", post(post_change_password))
        .route("/api/auth/totp", get(get_totp_status))
        .route("/api/auth/totp/begin", post(post_totp_begin))
        .route("/api/auth/totp/confirm", post(post_totp_confirm))
        .route("/api/auth/totp/disable", post(post_totp_disable))
        .route("/api/ui", get(get_ui_prefs).post(post_ui_prefs))
}

pub(crate) async fn require_web_auth(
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
        let is_safe_bootstrap_get = method == Method::GET
            && !path.starts_with("/api/config/")
            && !path.starts_with("/api/debug/")
            && !path.starts_with("/api/logs/export")
            && !path.starts_with("/api/accounts/qq/");
        let allowed = method == Method::HEAD
            || method == Method::OPTIONS
            || is_safe_bootstrap_get
            || path == "/api/auth/state"
            || path == "/api/auth/check-strength"
            || path == "/api/auth/change-password"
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
) -> Response {
    match st.auth.set_appearance(body.appearance) {
        Ok(updated) => Json(json!({ "success": true, "appearance": updated })).into_response(),
        Err(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}
