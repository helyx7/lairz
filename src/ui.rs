use crate::app::{App, Screen};
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Paragraph};

const RED: Color = Color::Rgb(222, 38, 38);
const RED_DIM: Color = Color::Rgb(130, 24, 24);
const INK: Color = Color::Rgb(20, 20, 20); // "black"
const FG: Color = Color::Rgb(210, 210, 210);
const DIM: Color = Color::DarkGray;
const SEL_BG: Color = Color::Rgb(60, 6, 6);

const LOGO: &[&str] = &[
    "███████  ██████  ██  ██  ██████  ███████ ███████",
    "    ██   ██    ██ ██ ██  ██    ██ ██          ██ ",
    "   ██    ██    ██ ████   ██    ██ ███████    ██  ",
    "  ██     ██    ██ ██ ██  ██    ██      ██   ██   ",
    "███████  ██████  ██  ██  ██████  ███████   ██    ",
];

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(LOGO.len() as u16 + 1),
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .split(area);

    draw_logo(f, chunks[0]);
    draw_subtitle(f, chunks[1]);
    match app.screen {
        Screen::Menu => draw_menu(f, chunks[2], app),
        Screen::Settings => draw_settings(f, chunks[2], app),
        Screen::Stats => draw_stats(f, chunks[2], app),
    }
    draw_help(f, chunks[3], app);
}

fn draw_logo(f: &mut Frame, area: Rect) {
    let mut lines: Vec<Line> = Vec::new();
    for (i, row) in LOGO.iter().enumerate() {
        // red glyphs with a darker-red shadow on alternating rows for depth
        let c = if i % 2 == 0 { RED } else { RED_DIM };
        lines.push(Line::from(Span::styled(
            format!("  {row}"),
            Style::default().fg(c).bg(INK).add_modifier(Modifier::BOLD),
        )));
    }
    f.render_widget(Paragraph::new(lines), area);
}

fn draw_subtitle(f: &mut Frame, area: Rect) {
    let line = Line::from(vec![
        Span::styled("  Z0K0", Style::default().fg(RED).add_modifier(Modifier::BOLD)),
        Span::styled("57", Style::default().fg(FG).add_modifier(Modifier::BOLD)),
        Span::styled("  ·  local AI model manager", Style::default().fg(DIM)),
    ]);
    f.render_widget(Paragraph::new(line), area);
}

fn draw_menu(f: &mut Frame, area: Rect, app: &App) {
    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(""));
    for (i, m) in app.models.iter().enumerate() {
        let sel = app.menu_idx == i;
        let running = app.running.get(i).copied().unwrap_or(false);
        let (dot, dot_col) = if running {
            ("●", Color::Green)
        } else {
            ("○", DIM)
        };
        let size = app
            .sizes
            .get(i)
            .map(|(s, _)| s.clone())
            .unwrap_or_else(|| m.size.clone());
        let mut spans = vec![
            marker(sel),
            Span::styled(format!("{dot} "), Style::default().fg(dot_col)),
            Span::styled(
                format!("{:<28}", m.label),
                row_style(sel).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{:<10}", size), Style::default().fg(DIM)),
            Span::styled(
                format!(":{:<5}", m.port),
                Style::default().fg(if running { Color::Green } else { DIM }),
            ),
            Span::styled(format!("[{}]", m.backend.tag()), Style::default().fg(RED_DIM)),
        ];
        if sel {
            for s in spans.iter_mut() {
                s.style = s.style.bg(SEL_BG);
            }
        }
        lines.push(Line::from(spans));
        if let Some(note) = &m.note {
            lines.push(Line::from(Span::styled(
                format!("        ⚠ {note}"),
                Style::default().fg(Color::Yellow),
            )));
        }
    }
    lines.push(Line::from(""));
    let actions = ["⚙  settings", "▤  stats", "⏻  quit"];
    let base = app.models.len();
    for (j, a) in actions.iter().enumerate() {
        let idx = base + j;
        let sel = app.menu_idx == idx;
        let mut sp = vec![marker(sel), Span::styled(a.to_string(), row_style(sel))];
        if sel {
            for s in sp.iter_mut() {
                s.style = s.style.bg(SEL_BG);
            }
        }
        lines.push(Line::from(sp));
    }
    f.render_widget(Paragraph::new(lines), pad(area));
}

