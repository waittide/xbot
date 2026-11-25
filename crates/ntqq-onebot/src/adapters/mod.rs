pub mod http_post;
pub mod http_server;
pub mod ws_client;
pub mod ws_server;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::broadcast;

use crate::config::OneBotConfig;
use crate::instance::OneBotInstance;
use crate::types::AdapterRuntimeStatus;

pub fn check_access_token(expected: &str, provided: Option<&str>) -> bool {
    if expected.is_empty() {
        return true;
    }
    let Some(raw) = provided else {
        return false;
    };
    let token = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))
        .or_else(|| raw.strip_prefix("Token "))
        .unwrap_or(raw)
        .trim();
    let token_digest = Sha256::digest(token.as_bytes());
    let expected_digest = Sha256::digest(expected.as_bytes());
    token_digest
        .as_slice()
        .ct_eq(expected_digest.as_slice())
        .into()
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

struct RunningAdapter {
    shutdown_tx: broadcast::Sender<()>,
}

pub struct AdapterManager {
    statuses: Arc<DashMap<String, AdapterRuntimeStatus>>,
    running: tokio::sync::Mutex<Vec<RunningAdapter>>,
}

impl Default for AdapterManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AdapterManager {
    pub fn new() -> Self {
        Self {
            statuses: Arc::new(DashMap::new()),
            running: tokio::sync::Mutex::new(Vec::new()),
        }
    }

    pub fn statuses_snapshot(&self) -> Vec<AdapterRuntimeStatus> {
        let mut out: Vec<AdapterRuntimeStatus> =
            self.statuses.iter().map(|e| e.value().clone()).collect();
        out.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
        out
    }

    pub async fn stop_all(&self) {
        let mut guard = self.running.lock().await;
        for r in guard.drain(..) {
            let _ = r.shutdown_tx.send(());
        }
        self.statuses.clear();
    }

    pub async fn reload(&self, instance: &Arc<OneBotInstance>, cfg: &OneBotConfig) -> Vec<String> {
        self.stop_all().await;
        let mut errors = Vec::new();
        let mut guard = self.running.lock().await;

        for hs in &cfg.networks.http_servers {
            let key = format!("httpServers:{}", hs.name);
            if !hs.enabled {
                self.statuses.insert(
                    key,
                    AdapterRuntimeStatus {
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
                Arc::clone(instance),
                hs.clone(),
                Arc::clone(&self.statuses),
                shut_tx.subscribe(),
            )
            .await
            {
                Ok(()) => guard.push(RunningAdapter {
                    shutdown_tx: shut_tx,
                }),
                Err(e) => {
                    errors.push(format!("HTTP server `{}`: {e}", hs.name));
                    self.statuses.insert(
                        key,
                        AdapterRuntimeStatus {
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
                    AdapterRuntimeStatus {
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
            let (shut_tx, _) = broadcast::channel(2);
            http_post::spawn_http_post_worker(
                Arc::clone(instance),
                hc.clone(),
                Arc::clone(&self.statuses),
                shut_tx.subscribe(),
            );
            guard.push(RunningAdapter {
                shutdown_tx: shut_tx,
            });
        }

        for ws in &cfg.networks.ws_servers {
            let key = format!("wsServers:{}", ws.name);
            if !ws.enabled {
                self.statuses.insert(
                    key,
                    AdapterRuntimeStatus {
                        name: ws.name.clone(),
                        kind: "wsServers".to_string(),
                        status: "disabled".to_string(),
                        detail: format!("ws://{}:{}{}", ws.host, ws.port, ws.path),
                        last_error: None,
                        last_error_at: None,
                    },
                );
                continue;
            }
            let (shut_tx, _) = broadcast::channel(2);
            match ws_server::spawn_ws_server(
                Arc::clone(instance),
                ws.clone(),
                Arc::clone(&self.statuses),
                shut_tx.subscribe(),
            )
            .await
            {
                Ok(()) => guard.push(RunningAdapter {
                    shutdown_tx: shut_tx,
                }),
                Err(e) => {
                    errors.push(format!("WS server `{}`: {e}", ws.name));
                    self.statuses.insert(
                        key,
                        AdapterRuntimeStatus {
                            name: ws.name.clone(),
                            kind: "wsServers".to_string(),
                            status: "down".to_string(),
                            detail: format!("ws://{}:{}", ws.host, ws.port),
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
                    AdapterRuntimeStatus {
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
            let (shut_tx, _) = broadcast::channel(2);
            ws_client::spawn_ws_client_worker(
                Arc::clone(instance),
                wc.clone(),
                Arc::clone(&self.statuses),
                shut_tx.subscribe(),
            );
            guard.push(RunningAdapter {
                shutdown_tx: shut_tx,
            });
        }

        errors
    }
}

#[cfg(test)]
mod tests {
    use super::check_access_token;

    #[test]
    fn test_check_access_token_constant_time() {
        assert!(check_access_token("", None));
        assert!(check_access_token("secret123", Some("Bearer secret123")));
        assert!(check_access_token("secret123", Some("Token secret123")));
        assert!(!check_access_token("secret123", None));
        assert!(!check_access_token("secret123", Some("short")));
        assert!(!check_access_token(
            "secret123",
            Some("much_longer_wrong_token_value")
        ));
    }
}
