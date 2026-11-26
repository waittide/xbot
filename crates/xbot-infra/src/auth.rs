use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use hmac::{Hmac, Mac};
use qrcode::QrCode;
use qrcode::render::svg;
use rand::RngCore;
use scrypt::{Params, scrypt};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use subtle::ConstantTimeEq;

type HmacSha1 = Hmac<Sha1>;

pub const MAX_PASSWORD_BYTES: usize = 256;
const FAILED_ATTEMPTS_TTL: Duration = Duration::from_secs(15 * 60);
const SESSION_TTL: Duration = Duration::from_secs(7 * 86_400);
const MAX_FAILED_ATTEMPTS_ENTRIES: usize = 4_096;

pub(crate) fn write_file_atomic(path: &Path, content: &str) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tmpfile");
    let tmp_path = parent.join(format!(
        ".{file_name}.tmp.{}.{}",
        std::process::id(),
        rand::random::<u64>()
    ));

    let write_res = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("failed to open temp file {}: {e}", tmp_path.display()))?;
        file.write_all(content.as_bytes())
            .map_err(|e| format!("failed to write temp file {}: {e}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("failed to sync temp file {}: {e}", tmp_path.display()))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to atomically rename {} to {}: {e}",
            tmp_path.display(),
            path.display()
        ));
    }

    Ok(())
}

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
            accent: "#0b57d0".to_string(),
            pure_black: false,
            sidebar_pinned: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedWebConfig {
    pub password_salt_hex: String,
    pub password_hash_hex: String,
    pub must_change_password: bool,
    pub totp_enabled: bool,
    pub totp_secret_hex: String,
    #[serde(default)]
    pub recovery_codes: Vec<String>,
    #[serde(default)]
    pub appearance: UiAppearance,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasswordRuleCheck {
    pub id: &'static str,
    pub label: &'static str,
    pub passed: bool,
}

pub struct AuthService {
    config_path: PathBuf,
    persisted: Mutex<PersistedWebConfig>,
    sessions: DashMap<String, Instant>,
    pending_totp_secret: Mutex<Option<Vec<u8>>>,
    failed_attempts: DashMap<String, (u32, Instant)>,
    last_totp_step: Mutex<Option<u64>>,
}

pub fn render_qr_svg(content: &str) -> String {
    match QrCode::new(content.as_bytes()) {
        Ok(code) => code
            .render()
            .min_dimensions(240, 240)
            .dark_color(svg::Color("#191c20"))
            .light_color(svg::Color("#ffffff"))
            .build(),
        Err(_) => String::new(),
    }
}

fn hash_password_scrypt(password: &str, salt: &[u8]) -> Result<Vec<u8>, String> {
    if password.len() > MAX_PASSWORD_BYTES {
        return Err("密码长度不能超过 256 字节".to_string());
    }
    let params = Params::new(14, 8, 1, 32).map_err(|e| format!("scrypt params: {e}"))?;
    let mut out = vec![0u8; 32];
    scrypt(password.as_bytes(), salt, &params, &mut out).map_err(|e| format!("scrypt: {e}"))?;
    Ok(out)
}

async fn hash_password_scrypt_async(password: String, salt: Vec<u8>) -> Result<Vec<u8>, String> {
    if password.len() > MAX_PASSWORD_BYTES {
        return Err("密码长度不能超过 256 字节".to_string());
    }
    tokio::task::spawn_blocking(move || hash_password_scrypt(&password, &salt))
        .await
        .map_err(|e| format!("scrypt task error: {e}"))?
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

fn current_totp_step() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 30
}

pub(crate) fn compute_totp_code_for_step(secret: &[u8], step: u64) -> String {
    let mut mac = HmacSha1::new_from_slice(secret).expect("HMAC key");
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let idx = (hash[19] & 0x0F) as usize;
    let bin_code = ((hash[idx] as u32 & 0x7F) << 24)
        | ((hash[idx + 1] as u32) << 16)
        | ((hash[idx + 2] as u32) << 8)
        | (hash[idx + 3] as u32);
    format!("{:06}", bin_code % 1_000_000)
}

fn verify_totp_step_at(secret: &[u8], code: &str, now_step: u64) -> Option<u64> {
    let trimmed = code.trim();
    if secret.is_empty() || trimmed.len() != 6 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let mut matched_step: Option<u64> = None;
    for offset in [-1i64, 0, 1] {
        let Some(step) = (now_step as i64)
            .checked_add(offset)
            .and_then(|v| u64::try_from(v).ok())
        else {
            continue;
        };
        let candidate = compute_totp_code_for_step(secret, step);
        let is_match: bool = candidate.as_bytes().ct_eq(trimmed.as_bytes()).into();
        if is_match {
            matched_step = Some(step);
        }
    }
    matched_step
}

fn find_matching_recovery_code(codes: &[String], candidate: &str) -> Option<usize> {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut matched_idx: Option<usize> = None;
    for (idx, stored) in codes.iter().enumerate() {
        let is_eq: bool = stored.as_bytes().ct_eq(trimmed.as_bytes()).into();
        if is_eq && matched_idx.is_none() {
            matched_idx = Some(idx);
        }
    }
    matched_idx
}

pub fn check_password_strength(pwd: &str) -> (bool, Vec<PasswordRuleCheck>) {
    let within_max = pwd.len() <= MAX_PASSWORD_BYTES;
    let rules = vec![
        PasswordRuleCheck {
            id: "length",
            label: "长度至少 10 个字符（不超过 256 字节）",
            passed: pwd.chars().count() >= 10 && within_max,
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
    let all_ok = within_max && rules.iter().all(|r| r.passed);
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
        let config_path = config_dir.join("web.json");

        if config_path.exists() {
            let raw = fs::read_to_string(&config_path)
                .map_err(|e| format!("failed to read existing {}: {e}", config_path.display()))?;
            let cfg = serde_json::from_str::<PersistedWebConfig>(&raw).map_err(|e| {
                format!(
                    "failed to parse existing {} (refusing to overwrite): {e}",
                    config_path.display()
                )
            })?;
            return Ok((
                Self {
                    config_path,
                    persisted: Mutex::new(cfg),
                    sessions: DashMap::new(),
                    pending_totp_secret: Mutex::new(None),
                    failed_attempts: DashMap::new(),
                    last_totp_step: Mutex::new(None),
                },
                None,
            ));
        }

        let env_pwd = std::env::var("XBOT_WEB_PASSWORD")
            .ok()
            .filter(|s| !s.is_empty());
        let (bootstrap_pwd, must_change_password) = match env_pwd {
            Some(pwd) => {
                let (strong, _) = check_password_strength(&pwd);
                (pwd, !strong)
            }
            None => (generate_hex_token(8), true),
        };

        let mut salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut salt);
        let hash = hash_password_scrypt(&bootstrap_pwd, &salt)?;

        let cfg = PersistedWebConfig {
            password_salt_hex: hex::encode(salt),
            password_hash_hex: hex::encode(hash),
            must_change_password,
            totp_enabled: false,
            totp_secret_hex: String::new(),
            recovery_codes: Vec::new(),
            appearance: UiAppearance::default(),
        };
        let json_str = serde_json::to_string_pretty(&cfg)
            .map_err(|e| format!("failed to serialize {}: {e}", config_path.display()))?;
        write_file_atomic(&config_path, &json_str)?;

        Ok((
            Self {
                config_path,
                persisted: Mutex::new(cfg),
                sessions: DashMap::new(),
                pending_totp_secret: Mutex::new(None),
                failed_attempts: DashMap::new(),
                last_totp_step: Mutex::new(None),
            },
            Some(bootstrap_pwd),
        ))
    }

    fn save_locked(&self, cfg: &PersistedWebConfig) -> Result<(), String> {
        let s = serde_json::to_string_pretty(cfg).map_err(|e| {
            let msg = format!("failed to serialize {}: {e}", self.config_path.display());
            tracing::error!("{msg}");
            msg
        })?;
        if let Err(err) = write_file_atomic(&self.config_path, &s) {
            tracing::error!("{err}");
            return Err(err);
        }
        Ok(())
    }

    fn prune_sessions(&self) {
        self.sessions
            .retain(|_, created_at| created_at.elapsed() < SESSION_TTL);
    }

    fn prune_failed_attempts(&self) {
        self.failed_attempts
            .retain(|_, (_, last_at)| last_at.elapsed() < FAILED_ATTEMPTS_TTL);
    }

    fn is_rate_limited(&self, ip_key: &str) -> bool {
        self.prune_failed_attempts();
        if let Some(entry) = self.failed_attempts.get(ip_key) {
            let (cnt, last_at) = *entry.value();
            return cnt >= 5 && last_at.elapsed() < FAILED_ATTEMPTS_TTL;
        }
        false
    }

    fn record_failed_attempt(&self, ip_key: &str) {
        self.prune_failed_attempts();

        if let Some(mut existing) = self.failed_attempts.get_mut(ip_key) {
            let next_count = existing.value().0.saturating_add(1);
            *existing.value_mut() = (next_count, Instant::now());
            return;
        }

        while self.failed_attempts.len() >= MAX_FAILED_ATTEMPTS_ENTRIES {
            let mut oldest: Option<(Instant, String)> = None;
            for entry in self.failed_attempts.iter() {
                let ts = entry.value().1;
                if oldest.as_ref().is_none_or(|(min_ts, _)| ts < *min_ts) {
                    oldest = Some((ts, entry.key().clone()));
                }
            }
            if let Some((_, key)) = oldest {
                self.failed_attempts.remove(&key);
            } else {
                break;
            }
        }

        self.failed_attempts
            .insert(ip_key.to_string(), (1, Instant::now()));
    }

    fn verify_and_consume_totp(&self, secret: &[u8], code: &str) -> bool {
        let now_step = current_totp_step();
        let Some(step) = verify_totp_step_at(secret, code, now_step) else {
            return false;
        };
        let mut last_guard = self.last_totp_step.lock().unwrap();
        if let Some(last_used) = *last_guard
            && step <= last_used
        {
            return false;
        }
        *last_guard = Some(step);
        true
    }

    pub async fn login(
        &self,
        ip_key: &str,
        password: &str,
        totp: Option<&str>,
        recovery_code: Option<&str>,
    ) -> LoginOutcome {
        self.prune_sessions();
        if self.is_rate_limited(ip_key) {
            return LoginOutcome::RateLimited;
        }

        if password.len() > MAX_PASSWORD_BYTES {
            self.record_failed_attempt(ip_key);
            return LoginOutcome::InvalidCredentials("密码长度超过限制");
        }

        let (salt, expected_hash) = {
            let cfg = self.persisted.lock().unwrap();
            (
                hex::decode(&cfg.password_salt_hex).unwrap_or_default(),
                hex::decode(&cfg.password_hash_hex).unwrap_or_default(),
            )
        };

        let Ok(candidate_hash) = hash_password_scrypt_async(password.to_string(), salt).await
        else {
            return LoginOutcome::InvalidCredentials("密码校验异常");
        };

        let ok_pwd: bool = candidate_hash
            .as_slice()
            .ct_eq(expected_hash.as_slice())
            .into();
        if !ok_pwd {
            self.record_failed_attempt(ip_key);
            return LoginOutcome::InvalidCredentials("密码错误");
        }

        let must_change_password = {
            let mut cfg = self.persisted.lock().unwrap();
            if cfg.totp_enabled {
                let secret = hex::decode(&cfg.totp_secret_hex).unwrap_or_default();
                if let Some(rec) = recovery_code.map(str::trim).filter(|s| !s.is_empty()) {
                    if let Some(pos) = find_matching_recovery_code(&cfg.recovery_codes, rec) {
                        let mut next_cfg = cfg.clone();
                        next_cfg.recovery_codes.remove(pos);
                        if self.save_locked(&next_cfg).is_err() {
                            return LoginOutcome::InvalidCredentials("保存认证状态失败");
                        }
                        *cfg = next_cfg;
                    } else {
                        drop(cfg);
                        self.record_failed_attempt(ip_key);
                        return LoginOutcome::InvalidCredentials("恢复码无效");
                    }
                } else if let Some(code) = totp.map(str::trim).filter(|s| !s.is_empty()) {
                    if !self.verify_and_consume_totp(&secret, code) {
                        drop(cfg);
                        self.record_failed_attempt(ip_key);
                        return LoginOutcome::InvalidCredentials("双因素动态验证码错误");
                    }
                } else {
                    return LoginOutcome::NeedsTotp;
                }
            }
            cfg.must_change_password
        };

        self.failed_attempts.remove(ip_key);
        let token = generate_hex_token(32);
        self.sessions.insert(token.clone(), Instant::now());
        LoginOutcome::Success {
            token,
            must_change_password,
        }
    }

    pub fn validate_session(&self, token: &str) -> bool {
        if token.is_empty() {
            return false;
        }
        self.prune_sessions();
        self.sessions.contains_key(token)
    }

    pub fn logout(&self, token: &str) {
        self.sessions.remove(token);
    }

    pub fn must_change_password(&self) -> bool {
        self.persisted.lock().unwrap().must_change_password
    }

    pub async fn change_password(
        &self,
        current_token: &str,
        old_password: &str,
        new_password: &str,
    ) -> Result<(), String> {
        if old_password.len() > MAX_PASSWORD_BYTES || new_password.len() > MAX_PASSWORD_BYTES {
            return Err("密码长度不能超过 256 字节".to_string());
        }
        let (valid, _) = check_password_strength(new_password);
        if !valid {
            return Err("新密码未满足安全强度要求（至少 10 位且含大小写与数字/符号）".to_string());
        }

        let (salt, expected_hash) = {
            let cfg = self.persisted.lock().unwrap();
            (
                hex::decode(&cfg.password_salt_hex).unwrap_or_default(),
                hex::decode(&cfg.password_hash_hex).unwrap_or_default(),
            )
        };

        let cand = hash_password_scrypt_async(old_password.to_string(), salt).await?;
        let ok: bool = cand.as_slice().ct_eq(expected_hash.as_slice()).into();
        if !ok {
            return Err("当前旧密码不正确".to_string());
        }

        let mut new_salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut new_salt);
        let new_hash =
            hash_password_scrypt_async(new_password.to_string(), new_salt.to_vec()).await?;

        {
            let mut cfg = self.persisted.lock().unwrap();
            let mut next_cfg = cfg.clone();
            next_cfg.password_salt_hex = hex::encode(new_salt);
            next_cfg.password_hash_hex = hex::encode(new_hash);
            next_cfg.must_change_password = false;
            self.save_locked(&next_cfg)?;
            *cfg = next_cfg;
        }

        self.sessions.retain(|k, _| k == current_token);
        Ok(())
    }

    pub fn totp_status(&self) -> bool {
        self.persisted.lock().unwrap().totp_enabled
    }

    pub fn begin_totp(&self) -> (String, String, String) {
        let mut secret = vec![0u8; 20];
        rand::thread_rng().fill_bytes(&mut secret);
        let secret_b32 = base32_encode(&secret);
        let otpauth = format!("otpauth://totp/xbot:admin?secret={secret_b32}&issuer=XBot");
        let svg = render_qr_svg(&otpauth);
        *self.pending_totp_secret.lock().unwrap() = Some(secret);
        (secret_b32, otpauth, svg)
    }

    pub fn confirm_totp(&self, code: &str) -> Result<Vec<String>, String> {
        let secret = self
            .pending_totp_secret
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "尚未发起 TOTP 绑定流程".to_string())?;
        if verify_totp_step_at(&secret, code, current_totp_step()).is_none() {
            return Err("验证码不匹配，请确认手机时间同步".to_string());
        }

        let mut recovery = Vec::with_capacity(8);
        for _ in 0..8 {
            recovery.push(generate_hex_token(5).to_uppercase());
        }

        {
            let mut cfg = self.persisted.lock().unwrap();
            let mut next_cfg = cfg.clone();
            next_cfg.totp_enabled = true;
            next_cfg.totp_secret_hex = hex::encode(secret);
            next_cfg.recovery_codes = recovery.clone();
            self.save_locked(&next_cfg)?;
            *cfg = next_cfg;
        }
        *self.pending_totp_secret.lock().unwrap() = None;
        *self.last_totp_step.lock().unwrap() = None;
        Ok(recovery)
    }

    pub async fn disable_totp(
        &self,
        password: Option<&str>,
        code: Option<&str>,
    ) -> Result<(), String> {
        let pwd_opt = password.filter(|s| !s.is_empty());
        let code_opt = code.map(str::trim).filter(|s| !s.is_empty());

        if pwd_opt.is_none() && code_opt.is_none() {
            return Err("请提供当前管理员密码或双因素动态验证码以关闭双因素认证".to_string());
        }

        let (totp_enabled, totp_secret_hex, salt, expected_hash) = {
            let cfg = self.persisted.lock().unwrap();
            (
                cfg.totp_enabled,
                cfg.totp_secret_hex.clone(),
                hex::decode(&cfg.password_salt_hex).unwrap_or_default(),
                hex::decode(&cfg.password_hash_hex).unwrap_or_default(),
            )
        };

        let mut authorized = false;

        if let Some(pwd) = pwd_opt {
            if pwd.len() > MAX_PASSWORD_BYTES {
                return Err("密码长度不能超过 256 字节".to_string());
            }
            let cand = hash_password_scrypt_async(pwd.to_string(), salt).await?;
            let ok: bool = cand.as_slice().ct_eq(expected_hash.as_slice()).into();
            if ok {
                authorized = true;
            }
        }

        if !authorized
            && let Some(totp_code) = code_opt
            && totp_enabled
            && !totp_secret_hex.is_empty()
        {
            let secret = hex::decode(&totp_secret_hex).unwrap_or_default();
            if self.verify_and_consume_totp(&secret, totp_code) {
                authorized = true;
            }
        }

        if !authorized {
            return Err("当前管理员密码或双因素动态验证码无效".to_string());
        }

        {
            let mut cfg = self.persisted.lock().unwrap();
            let mut next_cfg = cfg.clone();
            next_cfg.totp_enabled = false;
            next_cfg.totp_secret_hex.clear();
            next_cfg.recovery_codes.clear();
            self.save_locked(&next_cfg)?;
            *cfg = next_cfg;
        }
        *self.pending_totp_secret.lock().unwrap() = None;
        *self.last_totp_step.lock().unwrap() = None;
        Ok(())
    }

    pub fn get_appearance(&self) -> UiAppearance {
        self.persisted.lock().unwrap().appearance.clone()
    }

    pub fn set_appearance(&self, next: UiAppearance) -> UiAppearance {
        let mut cfg = self.persisted.lock().unwrap();
        let mut next_cfg = cfg.clone();
        next_cfg.appearance = next.clone();
        if self.save_locked(&next_cfg).is_ok() {
            *cfg = next_cfg;
        }
        cfg.appearance.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_cfg_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xbot_auth_test_{tag}_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_corrupt_web_json_is_not_overwritten() {
        let dir = temp_cfg_dir("corrupt");
        let web_json = dir.join("web.json");
        fs::write(&web_json, "{corrupt_json").unwrap();

        let err = match AuthService::load_or_init(&dir) {
            Ok(_) => panic!("expected Err when web.json is corrupt"),
            Err(e) => e,
        };
        assert!(err.contains("parse existing"));
        assert_eq!(fs::read_to_string(&web_json).unwrap(), "{corrupt_json");

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_password_length_limit_and_failed_attempts_cap() {
        let dir = temp_cfg_dir("pwd_len");
        let (auth, boot) = AuthService::load_or_init(&dir).unwrap();
        let pwd = boot.unwrap();

        let overlong = format!("Aa1!{}", "x".repeat(300));
        let (valid, _) = check_password_strength(&overlong);
        assert!(!valid);

        let out = auth.login("10.0.0.1", &overlong, None, None).await;
        assert!(matches!(out, LoginOutcome::InvalidCredentials(_)));

        let tok = match auth.login("10.0.0.2", &pwd, None, None).await {
            LoginOutcome::Success { token, .. } => token,
            other => panic!("unexpected login outcome: {other:?}"),
        };
        assert!(auth.change_password(&tok, &pwd, &overlong).await.is_err());

        for idx in 0..4_200 {
            auth.record_failed_attempt(&format!("198.51.100.{idx}"));
        }
        assert_eq!(auth.failed_attempts.len(), MAX_FAILED_ATTEMPTS_ENTRIES);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_totp_replay_rate_limit_and_disable_auth() {
        let dir = temp_cfg_dir("totp");
        let (auth, boot) = AuthService::load_or_init(&dir).unwrap();
        let pwd = boot.unwrap();

        let _ = auth.begin_totp();
        let secret = auth.pending_totp_secret.lock().unwrap().clone().unwrap();
        let step = current_totp_step();
        let code = compute_totp_code_for_step(&secret, step);
        let recovery_codes = auth.confirm_totp(&code).unwrap();
        assert_eq!(recovery_codes.len(), 8);
        assert!(auth.totp_status());

        // First login with valid TOTP code succeeds
        let first = auth.login("10.1.1.1", &pwd, Some(&code), None).await;
        assert!(matches!(first, LoginOutcome::Success { .. }));

        // Replaying the exact same step code or an older step code is rejected
        let replay = auth.login("10.1.1.2", &pwd, Some(&code), None).await;
        assert!(matches!(replay, LoginOutcome::InvalidCredentials(_)));
        let older_code = compute_totp_code_for_step(&secret, step - 1);
        let older = auth.login("10.1.1.3", &pwd, Some(&older_code), None).await;
        assert!(matches!(older, LoginOutcome::InvalidCredentials(_)));

        // Invalid TOTP codes and invalid recovery codes count toward rate limit (5 attempts)
        let ip = "10.9.9.9";
        for _ in 0..3 {
            let r = auth.login(ip, &pwd, Some("000000"), None).await;
            assert!(matches!(r, LoginOutcome::InvalidCredentials(_)));
        }
        for _ in 0..2 {
            let r = auth.login(ip, &pwd, None, Some("BADRECOVER")).await;
            assert!(matches!(r, LoginOutcome::InvalidCredentials(_)));
        }
        let limited = auth.login(ip, &pwd, None, Some(&recovery_codes[0])).await;
        assert!(matches!(limited, LoginOutcome::RateLimited));

        // Valid recovery code works on a non-rate-limited IP and is single-use
        let rec_ok = auth
            .login("10.2.2.2", &pwd, None, Some(&recovery_codes[0]))
            .await;
        assert!(matches!(rec_ok, LoginOutcome::Success { .. }));
        let rec_reuse = auth
            .login("10.2.2.3", &pwd, None, Some(&recovery_codes[0]))
            .await;
        assert!(matches!(rec_reuse, LoginOutcome::InvalidCredentials(_)));

        // disable_totp requires valid password OR non-replayed TOTP code
        assert!(auth.disable_totp(None, None).await.is_err());
        assert!(auth.disable_totp(Some("wrong_pwd"), None).await.is_err());
        assert!(auth.disable_totp(None, Some(&code)).await.is_err());

        // Valid next-step TOTP code within +1 drift window (non-replayed) can disable TOTP
        let next_step_code = compute_totp_code_for_step(&secret, current_totp_step() + 1);
        auth.disable_totp(None, Some(&next_step_code))
            .await
            .unwrap();
        assert!(!auth.totp_status());

        // Re-enable and disable using current admin password
        let _ = auth.begin_totp();
        let secret2 = auth.pending_totp_secret.lock().unwrap().clone().unwrap();
        let code2 = compute_totp_code_for_step(&secret2, current_totp_step());
        auth.confirm_totp(&code2).unwrap();
        assert!(auth.totp_status());
        auth.disable_totp(Some(&pwd), None).await.unwrap();
        assert!(!auth.totp_status());

        let _ = fs::remove_dir_all(&dir);
    }
}
