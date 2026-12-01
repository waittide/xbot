pub(crate) mod nt_login;
pub(crate) mod sign;
pub(crate) mod vault;
pub(crate) mod wtlogin;

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;

use crate::app_info::{BotAppInfo, Protocols};
use crate::error::{NtqqError, Result};
use crate::frame::{
    EncryptType, FrameMeta, Proto12Spec, SsoPacket, pack_proto12, pack_proto13, unpack_frame,
};

pub use nt_login::{
    CaptchaTicket, EasyLoginOutcome, NewDevicePollHttpState, NewDeviceQrReq, NtLoginOutcome,
    build_sso_heartbeat, fetch_new_device_qr, parse_sso_info_sync, poll_new_device_qr_http,
};
pub use sign::{
    BotSignProvider, DEFAULT_LOCAL_SIGN_URL, DefaultSignProvider, GlobalSignConfig,
    ResolvedSignEndpoint, SIGN_TOKEN_ENV, SIGN_URL_ENV, SharedGlobalSignConfig, SignRequestContext,
    SignSource, resolve_global_sign_endpoint, resolve_sign_endpoint,
};
pub use vault::BotKeystore;
pub use wtlogin::{QrCodeFetchResult, QrCodeQueryResult, QrCodeState, render_qr_svg};

pub enum KeystoreInit<'a> {
    Qr {
        data_dir: &'a Path,
        bot_id: Option<i64>,
        device_name: &'a str,
    },
    Password {
        data_dir: &'a Path,
        uin: i64,
        device_name: &'a str,
    },
    Connect {
        data_dir: &'a Path,
        bot_id: i64,
        device_name: &'a str,
    },
}

pub enum AuthEncode<'a> {
    KeyExchange,
    QrFetch,
    QrPoll,
    QrLogin0810,
    EasyLogin,
    PasswordLogin {
        password_md5: &'a [u8; 16],
        captcha: Option<&'a CaptchaTicket>,
    },
    NewDeviceLogin {
        succ_sig: &'a [u8],
    },
    InfoSync,
    Unregister,
}

#[derive(Debug, Clone, Copy)]
pub enum AuthDecode {
    KeyExchange,
    QrFetch,
    QrPoll,
    QrLogin0810,
    EasyLogin,
    PasswordLogin,
    NewDeviceLogin,
}

pub enum AuthDecoded {
    Unit,
    QrFetch(QrCodeFetchResult),
    QrPoll(QrCodeQueryResult),
    Easy(EasyLoginOutcome),
    NtLogin(NtLoginOutcome),
}

pub enum OutboundFrame<'a> {
    Proto12(Proto12Spec<'a>),
    Alive { seq: i32 },
}

pub struct VaultSnapshot {
    pub uin: i64,
    pub uid: String,
    pub nickname: Option<String>,
    pub guid: Vec<u8>,
    pub a2: Vec<u8>,
    pub has_d2: bool,
    pub has_a1: bool,
    pub has_kx: bool,
    pub credentials: HashMap<String, String>,
}

