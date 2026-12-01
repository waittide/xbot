use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use prost::Message;
use serde::{Deserialize, Serialize};

use super::vault::{BotInfo, BotKeystore};
use crate::app_info::{BotAppInfo, Protocols};
use crate::binary::{BinaryWriter, Prefix};
use crate::crypto::aes_gcm::{aes_gcm_decrypt, aes_gcm_encrypt};
use crate::crypto::hash::{md5_bytes, sha256_bytes};
use crate::crypto::tea::tea_encrypt;
use crate::error::{NtqqError, Result};
use crate::proto::login::{
    CurAppState, DeviceInfo, KeyExchangeRequest, KeyExchangeRequestBuf, KeyExchangeResponse,
    KeyExchangeResponseSecret, NT_LOGIN_ERROR_EXPIRE_TICKET, NT_LOGIN_ERROR_ILLEGAL_TICKET,
    NT_LOGIN_ERROR_KICKED_TICKET, NT_LOGIN_ERROR_NEW_DEVICE, NT_LOGIN_ERROR_PROOF_WATER,
    NT_LOGIN_ERROR_UNUSUAL_DEVICE, NormalConfig, NtLoginAccountInfo, NtLoginAppInfo,
    NtLoginClientInfo, NtLoginCommon, NtLoginCookie, NtLoginEasyLoginReqBody,
    NtLoginEasyLoginRspBody, NtLoginErrorInfo, NtLoginForwardRequest, NtLoginHead, NtLoginIframe,
    NtLoginPasswordLoginNewDeviceReqBody, NtLoginPasswordLoginNewDeviceRspBody,
    NtLoginPasswordLoginReqBody, NtLoginPasswordLoginRspBody, NtLoginSdkInfo, NtLoginTickets,
    NtLoginUserInfo, OnlineBusinessInfo, RegisterInfo, SilenceState, SsoC2cMsgCookie,
    SsoC2cSyncInfo, SsoHeartBeatRequest, SsoInfoSyncRequest, SsoSyncInfoResponse,
};

pub const NT_ECDH_SERVER_PUB_HEX: &str = "049D1423332735980EDABE7E9EA451B3395B6F35250DB8FC56F25889F628CBAE3E8E73077914071EEEBC108F4E0170057792BB17AA303AF652313D17C1AC815E79";
pub const NT_ECDH_VERIFY_HASH_KEY_HEX: &str =
    "E2733BF403149913CBF80C7A95168BD4CA6935EE53CD39764BEEBE2E007E3AEE";
pub const NEW_DEVICE_QR_BASE_URL: &str = "https://oidb.tim.qq.com/v3/oidbinterface/oidb_0xc9e_8";

#[derive(Debug, Clone)]
pub enum EasyLoginOutcome {
    Success,
    UnusualDevice,
    TicketInvalidated {
        code: u64,
        title: String,
        message: String,
    },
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
        dev_auth_token: String,
        uin_token: String,
    },
    UnusualDevice,
    Failed {
        code: u64,
        title: String,
        message: String,
    },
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

pub struct NewDeviceQrReq<'a> {
    pub base_url: Option<&'a str>,
    pub uin: i64,
    pub dev_auth_token: &'a str,
    pub uin_token: &'a str,
    pub dev_type: &'a str,
    pub dev_name: &'a str,
}

