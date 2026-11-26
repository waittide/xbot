use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use prost::Message;
use rand::Rng;
use serde::{Deserialize, Serialize};
use xbot_domain::{
    ForwardNode, FriendProfile, GroupMemberProfile, GroupProfile, GroupRole,
    GroupSystemNotification, StrangerProfile,
};

use crate::app_info::{BotAppInfo, Protocols};
use crate::binary::{BinaryWriter, Prefix};
use crate::crypto::aes_gcm::{aes_gcm_decrypt, aes_gcm_encrypt};
use crate::crypto::hash::{md5_10m_bytes, md5_bytes, sha1_bytes, sha256_bytes, tri_sha1};
use crate::crypto::tea::tea_encrypt;
use crate::error::{NtqqError, Result};
use crate::frame::oidb::{decode_oidb_response, encode_oidb_request};
use crate::keystore::{BotInfo, BotKeystore};
use crate::message::pack_elements;
use crate::proto::contact::{
    FetchGroupMembersRequest, FetchGroupMembersRequestBody, FetchGroupMembersResponse,
    FetchGroupsConfig, FetchGroupsConfig1, FetchGroupsConfig2, FetchGroupsConfig3,
    FetchGroupsRequest, FetchGroupsResponse, FetchStrangerByUidReq, FetchStrangerByUinReq,
    FetchStrangerResponse, IncPullRequest, IncPullRequestBiz, IncPullRequestBizBody,
    IncPullResponse, StrangerKey,
};
use crate::proto::login::{
    CurAppState, DeviceInfo, KeyExchangeRequest, KeyExchangeRequestBuf, KeyExchangeResponse,
    KeyExchangeResponseSecret, NT_LOGIN_ERROR_NEW_DEVICE, NT_LOGIN_ERROR_PROOF_WATER,
    NT_LOGIN_ERROR_UNUSUAL_DEVICE, NormalConfig, NtLoginAccountInfo, NtLoginAppInfo,
    NtLoginClientInfo, NtLoginCommon, NtLoginCookie, NtLoginEasyLoginReqBody,
    NtLoginEasyLoginRspBody, NtLoginErrorInfo, NtLoginForwardRequest, NtLoginHead, NtLoginIframe,
    NtLoginPasswordLoginNewDeviceReqBody, NtLoginPasswordLoginNewDeviceRspBody,
    NtLoginPasswordLoginReqBody, NtLoginPasswordLoginRspBody, NtLoginSdkInfo, NtLoginTickets,
    NtLoginUserInfo, OnlineBusinessInfo, RegisterInfo, SilenceState, SsoC2cMsgCookie,
    SsoC2cSyncInfo, SsoHeartBeatRequest, SsoInfoSyncRequest, SsoSyncInfoResponse, SsoUnregister,
};
use crate::proto::media::{
    ApplyUploadReqV3, C2cScene, C501ReqBody, C501RspBody, ClientMeta, CommonHead, D6d6ReqBody,
    D6d6RspBody, D6d9ReqBody, D6d9RspBody, DataHighwayHead, DownloadFileReqBody, DownloadReq,
    ExcitingBusiInfo, ExcitingClientInfo, ExcitingFileEntry, ExcitingFileNameInfo,
    ExcitingHostConfig, ExcitingHostInfo, ExcitingUrlInfo, FeedsInfo, FeedsReqBody, FileInfo,
    FileType, FileUploadEntry, FileUploadExt, GroupScene, IndexNode, LoginSigHead,
    MultiMediaReqHead, NtHighwayHash, Ntv2RichMediaHighwayExt, Ntv2RichMediaReq, Ntv2RichMediaResp,
    OfflineFileUploadRequest, OfflineFileUploadResponse, ReqDataHighwayHead, RespDataHighwayHead,
    SceneInfo, SegHead, SubCmd0x501ReqBody, UploadFileReqBody, UploadInfo, UploadReq,
};
use crate::proto::message::{
    C2cRecallInfo, C2cRecallSettings, CommonMessage, ContentHead, Elem, FileExtra, LongMsgAttr,
    LongMsgInterfaceReq, LongMsgInterfaceRsp, LongMsgPeerInfo, LongMsgRecvReq, LongMsgSendReq,
    MessageBody, NotOnlineFile, PbMultiMsgItem, PbMultiMsgNew, PbMultiMsgTransmit, PbSendMsgReq,
    PbSendMsgResp, RecallField3, RecallField4, RichText, RoutingHead, SendC2c, SendContentHead,
    SendGrp, SendRoutingHead, SendTrans0x211, SsoC2cRecallMsgReq, SsoGetC2cMsgReq, SsoGetC2cMsgRsp,
    SsoGetGroupMsgInner, SsoGetGroupMsgReq, SsoGetGroupMsgRsp, SsoGroupRecallMsgReq,
};
use crate::proto::oidb_ops::{
    FetchGroupNotifsReq, FetchGroupNotifsRsp, GroupReactionReq, GroupSettingBody, GroupSettingReq,
    HandleFriendReq, HandleGroupNotifBody, HandleGroupNotifReq, KickMemberReq, LeaveGroupReq,
    MemberAttrInfo, MemberAttrReq, MuteMemberBody, MuteMemberReq, SendLikeReq, SendNudgeReq,
    SetGroupAdminReq,
};

pub const NT_ECDH_SERVER_PUB_HEX: &str = "049D1423332735980EDABE7E9EA451B3395B6F35250DB8FC56F25889F628CBAE3E8E73077914071EEEBC108F4E0170057792BB17AA303AF652313D17C1AC815E79";
pub const NT_ECDH_VERIFY_HASH_KEY_HEX: &str =
    "E2733BF403149913CBF80C7A95168BD4CA6935EE53CD39764BEEBE2E007E3AEE";
pub const NEW_DEVICE_QR_BASE_URL: &str = "https://oidb.tim.qq.com/v3/oidbinterface/oidb_0xc9e_8";
const MAX_MEDIA_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct FriendContactRecord {
    pub uid: String,
    pub profile: FriendProfile,
}

#[derive(Debug, Clone)]
pub struct GroupContactRecord {
    pub owner_uid: String,
    pub profile: GroupProfile,
}

#[derive(Debug, Clone)]
pub struct GroupMemberRecord {
    pub uid: String,
    pub profile: GroupMemberProfile,
}

pub fn build_key_exchange_request(keystore: &BotKeystore) -> Result<Vec<u8>> {
    let svr_pub = hex::decode(NT_ECDH_SERVER_PUB_HEX)
        .map_err(|e| NtqqError::Crypto(format!("bad NT ECDH pub hex: {e}")))?;
    let verify_key = hex::decode(NT_ECDH_VERIFY_HASH_KEY_HEX)
        .map_err(|e| NtqqError::Crypto(format!("bad verify key hex: {e}")))?;

    let pub_key = keystore.state.prime256v1.pack_public(false);
    let share_key = keystore.state.prime256v1.key_exchange(&svr_pub, false)?;

    let buf = KeyExchangeRequestBuf {
        uin: keystore.uin.to_string(),
        guid: keystore.guid.clone(),
    }
    .encode_to_vec();
    let secret = aes_gcm_encrypt(&buf, &share_key)?;

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let mut verify_data = BinaryWriter::with_capacity(pub_key.len() + secret.len() + 16);
    verify_data.write_bytes(&pub_key);
    verify_data.write_i32(1);
    verify_data.write_bytes(&secret);
    verify_data.write_i32(0);
    verify_data.write_u32(now_secs as u32);

    let digest = sha256_bytes(verify_data.as_slice());
    let verify_hash = aes_gcm_encrypt(&digest, &verify_key)?;

    Ok(KeyExchangeRequest {
        public_key: pub_key,
        typ: 1,
        secret,
        timestamp: now_secs as i64,
        verify_hash,
    }
    .encode_to_vec())
}

pub fn parse_key_exchange_response(keystore: &mut BotKeystore, raw: &[u8]) -> Result<()> {
    let resp = KeyExchangeResponse::decode(raw)?;
    let share_key = keystore
        .state
        .prime256v1
        .key_exchange(&resp.public_key, false)?;
    let plain = aes_gcm_decrypt(&resp.secret, &share_key)?;
    let secret = KeyExchangeResponseSecret::decode(plain.as_slice())?;
    keystore.state.key_exchange_session = Some((secret.session_ticket, secret.session_key));
    Ok(())
}

pub fn encode_nt_login_request(
    protocol: Protocols,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
    body_bytes: Vec<u8>,
) -> Result<Vec<u8>> {
    let (ticket, session_key) = keystore
        .state
        .key_exchange_session
        .as_ref()
        .ok_or_else(|| NtqqError::Auth("missing ECDH key_exchange_session".to_string()))?;

    let common = NtLoginCommon {
        head: Some(NtLoginHead {
            user_info: Some(NtLoginUserInfo {
                account: keystore.uin.to_string(),
                country_code: 0,
            }),
            client_info: Some(NtLoginClientInfo {
                device_type: app_info.os.clone(),
                device_name: keystore.device_name.clone(),
                platform: protocol.nt_login_platform(),
                guid: keystore.guid.clone(),
            }),
            app_info: Some(NtLoginAppInfo {
                version: app_info.kernel.clone(),
                app_id: app_info.app_id,
                app_name: app_info.package_name.clone(),
                qua: app_info.qua.clone(),
            }),
            error_info: None,
            cookie: Some(NtLoginCookie {
                cookie_content: keystore.state.cookie.clone().unwrap_or_default(),
            }),
            sdk_info: Some(NtLoginSdkInfo { version: 1 }),
        }),
        body: body_bytes,
    }
    .encode_to_vec();

    let encrypted = aes_gcm_encrypt(&common, session_key)?;
    Ok(NtLoginForwardRequest {
        session_ticket: ticket.clone(),
        buffer: encrypted,
        typ: 1,
        sec_buffer: Vec::new(),
    }
    .encode_to_vec())
}

