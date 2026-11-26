use std::sync::{Arc, RwLock};

use serde_json::Value;
use xbot_domain::{
    DomainError, DomainResult, ProtocolDescriptor, ProtocolFactory, ProtocolSession,
};

/// Central registry for pluggable Southbound IM protocol factories (`ProtocolFactory`).
#[derive(Default)]
pub struct ProtocolRegistry {
    factories: RwLock<Vec<Arc<dyn ProtocolFactory>>>,
}

impl ProtocolRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            factories: RwLock::new(Vec::new()),
        })
    }

    pub fn register<F>(&self, factory: F)
    where
        F: ProtocolFactory + 'static,
    {
        let desc = factory.descriptor();
        let mut guard = self.factories.write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|existing| existing.descriptor().id != desc.id);
        guard.push(Arc::new(factory));
    }

    pub fn descriptors(&self) -> Vec<ProtocolDescriptor> {
        self.factories
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|f| f.descriptor())
            .collect()
    }

    pub fn get_descriptor(&self, protocol_id: &str) -> Option<ProtocolDescriptor> {
        self.factories
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|f| f.descriptor().id == protocol_id)
            .map(|f| f.descriptor())
    }

    pub fn create_session(
        &self,
        protocol_id: &str,
        bot_id: i64,
        nickname: String,
        settings: Value,
    ) -> DomainResult<Arc<dyn ProtocolSession>> {
        let factory = self
            .factories
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|f| f.descriptor().id == protocol_id)
            .cloned()
            .ok_or_else(|| {
                DomainError::NotFound(format!("未注册的南向协议适配器: `{protocol_id}`"))
            })?;
        factory.create_session(bot_id, nickname, settings)
    }
}
