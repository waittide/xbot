use prost::Message;

#[derive(Clone, PartialEq, Message)]
pub struct MsgPush {
    #[prost(message, optional, tag = "1")]
    pub common_message: Option<CommonMessage>,
    #[prost(bool, tag = "5")]
    pub push_notify_flag: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct CommonMessage {
    #[prost(message, optional, tag = "1")]
    pub routing_head: Option<RoutingHead>,
    #[prost(message, optional, tag = "2")]
    pub content_head: Option<ContentHead>,
    #[prost(message, optional, tag = "3")]
    pub message_body: Option<MessageBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RoutingHead {
    #[prost(int64, tag = "1")]
    pub from_uin: i64,
    #[prost(string, tag = "2")]
    pub from_uid: String,
    #[prost(int32, tag = "3")]
    pub from_app_id: i32,
    #[prost(int32, tag = "4")]
    pub from_inst_id: i32,
    #[prost(int64, tag = "5")]
    pub to_uin: i64,
    #[prost(string, tag = "6")]
    pub to_uid: String,
    #[prost(message, optional, tag = "7")]
    pub common_c2c: Option<CommonC2c>,
    #[prost(message, optional, tag = "8")]
    pub group: Option<CommonGroup>,
}

#[derive(Clone, PartialEq, Message)]
pub struct CommonC2c {
    #[prost(uint32, tag = "1")]
    pub c2c_type: u32,
    #[prost(uint32, tag = "2")]
    pub service_type: u32,
    #[prost(bytes = "vec", tag = "3")]
    pub sig: Vec<u8>,
    #[prost(string, tag = "6")]
    pub name: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct CommonGroup {
    #[prost(int64, tag = "1")]
    pub group_code: i64,
    #[prost(uint32, tag = "2")]
    pub group_type: u32,
    #[prost(uint64, tag = "3")]
    pub group_info_seq: u64,
    #[prost(string, tag = "4")]
    pub group_card: String,
    #[prost(uint32, tag = "5")]
    pub card_type: u32,
    #[prost(uint32, tag = "6")]
    pub level: u32,
    #[prost(string, tag = "7")]
    pub group_name: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct ContentHead {
    #[prost(int32, tag = "1")]
    pub msg_type: i32,
    #[prost(int32, tag = "2")]
    pub sub_type: i32,
    #[prost(int32, tag = "3")]
    pub c2c_command: i32,
    #[prost(uint32, tag = "4")]
    pub random: u32,
    #[prost(uint64, tag = "5")]
    pub sequence: u64,
    #[prost(int64, tag = "6")]
    pub time: i64,
    #[prost(int32, tag = "7")]
    pub pkg_num: i32,
    #[prost(int32, tag = "8")]
    pub pkg_index: i32,
    #[prost(int32, tag = "9")]
    pub div_seq: i32,
    #[prost(int32, tag = "10")]
    pub auto_reply: i32,
    #[prost(uint64, tag = "11")]
    pub client_sequence: u64,
    #[prost(uint64, tag = "12")]
    pub msg_uid: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct MessageBody {
    #[prost(message, optional, tag = "1")]
    pub rich_text: Option<RichText>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub msg_content: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "3")]
    pub msg_encrypt_content: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RichText {
    #[prost(message, repeated, tag = "2")]
    pub elems: Vec<Elem>,
    #[prost(message, optional, tag = "3")]
    pub not_online_file: Option<NotOnlineFile>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NotOnlineFile {
    #[prost(uint32, tag = "1")]
    pub file_type: u32,
    #[prost(string, tag = "3")]
    pub file_uuid: String,
    #[prost(bytes = "vec", tag = "4")]
    pub file_md5: Vec<u8>,
    #[prost(string, tag = "5")]
    pub file_name: String,
    #[prost(uint64, tag = "6")]
    pub file_size: u64,
    #[prost(uint32, tag = "9")]
    pub sub_cmd: u32,
    #[prost(uint32, tag = "50")]
    pub danger_level: u32,
    #[prost(uint32, tag = "55")]
    pub expire_time: u32,
    #[prost(string, tag = "57")]
    pub file_id_crc_media: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct FileExtra {
    #[prost(message, optional, tag = "1")]
    pub file: Option<NotOnlineFile>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Elem {
    #[prost(message, optional, tag = "1")]
    pub text: Option<Text>,
    #[prost(message, optional, tag = "2")]
    pub face: Option<Face>,
    #[prost(message, optional, tag = "5")]
    pub trans_elem_info: Option<TransElem>,
    #[prost(message, optional, tag = "6")]
    pub market_face: Option<MarketFace>,
    #[prost(message, optional, tag = "12")]
    pub rich_msg: Option<RichMsg>,
    #[prost(message, optional, tag = "45")]
    pub src_msg: Option<SourceMsg>,
    #[prost(message, optional, tag = "51")]
    pub light_app_elem: Option<LightAppElem>,
    #[prost(message, optional, tag = "53")]
    pub common_elem: Option<CommonElem>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Text {
    #[prost(string, tag = "1")]
    pub text_msg: String,
    #[prost(string, tag = "2")]
    pub link: String,
    #[prost(bytes = "vec", tag = "3")]
    pub attr6_buf: Vec<u8>,
    #[prost(bytes = "vec", tag = "4")]
    pub attr7_buf: Vec<u8>,
    #[prost(bytes = "vec", tag = "11")]
    pub buf: Vec<u8>,
    #[prost(bytes = "vec", tag = "12")]
    pub pb_reserve: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct TextResvAttr {
    #[prost(bytes = "vec", tag = "1")]
    pub wording: Vec<u8>,
    #[prost(uint32, tag = "3")]
    pub at_type: u32,
    #[prost(uint64, tag = "4")]
    pub at_member_uin: u64,
    #[prost(string, tag = "9")]
    pub at_member_uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct Face {
    #[prost(uint32, tag = "1")]
    pub index: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct QSmallFaceExtra {
    #[prost(uint32, tag = "1")]
    pub face_id: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct QBigFaceExtra {
    #[prost(string, tag = "1")]
    pub pack_id: String,
    #[prost(string, tag = "2")]
    pub sticker_id: String,
    #[prost(uint32, tag = "3")]
    pub face_id: u32,
    #[prost(uint32, tag = "4")]
    pub field4: u32,
    #[prost(uint32, tag = "5")]
    pub ani_sticker_type: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct MarketFace {
    #[prost(string, tag = "1")]
    pub summary: String,
    #[prost(uint32, tag = "2")]
    pub item_type: u32,
    #[prost(uint32, tag = "3")]
    pub info: u32,
    #[prost(bytes = "vec", tag = "4")]
    pub face_id: Vec<u8>,
    #[prost(uint32, tag = "5")]
    pub tab_id: u32,
    #[prost(uint32, tag = "6")]
    pub sub_type: u32,
    #[prost(string, tag = "7")]
    pub key: String,
    #[prost(uint32, tag = "10")]
    pub width: u32,
    #[prost(uint32, tag = "11")]
    pub height: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct TransElem {
    #[prost(uint32, tag = "1")]
    pub elem_type: u32,
    #[prost(bytes = "vec", tag = "2")]
    pub elem_value: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupFileExtra {
    #[prost(message, optional, tag = "7")]
    pub inner: Option<GroupFileExtraInner>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupFileExtraInner {
    #[prost(message, optional, tag = "2")]
    pub info: Option<GroupFileExtraInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupFileExtraInfo {
    #[prost(uint32, tag = "1")]
    pub bus_id: u32,
    #[prost(string, tag = "2")]
    pub file_id: String,
    #[prost(int64, tag = "3")]
    pub file_size: i64,
    #[prost(string, tag = "4")]
    pub file_name: String,
    #[prost(string, tag = "8")]
    pub file_md5: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct RichMsg {
    #[prost(bytes = "vec", tag = "1")]
    pub template1: Vec<u8>,
    #[prost(uint32, tag = "2")]
    pub service_id: u32,
    #[prost(bytes = "vec", tag = "3")]
    pub msg_resid: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SourceMsg {
    #[prost(uint64, repeated, tag = "1")]
    pub orig_seqs: Vec<u64>,
    #[prost(uint64, tag = "2")]
    pub sender_uin: u64,
    #[prost(uint32, tag = "3")]
    pub time: u32,
    #[prost(uint32, tag = "4")]
    pub flag: u32,
    #[prost(bytes = "vec", repeated, tag = "5")]
    pub elems: Vec<Vec<u8>>,
    #[prost(uint32, tag = "6")]
    pub typ: u32,
    #[prost(bytes = "vec", tag = "8")]
    pub pb_reserve: Vec<u8>,
    #[prost(uint64, tag = "10")]
    pub to_uin: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct SourceMsgResvAttr {
    #[prost(uint32, tag = "2")]
    pub ori_msg_type: u32,
    #[prost(uint64, tag = "3")]
    pub source_msg_id: u64,
    #[prost(string, tag = "6")]
    pub sender_uid: String,
    #[prost(string, tag = "7")]
    pub receiver_uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct LightAppElem {
    #[prost(bytes = "vec", tag = "1")]
    pub data: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub msg_resid: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct CommonElem {
    #[prost(uint32, tag = "1")]
    pub service_type: u32,
    #[prost(bytes = "vec", tag = "2")]
    pub pb_elem: Vec<u8>,
    #[prost(uint32, tag = "3")]
    pub business_type: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct PbSendMsgReq {
    #[prost(message, optional, tag = "1")]
    pub routing_head: Option<SendRoutingHead>,
    #[prost(message, optional, tag = "2")]
    pub content_head: Option<SendContentHead>,
    #[prost(message, optional, tag = "3")]
    pub message_body: Option<MessageBody>,
    #[prost(uint64, tag = "4")]
    pub client_sequence: u64,
    #[prost(uint32, tag = "5")]
    pub random: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct SendRoutingHead {
    #[prost(message, optional, tag = "1")]
    pub c2c: Option<SendC2c>,
    #[prost(message, optional, tag = "2")]
    pub grp: Option<SendGrp>,
    #[prost(message, optional, tag = "15")]
    pub trans_0x211: Option<SendTrans0x211>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SendC2c {
    #[prost(int64, tag = "1")]
    pub peer_uin: i64,
    #[prost(string, tag = "2")]
    pub peer_uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct SendGrp {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct SendTrans0x211 {
    #[prost(int64, tag = "1")]
    pub to_uin: i64,
    #[prost(uint32, tag = "2")]
    pub cc_cmd: u32,
    #[prost(string, tag = "8")]
    pub uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct SendContentHead {
    #[prost(uint32, tag = "1")]
    pub pkg_num: u32,
    #[prost(uint32, tag = "2")]
    pub pkg_index: u32,
    #[prost(uint32, tag = "3")]
    pub div_seq: u32,
    #[prost(uint32, tag = "4")]
    pub auto_reply: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct PbSendMsgResp {
    #[prost(int32, tag = "1")]
    pub result: i32,
    #[prost(string, optional, tag = "2")]
    pub err_msg: Option<String>,
    #[prost(int64, tag = "3")]
    pub send_time: i64,
    #[prost(uint64, tag = "11")]
    pub sequence: u64,
    #[prost(uint64, tag = "14")]
    pub client_sequence: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoGroupRecallMsgReq {
    #[prost(uint32, tag = "1")]
    pub typ: u32,
    #[prost(int64, tag = "2")]
    pub group_uin: i64,
    #[prost(message, optional, tag = "3")]
    pub field3: Option<RecallField3>,
    #[prost(message, optional, tag = "4")]
    pub field4: Option<RecallField4>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RecallField3 {
    #[prost(uint64, tag = "1")]
    pub sequence: u64,
    #[prost(uint32, tag = "2")]
    pub random: u32,
    #[prost(uint32, tag = "3")]
    pub field3: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct RecallField4 {
    #[prost(uint32, tag = "1")]
    pub field1: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoC2cRecallMsgReq {
    #[prost(uint32, tag = "1")]
    pub typ: u32,
    #[prost(string, tag = "3")]
    pub target_uid: String,
    #[prost(message, optional, tag = "4")]
    pub info: Option<C2cRecallInfo>,
    #[prost(message, optional, tag = "5")]
    pub settings: Option<C2cRecallSettings>,
    #[prost(bool, tag = "6")]
    pub field6: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct C2cRecallInfo {
    #[prost(uint64, tag = "1")]
    pub sequence: u64,
    #[prost(uint32, tag = "2")]
    pub random: u32,
    #[prost(uint64, tag = "3")]
    pub message_id: u64,
    #[prost(uint32, tag = "4")]
    pub timestamp: u32,
    #[prost(uint32, tag = "5")]
    pub field5: u32,
    #[prost(uint64, tag = "6")]
    pub client_sequence: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct C2cRecallSettings {
    #[prost(bool, tag = "1")]
    pub field1: bool,
    #[prost(bool, tag = "2")]
    pub field2: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoGetGroupMsgReq {
    #[prost(message, optional, tag = "1")]
    pub inner: Option<SsoGetGroupMsgInner>,
    #[prost(uint32, tag = "2")]
    pub filter: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoGetGroupMsgInner {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
    #[prost(uint64, tag = "2")]
    pub start_seq: u64,
    #[prost(uint64, tag = "3")]
    pub end_seq: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoGetGroupMsgRsp {
    #[prost(int32, tag = "1")]
    pub ret_code: i32,
    #[prost(string, tag = "2")]
    pub err_msg: String,
    #[prost(message, optional, tag = "3")]
    pub body: Option<SsoGetGroupMsgBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoGetGroupMsgBody {
    #[prost(uint32, tag = "1")]
    pub retcode: u32,
    #[prost(int64, tag = "3")]
    pub group_uin: i64,
    #[prost(uint64, tag = "4")]
    pub start_seq: u64,
    #[prost(uint64, tag = "5")]
    pub end_seq: u64,
    #[prost(message, repeated, tag = "6")]
    pub messages: Vec<CommonMessage>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoGetC2cMsgReq {
    #[prost(int64, optional, tag = "1")]
    pub peer_uin: Option<i64>,
    #[prost(string, tag = "2")]
    pub peer_uid: String,
    #[prost(uint64, tag = "3")]
    pub start_seq: u64,
    #[prost(uint64, tag = "4")]
    pub end_seq: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoGetC2cMsgRsp {
    #[prost(uint32, tag = "1")]
    pub retcode: u32,
    #[prost(string, tag = "2")]
    pub msg: String,
    #[prost(message, repeated, tag = "7")]
    pub messages: Vec<CommonMessage>,
}

#[derive(Clone, PartialEq, Message)]
pub struct LongMsgInterfaceReq {
    #[prost(message, optional, tag = "1")]
    pub recv_req: Option<LongMsgRecvReq>,
    #[prost(message, optional, tag = "2")]
    pub send_req: Option<LongMsgSendReq>,
    #[prost(message, optional, tag = "15")]
    pub attr: Option<LongMsgAttr>,
}

#[derive(Clone, PartialEq, Message)]
pub struct LongMsgRecvReq {
    #[prost(message, optional, tag = "1")]
    pub peer_info: Option<LongMsgPeerInfo>,
    #[prost(string, tag = "2")]
    pub res_id: String,
    #[prost(uint32, tag = "3")]
    pub msg_type: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct LongMsgSendReq {
    #[prost(uint32, tag = "1")]
    pub msg_type: u32,
    #[prost(message, optional, tag = "2")]
    pub peer_info: Option<LongMsgPeerInfo>,
    #[prost(int64, tag = "3")]
    pub group_uin: i64,
    #[prost(bytes = "vec", tag = "4")]
    pub payload: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct LongMsgPeerInfo {
    #[prost(string, tag = "2")]
    pub peer_uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct LongMsgAttr {
    #[prost(uint32, tag = "1")]
    pub sub_cmd: u32,
    #[prost(uint32, tag = "2")]
    pub client_type: u32,
    #[prost(uint32, tag = "3")]
    pub platform: u32,
    #[prost(uint32, tag = "4")]
    pub proxy_type: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct LongMsgInterfaceRsp {
    #[prost(message, optional, tag = "1")]
    pub recv_rsp: Option<LongMsgRecvRsp>,
    #[prost(message, optional, tag = "2")]
    pub send_rsp: Option<LongMsgSendRsp>,
}

#[derive(Clone, PartialEq, Message)]
pub struct LongMsgRecvRsp {
    #[prost(string, tag = "3")]
    pub res_id: String,
    #[prost(bytes = "vec", tag = "4")]
    pub payload: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct LongMsgSendRsp {
    #[prost(string, tag = "3")]
    pub res_id: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct PbMultiMsgTransmit {
    #[prost(message, repeated, tag = "2")]
    pub items: Vec<PbMultiMsgItem>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PbMultiMsgItem {
    #[prost(string, tag = "1")]
    pub file_name: String,
    #[prost(message, optional, tag = "2")]
    pub buffer: Option<PbMultiMsgNew>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PbMultiMsgNew {
    #[prost(message, repeated, tag = "1")]
    pub msg: Vec<CommonMessage>,
}

// Push Notice & Request Payloads

#[derive(Clone, PartialEq, Message)]
pub struct GroupChange {
    #[prost(uint32, tag = "1")]
    pub group_uin: u32,
    #[prost(uint32, tag = "2")]
    pub flag: u32,
    #[prost(string, tag = "3")]
    pub member_uid: String,
    #[prost(uint32, tag = "4")]
    pub change_type: u32,
    #[prost(bytes = "vec", tag = "5")]
    pub operator_bytes: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct OperatorInfo {
    #[prost(message, optional, tag = "1")]
    pub inner: Option<OperatorInner>,
}

#[derive(Clone, PartialEq, Message)]
pub struct OperatorInner {
    #[prost(string, tag = "1")]
    pub uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupAdmin {
    #[prost(uint32, tag = "1")]
    pub group_uin: u32,
    #[prost(uint32, tag = "2")]
    pub flag: u32,
    #[prost(bool, tag = "3")]
    pub is_promote: bool,
    #[prost(message, optional, tag = "4")]
    pub body: Option<GroupAdminBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupAdminBody {
    #[prost(message, optional, tag = "1")]
    pub extra_disable: Option<AdminTarget>,
    #[prost(message, optional, tag = "2")]
    pub extra_enable: Option<AdminTarget>,
}

#[derive(Clone, PartialEq, Message)]
pub struct AdminTarget {
    #[prost(string, tag = "1")]
    pub admin_uid: String,
    #[prost(bool, tag = "2")]
    pub flag: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupMutePush {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
    #[prost(uint32, tag = "2")]
    pub sub_type: u32,
    #[prost(uint32, tag = "3")]
    pub field3: u32,
    #[prost(string, tag = "4")]
    pub operator_uid: String,
    #[prost(message, optional, tag = "5")]
    pub info: Option<GroupMutePushInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupMutePushInfo {
    #[prost(uint32, tag = "1")]
    pub timestamp: u32,
    #[prost(message, repeated, tag = "3")]
    pub states: Vec<GroupMutePushState>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupMutePushState {
    #[prost(string, tag = "1")]
    pub target_uid: String,
    #[prost(uint32, tag = "2")]
    pub duration: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupJoin {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
    #[prost(uint64, tag = "2")]
    pub req_type: u64,
    #[prost(string, tag = "3")]
    pub target_uid: String,
    #[prost(string, tag = "5")]
    pub comment: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct Event0x20D {
    #[prost(uint64, tag = "1")]
    pub sub_type: u64,
    #[prost(bytes = "vec", tag = "2")]
    pub body: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupInvite {
    #[prost(message, optional, tag = "1")]
    pub inner: Option<GroupInviteInner>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupInviteInner {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
    #[prost(string, tag = "5")]
    pub target_uid: String,
    #[prost(string, tag = "6")]
    pub inviter_uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct FriendRequest {
    #[prost(message, optional, tag = "1")]
    pub info: Option<FriendRequestInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FriendRequestInfo {
    #[prost(string, tag = "1")]
    pub target_uid: String,
    #[prost(string, tag = "2")]
    pub source_uid: String,
    #[prost(string, tag = "10")]
    pub message: String,
    #[prost(string, tag = "11")]
    pub source: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct FriendRecall {
    #[prost(message, optional, tag = "1")]
    pub info: Option<FriendRecallInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FriendRecallInfo {
    #[prost(string, tag = "1")]
    pub from_uid: String,
    #[prost(string, tag = "2")]
    pub to_uid: String,
    #[prost(int64, tag = "20")]
    pub sequence: i64,
    #[prost(uint32, tag = "22")]
    pub random: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct NotifyMessageBody {
    #[prost(uint32, tag = "1")]
    pub notify_type: u32,
    #[prost(int64, tag = "4")]
    pub group_uin: i64,
    #[prost(message, optional, tag = "11")]
    pub recall: Option<GroupRecallNotify>,
    #[prost(uint32, tag = "13")]
    pub sub_type: u32,
    #[prost(string, tag = "21")]
    pub operator_uid: String,
    #[prost(message, optional, tag = "26")]
    pub general_gray_tip: Option<GeneralGrayTipInfo>,
    #[prost(message, optional, tag = "44")]
    pub reaction: Option<GroupReactionData0>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupRecallNotify {
    #[prost(string, tag = "1")]
    pub operator_uid: String,
    #[prost(message, repeated, tag = "3")]
    pub recall_messages: Vec<RecallMessageMeta>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RecallMessageMeta {
    #[prost(uint64, tag = "1")]
    pub sequence: u64,
    #[prost(uint32, tag = "2")]
    pub time: u32,
    #[prost(uint32, tag = "3")]
    pub random: u32,
    #[prost(string, tag = "6")]
    pub author_uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct GeneralGrayTipInfo {
    #[prost(uint64, tag = "1")]
    pub busi_type: u64,
    #[prost(message, repeated, tag = "7")]
    pub msg_templ_param: Vec<TemplParam>,
}

#[derive(Clone, PartialEq, Message)]
pub struct TemplParam {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(string, tag = "2")]
    pub value: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupReactionData0 {
    #[prost(message, optional, tag = "1")]
    pub data: Option<GroupReactionData1>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupReactionData1 {
    #[prost(message, optional, tag = "1")]
    pub data: Option<GroupReactionData2>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupReactionData2 {
    #[prost(message, optional, tag = "2")]
    pub target: Option<GroupReactionTarget>,
    #[prost(message, optional, tag = "3")]
    pub info: Option<GroupReactionInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupReactionTarget {
    #[prost(uint64, tag = "1")]
    pub sequence: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupReactionInfo {
    #[prost(string, tag = "1")]
    pub code: String,
    #[prost(uint32, tag = "3")]
    pub count: u32,
    #[prost(string, tag = "4")]
    pub operator_uid: String,
    #[prost(uint32, tag = "5")]
    pub action_type: u32,
}
