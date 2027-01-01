// Everything the island shows, owned by the UI thread.
use crate::gfx::Art;
use crate::model::*;
use crate::settings::Settings;
use crate::util::now_ms;
use std::time::Instant;

#[derive(Clone, Debug)]
pub enum OvKind {
    Vol { v: u32, mute: bool },
    Bright(u32),
    Key { name: &'static str, on: bool },
}
#[derive(Clone, Debug)]
pub struct Overlay {
    pub kind: OvKind,
    pub until: Instant,
}

#[derive(Clone, Debug, Default)]
pub struct Stopwatch {
    pub active: bool,
    pub running: bool,
    pub start: i64,
    pub acc: i64,
}
impl Stopwatch {
    pub fn ms(&self) -> i64 {
        self.acc + if self.running { now_ms() - self.start } else { 0 }
    }
}

/// one Claude Code session as the island shows it
#[derive(Clone, Debug, Default)]
pub struct Claude {
    pub pid: u32,
    pub sid: String,
    pub name: String,
    pub project: String,
    pub cwd: String,
    pub busy: bool,
    pub waiting: Option<String>, // permission / question text while Claude waits on you
    pub since: i64,              // when the current turn started
    pub tool: String,
    pub detail: String,
    pub tools: u32, // tool calls this turn
    pub last: String,
    pub done_at: i64,
    pub hook_at: i64,
    pub prompt: String,
}
impl Claude {
    pub fn title(&self) -> String {
        if !self.name.is_empty() { self.name.clone() } else if !self.project.is_empty() { self.project.clone() } else { "Claude".into() }
    }
}

pub struct Data {
    pub s: Settings,
    pub lang: String,
    pub locale: Vec<u16>,
    pub media: MediaInfo,
    pub art: Option<Art>,
    pub ov: Option<Overlay>,
    pub mic: Option<Act>,
    pub muted: bool, // Discord: you are muted / deafened
    pub deaf: bool,
    pub cam: Option<Act>,
    pub screen: Option<Act>,
    pub timer: Option<(i64, i64)>, // end, total (ms)
    pub sw: Stopwatch,
    pub dl: Option<Dl>,
    pub wifi: Option<Wifi>,
    pub online: Option<bool>,
    pub bt: Vec<BtDev>,
    pub stats: Option<(u32, u32)>,
    pub weather: Option<Weather>,
    pub bat: Option<(u32, bool)>,
    pub hw: Hw,
    pub fullscreen: bool,
    pub vol: Option<(u32, bool)>,
    pub claude: Vec<Claude>,
    pub claude_sel: Option<u32>, // session (pid) open in the island's chat view
    pub pet: Option<Art>,
    pub cx_wait: bool,
    pub cx_busy: bool,
    pub cx_id: Option<String>,
    pub threads: Vec<crate::codex_chat::Thread>,
    pub picker: bool,
    pub offset: usize,
    pub selected: Option<crate::codex_chat::Thread>,
    pub history: Vec<ChatMsg>,
    pub stamp: Option<u64>,
    pub loading: bool,
    pub cx_chat: Vec<ChatMsg>,
    pub chat: Vec<ChatMsg>,
    pub chat_sid: String,
    pub chat_title: String,
}

impl Data {
    pub fn new(s: Settings) -> Data {
        Data {
            s,
            lang: "en".into(),
            locale: vec![],
            media: MediaInfo::default(),
            art: None,
            ov: None,
            mic: None,
            muted: false,
            deaf: false,
            cam: None,
            screen: None,
            timer: None,
            sw: Stopwatch::default(),
            dl: None,
            wifi: None,
            online: None,
            bt: vec![],
            stats: None,
            weather: None,
            bat: None,
            hw: Hw::default(),
            fullscreen: false,
            vol: None,
            claude: vec![],
            claude_sel: None,
            threads:vec![],picker:true,offset:0,selected:None,history:vec![],stamp:None,loading:false,
            pet: None, cx_wait: false, cx_busy: false, cx_id: None, cx_chat: vec![],
            chat: vec![],
            chat_sid: String::new(),
            chat_title: String::new(),
        }
    }
    pub fn t(&self, k: &str) -> String {
        crate::i18n::t(&self.lang, k)
    }
    pub fn in_call(&self) -> bool {
        self.s.calls && self.mic.as_ref().map(|m| crate::src_priv::is_call_app(&m.app)).unwrap_or(false)
    }
    pub fn media_pos(&self) -> f64 {
        let m = &self.media;
        let p = if m.playing { m.pos + (now_ms() - m.at_ms) as f64 / 1000.0 } else { m.pos };
        if m.dur > 0.0 {
            p.clamp(0.0, m.dur)
        } else {
            p.max(0.0)
        }
    }
    pub fn ov_live(&self) -> Option<&Overlay> {
        self.ov.as_ref().filter(|o| Instant::now() < o.until)
    }
    pub fn chat_session(&self) -> Option<&Claude> {
        let p = self.claude_sel?;
        self.claude.iter().find(|c| c.pid == p)
    }
    pub fn claude_active(&self) -> bool {
        self.claude.iter().any(|c| c.busy || c.waiting.is_some())
    }
    pub fn clock(&self) -> String {
        crate::app::fmt_time(&self.locale)
    }
}

pub fn pretty_app(a: &str) -> String {
    let a = a.split('!').next().unwrap_or(a);
    let a = a.split('_').next().unwrap_or(a);
    let a = a.rsplit('\\').next().unwrap_or(a);
    let a = a.strip_suffix(".exe").unwrap_or(a);
    let low = a.to_lowercase();
    if low.contains("teams") {
        return "Teams".into();
    }
    if low.contains("whatsapp") {
        return "WhatsApp".into();
    }
    if low.contains("phonelink") || low.contains("phone link") || low.contains("yourphone") {
        return "Phone Link".into();
    }
    if low.contains("spotify") {
        return "Spotify".into();
    }
    // "Microsoft.WindowsCamera" -> "WindowsCamera", "MSTeams" -> "Teams"
    let a = a.rsplit('.').next().unwrap_or(a);
    let a = if a.len() > 2 && a.starts_with("MS") && a.chars().nth(2).map(|c| c.is_uppercase()).unwrap_or(false) { &a[2..] } else { a };
    let mut c = a.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
