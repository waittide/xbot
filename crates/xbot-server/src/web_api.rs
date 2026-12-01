use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware;
use axum::routing::get;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};

use crate::{auth_api, bot_api, ops_api};

pub use crate::state::WebAppState;

fn build_cors_layer() -> Option<CorsLayer> {
    let raw = std::env::var("XBOT_CORS_ORIGIN").ok()?;
    let origins: Vec<HeaderValue> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "*")
        .filter_map(|s| HeaderValue::from_str(s).ok())
        .collect();
    if origins.is_empty() {
        return None;
    }
    Some(
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(origins))
            .allow_methods([
                Method::GET,
                Method::POST,
                Method::PUT,
                Method::DELETE,
                Method::OPTIONS,
            ])
            .allow_headers([
                header::CONTENT_TYPE,
                header::AUTHORIZATION,
                HeaderName::from_static("x-xbot-token"),
            ])
            .allow_credentials(true),
    )
}

pub fn build_web_router(state: Arc<WebAppState>) -> Router {
    let public_api = auth_api::public_routes();
    let protected_api = auth_api::protected_routes()
        .merge(bot_api::routes())
        .merge(ops_api::routes())
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            auth_api::require_web_auth,
        ));

    let index_file = state.web_dist.join("index.html");
    let mut app = Router::new()
        .merge(public_api)
        .merge(protected_api)
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(Arc::clone(&state));

    if let Some(cors) = build_cors_layer() {
        app = app.layer(cors);
    }

    if index_file.is_file() {
        let spa = ServeDir::new(&state.web_dist).not_found_service(ServeFile::new(index_file));
        app.fallback_service(spa)
    } else {
        app.fallback(get(|| async {
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                "<!doctype html><html><body style='font-family:sans-serif;padding:2rem'>\
                 <h2>XBot Web Backend Running</h2>\
                 <p>Build frontend assets in <code>web/</code> via <code>pnpm run build</code>.</p>\
                 </body></html>",
            )
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::net::SocketAddr;
    use std::sync::RwLock as StdRwLock;
    use std::time::Duration;

    use super::*;
    use dashmap::DashMap;
    use serde_json::{Value, json};
    use tokio::net::TcpListener;
    use xbot_adapter_qq::{GlobalSignConfig, QqFactory, QqLoginManager};
    use xbot_adapter_sandbox::SandboxFactory;
    use xbot_adapter_telegram::{
        GlobalTelegramConfig, TelegramBotFactory, TelegramUserFactory, TelegramUserLoginManager,
    };
    use xbot_app::{BotOrchestrator, LifecycleCmd, ProtocolRegistry};
    use xbot_infra::{AuthService, FileAccountRepository, GlobalSettingsStore, LogHub};

    #[tokio::test]
    async fn test_xbot_multi_protocol_registry_and_onebot_pipeline() {
        let tmp = std::env::temp_dir().join(format!("xbot_e2e_test_{}", rand::random::<u32>()));
        let cfg_dir = tmp.join("config");
        let data_dir = tmp.join("data");
        let dist_dir = tmp.join("web_dist");
        fs::create_dir_all(dist_dir.join("assets")).unwrap();
        fs::write(
            dist_dir.join("index.html"),
            "<!doctype html><html><head><title>XBot</title></head>\
             <body><div id=\"app\"></div></body></html>",
        )
        .unwrap();

        let (auth, bootstrap_pwd) = AuthService::load_or_init(&cfg_dir).unwrap();
        let settings = GlobalSettingsStore::load_or_init(&cfg_dir).unwrap();
        let global_sign = Arc::new(StdRwLock::new(GlobalSignConfig::default()));
        let global_telegram = Arc::new(StdRwLock::new(GlobalTelegramConfig::default()));
        let pwd = bootstrap_pwd.unwrap();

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
        let tg_login =
            TelegramUserLoginManager::new(data_dir.clone(), Arc::clone(&global_telegram));
        let repo = Arc::new(FileAccountRepository::new(data_dir, cfg_dir));
        let orchestrator = BotOrchestrator::new(repo, registry);
        let logs = LogHub::new_standalone();

        let state = Arc::new(WebAppState {
            auth,
            settings,
            global_sign,
            global_telegram,
            orchestrator: Arc::clone(&orchestrator),
            qq_login,
            tg_login,
            logs,
            work_dir: tmp.clone(),
            web_dist: dist_dir,
            avatar_cache: DashMap::new(),
            http_client: reqwest::Client::new(),
        });
        let router = build_web_router(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let web_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ob_port = probe.local_addr().unwrap().port();
        drop(probe);

        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{web_port}");

        // 1. SPA `/` & `/debug` serve `web_dist/index.html`
        let spa_html = client
            .get(format!("{base}/debug"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(spa_html.contains("<title>XBot</title>"));

        // 2. Login
        let login_res: Value = client
            .post(format!("{base}/api/login"))
            .json(&json!({ "password": pwd }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(login_res["mustChangePassword"], true);
        let token = login_res["token"].as_str().unwrap().to_string();

        // 3. Query registered DDD southbound protocols (`sandbox` + `qq`) - GET is allowed while mustChangePassword=true
        let protos_res: Value = client
            .get(format!("{base}/api/protocols"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let protos_list = protos_res["list"].as_array().unwrap();
        assert_eq!(protos_list.len(), 4);
        assert!(protos_list.iter().any(|p| p["id"] == "telegram-bot"));
        assert!(protos_list.iter().any(|p| p["id"] == "telegram-user"));
        let qq_proto = protos_list.iter().find(|p| p["id"] == "qq").unwrap();
        assert_eq!(qq_proto["implemented"], true);
        assert_eq!(qq_proto["displayName"], "QQ (NTQQ Linux/PC)");

        // 3b. Verify mutating endpoints return 403 Forbidden while mustChangePassword=true
        let blocked_resp = client
            .post(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "protocol": "sandbox",
                "botId": 99999,
                "nickname": "Blocked",
                "autoConnect": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked_resp.status(), StatusCode::FORBIDDEN);
        let blocked_json: Value = blocked_resp.json().await.unwrap();
        assert_eq!(blocked_json["success"], false);
        assert_eq!(blocked_json["mustChangePassword"], true);

        // 3c. Change initial admin password via `/api/auth/change-password`
        let chg_resp = client
            .post(format!("{base}/api/auth/change-password"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "oldPassword": pwd,
                "newPassword": "NewAdminPassword#2026"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(chg_resp.status(), StatusCode::OK);
        let chg_json: Value = chg_resp.json().await.unwrap();
        assert_eq!(chg_json["success"], true);

        // 4. Create offline QQ account (`autoConnect: false` -> `"offline"`) and missing-keystore QQ account (`autoConnect: true` -> `"error"`)
        let qq_offline_res: Value = client
            .post(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "protocol": "qq",
                "botId": 10000,
                "nickname": "QQ-Offline",
                "autoConnect": false,
                "settings": {
                    "subProtocol": "Linux",
                    "deviceName": "XBot-Linux",
                    "signServerUrl": "http://127.0.0.1:13006/sign/sec-sign",
                    "signServerToken": "plain_bearer_token_do_not_leak",
                    "secret": "webhook_secret_do_not_leak"
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(qq_offline_res["success"], true);
        assert_eq!(qq_offline_res["account"]["protocol"], "qq");
        assert_eq!(qq_offline_res["account"]["protocolImplemented"], true);
        assert_eq!(qq_offline_res["account"]["status"], "offline");
        assert_eq!(
            qq_offline_res["account"]["settings"]["signServerUrl"],
            "http://127.0.0.1:13006/sign/sec-sign"
        );
        assert_eq!(
            qq_offline_res["account"]["settings"]["signServerToken"],
            "[REDACTED]"
        );
        assert_eq!(
            qq_offline_res["account"]["settings"]["secret"],
            "[REDACTED]"
        );

        let accounts_list_res: Value = client
            .get(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let qq_offline_in_list = accounts_list_res["list"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["botId"] == "10000")
            .expect("offline qq account listed");
        assert_eq!(
            qq_offline_in_list["settings"]["signServerToken"],
            "[REDACTED]"
        );
        assert_eq!(
            orchestrator
                .saved_account(10000, "qq")
                .unwrap()
                .2
                .get("signServerToken")
                .and_then(Value::as_str),
            Some("plain_bearer_token_do_not_leak")
        );

        let qq_res: Value = client
            .post(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "protocol": "qq",
                "botId": 10001,
                "nickname": "QQ-NoKeystore",
                "autoConnect": true,
                "settings": { "subProtocol": "Linux" }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(qq_res["success"], true);
        assert_eq!(qq_res["account"]["protocol"], "qq");
        assert_eq!(qq_res["account"]["protocolImplemented"], true);
        assert_eq!(qq_res["account"]["status"], "error");

        // 5. Create Sandbox account and hot-reload OneBot v11 HTTP server
        let sb_res: Value = client
            .post(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "protocol": "sandbox",
                "botId": 10086777,
                "nickname": "XBot-Sandbox",
                "autoConnect": true
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sb_res["account"]["status"], "online");

        let cfg_res: Value = client
            .post(format!("{base}/api/config/10086777"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "networks": {
                    "httpServers": [{
                        "name": "xbot-http",
                        "enabled": true,
                        "host": "127.0.0.1",
                        "port": ob_port,
                        "path": "/",
                        "enableWebSocket": false,
                        "enableSse": true,
                        "maxPayloadBytes": 10485760,
                        "accessToken": "xbot_secret",
                        "messageFormat": "array",
                        "reportSelfMessage": false
                    }],
                    "httpClients": [],
                    "wsServers": [],
                    "wsClients": []
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cfg_res["applied"], true);

        // 6. Call live Northbound OneBot v11 HTTP endpoint
        let ob_base = format!("http://127.0.0.1:{ob_port}");
        let send_res: Value = client
            .post(format!("{ob_base}/send_group_msg"))
            .bearer_auth("xbot_secret")
            .json(&json!({
                "group_id": 888_001,
                "message": "[CQ:at,qq=20001] XBot DDD 网关消息"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(send_res["retcode"], 0);

        let _ = orchestrator.manage(LifecycleCmd::ShutdownAll).await;
        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_web_security_rate_limit_totp_disable_limits_logout_and_avatar_csp() {
        let tmp = std::env::temp_dir().join(format!("xbot_sec_test_{}", rand::random::<u32>()));
        let cfg_dir = tmp.join("config");
        let data_dir = tmp.join("data");
        let dist_dir = tmp.join("web_dist");
        fs::create_dir_all(&dist_dir).unwrap();

        let (auth, bootstrap_pwd) = AuthService::load_or_init(&cfg_dir).unwrap();
        let settings = GlobalSettingsStore::load_or_init(&cfg_dir).unwrap();
        let global_sign = Arc::new(StdRwLock::new(GlobalSignConfig::default()));
        let global_telegram = Arc::new(StdRwLock::new(GlobalTelegramConfig::default()));
        let pwd = bootstrap_pwd.unwrap();

        let registry = ProtocolRegistry::new();
        registry.register(SandboxFactory);
        let qq_login = QqLoginManager::new(data_dir.clone());
        let tg_login =
            TelegramUserLoginManager::new(data_dir.clone(), Arc::clone(&global_telegram));
        let repo = Arc::new(FileAccountRepository::new(data_dir, cfg_dir));
        let orchestrator = BotOrchestrator::new(repo, registry);
        let logs = LogHub::new_standalone();

        let state = Arc::new(WebAppState {
            auth,
            settings,
            global_sign,
            global_telegram,
            orchestrator: Arc::clone(&orchestrator),
            qq_login,
            tg_login,
            logs,
            work_dir: tmp.clone(),
            web_dist: dist_dir,
            avatar_cache: DashMap::new(),
            http_client: reqwest::Client::new(),
        });
        let router = build_web_router(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let web_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{web_port}");

        // 1. Default restrictive CORS emits no wildcard Access-Control-Allow-Origin
        let status_resp = client
            .get(format!("{base}/api/status"))
            .header("Origin", "https://evil.example")
            .send()
            .await
            .unwrap();
        assert!(
            status_resp
                .headers()
                .get("access-control-allow-origin")
                .is_none()
        );

        // 2. Login and change initial password so protected POST endpoints are unlocked
        let login_res: Value = client
            .post(format!("{base}/api/login"))
            .json(&json!({ "password": pwd }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let token = login_res["token"].as_str().unwrap().to_string();

        let new_pwd = "SecTestPassword#2026";
        let chg = client
            .post(format!("{base}/api/auth/change-password"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "oldPassword": pwd, "newPassword": new_pwd }))
            .send()
            .await
            .unwrap();
        assert_eq!(chg.status(), StatusCode::OK);

        // 3. Body size limits: >64 KiB rejected on standard JSON endpoint (413), >64 KiB allowed on /api/debug/upload
        let big_str = "A".repeat(80 * 1024);
        let too_large_resp = client
            .post(format!("{base}/api/auth/check-strength"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "password": big_str }))
            .send()
            .await
            .unwrap();
        assert_eq!(too_large_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let upload_bytes = vec![0x42u8; 100 * 1024];
        let upload_resp = client
            .post(format!("{base}/api/debug/upload?filename=test.bin"))
            .header("X-XBot-Token", &token)
            .body(upload_bytes)
            .send()
            .await
            .unwrap();
        assert_eq!(upload_resp.status(), StatusCode::OK);

        // 4. Avatar SVG escapes XML characters and sets strict CSP header
        let avatar_resp = client
            .get(format!("{base}/avatar/id%3C%22"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(avatar_resp.status(), StatusCode::OK);
        assert_eq!(
            avatar_resp
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("default-src 'none'; style-src 'unsafe-inline'")
        );
        let svg_body = avatar_resp.text().await.unwrap();
        assert!(svg_body.contains("&lt;&quot;"));
        assert!(!svg_body.contains("<\""));

        // 5. POST /api/auth/totp/disable requires valid password or non-replayed TOTP code (400 otherwise)
        let dis_empty = client
            .post(format!("{base}/api/auth/totp/disable"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(dis_empty.status(), StatusCode::BAD_REQUEST);

        let dis_bad = client
            .post(format!("{base}/api/auth/totp/disable"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "password": "wrong" }))
            .send()
            .await
            .unwrap();
        assert_eq!(dis_bad.status(), StatusCode::BAD_REQUEST);

        let dis_ok = client
            .post(format!("{base}/api/auth/totp/disable"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "password": new_pwd }))
            .send()
            .await
            .unwrap();
        assert_eq!(dis_ok.status(), StatusCode::OK);

        // 6. Logout clears xbot_avatar_session cookie with Max-Age=0 and invalidates session
        let logout_resp = client
            .post(format!("{base}/api/logout"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(logout_resp.status(), StatusCode::OK);
        let set_cookie = logout_resp
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        assert!(set_cookie.contains("xbot_avatar_session="));
        assert!(set_cookie.contains("Max-Age=0"));

        let after_logout = client
            .get(format!("{base}/api/auth/state"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);

        // 7. Spoofed X-Forwarded-For headers do NOT bypass peer-IP rate limiting when XBOT_TRUST_PROXY is unset
        for idx in 0..5 {
            let r = client
                .post(format!("{base}/api/login"))
                .header("X-Forwarded-For", format!("203.0.113.{idx}"))
                .json(&json!({ "password": "wrong_password" }))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        }
        let blocked_login = client
            .post(format!("{base}/api/login"))
            .header("X-Forwarded-For", "198.51.100.99")
            .json(&json!({ "password": new_pwd }))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked_login.status(), StatusCode::TOO_MANY_REQUESTS);

        let _ = orchestrator.manage(LifecycleCmd::ShutdownAll).await;
        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_qq_protocol_session_mounting_remount_and_login_endpoints() {
        use xbot_adapter_sandbox::SandboxSession;
        use xbot_domain::ProtocolSession;

        let tmp = std::env::temp_dir().join(format!("xbot_qq_api_test_{}", rand::random::<u32>()));
        let cfg_dir = tmp.join("config");
        let data_dir = tmp.join("data");
        let dist_dir = tmp.join("web_dist");
        fs::create_dir_all(&dist_dir).unwrap();

        // Pick a local closed port so MSF connect failures return immediately without external network I/O
        let closed_probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_msf_addr = closed_probe.local_addr().unwrap().to_string();
        drop(closed_probe);

        let (auth, bootstrap_pwd) = AuthService::load_or_init(&cfg_dir).unwrap();
        let pwd = bootstrap_pwd.unwrap();

        let registry = ProtocolRegistry::new();
        registry.register(SandboxFactory);
        registry.register(QqFactory::new(data_dir.clone()));
        let global_telegram = Arc::new(StdRwLock::new(GlobalTelegramConfig::default()));
        registry.register(TelegramBotFactory::new(
            data_dir.clone(),
            Arc::clone(&global_telegram),
        ));
        registry.register(TelegramUserFactory::new(
            data_dir.clone(),
            Arc::clone(&global_telegram),
        ));

        let qq_login = QqLoginManager::with_options(
            data_dir.clone(),
            Duration::from_secs(300),
            32,
            Some(closed_msf_addr),
            None,
        );
        let tg_login =
            TelegramUserLoginManager::new(data_dir.clone(), Arc::clone(&global_telegram));
        let settings = GlobalSettingsStore::load_or_init(&cfg_dir).unwrap();
        let global_sign = Arc::new(StdRwLock::new(GlobalSignConfig::default()));
        let repo = Arc::new(FileAccountRepository::new(data_dir, cfg_dir));
        let orchestrator = BotOrchestrator::new(repo, registry);
        let logs = LogHub::new_standalone();

        let state = Arc::new(WebAppState {
            auth,
            settings,
            global_sign,
            global_telegram,
            orchestrator: Arc::clone(&orchestrator),
            qq_login,
            tg_login,
            logs,
            work_dir: tmp.clone(),
            web_dist: dist_dir,
            avatar_cache: DashMap::new(),
            http_client: reqwest::Client::new(),
        });
        let router = build_web_router(Arc::clone(&state));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let web_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let ob_probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ob_port = ob_probe.local_addr().unwrap().port();
        drop(ob_probe);

        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{web_port}");

        // 1. Login and verify /api/protocols advertises qq (implemented: true) with expected fields
        let login_res: Value = client
            .post(format!("{base}/api/login"))
            .json(&json!({ "password": pwd }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let token = login_res["token"].as_str().unwrap().to_string();

        let protos: Value = client
            .get(format!("{base}/api/protocols"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let qq_desc = protos["list"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "qq")
            .expect("qq protocol registered");
        assert_eq!(qq_desc["implemented"], true);
        assert_eq!(qq_desc["displayName"], "QQ (NTQQ Linux/PC)");
        assert_eq!(qq_desc["badge"], "Linux / PC");
        let field_keys: Vec<&str> = qq_desc["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["key"].as_str())
            .collect();
        assert_eq!(
            field_keys,
            vec![
                "subProtocol",
                "signServerUrl",
                "signServerToken",
                "deviceName"
            ]
        );

        // 2. Verify must_change_password blocks mutating QQ login routes AND sensitive GET/TOTP routes with 403 Forbidden
        let blocked_qr = client
            .post(format!("{base}/api/accounts/qq/qrcode/start"))
            .header("X-XBot-Token", &token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked_qr.status(), StatusCode::FORBIDDEN);

        for blocked_get in [
            "/api/config/10000",
            "/api/debug/stream",
            "/api/logs/export/trace",
            "/api/accounts/qq/qrcode/sid_test",
        ] {
            let resp = client
                .get(format!("{base}{blocked_get}"))
                .header("X-XBot-Token", &token)
                .send()
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "{blocked_get} must be blocked while must_change_password=true"
            );
        }
        let blocked_totp_begin = client
            .post(format!("{base}/api/auth/totp/begin"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(blocked_totp_begin.status(), StatusCode::FORBIDDEN);

        // Unlock by updating initial admin password
        let chg = client
            .post(format!("{base}/api/auth/change-password"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "oldPassword": pwd,
                "newPassword": "QqIntegrationPwd#2026"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(chg.status(), StatusCode::OK);

        // 3. Verify invalid inputs & missing/unreachable QR and password login sessions return clean errors
        let bad_qr_id = client
            .post(format!("{base}/api/accounts/qq/qrcode/start"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "botId": -1 }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_qr_id.status(), StatusCode::BAD_REQUEST);
        let bad_qr_json: Value = bad_qr_id.json().await.unwrap();
        assert_eq!(bad_qr_json["success"], false);

        let unreach_qr = client
            .post(format!("{base}/api/accounts/qq/qrcode/start"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "subProtocol": "Linux" }))
            .send()
            .await
            .unwrap();
        assert_eq!(unreach_qr.status(), StatusCode::BAD_GATEWAY);
        let unreach_qr_json: Value = unreach_qr.json().await.unwrap();
        assert_eq!(unreach_qr_json["success"], false);

        let missing_qr = client
            .get(format!("{base}/api/accounts/qq/qrcode/missing_qr_sid"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(missing_qr.status(), StatusCode::NOT_FOUND);
        let missing_qr_json: Value = missing_qr.json().await.unwrap();
        assert_eq!(missing_qr_json["success"], false);
        assert_eq!(missing_qr_json["sessionId"], "missing_qr_sid");
        assert_eq!(missing_qr_json["state"], "error");

        let bad_pwd = client
            .post(format!("{base}/api/accounts/qq/password/start"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "uin": 0, "password": "" }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_pwd.status(), StatusCode::BAD_REQUEST);
        let bad_pwd_json: Value = bad_pwd.json().await.unwrap();
        assert_eq!(bad_pwd_json["success"], false);
        assert_eq!(bad_pwd_json["state"], "failed");

        let empty_captcha = client
            .post(format!(
                "{base}/api/accounts/qq/password/missing_pwd_sid/captcha"
            ))
            .header("X-XBot-Token", &token)
            .json(&json!({ "ticket": "", "randStr": "@abc" }))
            .send()
            .await
            .unwrap();
        assert_eq!(empty_captcha.status(), StatusCode::BAD_REQUEST);

        let missing_captcha = client
            .post(format!(
                "{base}/api/accounts/qq/password/missing_pwd_sid/captcha"
            ))
            .header("X-XBot-Token", &token)
            .json(&json!({ "ticket": "t_123", "randStr": "@abc" }))
            .send()
            .await
            .unwrap();
        assert_eq!(missing_captcha.status(), StatusCode::NOT_FOUND);
        let missing_captcha_json: Value = missing_captcha.json().await.unwrap();
        assert_eq!(missing_captcha_json["success"], false);
        assert_eq!(missing_captcha_json["state"], "failed");

        let missing_poll = client
            .get(format!(
                "{base}/api/accounts/qq/password/missing_pwd_sid/poll"
            ))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(missing_poll.status(), StatusCode::NOT_FOUND);
        let missing_poll_json: Value = missing_poll.json().await.unwrap();
        assert_eq!(missing_poll_json["success"], false);
        assert_eq!(missing_poll_json["state"], "failed");

        // 4. Verify MountAuth mounts & re-mounts while preserving OneBot gateway config
        let sess1 = SandboxSession::new(600_123_456, "QQ-Initial".to_string(), 888_001);
        sess1.set_online(true).await.unwrap();
        let mounted = orchestrator
            .manage(LifecycleCmd::MountAuth {
                bot_id: 600_123_456,
                nickname: "QQ-Initial".to_string(),
                protocol: "qq".to_string(),
                auto_connect: true,
                settings: json!({ "subProtocol": "Linux", "deviceName": "XBot-Linux" }),
                session: sess1.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(mounted.bot_id, "600123456");
        assert_eq!(mounted.status, "online");
        assert_eq!(mounted.protocol, "qq");
        assert!(mounted.protocol_implemented);

        let cfg_res: Value = client
            .post(format!("{base}/api/config/600123456"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "networks": {
                    "httpServers": [{
                        "name": "qq-ob-http",
                        "enabled": true,
                        "host": "127.0.0.1",
                        "port": ob_port,
                        "path": "/",
                        "enableWebSocket": false,
                        "enableSse": false,
                        "maxPayloadBytes": 1048576,
                        "accessToken": "qq_remount_secret",
                        "messageFormat": "array",
                        "reportSelfMessage": false
                    }],
                    "httpClients": [],
                    "wsServers": [],
                    "wsClients": []
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cfg_res["applied"], true);

        let ob_base = format!("http://127.0.0.1:{ob_port}");
        let info1: Value = client
            .post(format!("{ob_base}/get_login_info"))
            .bearer_auth("qq_remount_secret")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(info1["retcode"], 0);
        assert_eq!(info1["data"]["nickname"], "QQ-Initial");

        // Re-mount a refreshed session on the same bot_id and verify old session shuts down while OneBot config stays live
        let sess2 = SandboxSession::new(600_123_456, "QQ-ReloggedIn".to_string(), 888_001);
        sess2.set_online(true).await.unwrap();
        let remounted = orchestrator
            .manage(LifecycleCmd::MountAuth {
                bot_id: 600_123_456,
                nickname: "QQ-ReloggedIn".to_string(),
                protocol: "qq".to_string(),
                auto_connect: true,
                settings: json!({ "subProtocol": "MacOs", "deviceName": "XBot-MacOs" }),
                session: sess2,
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(remounted.status, "online");
        assert_eq!(remounted.nickname, "QQ-ReloggedIn");
        assert!(!sess1.state().online);

        let info2: Value = client
            .post(format!("{ob_base}/get_login_info"))
            .bearer_auth("qq_remount_secret")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(info2["retcode"], 0);
        assert_eq!(info2["data"]["nickname"], "QQ-ReloggedIn");

        // 5. Verify cached raster avatar response on /avatar/{id}
        state.avatar_cache.insert(
            "600123456".to_string(),
            ("image/jpeg".to_string(), vec![0xff, 0xd8, 0xff, 0xd9]),
        );
        let cached_av = client
            .get(format!("{base}/avatar/600123456"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(cached_av.status(), StatusCode::OK);
        assert_eq!(
            cached_av
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("image/jpeg")
        );
        assert_eq!(
            cached_av.bytes().await.unwrap().as_ref(),
            &[0xff, 0xd8, 0xff, 0xd9]
        );

        // 6. Verify Global Settings API (GET/POST /api/settings/global) updates live shared global_sign
        let init_global: Value = client
            .get(format!("{base}/api/settings/global"))
            .header("X-XBot-Token", &token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(init_global["qq"]["signServerUrl"], "");

        let saved_global: Value = client
            .post(format!("{base}/api/settings/global"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "qq": {
                    "signServerUrl": "http://ntqq-sign:8080/api/sign",
                    "signServerToken": "global_secret_tok"
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(saved_global["success"], true);
        assert_eq!(
            saved_global["qq"]["effectiveSignServerUrl"],
            "http://ntqq-sign:8080/api/sign"
        );
        assert_eq!(saved_global["qq"]["effectiveSource"], "global");
        assert_eq!(saved_global["qq"]["signServerToken"], "[REDACTED]");
        assert_eq!(saved_global["qq"]["hasSignServerToken"], true);
        {
            let live = state.global_sign.read().unwrap();
            assert_eq!(live.sign_server_url, "http://ntqq-sign:8080/api/sign");
            assert_eq!(live.sign_server_token, "global_secret_tok");
        }

        // 7. Verify PUT /api/accounts/{id} updates a single instance cleanly
        let put_acc: Value = client
            .put(format!("{base}/api/accounts/600123456"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "autoConnect": false
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(put_acc["success"], true);
        assert_eq!(put_acc["account"]["autoConnect"], false);

        // 8. Verify duplicate gateway node name validation returns 400
        let dup_cfg = client
            .post(format!("{base}/api/config/600123456"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "networks": {
                    "httpServers": [
                        { "name": "dup", "enabled": false, "host": "127.0.0.1", "port": 18081, "path": "/" },
                        { "name": "dup", "enabled": false, "host": "127.0.0.1", "port": 18082, "path": "/" }
                    ],
                    "httpClients": [],
                    "wsServers": [],
                    "wsClients": []
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(dup_cfg.status(), StatusCode::BAD_REQUEST);

        // 9. Verify Telegram global settings API & telegram-bot/telegram-user registration & login validation
        let saved_tg: Value = client
            .post(format!("{base}/api/settings/global"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "telegram": {
                    "apiId": 2040,
                    "apiHash": "b18441a1ff607e10a989891a5462e627",
                    "proxyUrl": "socks5://127.0.0.1:1080",
                    "botApiBaseUrl": "https://tg-proxy.example.com/"
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(saved_tg["success"], true);
        assert_eq!(saved_tg["telegram"]["apiId"], 2040);
        assert_eq!(saved_tg["telegram"]["apiHash"], "[REDACTED]");
        assert_eq!(saved_tg["telegram"]["hasApiHash"], true);
        assert_eq!(saved_tg["telegram"]["effectiveApiSource"], "global");
        assert_eq!(
            saved_tg["telegram"]["effectiveBotApiBaseUrl"],
            "https://tg-proxy.example.com"
        );
        {
            let live = state.global_telegram.read().unwrap();
            assert_eq!(live.api_id, 2040);
            assert_eq!(live.api_hash, "b18441a1ff607e10a989891a5462e627");
        }

        // Create telegram-bot without manual botId -> auto-extracts numeric prefix from botToken & redacts secret
        let tg_bot_created: Value = client
            .post(format!("{base}/api/accounts"))
            .header("X-XBot-Token", &token)
            .json(&json!({
                "protocol": "telegram-bot",
                "nickname": "MyTgBot",
                "autoConnect": false,
                "settings": {
                    "botToken": "7123456789:AAH_super_secret_token"
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(tg_bot_created["success"], true);
        assert_eq!(tg_bot_created["account"]["botId"], "7123456789");
        assert_eq!(
            tg_bot_created["account"]["settings"]["botToken"],
            "[REDACTED]"
        );

        // Telegram user phone start rejects invalid phone cleanly with 400
        let bad_phone = client
            .post(format!("{base}/api/accounts/telegram/phone/start"))
            .header("X-XBot-Token", &token)
            .json(&json!({ "phone": "123" }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_phone.status(), StatusCode::BAD_REQUEST);

        let _ = orchestrator.manage(LifecycleCmd::ShutdownAll).await;
        let _ = fs::remove_dir_all(&tmp);
    }
}
