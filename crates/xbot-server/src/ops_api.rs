use std::collections::HashMap;
use std::convert::Infallible;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::wrappers::BroadcastStream;
use xbot_adapter_qq::{
    DEFAULT_LOCAL_SIGN_URL, GlobalSignConfig, SIGN_TOKEN_ENV, SIGN_URL_ENV,
    resolve_global_sign_endpoint,
};
use xbot_adapter_telegram::{
    DEFAULT_BOT_API_BASE_URL, GlobalTelegramConfig, TG_API_HASH_ENV, TG_API_ID_ENV,
    TG_BOT_API_URL_ENV, TG_PROXY_URL_ENV, resolve_bot_api_base_url, resolve_proxy_url,
    resolve_telegram_api,
};
use xbot_app::StorageOp;
use xbot_infra::{GlobalSettings, collect_system_snapshot, dir_size_bytes};

use crate::state::WebAppState;

const MAX_AVATAR_CACHE_ENTRIES: usize = 512;
const MAX_TMP_UPLOAD_DIR_BYTES: u64 = 256 * 1024 * 1024;
const TMP_UPLOAD_TTL: Duration = Duration::from_secs(24 * 3600);

pub(crate) fn routes() -> Router<Arc<WebAppState>> {
    Router::new()
        .route("/api/logs", get(get_logs))
        .route("/api/logs/stream", get(get_logs_stream))
        .route("/api/logs/level", get(get_logs_level).post(post_logs_level))
        .route("/api/logs/export/trace", get(get_logs_export))
        .route(
            "/api/debug/upload",
            post(post_debug_upload).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route(
            "/api/settings/global",
            get(get_global_settings).post(post_global_settings),
        )
        .route("/api/system", get(get_system_info))
        .route("/api/system/storage", get(get_storage_info))
        .route("/api/system/storage/cleanup", post(post_storage_cleanup))
        .route("/avatar/{id}", get(get_avatar))
}

fn build_global_settings_response(settings: &GlobalSettings) -> Value {
    let global_sign = GlobalSignConfig {
        sign_server_url: settings.qq.sign_server_url.clone(),
        sign_server_token: settings.qq.sign_server_token.clone(),
    };
    let effective = resolve_global_sign_endpoint(Some(&global_sign));
    let env_url = std::env::var(SIGN_URL_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let env_has_token = std::env::var(SIGN_TOKEN_ENV)
        .ok()
        .is_some_and(|s| !s.trim().is_empty());
    let has_saved_token = !settings.qq.sign_server_token.trim().is_empty();

    let global_tg = GlobalTelegramConfig {
        api_id: settings.telegram.api_id,
        api_hash: settings.telegram.api_hash.clone(),
        proxy_url: settings.telegram.proxy_url.clone(),
        bot_api_base_url: settings.telegram.bot_api_base_url.clone(),
    };
    let eff_tg_api = resolve_telegram_api(None, None, Some(&global_tg));
    let eff_tg_proxy = resolve_proxy_url(None, Some(&global_tg));
    let eff_tg_bot_api = resolve_bot_api_base_url(None, Some(&global_tg));
    let env_tg_api_id: i32 = std::env::var(TG_API_ID_ENV)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(0);
    let env_tg_has_api_hash = std::env::var(TG_API_HASH_ENV)
        .ok()
        .is_some_and(|s| !s.trim().is_empty());
    let env_tg_proxy_url = std::env::var(TG_PROXY_URL_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let env_tg_bot_api_url = std::env::var(TG_BOT_API_URL_ENV)
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .unwrap_or_default();
    let has_saved_tg_hash = !settings.telegram.api_hash.trim().is_empty();

    json!({
        "qq": {
            "signServerUrl": settings.qq.sign_server_url,
            "hasSignServerToken": has_saved_token,
            "signServerToken": if has_saved_token { "[REDACTED]" } else { "" },
            "effectiveSignServerUrl": effective.url,
            "effectiveSource": effective.source,
            "effectiveHasToken": effective.token.is_some(),
            "envSignServerUrl": env_url,
            "envHasToken": env_has_token,
            "defaultSignServerUrl": DEFAULT_LOCAL_SIGN_URL,
        },
        "telegram": {
            "apiId": settings.telegram.api_id,
            "hasApiHash": has_saved_tg_hash,
            "apiHash": if has_saved_tg_hash { "[REDACTED]" } else { "" },
            "proxyUrl": settings.telegram.proxy_url,
            "botApiBaseUrl": settings.telegram.bot_api_base_url,
            "effectiveApiId": eff_tg_api.api_id,
            "effectiveApiSource": eff_tg_api.source,
            "effectiveHasApiHash": !eff_tg_api.api_hash.is_empty(),
            "effectiveProxyUrl": eff_tg_proxy.value,
            "effectiveProxySource": eff_tg_proxy.source,
            "effectiveBotApiBaseUrl": eff_tg_bot_api.value,
            "effectiveBotApiSource": eff_tg_bot_api.source,
            "envApiId": env_tg_api_id,
            "envHasApiHash": env_tg_has_api_hash,
            "envProxyUrl": env_tg_proxy_url,
            "envBotApiBaseUrl": env_tg_bot_api_url,
            "defaultBotApiBaseUrl": DEFAULT_BOT_API_BASE_URL,
        }
    })
}

async fn get_global_settings(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    let settings = st.settings.get();
    Json(build_global_settings_response(&settings))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateQqGlobalSettingsReq {
    #[serde(default)]
    sign_server_url: String,
    #[serde(default)]
    sign_server_token: Option<String>,
    #[serde(default)]
    clear_sign_server_token: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateTelegramGlobalSettingsReq {
    #[serde(default)]
    api_id: i32,
    #[serde(default)]
    api_hash: Option<String>,
    #[serde(default)]
    clear_api_hash: bool,
    #[serde(default)]
    proxy_url: String,
    #[serde(default)]
    bot_api_base_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateGlobalSettingsReq {
    #[serde(default)]
    qq: Option<UpdateQqGlobalSettingsReq>,
    #[serde(default)]
    telegram: Option<UpdateTelegramGlobalSettingsReq>,
}

async fn post_global_settings(
    State(st): State<Arc<WebAppState>>,
    Json(req): Json<UpdateGlobalSettingsReq>,
) -> Response {
    if req.qq.is_none() && req.telegram.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "message": "未提供需要更新的全局配置项" })),
        )
            .into_response();
    }

    let mut latest = st.settings.get();

    if let Some(qq_req) = req.qq {
        match st.settings.update_qq(
            qq_req.sign_server_url,
            qq_req.sign_server_token,
            qq_req.clear_sign_server_token,
        ) {
            Ok(updated) => {
                {
                    let mut live = st.global_sign.write().unwrap_or_else(|e| e.into_inner());
                    live.sign_server_url = updated.qq.sign_server_url.clone();
                    live.sign_server_token = updated.qq.sign_server_token.clone();
                }
                latest = updated;
            }
            Err(msg) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "success": false, "message": msg })),
                )
                    .into_response();
            }
        }
    }

    if let Some(tg_req) = req.telegram {
        match st.settings.update_telegram(
            tg_req.api_id,
            tg_req.api_hash,
            tg_req.clear_api_hash,
            tg_req.proxy_url,
            tg_req.bot_api_base_url,
        ) {
            Ok(updated) => {
                {
                    let mut live = st
                        .global_telegram
                        .write()
                        .unwrap_or_else(|e| e.into_inner());
                    live.api_id = updated.telegram.api_id;
                    live.api_hash = updated.telegram.api_hash.clone();
                    live.proxy_url = updated.telegram.proxy_url.clone();
                    live.bot_api_base_url = updated.telegram.bot_api_base_url.clone();
                }
                latest = updated;
            }
            Err(msg) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "success": false, "message": msg })),
                )
                    .into_response();
            }
        }
    }

    let mut body = build_global_settings_response(&latest);
    if let Some(obj) = body.as_object_mut() {
        obj.insert("success".into(), json!(true));
        obj.insert("message".into(), json!("全局设置已保存并立即生效"));
    }
    Json(body).into_response()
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

