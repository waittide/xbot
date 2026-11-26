use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use prost::Message;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, RwLock, broadcast, mpsc, oneshot};
use xbot_domain::{
    DomainEvent, ForwardNode, FriendProfile, GroupMemberProfile, GroupProfile, GroupRole,
    GroupSystemNotification, MessageElement, MessageReceipt, StrangerProfile,
};

use crate::app_info::{BotAppInfo, BotConfig, Protocols};
use crate::crypto::hash::gtk_csrf;
use crate::error::{NtqqError, Result};
use crate::frame::oidb::oidb_command_name;
use crate::frame::service::{
    EncryptType, build_service_protocol12, build_service_protocol13, parse_service_frame,
};
use crate::frame::sso::{SsoPacket, build_sso_protocol12, build_sso_protocol13, parse_sso_packet};
use crate::keystore::BotKeystore;
use crate::message::{DecodedPush, decode_common_message, decode_msg_push, pack_elements};
use crate::proto::login::KickNtReq;
use crate::proto::message::{CommonElem, Elem};
use crate::services::{
    CaptchaTicket, EasyLoginOutcome, HighwaySession, HighwayUploadContext, MediaKind,
    NtLoginOutcome, build_alive_body, build_c2c_recall, build_easy_login_request,
    build_fetch_friends_oidb, build_fetch_group_members_oidb, build_fetch_group_notifs_oidb,
    build_fetch_groups_oidb, build_fetch_stranger_by_uin_oidb, build_friend_file_send_msg,
    build_group_file_highway_ext, build_group_file_send_oidb, build_group_fs_download_oidb,
    build_group_fs_upload_oidb, build_group_reaction_oidb, build_group_recall,
    build_handle_friend_req_oidb, build_handle_group_notif_oidb, build_highway_session_req,
    build_key_exchange_request, build_kick_member_oidb, build_leave_group_oidb,
    build_long_msg_recv, build_long_msg_send, build_mute_member_oidb,
    build_new_device_login_request, build_ntv2_download_by_uuid_oidb, build_ntv2_upload_oidb,
    build_offline_file_highway_ext, build_offline_file_upload_oidb, build_password_login_request,
    build_pb_send_msg, build_send_like_oidb, build_send_nudge_oidb, build_set_group_admin_oidb,
    build_set_group_name_oidb, build_set_member_card_oidb, build_set_special_title_oidb,
    build_sso_heartbeat, build_sso_info_sync, build_unregister, build_whole_mute_oidb,
    parse_easy_login_response, parse_fetch_friends_oidb, parse_fetch_group_members_oidb,
    parse_fetch_group_notifs_oidb, parse_fetch_groups_oidb, parse_fetch_stranger_oidb,
    parse_group_file_send_oidb, parse_group_fs_download_url, parse_group_fs_upload_oidb,
    parse_highway_session_rsp, parse_key_exchange_response, parse_long_msg_recv,
    parse_long_msg_send, parse_new_device_login_response, parse_ntv2_download_url,
    parse_offline_file_upload_oidb, parse_password_login_response, parse_pb_send_msg,
    parse_sso_info_sync, resolve_media_input, upload_chunks_to_highway, upload_ntv2_via_highway,
};
use crate::sign::{BotSignProvider, DefaultSignProvider, SignRequestContext};
use crate::wtlogin::{
    QrCodeFetchResult, QrCodeQueryResult, QrCodeState, build_trans_emp_12, build_trans_emp_31,
    build_wtlogin_0810_qrcode, parse_trans_emp_12, parse_trans_emp_31, parse_wtlogin_0810,
};

