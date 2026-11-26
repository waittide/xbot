//! Southbound Anti-Corruption Layer (ACL) for NTQQ Linux/PC protocol integration.

pub mod app_info;
pub mod binary;
pub mod client;
pub mod crypto;
pub mod error;
pub mod frame;
pub mod keystore;
pub mod login;
pub mod message;
pub mod proto;
pub mod services;
pub mod sign;
pub mod wtlogin;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock as StdRwLock};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{RwLock, broadcast};
use xbot_domain::{
    DomainError, DomainEvent, DomainResult, ForwardNode, FriendProfile, GroupMemberProfile,
    GroupProfile, GroupSystemNotification, MessageElement, MessageReceipt, ProtocolDescriptor,
    ProtocolFactory, ProtocolFieldSpec, ProtocolSession, StrangerProfile,
};

use crate::app_info::{BotConfig, Protocols};
use crate::client::NtqqClient;
use crate::error::NtqqError;
use crate::keystore::BotKeystore;

pub use crate::login::{
    LOGIN_SESSION_TTL, MAX_PENDING_LOGIN_SESSIONS, PasswordStartRequest, PasswordStepResult,
    QqLoginManager, QrPollResult, QrStartRequest, QrStartResponse, ReadyQqAccount,
};
pub use crate::sign::{DEFAULT_LOCAL_SIGN_URL, SIGN_TOKEN_ENV, SIGN_URL_ENV};
pub use factory_impl::QQ_DEFAULT_DATA_DIR;

fn default_sub_protocol() -> String {
    "Linux".to_string()
}

fn default_device_name() -> String {
    "XBot-Linux".to_string()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqAdapterSettings {
    #[serde(default = "default_sub_protocol")]
    pub sub_protocol: String,
    #[serde(default)]
    pub sign_server_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sign_server_token: String,
    #[serde(default = "default_device_name")]
    pub device_name: String,
    #[serde(default)]
    pub use_ipv6: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msf_endpoint: Option<String>,
}

impl std::fmt::Debug for QqAdapterSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QqAdapterSettings")
            .field("sub_protocol", &self.sub_protocol)
            .field("sign_server_url", &self.sign_server_url)
            .field("sign_server_token", &"[REDACTED]")
            .field("device_name", &self.device_name)
            .field("use_ipv6", &self.use_ipv6)
            .field("msf_endpoint", &self.msf_endpoint)
            .finish()
    }
}

impl Default for QqAdapterSettings {
    fn default() -> Self {
        Self {
            sub_protocol: default_sub_protocol(),
            sign_server_url: String::new(),
            sign_server_token: String::new(),
            device_name: default_device_name(),
            use_ipv6: false,
            msf_endpoint: None,
        }
    }
}

pub(crate) fn ntqq_to_domain_err(err: NtqqError) -> DomainError {
    match err {
        NtqqError::Auth(msg) => DomainError::Protocol(msg),
        NtqqError::Sso {
            code,
            command,
            extra,
        } => DomainError::Protocol(format!("QQ SSO `{command}` 返回错误 ({code}): {extra}")),
        NtqqError::Oidb {
            command,
            service,
            result,
            message,
        } => DomainError::Protocol(format!(
            "QQ OIDB 0x{command:x}_{service} 错误 ({result}): {message}"
        )),
        NtqqError::Timeout(op) => DomainError::Protocol(format!("QQ 协议请求超时: {op}")),
        NtqqError::Closed(msg) => DomainError::Protocol(format!("QQ 连接已关闭: {msg}")),
        NtqqError::Io(e) => DomainError::Storage(e.to_string()),
        other => DomainError::Protocol(other.to_string()),
    }
}

mod factory_impl {
    use super::*;

    pub const QQ_DEFAULT_DATA_DIR: &str = "data";

    #[derive(Debug, Clone)]
    pub struct QqProtocolFactory {
        data_dir: Option<PathBuf>,
    }

    /// Value-namespace constant enabling legacy `registry.register(QqProtocolFactory)` callers
    /// alongside `QqProtocolFactory::new(data_dir)` and `QqProtocolFactory::default()`.
    #[allow(non_upper_case_globals)]
    pub const QqProtocolFactory: QqProtocolFactory = QqProtocolFactory { data_dir: None };

