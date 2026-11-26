use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use serde_json::{Value, json};
use xbot_domain::{
    DomainEvent, InboundMessage, MediaIndexEntry, MessageElement, MessageId, MessageStorePort,
    SenderSnapshot, StoredMessage,
};

use crate::config::MessageFormat;
use crate::cq::{elements_to_segments, segments_to_cq_string};
use crate::types::OneBotSender;

pub struct EventConverter {
    store: Arc<dyn MessageStorePort>,
    self_sent_dedup: DashMap<String, Instant>,
    pub history_sync_enabled: AtomicBool,
}

impl EventConverter {
    pub fn new(store: Arc<dyn MessageStorePort>) -> Self {
        Self {
            store,
            self_sent_dedup: DashMap::new(),
            history_sync_enabled: AtomicBool::new(true),
        }
    }

    pub fn set_history_sync_enabled(&self, enabled: bool) {
        self.history_sync_enabled.store(enabled, Ordering::Relaxed);
    }

    fn prune_dedup(&self) {
        let ttl = Duration::from_secs(120);
        self.self_sent_dedup.retain(|_, ts| ts.elapsed() < ttl);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_outbound_message(
        &self,
        self_id: i64,
        self_nick: &str,
        group_id: Option<i64>,
        target_id: Option<i64>,
        seq: u64,
        client_seq: u64,
        random: u32,
        timestamp: i64,
        elements: &[MessageElement],
    ) -> (i32, Value) {
        self.prune_dedup();
        let is_group = group_id.is_some();
        let session_id = group_id.or(target_id).unwrap_or(self_id);
        let msg_id = MessageId::compute(is_group, session_id, seq, random, timestamp).get();

        let dedup_key = format!("{is_group}:{session_id}:{seq}:{msg_id}");
        self.self_sent_dedup.insert(dedup_key, Instant::now());

        let segments = elements_to_segments(elements, |orig_seq| {
            self.store
                .find_by_sequence(is_group, session_id, orig_seq)
                .ok()
                .flatten()
                .map(|m| m.message_id)
        });
        let raw_message = segments_to_cq_string(&segments);

        let ob_sender = OneBotSender {
            user_id: self_id,
            nickname: self_nick.to_string(),
            card: if is_group {
                Some(self_nick.to_string())
            } else {
                None
            },
            sex: "unknown".to_string(),
            age: 0,
            area: None,
            level: None,
            role: if is_group {
                Some("member".to_string())
            } else {
                None
            },
            title: None,
        };

        let event_json = if let Some(gid) = group_id {
            json!({
                "time": timestamp,
                "self_id": self_id,
                "post_type": "message_sent",
                "message_type": "group",
                "sub_type": "normal",
                "message_id": msg_id,
                "message_seq": seq,
                "group_id": gid,
                "user_id": self_id,
                "anonymous": null,
                "message": segments,
                "raw_message": raw_message,
                "font": 0,
                "sender": ob_sender,
            })
        } else {
            json!({
                "time": timestamp,
                "self_id": self_id,
                "post_type": "message_sent",
                "message_type": "private",
                "sub_type": "friend",
                "message_id": msg_id,
                "message_seq": seq,
                "user_id": self_id,
                "target_id": session_id,
                "message": segments,
                "raw_message": raw_message,
                "font": 0,
                "sender": ob_sender,
            })
        };

        if self.history_sync_enabled.load(Ordering::Relaxed) {
            let _ = self.store.save_message(&StoredMessage {
                message_id: msg_id,
                is_group,
                session_id,
                sender_id: self_id,
                sender: SenderSnapshot {
                    user_id: self_id,
                    nickname: self_nick.to_string(),
                    card: ob_sender.card,
                    role: ob_sender.role,
                    level: None,
                },
                sequence: seq,
                client_sequence: client_seq,
                random,
                timestamp,
                elements: elements.to_vec(),
                event_json: event_json.clone(),
            });
        }

        (msg_id, event_json)
    }

    pub fn convert_domain_event(&self, self_id: i64, ev: &DomainEvent) -> Option<Value> {
        self.prune_dedup();
        match ev {
            DomainEvent::MessageReceived(inc) => self.convert_incoming_message(self_id, inc),
            DomainEvent::GroupMessageRecalled {
                group_id,
                operator_id,
                author_id,
                sequence,
                random,
                time,
            } => {
                let message_id = self
                    .store
                    .find_by_sequence(true, *group_id, *sequence)
                    .ok()
                    .flatten()
                    .map(|m| m.message_id)
                    .unwrap_or_else(|| {
                        MessageId::compute(true, *group_id, *sequence, *random, *time).get()
                    });
                Some(json!({
                    "time": time,
                    "self_id": self_id,
                    "post_type": "notice",
                    "notice_type": "group_recall",
                    "group_id": group_id,
                    "user_id": author_id,
                    "operator_id": operator_id,
                    "message_id": message_id,
                }))
            }
            DomainEvent::PrivateMessageRecalled {
                user_id,
                sequence,
                random,
                time,
            } => {
                let message_id = self
                    .store
                    .find_by_sequence(false, *user_id, *sequence)
                    .ok()
                    .flatten()
                    .map(|m| m.message_id)
                    .unwrap_or_else(|| {
                        MessageId::compute(false, *user_id, *sequence, *random, *time).get()
                    });
                Some(json!({
                    "time": time,
                    "self_id": self_id,
                    "post_type": "notice",
                    "notice_type": "friend_recall",
                    "user_id": user_id,
                    "message_id": message_id,
                }))
            }
            DomainEvent::GroupMemberIncrease {
                group_id,
                user_id,
                operator_id,
                sub_type,
                time,
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "notice",
                "notice_type": "group_increase",
                "sub_type": sub_type,
                "group_id": group_id,
                "operator_id": operator_id,
                "user_id": user_id,
            })),
            DomainEvent::GroupMemberDecrease {
                group_id,
                user_id,
                operator_id,
                sub_type,
                time,
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "notice",
                "notice_type": "group_decrease",
                "sub_type": sub_type,
                "group_id": group_id,
                "operator_id": operator_id,
                "user_id": user_id,
            })),
            DomainEvent::GroupAdminChanged {
                group_id,
                user_id,
                is_admin,
                time,
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "notice",
                "notice_type": "group_admin",
                "sub_type": if *is_admin { "set" } else { "unset" },
                "group_id": group_id,
                "user_id": user_id,
            })),
            DomainEvent::GroupBanChanged {
                group_id,
                operator_id,
                user_id,
                duration,
                time,
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "notice",
                "notice_type": "group_ban",
                "sub_type": if *duration == 0 { "lift_ban" } else { "ban" },
                "group_id": group_id,
                "operator_id": operator_id,
                "user_id": user_id,
                "duration": duration,
            })),
            DomainEvent::GroupReactionUpdated {
                group_id,
                operator_id,
                sequence,
                emoji_id,
                is_add,
                time,
            } => {
                let _ = self.store.update_reaction(
                    *group_id,
                    *sequence,
                    emoji_id,
                    *operator_id,
                    *is_add,
                    *time,
                );
                let message_id = self
                    .store
                    .find_by_sequence(true, *group_id, *sequence)
                    .ok()
                    .flatten()
                    .map(|m| m.message_id)
                    .unwrap_or_else(|| {
                        MessageId::compute(true, *group_id, *sequence, 0, *time).get()
                    });
                Some(json!({
                    "time": time,
                    "self_id": self_id,
                    "post_type": "notice",
                    "notice_type": "group_msg_emoji_like",
                    "sub_type": if *is_add { "add" } else { "remove" },
                    "group_id": group_id,
                    "user_id": operator_id,
                    "message_id": message_id,
                    "likes": [{ "emoji_id": emoji_id, "count": 1 }],
                }))
            }
            DomainEvent::PokeNotice {
                group_id,
                sender_id,
                target_id,
                action,
                suffix,
                time,
            } => {
                let mut obj = json!({
                    "time": time,
                    "self_id": self_id,
                    "post_type": "notice",
                    "notice_type": "notify",
                    "sub_type": "poke",
                    "user_id": sender_id,
                    "sender_id": sender_id,
                    "target_id": target_id,
                    "action": action,
                    "suffix": suffix,
                });
                if let Some(gid) = group_id {
                    obj["group_id"] = json!(gid);
                }
                Some(obj)
            }
            DomainEvent::FriendRequest {
                user_id,
                comment,
                flag,
                time,
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "request",
                "request_type": "friend",
                "user_id": user_id,
                "comment": comment,
                "flag": flag,
            })),
            DomainEvent::GroupRequest {
                group_id,
                user_id,
                sub_type,
                comment,
                flag,
                time,
                ..
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "request",
                "request_type": "group",
                "sub_type": sub_type,
                "group_id": group_id,
                "user_id": user_id,
                "comment": comment,
                "flag": flag,
            })),
            DomainEvent::Offline { bot_id, reason } => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64;
                Some(json!({
                    "time": now,
                    "self_id": bot_id,
                    "post_type": "notice",
                    "notice_type": "bot_offline",
                    "user_id": bot_id,
                    "tag": "offline",
                    "message": reason,
                }))
            }
            DomainEvent::Online { .. } => None,
        }
    }

    fn convert_incoming_message(&self, self_id: i64, inc: &InboundMessage) -> Option<Value> {
        let is_self = inc.sender_id == self_id;
        let session_id = if inc.is_group {
            inc.group_id.unwrap_or(0)
        } else if is_self {
            inc.target_id
        } else {
            inc.sender_id
        };

        let seq = if inc.sequence != 0 {
            inc.sequence
        } else {
            inc.client_sequence
        };
        let msg_id = MessageId::compute(inc.is_group, session_id, seq, inc.random, inc.time).get();

        let dedup_key = format!("{}:{session_id}:{seq}:{msg_id}", inc.is_group);
        if is_self && self.self_sent_dedup.contains_key(&dedup_key) {
            return None;
        }

        if self.history_sync_enabled.load(Ordering::Relaxed) {
            for el in &inc.elements {
                match el {
                    MessageElement::Image { file, url, .. } => {
                        let _ = self.store.save_media(&MediaIndexEntry {
                            media_type: "image".to_string(),
                            file_key: file.clone(),
                            file_uuid: String::new(),
                            file_name: file.clone(),
                            file_size: 0,
                            url: url.clone(),
                            local_path: String::new(),
                        });
                    }
                    MessageElement::Record { file, url } => {
                        let _ = self.store.save_media(&MediaIndexEntry {
                            media_type: "record".to_string(),
                            file_key: file.clone(),
                            file_uuid: String::new(),
                            file_name: file.clone(),
                            file_size: 0,
                            url: url.clone(),
                            local_path: String::new(),
                        });
                    }
                    _ => {}
                }
            }
        }

        let segments = elements_to_segments(&inc.elements, |orig_seq| {
            self.store
                .find_by_sequence(inc.is_group, session_id, orig_seq)
                .ok()
                .flatten()
                .map(|m| m.message_id)
        });
        let raw_message = segments_to_cq_string(&segments);

        let ob_sender = OneBotSender {
            user_id: inc.sender_id,
            nickname: inc.sender_name.clone(),
            card: if inc.is_group {
                Some(inc.sender_card.clone())
            } else {
                None
            },
            sex: "unknown".to_string(),
            age: 0,
            area: if inc.is_group {
                Some(String::new())
            } else {
                None
            },
            level: if inc.is_group {
                Some(inc.sender_level.to_string())
            } else {
                None
            },
            role: if inc.is_group {
                Some(inc.sender_role.as_str().to_string())
            } else {
                None
            },
            title: if inc.is_group {
                Some(String::new())
            } else {
                None
            },
        };

        let post_type = if is_self { "message_sent" } else { "message" };
        let event_json = if let Some(gid) = inc.group_id {
            json!({
                "time": inc.time,
                "self_id": self_id,
                "post_type": post_type,
                "message_type": "group",
                "sub_type": "normal",
                "message_id": msg_id,
                "message_seq": seq,
                "group_id": gid,
                "group_name": inc.group_name,
                "user_id": inc.sender_id,
                "anonymous": null,
                "message": segments,
                "raw_message": raw_message,
                "font": 0,
                "sender": ob_sender,
            })
        } else {
            json!({
                "time": inc.time,
                "self_id": self_id,
                "post_type": post_type,
                "message_type": "private",
                "sub_type": "friend",
                "message_id": msg_id,
                "message_seq": seq,
                "user_id": inc.sender_id,
                "target_id": inc.target_id,
                "message": segments,
                "raw_message": raw_message,
                "font": 0,
                "sender": ob_sender,
            })
        };

        if self.history_sync_enabled.load(Ordering::Relaxed) {
            let _ = self.store.save_message(&StoredMessage {
                message_id: msg_id,
                is_group: inc.is_group,
                session_id,
                sender_id: inc.sender_id,
                sender: SenderSnapshot {
                    user_id: inc.sender_id,
                    nickname: inc.sender_name.clone(),
                    card: ob_sender.card,
                    role: ob_sender.role,
                    level: ob_sender.level,
                },
                sequence: seq,
                client_sequence: inc.client_sequence,
                random: inc.random,
                timestamp: inc.time,
                elements: inc.elements.clone(),
                event_json: event_json.clone(),
            });
        }

        Some(event_json)
    }
}

pub fn make_lifecycle_event(self_id: i64, sub_type: &str, online: bool) -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    json!({
        "time": now,
        "self_id": self_id,
        "post_type": "meta_event",
        "meta_event_type": "lifecycle",
        "sub_type": sub_type,
        "status": { "online": online, "good": online }
    })
}

pub fn make_heartbeat_event(self_id: i64, online: bool, interval_ms: u64) -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    json!({
        "time": now,
        "self_id": self_id,
        "post_type": "meta_event",
        "meta_event_type": "heartbeat",
        "status": { "online": online, "good": online },
        "interval": interval_ms,
    })
}

pub fn shape_event_for_adapter(
    event: &Value,
    format: MessageFormat,
    report_self_message: bool,
) -> Option<Value> {
    let post_type = event
        .get("post_type")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if post_type == "message_sent" && !report_self_message {
        return None;
    }
    if format == MessageFormat::String && (post_type == "message" || post_type == "message_sent") {
        let mut cloned = event.clone();
        if let Some(raw) = cloned.get("raw_message").cloned() {
            cloned["message"] = raw;
        }
        return Some(cloned);
    }
    Some(event.clone())
}
