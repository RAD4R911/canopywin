// Time-synced lyrics for the full-screen music view, from lrclib.net (free, no account).
// Only asked while that view is open and "Synced lyrics" is on; only the title and artist are sent.
use crate::model::{post, Ev};
use crate::util::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub type Lines = Arc<Vec<(f64, String)>>;

static CACHE: Mutex<Option<HashMap<String, Option<Lines>>>> = Mutex::new(None);

/// Looks a song up in the background; the answer arrives as Ev::Lyrics(key, lines).
pub fn request(key: String, title: String, artist: String, dur: f64) {
    if let Some(hit) = CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&key).cloned())) {
        post(Ev::Lyrics(key, hit));
        return;
    }
    spawn("lyrics", move || {
        let mut failed = false;
        let mut found = None;
        for q in queries(&title, &artist) {
            match get(&q.url()) {
                Some(v) => {
                    found = choose(&v, &q, dur);
                    if found.is_some() {
                        break;
                    }
                }
                None => failed = true,
            }
        }
        let found: Option<Lines> = found.map(Arc::new);
        logm(&format!("lyrics: {}", match (&found, failed) { (Some(l), _) => format!("{} lines", l.len()), (None, true) => "lookup failed".into(), _ => "none for this song".into() }));
        // a failed connection is not an answer: ask again next time
        if found.is_some() || !failed {
            if let Ok(mut c) = CACHE.lock() {
                let m = c.get_or_insert_with(HashMap::new);
                if m.len() > 60 {
                    m.clear();
                }
                m.insert(key.clone(), found.clone());
            }
        }
        post(Ev::Lyrics(key, found));
    });
}

