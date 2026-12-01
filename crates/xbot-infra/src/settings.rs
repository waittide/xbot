use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::auth::write_file_atomic;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqGlobalSettings {
    #[serde(default)]
    pub sign_server_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sign_server_token: String,
}

impl std::fmt::Debug for QqGlobalSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QqGlobalSettings")
            .field("sign_server_url", &self.sign_server_url)
            .field("sign_server_token", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSettings {
    #[serde(default)]
    pub qq: QqGlobalSettings,
}

pub struct GlobalSettingsStore {
    config_path: PathBuf,
    settings: Mutex<GlobalSettings>,
}

impl GlobalSettingsStore {
    pub fn load_or_init(config_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(config_dir)
            .map_err(|e| format!("create config dir {}: {e}", config_dir.display()))?;
        let config_path = config_dir.join("settings.json");
        let settings = if config_path.is_file() {
            let raw = fs::read_to_string(&config_path)
                .map_err(|e| format!("read {}: {e}", config_path.display()))?;
            serde_json::from_str::<GlobalSettings>(&raw)
                .map_err(|e| format!("parse {}: {e}", config_path.display()))?
        } else {
            GlobalSettings::default()
        };

        Ok(Self {
            config_path,
            settings: Mutex::new(settings),
        })
    }

    pub fn get(&self) -> GlobalSettings {
        self.settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Updates global QQ sign settings atomically.
    ///
    /// Token handling invariants:
    /// - `clear_token == true` clears the stored token unconditionally.
    /// - A non-empty `sign_server_token` (other than `"[REDACTED]"`) replaces the stored token.
    /// - If `sign_server_url` changed and no new token was supplied, the old token is cleared so
    ///   credentials are never leaked to a different sign server.
    /// - Otherwise (same URL + omitted/empty/`"[REDACTED]"` token), the existing token is preserved.
    pub fn update_qq(
        &self,
        sign_server_url: String,
        sign_server_token: Option<String>,
        clear_token: bool,
    ) -> Result<GlobalSettings, String> {
        let mut guard = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = guard.clone();

        let old_url = next.qq.sign_server_url.trim().to_string();
        let new_url = sign_server_url.trim().to_string();
        let url_changed = new_url != old_url;

        next.qq.sign_server_url = new_url;

        if clear_token {
            next.qq.sign_server_token.clear();
        } else {
            let incoming_tok = sign_server_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "[REDACTED]");
            if let Some(tok) = incoming_tok {
                next.qq.sign_server_token = tok.to_string();
            } else if url_changed {
                next.qq.sign_server_token.clear();
            }
        }

        let serialized = serde_json::to_string_pretty(&next)
            .map_err(|e| format!("serialize global settings: {e}"))?;
        write_file_atomic(&self.config_path, &serialized)?;

        *guard = next.clone();
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_global_settings_store_persistence_and_token_invariants() {
        let dir = std::env::temp_dir().join(format!(
            "xbot_global_settings_test_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));

        let store = GlobalSettingsStore::load_or_init(&dir).unwrap();
        assert_eq!(store.get(), GlobalSettings::default());

        // Save URL + Token
        let updated = store
            .update_qq(
                "  http://ntqq-sign:8080/api/sign  ".into(),
                Some("  secret_tok_1  ".into()),
                false,
            )
            .unwrap();
        assert_eq!(updated.qq.sign_server_url, "http://ntqq-sign:8080/api/sign");
        assert_eq!(updated.qq.sign_server_token, "secret_tok_1");

        // Reload from disk verifies persistence
        let reloaded = GlobalSettingsStore::load_or_init(&dir).unwrap();
        assert_eq!(reloaded.get(), updated);

        // Same URL + [REDACTED] token preserves stored token
        let preserved = reloaded
            .update_qq(
                "http://ntqq-sign:8080/api/sign".into(),
                Some("[REDACTED]".into()),
                false,
            )
            .unwrap();
        assert_eq!(preserved.qq.sign_server_token, "secret_tok_1");

        // Changing URL with blank/[REDACTED] token must clear old token
        let changed = reloaded
            .update_qq(
                "https://other-signer.internal/sec-sign".into(),
                Some("[REDACTED]".into()),
                false,
            )
            .unwrap();
        assert_eq!(
            changed.qq.sign_server_url,
            "https://other-signer.internal/sec-sign"
        );
        assert!(changed.qq.sign_server_token.is_empty());

        // Set new token then clear explicitly
        reloaded
            .update_qq(
                "https://other-signer.internal/sec-sign".into(),
                Some("tok_2".into()),
                false,
            )
            .unwrap();
        let cleared = reloaded
            .update_qq("https://other-signer.internal/sec-sign".into(), None, true)
            .unwrap();
        assert!(cleared.qq.sign_server_token.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