pub fn decode_nt_login_response(
    keystore: &mut BotKeystore,
    raw: &[u8],
) -> Result<(Option<NtLoginErrorInfo>, Vec<u8>)> {
    let (_, session_key) = keystore
        .state
        .key_exchange_session
        .as_ref()
        .ok_or_else(|| NtqqError::Auth("missing ECDH key_exchange_session".to_string()))?;

    let fwd = NtLoginForwardRequest::decode(raw)?;
    let cipher = if !fwd.buffer.is_empty() {
        &fwd.buffer
    } else {
        &fwd.sec_buffer
    };
    let plain = aes_gcm_decrypt(cipher, session_key)?;
    let common = NtLoginCommon::decode(plain.as_slice())?;

    let mut err_info = None;
    if let Some(head) = common.head {
        if let Some(cookie) = head.cookie
            && !cookie.cookie_content.is_empty()
        {
            keystore.state.cookie = Some(cookie.cookie_content);
        }
        if let Some(err) = head.error_info
            && err.err_code != 0
        {
            err_info = Some(err);
        }
    }

    Ok((err_info, common.body))
}

pub fn save_nt_login_tickets(
    keystore: &mut BotKeystore,
    tickets: Option<NtLoginTickets>,
    account: Option<NtLoginAccountInfo>,
) -> Result<()> {
    let tickets =
        tickets.ok_or_else(|| NtqqError::Auth("NTLogin response missing tickets".to_string()))?;

    if !tickets.a1.is_empty() {
        keystore.sigs.a1 = tickets.a1;
    }
    if !tickets.a2.is_empty() {
        keystore.sigs.a2 = tickets.a2;
    }
    if !tickets.d2.is_empty() {
        keystore.sigs.d2 = tickets.d2;
    }
    if !tickets.d2_key.is_empty() {
        keystore.sigs.d2_key = tickets.d2_key;
    }
    if !tickets.nopicsig.is_empty() {
        keystore.sigs.no_pic_sig = tickets.nopicsig;
    }
    if !tickets.a1_key.is_empty() {
        keystore.sigs.a1_key = tickets.a1_key;
    }
    if !tickets.a2_key.is_empty() {
        keystore.sigs.a2_key = tickets.a2_key;
    }
    if let Some(st) = tickets.st_info {
        if !st.st.is_empty() {
            keystore.sigs.st = st.st;
        }
        if !st.gtkey_st.is_empty() {
            keystore.sigs.st_key = st.gtkey_st;
        }
    }

    let mut nick = String::new();
    let mut age = 0u8;
    let mut gender = 0u8;

    if let Some(tgt_info) = tickets.tgt_info
        && let Some(comm) = tgt_info.comm_info
    {
        if !comm.nick.is_empty() {
            nick = comm.nick;
        }
        age = comm.age as u8;
        gender = comm.gender as u8;
    }

    if let Some(acc) = account {
        if acc.uin > 0 {
            keystore.uin = acc.uin as i64;
        }
        if !acc.uid.is_empty() {
            keystore.uid = acc.uid;
        }
        if let Some(profile) = acc.user_profile
            && !profile.nick_name.is_empty()
        {
            let profile_nick = String::from_utf8_lossy(&profile.nick_name).into_owned();
            if !profile_nick.is_empty() {
                nick = profile_nick;
            }
        }
    }

    if !nick.is_empty() {
        keystore.info = Some(BotInfo {
            age,
            gender,
            name: nick,
        });
    }

    Ok(())
}

pub fn build_easy_login_request(
    protocol: Protocols,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
) -> Result<Vec<u8>> {
    if keystore.sigs.a1.is_empty() {
        return Err(NtqqError::Auth("A1 ticket is empty".to_string()));
    }
    let req_body = NtLoginEasyLoginReqBody {
        a1: keystore.sigs.a1.clone(),
    }
    .encode_to_vec();
    encode_nt_login_request(protocol, app_info, keystore, req_body)
}

#[derive(Debug, Clone)]
pub enum EasyLoginOutcome {
    Success,
    UnusualDevice { sig: Vec<u8> },
}

pub fn parse_easy_login_response(
    keystore: &mut BotKeystore,
    raw: &[u8],
) -> Result<EasyLoginOutcome> {
    let (err_info, body) = decode_nt_login_response(keystore, raw)?;
    let rsp = NtLoginEasyLoginRspBody::decode(body.as_slice())?;

    if let Some(err) = err_info {
        if err.err_code == NT_LOGIN_ERROR_UNUSUAL_DEVICE
            && let Some(sec) = rsp.sec_protect
        {
            return Ok(EasyLoginOutcome::UnusualDevice {
                sig: sec.unusual_device_check_sig,
            });
        }
        return Err(NtqqError::Auth(format!(
            "EasyLogin error ({}): {} - {}",
            err.err_code, err.tips_title, err.tips_content
        )));
    }

    save_nt_login_tickets(keystore, rsp.tickets, None)?;
    Ok(EasyLoginOutcome::Success)
}

/// Generates encrypted PC `ClientA1` payload matching `Lagrange.Core` `PasswordLoginCommon.GenerateClientA1`.
/// Takes `password_md5` directly so callers can hash & zeroize plaintext passwords immediately.
pub fn generate_client_a1(
    password_md5: &[u8; 16],
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
) -> Result<Vec<u8>> {
    let mut key_writer = BinaryWriter::with_capacity(24);
    key_writer.write_bytes(password_md5);
    key_writer.write_i32(0);
    key_writer.write_u32(keystore.uin as u32);
    let key = md5_bytes(key_writer.as_slice());

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i32;

    let mut tgtgt_key = [0u8; 16];
    let tk_len = keystore.sigs.tgtgt_key.len().min(16);
    tgtgt_key[..tk_len].copy_from_slice(&keystore.sigs.tgtgt_key[..tk_len]);

    let mut guid = [0u8; 16];
    let g_len = keystore.guid.len().min(16);
    guid[..g_len].copy_from_slice(&keystore.guid[..g_len]);

    let mut plain = BinaryWriter::with_capacity(112);
    plain.write_i16(4); // TGTGT Version
    plain.write_i32(rand::random());
    plain.write_i32(0); // sso_version as empty
    plain.write_i32(app_info.app_id);
    plain.write_i32(8001);
    plain.write_i64(keystore.uin);
    plain.write_i32(now_secs);
    plain.write_i32(0); // dummy IP
    plain.write_u8(1);
    plain.write_bytes(password_md5);
    plain.write_bytes(&tgtgt_key);
    plain.write_i32(0); // unknown
    plain.write_u8(1); // guidAvailable
    plain.write_bytes(&guid);
    plain.write_i32(1); // dummy appid
    plain.write_i32(1); // flag
    plain.write_str_with_prefix(&keystore.uin.to_string(), Prefix::U16Len);

    tea_encrypt(plain.as_slice(), &key)
}

#[derive(Debug, Clone)]
pub struct CaptchaTicket {
    pub ticket: String,
    pub rand_str: String,
    pub sid: String,
}

#[derive(Debug, Clone)]
pub enum NtLoginOutcome {
    Success,
    NeedCaptcha {
        captcha_url: String,
        sid: String,
    },
    NeedNewDevice {
        jump_url: String,
        dev_auth_token: String,
        uin_token: String,
    },
    UnusualDevice {
        sig: Vec<u8>,
    },
    Failed {
        code: u64,
        title: String,
        message: String,
    },
}

