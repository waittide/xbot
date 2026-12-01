use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use prost::Message;
use tokio::sync::{Mutex, Notify, RwLock, broadcast, mpsc};
use xbot_domain::{
    DomainEvent, ForwardNode, FriendProfile, GroupMemberProfile, GroupNotice, GroupProfile,
    GroupRole, MessageElement, MessageReceipt, StrangerProfile,
};

use crate::app_info::{BotAppInfo, BotConfig, Protocols};
use crate::auth::{
    AuthDecode, AuthDecoded, AuthEncode, BotKeystore, BotSignProvider, CaptchaTicket,
    DefaultSignProvider, EasyLoginOutcome, NewDevicePollHttpState, NewDeviceQrReq, NtLoginOutcome,
    OutboundFrame, QrCodeFetchResult, QrCodeQueryResult, QrCodeState, SignRequestContext,
    build_sso_heartbeat, fetch_new_device_qr, parse_sso_info_sync, poll_new_device_qr_http,
};
use crate::error::{NtqqError, Result};
use crate::frame::{EncryptType, Proto12Spec, SsoPacket, oidb_cmd};
use crate::highway::{
    HighwaySession, HighwayUploadContext, MediaKind, build_friend_file_send_msg,
    build_group_file_highway_ext, build_group_file_send_oidb, build_group_fs_download_oidb,
    build_group_fs_upload_oidb, build_highway_session_req, build_ntv2_download_by_uuid_oidb,
    build_ntv2_upload_oidb, build_offline_file_highway_ext, build_offline_file_upload_oidb,
    load_media_with_policy, parse_group_file_send_oidb, parse_group_fs_download_url,
    parse_group_fs_upload_oidb, parse_highway_session_rsp, parse_ntv2_download_url,
    parse_offline_file_upload_oidb, upload_chunks_to_highway, upload_ntv2_via_highway,
};
use crate::message::{DecodedPush, decode_common_message, decode_msg_push, pack_elements};
use crate::ops::{
    build_c2c_recall, build_fetch_friends_oidb, build_fetch_group_members_oidb,
    build_fetch_group_notifs_oidb, build_fetch_groups_oidb, build_fetch_stranger_by_uin_oidb,
    build_group_reaction_oidb, build_group_recall, build_handle_friend_req_oidb,
    build_handle_group_notif_oidb, build_kick_member_oidb, build_leave_group_oidb,
    build_long_msg_recv, build_long_msg_send, build_mute_member_oidb, build_pb_send_msg,
    build_send_like_oidb, build_send_nudge_oidb, build_set_group_admin_oidb,
    build_set_group_name_oidb, build_set_member_card_oidb, build_set_special_title_oidb,
    build_whole_mute_oidb, parse_fetch_friends_oidb, parse_fetch_group_members_oidb,
    parse_fetch_group_notifs_oidb, parse_fetch_groups_oidb, parse_fetch_stranger_oidb,
    parse_long_msg_recv, parse_long_msg_send, parse_pb_send_msg,
};
use crate::proto::login::KickNtReq;
use crate::proto::message::{CommonElem, Elem};
use crate::transport::{MSF_HOST_IPV4, MSF_HOST_IPV6, MsfTransport, TransportEvent};

const MAX_FORWARD_CACHE: usize = 1_024;
const MAX_MEDIA_UUID_CACHE: usize = 4_096;
const HIGHWAY_SESSION_TTL: Duration = Duration::from_secs(30 * 60);
const AUTO_RECONNECT_BACKOFF_SECS: [u64; 6] = [2, 5, 10, 20, 30, 60];
const DEFAULT_ALIVE_INTERVAL: Duration = Duration::from_secs(10);
const DEFAULT_SSO_HEARTBEAT_EVERY: u32 = 27; // 27 * 10s = 270s
const MAX_CONSECUTIVE_ALIVE_FAILURES: u32 = 3;
const MAX_CONSECUTIVE_SSO_HB_FAILURES: u32 = 2;
/// Proactively renew D2/A2 via A1 EasyLogin before Tencent's ~2h session risk window.
const DEFAULT_PROACTIVE_RENEW_INTERVAL: Duration = Duration::from_secs(90 * 60);
/// Circuit-breaker cooldown after a KickNT recovery attempt (120 min, prevents relogin storms).
const DEFAULT_KICK_RECOVERY_COOLDOWN_SECS: i64 = 120 * 60;
const DEFAULT_KICK_RECOVERY_DELAY: Duration = Duration::from_secs(2);

fn is_other_device_kick(reason: &str) -> bool {
    let lower = reason.to_ascii_lowercase();
    [
        "另一台",
        "其他设备",
        "其他电脑",
        "别处登录",
        "被迫下线",
        "other device",
        "another device",
    ]
    .iter()
    .any(|kw| reason.contains(kw) || lower.contains(kw))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub struct NtqqClient {
    config: BotConfig,
    app_info: RwLock<BotAppInfo>,
    app_info_synced: AtomicBool,
    app_info_sync_lock: Mutex<()>,
    keystore: RwLock<BotKeystore>,
    sign_provider: Arc<dyn BotSignProvider>,
    http_client: reqwest::Client,
    online: AtomicBool,
    connected_at: AtomicI64,
    transport_lock: Mutex<()>,
    transport: Mutex<Option<Arc<MsfTransport>>>,
    heartbeat_transport: Mutex<Option<Weak<MsfTransport>>>,
    renew_lock: Mutex<()>,
    push_tx: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    data_dir: RwLock<Option<PathBuf>>,
    manual_stop: AtomicBool,
    reconnecting: AtomicBool,
    reconnect_cancel: Notify,
    alive_interval: Duration,
    sso_heartbeat_every: u32,
    proactive_renew_interval: Duration,
    kick_recovery_cooldown_secs: i64,
    kick_recovery_delay: Duration,
    last_kick_recovery_at: AtomicI64,
    event_tx: broadcast::Sender<DomainEvent>,
    uid_by_uin: DashMap<i64, String>,
    uin_by_uid: DashMap<String, i64>,
    friends: DashMap<i64, FriendProfile>,
    groups: DashMap<i64, GroupProfile>,
    group_members: DashMap<(i64, i64), GroupMemberProfile>,
    forward_cache: DashMap<String, Vec<ForwardNode>>,
    media_uuid_by_file: DashMap<String, String>,
    highway_session: Mutex<Option<HighwaySession>>,
}

impl std::fmt::Debug for NtqqClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.fmt_debug(f)
    }
}

impl NtqqClient {
    pub fn new(
        config: BotConfig,
        keystore: BotKeystore,
        event_tx: broadcast::Sender<DomainEvent>,
    ) -> Arc<Self> {
        let app_info = BotAppInfo::for_protocol(config.protocol);
        let sign_provider: Arc<dyn BotSignProvider> =
            Arc::new(DefaultSignProvider::from_config_with_global(
                config.sign_url.as_deref(),
                config.sign_token.as_deref(),
                config.global_sign.clone(),
            ));

        Arc::new(Self {
            config,
            app_info: RwLock::new(app_info),
            app_info_synced: AtomicBool::new(false),
            app_info_sync_lock: Mutex::new(()),
            keystore: RwLock::new(keystore),
            sign_provider,
            http_client: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
            online: AtomicBool::new(false),
            connected_at: AtomicI64::new(0),
            transport_lock: Mutex::new(()),
            transport: Mutex::new(None),
            heartbeat_transport: Mutex::new(None),
            renew_lock: Mutex::new(()),
            push_tx: Mutex::new(None),
            data_dir: RwLock::new(None),
            manual_stop: AtomicBool::new(false),
            reconnecting: AtomicBool::new(false),
            reconnect_cancel: Notify::new(),
            alive_interval: DEFAULT_ALIVE_INTERVAL,
            sso_heartbeat_every: DEFAULT_SSO_HEARTBEAT_EVERY,
            proactive_renew_interval: DEFAULT_PROACTIVE_RENEW_INTERVAL,
            kick_recovery_cooldown_secs: DEFAULT_KICK_RECOVERY_COOLDOWN_SECS,
            kick_recovery_delay: DEFAULT_KICK_RECOVERY_DELAY,
            last_kick_recovery_at: AtomicI64::new(0),
            event_tx,
            uid_by_uin: DashMap::new(),
            uin_by_uid: DashMap::new(),
            friends: DashMap::new(),
            groups: DashMap::new(),
            group_members: DashMap::new(),
            forward_cache: DashMap::new(),
            media_uuid_by_file: DashMap::new(),
            highway_session: Mutex::new(None),
        })
    }

