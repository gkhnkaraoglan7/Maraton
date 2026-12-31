from __future__ import annotations

import pytest

from maraton.tools.schema_validator import (
    SchemaError,
    validate_instance,
    validate_schema_definition,
)


SCHEMA = {
    "type": "object",
    "properties": {
        "name": {"type": "string", "minLength": 2, "maxLength": 5, "enum": ["ab", "abcd"]},
        "count": {"type": "integer", "minimum": 1, "maximum": 3},
        "flags": {"type": "array", "items": {"type": "boolean"}},
        "nested": {
            "type": "object",
            "properties": {"ok": {"type": "boolean"}},
            "required": ["ok"],
            "additionalProperties": False,
        },
    },
    "required": ["name", "count"],
    "additionalProperties": False,
}


def test_valid_nested_object() -> None:
    validate_instance(
        {"name": "abcd", "count": 2, "flags": [True, False], "nested": {"ok": True}},
        SCHEMA,
    )


def test_missing_required_field() -> None:
    with pytest.raises(SchemaError, match="required"):
        validate_instance({"count": 1}, SCHEMA)


def test_unexpected_additional_property() -> None:
    with pytest.raises(SchemaError, match="ek alan"):
        validate_instance({"name": "abcd", "count": 1, "extra": 1}, SCHEMA)


def test_wrong_type() -> None:
    with pytest.raises(SchemaError, match="string"):
        validate_instance({"name": 12, "count": 1}, SCHEMA)


def test_enum_violation() -> None:
    with pytest.raises(SchemaError, match="enum"):
        validate_instance({"name": "ab", "count": 1}, {"type": "object", "properties": {"name": {"type": "string", "enum": ["zz"]}}, "required": ["name"]})


def test_numeric_bounds() -> None:
    with pytest.raises(SchemaError, match="maximum"):
        validate_instance({"name": "abcd", "count": 9}, SCHEMA)


def test_string_length() -> None:
    with pytest.raises(SchemaError, match="maxLength"):
        validate_instance({"name": "abcdef", "count": 1}, SCHEMA)


def test_array_item_type() -> None:
    with pytest.raises(SchemaError, match="boolean"):
        validate_instance({"name": "abcd", "count": 1, "flags": [1]}, SCHEMA)


def test_boolean_is_not_integer() -> None:
    with pytest.raises(SchemaError, match="integer"):
        validate_instance({"name": "abcd", "count": True}, SCHEMA)


def test_unsupported_schema_key_rejected() -> None:
    with pytest.raises(SchemaError, match="desteklenmeyen schema anahtarı"):
        validate_schema_definition({"type": "string", "pattern": "^a$"})
