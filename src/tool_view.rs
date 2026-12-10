//! How a tool call reads in the chat: the name and one argument on the
//! head line, and the result collapsed to a few rows (one summary row for
//! JSON). Display only: nothing here changes what the model gets.

use crate::mcp::split_name;
use crate::tools::secrets;
use serde_json::{Map, Value};

/// Longest generic `key=value` argument text, in chars.
const ARG_MAX: usize = 100;
/// Plain-text lines, and the text lines of a JSON `content`, shown collapsed.
const PREVIEW: usize = 3;
/// Checklist rows shown collapsed before "… +N".
const CHECK_MAX: usize = 5;

/// One result row. The ui draws `Dim` with a plain lead, `ErrLead` with a
/// red ✗ before dim text, and `Fail` as one red line.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Dim(String),
    ErrLead(String),
    Fail(String),
}

impl Row {
    pub fn text(&self) -> &str {
        match self {
            Row::Dim(t) | Row::ErrLead(t) | Row::Fail(t) => t,
        }
    }
}

/// `mcp__obsidian__patch_note` → `obsidian · patch note`. Other names as they are.
pub fn display_name(name: &str) -> String {
    match split_name(name) {
        Some((server, tool)) => format!("{server} · {}", tool.replace('_', " ")),
        None => name.to_string(),
    }
}

/// The tool name without the `mcp__<server>__` prefix.
fn bare(name: &str) -> &str {
    split_name(name).map_or(name, |(_, tool)| tool)
}

/// What a call shows after its name. Built-in tools show their main
/// argument; `todo` shows its progress; every other tool (MCP included)
/// shows the first of path, paths, query, file, url, name, tag, else
/// compact `key=value` pairs.
pub fn arg(name: &str, args: &Value) -> String {
    let known = match name {
        "shell" => key(args, "cmd"),
        "read" | "write" | "edit" | "ls" => key(args, "path"),
        "glob" | "grep" => key(args, "pattern"),
        "web_fetch" => key(args, "url"),
        "skill" => key(args, "name"),
        "ask_user" => key(args, "question"),
        // no items list: nothing to count, the head is just `todo`
        "todo" => Some(
            args.get("items")
                .and_then(Value::as_array)
                .map_or(String::new(), |items| todo_progress(items)),
        ),
        _ => None,
    };
    // masked here too: the head line never carries a secret, whatever the caller does
    tidy(&secrets::shown(
        &known.or_else(|| generic(args)).unwrap_or_default(),
    ))
}

/// `3/5 done` from the `todo` items.
fn todo_progress(items: &[Value]) -> String {
    let done = items
        .iter()
        .filter(|i| i["done"].as_bool() == Some(true))
        .count();
    format!("{done}/{} done", items.len())
}

