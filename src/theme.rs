//! Color themes. Every theme is a vertical gradient (top → bottom) like the
//! original red logo; all UI tints (accent, dim, panels, selection…) are
//! derived from it. "blood" keeps the original hand-picked values exactly.
use ratatui::style::Color;
use std::cell::Cell;

pub type Rgb = (u8, u8, u8);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub top: Rgb,
    pub bottom: Rgb,
    /// main accent (prompt, titles, highlights)
    pub accent: Color,
    /// muted accent (borders, hints)
    pub dim: Color,
    /// menu logo rows (bright → dark)
    pub ramp: [Color; 5],
    /// reflected shadow row under the logo
    pub shadow: Color,
    /// popup background
    pub panel: Color,
    /// dimmed backdrop behind popups
    pub backdrop: Color,
    /// selection background
    pub sel: Color,
    /// scrollbar track
    pub track: Color,
    /// input placeholder
    pub placeholder: Color,
    /// horizontal rules
    pub rule: Color,
    /// delete fade: start → end
    pub fade_from: Rgb,
    pub fade_to: Rgb,
}

/// Built-in palettes: (id, display name, top, bottom).
pub const PALETTES: &[(&str, &str, Rgb, Rgb)] = &[
    ("blood", "Blood", (255, 92, 92), (115, 12, 12)),
    ("ember", "Ember", (255, 176, 84), (150, 40, 10)),
    ("gold", "Gold", (255, 232, 128), (150, 98, 10)),
    ("sunset", "Sunset", (255, 214, 96), (196, 28, 64)),
    ("sakura", "Sakura", (255, 196, 224), (170, 56, 110)),
    ("synth", "Synthwave", (255, 112, 222), (92, 34, 184)),
    ("violet", "Violet", (214, 156, 255), (82, 22, 152)),
    ("ocean", "Ocean", (112, 196, 255), (12, 52, 142)),
    ("ice", "Ice", (226, 250, 255), (62, 140, 192)),
    ("aurora", "Aurora", (124, 255, 204), (122, 42, 200)),
    ("matrix", "Matrix", (128, 255, 164), (10, 102, 42)),
    ("toxic", "Toxic", (196, 255, 92), (42, 122, 10)),
    ("mono", "Mono", (246, 246, 246), (92, 92, 92)),
];

pub fn rgb(c: Rgb) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// Linear blend a → b at t (0..1), truncating like the original logo math.
pub fn lerp(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let f = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t) as u8;
    (f(a.0, b.0), f(a.1, b.1), f(a.2, b.2))
}

fn scale(c: Rgb, k: f64) -> Rgb {
    let f = |x: u8| ((x as f64) * k).round().clamp(0.0, 255.0) as u8;
    (f(c.0), f(c.1), f(c.2))
}

impl Theme {
    /// The original Zoko57 red, value for value.
    pub fn blood() -> Theme {
        Theme {
            top: (255, 92, 92),
            bottom: (115, 12, 12),
            accent: Color::Rgb(238, 44, 44),
            dim: Color::Rgb(130, 24, 24),
            ramp: [
                Color::Rgb(255, 92, 92),
                Color::Rgb(244, 52, 52),
                Color::Rgb(222, 30, 30),
                Color::Rgb(182, 20, 20),
                Color::Rgb(142, 14, 14),
            ],
            shadow: Color::Rgb(84, 10, 10),
            panel: Color::Rgb(18, 10, 10),
            backdrop: Color::Rgb(10, 7, 7),
            sel: Color::Rgb(120, 26, 26),
            track: Color::Rgb(40, 14, 14),
            placeholder: Color::Rgb(96, 34, 34),
            rule: Color::Rgb(60, 20, 20),
            fade_from: (255, 92, 92),
            fade_to: (46, 12, 12),
        }
    }

    /// Derive a full theme from a gradient.
    pub fn from_gradient(top: Rgb, bottom: Rgb) -> Theme {
        let accent = lerp(top, bottom, 0.22);
        Theme {
            top,
            bottom,
            accent: rgb(accent),
            dim: rgb(scale(lerp(top, bottom, 0.55), 0.62)),
            ramp: [
                rgb(top),
                rgb(lerp(top, bottom, 0.2)),
                rgb(lerp(top, bottom, 0.4)),
                rgb(lerp(top, bottom, 0.65)),
                rgb(lerp(top, bottom, 0.85)),
            ],
            shadow: rgb(scale(bottom, 0.7)),
            panel: rgb(lerp((14, 14, 14), bottom, 0.12)),
            backdrop: rgb(lerp((8, 8, 8), bottom, 0.06)),
            sel: rgb(scale(bottom, 1.05)),
            track: rgb(scale(bottom, 0.35)),
            placeholder: rgb(scale(accent, 0.4)),
            rule: rgb(scale(bottom, 0.52)),
            fade_from: top,
            fade_to: scale(bottom, 0.4),
        }
    }

    /// Theme by palette id; "blood" (and unknown ids) give the original red.
    pub fn by_id(id: &str) -> Theme {
        match PALETTES.iter().find(|p| p.0 == id) {
            Some(p) if p.0 != "blood" => Theme::from_gradient(p.2, p.3),
            _ => Theme::blood(),
        }
    }

    /// Gradient color for row `row` of `total` (logo / art rows).
    pub fn grad(&self, row: usize, total: usize) -> Color {
        let t = if total <= 1 { 0.0 } else { row as f64 / (total - 1) as f64 };
        rgb(lerp(self.top, self.bottom, t))
    }

    /// Delete-fade color at progress t (0..1).
    pub fn fade(&self, t: f64) -> Color {
        rgb(lerp(self.fade_from, self.fade_to, t.clamp(0.0, 1.0)))
    }
}

/// Parse "#rrggbb" / "rrggbb".
pub fn parse_hex(s: &str) -> Option<Rgb> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some(((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

pub fn to_hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

thread_local! {
    static CURRENT: Cell<Theme> = Cell::new(Theme::blood());
}

/// The active theme (UI draws on one thread).
pub fn th() -> Theme {
    CURRENT.with(|c| c.get())
}

pub fn set(t: Theme) {
    CURRENT.with(|c| c.set(t));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blood_gradient_matches_original_formula() {
        // original: r = 255 - t*140, g = b = max(92 - t*80, 10)
        let t = Theme::blood();
        for (row, total) in [(0, 9), (4, 9), (8, 9), (2, 5)] {
            let f = row as f64 / (total - 1) as f64;
            let r = (255.0 - f * 140.0) as u8;
            let g = (92.0 - f * 80.0).max(10.0) as u8;
            assert_eq!(t.grad(row, total), Color::Rgb(r, g, g));
        }
        assert_eq!(Theme::by_id("blood"), Theme::blood());
        assert_eq!(Theme::by_id("nope"), Theme::blood());
    }

    #[test]
    fn hex_roundtrip() {
        assert_eq!(parse_hex("#ff5c5c"), Some((255, 92, 92)));
        assert_eq!(parse_hex("00ff00"), Some((0, 255, 0)));
        assert_eq!(parse_hex("#fff"), None);
        assert_eq!(to_hex((1, 2, 255)), "#0102ff");
    }

    #[test]
    fn every_palette_builds() {
        for p in PALETTES {
            let t = Theme::by_id(p.0);
            assert_eq!(t.top, p.2);
        }
    }
}
