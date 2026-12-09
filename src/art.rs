//! Art shown next to the logo: a built-in library (the original skull plus
//! 20 more in the same block style) and import of personal art from a text
//! file or an image. Everything is fitted to the skull's box so layouts
//! never break: at most `MAX_ROWS` × `MAX_COLS`, aspect ratio kept.
use unicode_width::UnicodeWidthStr;

/// The original skull, byte for byte.
pub const SKULL: &str = include_str!("logo.txt");
/// The rest of the library: "@id Name" headers followed by rows.
const LIBRARY: &str = include_str!("art.txt");
/// Hand-made 7-row versions of the pieces taller than 7 rows (compact size).
const COMPACT: &str = include_str!("art_compact.txt");

pub const MAX_ROWS: usize = 9;

/// Display size of the art: compact (default, close to the logo height)
/// or large (original). Set from the "art size" setting.
static COMPACT_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_compact(on: bool) {
    COMPACT_MODE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Apply the current art size to a piece.
pub fn sized(id: &str, rows: Vec<String>) -> Vec<String> {
    if COMPACT_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        compact(id, &rows)
    } else {
        rows
    }
}
/// Height of the compact size: close to the 5-row logo block (4 + shadow).
pub const COMPACT_ROWS: usize = 7;
/// Content width limit (plus the 2-column left indent the skull uses).
pub const MAX_COLS: usize = 16;
const INDENT: &str = "  ";

#[derive(Clone, Debug)]
pub struct Piece {
    pub id: String,
    pub name: String,
    pub rows: Vec<String>,
}

/// All built-in pieces, skull first.
pub fn library() -> Vec<Piece> {
    let mut out = vec![Piece {
        id: "skull".into(),
        name: "Skull".into(),
        rows: SKULL.lines().map(str::to_string).collect(),
    }];
    for l in LIBRARY.lines() {
        if let Some(h) = l.strip_prefix('@') {
            let (id, name) = h.split_once(' ').unwrap_or((h, h));
            out.push(Piece { id: id.into(), name: name.into(), rows: Vec::new() });
        } else if let Some(p) = out.last_mut() {
            p.rows.push(l.to_string());
        }
    }
    out
}

/// Rows for a library id ("none" or unknown → empty).
pub fn by_id(id: &str) -> Vec<String> {
    library().into_iter().find(|p| p.id == id).map(|p| p.rows).unwrap_or_default()
}

fn compact_library() -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    for l in COMPACT.lines() {
        if let Some(h) = l.strip_prefix('@') {
            let (id, name) = h.split_once(' ').unwrap_or((h, h));
            out.push(Piece { id: id.into(), name: name.into(), rows: Vec::new() });
        } else if let Some(p) = out.last_mut() {
            p.rows.push(l.to_string());
        }
    }
    out
}

/// Art at the compact size: the hand-made version if there is one,
/// otherwise the piece shrunk to `COMPACT_ROWS` (whole piece always kept).
pub fn compact(id: &str, rows: &[String]) -> Vec<String> {
    if let Some(p) = compact_library().into_iter().find(|p| p.id == id) {
        return p.rows;
    }
    shrink(rows, COMPACT_ROWS)
}

