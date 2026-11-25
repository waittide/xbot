use serde::{Deserialize, Serialize};

use crate::message::{IncomingMessage, MessageElement};
use crate::wtlogin::QrCodeState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupRole {
    Owner,
    Admin,
    Member,
}

impl GroupRole {
    pub fn from_permission(p: u32) -> Self {
        match p {
            1 => Self::Owner,
            2 => Self::Admin,
            _ => Self::Member,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendEntry {
    pub uin: i64,
    pub uid: String,
    pub nickname: String,
    pub remark: String,
    pub signature: String,
    pub qid: String,
    pub category_id: i32,
    pub sex: String,
    pub age: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupEntry {
    pub group_id: i64,
    pub group_name: String,
    pub group_remark: String,
    pub owner_uid: String,
    pub member_count: u32,
    pub max_member_count: u32,
    pub created_time: i64,
    pub description: String,
    pub announcement: String,
    pub all_shut_up: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupMemberEntry {
    pub group_id: i64,
    pub uin: i64,
    pub uid: String,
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
pub struct StrangerProfile {
    pub uin: i64,
    pub uid: String,
    pub nickname: String,
    pub remark: String,
    pub signature: String,
    pub qid: String,
    pub sex: String,
    pub age: i32,
    pub level: i32,
    pub reg_time: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupNotificationEntry {
    pub seq: u64,
    pub notif_type: u64,
    pub state: u64,
    pub group_id: i64,
    pub target_uid: String,
    pub target_uin: i64,
    pub inviter_uid: String,
    pub inviter_uin: i64,
    pub operator_uid: String,
    pub comment: String,
    pub flag: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForwardNode {
    pub sender_id: i64,
    pub sender_name: String,
    pub time: i64,
    pub elements: Vec<MessageElement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum BotEvent {
    QrCodeGenerated {
        qr_url: String,
        qr_svg: String,
    },
    QrCodeStateChanged {
        state: QrCodeState,
        uin: Option<i64>,
    },
    Online {
        uin: i64,
        nickname: String,
    },
    Offline {
        uin: i64,
        reason: String,
    },
    KeystoreUpdated,
    Message(IncomingMessage),
    GroupRecall {
        group_id: i64,
        author_uid: String,
        author_uin: i64,
        operator_uid: String,
        operator_uin: i64,
        sequence: u64,
        time: i64,
    },
    FriendRecall {
        peer_uid: String,
        peer_uin: i64,
        sequence: u64,
        time: i64,
    },
    GroupMemberIncrease {
        group_id: i64,
        member_uid: String,
        member_uin: i64,
        operator_uid: String,
        operator_uin: i64,
        is_invite: bool,
        time: i64,
    },
    GroupMemberDecrease {
        group_id: i64,
        member_uid: String,
        member_uin: i64,
        operator_uid: String,
        operator_uin: i64,
        sub_type: String,
        time: i64,
    },
    GroupAdminChange {
        group_id: i64,
        admin_uid: String,
        admin_uin: i64,
        is_promote: bool,
        time: i64,
    },
    GroupReaction {
        group_id: i64,
        operator_uid: String,
        operator_uin: i64,
        sequence: u64,
        code: String,
        count: u32,
        is_add: bool,
        time: i64,
    },
    Poke {
        group_id: Option<i64>,
        sender_uin: i64,
        target_uin: i64,
        action: String,
        suffix: String,
        time: i64,
    },
    GroupUpload {
        group_id: i64,
        user_id: i64,
        file_id: String,
        file_name: String,
        file_size: i64,
        bus_id: u32,
        time: i64,
    },
    FriendRequest {
        user_id: i64,
        source_uid: String,
        comment: String,
        flag: String,
        time: i64,
    },
    GroupRequest {
        group_id: i64,
        user_id: i64,
        target_uid: String,
        inviter_uid: Option<String>,
        sub_type: String,
        comment: String,
        seq: u64,
        flag: String,
        time: i64,
    },
}
