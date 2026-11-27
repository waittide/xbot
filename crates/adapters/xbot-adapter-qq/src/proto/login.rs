use std::collections::HashMap;

use prost::Message;

pub const NT_LOGIN_ERROR_PROOF_WATER: u64 = 140_022_008;
pub const NT_LOGIN_ERROR_NEW_DEVICE: u64 = 140_022_010;
pub const NT_LOGIN_ERROR_UNUSUAL_DEVICE: u64 = 140_022_011;

#[derive(Clone, PartialEq, Message)]
pub struct QrExtInfo {
    #[prost(message, optional, tag = "1")]
    pub dev_info: Option<QrDevInfo>,
    #[prost(string, tag = "2")]
    pub qr_url: String,
    #[prost(string, tag = "3")]
    pub qr_sig: String,
    #[prost(message, optional, tag = "4")]
    pub gen_info: Option<QrGenInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct QrDevInfo {
    #[prost(string, tag = "1")]
    pub dev_type: String,
    #[prost(string, tag = "2")]
    pub dev_name: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct QrGenInfo {
    #[prost(uint32, tag = "6")]
    pub field6: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct ThirdPartyLoginResponse {
    #[prost(uint64, tag = "1")]
    pub seq: u64,
    #[prost(message, optional, tag = "9")]
    pub common_info: Option<RespCommonInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RespCommonInfo {
    #[prost(uint32, tag = "10")]
    pub need_verify_scenes: u32,
    #[prost(message, optional, tag = "11")]
    pub rsp_nt: Option<RspNt>,
    #[prost(uint32, tag = "12")]
    pub a1_seq: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct RspNt {
    #[prost(string, tag = "1")]
    pub uid: String,
    #[prost(bytes = "vec", tag = "2")]
    pub ua2: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct KeyExchangeRequestBuf {
    #[prost(string, tag = "1")]
    pub uin: String,
    #[prost(bytes = "vec", tag = "2")]
    pub guid: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct KeyExchangeRequest {
    #[prost(bytes = "vec", tag = "1")]
    pub public_key: Vec<u8>,
    #[prost(uint32, tag = "2")]
    pub typ: u32,
    #[prost(bytes = "vec", tag = "3")]
    pub secret: Vec<u8>,
    #[prost(int64, tag = "4")]
    pub timestamp: i64,
    #[prost(bytes = "vec", tag = "5")]
    pub verify_hash: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct KeyExchangeResponse {
    #[prost(bytes = "vec", tag = "1")]
    pub secret: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub field2: Vec<u8>,
    #[prost(bytes = "vec", tag = "3")]
    pub public_key: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct KeyExchangeResponseSecret {
    #[prost(bytes = "vec", tag = "1")]
    pub session_key: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub session_ticket: Vec<u8>,
    #[prost(uint32, tag = "3")]
    pub expiration: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginForwardRequest {
    #[prost(bytes = "vec", tag = "1")]
    pub session_ticket: Vec<u8>,
    #[prost(bytes = "vec", tag = "3")]
    pub buffer: Vec<u8>,
    #[prost(uint32, tag = "4")]
    pub typ: u32,
    #[prost(bytes = "vec", tag = "5")]
    pub sec_buffer: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginCommon {
    #[prost(message, optional, tag = "1")]
    pub head: Option<NtLoginHead>,
    #[prost(bytes = "vec", tag = "2")]
    pub body: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginHead {
    #[prost(message, optional, tag = "1")]
    pub user_info: Option<NtLoginUserInfo>,
    #[prost(message, optional, tag = "2")]
    pub client_info: Option<NtLoginClientInfo>,
    #[prost(message, optional, tag = "3")]
    pub app_info: Option<NtLoginAppInfo>,
    #[prost(message, optional, tag = "4")]
    pub error_info: Option<NtLoginErrorInfo>,
    #[prost(message, optional, tag = "5")]
    pub cookie: Option<NtLoginCookie>,
    #[prost(message, optional, tag = "7")]
    pub sdk_info: Option<NtLoginSdkInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginUserInfo {
    #[prost(string, tag = "1")]
    pub account: String,
    #[prost(uint32, tag = "2")]
    pub country_code: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginClientInfo {
    #[prost(string, tag = "1")]
    pub device_type: String,
    #[prost(string, tag = "2")]
    pub device_name: String,
    #[prost(uint32, tag = "3")]
    pub platform: u32,
    #[prost(bytes = "vec", tag = "4")]
    pub guid: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginAppInfo {
    #[prost(string, tag = "1")]
    pub version: String,
    #[prost(int32, tag = "2")]
    pub app_id: i32,
    #[prost(string, tag = "3")]
    pub app_name: String,
    #[prost(string, tag = "5")]
    pub qua: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginErrorInfo {
    #[prost(uint64, tag = "1")]
    pub err_code: u64,
    #[prost(string, tag = "2")]
    pub tips_title: String,
    #[prost(string, tag = "3")]
    pub tips_content: String,
    #[prost(string, tag = "4")]
    pub jump_wording: String,
    #[prost(string, tag = "5")]
    pub jump_url: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginCookie {
    #[prost(string, tag = "1")]
    pub cookie_content: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginSdkInfo {
    #[prost(uint32, tag = "1")]
    pub version: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginCommonInfo {
    #[prost(uint32, tag = "1")]
    pub face: u32,
    #[prost(string, tag = "2")]
    pub nick: String,
    #[prost(uint32, tag = "3")]
    pub gender: u32,
    #[prost(uint32, tag = "4")]
    pub flag: u32,
    #[prost(uint32, tag = "5")]
    pub age: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginTgtInfo {
    #[prost(bytes = "vec", tag = "1")]
    pub tgt: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub gtkey_tgt: Vec<u8>,
    #[prost(message, optional, tag = "11")]
    pub comm_info: Option<NtLoginCommonInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginStInfo {
    #[prost(bytes = "vec", tag = "1")]
    pub st: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub gtkey_st: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginTickets {
    #[prost(bytes = "vec", tag = "3")]
    pub a1: Vec<u8>,
    #[prost(bytes = "vec", tag = "4")]
    pub a2: Vec<u8>,
    #[prost(bytes = "vec", tag = "5")]
    pub d2: Vec<u8>,
    #[prost(bytes = "vec", tag = "6")]
    pub d2_key: Vec<u8>,
    #[prost(message, optional, tag = "8")]
    pub tgt_info: Option<NtLoginTgtInfo>,
    #[prost(message, optional, tag = "9")]
    pub st_info: Option<NtLoginStInfo>,
    #[prost(bytes = "vec", tag = "13")]
    pub nopicsig: Vec<u8>,
    #[prost(bytes = "vec", tag = "14")]
    pub a1_key: Vec<u8>,
    #[prost(bytes = "vec", tag = "17")]
    pub a2_key: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginUserProfile {
    #[prost(bytes = "vec", tag = "1")]
    pub nick_name: Vec<u8>,
    #[prost(bool, tag = "2")]
    pub register_without_password: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginAccountInfo {
    #[prost(uint64, tag = "1")]
    pub uin: u64,
    #[prost(string, tag = "2")]
    pub uid: String,
    #[prost(message, optional, tag = "3")]
    pub user_profile: Option<NtLoginUserProfile>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginIframe {
    #[prost(string, tag = "1")]
    pub iframe_sig: String,
    #[prost(string, tag = "2")]
    pub iframe_randstr: String,
    #[prost(string, tag = "3")]
    pub iframe_sid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginSecCheck {
    #[prost(string, tag = "3")]
    pub iframe_url: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginSecProtect {
    #[prost(bytes = "vec", tag = "1")]
    pub new_device_check_sig: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub unusual_device_check_sig: Vec<u8>,
    #[prost(string, tag = "3")]
    pub unusual_device_qr_sig: String,
    #[prost(string, tag = "4")]
    pub uin_token: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginEasyLoginReqBody {
    #[prost(bytes = "vec", tag = "1")]
    pub a1: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginEasyLoginRspBody {
    #[prost(message, optional, tag = "1")]
    pub tickets: Option<NtLoginTickets>,
    #[prost(message, optional, tag = "2")]
    pub sec_check: Option<NtLoginSecCheck>,
    #[prost(message, optional, tag = "3")]
    pub sec_protect: Option<NtLoginSecProtect>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginPasswordLoginReqBody {
    #[prost(bytes = "vec", tag = "1")]
    pub a1: Vec<u8>,
    #[prost(message, optional, tag = "2")]
    pub iframe: Option<NtLoginIframe>,
    #[prost(bytes = "vec", tag = "3")]
    pub new_device_check_succeed_sig: Vec<u8>,
    #[prost(string, tag = "4")]
    pub register_succeed_sig: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginPasswordLoginRspBody {
    #[prost(message, optional, tag = "1")]
    pub tickets: Option<NtLoginTickets>,
    #[prost(message, optional, tag = "2")]
    pub sec_check: Option<NtLoginSecCheck>,
    #[prost(message, optional, tag = "3")]
    pub sec_protect: Option<NtLoginSecProtect>,
    #[prost(message, optional, tag = "4")]
    pub account: Option<NtLoginAccountInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginPasswordLoginNewDeviceReqBody {
    #[prost(bytes = "vec", tag = "1")]
    pub new_device_check_succeed_sig: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NtLoginPasswordLoginNewDeviceRspBody {
    #[prost(message, optional, tag = "1")]
    pub tickets: Option<NtLoginTickets>,
    #[prost(message, optional, tag = "3")]
    pub account: Option<NtLoginAccountInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoInfoSyncRequest {
    #[prost(uint32, tag = "1")]
    pub sync_flag: u32,
    #[prost(uint32, tag = "2")]
    pub req_random: u32,
    #[prost(uint32, tag = "4")]
    pub cur_active_status: u32,
    #[prost(uint64, tag = "5")]
    pub group_last_msg_time: u64,
    #[prost(message, optional, tag = "6")]
    pub c2c_sync_info: Option<SsoC2cSyncInfo>,
    #[prost(message, optional, tag = "8")]
    pub normal_config: Option<NormalConfig>,
    #[prost(message, optional, tag = "9")]
    pub register_info: Option<RegisterInfo>,
    #[prost(map = "uint32, uint32", tag = "10")]
    pub unknown: HashMap<u32, u32>,
    #[prost(message, optional, tag = "11")]
    pub app_state: Option<CurAppState>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoC2cSyncInfo {
    #[prost(message, optional, tag = "1")]
    pub c2c_msg_cookie: Option<SsoC2cMsgCookie>,
    #[prost(uint64, tag = "2")]
    pub c2c_last_msg_time: u64,
    #[prost(message, optional, tag = "3")]
    pub last_c2c_msg_cookie: Option<SsoC2cMsgCookie>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoC2cMsgCookie {
    #[prost(uint64, tag = "1")]
    pub c2c_last_msg_time: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct NormalConfig {
    #[prost(map = "uint32, int32", tag = "1")]
    pub int_cfg: HashMap<u32, i32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RegisterInfo {
    #[prost(string, tag = "1")]
    pub guid: String,
    #[prost(uint32, tag = "2")]
    pub kick_pc: u32,
    #[prost(string, tag = "3")]
    pub build_ver: String,
    #[prost(uint32, tag = "4")]
    pub is_first_register_proxy_online: u32,
    #[prost(uint32, tag = "5")]
    pub locale_id: u32,
    #[prost(message, optional, tag = "6")]
    pub device_info: Option<DeviceInfo>,
    #[prost(uint32, tag = "7")]
    pub set_mute: u32,
    #[prost(uint32, tag = "8")]
    pub register_vendor_type: u32,
    #[prost(uint32, tag = "9")]
    pub reg_type: u32,
    #[prost(message, optional, tag = "10")]
    pub business_info: Option<OnlineBusinessInfo>,
    #[prost(uint32, tag = "11")]
    pub battery_status: u32,
    #[prost(int32, optional, tag = "12")]
    pub field12: Option<i32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct DeviceInfo {
    #[prost(string, tag = "1")]
    pub dev_name: String,
    #[prost(string, tag = "2")]
    pub dev_type: String,
    #[prost(string, tag = "3")]
    pub os_ver: String,
    #[prost(string, tag = "4")]
    pub brand: String,
    #[prost(string, tag = "5")]
    pub vendor_os_name: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct OnlineBusinessInfo {
    #[prost(uint32, tag = "1")]
    pub notify_switch: u32,
    #[prost(uint32, tag = "2")]
    pub bind_uin_notify_switch: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct CurAppState {
    #[prost(uint32, tag = "1")]
    pub is_delay_request: u32,
    #[prost(uint32, tag = "2")]
    pub app_status: u32,
    #[prost(uint32, tag = "3")]
    pub silence_status: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoSyncInfoResponse {
    #[prost(message, optional, tag = "7")]
    pub register_response: Option<RegisterResponse>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RegisterResponse {
    #[prost(string, tag = "2")]
    pub msg: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoHeartBeatRequest {
    #[prost(uint32, tag = "1")]
    pub typ: u32,
    #[prost(message, optional, tag = "2")]
    pub silence_state: Option<SilenceState>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SilenceState {
    #[prost(uint32, tag = "1")]
    pub local_silence: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoUnregister {
    #[prost(uint32, tag = "1")]
    pub reg_type: u32,
    #[prost(message, optional, tag = "2")]
    pub device_info: Option<DeviceInfo>,
    #[prost(uint32, tag = "3")]
    pub user_trigger: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct KickNtReq {
    #[prost(int64, tag = "1")]
    pub uin: i64,
    #[prost(bool, tag = "2")]
    pub is_same_device: bool,
    #[prost(string, tag = "3")]
    pub tips_info: String,
    #[prost(string, tag = "4")]
    pub tips_title: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct SsoSecureInfo {
    #[prost(bytes = "vec", optional, tag = "1")]
    pub sec_sign: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub sec_token: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "3")]
    pub sec_extra: Option<Vec<u8>>,
}
