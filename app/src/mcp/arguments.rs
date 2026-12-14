//! Tool arguments an agent got wrong: refused by name when the tool doesn't take them, numbers and booleans sent as
//! strings read as numbers and booleans, and serde's bare "missing field" answers given the tool's real fields and an example call.

use rmcp::model::{CallToolResult, ContentBlock as Content};
use serde_json::json;

/// rmcp answers arguments it can't read with serde's message alone ("missing field `build`"). Add the tool's real
/// fields and an example call, so an agent can fix its call without listing the tools again.
pub(crate) fn explain_arguments(
    tool: Option<&rmcp::model::Tool>,
    result: Result<rmcp::model::CallToolResponse, rmcp::ErrorData>,
) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
    let (Some(tool), Ok(rmcp::model::CallToolResponse::Complete(mut r))) = (tool, result.clone()) else {
        return result;
    };
    let Some(message) = r.content.first().and_then(|c| c.as_text()).map(|t| t.text.clone()) else {
        return result;
    };
    if r.is_error != Some(true) || !message.starts_with("failed to deserialize parameters:") {
        return result;
    }
    r.content[0] = Content::text(format!("{message}\n\n{}", arguments_help(tool)));
    Ok(rmcp::model::CallToolResponse::Complete(r))
}

/// `(tool, an argument agents sent that it doesn't take, what to use instead)`, for an argument with no counterpart to
/// read it as (those are renamed: `guesses::NAMES`). Only names seen in agents' calls.
const HINTS: &[(&str, &str, &str)] =
    &[("contact_sheet", "tile_width", "tiles are as wide as `columns` allows, so fewer columns make wider tiles.")];

/// Arguments the tool doesn't take are refused, never ignored: a misspelled or made-up argument (a `comment` on a tool
/// that has none) would otherwise do nothing without a word, and the caller would believe it had. The refusal names
/// them and lists what the tool takes.
pub(crate) fn unknown_arguments(
    tool: &rmcp::model::Tool,
    arguments: Option<&serde_json::Map<String, serde_json::Value>>,
) -> Option<rmcp::model::CallToolResponse> {
    let empty = serde_json::Map::new();
    let properties = tool.input_schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    let mut unknown: Vec<&str> =
        arguments?.keys().map(String::as_str).filter(|k| !properties.contains_key(*k)).collect();
    if unknown.is_empty() {
        return None;
    }
    unknown.sort_unstable();
    let list = unknown.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
    let hints: String = HINTS
        .iter()
        .filter(|(t, arg, _)| *t == tool.name.as_ref() && unknown.contains(arg))
        .map(|(_, arg, hint)| format!(" `{arg}`: {hint}"))
        .collect();
    let message = format!("{} doesn't take {list}.{hints}\n\n{}", tool.name, arguments_help(tool));
    Some(rmcp::model::CallToolResponse::Complete(CallToolResult::error(vec![Content::text(message)])))
}

/// Numbers and booleans sent as strings (`"500"` for an integer argument, `"false"` for a boolean) are read as numbers
/// and booleans: an agent whose copy of the tool's schema is older (one cached before a boolean setting existed sends
/// `"review_reminders": "false"`), or that quotes everything, would otherwise get "expected u32" or "expected a
/// boolean" and have to try again. Only for arguments whose schema says integer, number or boolean (and not also
/// string), and only strings that are numbers, or `true` or `false` in any case; anything else is left for the usual
/// error naming the argument.
pub(crate) fn coerce_strings(
    tool: &rmcp::model::Tool,
    arguments: Option<&mut serde_json::Map<String, serde_json::Value>>,
) {
    let Some(arguments) = arguments else { return };
    let empty = serde_json::Map::new();
    let properties = tool.input_schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    for (name, value) in arguments.iter_mut() {
        let Some(schema) = properties.get(name) else { continue };
        if let Some(kind) = numeric(schema) {
            if let Some(n) = value.as_str().and_then(|s| parse_number(s, kind)) {
                *value = n;
            }
        } else if boolean(schema) {
            if let Some(b) = value.as_str().and_then(parse_bool) {
                *value = serde_json::Value::Bool(b);
            }
        } else if schema_types(schema).contains(&"array")
            && let Some(list) = value.as_str().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
            && list.is_array()
        {
            // A list sent as its JSON text (`"[\"a\", \"b\"]"`), as agents sent contact_sheet's `names`
            *value = list;
        } else if schema_types(schema).contains(&"array")
            && let Some(kind) = schema.get("items").and_then(numeric)
            && let Some(items) = value.as_array_mut()
        {
            for item in items {
                if let Some(n) = item.as_str().and_then(|s| parse_number(s, kind)) {
                    *item = n;
                }
            }
        }
    }
}

