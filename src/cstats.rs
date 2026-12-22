// Claude Code (~/.claude/projects) and Codex (~/.codex/sessions) usage: tokens this week / today / all time, model mix.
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
    pub models: HashMap<String, u64>,     // "Opus 5.5" -> tokens, last 7 days
    pub models_all: HashMap<String, u64>, // same over all time
    pub prompts_all: u64,
    pub prompts_week: u64,
    pub agents_all: u64,
    pub active_week: u64, // seconds
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Src {
    Claude,
    Codex,
}

static CUR: Mutex<[Option<Stats>; 2]> = Mutex::new([None, None]);

/// None until the first scan is done
pub fn get(src: Src) -> Option<Stats> {
    CUR.lock().unwrap()[src as usize].clone()
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into()))
}
pub fn codex_dir() -> PathBuf {
    std::env::var("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|_| home().join(".codex"))
}
fn cache_path(src: Src) -> PathBuf {
    let d = PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("CanopyWin");
    let _ = std::fs::create_dir_all(&d);
    d.join(if src == Src::Claude { "claude-stats-cache2.json" } else { "codex-stats-cache.json" })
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
    active_time(stamps, &mut out);
    out
}

/// active time: gaps under 5 minutes between consecutive events count as working time
fn active_time(mut stamps: Vec<i64>, out: &mut BTreeMap<String, u64>) {
    stamps.sort_unstable();
    for w in stamps.windows(2) {
        let g = w[1] - w[0];
        if g > 0 && g <= 300 {
            let day = w[0].div_euclid(86400);
            *out.entry(format!("t|{}", day_str(day))).or_insert(0) += g as u64;
        }
    }
}

/// "gpt-6.3-astra" -> "GPT-6.3 Astra", "codex-auto-review" -> "Codex Auto Review"
fn gpt_name(m: &str) -> String {
    let mut w = m.split('-').filter(|x| !x.is_empty());
    let Some(first) = w.next() else { return "Unknown".into() };
    let mut out = if first.eq_ignore_ascii_case("gpt") { format!("GPT-{}", w.next().map(cap).unwrap_or_default()) } else { cap(first) };
    for x in w {
        out += &format!(" {}", cap(x));
    }
    out
}

/// a Codex rollout, same keys as scan_file. Its token_count events carry a running total, so the differences are summed.
// shortcut: a forked thread replays its parent's events and counts them twice; dedupe by thread id if forks get common
fn scan_codex(data: &[u8]) -> BTreeMap<String, u64> {
    let mut out: BTreeMap<String, u64> = BTreeMap::new();
    let (mut stamps, mut model, mut prev, mut sub) = (vec![], "Unknown".to_string(), 0u64, false);
    let mut prompts: (BTreeMap<String, u64>, BTreeMap<String, u64>) = Default::default();
    for line in data.split(|b| *b == b'\n') {
        let Some(ts) = ts_of(line) else { continue };
        stamps.extend(epoch(ts));
        let day = &ts[0..10];
        if ![&b"\"token_count\""[..], b"\"turn_context\"", b"\"user_message\"", b"\"UserMessage\"", b"\"session_meta\""].iter().any(|p| has(line, p)) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else { continue };
        let pl = &v["payload"];
        match (v["type"].as_str().unwrap_or(""), pl["type"].as_str().unwrap_or("")) {
            ("session_meta", _) if !sub && !pl["source"]["subagent"].is_null() => {
                sub = true;
                *out.entry(format!("a|{day}")).or_insert(0) += 1;
            }
            ("turn_context", _) => {
                if let Some(m) = pl["model"].as_str() {
                    model = gpt_name(m);
                }
            }
            // what a subagent is told comes from its parent, not from you
            // (older versions log "user_message", newer ones a completed UserMessage item)
            ("event_msg", "user_message") if !sub => *prompts.0.entry(day.to_string()).or_insert(0) += 1,
            ("event_msg", "item_completed") if !sub && pl["item"]["type"] == "UserMessage" => *prompts.1.entry(day.to_string()).or_insert(0) += 1,
            ("event_msg", "token_count") => {
                let Some(t) = pl["info"]["total_token_usage"]["total_tokens"].as_u64() else { continue };
                let add = if t >= prev { t - prev } else { t }; // a smaller total means the counter restarted
                prev = t;
                if add > 0 {
                    *out.entry(format!("{day}|{model}")).or_insert(0) += add;
                }
            }
            _ => {}
        }
    }
    // a log that has both forms has each prompt twice
    let prompts = if prompts.1.is_empty() { prompts.0 } else { prompts.1 };
    out.extend(prompts.into_iter().map(|(d, n)| (format!("p|{d}"), n)));
    active_time(stamps, &mut out);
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

pub fn walk(d: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.to_string_lossy().ends_with(".jsonl") || p.to_string_lossy().ends_with(".jsonl.zst") {
            out.push(p);
        }
    }
}

pub fn refresh(src: Src) {
    let cp = cache_path(src);
    let mut cache: HashMap<String, Value> = std::fs::read(&cp).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut files = vec![];
    match src {
        Src::Claude => walk(&home().join(".claude").join("projects"), &mut files),
        Src::Codex => {
            walk(&codex_dir().join("sessions"), &mut files);
            walk(&codex_dir().join("archived_sessions"), &mut files);
        }
    }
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
                fresh.insert(key, json!({ "sig": sig, "d": match src {
                    Src::Claude => scan_file(&f),
                    Src::Codex => {
                        let b = std::fs::read(&f).unwrap_or_default();
                        if f.extension().is_some_and(|x| x == "zst") { scan_codex(crate::util::decode(&b).as_bytes()) } else { scan_codex(&b) }
                    }
                } }));
            }
        }
    }
    let _ = std::fs::write(&cp, serde_json::to_vec(&fresh).unwrap_or_default());

    let today = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0) as i64;
    let mut st = Stats::default();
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
                    *st.models_all.entry(model.to_string()).or_insert(0) += t;
                    if wk {
                        st.week += t;
                        *st.models.entry(model.to_string()).or_insert(0) += t;
                    }
                    if dn == today { st.today += t; }
                }
            }
        }
    }
    CUR.lock().unwrap()[src as usize] = Some(st);
}

