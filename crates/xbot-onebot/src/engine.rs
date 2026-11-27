use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock, broadcast};
use tokio::task::JoinSet;
use xbot_domain::{
    CmdResult, DomainEvent, ForwardNode, GroupOp, InboundMessage, MessageElement, MessageStorePort,
    MsgLookup, ProtocolSession, QueryResult, RecallTarget, ReqDecision, SessionCmd, SessionQuery,
    SessionState, SocialOp, StoreQuery, StoreRead, StoreWrite,
};

use crate::config::{OneBotConfig, StatusCommandConfig};
use crate::converter::{EventConverter, make_heartbeat_event};
use crate::cq::{
    elements_to_segments, parse_message_input, segments_to_cq_string, segments_to_elements,
};
use crate::types::{ApiResponse, OneBotError, OneBotSegment, RETCODE_BAD_REQUEST, WireFrame};

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn opt_int(params: &Value, key: &str) -> Result<Option<i64>, OneBotError> {
    let Some(v) = params.get(key) else {
        return Ok(None);
    };
    if v.is_null() || v.as_str() == Some("") {
        return Ok(None);
    }
    match v {
        Value::Number(num) => num
            .as_i64()
            .or_else(|| num.as_f64().map(|f| f.trunc() as i64))
            .ok_or_else(|| OneBotError::BadParam(key.to_string(), "expected integer".into()))
            .map(Some),
        Value::String(s) => s
            .trim()
            .parse::<i64>()
            .map(Some)
            .map_err(|_| OneBotError::BadParam(key.to_string(), "expected integer".into())),
        _ => Err(OneBotError::BadParam(
            key.to_string(),
            "expected integer".into(),
        )),
    }
}

fn opt_uint(params: &Value, key: &str) -> Result<Option<i64>, OneBotError> {
    match opt_int(params, key)? {
        Some(n) if n < 1 => Err(OneBotError::BadParam(
            key.to_string(),
            "must be >= 1".into(),
        )),
        other => Ok(other),
    }
}

fn req_uint(params: &Value, key: &str) -> Result<i64, OneBotError> {
    opt_uint(params, key)?
        .ok_or_else(|| OneBotError::BadParam(key.to_string(), "missing required uint".into()))
}

fn opt_id(params: &Value, key: &str) -> Result<Option<i64>, OneBotError> {
    match opt_int(params, key)? {
        Some(0) => Err(OneBotError::BadParam(
            key.to_string(),
            "must be non-zero".into(),
        )),
        other => Ok(other),
    }
}

fn req_id(params: &Value, key: &str) -> Result<i64, OneBotError> {
    opt_id(params, key)?
        .ok_or_else(|| OneBotError::BadParam(key.to_string(), "missing required id".into()))
}

fn req_msg_id(params: &Value, key: &str) -> Result<i32, OneBotError> {
    let n = opt_int(params, key)?
        .ok_or_else(|| OneBotError::BadParam(key.to_string(), "missing message_id".into()))?;
    if n == 0 || n < i32::MIN as i64 || n > i32::MAX as i64 {
        return Err(OneBotError::BadParam(
            key.to_string(),
            "message_id must be a non-zero signed 32-bit integer".into(),
        ));
    }
    Ok(n as i32)
}

fn get_bool(params: &Value, key: &str, default: bool) -> Result<bool, OneBotError> {
    let Some(v) = params.get(key) else {
        return Ok(default);
    };
    if v.is_null() {
        return Ok(default);
    }
    match v {
        Value::Bool(b) => Ok(*b),
        Value::Number(n) => Ok(n.as_i64().unwrap_or(0) != 0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(true),
            "false" | "0" | "no" | "off" => Ok(false),
            _ => Err(OneBotError::BadParam(
                key.to_string(),
                "expected boolean".into(),
            )),
        },
        _ => Err(OneBotError::BadParam(
            key.to_string(),
            "expected boolean".into(),
        )),
    }
}

