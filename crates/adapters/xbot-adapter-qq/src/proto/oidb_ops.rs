use prost::Message;

#[derive(Clone, PartialEq, Message)]
pub struct KickMemberReq {
    #[prost(uint64, tag = "1")]
    pub group_uin: u64,
    #[prost(string, tag = "3")]
    pub target_uid: String,
    #[prost(bool, tag = "4")]
    pub reject_add_request: bool,
    #[prost(string, tag = "5")]
    pub reason: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct MuteMemberReq {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
    #[prost(uint32, tag = "2")]
    pub typ: u32,
    #[prost(message, optional, tag = "3")]
    pub body: Option<MuteMemberBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct MuteMemberBody {
    #[prost(string, tag = "1")]
    pub target_uid: String,
    #[prost(uint32, tag = "2")]
    pub duration: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupSettingReq {
    #[prost(int64, tag = "1")]
    pub group_code: i64,
    #[prost(message, optional, tag = "2")]
    pub body: Option<GroupSettingBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupSettingBody {
    #[prost(string, optional, tag = "3")]
    pub group_name: Option<String>,
    #[prost(uint32, optional, tag = "17")]
    pub shutup_time: Option<u32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct MemberAttrReq {
    #[prost(int64, tag = "1")]
    pub group_code: i64,
    #[prost(message, repeated, tag = "3")]
    pub infos: Vec<MemberAttrInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct MemberAttrInfo {
    #[prost(string, tag = "1")]
    pub target_uid: String,
    #[prost(bytes = "vec", optional, tag = "5")]
    pub special_title: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "8")]
    pub card_name: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SetGroupAdminReq {
    #[prost(uint64, tag = "1")]
    pub group_uin: u64,
    #[prost(string, tag = "2")]
    pub target_uid: String,
    #[prost(bool, tag = "3")]
    pub is_admin: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct LeaveGroupReq {
    #[prost(int64, tag = "1")]
    pub group_code: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupReactionReq {
    #[prost(int64, tag = "2")]
    pub group_uin: i64,
    #[prost(uint64, tag = "3")]
    pub msg_seq: u64,
    #[prost(string, tag = "4")]
    pub code: String,
    #[prost(uint64, tag = "5")]
    pub reaction_type: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct SendNudgeReq {
    #[prost(int64, tag = "1")]
    pub target_uin: i64,
    #[prost(int64, tag = "2")]
    pub group_code: i64,
    #[prost(int64, tag = "5")]
    pub aio_uin: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupNotifsReq {
    #[prost(uint64, tag = "1")]
    pub count: u64,
    #[prost(uint64, tag = "2")]
    pub start_seq: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupNotifsRsp {
    #[prost(message, repeated, tag = "1")]
    pub items: Vec<GroupNotifItem>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupNotifItem {
    #[prost(uint64, tag = "1")]
    pub seq: u64,
    #[prost(uint64, tag = "2")]
    pub notif_type: u64,
    #[prost(uint64, tag = "3")]
    pub state: u64,
    #[prost(message, optional, tag = "4")]
    pub group: Option<NotifGroupRef>,
    #[prost(message, optional, tag = "5")]
    pub target: Option<NotifUidRef>,
    #[prost(message, optional, tag = "6")]
    pub inviter: Option<NotifUidRef>,
    #[prost(message, optional, tag = "7")]
    pub operator: Option<NotifUidRef>,
    #[prost(string, tag = "10")]
    pub comment: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct NotifGroupRef {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct NotifUidRef {
    #[prost(string, tag = "1")]
    pub uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct HandleGroupNotifReq {
    #[prost(uint64, tag = "1")]
    pub operate: u64,
    #[prost(message, optional, tag = "2")]
    pub body: Option<HandleGroupNotifBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct HandleGroupNotifBody {
    #[prost(uint64, tag = "1")]
    pub seq: u64,
    #[prost(uint64, tag = "2")]
    pub notif_type: u64,
    #[prost(int64, tag = "3")]
    pub group_uin: i64,
    #[prost(string, tag = "4")]
    pub message: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct HandleFriendReq {
    #[prost(uint32, tag = "1")]
    pub accept: u32,
    #[prost(string, tag = "2")]
    pub target_uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct SendLikeReq {
    #[prost(string, tag = "11")]
    pub target_uid: String,
    #[prost(uint32, tag = "12")]
    pub source_id: u32,
    #[prost(uint32, tag = "13")]
    pub count: u32,
}
