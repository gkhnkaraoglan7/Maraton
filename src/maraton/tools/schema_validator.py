"""JSON Schema alt kümesi. Desteklenmeyen anahtarlar reddedilir."""

from __future__ import annotations

from typing import Any, Mapping

SUPPORTED_SCHEMA_KEYS = frozenset(
    {
        "type",
        "properties",
        "required",
        "additionalProperties",
        "enum",
        "minimum",
        "maximum",
        "minLength",
        "maxLength",
        "items",
    }
)
SUPPORTED_TYPES = frozenset(
    {"object", "array", "string", "number", "integer", "boolean", "null"}
)


class SchemaError(ValueError):
    """Şema veya girdi geçersiz."""


def _is_bool(value: object) -> bool:
    return isinstance(value, bool)


def _is_int(value: object) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def _is_number(value: object) -> bool:
    return (isinstance(value, int) or isinstance(value, float)) and not isinstance(
        value, bool
    )


def validate_schema_definition(schema: object, *, path: str = "$") -> None:
    if not isinstance(schema, Mapping):
        raise SchemaError(f"{path}: şema nesne olmalıdır")
    unknown = set(schema) - SUPPORTED_SCHEMA_KEYS
    if unknown:
        names = ", ".join(sorted(unknown))
        raise SchemaError(f"{path}: desteklenmeyen schema anahtarı: {names}")

    schema_type = schema.get("type")
    if schema_type is not None and schema_type not in SUPPORTED_TYPES:
        raise SchemaError(f"{path}: desteklenmeyen type")

    if "enum" in schema:
        enum_values = schema["enum"]
        if not isinstance(enum_values, list) or not enum_values:
            raise SchemaError(f"{path}: enum boş olmayan liste olmalıdır")

    for key in ("minimum", "maximum"):
        if key in schema and not _is_number(schema[key]):
            raise SchemaError(f"{path}: {key} sayı olmalıdır")

    for key in ("minLength", "maxLength"):
        if key in schema and not _is_int(schema[key]):
            raise SchemaError(f"{path}: {key} tam sayı olmalıdır")
        if key in schema and schema[key] < 0:
            raise SchemaError(f"{path}: {key} negatif olamaz")

    if "required" in schema:
        required = schema["required"]
        if not isinstance(required, list) or any(
            not isinstance(item, str) for item in required
        ):
            raise SchemaError(f"{path}: required string listesi olmalıdır")

    if "additionalProperties" in schema and not _is_bool(schema["additionalProperties"]):
        raise SchemaError(f"{path}: additionalProperties boolean olmalıdır")

    if "properties" in schema:
        properties = schema["properties"]
        if not isinstance(properties, Mapping):
            raise SchemaError(f"{path}: properties nesne olmalıdır")
        for name, child in properties.items():
            if not isinstance(name, str):
                raise SchemaError(f"{path}: özellik adı string olmalıdır")
            validate_schema_definition(child, path=f"{path}.{name}")

    if "items" in schema:
        validate_schema_definition(schema["items"], path=f"{path}.items")


def validate_instance(instance: object, schema: Mapping[str, Any], *, path: str = "$") -> None:
    validate_schema_definition(schema, path=path)

    schema_type = schema.get("type")
    if schema_type == "object":
        _validate_object(instance, schema, path)
    elif schema_type == "array":
        _validate_array(instance, schema, path)
    elif schema_type == "string":
        _validate_string(instance, schema, path)
    elif schema_type == "integer":
        _validate_integer(instance, schema, path)
    elif schema_type == "number":
        _validate_number(instance, schema, path)
    elif schema_type == "boolean":
        if not _is_bool(instance):
            raise SchemaError(f"{path}: boolean bekleniyor")
    elif schema_type == "null":
        if instance is not None:
            raise SchemaError(f"{path}: null bekleniyor")
    elif schema_type is None:
        if "properties" in schema or "required" in schema:
            _validate_object(instance, schema, path)
        elif "items" in schema:
            _validate_array(instance, schema, path)
    else:
        raise SchemaError(f"{path}: desteklenmeyen type")

    if "enum" in schema and instance not in schema["enum"]:
        raise SchemaError(f"{path}: enum dışı değer")


def _validate_object(instance: object, schema: Mapping[str, Any], path: str) -> None:
    if not isinstance(instance, Mapping) or _is_bool(instance):
        raise SchemaError(f"{path}: object bekleniyor")
    properties = schema.get("properties", {})
    if not isinstance(properties, Mapping):
        raise SchemaError(f"{path}: properties nesne olmalıdır")
    required = schema.get("required", [])
    for key in required:
        if key not in instance:
            raise SchemaError(f"{path}: eksik required alan: {key}")
    additional = schema.get("additionalProperties", True)
    for key, value in instance.items():
        if key in properties:
            validate_instance(value, properties[key], path=f"{path}.{key}")
        elif additional is False:
            raise SchemaError(f"{path}: beklenmeyen ek alan: {key}")


def _validate_array(instance: object, schema: Mapping[str, Any], path: str) -> None:
    if not isinstance(instance, list):
        raise SchemaError(f"{path}: array bekleniyor")
    item_schema = schema.get("items")
    if item_schema is None:
        return
    for index, item in enumerate(instance):
        validate_instance(item, item_schema, path=f"{path}[{index}]")


def _validate_string(instance: object, schema: Mapping[str, Any], path: str) -> None:
    if not isinstance(instance, str):
        raise SchemaError(f"{path}: string bekleniyor")
    if "minLength" in schema and len(instance) < schema["minLength"]:
        raise SchemaError(f"{path}: minLength ihlali")
    if "maxLength" in schema and len(instance) > schema["maxLength"]:
        raise SchemaError(f"{path}: maxLength ihlali")


def _validate_integer(instance: object, schema: Mapping[str, Any], path: str) -> None:
    if not _is_int(instance):
        raise SchemaError(f"{path}: integer bekleniyor")
    _validate_numeric_bounds(instance, schema, path)


def _validate_number(instance: object, schema: Mapping[str, Any], path: str) -> None:
    if not _is_number(instance):
        raise SchemaError(f"{path}: number bekleniyor")
    _validate_numeric_bounds(instance, schema, path)


def _validate_numeric_bounds(
    instance: int | float, schema: Mapping[str, Any], path: str
) -> None:
    if "minimum" in schema and instance < schema["minimum"]:
        raise SchemaError(f"{path}: minimum ihlali")
    if "maximum" in schema and instance > schema["maximum"]:
        raise SchemaError(f"{path}: maximum ihlali")
