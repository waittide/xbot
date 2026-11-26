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
        Arc::new(Self {
            next_id: AtomicU64::new(1),
            ring: Mutex::new(VecDeque::with_capacity(MAX_RING_LOGS)),
            tx,
            current_level: Mutex::new("info".to_string()),
            filter_reload: Mutex::new(None),
        })
    }

    pub fn init_global() -> Arc<Self> {
        let hub = Self::new_standalone();
        let default_filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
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
            let new_filter = tracing_subscriber::EnvFilter::new(&normalized);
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

struct HubTracingLayer {
    hub: Arc<LogHub>,
}

#[derive(Default)]
struct MessageVisitor {
    message: String,
    bot_id: Option<String>,
}

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else if field.name() == "bot_id" || field.name() == "uin" {
            self.bot_id = Some(format!("{value:?}").trim_matches('"').to_string());
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else if field.name() == "bot_id" || field.name() == "uin" {
            self.bot_id = Some(value.to_string());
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
        if !visitor.message.is_empty() {
            self.hub
                .push_entry(level_str, meta.target(), visitor.bot_id, visitor.message);
        }
    }
}
