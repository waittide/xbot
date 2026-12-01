use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio_stream::wrappers::BroadcastStream;
use xbot_adapter_qq::{PasswordStartRequest, PasswordStepResult, QrStartRequest, ReadyQqAccount};
use xbot_adapter_telegram::{
    ReadyTelegramUserAccount, TgLoginStepResult, TgPhoneStartRequest, TgQrStartRequest,
    extract_bot_id_from_token,
};
use xbot_app::{
    AccountSummary, BotOrchestrator, CreateAccountCommand, GatewayOp, GatewayOut, LifecycleCmd,
    UpdateAccountCommand,
};
use xbot_domain::{DomainError, PersistedAccount};
use xbot_onebot::{OneBotConfig, action_catalog};

use crate::state::WebAppState;

pub(crate) fn routes() -> Router<Arc<WebAppState>> {
    Router::new()
        .route("/api/protocols", get(get_protocols))
        .route("/api/accounts", get(get_accounts).post(post_create_account))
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
        .route(
            "/api/accounts/telegram/qrcode/start",
            post(post_tg_qrcode_start),
        )
        .route(
            "/api/accounts/telegram/qrcode/{session_id}",
            get(get_tg_qrcode_poll),
        )
        .route(
            "/api/accounts/telegram/phone/start",
            post(post_tg_phone_start),
        )
        .route(
            "/api/accounts/telegram/{session_id}/code",
            post(post_tg_phone_code),
        )
        .route(
            "/api/accounts/telegram/{session_id}/password",
            post(post_tg_password),
        )
        .route("/api/accounts/{id}/connect", post(post_connect_account))
        .route(
            "/api/accounts/{id}/disconnect",
            post(post_disconnect_account),
        )
        .route(
            "/api/accounts/{id}",
            axum::routing::put(put_update_account).delete(delete_account),
        )
        .route("/api/connections", get(get_connections))
        .route("/api/state/stream", get(get_state_stream))
        .route(
            "/api/config/{id}",
            get(get_onebot_config).post(post_onebot_config),
        )
        .route("/api/debug/actions", get(get_debug_actions))
        .route("/api/debug/invoke", post(post_debug_invoke))
        .route("/api/debug/simulate-event", post(post_debug_simulate_event))
        .route("/api/debug/stream", get(get_debug_stream))
}

async fn get_protocols(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    Json(json!({ "list": st.orchestrator.snapshot().protocols }))
}

async fn get_accounts(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    Json(json!({ "list": st.orchestrator.snapshot().accounts }))
}

