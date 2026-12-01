mod http_post;
mod http_server;
mod util;
mod ws_client;
mod ws_conn;
mod ws_server;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dashmap::DashMap;
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinSet;

use crate::config::{
    HttpClientConfig, HttpServerConfig, OneBotConfig, WsClientConfig, WsServerConfig,
};
use crate::engine::Engine;
use crate::types::AdapterStatus;
use util::now_unix_ms;

pub type StatusNotifier = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub struct ReloadReport {
    pub errors: Vec<String>,
    pub reloaded: Vec<String>,
    pub stopped: Vec<String>,
}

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

#[derive(Clone, PartialEq, Eq)]
enum AdapterSpec {
    HttpServer(HttpServerConfig),
    HttpClient(HttpClientConfig),
    WsServer(WsServerConfig),
    WsClient(WsClientConfig),
}

impl AdapterSpec {
    fn key(&self) -> String {
        match self {
            Self::HttpServer(c) => format!("httpServers:{}", c.name),
            Self::HttpClient(c) => format!("httpClients:{}", c.name),
            Self::WsServer(c) => format!("wsServers:{}", c.name),
            Self::WsClient(c) => format!("wsClients:{}", c.name),
        }
    }

    fn is_enabled(&self) -> bool {
        match self {
            Self::HttpServer(c) => c.enabled,
            Self::HttpClient(c) => c.enabled,
            Self::WsServer(c) => c.enabled,
            Self::WsClient(c) => c.enabled,
        }
    }

    fn disabled_status(&self) -> AdapterStatus {
        match self {
            Self::HttpServer(hs) => AdapterStatus {
                name: hs.name.clone(),
                kind: "httpServers".to_string(),
                status: "disabled".to_string(),
                detail: format!("{}:{}{}", hs.host, hs.port, hs.path),
                last_error: None,
                last_error_at: None,
            },
            Self::HttpClient(hc) => AdapterStatus {
                name: hc.name.clone(),
                kind: "httpClients".to_string(),
                status: "disabled".to_string(),
                detail: hc.url.clone(),
                last_error: None,
                last_error_at: None,
            },
            Self::WsServer(ws) => AdapterStatus {
                name: ws.name.clone(),
                kind: "wsServers".to_string(),
                status: "disabled".to_string(),
                detail: format!("{}:{}{}", ws.host, ws.port, ws.path),
                last_error: None,
                last_error_at: None,
            },
            Self::WsClient(wc) => AdapterStatus {
                name: wc.name.clone(),
                kind: "wsClients".to_string(),
                status: "disabled".to_string(),
                detail: wc.url.clone(),
                last_error: None,
                last_error_at: None,
            },
        }
    }
}

struct RunningAdapter {
    spec: AdapterSpec,
    shutdown: broadcast::Sender<()>,
    tasks: JoinSet<()>,
}

