use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock, broadcast};
use tokio::task::AbortHandle;
use xbot_domain::{
    AccountRepository, DomainEvent, GroupRole, InboundMessage, MessageElement, MessageStorePort,
    PersistedAccount, ProtocolDescriptor, ProtocolSession,
};
use xbot_onebot::{AdapterRuntimeStatus, DebugWireFrame, OneBotConfig, OneBotRuntime};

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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSummary {
    pub bot_id: String,
    pub nickname: String,
    pub protocol: String,
    pub adapters: Vec<AdapterRuntimeStatus>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAccountCommand {
    pub protocol: String,
    pub bot_id: Option<i64>,
    pub nickname: Option<String>,
    #[serde(default = "default_true")]
    pub auto_connect: bool,
    #[serde(default)]
    pub settings: Value,
}

fn default_true() -> bool {
    true
}

pub struct ManagedBot {
    pub bot_id: i64,
    pub protocol: String,
    pub auto_connect: bool,
    pub settings: Value,
    pub session: Arc<dyn ProtocolSession>,
    pub onebot: Arc<OneBotRuntime>,
    pub store: Arc<dyn MessageStorePort>,
    pub last_error: RwLock<Option<String>>,
    event_listener_abort: AbortHandle,
}

pub struct BotOrchestrator {
    repo: Arc<dyn AccountRepository>,
    registry: Arc<ProtocolRegistry>,
    bots: DashMap<i64, Arc<ManagedBot>>,
    state_tx: broadcast::Sender<Value>,
    debug_tx: broadcast::Sender<DebugWireFrame>,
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

    pub fn protocols(&self) -> Vec<ProtocolDescriptor> {
        self.registry.descriptors()
    }

    pub fn subscribe_state(&self) -> broadcast::Receiver<Value> {
        self.state_tx.subscribe()
    }

    pub fn subscribe_debug(&self) -> broadcast::Receiver<DebugWireFrame> {
        self.debug_tx.subscribe()
    }

    pub async fn broadcast_full_state(&self) {
        let accounts = self.accounts_list().await;
        let conns = self.connections_list().await;
        let _ = self
            .state_tx
            .send(json!({ "resource": "accounts", "data": accounts }));
        let _ = self
            .state_tx
            .send(json!({ "resource": "connections", "data": conns }));
    }

    pub async fn restore_saved_accounts(self: &Arc<Self>) {
        let _lifecycle_guard = self.lifecycle_lock.lock().await;
        let Ok(records) = self.repo.load_accounts() else {
            return;
        };
        for rec in records {
            self.auto_id_seq
                .fetch_max(rec.bot_id.saturating_add(1), Ordering::SeqCst);
            if self.bots.contains_key(&rec.bot_id) {
                continue;
            }
            match self.mount_account(rec.clone()).await {
                Ok(managed) => {
                    if rec.auto_connect
                        && let Err(e) = managed.session.connect().await
                    {
                        *managed.last_error.write().await = Some(e.to_string());
                    }
                    tracing::info!(
                        bot_id = %rec.bot_id,
                        protocol = %rec.protocol,
                        "Restored managed bot instance"
                    );
                }
                Err(e) => {
                    tracing::warn!(bot_id = %rec.bot_id, "Failed to restore account: {}", e);
                }
            }
        }
        self.broadcast_full_state().await;
    }

    fn spawn_session_event_listener(
        self: &Arc<Self>,
        bot_id: i64,
        session: &Arc<dyn ProtocolSession>,
    ) -> AbortHandle {
        let orch_weak = Arc::downgrade(self);
        let mut rx = session.subscribe_events();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let Some(orch) = orch_weak.upgrade() else {
                            break;
                        };
                        if matches!(ev, DomainEvent::Online { .. } | DomainEvent::Offline { .. }) {
                            orch.broadcast_full_state().await;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(
                            bot_id = %bot_id,
                            skipped = n,
                            "BotOrchestrator event listener lagged; resyncing state"
                        );
                        let Some(orch) = orch_weak.upgrade() else {
                            break;
                        };
                        orch.broadcast_full_state().await;
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        })
        .abort_handle()
    }

    async fn mount_account(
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

        let store = self
            .repo
            .open_message_store(bot_id)
            .map_err(|e| e.to_string())?;

        let ob_cfg: OneBotConfig = self
            .repo
            .load_gateway_config(bot_id)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        let onebot = OneBotRuntime::new(
            Arc::clone(&session),
            Arc::clone(&store),
            ob_cfg.clone(),
            self.debug_tx.clone(),
        );
        let apply_errors = onebot.apply_config(ob_cfg).await;
        if !apply_errors.is_empty() {
            tracing::warn!(
                bot_id = %bot_id,
                errors = ?apply_errors,
                "OneBot gateway adapter errors while mounting account"
            );
        }

        let event_listener_abort = self.spawn_session_event_listener(bot_id, &session);

        let managed = Arc::new(ManagedBot {
            bot_id,
            protocol: rec.protocol,
            auto_connect: rec.auto_connect,
            settings: rec.settings,
            session: Arc::clone(&session),
            onebot,
            store,
            last_error: RwLock::new(None),
            event_listener_abort,
        });
        self.bots.insert(bot_id, Arc::clone(&managed));

        Ok(managed)
    }

    pub async fn mount_authenticated_session(
        self: &Arc<Self>,
        bot_id: i64,
        nickname: String,
        protocol: String,
        auto_connect: bool,
        settings: Value,
        session: Arc<dyn ProtocolSession>,
    ) -> Result<AccountSummary, String> {
        if bot_id <= 0 {
            let _ = session.disconnect().await;
            return Err("无效机器人实例 ID".to_string());
        }

        let _lifecycle_guard = self.lifecycle_lock.lock().await;
        self.auto_id_seq
            .fetch_max(bot_id.saturating_add(1), Ordering::SeqCst);

        let protocol_id = protocol.trim().to_ascii_lowercase();
        let trimmed_nick = nickname.trim();
        let resolved_nickname = if !trimmed_nick.is_empty() {
            trimmed_nick.to_string()
        } else {
            let sess_nick = session.nickname().await;
            if !sess_nick.trim().is_empty() {
                sess_nick
            } else {
                format!("{}-{}", protocol_id.to_uppercase(), bot_id % 1000)
            }
        };

        let persisted = PersistedAccount {
            bot_id,
            nickname: resolved_nickname,
            protocol: protocol_id,
            auto_connect,
            settings: if settings.is_null() {
                json!({})
            } else {
                settings
            },
        };

        if self.bots.contains_key(&bot_id) {
            if let Err(e) = self.repo.save_account(&persisted) {
                let _ = session.disconnect().await;
                return Err(e.to_string());
            }

            let (_, old_bot) = self
                .bots
                .remove(&bot_id)
                .expect("bot existed under lifecycle_lock");
            let ob_cfg = old_bot.onebot.get_config().await;
            let store = Arc::clone(&old_bot.store);
            Self::teardown_managed_bot(old_bot).await;

            let onebot = OneBotRuntime::new(
                Arc::clone(&session),
                Arc::clone(&store),
                ob_cfg.clone(),
                self.debug_tx.clone(),
            );
            let apply_errors = onebot.apply_config(ob_cfg).await;
            if !apply_errors.is_empty() {
                tracing::warn!(
                    bot_id = %bot_id,
                    errors = ?apply_errors,
                    "OneBot gateway adapter errors while re-mounting authenticated session"
                );
            }

            let event_listener_abort = self.spawn_session_event_listener(bot_id, &session);
            let managed = Arc::new(ManagedBot {
                bot_id,
                protocol: persisted.protocol,
                auto_connect: persisted.auto_connect,
                settings: persisted.settings,
                session,
                onebot,
                store,
                last_error: RwLock::new(None),
                event_listener_abort,
            });
            self.bots.insert(bot_id, Arc::clone(&managed));

            tracing::info!(
                bot_id = %bot_id,
                protocol = %managed.protocol,
                "Re-mounted authenticated session on existing XBot instance"
            );
            self.broadcast_full_state().await;
            return Ok(self.account_summary(&managed).await);
        }

        let store = match self.repo.open_message_store(bot_id) {
            Ok(s) => s,
            Err(e) => {
                let _ = session.disconnect().await;
                return Err(e.to_string());
            }
        };

        let ob_cfg: OneBotConfig = self
            .repo
            .load_gateway_config(bot_id)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        let onebot = OneBotRuntime::new(
            Arc::clone(&session),
            Arc::clone(&store),
            ob_cfg.clone(),
            self.debug_tx.clone(),
        );
        let apply_errors = onebot.apply_config(ob_cfg).await;
        if !apply_errors.is_empty() {
            tracing::warn!(
                bot_id = %bot_id,
                errors = ?apply_errors,
                "OneBot gateway adapter errors while mounting authenticated session"
            );
        }

        let event_listener_abort = self.spawn_session_event_listener(bot_id, &session);
        let managed = Arc::new(ManagedBot {
            bot_id,
            protocol: persisted.protocol.clone(),
            auto_connect: persisted.auto_connect,
            settings: persisted.settings.clone(),
            session,
            onebot,
            store,
            last_error: RwLock::new(None),
            event_listener_abort,
        });

        if let Err(e) = self.repo.save_account(&persisted) {
            Self::teardown_managed_bot(managed).await;
            return Err(e.to_string());
        }

        self.bots.insert(bot_id, Arc::clone(&managed));
        tracing::info!(
            bot_id = %bot_id,
            protocol = %managed.protocol,
            "Mounted new authenticated XBot instance"
        );
        self.broadcast_full_state().await;
        Ok(self.account_summary(&managed).await)
    }

    pub async fn create_account(
        self: &Arc<Self>,
        cmd: CreateAccountCommand,
    ) -> Result<AccountSummary, String> {
        let _lifecycle_guard = self.lifecycle_lock.lock().await;

        let protocol_id = cmd.protocol.trim().to_ascii_lowercase();
        let desc = self
            .registry
            .get_descriptor(&protocol_id)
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
            .unwrap_or_else(|| format!("{}-{}", desc.id.to_uppercase(), bot_id % 1000));

        let persisted = PersistedAccount {
            bot_id,
            nickname,
            protocol: protocol_id,
            auto_connect: cmd.auto_connect,
            settings: if cmd.settings.is_null() {
                json!({})
            } else {
                cmd.settings
            },
        };

        let managed = self.mount_account(persisted.clone()).await?;
        if let Err(e) = self.repo.save_account(&persisted) {
            self.bots.remove(&bot_id);
            Self::teardown_managed_bot(managed).await;
            return Err(e.to_string());
        }

        if cmd.auto_connect
            && let Err(e) = managed.session.connect().await
        {
            *managed.last_error.write().await = Some(e.to_string());
        }

        tracing::info!(
            bot_id = %bot_id,
            protocol = %persisted.protocol,
            "Created XBot instance"
        );
        self.broadcast_full_state().await;
        Ok(self.account_summary(&managed).await)
    }

    pub async fn connect_account(&self, bot_id: i64) -> Result<(), String> {
        let bot = self
            .get_bot(bot_id)
            .ok_or_else(|| format!("实例 {bot_id} 不存在"))?;
        match bot.session.connect().await {
            Ok(()) => {
                *bot.last_error.write().await = None;
                self.broadcast_full_state().await;
                Ok(())
            }
            Err(e) => {
                let msg = e.to_string();
                *bot.last_error.write().await = Some(msg.clone());
                self.broadcast_full_state().await;
                Err(msg)
            }
        }
    }

    pub async fn disconnect_account(&self, bot_id: i64) -> Result<(), String> {
        let bot = self
            .get_bot(bot_id)
            .ok_or_else(|| format!("实例 {bot_id} 不存在"))?;
        bot.session.disconnect().await.map_err(|e| e.to_string())?;
        self.broadcast_full_state().await;
        Ok(())
    }

    async fn teardown_managed_bot(bot: Arc<ManagedBot>) {
        let weak_onebot = Arc::downgrade(&bot.onebot);
        bot.event_listener_abort.abort();
        bot.onebot.shutdown().await;
        let _ = bot.session.disconnect().await;
        drop(bot);

        for _ in 0..100 {
            if weak_onebot.strong_count() == 0 {
                break;
            }
            tokio::task::yield_now().await;
            if weak_onebot.strong_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    pub async fn remove_account(&self, bot_id: i64) -> Result<(), String> {
        let _lifecycle_guard = self.lifecycle_lock.lock().await;
        let (_, bot) = self
            .bots
            .remove(&bot_id)
            .ok_or_else(|| format!("实例 {bot_id} 不存在"))?;
        Self::teardown_managed_bot(bot).await;
        self.repo
            .delete_account(bot_id)
            .map_err(|e| e.to_string())?;
        self.broadcast_full_state().await;
        Ok(())
    }

    pub fn get_bot(&self, bot_id: i64) -> Option<Arc<ManagedBot>> {
        self.bots.get(&bot_id).map(|e| Arc::clone(e.value()))
    }

    pub fn all_bots(&self) -> Vec<Arc<ManagedBot>> {
        let mut list: Vec<Arc<ManagedBot>> =
            self.bots.iter().map(|e| Arc::clone(e.value())).collect();
        list.sort_by_key(|b| b.bot_id);
        list
    }

    async fn account_summary(&self, bot: &ManagedBot) -> AccountSummary {
        let nick = bot.session.nickname().await;
        let last_err = bot.last_error.read().await.clone();
        let desc = self.registry.get_descriptor(&bot.protocol);
        let status = if bot.session.is_online() {
            "online"
        } else if last_err.is_some() {
            "error"
        } else {
            "offline"
        };

        AccountSummary {
            bot_id: bot.bot_id.to_string(),
            nickname: nick,
            status: status.to_string(),
            protocol: bot.protocol.clone(),
            protocol_name: desc
                .as_ref()
                .map(|d| d.display_name.to_string())
                .unwrap_or_else(|| bot.protocol.clone()),
            protocol_implemented: desc.map(|d| d.implemented).unwrap_or(false),
            auto_connect: bot.auto_connect,
            last_error: last_err,
        }
    }

    pub async fn accounts_list(&self) -> Vec<AccountSummary> {
        let mut out = Vec::new();
        for b in self.all_bots() {
            out.push(self.account_summary(&b).await);
        }
        out
    }

    pub async fn connections_list(&self) -> Vec<ConnectionSummary> {
        let mut out = Vec::new();
        for b in self.all_bots() {
            out.push(ConnectionSummary {
                bot_id: b.bot_id.to_string(),
                nickname: b.session.nickname().await,
                protocol: b.protocol.clone(),
                adapters: b.onebot.adapter_statuses(),
            });
        }
        out
    }

    pub async fn update_gateway_config(
        &self,
        bot_id: i64,
        cfg: OneBotConfig,
    ) -> Result<(Vec<String>, Vec<AdapterRuntimeStatus>), String> {
        let val = serde_json::to_value(&cfg).map_err(|e| e.to_string())?;
        self.repo
            .save_gateway_config(bot_id, &val)
            .map_err(|e| e.to_string())?;

        let bot = self
            .get_bot(bot_id)
            .ok_or_else(|| format!("实例 {bot_id} 不存在"))?;
        let errors = bot.onebot.apply_config(cfg).await;
        let statuses = bot.onebot.adapter_statuses();
        self.broadcast_full_state().await;
        Ok((errors, statuses))
    }

    pub fn simulate_inbound_message(
        &self,
        bot_id: i64,
        is_group: bool,
        group_id: Option<i64>,
        sender_id: i64,
        sender_name: Option<String>,
        text: String,
    ) -> Result<(), String> {
        let bot = self
            .get_bot(bot_id)
            .ok_or_else(|| format!("实例 {bot_id} 不存在"))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let seq = rand::random::<u32>() as u64;
        let nick = sender_name
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("User-{sender_id}"));

        bot.session
            .inject_event(DomainEvent::MessageReceived(InboundMessage {
                is_group,
                group_id: if is_group {
                    Some(group_id.unwrap_or(888_001))
                } else {
                    None
                },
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
        Ok(())
    }

    pub async fn shutdown_all(&self) {
        for b in self.all_bots() {
            b.event_listener_abort.abort();
            b.onebot.shutdown().await;
            let _ = b.session.disconnect().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex as StdMutex};
    use std::time::Duration;

    use serde_json::{Value, json};
    use tokio::net::TcpListener;
    use tokio::sync::broadcast;
    use xbot_domain::{
        AccountRepository, AccountStorageStats, DomainError, DomainEvent, DomainResult,
        MediaIndexEntry, MessageElement, MessageReceipt, MessageStorePort, PersistedAccount,
        ProtocolDescriptor, ProtocolFactory, ProtocolSession, ReactionSummary, StoredMessage,
    };

    use super::{BotOrchestrator, CreateAccountCommand};
    use crate::registry::ProtocolRegistry;

    struct MockMessageStore;

    impl MessageStorePort for MockMessageStore {
        fn save_message(&self, _msg: &StoredMessage) -> DomainResult<()> {
            Ok(())
        }
        fn get_message(&self, _message_id: i32) -> DomainResult<Option<StoredMessage>> {
            Ok(None)
        }
        fn find_by_sequence(
            &self,
            _is_group: bool,
            _session_id: i64,
            _sequence: u64,
        ) -> DomainResult<Option<StoredMessage>> {
            Ok(None)
        }
        fn query_history(
            &self,
            _is_group: bool,
            _session_id: i64,
            _count: usize,
            _reverse_order: bool,
        ) -> DomainResult<Vec<Value>> {
            Ok(Vec::new())
        }
        fn save_media(&self, _entry: &MediaIndexEntry) -> DomainResult<()> {
            Ok(())
        }
        fn get_media(
            &self,
            _media_type: &str,
            _file_key: &str,
        ) -> DomainResult<Option<MediaIndexEntry>> {
            Ok(None)
        }
        fn update_reaction(
            &self,
            _group_id: i64,
            _sequence: u64,
            _emoji_id: &str,
            _user_id: i64,
            _is_add: bool,
            _timestamp: i64,
        ) -> DomainResult<()> {
            Ok(())
        }
        fn get_reactions(
            &self,
            _group_id: i64,
            _sequence: u64,
        ) -> DomainResult<Vec<ReactionSummary>> {
            Ok(Vec::new())
        }
        fn storage_stats(&self) -> AccountStorageStats {
            AccountStorageStats::default()
        }
        fn cleanup_category(&self, _category: &str) -> DomainResult<()> {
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
                return Err(DomainError::Storage("simulated save failure".to_string()));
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
                return Err(DomainError::Storage("simulated delete failure".to_string()));
            }
            self.accounts.lock().unwrap().retain(|a| a.bot_id != bot_id);
            self.stores.lock().unwrap().remove(&bot_id);
            Ok(())
        }

        fn load_gateway_config(&self, bot_id: i64) -> DomainResult<Option<Value>> {
            Ok(self.gateway_configs.lock().unwrap().get(&bot_id).cloned())
        }

        fn save_gateway_config(&self, bot_id: i64, config: &Value) -> DomainResult<()> {
            self.gateway_configs
                .lock()
                .unwrap()
                .insert(bot_id, config.clone());
            Ok(())
        }

        fn open_message_store(&self, bot_id: i64) -> DomainResult<Arc<dyn MessageStorePort>> {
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

    impl ProtocolSession for SmallBufferSession {
        fn protocol_id(&self) -> &str {
            "mock"
        }

        fn bot_id(&self) -> i64 {
            self.bot_id
        }

        fn nickname<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = String> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move { self.nickname.clone() })
        }

        fn is_online(&self) -> bool {
            self.online.load(Ordering::SeqCst)
        }

        fn uptime_secs(&self) -> i64 {
            0
        }

        fn connect<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = DomainResult<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move {
                self.online.store(true, Ordering::SeqCst);
                let _ = self.event_tx.send(DomainEvent::Online {
                    bot_id: self.bot_id,
                    nickname: self.nickname.clone(),
                });
                Ok(())
            })
        }

        fn disconnect<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = DomainResult<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move {
                self.online.store(false, Ordering::SeqCst);
                let _ = self.event_tx.send(DomainEvent::Offline {
                    bot_id: self.bot_id,
                    reason: "test disconnect".to_string(),
                });
                Ok(())
            })
        }

        fn subscribe_events(&self) -> broadcast::Receiver<DomainEvent> {
            self.event_tx.subscribe()
        }

        fn inject_event(&self, event: DomainEvent) {
            let _ = self.event_tx.send(event);
        }

        fn send_message<'life0, 'life1, 'async_trait>(
            &'life0 self,
            _group_id: Option<i64>,
            _user_id: Option<i64>,
            _elements: &'life1 [MessageElement],
        ) -> Pin<Box<dyn Future<Output = DomainResult<MessageReceipt>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move {
                Ok(MessageReceipt {
                    sequence: 1,
                    client_sequence: 1,
                    random: 1,
                    timestamp: 1_730_000_000,
                })
            })
        }
    }

    struct SmallBufferFactory;

    impl ProtocolFactory for SmallBufferFactory {
        fn descriptor(&self) -> ProtocolDescriptor {
            ProtocolDescriptor {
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
        .expect("timed out waiting for account status update after Lagged");
    }

    #[tokio::test]
    async fn test_orchestrator_event_listener_survives_broadcast_lagged() {
        let (_repo, orch) = setup_orchestrator();
        let created = orch
            .create_account(CreateAccountCommand {
                protocol: "mock".to_string(),
                bot_id: Some(80001),
                nickname: Some("BurstBot".to_string()),
                auto_connect: true,
                settings: json!({}),
            })
            .await
            .unwrap();
        assert_eq!(created.status, "online");

        let mut state_rx = orch.subscribe_state();
        let bot = orch.get_bot(80001).unwrap();

        // Overflow the 4-slot broadcast channel synchronously to trigger RecvError::Lagged
        for i in 0..32 {
            bot.session.inject_event(DomainEvent::PokeNotice {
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

        // Trigger Offline and Online directly through session events (without orch.disconnect_account)
        bot.session.disconnect().await.unwrap();
        wait_for_account_status(&mut state_rx, "80001", "offline").await;

        bot.session.connect().await.unwrap();
        wait_for_account_status(&mut state_rx, "80001", "online").await;

        orch.shutdown_all().await;
    }

    #[tokio::test]
    async fn test_create_account_manual_bot_id_bumps_auto_id_seq_and_blocks_duplicate() {
        let (_repo, orch) = setup_orchestrator();

        let manual = orch
            .create_account(CreateAccountCommand {
                protocol: "mock".to_string(),
                bot_id: Some(200_000_100),
                nickname: None,
                auto_connect: false,
                settings: json!({}),
            })
            .await
            .unwrap();
        assert_eq!(manual.bot_id, "200000100");

        let auto_assigned = orch
            .create_account(CreateAccountCommand {
                protocol: "mock".to_string(),
                bot_id: None,
                nickname: None,
                auto_connect: false,
                settings: json!({}),
            })
            .await
            .unwrap();
        assert_eq!(auto_assigned.bot_id, "200000101");

        let dup = orch
            .create_account(CreateAccountCommand {
                protocol: "mock".to_string(),
                bot_id: Some(200_000_100),
                nickname: None,
                auto_connect: false,
                settings: json!({}),
            })
            .await;
        assert!(dup.is_err());

        orch.shutdown_all().await;
    }

    #[tokio::test]
    async fn test_create_account_save_failure_rolls_back_bot_and_bound_port() {
        let (repo, orch) = setup_orchestrator();

        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let free_port = probe.local_addr().unwrap().port();
        drop(probe);

        repo.save_gateway_config(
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
            .create_account(CreateAccountCommand {
                protocol: "mock".to_string(),
                bot_id: Some(90001),
                nickname: Some("RollbackBot".to_string()),
                auto_connect: true,
                settings: json!({}),
            })
            .await;
        assert!(res.is_err());
        assert!(orch.get_bot(90001).is_none());
        assert!(orch.all_bots().is_empty());

        // Give the runtime listener abort a moment to release the socket, then confirm port is free
        tokio::time::sleep(Duration::from_millis(25)).await;
        let rebind = TcpListener::bind(("127.0.0.1", free_port)).await;
        assert!(
            rebind.is_ok(),
            "OneBot port {free_port} remained bound after rollback: {rebind:?}"
        );
    }

    #[tokio::test]
    async fn test_remove_account_unknown_id_error_and_drops_store_before_repo_delete() {
        let (repo, orch) = setup_orchestrator();

        let missing = orch.remove_account(404_999).await;
        assert_eq!(missing, Err("实例 404999 不存在".to_string()));
        assert_eq!(repo.delete_calls.load(Ordering::SeqCst), 0);

        orch.create_account(CreateAccountCommand {
            protocol: "mock".to_string(),
            bot_id: Some(90002),
            nickname: Some("CleanDropBot".to_string()),
            auto_connect: true,
            settings: json!({}),
        })
        .await
        .unwrap();

        orch.remove_account(90002).await.unwrap();
        assert!(orch.get_bot(90002).is_none());
        assert_eq!(repo.delete_calls.load(Ordering::SeqCst), 1);
        // Only MockAccountRepo's own map held a reference when delete_account was called
        assert_eq!(repo.store_strong_count_on_delete.load(Ordering::SeqCst), 1);

        // Propagates repo delete_account error cleanly
        orch.create_account(CreateAccountCommand {
            protocol: "mock".to_string(),
            bot_id: Some(90003),
            nickname: Some("DeleteErrBot".to_string()),
            auto_connect: false,
            settings: json!({}),
        })
        .await
        .unwrap();
        repo.fail_delete.store(true, Ordering::SeqCst);
        let del_err = orch.remove_account(90003).await;
        assert!(del_err.is_err());
    }

    #[tokio::test]
    async fn test_mount_authenticated_session_fresh_remount_and_rollback() {
        let (repo, orch) = setup_orchestrator();

        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ob_port = probe.local_addr().unwrap().port();
        drop(probe);

        // 1. Pre-create an offline bot and configure a live OneBot HTTP server on it
        let pre = orch
            .create_account(CreateAccountCommand {
                protocol: "mock".to_string(),
                bot_id: Some(300_000_001),
                nickname: Some("OfflineQQ".to_string()),
                auto_connect: false,
                settings: json!({ "subProtocol": "Linux" }),
            })
            .await
            .unwrap();
        assert_eq!(pre.status, "offline");

        let old_bot = orch.get_bot(300_000_001).unwrap();
        *old_bot.last_error.write().await = Some("expired ticket".to_string());
        let old_store_ptr = Arc::as_ptr(&old_bot.store) as *const () as usize;

        let cfg: xbot_onebot::OneBotConfig = serde_json::from_value(json!({
            "networks": {
                "httpServers": [{
                    "name": "preserve-http",
                    "enabled": true,
                    "host": "127.0.0.1",
                    "port": ob_port,
                    "path": "/",
                    "enableWebSocket": false,
                    "enableSse": false,
                    "maxPayloadBytes": 1048576,
                    "accessToken": "keep_token",
                    "messageFormat": "array",
                    "reportSelfMessage": false
                }],
                "httpClients": [],
                "wsServers": [],
                "wsClients": []
            }
        }))
        .unwrap();
        let (errs, _) = orch.update_gateway_config(300_000_001, cfg).await.unwrap();
        assert!(errs.is_empty());
        drop(old_bot);

        // 2. Re-mount an authenticated online session onto the existing bot_id
        let (ev_tx, _) = broadcast::channel(8);
        let new_session: Arc<dyn ProtocolSession> = Arc::new(SmallBufferSession {
            bot_id: 300_000_001,
            nickname: "ReloginQQ".to_string(),
            online: AtomicBool::new(true),
            event_tx: ev_tx,
        });

        let remounted = orch
            .mount_authenticated_session(
                300_000_001,
                "ReloginQQ".to_string(),
                "mock".to_string(),
                true,
                json!({ "subProtocol": "MacOs" }),
                Arc::clone(&new_session),
            )
            .await
            .unwrap();
        assert_eq!(remounted.bot_id, "300000001");
        assert_eq!(remounted.nickname, "ReloginQQ");
        assert_eq!(remounted.status, "online");
        assert!(remounted.last_error.is_none());

        let updated_bot = orch.get_bot(300_000_001).unwrap();
        let new_store_ptr = Arc::as_ptr(&updated_bot.store) as *const () as usize;
        assert_eq!(old_store_ptr, new_store_ptr);
        let preserved_cfg = updated_bot.onebot.get_config().await;
        assert_eq!(preserved_cfg.networks.http_servers.len(), 1);
        assert_eq!(preserved_cfg.networks.http_servers[0].port, ob_port);
        assert_eq!(
            preserved_cfg.networks.http_servers[0].access_token,
            "keep_token"
        );
        assert!(
            updated_bot
                .onebot
                .adapter_statuses()
                .iter()
                .any(|s| s.name == "preserve-http" && s.status == "ok")
        );

        // 3. Fresh mount on a brand new bot_id bumps auto_id_seq and persists account
        let (ev_tx2, _) = broadcast::channel(8);
        let fresh_session: Arc<dyn ProtocolSession> = Arc::new(SmallBufferSession {
            bot_id: 400_000_010,
            nickname: "FreshQQ".to_string(),
            online: AtomicBool::new(true),
            event_tx: ev_tx2,
        });
        let fresh = orch
            .mount_authenticated_session(
                400_000_010,
                "FreshQQ".to_string(),
                "mock".to_string(),
                true,
                json!({ "subProtocol": "Linux" }),
                fresh_session,
            )
            .await
            .unwrap();
        assert_eq!(fresh.bot_id, "400000010");
        assert_eq!(fresh.status, "online");

        let auto_next = orch
            .create_account(CreateAccountCommand {
                protocol: "mock".to_string(),
                bot_id: None,
                nickname: None,
                auto_connect: false,
                settings: json!({}),
            })
            .await
            .unwrap();
        assert_eq!(auto_next.bot_id, "400000011");

        // 4. Rollback on save_account failure disconnects incoming session and leaves bots clean
        repo.fail_save.store(true, Ordering::SeqCst);
        let (ev_tx3, _) = broadcast::channel(8);
        let fail_sess = Arc::new(SmallBufferSession {
            bot_id: 500_000_001,
            nickname: "FailSaveQQ".to_string(),
            online: AtomicBool::new(true),
            event_tx: ev_tx3,
        });
        let fail_res = orch
            .mount_authenticated_session(
                500_000_001,
                "FailSaveQQ".to_string(),
                "mock".to_string(),
                true,
                json!({}),
                fail_sess.clone(),
            )
            .await;
        assert!(fail_res.is_err());
        assert!(orch.get_bot(500_000_001).is_none());
        assert!(!fail_sess.is_online());

        orch.shutdown_all().await;
    }
}