    #[cfg(test)]
    pub fn with_heartbeat_timing(
        config: BotConfig,
        keystore: BotKeystore,
        event_tx: broadcast::Sender<DomainEvent>,
        alive_interval: Duration,
        sso_heartbeat_every: u32,
    ) -> Arc<Self> {
        let app_info = BotAppInfo::for_protocol(config.protocol);
        let sign_provider: Arc<dyn BotSignProvider> =
            Arc::new(DefaultSignProvider::from_config_with_global(
                config.sign_url.as_deref(),
                config.sign_token.as_deref(),
                config.global_sign.clone(),
            ));

        Arc::new(Self {
            config,
            app_info: RwLock::new(app_info),
            app_info_synced: AtomicBool::new(false),
            app_info_sync_lock: Mutex::new(()),
            keystore: RwLock::new(keystore),
            sign_provider,
            http_client: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
            online: AtomicBool::new(false),
            connected_at: AtomicI64::new(0),
            transport_lock: Mutex::new(()),
            transport: Mutex::new(None),
            heartbeat_transport: Mutex::new(None),
            renew_lock: Mutex::new(()),
            push_tx: Mutex::new(None),
            data_dir: RwLock::new(None),
            manual_stop: AtomicBool::new(false),
            reconnecting: AtomicBool::new(false),
            reconnect_cancel: Notify::new(),
            alive_interval,
            sso_heartbeat_every: sso_heartbeat_every.max(1),
            proactive_renew_interval: Duration::ZERO,
            kick_recovery_cooldown_secs: DEFAULT_KICK_RECOVERY_COOLDOWN_SECS,
            kick_recovery_delay: DEFAULT_KICK_RECOVERY_DELAY,
            last_kick_recovery_at: AtomicI64::new(0),
            event_tx,
            uid_by_uin: DashMap::new(),
            uin_by_uid: DashMap::new(),
            friends: DashMap::new(),
            groups: DashMap::new(),
            group_members: DashMap::new(),
            forward_cache: DashMap::new(),
            media_uuid_by_file: DashMap::new(),
            highway_session: Mutex::new(None),
        })
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn with_renewal_timing(
        config: BotConfig,
        keystore: BotKeystore,
        event_tx: broadcast::Sender<DomainEvent>,
        alive_interval: Duration,
        sso_heartbeat_every: u32,
        proactive_renew_interval: Duration,
        kick_recovery_cooldown_secs: i64,
        kick_recovery_delay: Duration,
    ) -> Arc<Self> {
        let app_info = BotAppInfo::for_protocol(config.protocol);
        let sign_provider: Arc<dyn BotSignProvider> =
            Arc::new(DefaultSignProvider::from_config_with_global(
                config.sign_url.as_deref(),
                config.sign_token.as_deref(),
                config.global_sign.clone(),
            ));

        Arc::new(Self {
            config,
            app_info: RwLock::new(app_info),
            app_info_synced: AtomicBool::new(false),
            app_info_sync_lock: Mutex::new(()),
            keystore: RwLock::new(keystore),
            sign_provider,
            http_client: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
            online: AtomicBool::new(false),
            connected_at: AtomicI64::new(0),
            transport_lock: Mutex::new(()),
            transport: Mutex::new(None),
            heartbeat_transport: Mutex::new(None),
            renew_lock: Mutex::new(()),
            push_tx: Mutex::new(None),
            data_dir: RwLock::new(None),
            manual_stop: AtomicBool::new(false),
            reconnecting: AtomicBool::new(false),
            reconnect_cancel: Notify::new(),
            alive_interval,
            sso_heartbeat_every: sso_heartbeat_every.max(1),
            proactive_renew_interval,
            kick_recovery_cooldown_secs,
            kick_recovery_delay,
            last_kick_recovery_at: AtomicI64::new(0),
            event_tx,
            uid_by_uin: DashMap::new(),
            uin_by_uid: DashMap::new(),
            friends: DashMap::new(),
            groups: DashMap::new(),
            group_members: DashMap::new(),
            forward_cache: DashMap::new(),
            media_uuid_by_file: DashMap::new(),
            highway_session: Mutex::new(None),
        })
    }

    fn fmt_debug(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NtqqClient")
            .field("protocol", &self.config.protocol)
            .field("online", &self.is_online())
            .finish()
    }

    pub async fn set_data_dir(&self, dir: &Path) {
        self.manual_stop.store(false, Ordering::SeqCst);
        *self.data_dir.write().await = Some(dir.to_path_buf());
    }

    pub async fn persist_for_account(
        &self,
        data_dir: &Path,
        bot_id: i64,
        uin: i64,
    ) -> Result<Option<String>> {
        self.set_data_dir(data_dir).await;
        let ks = self.keystore.read().await;
        if bot_id != uin {
            ks.save(data_dir, Some(bot_id))?;
        }
        Ok(ks.snapshot().nickname)
    }

    pub async fn profile_nickname(&self) -> Option<String> {
        self.keystore.read().await.snapshot().nickname
    }

    pub async fn fetch_new_device_qr(
        &self,
        base_url: Option<&str>,
        uin: i64,
        dev_auth_token: &str,
        uin_token: &str,
        dev_name: &str,
    ) -> Result<(String, String, String)> {
        let app_os = self.app_info_snapshot().await.os;
        fetch_new_device_qr(
            &self.http_client,
            NewDeviceQrReq {
                base_url,
                uin,
                dev_auth_token,
                uin_token,
                dev_type: &app_os,
                dev_name,
            },
        )
        .await
    }

    pub async fn poll_new_device_qr(
        &self,
        interface_url: &str,
        poll_token: &str,
    ) -> Result<NewDevicePollHttpState> {
        poll_new_device_qr_http(&self.http_client, interface_url, poll_token).await
    }

    async fn allowed_upload_dir(&self) -> Option<PathBuf> {
        self.data_dir
            .read()
            .await
            .as_ref()
            .map(|d| d.join("tmp_uploads"))
    }

    pub async fn app_info_snapshot(&self) -> BotAppInfo {
        self.app_info.read().await.clone()
    }

    pub async fn ensure_app_info_synced(&self) {
        if self.config.protocol != Protocols::Linux || self.app_info_synced.load(Ordering::Acquire)
        {
            return;
        }
        let _guard = self.app_info_sync_lock.lock().await;
        if self.app_info_synced.load(Ordering::Acquire) {
            return;
        }
        if let Some(ovr) = self.sign_provider.fetch_app_info().await {
            let mut info = self.app_info.write().await;
            ovr.apply_to(&mut info);
            self.app_info_synced.store(true, Ordering::Release);
            tracing::info!(
                current_version = %info.current_version,
                app_client_version = info.app_client_version,
                sub_app_id = info.sub_app_id,
                qua = %info.qua,
                "Synced Linux BotAppInfo from SignServer /appinfo"
            );
        } else {
            tracing::warn!(
                "Failed to sync Linux BotAppInfo from SignServer /appinfo; keeping fallback version and will retry on next connect"
            );
        }
    }

    pub fn emit_event(&self, event: DomainEvent) {
        let _ = self.event_tx.send(event);
    }

    pub fn is_online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }

    pub fn uptime_secs(&self) -> i64 {
        if !self.is_online() {
            return 0;
        }
        let started = self.connected_at.load(Ordering::SeqCst);
        if started == 0 {
            return 0;
        }
        (now_secs() - started).max(0)
    }

    pub async fn uin(&self) -> i64 {
        self.keystore.read().await.snapshot().uin
    }

    pub fn register_identity(&self, uin: i64, uid: &str) {
        if uin > 0 && !uid.is_empty() {
            self.uid_by_uin.insert(uin, uid.to_string());
            self.uin_by_uid.insert(uid.to_string(), uin);
        }
    }

    pub fn resolve_uin(&self, uid: &str) -> Option<i64> {
        self.uin_by_uid.get(uid).map(|v| *v)
    }

    pub fn member_role(&self, group_id: i64, user_id: i64) -> GroupRole {
        self.group_members
            .get(&(group_id, user_id))
            .map(|m| m.role)
            .unwrap_or(GroupRole::Member)
    }

    pub async fn resolve_uid(&self, uin: i64) -> Result<String> {
        if let Some(uid) = self.uid_by_uin.get(&uin) {
            return Ok(uid.clone());
        }
        let _ = self.fetch_friends(false).await;
        if let Some(uid) = self.uid_by_uin.get(&uin) {
            return Ok(uid.clone());
        }
        if let Ok(stranger) = self.fetch_stranger_info(uin).await
            && !stranger.uid.is_empty()
        {
            self.register_identity(uin, &stranger.uid);
            return Ok(stranger.uid);
        }
        Err(NtqqError::Other(format!(
            "unable to resolve uid for uin={uin}"
        )))
    }

    pub async fn resolve_group_member_uid(&self, group_id: i64, uin: i64) -> Result<String> {
        if let Some(uid) = self.uid_by_uin.get(&uin) {
            return Ok(uid.clone());
        }
        let _ = self.fetch_group_members(group_id, true).await;
        if let Some(uid) = self.uid_by_uin.get(&uin) {
            return Ok(uid.clone());
        }
        self.resolve_uid(uin).await
    }

