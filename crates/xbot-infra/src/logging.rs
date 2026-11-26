use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use chrono::Local;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Layer, reload};

const MAX_RING_LOGS: usize = 2_000;

pub(crate) fn parse_initial_level_from_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if matches!(
        trimmed.as_str(),
        "trace" | "debug" | "info" | "warn" | "error"
    ) {
        return Some(trimmed);
    }
    if let Some(first) = trimmed.split(',').next().map(str::trim)
        && matches!(first, "trace" | "debug" | "info" | "warn" | "error")
    {
        return Some(first.to_string());
    }
    None
}

fn detect_initial_level() -> String {
    std::env::var("RUST_LOG")
        .ok()
        .and_then(|v| parse_initial_level_from_str(&v))
        .unwrap_or_else(|| "info".to_string())
}

pub(crate) fn build_filter_directive(normalized: &str) -> String {
    format!(
        "{normalized},hyper=warn,h2=warn,rustls=warn,reqwest=warn,tungstenite=warn,tokio_tungstenite=warn"
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: u64,
    pub time: String,
    pub level: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    pub scope: String,
    pub message: String,
    pub line: String,
}

pub struct LogHub {
    next_id: AtomicU64,
    ring: Mutex<VecDeque<LogEntry>>,
    tx: broadcast::Sender<LogEntry>,
    current_level: Mutex<String>,
    filter_reload:
        Mutex<Option<reload::Handle<tracing_subscriber::EnvFilter, tracing_subscriber::Registry>>>,
}

impl LogHub {
    pub fn new_standalone() -> Arc<Self> {
        let (tx, _) = broadcast::channel(512);
        let initial_level = detect_initial_level();
        Arc::new(Self {
            next_id: AtomicU64::new(1),
            ring: Mutex::new(VecDeque::with_capacity(MAX_RING_LOGS)),
            tx,
            current_level: Mutex::new(initial_level),
            filter_reload: Mutex::new(None),
        })
    }

    pub fn init_global() -> Arc<Self> {
        let hub = Self::new_standalone();
        let initial_level = hub.get_level();
        let default_filter =
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new(build_filter_directive(&initial_level))
            });
        let (filter_layer, reload_handle) = reload::Layer::new(default_filter);
        *hub.filter_reload.lock().unwrap() = Some(reload_handle);

        let hub_layer = HubTracingLayer {
            hub: Arc::clone(&hub),
        };
        let fmt_layer = tracing_subscriber::fmt::layer().with_target(true);

        let _ = tracing_subscriber::registry()
            .with(filter_layer)
            .with(fmt_layer)
            .with(hub_layer)
            .try_init();

        hub
    }

    pub fn push_entry(&self, level: &str, scope: &str, bot_id: Option<String>, message: String) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let time = Local::now().format("%Y-%m-%d %H:%M:%S%.3f").to_string();
        let line = format!(
            "[{time}] [{level_up}] [{scope}] {message}",
            level_up = level.to_uppercase()
        );
        let entry = LogEntry {
            id,
            time,
            level: level.to_string(),
            bot_id,
            scope: scope.to_string(),
            message,
            line,
        };
        {
            let mut guard = self.ring.lock().unwrap();
            if guard.len() >= MAX_RING_LOGS {
                guard.pop_front();
            }
            guard.push_back(entry.clone());
        }
        let _ = self.tx.send(entry);
    }

    pub fn recent(&self, limit: usize) -> Vec<LogEntry> {
        let cap = limit.clamp(1, MAX_RING_LOGS);
        let guard = self.ring.lock().unwrap();
        let skip = guard.len().saturating_sub(cap);
        guard.iter().skip(skip).cloned().collect()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LogEntry> {
        self.tx.subscribe()
    }

    pub fn get_level(&self) -> String {
        self.current_level.lock().unwrap().clone()
    }

    pub fn set_level(&self, level: &str) -> Result<(), String> {
        let normalized = level.trim().to_ascii_lowercase();
        if !matches!(
            normalized.as_str(),
            "trace" | "debug" | "info" | "warn" | "error"
        ) {
            return Err(format!("invalid log level: {level}"));
        }
        if let Some(handle) = self.filter_reload.lock().unwrap().as_ref() {
            let directive = build_filter_directive(&normalized);
            let new_filter = tracing_subscriber::EnvFilter::new(directive);
            let _ = handle.reload(new_filter);
        }
        *self.current_level.lock().unwrap() = normalized;
        Ok(())
    }

    pub fn export_text(&self) -> String {
        let guard = self.ring.lock().unwrap();
        let mut out = String::new();
        for e in guard.iter() {
            out.push_str(&e.line);
            out.push('\n');
        }
        out
    }

    pub fn clear(&self) {
        self.ring.lock().unwrap().clear();
    }
}

