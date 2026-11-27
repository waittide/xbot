use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{Semaphore, broadcast, mpsc};
use tokio::task::JoinSet;

use crate::config::{MessageFormat, WsRole};
use crate::converter::{make_heartbeat_event, make_lifecycle_event, shape_event_for_adapter};
use crate::engine::Engine;
use crate::types::{ApiResponse, RETCODE_BAD_REQUEST};

const MAX_CONCURRENT_WS_API_TASKS: usize = 64;

pub async fn handle_ws_socket(
    socket: WebSocket,
    engine: Arc<Engine>,
    role: WsRole,
    format: MessageFormat,
    report_self: bool,
    shutdown_tx: broadcast::Sender<()>,
) {
    let mut shutdown_rx = shutdown_tx.subscribe();
    drop(shutdown_tx);

    let (mut sink, mut stream) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<Message>(256);

    if role.pushes_events() {
        let st = engine.state();
        for ev in [
            make_lifecycle_event(st.bot_id, "connect", st.online),
            make_lifecycle_event(st.bot_id, "enable", st.online),
            make_heartbeat_event(st.bot_id, st.online, 30_000),
        ] {
            let _ = out_tx.send(Message::Text(ev.to_string().into())).await;
        }
    }

    let mut event_rx = engine.subscribe_events();
    let out_events = out_tx.clone();
    let event_task = tokio::spawn(async move {
        if !role.pushes_events() {
            return;
        }
        let mut ping_ticker = tokio::time::interval(Duration::from_secs(30));
        ping_ticker.tick().await;
        loop {
            tokio::select! {
                _ = ping_ticker.tick() => {
                    if out_events.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break;
                    }
                }
                res = event_rx.recv() => {
                    let ev = match res {
                        Ok(ev) => ev,
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    };
                    let Some(shaped) = shape_event_for_adapter(&ev, format, report_self) else {
                        continue;
                    };
                    if out_events.send(Message::Text(shaped.to_string().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut sink_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let is_close = matches!(msg, Message::Close(_));
            if sink.send(msg).await.is_err() || is_close {
                break;
            }
        }
        let _ = sink.close().await;
    });

    let api_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_WS_API_TASKS));
    let mut api_tasks = JoinSet::new();
    let mut shutting_down = false;

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                shutting_down = true;
                break;
            }
            Some(_) = api_tasks.join_next(), if !api_tasks.is_empty() => {}
            maybe_frame = stream.next() => {
                let raw_text = match maybe_frame {
                    Some(Ok(Message::Text(text))) => {
                        if !role.accepts_api() {
                            continue;
                        }
                        text.to_string()
                    }
                    Some(Ok(Message::Binary(bin))) => {
                        if !role.accepts_api() {
                            continue;
                        }
                        match std::str::from_utf8(&bin) {
                            Ok(s) => s.to_string(),
                            Err(e) => {
                                let resp = ApiResponse::failed(
                                    RETCODE_BAD_REQUEST,
                                    format!("invalid UTF-8 binary frame: {e}"),
                                    None,
                                );
                                if let Ok(json_str) = serde_json::to_string(&resp) {
                                    let _ = out_tx.send(Message::Text(json_str.into())).await;
                                }
                                continue;
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => continue,
                };

                let permit = tokio::select! {
                    _ = shutdown_rx.recv() => {
                        shutting_down = true;
                        break;
                    }
                    res = Arc::clone(&api_sem).acquire_owned() => match res {
                        Ok(p) => p,
                        Err(_) => break,
                    },
                };

                let eng = Arc::clone(&engine);
                let reply_tx = out_tx.clone();
                api_tasks.spawn(async move {
                    let _permit = permit;
                    let resp = eng.invoke_json(&raw_text).await;
                    if let Ok(json_str) = serde_json::to_string(&resp) {
                        let _ = reply_tx.send(Message::Text(json_str.into())).await;
                    }
                });
            }
        }
    }

    event_task.abort();
    let _ = event_task.await;
    api_tasks.abort_all();
    while api_tasks.join_next().await.is_some() {}

    let sent_close = shutting_down && out_tx.try_send(Message::Close(None)).is_ok();
    drop(out_tx);
    if sent_close {
        let _ = tokio::time::timeout(Duration::from_millis(200), &mut sink_task).await;
    }
    sink_task.abort();
    let _ = sink_task.await;
}
