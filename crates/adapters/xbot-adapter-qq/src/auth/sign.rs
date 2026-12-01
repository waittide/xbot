use std::collections::HashSet;
use std::sync::{Arc, LazyLock, RwLock as StdRwLock};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app_info::{BotAppInfo, BotAppInfoOverride};
use crate::error::{NtqqError, Result};
pub use crate::proto::login::SsoSecureInfo;

/// Default local Docker NTQQ SignServer endpoint (`ntqq-sign`).
pub const DEFAULT_LOCAL_SIGN_URL: &str = "http://127.0.0.1:13006/api/sign";

/// Environment variable fallback when `BotConfig.sign_url` is unset/empty.
pub const SIGN_URL_ENV: &str = "XBOT_QQ_SIGN_URL";

/// Environment variable fallback when `BotConfig.sign_token` is unset/empty.
pub const SIGN_TOKEN_ENV: &str = "XBOT_QQ_SIGN_TOKEN";

/// Runtime global QQ SignServer defaults (configured via Web Console / `settings.json`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct GlobalSignConfig {
    pub sign_server_url: String,
    pub sign_server_token: String,
}

impl std::fmt::Debug for GlobalSignConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlobalSignConfig")
            .field("sign_server_url", &self.sign_server_url)
            .field("sign_server_token", &"[REDACTED]")
            .finish()
    }
}

/// Shared handle to live-updated global QQ SignServer defaults.
pub type SharedGlobalSignConfig = Arc<StdRwLock<GlobalSignConfig>>;

/// Source from which the effective global SignServer URL was resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignSource {
    Global,
    Env,
    Default,
}

/// Effective resolved global SignServer endpoint (excluding per-instance overrides).
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedSignEndpoint {
    pub url: String,
    pub token: Option<String>,
    pub source: SignSource,
}

impl std::fmt::Debug for ResolvedSignEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedSignEndpoint")
            .field("url", &self.url)
            .field("token", &"[REDACTED]")
            .field("source", &self.source)
            .finish()
    }
}

/// Resolves the effective global SignServer endpoint in priority order:
/// `global config (settings.json) -> XBOT_QQ_SIGN_URL / XBOT_QQ_SIGN_TOKEN -> DEFAULT_LOCAL_SIGN_URL`.
///
/// Security invariant: when `global.sign_server_url` is explicitly configured, `XBOT_QQ_SIGN_TOKEN`
/// from the environment is NOT sent to the overridden URL unless `global.sign_server_token` is set.
pub fn resolve_global_sign_endpoint(global: Option<&GlobalSignConfig>) -> ResolvedSignEndpoint {
    let global_url = global
        .map(|g| g.sign_server_url.trim())
        .filter(|s| !s.is_empty());
    let global_tok = global
        .map(|g| g.sign_server_token.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    if let Some(url) = global_url {
        return ResolvedSignEndpoint {
            url: url.to_string(),
            token: global_tok,
            source: SignSource::Global,
        };
    }

    let env_url = std::env::var(SIGN_URL_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_tok = std::env::var(SIGN_TOKEN_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let token = global_tok.or(env_tok);
    if let Some(url) = env_url {
        ResolvedSignEndpoint {
            url,
            token,
            source: SignSource::Env,
        }
    } else {
        ResolvedSignEndpoint {
            url: DEFAULT_LOCAL_SIGN_URL.to_string(),
            token,
            source: SignSource::Default,
        }
    }
}

/// Resolves the effective SignServer `(url, token)` for a QQ instance or login session.
///
/// Priority:
/// - URL: `explicit_url -> global.sign_server_url -> XBOT_QQ_SIGN_URL -> DEFAULT_LOCAL_SIGN_URL`
/// - Token:
///   - When `explicit_url` is set, only `explicit_token` is used (never leaks global/env token to a
///     different custom sign server).
///   - When `explicit_url` is empty/unset, `explicit_token -> effective global/env token`.
pub fn resolve_sign_endpoint(
    explicit_url: Option<&str>,
    explicit_token: Option<&str>,
    global: Option<&GlobalSignConfig>,
) -> (String, Option<String>) {
    let exp_url = explicit_url.map(str::trim).filter(|s| !s.is_empty());
    let exp_tok = explicit_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    if let Some(url) = exp_url {
        return (url.to_string(), exp_tok);
    }

    let resolved = resolve_global_sign_endpoint(global);
    (resolved.url, exp_tok.or(resolved.token))
}

/// Returns `true` when `cmd` is a critical login/authentication SSO command that MUST carry a valid signature.
pub fn is_critical_sign_command(cmd: &str) -> bool {
    CRITICAL_SIGN_COMMANDS.contains(cmd)
}

#[derive(Debug, Clone, Copy)]
pub struct SignRequestContext<'a> {
    pub uin: i64,
    pub cmd: &'a str,
    pub seq: i32,
    pub body: &'a [u8],
    pub guid: &'a [u8],
    pub qua: &'a str,
}

#[async_trait]
pub trait BotSignProvider: Send + Sync {
    fn is_whitelist_command(&self, cmd: &str) -> bool {
        WHITELIST_COMMANDS.contains(cmd)
    }

    fn is_critical_command(&self, cmd: &str) -> bool {
        is_critical_sign_command(cmd)
    }

    async fn get_sec_sign(
        &self,
        uin: i64,
        cmd: &str,
        seq: i32,
        body: &[u8],
    ) -> Result<Option<SsoSecureInfo>>;

    async fn get_sec_sign_with_context(
        &self,
        ctx: SignRequestContext<'_>,
    ) -> Result<Option<SsoSecureInfo>> {
        self.get_sec_sign(ctx.uin, ctx.cmd, ctx.seq, ctx.body).await
    }

    async fn fetch_app_info(&self) -> Option<BotAppInfoOverride> {
        None
    }
}

#[derive(Clone)]
pub struct DefaultSignProvider {
    explicit_url: Option<String>,
    explicit_token: Option<String>,
    global: Option<SharedGlobalSignConfig>,
    explicit_only: bool,
    client: reqwest::Client,
}

impl std::fmt::Debug for DefaultSignProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (url, _) = self.resolve_current();
        f.debug_struct("DefaultSignProvider")
            .field("url", &url)
            .field("token", &"[REDACTED]")
            .finish()
    }
}

