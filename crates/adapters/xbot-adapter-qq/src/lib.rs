//! Southbound Anti-Corruption Layer (ACL) for NTQQ Linux/PC protocol integration.

mod app_info;
mod auth;
mod binary;
mod client;
mod crypto;
mod error;
mod frame;
mod highway;
mod login;
mod message;
mod ops;
mod proto;
mod transport;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock as StdRwLock};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;
use xbot_domain::{
    CmdResult, DomainError, DomainEvent, DomainResult, FieldSpec, GroupOp, ProtoSpec,
    ProtocolFactory, ProtocolSession, QueryResult, RecallTarget, ReqDecision, SessionCmd,
    SessionQuery, SessionState, SocialOp,
};

use crate::app_info::{BotConfig, Protocols};
use crate::auth::{BotKeystore, KeystoreInit};
use crate::client::NtqqClient;

pub use crate::auth::{
    DEFAULT_LOCAL_SIGN_URL, GlobalSignConfig, ResolvedSignEndpoint, SIGN_TOKEN_ENV, SIGN_URL_ENV,
    SharedGlobalSignConfig, SignSource, resolve_global_sign_endpoint, resolve_sign_endpoint,
};
pub use crate::login::{
    LOGIN_SESSION_TTL, MAX_PENDING_LOGIN_SESSIONS, PasswordStartRequest, PasswordStepResult,
    QqLoginManager, QrPollResult, QrStartRequest, QrStartResponse, ReadyQqAccount,
};

pub const QQ_DEFAULT_DATA_DIR: &str = "data";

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

#[derive(Debug, Clone)]
pub struct QqFactory {
    data_dir: PathBuf,
    global_sign: Option<SharedGlobalSignConfig>,
}

impl Default for QqFactory {
    fn default() -> Self {
        Self::new(QQ_DEFAULT_DATA_DIR)
    }
}

impl QqFactory {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            global_sign: None,
        }
    }

    pub fn with_global_sign(
        data_dir: impl Into<PathBuf>,
        global_sign: SharedGlobalSignConfig,
    ) -> Self {
        Self {
            data_dir: data_dir.into(),
            global_sign: Some(global_sign),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }
}

impl ProtocolFactory for QqFactory {
    fn spec(&self) -> ProtoSpec {
        ProtoSpec {
            id: "qq",
            display_name: "QQ (NTQQ Linux/PC)",
            summary: "基于 NTQQ Linux / PC 协议栈的原生南向适配器，支持扫码登录、密码登录、Keystore 快捷重连与完整 OneBot v11 消息/群管能力",
            implemented: true,
            badge: "Linux / PC",
            fields: vec![
                FieldSpec {
                    key: "subProtocol",
                    label: "客户端子协议",
                    field_type: "text",
                    required: false,
                    placeholder: "Linux / MacOs / Windows",
                    default_value: "Linux",
                    help: "NTQQ 桌面端协议标识（默认 Linux，可选 MacOs 或 Windows）",
                },
                FieldSpec {
                    key: "signServerUrl",
                    label: "签名服务地址 (可选)",
                    field_type: "text",
                    required: false,
                    placeholder: "留空跟随全局设置（默认 http://127.0.0.1:13006/api/sign）",
                    default_value: "",
                    help: "HTTP 签名服务端点（兼容经典 Lagrange /api/sign 与 Milky /sec-sign，留空优先使用全局配置 -> XBOT_QQ_SIGN_URL -> 默认本地地址）",
                },
                FieldSpec {
                    key: "signServerToken",
                    label: "签名服务 Token (可选)",
                    field_type: "password",
                    required: false,
                    placeholder: "留空跟随全局设置或不使用",
                    default_value: "",
                    help: "签名服务 Bearer 鉴权令牌（留空跟随全局签名设置；填写自定义签名地址时仅使用本实例 Token）",
                },
                FieldSpec {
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
        Ok(QqSession::with_data_dir_and_global_sign(
            bot_id,
            nickname,
            parsed,
            self.data_dir.clone(),
            self.global_sign.clone(),
        ))
    }
}

pub struct QqSession {
    bot_id: i64,
    nickname: StdRwLock<String>,
    settings: QqAdapterSettings,
    data_dir: PathBuf,
    global_sign: Option<SharedGlobalSignConfig>,
    client: StdRwLock<Option<Arc<NtqqClient>>>,
    event_tx: broadcast::Sender<DomainEvent>,
}

impl std::fmt::Debug for QqSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.fmt_debug(f)
    }
}

impl QqSession {
    pub fn new(bot_id: i64, nickname: String, settings: QqAdapterSettings) -> Arc<Self> {
        Self::with_data_dir(
            bot_id,
            nickname,
            settings,
            PathBuf::from(QQ_DEFAULT_DATA_DIR),
        )
    }

