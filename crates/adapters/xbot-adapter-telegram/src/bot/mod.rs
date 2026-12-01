use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use dashmap::DashMap;
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast, watch};
use xbot_domain::{
    CmdResult, DomainError, DomainEvent, DomainResult, FieldSpec, FriendProfile,
    GroupMemberProfile, GroupOp, GroupProfile, GroupRole, InboundMessage, MessageElement,
    MessageReceipt, ProtoSpec, ProtocolFactory, ProtocolSession, QueryResult, RecallTarget,
    ReqDecision, SessionCmd, SessionQuery, SessionState, StrangerProfile,
};

use crate::config::{
    SharedGlobalTelegramConfig, TelegramBotSettings, build_http_client, resolve_bot_api_base_url,
    resolve_proxy_url,
};
use crate::mapping::{
    OutboundMediaKind, TopicRegistry, load_outbound_media, prepare_outbound_message,
};

const POLL_TIMEOUT_SECS: u64 = 25;
const RETRY_BACKOFF_SECS: [u64; 5] = [2, 5, 10, 20, 30];

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub struct TelegramBotFactory {
    data_dir: PathBuf,
    global_cfg: SharedGlobalTelegramConfig,
}

impl TelegramBotFactory {
    pub fn new(data_dir: PathBuf, global_cfg: SharedGlobalTelegramConfig) -> Self {
        Self {
            data_dir,
            global_cfg,
        }
    }
}