#[derive(Serialize)]
struct ClassicSignRequest<'a> {
    cmd: &'a str,
    seq: i32,
    src: String,
    uin: i64,
}

#[derive(Serialize)]
struct MilkySecSignRequest<'a> {
    uin: i64,
    command: &'a str,
    seq: i32,
    body: String,
    guid: String,
    qua: &'a str,
}

#[derive(Default, Deserialize)]
struct SignFields {
    #[serde(default, alias = "sec_sign", alias = "secSign")]
    sign: String,
    #[serde(default, alias = "sec_token", alias = "secToken")]
    token: String,
    #[serde(default, alias = "sec_extra", alias = "secExtra")]
    extra: String,
}

fn is_sec_sign_endpoint(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    if let Ok(parsed) = reqwest::Url::parse(trimmed) {
        return parsed.path().trim_end_matches('/').ends_with("/sec-sign");
    }
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    without_query.trim_end_matches('/').ends_with("/sec-sign")
}

fn decode_hex_field(
    field_name: &str,
    raw_hex: &str,
) -> std::result::Result<Option<Vec<u8>>, String> {
    let trimmed = raw_hex.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let clean = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if clean.is_empty() {
        return Ok(None);
    }
    hex::decode(clean)
        .map(Some)
        .map_err(|e| format!("字段 `{field_name}` 不是有效的十六进制字符串: {e}"))
}

fn extract_sign_fields(
    root: &Value,
    milky_dialect: bool,
) -> std::result::Result<SignFields, String> {
    let obj = root
        .as_object()
        .ok_or_else(|| "签名服务返回的 JSON 根节点不是对象".to_string())?;

    if let Some(code) = obj.get("code").and_then(Value::as_i64)
        && code != 0
    {
        let msg = obj
            .get("message")
            .or_else(|| obj.get("msg"))
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Err(format!("签名服务返回业务错误 (code={code}): {msg}"));
    }

    if let Some(val_node) = obj.get("value").filter(|v| v.is_object()) {
        return serde_json::from_value::<SignFields>(val_node.clone())
            .map_err(|e| format!("解析 `value` 签名字段失败: {e}"));
    }

    if let Some(data_node) = obj.get("data").filter(|v| v.is_object()) {
        return serde_json::from_value::<SignFields>(data_node.clone())
            .map_err(|e| format!("解析 `data` 签名字段失败: {e}"));
    }

    if !milky_dialect
        && (obj.contains_key("sign")
            || obj.contains_key("sec_sign")
            || obj.contains_key("token")
            || obj.contains_key("extra"))
    {
        return serde_json::from_value::<SignFields>(root.clone())
            .map_err(|e| format!("解析扁平签名字段失败: {e}"));
    }

    Err("响应 JSON 缺少 `value` / `data` / `sign` 签名字段".to_string())
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    if trimmed.chars().count() > max_chars {
        out.push_str("...");
    }
    format!(" ({out})")
}

pub fn candidate_app_info_urls(sign_url: &str) -> Vec<String> {
    let trimmed = sign_url.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return Vec::new();
    };

    let with_path = |new_path: &str| -> String {
        let mut u = parsed.clone();
        u.set_query(None);
        u.set_fragment(None);
        u.set_path(new_path);
        u.to_string()
    };

    let mut out = Vec::with_capacity(5);
    let mut push_unique = |candidate: String| {
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    };

    let clean_path = parsed.path().trim_end_matches('/');
    if clean_path.ends_with("/appinfo") {
        push_unique(with_path(clean_path));
    } else if !clean_path.is_empty() && !clean_path.ends_with("/sec-sign") {
        push_unique(with_path(&format!("{clean_path}/appinfo")));
    }

    if let Some((parent, _last)) = clean_path.rsplit_once('/') {
        let sibling = if parent.is_empty() {
            "/appinfo".to_string()
        } else {
            format!("{parent}/appinfo")
        };
        push_unique(with_path(&sibling));
    }

    push_unique(with_path("/api/sign/appinfo"));
    push_unique(with_path("/appinfo"));
    push_unique(with_path("/api/appinfo"));
    out
}

