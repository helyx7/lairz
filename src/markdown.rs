//! Markdown → styled terminal lines for assistant answers.
//!
//! Hand-made and line based (no parser crate): headings, lists (nested,
//! numbered, task boxes), quotes, rules, fenced code, tables, and inline
//! **bold**, *italic*, `code`, ~~strike~~ and [links](url). Unclosed
//! markers stay as typed, so a half-streamed answer never jumps around.
//! Every line fits in `w` display columns.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Colors the renderer uses (the chat passes the theme's).
#[derive(Clone, Copy)]
pub struct Palette {
    pub fg: Color,
    pub strong: Color,
    pub accent: Color,
    pub dim: Color,
    pub rule: Color,
    pub code: Color,
}

/// One styled piece of inline text.
#[derive(Clone, Debug, PartialEq)]
struct Seg {
    text: String,
    style: Style,
}

/// Render `text` to lines of at most `w` columns.
pub fn render(text: &str, w: usize, p: &Palette) -> Vec<Line<'static>> {
    let w = w.max(8);
    let base = Style::default().fg(p.fg);
    let src: Vec<&str> = text.split('\n').collect();
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let raw = src[i];
        let t = raw.trim_start();
        // fenced code: until the closing fence (or the end, while streaming)
        if let Some(fence) = fence_of(t) {
            let lang = t[fence.len()..].trim();
            let bar = Style::default().fg(p.rule);
            out.push(Line::from(vec![
                Span::styled("╭─", bar),
                Span::styled(if lang.is_empty() { String::new() } else { format!(" {lang} ") }, Style::default().fg(p.dim)),
            ]));
            i += 1;
            while i < src.len() && !src[i].trim_start().starts_with(fence) {
                for piece in hard_split(&expand_tabs(src[i]), w.saturating_sub(2)) {
                    out.push(Line::from(vec![Span::styled("│ ", bar), Span::styled(piece, Style::default().fg(p.code))]));
                }
                i += 1;
            }
            out.push(Line::from(Span::styled("╰─", bar)));
            i += 1; // the closing fence
            continue;
        }
        // table: a header row followed by a |---|---| row
        if is_table_row(t) && src.get(i + 1).is_some_and(|n| is_table_sep(n.trim())) {
            let mut rows = vec![split_row(t)];
            i += 2;
            while i < src.len() && is_table_row(src[i].trim()) {
                rows.push(split_row(src[i].trim()));
                i += 1;
            }
            out.extend(table(&rows, w, p));
            continue;
        }
        if t.is_empty() {
            out.push(Line::from(""));
        } else if is_rule(t) {
            out.push(Line::from(Span::styled("─".repeat(w.min(48)), Style::default().fg(p.rule))));
        } else if let Some((level, body)) = heading(t) {
            let st = match level {
                1 => Style::default().fg(p.accent).add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                2 => Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                _ => Style::default().fg(p.strong).add_modifier(Modifier::BOLD),
            };
            out.extend(wrap_segs(&inline(body, st, p), w, Vec::new(), Vec::new()));
        } else if let Some(body) = t.strip_prefix('>') {
            let body = body.strip_prefix(' ').unwrap_or(body);
            let bar = || vec![Span::styled("▎ ", Style::default().fg(p.dim))];
            let st = base.add_modifier(Modifier::ITALIC);
            out.extend(wrap_segs(&inline(body, st, p), w, bar(), bar()));
        } else if let Some((indent, mark, body)) = list_item(raw) {
            let pad = " ".repeat(indent);
            let lead = format!("{pad}{mark} ");
            let cont = " ".repeat(lead.width());
            out.extend(wrap_segs(
                &inline(body, base, p),
                w,
                vec![Span::styled(lead, Style::default().fg(p.accent))],
                vec![Span::raw(cont)],
            ));
        } else {
            out.extend(wrap_segs(&inline(t, base, p), w, Vec::new(), Vec::new()));
        }
        i += 1;
    }
    out
}

fn fence_of(t: &str) -> Option<&'static str> {
    if t.starts_with("```") {
        Some("```")
    } else if t.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