    pub fn with_data_dir(
        bot_id: i64,
        nickname: String,
        settings: QqAdapterSettings,
        data_dir: impl Into<PathBuf>,
    ) -> Arc<Self> {
        Self::with_data_dir_and_global_sign(bot_id, nickname, settings, data_dir, None)
    }

    pub fn with_data_dir_and_global_sign(
        bot_id: i64,
        nickname: String,
        settings: QqAdapterSettings,
        data_dir: impl Into<PathBuf>,
        global_sign: Option<SharedGlobalSignConfig>,
    ) -> Arc<Self> {
        let (event_tx, _) = broadcast::channel(256);
        Arc::new(Self {
            bot_id,
            nickname: StdRwLock::new(nickname),
            settings,
            data_dir: data_dir.into(),
            global_sign,
            client: StdRwLock::new(None),
            event_tx,
        })
    }

    pub(crate) fn from_authenticated(
        bot_id: i64,
        nickname: String,
        settings: QqAdapterSettings,
        data_dir: PathBuf,
        global_sign: Option<SharedGlobalSignConfig>,
        client: Arc<NtqqClient>,
        event_tx: broadcast::Sender<DomainEvent>,
    ) -> Arc<Self> {
        Arc::new(Self {
            bot_id,
            nickname: StdRwLock::new(nickname),
            settings,
            data_dir,
            global_sign,
            client: StdRwLock::new(Some(client)),
            event_tx,
        })
    }

    fn fmt_debug(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QqSession")
            .field("bot_id", &self.bot_id)
            .field("settings", &self.settings)
            .field("data_dir", &self.data_dir)
            .field(
                "online",
                &self.current_client().is_some_and(|c| c.is_online()),
            )
            .finish()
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
            global_sign: self.global_sign.clone(),
            msf_endpoint_override: self.settings.msf_endpoint.clone(),
            ..BotConfig::default()
        }
    }

    fn session_state(&self) -> SessionState {
        let nick = self
            .nickname
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let cur = self.current_client();
        SessionState {
            protocol: "qq",
            bot_id: self.bot_id,
            nickname: nick,
            online: cur.as_ref().is_some_and(|c| c.is_online()),
            uptime_secs: cur.map_or(0, |c| c.uptime_secs()),
            avatar_url: (self.bot_id > 0)
                .then(|| format!("https://q1.qlogo.cn/g?b=qq&nk={}&s=640", self.bot_id)),
        }
    }