fn pick_str(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = obj
            .get(*k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    None
}

fn pick_i64(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<i64> {
    for k in keys {
        if let Some(val) = obj.get(*k) {
            if let Some(n) = val.as_i64() {
                return Some(n);
            }
            if let Some(u) = val.as_u64().and_then(|u| i64::try_from(u).ok()) {
                return Some(u);
            }
            if let Some(n) = val
                .as_str()
                .map(str::trim)
                .and_then(|s| s.parse::<i64>().ok())
            {
                return Some(n);
            }
        }
    }
    None
}

pub fn parse_app_info_json(root: &Value) -> Option<BotAppInfoOverride> {
    let outer = root.as_object()?;
    let target = outer
        .get("data")
        .and_then(Value::as_object)
        .or_else(|| outer.get("value").and_then(Value::as_object))
        .unwrap_or(outer);

    let ovr = BotAppInfoOverride {
        os: pick_str(target, &["Os", "os", "OS"]),
        vendor_os: pick_str(target, &["VendorOs", "vendorOs", "vendor_os"]),
        kernel: pick_str(target, &["Kernel", "kernel"]),
        qua: pick_str(target, &["Qua", "qua", "QUA"]),
        current_version: pick_str(
            target,
            &["CurrentVersion", "currentVersion", "current_version"],
        ),
        pt_version: pick_str(
            target,
            &["PtVersion", "PTVersion", "ptVersion", "pt_version"],
        ),
        sso_version: pick_i64(target, &["SsoVersion", "ssoVersion", "sso_version"])
            .and_then(|n| i32::try_from(n).ok()),
        package_name: pick_str(target, &["PackageName", "packageName", "package_name"]),
        wt_login_sdk: pick_str(
            target,
            &[
                "WtLoginSdk",
                "wtLoginSdk",
                "wt_login_sdk",
                "SdkVersion",
                "sdkVersion",
                "sdk_version",
            ],
        ),
        misc_bit_map: pick_i64(
            target,
            &[
                "MiscBitmap",
                "MiscBitMap",
                "miscBitmap",
                "miscBitMap",
                "misc_bit_map",
                "misc_bitmap",
            ],
        )
        .and_then(|n| u32::try_from(n).ok()),
        sub_sig_map: pick_i64(target, &["SubSigMap", "subSigMap", "sub_sig_map"])
            .and_then(|n| u32::try_from(n).ok()),
        main_sig_map: pick_i64(target, &["MainSigMap", "mainSigMap", "main_sig_map"])
            .and_then(|n| u32::try_from(n).ok()),
        app_id: pick_i64(target, &["AppId", "appId", "app_id"]).and_then(|n| i32::try_from(n).ok()),
        sub_app_id: pick_i64(
            target,
            &[
                "SubAppId",
                "subAppId",
                "sub_app_id",
                "AppIdQrCode",
                "appIdQrCode",
                "app_id_qrcode",
            ],
        )
        .and_then(|n| i32::try_from(n).ok()),
        app_client_version: pick_i64(
            target,
            &[
                "AppClientVersion",
                "appClientVersion",
                "app_client_version",
                "BuildVersion",
                "buildVersion",
                "build_version",
            ],
        )
        .and_then(|n| u16::try_from(n).ok())
        .filter(|&n| n > 0),
    };

    ovr.has_meaningful_fields().then_some(ovr)
}

impl DefaultSignProvider {
    #[cfg(test)]
    pub fn new(url: impl Into<String>) -> Self {
        Self::with_token(url, None)
    }

    #[cfg(test)]
    pub fn with_token(url: impl Into<String>, token: Option<String>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        let normalized_token = token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        Self {
            explicit_url: Some(url.into().trim().to_string()),
            explicit_token: normalized_token,
            global: None,
            explicit_only: true,
            client,
        }
    }

    #[cfg(test)]
    pub fn from_config_or_env(sign_url: Option<&str>, sign_token: Option<&str>) -> Self {
        Self::from_config_with_global(sign_url, sign_token, None)
    }

    pub fn from_config_with_global(
        sign_url: Option<&str>,
        sign_token: Option<&str>,
        global: Option<SharedGlobalSignConfig>,
    ) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        let explicit_url = sign_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let explicit_token = sign_token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        Self {
            explicit_url,
            explicit_token,
            global,
            explicit_only: false,
            client,
        }
    }

    fn resolve_current(&self) -> (String, Option<String>) {
        if self.explicit_only {
            return (
                self.explicit_url.clone().unwrap_or_default(),
                self.explicit_token.clone(),
            );
        }
        let global_snap = self
            .global
            .as_ref()
            .map(|g| g.read().unwrap_or_else(|e| e.into_inner()).clone());
        resolve_sign_endpoint(
            self.explicit_url.as_deref(),
            self.explicit_token.as_deref(),
            global_snap.as_ref(),
        )
    }

    #[cfg(test)]
    pub fn url(&self) -> String {
        self.resolve_current().0
    }

    #[cfg(test)]
    pub fn has_token(&self) -> bool {
        self.resolve_current().1.is_some()
    }

    #[cfg(test)]
    pub fn is_milky_sec_sign(&self) -> bool {
        is_sec_sign_endpoint(&self.resolve_current().0)
    }

    fn handle_sign_failure(
        &self,
        cmd: &str,
        is_critical: bool,
        reason: String,
    ) -> Result<Option<SsoSecureInfo>> {
        if is_critical {
            Err(NtqqError::Auth(reason))
        } else {
            tracing::warn!(command = %cmd, "{reason}");
            Ok(None)
        }
    }
}

#[async_trait]
impl BotSignProvider for DefaultSignProvider {
    async fn get_sec_sign(
        &self,
        uin: i64,
        cmd: &str,
        seq: i32,
        body: &[u8],
    ) -> Result<Option<SsoSecureInfo>> {
        let default_app = BotAppInfo::linux();
        let empty_guid = [0u8; 16];
        self.get_sec_sign_with_context(SignRequestContext {
            uin,
            cmd,
            seq,
            body,
            guid: &empty_guid,
            qua: &default_app.qua,
        })
        .await
    }

    async fn get_sec_sign_with_context(
        &self,
        ctx: SignRequestContext<'_>,
    ) -> Result<Option<SsoSecureInfo>> {
        if !self.is_whitelist_command(ctx.cmd) {
            return Ok(None);
        }

        let (url, token) = self.resolve_current();
        let is_critical = self.is_critical_command(ctx.cmd);
        if url.is_empty() {
            return self.handle_sign_failure(
                ctx.cmd,
                is_critical,
                format!(
                    "QQ 关键登录指令 `{}` 签名失败：签名服务地址 (signServerUrl) 为空，请确认本地 ntqq-sign 容器已启动 ({DEFAULT_LOCAL_SIGN_URL}) 或配置有效的签名服务地址",
                    ctx.cmd
                ),
            );
        }

        let milky = is_sec_sign_endpoint(&url);
        let mut req_builder = self.client.post(&url);
        if let Some(tok) = &token {
            req_builder = req_builder.bearer_auth(tok);
        }

        req_builder = if milky {
            req_builder.json(&MilkySecSignRequest {
                uin: ctx.uin,
                command: ctx.cmd,
                seq: ctx.seq,
                body: hex::encode(ctx.body),
                guid: hex::encode(ctx.guid),
                qua: ctx.qua,
            })
        } else {
            req_builder.json(&ClassicSignRequest {
                cmd: ctx.cmd,
                seq: ctx.seq,
                src: hex::encode_upper(ctx.body),
                uin: ctx.uin,
            })
        };

        let resp = match req_builder.send().await {
            Ok(r) => r,
            Err(e) => {
                return self.handle_sign_failure(
                    ctx.cmd,
                    is_critical,
                    format!(
                        "QQ 登录/协议指令 `{}` 请求签名服务 ({}) 失败：{e}。请确认本地 ntqq-sign 容器已启动并监听对应端口，或检查 signServerUrl 配置",
                        ctx.cmd, url
                    ),
                );
            }
        };

        let status = resp.status();
        if !status.is_success() {
            let preview = resp
                .text()
                .await
                .map(|t| truncate_preview(&t, 160))
                .unwrap_or_default();
            return self.handle_sign_failure(
                ctx.cmd,
                is_critical,
                format!(
                    "QQ 登录/协议指令 `{}` 签名服务 ({}) 返回 HTTP {status}{preview}。请检查签名服务路径或 signServerToken 鉴权令牌是否正确",
                    ctx.cmd, url
                ),
            );
        }

        let raw_json: Value = match resp.json().await {
            Ok(v) => v,
            Err(e) => {
                return self.handle_sign_failure(
                    ctx.cmd,
                    is_critical,
                    format!(
                        "QQ 登录/协议指令 `{}` 解析签名服务 ({}) JSON 响应失败：{e}",
                        ctx.cmd, url
                    ),
                );
            }
        };

        let fields = match extract_sign_fields(&raw_json, milky) {
            Ok(f) => f,
            Err(detail) => {
                return self.handle_sign_failure(
                    ctx.cmd,
                    is_critical,
                    format!(
                        "QQ 登录/协议指令 `{}` 签名服务 ({}) 响应无效：{detail}",
                        ctx.cmd, url
                    ),
                );
            }
        };

        let sec_sign = match decode_hex_field("sign", &fields.sign) {
            Ok(v) => v,
            Err(detail) => {
                return self.handle_sign_failure(
                    ctx.cmd,
                    is_critical,
                    format!(
                        "QQ 登录/协议指令 `{}` 签名服务 ({}) 返回的签名格式错误：{detail}",
                        ctx.cmd, url
                    ),
                );
            }
        };

        let sec_token = match decode_hex_field("token", &fields.token) {
            Ok(v) => v,
            Err(detail) => {
                return self.handle_sign_failure(
                    ctx.cmd,
                    is_critical,
                    format!(
                        "QQ 登录/协议指令 `{}` 签名服务 ({}) 返回的 token 格式错误：{detail}",
                        ctx.cmd, url
                    ),
                );
            }
        };

        let sec_extra = match decode_hex_field("extra", &fields.extra) {
            Ok(v) => v,
            Err(detail) => {
                return self.handle_sign_failure(
                    ctx.cmd,
                    is_critical,
                    format!(
                        "QQ 登录/协议指令 `{}` 签名服务 ({}) 返回的 extra 格式错误：{detail}",
                        ctx.cmd, url
                    ),
                );
            }
        };

        if sec_sign.as_ref().is_none_or(Vec::is_empty) {
            return self.handle_sign_failure(
                ctx.cmd,
                is_critical,
                format!(
                    "QQ 关键登录指令 `{}` 签名服务 ({}) 返回了空签名 (sec_sign 为空)，已拒绝发送未签名登录请求以避免触发「请升级版本」拦截",
                    ctx.cmd, url
                ),
            );
        }

        Ok(Some(SsoSecureInfo {
            sec_sign,
            sec_token,
            sec_extra,
        }))
    }

    async fn fetch_app_info(&self) -> Option<BotAppInfoOverride> {
        let (url, token) = self.resolve_current();
        let candidates = candidate_app_info_urls(&url);
        if candidates.is_empty() {
            return None;
        }

        tokio::time::timeout(Duration::from_secs(3), async {
            for candidate_url in candidates {
                let mut req = self
                    .client
                    .get(&candidate_url)
                    .timeout(Duration::from_secs(2));
                if let Some(tok) = &token {
                    req = req.bearer_auth(tok);
                }
                let Ok(resp) = req.send().await else {
                    continue;
                };
                if !resp.status().is_success() {
                    continue;
                }
                let Ok(val) = resp.json::<Value>().await else {
                    continue;
                };
                if let Some(ovr) = parse_app_info_json(&val) {
                    return Some(ovr);
                }
            }
            None
        })
        .await
        .ok()
        .flatten()
    }
}

/// Critical login/authentication SSO commands that MUST NOT silently fall back to unsigned packets.
pub static CRITICAL_SIGN_COMMANDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    HashSet::from([
        "wtlogin.trans_emp",
        "wtlogin.login",
        "wtlogin.exchange_emp",
        "trpc.login.ecdh.EcdhService.SsoKeyExchange",
        "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLoginNewDevice",
        "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLoginUnusualDevice",
    ])
});