    impl Default for QqProtocolFactory {
        fn default() -> Self {
            Self {
                data_dir: Some(PathBuf::from(QQ_DEFAULT_DATA_DIR)),
            }
        }
    }

    impl QqProtocolFactory {
        pub fn new(data_dir: impl Into<PathBuf>) -> Self {
            Self {
                data_dir: Some(data_dir.into()),
            }
        }

        pub fn data_dir(&self) -> PathBuf {
            self.data_dir
                .clone()
                .unwrap_or_else(|| PathBuf::from(QQ_DEFAULT_DATA_DIR))
        }
    }

    impl ProtocolFactory for QqProtocolFactory {
        fn descriptor(&self) -> ProtocolDescriptor {
            ProtocolDescriptor {
                id: "qq",
                display_name: "QQ (NTQQ Linux/PC)",
                summary: "基于 NTQQ Linux / PC 协议栈的原生南向适配器，支持扫码登录、密码登录、Keystore 快捷重连与完整 OneBot v11 消息/群管能力",
                implemented: true,
                badge: "Linux / PC",
                fields: vec![
                    ProtocolFieldSpec {
                        key: "subProtocol",
                        label: "客户端子协议",
                        field_type: "text",
                        required: false,
                        placeholder: "Linux / MacOs / Windows",
                        default_value: "Linux",
                        help: "NTQQ 桌面端协议标识（默认 Linux，可选 MacOs 或 Windows）",
                    },
                    ProtocolFieldSpec {
                        key: "signServerUrl",
                        label: "签名服务地址 (可选)",
                        field_type: "text",
                        required: false,
                        placeholder: "留空默认使用本地容器 http://127.0.0.1:13006/api/sign",
                        default_value: "",
                        help: "HTTP 签名服务端点（兼容经典 Lagrange /api/sign 与 Milky /sec-sign，留空优先读取 XBOT_QQ_SIGN_URL，默认使用 http://127.0.0.1:13006/api/sign 并自动同步 /appinfo）",
                    },
                    ProtocolFieldSpec {
                        key: "signServerToken",
                        label: "签名服务 Token (可选)",
                        field_type: "password",
                        required: false,
                        placeholder: "留空不使用或读取 XBOT_QQ_SIGN_TOKEN",
                        default_value: "",
                        help: "签名服务 Bearer 鉴权令牌（用于开启 Token 鉴权的 /sec-sign 或自定义签名服务）",
                    },
                    ProtocolFieldSpec {
                        key: "deviceName",
                        label: "虚拟设备名称",
                        field_type: "text",
                        required: false,
                        placeholder: "XBot-Linux",
                        default_value: "XBot-Linux",
                        help: "上报给 QQ 安全中心的登录设备名称标识",
                    },
                ],
            }
        }

        fn create_session(
            &self,
            bot_id: i64,
            nickname: String,
            settings: Value,
        ) -> DomainResult<Arc<dyn ProtocolSession>> {
            let parsed: QqAdapterSettings = serde_json::from_value(settings).unwrap_or_default();
            Ok(QqProtocolSession::with_data_dir(
                bot_id,
                nickname,
                parsed,
                self.data_dir(),
            ))
        }
    }
}

pub use factory_impl::QqProtocolFactory;

pub struct QqProtocolSession {
    bot_id: i64,
    nickname: RwLock<String>,
    settings: QqAdapterSettings,
    data_dir: PathBuf,
    client: StdRwLock<Option<Arc<NtqqClient>>>,
    event_tx: broadcast::Sender<DomainEvent>,
}

impl std::fmt::Debug for QqProtocolSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QqProtocolSession")
            .field("bot_id", &self.bot_id)
            .field("settings", &self.settings)
            .field("data_dir", &self.data_dir)
            .field("online", &self.is_online())
            .finish()
    }
}

impl QqProtocolSession {
    pub fn new(bot_id: i64, nickname: String, settings: QqAdapterSettings) -> Arc<Self> {
        Self::with_data_dir(
            bot_id,
            nickname,
            settings,
            PathBuf::from(factory_impl::QQ_DEFAULT_DATA_DIR),
        )
    }

    pub fn with_data_dir(
        bot_id: i64,
        nickname: String,
        settings: QqAdapterSettings,
        data_dir: impl Into<PathBuf>,
    ) -> Arc<Self> {
        let (event_tx, _) = broadcast::channel(256);
        Arc::new(Self {
            bot_id,
            nickname: RwLock::new(nickname),
            settings,
            data_dir: data_dir.into(),
            client: StdRwLock::new(None),
            event_tx,
        })
    }

