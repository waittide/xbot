use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use prost::Message;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, RwLock, broadcast, mpsc, oneshot};

use crate::app_info::{BotAppInfo, BotConfig};
use crate::error::{NtqqError, Result};
use crate::event::{
    BotEvent, ForwardNode, FriendEntry, GroupEntry, GroupMemberEntry, GroupNotificationEntry,
    GroupRole, StrangerProfile,
};
use crate::frame::oidb::oidb_command_name;
use crate::frame::service::{
    EncryptType, build_service_protocol12, build_service_protocol13, parse_service_frame,
};
use crate::frame::sso::{SsoPacket, build_sso_protocol12, build_sso_protocol13, parse_sso_packet};
use crate::keystore::{BotInfo, BotKeystore};
use crate::message::{
    IncomingMessage, MessageElement, decode_common_message, decode_msg_push, pack_elements,
};
use crate::proto::login::KickNtReq;
use crate::proto::message::{CommonElem, Elem};
use crate::services::{
    EasyLoginOutcome, HighwaySession, MediaKind, build_alive_body, build_c2c_recall,
    build_easy_login_request, build_fetch_friends_oidb, build_fetch_group_members_oidb,
    build_fetch_group_notifs_oidb, build_fetch_groups_oidb, build_fetch_stranger_by_uin_oidb,
    build_get_c2c_msg, build_get_group_msg, build_group_reaction_oidb, build_group_recall,
    build_handle_friend_req_oidb, build_handle_group_notif_oidb, build_highway_session_req,
    build_key_exchange_request, build_kick_member_oidb, build_leave_group_oidb,
    build_long_msg_recv, build_long_msg_send, build_mute_member_oidb,
    build_ntv2_download_by_uuid_oidb, build_ntv2_upload_oidb, build_pb_send_msg,
    build_send_like_oidb, build_send_nudge_oidb, build_set_group_admin_oidb,
    build_set_group_name_oidb, build_set_member_card_oidb, build_set_special_title_oidb,
    build_sso_heartbeat, build_sso_info_sync, build_unregister, build_whole_mute_oidb,
    parse_easy_login_response, parse_fetch_friends_oidb, parse_fetch_group_members_oidb,
    parse_fetch_group_notifs_oidb, parse_fetch_groups_oidb, parse_fetch_stranger_oidb,
    parse_get_c2c_msg, parse_get_group_msg, parse_highway_session_rsp, parse_key_exchange_response,
    parse_long_msg_recv, parse_long_msg_send, parse_ntv2_download_url, parse_pb_send_msg,
    parse_sso_info_sync, upload_ntv2_via_highway,
};
use crate::sign::{BotSignProvider, DefaultSignProvider};
use crate::wtlogin::{
    QrCodeFetchResult, QrCodeQueryResult, QrCodeState, build_trans_emp_12, build_trans_emp_31,
    build_wtlogin_0810_qrcode, parse_trans_emp_12, parse_trans_emp_31, parse_wtlogin_0810,
};

pub const MSF_HOST_IPV4: &str = "msfwifi.3g.qq.com:8080";
pub const MSF_HOST_IPV6: &str = "msfwifiv6.3g.qq.com:14000";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotRuntimeMode {
    Network,
    Sandbox,
}

#[derive(Debug, Clone)]
pub struct SendMessageResult {
    pub sequence: u64,
    pub client_sequence: u64,
    pub random: u32,
    pub timestamp: i64,
}

pub struct BotContext {
    pub config: BotConfig,
    pub app_info: BotAppInfo,
    pub mode: BotRuntimeMode,
    pub keystore: RwLock<BotKeystore>,
    sign_provider: Arc<dyn BotSignProvider>,
    http_client: reqwest::Client,
    seq_counter: AtomicI32,
    sandbox_seq: AtomicU64,
    online: AtomicBool,
    started_at: i64,
    outbound_tx: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    shutdown_tx: Mutex<Option<broadcast::Sender<()>>>,
    pending_requests: Arc<DashMap<i32, oneshot::Sender<SsoPacket>>>,
    event_tx: broadcast::Sender<BotEvent>,
    // Caches
    pub uid_by_uin: DashMap<i64, String>,
    pub uin_by_uid: DashMap<String, i64>,
    pub friends: DashMap<i64, FriendEntry>,
    pub groups: DashMap<i64, GroupEntry>,
    pub group_members: DashMap<(i64, i64), GroupMemberEntry>,
    pub forward_cache: DashMap<String, Vec<ForwardNode>>,
    highway_session: Mutex<Option<HighwaySession>>,
}

