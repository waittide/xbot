use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use xbot_domain::{
    AccountRepository, DomainError, DomainResult, MessageStorePort, PersistedAccount,
};

use crate::auth::write_file_atomic;
use crate::sqlite_store::SqliteMessageStore;

pub struct FileAccountRepository {
    data_dir: PathBuf,
    config_dir: PathBuf,
    write_lock: Mutex<()>,
}

impl FileAccountRepository {
    pub fn new(data_dir: PathBuf, config_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&data_dir);
        let _ = fs::create_dir_all(&config_dir);
        Self {
            data_dir,
            config_dir,
            write_lock: Mutex::new(()),
        }
    }

    fn accounts_file(&self) -> PathBuf {
        self.config_dir.join("accounts.json")
    }

    fn gateway_config_file(&self, bot_id: i64) -> PathBuf {
        self.config_dir.join(format!("onebot_{bot_id}.json"))
    }

    fn bot_data_dir(&self, bot_id: i64) -> PathBuf {
        self.data_dir.join(bot_id.to_string())
    }
}

impl AccountRepository for FileAccountRepository {
    fn load_accounts(&self) -> DomainResult<Vec<PersistedAccount>> {
        let path = self.accounts_file();
        if !path.is_file() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| DomainError::Storage(format!("read {}: {e}", path.display())))?;
        serde_json::from_str(&raw)
            .map_err(|e| DomainError::Storage(format!("parse {}: {e}", path.display())))
    }

    fn save_account(&self, account: &PersistedAccount) -> DomainResult<()> {
        let _guard = self.write_lock.lock().unwrap();
        let mut all = self.load_accounts()?;
        if let Some(existing) = all.iter_mut().find(|a| a.bot_id == account.bot_id) {
            *existing = account.clone();
        } else {
            all.push(account.clone());
        }
        all.sort_by_key(|a| a.bot_id);
        let raw = serde_json::to_string_pretty(&all)
            .map_err(|e| DomainError::Storage(format!("serialize accounts: {e}")))?;
        let path = self.accounts_file();
        write_file_atomic(&path, &raw)
            .map_err(|e| DomainError::Storage(format!("write {}: {e}", path.display())))
    }

    fn delete_account(&self, bot_id: i64) -> DomainResult<()> {
        let _guard = self.write_lock.lock().unwrap();
        let mut all = self.load_accounts()?;
        all.retain(|a| a.bot_id != bot_id);
        let raw = serde_json::to_string_pretty(&all)
            .map_err(|e| DomainError::Storage(format!("serialize accounts: {e}")))?;
        let accounts_path = self.accounts_file();
        write_file_atomic(&accounts_path, &raw)
            .map_err(|e| DomainError::Storage(format!("write {}: {e}", accounts_path.display())))?;

        let gw = self.gateway_config_file(bot_id);
        if gw.exists() {
            fs::remove_file(&gw)
                .map_err(|e| DomainError::Storage(format!("remove {}: {e}", gw.display())))?;
        }

        let bot_dir = self.bot_data_dir(bot_id);
        if bot_dir.exists() {
            fs::remove_dir_all(&bot_dir)
                .map_err(|e| DomainError::Storage(format!("remove {}: {e}", bot_dir.display())))?;
        }
        Ok(())
    }

    fn load_gateway_config(&self, bot_id: i64) -> DomainResult<Option<Value>> {
        let path = self.gateway_config_file(bot_id);
        if !path.is_file() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| DomainError::Storage(format!("read {}: {e}", path.display())))?;
        let val = serde_json::from_str(&raw)
            .map_err(|e| DomainError::Storage(format!("parse {}: {e}", path.display())))?;
        Ok(Some(val))
    }

    fn save_gateway_config(&self, bot_id: i64, config: &Value) -> DomainResult<()> {
        let _guard = self.write_lock.lock().unwrap();
        let path = self.gateway_config_file(bot_id);
        let raw = serde_json::to_string_pretty(config)
            .map_err(|e| DomainError::Storage(format!("serialize gateway config: {e}")))?;
        write_file_atomic(&path, &raw)
            .map_err(|e| DomainError::Storage(format!("write {}: {e}", path.display())))
    }

    fn open_message_store(&self, bot_id: i64) -> DomainResult<Arc<dyn MessageStorePort>> {
        let store = SqliteMessageStore::open_in_dir(&self.bot_data_dir(bot_id))?;
        Ok(Arc::new(store))
    }
}
