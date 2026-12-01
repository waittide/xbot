use std::fmt;
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DEFAULT_BOT_API_BASE_URL: &str = "https://api.telegram.org";
pub const TG_API_ID_ENV: &str = "XBOT_TG_API_ID";
pub const TG_API_HASH_ENV: &str = "XBOT_TG_API_HASH";
pub const TG_PROXY_URL_ENV: &str = "XBOT_TG_PROXY_URL";
pub const TG_BOT_API_URL_ENV: &str = "XBOT_TG_BOT_API_URL";

/// Live global Telegram defaults updated from Web Console Settings without restart.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalTelegramConfig {
    #[serde(default)]
    pub api_id: i32,
    #[serde(default)]
    pub api_hash: String,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub bot_api_base_url: String,
}

impl fmt::Debug for GlobalTelegramConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GlobalTelegramConfig")
            .field("api_id", &self.api_id)
            .field("api_hash", &"[REDACTED]")
            .field("proxy_url", &self.proxy_url)
            .field("bot_api_base_url", &self.bot_api_base_url)
            .finish()
    }
}

pub type SharedGlobalTelegramConfig = Arc<StdRwLock<GlobalTelegramConfig>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConfigSource {
    Instance,
    Global,
    Env,
    Default,
}

#[derive(Clone)]
pub struct ResolvedTelegramApi {
    pub api_id: i32,
    pub api_hash: String,
    pub source: ConfigSource,
}

impl fmt::Debug for ResolvedTelegramApi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedTelegramApi")
            .field("api_id", &self.api_id)
            .field("api_hash", &"[REDACTED]")
            .field("source", &self.source)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedEndpoint {
    pub value: String,
    pub source: ConfigSource,
}

fn clean_opt(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty() && *v != "[REDACTED]")
        .map(ToString::to_string)
}

pub fn env_api_id() -> i32 {
    std::env::var(TG_API_ID_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<i32>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(0)
}

pub fn env_api_hash() -> Option<String> {
    std::env::var(TG_API_HASH_ENV)
        .ok()
        .and_then(|v| clean_opt(Some(&v)))
}

pub fn env_proxy_url() -> Option<String> {
    std::env::var(TG_PROXY_URL_ENV)
        .ok()
        .and_then(|v| clean_opt(Some(&v)))
}

pub fn env_bot_api_base_url() -> Option<String> {
    std::env::var(TG_BOT_API_URL_ENV)
        .ok()
        .and_then(|v| clean_opt(Some(&v)))
        .map(|u| u.trim_end_matches('/').to_string())
}

/// Resolves Telegram MTProto `api_id` + `api_hash` with priority:
/// instance explicit > global settings > environment variable.
pub fn resolve_telegram_api(
    instance_api_id: Option<i32>,
    instance_api_hash: Option<&str>,
    global: Option<&GlobalTelegramConfig>,
) -> ResolvedTelegramApi {
    if let (Some(id), Some(hash)) = (
        instance_api_id.filter(|&n| n > 0),
        clean_opt(instance_api_hash),
    ) {
        return ResolvedTelegramApi {
            api_id: id,
            api_hash: hash,
            source: ConfigSource::Instance,
        };
    }
    if let Some(g) = global
        && g.api_id > 0
        && let Some(hash) = clean_opt(Some(&g.api_hash))
    {
        return ResolvedTelegramApi {
            api_id: g.api_id,
            api_hash: hash,
            source: ConfigSource::Global,
        };
    }
    let e_id = env_api_id();
    if e_id > 0
        && let Some(hash) = env_api_hash()
    {
        return ResolvedTelegramApi {
            api_id: e_id,
            api_hash: hash,
            source: ConfigSource::Env,
        };
    }
    ResolvedTelegramApi {
        api_id: 0,
        api_hash: String::new(),
        source: ConfigSource::Default,
    }
}

pub fn resolve_proxy_url(
    instance_proxy: Option<&str>,
    global: Option<&GlobalTelegramConfig>,
) -> ResolvedEndpoint {
    if let Some(p) = clean_opt(instance_proxy) {
        return ResolvedEndpoint {
            value: p,
            source: ConfigSource::Instance,
        };
    }
    if let Some(p) = global.and_then(|g| clean_opt(Some(&g.proxy_url))) {
        return ResolvedEndpoint {
            value: p,
            source: ConfigSource::Global,
        };
    }
    if let Some(p) = env_proxy_url() {
        return ResolvedEndpoint {
            value: p,
            source: ConfigSource::Env,
        };
    }
    ResolvedEndpoint {
        value: String::new(),
        source: ConfigSource::Default,
    }
}

pub fn resolve_bot_api_base_url(
    instance_url: Option<&str>,
    global: Option<&GlobalTelegramConfig>,
) -> ResolvedEndpoint {
    if let Some(u) = clean_opt(instance_url) {
        return ResolvedEndpoint {
            value: u.trim_end_matches('/').to_string(),
            source: ConfigSource::Instance,
        };
    }
    if let Some(u) = global.and_then(|g| clean_opt(Some(&g.bot_api_base_url))) {
        return ResolvedEndpoint {
            value: u.trim_end_matches('/').to_string(),
            source: ConfigSource::Global,
        };
    }
    if let Some(u) = env_bot_api_base_url() {
        return ResolvedEndpoint {
            value: u,
            source: ConfigSource::Env,
        };
    }
    ResolvedEndpoint {
        value: DEFAULT_BOT_API_BASE_URL.to_string(),
        source: ConfigSource::Default,
    }
}

/// Settings for the `telegram-bot` driver.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramBotSettings {
    #[serde(default)]
    pub bot_token: String,
    #[serde(default)]
    pub api_base_url: String,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub drop_pending_updates: bool,
}

