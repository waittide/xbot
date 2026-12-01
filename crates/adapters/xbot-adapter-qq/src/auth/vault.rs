use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use rand::RngCore;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::crypto::ecdh::{EcdhProvider, EllipticCurve};
use crate::crypto::hash::gtk_csrf;
use crate::error::{NtqqError, Result};

mod hex_bytes {
    use super::*;

    pub fn serialize<S: Serializer>(
        bytes: &[u8],
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Vec<u8>, D::Error> {
        let s = String::deserialize(deserializer)?;
        if s.is_empty() {
            return Ok(Vec::new());
        }
        hex::decode(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct BotInfo {
    pub age: u8,
    pub gender: u8,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct WLoginSigs {
    #[serde(with = "hex_bytes", default)]
    pub a2: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub a2_key: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub d2: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub d2_key: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub a1: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub a1_key: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub no_pic_sig: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub tgtgt_key: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub ksid: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub super_key: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub st_key: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub st_web: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub st: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub wt_session_ticket: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub wt_session_ticket_key: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub random_key: Vec<u8>,
    #[serde(with = "hex_bytes", default)]
    pub skey: Vec<u8>,
    #[serde(default)]
    pub pskey: HashMap<String, String>,
}

impl Default for WLoginSigs {
    fn default() -> Self {
        let mut rng = rand::thread_rng();
        let mut tgtgt_key = vec![0u8; 16];
        let mut random_key = vec![0u8; 16];
        rng.fill_bytes(&mut tgtgt_key);
        rng.fill_bytes(&mut random_key);
        Self {
            a2: Vec::new(),
            a2_key: vec![0u8; 16],
            d2: Vec::new(),
            d2_key: vec![0u8; 16],
            a1: Vec::new(),
            a1_key: vec![0u8; 16],
            no_pic_sig: Vec::new(),
            tgtgt_key,
            ksid: Vec::new(),
            super_key: Vec::new(),
            st_key: Vec::new(),
            st_web: Vec::new(),
            st: Vec::new(),
            wt_session_ticket: Vec::new(),
            wt_session_ticket_key: Vec::new(),
            random_key,
            skey: Vec::new(),
            pskey: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct HandshakeState {
    pub prime256v1: EcdhProvider,
    pub secp192k1: EcdhProvider,
    pub qr_sig: Option<Vec<u8>>,
    pub cookie: Option<String>,
    pub key_exchange_session: Option<(Vec<u8>, Vec<u8>)>,
}

impl Default for HandshakeState {
    fn default() -> Self {
        Self {
            prime256v1: EcdhProvider::new(EllipticCurve::prime256v1()),
            secp192k1: EcdhProvider::new(EllipticCurve::secp192k1()),
            qr_sig: None,
            cookie: None,
            key_exchange_session: None,
        }
    }
}

/// Persisted NTQQ session vault (`<data_dir>/<bot_id>/keystore.json`).
/// Never stores plaintext passwords on disk or in memory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotKeystore {
    pub(crate) uin: i64,
    #[serde(default)]
    pub(crate) uid: String,
    #[serde(default)]
    pub(crate) info: Option<BotInfo>,
    #[serde(with = "hex_bytes", default)]
    pub(crate) guid: Vec<u8>,
    #[serde(default)]
    pub(crate) android_id: String,
    #[serde(default)]
    pub(crate) qimei: String,
    #[serde(default)]
    pub(crate) device_name: String,
    #[serde(default)]
    pub(crate) sigs: WLoginSigs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) credentials_updated_at: Option<i64>,
    #[serde(skip, default)]
    pub(crate) state: HandshakeState,
}

impl Default for BotKeystore {
    fn default() -> Self {
        Self::new_random()
    }
}

impl BotKeystore {
    pub(crate) fn new_random() -> Self {
        let mut rng = rand::thread_rng();
        let mut guid = vec![0u8; 16];
        let mut android_bytes = [0u8; 8];
        rng.fill_bytes(&mut guid);
        rng.fill_bytes(&mut android_bytes);
        let suffix = rng.next_u32() & 0x00FF_FFFF;

        Self {
            uin: 0,
            uid: String::new(),
            info: None,
            guid,
            android_id: hex::encode_upper(android_bytes),
            qimei: String::new(),
            device_name: format!("XBot-Linux-{suffix:06X}"),
            sigs: WLoginSigs::default(),
            credentials_updated_at: None,
            state: HandshakeState::default(),
        }
    }

    pub(crate) fn with_device_name(device_name: Option<&str>) -> Self {
        let mut ks = Self::new_random();
        if let Some(name) = device_name.map(str::trim).filter(|s| !s.is_empty()) {
            ks.device_name = name.to_string();
        }
        ks
    }

    pub(crate) fn keystore_path(data_dir: &Path, bot_id: i64) -> PathBuf {
        data_dir.join(bot_id.to_string()).join("keystore.json")
    }

    pub(crate) fn load_from_dir(data_dir: &Path, bot_id: i64) -> Result<Option<Self>> {
        let path = Self::keystore_path(data_dir, bot_id);
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path)?;
        let mut ks: Self = serde_json::from_str(&raw)
            .map_err(|e| NtqqError::Other(format!("failed to parse {}: {e}", path.display())))?;
        if ks.guid.len() != 16 {
            let mut guid = vec![0u8; 16];
            rand::thread_rng().fill_bytes(&mut guid);
            ks.guid = guid;
        }
        if ks.sigs.tgtgt_key.len() != 16 {
            let mut tgtgt = vec![0u8; 16];
            rand::thread_rng().fill_bytes(&mut tgtgt);
            ks.sigs.tgtgt_key = tgtgt;
        }
        if ks.sigs.random_key.len() != 16 {
            let mut rk = vec![0u8; 16];
            rand::thread_rng().fill_bytes(&mut rk);
            ks.sigs.random_key = rk;
        }
        Ok(Some(ks))
    }

    pub(crate) fn clear_session(&mut self) {
        self.sigs = WLoginSigs::default();
        self.credentials_updated_at = None;
        self.state = HandshakeState::default();
    }

    pub(crate) fn touch_credentials_updated_at(&mut self) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        self.credentials_updated_at = Some(now);
    }

    pub(crate) fn has_d2_session(&self) -> bool {
        !self.sigs.d2.is_empty() && !self.sigs.a2.is_empty() && self.uin > 0
    }

    pub(crate) fn has_easy_login_token(&self) -> bool {
        !self.sigs.a1.is_empty() && self.uin > 0
    }

    pub(crate) fn build_web_credentials(&self) -> HashMap<String, String> {
        let uin = self.uin;
        let skey = String::from_utf8_lossy(&self.sigs.skey).into_owned();
        let pskey = self
            .sigs
            .pskey
            .get("qun.qq.com")
            .or_else(|| self.sigs.pskey.values().next())
            .cloned()
            .unwrap_or_default();
        let bkn = gtk_csrf(&skey);
        let cookies = if pskey.is_empty() {
            format!("uin=o{uin}; skey={skey}")
        } else {
            format!("uin=o{uin}; skey={skey}; p_uin=o{uin}; p_skey={pskey}")
        };

        let mut map = HashMap::with_capacity(2);
        map.insert("cookies".to_string(), cookies);
        map.insert("csrf_token".to_string(), bkn.to_string());
        map
    }
}