fn expand_tabs(s: &str) -> String {
    s.replace('\t', "    ")
}

/// `---`, `***`, `___` (spaces allowed), at least three marks.
fn is_rule(t: &str) -> bool {
    let c: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    c.len() >= 3 && (c.chars().all(|x| x == '-') || c.chars().all(|x| x == '*') || c.chars().all(|x| x == '_'))
}

fn heading(t: &str) -> Option<(usize, &str)> {
    let n = t.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&n) {
        return None;
    }
    let rest = &t[n..];
    if rest.is_empty() {
        return Some((n, ""));
    }
    rest.strip_prefix(' ').map(|b| (n, b.trim().trim_end_matches('#').trim_end()))
}

/// A list item: (indent columns, mark to draw, text).
fn list_item(raw: &str) -> Option<(usize, String, &str)> {
    let lead = raw.len() - raw.trim_start().len();
    let t = &raw[lead..];
    let depth = expand_tabs(&raw[..lead]).len() / 2;
    let indent = depth * 2;
    for m in ["- ", "* ", "+ "] {
        if let Some(body) = t.strip_prefix(m) {
            let body = body.trim_start();
            for (box_, mark) in [("[ ] ", "☐"), ("[x] ", "☑"), ("[X] ", "☑")] {
                if let Some(b) = body.strip_prefix(box_) {
                    return Some((indent, mark.into(), b));
                }
            }
            let mark = ["•", "◦", "▪"][depth.min(2)];
            return Some((indent, mark.into(), body));
        }
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=9).contains(&digits) {
        let rest = &t[digits..];
        for sep in [". ", ") "] {
            if let Some(body) = rest.strip_prefix(sep) {
                return Some((indent, format!("{}.", &t[..digits]), body.trim_start()));
            }
        }
    }
    None
}

// ---------- inline ----------

/// Does `marker` appear again in `rest` (a closing marker exists)?
fn closes(rest: &[char], marker: &[char]) -> bool {
    rest.windows(marker.len()).any(|w| w == marker)
}