struct RunningPool {
    entries: HashMap<String, RunningAdapter>,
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
                entries: HashMap::new(),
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
        let drained: Vec<RunningAdapter> = guard.entries.drain().map(|(_, v)| v).collect();
        for adapter in &drained {
            let _ = adapter.shutdown.send(());
        }
        for mut adapter in drained {
            while adapter.tasks.join_next().await.is_some() {}
        }
        self.statuses.clear();
    }

    /// Incrementally reconciles running adapters against `cfg`.
    ///
    /// Unchanged enabled adapters stay alive without disconnecting existing clients or releasing
    /// listening sockets. Only removed, disabled, or modified adapters are stopped first (so freed
    /// ports can be immediately rebound), followed by starting newly added, modified, or
    /// previously failed adapters.
    pub async fn reload(&self, engine: &Arc<Engine>, cfg: &OneBotConfig) -> ReloadReport {
        let mut report = ReloadReport::default();
        let mut guard = self.running.lock().await;

        let mut desired_list: Vec<(String, AdapterSpec)> = Vec::new();
        let mut desired_map: HashMap<String, AdapterSpec> = HashMap::new();

        let specs = cfg
            .networks
            .http_servers
            .iter()
            .cloned()
            .map(AdapterSpec::HttpServer)
            .chain(
                cfg.networks
                    .http_clients
                    .iter()
                    .cloned()
                    .map(AdapterSpec::HttpClient),
            )
            .chain(
                cfg.networks
                    .ws_servers
                    .iter()
                    .cloned()
                    .map(AdapterSpec::WsServer),
            )
            .chain(
                cfg.networks
                    .ws_clients
                    .iter()
                    .cloned()
                    .map(AdapterSpec::WsClient),
            );

        for spec in specs {
            let key = spec.key();
            if desired_map.contains_key(&key) {
                desired_list.retain(|(k, _)| k != &key);
            }
            desired_map.insert(key.clone(), spec.clone());
            desired_list.push((key, spec));
        }

        // Phase 1: Stop removed, disabled, or modified running adapters before binding any new ports.
        let keys_to_stop: Vec<String> = guard
            .entries
            .iter()
            .filter_map(|(key, running)| match desired_map.get(key) {
                None => Some(key.clone()),
                Some(next_spec) if !next_spec.is_enabled() => Some(key.clone()),
                Some(next_spec) if *next_spec != running.spec => Some(key.clone()),
                _ => None,
            })
            .collect();

        let mut stopping: Vec<(String, RunningAdapter)> = Vec::with_capacity(keys_to_stop.len());
        for key in keys_to_stop {
            if let Some(adapter) = guard.entries.remove(&key) {
                let _ = adapter.shutdown.send(());
                stopping.push((key, adapter));
            }
        }
        for (key, mut adapter) in stopping {
            while adapter.tasks.join_next().await.is_some() {}
            self.statuses.remove(&key);
            let will_restart = desired_map.get(&key).is_some_and(AdapterSpec::is_enabled);
            if !will_restart {
                report.stopped.push(key);
            }
        }

        // Remove stale statuses for deleted adapters that were not running (e.g. disabled or down).
        let desired_keys: HashSet<&String> = desired_map.keys().collect();
        let stale_status_keys: Vec<String> = self
            .statuses
            .iter()
            .filter(|e| !desired_keys.contains(e.key()))
            .map(|e| e.key().clone())
            .collect();
        for key in stale_status_keys {
            self.statuses.remove(&key);
        }

        // Phase 2: Update disabled statuses and spawn added / changed / previously failed adapters.
        for (key, spec) in desired_list {
            if !spec.is_enabled() {
                self.statuses.insert(key, spec.disabled_status());
                continue;
            }
            if guard.entries.contains_key(&key) {
                // Identical spec already running — keep alive without interruption.
                continue;
            }

            let mut tasks = JoinSet::new();
            let (shut_tx, shut_rx) = broadcast::channel(2);

            let spawn_res: Result<(), String> = match &spec {
                AdapterSpec::HttpServer(hs) => {
                    match http_server::spawn_http_server(
                        Arc::clone(engine),
                        hs.clone(),
                        Arc::clone(&self.statuses),
                        shut_tx.clone(),
                        &mut tasks,
                    )
                    .await
                    {
                        Ok(()) => Ok(()),
                        Err(e) => {
                            self.statuses.insert(
                                key.clone(),
                                AdapterStatus {
                                    name: hs.name.clone(),
                                    kind: "httpServers".to_string(),
                                    status: "down".to_string(),
                                    detail: format!("{}:{}", hs.host, hs.port),
                                    last_error: Some(e.clone()),
                                    last_error_at: Some(now_unix_ms()),
                                },
                            );
                            Err(format!("HTTP server `{}`: {e}", hs.name))
                        }
                    }
                }
                AdapterSpec::HttpClient(hc) => {
                    http_post::spawn_http_post(
                        Arc::clone(engine),
                        hc.clone(),
                        Arc::clone(&self.statuses),
                        Arc::clone(&self.on_change),
                        shut_rx,
                        &mut tasks,
                    );
                    Ok(())
                }
                AdapterSpec::WsServer(ws) => {
                    match ws_server::spawn_ws_server(
                        Arc::clone(engine),
                        ws.clone(),
                        Arc::clone(&self.statuses),
                        shut_tx.clone(),
                        &mut tasks,
                    )
                    .await
                    {
                        Ok(()) => Ok(()),
                        Err(e) => {
                            self.statuses.insert(
                                key.clone(),
                                AdapterStatus {
                                    name: ws.name.clone(),
                                    kind: "wsServers".to_string(),
                                    status: "down".to_string(),
                                    detail: format!("{}:{}", ws.host, ws.port),
                                    last_error: Some(e.clone()),
                                    last_error_at: Some(now_unix_ms()),
                                },
                            );
                            Err(format!("WS server `{}`: {e}", ws.name))
                        }
                    }
                }
                AdapterSpec::WsClient(wc) => {
                    ws_client::spawn_ws_client(
                        Arc::clone(engine),
                        wc.clone(),
                        Arc::clone(&self.statuses),
                        Arc::clone(&self.on_change),
                        shut_rx,
                        &mut tasks,
                    );
                    Ok(())
                }
            };

            report.reloaded.push(key.clone());
            match spawn_res {
                Ok(()) => {
                    guard.entries.insert(
                        key,
                        RunningAdapter {
                            spec,
                            shutdown: shut_tx,
                            tasks,
                        },
                    );
                }
                Err(err_msg) => {
                    report.errors.push(err_msg);
                }
            }
        }

        report
    }
}
