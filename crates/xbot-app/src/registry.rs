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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::{Value, json};
    use xbot_domain::{
        DomainError, DomainResult, ProtocolDescriptor, ProtocolFactory, ProtocolSession,
    };

    use super::ProtocolRegistry;

    struct DummyFactory;

    impl ProtocolFactory for DummyFactory {
        fn descriptor(&self) -> ProtocolDescriptor {
            ProtocolDescriptor {
                id: "dummy",
                display_name: "Dummy",
                summary: "Test protocol",
                implemented: false,
                badge: "test",
                fields: vec![],
            }
        }

        fn create_session(
            &self,
            _bot_id: i64,
            _nickname: String,
            _settings: Value,
        ) -> DomainResult<Arc<dyn ProtocolSession>> {
            Err(DomainError::NotImplemented("dummy".to_string()))
        }
    }

    #[test]
    fn test_registry_recovers_from_poisoned_rwlock() {
        let registry = ProtocolRegistry::new();
        registry.register(DummyFactory);

        let reg_clone = Arc::clone(&registry);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = reg_clone.factories.write().unwrap();
            panic!("intentional poison");
        }));

        assert!(registry.factories.read().is_err());
        assert_eq!(registry.descriptors().len(), 1);
        assert!(registry.get_descriptor("dummy").is_some());
        registry.register(DummyFactory);
        assert!(matches!(
            registry.create_session("dummy", 1, "Bot".to_string(), json!({})),
            Err(DomainError::NotImplemented(_))
        ));
    }
}