/// Shrink half-block art to at most `max_rows` rows keeping its proportions
/// (nearest-neighbour on the half-row pixel grid; text art is cut by rows).
pub fn shrink(rows: &[String], max_rows: usize) -> Vec<String> {
    if rows.len() <= max_rows {
        return rows.to_vec();
    }
    let blocky = rows.iter().all(|r| r.chars().all(|c| matches!(c, ' ' | '█' | '▀' | '▄')));
    let indent = rows.iter().filter(|r| !r.trim().is_empty()).map(|r| r.chars().take_while(|c| *c == ' ').count()).min().unwrap_or(0);
    let body: Vec<Vec<char>> = rows.iter().map(|r| r.chars().skip(indent).collect()).collect();
    let w = body.iter().map(|r| r.len()).max().unwrap_or(0);
    if !blocky {
        // text art: same nearest-neighbour idea on characters
        let k = rows.len() as f64 / max_rows as f64;
        let nw = ((w as f64) / k).round().max(1.0) as usize;
        return (0..max_rows)
            .map(|y| {
                let src = &body[(((y as f64) + 0.5) * k) as usize];
                let line: String = (0..nw).map(|x| *src.get((((x as f64) + 0.5) * k) as usize).unwrap_or(&' ')).collect();
                format!("{INDENT}{}", line.trim_end())
            })
            .collect();
    }
    // half-block grid: every row is two pixels (top, bottom)
    let mut px: Vec<Vec<bool>> = Vec::new();
    for r in &body {
        let top: Vec<bool> = (0..w).map(|x| matches!(r.get(x), Some('█') | Some('▀'))).collect();
        let bot: Vec<bool> = (0..w).map(|x| matches!(r.get(x), Some('█') | Some('▄'))).collect();
        px.push(top);
        px.push(bot);
    }
    let (h, nh) = (px.len(), max_rows * 2);
    let k = h as f64 / nh as f64;
    let nw = ((w as f64) / k).round().max(1.0) as usize;
    let at = |y: usize, x: usize| px[((((y as f64) + 0.5) * k) as usize).min(h - 1)][((((x as f64) + 0.5) * k) as usize).min(w.saturating_sub(1))];
    (0..max_rows)
        .map(|row| {
            let line: String = (0..nw)
                .map(|x| match (at(2 * row, x), at(2 * row + 1, x)) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    _ => ' ',
                })
                .collect();
            format!("{INDENT}{}", line.trim_end())
        })
        .collect()
}

/// Strip blank edges and common indent, expand tabs.
fn tidy(text: &str) -> Vec<Vec<char>> {
    let mut rows: Vec<String> = text
        .replace('\t', "    ")
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect();
    while rows.first().is_some_and(|r| r.is_empty()) {
        rows.remove(0);
    }
    while rows.last().is_some_and(|r| r.is_empty()) {
        rows.pop();
    }
    let indent = rows
        .iter()
        .filter(|r| !r.is_empty())
        .map(|r| r.chars().take_while(|c| *c == ' ').count())
        .min()
        .unwrap_or(0);
    rows.iter().map(|r| r.chars().skip(indent).collect()).collect()
}

/// Personal art from text: if bigger than the box, shrink by one factor on
/// both axes (nearest neighbour) so the proportions stay the same.
pub fn fit_text(text: &str) -> Result<Vec<String>, String> {
    let rows = tidy(text);
    if rows.is_empty() {
        return Err("the file has no art in it".into());
    }
    let h = rows.len();
    let w = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let k = (h as f64 / MAX_ROWS as f64).max(w as f64 / MAX_COLS as f64).max(1.0);
    let (nh, nw) = (((h as f64) / k).round().max(1.0) as usize, ((w as f64) / k).round().max(1.0) as usize);
    let mut out = Vec::new();
    for y in 0..nh.min(MAX_ROWS) {
        let sy = ((y as f64 + 0.5) * k) as usize;
        let src = &rows[sy.min(h - 1)];
        let line: String = (0..nw.min(MAX_COLS))
            .map(|x| *src.get(((x as f64 + 0.5) * k) as usize).unwrap_or(&' '))
            .collect();
        out.push(format!("{INDENT}{}", line.trim_end()));
    }
    Ok(out)
}