/// A non-empty string argument, trimmed.
fn key(args: &Value, k: &str) -> Option<String> {
    args.get(k)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn generic(args: &Value) -> Option<String> {
    if let Some(p) = key(args, "path") {
        return Some(p);
    }
    if let Some(list) = args.get("paths").and_then(Value::as_array) {
        if let Some(first) = list
            .iter()
            .find_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
        {
            let more = list.len().saturating_sub(1);
            return Some(if more > 0 {
                format!("{first} +{more}")
            } else {
                first.to_string()
            });
        }
    }
    if let Some(s) = ["query", "file", "url", "name", "tag"]
        .iter()
        .find_map(|k| key(args, k))
    {
        return Some(s);
    }
    pairs(args)
}

/// `key=value key=value`, each value short; nested values become `…`.
fn pairs(args: &Value) -> Option<String> {
    let Value::Object(m) = args else { return None };
    let text = m
        .iter()
        .map(|(k, v)| format!("{k}={}", scalar(v)))
        .collect::<Vec<_>>()
        .join(" ");
    (!text.trim().is_empty()).then(|| cut(&tidy(&text), ARG_MAX))
}

fn scalar(v: &Value) -> String {
    match v {
        // masked first, so a cut can never leave the start of a secret on screen
        Value::String(s) => cut(&tidy(&secrets::shown(s)), ARG_MAX),
        Value::Array(_) => "[…]".to_string(),
        Value::Object(_) => "{…}".to_string(),
        other => other.to_string(),
    }
}

/// Whitespace collapsed to single spaces.
fn tidy(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `s` cut to `max` chars, `…` at the end when cut.
fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{head}…")
}

/// An MCP content list (`[{"type":"text","text":…}, …]`) → its texts joined
/// by newlines. Any other text, or a list with non-text parts, is unchanged.
pub fn unwrap_content(text: &str) -> String {
    let Ok(Value::Array(parts)) = serde_json::from_str::<Value>(text.trim()) else {
        return text.to_string();
    };
    let texts: Option<Vec<&str>> = parts
        .iter()
        .map(|p| {
            if p["type"].as_str() == Some("text") {
                p["text"].as_str()
            } else {
                None
            }
        })
        .collect();
    match texts {
        Some(t) if !t.is_empty() => t.join("\n"),
        _ => text.to_string(),
    }
}

/// The text as a JSON object or array, if it is one.
fn json(text: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(text.trim()) {
        Ok(v @ (Value::Object(_) | Value::Array(_))) => Some(v),
        _ => None,
    }
}

/// Result rows when collapsed (Ctrl-O off): the checklist for a good `todo`,
/// one summary row for JSON, the first 3 lines of anything else.
pub fn collapsed(name: &str, text: &str, ok: bool) -> Vec<Row> {
    let text = unwrap_content(text);
    if name == "todo" && ok {
        return checklist(&text);
    }
    if let Some(v) = json(&text) {
        let mut rows = json_rows(name, &v);
        if !ok && !rows.iter().any(|r| matches!(r, Row::Fail(_))) {
            rows.insert(0, Row::Fail("failed".to_string()));
        }
        return rows;
    }
    plain(&text, ok, PREVIEW)
}

/// Result rows with Ctrl-O on: every line of the text. MCP content lists are
/// unwrapped and JSON is pretty-printed (see `pretty`).
pub fn expanded(text: &str, ok: bool) -> Vec<Row> {
    plain(&expanded_text(text), ok, usize::MAX)
}

/// The full text as Ctrl-O shows it: content list unwrapped, JSON pretty.
pub fn expanded_text(text: &str) -> String {
    let text = unwrap_content(text);
    json(&text).map_or(text.clone(), |v| pretty(&v))
}

/// Pretty JSON. An object with a string value that has line breaks shows
/// that value as real lines (`key:` then its lines), not as `\n` escapes.
fn pretty(v: &Value) -> String {
    let Value::Object(m) = v else {
        return to_pretty(v);
    };
    if !m
        .values()
        .any(|x| x.as_str().is_some_and(|s| s.contains('\n')))
    {
        return to_pretty(v);
    }
    let mut lines: Vec<String> = Vec::new();
    for (k, val) in m {
        match val.as_str() {
            Some(s) if s.contains('\n') => {
                lines.push(format!("{k}:"));
                lines.extend(s.lines().map(|l| format!("  {l}")));
            }
            _ => lines.push(format!("{k}: {val}")),
        }
    }
    lines.join("\n")
}

fn to_pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// The arguments of a tool as readable plain lines, for the approval and LOOP
/// popups: the path first; `oldString` as `replace:` and `newString` as
/// `with:` (the text under each), `content` as `content:`; other keys as
/// `key: value`, or `key:` over their lines. No JSON escapes: text keeps its
/// real line breaks.
pub fn field_lines(args: &Value) -> Vec<String> {
    let Value::Object(m) = args else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    // a text path goes first as a bare line; any other path is a normal field
    let path_shown = m
        .get("path")
        .and_then(Value::as_str)
        .is_some_and(|p| !p.trim().is_empty());
    if path_shown {
        out.push(m["path"].as_str().unwrap_or_default().to_string());
    }
    let labelled = [
        ("oldString", "replace:"),
        ("newString", "with:"),
        ("content", "content:"),
    ];
    for (k, label) in labelled {
        if let Some(v) = m.get(k) {
            out.push(label.to_string());
            out.extend(value_lines(v));
        }
    }
    for (k, v) in m {
        if (k == "path" && path_shown) || labelled.iter().any(|(lk, _)| lk == k) {
            continue;
        }
        let vals = value_lines(v);
        if vals.len() == 1 {
            out.push(format!("{k}: {}", vals[0]));
        } else {
            out.push(format!("{k}:"));
            out.extend(vals);
        }
    }
    out
}

/// Most bytes of an argument text the popups keep (whole lines, see `popup_text`).
const POPUP_BYTES: usize = 200 * 1024;
/// Most lines of an argument text the popups keep.
const POPUP_LINES: usize = 2000;

/// The argument text of an approval popup, ready to draw: masked and capped.
/// `hidden` = lines past the cap, not shown.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PopupText {
    pub lines: Vec<String>,
    pub hidden: usize,
}

