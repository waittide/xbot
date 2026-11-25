pub mod auth;
pub mod logging;
pub mod manager;
pub mod system;
pub mod webui;

use std::path::PathBuf;
use std::sync::Arc;

use tokio::net::TcpListener;

use crate::auth::AuthService;
use crate::logging::LogHub;
use crate::manager::BotManager;
use crate::webui::{AppState, build_webui_router};

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub host: String,
    pub port: u16,
    pub work_dir: PathBuf,
    pub webui_dist: PathBuf,
}

pub async fn run_server(opts: ServerOptions) -> Result<(), String> {
    let log_hub = LogHub::init_global();
    let config_dir = opts.work_dir.join("config");
    let data_dir = opts.work_dir.join("data");

    let (auth, bootstrap_pwd) = AuthService::load_or_init(&config_dir)?;
    let manager = BotManager::new(data_dir.clone(), config_dir.clone());
    manager
        .set_sign_url(Some(auth.get_global_config().sign_url))
        .await;
    manager.restore_saved_accounts().await;

    let bind_addr = format!("{}:{}", opts.host, opts.port);
    let listener = TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| format!("failed to bind WebUI on {bind_addr}: {e}"))?;
    let local_addr = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or(bind_addr);

    tracing::info!("=========================================================");
    tracing::info!("  ntqq_protocol_rs (Lagrange NTQQ + SnowLuma OneBot v11) ");
    tracing::info!("  WebUI Console: http://{}", local_addr);
    if let Some(pwd) = bootstrap_pwd {
        tracing::warn!("  Initial WebUI Password: {}", pwd);
        tracing::warn!("  Please sign in and update your password in Settings.");
    }
    tracing::info!("=========================================================");

    let state = Arc::new(AppState {
        auth,
        manager: Arc::clone(&manager),
        logs: log_hub,
        work_dir: opts.work_dir,
        webui_dist: opts.webui_dist,
        avatar_cache: dashmap::DashMap::new(),
        http_client: reqwest::Client::new(),
    });

    let app = build_webui_router(state);

    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("Shutting down all bot instances and OneBot adapters...");
        })
        .await
        .map_err(|e| format!("axum serve error: {e}"))?;

    manager.shutdown_all().await;
    Ok(())
}