impl ProtocolFactory for TelegramBotFactory {
    fn spec(&self) -> ProtoSpec {
        ProtoSpec {
            id: "telegram-bot",
            display_name: "Telegram Bot",
            summary: "Telegram 官方 Bot API 驱动（长轮询），支持私聊、群组、超级群话题与频道，零封号风险",
            implemented: true,
            badge: "Bot API",
            fields: vec![
                FieldSpec {
                    key: "botToken",
                    label: "Bot Token",
                    field_type: "password",
                    required: true,
                    placeholder: "123456789:AAEhBOweik6ad6...",
                    default_value: "",
                    help: "通过 @BotFather 创建机器人获取的令牌；留空实例 ID 时将自动使用 Token 前缀数字作为 bot_id",
                },
                FieldSpec {
                    key: "apiBaseUrl",
                    label: "Bot API 地址（可选）",
                    field_type: "text",
                    required: false,
                    placeholder: "留空使用全局设置或 https://api.telegram.org",
                    default_value: "",
                    help: "支持填写反代地址或自建 Local Bot API Server 地址，覆盖全局默认",
                },
                FieldSpec {
                    key: "proxyUrl",
                    label: "代理地址（可选）",
                    field_type: "text",
                    required: false,
                    placeholder: "留空使用全局设置，如 socks5://127.0.0.1:1080 或 http://127.0.0.1:7890",
                    default_value: "",
                    help: "支持 HTTP / HTTPS / SOCKS5 代理，优先级高于全局代理设置",
                },
                FieldSpec {
                    key: "dropPendingUpdates",
                    label: "上线时忽略离线堆积消息",
                    field_type: "boolean",
                    required: false,
                    placeholder: "",
                    default_value: "false",
                    help: "开启后每次启动连接会跳过断线期间积压的历史更新",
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
        let parsed = TelegramBotSettings::from_value(&settings);
        Ok(Arc::new(TelegramBotSession::new(
            bot_id,
            nickname,
            parsed,
            self.data_dir.clone(),
            Arc::clone(&self.global_cfg),
        )))
    }
}

#[derive(Clone)]
struct ActiveRuntime {
    http: reqwest::Client,
    api_base_url: String,
    bot_token: String,
    stop_tx: watch::Sender<bool>,
}

pub struct TelegramBotSession {
    inner: Arc<TelegramBotInner>,
}

struct TelegramBotInner {
    bot_id: i64,
    nickname: StdMutex<String>,
    username: StdMutex<String>,
    settings: TelegramBotSettings,
    data_dir: PathBuf,
    global_cfg: SharedGlobalTelegramConfig,
    online: AtomicBool,
    connected_at: AtomicI64,
    runtime: Mutex<Option<ActiveRuntime>>,
    poll_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    topics: Arc<TopicRegistry>,
    friends: DashMap<i64, FriendProfile>,
    groups: DashMap<i64, GroupProfile>,
    group_members: DashMap<(i64, i64), GroupMemberProfile>,
    event_tx: broadcast::Sender<DomainEvent>,
}

impl TelegramBotSession {
    pub fn new(
        bot_id: i64,
        nickname: String,
        settings: TelegramBotSettings,
        data_dir: PathBuf,
        global_cfg: SharedGlobalTelegramConfig,
    ) -> Self {
        let (event_tx, _) = broadcast::channel(512);
        let topics_path = data_dir.join(bot_id.to_string()).join("tg_topics.json");
        Self {
            inner: Arc::new(TelegramBotInner {
                bot_id,
                nickname: StdMutex::new(nickname),
                username: StdMutex::new(String::new()),
                settings,
                data_dir,
                global_cfg,
                online: AtomicBool::new(false),
                connected_at: AtomicI64::new(0),
                runtime: Mutex::new(None),
                poll_task: Mutex::new(None),
                topics: Arc::new(TopicRegistry::load(Some(topics_path))),
                friends: DashMap::new(),
                groups: DashMap::new(),
                group_members: DashMap::new(),
                event_tx,
            }),
        }
    }
}

impl TelegramBotInner {
    fn resolve_runtime_endpoints(&self) -> (String, String) {
        let g = self
            .global_cfg
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let base_url = resolve_bot_api_base_url(Some(&self.settings.api_base_url), Some(&g)).value;
        let proxy = resolve_proxy_url(Some(&self.settings.proxy_url), Some(&g)).value;
        (base_url, proxy)
    }

    async fn active_runtime(&self) -> DomainResult<ActiveRuntime> {
        if !self.online.load(Ordering::SeqCst) {
            return Err(DomainError::Offline(format!(
                "Telegram Bot {} 当前离线",
                self.bot_id
            )));
        }
        self.runtime
            .lock()
            .await
            .clone()
            .ok_or_else(|| DomainError::Offline(format!("Telegram Bot {} 未建立连接", self.bot_id)))
    }

    async fn call_api(rt: &ActiveRuntime, method: &str, payload: &Value) -> DomainResult<Value> {
        let url = format!("{}/bot{}/{}", rt.api_base_url, rt.bot_token, method);
        let resp = rt.http.post(&url).json(payload).send().await.map_err(|e| {
            DomainError::Protocol(format!("Telegram Bot API `{method}` 请求失败: {e}"))
        })?;

        let status = resp.status();
        let body: TgApiResponse<Value> = resp.json().await.map_err(|e| {
            DomainError::Protocol(format!(
                "Telegram Bot API `{method}` 响应解析失败 (HTTP {status}): {e}"
            ))
        })?;
        if !body.ok {
            return Err(DomainError::Protocol(format!(
                "Telegram Bot API `{method}` 错误 ({}): {}",
                body.error_code.unwrap_or(status.as_u16() as i64),
                body.description.unwrap_or_else(|| "unknown error".into())
            )));
        }
        Ok(body.result.unwrap_or(Value::Null))
    }

    async fn call_multipart(rt: &ActiveRuntime, method: &str, form: Form) -> DomainResult<Value> {
        let url = format!("{}/bot{}/{}", rt.api_base_url, rt.bot_token, method);
        let resp = rt
            .http
            .post(&url)
            .multipart(form)
            .send()
            .await
            .map_err(|e| {
                DomainError::Protocol(format!("Telegram Bot API `{method}` 上传失败: {e}"))
            })?;

        let status = resp.status();
        let body: TgApiResponse<Value> = resp.json().await.map_err(|e| {
            DomainError::Protocol(format!(
                "Telegram Bot API `{method}` 响应解析失败 (HTTP {status}): {e}"
            ))
        })?;
        if !body.ok {
            return Err(DomainError::Protocol(format!(
                "Telegram Bot API `{method}` 错误 ({}): {}",
                body.error_code.unwrap_or(status.as_u16() as i64),
                body.description.unwrap_or_else(|| "unknown error".into())
            )));
        }
        Ok(body.result.unwrap_or(Value::Null))
    }

    fn record_user_cache(&self, user: &TgUser) {
        let display = user.display_name();
        self.friends.insert(
            user.id,
            FriendProfile {
                user_id: user.id,
                nickname: display,
                remark: user.username.clone().unwrap_or_default(),
                signature: String::new(),
                qid: user.username.clone().unwrap_or_default(),
                category_id: 0,
                sex: "unknown".into(),
                age: 0,
            },
        );
    }

    fn record_chat_cache(&self, chat: &TgChat) {
        if chat.chat_type == "private" {
            let name = chat.display_name();
            self.friends
                .entry(chat.id)
                .or_insert_with(|| FriendProfile {
                    user_id: chat.id,
                    nickname: name,
                    remark: chat.username.clone().unwrap_or_default(),
                    signature: String::new(),
                    qid: chat.username.clone().unwrap_or_default(),
                    category_id: 0,
                    sex: "unknown".into(),
                    age: 0,
                });
        } else {
            let name = chat.display_name();
            self.groups.insert(
                chat.id,
                GroupProfile {
                    group_id: chat.id,
                    group_name: name,
                    group_remark: String::new(),
                    member_count: 0,
                    max_member_count: 0,
                    created_time: 0,
                    description: String::new(),
                    announcement: String::new(),
                    all_shut_up: false,
                },
            );
        }
    }

    fn handle_update(&self, upd: TgUpdate) {
        if let Some(msg) = upd.message {
            self.handle_message(msg, false);
        } else if let Some(post) = upd.channel_post {
            self.handle_message(post, true);
        } else if let Some(cm) = upd.chat_member.or(upd.my_chat_member) {
            self.handle_chat_member_updated(cm);
        } else if let Some(react) = upd.message_reaction {
            self.handle_reaction_updated(react);
        } else if let Some(join_req) = upd.chat_join_request {
            self.record_chat_cache(&join_req.chat);
            self.record_user_cache(&join_req.from);
            let _ = self.event_tx.send(DomainEvent::GroupRequest {
                group_id: join_req.chat.id,
                user_id: join_req.from.id,
                inviter_id: None,
                sub_type: "add".to_string(),
                comment: join_req.bio.unwrap_or_default(),
                flag: format!("{}:{}", join_req.chat.id, join_req.from.id),
                time: join_req.date,
            });
        }
    }

    fn handle_message(&self, msg: TgMessage, is_channel_post: bool) {
        self.record_chat_cache(&msg.chat);
        if let Some(ref u) = msg.from {
            self.record_user_cache(u);
        }

        let is_private = msg.chat.chat_type == "private" && !is_channel_post;
        let is_group = !is_private;
        let thread_id = msg.message_thread_id.filter(|&tid| {
            msg.is_topic_message.unwrap_or(false) || (tid > 1 && msg.chat.is_forum.unwrap_or(false))
        });
        let topic_title = msg
            .reply_to_message
            .as_deref()
            .and_then(|r| r.forum_topic_created.as_ref())
            .map(|t| t.name.as_str())
            .or_else(|| msg.forum_topic_created.as_ref().map(|t| t.name.as_str()));

        let group_id = if is_group {
            Some(self.topics.to_onebot_group_id(
                msg.chat.id,
                thread_id,
                Some(&msg.chat.display_name()),
                topic_title,
            ))
        } else {
            None
        };

        let group_name = match group_id {
            Some(gid) => self.topics.display_name(gid, &msg.chat.display_name()),
            None => String::new(),
        };

        let (sender_id, sender_name) = if let Some(ref u) = msg.from {
            (u.id, u.display_name())
        } else if let Some(ref sc) = msg.sender_chat {
            (sc.id, sc.display_name())
        } else {
            (msg.chat.id, msg.chat.display_name())
        };

        if let Some(gid) = group_id
            && sender_id != 0
        {
            self.group_members
                .entry((gid, sender_id))
                .or_insert_with(|| GroupMemberProfile {
                    group_id: gid,
                    user_id: sender_id,
                    nickname: sender_name.clone(),
                    card: String::new(),
                    role: GroupRole::Member,
                    level: 0,
                    special_title: String::new(),
                    join_time: 0,
                    last_sent_time: msg.date,
                    shut_up_timestamp: 0,
                });
        }

        let elements = parse_tg_message_elements(&msg, thread_id);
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
                sender_name: sender_name.clone(),
                sender_card: String::new(),
                sender_level: 0,
                sender_role: GroupRole::Member,
                target_id: if is_group {
                    group_id.unwrap_or(msg.chat.id)
                } else {
                    self.bot_id
                },
                sequence: msg.message_id.max(0) as u64,
                client_sequence: msg.message_id.max(0) as u64,
                random: 0,
                time: msg.date,
                elements,
            }));
    }

