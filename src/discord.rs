// Discord Rich Presence: shows "CanopyWin" as your Discord activity through the local Discord client's IPC pipe
// (\\.\pipe\discord-ipc-N). No network, no token: Discord does the rest. If Discord isn't running we retry quietly.
//
// Frame format: op (u32 LE) | length (u32 LE) | JSON. op 0 = handshake, 1 = command, 2 = close.

use crate::util::{logm, spawn};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Write};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLIENT_ID: &str = "1573464682612662453";
/// the standalone ClawdRPC.exe can swap in its own Discord application (its name is the card's title)
pub static CLIENT_OVERRIDE: Mutex<Option<String>> = Mutex::new(None);

#[derive(Clone, PartialEq, Default)]
pub struct Presence {
    pub on: bool,
    pub details: String,
    pub state: String,
    pub start: Option<u64>, // shows "elapsed" from here (the game's start); else since CanopyWin started
    pub badge: Option<String>, // Claude Code badge on the corner of the icon, with this hover text
    pub badge_img: String,     // asset key of that badge
    pub client: String,        // Discord application ID to present as (its name is the card title); empty = default
    pub name: String,          // asks Discord to title the card with this instead of the app name (ignored if unsupported)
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

fn connect(client: &str) -> Option<File> {
    for i in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{i}");
        if let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(&path) {
            if frame(&mut f, 0, &json!({ "v": 1, "client_id": if !client.is_empty() { client.to_string() } else { CLIENT_OVERRIDE.lock().unwrap().clone().unwrap_or_else(|| CLIENT_ID.to_string()) } })).is_err() {
                continue;
            }
            match read_frame(&mut f) {
                Ok((1, v)) if v["evt"] == "READY" => {
                    logm(&format!("discord: connected on {path}"));
                    return Some(f);
                }
                Ok((_, v)) => logm(&format!("discord: handshake refused: {v}")),
                Err(e) => logm(&format!("discord: handshake failed: {e}")),
            }
        }
    }
    None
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
    }
    Ok(())
}

pub fn start() {
    spawn("discord", || {
        let start = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut n = 0u64;
        loop {
            // wait until the presence is wanted
            let want = {
                let mut w = WANT.lock().unwrap();
                while !w.as_ref().map(|p| p.on).unwrap_or(false) {
                    w = WAKE.wait(w).unwrap();
                }
                w.clone().unwrap()
            };
            let Some(mut f) = connect(&want.client) else {
                std::thread::sleep(Duration::from_secs(30)); // Discord isn't running
                continue;
            };
            let mut shown = want;
            if send(&mut f, &shown, start, &mut n).is_err() {
                continue;
            }
            loop {
                let next = {
                    let w = WANT.lock().unwrap();
                    let (w, _) = WAKE.wait_timeout_while(w, Duration::from_secs(60), |w| w.as_ref() == Some(&shown)).unwrap();
                    w.clone().unwrap_or_default()
                };
                if next.client != shown.client {
                    break; // another application ID: reconnect as that app
                }
                if send(&mut f, &next, start, &mut n).is_err() {
                    break; // reconnect
                }
                shown = next;
                if !shown.on {
                    let _ = frame(&mut f, 2, &json!({}));
                    break; // close the pipe; the outer loop sleeps until it's switched back on
                }
            }
        }
    });
}
