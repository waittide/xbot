use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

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

        let orch_weak = Arc::downgrade(self);
        let mut rx = session.subscribe_events();
        let event_listener_abort = tokio::spawn(async move {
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
        .abort_handle();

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
            managed.event_listener_abort.abort();
            managed.onebot.shutdown().await;
            let _ = managed.session.disconnect().await;
            drop(managed);
            tokio::task::yield_now().await;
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

    pub async fn remove_account(&self, bot_id: i64) -> Result<(), String> {
        let _lifecycle_guard = self.lifecycle_lock.lock().await;
        let (_, bot) = self
            .bots
            .remove(&bot_id)
            .ok_or_else(|| format!("实例 {bot_id} 不存在"))?;
        bot.onebot.shutdown().await;
        let _ = bot.session.disconnect().await;
        bot.event_listener_abort.abort();
        drop(bot);
        tokio::task::yield_now().await;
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