pub const MSF_HOST_IPV4: &str = "msfwifi.3g.qq.com:8080";
pub const MSF_HOST_IPV6: &str = "msfwifiv6.3g.qq.com:14000";
const MAX_FORWARD_CACHE: usize = 1_024;
const MAX_MEDIA_UUID_CACHE: usize = 4_096;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub struct NtqqClient {
    pub config: BotConfig,
    pub app_info: RwLock<BotAppInfo>,
    app_info_synced: AtomicBool,
    app_info_sync_lock: Mutex<()>,
    pub keystore: RwLock<BotKeystore>,
    sign_provider: Arc<dyn BotSignProvider>,
    http_client: reqwest::Client,
    seq_counter: AtomicI32,
    online: AtomicBool,
    connected_at: AtomicI64,
    outbound_tx: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    shutdown_tx: Mutex<Option<broadcast::Sender<()>>>,
    pending_requests: Arc<DashMap<i32, oneshot::Sender<SsoPacket>>>,
    event_tx: broadcast::Sender<DomainEvent>,
    pub uid_by_uin: DashMap<i64, String>,
    pub uin_by_uid: DashMap<String, i64>,
    pub friends: DashMap<i64, FriendProfile>,
    pub groups: DashMap<i64, GroupProfile>,
    pub group_members: DashMap<(i64, i64), GroupMemberProfile>,
    pub forward_cache: DashMap<String, Vec<ForwardNode>>,
    pub media_uuid_by_file: DashMap<String, String>,
    highway_session: Mutex<Option<HighwaySession>>,
}

