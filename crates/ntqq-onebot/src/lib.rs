pub mod config;
pub mod converter;
pub mod cq;
pub mod message_id;
pub mod store;
pub mod types;

pub use config::{
    HttpClientConfig, HttpServerConfig, MessageFormat, NetworkConfigs, OneBotConfig,
    WsClientConfig, WsRole, WsServerConfig,
};
pub use converter::{
    EventConverter, make_heartbeat_event, make_lifecycle_event, shape_event_for_adapter,
};
pub use cq::{
    cq_escape, cq_unescape, elements_to_segments, parse_cq_string, parse_message_input,
    segments_to_cq_string, segments_to_elements,
};
pub use message_id::{compute_message_id, group_message_id, private_message_id};
pub use store::{AccountStorageStats, AccountStore, MediaRecord, StoredMessageRow};
pub use types::{
    AdapterRuntimeStatus, ApiRequest, ApiResponse, OneBotError, OneBotSegment, OneBotSender,
    RETCODE_ACTION_FAILED, RETCODE_BAD_REQUEST, RETCODE_INTERNAL_ERROR, RETCODE_OK,
    RETCODE_UNAUTHORIZED, RETCODE_UNKNOWN_ACTION,
};
