use thiserror::Error;
use xbot_domain::DomainError;

#[derive(Debug, Error)]
pub enum NtqqError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("cryptography error: {0}")]
    Crypto(String),

    #[error("binary packet error: {0}")]
    Packet(String),

    #[error("protobuf decode error: {0}")]
    ProtoDecode(#[from] prost::DecodeError),

    #[error("sign provider error: {0}")]
    Sign(String),

    #[error("SSO error ({code}) on {command}: {extra}")]
    Sso {
        code: i32,
        command: String,
        extra: String,
    },

    #[error("OIDB 0x{command:x}_{service} failed ({result}): {message}")]
    Oidb {
        command: u32,
        service: u32,
        result: u32,
        message: String,
    },

    #[error("WtLogin failed (state={state}) {title}: {message}")]
    WtLogin {
        state: u8,
        title: String,
        message: String,
    },

    #[error("authentication error: {0}")]
    Auth(String),

    #[error("request timed out: {0}")]
    Timeout(String),

    #[error("connection closed: {0}")]
    Closed(String),

    #[error("{0}")]
    Other(String),
}

impl From<NtqqError> for DomainError {
    fn from(err: NtqqError) -> Self {
        match err {
            NtqqError::Closed(msg) => DomainError::Offline(msg),
            other => DomainError::Protocol(other.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, NtqqError>;