pub fn parse_url_query_params(url: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let query = match url.split_once('?') {
        Some((_, q)) => q,
        None => url,
    };
    let query = query.split('#').next().unwrap_or(query);
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn build_password_login_request(
    protocol: Protocols,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
    password_md5: &[u8; 16],
    captcha: Option<&CaptchaTicket>,
) -> Result<Vec<u8>> {
    let a1 = generate_client_a1(password_md5, app_info, keystore)?;
    let req_body = NtLoginPasswordLoginReqBody {
        a1,
        iframe: captcha.map(|c| NtLoginIframe {
            iframe_sig: c.ticket.clone(),
            iframe_randstr: c.rand_str.clone(),
            iframe_sid: c.sid.clone(),
        }),
        new_device_check_succeed_sig: Vec::new(),
        register_succeed_sig: String::new(),
    }
    .encode_to_vec();

    encode_nt_login_request(protocol, app_info, keystore, req_body)
}

pub fn parse_password_login_response(
    keystore: &mut BotKeystore,
    raw: &[u8],
) -> Result<NtLoginOutcome> {
    let (err_info, body) = decode_nt_login_response(keystore, raw)?;
    let rsp = NtLoginPasswordLoginRspBody::decode(body.as_slice())?;

    if let Some(err) = err_info {
        match err.err_code {
            NT_LOGIN_ERROR_PROOF_WATER => {
                let captcha_url = rsp
                    .sec_check
                    .map(|s| s.iframe_url)
                    .filter(|u| !u.is_empty())
                    .unwrap_or_else(|| err.jump_url.clone());
                let params = parse_url_query_params(&captcha_url);
                let sid = params.get("sid").cloned().unwrap_or_default();
                return Ok(NtLoginOutcome::NeedCaptcha { captcha_url, sid });
            }
            NT_LOGIN_ERROR_NEW_DEVICE => {
                let jump_url = err.jump_url;
                let params = parse_url_query_params(&jump_url);
                let mut dev_auth_token = params.get("sig").cloned().unwrap_or_default();
                let mut uin_token = params.get("uin-token").cloned().unwrap_or_default();
                if let Some(sec) = rsp.sec_protect {
                    if dev_auth_token.is_empty() && !sec.new_device_check_sig.is_empty() {
                        dev_auth_token =
                            String::from_utf8_lossy(&sec.new_device_check_sig).into_owned();
                    }
                    if uin_token.is_empty() && !sec.uin_token.is_empty() {
                        uin_token = sec.uin_token;
                    }
                }
                return Ok(NtLoginOutcome::NeedNewDevice {
                    jump_url,
                    dev_auth_token,
                    uin_token,
                });
            }
            NT_LOGIN_ERROR_UNUSUAL_DEVICE => {
                let sig = rsp
                    .sec_protect
                    .map(|s| s.unusual_device_check_sig)
                    .unwrap_or_default();
                return Ok(NtLoginOutcome::UnusualDevice { sig });
            }
            other => {
                return Ok(NtLoginOutcome::Failed {
                    code: other,
                    title: err.tips_title,
                    message: err.tips_content,
                });
            }
        }
    }

    save_nt_login_tickets(keystore, rsp.tickets, rsp.account)?;
    Ok(NtLoginOutcome::Success)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NtNewDeviceQrCodeRequest {
    pub str_dev_auth_token: String,
    pub uint32_flag: i64,
    pub uint32_url_type: i64,
    pub str_uin_token: String,
    pub str_dev_type: String,
    pub str_dev_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NtNewDeviceQrCodeQuery {
    pub uint32_flag: i64,
    pub bytes_token: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NtNewDeviceQrCodeResponse {
    #[serde(default)]
    pub uint32_guarantee_status: i64,
    #[serde(default)]
    pub str_url: String,
    #[serde(rename = "ActionStatus", default)]
    pub action_status: String,
    #[serde(default)]
    pub str_nt_succ_token: String,
    #[serde(rename = "ErrorCode", default)]
    pub error_code: i64,
    #[serde(rename = "ErrorInfo", default)]
    pub error_info: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewDevicePollHttpState {
    Waiting,
    Confirmed(Vec<u8>),
    Failed(String),
}

/// Derives `bytes_token` for `oidb_0xc9e_8` polling (`WtExchangeLogic.cs:311-312`).
pub fn derive_new_device_poll_token(verify_url: &str) -> Result<String> {
    let params = parse_url_query_params(verify_url);
    let raw_str_url = params
        .get("str_url")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| verify_url.to_string());
    if raw_str_url.is_empty() {
        return Err(NtqqError::Auth(
            "empty str_url in new device verification response".to_string(),
        ));
    }
    let normalized = raw_str_url
        .replace('*', "+")
        .replace('-', "/")
        .replace("==", "");
    Ok(base64::engine::general_purpose::STANDARD.encode(normalized.as_bytes()))
}

pub async fn fetch_new_device_qr(
    http: &reqwest::Client,
    base_url: Option<&str>,
    uin: i64,
    dev_auth_token: &str,
    uin_token: &str,
    dev_type: &str,
    dev_name: &str,
) -> Result<(String, String, String)> {
    let base = base_url
        .filter(|s| !s.is_empty())
        .unwrap_or(NEW_DEVICE_QR_BASE_URL);
    let interface_url = format!("{base}?uid={uin}&getqrcode=1&sdkappid=39998&actype=2");

    let req = NtNewDeviceQrCodeRequest {
        str_dev_auth_token: dev_auth_token.to_string(),
        uint32_flag: 1,
        uint32_url_type: 0,
        str_uin_token: uin_token.to_string(),
        str_dev_type: dev_type.to_string(),
        str_dev_name: dev_name.to_string(),
    };

    let resp = http
        .post(&interface_url)
        .json(&req)
        .send()
        .await
        .map_err(|e| NtqqError::Auth(format!("oidb_0xc9e_8 QR request failed: {e}")))?;
    let parsed: NtNewDeviceQrCodeResponse = resp
        .json()
        .await
        .map_err(|e| NtqqError::Auth(format!("oidb_0xc9e_8 QR JSON decode failed: {e}")))?;

    if parsed.str_url.is_empty() {
        return Err(NtqqError::Auth(format!(
            "oidb_0xc9e_8 returned empty str_url (code={}, info={})",
            parsed.error_code, parsed.error_info
        )));
    }

    let poll_token = derive_new_device_poll_token(&parsed.str_url)?;
    Ok((interface_url, parsed.str_url, poll_token))
}

pub async fn poll_new_device_qr_http(
    http: &reqwest::Client,
    interface_url: &str,
    poll_token: &str,
) -> Result<NewDevicePollHttpState> {
    let query = NtNewDeviceQrCodeQuery {
        uint32_flag: 0,
        bytes_token: poll_token.to_string(),
    };

    let resp = http
        .post(interface_url)
        .json(&query)
        .send()
        .await
        .map_err(|e| NtqqError::Auth(format!("oidb_0xc9e_8 poll failed: {e}")))?;
    let parsed: NtNewDeviceQrCodeResponse = resp
        .json()
        .await
        .map_err(|e| NtqqError::Auth(format!("oidb_0xc9e_8 poll JSON decode failed: {e}")))?;

    if parsed.action_status == "OK" && !parsed.str_nt_succ_token.is_empty() {
        return Ok(NewDevicePollHttpState::Confirmed(
            parsed.str_nt_succ_token.into_bytes(),
        ));
    }

    if parsed.error_code != 0 && !parsed.error_info.is_empty() {
        return Ok(NewDevicePollHttpState::Failed(format!(
            "{} ({})",
            parsed.error_info, parsed.error_code
        )));
    }

    Ok(NewDevicePollHttpState::Waiting)
}

pub fn build_new_device_login_request(
    protocol: Protocols,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
    succ_sig: &[u8],
) -> Result<Vec<u8>> {
    let req_body = NtLoginPasswordLoginNewDeviceReqBody {
        new_device_check_succeed_sig: succ_sig.to_vec(),
    }
    .encode_to_vec();
    encode_nt_login_request(protocol, app_info, keystore, req_body)
}

pub fn parse_new_device_login_response(
    keystore: &mut BotKeystore,
    raw: &[u8],
) -> Result<NtLoginOutcome> {
    let (err_info, body) = decode_nt_login_response(keystore, raw)?;
    let rsp = NtLoginPasswordLoginNewDeviceRspBody::decode(body.as_slice())?;

    if let Some(err) = err_info {
        return Ok(NtLoginOutcome::Failed {
            code: err.err_code,
            title: err.tips_title,
            message: err.tips_content,
        });
    }

    save_nt_login_tickets(keystore, rsp.tickets, rsp.account)?;
    Ok(NtLoginOutcome::Success)
}

pub fn build_sso_info_sync(
    protocol: Protocols,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
) -> Vec<u8> {
    let is_pc = protocol.is_pc();
    let mut unknown = HashMap::new();
    if is_pc {
        unknown.insert(0, 2);
    }

    SsoInfoSyncRequest {
        sync_flag: 735,
        req_random: rand::random(),
        cur_active_status: 2,
        group_last_msg_time: 0,
        c2c_sync_info: Some(SsoC2cSyncInfo {
            c2c_msg_cookie: Some(SsoC2cMsgCookie {
                c2c_last_msg_time: 0,
            }),
            c2c_last_msg_time: 0,
            last_c2c_msg_cookie: Some(SsoC2cMsgCookie {
                c2c_last_msg_time: 0,
            }),
        }),
        normal_config: Some(NormalConfig {
            int_cfg: HashMap::new(),
        }),
        register_info: Some(RegisterInfo {
            guid: hex::encode_upper(&keystore.guid),
            kick_pc: 0,
            build_ver: app_info.current_version.clone(),
            is_first_register_proxy_online: if is_pc { 1 } else { 0 },
            locale_id: 2052,
            device_info: Some(DeviceInfo {
                dev_name: keystore.device_name.clone(),
                dev_type: app_info.kernel.clone(),
                os_ver: String::new(),
                brand: String::new(),
                vendor_os_name: app_info.vendor_os.clone(),
            }),
            set_mute: 0,
            register_vendor_type: 6,
            reg_type: 0,
            business_info: Some(OnlineBusinessInfo {
                notify_switch: 1,
                bind_uin_notify_switch: 1,
            }),
            battery_status: 0,
            field12: if is_pc { Some(1) } else { None },
        }),
        unknown,
        app_state: Some(CurAppState {
            is_delay_request: 0,
            app_status: 0,
            silence_status: 0,
        }),
    }
    .encode_to_vec()
}

pub fn parse_sso_info_sync(raw: &[u8]) -> Result<()> {
    let resp = SsoSyncInfoResponse::decode(raw)?;
    let msg = resp.register_response.map(|r| r.msg).unwrap_or_default();
    if msg == "register success" {
        Ok(())
    } else {
        Err(NtqqError::Auth(format!(
            "SsoInfoSync registration failed: {msg}"
        )))
    }
}

pub fn build_alive_body() -> Vec<u8> {
    vec![0x00, 0x00, 0x00, 0x04]
}

pub fn build_sso_heartbeat() -> Vec<u8> {
    SsoHeartBeatRequest {
        typ: 1,
        silence_state: Some(SilenceState { local_silence: 0 }),
    }
    .encode_to_vec()
}

pub fn build_unregister(app_info: &BotAppInfo, keystore: &BotKeystore) -> Vec<u8> {
    SsoUnregister {
        reg_type: 1,
        device_info: Some(DeviceInfo {
            dev_name: keystore.device_name.clone(),
            dev_type: app_info.kernel.clone(),
            os_ver: String::new(),
            brand: String::new(),
            vendor_os_name: app_info.vendor_os.clone(),
        }),
        user_trigger: 1,
    }
    .encode_to_vec()
}

// Contacts & Groups OIDB

pub fn build_fetch_friends_oidb(cookie: Option<Vec<u8>>) -> Vec<u8> {
    let req = IncPullRequest {
        req_count: 300,
        time: 0,
        local_seq: 13,
        cookie,
        flag: 1,
        proxy_seq: i32::MAX as u32,
        request_biz: vec![
            IncPullRequestBiz {
                biz_type: 1,
                biz_data: Some(IncPullRequestBizBody {
                    keys: vec![103, 102, 20002, 27394, 20009, 20037],
                }),
            },
            IncPullRequestBiz {
                biz_type: 4,
                biz_data: Some(IncPullRequestBizBody {
                    keys: vec![100, 101, 102],
                }),
            },
        ],
        ext_sns_flag_key: vec![13578, 13579, 13573, 13572, 13568],
        ext_private_id_list_key: vec![4051],
    };
    encode_oidb_request(0xfd4, 1, req.encode_to_vec(), 0)
}

pub fn parse_fetch_friends_oidb(raw: &[u8]) -> Result<(Vec<FriendContactRecord>, Option<Vec<u8>>)> {
    let oidb = decode_oidb_response(raw)?;
    let resp = IncPullResponse::decode(oidb.body.as_slice())?;
    let mut friends = Vec::with_capacity(resp.friend_list.len());

    for f in resp.friend_list {
        let mut nickname = f.uin.to_string();
        let mut remark = String::new();
        let mut signature = String::new();
        let mut qid = String::new();
        let mut sex = "unknown".to_string();
        let mut age = 0;

        if let Some(biz) = f.sub_biz.get(&1) {
            if let Some(v) = biz.data.get(&20002) {
                nickname = v.clone();
            }
            if let Some(v) = biz.data.get(&103) {
                remark = v.clone();
            }
            if let Some(v) = biz.data.get(&102) {
                signature = v.clone();
            }
            if let Some(v) = biz.data.get(&27394) {
                qid = v.clone();
            }
            if let Some(&g) = biz.num_data.get(&20009) {
                sex = match g {
                    1 => "male",
                    2 => "female",
                    _ => "unknown",
                }
                .to_string();
            }
            if let Some(&a) = biz.num_data.get(&20037) {
                age = a;
            }
        }

        friends.push(FriendContactRecord {
            uid: f.uid,
            profile: FriendProfile {
                user_id: f.uin,
                nickname,
                remark,
                signature,
                qid,
                category_id: f.category_id,
                sex,
                age,
            },
        });
    }

    let next_cookie = if resp.is_end {
        None
    } else {
        resp.cookie.filter(|c| !c.is_empty())
    };
    Ok((friends, next_cookie))
}

pub fn build_fetch_groups_oidb() -> Vec<u8> {
    let req = FetchGroupsRequest {
        config: Some(FetchGroupsConfig {
            config1: Some(FetchGroupsConfig1 {
                owner: true,
                created_time: true,
                member_max: true,
                member_count: true,
                group_name: true,
                shutup_all: true,
                description: true,
                question: true,
                announcement: true,
            }),
            config2: Some(FetchGroupsConfig2 {
                f1: true,
                f2: true,
                f3: true,
                f4: true,
                f5: true,
            }),
            config3: Some(FetchGroupsConfig3 { f5: true, f6: true }),
        }),
    };
    encode_oidb_request(0xfe5, 2, req.encode_to_vec(), 0)
}

pub fn parse_fetch_groups_oidb(raw: &[u8]) -> Result<Vec<GroupContactRecord>> {
    let oidb = decode_oidb_response(raw)?;
    let resp = FetchGroupsResponse::decode(oidb.body.as_slice())?;
    let mut out = Vec::with_capacity(resp.groups.len());

    for g in resp.groups {
        let info = g.info.unwrap_or_default();
        let custom = g.custom_info.unwrap_or_default();
        out.push(GroupContactRecord {
            owner_uid: info.group_owner.map(|o| o.uid).unwrap_or_default(),
            profile: GroupProfile {
                group_id: g.group_uin,
                group_name: info.group_name,
                group_remark: custom.remark,
                member_count: info.member_count,
                max_member_count: info.member_max,
                created_time: info.created_time as i64,
                description: info.description,
                announcement: info.announcement,
                all_shut_up: info.shutup_all_timestamp > 0,
            },
        });
    }

    Ok(out)
}

pub fn build_fetch_group_members_oidb(group_id: i64, cookie: Option<Vec<u8>>) -> Vec<u8> {
    let req = FetchGroupMembersRequest {
        group_uin: group_id,
        field2: 5,
        field3: 2,
        body: Some(FetchGroupMembersRequestBody {
            member_name: true,
            member_card: true,
            level: true,
            special_title: true,
            join_timestamp: true,
            last_msg_timestamp: true,
            shut_up_timestamp: true,
            permission: true,
        }),
        cookie,
    };
    encode_oidb_request(0xfe7, 3, req.encode_to_vec(), 0)
}

fn role_from_permission(permission: u32) -> GroupRole {
    match permission {
        1 => GroupRole::Owner,
        2 => GroupRole::Admin,
        _ => GroupRole::Member,
    }
}

pub fn parse_fetch_group_members_oidb(
    group_id: i64,
    raw: &[u8],
) -> Result<(Vec<GroupMemberRecord>, Option<Vec<u8>>)> {
    let oidb = decode_oidb_response(raw)?;
    let resp = FetchGroupMembersResponse::decode(oidb.body.as_slice())?;
    let mut out = Vec::with_capacity(resp.members.len());

    for m in resp.members {
        let id = m.id.unwrap_or_default();
        let card = m
            .member_card
            .and_then(|c| c.member_card)
            .unwrap_or_default();
        let level = m.level.map(|l| l.level).unwrap_or(0);
        out.push(GroupMemberRecord {
            uid: id.uid,
            profile: GroupMemberProfile {
                group_id,
                user_id: id.uin as i64,
                nickname: m.member_name,
                card,
                special_title: m.special_title.unwrap_or_default(),
                level,
                join_time: m.join_timestamp as i64,
                last_sent_time: m.last_msg_timestamp as i64,
                shut_up_timestamp: m.shut_up_timestamp as i64,
                role: role_from_permission(m.permission),
            },
        });
    }

    Ok((out, resp.cookie.filter(|c| !c.is_empty())))
}

fn stranger_keys() -> Vec<StrangerKey> {
    [
        101u64, 102, 103, 104, 105, 107, 20002, 20003, 20004, 20006, 20009, 20011, 20016, 20020,
        20021, 20026, 20031, 20037, 27394,
    ]
    .into_iter()
    .map(|key| StrangerKey { key })
    .collect()
}

pub fn build_fetch_stranger_by_uin_oidb(uin: i64) -> Vec<u8> {
    let req = FetchStrangerByUinReq {
        uin,
        keys: stranger_keys(),
    };
    encode_oidb_request(0xfe1, 2, req.encode_to_vec(), 1)
}

pub fn build_fetch_stranger_by_uid_oidb(uid: &str) -> Vec<u8> {
    let req = FetchStrangerByUidReq {
        uid: uid.to_string(),
        keys: stranger_keys(),
    };
    encode_oidb_request(0xfe1, 2, req.encode_to_vec(), 0)
}

pub fn parse_fetch_stranger_oidb(
    fallback_uin: i64,
    fallback_uid: &str,
    raw: &[u8],
) -> Result<StrangerProfile> {
    let oidb = decode_oidb_response(raw)?;
    let resp = FetchStrangerResponse::decode(oidb.body.as_slice())?;
    let body = resp.body.unwrap_or_default();
    let user_id = if body.uin > 0 {
        body.uin as i64
    } else {
        fallback_uin
    };
    let props = body.properties.unwrap_or_default();

    let mut nickname = user_id.to_string();
    let mut remark = String::new();
    let mut signature = String::new();
    let mut qid = String::new();
    let mut uid = fallback_uid.to_string();
    let mut sex = "unknown".to_string();
    let mut age = 0;
    let mut level = 0;
    let mut reg_time = 0;

    for bp in props.bytes_props {
        let s = String::from_utf8_lossy(&bp.val).into_owned();
        match bp.key {
            20002 => nickname = s,
            103 => remark = s,
            102 => signature = s,
            27394 => qid = s,
            101 if !s.is_empty() && uid.is_empty() => uid = s,
            _ => {}
        }
    }

    for np in props.number_props {
        match np.key {
            105 => level = np.val as i32,
            20009 => {
                sex = match np.val {
                    1 => "male",
                    2 => "female",
                    _ => "unknown",
                }
                .to_string();
            }
            20026 => reg_time = np.val as i64,
            20037 => age = np.val as i32,
            _ => {}
        }
    }

    Ok(StrangerProfile {
        user_id,
        uid,
        qid,
        nickname,
        remark,
        signature,
        sex,
        age,
        level,
        reg_time,
    })
}

// Outbound Messaging, Recall, History & LongMsg

pub fn build_pb_send_msg(
    group_id: Option<i64>,
    peer_uin: Option<i64>,
    peer_uid: Option<&str>,
    elems: Vec<Elem>,
) -> (Vec<u8>, u64, u32) {
    let mut rng = rand::thread_rng();
    let client_seq = rng.gen_range(10_000..99_999);
    let random: u32 = rand::random();

    let routing_head = if let Some(gid) = group_id {
        SendRoutingHead {
            c2c: None,
            grp: Some(SendGrp { group_uin: gid }),
            trans_0x211: None,
        }
    } else {
        SendRoutingHead {
            c2c: Some(SendC2c {
                peer_uin: peer_uin.unwrap_or(0),
                peer_uid: peer_uid.unwrap_or("").to_string(),
            }),
            grp: None,
            trans_0x211: None,
        }
    };

    let req = PbSendMsgReq {
        routing_head: Some(routing_head),
        content_head: Some(SendContentHead {
            pkg_num: 1,
            pkg_index: 0,
            div_seq: 0,
            auto_reply: 0,
        }),
        message_body: Some(MessageBody {
            rich_text: Some(RichText {
                elems,
                not_online_file: None,
            }),
            msg_content: None,
            msg_encrypt_content: None,
        }),
        client_sequence: client_seq,
        random,
    };
    (req.encode_to_vec(), client_seq, random)
}

pub fn parse_pb_send_msg(raw: &[u8]) -> Result<(u64, i64)> {
    let resp = PbSendMsgResp::decode(raw)?;
    if resp.result != 0 {
        return Err(NtqqError::Other(format!(
            "PbSendMsg failed ({}): {}",
            resp.result,
            resp.err_msg.unwrap_or_default()
        )));
    }
    let seq = if resp.sequence != 0 {
        resp.sequence
    } else {
        resp.client_sequence
    };
    Ok((seq, resp.send_time))
}

pub fn build_group_recall(group_id: i64, sequence: u64, random: u32) -> Vec<u8> {
    SsoGroupRecallMsgReq {
        typ: 1,
        group_uin: group_id,
        field3: Some(RecallField3 {
            sequence,
            random,
            field3: 0,
        }),
        field4: Some(RecallField4 { field1: 0 }),
    }
    .encode_to_vec()
}

pub fn build_c2c_recall(
    target_uid: &str,
    sequence: u64,
    client_sequence: u64,
    random: u32,
    timestamp: u32,
) -> Vec<u8> {
    let msg_id = (0x0100_0000u64 << 32) | (random as u64);
    SsoC2cRecallMsgReq {
        typ: 1,
        target_uid: target_uid.to_string(),
        info: Some(C2cRecallInfo {
            sequence,
            random,
            message_id: msg_id,
            timestamp,
            field5: 0,
            client_sequence,
        }),
        settings: Some(C2cRecallSettings {
            field1: false,
            field2: false,
        }),
        field6: false,
    }
    .encode_to_vec()
}

pub fn build_get_group_msg(group_id: i64, start_seq: u64, end_seq: u64) -> Vec<u8> {
    SsoGetGroupMsgReq {
        inner: Some(SsoGetGroupMsgInner {
            group_uin: group_id,
            start_seq,
            end_seq,
        }),
        filter: 1,
    }
    .encode_to_vec()
}

pub fn parse_get_group_msg(raw: &[u8]) -> Result<Vec<CommonMessage>> {
    let rsp = SsoGetGroupMsgRsp::decode(raw)?;
    Ok(rsp.body.map(|b| b.messages).unwrap_or_default())
}

pub fn build_get_c2c_msg(peer_uin: i64, peer_uid: &str, start_seq: u64, end_seq: u64) -> Vec<u8> {
    SsoGetC2cMsgReq {
        peer_uin: Some(peer_uin),
        peer_uid: peer_uid.to_string(),
        start_seq,
        end_seq,
    }
    .encode_to_vec()
}

pub fn parse_get_c2c_msg(raw: &[u8]) -> Result<Vec<CommonMessage>> {
    let rsp = SsoGetC2cMsgRsp::decode(raw)?;
    Ok(rsp.messages)
}

pub fn build_long_msg_send<F>(
    protocol: Protocols,
    group_id: Option<i64>,
    peer_uid: &str,
    nodes: &[ForwardNode],
    mut resolve_uid: F,
) -> Result<Vec<u8>>
where
    F: FnMut(i64) -> Option<String>,
{
    let mut common_msgs = Vec::with_capacity(nodes.len());
    for (idx, node) in nodes.iter().enumerate() {
        let elems = pack_elements(&node.elements, &mut resolve_uid);
        common_msgs.push(CommonMessage {
            routing_head: Some(RoutingHead {
                from_uin: node.sender_id,
                from_uid: resolve_uid(node.sender_id).unwrap_or_default(),
                from_app_id: 1001,
                from_inst_id: 1,
                to_uin: 0,
                to_uid: String::new(),
                common_c2c: Some(crate::proto::message::CommonC2c {
                    c2c_type: 1,
                    service_type: 0,
                    sig: Vec::new(),
                    name: node.sender_name.clone(),
                }),
                group: None,
            }),
            content_head: Some(ContentHead {
                msg_type: if group_id.is_some() { 82 } else { 166 },
                sub_type: 0,
                c2c_command: 0,
                random: rand::random(),
                sequence: (idx + 1) as u64,
                time: node.time,
                pkg_num: 1,
                pkg_index: 0,
                div_seq: 0,
                auto_reply: 0,
                client_sequence: (idx + 1) as u64,
                msg_uid: 0,
            }),
            message_body: Some(MessageBody {
                rich_text: Some(RichText {
                    elems,
                    not_online_file: None,
                }),
                msg_content: None,
                msg_encrypt_content: None,
            }),
        });
    }

    let transmit = PbMultiMsgTransmit {
        items: vec![PbMultiMsgItem {
            file_name: "MultiMsg".to_string(),
            buffer: Some(PbMultiMsgNew { msg: common_msgs }),
        }],
    }
    .encode_to_vec();

    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&transmit)?;
    let gzip_bytes = gz.finish()?;

    Ok(LongMsgInterfaceReq {
        recv_req: None,
        send_req: Some(LongMsgSendReq {
            msg_type: if group_id.is_some() { 3 } else { 1 },
            peer_info: Some(LongMsgPeerInfo {
                peer_uid: peer_uid.to_string(),
            }),
            group_uin: group_id.unwrap_or(0),
            payload: gzip_bytes,
        }),
        attr: Some(LongMsgAttr {
            sub_cmd: 4,
            client_type: 1,
            platform: protocol.long_msg_platform(),
            proxy_type: 0,
        }),
    }
    .encode_to_vec())
}

pub fn parse_long_msg_send(raw: &[u8]) -> Result<String> {
    let rsp = LongMsgInterfaceRsp::decode(raw)?;
    let res_id = rsp.send_rsp.map(|s| s.res_id).unwrap_or_default();
    if res_id.is_empty() {
        return Err(NtqqError::Other(
            "SsoSendLongMsg returned empty res_id".to_string(),
        ));
    }
    Ok(res_id)
}

pub fn build_long_msg_recv(protocol: Protocols, peer_uid: &str, res_id: &str) -> Vec<u8> {
    LongMsgInterfaceReq {
        recv_req: Some(LongMsgRecvReq {
            peer_info: Some(LongMsgPeerInfo {
                peer_uid: peer_uid.to_string(),
            }),
            res_id: res_id.to_string(),
            msg_type: 3,
        }),
        send_req: None,
        attr: Some(LongMsgAttr {
            sub_cmd: 2,
            client_type: 1,
            platform: protocol.long_msg_platform(),
            proxy_type: 0,
        }),
    }
    .encode_to_vec()
}

pub fn parse_long_msg_recv(raw: &[u8]) -> Result<Vec<CommonMessage>> {
    let rsp = LongMsgInterfaceRsp::decode(raw)?;
    let gz_payload = rsp.recv_rsp.map(|r| r.payload).unwrap_or_default();
    let mut decoder = GzDecoder::new(gz_payload.as_slice());
    let mut decompressed = Vec::new();
    decoder.read_to_end(&mut decompressed)?;
    let transmit = PbMultiMsgTransmit::decode(decompressed.as_slice())?;
    let msgs = transmit
        .items
        .into_iter()
        .find(|i| i.file_name == "MultiMsg")
        .and_then(|i| i.buffer)
        .map(|b| b.msg)
        .unwrap_or_default();
    Ok(msgs)
}

// Group & Friend OIDB Operations

pub fn build_kick_member_oidb(group_id: i64, target_uid: &str, reject_add: bool) -> Vec<u8> {
    let req = KickMemberReq {
        group_uin: group_id as u64,
        target_uid: target_uid.to_string(),
        reject_add_request: reject_add,
        reason: String::new(),
    };
    encode_oidb_request(0x8a0, 1, req.encode_to_vec(), 0)
}

pub fn build_mute_member_oidb(group_id: i64, target_uid: &str, duration_secs: u32) -> Vec<u8> {
    let req = MuteMemberReq {
        group_uin: group_id,
        typ: 1,
        body: Some(MuteMemberBody {
            target_uid: target_uid.to_string(),
            duration: duration_secs,
        }),
    };
    encode_oidb_request(0x1253, 1, req.encode_to_vec(), 0)
}

pub fn build_whole_mute_oidb(group_id: i64, enable: bool) -> Vec<u8> {
    let req = GroupSettingReq {
        group_code: group_id,
        body: Some(GroupSettingBody {
            group_name: None,
            shutup_time: Some(if enable { u32::MAX } else { 0 }),
        }),
    };
    encode_oidb_request(0x89a, 0, req.encode_to_vec(), 0)
}

pub fn build_set_group_name_oidb(group_id: i64, group_name: &str) -> Vec<u8> {
    let req = GroupSettingReq {
        group_code: group_id,
        body: Some(GroupSettingBody {
            group_name: Some(group_name.to_string()),
            shutup_time: None,
        }),
    };
    encode_oidb_request(0x89a, 15, req.encode_to_vec(), 0)
}

pub fn build_set_member_card_oidb(group_id: i64, target_uid: &str, card: &str) -> Vec<u8> {
    let req = MemberAttrReq {
        group_code: group_id,
        infos: vec![MemberAttrInfo {
            target_uid: target_uid.to_string(),
            special_title: None,
            card_name: Some(card.as_bytes().to_vec()),
        }],
    };
    encode_oidb_request(0x8fc, 3, req.encode_to_vec(), 0)
}

pub fn build_set_special_title_oidb(group_id: i64, target_uid: &str, title: &str) -> Vec<u8> {
    let req = MemberAttrReq {
        group_code: group_id,
        infos: vec![MemberAttrInfo {
            target_uid: target_uid.to_string(),
            special_title: Some(title.as_bytes().to_vec()),
            card_name: None,
        }],
    };
    encode_oidb_request(0x8fc, 2, req.encode_to_vec(), 0)
}

pub fn build_set_group_admin_oidb(group_id: i64, target_uid: &str, enable: bool) -> Vec<u8> {
    let req = SetGroupAdminReq {
        group_uin: group_id as u32,
        target_uid: target_uid.to_string(),
        is_admin: enable,
    };
    encode_oidb_request(0x1096, 1, req.encode_to_vec(), 0)
}

pub fn build_leave_group_oidb(group_id: i64) -> Vec<u8> {
    let req = LeaveGroupReq {
        group_code: group_id,
    };
    encode_oidb_request(0x1097, 1, req.encode_to_vec(), 0)
}

pub fn build_group_reaction_oidb(
    group_id: i64,
    msg_seq: u64,
    code: &str,
    is_add: bool,
) -> (u32, Vec<u8>) {
    let svc = if is_add { 1 } else { 2 };
    let rtype = if code.len() <= 3 { 1 } else { 2 };
    let req = GroupReactionReq {
        group_uin: group_id,
        msg_seq,
        code: code.to_string(),
        reaction_type: rtype,
    };
    (
        svc,
        encode_oidb_request(0x9082, svc, req.encode_to_vec(), 0),
    )
}

pub fn build_send_nudge_oidb(target_uin: i64, group_id: Option<i64>) -> Vec<u8> {
    let req = SendNudgeReq {
        target_uin,
        group_code: group_id.unwrap_or(0),
        aio_uin: if group_id.is_some() { 0 } else { target_uin },
    };
    encode_oidb_request(0xed3, 1, req.encode_to_vec(), 0)
}

pub fn build_send_like_oidb(target_uid: &str, times: u32) -> Vec<u8> {
    let req = SendLikeReq {
        target_uid: target_uid.to_string(),
        source_id: 71,
        count: times.clamp(1, 20),
    };
    encode_oidb_request(0x7e5, 104, req.encode_to_vec(), 0)
}

pub fn build_fetch_group_notifs_oidb(count: u64) -> Vec<u8> {
    let req = FetchGroupNotifsReq {
        count,
        start_seq: 0,
    };
    encode_oidb_request(0x10c0, 1, req.encode_to_vec(), 0)
}

pub fn parse_fetch_group_notifs_oidb<F>(
    raw: &[u8],
    mut resolve_uid: F,
) -> Result<Vec<GroupSystemNotification>>
where
    F: FnMut(&str) -> Option<i64>,
{
    let oidb = decode_oidb_response(raw)?;
    let rsp = FetchGroupNotifsRsp::decode(oidb.body.as_slice())?;
    let mut out = Vec::with_capacity(rsp.items.len());

    for item in rsp.items {
        let group_id = item.group.map(|g| g.group_uin).unwrap_or(0);
        let target_uid = item.target.map(|t| t.uid).unwrap_or_default();
        let inviter_uid = item.inviter.map(|i| i.uid).unwrap_or_default();
        let target_id = resolve_uid(&target_uid).unwrap_or(0);
        let inviter_id = if inviter_uid.is_empty() {
            None
        } else {
            resolve_uid(&inviter_uid).filter(|&id| id > 0)
        };
        let sub = if item.notif_type == 22 {
            "invite"
        } else {
            "add"
        };
        let flag = format!("{group_id}:{}:{sub}", item.seq);
        out.push(GroupSystemNotification {
            seq: item.seq,
            notif_type: item.notif_type as u32,
            group_id,
            target_id,
            inviter_id,
            comment: item.comment,
            state: item.state as u32,
            flag,
        });
    }

    Ok(out)
}

pub fn build_handle_group_notif_oidb(
    group_id: i64,
    seq: u64,
    is_invite: bool,
    approve: bool,
    reason: &str,
) -> Vec<u8> {
    let req = HandleGroupNotifReq {
        operate: if approve { 1 } else { 2 },
        body: Some(HandleGroupNotifBody {
            seq,
            notif_type: if is_invite { 22 } else { 1 },
            group_uin: group_id,
            message: reason.to_string(),
        }),
    };
    encode_oidb_request(0x10c8, 1, req.encode_to_vec(), 0)
}

pub fn build_handle_friend_req_oidb(target_uid: &str, approve: bool) -> Vec<u8> {
    let req = HandleFriendReq {
        accept: if approve { 3 } else { 5 },
        target_uid: target_uid.to_string(),
    };
    encode_oidb_request(0xb5d, 44, req.encode_to_vec(), 0)
}

// Media Input Resolution + NTV2 RichMedia + Group/Private File Upload + BDH Highway

pub async fn resolve_media_input(
    http: &reqwest::Client,
    source: &str,
    fallback_url: &str,
    default_ext: &str,
) -> Result<(Vec<u8>, String, String)> {
    let candidate = if !source.trim().is_empty() {
        source.trim()
    } else {
        fallback_url.trim()
    };
    if candidate.is_empty() {
        return Err(NtqqError::Other("empty media file/url input".to_string()));
    }

    if let Some(b64) = candidate.strip_prefix("base64://") {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| NtqqError::Other(format!("invalid base64:// media payload: {e}")))?;
        let ext = sniff_ext(&bytes, default_ext);
        let name = format!("{}.{ext}", hex::encode(&md5_bytes(&bytes)[..6]));
        return Ok((bytes, name, ext));
    }

    if candidate.starts_with("data:")
        && let Some((_, b64)) = candidate.split_once(";base64,")
    {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| NtqqError::Other(format!("invalid data URI base64 payload: {e}")))?;
        let ext = sniff_ext(&bytes, default_ext);
        let name = format!("{}.{ext}", hex::encode(&md5_bytes(&bytes)[..6]));
        return Ok((bytes, name, ext));
    }

    let url_target = if candidate.starts_with("http://") || candidate.starts_with("https://") {
        Some(candidate)
    } else if fallback_url.starts_with("http://") || fallback_url.starts_with("https://") {
        Some(fallback_url.trim())
    } else {
        None
    };

    if let Some(url) = url_target {
        let resp = http
            .get(url)
            .send()
            .await
            .map_err(|e| NtqqError::Other(format!("failed to download media {url}: {e}")))?;
        if !resp.status().is_success() {
            return Err(NtqqError::Other(format!(
                "HTTP {} downloading media {url}",
                resp.status()
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| NtqqError::Other(format!("failed reading media body {url}: {e}")))?;
        if bytes.len() > MAX_MEDIA_BYTES {
            return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
        }
        let vec = bytes.to_vec();
        let path_part = url.split('?').next().unwrap_or(url);
        let raw_name = Path::new(path_part)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty());
        let ext = raw_name
            .and_then(|n| Path::new(n).extension().and_then(|e| e.to_str()))
            .filter(|e| !e.is_empty())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_else(|| sniff_ext(&vec, default_ext));
        let name = raw_name
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("{}.{ext}", hex::encode(&md5_bytes(&vec)[..6])));
        return Ok((vec, name, ext));
    }

    let file_path = if let Some(stripped) = candidate.strip_prefix("file://") {
        #[cfg(windows)]
        {
            stripped.trim_start_matches('/')
        }
        #[cfg(not(windows))]
        {
            stripped
        }
    } else {
        candidate
    };

    let bytes = tokio::fs::read(file_path).await.map_err(|e| {
        NtqqError::Other(format!(
            "failed to read local media file '{file_path}': {e}"
        ))
    })?;
    if bytes.len() > MAX_MEDIA_BYTES {
        return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
    }
    let path_obj = Path::new(file_path);
    let ext = path_obj
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_else(|| sniff_ext(&bytes, default_ext));
    let name = path_obj
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("{}.{ext}", hex::encode(&md5_bytes(&bytes)[..6])));
    Ok((bytes, name, ext))
}

fn sniff_ext(bytes: &[u8], fallback: &str) -> String {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "png".to_string()
    } else if bytes.starts_with(b"GIF8") {
        "gif".to_string()
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg".to_string()
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp".to_string()
    } else if bytes.starts_with(b"#!AMR") {
        "amr".to_string()
    } else if bytes.starts_with(b"\x02#!SILK") || bytes.starts_with(b"#!SILK") {
        "silk".to_string()
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        "mp4".to_string()
    } else {
        fallback.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Record,
    Video,
}

impl MediaKind {
    pub fn oidb_upload_cmd(self, is_group: bool) -> (u32, u32) {
        match (self, is_group) {
            (Self::Image, false) => (0x11c5, 100),
            (Self::Image, true) => (0x11c4, 100),
            (Self::Record, false) => (0x126d, 100),
            (Self::Record, true) => (0x126e, 100),
            (Self::Video, false) => (0x11e9, 100),
            (Self::Video, true) => (0x11ea, 100),
        }
    }

    pub fn scene_business_type(self) -> u32 {
        match self {
            Self::Image => 1,
            Self::Video => 2,
            Self::Record => 3,
        }
    }

    pub fn highway_command_id(self, is_group: bool) -> u32 {
        match (self, is_group) {
            (Self::Image, false) => 1003,
            (Self::Image, true) => 1004,
            (Self::Record, false) => 1007,
            (Self::Record, true) => 1008,
            (Self::Video, false) => 1005,
            (Self::Video, true) => 1001,
        }
    }

    pub fn common_elem_biz_type(self, is_group: bool) -> u32 {
        match (self, is_group) {
            (Self::Image, false) => 10,
            (Self::Image, true) => 20,
            (Self::Video, false) => 11,
            (Self::Video, true) => 21,
            (Self::Record, false) => 12,
            (Self::Record, true) => 22,
        }
    }

    pub fn default_ext(self) -> &'static str {
        match self {
            Self::Image => "jpg",
            Self::Record => "amr",
            Self::Video => "mp4",
        }
    }
}

