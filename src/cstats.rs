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
    pub models: Vec<(String, u32)>,     // "Opus 5.5", % of the last 7 days' tokens
    pub models_all: Vec<(String, u32)>, // same over all time
    pub prompts_all: u64,
    pub prompts_week: u64,
    pub agents_all: u64,
    pub active_week: u64, // seconds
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
    d.join("claude-stats-cache2.json")
}

/// "claude-opus-5-5" -> "Opus 5.5", "claude-3-5-sonnet-20241022" -> "Sonnet 3.5"
fn model_name(m: &str) -> Option<String> {
    let m = m.to_lowercase();
    let fam = ["opus", "sonnet", "haiku", "fable"].into_iter().find(|f| m.contains(f))?;
    let ver: Vec<&str> = m.split('-').filter(|t| !t.is_empty() && t.len() <= 2 && t.chars().all(|c| c.is_ascii_digit())).collect();
    let f = cap(fam);
    Some(if ver.is_empty() { f } else { format!("{f} {}", ver.join(".")) })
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
/// "2026-12-17T21:58:03.123Z" -> unix seconds
fn epoch(ts: &str) -> Option<i64> {
    let h = ts.get(11..13)?.parse::<i64>().ok()?;
    let m = ts.get(14..16)?.parse::<i64>().ok()?;
    let s = ts.get(17..19)?.parse::<i64>().ok()?;
    Some(day_num(ts)? * 86400 + h * 3600 + m * 60 + s)
}
fn has(line: &[u8], pat: &[u8]) -> bool {
    line.windows(pat.len()).any(|w| w == pat)
}
fn ts_of(line: &[u8]) -> Option<&str> {
    let pat = b"\"timestamp\":\"";
    let i = line.windows(pat.len()).position(|w| w == pat)? + pat.len();
    std::str::from_utf8(line.get(i..i + 19)?).ok()
}

/// per file, keyed by day: tokens per model ("day|Model"), prompts ("p|day"), agents ("a|day"), active seconds ("t|day")
fn scan_file(p: &Path) -> BTreeMap<String, u64> {
    let mut best: HashMap<String, (String, String, u64)> = HashMap::new(); // a message id repeats while streaming: last, largest usage wins
    let mut out: BTreeMap<String, u64> = BTreeMap::new();
    let mut agent_ids: std::collections::HashSet<String> = Default::default();
    let mut stamps: Vec<i64> = vec![];
    let Ok(data) = std::fs::read(p) else { return out };
    for line in data.split(|b| *b == b'\n') {
        let Some(ts) = ts_of(line) else { continue };
        if let Some(e) = epoch(ts) {
            stamps.push(e);
        }
        let day = &ts[0..10];
        if has(line, b"\"type\":\"user\"") && !has(line, b"tool_result") && !has(line, b"\"isMeta\":true") && !has(line, b"\"isSidechain\":true") {
            *out.entry(format!("p|{day}")).or_insert(0) += 1;
        }
        let usage = has(line, b"\"usage\"");
        let agent = has(line, b"\"tool_use\"") && (has(line, b"\"name\":\"Agent\"") || has(line, b"\"name\":\"Task\""));
        if !usage && !agent {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else { continue };
        let m = &v["message"];
        if agent {
            if let Some(c) = m["content"].as_array() {
                for b in c.iter().filter(|b| b["type"] == "tool_use" && (b["name"] == "Agent" || b["name"] == "Task")) {
                    if let Some(id) = b["id"].as_str() {
                        if agent_ids.insert(id.to_string()) {
                            *out.entry(format!("a|{day}")).or_insert(0) += 1;
                        }
                    }
                }
            }
        }
        let (Some(id), Some(model)) = (m["id"].as_str(), m["model"].as_str()) else { continue };
        let Some(name) = model_name(model) else { continue };
        let u = &m["usage"];
        let t: u64 = ["input_tokens", "output_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"].iter().map(|k| u[k].as_u64().unwrap_or(0)).sum();
        let e = best.entry(id.to_string()).or_insert((String::new(), String::new(), 0));
        if t >= e.2 {
            *e = (day.to_string(), name, t);
        }
    }
    for (day, name, t) in best.into_values() {
        *out.entry(format!("{day}|{name}")).or_insert(0) += t;
    }
    // active time: gaps under 5 minutes between consecutive events count as working time
    stamps.sort_unstable();
    for w in stamps.windows(2) {
        let g = w[1] - w[0];
        if g > 0 && g <= 300 {
            let day = w[0].div_euclid(86400);
            *out.entry(format!("t|{}", day_str(day))).or_insert(0) += g as u64;
        }
    }
    out
}

fn day_str(dn: i64) -> String {
    // inverse of day_num (civil from days)
    let z = dn + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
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
    let mut st = Stats::default();
    let (mut mw, mut ma): (HashMap<String, u64>, HashMap<String, u64>) = (HashMap::new(), HashMap::new());
    for c in fresh.values() {
        let Some(m) = c["d"].as_object() else { continue };
        for (k, t) in m {
            let t = t.as_u64().unwrap_or(0);
            let Some((a, b)) = k.split_once('|') else { continue };
            let (kind, day, model) = if a.len() == 1 && "pat".contains(a) { (a, b, "") } else { ("", a, b) };
            let Some(dn) = day_num(day) else { continue };
            let wk = today - dn < 7;
            match kind {
                "p" => { st.prompts_all += t; if wk { st.prompts_week += t; } }
                "a" => st.agents_all += t,
                "t" => { if wk { st.active_week += t; } }
                _ => {
                    st.all += t;
                    *ma.entry(model.to_string()).or_insert(0) += t;
                    if wk {
                        st.week += t;
                        *mw.entry(model.to_string()).or_insert(0) += t;
                    }
                    if dn == today { st.today += t; }
                }
            }
        }
    }
    st.models = share(mw, st.week);
    st.models_all = share(ma, st.all);
    *CUR.lock().unwrap() = Some(st);
}

/// the top two models by share, everything else as "Other"
fn share(m: HashMap<String, u64>, total: u64) -> Vec<(String, u32)> {
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    let mut out: Vec<(String, u32)> = vec![];
    let mut rest = 0;
    for (i, (n, t)) in v.into_iter().enumerate() {
        let pct = if total > 0 { (t * 100 / total) as u32 } else { 0 };
        if i < 2 && pct >= 1 { out.push((n, pct)); } else { rest += t; }
    }
    if total > 0 && rest * 100 / total >= 1 { out.push(("Other".into(), (rest * 100 / total) as u32)); }
    out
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

pub fn models_text(m: &[(String, u32)]) -> String {
    m.iter().map(|(f, p)| format!("{f} {p}%")).collect::<Vec<_>>().join(" · ")
}
pub fn hm(secs: u64) -> String {
    format!("{}h {}m", secs / 3600, secs % 3600 / 60)
}
fn n(x: u64) -> String {
    let s = x.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 { o.push(','); }
        o.push(c);
    }
    o
}

/// the stat lines to cycle through (empty until the first scan finishes)
pub fn lines() -> Vec<String> {
    let Some(s) = get() else { return vec![] };
    let mut v = vec![format!("{} tokens this week", fmt(s.week)), format!("{} tokens all time", fmt(s.all)), format!("{} tokens today", fmt(s.today))];
    if !s.models.is_empty() {
        v.push(models_text(&s.models));
    }
    v
}

/// The three two-line pages of the standalone card (all-time line, this-week line)
pub fn pages() -> Vec<(String, String)> {
    let Some(s) = get() else { return vec![] };
    vec![
        (format!("All time: {}", models_text(&s.models_all)), format!("This week: {}", models_text(&s.models))),
        (format!("All time: {} tokens · {} prompts · {} agents", fmt(s.all), n(s.prompts_all), n(s.agents_all)), format!("This week: {} prompts · {} active", n(s.prompts_week), hm(s.active_week))),
    ]
}

/// `first` plus the stats, one at a time, switching every 15 s (Discord rate-limits presence updates)
pub fn rotate(first: &str) -> String {
    let mut v = vec![first.to_string()];
    v.extend(lines());
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    v[(t / 15) as usize % v.len()].clone()
}
