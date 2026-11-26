use serde::{Deserialize, Serialize};

use crate::value_objects::{GroupRole, MessageElement};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboundMessage {
    pub is_group: bool,
    pub group_id: Option<i64>,
    pub group_name: String,
    pub sender_id: i64,
    pub sender_name: String,
    pub sender_card: String,
    pub sender_level: u32,
    pub sender_role: GroupRole,
    pub target_id: i64,
    pub sequence: u64,
    pub client_sequence: u64,
    pub random: u32,
    pub time: i64,
    pub elements: Vec<MessageElement>,
}

/// Canonical protocol-agnostic Domain Events emitted by any Southbound `ProtocolSession`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DomainEvent {
    Online {
        bot_id: i64,
        nickname: String,
    },
    Offline {
        bot_id: i64,
        reason: String,
    },
    MessageReceived(InboundMessage),
    GroupMessageRecalled {
        group_id: i64,
        operator_id: i64,
        author_id: i64,
        sequence: u64,
        random: u32,
        time: i64,
    },
    PrivateMessageRecalled {
        user_id: i64,
        sequence: u64,
        random: u32,
        time: i64,
    },
    FriendRequest {
        user_id: i64,
        comment: String,
        flag: String,
        time: i64,
    },
    GroupRequest {
        group_id: i64,
        user_id: i64,
        inviter_id: Option<i64>,
        sub_type: String,
        comment: String,
        flag: String,
        time: i64,
    },
    GroupMemberIncrease {
        group_id: i64,
        user_id: i64,
        operator_id: i64,
        sub_type: String,
        time: i64,
    },
    GroupMemberDecrease {
        group_id: i64,
        user_id: i64,
        operator_id: i64,
        sub_type: String,
        time: i64,
    },
    GroupAdminChanged {
        group_id: i64,
        user_id: i64,
        is_admin: bool,
        time: i64,
    },
    GroupBanChanged {
        group_id: i64,
        operator_id: i64,
        user_id: i64,
        duration: u32,
        time: i64,
    },
    PokeNotice {
        group_id: Option<i64>,
        sender_id: i64,
        target_id: i64,
        action: String,
        suffix: String,
        time: i64,
    },
    GroupReactionUpdated {
        group_id: i64,
        operator_id: i64,
        sequence: u64,
        emoji_id: String,
        is_add: bool,
        time: i64,
    },
}