    fn handle_chat_member_updated(&self, cm: TgChatMemberUpdated) {
        self.record_chat_cache(&cm.chat);
        self.record_user_cache(&cm.from);
        let target_user = &cm.new_chat_member.user;
        self.record_user_cache(target_user);

        let old_s = cm.old_chat_member.status.as_str();
        let new_s = cm.new_chat_member.status.as_str();
        let was_in = matches!(old_s, "member" | "administrator" | "creator" | "restricted");
        let now_in = matches!(new_s, "member" | "administrator" | "creator" | "restricted");

        if !was_in && now_in {
            let _ = self.event_tx.send(DomainEvent::GroupMemberIncrease {
                group_id: cm.chat.id,
                user_id: target_user.id,
                operator_id: cm.from.id,
                sub_type: "approve".to_string(),
                time: cm.date,
            });
        } else if was_in && !now_in {
            let sub_type = if new_s == "kicked" { "kick" } else { "leave" };
            let _ = self.event_tx.send(DomainEvent::GroupMemberDecrease {
                group_id: cm.chat.id,
                user_id: target_user.id,
                operator_id: cm.from.id,
                sub_type: sub_type.to_string(),
                time: cm.date,
            });
        } else if old_s != new_s && (old_s == "administrator" || new_s == "administrator") {
            let _ = self.event_tx.send(DomainEvent::GroupAdminChanged {
                group_id: cm.chat.id,
                user_id: target_user.id,
                is_admin: new_s == "administrator",
                time: cm.date,
            });
        }
    }

    fn handle_reaction_updated(&self, react: TgMessageReactionUpdated) {
        let operator_id = react
            .user
            .as_ref()
            .map(|u| u.id)
            .or_else(|| react.actor_chat.as_ref().map(|c| c.id))
            .unwrap_or(react.chat.id);
        let old_emojis: Vec<String> = react
            .old_reaction
            .iter()
            .filter_map(|r| r.emoji.clone())
            .collect();
        let new_emojis: Vec<String> = react
            .new_reaction
            .iter()
            .filter_map(|r| r.emoji.clone())
            .collect();

        for emoji in &new_emojis {
            if !old_emojis.contains(emoji) {
                let _ = self.event_tx.send(DomainEvent::GroupReactionUpdated {
                    group_id: react.chat.id,
                    operator_id,
                    sequence: react.message_id.max(0) as u64,
                    emoji_id: emoji.clone(),
                    is_add: true,
                    time: react.date,
                });
            }
        }
        for emoji in &old_emojis {
            if !new_emojis.contains(emoji) {
                let _ = self.event_tx.send(DomainEvent::GroupReactionUpdated {
                    group_id: react.chat.id,
                    operator_id,
                    sequence: react.message_id.max(0) as u64,
                    emoji_id: emoji.clone(),
                    is_add: false,
                    time: react.date,
                });
            }
        }
    }

