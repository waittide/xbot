use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use hmac::{Hmac, Mac};
use rand::RngCore;
use scrypt::{Params, scrypt};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use subtle::ConstantTimeEq;

type HmacSha1 = Hmac<Sha1>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiAppearance {
    pub mode: String,
    pub accent: String,
    pub pure_black: bool,
    pub sidebar_pinned: bool,
}

impl Default for UiAppearance {
    fn default() -> Self {
        Self {
            mode: "system".to_string(),
            accent: "#8561bd".to_string(),
            pure_black: false,
            sidebar_pinned: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalGatewayConfig {
    pub sign_url: String,
    pub music_sign_url: String,
    pub video_upload_concurrency: usize,
}

impl Default for GlobalGatewayConfig {
    fn default() -> Self {
        Self {
            sign_url: "https://sign.lagrangecore.org/api/sign/46494".to_string(),
            music_sign_url: String::new(),
            video_upload_concurrency: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedWebUiConfig {
    pub password_salt_hex: String,
    pub password_hash_hex: String,
    pub must_change_password: bool,
    pub totp_enabled: bool,
    pub totp_secret_hex: String,
    #[serde(default)]
    pub recovery_codes: Vec<String>,
    #[serde(default)]
    pub appearance: UiAppearance,
    #[serde(default)]
    pub global_config: GlobalGatewayConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasswordRuleCheck {
    pub id: &'static str,
    pub label: &'static str,
    pub passed: bool,
}

pub struct AuthService {
    config_path: PathBuf,
    persisted: Mutex<PersistedWebUiConfig>,
    sessions: DashMap<String, Instant>,
    pending_totp_secret: Mutex<Option<Vec<u8>>>,
    failed_attempts: DashMap<String, (u32, Instant)>,
}

fn hash_password_scrypt(password: &str, salt: &[u8]) -> Result<Vec<u8>, String> {
    let params = Params::new(14, 8, 1, 32).map_err(|e| format!("scrypt params: {e}"))?;
    let mut out = vec![0u8; 32];
    scrypt(password.as_bytes(), salt, &params, &mut out).map_err(|e| format!("scrypt: {e}"))?;
    Ok(out)
}

fn generate_hex_token(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

fn base32_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut buffer = 0u32;
    let mut bits_left = 0;
    for &b in bytes {
        buffer = (buffer << 8) | (b as u32);
        bits_left += 8;
        while bits_left >= 5 {
            bits_left -= 5;
            out.push(ALPHABET[((buffer >> bits_left) & 0x1F) as usize] as char);
        }
    }
    if bits_left > 0 {
        out.push(ALPHABET[((buffer << (5 - bits_left)) & 0x1F) as usize] as char);
    }
    out
}

fn verify_totp_code(secret: &[u8], code: &str) -> bool {
    let Ok(expected_num) = code.trim().parse::<u32>() else {
        return false;
    };
    let now_step = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 30;

    for offset in [-1i64, 0, 1] {
        let step = (now_step as i64 + offset) as u64;
        let mut mac = HmacSha1::new_from_slice(secret).expect("HMAC key");
        mac.update(&step.to_be_bytes());
        let hash = mac.finalize().into_bytes();
        let idx = (hash[19] & 0x0F) as usize;
        let bin_code = ((hash[idx] as u32 & 0x7F) << 24)
            | ((hash[idx + 1] as u32) << 16)
            | ((hash[idx + 2] as u32) << 8)
            | (hash[idx + 3] as u32);
        if bin_code % 1_000_000 == expected_num {
            return true;
        }
    }
    false
}

pub fn check_password_strength(pwd: &str) -> (bool, Vec<PasswordRuleCheck>) {
    let rules = vec![
        PasswordRuleCheck {
            id: "length",
            label: "长度至少 10 个字符",
            passed: pwd.chars().count() >= 10,
        },
        PasswordRuleCheck {
            id: "lower",
            label: "包含小写字母",
            passed: pwd.chars().any(|c| c.is_ascii_lowercase()),
        },
        PasswordRuleCheck {
            id: "upper",
            label: "包含大写字母",
            passed: pwd.chars().any(|c| c.is_ascii_uppercase()),
        },
        PasswordRuleCheck {
            id: "special",
            label: "包含数字或特殊字符",
            passed: pwd
                .chars()
                .any(|c| c.is_ascii_digit() || c.is_ascii_punctuation()),
        },
        PasswordRuleCheck {
            id: "no_space",
            label: "不包含空白字符",
            passed: !pwd.chars().any(|c| c.is_whitespace()),
        },
    ];
    let all_ok = rules.iter().all(|r| r.passed);
    (all_ok, rules)
}

#[derive(Debug)]
pub enum LoginOutcome {
    Success {
        token: String,
        must_change_password: bool,
    },
    NeedsTotp,
    RateLimited,
    InvalidCredentials(&'static str),
}

impl AuthService {
    pub fn load_or_init(config_dir: &Path) -> Result<(Self, Option<String>), String> {
        fs::create_dir_all(config_dir)
            .map_err(|e| format!("failed to create {}: {e}", config_dir.display()))?;
        let config_path = config_dir.join("webui.json");

        if config_path.exists()
            && let Ok(raw) = fs::read_to_string(&config_path)
            && let Ok(cfg) = serde_json::from_str::<PersistedWebUiConfig>(&raw)
        {
            return Ok((
                Self {
                    config_path,
                    persisted: Mutex::new(cfg),
                    sessions: DashMap::new(),
                    pending_totp_secret: Mutex::new(None),
                    failed_attempts: DashMap::new(),
                },
                None,
            ));
        }

        let bootstrap_pwd = std::env::var("NTQQ_WEBUI_PASSWORD")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| generate_hex_token(8));
        let mut salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut salt);
        let hash = hash_password_scrypt(&bootstrap_pwd, &salt)?;

        let cfg = PersistedWebUiConfig {
            password_salt_hex: hex::encode(salt),
            password_hash_hex: hex::encode(hash),
            must_change_password: true,
            totp_enabled: false,
            totp_secret_hex: String::new(),
            recovery_codes: Vec::new(),
            appearance: UiAppearance::default(),
            global_config: GlobalGatewayConfig::default(),
        };
        let json_str = serde_json::to_string_pretty(&cfg).unwrap_or_default();
        fs::write(&config_path, json_str)
            .map_err(|e| format!("failed to write {}: {e}", config_path.display()))?;

        Ok((
            Self {
                config_path,
                persisted: Mutex::new(cfg),
                sessions: DashMap::new(),
                pending_totp_secret: Mutex::new(None),
                failed_attempts: DashMap::new(),
            },
            Some(bootstrap_pwd),
        ))
    }

    fn save_locked(&self, cfg: &PersistedWebUiConfig) {
        if let Ok(s) = serde_json::to_string_pretty(cfg) {
            let _ = fs::write(&self.config_path, s);
        }
    }

    pub fn login(
        &self,
        ip_key: &str,
        password: &str,
        totp: Option<&str>,
        recovery_code: Option<&str>,
    ) -> LoginOutcome {
        if let Some(entry) = self.failed_attempts.get(ip_key) {
            let (cnt, last_at) = *entry.value();
            if cnt >= 5 && last_at.elapsed() < Duration::from_secs(900) {
                return LoginOutcome::RateLimited;
            }
        }

        let mut cfg = self.persisted.lock().unwrap();
        let salt = hex::decode(&cfg.password_salt_hex).unwrap_or_default();
        let expected_hash = hex::decode(&cfg.password_hash_hex).unwrap_or_default();
        let Ok(candidate_hash) = hash_password_scrypt(password, &salt) else {
            return LoginOutcome::InvalidCredentials("密码校验异常");
        };

        let ok_pwd: bool = candidate_hash
            .as_slice()
            .ct_eq(expected_hash.as_slice())
            .into();
        if !ok_pwd {
            let mut count = 1u32;
            if let Some(prev) = self.failed_attempts.get(ip_key)
                && prev.value().1.elapsed() < Duration::from_secs(900)
            {
                count = prev.value().0 + 1;
            }
            self.failed_attempts
                .insert(ip_key.to_string(), (count, Instant::now()));
            return LoginOutcome::InvalidCredentials("密码错误");
        }

        if cfg.totp_enabled {
            let secret = hex::decode(&cfg.totp_secret_hex).unwrap_or_default();
            if let Some(rec) = recovery_code.filter(|s| !s.is_empty()) {
                if let Some(pos) = cfg.recovery_codes.iter().position(|c| c == rec.trim()) {
                    cfg.recovery_codes.remove(pos);
                    self.save_locked(&cfg);
                } else {
                    return LoginOutcome::InvalidCredentials("恢复码无效");
                }
            } else if let Some(code) = totp.filter(|s| !s.is_empty()) {
                if !verify_totp_code(&secret, code) {
                    return LoginOutcome::InvalidCredentials("双因素动态验证码错误");
                }
            } else {
                return LoginOutcome::NeedsTotp;
            }
        }

        self.failed_attempts.remove(ip_key);
        let token = generate_hex_token(32);
        self.sessions.insert(token.clone(), Instant::now());
        LoginOutcome::Success {
            token,
            must_change_password: cfg.must_change_password,
        }
    }

    pub fn validate_session(&self, token: &str) -> bool {
        if token.is_empty() {
            return false;
        }
        if let Some(ts) = self.sessions.get(token) {
            if ts.elapsed() < Duration::from_secs(7 * 86_400) {
                return true;
            }
            drop(ts);
            self.sessions.remove(token);
        }
        false
    }

    pub fn logout(&self, token: &str) {
        self.sessions.remove(token);
    }

    pub fn must_change_password(&self) -> bool {
        self.persisted.lock().unwrap().must_change_password
    }

    pub fn change_password(
        &self,
        current_token: &str,
        old_password: &str,
        new_password: &str,
    ) -> Result<(), String> {
        let (valid, _) = check_password_strength(new_password);
        if !valid {
            return Err("新密码未满足安全强度要求（至少 10 位且含大小写与数字/符号）".to_string());
        }
        let mut cfg = self.persisted.lock().unwrap();
        let salt = hex::decode(&cfg.password_salt_hex).unwrap_or_default();
        let expected_hash = hex::decode(&cfg.password_hash_hex).unwrap_or_default();
        let cand = hash_password_scrypt(old_password, &salt)?;
        let ok: bool = cand.as_slice().ct_eq(expected_hash.as_slice()).into();
        if !ok {
            return Err("当前旧密码不正确".to_string());
        }

        let mut new_salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut new_salt);
        let new_hash = hash_password_scrypt(new_password, &new_salt)?;
        cfg.password_salt_hex = hex::encode(new_salt);
        cfg.password_hash_hex = hex::encode(new_hash);
        cfg.must_change_password = false;
        self.save_locked(&cfg);

        // Invalidate all other sessions except current_token
        self.sessions.retain(|k, _| k == current_token);
        Ok(())
    }

    pub fn totp_status(&self) -> bool {
        self.persisted.lock().unwrap().totp_enabled
    }

    pub fn begin_totp(&self) -> (String, String) {
        let mut secret = vec![0u8; 20];
        rand::thread_rng().fill_bytes(&mut secret);
        let secret_b32 = base32_encode(&secret);
        let otpauth = format!(
            "otpauth://totp/ntqq_protocol_rs:admin?secret={secret_b32}&issuer=ntqq_protocol_rs"
        );
        *self.pending_totp_secret.lock().unwrap() = Some(secret);
        (secret_b32, otpauth)
    }

    pub fn confirm_totp(&self, code: &str) -> Result<Vec<String>, String> {
        let secret = self
            .pending_totp_secret
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "尚未发起 TOTP 绑定流程".to_string())?;
        if !verify_totp_code(&secret, code) {
            return Err("验证码不匹配，请确认手机时间同步".to_string());
        }

        let mut recovery = Vec::with_capacity(8);
        for _ in 0..8 {
            recovery.push(generate_hex_token(5).to_uppercase());
        }

        let mut cfg = self.persisted.lock().unwrap();
        cfg.totp_enabled = true;
        cfg.totp_secret_hex = hex::encode(secret);
        cfg.recovery_codes = recovery.clone();
        self.save_locked(&cfg);
        *self.pending_totp_secret.lock().unwrap() = None;
        Ok(recovery)
    }

    pub fn disable_totp(&self) {
        let mut cfg = self.persisted.lock().unwrap();
        cfg.totp_enabled = false;
        cfg.totp_secret_hex.clear();
        cfg.recovery_codes.clear();
        self.save_locked(&cfg);
    }

    pub fn get_appearance(&self) -> UiAppearance {
        self.persisted.lock().unwrap().appearance.clone()
    }

    pub fn set_appearance(&self, next: UiAppearance) -> UiAppearance {
        let mut cfg = self.persisted.lock().unwrap();
        cfg.appearance = next.clone();
        self.save_locked(&cfg);
        next
    }

    pub fn get_global_config(&self) -> GlobalGatewayConfig {
        self.persisted.lock().unwrap().global_config.clone()
    }

    pub fn set_global_config(&self, next: GlobalGatewayConfig) -> GlobalGatewayConfig {
        let mut cfg = self.persisted.lock().unwrap();
        cfg.global_config = next.clone();
        self.save_locked(&cfg);
        next
    }
}