fn schema_types(schema: &serde_json::Value) -> Vec<&str> {
    match schema.get("type") {
        Some(serde_json::Value::String(t)) => vec![t.as_str()],
        Some(serde_json::Value::Array(ts)) => ts.iter().filter_map(serde_json::Value::as_str).collect(),
        _ => vec![],
    }
}

/// `integer` or `number`, when that's what the argument is (an argument that also takes a string reads it itself).
fn numeric(schema: &serde_json::Value) -> Option<&'static str> {
    let types = schema_types(schema);
    if types.contains(&"string") {
        return None;
    }
    if types.contains(&"integer") {
        Some("integer")
    } else if types.contains(&"number") {
        Some("number")
    } else {
        None
    }
}

/// Whether the argument is a boolean (an argument that also takes a string reads it itself).
fn boolean(schema: &serde_json::Value) -> bool {
    let types = schema_types(schema);
    types.contains(&"boolean") && !types.contains(&"string")
}

fn parse_bool(s: &str) -> Option<bool> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("true") {
        Some(true)
    } else if s.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn parse_number(s: &str, kind: &str) -> Option<serde_json::Value> {
    let s = s.trim();
    if kind == "integer" {
        s.parse::<i64>().ok().map(serde_json::Value::from)
    } else {
        s.parse::<f64>().ok().filter(|f| f.is_finite()).map(serde_json::Value::from)
    }
}

/// "get_snapshot takes: build (required; integer or string): The build number…" and an example call with the
/// required fields.
fn arguments_help(tool: &rmcp::model::Tool) -> String {
    let schema = &tool.input_schema;
    let required: Vec<&str> = schema
        .get("required")
        .and_then(|r| r.as_array())
        .map(|r| r.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let empty = serde_json::Map::new();
    let properties = schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    let mut lines = vec![format!("{} takes:", tool.name)];
    let mut example = serde_json::Map::new();
    let mut fields: Vec<(&String, &serde_json::Value)> = properties.iter().collect();
    // Required first, then by name (the JSON map keeps the schema's own order).
    fields.sort_by_key(|(name, _)| (!required.contains(&name.as_str()), name.as_str()));
    for (name, property) in fields {
        let kind = property_kind(property);
        let needed = required.contains(&name.as_str());
        let description = property
            .get("description")
            .and_then(|d| d.as_str())
            .map(|d| format!(": {}", d.split_whitespace().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        lines.push(format!("- {name} ({}{kind}){description}", if needed { "required; " } else { "" }));
        if needed {
            example.insert(name.clone(), example_value(name, &kind));
        }
    }
    if properties.is_empty() {
        lines.push("- no arguments".to_string());
    }
    lines.push(format!("Example: {}", serde_json::Value::Object(example)));
    lines.join("\n")
}

/// A property's JSON type in words: "string", "integer or string", "array", or "object" when the schema names a
/// definition.
fn property_kind(property: &serde_json::Value) -> String {
    let types: Vec<String> = match property.get("type") {
        Some(serde_json::Value::String(t)) => vec![t.clone()],
        Some(serde_json::Value::Array(ts)) => ts.iter().filter_map(|t| t.as_str()).map(str::to_string).collect(),
        _ => vec![],
    };
    let types: Vec<String> = types.into_iter().filter(|t| t != "null").collect();
    if types.is_empty() { "object".to_string() } else { types.join(" or ") }
}

fn example_value(name: &str, kind: &str) -> serde_json::Value {
    match kind.split(" or ").next().unwrap_or_default() {
        "integer" | "number" => json!(8),
        "boolean" => json!(true),
        "array" => json!([]),
        "string" => json!(format!("<{name}>")),
        _ => json!({}),
    }
}