    async fn send_message_impl(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        elements: &[MessageElement],
    ) -> DomainResult<MessageReceipt> {
        let rt = self.active_runtime().await?;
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

        let prepared = prepare_outbound_message(elements);
        let mut last_msg_id: u64 = 0;
        let mut last_ts: i64 = now_secs();
        let mut reply_consumed = false;
        let allowed_dir = self.data_dir.clone();

        if !prepared.media.is_empty() {
            let mut caption_used = false;
            for item in &prepared.media {
                let (method, field_name) = match item.kind {
                    OutboundMediaKind::Photo => ("sendPhoto", "photo"),
                    OutboundMediaKind::Voice => ("sendVoice", "voice"),
                    OutboundMediaKind::Video => ("sendVideo", "video"),
                    OutboundMediaKind::Document => ("sendDocument", "document"),
                };
                let caption = if !caption_used && !prepared.plain_text.trim().is_empty() {
                    caption_used = true;
                    Some(if prepared.has_html {
                        (prepared.html_text.clone(), Some("HTML"))
                    } else {
                        (prepared.plain_text.clone(), None)
                    })
                } else {
                    None
                };

                let is_remote_or_file_id = !item.source.starts_with("base64://")
                    && !item.source.starts_with("data:")
                    && !item.source.starts_with("file://")
                    && !item.source.starts_with('/')
                    && !item.source.starts_with("http://127.")
                    && !item.source.starts_with("http://localhost");

                let res = if is_remote_or_file_id
                    && (!item.source.starts_with("http://") || item.source.starts_with("https://"))
                {
                    let mut body = json!({
                        "chat_id": chat_id,
                        field_name: item.source,
                    });
                    if let Some(tid) = thread_id {
                        body["message_thread_id"] = json!(tid);
                    }
                    if !reply_consumed && let Some(rid) = prepared.reply_to_msg_id {
                        body["reply_parameters"] = json!({ "message_id": rid });
                        reply_consumed = true;
                    }
                    if let Some((ref cap, parse_mode)) = caption {
                        body["caption"] = json!(cap);
                        if let Some(pm) = parse_mode {
                            body["parse_mode"] = json!(pm);
                        }
                    }
                    Self::call_api(&rt, method, &body).await?
                } else {
                    let (bytes, fname) = load_outbound_media(
                        &rt.http,
                        &item.source,
                        &item.file_name,
                        Some(&allowed_dir),
                    )
                    .await?;
                    let mut form = Form::new()
                        .text("chat_id", chat_id.to_string())
                        .part(field_name, Part::bytes(bytes).file_name(fname));
                    if let Some(tid) = thread_id {
                        form = form.text("message_thread_id", tid.to_string());
                    }
                    if !reply_consumed && let Some(rid) = prepared.reply_to_msg_id {
                        form =
                            form.text("reply_parameters", json!({ "message_id": rid }).to_string());
                        reply_consumed = true;
                    }
                    if let Some((cap, parse_mode)) = caption {
                        form = form.text("caption", cap);
                        if let Some(pm) = parse_mode {
                            form = form.text("parse_mode", pm);
                        }
                    }
                    Self::call_multipart(&rt, method, form).await?
                };

                if let Some(id) = res.get("message_id").and_then(Value::as_u64) {
                    last_msg_id = id;
                }
                if let Some(d) = res.get("date").and_then(Value::as_i64) {
                    last_ts = d;
                }
            }
        } else if let Some(emoji) = prepared.dice_emoji {
            let mut body = json!({
                "chat_id": chat_id,
                "emoji": emoji,
            });
            if let Some(tid) = thread_id {
                body["message_thread_id"] = json!(tid);
            }
            if let Some(rid) = prepared.reply_to_msg_id {
                body["reply_parameters"] = json!({ "message_id": rid });
            }
            let res = Self::call_api(&rt, "sendDice", &body).await?;
            last_msg_id = res.get("message_id").and_then(Value::as_u64).unwrap_or(0);
            last_ts = res.get("date").and_then(Value::as_i64).unwrap_or(last_ts);
        } else if !prepared.plain_text.is_empty() {
            let mut body = json!({
                "chat_id": chat_id,
                "text": if prepared.has_html { &prepared.html_text } else { &prepared.plain_text },
            });
            if prepared.has_html {
                body["parse_mode"] = json!("HTML");
            }
            if let Some(tid) = thread_id {
                body["message_thread_id"] = json!(tid);
            }
            if let Some(rid) = prepared.reply_to_msg_id {
                body["reply_parameters"] = json!({ "message_id": rid });
            }
            let res = Self::call_api(&rt, "sendMessage", &body).await?;
            last_msg_id = res.get("message_id").and_then(Value::as_u64).unwrap_or(0);
            last_ts = res.get("date").and_then(Value::as_i64).unwrap_or(last_ts);
        } else {
            return Err(DomainError::InvalidInput {
                field: "message".into(),
                reason: "消息内容为空".into(),
            });
        }

        Ok(MessageReceipt {
            sequence: last_msg_id,
            client_sequence: last_msg_id,
            random: 0,
            timestamp: last_ts,
        })
    }
}

#[async_trait]
impl ProtocolSession for TelegramBotSession {
    fn state(&self) -> SessionState {
        let s = &self.inner;
        let online = s.online.load(Ordering::SeqCst);
        let started = s.connected_at.load(Ordering::SeqCst);
        let uptime_secs = if online && started > 0 {
            (now_secs() - started).max(0)
        } else {
            0
        };
        let nick = s.nickname.lock().unwrap_or_else(|e| e.into_inner()).clone();
        SessionState {
            protocol: "telegram-bot",
            bot_id: s.bot_id,
            nickname: nick,
            online,
            uptime_secs,
            avatar_url: None,
        }
    }

    fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.inner.event_tx.subscribe()
    }

    fn emit(&self, event: DomainEvent) {
        let _ = self.inner.event_tx.send(event);
    }

    async fn set_online(&self, online: bool) -> DomainResult<()> {
        let s = &self.inner;
        if !online {
            if let Some(rt) = s.runtime.lock().await.take() {
                let _ = rt.stop_tx.send(true);
            }
            if let Some(handle) = s.poll_task.lock().await.take() {
                handle.abort();
            }
            let was_online = s.online.swap(false, Ordering::SeqCst);
            s.connected_at.store(0, Ordering::SeqCst);
            if was_online {
                let _ = s.event_tx.send(DomainEvent::Offline {
                    bot_id: s.bot_id,
                    reason: "manual disconnect".to_string(),
                });
            }
            return Ok(());
        }

        if s.online.load(Ordering::SeqCst) {
            return Ok(());
        }

        let token = s.settings.bot_token.trim().to_string();
        if token.is_empty() {
            return Err(DomainError::InvalidInput {
                field: "botToken".into(),
                reason: "请先在实例设置中配置 Telegram Bot Token".into(),
            });
        }

        let (api_base_url, proxy_url) = s.resolve_runtime_endpoints();
        let http = build_http_client(
            (!proxy_url.is_empty()).then_some(proxy_url.as_str()),
            Duration::from_secs(POLL_TIMEOUT_SECS + 15),
        )
        .map_err(|e| DomainError::InvalidInput {
            field: "proxyUrl".into(),
            reason: e,
        })?;

        let (stop_tx, mut stop_rx) = watch::channel(false);
        let rt = ActiveRuntime {
            http,
            api_base_url,
            bot_token: token,
            stop_tx,
        };

        // Verify token via getMe
        let me_val = TelegramBotInner::call_api(&rt, "getMe", &json!({})).await?;
        let me: TgUser = serde_json::from_value(me_val)
            .map_err(|e| DomainError::Protocol(format!("解析 getMe 失败: {e}")))?;
        let resolved_nick = me.display_name();
        {
            let mut n = s.nickname.lock().unwrap_or_else(|e| e.into_inner());
            if n.trim().is_empty() || *n == s.bot_id.to_string() {
                *n = resolved_nick.clone();
            }
        }
        if let Some(uname) = me.username {
            *s.username.lock().unwrap_or_else(|e| e.into_inner()) = uname;
        }

        // Optionally drop pending updates before starting poll loop
        let mut initial_offset: i64 = 0;
        if s.settings.drop_pending_updates
            && let Ok(val) = TelegramBotInner::call_api(
                &rt,
                "getUpdates",
                &json!({ "offset": -1, "limit": 1, "timeout": 0 }),
            )
            .await
            && let Ok(list) = serde_json::from_value::<Vec<TgUpdate>>(val)
            && let Some(last) = list.last()
        {
            initial_offset = last.update_id + 1;
        }

        *s.runtime.lock().await = Some(rt.clone());
        s.connected_at.store(now_secs(), Ordering::SeqCst);
        s.online.store(true, Ordering::SeqCst);

        let nick_for_ev = s.nickname.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let _ = s.event_tx.send(DomainEvent::Online {
            bot_id: s.bot_id,
            nickname: nick_for_ev,
        });

        // Spawn long-polling worker
        let session = Arc::clone(&self.inner);
        let handle = tokio::spawn(async move {
            let mut offset = initial_offset;
            let mut fail_idx: usize = 0;
            let allowed = json!([
                "message",
                "channel_post",
                "chat_member",
                "my_chat_member",
                "message_reaction",
                "chat_join_request"
            ]);
            loop {
                if *stop_rx.borrow() {
                    break;
                }
                let payload = json!({
                    "offset": offset,
                    "timeout": POLL_TIMEOUT_SECS,
                    "allowed_updates": allowed,
                });
                let poll_fut = TelegramBotInner::call_api(&rt, "getUpdates", &payload);
                let result = tokio::select! {
                    _ = stop_rx.changed() => break,
                    res = poll_fut => res,
                };
                match result {
                    Ok(val) => {
                        fail_idx = 0;
                        match serde_json::from_value::<Vec<TgUpdate>>(val) {
                            Ok(updates) => {
                                for u in updates {
                                    offset = offset.max(u.update_id + 1);
                                    session.handle_update(u);
                                }
                            }
                            Err(e) => {
                                tracing::warn!(
                                    bot_id = session.bot_id,
                                    error = %e,
                                    "Telegram Bot getUpdates decode failed"
                                );
                            }
                        }
                    }
                    Err(e) => {
                        let delay = RETRY_BACKOFF_SECS[fail_idx.min(RETRY_BACKOFF_SECS.len() - 1)];
                        fail_idx = fail_idx.saturating_add(1);
                        tracing::warn!(
                            bot_id = session.bot_id,
                            retry_in_secs = delay,
                            error = %e,
                            "Telegram Bot getUpdates failed; backing off"
                        );
                        tokio::select! {
                            _ = stop_rx.changed() => break,
                            _ = tokio::time::sleep(Duration::from_secs(delay)) => {}
                        }
                    }
                }
            }
        });
        *s.poll_task.lock().await = Some(handle);
        Ok(())
    }

    async fn execute(&self, cmd: SessionCmd) -> DomainResult<CmdResult> {
        let s = &self.inner;
        match cmd {
            SessionCmd::SendMsg {
                group_id,
                user_id,
                elements,
            } => {
                let receipt = s.send_message_impl(group_id, user_id, &elements).await?;
                Ok(CmdResult::Receipt(receipt))
            }
            SessionCmd::Recall(target) => {
                let rt = s.active_runtime().await?;
                let (chat_id, msg_id) = match target {
                    RecallTarget::Group {
                        group_id, sequence, ..
                    } => (s.topics.resolve_target(group_id).0, sequence as i32),
                    RecallTarget::Private {
                        user_id, sequence, ..
                    } => (user_id, sequence as i32),
                };
                TelegramBotInner::call_api(
                    &rt,
                    "deleteMessage",
                    &json!({ "chat_id": chat_id, "message_id": msg_id }),
                )
                .await?;
                Ok(CmdResult::Unit)
            }
            SessionCmd::Group { group_id, op } => {
                let rt = s.active_runtime().await?;
                let (chat_id, _) = s.topics.resolve_target(group_id);
                match op {
                    GroupOp::Kick {
                        user_id,
                        reject_add,
                    } => {
                        TelegramBotInner::call_api(
                            &rt,
                            "banChatMember",
                            &json!({ "chat_id": chat_id, "user_id": user_id }),
                        )
                        .await?;
                        if !reject_add {
                            let _ = TelegramBotInner::call_api(
                                &rt,
                                "unbanChatMember",
                                &json!({
                                    "chat_id": chat_id,
                                    "user_id": user_id,
                                    "only_if_banned": true
                                }),
                            )
                            .await;
                        }
                    }
                    GroupOp::Ban {
                        user_id,
                        duration_secs,
                    } => {
                        let perms = if duration_secs == 0 {
                            json!({
                                "can_send_messages": true,
                                "can_send_audios": true,
                                "can_send_documents": true,
                                "can_send_photos": true,
                                "can_send_videos": true,
                                "can_send_other_messages": true
                            })
                        } else {
                            json!({ "can_send_messages": false })
                        };
                        let mut body = json!({
                            "chat_id": chat_id,
                            "user_id": user_id,
                            "permissions": perms,
                        });
                        if duration_secs > 0 {
                            body["until_date"] = json!(now_secs() + duration_secs as i64);
                        }
                        TelegramBotInner::call_api(&rt, "restrictChatMember", &body).await?;
                    }
                    GroupOp::WholeBan { enable } => {
                        let allow = !enable;
                        TelegramBotInner::call_api(
                            &rt,
                            "setChatPermissions",
                            &json!({
                                "chat_id": chat_id,
                                "permissions": {
                                    "can_send_messages": allow,
                                    "can_send_audios": allow,
                                    "can_send_documents": allow,
                                    "can_send_photos": allow,
                                    "can_send_videos": allow,
                                    "can_send_other_messages": allow
                                }
                            }),
                        )
                        .await?;
                    }
                    GroupOp::SetAdmin { user_id, enable } => {
                        TelegramBotInner::call_api(
                            &rt,
                            "promoteChatMember",
                            &json!({
                                "chat_id": chat_id,
                                "user_id": user_id,
                                "can_manage_chat": enable,
                                "can_delete_messages": enable,
                                "can_restrict_members": enable,
                                "can_invite_users": enable,
                                "can_pin_messages": enable
                            }),
                        )
                        .await?;
                    }
                    GroupOp::SetName { name } => {
                        TelegramBotInner::call_api(
                            &rt,
                            "setChatTitle",
                            &json!({ "chat_id": chat_id, "title": name }),
                        )
                        .await?;
                    }
                    GroupOp::SetTitle { user_id, title } => {
                        TelegramBotInner::call_api(
                            &rt,
                            "setChatAdministratorCustomTitle",
                            &json!({
                                "chat_id": chat_id,
                                "user_id": user_id,
                                "custom_title": title
                            }),
                        )
                        .await?;
                    }
                    GroupOp::Leave => {
                        TelegramBotInner::call_api(
                            &rt,
                            "leaveChat",
                            &json!({ "chat_id": chat_id }),
                        )
                        .await?;
                        s.groups.remove(&chat_id);
                    }
                    GroupOp::React {
                        sequence,
                        emoji_id,
                        is_add,
                    } => {
                        let reaction = if is_add {
                            json!([{ "type": "emoji", "emoji": emoji_id }])
                        } else {
                            json!([])
                        };
                        TelegramBotInner::call_api(
                            &rt,
                            "setMessageReaction",
                            &json!({
                                "chat_id": chat_id,
                                "message_id": sequence as i32,
                                "reaction": reaction
                            }),
                        )
                        .await?;
                    }
                    GroupOp::SetCard { .. } => {
                        return Err(DomainError::UnsupportedOperation(
                            "Telegram Bot API 不支持修改群成员名片".into(),
                        ));
                    }
                }
                Ok(CmdResult::Unit)
            }
            SessionCmd::ReviewReq(ReqDecision::Group { flag, approve, .. }) => {
                let rt = s.active_runtime().await?;
                let (chat_str, user_str) =
                    flag.split_once(':')
                        .ok_or_else(|| DomainError::InvalidInput {
                            field: "flag".into(),
                            reason: "Telegram 入群请求 flag 格式应为 `<chat_id>:<user_id>`".into(),
                        })?;
                let chat_id: i64 = chat_str.parse().map_err(|_| DomainError::InvalidInput {
                    field: "flag".into(),
                    reason: "无效的 chat_id".into(),
                })?;
                let user_id: i64 = user_str.parse().map_err(|_| DomainError::InvalidInput {
                    field: "flag".into(),
                    reason: "无效的 user_id".into(),
                })?;
                let method = if approve {
                    "approveChatJoinRequest"
                } else {
                    "declineChatJoinRequest"
                };
                TelegramBotInner::call_api(
                    &rt,
                    method,
                    &json!({ "chat_id": chat_id, "user_id": user_id }),
                )
                .await?;
                Ok(CmdResult::Unit)
            }
            SessionCmd::UploadForward { .. }
            | SessionCmd::Social(_)
            | SessionCmd::ReviewReq(ReqDecision::Friend { .. }) => Err(
                DomainError::UnsupportedOperation("Telegram Bot API 不支持该操作".into()),
            ),
        }
    }

    async fn query(&self, query: SessionQuery) -> DomainResult<QueryResult> {
        let s = &self.inner;
        match query {
            SessionQuery::Friends { .. } => Ok(QueryResult::Friends(
                s.friends.iter().map(|e| e.value().clone()).collect(),
            )),
            SessionQuery::Stranger { user_id } => {
                if let Some(u) = s.friends.get(&user_id) {
                    return Ok(QueryResult::Stranger(StrangerProfile {
                        user_id,
                        uid: u.qid.clone(),
                        qid: u.qid.clone(),
                        nickname: u.nickname.clone(),
                        remark: u.remark.clone(),
                        signature: String::new(),
                        age: 0,
                        sex: "unknown".into(),
                        level: 0,
                        reg_time: 0,
                    }));
                }
                let rt = s.active_runtime().await?;
                let val =
                    TelegramBotInner::call_api(&rt, "getChat", &json!({ "chat_id": user_id }))
                        .await?;
                let chat: TgChat = serde_json::from_value(val)
                    .map_err(|e| DomainError::Protocol(format!("解析 getChat 失败: {e}")))?;
                Ok(QueryResult::Stranger(StrangerProfile {
                    user_id: chat.id,
                    uid: chat.username.clone().unwrap_or_default(),
                    qid: chat.username.clone().unwrap_or_default(),
                    nickname: chat.display_name(),
                    remark: String::new(),
                    signature: chat.bio.unwrap_or_default(),
                    age: 0,
                    sex: "unknown".into(),
                    level: 0,
                    reg_time: 0,
                }))
            }
            SessionQuery::Groups { .. } => {
                let mut map: HashMap<i64, GroupProfile> = s
                    .groups
                    .iter()
                    .map(|e| (*e.key(), e.value().clone()))
                    .collect();
                for topic_group in s.topics.list_topic_groups() {
                    map.entry(topic_group.group_id).or_insert(topic_group);
                }
                Ok(QueryResult::Groups(map.into_values().collect()))
            }
            SessionQuery::GroupMembers { group_id, .. } => {
                let rt = s.active_runtime().await?;
                let (chat_id, _) = s.topics.resolve_target(group_id);
                let mut members: HashMap<i64, GroupMemberProfile> = s
                    .group_members
                    .iter()
                    .filter(|e| e.key().0 == group_id || e.key().0 == chat_id)
                    .map(|e| (e.key().1, e.value().clone()))
                    .collect();

                if let Ok(val) = TelegramBotInner::call_api(
                    &rt,
                    "getChatAdministrators",
                    &json!({ "chat_id": chat_id }),
                )
                .await
                    && let Ok(admins) = serde_json::from_value::<Vec<TgChatMember>>(val)
                {
                    for adm in admins {
                        let role = match adm.status.as_str() {
                            "creator" => GroupRole::Owner,
                            "administrator" => GroupRole::Admin,
                            _ => GroupRole::Member,
                        };
                        members.insert(
                            adm.user.id,
                            GroupMemberProfile {
                                group_id,
                                user_id: adm.user.id,
                                nickname: adm.user.display_name(),
                                card: String::new(),
                                role,
                                level: 0,
                                special_title: adm.custom_title.unwrap_or_default(),
                                join_time: 0,
                                last_sent_time: 0,
                                shut_up_timestamp: 0,
                            },
                        );
                    }
                }
                Ok(QueryResult::GroupMembers(members.into_values().collect()))
            }
            SessionQuery::MediaUrl { file_key } => {
                let rt = s.active_runtime().await?;
                let val =
                    TelegramBotInner::call_api(&rt, "getFile", &json!({ "file_id": file_key }))
                        .await?;
                let file_path = val
                    .get("file_path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| DomainError::NotFound("Telegram 未返回文件路径".into()))?;
                Ok(QueryResult::MediaUrl(format!(
                    "{}/file/bot{}/{}",
                    rt.api_base_url, rt.bot_token, file_path
                )))
            }
            SessionQuery::GroupNotices { .. } => Ok(QueryResult::GroupNotices(Vec::new())),
            SessionQuery::ForwardNodes { .. } => Ok(QueryResult::ForwardNodes(Vec::new())),
            SessionQuery::Credentials => Ok(QueryResult::Credentials(HashMap::new())),
        }
    }
}

