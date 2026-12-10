use crate::app::{App, Role, Screen};
use crate::theme::th;
use crate::tools::secrets;
use ratatui::prelude::*;
use ratatui::widgets::{
    Block, Borders, Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
};

// neutral text colors; everything tinted comes from the active theme (theme.rs)
pub(crate) const FG: Color = Color::Rgb(214, 214, 214);
pub(crate) const WHITE: Color = Color::Rgb(250, 250, 250);
pub(crate) const DIM: Color = Color::DarkGray;



pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    crate::theme::set(app.look.theme); // screens below may preview other themes
    match app.screen {
        Screen::Wizard | Screen::Profiles => {
            if app.screen == Screen::Wizard {
                crate::setup::draw(f, app);
            } else {
                crate::setup::draw_profiles(f, app);
            }
            if app.help_open {
                draw_keys_modal(f, area, app);
            }
            if app.update_popup {
                draw_update_modal(f, area, app);
            }
            draw_mem_modal(f, area, app);
            draw_forget_modal(f, area, app);
            draw_remember_modal(f, area, app);
            draw_toast(f, area, app);
            return;
        }
        _ => {}
    }
    if app.screen == Screen::Chat {
        draw_chat(f, area, app);
        if app.chat_modal {
            draw_settings_modal(f, area, app);
        }
        draw_picker(f, area, app);
        if app.help_open {
            draw_keys_modal(f, area, app);
        }
        if app.update_popup {
            draw_update_modal(f, area, app);
        }
        draw_mem_modal(f, area, app);
        draw_forget_modal(f, area, app);
        draw_remember_modal(f, area, app);
        // the questions the keys go to are drawn last, above help
        draw_approval(f, area, app);
        draw_loop_ask(f, area, app);
        draw_user_ask(f, area, app);
        draw_toast(f, area, app);
        return;
    }
    let logo_h = if logo_fits(app, area) { menu_logo_height(app, area.width) } else { 0 };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(logo_h),
            Constraint::Length(2),                      // subtitle + rule
            Constraint::Min(0),
            Constraint::Length(2),
        ])
        .split(area);

    draw_logo(f, chunks[0], app);
    draw_subtitle(f, chunks[1], app);
    match app.screen {
        Screen::Menu => draw_menu(f, chunks[2], app),
        Screen::Settings => draw_settings(f, chunks[2], app),
        Screen::Stats => draw_stats(f, chunks[2], app),
        Screen::Skills => draw_skills(f, chunks[2], app),
        _ => {}
    }
    draw_help(f, chunks[3], app);
    if app.screen == Screen::Skills {
        draw_skills_popup(f, area, app);
    }
    if app.help_open {
        draw_keys_modal(f, area, app);
    }
    if app.update_popup {
        draw_update_modal(f, area, app);
    }
    draw_mem_modal(f, area, app);
    draw_forget_modal(f, area, app);
    draw_remember_modal(f, area, app);
    draw_toast(f, area, app);
}

/// Rows the screen under the logo needs to show everything (menu: every
/// model and action; settings: every field).
fn body_need(app: &App) -> u16 {
    match app.screen {
        Screen::Menu => (menu_rows(app, true) + 1) as u16,
        Screen::Settings => crate::app::SETTINGS_FIELDS as u16 + 3,
        Screen::Skills => (app.skills.rows.len() as u16 + 6).clamp(16, 30),
        _ => 0,
    }
}

/// Show the big logo? Only when it is not cut at the sides and leaves the
/// screen below enough room (the menu first gets compact, see `draw_menu`).
fn logo_fits(app: &App, area: Rect) -> bool {
    let word_w = app.look.logo.iter().map(|r| r.chars().count()).max().unwrap_or(0) as u16;
    if area.width < word_w + 4 {
        return false;
    }
    let need = match app.screen {
        Screen::Menu => (menu_rows(app, false) + 1) as u16, // compact menu is fine with a logo
        Screen::Stats => return area.height >= 32, // stats: charts need the room
        _ => body_need(app),
    };
    area.height >= menu_logo_height(app, area.width) + 2 + need + 2
}

/// Does the art fit beside the word without being cut?
fn art_fits(app: &App, width: u16) -> bool {
    let word_w = app.look.logo.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    let art_w = app.look.art.iter().map(|r| unicode_width::UnicodeWidthStr::width(r.as_str())).max().unwrap_or(0);
    (width as usize) >= 2 + word_w + 3 + art_w
}

/// Rows the menu takes: models (+ notes) and the five actions, with the
/// spacing rows (`full`) or without them.
fn menu_rows(app: &App, full: bool) -> usize {
    let models = app.models.len() + app.models.iter().filter(|m| m.note.is_some()).count();
    models + 5 + if full { 4 } else { 1 }
}

/// Rows the menu logo block needs: logo + shadow, or the art if taller
/// (and shown at this width).
fn menu_logo_height(app: &App, width: u16) -> u16 {
    let art = if art_fits(app, width) { app.look.art.len() } else { 0 };
    word_art_layout(app.look.logo.len(), art).2 as u16
}

/// Where the block word goes next to the art so both share one horizontal
/// center line, at half-row precision. Returns (word top in half rows,
/// art top in rows, total rows).
pub(crate) fn word_art_layout(word_rows: usize, art_rows: usize) -> (usize, usize, usize) {
    let (wpx, apx) = (word_rows * 2, art_rows * 2);
    if apx >= wpx {
        let top = (apx - wpx) / 2;
        // the 3D shadow takes one more half row under the word
        let rows = art_rows.max((top + wpx + 1).div_ceil(2));
        (top, 0, rows)
    } else {
        let rows = (wpx + 1).div_ceil(2);
        (0, (rows - art_rows) / 2, rows)
    }
}

/// The block word drawn from half-row "pixels" starting `top_px` half rows
/// down: each glyph row is 2 pixels (█ both, ▀ top, ▄ bottom), row colors
/// from `colors`, plus a one-pixel 3D shadow under the bottom row. Every
/// returned row is `bw` cells wide.
pub(crate) fn word_cells(logo: &[String], colors: &[Color], shadow: Color, top_px: usize, rows: usize) -> Vec<Vec<Span<'static>>> {
    let bw = logo.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    let n = logo.len();
    // pixel (x, y) relative to the word → color
    let px = |x: usize, y: usize| -> Option<Color> {
        if y < n * 2 {
            let c = logo[y / 2].chars().nth(x).unwrap_or(' ');
            let on = match c {
                '█' => true,
                '▀' => y % 2 == 0,
                '▄' => y % 2 == 1,
                _ => false,
            };
            on.then(|| colors[(y / 2).min(colors.len().saturating_sub(1))])
        } else if y == n * 2 && n > 0 {
            // shadow under every bottom-row cell whose lower half is filled
            matches!(logo[n - 1].chars().nth(x), Some('█' | '▄')).then_some(shadow)
        } else {
            None
        }
    };
    (0..rows)
        .map(|r| {
            let (yu, yd) = (2 * r, 2 * r + 1);
            let get = |y: usize, x: usize| y.checked_sub(top_px).and_then(|y| px(x, y));
            (0..bw)
                .map(|x| match (get(yu, x), get(yd, x)) {
                    (Some(a), Some(b)) if a == b => Span::styled("█", Style::default().fg(a).add_modifier(Modifier::BOLD)),
                    (Some(a), Some(b)) => Span::styled("▀", Style::default().fg(a).bg(b).add_modifier(Modifier::BOLD)),
                    (Some(a), None) => Span::styled("▀", Style::default().fg(a).add_modifier(Modifier::BOLD)),
                    (None, Some(b)) => Span::styled("▄", Style::default().fg(b).add_modifier(Modifier::BOLD)),
                    (None, None) => Span::raw(" "),
                })
                .collect()
        })
        .collect()
}

/// Menu header: block logo (menu ramp colors + 3D shadow) with the
/// profile's art beside it, both vertically centered — like the chat.
fn draw_logo(f: &mut Frame, area: Rect, app: &App) {
    let logo = &app.look.logo;
    let no_art: Vec<String> = Vec::new();
    // narrow window: drop the art rather than cut it in half
    let art = if art_fits(app, area.width) { &app.look.art } else { &no_art };
    let colors: Vec<Color> = (0..logo.len()).map(|i| th().ramp[i.min(4)]).collect();
    let (top_px, a_off, total) = word_art_layout(logo.len(), art.len());
    let word = word_cells(logo, &colors, th().shadow, top_px, total);
    let mut lines: Vec<Line> = Vec::new();
    for (r, cells) in word.into_iter().enumerate() {
        let mut spans = vec![Span::raw("  ")];
        spans.extend(cells);
        if r >= a_off && r < a_off + art.len() {
            spans.push(Span::raw("   "));
            spans.push(Span::styled(
                art[r - a_off].clone(),
                Style::default().fg(logo_color(r - a_off, art.len())).add_modifier(Modifier::BOLD),
            ));
        }
        lines.push(Line::from(spans));
    }
    f.render_widget(Paragraph::new(lines), area);
}

fn draw_subtitle(f: &mut Frame, area: Rect, app: &App) {
    let mut spans = title_spans(&app.look, "  ");
    let full = app.look.title.chars().count() + 2 + 32 + 10 <= area.width as usize;
    spans.push(Span::styled(if full { "  ·  local AI model manager  ·  " } else { "  ·  " }, Style::default().fg(DIM)));
    let mut line = Line::from(spans);
    line.push_span(
        Span::styled(
            format!("v{}", crate::version()),
            Style::default().fg(th().dim),
        ),
    );
    if let Some(v) = &app.update_avail {
        line.push_span(Span::styled(
            format!("   ↑ v{v} available (U)"),
            Style::default().fg(Color::Green).add_modifier(Modifier::BOLD),
        ));
    }
    f.render_widget(Paragraph::new(line), area);
}

/// Left accent bar for the selected row (no background highlight).
pub(crate) fn marker(sel: bool) -> Span<'static> {
    if sel {
        Span::styled("  ▌ ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD))
    } else {
        Span::styled("    ", Style::default())
    }
}
pub(crate) fn row_style(sel: bool) -> Style {
    if sel {
        Style::default().fg(WHITE).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(FG)
    }
}

/// Width of the menu list when the detail panel sits beside it.
const SIDE_W: u16 = 50;

fn draw_menu(f: &mut Frame, area: Rect, app: &App) {
    // wide window: list on the left, the selected row's details on the right;
    // tall narrow one (sideways monitor): the same details under the list
    match panel_layout(area, SIDE_W, menu_rows(app, true) as u16) {
        Panel::Beside(left, right) => {
            draw_menu_list(f, left, app, true);
            draw_side(f, right, menu_detail(app, right.width as usize));
        }
        Panel::Below(top, below) => {
            draw_menu_list(f, top, app, true);
            draw_below(f, below, menu_detail(app, pad(below).width as usize));
        }
        Panel::Off => draw_menu_list(f, area, app, false),
    }
}

/// Where a screen's detail panel goes.
pub(crate) enum Panel {
    /// wide window: list (left) and panel (right)
    Beside(Rect, Rect),
    /// narrow but tall window (e.g. a sideways monitor): list (top) and panel (under it)
    Below(Rect, Rect),
    /// no room for a panel
    Off,
}

/// Rows a panel under the list needs at least: rule, title, a few facts, keys.
const BELOW_MIN: u16 = 12;

/// Pick the panel layout for `area`: beside a `left_w` wide list when the
/// window is wide, else under a `list_h` rows list when it is tall enough.
pub(crate) fn panel_layout(area: Rect, left_w: u16, list_h: u16) -> Panel {
    if area.width >= left_w + 44 {
        let left = Rect { width: left_w, ..area };
        let right = Rect { x: area.x + left_w + 1, width: area.width - left_w - 1, ..area };
        return Panel::Beside(left, right);
    }
    if area.width >= 30 && area.height >= list_h + BELOW_MIN {
        let top = Rect { height: list_h, ..area };
        let below = Rect { y: area.y + list_h, height: area.height - list_h, ..area };
        return Panel::Below(top, below);
    }
    Panel::Off
}

/// Detail panel under the list: a gap, the same thin rule as the menu's,
/// then the lines (cut at a word with "…" like `draw_side`).
pub(crate) fn draw_below(f: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let a = pad(area);
    f.render_widget(Paragraph::new(vec![Line::from(""), rule_w(a.width as usize)]), a);
    // the lines start one column left of the rule, so their text lines up
    // with the list's titles (like in the panel beside the list)
    let w = area.width.saturating_sub(1) as usize;
    let lines: Vec<Line> = lines.into_iter().map(|l| fit_line(l, w)).collect();
    f.render_widget(Paragraph::new(lines), Rect { y: area.y + 3, height: area.height.saturating_sub(3), ..area });
}

/// Detail panel: a thin rule on its left edge, then the lines (each one
/// ends with "…" at a word instead of being cut at the edge).
pub(crate) fn draw_side(f: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let w = area.width.saturating_sub(2) as usize;
    let lines: Vec<Line> = lines.into_iter().map(|l| fit_line(l, w)).collect();
    let block = Block::default().borders(Borders::LEFT).border_style(Style::default().fg(th().rule));
    f.render_widget(Paragraph::new(lines).block(block), Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area });
}

/// A line that fits `w` columns: too long, it is cut at a word (or a
/// path/dash boundary) and ends with "…"; styles are kept.
pub(crate) fn fit_line(line: Line<'static>, w: usize) -> Line<'static> {
    use unicode_width::UnicodeWidthStr;
    if line.width() <= w || w < 2 {
        return line;
    }
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut used = 0usize;
    for sp in line.spans {
        let sw = sp.content.width();
        if used + sw <= w - 1 {
            used += sw;
            out.push(sp);
            continue;
        }
        let room = w - 1 - used;
        let mut cut = String::new();
        let mut cw = 0;
        for ch in sp.content.chars() {
            let c = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if cw + c > room {
                break;
            }
            cut.push(ch);
            cw += c;
        }
        // end at a word when one is near: a space first ("t/s" stays whole),
        // else a path/dash boundary
        let near = |i: usize| cut.len() - i <= 20 && i > 0;
        if let Some(i) = cut.rfind(' ').filter(|i| near(*i)).or_else(|| cut.rfind(['/', '-', '_']).filter(|i| near(*i))) {
            cut.truncate(i);
        }
        let cut = cut.trim_end().trim_end_matches(['·', ',', ';']).trim_end().to_string();
        if cut.trim().is_empty() {
            // nothing useful of this part fits: drop it (no lone "…")
            break;
        }
        out.push(Span::styled(cut, sp.style));
        out.push(Span::styled("…", Style::default().fg(DIM)));
        break;
    }
    Line::from(out)
}

/// Key hints as lines of at most `w` columns (a second line when needed).
pub(crate) fn keys_lines(k: &[(&str, &str)], w: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut cur: Vec<Span<'static>> = vec![Span::raw("   ")];
    let mut cw = 3;
    for (key, what) in k {
        let item = key.chars().count() + 1 + what.chars().count();
        if cw > 3 && cw + 5 + item > w {
            lines.push(Line::from(std::mem::replace(&mut cur, vec![Span::raw("   ")])));
            cw = 3;
        }
        if cw > 3 {
            cur.push(Span::styled("  ·  ", Style::default().fg(DIM)));
            cw += 5;
        }
        cur.push(Span::styled(key.to_string(), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)));
        cur.push(Span::styled(format!(" {what}"), Style::default().fg(DIM)));
        cw += item;
    }
    lines.push(Line::from(cur));
    lines
}

/// Shorten a path or file name keeping its first part and its end, cut at
/// "/" "-" "_" boundaries: "~/models/…/Huihui-Qwen3.6-35B-A3B/",
/// "Inkling-…-UD-Q4_K_M.gguf".
fn cut_path(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let seps = ['/', '-', '_'];
    // head: up to the 2nd "/" of a path ("~/models/"), else the first word
    let head_end = if s.contains('/') {
        s.match_indices('/').nth(1).map(|(i, _)| i + 1)
    } else {
        s.find(seps).map(|i| i + 1)
    };
    if let Some(h) = head_end {
        let head = &s[..h];
        let room = n.saturating_sub(head.chars().count() + 1);
        if room >= 8 {
            let tail = cut_start(&s[h..], room + 1); // "…tail"
            return format!("{head}{tail}");
        }
    }
    cut_start(s, n)
}

/// Shorten from the start at a "/" "-" "_" boundary, keeping the end.
fn cut_start(s: &str, n: usize) -> String {
    if s.chars().count() <= n || n < 4 {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let start = chars.len() - (n - 1);
    // move right to the next boundary so no word is split
    let mut i = start;
    while i < chars.len() && !matches!(chars[i - 1], '/' | '-' | '_') {
        i += 1;
    }
    let i = if i >= chars.len().saturating_sub(4) { start } else { i };
    format!("…{}", chars[i..].iter().collect::<String>())
}

/// Width of the skills list when the detail panel sits beside it.
const SKILLS_W: u16 = 72;

const WARN: Color = Color::Rgb(200, 160, 60);

/// The skills page: the list, with the selected skill beside or under it.
fn draw_skills(f: &mut Frame, area: Rect, app: &App) {
    let p = &app.skills;
    // title, blank, rows, then the report of the last add / update / import
    let want = p.rows.len().max(3) + 3 + p.report.len().min(6);
    let list_h = (want as u16).min(area.height.saturating_sub(BELOW_MIN)).max(6);
    match panel_layout(area, SKILLS_W, list_h) {
        Panel::Beside(left, right) => {
            draw_skills_list(f, left, app);
            if let Some(d) = skill_detail(app, right.width as usize) {
                draw_side(f, right, d);
            }
        }
        Panel::Below(top, below) => {
            draw_skills_list(f, top, app);
            if let Some(d) = skill_detail(app, pad(below).width as usize) {
                draw_below(f, below, d);
            }
        }
        Panel::Off => draw_skills_list(f, area, app),
    }
}

fn draw_skills_list(f: &mut Frame, area: Rect, app: &App) {
    let area = pad(area);
    let (w, h) = (area.width as usize, area.height as usize);
    let p = &app.skills;
    let dim = Style::default().fg(DIM);
    let mut report: Vec<Line> = p.report.iter().flat_map(|l| wrap_words(l, w.saturating_sub(6).max(8))).map(|l| Line::from(Span::styled(format!("    {l}"), Style::default().fg(FG)))).collect();
    let max_report = (h / 2).max(1);
    if report.len() > max_report {
        let more = report.len() - max_report + 1;
        report.truncate(max_report - 1);
        report.push(Line::from(Span::styled(format!("    … {more} more lines"), dim)));
    }
    let mut lines: Vec<Line> = vec![title("SKILLS"), Line::from("")];
    if p.rows.is_empty() {
        let text = format!("no skills yet · a adds a git repo · i imports from Claude Code / OpenCode · or put <name>/SKILL.md in {}", crate::app::tilde(&crate::skills::dir()));
        lines.extend(wrap_words(&text, w.saturating_sub(6).max(8)).into_iter().map(|l| Line::from(Span::styled(format!("    {l}"), dim))));
    }
    // short window: scroll so the selected row stays visible
    let report_h = if report.is_empty() { 0 } else { report.len() + 1 };
    let room = h.saturating_sub(2 + report_h).max(1);
    let first = (p.idx + 1).saturating_sub(room);
    let nw = p.rows.iter().map(|e| e.name.chars().count()).max().unwrap_or(0).clamp(10, 20);
    for (i, e) in p.rows.iter().enumerate().skip(first).take(room) {
        let sel = i == p.idx;
        let name: String = if e.name.chars().count() > nw { format!("{}…", e.name.chars().take(nw - 1).collect::<String>()) } else { e.name.clone() };
        let auto = app.cfg.skills_auto.contains(&e.folder);
        let words = if e.broken { Span::styled(format!("{:>11}", "broken"), Style::default().fg(WARN)) } else { Span::styled(format!("{:>5} words", e.words), dim) };
        let row = Line::from(vec![
            marker(sel),
            Span::styled(format!("{name:<nw$}"), row_style(sel)),
            Span::styled(" · ", dim),
            words,
            Span::styled(" · ", dim),
            Span::styled(if auto { "auto ✓" } else { "auto ·" }, Style::default().fg(if auto { th().accent } else { DIM })),
            Span::styled(format!(" · {}", e.source()), dim),
        ]);
        lines.push(fit_line(row, w));
    }
    if !report.is_empty() {
        lines.push(Line::from(""));
        lines.extend(report);
    }
    f.render_widget(Paragraph::new(lines), area);
}

/// What the panel says about the selected skill.
fn skill_detail(app: &App, width: usize) -> Option<Vec<Line<'static>>> {
    let e = app.skills.rows.get(app.skills.idx)?;
    let wrap = width.saturating_sub(6).max(8);
    let text = |t: String, c: Color| Line::from(Span::styled(format!("   {t}"), Style::default().fg(c)));
    let mut l = vec![side_title(e.name.clone()), text(e.source(), DIM), Line::from("")];
    if e.broken {
        l.push(text("broken: no readable SKILL.md".into(), WARN));
        l.push(text("d removes it".into(), DIM));
    } else {
        let auto = app.cfg.skills_auto.contains(&e.folder);
        l.push(kv("auto", if auto { "the model may load it".into() } else { "only when you pick it".into() }));
        l.push(Line::from(""));
        l.extend(wrap_words(&e.desc, wrap).into_iter().take(6).map(|t| text(t, FG)));
        l.push(Line::from(""));
        l.extend(e.preview.iter().map(|t| text(t.replace('\t', "  "), DIM)));
    }
    l.push(Line::from(""));
    l.extend(keys_lines(&[("space", "auto"), ("⏎", "use"), ("d", "delete")], width.saturating_sub(2)));
    Some(l)
}

