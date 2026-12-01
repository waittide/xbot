use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use grammers_client::Client;
use grammers_client::media::{Attribute, Media};
use grammers_client::message::{InputMessage, InputReactions};
use grammers_client::peer::{Peer, Role};
use grammers_client::update::{Message as UpdateMessage, Update};
use grammers_mtsender::{ConnectionParams, SenderPool, UpdatesConfiguration};
use grammers_session::types::{PeerId, PeerKind, PeerRef};
use grammers_session::updates::UpdatesLike;
use grammers_tl_types as tl;
use tokio::sync::{Mutex, broadcast, mpsc};
use xbot_domain::{
    DomainError, DomainEvent, DomainResult, FriendProfile, GroupMemberProfile, GroupOp,
    GroupProfile, GroupRole, InboundMessage, MessageElement, MessageReceipt, RecallTarget,
    StrangerProfile,
};

use crate::config::build_http_client;
use crate::mapping::{
    OutboundMediaKind, TopicRegistry, basic_chat_id_to_bot_api, channel_id_to_bot_api,
    load_outbound_media, prepare_outbound_message,
};
use crate::user::session_store::JsonFileSession;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub fn build_connection_params(
    proxy_url: Option<&str>,
    device_model: Option<&str>,
) -> ConnectionParams {
    let mut params = ConnectionParams::default();
    if let Some(dm) = device_model.map(str::trim).filter(|s| !s.is_empty()) {
        params.device_model = dm.to_string();
    } else {
        params.device_model = "XBot".to_string();
    }
    params.app_version = env!("CARGO_PKG_VERSION").to_string();
    if let Some(p) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        params.proxy_url = Some(p.to_string());
    }
    params
}

pub fn validate_mtproto_proxy(proxy_url: Option<&str>) -> DomainResult<Option<String>> {
    let Some(p) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if !p.starts_with("socks5://") && !p.starts_with("socks5h://") {
        return Err(DomainError::InvalidInput {
            field: "proxyUrl".into(),
            reason: "Telegram 个人账号 (MTProto) 仅支持 socks5:// 代理地址（例如 socks5://127.0.0.1:1080）".into(),
        });
    }
    Ok(Some(p.replacen("socks5h://", "socks5://", 1)))
}

struct RunningHandles {
    client: Client,
    runner_task: tokio::task::JoinHandle<()>,
    update_task: Option<tokio::task::JoinHandle<()>>,
}

/// Live MTProto client wrapper shared between login flows and `TelegramUserSession`.
pub struct TelegramUserClient {
    bot_id: AtomicI64,
    nickname: StdMutex<String>,
    api_id: i32,
    proxy_url: Option<String>,
    data_dir: PathBuf,
    session_store: Arc<JsonFileSession>,
    topics: Arc<TopicRegistry>,
    online: AtomicBool,
    connected_at: AtomicI64,
    running: Mutex<Option<RunningHandles>>,
    pending_updates: Mutex<Option<mpsc::Receiver<UpdatesLike>>>,
    peer_refs: DashMap<i64, PeerRef>,
    peer_names: DashMap<i64, String>,
    media_cache: DashMap<String, Media>,
    event_tx: broadcast::Sender<DomainEvent>,
}

impl TelegramUserClient {
    /// Connects a new MTProto `SenderPool` without starting the update consumer yet.
    /// Used both for interactive login and for restoring an already-authorized session.
    #[allow(clippy::too_many_arguments)]
    pub fn connect(
        bot_id: i64,
        nickname: String,
        api_id: i32,
        proxy_url: Option<String>,
        device_model: Option<String>,
        data_dir: PathBuf,
        session_store: Arc<JsonFileSession>,
        event_tx: broadcast::Sender<DomainEvent>,
    ) -> Arc<Self> {
        let params = build_connection_params(proxy_url.as_deref(), device_model.as_deref());
        let SenderPool {
            runner,
            handle,
            updates,
        } = SenderPool::with_configuration(Arc::clone(&session_store), api_id, params);
        let client = Client::new(handle);
        let runner_task = tokio::spawn(async move {
            runner.run().await;
        });

        let topics_path =
            (bot_id != 0).then(|| data_dir.join(bot_id.to_string()).join("tg_topics.json"));
        Arc::new(Self {
            bot_id: AtomicI64::new(bot_id),
            nickname: StdMutex::new(nickname),
            api_id,
            proxy_url,
            data_dir,
            session_store,
            topics: Arc::new(TopicRegistry::load(topics_path)),
            online: AtomicBool::new(false),
            connected_at: AtomicI64::new(0),
            running: Mutex::new(Some(RunningHandles {
                client,
                runner_task,
                update_task: None,
            })),
            pending_updates: Mutex::new(Some(updates)),
            peer_refs: DashMap::new(),
            peer_names: DashMap::new(),
            media_cache: DashMap::new(),
            event_tx,
        })
    }

    pub fn api_id(&self) -> i32 {
        self.api_id
    }

    pub fn session_store(&self) -> &Arc<JsonFileSession> {
        &self.session_store
    }

    pub fn bot_id(&self) -> i64 {
        self.bot_id.load(Ordering::SeqCst)
    }

    pub fn set_identity(&self, bot_id: i64, nickname: String) {
        self.bot_id.store(bot_id, Ordering::SeqCst);
        *self.nickname.lock().unwrap_or_else(|e| e.into_inner()) = nickname;
        let topics_path = self
            .data_dir
            .join(bot_id.to_string())
            .join("tg_topics.json");
        self.topics.rebind_path(topics_path);
    }

    pub fn nickname(&self) -> String {
        self.nickname
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn is_online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }

