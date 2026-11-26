use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use rand::RngCore;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::crypto::ecdh::{EcdhProvider, EllipticCurve};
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
pub struct BotInfo {
    pub age: u8,
    pub gender: u8,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WLoginSigs {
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
pub struct EphemeralSessionState {
    pub prime256v1: EcdhProvider,
    pub secp192k1: EcdhProvider,
    pub qr_sig: Option<Vec<u8>>,
    pub tlv104: Option<Vec<u8>>,
    pub tlv174: Option<Vec<u8>>,
    pub tlv547: Option<Vec<u8>>,
    pub cookie: Option<String>,
    pub key_exchange_session: Option<(Vec<u8>, Vec<u8>)>,
}

impl Default for EphemeralSessionState {
    fn default() -> Self {
        Self {
            prime256v1: EcdhProvider::new(EllipticCurve::prime256v1()),
            secp192k1: EcdhProvider::new(EllipticCurve::secp192k1()),
            qr_sig: None,
            tlv104: None,
            tlv174: None,
            tlv547: None,
            cookie: None,
            key_exchange_session: None,
        }
    }
}

/// Persisted NTQQ session keystore (`<data_dir>/<bot_id>/keystore.json`).
/// Never stores plaintext passwords on disk or in memory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotKeystore {
    pub uin: i64,
    #[serde(default)]
    pub uid: String,
    #[serde(default)]
    pub info: Option<BotInfo>,
    #[serde(with = "hex_bytes", default)]
    pub guid: Vec<u8>,
    #[serde(default)]
    pub android_id: String,
    #[serde(default)]
    pub qimei: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub sigs: WLoginSigs,
    #[serde(skip, default)]
    pub state: EphemeralSessionState,
}

impl BotKeystore {
    pub fn new_random() -> Self {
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
            state: EphemeralSessionState::default(),
        }
    }

    pub fn with_device_name(device_name: Option<&str>) -> Self {
        let mut ks = Self::new_random();
        if let Some(name) = device_name.map(str::trim).filter(|s| !s.is_empty()) {
            ks.device_name = name.to_string();
        }
        ks
    }

    pub fn keystore_path(data_dir: &Path, bot_id: i64) -> PathBuf {
        data_dir.join(bot_id.to_string()).join("keystore.json")
    }

    pub fn load_from_dir(data_dir: &Path, bot_id: i64) -> Result<Option<Self>> {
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

    /// Atomically persists `BotKeystore` to `<data_dir>/<bot_id>/keystore.json`.
    pub fn save_to_dir(&self, data_dir: &Path, bot_id: i64) -> Result<()> {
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

    pub fn has_d2_session(&self) -> bool {
        !self.sigs.d2.is_empty() && !self.sigs.a2.is_empty() && self.uin > 0
    }

    pub fn has_easy_login_token(&self) -> bool {
        !self.sigs.a1.is_empty() && self.uin > 0
    }

    pub fn clear_session(&mut self) {
        self.sigs = WLoginSigs::default();
        self.state = EphemeralSessionState::default();
    }
}

impl Default for BotKeystore {
    fn default() -> Self {
        Self::new_random()
    }
}
