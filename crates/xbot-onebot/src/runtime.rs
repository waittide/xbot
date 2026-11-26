use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock, broadcast};
use xbot_domain::{DomainEvent, InboundMessage, MessageElement, MessageStorePort, ProtocolSession};

use crate::actions::{ActionExecContext, dispatch_action};
use crate::adapters::AdapterManager;
use crate::config::OneBotConfig;
use crate::converter::{EventConverter, make_heartbeat_event};
use crate::types::{AdapterRuntimeStatus, ApiResponse};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DebugWireFrame {
    Event {
        #[serde(alias = "botId")]
        bot_id: String,
        event: Value,
    },
    Action {
        #[serde(alias = "botId")]
        bot_id: String,
        action: String,
        params: Value,
        response: ApiResponse,
        ms: u64,
    },
}

pub struct OneBotRuntime {
    pub session: Arc<dyn ProtocolSession>,
    pub store: Arc<dyn MessageStorePort>,
    pub converter: Arc<EventConverter>,
    config: RwLock<OneBotConfig>,
    adapters: AdapterManager,
    event_tx: broadcast::Sender<Value>,
    debug_tx: broadcast::Sender<DebugWireFrame>,
    shutdown_tx: broadcast::Sender<()>,
    last_status_cmd_at: Mutex<Option<Instant>>,
}

impl OneBotRuntime {
    pub fn new(
        session: Arc<dyn ProtocolSession>,
        store: Arc<dyn MessageStorePort>,
        initial_config: OneBotConfig,
        debug_tx: broadcast::Sender<DebugWireFrame>,
    ) -> Arc<Self> {
        let converter = Arc::new(EventConverter::new(Arc::clone(&store)));
        converter.set_history_sync_enabled(initial_config.history_sync.enabled);
        let (event_tx, _) = broadcast::channel(512);
        let (shutdown_tx, _) = broadcast::channel(4);

        let rt = Arc::new(Self {
            session,
            store,
            converter,
            config: RwLock::new(initial_config),
            adapters: AdapterManager::new(),
            event_tx,
            debug_tx,
            shutdown_tx,
            last_status_cmd_at: Mutex::new(None),
        });

        rt.spawn_bridge_loops();
        rt
    }

