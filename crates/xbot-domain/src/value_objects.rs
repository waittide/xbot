use std::fmt;

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

/// Deterministic non-zero signed 32-bit OneBot v11 `message_id` value object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MessageId(pub i32);

impl MessageId {
    pub fn compute(
        is_group: bool,
        session_id: i64,
        sequence: u64,
        random: u32,
        timestamp: i64,
    ) -> Self {
        let mut hasher = Sha1::new();
        hasher.update([u8::from(is_group)]);
        hasher.update(session_id.to_be_bytes());
        hasher.update(sequence.to_be_bytes());
        hasher.update(random.to_be_bytes());
        if sequence == 0 && random == 0 {
            hasher.update(timestamp.to_be_bytes());
        }
        let digest = hasher.finalize();
        let raw = i32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
        Self(if raw == 0 { 1 } else { raw })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GroupRole {
    Owner,
    Admin,
    #[default]
    Member,
}

impl AsRef<str> for GroupRole {
    fn as_ref(&self) -> &str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }
}

impl fmt::Display for GroupRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_ref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MessageElement {
    Text {
        text: String,
    },
    Face {
        id: u32,
        is_large: bool,
    },
    At {
        target_id: i64,
        display: String,
    },
    AtAll,
    Reply {
        sequence: u64,
        sender_id: i64,
        timestamp: i64,
    },
    Image {
        file: String,
        url: String,
        summary: String,
        sub_type: u32,
    },
    Record {
        file: String,
        url: String,
    },
    Video {
        file: String,
        url: String,
    },
    File {
        file_id: String,
        file_name: String,
        file_size: u64,
        url: String,
    },
    Json {
        data: String,
    },
    Xml {
        data: String,
    },
    Poke {
        poke_type: i32,
        poke_id: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_id: Option<i64>,
    },
    Dice {
        value: u8,
    },
    Rps {
        value: u8,
    },
    Forward {
        res_id: String,
    },
    Music {
        platform: String,
        title: String,
        singer: String,
        jump_url: String,
        audio_url: String,
        cover_url: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForwardNode {
    pub sender_id: i64,
    pub sender_name: String,
    pub time: i64,
    pub elements: Vec<MessageElement>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MessageReceipt {
    pub sequence: u64,
    pub client_sequence: u64,
    pub random: u32,
    pub timestamp: i64,
}

#[cfg(test)]
mod tests {
    use super::MessageId;

    #[test]
    fn test_message_id_deterministic_and_nonzero() {
        let a = MessageId::compute(true, 888_001, 42, 999, 1_730_000_000);
        let b = MessageId::compute(true, 888_001, 42, 999, 1_730_000_000);
        let c = MessageId::compute(false, 888_001, 42, 999, 1_730_000_000);
        assert_eq!(a, b);
        assert_ne!(a.0, 0);
        assert_ne!(a, c);
    }
}
