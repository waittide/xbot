use std::sync::Arc;

use serde_json::Value;
use tokio::sync::{RwLock, broadcast};
use xbot_domain::{MessageStorePort, ProtocolSession};

use crate::adapters::{AdapterManager, ReloadReport, StatusNotifier};
use crate::config::OneBotConfig;
use crate::engine::Engine;
use crate::types::{AdapterStatus, ApiResponse, WireFrame};

pub struct OneBotRuntime {
    config: RwLock<OneBotConfig>,
    engine: Arc<Engine>,
    adapters: AdapterManager,
}

impl OneBotRuntime {
    pub fn new(
        session: Arc<dyn ProtocolSession>,
        store: Arc<dyn MessageStorePort>,
        initial_config: OneBotConfig,
        debug_tx: broadcast::Sender<WireFrame>,
    ) -> Arc<Self> {
        Self::with_status_notifier(session, store, initial_config, debug_tx, Arc::new(|| {}))
    }

    pub fn with_status_notifier(
        session: Arc<dyn ProtocolSession>,
        store: Arc<dyn MessageStorePort>,
        initial_config: OneBotConfig,
        debug_tx: broadcast::Sender<WireFrame>,
        on_status_change: StatusNotifier,
    ) -> Arc<Self> {
        let engine = Engine::new(session, store, &initial_config, debug_tx);
        Arc::new(Self {
            config: RwLock::new(initial_config),
            engine,
            adapters: AdapterManager::new(on_status_change),
        })
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<Value> {
        self.engine.subscribe_events()
    }

    pub async fn invoke_action(
        &self,
        action: &str,
        params: Value,
        echo: Option<Value>,
    ) -> ApiResponse {
        self.engine.invoke(action, params, echo).await
    }

    pub async fn get_config(&self) -> OneBotConfig {
        self.config.read().await.clone()
    }

    pub async fn apply_config(&self, new_cfg: OneBotConfig) -> Vec<String> {
        self.apply_config_detailed(new_cfg).await.errors
    }

    pub async fn apply_config_detailed(&self, new_cfg: OneBotConfig) -> ReloadReport {
        self.engine.apply_policy(&new_cfg).await;
        let report = self.adapters.reload(&self.engine, &new_cfg).await;
        *self.config.write().await = new_cfg;
        report
    }

    pub fn adapter_statuses(&self) -> Vec<AdapterStatus> {
        self.adapters.statuses_snapshot()
    }

    pub async fn shutdown(&self) {
        self.engine.stop().await;
        self.adapters.stop_all().await;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::config::{HttpServerConfig, MessageFormat, NetworkConfigs, WsRole, WsServerConfig};
    use crate::engine::redact_wire_response;
    use futures_util::{SinkExt, StreamExt};
    use serde_json::json;
    use tokio::net::TcpListener;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use xbot_adapter_sandbox::SandboxSession;
    use xbot_domain::{
        DomainEvent, GroupRole, InboundMessage, MessageElement, StoreQuery, StoreRead,
    };
    use xbot_infra::SqliteMessageStore;

    async fn pick_free_port() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    }

    fn msg_count(store: &Arc<dyn MessageStorePort>) -> u64 {
        match store.read(StoreQuery::Stats).unwrap() {
            StoreRead::Stats(s) => s.message_count,
            _ => 0,
        }
    }

    #[tokio::test]
    async fn test_onebot_http_and_ws_end_to_end() {
        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_001, "XBot-Test".to_string(), 888_001);
        session.set_online(true).await.unwrap();
        let store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let (dbg_tx, _) = broadcast::channel(64);

        let http_port = pick_free_port().await;
        let ws_port = pick_free_port().await;

        let cfg = OneBotConfig {
            networks: NetworkConfigs {
                http_servers: vec![HttpServerConfig {
                    name: "http-test".to_string(),
                    enabled: true,
                    host: "127.0.0.1".to_string(),
                    port: http_port,
                    path: "/".to_string(),
                    enable_web_socket: false,
                    enable_sse: true,
                    max_payload_bytes: 10 * 1024 * 1024,
                    access_token: "my-secret-token".to_string(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
                http_clients: vec![],
                ws_servers: vec![WsServerConfig {
                    name: "ws-test".to_string(),
                    enabled: true,
                    host: "127.0.0.1".to_string(),
                    port: ws_port,
                    path: "/".to_string(),
                    role: WsRole::Universal,
                    max_payload_bytes: 10 * 1024 * 1024,
                    access_token: "ws-secret".to_string(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
                ws_clients: vec![],
            },
            ..Default::default()
        };

        let rt = OneBotRuntime::new(Arc::clone(&session), store, cfg.clone(), dbg_tx);
        let errs = rt.apply_config(cfg).await;
        assert!(errs.is_empty(), "adapter bind errors: {errs:?}");

        let client = reqwest::Client::new();
        let unauth = client
            .post(format!("http://127.0.0.1:{http_port}/get_login_info"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), 401);

        let send_resp: ApiResponse = client
            .post(format!("http://127.0.0.1:{http_port}/send_group_msg"))
            .bearer_auth("my-secret-token")
            .json(&json!({
                "group_id": 888_001,
                "message": "Hello [CQ:at,qq=20001] from XBot!"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(send_resp.retcode, 0);
        let msg_id = send_resp.data["message_id"].as_i64().unwrap();

        let get_resp: ApiResponse = client
            .post(format!("http://127.0.0.1:{http_port}/get_msg"))
            .bearer_auth("my-secret-token")
            .json(&json!({ "message_id": msg_id }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(get_resp.retcode, 0);
        assert_eq!(get_resp.data["group_id"], 888_001);

        let mut ws_req = format!("ws://127.0.0.1:{ws_port}/")
            .into_client_request()
            .unwrap();
        ws_req.headers_mut().insert(
            "Authorization",
            HeaderValue::from_static("Bearer ws-secret"),
        );
        let (mut ws_stream, _) = connect_async(ws_req).await.unwrap();
        let _ = ws_stream.next().await;
        let _ = ws_stream.next().await;
        let _ = ws_stream.next().await;

        ws_stream
            .send(tokio_tungstenite::tungstenite::Message::Text(
                json!({
                    "action": "get_version_info",
                    "params": {},
                    "echo": "v-1"
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();

        let api_reply = ws_stream.next().await.unwrap().unwrap();
        let reply_json: Value = serde_json::from_str(api_reply.to_text().unwrap()).unwrap();
        assert_eq!(reply_json["data"]["app_name"], "xbot");

        session.emit(DomainEvent::MessageReceived(InboundMessage {
            is_group: true,
            group_id: Some(888_001),
            group_name: "XBot 协议网关联调群".to_string(),
            sender_id: 20001,
            sender_name: "Alice".to_string(),
            sender_card: "Alice".to_string(),
            sender_level: 80,
            sender_role: GroupRole::Owner,
            target_id: 100_861_001,
            sequence: 7777,
            client_sequence: 7777,
            random: 1234,
            time: 1_730_000_500,
            elements: vec![MessageElement::Text {
                text: "Hello XBot!".to_string(),
            }],
        }));

        let pushed = ws_stream.next().await.unwrap().unwrap();
        let pushed_json: Value = serde_json::from_str(pushed.to_text().unwrap()).unwrap();
        assert_eq!(pushed_json["raw_message"], "Hello XBot!");

        rt.shutdown().await;
        let _ = session.set_online(false).await;
    }

    #[tokio::test]
    async fn test_history_sync_disabled_wiretap_and_message_id_random() {
        assert!(OneBotConfig::default().history_sync.enabled);
        let parsed_default: OneBotConfig = serde_json::from_str("{}").unwrap();
        assert!(parsed_default.history_sync.enabled);

        let deser_frame: WireFrame = serde_json::from_value(json!({
            "kind": "event",
            "botId": "100861001",
            "event": { "post_type": "message_sent" }
        }))
        .unwrap();
        match deser_frame {
            WireFrame::Event { bot_id, .. } => assert_eq!(bot_id, "100861001"),
            _ => panic!("expected Event frame"),
        }

        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_001, "XBot-NoSync".to_string(), 888_001);
        session.set_online(true).await.unwrap();
        let store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let (dbg_tx, mut dbg_rx) = broadcast::channel(64);

        let mut cfg = OneBotConfig::default();
        cfg.history_sync.enabled = false;

        let rt = OneBotRuntime::new(Arc::clone(&session), Arc::clone(&store), cfg, dbg_tx);
        let mut ev_rx = rt.subscribe_events();

        let send_resp = rt
            .invoke_action(
                "send_group_msg",
                json!({ "group_id": 888_001, "message": "outbound without history sync" }),
                None,
            )
            .await;
        assert_eq!(send_resp.retcode, 0);
        assert_eq!(msg_count(&store), 0);

        let mut saw_outbound_wiretap = false;
        while let Ok(frame) = dbg_rx.try_recv() {
            if let WireFrame::Event { bot_id, event } = frame
                && bot_id == "100861001"
                && event["post_type"] == "message_sent"
            {
                saw_outbound_wiretap = true;
            }
        }
        assert!(saw_outbound_wiretap);
        let _ = ev_rx.try_recv();

        let mk_inbound = |random: u32| InboundMessage {
            is_group: true,
            group_id: Some(888_001),
            group_name: "Test Group".to_string(),
            sender_id: 20001,
            sender_name: "Alice".to_string(),
            sender_card: "Alice".to_string(),
            sender_level: 80,
            sender_role: GroupRole::Owner,
            target_id: 100_861_001,
            sequence: 9001,
            client_sequence: 9001,
            random,
            time: 1_730_001_000,
            elements: vec![
                MessageElement::Image {
                    file: "img_nosync.png".to_string(),
                    url: "https://example.com/img_nosync.png".to_string(),
                    summary: "[图片]".to_string(),
                    sub_type: 0,
                },
                MessageElement::Text {
                    text: "hello".to_string(),
                },
            ],
        };

        session.emit(DomainEvent::MessageReceived(mk_inbound(111)));
        let ev1 = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        session.emit(DomainEvent::MessageReceived(mk_inbound(222)));
        let ev2 = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();

        assert_ne!(ev1["message_id"], ev2["message_id"]);
        assert_eq!(msg_count(&store), 0);
        assert!(matches!(
            store
                .read(StoreQuery::Media {
                    media_type: "image".into(),
                    file_key: "img_nosync.png".into(),
                })
                .unwrap(),
            StoreRead::Media(None)
        ));

        session.emit(DomainEvent::GroupMessageRecalled {
            group_id: 888_001,
            operator_id: 20001,
            author_id: 20001,
            sequence: 9001,
            random: 222,
            time: 1_730_001_000,
        });
        let recall_ev = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(recall_ev["notice_type"], "group_recall");
        assert_eq!(recall_ev["message_id"], ev2["message_id"]);

        rt.shutdown().await;
    }

    #[tokio::test]
    async fn test_ws_binary_frame_api_calls_forward_and_reverse() {
        use crate::config::WsClientConfig;
        use tokio_tungstenite::accept_async;
        use tokio_tungstenite::tungstenite::Message as WsMsg;

        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_002, "XBot-WSBin".to_string(), 888_001);
        session.set_online(true).await.unwrap();
        let store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let (dbg_tx, _) = broadcast::channel(32);

        let ws_srv_port = pick_free_port().await;
        let rev_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rev_port = rev_listener.local_addr().unwrap().port();

        let cfg = OneBotConfig {
            networks: NetworkConfigs {
                http_servers: vec![],
                http_clients: vec![],
                ws_servers: vec![WsServerConfig {
                    name: "ws-bin-srv".to_string(),
                    enabled: true,
                    host: "127.0.0.1".to_string(),
                    port: ws_srv_port,
                    path: "/".to_string(),
                    role: WsRole::Api,
                    max_payload_bytes: 1024 * 1024,
                    access_token: String::new(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
                ws_clients: vec![WsClientConfig {
                    name: "ws-bin-cli".to_string(),
                    enabled: true,
                    url: format!("ws://127.0.0.1:{rev_port}/ws"),
                    role: WsRole::Api,
                    reconnect_interval_ms: 1_000,
                    max_payload_bytes: 1024 * 1024,
                    access_token: String::new(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
            },
            ..Default::default()
        };

        let notify_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_cl = Arc::clone(&notify_hits);
        let rt = OneBotRuntime::with_status_notifier(
            Arc::clone(&session),
            store,
            cfg.clone(),
            dbg_tx,
            Arc::new(move || {
                hits_cl.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }),
        );
        let errs = rt.apply_config(cfg).await;
        assert!(errs.is_empty(), "ws bind errors: {errs:?}");

        let (mut fwd_ws, _) = connect_async(format!("ws://127.0.0.1:{ws_srv_port}/"))
            .await
            .unwrap();
        let bin_req = json!({
            "action": "get_version_info",
            "params": {},
            "echo": "fwd-bin-1"
        })
        .to_string()
        .into_bytes();
        fwd_ws.send(WsMsg::Binary(bin_req.into())).await.unwrap();
        let fwd_reply = tokio::time::timeout(Duration::from_secs(2), fwd_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let fwd_json: Value = serde_json::from_str(fwd_reply.to_text().unwrap()).unwrap();
        assert_eq!(fwd_json["retcode"], 0);
        assert_eq!(fwd_json["echo"], "fwd-bin-1");

        let (tcp_stream, _) = tokio::time::timeout(Duration::from_secs(2), rev_listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut rev_ws = accept_async(tcp_stream).await.unwrap();
        let rev_bin_req = json!({
            "action": "get_login_info",
            "params": {},
            "echo": "rev-bin-1"
        })
        .to_string()
        .into_bytes();
        rev_ws
            .send(WsMsg::Binary(rev_bin_req.into()))
            .await
            .unwrap();
        let rev_reply = tokio::time::timeout(Duration::from_secs(2), rev_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let rev_json: Value = serde_json::from_str(rev_reply.to_text().unwrap()).unwrap();
        assert_eq!(rev_json["retcode"], 0);
        assert_eq!(rev_json["echo"], "rev-bin-1");
        assert_eq!(rev_json["data"]["user_id"], 100_861_002);
        assert!(notify_hits.load(std::sync::atomic::Ordering::SeqCst) >= 1);

        rt.shutdown().await;
    }

    #[tokio::test]
    async fn test_active_ws_and_sse_terminate_on_hot_reload_and_shutdown() {
        use tokio_tungstenite::tungstenite::Message as WsMsg;

        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_003, "XBot-Shutdown".to_string(), 888_001);
        session.set_online(true).await.unwrap();
        let store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let (dbg_tx, _) = broadcast::channel(32);

        let make_cfg = |http_port: u16, ws_port: u16| OneBotConfig {
            networks: NetworkConfigs {
                http_servers: vec![HttpServerConfig {
                    name: "http-leak-test".to_string(),
                    enabled: true,
                    host: "127.0.0.1".to_string(),
                    port: http_port,
                    path: "/".to_string(),
                    enable_web_socket: true,
                    enable_sse: true,
                    max_payload_bytes: 1024 * 1024,
                    access_token: String::new(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
                http_clients: vec![],
                ws_servers: vec![WsServerConfig {
                    name: "ws-leak-test".to_string(),
                    enabled: true,
                    host: "127.0.0.1".to_string(),
                    port: ws_port,
                    path: "/".to_string(),
                    role: WsRole::Universal,
                    max_payload_bytes: 1024 * 1024,
                    access_token: String::new(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
                ws_clients: vec![],
            },
            ..Default::default()
        };

        let http_port1 = pick_free_port().await;
        let ws_port1 = pick_free_port().await;
        let cfg1 = make_cfg(http_port1, ws_port1);

        let rt = OneBotRuntime::new(Arc::clone(&session), store, cfg1.clone(), dbg_tx);
        assert!(rt.apply_config(cfg1).await.is_empty());

        let client = reqwest::Client::new();
        let mut sse_resp1 = client
            .get(format!("http://127.0.0.1:{http_port1}/_events"))
            .send()
            .await
            .unwrap();
        assert_eq!(sse_resp1.status(), 200);
        assert!(sse_resp1.chunk().await.unwrap().is_some());

        let (mut ws1, _) = connect_async(format!("ws://127.0.0.1:{ws_port1}/"))
            .await
            .unwrap();
        let _ = ws1.next().await;

        assert!(rt.apply_config(OneBotConfig::default()).await.is_empty());

        tokio::time::timeout(Duration::from_secs(2), async {
            while sse_resp1.chunk().await.unwrap().is_some() {}
        })
        .await
        .expect("SSE stream should terminate on adapter hot-reload");

        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(Ok(msg)) = ws1.next().await {
                if matches!(msg, WsMsg::Close(_)) {
                    break;
                }
            }
        })
        .await
        .expect("WS connection should terminate on adapter hot-reload");

        let http_port2 = pick_free_port().await;
        let ws_port2 = pick_free_port().await;
        assert!(
            rt.apply_config(make_cfg(http_port2, ws_port2))
                .await
                .is_empty()
        );

        let mut sse_resp2 = client
            .get(format!("http://127.0.0.1:{http_port2}/_events"))
            .send()
            .await
            .unwrap();
        assert!(sse_resp2.chunk().await.unwrap().is_some());

        let (mut ws2, _) = connect_async(format!("ws://127.0.0.1:{http_port2}/ws"))
            .await
            .unwrap();
        let _ = ws2.next().await;

        let weak_rt = Arc::downgrade(&rt);
        rt.shutdown().await;
        drop(rt);

        tokio::time::timeout(Duration::from_secs(2), async {
            while sse_resp2.chunk().await.unwrap().is_some() {}
        })
        .await
        .expect("SSE stream should terminate on shutdown()");

        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(Ok(msg)) = ws2.next().await {
                if matches!(msg, WsMsg::Close(_)) {
                    break;
                }
            }
        })
        .await
        .expect("WS connection should terminate on shutdown()");

        assert!(
            weak_rt.upgrade().is_none(),
            "Arc<OneBotRuntime> should be immediately dropped after deterministic shutdown()"
        );
    }

    #[tokio::test]
    async fn test_webhook_concurrency_and_response_body_cap() {
        use crate::config::HttpClientConfig;
        use axum::Router;
        use axum::routing::post;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::sync::Barrier;

        let barrier = Arc::new(Barrier::new(4));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));

        let b_clone = Arc::clone(&barrier);
        let inf_clone = Arc::clone(&in_flight);
        let max_clone = Arc::clone(&max_in_flight);

        let webhook_app = Router::new()
            .route(
                "/concurrent",
                post(move || {
                    let b = Arc::clone(&b_clone);
                    let inf = Arc::clone(&inf_clone);
                    let mx = Arc::clone(&max_clone);
                    async move {
                        let cur = inf.fetch_add(1, Ordering::SeqCst) + 1;
                        mx.fetch_max(cur, Ordering::SeqCst);
                        let _ = tokio::time::timeout(Duration::from_secs(2), b.wait()).await;
                        inf.fetch_sub(1, Ordering::SeqCst);
                        "{}"
                    }
                }),
            )
            .route(
                "/oversized",
                post(|| async move {
                    let mut huge = " ".repeat(1_200_000);
                    huge.push_str(r#"{"reply":"should_be_ignored","at_sender":false}"#);
                    huge
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let wh_port = listener.local_addr().unwrap().port();
        let wh_srv = tokio::spawn(async move {
            let _ = axum::serve(listener, webhook_app).await;
        });

        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_004, "XBot-Webhook".to_string(), 888_001);
        session.set_online(true).await.unwrap();
        let store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let (dbg_tx, _) = broadcast::channel(64);

        let cfg = OneBotConfig {
            networks: NetworkConfigs {
                http_servers: vec![],
                http_clients: vec![
                    HttpClientConfig {
                        name: "wh-concurrent".to_string(),
                        enabled: true,
                        url: format!("http://127.0.0.1:{wh_port}/concurrent"),
                        timeout_ms: 3_000,
                        access_token: "sec".to_string(),
                        message_format: MessageFormat::Array,
                        report_self_message: false,
                    },
                    HttpClientConfig {
                        name: "wh-oversized".to_string(),
                        enabled: true,
                        url: format!("http://127.0.0.1:{wh_port}/oversized"),
                        timeout_ms: 3_000,
                        access_token: String::new(),
                        message_format: MessageFormat::Array,
                        report_self_message: false,
                    },
                ],
                ws_servers: vec![],
                ws_clients: vec![],
            },
            ..Default::default()
        };

        let rt = OneBotRuntime::new(
            Arc::clone(&session),
            Arc::clone(&store),
            cfg.clone(),
            dbg_tx,
        );
        assert!(rt.apply_config(cfg).await.is_empty());

        for seq in 1..=4 {
            session.emit(DomainEvent::MessageReceived(InboundMessage {
                is_group: true,
                group_id: Some(888_001),
                group_name: "Webhook Group".to_string(),
                sender_id: 20001,
                sender_name: "Alice".to_string(),
                sender_card: "Alice".to_string(),
                sender_level: 80,
                sender_role: GroupRole::Owner,
                target_id: 100_861_004,
                sequence: 5000 + seq,
                client_sequence: 5000 + seq,
                random: seq as u32,
                time: 1_730_002_000 + seq as i64,
                elements: vec![MessageElement::Text {
                    text: format!("msg-{seq}"),
                }],
            }));
        }

        tokio::time::timeout(Duration::from_secs(3), async {
            while max_in_flight.load(Ordering::SeqCst) < 4 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("4 webhooks should execute concurrently without head-of-line blocking");

        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(msg_count(&store), 4);

        rt.shutdown().await;
        wh_srv.abort();
    }

    #[tokio::test]
    async fn test_non_leading_slash_mount_path_async_suffix_poke_target_and_cookie_redaction() {
        use crate::cq::{elements_to_segments, parse_message_input, segments_to_elements};

        let segs = parse_message_input(&json!("[CQ:poke,type=1,id=-1,qq=20001]"), false).unwrap();
        let elems = segments_to_elements(&segs, |_| None).unwrap();
        assert_eq!(
            elems,
            vec![MessageElement::Poke {
                poke_type: 1,
                poke_id: -1,
                target_id: Some(20001),
            }]
        );
        let roundtrip = elements_to_segments(&elems, |_| None);
        assert_eq!(roundtrip[0].get_str("qq"), Some("20001"));

        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_009, "XBot-PathTest".to_string(), 888_001);
        session.set_online(true).await.unwrap();
        let store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let (dbg_tx, _dbg_rx) = broadcast::channel(64);

        let http_port = pick_free_port().await;
        let ws_port = pick_free_port().await;
        let cfg = OneBotConfig {
            networks: NetworkConfigs {
                http_servers: vec![HttpServerConfig {
                    name: "nested-http".to_string(),
                    enabled: true,
                    host: "127.0.0.1".to_string(),
                    port: http_port,
                    path: "onebot/v11".to_string(),
                    enable_web_socket: false,
                    enable_sse: false,
                    max_payload_bytes: 1024 * 1024,
                    access_token: String::new(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
                http_clients: vec![],
                ws_servers: vec![WsServerConfig {
                    name: "nested-ws".to_string(),
                    enabled: true,
                    host: "127.0.0.1".to_string(),
                    port: ws_port,
                    path: "ws/v11".to_string(),
                    role: WsRole::Universal,
                    max_payload_bytes: 1024 * 1024,
                    access_token: String::new(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
                ws_clients: vec![],
            },
            ..Default::default()
        };

        let rt = OneBotRuntime::new(Arc::clone(&session), store, cfg.clone(), dbg_tx);
        let errs = rt.apply_config(cfg).await;
        assert!(
            errs.is_empty(),
            "nested mount path should not fail: {errs:?}"
        );

        let client = reqwest::Client::new();
        let ver_resp: ApiResponse = client
            .post(format!(
                "http://127.0.0.1:{http_port}/onebot/v11/get_version_info_async"
            ))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ver_resp.retcode, 0);
        assert_eq!(ver_resp.data["app_name"], "xbot");

        let root_no_slash: ApiResponse = client
            .post(format!("http://127.0.0.1:{http_port}/onebot/v11"))
            .json(&json!({ "action": "get_login_info_rate_limited", "params": {} }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(root_no_slash.retcode, 0);

        let root_with_slash: ApiResponse = client
            .post(format!("http://127.0.0.1:{http_port}/onebot/v11/"))
            .json(&json!({ "action": "get_login_info_rate_limited", "params": {} }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(root_with_slash.retcode, 0);

        let (mut ws_stream, _) = connect_async(format!("ws://127.0.0.1:{ws_port}/ws/v11"))
            .await
            .expect("WS upgrade on normalized non-leading-slash path should succeed");
        let _ = ws_stream.next().await;

        let sample_cred = ApiResponse::ok(
            json!({
                "cookies": "uin=o10086; skey=@secret123; p_skey=priv456",
                "csrf_token": 42,
            }),
            None,
        );
        let redacted_cred = redact_wire_response("get_credentials_async", &sample_cred);
        let dbg_cookies = redacted_cred.data["cookies"].as_str().unwrap_or_default();
        assert_eq!(
            dbg_cookies,
            "uin=[REDACTED]; skey=[REDACTED]; p_skey=[REDACTED]"
        );

        rt.shutdown().await;
    }

    #[tokio::test]
    async fn test_incremental_reload_preserves_unchanged_adapters() {
        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_010, "XBot-IncReload".to_string(), 888_001);
        session.set_online(true).await.unwrap();
        let store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let (dbg_tx, _dbg_rx) = broadcast::channel(64);

        let ws_port = pick_free_port().await;
        let http_port_a = pick_free_port().await;
        let http_port_b = pick_free_port().await;

        let mut cfg = OneBotConfig {
            networks: NetworkConfigs {
                http_servers: vec![HttpServerConfig {
                    name: "http-a".to_string(),
                    enabled: true,
                    host: "127.0.0.1".to_string(),
                    port: http_port_a,
                    path: "/".to_string(),
                    enable_web_socket: false,
                    enable_sse: false,
                    max_payload_bytes: 1024 * 1024,
                    access_token: String::new(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
                http_clients: vec![],
                ws_servers: vec![WsServerConfig {
                    name: "ws-a".to_string(),
                    enabled: true,
                    host: "127.0.0.1".to_string(),
                    port: ws_port,
                    path: "/".to_string(),
                    role: WsRole::Universal,
                    max_payload_bytes: 1024 * 1024,
                    access_token: String::new(),
                    message_format: MessageFormat::Array,
                    report_self_message: false,
                }],
                ws_clients: vec![],
            },
            ..Default::default()
        };

        let rt = OneBotRuntime::new(Arc::clone(&session), store, cfg.clone(), dbg_tx);
        let init_rep = rt.apply_config_detailed(cfg.clone()).await;
        assert!(init_rep.errors.is_empty());
        assert_eq!(init_rep.reloaded.len(), 2);

        // Open a persistent WS connection to ws-a
        let (mut ws_stream, _) = connect_async(format!("ws://127.0.0.1:{ws_port}/"))
            .await
            .expect("initial WS connect should succeed");
        // Consume lifecycle meta event
        let _ = ws_stream.next().await;

        // 1. Add a second HTTP server http-b: ONLY http-b should be reloaded; ws-a MUST stay open!
        cfg.networks.http_servers.push(HttpServerConfig {
            name: "http-b".to_string(),
            enabled: true,
            host: "127.0.0.1".to_string(),
            port: http_port_b,
            path: "/".to_string(),
            enable_web_socket: false,
            enable_sse: false,
            max_payload_bytes: 1024 * 1024,
            access_token: String::new(),
            message_format: MessageFormat::Array,
            report_self_message: false,
        });
        let add_rep = rt.apply_config_detailed(cfg.clone()).await;
        assert!(add_rep.errors.is_empty());
        assert_eq!(add_rep.reloaded, vec!["httpServers:http-b".to_string()]);
        assert!(add_rep.stopped.is_empty());

        // Verify the existing WS connection on ws-a is still alive and serves API calls
        async fn ws_call_echo(
            ws_stream: &mut (
                     impl StreamExt<
                Item = Result<
                    tokio_tungstenite::tungstenite::Message,
                    tokio_tungstenite::tungstenite::Error,
                >,
            > + SinkExt<tokio_tungstenite::tungstenite::Message>
                     + Unpin
                 ),
            echo: &str,
        ) -> Value {
            ws_stream
                .send(tokio_tungstenite::tungstenite::Message::Text(
                    json!({ "action": "get_login_info", "params": {}, "echo": echo })
                        .to_string()
                        .into(),
                ))
                .await
                .ok()
                .expect("WS send should succeed");
            tokio::time::timeout(Duration::from_secs(2), async {
                while let Some(Ok(frame)) = ws_stream.next().await {
                    if let Ok(txt) = frame.into_text()
                        && let Ok(val) = serde_json::from_str::<Value>(&txt)
                        && val.get("echo").and_then(Value::as_str) == Some(echo)
                    {
                        return val;
                    }
                }
                panic!("WS closed before receiving echo `{echo}`");
            })
            .await
            .expect("WS should respond before timeout")
        }

        let reply_json = ws_call_echo(&mut ws_stream, "still-alive-1").await;
        assert_eq!(reply_json["retcode"], 0);

        // 2. Policy-only change reloads 0 network nodes
        cfg.status_command.trigger = "#status".to_string();
        let policy_rep = rt.apply_config_detailed(cfg.clone()).await;
        assert!(policy_rep.errors.is_empty());
        assert!(policy_rep.reloaded.is_empty());
        assert!(policy_rep.stopped.is_empty());

        // 3. Removing http-b stops only http-b while ws-a stays connected
        cfg.networks.http_servers.retain(|s| s.name != "http-b");
        let rm_rep = rt.apply_config_detailed(cfg.clone()).await;
        assert!(rm_rep.errors.is_empty());
        assert!(rm_rep.reloaded.is_empty());
        assert_eq!(rm_rep.stopped, vec!["httpServers:http-b".to_string()]);

        let reply2_json = ws_call_echo(&mut ws_stream, "still-alive-2").await;
        assert_eq!(reply2_json["retcode"], 0);

        rt.shutdown().await;
    }
}