/// Inline markup to styled pieces. `base` is the style of plain text.
fn inline(s: &str, base: Style, p: &Palette) -> Vec<Seg> {
    let c: Vec<char> = s.chars().collect();
    let mut segs: Vec<Seg> = Vec::new();
    let mut buf = String::new();
    let (mut bold, mut ital, mut strike) = (false, false, false);
    let style_now = |bold: bool, ital: bool, strike: bool| {
        let mut st = base;
        if bold {
            st = st.fg(p.strong).add_modifier(Modifier::BOLD);
        }
        if ital {
            st = st.add_modifier(Modifier::ITALIC);
        }
        if strike {
            st = st.add_modifier(Modifier::CROSSED_OUT);
        }
        st
    };
    let flush = |buf: &mut String, segs: &mut Vec<Seg>, st: Style| {
        if !buf.is_empty() {
            segs.push(Seg { text: std::mem::take(buf), style: st });
        }
    };
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        let prev = if i > 0 { c[i - 1] } else { ' ' };
        let next = c.get(i + 1).copied().unwrap_or(' ');
        let st = style_now(bold, ital, strike);
        // escapes
        if ch == '\\' && next.is_ascii_punctuation() {
            buf.push(next);
            i += 2;
            continue;
        }
        // `code`
        if ch == '`' {
            let ticks = c[i..].iter().take_while(|&&x| x == '`').count();
            let marker: Vec<char> = vec!['`'; ticks];
            if let Some(end) = (i + ticks..c.len().saturating_sub(ticks - 1)).find(|&j| c[j..j + ticks] == marker[..] && c.get(j + ticks) != Some(&'`')) {
                flush(&mut buf, &mut segs, st);
                let code: String = c[i + ticks..end].iter().collect();
                let code = if ticks > 1 { code.trim().to_string() } else { code };
                segs.push(Seg { text: code, style: Style::default().fg(p.code) });
                i = end + ticks;
                continue;
            }
        }
        // [text](url)
        if ch == '[' {
            if let Some(close) = c[i + 1..].iter().position(|&x| x == ']').map(|k| i + 1 + k) {
                if c.get(close + 1) == Some(&'(') {
                    if let Some(end) = c[close + 2..].iter().position(|&x| x == ')').map(|k| close + 2 + k) {
                        flush(&mut buf, &mut segs, st);
                        let label: String = c[i + 1..close].iter().collect();
                        let url: String = c[close + 2..end].iter().collect();
                        segs.extend(inline(&label, st.fg(p.accent).add_modifier(Modifier::UNDERLINED), p));
                        if !url.is_empty() && url != label {
                            segs.push(Seg { text: format!(" ({url})"), style: Style::default().fg(p.dim) });
                        }
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        // **bold** / __bold__
        if (ch == '*' || ch == '_') && next == ch {
            let m = [ch, ch];
            let word_inner = ch == '_' && !bold && !open_ok(prev);
            let opening = !bold && !next_at(&c, i + 2).is_whitespace() && closes(&c[i + 2..], &m);
            let closing = bold && !prev.is_whitespace();
            if !word_inner && (opening || closing) {
                flush(&mut buf, &mut segs, st);
                bold = !bold;
                i += 2;
                continue;
            }
        }
        // ~~strike~~
        if ch == '~' && next == '~' {
            let opening = !strike && closes(&c[i + 2..], &['~', '~']);
            if opening || strike {
                flush(&mut buf, &mut segs, st);
                strike = !strike;
                i += 2;
                continue;
            }
        }
        // *italic* / _italic_ (not inside words for _)
        if ch == '*' || ch == '_' {
            let inner = ch == '_' && (prev.is_alphanumeric() && next.is_alphanumeric());
            let opening = !ital && !next.is_whitespace() && next != ch && closes(&c[i + 1..], &[ch]) && !(ch == '_' && !open_ok(prev));
            let closing = ital && !prev.is_whitespace() && !(ch == '_' && next.is_alphanumeric());
            if !inner && (opening || closing) {
                flush(&mut buf, &mut segs, st);
                ital = !ital;
                i += 1;
                continue;
            }
        }
        buf.push(ch);
        i += 1;
    }
    let st = style_now(bold, ital, strike);
    flush(&mut buf, &mut segs, st);
    segs
}

/// `_` opens emphasis only after a space or an opening bracket/quote
/// (so `snake_case`, `__init__.py` and `a/__b__` stay as typed).
fn open_ok(prev: char) -> bool {
    prev.is_whitespace() || "([{\"'".contains(prev)
}

fn next_at(c: &[char], i: usize) -> char {
    c.get(i).copied().unwrap_or(' ')
}

// ---------- wrapping ----------

/// Word-wrap styled pieces to `w` columns; `first` / `rest` are the
/// prefixes of the first and the following lines (list marks, quote bars).
fn wrap_segs(segs: &[Seg], w: usize, first: Vec<Span<'static>>, rest: Vec<Span<'static>>) -> Vec<Line<'static>> {
    let pw = |v: &Vec<Span<'static>>| v.iter().map(|s| s.content.width()).sum::<usize>();
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut cur: Vec<Span<'static>> = first.clone();
    let mut avail = w.saturating_sub(pw(&first)).max(1);
    let rest_avail = w.saturating_sub(pw(&rest)).max(1);
    let mut lw = 0usize;
    let mut pending_space = false;
    // words: (text, style, space before)
    let mut words: Vec<(String, Style, bool)> = Vec::new();
    let mut space = false;
    for s in segs {
        let mut word = String::new();
        for ch in s.text.chars() {
            if ch == ' ' {
                if !word.is_empty() {
                    words.push((std::mem::take(&mut word), s.style, space));
                }
                space = true;
            } else {
                word.push(ch);
            }
        }
        if !word.is_empty() {
            words.push((word, s.style, space));
            space = false;
        }
    }
    let push_line = |cur: &mut Vec<Span<'static>>, lines: &mut Vec<Line<'static>>| {
        lines.push(Line::from(std::mem::take(cur)));
    };
    for (word, st, sp) in words {
        let ww = word.width();
        let need = if lw > 0 && sp { ww + 1 } else { ww };
        if lw > 0 && lw + need > avail {
            push_line(&mut cur, &mut lines);
            cur = rest.clone();
            avail = rest_avail;
            lw = 0;
        } else if lw > 0 && sp {
            pending_space = true;
        }
        if std::mem::take(&mut pending_space) {
            cur.push(Span::raw(" "));
            lw += 1;
        }
        if ww > avail {
            // over-long word: hard split
            for piece in hard_split(&word, avail) {
                let pw2 = piece.width();
                if lw > 0 && lw + pw2 > avail {
                    push_line(&mut cur, &mut lines);
                    cur = rest.clone();
                    avail = rest_avail;
                    lw = 0;
                }
                lw += pw2;
                cur.push(Span::styled(piece, st));
            }
        } else {
            lw += ww;
            cur.push(Span::styled(word, st));
        }
    }
    if lw > 0 || lines.is_empty() {
        push_line(&mut cur, &mut lines);
    }
    lines
}

/// Split into pieces of at most `w` columns (no word logic).
fn hard_split(s: &str, w: usize) -> Vec<String> {
    let w = w.max(1);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cw = 0;
    for ch in s.chars() {
        let x = ch.width().unwrap_or(0);
        if cw + x > w && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            cw = 0;
        }
        cur.push(ch);
        cw += x;
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
}

// ---------- tables ----------

fn is_table_row(t: &str) -> bool {
    t.starts_with('|') && t.len() > 1
}

fn is_table_sep(t: &str) -> bool {
    is_table_row(t) && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) && t.contains('-')
}

fn split_row(t: &str) -> Vec<String> {
    let t = t.trim().trim_start_matches('|');
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').map(|c| c.trim().to_string()).collect()
}

fn table(rows: &[Vec<String>], w: usize, p: &Palette) -> Vec<Line<'static>> {
    let base = Style::default().fg(p.fg);
    let ncol = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let cells: Vec<Vec<Vec<Seg>>> = rows
        .iter()
        .enumerate()
        .map(|(ri, r)| {
            (0..ncol)
                .map(|ci| {
                    let st = if ri == 0 { base.fg(p.strong).add_modifier(Modifier::BOLD) } else { base };
                    inline(r.get(ci).map(String::as_str).unwrap_or(""), st, p)
                })
                .collect()
        })
        .collect();
    let width = |segs: &Vec<Seg>| segs.iter().map(|s| s.text.width()).sum::<usize>();
    let mut cols: Vec<usize> = (0..ncol).map(|ci| cells.iter().map(|r| width(&r[ci])).max().unwrap_or(0).max(1)).collect();
    let sep = Style::default().fg(p.rule);
    // shrink the widest columns until the row fits (cells wrap inside)
    let total = |cols: &Vec<usize>| cols.iter().sum::<usize>() + 3 * ncol.saturating_sub(1);
    while total(&cols) > w {
        let (k, &m) = cols.iter().enumerate().max_by_key(|(_, &c)| c).unwrap();
        if m <= 4 {
            break;
        }
        cols[k] = m - 1;
    }
    if total(&cols) > w {
        // too many columns: one "a · b · c" line per row
        let mut out = Vec::new();
        for r in &cells {
            let mut segs = Vec::new();
            for (ci, c) in r.iter().enumerate() {
                if ci > 0 {
                    segs.push(Seg { text: " · ".into(), style: sep });
                }
                segs.extend(c.iter().cloned());
            }
            out.extend(wrap_segs(&segs, w, Vec::new(), Vec::new()));
        }
        return out;
    }
    let mut out = Vec::new();
    for (ri, r) in cells.iter().enumerate() {
        let wrapped: Vec<Vec<Line<'static>>> = r.iter().zip(&cols).map(|(c, &cw)| wrap_segs(c, cw, Vec::new(), Vec::new())).collect();
        let h = wrapped.iter().map(|l| l.len()).max().unwrap_or(1);
        for row in 0..h {
            let mut spans: Vec<Span<'static>> = Vec::new();
            for (ci, cw) in cols.iter().enumerate() {
                if ci > 0 {
                    spans.push(Span::styled(" │ ", sep));
                }
                let line = wrapped[ci].get(row);
                let used: usize = line.map(|l| l.spans.iter().map(|s| s.content.width()).sum()).unwrap_or(0);
                if let Some(l) = line {
                    spans.extend(l.spans.iter().cloned());
                }
                if ci + 1 < ncol {
                    spans.push(Span::raw(" ".repeat(cw.saturating_sub(used))));
                }
            }
            out.push(Line::from(spans));
        }
        if ri == 0 {
            let s: Vec<String> = cols.iter().map(|&c| "─".repeat(c)).collect();
            out.push(Line::from(Span::styled(s.join("─┼─"), sep)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Palette = Palette {
        fg: Color::White,
        strong: Color::White,
        accent: Color::Red,
        dim: Color::Gray,
        rule: Color::DarkGray,
        code: Color::Yellow,
    };

    fn plain(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>()).collect()
    }

    fn text_of(s: &str) -> String {
        plain(&render(s, 80, &P)).join("\n")
    }

    #[test]
    fn markers_are_hidden() {
        assert_eq!(text_of("Here is **bold**, *it*, `code` and ~~gone~~."), "Here is bold, it, code and gone.");
        assert_eq!(text_of("# Title"), "Title");
        assert_eq!(text_of("### Small ###"), "Small");
        assert_eq!(text_of("> quoted"), "▎ quoted");
    }

    #[test]
    fn bold_is_bold() {
        let l = render("a **b** c", 80, &P);
        let b = l[0].spans.iter().find(|s| s.content == "b").unwrap();
        assert!(b.style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn snake_case_and_lone_stars_stay() {
        assert_eq!(text_of("my_var_name and 2 * 3 = 6"), "my_var_name and 2 * 3 = 6");
        assert_eq!(text_of("unclosed **bold"), "unclosed **bold");
        assert_eq!(text_of("path/to/__init__.py"), "path/to/__init__.py");
    }

    #[test]
    fn lists() {
        assert_eq!(text_of("- one\n  - two\n1. first\n- [x] done"), "• one\n  ◦ two\n1. first\n☑ done");
    }

    #[test]
    fn list_wraps_with_hanging_indent() {
        let l = plain(&render("- aaaa bbbb cccc dddd", 12, &P));
        assert_eq!(l, vec!["• aaaa bbbb", "  cccc dddd"]);
    }

    #[test]
    fn code_block_keeps_text() {
        let l = plain(&render("```rust\nlet x = **y**;\n```\nafter", 40, &P));
        assert_eq!(l, vec!["╭─ rust ", "│ let x = **y**;", "╰─", "after"]);
    }

    #[test]
    fn unclosed_fence_while_streaming() {
        let l = plain(&render("```\nhalf", 40, &P));
        assert_eq!(l, vec!["╭─", "│ half", "╰─"]);
    }

    #[test]
    fn links() {
        assert_eq!(text_of("see [docs](https://x.y)"), "see docs (https://x.y)");
    }

    #[test]
    fn table_aligned() {
        let l = plain(&render("| a | bb |\n|---|---|\n| ccc | d |", 40, &P));
        assert_eq!(l, vec!["a   │ bb", "────┼───", "ccc │ d"]);
    }

    #[test]
    fn rule() {
        assert_eq!(text_of("---"), "─".repeat(48));
    }

    #[test]
    fn never_wider_than_w() {
        let s = "# A long heading with words\n- **bold item** with `inline code` and a link [x](http://example.com/a/very/long/path)\n| col one | col two | col three |\n|-|-|-|\n| some text here | more text | x |\n```\nverylongcodelineverylongcodelineverylongcodeline\n```\nwordwordwordwordwordwordwordwordwordwordword";
        for w in [10usize, 20, 33, 80] {
            for l in render(s, w, &P) {
                let lw: usize = l.spans.iter().map(|s| s.content.width()).sum();
                assert!(lw <= w.max(8), "w{w}: {lw} {:?}", l);
            }
        }
    }
}
