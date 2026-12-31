"""Politika yapılandırmasını salt okunur yükler. Değerleri gevşetmez."""

from __future__ import annotations

import hashlib
import tomllib
from pathlib import Path

from maraton.policy.models import PolicyConfig, RiskLevel, RiskPolicy

DEFAULT_POLICY_PATH = Path(__file__).resolve().parents[3] / "config" / "policy.toml"
DEFAULT_APP_PATH = Path(__file__).resolve().parents[3] / "config" / "maraton.toml"


class PolicyConfigError(ValueError):
    """Yapılandırma okunamaz veya güvenli varsayılanları bozar."""


def _require_mapping(data: object, name: str) -> dict:
    if not isinstance(data, dict):
        raise PolicyConfigError(f"{name} bir tablo olmalıdır")
    return data


def _deny_if_loosened(defaults: dict, app_runtime: dict) -> None:
    if defaults.get("unknown_tools") != "deny":
        raise PolicyConfigError("unknown_tools deny olmalıdır")
    if defaults.get("disabled_tools") != "deny":
        raise PolicyConfigError("disabled_tools deny olmalıdır")
    if defaults.get("host_control") != "disabled":
        raise PolicyConfigError("host_control disabled kalmalıdır")
    if defaults.get("external_agents") != "disabled":
        raise PolicyConfigError("external_agents disabled kalmalıdır")
    if defaults.get("direct_model_command_execution") is not False:
        raise PolicyConfigError("direct_model_command_execution false olmalıdır")
    if defaults.get("bypass_paths_allowed") is not False:
        raise PolicyConfigError("bypass_paths_allowed false olmalıdır")
    if app_runtime.get("host_control") != "disabled":
        raise PolicyConfigError("uygulama host_control disabled kalmalıdır")
    if app_runtime.get("external_agents") != "disabled":
        raise PolicyConfigError("uygulama external_agents disabled kalmalıdır")


def load_policy_config(
    policy_path: Path | None = None,
    app_path: Path | None = None,
) -> PolicyConfig:
    policy_file = policy_path or DEFAULT_POLICY_PATH
    app_file = app_path or DEFAULT_APP_PATH
    try:
        policy_raw = policy_file.read_bytes()
        app_raw = app_file.read_bytes()
        policy_data = tomllib.loads(policy_raw.decode("utf-8"))
        app_data = tomllib.loads(app_raw.decode("utf-8"))
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as exc:
        raise PolicyConfigError("politika yapılandırması okunamadı") from exc

    defaults = _require_mapping(policy_data.get("defaults"), "defaults")
    approval = _require_mapping(policy_data.get("approval"), "approval")
    risk_table = _require_mapping(policy_data.get("risk"), "risk")
    app_runtime = _require_mapping(app_data.get("runtime"), "runtime")
    _deny_if_loosened(defaults, app_runtime)

    risks: dict[RiskLevel, RiskPolicy] = {}
    for level in RiskLevel:
        entry = risk_table.get(level.value)
        if not isinstance(entry, dict):
            raise PolicyConfigError(f"risk.{level.value} eksik")
        if entry.get("name") != level.value:
            raise PolicyConfigError(f"risk.{level.value} adı geçersiz")
        enabled = entry.get("enabled_by_default")
        approval_required = entry.get("approval_required")
        if not isinstance(enabled, bool) or not isinstance(approval_required, bool):
            raise PolicyConfigError(f"risk.{level.value} bayrakları geçersiz")
        risks[level] = RiskPolicy(
            level=level,
            approval_required=approval_required,
            enabled=enabled,
            preview_required=bool(entry.get("preview_required", False)),
        )

    if risks[RiskLevel.HOST_CONTROL].enabled:
        raise PolicyConfigError("host_control etkin olamaz")
    if risks[RiskLevel.SYSTEM_CHANGE].enabled:
        raise PolicyConfigError("system_change varsayılan olarak kapalı kalmalıdır")
    if risks[RiskLevel.EXTERNAL_EFFECT].enabled:
        raise PolicyConfigError("external_effect varsayılan olarak kapalı kalmalıdır")
    if risks[RiskLevel.DESTRUCTIVE].enabled:
        raise PolicyConfigError("destructive varsayılan olarak kapalı kalmalıdır")

    version_src = policy_raw + b"\n" + app_raw
    version = "policy-" + hashlib.sha256(version_src).hexdigest()[:16]
    return PolicyConfig(
        version=version,
        unknown_tools=str(defaults["unknown_tools"]),
        disabled_tools=str(defaults["disabled_tools"]),
        host_control=str(defaults["host_control"]),
        external_agents=str(defaults["external_agents"]),
        direct_model_command_execution=False,
        bypass_paths_allowed=False,
        schema_validation_required=bool(defaults.get("schema_validation_required", True)),
        risks=risks,
        approval_timeout_means=str(approval.get("timeout_means", "deny")),
        approval_scope=str(approval.get("scope", "exact_tool_and_arguments")),
    )
