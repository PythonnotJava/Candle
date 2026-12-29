//! Transport-independent validation for generated tool signatures.
use serde_json::Value;

/// Check a JSON value against the supported Candle tool schema subset.
pub fn validate(v: &Value, s: &Value, path: &str) -> Result<(), String> {
    if let Some(options) = s["anyOf"].as_array() {
        if options.iter().any(|opt| validate(v, opt, path).is_ok()) {
            return Ok(());
        }
        return Err(format!("Invalid type at {path}"));
    }
    let kind = s["type"].as_str().ok_or("Unknown tool schema")?;
    let ok = match kind {
        "integer" => v.is_i64(),
        "number" => v.is_number(),
        "string" => v
            .as_str()
            .is_some_and(|v| s.get("minLength").is_none() || !v.is_empty()),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "array" => {
            let items = v
                .as_array()
                .ok_or_else(|| format!("Expected array at {path}"))?;
            for (i, x) in items.iter().enumerate() {
                validate(x, &s["items"], &format!("{path}[{i}]"))?;
            }
            true
        }
        "object" => {
            let obj = v
                .as_object()
                .ok_or_else(|| format!("Expected object at {path}"))?;
            if let Some(keys) = s["required"].as_array() {
                for name in keys.iter().filter_map(Value::as_str) {
                    if !obj.contains_key(name) {
                        return Err(format!("Missing {path}.{name}"));
                    }
                }
            }
            for (name, x) in obj {
                let field = s["properties"]
                    .get(name)
                    .ok_or_else(|| format!("Unknown {path}.{name}"))?;
                validate(x, field, &format!("{path}.{name}"))?;
            }
            true
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("Expected {kind} at {path}"))
    }
}