    pub(crate) fn from_authenticated(
        bot_id: i64,
        nickname: String,
        settings: QqAdapterSettings,
        data_dir: PathBuf,
        client: Arc<NtqqClient>,
        event_tx: broadcast::Sender<DomainEvent>,
    ) -> Arc<Self> {
        Arc::new(Self {
            bot_id,
            nickname: RwLock::new(nickname),
            settings,
            data_dir,
            client: StdRwLock::new(Some(client)),
            event_tx,
        })
    }

    pub fn settings(&self) -> &QqAdapterSettings {
        &self.settings
    }

    pub fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    fn current_client(&self) -> Option<Arc<NtqqClient>> {
        self.client
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn require_online_client(&self) -> DomainResult<Arc<NtqqClient>> {
        match self.current_client() {
            Some(c) if c.is_online() => Ok(c),
            _ => Err(DomainError::Offline(format!("QQ #{}", self.bot_id))),
        }
    }

    fn build_bot_config(&self) -> BotConfig {
        BotConfig {
            protocol: Protocols::parse_sub_protocol(&self.settings.sub_protocol),
            use_ipv6_network: self.settings.use_ipv6,
            sign_url: (!self.settings.sign_server_url.trim().is_empty())
                .then(|| self.settings.sign_server_url.trim().to_string()),
            sign_token: (!self.settings.sign_server_token.trim().is_empty())
                .then(|| self.settings.sign_server_token.trim().to_string()),
            msf_endpoint_override: self.settings.msf_endpoint.clone(),
            ..BotConfig::default()
        }
    }
}

#[async_trait]
impl ProtocolSession for QqProtocolSession {
    fn protocol_id(&self) -> &str {
        "qq"
    }

    fn bot_id(&self) -> i64 {
        self.bot_id
    }

    async fn nickname(&self) -> String {
        self.nickname.read().await.clone()
    }

    fn is_online(&self) -> bool {
        self.current_client().is_some_and(|c| c.is_online())
    }

    fn uptime_secs(&self) -> i64 {
        self.current_client().map_or(0, |c| c.uptime_secs())
    }

    async fn connect(&self) -> DomainResult<()> {
        if let Some(existing) = self.current_client() {
            if existing.is_online() {
                return Ok(());
            }
            existing.shutdown().await;
            *self.client.write().unwrap_or_else(|e| e.into_inner()) = None;
        }

        let maybe_ks =
            BotKeystore::load_from_dir(&self.data_dir, self.bot_id).map_err(ntqq_to_domain_err)?;
        let Some(mut keystore) = maybe_ks else {
            return Err(DomainError::Protocol(format!(
                "未找到 QQ 实例 #{} 的本地会话凭据 (keystore.json)，请在控制台使用扫码或密码完成登录验证",
                self.bot_id
            )));
        };

        if keystore.uin <= 0 {
            keystore.uin = self.bot_id;
        }
        if keystore.device_name.trim().is_empty() && !self.settings.device_name.trim().is_empty() {
            keystore.device_name = self.settings.device_name.trim().to_string();
        }

        let client = NtqqClient::new(self.build_bot_config(), keystore, self.event_tx.clone());
        *self.client.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&client));

        if let Err(e) = client.session_or_easy_login(&self.data_dir).await {
            *self.client.write().unwrap_or_else(|e| e.into_inner()) = None;
            return Err(ntqq_to_domain_err(e));
        }

        if let Some(name) = client
            .keystore
            .read()
            .await
            .info
            .as_ref()
            .map(|i| i.name.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            let mut nick_guard = self.nickname.write().await;
            if nick_guard.is_empty() || *nick_guard == self.bot_id.to_string() {
                *nick_guard = name;
            }
        }

