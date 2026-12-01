use std::path::PathBuf;
use std::sync::Arc;

use dashmap::DashMap;
use xbot_adapter_qq::{QqLoginManager, SharedGlobalSignConfig};
use xbot_adapter_telegram::{SharedGlobalTelegramConfig, TelegramUserLoginManager};
use xbot_app::BotOrchestrator;
use xbot_infra::{AuthService, GlobalSettingsStore, LogHub};

pub struct WebAppState {
    pub auth: AuthService,
    pub settings: GlobalSettingsStore,
    pub global_sign: SharedGlobalSignConfig,
    pub global_telegram: SharedGlobalTelegramConfig,
    pub orchestrator: Arc<BotOrchestrator>,
    pub qq_login: Arc<QqLoginManager>,
    pub tg_login: Arc<TelegramUserLoginManager>,
    pub logs: Arc<LogHub>,
    pub work_dir: PathBuf,
    pub web_dist: PathBuf,
    pub avatar_cache: DashMap<String, (String, Vec<u8>)>,
    pub http_client: reqwest::Client,
}
