use std::path::PathBuf;
use std::sync::Arc;

use dashmap::DashMap;
use xbot_adapter_qq::QqLoginManager;
use xbot_app::BotOrchestrator;
use xbot_infra::{AuthService, LogHub};

pub struct WebAppState {
    pub auth: AuthService,
    pub orchestrator: Arc<BotOrchestrator>,
    pub qq_login: Arc<QqLoginManager>,
    pub logs: Arc<LogHub>,
    pub work_dir: PathBuf,
    pub web_dist: PathBuf,
    pub avatar_cache: DashMap<String, (String, Vec<u8>)>,
    pub http_client: reqwest::Client,
}
