pub mod entities;
pub mod error;
pub mod events;
pub mod ports;
pub mod value_objects;

pub use entities::{
    AccountStorageStats, FriendProfile, GroupMemberProfile, GroupProfile, GroupSystemNotification,
    MediaIndexEntry, PersistedAccount, ReactionSummary, SenderSnapshot, StoredMessage,
    StrangerProfile,
};
pub use error::{DomainError, DomainResult};
pub use events::{DomainEvent, InboundMessage};
pub use ports::{
    AccountRepository, MessageStorePort, ProtocolDescriptor, ProtocolFactory, ProtocolFieldSpec,
    ProtocolSession,
};
pub use value_objects::{ForwardNode, GroupRole, MessageElement, MessageId, MessageReceipt};