    async fn change_online(&self, online: bool) -> DomainResult<()> {
        if !online {
            let taken = self
                .client
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(client) = taken {
                client.shutdown().await;
            }
            return Ok(());
        }

        if let Some(existing) = self.current_client() {
            if existing.is_online() {
                return Ok(());
            }
            existing.shutdown().await;
            *self.client.write().unwrap_or_else(|e| e.into_inner()) = None;
        }

        let keystore = BotKeystore::open(KeystoreInit::Connect {
            data_dir: &self.data_dir,
            bot_id: self.bot_id,
            device_name: &self.settings.device_name,
        })?;
        let client = NtqqClient::new(self.build_bot_config(), keystore, self.event_tx.clone());
        *self.client.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&client));

        if let Err(e) = client.session_or_easy_login(&self.data_dir).await {
            *self.client.write().unwrap_or_else(|e| e.into_inner()) = None;
            return Err(e.into());
        }

        if let Some(name) = client.profile_nickname().await {
            let mut nick_guard = self.nickname.write().unwrap_or_else(|e| e.into_inner());
            if nick_guard.is_empty() || *nick_guard == self.bot_id.to_string() {
                *nick_guard = name;
            }
        }

        Ok(())
    }

    fn subscribe_events(&self) -> broadcast::Receiver<DomainEvent> {
        self.event_tx.subscribe()
    }

    fn emit_event(&self, event: DomainEvent) {
        let _ = self.event_tx.send(event);
    }

    async fn exec_cmd(&self, cmd: SessionCmd) -> DomainResult<CmdResult> {
        let client = self.require_online_client()?;
        match cmd {
            SessionCmd::SendMsg {
                group_id,
                user_id,
                elements,
            } => Ok(CmdResult::Receipt(
                client.send_message(group_id, user_id, &elements).await?,
            )),
            SessionCmd::UploadForward {
                group_id,
                user_id,
                nodes,
            } => Ok(CmdResult::ForwardId(
                client
                    .upload_forward_messages(group_id, user_id, &nodes)
                    .await?,
            )),
            SessionCmd::Recall(RecallTarget::Group {
                group_id,
                sequence,
                random,
            }) => {
                client
                    .recall_group_message(group_id, sequence, random)
                    .await?;
                Ok(CmdResult::Unit)
            }
            SessionCmd::Recall(RecallTarget::Private {
                user_id,
                sequence,
                client_sequence,
                random,
                timestamp,
            }) => {
                client
                    .recall_private_message(user_id, sequence, client_sequence, random, timestamp)
                    .await?;
                Ok(CmdResult::Unit)
            }
            SessionCmd::Group { group_id, op } => {
                match op {
                    GroupOp::Kick {
                        user_id,
                        reject_add,
                    } => client.set_group_kick(group_id, user_id, reject_add).await?,
                    GroupOp::Ban {
                        user_id,
                        duration_secs,
                    } => {
                        client
                            .set_group_ban(group_id, user_id, duration_secs)
                            .await?
                    }
                    GroupOp::WholeBan { enable } => {
                        client.set_group_whole_ban(group_id, enable).await?
                    }
                    GroupOp::SetAdmin { user_id, enable } => {
                        client.set_group_admin(group_id, user_id, enable).await?
                    }
                    GroupOp::SetCard { user_id, card } => {
                        client.set_group_card(group_id, user_id, &card).await?
                    }
                    GroupOp::SetName { name } => client.set_group_name(group_id, &name).await?,
                    GroupOp::SetTitle { user_id, title } => {
                        client
                            .set_group_special_title(group_id, user_id, &title)
                            .await?
                    }
                    GroupOp::Leave => client.set_group_leave(group_id).await?,
                    GroupOp::React {
                        sequence,
                        emoji_id,
                        is_add,
                    } => {
                        client
                            .set_group_reaction(group_id, sequence, &emoji_id, is_add)
                            .await?
                    }
                }
                Ok(CmdResult::Unit)
            }
            SessionCmd::Social(SocialOp::Like { user_id, times }) => {
                client.send_like(user_id, times).await?;
                Ok(CmdResult::Unit)
            }
            SessionCmd::Social(SocialOp::Poke { user_id, group_id }) => {
                client.send_poke(user_id, group_id).await?;
                Ok(CmdResult::Unit)
            }
            SessionCmd::ReviewReq(ReqDecision::Friend { flag, approve }) => {
                client.handle_friend_request(&flag, approve).await?;
                Ok(CmdResult::Unit)
            }
            SessionCmd::ReviewReq(ReqDecision::Group {
                flag,
                sub_type,
                approve,
                reason,
            }) => {
                client
                    .handle_group_request(&flag, sub_type.as_deref(), approve, &reason)
                    .await?;
                Ok(CmdResult::Unit)
            }
        }
    }

    async fn exec_query(&self, q: SessionQuery) -> DomainResult<QueryResult> {
        let client = self.require_online_client()?;
        match q {
            SessionQuery::Friends { no_cache } => {
                Ok(QueryResult::Friends(client.fetch_friends(no_cache).await?))
            }
            SessionQuery::Stranger { user_id } => Ok(QueryResult::Stranger(
                client.fetch_stranger_info(user_id).await?,
            )),
            SessionQuery::Groups { no_cache } => {
                Ok(QueryResult::Groups(client.fetch_groups(no_cache).await?))
            }
            SessionQuery::GroupMembers { group_id, no_cache } => Ok(QueryResult::GroupMembers(
                client.fetch_group_members(group_id, no_cache).await?,
            )),
            SessionQuery::GroupNotices { count } => Ok(QueryResult::GroupNotices(
                client.get_group_notifications(count).await?,
            )),
            SessionQuery::ForwardNodes { res_id } => Ok(QueryResult::ForwardNodes(
                client.download_forward_messages(&res_id).await?,
            )),
            SessionQuery::MediaUrl { file_key } => Ok(QueryResult::MediaUrl(
                client.resolve_media_url(&file_key).await?,
            )),
            SessionQuery::Credentials => Ok(QueryResult::Credentials(
                client.get_platform_credentials().await,
            )),
        }
    }
}

#[async_trait]
impl ProtocolSession for QqSession {
    fn state(&self) -> SessionState {
        self.session_state()
    }

    async fn set_online(&self, online: bool) -> DomainResult<()> {
        self.change_online(online).await
    }

    fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.subscribe_events()
    }

    fn emit(&self, event: DomainEvent) {
        self.emit_event(event);
    }

    async fn execute(&self, cmd: SessionCmd) -> DomainResult<CmdResult> {
        self.exec_cmd(cmd).await
    }

    async fn query(&self, q: SessionQuery) -> DomainResult<QueryResult> {
        self.exec_query(q).await
    }
}
