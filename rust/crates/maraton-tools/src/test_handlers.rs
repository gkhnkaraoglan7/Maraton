//! Yan etkisiz, deterministik test handler'ları. Üretim Core bunları otomatik kaydetmez.

use crate::handler::{CancellationSupport, HandlerContext, HandlerError, ToolHandler};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub struct EchoOkHandler;

#[async_trait]
impl ToolHandler for EchoOkHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        if ctx.cancel.is_cancelled() {
            return Err(HandlerError::Cancelled);
        }
        Ok(json!({"ok": true}))
    }
}

pub struct CounterHandler {
    pub counter: Arc<AtomicUsize>,
}

#[async_trait]
impl ToolHandler for CounterHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        if ctx.cancel.is_cancelled() {
            return Err(HandlerError::Cancelled);
        }
        let value = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(json!({"ok": true, "count": value}))
    }
}

pub struct SleepHandler {
    pub delay_ms: u64,
}

#[async_trait]
impl ToolHandler for SleepHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        tokio::select! {
            _ = ctx.cancel.cancelled() => Err(HandlerError::Cancelled),
            _ = tokio::time::sleep(Duration::from_millis(self.delay_ms)) => Ok(json!({"ok": true})),
        }
    }
}

pub struct FailHandler;

#[async_trait]
impl ToolHandler for FailHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, _ctx: HandlerContext) -> Result<Value, HandlerError> {
        Err(HandlerError::Failed("test handler hatası".into()))
    }
}

pub struct BadOutputHandler;

#[async_trait]
impl ToolHandler for BadOutputHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, _ctx: HandlerContext) -> Result<Value, HandlerError> {
        Ok(json!({"unexpected": true}))
    }
}

pub struct UncancellableSleepHandler {
    pub delay_ms: u64,
}

#[async_trait]
impl ToolHandler for UncancellableSleepHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, _ctx: HandlerContext) -> Result<Value, HandlerError> {
        tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
        Ok(json!({"ok": true}))
    }
}

pub struct SideEffectHandler {
    pub counter: Arc<AtomicUsize>,
    pub fail_after_effect: bool,
}

#[async_trait]
impl ToolHandler for SideEffectHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        if ctx.cancel.is_cancelled() {
            return Err(HandlerError::Cancelled);
        }
        self.counter.fetch_add(1, Ordering::SeqCst);
        if self.fail_after_effect {
            return Err(HandlerError::Failed(
                "yan etki sonrası belirsiz hata".into(),
            ));
        }
        Ok(json!({"ok": true}))
    }
}
