// Data shared between background sources and the UI thread.
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_APP_EV: u32 = WM_APP + 1;
pub const WM_APP_TRAY: u32 = WM_APP + 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaInfo {
    pub active: bool,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub pos: f64, // seconds, at `at_ms`
    pub dur: f64,
    pub at_ms: i64,
    pub app: String,
    pub can_seek: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Act {
    pub app: String,
    pub since: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BtDev {
    pub name: String,
    pub level: Option<u32>,
    pub src: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Wifi {
    pub connected: bool,
    pub ssid: String,
    pub signal: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dl {
    pub name: String,
    pub size: f64,
    pub speed: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hw {
    pub battery: bool,
    pub brightness: bool,
    pub wifi: bool,
    pub bluetooth: bool,
    pub done: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClaudeFile {
    pub pid: u32,
    pub sid: String,
    pub name: String,
    pub cwd: String,
    pub busy: bool,
    pub status: String,
    pub status_at: i64,
    pub started: i64,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ClaudeHook {
    pub sid: String,
    pub ev: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub msg: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub pid: u32,
}

/// one line of a Claude conversation: 0 = you, 1 = Claude, 2 = Claude's steps (n of them, text = last)
#[derive(Clone, Debug, PartialEq)]
pub struct ChatMsg {
    pub kind: u8,
    pub text: String,
    pub n: u32,
}

#[derive(Clone, Debug)]
pub struct Weather {
    pub temp: i32,
    pub code: i32,
    pub city: String,
}

#[derive(Debug)]
pub enum Ev {
    Media(MediaInfo),
    MediaArt(Option<Vec<u8>>),
    Vol { vol: u32, mute: bool },
    AudioDefaultChanged,
    Bright(u32),
    LockKey { caps: bool, num: bool, changed_caps: bool },
    Kb(String),
    Fullscreen(bool),
    Flick(i32, i32),
    Priv { mic: Option<Act>, cam: Option<Act>, screen: Option<Act>, muted: bool, deaf: bool },
    Notif { app: String, title: String, body: String },
    BtList(Vec<BtDev>),
    BtPop { name: String, level: Option<u32>, gone: bool, low: bool },
    Wifi(Wifi, bool),
    Online(bool),
    Dl(Option<Dl>),
    DlDone(String),
    Stats { cpu: u32, ram: u32 },
    Weather(Weather),
    Dnd(bool),
    Vpn(bool),
    Radio { wifi: bool, bt: bool },
    Hw(Hw),
    ClaudeSessions(Vec<ClaudeFile>),
    Threads(Vec<crate::codex_chat::Thread>),
    History(String,Vec<ChatMsg>,Option<u64>),
    CodexSend(String,String),
    SavedReply(String,Result<String,String>),
    CodexAnswer(String, Option<String>),
    ClaudeChat(String, Vec<ChatMsg>, String),
    Pop(String),
    LockSetup(bool),
    SignIn(crate::signin::Answer),
    Lyrics(String, Option<crate::lyrics::Lines>),
    Queue(crate::src_queue::Queue),
    QueueArt(String, Option<Vec<u8>>),
}

static TX: OnceLock<Mutex<Sender<Ev>>> = OnceLock::new();
pub static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

pub fn init_channel() -> Receiver<Ev> {
    let (tx, rx) = channel();
    let _ = TX.set(Mutex::new(tx));
    rx
}

pub fn post(ev: Ev) {
    if let Some(m) = TX.get() {
        if let Ok(tx) = m.lock() {
            let _ = tx.send(ev);
        }
    }
    let hw = MAIN_HWND.load(Ordering::Relaxed);
    if hw != 0 {
        unsafe {
            let _ = PostMessageW(HWND(hw as _), WM_APP_EV, WPARAM(0), LPARAM(0));
        }
    }
}
