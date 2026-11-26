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

/// Canonical contact / friend profile projected by a Southbound `ProtocolSession`.
///
/// Platform-specific attributes (such as `qid` or `category_id`) default to empty/`0` values
/// when a southbound IM protocol does not have an equivalent concept.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendProfile {
    pub user_id: i64,
    pub nickname: String,
    #[serde(default)]
    pub remark: String,
    #[serde(default)]
    pub signature: String,
    /// Optional user-facing handle / external account identifier (e.g. QID or username).
    /// Defaults to `""` on platforms without string handles.
    #[serde(default)]
    pub qid: String,
    /// Optional contact category / folder ID. Defaults to `0` when unsupported.
    #[serde(default)]
    pub category_id: i32,
    #[serde(default)]
    pub sex: String,
    #[serde(default)]
    pub age: i32,
}

/// Canonical user / stranger profile projected by a Southbound `ProtocolSession`.
///
/// Optional platform-specific metadata (`uid`, `qid`, `level`, `reg_time`, etc.) falls back to
/// empty strings or `0` when unavailable on the underlying IM platform.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrangerProfile {
    pub user_id: i64,
    /// Optional platform-internal opaque string UID; defaults to `""` when not applicable.
    #[serde(default)]
    pub uid: String,
    /// Optional public handle / QID; defaults to `""` when unavailable.
    #[serde(default)]
    pub qid: String,
    pub nickname: String,
    #[serde(default)]
    pub remark: String,
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub sex: String,
    #[serde(default)]
    pub age: i32,
    /// Optional account level; defaults to `0` on platforms without level systems.
    #[serde(default)]
    pub level: i32,
    /// Optional registration Unix timestamp in seconds; defaults to `0` when unknown.
    #[serde(default)]
    pub reg_time: i64,
}

/// Canonical group / channel profile projected by a Southbound `ProtocolSession`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupProfile {
    pub group_id: i64,
    pub group_name: String,
    #[serde(default)]
    pub group_remark: String,
    #[serde(default)]
    pub member_count: u32,
    #[serde(default)]
    pub max_member_count: u32,
    #[serde(default)]
    pub created_time: i64,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub announcement: String,
    /// Whether whole-group mute is active; defaults to `false` when unsupported.
    #[serde(default)]
    pub all_shut_up: bool,
}

/// Canonical group member profile projected by a Southbound `ProtocolSession`.
///
/// Platform-specific moderation/badge fields (`special_title`, `shut_up_timestamp`, `level`)
/// fall back to empty strings or `0` on protocols without equivalent features.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupMemberProfile {
    pub group_id: i64,
    pub user_id: i64,
    pub nickname: String,
    #[serde(default)]
    pub card: String,
    /// Optional custom member badge / special title; defaults to `""` when unsupported.
    #[serde(default)]
    pub special_title: String,
    #[serde(default)]
    pub level: u32,
    #[serde(default)]
    pub join_time: i64,
    #[serde(default)]
    pub last_sent_time: i64,
    /// Mute expiration Unix timestamp in seconds; defaults to `0` when unmuted or unsupported.
    #[serde(default)]
    pub shut_up_timestamp: i64,
    #[serde(default)]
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{FriendProfile, GroupMemberProfile, GroupProfile, StrangerProfile};
    use crate::value_objects::GroupRole;

    #[test]
    fn test_profile_entities_default_optional_platform_fields() {
        let friend: FriendProfile = serde_json::from_value(json!({
            "user_id": 1001,
            "nickname": "MinimalFriend"
        }))
        .unwrap();
        assert_eq!(friend.qid, "");
        assert_eq!(friend.category_id, 0);
        assert_eq!(friend.remark, "");

        let stranger: StrangerProfile = serde_json::from_value(json!({
            "user_id": 1002,
            "nickname": "MinimalStranger"
        }))
        .unwrap();
        assert_eq!(stranger.uid, "");
        assert_eq!(stranger.qid, "");
        assert_eq!(stranger.level, 0);
        assert_eq!(stranger.reg_time, 0);

        let group: GroupProfile = serde_json::from_value(json!({
            "group_id": 888001,
            "group_name": "MinimalGroup"
        }))
        .unwrap();
        assert_eq!(group.member_count, 0);
        assert!(!group.all_shut_up);

        let member: GroupMemberProfile = serde_json::from_value(json!({
            "group_id": 888001,
            "user_id": 1001,
            "nickname": "MinimalMember"
        }))
        .unwrap();
        assert_eq!(member.special_title, "");
        assert_eq!(member.shut_up_timestamp, 0);
        assert_eq!(member.role, GroupRole::Member);
    }
}