/// Build the popup text once. Lines are capped first (by count and bytes),
/// then masked, so a secret is never cut in half: a token holds no line
/// break, and a line that does not fit is cut back to a space.
pub fn popup_text(args: &Value) -> PopupText {
    let all = field_lines(args);
    let mut kept: Vec<String> = Vec::new();
    let mut bytes = 0;
    for (i, line) in all.iter().enumerate() {
        if i == POPUP_LINES {
            return PopupText {
                lines: masked(kept),
                hidden: all.len() - i,
            };
        }
        let room = POPUP_BYTES.saturating_sub(bytes);
        if line.len() > room {
            let head = prefix_at_space(line, room);
            if !head.is_empty() {
                kept.push(head.to_string());
            }
            return PopupText {
                lines: masked(kept),
                hidden: all.len() - i,
            };
        }
        bytes += line.len() + 1;
        kept.push(line.clone());
    }
    PopupText {
        lines: masked(kept),
        hidden: 0,
    }
}

fn masked(lines: Vec<String>) -> Vec<String> {
    secrets::shown(&lines.join("\n"))
        .lines()
        .map(str::to_string)
        .collect()
}

/// The start of `line` within `room` bytes, cut back to a space (no half word).
fn prefix_at_space(line: &str, room: usize) -> &str {
    let mut end = room.min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    match line[..end].rfind(char::is_whitespace) {
        Some(i) => &line[..i],
        None => "",
    }
}

/// A value as lines: text as its lines, a list of strings one per line,
/// other lists and objects as a count.
fn value_lines(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => s.lines().map(str::to_string).collect(),
        Value::Array(a) if a.iter().all(Value::is_string) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Value::Array(a) => vec![format!("[{} items]", a.len())],
        Value::Object(o) => vec![format!("{{{} fields}}", o.len())],
        other => vec![other.to_string()],
    }
}

/// Plain lines; the first in red when the call failed.
fn plain(text: &str, ok: bool, max: usize) -> Vec<Row> {
    text.lines()
        .take(max)
        .enumerate()
        .map(|(i, l)| {
            if i == 0 && !ok {
                Row::ErrLead(l.to_string())
            } else {
                Row::Dim(l.to_string())
            }
        })
        .collect()
}

/// `[x] text` / `[ ] text` rows, at most `CHECK_MAX`, then `… +N`.
fn checklist(text: &str) -> Vec<Row> {
    let items: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut rows: Vec<Row> = items
        .iter()
        .take(CHECK_MAX)
        .map(|l| Row::Dim((*l).to_string()))
        .collect();
    if items.len() > CHECK_MAX {
        rows.push(Row::Dim(format!("… +{}", items.len() - CHECK_MAX)));
    }
    rows
}

fn json_rows(name: &str, v: &Value) -> Vec<Row> {
    match v {
        Value::Array(a) => vec![Row::Dim(format!("{} items", a.len()))],
        Value::Object(m) => object_rows(name, m),
        _ => Vec::new(),
    }
}

