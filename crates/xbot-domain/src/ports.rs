use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::entities::{
    AccountStorageStats, FriendProfile, GroupMemberProfile, GroupNotice, GroupProfile,
    MediaIndexEntry, PersistedAccount, ReactionSummary, StoredMessage, StrangerProfile,
};
use crate::error::{DomainError, DomainResult};
use crate::events::DomainEvent;
use crate::value_objects::{ForwardNode, MessageElement, MessageReceipt};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub field_type: &'static str,
    pub required: bool,
    pub placeholder: &'static str,
    pub default_value: &'static str,
    pub help: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtoSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub summary: &'static str,
    pub implemented: bool,
    pub badge: &'static str,
    pub fields: Vec<FieldSpec>,
}

#[derive(Debug, Clone)]
pub struct SessionState {
    pub protocol: &'static str,
    pub bot_id: i64,
    pub nickname: String,
    pub online: bool,
    pub uptime_secs: i64,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone)]
pub enum RecallTarget {
    Group {
        group_id: i64,
        sequence: u64,
        random: u32,
    },
    Private {
        user_id: i64,
        sequence: u64,
        client_sequence: u64,
        random: u32,
        timestamp: i64,
    },
}

#[derive(Debug, Clone)]
pub enum GroupOp {
    Kick {
        user_id: i64,
        reject_add: bool,
    },
    Ban {
        user_id: i64,
        duration_secs: u32,
    },
    WholeBan {
        enable: bool,
    },
    SetAdmin {
        user_id: i64,
        enable: bool,
    },
    SetCard {
        user_id: i64,
        card: String,
    },
    SetName {
        name: String,
    },
    SetTitle {
        user_id: i64,
        title: String,
    },
    Leave,
    React {
        sequence: u64,
        emoji_id: String,
        is_add: bool,
    },
}

#[derive(Debug, Clone)]
pub enum SocialOp {
    Like { user_id: i64, times: u32 },
    Poke { user_id: i64, group_id: Option<i64> },
}