// ---------------- Bot API DTOs & Inbound Message Parsing ----------------

#[derive(Deserialize)]
struct TgApiResponse<T> {
    ok: bool,
    result: Option<T>,
    error_code: Option<i64>,
    description: Option<String>,
}

#[derive(Deserialize)]
struct TgUpdate {
    update_id: i64,
    message: Option<TgMessage>,
    channel_post: Option<TgMessage>,
    chat_member: Option<TgChatMemberUpdated>,
    my_chat_member: Option<TgChatMemberUpdated>,
    message_reaction: Option<TgMessageReactionUpdated>,
    chat_join_request: Option<TgChatJoinRequest>,
}

#[derive(Deserialize, Clone)]
struct TgUser {
    id: i64,
    first_name: String,
    #[serde(default)]
    last_name: Option<String>,
    #[serde(default)]
    username: Option<String>,
}

impl TgUser {
    fn display_name(&self) -> String {
        match &self.last_name {
            Some(l) if !l.trim().is_empty() => format!("{} {}", self.first_name, l.trim()),
            _ => self.first_name.clone(),
        }
    }
}

#[derive(Deserialize, Clone)]
struct TgChat {
    id: i64,
    #[serde(rename = "type")]
    chat_type: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    first_name: Option<String>,
    #[serde(default)]
    last_name: Option<String>,
    #[serde(default)]
    is_forum: Option<bool>,
    #[serde(default)]
    bio: Option<String>,
}

