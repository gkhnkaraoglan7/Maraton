//! MARATON Core koordinasyonu. Varsayılan çalışma zamanı henüz Rust değildir.

use maraton_memory::MemoryEngine;
use maraton_model::{DisconnectedModelClient, ModelClient};
use maraton_policy::{load_policy_config, PolicyEngine};
use maraton_tools::{ToolGateway, ToolRegistry};
use maraton_verification::{UnimplementedVerifier, Verifier};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("{0}")]
    Policy(String),
    #[error("{0}")]
    Memory(String),
}

pub struct MaratonCore {
    pub policy: PolicyEngine,
    pub gateway: ToolGateway,
    pub memory: MemoryEngine,
    model: DisconnectedModelClient,
    verifier: UnimplementedVerifier,
}

impl MaratonCore {
    pub fn open(memory_root: &Path) -> Result<Self, CoreError> {
        let config = load_policy_config(None, None).map_err(|err| CoreError::Policy(err.0))?;
        let policy = PolicyEngine::new(config);
        let gateway = ToolGateway::new(ToolRegistry::new(), PolicyEngine::new(
            load_policy_config(None, None).map_err(|err| CoreError::Policy(err.0))?,
        ));
        let memory = MemoryEngine::open(memory_root).map_err(|err| CoreError::Memory(err.to_string()))?;
        Ok(Self {
            policy,
            gateway,
            memory,
            model: DisconnectedModelClient,
            verifier: UnimplementedVerifier,
        })
    }

    pub fn model(&self) -> &dyn ModelClient {
        &self.model
    }

    pub fn verifier(&self) -> &dyn Verifier {
        &self.verifier
    }

    pub fn execution_enabled(&self) -> bool {
        false
    }
}
