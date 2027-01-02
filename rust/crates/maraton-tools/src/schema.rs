use serde_json::{Map, Value};
use std::collections::HashSet;
use thiserror::Error;

const SUPPORTED_SCHEMA_KEYS: [&str; 11] = [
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
    "description",
];
const SUPPORTED_TYPES: [&str; 7] = [
    "object", "array", "string", "number", "integer", "boolean", "null",
];

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{0}")]
pub struct SchemaError(pub String);

pub fn validate_schema_definition(schema: &Value, path: &str) -> Result<(), SchemaError> {
    let Some(object) = schema.as_object() else {
        return Err(SchemaError(format!("{path}: şema nesne olmalıdır")));
    };
    let allowed: HashSet<&str> = SUPPORTED_SCHEMA_KEYS.into_iter().collect();
    let mut unknown: Vec<&str> = object
        .keys()
        .map(String::as_str)
        .filter(|key| !allowed.contains(key))
        .collect();
    unknown.sort();
    if !unknown.is_empty() {
        return Err(SchemaError(format!(
            "{path}: desteklenmeyen schema anahtarı: {}",
            unknown.join(", ")
        )));
    }

    if let Some(description) = object.get("description") {
        if description.as_str().is_none() {
            return Err(SchemaError(format!("{path}: description string olmalıdır")));
        }
    }

    if let Some(schema_type) = object.get("type") {
        let Some(name) = schema_type.as_str() else {
            return Err(SchemaError(format!("{path}: desteklenmeyen type")));
        };
        if !SUPPORTED_TYPES.contains(&name) {
            return Err(SchemaError(format!("{path}: desteklenmeyen type")));
        }
    }

    if let Some(enum_values) = object.get("enum") {
        match enum_values.as_array() {
            Some(values) if !values.is_empty() => {}
            _ => {
                return Err(SchemaError(format!(
                    "{path}: enum boş olmayan liste olmalıdır"
                )))
            }
        }
    }

    for key in ["minimum", "maximum"] {
        if let Some(value) = object.get(key) {
            if !is_number(value) {
                return Err(SchemaError(format!("{path}: {key} sayı olmalıdır")));
            }
        }
    }

    for key in ["minLength", "maxLength"] {
        if let Some(value) = object.get(key) {
            let Some(number) = as_int(value) else {
                return Err(SchemaError(format!("{path}: {key} tam sayı olmalıdır")));
            };
            if number < 0 {
                return Err(SchemaError(format!("{path}: {key} negatif olamaz")));
            }
        }
    }

    if let Some(required) = object.get("required") {
        match required.as_array() {
            Some(items) if items.iter().all(|item| item.as_str().is_some()) => {}
            _ => {
                return Err(SchemaError(format!(
                    "{path}: required string listesi olmalıdır"
                )))
            }
        }
    }

    if let Some(additional) = object.get("additionalProperties") {
        if !additional.is_boolean() {
            return Err(SchemaError(format!(
                "{path}: additionalProperties boolean olmalıdır"
            )));
        }
    }

    if let Some(properties) = object.get("properties") {
        let Some(props) = properties.as_object() else {
            return Err(SchemaError(format!("{path}: properties nesne olmalıdır")));
        };
        for (name, child) in props {
            validate_schema_definition(child, &format!("{path}.{name}"))?;
        }
    }

    if let Some(items) = object.get("items") {
        validate_schema_definition(items, &format!("{path}.items"))?;
    }
    Ok(())
}

pub fn validate_instance(instance: &Value, schema: &Value, path: &str) -> Result<(), SchemaError> {
    validate_schema_definition(schema, path)?;
    let object = schema.as_object().expect("schema object");
    match object.get("type").and_then(Value::as_str) {
        Some("object") => validate_object(instance, object, path)?,
        Some("array") => validate_array(instance, object, path)?,
        Some("string") => validate_string(instance, object, path)?,
        Some("integer") => validate_integer(instance, object, path)?,
        Some("number") => validate_number(instance, object, path)?,
        Some("boolean") => {
            if !instance.is_boolean() {
                return Err(SchemaError(format!("{path}: boolean bekleniyor")));
            }
        }
        Some("null") => {
            if !instance.is_null() {
                return Err(SchemaError(format!("{path}: null bekleniyor")));
            }
        }
        Some(_) => return Err(SchemaError(format!("{path}: desteklenmeyen type"))),
        None => {
            if object.contains_key("properties") || object.contains_key("required") {
                validate_object(instance, object, path)?;
            } else if object.contains_key("items") {
                validate_array(instance, object, path)?;
            }
        }
    }

    if let Some(enum_values) = object.get("enum").and_then(Value::as_array) {
        if !enum_values.iter().any(|item| item == instance) {
            return Err(SchemaError(format!("{path}: enum dışı değer")));
        }
    }
    Ok(())
}