fn opt_str(params: &Value, key: &str) -> Option<String> {
    match params.get(key)? {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn req_str(params: &Value, key: &str) -> Result<String, OneBotError> {
    let s = opt_str(params, key).unwrap_or_default();
    if s.trim().is_empty() {
        return Err(OneBotError::BadParam(
            key.to_string(),
            "missing non-empty string".into(),
        ));
    }
    Ok(s)
}

fn normalize_action(raw: &str) -> &str {
    let trimmed = raw.trim();
    if matches!(
        trimmed,
        ".handle_quick_operation"
            | ".handle_quick_operation_async"
            | ".handle_quick_operation_rate_limited"
    ) {
        return ".handle_quick_operation";
    }
    let base = trimmed.trim_start_matches('.');
    base.strip_suffix("_rate_limited")
        .or_else(|| base.strip_suffix("_async"))
        .unwrap_or(base)
}

fn redact_cookies(raw: &str) -> String {
    raw.split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once('=') {
            Some((k, _)) => format!("{}=[REDACTED]", k.trim()),
            None => "[REDACTED]".to_string(),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub(crate) fn redact_wire_response(action: &str, resp: &ApiResponse) -> ApiResponse {
    if !matches!(normalize_action(action), "get_cookies" | "get_credentials") {
        return resp.clone();
    }
    let mut cloned = resp.clone();
    if let Value::Object(ref mut map) = cloned.data
        && let Some(Value::String(cookies)) = map.get("cookies")
        && !cookies.is_empty()
    {
        let masked = redact_cookies(cookies);
        map.insert("cookies".to_string(), Value::String(masked));
    }
    cloned
}

#[derive(Clone)]
struct EnginePolicy {
    status_cmd: StatusCommandConfig,
    sync_history: bool,
}

impl EnginePolicy {
    fn from_cfg(cfg: &OneBotConfig) -> Self {
        Self {
            status_cmd: cfg.status_command.clone(),
            sync_history: cfg.history_sync.enabled,
        }
    }
}

pub struct Engine {
    session: Arc<dyn ProtocolSession>,
    store: Arc<dyn MessageStorePort>,
    converter: EventConverter,
    policy: RwLock<EnginePolicy>,
    event_tx: broadcast::Sender<Value>,
    debug_tx: broadcast::Sender<WireFrame>,
    shutdown_tx: broadcast::Sender<()>,
    loops: Mutex<JoinSet<()>>,
    last_status_at: Mutex<Option<Instant>>,
}

impl Engine {
    pub fn new(
        session: Arc<dyn ProtocolSession>,
        store: Arc<dyn MessageStorePort>,
        initial_config: &OneBotConfig,
        debug_tx: broadcast::Sender<WireFrame>,
    ) -> Arc<Self> {
        let converter = EventConverter::new(Arc::clone(&store));
        let (event_tx, _) = broadcast::channel(512);
        let (shutdown_tx, _) = broadcast::channel(4);

        let eng = Arc::new(Self {
            session,
            store,
            converter,
            policy: RwLock::new(EnginePolicy::from_cfg(initial_config)),
            event_tx,
            debug_tx,
            shutdown_tx,
            loops: Mutex::new(JoinSet::new()),
            last_status_at: Mutex::new(None),
        });
        eng.spawn_loops();
        eng
    }

    pub fn state(&self) -> SessionState {
        self.session.state()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<Value> {
        self.event_tx.subscribe()
    }

    pub async fn apply_policy(&self, cfg: &OneBotConfig) {
        let next = EnginePolicy::from_cfg(cfg);
        let mut guard = self.policy.write().await;
        if guard.status_cmd.trigger != next.status_cmd.trigger {
            *self.last_status_at.lock().await = None;
        }
        *guard = next;
    }

    pub async fn stop(&self) {
        let _ = self.shutdown_tx.send(());
        let mut guard = self.loops.lock().await;
        while guard.join_next().await.is_some() {}
    }

    pub async fn invoke(&self, action: &str, params: Value, echo: Option<Value>) -> ApiResponse {
        let start = Instant::now();
        let resp = match self.dispatch(action, &params).await {
            Ok(data) => ApiResponse::ok(data, echo),
            Err(err) => ApiResponse::from_error(&err, echo),
        };
        let ms = start.elapsed().as_millis() as u64;
        let bot_id = self.session.state().bot_id.to_string();
        let debug_resp = redact_wire_response(action, &resp);
        let _ = self.debug_tx.send(WireFrame::Action {
            bot_id,
            action: action.to_string(),
            params,
            response: debug_resp,
            ms,
        });
        resp
    }

    pub async fn invoke_json(&self, raw: &str) -> ApiResponse {
        let parsed: Value = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(e) => {
                return ApiResponse::failed(
                    RETCODE_BAD_REQUEST,
                    format!("invalid JSON: {e}"),
                    None,
                );
            }
        };
        let echo = parsed.get("echo").cloned();
        let Some(action) = parsed.get("action").and_then(Value::as_str) else {
            return ApiResponse::failed(RETCODE_BAD_REQUEST, "missing `action`", echo);
        };
        let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));
        self.invoke(action, params, echo).await
    }

    pub async fn quick_op(&self, event: &Value, op: &Value) -> Result<(), OneBotError> {
        if !op.is_object() {
            return Ok(());
        }
        let post_type = event.get("post_type").and_then(Value::as_str).unwrap_or("");
        match post_type {
            "message" => {
                let is_group = event.get("message_type").and_then(Value::as_str) == Some("group");
                let group_id = event.get("group_id").and_then(Value::as_i64);
                let user_id = event.get("user_id").and_then(Value::as_i64);
                let message_id = event.get("message_id").and_then(Value::as_i64);

                if let Some(reply_val) = op.get("reply")
                    && !reply_val.is_null()
                {
                    let auto_escape = get_bool(op, "auto_escape", false)?;
                    let mut segs = parse_message_input(reply_val, auto_escape)?;
                    if is_group
                        && get_bool(op, "at_sender", true)?
                        && let Some(uid) = user_id
                    {
                        segs.insert(0, OneBotSegment::text(" "));
                        segs.insert(0, OneBotSegment::at(uid.to_string()));
                    }
                    let _ = self
                        .send_segments(
                            if is_group { group_id } else { None },
                            if is_group { None } else { user_id },
                            &segs,
                        )
                        .await;
                }

                if get_bool(op, "delete", false)?
                    && let Some(mid) = message_id
                    && mid != 0
                    && let Ok(mid32) = i32::try_from(mid)
                {
                    let _ = self.recall_by_id(mid32).await;
                }

                if is_group && let (Some(gid), Some(uid)) = (group_id, user_id) {
                    if get_bool(op, "kick", false)? {
                        let _ = self
                            .session
                            .execute(SessionCmd::Group {
                                group_id: gid,
                                op: GroupOp::Kick {
                                    user_id: uid,
                                    reject_add: false,
                                },
                            })
                            .await;
                    }
                    if get_bool(op, "ban", false)? {
                        let duration_secs =
                            opt_int(op, "ban_duration")?.unwrap_or(1800).max(1) as u32;
                        let _ = self
                            .session
                            .execute(SessionCmd::Group {
                                group_id: gid,
                                op: GroupOp::Ban {
                                    user_id: uid,
                                    duration_secs,
                                },
                            })
                            .await;
                    }
                }
            }
            "request" => {
                let req_type = event
                    .get("request_type")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let Some(flag) = event.get("flag").and_then(Value::as_str) else {
                    return Ok(());
                };
                if op.get("approve").is_none() {
                    return Ok(());
                }
                let approve = get_bool(op, "approve", true)?;
                if req_type == "friend" {
                    let _ = self
                        .session
                        .execute(SessionCmd::ReviewReq(ReqDecision::Friend {
                            flag: flag.to_string(),
                            approve,
                        }))
                        .await;
                } else if req_type == "group" {
                    let sub_type = event
                        .get("sub_type")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    let reason = opt_str(op, "reason").unwrap_or_default();
                    let _ = self
                        .session
                        .execute(SessionCmd::ReviewReq(ReqDecision::Group {
                            flag: flag.to_string(),
                            sub_type,
                            approve,
                            reason,
                        }))
                        .await;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn spawn_loops(self: &Arc<Self>) {
        let mut set = self
            .loops
            .try_lock()
            .expect("loops uncontended during Engine::new");

        let eng_ev = Arc::clone(self);
        let mut dom_rx = self.session.subscribe();
        let mut shut_ev = self.shutdown_tx.subscribe();
        set.spawn(async move {
            loop {
                tokio::select! {
                    _ = shut_ev.recv() => break,
                    res = dom_rx.recv() => {
                        let dom_ev = match res {
                            Ok(ev) => ev,
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        };
                        let self_id = eng_ev.session.state().bot_id;
                        let sync_hist = eng_ev.policy.read().await.sync_history;
                        let ob_ev_opt = eng_ev.converter.convert_event(self_id, &dom_ev, sync_hist);

                        if let Some(ref ob_ev) = ob_ev_opt {
                            let _ = eng_ev.debug_tx.send(WireFrame::Event {
                                bot_id: self_id.to_string(),
                                event: ob_ev.clone(),
                            });
                        }

                        if let DomainEvent::MessageReceived(ref inc) = dom_ev
                            && eng_ev.maybe_reply_status(self_id, inc).await
                        {
                            continue;
                        }

                        if let Some(ob_ev) = ob_ev_opt {
                            let _ = eng_ev.event_tx.send(ob_ev);
                        }
                    }
                }
            }
        });

        let eng_hb = Arc::clone(self);
        let mut shut_hb = self.shutdown_tx.subscribe();
        set.spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = shut_hb.recv() => break,
                    _ = ticker.tick() => {
                        let st = eng_hb.session.state();
                        let hb = make_heartbeat_event(st.bot_id, st.online, 30_000);
                        let _ = eng_hb.event_tx.send(hb);
                    }
                }
            }
        });
    }

    async fn maybe_reply_status(&self, self_id: i64, inc: &InboundMessage) -> bool {
        if inc.sender_id == self_id {
            return false;
        }
        let cfg = self.policy.read().await.status_cmd.clone();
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
            let mut last = self.last_status_at.lock().await;
            if let Some(prev) = *last
                && prev.elapsed() < Duration::from_secs(cfg.cooldown_seconds)
            {
                return cfg.swallow;
            }
            *last = Some(Instant::now());
        }

        let st = self.session.state();
        let msg_count = match self.store.read(StoreQuery::Stats) {
            Ok(StoreRead::Stats(s)) => s.message_count,
            _ => 0,
        };
        let reply_text = format!(
            "XBot OneBot v11 Gateway v{}\n协议: {}\n实例: {} ({})\n状态: {}\n运行时间: {}s\n已存消息: {} 条",
            env!("CARGO_PKG_VERSION"),
            st.protocol,
            st.nickname,
            self_id,
            if st.online { "在线" } else { "离线" },
            st.uptime_secs,
            msg_count,
        );
        let _ = self
            .invoke(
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

    fn find_seq_id(&self, is_group: bool, session_id: i64, sequence: u64) -> Option<i32> {
        self.store
            .find_msg(MsgLookup::Seq {
                is_group,
                session_id,
                sequence,
            })
            .ok()
            .flatten()
            .map(|m| m.message_id)
    }

    async fn fetch_credentials(&self) -> Result<HashMap<String, String>, OneBotError> {
        match self.session.query(SessionQuery::Credentials).await? {
            QueryResult::Credentials(map) => Ok(map),
            _ => Ok(HashMap::new()),
        }
    }

    async fn send_segments(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        segs: &[OneBotSegment],
    ) -> Result<Value, OneBotError> {
        let elements = segments_to_elements(segs, |mid| {
            self.store
                .find_msg(MsgLookup::Id(mid))
                .ok()
                .flatten()
                .map(|r| (r.sequence, r.sender_id, r.timestamp))
        })?;
        if elements.is_empty() {
            return Err(OneBotError::BadParam(
                "message".into(),
                "message cannot be empty".into(),
            ));
        }

        let CmdResult::Receipt(receipt) = self
            .session
            .execute(SessionCmd::SendMsg {
                group_id,
                user_id,
                elements: elements.clone(),
            })
            .await?
        else {
            return Err(OneBotError::ActionFailed("missing send receipt".into()));
        };

        let st = self.session.state();
        let sync_hist = self.policy.read().await.sync_history;
        let (message_id, sent_event) = self.converter.record_outbound(
            (st.bot_id, &st.nickname),
            (group_id, user_id),
            receipt,
            &elements,
            sync_hist,
        );
        let _ = self.debug_tx.send(WireFrame::Event {
            bot_id: st.bot_id.to_string(),
            event: sent_event.clone(),
        });
        let _ = self.event_tx.send(sent_event);
        Ok(json!({ "message_id": message_id }))
    }

    async fn parse_forward_nodes(
        &self,
        segs: &[OneBotSegment],
    ) -> Result<Vec<ForwardNode>, OneBotError> {
        let st = self.session.state();
        let now = now_secs();
        let mut nodes = Vec::with_capacity(segs.len());

        for seg in segs {
            if seg.seg_type != "node" {
                return Err(OneBotError::BadParam(
                    "messages".into(),
                    "forward message array must contain only `node` segments".into(),
                ));
            }
            if let Some(ref_id) = seg
                .get_string_lossy("id")
                .or_else(|| seg.get_string_lossy("message_id"))
                && let Ok(mid) = ref_id.parse::<i32>()
                && let Some(row) = self.store.find_msg(MsgLookup::Id(mid))?
            {
                nodes.push(ForwardNode {
                    sender_id: row.sender_id,
                    sender_name: row.sender.nickname,
                    time: row.timestamp,
                    elements: row.elements,
                });
                continue;
            }

            let sender_id = seg
                .get_string_lossy("user_id")
                .or_else(|| seg.get_string_lossy("uin"))
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(st.bot_id);
            let sender_name = seg
                .get_string_lossy("nickname")
                .or_else(|| seg.get_string_lossy("name"))
                .unwrap_or_else(|| st.nickname.clone());
            let time = seg
                .get_string_lossy("time")
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(now);

            let content_val = seg
                .data
                .get("content")
                .or_else(|| seg.data.get("message"))
                .ok_or_else(|| {
                    OneBotError::BadParam("node.content".into(), "missing content".into())
                })?;
            let child_segs = parse_message_input(content_val, false)?;
            let elements = segments_to_elements(&child_segs, |mid| {
                self.store
                    .find_msg(MsgLookup::Id(mid))
                    .ok()
                    .flatten()
                    .map(|r| (r.sequence, r.sender_id, r.timestamp))
            })?;

            nodes.push(ForwardNode {
                sender_id,
                sender_name,
                time,
                elements,
            });
        }
        Ok(nodes)
    }

    async fn send_forward(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        segs: &[OneBotSegment],
    ) -> Result<Value, OneBotError> {
        let nodes = self.parse_forward_nodes(segs).await?;
        let CmdResult::ForwardId(res_id) = self
            .session
            .execute(SessionCmd::UploadForward {
                group_id,
                user_id,
                nodes,
            })
            .await?
        else {
            return Err(OneBotError::ActionFailed("missing forward res_id".into()));
        };

        let forward_seg = OneBotSegment::new("forward", [("id", Value::String(res_id.clone()))]);
        let sent = self
            .send_segments(group_id, user_id, &[forward_seg])
            .await?;
        let message_id = sent.get("message_id").and_then(Value::as_i64).unwrap_or(0);
        Ok(json!({
            "message_id": message_id,
            "res_id": res_id,
            "forward_id": res_id,
        }))
    }

    async fn recall_by_id(&self, message_id: i32) -> Result<(), OneBotError> {
        let row = self
            .store
            .find_msg(MsgLookup::Id(message_id))?
            .ok_or_else(|| OneBotError::ActionFailed(format!("message {message_id} not found")))?;
        let target = if row.is_group {
            RecallTarget::Group {
                group_id: row.session_id,
                sequence: row.sequence,
                random: row.random,
            }
        } else {
            RecallTarget::Private {
                user_id: row.session_id,
                sequence: row.sequence,
                client_sequence: row.client_sequence,
                random: row.random,
                timestamp: row.timestamp,
            }
        };
        self.session.execute(SessionCmd::Recall(target)).await?;
        Ok(())
    }

    async fn dispatch(&self, raw_action: &str, params: &Value) -> Result<Value, OneBotError> {
        let normalized = normalize_action(raw_action);
        match normalized {
            ".handle_quick_operation" => {
                let context_ev = params.get("context").cloned().unwrap_or(Value::Null);
                let op = params.get("operation").cloned().unwrap_or(Value::Null);
                self.quick_op(&context_ev, &op).await?;
                Ok(Value::Null)
            }
            "get_login_info" => {
                let st = self.session.state();
                Ok(json!({ "user_id": st.bot_id, "nickname": st.nickname }))
            }
            "get_status" => {
                let st = self.session.state();
                Ok(json!({
                    "online": st.online,
                    "good": st.online,
                    "time": st.uptime_secs,
                }))
            }
            "get_version_info" => Ok(json!({
                "app_name": "xbot",
                "app_version": env!("CARGO_PKG_VERSION"),
                "protocol_version": "v11",
            })),
            "can_send_image" | "can_send_record" => Ok(json!({ "yes": true })),
            "get_cookies" => {
                let creds = self.fetch_credentials().await?;
                let cookies = creds.get("cookies").cloned().unwrap_or_default();
                Ok(json!({ "cookies": cookies }))
            }
            "get_csrf_token" => {
                let creds = self.fetch_credentials().await?;
                let token: i32 = creds
                    .get("csrf_token")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                Ok(json!({ "token": token }))
            }
            "get_credentials" => {
                let creds = self.fetch_credentials().await?;
                let cookies = creds.get("cookies").cloned().unwrap_or_default();
                let token: i32 = creds
                    .get("csrf_token")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                Ok(json!({ "cookies": cookies, "csrf_token": token }))
            }
            "get_online_clients" => Ok(json!({ "clients": [] })),
            "clean_cache" => Ok(Value::Null),
            "check_url_safely" => Ok(json!({ "level": 1 })),

            "send_msg" => {
                let msg_type = opt_str(params, "message_type").unwrap_or_default();
                let group_id = opt_id(params, "group_id")?;
                let user_id = opt_uint(params, "user_id")?;
                let is_group = if msg_type == "group" {
                    true
                } else if msg_type == "private" {
                    false
                } else {
                    group_id.is_some()
                };
                let msg_val = params.get("message").ok_or_else(|| {
                    OneBotError::BadParam("message".into(), "missing message".into())
                })?;
                let auto_escape = get_bool(params, "auto_escape", false)?;
                let segs = parse_message_input(msg_val, auto_escape)?;
                if !segs.is_empty() && segs.iter().all(|s| s.seg_type == "node") {
                    return self
                        .send_forward(if is_group { group_id } else { None }, user_id, &segs)
                        .await;
                }
                self.send_segments(
                    if is_group {
                        Some(req_id(params, "group_id")?)
                    } else {
                        None
                    },
                    if is_group {
                        None
                    } else {
                        Some(req_uint(params, "user_id")?)
                    },
                    &segs,
                )
                .await
            }
            "send_private_msg" => {
                let user_id = req_uint(params, "user_id")?;
                let msg_val = params.get("message").ok_or_else(|| {
                    OneBotError::BadParam("message".into(), "missing message".into())
                })?;
                let auto_escape = get_bool(params, "auto_escape", false)?;
                let segs = parse_message_input(msg_val, auto_escape)?;
                self.send_segments(None, Some(user_id), &segs).await
            }
            "send_group_msg" => {
                let group_id = req_id(params, "group_id")?;
                let msg_val = params.get("message").ok_or_else(|| {
                    OneBotError::BadParam("message".into(), "missing message".into())
                })?;
                let auto_escape = get_bool(params, "auto_escape", false)?;
                let segs = parse_message_input(msg_val, auto_escape)?;
                self.send_segments(Some(group_id), None, &segs).await
            }
            "get_msg" => {
                let message_id = req_msg_id(params, "message_id")?;
                let row = self
                    .store
                    .find_msg(MsgLookup::Id(message_id))?
                    .ok_or_else(|| {
                        OneBotError::ActionFailed(format!("message {message_id} not found"))
                    })?;
                let mut out = row.event_json;
                out["real_id"] = json!(row.sequence);
                Ok(out)
            }
            "delete_msg" => {
                let message_id = req_msg_id(params, "message_id")?;
                self.recall_by_id(message_id).await?;
                Ok(Value::Null)
            }
            "send_group_forward_msg" => {
                let group_id = req_id(params, "group_id")?;
                let raw = params
                    .get("messages")
                    .or_else(|| params.get("message"))
                    .ok_or_else(|| OneBotError::BadParam("messages".into(), "required".into()))?;
                let segs = parse_message_input(raw, false)?;
                self.send_forward(Some(group_id), None, &segs).await
            }
            "send_private_forward_msg" => {
                let user_id = req_uint(params, "user_id")?;
                let raw = params
                    .get("messages")
                    .or_else(|| params.get("message"))
                    .ok_or_else(|| OneBotError::BadParam("messages".into(), "required".into()))?;
                let segs = parse_message_input(raw, false)?;
                self.send_forward(None, Some(user_id), &segs).await
            }
            "send_forward_msg" => {
                let group_id = opt_id(params, "group_id")?;
                let user_id = opt_uint(params, "user_id")?;
                if group_id.is_none() && user_id.is_none() {
                    return Err(OneBotError::BadParam(
                        "target".into(),
                        "either group_id or user_id is required".into(),
                    ));
                }
                let raw = params
                    .get("messages")
                    .or_else(|| params.get("message"))
                    .ok_or_else(|| OneBotError::BadParam("messages".into(), "required".into()))?;
                let segs = parse_message_input(raw, false)?;
                self.send_forward(group_id, user_id, &segs).await
            }
            "upload_forward_msg" | "upload_foward_msg" => {
                let group_id = opt_id(params, "group_id")?;
                let user_id = opt_uint(params, "user_id")?;
                let raw = params
                    .get("messages")
                    .or_else(|| params.get("message"))
                    .ok_or_else(|| OneBotError::BadParam("messages".into(), "required".into()))?;
                let segs = parse_message_input(raw, false)?;
                let nodes = self.parse_forward_nodes(&segs).await?;
                let CmdResult::ForwardId(res_id) = self
                    .session
                    .execute(SessionCmd::UploadForward {
                        group_id,
                        user_id,
                        nodes,
                    })
                    .await?
                else {
                    return Err(OneBotError::ActionFailed("missing forward res_id".into()));
                };
                Ok(json!({
                    "res_id": res_id,
                    "forward_id": res_id,
                    "message_id": 0,
                }))
            }
            "get_forward_msg" => {
                let raw_id = opt_str(params, "id")
                    .or_else(|| opt_str(params, "message_id"))
                    .ok_or_else(|| OneBotError::BadParam("id".into(), "missing id".into()))?;

                let mut session_hint: Option<(bool, i64)> = None;
                let res_id = if let Ok(mid) = raw_id.parse::<i32>()
                    && let Some(stored) = self.store.find_msg(MsgLookup::Id(mid))?
                {
                    session_hint = Some((stored.is_group, stored.session_id));
                    stored
                        .elements
                        .iter()
                        .find_map(|el| match el {
                            MessageElement::Forward { res_id } => Some(res_id.clone()),
                            _ => None,
                        })
                        .unwrap_or(raw_id)
                } else {
                    if let Ok(Some(gid)) = opt_id(params, "group_id") {
                        session_hint = Some((true, gid));
                    } else if let Ok(Some(uid)) = opt_uint(params, "user_id") {
                        session_hint = Some((false, uid));
                    }
                    raw_id
                };

                let known_groups: Vec<i64> = if session_hint.is_none() {
                    match self
                        .session
                        .query(SessionQuery::Groups { no_cache: false })
                        .await
                    {
                        Ok(QueryResult::Groups(list)) => {
                            list.into_iter().map(|g| g.group_id).collect()
                        }
                        _ => Vec::new(),
                    }
                } else {
                    Vec::new()
                };

                let QueryResult::ForwardNodes(nodes) = self
                    .session
                    .query(SessionQuery::ForwardNodes { res_id })
                    .await?
                else {
                    return Ok(json!({ "messages": [] }));
                };

                let formatted: Vec<Value> = nodes
                    .into_iter()
                    .map(|n| {
                        let segs = elements_to_segments(&n.elements, |orig_seq| {
                            if let Some((is_group, sid)) = session_hint
                                && let Some(mid) = self.find_seq_id(is_group, sid, orig_seq)
                            {
                                return Some(mid);
                            }
                            if let Some(mid) = self.find_seq_id(false, n.sender_id, orig_seq) {
                                return Some(mid);
                            }
                            known_groups
                                .iter()
                                .find_map(|&gid| self.find_seq_id(true, gid, orig_seq))
                        });
                        let raw_msg = segments_to_cq_string(&segs);
                        json!({
                            "type": "node",
                            "data": {
                                "user_id": n.sender_id,
                                "nickname": n.sender_name,
                                "time": n.time,
                                "message": segs,
                                "content": segs,
                                "raw_message": raw_msg,
                            }
                        })
                    })
                    .collect();
                Ok(json!({ "messages": formatted }))
            }
            "forward_friend_single_msg" => {
                let user_id = req_uint(params, "user_id")?;
                let mid = req_msg_id(params, "message_id")?;
                let row = self
                    .store
                    .find_msg(MsgLookup::Id(mid))?
                    .ok_or_else(|| OneBotError::ActionFailed(format!("message {mid} not found")))?;
                let segs = elements_to_segments(&row.elements, |orig_seq| {
                    self.find_seq_id(row.is_group, row.session_id, orig_seq)
                });
                self.send_segments(None, Some(user_id), &segs).await
            }
            "forward_group_single_msg" => {
                let group_id = req_id(params, "group_id")?;
                let mid = req_msg_id(params, "message_id")?;
                let row = self
                    .store
                    .find_msg(MsgLookup::Id(mid))?
                    .ok_or_else(|| OneBotError::ActionFailed(format!("message {mid} not found")))?;
                let segs = elements_to_segments(&row.elements, |orig_seq| {
                    self.find_seq_id(row.is_group, row.session_id, orig_seq)
                });
                self.send_segments(Some(group_id), None, &segs).await
            }
            "get_group_msg_history" => {
                let group_id = req_id(params, "group_id")?;
                let count = opt_int(params, "count")?.unwrap_or(20).clamp(1, 200) as usize;
                let reverse = get_bool(params, "reverse_order", true)?;
                let StoreRead::History(messages) = self.store.read(StoreQuery::History {
                    is_group: true,
                    session_id: group_id,
                    count,
                    reverse,
                })?
                else {
                    return Ok(json!({ "messages": [] }));
                };
                Ok(json!({ "messages": messages }))
            }
            "get_friend_msg_history" => {
                let user_id = req_uint(params, "user_id")?;
                let count = opt_int(params, "count")?.unwrap_or(20).clamp(1, 200) as usize;
                let reverse = get_bool(params, "reverse_order", true)?;
                let StoreRead::History(messages) = self.store.read(StoreQuery::History {
                    is_group: false,
                    session_id: user_id,
                    count,
                    reverse,
                })?
                else {
                    return Ok(json!({ "messages": [] }));
                };
                Ok(json!({ "messages": messages }))
            }
            "mark_msg_as_read"
            | "mark_group_msg_as_read"
            | "mark_private_msg_as_read"
            | "_mark_all_as_read" => Ok(Value::Null),

            "get_friend_list" => {
                let no_cache = get_bool(params, "no_cache", false)?;
                let QueryResult::Friends(list) = self
                    .session
                    .query(SessionQuery::Friends { no_cache })
                    .await?
                else {
                    return Ok(json!([]));
                };
                let items: Vec<Value> = list
                    .into_iter()
                    .map(|f| {
                        json!({
                            "user_id": f.user_id,
                            "nickname": f.nickname,
                            "remark": f.remark,
                            "sex": f.sex,
                            "age": f.age,
                            "qid": f.qid,
                            "category_id": f.category_id,
                        })
                    })
                    .collect();
                Ok(Value::Array(items))
            }
            "get_stranger_info" => {
                let user_id = req_uint(params, "user_id")?;
                let QueryResult::Stranger(p) = self
                    .session
                    .query(SessionQuery::Stranger { user_id })
                    .await?
                else {
                    return Err(OneBotError::ActionFailed(
                        "unexpected stranger response".into(),
                    ));
                };
                Ok(json!({
                    "user_id": p.user_id,
                    "uid": p.uid,
                    "qid": p.qid,
                    "nickname": p.nickname,
                    "remark": p.remark,
                    "sex": p.sex,
                    "age": p.age,
                    "long_nick": p.signature,
                    "level": p.level,
                    "qq_level": p.level,
                    "reg_time": p.reg_time,
                }))
            }
            "send_like" => {
                let user_id = req_uint(params, "user_id")?;
                let times = opt_int(params, "times")?.unwrap_or(1).clamp(1, 20) as u32;
                self.session
                    .execute(SessionCmd::Social(SocialOp::Like { user_id, times }))
                    .await?;
                Ok(Value::Null)
            }
            "send_poke" | "friend_poke" | "group_poke" => {
                let user_id = opt_uint(params, "user_id")?
                    .or(opt_uint(params, "target_id")?)
                    .ok_or_else(|| OneBotError::BadParam("user_id".into(), "required".into()))?;
                let group_id = if normalized == "friend_poke" {
                    None
                } else if normalized == "group_poke" {
                    Some(req_id(params, "group_id")?)
                } else {
                    opt_id(params, "group_id")?
                };
                self.session
                    .execute(SessionCmd::Social(SocialOp::Poke { user_id, group_id }))
                    .await?;
                Ok(Value::Null)
            }
            "set_msg_emoji_like" | "set_group_reaction" => {
                let mid = req_msg_id(params, "message_id")?;
                let code = opt_str(params, "emoji_id")
                    .or_else(|| opt_str(params, "code"))
                    .ok_or_else(|| {
                        OneBotError::BadParam("emoji_id".into(), "missing emoji_id".into())
                    })?;
                let is_add = if params.get("is_set").is_some() {
                    get_bool(params, "is_set", true)?
                } else {
                    get_bool(params, "set", true)?
                };
                let row = self
                    .store
                    .find_msg(MsgLookup::Id(mid))?
                    .ok_or_else(|| OneBotError::ActionFailed(format!("message {mid} not found")))?;
                if !row.is_group {
                    return Err(OneBotError::BadParam(
                        "message_id".into(),
                        "emoji reaction requires a group message".into(),
                    ));
                }
                self.session
                    .execute(SessionCmd::Group {
                        group_id: row.session_id,
                        op: GroupOp::React {
                            sequence: row.sequence,
                            emoji_id: code.clone(),
                            is_add,
                        },
                    })
                    .await?;
                let _ = self.store.write(StoreWrite::Reaction {
                    group_id: row.session_id,
                    sequence: row.sequence,
                    emoji_id: code,
                    user_id: self.session.state().bot_id,
                    is_add,
                    timestamp: now_secs(),
                });
                Ok(Value::Null)
            }
            "get_msg_emoji_likes" => {
                let mid = req_msg_id(params, "message_id")?;
                let row = self
                    .store
                    .find_msg(MsgLookup::Id(mid))?
                    .ok_or_else(|| OneBotError::ActionFailed(format!("message {mid} not found")))?;
                if !row.is_group {
                    return Err(OneBotError::BadParam(
                        "message_id".into(),
                        "emoji reaction requires a group message".into(),
                    ));
                }
                let StoreRead::Reactions(list) = self.store.read(StoreQuery::Reactions {
                    group_id: row.session_id,
                    sequence: row.sequence,
                })?
                else {
                    return Ok(json!([]));
                };
                let items: Vec<Value> = list
                    .into_iter()
                    .map(|r| {
                        let users: Vec<Value> = r
                            .users
                            .into_iter()
                            .map(|u| json!({ "user_id": u }))
                            .collect();
                        json!({
                            "emoji_id": r.emoji_id,
                            "emoji_type": r.emoji_type.to_string(),
                            "count": r.count,
                            "last_reaction_time": r.last_reaction_time,
                            "users": users,
                        })
                    })
                    .collect();
                Ok(Value::Array(items))
            }
            "set_friend_add_request" => {
                let flag = req_str(params, "flag")?;
                let approve = get_bool(params, "approve", true)?;
                self.session
                    .execute(SessionCmd::ReviewReq(ReqDecision::Friend { flag, approve }))
                    .await?;
                Ok(Value::Null)
            }

            "get_group_list" => {
                let no_cache = get_bool(params, "no_cache", false)?;
                let QueryResult::Groups(list) = self
                    .session
                    .query(SessionQuery::Groups { no_cache })
                    .await?
                else {
                    return Ok(json!([]));
                };
                let items: Vec<Value> = list
                    .into_iter()
                    .map(|g| {
                        json!({
                            "group_id": g.group_id,
                            "group_name": g.group_name,
                            "group_remark": g.group_remark,
                            "member_count": g.member_count,
                            "max_member_count": g.max_member_count,
                            "group_create_time": g.created_time,
                            "group_memo": g.announcement,
                            "group_description": g.description,
                            "group_all_shut": if g.all_shut_up { -1 } else { 0 },
                        })
                    })
                    .collect();
                Ok(Value::Array(items))
            }
            "get_group_info" => {
                let group_id = req_id(params, "group_id")?;
                let no_cache = get_bool(params, "no_cache", false)?;
                let QueryResult::Groups(list) = self
                    .session
                    .query(SessionQuery::Groups { no_cache })
                    .await?
                else {
                    return Err(OneBotError::ActionFailed(format!(
                        "group {group_id} not found"
                    )));
                };
                let g = list
                    .into_iter()
                    .find(|i| i.group_id == group_id)
                    .ok_or_else(|| {
                        OneBotError::ActionFailed(format!("group {group_id} not found"))
                    })?;
                Ok(json!({
                    "group_id": g.group_id,
                    "group_name": g.group_name,
                    "group_remark": g.group_remark,
                    "member_count": g.member_count,
                    "max_member_count": g.max_member_count,
                    "group_create_time": g.created_time,
                    "group_level": 0,
                    "group_memo": g.announcement,
                    "group_description": g.description,
                    "group_all_shut": if g.all_shut_up { -1 } else { 0 },
                }))
            }
            "get_group_member_list" => {
                let group_id = req_id(params, "group_id")?;
                let no_cache = get_bool(params, "no_cache", false)?;
                let QueryResult::GroupMembers(members) = self
                    .session
                    .query(SessionQuery::GroupMembers { group_id, no_cache })
                    .await?
                else {
                    return Ok(json!([]));
                };
                let items: Vec<Value> = members
                    .into_iter()
                    .map(|m| {
                        json!({
                            "group_id": m.group_id,
                            "user_id": m.user_id,
                            "nickname": m.nickname,
                            "card": m.card,
                            "sex": "unknown",
                            "age": 0,
                            "area": "",
                            "join_time": m.join_time,
                            "last_sent_time": m.last_sent_time,
                            "level": m.level.to_string(),
                            "role": m.role,
                            "unfriendly": false,
                            "title": m.special_title,
                            "title_expire_time": 0,
                            "card_changeable": true,
                            "shut_up_timestamp": m.shut_up_timestamp,
                        })
                    })
                    .collect();
                Ok(Value::Array(items))
            }
            "get_group_member_info" => {
                let group_id = req_id(params, "group_id")?;
                let user_id = req_uint(params, "user_id")?;
                let no_cache = get_bool(params, "no_cache", false)?;
                let QueryResult::GroupMembers(members) = self
                    .session
                    .query(SessionQuery::GroupMembers { group_id, no_cache })
                    .await?
                else {
                    return Err(OneBotError::ActionFailed(format!(
                        "member {user_id} not found in group {group_id}"
                    )));
                };
                let m = members
                    .into_iter()
                    .find(|i| i.user_id == user_id)
                    .ok_or_else(|| {
                        OneBotError::ActionFailed(format!(
                            "member {user_id} not found in group {group_id}"
                        ))
                    })?;
                Ok(json!({
                    "group_id": m.group_id,
                    "user_id": m.user_id,
                    "nickname": m.nickname,
                    "card": m.card,
                    "sex": "unknown",
                    "age": 0,
                    "area": "",
                    "join_time": m.join_time,
                    "last_sent_time": m.last_sent_time,
                    "level": m.level.to_string(),
                    "role": m.role,
                    "unfriendly": false,
                    "title": m.special_title,
                    "title_expire_time": 0,
                    "card_changeable": true,
                    "shut_up_timestamp": m.shut_up_timestamp,
                }))
            }
            "get_group_honor_info" => {
                let group_id = req_id(params, "group_id")?;
                Ok(json!({
                    "group_id": group_id,
                    "talkative_list": [],
                    "performer_list": [],
                    "legend_list": [],
                    "strong_newbie_list": [],
                    "emotion_list": [],
                }))
            }
            "get_group_system_msg" => {
                let count = opt_int(params, "count")?.unwrap_or(50).clamp(1, 100) as u64;
                let QueryResult::GroupNotices(notifs) = self
                    .session
                    .query(SessionQuery::GroupNotices { count })
                    .await?
                else {
                    return Ok(json!({ "invited_requests": [], "join_requests": [] }));
                };
                let mut invited = Vec::new();
                let mut join_reqs = Vec::new();
                for n in notifs {
                    let entry = json!({
                        "request_id": n.seq,
                        "group_id": n.group_id,
                        "invitor_uin": n.inviter_id,
                        "requester_uin": n.target_id,
                        "message": n.comment,
                        "checked": n.state != 1,
                        "actor": 0,
                        "flag": n.flag,
                    });
                    if n.notif_type == 22 {
                        invited.push(entry);
                    } else {
                        join_reqs.push(entry);
                    }
                }
                Ok(json!({
                    "invited_requests": invited,
                    "join_requests": join_reqs,
                }))
            }
            "set_group_kick" => {
                let group_id = req_id(params, "group_id")?;
                let user_id = req_uint(params, "user_id")?;
                let reject_add = get_bool(params, "reject_add_request", false)?;
                self.session
                    .execute(SessionCmd::Group {
                        group_id,
                        op: GroupOp::Kick {
                            user_id,
                            reject_add,
                        },
                    })
                    .await?;
                Ok(Value::Null)
            }
            "set_group_ban" => {
                let group_id = req_id(params, "group_id")?;
                let user_id = req_uint(params, "user_id")?;
                let duration_secs = opt_int(params, "duration")?.unwrap_or(1800).max(0) as u32;
                self.session
                    .execute(SessionCmd::Group {
                        group_id,
                        op: GroupOp::Ban {
                            user_id,
                            duration_secs,
                        },
                    })
                    .await?;
                Ok(Value::Null)
            }
            "set_group_whole_ban" => {
                let group_id = req_id(params, "group_id")?;
                let enable = get_bool(params, "enable", true)?;
                self.session
                    .execute(SessionCmd::Group {
                        group_id,
                        op: GroupOp::WholeBan { enable },
                    })
                    .await?;
                Ok(Value::Null)
            }
            "set_group_admin" => {
                let group_id = req_id(params, "group_id")?;
                let user_id = req_uint(params, "user_id")?;
                let enable = get_bool(params, "enable", true)?;
                self.session
                    .execute(SessionCmd::Group {
                        group_id,
                        op: GroupOp::SetAdmin { user_id, enable },
                    })
                    .await?;
                Ok(Value::Null)
            }
            "set_group_card" => {
                let group_id = req_id(params, "group_id")?;
                let user_id = req_uint(params, "user_id")?;
                let card = opt_str(params, "card").unwrap_or_default();
                self.session
                    .execute(SessionCmd::Group {
                        group_id,
                        op: GroupOp::SetCard { user_id, card },
                    })
                    .await?;
                Ok(Value::Null)
            }
            "set_group_name" => {
                let group_id = req_id(params, "group_id")?;
                let name = req_str(params, "group_name")?;
                self.session
                    .execute(SessionCmd::Group {
                        group_id,
                        op: GroupOp::SetName { name },
                    })
                    .await?;
                Ok(Value::Null)
            }
            "set_group_special_title" => {
                let group_id = req_id(params, "group_id")?;
                let user_id = req_uint(params, "user_id")?;
                let title = opt_str(params, "special_title").unwrap_or_default();
                self.session
                    .execute(SessionCmd::Group {
                        group_id,
                        op: GroupOp::SetTitle { user_id, title },
                    })
                    .await?;
                Ok(Value::Null)
            }
            "set_group_leave" => {
                let group_id = req_id(params, "group_id")?;
                self.session
                    .execute(SessionCmd::Group {
                        group_id,
                        op: GroupOp::Leave,
                    })
                    .await?;
                Ok(Value::Null)
            }
            "set_group_anonymous" | "set_group_anonymous_ban" => Ok(Value::Null),
            "set_group_add_request" => {
                let flag = req_str(params, "flag")?;
                let sub_type = opt_str(params, "sub_type").or_else(|| opt_str(params, "type"));
                let approve = get_bool(params, "approve", true)?;
                let reason = opt_str(params, "reason").unwrap_or_default();
                self.session
                    .execute(SessionCmd::ReviewReq(ReqDecision::Group {
                        flag,
                        sub_type,
                        approve,
                        reason,
                    }))
                    .await?;
                Ok(Value::Null)
            }

            "get_image" | "get_record" | "get_file" => {
                let media_type = match normalized {
                    "get_image" => "image",
                    "get_record" => "record",
                    _ => "file",
                }
                .to_string();
                let key = opt_str(params, "file")
                    .or_else(|| opt_str(params, "file_id"))
                    .ok_or_else(|| {
                        OneBotError::BadParam("file".into(), "missing file key".into())
                    })?;

                if let StoreRead::Media(Some(rec)) = self.store.read(StoreQuery::Media {
                    media_type,
                    file_key: key.clone(),
                })? {
                    let fresh_url = if !rec.file_uuid.is_empty() {
                        match self
                            .session
                            .query(SessionQuery::MediaUrl {
                                file_key: rec.file_uuid,
                            })
                            .await
                        {
                            Ok(QueryResult::MediaUrl(u)) => u,
                            _ => rec.url,
                        }
                    } else {
                        rec.url
                    };
                    return Ok(json!({
                        "file": rec.local_path,
                        "url": fresh_url,
                        "file_size": rec.file_size.to_string(),
                        "file_name": rec.file_name,
                    }));
                }
                Ok(json!({
                    "file": key,
                    "url": "",
                    "file_size": "0",
                    "file_name": key,
                }))
            }
            "get_rkey" | "nc_get_rkey" => Ok(json!([])),

            other => Err(OneBotError::UnknownAction(other.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::catalog::action_catalog;
    use crate::types::RETCODE_UNKNOWN_ACTION;
    use xbot_adapter_sandbox::SandboxSession;
    use xbot_infra::SqliteMessageStore;

    fn make_test_engine() -> Arc<Engine> {
        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_001, "XBot-Test".to_string(), 888_001);
        let store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let (debug_tx, _) = broadcast::channel(64);
        Engine::new(session, store, &OneBotConfig::default(), debug_tx)
    }

    #[tokio::test]
    async fn test_action_catalog_completeness_and_dispatch() {
        let catalog = action_catalog();
        let names: HashSet<&str> = catalog.iter().map(|a| a.name).collect();
        assert_eq!(names.len(), catalog.len());

        let eng = make_test_engine();
        eng.session.set_online(true).await.unwrap();

        for meta in &catalog {
            let res = eng.invoke(meta.name, json!({}), None).await;
            assert_ne!(
                res.retcode, RETCODE_UNKNOWN_ACTION,
                "catalog action `{}` returned UnknownAction",
                meta.name
            );
            for alias in &meta.aliases {
                let alias_res = eng.invoke(alias, json!({}), None).await;
                assert_ne!(
                    alias_res.retcode, RETCODE_UNKNOWN_ACTION,
                    "catalog alias `{alias}` returned UnknownAction"
                );
            }
        }
        eng.stop().await;
    }

    #[tokio::test]
    async fn test_private_emoji_likes_rejected_and_forward_reply_lookup() {
        let eng = make_test_engine();
        eng.session.set_online(true).await.unwrap();

        let priv_sent = eng
            .invoke(
                "send_private_msg",
                json!({ "user_id": 20001, "message": "private hello" }),
                None,
            )
            .await;
        let priv_mid = priv_sent.data["message_id"].as_i64().unwrap();

        let emoji_err = eng
            .invoke(
                "get_msg_emoji_likes",
                json!({ "message_id": priv_mid }),
                None,
            )
            .await;
        assert_eq!(emoji_err.retcode, RETCODE_BAD_REQUEST);

        let m1_sent = eng
            .invoke(
                "send_group_msg",
                json!({ "group_id": 888_001, "message": "root group msg" }),
                None,
            )
            .await;
        let m1_id = m1_sent.data["message_id"].as_i64().unwrap() as i32;

        let m2_sent = eng
            .invoke(
                "send_group_msg",
                json!({
                    "group_id": 888_001,
                    "message": format!("[CQ:reply,id={m1_id}]replying to root")
                }),
                None,
            )
            .await;
        let m2_id = m2_sent.data["message_id"].as_i64().unwrap() as i32;

        let fwd_single = eng
            .invoke(
                "forward_group_single_msg",
                json!({ "group_id": 888_001, "message_id": m2_id }),
                None,
            )
            .await;
        let fwd_single_id = fwd_single.data["message_id"].as_i64().unwrap() as i32;
        let fwd_single_row = eng
            .store
            .find_msg(MsgLookup::Id(fwd_single_id))
            .unwrap()
            .unwrap();
        let orig_m1_row = eng.store.find_msg(MsgLookup::Id(m1_id)).unwrap().unwrap();
        assert!(fwd_single_row.elements.iter().any(|el| matches!(
            el,
            MessageElement::Reply { sequence, .. } if *sequence == orig_m1_row.sequence
        )));

        let fwd_multi = eng
            .invoke(
                "send_group_forward_msg",
                json!({
                    "group_id": 888_001,
                    "messages": [{ "type": "node", "data": { "id": m2_id.to_string() } }]
                }),
                None,
            )
            .await;
        let res_id = fwd_multi.data["res_id"].as_str().unwrap().to_string();

        let fetched = eng
            .invoke("get_forward_msg", json!({ "id": res_id }), None)
            .await;
        let reply_seg_id = fetched.data["messages"][0]["data"]["message"][0]["data"]["id"]
            .as_str()
            .unwrap();
        assert_eq!(reply_seg_id, m1_id.to_string());

        eng.stop().await;

        // Verify negative group_id (e.g. Telegram supergroup) and >53-bit string user_id
        let tg_sess: Arc<dyn ProtocolSession> =
            SandboxSession::new(1_234_567_890_123_456_789, "TG-Bot".into(), -100_123_456_789);
        tg_sess.set_online(true).await.unwrap();
        let tg_store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let (dbg_tx, _) = broadcast::channel(16);
        let tg_eng = Engine::new(tg_sess, tg_store, &OneBotConfig::default(), dbg_tx);

        let neg_grp = tg_eng
            .invoke(
                "send_group_msg",
                json!({ "group_id": "-100123456789", "message": "hi supergroup" }),
                None,
            )
            .await;
        assert_eq!(neg_grp.retcode, 0);

        let neg_info = tg_eng
            .invoke(
                "get_group_info",
                json!({ "group_id": -100_123_456_789i64 }),
                None,
            )
            .await;
        assert_eq!(neg_info.retcode, 0);
        assert_eq!(neg_info.data["group_id"], -100_123_456_789i64);

        let snow_priv = tg_eng
            .invoke(
                "send_private_msg",
                json!({ "user_id": "1234567890123456789", "message": "hi snowflake" }),
                None,
            )
            .await;
        assert_eq!(snow_priv.retcode, 0);
        tg_eng.stop().await;
    }
}