fn prune_tmp_uploads_sync(tmp_dir: &std::path::Path, incoming_len: u64) {
    let Ok(entries) = fs::read_dir(tmp_dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    let mut survivors: Vec<(PathBuf, std::time::SystemTime, u64)> = Vec::new();
    let mut total_bytes = 0u64;

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        let expired = now
            .duration_since(mtime)
            .map(|age| age > TMP_UPLOAD_TTL)
            .unwrap_or(false);
        if expired {
            let _ = fs::remove_file(&path);
        } else {
            let len = meta.len();
            total_bytes = total_bytes.saturating_add(len);
            survivors.push((path, mtime, len));
        }
    }

    let budget = MAX_TMP_UPLOAD_DIR_BYTES.saturating_sub(incoming_len);
    if total_bytes > budget {
        survivors.sort_by_key(|(_, mtime, _)| *mtime);
        for (path, _, len) in survivors {
            if total_bytes <= budget {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total_bytes = total_bytes.saturating_sub(len);
            }
        }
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
    if let Err(e) = tokio::fs::create_dir_all(&tmp_dir).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "status": "failed", "message": e.to_string() })),
        )
            .into_response();
    }

    let prune_dir = tmp_dir.clone();
    let incoming_len = body.len() as u64;
    let _ =
        tokio::task::spawn_blocking(move || prune_tmp_uploads_sync(&prune_dir, incoming_len)).await;

    let path = tmp_dir.join(format!("{}_{}", rand::random::<u32>(), final_name));
    if let Err(e) = tokio::fs::write(&path, &body).await {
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

async fn get_system_info() -> Json<Value> {
    let snap = tokio::task::spawn_blocking(collect_system_snapshot)
        .await
        .ok();
    Json(
        snap.and_then(|s| serde_json::to_value(s).ok())
            .unwrap_or_else(|| json!({})),
    )
}

async fn get_storage_info(State(st): State<Arc<WebAppState>>) -> Json<Value> {
    let tmp_dir = st.work_dir.join("data").join("tmp_uploads");
    let temp_bytes = tokio::task::spawn_blocking(move || dir_size_bytes(&tmp_dir))
        .await
        .unwrap_or(0);
    let logs_bytes = st.logs.export_text().len() as u64;

    let rows = st
        .orchestrator
        .storage(StorageOp::Stats)
        .await
        .unwrap_or_default();
    let account_total: u64 = rows.iter().map(|r| r.total_bytes).sum();

    Json(json!({
        "totals": {
            "managedBytes": account_total + temp_bytes + logs_bytes,
            "accountDataBytes": account_total,
            "temporaryBytes": temp_bytes,
            "logsBytes": logs_bytes,
        },
        "accounts": rows,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StorageCleanupReq {
    scope: String,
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
            if tokio::fs::try_exists(&tmp_dir).await.unwrap_or(false) {
                let _ = tokio::fs::remove_dir_all(&tmp_dir).await;
            }
            Json(json!({ "success": true })).into_response()
        }
        "account" => {
            let id: i64 = req
                .bot_id
                .as_deref()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let category = req.category.unwrap_or_else(|| "messages".to_string());
            match st
                .orchestrator
                .storage(StorageOp::Cleanup {
                    bot_id: id,
                    category,
                })
                .await
            {
                Ok(_) => Json(json!({ "success": true })).into_response(),
                Err(msg) => {
                    let code = if msg.contains("不存在") {
                        StatusCode::NOT_FOUND
                    } else {
                        StatusCode::BAD_REQUEST
                    };
                    (code, Json(json!({ "success": false, "message": msg }))).into_response()
                }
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
        && let Some(avatar_url) = st.orchestrator.avatar_url(id_i64)
        && st.avatar_cache.len() < MAX_AVATAR_CACHE_ENTRIES
        && let Ok(resp) = st
            .http_client
            .get(&avatar_url)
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