impl TgChat {
    fn display_name(&self) -> String {
        if let Some(t) = self.title.as_deref().filter(|s| !s.trim().is_empty()) {
            return t.to_string();
        }
        match (&self.first_name, &self.last_name) {
            (Some(f), Some(l)) if !l.trim().is_empty() => format!("{f} {}", l.trim()),
            (Some(f), _) => f.clone(),
            _ => self.username.clone().unwrap_or_else(|| self.id.to_string()),
        }
    }
}

#[derive(Deserialize)]
struct TgForumTopicCreated {
    name: String,
}

#[derive(Deserialize)]
struct TgEntity {
    #[serde(rename = "type")]
    entity_type: String,
    offset: usize,
    length: usize,
    #[serde(default)]
    user: Option<TgUser>,
}

#[derive(Deserialize)]
struct TgPhotoSize {
    file_id: String,
    #[serde(default)]
    file_size: Option<u64>,
}

#[derive(Deserialize)]
struct TgMediaFile {
    file_id: String,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    file_size: Option<u64>,
}

#[derive(Deserialize)]
struct TgDice {
    value: u8,
}

#[derive(Deserialize)]
struct TgMessage {
    message_id: i64,
    #[serde(default)]
    message_thread_id: Option<i32>,
    #[serde(default)]
    is_topic_message: Option<bool>,
    #[serde(default)]
    from: Option<TgUser>,
    #[serde(default)]
    sender_chat: Option<TgChat>,
    date: i64,
    chat: TgChat,
    #[serde(default)]
    reply_to_message: Option<Box<TgMessage>>,
    #[serde(default)]
    forum_topic_created: Option<TgForumTopicCreated>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    entities: Vec<TgEntity>,
    #[serde(default)]
    caption: Option<String>,
    #[serde(default)]
    caption_entities: Vec<TgEntity>,
    #[serde(default)]
    photo: Vec<TgPhotoSize>,
    #[serde(default)]
    voice: Option<TgMediaFile>,
    #[serde(default)]
    audio: Option<TgMediaFile>,
    #[serde(default)]
    video: Option<TgMediaFile>,
    #[serde(default)]
    animation: Option<TgMediaFile>,
    #[serde(default)]
    sticker: Option<TgMediaFile>,
    #[serde(default)]
    document: Option<TgMediaFile>,
    #[serde(default)]
    dice: Option<TgDice>,
}