pub async fn fetch_new_device_qr(
    http: &reqwest::Client,
    spec: NewDeviceQrReq<'_>,
) -> Result<(String, String, String)> {
    let base = spec
        .base_url
        .filter(|s| !s.is_empty())
        .unwrap_or(NEW_DEVICE_QR_BASE_URL);
    let interface_url = format!(
        "{base}?uid={}&getqrcode=1&sdkappid=39998&actype=2",
        spec.uin
    );

    let req = NtNewDeviceQrCodeRequest {
        str_dev_auth_token: spec.dev_auth_token.to_string(),
        uint32_flag: 1,
        uint32_url_type: 0,
        str_uin_token: spec.uin_token.to_string(),
        str_dev_type: spec.dev_type.to_string(),
        str_dev_name: spec.dev_name.to_string(),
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

pub fn build_sso_heartbeat(protocol: Protocols) -> Vec<u8> {
    SsoHeartBeatRequest {
        typ: 1,
        silence_state: (!protocol.is_pc()).then_some(SilenceState { local_silence: 1 }),
    }
    .encode_to_vec()
}

impl BotKeystore {
    pub(crate) fn has_key_exchange(&self) -> bool {
        self.state.key_exchange_session.is_some()
    }

    pub(crate) fn build_key_exchange_request(&self) -> Result<Vec<u8>> {
        let svr_pub = hex::decode(NT_ECDH_SERVER_PUB_HEX)
            .map_err(|e| NtqqError::Crypto(format!("bad NT ECDH pub hex: {e}")))?;
        let verify_key = hex::decode(NT_ECDH_VERIFY_HASH_KEY_HEX)
            .map_err(|e| NtqqError::Crypto(format!("bad verify key hex: {e}")))?;

        let pub_key = self.state.prime256v1.pack_public(false);
        let share_key = self.state.prime256v1.key_exchange(&svr_pub, false)?;

        let buf = KeyExchangeRequestBuf {
            uin: self.uin.to_string(),
            guid: self.guid.clone(),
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

    pub(crate) fn parse_key_exchange_response(&mut self, raw: &[u8]) -> Result<()> {
        let resp = KeyExchangeResponse::decode(raw)?;
        let share_key = self
            .state
            .prime256v1
            .key_exchange(&resp.public_key, false)?;
        let plain = aes_gcm_decrypt(&resp.secret, &share_key)?;
        let secret = KeyExchangeResponseSecret::decode(plain.as_slice())?;
        self.state.key_exchange_session = Some((secret.session_ticket, secret.session_key));
        Ok(())
    }

    pub(crate) fn encode_nt_login_request(
        &self,
        protocol: Protocols,
        app_info: &BotAppInfo,
        body_bytes: Vec<u8>,
    ) -> Result<Vec<u8>> {
        let (ticket, session_key) = self
            .state
            .key_exchange_session
            .as_ref()
            .ok_or_else(|| NtqqError::Auth("missing ECDH key_exchange_session".to_string()))?;

        let common = NtLoginCommon {
            head: Some(NtLoginHead {
                user_info: Some(NtLoginUserInfo {
                    account: self.uin.to_string(),
                    country_code: 0,
                }),
                client_info: Some(NtLoginClientInfo {
                    device_type: app_info.os.clone(),
                    device_name: self.device_name.clone(),
                    platform: protocol.nt_login_platform(),
                    guid: self.guid.clone(),
                }),
                app_info: Some(NtLoginAppInfo {
                    version: app_info.kernel.clone(),
                    app_id: app_info.app_id,
                    app_name: app_info.package_name.clone(),
                    qua: app_info.qua.clone(),
                }),
                error_info: None,
                cookie: Some(NtLoginCookie {
                    cookie_content: self.state.cookie.clone().unwrap_or_default(),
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

    pub(crate) fn decode_nt_login_response(
        &mut self,
        raw: &[u8],
    ) -> Result<(Option<NtLoginErrorInfo>, Vec<u8>)> {
        let (_, session_key) = self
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
                self.state.cookie = Some(cookie.cookie_content);
            }
            if let Some(err) = head.error_info
                && err.err_code != 0
            {
                err_info = Some(err);
            }
        }

        Ok((err_info, common.body))
    }

    pub(crate) fn save_nt_login_tickets(
        &mut self,
        tickets: Option<NtLoginTickets>,
        account: Option<NtLoginAccountInfo>,
    ) -> Result<()> {
        let tickets = tickets
            .ok_or_else(|| NtqqError::Auth("NTLogin response missing tickets".to_string()))?;

        if !tickets.a1.is_empty() {
            self.sigs.a1 = tickets.a1;
        }
        if !tickets.a2.is_empty() {
            self.sigs.a2 = tickets.a2;
        }
        if !tickets.d2.is_empty() {
            self.sigs.d2 = tickets.d2;
        }
        if !tickets.d2_key.is_empty() {
            self.sigs.d2_key = tickets.d2_key;
        }
        if !tickets.nopicsig.is_empty() {
            self.sigs.no_pic_sig = tickets.nopicsig;
        }
        if !tickets.a1_key.is_empty() {
            self.sigs.a1_key = tickets.a1_key;
        }
        if !tickets.a2_key.is_empty() {
            self.sigs.a2_key = tickets.a2_key;
        }
        if let Some(st) = tickets.st_info {
            if !st.st.is_empty() {
                self.sigs.st = st.st;
            }
            if !st.gtkey_st.is_empty() {
                self.sigs.st_key = st.gtkey_st;
            }
        }
        self.touch_credentials_updated_at();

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
                self.uin = acc.uin as i64;
            }
            if !acc.uid.is_empty() {
                self.uid = acc.uid;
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
            self.info = Some(BotInfo {
                age,
                gender,
                name: nick,
            });
        }

        Ok(())
    }

    pub(crate) fn build_easy_login_request(
        &self,
        protocol: Protocols,
        app_info: &BotAppInfo,
    ) -> Result<Vec<u8>> {
        if self.sigs.a1.is_empty() {
            return Err(NtqqError::Auth("A1 ticket is empty".to_string()));
        }
        let req_body = NtLoginEasyLoginReqBody {
            a1: self.sigs.a1.clone(),
        }
        .encode_to_vec();
        self.encode_nt_login_request(protocol, app_info, req_body)
    }

    pub(crate) fn parse_easy_login_response(&mut self, raw: &[u8]) -> Result<EasyLoginOutcome> {
        let (err_info, body) = self.decode_nt_login_response(raw)?;
        let rsp = NtLoginEasyLoginRspBody::decode(body.as_slice())?;

        if let Some(err) = err_info {
            if err.err_code == NT_LOGIN_ERROR_UNUSUAL_DEVICE && rsp.sec_protect.is_some() {
                return Ok(EasyLoginOutcome::UnusualDevice);
            }
            if matches!(
                err.err_code,
                NT_LOGIN_ERROR_EXPIRE_TICKET
                    | NT_LOGIN_ERROR_KICKED_TICKET
                    | NT_LOGIN_ERROR_ILLEGAL_TICKET
            ) {
                return Ok(EasyLoginOutcome::TicketInvalidated {
                    code: err.err_code,
                    title: err.tips_title,
                    message: err.tips_content,
                });
            }
            return Err(NtqqError::Auth(format!(
                "EasyLogin error ({}): {} - {}",
                err.err_code, err.tips_title, err.tips_content
            )));
        }

        self.save_nt_login_tickets(rsp.tickets, None)?;
        Ok(EasyLoginOutcome::Success)
    }

    pub(crate) fn generate_client_a1(
        &self,
        password_md5: &[u8; 16],
        app_info: &BotAppInfo,
    ) -> Result<Vec<u8>> {
        let mut key_writer = BinaryWriter::with_capacity(24);
        key_writer.write_bytes(password_md5);
        key_writer.write_i32(0);
        key_writer.write_u32(self.uin as u32);
        let key = md5_bytes(key_writer.as_slice());

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i32;

        let mut tgtgt_key = [0u8; 16];
        let tk_len = self.sigs.tgtgt_key.len().min(16);
        tgtgt_key[..tk_len].copy_from_slice(&self.sigs.tgtgt_key[..tk_len]);

        let mut guid = [0u8; 16];
        let g_len = self.guid.len().min(16);
        guid[..g_len].copy_from_slice(&self.guid[..g_len]);

        let mut plain = BinaryWriter::with_capacity(112);
        plain.write_i16(4);
        plain.write_i32(rand::random());
        plain.write_i32(0);
        plain.write_i32(app_info.app_id);
        plain.write_i32(8001);
        plain.write_i64(self.uin);
        plain.write_i32(now_secs);
        plain.write_i32(0);
        plain.write_u8(1);
        plain.write_bytes(password_md5);
        plain.write_bytes(&tgtgt_key);
        plain.write_i32(0);
        plain.write_u8(1);
        plain.write_bytes(&guid);
        plain.write_i32(1);
        plain.write_i32(1);
        plain.write_str_with_prefix(&self.uin.to_string(), Prefix::U16Len);

        tea_encrypt(plain.as_slice(), &key)
    }

    pub(crate) fn build_password_login_request(
        &self,
        protocol: Protocols,
        app_info: &BotAppInfo,
        password_md5: &[u8; 16],
        captcha: Option<&CaptchaTicket>,
    ) -> Result<Vec<u8>> {
        let a1 = self.generate_client_a1(password_md5, app_info)?;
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

        self.encode_nt_login_request(protocol, app_info, req_body)
    }

    pub(crate) fn parse_password_login_response(&mut self, raw: &[u8]) -> Result<NtLoginOutcome> {
        let (err_info, body) = self.decode_nt_login_response(raw)?;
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
                        dev_auth_token,
                        uin_token,
                    });
                }
                NT_LOGIN_ERROR_UNUSUAL_DEVICE => {
                    return Ok(NtLoginOutcome::UnusualDevice);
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

        self.save_nt_login_tickets(rsp.tickets, rsp.account)?;
        Ok(NtLoginOutcome::Success)
    }

    pub(crate) fn build_new_device_login_request(
        &self,
        protocol: Protocols,
        app_info: &BotAppInfo,
        succ_sig: &[u8],
    ) -> Result<Vec<u8>> {
        let req_body = NtLoginPasswordLoginNewDeviceReqBody {
            new_device_check_succeed_sig: succ_sig.to_vec(),
        }
        .encode_to_vec();
        self.encode_nt_login_request(protocol, app_info, req_body)
    }

    pub(crate) fn parse_new_device_login_response(&mut self, raw: &[u8]) -> Result<NtLoginOutcome> {
        let (err_info, body) = self.decode_nt_login_response(raw)?;
        let rsp = NtLoginPasswordLoginNewDeviceRspBody::decode(body.as_slice())?;

        if let Some(err) = err_info {
            return Ok(NtLoginOutcome::Failed {
                code: err.err_code,
                title: err.tips_title,
                message: err.tips_content,
            });
        }

        self.save_nt_login_tickets(rsp.tickets, rsp.account)?;
        Ok(NtLoginOutcome::Success)
    }

    pub(crate) fn build_sso_info_sync(
        &self,
        protocol: Protocols,
        app_info: &BotAppInfo,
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
                guid: hex::encode_upper(&self.guid),
                kick_pc: 0,
                build_ver: app_info.current_version.clone(),
                is_first_register_proxy_online: if is_pc { 1 } else { 0 },
                locale_id: 2052,
                device_info: Some(DeviceInfo {
                    dev_name: self.device_name.clone(),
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
}
