mod http_post;
mod http_server;
mod util;
mod ws_client;
mod ws_conn;
mod ws_server;

use std::sync::Arc;

use dashmap::DashMap;
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinSet;

use crate::config::OneBotConfig;
use crate::engine::Engine;
use crate::types::AdapterStatus;
use util::now_unix_ms;

pub type StatusNotifier = Arc<dyn Fn() + Send + Sync>;

pub(super) fn set_adapter_status(
    statuses: &DashMap<String, AdapterStatus>,
    notify: &StatusNotifier,
    key: String,
    next: AdapterStatus,
) {
    let changed = match statuses.insert(key, next.clone()) {
        Some(prev) => {
            prev.status != next.status
                || prev.detail != next.detail
                || prev.last_error != next.last_error
        }
        None => true,
    };
    if changed {
        notify();
    }
}

struct RunningPool {
    shutdowns: Vec<broadcast::Sender<()>>,
    tasks: JoinSet<()>,
}

pub struct AdapterManager {
    statuses: Arc<DashMap<String, AdapterStatus>>,
    on_change: StatusNotifier,
    running: Mutex<RunningPool>,
}

impl Default for AdapterManager {
    fn default() -> Self {
        Self::new(Arc::new(|| {}))
    }
}

impl AdapterManager {
    pub fn new(on_change: StatusNotifier) -> Self {
        Self {
            statuses: Arc::new(DashMap::new()),
            on_change,
            running: Mutex::new(RunningPool {
                shutdowns: Vec::new(),
                tasks: JoinSet::new(),
            }),
        }
    }

    pub fn statuses_snapshot(&self) -> Vec<AdapterStatus> {
        let mut out: Vec<AdapterStatus> = self.statuses.iter().map(|e| e.value().clone()).collect();
        out.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
        out
    }

    pub async fn stop_all(&self) {
        let mut guard = self.running.lock().await;
        for shut in guard.shutdowns.drain(..) {
            let _ = shut.send(());
        }
        while guard.tasks.join_next().await.is_some() {}
        self.statuses.clear();
    }

    pub async fn reload(&self, engine: &Arc<Engine>, cfg: &OneBotConfig) -> Vec<String> {
        self.stop_all().await;
        let mut errors = Vec::new();
        let mut guard = self.running.lock().await;

        for hs in &cfg.networks.http_servers {
            let key = format!("httpServers:{}", hs.name);
            if !hs.enabled {
                self.statuses.insert(
                    key,
                    AdapterStatus {
                        name: hs.name.clone(),
                        kind: "httpServers".to_string(),
                        status: "disabled".to_string(),
                        detail: format!("{}:{}{}", hs.host, hs.port, hs.path),
                        last_error: None,
                        last_error_at: None,
                    },
                );
                continue;
            }
            let (shut_tx, _) = broadcast::channel(2);
            match http_server::spawn_http_server(
                Arc::clone(engine),
                hs.clone(),
                Arc::clone(&self.statuses),
                shut_tx.clone(),
                &mut guard.tasks,
            )
            .await
            {
                Ok(()) => guard.shutdowns.push(shut_tx),
                Err(e) => {
                    errors.push(format!("HTTP server `{}`: {e}", hs.name));
                    self.statuses.insert(
                        key,
                        AdapterStatus {
                            name: hs.name.clone(),
                            kind: "httpServers".to_string(),
                            status: "down".to_string(),
                            detail: format!("{}:{}", hs.host, hs.port),
                            last_error: Some(e),
                            last_error_at: Some(now_unix_ms()),
                        },
                    );
                }
            }
        }

        for hc in &cfg.networks.http_clients {
            let key = format!("httpClients:{}", hc.name);
            if !hc.enabled {
                self.statuses.insert(
                    key,
                    AdapterStatus {
                        name: hc.name.clone(),
                        kind: "httpClients".to_string(),
                        status: "disabled".to_string(),
                        detail: hc.url.clone(),
                        last_error: None,
                        last_error_at: None,
                    },
                );
                continue;
            }
            let (shut_tx, shut_rx) = broadcast::channel(2);
            http_post::spawn_http_post(
                Arc::clone(engine),
                hc.clone(),
                Arc::clone(&self.statuses),
                Arc::clone(&self.on_change),
                shut_rx,
                &mut guard.tasks,
            );
            guard.shutdowns.push(shut_tx);
        }

        for ws in &cfg.networks.ws_servers {
            let key = format!("wsServers:{}", ws.name);
            if !ws.enabled {
                self.statuses.insert(
                    key,
                    AdapterStatus {
                        name: ws.name.clone(),
                        kind: "wsServers".to_string(),
                        status: "disabled".to_string(),
                        detail: format!("{}:{}{}", ws.host, ws.port, ws.path),
                        last_error: None,
                        last_error_at: None,
                    },
                );
                continue;
            }
            let (shut_tx, _) = broadcast::channel(2);
            match ws_server::spawn_ws_server(
                Arc::clone(engine),
                ws.clone(),
                Arc::clone(&self.statuses),
                shut_tx.clone(),
                &mut guard.tasks,
            )
            .await
            {
                Ok(()) => guard.shutdowns.push(shut_tx),
                Err(e) => {
                    errors.push(format!("WS server `{}`: {e}", ws.name));
                    self.statuses.insert(
                        key,
                        AdapterStatus {
                            name: ws.name.clone(),
                            kind: "wsServers".to_string(),
                            status: "down".to_string(),
                            detail: format!("{}:{}", ws.host, ws.port),
                            last_error: Some(e),
                            last_error_at: Some(now_unix_ms()),
                        },
                    );
                }
            }
        }

        for wc in &cfg.networks.ws_clients {
            let key = format!("wsClients:{}", wc.name);
            if !wc.enabled {
                self.statuses.insert(
                    key,
                    AdapterStatus {
                        name: wc.name.clone(),
                        kind: "wsClients".to_string(),
                        status: "disabled".to_string(),
                        detail: wc.url.clone(),
                        last_error: None,
                        last_error_at: None,
                    },
                );
                continue;
            }
            let (shut_tx, shut_rx) = broadcast::channel(2);
            ws_client::spawn_ws_client(
                Arc::clone(engine),
                wc.clone(),
                Arc::clone(&self.statuses),
                Arc::clone(&self.on_change),
                shut_rx,
                &mut guard.tasks,
            );
            guard.shutdowns.push(shut_tx);
        }

        errors
    }
}