/// Commands requiring SSO signature (aligned with `Lagrange.Core/Common/BotSignProvider.cs`).
pub static WHITELIST_COMMANDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    HashSet::from([
        "AvatarInfoSvr.QQHeadUrlReq",
        "ConfigPushSvc.PushResp",
        "ConnAuthSvr.fast_qq_login",
        "ConnAuthSvr.get_app_info",
        "ConnAuthSvr.get_app_info_emp",
        "ConnAuthSvr.get_auth_api_list",
        "ConnAuthSvr.get_auth_api_list_emp",
        "ConnAuthSvr.sdk_auth_api",
        "ConnAuthSvr.sdk_auth_api_emp",
        "HttpConn.0x6ff_501",
        "IncreaseURLSvr.QQHeadUrlReq",
        "MessageSvc.PbBindUinGetMsg",
        "MessageSvc.PbGetGroupMsg",
        "MessageSvc.PbGetMsg",
        "MessageSvc.PbGetRoamMsg",
        "MessageSvc.PbSendMsg",
        "MsgProxy.SendMsg",
        "OidbSvc.0x480_9",
        "OidbSvc.0x480_9_IMCore",
        "OidbSvc.0x4ff_9",
        "OidbSvc.0x4ff_9_IMCore",
        "OidbSvc.0x56c_6",
        "OidbSvc.0x570_8",
        "OidbSvc.0x5d0_1",
        "OidbSvc.0x5eb_15",
        "OidbSvc.0x5eb_22",
        "OidbSvc.0x5eb_42073",
        "OidbSvc.0x5eb_42261",
        "OidbSvc.0x5eb_43",
        "OidbSvc.0x5eb_96",
        "OidbSvc.0x5eb_99",
        "OidbSvc.0x5eb_common",
        "OidbSvc.0x6d6_0",
        "OidbSvc.0x6d6_2",
        "OidbSvc.0x6d6_3",
        "OidbSvc.0x6d7_0",
        "OidbSvc.0x6d9_4",
        "OidbSvc.0x758_0",
        "OidbSvc.0x758_1",
        "OidbSvc.0x787_0",
        "OidbSvc.0x787_1",
        "OidbSvc.0x787_11",
        "OidbSvc.0x852_35",
        "OidbSvc.0x852_48",
        "OidbSvc.0x88d_0",
        "OidbSvc.0x88d_1",
        "OidbSvc.0x88d_7",
        "OidbSvc.0x899_0",
        "OidbSvc.0x899_9",
        "OidbSvc.0x89a_0",
        "OidbSvc.0x8a0_0",
        "OidbSvc.0x8a1_0",
        "OidbSvc.0x8a1_7",
        "OidbSvc.0xb77_9",
        "OidbSvc.0xdc2_9",
        "OidbSvcTrpcTcp.0x1017_1",
        "OidbSvcTrpcTcp.0x101b_1",
        "OidbSvcTrpcTcp.0x101e_1",
        "OidbSvcTrpcTcp.0x101e_2",
        "OidbSvcTrpcTcp.0x102a_0",
        "OidbSvcTrpcTcp.0x102a_1",
        "OidbSvcTrpcTcp.0x102a_3",
        "OidbSvcTrpcTcp.0x105b_1",
        "OidbSvcTrpcTcp.0x1092_0",
        "OidbSvcTrpcTcp.0x10c0_1",
        "OidbSvcTrpcTcp.0x10c0_2",
        "OidbSvcTrpcTcp.0x10c8_1",
        "OidbSvcTrpcTcp.0x10c8_2",
        "OidbSvcTrpcTcp.0x10d8_1",
        "OidbSvcTrpcTcp.0x10db_1",
        "OidbSvcTrpcTcp.0x10e4_1",
        "OidbSvcTrpcTcp.0x10ed_1",
        "OidbSvcTrpcTcp.0x10f4_1",
        "OidbSvcTrpcTcp.0x1100_1",
        "OidbSvcTrpcTcp.0x1102_1",
        "OidbSvcTrpcTcp.0x1103_1",
        "OidbSvcTrpcTcp.0x1105_1",
        "OidbSvcTrpcTcp.0x1107_1",
        "OidbSvcTrpcTcp.0x110d_1",
        "OidbSvcTrpcTcp.0x112a_1",
        "OidbSvcTrpcTcp.0x112a_2",
        "OidbSvcTrpcTcp.0x112e_1",
        "OidbSvcTrpcTcp.0x1130_1",
        "OidbSvcTrpcTcp.0x116c_1",
        "OidbSvcTrpcTcp.0x116d_1",
        "OidbSvcTrpcTcp.0x1194_1",
        "OidbSvcTrpcTcp.0x11c4_100",
        "OidbSvcTrpcTcp.0x11c4_200",
        "OidbSvcTrpcTcp.0x11c5_100",
        "OidbSvcTrpcTcp.0x11c5_200",
        "OidbSvcTrpcTcp.0x11e9_100",
        "OidbSvcTrpcTcp.0x11e9_200",
        "OidbSvcTrpcTcp.0x11ea_100",
        "OidbSvcTrpcTcp.0x11ea_200",
        "OidbSvcTrpcTcp.0x11ec_1",
        "OidbSvcTrpcTcp.0x121e_0",
        "OidbSvcTrpcTcp.0x1224_0",
        "OidbSvcTrpcTcp.0x1225_0",
        "OidbSvcTrpcTcp.0x123c_1",
        "OidbSvcTrpcTcp.0x1250_0",
        "OidbSvcTrpcTcp.0x1258_1",
        "OidbSvcTrpcTcp.0x125b_500",
        "OidbSvcTrpcTcp.0x1262_19",
        "OidbSvcTrpcTcp.0x126d_100",
        "OidbSvcTrpcTcp.0x126d_200",
        "OidbSvcTrpcTcp.0x126e_100",
        "OidbSvcTrpcTcp.0x126e_200",
        "OidbSvcTrpcTcp.0x1277_0",
        "OidbSvcTrpcTcp.0x127a_0",
        "OidbSvcTrpcTcp.0x1289_1",
        "OidbSvcTrpcTcp.0x12a9_200",
        "OidbSvcTrpcTcp.0x12b1_0",
        "OidbSvcTrpcTcp.0x55f_0",
        "OidbSvcTrpcTcp.0x587_74",
        "OidbSvcTrpcTcp.0x5cf_11",
        "OidbSvcTrpcTcp.0x644_1",
        "OidbSvcTrpcTcp.0x6d6_0",
        "OidbSvcTrpcTcp.0x6d6_2",
        "OidbSvcTrpcTcp.0x6d6_3",
        "OidbSvcTrpcTcp.0x6d8_1",
        "OidbSvcTrpcTcp.0x6d9_2",
        "OidbSvcTrpcTcp.0x6d9_4",
        "OidbSvcTrpcTcp.0x758_1",
        "OidbSvcTrpcTcp.0x787_1",
        "OidbSvcTrpcTcp.0x7c1_1",
        "OidbSvcTrpcTcp.0x7c2_5",
        "OidbSvcTrpcTcp.0x88d_0",
        "OidbSvcTrpcTcp.0x88d_111",
        "OidbSvcTrpcTcp.0x88d_14",
        "OidbSvcTrpcTcp.0x899_0",
        "OidbSvcTrpcTcp.0x899_1",
        "OidbSvcTrpcTcp.0x899_9",
        "OidbSvcTrpcTcp.0x89a_0",
        "OidbSvcTrpcTcp.0x89a_15",
        "OidbSvcTrpcTcp.0x8a0_1",
        "OidbSvcTrpcTcp.0x8a1_7",
        "OidbSvcTrpcTcp.0x8f9_14",
        "OidbSvcTrpcTcp.0x8fc_3",
        "OidbSvcTrpcTcp.0x901f_1",
        "OidbSvcTrpcTcp.0x902e_1",
        "OidbSvcTrpcTcp.0x9076_1",
        "OidbSvcTrpcTcp.0x9078_1",
        "OidbSvcTrpcTcp.0x9079_1",
        "OidbSvcTrpcTcp.0x911a_19",
        "OidbSvcTrpcTcp.0x911a_22",
        "OidbSvcTrpcTcp.0x9124_0",
        "OidbSvcTrpcTcp.0x9127_1",
        "OidbSvcTrpcTcp.0x9144_1",
        "OidbSvcTrpcTcp.0x9176_1",
        "OidbSvcTrpcTcp.0x917b_1",
        "OidbSvcTrpcTcp.0x91b6_1",
        "OidbSvcTrpcTcp.0x929b_0",
        "OidbSvcTrpcTcp.0x92d5_0",
        "OidbSvcTrpcTcp.0x92e3_0",
        "OidbSvcTrpcTcp.0x92e4_0",
        "OidbSvcTrpcTcp.0x92eb_0",
        "OidbSvcTrpcTcp.0x930d_0",
        "OidbSvcTrpcTcp.0x930e_0",
        "OidbSvcTrpcTcp.0x93d7_1",
        "OidbSvcTrpcTcp.0x9409_7",
        "OidbSvcTrpcTcp.0x9409_10",
        "OidbSvcTrpcTcp.0x9409_11",
        "OidbSvcTrpcTcp.0x9409_12",
        "OidbSvcTrpcTcp.0x9409_13",
        "OidbSvcTrpcTcp.0x9409_14",
        "OidbSvcTrpcTcp.0x9409_15",
        "OidbSvcTrpcTcp.0x9409_16",
        "OidbSvcTrpcTcp.0x9409_18",
        "OidbSvcTrpcTcp.0x9559_0",
        "OidbSvcTrpcTcp.0x955f_1",
        "OidbSvcTrpcTcp.0x9560_1",
        "OidbSvcTrpcTcp.0x962a_1",
        "OidbSvcTrpcTcp.0x9689_1",
        "OidbSvcTrpcTcp.0x972_6",
        "OidbSvcTrpcTcp.0x9a2_8",
        "OidbSvcTrpcTcp.0x9a2_12",
        "OidbSvcTrpcTcp.0xa80_1",
        "OidbSvcTrpcTcp.0xaf6_0",
        "OidbSvcTrpcTcp.0xb77_57",
        "OidbSvcTrpcTcp.0xcd5",
        "OidbSvcTrpcTcp.0xdc2_34",
        "OidbSvcTrpcTcp.0xe37_700",
        "OidbSvcTrpcTcp.0xe37_800",
        "OidbSvcTrpcTcp.0xe37_1200",
        "OidbSvcTrpcTcp.0xe37_1700",
        "OidbSvcTrpcTcp.0xf55_1",
        "OidbSvcTrpcTcp.0xf57_1",
        "OidbSvcTrpcTcp.0xf57_9",
        "OidbSvcTrpcTcp.0xf57_106",
        "OidbSvcTrpcTcp.0xf59_1",
        "OidbSvcTrpcTcp.0xf59_2",
        "OidbSvcTrpcTcp.0xf5b_1",
        "OidbSvcTrpcTcp.0xf5d_1",
        "OidbSvcTrpcTcp.0xf5d_11",
        "OidbSvcTrpcTcp.0xf65_1",
        "OidbSvcTrpcTcp.0xf65_10",
        "OidbSvcTrpcTcp.0xf67_1",
        "OidbSvcTrpcTcp.0xf67_5",
        "OidbSvcTrpcTcp.0xf6e_1",
        "OidbSvcTrpcTcp.0xf88_1",
        "OidbSvcTrpcTcp.0xf89_1",
        "OidbSvcTrpcTcp.0xfa5_1",
        "OidbSvcTrpcTcp.0xfc9_1",
        "OidbSvcTrpcTcp.0xfd4_1",
        "OidbSvcTrpcTcp.0xfe1",
        "OidbSvcTrpcTcp.0xfe1_2",
        "OidbSvcTrpcTcp.0xfe1_8",
        "OidbSvcTrpcTcp.0xfe4_2",
        "OidbSvcTrpcTcp.0xfe5_2",
        "OidbSvcTrpcTcp.0xfe7_2",
        "OidbSvcTrpcTcp.0xfe7_3",
        "OidbSvcTrpcTcp.0xfe7_4",
        "PbMessageSvc.PbUnReadMsgSeq",
        "ProfileService.GetSimpleInfo",
        "ProfileService.GroupMngReq",
        "ProfileService.Pb.ReqSystemMsgAction.Group",
        "ProfileService.Pb.ReqSystemMsgNew.Group",
        "ProfileService.ReqBatchProcess",
        "ProfileService.SimpleInfo",
        "ProfileService.getGroupInfoReq",
        "PttStore.GroupPttDown",
        "RegPrxySvc.infoLogin",
        "RegPrxySvc.infoSync",
        "StatSvc.GetDevLoginInfo",
        "StatSvc.GetOnlineStatus",
        "StatSvc.SetStatusFromClient",
        "StatSvc.SimpleGet",
        "StatSvc.register",
        "SummaryCard.ReqSummaryCard",
        "VisitorSvc.ReqFavorite",
        "friendlist.AddFriendReq",
        "friendlist.GetFriendListReq",
        "friendlist.GetMultiTroopInfoReq",
        "friendlist.GetTroopListReqV2",
        "friendlist.GetTroopMemberList",
        "friendlist.GetTroopMemberListReq",
        "friendlist.ModifyGroupInfoReq",
        "friendlist.addFriend",
        "friendlist.getFriendGroupList",
        "friendlist.getTroopMemberList",
        "trpc.QQService.CommonLogic.StatusService.SsoGetLikeList",
        "trpc.group.long_msg_interface.MsgService.SsoRecvLongMsg",
        "trpc.group.long_msg_interface.MsgService.SsoSendLongMsg",
        "trpc.login.ecdh.EcdhService.SsoKeyExchange",
        "trpc.login.ecdh.EcdhService.SsoNTLoginAuthCodeLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginAuthLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginAuthNewDevice",
        "trpc.login.ecdh.EcdhService.SsoNTLoginCheckA1List",
        "trpc.login.ecdh.EcdhService.SsoNTLoginCheckGateWayCode",
        "trpc.login.ecdh.EcdhService.SsoNTLoginCheckSms",
        "trpc.login.ecdh.EcdhService.SsoNTLoginCheckThirdCode",
        "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLoginUnusualDevice",
        "trpc.login.ecdh.EcdhService.SsoNTLoginGetSaltList",
        "trpc.login.ecdh.EcdhService.SsoNTLoginGetSms",
        "trpc.login.ecdh.EcdhService.SsoNTLoginOptimusLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLoginNewDevice",
        "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLoginUnusualDevice",
        "trpc.login.ecdh.EcdhService.SsoNTLoginRapidLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginRefreshA2",
        "trpc.login.ecdh.EcdhService.SsoNTLoginRefreshTicket",
        "trpc.login.ecdh.EcdhService.SsoNTLoginTGTExchangeFastLogin",
        "trpc.login.ecdh.EcdhService.SsoOIDB0x916a",
        "trpc.login.ecdh.EcdhService.SsoOIDB0x916b",
        "trpc.login.ecdh.EcdhService.SsoOIDB0x916c",
        "trpc.login.ecdh.EcdhService.SsoOIDB0x916d",
        "trpc.login.ecdh.EcdhService.SsoQRLoginAuthQr",
        "trpc.login.ecdh.EcdhService.SsoQRLoginCancleQr",
        "trpc.login.ecdh.EcdhService.SsoQRLoginGenQr",
        "trpc.login.ecdh.EcdhService.SsoQRLoginRejectQr",
        "trpc.login.ecdh.EcdhService.SsoQRLoginScanQr",
        "trpc.lplan.like_svr.Like.SsoDoLike",
        "trpc.msg.msg_svc.MsgService.SsoC2CRecallMsg",
        "trpc.msg.msg_svc.MsgService.SsoGetPeerSeq",
        "trpc.msg.msg_svc.MsgService.SsoReadedReport",
        "trpc.msg.olpush.OlPushService.SsoPushAck",
        "trpc.msg.register_proxy.RegisterProxy.PushParams",
        "trpc.msg.register_proxy.RegisterProxy.SsoInfoSync",
        "trpc.o3.ecdh_access.EcdhAccess.SsoEstablishShareKey",
        "trpc.o3.ecdh_access.EcdhAccess.SsoSecureA2Access",
        "trpc.o3.ecdh_access.EcdhAccess.SsoSecureA2Establish",
        "trpc.o3.ecdh_access.EcdhAccess.SsoSecureAccess",
        "trpc.o3.report.Report.SsoReport",
        "trpc.qq_new_tech.status_svc.StatusService.Register",
        "trpc.qq_new_tech.status_svc.StatusService.SetStatus",
        "trpc.qq_new_tech.status_svc.StatusService.SsoHeartBeat",
        "trpc.qq_new_tech.status_svc.StatusService.UnRegister",
        "wtlogin.device_lock",
        "wtlogin.exchange_emp",
        "wtlogin.log_report",
        "wtlogin.login",
        "wtlogin.name2uin",
        "wtlogin.qrlogin",
        "wtlogin.register",
        "wtlogin.trans_emp",
        "wtlogin_device.login",
        "wtlogin_device.tran_sim_emp",
    ])
});