fn validate_object(
    instance: &Value,
    schema: &Map<String, Value>,
    path: &str,
) -> Result<(), SchemaError> {
    let Some(map) = instance.as_object() else {
        return Err(SchemaError(format!("{path}: object bekleniyor")));
    };
    let empty = Map::new();
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for key in required {
            let name = key.as_str().unwrap_or_default();
            if !map.contains_key(name) {
                return Err(SchemaError(format!("{path}: eksik required alan: {name}")));
            }
        }
    }
    let additional = schema
        .get("additionalProperties")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    for (key, value) in map {
        if let Some(child) = properties.get(key) {
            validate_instance(value, child, &format!("{path}.{key}"))?;
        } else if !additional {
            return Err(SchemaError(format!("{path}: beklenmeyen ek alan: {key}")));
        }
    }
    Ok(())
}

fn validate_array(
    instance: &Value,
    schema: &Map<String, Value>,
    path: &str,
) -> Result<(), SchemaError> {
    let Some(items) = instance.as_array() else {
        return Err(SchemaError(format!("{path}: array bekleniyor")));
    };
    if let Some(item_schema) = schema.get("items") {
        for (index, item) in items.iter().enumerate() {
            validate_instance(item, item_schema, &format!("{path}[{index}]"))?;
        }
    }
    Ok(())
}

fn validate_string(
    instance: &Value,
    schema: &Map<String, Value>,
    path: &str,
) -> Result<(), SchemaError> {
    let Some(text) = instance.as_str() else {
        return Err(SchemaError(format!("{path}: string bekleniyor")));
    };
    if let Some(min) = schema.get("minLength").and_then(as_int) {
        if (text.chars().count() as i64) < min {
            return Err(SchemaError(format!("{path}: minLength ihlali")));
        }
    }
    if let Some(max) = schema.get("maxLength").and_then(as_int) {
        if (text.chars().count() as i64) > max {
            return Err(SchemaError(format!("{path}: maxLength ihlali")));
        }
    }
    Ok(())
}

fn validate_integer(
    instance: &Value,
    schema: &Map<String, Value>,
    path: &str,
) -> Result<(), SchemaError> {
    let Some(number) = as_int(instance) else {
        return Err(SchemaError(format!("{path}: integer bekleniyor")));
    };
    validate_numeric_bounds(number as f64, schema, path)
}

fn validate_number(
    instance: &Value,
    schema: &Map<String, Value>,
    path: &str,
) -> Result<(), SchemaError> {
    if !is_number(instance) {
        return Err(SchemaError(format!("{path}: number bekleniyor")));
    }
    validate_numeric_bounds(instance.as_f64().unwrap_or(0.0), schema, path)
}

fn validate_numeric_bounds(
    instance: f64,
    schema: &Map<String, Value>,
    path: &str,
) -> Result<(), SchemaError> {
    if let Some(min) = schema.get("minimum").and_then(Value::as_f64) {
        if instance < min {
            return Err(SchemaError(format!("{path}: minimum ihlali")));
        }
    }
    if let Some(max) = schema.get("maximum").and_then(Value::as_f64) {
        if instance > max {
            return Err(SchemaError(format!("{path}: maximum ihlali")));
        }
    }
    Ok(())
}

fn is_number(value: &Value) -> bool {
    value.is_number()
}

fn as_int(value: &Value) -> Option<i64> {
    if value.is_boolean() {
        return None;
    }
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|number| i64::try_from(number).ok()))
}