pub fn build_ntv2_upload_oidb(
    kind: MediaKind,
    group_id: Option<i64>,
    target_uid: Option<&str>,
    file_bytes: &[u8],
    ext: &str,
) -> (u32, u32, Vec<u8>) {
    let is_group = group_id.is_some();
    let (oidb_cmd, oidb_svc) = kind.oidb_upload_cmd(is_group);
    let md5_hex = hex::encode_upper(md5_bytes(file_bytes));
    let sha1_hex = hex::encode_upper(sha1_bytes(file_bytes));

    let scene = SceneInfo {
        request_type: 2,
        business_type: kind.scene_business_type(),
        scene_type: if is_group { 2 } else { 1 },
        c2c: if is_group {
            None
        } else {
            Some(C2cScene {
                account_type: 2,
                target_uid: target_uid.unwrap_or("").to_string(),
            })
        },
        group: group_id.map(|gid| GroupScene { group_uin: gid }),
    };

    let file_type = match kind {
        MediaKind::Image => FileType {
            typ: 1,
            pic_format: if ext.eq_ignore_ascii_case("png") {
                1001
            } else if ext.eq_ignore_ascii_case("gif") {
                2000
            } else {
                1000
            },
            voice_format: 0,
        },
        MediaKind::Video => FileType {
            typ: 2,
            pic_format: 0,
            voice_format: 0,
        },
        MediaKind::Record => FileType {
            typ: 3,
            pic_format: 0,
            voice_format: 1,
        },
    };

    let req = Ntv2RichMediaReq {
        req_head: Some(MultiMediaReqHead {
            common: Some(CommonHead {
                request_id: 1,
                command: 100,
            }),
            scene: Some(scene),
            client: Some(ClientMeta { agent_type: 2 }),
        }),
        upload: Some(UploadReq {
            upload_info: vec![UploadInfo {
                file_info: Some(FileInfo {
                    file_size: file_bytes.len() as u32,
                    file_hash: md5_hex.clone(),
                    file_sha1: sha1_hex,
                    file_name: format!("{md5_hex}.{ext}"),
                    file_type: Some(file_type),
                    width: if kind == MediaKind::Image { 640 } else { 0 },
                    height: if kind == MediaKind::Image { 480 } else { 0 },
                    time: if kind == MediaKind::Image { 0 } else { 5 },
                    original: if kind == MediaKind::Image { 1 } else { 0 },
                }),
                sub_file_type: 0,
            }],
            try_fast_upload_completed: true,
            srv_send_msg: false,
            client_random_id: rand::random(),
            compat_q_msg_scene_type: if is_group { 2 } else { 1 },
            client_seq: 10,
            no_need_compat_msg: false,
        }),
        download: None,
    };

    (
        oidb_cmd,
        oidb_svc,
        encode_oidb_request(oidb_cmd, oidb_svc, req.encode_to_vec(), 0),
    )
}

