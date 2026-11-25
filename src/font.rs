//! 4-row block font for generated logos, in the style of the original
//! ZOKO57 logo (Z, O, K, 5, 7 are copied from it; round parts use ▀ ▄). Glyphs are joined with a
//! 2-column gap; a space is 1 column, so "ZOKO 57" gives the original logo.
pub const ROWS: usize = 4;
pub const GAP: usize = 2;
/// Max characters in a logo word.
pub const MAX_LEN: usize = 10;

fn glyph(c: char) -> Option<[&'static str; ROWS]> {
    Some(match c {
        'A' => ["▄██▄", "█  █", "████", "█  █"],
        'B' => ["███▄", "█▄▄▀", "█  █", "███▀"],
        'C' => ["████", "█   ", "█   ", "████"],
        'D' => ["███▄", "█  █", "█  █", "███▀"],
        'E' => ["████", "█▄▄ ", "█   ", "████"],
        'F' => ["████", "█▄▄ ", "█   ", "█   "],
        'G' => ["████", "█   ", "█ ▀█", "████"],
        'H' => ["█  █", "████", "█  █", "█  █"],
        'I' => ["███", " █ ", " █ ", "███"],
        'J' => ["   █", "   █", "█  █", "▀██▀"],
        'K' => ["█ █", "██ ", "█ █", "█ █"],
        'L' => ["█   ", "█   ", "█   ", "████"],
        'M' => ["█   █", "██ ██", "█ █ █", "█   █"],
        'N' => ["█  █", "██ █", "█ ██", "█  █"],
        'O' => ["████", "█  █", "█  █", "████"],
        'P' => ["███▄", "█  █", "███▀", "█   "],
        'Q' => ["████ ", "█  █ ", "█ ▀█ ", "███▀▄"],
        'R' => ["███▄", "█  █", "███▀", "█  █"],
        'S' => [" ███", "██  ", "  ██", "███ "],
        'T' => ["████", " ██ ", " ██ ", " ██ "],
        'U' => ["█  █", "█  █", "█  █", "████"],
        'V' => ["█  █", "█  █", "▀▄▄▀", " ▀▀ "],
        'W' => ["█   █", "█ █ █", "██ ██", "█   █"],
        'X' => ["█  █", "▀▄▄▀", "▄▀▀▄", "█  █"],
        'Y' => ["█  █", "▀▄▄▀", " ██ ", " ██ "],
        'Z' => ["████", "  ██", " ██ ", "████"],
        '0' => ["████", "█ ██", "██ █", "████"],
        '1' => [" █ ", "██ ", " █ ", "███"],
        '2' => ["███▄", "   █", "▄▀▀ ", "████"],
        '3' => ["███▄", " ▄▄█", "   █", "███▀"],
        '4' => ["█  █", "████", "   █", "   █"],
        '5' => ["████", "██  ", "  ██", "███ "],
        '6' => ["████", "█   ", "█▀▀█", "████"],
        '7' => ["████", "  ██", " ██ ", " ██ "],
        '8' => ["████", "█▄▄█", "█  █", "████"],
        '9' => ["████", "█  █", "▀▀▀█", "████"],
        ' ' => [" ", " ", " ", " "],
        '-' => ["   ", "███", "   ", "   "],
        '_' => ["    ", "    ", "    ", "████"],
        '.' => [" ", " ", " ", "█"],
        '!' => ["█", "█", " ", "█"],
        '?' => ["███", "  █", " █ ", " ▄ "],
        '+' => ["   ", " █ ", "███", " █ "],
        '&' => [" ██ ", "█▄▀ ", "█ ▀▄", "██▀█"],
        _ => return None,
    })
}

/// Characters a logo word may use (after uppercasing).
pub fn supported(c: char) -> bool {
    glyph(c.to_ascii_uppercase()).is_some()
}

/// Clean a typed word: uppercase, supported chars only, at most MAX_LEN.
pub fn sanitize(word: &str) -> String {
    word.chars()
        .map(|c| c.to_ascii_uppercase())
        .filter(|c| glyph(*c).is_some())
        .take(MAX_LEN)
        .collect()
}

/// Render a word as 4 rows of block glyphs (unsupported chars skipped).
pub fn render(word: &str) -> Vec<String> {
    let glyphs: Vec<[&str; ROWS]> = sanitize(word).chars().filter_map(glyph).collect();
    let mut rows = vec![String::new(); ROWS];
    for (i, g) in glyphs.iter().enumerate() {
        for r in 0..ROWS {
            if i > 0 {
                rows[r].push_str(&" ".repeat(GAP));
            }
            rows[r].push_str(g[r]);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn zoko57_matches_the_original_logo() {
        let original = [
            "████  ████  █ █  ████     ████  ████",
            "  ██  █  █  ██   █  █     ██      ██",
            " ██   █  █  █ █  █  █       ██   ██ ",
            "████  ████  █ █  ████     ███    ██ ",
        ];
        assert_eq!(render("ZOKO 57"), original);
    }

    #[test]
    fn glyph_rows_have_equal_width() {
        for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 -_.!?+&".chars() {
            let g = glyph(c).unwrap();
            let w = g[0].width();
            assert!(g.iter().all(|r| r.width() == w), "glyph {c:?}");
        }
    }

    #[test]
    fn sanitize_limits() {
        assert_eq!(sanitize("hello world!!"), "HELLO WORL");
        assert_eq!(sanitize("a/b*c"), "ABC");
        assert_eq!(render("").len(), ROWS);
    }
}