        Ok(())
    }

    async fn disconnect(&self) -> DomainResult<()> {
        let taken = self
            .client
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(client) = taken {
            client.shutdown().await;
        }
        Ok(())
    }

    fn subscribe_events(&self) -> broadcast::Receiver<DomainEvent> {
        self.event_tx.subscribe()
    }

    fn inject_event(&self, event: DomainEvent) {
        let _ = self.event_tx.send(event);
    }

    async fn send_message(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        elements: &[MessageElement],
    ) -> DomainResult<MessageReceipt> {
        let client = self.require_online_client()?;
        client
            .send_message(group_id, user_id, elements)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn recall_group_message(
        &self,
        group_id: i64,
        sequence: u64,
        random: u32,
    ) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .recall_group_message(group_id, sequence, random)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn recall_private_message(
        &self,
        user_id: i64,
        sequence: u64,
        client_sequence: u64,
        random: u32,
        timestamp: i64,
    ) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .recall_private_message(user_id, sequence, client_sequence, random, timestamp)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn upload_forward_messages(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        nodes: &[ForwardNode],
    ) -> DomainResult<String> {
        let client = self.require_online_client()?;
        client
            .upload_forward_messages(group_id, user_id, nodes)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn download_forward_messages(&self, res_id: &str) -> DomainResult<Vec<ForwardNode>> {
        let client = self.require_online_client()?;
        client
            .download_forward_messages(res_id)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn fetch_friends(&self, no_cache: bool) -> DomainResult<Vec<FriendProfile>> {
        let client = self.require_online_client()?;
        client
            .fetch_friends(no_cache)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn fetch_stranger_info(&self, user_id: i64) -> DomainResult<StrangerProfile> {
        let client = self.require_online_client()?;
        client
            .fetch_stranger_info(user_id)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn fetch_groups(&self, no_cache: bool) -> DomainResult<Vec<GroupProfile>> {
        let client = self.require_online_client()?;
        client
            .fetch_groups(no_cache)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn fetch_group_members(
        &self,
        group_id: i64,
        no_cache: bool,
    ) -> DomainResult<Vec<GroupMemberProfile>> {
        let client = self.require_online_client()?;
        client
            .fetch_group_members(group_id, no_cache)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn get_group_notifications(
        &self,
        count: u64,
    ) -> DomainResult<Vec<GroupSystemNotification>> {
        let client = self.require_online_client()?;
        client
            .get_group_notifications(count)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn send_like(&self, user_id: i64, times: u32) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .send_like(user_id, times)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn send_poke(&self, user_id: i64, group_id: Option<i64>) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .send_poke(user_id, group_id)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn set_group_reaction(
        &self,
        group_id: i64,
        sequence: u64,
        emoji_id: &str,
        is_add: bool,
    ) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .set_group_reaction(group_id, sequence, emoji_id, is_add)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn set_group_kick(
        &self,
        group_id: i64,
        user_id: i64,
        reject_add_request: bool,
    ) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .set_group_kick(group_id, user_id, reject_add_request)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn set_group_ban(
        &self,
        group_id: i64,
        user_id: i64,
        duration_secs: u32,
    ) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .set_group_ban(group_id, user_id, duration_secs)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn set_group_whole_ban(&self, group_id: i64, enable: bool) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .set_group_whole_ban(group_id, enable)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn set_group_admin(&self, group_id: i64, user_id: i64, enable: bool) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .set_group_admin(group_id, user_id, enable)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn set_group_card(&self, group_id: i64, user_id: i64, card: &str) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .set_group_card(group_id, user_id, card)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn set_group_name(&self, group_id: i64, group_name: &str) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .set_group_name(group_id, group_name)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn set_group_special_title(
        &self,
        group_id: i64,
        user_id: i64,
        title: &str,
    ) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .set_group_special_title(group_id, user_id, title)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn set_group_leave(&self, group_id: i64) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .set_group_leave(group_id)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn handle_friend_request(&self, flag: &str, approve: bool) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .handle_friend_request(flag, approve)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn handle_group_request(
        &self,
        flag: &str,
        sub_type: Option<&str>,
        approve: bool,
        reason: &str,
    ) -> DomainResult<()> {
        let client = self.require_online_client()?;
        client
            .handle_group_request(flag, sub_type, approve, reason)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn resolve_media_url(&self, file_uuid: &str) -> DomainResult<String> {
        let client = self.require_online_client()?;
        client
            .resolve_media_url(file_uuid)
            .await
            .map_err(ntqq_to_domain_err)
    }

    async fn get_platform_credentials(&self) -> DomainResult<HashMap<String, String>> {
        let client = self.require_online_client()?;
        Ok(client.get_platform_credentials().await)
    }
}