async fn post_create_account(
    State(st): State<Arc<WebAppState>>,
    Json(mut cmd): Json<CreateAccountCommand>,
) -> Response {
    if cmd.protocol == "telegram-bot"
        && cmd.bot_id.is_none()
        && let Some(token) = cmd.settings.get("botToken").and_then(Value::as_str)
        && let Some(parsed_id) = extract_bot_id_from_token(token)
    {
        cmd.bot_id = Some(parsed_id);
    }
    match st.orchestrator.manage(LifecycleCmd::Create(cmd)).await {
        Ok(Some(acc)) => Json(json!({
            "success": true,
            "account": acc,
        }))
        .into_response(),
        Ok(None) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

fn qq_err_status(err: &DomainError) -> StatusCode {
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

async fn mount_ready_qq(
    orchestrator: &Arc<BotOrchestrator>,
    ready: ReadyQqAccount,
) -> Result<AccountSummary, String> {
    let session = ready.as_protocol_session();
    orchestrator
        .manage(LifecycleCmd::MountAuth {
            bot_id: ready.bot_id,
            nickname: ready.nickname,
            protocol: "qq".to_string(),
            auto_connect: ready.auto_connect,
            settings: ready.settings,
            session,
        })
        .await?
        .ok_or_else(|| "failed to mount authenticated QQ account".to_string())
}

const QQ_SETTING_KEYS: [&str; 5] = [
    "subProtocol",
    "signServerUrl",
    "signServerToken",
    "deviceName",
    "useIpv6",
];

fn hydrate_qq_login<T: Serialize + DeserializeOwned>(
    orchestrator: &BotOrchestrator,
    bot_id: Option<i64>,
    req: &mut T,
) {
    let Ok(Value::Object(mut doc)) = serde_json::to_value(&*req) else {
        return;
    };
    if doc.get("signServerToken").and_then(Value::as_str) == Some("[REDACTED]") {
        doc.remove("signServerToken");
    }

    if let Some(id) = bot_id.filter(|&n| n > 0)
        && let Some((saved_nick, saved_auto, saved_settings)) = orchestrator.saved_account(id, "qq")
    {
        if doc
            .get("nickname")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
            && !saved_nick.trim().is_empty()
        {
            doc.insert("nickname".into(), Value::String(saved_nick));
        }
        if doc.get("autoConnect").is_none_or(Value::is_null) {
            doc.insert("autoConnect".into(), Value::Bool(saved_auto));
        }

        let mut incoming = Map::new();
        for key in QQ_SETTING_KEYS {
            if let Some(val) = doc.get(key) {
                let keep = match val {
                    Value::String(s) => key == "signServerUrl" || !s.trim().is_empty(),
                    Value::Bool(_) => true,
                    _ => false,
                };
                if keep {
                    incoming.insert(key.into(), val.clone());
                }
            }
        }

        let merged = PersistedAccount::merge_settings(&saved_settings, Value::Object(incoming));
        for key in QQ_SETTING_KEYS {
            let valid = merged.get(key).filter(|v| match v {
                Value::String(s) => key == "signServerUrl" || !s.trim().is_empty(),
                Value::Bool(_) => true,
                _ => false,
            });
            match valid {
                Some(v) => {
                    doc.insert(key.into(), v.clone());
                }
                None => {
                    doc.remove(key);
                }
            }
        }
    }

    if let Ok(updated) = serde_json::from_value(Value::Object(doc)) {
        *req = updated;
    }
}

async fn post_qq_qrcode_start(
    State(st): State<Arc<WebAppState>>,
    Json(mut req): Json<QrStartRequest>,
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

    hydrate_qq_login(&st.orchestrator, req.bot_id, &mut req);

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
            qq_err_status(&err),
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
                match mount_ready_qq(&st.orchestrator, ready).await {
                    Ok(summary) => {
                        let mut body = json!({
                            "success": true,
                            "sessionId": poll.session_id,
                            "state": "confirmed",
                            "account": summary,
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
            qq_err_status(&err),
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

async fn reply_pwd_step(st: &Arc<WebAppState>, mut step: PasswordStepResult) -> Response {
    if let Some(ready) = step.ready_account.take() {
        return match mount_ready_qq(&st.orchestrator, ready).await {
            Ok(summary) => {
                let mut body = json!({
                    "success": true,
                    "state": "online",
                    "account": summary,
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
            Err(msg) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "success": false,
                    "state": "failed",
                    "message": msg,
                })),
            )
                .into_response(),
        };
    }

    let ok = step.state != "failed" && step.state != "expired";
    let mut body = json!({
        "success": ok,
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
    Json(mut req): Json<PasswordStartRequest>,
) -> Response {
    hydrate_qq_login(&st.orchestrator, Some(req.uin), &mut req);
    match st.qq_login.start_password_login(req).await {
        Ok(step) => reply_pwd_step(&st, step).await,
        Err(err) => (
            qq_err_status(&err),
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
        Ok(step) => reply_pwd_step(&st, step).await,
        Err(err) => (
            qq_err_status(&err),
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
        Ok(step) => reply_pwd_step(&st, step).await,
        Err(err) => (
            qq_err_status(&err),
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

// ---------------- Telegram Personal Account (MTProto) Login Endpoints ----------------

async fn mount_ready_telegram_user(
    orchestrator: &Arc<BotOrchestrator>,
    ready: ReadyTelegramUserAccount,
) -> Result<AccountSummary, String> {
    let session = ready.as_protocol_session();
    orchestrator
        .manage(LifecycleCmd::MountAuth {
            bot_id: ready.bot_id,
            nickname: ready.nickname,
            protocol: "telegram-user".to_string(),
            auto_connect: ready.auto_connect,
            settings: ready.settings,
            session,
        })
        .await?
        .ok_or_else(|| "failed to mount authenticated Telegram user account".to_string())
}

#[allow(clippy::too_many_arguments)]
fn hydrate_tg_relogin(
    orchestrator: &BotOrchestrator,
    bot_id: Option<i64>,
    nickname: &mut Option<String>,
    auto_connect: &mut Option<bool>,
    api_id: &mut Option<i32>,
    api_hash: &mut Option<String>,
    proxy_url: &mut Option<String>,
    device_model: &mut Option<String>,
) {
    if api_hash.as_deref() == Some("[REDACTED]") {
        *api_hash = None;
    }
    if let Some(id) = bot_id.filter(|&n| n > 0)
        && let Some((saved_nick, saved_auto, saved_settings)) =
            orchestrator.saved_account(id, "telegram-user")
    {
        if nickname.as_deref().is_none_or(|s| s.trim().is_empty()) && !saved_nick.trim().is_empty()
        {
            *nickname = Some(saved_nick);
        }
        if auto_connect.is_none() {
            *auto_connect = Some(saved_auto);
        }
        if let Some(obj) = saved_settings.as_object() {
            if api_id.is_none()
                && let Some(n) = obj.get("apiId").and_then(Value::as_i64).filter(|&n| n > 0)
            {
                *api_id = Some(n as i32);
            }
            if api_hash.as_deref().is_none_or(|s| s.trim().is_empty())
                && let Some(h) = obj
                    .get("apiHash")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty() && *s != "[REDACTED]")
            {
                *api_hash = Some(h.to_string());
            }
            if proxy_url.as_deref().is_none_or(|s| s.trim().is_empty())
                && let Some(p) = obj
                    .get("proxyUrl")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            {
                *proxy_url = Some(p.to_string());
            }
            if device_model.as_deref().is_none_or(|s| s.trim().is_empty())
                && let Some(d) = obj
                    .get("deviceModel")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            {
                *device_model = Some(d.to_string());
            }
        }
    }
}

async fn reply_tg_login_step(st: &Arc<WebAppState>, mut step: TgLoginStepResult) -> Response {
    if let Some(ready) = step.ready_account.take() {
        return match mount_ready_telegram_user(&st.orchestrator, ready).await {
            Ok(summary) => {
                let mut body = json!({
                    "success": true,
                    "sessionId": step.session_id,
                    "state": "confirmed",
                    "account": summary,
                });
                if let Some(uid) = step.user_id {
                    body["userId"] = json!(uid);
                }
                if let Some(nick) = step.nickname {
                    body["nickname"] = json!(nick);
                }
                if let Some(msg) = step.message {
                    body["message"] = json!(msg);
                }
                Json(body).into_response()
            }
            Err(msg) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "success": false,
                    "sessionId": step.session_id,
                    "state": "failed",
                    "message": msg,
                })),
            )
                .into_response(),
        };
    }

    let mut body = json!({
        "success": true,
        "sessionId": step.session_id,
        "state": step.state,
    });
    if let Some(uid) = step.user_id {
        body["userId"] = json!(uid);
    }
    if let Some(nick) = step.nickname {
        body["nickname"] = json!(nick);
    }
    if let Some(msg) = step.message {
        body["message"] = json!(msg);
    }
    if let Some(hint) = step.password_hint {
        body["passwordHint"] = json!(hint);
    }
    if let Some(qr_url) = step.qr_url {
        body["qrUrl"] = json!(qr_url);
    }
    if let Some(qr_svg) = step.qr_svg {
        body["qrSvg"] = json!(qr_svg);
    }
    Json(body).into_response()
}

async fn post_tg_qrcode_start(
    State(st): State<Arc<WebAppState>>,
    Json(mut req): Json<TgQrStartRequest>,
) -> Response {
    hydrate_tg_relogin(
        &st.orchestrator,
        req.bot_id,
        &mut req.nickname,
        &mut req.auto_connect,
        &mut req.api_id,
        &mut req.api_hash,
        &mut req.proxy_url,
        &mut req.device_model,
    );
    match st.tg_login.start_qr_login(req).await {
        Ok(res) => Json(json!({
            "success": true,
            "sessionId": res.session_id,
            "qrUrl": res.qr_url,
            "qrSvg": res.qr_svg,
            "expiresIn": res.expires_in,
        }))
        .into_response(),
        Err(err) => (
            qq_err_status(&err),
            Json(json!({
                "success": false,
                "message": err.to_string(),
            })),
        )
            .into_response(),
    }
}

async fn get_tg_qrcode_poll(
    State(st): State<Arc<WebAppState>>,
    Path(session_id): Path<String>,
) -> Response {
    match st.tg_login.poll_qr_login(&session_id).await {
        Ok(step) => reply_tg_login_step(&st, step).await,
        Err(err) => (
            qq_err_status(&err),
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

async fn post_tg_phone_start(
    State(st): State<Arc<WebAppState>>,
    Json(mut req): Json<TgPhoneStartRequest>,
) -> Response {
    hydrate_tg_relogin(
        &st.orchestrator,
        req.bot_id,
        &mut req.nickname,
        &mut req.auto_connect,
        &mut req.api_id,
        &mut req.api_hash,
        &mut req.proxy_url,
        &mut req.device_model,
    );
    match st.tg_login.start_phone_login(req).await {
        Ok(step) => reply_tg_login_step(&st, step).await,
        Err(err) => (
            qq_err_status(&err),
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
struct TgCodeReq {
    code: String,
}

async fn post_tg_phone_code(
    State(st): State<Arc<WebAppState>>,
    Path(session_id): Path<String>,
    Json(req): Json<TgCodeReq>,
) -> Response {
    match st.tg_login.submit_phone_code(&session_id, &req.code).await {
        Ok(step) => reply_tg_login_step(&st, step).await,
        Err(err) => (
            qq_err_status(&err),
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
#[serde(rename_all = "camelCase")]
struct TgPasswordReq {
    password: String,
}

async fn post_tg_password(
    State(st): State<Arc<WebAppState>>,
    Path(session_id): Path<String>,
    Json(req): Json<TgPasswordReq>,
) -> Response {
    match st
        .tg_login
        .submit_2fa_password(&session_id, &req.password)
        .await
    {
        Ok(step) => reply_tg_login_step(&st, step).await,
        Err(err) => (
            qq_err_status(&err),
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

async fn post_connect_account(State(st): State<Arc<WebAppState>>, Path(id): Path<i64>) -> Response {
    match st
        .orchestrator
        .manage(LifecycleCmd::SetOnline {
            bot_id: id,
            online: true,
        })
        .await
    {
        Ok(_) => Json(json!({ "success": true })).into_response(),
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
    match st
        .orchestrator
        .manage(LifecycleCmd::SetOnline {
            bot_id: id,
            online: false,
        })
        .await
    {
        Ok(_) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateAccountReq {
    #[serde(default)]
    nickname: Option<String>,
    #[serde(default)]
    auto_connect: Option<bool>,
    #[serde(default)]
    settings: Option<Value>,
    #[serde(default)]
    clear_sign_server_token: bool,
}

async fn put_update_account(
    State(st): State<Arc<WebAppState>>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateAccountReq>,
) -> Response {
    match st
        .orchestrator
        .manage(LifecycleCmd::Update(UpdateAccountCommand {
            bot_id: id,
            nickname: req.nickname,
            auto_connect: req.auto_connect,
            settings: req.settings,
            clear_sign_server_token: req.clear_sign_server_token,
        }))
        .await
    {
        Ok(Some(acc)) => Json(json!({
            "success": true,
            "account": acc,
        }))
        .into_response(),
        Ok(None) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Err(msg) => {
            let status = if msg.contains("不存在") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            (status, Json(json!({ "success": false, "message": msg }))).into_response()
        }
    }
}

async fn delete_account(State(st): State<Arc<WebAppState>>, Path(id): Path<i64>) -> Response {
    match st.orchestrator.manage(LifecycleCmd::Remove(id)).await {
        Ok(_) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_connections(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    Json(json!({ "list": st.orchestrator.snapshot().connections }))
}

async fn get_state_stream(State(st): State<Arc<WebAppState>>) -> Response {
    let snap = st.orchestrator.snapshot();
    let boot = vec![
        Ok::<Event, Infallible>(Event::default().data(json!({ "kind": "ready" }).to_string())),
        Ok::<Event, Infallible>(
            Event::default()
                .data(json!({ "resource": "accounts", "data": snap.accounts }).to_string()),
        ),
        Ok::<Event, Infallible>(
            Event::default()
                .data(json!({ "resource": "connections", "data": snap.connections }).to_string()),
        ),
    ];

    let (rx, _) = st.orchestrator.streams();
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

async fn get_onebot_config(State(st): State<Arc<WebAppState>>, Path(id): Path<i64>) -> Response {
    match st.orchestrator.gateway(id, GatewayOp::GetConfig).await {
        Ok(GatewayOut::Config(cfg)) => Json(json!({ "config": cfg })).into_response(),
        Ok(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Err(msg) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn post_onebot_config(
    State(st): State<Arc<WebAppState>>,
    Path(id): Path<i64>,
    Json(cfg): Json<OneBotConfig>,
) -> Response {
    match st
        .orchestrator
        .gateway(id, GatewayOp::SetConfig(cfg.clone()))
        .await
    {
        Ok(GatewayOut::Applied {
            errors,
            reloaded,
            stopped,
            adapters,
        }) => {
            let changed_count = reloaded.len() + stopped.len();
            let message = if !errors.is_empty() {
                "配置已保存，部分变更节点启动失败".to_string()
            } else if changed_count == 0 {
                "配置已保存（网关节点无变更，现有连接保持运行）".to_string()
            } else {
                format!("配置已保存并增量重载 {changed_count} 个变更节点")
            };
            Json(json!({
                "success": errors.is_empty(),
                "saved": true,
                "applied": errors.is_empty(),
                "reloaded": changed_count > 0,
                "reloadedNodes": reloaded,
                "stoppedNodes": stopped,
                "message": message,
                "errors": errors,
                "adapters": adapters,
                "config": cfg,
            }))
            .into_response()
        }
        Ok(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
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
    match st
        .orchestrator
        .gateway(
            id,
            GatewayOp::Invoke {
                action: req.action,
                params: req.params,
            },
        )
        .await
    {
        Ok(GatewayOut::Action(resp)) => Json(resp).into_response(),
        Ok(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "status": "failed", "retcode": 1404, "message": "所选实例未加载" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimulateEventReq {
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
    match st
        .orchestrator
        .gateway(
            id,
            GatewayOp::Simulate {
                is_group: req.message_type == "group",
                group_id: req.group_id,
                sender_id: req.sender_id,
                sender_name: req.sender_name,
                text: req.text,
            },
        )
        .await
    {
        Ok(_) => Json(json!({ "success": true })).into_response(),
        Err(msg) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn get_debug_stream(State(st): State<Arc<WebAppState>>) -> Response {
    let boot = vec![Ok::<Event, Infallible>(
        Event::default().data(json!({ "kind": "ready" }).to_string()),
    )];
    let (_, rx) = st.orchestrator.streams();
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use serde_json::json;
    use xbot_adapter_qq::{PasswordStartRequest, QqFactory, QrStartRequest};
    use xbot_app::{BotOrchestrator, CreateAccountCommand, LifecycleCmd, ProtocolRegistry};
    use xbot_infra::FileAccountRepository;

    use super::hydrate_qq_login;

    #[tokio::test]
    async fn test_hydrate_qq_relogin_requests_inherit_existing_account_settings() {
        let tmp = std::env::temp_dir().join(format!("xbot_qq_hydrate_{}", rand::random::<u32>()));
        let cfg_dir = tmp.join("config");
        let data_dir = tmp.join("data");

        let registry = ProtocolRegistry::new();
        registry.register(QqFactory::new(data_dir.clone()));
        let repo = Arc::new(FileAccountRepository::new(data_dir, cfg_dir));
        let orchestrator = BotOrchestrator::new(repo, registry);

        orchestrator
            .manage(LifecycleCmd::Create(CreateAccountCommand {
                protocol: "qq".to_string(),
                bot_id: Some(77665544),
                nickname: Some("SavedQQ".to_string()),
                auto_connect: false,
                settings: json!({
                    "subProtocol": "MacOs",
                    "signServerUrl": "https://signer.internal/sec-sign",
                    "signServerToken": "stored_sign_token_abc",
                    "deviceName": "XBot-Mac-Custom",
                    "useIpv6": true
                }),
            }))
            .await
            .unwrap();

        let mut qr_req = QrStartRequest {
            bot_id: Some(77665544),
            sign_server_token: Some("[REDACTED]".to_string()),
            ..Default::default()
        };
        hydrate_qq_login(&orchestrator, qr_req.bot_id, &mut qr_req);
        assert_eq!(qr_req.nickname.as_deref(), Some("SavedQQ"));
        assert_eq!(qr_req.sub_protocol.as_deref(), Some("MacOs"));
        assert_eq!(
            qr_req.sign_server_url.as_deref(),
            Some("https://signer.internal/sec-sign")
        );
        assert_eq!(
            qr_req.sign_server_token.as_deref(),
            Some("stored_sign_token_abc")
        );
        assert_eq!(qr_req.device_name.as_deref(), Some("XBot-Mac-Custom"));
        assert_eq!(qr_req.use_ipv6, Some(true));
        assert_eq!(qr_req.auto_connect, Some(false));

        let mut pwd_req = PasswordStartRequest {
            uin: 77665544,
            password: "pw".to_string(),
            sign_server_url: Some("https://new-signer.internal/api/sign".to_string()),
            sign_server_token: Some("[REDACTED]".to_string()),
            ..Default::default()
        };
        hydrate_qq_login(&orchestrator, Some(pwd_req.uin), &mut pwd_req);
        assert_eq!(
            pwd_req.sign_server_url.as_deref(),
            Some("https://new-signer.internal/api/sign")
        );
        assert!(
            pwd_req.sign_server_token.is_none(),
            "changing signServerUrl must not leak old token or keep [REDACTED]"
        );

        let _ = orchestrator.manage(LifecycleCmd::ShutdownAll).await;
        let _ = fs::remove_dir_all(&tmp);
    }
}