impl BotContext {
    pub fn new(config: BotConfig, keystore: BotKeystore, mode: BotRuntimeMode) -> Arc<Self> {
        let app_info = BotAppInfo::for_protocol(config.protocol);
        let sign_provider: Arc<dyn BotSignProvider> = match &config.sign_url {
            Some(url) if !url.is_empty() => Arc::new(DefaultSignProvider::new(url.clone())),
            _ => Arc::new(DefaultSignProvider::linux_default(
                app_info.app_client_version,
            )),
        };
        let (event_tx, _) = broadcast::channel(1024);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;

        let ctx = Arc::new(Self {
            config,
            app_info,
            mode,
            keystore: RwLock::new(keystore),
            sign_provider,
            http_client: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
            seq_counter: AtomicI32::new(5_000_000),
            sandbox_seq: AtomicU64::new(1000),
            online: AtomicBool::new(false),
            started_at: now,
            outbound_tx: Mutex::new(None),
            shutdown_tx: Mutex::new(None),
            pending_requests: Arc::new(DashMap::new()),
            event_tx,
            uid_by_uin: DashMap::new(),
            uin_by_uid: DashMap::new(),
            friends: DashMap::new(),
            groups: DashMap::new(),
            group_members: DashMap::new(),
            forward_cache: DashMap::new(),
            highway_session: Mutex::new(None),
        });

        if mode == BotRuntimeMode::Sandbox {
            ctx.seed_sandbox_state();
        }

        ctx
    }

    fn seed_sandbox_state(&self) {
        let alice = FriendEntry {
            uin: 20001,
            uid: "u_sandbox_alice".to_string(),
            nickname: "Alice".to_string(),
            remark: "Alice (测试好友)".to_string(),
            signature: "Rust + Vue 3 Rocks!".to_string(),
            qid: "alice_rs".to_string(),
            category_id: 0,
            sex: "female".to_string(),
            age: 22,
        };
        let bob = FriendEntry {
            uin: 20002,
            uid: "u_sandbox_bob".to_string(),
            nickname: "Bob".to_string(),
            remark: "Bob".to_string(),
            signature: "OneBot v11 Developer".to_string(),
            qid: "bob_dev".to_string(),
            category_id: 0,
            sex: "male".to_string(),
            age: 25,
        };
        for f in [alice, bob] {
            self.register_identity(f.uin, &f.uid);
            self.friends.insert(f.uin, f);
        }

        let group_id = 888_001;
        self.groups.insert(
            group_id,
            GroupEntry {
                group_id,
                group_name: "NTQQ Rust 协议联调群".to_string(),
                group_remark: "沙盒测试群".to_string(),
                owner_uid: "u_sandbox_alice".to_string(),
                member_count: 3,
                max_member_count: 500,
                created_time: 1_720_000_000,
                description: "用于本地联调 OneBot v11 动作与事件推送".to_string(),
                announcement: "欢迎使用 ntqq_protocol_rs 管理控制台".to_string(),
                all_shut_up: false,
            },
        );

        for (uin, uid, nick, card, role) in [
            (
                20001i64,
                "u_sandbox_alice",
                "Alice",
                "群主·Alice",
                GroupRole::Owner,
            ),
            (
                20002i64,
                "u_sandbox_bob",
                "Bob",
                "管理员·Bob",
                GroupRole::Admin,
            ),
        ] {
            self.group_members.insert(
                (group_id, uin),
                GroupMemberEntry {
                    group_id,
                    uin,
                    uid: uid.to_string(),
                    nickname: nick.to_string(),
                    card: card.to_string(),
                    special_title: "核心开发者".to_string(),
                    level: 60,
                    join_time: 1_720_000_100,
                    last_sent_time: 1_730_000_000,
                    shut_up_timestamp: 0,
                    role,
                },
            );
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<BotEvent> {
        self.event_tx.subscribe()
    }

    pub fn emit_event(&self, event: BotEvent) {
        let _ = self.event_tx.send(event);
    }

    pub fn is_online(&self) -> bool {
        self.online.load(Ordering::Relaxed)
    }

    pub fn uptime_secs(&self) -> i64 {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        (now - self.started_at).max(0)
    }

    pub async fn uin(&self) -> i64 {
        self.keystore.read().await.uin
    }

    pub async fn nickname(&self) -> String {
        let ks = self.keystore.read().await;
        ks.info
            .as_ref()
            .map(|i| i.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ks.uin.to_string())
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

    pub async fn resolve_uid(&self, uin: i64) -> Result<String> {
        if let Some(uid) = self.uid_by_uin.get(&uin) {
            return Ok(uid.clone());
        }
        if self.mode == BotRuntimeMode::Sandbox {
            let synth = format!("u_sandbox_{uin}");
            self.register_identity(uin, &synth);
            return Ok(synth);
        }
        let _ = self.fetch_friends(false).await;
        if let Some(uid) = self.uid_by_uin.get(&uin) {
            return Ok(uid.clone());
        }
        Err(NtqqError::Other(format!(
            "unable to resolve uid for uin={uin}"
        )))
    }

    fn next_sequence(&self) -> i32 {
        self.seq_counter
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                let next = if cur >= 9_900_000 { 5_000_000 } else { cur + 1 };
                Some(next)
            })
            .unwrap_or(5_000_000)
    }

    pub async fn connect(self: &Arc<Self>) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            let mut ks = self.keystore.write().await;
            if ks.uin == 0 {
                ks.uin = 100_861_001;
            }
            if ks.uid.is_empty() {
                ks.uid = format!("u_bot_{}", ks.uin);
            }
            if ks.info.is_none() {
                ks.info = Some(BotInfo {
                    age: 18,
                    gender: 1,
                    name: "SnowLagrange-Bot".to_string(),
                });
            }
            let uin = ks.uin;
            let uid = ks.uid.clone();
            let name = ks.info.as_ref().unwrap().name.clone();
            drop(ks);

            self.register_identity(uin, &uid);
            self.group_members.insert(
                (888_001, uin),
                GroupMemberEntry {
                    group_id: 888_001,
                    uin,
                    uid,
                    nickname: name.clone(),
                    card: name.clone(),
                    special_title: "Bot".to_string(),
                    level: 100,
                    join_time: 1_720_000_200,
                    last_sent_time: 1_730_000_200,
                    shut_up_timestamp: 0,
                    role: GroupRole::Admin,
                },
            );
            self.online.store(true, Ordering::Relaxed);
            self.emit_event(BotEvent::Online {
                uin,
                nickname: name,
            });
            return Ok(());
        }