pub fn build_ntv2_download_by_uuid_oidb(file_uuid: &str) -> Result<(u32, u32, Vec<u8>)> {
    let mut oidb_cmd = 0x11c4u32;
    let mut is_group = true;
    let mut biz = 1u32;

    if let Ok(decoded) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(file_uuid) {
        for i in 0..decoded.len().saturating_sub(2) {
            if decoded[i] == 0x20 {
                let mut val = 0u32;
                let mut shift = 0;
                for &b in &decoded[i + 1..] {
                    val |= ((b & 0x7F) as u32) << shift;
                    if b & 0x80 == 0 {
                        break;
                    }
                    shift += 7;
                    if shift >= 28 {
                        break;
                    }
                }
                match val {
                    1406 => {
                        oidb_cmd = 0x11c5;
                        is_group = false;
                        biz = 1;
                    }
                    1407 => {
                        oidb_cmd = 0x11c4;
                        is_group = true;
                        biz = 1;
                    }
                    1402 => {
                        oidb_cmd = 0x126d;
                        is_group = false;
                        biz = 3;
                    }
                    1403 => {
                        oidb_cmd = 0x126e;
                        is_group = true;
                        biz = 3;
                    }
                    1413 => {
                        oidb_cmd = 0x11e9;
                        is_group = false;
                        biz = 2;
                    }
                    1415 => {
                        oidb_cmd = 0x11ea;
                        is_group = true;
                        biz = 2;
                    }
                    _ => {}
                }
                break;
            }
        }
    }

    let req = Ntv2RichMediaReq {
        req_head: Some(MultiMediaReqHead {
            common: Some(CommonHead {
                request_id: 1,
                command: 200,
            }),
            scene: Some(SceneInfo {
                request_type: 2,
                business_type: biz,
                scene_type: if is_group { 2 } else { 1 },
                c2c: if is_group {
                    None
                } else {
                    Some(C2cScene {
                        account_type: 2,
                        target_uid: String::new(),
                    })
                },
                group: if is_group {
                    Some(GroupScene { group_uin: 0 })
                } else {
                    None
                },
            }),
            client: Some(ClientMeta { agent_type: 2 }),
        }),
        upload: None,
        download: Some(DownloadReq {
            node: Some(IndexNode {
                info: Some(FileInfo::default()),
                file_uuid: file_uuid.to_string(),
                store_id: 1,
                upload_time: 0,
                ttl: 0,
                sub_type: 0,
            }),
        }),
    };

    Ok((
        oidb_cmd,
        200,
        encode_oidb_request(oidb_cmd, 200, req.encode_to_vec(), 0),
    ))
}

