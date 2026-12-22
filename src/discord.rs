// Discord Rich Presence: shows "CanopyWin" as your Discord activity through the local Discord client's IPC pipe
// (\\.\pipe\discord-ipc-N). No network, no token: Discord does the rest. If Discord isn't running we retry quietly.
//
// Frame format: op (u32 LE) | length (u32 LE) | JSON. op 0 = handshake, 1 = command, 2 = close.

use crate::util::{logm, spawn};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Write};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CLIENT_ID: &str = "1573464682612662453";

#[derive(Clone, PartialEq, Default)]
pub struct Presence {
    pub on: bool,
    pub account: String, // user id of the account to show it on; empty = all of them
    pub details: String,
    pub state: String,
    pub start: Option<u64>, // shows "elapsed" from here (the game's start); else since CanopyWin started
    pub badge: Option<String>, // Claude Code badge on the corner of the icon, with this hover text
    pub badge_img: String,     // asset key of that badge
    pub name: String,          // title of the card; empty = the app's own name (CanopyWin)
    pub big_img: String,       // large image (key or https URL); empty = the CanopyWin logo
    pub elapsed: bool,
    pub hover: String,         // what did not fit on the two lines, shown when hovering the logo         // show the "00:42 elapsed" timer
}

static WANT: Mutex<Option<Presence>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();

/// Called from the UI thread whenever there's something to show. Cheap when nothing changed.
pub fn update(p: Presence) {
    let mut w = WANT.lock().unwrap();
    if w.as_ref() != Some(&p) {
        *w = Some(p);
        WAKE.notify_all();
    }
}

fn frame(f: &mut File, op: u32, v: &Value) -> std::io::Result<()> {
    let body = v.to_string().into_bytes();
    let mut buf = Vec::with_capacity(8 + body.len());
    buf.extend_from_slice(&op.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    f.write_all(&buf)?;
    f.flush()
}

fn read_frame(f: &mut File) -> std::io::Result<(u32, Value)> {
    let mut h = [0u8; 8];
    f.read_exact(&mut h)?;
    let op = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
    let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
    if len > 1 << 20 {
        return Err(std::io::Error::other("frame too big"));
    }
    let mut b = vec![0u8; len];
    f.read_exact(&mut b)?;
    Ok((op, serde_json::from_slice(&b).unwrap_or(Value::Null)))
}

/// One logged-in account. A Discord client opens one pipe per account it is signed in to.
struct Conn {
    pipe: usize,
    id: String,
    name: String,
    f: File,
}

static ACCOUNTS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// (user id, username) of the accounts Discord is signed in to, for the settings window
pub fn accounts() -> Vec<(String, String)> {
    ACCOUNTS.lock().unwrap().clone()
}

/// connects to every pipe not connected yet
fn connect(conns: &mut Vec<Conn>) {
    for pipe in 0..10 {
        if conns.iter().any(|c| c.pipe == pipe) {
            continue;
        }
        let path = format!(r"\\.\pipe\discord-ipc-{pipe}");
        if let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(&path) {
            if frame(&mut f, 0, &json!({ "v": 1, "client_id": CLIENT_ID })).is_err() {
                continue;
            }
            match read_frame(&mut f) {
                Ok((1, v)) if v["evt"] == "READY" => {
                    logm(&format!("discord: connected on {path}"));
                    let u = |k: &str| v["data"]["user"][k].as_str().unwrap_or("").to_string();
                    conns.push(Conn { pipe, id: u("id"), name: u("username"), f });
                }
                Ok((_, v)) => logm(&format!("discord: handshake refused: {v}")),
                Err(e) => logm(&format!("discord: handshake failed: {e}")),
            }
        }
    }
}

fn remember(conns: &[Conn]) {
    let mut list: Vec<(String, String)> = conns.iter().map(|c| (c.id.clone(), c.name.clone())).collect();
    list.sort();
    list.dedup();
    if !list.is_empty() {
        *ACCOUNTS.lock().unwrap() = list;
    }
}

fn activity(p: &Presence, start: u64) -> Value {
    let mut a = json!({
        "details": p.details,
        "assets": { "large_image": if p.big_img.is_empty() { "canopywin" } else { p.big_img.as_str() }, "large_text": if p.hover.chars().count() >= 2 { p.hover.chars().take(128).collect::<String>() } else { "CanopyWin · Dynamic Island for Windows".to_string() } },
    });
    if !p.name.is_empty() {
        a["name"] = json!(p.name);
    }
    if p.elapsed {
        a["timestamps"] = json!({ "start": p.start.unwrap_or(start) });
    }
    if !p.state.is_empty() {
        a["state"] = json!(p.state);
    }
    if let Some(b) = &p.badge {
        a["assets"]["small_image"] = json!(p.badge_img);
        a["assets"]["small_text"] = json!(b);
    }
    a
}

fn send(f: &mut File, p: &Presence, start: u64, n: &mut u64) -> std::io::Result<()> {
    *n += 1;
    let act = if p.on { activity(p, start) } else { Value::Null };
    frame(f, 1, &json!({ "cmd": "SET_ACTIVITY", "args": { "pid": std::process::id(), "activity": act }, "nonce": n.to_string() }))?;
    // the reply tells us the pipe still works; any error means Discord went away
    let (op, v) = read_frame(f)?;
    if op == 2 {
        return Err(std::io::Error::other("closed"));
    }
    if v["evt"] == "ERROR" {
        logm(&format!("discord: {}", v["data"]));
    } else if p.on && std::env::var_os("CANOPY_DEBUG").is_some() {
        let d = &v["data"]; // Discord echoes the card it accepted
        logm(&format!("card: {} | {} | {} | big {} | small {}", d["name"], d["details"], d["state"], d["assets"]["large_image"], d["assets"]["small_image"]));
    }
    Ok(())
}

pub fn start() {
    spawn("discord", || {
        let start = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut n = 0u64;
        let mut conns: Vec<Conn> = vec![];
        let mut shown: Option<Presence> = None;
        let mut scanned = Instant::now();
        loop {
            // wake on a change; else now and then (soon while Discord is closed or its pipe is busy), to notice accounts and clients that came or went
            let want = {
                let wait = Duration::from_secs(if conns.is_empty() { 3 } else { 60 });
                let (w, _) = WAKE.wait_timeout_while(WANT.lock().unwrap(), wait, |w| *w == shown).unwrap();
                w.clone()
            };
            let Some(p) = want.clone() else { continue };
            shown = want;
            if p.on && (conns.is_empty() || scanned.elapsed() > Duration::from_secs(14)) || !p.on && accounts().is_empty() {
                connect(&mut conns);
                scanned = Instant::now();
            }
            // accounts that weren't chosen get an empty card, which clears what an earlier choice left there
            let off = Presence::default();
            conns.retain_mut(|c| send(&mut c.f, if p.account.is_empty() || p.account == c.id { &p } else { &off }, start, &mut n).is_ok());
            remember(&conns);
            if !p.on {
                for mut c in conns.drain(..) {
                    let _ = frame(&mut c.f, 2, &json!({})); // close the pipes until it's switched back on
                }
            }
        }
    });
}
