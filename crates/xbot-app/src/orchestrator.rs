use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use tokio::task::AbortHandle;
use xbot_domain::{
    AccountRepository, AccountStorageStats, DomainEvent, GroupRole, InboundMessage, MessageElement,
    MessageStorePort, PersistedAccount, ProtoSpec, ProtocolSession, StoreQuery, StoreRead,
};
use xbot_onebot::{AdapterStatus, ApiResponse, OneBotConfig, OneBotRuntime, WireFrame};

use crate::registry::ProtocolRegistry;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub bot_id: String,
    pub nickname: String,
    pub status: String,
    pub protocol: String,
    pub protocol_name: String,
    pub protocol_implemented: bool,
    pub auto_connect: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error_at: Option<i64>,
    pub settings: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSummary {
    pub bot_id: String,
    pub nickname: String,
    pub protocol: String,
    pub adapters: Vec<AdapterStatus>,
}

#[derive(Debug, Clone)]
pub struct HubSnapshot {
    pub protocols: Vec<ProtoSpec>,
    pub accounts: Vec<AccountSummary>,
    pub connections: Vec<ConnectionSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountStorageRow {
    pub bot_id: String,
    pub nickname: String,
    pub protocol: String,
    pub online: bool,
    pub total_bytes: u64,
    pub messages_bytes: u64,
    pub media_bytes: u64,
    pub reactions_bytes: u64,
    pub message_count: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAccountCommand {
    pub protocol: String,
    #[serde(default, deserialize_with = "de_opt_i64")]
    pub bot_id: Option<i64>,
    pub nickname: Option<String>,
    #[serde(default = "default_true")]
    pub auto_connect: bool,
    #[serde(default)]
    pub settings: Value,
}

fn de_opt_i64<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match Option::<Value>::deserialize(deserializer)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_i64()
            .ok_or_else(|| serde::de::Error::custom("invalid 64-bit integer"))
            .map(Some),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => s
            .trim()
            .parse::<i64>()
            .map(Some)
            .map_err(|_| serde::de::Error::custom("invalid 64-bit integer")),
        _ => Err(serde::de::Error::custom(
            "expected integer or numeric string",
        )),
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAccountCommand {
    pub bot_id: i64,
    #[serde(default)]
    pub nickname: Option<String>,
    #[serde(default)]
    pub auto_connect: Option<bool>,
    #[serde(default)]
    pub settings: Option<Value>,
    #[serde(default)]
    pub clear_sign_server_token: bool,
}

pub enum LifecycleCmd {
    RestoreSaved,
    Create(CreateAccountCommand),
    Update(UpdateAccountCommand),
    MountAuth {
        bot_id: i64,
        nickname: String,
        protocol: String,
        auto_connect: bool,
        settings: Value,
        session: Arc<dyn ProtocolSession>,
    },
    SetOnline {
        bot_id: i64,
        online: bool,
    },
    Remove(i64),
    ShutdownAll,
}

pub enum GatewayOp {
    GetConfig,
    SetConfig(OneBotConfig),
    Invoke {
        action: String,
        params: Value,
    },
    Simulate {
        is_group: bool,
        group_id: Option<i64>,
        sender_id: i64,
        sender_name: Option<String>,
        text: String,
    },
}

pub enum GatewayOut {
    Config(OneBotConfig),
    Applied {
        errors: Vec<String>,
        reloaded: Vec<String>,
        stopped: Vec<String>,
        adapters: Vec<AdapterStatus>,
    },
    Action(ApiResponse),
    Simulated,
}

pub enum StorageOp {
    Stats,
    Cleanup { bot_id: i64, category: String },
}

struct ManagedBot {
    bot_id: i64,
    protocol: String,
    auto_connect: AtomicBool,
    settings: Value,
    session: Arc<dyn ProtocolSession>,
    onebot: Arc<OneBotRuntime>,
    store: Arc<dyn MessageStorePort>,
    last_error: StdRwLock<Option<(String, i64)>>,
    event_abort: AbortHandle,
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl ManagedBot {
    fn set_last_error(&self, reason: String) {
        *self.last_error.write().unwrap_or_else(|p| p.into_inner()) = Some((reason, now_unix_ms()));
    }

    fn clear_last_error(&self) {
        *self.last_error.write().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

pub struct BotOrchestrator {
    repo: Arc<dyn AccountRepository>,
    registry: Arc<ProtocolRegistry>,
    bots: DashMap<i64, Arc<ManagedBot>>,
    state_tx: broadcast::Sender<Value>,
    debug_tx: broadcast::Sender<WireFrame>,
    auto_id_seq: AtomicI64,
    lifecycle_lock: Mutex<()>,
}

impl BotOrchestrator {
    pub fn new(repo: Arc<dyn AccountRepository>, registry: Arc<ProtocolRegistry>) -> Arc<Self> {
        let (state_tx, _) = broadcast::channel(256);
        let (debug_tx, _) = broadcast::channel(512);
        Arc::new(Self {
            repo,
            registry,
            bots: DashMap::new(),
            state_tx,
            debug_tx,
            auto_id_seq: AtomicI64::new(100_861_001),
            lifecycle_lock: Mutex::new(()),
        })
    }

    pub fn streams(&self) -> (broadcast::Receiver<Value>, broadcast::Receiver<WireFrame>) {
        (self.state_tx.subscribe(), self.debug_tx.subscribe())
    }

    pub fn snapshot(&self) -> HubSnapshot {
        let bots = self.sorted_bots();
        let mut accounts = Vec::with_capacity(bots.len());
        let mut connections = Vec::with_capacity(bots.len());
        for b in &bots {
            accounts.push(self.summarize_bot(b));
            let st = b.session.state();
            connections.push(ConnectionSummary {
                bot_id: b.bot_id.to_string(),
                nickname: st.nickname,
                protocol: b.protocol.clone(),
                adapters: b.onebot.adapter_statuses(),
            });
        }
        HubSnapshot {
            protocols: self.registry.specs(),
            accounts,
            connections,
        }
    }

    pub fn saved_account(&self, bot_id: i64, protocol: &str) -> Option<(String, bool, Value)> {
        let bot = self.bots.get(&bot_id)?;
        if bot.protocol != protocol {
            return None;
        }
        Some((
            bot.session.state().nickname,
            bot.auto_connect.load(Ordering::SeqCst),
            bot.settings.clone(),
        ))
    }

    pub fn avatar_url(&self, bot_id: i64) -> Option<String> {
        self.bots.get(&bot_id)?.session.state().avatar_url
    }

    pub async fn manage(
        self: &Arc<Self>,
        cmd: LifecycleCmd,
    ) -> Result<Option<AccountSummary>, String> {
        match cmd {
            LifecycleCmd::RestoreSaved => {
                self.restore_saved().await;
                Ok(None)
            }
            LifecycleCmd::Create(c) => self.create_bot(c).await.map(Some),
            LifecycleCmd::Update(u) => self.update_bot(u).await.map(Some),
            LifecycleCmd::MountAuth {
                bot_id,
                nickname,
                protocol,
                auto_connect,
                settings,
                session,
            } => self
                .mount_auth(bot_id, nickname, protocol, auto_connect, settings, session)
                .await
                .map(Some),
            LifecycleCmd::SetOnline { bot_id, online } => {
                self.set_bot_online(bot_id, online).await?;
                Ok(None)
            }
            LifecycleCmd::Remove(bot_id) => {
                self.remove_bot(bot_id).await?;
                Ok(None)
            }
            LifecycleCmd::ShutdownAll => {
                for b in self.sorted_bots() {
                    Self::teardown_bot(b).await;
                }
                Ok(None)
            }
        }
    }

    pub async fn gateway(&self, bot_id: i64, op: GatewayOp) -> Result<GatewayOut, String> {
        match op {
            GatewayOp::GetConfig => {
                let bot = self.find_bot(bot_id)?;
                Ok(GatewayOut::Config(bot.onebot.get_config().await))
            }
            GatewayOp::SetConfig(cfg) => {
                cfg.validate()?;
                let _guard = self.lifecycle_lock.lock().await;
                let bot = self.find_bot(bot_id)?;
                let val = serde_json::to_value(&cfg).map_err(|e| e.to_string())?;
                self.repo
                    .save_gateway_cfg(bot_id, &val)
                    .map_err(|e| e.to_string())?;
                let report = bot.onebot.apply_config_detailed(cfg).await;
                let adapters = bot.onebot.adapter_statuses();
                self.broadcast_state();
                Ok(GatewayOut::Applied {
                    errors: report.errors,
                    reloaded: report.reloaded,
                    stopped: report.stopped,
                    adapters,
                })
            }
            GatewayOp::Invoke { action, params } => {
                let bot = self.find_bot(bot_id)?;
                let resp = bot.onebot.invoke_action(&action, params, None).await;
                Ok(GatewayOut::Action(resp))
            }
            GatewayOp::Simulate {
                is_group,
                group_id,
                sender_id,
                sender_name,
                text,
            } => {
                let bot = self.find_bot(bot_id)?;
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64;
                let seq = rand::random::<u32>() as u64;
                let nick = sender_name
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("User-{sender_id}"));
                bot.session
                    .emit(DomainEvent::MessageReceived(InboundMessage {
                        is_group,
                        group_id: is_group.then(|| group_id.unwrap_or(888_001)),
                        group_name: "XBot 联调群".to_string(),
                        sender_id,
                        sender_name: nick.clone(),
                        sender_card: nick,
                        sender_level: 30,
                        sender_role: GroupRole::Member,
                        target_id: bot_id,
                        sequence: seq,
                        client_sequence: seq,
                        random: rand::random(),
                        time: now,
                        elements: vec![MessageElement::Text { text }],
                    }));
                Ok(GatewayOut::Simulated)
            }
        }
    }

    pub async fn storage(&self, op: StorageOp) -> Result<Vec<AccountStorageRow>, String> {
        match op {
            StorageOp::Stats => {
                let mut rows = Vec::new();
                for bot in self.sorted_bots() {
                    let st = bot.session.state();
                    let stats = match bot.store.read(StoreQuery::Stats) {
                        Ok(StoreRead::Stats(s)) => s,
                        _ => AccountStorageStats::default(),
                    };
                    rows.push(AccountStorageRow {
                        bot_id: bot.bot_id.to_string(),
                        nickname: st.nickname,
                        protocol: bot.protocol.clone(),
                        online: st.online,
                        total_bytes: stats.total_bytes,
                        messages_bytes: stats.messages_bytes,
                        media_bytes: stats.media_bytes,
                        reactions_bytes: stats.reactions_bytes,
                        message_count: stats.message_count,
                    });
                }
                Ok(rows)
            }
            StorageOp::Cleanup { bot_id, category } => {
                let bot = self.find_bot(bot_id)?;
                let store = Arc::clone(&bot.store);
                tokio::task::spawn_blocking(move || store.cleanup(&category))
                    .await
                    .map_err(|e| format!("cleanup task failed: {e}"))?
                    .map_err(|e| e.to_string())?;
                Ok(Vec::new())
            }
        }
    }

    fn find_bot(&self, bot_id: i64) -> Result<Arc<ManagedBot>, String> {
        self.bots
            .get(&bot_id)
            .map(|e| Arc::clone(e.value()))
            .ok_or_else(|| format!("实例 {bot_id} 不存在"))
    }

    fn sorted_bots(&self) -> Vec<Arc<ManagedBot>> {
        let mut list: Vec<Arc<ManagedBot>> =
            self.bots.iter().map(|e| Arc::clone(e.value())).collect();
        list.sort_by_key(|b| b.bot_id);
        list
    }

    fn summarize_bot(&self, bot: &ManagedBot) -> AccountSummary {
        let st = bot.session.state();
        let last_err_pair = bot
            .last_error
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let (last_err, last_err_at) = match last_err_pair {
            Some((msg, ts)) => (Some(msg), Some(ts)),
            None => (None, None),
        };
        let spec = self.registry.get_spec(&bot.protocol);
        let status = if st.online {
            "online"
        } else if last_err.is_some() {
            "error"
        } else {
            "offline"
        };

        AccountSummary {
            bot_id: bot.bot_id.to_string(),
            nickname: st.nickname,
            status: status.to_string(),
            protocol: bot.protocol.clone(),
            protocol_name: spec
                .as_ref()
                .map(|d| d.display_name.to_string())
                .unwrap_or_else(|| bot.protocol.clone()),
            protocol_implemented: spec.map(|d| d.implemented).unwrap_or(false),
            auto_connect: bot.auto_connect.load(Ordering::SeqCst),
            last_error: last_err,
            last_error_at: last_err_at,
            settings: PersistedAccount::redact_settings(&bot.settings),
        }
    }

    fn broadcast_state(&self) {
        let snap = self.snapshot();
        let _ = self
            .state_tx
            .send(json!({ "resource": "accounts", "data": snap.accounts }));
        let _ = self
            .state_tx
            .send(json!({ "resource": "connections", "data": snap.connections }));
    }

    fn adapter_notifier(self: &Arc<Self>) -> Arc<dyn Fn() + Send + Sync> {
        let weak = Arc::downgrade(self);
        Arc::new(move || {
            if let Some(orch) = weak.upgrade() {
                let connections = orch.snapshot().connections;
                let _ = orch
                    .state_tx
                    .send(json!({ "resource": "connections", "data": connections }));
            }
        })
    }

    fn spawn_event_listener(
        self: &Arc<Self>,
        bot_id: i64,
        session: &Arc<dyn ProtocolSession>,
    ) -> AbortHandle {
        let orch_weak = Arc::downgrade(self);
        let mut rx = session.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let Some(orch) = orch_weak.upgrade() else {
                            break;
                        };
                        match ev {
                            DomainEvent::Online { .. } => {
                                if let Some(b) = orch.bots.get(&bot_id) {
                                    b.clear_last_error();
                                }
                                orch.broadcast_state();
                            }
                            DomainEvent::Offline { reason, .. } => {
                                if let Some(b) = orch.bots.get(&bot_id)
                                    && reason != "manual disconnect"
                                    && reason != "manual shutdown"
                                {
                                    tracing::warn!(
                                        bot_id,
                                        protocol = %b.protocol,
                                        reason = %reason,
                                        "Bot session went offline"
                                    );
                                    b.set_last_error(reason);
                                }
                                orch.broadcast_state();
                            }
                            _ => {}
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        })
        .abort_handle()
    }

    fn load_gateway_config(&self, bot_id: i64) -> OneBotConfig {
        self.repo
            .load_gateway_cfg(bot_id)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    async fn build_managed_bot(
        self: &Arc<Self>,
        rec: PersistedAccount,
        session: Arc<dyn ProtocolSession>,
        store: Arc<dyn MessageStorePort>,
        ob_cfg: OneBotConfig,
    ) -> Arc<ManagedBot> {
        let bot_id = rec.bot_id;
        let onebot = OneBotRuntime::with_status_notifier(
            Arc::clone(&session),
            Arc::clone(&store),
            ob_cfg.clone(),
            self.debug_tx.clone(),
            self.adapter_notifier(),
        );
        let apply_errors = onebot.apply_config(ob_cfg).await;
        if !apply_errors.is_empty() {
            tracing::warn!(
                bot_id = %bot_id,
                errors = ?apply_errors,
                "OneBot gateway adapter errors while mounting account"
            );
        }

        let event_abort = self.spawn_event_listener(bot_id, &session);
        Arc::new(ManagedBot {
            bot_id,
            protocol: rec.protocol,
            auto_connect: AtomicBool::new(rec.auto_connect),
            settings: rec.settings,
            session,
            onebot,
            store,
            last_error: StdRwLock::new(None),
            event_abort,
        })
    }

    async fn mount_record(
        self: &Arc<Self>,
        rec: PersistedAccount,
    ) -> Result<Arc<ManagedBot>, String> {
        let bot_id = rec.bot_id;
        let session = self
            .registry
            .create_session(
                &rec.protocol,
                bot_id,
                rec.nickname.clone(),
                rec.settings.clone(),
            )
            .map_err(|e| e.to_string())?;

        let store = self.repo.open_store(bot_id).map_err(|e| e.to_string())?;
        let ob_cfg = self.load_gateway_config(bot_id);
        let managed = self.build_managed_bot(rec, session, store, ob_cfg).await;
        self.bots.insert(bot_id, Arc::clone(&managed));
        Ok(managed)
    }

    async fn restore_saved(self: &Arc<Self>) {
        let _guard = self.lifecycle_lock.lock().await;
        let Ok(records) = self.repo.load_accounts() else {
            return;
        };
        for rec in records {
            self.auto_id_seq
                .fetch_max(rec.bot_id.saturating_add(1), Ordering::SeqCst);
            if self.bots.contains_key(&rec.bot_id) {
                continue;
            }
            match self.mount_record(rec.clone()).await {
                Ok(managed) => {
                    if rec.auto_connect
                        && let Err(e) = managed.session.set_online(true).await
                    {
                        managed.set_last_error(e.to_string());
                    }
                    tracing::info!(bot_id = %rec.bot_id, protocol = %rec.protocol, "Restored bot instance");
                }
                Err(e) => {
                    tracing::warn!(bot_id = %rec.bot_id, "Failed to restore account: {}", e);
                }
            }
        }
        self.broadcast_state();
    }

    async fn create_bot(
        self: &Arc<Self>,
        cmd: CreateAccountCommand,
    ) -> Result<AccountSummary, String> {
        let _guard = self.lifecycle_lock.lock().await;
        let protocol_id = cmd.protocol.trim().to_ascii_lowercase();
        let spec = self
            .registry
            .get_spec(&protocol_id)
            .ok_or_else(|| format!("不支持的南向协议 `{protocol_id}`"))?;

        let bot_id = if let Some(explicit_id) = cmd.bot_id.filter(|&id| id > 0) {
            self.auto_id_seq
                .fetch_max(explicit_id.saturating_add(1), Ordering::SeqCst);
            if self.bots.contains_key(&explicit_id) {
                return Err(format!("机器人实例 ID {explicit_id} 已存在"));
            }
            explicit_id
        } else {
            let mut candidate = self.auto_id_seq.fetch_add(1, Ordering::SeqCst);
            while self.bots.contains_key(&candidate) {
                candidate = self.auto_id_seq.fetch_add(1, Ordering::SeqCst);
            }
            candidate
        };

        let nickname = cmd
            .nickname
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("{}-{}", spec.id.to_uppercase(), bot_id % 1000));

        let persisted = PersistedAccount {
            bot_id,
            nickname,
            protocol: protocol_id,
            auto_connect: cmd.auto_connect,
            settings: PersistedAccount::merge_settings(&json!({}), cmd.settings),
        };

        let managed = self.mount_record(persisted.clone()).await?;
        if let Err(e) = self.repo.save_account(&persisted) {
            self.bots.remove(&bot_id);
            Self::teardown_bot(managed).await;
            return Err(e.to_string());
        }

        if cmd.auto_connect
            && let Err(e) = managed.session.set_online(true).await
        {
            managed.set_last_error(e.to_string());
        }

        self.broadcast_state();
        Ok(self.summarize_bot(&managed))
    }

    async fn update_bot(
        self: &Arc<Self>,
        cmd: UpdateAccountCommand,
    ) -> Result<AccountSummary, String> {
        let _guard = self.lifecycle_lock.lock().await;
        let bot_id = cmd.bot_id;
        let old_bot = self.find_bot(bot_id)?;
        let old_state = old_bot.session.state();
        let old_nick = old_state.nickname;
        let was_online = old_state.online;
        let old_auto = old_bot.auto_connect.load(Ordering::SeqCst);
        let old_settings = old_bot.settings.clone();

        let nickname = cmd
            .nickname
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| old_nick.clone());
        let auto_connect = cmd.auto_connect.unwrap_or(old_auto);

        let mut merged_settings = match cmd.settings {
            Some(incoming) => PersistedAccount::merge_settings(&old_settings, incoming),
            None => old_settings.clone(),
        };
        if cmd.clear_sign_server_token
            && let Some(map) = merged_settings.as_object_mut()
        {
            map.remove("signServerToken");
            map.remove("sign_server_token");
        }

        let persisted = PersistedAccount {
            bot_id,
            nickname: nickname.clone(),
            protocol: old_bot.protocol.clone(),
            auto_connect,
            settings: merged_settings,
        };

        let needs_session_rebuild =
            persisted.settings != old_settings || persisted.nickname != old_nick;

        if !needs_session_rebuild {
            self.repo
                .save_account(&persisted)
                .map_err(|e| e.to_string())?;
            old_bot.auto_connect.store(auto_connect, Ordering::SeqCst);
            self.broadcast_state();
            return Ok(self.summarize_bot(&old_bot));
        }

        let new_session = self
            .registry
            .create_session(
                &persisted.protocol,
                bot_id,
                persisted.nickname.clone(),
                persisted.settings.clone(),
            )
            .map_err(|e| e.to_string())?;

        self.repo
            .save_account(&persisted)
            .map_err(|e| e.to_string())?;

        let (_, removed_old) = self
            .bots
            .remove(&bot_id)
            .expect("bot existed under lifecycle_lock");
        let ob_cfg = removed_old.onebot.get_config().await;
        let store = Arc::clone(&removed_old.store);
        Self::teardown_bot(removed_old).await;

        let managed = self
            .build_managed_bot(persisted, new_session, store, ob_cfg)
            .await;
        self.bots.insert(bot_id, Arc::clone(&managed));

        if was_online && let Err(e) = managed.session.set_online(true).await {
            managed.set_last_error(e.to_string());
        }

        self.broadcast_state();
        Ok(self.summarize_bot(&managed))
    }

    async fn mount_auth(
        self: &Arc<Self>,
        bot_id: i64,
        nickname: String,
        protocol: String,
        auto_connect: bool,
        settings: Value,
        session: Arc<dyn ProtocolSession>,
    ) -> Result<AccountSummary, String> {
        if bot_id <= 0 {
            let _ = session.set_online(false).await;
            return Err("无效机器人实例 ID".to_string());
        }

        let _guard = self.lifecycle_lock.lock().await;
        self.auto_id_seq
            .fetch_max(bot_id.saturating_add(1), Ordering::SeqCst);

        let protocol_id = protocol.trim().to_ascii_lowercase();
        let resolved_nickname = if !nickname.trim().is_empty() {
            nickname.trim().to_string()
        } else {
            let sess_nick = session.state().nickname;
            if !sess_nick.trim().is_empty() {
                sess_nick
            } else {
                format!("{}-{}", protocol_id.to_uppercase(), bot_id % 1000)
            }
        };

        let existing_settings = self
            .bots
            .get(&bot_id)
            .map(|e| e.value().settings.clone())
            .unwrap_or_else(|| json!({}));
        let persisted = PersistedAccount {
            bot_id,
            nickname: resolved_nickname,
            protocol: protocol_id,
            auto_connect,
            settings: PersistedAccount::merge_settings(&existing_settings, settings),
        };

        let (store, ob_cfg) = if self.bots.contains_key(&bot_id) {
            if let Err(e) = self.repo.save_account(&persisted) {
                let _ = session.set_online(false).await;
                return Err(e.to_string());
            }
            let (_, old_bot) = self
                .bots
                .remove(&bot_id)
                .expect("bot existed under lifecycle_lock");
            let cfg = old_bot.onebot.get_config().await;
            let st = Arc::clone(&old_bot.store);
            Self::teardown_bot(old_bot).await;
            (st, cfg)
        } else {
            let st = match self.repo.open_store(bot_id) {
                Ok(s) => s,
                Err(e) => {
                    let _ = session.set_online(false).await;
                    return Err(e.to_string());
                }
            };
            if let Err(e) = self.repo.save_account(&persisted) {
                let _ = session.set_online(false).await;
                return Err(e.to_string());
            }
            (st, self.load_gateway_config(bot_id))
        };

        let managed = self
            .build_managed_bot(persisted, session, store, ob_cfg)
            .await;
        self.bots.insert(bot_id, Arc::clone(&managed));
        self.broadcast_state();
        Ok(self.summarize_bot(&managed))
    }

    async fn set_bot_online(&self, bot_id: i64, online: bool) -> Result<(), String> {
        let bot = self.find_bot(bot_id)?;
        match bot.session.set_online(online).await {
            Ok(()) => {
                if online {
                    bot.clear_last_error();
                }
                self.broadcast_state();
                Ok(())
            }
            Err(e) => {
                let msg = e.to_string();
                if online {
                    bot.set_last_error(msg.clone());
                }
                self.broadcast_state();
                Err(msg)
            }
        }
    }

    async fn teardown_bot(bot: Arc<ManagedBot>) {
        bot.event_abort.abort();
        bot.onebot.shutdown().await;
        let _ = bot.session.set_online(false).await;
    }

    async fn remove_bot(self: &Arc<Self>, bot_id: i64) -> Result<(), String> {
        let _guard = self.lifecycle_lock.lock().await;
        let (_, bot) = self
            .bots
            .remove(&bot_id)
            .ok_or_else(|| format!("实例 {bot_id} 不存在"))?;
        let snapshot = PersistedAccount {
            bot_id,
            nickname: bot.session.state().nickname,
            protocol: bot.protocol.clone(),
            auto_connect: bot.auto_connect.load(Ordering::SeqCst),
            settings: bot.settings.clone(),
        };
        Self::teardown_bot(bot).await;

        if let Err(e) = self.repo.delete_account(bot_id) {
            if self
                .repo
                .load_accounts()
                .ok()
                .is_some_and(|list| list.iter().any(|a| a.bot_id == bot_id))
                && let Ok(restored) = self.mount_record(snapshot.clone()).await
            {
                if snapshot.auto_connect
                    && let Err(conn_err) = restored.session.set_online(true).await
                {
                    restored.set_last_error(conn_err.to_string());
                }
                self.broadcast_state();
            }
            return Err(e.to_string());
        }

        self.broadcast_state();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex as StdMutex};
    use std::time::Duration;

    use async_trait::async_trait;
    use serde_json::{Value, json};
    use tokio::net::TcpListener;
    use tokio::sync::broadcast;
    use xbot_domain::{
        AccountRepository, AccountStorageStats, CmdResult, DomainError, DomainEvent, DomainResult,
        MessageReceipt, MessageStorePort, MsgLookup, PersistedAccount, ProtoSpec, ProtocolFactory,
        ProtocolSession, SessionCmd, SessionState, StoreQuery, StoreRead, StoreWrite,
        StoredMessage,
    };

    use super::{
        BotOrchestrator, CreateAccountCommand, GatewayOp, LifecycleCmd, UpdateAccountCommand,
    };
    use crate::registry::ProtocolRegistry;

    struct MockMessageStore;

    impl MessageStorePort for MockMessageStore {
        fn write(&self, _item: StoreWrite) -> DomainResult<()> {
            Ok(())
        }
        fn find_msg(&self, _lookup: MsgLookup) -> DomainResult<Option<StoredMessage>> {
            Ok(None)
        }
        fn read(&self, query: StoreQuery) -> DomainResult<StoreRead> {
            match query {
                StoreQuery::History { .. } => Ok(StoreRead::History(Vec::new())),
                StoreQuery::Media { .. } => Ok(StoreRead::Media(None)),
                StoreQuery::Reactions { .. } => Ok(StoreRead::Reactions(Vec::new())),
                StoreQuery::Stats => Ok(StoreRead::Stats(AccountStorageStats::default())),
            }
        }
        fn cleanup(&self, _category: &str) -> DomainResult<()> {
            Ok(())
        }
    }

    struct MockAccountRepo {
        accounts: StdMutex<Vec<PersistedAccount>>,
        gateway_configs: StdMutex<HashMap<i64, Value>>,
        stores: StdMutex<HashMap<i64, Arc<dyn MessageStorePort>>>,
        fail_save: AtomicBool,
        fail_delete: AtomicBool,
        delete_calls: AtomicUsize,
        store_strong_count_on_delete: AtomicUsize,
    }

    impl MockAccountRepo {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                accounts: StdMutex::new(Vec::new()),
                gateway_configs: StdMutex::new(HashMap::new()),
                stores: StdMutex::new(HashMap::new()),
                fail_save: AtomicBool::new(false),
                fail_delete: AtomicBool::new(false),
                delete_calls: AtomicUsize::new(0),
                store_strong_count_on_delete: AtomicUsize::new(0),
            })
        }
    }

    impl AccountRepository for MockAccountRepo {
        fn load_accounts(&self) -> DomainResult<Vec<PersistedAccount>> {
            Ok(self.accounts.lock().unwrap().clone())
        }

        fn save_account(&self, account: &PersistedAccount) -> DomainResult<()> {
            if self.fail_save.load(Ordering::SeqCst) {
                return Err(DomainError::Storage("simulated save failure".into()));
            }
            let mut list = self.accounts.lock().unwrap();
            list.retain(|a| a.bot_id != account.bot_id);
            list.push(account.clone());
            Ok(())
        }

        fn delete_account(&self, bot_id: i64) -> DomainResult<()> {
            self.delete_calls.fetch_add(1, Ordering::SeqCst);
            if let Some(st) = self.stores.lock().unwrap().get(&bot_id) {
                self.store_strong_count_on_delete
                    .store(Arc::strong_count(st), Ordering::SeqCst);
            }
            if self.fail_delete.load(Ordering::SeqCst) {
                return Err(DomainError::Storage("simulated delete failure".into()));
            }
            self.accounts.lock().unwrap().retain(|a| a.bot_id != bot_id);
            self.stores.lock().unwrap().remove(&bot_id);
            Ok(())
        }

        fn load_gateway_cfg(&self, bot_id: i64) -> DomainResult<Option<Value>> {
            Ok(self.gateway_configs.lock().unwrap().get(&bot_id).cloned())
        }

        fn save_gateway_cfg(&self, bot_id: i64, config: &Value) -> DomainResult<()> {
            self.gateway_configs
                .lock()
                .unwrap()
                .insert(bot_id, config.clone());
            Ok(())
        }

        fn open_store(&self, bot_id: i64) -> DomainResult<Arc<dyn MessageStorePort>> {
            let store: Arc<dyn MessageStorePort> = Arc::new(MockMessageStore);
            self.stores
                .lock()
                .unwrap()
                .insert(bot_id, Arc::clone(&store));
            Ok(store)
        }
    }

    struct SmallBufferSession {
        bot_id: i64,
        nickname: String,
        online: AtomicBool,
        event_tx: broadcast::Sender<DomainEvent>,
    }

    #[async_trait]
    impl ProtocolSession for SmallBufferSession {
        fn state(&self) -> SessionState {
            SessionState {
                protocol: "mock",
                bot_id: self.bot_id,
                nickname: self.nickname.clone(),
                online: self.online.load(Ordering::SeqCst),
                uptime_secs: 0,
                avatar_url: None,
            }
        }

        async fn set_online(&self, online: bool) -> DomainResult<()> {
            self.online.store(online, Ordering::SeqCst);
            if online {
                let _ = self.event_tx.send(DomainEvent::Online {
                    bot_id: self.bot_id,
                    nickname: self.nickname.clone(),
                });
            } else {
                let _ = self.event_tx.send(DomainEvent::Offline {
                    bot_id: self.bot_id,
                    reason: "test disconnect".into(),
                });
            }
            Ok(())
        }

        fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
            self.event_tx.subscribe()
        }

        fn emit(&self, event: DomainEvent) {
            let _ = self.event_tx.send(event);
        }

        async fn execute(&self, _cmd: SessionCmd) -> DomainResult<CmdResult> {
            Ok(CmdResult::Receipt(MessageReceipt {
                sequence: 1,
                client_sequence: 1,
                random: 1,
                timestamp: 1_730_000_000,
            }))
        }
    }

    struct SmallBufferFactory;

    impl ProtocolFactory for SmallBufferFactory {
        fn spec(&self) -> ProtoSpec {
            ProtoSpec {
                id: "mock",
                display_name: "Mock Protocol",
                summary: "Small broadcast channel test protocol",
                implemented: true,
                badge: "test",
                fields: vec![],
            }
        }

        fn create_session(
            &self,
            bot_id: i64,
            nickname: String,
            _settings: Value,
        ) -> DomainResult<Arc<dyn ProtocolSession>> {
            let (event_tx, _) = broadcast::channel(4);
            Ok(Arc::new(SmallBufferSession {
                bot_id,
                nickname,
                online: AtomicBool::new(false),
                event_tx,
            }))
        }
    }

    fn setup_orchestrator() -> (Arc<MockAccountRepo>, Arc<BotOrchestrator>) {
        let repo = MockAccountRepo::new();
        let registry = ProtocolRegistry::new();
        registry.register(SmallBufferFactory);
        let orch = BotOrchestrator::new(repo.clone(), registry);
        (repo, orch)
    }

    async fn wait_for_account_status(
        rx: &mut broadcast::Receiver<Value>,
        bot_id: &str,
        expected_status: &str,
    ) {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(msg) = rx.recv().await
                    && msg["resource"] == "accounts"
                    && let Some(arr) = msg["data"].as_array()
                    && arr
                        .iter()
                        .any(|a| a["botId"] == bot_id && a["status"] == expected_status)
                {
                    break;
                }
            }
        })
        .await
        .expect("timed out waiting for account status update");
    }

    #[tokio::test]
    async fn test_orchestrator_event_listener_survives_broadcast_lagged() {
        let (_repo, orch) = setup_orchestrator();
        let created = orch
            .manage(LifecycleCmd::Create(CreateAccountCommand {
                protocol: "mock".into(),
                bot_id: Some(80001),
                nickname: Some("BurstBot".into()),
                auto_connect: true,
                settings: json!({}),
            }))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(created.status, "online");

        let (mut state_rx, _) = orch.streams();
        let bot = orch.find_bot(80001).unwrap();

        for i in 0..32 {
            bot.session.emit(DomainEvent::PokeNotice {
                group_id: Some(888_001),
                sender_id: 20001,
                target_id: 80001,
                action: format!("poke-{i}"),
                suffix: String::new(),
                time: 1_730_000_000,
            });
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
        while state_rx.try_recv().is_ok() {}

        bot.session.set_online(false).await.unwrap();
        wait_for_account_status(&mut state_rx, "80001", "error").await;

        bot.session.set_online(true).await.unwrap();
        wait_for_account_status(&mut state_rx, "80001", "online").await;

        orch.manage(LifecycleCmd::ShutdownAll).await.unwrap();
    }

    #[tokio::test]
    async fn test_create_account_manual_bot_id_bumps_auto_id_seq_and_blocks_duplicate() {
        let (_repo, orch) = setup_orchestrator();

        let manual = orch
            .manage(LifecycleCmd::Create(CreateAccountCommand {
                protocol: "mock".into(),
                bot_id: Some(200_000_100),
                nickname: None,
                auto_connect: false,
                settings: json!({}),
            }))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(manual.bot_id, "200000100");

        let auto_assigned = orch
            .manage(LifecycleCmd::Create(CreateAccountCommand {
                protocol: "mock".into(),
                bot_id: None,
                nickname: None,
                auto_connect: false,
                settings: json!({}),
            }))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(auto_assigned.bot_id, "200000101");

        let dup = orch
            .manage(LifecycleCmd::Create(CreateAccountCommand {
                protocol: "mock".into(),
                bot_id: Some(200_000_100),
                nickname: None,
                auto_connect: false,
                settings: json!({}),
            }))
            .await;
        assert!(dup.is_err());

        orch.manage(LifecycleCmd::ShutdownAll).await.unwrap();
    }

    #[tokio::test]
    async fn test_create_account_save_failure_rolls_back_bot_and_bound_port() {
        let (repo, orch) = setup_orchestrator();

        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let free_port = probe.local_addr().unwrap().port();
        drop(probe);

        repo.save_gateway_cfg(
            90001,
            &json!({
                "networks": {
                    "httpServers": [{
                        "name": "rollback-http",
                        "enabled": true,
                        "host": "127.0.0.1",
                        "port": free_port,
                        "path": "/",
                        "enableWebSocket": false,
                        "enableSse": false,
                        "maxPayloadBytes": 1048576,
                        "accessToken": "",
                        "messageFormat": "array",
                        "reportSelfMessage": false
                    }],
                    "httpClients": [],
                    "wsServers": [],
                    "wsClients": []
                }
            }),
        )
        .unwrap();
        repo.fail_save.store(true, Ordering::SeqCst);

        let res = orch
            .manage(LifecycleCmd::Create(CreateAccountCommand {
                protocol: "mock".into(),
                bot_id: Some(90001),
                nickname: Some("RollbackBot".into()),
                auto_connect: true,
                settings: json!({}),
            }))
            .await;
        assert!(res.is_err());
        assert!(orch.snapshot().accounts.is_empty());

        let rebind = TcpListener::bind(("127.0.0.1", free_port)).await;
        assert!(
            rebind.is_ok(),
            "OneBot port {free_port} remained bound after deterministic rollback: {rebind:?}"
        );
    }

    #[tokio::test]
    async fn test_remove_account_unknown_id_error_and_drops_store_before_repo_delete() {
        let (repo, orch) = setup_orchestrator();

        let missing = orch.manage(LifecycleCmd::Remove(404_999)).await;
        assert_eq!(missing.unwrap_err(), "实例 404999 不存在");
        assert_eq!(repo.delete_calls.load(Ordering::SeqCst), 0);

        orch.manage(LifecycleCmd::Create(CreateAccountCommand {
            protocol: "mock".into(),
            bot_id: Some(90002),
            nickname: Some("CleanDropBot".into()),
            auto_connect: true,
            settings: json!({}),
        }))
        .await
        .unwrap();

        orch.manage(LifecycleCmd::Remove(90002)).await.unwrap();
        assert!(orch.find_bot(90002).is_err());
        assert_eq!(repo.delete_calls.load(Ordering::SeqCst), 1);
        assert_eq!(repo.store_strong_count_on_delete.load(Ordering::SeqCst), 1);

        orch.manage(LifecycleCmd::Create(CreateAccountCommand {
            protocol: "mock".into(),
            bot_id: Some(90003),
            nickname: Some("DeleteErrBot".into()),
            auto_connect: false,
            settings: json!({}),
        }))
        .await
        .unwrap();
        repo.fail_delete.store(true, Ordering::SeqCst);
        let del_err = orch.manage(LifecycleCmd::Remove(90003)).await;
        assert!(del_err.is_err());
        assert!(orch.find_bot(90003).is_ok());
    }

    #[tokio::test]
    async fn test_mount_auth_remount_secret_preservation_and_gateway_validation() {
        let (repo, orch) = setup_orchestrator();

        let unknown_gw = orch
            .gateway(
                999_888_777,
                GatewayOp::SetConfig(xbot_onebot::OneBotConfig::default()),
            )
            .await;
        assert!(unknown_gw.is_err());
        assert!(repo.load_gateway_cfg(999_888_777).unwrap().is_none());

        orch.manage(LifecycleCmd::Create(CreateAccountCommand {
            protocol: "mock".into(),
            bot_id: Some(700_000_001),
            nickname: Some("CustomSignBot".into()),
            auto_connect: false,
            settings: json!({
                "subProtocol": "Linux",
                "signServerUrl": "https://sign.example.internal/sec-sign",
                "signServerToken": "secret_bearer_tok_123",
                "deviceName": "XBot-Custom"
            }),
        }))
        .await
        .unwrap();

        let (ev_tx, _) = broadcast::channel(8);
        let sess1: Arc<dyn ProtocolSession> = Arc::new(SmallBufferSession {
            bot_id: 700_000_001,
            nickname: "CustomSignBot".into(),
            online: AtomicBool::new(true),
            event_tx: ev_tx,
        });
        let summary = orch
            .manage(LifecycleCmd::MountAuth {
                bot_id: 700_000_001,
                nickname: "CustomSignBot".into(),
                protocol: "mock".into(),
                auto_connect: true,
                settings: json!({
                    "subProtocol": "Linux",
                    "signServerUrl": "https://sign.example.internal/sec-sign",
                    "signServerToken": "[REDACTED]"
                }),
                session: sess1,
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(summary.settings["signServerToken"], "[REDACTED]");
        let (_, _, raw_saved) = orch.saved_account(700_000_001, "mock").unwrap();
        assert_eq!(raw_saved["signServerToken"], "secret_bearer_tok_123");

        orch.manage(LifecycleCmd::ShutdownAll).await.unwrap();
    }

    #[tokio::test]
    async fn test_reverse_ws_adapter_pushes_live_connection_status_events() {
        let (_repo, orch) = setup_orchestrator();
        orch.manage(LifecycleCmd::Create(CreateAccountCommand {
            protocol: "mock".into(),
            bot_id: Some(80011),
            nickname: Some("WsLiveBot".into()),
            auto_connect: true,
            settings: json!({}),
        }))
        .await
        .unwrap();

        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = probe.local_addr().unwrap().port();
        drop(probe);
        let (mut state_rx, _) = orch.streams();

        let mut cfg = xbot_onebot::OneBotConfig::default();
        cfg.networks.ws_clients.push(xbot_onebot::WsClientConfig {
            name: "rev-live".into(),
            enabled: true,
            url: format!("ws://127.0.0.1:{closed_port}/ws"),
            role: xbot_onebot::WsRole::Api,
            reconnect_interval_ms: 1_000,
            max_payload_bytes: 1024 * 1024,
            access_token: String::new(),
            message_format: xbot_onebot::MessageFormat::Array,
            report_self_message: false,
        });
        orch.gateway(80011, GatewayOp::SetConfig(cfg))
            .await
            .unwrap();

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(msg) = state_rx.recv().await
                    && msg["resource"] == "connections"
                    && msg["data"]
                        .as_array()
                        .is_some_and(|arr| arr.iter().any(|c| c["adapters"][0]["status"] == "down"))
                {
                    break;
                }
            }
        })
        .await
        .expect("SSE stream should receive live `down` transition when WS connect fails");

        orch.manage(LifecycleCmd::ShutdownAll).await.unwrap();
    }

    #[tokio::test]
    async fn test_update_single_account_in_place_and_rebuild_without_affecting_peers() {
        let (_repo, orch) = setup_orchestrator();

        orch.manage(LifecycleCmd::Create(CreateAccountCommand {
            protocol: "mock".into(),
            bot_id: Some(81001),
            nickname: Some("BotOne".into()),
            auto_connect: true,
            settings: json!({
                "signServerUrl": "https://sign-a.internal/api/sign",
                "signServerToken": "secret_a"
            }),
        }))
        .await
        .unwrap();

        orch.manage(LifecycleCmd::Create(CreateAccountCommand {
            protocol: "mock".into(),
            bot_id: Some(81002),
            nickname: Some("BotTwo".into()),
            auto_connect: true,
            settings: json!({}),
        }))
        .await
        .unwrap();

        let bot1_before = orch.find_bot(81001).unwrap();
        let bot2_before = orch.find_bot(81002).unwrap();

        // 1. Updating ONLY auto_connect updates in-place without rebuilding bot1 or touching bot2
        let updated1 = orch
            .manage(LifecycleCmd::Update(UpdateAccountCommand {
                bot_id: 81001,
                nickname: None,
                auto_connect: Some(false),
                settings: None,
                clear_sign_server_token: false,
            }))
            .await
            .unwrap()
            .unwrap();
        assert!(!updated1.auto_connect);
        assert_eq!(updated1.status, "online");
        assert!(Arc::ptr_eq(&bot1_before, &orch.find_bot(81001).unwrap()));
        assert!(Arc::ptr_eq(&bot2_before, &orch.find_bot(81002).unwrap()));

        // 2. Updating nickname + clearing signServerUrl to follow global rebuilds ONLY bot1 & clears old token
        let updated2 = orch
            .manage(LifecycleCmd::Update(UpdateAccountCommand {
                bot_id: 81001,
                nickname: Some("BotOneRenamed".into()),
                auto_connect: Some(true),
                settings: Some(json!({ "signServerUrl": "" })),
                clear_sign_server_token: false,
            }))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated2.nickname, "BotOneRenamed");
        assert_eq!(updated2.status, "online");
        assert!(Arc::ptr_eq(&bot2_before, &orch.find_bot(81002).unwrap()));

        let (_, saved_auto, saved_settings) = orch.saved_account(81001, "mock").unwrap();
        assert!(saved_auto);
        assert_eq!(saved_settings["signServerUrl"], "");
        assert!(saved_settings.get("signServerToken").is_none());

        // 3. Explicit clear_sign_server_token removes token even when signServerUrl is unchanged
        orch.manage(LifecycleCmd::Update(UpdateAccountCommand {
            bot_id: 81001,
            nickname: None,
            auto_connect: None,
            settings: Some(json!({ "signServerToken": "temp_tok" })),
            clear_sign_server_token: false,
        }))
        .await
        .unwrap();
        assert_eq!(
            orch.saved_account(81001, "mock").unwrap().2["signServerToken"],
            "temp_tok"
        );
        orch.manage(LifecycleCmd::Update(UpdateAccountCommand {
            bot_id: 81001,
            nickname: None,
            auto_connect: None,
            settings: None,
            clear_sign_server_token: true,
        }))
        .await
        .unwrap();
        assert!(
            orch.saved_account(81001, "mock")
                .unwrap()
                .2
                .get("signServerToken")
                .is_none()
        );

        orch.manage(LifecycleCmd::ShutdownAll).await.unwrap();
    }

    #[tokio::test]
    async fn test_offline_event_records_last_error_and_timestamp_cleared_on_online() {
        let (_repo, orch) = setup_orchestrator();

        orch.manage(LifecycleCmd::Create(CreateAccountCommand {
            protocol: "mock".into(),
            bot_id: Some(82001),
            nickname: Some("KickWatch".into()),
            auto_connect: true,
            settings: json!({}),
        }))
        .await
        .unwrap();

        let bot = orch.find_bot(82001).unwrap();
        bot.session.emit(DomainEvent::Offline {
            bot_id: 82001,
            reason: "下线通知: 你的账号当前登录已失效，请重新登录。".into(),
        });

        let mut recorded = None;
        for _ in 0..20 {
            let snap = orch.snapshot();
            let acc = snap
                .accounts
                .into_iter()
                .find(|a| a.bot_id == "82001")
                .unwrap();
            if acc.last_error.is_some() {
                recorded = Some(acc);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let acc = recorded.expect("offline event must populate last_error");
        assert!(acc.last_error.as_deref().unwrap().contains("登录已失效"));
        assert!(acc.last_error_at.is_some_and(|ts| ts > 1_700_000_000_000));

        bot.session.emit(DomainEvent::Online {
            bot_id: 82001,
            nickname: "KickWatch".into(),
        });
        for _ in 0..20 {
            let snap = orch.snapshot();
            let acc = snap
                .accounts
                .into_iter()
                .find(|a| a.bot_id == "82001")
                .unwrap();
            if acc.last_error.is_none() {
                assert!(acc.last_error_at.is_none());
                orch.manage(LifecycleCmd::ShutdownAll).await.unwrap();
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("online event did not clear last_error / last_error_at");
    }
}
