//! Tool schemas as every MCP client and directory can read them. schemars writes `$ref`s into `$defs`, enums as
//! `oneOf` of `const`s, optional enums as `anyOf` with `null`, and nothing at all for a free-form value. Some clients
//! refuse those, and directories flag them ("Add a type to this parameter"). Each tool's input and output schema is
//! rewritten once, when the router is built: references inlined, `$defs` dropped, enums as `type` + `enum` (their
//! descriptions folded into the property's), optional values as a type list with `null`, and a `type` on every
//! property.

use std::sync::Arc;

use serde_json::{Map, Value, json};

/// Rewrite every tool's schemas in a router.
pub fn normalize_router<S>(router: &mut rmcp::handler::server::router::tool::ToolRouter<S>) {
    for route in router.map.values_mut() {
        let mut input = normalize_object(&route.attr.input_schema);
        // Unknown arguments are refused (`mcp::unknown_arguments`); the schema says so up front.
        input.insert("additionalProperties".into(), json!(false));
        route.attr.input_schema = Arc::new(input);
        if let Some(out) = &route.attr.output_schema {
            route.attr.output_schema = Some(Arc::new(normalize_object(out)));
        }
    }
}

fn normalize_object(schema: &Map<String, Value>) -> Map<String, Value> {
    let root = Value::Object(schema.clone());
    let defs = root.get("$defs").or_else(|| root.get("definitions")).cloned().unwrap_or(Value::Null);
    let mut out = normalize(&root, &defs, 0);
    if let Value::Object(m) = &mut out {
        m.remove("$defs");
        m.remove("definitions");
        m.entry("type").or_insert_with(|| json!("object"));
        return m.clone();
    }
    schema.clone()
}

/// The definition a `$ref` names (`#/$defs/Name`).
fn lookup<'a>(defs: &'a Value, reference: &str) -> Option<&'a Value> {
    let name = reference.rsplit('/').next()?;
    defs.get(name)
}

/// The JSON type of a constant.
fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// A list of types, as one string when there's one.
fn types(mut list: Vec<String>) -> Value {
    list.sort_by_key(|t| t == "null");
    list.dedup();
    if list.len() == 1 { json!(list[0]) } else { json!(list) }
}

fn merge_description(target: &mut Map<String, Value>, extra: &str) {
    if extra.is_empty() {
        return;
    }
    let joined = match target.get("description").and_then(Value::as_str) {
        Some(d) if !d.is_empty() => format!("{d} {extra}"),
        _ => extra.to_string(),
    };
    target.insert("description".into(), json!(joined));
}

