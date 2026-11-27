use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;
use xbot_domain::DomainError;

pub const RETCODE_OK: i32 = 0;
pub const RETCODE_ACTION_FAILED: i32 = 100;
pub const RETCODE_INTERNAL_ERROR: i32 = 1200;
pub const RETCODE_BAD_REQUEST: i32 = 1400;
pub const RETCODE_UNAUTHORIZED: i32 = 1401;
pub const RETCODE_UNKNOWN_ACTION: i32 = 1404;

#[derive(Debug, Error)]
pub enum OneBotError {
    #[error("bad parameter `{0}`: {1}")]
    BadParam(String, String),

    #[error("unknown action: {0}")]
    UnknownAction(String),

    #[error("action failed: {0}")]
    ActionFailed(String),

    #[error("storage error: {0}")]
    Storage(String),
}

impl From<DomainError> for OneBotError {
    fn from(err: DomainError) -> Self {
        match err {
            DomainError::InvalidInput { field, reason } => Self::BadParam(field, reason),
            DomainError::Storage(msg) => Self::Storage(msg),
            other => Self::ActionFailed(other.to_string()),
        }
    }
}

impl OneBotError {
    pub fn retcode(&self) -> i32 {
        match self {
            Self::BadParam(_, _) => RETCODE_BAD_REQUEST,
            Self::UnknownAction(_) => RETCODE_UNKNOWN_ACTION,
            Self::ActionFailed(_) => RETCODE_ACTION_FAILED,
            Self::Storage(_) => RETCODE_INTERNAL_ERROR,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiRequest {
    pub action: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub echo: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiResponse {
    pub status: String,
    pub retcode: i32,
    pub data: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wording: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub echo: Option<Value>,
}

impl ApiResponse {
    pub fn ok(data: Value, echo: Option<Value>) -> Self {
        Self {
            status: "ok".to_string(),
            retcode: RETCODE_OK,
            data,
            message: None,
            wording: None,
            echo,
        }
    }

    pub fn failed(retcode: i32, msg: impl Into<String>, echo: Option<Value>) -> Self {
        let m = msg.into();
        Self {
            status: "failed".to_string(),
            retcode,
            data: Value::Null,
            message: Some(m.clone()),
            wording: Some(m),
            echo,
        }
    }

    pub fn from_error(err: &OneBotError, echo: Option<Value>) -> Self {
        Self::failed(err.retcode(), err.to_string(), echo)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OneBotSegment {
    #[serde(rename = "type")]
    pub seg_type: String,
    #[serde(default)]
    pub data: Map<String, Value>,
}

impl OneBotSegment {
    pub fn new(
        seg_type: impl Into<String>,
        pairs: impl IntoIterator<Item = (&'static str, Value)>,
    ) -> Self {
        let mut data = Map::new();
        for (k, v) in pairs {
            data.insert(k.to_string(), v);
        }
        Self {
            seg_type: seg_type.into(),
            data,
        }
    }

    pub fn text(t: impl Into<String>) -> Self {
        Self::new("text", [("text", Value::String(t.into()))])
    }

    pub fn face(id: u32) -> Self {
        Self::new("face", [("id", Value::String(id.to_string()))])
    }

    pub fn at(qq: impl Into<String>) -> Self {
        Self::new("at", [("qq", Value::String(qq.into()))])
    }

    pub fn reply(id: i32) -> Self {
        Self::new("reply", [("id", Value::String(id.to_string()))])
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.data.get(key).and_then(|v| v.as_str())
    }

    pub fn get_string_lossy(&self, key: &str) -> Option<String> {
        let v = self.data.get(key)?;
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OneBotSender {
    pub user_id: i64,
    pub nickname: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    pub sex: String,
    pub age: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterStatus {
    pub name: String,
    pub kind: String,
    pub status: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WireFrame {
    Event {
        #[serde(alias = "botId")]
        bot_id: String,
        event: Value,
    },
    Action {
        #[serde(alias = "botId")]
        bot_id: String,
        action: String,
        params: Value,
        response: ApiResponse,
        ms: u64,
    },
}