#[derive(Debug, Clone)]
pub enum ReqDecision {
    Friend {
        flag: String,
        approve: bool,
    },
    Group {
        flag: String,
        sub_type: Option<String>,
        approve: bool,
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub enum SessionCmd {
    SendMsg {
        group_id: Option<i64>,
        user_id: Option<i64>,
        elements: Vec<MessageElement>,
    },
    UploadForward {
        group_id: Option<i64>,
        user_id: Option<i64>,
        nodes: Vec<ForwardNode>,
    },
    Recall(RecallTarget),
    Group {
        group_id: i64,
        op: GroupOp,
    },
    Social(SocialOp),
    ReviewReq(ReqDecision),
}

#[derive(Debug, Clone)]
pub enum CmdResult {
    Unit,
    Receipt(MessageReceipt),
    ForwardId(String),
}

#[derive(Debug, Clone)]
pub enum SessionQuery {
    Friends { no_cache: bool },
    Stranger { user_id: i64 },
    Groups { no_cache: bool },
    GroupMembers { group_id: i64, no_cache: bool },
    GroupNotices { count: u64 },
    ForwardNodes { res_id: String },
    MediaUrl { file_key: String },
    Credentials,
}

#[derive(Debug, Clone)]
pub enum QueryResult {
    Friends(Vec<FriendProfile>),
    Stranger(StrangerProfile),
    Groups(Vec<GroupProfile>),
    GroupMembers(Vec<GroupMemberProfile>),
    GroupNotices(Vec<GroupNotice>),
    ForwardNodes(Vec<ForwardNode>),
    MediaUrl(String),
    Credentials(HashMap<String, String>),
}

#[derive(Debug, Clone)]
pub enum MsgLookup {
    Id(i32),
    Seq {
        is_group: bool,
        session_id: i64,
        sequence: u64,
    },
}

#[derive(Debug, Clone)]
pub enum StoreWrite {
    Message(Box<StoredMessage>),
    Media(MediaIndexEntry),
    Reaction {
        group_id: i64,
        sequence: u64,
        emoji_id: String,
        user_id: i64,
        is_add: bool,
        timestamp: i64,
    },
}

#[derive(Debug, Clone)]
pub enum StoreQuery {
    History {
        is_group: bool,
        session_id: i64,
        count: usize,
        reverse: bool,
    },
    Media {
        media_type: String,
        file_key: String,
    },
    Reactions {
        group_id: i64,
        sequence: u64,
    },
    Stats,
}

#[derive(Debug, Clone)]
pub enum StoreRead {
    History(Vec<Value>),
    Media(Option<MediaIndexEntry>),
    Reactions(Vec<ReactionSummary>),
    Stats(AccountStorageStats),
}

fn default_query(q: SessionQuery) -> DomainResult<QueryResult> {
    match q {
        SessionQuery::Friends { .. } => Ok(QueryResult::Friends(Vec::new())),
        SessionQuery::Groups { .. } => Ok(QueryResult::Groups(Vec::new())),
        SessionQuery::GroupMembers { .. } => Ok(QueryResult::GroupMembers(Vec::new())),
        SessionQuery::GroupNotices { .. } => Ok(QueryResult::GroupNotices(Vec::new())),
        SessionQuery::Credentials => Ok(QueryResult::Credentials(HashMap::new())),
        SessionQuery::Stranger { .. } => {
            Err(DomainError::UnsupportedOperation("stranger_info".into()))
        }
        SessionQuery::ForwardNodes { .. } => {
            Err(DomainError::UnsupportedOperation("forward_nodes".into()))
        }
        SessionQuery::MediaUrl { .. } => Err(DomainError::UnsupportedOperation("media_url".into())),
    }
}

/// Southbound Anti-Corruption Layer (ACL) Session Port.
#[async_trait]
pub trait ProtocolSession: Send + Sync {
    fn state(&self) -> SessionState;
    async fn set_online(&self, online: bool) -> DomainResult<()>;
    fn subscribe(&self) -> broadcast::Receiver<DomainEvent>;
    fn emit(&self, event: DomainEvent);
    async fn execute(&self, cmd: SessionCmd) -> DomainResult<CmdResult>;
    async fn query(&self, q: SessionQuery) -> DomainResult<QueryResult> {
        default_query(q)
    }
}

/// Factory Port registered into `ProtocolRegistry` for each supported Southbound IM protocol.
pub trait ProtocolFactory: Send + Sync {
    fn spec(&self) -> ProtoSpec;

    fn create_session(
        &self,
        bot_id: i64,
        nickname: String,
        settings: Value,
    ) -> DomainResult<Arc<dyn ProtocolSession>>;
}

/// Repository Port for persisting message history, media index, and reactions per bot account.
pub trait MessageStorePort: Send + Sync {
    fn write(&self, item: StoreWrite) -> DomainResult<()>;
    fn find_msg(&self, lookup: MsgLookup) -> DomainResult<Option<StoredMessage>>;
    fn read(&self, query: StoreQuery) -> DomainResult<StoreRead>;
    fn cleanup(&self, category: &str) -> DomainResult<()>;
}

/// Repository Port for persisting managed bot accounts and per-account OneBot gateway config.
pub trait AccountRepository: Send + Sync {
    fn load_accounts(&self) -> DomainResult<Vec<PersistedAccount>>;
    fn save_account(&self, account: &PersistedAccount) -> DomainResult<()>;
    fn delete_account(&self, bot_id: i64) -> DomainResult<()>;
    fn load_gateway_cfg(&self, bot_id: i64) -> DomainResult<Option<Value>>;
    fn save_gateway_cfg(&self, bot_id: i64, config: &Value) -> DomainResult<()>;
    fn open_store(&self, bot_id: i64) -> DomainResult<Arc<dyn MessageStorePort>>;
}
