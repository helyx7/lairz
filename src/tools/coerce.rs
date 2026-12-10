//! Argument repair: small models often send the right value with the wrong
//! JSON type ("42" for 42, "true" for true, a JSON text for a list). The
//! tool's own schema says what was meant, so the value is fixed before the
//! call runs instead of costing a whole extra round with the model. Only
//! clear cases are changed; anything unsure is left as the model sent it.
//! Idea from Hermes Agent's arg_coercion (Nous Research, MIT); written anew.
use serde_json::{Map, Value};

/// The schemas' `parameters` of the tool called `name`, from an OpenAI `tools` array.
pub fn params_of<'a>(tools: &'a Value, name: &str) -> Option<&'a Value> {
    tools.as_array()?.iter().find(|t| t["function"]["name"] == name).map(|t| &t["function"]["parameters"])
}

/// Fix `args` against an object schema. Returns the names of the fixed fields.
pub fn repair(args: &mut Value, schema: &Value) -> Vec<String> {
    let mut fixed = Vec::new();
    let (Some(obj), Some(props)) = (args.as_object_mut(), schema["properties"].as_object()) else { return fixed };
    for (k, v) in obj.iter_mut() {
        if let Some(p) = props.get(k) {
            if let Some(nv) = coerce(v, p) {
                *v = nv;
                fixed.push(k.clone());
            }
        }
    }
    fixed
}

/// The value `v` should have been for schema `s`, when that is clear.
fn coerce(v: &Value, s: &Value) -> Option<Value> {
    let ty = s["type"].as_str()?;
    match (ty, v) {
        ("integer", Value::String(t)) => t.trim().parse::<i64>().ok().map(Value::from),
        ("integer", Value::Number(n)) if n.is_f64() => n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e15).map(|f| Value::from(f as i64)),
        ("number", Value::String(t)) => t.trim().parse::<f64>().ok().filter(|f| f.is_finite()).and_then(|f| serde_json::Number::from_f64(f).map(Value::Number)),
        ("boolean", Value::String(t)) => match t.trim().to_ascii_lowercase().as_str() {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            _ => None,
        },
        ("string", Value::Number(_) | Value::Bool(_)) => Some(Value::String(v.to_string())),
        ("array", Value::String(t)) => match serde_json::from_str::<Value>(t.trim()) {
            Ok(Value::Array(mut a)) => {
                fix_items(&mut a, &s["items"]);
                Some(Value::Array(a))
            }
            // one plain value where a list of strings is wanted
            _ if s["items"]["type"] == "string" && !t.trim().is_empty() && !t.trim_start().starts_with('[') => Some(Value::Array(vec![v.clone()])),
            _ => None,
        },
        ("array", Value::Array(a)) => {
            let mut a = a.clone();
            fix_items(&mut a, &s["items"]).then_some(Value::Array(a))
        }
        ("object", Value::String(t)) => match serde_json::from_str::<Value>(t.trim()) {
            Ok(Value::Object(o)) => {
                let mut o = Value::Object(o);
                repair(&mut o, s);
                Some(o)
            }
            _ => None,
        },
        ("object", Value::Object(o)) => {
            let mut o = Value::Object(Map::clone(o));
            (!repair(&mut o, s).is_empty()).then_some(o)
        }
        _ => None,
    }
}

/// Fix list items in place; true when one changed.
fn fix_items(a: &mut [Value], items: &Value) -> bool {
    let mut any = false;
    for x in a.iter_mut() {
        if let Some(nx) = coerce(x, items) {
            *x = nx;
            any = true;
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({"type": "object", "properties": {
            "offset": {"type": "integer"}, "t": {"type": "number"}, "multi": {"type": "boolean"},
            "path": {"type": "string"}, "options": {"type": "array", "items": {"type": "string"}},
            "items": {"type": "array", "items": {"type": "object", "properties": {"text": {"type": "string"}, "done": {"type": "boolean"}}}},
        }})
    }

    #[test]
    fn clear_cases_are_fixed() {
        let mut a = json!({"offset": " 12", "t": "0.5", "multi": "True", "path": 7, "options": "[\"a\", \"b\"]",
            "items": "[{\"text\": \"x\", \"done\": \"false\"}]"});
        let mut fixed = repair(&mut a, &schema());
        fixed.sort();
        assert_eq!(fixed, ["items", "multi", "offset", "options", "path", "t"]);
        assert_eq!(a, json!({"offset": 12, "t": 0.5, "multi": true, "path": "7", "options": ["a", "b"], "items": [{"text": "x", "done": false}]}));
    }

    #[test]
    fn unsure_values_stay() {
        let mut a = json!({"offset": "ten", "multi": "yes", "options": "[broken", "unknown": "1", "t": "nan"});
        let before = a.clone();
        assert!(repair(&mut a, &schema()).is_empty());
        assert_eq!(a, before);
    }

    #[test]
    fn single_value_becomes_a_list_and_right_types_stay() {
        let mut a = json!({"options": "only one", "offset": 3, "multi": false});
        assert_eq!(repair(&mut a, &schema()), ["options"]);
        assert_eq!(a["options"], json!(["only one"]));
        let mut b = json!({"offset": 3.0});
        assert_eq!(repair(&mut b, &schema()), ["offset"]);
        assert_eq!(b["offset"], json!(3));
    }

    #[test]
    fn finds_params_by_name() {
        let tools = json!([{"type": "function", "function": {"name": "read", "parameters": {"type": "object"}}}]);
        assert!(params_of(&tools, "read").is_some());
        assert!(params_of(&tools, "nope").is_none());
    }
}
