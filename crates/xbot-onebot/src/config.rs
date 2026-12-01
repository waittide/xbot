use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MessageFormat {
    #[default]
    Array,
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum WsRole {
    #[default]
    Universal,
    #[serde(alias = "API", alias = "api")]
    Api,
    #[serde(alias = "event")]
    Event,
}

impl WsRole {
    pub fn accepts_api(self) -> bool {
        matches!(self, Self::Universal | Self::Api)
    }

    pub fn pushes_events(self) -> bool {
        matches!(self, Self::Universal | Self::Event)
    }

    pub fn header_value(self) -> &'static str {
        match self {
            Self::Universal => "Universal",
            Self::Api => "API",
            Self::Event => "Event",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_host() -> String {
    "127.0.0.1".to_string()
}

fn default_path() -> String {
    "/".to_string()
}

fn default_max_payload() -> usize {
    104_857_600
}

fn default_timeout_ms() -> u64 {
    5_000
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpServerConfig {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_host")]
    pub host: String,
    pub port: u16,
    #[serde(default = "default_path")]
    pub path: String,
    #[serde(default)]
    pub enable_web_socket: bool,
    #[serde(default = "default_true")]
    pub enable_sse: bool,
    #[serde(default = "default_max_payload")]
    pub max_payload_bytes: usize,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub message_format: MessageFormat,
    #[serde(default)]
    pub report_self_message: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpClientConfig {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub url: String,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub message_format: MessageFormat,
    #[serde(default)]
    pub report_self_message: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WsServerConfig {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_host")]
    pub host: String,
    pub port: u16,
    #[serde(default = "default_path")]
    pub path: String,
    #[serde(default)]
    pub role: WsRole,
    #[serde(default = "default_max_payload")]
    pub max_payload_bytes: usize,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub message_format: MessageFormat,
    #[serde(default)]
    pub report_self_message: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WsClientConfig {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub url: String,
    #[serde(default)]
    pub role: WsRole,
    #[serde(default = "default_timeout_ms")]
    pub reconnect_interval_ms: u64,
    #[serde(default = "default_max_payload")]
    pub max_payload_bytes: usize,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub message_format: MessageFormat,
    #[serde(default)]
    pub report_self_message: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkConfigs {
    #[serde(default)]
    pub http_servers: Vec<HttpServerConfig>,
    #[serde(default)]
    pub http_clients: Vec<HttpClientConfig>,
    #[serde(default)]
    pub ws_servers: Vec<WsServerConfig>,
    #[serde(default)]
    pub ws_clients: Vec<WsClientConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusCommandConfig {
    pub enabled: bool,
    pub swallow: bool,
    pub cooldown_seconds: u64,
    pub trigger: String,
}

impl Default for StatusCommandConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            swallow: false,
            cooldown_seconds: 5,
            trigger: "#xbot".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySyncConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for HistorySyncConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OneBotConfig {
    #[serde(default)]
    pub networks: NetworkConfigs,
    #[serde(default)]
    pub status_command: StatusCommandConfig,
    #[serde(default)]
    pub history_sync: HistorySyncConfig,
}

impl OneBotConfig {
    /// Validates that every gateway node has a non-empty name unique within its network kind.
    pub fn validate(&self) -> Result<(), String> {
        check_unique_names(
            "HTTP 服务端",
            self.networks.http_servers.iter().map(|n| n.name.as_str()),
        )?;
        check_unique_names(
            "Webhook",
            self.networks.http_clients.iter().map(|n| n.name.as_str()),
        )?;
        check_unique_names(
            "正向 WS",
            self.networks.ws_servers.iter().map(|n| n.name.as_str()),
        )?;
        check_unique_names(
            "反向 WS",
            self.networks.ws_clients.iter().map(|n| n.name.as_str()),
        )?;
        Ok(())
    }
}

fn check_unique_names<'a>(label: &str, names: impl Iterator<Item = &'a str>) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for raw in names {
        let name = raw.trim();
        if name.is_empty() {
            return Err(format!("{label} 存在未命名的节点，请填写节点名称"));
        }
        if !seen.insert(name) {
            return Err(format!("{label} 中存在重名节点 `{name}`，请保持名称唯一"));
        }
    }
    Ok(())
}
