use thiserror::Error;

#[derive(Debug, Error)]
pub enum DomainError {
    #[error("协议内部能力尚未实现: {0}")]
    NotImplemented(String),

    #[error("当前协议不支持该操作: {0}")]
    UnsupportedOperation(String),

    #[error("机器人实例未在线: {0}")]
    Offline(String),

    #[error("目标资源不存在: {0}")]
    NotFound(String),

    #[error("输入参数无效 ({field}): {reason}")]
    InvalidInput { field: String, reason: String },

    #[error("仓储持久化错误: {0}")]
    Storage(String),

    #[error("南向协议执行错误: {0}")]
    Protocol(String),
}

pub type DomainResult<T> = std::result::Result<T, DomainError>;
