//! Token usage history: one JSON line per answer, one file per month
//! (`<data>/usage/YYYY-MM.jsonl`, UTC), kept forever. Counts come from the
//! server (`usage` in the last stream chunk); if a server sends none they
//! are estimated (~4 chars per token) and flagged `est`.
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    /// unix seconds
    pub ts: u64,
    pub profile: String,
    pub model: String,
    pub prompt: u64,
    pub completion: u64,
    #[serde(default)]
    pub est: bool,
    /// generation speed of that answer (tokens/s, 0 = unknown)
    #[serde(default)]
    pub tps: f64,
    /// the server's context window (tokens, 0 = unknown)
    #[serde(default)]
    pub ctx: u64,
    /// prompt processing speed of that answer (tokens/s, 0 = unknown)
    #[serde(default)]
    pub pp: f64,
}

impl Entry {
    pub fn total(&self) -> u64 {
        self.prompt + self.completion
    }
}

/// (year, month, day, hour, minute, second) in UTC for unix seconds
/// (civil-from-days, H. Hinnant).
pub fn civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d, (rem / 3600) as u32, (rem % 3600 / 60) as u32, (rem % 60) as u32)
}

/// Days since 1970-01-01 for a civil date (H. Hinnant).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Parse "YYYY-MM".
pub fn ym(month: &str) -> (i64, u32) {
    month
        .split_once('-')
        .and_then(|(y, m)| Some((y.parse().ok()?, m.parse().ok()?)))
        .unwrap_or((1970, 1))
}

/// Weekday of a date, Monday = 0 … Sunday = 6.
pub fn weekday(month: &str, day: u32) -> u32 {
    let (y, m) = ym(month);
    ((days_from_civil(y, m, day) + 3).rem_euclid(7)) as u32
}

/// Month next to `month` (dir = -1 / +1).
pub fn step_month(month: &str, dir: i32) -> String {
    let (y, m) = ym(month);
    let idx = y * 12 + (m as i64 - 1) + dir as i64;
    format!("{:04}-{:02}", idx.div_euclid(12), idx.rem_euclid(12) + 1)
}

pub const MONTH_NAMES: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// "November 2026".
pub fn month_title(month: &str) -> String {
    let (y, m) = ym(month);
    format!("{} {y}", MONTH_NAMES[(m as usize).clamp(1, 12) - 1])
}

/// Total tokens of a year, over all its month files.
pub fn year_total(year: i64) -> u64 {
    (1..=12).map(|m| load(&format!("{year:04}-{m:02}")).iter().map(|e| e.total()).sum::<u64>()).sum()
}

/// Entries of one day (optionally one model).
pub fn on_day<'a>(entries: &'a [Entry], day: u32, model: Option<&str>) -> Vec<&'a Entry> {
    entries.iter().filter(|e| day_of(e.ts) == day && model.is_none_or(|m| e.model == m)).collect()
}

