use crate::app::{App, Screen};
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Paragraph};

// red ramp (bright top -> dark) for a 3D-lit look; no backgrounds anywhere
const L0: Color = Color::Rgb(255, 92, 92);
const L1: Color = Color::Rgb(244, 52, 52);
const L2: Color = Color::Rgb(222, 30, 30);
const L3: Color = Color::Rgb(182, 20, 20);
const L4: Color = Color::Rgb(142, 14, 14);
const SHADOW: Color = Color::Rgb(84, 10, 10);
const RED: Color = Color::Rgb(238, 44, 44);
const RED_DIM: Color = Color::Rgb(130, 24, 24);
const FG: Color = Color::Rgb(214, 214, 214);
const WHITE: Color = Color::Rgb(250, 250, 250);
const DIM: Color = Color::DarkGray;

const RAMP: [Color; 5] = [L0, L1, L2, L3, L4];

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
            Constraint::Length(LOGO.len() as u16 + 1), // logo + shadow row
            Constraint::Length(2),                      // subtitle + rule
            Constraint::Min(0),
            Constraint::Length(2),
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
        let c = RAMP[i.min(RAMP.len() - 1)];
        lines.push(Line::from(Span::styled(
            format!("  {row}"),
            Style::default().fg(c).add_modifier(Modifier::BOLD),
        )));
    }
    // 3D base: a thin reflected shadow of the bottom row
    let shadow: String = LOGO[LOGO.len() - 1]
        .chars()
        .map(|ch| if ch == '█' { '▀' } else { ' ' })
        .collect();
    lines.push(Line::from(Span::styled(
        format!("  {shadow}"),
        Style::default().fg(SHADOW),
    )));
    f.render_widget(Paragraph::new(lines), area);
}

fn draw_subtitle(f: &mut Frame, area: Rect) {
    let line = Line::from(vec![
        Span::styled("  Z0K0", Style::default().fg(RED).add_modifier(Modifier::BOLD)),
        Span::styled("57", Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
        Span::styled("  ·  local AI model manager  ·  ", Style::default().fg(DIM)),
        Span::styled(
            format!("v{}", env!("CARGO_PKG_VERSION")),
            Style::default().fg(RED_DIM),
        ),
    ]);
    f.render_widget(Paragraph::new(line), area);
}

/// Left accent bar for the selected row (no background highlight).
fn marker(sel: bool) -> Span<'static> {
    if sel {
        Span::styled("  ▌ ", Style::default().fg(RED).add_modifier(Modifier::BOLD))
    } else {
        Span::styled("    ", Style::default())
    }
}
fn row_style(sel: bool) -> Style {
    if sel {
        Style::default().fg(WHITE).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(FG)
    }
}

