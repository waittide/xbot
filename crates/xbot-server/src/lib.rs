mod auth_api;
mod bot_api;
mod ops_api;
mod state;
pub mod web_api;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock as StdRwLock};

use dashmap::DashMap;
use tokio::net::TcpListener;
use xbot_adapter_qq::{GlobalSignConfig, QqFactory, QqLoginManager};
use xbot_adapter_sandbox::SandboxFactory;
use xbot_adapter_telegram::{
    GlobalTelegramConfig, TelegramBotFactory, TelegramUserFactory, TelegramUserLoginManager,
};
use xbot_app::{BotOrchestrator, LifecycleCmd, ProtocolRegistry};
use xbot_infra::{AuthService, FileAccountRepository, GlobalSettingsStore, LogHub};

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
    ensure_work_dir(&opts.work_dir)?;
    let config_dir = opts.work_dir.join("config");
    let data_dir = opts.work_dir.join("data");

    let (auth, bootstrap_pwd) = AuthService::load_or_init(&config_dir)?;
    let settings = GlobalSettingsStore::load_or_init(&config_dir)?;
    let init_settings = settings.get();
    let global_sign = Arc::new(StdRwLock::new(GlobalSignConfig {
        sign_server_url: init_settings.qq.sign_server_url,
        sign_server_token: init_settings.qq.sign_server_token,
    }));
    let global_telegram = Arc::new(StdRwLock::new(GlobalTelegramConfig {
        api_id: init_settings.telegram.api_id,
        api_hash: init_settings.telegram.api_hash,
        proxy_url: init_settings.telegram.proxy_url,
        bot_api_base_url: init_settings.telegram.bot_api_base_url,
    }));

    let registry = ProtocolRegistry::new();
    registry.register(SandboxFactory);
    registry.register(QqFactory::with_global_sign(
        data_dir.clone(),
        Arc::clone(&global_sign),
    ));
    registry.register(TelegramBotFactory::new(
        data_dir.clone(),
        Arc::clone(&global_telegram),
    ));
    registry.register(TelegramUserFactory::new(
        data_dir.clone(),
        Arc::clone(&global_telegram),
    ));

    let qq_login = QqLoginManager::with_global_sign(data_dir.clone(), Arc::clone(&global_sign));
    let tg_login = TelegramUserLoginManager::new(data_dir.clone(), Arc::clone(&global_telegram));
    let repo = Arc::new(FileAccountRepository::new(data_dir, config_dir));
    let orchestrator = BotOrchestrator::new(repo, registry);
    let _ = orchestrator.manage(LifecycleCmd::RestoreSaved).await;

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
        settings,
        global_sign,
        global_telegram,
        orchestrator: Arc::clone(&orchestrator),
        qq_login,
        tg_login,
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
        wait_shutdown_signal().await;
        tracing::info!("Shutting down XBot instances and OneBot v11 adapters...");
    })
    .await
    .map_err(|e| format!("axum serve error: {e}"))?;

    let _ = orchestrator.manage(LifecycleCmd::ShutdownAll).await;
    Ok(())
}

/// 启动自检：确保工作目录及其下的 `config/`、`data/` 存在且当前运行用户可写。
///
/// 容器部署最常见的问题是挂载宿主机目录后属主与容器内运行用户（镜像固定为 uid/gid 1000）不一致；
/// 提前通过真实写入探针检测，可在进入 SQLite 或配置持久化前直接给出明确的授权提示。
fn ensure_work_dir(work_dir: &Path) -> Result<(), String> {
    ensure_writable_dir(work_dir)?;
    ensure_writable_dir(&work_dir.join("config"))?;
    ensure_writable_dir(&work_dir.join("data"))?;
    Ok(())
}

fn ensure_writable_dir(dir: &Path) -> Result<(), String> {
    const HINT: &str = concat!(
        "容器部署请确认挂载目录的属主与容器内运行用户一致（镜像内为 uid/gid 1000）：\n",
        "  mkdir -p <宿主机目录> && sudo chown -R 1000:1000 <宿主机目录>",
    );

    fs::create_dir_all(dir)
        .map_err(|e| format!("无法创建数据目录 {}: {e}\n{HINT}", dir.display()))?;

    let probe = dir.join(".write-probe");
    fs::write(&probe, b"")
        .map_err(|e| format!("数据目录 {} 不可写: {e}\n{HINT}", dir.display()))?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

/// 等待任一停机信号（Ctrl+C / Unix SIGTERM）。
async fn wait_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(e) => {
                tracing::warn!("failed to install SIGTERM handler: {e}");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("xbot_work_dir_{tag}_{}", rand::random::<u64>()))
    }

    #[test]
    fn ensure_work_dir_creates_dirs_without_leftover_probe() {
        let dir = temp_path("create");
        ensure_work_dir(&dir).unwrap();
        assert!(dir.join("config").is_dir());
        assert!(dir.join("data").is_dir());
        assert!(!dir.join(".write-probe").exists());
        assert!(!dir.join("config/.write-probe").exists());
        assert!(!dir.join("data/.write-probe").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ensure_work_dir_rejects_path_taken_by_file() {
        let path = temp_path("file");
        fs::write(&path, b"x").unwrap();

        let err = ensure_work_dir(&path).unwrap_err();
        assert!(err.contains("无法创建数据目录"), "{err}");
        assert!(err.contains("chown"), "{err}");

        fs::remove_file(&path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ensure_work_dir_rejects_readonly_dir() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_path("readonly");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();

        let res = ensure_work_dir(&dir);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_dir_all(&dir).unwrap();

        // root 忽略权限位写入仍会成功，非 root 下必须报不可写与 chown 提示
        if let Err(err) = res {
            assert!(err.contains("不可写"), "{err}");
            assert!(err.contains("chown"), "{err}");
        }
    }
}
