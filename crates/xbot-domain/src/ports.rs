use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::entities::{
    AccountStorageStats, FriendProfile, GroupMemberProfile, GroupProfile, GroupSystemNotification,
    MediaIndexEntry, PersistedAccount, ReactionSummary, StoredMessage, StrangerProfile,
};
use crate::error::{DomainError, DomainResult};
use crate::events::DomainEvent;
use crate::value_objects::{ForwardNode, MessageElement, MessageReceipt};

/// Schema field describing configuration required when instantiating a Southbound protocol adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolFieldSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub field_type: &'static str,
    pub required: bool,
    pub placeholder: &'static str,
    pub default_value: &'static str,
    pub help: &'static str,
}

/// Metadata advertised by a pluggable Southbound protocol adapter (`ProtocolFactory`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolDescriptor {
    pub id: &'static str,
    pub display_name: &'static str,
    pub summary: &'static str,
    /// Indicates whether southbound network internals are implemented or intentionally a DDD stub.
    pub implemented: bool,
    pub badge: &'static str,
    pub fields: Vec<ProtocolFieldSpec>,
}

/// Southbound Anti-Corruption Layer (ACL) Session Port.
///
/// Northbound OneBot v11 handlers depend exclusively on this trait, keeping the core domain
/// decoupled from QQ, Telegram, Discord, Feishu, or any specific IM wire protocol.
#[async_trait]
pub trait ProtocolSession: Send + Sync {
    fn protocol_id(&self) -> &str;
    fn bot_id(&self) -> i64;
    async fn nickname(&self) -> String;
    fn is_online(&self) -> bool;
    fn uptime_secs(&self) -> i64;

    async fn connect(&self) -> DomainResult<()>;
    async fn disconnect(&self) -> DomainResult<()>;

    fn subscribe_events(&self) -> broadcast::Receiver<DomainEvent>;
    fn inject_event(&self, event: DomainEvent);

    async fn send_message(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        elements: &[MessageElement],
    ) -> DomainResult<MessageReceipt>;

    async fn recall_group_message(
        &self,
        _group_id: i64,
        _sequence: u64,
        _random: u32,
    ) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "recall_group_message".to_string(),
        ))
    }

    async fn recall_private_message(
        &self,
        _user_id: i64,
        _sequence: u64,
        _client_sequence: u64,
        _random: u32,
        _timestamp: i64,
    ) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "recall_private_message".to_string(),
        ))
    }

    async fn upload_forward_messages(
        &self,
        _group_id: Option<i64>,
        _user_id: Option<i64>,
        _nodes: &[ForwardNode],
    ) -> DomainResult<String> {
        Err(DomainError::UnsupportedOperation(
            "upload_forward_messages".to_string(),
        ))
    }

    async fn download_forward_messages(&self, _res_id: &str) -> DomainResult<Vec<ForwardNode>> {
        Err(DomainError::UnsupportedOperation(
            "download_forward_messages".to_string(),
        ))
    }

    async fn fetch_friends(&self, _no_cache: bool) -> DomainResult<Vec<FriendProfile>> {
        Ok(Vec::new())
    }

    async fn fetch_stranger_info(&self, _user_id: i64) -> DomainResult<StrangerProfile> {
        Err(DomainError::UnsupportedOperation(
            "fetch_stranger_info".to_string(),
        ))
    }

    async fn fetch_groups(&self, _no_cache: bool) -> DomainResult<Vec<GroupProfile>> {
        Ok(Vec::new())
    }

    async fn fetch_group_members(
        &self,
        _group_id: i64,
        _no_cache: bool,
    ) -> DomainResult<Vec<GroupMemberProfile>> {
        Ok(Vec::new())
    }

    async fn get_group_notifications(
        &self,
        _count: u64,
    ) -> DomainResult<Vec<GroupSystemNotification>> {
        Ok(Vec::new())
    }

    async fn send_like(&self, _user_id: i64, _times: u32) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation("send_like".to_string()))
    }

    async fn send_poke(&self, _user_id: i64, _group_id: Option<i64>) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation("send_poke".to_string()))
    }

    async fn set_group_reaction(
        &self,
        _group_id: i64,
        _sequence: u64,
        _emoji_id: &str,
        _is_add: bool,
    ) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "set_group_reaction".to_string(),
        ))
    }

    async fn set_group_kick(
        &self,
        _group_id: i64,
        _user_id: i64,
        _reject_add_request: bool,
    ) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "set_group_kick".to_string(),
        ))
    }

    async fn set_group_ban(
        &self,
        _group_id: i64,
        _user_id: i64,
        _duration_secs: u32,
    ) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "set_group_ban".to_string(),
        ))
    }

    async fn set_group_whole_ban(&self, _group_id: i64, _enable: bool) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "set_group_whole_ban".to_string(),
        ))
    }

    async fn set_group_admin(
        &self,
        _group_id: i64,
        _user_id: i64,
        _enable: bool,
    ) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "set_group_admin".to_string(),
        ))
    }

    async fn set_group_card(&self, _group_id: i64, _user_id: i64, _card: &str) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "set_group_card".to_string(),
        ))
    }

    async fn set_group_name(&self, _group_id: i64, _group_name: &str) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "set_group_name".to_string(),
        ))
    }

    async fn set_group_special_title(
        &self,
        _group_id: i64,
        _user_id: i64,
        _title: &str,
    ) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "set_group_special_title".to_string(),
        ))
    }

    async fn set_group_leave(&self, _group_id: i64) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "set_group_leave".to_string(),
        ))
    }

    async fn handle_friend_request(&self, _flag: &str, _approve: bool) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "handle_friend_request".to_string(),
        ))
    }

    async fn handle_group_request(
        &self,
        _flag: &str,
        _sub_type: Option<&str>,
        _approve: bool,
        _reason: &str,
    ) -> DomainResult<()> {
        Err(DomainError::UnsupportedOperation(
            "handle_group_request".to_string(),
        ))
    }

    async fn resolve_media_url(&self, _file_uuid: &str) -> DomainResult<String> {
        Err(DomainError::UnsupportedOperation(
            "resolve_media_url".to_string(),
        ))
    }

    async fn get_platform_credentials(&self) -> DomainResult<HashMap<String, String>> {
        Ok(HashMap::new())
    }
}