/// The git URL line (`a`) or the delete question (`d`).
fn draw_skills_popup(f: &mut Frame, area: Rect, app: &App) {
    let p = &app.skills;
    let (title, lines) = if let Some(url) = &p.url {
        let lines = vec![
            Line::from(""),
            Line::from(Span::styled("   Git URL of a skill repo:", Style::default().fg(FG))),
            Line::from(""),
            Line::from(vec![
                Span::styled(" ▌ ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                Span::styled(tail_fit(url, 50), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
                Span::styled("▌", Style::default().fg(th().dim)),
            ]),
            Line::from(""),
            Line::from(Span::styled("   https or ssh · ⏎ add · esc close", Style::default().fg(DIM))),
        ];
        (" ADD SKILLS ", lines)
    } else if let Some(e) = p.rows.get(p.idx).filter(|_| p.confirm) {
        let key = |k: &str, what: &str| {
            Line::from(vec![
                Span::styled(format!("   {k:<6}"), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
                Span::styled(what.to_string(), Style::default().fg(FG)),
            ])
        };
        let what = if e.link.is_some() { "removes the link only; the files stay" } else { "moves the folder to skills-trash" };
        let lines = vec![
            Line::from(""),
            Line::from(Span::styled(format!("   {}", e.name), Style::default().fg(WHITE).add_modifier(Modifier::BOLD))),
            Line::from(Span::styled(format!("   {what}"), Style::default().fg(DIM))),
            Line::from(""),
            key("y ⏎", "delete"),
            key("esc", "keep"),
            Line::from(""),
        ];
        (" DELETE SKILL? ", lines)
    } else {
        return;
    };
    blur(f, area);
    let rect = centered_rect(62, lines.len() as u16 + 2, area);
    f.render_widget(Clear, rect);
    let block = Block::default()
        .title(Span::styled(title, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

/// "key   value" row of a detail panel.
fn kv(k: &str, v: String) -> Line<'static> {
    Line::from(vec![Span::styled(format!("   {k:<10}"), Style::default().fg(th().dim)), Span::styled(v, Style::default().fg(FG))])
}

/// Title row of a detail panel.
fn side_title(t: String) -> Line<'static> {
    Line::from(Span::styled(format!("   {t}"), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)))
}

/// What the detail panel says about the selected menu row.
fn menu_detail(app: &App, width: usize) -> Vec<Line<'static>> {
    let mut l: Vec<Line<'static>> = Vec::new();
    let kw = width.saturating_sub(2);
    let n = app.models.len();
    let i = app.menu_idx;
    if let Some(m) = app.models.get(i) {
        let up = app.running.get(i).copied().unwrap_or(false);
        l.push(side_title(m.label.clone()));
        l.push(Line::from(vec![
            Span::raw("   "),
            Span::styled(if up { "● running" } else { "○ stopped" }, Style::default().fg(if up { Color::Green } else { DIM }).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  ·  :{}  ·  {}", m.port, m.backend.tag()), Style::default().fg(DIM)),
        ]));
        l.push(Line::from(""));
        let (size, exists) = app.sizes.get(i).cloned().unwrap_or_default();
        // the free-text size field, unless it only repeats the file size
        let quant = if m.size.is_empty() || m.size.contains("GB") || m.size.contains("MB") { String::new() } else { format!("  ·  {}", m.size) };
        l.push(kv("file", if exists { format!("{size}{quant}") } else { "missing".into() }));
        let p = std::path::Path::new(&m.path);
        let room = width.saturating_sub(15);
        if let Some(dir) = p.parent() {
            l.push(kv("", cut_path(&format!("{}/", crate::app::tilde(dir)), room)));
        }
        l.push(kv("", cut_path(&p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(), room)));
        l.push(kv("vision", if m.mmproj.is_some() { "yes · /image works".into() } else { "no".into() }));
        let srv = |v: Option<u32>| v.map_or("server's own".to_string(), |v| v.to_string());
        l.push(kv("context", srv(m.ctx)));
        l.push(kv("threads", srv(m.threads)));
        l.push(kv("unit", m.unit.clone().unwrap_or_else(|| "none (start it yourself)".into())));
        let (gen, pp, used, _) = crate::usage::speed_ctx(&app.menu_recent, &m.label);
        let answers = app.menu_recent.iter().filter(|e| e.model == m.label).count();
        if answers > 0 {
            l.push(Line::from(""));
            let mut s = format!("{answers} answers");
            if gen > 0.0 {
                s.push_str(&format!("  ·  write {}", rate(gen)));
            }
            if pp > 0.0 {
                s.push_str(&format!("  ·  read {}", rate(pp)));
            }
            l.push(kv("month", s));
            if used > 0 {
                l.push(kv("", format!("largest context used {}", crate::usage::short(used))));
            }
        }
        if let Some(note) = &m.note {
            l.push(Line::from(""));
            l.push(Line::from(Span::styled(format!("   ⚠ {note}"), Style::default().fg(Color::Rgb(200, 160, 60)))));
        }
        l.push(Line::from(""));
        let mut k = vec![("⏎", "chat")];
        if m.unit.is_some() {
            k.push(("x", if up { "stop" } else { "start" }));
            if up {
                k.push(("R", "restart"));
            }
        }
        l.extend(keys_lines(&k, kw));
    } else if i == n {
        let c = &app.cfg;
        l.push(side_title("Settings".into()));
        l.push(Line::from(Span::styled("   how the models think and how LairZ looks", Style::default().fg(DIM))));
        l.push(Line::from(""));
        l.push(kv("effort", crate::app::effort_desc(c, &c.effort)));
        l.push(kv("reasoning", c.reasoning.clone()));
        l.push(kv("temp", format!("{:.2}", c.temp)));
        l.push(kv("art size", c.art_size.clone()));
        l.push(kv("updates", if c.update_check == "on" { "checked at start".into() } else { "not checked".into() }));
        l.push(Line::from(""));
        l.extend(keys_lines(&[("⏎", "open"), ("s", "from anywhere")], kw));
    } else if i == n + 1 {
        let list = crate::profile::list();
        l.push(side_title("Profiles".into()));
        l.push(Line::from(Span::styled("   each with its own look, models and settings", Style::default().fg(DIM))));
        l.push(Line::from(""));
        let name = |slug: &str, p: &crate::profile::Profile| if slug == crate::profile::DEFAULT { format!("◭ {}", p.title.to_lowercase()) } else { p.title.clone() };
        let nw = list.iter().map(|(s, p)| name(s, p).chars().count()).max().unwrap_or(0);
        for (slug, p) in &list {
            let active = *slug == app.cfg.profile;
            l.push(Line::from(vec![
                Span::styled(if active { "   ★ " } else { "     " }, Style::default().fg(Color::Rgb(230, 190, 80))),
                Span::styled(
                    format!("{:<nw$}", name(slug, p)),
                    Style::default().fg(if slug == crate::profile::DEFAULT { Color::Rgb(140, 140, 140) } else if active { WHITE } else { FG }),
                ),
                Span::styled(format!("   {} · {}", p.theme_name(), p.art_name()), Style::default().fg(DIM)),
            ]));
        }
        l.push(Line::from(""));
        l.extend(keys_lines(&[("⏎", "manage"), ("p", "from anywhere")], kw));
    } else if i == n + 2 {
        let all = crate::skills::list();
        let auto = crate::skills::auto(&app.cfg.skills_auto).len();
        l.push(side_title("Skills".into()));
        l.push(Line::from(Span::styled("   instructions a model can follow", Style::default().fg(DIM))));
        l.push(Line::from(""));
        l.push(kv("installed", all.len().to_string()));
        l.push(kv("auto", format!("{auto} the model may load")));
        l.push(Line::from(""));
        l.extend(keys_lines(&[("⏎", "open"), ("/skills", "from a chat")], kw));
    } else if i == n + 3 {
        let month: u64 = app.menu_recent.iter().map(|e| e.total()).sum();
        let up = app.running.iter().filter(|r| **r).count();
        l.push(side_title("Stats".into()));
        l.push(Line::from(Span::styled("   live system and token history", Style::default().fg(DIM))));
        l.push(Line::from(""));
        l.push(kv("servers", format!("{up} of {n} running")));
        l.push(kv("tokens", format!("{} this month · {} answers", crate::usage::short(month), app.menu_recent.len())));
        l.push(Line::from(""));
        l.extend(keys_lines(&[("⏎", "open"), ("t", "from anywhere")], kw));
    } else {
        l.push(side_title("Quit".into()));
        let up = app.running.iter().filter(|r| **r).count();
        l.push(Line::from(Span::styled("   closes LairZ", Style::default().fg(DIM))));
        if up > 0 {
            l.push(Line::from(Span::styled(format!("   {up} model server{} still running · x on a model stops it", if up == 1 { "" } else { "s" }), Style::default().fg(DIM))));
        }
        l.push(Line::from(""));
        l.extend(keys_lines(&[("⏎", "quit"), ("q", "from anywhere")], kw));
    }
    l
}

/// The menu list. `side`: the detail panel beside it shows port, backend
/// and notes, so the list keeps only number, status, name and size.
fn draw_menu_list(f: &mut Frame, area: Rect, app: &App, side: bool) {
    let area = pad(area);
    let w = area.width as usize;
    let h = area.height as usize;
    // columns that fit: label always, then size, port, backend
    let fixed = 4 + 2 + 2; // marker, number, dot
    let show_size = w >= fixed + 14 + 10;
    let show_port = !side && w >= fixed + 20 + 10 + 6;
    let show_tag = !side && w >= fixed + 28 + 10 + 6 + 9;
    let extra = if show_size { 10 } else { 0 } + if show_port { 6 } else { 0 } + if show_tag { 9 } else { 0 };
    let label_w = w.saturating_sub(fixed + extra).clamp(6, if side { 34 } else { 28 });
    let fit = |s: &str, n: usize| -> String {
        if s.chars().count() <= n {
            format!("{s:<n$}")
        } else {
            let mut t: String = s.chars().take(n.saturating_sub(2)).collect();
            t.push_str("… ");
            t
        }
    };
    // model rows (each with its note), kept together for scrolling
    let mut models: Vec<Vec<Line>> = Vec::new();
    for (i, m) in app.models.iter().enumerate() {
        let sel = app.menu_idx == i;
        let running = app.running.get(i).copied().unwrap_or(false);
        let (dot, dcol) = if running { ("●", Color::Green) } else { ("○", DIM) };
        let size = app
            .sizes
            .get(i)
            .map(|(s, _)| s.clone())
            .unwrap_or_else(|| m.size.clone());
        let mut row = vec![
            marker(sel),
            Span::styled(format!("{} ", i + 1), Style::default().fg(th().dim)),
            Span::styled(format!("{dot} "), Style::default().fg(dcol)),
            Span::styled(fit(&m.label, label_w), row_style(sel)),
        ];
        if show_size {
            row.push(Span::styled(format!("{:<10}", size), Style::default().fg(DIM)));
        }
        if show_port {
            row.push(Span::styled(format!(":{:<5}", m.port), Style::default().fg(if running { Color::Green } else { DIM })));
        }
        if show_tag {
            row.push(Span::styled(m.backend.tag().to_string(), Style::default().fg(th().dim)));
        }
        let mut block = vec![Line::from(row)];
        if let (false, Some(note)) = (side, &m.note) {
            block.push(Line::from(Span::styled(
                fit(&format!("        ⚠ {note}"), w).trim_end().to_string(),
                Style::default().fg(Color::Rgb(200, 160, 60)),
            )));
        }
        models.push(block);
    }
    let actions = ["settings", "profiles", "skills", "stats", "quit"];
    let icons = ["✦", "◈", "✧", "▣", "⏻"];
    let base = app.models.len();
    let action_lines: Vec<Line> = actions
        .iter()
        .enumerate()
        .map(|(j, a)| {
            let sel = app.menu_idx == base + j;
            Line::from(vec![
                marker(sel),
                Span::styled(format!("{} ", icons[j]), Style::default().fg(th().accent)),
                Span::styled(a.to_string(), row_style(sel)),
            ])
        })
        .collect();

    // short window: first drop the spacing rows, then scroll the models
    let full = h >= menu_rows(app, true);
    let spacing = if full { 4 } else { 1 };
    let room = h.saturating_sub(action_lines.len() + spacing);
    let (first, last) = model_window(&models, app.menu_idx.min(models.len().saturating_sub(1)), room);
    let mut lines: Vec<Line> = Vec::new();
    if full {
        lines.push(Line::from(""));
    }
    if first > 0 {
        lines.push(Line::from(Span::styled(format!("    ↑ {} more", first), Style::default().fg(DIM))));
    }
    let more_below = models.len() - last;
    for b in &models[first..last] {
        lines.extend(b.iter().cloned());
    }
    if more_below > 0 {
        lines.push(Line::from(Span::styled(format!("    ↓ {more_below} more"), Style::default().fg(DIM))));
    }
    if full {
        lines.push(Line::from(""));
        lines.push(rule_w(w));
        lines.push(Line::from(""));
    } else {
        lines.push(rule_w(w));
    }
    lines.extend(action_lines);
    f.render_widget(Paragraph::new(lines), area);
}

/// Which model blocks fit in `room` rows, keeping `sel` in view (with a
/// "more" line taking a row at a cut end). Returns (first, end) indexes.
fn model_window(models: &[Vec<Line>], sel: usize, room: usize) -> (usize, usize) {
    let rows = |a: usize, b: usize| models[a..b].iter().map(|m| m.len()).sum::<usize>();
    let n = models.len();
    if rows(0, n) <= room {
        return (0, n);
    }
    let (mut a, mut b) = (sel, (sel + 1).min(n));
    loop {
        let more = usize::from(a > 0) + usize::from(b < n);
        let mut grew = false;
        if b < n && rows(a, b + 1) + more <= room {
            b += 1;
            grew = true;
        }
        let more = usize::from(a > 0) + usize::from(b < n);
        if a > 0 && rows(a - 1, b) + more <= room {
            a -= 1;
            grew = true;
        }
        if !grew {
            return (a, b);
        }
    }
}

/// (name, value, hint) for every settings field, in `settings_adjust` order.
/// Context and threads belong to one model's server (`App::settings_model`).
fn setting_rows(app: &App) -> Vec<(&'static str, String, String)> {
    let c = &app.cfg;
    let m = app.settings_model().map(|i| &app.models[i]);
    let short: String = m.map_or(String::new(), |m| {
        let l: String = m.label.chars().take(22).collect();
        if m.label.chars().count() > 22 { format!("{l}…") } else { l }
    });
    let srv = |v: Option<u32>| v.map_or("server".to_string(), |v| v.to_string());
    let (ctx, thr) = match m {
        Some(m) => (srv(m.ctx), srv(m.threads)),
        None => ("-".into(), "-".into()),
    };
    vec![
        ("effort", c.effort.clone(), crate::app::effort_desc(c, &c.effort)),
        ("low limit", crate::app::short_tokens(c.budget_low as u64), "thinking tokens for low".into()),
        ("medium limit", crate::app::short_tokens(c.budget_medium as u64), "thinking tokens for medium".into()),
        ("context", ctx, format!("tokens · {short}")),
        ("threads", thr, format!("CPU threads · {short}")),
        ("temperature", format!("{:.2}", c.temp), String::new()),
        ("reasoning", c.reasoning.clone(), "on · off · auto (server default)".into()),
        ("wheel scroll", c.scroll_lines.to_string(), "lines per tick".into()),
        ("update check", c.update_check.clone(), "on · off (at start)".into()),
        ("think preview", c.think_preview.clone(), "mini · medium · off".into()),
        ("art size", c.art_size.clone(), "compact · large".into()),
        ("pc info", if c.pc_info { "on".into() } else { "off".into() }, "PC specs sent to the models".into()),
        ("memory", c.memory.clone(), "off · ask · auto".into()),
    ]
}

fn draw_settings(f: &mut Frame, area: Rect, app: &App) {
    let rows = setting_rows(app);
    // wide window: names + values on the left, the selected one explained on the right
    // (list rows with the group gaps: title, blank, fields, 2 gaps)
    let panel = panel_layout(area, SIDE_W, rows.len() as u16 + 4);
    let side = !matches!(panel, Panel::Off);
    let mut lines: Vec<Line> = vec![title("SETTINGS"), Line::from("")];
    for (i, (name, val, hint)) in rows.iter().enumerate() {
        let sel = app.settings_idx == i;
        // a thin gap between the chat, server and app groups
        if side && matches!(i, 3 | 7) {
            lines.push(Line::from(""));
        }
        let mut row = vec![
            marker(sel),
            Span::styled(format!("{:<14}", name), row_style(sel)),
            Span::styled("◂ ", Style::default().fg(th().dim)),
            Span::styled(
                format!("{:^9}", val),
                Style::default().fg(th().accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" ▸", Style::default().fg(th().dim)),
        ];
        if !side {
            row.push(Span::styled(format!("   {hint}"), Style::default().fg(DIM)));
        }
        lines.push(Line::from(row));
    }
    if !side {
        let a = pad(area);
        let w = a.width as usize;
        let mut lines: Vec<Line> = lines.into_iter().map(|l| fit_line(l, w)).collect();
        // short window: the title stays, the rows scroll so the selected
        // one is always visible
        let h = a.height as usize;
        if lines.len() > h && h > 3 {
            let mut rows = lines.split_off(2); // keep title + blank
            let room = h - 2;
            let first = (app.settings_idx + 1).saturating_sub(room).min(rows.len() - room);
            lines.extend(rows.drain(first..first + room));
        }
        f.render_widget(Paragraph::new(lines), a);
        return;
    }
    let (left, right, below) = match panel {
        Panel::Beside(l, r) => (l, r, false),
        Panel::Below(t, b) => (t, b, true),
        Panel::Off => unreachable!(),
    };
    f.render_widget(Paragraph::new(lines), pad(left));
    let (name, val, hint) = rows.get(app.settings_idx).cloned().unwrap_or_default();
    let (what, when) = setting_help(app.settings_idx);
    let mut d = vec![Line::from(""), side_title(name.to_string())];
    d.push(Line::from(vec![
        Span::styled("   current  ", Style::default().fg(th().dim)),
        Span::styled(val, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        Span::styled(if hint.is_empty() { String::new() } else { format!("   {hint}") }, Style::default().fg(DIM)),
    ]));
    d.push(Line::from(""));
    for l in wrap_words(what, (right.width as usize).saturating_sub(6)) {
        d.push(Line::from(Span::styled(format!("   {l}"), Style::default().fg(FG))));
    }
    d.push(Line::from(""));
    d.push(kv("applies", when.to_string()));
    d.push(Line::from(""));
    d.push(Line::from(vec![
        Span::styled("   ◂ ▸", Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
        Span::styled(" change  ·  ", Style::default().fg(DIM)),
        Span::styled("↑↓", Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
        Span::styled(" pick  ·  ", Style::default().fg(DIM)),
        Span::styled("esc", Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
        Span::styled(" back", Style::default().fg(DIM)),
    ]));
    if below {
        d.remove(0); // `draw_below` already leaves a gap under its rule
        draw_below(f, right, d);
    } else {
        draw_side(f, right, d);
    }
}

/// (what it does, when it takes effect) for each settings row, in
/// `setting_rows` order.
fn setting_help(i: usize) -> (&'static str, &'static str) {
    match i {
        0 => ("How long the model may think before it answers: low and medium cap the thinking tokens (limits below), high lets it think as long as it wants.", "next message"),
        1 => ("Most thinking tokens the model may use when effort is low. More = better answers to hard questions, but slower.", "next message"),
        2 => ("Most thinking tokens the model may use when effort is medium. Never lower than the low limit.", "next message"),
        3 => ("Context window of this model's server: how much of the chat (and files) it can keep in mind. Bigger uses more VRAM/RAM.", "server restart (R in the menu)"),
        4 => ("CPU threads this model's server uses for the layers that don't fit on the GPU.", "server restart (R in the menu)"),
        5 => ("Randomness of the answers: low = focused and repeatable, high = more varied and creative.", "next message"),
        6 => ("Thinking on, off, or auto (what the server does by default). Off gives fast, direct answers.", "next message"),
        7 => ("Lines the chat moves per mouse-wheel step.", "now"),
        8 => ("Look for a newer LairZ version in your source checkout when LairZ starts (quietly, in the background).", "next start"),
        9 => ("How much of the model's live thinking shows while it reasons: 2 lines, 5 lines, or none.", "now"),
        10 => ("Art next to the logo: compact (close to the logo's height) or large (the full piece).", "now"),
        11 => ("Tell the models about this PC (OS, CPU, GPU and VRAM, RAM, desktop, shell, package managers) so advice and commands fit it. Read-only facts; no user name, host name or paths.", "next message"),
        _ => ("Facts about you that the model remembers between chats, for this profile. off: nothing is sent or saved (the model's tags are dropped; /remember, /memory, /forget still work). ask: each new fact waits in a REMEMBER? popup for your yes. auto: saved at once.", "next message"),
    }
}

/// Split text into lines of at most `w` columns at spaces.
fn wrap_words(t: &str, w: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for word in t.split_whitespace() {
        let cur = out.last_mut().unwrap();
        if !cur.is_empty() && cur.chars().count() + 1 + word.chars().count() > w.max(10) {
            out.push(word.to_string());
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        }
    }
    out
}

/// CPU and GPU utilisation as two curves (Braille line chart).
fn draw_load_chart(f: &mut Frame, area: Rect, app: &App) {
    use ratatui::symbols::Marker;
    use ratatui::widgets::{Axis, Chart, Dataset, GraphType};
    let n = crate::app::CHART_SAMPLES as f64;
    // newest sample at the right edge
    let pts = |q: &std::collections::VecDeque<f64>| -> Vec<(f64, f64)> {
        let off = n - q.len() as f64;
        q.iter().enumerate().map(|(i, v)| (off + i as f64, *v)).collect()
    };
    let cpu = pts(&app.cpu_hist);
    let gpu = pts(&app.gpu_hist);
    let cpu_col = crate::theme::rgb(th().top);
    let gpu_col = Color::Rgb(110, 200, 255);
    let last = |q: &std::collections::VecDeque<f64>| q.back().map_or("–".to_string(), |v| format!("{v:.0}%"));
    let mut sets = vec![Dataset::default()
        .name(format!("CPU {}", last(&app.cpu_hist)))
        .marker(Marker::Braille)
        .graph_type(GraphType::Line)
        .style(Style::default().fg(cpu_col))
        .data(&cpu)];
    let gpu_label = if app.stats.as_ref().is_some_and(|s| s.gpus.is_empty()) { "GPU n/a".to_string() } else { format!("GPU {}", last(&app.gpu_hist)) };
    let gpu_name = gpu_label.clone();
    sets.push(
        Dataset::default()
            .name(gpu_name)
            .marker(Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::default().fg(gpu_col))
            .data(&gpu),
    );
    let axis_style = Style::default().fg(DIM);
    let chart = Chart::new(sets)
        .block(
            Block::default()
                // legend in the title, so it never covers the curves
                .title(Line::from(vec![
                    Span::styled(" load · last 2 min ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                    Span::styled(" ━ ", Style::default().fg(cpu_col)),
                    Span::styled(format!("CPU {} ", last(&app.cpu_hist)), Style::default().fg(FG)),
                    Span::styled(" ━ ", Style::default().fg(gpu_col)),
                    Span::styled(format!("{gpu_label} "), Style::default().fg(FG)),
                ]))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(th().rule)),
        )
        .x_axis(Axis::default().bounds([0.0, n]).style(axis_style).labels(vec![Span::raw("-2m"), Span::raw("-1m"), Span::raw("now")]))
        .y_axis(Axis::default().bounds([0.0, 100.0]).style(axis_style).labels(vec![Span::raw("0%"), Span::raw("50%"), Span::raw("100%")]))
        .legend_position(None);
    f.render_widget(chart, area);
}

/// "STATS   system  usage" tab bar.
fn stats_tabs(app: &App) -> Line<'static> {
    let tab = |name: &str, on: bool| {
        if on {
            Span::styled(format!(" {name} "), Style::default().fg(WHITE).bg(th().sel).add_modifier(Modifier::BOLD))
        } else {
            Span::styled(format!(" {name} "), Style::default().fg(DIM))
        }
    };
    Line::from(vec![
        Span::styled("  STATS   ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        tab("system", app.stats_tab == 0),
        Span::raw(" "),
        tab("usage", app.stats_tab == 1),
        Span::styled("   (tab)", Style::default().fg(DIM)),
    ])
}

/// Text in the 4-row block font, rows in the theme ramp (big numbers).
fn big_text(text: &str) -> Vec<Line<'static>> {
    crate::font::render(text)
        .into_iter()
        .enumerate()
        .map(|(i, r)| Line::from(Span::styled(r, Style::default().fg(th().ramp[i.min(4)]).add_modifier(Modifier::BOLD))))
        .collect()
}

/// Text in a 2-row "medium" size: the block font squeezed with half blocks.
fn medium_rows(text: &str) -> Vec<String> {
    let rows = crate::font::render(text);
    let filled = |r: &str| r.chars().map(|c| c != ' ').collect::<Vec<bool>>();
    rows.chunks(2)
        .map(|pair| {
            let a = filled(&pair[0]);
            let b = pair.get(1).map(|r| filled(r)).unwrap_or_else(|| vec![false; a.len()]);
            a.iter()
                .zip(b.iter())
                .map(|(t, u)| match (t, u) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    _ => ' ',
                })
                .collect()
        })
        .collect()
}

/// Heat color for level 1..=4: light (little use) → dark (a lot), in the theme.
fn heat(level: usize) -> Color {
    let t = (level.saturating_sub(1)) as f64 / 3.0;
    crate::theme::rgb(crate::theme::lerp(th().top, th().bottom, t))
}

const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Usage tab: month total in big digits, a calendar of colored dots
/// (light = little, dark = a lot), the selected day's details, the month by
/// model, and the year's total in medium size bottom-right.
fn draw_usage(f: &mut Frame, area: Rect, app: &App) {
    use crate::usage::{self, by_model, daily, days_in, level, on_day, short, weekday};
    let area = pad(area);
    let month = app.usage_month.clone();
    let rows = by_model(&app.usage_cache);
    let filter: Option<&str> = if app.usage_model == 0 { None } else { rows.get(app.usage_model - 1).map(|r| r.0.as_str()) };
    let fname = filter.unwrap_or("all models").to_string();
    let data = daily(&app.usage_cache, &month, filter);
    let month_total: u64 = data.iter().sum();
    let answers = app.usage_cache.iter().filter(|e| filter.is_none_or(|m| e.model == m)).count();
    let max = data.iter().copied().max().unwrap_or(0);
    let now = usage::now();
    let is_now = month == usage::month_of(now);
    let today = if is_now { usage::day_of(now) } else { 0 };

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(10)])
        .split(area);
    let head = vec![
        stats_tabs(app),
        Line::from(""),
        Line::from(vec![
            Span::styled("  ◂ ", Style::default().fg(th().dim)),
            Span::styled(usage::month_title(&month), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
            Span::styled(" ▸", Style::default().fg(th().dim)),
            Span::styled("     model ", Style::default().fg(DIM)),
            Span::styled(fname, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            Span::styled(" (m)", Style::default().fg(DIM)),
        ]),
    ];
    f.render_widget(Paragraph::new(head), outer[0]);

    // ---- left: big total + calendar ----
    let mut left: Vec<Line> = Vec::new();
    left.push(Line::from(""));
    for l in big_text(&short(month_total).to_uppercase()) {
        let mut sp = vec![Span::raw("  ")];
        sp.extend(l.spans);
        left.push(Line::from(sp));
    }
    left.push(Line::from(Span::styled(
        format!("  tokens in {}  ·  {answers} answers", usage::MONTH_NAMES[(usage::ym(&month).1 as usize).clamp(1, 12) - 1]),
        Style::default().fg(DIM),
    )));
    // where the tokens went, and how the month was used
    let (mp, mc) = app.usage_cache.iter().filter(|e| filter.is_none_or(|m| e.model == m)).fold((0u64, 0u64), |a, e| (a.0 + e.prompt, a.1 + e.completion));
    if mp + mc > 0 {
        let split = 24usize;
        let pw = ((mp as f64 / (mp + mc) as f64) * split as f64).round() as usize;
        left.push(Line::from(vec![
            Span::raw("  "),
            Span::styled("█".repeat(pw), Style::default().fg(crate::theme::rgb(th().top))),
            Span::styled("█".repeat(split - pw), Style::default().fg(Color::Rgb(110, 200, 255))),
        ]));
        left.push(Line::from(vec![
            Span::styled("  ■ ", Style::default().fg(crate::theme::rgb(th().top))),
            Span::styled(format!("prompt {}", short(mp)), Style::default().fg(FG)),
            Span::styled("   ■ ", Style::default().fg(Color::Rgb(110, 200, 255))),
            Span::styled(format!("answers {}", short(mc)), Style::default().fg(FG)),
        ]));
    }
    let (days_used, per_day, busiest) = usage::month_summary(&data);
    if days_used > 0 {
        let mut t = format!("  {days_used} day{} used  ·  {} / day", if days_used == 1 { "" } else { "s" }, short(per_day));
        if let Some((d, v)) = busiest {
            t.push_str(&format!("  ·  top {} {d} ({})", &WEEKDAYS[weekday(&month, d) as usize][..3], short(v)));
        }
        left.push(dim_line(&t));
    }
    if app.usage_cache.iter().any(|e| e.est) {
        left.push(dim_line("  ≈ some answers estimated (server sent no counts)"));
    }
    left.push(Line::from(""));
    left.push(Line::from(Span::styled("   Mo  Tu  We  Th  Fr  Sa  Su", Style::default().fg(th().dim).add_modifier(Modifier::BOLD))));
    let days = days_in(&month);
    let first = weekday(&month, 1) as usize;
    let mut cells: Vec<Option<u32>> = vec![None; first];
    cells.extend((1..=days).map(Some));
    for week in cells.chunks(7) {
        let mut sp = vec![Span::raw("  ")];
        for c in week {
            match c {
                None => sp.push(Span::raw("    ")),
                Some(d) => {
                    let v = data[*d as usize - 1];
                    let lv = level(v, max);
                    let future = today > 0 && *d > today;
                    let (dot, col) = match (lv, future) {
                        (_, true) => ("·", Color::Rgb(45, 45, 45)),
                        (0, _) => ("·", Color::Rgb(85, 85, 85)),
                        (l, _) => ("●", heat(l)),
                    };
                    let on = *d == app.usage_day;
                    let br = Style::default().fg(WHITE).add_modifier(Modifier::BOLD);
                    sp.push(Span::styled(if on { "[" } else { " " }, br));
                    sp.push(Span::styled(dot, Style::default().fg(col).add_modifier(Modifier::BOLD)));
                    sp.push(Span::styled(if on { "]" } else { " " }, br));
                    sp.push(Span::raw(" "));
                }
            }
        }
        left.push(Line::from(sp));
    }
    left.push(Line::from(""));
    let mut legend = vec![Span::styled("   less ", Style::default().fg(DIM))];
    for l in 1..=4 {
        legend.push(Span::styled("● ", Style::default().fg(heat(l))));
    }
    legend.push(Span::styled("more", Style::default().fg(DIM)));
    left.push(Line::from(legend));
    // narrow but tall window (sideways monitor): the day + by-model column
    // goes under the calendar instead of being squeezed beside it
    let body = outer[1];
    let stacked = body.width < 46 + 46 && body.height >= 50;
    let cols: Vec<Rect> = if stacked {
        let top = (left.len() as u16 + 1).min(body.height); // big total, summary, calendar, legend
        vec![
            Rect { height: top, ..body },
            Rect { x: body.x + 2, y: body.y + top, width: body.width.saturating_sub(2), height: body.height - top },
        ]
    } else {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(46), Constraint::Min(30)])
            .split(body)
            .to_vec()
    };

    f.render_widget(Paragraph::new(left), cols[0]);

    // ---- right: selected day + month by model ----
    let mut right: Vec<Line> = vec![Line::from("")];
    // model names shrink so the numbers always fit the column
    let rw = cols[1].width as usize;
    let nw = rw.saturating_sub(20).clamp(10, 28);
    let d = app.usage_day;
    let day_entries = on_day(&app.usage_cache, d, filter);
    let (dp, dc) = day_entries.iter().fold((0, 0), |a, e| (a.0 + e.prompt, a.1 + e.completion));
    let mn = usage::MONTH_NAMES[(usage::ym(&month).1 as usize).clamp(1, 12) - 1];
    right.push(Line::from(vec![
        Span::styled(format!("{} {d} {mn}", WEEKDAYS[weekday(&month, d) as usize]), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
        Span::styled(if d == today { "  · today" } else { "" }, Style::default().fg(th().accent)),
    ]));
    right.push(Line::from(vec![
        Span::styled(short(dp + dc), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        Span::styled(
            if rw >= 62 {
                format!(" tokens  ·  {} answers  ·  prompt {}  ·  completion {}", day_entries.len(), short(dp), short(dc))
            } else if rw < 46 {
                format!(" tokens  ·  {} ans", day_entries.len())
            } else {
                format!(" tokens  ·  {} ans  ·  ↑{} ↓{}", day_entries.len(), short(dp), short(dc))
            },
            Style::default().fg(DIM),
        ),
    ]));
    let mut day_models = by_model(&day_entries.iter().map(|e| (*e).clone()).collect::<Vec<_>>());
    day_models.truncate(4);
    for (m, n, p, c, _) in &day_models {
        let name: String = m.chars().take(nw).collect();
        right.push(Line::from(vec![
            Span::styled(format!("  {name:<nw$}"), Style::default().fg(FG)),
            Span::styled(format!(" {:>7}  {n} ans", short(p + c)), Style::default().fg(DIM)),
        ]));
    }
    if day_entries.is_empty() {
        right.push(dim_line("  no answers that day"));
    }
    right.push(Line::from(""));
    right.push(Line::from(Span::styled(format!("{mn} by model"), Style::default().fg(th().dim).add_modifier(Modifier::BOLD))));
    if rows.is_empty() {
        right.push(dim_line("  no answers recorded this month"));
    }
    for (i, (m, n, p, c, est)) in rows.iter().enumerate() {
        let on = app.usage_model == i + 1;
        let name: String = m.chars().take(nw).collect();
        right.push(Line::from(vec![
            Span::styled(if on { "▌ " } else { "  " }, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{name:<nw$}"), row_style(on)),
            Span::styled(format!(" {:>7}  {n} ans{}", short(p + c), if *est { " ≈" } else { "" }), Style::default().fg(if on { FG } else { DIM })),
        ]));
        // speeds + context of that model this month (when the server told us)
        let (tps, pp, used, ctx) = usage::speed_ctx(&app.usage_cache, m);
        let mut parts: Vec<String> = Vec::new();
        if tps > 0.0 {
            parts.push(format!("write {}", rate(tps)));
        }
        if pp > 0.0 {
            parts.push(format!("read {}", rate(pp)));
        }
        if used > 0 {
            let of = if ctx > 0 { format!(" / {}", short(ctx)) } else { String::new() };
            parts.push(format!("ctx ≤ {}{of}", short(used)));
        }
        if *n > 0 && rw >= 60 {
            parts.push(format!("{} per answer", short(c / *n as u64)));
        }
        if !parts.is_empty() {
            right.push(Line::from(Span::styled(format!("    {}", parts.join("  ·  ")), Style::default().fg(DIM))));
        }
    }
    right.push(Line::from(""));
    right.push(dim_line(&format!("history: {}", crate::app::tilde(&usage::dir()))));
    let right_rows = right.len() as u16;
    let right: Vec<Line> = right.into_iter().map(|l| fit_line(l, rw)).collect();
    f.render_widget(Paragraph::new(right), cols[1]);

    // ---- bottom-right: the year's total, medium size ----
    let year = usage::ym(&month).0;
    let med = medium_rows(&short(app.usage_year).to_uppercase());
    let w = med.iter().map(|r| r.chars().count()).max().unwrap_or(0) as u16;
    let label = format!("{year} total");
    let bw = w.max(label.len() as u16) + 2;
    // only where it doesn't cover the by-model list (it sits bottom-right)
    let free_below = (area.y + area.height).saturating_sub(cols[1].y + right_rows);
    if area.width > bw + 50 && area.height > 14 && free_below >= 3 {
        let rect = Rect { x: area.x + area.width - bw, y: area.y + area.height - 3, width: bw, height: 3 };
        let mut lines: Vec<Line> = vec![Line::from(Span::styled(format!("{label:>width$}", width = bw as usize - 1), Style::default().fg(DIM)))];
        for (i, r) in med.into_iter().enumerate() {
            lines.push(Line::from(Span::styled(format!("{r:>width$}", width = bw as usize - 1), Style::default().fg(th().ramp[(i * 2).min(4)]).add_modifier(Modifier::BOLD))));
        }
        f.render_widget(Paragraph::new(lines), rect);
    }
}

fn req_all(rows: &[(String, u64, u64, u64, bool)]) -> u64 {
    rows.iter().map(|r| r.1).sum()
}

fn draw_stats(f: &mut Frame, area: Rect, app: &App) {
    if app.stats_tab == 1 {
        draw_usage(f, area, app);
        return;
    }
    // live chart: CPU and GPU utilisation, last ~2 minutes
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Length(12), Constraint::Min(0)])
        .split(area);
    f.render_widget(Paragraph::new(vec![stats_tabs(app), Line::from("")]), parts[0]);
    draw_load_chart(f, pad(parts[1]), app);
    let area = pad(parts[2]);
    let w = area.width as usize;
    let Some(s) = &app.stats else {
        f.render_widget(Paragraph::new(vec![Line::from(""), dim_line("    reading the system…")]), area);
        return;
    };
    let key = |t: &str| Span::styled(format!("  {t:<8}"), Style::default().fg(th().dim).add_modifier(Modifier::BOLD));
    let val = |t: String| Span::styled(t, Style::default().fg(FG));
    let dim = |t: String| Span::styled(t, Style::default().fg(DIM));
    let gap = || Span::raw("    ");
    let indent = || Span::raw("          ");
    let bar_w = if w >= 110 { 24 } else { 14 };
    let pct_bar = |v: f64| bar(v / 100.0, bar_w);
    let temp = |t: Option<f64>| t.map_or(String::new(), |t| format!("{t:.0}°C"));
    let mut lines: Vec<Line> = vec![Line::from("")];

    // CPU
    let c = &s.cpu;
    lines.push(Line::from(vec![key("CPU"), val(c.model.clone()), dim(format!("  ·  {} threads", c.threads))]));
    let mut row = vec![indent(), pct_bar(c.total), val(format!("  {:>3.0}%", c.total))];
    if c.temp.is_some() {
        row.extend([gap(), val(temp(c.temp))]);
    }
    if c.mhz_avg > 0.0 {
        row.extend([gap(), val(format!("{:.1} GHz", c.mhz_avg / 1000.0)), dim(format!(" avg · {:.1} max", c.mhz_max / 1000.0))]);
    }
    lines.push(Line::from(row));
    // one cell per thread, height = load
    if !c.cores.is_empty() && w > 14 + 10 {
        let ticks = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let mut row = vec![indent()];
        for v in c.cores.iter().take(w.saturating_sub(24)) {
            let i = ((v / 100.0) * 7.0).round().clamp(0.0, 7.0) as usize;
            let col = if *v > 90.0 { Color::Rgb(255, 80, 80) } else { crate::theme::rgb(crate::theme::lerp(th().bottom, th().top, v / 100.0)) };
            row.push(Span::styled(ticks[i].to_string(), Style::default().fg(col)));
        }
        row.push(dim("  per thread".into()));
        lines.push(Line::from(row));
    }
    lines.push(Line::from(""));

    // GPU
    if s.gpus.is_empty() {
        lines.push(Line::from(vec![key("GPU"), dim("no NVIDIA GPU found".into())]));
    }
    for g in &s.gpus {
        lines.push(Line::from(vec![key("GPU"), val(g.name.clone())]));
        let mut row = vec![indent(), pct_bar(g.util), val(format!("  {:>3.0}%", g.util))];
        if g.temp.is_some() {
            row.extend([gap(), val(temp(g.temp))]);
        }
        if let Some(p) = g.power {
            row.extend([gap(), val(format!("{p:.0} W"))]);
            if let Some(l) = g.power_limit {
                row.push(dim(format!(" / {l:.0}")));
            }
        }
        if let Some(cl) = g.clock {
            row.extend([gap(), val(format!("{cl:.0} MHz"))]);
            if let Some(m) = g.clock_max {
                row.push(dim(format!(" / {m:.0}")));
            }
        }
        if let Some(m) = g.mem_clock {
            row.push(dim(format!("  ·  mem {m:.0} MHz")));
        }
        lines.push(Line::from(row));
        let frac = if g.mem_total > 0.0 { g.mem_used / g.mem_total } else { 0.0 };
        lines.push(Line::from(vec![
            indent(),
            bar(frac, bar_w),
            val(format!("  {:.1} / {:.1} GB", g.mem_used / 1024.0, g.mem_total / 1024.0)),
            dim("  VRAM".into()),
        ]));
    }
    lines.push(Line::from(""));

    // memory
    let m = &s.mem;
    let used = m.total.saturating_sub(m.available);
    let mut row = vec![
        key("MEMORY"),
        bar(if m.total > 0 { used as f64 / m.total as f64 } else { 0.0 }, bar_w),
        val(format!("  {} / {}", gb(used), gb(m.total))),
        dim("  RAM".into()),
    ];
    if m.swap_total > 0 {
        let su = m.swap_total.saturating_sub(m.swap_free);
        row.extend([gap(), val(format!("{} / {}", gb(su), gb(m.swap_total))), dim("  swap".into())]);
    }
    lines.push(Line::from(row));
    let (sram, svram): (u64, u64) = s.servers.values().fold((0, 0), |a, v| (a.0 + v.ram, a.1 + v.vram));
    if !s.servers.is_empty() {
        lines.push(Line::from(vec![indent(), dim(format!("model servers hold {} RAM · {} VRAM", gb(sram), gb(svram)))]));
    }
    lines.push(Line::from(""));

    // servers: one row per model of the profile
    let label_w = w.saturating_sub(60).clamp(12, 30);
    lines.push(Line::from(vec![
        Span::styled(format!("  {:<lw$}", "SERVERS", lw = label_w + 2), Style::default().fg(th().dim).add_modifier(Modifier::BOLD)),
        dim(format!("  {:<6}{:>8} {:>8} {:>5} {:>7}   now", "port", "ram", "vram", "cpu", "up")),
    ]));
    for (i, md) in app.models.iter().enumerate() {
        let label: String = if md.label.chars().count() > label_w { format!("{}…", md.label.chars().take(label_w - 1).collect::<String>()) } else { md.label.clone() };
        let (gen, pp, _, _) = crate::usage::speed_ctx(&app.stats_recent, &md.label);
        let avg = if gen > 0.0 {
            let mut t = format!("avg {gen:.1} t/s");
            if pp > 0.0 {
                t.push_str(&format!(" · prompt {}", rate(pp)));
            }
            t
        } else {
            String::new()
        };
        match s.servers.get(&md.port) {
            Some(sv) => {
                use crate::sampler::Activity;
                let (now, ncol) = match &sv.activity {
                    Activity::Generating(r) => (format!("▶ writing {}", rate(*r)), Color::Green),
                    Activity::Prompt(d, t, r) => {
                        // llama-server often reports progress only at the end
                        let txt = if *d == 0 || *r <= 0.0 {
                            format!("◐ reading prompt · {} tokens", crate::usage::short(*t))
                        } else {
                            format!("◐ reading prompt {}% · {}", if *t > 0 { d * 100 / t } else { 0 }, rate(*r))
                        };
                        (txt, Color::Rgb(230, 190, 80))
                    }
                    Activity::Idle => ("idle".to_string(), DIM),
                    Activity::Unknown => ("loading…".to_string(), Color::Rgb(230, 190, 80)),
                };
                lines.push(Line::from(vec![
                    Span::styled("  ● ", Style::default().fg(Color::Green)),
                    Span::styled(format!("{label:<label_w$}"), Style::default().fg(WHITE)),
                    dim(format!("  :{:<5}", md.port)),
                    val(format!("{:>8} {:>8} {:>4.0}% {:>7}", gb(sv.ram), gb(sv.vram), sv.cpu, uptime(sv.uptime))),
                    Span::styled(format!("   {now}"), Style::default().fg(ncol).add_modifier(Modifier::BOLD)),
                ]));
            }
            None => {
                let size = app.sizes.get(i).map(|x| x.0.clone()).unwrap_or_default();
                lines.push(Line::from(vec![
                    Span::styled("  ○ ", Style::default().fg(DIM)),
                    Span::styled(format!("{label:<label_w$}"), Style::default().fg(FG)),
                    dim(format!("  :{:<5}", md.port)),
                    dim(format!("stopped · {size} on disk")),
                ]));
            }
        }
        if !avg.is_empty() {
            lines.push(Line::from(vec![Span::raw("      "), dim(format!("{avg}  (this month)"))]));
        }
    }
    f.render_widget(Paragraph::new(lines), area);
}

/// "1.2k t/s" / "74.2 t/s".
fn rate(r: f64) -> String {
    if r >= 1000.0 {
        format!("{:.1}k t/s", r / 1000.0)
    } else {
        format!("{r:.1} t/s")
    }
}

/// Bytes as "18.2 GB" / "512 MB".
fn gb(b: u64) -> String {
    let g = b as f64 / 1_073_741_824.0;
    if g >= 1.0 {
        format!("{g:.1} GB")
    } else {
        format!("{:.0} MB", b as f64 / 1_048_576.0)
    }
}

/// Seconds as "3d 4h", "1h 12m", "5m".
fn uptime(s: u64) -> String {
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

fn draw_help(f: &mut Frame, area: Rect, app: &App) {
    let txt = match app.screen {
        Screen::Menu => "  ↑↓ move   ⏎ chat   x start/stop   R restart   s settings   p profiles   t stats   ? keys   q quit",
        Screen::Settings => "  ↑↓ field   ◂▸ change   esc back   q quit",
        Screen::Stats if app.stats_tab == 1 => "  tab system   ←→ day   ↑↓ week   [ ] month   m model   home today   esc back",
        Screen::Stats => "  tab usage   r refresh   esc back   q quit",
        Screen::Skills if area.width >= 90 => "  ↑↓ move   space auto   ⏎ use   a add   u update   i import   d delete   esc back",
        Screen::Skills => "  ␣ auto  ⏎ use  a add  u upd  i imp  d del  esc",
        _ => "",
    };
    // narrow terminal: drop the verbose labels so the whole line fits
    let status_w = if app.status.is_empty() { 0 } else { app.status.chars().count() + 4 };
    let short = "  ↑↓ ⏎ chat  x srv  R  s set  p prof  t stats  ? keys  q quit";
    let txt = if app.screen == Screen::Menu && (area.width as usize) < txt.chars().count() + status_w + 2 {
        if (area.width as usize) < short.chars().count() + status_w + 2 {
            "  ↑↓ ⏎ x R s p t ? q"
        } else {
            short
        }
    } else {
        txt
    };
    let mut spans = vec![Span::styled(txt, Style::default().fg(DIM))];
    if !app.status.is_empty() {
        spans.push(Span::styled(
            format!("    {}", app.status),
            Style::default().fg(Color::Green).add_modifier(Modifier::BOLD),
        ));
    }
    f.render_widget(
        Paragraph::new(Line::from(spans)).block(
            Block::default()
                .borders(Borders::TOP)
                .border_style(Style::default().fg(th().dim)),
        ),
        area,
    );
}

pub(crate) fn centered_rect(w: u16, h: u16, area: Rect) -> Rect {
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect {
        x,
        y,
        width: w.min(area.width),
        height: h.min(area.height),
    }
}

/// Centered settings modal over the chat; background dimmed, Esc closes.
fn draw_settings_modal(f: &mut Frame, area: Rect, app: &App) {
    // fade what is behind the popup (terminal "blur")
    blur(f, area);

    let rows = setting_rows(app);
    let w = 70u16.min(area.width); // room for the model name in the hints
    let h = (rows.len() as u16) + 4;
    let rect = centered_rect(w, h, area);
    f.render_widget(Clear, rect);

    let mut lines: Vec<Line> = vec![Line::from("")];
    for (i, (name, val, hint)) in rows.iter().enumerate() {
        let sel = app.settings_idx == i;
        lines.push(Line::from(vec![
            Span::styled(if sel { " ▌ " } else { "   " }, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<14}", name), row_style(sel)),
            Span::styled("◂ ", Style::default().fg(th().dim)),
            Span::styled(format!("{:^9}", val), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            Span::styled(" ▸", Style::default().fg(th().dim)),
            Span::styled(format!("  {hint}"), Style::default().fg(DIM)),
        ]));
    }
    lines.push(Line::from(Span::styled(
        "   ↑↓ move   ◂▸ change   esc close",
        Style::default().fg(DIM),
    )));

    let block = Block::default()
        .title(Span::styled(" SETTINGS ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

/// Terminal "blur" behind popups: the screen stays faintly visible but
/// fades into the theme's backdrop (colors flattened, bold dropped).
pub(crate) fn blur(f: &mut Frame, area: Rect) {
    let bg = th().backdrop;
    let fg = crate::theme::rgb(crate::theme::lerp((58, 58, 58), th().bottom, 0.25));
    let buf = f.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            cell.set_style(Style::default().fg(fg).bg(bg).remove_modifier(Modifier::BOLD | Modifier::ITALIC));
        }
    }
}

/// Centered picker for commands used without an argument.
fn draw_picker(f: &mut Frame, area: Rect, app: &App) {
    use crate::app::{effort_desc, short_tokens, PickKind};
    let Some(p) = &app.picker else { return };
    blur(f, area);
    let sel_row = |on: bool| if on { " ▌ " } else { "   " };
    let mut lines: Vec<Line> = vec![Line::from("")];
    let title = match p.kind {
        PickKind::Model => " MODEL ",
        PickKind::Effort => " REASONING ",
        PickKind::Profile => " PROFILE ",
        PickKind::Export => " EXPORT ",
        PickKind::Mode => " MODE ",
    };
    match p.kind {
        PickKind::Model => {
            for (i, m) in app.models.iter().enumerate() {
                let on = i == p.idx;
                let up = app.running.get(i).copied().unwrap_or(false);
                let size = app.sizes.get(i).map(|s| s.0.clone()).unwrap_or_default();
                lines.push(Line::from(vec![
                    Span::styled(sel_row(on), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{} ", i + 1), Style::default().fg(th().dim)),
                    Span::styled(if up { "● " } else { "○ " }, Style::default().fg(if up { Color::Green } else { DIM })),
                    Span::styled(format!("{:<30}", m.label), row_style(on)),
                    Span::styled(format!("{:<9}", size), Style::default().fg(DIM)),
                    Span::styled(if i == app.chat_model { "current" } else { "" }, Style::default().fg(th().dim)),
                ]));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("   ↑↓ / 1-9 pick · ⏎ switch (new chat) · esc close", Style::default().fg(DIM))));
        }
        PickKind::Effort => {
            let c = &app.cfg;
            let rows = [
                ("effort", c.effort.clone(), effort_desc(c, &c.effort)),
                ("reasoning", c.reasoning.clone(), match c.reasoning.as_str() {
                    "on" => "model always thinks".to_string(),
                    "off" => "no thinking, fast answers".to_string(),
                    _ => "the server's default".to_string(),
                }),
                ("low limit", short_tokens(c.budget_low as u64), "thinking tokens for low".to_string()),
                ("medium limit", short_tokens(c.budget_medium as u64), "thinking tokens for medium".to_string()),
            ];
            for (i, (name, val, hint)) in rows.iter().enumerate() {
                let on = i == p.idx;
                lines.push(Line::from(vec![
                    Span::styled(sel_row(on), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{:<13}", name), row_style(on)),
                    Span::styled("◂ ", Style::default().fg(th().dim)),
                    Span::styled(format!("{:^8}", val), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                    Span::styled(" ▸", Style::default().fg(th().dim)),
                    Span::styled(format!("  {hint}"), Style::default().fg(DIM)),
                ]));
            }
            // stats under the choices
            let st = app.reasoning_stats();
            let stat = |k: &str, v: String| {
                Line::from(vec![
                    Span::styled(format!("     {:<11}", k), Style::default().fg(th().dim)),
                    Span::styled(v, Style::default().fg(FG)),
                ])
            };
            let secs = |ms: u64| format!("{:.1}s", ms as f64 / 1000.0);
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("   ─ last answer ─────────────────────────────────", Style::default().fg(th().dim))));
            match st.last {
                Some((think, ms, answer)) => {
                    let mut t = if think == 0 { "none".to_string() } else { format!("~{} tokens · {}", short_tokens(think), secs(ms)) };
                    if let Some(b) = st.budget {
                        if think > 0 && think * 10 >= b as u64 * 9 {
                            t.push_str(&format!("  (hit the {} limit)", short_tokens(b as u64)));
                        }
                    }
                    lines.push(stat("thinking", t));
                    let speed = st.tps.map_or(String::new(), |s| format!(" · {s:.1} t/s"));
                    lines.push(stat("answer", format!("{} tokens{speed}", short_tokens(answer))));
                    if let Some((used, size)) = st.ctx {
                        let pct = if size > 0 { used * 100 / size } else { 0 };
                        lines.push(stat("context", format!("{} / {} ({pct} %)", short_tokens(used), short_tokens(size))));
                    }
                }
                None => lines.push(stat("", "no answer yet in this chat".into())),
            }
            lines.push(Line::from(Span::styled("   ─ this chat ───────────────────────────────────", Style::default().fg(th().dim))));
            lines.push(stat(
                "answers",
                format!("{} · thinking ~{} tokens · {}", st.answers, short_tokens(st.think_total), secs(st.think_ms_total)),
            ));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("   ↑↓ row · ◂▸ change · 1-3 effort · ⏎/esc close", Style::default().fg(DIM))));
        }
        PickKind::Profile => {
            for (i, (slug, pr)) in app.prof_list.iter().enumerate() {
                let on = i == p.idx;
                lines.push(Line::from(vec![
                    Span::styled(sel_row(on), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                    Span::styled(if *slug == app.cfg.profile { "★ " } else { "  " }, Style::default().fg(Color::Rgb(230, 190, 80))),
                    if slug == crate::profile::DEFAULT {
                        Span::styled(format!("◭ {:<10}", pr.title.to_lowercase()), Style::default().fg(Color::Rgb(140, 140, 140)))
                    } else {
                        Span::styled(format!("{:<12}", pr.title), row_style(on))
                    },
                    Span::styled(format!("{} · {}", pr.theme_name(), pr.art_name()), Style::default().fg(DIM)),
                ]));
            }
            let on = p.idx >= app.prof_list.len();
            lines.push(Line::from(vec![
                Span::styled(sel_row(on), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                Span::styled("  manage profiles…", if on { row_style(true) } else { Style::default().fg(th().accent) }),
            ]));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("   ↑↓ pick · ⏎ switch · esc close", Style::default().fg(DIM))));
        }
        PickKind::Mode => {
            let rows = [
                ("plan", "read-only; the model writes a plan"),
                ("ask", "asks before every change"),
                ("auto", "edits run; shell and server restarts ask"),
                ("full", "nothing asks except the always-ask list"),
            ];
            for (i, (name, hint)) in rows.iter().enumerate() {
                let on = i == p.idx;
                let cur = app.mode == crate::app::ChatMode::ALL[i];
                lines.push(Line::from(vec![
                    Span::styled(sel_row(on), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{} ", i + 1), Style::default().fg(th().dim)),
                    Span::styled(format!("{:<8}", name), row_style(on)),
                    Span::styled(format!("{:<42}", hint), Style::default().fg(DIM)),
                    Span::styled(if cur { "current" } else { "" }, Style::default().fg(th().dim)),
                ]));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("   ↑↓ / 1-4 pick · ⏎ set · esc close", Style::default().fg(DIM))));
        }
        PickKind::Export => {
            lines.push(Line::from(Span::styled("   Save the chat as Markdown to:", Style::default().fg(FG))));
            lines.push(Line::from(""));
            let avail = 50usize;
            lines.push(Line::from(vec![
                Span::styled(" ▌ ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                Span::styled(tail_fit(&p.input, avail), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
                Span::styled(if app.cursor_on() { "▌" } else { " " }, Style::default().fg(th().dim)),
            ]));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("   type a path (~ ok) · ⏎ save · esc close", Style::default().fg(DIM))));
        }
    }
    let w = 62u16;
    let rect = centered_rect(w, lines.len() as u16 + 2, area);
    f.render_widget(Clear, rect);
    let block = Block::default()
        .title(Span::styled(title, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

/// "Update available" popup, shown once at start when origin is newer.
fn draw_update_modal(f: &mut Frame, area: Rect, app: &App) {
    blur(f, area);
    let new = app.update_avail.clone().unwrap_or_default();
    let key = |k: &str, what: &str| {
        Line::from(vec![
            Span::styled(format!("   {:<6}", k), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
            Span::styled(what.to_string(), Style::default().fg(FG)),
        ])
    };
    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("   v", Style::default().fg(DIM)),
            Span::styled(crate::version().to_string(), Style::default().fg(DIM)),
            Span::styled("  →  ", Style::default().fg(th().dim)),
            Span::styled(format!("v{new}"), Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)),
        ]),
        Line::from(""),
        key("u ⏎", "update now (pull, build, restart)"),
        key("n", "skip this version"),
        key("esc", "later  (U in the menu)"),
        Line::from(""),
    ];
    let rect = centered_rect(48, lines.len() as u16 + 2, area);
    f.render_widget(Clear, rect);
    let block = Block::default()
        .title(Span::styled(" UPDATE AVAILABLE ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

/// "Forget these memories?" popup (asked by the model or /forget).
fn draw_forget_modal(f: &mut Frame, area: Rect, app: &App) {
    if !app.forget_on_top() {
        return;
    }
    let Some(hits) = &app.forget_ask else { return };
    fact_modal(f, area, " FORGET? ", hits, [("y ⏎", "forget"), ("esc", "keep")]);
}

/// "Remember these facts?" popup (memory = ask).
fn draw_remember_modal(f: &mut Frame, area: Rect, app: &App) {
    if !app.remember_on_top() {
        return;
    }
    let Some(facts) = &app.remember_ask else { return };
    fact_modal(f, area, " REMEMBER? ", facts, [("y ⏎", "save"), ("esc", "skip")]);
}

/// A list of memory facts with the file each goes to, and two answers.
fn fact_modal(f: &mut Frame, area: Rect, title: &str, hits: &[(std::path::PathBuf, String)], keys: [(&str, &str); 2]) {
    blur(f, area);
    let max = area.width.saturating_sub(16).max(30) as usize;
    let mut lines = vec![Line::from("")];
    for (p, fact) in hits.iter().take(8) {
        let place = if *p == crate::memory::global_path() { "global" } else { "profile" };
        let t: String = fact.chars().take(max).collect();
        lines.push(Line::from(vec![
            Span::styled(format!("   {place:<8}"), Style::default().fg(DIM)),
            Span::styled(t, Style::default().fg(WHITE)),
        ]));
    }
    if hits.len() > 8 {
        lines.push(Line::from(Span::styled(format!("   … and {} more", hits.len() - 8), Style::default().fg(DIM))));
    }
    lines.push(Line::from(""));
    for (k, what) in keys {
        lines.push(Line::from(vec![
            Span::styled(format!("   {:<6}", k), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
            Span::styled(what, Style::default().fg(FG)),
        ]));
    }
    lines.push(Line::from(""));
    let w = (lines.iter().map(|l| l.width() as u16).max().unwrap_or(40) + 6).clamp(44, area.width.saturating_sub(4).max(44));
    let rect = centered_rect(w, lines.len() as u16 + 2, area);
    f.render_widget(Clear, rect);
    let block = Block::default()
        .title(Span::styled(title.to_string(), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

/// Width of a choice popup over the chat, and the wrap width of its body.
fn popup_width(area: Rect) -> (u16, usize) {
    let w = area.width.saturating_sub(4).clamp(1, 90);
    (w, (w as usize).saturating_sub(6).max(8))
}

/// A choice popup over the chat (approval, LOOP?, ask_user): an optional head line, a
/// scrollable body, the option rows, the note line when open, and a key hint.
pub(crate) struct ChoicePopup<'a> {
    pub title: String,
    /// one line above the body (approval: why it asks)
    pub head: Option<Line<'static>>,
    pub body: Vec<Line<'static>>,
    /// a long label wraps onto up to `OPTION_ROWS` rows
    pub options: Vec<(char, String)>,
    /// the note line, when it is open
    pub note: Option<&'a str>,
    /// what esc does here: "no", "stop" or "skip"
    pub esc: &'static str,
}

/// Most rows one option of a choice popup takes.
const OPTION_ROWS: usize = 3;

/// Draw a choice popup. Its selection and scroll live in `ui` (`ApprovalUi`).
pub(crate) fn draw_choice_popup(f: &mut Frame, area: Rect, ui: &crate::convo::ApprovalUi, p: ChoicePopup) {
    let (w, inner) = popup_width(area);
    let labels: Vec<Vec<String>> = p
        .options
        .iter()
        .map(|(_, label)| {
            let mut rows = wrap(label, inner.saturating_sub(2).max(1));
            if rows.len() > OPTION_ROWS {
                rows.truncate(OPTION_ROWS);
                rows[OPTION_ROWS - 1].push('…');
            }
            rows
        })
        .collect();
    // fixed rows: top, head + blank, options, note, hint, blank, borders
    let fixed = p.head.is_some() as usize + labels.iter().map(Vec::len).sum::<usize>() + p.note.is_some() as usize + 6;
    let max_body = (area.height as usize * 6 / 10).max(3).min((area.height as usize).saturating_sub(fixed).max(1));
    let body_h = p.body.len().min(max_body);
    let max = p.body.len().saturating_sub(body_h);
    ui.max_scroll.set(max as u16);
    let top = (ui.scroll as usize).min(max);

    let mut lines: Vec<Line> = vec![Line::from("")];
    if let Some(head) = p.head {
        lines.push(head);
        lines.push(Line::from(""));
    }
    lines.extend(p.body.into_iter().skip(top).take(body_h));
    lines.push(Line::from(""));
    for (i, ((key, _), rows)) in p.options.iter().zip(labels).enumerate() {
        let on = i == ui.sel;
        for (n, row) in rows.into_iter().enumerate() {
            lines.push(Line::from(vec![
                Span::styled(if on && n == 0 { " ▌ " } else { "   " }, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                Span::styled(if n == 0 { format!("{key}  ") } else { "   ".into() }, Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
                Span::styled(row, row_style(on)),
            ]));
        }
    }
    let hint = if let Some(text) = p.note {
        lines.push(Line::from(vec![
            Span::styled("   ❯ ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{text}▏"), Style::default().fg(WHITE)),
        ]));
        "⏎ send · esc back".to_string()
    } else if max > 0 {
        format!("↑↓ pick · ⏎ choose · PgUp PgDn scroll · esc {}", p.esc)
    } else {
        format!("↑↓ pick · ⏎ choose · esc {}", p.esc)
    };
    lines.push(Line::from(Span::styled(format!("   {hint}"), Style::default().fg(DIM))));
    lines.push(Line::from(""));

    let rect = centered_rect(w, lines.len() as u16 + 2, area);
    f.render_widget(Clear, rect);
    let block = Block::default()
        .title(Span::styled(p.title, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

/// Loop question over the chat: the calls the model repeated, then the answers
/// (keys 1-3, ↑↓ + ⏎). The held call has not run.
fn draw_loop_ask(f: &mut Frame, area: Rect, app: &App) {
    use crate::convo::LOOP_OPTIONS;
    let Some(ask) = &app.convo.loop_ask else { return };
    blur(f, area);
    let (_, inner) = popup_width(area);
    let orange = Color::Rgb(230, 190, 80);
    let mut body: Vec<Line> = Vec::new();
    for call in &ask.cycle {
        let arg = crate::tool_view::arg(&call.name, &call.args);
        let line = secrets::shown(&match call.name.as_str() {
            "shell" => format!("$ {arg}"),
            _ => format!("{} {arg}", crate::tool_view::display_name(&call.name)),
        });
        for l in wrap(&line, inner) {
            body.push(Line::from(Span::styled(format!(" {l}"), Style::default().fg(FG))));
        }
    }
    draw_choice_popup(
        f,
        area,
        &app.approval_ui,
        ChoicePopup {
            title: " LOOP? ".into(),
            head: Some(Line::from(Span::styled(" the model repeated the same commands 3 times:", Style::default().fg(orange)))),
            body,
            options: LOOP_OPTIONS.iter().map(|(k, l)| (*k, l.to_string())).collect(),
            note: app.approval_ui.tell.as_deref(),
            esc: "stop",
        },
    );
}

/// The model's `ask_user` question over the chat: its options, then "other…"
/// (number keys, ↑↓ + ⏎; with `multi` the ticked ones are marked).
fn draw_user_ask(f: &mut Frame, area: Rect, app: &App) {
    let Some(q) = &app.convo.user_ask else { return };
    blur(f, area);
    let (_, inner) = popup_width(area);
    let body = wrap(&secrets::shown(&q.question), inner)
        .into_iter()
        .map(|l| Line::from(Span::styled(format!(" {l}"), Style::default().fg(WHITE))))
        .collect();
    let mut options: Vec<(char, String)> = Vec::new();
    for (i, (o, on)) in q.options.iter().zip(&q.ticked).enumerate() {
        let mark = match (q.multi, on) {
            (false, _) => "",
            (true, true) => "[x] ",
            (true, false) => "[ ] ",
        };
        let text = secrets::shown(o).split_whitespace().collect::<Vec<_>>().join(" ");
        options.push((char::from(b'1' + i as u8), format!("{mark}{text}")));
    }
    options.push((char::from(b'1' + q.options.len() as u8), "other…".into()));
    let head = q.multi.then(|| Line::from(Span::styled(" choose one or more: number or space ticks, ⏎ sends", Style::default().fg(DIM))));
    draw_choice_popup(
        f,
        area,
        &app.approval_ui,
        ChoicePopup { title: " QUESTION ".into(), head, body, options, note: app.approval_ui.tell.as_deref(), esc: "skip" },
    );
}

/// Most source lines of a tool's arguments the popups draw (the popup scrolls;
/// the rest is counted). Keeps a huge `content` from making every frame slow.
const ARG_LINES: usize = 400;

/// Most wrapped rows one source line of an approval body takes; the rest is `…`.
const ROWS_PER_LINE: usize = 50;

/// The argument text of the approval popup (built once, see `Approval::new`),
/// wrapped to `inner` columns. A line past `ROWS_PER_LINE` rows is cut; text
/// past the popup's cap is named in red, so nothing is approved blind.
fn arg_body(text: &crate::tool_view::PopupText, inner: usize, body: &mut Vec<Line>, style: Style) {
    for l in &text.lines {
        let rows = wrap(l, inner);
        let cut = rows.len() > ROWS_PER_LINE;
        for row in rows.into_iter().take(ROWS_PER_LINE) {
            body.push(Line::from(Span::styled(row, style)));
        }
        if cut {
            body.push(Line::from(Span::styled("…", style)));
        }
    }
    if text.hidden > 0 {
        let msg = format!("⚠ {} lines not shown (too long) — say no if unsure", text.hidden);
        body.push(Line::from(Span::styled(msg, Style::default().fg(Color::Red))));
    }
}

/// Permission question over the chat: the tool and what it will do, then
/// the answers (keys 1-4, ↑↓ + ⏎). Long bodies scroll with PgUp / PgDn.
/// The body is the tool's diff, or its arguments capped by `approval_arg_rows`.
fn draw_approval(f: &mut Frame, area: Rect, app: &App) {
    use crate::convo::{shown_options, OPTIONS};
    let Some(ap) = &app.convo.approval else { return };
    blur(f, area);
    let (_, inner) = popup_width(area);
    let orange = Color::Rgb(230, 190, 80);

    // the body: what the tool will do
    let arg = |k: &str| secrets::shown(ap.call.args[k].as_str().unwrap_or_default());
    let mut body: Vec<Line> = Vec::new();
    let plain = |text: &str, style: Style, body: &mut Vec<Line>| {
        for l in wrap(text, inner) {
            body.push(Line::from(Span::styled(l, style)));
        }
    };
    match ap.call.name.as_str() {
        "shell" => plain(&format!("$ {}", arg("cmd")), Style::default().fg(WHITE), &mut body),
        // the diff was worked out when the question was asked (Approval::new)
        "edit" | "write" => {
            plain(&arg("path"), Style::default().fg(th().dim), &mut body);
            diff_body(&ap.diff, inner, &mut body);
        }
        // MCP and other argument-only tools: the path, then the arguments as text
        _ => arg_body(&ap.text, inner, &mut body, Style::default().fg(FG)),
    }

    let head = ap.always.then(|| {
        let reason = ap.reason.clone().unwrap_or_else(|| "always asks".into());
        Line::from(Span::styled(format!(" {reason}"), Style::default().fg(orange)))
    });
    let options = shown_options(ap.always)
        .into_iter()
        .map(|k| (k, OPTIONS.iter().find(|(c, _)| *c == k).map_or("", |(_, l)| *l).to_string()))
        .collect();
    draw_choice_popup(
        f,
        area,
        &app.approval_ui,
        ChoicePopup {
            title: format!(" ⚙ {} ", crate::tool_view::display_name(&ap.call.name)),
            head,
            body,
            options,
            note: app.approval_ui.tell.as_deref(),
            esc: "no",
        },
    );
}

/// Diff lines of an edit or write, coloured: `-` red, `+` green, context dim.
/// The mark is its own span, so `wrap` never eats the indent of context lines.
fn diff_body(lines: &[(char, String)], inner: usize, body: &mut Vec<Line>) {
    let dim = Style::default().fg(th().dim);
    for (c, text) in lines {
        let c = *c;
        let style = match c {
            '-' => Style::default().fg(Color::Red),
            '+' => Style::default().fg(Color::Green),
            _ => dim,
        };
        if c == '@' {
            body.push(Line::from(Span::styled("  ⋯", dim)));
            continue;
        }
        let mark = match c {
            '-' => "- ",
            '+' => "+ ",
            _ => "  ",
        };
        let mut parts = wrap(text, inner.saturating_sub(2).max(1));
        if parts.is_empty() {
            parts.push(String::new());
        }
        for (i, l) in parts.into_iter().enumerate() {
            let lead = if i == 0 { mark } else { "  " };
            body.push(Line::from(vec![Span::styled(lead, style), Span::styled(l, style)]));
        }
    }
}

/// "Not enough memory" popup before a server starts.
fn draw_mem_modal(f: &mut Frame, area: Rect, app: &App) {
    let Some(a) = &app.mem_ask else { return };
    blur(f, area);
    let key = |k: &str, what: String| {
        Line::from(vec![
            Span::styled(format!("   {:<6}", k), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
            Span::styled(what, Style::default().fg(FG)),
        ])
    };
    let names: Vec<String> = a.stop.iter().filter_map(|&j| app.models.get(j).map(|m| m.label.clone())).collect();
    let label = app.models.get(a.idx).map(|m| m.label.clone()).unwrap_or_default();
    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("   ", Style::default()),
            Span::styled(label, Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
            Span::styled(format!(" needs ~{}", crate::app::gb(a.need)), Style::default().fg(FG)),
        ]),
        Line::from(Span::styled(format!("   free now: {} (RAM + GPU)", if a.free < 1 << 30 { "under 1 GB".to_string() } else { crate::app::gb(a.free) }), Style::default().fg(DIM))),
        Line::from(""),
        key("y ⏎", format!("stop {} first", names.join(" + "))),
        key("s", "start anyway".into()),
        key("esc", "cancel".into()),
        Line::from(""),
    ];
    let w = (lines.iter().map(|l| l.width() as u16).max().unwrap_or(40) + 6).clamp(48, area.width.saturating_sub(4).max(48));
    let rect = centered_rect(w, lines.len() as u16 + 2, area);
    f.render_widget(Clear, rect);
    let block = Block::default()
        .title(Span::styled(" NOT ENOUGH MEMORY ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

/// Keys/shortcuts popup (F1 anywhere, `?` in the menu, `/keys` in chat).
fn draw_keys_modal(f: &mut Frame, area: Rect, app: &App) {
    blur(f, area);
    let groups: &[(&str, &[(&str, &str)])] = &[
        (
            "MENU",
            &[
                ("↑↓ / j k", "move"),
                ("⏎ / 1-9", "open chat"),
                ("x / R", "start-stop / restart server"),
                ("s / p / t", "settings / profiles / stats"),
                ("q", "quit"),
            ],
        ),
        (
            "CHAT",
            &[
                ("⏎ · /", "send · command popup"),
                ("Shift-Tab", "cycle plan / ask / auto / full"),
                ("Ctrl-O", "expand / collapse thinking + tool output"),
                ("↑ ↓", "previous / next message"),
                ("← → · Ctrl-A/E", "cursor · line start/end"),
                ("Ctrl-W · Ctrl-U", "delete word · clear input"),
                ("mouse drag", "select + copy"),
                ("wheel · PgUp PgDn", "scroll transcript"),
                ("Shift-↑↓", "scroll one line"),
                ("Home / End", "top / follow bottom"),
                ("esc", "stop answer · back to menu"),
            ],
        ),
        ("ANYWHERE", &[("F1", "this popup"), ("Ctrl-C", "quit")]),
    ];
    let mut lines: Vec<Line> = vec![Line::from("")];
    for (gi, (name, keys)) in groups.iter().enumerate() {
        if gi > 0 {
            lines.push(Line::from(""));
        }
        lines.push(Line::from(Span::styled(
            format!("  {name}"),
            Style::default().fg(th().dim).add_modifier(Modifier::BOLD),
        )));
        for (k, what) in keys.iter() {
            lines.push(Line::from(vec![
                Span::styled(format!("   {:<20}", k), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
                Span::styled(what.to_string(), Style::default().fg(FG)),
            ]));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!("   esc close  ·  lairz v{}", crate::version()),
        Style::default().fg(DIM),
    )));
    let _ = app;
    let h = lines.len() as u16 + 2;
    let rect = centered_rect(54, h, area);
    f.render_widget(Clear, rect);
    let block = Block::default()
        .title(Span::styled(" KEYS ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

fn logo_color(row: usize, total: usize) -> Color {
    // theme gradient top(bright) -> bottom(dark), same family as the menu logo
    th().grad(row, total)
}

/// Word-wrap to `w` terminal columns (display width, so CJK/emoji count as 2).
/// Words longer than a line are hard-split. Keeps explicit newlines.
pub fn wrap(s: &str, w: usize) -> Vec<String> {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
    if w == 0 {
        return vec![s.to_string()];
    }
    let mut out = Vec::new();
    for para in s.split('\n') {
        let mut line = String::new();
        let mut lw = 0usize; // display width of `line`
        for word in para.split(' ') {
            let ww = word.width();
            if ww > w {
                // hard-split an over-long word, continuing on the current line
                if lw > 0 {
                    if lw + 1 < w {
                        line.push(' ');
                        lw += 1;
                    } else {
                        out.push(std::mem::take(&mut line));
                        lw = 0;
                    }
                }
                for c in word.chars() {
                    let cw = c.width().unwrap_or(0);
                    if lw + cw > w {
                        out.push(std::mem::take(&mut line));
                        lw = 0;
                    }
                    line.push(c);
                    lw += cw;
                }
                continue;
            }
            let add = if lw == 0 { ww } else { lw + 1 + ww };
            if add > w && lw > 0 {
                out.push(std::mem::take(&mut line));
                line.push_str(word);
                lw = ww;
            } else {
                if lw > 0 || !line.is_empty() {
                    line.push(' ');
                    lw += 1;
                }
                line.push_str(word);
                lw += ww;
            }
        }
        out.push(line);
    }
    out
}

/// Title text as spans: accent color, then the last `title_white` chars in
/// white ("Z0K057" → "Z0K0" + "57", like the original header).
pub(crate) fn title_spans(look: &crate::app::Look, lead: &str) -> Vec<Span<'static>> {
    let title = &look.title;
    let split = title.chars().count().saturating_sub(look.title_white);
    let (a, b): (String, String) = (title.chars().take(split).collect(), title.chars().skip(split).collect());
    vec![
        Span::styled(format!("{lead}{a}"), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        Span::styled(b, Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
    ]
}

/// Chat welcome block: ZOKO57 block logo (left) + skull (right), skull
/// vertically centered on the word, model name tucked under the word.
pub(crate) fn welcome_lines(look: &crate::app::Look, label: &str) -> Vec<Line<'static>> {
    let logo = &look.logo;
    let skull: Vec<&str> = look.art.iter().map(|s| s.as_str()).collect();
    let st = skull.len();
    let bt = logo.len();
    let colors: Vec<Color> = (0..bt).map(|i| logo_color(i, bt + 1)).collect();
    // word and art share one horizontal center line (half-row precision)
    let (top_px, skull_off, total) = word_art_layout(bt, st);
    let bw = logo.iter().map(|s| s.chars().count()).max().unwrap_or(0);
    let name_row = (top_px + bt * 2) / 2 + 1; // just under the word's shadow
    let center = bw.saturating_sub(label.chars().count()) / 2;
    let name_indent = center + center / 2; // center-right
    let n = total.max(name_row + 1);
    let word = word_cells(logo, &colors, th().shadow, top_px, n);
    let gap = "   ";
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (r, cells) in word.into_iter().enumerate() {
        let mut spans = vec![Span::raw("  ")];
        if r == name_row {
            let t: String = format!("{}{}", " ".repeat(name_indent), label);
            spans.push(Span::styled(format!("{t:<bw$}"), Style::default().fg(th().dim).add_modifier(Modifier::BOLD)));
        } else {
            spans.extend(cells);
        }
        spans.push(Span::raw(gap));
        if r >= skull_off && r < skull_off + st {
            spans.push(Span::styled(skull[r - skull_off].to_string(), Style::default().fg(logo_color(r - skull_off, st)).add_modifier(Modifier::BOLD)));
        }
        lines.push(Line::from(spans));
    }
    lines
}

/// One transcript message as drawn: its lines (trailing blank line included)
/// and their plain text. `key` is the hash of everything the lines depend on.
#[derive(Default)]
pub struct ChatBlock {
    key: u64,
    lines: Vec<Line<'static>>,
    plain: Vec<String>,
}

/// Drawn transcript messages, kept between frames. A message is redrawn only
/// when its key changes (its text, the width, the thinking view, the theme or
/// its tool result). Streaming and running messages are never kept: their
/// spinners move every frame.
#[derive(Default)]
pub struct ChatCache {
    entries: Vec<Option<std::rc::Rc<ChatBlock>>>,
    /// messages reused from the cache / drawn again
    pub hits: usize,
    pub misses: usize,
}

fn plain_of(l: &Line) -> String {
    l.spans.iter().map(|sp| sp.content.as_ref()).collect()
}

/// Cache key of a message (a 64-bit hash: a collision would show another
/// message's lines, which is negligible), or None when it must be drawn every frame (it
/// streams, or one of its tool calls runs or waits for approval).
fn message_key(app: &App, msg: &crate::app::Msg, live: bool, w: usize, theme: u64, call_ids: &std::collections::HashSet<&str>, results: &std::collections::HashMap<&str, &crate::app::Msg>) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let moving = |id: &str| {
        app.convo.running.as_ref().is_some_and(|r| r.call.id == id)
            || app.convo.approval.as_ref().is_some_and(|a| a.call.id == id)
            || app.convo.user_ask.as_ref().is_some_and(|q| q.call.id == id)
    };
    if live || msg.calls.iter().any(|c| moving(&c.id)) {
        return None;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(&msg.role).hash(&mut h);
    msg.text.hash(&mut h);
    msg.plan.hash(&mut h);
    msg.thinking.hash(&mut h);
    msg.think_ms.hash(&mut h);
    msg.tool_id.hash(&mut h);
    msg.tool_name.hash(&mut h);
    msg.tool_ok.hash(&mut h);
    msg.tool_id.as_deref().is_some_and(|id| call_ids.contains(id)).hash(&mut h);
    for c in &msg.calls {
        c.id.hash(&mut h);
        c.name.hash(&mut h);
        c.args.to_string().hash(&mut h);
        results.get(c.id.as_str()).map(|r| (&r.text, r.tool_ok)).hash(&mut h);
    }
    w.hash(&mut h);
    app.show_thinking.hash(&mut h);
    theme.hash(&mut h);
    Some(h.finish())
}

/// The lines of one transcript message at width `w`, trailing blank line
/// included. Empty when the message is not drawn at all.
fn message_lines(app: &App, msg: &crate::app::Msg, live: bool, w: usize, call_ids: &std::collections::HashSet<&str>, results: &std::collections::HashMap<&str, &crate::app::Msg>) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    if msg.text.is_empty() && msg.thinking.is_empty() && msg.calls.is_empty() && !live {
        return lines;
    }
    match msg.role {
        // a note about a broken tool call: dim, not a user line
        Role::User if msg.tool_name == "error" => {
            lines.push(Line::from(Span::styled(
                format!("⚠ {}", secrets::shown(&msg.text)),
                Style::default().fg(th().dim),
            )));
        }
        Role::User => {
            for (i, l) in wrap(&secrets::shown(&msg.text), w.saturating_sub(2)).into_iter().enumerate() {
                // plan-mode prompts get a pause mark instead of the arrow
                let prefix = match (i, msg.plan) {
                    (0, true) => "⏸ ",
                    (0, false) => "❯ ",
                    _ => "  ",
                };
                lines.push(Line::from(vec![
                    Span::styled(prefix, Style::default().fg(th().accent)),
                    Span::styled(l, Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
                ]));
            }
        }
        Role::Assistant => {
            lines.extend(assistant_lines(app, msg, live, w));
            for call in &msg.calls {
                lines.extend(tool_lines(app, call, results.get(call.id.as_str()).copied(), w));
            }
        }
        Role::System => {
            for l in wrap(&secrets::shown(&msg.text), w) {
                lines.push(Line::from(Span::styled(
                    format!("· {l}"),
                    Style::default().fg(th().dim),
                )));
            }
        }
        // a result is drawn under its call (tool_lines); only a result
        // without a call is shown alone
        Role::Tool => {
            if msg.tool_id.as_deref().is_some_and(|id| call_ids.contains(id)) {
                return lines;
            }
            let mark = if msg.tool_ok { "⚙" } else { "✗" };
            let first = crate::tool_view::collapsed(&msg.tool_name, &secrets::shown(&msg.text), msg.tool_ok)
                .first()
                .map_or(String::new(), |r| r.text().to_string());
            lines.push(Line::from(Span::styled(
                format!("{mark} {} {first}", crate::tool_view::display_name(&msg.tool_name)),
                Style::default().fg(th().dim),
            )));
        }
    }
    lines.push(Line::from(""));
    lines
}

fn draw_chat(f: &mut Frame, area: Rect, app: &App) {
    draw_chat_with(f, area, app, true);
}

/// The chat view. `cached` = false draws every message again (same look,
/// no cache): the reference the cache is tested against.
fn draw_chat_with(f: &mut Frame, area: Rect, app: &App, cached: bool) {
    let m = &app.models[app.chat_model];
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(0), // (no header: the info line below says it all)
            Constraint::Min(0),
            Constraint::Length(3),
            Constraint::Length(1), // model · backend · effort        hints
        ])
        .split(area);

    let body = chunks[1];
    let w = body.width.saturating_sub(2) as usize;
    let h = body.height as usize;

    // the logo + model name always open the transcript (like Claude Code's
    // header): it scrolls with the conversation and comes back after /clear
    let mut head: Vec<Line> = welcome_lines(&app.look, &m.label);
    let n_msgs = app.msgs.len();
    // ids of every call made: their results are drawn under the call
    let call_ids: std::collections::HashSet<&str> = app.msgs.iter().flat_map(|m| m.calls.iter().map(|c| c.id.as_str())).collect();
    // the first result of each call
    let mut results: std::collections::HashMap<&str, &crate::app::Msg> = std::collections::HashMap::new();
    for x in app.msgs.iter().filter(|x| x.role == Role::Tool) {
        if let Some(id) = x.tool_id.as_deref() {
            results.entry(id).or_insert(x);
        }
    }
    let theme_key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}", th()).hash(&mut h);
        h.finish()
    };
    let mut blocks: Vec<std::rc::Rc<ChatBlock>> = Vec::new();
    if app.msgs.iter().any(|x| !x.text.is_empty()) {
        head.push(Line::from(""));
        let mut cache = app.chat_cache.borrow_mut();
        for (mi, msg) in app.msgs.iter().enumerate() {
            // the answer being streamed is shown even before its first token
            let live = app.streaming && mi + 1 == n_msgs && msg.role == Role::Assistant;
            let key = message_key(app, msg, live, w, theme_key, &call_ids, &results);
            let block = match key {
                Some(k) if cached => match cache.entries.get(mi).cloned().flatten() {
                    Some(b) if b.key == k => {
                        cache.hits += 1;
                        b
                    }
                    _ => {
                        cache.misses += 1;
                        let lines = message_lines(app, msg, live, w, &call_ids, &results);
                        let b = std::rc::Rc::new(ChatBlock { key: k, plain: lines.iter().map(plain_of).collect(), lines });
                        if cache.entries.len() <= mi {
                            cache.entries.resize(mi + 1, None);
                        }
                        cache.entries[mi] = Some(b.clone());
                        b
                    }
                },
                _ => {
                    let lines = message_lines(app, msg, live, w, &call_ids, &results);
                    std::rc::Rc::new(ChatBlock { key: 0, plain: lines.iter().map(plain_of).collect(), lines })
                }
            };
            blocks.push(block);
        }
        // messages removed by /clear, delete or esc-esc: drop their entries
        cache.entries.truncate(app.msgs.len());
    }

    // viewport: follow the bottom unless the user scrolled up (app.scroll_top)
    let total = head.len() + blocks.iter().map(|b| b.lines.len()).sum::<usize>();
    app.chat_view.set((total, h));
    let max_top = total.saturating_sub(h);
    let top = app.scroll_top.map_or(max_top, |t| t.min(max_top));
    // remember what is on screen so mouse selection can map cells → text
    *app.chat_plain.borrow_mut() = head
        .iter()
        .map(plain_of)
        .chain(blocks.iter().flat_map(|b| b.plain.iter().cloned()))
        .collect();
    app.chat_rect.set(pad(body));
    app.chat_top.set(top);
    let sel = app.sel.map(|s| s.ordered());
    let visible: Vec<Line> = head
        .iter()
        .chain(blocks.iter().flat_map(|b| b.lines.iter()))
        .enumerate()
        .skip(top)
        .take(h)
        .map(|(i, l)| match sel {
            Some((a, b)) if i >= a.0 && i <= b.0 => {
                let from = if i == a.0 { a.1 } else { 0 };
                let to = if i == b.0 { b.1 + 1 } else { usize::MAX };
                highlight(l.clone(), from, to)
            }
            _ => l.clone(),
        })
        .collect();
    f.render_widget(Paragraph::new(visible), pad(body));

    // thin scrollbar in the right margin, only when there is something to scroll
    if total > h {
        let mut st = ScrollbarState::new(max_top).position(top);
        let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .track_style(Style::default().fg(th().track))
            .thumb_symbol("┃")
            .thumb_style(Style::default().fg(th().dim));
        f.render_stateful_widget(sb, body, &mut st);
    }

    // input: a complete box; empty shows a rotating dim-red placeholder
    let input_line = if app.streaming {
        let what = if app.thinking { "thinking" } else { "generating" };
        Line::from(Span::styled(format!(" … {what}  ·  esc esc to interrupt  ·  Ctrl-C to quit"), Style::default().fg(DIM)))
    } else if app.input.is_empty() && app.ghost_now().is_none() {
        let ph = crate::app::PLACEHOLDERS[app.ph_idx % crate::app::PLACEHOLDERS.len()];
        Line::from(vec![
            Span::styled(" ❯ ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            // fainter red for the placeholder ("less opacity")
            Span::styled(ph.to_string(), Style::default().fg(th().placeholder).add_modifier(Modifier::ITALIC | Modifier::DIM)),
        ])
    } else {
        // keep the cursor visible: tail of the text before it, then what fits after
        let avail = (chunks[2].width as usize).saturating_sub(6);
        let cur = app.cursor();
        let b: String = app.input.chars().take(cur).collect();
        let a: String = app.input.chars().skip(cur).collect();
        let before = tail_fit(&b, avail);
        let used = unicode_width::UnicodeWidthStr::width(before.as_str());
        let after = head_fit(&a, avail.saturating_sub(used));
        // blinking cursor; deleted text fades out right after it
        let cursor = if app.cursor_on() { "▌" } else { " " };
        let mut spans = vec![
            Span::styled(" ❯ ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            Span::styled(before, Style::default().fg(WHITE)),
            Span::styled(cursor, Style::default().fg(th().dim)),
        ];
        if let Some(g) = app.ghost_now() {
            let t = (g.born.elapsed().as_millis() as f64 / crate::app::FADE_MS as f64).min(1.0);
            let room = avail.saturating_sub(used + 1);
            spans.extend(ghost_spans(&head_fit(&g.text, room), t));
        }
        spans.push(Span::styled(after, Style::default().fg(WHITE)));
        Line::from(spans)
    };
    let mut input_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim));
    // scrolled up: say how much is below and how to get back (like opencode / Claude Code)
    let below = app.lines_below();
    if below > 0 {
        let more = if app.streaming { "lines · streaming" } else { "more lines" };
        input_block = input_block.title_top(
            Line::from(vec![
                Span::styled(format!(" ↓ {below} {more} · "), Style::default().fg(th().accent)),
                Span::styled("End", Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
                Span::styled(" to jump ", Style::default().fg(th().accent)),
            ])
            .right_aligned(),
        );
    }
    // the server is still loading: progress on the input's top line
    if let Some(l) = &app.loading {
        let secs = l.since.elapsed().as_secs();
        let spin = ["◐", "◓", "◑", "◒"][(app.anim_epoch.elapsed().as_millis() / 150 % 4) as usize];
        let title = if l.failed {
            Line::from(vec![
                Span::styled(" ✗ ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                Span::styled(format!("{} did not start ({secs} s) · check x / R in the menu ", m.label), Style::default().fg(th().accent)),
            ])
        } else {
            let w = 16usize;
            let fill = (l.pct as usize * w).div_ceil(100).min(w);
            let mut v = vec![
                Span::styled(format!(" {spin} "), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                Span::styled("loading ", Style::default().fg(FG)),
                Span::styled(m.label.clone(), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
                Span::styled("  ", Style::default()),
                Span::styled("█".repeat(fill), Style::default().fg(th().accent)),
                Span::styled("░".repeat(w - fill), Style::default().fg(th().dim)),
                Span::styled(format!(" {:>2}%  {secs} s ", l.pct), Style::default().fg(FG)),
            ];
            if l.retries > 0 {
                v.push(Span::styled(format!("· retry {} ", l.retries), Style::default().fg(Color::Rgb(230, 190, 80))));
            }
            if app.send_when_ready {
                v.push(Span::styled("· your message goes out when ready ", Style::default().fg(DIM)));
            }
            Line::from(v)
        };
        input_block = input_block.title_top(title);
    }
    f.render_widget(Paragraph::new(input_line).block(input_block), chunks[2]);

    // under the input: full model name · backend · effort (left), hints (right)
    let mode = match app.mode {
        crate::app::ChatMode::Plan => Span::styled("  ⏸ plan mode ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        m => Span::styled(format!("  ▶ {} ", m.name()), Style::default().fg(DIM)),
    };
    // info parts, most important first; on a narrow screen the tail is
    // dropped (and the label shortened) so nothing overlaps the hints
    let sep = || Span::styled("  ·  ", Style::default().fg(DIM));
    // (drop order: highest number goes first, display order kept)
    let mut parts: Vec<(u8, Vec<Span>)> = vec![
        (0, vec![mode, Span::styled(" · ", Style::default().fg(DIM)), Span::styled(m.label.clone(), Style::default().fg(FG))]),
        // the working folder goes first when the line is short of room
        (6, vec![sep(), Span::styled(crate::app::tilde(&app.tool_ctx.cwd), Style::default().fg(DIM))]),
        (5, vec![sep(), Span::styled(m.backend.tag(), Style::default().fg(DIM))]),
        (4, vec![
            sep(),
            Span::styled("effort ", Style::default().fg(DIM)),
            Span::styled(app.cfg.effort.clone(), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        ]),
    ];
    if let Some(t) = app.last_tps {
        parts.push((2, vec![sep(), Span::styled(format!("{t:.1} t/s"), Style::default().fg(DIM))]));
    }
    if let Some(u) = app.last_ctx {
        let of = app.ctx_size.map(|n| format!("/{}", crate::usage::short(n))).unwrap_or_default();
        let full = app.ctx_size.is_some_and(|n| u * 10 >= n * 8); // 80 % full: warn
        parts.push((3, vec![sep(), Span::styled(format!("ctx {}{of}", crate::usage::short(u)), Style::default().fg(if full { th().accent } else { DIM }))]));
    }
    if app.pending_image.is_some() {
        parts.push((1, vec![sep(), Span::styled("📎 picture", Style::default().fg(th().accent))]));
    }
    if let Some(s) = &app.active_skill {
        parts.push((1, vec![sep(), Span::styled(format!("✦ {}", s.name), Style::default().fg(th().accent))]));
    }
    let hint = if app.streaming && app.esc_armed() {
        Line::from(vec![
            Span::styled("esc", Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
            Span::styled(" again to interrupt  ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        ])
    } else if app.streaming {
        Line::from(vec![
            Span::styled("esc esc", Style::default().fg(FG)),
            Span::styled(" to interrupt  ", Style::default().fg(DIM)),
        ])
    } else if app.esc_armed() {
        Line::from(vec![
            Span::styled("esc", Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
            Span::styled(" again for the menu  ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        ])
    } else if chunks[3].width >= 100 {
        Line::from(vec![
            Span::styled("/", Style::default().fg(FG)),
            Span::styled(" commands  ·  ", Style::default().fg(DIM)),
            Span::styled("⇧⇥", Style::default().fg(FG)),
            Span::styled(" mode  ·  ", Style::default().fg(DIM)),
            Span::styled("esc esc", Style::default().fg(FG)),
            Span::styled(" menu  ", Style::default().fg(DIM)),
        ])
    } else {
        Line::from(vec![Span::styled("/", Style::default().fg(FG)), Span::styled(" commands  ", Style::default().fg(DIM))])
    };
    let (info, show_hint) = fit_info(parts, chunks[3].width as usize, hint.width());
    f.render_widget(Paragraph::new(info), chunks[3]);
    if show_hint {
        f.render_widget(Paragraph::new(hint.right_aligned()), chunks[3]);
    }
    draw_palette(f, chunks[2], app);
}

/// Join info parts into one line that leaves room for the hints: drop
/// parts from the end, then shorten the first one; if even that is too
/// wide, hide the hints instead. Returns the line and whether hints fit.
pub(crate) fn fit_info(mut parts: Vec<(u8, Vec<Span<'static>>)>, width: usize, hint: usize) -> (Line<'static>, bool) {
    let w = |p: &[(u8, Vec<Span>)]| p.iter().flat_map(|x| &x.1).map(|s| s.width()).sum::<usize>();
    let room = width.saturating_sub(hint + 1);
    while parts.len() > 1 && w(&parts) > room {
        // drop the least important part (highest number), keep the order
        let worst = parts.iter().enumerate().max_by_key(|(_, p)| p.0).map(|(i, _)| i).unwrap_or(0);
        if parts[worst].0 == 0 {
            break;
        }
        parts.remove(worst);
    }
    let show_hint = w(&parts) <= room || room >= 24;
    let limit = if show_hint { room } else { width };
    if w(&parts) > limit {
        // shorten the label (last span of the first part)
        let over = w(&parts) - limit + 1;
        if let Some(last) = parts[0].1.last_mut() {
            let keep = last.content.chars().count().saturating_sub(over);
            let t: String = last.content.chars().take(keep).collect();
            *last = Span::styled(format!("{t}…"), last.style);
        }
    }
    (Line::from(parts.into_iter().flat_map(|p| p.1).collect::<Vec<_>>()), show_hint)
}

/// Command popup just above the input box while typing "/…".
fn draw_palette(f: &mut Frame, input: Rect, app: &App) {
    let pal = app.palette();
    if pal.is_empty() {
        return;
    }
    const MAX_ROWS: usize = 8;
    let sel = app.cmd_idx.min(pal.len() - 1);
    let first = sel.saturating_sub(MAX_ROWS - 1); // keep the selection in view
    let rows = pal.len().min(MAX_ROWS);
    let h = rows as u16 + 2;
    let w = input.width.min(66);
    let rect = Rect { x: input.x, y: input.y.saturating_sub(h), width: w, height: h };
    let mut lines: Vec<Line> = Vec::new();
    for (i, c) in pal.iter().enumerate().skip(first).take(rows) {
        let on = i == sel;
        lines.push(Line::from(vec![
            Span::styled(if on { " ▌ " } else { "   " }, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<10}", c.name), if on { Style::default().fg(WHITE).add_modifier(Modifier::BOLD) } else { Style::default().fg(th().accent) }),
            Span::styled(format!("{:<19}", c.args), Style::default().fg(th().dim)),
            Span::styled(c.desc.to_string(), Style::default().fg(if on { FG } else { DIM })),
        ]));
    }
    f.render_widget(Clear, rect);
    let more = if pal.len() > MAX_ROWS { format!(" {}/{} ", sel + 1, pal.len()) } else { String::new() };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .title(Span::styled(" commands ", Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(format!("{more} ↑↓ pick · tab complete · ⏎ run "), Style::default().fg(DIM))).right_aligned())
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

/// Restyle display columns [from, to) of a line as selected, keeping the
/// original colors elsewhere. Empty selected lines get one marker cell.
fn highlight<'a>(line: Line<'a>, from: usize, to: usize) -> Line<'a> {
    use unicode_width::UnicodeWidthChar;
    let sel_style = Style::default().bg(th().sel).fg(WHITE);
    let mut out: Vec<Span<'a>> = Vec::new();
    let mut col = 0usize;
    for sp in line.spans {
        let mut buf = String::new();
        let mut buf_sel = false;
        for c in sp.content.chars() {
            let in_sel = col >= from && col < to;
            if in_sel != buf_sel && !buf.is_empty() {
                let st = if buf_sel { sel_style } else { sp.style };
                out.push(Span::styled(std::mem::take(&mut buf), st));
            }
            buf_sel = in_sel;
            buf.push(c);
            col += c.width().unwrap_or(0);
        }
        if !buf.is_empty() {
            out.push(Span::styled(buf, if buf_sel { sel_style } else { sp.style }));
        }
    }
    if col <= from && to == usize::MAX {
        out.push(Span::styled(" ", sel_style)); // show that an empty line is selected
    }
    Line::from(out)
}

/// Toast in the top-right corner (e.g. "✓ copied 42 chars"): slides in
/// from the right edge, rounded frame and accent bar in the theme, slides
/// back out.
fn draw_toast(f: &mut Frame, area: Rect, app: &App) {
    use ratatui::widgets::BorderType;
    use unicode_width::UnicodeWidthStr;
    let Some((msg, born)) = &app.toast else { return };
    let ok = !msg.starts_with('✗');
    // split the icon from the text so they can be styled apart
    let (icon, text) = match msg.split_once(' ') {
        Some((i, t)) if i == "✓" || i == "✗" || i == "⏳" => (i.to_string(), t.to_string()),
        _ => (if ok { "✓".into() } else { "✗".into() }, msg.clone()),
    };
    let w = (text.width() as u16 + 8).min(area.width.saturating_sub(2));
    let off = crate::app::toast_offset(born.elapsed().as_millis());
    let home_x = area.x + area.width.saturating_sub(w + 1);
    let x = home_x + ((area.right().saturating_sub(home_x)) as f64 * off).round() as u16;
    if x >= area.right() {
        return;
    }
    let rect = Rect { x, y: area.y + 1, width: w.min(area.right() - x), height: 3 };
    f.render_widget(Clear, rect);
    let accent = if ok { crate::theme::rgb(th().top) } else { th().accent };
    let line = Line::from(vec![
        Span::styled("▌", Style::default().fg(accent)),
        Span::styled(format!(" {icon} "), Style::default().fg(accent).add_modifier(Modifier::BOLD)),
        Span::styled(text, Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
    ]);
    f.render_widget(
        Paragraph::new(line).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(th().dim))
                .style(Style::default().bg(th().panel)),
        ),
        rect,
    );
}

/// Last part of `s` that fits in `w` columns (long input scrolls left).
pub fn tail_fit(s: &str, w: usize) -> String {
    use unicode_width::UnicodeWidthChar;
    let mut out: Vec<char> = Vec::new();
    let mut used = 0;
    for c in s.chars().rev() {
        let cw = c.width().unwrap_or(0);
        if used + cw > w {
            break;
        }
        used += cw;
        out.push(c);
    }
    out.into_iter().rev().collect()
}

/// Rows of the thinking/working animation.
pub(crate) const PYR_ROWS: usize = 3;
/// Width of the animation in terminal cells (2 braille dots per cell).
const PYR_COLS: usize = 6;

/// A wireframe square pyramid turning on three axes at once, drawn with
/// braille dots (2×4 per cell). `t` is seconds. Returns PYR_ROWS strings.
pub(crate) fn pyramid_frame(t: f64) -> Vec<String> {
    let (w, h) = (PYR_COLS * 2, PYR_ROWS * 4);
    // apex + square base, centered on the origin
    let v: [[f64; 3]; 5] = [[0.0, 1.0, 0.0], [-1.0, -0.6, -1.0], [1.0, -0.6, -1.0], [1.0, -0.6, 1.0], [-1.0, -0.6, 1.0]];
    let edges = [(0, 1), (0, 2), (0, 3), (0, 4), (1, 2), (2, 3), (3, 4), (4, 1)];
    let (ax, ay, az) = (t * 2.3, t * 3.1, t * 1.7);
    let rot = |p: [f64; 3]| {
        let (x, y, z) = (p[0], p[1], p[2]);
        let (y, z) = (y * ax.cos() - z * ax.sin(), y * ax.sin() + z * ax.cos());
        let (x, z) = (x * ay.cos() + z * ay.sin(), -x * ay.sin() + z * ay.cos());
        let (x, y) = (x * az.cos() - y * az.sin(), x * az.sin() + y * az.cos());
        let _ = z;
        // fit the ~1.7-wide shape into the dot grid
        let sx = (w as f64 - 1.0) / 2.0;
        let sy = (h as f64 - 1.0) / 2.0;
        (sx + x * sx / 1.45, sy - y * sy / 1.45)
    };
    let pts: Vec<(f64, f64)> = v.iter().map(|p| rot(*p)).collect();
    let mut grid = vec![vec![false; w]; h];
    for (a, b) in edges {
        let (x0, y0) = pts[a];
        let (x1, y1) = pts[b];
        let steps = ((x1 - x0).abs().max((y1 - y0).abs()).ceil() as usize).max(1) * 2;
        for k in 0..=steps {
            let f = k as f64 / steps as f64;
            let (x, y) = ((x0 + (x1 - x0) * f).round(), (y0 + (y1 - y0) * f).round());
            if x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h {
                grid[y as usize][x as usize] = true;
            }
        }
    }
    // braille: dot bits by (column, row) inside a 2×4 cell
    const BITS: [[u32; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
    (0..PYR_ROWS)
        .map(|r| {
            (0..PYR_COLS)
                .map(|c| {
                    let mut b = 0;
                    for (dx, col) in BITS.iter().enumerate() {
                        for (dy, bit) in col.iter().enumerate() {
                            if grid[r * 4 + dy][c * 2 + dx] {
                                b |= bit;
                            }
                        }
                    }
                    char::from_u32(0x2800 + b).unwrap_or(' ')
                })
                .collect()
        })
        .collect()
}

/// The turning pyramid as PYR_ROWS rows of spans (theme gradient, top to bottom).
pub(crate) fn spinner_rows(app: &App) -> Vec<Vec<Span<'static>>> {
    let t = app.anim_epoch.elapsed().as_secs_f64();
    pyramid_frame(t)
        .into_iter()
        .enumerate()
        .map(|(i, row)| vec![Span::styled(format!("{row} "), Style::default().fg(th().grad(i + 2, PYR_ROWS + 3)).add_modifier(Modifier::BOLD))])
        .collect()
}

/// Put `right` rows next to the `left` animation rows (padding whichever is shorter).
fn beside(left: Vec<Vec<Span<'static>>>, right: Vec<Vec<Span<'static>>>) -> Vec<Line<'static>> {
    let n = left.len().max(right.len());
    (0..n)
        .map(|i| {
            let mut row = left.get(i).cloned().unwrap_or_else(|| vec![Span::raw(" ".repeat(PYR_COLS + 1))]);
            row.extend(right.get(i).cloned().unwrap_or_default());
            Line::from(row)
        })
        .collect()
}

fn secs(ms: u128) -> String {
    if ms < 10_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{}s", ms / 1000)
    }
}

/// An assistant message: thinking (live preview → collapsed line, or the
/// full text with Ctrl-O), the answer, and the spinner while it streams.
/// Theme colors for Markdown answers.
fn md_palette() -> crate::markdown::Palette {
    crate::markdown::Palette {
        fg: FG,
        strong: WHITE,
        accent: th().accent,
        dim: Color::Rgb(128, 128, 128),
        rule: th().rule,
        code: Color::Rgb(206, 186, 140),
    }
}

fn assistant_lines(app: &App, msg: &crate::app::Msg, live: bool, w: usize) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    let think_style = Style::default().fg(Color::Rgb(128, 128, 128)).add_modifier(Modifier::ITALIC);
    let gutter = || Span::styled("  │ ", Style::default().fg(th().rule));
    let thinking_now = live && msg.text.is_empty() && !msg.thinking.is_empty();
    if thinking_now {
        // turning pyramid on the left; "thinking" + live preview beside it
        let mut body: Vec<Vec<Span<'static>>> = vec![vec![Span::styled(
            format!("thinking · {}", secs(msg.started.elapsed().as_millis())),
            Style::default().fg(th().accent).add_modifier(Modifier::BOLD),
        )]];
        let rows = match app.cfg.think_preview.as_str() {
            "off" => 0,
            "medium" => 5,
            _ => 2,
        };
        if rows > 0 {
            // only the tail matters: wrap the last ~4 KB
            let t = secrets::shown(&msg.thinking);
            let start = t.char_indices().rev().nth(4000).map_or(0, |(i, _)| i);
            let wrapped: Vec<String> = wrap(t[start..].trim(), w.saturating_sub(4 + PYR_COLS + 1)).into_iter().filter(|l| !l.trim().is_empty()).collect();
            for l in wrapped.iter().skip(wrapped.len().saturating_sub(rows)) {
                body.push(vec![gutter(), Span::styled(l.clone(), think_style)]);
            }
        }
        out.extend(beside(spinner_rows(app), body));
    } else if !msg.thinking.is_empty() {
        // finished thinking: one collapsed line (Ctrl-O shows all)
        let took = msg.think_ms.map(secs).unwrap_or_default();
        out.push(Line::from(vec![
            Span::styled("▲ ", Style::default().fg(th().dim)),
            Span::styled(format!("thought for {took}"), Style::default().fg(Color::Rgb(128, 128, 128))),
            Span::styled(if app.show_thinking { "  · ctrl-o hide" } else { "  · ctrl-o show" }, Style::default().fg(DIM)),
        ]));
        if app.show_thinking {
            for l in wrap(secrets::shown(&msg.thinking).trim(), w.saturating_sub(4)) {
                out.push(Line::from(vec![gutter(), Span::styled(l, think_style)]));
            }
        }
    }
    // hide memory tags (finished ones and one still being typed)
    let shown = secrets::shown(&if live { crate::memory::visible(&msg.text) } else { msg.text.clone() });
    if !shown.is_empty() {
        out.extend(crate::markdown::render(shown.trim_end(), w, &md_palette()));
    }
    if live && !thinking_now {
        // waiting for the first token, or writing the answer
        let what = if msg.text.is_empty() { "waiting" } else { "writing" };
        let label = vec![Span::styled(format!("{what} · {}", secs(msg.started.elapsed().as_millis())), Style::default().fg(th().dim))];
        out.extend(beside(spinner_rows(app), vec![Vec::new(), label]));
    }
    out
}

/// One row of a collapsed or expanded tool result.
fn result_row(row: crate::tool_view::Row) -> Line<'static> {
    use crate::tool_view::Row;
    match row {
        Row::Dim(t) => Line::from(vec![Span::raw("    "), Span::styled(t, Style::default().fg(DIM))]),
        Row::ErrLead(t) => Line::from(vec![
            Span::styled("  ✗ ", Style::default().fg(Color::Red)),
            Span::styled(t, Style::default().fg(DIM)),
        ]),
        Row::Fail(t) => Line::from(Span::styled(format!("  ✗ {t}"), Style::default().fg(Color::Red))),
    }
}

/// One tool call: `⚙ name  arg` (spinner while it runs), then its result
/// as a few dim rows (tool_view); Ctrl-O shows all of it.
fn tool_lines(app: &App, call: &crate::tools::ToolCall, result: Option<&crate::app::Msg>, w: usize) -> Vec<Line<'static>> {
    use crate::tool_view;
    let mut out: Vec<Line<'static>> = Vec::new();
    // secrets in the result are masked before it is split into rows
    let raw = result.map(|r| (secrets::shown(&r.text), r.tool_ok));
    let (rows, more) = match (&raw, app.show_thinking) {
        (Some((t, ok)), true) => (tool_view::expanded(t, *ok), false),
        (Some((t, ok)), false) => {
            let collapsed = tool_view::collapsed(&call.name, t, *ok);
            // only the line count of the full text is needed here
            let more = tool_view::expanded_text(t).lines().count() > collapsed.len();
            (collapsed, more)
        }
        (None, _) => (Vec::new(), false),
    };
    let mut head = vec![
        Span::styled("⚙ ", Style::default().fg(th().accent)),
        Span::styled(tool_view::display_name(&call.name), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        Span::styled(format!("  {}", secrets::shown(&tool_view::arg(&call.name, &call.args))), Style::default().fg(FG)),
    ];
    if more {
        head.push(Span::styled("  · ctrl-o show all", Style::default().fg(DIM)));
    }
    if app.convo.running.as_ref().is_some_and(|r| r.call.id == call.id) {
        let spin = ["◐", "◓", "◑", "◒"][(app.anim_epoch.elapsed().as_millis() / 150 % 4) as usize];
        head.push(Span::styled(format!("  {spin} running…"), Style::default().fg(th().accent)));
    } else if app.convo.approval.as_ref().is_some_and(|a| a.call.id == call.id)
        || app.convo.user_ask.as_ref().is_some_and(|q| q.call.id == call.id)
    {
        head.push(Span::styled("  · waiting for you", Style::default().fg(th().accent)));
    }
    out.push(fit_line(Line::from(head), w));
    for row in rows {
        out.push(fit_line(result_row(row), w));
    }
    out
}

/// "Slide into cursor" delete animation (sober): no ghost letters, only
/// the gap they leave, which closes one column at a time on an ease-out
/// curve, so the text after the cursor glides back into place.
fn ghost_spans(text: &str, t: f64) -> Vec<Span<'static>> {
    let n = unicode_width::UnicodeWidthStr::width(text);
    if n == 0 || t >= 1.0 {
        return Vec::new();
    }
    let ease = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
    let gap = ((n as f64) * (1.0 - ease)).ceil() as usize;
    if gap == 0 {
        return Vec::new();
    }
    vec![Span::raw(" ".repeat(gap))]
}

/// First part of `s` that fits in `w` columns.
pub fn head_fit(s: &str, w: usize) -> String {
    use unicode_width::UnicodeWidthChar;
    let mut used = 0;
    s.chars()
        .take_while(|c| {
            used += c.width().unwrap_or(0);
            used <= w
        })
        .collect()
}

/// A small horizontal meter: filled red, empty dim.
fn bar(frac: f64, width: usize) -> Span<'static> {
    let frac = frac.clamp(0.0, 1.0);
    let fill = (frac * width as f64).round() as usize;
    let mut s = String::new();
    for i in 0..width {
        s.push(if i < fill { '█' } else { '░' });
    }
    let col = if frac > 0.9 { Color::Rgb(255, 80, 80) } else { th().accent };
    Span::styled(s, Style::default().fg(col))
}

pub(crate) fn title(t: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled("  ", Style::default()),
        Span::styled(
            t.to_string(),
            Style::default().fg(th().accent).add_modifier(Modifier::BOLD),
        ),
    ])
}
fn section(t: &str) -> Line<'static> {
    Line::from(Span::styled(
        format!("  {t}"),
        Style::default().fg(th().dim).add_modifier(Modifier::BOLD),
    ))
}
/// The menu rule, never wider than the window.
fn rule_w(w: usize) -> Line<'static> {
    Line::from(Span::styled(format!("  {}", "─".repeat(52.min(w.saturating_sub(2)))), Style::default().fg(th().rule)))
}
fn rule() -> Line<'static> {
    Line::from(Span::styled(
        format!("  {}", "─".repeat(52)),
        Style::default().fg(th().rule),
    ))
}
fn dim_line(t: &str) -> Line<'static> {
    Line::from(Span::styled(t.to_string(), Style::default().fg(DIM)))
}
pub(crate) fn pad(area: Rect) -> Rect {
    Rect {
        x: area.x + 1,
        y: area.y,
        width: area.width.saturating_sub(2),
        height: area.height,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn word_and_art_share_the_center_line() {
        // in half rows: word 4 rows = 8, art 7 rows = 14 → word 3..11, centers both 7
        for (w, a) in [(4usize, 7usize), (4, 15), (4, 8), (4, 3), (4, 0)] {
            let (top, a_off, rows) = super::word_art_layout(w, a);
            let wc = top as f64 + w as f64; // word center in half rows
            let ac = (a_off * 2) as f64 + a as f64;
            if a > 0 {
                assert!((wc - ac).abs() <= 1.0, "word {w} art {a}: {wc} vs {ac}");
            }
            assert!(rows >= a && rows * 2 > top + w * 2, "fits");
        }
        assert_eq!(super::word_art_layout(4, 7), (3, 0, 7));
    }

    #[test]
    fn info_line_fits_small_screens() {
        use ratatui::text::Span;
        let parts = || vec![
            (0u8, vec![Span::raw("  ▶ build  · "), Span::raw("Qwen3.6 35B-A3B abliterated")]),
            (5, vec![Span::raw("  ·  llama.cpp")]),
            (4, vec![Span::raw("  ·  effort medium")]),
            (2, vec![Span::raw("  ·  39.1 t/s")]),
        ];
        for width in [140usize, 100, 80, 60, 40] {
            let hint = if width >= 100 { 40 } else { 12 };
            let (line, show) = super::fit_info(parts(), width, hint);
            let used = line.width() + if show { hint + 1 } else { 0 };
            assert!(used <= width, "width {width}: {used}");
        }
        // wide: everything, in the original order
        let (l, _) = super::fit_info(parts(), 200, 40);
        let t: String = l.spans.iter().map(|s| s.content.to_string()).collect();
        assert!(t.ends_with("llama.cpp  ·  effort medium  ·  39.1 t/s"));
    }

    #[test]
    fn pyramid_turns_and_fits() {
        let a = super::pyramid_frame(0.0);
        let b = super::pyramid_frame(0.4);
        assert_eq!(a.len(), super::PYR_ROWS);
        assert!(a.iter().all(|r| r.chars().count() == super::PYR_COLS));
        assert!(a.iter().any(|r| r.chars().any(|c| c != '\u{2800}')), "something is drawn");
        assert_ne!(a, b, "it moves");
    }

    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn wrap_ascii() {
        assert_eq!(wrap("hello world foo", 11), vec!["hello world", "foo"]);
        assert_eq!(wrap("a\nb", 10), vec!["a", "b"]);
        assert_eq!(wrap("", 10), vec![""]);
    }

    #[test]
    fn panel_goes_beside_below_or_off() {
        use super::{panel_layout, Panel};
        use ratatui::layout::Rect;
        let r = |w, h| Rect { x: 0, y: 5, width: w, height: h };
        // wide: beside, same split as before (list 50, rule column, panel)
        match panel_layout(r(140, 30), 50, 12) {
            Panel::Beside(l, p) => assert_eq!((l.width, p.x, p.width), (50, 51, 89)),
            _ => panic!("wide window should put the panel beside"),
        }
        // sideways monitor: under the list, nothing overlaps or leaves the area
        match panel_layout(r(60, 100), 50, 12) {
            Panel::Below(t, b) => {
                assert_eq!((t.height, b.y, b.y + b.height), (12, 17, 105));
            }
            _ => panic!("tall window should put the panel below"),
        }
        // narrow and short: no panel
        assert!(matches!(panel_layout(r(60, 20), 50, 12), Panel::Off));
    }

    #[test]
    fn wrap_never_exceeds_width() {
        let texts = ["héllo wörld ça va très bien merci", "日本語のテキストはとても長いです 本当に", "emoji 🙂🙂🙂🙂🙂 test", "averyveryverylongwordwithoutspaces here"];
        for t in texts {
            for w in [4, 7, 10, 13] {
                for l in wrap(t, w) {
                    assert!(l.width() <= w, "{l:?} wider than {w}");
                }
            }
        }
    }

    #[test]
    fn wrap_keeps_text() {
        let t = "word1 word2 word3 averyveryverylongword end";
        let joined: String = wrap(t, 8).concat().replace(' ', "");
        assert_eq!(joined, t.replace(' ', ""));
    }

    #[test]
    fn tail_fit_works() {
        assert_eq!(tail_fit("abcdef", 3), "def");
        assert_eq!(tail_fit("ab", 5), "ab");
        assert_eq!(tail_fit("日本語", 4), "本語");
        assert_eq!(head_fit("abcdef", 3), "abc");
        assert_eq!(head_fit("日本語", 5), "日本");
        // slide: the gap starts as wide as the deleted text and closes
        let gap = |t| ghost_spans("abcd", t).iter().map(|s| s.content.chars().count()).sum::<usize>();
        assert_eq!(gap(0.0), 4);
        assert!(gap(0.5) < 4 && gap(0.5) > 0);
        assert_eq!(gap(1.0), 0);
        assert!(ghost_spans("abcd", 0.3).iter().all(|s| s.content.trim().is_empty()));
    }
}

#[cfg(test)]
mod tool_view_tests {
    #[test]
    fn memory_row_is_the_last_setting() {
        let a = app();
        let rows = super::setting_rows(&a);
        assert_eq!(rows.len(), crate::app::SETTINGS_FIELDS);
        assert_eq!(rows.last().map(|r| (r.0, r.1.as_str())), Some(("memory", "off")));
    }

    use crate::app::{App, Msg, Role, Screen};
    use crate::config::Config;
    use crate::model::{Backend, Model};
    use crate::tools::ToolCall;
    use ratatui::{backend::TestBackend, Terminal};
    use serde_json::json;

    fn app() -> App {
        crate::paths::use_test_root("ui-tools");
        let m = Model {
            name: "t".into(),
            label: "Test Model".into(),
            size: String::new(),
            backend: Backend::LlamaCpp,
            path: "/nonexistent".into(),
            mmproj: None,
            port: 1,
            ctx: None,
            threads: Some(1),
            unit: None,
            note: None,
            tools: true,
        };
        let mut a = App::bare(Config::default(), vec![m], vec![("".into(), false)]);
        a.enter_chat(0);
        a.screen = Screen::Chat;
        a
    }

    /// The whole screen as text, one row per line.
    fn screen(a: &App) -> String {
        let mut t = Terminal::new(TestBackend::new(100, 60)).unwrap();
        t.draw(|f| super::draw(f, a)).unwrap();
        let buf = t.backend().buffer();
        (0..buf.area.height)
            .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn loop_popup_shows_the_repeated_calls_and_options() {
        let mut a = app();
        let call = |id: &str, cmd: &str| ToolCall { id: id.into(), name: "shell".into(), args: json!({"cmd": cmd}) };
        a.convo.history = vec![
            crate::convo::Ran { key: "k1".into(), call: call("c1", "git remote -v") },
            crate::convo::Ran { key: "k2".into(), call: call("c2", "git config --local --list | grep remote") },
        ];
        a.convo.loop_ask = Some(crate::convo::LoopAsk {
            held: call("c3", "git remote -v"),
            cycle: vec![call("c2", "git config --local --list | grep remote"), call("c3", "git remote -v")],
        });
        let s = screen(&a);
        assert!(s.contains("LOOP?"), "{s}");
        assert!(s.contains("the model repeated the same commands 3 times:"), "{s}");
        assert!(s.contains("$ git remote -v"), "{s}");
        assert!(s.contains("keep going") && s.contains("stop") && s.contains("tell it"), "{s}");
        assert!(!s.contains("allow this one"), "approval options not shown");
    }

    /// Is the title of a popup drawn un-dimmed? The help screen blurs what is under it
    /// (blur drops BOLD), so a popup drawn under help has no bold title.
    fn title_is_bold(a: &App, needle: &str) -> bool {
        let mut t = Terminal::new(TestBackend::new(100, 60)).unwrap();
        t.draw(|f| super::draw(f, a)).unwrap();
        let buf = t.backend().buffer();
        for y in 0..buf.area.height {
            let row: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            if let Some(col) = row.find(needle) {
                let x = row[..col].chars().count() as u16;
                return buf[(x, y)].modifier.contains(ratatui::style::Modifier::BOLD);
            }
        }
        panic!("{needle} not drawn");
    }

    #[test]
    fn approval_args_are_capped_by_rows() {
        use ratatui::prelude::{Line, Style};
        // 3002 lines (path, label, 3000 text): the popup keeps 2000 and says 1002 are not shown
        let text = crate::tool_view::popup_text(&json!({"path": "a.md", "content": "line\n".repeat(3000)}));
        let mut body: Vec<Line> = Vec::new();
        super::arg_body(&text, 40, &mut body, Style::default());
        let shown: String = body.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n");
        assert!(shown.contains("⚠ 1002 lines not shown"), "{shown}");
        assert!(body.len() <= 2000 + 2 + 1, "{} rows", body.len());
    }

    #[test]
    fn approval_long_line_takes_at_most_rows_per_line() {
        use ratatui::prelude::{Line, Style};
        let text = crate::tool_view::popup_text(&json!({"content": "x".repeat(5000)}));
        let mut body: Vec<Line> = Vec::new();
        super::arg_body(&text, 40, &mut body, Style::default());
        // 50 wrapped rows, then the marker, and nothing hidden
        assert_eq!(body.len(), super::ROWS_PER_LINE + 2, "{} rows", body.len());
        assert!(!body.iter().any(|l| l.to_string().contains("not shown")));
    }

    /// The approval popup for one MCP call, drawn over the chat.
    fn approval_chat(name: &str, args: serde_json::Value) -> App {
        let mut a = app();
        let call = ToolCall { id: "c1".into(), name: name.into(), args };
        a.convo.approval = Some(crate::convo::Approval::new(call, None, false, &a.tool_ctx));
        a
    }

    #[test]
    fn approval_popup_mcp_patch_reads_as_text() {
        let a = approval_chat(
            "mcp__obsidian__patch_note",
            json!({"path": "40 - Référence/AI/x.md", "oldString": "## Old\nold line", "newString": "## New\nnew line"}),
        );
        let s = screen(&a);
        assert!(s.contains("⚙ obsidian · patch note"), "{s}");
        assert!(s.contains("40 - Référence/AI/x.md"), "{s}");
        assert!(s.contains("replace:") && s.contains("with:"), "{s}");
        assert!(s.contains("## Old") && s.contains("new line"), "{s}");
        assert!(!s.contains("\\n") && !s.contains("oldString") && !s.contains("newString"), "raw JSON shown: {s}");
        // the path is the first line of the body, above the replace text
        let (p, r) = (s.find("40 - Référence").unwrap(), s.find("replace:").unwrap());
        assert!(p < r, "{s}");
    }

    #[test]
    fn approval_popup_mcp_write_shows_content_masked() {
        let tok = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        let a = approval_chat(
            "mcp__obsidian__write_note",
            json!({"path": "n.md", "content": format!("# Title\nkey {tok}\nbody")}),
        );
        let s = screen(&a);
        assert!(s.contains("⚙ obsidian · write note"), "{s}");
        assert!(s.contains("content:") && s.contains("# Title") && s.contains("body"), "{s}");
        assert!(!s.contains(&tok), "secret shown: {s}");
    }

    #[test]
    fn loop_popup_mcp_line_is_clean() {
        let call = ToolCall { id: "c1".into(), name: "mcp__obsidian__patch_note".into(), args: json!({"path": "n.md"}) };
        let mut a = app();
        a.convo.loop_ask = Some(crate::convo::LoopAsk { held: call.clone(), cycle: vec![call] });
        let s = screen(&a);
        assert!(s.contains("obsidian · patch note n.md"), "{s}");
        assert!(!s.contains("mcp__obsidian"), "{s}");
    }

    #[test]
    fn help_screen_does_not_dim_the_loop_or_approval_popup() {
        let mut a = app();
        let call = ToolCall { id: "c1".into(), name: "shell".into(), args: json!({"cmd": "ls"}) };
        a.help_open = true;
        a.convo.loop_ask = Some(crate::convo::LoopAsk { held: call.clone(), cycle: vec![call.clone()] });
        assert!(title_is_bold(&a, "LOOP?"), "loop popup is under the help screen");
        a.convo.loop_ask = None;
        a.convo.approval = Some(crate::convo::Approval::new(call, None, false, &a.tool_ctx));
        assert!(title_is_bold(&a, "⚙ shell"), "approval popup is under the help screen");
    }

    /// One shell call answered with `lines` lines of output.
    fn tool_chat(lines: usize) -> App {
        let mut a = app();
        let mut asst = Msg::new(Role::Assistant, "");
        asst.calls = vec![ToolCall { id: "c1".into(), name: "shell".into(), args: json!({"cmd": "ls"}) }];
        a.msgs.push(asst);
        let body: Vec<String> = (0..lines).map(|i| format!("out{i}")).collect();
        let mut t = Msg::new(Role::Tool, body.join("\n"));
        t.tool_id = Some("c1".into());
        t.tool_name = "shell".into();
        t.tool_ok = true;
        a.msgs.push(t);
        a
    }

    #[test]
    fn tool_line_collapsed() {
        let a = tool_chat(10);
        let s = screen(&a);
        assert!(s.contains("⚙ shell  ls"), "{s}");
        assert!(s.contains("out0"), "first result line shown");
        let shown = (0..10).filter(|i| s.contains(&format!("out{i}"))).count();
        assert!(shown <= 3, "collapsed shows {shown} lines");
    }

    #[test]
    fn tool_line_expanded_with_ctrl_o() {
        let mut a = tool_chat(10);
        a.show_thinking = true;
        let s = screen(&a);
        let shown = (0..10).filter(|i| s.contains(&format!("out{i}"))).count();
        assert_eq!(shown, 10, "{s}");
    }

    /// One tool call with its result, any tool name, any args.
    fn call_chat(name: &str, args: serde_json::Value, text: &str, ok: bool) -> App {
        let mut a = app();
        let mut asst = Msg::new(Role::Assistant, "");
        asst.calls = vec![ToolCall { id: "c1".into(), name: name.into(), args }];
        a.msgs.push(asst);
        let mut t = Msg::new(Role::Tool, text);
        t.tool_id = Some("c1".into());
        t.tool_name = name.into();
        t.tool_ok = ok;
        a.msgs.push(t);
        a
    }

    #[test]
    fn tool_line_mcp_collapsed_is_clean() {
        let path = "40 - Référence/AI/projects/helix-suivi-34.md";
        let a = call_chat(
            "mcp__obsidian__patch_note",
            json!({"newString": "## Branches (rien poussé)\n\n- `agent/issue-34`", "path": path}),
            "{\n  \"success\": true,\n  \"path\": \"40 - Référence/AI/projects/helix-suivi-34.md\"\n}",
            true,
        );
        let s = screen(&a);
        assert!(s.contains("⚙ obsidian · patch note  40 - Référence/AI/projects/helix-suivi-34.md"), "{s}");
        assert!(s.contains("✓ saved 40 - Référence/AI/projects/helix-suivi-34.md"), "{s}");
        assert!(!s.contains("newString") && !s.contains("\"success\""), "raw JSON shown: {s}");
        assert!(s.contains("ctrl-o show all"), "{s}");
    }

    #[test]
    fn tool_line_mcp_expanded_shows_json_masked() {
        let tok = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        let mut a = call_chat(
            "mcp__s__get",
            json!({"query": "x"}),
            &format!("{{\n  \"success\": false,\n  \"error\": \"bad {tok}\"\n}}"),
            true,
        );
        let s = screen(&a);
        assert!(s.contains("✗ bad"), "{s}");
        assert!(!s.contains(&tok), "{s}");
        a.show_thinking = true;
        let s = screen(&a);
        assert!(s.contains("\"success\": false"), "{s}");
        assert!(!s.contains(&tok), "{s}");
    }

    #[test]
    fn tool_line_todo_head_and_checklist() {
        let args = json!({"items": [
            {"text": "fmt fix", "done": true},
            {"text": "tests"},
            {"text": "bump"},
        ]});
        let a = call_chat("todo", args, "[x] fmt fix\n[ ] tests\n[ ] bump\n", true);
        let s = screen(&a);
        assert!(s.contains("⚙ todo  1/3 done"), "{s}");
        assert!(s.contains("[x] fmt fix") && s.contains("[ ] bump"), "{s}");
    }

    #[test]
    fn tool_line_todo_many_items_collapsed_max_five() {
        let items: Vec<_> = (0..7).map(|i| json!({"text": format!("t{i}"), "done": i < 2})).collect();
        let text: String = (0..7).map(|i| format!("[{}] t{i}\n", if i < 2 { "x" } else { " " })).collect();
        let a = call_chat("todo", json!({ "items": items }), &text, true);
        let s = screen(&a);
        assert!(s.contains("⚙ todo  2/7 done"), "{s}");
        assert!(s.contains("[ ] t4") && !s.contains("[ ] t5"), "{s}");
        assert!(s.contains("… +2"), "{s}");
    }

    /// The screen at a given width, with the mode and the folder set.
    fn info_at(width: u16, mode: crate::app::ChatMode, used: bool) -> String {
        let mut a = app();
        a.mode = mode;
        a.models[0].label = "Qwen3.6 35B-A3B abliterated".into();
        if used {
            // after answers: speed and context are shown too
            a.last_tps = Some(39.1);
            a.last_ctx = Some(12_000);
            a.ctx_size = Some(32_768);
        }
        a.tool_ctx.cwd = std::path::PathBuf::from("/opt/lairz-demo-folder");
        let mut t = Terminal::new(TestBackend::new(width, 60)).unwrap();
        t.draw(|f| super::draw(f, &a)).unwrap();
        let buf = t.backend().buffer();
        let last = (0..buf.area.width).map(|x| buf[(x, buf.area.height - 1)].symbol()).collect::<String>();
        last
    }

    #[test]
    fn info_line_shows_cwd_on_wide_screen() {
        let line = info_at(140, crate::app::ChatMode::Ask, false);
        assert!(line.contains("lairz-demo-folder"), "{line}");
        assert!(line.contains("▶ ask"), "{line}");
    }

    #[test]
    fn info_line_drops_cwd_first_on_narrow_screen() {
        let line = info_at(60, crate::app::ChatMode::Ask, false);
        assert!(!line.contains("lairz-demo-folder"), "{line}");
        assert!(line.contains("ask"), "mode word stays: {line}");
    }

    #[test]
    fn info_line_full_chat_at_140_drops_cwd_for_room() {
        // speed + context + the key hint fill 140 columns: the folder goes first
        let line = info_at(140, crate::app::ChatMode::Ask, true);
        assert!(!line.contains("lairz-demo-folder"), "{line}");
        assert!(line.contains("▶ ask") && line.contains("39.1 t/s"), "{line}");
    }

    #[test]
    fn failed_tool_gets_red_cross() {
        let mut a = tool_chat(2);
        a.msgs.last_mut().unwrap().tool_ok = false;
        let s = screen(&a);
        assert!(s.contains("✗ out0"), "{s}");
    }

    fn asking(always: bool) -> App {
        let mut a = app();
        a.convo.approval = Some(crate::convo::Approval::new(
            ToolCall { id: "c1".into(), name: "shell".into(), args: json!({"cmd": "cargo test"}) },
            always.then(|| "always asks: shell".to_string()),
            always,
            &a.tool_ctx,
        ));
        a
    }

    #[test]
    fn memory_popups_wait_for_the_tool_approval() {
        let mut a = asking(false);
        let g = crate::memory::global_path();
        a.remember_ask = Some(vec![(g.clone(), "Likes green tea".into())]);
        a.forget_ask = Some(vec![(g, "Runs CachyOS".into())]);
        let s = screen(&a);
        assert!(s.contains("allow this one"), "{s}");
        assert!(!s.contains("REMEMBER?") && !s.contains("FORGET?"), "{s}");
        // once the approval is answered, FORGET? comes first, then REMEMBER?
        a.convo.approval = None;
        let s = screen(&a);
        assert!(s.contains("FORGET?") && !s.contains("REMEMBER?"), "{s}");
        a.forget_ask = None;
        assert!(screen(&a).contains("REMEMBER?"));
    }

    #[test]
    fn popup_always_shows_two_options() {
        let s = screen(&asking(true));
        assert!(s.contains("allow this one"), "{s}");
        assert!(s.contains("tell it what to do"), "{s}");
        assert!(!s.contains("for this chat"), "{s}");
    }

    #[test]
    fn popup_normal_shows_four() {
        let s = screen(&asking(false));
        for opt in ["allow this one", "allow for this task", "allow for this chat", "tell it what to do"] {
            assert!(s.contains(opt), "missing {opt}: {s}");
        }
    }

    #[test]
    fn tool_result_secret_drawn_masked() {
        let tok = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        let mut a = app();
        let mut asst = Msg::new(Role::Assistant, "");
        asst.calls = vec![ToolCall { id: "c1".into(), name: "shell".into(), args: json!({"cmd": "cat .env"}) }];
        a.msgs.push(asst);
        let mut t = Msg::new(Role::Tool, format!("GH={tok}\nok"));
        t.tool_id = Some("c1".into());
        t.tool_name = "shell".into();
        t.tool_ok = true;
        a.msgs.push(t);
        let s = screen(&a);
        assert!(!s.contains(&tok), "{s}");
        assert!(s.contains("GH=•••masked•••"), "{s}");
        // the stored message keeps the real text: the model still gets it
        assert!(a.msgs.last().unwrap().text.contains(&tok));
    }

    #[test]
    fn popup_edit_shows_diff() {
        let mut a = app();
        a.convo.approval = Some(crate::convo::Approval::new(
            ToolCall { id: "c1".into(), name: "edit".into(), args: json!({"path": "x.txt", "old": "let a = 1;\nlet b = 2;", "new": "let a = 1;\nlet b = 3;"}) },
            None,
            false,
            &a.tool_ctx,
        ));
        let s = screen(&a);
        assert!(s.contains("- let b = 2;"), "{s}");
        assert!(s.contains("+ let b = 3;"), "{s}");
        assert!(s.contains("  let a = 1;"), "context line shown: {s}");
    }

    #[test]
    fn popup_write_existing_file_diffs_against_disk() {
        let dir = std::env::temp_dir().join("lairz-popup-write");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("notes.txt");
        std::fs::write(&file, "keep\nold line\n").unwrap();
        let mut a = app();
        a.convo.approval = Some(crate::convo::Approval::new(ToolCall { id: "c1".into(), name: "write".into(), args: json!({"path": file.to_string_lossy(), "content": "keep\nnew line\n"}) }, None, false, &a.tool_ctx));
        let s = screen(&a);
        assert!(s.contains("- old line"), "{s}");
        assert!(s.contains("+ new line"), "{s}");
        assert!(!s.contains("+ keep"), "unchanged line is context, not added: {s}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn popup_diff_fixed_at_approval_time() {
        let dir = std::env::temp_dir().join("lairz-popup-cache");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cache.txt");
        std::fs::write(&file, "old line\n").unwrap();
        let mut a = app();
        a.convo.approval = Some(crate::convo::Approval::new(ToolCall { id: "c1".into(), name: "write".into(), args: json!({"path": file.to_string_lossy(), "content": "new line\n"}) }, None, false, &a.tool_ctx));
        // the file changes after the question was asked: the popup keeps the diff from that moment
        std::fs::write(&file, "CHANGED ON DISK\n").unwrap();
        let s = screen(&a);
        assert!(s.contains("- old line"), "{s}");
        assert!(!s.contains("CHANGED ON DISK"), "popup re-read the file: {s}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn popup_diff_masks_secrets() {
        let tok = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        let mut a = app();
        a.convo.approval = Some(crate::convo::Approval::new(ToolCall { id: "c1".into(), name: "edit".into(), args: json!({"path": "x.env", "old": format!("T={tok}"), "new": "T=none"}) }, None, false, &a.tool_ctx));
        let s = screen(&a);
        assert!(!s.contains(&tok), "{s}");
        assert!(s.contains("•••masked•••"), "{s}");
    }

    /// One transcript, drawn through the cached or the uncached path.
    fn chat_frame(a: &App, w: u16, cached: bool) -> ratatui::buffer::Buffer {
        crate::theme::set(a.look.theme);
        let mut t = Terminal::new(TestBackend::new(w, 40)).unwrap();
        t.draw(|f| super::draw_chat_with(f, f.area(), a, cached)).unwrap();
        t.backend().buffer().clone()
    }

    /// Every kind of line the chat draws: plain, thinking, tool call + result,
    /// a masked secret, a long wrapped line, a system note, a plan prompt.
    fn mixed_chat() -> App {
        let mut a = app();
        a.msgs.push(Msg::new(Role::User, "hello there"));
        let mut asst = Msg::new(Role::Assistant, "Hi! Here is **bold** and `code`.");
        asst.thinking = "let me think about it".into();
        asst.think_ms = Some(1200);
        a.msgs.push(asst);
        a.msgs.push(Msg::new(Role::Assistant, "wrapping ".repeat(40)));
        let mut asst2 = Msg::new(Role::Assistant, "Listing now.");
        asst2.thinking = "reasoning about listing ".repeat(12);
        asst2.think_ms = Some(15_000);
        asst2.calls = vec![ToolCall { id: "c1".into(), name: "shell".into(), args: json!({"cmd": "ls -la"}) }];
        a.msgs.push(asst2);
        let body: Vec<String> = (0..8).map(|i| format!("out{i} token=sk-abcdefghijklmnopqrstuvwxyz0123")).collect();
        let mut t = Msg::new(Role::Tool, body.join("\n"));
        t.tool_id = Some("c1".into());
        t.tool_name = "shell".into();
        a.msgs.push(t);
        a.msgs.push(Msg::new(Role::System, "a system note"));
        let mut p = Msg::new(Role::User, "plan prompt");
        p.plan = true;
        a.msgs.push(p);
        a.msgs.push(Msg::new(Role::Assistant, "Done."));
        a
    }

    #[test]
    fn cached_frames_equal_uncached_cell_for_cell() {
        let mut a = mixed_chat();
        for w in [100u16, 60] {
            for show in [false, true] {
                a.show_thinking = show;
                let plain = chat_frame(&a, w, false);
                let first = chat_frame(&a, w, true);
                let second = chat_frame(&a, w, true); // from the cache
                assert_eq!(first, plain, "w{w} show{show}: first cached frame differs");
                assert_eq!(second, plain, "w{w} show{show}: cached frame differs");
            }
        }
    }

    #[test]
    fn second_frame_is_served_from_cache() {
        let a = mixed_chat();
        chat_frame(&a, 100, true);
        let misses = a.chat_cache.borrow().misses;
        assert!(misses > 0, "first frame fills the cache");
        chat_frame(&a, 100, true);
        assert_eq!(a.chat_cache.borrow().misses, misses, "second frame re-wrapped something");
        assert!(a.chat_cache.borrow().hits > 0);
    }

    #[test]
    fn width_change_invalidates() {
        let a = mixed_chat();
        let wide = chat_frame(&a, 100, true);
        let before = a.chat_cache.borrow().misses;
        let narrow = chat_frame(&a, 60, true);
        assert!(a.chat_cache.borrow().misses > before, "new width must re-wrap");
        assert_eq!(narrow, chat_frame(&a, 60, false));
        assert_ne!(wide, narrow);
    }

    #[test]
    fn toggle_show_thinking_invalidates() {
        let mut a = mixed_chat();
        let collapsed = chat_frame(&a, 100, true);
        a.show_thinking = true;
        let expanded = chat_frame(&a, 100, true);
        assert_eq!(expanded, chat_frame(&a, 100, false), "expanded must match uncached");
        assert_ne!(collapsed, expanded, "expanding must change the screen");
        a.show_thinking = false;
        assert_eq!(chat_frame(&a, 100, true), collapsed, "collapsing again restores it");
    }

    #[test]
    fn appended_token_updates_last_message() {
        let mut a = mixed_chat();
        chat_frame(&a, 100, true);
        a.msgs.last_mut().unwrap().text.push_str(" streamed tokens");
        let cached = chat_frame(&a, 100, true);
        assert_eq!(cached, chat_frame(&a, 100, false));
        assert!(a.chat_plain.borrow().iter().any(|l| l.contains("streamed tokens")));
    }

    #[test]
    fn chat_plain_matches_uncached() {
        let a = mixed_chat();
        chat_frame(&a, 100, false);
        let plain = a.chat_plain.borrow().clone();
        chat_frame(&a, 100, true);
        chat_frame(&a, 100, true);
        assert_eq!(*a.chat_plain.borrow(), plain);
        assert!(plain.iter().any(|l| l.contains("token=")), "masked line present");
    }

    #[test]
    fn theme_change_invalidates() {
        let mut a = mixed_chat();
        chat_frame(&a, 100, true);
        a.look.theme = crate::theme::Theme::from_gradient((10, 200, 10), (200, 10, 200));
        let cached = chat_frame(&a, 100, true);
        assert_eq!(cached, chat_frame(&a, 100, false), "new theme must redraw");
    }

    /// Three answers with the same role and no thinking: only their text tells them apart.
    fn same_role_chat() -> App {
        let mut a = app();
        for t in ["apple", "banana", "cherry"] {
            a.msgs.push(Msg::new(Role::Assistant, t));
        }
        a
    }

    #[test]
    fn removing_first_message_shifts_indices() {
        let mut a = same_role_chat();
        chat_frame(&a, 100, true);
        // remove "apple": every later message moves down one slot
        let i = a.msgs.iter().position(|m| m.text == "apple").unwrap();
        a.msgs.remove(i);
        let cached = chat_frame(&a, 100, true);
        assert_eq!(cached, chat_frame(&a, 100, false));
        let plain = a.chat_plain.borrow().clone();
        assert!(plain.iter().any(|l| l.contains("banana")));
        assert!(!plain.iter().any(|l| l.contains("apple")), "old text must be gone");
    }

    #[test]
    fn clear_then_new_messages_invalidate() {
        let mut a = same_role_chat();
        chat_frame(&a, 100, true);
        a.msgs.clear(); // /clear
        a.msgs.push(Msg::new(Role::Assistant, "alpha"));
        a.msgs.push(Msg::new(Role::Assistant, "beta"));
        let cached = chat_frame(&a, 100, true);
        assert_eq!(cached, chat_frame(&a, 100, false));
        let plain = a.chat_plain.borrow().clone();
        assert!(plain.iter().any(|l| l.contains("alpha")));
        assert!(!plain.iter().any(|l| l.contains("cherry")));
    }

    #[test]
    fn tool_states_invalidate() {
        let call = ToolCall { id: "c1".into(), name: "shell".into(), args: json!({"cmd": "ls"}) };
        let mut a = app();
        let mut asst = Msg::new(Role::Assistant, "Listing.");
        asst.calls = vec![call.clone()];
        a.msgs.push(asst);
        // idle, no result yet: this frame is stored in the cache
        assert_eq!(chat_frame(&a, 100, true), chat_frame(&a, 100, false));
        // waiting for approval
        a.convo.approval = Some(crate::convo::Approval::new(call.clone(), None, false, &a.tool_ctx));
        assert_eq!(chat_frame(&a, 100, true), chat_frame(&a, 100, false));
        assert!(a.chat_plain.borrow().iter().any(|l| l.contains("waiting for you")));
        // answered (no result yet): the stored frame must not come back
        a.convo.approval = None;
        assert_eq!(chat_frame(&a, 100, true), chat_frame(&a, 100, false));
        assert!(!a.chat_plain.borrow().iter().any(|l| l.contains("waiting for you")));
        // running
        let (_tx, rx) = std::sync::mpsc::channel();
        a.convo.running = Some(crate::convo::Running {
            call: call.clone(),
            rx,
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            abandoned: false,
            fallback: crate::tools::ToolCtx::default(),
        });
        chat_frame(&a, 100, true);
        assert!(a.chat_plain.borrow().iter().any(|l| l.contains("running")));
        // done: the result arrives
        a.convo.running = None;
        let mut r = Msg::new(Role::Tool, "file.txt");
        r.tool_id = Some("c1".into());
        r.tool_name = "shell".into();
        a.msgs.push(r);
        let done = chat_frame(&a, 100, true);
        assert_eq!(done, chat_frame(&a, 100, false));
        assert!(a.chat_plain.borrow().iter().any(|l| l.contains("file.txt")));
        assert!(!a.chat_plain.borrow().iter().any(|l| l.contains("running")));
    }

    /// Timing note (asserts nothing): 500 messages, uncached vs cached frames.
    /// Run: cargo test chat_frame_timing_500 -- --ignored --nocapture
    #[test]
    #[ignore]
    fn chat_frame_timing_500() {
        let mut a = app();
        for i in 0..500 {
            if i % 2 == 0 {
                a.msgs.push(Msg::new(Role::User, format!("question {i} about the thing")));
            } else {
                let mut m = Msg::new(Role::Assistant, "an answer with some words ".repeat(12));
                m.thinking = "thinking words ".repeat(20);
                m.think_ms = Some(900);
                if i % 10 == 1 {
                    m.calls = vec![ToolCall { id: format!("c{i}"), name: "shell".into(), args: json!({"cmd": "ls"}) }];
                    let mut r = Msg::new(Role::Tool, "x\ny\nz token=sk-abcdefghijklmnopqrstuvwxyz0123");
                    r.tool_id = Some(format!("c{i}"));
                    r.tool_name = "shell".into();
                    a.msgs.push(m);
                    a.msgs.push(r);
                    continue;
                }
                a.msgs.push(m);
            }
        }
        const N: u32 = 20;
        let t0 = std::time::Instant::now();
        for _ in 0..N {
            chat_frame(&a, 100, false);
        }
        let uncached = t0.elapsed() / N;
        chat_frame(&a, 100, true); // fill
        let t1 = std::time::Instant::now();
        for _ in 0..N {
            chat_frame(&a, 100, true);
        }
        let cached = t1.elapsed() / N;
        eprintln!("chat frame, 500 msgs: uncached {uncached:?}/frame, cached {cached:?}/frame");
    }

    #[test]
    fn ask_user_popup_shows_question_options_and_other() {
        let mut a = app();
        a.convo.user_ask = Some(crate::convo::UserAsk {
            call: ToolCall { id: "u1".into(), name: "ask_user".into(), args: json!({}) },
            question: "Which colour should it be?".into(),
            options: vec!["red".into(), format!("blue {} END", "very ".repeat(25))],
            multi: false,
            ticked: vec![false, false],
        });
        let s = screen(&a);
        assert!(s.contains("QUESTION") && s.contains("Which colour should it be?"), "{s}");
        assert!(s.contains("1  red") && s.contains("2  blue") && s.contains("3  other…"), "{s}");
        assert!(s.contains("END"), "a long option wraps, it is not clipped: {s}");
        assert!(s.contains("esc skip"), "{s}");
        a.help_open = true;
        assert!(title_is_bold(&a, "QUESTION"), "drawn above the help screen");
        a.help_open = false;
        let q = a.convo.user_ask.as_mut().unwrap();
        q.multi = true;
        q.ticked = vec![true, false];
        let s = screen(&a);
        assert!(s.contains("[x] red") && s.contains("[ ] blue"), "{s}");
    }
}
