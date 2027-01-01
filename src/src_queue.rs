// What Spotify plays next. Windows does not share a player's queue, so a small script in Spotify's own page
// (tools/spotify-queue) posts it to this address. Only this PC can reach it, and web pages other than Spotify's
// are turned away by their Origin.
use crate::model::{post, Ev};
use crate::util::*;
use serde::Deserialize;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

const PORT: u16 = 47873;
const ORIGIN: &str = "https://xpui.app.spotify.com";
const MAX: usize = 32 * 1024;

#[derive(Clone, Default, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Item {
    pub title: String,
    pub artist: String,
    pub img: String,
}
#[derive(Clone, Default, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Queue {
    pub current: Item,
    pub next: Vec<Item>,
    error: String,
}

/// the playing song and its cover, for when Windows does not know Spotify
static CURRENT: std::sync::Mutex<(String, String, Option<Vec<u8>>)> = std::sync::Mutex::new((String::new(), String::new(), None));
pub fn current_cover(title: &str) -> Option<Vec<u8>> {
    let c = CURRENT.lock().ok()?;
    if c.0.trim().eq_ignore_ascii_case(title.trim()) { c.2.clone() } else { None }
}
fn set_current(i: &Item) {
    let Ok(mut c) = CURRENT.lock() else { return };
    if c.0 == i.title && c.1 == i.img {
        return;
    }
    *c = (i.title.clone(), i.img.clone(), None);
    let url = i.img.clone();
    if !url.is_empty() {
        spawn("queue-current", move || {
            let b = download(&url);
            if let Ok(mut c) = CURRENT.lock() {
                if c.1 == url {
                    c.2 = b;
                }
            }
        });
    }
}

pub fn start() {
    spawn("queue", || {
        let l = match TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)) {
            Ok(l) => l,
            Err(e) => return logm(&format!("queue: port {PORT} is taken: {e}")),
        };
        let mut last = Queue::default();
        for s in l.incoming().flatten() {
            let Some(q) = answer(s) else { continue };
            if q == last {
                continue;
            }
            if !q.error.is_empty() {
                logm(&format!("queue: Spotify script: {}", q.error));
            } else if last.current.title.is_empty() {
                logm(&format!("queue: Spotify is connected, {} songs next", q.next.len()));
            }
            set_current(&q.current);
            last = q.clone();
            post(Ev::Queue(q));
        }
    });
}

fn answer(mut s: TcpStream) -> Option<Queue> {
    let _ = s.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = s.set_write_timeout(Some(Duration::from_millis(400)));
    let (mut buf, mut part, t) = (vec![], [0u8; 4096], Instant::now());
    let req = loop {
        let n = s.read(&mut part).ok()?;
        buf.extend_from_slice(&part[..n]);
        match parse(&buf) {
            Req::More if n > 0 && buf.len() < MAX && t.elapsed() < Duration::from_secs(1) => {}
            r => break r,
        }
    };
    let (code, q) = match req {
        Req::Ask => ("204 No Content", None),
        Req::Songs(q) => ("204 No Content", Some(q)),
        _ => ("403 Forbidden", None),
    };
    let _ = s.write_all(format!("HTTP/1.1 {code}\r\nAccess-Control-Allow-Origin: {ORIGIN}\r\nAccess-Control-Allow-Methods: POST\r\nAccess-Control-Allow-Private-Network: true\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
    q
}

#[derive(Debug, PartialEq)]
enum Req {
    More,
    Bad,
    Ask, // the browser asks first whether it may post
    Songs(Queue),
}
fn parse(b: &[u8]) -> Req {
    let Some(end) = b.windows(4).position(|w| w == b"\r\n\r\n") else { return Req::More };
    let head = String::from_utf8_lossy(&b[..end]).to_string();
    let field = |n: &str| head.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(n)).map(|(_, v)| v.trim().to_string());
    if field("origin").as_deref() != Some(ORIGIN) {
        return Req::Bad;
    }
    if head.starts_with("OPTIONS /queue ") {
        return Req::Ask;
    }
    let len = field("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    if !head.starts_with("POST /queue ") || len == 0 || len > MAX {
        return Req::Bad;
    }
    let body = &b[end + 4..];
    if body.len() < len {
        return Req::More;
    }
    let Ok(mut q) = serde_json::from_slice::<Queue>(&body[..len]) else { return Req::Bad };
    q.next.truncate(5);
    for i in q.next.iter_mut().chain([&mut q.current]) {
        i.title = i.title.chars().take(200).collect();
        i.artist = i.artist.chars().take(200).collect();
        if !cover_ok(&i.img) {
            i.img.clear();
        }
    }
    q.error = q.error.chars().filter(|c| !c.is_control()).take(200).collect();
    Req::Songs(q)
}
/// covers come from Spotify's picture server and nowhere else
fn cover_ok(u: &str) -> bool {
    u.strip_prefix("https://i.scdn.co/image/").is_some_and(|h| !h.is_empty() && h.len() <= 64 && h.bytes().all(|c| c.is_ascii_alphanumeric()))
}

/// Fetches a cover in the background; it arrives as Ev::QueueArt(url, bytes).
pub fn cover(url: String) {
    spawn("queue-cover", move || {
        let b = download(&url);
        post(Ev::QueueArt(url, b));
    });
}
fn download(url: &str) -> Option<Vec<u8>> {
    use windows::Foundation::Uri;
    use windows::Storage::Streams::DataReader;
    use windows::Web::Http::HttpClient;
    let b = HttpClient::new().ok()?.GetBufferAsync(&Uri::CreateUri(&h(url)).ok()?).ok()?.get().ok()?;
    let n = b.Length().ok()? as usize;
    if n == 0 || n > 4_000_000 {
        return None;
    }
    let mut v = vec![0u8; n];
    DataReader::FromBuffer(&b).ok()?.ReadBytes(&mut v).ok()?;
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn req(first: &str, origin: &str, body: &str) -> Vec<u8> {
        format!("{first} HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {origin}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }
    #[test]
    fn songs_are_read() {
        let r = req("POST /queue", ORIGIN, r#"{"current":{"title":"A","artist":"x","img":""},"next":[{"title":"Б","artist":"y, z","img":"https://i.scdn.co/image/ab67"},{"title":"C","img":"https://evil.example/a.png"}]}"#);
        let Req::Songs(q) = parse(&r) else { panic!() };
        assert_eq!((q.current.title.as_str(), q.next.len(), q.next[0].title.as_str()), ("A", 2, "Б"));
        assert_eq!((q.next[0].img.as_str(), q.next[1].img.as_str()), ("https://i.scdn.co/image/ab67", ""));
        assert_eq!(parse(&r[..r.len() - 5]), Req::More);
        assert_eq!(parse(&r[..20]), Req::More);
    }
    #[test]
    fn others_are_turned_away() {
        assert_eq!(parse(&req("POST /queue", "https://evil.example", "{}")), Req::Bad);
        assert_eq!(parse(&req("GET /queue", ORIGIN, "{}")), Req::Bad);
        assert_eq!(parse(&req("POST /queue", ORIGIN, "nonsense")), Req::Bad);
        assert_eq!(parse(b"POST /queue HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}"), Req::Bad);
        assert_eq!(parse(&req("OPTIONS /queue", ORIGIN, "")), Req::Ask);
        assert!(!cover_ok("https://i.scdn.co/image/../x") && !cover_ok("http://i.scdn.co/image/ab") && !cover_ok("https://i.scdn.co/image/"));
    }
}
