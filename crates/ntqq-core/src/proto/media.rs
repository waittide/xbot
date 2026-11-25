use prost::Message;

#[derive(Clone, PartialEq, Message)]
pub struct Ntv2RichMediaReq {
    #[prost(message, optional, tag = "1")]
    pub req_head: Option<MultiMediaReqHead>,
    #[prost(message, optional, tag = "2")]
    pub upload: Option<UploadReq>,
    #[prost(message, optional, tag = "3")]
    pub download: Option<DownloadReq>,
}

#[derive(Clone, PartialEq, Message)]
pub struct MultiMediaReqHead {
    #[prost(message, optional, tag = "1")]
    pub common: Option<CommonHead>,
    #[prost(message, optional, tag = "2")]
    pub scene: Option<SceneInfo>,
    #[prost(message, optional, tag = "3")]
    pub client: Option<ClientMeta>,
}

#[derive(Clone, PartialEq, Message)]
pub struct CommonHead {
    #[prost(uint32, tag = "1")]
    pub request_id: u32,
    #[prost(uint32, tag = "2")]
    pub command: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct SceneInfo {
    #[prost(uint32, tag = "101")]
    pub request_type: u32,
    #[prost(uint32, tag = "102")]
    pub business_type: u32,
    #[prost(uint32, tag = "200")]
    pub scene_type: u32,
    #[prost(message, optional, tag = "201")]
    pub c2c: Option<C2cScene>,
    #[prost(message, optional, tag = "202")]
    pub group: Option<GroupScene>,
}

#[derive(Clone, PartialEq, Message)]
pub struct C2cScene {
    #[prost(uint32, tag = "1")]
    pub account_type: u32,
    #[prost(string, tag = "2")]
    pub target_uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupScene {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct ClientMeta {
    #[prost(uint32, tag = "1")]
    pub agent_type: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct UploadReq {
    #[prost(message, repeated, tag = "1")]
    pub upload_info: Vec<UploadInfo>,
    #[prost(bool, tag = "2")]
    pub try_fast_upload_completed: bool,
    #[prost(bool, tag = "3")]
    pub srv_send_msg: bool,
    #[prost(uint64, tag = "4")]
    pub client_random_id: u64,
    #[prost(uint32, tag = "5")]
    pub compat_q_msg_scene_type: u32,
    #[prost(uint32, tag = "7")]
    pub client_seq: u32,
    #[prost(bool, tag = "8")]
    pub no_need_compat_msg: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct UploadInfo {
    #[prost(message, optional, tag = "1")]
    pub file_info: Option<FileInfo>,
    #[prost(uint32, tag = "2")]
    pub sub_file_type: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct FileInfo {
    #[prost(uint32, tag = "1")]
    pub file_size: u32,
    #[prost(string, tag = "2")]
    pub file_hash: String,
    #[prost(string, tag = "3")]
    pub file_sha1: String,
    #[prost(string, tag = "4")]
    pub file_name: String,
    #[prost(message, optional, tag = "5")]
    pub file_type: Option<FileType>,
    #[prost(uint32, tag = "6")]
    pub width: u32,
    #[prost(uint32, tag = "7")]
    pub height: u32,
    #[prost(uint32, tag = "8")]
    pub time: u32,
    #[prost(uint32, tag = "9")]
    pub original: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct FileType {
    #[prost(uint32, tag = "1")]
    pub typ: u32,
    #[prost(uint32, tag = "2")]
    pub pic_format: u32,
    #[prost(uint32, tag = "4")]
    pub voice_format: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct DownloadReq {
    #[prost(message, optional, tag = "1")]
    pub node: Option<IndexNode>,
}

#[derive(Clone, PartialEq, Message)]
pub struct IndexNode {
    #[prost(message, optional, tag = "1")]
    pub info: Option<FileInfo>,
    #[prost(string, tag = "2")]
    pub file_uuid: String,
    #[prost(uint32, tag = "3")]
    pub store_id: u32,
    #[prost(uint32, tag = "4")]
    pub upload_time: u32,
    #[prost(uint32, tag = "5")]
    pub ttl: u32,
    #[prost(uint32, tag = "6")]
    pub sub_type: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct MsgInfo {
    #[prost(message, repeated, tag = "1")]
    pub msg_info_body: Vec<MsgInfoBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct MsgInfoBody {
    #[prost(message, optional, tag = "1")]
    pub index: Option<IndexNode>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Ntv2RichMediaResp {
    #[prost(message, optional, tag = "1")]
    pub resp_head: Option<MultiMediaRespHead>,
    #[prost(message, optional, tag = "2")]
    pub upload: Option<UploadResp>,
    #[prost(message, optional, tag = "3")]
    pub download: Option<DownloadResp>,
}

#[derive(Clone, PartialEq, Message)]
pub struct MultiMediaRespHead {
    #[prost(uint32, tag = "2")]
    pub ret_code: u32,
    #[prost(string, tag = "3")]
    pub message: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct UploadResp {
    #[prost(string, optional, tag = "1")]
    pub u_key: Option<String>,
    #[prost(message, repeated, tag = "3")]
    pub ipv4s: Vec<Ipv4Endpoint>,
    #[prost(message, optional, tag = "6")]
    pub msg_info: Option<MsgInfo>,
    #[prost(bytes = "vec", tag = "8")]
    pub compat_q_msg: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Ipv4Endpoint {
    #[prost(uint32, tag = "1")]
    pub out_ip: u32,
    #[prost(uint32, tag = "2")]
    pub out_port: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct DownloadResp {
    #[prost(string, tag = "1")]
    pub r_key_param: String,
    #[prost(uint32, tag = "2")]
    pub r_key_ttl_second: u32,
    #[prost(message, optional, tag = "3")]
    pub info: Option<DownloadInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct DownloadInfo {
    #[prost(string, tag = "1")]
    pub domain: String,
    #[prost(string, tag = "2")]
    pub url_path: String,
    #[prost(uint32, tag = "3")]
    pub https_port: u32,
}

// BDH Highway Session & Upload Head

#[derive(Clone, PartialEq, Message)]
pub struct C501ReqBody {
    #[prost(message, optional, tag = "1281")]
    pub req: Option<SubCmd0x501ReqBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SubCmd0x501ReqBody {
    #[prost(int64, tag = "1")]
    pub uin: i64,
    #[prost(uint32, tag = "2")]
    pub idc_id: u32,
    #[prost(uint32, tag = "3")]
    pub appid: u32,
    #[prost(uint32, tag = "4")]
    pub login_sig_type: u32,
    #[prost(bytes = "vec", tag = "5")]
    pub login_sig_ticket: Vec<u8>,
    #[prost(uint32, tag = "6")]
    pub request_flag: u32,
    #[prost(uint32, repeated, tag = "7")]
    pub service_types: Vec<u32>,
    #[prost(uint32, tag = "9")]
    pub bid: u32,
    #[prost(uint32, tag = "10")]
    pub term: u32,
    #[prost(uint32, tag = "11")]
    pub plat: u32,
    #[prost(string, tag = "15")]
    pub ver: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct C501RspBody {
    #[prost(message, optional, tag = "1281")]
    pub rsp: Option<SubCmd0x501RspBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SubCmd0x501RspBody {
    #[prost(bytes = "vec", tag = "1")]
    pub sig_session: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub session_key: Vec<u8>,
    #[prost(message, repeated, tag = "3")]
    pub addrs: Vec<SrvAddrs>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SrvAddrs {
    #[prost(uint32, tag = "1")]
    pub service_type: u32,
    #[prost(message, repeated, tag = "2")]
    pub addrs: Vec<HighwayIpAddr>,
}

#[derive(Clone, PartialEq, Message)]
pub struct HighwayIpAddr {
    #[prost(uint32, tag = "1")]
    pub typ: u32,
    #[prost(fixed32, tag = "2")]
    pub ip: u32,
    #[prost(uint32, tag = "3")]
    pub port: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct Ntv2RichMediaHighwayExt {
    #[prost(string, tag = "1")]
    pub file_uuid: String,
    #[prost(string, tag = "2")]
    pub u_key: String,
    #[prost(message, repeated, tag = "6")]
    pub msg_info_body: Vec<MsgInfoBody>,
    #[prost(uint32, tag = "10")]
    pub block_size: u32,
    #[prost(message, optional, tag = "11")]
    pub hash: Option<NtHighwayHash>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtHighwayHash {
    #[prost(bytes = "vec", repeated, tag = "1")]
    pub file_sha1: Vec<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ReqDataHighwayHead {
    #[prost(message, optional, tag = "1")]
    pub msg_base_head: Option<DataHighwayHead>,
    #[prost(message, optional, tag = "2")]
    pub msg_seg_head: Option<SegHead>,
    #[prost(bytes = "vec", tag = "3")]
    pub bytes_req_extend_info: Vec<u8>,
    #[prost(uint64, tag = "4")]
    pub timestamp: u64,
    #[prost(message, optional, tag = "5")]
    pub msg_login_sig_head: Option<LoginSigHead>,
}

#[derive(Clone, PartialEq, Message)]
pub struct DataHighwayHead {
    #[prost(uint32, tag = "1")]
    pub version: u32,
    #[prost(string, tag = "2")]
    pub uin: String,
    #[prost(string, tag = "3")]
    pub command: String,
    #[prost(uint32, tag = "4")]
    pub seq: u32,
    #[prost(uint32, tag = "6")]
    pub app_id: u32,
    #[prost(uint32, tag = "7")]
    pub data_flag: u32,
    #[prost(uint32, tag = "8")]
    pub command_id: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct SegHead {
    #[prost(uint64, tag = "2")]
    pub filesize: u64,
    #[prost(uint64, tag = "3")]
    pub data_offset: u64,
    #[prost(uint32, tag = "4")]
    pub data_length: u32,
    #[prost(bytes = "vec", tag = "6")]
    pub serviceticket: Vec<u8>,
    #[prost(bytes = "vec", tag = "8")]
    pub md5: Vec<u8>,
    #[prost(bytes = "vec", tag = "9")]
    pub file_md5: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct LoginSigHead {
    #[prost(uint32, tag = "1")]
    pub uint32_login_sig_type: u32,
    #[prost(bytes = "vec", tag = "2")]
    pub bytes_login_sig: Vec<u8>,
    #[prost(uint32, tag = "3")]
    pub app_id: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct RespDataHighwayHead {
    #[prost(uint32, tag = "3")]
    pub error_code: u32,
}
