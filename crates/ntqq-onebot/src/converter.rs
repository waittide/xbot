use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use ntqq_core::{BotContext, BotEvent, IncomingMessage, MessageElement};
use serde_json::{Value, json};

use crate::config::MessageFormat;
use crate::cq::{elements_to_segments, segments_to_cq_string};
use crate::message_id::{group_message_id, private_message_id};
use crate::store::{AccountStore, MediaRecord, StoredMessageRow};
use crate::types::OneBotSender;

pub struct EventConverter {
    store: Arc<AccountStore>,
    self_sent_dedup: DashMap<String, Instant>,
}

impl EventConverter {
    pub fn new(store: Arc<AccountStore>) -> Self {
        Self {
            store,
            self_sent_dedup: DashMap::new(),
        }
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
        let msg_id = if is_group {
            group_message_id(session_id, seq)
        } else {
            private_message_id(session_id, seq)
        };

        let dedup_key = format!("{is_group}:{session_id}:{seq}:{msg_id}");
        self.self_sent_dedup.insert(dedup_key, Instant::now());

        let segments = elements_to_segments(elements, |orig_seq| {
            self.store
                .find_message_by_seq(is_group, session_id, orig_seq)
                .ok()
                .flatten()
                .map(|m| m.message_id)
        });
        let raw_message = segments_to_cq_string(&segments);

        let sender = OneBotSender {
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
                "sender": sender,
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
                "sender": sender,
            })
        };

        let _ = self.store.save_message(&StoredMessageRow {
            message_id: msg_id,
            is_group,
            session_id,
            sequence: seq,
            client_sequence: client_seq,
            random,
            timestamp,
            sender_uin: self_id,
            sender_uid: String::new(),
            sender,
            elements: elements.to_vec(),
            event_json: event_json.clone(),
        });

        (msg_id, event_json)
    }

    pub fn convert_bot_event(
        &self,
        bot: &BotContext,
        self_id: i64,
        ev: &BotEvent,
    ) -> Option<Value> {
        self.prune_dedup();
        match ev {
            BotEvent::Message(inc) => self.convert_incoming_message(bot, self_id, inc),
            BotEvent::GroupRecall {
                group_id,
                author_uin,
                operator_uin,
                sequence,
                time,
                ..
            } => {
                let message_id = self
                    .store
                    .find_message_by_seq(true, *group_id, *sequence)
                    .ok()
                    .flatten()
                    .map(|m| m.message_id)
                    .unwrap_or_else(|| group_message_id(*group_id, *sequence));
                Some(json!({
                    "time": time,
                    "self_id": self_id,
                    "post_type": "notice",
                    "notice_type": "group_recall",
                    "group_id": group_id,
                    "user_id": author_uin,
                    "operator_id": operator_uin,
                    "message_id": message_id,
                }))
            }
            BotEvent::FriendRecall {
                peer_uin,
                sequence,
                time,
                ..
            } => {
                let message_id = self
                    .store
                    .find_message_by_seq(false, *peer_uin, *sequence)
                    .ok()
                    .flatten()
                    .map(|m| m.message_id)
                    .unwrap_or_else(|| private_message_id(*peer_uin, *sequence));
                Some(json!({
                    "time": time,
                    "self_id": self_id,
                    "post_type": "notice",
                    "notice_type": "friend_recall",
                    "user_id": peer_uin,
                    "message_id": message_id,
                }))
            }
            BotEvent::GroupMemberIncrease {
                group_id,
                member_uin,
                operator_uin,
                is_invite,
                time,
                ..
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "notice",
                "notice_type": "group_increase",
                "sub_type": if *is_invite { "invite" } else { "approve" },
                "group_id": group_id,
                "operator_id": operator_uin,
                "user_id": member_uin,
            })),
            BotEvent::GroupMemberDecrease {
                group_id,
                member_uin,
                operator_uin,
                sub_type,
                time,
                ..
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "notice",
                "notice_type": "group_decrease",
                "sub_type": sub_type,
                "group_id": group_id,
                "operator_id": operator_uin,
                "user_id": member_uin,
            })),
            BotEvent::GroupAdminChange {
                group_id,
                admin_uin,
                is_promote,
                time,
                ..
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "notice",
                "notice_type": "group_admin",
                "sub_type": if *is_promote { "set" } else { "unset" },
                "group_id": group_id,
                "user_id": admin_uin,
            })),
            BotEvent::GroupReaction {
                group_id,
                operator_uin,
                sequence,
                code,
                count,
                is_add,
                time,
                ..
            } => {
                let _ = self.store.update_reaction(
                    *group_id,
                    *sequence,
                    code,
                    *operator_uin,
                    *is_add,
                    *time,
                );
                let message_id = self
                    .store
                    .find_message_by_seq(true, *group_id, *sequence)
                    .ok()
                    .flatten()
                    .map(|m| m.message_id)
                    .unwrap_or_else(|| group_message_id(*group_id, *sequence));
                Some(json!({
                    "time": time,
                    "self_id": self_id,
                    "post_type": "notice",
                    "notice_type": "group_msg_emoji_like",
                    "sub_type": if *is_add { "add" } else { "remove" },
                    "group_id": group_id,
                    "user_id": operator_uin,
                    "message_id": message_id,
                    "likes": [{ "emoji_id": code, "count": count }],
                }))
            }
            BotEvent::Poke {
                group_id,
                sender_uin,
                target_uin,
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
                    "user_id": sender_uin,
                    "sender_id": sender_uin,
                    "target_id": target_uin,
                    "action": action,
                    "suffix": suffix,
                });
                if let Some(gid) = group_id {
                    obj["group_id"] = json!(gid);
                }
                Some(obj)
            }
            BotEvent::GroupUpload {
                group_id,
                user_id,
                file_id,
                file_name,
                file_size,
                bus_id,
                time,
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "notice",
                "notice_type": "group_upload",
                "group_id": group_id,
                "user_id": user_id,
                "file": {
                    "id": file_id,
                    "name": file_name,
                    "size": file_size,
                    "busid": bus_id,
                }
            })),
            BotEvent::FriendRequest {
                user_id,
                comment,
                flag,
                time,
                ..
            } => Some(json!({
                "time": time,
                "self_id": self_id,
                "post_type": "request",
                "request_type": "friend",
                "user_id": user_id,
                "comment": comment,
                "flag": flag,
            })),
            BotEvent::GroupRequest {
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
            BotEvent::Offline { uin, reason } => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64;
                Some(json!({
                    "time": now,
                    "self_id": uin,
                    "post_type": "notice",
                    "notice_type": "bot_offline",
                    "user_id": uin,
                    "tag": "offline",
                    "message": reason,
                }))
            }
            _ => None,
        }
    }

    fn convert_incoming_message(
        &self,
        bot: &BotContext,
        self_id: i64,
        inc: &IncomingMessage,
    ) -> Option<Value> {
        let is_self = inc.sender_uin == self_id;
        let session_id = if inc.is_group {
            inc.group_id.unwrap_or(0)
        } else if is_self {
            inc.target_uin
        } else {
            inc.sender_uin
        };

        let seq = if inc.sequence != 0 {
            inc.sequence
        } else {
            inc.client_sequence
        };
        let msg_id = if inc.is_group {
            group_message_id(session_id, seq)
        } else {
            private_message_id(session_id, seq)
        };

        let dedup_key = format!("{}:{session_id}:{seq}:{msg_id}", inc.is_group);
        if is_self && self.self_sent_dedup.contains_key(&dedup_key) {
            return None;
        }

        // Persist media index entries
        for el in &inc.elements {
            match el {
                MessageElement::Image {
                    file,
                    url,
                    file_uuid,
                    md5,
                    ..
                } => {
                    let pk = if !md5.is_empty() {
                        md5.clone()
                    } else {
                        file.clone()
                    };
                    let rec = MediaRecord {
                        media_type: "image".to_string(),
                        primary_key: pk.clone(),
                        file_name: file.clone(),
                        file_size: 0,
                        file_uuid: file_uuid.clone(),
                        md5: md5.clone(),
                        url: url.clone(),
                        local_path: String::new(),
                    };
                    let _ = self.store.upsert_media(
                        &rec,
                        &[pk, file.clone(), file_uuid.clone()],
                        inc.time,
                    );
                }
                MessageElement::Record {
                    file,
                    url,
                    file_uuid,
                    md5,
                } => {
                    let pk = if !md5.is_empty() {
                        md5.clone()
                    } else {
                        file.clone()
                    };
                    let rec = MediaRecord {
                        media_type: "record".to_string(),
                        primary_key: pk.clone(),
                        file_name: file.clone(),
                        file_size: 0,
                        file_uuid: file_uuid.clone(),
                        md5: md5.clone(),
                        url: url.clone(),
                        local_path: String::new(),
                    };
                    let _ = self.store.upsert_media(
                        &rec,
                        &[pk, file.clone(), file_uuid.clone()],
                        inc.time,
                    );
                }
                _ => {}
            }
        }

        let segments = elements_to_segments(&inc.elements, |orig_seq| {
            self.store
                .find_message_by_seq(inc.is_group, session_id, orig_seq)
                .ok()
                .flatten()
                .map(|m| m.message_id)
        });
        let raw_message = segments_to_cq_string(&segments);

        let role = if let Some(gid) = inc.group_id {
            bot.group_members
                .get(&(gid, inc.sender_uin))
                .map(|m| m.role.as_str().to_string())
                .or_else(|| Some("member".to_string()))
        } else {
            None
        };

        let sender = OneBotSender {
            user_id: inc.sender_uin,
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
            role,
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
                "user_id": inc.sender_uin,
                "anonymous": null,
                "message": segments,
                "raw_message": raw_message,
                "font": 0,
                "sender": sender,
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
                "user_id": inc.sender_uin,
                "target_id": inc.target_uin,
                "message": segments,
                "raw_message": raw_message,
                "font": 0,
                "sender": sender,
            })
        };

        let _ = self.store.save_message(&StoredMessageRow {
            message_id: msg_id,
            is_group: inc.is_group,
            session_id,
            sequence: seq,
            client_sequence: inc.client_sequence,
            random: inc.random,
            timestamp: inc.time,
            sender_uin: inc.sender_uin,
            sender_uid: inc.sender_uid.clone(),
            sender,
            elements: inc.elements.clone(),
            event_json: event_json.clone(),
        });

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