impl std::fmt::Debug for NtqqClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NtqqClient")
            .field("protocol", &self.config.protocol)
            .field("online", &self.is_online())
            .finish()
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
            Arc::new(DefaultSignProvider::from_config_or_env(
                config.sign_url.as_deref(),
                config.sign_token.as_deref(),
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
            seq_counter: AtomicI32::new(5_000_000),
            online: AtomicBool::new(false),
            connected_at: AtomicI64::new(0),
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
            media_uuid_by_file: DashMap::new(),
            highway_session: Mutex::new(None),
        })
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.http_client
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
            tracing::info!(
                current_version = %info.current_version,
                app_client_version = info.app_client_version,
                sub_app_id = info.sub_app_id,
                qua = %info.qua,
                "Synced Linux BotAppInfo from SignServer /appinfo"
            );
        }
        self.app_info_synced.store(true, Ordering::Release);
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

    fn next_sequence(&self) -> i32 {
        self.seq_counter
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                let next = if cur >= 9_900_000 { 5_000_000 } else { cur + 1 };
                Some(next)
            })
            .unwrap_or(5_000_000)
    }

    pub async fn connect_transport(self: &Arc<Self>) -> Result<()> {
        if self.outbound_tx.lock().await.is_some() {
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

        let stream = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr))
            .await
            .map_err(|_| NtqqError::Timeout(format!("TCP connect to {addr}")))??;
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
                        if ctx_alive.send_alive_once().await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

        Ok(())
    }

    async fn handle_disconnect(&self, reason: &str) {
        let was_online = self.online.swap(false, Ordering::SeqCst);
        self.connected_at.store(0, Ordering::SeqCst);
        *self.outbound_tx.lock().await = None;
        self.pending_requests.clear();
        if was_online {
            let bot_id = self.uin().await;
            self.emit_event(DomainEvent::Offline {
                bot_id,
                reason: reason.to_string(),
            });
        }
    }

    async fn handle_inbound_frame(self: &Arc<Self>, frame: &[u8]) {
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
                let this = Arc::clone(self);
                let push_data = sso.data;
                tokio::spawn(async move {
                    this.process_msg_push(&push_data).await;
                });
            }
            "trpc.qq_new_tech.status_svc.StatusService.KickNT" => {
                let reason = KickNtReq::decode(sso.data.as_slice())
                    .map(|k| {
                        if k.tips_title.is_empty() {
                            k.tips_info
                        } else {
                            format!("{}: {}", k.tips_title, k.tips_info)
                        }
                    })
                    .unwrap_or_else(|_| "Kicked by server".to_string());
                if let Some(shut) = self.shutdown_tx.lock().await.take() {
                    let _ = shut.send(());
                }
                self.handle_disconnect(&reason).await;
            }
            _ => {}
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
                // Best-effort resolve fresh CDN URLs for media elements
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
        let (uin, guid) = {
            let ks = self.keystore.read().await;
            (ks.uin, ks.guid.clone())
        };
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

        let frame = {
            let ks = self.keystore.read().await;
            let sso = build_sso_protocol12(
                self.config.protocol,
                &app_info,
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

    pub async fn key_exchange(&self) -> Result<()> {
        let req = {
            let ks = self.keystore.read().await;
            build_key_exchange_request(&ks)?
        };
        let rsp = self
            .send_packet(
                "trpc.login.ecdh.EcdhService.SsoKeyExchange",
                req,
                EncryptType::EncryptEmpty,
            )
            .await?;
        let mut ks = self.keystore.write().await;
        parse_key_exchange_response(&mut ks, &rsp.data)
    }

    pub async fn fetch_qrcode(self: &Arc<Self>) -> Result<QrCodeFetchResult> {
        self.ensure_app_info_synced().await;
        self.connect_transport().await?;
        let app_info = self.app_info_snapshot().await;
        let req = {
            let ks = self.keystore.read().await;
            build_trans_emp_31(&app_info, &ks, None)?
        };
        let rsp = self
            .send_packet("wtlogin.trans_emp", req, EncryptType::EncryptEmpty)
            .await?;
        let mut ks = self.keystore.write().await;
        parse_trans_emp_31(&mut ks, &rsp.data)
    }

    pub async fn poll_qrcode_and_finalize(
        self: &Arc<Self>,
        data_dir: &Path,
    ) -> Result<QrCodeQueryResult> {
        let app_info = self.app_info_snapshot().await;
        let req = {
            let ks = self.keystore.read().await;
            build_trans_emp_12(&app_info, &ks)?
        };
        let rsp = self
            .send_packet("wtlogin.trans_emp", req, EncryptType::EncryptEmpty)
            .await?;
        let query = {
            let mut ks = self.keystore.write().await;
            parse_trans_emp_12(&mut ks, &rsp.data)?
        };

        if query.state == QrCodeState::Confirmed {
            let login_req = {
                let ks = self.keystore.read().await;
                build_wtlogin_0810_qrcode(&app_info, &ks)?
            };
            let login_rsp = self
                .send_packet("wtlogin.login", login_req, EncryptType::EncryptEmpty)
                .await?;
            let uin = {
                let mut ks = self.keystore.write().await;
                parse_wtlogin_0810(&mut ks, &login_rsp.data)?;
                ks.save_to_dir(data_dir, ks.uin)?;
                ks.uin
            };
            let _ = uin;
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
        self.ensure_app_info_synced().await;
        self.connect_transport().await?;
        let has_kx = self
            .keystore
            .read()
            .await
            .state
            .key_exchange_session
            .is_some();
        if !has_kx {
            self.key_exchange().await?;
        }

        let app_info = self.app_info_snapshot().await;
        let req = {
            let ks = self.keystore.read().await;
            build_password_login_request(
                self.config.protocol,
                &app_info,
                &ks,
                password_md5,
                captcha,
            )?
        };
        let rsp = self
            .send_packet(
                "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLogin",
                req,
                EncryptType::EncryptEmpty,
            )
            .await?;
        let outcome = {
            let mut ks = self.keystore.write().await;
            let out = parse_password_login_response(&mut ks, &rsp.data)?;
            if matches!(out, NtLoginOutcome::Success) {
                ks.save_to_dir(data_dir, ks.uin)?;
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
        self.ensure_app_info_synced().await;
        let app_info = self.app_info_snapshot().await;
        let req = {
            let ks = self.keystore.read().await;
            build_new_device_login_request(self.config.protocol, &app_info, &ks, succ_sig)?
        };
        let rsp = self
            .send_packet(
                "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLoginNewDevice",
                req,
                EncryptType::EncryptEmpty,
            )
            .await?;
        let outcome = {
            let mut ks = self.keystore.write().await;
            let out = parse_new_device_login_response(&mut ks, &rsp.data)?;
            if matches!(out, NtLoginOutcome::Success) {
                ks.save_to_dir(data_dir, ks.uin)?;
            }
            out
        };

        if matches!(outcome, NtLoginOutcome::Success) {
            self.register_online(false).await?;
        }
        Ok(outcome)
    }

    /// Reconnects using persisted `D2+A2` (`InfoSync`) or PC `A1` (`KeyExchange` -> `EasyLogin` -> `InfoSync`).
    pub async fn session_or_easy_login(self: &Arc<Self>, data_dir: &Path) -> Result<()> {
        let (has_d2, has_a1, bot_id) = {
            let ks = self.keystore.read().await;
            (ks.has_d2_session(), ks.has_easy_login_token(), ks.uin)
        };

        if !has_d2 && !has_a1 {
            return Err(NtqqError::Auth(
                "未找到有效的 QQ 会话凭据 (D2/A1)，请在控制台使用手机扫码或账号密码完成登录验证"
                    .to_string(),
            ));
        }

        self.ensure_app_info_synced().await;
        self.connect_transport().await?;

        if has_d2 && self.register_online(true).await.is_ok() {
            return Ok(());
        }

        if has_a1 {
            if let Err(e) = self.key_exchange().await {
                self.shutdown().await;
                return Err(e);
            }

            let app_info = self.app_info_snapshot().await;
            let easy_req = {
                let ks = self.keystore.read().await;
                match build_easy_login_request(self.config.protocol, &app_info, &ks) {
                    Ok(r) => r,
                    Err(e) => {
                        drop(ks);
                        self.shutdown().await;
                        return Err(e);
                    }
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
                    self.shutdown().await;
                    return Err(e);
                }
            };

            let outcome = {
                let mut ks = self.keystore.write().await;
                match parse_easy_login_response(&mut ks, &easy_rsp.data) {
                    Ok(out) => {
                        if matches!(out, EasyLoginOutcome::Success) {
                            let _ = ks.save_to_dir(data_dir, bot_id);
                        }
                        out
                    }
                    Err(e) => {
                        drop(ks);
                        self.shutdown().await;
                        return Err(e);
                    }
                }
            };

            match outcome {
                EasyLoginOutcome::Success => {
                    if let Err(e) = self.register_online(true).await {
                        self.shutdown().await;
                        return Err(e);
                    }
                    return Ok(());
                }
                EasyLoginOutcome::UnusualDevice { .. } => {
                    self.shutdown().await;
                    return Err(NtqqError::Auth(
                        "QQ 触发非常用设备安全校验 (LOGIN_ERROR_UNUSUAL_DEVICE)，请在控制台通过扫码或密码验证重新登录"
                            .to_string(),
                    ));
                }
            }
        }

        self.shutdown().await;
        Err(NtqqError::Auth(
            "QQ 会话凭据已过期且快捷登录失败，请在控制台使用扫码或密码验证重新登录".to_string(),
        ))
    }

    pub async fn register_online(self: &Arc<Self>, emit_online_event: bool) -> Result<()> {
        let app_info = self.app_info_snapshot().await;
        let req = {
            let ks = self.keystore.read().await;
            build_sso_info_sync(self.config.protocol, &app_info, &ks)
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
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| ks.uin.to_string());
            (ks.uin, ks.uid.clone(), nick)
        };
        self.register_identity(uin, &uid);
        self.connected_at.store(now_secs(), Ordering::SeqCst);
        let already_online = self.online.swap(true, Ordering::SeqCst);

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

        // Warm friend & group caches in background without blocking login completion
        let bg = Arc::clone(self);
        tokio::spawn(async move {
            let _ = bg.fetch_friends(true).await;
            let _ = bg.fetch_groups(true).await;
        });

        if emit_online_event {
            self.emit_event(DomainEvent::Online {
                bot_id: uin,
                nickname,
            });
        }
        Ok(())
    }

    pub async fn shutdown(&self) {
        if self.is_online() {
            let app_info = self.app_info_snapshot().await;
            let req = {
                let ks = self.keystore.read().await;
                build_unregister(&app_info, &ks)
            };
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                self.send_packet(
                    "trpc.qq_new_tech.status_svc.StatusService.UnRegister",
                    req,
                    EncryptType::EncryptD2Key,
                ),
            )
            .await;
        }
        if let Some(shut) = self.shutdown_tx.lock().await.take() {
            let _ = shut.send(());
        }
        self.handle_disconnect("manual shutdown").await;
    }

    // Contacts / Groups / Messaging / Operations

    pub async fn fetch_friends(&self, force_refresh: bool) -> Result<Vec<FriendProfile>> {
        if !force_refresh && !self.friends.is_empty() {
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
            for rec in batch {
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
        Ok(all)
    }

    pub async fn fetch_groups(&self, force_refresh: bool) -> Result<Vec<GroupProfile>> {
        if !force_refresh && !self.groups.is_empty() {
            return Ok(self.groups.iter().map(|e| e.value().clone()).collect());
        }

        let cmd = oidb_command_name(0xfe5, 2);
        let rsp = self
            .send_packet(&cmd, build_fetch_groups_oidb(), EncryptType::EncryptD2Key)
            .await?;
        let list = parse_fetch_groups_oidb(&rsp.data)?;
        let mut out = Vec::with_capacity(list.len());
        for g in list {
            self.groups.insert(g.profile.group_id, g.profile.clone());
            out.push(g.profile);
        }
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
            for rec in batch {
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
        Ok(all)
    }

    pub async fn fetch_stranger_info(&self, uin: i64) -> Result<StrangerProfile> {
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
        let profile = parse_fetch_stranger_oidb(uin, &uid_hint, &rsp.data)?;
        self.register_identity(profile.user_id, &profile.uid);
        Ok(profile)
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
        let app_info = self.app_info_snapshot().await;
        let msg_info_pb = upload_ntv2_via_highway(
            &self.http_client,
            &app_info,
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

    async fn upload_and_send_group_file(
        &self,
        group_id: i64,
        file_name: &str,
        file_bytes: &[u8],
    ) -> Result<MessageReceipt> {
        let rsp = self
            .send_packet(
                &oidb_command_name(0x6d6, 0),
                build_group_fs_upload_oidb(group_id, file_name, file_bytes),
                EncryptType::EncryptD2Key,
            )
            .await?;
        let ticket = parse_group_fs_upload_oidb(&rsp.data)?;

        if !ticket.file_exist {
            let hw = self.ensure_highway_session().await?;
            let ks = self.keystore.read().await.clone();
            let endpoint = hw
                .endpoints
                .first()
                .cloned()
                .or_else(|| {
                    if !ticket.upload_ip.is_empty() && ticket.upload_port > 0 {
                        Some(format!(
                            "http://{}:{}/cgi-bin/httpconn?htcmd=0x6FF0087&uin={}",
                            ticket.upload_ip, ticket.upload_port, ks.uin
                        ))
                    } else {
                        None
                    }
                })
                .ok_or_else(|| {
                    NtqqError::Other("no Highway endpoint for group file upload".to_string())
                })?;

            let ext =
                build_group_file_highway_ext(ks.uin, group_id, file_name, file_bytes, &ticket);
            let app_info = self.app_info_snapshot().await;
            let hw_ctx = HighwayUploadContext {
                http: &self.http_client,
                app_info: &app_info,
                keystore: &ks,
                hw_session: &hw,
            };
            upload_chunks_to_highway(
                &hw_ctx,
                &endpoint,
                (71, self.config.highway_chunk_size),
                &ext,
                file_bytes,
            )
            .await?;
        }

        let random: u32 = rand::random();
        let feed_rsp = self
            .send_packet(
                &oidb_command_name(0x6d9, 4),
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
        let sender_uid = self.keystore.read().await.uid.clone();
        let rsp = self
            .send_packet(
                &oidb_command_name(0xe37, 1700),
                build_offline_file_upload_oidb(&sender_uid, peer_uid, file_name, file_bytes),
                EncryptType::EncryptD2Key,
            )
            .await?;
        let ticket = parse_offline_file_upload_oidb(&rsp.data)?;

        if !ticket.file_exist {
            let hw = self.ensure_highway_session().await?;
            let ks = self.keystore.read().await.clone();
            let endpoint = hw
                .endpoints
                .first()
                .cloned()
                .or_else(|| {
                    ticket.hosts.first().map(|(h, p)| {
                        format!(
                            "http://{h}:{p}/cgi-bin/httpconn?htcmd=0x6FF0087&uin={}",
                            ks.uin
                        )
                    })
                })
                .ok_or_else(|| {
                    NtqqError::Other("no Highway endpoint for private file upload".to_string())
                })?;

            let ext = build_offline_file_highway_ext(ks.uin, file_name, file_bytes, &ticket);
            let app_info = self.app_info_snapshot().await;
            let hw_ctx = HighwayUploadContext {
                http: &self.http_client,
                app_info: &app_info,
                keystore: &ks,
                hw_session: &hw,
            };
            upload_chunks_to_highway(
                &hw_ctx,
                &endpoint,
                (95, self.config.highway_chunk_size),
                &ext,
                file_bytes,
            )
            .await?;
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
                    &oidb_command_name(0x6d6, 2),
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
            .send_packet(&oidb_command_name(cmd, svc), req, EncryptType::EncryptD2Key)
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

        // Pre-warm group member UIDs if there are @mentions in group chat
        if let Some(gid) = group_id {
            for el in elements {
                if let MessageElement::At { target_id, .. } = el
                    && !self.uid_by_uin.contains_key(target_id)
                {
                    let _ = self.resolve_group_member_uid(gid, *target_id).await;
                }
            }
        }

        let mut pb_elems = Vec::new();
        let mut last_receipt: Option<MessageReceipt> = None;

        for el in elements {
            match el {
                MessageElement::Image { file, url, .. } => {
                    let (bytes, _, ext) = resolve_media_input(
                        &self.http_client,
                        file,
                        url,
                        MediaKind::Image.default_ext(),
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
                    let (bytes, _, ext) = resolve_media_input(
                        &self.http_client,
                        file,
                        url,
                        MediaKind::Record.default_ext(),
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
                    let (bytes, _, ext) = resolve_media_input(
                        &self.http_client,
                        file,
                        url,
                        MediaKind::Video.default_ext(),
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
                    let (bytes, resolved_name, _) =
                        resolve_media_input(&self.http_client, src, url, "bin").await?;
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
                MessageElement::Poke { .. } => {
                    if let Some(target) = user_id {
                        self.send_poke(target, group_id).await?;
                        let r: u32 = rand::random();
                        last_receipt = Some(MessageReceipt {
                            sequence: r as u64,
                            client_sequence: r as u64,
                            random: r,
                            timestamp: now,
                        });
                    }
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
            self.keystore.read().await.uid.clone()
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
            &oidb_command_name(0x8a0, 1),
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
            &oidb_command_name(0x1253, 1),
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
            &oidb_command_name(0x89a, 0),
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
        let uid = self.resolve_group_member_uid(group_id, user_id).await?;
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
        let uid = self.resolve_group_member_uid(group_id, user_id).await?;
        self.send_packet(
            &oidb_command_name(0x8fc, 2),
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
            &oidb_command_name(0x1096, 1),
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
            &oidb_command_name(0x1097, 1),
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
        self.send_packet(
            &oidb_command_name(0x9082, svc),
            req,
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn send_poke(&self, target_uin: i64, group_id: Option<i64>) -> Result<()> {
        self.send_packet(
            &oidb_command_name(0xed3, 1),
            build_send_nudge_oidb(target_uin, group_id),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn send_like(&self, target_uin: i64, times: u32) -> Result<()> {
        let uid = self.resolve_uid(target_uin).await?;
        self.send_packet(
            &oidb_command_name(0x7e5, 104),
            build_send_like_oidb(&uid, times),
            EncryptType::EncryptD2Key,
        )
        .await?;
        Ok(())
    }

    pub async fn get_group_notifications(
        &self,
        count: u64,
    ) -> Result<Vec<GroupSystemNotification>> {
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

    pub async fn get_platform_credentials(&self) -> HashMap<String, String> {
        let ks = self.keystore.read().await;
        let uin = ks.uin;
        let skey = String::from_utf8_lossy(&ks.sigs.skey).into_owned();
        let pskey = ks
            .sigs
            .pskey
            .get("qun.qq.com")
            .or_else(|| ks.sigs.pskey.values().next())
            .cloned()
            .unwrap_or_default();
        let bkn = gtk_csrf(&skey);
        let cookies = if pskey.is_empty() {
            format!("uin=o{uin}; skey={skey}")
        } else {
            format!("uin=o{uin}; skey={skey}; p_uin=o{uin}; p_skey={pskey}")
        };

        let mut map = HashMap::with_capacity(2);
        map.insert("cookies".to_string(), cookies);
        map.insert("csrf_token".to_string(), bkn.to_string());
        map
    }
}
