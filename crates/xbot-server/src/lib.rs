pub mod web_api;

use std::path::PathBuf;
use std::sync::Arc;

use dashmap::DashMap;
use tokio::net::TcpListener;
use xbot_adapter_qq::{QqLoginManager, QqProtocolFactory};
use xbot_adapter_sandbox::SandboxProtocolFactory;
use xbot_app::{BotOrchestrator, ProtocolRegistry};
use xbot_infra::{AuthService, FileAccountRepository, LogHub};

use crate::web_api::{WebAppState, build_web_router};

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub host: String,
    pub port: u16,
    pub work_dir: PathBuf,
    pub web_dist: PathBuf,
}

pub async fn run_server(opts: ServerOptions) -> Result<(), String> {
    let log_hub = LogHub::init_global();
    let config_dir = opts.work_dir.join("config");
    let data_dir = opts.work_dir.join("data");

    let (auth, bootstrap_pwd) = AuthService::load_or_init(&config_dir)?;

    // Register pluggable Southbound protocol adapters into DDD Application Registry
    let registry = ProtocolRegistry::new();
    registry.register(SandboxProtocolFactory);
    registry.register(QqProtocolFactory::new(data_dir.clone()));

    let qq_login = QqLoginManager::new(data_dir.clone());
    let repo = Arc::new(FileAccountRepository::new(data_dir, config_dir));
    let orchestrator = BotOrchestrator::new(repo, registry);
    orchestrator.restore_saved_accounts().await;

    let bind_addr = format!("{}:{}", opts.host, opts.port);
    let listener = TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| format!("failed to bind XBot Web Server on {bind_addr}: {e}"))?;
    let local_addr = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or(bind_addr);

    tracing::info!("=========================================================");
    tracing::info!("  XBot · Pluggable DDD OneBot v11 Gateway & Web Console  ");
    tracing::info!("  Web Console: http://{}", local_addr);
    if let Some(pwd) = bootstrap_pwd {
        eprintln!("=========================================================");
        eprintln!("  Initial Admin Password: {pwd}");
        eprintln!("  Please sign in and update your password in Settings.");
        eprintln!("=========================================================");
        tracing::warn!(
            "  Initial admin password generated (printed to stderr only). Please sign in and update your password in Settings."
        );
    }
    tracing::info!("=========================================================");

    let state = Arc::new(WebAppState {
        auth,
        orchestrator: Arc::clone(&orchestrator),
        qq_login,
        logs: log_hub,
        work_dir: opts.work_dir,
        web_dist: opts.web_dist,
        avatar_cache: DashMap::new(),
        http_client: reqwest::Client::new(),
    });

    let app = build_web_router(state);

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("Shutting down XBot instances and OneBot v11 adapters...");
    })
    .await
    .map_err(|e| format!("axum serve error: {e}"))?;

    orchestrator.shutdown_all().await;
    Ok(())
}
