use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Observation,
    ProjectChange,
    SystemChange,
    HostControl,
    ExternalEffect,
    Destructive,
    BrowserInteraction,
}

impl RiskLevel {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "observation" => Some(Self::Observation),
            "project_change" => Some(Self::ProjectChange),
            "system_change" => Some(Self::SystemChange),
            "host_control" => Some(Self::HostControl),
            "external_effect" => Some(Self::ExternalEffect),
            "destructive" => Some(Self::Destructive),
            "browser_interaction" => Some(Self::BrowserInteraction),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observation => "observation",
            Self::ProjectChange => "project_change",
            Self::SystemChange => "system_change",
            Self::HostControl => "host_control",
            Self::ExternalEffect => "external_effect",
            Self::Destructive => "destructive",
            Self::BrowserInteraction => "browser_interaction",
        }
    }

    pub fn all() -> [Self; 7] {
        [
            Self::Observation,
            Self::ProjectChange,
            Self::SystemChange,
            Self::HostControl,
            Self::ExternalEffect,
            Self::Destructive,
            Self::BrowserInteraction,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Deny,
    RequiresApproval,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::RequiresApproval => "requires_approval",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdempotencyBehavior {
    Idempotent,
    Conditional,
    NonIdempotent,
}

impl IdempotencyBehavior {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "idempotent" => Some(Self::Idempotent),
            "conditional" => Some(Self::Conditional),
            "non_idempotent" => Some(Self::NonIdempotent),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idempotent => "idempotent",
            Self::Conditional => "conditional",
            Self::NonIdempotent => "non_idempotent",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskPolicy {
    pub level: RiskLevel,
    pub approval_required: bool,
    pub enabled: bool,
    pub preview_required: bool,
}

#[derive(Debug, Clone)]
pub struct PolicyConfig {
    pub version: String,
    pub unknown_tools: String,
    pub disabled_tools: String,
    pub host_control: String,
    pub external_agents: String,
    pub direct_model_command_execution: bool,
    pub bypass_paths_allowed: bool,
    pub schema_validation_required: bool,
    pub risks: HashMap<RiskLevel, RiskPolicy>,
    pub approval_timeout_means: String,
    pub approval_scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDecision {
    pub decision: Decision,
    pub reason: String,
    pub tool_id: String,
    pub risk_level: String,
    pub required_permissions: Vec<String>,
    pub approval_required: bool,
    pub policy_version: String,
}

#[derive(Debug, Clone, Default)]
pub struct CallContext {
    pub granted_permissions: HashSet<String>,
    pub approval_id: Option<String>,
    pub requested_risk_level: Option<String>,
    pub raw_model_text: Option<String>,
    pub policy_scope: Option<HashSet<RiskLevel>>,
}
