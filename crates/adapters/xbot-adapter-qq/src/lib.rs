//! Southbound Anti-Corruption Layer (ACL) for NTQQ Linux/PC protocol integration.

pub mod app_info;
pub mod binary;
pub mod client;
pub mod crypto;
pub mod error;
pub mod frame;
pub mod keystore;
pub mod message;
pub mod proto;
pub mod services;
pub mod sign;
pub mod wtlogin;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{RwLock, broadcast};
use xbot_domain::{
    DomainError, DomainEvent, DomainResult, MessageElement, MessageReceipt, ProtocolDescriptor,
    ProtocolFactory, ProtocolFieldSpec, ProtocolSession,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqAdapterSettings {
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub client_secret: String,
    #[serde(default)]
    pub endpoint: String,
}

pub struct QqProtocolFactory;

impl ProtocolFactory for QqProtocolFactory {
    fn descriptor(&self) -> ProtocolDescriptor {
        ProtocolDescriptor {
            id: "qq",
            display_name: "QQ 协议适配器 (ACL 骨架)",
            summary: "DDD 南向防腐层扩展点：北向完整挂载 OneBot v11 网关，内部具体 QQ 协议实现留白供按需对接",
            implemented: false,
            badge: "防腐层骨架",
            fields: vec![
                ProtocolFieldSpec {
                    key: "appId",
                    label: "QQ AppID / 凭据标识",
                    field_type: "text",
                    required: false,
                    placeholder: "例如开放平台 AppID 或外部桥接标识",
                    default_value: "",
                    help: "传递给 xbot-adapter-qq 防腐层的认证标识参数",
                },
                ProtocolFieldSpec {
                    key: "clientSecret",
                    label: "Secret / Token",
                    field_type: "password",
                    required: false,
                    placeholder: "可选认证密钥",
                    default_value: "",
                    help: "由具体南向 QQ 实现自行解析使用的密钥字段",
                },
                ProtocolFieldSpec {
                    key: "endpoint",
                    label: "上游协议端点 (可选)",
                    field_type: "text",
                    required: false,
                    placeholder: "https://api.sgroup.qq.com 或自定义内部 RPC",
                    default_value: "",
                    help: "南向适配器对接的上游网关或外部服务地址",
                },
            ],
        }
    }

    fn create_session(
        &self,
        bot_id: i64,
        nickname: String,
        settings: Value,
    ) -> DomainResult<Arc<dyn ProtocolSession>> {
        let parsed: QqAdapterSettings = serde_json::from_value(settings).unwrap_or_default();
        Ok(QqProtocolSession::new(bot_id, nickname, parsed))
    }
}

pub struct QqProtocolSession {
    bot_id: i64,
    nickname: RwLock<String>,
    settings: QqAdapterSettings,
    online: AtomicBool,
    connected_at: AtomicI64,
    event_tx: broadcast::Sender<DomainEvent>,
}

impl QqProtocolSession {
    pub fn new(bot_id: i64, nickname: String, settings: QqAdapterSettings) -> Arc<Self> {
        let (event_tx, _) = broadcast::channel(256);
        Arc::new(Self {
            bot_id,
            nickname: RwLock::new(nickname),
            settings,
            online: AtomicBool::new(false),
            connected_at: AtomicI64::new(0),
            event_tx,
        })
    }

    pub fn settings(&self) -> &QqAdapterSettings {
        &self.settings
    }
}

#[async_trait]
impl ProtocolSession for QqProtocolSession {
    fn protocol_id(&self) -> &str {
        "qq"
    }

    fn bot_id(&self) -> i64 {
        self.bot_id
    }

    async fn nickname(&self) -> String {
        self.nickname.read().await.clone()
    }

    fn is_online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }

    fn uptime_secs(&self) -> i64 {
        if !self.is_online() {
            return 0;
        }
        let connected_at = self.connected_at.load(Ordering::SeqCst);
        if connected_at == 0 {
            return 0;
        }
        (now_secs() - connected_at).max(0)
    }

    async fn connect(&self) -> DomainResult<()> {
        Err(DomainError::NotImplemented(format!(
            "QQ 适配器 (bot_id={}, app_id='{}') 内部通信未实现：请在 crates/adapters/xbot-adapter-qq 中接入官方开放平台或自定义上游驱动",
            self.bot_id, self.settings.app_id
        )))
    }

    async fn disconnect(&self) -> DomainResult<()> {
        self.online.store(false, Ordering::SeqCst);
        self.connected_at.store(0, Ordering::SeqCst);
        Ok(())
    }

    fn subscribe_events(&self) -> broadcast::Receiver<DomainEvent> {
        self.event_tx.subscribe()
    }

    fn inject_event(&self, event: DomainEvent) {
        let _ = self.event_tx.send(event);
    }

    async fn send_message(
        &self,
        _group_id: Option<i64>,
        _user_id: Option<i64>,
        _elements: &[MessageElement],
    ) -> DomainResult<MessageReceipt> {
        Err(DomainError::NotImplemented(
            "QQ 适配器 send_message 内部实现留白".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use xbot_domain::{DomainError, ProtocolSession};

    use super::{QqAdapterSettings, QqProtocolSession, now_secs};

    #[tokio::test]
    async fn test_qq_session_uptime_zero_when_offline_and_resets_on_disconnect() {
        let sess = QqProtocolSession::new(
            10002,
            "QQBot".to_string(),
            QqAdapterSettings {
                app_id: "app_123".to_string(),
                ..Default::default()
            },
        );
        assert!(!sess.is_online());
        assert_eq!(sess.uptime_secs(), 0);

        assert!(matches!(
            sess.connect().await,
            Err(DomainError::NotImplemented(_))
        ));
        assert!(!sess.is_online());
        assert_eq!(sess.uptime_secs(), 0);

        sess.connected_at.store(now_secs() - 5, Ordering::SeqCst);
        sess.online.store(true, Ordering::SeqCst);
        assert!(sess.uptime_secs() >= 5);

        sess.disconnect().await.unwrap();
        assert!(!sess.is_online());
        assert_eq!(sess.uptime_secs(), 0);
    }
}
