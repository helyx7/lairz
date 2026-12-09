//! Tool calls out of a streamed answer: native OpenAI deltas (`ToolAcc`),
//! calls written as text (`from_text`), and JSON repair for weak models.
use super::ToolCall;
use serde_json::Value;

#[derive(Default)]
pub struct ToolAcc {
    calls: Vec<(String, String, String)>, // id, name, arguments text
}

impl ToolAcc {
    /// Merge one `choices[0].delta` object (arguments arrive in pieces, by `index`).
    pub fn push_delta(&mut self, delta: &Value) {
        let Some(list) = delta["tool_calls"].as_array() else { return };
        for tc in list {
            let i = tc["index"].as_u64().unwrap_or(self.calls.len().saturating_sub(1) as u64) as usize;
            while self.calls.len() <= i {
                self.calls.push(Default::default());
            }
            let slot = &mut self.calls[i];
            if let Some(id) = tc["id"].as_str().filter(|s| !s.is_empty()) {
                slot.0 = id.to_string();
            }
            if let Some(n) = tc["function"]["name"].as_str() {
                slot.1.push_str(n);
            }
            if let Some(a) = tc["function"]["arguments"].as_str() {
                slot.2.push_str(a);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    /// The calls, arguments parsed (repaired if needed). Err = text for the model.
    pub fn finish(self) -> Result<Vec<ToolCall>, String> {
        let mut out = Vec::new();
        for (i, (id, name, args)) in self.calls.into_iter().enumerate() {
            let name = name.trim().to_string();
            if name.is_empty() {
                return Err("a tool call had no tool name".into());
            }
            let args = if args.trim().is_empty() {
                Value::Object(Default::default())
            } else {
                match repair_json(&args) {
                    Some(v) if v.is_object() => v,
                    _ => return Err(format!("arguments for `{name}` are not valid JSON: {}", short(&args))),
                }
            };
            let id = if id.is_empty() { format!("call-{i}") } else { id };
            out.push(ToolCall { id, name, args });
        }
        Ok(out)
    }
}

fn short(s: &str) -> String {
    let t: String = s.chars().take(120).collect();
    if t.len() < s.len() { format!("{t}…") } else { t }
}

/// Parse JSON, fixing what small models get wrong: single quotes, trailing
/// commas, unclosed strings / brackets. None if still not JSON.
pub fn repair_json(s: &str) -> Option<Value> {
    let s = s.trim();
    if let Ok(v) = serde_json::from_str(s) {
        return Some(v);
    }
    let mut out = String::with_capacity(s.len() + 8);
    let mut stack = Vec::new();
    let mut chars = s.chars().peekable();
    let mut in_str: Option<char> = None; // quote char of the open string
    while let Some(c) = chars.next() {
        if let Some(q) = in_str {
            match c {
                '\\' => {
                    out.push(c);
                    if let Some(n) = chars.next() {
                        out.push(n);
                    }
                }
                c if c == q => {
                    out.push('"');
                    in_str = None;
                }
                '"' => out.push_str("\\\""), // a double quote inside a single-quoted string
                c => out.push(c),
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                out.push('"');
                in_str = Some(c);
            }
            '{' | '[' => {
                stack.push(if c == '{' { '}' } else { ']' });
                out.push(c);
            }
            '}' | ']' => {
                trim_comma(&mut out);
                stack.pop();
                out.push(c);
            }
            c => out.push(c),
        }
    }
    if in_str.is_some() {
        out.push('"');
    }
    trim_comma(&mut out);
    while let Some(c) = stack.pop() {
        out.push(c);
    }
    serde_json::from_str(&out).ok()
}

fn trim_comma(out: &mut String) {
    let t = out.trim_end().len();
    out.truncate(t);
    if out.ends_with(',') {
        out.pop();
    }
}

/// Calls a model wrote as text instead of native tool calls:
/// `<tool_call>{json}</tool_call>` or a ```json block with name + arguments.
pub fn from_text(text: &str) -> Vec<ToolCall> {
    let mut found: Vec<(usize, &str)> = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find("<tool_call>") {
        let start = from + i + "<tool_call>".len();
        let end = text[start..].find("</tool_call>").map(|e| start + e).unwrap_or(text.len());
        found.push((start, &text[start..end]));
        from = end;
    }
    let mut from = 0;
    while let Some(i) = text[from..].find("```") {
        let open = from + i + 3;
        let Some(nl) = text[open..].find('\n') else { break };
        let lang = text[open..open + nl].trim();
        let body = open + nl + 1;
        let Some(close) = text[body..].find("```") else { break };
        if lang.is_empty() || lang == "json" {
            found.push((body, &text[body..body + close]));
        }
        from = body + close + 3;
    }
    found.sort_by_key(|f| f.0);
    found
        .into_iter()
        .filter_map(|(_, body)| {
            let v = repair_json(body)?;
            let name = v["name"].as_str()?.to_string();
            let args = match &v["arguments"] {
                Value::Object(_) => v["arguments"].clone(),
                Value::String(s) => repair_json(s).filter(|a| a.is_object())?,
                _ => return None,
            };
            Some((name, args))
        })
        .enumerate()
        .map(|(i, (name, args))| ToolCall { id: format!("text-{i}"), name, args })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn acc_merges_split_args() {
        let mut acc = ToolAcc::default();
        acc.push_delta(&json!({"tool_calls": [{"index": 0, "id": "a", "type": "function", "function": {"name": "shell", "arguments": "{\"cmd\":"}}]}));
        acc.push_delta(&json!({"tool_calls": [{"index": 0, "function": {"arguments": "\"ls\"}"}}]}));
        acc.push_delta(&json!({"tool_calls": [{"index": 1, "id": "b", "function": {"name": "read", "arguments": "{\"path\":\"x\"}"}}]}));
        acc.push_delta(&json!({"content": "ignored"}));
        let calls = acc.finish().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!((calls[0].id.as_str(), calls[0].name.as_str()), ("a", "shell"));
        assert_eq!(calls[0].args["cmd"], "ls");
        assert_eq!((calls[1].id.as_str(), calls[1].args["path"].as_str()), ("b", Some("x")));
    }

    #[test]
    fn acc_repairs_or_errors() {
        let mut acc = ToolAcc::default();
        acc.push_delta(&json!({"tool_calls": [{"index": 0, "id": "a", "function": {"name": "read", "arguments": "{'path': 'x',"}}]}));
        assert_eq!(acc.finish().unwrap()[0].args["path"], "x");
        let mut acc = ToolAcc::default();
        acc.push_delta(&json!({"tool_calls": [{"index": 0, "id": "a", "function": {"name": "read", "arguments": "%%%"}}]}));
        let e = acc.finish().unwrap_err();
        assert!(e.contains("read") && e.contains("JSON"), "{e}");
        // no name: an error too
        let mut acc = ToolAcc::default();
        acc.push_delta(&json!({"tool_calls": [{"index": 0, "id": "a", "function": {"arguments": "{}"}}]}));
        assert!(acc.finish().is_err());
        // empty arguments = {}
        let mut acc = ToolAcc::default();
        acc.push_delta(&json!({"tool_calls": [{"index": 0, "id": "a", "function": {"name": "server_status", "arguments": ""}}]}));
        assert_eq!(acc.finish().unwrap()[0].args, json!({}));
    }

    #[test]
    fn acc_missing_id_gets_one() {
        let mut acc = ToolAcc::default();
        acc.push_delta(&json!({"tool_calls": [{"index": 0, "function": {"name": "ls", "arguments": "{}"}}]}));
        assert!(!acc.finish().unwrap()[0].id.is_empty());
    }

    #[test]
    fn repair_cases() {
        assert_eq!(repair_json("{'a': 1,}"), Some(json!({"a": 1})));
        assert_eq!(repair_json("{\"a\": [1, 2"), Some(json!({"a": [1, 2]})));
        assert_eq!(repair_json("{\"a\": \"it's"), Some(json!({"a": "it's"})));
        assert_eq!(repair_json("{\"cmd\": \"echo 'x', y\"}"), Some(json!({"cmd": "echo 'x', y"})));
        assert_eq!(repair_json("garbage"), None);
    }

    #[test]
    fn from_text_tag() {
        let t = "I'll look.\n<tool_call>\n{\"name\": \"ls\", \"arguments\": {\"path\": \"src\"}}\n</tool_call>";
        let c = from_text(t);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].id.as_str(), c[0].name.as_str()), ("text-0", "ls"));
        assert_eq!(c[0].args["path"], "src");
    }

    #[test]
    fn from_text_fence() {
        let t = "```json\n{\"name\": \"read\", \"arguments\": {\"path\": \"a\"}}\n```\nand\n<tool_call>{\"name\":\"ls\",\"arguments\":{}}</tool_call>";
        let c = from_text(t);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].name.as_str(), c[1].id.as_str()), ("read", "text-1"));
    }

    #[test]
    fn from_text_ignores_prose() {
        assert!(from_text("use {} in format strings, e.g. {\"a\": 1}").is_empty());
        assert!(from_text("```json\n{\"name\": \"x\"}\n```").is_empty(), "no arguments key: not a call");
    }
}