fn object_rows(name: &str, m: &Map<String, Value>) -> Vec<Row> {
    let str_of = |k: &str| {
        m.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let success = m.get("success").and_then(Value::as_bool);
    let error = str_of("error");
    let message = str_of("message");
    // a failure: success false, or an error text that does not say success
    if success == Some(false) || (error.is_some() && success != Some(true)) {
        let msg = error.or(message).unwrap_or("failed");
        return vec![Row::Fail(msg.lines().next().unwrap_or(msg).to_string())];
    }
    if let Some(body) = str_of("content").or_else(|| str_of("text")) {
        return body
            .lines()
            .take(PREVIEW)
            .map(|l| Row::Dim(l.to_string()))
            .collect();
    }
    if let Some(path) = str_of("path") {
        let line = if is_write(name) {
            format!("✓ saved {path}")
        } else {
            format!("✓ done {path}")
        };
        return vec![Row::Dim(line)];
    }
    if let Some(msg) = message {
        return vec![Row::Dim(format!("✓ {}", msg.lines().next().unwrap_or(msg)))];
    }
    if success == Some(true) || m.is_empty() {
        return vec![Row::Dim("✓ done".to_string())];
    }
    vec![Row::Dim(format!("{} fields", m.len()))]
}

/// Tools that change a note or file: their result says "saved".
fn is_write(name: &str) -> bool {
    let t = bare(name);
    matches!(
        t,
        "write" | "edit" | "patch" | "update" | "create" | "append"
    ) || ["write_", "patch_", "update_", "create_", "edit_", "append_"]
        .iter()
        .any(|p| t.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dim(t: &str) -> Row {
        Row::Dim(t.to_string())
    }

    #[test]
    fn name_mcp_is_server_dot_tool() {
        assert_eq!(
            display_name("mcp__obsidian__patch_note"),
            "obsidian · patch note"
        );
        assert_eq!(display_name("mcp__my_srv__get_x"), "my_srv · get x");
        assert_eq!(display_name("shell"), "shell");
        assert_eq!(display_name("todo"), "todo");
    }

    #[test]
    fn arg_mcp_prefers_path() {
        let a = json!({"newString": "## Branches", "path": "40 - Référence/AI/x.md"});
        assert_eq!(
            arg("mcp__obsidian__patch_note", &a),
            "40 - Référence/AI/x.md"
        );
    }

    #[test]
    fn arg_paths_array_shows_first_and_count() {
        let a = json!({"paths": ["a.md", "b.md", "c.md"]});
        assert_eq!(arg("mcp__obsidian__read_multiple_notes", &a), "a.md +2");
        assert_eq!(
            arg(
                "mcp__obsidian__read_multiple_notes",
                &json!({"paths": ["a.md"]})
            ),
            "a.md"
        );
    }

    #[test]
    fn arg_key_order_query_file_url_name_tag() {
        assert_eq!(arg("mcp__s__find", &json!({"tag": "t", "query": "q"})), "q");
        assert_eq!(arg("mcp__s__find", &json!({"tag": "t", "url": "u"})), "u");
        assert_eq!(arg("mcp__s__find", &json!({"tag": "t"})), "t");
    }

    #[test]
    fn arg_unknown_without_keys_is_pairs_not_json() {
        let s = arg(
            "mcp__s__do",
            &json!({"count": 3, "force": true, "opts": {"a": 1}}),
        );
        assert!(
            s.contains("count=3") && s.contains("force=true") && s.contains("opts={…}"),
            "{s}"
        );
        assert!(!s.contains('{') || s.contains("{…}"), "{s}");
    }

    #[test]
    fn arg_pairs_are_cut() {
        let long = "x".repeat(300);
        let s = arg("mcp__s__do", &json!({"blob": long}));
        assert!(
            s.ends_with('…') && s.chars().count() <= ARG_MAX,
            "{}",
            s.chars().count()
        );
    }

    #[test]
    fn arg_todo_shows_progress() {
        let a = json!({"items": [{"text": "a", "done": true}, {"text": "b"}, {"text": "c", "done": true}]});
        assert_eq!(arg("todo", &a), "2/3 done");
        // no items list: just the name, no count
        assert_eq!(arg("todo", &json!({})), "");
        assert_eq!(arg("todo", &json!({"items": []})), "0/0 done");
    }

    #[test]
    fn arg_builtin_keeps_its_main_arg() {
        assert_eq!(arg("shell", &json!({"cmd": "ls  -la"})), "ls -la");
        assert_eq!(arg("grep", &json!({"pattern": "fn main"})), "fn main");
    }

    #[test]
    fn json_success_is_done() {
        assert_eq!(
            collapsed("mcp__s__ping", r#"{"success":true}"#, true),
            vec![dim("✓ done")]
        );
    }

    #[test]
    fn json_success_with_path_on_write_says_saved() {
        let t = r#"{"success":true,"path":"40 - Référence/AI/projects/helix.md"}"#;
        assert_eq!(
            collapsed("mcp__obsidian__patch_note", t, true),
            vec![dim("✓ saved 40 - Référence/AI/projects/helix.md")]
        );
    }

    #[test]
    fn json_path_on_read_says_done_with_path() {
        let t = r#"{"success":true,"path":"a.md"}"#;
        assert_eq!(
            collapsed("mcp__obsidian__get_note_info", t, true),
            vec![dim("✓ done a.md")]
        );
    }

    #[test]
    fn json_failure_is_one_red_line() {
        let t = r#"{"success":false,"error":"no such note\nmore"}"#;
        assert_eq!(
            collapsed("mcp__s__x", t, true),
            vec![Row::Fail("no such note".to_string())]
        );
        let t = r#"{"success":false,"message":"locked"}"#;
        assert_eq!(
            collapsed("mcp__s__x", t, true),
            vec![Row::Fail("locked".to_string())]
        );
        assert_eq!(
            collapsed("mcp__s__x", r#"{"success":false}"#, true),
            vec![Row::Fail("failed".to_string())]
        );
    }

    #[test]
    fn json_message_on_success_is_not_a_failure() {
        assert_eq!(
            collapsed("mcp__s__x", r#"{"success":true,"message":"ok"}"#, true),
            vec![dim("✓ ok")]
        );
    }

    #[test]
    fn json_content_shows_three_lines() {
        let t = r#"{"content":"one\ntwo\nthree\nfour"}"#;
        assert_eq!(
            collapsed("mcp__s__x", t, true),
            vec![dim("one"), dim("two"), dim("three")]
        );
    }

    #[test]
    fn json_array_is_item_count() {
        assert_eq!(
            collapsed("mcp__s__x", "[1,2,3]", true),
            vec![dim("3 items")]
        );
        assert_eq!(collapsed("mcp__s__x", "[]", true), vec![dim("0 items")]);
    }

    #[test]
    fn json_other_object_is_field_count() {
        assert_eq!(
            collapsed("mcp__s__x", r#"{"id":5,"title":"t"}"#, true),
            vec![dim("2 fields")]
        );
    }

    #[test]
    fn mcp_content_list_is_unwrapped_first() {
        let t = r#"[{"type":"text","text":"a\nb\nc\nd"}]"#;
        assert_eq!(unwrap_content(t), "a\nb\nc\nd");
        assert_eq!(
            collapsed("mcp__s__x", t, true),
            vec![dim("a"), dim("b"), dim("c")]
        );
        // a list with a non-text part stays as it is
        let mixed = r#"[{"type":"image","data":"x"},{"type":"text","text":"a"}]"#;
        assert_eq!(unwrap_content(mixed), mixed);
    }

    #[test]
    fn plain_text_keeps_three_line_preview() {
        let t = (0..10)
            .map(|i| format!("out{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let rows = collapsed("shell", &t, true);
        assert_eq!(rows, vec![dim("out0"), dim("out1"), dim("out2")]);
    }

    #[test]
    fn plain_failure_first_line_red() {
        let rows = collapsed("shell", "boom\nmore", false);
        assert_eq!(rows, vec![Row::ErrLead("boom".to_string()), dim("more")]);
    }

    #[test]
    fn failed_json_without_fail_row_gets_one() {
        assert_eq!(
            collapsed("mcp__s__x", r#"{"id":1}"#, false),
            vec![Row::Fail("failed".to_string()), dim("1 fields")]
        );
    }

    #[test]
    fn todo_checklist_max_five_then_more() {
        let t = "[x] a\n[ ] b\n[x] c\n[ ] d\n[ ] e\n[ ] f\n[ ] g\n";
        let rows = collapsed("todo", t, true);
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0], dim("[x] a"));
        assert_eq!(rows[5], dim("… +2"));
    }

    #[test]
    fn todo_checklist_short_has_no_more() {
        assert_eq!(
            collapsed("todo", "[x] a\n[ ] b\n", true),
            vec![dim("[x] a"), dim("[ ] b")]
        );
    }

    #[test]
    fn expanded_is_every_line() {
        let t = (0..10)
            .map(|i| format!("out{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(expanded(&t, true).len(), 10);
        assert_eq!(
            expanded("x\ny", false),
            vec![Row::ErrLead("x".to_string()), dim("y")]
        );
    }

    #[test]
    fn expanded_pretty_prints_json() {
        let rows = expanded(r#"{"success":true,"n":2}"#, true);
        assert!(rows.len() > 1, "{rows:?}");
        assert_eq!(rows[0], dim("{"));
    }

    #[test]
    fn expanded_unwraps_mcp_content_list() {
        let t = r##"[{"type":"text","text":"# A\nbody"}]"##;
        assert_eq!(expanded(t, true), vec![dim("# A"), dim("body")]);
    }

    #[test]
    fn expanded_multiline_string_is_real_lines() {
        let t = r#"{"success":true,"content":"one\ntwo"}"#;
        let rows = expanded(t, true);
        assert!(rows.iter().any(|r| r.text() == "  one"), "{rows:?}");
        assert!(rows.iter().any(|r| r.text() == "  two"), "{rows:?}");
        assert!(!rows.iter().any(|r| r.text().contains("\\n")), "{rows:?}");
    }

    #[test]
    fn field_lines_patch_note_replace_and_with() {
        let a = json!({"newString": "new one\nnew two", "oldString": "old", "path": "n.md"});
        assert_eq!(
            field_lines(&a),
            vec!["n.md", "replace:", "old", "with:", "new one", "new two"]
        );
    }

    #[test]
    fn field_lines_write_note_content() {
        let a = json!({"path": "n.md", "content": "# Title\n\nbody"});
        assert_eq!(
            field_lines(&a),
            vec!["n.md", "content:", "# Title", "", "body"]
        );
    }

    #[test]
    fn field_lines_other_keys_and_lists() {
        let a = json!({"paths": ["a.md", "b.md"], "tag": "x", "count": 3, "opts": {"a": 1}});
        let l = field_lines(&a);
        assert!(
            l.contains(&"paths:".to_string())
                && l.contains(&"a.md".to_string())
                && l.contains(&"b.md".to_string()),
            "{l:?}"
        );
        assert!(
            l.contains(&"tag: x".to_string()) && l.contains(&"count: 3".to_string()),
            "{l:?}"
        );
        assert!(l.contains(&"opts: {1 fields}".to_string()), "{l:?}");
        assert!(l.iter().all(|x| !x.contains('\\')), "no escapes: {l:?}");
    }

    #[test]
    fn expanded_keeps_json_text() {
        let t = "{\n  \"success\": true\n}";
        assert_eq!(
            expanded(t, true),
            vec![dim("{"), dim("  \"success\": true"), dim("}")]
        );
    }

    fn secret() -> String {
        format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8")
    }

    #[test]
    fn secret_never_shows_a_prefix_after_the_cut() {
        // the token starts at every column around the 100-char cut and the head width
        for off in 60..110 {
            let a = json!({"blob": format!("{} {}", "y".repeat(off), secret())});
            let head = arg("mcp__s__do", &a);
            assert!(
                !head.contains("ghp") && !head.contains("a1B2"),
                "offset {off}: {head}"
            );
        }
        let a = json!({"query": secret()});
        assert!(!arg("mcp__s__find", &a).contains("ghp"));
    }

    #[test]
    fn failure_only_when_error_or_success_false() {
        assert_eq!(
            collapsed("mcp__s__x", r#"{"message":"Note saved"}"#, true),
            vec![dim("✓ Note saved")]
        );
        assert_eq!(
            collapsed("mcp__s__x", r#"{"success":false}"#, true),
            vec![Row::Fail("failed".into())]
        );
        assert_eq!(
            collapsed("mcp__s__x", r#"{"error":"nope"}"#, true),
            vec![Row::Fail("nope".into())]
        );
        // an error text with success true is not a failure
        assert_eq!(
            collapsed("mcp__s__x", r#"{"success":true,"error":"x"}"#, true),
            vec![dim("✓ done")]
        );
    }

    #[test]
    fn failed_call_with_ok_text_still_red() {
        // the tool itself failed (tool_ok false): one red row even for a plain-looking object
        let rows = collapsed("mcp__s__x", r#"{"message":"Note saved"}"#, false);
        assert_eq!(rows[0], Row::Fail("failed".into()));
    }

    #[test]
    fn write_names_match_exactly_or_by_prefix() {
        let t = r#"{"success":true,"path":"p"}"#;
        assert_eq!(
            collapsed("mcp__obsidian__write_note", t, true),
            vec![dim("✓ saved p")]
        );
        assert_eq!(
            collapsed("mcp__obsidian__patch_note", t, true),
            vec![dim("✓ saved p")]
        );
        assert_eq!(
            collapsed("mcp__s__update_x", t, true),
            vec![dim("✓ saved p")]
        );
        assert_eq!(collapsed("write", t, true), vec![dim("✓ saved p")]);
        // substring matches no longer count
        assert_eq!(
            collapsed("mcp__s__rewrite_note", t, true),
            vec![dim("✓ done p")]
        );
        assert_eq!(
            collapsed("mcp__s__save_note", t, true),
            vec![dim("✓ done p")]
        );
        assert_eq!(
            collapsed("mcp__s__get_writer", t, true),
            vec![dim("✓ done p")]
        );
    }

    #[test]
    fn field_lines_non_string_path_is_a_field() {
        assert_eq!(
            field_lines(&json!({"path": 5, "content": "x"})),
            vec!["content:", "x", "path: 5"]
        );
        // a blank path is not shown as the head line either
        assert_eq!(field_lines(&json!({"path": "  "})), vec!["path:   "]);
    }

    #[test]
    fn popup_text_caps_lines_before_masking() {
        let big: String = (0..2500).map(|i| format!("line {i}\n")).collect();
        let t = popup_text(&json!({"content": big}));
        // "content:" plus 2500 lines = 2501 lines in all
        assert_eq!(t.lines.len(), POPUP_LINES);
        assert_eq!(t.hidden, 2501 - POPUP_LINES);
    }

    #[test]
    fn popup_text_cuts_a_huge_line_at_a_space() {
        let t = popup_text(&json!({"content": "word ".repeat(100_000)}));
        assert!(
            t.lines.iter().map(String::len).sum::<usize>() <= POPUP_BYTES + 16,
            "bytes over cap"
        );
        assert!(t.lines.join("\n").ends_with("word"), "cut on a space");
        assert!(t.hidden >= 1);
    }

    #[test]
    fn popup_text_never_cuts_a_secret_at_the_byte_cap() {
        let line = format!("{} {}", "y".repeat(POPUP_BYTES - 30), secret());
        let t = popup_text(&json!({"content": line}));
        let all = t.lines.join("\n");
        assert!(
            !all.contains("ghp") && !all.contains("a1B2"),
            "prefix shown"
        );
    }

    #[test]
    fn popup_text_masks_the_whole_secret() {
        let t = popup_text(&json!({"content": format!("key {}", secret())}));
        assert!(!t.lines.join("\n").contains("ghp_"), "{:?}", t.lines);
        assert_eq!(t.hidden, 0);
    }
}
