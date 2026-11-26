use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Mutex, broadcast};
use xbot_domain::{DomainError, DomainResult, ProtocolSession};

use crate::app_info::{BotConfig, Protocols};
use crate::client::NtqqClient;
use crate::crypto::hash::md5_bytes;
use crate::keystore::BotKeystore;
use crate::services::{
    CaptchaTicket, NewDevicePollHttpState, NtLoginOutcome, fetch_new_device_qr,
    poll_new_device_qr_http,
};
use crate::wtlogin::{QrCodeState, render_qr_svg};
use crate::{QqAdapterSettings, QqProtocolSession, ntqq_to_domain_err};

pub const LOGIN_SESSION_TTL: Duration = Duration::from_secs(300);
pub const MAX_PENDING_LOGIN_SESSIONS: usize = 32;
pub const QR_EXPIRES_IN_SECS: u64 = 120;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrStartRequest {
    #[serde(default)]
    pub bot_id: Option<i64>,
    #[serde(default)]
    pub nickname: Option<String>,
    #[serde(default)]
    pub sub_protocol: Option<String>,
    #[serde(default)]
    pub sign_server_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_server_token: Option<String>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub use_ipv6: Option<bool>,
    #[serde(default)]
    pub auto_connect: Option<bool>,
}

impl std::fmt::Debug for QrStartRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QrStartRequest")
            .field("bot_id", &self.bot_id)
            .field("nickname", &self.nickname)
            .field("sub_protocol", &self.sub_protocol)
            .field("sign_server_url", &self.sign_server_url)
            .field("sign_server_token", &"[REDACTED]")
            .field("device_name", &self.device_name)
            .field("use_ipv6", &self.use_ipv6)
            .field("auto_connect", &self.auto_connect)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrStartResponse {
    pub session_id: String,
    pub qr_svg: String,
    pub qr_url: String,
    pub expires_in: u64,
}

#[derive(Debug, Clone)]
pub struct ReadyQqAccount {
    pub bot_id: i64,
    pub uin: i64,
    pub nickname: String,
    pub auto_connect: bool,
    pub settings: Value,
    pub session: Arc<QqProtocolSession>,
}

impl ReadyQqAccount {
    pub fn as_protocol_session(&self) -> Arc<dyn ProtocolSession> {
        Arc::clone(&self.session) as Arc<dyn ProtocolSession>
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrPollResult {
    pub session_id: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uin: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip)]
    pub ready_account: Option<ReadyQqAccount>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordStartRequest {
    pub uin: i64,
    pub password: String,
    #[serde(default)]
    pub nickname: Option<String>,
    #[serde(default)]
    pub sub_protocol: Option<String>,
    #[serde(default)]
    pub sign_server_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_server_token: Option<String>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub use_ipv6: Option<bool>,
    #[serde(default)]
    pub auto_connect: Option<bool>,
}

impl std::fmt::Debug for PasswordStartRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordStartRequest")
            .field("uin", &self.uin)
            .field("password", &"[REDACTED]")
            .field("nickname", &self.nickname)
            .field("sub_protocol", &self.sub_protocol)
            .field("sign_server_url", &self.sign_server_url)
            .field("sign_server_token", &"[REDACTED]")
            .field("device_name", &self.device_name)
            .field("use_ipv6", &self.use_ipv6)
            .field("auto_connect", &self.auto_connect)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordStepResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uin: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captcha_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verify_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qr_svg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip)]
    pub ready_account: Option<ReadyQqAccount>,
}

struct PasswordSecretHash([u8; 16]);

impl Drop for PasswordSecretHash {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&mut self.0);
    }
}

enum PendingKind {
    Qr {
        requested_bot_id: Option<i64>,
        last_scanned_uin: Option<i64>,
    },
    PasswordCaptcha {
        uin: i64,
        password_md5: PasswordSecretHash,
        captcha_sid: String,
    },
    PasswordNewDevice {
        uin: i64,
        interface_url: String,
        verify_url: String,
        qr_svg: String,
        poll_token: String,
    },
}