fn draw_settings(f: &mut Frame, area: Rect, app: &App) {
    let c = &app.cfg;
    let rows = [
        ("effort", c.effort.clone(), "low / medium / high"),
        ("context", c.ctx.to_string(), "tokens"),
        ("threads", c.threads.to_string(), "CPU threads"),
        ("temperature", format!("{:.2}", c.temp), ""),
        ("reasoning", c.reasoning.clone(), "on / off / auto"),
        ("color", c.color.clone(), "on / off / auto"),
    ];
    let mut lines: Vec<Line> = vec![Line::from(Span::styled(
        "  SETTINGS",
        Style::default().fg(RED).add_modifier(Modifier::BOLD),
    ))];
    lines.push(Line::from(""));
    for (i, (name, val, hint)) in rows.iter().enumerate() {
        let sel = app.settings_idx == i;
        let mut sp = vec![
            marker(sel),
            Span::styled(format!("{:<14}", name), row_style(sel)),
            Span::styled(
                format!("◂ {:^8} ▸", val),
                Style::default().fg(RED).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("   {hint}"), Style::default().fg(DIM)),
        ];
        if sel {
            for s in sp.iter_mut() {
                s.style = s.style.bg(SEL_BG);
            }
        }
        lines.push(Line::from(sp));
    }
    f.render_widget(Paragraph::new(lines), pad(area));
}

fn draw_stats(f: &mut Frame, area: Rect, app: &App) {
    let mut lines: Vec<Line> = vec![Line::from(Span::styled(
        "  STATS",
        Style::default().fg(RED).add_modifier(Modifier::BOLD),
    ))];
    lines.push(Line::from(""));
    if let Some(s) = &app.stats {
        lines.push(section("GPU"));
        if s.gpus.is_empty() {
            lines.push(dim_line("  no NVIDIA GPU / nvidia-smi"));
        }
        for g in &s.gpus {
            lines.push(Line::from(Span::styled(
                format!("  {}", g.name),
                Style::default().fg(FG),
            )));
            lines.push(Line::from(Span::styled(
                format!(
                    "  VRAM {} / {} MiB    util {}%    {}°C",
                    g.mem_used, g.mem_total, g.util, g.temp
                ),
                Style::default().fg(DIM),
            )));
        }
        lines.push(Line::from(""));
        lines.push(section("RUNNING SERVERS"));
        if s.servers.is_empty() {
            lines.push(dim_line("  none"));
        }
        for (a, p) in &s.servers {
            lines.push(Line::from(vec![
                Span::styled("  ● ", Style::default().fg(RED)),
                Span::styled(format!("{a}  "), Style::default().fg(FG)),
                Span::styled(format!(":{p}"), Style::default().fg(DIM)),
            ]));
        }
        lines.push(Line::from(""));
        lines.push(section("MODELS"));
        for (label, size, exists) in &s.sizes {
            let (mk, col) = if *exists {
                ("✓", Color::Green)
            } else {
                ("✗", Color::Yellow)
            };
            lines.push(Line::from(vec![
                Span::styled(format!("  {mk} "), Style::default().fg(col)),
                Span::styled(format!("{:<30}", label), Style::default().fg(FG)),
                Span::styled(size.clone(), Style::default().fg(DIM)),
            ]));
        }
    } else {
        lines.push(dim_line("  (no data)"));
    }
    f.render_widget(Paragraph::new(lines), pad(area));
}

fn draw_help(f: &mut Frame, area: Rect, app: &App) {
    let txt = match app.screen {
        Screen::Menu => " ↑↓ move  ⏎ chat  x start/stop  R restart  s settings  t stats  q quit",
        Screen::Settings => " ↑↓ field   ◂▸ change   esc back   q quit",
        Screen::Stats => " r refresh   esc back   q quit",
    };
    let mut spans = vec![Span::styled(txt, Style::default().fg(DIM).bg(INK))];
    if !app.status.is_empty() {
        spans.push(Span::styled(
            format!("   {}", app.status),
            Style::default().fg(Color::Green).bg(INK),
        ));
    }
    f.render_widget(
        Paragraph::new(Line::from(spans))
            .block(Block::default().borders(Borders::TOP).border_style(Style::default().fg(RED_DIM))),
        area,
    );
}

fn marker(sel: bool) -> Span<'static> {
    if sel {
        Span::styled("  ▸ ", Style::default().fg(RED).add_modifier(Modifier::BOLD).bg(SEL_BG))
    } else {
        Span::styled("    ", Style::default())
    }
}
fn row_style(sel: bool) -> Style {
    if sel {
        Style::default().fg(Color::White)
    } else {
        Style::default().fg(FG)
    }
}
fn section(t: &str) -> Line<'static> {
    Line::from(Span::styled(
        format!("  {t}"),
        Style::default().fg(RED_DIM).add_modifier(Modifier::BOLD),
    ))
}
fn dim_line(t: &str) -> Line<'static> {
    Line::from(Span::styled(t.to_string(), Style::default().fg(DIM)))
}
fn pad(area: Rect) -> Rect {
    Rect {
        x: area.x + 1,
        y: area.y,
        width: area.width.saturating_sub(2),
        height: area.height,
    }
}
