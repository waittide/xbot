use std::sync::Arc;
use std::time::{Duration, Instant};

use ntqq_core::{BotContext, BotEvent, MessageElement};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock, broadcast};

use crate::actions::{ActionExecContext, dispatch_action};
use crate::adapters::AdapterManager;
use crate::config::OneBotConfig;
use crate::converter::{EventConverter, make_heartbeat_event};
use crate::store::AccountStore;
use crate::types::{AdapterRuntimeStatus, ApiResponse};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DebugWireFrame {
    Event {
        uin: String,
        event: Value,
    },
    Action {
        uin: String,
        action: String,
        params: Value,
        response: ApiResponse,
        ms: u64,
    },
}

pub struct OneBotInstance {
    pub bot: Arc<BotContext>,
    pub store: Arc<AccountStore>,
    pub converter: Arc<EventConverter>,
    config: RwLock<OneBotConfig>,
    adapters: AdapterManager,
    event_tx: broadcast::Sender<Value>,
    debug_tx: broadcast::Sender<DebugWireFrame>,
    shutdown_tx: broadcast::Sender<()>,
    last_status_cmd_at: Mutex<Option<Instant>>,
}

impl OneBotInstance {
    pub fn new(
        bot: Arc<BotContext>,
        store: Arc<AccountStore>,
        initial_config: OneBotConfig,
        debug_tx: broadcast::Sender<DebugWireFrame>,
    ) -> Arc<Self> {
        let converter = Arc::new(EventConverter::new(Arc::clone(&store)));
        let (event_tx, _) = broadcast::channel(512);
        let (shutdown_tx, _) = broadcast::channel(4);

        let inst = Arc::new(Self {
            bot,
            store,
            converter,
            config: RwLock::new(initial_config),
            adapters: AdapterManager::new(),
            event_tx,
            debug_tx,
            shutdown_tx,
            last_status_cmd_at: Mutex::new(None),
        });

        inst.spawn_bridge_loops();
        inst
    }