fn get(url: &str) -> Option<serde_json::Value> {
    use windows::Foundation::Uri;
    use windows::Web::Http::HttpClient;
    let s = HttpClient::new().ok()?.GetStringAsync(&Uri::CreateUri(&h(url)).ok()?).ok()?.get().ok()?;
    serde_json::from_str(&s.to_string()).ok()
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[derive(Debug, PartialEq)]
struct Query {
    title: String,
    artist: String,
}
impl Query {
    fn url(&self) -> String {
        let a = if self.artist.is_empty() { String::new() } else { format!("&artist_name={}", enc(&self.artist)) };
        format!("https://lrclib.net/api/search?track_name={}{a}", enc(&self.title))
    }
}

/// "Song (Official Video) [4K]" -> "Song"
fn clean_title(t: &str) -> String {
    const NOISE: [&str; 17] = ["official", "video", "audio", "lyric", "visuali", "remaster", "feat", "ft.", "ft ", "with ", "prod", "explicit", "clip", "4k", "hd", "hq", "mv"];
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find(['(', '[']) {
        let close = if rest[i..].starts_with('(') { ')' } else { ']' };
        let Some(j) = rest[i..].find(close).map(|j| i + j) else { break };
        let inner = rest[i + 1..j].to_lowercase();
        out += &rest[..i];
        if !NOISE.iter().any(|n| inner.contains(n)) {
            out += &rest[i..=j];
        }
        rest = &rest[j + 1..];
    }
    out += rest;
    let low = out.to_lowercase();
    // to_lowercase can change byte lengths, so only cut where both strings agree
    if let Some(i) = [" feat. ", " ft. ", " | "].iter().filter_map(|n| low.find(n)).min() {
        if out.is_char_boundary(i) && low.len() == out.len() {
            out.truncate(i);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// "Name - Topic" and "NameVEVO" are YouTube channels, not artists
fn clean_artist(a: &str) -> String {
    let a = a.trim();
    let a = a.strip_suffix(" - Topic").unwrap_or(a);
    a.strip_suffix("VEVO").unwrap_or(a).trim().to_string()
}
fn queries(title: &str, artist: &str) -> Vec<Query> {
    let t = clean_title(title);
    let mut v = vec![];
    // YouTube titles are often "Artist - Song"
    if let Some((a, s)) = t.split_once(" - ").or_else(|| t.split_once(" – ")) {
        v.push(Query { title: s.trim().into(), artist: a.trim().into() });
    }
    let a = clean_artist(artist);
    if !t.is_empty() {
        v.insert(if v.is_empty() || a.is_empty() { v.len() } else { 0 }, Query { title: t, artist: a });
    }
    v
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}
fn same(a: &str, b: &str) -> bool {
    let (a, b) = (norm(a), norm(b));
    !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

/// The synced result that fits best: right song, and a length close to what is playing (another cut would drift).
fn choose(v: &serde_json::Value, q: &Query, dur: f64) -> Option<Vec<(f64, String)>> {
    let mut best: Option<(f64, Vec<(f64, String)>)> = None;
    for r in v.as_array()? {
        let s = |k: &str| r.get(k).and_then(|x| x.as_str()).unwrap_or("");
        let synced = s("syncedLyrics");
        if synced.is_empty() || !same(s("trackName"), &q.title) || (!q.artist.is_empty() && !same(s("artistName"), &q.artist)) {
            continue;
        }
        let d = r.get("duration").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let diff = if dur > 0.0 && d > 0.0 { (d - dur).abs() } else { 0.0 };
        if diff > 8.0 || best.as_ref().map(|b| b.0 <= diff).unwrap_or(false) {
            continue;
        }
        let lines = parse_lrc(synced);
        if lines.iter().any(|l| !l.1.is_empty()) {
            best = Some((diff, lines));
        }
    }
    best.map(|b| b.1)
}

/// "[01:02.50]words" lines -> (seconds, words), in order. A line can carry several times; empty words = a break.
pub fn parse_lrc(s: &str) -> Vec<(f64, String)> {
    let mut out = vec![];
    for line in s.lines() {
        let mut rest = line.trim();
        let mut times = vec![];
        while let Some((tag, r)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(t) = tag.split_once(':').and_then(|(m, s)| Some(m.trim().parse::<u32>().ok()? as f64 * 60.0 + s.trim().replace(':', ".").parse::<f64>().ok()?)) else { break };
            times.push(t);
            rest = r.trim_start();
        }
        out.extend(times.into_iter().map(|t| (t, rest.trim().trim_matches('♪').trim().to_string())));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_cleaned() {
        assert_eq!(clean_title("Blue Kite (Official Video) [4K]"), "Blue Kite");
        assert_eq!(clean_title("Blue Kite (Part 2)"), "Blue Kite (Part 2)");
        assert_eq!(clean_title("Blue Kite ft. Someone"), "Blue Kite");
        assert_eq!(clean_title("Broken (bracket"), "Broken (bracket");
        assert_eq!(clean_title("İİİ feat. X"), "İİİ feat. X"); // must not panic on odd casing
        assert_eq!(clean_artist("Paper Birds - Topic"), "Paper Birds");
        assert_eq!(clean_artist("PaperBirdsVEVO"), "PaperBirds");
    }
    #[test]
    fn youtube_titles_are_split() {
        let q = queries("Paper Birds - Blue Kite (Lyrics)", "SomeChannel");
        assert_eq!(q.len(), 2);
        assert_eq!(q[1], Query { title: "Blue Kite".into(), artist: "Paper Birds".into() });
        assert_eq!(queries("Blue Kite", "Paper Birds"), vec![Query { title: "Blue Kite".into(), artist: "Paper Birds".into() }]);
        assert!(queries("", "").is_empty());
    }
    #[test]
    fn lrc_is_parsed() {
        let l = parse_lrc("[ar:Paper Birds]\n[00:10.50]second\n[00:01.00][01:00.25]first\n[00:20.00]\nno time\n[00:30:75] ♪ ");
        assert_eq!(l, vec![(1.0, "first".into()), (10.5, "second".into()), (20.0, "".into()), (30.75, "".into()), (60.25, "first".into())]);
    }
    /// asks the real server: cargo test -- --ignored
    #[test]
    #[ignore]
    fn the_server_answers() {
        crate::util::com_init();
        let find = |t: &str, a: &str, d: f64| queries(t, a).iter().find_map(|q| choose(&get(&q.url()).expect("no connection"), q, d)).map(|l| l.len());
        assert!(find("See You Again (feat. Kali Uchis)", "Tyler, The Creator", 180.0).unwrap_or(0) > 10);
        assert!(find("Tyler, The Creator - See You Again (Audio)", "SomeChannel", 180.0).unwrap_or(0) > 10);
        assert_eq!(find("qzxv no such song 8841", "nobody at all", 180.0), None);
    }
    #[test]
    fn the_right_cut_is_chosen() {
        let r = |a: &str, d: f64, t: &str| serde_json::json!({"trackName": "Blue Kite", "artistName": a, "duration": d, "syncedLyrics": t});
        let v = serde_json::json!([r("Paper Birds", 300.0, "[00:01.00]long"), r("Paper Birds", 201.0, "[00:01.00]right"), r("Other", 200.0, "[00:01.00]wrong"), r("Paper Birds", 200.0, "")]);
        let q = Query { title: "Blue Kite".into(), artist: "Paper Birds".into() };
        assert_eq!(choose(&v, &q, 200.0).unwrap()[0].1, "right");
        assert!(choose(&v, &q, 100.0).is_none());
        assert!(choose(&v, &q, 0.0).is_some());
    }
}
