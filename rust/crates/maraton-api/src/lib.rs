//! Yerel API yüzeyi. Bu fazda sunucu başlatılmaz.

use maraton_core::MaratonCore;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ApiError {
    #[error("API sunucusu bu fazda başlatılmaz")]
    ServerDisabled,
}

pub struct ApiSurface {
    pub bind_host: String,
    pub bind_port: u16,
}

impl ApiSurface {
    pub fn localhost_default() -> Self {
        Self {
            bind_host: "127.0.0.1".into(),
            bind_port: 8741,
        }
    }

    pub fn start(&self, _core: &MaratonCore) -> Result<(), ApiError> {
        Err(ApiError::ServerDisabled)
    }
}
