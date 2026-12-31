use crate::models::{PolicyConfig, RiskLevel, RiskPolicy};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
#[error("{0}")]
pub struct PolicyConfigError(pub String);

pub fn default_policy_path() -> PathBuf {
    project_root().join("config").join("policy.toml")
}

pub fn default_app_path() -> PathBuf {
    project_root().join("config").join("maraton.toml")
}

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

pub fn load_policy_config(
    policy_path: Option<&Path>,
    app_path: Option<&Path>,
) -> Result<PolicyConfig, PolicyConfigError> {
    let policy_file = policy_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_policy_path);
    let app_file = app_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_app_path);
    let policy_raw = fs::read(&policy_file)
        .map_err(|_| PolicyConfigError("politika yapılandırması okunamadı".into()))?;
    let app_raw = fs::read(&app_file)
        .map_err(|_| PolicyConfigError("politika yapılandırması okunamadı".into()))?;
    let policy_text = String::from_utf8(policy_raw.clone())
        .map_err(|_| PolicyConfigError("politika yapılandırması okunamadı".into()))?;
    let app_text = String::from_utf8(app_raw.clone())
        .map_err(|_| PolicyConfigError("politika yapılandırması okunamadı".into()))?;
    let policy_data: toml::Value = toml::from_str(&policy_text)
        .map_err(|_| PolicyConfigError("politika yapılandırması okunamadı".into()))?;
    let app_data: toml::Value = toml::from_str(&app_text)
        .map_err(|_| PolicyConfigError("politika yapılandırması okunamadı".into()))?;

    let defaults = require_table(policy_data.get("defaults"), "defaults")?;
    let approval = require_table(policy_data.get("approval"), "approval")?;
    let risk_table = require_table(policy_data.get("risk"), "risk")?;
    let app_runtime = require_table(app_data.get("runtime"), "runtime")?;
    deny_if_loosened(defaults, app_runtime)?;

    let mut risks = HashMap::new();
    for level in RiskLevel::all() {
        let entry = risk_table
            .get(level.as_str())
            .and_then(|value| value.as_table())
            .ok_or_else(|| PolicyConfigError(format!("risk.{} eksik", level.as_str())))?;
        if entry.get("name").and_then(|value| value.as_str()) != Some(level.as_str()) {
            return Err(PolicyConfigError(format!(
                "risk.{} adı geçersiz",
                level.as_str()
            )));
        }
        let enabled = entry
            .get("enabled_by_default")
            .and_then(|value| value.as_bool())
            .ok_or_else(|| {
                PolicyConfigError(format!("risk.{} bayrakları geçersiz", level.as_str()))
            })?;
        let approval_required = entry
            .get("approval_required")
            .and_then(|value| value.as_bool())
            .ok_or_else(|| {
                PolicyConfigError(format!("risk.{} bayrakları geçersiz", level.as_str()))
            })?;
        let preview_required = entry
            .get("preview_required")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        risks.insert(
            level,
            RiskPolicy {
                level,
                approval_required,
                enabled,
                preview_required,
            },
        );
    }

    if risks[&RiskLevel::HostControl].enabled {
        return Err(PolicyConfigError("host_control etkin olamaz".into()));
    }
    if risks[&RiskLevel::SystemChange].enabled {
        return Err(PolicyConfigError(
            "system_change varsayılan olarak kapalı kalmalıdır".into(),
        ));
    }
    if risks[&RiskLevel::ExternalEffect].enabled {
        return Err(PolicyConfigError(
            "external_effect varsayılan olarak kapalı kalmalıdır".into(),
        ));
    }
    if risks[&RiskLevel::Destructive].enabled {
        return Err(PolicyConfigError(
            "destructive varsayılan olarak kapalı kalmalıdır".into(),
        ));
    }

    let mut hasher = Sha256::new();
    hasher.update(&policy_raw);
    hasher.update(b"\n");
    hasher.update(&app_raw);
    let digest = hasher.finalize();
    let version = format!("policy-{}", hex_prefix(&digest, 16));

    Ok(PolicyConfig {
        version,
        unknown_tools: string_field(defaults, "unknown_tools")?,
        disabled_tools: string_field(defaults, "disabled_tools")?,
        host_control: string_field(defaults, "host_control")?,
        external_agents: string_field(defaults, "external_agents")?,
        direct_model_command_execution: false,
        bypass_paths_allowed: false,
        schema_validation_required: defaults
            .get("schema_validation_required")
            .and_then(|value| value.as_bool())
            .unwrap_or(true),
        risks,
        approval_timeout_means: approval
            .get("timeout_means")
            .and_then(|value| value.as_str())
            .unwrap_or("deny")
            .to_string(),
        approval_scope: approval
            .get("scope")
            .and_then(|value| value.as_str())
            .unwrap_or("exact_tool_and_arguments")
            .to_string(),
    })
}

fn require_table<'a>(
    value: Option<&'a toml::Value>,
    name: &str,
) -> Result<&'a toml::map::Map<String, toml::Value>, PolicyConfigError> {
    value
        .and_then(|item| item.as_table())
        .ok_or_else(|| PolicyConfigError(format!("{name} bir tablo olmalıdır")))
}

fn string_field(
    table: &toml::map::Map<String, toml::Value>,
    key: &str,
) -> Result<String, PolicyConfigError> {
    table
        .get(key)
        .and_then(|value| value.as_str())
        .map(ToString::to_string)
        .ok_or_else(|| PolicyConfigError("politika yapılandırması okunamadı".into()))
}

fn deny_if_loosened(
    defaults: &toml::map::Map<String, toml::Value>,
    app_runtime: &toml::map::Map<String, toml::Value>,
) -> Result<(), PolicyConfigError> {
    if defaults.get("unknown_tools").and_then(|v| v.as_str()) != Some("deny") {
        return Err(PolicyConfigError("unknown_tools deny olmalıdır".into()));
    }
    if defaults.get("disabled_tools").and_then(|v| v.as_str()) != Some("deny") {
        return Err(PolicyConfigError("disabled_tools deny olmalıdır".into()));
    }
    if defaults.get("host_control").and_then(|v| v.as_str()) != Some("disabled") {
        return Err(PolicyConfigError("host_control disabled kalmalıdır".into()));
    }
    if defaults.get("external_agents").and_then(|v| v.as_str()) != Some("disabled") {
        return Err(PolicyConfigError(
            "external_agents disabled kalmalıdır".into(),
        ));
    }
    if defaults
        .get("direct_model_command_execution")
        .and_then(|v| v.as_bool())
        != Some(false)
    {
        return Err(PolicyConfigError(
            "direct_model_command_execution false olmalıdır".into(),
        ));
    }
    if defaults
        .get("bypass_paths_allowed")
        .and_then(|v| v.as_bool())
        != Some(false)
    {
        return Err(PolicyConfigError(
            "bypass_paths_allowed false olmalıdır".into(),
        ));
    }
    if app_runtime.get("host_control").and_then(|v| v.as_str()) != Some("disabled") {
        return Err(PolicyConfigError(
            "uygulama host_control disabled kalmalıdır".into(),
        ));
    }
    if app_runtime.get("external_agents").and_then(|v| v.as_str()) != Some("disabled") {
        return Err(PolicyConfigError(
            "uygulama external_agents disabled kalmalıdır".into(),
        ));
    }
    Ok(())
}

fn hex_prefix(bytes: &[u8], chars: usize) -> String {
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    hex.chars().take(chars).collect()
}