/// Personal art from an image (png, jpg, gif, webp, bmp): find the shape
/// (transparency, or difference from the corner colour), scale it into the
/// box keeping its aspect, and draw it with half blocks (▀ ▄ █).
pub fn fit_image(path: &std::path::Path) -> Result<Vec<String>, String> {
    // cap size and memory so a huge (or hostile) file can't eat all RAM
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 << 20);
    let mut reader = image::ImageReader::open(path).map_err(|e| format!("cannot read image: {e}"))?;
    reader.limits(limits);
    let img = reader.decode().map_err(|e| format!("cannot read image: {e}"))?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("empty image".into());
    }
    // shape mask: alpha if the image uses it, else distance from background
    let has_alpha = img.pixels().any(|p| p[3] < 200);
    let corners = [img.get_pixel(0, 0), img.get_pixel(w - 1, 0), img.get_pixel(0, h - 1), img.get_pixel(w - 1, h - 1)];
    let bg: [f64; 3] = [0, 1, 2].map(|i| corners.iter().map(|p| p[i] as f64).sum::<f64>() / 4.0);
    let fg = |p: &image::Rgba<u8>| -> f64 {
        if has_alpha {
            p[3] as f64 / 255.0
        } else {
            let d = ((p[0] as f64 - bg[0]).powi(2) + (p[1] as f64 - bg[1]).powi(2) + (p[2] as f64 - bg[2]).powi(2)).sqrt();
            if d > 60.0 { 1.0 } else { 0.0 }
        }
    };
    // target in "pixels": 1 column × 2 half-rows per cell → square pixels
    let max_px_h = (MAX_ROWS * 2) as f64;
    let max_px_w = MAX_COLS as f64;
    let k = (w as f64 / max_px_w).max(h as f64 / max_px_h);
    let (tw, th) = (((w as f64) / k).round().max(1.0) as u32, ((h as f64) / k).round().max(1.0) as u32);
    // area-average the mask into each target pixel
    let mut grid = vec![vec![false; tw as usize]; th as usize];
    for (ty, row) in grid.iter_mut().enumerate() {
        for (tx, cell) in row.iter_mut().enumerate() {
            let (x0, x1) = ((tx as f64 * k) as u32, (((tx + 1) as f64 * k) as u32).clamp(1, w));
            let (y0, y1) = ((ty as f64 * k) as u32, (((ty + 1) as f64 * k) as u32).clamp(1, h));
            let (mut sum, mut n) = (0.0, 0.0);
            for y in y0.min(h - 1)..y1.max(y0 + 1).min(h) {
                for x in x0.min(w - 1)..x1.max(x0 + 1).min(w) {
                    sum += fg(img.get_pixel(x, y));
                    n += 1.0;
                }
            }
            *cell = n > 0.0 && sum / n >= 0.5;
        }
    }
    let mut out = Vec::new();
    for pair in grid.chunks(2) {
        let top = &pair[0];
        let bot = pair.get(1);
        let line: String = (0..tw as usize)
            .map(|x| match (top[x], bot.is_some_and(|b| b[x])) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                _ => ' ',
            })
            .collect();
        out.push(line);
    }
    let text = out.join("\n");
    if text.trim().is_empty() {
        return Err("could not find a shape in the image (try one with a plain or transparent background)".into());
    }
    fit_text(&text)
}

/// Import from a path: images by extension, anything else as text.
pub fn import(path: &str) -> Result<Vec<String>, String> {
    let p = expand(path);
    if !p.is_file() {
        return Err(format!("no such file: {}", p.display()));
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ["png", "jpg", "jpeg", "gif", "webp", "bmp"].contains(&ext.as_str()) {
        fit_image(&p)
    } else {
        // read at most 1 MiB: art is small, a huge file is a mistake
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(&p)
            .and_then(|f| f.take(1 << 20).read_to_end(&mut bytes))
            .map_err(|e| format!("cannot read: {e}"))?;
        let text = match std::str::from_utf8(&bytes) {
            Ok(t) => t,
            // the cut itself split a character: keep the whole characters before it
            Err(e) if e.error_len().is_none() => {
                std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or("")
            }
            Err(e) => return Err(format!("cannot read: {e}")),
        };
        fit_text(text)
    }
}

/// "~/x" → home/x.
pub fn expand(path: &str) -> std::path::PathBuf {
    let path = path.trim();
    match path.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
        None => std::path::PathBuf::from(path),
    }
}