    pub fn uptime_secs(&self) -> i64 {
        if !self.is_online() {
            return 0;
        }
        let started = self.connected_at.load(Ordering::SeqCst);
        if started <= 0 {
            0
        } else {
            (now_secs() - started).max(0)
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.event_tx.subscribe()
    }

    pub async fn raw_client(&self) -> DomainResult<Client> {
        self.running
            .lock()
            .await
            .as_ref()
            .map(|h| h.client.clone())
            .ok_or_else(|| DomainError::Offline("Telegram 个人账号未连接".into()))
    }

    /// Marks the authorized client online, warms up dialogs/peer refs, and spawns update streaming.
    pub async fn activate_online(
        self: &Arc<Self>,
        emit_online_event: bool,
    ) -> DomainResult<(i64, String)> {
        let client = self.raw_client().await?;
        let me = client
            .get_me()
            .await
            .map_err(|e| DomainError::Protocol(format!("获取 Telegram 当前账号信息失败: {e}")))?;

        let uid = me.id().bot_api_dialog_id().unwrap_or(0);
        let me_name = format_user_name(&me);
        if self.bot_id() == 0 && uid > 0 {
            self.set_identity(uid, me_name.clone());
        } else {
            let mut nick = self.nickname.lock().unwrap_or_else(|e| e.into_inner());
            if nick.trim().is_empty() || *nick == self.bot_id().to_string() {
                *nick = me_name.clone();
            }
        }
        let _ = self.session_store.save();

        self.connected_at.store(now_secs(), Ordering::SeqCst);
        let was_online = self.online.swap(true, Ordering::SeqCst);

        // Start update stream if not already running
        if let Some(updates_rx) = self.pending_updates.lock().await.take() {
            let ctx = Arc::clone(self);
            let stream_client = client.clone();
            let handle = tokio::spawn(async move {
                let mut stream = match stream_client
                    .stream_updates(updates_rx, UpdatesConfiguration { catch_up: false })
                    .await
                {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::warn!(
                            bot_id = ctx.bot_id(),
                            error = %e,
                            "Failed to initialize Telegram MTProto update stream"
                        );
                        return;
                    }
                };
                loop {
                    match stream.next().await {
                        Ok(update) => {
                            ctx.handle_update(update).await;
                        }
                        Err(e) => {
                            tracing::warn!(
                                bot_id = ctx.bot_id(),
                                error = %e,
                                "Telegram MTProto update stream ended"
                            );
                            break;
                        }
                    }
                }
                let _ = stream.sync_update_state().await;
                let was = ctx.online.swap(false, Ordering::SeqCst);
                ctx.connected_at.store(0, Ordering::SeqCst);
                if was {
                    let _ = ctx.event_tx.send(DomainEvent::Offline {
                        bot_id: ctx.bot_id(),
                        reason: "MTProto update stream closed".to_string(),
                    });
                }
            });
            if let Some(ref mut running) = *self.running.lock().await {
                running.update_task = Some(handle);
            }
        }

        // Warm peer_ref cache in background so sends by chat_id work immediately
        let bg = Arc::clone(self);
        tokio::spawn(async move {
            let _ = bg.refresh_dialog_cache().await;
        });

        let final_id = self.bot_id();
        let final_nick = self.nickname();
        if emit_online_event && !was_online {
            let _ = self.event_tx.send(DomainEvent::Online {
                bot_id: final_id,
                nickname: final_nick.clone(),
            });
        }
        Ok((final_id, final_nick))
    }

    /// Cleanly disconnects the MTProto `SenderPool` WITHOUT revoking the session on Telegram servers.
    pub async fn shutdown(&self) {
        let _ = self.session_store.save();
        if let Some(handles) = self.running.lock().await.take() {
            if let Some(ut) = handles.update_task {
                ut.abort();
            }
            handles.client.disconnect();
            handles.runner_task.abort();
        }
        let was_online = self.online.swap(false, Ordering::SeqCst);
        self.connected_at.store(0, Ordering::SeqCst);
        if was_online {
            let _ = self.event_tx.send(DomainEvent::Offline {
                bot_id: self.bot_id(),
                reason: "manual disconnect".to_string(),
            });
        }
    }

    async fn cache_peer_ref(&self, peer: &Peer) {
        if let Some(dialog_id) = peer.id().bot_api_dialog_id() {
            if let Ok(Some(pref)) = peer.to_ref().await {
                self.peer_refs.insert(dialog_id, pref);
            }
            let name = peer.name().unwrap_or_default().to_string();
            if !name.is_empty() {
                self.peer_names.insert(dialog_id, name);
            }
        }
    }

    async fn resolve_peer_ref(&self, client: &Client, dialog_id: i64) -> DomainResult<PeerRef> {
        if let Some(pref) = self.peer_refs.get(&dialog_id) {
            return Ok(*pref);
        }

        // Try session storage cache directly
        if let Some(peer_id) = dialog_id_to_peer_id(dialog_id)
            && let Ok(Some(pref)) =
                grammers_session::Session::peer_ref(self.session_store.as_ref(), peer_id).await
        {
            self.peer_refs.insert(dialog_id, pref);
            return Ok(pref);
        }

        // Refresh dialogs once to populate peer access hashes
        let _ = self.refresh_dialog_cache().await;
        if let Some(pref) = self.peer_refs.get(&dialog_id) {
            return Ok(*pref);
        }

        // Basic chat doesn't need an access_hash
        if dialog_id < 0 && dialog_id > -1_000_000_000_000 {
            let pid = PeerId::chat_unchecked(-dialog_id);
            let pref = PeerRef {
                id: pid,
                auth: grammers_session::types::PeerAuth::default(),
            };
            self.peer_refs.insert(dialog_id, pref);
            return Ok(pref);
        }

        // Last resort: check contacts for positive user_id
        if dialog_id > 0
            && let Ok(tl::enums::contacts::Contacts::Contacts(c)) = client
                .invoke(&tl::functions::contacts::GetContacts { hash: 0 })
                .await
        {
            for u in c.users {
                if let tl::enums::User::User(user) = u
                    && user.id == dialog_id
                {
                    let pref = PeerRef {
                        id: PeerId::user_unchecked(user.id),
                        auth: grammers_session::types::PeerAuth::from_hash(
                            user.access_hash.unwrap_or(0),
                        ),
                    };
                    self.peer_refs.insert(dialog_id, pref);
                    return Ok(pref);
                }
            }
        }

        Err(DomainError::NotFound(format!(
            "无法解析 Telegram 目标会话 {dialog_id}（请确认已与该用户/群组/频道建立会话或已加载对话列表）"
        )))
    }