#[derive(Deserialize)]
struct TgChatMember {
    status: String,
    user: TgUser,
    #[serde(default)]
    custom_title: Option<String>,
}

#[derive(Deserialize)]
struct TgChatMemberUpdated {
    chat: TgChat,
    from: TgUser,
    date: i64,
    old_chat_member: TgChatMember,
    new_chat_member: TgChatMember,
}

#[derive(Deserialize)]
struct TgReactionType {
    #[serde(default)]
    emoji: Option<String>,
}

#[derive(Deserialize)]
struct TgMessageReactionUpdated {
    chat: TgChat,
    message_id: i64,
    #[serde(default)]
    user: Option<TgUser>,
    #[serde(default)]
    actor_chat: Option<TgChat>,
    date: i64,
    #[serde(default)]
    old_reaction: Vec<TgReactionType>,
    #[serde(default)]
    new_reaction: Vec<TgReactionType>,
}

#[derive(Deserialize)]
struct TgChatJoinRequest {
    chat: TgChat,
    from: TgUser,
    date: i64,
    #[serde(default)]
    bio: Option<String>,
}

/// Converts UTF-16 code-unit offsets (used by Telegram Bot API & MTProto) to UTF-8 byte offsets.
pub(crate) fn utf16_offset_to_byte_idx(s: &str, utf16_offset: usize) -> usize {
    let mut u16_pos = 0;
    for (byte_idx, ch) in s.char_indices() {
        if u16_pos >= utf16_offset {
            return byte_idx;
        }
        u16_pos += ch.len_utf16();
    }
    s.len()
}

fn parse_text_with_entities(text: &str, entities: &[TgEntity], out: &mut Vec<MessageElement>) {
    if text.is_empty() {
        return;
    }
    let mut mention_spans: Vec<(usize, usize, i64, String)> = entities
        .iter()
        .filter_map(|e| match e.entity_type.as_str() {
            "text_mention" => {
                let user = e.user.as_ref()?;
                let start = utf16_offset_to_byte_idx(text, e.offset);
                let end = utf16_offset_to_byte_idx(text, e.offset + e.length);
                Some((start, end, user.id, text[start..end].to_string()))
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

fn parse_tg_message_elements(msg: &TgMessage, thread_id: Option<i32>) -> Vec<MessageElement> {
    let mut elements = Vec::new();

    if let Some(ref reply) = msg.reply_to_message {
        let is_topic_root_only =
            thread_id.is_some_and(|tid| reply.message_id == tid as i64) && reply.text.is_none();
        if !is_topic_root_only && reply.message_id > 0 {
            let reply_sender = reply
                .from
                .as_ref()
                .map(|u| u.id)
                .or_else(|| reply.sender_chat.as_ref().map(|c| c.id))
                .unwrap_or(0);
            elements.push(MessageElement::Reply {
                sequence: reply.message_id as u64,
                sender_id: reply_sender,
                timestamp: reply.date,
            });
        }
    }

    if let Some(ref text) = msg.text {
        parse_text_with_entities(text, &msg.entities, &mut elements);
    }

    if let Some(photo) = msg
        .photo
        .iter()
        .max_by_key(|p| p.file_size.unwrap_or(0))
        .or_else(|| msg.photo.last())
    {
        elements.push(MessageElement::Image {
            file: photo.file_id.clone(),
            url: String::new(),
            summary: String::new(),
            sub_type: 0,
        });
    }

    if let Some(ref sticker) = msg.sticker {
        elements.push(MessageElement::Image {
            file: sticker.file_id.clone(),
            url: String::new(),
            summary: "[sticker]".to_string(),
            sub_type: 1,
        });
    }

    if let Some(voice) = msg.voice.as_ref().or(msg.audio.as_ref()) {
        elements.push(MessageElement::Record {
            file: voice.file_id.clone(),
            url: String::new(),
        });
    }

    if let Some(video) = msg.video.as_ref().or(msg.animation.as_ref()) {
        elements.push(MessageElement::Video {
            file: video.file_id.clone(),
            url: String::new(),
        });
    }

    if let Some(ref doc) = msg.document {
        elements.push(MessageElement::File {
            file_id: doc.file_id.clone(),
            file_name: doc
                .file_name
                .clone()
                .unwrap_or_else(|| "file.bin".to_string()),
            file_size: doc.file_size.unwrap_or(0),
            url: String::new(),
        });
    }

    if let Some(ref dice) = msg.dice {
        elements.push(MessageElement::Dice { value: dice.value });
    }

    if let Some(ref caption) = msg.caption {
        parse_text_with_entities(caption, &msg.caption_entities, &mut elements);
    }

    elements
}