fn draw_menu(f: &mut Frame, area: Rect, app: &App) {
    let mut lines: Vec<Line> = vec![Line::from("")];
    for (i, m) in app.models.iter().enumerate() {
        let sel = app.menu_idx == i;
        let running = app.running.get(i).copied().unwrap_or(false);
        let (dot, dcol) = if running { ("●", Color::Green) } else { ("○", DIM) };
        let size = app
            .sizes
            .get(i)
            .map(|(s, _)| s.clone())
            .unwrap_or_else(|| m.size.clone());
        lines.push(Line::from(vec![
            marker(sel),
            Span::styled(format!("{dot} "), Style::default().fg(dcol)),
            Span::styled(format!("{:<28}", m.label), row_style(sel)),
            Span::styled(format!("{:<10}", size), Style::default().fg(DIM)),
            Span::styled(
                format!(":{:<5}", m.port),
                Style::default().fg(if running { Color::Green } else { DIM }),
            ),
            Span::styled(format!("{}", m.backend.tag()), Style::default().fg(RED_DIM)),
        ]));
        if let Some(note) = &m.note {
            lines.push(Line::from(Span::styled(
                format!("        ⚠ {note}"),
                Style::default().fg(Color::Rgb(200, 160, 60)),
            )));
        }
    }
    lines.push(Line::from(""));
    lines.push(rule());
    lines.push(Line::from(""));
    let actions = ["settings", "stats", "quit"];
    let icons = ["✦", "▣", "⏻"];
    let base = app.models.len();
    for (j, a) in actions.iter().enumerate() {
        let sel = app.menu_idx == base + j;
        lines.push(Line::from(vec![
            marker(sel),
            Span::styled(format!("{} ", icons[j]), Style::default().fg(RED)),
            Span::styled(a.to_string(), row_style(sel)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), pad(area));
}

fn draw_settings(f: &mut Frame, area: Rect, app: &App) {
    let c = &app.cfg;
    let rows = [
        ("effort", c.effort.clone(), "low · medium · high"),
        ("context", c.ctx.to_string(), "tokens"),
        ("threads", c.threads.to_string(), "CPU threads"),
        ("temperature", format!("{:.2}", c.temp), ""),
        ("reasoning", c.reasoning.clone(), "on · off · auto"),
        ("color", c.color.clone(), "on · off · auto"),
    ];
    let mut lines: Vec<Line> = vec![title("SETTINGS"), Line::from("")];
    for (i, (name, val, hint)) in rows.iter().enumerate() {
        let sel = app.settings_idx == i;
        lines.push(Line::from(vec![
            marker(sel),
            Span::styled(format!("{:<13}", name), row_style(sel)),
            Span::styled("◂ ", Style::default().fg(RED_DIM)),
            Span::styled(
                format!("{:^9}", val),
                Style::default().fg(RED).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" ▸", Style::default().fg(RED_DIM)),
            Span::styled(format!("   {hint}"), Style::default().fg(DIM)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), pad(area));
}

fn draw_stats(f: &mut Frame, area: Rect, app: &App) {
    let mut lines: Vec<Line> = vec![title("STATS"), Line::from("")];
    if let Some(s) = &app.stats {
        lines.push(section("GPU"));
        if s.gpus.is_empty() {
            lines.push(dim_line("    no NVIDIA GPU"));
        }
        for g in &s.gpus {
            lines.push(Line::from(Span::styled(
                format!("    {}", g.name),
                Style::default().fg(FG),
            )));
            let used: f64 = g.mem_used.parse().unwrap_or(0.0);
            let total: f64 = g.mem_total.parse().unwrap_or(1.0);
            lines.push(Line::from(vec![
                Span::styled("    ", Style::default()),
                bar(used / total, 24),
                Span::styled(
                    format!("  {} / {} MiB   util {}%   {}°C", g.mem_used, g.mem_total, g.util, g.temp),
                    Style::default().fg(DIM),
                ),
            ]));
        }
        lines.push(Line::from(""));
        lines.push(section("SERVERS"));
        if s.servers.is_empty() {
            lines.push(dim_line("    none running"));
        }
        for (a, p) in &s.servers {
            lines.push(Line::from(vec![
                Span::styled("    ● ", Style::default().fg(Color::Green)),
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
                ("✗", Color::Rgb(200, 160, 60))
            };
            lines.push(Line::from(vec![
                Span::styled(format!("    {mk} "), Style::default().fg(col)),
                Span::styled(format!("{:<30}", label), Style::default().fg(FG)),
                Span::styled(size.clone(), Style::default().fg(DIM)),
            ]));
        }
    } else {
        lines.push(dim_line("    (no data)"));
    }
    f.render_widget(Paragraph::new(lines), pad(area));
}

fn draw_help(f: &mut Frame, area: Rect, app: &App) {
    let txt = match app.screen {
        Screen::Menu => "  ↑↓ move   ⏎ chat   x start/stop   R restart   s settings   t stats   q quit",
        Screen::Settings => "  ↑↓ field   ◂▸ change   esc back   q quit",
        Screen::Stats => "  r refresh   esc back   q quit",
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
                .border_style(Style::default().fg(RED_DIM)),
        ),
        area,
    );
}

/// A small horizontal meter: filled red, empty dim.
fn bar(frac: f64, width: usize) -> Span<'static> {
    let frac = frac.clamp(0.0, 1.0);
    let fill = (frac * width as f64).round() as usize;
    let mut s = String::new();
    for i in 0..width {
        s.push(if i < fill { '█' } else { '░' });
    }
    let col = if frac > 0.9 { Color::Rgb(255, 80, 80) } else { RED };
    Span::styled(s, Style::default().fg(col))
}

fn title(t: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled("  ", Style::default()),
        Span::styled(
            t.to_string(),
            Style::default().fg(RED).add_modifier(Modifier::BOLD),
        ),
    ])
}
fn section(t: &str) -> Line<'static> {
    Line::from(Span::styled(
        format!("  {t}"),
        Style::default().fg(RED_DIM).add_modifier(Modifier::BOLD),
    ))
}
fn rule() -> Line<'static> {
    Line::from(Span::styled(
        format!("  {}", "─".repeat(52)),
        Style::default().fg(Color::Rgb(60, 20, 20)),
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