struct PendingLoginSession {
    created_at: Instant,
    settings: QqAdapterSettings,
    requested_nickname: Option<String>,
    auto_connect: bool,
    client: Arc<NtqqClient>,
    event_tx: broadcast::Sender<xbot_domain::DomainEvent>,
    kind: PendingKind,
}

fn generate_session_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn zeroize_string(s: &mut String) {
    let mut buf = std::mem::take(s).into_bytes();
    buf.fill(0);
    std::hint::black_box(&mut buf);
}

fn invalid_input(field: &str, reason: impl Into<String>) -> DomainError {
    DomainError::InvalidInput {
        field: field.to_string(),
        reason: reason.into(),
    }
}

pub struct QqLoginManager {
    data_dir: PathBuf,
    ttl: Duration,
    max_sessions: usize,
    msf_endpoint_override: Option<String>,
    new_device_qr_base_override: Option<String>,
    sessions: Mutex<HashMap<String, PendingLoginSession>>,
}

impl QqLoginManager {
    pub fn new(data_dir: impl Into<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            data_dir: data_dir.into(),
            ttl: LOGIN_SESSION_TTL,
            max_sessions: MAX_PENDING_LOGIN_SESSIONS,
            msf_endpoint_override: None,
            new_device_qr_base_override: None,
            sessions: Mutex::new(HashMap::new()),
        })
    }

    pub fn with_options(
        data_dir: impl Into<PathBuf>,
        ttl: Duration,
        max_sessions: usize,
        msf_endpoint_override: Option<String>,
        new_device_qr_base_override: Option<String>,
    ) -> Arc<Self> {
        Arc::new(Self {
            data_dir: data_dir.into(),
            ttl,
            max_sessions: max_sessions.max(1),
            msf_endpoint_override,
            new_device_qr_base_override,
            sessions: Mutex::new(HashMap::new()),
        })
    }

    pub async fn pending_session_count(&self) -> usize {
        self.sessions.lock().await.len()
    }

    /// Evicts expired sessions (older than `ttl`) and closes their MSF TCP sockets cleanly.
    pub async fn evict_expired(&self) -> usize {
        let expired_clients = {
            let mut map = self.sessions.lock().await;
            let ttl = self.ttl;
            let expired_keys: Vec<String> = map
                .iter()
                .filter(|(_, entry)| entry.created_at.elapsed() >= ttl)
                .map(|(k, _)| k.clone())
                .collect();
            let mut clients = Vec::with_capacity(expired_keys.len());
            for key in expired_keys {
                if let Some(removed) = map.remove(&key) {
                    clients.push(removed.client);
                }
            }
            clients
        };

        let count = expired_clients.len();
        for client in expired_clients {
            client.shutdown().await;
        }
        count
    }

    async fn insert_pending_session(&self, session_id: String, session: PendingLoginSession) {
        self.evict_expired().await;

        let evicted = {
            let mut map = self.sessions.lock().await;
            let mut to_close = Vec::new();
            while map.len() >= self.max_sessions {
                let oldest_key = map
                    .iter()
                    .min_by_key(|(_, v)| v.created_at)
                    .map(|(k, _)| k.clone());
                if let Some(key) = oldest_key {
                    if let Some(old) = map.remove(&key) {
                        to_close.push(old.client);
                    }
                } else {
                    break;
                }
            }
            map.insert(session_id, session);
            to_close
        };

        for client in evicted {
            client.shutdown().await;
        }
    }

    fn build_settings(
        &self,
        sub_protocol: Option<&str>,
        sign_server_url: Option<&str>,
        sign_server_token: Option<&str>,
        device_name: Option<&str>,
        use_ipv6: Option<bool>,
    ) -> QqAdapterSettings {
        let mut settings = QqAdapterSettings::default();
        if let Some(sp) = sub_protocol.map(str::trim).filter(|s| !s.is_empty()) {
            settings.sub_protocol = Protocols::parse_sub_protocol(sp).as_str().to_string();
        }
        if let Some(url) = sign_server_url.map(str::trim) {
            settings.sign_server_url = url.to_string();
        }
        if let Some(tok) = sign_server_token.map(str::trim) {
            settings.sign_server_token = tok.to_string();
        }
        if let Some(dev) = device_name.map(str::trim).filter(|s| !s.is_empty()) {
            settings.device_name = dev.to_string();
        }
        if let Some(v6) = use_ipv6 {
            settings.use_ipv6 = v6;
        }
        if self.msf_endpoint_override.is_some() {
            settings.msf_endpoint = self.msf_endpoint_override.clone();
        }
        settings
    }

    fn build_bot_config(&self, settings: &QqAdapterSettings) -> BotConfig {
        BotConfig {
            protocol: Protocols::parse_sub_protocol(&settings.sub_protocol),
            use_ipv6_network: settings.use_ipv6,
            sign_url: (!settings.sign_server_url.trim().is_empty())
                .then(|| settings.sign_server_url.trim().to_string()),
            sign_token: (!settings.sign_server_token.trim().is_empty())
                .then(|| settings.sign_server_token.trim().to_string()),
            msf_endpoint_override: settings
                .msf_endpoint
                .clone()
                .or_else(|| self.msf_endpoint_override.clone()),
            ..BotConfig::default()
        }
    }

    async fn finalize_ready_account(
        &self,
        (bot_id, uin): (i64, i64),
        requested_nickname: Option<&str>,
        auto_connect: bool,
        settings: QqAdapterSettings,
        client: Arc<NtqqClient>,
        event_tx: broadcast::Sender<xbot_domain::DomainEvent>,
    ) -> DomainResult<ReadyQqAccount> {
        if bot_id != uin {
            let ks = client.keystore.read().await;
            ks.save_to_dir(&self.data_dir, bot_id)
                .map_err(ntqq_to_domain_err)?;
        }

        let ks_nickname = client
            .keystore
            .read()
            .await
            .info
            .as_ref()
            .map(|i| i.name.trim().to_string())
            .filter(|s| !s.is_empty());

        let final_nickname = requested_nickname
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or(ks_nickname)
            .unwrap_or_else(|| format!("QQ-{uin}"));

        let settings_value =
            serde_json::to_value(&settings).unwrap_or_else(|_| serde_json::json!({}));
        let session = QqProtocolSession::from_authenticated(
            bot_id,
            final_nickname.clone(),
            settings,
            self.data_dir.clone(),
            client,
            event_tx,
        );

        Ok(ReadyQqAccount {
            bot_id,
            uin,
            nickname: final_nickname,
            auto_connect,
            settings: settings_value,
            session,
        })
    }

    pub async fn start_qr_login(&self, req: QrStartRequest) -> DomainResult<QrStartResponse> {
        self.evict_expired().await;

        let settings = self.build_settings(
            req.sub_protocol.as_deref(),
            req.sign_server_url.as_deref(),
            req.sign_server_token.as_deref(),
            req.device_name.as_deref(),
            req.use_ipv6,
        );
        let config = self.build_bot_config(&settings);

        let mut keystore = if let Some(bid) = req.bot_id.filter(|&id| id > 0) {
            BotKeystore::load_from_dir(&self.data_dir, bid)
                .ok()
                .flatten()
                .unwrap_or_else(|| BotKeystore::with_device_name(Some(&settings.device_name)))
        } else {
            BotKeystore::with_device_name(Some(&settings.device_name))
        };
        keystore.device_name = settings.device_name.clone();
        keystore.clear_session();
        keystore.uin = 0;

        let (event_tx, _) = broadcast::channel(256);
        let client = NtqqClient::new(config, keystore, event_tx.clone());

        let qr = match client.fetch_qrcode().await {
            Ok(q) => q,
            Err(e) => {
                client.shutdown().await;
                return Err(ntqq_to_domain_err(e));
            }
        };

        let session_id = generate_session_id();
        self.insert_pending_session(
            session_id.clone(),
            PendingLoginSession {
                created_at: Instant::now(),
                settings,
                requested_nickname: req.nickname,
                auto_connect: req.auto_connect.unwrap_or(true),
                client,
                event_tx,
                kind: PendingKind::Qr {
                    requested_bot_id: req.bot_id.filter(|&id| id > 0),
                    last_scanned_uin: None,
                },
            },
        )
        .await;

        Ok(QrStartResponse {
            session_id,
            qr_svg: qr.qr_svg,
            qr_url: qr.qr_url,
            expires_in: QR_EXPIRES_IN_SECS,
        })
    }

    pub async fn poll_qr_login(&self, session_id: impl AsRef<str>) -> DomainResult<QrPollResult> {
        let sid = session_id.as_ref().trim().to_string();
        if sid.is_empty() {
            return Err(invalid_input("sessionId", "sessionId 不能为空"));
        }

        let taken = {
            let mut map = self.sessions.lock().await;
            map.remove(&sid)
        };

        let Some(mut pending) = taken else {
            return Err(DomainError::NotFound(format!(
                "二维码登录会话 `{sid}` 不存在或已过期"
            )));
        };

        if pending.created_at.elapsed() >= self.ttl {
            pending.client.shutdown().await;
            return Ok(QrPollResult {
                session_id: sid,
                state: "expired".to_string(),
                uin: None,
                nickname: None,
                message: Some("二维码登录会话已超时过期，请刷新二维码".to_string()),
                ready_account: None,
            });
        }

        let PendingKind::Qr {
            requested_bot_id,
            mut last_scanned_uin,
        } = pending.kind
        else {
            self.sessions.lock().await.insert(sid.clone(), pending);
            return Err(invalid_input(
                "sessionId",
                format!("登录会话 `{sid}` 不是二维码登录会话"),
            ));
        };

        let query = match pending
            .client
            .poll_qrcode_and_finalize(&self.data_dir)
            .await
        {
            Ok(q) => q,
            Err(e) => {
                pending.client.shutdown().await;
                return Err(ntqq_to_domain_err(e));
            }
        };

        if let Some(scanned) = query.uin.filter(|&u| u > 0) {
            last_scanned_uin = Some(scanned);
        }

        match query.state {
            QrCodeState::WaitingForScan => {
                pending.kind = PendingKind::Qr {
                    requested_bot_id,
                    last_scanned_uin,
                };
                self.sessions.lock().await.insert(sid.clone(), pending);
                Ok(QrPollResult {
                    session_id: sid,
                    state: "waitingForScan".to_string(),
                    uin: last_scanned_uin,
                    nickname: None,
                    message: None,
                    ready_account: None,
                })
            }
            QrCodeState::WaitingForConfirm => {
                pending.kind = PendingKind::Qr {
                    requested_bot_id,
                    last_scanned_uin,
                };
                self.sessions.lock().await.insert(sid.clone(), pending);
                Ok(QrPollResult {
                    session_id: sid,
                    state: "waitingForConfirm".to_string(),
                    uin: last_scanned_uin,
                    nickname: None,
                    message: Some("已扫码，请在手机 QQ 上点击确认登录".to_string()),
                    ready_account: None,
                })
            }
            QrCodeState::Confirmed => {
                let uin = pending.client.uin().await;
                let bot_id = requested_bot_id.unwrap_or(uin);
                let ready = match self
                    .finalize_ready_account(
                        (bot_id, uin),
                        pending.requested_nickname.as_deref(),
                        pending.auto_connect,
                        pending.settings,
                        Arc::clone(&pending.client),
                        pending.event_tx,
                    )
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        pending.client.shutdown().await;
                        return Err(e);
                    }
                };
                let nickname = ready.nickname.clone();
                Ok(QrPollResult {
                    session_id: sid,
                    state: "confirmed".to_string(),
                    uin: Some(uin),
                    nickname: Some(nickname),
                    message: Some("扫码登录成功".to_string()),
                    ready_account: Some(ready),
                })
            }
            QrCodeState::Expired | QrCodeState::Invalid => {
                pending.client.shutdown().await;
                Ok(QrPollResult {
                    session_id: sid,
                    state: "expired".to_string(),
                    uin: last_scanned_uin,
                    nickname: None,
                    message: Some("二维码已过期，请重新获取".to_string()),
                    ready_account: None,
                })
            }
            QrCodeState::Canceled => {
                pending.client.shutdown().await;
                Ok(QrPollResult {
                    session_id: sid,
                    state: "canceled".to_string(),
                    uin: last_scanned_uin,
                    nickname: None,
                    message: Some("手机端已取消本次扫码登录".to_string()),
                    ready_account: None,
                })
            }
            QrCodeState::Unknown(code) => {
                pending.client.shutdown().await;
                Ok(QrPollResult {
                    session_id: sid,
                    state: "error".to_string(),
                    uin: last_scanned_uin,
                    nickname: None,
                    message: Some(format!("二维码状态异常 (code={code})")),
                    ready_account: None,
                })
            }
        }
    }

    pub async fn start_password_login(
        &self,
        mut req: PasswordStartRequest,
    ) -> DomainResult<PasswordStepResult> {
        let uin = req.uin;
        let pw_empty = req.password.is_empty();
        let password_md5 = md5_bytes(req.password.as_bytes());
        zeroize_string(&mut req.password);

        if uin <= 0 {
            return Err(invalid_input("uin", "QQ 号 (uin) 必须为正整数"));
        }
        if pw_empty {
            return Err(invalid_input("password", "登录密码不能为空"));
        }

        self.evict_expired().await;

        let settings = self.build_settings(
            req.sub_protocol.as_deref(),
            req.sign_server_url.as_deref(),
            req.sign_server_token.as_deref(),
            req.device_name.as_deref(),
            req.use_ipv6,
        );
        let config = self.build_bot_config(&settings);

        let mut keystore = BotKeystore::load_from_dir(&self.data_dir, uin)
            .ok()
            .flatten()
            .unwrap_or_else(|| BotKeystore::with_device_name(Some(&settings.device_name)));
        keystore.uin = uin;
        keystore.device_name = settings.device_name.clone();

        let (event_tx, _) = broadcast::channel(256);
        let client = NtqqClient::new(config, keystore, event_tx.clone());
        let secret_hash = PasswordSecretHash(password_md5);

        let outcome = match client
            .password_login_step(&secret_hash.0, None, &self.data_dir)
            .await
        {
            Ok(out) => out,
            Err(e) => {
                client.shutdown().await;
                return Err(ntqq_to_domain_err(e));
            }
        };

        self.transition_password_outcome(
            None,
            uin,
            secret_hash,
            req.nickname,
            req.auto_connect.unwrap_or(true),
            settings,
            client,
            event_tx,
            outcome,
        )
        .await
    }

    pub async fn submit_captcha(
        &self,
        session_id: impl AsRef<str>,
        ticket: impl AsRef<str>,
        rand_str: impl AsRef<str>,
    ) -> DomainResult<PasswordStepResult> {
        let sid = session_id.as_ref().trim().to_string();
        let ticket_str = ticket.as_ref().trim().to_string();
        let rand_str_val = rand_str.as_ref().trim().to_string();

        if sid.is_empty() {
            return Err(invalid_input("sessionId", "sessionId 不能为空"));
        }
        if ticket_str.is_empty() {
            return Err(invalid_input("ticket", "滑块验证 ticket 不能为空"));
        }

        let taken = {
            let mut map = self.sessions.lock().await;
            map.remove(&sid)
        };

        let Some(pending) = taken else {
            return Err(DomainError::NotFound(format!(
                "密码验证会话 `{sid}` 不存在或已过期"
            )));
        };

        if pending.created_at.elapsed() >= self.ttl {
            pending.client.shutdown().await;
            return Ok(PasswordStepResult {
                session_id: Some(sid),
                state: "expired".to_string(),
                uin: None,
                nickname: None,
                captcha_url: None,
                verify_url: None,
                qr_svg: None,
                message: Some("验证码会话已超时过期，请重新发起密码登录".to_string()),
                ready_account: None,
            });
        }

        let PendingKind::PasswordCaptcha {
            uin,
            password_md5,
            captcha_sid,
        } = pending.kind
        else {
            self.sessions.lock().await.insert(sid.clone(), pending);
            return Err(invalid_input(
                "sessionId",
                format!("登录会话 `{sid}` 当前不处于等待验证码状态"),
            ));
        };

        let captcha = CaptchaTicket {
            ticket: ticket_str,
            rand_str: rand_str_val,
            sid: captcha_sid,
        };

        let outcome = match pending
            .client
            .password_login_step(&password_md5.0, Some(&captcha), &self.data_dir)
            .await
        {
            Ok(out) => out,
            Err(e) => {
                pending.client.shutdown().await;
                return Err(ntqq_to_domain_err(e));
            }
        };

        self.transition_password_outcome(
            Some(sid),
            uin,
            password_md5,
            pending.requested_nickname,
            pending.auto_connect,
            pending.settings,
            pending.client,
            pending.event_tx,
            outcome,
        )
        .await
    }

    pub async fn poll_new_device(
        &self,
        session_id: impl AsRef<str>,
    ) -> DomainResult<PasswordStepResult> {
        let sid = session_id.as_ref().trim().to_string();
        if sid.is_empty() {
            return Err(invalid_input("sessionId", "sessionId 不能为空"));
        }

        let taken = {
            let mut map = self.sessions.lock().await;
            map.remove(&sid)
        };

        let Some(pending) = taken else {
            return Err(DomainError::NotFound(format!(
                "新设备验证会话 `{sid}` 不存在或已过期"
            )));
        };

        if pending.created_at.elapsed() >= self.ttl {
            pending.client.shutdown().await;
            return Ok(PasswordStepResult {
                session_id: Some(sid),
                state: "expired".to_string(),
                uin: None,
                nickname: None,
                captcha_url: None,
                verify_url: None,
                qr_svg: None,
                message: Some("新设备扫码验证会话已超时，请重新登录".to_string()),
                ready_account: None,
            });
        }

        let PendingKind::PasswordNewDevice {
            uin,
            interface_url,
            verify_url,
            qr_svg,
            poll_token,
        } = &pending.kind
        else {
            self.sessions.lock().await.insert(sid.clone(), pending);
            return Err(invalid_input(
                "sessionId",
                format!("登录会话 `{sid}` 当前不处于新设备扫码状态"),
            ));
        };
        let uin = *uin;
        let interface_url = interface_url.clone();
        let verify_url = verify_url.clone();
        let qr_svg = qr_svg.clone();
        let poll_token = poll_token.clone();

        let poll_state = match poll_new_device_qr_http(
            pending.client.http_client(),
            &interface_url,
            &poll_token,
        )
        .await
        {
            Ok(st) => st,
            Err(e) => {
                pending.client.shutdown().await;
                return Err(ntqq_to_domain_err(e));
            }
        };

        match poll_state {
            NewDevicePollHttpState::Waiting => {
                self.sessions.lock().await.insert(sid.clone(), pending);
                Ok(PasswordStepResult {
                    session_id: Some(sid),
                    state: "waitingForConfirm".to_string(),
                    uin: Some(uin),
                    nickname: None,
                    captcha_url: None,
                    verify_url: Some(verify_url),
                    qr_svg: Some(qr_svg),
                    message: Some("等待手机 QQ 扫描新设备安全二维码确认".to_string()),
                    ready_account: None,
                })
            }
            NewDevicePollHttpState::Failed(msg) => {
                pending.client.shutdown().await;
                Ok(PasswordStepResult {
                    session_id: Some(sid),
                    state: "failed".to_string(),
                    uin: Some(uin),
                    nickname: None,
                    captcha_url: None,
                    verify_url: None,
                    qr_svg: None,
                    message: Some(msg),
                    ready_account: None,
                })
            }
            NewDevicePollHttpState::Confirmed(succ_sig) => {
                let outcome = match pending
                    .client
                    .new_device_login_step(&succ_sig, &self.data_dir)
                    .await
                {
                    Ok(out) => out,
                    Err(e) => {
                        pending.client.shutdown().await;
                        return Err(ntqq_to_domain_err(e));
                    }
                };

                match outcome {
                    NtLoginOutcome::Success => {
                        let ready = match self
                            .finalize_ready_account(
                                (uin, uin),
                                pending.requested_nickname.as_deref(),
                                pending.auto_connect,
                                pending.settings,
                                Arc::clone(&pending.client),
                                pending.event_tx,
                            )
                            .await
                        {
                            Ok(r) => r,
                            Err(e) => {
                                pending.client.shutdown().await;
                                return Err(e);
                            }
                        };
                        let nickname = ready.nickname.clone();
                        Ok(PasswordStepResult {
                            session_id: Some(sid),
                            state: "online".to_string(),
                            uin: Some(uin),
                            nickname: Some(nickname),
                            captcha_url: None,
                            verify_url: None,
                            qr_svg: None,
                            message: Some("新设备验证通过，登录成功".to_string()),
                            ready_account: Some(ready),
                        })
                    }
                    NtLoginOutcome::Failed {
                        code,
                        title,
                        message,
                    } => {
                        pending.client.shutdown().await;
                        Ok(PasswordStepResult {
                            session_id: Some(sid),
                            state: "failed".to_string(),
                            uin: Some(uin),
                            nickname: None,
                            captcha_url: None,
                            verify_url: None,
                            qr_svg: None,
                            message: Some(format!("新设备登录失败 ({code}) {title}: {message}")),
                            ready_account: None,
                        })
                    }
                    _ => {
                        pending.client.shutdown().await;
                        Ok(PasswordStepResult {
                            session_id: Some(sid),
                            state: "failed".to_string(),
                            uin: Some(uin),
                            nickname: None,
                            captcha_url: None,
                            verify_url: None,
                            qr_svg: None,
                            message: Some("新设备验证后未返回有效票据".to_string()),
                            ready_account: None,
                        })
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn transition_password_outcome(
        &self,
        existing_sid: Option<String>,
        uin: i64,
        password_md5: PasswordSecretHash,
        requested_nickname: Option<String>,
        auto_connect: bool,
        settings: QqAdapterSettings,
        client: Arc<NtqqClient>,
        event_tx: broadcast::Sender<xbot_domain::DomainEvent>,
        outcome: NtLoginOutcome,
    ) -> DomainResult<PasswordStepResult> {
        match outcome {
            NtLoginOutcome::Success => {
                drop(password_md5);
                let ready = match self
                    .finalize_ready_account(
                        (uin, uin),
                        requested_nickname.as_deref(),
                        auto_connect,
                        settings,
                        Arc::clone(&client),
                        event_tx,
                    )
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        client.shutdown().await;
                        return Err(e);
                    }
                };
                let nickname = ready.nickname.clone();
                Ok(PasswordStepResult {
                    session_id: existing_sid,
                    state: "online".to_string(),
                    uin: Some(uin),
                    nickname: Some(nickname),
                    captcha_url: None,
                    verify_url: None,
                    qr_svg: None,
                    message: Some("密码登录成功".to_string()),
                    ready_account: Some(ready),
                })
            }
            NtLoginOutcome::NeedCaptcha { captcha_url, sid } => {
                let session_id = existing_sid.unwrap_or_else(generate_session_id);
                self.insert_pending_session(
                    session_id.clone(),
                    PendingLoginSession {
                        created_at: Instant::now(),
                        settings,
                        requested_nickname,
                        auto_connect,
                        client,
                        event_tx,
                        kind: PendingKind::PasswordCaptcha {
                            uin,
                            password_md5,
                            captcha_sid: sid,
                        },
                    },
                )
                .await;

                Ok(PasswordStepResult {
                    session_id: Some(session_id),
                    state: "needCaptcha".to_string(),
                    uin: Some(uin),
                    nickname: None,
                    captcha_url: Some(captcha_url),
                    verify_url: None,
                    qr_svg: None,
                    message: Some("需要完成安全滑块验证，请打开链接验证后粘贴票据".to_string()),
                    ready_account: None,
                })
            }
            NtLoginOutcome::NeedNewDevice {
                jump_url: _,
                dev_auth_token,
                uin_token,
            } => {
                drop(password_md5);
                let app_os = client.app_info_snapshot().await.os;
                let (interface_url, verify_url, poll_token) = match fetch_new_device_qr(
                    client.http_client(),
                    self.new_device_qr_base_override.as_deref(),
                    uin,
                    &dev_auth_token,
                    &uin_token,
                    &app_os,
                    &settings.device_name,
                )
                .await
                {
                    Ok(res) => res,
                    Err(e) => {
                        client.shutdown().await;
                        return Err(ntqq_to_domain_err(e));
                    }
                };

                let qr_svg = render_qr_svg(&verify_url);
                let session_id = existing_sid.unwrap_or_else(generate_session_id);
                self.insert_pending_session(
                    session_id.clone(),
                    PendingLoginSession {
                        created_at: Instant::now(),
                        settings,
                        requested_nickname,
                        auto_connect,
                        client,
                        event_tx,
                        kind: PendingKind::PasswordNewDevice {
                            uin,
                            interface_url,
                            verify_url: verify_url.clone(),
                            qr_svg: qr_svg.clone(),
                            poll_token,
                        },
                    },
                )
                .await;

                Ok(PasswordStepResult {
                    session_id: Some(session_id),
                    state: "needNewDeviceQr".to_string(),
                    uin: Some(uin),
                    nickname: None,
                    captcha_url: None,
                    verify_url: Some(verify_url),
                    qr_svg: Some(qr_svg),
                    message: Some("触发新设备保护，请使用手机 QQ 扫描二维码完成验证".to_string()),
                    ready_account: None,
                })
            }
            NtLoginOutcome::UnusualDevice { .. } => {
                drop(password_md5);
                client.shutdown().await;
                Ok(PasswordStepResult {
                    session_id: existing_sid,
                    state: "failed".to_string(),
                    uin: Some(uin),
                    nickname: None,
                    captcha_url: None,
                    verify_url: None,
                    qr_svg: None,
                    message: Some(
                        "触发非常用设备安全限制，请改用「手机扫码登录」完成授权".to_string(),
                    ),
                    ready_account: None,
                })
            }
            NtLoginOutcome::Failed {
                code,
                title,
                message,
            } => {
                drop(password_md5);
                client.shutdown().await;
                let detail = if title.is_empty() {
                    format!("{message} (错误码: {code})")
                } else {
                    format!("{title}: {message} (错误码: {code})")
                };
                Ok(PasswordStepResult {
                    session_id: existing_sid,
                    state: "failed".to_string(),
                    uin: Some(uin),
                    nickname: None,
                    captcha_url: None,
                    verify_url: None,
                    qr_svg: None,
                    message: Some(detail),
                    ready_account: None,
                })
            }
        }
    }
}