    fn spawn_bridge_loops(self: &Arc<Self>) {
        let rt_ev = Arc::clone(self);
        let mut dom_rx = self.session.subscribe_events();
        let mut shut_ev = self.shutdown_tx.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shut_ev.recv() => break,
                    res = dom_rx.recv() => {
                        let dom_ev = match res {
                            Ok(ev) => ev,
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        };
                        let self_id = rt_ev.session.bot_id();

                        let ob_ev_opt = rt_ev.converter.convert_domain_event(self_id, &dom_ev);

                        if let Some(ref ob_ev) = ob_ev_opt {
                            let _ = rt_ev.debug_tx.send(DebugWireFrame::Event {
                                bot_id: self_id.to_string(),
                                event: ob_ev.clone(),
                            });
                        }

                        if let DomainEvent::MessageReceived(ref inc) = dom_ev
                            && rt_ev.maybe_handle_status_command(self_id, inc).await
                        {
                            continue;
                        }

                        if let Some(ob_ev) = ob_ev_opt {
                            let _ = rt_ev.event_tx.send(ob_ev);
                        }
                    }
                }
            }
        });

        let rt_hb = Arc::clone(self);
        let mut shut_hb = self.shutdown_tx.subscribe();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = shut_hb.recv() => break,
                    _ = ticker.tick() => {
                        let self_id = rt_hb.session.bot_id();
                        let online = rt_hb.session.is_online();
                        let hb = make_heartbeat_event(self_id, online, 30_000);
                        let _ = rt_hb.event_tx.send(hb);
                    }
                }
            }
        });
    }

    async fn maybe_handle_status_command(&self, self_id: i64, inc: &InboundMessage) -> bool {
        if inc.sender_id == self_id {
            return false;
        }
        let cfg = self.config.read().await.status_command.clone();
        if !cfg.enabled || cfg.trigger.trim().is_empty() {
            return false;
        }
        let plain: String = inc
            .elements
            .iter()
            .filter_map(|e| match e {
                MessageElement::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>()
            .trim()
            .to_string();

        if plain != cfg.trigger.trim() {
            return false;
        }

        {
            let mut last = self.last_status_cmd_at.lock().await;
            if let Some(prev) = *last
                && prev.elapsed() < Duration::from_secs(cfg.cooldown_seconds)
            {
                return cfg.swallow;
            }
            *last = Some(Instant::now());
        }

        let nick = self.session.nickname().await;
        let uptime = self.session.uptime_secs();
        let stats = self.store.storage_stats();
        let reply_text = format!(
            "XBot OneBot v11 Gateway v{}\n协议: {}\n实例: {} ({})\n状态: {}\n运行时间: {}s\n已存消息: {} 条",
            env!("CARGO_PKG_VERSION"),
            self.session.protocol_id(),
            nick,
            self_id,
            if self.session.is_online() {
                "在线"
            } else {
                "离线"
            },
            uptime,
            stats.message_count,
        );
        let _ = self
            .invoke_action(
                "send_msg",
                json!({
                    "group_id": inc.group_id,
                    "user_id": if inc.is_group { None } else { Some(inc.sender_id) },
                    "message": reply_text,
                }),
                None,
            )
            .await;

        cfg.swallow
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<Value> {
        self.event_tx.subscribe()
    }

    pub fn exec_context(&self) -> ActionExecContext {
        ActionExecContext {
            session: Arc::clone(&self.session),
            store: Arc::clone(&self.store),
            converter: Arc::clone(&self.converter),
            event_broadcaster: self.event_tx.clone(),
            debug_tx: self.debug_tx.clone(),
        }
    }

    pub async fn invoke_action(
        &self,
        action: &str,
        params: Value,
        echo: Option<Value>,
    ) -> ApiResponse {
        let start = Instant::now();
        let ctx = self.exec_context();
        let resp = match dispatch_action(&ctx, action, &params).await {
            Ok(data) => ApiResponse::ok(data, echo),
            Err(err) => ApiResponse::from_error(&err, echo),
        };
        let elapsed_ms = start.elapsed().as_millis() as u64;
        let bot_id = self.session.bot_id().to_string();
        let _ = self.debug_tx.send(DebugWireFrame::Action {
            bot_id,
            action: action.to_string(),
            params,
            response: resp.clone(),
            ms: elapsed_ms,
        });
        resp
    }

    pub async fn get_config(&self) -> OneBotConfig {
        self.config.read().await.clone()
    }

    pub async fn apply_config(self: &Arc<Self>, new_cfg: OneBotConfig) -> Vec<String> {
        self.converter
            .set_history_sync_enabled(new_cfg.history_sync.enabled);
        *self.config.write().await = new_cfg.clone();
        self.adapters.reload(self, &new_cfg).await
    }

    pub fn adapter_statuses(&self) -> Vec<AdapterRuntimeStatus> {
        self.adapters.statuses_snapshot()
    }

    pub async fn shutdown(&self) {
        let _ = self.shutdown_tx.send(());
        self.adapters.stop_all().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{HttpServerConfig, MessageFormat, NetworkConfigs, WsRole, WsServerConfig};
    use futures_util::{SinkExt, StreamExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use xbot_adapter_sandbox::SandboxSession;
    use xbot_domain::GroupRole;
    use xbot_infra::SqliteMessageStore;

    async fn pick_free_port() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    }

    #[tokio::test]
    async fn test_onebot_http_and_ws_end_to_end() {
        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_001, "XBot-Test".to_string(), 888_001);
        session.connect().await.unwrap();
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

        session.inject_event(DomainEvent::MessageReceived(InboundMessage {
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
        let _ = session.disconnect().await;
    }

    #[tokio::test]
    async fn test_history_sync_disabled_wiretap_and_message_id_random() {
        assert!(OneBotConfig::default().history_sync.enabled);
        let parsed_default: OneBotConfig = serde_json::from_str("{}").unwrap();
        assert!(parsed_default.history_sync.enabled);

        let deser_frame: DebugWireFrame = serde_json::from_value(json!({
            "kind": "event",
            "botId": "100861001",
            "event": { "post_type": "message_sent" }
        }))
        .unwrap();
        match deser_frame {
            DebugWireFrame::Event { bot_id, .. } => assert_eq!(bot_id, "100861001"),
            _ => panic!("expected Event frame"),
        }

        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_001, "XBot-NoSync".to_string(), 888_001);
        session.connect().await.unwrap();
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
        assert_eq!(store.storage_stats().message_count, 0);

        let mut saw_outbound_wiretap = false;
        while let Ok(frame) = dbg_rx.try_recv() {
            if let DebugWireFrame::Event { bot_id, event } = frame
                && bot_id == "100861001"
                && event["post_type"] == "message_sent"
            {
                saw_outbound_wiretap = true;
            }
        }
        assert!(
            saw_outbound_wiretap,
            "outbound message_sent should be emitted on debug_tx"
        );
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

        session.inject_event(DomainEvent::MessageReceived(mk_inbound(111)));
        let ev1 = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        session.inject_event(DomainEvent::MessageReceived(mk_inbound(222)));
        let ev2 = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();

        assert_ne!(ev1["message_id"], ev2["message_id"]);
        assert_eq!(store.storage_stats().message_count, 0);
        assert!(
            store
                .get_media("image", "img_nosync.png")
                .unwrap()
                .is_none()
        );

        session.inject_event(DomainEvent::GroupMessageRecalled {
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
        session.connect().await.unwrap();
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

        let rt = OneBotRuntime::new(Arc::clone(&session), store, cfg.clone(), dbg_tx);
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

        rt.shutdown().await;
    }

    #[tokio::test]
    async fn test_active_ws_and_sse_terminate_on_hot_reload_and_shutdown() {
        use tokio_tungstenite::tungstenite::Message as WsMsg;

        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_003, "XBot-Shutdown".to_string(), 888_001);
        session.connect().await.unwrap();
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

        // Hot-reload to empty networks: active SSE & WS connections must close immediately.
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

        // Re-enable and verify shutdown() drops all Arc<OneBotRuntime> references.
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

        tokio::time::timeout(Duration::from_secs(2), async {
            while weak_rt.upgrade().is_some() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("Arc<OneBotRuntime> should be fully dropped after shutdown()");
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
        session.connect().await.unwrap();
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
            session.inject_event(DomainEvent::MessageReceived(InboundMessage {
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

        // Give oversized response handler time to complete and confirm its quick-op reply was NOT executed.
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            store.storage_stats().message_count,
            4,
            "oversized >1MiB webhook response must not trigger quick-op reply message"
        );

        rt.shutdown().await;
        wh_srv.abort();
    }
}
