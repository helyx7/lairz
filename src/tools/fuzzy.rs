//! Forgiving match for the `edit` tool. Small local models often send `old`
//! with the right text but slightly wrong whitespace, indentation or quotes;
//! an exact-only match then fails and the model retries again and again.
//! Strategies go from strict to loose and stop at the first that finds the
//! text; a strategy only counts when it finds exactly ONE place, so a loose
//! match never edits the wrong spot. Idea from Hermes Agent's fuzzy_match
//! (Nous Research, MIT); written anew for LairZ.

/// Where `old` was found in the file.
#[derive(Debug, PartialEq)]
pub struct Found {
    /// byte range of the file text to replace
    pub start: usize,
    pub end: usize,
    /// how it was found: "exact", "trailing spaces", "indentation", "quotes"
    pub how: &'static str,
    /// the indentation to put on `new` instead of the model's, when the
    /// match ignored indentation: (model's, file's)
    pub reindent: Option<(String, String)>,
}

/// Find the one place `old` stands for in `text`.
/// Err: a message for the model (not found, or found more than once).
pub fn find(text: &str, old: &str) -> Result<Found, String> {
    let n = text.matches(old).count();
    if n == 1 {
        let start = text.find(old).unwrap_or(0);
        return Ok(Found { start, end: start + old.len(), how: "exact", reindent: None });
    }
    if n > 1 {
        return Err(format!("`old` found {n} times (must be exactly once): add lines around it"));
    }
    let lines = line_spans(text);
    let want: Vec<&str> = old.trim_matches('\n').split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    if want.iter().all(|l| l.trim().is_empty()) {
        return Err("`old` not found".into());
    }
    let strategies: [(&'static str, fn(&str) -> String); 3] = [
        ("trailing spaces", |l| l.trim_end().to_string()),
        ("indentation", |l| l.trim().to_string()),
        ("quotes", |l| plain(l.trim())),
    ];
    for (how, norm) in strategies {
        let want_n: Vec<String> = want.iter().map(|l| norm(l)).collect();
        let have_n: Vec<String> = lines.iter().map(|&(s, e)| norm(&text[s..e])).collect();
        let hits: Vec<usize> = (0..lines.len().saturating_sub(want_n.len() - 1)).filter(|&i| have_n[i..i + want_n.len()] == want_n[..]).collect();
        match hits.len() {
            0 => continue,
            1 => {
                let first = lines[hits[0]];
                let last = lines[hits[0] + want_n.len() - 1];
                let reindent = (how != "trailing spaces").then(|| (indent_of(want[0]).to_string(), indent_of(&text[first.0..first.1]).to_string())).filter(|(m, f)| m != f);
                return Ok(Found { start: first.0, end: last.1, how, reindent });
            }
            k => return Err(format!("`old` matches {k} places once spaces/indentation are ignored: add lines around it")),
        }
    }
    Err(format!("`old` not found{}", hint(text, &lines, &want)))
}

/// Replace the found range with `new`, re-indented when the match ignored indentation.
pub fn apply(text: &str, f: &Found, new: &str) -> String {
    let new = match &f.reindent {
        Some((model, file)) => new
            .split('\n')
            .map(|l| match l.strip_prefix(model.as_str()) {
                Some(rest) if !l.trim().is_empty() => format!("{file}{rest}"),
                _ => l.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        None => new.to_string(),
    };
    // a line match covers whole lines: keep the model's leading/trailing newlines out
    let new = if f.how == "exact" { new } else { new.trim_matches('\n').to_string() };
    // keep the file's CRLF line ends when the matched lines use them
    let new = if f.how != "exact" && text[f.start..f.end].contains("\r\n") && !new.contains('\r') { new.replace('\n', "\r\n") } else { new };
    format!("{}{}{}", &text[..f.start], new, &text[f.end..])
}

/// Byte ranges of each line, without the newline (and without a `\r` before it).
fn line_spans(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c == '\n' {
            let end = if text[start..i].ends_with('\r') { i - 1 } else { i };
            out.push((start, end));
            start = i + 1;
        }
    }
    if start < text.len() {
        out.push((start, text.len()));
    }
    out
}

fn indent_of(l: &str) -> &str {
    &l[..l.len() - l.trim_start().len()]
}

/// Smart quotes, dashes and odd spaces as plain ASCII.
fn plain(l: &str) -> String {
    l.chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{2032}' => '\'',
            '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{2033}' => '"',
            '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
            '\u{a0}' | '\u{2007}' | '\u{202f}' => ' ',
            c => c,
        })
        .collect()
}

/// Lines that look like the first line of `old`, so the model can retry with the real text.
fn hint(text: &str, lines: &[(usize, usize)], want: &[&str]) -> String {
    let Some(first) = want.iter().map(|l| plain(l.trim())).find(|l| l.chars().count() >= 4) else { return String::new() };
    let near: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(_, &(s, e))| plain(text[s..e].trim()).contains(&first))
        .take(3)
        .map(|(i, &(s, e))| format!("\n  line {}: {}", i + 1, text[s..e].chars().take(160).collect::<String>()))
        .collect();
    if near.is_empty() {
        String::new()
    } else {
        format!(". Its first line is like (read the file and copy the text exactly):{}", near.concat())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(text: &str, old: &str, new: &str) -> Result<(String, &'static str), String> {
        let f = find(text, old)?;
        Ok((apply(text, &f, new), f.how))
    }

    #[test]
    fn exact_first_and_twice_is_an_error() {
        assert_eq!(edit("a b c", "b", "x").unwrap(), ("a x c".into(), "exact"));
        assert!(edit("b b", "b", "x").unwrap_err().contains("2 times"));
    }

    #[test]
    fn trailing_spaces_and_crlf() {
        let t = "fn a() {   \r\n    1\r\n}\r\n";
        let (out, how) = edit(t, "fn a() {\n    1\n}", "fn a() {\n    2\n}").unwrap();
        assert_eq!(how, "trailing spaces");
        assert_eq!(out, "fn a() {\r\n    2\r\n}\r\n");
    }

    #[test]
    fn indentation_is_moved_onto_new() {
        let t = "mod m {\n        if x {\n            go();\n        }\n}\n";
        let (out, how) = edit(t, "if x {\n    go();\n}", "if x {\n    stop();\n}").unwrap();
        assert_eq!(how, "indentation");
        assert_eq!(out, "mod m {\n        if x {\n            stop();\n        }\n}\n");
    }

    #[test]
    fn smart_quotes() {
        let t = "say(\"hi\");\n";
        let (out, how) = edit(t, "say(\u{201c}hi\u{201d});", "say(\"yo\");").unwrap();
        assert_eq!(how, "quotes");
        assert_eq!(out, "say(\"yo\");\n");
    }

    #[test]
    fn loose_match_in_two_places_is_refused() {
        let t = "  a();\nb\n    a();\n";
        assert!(edit(t, "a(); ", "z").unwrap_err().contains("2 places"));
    }

    #[test]
    fn not_found_points_at_similar_lines() {
        let e = edit("one\nlet total = 1;\nthree\n", "let total = 2;\nx", "y").unwrap_err();
        assert!(e.starts_with("`old` not found"), "{e}");
        let e = edit("one\n    let total = 1;\n", "let total = 1;\nmissing", "y").unwrap_err();
        assert!(e.contains("line 2:     let total = 1;"), "{e}");
    }

    #[test]
    fn blank_old_is_not_found() {
        assert!(edit("a\n\nb", "\n\n\n", "x").is_err());
    }
}
