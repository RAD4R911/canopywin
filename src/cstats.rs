// Claude Code usage stats from ~/.claude/projects/**/*.jsonl: tokens this week / today / all time and model mix.
// Std + serde_json only, so the standalone ClawdRPC.exe can share it. Per-file results are cached on disk
// (keyed by size+mtime) so only changed transcripts are re-read.
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Default)]
pub struct Stats {
    pub week: u64,
    pub today: u64,
    pub all: u64,
    pub models: Vec<(String, u32)>, // family, % of the last 7 days' tokens
}

static CUR: Mutex<Option<Stats>> = Mutex::new(None);

pub fn get() -> Option<Stats> {
    CUR.lock().unwrap().clone()
}

fn claude_dir() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into())).join(".claude")
}
fn cache_path() -> PathBuf {
    let d = PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("CanopyWin");
    let _ = std::fs::create_dir_all(&d);
    d.join("claude-stats-cache.json")
}

fn family(m: &str) -> Option<&'static str> {
    let m = m.to_lowercase();
    ["opus", "sonnet", "haiku", "fable"].into_iter().find(|f| m.contains(f))
}

/// "YYYY-MM-DD" -> days since 1970-01-01
fn day_num(s: &str) -> Option<i64> {
    let (y, m, d) = (s.get(0..4)?.parse::<i64>().ok()?, s.get(5..7)?.parse::<i64>().ok()?, s.get(8..10)?.parse::<i64>().ok()?);
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

/// per file: "day|family" -> tokens (a message id repeats while streaming; the last, largest usage wins)
fn scan_file(p: &Path) -> BTreeMap<String, u64> {
    let mut best: HashMap<String, (String, String, u64)> = HashMap::new();
    let Ok(data) = std::fs::read(p) else { return BTreeMap::new() };
    for line in data.split(|b| *b == b'\n') {
        if !line.windows(7).any(|w| w == b"\"usage\"") {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else { continue };
        let m = &v["message"];
        let (Some(id), Some(model), Some(ts)) = (m["id"].as_str(), m["model"].as_str(), v["timestamp"].as_str()) else { continue };
        let Some(fam) = family(model) else { continue };
        let u = &m["usage"];
        let t: u64 = ["input_tokens", "output_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"]
            .iter()
            .map(|k| u[k].as_u64().unwrap_or(0))
            .sum();
        let e = best.entry(id.to_string()).or_insert((String::new(), String::new(), 0));
        if t >= e.2 {
            *e = (ts.get(0..10).unwrap_or("").to_string(), fam.to_string(), t);
        }
    }
    let mut out = BTreeMap::new();
    for (day, fam, t) in best.into_values() {
        *out.entry(format!("{day}|{fam}")).or_insert(0u64) += t;
    }
    out
}

fn walk(d: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            out.push(p);
        }
    }
}

pub fn refresh() {
    let cp = cache_path();
    let mut cache: HashMap<String, Value> = std::fs::read(&cp).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut files = vec![];
    walk(&claude_dir().join("projects"), &mut files);
    let mut fresh: HashMap<String, Value> = HashMap::new();
    for f in files {
        let Ok(md) = std::fs::metadata(&f) else { continue };
        let sig = format!("{}:{}", md.len(), md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0));
        let key = f.to_string_lossy().to_string();
        match cache.remove(&key) {
            Some(c) if c["sig"] == sig => {
                fresh.insert(key, c);
            }
            _ => {
                fresh.insert(key, json!({ "sig": sig, "d": scan_file(&f) }));
            }
        }
    }
    let _ = std::fs::write(&cp, serde_json::to_vec(&fresh).unwrap_or_default());

    let today = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0) as i64;
    let (mut s, mut fam): (Stats, HashMap<String, u64>) = (Stats::default(), HashMap::new());
    for c in fresh.values() {
        let Some(m) = c["d"].as_object() else { continue };
        for (k, t) in m {
            let t = t.as_u64().unwrap_or(0);
            let Some((day, f)) = k.split_once('|') else { continue };
            let Some(dn) = day_num(day) else { continue };
            s.all += t;
            if today - dn < 7 {
                s.week += t;
                *fam.entry(f.to_string()).or_insert(0) += t;
            }
            if dn == today {
                s.today += t;
            }
        }
    }
    let mut v: Vec<_> = fam.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    s.models = v.into_iter().filter(|(_, t)| s.week > 0 && *t * 100 / s.week >= 1).map(|(f, t)| (cap(&f), (t * 100 / s.week) as u32)).collect();
    *CUR.lock().unwrap() = Some(s);
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// background refresh, first pass at once then every 2 minutes
pub fn start() {
    std::thread::spawn(|| loop {
        refresh();
        std::thread::sleep(Duration::from_secs(120));
    });
}

pub fn fmt(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.0}K", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.2}B", n as f64 / 1e9),
    }
}

/// the stat lines to cycle through (empty until the first scan finishes)
pub fn lines() -> Vec<String> {
    let Some(s) = get() else { return vec![] };
    let mut v = vec![format!("{} tokens this week", fmt(s.week)), format!("{} tokens all time", fmt(s.all)), format!("{} tokens today", fmt(s.today))];
    if !s.models.is_empty() {
        v.push(s.models.iter().take(3).map(|(f, p)| format!("{f} {p}%")).collect::<Vec<_>>().join(" · "));
    }
    v
}

/// `first` plus the stats, one at a time, switching every 15 s (Discord rate-limits presence updates)
pub fn rotate(first: &str) -> String {
    let mut v = vec![first.to_string()];
    v.extend(lines());
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    v[(t / 15) as usize % v.len()].clone()
}