    async fn refresh_dialog_cache(&self) -> DomainResult<(Vec<FriendProfile>, Vec<GroupProfile>)> {
        let client = self.raw_client().await?;
        let mut iter = client.iter_dialogs();
        let mut friends = Vec::new();
        let mut groups = Vec::new();
        let mut count = 0usize;

        while let Ok(Some(dialog)) = iter.next().await {
            let peer = &dialog.peer;
            self.cache_peer_ref(peer).await;
            let Some(did) = peer.id().bot_api_dialog_id() else {
                continue;
            };
            match peer {
                Peer::User(u) => {
                    friends.push(FriendProfile {
                        user_id: did,
                        nickname: format_user_name(u),
                        remark: u.username().unwrap_or_default().to_string(),
                        signature: String::new(),
                        qid: u.username().unwrap_or_default().to_string(),
                        category_id: 0,
                        sex: "unknown".into(),
                        age: 0,
                    });
                }
                Peer::Group(g) => {
                    groups.push(GroupProfile {
                        group_id: did,
                        group_name: g.title().unwrap_or_default().to_string(),
                        group_remark: String::new(),
                        member_count: 0,
                        max_member_count: 0,
                        created_time: 0,
                        description: String::new(),
                        announcement: String::new(),
                        all_shut_up: false,
                    });
                }
                Peer::Channel(c) => {
                    groups.push(GroupProfile {
                        group_id: did,
                        group_name: c.title().to_string(),
                        group_remark: String::new(),
                        member_count: 0,
                        max_member_count: 0,
                        created_time: 0,
                        description: String::new(),
                        announcement: String::new(),
                        all_shut_up: false,
                    });
                }
                _ => {}
            }
            count += 1;
            if count >= 300 {
                break;
            }
        }
        let _ = self.session_store.save();
        Ok((friends, groups))
    }