impl BotKeystore {
    pub fn open(init: KeystoreInit<'_>) -> Result<Self> {
        match init {
            KeystoreInit::Qr {
                data_dir,
                bot_id,
                device_name,
            } => {
                let mut ks = if let Some(bid) = bot_id.filter(|&id| id > 0) {
                    Self::load_from_dir(data_dir, bid)
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| Self::with_device_name(Some(device_name)))
                } else {
                    Self::with_device_name(Some(device_name))
                };
                if !device_name.trim().is_empty() {
                    ks.device_name = device_name.trim().to_string();
                }
                ks.clear_session();
                ks.uin = 0;
                Ok(ks)
            }
            KeystoreInit::Password {
                data_dir,
                uin,
                device_name,
            } => {
                let mut ks = Self::load_from_dir(data_dir, uin)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| Self::with_device_name(Some(device_name)));
                ks.uin = uin;
                if !device_name.trim().is_empty() {
                    ks.device_name = device_name.trim().to_string();
                }
                Ok(ks)
            }
            KeystoreInit::Connect {
                data_dir,
                bot_id,
                device_name,
            } => {
                let Some(mut ks) = Self::load_from_dir(data_dir, bot_id)? else {
                    return Err(NtqqError::Auth(format!(
                        "未找到 QQ 实例 #{bot_id} 的本地会话凭据 (keystore.json)，请在控制台使用扫码或密码完成登录验证"
                    )));
                };
                if ks.uin <= 0 {
                    ks.uin = bot_id;
                }
                if ks.device_name.trim().is_empty() && !device_name.trim().is_empty() {
                    ks.device_name = device_name.trim().to_string();
                }
                Ok(ks)
            }
        }
    }

    pub fn save(&self, data_dir: &Path, target_id: Option<i64>) -> Result<()> {
        let bot_id = target_id.unwrap_or(self.uin);
        let path = Self::keystore_path(data_dir, bot_id);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = serde_json::to_vec_pretty(self)
            .map_err(|e| NtqqError::Other(format!("failed to serialize keystore: {e}")))?;

        let tmp_name = format!("keystore.json.tmp.{}", rand::random::<u64>());
        let tmp_path = path.with_file_name(tmp_name);

        {
            let mut file = fs::File::create(&tmp_path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
            }
            file.write_all(&serialized)?;
            file.sync_all()?;
        }

        if let Err(e) = fs::rename(&tmp_path, &path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(NtqqError::Io(e));
        }
        Ok(())
    }

    pub fn encode_auth(
        &self,
        protocol: Protocols,
        app_info: &BotAppInfo,
        step: AuthEncode<'_>,
    ) -> Result<Vec<u8>> {
        match step {
            AuthEncode::KeyExchange => self.build_key_exchange_request(),
            AuthEncode::QrFetch => self.build_trans_emp_31(app_info, None),
            AuthEncode::QrPoll => self.build_trans_emp_12(app_info),
            AuthEncode::QrLogin0810 => self.build_wtlogin_0810_qrcode(app_info),
            AuthEncode::EasyLogin => self.build_easy_login_request(protocol, app_info),
            AuthEncode::PasswordLogin {
                password_md5,
                captcha,
            } => self.build_password_login_request(protocol, app_info, password_md5, captcha),
            AuthEncode::NewDeviceLogin { succ_sig } => {
                self.build_new_device_login_request(protocol, app_info, succ_sig)
            }
            AuthEncode::InfoSync => Ok(self.build_sso_info_sync(protocol, app_info)),
            AuthEncode::Unregister => Ok(self.build_unregister(app_info)),
        }
    }

    pub fn decode_auth(&mut self, step: AuthDecode, raw: &[u8]) -> Result<AuthDecoded> {
        match step {
            AuthDecode::KeyExchange => {
                self.parse_key_exchange_response(raw)?;
                Ok(AuthDecoded::Unit)
            }
            AuthDecode::QrFetch => Ok(AuthDecoded::QrFetch(self.parse_trans_emp_31(raw)?)),
            AuthDecode::QrPoll => Ok(AuthDecoded::QrPoll(self.parse_trans_emp_12(raw)?)),
            AuthDecode::QrLogin0810 => {
                self.parse_wtlogin_0810(raw)?;
                Ok(AuthDecoded::Unit)
            }
            AuthDecode::EasyLogin => Ok(AuthDecoded::Easy(self.parse_easy_login_response(raw)?)),
            AuthDecode::PasswordLogin => Ok(AuthDecoded::NtLogin(
                self.parse_password_login_response(raw)?,
            )),
            AuthDecode::NewDeviceLogin => Ok(AuthDecoded::NtLogin(
                self.parse_new_device_login_response(raw)?,
            )),
        }
    }

    pub fn seal_outbound(&self, protocol: Protocols, frame: OutboundFrame<'_>) -> Result<Vec<u8>> {
        let meta = FrameMeta {
            protocol,
            uin: self.uin,
            uid: &self.uid,
            qimei: &self.qimei,
            guid: &self.guid,
            a2: &self.sigs.a2,
            d2: &self.sigs.d2,
            d2_key: &self.sigs.d2_key,
        };
        match frame {
            OutboundFrame::Proto12(spec) => pack_proto12(&meta, spec),
            OutboundFrame::Alive { seq } => pack_proto13(
                &meta,
                seq,
                "Heartbeat.Alive",
                &[0x00, 0x00, 0x00, 0x04],
                EncryptType::NoEncrypt,
            ),
        }
    }

    pub fn unpack_inbound(&self, raw: &[u8]) -> Result<SsoPacket> {
        unpack_frame(raw, &self.sigs.d2_key)
    }

    pub fn snapshot(&self) -> VaultSnapshot {
        let nickname = self
            .info
            .as_ref()
            .map(|i| i.name.trim().to_string())
            .filter(|s| !s.is_empty());
        VaultSnapshot {
            uin: self.uin,
            uid: self.uid.clone(),
            nickname,
            guid: self.guid.clone(),
            a2: self.sigs.a2.clone(),
            has_d2: self.has_d2_session(),
            has_a1: self.has_easy_login_token(),
            has_kx: self.has_key_exchange(),
            credentials: self.build_web_credentials(),
        }
    }
}