/// Factory Port registered into `ProtocolRegistry` for each supported Southbound IM protocol.
pub trait ProtocolFactory: Send + Sync {
    fn descriptor(&self) -> ProtocolDescriptor;

    fn create_session(
        &self,
        bot_id: i64,
        nickname: String,
        settings: Value,
    ) -> DomainResult<Arc<dyn ProtocolSession>>;
}

/// Repository Port for persisting message history, media index, and reactions per bot account.
pub trait MessageStorePort: Send + Sync {
    fn save_message(&self, msg: &StoredMessage) -> DomainResult<()>;
    fn get_message(&self, message_id: i32) -> DomainResult<Option<StoredMessage>>;
    fn find_by_sequence(
        &self,
        is_group: bool,
        session_id: i64,
        sequence: u64,
    ) -> DomainResult<Option<StoredMessage>>;
    fn query_history(
        &self,
        is_group: bool,
        session_id: i64,
        count: usize,
        reverse_order: bool,
    ) -> DomainResult<Vec<Value>>;
    fn save_media(&self, entry: &MediaIndexEntry) -> DomainResult<()>;
    fn get_media(&self, media_type: &str, file_key: &str) -> DomainResult<Option<MediaIndexEntry>>;
    fn update_reaction(
        &self,
        group_id: i64,
        sequence: u64,
        emoji_id: &str,
        user_id: i64,
        is_add: bool,
        timestamp: i64,
    ) -> DomainResult<()>;
    fn get_reactions(&self, group_id: i64, sequence: u64) -> DomainResult<Vec<ReactionSummary>>;
    fn storage_stats(&self) -> AccountStorageStats;
    fn cleanup_category(&self, category: &str) -> DomainResult<()>;
}

/// Repository Port for persisting managed bot accounts and per-account OneBot gateway config.
pub trait AccountRepository: Send + Sync {
    fn load_accounts(&self) -> DomainResult<Vec<PersistedAccount>>;
    fn save_account(&self, account: &PersistedAccount) -> DomainResult<()>;
    fn delete_account(&self, bot_id: i64) -> DomainResult<()>;

    fn load_gateway_config(&self, bot_id: i64) -> DomainResult<Option<Value>>;
    fn save_gateway_config(&self, bot_id: i64, config: &Value) -> DomainResult<()>;

    fn open_message_store(&self, bot_id: i64) -> DomainResult<Arc<dyn MessageStorePort>>;
}