        if self.outbound_tx.lock().await.is_some() {
            return Ok(());
        }

        let addr = if self.config.use_ipv6_network {
            MSF_HOST_IPV6
        } else {
            MSF_HOST_IPV4
        };
        let stream = TcpStream::connect(addr).await?;
        let _ = stream.set_nodelay(true);
        let (mut reader, mut writer) = stream.into_split();

        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(256);
        let (shut_tx, _) = broadcast::channel::<()>(4);
        *self.outbound_tx.lock().await = Some(tx);
        *self.shutdown_tx.lock().await = Some(shut_tx.clone());

        let mut shut_writer = shut_tx.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shut_writer.recv() => break,
                    maybe_pkt = rx.recv() => {
                        match maybe_pkt {
                            Some(pkt) => {
                                if writer.write_all(&pkt).await.is_err() {
                                    break;
                                }
                            }
                            None => break,
                        }
                    }
                }
            }
        });

        let ctx_reader = Arc::clone(self);
        let mut shut_reader = shut_tx.subscribe();
        tokio::spawn(async move {
            let mut len_buf = [0u8; 4];
            loop {
                tokio::select! {
                    _ = shut_reader.recv() => break,
                    res = reader.read_exact(&mut len_buf) => {
                        if res.is_err() {
                            ctx_reader.handle_disconnect("TCP stream closed").await;
                            break;
                        }
                        let total_len = u32::from_be_bytes(len_buf) as usize;
                        if !(14..=64 * 1024 * 1024).contains(&total_len) {
                            ctx_reader.handle_disconnect("invalid TCP frame length").await;
                            break;
                        }
                        let mut frame = vec![0u8; total_len];
                        frame[..4].copy_from_slice(&len_buf);
                        if reader.read_exact(&mut frame[4..]).await.is_err() {
                            ctx_reader.handle_disconnect("EOF reading frame body").await;
                            break;
                        }
                        ctx_reader.handle_inbound_frame(&frame).await;
                    }
                }
            }
        });

        // Start 2-second TCP Alive heartbeat
        let ctx_alive = Arc::clone(self);
        let mut shut_alive = shut_tx.subscribe();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(2));
            loop {
                tokio::select! {
                    _ = shut_alive.recv() => break,
                    _ = ticker.tick() => {
                        let _ = ctx_alive.send_alive_once().await;
                    }
                }
            }
        });

        Ok(())
    }

    async fn handle_disconnect(&self, reason: &str) {
        let was_online = self.online.swap(false, Ordering::Relaxed);
        *self.outbound_tx.lock().await = None;
        self.pending_requests.clear();
        if was_online {
            let uin = self.uin().await;
            self.emit_event(BotEvent::Offline {
                uin,
                reason: reason.to_string(),
            });
        }
    }

    async fn handle_inbound_frame(&self, frame: &[u8]) {
        let d2_key = self.keystore.read().await.sigs.d2_key.clone();
        let svc = match parse_service_frame(frame, &d2_key) {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!("failed to parse outer service frame: {}", e);
                return;
            }
        };
        let sso = match parse_sso_packet(&svc.sso_payload) {
            Ok(p) => p,
            Err(e) => {
                tracing::debug!("failed to parse inner SSO packet: {}", e);
                return;
            }
        };

        if let Some((_, waiter)) = self.pending_requests.remove(&sso.sequence) {
            let _ = waiter.send(sso);
            return;
        }

        match sso.command.as_str() {
            "trpc.msg.olpush.OlPushService.MsgPush" => {
                if let Some(ev) = decode_msg_push(&sso.data, |uid| self.resolve_uin(uid)) {
                    if let BotEvent::Message(ref m) = ev {
                        self.register_identity(m.sender_uin, &m.sender_uid);
                    }
                    self.emit_event(ev);
                }
            }
            "trpc.qq_new_tech.status_svc.StatusService.KickNT" => {
                let reason = KickNtReq::decode(sso.data.as_slice())
                    .map(|k| format!("{}: {}", k.tips_title, k.tips_info))
                    .unwrap_or_else(|_| "Kicked by server".to_string());
                self.handle_disconnect(&reason).await;
            }
            _ => {}
        }
    }

    async fn send_alive_once(&self) -> Result<()> {
        let tx = self
            .outbound_tx
            .lock()
            .await
            .clone()
            .ok_or_else(|| NtqqError::Closed("not connected".to_string()))?;
        let seq = self.next_sequence();
        let ks = self.keystore.read().await;
        let sso = build_sso_protocol13(
            self.config.protocol,
            &ks,
            "Heartbeat.Alive",
            &build_alive_body(),
        );
        let frame =
            build_service_protocol13(EncryptType::NoEncrypt, ks.uin, seq, &ks.sigs.d2_key, &sso)?;
        drop(ks);
        tx.send(frame)
            .await
            .map_err(|_| NtqqError::Closed("writer task closed".to_string()))
    }

    pub async fn send_packet(
        &self,
        command: &str,
        body: Vec<u8>,
        encrypt_type: EncryptType,
    ) -> Result<SsoPacket> {
        let tx = self
            .outbound_tx
            .lock()
            .await
            .clone()
            .ok_or_else(|| NtqqError::Closed("TCP transport not connected".to_string()))?;

        let seq = self.next_sequence();
        let uin = self.uin().await;
        let sec_info = self
            .sign_provider
            .get_sec_sign(uin, command, seq, &body)
            .await?;

        let frame = {
            let ks = self.keystore.read().await;
            let sso = build_sso_protocol12(
                self.config.protocol,
                &self.app_info,
                &ks,
                seq,
                command,
                &body,
                sec_info,
            );
            build_service_protocol12(encrypt_type, ks.uin, &ks.sigs.d2, &ks.sigs.d2_key, &sso)?
        };

        let (wait_tx, wait_rx) = oneshot::channel();
        self.pending_requests.insert(seq, wait_tx);

        if let Err(e) = tx.send(frame).await {
            self.pending_requests.remove(&seq);
            return Err(NtqqError::Closed(format!("send failed: {e}")));
        }

        let pkt = match tokio::time::timeout(Duration::from_secs(15), wait_rx).await {
            Ok(Ok(pkt)) => pkt,
            Ok(Err(_)) => {
                return Err(NtqqError::Closed(format!(
                    "connection closed waiting for {command}"
                )));
            }
            Err(_) => {
                self.pending_requests.remove(&seq);
                return Err(NtqqError::Timeout(command.to_string()));
            }
        };

        if pkt.ret_code != 0 {
            return Err(NtqqError::Sso {
                code: pkt.ret_code,
                command: command.to_string(),
                extra: pkt.extra,
            });
        }

        Ok(pkt)
    }

    pub async fn fetch_qrcode(self: &Arc<Self>) -> Result<QrCodeFetchResult> {
        self.connect().await?;
        let req = {
            let ks = self.keystore.read().await;
            build_trans_emp_31(&self.app_info, &ks, None)?
        };
        let rsp = self
            .send_packet("wtlogin.trans_emp", req, EncryptType::EncryptEmpty)
            .await?;
        let mut ks = self.keystore.write().await;
        let res = parse_trans_emp_31(&mut ks, &rsp.data)?;
        drop(ks);

        self.emit_event(BotEvent::QrCodeGenerated {
            qr_url: res.qr_url.clone(),
            qr_svg: res.qr_svg.clone(),
        });
        Ok(res)
    }

    pub async fn query_qrcode_and_finalize(self: &Arc<Self>) -> Result<QrCodeQueryResult> {
        let req = {
            let ks = self.keystore.read().await;
            build_trans_emp_12(&self.app_info, &ks)?
        };
        let rsp = self
            .send_packet("wtlogin.trans_emp", req, EncryptType::EncryptEmpty)
            .await?;
        let query = {
            let mut ks = self.keystore.write().await;
            parse_trans_emp_12(&mut ks, &rsp.data)?
        };

        self.emit_event(BotEvent::QrCodeStateChanged {
            state: query.state,
            uin: query.uin,
        });

        if query.state == QrCodeState::Confirmed {
            let login_req = {
                let ks = self.keystore.read().await;
                build_wtlogin_0810_qrcode(&self.app_info, &ks)?
            };
            let login_rsp = self
                .send_packet("wtlogin.login", login_req, EncryptType::EncryptEmpty)
                .await?;
            {
                let mut ks = self.keystore.write().await;
                parse_wtlogin_0810(&mut ks, &login_rsp.data)?;
            }
            self.emit_event(BotEvent::KeystoreUpdated);
            self.register_online().await?;
        }

        Ok(query)
    }

    pub async fn session_or_easy_login(self: &Arc<Self>) -> Result<()> {
        self.connect().await?;
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(());
        }

        let (has_d2, has_a1) = {
            let ks = self.keystore.read().await;
            (ks.has_d2_session(), ks.has_easy_login_token())
        };

        if has_d2 && self.register_online().await.is_ok() {
            return Ok(());
        }

        if has_a1 {
            let kx_req = {
                let ks = self.keystore.read().await;
                build_key_exchange_request(&ks)?
            };
            let kx_rsp = self
                .send_packet(
                    "trpc.login.ecdh.EcdhService.SsoKeyExchange",
                    kx_req,
                    EncryptType::EncryptEmpty,
                )
                .await?;
            {
                let mut ks = self.keystore.write().await;
                parse_key_exchange_response(&mut ks, &kx_rsp.data)?;
            }

            let easy_req = {
                let ks = self.keystore.read().await;
                build_easy_login_request(self.config.protocol, &self.app_info, &ks)?
            };
            let easy_rsp = self
                .send_packet(
                    "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLogin",
                    easy_req,
                    EncryptType::EncryptEmpty,
                )
                .await?;
            let outcome = {
                let mut ks = self.keystore.write().await;
                parse_easy_login_response(&mut ks, &easy_rsp.data)?
            };
            if matches!(outcome, EasyLoginOutcome::Success) {
                self.emit_event(BotEvent::KeystoreUpdated);
                return self.register_online().await;
            }
        }

        Err(NtqqError::Auth(
            "no valid D2/A1 session available; QR code login required".to_string(),
        ))
    }

    async fn register_online(self: &Arc<Self>) -> Result<()> {
        let req = {
            let ks = self.keystore.read().await;
            build_sso_info_sync(self.config.protocol, &self.app_info, &ks)
        };
        let rsp = self
            .send_packet(
                "trpc.msg.register_proxy.RegisterProxy.SsoInfoSync",
                req,
                EncryptType::EncryptD2Key,
            )
            .await?;
        parse_sso_info_sync(&rsp.data)?;

        let (uin, uid, nickname) = {
            let ks = self.keystore.read().await;
            let nick = ks
                .info
                .as_ref()
                .map(|i| i.name.clone())
                .unwrap_or_else(|| ks.uin.to_string());
            (ks.uin, ks.uid.clone(), nick)
        };
        self.register_identity(uin, &uid);
        let already_online = self.online.swap(true, Ordering::Relaxed);

        // Start 270s SsoHeartBeat loop once per online transition
        if !already_online && let Some(shut_tx) = self.shutdown_tx.lock().await.clone() {
            let ctx_hb = Arc::clone(self);
            let mut shut_hb = shut_tx.subscribe();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(270));
                ticker.tick().await;
                loop {
                    tokio::select! {
                        _ = shut_hb.recv() => break,
                        _ = ticker.tick() => {
                            if !ctx_hb.is_online() {
                                break;
                            }
                            let _ = ctx_hb
                                .send_packet(
                                    "trpc.qq_new_tech.status_svc.StatusService.SsoHeartBeat",
                                    build_sso_heartbeat(),
                                    EncryptType::EncryptD2Key,
                                )
                                .await;
                        }
                    }
                }
            });
        }

        let _ = self.fetch_friends(true).await;
        let _ = self.fetch_groups(true).await;

        self.emit_event(BotEvent::Online { uin, nickname });
        Ok(())
    }

    pub async fn shutdown(&self) {
        if self.is_online() && self.mode == BotRuntimeMode::Network {
            let req = {
                let ks = self.keystore.read().await;
                build_unregister(&self.app_info, &ks)
            };
            let _ = self
                .send_packet(
                    "trpc.qq_new_tech.status_svc.StatusService.UnRegister",
                    req,
                    EncryptType::EncryptD2Key,
                )
                .await;
        }
        if let Some(shut) = self.shutdown_tx.lock().await.take() {
            let _ = shut.send(());
        }
        self.handle_disconnect("manual shutdown").await;
    }

    // High-level Contacts / Groups / Messaging / Operations

    pub async fn fetch_friends(&self, force_refresh: bool) -> Result<Vec<FriendEntry>> {
        if (self.mode == BotRuntimeMode::Sandbox || !force_refresh) && !self.friends.is_empty() {
            return Ok(self.friends.iter().map(|e| e.value().clone()).collect());
        }

        let mut cookie = None;
        let mut all = Vec::new();
        loop {
            let cmd = oidb_command_name(0xfd4, 1);
            let rsp = self
                .send_packet(
                    &cmd,
                    build_fetch_friends_oidb(cookie),
                    EncryptType::EncryptD2Key,
                )
                .await?;
            let (batch, next) = parse_fetch_friends_oidb(&rsp.data)?;
            for f in batch {
                self.register_identity(f.uin, &f.uid);
                self.friends.insert(f.uin, f.clone());
                all.push(f);
            }
            if next.is_none() {
                break;
            }
            cookie = next;
        }
        Ok(all)
    }

    pub async fn fetch_groups(&self, force_refresh: bool) -> Result<Vec<GroupEntry>> {
        if (self.mode == BotRuntimeMode::Sandbox || !force_refresh) && !self.groups.is_empty() {
            return Ok(self.groups.iter().map(|e| e.value().clone()).collect());
        }

        let cmd = oidb_command_name(0xfe5, 2);
        let rsp = self
            .send_packet(&cmd, build_fetch_groups_oidb(), EncryptType::EncryptD2Key)
            .await?;
        let list = parse_fetch_groups_oidb(&rsp.data)?;
        for g in &list {
            self.groups.insert(g.group_id, g.clone());
        }
        Ok(list)
    }

    pub async fn fetch_group_members(
        &self,
        group_id: i64,
        force_refresh: bool,
    ) -> Result<Vec<GroupMemberEntry>> {
        if self.mode == BotRuntimeMode::Sandbox || !force_refresh {
            let cached: Vec<GroupMemberEntry> = self
                .group_members
                .iter()
                .filter(|e| e.key().0 == group_id)
                .map(|e| e.value().clone())
                .collect();
            if !cached.is_empty() || self.mode == BotRuntimeMode::Sandbox {
                return Ok(cached);
            }
        }

        let mut cookie = None;
        let mut all = Vec::new();
        loop {
            let cmd = oidb_command_name(0xfe7, 3);
            let rsp = self
                .send_packet(
                    &cmd,
                    build_fetch_group_members_oidb(group_id, cookie),
                    EncryptType::EncryptD2Key,
                )
                .await?;
            let (batch, next) = parse_fetch_group_members_oidb(group_id, &rsp.data)?;
            for m in batch {
                self.register_identity(m.uin, &m.uid);
                self.group_members.insert((group_id, m.uin), m.clone());
                all.push(m);
            }
            if next.is_none() {
                break;
            }
            cookie = next;
        }
        Ok(all)
    }

    pub async fn fetch_stranger_info(&self, uin: i64) -> Result<StrangerProfile> {
        if self.mode == BotRuntimeMode::Sandbox {
            if let Some(f) = self.friends.get(&uin) {
                return Ok(StrangerProfile {
                    uin: f.uin,
                    uid: f.uid.clone(),
                    nickname: f.nickname.clone(),
                    remark: f.remark.clone(),
                    signature: f.signature.clone(),
                    qid: f.qid.clone(),
                    sex: f.sex.clone(),
                    age: f.age,
                    level: 36,
                    reg_time: 1_600_000_000,
                });
            }
            return Ok(StrangerProfile {
                uin,
                uid: format!("u_sandbox_{uin}"),
                nickname: format!("User-{uin}"),
                remark: String::new(),
                signature: String::new(),
                qid: String::new(),
                sex: "unknown".to_string(),
                age: 0,
                level: 12,
                reg_time: 1_650_000_000,
            });
        }

        let uid_hint = self
            .uid_by_uin
            .get(&uin)
            .map(|v| v.clone())
            .unwrap_or_default();
        let cmd = oidb_command_name(0xfe1, 2);
        let rsp = self
            .send_packet(
                &cmd,
                build_fetch_stranger_by_uin_oidb(uin),
                EncryptType::EncryptD2Key,
            )
            .await?;
        parse_fetch_stranger_oidb(uin, &uid_hint, &rsp.data)
    }

    async fn ensure_highway_session(&self) -> Result<HighwaySession> {
        if let Some(s) = self.highway_session.lock().await.clone() {
            return Ok(s);
        }
        let req = {
            let ks = self.keystore.read().await;
            build_highway_session_req(&ks)
        };
        let rsp = self
            .send_packet("HttpConn.0x6ff_501", req, EncryptType::EncryptD2Key)
            .await?;
        let sess = parse_highway_session_rsp(self.uin().await, &rsp.data)?;
        *self.highway_session.lock().await = Some(sess.clone());
        Ok(sess)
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
        let (oidb_cmd, oidb_svc, req) =
            build_ntv2_upload_oidb(kind, group_id, target_uid, bytes, ext);
        let sso_cmd = oidb_command_name(oidb_cmd, oidb_svc);
        let upload_rsp = self
            .send_packet(&sso_cmd, req, EncryptType::EncryptD2Key)
            .await?;

        let hw = self.ensure_highway_session().await?;
        let ks = self.keystore.read().await.clone();
        let msg_info_pb = upload_ntv2_via_highway(
            &self.http_client,
            &self.app_info,
            &ks,
            &hw,
            (
                kind.highway_command_id(is_group),
                self.config.highway_chunk_size,
            ),
            &upload_rsp.data,
            bytes,
        )
        .await?;

        Ok(Elem {
            common_elem: Some(CommonElem {
                service_type: 48,
                pb_elem: msg_info_pb,
                business_type: kind.common_elem_biz_type(is_group),
            }),
            ..Default::default()
        })
    }

    pub async fn resolve_media_url(&self, file_uuid: &str) -> Result<String> {
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(format!(
                "https://multimedia.nt.qq.com.cn/download?uuid={file_uuid}"
            ));
        }
        let (cmd, svc, req) = build_ntv2_download_by_uuid_oidb(file_uuid)?;
        let rsp = self
            .send_packet(&oidb_command_name(cmd, svc), req, EncryptType::EncryptD2Key)
            .await?;
        parse_ntv2_download_url(&rsp.data)
    }

    pub async fn send_message(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        elements: &[MessageElement],
    ) -> Result<SendMessageResult> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;

        if self.mode == BotRuntimeMode::Sandbox {
            let seq = self.sandbox_seq.fetch_add(1, Ordering::Relaxed);
            return Ok(SendMessageResult {
                sequence: seq,
                client_sequence: seq,
                random: rand::random(),
                timestamp: now,
            });
        }

        let peer_uid = if group_id.is_none() {
            if let Some(uid_target) = user_id {
                Some(self.resolve_uid(uid_target).await?)
            } else {
                None
            }
        } else {
            None
        };

        // Pack standard text/face/at/reply/json/forward elements
        let elems = pack_elements(elements);
        let (req, client_sequence, random) =
            build_pb_send_msg(group_id, user_id, peer_uid.as_deref(), elems);
        let rsp = self
            .send_packet("MessageSvc.PbSendMsg", req, EncryptType::EncryptD2Key)
            .await?;
        let (sequence, send_time) = parse_pb_send_msg(&rsp.data)?;
        Ok(SendMessageResult {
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
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(());
        }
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
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(());
        }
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

    pub async fn get_group_history(
        &self,
        group_id: i64,
        start_seq: u64,
        end_seq: u64,
    ) -> Result<Vec<IncomingMessage>> {
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(Vec::new());
        }
        let req = build_get_group_msg(group_id, start_seq, end_seq);
        let rsp = self
            .send_packet(
                "trpc.msg.register_proxy.RegisterProxy.SsoGetGroupMsg",
                req,
                EncryptType::EncryptD2Key,
            )
            .await?;
        let raw_msgs = parse_get_group_msg(&rsp.data)?;
        Ok(raw_msgs
            .iter()
            .filter_map(|m| decode_common_message(m, |uid| self.resolve_uin(uid)))
            .collect())
    }

    pub async fn get_private_history(
        &self,
        peer_uin: i64,
        start_seq: u64,
        end_seq: u64,
    ) -> Result<Vec<IncomingMessage>> {
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(Vec::new());
        }
        let peer_uid = self.resolve_uid(peer_uin).await?;
        let req = build_get_c2c_msg(peer_uin, &peer_uid, start_seq, end_seq);
        let rsp = self
            .send_packet(
                "trpc.msg.register_proxy.RegisterProxy.SsoGetC2cMsg",
                req,
                EncryptType::EncryptD2Key,
            )
            .await?;
        let raw_msgs = parse_get_c2c_msg(&rsp.data)?;
        Ok(raw_msgs
            .iter()
            .filter_map(|m| decode_common_message(m, |uid| self.resolve_uin(uid)))
            .collect())
    }

    pub async fn upload_forward_messages(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        nodes: &[ForwardNode],
    ) -> Result<String> {
        if self.mode == BotRuntimeMode::Sandbox {
            let res_id = format!(
                "res_sandbox_{}",
                self.sandbox_seq.fetch_add(1, Ordering::Relaxed)
            );
            self.forward_cache.insert(res_id.clone(), nodes.to_vec());
            return Ok(res_id);
        }

        let peer_uid = if let Some(u) = user_id {
            self.resolve_uid(u).await.unwrap_or_default()
        } else {
            self.keystore.read().await.uid.clone()
        };
        let req = build_long_msg_send(self.config.protocol, group_id, &peer_uid, nodes)?;
        let rsp = self
            .send_packet(
                "trpc.group.long_msg_interface.MsgService.SsoSendLongMsg",
                req,
                EncryptType::EncryptD2Key,
            )
            .await?;
        let res_id = parse_long_msg_send(&rsp.data)?;
        self.forward_cache.insert(res_id.clone(), nodes.to_vec());
        Ok(res_id)
    }

    pub async fn download_forward_messages(&self, res_id: &str) -> Result<Vec<ForwardNode>> {
        if let Some(cached) = self.forward_cache.get(res_id) {
            return Ok(cached.clone());
        }
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(Vec::new());
        }

        let self_uid = self.keystore.read().await.uid.clone();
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
                let inc = decode_common_message(m, |uid| self.resolve_uin(uid))?;
                Some(ForwardNode {
                    sender_id: inc.sender_uin,
                    sender_name: inc.sender_name,
                    time: inc.time,
                    elements: inc.elements,
                })
            })
            .collect();
        self.forward_cache.insert(res_id.to_string(), nodes.clone());
        Ok(nodes)
    }

    pub async fn set_group_kick(
        &self,
        group_id: i64,
        user_id: i64,
        reject_add_request: bool,
    ) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            self.group_members.remove(&(group_id, user_id));
            return Ok(());
        }
        let uid = self.resolve_uid(user_id).await?;
        self.send_packet(
            &oidb_command_name(0x8a0, 1),
            build_kick_member_oidb(group_id, &uid, reject_add_request),
            EncryptType::EncryptD2Key,
        )
        .await?;
        self.group_members.remove(&(group_id, user_id));
        Ok(())
    }

    pub async fn set_group_ban(&self, group_id: i64, user_id: i64, duration: u32) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            if let Some(mut m) = self.group_members.get_mut(&(group_id, user_id)) {
                m.shut_up_timestamp = if duration == 0 {
                    0
                } else {
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64
                        + duration as i64
                };
            }
            return Ok(());
        }
        let uid = self.resolve_uid(user_id).await?;
        self.send_packet(
            &oidb_command_name(0x1253, 1),
            build_mute_member_oidb(group_id, &uid, duration),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn set_group_whole_ban(&self, group_id: i64, enable: bool) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            if let Some(mut g) = self.groups.get_mut(&group_id) {
                g.all_shut_up = enable;
            }
            return Ok(());
        }
        self.send_packet(
            &oidb_command_name(0x89a, 0),
            build_whole_mute_oidb(group_id, enable),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn set_group_name(&self, group_id: i64, group_name: &str) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            if let Some(mut g) = self.groups.get_mut(&group_id) {
                g.group_name = group_name.to_string();
            }
            return Ok(());
        }
        self.send_packet(
            &oidb_command_name(0x89a, 15),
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
        if self.mode == BotRuntimeMode::Sandbox {
            if let Some(mut m) = self.group_members.get_mut(&(group_id, user_id)) {
                m.card = card.to_string();
            }
            return Ok(());
        }
        let uid = self.resolve_uid(user_id).await?;
        self.send_packet(
            &oidb_command_name(0x8fc, 3),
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
        if self.mode == BotRuntimeMode::Sandbox {
            if let Some(mut m) = self.group_members.get_mut(&(group_id, user_id)) {
                m.special_title = title.to_string();
            }
            return Ok(());
        }
        let uid = self.resolve_uid(user_id).await?;
        self.send_packet(
            &oidb_command_name(0x8fc, 2),
            build_set_special_title_oidb(group_id, &uid, title),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn set_group_admin(&self, group_id: i64, user_id: i64, enable: bool) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            if let Some(mut m) = self.group_members.get_mut(&(group_id, user_id)) {
                m.role = if enable {
                    GroupRole::Admin
                } else {
                    GroupRole::Member
                };
            }
            return Ok(());
        }
        let uid = self.resolve_uid(user_id).await?;
        self.send_packet(
            &oidb_command_name(0x1096, 1),
            build_set_group_admin_oidb(group_id, &uid, enable),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn set_group_leave(&self, group_id: i64) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            self.groups.remove(&group_id);
            return Ok(());
        }
        self.send_packet(
            &oidb_command_name(0x1097, 1),
            build_leave_group_oidb(group_id),
            EncryptType::EncryptD2Key,
        )
        .await?;
        self.groups.remove(&group_id);
        Ok(())
    }

    pub async fn set_group_reaction(
        &self,
        group_id: i64,
        msg_seq: u64,
        code: &str,
        is_add: bool,
    ) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(());
        }
        let (svc, req) = build_group_reaction_oidb(group_id, msg_seq, code, is_add);
        self.send_packet(
            &oidb_command_name(0x9082, svc),
            req,
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn send_poke(&self, target_uin: i64, group_id: Option<i64>) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            let sender_uin = self.uin().await;
            self.emit_event(BotEvent::Poke {
                group_id,
                sender_uin,
                target_uin,
                action: "戳了戳".to_string(),
                suffix: String::new(),
                time: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64,
            });
            return Ok(());
        }
        self.send_packet(
            &oidb_command_name(0xed3, 1),
            build_send_nudge_oidb(target_uin, group_id),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn send_like(&self, target_uin: i64, times: u32) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(());
        }
        let uid = self.resolve_uid(target_uin).await?;
        self.send_packet(
            &oidb_command_name(0x7e5, 104),
            build_send_like_oidb(&uid, times),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn get_group_notifications(&self, count: u64) -> Result<Vec<GroupNotificationEntry>> {
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(Vec::new());
        }
        let rsp = self
            .send_packet(
                &oidb_command_name(0x10c0, 1),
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
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(());
        }
        // flag format: "{group_id}:{seq}:{add|invite}"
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
            &oidb_command_name(0x10c8, 1),
            build_handle_group_notif_oidb(group_id, seq, is_invite, approve, reason),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn handle_friend_request(&self, flag: &str, approve: bool) -> Result<()> {
        if self.mode == BotRuntimeMode::Sandbox {
            return Ok(());
        }
        // flag format: "{uin}:{source_uid}" or raw uid
        let uid = if let Some((_, rhs)) = flag.split_once(':') {
            rhs.to_string()
        } else if let Ok(uin) = flag.parse::<i64>() {
            self.resolve_uid(uin).await?
        } else {
            flag.to_string()
        };

        self.send_packet(
            &oidb_command_name(0xb5d, 44),
            build_handle_friend_req_oidb(&uid, approve),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_sandbox_bot_context_lifecycle_and_ops() {
        let ctx = BotContext::new(
            BotConfig::default(),
            BotKeystore::new_random(),
            BotRuntimeMode::Sandbox,
        );
        ctx.connect().await.unwrap();
        assert!(ctx.is_online());

        let friends = ctx.fetch_friends(false).await.unwrap();
        assert_eq!(friends.len(), 2);

        let groups = ctx.fetch_groups(false).await.unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].group_id, 888_001);

        let send_res = ctx
            .send_message(
                Some(888_001),
                None,
                &[MessageElement::Text {
                    text: "ping".to_string(),
                }],
            )
            .await
            .unwrap();
        assert!(send_res.sequence >= 1000);

        ctx.set_group_card(888_001, 20001, "NewAliceCard")
            .await
            .unwrap();
        let members = ctx.fetch_group_members(888_001, false).await.unwrap();
        let alice = members.iter().find(|m| m.uin == 20001).unwrap();
        assert_eq!(alice.card, "NewAliceCard");

        ctx.shutdown().await;
        assert!(!ctx.is_online());
    }
}