pub(crate) struct HubTracingLayer {
    pub(crate) hub: Arc<LogHub>,
}

#[derive(Default)]
struct MessageVisitor {
    message: String,
    bot_id: Option<String>,
    extra_fields: Vec<(String, String)>,
}

impl MessageVisitor {
    fn finish(self) -> (Option<String>, String) {
        if self.extra_fields.is_empty() {
            return (self.bot_id, self.message);
        }
        let extras = self
            .extra_fields
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ");
        let combined = if self.message.is_empty() {
            extras
        } else {
            format!("{} {extras}", self.message)
        };
        (self.bot_id, combined)
    }
}

impl Visit for MessageVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "message" => self.message = value.to_string(),
            "bot_id" | "uin" => self.bot_id = Some(value.to_string()),
            name if !name.starts_with("log.") => {
                self.extra_fields
                    .push((name.to_string(), value.to_string()));
            }
            _ => {}
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        match field.name() {
            "bot_id" | "uin" => self.bot_id = Some(value.to_string()),
            name if name != "message" && !name.starts_with("log.") => {
                self.extra_fields
                    .push((name.to_string(), value.to_string()));
            }
            _ => {}
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "bot_id" | "uin" => self.bot_id = Some(value.to_string()),
            name if name != "message" && !name.starts_with("log.") => {
                self.extra_fields
                    .push((name.to_string(), value.to_string()));
            }
            _ => {}
        }
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        let name = field.name();
        if name != "message" && name != "bot_id" && name != "uin" && !name.starts_with("log.") {
            self.extra_fields
                .push((name.to_string(), value.to_string()));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        match field.name() {
            "message" => self.message = format!("{value:?}"),
            "bot_id" | "uin" => {
                self.bot_id = Some(format!("{value:?}").trim_matches('"').to_string());
            }
            name if !name.starts_with("log.") => {
                self.extra_fields.push((
                    name.to_string(),
                    format!("{value:?}").trim_matches('"').to_string(),
                ));
            }
            _ => {}
        }
    }
}

impl<S: Subscriber> Layer<S> for HubTracingLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let level_str = match *meta.level() {
            Level::TRACE => "trace",
            Level::DEBUG => "debug",
            Level::INFO => "info",
            Level::WARN => "warn",
            Level::ERROR => "error",
        };
        let mut visitor = MessageVisitor::default();
        event.record(&mut visitor);
        let (bot_id, message) = visitor.finish();
        if !message.is_empty() {
            self.hub
                .push_entry(level_str, meta.target(), bot_id, message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_initial_level_and_noisy_crate_filter() {
        assert_eq!(parse_initial_level_from_str("DEBUG"), Some("debug".into()));
        assert_eq!(
            parse_initial_level_from_str("warn,hyper=error"),
            Some("warn".into())
        );
        assert_eq!(parse_initial_level_from_str("xbot=trace"), None);

        let directive = build_filter_directive("debug");
        assert_eq!(
            directive,
            "debug,hyper=warn,h2=warn,rustls=warn,reqwest=warn,tungstenite=warn,tokio_tungstenite=warn"
        );
    }

    #[test]
    fn test_structured_tracing_fields_appended_to_message() {
        let hub = LogHub::new_standalone();
        let subscriber = tracing_subscriber::registry().with(HubTracingLayer {
            hub: Arc::clone(&hub),
        });

        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(
                bot_id = 10086_i64,
                protocol = "sandbox",
                port = 5099_u16,
                "gateway started"
            );
        });

        let logs = hub.recent(10);
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].bot_id.as_deref(), Some("10086"));
        assert!(logs[0].message.contains("gateway started"));
        assert!(logs[0].message.contains("protocol=sandbox"));
        assert!(logs[0].message.contains("port=5099"));
    }
}