/// Display width of a piece.
pub fn width(rows: &[String]) -> usize {
    rows.iter().map(|r| r.width()).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_has_21_pieces_that_fit() {
        let lib = library();
        assert_eq!(lib.len(), 21);
        assert_eq!(lib[0].rows, SKULL.lines().collect::<Vec<_>>());
        let mut ids = std::collections::HashSet::new();
        for p in &lib {
            assert!(ids.insert(p.id.clone()), "duplicate id {}", p.id);
            assert!(!p.rows.is_empty() && p.rows.len() <= MAX_ROWS, "{} rows", p.id);
            assert!(width(&p.rows) <= MAX_COLS + INDENT.len(), "{} too wide", p.id);
        }
    }

    #[test]
    fn compact_pieces_fit_and_keep_ids() {
        let big = library();
        for p in compact_library() {
            assert!(big.iter().any(|b| b.id == p.id), "unknown id {}", p.id);
            assert!(p.rows.len() <= COMPACT_ROWS, "{} has {} rows", p.id, p.rows.len());
        }
        for p in &big {
            let c = compact(&p.id, &p.rows);
            assert!(!c.is_empty() && c.len() <= COMPACT_ROWS, "{}", p.id);
            assert!(width(&c) <= MAX_COLS + INDENT.len(), "{} too wide", p.id);
        }
        // small pieces are untouched
        let heart = by_id("heart");
        assert_eq!(compact("heart", &heart), heart);
    }

    #[test]
    fn shrink_keeps_proportions() {
        let rows: Vec<String> = vec!["  ████████".into(); 9];
        let s = shrink(&rows, 7);
        assert_eq!(s.len(), 7);
        let w = s[0].trim().chars().count();
        assert!((6..=7).contains(&w), "width {w}");
    }

    #[test]
    fn text_is_shrunk_keeping_ratio() {
        // 36 × 18 box of '#' → shrinks by 2.25 → 16 × 8
        let big = vec!["#".repeat(36); 18].join("\n");
        let out = fit_text(&big).unwrap();
        assert_eq!(out.len(), 8);
        assert_eq!(out[0].trim().len(), 16);
        // small art is kept as is (just indented)
        assert_eq!(fit_text("  /\\\n /  \\\n").unwrap(), vec!["   /\\", "  /  \\"]);
        assert!(fit_text("\n\n").is_err());
    }

    #[test]
    fn image_becomes_half_blocks() {
        // white 40×40 image with a black 20×20 square in the middle
        let mut img = image::RgbaImage::from_pixel(40, 40, image::Rgba([255, 255, 255, 255]));
        for y in 10..30 {
            for x in 10..30 {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        let p = std::env::temp_dir().join(format!("lairz-art-{}.png", std::process::id()));
        img.save(&p).unwrap();
        let out = fit_image(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        assert!(out.len() <= MAX_ROWS);
        assert!(out.iter().any(|r| r.contains('█')));
        assert!(width(&out) <= MAX_COLS + 2);
    }

    #[test]
    fn big_text_cut_inside_a_multibyte_char_still_imports() {
        // 1 MiB cut lands between the two bytes of "é" (C3 A9)
        let dir = crate::paths::use_test_root("art-big");
        let p = dir.join("big.txt");
        let mut bytes = Vec::new();
        for i in 0..((1 << 20) - 1) {
            bytes.push(if i % 80 == 79 { b'\n' } else { b'a' });
        }
        bytes.extend_from_slice("é".as_bytes());
        bytes.extend_from_slice(b"\nmore\n");
        std::fs::write(&p, &bytes).unwrap();
        let rows = import(p.to_str().unwrap()).expect("big text imports");
        assert!(!rows.is_empty());
    }
}