pub fn parse_ntv2_download_url(raw: &[u8]) -> Result<String> {
    let oidb = decode_oidb_response(raw)?;
    let resp = Ntv2RichMediaResp::decode(oidb.body.as_slice())?;
    let dl = resp
        .download
        .ok_or_else(|| NtqqError::Other("missing DownloadResp in NTV2 response".to_string()))?;
    let info = dl
        .info
        .ok_or_else(|| NtqqError::Other("missing DownloadInfo in NTV2 response".to_string()))?;
    Ok(format!(
        "https://{}{}{}",
        info.domain, info.url_path, dl.r_key_param
    ))
}

pub fn build_group_fs_download_oidb(group_id: i64, file_id: &str) -> Vec<u8> {
    let req = D6d6ReqBody {
        upload_file_req: None,
        download_file_req: Some(DownloadFileReqBody {
            group_code: group_id as u64,
            app_id: 7,
            bus_id: 102,
            file_id: file_id.to_string(),
        }),
    };
    encode_oidb_request(0x6d6, 2, req.encode_to_vec(), 0)
}

pub fn parse_group_fs_download_url(raw: &[u8]) -> Result<String> {
    let oidb = decode_oidb_response(raw)?;
    let rsp = D6d6RspBody::decode(oidb.body.as_slice())?;
    let dl = rsp
        .download_file_rsp
        .ok_or_else(|| NtqqError::Other("missing DownloadFileRsp".to_string()))?;
    if dl.ret_code != 0 {
        return Err(NtqqError::Other(format!(
            "GroupFSDownload error ({}): {}",
            dl.ret_code, dl.ret_msg
        )));
    }
    Ok(format!(
        "https://{}/ftn_handler/{}/?fname=",
        dl.download_dns,
        hex::encode_upper(&dl.download_url)
    ))
}

