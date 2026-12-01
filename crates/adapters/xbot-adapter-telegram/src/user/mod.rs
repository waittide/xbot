pub mod client;
pub mod login;
pub mod session_store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::{Mutex, broadcast};
use xbot_domain::{
    CmdResult, DomainError, DomainEvent, DomainResult, FieldSpec, ProtoSpec, ProtocolFactory,
    ProtocolSession, QueryResult, SessionCmd, SessionQuery, SessionState,
};

use crate::config::{
    SharedGlobalTelegramConfig, TelegramUserSettings, resolve_proxy_url, resolve_telegram_api,
};
use crate::user::client::{TelegramUserClient, validate_mtproto_proxy};
use crate::user::session_store::JsonFileSession;

pub use login::{
    ReadyTelegramUserAccount, TelegramUserLoginManager, TgLoginStepResult, TgPhoneStartRequest,
    TgQrStartRequest, TgQrStartResult,
};

pub struct TelegramUserFactory {
    data_dir: PathBuf,
    global_cfg: SharedGlobalTelegramConfig,
}

impl TelegramUserFactory {
    pub fn new(data_dir: PathBuf, global_cfg: SharedGlobalTelegramConfig) -> Self {
        Self {
            data_dir,
            global_cfg,
        }
    }
}

impl ProtocolFactory for TelegramUserFactory {
    fn spec(&self) -> ProtoSpec {
        ProtoSpec {
            id: "telegram-user",
            display_name: "Telegram 个人账号",
            summary: "Telegram 原生 MTProto 客户端协议驱动（纯 Rust），支持二维码扫码 / 手机号验证码 + 2FA 登录，支持联系人、群组、话题与频道",
            implemented: true,
            badge: "MTProto",
            fields: vec![
                FieldSpec {
                    key: "apiId",
                    label: "API ID（可选覆盖）",
                    field_type: "number",
                    required: false,
                    placeholder: "留空使用全局 Telegram 设置中的 api_id",
                    default_value: "",
                    help: "在 my.telegram.org 申请的整数 api_id，留空时继承系统全局配置",
                },
                FieldSpec {
                    key: "apiHash",
                    label: "API Hash（可选覆盖）",
                    field_type: "password",
                    required: false,
                    placeholder: "留空使用全局 Telegram 设置中的 api_hash",
                    default_value: "",
                    help: "与 api_id 配对的 api_hash，留空时继承系统全局配置",
                },
                FieldSpec {
                    key: "proxyUrl",
                    label: "SOCKS5 代理（可选）",
                    field_type: "text",
                    required: false,
                    placeholder: "留空使用全局设置，如 socks5://127.0.0.1:1080",
                    default_value: "",
                    help: "MTProto 个人账号仅支持 socks5:// 代理，优先级高于全局设置",
                },
                FieldSpec {
                    key: "deviceModel",
                    label: "设备标识（可选）",
                    field_type: "text",
                    required: false,
                    placeholder: "XBot",
                    default_value: "XBot",
                    help: "显示在 Telegram 官方客户端「设备管理」中的会话名称",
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
        let parsed = TelegramUserSettings::from_value(&settings);
        Ok(Arc::new(TelegramUserSession::new(
            bot_id,
            nickname,
            parsed,
            self.data_dir.clone(),
            Arc::clone(&self.global_cfg),
        )))
    }
}

pub struct TelegramUserSession {
    bot_id: i64,
    nickname: StdMutex<String>,
    settings: TelegramUserSettings,
    data_dir: PathBuf,
    global_cfg: SharedGlobalTelegramConfig,
    client: Mutex<Option<Arc<TelegramUserClient>>>,
    event_tx: broadcast::Sender<DomainEvent>,
}

impl TelegramUserSession {
    pub fn new(
        bot_id: i64,
        nickname: String,
        settings: TelegramUserSettings,
        data_dir: PathBuf,
        global_cfg: SharedGlobalTelegramConfig,
    ) -> Self {
        let (event_tx, _) = broadcast::channel(512);
        Self {
            bot_id,
            nickname: StdMutex::new(nickname),
            settings,
            data_dir,
            global_cfg,
            client: Mutex::new(None),
            event_tx,
        }
    }

    pub fn from_connected_client(
        bot_id: i64,
        nickname: String,
        settings: TelegramUserSettings,
        data_dir: PathBuf,
        global_cfg: SharedGlobalTelegramConfig,
        client: Arc<TelegramUserClient>,
    ) -> Self {
        let (event_tx, _) = broadcast::channel(512);
        let mut rx = client.subscribe();
        let tx_fwd = event_tx.clone();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let _ = tx_fwd.send(ev);
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        Self {
            bot_id,
            nickname: StdMutex::new(nickname),
            settings,
            data_dir,
            global_cfg,
            client: Mutex::new(Some(client)),
            event_tx,
        }
    }

    async fn active_client(&self) -> DomainResult<Arc<TelegramUserClient>> {
        let guard = self.client.lock().await;
        match guard.as_ref() {
            Some(c) if c.is_online() => Ok(Arc::clone(c)),
            _ => Err(DomainError::Offline(format!(
                "Telegram 个人账号 {} 当前离线",
                self.bot_id
            ))),
        }
    }
}

#[async_trait]
impl ProtocolSession for TelegramUserSession {
    fn state(&self) -> SessionState {
        let (online, uptime_secs, live_nick) = match self.client.try_lock() {
            Ok(guard) => match guard.as_ref() {
                Some(c) => (c.is_online(), c.uptime_secs(), Some(c.nickname())),
                None => (false, 0, None),
            },
            Err(_) => (false, 0, None),
        };
        let nick = live_nick.filter(|s| !s.is_empty()).unwrap_or_else(|| {
            self.nickname
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        });
        SessionState {
            protocol: "telegram-user",
            bot_id: self.bot_id,
            nickname: nick,
            online,
            uptime_secs,
            avatar_url: None,
        }
    }

    fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.event_tx.subscribe()
    }

    fn emit(&self, event: DomainEvent) {
        let _ = self.event_tx.send(event);
    }

    async fn set_online(&self, online: bool) -> DomainResult<()> {
        if !online {
            if let Some(c) = self.client.lock().await.take() {
                c.shutdown().await;
            }
            return Ok(());
        }

        {
            let guard = self.client.lock().await;
            if let Some(c) = guard.as_ref()
                && c.is_online()
            {
                return Ok(());
            }
        }

        if !JsonFileSession::exists_on_disk(&self.data_dir, self.bot_id) {
            return Err(DomainError::Protocol(format!(
                "Telegram 个人账号 {} 尚未保存登录会话，请在控制台点击「接入 Telegram 个人号 / 重新登录」完成扫码或手机号验证",
                self.bot_id
            )));
        }

        let g = self
            .global_cfg
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let api = resolve_telegram_api(
            (self.settings.api_id > 0).then_some(self.settings.api_id),
            Some(&self.settings.api_hash),
            Some(&g),
        );
        if api.api_id <= 0 || api.api_hash.is_empty() {
            return Err(DomainError::InvalidInput {
                field: "apiId".into(),
                reason: "请先在「系统设置 → Telegram 全局配置」或实例配置中填写 api_id 和 api_hash"
                    .into(),
            });
        }

        let proxy_raw = resolve_proxy_url(Some(&self.settings.proxy_url), Some(&g)).value;
        let proxy = validate_mtproto_proxy((!proxy_raw.is_empty()).then_some(proxy_raw.as_str()))?;

        let sess_path = JsonFileSession::session_path(&self.data_dir, self.bot_id);
        let store =
            Arc::new(JsonFileSession::load_or_create(sess_path).map_err(DomainError::Storage)?);
        if !store.has_auth_key() {
            return Err(DomainError::Protocol(format!(
                "Telegram 个人账号 {} 本地会话无有效密钥，请重新扫码或手机号登录",
                self.bot_id
            )));
        }

        let nick = self
            .nickname
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let client = TelegramUserClient::connect(
            self.bot_id,
            nick,
            api.api_id,
            proxy,
            (!self.settings.device_model.is_empty()).then(|| self.settings.device_model.clone()),
            self.data_dir.clone(),
            store,
            self.event_tx.clone(),
        );

        let raw = client.raw_client().await?;
        let authorized = raw.is_authorized().await.map_err(|e| {
            let c = Arc::clone(&client);
            tokio::spawn(async move { c.shutdown().await });
            DomainError::Protocol(format!("校验 Telegram 会话状态失败: {e}"))
        })?;
        if !authorized {
            client.shutdown().await;
            return Err(DomainError::Protocol(format!(
                "Telegram 个人账号 {} 会话已在服务端注销或失效，请在控制台重新扫码/手机号登录",
                self.bot_id
            )));
        }

        let (_, resolved_nick) = match client.activate_online(true).await {
            Ok(v) => v,
            Err(e) => {
                client.shutdown().await;
                return Err(e);
            }
        };
        {
            let mut n = self.nickname.lock().unwrap_or_else(|e| e.into_inner());
            if n.trim().is_empty() || *n == self.bot_id.to_string() {
                *n = resolved_nick;
            }
        }
        *self.client.lock().await = Some(client);
        Ok(())
    }

    async fn execute(&self, cmd: SessionCmd) -> DomainResult<CmdResult> {
        let client = self.active_client().await?;
        match cmd {
            SessionCmd::SendMsg {
                group_id,
                user_id,
                elements,
            } => {
                let receipt = client.send_message(group_id, user_id, &elements).await?;
                Ok(CmdResult::Receipt(receipt))
            }
            SessionCmd::Recall(target) => {
                client.recall(target).await?;
                Ok(CmdResult::Unit)
            }
            SessionCmd::Group { group_id, op } => {
                client.group_op(group_id, op).await?;
                Ok(CmdResult::Unit)
            }
            SessionCmd::UploadForward { .. } | SessionCmd::Social(_) | SessionCmd::ReviewReq(_) => {
                Err(DomainError::UnsupportedOperation(
                    "Telegram MTProto 驱动暂不支持该操作".into(),
                ))
            }
        }
    }

    async fn query(&self, query: SessionQuery) -> DomainResult<QueryResult> {
        let client = self.active_client().await?;
        match query {
            SessionQuery::Friends { .. } => Ok(QueryResult::Friends(client.fetch_friends().await?)),
            SessionQuery::Stranger { user_id } => {
                Ok(QueryResult::Stranger(client.fetch_stranger(user_id).await?))
            }
            SessionQuery::Groups { .. } => Ok(QueryResult::Groups(client.fetch_groups().await?)),
            SessionQuery::GroupMembers { group_id, .. } => Ok(QueryResult::GroupMembers(
                client.fetch_group_members(group_id).await?,
            )),
            SessionQuery::MediaUrl { file_key } => Ok(QueryResult::MediaUrl(
                client.resolve_media_file(&file_key).await?,
            )),
            SessionQuery::GroupNotices { .. } => Ok(QueryResult::GroupNotices(Vec::new())),
            SessionQuery::ForwardNodes { .. } => Ok(QueryResult::ForwardNodes(Vec::new())),
            SessionQuery::Credentials => Ok(QueryResult::Credentials(HashMap::new())),
        }
    }
}