/// Heat level 0..=4 of a value against the month's busiest day.
pub fn level(v: u64, max: u64) -> usize {
    if v == 0 || max == 0 {
        0
    } else {
        (1 + (v * 4 - 1) / max).min(4) as usize
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// "YYYY-MM" of a timestamp.
pub fn month_of(ts: u64) -> String {
    let (y, m, ..) = civil(ts as i64);
    format!("{y:04}-{m:02}")
}

pub fn day_of(ts: u64) -> u32 {
    civil(ts as i64).2
}

pub fn days_in(month: &str) -> u32 {
    let (y, m) = month.split_once('-').map(|(y, m)| (y.parse::<i64>().unwrap_or(1970), m.parse::<u32>().unwrap_or(1))).unwrap_or((1970, 1));
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

pub fn dir() -> PathBuf {
    crate::paths::data_dir().join("usage")
}

fn file(month: &str) -> PathBuf {
    dir().join(format!("{month}.jsonl"))
}

/// Append one answer to its month's file.
pub fn record(e: &Entry) -> Result<(), String> {
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let line = serde_json::to_string(e).map_err(|e| e.to_string())?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file(&month_of(e.ts))).map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

/// All entries of a month (bad lines are skipped, never fatal).
pub fn load(month: &str) -> Vec<Entry> {
    std::fs::read_to_string(file(month))
        .map(|s| s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

/// Months that have a history file, oldest first; always includes `current`.
pub fn months(current: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir())
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_str()?.strip_suffix(".jsonl").map(str::to_string))
                .filter(|m| m.len() == 7 && m.as_bytes()[4] == b'-')
                .collect()
        })
        .unwrap_or_default();
    if !v.iter().any(|m| m == current) {
        v.push(current.to_string());
    }
    v.sort();
    v
}

/// Per-model totals for a month: (model, requests, prompt, completion, any estimated).
pub fn by_model(entries: &[Entry]) -> Vec<(String, u64, u64, u64, bool)> {
    let mut out: Vec<(String, u64, u64, u64, bool)> = Vec::new();
    for e in entries {
        match out.iter_mut().find(|r| r.0 == e.model) {
            Some(r) => {
                r.1 += 1;
                r.2 += e.prompt;
                r.3 += e.completion;
                r.4 |= e.est;
            }
            None => out.push((e.model.clone(), 1, e.prompt, e.completion, e.est)),
        }
    }
    out.sort_by(|a, b| (b.2 + b.3).cmp(&(a.2 + a.3)));
    out
}

/// Speed of a model over answers that have it: tokens / total time, so a
/// long answer counts for its length (not a plain mean of per-answer rates).
fn weighted_rate(pairs: impl Iterator<Item = (u64, f64)>) -> f64 {
    let (mut tok, mut secs) = (0.0, 0.0);
    for (n, rate) in pairs.filter(|(n, r)| *n > 0 && *r > 0.0) {
        tok += n as f64;
        secs += n as f64 / rate;
    }
    if secs > 0.0 { tok / secs } else { 0.0 }
}

/// Per model: (generation tokens/s, prompt tokens/s, largest context used
/// = prompt + completion, context window). Zeros when unknown.
pub fn speed_ctx(entries: &[Entry], model: &str) -> (f64, f64, u64, u64) {
    let es: Vec<&Entry> = entries.iter().filter(|e| e.model == model).collect();
    let gen = weighted_rate(es.iter().map(|e| (e.completion, e.tps)));
    let pp = weighted_rate(es.iter().map(|e| (e.prompt, e.pp)));
    let used = es.iter().filter(|e| !e.est).map(|e| e.total()).max().unwrap_or(0);
    let ctx = es.iter().map(|e| e.ctx).max().unwrap_or(0);
    (gen, pp, used, ctx)
}

/// Month numbers from the daily totals: (days used, average per used day,
/// busiest day and its tokens).
pub fn month_summary(daily: &[u64]) -> (usize, u64, Option<(u32, u64)>) {
    let used: Vec<u64> = daily.iter().copied().filter(|v| *v > 0).collect();
    let avg = if used.is_empty() { 0 } else { used.iter().sum::<u64>() / used.len() as u64 };
    let busiest = daily.iter().enumerate().filter(|(_, v)| **v > 0).max_by_key(|(_, v)| **v).map(|(i, v)| (i as u32 + 1, *v));
    (used.len(), avg, busiest)
}

/// Total tokens per day (index 0 = day 1), optionally for one model.
pub fn daily(entries: &[Entry], month: &str, model: Option<&str>) -> Vec<u64> {
    let mut v = vec![0u64; days_in(month) as usize];
    for e in entries.iter().filter(|e| model.is_none_or(|m| e.model == m)) {
        let d = day_of(e.ts) as usize;
        if d >= 1 && d <= v.len() {
            v[d - 1] += e.total();
        }
    }
    v
}

/// 1234 → "1.2k", 1_250_000 → "1.25M".
pub fn short(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}

/// Round a chart maximum up to a tidy number (1, 2, 5 × 10ⁿ).
pub fn nice_max(v: u64) -> u64 {
    if v == 0 {
        return 10;
    }
    let mut p = 1u64;
    while p * 10 <= v {
        p *= 10;
    }
    for k in [1, 2, 5, 10] {
        if k * p >= v {
            return k * p;
        }
    }
    10 * p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_are_weighted_and_summary() {
        let mut a = e(1, "m", 1000, 100);
        a.tps = 10.0; // 10 s
        a.pp = 500.0; // 2 s
        let mut b = e(2, "m", 0, 900);
        b.tps = 90.0; // 10 s
        let (gen, pp, used, _) = speed_ctx(&[a, b], "m");
        assert!((gen - 50.0).abs() < 1e-9, "{gen}"); // 1000 tokens in 20 s
        assert!((pp - 500.0).abs() < 1e-9);
        assert_eq!(used, 1100);
        assert_eq!(month_summary(&[0, 300, 0, 100]), (2, 200, Some((2, 300))));
        assert_eq!(month_summary(&[0, 0]), (0, 0, None));
    }

    fn e(ts: u64, model: &str, p: u64, c: u64) -> Entry {
        Entry { ts, profile: "x".into(), model: model.into(), prompt: p, completion: c, est: false, tps: 0.0, ctx: 0, pp: 0.0 }
    }

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        // 1795564800 = 2026-11-25 00:00:00 UTC
        assert_eq!(civil(1795564800 + 16 * 3600 + 5), (2026, 11, 25, 16, 0, 5));
        assert_eq!(month_of(1795564800), "2026-11");
        assert_eq!(days_in("2026-02"), 28);
        assert_eq!(days_in("2028-02"), 29);
        assert_eq!(days_in("2026-11"), 30);
    }

    #[test]
    fn record_load_and_aggregate() {
        crate::paths::use_test_root("usage");
        let base = 1795564800; // 2026-11-25 00:00 UTC
        record(&e(base, "A", 10, 5)).unwrap();
        record(&e(base + 3600, "B", 100, 50)).unwrap();
        record(&e(base - 86400, "A", 1, 1)).unwrap(); // 24th
        record(&e(base + 40 * 86400, "A", 7, 7)).unwrap(); // next month
        let nov = load("2026-11");
        assert_eq!(nov.len(), 3);
        assert_eq!(months("2026-11"), vec!["2026-11".to_string(), "2027-01".to_string()]);
        assert_eq!(months("2026-12"), vec!["2026-11".to_string(), "2026-12".to_string(), "2027-01".to_string()]);
        let bm = by_model(&nov);
        assert_eq!(bm[0], ("B".into(), 1, 100, 50, false));
        assert_eq!(bm[1], ("A".into(), 2, 11, 6, false));
        let d = daily(&nov, "2026-11", None);
        assert_eq!((d.len(), d[23], d[24]), (30, 2, 165));
        assert_eq!(daily(&nov, "2026-11", Some("A"))[24], 15);
    }

    #[test]
    fn calendar_math() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 11, 25), 1795564800 / 86400);
        assert_eq!(weekday("2026-11", 25), 2); // Wednesday
        assert_eq!(weekday("2026-11", 1), 6); // Sunday
        assert_eq!(step_month("2026-12", 1), "2027-01");
        assert_eq!(step_month("2026-01", -1), "2025-12");
        assert_eq!(month_title("2026-11"), "November 2026");
        assert_eq!((level(0, 10), level(1, 10), level(5, 10), level(10, 10)), (0, 1, 2, 4));
    }

    #[test]
    fn formatting() {
        assert_eq!(short(999), "999");
        assert_eq!(short(1234), "1.2k");
        assert_eq!(short(1_250_000), "1.25M");
        assert_eq!(nice_max(0), 10);
        assert_eq!(nice_max(7), 10);
        assert_eq!(nice_max(130), 200);
        assert_eq!(nice_max(4500), 5000);
        assert_eq!(nice_max(5000), 5000);
    }
}