pub fn build_highway_session_req(keystore: &BotKeystore) -> Vec<u8> {
    C501ReqBody {
        req: Some(SubCmd0x501ReqBody {
            uin: 0,
            idc_id: 0,
            appid: 16,
            login_sig_type: 0,
            login_sig_ticket: keystore.sigs.a2.clone(),
            request_flag: 3,
            service_types: vec![1, 5, 10, 21],
            bid: 2,
            term: 9,
            plat: 8,
            ver: "1.0.1".to_string(),
        }),
    }
    .encode_to_vec()
}

#[derive(Debug, Clone)]
pub struct HighwaySession {
    pub sig_session: Vec<u8>,
    pub endpoints: Vec<String>,
}

fn ipv4_le_to_str(ip: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        ip & 0xFF,
        (ip >> 8) & 0xFF,
        (ip >> 16) & 0xFF,
        (ip >> 24) & 0xFF
    )
}

pub fn parse_highway_session_rsp(uin: i64, raw: &[u8]) -> Result<HighwaySession> {
    let body = C501RspBody::decode(raw)?;
    let rsp = body
        .rsp
        .ok_or_else(|| NtqqError::Other("HttpConn.0x6ff_501 empty rsp".to_string()))?;

    let mut endpoints = Vec::new();
    for srv in rsp.addrs {
        if srv.service_type == 1 {
            for addr in srv.addrs {
                let ip_str = ipv4_le_to_str(addr.ip);
                endpoints.push(format!(
                    "http://{ip_str}:{}/cgi-bin/httpconn?htcmd=0x6FF0087&uin={uin}",
                    addr.port
                ));
            }
        }
    }

    Ok(HighwaySession {
        sig_session: rsp.sig_session,
        endpoints,
    })
}

pub struct HighwayUploadContext<'a> {
    pub http: &'a reqwest::Client,
    pub app_info: &'a BotAppInfo,
    pub keystore: &'a BotKeystore,
    pub hw_session: &'a HighwaySession,
}

pub async fn upload_chunks_to_highway(
    ctx: &HighwayUploadContext<'_>,
    endpoint: &str,
    (command_id, chunk_size): (u32, usize),
    ext_info: &[u8],
    file_bytes: &[u8],
) -> Result<()> {
    let HighwayUploadContext {
        http,
        app_info,
        keystore,
        hw_session,
    } = ctx;
    let chunk_size = chunk_size.max(64 * 1024);
    let file_md5 = md5_bytes(file_bytes).to_vec();
    let mut offset = 0usize;
    let mut seq = 1u32;

    while offset < file_bytes.len() {
        let end = (offset + chunk_size).min(file_bytes.len());
        let chunk = &file_bytes[offset..end];
        let chunk_md5 = md5_bytes(chunk).to_vec();

        let head = ReqDataHighwayHead {
            msg_base_head: Some(DataHighwayHead {
                version: 1,
                uin: keystore.uin.to_string(),
                command: "PicUp.DataUp".to_string(),
                seq,
                app_id: app_info.app_id as u32,
                data_flag: 16,
                command_id,
            }),
            msg_seg_head: Some(SegHead {
                filesize: file_bytes.len() as u64,
                data_offset: offset as u64,
                data_length: chunk.len() as u32,
                serviceticket: hw_session.sig_session.clone(),
                md5: chunk_md5,
                file_md5: file_md5.clone(),
            }),
            bytes_req_extend_info: ext_info.to_vec(),
            timestamp: 0,
            msg_login_sig_head: Some(LoginSigHead {
                uint32_login_sig_type: 8,
                bytes_login_sig: keystore.sigs.a2.clone(),
                app_id: app_info.app_id as u32,
            }),
        }
        .encode_to_vec();

        let mut frame = BinaryWriter::with_capacity(10 + head.len() + chunk.len());
        frame.write_u8(0x28);
        frame.write_u32(head.len() as u32);
        frame.write_u32(chunk.len() as u32);
        frame.write_bytes(&head);
        frame.write_bytes(chunk);
        frame.write_u8(0x29);

        let resp_bytes = http
            .post(endpoint)
            .body(frame.into_vec())
            .send()
            .await
            .map_err(|e| NtqqError::Other(format!("Highway HTTP error: {e}")))?
            .bytes()
            .await
            .map_err(|e| NtqqError::Other(format!("Highway read error: {e}")))?;

        if resp_bytes.len() >= 10 && resp_bytes[0] == 0x28 {
            let h_len =
                u32::from_be_bytes([resp_bytes[1], resp_bytes[2], resp_bytes[3], resp_bytes[4]])
                    as usize;
            if 9 + h_len <= resp_bytes.len() {
                let rsp_head = RespDataHighwayHead::decode(&resp_bytes[9..9 + h_len])?;
                if rsp_head.error_code != 0 {
                    return Err(NtqqError::Other(format!(
                        "Highway chunk rejected with error_code={}",
                        rsp_head.error_code
                    )));
                }
            }
        }

        offset = end;
        seq += 1;
    }

    Ok(())
}

pub async fn upload_ntv2_via_highway(
    http: &reqwest::Client,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
    hw_session: &HighwaySession,
    (command_id, chunk_size): (u32, usize),
    upload_oidb_raw: &[u8],
    file_bytes: &[u8],
) -> Result<Vec<u8>> {
    let oidb = decode_oidb_response(upload_oidb_raw)?;
    let resp = Ntv2RichMediaResp::decode(oidb.body.as_slice())?;
    let up = resp
        .upload
        .ok_or_else(|| NtqqError::Other("missing UploadResp in NTV2 upload".to_string()))?;
    let msg_info = up
        .msg_info
        .ok_or_else(|| NtqqError::Other("missing MsgInfo in NTV2 upload".to_string()))?;

    if let Some(u_key) = up.u_key.filter(|k| !k.is_empty()) {
        let endpoint = hw_session
            .endpoints
            .first()
            .cloned()
            .or_else(|| {
                up.ipv4s.first().map(|ep| {
                    let ip_str = ipv4_le_to_str(ep.out_ip);
                    format!(
                        "http://{ip_str}:{}/cgi-bin/httpconn?htcmd=0x6FF0087&uin={}",
                        ep.out_port, keystore.uin
                    )
                })
            })
            .ok_or_else(|| NtqqError::Other("no Highway upload endpoint available".to_string()))?;

        let file_uuid = msg_info
            .msg_info_body
            .first()
            .and_then(|b| b.index.as_ref())
            .map(|idx| idx.file_uuid.clone())
            .unwrap_or_default();

        let ext_info = Ntv2RichMediaHighwayExt {
            file_uuid,
            u_key,
            msg_info_body: msg_info.msg_info_body.clone(),
            block_size: chunk_size as u32,
            hash: Some(NtHighwayHash {
                file_sha1: vec![sha1_bytes(file_bytes).to_vec()],
            }),
        }
        .encode_to_vec();

        let hw_ctx = HighwayUploadContext {
            http,
            app_info,
            keystore,
            hw_session,
        };
        upload_chunks_to_highway(
            &hw_ctx,
            &endpoint,
            (command_id, chunk_size),
            &ext_info,
            file_bytes,
        )
        .await?;
    }

    Ok(msg_info.encode_to_vec())
}

// Group FS Upload (`0x6d6_0` -> Highway 71 -> `0x6d9_4`) & Private File Upload (`0xe37_1700` -> Highway 95 -> `Trans0x211`)