    fn spawn_bridge_loops(self: &Arc<Self>) {
        // 1. Forward BotContext events -> EventConverter -> OneBot event broadcast + `#sl` status command
        let inst_ev = Arc::clone(self);
        let mut bot_rx = self.bot.subscribe();
        let mut shut_ev = self.shutdown_tx.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shut_ev.recv() => break,
                    res = bot_rx.recv() => {
                        let Ok(bot_ev) = res else { continue };
                        let self_id = inst_ev.bot.uin().await;

                        let ob_ev_opt =
                            inst_ev
                                .converter
                                .convert_bot_event(&inst_ev.bot, self_id, &bot_ev);

                        if let Some(ref ob_ev) = ob_ev_opt {
                            let _ = inst_ev.debug_tx.send(DebugWireFrame::Event {
                                uin: self_id.to_string(),
                                event: ob_ev.clone(),
                            });
                        }

                        if let BotEvent::Message(ref inc) = bot_ev
                            && inst_ev.maybe_handle_status_command(self_id, inc).await
                        {
                            continue;
                        }

                        if let Some(ob_ev) = ob_ev_opt {
                            let _ = inst_ev.event_tx.send(ob_ev);
                        }
                    }
                }
            }
        });

        // 2. Emit OneBot v11 `meta_event.heartbeat` every 30s
        let inst_hb = Arc::clone(self);
        let mut shut_hb = self.shutdown_tx.subscribe();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = shut_hb.recv() => break,
                    _ = ticker.tick() => {
                        let self_id = inst_hb.bot.uin().await;
                        let online = inst_hb.bot.is_online();
                        let hb = make_heartbeat_event(self_id, online, 30_000);
                        let _ = inst_hb.event_tx.send(hb);
                    }
                }
            }
        });
    }

    async fn maybe_handle_status_command(
        &self,
        self_id: i64,
        inc: &ntqq_core::IncomingMessage,
    ) -> bool {
        if inc.sender_uin == self_id {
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

        let uin = self.bot.uin().await;
        let nick = self.bot.nickname().await;
        let uptime = self.bot.uptime_secs();
        let stats = self.store.storage_stats();
        let reply_text = format!(
            "ntqq_protocol_rs v{}\n账号: {} ({})\n状态: {}\n运行时间: {}s\n已存消息: {} 条",
            env!("CARGO_PKG_VERSION"),
            nick,
            uin,
            if self.bot.is_online() {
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
                    "user_id": if inc.is_group { None } else { Some(inc.sender_uin) },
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
            bot: Arc::clone(&self.bot),
            store: Arc::clone(&self.store),
            converter: Arc::clone(&self.converter),
            event_broadcaster: self.event_tx.clone(),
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
        let uin = self.bot.uin().await.to_string();
        let _ = self.debug_tx.send(DebugWireFrame::Action {
            uin,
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
    use ntqq_core::{BotConfig, BotKeystore, BotRuntimeMode, IncomingMessage};
    use tokio::net::TcpListener;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;

    async fn pick_free_port() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    }

    #[tokio::test]
    async fn test_onebot_http_and_ws_end_to_end() {
        let bot = BotContext::new(
            BotConfig::default(),
            BotKeystore::new_random(),
            BotRuntimeMode::Sandbox,
        );
        bot.connect().await.unwrap();
        let store = Arc::new(AccountStore::open_in_memory().unwrap());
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

        let inst = OneBotInstance::new(Arc::clone(&bot), store, cfg.clone(), dbg_tx);
        let errs = inst.apply_config(cfg).await;
        assert!(errs.is_empty(), "adapter bind errors: {errs:?}");

        let client = reqwest::Client::new();

        // 1. Unauthorized HTTP check
        let unauth = client
            .get(format!("http://127.0.0.1:{http_port}/get_login_info"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status().as_u16(), 401);

        // 2. Authorized HTTP send_group_msg + get_msg
        let send_resp: ApiResponse = client
            .post(format!("http://127.0.0.1:{http_port}/send_group_msg"))
            .bearer_auth("my-secret-token")
            .json(&json!({
                "group_id": 888_001,
                "message": "Hello [CQ:at,qq=20001] from Rust!"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(send_resp.retcode, 0);
        let msg_id = send_resp.data["message_id"].as_i64().unwrap();
        assert_ne!(msg_id, 0);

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

        // 3. Forward WebSocket lifecycle + API call + incoming push event
        let mut ws_req = format!("ws://127.0.0.1:{ws_port}/")
            .into_client_request()
            .unwrap();
        ws_req.headers_mut().insert(
            "Authorization",
            HeaderValue::from_static("Bearer ws-secret"),
        );
        let (mut ws_stream, _) = connect_async(ws_req).await.unwrap();

        // Expect lifecycle.connect
        let first_frame = ws_stream.next().await.unwrap().unwrap();
        let first_json: Value = serde_json::from_str(first_frame.to_text().unwrap()).unwrap();
        assert_eq!(first_json["meta_event_type"], "lifecycle");
        assert_eq!(first_json["sub_type"], "connect");

        // Drain enable + heartbeat
        let _ = ws_stream.next().await;
        let _ = ws_stream.next().await;

        // Invoke get_login_info over WS
        ws_stream
            .send(tokio_tungstenite::tungstenite::Message::Text(
                json!({
                    "action": "get_login_info",
                    "params": {},
                    "echo": "req-42"
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();

        let api_reply = ws_stream.next().await.unwrap().unwrap();
        let reply_json: Value = serde_json::from_str(api_reply.to_text().unwrap()).unwrap();
        assert_eq!(reply_json["echo"], "req-42");
        assert_eq!(reply_json["retcode"], 0);

        // Simulate incoming group message on BotContext and verify WS receives OneBot message event
        bot.emit_event(BotEvent::Message(IncomingMessage {
            is_group: true,
            group_id: Some(888_001),
            group_name: "NTQQ Rust 协议联调群".to_string(),
            sender_uin: 20001,
            sender_uid: "u_sandbox_alice".to_string(),
            sender_name: "Alice".to_string(),
            sender_card: "群主·Alice".to_string(),
            sender_level: 60,
            target_uin: bot.uin().await,
            target_uid: String::new(),
            sequence: 7777,
            client_sequence: 7777,
            random: 1234,
            msg_uid: 1,
            time: 1_730_000_500,
            elements: vec![MessageElement::Text {
                text: "Hello OneBot!".to_string(),
            }],
        }));

        let pushed = ws_stream.next().await.unwrap().unwrap();
        let pushed_json: Value = serde_json::from_str(pushed.to_text().unwrap()).unwrap();
        assert_eq!(pushed_json["post_type"], "message");
        assert_eq!(pushed_json["raw_message"], "Hello OneBot!");

        inst.shutdown().await;
        bot.shutdown().await;
    }
}