    async fn handle_update(&self, update: Update) {
        match update {
            Update::NewMessage(msg) => {
                self.handle_new_message(msg).await;
            }
            Update::MessageDeleted(del) => {
                let ts = now_secs();
                if let Some(ch_id) = del.channel_id() {
                    let gid = channel_id_to_bot_api(ch_id);
                    for &mid in del.messages() {
                        if mid > 0 {
                            let _ = self.event_tx.send(DomainEvent::GroupMessageRecalled {
                                group_id: gid,
                                operator_id: 0,
                                author_id: 0,
                                sequence: mid as u64,
                                random: 0,
                                time: ts,
                            });
                        }
                    }
                } else {
                    for &mid in del.messages() {
                        if mid > 0 {
                            let _ = self.event_tx.send(DomainEvent::PrivateMessageRecalled {
                                user_id: 0,
                                sequence: mid as u64,
                                random: 0,
                                time: ts,
                            });
                        }
                    }
                }
            }
            Update::Raw(raw) => {
                if let tl::enums::Update::MessageReactions(mr) = raw.raw {
                    let chat_id = tl_peer_to_bot_api_id(&mr.peer);
                    let ts = now_secs();
                    let tl::enums::MessageReactions::Reactions(reactions) = mr.reactions;
                    if let Some(recent) = reactions.recent_reactions {
                        for r in recent {
                            let tl::enums::MessagePeerReaction::Reaction(rec) = r;
                            if let tl::enums::Reaction::Emoji(em) = rec.reaction {
                                let _ = self.event_tx.send(DomainEvent::GroupReactionUpdated {
                                    group_id: chat_id,
                                    operator_id: tl_peer_to_bot_api_id(&rec.peer_id),
                                    sequence: mr.msg_id.max(0) as u64,
                                    emoji_id: em.emoticon,
                                    is_add: true,
                                    time: ts,
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    async fn handle_new_message(&self, msg: UpdateMessage) {
        if msg.outgoing() {
            return;
        }
        let Some(peer) = msg.peer() else {
            return;
        };
        self.cache_peer_ref(peer).await;
        if let Some(sender) = msg.sender() {
            self.cache_peer_ref(sender).await;
        }

        let Some(chat_id) = peer.id().bot_api_dialog_id() else {
            return;
        };
        let is_private = matches!(peer, Peer::User(_));
        let is_group = !is_private;
        let chat_title = peer.name().unwrap_or_default().to_string();

        // Extract reply & forum topic header from raw TL Message
        let raw_msg: &tl::enums::Message = &(*msg).raw;
        let (thread_id, reply_to_id) = extract_mtproto_reply_and_topic(raw_msg);

        let group_id = if is_group {
            Some(
                self.topics
                    .to_onebot_group_id(chat_id, thread_id, Some(&chat_title), None),
            )
        } else {
            None
        };
        let group_name = match group_id {
            Some(gid) => self.topics.display_name(gid, &chat_title),
            None => String::new(),
        };

        let (sender_id, sender_name) = match msg.sender() {
            Some(s) => (
                s.id().bot_api_dialog_id().unwrap_or(chat_id),
                s.name().unwrap_or_default().to_string(),
            ),
            None => (chat_id, chat_title.clone()),
        };

        let mut elements = Vec::new();
        if let Some(rid) = reply_to_id
            && rid > 0
            && thread_id != Some(rid)
        {
            elements.push(MessageElement::Reply {
                sequence: rid as u64,
                sender_id: 0,
                timestamp: 0,
            });
        }

        let text = msg.text();
        if !text.is_empty() {
            extract_mtproto_text_elements(text, raw_msg, &mut elements);
        }

        if let Some(media) = msg.media() {
            let media_key = format!("tgm:{}:{}", chat_id, msg.id());
            self.media_cache.insert(media_key.clone(), media.clone());
            match media {
                Media::Photo(_) => {
                    elements.push(MessageElement::Image {
                        file: media_key,
                        url: String::new(),
                        summary: String::new(),
                        sub_type: 0,
                    });
                }
                Media::Sticker(_) => {
                    elements.push(MessageElement::Image {
                        file: media_key,
                        url: String::new(),
                        summary: "[sticker]".to_string(),
                        sub_type: 1,
                    });
                }
                Media::Document(ref doc) => {
                    let mime = doc.mime_type().unwrap_or_default();
                    let name = doc.name().unwrap_or_default();
                    let size = doc.size().unwrap_or(0) as u64;
                    if mime.starts_with("audio/") || name.ends_with(".ogg") {
                        elements.push(MessageElement::Record {
                            file: media_key,
                            url: String::new(),
                        });
                    } else if mime.starts_with("video/") {
                        elements.push(MessageElement::Video {
                            file: media_key,
                            url: String::new(),
                        });
                    } else {
                        elements.push(MessageElement::File {
                            file_id: media_key,
                            file_name: if name.is_empty() {
                                "file.bin".to_string()
                            } else {
                                name.to_string()
                            },
                            file_size: size,
                            url: String::new(),
                        });
                    }
                }
                Media::Dice(ref d) => {
                    elements.push(MessageElement::Dice {
                        value: d.value().clamp(1, 6) as u8,
                    });
                }
                _ => {}
            }
        }

        if elements.is_empty() {
            return;
        }

        let _ = self
            .event_tx
            .send(DomainEvent::MessageReceived(InboundMessage {
                is_group,
                group_id,
                group_name,
                sender_id,
                sender_name,
                sender_card: String::new(),
                sender_level: 0,
                sender_role: GroupRole::Member,
                target_id: if is_group {
                    group_id.unwrap_or(chat_id)
                } else {
                    self.bot_id()
                },
                sequence: msg.id().max(0) as u64,
                client_sequence: msg.id().max(0) as u64,
                random: 0,
                time: msg.date().as_second(),
                elements,
            }));
    }

    pub async fn send_message(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        elements: &[MessageElement],
    ) -> DomainResult<MessageReceipt> {
        let client = self.raw_client().await?;
        let (chat_id, thread_id) = match (group_id, user_id) {
            (Some(gid), _) => self.topics.resolve_target(gid),
            (None, Some(uid)) => (uid, None),
            (None, None) => {
                return Err(DomainError::InvalidInput {
                    field: "chat_id".into(),
                    reason: "缺少 group_id 或 user_id".into(),
                });
            }
        };

        let peer = self.resolve_peer_ref(&client, chat_id).await?;
        let prepared = prepare_outbound_message(elements);
        let http = build_http_client(self.proxy_url.as_deref(), Duration::from_secs(30))
            .unwrap_or_default();
        let allowed_dir = self.data_dir.clone();

        let mut last_id: u64 = 0;
        let mut last_ts: i64 = now_secs();
        let mut reply_used = false;

        if !prepared.media.is_empty() {
            let mut caption_used = false;
            for item in &prepared.media {
                let (bytes, fname) =
                    load_outbound_media(&http, &item.source, &item.file_name, Some(&allowed_dir))
                        .await?;
                let size = bytes.len();
                let mut cursor = Cursor::new(bytes);
                let uploaded = client
                    .upload_stream(&mut cursor, size, fname.clone())
                    .await
                    .map_err(|e| DomainError::Protocol(format!("MTProto 上传媒体失败: {e}")))?;

                let (caption_plain, caption_html) =
                    if !caption_used && !prepared.plain_text.trim().is_empty() {
                        caption_used = true;
                        (
                            prepared.plain_text.clone(),
                            prepared.has_html.then(|| prepared.html_text.clone()),
                        )
                    } else {
                        (String::new(), None)
                    };

                let reply_id = if !reply_used {
                    reply_used = true;
                    prepared.reply_to_msg_id
                } else {
                    None
                };

                let (mid, ts) = self
                    .dispatch_mtproto_media(
                        &client,
                        peer,
                        uploaded,
                        &item.kind,
                        fname,
                        caption_plain,
                        caption_html,
                        thread_id,
                        reply_id,
                    )
                    .await?;
                last_id = mid;
                last_ts = ts;
            }
        } else if let Some(emoji) = prepared.dice_emoji {
            let media = tl::enums::InputMedia::Dice(tl::types::InputMediaDice {
                emoticon: emoji.to_string(),
            });
            let (mid, ts) = self
                .dispatch_mtproto_raw_media(
                    &client,
                    peer,
                    media,
                    String::new(),
                    thread_id,
                    prepared.reply_to_msg_id,
                )
                .await?;
            last_id = mid;
            last_ts = ts;
        } else if !prepared.plain_text.is_empty() {
            let (mid, ts) = self
                .dispatch_mtproto_text(
                    &client,
                    peer,
                    prepared.plain_text,
                    prepared.has_html.then_some(prepared.html_text),
                    thread_id,
                    prepared.reply_to_msg_id,
                )
                .await?;
            last_id = mid;
            last_ts = ts;
        } else {
            return Err(DomainError::InvalidInput {
                field: "message".into(),
                reason: "消息内容为空".into(),
            });
        }

        Ok(MessageReceipt {
            sequence: last_id,
            client_sequence: last_id,
            random: 0,
            timestamp: last_ts,
        })
    }

    async fn dispatch_mtproto_text(
        &self,
        client: &Client,
        peer: PeerRef,
        plain_text: String,
        html_text: Option<String>,
        thread_id: Option<i32>,
        reply_to_msg_id: Option<i32>,
    ) -> DomainResult<(u64, i64)> {
        if let Some(tid) = thread_id {
            let random_id = rand::random::<i64>();
            let reply_header = tl::enums::InputReplyTo::Message(tl::types::InputReplyToMessage {
                reply_to_msg_id: reply_to_msg_id.unwrap_or(tid),
                top_msg_id: Some(tid),
                reply_to_peer_id: None,
                quote_text: None,
                quote_entities: None,
                quote_offset: None,
                monoforum_peer_id: None,
                todo_item_id: None,
                poll_option: None,
                quote_rich: None,
            });
            let updates = client
                .invoke(&tl::functions::messages::SendMessage {
                    no_webpage: false,
                    silent: false,
                    background: false,
                    clear_draft: false,
                    noforwards: false,
                    update_stickersets_order: false,
                    invert_media: false,
                    allow_paid_floodskip: false,
                    peer: peer.into(),
                    reply_to: Some(reply_header),
                    message: plain_text,
                    random_id,
                    reply_markup: None,
                    entities: None,
                    schedule_date: None,
                    schedule_repeat_period: None,
                    send_as: None,
                    quick_reply_shortcut: None,
                    effect: None,
                    allow_paid_stars: None,
                    suggested_post: None,
                    rich_message: None,
                })
                .await
                .map_err(|e| DomainError::Protocol(format!("MTProto 发送话题消息失败: {e}")))?;
            return Ok(extract_sent_id_and_ts(&updates));
        }

        let mut input = if let Some(html) = html_text {
            InputMessage::new().html(html)
        } else {
            InputMessage::new().text(plain_text)
        };
        if let Some(rid) = reply_to_msg_id {
            input = input.reply_to(Some(rid));
        }
        let sent = client
            .send_message(peer, input)
            .await
            .map_err(|e| DomainError::Protocol(format!("MTProto 发送消息失败: {e}")))?;
        Ok((sent.id().max(0) as u64, sent.date().as_second()))
    }

    #[allow(clippy::too_many_arguments)]
    async fn dispatch_mtproto_media(
        &self,
        client: &Client,
        peer: PeerRef,
        uploaded: grammers_client::media::Uploaded,
        kind: &OutboundMediaKind,
        file_name: String,
        caption_plain: String,
        caption_html: Option<String>,
        thread_id: Option<i32>,
        reply_to_msg_id: Option<i32>,
    ) -> DomainResult<(u64, i64)> {
        if thread_id.is_some() {
            let raw_media = match kind {
                OutboundMediaKind::Photo => {
                    tl::enums::InputMedia::UploadedPhoto(tl::types::InputMediaUploadedPhoto {
                        spoiler: false,
                        live_photo: false,
                        file: uploaded.raw,
                        stickers: None,
                        ttl_seconds: None,
                        video: None,
                    })
                }
                OutboundMediaKind::Voice => {
                    tl::enums::InputMedia::UploadedDocument(tl::types::InputMediaUploadedDocument {
                        nosound_video: false,
                        force_file: false,
                        spoiler: false,
                        file: uploaded.raw,
                        thumb: None,
                        mime_type: "audio/ogg".to_string(),
                        attributes: vec![
                            tl::enums::DocumentAttribute::Audio(
                                tl::types::DocumentAttributeAudio {
                                    voice: true,
                                    duration: 1,
                                    title: None,
                                    performer: None,
                                    waveform: None,
                                },
                            ),
                            tl::enums::DocumentAttribute::Filename(
                                tl::types::DocumentAttributeFilename { file_name },
                            ),
                        ],
                        stickers: None,
                        ttl_seconds: None,
                        video_cover: None,
                        video_timestamp: None,
                    })
                }
                OutboundMediaKind::Video => {
                    tl::enums::InputMedia::UploadedDocument(tl::types::InputMediaUploadedDocument {
                        nosound_video: false,
                        force_file: false,
                        spoiler: false,
                        file: uploaded.raw,
                        thumb: None,
                        mime_type: "video/mp4".to_string(),
                        attributes: vec![tl::enums::DocumentAttribute::Filename(
                            tl::types::DocumentAttributeFilename { file_name },
                        )],
                        stickers: None,
                        ttl_seconds: None,
                        video_cover: None,
                        video_timestamp: None,
                    })
                }
                OutboundMediaKind::Document => {
                    tl::enums::InputMedia::UploadedDocument(tl::types::InputMediaUploadedDocument {
                        nosound_video: false,
                        force_file: true,
                        spoiler: false,
                        file: uploaded.raw,
                        thumb: None,
                        mime_type: "application/octet-stream".to_string(),
                        attributes: vec![tl::enums::DocumentAttribute::Filename(
                            tl::types::DocumentAttributeFilename { file_name },
                        )],
                        stickers: None,
                        ttl_seconds: None,
                        video_cover: None,
                        video_timestamp: None,
                    })
                }
            };
            return self
                .dispatch_mtproto_raw_media(
                    client,
                    peer,
                    raw_media,
                    caption_plain,
                    thread_id,
                    reply_to_msg_id,
                )
                .await;
        }

        let mut input = if let Some(html) = caption_html {
            InputMessage::new().html(html)
        } else if !caption_plain.is_empty() {
            InputMessage::new().text(caption_plain)
        } else {
            InputMessage::new()
        };
        input =
            match kind {
                OutboundMediaKind::Photo => input.photo(uploaded),
                OutboundMediaKind::Voice => input
                    .document(uploaded)
                    .mime_type("audio/ogg")
                    .attribute(Attribute::Voice {
                        duration: Duration::from_secs(1),
                        waveform: None,
                    }),
                OutboundMediaKind::Video => input.document(uploaded).mime_type("video/mp4"),
                OutboundMediaKind::Document => input.file(uploaded),
            };
        if let Some(rid) = reply_to_msg_id {
            input = input.reply_to(Some(rid));
        }
        let sent = client
            .send_message(peer, input)
            .await
            .map_err(|e| DomainError::Protocol(format!("MTProto 发送媒体失败: {e}")))?;
        Ok((sent.id().max(0) as u64, sent.date().as_second()))
    }

    async fn dispatch_mtproto_raw_media(
        &self,
        client: &Client,
        peer: PeerRef,
        media: tl::enums::InputMedia,
        caption: String,
        thread_id: Option<i32>,
        reply_to_msg_id: Option<i32>,
    ) -> DomainResult<(u64, i64)> {
        let random_id = rand::random::<i64>();
        let reply_to = match (thread_id, reply_to_msg_id) {
            (Some(tid), rid) => Some(tl::enums::InputReplyTo::Message(
                tl::types::InputReplyToMessage {
                    reply_to_msg_id: rid.unwrap_or(tid),
                    top_msg_id: Some(tid),
                    reply_to_peer_id: None,
                    quote_text: None,
                    quote_entities: None,
                    quote_offset: None,
                    monoforum_peer_id: None,
                    todo_item_id: None,
                    poll_option: None,
                    quote_rich: None,
                },
            )),
            (None, Some(rid)) => Some(tl::enums::InputReplyTo::Message(
                tl::types::InputReplyToMessage {
                    reply_to_msg_id: rid,
                    top_msg_id: None,
                    reply_to_peer_id: None,
                    quote_text: None,
                    quote_entities: None,
                    quote_offset: None,
                    monoforum_peer_id: None,
                    todo_item_id: None,
                    poll_option: None,
                    quote_rich: None,
                },
            )),
            (None, None) => None,
        };
        let updates = client
            .invoke(&tl::functions::messages::SendMedia {
                silent: false,
                background: false,
                clear_draft: false,
                noforwards: false,
                update_stickersets_order: false,
                invert_media: false,
                allow_paid_floodskip: false,
                peer: peer.into(),
                reply_to,
                media,
                message: caption,
                random_id,
                reply_markup: None,
                entities: None,
                schedule_date: None,
                schedule_repeat_period: None,
                send_as: None,
                quick_reply_shortcut: None,
                effect: None,
                allow_paid_stars: None,
                suggested_post: None,
            })
            .await
            .map_err(|e| DomainError::Protocol(format!("MTProto 发送媒体失败: {e}")))?;
        Ok(extract_sent_id_and_ts(&updates))
    }

    pub async fn recall(&self, target: RecallTarget) -> DomainResult<()> {
        let client = self.raw_client().await?;
        let (chat_id, msg_id) = match target {
            RecallTarget::Group {
                group_id, sequence, ..
            } => (self.topics.resolve_target(group_id).0, sequence as i32),
            RecallTarget::Private {
                user_id, sequence, ..
            } => (user_id, sequence as i32),
        };
        let peer = self.resolve_peer_ref(&client, chat_id).await?;
        client
            .delete_messages(peer, &[msg_id])
            .await
            .map_err(|e| DomainError::Protocol(format!("MTProto 撤回消息失败: {e}")))?;
        Ok(())
    }

    pub async fn group_op(&self, group_id: i64, op: GroupOp) -> DomainResult<()> {
        let client = self.raw_client().await?;
        let (chat_id, _) = self.topics.resolve_target(group_id);
        let peer = self.resolve_peer_ref(&client, chat_id).await?;

        match op {
            GroupOp::Kick { user_id, .. } => {
                let user = self.resolve_peer_ref(&client, user_id).await?;
                client
                    .kick_participant(peer, user)
                    .await
                    .map_err(|e| DomainError::Protocol(format!("MTProto 踢出成员失败: {e}")))?;
            }
            GroupOp::Ban {
                user_id,
                duration_secs,
            } => {
                let user = self.resolve_peer_ref(&client, user_id).await?;
                let mut builder = client.set_banned_rights(peer, user);
                if duration_secs > 0 {
                    builder = builder
                        .send_messages(false)
                        .duration(Duration::from_secs(duration_secs as u64));
                } else {
                    builder = builder.send_messages(true);
                }
                builder
                    .await
                    .map_err(|e| DomainError::Protocol(format!("MTProto 禁言成员失败: {e}")))?;
            }
            GroupOp::WholeBan { enable } => {
                let rights = tl::types::ChatBannedRights {
                    view_messages: false,
                    send_messages: enable,
                    send_media: enable,
                    send_stickers: enable,
                    send_gifs: enable,
                    send_games: enable,
                    send_inline: enable,
                    embed_links: enable,
                    send_polls: enable,
                    change_info: true,
                    invite_users: false,
                    pin_messages: true,
                    manage_topics: true,
                    send_photos: enable,
                    send_videos: enable,
                    send_roundvideos: enable,
                    send_audios: enable,
                    send_voices: enable,
                    send_docs: enable,
                    send_plain: enable,
                    send_reactions: enable,
                    edit_rank: true,
                    manage_linked_peers: true,
                    until_date: 0,
                };
                client
                    .invoke(&tl::functions::messages::EditChatDefaultBannedRights {
                        peer: peer.into(),
                        banned_rights: rights.into(),
                    })
                    .await
                    .map_err(|e| DomainError::Protocol(format!("MTProto 全员禁言失败: {e}")))?;
            }
            GroupOp::SetAdmin { user_id, enable } => {
                let user = self.resolve_peer_ref(&client, user_id).await?;
                client
                    .set_admin_rights(peer, user)
                    .delete_messages(enable)
                    .ban_users(enable)
                    .invite_users(enable)
                    .pin_messages(enable)
                    .await
                    .map_err(|e| DomainError::Protocol(format!("MTProto 设置管理员失败: {e}")))?;
            }
            GroupOp::SetName { name } => {
                if peer.id.kind() == PeerKind::Channel {
                    client
                        .invoke(&tl::functions::channels::EditTitle {
                            channel: peer.into(),
                            title: name,
                        })
                        .await
                } else {
                    client
                        .invoke(&tl::functions::messages::EditChatTitle {
                            chat_id: peer.id.bare_id().unwrap_or(0),
                            title: name,
                        })
                        .await
                }
                .map_err(|e| DomainError::Protocol(format!("MTProto 修改群名失败: {e}")))?;
            }
            GroupOp::Leave => {
                if peer.id.kind() == PeerKind::Channel {
                    client
                        .invoke(&tl::functions::channels::LeaveChannel {
                            channel: peer.into(),
                        })
                        .await
                        .map_err(|e| DomainError::Protocol(format!("MTProto 退群失败: {e}")))?;
                } else {
                    client
                        .delete_dialog(peer)
                        .await
                        .map_err(|e| DomainError::Protocol(format!("MTProto 退群失败: {e}")))?;
                }
            }
            GroupOp::React {
                sequence,
                emoji_id,
                is_add,
            } => {
                let reaction = if is_add {
                    InputReactions::emoticon(emoji_id)
                } else {
                    InputReactions::remove()
                };
                client
                    .send_reactions(peer, sequence as i32, reaction)
                    .await
                    .map_err(|e| DomainError::Protocol(format!("MTProto 表情回应失败: {e}")))?;
            }
            GroupOp::SetCard { .. } | GroupOp::SetTitle { .. } => {
                return Err(DomainError::UnsupportedOperation(
                    "Telegram MTProto 暂不支持直接修改该群成员属性".into(),
                ));
            }
        }
        Ok(())
    }

    pub async fn fetch_friends(&self) -> DomainResult<Vec<FriendProfile>> {
        let client = self.raw_client().await?;
        let mut by_id: HashMap<i64, FriendProfile> = HashMap::new();

        if let Ok(tl::enums::contacts::Contacts::Contacts(c)) = client
            .invoke(&tl::functions::contacts::GetContacts { hash: 0 })
            .await
        {
            for u in c.users {
                if let tl::enums::User::User(user) = u {
                    let pref = PeerRef {
                        id: PeerId::user_unchecked(user.id),
                        auth: grammers_session::types::PeerAuth::from_hash(
                            user.access_hash.unwrap_or(0),
                        ),
                    };
                    self.peer_refs.insert(user.id, pref);
                    let name = match (&user.first_name, &user.last_name) {
                        (Some(f), Some(l)) if !l.trim().is_empty() => format!("{f} {}", l.trim()),
                        (Some(f), _) => f.clone(),
                        _ => user.username.clone().unwrap_or_else(|| user.id.to_string()),
                    };
                    by_id.insert(
                        user.id,
                        FriendProfile {
                            user_id: user.id,
                            nickname: name,
                            remark: user.username.clone().unwrap_or_default(),
                            signature: String::new(),
                            qid: user.username.unwrap_or_default(),
                            category_id: 0,
                            sex: "unknown".into(),
                            age: 0,
                        },
                    );
                }
            }
        }

        if let Ok((dialog_friends, _)) = self.refresh_dialog_cache().await {
            for f in dialog_friends {
                by_id.entry(f.user_id).or_insert(f);
            }
        }
        Ok(by_id.into_values().collect())
    }

    pub async fn fetch_groups(&self) -> DomainResult<Vec<GroupProfile>> {
        let (_, dialog_groups) = self.refresh_dialog_cache().await?;
        let mut by_id: HashMap<i64, GroupProfile> =
            dialog_groups.into_iter().map(|g| (g.group_id, g)).collect();
        for topic_group in self.topics.list_topic_groups() {
            by_id.entry(topic_group.group_id).or_insert(topic_group);
        }
        Ok(by_id.into_values().collect())
    }

    pub async fn fetch_group_members(
        &self,
        group_id: i64,
    ) -> DomainResult<Vec<GroupMemberProfile>> {
        let client = self.raw_client().await?;
        let (chat_id, _) = self.topics.resolve_target(group_id);
        let peer = self.resolve_peer_ref(&client, chat_id).await?;
        let mut iter = client.iter_participants(peer);
        let mut out = Vec::new();
        while let Ok(Some(p)) = iter.next().await {
            let uid = p.user.id().bot_api_dialog_id().unwrap_or(0);
            if let Ok(Some(pref)) = p.user.to_ref().await {
                self.peer_refs.insert(uid, pref);
            }
            let role = match p.role {
                Role::Creator(_) => GroupRole::Owner,
                Role::Admin(_) => GroupRole::Admin,
                _ => GroupRole::Member,
            };
            out.push(GroupMemberProfile {
                group_id,
                user_id: uid,
                nickname: format_user_name(&p.user),
                card: String::new(),
                role,
                level: 0,
                special_title: String::new(),
                join_time: 0,
                last_sent_time: 0,
                shut_up_timestamp: 0,
            });
            if out.len() >= 500 {
                break;
            }
        }
        Ok(out)
    }

    pub async fn fetch_stranger(&self, user_id: i64) -> DomainResult<StrangerProfile> {
        let name = self
            .peer_names
            .get(&user_id)
            .map(|v| v.value().clone())
            .unwrap_or_else(|| user_id.to_string());
        Ok(StrangerProfile {
            user_id,
            uid: String::new(),
            qid: String::new(),
            nickname: name,
            remark: String::new(),
            signature: String::new(),
            age: 0,
            sex: "unknown".into(),
            level: 0,
            reg_time: 0,
        })
    }

    pub async fn resolve_media_file(&self, file_key: &str) -> DomainResult<String> {
        let media = self
            .media_cache
            .get(file_key)
            .map(|m| m.value().clone())
            .ok_or_else(|| {
                DomainError::NotFound(format!("未找到缓存的 Telegram 媒体 `{file_key}`"))
            })?;
        let client = self.raw_client().await?;
        let safe_name = file_key.replace([':', '/', '\\'], "_");
        let media_dir = self
            .data_dir
            .join(self.bot_id().to_string())
            .join("tg_media");
        tokio::fs::create_dir_all(&media_dir)
            .await
            .map_err(|e| DomainError::Storage(format!("创建媒体目录失败: {e}")))?;
        let path = media_dir.join(safe_name);
        if !path.is_file() {
            client
                .download_media(&media, &path)
                .await
                .map_err(|e| DomainError::Protocol(format!("MTProto 下载媒体失败: {e}")))?;
        }
        Ok(format!("file://{}", path.to_string_lossy()))
    }
}

pub fn format_user_name(user: &grammers_client::peer::User) -> String {
    let full = user.full_name();
    if !full.trim().is_empty() {
        full
    } else if let Some(u) = user.username() {
        u.to_string()
    } else {
        user.id()
            .bot_api_dialog_id()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "TelegramUser".to_string())
    }
}

fn dialog_id_to_peer_id(dialog_id: i64) -> Option<PeerId> {
    if dialog_id > 0 {
        Some(PeerId::user_unchecked(dialog_id))
    } else if let Some(ch) = crate::mapping::bot_api_to_bare_channel_id(dialog_id) {
        Some(PeerId::channel_unchecked(ch))
    } else if dialog_id < 0 {
        Some(PeerId::chat_unchecked(-dialog_id))
    } else {
        None
    }
}

fn tl_peer_to_bot_api_id(peer: &tl::enums::Peer) -> i64 {
    match peer {
        tl::enums::Peer::User(u) => u.user_id,
        tl::enums::Peer::Chat(c) => basic_chat_id_to_bot_api(c.chat_id),
        tl::enums::Peer::Channel(c) => channel_id_to_bot_api(c.channel_id),
    }
}

fn extract_mtproto_reply_and_topic(raw: &tl::enums::Message) -> (Option<i32>, Option<i32>) {
    let reply_to = match raw {
        tl::enums::Message::Message(m) => m.reply_to.as_ref(),
        tl::enums::Message::Service(m) => m.reply_to.as_ref(),
        tl::enums::Message::Empty(_) => None,
    };
    match reply_to {
        Some(tl::enums::MessageReplyHeader::Header(h)) => {
            let thread_id = if h.forum_topic {
                h.reply_to_top_id.or(h.reply_to_msg_id).filter(|&t| t > 1)
            } else {
                None
            };
            (thread_id, h.reply_to_msg_id)
        }
        _ => (None, None),
    }
}

fn extract_mtproto_text_elements(
    text: &str,
    raw: &tl::enums::Message,
    out: &mut Vec<MessageElement>,
) {
    let entities = match raw {
        tl::enums::Message::Message(m) => m.entities.as_deref().unwrap_or(&[]),
        _ => &[],
    };
    let mut mention_spans: Vec<(usize, usize, i64, String)> = entities
        .iter()
        .filter_map(|e| match e {
            tl::enums::MessageEntity::MentionName(mn) => {
                let start = crate::bot::utf16_offset_to_byte_idx(text, mn.offset.max(0) as usize);
                let end = crate::bot::utf16_offset_to_byte_idx(
                    text,
                    (mn.offset.max(0) + mn.length.max(0)) as usize,
                );
                Some((start, end, mn.user_id, text[start..end].to_string()))
            }
            _ => None,
        })
        .collect();
    mention_spans.sort_by_key(|s| s.0);

    let mut cursor = 0;
    for (start, end, uid, display) in mention_spans {
        if start < cursor || start >= end || end > text.len() {
            continue;
        }
        if start > cursor {
            out.push(MessageElement::Text {
                text: text[cursor..start].to_string(),
            });
        }
        out.push(MessageElement::At {
            target_id: uid,
            display,
        });
        cursor = end;
    }
    if cursor < text.len() {
        out.push(MessageElement::Text {
            text: text[cursor..].to_string(),
        });
    }
}

fn extract_sent_id_and_ts(updates: &tl::enums::Updates) -> (u64, i64) {
    let fallback_ts = now_secs();
    match updates {
        tl::enums::Updates::UpdateShortSentMessage(m) => (m.id.max(0) as u64, m.date as i64),
        tl::enums::Updates::Updates(u) => {
            for upd in &u.updates {
                match upd {
                    tl::enums::Update::MessageId(mid) => {
                        return (mid.id.max(0) as u64, u.date as i64);
                    }
                    tl::enums::Update::NewMessage(nm) => {
                        if let tl::enums::Message::Message(m) = &nm.message {
                            return (m.id.max(0) as u64, m.date as i64);
                        }
                    }
                    tl::enums::Update::NewChannelMessage(nm) => {
                        if let tl::enums::Message::Message(m) = &nm.message {
                            return (m.id.max(0) as u64, m.date as i64);
                        }
                    }
                    _ => {}
                }
            }
            (0, u.date as i64)
        }
        _ => (0, fallback_ts),
    }
}