    pub async fn connect_transport(self: &Arc<Self>) -> Result<()> {
        let _transport_guard = self.transport_lock.lock().await;
        if self.transport.lock().await.is_some() {
            return Ok(());
        }

        let addr = self
            .config
            .msf_endpoint_override
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(if self.config.use_ipv6_network {
                MSF_HOST_IPV6
            } else {
                MSF_HOST_IPV4
            });

        let (tr, mut ev_rx) = MsfTransport::connect(addr).await?;
        let (msg_push_tx, mut msg_push_rx) = mpsc::channel::<Vec<u8>>(256);

        let mut shut_push = tr.subscribe_shutdown();
        let mut shut_disp = tr.subscribe_shutdown();

        *self.transport.lock().await = Some(Arc::clone(&tr));
        *self.push_tx.lock().await = Some(msg_push_tx);

        // Ordered single-worker queue for inbound MsgPush so media URL resolution never reorders messages
        let ctx_push = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shut_push.recv() => break,
                    maybe_push = msg_push_rx.recv() => {
                        match maybe_push {
                            Some(push_data) => ctx_push.process_msg_push(&push_data).await,
                            None => break,
                        }
                    }
                }
            }
        });

        let ctx_disp = Arc::clone(self);
        let tr_disp = Arc::clone(&tr);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shut_disp.recv() => break,
                    maybe_ev = ev_rx.recv() => {
                        match maybe_ev {
                            Some(TransportEvent::Frame(frame)) => {
                                ctx_disp.handle_inbound_frame(&tr_disp, &frame).await;
                            }
                            Some(TransportEvent::Closed(reason)) => {
                                let is_current = ctx_disp
                                    .transport
                                    .lock()
                                    .await
                                    .as_ref()
                                    .is_some_and(|cur| Arc::ptr_eq(cur, &tr_disp));
                                if is_current {
                                    ctx_disp.handle_disconnect(reason, true).await;
                                }
                                break;
                            }
                            None => break,
                        }
                    }
                }
            }
        });

        Ok(())
    }

    async fn close_transport_only(&self) {
        if let Some(tr) = self.transport.lock().await.take() {
            tr.close();
        }
        *self.heartbeat_transport.lock().await = None;
        *self.push_tx.lock().await = None;
    }

    async fn handle_disconnect(self: &Arc<Self>, reason: &str, allow_auto_reconnect: bool) {
        if let Some(tr) = self.transport.lock().await.take() {
            tr.close();
        }
        *self.heartbeat_transport.lock().await = None;
        let was_online = self.online.swap(false, Ordering::SeqCst);
        self.connected_at.store(0, Ordering::SeqCst);
        *self.push_tx.lock().await = None;
        *self.highway_session.lock().await = None;
        if was_online {
            let bot_id = self.uin().await;
            if reason == "manual disconnect" || reason == "manual shutdown" {
                tracing::info!(uin = bot_id, reason = %reason, "QQ session disconnected");
            } else {
                tracing::warn!(
                    uin = bot_id,
                    reason = %reason,
                    allow_auto_reconnect,
                    "QQ session disconnected unexpectedly"
                );
            }
            self.emit_event(DomainEvent::Offline {
                bot_id,
                reason: reason.to_string(),
            });
            if allow_auto_reconnect
                && self.config.auto_reconnect
                && !self.manual_stop.load(Ordering::SeqCst)
            {
                self.spawn_auto_reconnect();
            }
        }
    }

    fn spawn_auto_reconnect(self: &Arc<Self>) {
        if self
            .reconnecting
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        let client = Arc::clone(self);
        tokio::spawn(async move {
            for (attempt, &delay_secs) in AUTO_RECONNECT_BACKOFF_SECS.iter().enumerate() {
                tokio::select! {
                    _ = client.reconnect_cancel.notified() => break,
                    _ = tokio::time::sleep(Duration::from_secs(delay_secs)) => {}
                }
                if client.manual_stop.load(Ordering::SeqCst) || client.is_online() {
                    break;
                }

                let res = client.try_reconnect_once().await;
                let uin = client.uin().await;
                match res {
                    Ok(()) => {
                        tracing::info!(
                            uin,
                            attempt = attempt + 1,
                            "NTQQ session automatically reconnected"
                        );
                        break;
                    }
                    Err(e) => {
                        tracing::warn!(
                            uin,
                            attempt = attempt + 1,
                            error = %e,
                            "NTQQ auto-reconnect attempt failed"
                        );
                        if client.manual_stop.load(Ordering::SeqCst) {
                            tracing::info!(
                                uin,
                                "Stopping NTQQ auto-reconnect because session requires manual re-login or was stopped"
                            );
                            break;
                        }
                    }
                }
            }
            client.reconnecting.store(false, Ordering::SeqCst);
        });
    }

    async fn try_reconnect_once(self: &Arc<Self>) -> Result<()> {
        if self.config.auto_relogin {
            let dir = self
                .data_dir
                .read()
                .await
                .clone()
                .unwrap_or_else(|| PathBuf::from("data"));
            self.session_or_easy_login(&dir).await
        } else {
            let has_d2 = self.keystore.read().await.snapshot().has_d2;
            if !has_d2 {
                return Err(NtqqError::Auth(
                    "missing D2 session for reconnect with auto_relogin=false".to_string(),
                ));
            }
            self.ensure_app_info_synced().await;
            self.connect_transport().await?;
            if let Err(e) = self.register_online(true).await {
                self.handle_disconnect("D2 reconnect failed", false).await;
                return Err(e);
            }
            Ok(())
        }
    }

    async fn handle_inbound_frame(self: &Arc<Self>, tr: &MsfTransport, frame: &[u8]) {
        let sso = match self.keystore.read().await.unpack_inbound(frame) {
            Ok(p) => p,
            Err(e) => {
                tracing::debug!("failed to unpack inbound SSO frame: {}", e);
                return;
            }
        };

        let Some(sso) = tr.dispatch_packet(sso) else {
            return;
        };

        match sso.command.as_str() {
            "trpc.msg.olpush.OlPushService.MsgPush" => {
                let maybe_tx = self.push_tx.lock().await.clone();
                if let Some(tx) = maybe_tx {
                    let _ = tx.send(sso.data).await;
                } else {
                    let this = Arc::clone(self);
                    let push_data = sso.data;
                    tokio::spawn(async move {
                        this.process_msg_push(&push_data).await;
                    });
                }
            }
            "trpc.qq_new_tech.status_svc.StatusService.KickNT" => {
                let uin = self.uin().await;
                let reason = KickNtReq::decode(sso.data.as_slice())
                    .map(|k| {
                        if k.tips_title.is_empty() {
                            k.tips_info
                        } else {
                            format!("{}: {}", k.tips_title, k.tips_info)
                        }
                    })
                    .unwrap_or_else(|_| "Kicked by server".to_string());
                tracing::warn!(
                    uin,
                    command = %sso.command,
                    ret_code = sso.ret_code,
                    reason = %reason,
                    "QQ kicked offline by server (KickNT)"
                );

                let has_a1 = self.keystore.read().await.has_easy_login_token();
                let other_device = is_other_device_kick(&reason);
                let allow_attempt = self.config.auto_relogin
                    && has_a1
                    && !other_device
                    && !self.manual_stop.load(Ordering::SeqCst)
                    && self.try_arm_kick_recovery();

                if allow_attempt {
                    tracing::warn!(
                        uin,
                        cooldown_secs = self.kick_recovery_cooldown_secs,
                        "Attempting single A1 EasyLogin recovery after KickNT (circuit breaker armed)"
                    );
                    self.close_transport_only().await;
                    self.spawn_kick_recovery(uin, reason);
                } else {
                    if other_device {
                        tracing::info!(
                            uin,
                            "Skipping KickNT auto-recovery because account was kicked by another device"
                        );
                    } else if self.config.auto_relogin && has_a1 {
                        tracing::warn!(
                            uin,
                            cooldown_secs = self.kick_recovery_cooldown_secs,
                            "KickNT recovery circuit breaker is open; requiring manual re-login"
                        );
                    }
                    self.manual_stop.store(true, Ordering::SeqCst);
                    self.reconnect_cancel.notify_waiters();
                    self.handle_disconnect(&reason, false).await;
                }
            }
            _ => {
                let uin = self.uin().await;
                tracing::info!(
                    uin,
                    command = %sso.command,
                    seq = sso.sequence,
                    ret_code = sso.ret_code,
                    data_len = sso.data.len(),
                    "Unhandled inbound QQ SSO push packet"
                );
            }
        }
    }

    async fn process_msg_push(&self, push_data: &[u8]) {
        let decoded = decode_msg_push(
            push_data,
            |uid| self.resolve_uin(uid),
            |gid, uin| self.member_role(gid, uin),
        );
        match decoded {
            Some(DecodedPush::Message(mut boxed)) => {
                self.register_identity(boxed.message.sender_id, &boxed.sender_uid);
                self.register_identity(boxed.message.target_id, &boxed.target_uid);
                for meta in &boxed.media_uuids {
                    if self.media_uuid_by_file.len() >= MAX_MEDIA_UUID_CACHE {
                        self.media_uuid_by_file.clear();
                    }
                    self.media_uuid_by_file
                        .insert(meta.file_name.clone(), meta.file_uuid.clone());
                }
                for el in &mut boxed.message.elements {
                    match el {
                        MessageElement::Image { file, url, .. }
                        | MessageElement::Record { file, url }
                        | MessageElement::Video { file, url }
                            if url.is_empty() =>
                        {
                            if let Some(uuid) = self.media_uuid_by_file.get(file)
                                && let Ok(resolved) = self.resolve_media_url(uuid.value()).await
                            {
                                *url = resolved;
                            }
                        }
                        _ => {}
                    }
                }
                self.emit_event(DomainEvent::MessageReceived(boxed.message));
            }
            Some(DecodedPush::Event(ev)) => {
                self.emit_event(ev);
            }
            None => {}
        }
    }

    async fn send_alive_checked(&self) -> Result<()> {
        let tr = self
            .transport
            .lock()
            .await
            .clone()
            .ok_or_else(|| NtqqError::Closed("not connected".to_string()))?;
        let seq = tr.next_seq();
        let frame = self
            .keystore
            .read()
            .await
            .seal_outbound(self.config.protocol, OutboundFrame::Alive { seq })?;
        tr.request(seq, "Heartbeat.Alive", frame, Duration::from_secs(10))
            .await?;
        Ok(())
    }

    pub async fn send_packet(
        &self,
        command: &str,
        body: Vec<u8>,
        encrypt_type: EncryptType,
    ) -> Result<SsoPacket> {
        let tr = self
            .transport
            .lock()
            .await
            .clone()
            .ok_or_else(|| NtqqError::Closed("TCP transport not connected".to_string()))?;

        let seq = tr.next_seq();
        let snap = self.keystore.read().await.snapshot();
        let (uin, guid) = (snap.uin, snap.guid);
        let app_info = self.app_info_snapshot().await;
        let sec_info = self
            .sign_provider
            .get_sec_sign_with_context(SignRequestContext {
                uin,
                cmd: command,
                seq,
                body: &body,
                guid: &guid,
                qua: &app_info.qua,
            })
            .await?;

        let frame = self.keystore.read().await.seal_outbound(
            self.config.protocol,
            OutboundFrame::Proto12(Proto12Spec {
                app_info: &app_info,
                seq,
                command,
                body: &body,
                sec_info,
                encrypt: encrypt_type,
            }),
        )?;

        tr.request(seq, command, frame, Duration::from_secs(15))
            .await
    }

    pub async fn key_exchange(&self) -> Result<()> {
        let app_info = self.app_info_snapshot().await;
        let req = self.keystore.read().await.encode_auth(
            self.config.protocol,
            &app_info,
            AuthEncode::KeyExchange,
        )?;
        let rsp = self
            .send_packet(
                "trpc.login.ecdh.EcdhService.SsoKeyExchange",
                req,
                EncryptType::EncryptEmpty,
            )
            .await?;
        self.keystore
            .write()
            .await
            .decode_auth(AuthDecode::KeyExchange, &rsp.data)?;
        Ok(())
    }

    pub async fn fetch_qrcode(self: &Arc<Self>) -> Result<QrCodeFetchResult> {
        self.manual_stop.store(false, Ordering::SeqCst);
        self.ensure_app_info_synced().await;
        self.connect_transport().await?;
        let app_info = self.app_info_snapshot().await;
        let req = self.keystore.read().await.encode_auth(
            self.config.protocol,
            &app_info,
            AuthEncode::QrFetch,
        )?;
        let rsp = self
            .send_packet("wtlogin.trans_emp", req, EncryptType::EncryptEmpty)
            .await?;
        match self
            .keystore
            .write()
            .await
            .decode_auth(AuthDecode::QrFetch, &rsp.data)?
        {
            AuthDecoded::QrFetch(qr) => Ok(qr),
            _ => Err(NtqqError::Other("unexpected QrFetch decode variant".into())),
        }
    }

    pub async fn poll_qrcode_and_finalize(
        self: &Arc<Self>,
        data_dir: &Path,
    ) -> Result<QrCodeQueryResult> {
        self.set_data_dir(data_dir).await;
        let app_info = self.app_info_snapshot().await;
        let req = self.keystore.read().await.encode_auth(
            self.config.protocol,
            &app_info,
            AuthEncode::QrPoll,
        )?;
        let rsp = self
            .send_packet("wtlogin.trans_emp", req, EncryptType::EncryptEmpty)
            .await?;
        let AuthDecoded::QrPoll(query) = self
            .keystore
            .write()
            .await
            .decode_auth(AuthDecode::QrPoll, &rsp.data)?
        else {
            return Err(NtqqError::Other("unexpected QrPoll decode variant".into()));
        };

        if query.state == QrCodeState::Confirmed {
            let login_req = self.keystore.read().await.encode_auth(
                self.config.protocol,
                &app_info,
                AuthEncode::QrLogin0810,
            )?;
            let login_rsp = self
                .send_packet("wtlogin.login", login_req, EncryptType::EncryptEmpty)
                .await?;
            {
                let mut ks = self.keystore.write().await;
                ks.decode_auth(AuthDecode::QrLogin0810, &login_rsp.data)?;
                ks.save(data_dir, None)?;
            }
            self.register_online(false).await?;
        }

        Ok(query)
    }

    pub async fn password_login_step(
        self: &Arc<Self>,
        password_md5: &[u8; 16],
        captcha: Option<&CaptchaTicket>,
        data_dir: &Path,
    ) -> Result<NtLoginOutcome> {
        self.manual_stop.store(false, Ordering::SeqCst);
        self.set_data_dir(data_dir).await;
        self.ensure_app_info_synced().await;
        self.connect_transport().await?;
        if !self.keystore.read().await.snapshot().has_kx {
            self.key_exchange().await?;
        }

        let app_info = self.app_info_snapshot().await;
        let req = self.keystore.read().await.encode_auth(
            self.config.protocol,
            &app_info,
            AuthEncode::PasswordLogin {
                password_md5,
                captcha,
            },
        )?;
        let rsp = self
            .send_packet(
                "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLogin",
                req,
                EncryptType::EncryptEmpty,
            )
            .await?;
        let outcome = {
            let mut ks = self.keystore.write().await;
            let AuthDecoded::NtLogin(out) = ks.decode_auth(AuthDecode::PasswordLogin, &rsp.data)?
            else {
                return Err(NtqqError::Other(
                    "unexpected PasswordLogin decode variant".into(),
                ));
            };
            if matches!(out, NtLoginOutcome::Success) {
                ks.save(data_dir, None)?;
            }
            out
        };

        if matches!(outcome, NtLoginOutcome::Success) {
            self.register_online(false).await?;
        }
        Ok(outcome)
    }

    pub async fn new_device_login_step(
        self: &Arc<Self>,
        succ_sig: &[u8],
        data_dir: &Path,
    ) -> Result<NtLoginOutcome> {
        self.set_data_dir(data_dir).await;
        self.ensure_app_info_synced().await;
        let app_info = self.app_info_snapshot().await;
        let req = self.keystore.read().await.encode_auth(
            self.config.protocol,
            &app_info,
            AuthEncode::NewDeviceLogin { succ_sig },
        )?;
        let rsp = self
            .send_packet(
                "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLoginNewDevice",
                req,
                EncryptType::EncryptEmpty,
            )
            .await?;
        let outcome = {
            let mut ks = self.keystore.write().await;
            let AuthDecoded::NtLogin(out) =
                ks.decode_auth(AuthDecode::NewDeviceLogin, &rsp.data)?
            else {
                return Err(NtqqError::Other(
                    "unexpected NewDeviceLogin decode variant".into(),
                ));
            };
            if matches!(out, NtLoginOutcome::Success) {
                ks.save(data_dir, None)?;
            }
            out
        };

        if matches!(outcome, NtLoginOutcome::Success) {
            self.register_online(false).await?;
        }
        Ok(outcome)
    }

    fn spawn_kick_recovery(self: &Arc<Self>, uin: i64, reason: String) {
        let client = Arc::clone(self);
        let delay = self.kick_recovery_delay;
        tokio::spawn(async move {
            if !delay.is_zero() {
                tokio::select! {
                    _ = client.reconnect_cancel.notified() => return,
                    _ = tokio::time::sleep(delay) => {}
                }
            }
            if client.manual_stop.load(Ordering::SeqCst) {
                return;
            }
            match client.renew_session(true).await {
                Ok(()) => {
                    tracing::info!(uin, "Recovered from KickNT via single A1 EasyLogin renewal");
                }
                Err(e) => {
                    tracing::warn!(
                        uin,
                        error = %e,
                        "Single A1 EasyLogin recovery after KickNT failed; tripping circuit breaker"
                    );
                    client.manual_stop.store(true, Ordering::SeqCst);
                    client.reconnect_cancel.notify_waiters();
                    client
                        .handle_disconnect(&format!("{reason}（自动 A1 续登失败: {e}）"), false)
                        .await;
                }
            }
        });
    }

    fn try_arm_kick_recovery(&self) -> bool {
        let now = now_secs();
        loop {
            let prev = self.last_kick_recovery_at.load(Ordering::SeqCst);
            if prev > 0 && now.saturating_sub(prev) < self.kick_recovery_cooldown_secs {
                return false;
            }
            if self
                .last_kick_recovery_at
                .compare_exchange(prev, now, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                return true;
            }
        }
    }

    /// Renews D2/A2/A1 session tickets on a fresh TCP connection using the persisted `A1`
    /// token (`KeyExchange -> SsoNTLoginEasyLogin -> SsoInfoSync`) without sending `UnRegister`.
    ///
    /// Newly issued tickets are persisted to `keystore.json` immediately after `EasyLogin`
    /// succeeds so a subsequent registration failure never loses fresh credentials.
    pub async fn renew_session(self: &Arc<Self>, emit_online_event: bool) -> Result<()> {
        let _renew_guard = self.renew_lock.lock().await;
        let snap = self.keystore.read().await.snapshot();
        let (has_a1, bot_id) = (snap.has_a1, snap.uin);
        if !has_a1 {
            return Err(NtqqError::Auth(
                "缺少可用的 A1 续签凭据，请在控制台重新扫码或密码登录".to_string(),
            ));
        }

        let data_dir = self
            .data_dir
            .read()
            .await
            .clone()
            .unwrap_or_else(|| PathBuf::from("data"));

        self.ensure_app_info_synced().await;
        self.close_transport_only().await;

        if let Err(e) = self.connect_transport().await {
            self.close_transport_only().await;
            return Err(e);
        }

        if let Err(e) = self.key_exchange().await {
            self.close_transport_only().await;
            return Err(e);
        }

        let app_info = self.app_info_snapshot().await;
        let easy_req = match self.keystore.read().await.encode_auth(
            self.config.protocol,
            &app_info,
            AuthEncode::EasyLogin,
        ) {
            Ok(r) => r,
            Err(e) => {
                self.close_transport_only().await;
                return Err(e);
            }
        };

        let easy_rsp = match self
            .send_packet(
                "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLogin",
                easy_req,
                EncryptType::EncryptEmpty,
            )
            .await
        {
            Ok(r) => r,
            Err(e) => {
                self.close_transport_only().await;
                return Err(e);
            }
        };

        let outcome = {
            let mut ks = self.keystore.write().await;
            match ks.decode_auth(AuthDecode::EasyLogin, &easy_rsp.data) {
                Ok(AuthDecoded::Easy(out)) => {
                    if matches!(out, EasyLoginOutcome::Success) {
                        let _ = ks.save(&data_dir, Some(bot_id));
                    }
                    out
                }
                Ok(_) => {
                    drop(ks);
                    self.close_transport_only().await;
                    return Err(NtqqError::Other(
                        "unexpected EasyLogin decode variant".into(),
                    ));
                }
                Err(e) => {
                    drop(ks);
                    self.close_transport_only().await;
                    return Err(e);
                }
            }
        };

        match outcome {
            EasyLoginOutcome::Success => {
                if let Err(e) = self.register_online(emit_online_event).await {
                    self.close_transport_only().await;
                    return Err(e);
                }
                Ok(())
            }
            EasyLoginOutcome::UnusualDevice => {
                self.manual_stop.store(true, Ordering::SeqCst);
                self.reconnect_cancel.notify_waiters();
                self.close_transport_only().await;
                Err(NtqqError::Auth(
                    "QQ 触发非常用设备安全校验 (LOGIN_ERROR_UNUSUAL_DEVICE)，请在控制台通过扫码或密码验证重新登录"
                        .to_string(),
                ))
            }
            EasyLoginOutcome::TicketInvalidated {
                code,
                title,
                message,
            } => {
                self.manual_stop.store(true, Ordering::SeqCst);
                self.reconnect_cancel.notify_waiters();
                self.close_transport_only().await;
                let detail = match (title.trim().is_empty(), message.trim().is_empty()) {
                    (false, false) => format!("{title} - {message}"),
                    (false, true) => title,
                    (true, false) => message,
                    (true, true) => "登录票据已失效或被服务端吊销".to_string(),
                };
                Err(NtqqError::Auth(format!(
                    "QQ 会话票据已被服务端吊销/失效 (EasyLogin {code}: {detail})，无法自动续登，请在控制台重新扫码或密码登录"
                )))
            }
        }
    }

    fn spawn_proactive_renew(self: &Arc<Self>) {
        let renew_client = Arc::clone(self);
        tokio::spawn(async move {
            renew_client.proactive_renew_once().await;
        });
    }

    async fn proactive_renew_once(self: &Arc<Self>) {
        if self.manual_stop.load(Ordering::SeqCst) || !self.is_online() {
            return;
        }
        let uin = self.uin().await;
        if !self.keystore.read().await.has_easy_login_token() {
            return;
        }
        tracing::info!(uin, "Proactively renewing NTQQ session via A1 EasyLogin");
        match self.renew_session(false).await {
            Ok(()) => {
                tracing::info!(uin, "Proactive NTQQ A1 session renewal succeeded");
            }
            Err(e) => {
                let manual_stopped = self.manual_stop.load(Ordering::SeqCst);
                tracing::warn!(
                    uin,
                    error = %e,
                    manual_stopped,
                    "Proactive NTQQ A1 session renewal failed"
                );
                if manual_stopped {
                    self.handle_disconnect(&e.to_string(), false).await;
                } else {
                    self.handle_disconnect(&format!("主动 A1 续签失败: {e}"), true)
                        .await;
                }
            }
        }
    }

    pub async fn session_or_easy_login(self: &Arc<Self>, data_dir: &Path) -> Result<()> {
        self.manual_stop.store(false, Ordering::SeqCst);
        self.set_data_dir(data_dir).await;
        let snap = self.keystore.read().await.snapshot();
        let (has_d2, has_a1, bot_id) = (snap.has_d2, snap.has_a1, snap.uin);

        if !has_d2 && !has_a1 {
            return Err(NtqqError::Auth(
                "未找到有效的 QQ 会话凭据 (D2/A1)，请在控制台使用手机扫码或账号密码完成登录验证"
                    .to_string(),
            ));
        }

        self.ensure_app_info_synced().await;
        self.connect_transport().await?;

        if has_d2 {
            match self.register_online(true).await {
                Ok(()) => return Ok(()),
                Err(e) => {
                    tracing::warn!(
                        uin = bot_id,
                        error = %e,
                        "NTQQ D2 SsoInfoSync online failed; falling back to EasyLogin on a fresh connection"
                    );
                    self.close_transport_only().await;
                }
            }
        }

        if has_a1 {
            return match self.renew_session(true).await {
                Ok(()) => Ok(()),
                Err(e) => {
                    self.handle_disconnect(&e.to_string(), false).await;
                    Err(e)
                }
            };
        }

        self.handle_disconnect("session expired", false).await;
        Err(NtqqError::Auth(
            "QQ 会话凭据已过期且快捷登录失败，请在控制台使用扫码或密码验证重新登录".to_string(),
        ))
    }

    pub async fn register_online(self: &Arc<Self>, emit_online_event: bool) -> Result<()> {
        let app_info = self.app_info_snapshot().await;
        let req = self.keystore.read().await.encode_auth(
            self.config.protocol,
            &app_info,
            AuthEncode::InfoSync,
        )?;
        let rsp = self
            .send_packet(
                "trpc.msg.register_proxy.RegisterProxy.SsoInfoSync",
                req,
                EncryptType::EncryptD2Key,
            )
            .await?;
        parse_sso_info_sync(&rsp.data)?;

        let snap = self.keystore.read().await.snapshot();
        let (uin, uid, maybe_nick) = (snap.uin, snap.uid, snap.nickname);
        let nickname = maybe_nick.unwrap_or_else(|| uin.to_string());
        self.register_identity(uin, &uid);
        self.connected_at.store(now_secs(), Ordering::SeqCst);
        self.online.store(true, Ordering::SeqCst);

        let maybe_new_tr = if let Some(tr) = self.transport.lock().await.clone() {
            let mut hb_slot = self.heartbeat_transport.lock().await;
            let same_tr = hb_slot
                .as_ref()
                .and_then(Weak::upgrade)
                .is_some_and(|cur| Arc::ptr_eq(&cur, &tr));
            if same_tr {
                None
            } else {
                *hb_slot = Some(Arc::downgrade(&tr));
                Some(tr)
            }
        } else {
            None
        };

        if let Some(tr) = maybe_new_tr {
            let ctx_hb = Arc::clone(self);
            let tr_hb = Arc::clone(&tr);
            let mut shut_hb = tr.subscribe_shutdown();
            let alive_interval = self.alive_interval;
            let sso_hb_every = self.sso_heartbeat_every;
            let proactive_renew_interval = self.proactive_renew_interval;
            let session_started_at = Instant::now();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(alive_interval);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                // Consume the immediate t=0 tick so the first Alive runs after one full interval.
                ticker.tick().await;

                let mut alive_ticks: u32 = 0;
                let mut alive_failures: u32 = 0;
                let mut sso_hb_failures: u32 = 0;

                loop {
                    tokio::select! {
                        _ = shut_hb.recv() => break,
                        _ = ticker.tick() => {
                            if !ctx_hb.is_online() {
                                break;
                            }
                            let is_current = ctx_hb
                                .transport
                                .lock()
                                .await
                                .as_ref()
                                .is_some_and(|cur| Arc::ptr_eq(cur, &tr_hb));
                            if !is_current {
                                break;
                            }

                            if ctx_hb.config.auto_relogin
                                && !proactive_renew_interval.is_zero()
                                && session_started_at.elapsed() >= proactive_renew_interval
                                && ctx_hb.keystore.read().await.has_easy_login_token()
                            {
                                ctx_hb.spawn_proactive_renew();
                                break;
                            }

                            match ctx_hb.send_alive_checked().await {
                                Ok(()) => {
                                    alive_failures = 0;
                                }
                                Err(NtqqError::Sso { code, extra, .. }) => {
                                    tracing::warn!(
                                        uin,
                                        code,
                                        extra = %extra,
                                        "Heartbeat.Alive rejected by server; disconnecting to reconnect"
                                    );
                                    ctx_hb
                                        .handle_disconnect(
                                            &format!("Heartbeat.Alive rejected (ret={code})"),
                                            true,
                                        )
                                        .await;
                                    break;
                                }
                                Err(e) => {
                                    alive_failures += 1;
                                    tracing::warn!(
                                        uin,
                                        failures = alive_failures,
                                        error = %e,
                                        "Heartbeat.Alive failed"
                                    );
                                    if matches!(e, NtqqError::Closed(_))
                                        || alive_failures >= MAX_CONSECUTIVE_ALIVE_FAILURES
                                    {
                                        ctx_hb
                                            .handle_disconnect(
                                                &format!("Heartbeat.Alive failed: {e}"),
                                                true,
                                            )
                                            .await;
                                        break;
                                    }
                                    continue;
                                }
                            }

                            alive_ticks = alive_ticks.wrapping_add(1);
                            if alive_ticks.is_multiple_of(sso_hb_every) {
                                match ctx_hb
                                    .send_packet(
                                        "trpc.qq_new_tech.status_svc.StatusService.SsoHeartBeat",
                                        build_sso_heartbeat(ctx_hb.config.protocol),
                                        EncryptType::EncryptD2Key,
                                    )
                                    .await
                                {
                                    Ok(_) => {
                                        sso_hb_failures = 0;
                                    }
                                    Err(NtqqError::Sso { code, extra, .. }) => {
                                        tracing::warn!(
                                            uin,
                                            code,
                                            extra = %extra,
                                            "SsoHeartBeat rejected by server; disconnecting to reconnect"
                                        );
                                        ctx_hb
                                            .handle_disconnect(
                                                &format!("SsoHeartBeat rejected (ret={code})"),
                                                true,
                                            )
                                            .await;
                                        break;
                                    }
                                    Err(e) => {
                                        sso_hb_failures += 1;
                                        tracing::warn!(
                                            uin,
                                            failures = sso_hb_failures,
                                            error = %e,
                                            "SsoHeartBeat failed"
                                        );
                                        if matches!(e, NtqqError::Closed(_))
                                            || sso_hb_failures >= MAX_CONSECUTIVE_SSO_HB_FAILURES
                                        {
                                            ctx_hb
                                                .handle_disconnect(
                                                    &format!("SsoHeartBeat failed: {e}"),
                                                    true,
                                                )
                                                .await;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            });
        }

        let bg = Arc::clone(self);
        tokio::spawn(async move {
            let _ = bg.fetch_friends(true).await;
            let _ = bg.fetch_groups(true).await;
        });

        tracing::info!(uin, nickname = %nickname, "QQ session online");
        if emit_online_event {
            self.emit_event(DomainEvent::Online {
                bot_id: uin,
                nickname,
            });
        }
        Ok(())
    }

    /// Gracefully closes the local MSF TCP transport and stops auto-reconnect without sending
    /// `StatusService.UnRegister`, preserving server-side D2/A2/A1 session tickets across
    /// process restarts, container updates, and manual disconnect/reconnect cycles.
    pub async fn shutdown(self: &Arc<Self>) {
        self.manual_stop.store(true, Ordering::SeqCst);
        self.reconnect_cancel.notify_waiters();
        self.handle_disconnect("manual shutdown", false).await;
    }

    pub async fn fetch_friends(&self, force_refresh: bool) -> Result<Vec<FriendProfile>> {
        if !force_refresh && !self.friends.is_empty() {
            return Ok(self.friends.iter().map(|e| e.value().clone()).collect());
        }

        let mut cookie = None;
        let mut all = Vec::new();
        let mut seen_ids = HashSet::new();
        loop {
            let cmd = oidb_cmd(0xfd4, 1);
            let rsp = self
                .send_packet(
                    &cmd,
                    build_fetch_friends_oidb(cookie),
                    EncryptType::EncryptD2Key,
                )
                .await?;
            let (batch, next) = parse_fetch_friends_oidb(&rsp.data)?;
            for rec in batch {
                seen_ids.insert(rec.profile.user_id);
                self.register_identity(rec.profile.user_id, &rec.uid);
                self.friends
                    .insert(rec.profile.user_id, rec.profile.clone());
                all.push(rec.profile);
            }
            if next.is_none() {
                break;
            }
            cookie = next;
        }
        self.friends.retain(|uid, _| seen_ids.contains(uid));
        Ok(all)
    }

    pub async fn fetch_groups(&self, force_refresh: bool) -> Result<Vec<GroupProfile>> {
        if !force_refresh && !self.groups.is_empty() {
            return Ok(self.groups.iter().map(|e| e.value().clone()).collect());
        }

        let cmd = oidb_cmd(0xfe5, 2);
        let rsp = self
            .send_packet(&cmd, build_fetch_groups_oidb(), EncryptType::EncryptD2Key)
            .await?;
        let list = parse_fetch_groups_oidb(&rsp.data)?;
        let mut seen_ids = HashSet::with_capacity(list.len());
        for g in &list {
            seen_ids.insert(g.group_id);
            self.groups.insert(g.group_id, g.clone());
        }
        let out = list;
        self.groups.retain(|gid, _| seen_ids.contains(gid));
        Ok(out)
    }

    pub async fn fetch_group_members(
        &self,
        group_id: i64,
        force_refresh: bool,
    ) -> Result<Vec<GroupMemberProfile>> {
        if !force_refresh {
            let cached: Vec<GroupMemberProfile> = self
                .group_members
                .iter()
                .filter(|e| e.key().0 == group_id)
                .map(|e| e.value().clone())
                .collect();
            if !cached.is_empty() {
                return Ok(cached);
            }
        }

        let mut cookie = None;
        let mut all = Vec::new();
        let mut seen_uids = HashSet::new();
        loop {
            let cmd = oidb_cmd(0xfe7, 3);
            let rsp = self
                .send_packet(
                    &cmd,
                    build_fetch_group_members_oidb(group_id, cookie),
                    EncryptType::EncryptD2Key,
                )
                .await?;
            let (batch, next) = parse_fetch_group_members_oidb(group_id, &rsp.data)?;
            for rec in batch {
                seen_uids.insert(rec.profile.user_id);
                self.register_identity(rec.profile.user_id, &rec.uid);
                self.group_members
                    .insert((group_id, rec.profile.user_id), rec.profile.clone());
                all.push(rec.profile);
            }
            if next.is_none() {
                break;
            }
            cookie = next;
        }
        self.group_members
            .retain(|&(gid, uid), _| gid != group_id || seen_uids.contains(&uid));
        Ok(all)
    }

    pub async fn fetch_stranger_info(&self, uin: i64) -> Result<StrangerProfile> {
        let uid_hint = self
            .uid_by_uin
            .get(&uin)
            .map(|v| v.clone())
            .unwrap_or_default();
        let cmd = oidb_cmd(0xfe1, 2);
        let rsp = self
            .send_packet(
                &cmd,
                build_fetch_stranger_by_uin_oidb(uin),
                EncryptType::EncryptD2Key,
            )
            .await?;
        let profile = parse_fetch_stranger_oidb(uin, &uid_hint, &rsp.data)?;
        self.register_identity(profile.user_id, &profile.uid);
        Ok(profile)
    }

    async fn ensure_highway_session(&self) -> Result<HighwaySession> {
        if let Some(s) = self.highway_session.lock().await.clone()
            && s.fetched_at.elapsed() < HIGHWAY_SESSION_TTL
        {
            return Ok(s);
        }
        self.refresh_highway_session().await
    }

    async fn refresh_highway_session(&self) -> Result<HighwaySession> {
        let snap = self.keystore.read().await.snapshot();
        let (uin, a2) = (snap.uin, snap.a2);
        let req = build_highway_session_req(&a2);
        let rsp = self
            .send_packet("HttpConn.0x6ff_501", req, EncryptType::EncryptD2Key)
            .await?;
        let sess = parse_highway_session_rsp(uin, &rsp.data)?;
        *self.highway_session.lock().await = Some(sess.clone());
        Ok(sess)
    }

    async fn invalidate_highway_session(&self) {
        *self.highway_session.lock().await = None;
    }

    pub async fn upload_media_elem(
        &self,
        kind: MediaKind,
        group_id: Option<i64>,
        target_uid: Option<&str>,
        bytes: &[u8],
        ext: &str,
    ) -> Result<Elem> {
        let is_group = group_id.is_some();
        let (cmd, svc, req) = build_ntv2_upload_oidb(kind, group_id, target_uid, bytes, ext);
        let sso_cmd = oidb_cmd(cmd, svc);
        let upload_rsp = self
            .send_packet(&sso_cmd, req, EncryptType::EncryptD2Key)
            .await?;

        let snap = self.keystore.read().await.snapshot();
        let (uin, a2) = (snap.uin, snap.a2);
        let app_info = self.app_info_snapshot().await;
        let hw = self.ensure_highway_session().await?;
        let chunk_params = (
            kind.highway_command_id(is_group),
            self.config.highway_chunk_size,
        );
        let msg_info_pb = match upload_ntv2_via_highway(
            &HighwayUploadContext {
                http: &self.http_client,
                app_info: &app_info,
                uin,
                a2: &a2,
                hw_session: &hw,
            },
            chunk_params,
            &upload_rsp.data,
            bytes,
        )
        .await
        {
            Ok(pb) => pb,
            Err(_) => {
                self.invalidate_highway_session().await;
                let fresh_hw = self.refresh_highway_session().await?;
                upload_ntv2_via_highway(
                    &HighwayUploadContext {
                        http: &self.http_client,
                        app_info: &app_info,
                        uin,
                        a2: &a2,
                        hw_session: &fresh_hw,
                    },
                    chunk_params,
                    &upload_rsp.data,
                    bytes,
                )
                .await?
            }
        };

        Ok(Elem {
            common_elem: Some(CommonElem {
                service_type: 48,
                pb_elem: msg_info_pb,
                business_type: kind.common_elem_biz_type(is_group),
            }),
            ..Default::default()
        })
    }

    async fn upload_and_send_group_file(
        &self,
        group_id: i64,
        file_name: &str,
        file_bytes: &[u8],
    ) -> Result<MessageReceipt> {
        let rsp = self
            .send_packet(
                &oidb_cmd(0x6d6, 0),
                build_group_fs_upload_oidb(group_id, file_name, file_bytes),
                EncryptType::EncryptD2Key,
            )
            .await?;
        let ticket = parse_group_fs_upload_oidb(&rsp.data)?;

        if !ticket.file_exist {
            let snap = self.keystore.read().await.snapshot();
            let (uin, a2) = (snap.uin, snap.a2);
            let ext = build_group_file_highway_ext(uin, group_id, file_name, file_bytes, &ticket);
            let app_info = self.app_info_snapshot().await;

            let try_upload = |hw: HighwaySession| {
                let a2_ref = &a2;
                let app_ref = &app_info;
                let ext_ref = &ext;
                let ticket_ref = &ticket;
                async move {
                    let endpoint = hw
                        .endpoints
                        .first()
                        .cloned()
                        .or_else(|| {
                            (!ticket_ref.upload_ip.is_empty() && ticket_ref.upload_port > 0).then(
                                || {
                                    format!(
                                        "http://{}:{}/cgi-bin/httpconn?htcmd=0x6FF0087&uin={uin}",
                                        ticket_ref.upload_ip, ticket_ref.upload_port
                                    )
                                },
                            )
                        })
                        .ok_or_else(|| {
                            NtqqError::Other(
                                "no Highway endpoint for group file upload".to_string(),
                            )
                        })?;
                    let hw_ctx = HighwayUploadContext {
                        http: &self.http_client,
                        app_info: app_ref,
                        uin,
                        a2: a2_ref,
                        hw_session: &hw,
                    };
                    upload_chunks_to_highway(
                        &hw_ctx,
                        &endpoint,
                        (71, self.config.highway_chunk_size),
                        ext_ref,
                        file_bytes,
                    )
                    .await
                }
            };

            let hw = self.ensure_highway_session().await?;
            if try_upload(hw).await.is_err() {
                self.invalidate_highway_session().await;
                let fresh_hw = self.refresh_highway_session().await?;
                try_upload(fresh_hw).await?;
            }
        }

        let random: u32 = rand::random();
        let feed_rsp = self
            .send_packet(
                &oidb_cmd(0x6d9, 4),
                build_group_file_send_oidb(group_id, &ticket.file_id, random),
                EncryptType::EncryptD2Key,
            )
            .await?;
        parse_group_file_send_oidb(&feed_rsp.data)?;

        let ts = now_secs();
        Ok(MessageReceipt {
            sequence: random as u64,
            client_sequence: random as u64,
            random,
            timestamp: ts,
        })
    }

    async fn upload_and_send_private_file(
        &self,
        user_id: i64,
        peer_uid: &str,
        file_name: &str,
        file_bytes: &[u8],
    ) -> Result<MessageReceipt> {
        let sender_uid = self.keystore.read().await.snapshot().uid;
        let rsp = self
            .send_packet(
                &oidb_cmd(0xe37, 1700),
                build_offline_file_upload_oidb(&sender_uid, peer_uid, file_name, file_bytes),
                EncryptType::EncryptD2Key,
            )
            .await?;
        let ticket = parse_offline_file_upload_oidb(&rsp.data)?;

        if !ticket.file_exist {
            let snap = self.keystore.read().await.snapshot();
            let (uin, a2) = (snap.uin, snap.a2);
            let ext = build_offline_file_highway_ext(uin, file_name, file_bytes, &ticket);
            let app_info = self.app_info_snapshot().await;

            let try_upload = |hw: HighwaySession| {
                let a2_ref = &a2;
                let app_ref = &app_info;
                let ext_ref = &ext;
                let ticket_ref = &ticket;
                async move {
                    let endpoint = hw
                        .endpoints
                        .first()
                        .cloned()
                        .or_else(|| {
                            ticket_ref.hosts.first().map(|(h, p)| {
                                format!("http://{h}:{p}/cgi-bin/httpconn?htcmd=0x6FF0087&uin={uin}")
                            })
                        })
                        .ok_or_else(|| {
                            NtqqError::Other(
                                "no Highway endpoint for private file upload".to_string(),
                            )
                        })?;
                    let hw_ctx = HighwayUploadContext {
                        http: &self.http_client,
                        app_info: app_ref,
                        uin,
                        a2: a2_ref,
                        hw_session: &hw,
                    };
                    upload_chunks_to_highway(
                        &hw_ctx,
                        &endpoint,
                        (95, self.config.highway_chunk_size),
                        ext_ref,
                        file_bytes,
                    )
                    .await
                }
            };

            let hw = self.ensure_highway_session().await?;
            if try_upload(hw).await.is_err() {
                self.invalidate_highway_session().await;
                let fresh_hw = self.refresh_highway_session().await?;
                try_upload(fresh_hw).await?;
            }
        }

        let (req, client_sequence, random) =
            build_friend_file_send_msg(user_id, peer_uid, file_name, file_bytes, &ticket);
        let send_rsp = self
            .send_packet("MessageSvc.PbSendMsg", req, EncryptType::EncryptD2Key)
            .await?;
        let (sequence, send_time) = parse_pb_send_msg(&send_rsp.data)?;
        Ok(MessageReceipt {
            sequence,
            client_sequence,
            random,
            timestamp: if send_time > 0 { send_time } else { now_secs() },
        })
    }

    pub async fn resolve_media_url(&self, file_key_or_uuid: &str) -> Result<String> {
        if let Some((gid_str, file_id)) = file_key_or_uuid.split_once(':')
            && let Ok(group_id) = gid_str.parse::<i64>()
        {
            let rsp = self
                .send_packet(
                    &oidb_cmd(0x6d6, 2),
                    build_group_fs_download_oidb(group_id, file_id),
                    EncryptType::EncryptD2Key,
                )
                .await?;
            return parse_group_fs_download_url(&rsp.data);
        }

        let uuid = self
            .media_uuid_by_file
            .get(file_key_or_uuid)
            .map(|v| v.clone())
            .unwrap_or_else(|| file_key_or_uuid.to_string());

        let (cmd, svc, req) = build_ntv2_download_by_uuid_oidb(&uuid)?;
        let rsp = self
            .send_packet(&oidb_cmd(cmd, svc), req, EncryptType::EncryptD2Key)
            .await?;
        parse_ntv2_download_url(&rsp.data)
    }

    pub async fn send_message(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        elements: &[MessageElement],
    ) -> Result<MessageReceipt> {
        let now = now_secs();
        let peer_uid = if group_id.is_none() {
            if let Some(uid_target) = user_id {
                Some(self.resolve_uid(uid_target).await?)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(gid) = group_id {
            for el in elements {
                if let MessageElement::At { target_id, .. } = el
                    && !self.uid_by_uin.contains_key(target_id)
                {
                    let _ = self.resolve_group_member_uid(gid, *target_id).await;
                }
            }
        }

        let allowed_dir = self.allowed_upload_dir().await;
        let mut pb_elems = Vec::new();
        let mut last_receipt: Option<MessageReceipt> = None;

        for el in elements {
            match el {
                MessageElement::Image { file, url, .. } => {
                    let (bytes, _, ext) = load_media_with_policy(
                        &self.http_client,
                        file,
                        url,
                        MediaKind::Image.default_ext(),
                        allowed_dir.as_deref(),
                    )
                    .await?;
                    pb_elems.push(
                        self.upload_media_elem(
                            MediaKind::Image,
                            group_id,
                            peer_uid.as_deref(),
                            &bytes,
                            &ext,
                        )
                        .await?,
                    );
                }
                MessageElement::Record { file, url } => {
                    let (bytes, _, ext) = load_media_with_policy(
                        &self.http_client,
                        file,
                        url,
                        MediaKind::Record.default_ext(),
                        allowed_dir.as_deref(),
                    )
                    .await?;
                    pb_elems.push(
                        self.upload_media_elem(
                            MediaKind::Record,
                            group_id,
                            peer_uid.as_deref(),
                            &bytes,
                            &ext,
                        )
                        .await?,
                    );
                }
                MessageElement::Video { file, url } => {
                    let (bytes, _, ext) = load_media_with_policy(
                        &self.http_client,
                        file,
                        url,
                        MediaKind::Video.default_ext(),
                        allowed_dir.as_deref(),
                    )
                    .await?;
                    pb_elems.push(
                        self.upload_media_elem(
                            MediaKind::Video,
                            group_id,
                            peer_uid.as_deref(),
                            &bytes,
                            &ext,
                        )
                        .await?,
                    );
                }
                MessageElement::File {
                    file_id,
                    file_name,
                    url,
                    ..
                } => {
                    let src = if !file_id.is_empty() {
                        file_id.as_str()
                    } else {
                        file_name.as_str()
                    };
                    let (bytes, resolved_name, _) = load_media_with_policy(
                        &self.http_client,
                        src,
                        url,
                        "bin",
                        allowed_dir.as_deref(),
                    )
                    .await?;
                    let final_name = if !file_name.trim().is_empty() {
                        file_name.trim().to_string()
                    } else {
                        resolved_name
                    };
                    let receipt = if let Some(gid) = group_id {
                        self.upload_and_send_group_file(gid, &final_name, &bytes)
                            .await?
                    } else if let (Some(uid_num), Some(p_uid)) = (user_id, peer_uid.as_deref()) {
                        self.upload_and_send_private_file(uid_num, p_uid, &final_name, &bytes)
                            .await?
                    } else {
                        return Err(NtqqError::Other(
                            "missing group_id or user_id for file upload".to_string(),
                        ));
                    };
                    last_receipt = Some(receipt);
                }
                MessageElement::Poke { target_id, .. } => {
                    let target = target_id.or(user_id).ok_or_else(|| {
                        NtqqError::Other(
                            "group poke message segment requires `qq` target user_id".to_string(),
                        )
                    })?;
                    self.send_poke(target, group_id).await?;
                    let r: u32 = rand::random();
                    last_receipt = Some(MessageReceipt {
                        sequence: r as u64,
                        client_sequence: r as u64,
                        random: r,
                        timestamp: now,
                    });
                }
                other => {
                    let mut single = pack_elements(std::slice::from_ref(other), |uin| {
                        self.uid_by_uin.get(&uin).map(|v| v.clone())
                    });
                    pb_elems.append(&mut single);
                }
            }
        }

        if pb_elems.is_empty() {
            if let Some(receipt) = last_receipt {
                return Ok(receipt);
            }
            return Err(NtqqError::Other(
                "message produced zero protocol elements".to_string(),
            ));
        }

        let (req, client_sequence, random) =
            build_pb_send_msg(group_id, user_id, peer_uid.as_deref(), pb_elems);
        let rsp = self
            .send_packet("MessageSvc.PbSendMsg", req, EncryptType::EncryptD2Key)
            .await?;
        let (sequence, send_time) = parse_pb_send_msg(&rsp.data)?;
        Ok(MessageReceipt {
            sequence,
            client_sequence,
            random,
            timestamp: if send_time > 0 { send_time } else { now },
        })
    }

    pub async fn recall_group_message(
        &self,
        group_id: i64,
        sequence: u64,
        random: u32,
    ) -> Result<()> {
        let req = build_group_recall(group_id, sequence, random);
        self.send_packet(
            "trpc.msg.msg_svc.MsgService.SsoGroupRecallMsg",
            req,
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn recall_private_message(
        &self,
        peer_uin: i64,
        sequence: u64,
        client_sequence: u64,
        random: u32,
        timestamp: i64,
    ) -> Result<()> {
        let target_uid = self.resolve_uid(peer_uin).await?;
        let req = build_c2c_recall(
            &target_uid,
            sequence,
            client_sequence,
            random,
            timestamp as u32,
        );
        self.send_packet(
            "trpc.msg.msg_svc.MsgService.SsoC2CRecallMsg",
            req,
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn upload_forward_messages(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        nodes: &[ForwardNode],
    ) -> Result<String> {
        let peer_uid = if let Some(u) = user_id {
            self.resolve_uid(u).await.unwrap_or_default()
        } else {
            self.keystore.read().await.snapshot().uid
        };
        let req = build_long_msg_send(self.config.protocol, group_id, &peer_uid, nodes, |uin| {
            self.uid_by_uin.get(&uin).map(|v| v.clone())
        })?;
        let rsp = self
            .send_packet(
                "trpc.group.long_msg_interface.MsgService.SsoSendLongMsg",
                req,
                EncryptType::EncryptD2Key,
            )
            .await?;
        let res_id = parse_long_msg_send(&rsp.data)?;
        if self.forward_cache.len() >= MAX_FORWARD_CACHE {
            self.forward_cache.clear();
        }
        self.forward_cache.insert(res_id.clone(), nodes.to_vec());
        Ok(res_id)
    }

    pub async fn download_forward_messages(&self, res_id: &str) -> Result<Vec<ForwardNode>> {
        if let Some(cached) = self.forward_cache.get(res_id) {
            return Ok(cached.clone());
        }

        let self_uid = self.keystore.read().await.snapshot().uid;
        let req = build_long_msg_recv(self.config.protocol, &self_uid, res_id);
        let rsp = self
            .send_packet(
                "trpc.group.long_msg_interface.MsgService.SsoRecvLongMsg",
                req,
                EncryptType::EncryptD2Key,
            )
            .await?;
        let raw_msgs = parse_long_msg_recv(&rsp.data)?;
        let nodes: Vec<ForwardNode> = raw_msgs
            .iter()
            .filter_map(|m| {
                let dec = decode_common_message(
                    m,
                    |uid| self.resolve_uin(uid),
                    |gid, uin| self.member_role(gid, uin),
                )?;
                Some(ForwardNode {
                    sender_id: dec.message.sender_id,
                    sender_name: dec.message.sender_name,
                    time: dec.message.time,
                    elements: dec.message.elements,
                })
            })
            .collect();
        if self.forward_cache.len() >= MAX_FORWARD_CACHE {
            self.forward_cache.clear();
        }
        self.forward_cache.insert(res_id.to_string(), nodes.clone());
        Ok(nodes)
    }

    pub async fn set_group_kick(
        &self,
        group_id: i64,
        user_id: i64,
        reject_add_request: bool,
    ) -> Result<()> {
        let uid = self.resolve_group_member_uid(group_id, user_id).await?;
        self.send_packet(
            &oidb_cmd(0x8a0, 1),
            build_kick_member_oidb(group_id, &uid, reject_add_request),
            EncryptType::EncryptD2Key,
        )
        .await?;
        self.group_members.remove(&(group_id, user_id));
        Ok(())
    }

    pub async fn set_group_ban(&self, group_id: i64, user_id: i64, duration: u32) -> Result<()> {
        let uid = self.resolve_group_member_uid(group_id, user_id).await?;
        self.send_packet(
            &oidb_cmd(0x1253, 1),
            build_mute_member_oidb(group_id, &uid, duration),
            EncryptType::EncryptD2Key,
        )
        .await?;
        if let Some(mut m) = self.group_members.get_mut(&(group_id, user_id)) {
            m.shut_up_timestamp = if duration == 0 {
                0
            } else {
                now_secs() + duration as i64
            };
        }
        Ok(())
    }

    pub async fn set_group_whole_ban(&self, group_id: i64, enable: bool) -> Result<()> {
        self.send_packet(
            &oidb_cmd(0x89a, 0),
            build_whole_mute_oidb(group_id, enable),
            EncryptType::EncryptD2Key,
        )
        .await?;
        if let Some(mut g) = self.groups.get_mut(&group_id) {
            g.all_shut_up = enable;
        }
        Ok(())
    }

    pub async fn set_group_name(&self, group_id: i64, group_name: &str) -> Result<()> {
        self.send_packet(
            &oidb_cmd(0x89a, 15),
            build_set_group_name_oidb(group_id, group_name),
            EncryptType::EncryptD2Key,
        )
        .await?;
        if let Some(mut g) = self.groups.get_mut(&group_id) {
            g.group_name = group_name.to_string();
        }
        Ok(())
    }

    pub async fn set_group_card(&self, group_id: i64, user_id: i64, card: &str) -> Result<()> {
        let uid = self.resolve_group_member_uid(group_id, user_id).await?;
        self.send_packet(
            &oidb_cmd(0x8fc, 3),
            build_set_member_card_oidb(group_id, &uid, card),
            EncryptType::EncryptD2Key,
        )
        .await?;
        if let Some(mut m) = self.group_members.get_mut(&(group_id, user_id)) {
            m.card = card.to_string();
        }
        Ok(())
    }

    pub async fn set_group_special_title(
        &self,
        group_id: i64,
        user_id: i64,
        title: &str,
    ) -> Result<()> {
        let uid = self.resolve_group_member_uid(group_id, user_id).await?;
        self.send_packet(
            &oidb_cmd(0x8fc, 2),
            build_set_special_title_oidb(group_id, &uid, title),
            EncryptType::EncryptD2Key,
        )
        .await?;
        if let Some(mut m) = self.group_members.get_mut(&(group_id, user_id)) {
            m.special_title = title.to_string();
        }
        Ok(())
    }

    pub async fn set_group_admin(&self, group_id: i64, user_id: i64, enable: bool) -> Result<()> {
        let uid = self.resolve_group_member_uid(group_id, user_id).await?;
        self.send_packet(
            &oidb_cmd(0x1096, 1),
            build_set_group_admin_oidb(group_id, &uid, enable),
            EncryptType::EncryptD2Key,
        )
        .await?;
        if let Some(mut m) = self.group_members.get_mut(&(group_id, user_id)) {
            m.role = if enable {
                GroupRole::Admin
            } else {
                GroupRole::Member
            };
        }
        Ok(())
    }

    pub async fn set_group_leave(&self, group_id: i64) -> Result<()> {
        self.send_packet(
            &oidb_cmd(0x1097, 1),
            build_leave_group_oidb(group_id),
            EncryptType::EncryptD2Key,
        )
        .await?;
        self.groups.remove(&group_id);
        self.group_members.retain(|(gid, _), _| *gid != group_id);
        Ok(())
    }

    pub async fn set_group_reaction(
        &self,
        group_id: i64,
        msg_seq: u64,
        code: &str,
        is_add: bool,
    ) -> Result<()> {
        let (svc, req) = build_group_reaction_oidb(group_id, msg_seq, code, is_add);
        self.send_packet(&oidb_cmd(0x9082, svc), req, EncryptType::EncryptD2Key)
            .await?;
        Ok(())
    }

    pub async fn send_poke(&self, target_uin: i64, group_id: Option<i64>) -> Result<()> {
        self.send_packet(
            &oidb_cmd(0xed3, 1),
            build_send_nudge_oidb(target_uin, group_id),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn send_like(&self, target_uin: i64, times: u32) -> Result<()> {
        let uid = self.resolve_uid(target_uin).await?;
        self.send_packet(
            &oidb_cmd(0x7e5, 104),
            build_send_like_oidb(&uid, times),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn get_group_notifications(&self, count: u64) -> Result<Vec<GroupNotice>> {
        let rsp = self
            .send_packet(
                &oidb_cmd(0x10c0, 1),
                build_fetch_group_notifs_oidb(count),
                EncryptType::EncryptD2Key,
            )
            .await?;
        parse_fetch_group_notifs_oidb(&rsp.data, |uid| self.resolve_uin(uid))
    }

    pub async fn handle_group_request(
        &self,
        flag: &str,
        sub_type_override: Option<&str>,
        approve: bool,
        reason: &str,
    ) -> Result<()> {
        let parts: Vec<&str> = flag.split(':').collect();
        if parts.len() < 2 {
            return Err(NtqqError::Other(format!(
                "invalid group request flag: {flag}"
            )));
        }
        let group_id: i64 = parts[0]
            .parse()
            .map_err(|_| NtqqError::Other("bad group_id in flag".to_string()))?;
        let seq: u64 = parts[1]
            .parse()
            .map_err(|_| NtqqError::Other("bad seq in flag".to_string()))?;
        let sub = sub_type_override
            .or_else(|| parts.get(2).copied())
            .unwrap_or("add");
        let is_invite = sub == "invite";

        self.send_packet(
            &oidb_cmd(0x10c8, 1),
            build_handle_group_notif_oidb(group_id, seq, is_invite, approve, reason),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn handle_friend_request(&self, flag: &str, approve: bool) -> Result<()> {
        let uid = if let Some((_, rhs)) = flag.split_once(':') {
            rhs.to_string()
        } else if let Ok(uin) = flag.parse::<i64>() {
            self.resolve_uid(uin).await?
        } else {
            flag.to_string()
        };

        self.send_packet(
            &oidb_cmd(0xb5d, 44),
            build_handle_friend_req_oidb(&uid, approve),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn get_platform_credentials(&self) -> HashMap<String, String> {
        self.keystore.read().await.snapshot().credentials
    }
}