pub fn build_group_fs_upload_oidb(group_id: i64, file_name: &str, file_bytes: &[u8]) -> Vec<u8> {
    let req = D6d6ReqBody {
        upload_file_req: Some(UploadFileReqBody {
            group_code: group_id as u64,
            app_id: 7,
            bus_id: 102,
            entrance: 6,
            parent_folder_id: "/".to_string(),
            file_name: file_name.to_string(),
            local_path: format!("/{file_name}"),
            file_size: file_bytes.len() as u64,
            sha: sha1_bytes(file_bytes).to_vec(),
            sha3: tri_sha1(file_bytes).to_vec(),
            md5: md5_bytes(file_bytes).to_vec(),
        }),
        download_file_req: None,
    };
    encode_oidb_request(0x6d6, 0, req.encode_to_vec(), 0)
}

#[derive(Debug, Clone)]
pub struct GroupFsUploadTicket {
    pub file_exist: bool,
    pub file_id: String,
    pub file_key: Vec<u8>,
    pub check_key: Vec<u8>,
    pub upload_ip: String,
    pub upload_port: u32,
}

pub fn parse_group_fs_upload_oidb(raw: &[u8]) -> Result<GroupFsUploadTicket> {
    let oidb = decode_oidb_response(raw)?;
    let rsp = D6d6RspBody::decode(oidb.body.as_slice())?;
    let up = rsp
        .upload_file_rsp
        .ok_or_else(|| NtqqError::Other("missing UploadFileRsp in 0x6d6_0".to_string()))?;
    if up.ret_code != 0 {
        return Err(NtqqError::Other(format!(
            "GroupFSUpload 0x6d6_0 failed ({}): {}",
            up.ret_code, up.ret_msg
        )));
    }
    Ok(GroupFsUploadTicket {
        file_exist: up.file_exist,
        file_id: up.file_id,
        file_key: up.file_key,
        check_key: up.check_key,
        upload_ip: up.upload_ip,
        upload_port: up.upload_port,
    })
}

pub fn build_group_file_highway_ext(
    sender_uin: i64,
    group_id: i64,
    file_name: &str,
    file_bytes: &[u8],
    ticket: &GroupFsUploadTicket,
) -> Vec<u8> {
    FileUploadExt {
        unknown1: 100,
        unknown2: 1,
        entry: Some(FileUploadEntry {
            busi_buff: Some(ExcitingBusiInfo {
                bus_id: 0,
                sender_uin,
                receiver_uin: group_id,
                group_code: group_id,
            }),
            file_entry: Some(ExcitingFileEntry {
                file_size: file_bytes.len() as i64,
                md5: md5_bytes(file_bytes).to_vec(),
                check_key: ticket.file_key.clone(),
                md5_10m: md5_10m_bytes(file_bytes).to_vec(),
                sha3: Vec::new(),
                file_id: ticket.file_id.clone(),
                upload_key: ticket.check_key.clone(),
            }),
            client_info: Some(ExcitingClientInfo {
                client_type: 3,
                app_id: "100".to_string(),
                terminal_type: 3,
                client_ver: "1.1.1".to_string(),
                unknown: 4,
            }),
            file_name_info: Some(ExcitingFileNameInfo {
                file_name: file_name.to_string(),
            }),
            host: Some(ExcitingHostConfig {
                hosts: vec![ExcitingHostInfo {
                    url: Some(ExcitingUrlInfo {
                        unknown: 1,
                        host: ticket.upload_ip.clone(),
                    }),
                    port: ticket.upload_port,
                }],
            }),
        }),
        unknown200: 0,
    }
    .encode_to_vec()
}

pub fn build_group_file_send_oidb(group_id: i64, file_id: &str, random: u32) -> Vec<u8> {
    let req = D6d9ReqBody {
        feeds_info_req: Some(FeedsReqBody {
            group_code: group_id as u64,
            app_id: 2,
            feeds_info_list: vec![FeedsInfo {
                bus_id: 102,
                file_id: file_id.to_string(),
                msg_random: random,
                feed_flag: 1,
            }],
        }),
    };
    encode_oidb_request(0x6d9, 4, req.encode_to_vec(), 0)
}

pub fn parse_group_file_send_oidb(raw: &[u8]) -> Result<()> {
    let oidb = decode_oidb_response(raw)?;
    let rsp = D6d9RspBody::decode(oidb.body.as_slice())?;
    if let Some(feeds) = rsp.feeds_info_rsp
        && feeds.ret_code != 0
    {
        return Err(NtqqError::Other(format!(
            "GroupFileSend 0x6d9_4 failed ({}): {}",
            feeds.ret_code, feeds.ret_msg
        )));
    }
    Ok(())
}

pub fn build_offline_file_upload_oidb(
    sender_uid: &str,
    receiver_uid: &str,
    file_name: &str,
    file_bytes: &[u8],
) -> Vec<u8> {
    let req = OfflineFileUploadRequest {
        command: 1700,
        seq: 0,
        upload: Some(ApplyUploadReqV3 {
            sender_uid: sender_uid.to_string(),
            receiver_uid: receiver_uid.to_string(),
            file_size: file_bytes.len() as u32,
            file_name: file_name.to_string(),
            md5_10m_check_sum: md5_10m_bytes(file_bytes).to_vec(),
            sha1_check_sum: sha1_bytes(file_bytes).to_vec(),
            local_path: "/".to_string(),
            md5_check_sum: md5_bytes(file_bytes).to_vec(),
            sha3_check_sum: tri_sha1(file_bytes).to_vec(),
        }),
        business_id: 3,
        client_type: 1,
        flag_support_media_platform: 1,
    };
    encode_oidb_request(0xe37, 1700, req.encode_to_vec(), 0)
}

#[derive(Debug, Clone)]
pub struct OfflineFileUploadTicket {
    pub file_exist: bool,
    pub uuid: String,
    pub upload_key: Vec<u8>,
    pub file_id_crc: String,
    pub hosts: Vec<(String, u32)>,
}

pub fn parse_offline_file_upload_oidb(raw: &[u8]) -> Result<OfflineFileUploadTicket> {
    let oidb = decode_oidb_response(raw)?;
    let rsp = OfflineFileUploadResponse::decode(oidb.body.as_slice())?;
    let up = rsp
        .upload
        .ok_or_else(|| NtqqError::Other("missing ApplyUploadRespV3 in 0xe37_1700".to_string()))?;
    if up.ret_code != 0 {
        return Err(NtqqError::Other(format!(
            "OfflineFileUpload 0xe37_1700 failed ({}): {}",
            up.ret_code, up.ret_msg
        )));
    }
    let hosts = up
        .rtp_media_platform_upload_address
        .into_iter()
        .map(|a| {
            let ip = if a.out_ip != 0 { a.out_ip } else { a.inner_ip };
            let port = if a.out_port != 0 {
                a.out_port
            } else {
                a.inner_port
            };
            (ipv4_le_to_str(ip), port)
        })
        .collect();

    Ok(OfflineFileUploadTicket {
        file_exist: up.file_exist,
        uuid: up.uuid,
        upload_key: up.media_platform_upload_key,
        file_id_crc: up.file_id_crc,
        hosts,
    })
}

pub fn build_offline_file_highway_ext(
    sender_uin: i64,
    file_name: &str,
    file_bytes: &[u8],
    ticket: &OfflineFileUploadTicket,
) -> Vec<u8> {
    FileUploadExt {
        unknown1: 100,
        unknown2: 1,
        entry: Some(FileUploadEntry {
            busi_buff: Some(ExcitingBusiInfo {
                bus_id: 0,
                sender_uin,
                receiver_uin: 0,
                group_code: 0,
            }),
            file_entry: Some(ExcitingFileEntry {
                file_size: file_bytes.len() as i64,
                md5: md5_bytes(file_bytes).to_vec(),
                check_key: sha1_bytes(file_bytes).to_vec(),
                md5_10m: md5_10m_bytes(file_bytes).to_vec(),
                sha3: tri_sha1(file_bytes).to_vec(),
                file_id: ticket.uuid.clone(),
                upload_key: ticket.upload_key.clone(),
            }),
            client_info: Some(ExcitingClientInfo {
                client_type: 3,
                app_id: "100".to_string(),
                terminal_type: 3,
                client_ver: "1.1.1".to_string(),
                unknown: 4,
            }),
            file_name_info: Some(ExcitingFileNameInfo {
                file_name: file_name.to_string(),
            }),
            host: Some(ExcitingHostConfig {
                hosts: ticket
                    .hosts
                    .iter()
                    .map(|(host, port)| ExcitingHostInfo {
                        url: Some(ExcitingUrlInfo {
                            unknown: 1,
                            host: host.clone(),
                        }),
                        port: *port,
                    })
                    .collect(),
            }),
        }),
        unknown200: 1,
    }
    .encode_to_vec()
}

pub fn build_friend_file_send_msg(
    peer_uin: i64,
    peer_uid: &str,
    file_name: &str,
    file_bytes: &[u8],
    ticket: &OfflineFileUploadTicket,
) -> (Vec<u8>, u64, u32) {
    let mut rng = rand::thread_rng();
    let client_seq = rng.gen_range(10_000..99_999);
    let random: u32 = rand::random();
    let expire_time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as u32
        + 7 * 86_400;

    let extra = FileExtra {
        file: Some(NotOnlineFile {
            file_type: 0,
            file_uuid: ticket.uuid.clone(),
            file_md5: md5_10m_bytes(file_bytes).to_vec(),
            file_name: file_name.to_string(),
            file_size: file_bytes.len() as u64,
            sub_cmd: 1,
            danger_level: 0,
            expire_time,
            file_id_crc_media: ticket.file_id_crc.clone(),
        }),
    }
    .encode_to_vec();

    let req = PbSendMsgReq {
        routing_head: Some(SendRoutingHead {
            c2c: None,
            grp: None,
            trans_0x211: Some(SendTrans0x211 {
                to_uin: peer_uin,
                cc_cmd: 4,
                uid: peer_uid.to_string(),
            }),
        }),
        content_head: Some(SendContentHead {
            pkg_num: 1,
            pkg_index: 0,
            div_seq: 0,
            auto_reply: 0,
        }),
        message_body: Some(MessageBody {
            rich_text: None,
            msg_content: Some(extra),
            msg_encrypt_content: None,
        }),
        client_sequence: client_seq,
        random,
    };

    (req.encode_to_vec(), client_seq, random)
}