fn normalize(node: &Value, defs: &Value, depth: usize) -> Value {
    if depth > 32 {
        return node.clone();
    }
    let Value::Object(map) = node else { return node.clone() };
    // A reference: the definition, with the referring schema's own keys (its description) on top.
    if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
        let mut resolved = match lookup(defs, reference).map(|d| normalize(d, defs, depth + 1)) {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        // The definition's own description (an enum's notes on each value) follows the referring one.
        let inner = resolved.remove("description").and_then(|d| d.as_str().map(str::to_string));
        for (k, v) in map {
            if k != "$ref" {
                resolved.insert(k.clone(), normalize(v, defs, depth + 1));
            }
        }
        if let Some(d) = inner {
            merge_description(&mut resolved, &d);
        }
        return Value::Object(resolved);
    }
    let mut out = Map::new();
    for (k, v) in map {
        match k.as_str() {
            "properties" => {
                let props: Map<String, Value> = v
                    .as_object()
                    .map(|p| p.iter().map(|(n, s)| (n.clone(), typed(normalize(s, defs, depth + 1)))).collect())
                    .unwrap_or_default();
                out.insert(k.clone(), Value::Object(props));
            }
            "items" | "additionalProperties" if v.is_object() => {
                out.insert(k.clone(), typed(normalize(v, defs, depth + 1)));
            }
            "oneOf" | "anyOf" => {}
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    let variants = map.get("oneOf").or_else(|| map.get("anyOf")).and_then(Value::as_array);
    if let Some(variants) = variants {
        let variants: Vec<Value> = variants.iter().map(|v| normalize(v, defs, depth + 1)).collect();
        fold_variants(&mut out, &variants);
    }
    Value::Object(out)
}

/// `oneOf`/`anyOf` folded into one schema: constants (and `null`) into `type` + `enum`, one real schema plus `null`
/// into that schema with `null` added to its type. Anything else keeps the first variant's shape, so a client still
/// sees a typed property.
fn fold_variants(out: &mut Map<String, Value>, variants: &[Value]) {
    let is_null = |v: &Value| v.get("type") == Some(&json!("null"));
    let constants: Option<Vec<(Value, Option<String>)>> = variants
        .iter()
        .map(|v| {
            if let Some(c) = v.get("const") {
                Some((c.clone(), v.get("description").and_then(Value::as_str).map(str::to_string)))
            } else if is_null(v) {
                Some((Value::Null, None))
            } else {
                None
            }
        })
        .collect();
    let constants = constants.or_else(|| {
        // Also plain enums (`{"type": "string", "enum": [...]}`) and null.
        let mut all = Vec::new();
        for v in variants {
            if is_null(v) {
                all.push((Value::Null, None));
            } else {
                for e in v.get("enum")?.as_array()? {
                    all.push((e.clone(), None));
                }
            }
        }
        Some(all).filter(|a| !a.is_empty())
    });
    if let Some(constants) = constants {
        let kinds: Vec<String> = constants.iter().map(|(c, _)| type_of(c).to_string()).collect();
        out.insert("type".into(), types(kinds));
        out.insert("enum".into(), Value::Array(constants.iter().map(|(c, _)| c.clone()).collect()));
        let notes: Vec<String> = constants
            .iter()
            .filter_map(|(c, d)| {
                d.as_ref().map(|d| format!("`{}`: {}", c.as_str().unwrap_or_default(), d.trim_end_matches('.')))
            })
            .collect();
        if !notes.is_empty() {
            merge_description(out, &format!("{}.", notes.join("; ")));
        }
        return;
    }
    let real: Vec<&Value> = variants.iter().filter(|v| !is_null(v)).collect();
    let nullable = real.len() < variants.len();
    if let Some(Value::Object(first)) = real.first() {
        for (k, v) in first {
            if k == "description" {
                if let Some(d) = v.as_str() {
                    merge_description(out, d);
                }
            } else {
                out.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }
    if nullable {
        let mut list: Vec<String> = match out.get("type") {
            Some(Value::String(t)) => vec![t.clone()],
            Some(Value::Array(ts)) => ts.iter().filter_map(|t| t.as_str().map(str::to_string)).collect(),
            _ => vec!["object".to_string()],
        };
        list.push("null".to_string());
        if let Some(Value::Array(e)) = out.get_mut("enum")
            && !e.contains(&Value::Null)
        {
            e.push(Value::Null);
        }
        out.insert("type".into(), types(list));
    }
}

/// A property schema with a `type`: from its constants or enum when it has them, `object` for a free-form value
/// (an object of anything is what those carry).
fn typed(schema: Value) -> Value {
    let Value::Object(mut m) = schema else {
        // `true` (anything): an object of anything.
        return json!({ "type": "object" });
    };
    if !m.contains_key("type") {
        let t = if let Some(c) = m.get("const") {
            json!(type_of(c))
        } else if let Some(Value::Array(e)) = m.get("enum") {
            types(e.iter().map(|v| type_of(v).to_string()).collect())
        } else if m.contains_key("properties") {
            json!("object")
        } else if m.contains_key("items") {
            json!("array")
        } else {
            json!("object")
        };
        m.insert("type".into(), t);
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inlines_refs_and_folds_enums() {
        let schema = json!({
            "type": "object",
            "properties": {
                "role": { "$ref": "#/$defs/Role", "description": "The role." },
                "kind": { "anyOf": [{ "$ref": "#/$defs/Kind" }, { "type": "null" }] },
                "config": { "description": "visualci.yml as JSON." },
                "build": { "type": ["integer", "string"] },
                "tags": { "type": "array", "items": { "$ref": "#/$defs/Kind" } }
            },
            "$defs": {
                "Role": { "oneOf": [
                    { "const": "read", "description": "Looks only." },
                    { "const": "admin", "description": "Everything." }
                ] },
                "Kind": { "type": "string", "enum": ["bug", "idea"] }
            }
        });
        let out = normalize_object(schema.as_object().unwrap());
        let p = &out["properties"];
        assert!(out.get("$defs").is_none());
        assert_eq!(p["role"]["type"], "string");
        assert_eq!(p["role"]["enum"], json!(["read", "admin"]));
        assert_eq!(p["role"]["description"], "The role. `read`: Looks only; `admin`: Everything.");
        assert_eq!(p["kind"]["type"], json!(["string", "null"]));
        assert_eq!(p["kind"]["enum"], json!(["bug", "idea", null]));
        assert_eq!(p["config"]["type"], "object");
        assert_eq!(p["build"]["type"], json!(["integer", "string"]));
        assert_eq!(p["tags"]["items"]["enum"], json!(["bug", "idea"]));
        assert!(!serde_json::to_string(&out).unwrap().contains("$ref"));
    }
}
