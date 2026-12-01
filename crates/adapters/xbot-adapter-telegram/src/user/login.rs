use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use grammers_client::client::{LoginToken, PasswordToken, SignInError};
use grammers_mtsender::InvocationError;
use grammers_session::Session;
use grammers_tl_types as tl;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use xbot_domain::{DomainError, DomainResult, ProtocolSession};

use crate::config::{
    SharedGlobalTelegramConfig, TelegramUserSettings, resolve_proxy_url, resolve_telegram_api,
};
use crate::mapping::render_qr_svg;
use crate::user::TelegramUserSession;
use crate::user::client::{TelegramUserClient, format_user_name, validate_mtproto_proxy};
use crate::user::session_store::JsonFileSession;

const DEFAULT_LOGIN_SESSION_TTL: Duration = Duration::from_secs(10 * 60);
const DEFAULT_MAX_PENDING_SESSIONS: usize = 32;

fn new_session_id() -> String {
    let a: u64 = rand::random();
    let b: u64 = rand::random();
    format!("tg_{a:016x}{b:016x}")
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TgQrStartRequest {
    pub bot_id: Option<i64>,
    pub nickname: Option<String>,
    pub auto_connect: Option<bool>,
    pub api_id: Option<i32>,
    pub api_hash: Option<String>,
    pub proxy_url: Option<String>,
    pub device_model: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TgPhoneStartRequest {
    pub phone: String,
    pub bot_id: Option<i64>,
    pub nickname: Option<String>,
    pub auto_connect: Option<bool>,
    pub api_id: Option<i32>,
    pub api_hash: Option<String>,
    pub proxy_url: Option<String>,
    pub device_model: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TgQrStartResult {
    pub session_id: String,
    pub qr_url: String,
    pub qr_svg: String,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TgLoginStepResult {
    pub session_id: String,
    /// One of: `waitingForScan`, `waitingForCode`, `waitingForPassword`, `confirmed`, `expired`, `failed`
    pub state: String,
    pub user_id: Option<i64>,
    pub nickname: Option<String>,
    pub message: Option<String>,
    pub password_hint: Option<String>,
    pub qr_url: Option<String>,
    pub qr_svg: Option<String>,
    #[serde(skip)]
    pub ready_account: Option<ReadyTelegramUserAccount>,
}

#[derive(Clone)]
pub struct ReadyTelegramUserAccount {
    pub bot_id: i64,
    pub nickname: String,
    pub auto_connect: bool,
    pub settings: Value,
    pub session: Arc<TelegramUserSession>,
}

impl std::fmt::Debug for ReadyTelegramUserAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadyTelegramUserAccount")
            .field("bot_id", &self.bot_id)
            .field("nickname", &self.nickname)
            .field("auto_connect", &self.auto_connect)
            .finish()
    }
}

impl ReadyTelegramUserAccount {
    pub fn as_protocol_session(&self) -> Arc<dyn ProtocolSession> {
        Arc::clone(&self.session) as Arc<dyn ProtocolSession>
    }
}

enum PendingKind {
    Qr {
        api_id: i32,
        api_hash: String,
        last_token: Vec<u8>,
    },
    PhoneCode {
        token: LoginToken,
    },
    Password2Fa {
        password_token: PasswordToken,
    },
}

struct PendingSession {
    created_at: Instant,
    client: Arc<TelegramUserClient>,
    requested_bot_id: Option<i64>,
    requested_nickname: Option<String>,
    auto_connect: bool,
    settings: TelegramUserSettings,
    kind: PendingKind,
}

type PendingSlot = Arc<Mutex<Option<PendingSession>>>;

pub struct TelegramUserLoginManager {
    data_dir: PathBuf,
    global_cfg: SharedGlobalTelegramConfig,
    ttl: Duration,
    max_sessions: usize,
    sessions: Mutex<HashMap<String, PendingSlot>>,
}

impl TelegramUserLoginManager {
    pub fn new(data_dir: PathBuf, global_cfg: SharedGlobalTelegramConfig) -> Arc<Self> {
        Arc::new(Self {
            data_dir,
            global_cfg,
            ttl: DEFAULT_LOGIN_SESSION_TTL,
            max_sessions: DEFAULT_MAX_PENDING_SESSIONS,
            sessions: Mutex::new(HashMap::new()),
        })
    }

    fn resolve_credentials(
        &self,
        req_api_id: Option<i32>,
        req_api_hash: Option<&str>,
        req_proxy: Option<&str>,
        req_device_model: Option<&str>,
    ) -> DomainResult<(i32, String, Option<String>, TelegramUserSettings)> {
        let g = self
            .global_cfg
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let api = resolve_telegram_api(req_api_id, req_api_hash, Some(&g));
        if api.api_id <= 0 || api.api_hash.is_empty() {
            return Err(DomainError::InvalidInput {
                field: "apiId".into(),
                reason: "请先在「系统设置 → Telegram 全局配置」中填写 api_id 和 api_hash（或在本次登录弹窗中手动覆盖）".into(),
            });
        }
        let proxy_resolved = resolve_proxy_url(req_proxy, Some(&g)).value;
        let proxy = validate_mtproto_proxy(
            (!proxy_resolved.is_empty()).then_some(proxy_resolved.as_str()),
        )?;

        // Persist only explicit per-instance overrides; leave empty to inherit live global settings
        let persisted_settings = TelegramUserSettings {
            api_id: req_api_id.filter(|&n| n > 0).unwrap_or(0),
            api_hash: req_api_hash
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "[REDACTED]")
                .unwrap_or_default()
                .to_string(),
            proxy_url: req_proxy
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_default()
                .to_string(),
            device_model: req_device_model
                .map(str::trim)
                .unwrap_or_default()
                .to_string(),
        };

        Ok((api.api_id, api.api_hash, proxy, persisted_settings))
    }

    async fn prune_and_insert(&self, sid: String, pending: PendingSession) {
        let mut stale = Vec::new();
        {
            let mut map = self.sessions.lock().await;
            let keys: Vec<String> = map.keys().cloned().collect();
            for k in keys {
                if let Some(slot) = map.get(&k).cloned()
                    && let Ok(mut guard) = slot.try_lock()
                    && guard
                        .as_ref()
                        .is_some_and(|p| p.created_at.elapsed() >= self.ttl)
                {
                    if let Some(p) = guard.take() {
                        stale.push(p.client);
                    }
                    map.remove(&k);
                }
            }
            if map.len() >= self.max_sessions
                && let Some(oldest_key) = map.keys().next().cloned()
                && let Some(slot) = map.remove(&oldest_key)
                && let Ok(mut guard) = slot.try_lock()
                && let Some(p) = guard.take()
            {
                stale.push(p.client);
            }
            map.insert(sid, Arc::new(Mutex::new(Some(pending))));
        }
        for c in stale {
            c.shutdown().await;
        }
    }

    async fn get_slot(&self, session_id: &str) -> DomainResult<PendingSlot> {
        let map = self.sessions.lock().await;
        map.get(session_id).cloned().ok_or_else(|| {
            DomainError::NotFound(format!("Telegram 登录会话 `{session_id}` 不存在或已过期"))
        })
    }

    async fn remove_slot(&self, session_id: &str) {
        self.sessions.lock().await.remove(session_id);
    }

    /// Starts a Telegram QR code login session (`auth.exportLoginToken`).
    pub async fn start_qr_login(&self, req: TgQrStartRequest) -> DomainResult<TgQrStartResult> {
        let (api_id, api_hash, proxy, settings) = self.resolve_credentials(
            req.api_id,
            req.api_hash.as_deref(),
            req.proxy_url.as_deref(),
            req.device_model.as_deref(),
        )?;

        let session_store = Arc::new(JsonFileSession::in_memory());
        let (ev_tx, _) = broadcast::channel(512);
        let client = TelegramUserClient::connect(
            req.bot_id.unwrap_or(0),
            req.nickname.clone().unwrap_or_default(),
            api_id,
            proxy,
            (!settings.device_model.is_empty()).then(|| settings.device_model.clone()),
            self.data_dir.clone(),
            session_store,
            ev_tx,
        );

        let raw = client.raw_client().await?;
        let token_res = raw
            .invoke(&tl::functions::auth::ExportLoginToken {
                api_id,
                api_hash: api_hash.clone(),
                except_ids: Vec::new(),
            })
            .await
            .map_err(|e| {
                let c = Arc::clone(&client);
                tokio::spawn(async move { c.shutdown().await });
                DomainError::Protocol(format!("拉取 Telegram 登录二维码失败: {e}"))
            })?;

        let (token_bytes, expires) = match token_res {
            tl::enums::auth::LoginToken::Token(t) => (t.token, t.expires),
            other => {
                client.shutdown().await;
                return Err(DomainError::Protocol(format!(
                    "意外的二维码初始化响应: {other:?}"
                )));
            }
        };

        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&token_bytes);
        let qr_url = format!("tg://login?token={b64}");
        let qr_svg = render_qr_svg(&qr_url);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let expires_in = (expires as i64 - now).clamp(15, 60) as u64;

        let sid = new_session_id();
        self.prune_and_insert(
            sid.clone(),
            PendingSession {
                created_at: Instant::now(),
                client,
                requested_bot_id: req.bot_id.filter(|&n| n > 0),
                requested_nickname: req
                    .nickname
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                auto_connect: req.auto_connect.unwrap_or(true),
                settings,
                kind: PendingKind::Qr {
                    api_id,
                    api_hash,
                    last_token: token_bytes,
                },
            },
        )
        .await;

        Ok(TgQrStartResult {
            session_id: sid,
            qr_url,
            qr_svg,
            expires_in,
        })
    }

    /// Polls QR code scan status, handling DC migration (`LoginTokenMigrateTo`) and 2FA (`SESSION_PASSWORD_NEEDED`).
    pub async fn poll_qr_login(&self, session_id: &str) -> DomainResult<TgLoginStepResult> {
        let slot = self.get_slot(session_id).await?;
        let mut guard = slot.lock().await;
        let Some(pending) = guard.as_mut() else {
            return Err(DomainError::NotFound("登录会话已结束".into()));
        };

        if pending.created_at.elapsed() >= self.ttl {
            let p = guard.take().expect("checked Some");
            drop(guard);
            self.remove_slot(session_id).await;
            p.client.shutdown().await;
            return Ok(TgLoginStepResult {
                session_id: session_id.to_string(),
                state: "expired".to_string(),
                user_id: None,
                nickname: None,
                message: Some("二维码会话已超时，请刷新二维码".to_string()),
                password_hint: None,
                qr_url: None,
                qr_svg: None,
                ready_account: None,
            });
        }

        let (api_id, api_hash, last_token) = match &pending.kind {
            PendingKind::Qr {
                api_id,
                api_hash,
                last_token,
            } => (*api_id, api_hash.clone(), last_token.clone()),
            PendingKind::Password2Fa { password_token } => {
                return Ok(TgLoginStepResult {
                    session_id: session_id.to_string(),
                    state: "waitingForPassword".to_string(),
                    user_id: None,
                    nickname: None,
                    message: Some("已扫码确认，请输入 Telegram 两步验证 (2FA) 密码".to_string()),
                    password_hint: password_token.hint().map(ToString::to_string),
                    qr_url: None,
                    qr_svg: None,
                    ready_account: None,
                });
            }
            _ => {
                return Err(DomainError::InvalidInput {
                    field: "sessionId".into(),
                    reason: "该会话不是二维码登录会话".into(),
                });
            }
        };

        let raw = pending.client.raw_client().await?;
        let res = raw
            .invoke(&tl::functions::auth::ExportLoginToken {
                api_id,
                api_hash: api_hash.clone(),
                except_ids: Vec::new(),
            })
            .await;

        match res {
            Ok(tl::enums::auth::LoginToken::Token(t)) => {
                let (qr_url, qr_svg) = if t.token != last_token {
                    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&t.token);
                    let url = format!("tg://login?token={b64}");
                    let svg = render_qr_svg(&url);
                    pending.kind = PendingKind::Qr {
                        api_id,
                        api_hash,
                        last_token: t.token,
                    };
                    (Some(url), Some(svg))
                } else {
                    (None, None)
                };
                Ok(TgLoginStepResult {
                    session_id: session_id.to_string(),
                    state: "waitingForScan".to_string(),
                    user_id: None,
                    nickname: None,
                    message: None,
                    password_hint: None,
                    qr_url,
                    qr_svg,
                    ready_account: None,
                })
            }
            Ok(tl::enums::auth::LoginToken::MigrateTo(mig)) => {
                // Switch home DC and import login token on target DC
                let _ = pending
                    .client
                    .session_store()
                    .set_home_dc_id(mig.dc_id)
                    .await;
                let imp = raw
                    .invoke_in_dc(
                        mig.dc_id,
                        &tl::functions::auth::ImportLoginToken { token: mig.token },
                    )
                    .await;
                match imp {
                    Ok(tl::enums::auth::LoginToken::Success(succ)) => {
                        let p = guard.take().expect("checked Some");
                        drop(guard);
                        self.remove_slot(session_id).await;
                        self.finalize_authorization(session_id, p, succ.authorization)
                            .await
                    }
                    Err(InvocationError::Rpc(rpc)) if rpc.name == "SESSION_PASSWORD_NEEDED" => {
                        self.transition_to_2fa(session_id, pending).await
                    }
                    Ok(_) => Ok(TgLoginStepResult {
                        session_id: session_id.to_string(),
                        state: "waitingForScan".to_string(),
                        user_id: None,
                        nickname: None,
                        message: Some("已完成数据中心迁移，等待最终确认".to_string()),
                        password_hint: None,
                        qr_url: None,
                        qr_svg: None,
                        ready_account: None,
                    }),
                    Err(e) => Err(DomainError::Protocol(format!(
                        "Telegram DC 迁移导入登录令牌失败: {e}"
                    ))),
                }
            }
            Ok(tl::enums::auth::LoginToken::Success(succ)) => {
                let p = guard.take().expect("checked Some");
                drop(guard);
                self.remove_slot(session_id).await;
                self.finalize_authorization(session_id, p, succ.authorization)
                    .await
            }
            Err(InvocationError::Rpc(rpc)) if rpc.name == "SESSION_PASSWORD_NEEDED" => {
                self.transition_to_2fa(session_id, pending).await
            }
            Err(e) => Err(DomainError::Protocol(format!(
                "轮询 Telegram 二维码状态失败: {e}"
            ))),
        }
    }

    /// Starts a phone-number + login-code authentication flow (`auth.sendCode`).
    pub async fn start_phone_login(
        &self,
        req: TgPhoneStartRequest,
    ) -> DomainResult<TgLoginStepResult> {
        let phone = req.phone.trim().to_string();
        if phone.len() < 6 {
            return Err(DomainError::InvalidInput {
                field: "phone".into(),
                reason: "请输入包含国际区号的完整手机号（例如 +8613800138000）".into(),
            });
        }
        let (api_id, api_hash, proxy, settings) = self.resolve_credentials(
            req.api_id,
            req.api_hash.as_deref(),
            req.proxy_url.as_deref(),
            req.device_model.as_deref(),
        )?;

        let session_store = Arc::new(JsonFileSession::in_memory());
        let (ev_tx, _) = broadcast::channel(512);
        let client = TelegramUserClient::connect(
            req.bot_id.unwrap_or(0),
            req.nickname.clone().unwrap_or_default(),
            api_id,
            proxy,
            (!settings.device_model.is_empty()).then(|| settings.device_model.clone()),
            self.data_dir.clone(),
            session_store,
            ev_tx,
        );

        let raw = client.raw_client().await?;
        let token = raw
            .request_login_code(&phone, &api_hash)
            .await
            .map_err(|e| {
                let c = Arc::clone(&client);
                tokio::spawn(async move { c.shutdown().await });
                DomainError::Protocol(format!("发送 Telegram 登录验证码失败: {e}"))
            })?;

        let sid = new_session_id();
        self.prune_and_insert(
            sid.clone(),
            PendingSession {
                created_at: Instant::now(),
                client,
                requested_bot_id: req.bot_id.filter(|&n| n > 0),
                requested_nickname: req
                    .nickname
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                auto_connect: req.auto_connect.unwrap_or(true),
                settings,
                kind: PendingKind::PhoneCode { token },
            },
        )
        .await;

        Ok(TgLoginStepResult {
            session_id: sid,
            state: "waitingForCode".to_string(),
            user_id: None,
            nickname: None,
            message: Some(
                "验证码已发送至你的 Telegram 客户端或短信，请输入收到的验证码".to_string(),
            ),
            password_hint: None,
            qr_url: None,
            qr_svg: None,
            ready_account: None,
        })
    }

    /// Submits the login code received via Telegram app / SMS.
    pub async fn submit_phone_code(
        &self,
        session_id: &str,
        code: &str,
    ) -> DomainResult<TgLoginStepResult> {
        let code = code.trim();
        if code.is_empty() {
            return Err(DomainError::InvalidInput {
                field: "code".into(),
                reason: "请输入验证码".into(),
            });
        }

        let slot = self.get_slot(session_id).await?;
        let mut guard = slot.lock().await;
        let Some(pending) = guard.as_mut() else {
            return Err(DomainError::NotFound("登录会话已结束".into()));
        };

        let raw = pending.client.raw_client().await?;
        let sign_res = match &pending.kind {
            PendingKind::PhoneCode { token } => raw.sign_in(token, code).await,
            _ => {
                return Err(DomainError::InvalidInput {
                    field: "sessionId".into(),
                    reason: "当前会话不在验证码输入阶段".into(),
                });
            }
        };

        match sign_res {
            Ok(user) => {
                let p = guard.take().expect("checked Some");
                drop(guard);
                self.remove_slot(session_id).await;
                self.finalize_logged_in_user(session_id, p, user).await
            }
            Err(SignInError::PasswordRequired(pw_token)) => {
                let hint = pw_token.hint().map(ToString::to_string);
                pending.kind = PendingKind::Password2Fa {
                    password_token: pw_token,
                };
                Ok(TgLoginStepResult {
                    session_id: session_id.to_string(),
                    state: "waitingForPassword".to_string(),
                    user_id: None,
                    nickname: None,
                    message: Some("该账号已开启两步验证 (2FA)，请输入云密码".to_string()),
                    password_hint: hint,
                    qr_url: None,
                    qr_svg: None,
                    ready_account: None,
                })
            }
            Err(SignInError::InvalidCode) => Err(DomainError::InvalidInput {
                field: "code".into(),
                reason: "验证码不正确或已过期，请核对后重试".into(),
            }),
            Err(SignInError::SignUpRequired) => Err(DomainError::Protocol(
                "该手机号尚未注册 Telegram，请先在官方客户端完成注册".into(),
            )),
            Err(e) => Err(DomainError::Protocol(format!(
                "Telegram 验证码登录失败: {e}"
            ))),
        }
    }

    /// Submits the 2FA cloud password for either QR or Phone login sessions.
    pub async fn submit_2fa_password(
        &self,
        session_id: &str,
        password: &str,
    ) -> DomainResult<TgLoginStepResult> {
        if password.is_empty() {
            return Err(DomainError::InvalidInput {
                field: "password".into(),
                reason: "请输入两步验证 (2FA) 密码".into(),
            });
        }

        let slot = self.get_slot(session_id).await?;
        let mut guard = slot.lock().await;
        let Some(pending) = guard.take() else {
            return Err(DomainError::NotFound("登录会话已结束".into()));
        };

        let PendingSession {
            created_at,
            client,
            requested_bot_id,
            requested_nickname,
            auto_connect,
            settings,
            kind,
        } = pending;

        let PendingKind::Password2Fa { password_token } = kind else {
            *guard = Some(PendingSession {
                created_at,
                client,
                requested_bot_id,
                requested_nickname,
                auto_connect,
                settings,
                kind,
            });
            return Err(DomainError::InvalidInput {
                field: "sessionId".into(),
                reason: "当前会话不需要输入两步验证密码".into(),
            });
        };

        let raw = client.raw_client().await?;
        match raw.check_password(password_token, password).await {
            Ok(user) => {
                drop(guard);
                self.remove_slot(session_id).await;
                self.finalize_logged_in_user_parts(
                    session_id,
                    client,
                    requested_bot_id,
                    requested_nickname,
                    auto_connect,
                    settings,
                    user,
                )
                .await
            }
            Err(SignInError::InvalidPassword(next_token)) => {
                let hint = next_token.hint().map(ToString::to_string);
                *guard = Some(PendingSession {
                    created_at,
                    client,
                    requested_bot_id,
                    requested_nickname,
                    auto_connect,
                    settings,
                    kind: PendingKind::Password2Fa {
                        password_token: next_token,
                    },
                });
                Ok(TgLoginStepResult {
                    session_id: session_id.to_string(),
                    state: "waitingForPassword".to_string(),
                    user_id: None,
                    nickname: None,
                    message: Some("两步验证密码错误，请重新输入".to_string()),
                    password_hint: hint,
                    qr_url: None,
                    qr_svg: None,
                    ready_account: None,
                })
            }
            Err(e) => {
                client.shutdown().await;
                drop(guard);
                self.remove_slot(session_id).await;
                Err(DomainError::Protocol(format!("Telegram 2FA 校验失败: {e}")))
            }
        }
    }

    async fn transition_to_2fa(
        &self,
        session_id: &str,
        pending: &mut PendingSession,
    ) -> DomainResult<TgLoginStepResult> {
        let raw = pending.client.raw_client().await?;
        let tl::enums::account::Password::Password(pw) = raw
            .invoke(&tl::functions::account::GetPassword {})
            .await
            .map_err(|e| DomainError::Protocol(format!("获取 Telegram 2FA 参数失败: {e}")))?;
        let hint = pw.hint.clone();
        pending.kind = PendingKind::Password2Fa {
            password_token: PasswordToken::new(pw),
        };
        Ok(TgLoginStepResult {
            session_id: session_id.to_string(),
            state: "waitingForPassword".to_string(),
            user_id: None,
            nickname: None,
            message: Some("已扫码确认，该账号已开启两步验证 (2FA)，请输入云密码".to_string()),
            password_hint: hint,
            qr_url: None,
            qr_svg: None,
            ready_account: None,
        })
    }

    async fn finalize_authorization(
        &self,
        session_id: &str,
        pending: PendingSession,
        auth: tl::enums::auth::Authorization,
    ) -> DomainResult<TgLoginStepResult> {
        let raw = pending.client.raw_client().await?;
        match auth {
            tl::enums::auth::Authorization::Authorization(a) => {
                if let tl::enums::User::User(ref u) = a.user {
                    let _ = pending
                        .client
                        .session_store()
                        .cache_peer(grammers_session::types::PeerInfo::User {
                            id: u.id,
                            auth: u
                                .access_hash
                                .map(grammers_session::types::PeerAuth::from_hash),
                            bot: Some(u.bot),
                            is_self: Some(true),
                        })
                        .await;
                }
                let me = raw.get_me().await.map_err(|e| {
                    DomainError::Protocol(format!("登录成功但获取个人信息失败: {e}"))
                })?;
                self.finalize_logged_in_user(session_id, pending, me).await
            }
            tl::enums::auth::Authorization::SignUpRequired(_) => {
                pending.client.shutdown().await;
                Err(DomainError::Protocol(
                    "该账号需要在官方客户端完成注册".into(),
                ))
            }
        }
    }

    async fn finalize_logged_in_user(
        &self,
        session_id: &str,
        pending: PendingSession,
        user: grammers_client::peer::User,
    ) -> DomainResult<TgLoginStepResult> {
        self.finalize_logged_in_user_parts(
            session_id,
            pending.client,
            pending.requested_bot_id,
            pending.requested_nickname,
            pending.auto_connect,
            pending.settings,
            user,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn finalize_logged_in_user_parts(
        &self,
        session_id: &str,
        client: Arc<TelegramUserClient>,
        requested_bot_id: Option<i64>,
        requested_nickname: Option<String>,
        auto_connect: bool,
        settings: TelegramUserSettings,
        user: grammers_client::peer::User,
    ) -> DomainResult<TgLoginStepResult> {
        let real_uid = user.id().bot_api_dialog_id().unwrap_or(0);
        if real_uid <= 0 {
            client.shutdown().await;
            return Err(DomainError::Protocol(
                "未能获取有效的 Telegram 用户 ID".into(),
            ));
        }
        let bot_id = requested_bot_id.unwrap_or(real_uid);
        let default_nick = format_user_name(&user);
        let nickname = requested_nickname.unwrap_or_else(|| default_nick.clone());

        client.set_identity(bot_id, nickname.clone());
        let sess_path = JsonFileSession::session_path(&self.data_dir, bot_id);
        client
            .session_store()
            .rebind_and_save(sess_path)
            .map_err(DomainError::Storage)?;

        let (_, resolved_nick) = client.activate_online(true).await?;
        let final_nick = if nickname.trim().is_empty() {
            resolved_nick
        } else {
            nickname
        };

        let settings_val = json!({
            "apiId": settings.api_id,
            "apiHash": settings.api_hash,
            "proxyUrl": settings.proxy_url,
            "deviceModel": settings.device_model,
        });

        let session = Arc::new(TelegramUserSession::from_connected_client(
            bot_id,
            final_nick.clone(),
            settings,
            self.data_dir.clone(),
            Arc::clone(&self.global_cfg),
            client,
        ));

        Ok(TgLoginStepResult {
            session_id: session_id.to_string(),
            state: "confirmed".to_string(),
            user_id: Some(real_uid),
            nickname: Some(final_nick.clone()),
            message: Some("Telegram 个人账号登录成功".to_string()),
            password_hint: None,
            qr_url: None,
            qr_svg: None,
            ready_account: Some(ReadyTelegramUserAccount {
                bot_id,
                nickname: final_nick,
                auto_connect,
                settings: settings_val,
                session,
            }),
        })
    }
}
