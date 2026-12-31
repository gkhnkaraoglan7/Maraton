use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ModelError {
    #[error("bağlantı reddedildi")]
    ConnectionRefused,
    #[error("bağlantı zaman aşımına uğradı")]
    ConnectionTimeout,
    #[error("istek zaman aşımına uğradı")]
    RequestTimeout,
    #[error("HTTP hatası {status}: {message}")]
    HttpError { status: u16, message: String },
    #[error("geçersiz JSON: {0}")]
    InvalidJson(String),
    #[error("geçersiz model yanıtı: {0}")]
    InvalidResponse(String),
    #[error("geçersiz tool call: {0}")]
    InvalidToolCall(String),
    #[error("bağlam sınırı aşıldı")]
    ContextOverflow,
    #[error("model kullanılamıyor: {0}")]
    ModelUnavailable(String),
    #[error("akış kesildi: {0}")]
    StreamInterrupted(String),
    #[error("istek iptal edildi")]
    Cancelled,
    #[error("model bağlantısı yok")]
    NotConnected,
    #[error("istek zaman aşımına uğradı")]
    Timeout,
    #[error("{0}")]
    Invalid(String),
}