impl fmt::Debug for TelegramBotSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramBotSettings")
            .field("bot_token", &"[REDACTED]")
            .field("api_base_url", &self.api_base_url)
            .field("proxy_url", &self.proxy_url)
            .field("drop_pending_updates", &self.drop_pending_updates)
            .finish()
    }
}

impl TelegramBotSettings {
    pub fn from_value(v: &Value) -> Self {
        let mut out = Self::default();
        if let Some(obj) = v.as_object() {
            if let Some(s) = obj.get("botToken").and_then(Value::as_str) {
                out.bot_token = s.trim().to_string();
            }
            if let Some(s) = obj.get("apiBaseUrl").and_then(Value::as_str) {
                out.api_base_url = s.trim().trim_end_matches('/').to_string();
            }
            if let Some(s) = obj.get("proxyUrl").and_then(Value::as_str) {
                out.proxy_url = s.trim().to_string();
            }
            if let Some(b) = obj.get("dropPendingUpdates") {
                out.drop_pending_updates = match b {
                    Value::Bool(v) => *v,
                    Value::String(s) => {
                        matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1")
                    }
                    Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
                    _ => false,
                };
            }
        }
        out
    }
}

/// Settings for the `telegram-user` (MTProto) driver.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramUserSettings {
    #[serde(default)]
    pub api_id: i32,
    #[serde(default)]
    pub api_hash: String,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub device_model: String,
}

impl fmt::Debug for TelegramUserSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramUserSettings")
            .field("api_id", &self.api_id)
            .field("api_hash", &"[REDACTED]")
            .field("proxy_url", &self.proxy_url)
            .field("device_model", &self.device_model)
            .finish()
    }
}

impl TelegramUserSettings {
    pub fn from_value(v: &Value) -> Self {
        let mut out = Self::default();
        if let Some(obj) = v.as_object() {
            if let Some(val) = obj.get("apiId") {
                out.api_id = match val {
                    Value::Number(n) => n.as_i64().unwrap_or(0).clamp(0, i32::MAX as i64) as i32,
                    Value::String(s) => s.trim().parse::<i32>().unwrap_or(0).max(0),
                    _ => 0,
                };
            }
            if let Some(s) = obj.get("apiHash").and_then(Value::as_str) {
                out.api_hash = s.trim().to_string();
            }
            if let Some(s) = obj.get("proxyUrl").and_then(Value::as_str) {
                out.proxy_url = s.trim().to_string();
            }
            if let Some(s) = obj.get("deviceModel").and_then(Value::as_str) {
                out.device_model = s.trim().to_string();
            }
        }
        out
    }
}

/// Extracts numeric Telegram bot user ID from a `<id>:<secret>` BotFather token.
pub fn extract_bot_id_from_token(token: &str) -> Option<i64> {
    let (prefix, rest) = token.trim().split_once(':')?;
    if rest.trim().is_empty() {
        return None;
    }
    prefix.trim().parse::<i64>().ok().filter(|&id| id > 0)
}

/// Builds a `reqwest::Client` optionally configured with an HTTP/HTTPS/SOCKS5 proxy.
pub fn build_http_client(
    proxy_url: Option<&str>,
    timeout: Duration,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder().timeout(timeout);
    if let Some(p) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let proxy = reqwest::Proxy::all(p).map_err(|e| format!("无效的代理地址 `{p}`: {e}"))?;
        builder = builder.proxy(proxy);
    }
    builder
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))
}