/// the top two models by share, everything else as "Other"
fn share(m: &HashMap<String, u64>) -> Vec<(String, u32)> {
    let total: u64 = m.values().sum();
    let mut v: Vec<(String, u64)> = m.iter().map(|(k, t)| (k.clone(), *t)).collect();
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
        refresh(Src::Codex); // the small one first
        refresh(Src::Claude);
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

pub fn models_text(m: &HashMap<String, u64>) -> String {
    share(m).iter().map(|(f, p)| format!("{f} {p}%")).collect::<Vec<_>>().join(" · ")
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

/// both providers added up
pub fn merged(a: &Stats, b: &Stats) -> Stats {
    let mut s = a.clone();
    s.week += b.week;
    s.today += b.today;
    s.all += b.all;
    s.prompts_all += b.prompts_all;
    s.prompts_week += b.prompts_week;
    s.agents_all += b.agents_all;
    s.active_week += b.active_week;
    s
}

/// "All time: 3.8B tokens · 1,785 prompts · 17 agents" / "This week: 317 prompts · 18h 12m active"
pub fn totals(s: &Stats) -> (String, String) {
    (
        format!("All time: {} tokens · {} prompts · {} agents", fmt(s.all), n(s.prompts_all), n(s.agents_all)),
        format!("This week: {} prompts · {} active", n(s.prompts_week), hm(s.active_week)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codex_rollout() {
        let l = |t: &str, ty: &str, p: &str| format!("{{\"timestamp\":\"2026-12-22T10:{t}.000Z\",\"type\":\"{ty}\",\"payload\":{p}}}\n");
        let tok = |n: u64| format!("{{\"type\":\"token_count\",\"info\":{{\"total_token_usage\":{{\"total_tokens\":{n}}}}}}}");
        let log = l("00:00", "session_meta", "{\"source\":\"vscode\"}")
            + &l("00:10", "turn_context", "{\"model\":\"gpt-6.3-astra\"}")
            + &l("00:10", "event_msg", "{\"type\":\"user_message\",\"message\":\"hi\"}")
            + &l("00:20", "event_msg", "{\"type\":\"token_count\",\"info\":null}")
            + &l("00:30", "event_msg", &tok(100))
            + &l("00:30", "event_msg", &tok(100)) // repeated by rate-limit updates
            + &l("01:00", "event_msg", &tok(250))
            + &l("30:00", "turn_context", "{\"model\":\"gpt-6.2-sol\"}")
            + &l("30:00", "event_msg", &tok(40)); // counter restarted
        let r = scan_codex(log.as_bytes());
        assert_eq!(r["2026-12-22|GPT-6.3 Astra"], 250);
        assert_eq!(r["2026-12-22|GPT-6.2 Sol"], 40);
        assert_eq!(r["p|2026-12-22"], 1);
        assert_eq!(r["t|2026-12-22"], 60);
        assert!(!r.contains_key("a|2026-12-22"));
        let item = l("00:05", "event_msg", "{\"type\":\"item_completed\",\"item\":{\"type\":\"UserMessage\"}}");
        assert_eq!(scan_codex((log.clone() + &item).as_bytes())["p|2026-12-22"], 1);
        assert_eq!(scan_codex((item.clone() + &item).as_bytes())["p|2026-12-22"], 2);
        let sub = l("00:00", "session_meta", "{\"source\":{\"subagent\":{\"thread_spawn\":{}}}}") + &l("00:01", "event_msg", "{\"type\":\"user_message\"}");
        let r = scan_codex(sub.as_bytes());
        assert_eq!((r.get("a|2026-12-22"), r.get("p|2026-12-22")), (Some(&1), None));
        assert_eq!(gpt_name("codex-auto-review"), "Codex Auto Review");
    }
}
