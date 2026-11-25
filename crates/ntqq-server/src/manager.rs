use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use base64::Engine;
use dashmap::DashMap;
use ntqq_core::{
    BotConfig, BotContext, BotInfo, BotKeystore, BotRuntimeMode, Protocols, QrCodeState,
};
use ntqq_onebot::{
    AccountStore, AdapterRuntimeStatus, DebugWireFrame, OneBotConfig, OneBotInstance,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub uin: String,
    pub nickname: String,
    pub status: String,
    pub mode: String,
    pub device_name: String,
    pub protocol: String,
    pub auto_login: bool,
    pub has_keystore: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSummary {
    pub uin: String,
    pub nickname: String,
    pub adapters: Vec<AdapterRuntimeStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrLoginSessionSnapshot {
    pub session_id: String,
    pub protocol: String,
    pub state: String,
    pub qr_url: String,
    pub qr_svg: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qr_png_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub struct ManagedAccount {
    pub uin: i64,
    pub bot: Arc<BotContext>,
    pub onebot: Arc<OneBotInstance>,
    pub last_error: tokio::sync::RwLock<Option<String>>,
}

pub struct BotManager {
    data_dir: PathBuf,
    config_dir: PathBuf,
    accounts: DashMap<i64, Arc<ManagedAccount>>,
    qr_sessions: DashMap<String, QrLoginSessionSnapshot>,
    state_tx: broadcast::Sender<Value>,
    debug_tx: broadcast::Sender<DebugWireFrame>,
    sandbox_uin_seq: AtomicI64,
    sign_url: tokio::sync::RwLock<Option<String>>,
}

impl BotManager {
    pub fn new(data_dir: PathBuf, config_dir: PathBuf) -> Arc<Self> {
        let _ = fs::create_dir_all(&data_dir);
        let _ = fs::create_dir_all(&config_dir);
        let (state_tx, _) = broadcast::channel(256);
        let (debug_tx, _) = broadcast::channel(512);

        Arc::new(Self {
            data_dir,
            config_dir,
            accounts: DashMap::new(),
            qr_sessions: DashMap::new(),
            state_tx,
            debug_tx,
            sandbox_uin_seq: AtomicI64::new(100_861_001),
            sign_url: tokio::sync::RwLock::new(None),
        })
    }

    pub async fn set_sign_url(&self, url: Option<String>) {
        let cleaned = url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        *self.sign_url.write().await = cleaned;
    }

    async fn make_bot_config(&self, protocol: Protocols) -> BotConfig {
        BotConfig {
            protocol,
            sign_url: self.sign_url.read().await.clone(),
            ..Default::default()
        }
    }

    pub fn subscribe_state(&self) -> broadcast::Receiver<Value> {
        self.state_tx.subscribe()
    }

    pub fn subscribe_debug(&self) -> broadcast::Receiver<DebugWireFrame> {
        self.debug_tx.subscribe()
    }

    pub async fn broadcast_full_state(&self) {
        let qq_list = self.qq_list().await;
        let accounts = self.accounts_list().await;
        let conns = self.connections_list().await;
        let _ = self
            .state_tx
            .send(json!({ "resource": "qq-list", "data": qq_list }));
        let _ = self
            .state_tx
            .send(json!({ "resource": "accounts", "data": accounts }));
        let _ = self
            .state_tx
            .send(json!({ "resource": "connections", "data": conns }));
    }

    fn onebot_config_path(&self, uin: i64) -> PathBuf {
        self.config_dir.join(format!("onebot_{uin}.json"))
    }

    fn account_data_dir(&self, uin: i64) -> PathBuf {
        self.data_dir.join(uin.to_string())
    }

    fn load_onebot_config(&self, uin: i64) -> OneBotConfig {
        let path = self.onebot_config_path(uin);
        if let Ok(raw) = fs::read_to_string(path)
            && let Ok(cfg) = serde_json::from_str::<OneBotConfig>(&raw)
        {
            return cfg;
        }
        OneBotConfig::default()
    }

    fn save_onebot_config(&self, uin: i64, cfg: &OneBotConfig) -> Result<(), String> {
        let path = self.onebot_config_path(uin);
        let raw = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
        fs::write(&path, raw).map_err(|e| format!("write {}: {e}", path.display()))
    }

    fn save_keystore(&self, uin: i64, ks: &BotKeystore) {
        let dir = self.account_data_dir(uin);
        let _ = fs::create_dir_all(&dir);
        if let Ok(raw) = serde_json::to_string_pretty(ks) {
            let _ = fs::write(dir.join("keystore.json"), raw);
        }
    }

    pub async fn restore_saved_accounts(self: &Arc<Self>) {
        let Ok(entries) = fs::read_dir(&self.data_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let ks_path = entry.path().join("keystore.json");
            if !ks_path.is_file() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&ks_path) else {
                continue;
            };
            let Ok(ks) = serde_json::from_str::<BotKeystore>(&raw) else {
                continue;
            };
            if ks.uin <= 0 {
                continue;
            }
            let uin = ks.uin;
            let cfg = self.make_bot_config(Protocols::Linux).await;
            let bot = BotContext::new(cfg, ks, BotRuntimeMode::Network);
            if let Ok(managed) = self.register_bot_instance(uin, bot).await {
                tracing::info!(uin = %uin, "Loaded saved account keystore (ready to connect)");
                let _ = managed;
            }
        }
    }

    async fn register_bot_instance(
        self: &Arc<Self>,
        uin: i64,
        bot: Arc<BotContext>,
    ) -> Result<Arc<ManagedAccount>, String> {
        let dir = self.account_data_dir(uin);
        let store = Arc::new(
            AccountStore::open_in_dir(&dir).map_err(|e| format!("open account store: {e}"))?,
        );
        let ob_cfg = self.load_onebot_config(uin);
        let onebot = OneBotInstance::new(
            Arc::clone(&bot),
            store,
            ob_cfg.clone(),
            self.debug_tx.clone(),
        );
        let _ = onebot.apply_config(ob_cfg).await;

        let managed = Arc::new(ManagedAccount {
            uin,
            bot: Arc::clone(&bot),
            onebot,
            last_error: tokio::sync::RwLock::new(None),
        });
        self.accounts.insert(uin, Arc::clone(&managed));

        // Watch bot lifecycle events to persist keystore and push state SSE
        let mgr_weak = Arc::downgrade(self);
        let mut rx = bot.subscribe();
        tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                let Some(mgr) = mgr_weak.upgrade() else {
                    break;
                };
                match ev {
                    ntqq_core::BotEvent::KeystoreUpdated => {
                        if let Some(acc) = mgr.accounts.get(&uin) {
                            let ks = acc.bot.keystore.read().await.clone();
                            mgr.save_keystore(uin, &ks);
                        }
                    }
                    ntqq_core::BotEvent::Online { .. } | ntqq_core::BotEvent::Offline { .. } => {
                        mgr.broadcast_full_state().await;
                    }
                    _ => {}
                }
            }
        });

        self.broadcast_full_state().await;
        Ok(managed)
    }

    pub async fn create_sandbox_account(
        self: &Arc<Self>,
        uin_opt: Option<i64>,
        nickname_opt: Option<String>,
    ) -> Result<AccountSummary, String> {
        let uin = uin_opt
            .filter(|&u| u > 0)
            .unwrap_or_else(|| self.sandbox_uin_seq.fetch_add(1, Ordering::Relaxed));
        if self.accounts.contains_key(&uin) {
            return Err(format!("账号 {uin} 已存在"));
        }

        let mut ks = BotKeystore::new_random();
        ks.uin = uin;
        ks.uid = format!("u_sandbox_{uin}");
        ks.info = Some(BotInfo {
            age: 18,
            gender: 1,
            name: nickname_opt
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("SandboxBot-{}", uin % 1000)),
        });

        let bot = BotContext::new(BotConfig::default(), ks, BotRuntimeMode::Sandbox);
        bot.connect().await.map_err(|e| e.to_string())?;
        let managed = self.register_bot_instance(uin, bot).await?;
        tracing::info!(uin = %uin, "Sandbox test bot instance created and online");

        self.account_summary(&managed).await
    }

    pub async fn start_qr_login(
        self: &Arc<Self>,
        protocol_name: &str,
    ) -> Result<QrLoginSessionSnapshot, String> {
        let protocol = match protocol_name.to_ascii_lowercase().as_str() {
            "mac" | "macos" => Protocols::MacOs,
            "win" | "windows" => Protocols::Windows,
            _ => Protocols::Linux,
        };
        let cfg = self.make_bot_config(protocol).await;
        let ks = BotKeystore::new_random();
        let bot = BotContext::new(cfg, ks, BotRuntimeMode::Network);

        let qr_res = bot
            .fetch_qrcode()
            .await
            .map_err(|e| format!("获取 NTQQ 登录二维码失败: {e}"))?;

        if self.qr_sessions.len() >= 16 {
            self.qr_sessions
                .retain(|_, v| v.state == "waiting_scan" || v.state == "scanned");
        }

        let session_id = format!("qr_{}", rand::random::<u32>());
        let png_b64 = if qr_res.qr_png.is_empty() {
            None
        } else {
            Some(base64::engine::general_purpose::STANDARD.encode(&qr_res.qr_png))
        };

        let snap = QrLoginSessionSnapshot {
            session_id: session_id.clone(),
            protocol: format!("{protocol:?}"),
            state: "waiting_scan".to_string(),
            qr_url: qr_res.qr_url,
            qr_svg: qr_res.qr_svg,
            qr_png_base64: png_b64,
            uin: None,
            error: None,
        };
        self.qr_sessions.insert(session_id.clone(), snap.clone());
        let _ = self
            .state_tx
            .send(json!({ "resource": "qrcode", "data": snap }));

        let mgr = Arc::clone(self);
        let sid = session_id.clone();
        tokio::spawn(async move {
            let mut terminated = false;
            for _ in 0..60 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                match bot.query_qrcode_and_finalize().await {
                    Ok(q) => {
                        let new_state = match q.state {
                            QrCodeState::WaitingForScan => "waiting_scan",
                            QrCodeState::WaitingForConfirm => "scanned",
                            QrCodeState::Confirmed => "confirmed",
                            QrCodeState::Expired => "expired",
                            QrCodeState::Canceled => "canceled",
                            _ => "error",
                        };
                        if let Some(mut entry) = mgr.qr_sessions.get_mut(&sid) {
                            entry.state = new_state.to_string();
                            if let Some(u) = q.uin {
                                entry.uin = Some(u.to_string());
                            }
                            let cloned = entry.clone();
                            drop(entry);
                            let _ = mgr
                                .state_tx
                                .send(json!({ "resource": "qrcode", "data": cloned }));
                        }

                        if q.state == QrCodeState::Confirmed {
                            let uin = bot.uin().await;
                            let ks = bot.keystore.read().await.clone();
                            mgr.save_keystore(uin, &ks);
                            let _ = mgr.register_bot_instance(uin, Arc::clone(&bot)).await;
                            terminated = true;
                            break;
                        }
                        if matches!(
                            q.state,
                            QrCodeState::Expired | QrCodeState::Canceled | QrCodeState::Invalid
                        ) {
                            bot.shutdown().await;
                            terminated = true;
                            break;
                        }
                    }
                    Err(e) => {
                        if let Some(mut entry) = mgr.qr_sessions.get_mut(&sid) {
                            entry.state = "error".to_string();
                            entry.error = Some(e.to_string());
                            let cloned = entry.clone();
                            drop(entry);
                            let _ = mgr
                                .state_tx
                                .send(json!({ "resource": "qrcode", "data": cloned }));
                        }
                        bot.shutdown().await;
                        terminated = true;
                        break;
                    }
                }
            }

            if !terminated {
                if let Some(mut entry) = mgr.qr_sessions.get_mut(&sid) {
                    entry.state = "expired".to_string();
                    let cloned = entry.clone();
                    drop(entry);
                    let _ = mgr
                        .state_tx
                        .send(json!({ "resource": "qrcode", "data": cloned }));
                }
                bot.shutdown().await;
            }
        });

        Ok(snap)
    }

    pub fn get_qr_session(&self, session_id: &str) -> Option<QrLoginSessionSnapshot> {
        self.qr_sessions.get(session_id).map(|e| e.clone())
    }

    pub async fn connect_account(&self, uin: i64) -> Result<(), String> {
        let acc = self
            .accounts
            .get(&uin)
            .map(|e| Arc::clone(e.value()))
            .ok_or_else(|| format!("账号 {uin} 不存在"))?;
        match acc.bot.session_or_easy_login().await {
            Ok(()) => {
                *acc.last_error.write().await = None;
                self.broadcast_full_state().await;
                Ok(())
            }
            Err(e) => {
                let msg = e.to_string();
                *acc.last_error.write().await = Some(msg.clone());
                self.broadcast_full_state().await;
                Err(msg)
            }
        }
    }

    pub async fn disconnect_account(&self, uin: i64) -> Result<(), String> {
        let acc = self
            .accounts
            .get(&uin)
            .map(|e| Arc::clone(e.value()))
            .ok_or_else(|| format!("账号 {uin} 不存在"))?;
        acc.bot.shutdown().await;
        self.broadcast_full_state().await;
        Ok(())
    }

    pub async fn remove_account(&self, uin: i64) -> Result<(), String> {
        if let Some((_, acc)) = self.accounts.remove(&uin) {
            acc.onebot.shutdown().await;
            acc.bot.shutdown().await;
        }
        let ks_file = self.account_data_dir(uin).join("keystore.json");
        if ks_file.exists() {
            let _ = fs::remove_file(ks_file);
        }
        self.broadcast_full_state().await;
        Ok(())
    }

    pub fn get_account(&self, uin: i64) -> Option<Arc<ManagedAccount>> {
        self.accounts.get(&uin).map(|e| Arc::clone(e.value()))
    }

    pub fn all_accounts(&self) -> Vec<Arc<ManagedAccount>> {
        let mut list: Vec<Arc<ManagedAccount>> = self
            .accounts
            .iter()
            .map(|e| Arc::clone(e.value()))
            .collect();
        list.sort_by_key(|a| a.uin);
        list
    }

    async fn account_summary(&self, acc: &ManagedAccount) -> Result<AccountSummary, String> {
        let ks = acc.bot.keystore.read().await;
        let nick = ks
            .info
            .as_ref()
            .map(|i| i.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| acc.uin.to_string());
        let has_keystore = ks.has_d2_session() || ks.has_easy_login_token();
        let dev_name = ks.device_name.clone();
        drop(ks);

        let last_err = acc.last_error.read().await.clone();
        let status = if acc.bot.is_online() {
            "online"
        } else if last_err.is_some() {
            "error"
        } else {
            "offline"
        };

        Ok(AccountSummary {
            uin: acc.uin.to_string(),
            nickname: nick,
            status: status.to_string(),
            mode: if acc.bot.mode == BotRuntimeMode::Sandbox {
                "sandbox".to_string()
            } else {
                "ntqq".to_string()
            },
            device_name: dev_name,
            protocol: format!("{:?}", acc.bot.config.protocol),
            auto_login: acc.bot.config.auto_relogin,
            has_keystore,
            last_error: last_err,
        })
    }

    pub async fn qq_list(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for acc in self.all_accounts() {
            let nick = acc.bot.nickname().await;
            out.push(json!({
                "uin": acc.uin.to_string(),
                "nickname": nick,
                "online": acc.bot.is_online(),
            }));
        }
        out
    }

    pub async fn accounts_list(&self) -> Vec<AccountSummary> {
        let mut out = Vec::new();
        for acc in self.all_accounts() {
            if let Ok(s) = self.account_summary(&acc).await {
                out.push(s);
            }
        }
        out
    }

    pub async fn connections_list(&self) -> Vec<ConnectionSummary> {
        let mut out = Vec::new();
        for acc in self.all_accounts() {
            let nick = acc.bot.nickname().await;
            out.push(ConnectionSummary {
                uin: acc.uin.to_string(),
                nickname: nick,
                adapters: acc.onebot.adapter_statuses(),
            });
        }
        out
    }

    pub async fn update_account_config(
        &self,
        uin: i64,
        cfg: OneBotConfig,
    ) -> Result<(Vec<String>, Vec<AdapterRuntimeStatus>), String> {
        self.save_onebot_config(uin, &cfg)?;
        let acc = self
            .get_account(uin)
            .ok_or_else(|| format!("账号 {uin} 不存在"))?;
        let errors = acc.onebot.apply_config(cfg).await;
        let statuses = acc.onebot.adapter_statuses();
        self.broadcast_full_state().await;
        Ok((errors, statuses))
    }

    pub async fn shutdown_all(&self) {
        for acc in self.all_accounts() {
            acc.onebot.shutdown().await;
            acc.bot.shutdown().await;
        }
    }
}
