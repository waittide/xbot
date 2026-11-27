use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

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

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "token",
        "secret",
        "password",
        "apikey",
        "api_key",
        "apihash",
        "api_hash",
        "aeskey",
        "aes_key",
        "privatekey",
        "private_key",
    ]
    .iter()
    .any(|pat| lower.contains(pat))
}

fn is_sign_token_key(key: &str) -> bool {
    matches!(
        key,
        "signServerToken" | "sign_server_token" | "signToken" | "sign_token"
    )
}

fn strip_redacted(settings: Value) -> Value {
    match settings {
        Value::Object(mut map) => {
            map.retain(|k, v| !(is_secret_key(k) && v.as_str() == Some("[REDACTED]")));
            Value::Object(map)
        }
        Value::Null => json!({}),
        other => other,
    }
}

fn trimmed_str<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str).map(str::trim)
}

fn is_blank_str(map: &Map<String, Value>, key: &str) -> bool {
    trimmed_str(map, key).is_none_or(str::is_empty)
}

impl PersistedAccount {
    /// Returns a copy of `settings` with secret credential values replaced by `"[REDACTED]"`.
    pub fn redact_settings(settings: &Value) -> Value {
        redact_value(settings)
    }

    /// Merges `incoming` account settings over `existing`, stripping `"[REDACTED]"` placeholders
    /// and preserving stored credentials when unchanged.
    pub fn merge_settings(existing: &Value, incoming: Value) -> Value {
        merge_values(existing, incoming)
    }
}

fn redact_value(settings: &Value) -> Value {
    match settings {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_secret_key(k) {
                    let masked = match v {
                        Value::String(s) if s.is_empty() => Value::String(String::new()),
                        Value::Null => Value::Null,
                        _ => Value::String("[REDACTED]".to_string()),
                    };
                    out.insert(k.clone(), masked);
                } else {
                    out.insert(k.clone(), redact_value(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        other => other.clone(),
    }
}

fn merge_values(existing: &Value, incoming: Value) -> Value {
    let clean = strip_redacted(incoming);
    let Some(old_map) = existing.as_object() else {
        return clean;
    };
    let Value::Object(mut new_map) = clean else {
        return clean;
    };

    let old_url = trimmed_str(old_map, "signServerUrl").unwrap_or("");
    let new_url = trimmed_str(&new_map, "signServerUrl");
    let same_sign_url = new_url.is_none() || new_url == Some(old_url);

    for (k, old_val) in old_map {
        if is_sign_token_key(k) {
            if same_sign_url && is_blank_str(&new_map, k) {
                new_map.insert(k.clone(), old_val.clone());
            }
        } else if is_secret_key(k) {
            if is_blank_str(&new_map, k) {
                new_map.insert(k.clone(), old_val.clone());
            }
        } else if !new_map.contains_key(k) || new_map.get(k).is_some_and(Value::is_null) {
            new_map.insert(k.clone(), old_val.clone());
        }
    }

    Value::Object(new_map)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendProfile {
    pub user_id: i64,
    pub nickname: String,
    #[serde(default)]
    pub remark: String,
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub qid: String,
    #[serde(default)]
    pub category_id: i32,
    #[serde(default)]
    pub sex: String,
    #[serde(default)]
    pub age: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrangerProfile {
    pub user_id: i64,
    #[serde(default)]
    pub uid: String,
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
    #[serde(default)]
    pub level: i32,
    #[serde(default)]
    pub reg_time: i64,
}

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
    #[serde(default)]
    pub all_shut_up: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupMemberProfile {
    pub group_id: i64,
    pub user_id: i64,
    pub nickname: String,
    #[serde(default)]
    pub card: String,
    #[serde(default)]
    pub special_title: String,
    #[serde(default)]
    pub level: u32,
    #[serde(default)]
    pub join_time: i64,
    #[serde(default)]
    pub last_sent_time: i64,
    #[serde(default)]
    pub shut_up_timestamp: i64,
    #[serde(default)]
    pub role: GroupRole,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupNotice {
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

    use super::{
        FriendProfile, GroupMemberProfile, GroupProfile, PersistedAccount, StrangerProfile,
    };
    use crate::value_objects::GroupRole;

    #[test]
    fn test_profile_entities_default_optional_platform_fields() {
        let friend: FriendProfile = serde_json::from_value(json!({
            "user_id": 1001,
            "nickname": "Alice"
        }))
        .unwrap();
        assert_eq!(friend.qid, "");
        assert_eq!(friend.category_id, 0);

        let stranger: StrangerProfile = serde_json::from_value(json!({
            "user_id": 1002,
            "nickname": "Bob"
        }))
        .unwrap();
        assert_eq!(stranger.uid, "");
        assert_eq!(stranger.level, 0);

        let group: GroupProfile = serde_json::from_value(json!({
            "group_id": 888_001,
            "group_name": "Dev"
        }))
        .unwrap();
        assert!(!group.all_shut_up);

        let member: GroupMemberProfile = serde_json::from_value(json!({
            "group_id": 888_001,
            "user_id": 1001,
            "nickname": "Alice"
        }))
        .unwrap();
        assert_eq!(member.role, GroupRole::Member);
    }

    #[test]
    fn test_settings_redaction_and_merge_invariants() {
        let orig = json!({
            "subProtocol": "Linux",
            "signServerUrl": "https://sign.internal/sec-sign",
            "signServerToken": "real_token",
            "deviceName": "XBot-Custom"
        });
        let redacted = PersistedAccount::redact_settings(&orig);
        assert_eq!(redacted["signServerToken"], "[REDACTED]");

        let merged_same = PersistedAccount::merge_settings(&orig, redacted);
        assert_eq!(merged_same["signServerToken"], "real_token");

        let merged_changed_url = PersistedAccount::merge_settings(
            &orig,
            json!({
                "signServerUrl": "https://other.internal/sign",
                "signServerToken": "[REDACTED]"
            }),
        );
        assert!(merged_changed_url.get("signServerToken").is_none());
        assert_eq!(merged_changed_url["deviceName"], "XBot-Custom");

        let multi_proto = json!({
            "botToken": "discord_tok",
            "appSecret": "wechat_sec",
            "encodingAesKey": "wechat_aes",
            "apiKey": "tg_key",
            "publicKey": "ed25519_pub"
        });
        let redacted_mp = PersistedAccount::redact_settings(&multi_proto);
        assert_eq!(redacted_mp["botToken"], "[REDACTED]");
        assert_eq!(redacted_mp["appSecret"], "[REDACTED]");
        assert_eq!(redacted_mp["encodingAesKey"], "[REDACTED]");
        assert_eq!(redacted_mp["apiKey"], "[REDACTED]");
        assert_eq!(redacted_mp["publicKey"], "ed25519_pub");
        let merged_mp = PersistedAccount::merge_settings(&multi_proto, redacted_mp);
        assert_eq!(merged_mp["botToken"], "discord_tok");
        assert_eq!(merged_mp["encodingAesKey"], "wechat_aes");
    }
}
