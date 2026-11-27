use std::sync::{Arc, RwLock};

use serde_json::Value;
use xbot_domain::{DomainError, DomainResult, ProtoSpec, ProtocolFactory, ProtocolSession};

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
        let spec = factory.spec();
        let mut guard = self.factories.write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|existing| existing.spec().id != spec.id);
        guard.push(Arc::new(factory));
    }

    pub(crate) fn specs(&self) -> Vec<ProtoSpec> {
        self.factories
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|f| f.spec())
            .collect()
    }

    pub(crate) fn get_spec(&self, protocol_id: &str) -> Option<ProtoSpec> {
        self.factories
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|f| f.spec().id == protocol_id)
            .map(|f| f.spec())
    }

    pub(crate) fn create_session(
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
            .find(|f| f.spec().id == protocol_id)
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
    use xbot_domain::{DomainError, DomainResult, ProtoSpec, ProtocolFactory, ProtocolSession};

    use super::ProtocolRegistry;

    struct DummyFactory;

    impl ProtocolFactory for DummyFactory {
        fn spec(&self) -> ProtoSpec {
            ProtoSpec {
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
            Err(DomainError::NotImplemented("dummy".into()))
        }
    }

    #[test]
    fn test_registry_deduplicates_on_re_register() {
        let reg = ProtocolRegistry::new();
        reg.register(DummyFactory);
        reg.register(DummyFactory);
        assert_eq!(reg.specs().len(), 1);
        assert!(
            reg.create_session("missing", 1, "x".into(), json!({}))
                .is_err()
        );
    }
}
