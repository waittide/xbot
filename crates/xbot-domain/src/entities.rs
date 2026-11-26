use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::value_objects::{GroupRole, MessageElement};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedAccount {
    pub bot_id: i64,
    pub nickname: String,
    pub protocol: String,
    pub auto_connect: bool,
    #[serde(default)]
    pub settings: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendProfile {
    pub user_id: i64,
    pub nickname: String,
    pub remark: String,
    pub signature: String,
    pub qid: String,
    pub category_id: i32,
    pub sex: String,
    pub age: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrangerProfile {
    pub user_id: i64,
    pub uid: String,
    pub qid: String,
    pub nickname: String,
    pub remark: String,
    pub signature: String,
    pub sex: String,
    pub age: i32,
    pub level: i32,
    pub reg_time: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupProfile {
    pub group_id: i64,
    pub group_name: String,
    pub group_remark: String,
    pub member_count: u32,
    pub max_member_count: u32,
    pub created_time: i64,
    pub description: String,
    pub announcement: String,
    pub all_shut_up: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupMemberProfile {
    pub group_id: i64,
    pub user_id: i64,
    pub nickname: String,
    pub card: String,
    pub special_title: String,
    pub level: u32,
    pub join_time: i64,
    pub last_sent_time: i64,
    pub shut_up_timestamp: i64,
    pub role: GroupRole,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupSystemNotification {
    pub seq: u64,
    pub notif_type: u32,
    pub group_id: i64,
    pub target_id: i64,
    pub inviter_id: Option<i64>,
    pub comment: String,
    pub state: u32,
    pub flag: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SenderSnapshot {
    pub user_id: i64,
    pub nickname: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMessage {
    pub message_id: i32,
    pub is_group: bool,
    pub session_id: i64,
    pub sender_id: i64,
    pub sender: SenderSnapshot,
    pub sequence: u64,
    pub client_sequence: u64,
    pub random: u32,
    pub timestamp: i64,
    pub elements: Vec<MessageElement>,
    pub event_json: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaIndexEntry {
    pub media_type: String,
    pub file_key: String,
    pub file_uuid: String,
    pub file_name: String,
    pub file_size: u64,
    pub url: String,
    pub local_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReactionSummary {
    pub emoji_id: String,
    pub emoji_type: u32,
    pub count: usize,
    pub users: Vec<i64>,
    pub last_reaction_time: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountStorageStats {
    pub total_bytes: u64,
    pub messages_bytes: u64,
    pub media_bytes: u64,
    pub reactions_bytes: u64,
    pub message_count: u64,
}
