// The island: one layered, click-through, never-focused window per display.
use crate::anim::*;
use crate::data::*;
use crate::gfx::*;
use crate::icons;
use crate::util::*;
use regex::Regex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;

pub const WIN_W: f32 = 460.0;
pub const WIN_H: f32 = 420.0;

const GREEN: C = C::hex(0x30d158);
const RED: C = C::hex(0xff453a);
const ORANGE: C = C::hex(0xff9f0a);
const BLUE: C = C::hex(0x64d2ff);
const SHARE_BLUE: C = C::hex(0x5e9eff);
const WAVE: C = C::hex(0x6fc3d0);
pub const CLAUDE: C = C::hex(0xd97757);
const CLAUDE_HEX: &str = "#d97757";
const AMBER: C = C::hex(0xffb340);

const LT: Font = f(12.0, 600);
const MT: Font = f(12.0, 400);
const SUB: Font = f(12.0, 400);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pg {
    Codex,
    Media,
    Call,
    Share,
    Dl,
    Timer,
    Sw,
    Claude,
    Status,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Prev,
    PlayPause,
    Next,
    OpenApp,
    Seek,
    TimerAdd,
    TimerCancel,
    SwToggle,
    SwReset,
    ClaudeFocus(u32),
    ClaudeSel(u32),
    ClaudeBack,
    Codex, CodexBack, ChooseChat(usize), ChatPage(usize),
    ClaudeReply(u32),
}
impl Action {
    fn is_button(self) -> bool {
        !matches!(self, Action::OpenApp)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    Call,
    Share,
    Cam,
    Music,
    Mic,
    Timer,
    Sw,
    Dl,
    Claude,
}

pub struct Pop {
    pub icon: String,
    pub text: String,
    pub level: Option<u32>,
    pub color: C,
    pub t0: Instant,
    pub until: Instant,
}
pub struct NotifView {
    pub app: String,
    pub title: String,
    pub body: String,
    pub call: bool,
    pub missed: bool,
    pub until: Instant,
    pub claude: Option<(u32, bool)>, // (pid, needs you)
}
struct Press {
    x: f32,
    y: f32,
    moved: bool,
    long: bool,
    t0: Instant,
    action: Option<Action>,
}

enum Chunk {
    Icon(String, f32),
    Text { s: String, ft: Font, c: C, maxw: f32, flex: bool, align: Align },
    Bars(C, usize),
    Wave(C, usize, bool),
    Thumb,
    Ring(f32, C),
    DotText(String, C),
    Sep,
    VBar(f32, C),
    Spark(bool, bool), // (working: spin, waiting: pulse)
    Level(C, usize),   // live mic level bars
    Live,              // pulsing red "LIVE" badge
}

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap()
}
fn call_re() -> &'static (Regex, Regex, Regex) {
    static R: OnceLock<(Regex, Regex, Regex)> = OnceLock::new();
    R.get_or_init(|| {
        (
            re(r"(?i)(incoming (voice |video |group )?call|is calling|calling you|call from|appel entrant|vous appelle|appel de|llamada entrante|te est. llamando|llamada de|eingehender anruf|ruft an|chiamata in arrivo|مكالمة واردة|يتصل بك|اتصال وارد|ringing)"),
            re(r"(?i)(call|appel|llamada|anruf|chiamata|مكالم|اتصال|يتصل|ring)"),
            re(r"(?i)(missed|manqu|perdida|verpasst|فائت|لم يتم الرد)"),
        )
    })
}

pub struct Island {
    pub hwnd: HWND,
    pub mon: RECT,
    pub scale: f32,
    surf: Option<Surface>,
    pub open: bool,
    pub pinned: bool,
    pub notif: Option<NotifView>,
    pub pg: Pg,
    pg_dir: f32,
    pg_t0: Instant,
    pub auto_close: Option<Instant>,
    leave_at: Option<Instant>,
    pin_close: Option<Instant>,
    rot: usize,
    pub hovered: bool,
    mouse: Option<(f32, f32)>,
    press: Option<Press>,
    pub pop: Option<Pop>,
    w: Spring,
    h: Spring,
    rt: Spring,
    rb: Spring,
    mt: Spring,
    shadow: Spring,
    view: u8,
    view_t0: Instant,
    idle_sig: String,
    idle_at: Instant,
    idle_v: f32,
    peek_until: Option<Instant>, // stay-hidden mode: shown by a mouse flick until then
    regions: Vec<(R, Action)>,
    hover_act: Option<Action>,
    pub dirty: bool,
    pub hidden: bool,
    last: Instant,
    pub pill: R,
    pub transparent: bool,
    notif_height_cached: f32,
    pub chat_scroll: f32,
    chat_max: f32,
    pub reply_rect: Option<R>,
    pub hold: bool, // the reply box is open on top: stay open and still
}

impl Island {
    pub fn new(hwnd: HWND, mon: RECT, scale: f32) -> Island {
        let now = Instant::now();
        Island {
            hwnd,
            mon,
            scale,
            surf: None,
            open: false,
            pinned: false,
            notif: None,
            pg: Pg::Media,
            pg_dir: 1.0,
            pg_t0: now - Duration::from_secs(5),
            auto_close: None,
            leave_at: None,
            pin_close: None,
            rot: 0,
            hovered: false,
            mouse: None,
            press: None,
            pop: None,
            w: Spring::new(210.0),
            h: Spring::new(32.0),
            rt: Spring::new(0.0),
            rb: Spring::new(18.0),
            mt: Spring::new(0.0),
            shadow: Spring::new(0.0),
            view: 3,
            view_t0: now - Duration::from_secs(5),
            idle_sig: String::new(),
            idle_at: now,
            idle_v: 0.0,
            peek_until: None,
            regions: vec![],
            hover_act: None,
            dirty: true,
            hidden: false,
            last: now,
            pill: R::new(WIN_W / 2.0 - 105.0, 0.0, 210.0, 32.0),
            transparent: false,
            notif_height_cached: 84.0,
            chat_scroll: 0.0,
            chat_max: 0.0,
            reply_rect: None,
            hold: false,
        }
    }

    pub fn px_size(&self) -> (i32, i32) {
        ((WIN_W * self.scale).ceil() as i32, (WIN_H * self.scale).ceil() as i32)
    }
    pub fn px_pos(&self) -> (i32, i32) {
        let (w, _) = self.px_size();
        (self.mon.left + ((self.mon.right - self.mon.left) - w) / 2, self.mon.top)
    }
    /// screen pixel -> logical point inside this island
    pub fn to_local(&self, sx: i32, sy: i32) -> (f32, f32) {
        let (x, y) = self.px_pos();
        ((sx - x) as f32 / self.scale, (sy - y) as f32 / self.scale)
    }
    /// the island plus the gap above it (the expanded island floats 10 px below the screen edge)
    pub fn in_pill(&self, x: f32, y: f32) -> bool {
        let p = self.pill;
        R::new(p.x, 0.0, p.w, (p.y + p.h).max(4.0)).grow(1.0).contains(x, y)
    }

    // ---------- state ----------
    pub fn set_open(&mut self, v: bool, d: &Data) {
        if v && !self.open {
            let pages = pages(d);
            // opening shows Now Playing first, like the phone
            if d.media.active || !pages.contains(&self.pg) {
                self.pg = pages[0];
            }
        }
        self.open = v;
        if v {
            self.notif = None;
        }
        self.dirty = true;
    }
    pub fn pin(&mut self, v: bool, d: &Data) {
        self.pinned = v;
        self.pin_close = None;
        if v {
            self.auto_close = None;
            self.set_open(true, d);
        }
        self.dirty = true;
    }
    pub fn in_chat(&self, d: &Data) -> bool {
        self.open && (self.pg==Pg::Codex || (self.pg == Pg::Claude && d.chat_session().is_some()))
    }
    pub fn show_chat(&mut self) {
        self.chat_scroll = 0.0;
        self.pg = Pg::Claude;
        self.pg_t0 = Instant::now();
        self.dirty = true;
    }
    pub fn chat_wheel(&mut self, delta: i32) {
        self.chat_scroll = (self.chat_scroll + delta as f32 / 120.0 * 48.0).clamp(0.0, self.chat_max);
        self.dirty = true;
    }
    pub fn media_started(&mut self) {
        if self.open && self.pg==Pg::Codex {return;}
        self.pg = Pg::Media;
        self.dirty = true;
    }
    pub fn auto_open(&mut self, d: &Data) {
        if self.open && self.auto_close.is_none() {
            return;
        }
        self.pg = Pg::Media;
        self.notif = None;
        self.set_open(true, d);
        self.auto_close = Some(Instant::now() + Duration::from_secs(3));
    }
    pub fn show_pop(&mut self, icon: String, text: String, level: Option<u32>, color: C) {
        let now = Instant::now();
        let t0 = match &self.pop {
            Some(p) if now < p.until => p.t0, // already on screen: just swap the content
            _ => now,
        };
        self.pop = Some(Pop { icon, text, level, color, t0, until: now + Duration::from_secs(4) });
        self.dirty = true;
    }
    pub fn show_notif(&mut self, app: &str, title: &str, body: &str, d: &Data) {
        let (call, word, miss) = call_re();
        let txt = format!("{title} {body} {app}");
        let missed = miss.is_match(&txt) && word.is_match(&txt);
        let is_call = missed || call.is_match(&txt) || (crate::src_priv::is_call_app(app) && word.is_match(&format!("{title} {body}")));
        if self.hold && !is_call {
            return;
        }
        if !is_call && self.open {
            return;
        }
        let app_line = if is_call {
            let l = d.t(if missed { "missedCall" } else { "incomingCall" });
            if app.is_empty() { l } else { format!("{l} · {app}") }
        } else {
            app.to_string()
        };
        self.auto_close = None;
        self.open = false;
        let secs = if is_call { if missed { 6 } else { 20 } } else { 5 };
        self.notif = Some(NotifView { app: app_line, title: title.into(), body: if is_call { String::new() } else { body.into() }, call: is_call, missed, until: Instant::now() + Duration::from_secs(secs), claude: None });
        self.dirty = true;
    }

    /// a Claude Code banner: finished, or needs your permission. Tapping it brings the terminal back.
    pub fn show_claude(&mut self, app: &str, title: &str, body: &str, pid: u32, ask: bool) {
        if self.hold {
            return;
        }
        if self.notif.as_ref().map(|n| n.call && !n.missed).unwrap_or(false) {
            return; // never cover a ringing call
        }
        self.auto_close = None;
        if !self.pinned {
            self.open = false;
        }
        let secs = if ask { 12 } else { 6 };
        self.notif = Some(NotifView { app: app.into(), title: title.into(), body: body.into(), call: false, missed: false, until: Instant::now() + Duration::from_secs(secs), claude: Some((pid, ask)) });
        self.dirty = true;
    }

    /// Claude Code is open but not working or waiting: show a small spark so you know it is there
    fn claude_badge(d: &Data) -> bool {
        !d.claude.is_empty() && !d.claude_active()
    }

    fn items(&self, d: &Data) -> Vec<Item> {
        let mut a = vec![];
        let ic = d.in_call();
        if ic {
            a.push(Item::Call);
        }
        if d.screen.is_some() {
            a.push(Item::Share);
        }
        // Claude asking for permission comes right after a call: it is waiting on you
        if d.claude.iter().any(|c| c.waiting.is_some()) {
            a.push(Item::Claude);
        }
        if d.cam.is_some() {
            a.push(Item::Cam);
        }
        if d.media.active && d.media.playing {
            a.push(Item::Music);
        }
        if !ic && d.mic.is_some() && d.s.mic_item {
            a.push(Item::Mic);
        }
        if d.timer.is_some() {
            a.push(Item::Timer);
        }
        if d.sw.active {
            a.push(Item::Sw);
        }
        if d.dl.is_some() {
            a.push(Item::Dl);
        }
        if !a.contains(&Item::Claude) && d.claude.iter().any(|c| c.busy) {
            a.push(Item::Claude);
        }
        if a.len() > 1 {
            let r = self.rot % a.len();
            a.rotate_left(r);
        }
        a
    }

    fn go_page(&mut self, p: Pg, dir: f32) {
        self.pg = p;
        self.pg_dir = dir;
        self.pg_t0 = Instant::now();
        self.dirty = true;
    }
    fn swipe_page(&mut self, dir: i32, d: &Data) {
        let list = pages(d);
        if list.len() < 2 {
            return;
        }
        let i = list.iter().position(|p| *p == self.pg).unwrap_or(0);
        let n = list.len();
        let j = if dir > 0 { (i + 1) % n } else { (i + n - 1) % n };
        self.go_page(list[j], dir as f32);
    }

    // ---------- input (logical coords) ----------
    fn hit(&self, x: f32, y: f32) -> Option<Action> {
        self.regions.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }
    fn region(&self, a: Action) -> Option<R> {
        self.regions.iter().find(|(_, x)| *x == a).map(|(r, _)| *r)
    }
    pub fn mouse_move(&mut self, x: f32, y: f32, d: &Data) {
        if !self.hovered {
            self.hovered = true;
            self.leave_at = None;
            self.pin_close = None;
            if self.notif.is_none() {
                self.auto_close = None;
                self.set_open(true, d);
            }
            self.idle_at = Instant::now();
            // revealed from the hidden state: appear at once so the island is under the cursor
            if self.idle_v > 0.0 {
                self.idle_v = 0.0;
                self.pill = R::new(WIN_W / 2.0 - self.w.x / 2.0, self.mt.x, self.w.x, self.h.x.max(32.0));
            }
            self.dirty = true;
        }
        self.mouse = Some((x, y));
        if let Some(p) = &mut self.press {
            if (x - p.x).abs() > 8.0 || (y - p.y).abs() > 8.0 {
                p.moved = true;
            }
        }
        let h = self.hit(x, y);
        if h != self.hover_act {
            self.hover_act = h;
            self.dirty = true;
        }
    }
    /// stay-hidden mode: the mouse was flicked to the top, slide the island out for a moment
    pub fn peek(&mut self, secs: u32) {
        self.peek_until = Some(Instant::now() + Duration::from_secs(secs.max(1) as u64));
        self.idle_at = Instant::now();
        if self.idle_v > 0.0 {
            self.idle_v = 0.0;
            self.pill = R::new(WIN_W / 2.0 - self.w.x / 2.0, self.mt.x, self.w.x, self.h.x.max(32.0));
        }
        self.dirty = true;
    }
    pub fn mouse_leave(&mut self) {
        if !self.hovered {
            return;
        }
        // stay-hidden mode: a short grace so the island doesn't vanish the instant the mouse slips off
        let grace = Instant::now() + Duration::from_millis(1500);
        self.peek_until = Some(self.peek_until.map(|t| t.max(grace)).unwrap_or(grace));
        self.hovered = false;
        self.mouse = None;
        self.hover_act = None;
        self.leave_at = Some(Instant::now() + Duration::from_millis(350));
        self.dirty = true;
    }
    pub fn cursor_is_button(&self) -> bool {
        matches!(self.hover_act, Some(a) if a.is_button() || a == Action::OpenApp)
    }
    pub fn down(&mut self, x: f32, y: f32) {
        self.press = Some(Press { x, y, moved: false, long: false, t0: Instant::now(), action: self.hit(x, y) });
    }
    /// returns an action to run, plus the fraction across its region (for seeking)
    pub fn up(&mut self, x: f32, y: f32, d: &Data, pin_forever: bool) -> Option<(Action, f32)> {
        let p = self.press.take()?;
        if let Some(a) = p.action.filter(|a| a.is_button()) {
            if self.hit(x, y) == Some(a) {
                let frac = self.region(a).map(|r| ((x - r.x) / r.w).clamp(0.0, 1.0)).unwrap_or(0.0);
                return Some((a, frac));
            }
            return None;
        }
        if p.long {
            return None;
        }
        let (dx, dy) = (x - p.x, y - p.y);
        if dx.abs() > 36.0 && dx.abs() > dy.abs() {
            if self.open {
                self.swipe_page(if dx < 0.0 { 1 } else { -1 }, d);
            } else {
                self.rot = if dx < 0.0 { self.rot + 1 } else { self.rot + 9 };
                self.dirty = true;
            }
        } else if dy < -28.0 && !pin_forever {
            self.pin(false, d);
            self.auto_close = None;
            self.notif = None;
            self.set_open(false, d);
        } else if dy > 28.0 {
            self.set_open(true, d);
        } else if !p.moved {
            if let Some(pid) = self.notif.as_ref().and_then(|n| n.claude).map(|c| c.0) {
                self.notif = None;
                self.dirty = true;
                if pid == 0 {
                    return None;
                }
                self.auto_close = None;
                self.set_open(true, d);
                self.show_chat();
                return Some((Action::ClaudeSel(pid), 0.0));
            } else if self.notif.is_some() {
                self.notif = None;
                self.set_open(true, d);
            } else if self.open {
                if p.action == Some(Action::OpenApp) {
                    return Some((Action::OpenApp, 0.0));
                }
            } else {
                self.set_open(true, d);
            }
        }
        self.dirty = true;
        None
    }
    pub fn wheel_h(&mut self, dir: i32, d: &Data) {
        if self.open {
            self.swipe_page(dir, d);
        } else {
            self.rot += 1;
            self.dirty = true;
        }
    }

    // ---------- per-frame update ----------
    /// Advances animations and timers. Returns (needs 60 fps, needs ambient ~30 fps, next deadline).
    pub fn update(&mut self, d: &Data, pin_forever: bool, cursor: Option<(f32, f32)>) -> (bool, bool, Option<Instant>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        // the island can shrink away from a cursor that is not moving
        if self.hovered {
            match cursor {
                Some((x, y)) if self.in_pill(x, y) => {}
                c => {
                    if std::env::var("CANOPY_DEBUG").is_ok() { logm(&format!("leave by check cursor={:?} pill={:?} open={}", c, self.pill, self.open)); }
                    self.mouse_leave()
                }
            }
        }
        if self.hold {
            self.leave_at = None;
            self.pin_close = None;
            self.auto_close = None;
        }
        // deadlines
        if self.leave_at.map(|t| now >= t).unwrap_or(false) {
            self.leave_at = None;
            if !pin_forever {
                if self.pinned {
                    self.pin_close = Some(now + Duration::from_secs(6));
                } else {
                    self.set_open(false, d);
                }
            }
        }
        if self.pin_close.map(|t| now >= t).unwrap_or(false) {
            self.pin_close = None;
            self.pin(false, d);
            self.set_open(false, d);
        }
        if self.auto_close.map(|t| now >= t).unwrap_or(false) {
            self.auto_close = None;
            if !self.pinned && !self.hovered {
                self.set_open(false, d);
            }
        }
        if self.notif.as_ref().map(|n| now >= n.until).unwrap_or(false) {
            self.notif = None;
            self.dirty = true;
        }
        if self.pop.as_ref().map(|p| now >= p.until + Duration::from_millis(320)).unwrap_or(false) {
            self.pop = None;
            self.dirty = true;
        }
        if let Some(p) = &mut self.press {
            if !p.moved && !p.long && p.action.map(|a| !a.is_button()).unwrap_or(true) && p.t0.elapsed() >= Duration::from_millis(500) {
                p.long = true;
                let v = !self.pinned;
                self.pin(v, d);
            }
        }
        if self.open {
            let list = pages(d);
            if !list.contains(&self.pg) {
                self.pg = list[0];
                self.dirty = true;
            }
        }
        // targets
        let items = self.items(d);
        let ov = d.ov_live().is_some();
        let (tw, th, trt, trb, tmt, tsh, view) = if self.open {
            (if self.in_chat(d) { 420.0 } else { 340.0 }, self.open_height(d), 30.0, 30.0, 10.0, 1.0, 1u8)
        } else if let Some(n) = &self.notif {
            (if n.call { 380.0 } else { 360.0 }, 0.0, 30.0, 30.0, 10.0, 1.0, 2u8)
        } else {
            let badge = Self::claude_badge(d) && !items.is_empty();
            let w = if ov {
                300.0
            } else if items.is_empty() && Self::claude_badge(d) {
                236.0
            } else {
                [210.0, 270.0, 330.0, 380.0, 420.0][items.len().min(4)] + if badge { 34.0 } else { 0.0 }
            };
            (w, 32.0, 0.0, 18.0, 0.0, 0.0, if ov { 4 } else { 3 })
        };
        let th = if view == 2 { self.notif_height_cached } else { th };
        if view != self.view {
            self.view = view;
            self.view_t0 = now;
        }
        self.w.set(tw);
        self.h.set(th);
        self.rt.set(trt);
        self.rb.set(trb);
        self.mt.set(tmt);
        self.shadow.set(tsh);
        let mut moving = false;
        for s in [&mut self.w, &mut self.h, &mut self.rt, &mut self.rb, &mut self.mt, &mut self.shadow] {
            moving |= s.step(dt);
        }
        // idle: hide the collapsed island after 10 s with nothing new (only music / clock on it)
        let busy = self.open || self.notif.is_some() || self.pinned || pin_forever || ov || self.pop.is_some() || items.iter().any(|i| *i != Item::Music) || self.hovered || !d.claude.is_empty();
        let sig = format!("{}|{}|{}", d.media.title, d.media.playing, d.media.active);
        if busy || sig != self.idle_sig {
            self.idle_sig = sig;
            self.idle_at = now;
        }
        let idle_due = self.idle_at + Duration::from_secs(d.s.idle_secs.max(1) as u64);
        let peeking = self.peek_until.map(|t| now < t).unwrap_or(false);
        let target = if d.s.stealth {
            // stay hidden; only a mouse flick (or using it) brings it out
            if self.hovered || self.open || self.hold || self.pinned || pin_forever || peeking { 0.0 } else { 1.0 }
        } else if !busy && d.s.idle_secs > 0 && now >= idle_due {
            1.0
        } else {
            0.0
        };
        if (self.idle_v - target).abs() > 0.001 {
            let step = dt / 0.5;
            self.idle_v = if target > self.idle_v { (self.idle_v + step).min(1.0) } else { (self.idle_v - step * 1.6).max(0.0) };
            moving = true;
        }
        let fading = now.duration_since(self.view_t0) < Duration::from_millis(220) || now.duration_since(self.pg_t0) < Duration::from_millis(280);
        let pop_anim = self.pop.as_ref().map(|p| now.duration_since(p.t0) < Duration::from_millis(320) || now >= p.until).unwrap_or(false);
        let fast = moving || fading || pop_anim;
        // ambient animation: equaliser bars, ringing call, indeterminate download bar
        let visible = self.idle_v < 0.99 && !self.hidden;
        let ambient = visible
            && ((!self.open && self.notif.is_none() && !ov && items.iter().take(4).any(|i| matches!(i, Item::Mic | Item::Music | Item::Call)))
                || (self.open && (((d.cx_wait||d.cx_busy) && matches!(self.pg,Pg::Media|Pg::Status)) || (self.pg == Pg::Media && d.media.playing) || self.pg == Pg::Call || self.pg == Pg::Dl))
                || self.notif.as_ref().map(|n| n.call && !n.missed).unwrap_or(false));
        // next timed event
        let mut next: Option<Instant> = None;
        let mut nx = |t: Option<Instant>| {
            if let Some(t) = t {
                next = Some(next.map(|n: Instant| n.min(t)).unwrap_or(t));
            }
        };
        nx(self.leave_at);
        nx(self.pin_close);
        nx(self.auto_close);
        nx(self.notif.as_ref().map(|n| n.until));
        nx(self.pop.as_ref().map(|p| p.until));
        nx(self.press.as_ref().filter(|p| !p.long && !p.moved).map(|p| p.t0 + Duration::from_millis(500)));
        if !busy && target == 0.0 {
            nx(Some(idle_due));
            nx(self.peek_until.filter(|t| *t > now));
        }
        nx(d.ov_live().map(|o| o.until));
        let spark = visible
            && ((!self.open && self.notif.is_none() && !ov && items.iter().take(4).any(|i| *i == Item::Claude))
                || (self.open && self.pg == Pg::Claude && d.claude_active())
                || self.notif.as_ref().map(|n| n.claude.map(|c| c.1).unwrap_or(false)).unwrap_or(false));
        if spark && !fast && !ambient {
            let step = 140u64;
            let ms = now_ms() as u64;
            let wait = step - ms % step;
            nx(Some(now + Duration::from_millis(wait + 2)));
            self.dirty = true;
        }
        if fast || ambient {
            self.dirty = true;
        }
        (fast, ambient, next)
    }

    fn open_height(&self, d: &Data) -> f32 {
        let content = match self.pg {
            Pg::Status => {
                let mut h = 6.0 + 45.0 + 16.0 + 12.0 + 18.0;
                h += d.bt.len().min(3) as f32 * 28.0;
                if d.stats.is_some() {
                    h += 12.0 + 16.0 + 9.0;
                }
                h
            }
            Pg::Claude if d.chat_session().is_some() => 340.0,
            Pg::Claude => {
                let n = d.claude.len().clamp(1, 3) as f32;
                (6.0 + 26.0 + n * 46.0).max(140.0)
            }
            _ => 140.0,
        };
        if self.pg==Pg::Codex {return 384.0;}
        (content + 32.0 + 12.0).max(184.0) + if matches!(self.pg,Pg::Media|Pg::Status){42.0}else{0.0}
    }

    // ---------- drawing ----------
    pub fn render(&mut self, d: &Data, g: &Gfx) {
        self.dirty = false;
        let (pw, ph) = self.px_size();
        if self.surf.as_ref().map(|s| s.w != pw as u32 || s.h != ph as u32).unwrap_or(true) {
            self.surf = g.surface(pw as u32, ph as u32);
        }
        let Some(surf) = self.surf.take() else { return };
        g.begin(&surf, self.scale);
        self.regions.clear();
        self.reply_rect = None;
        let now = Instant::now();
        let k = ease_in_out(self.idle_v);
        let (w, h) = (self.w.x.max(20.0), self.h.x.max(10.0));
        let p = R::new(WIN_W / 2.0 - w / 2.0, self.mt.x - 30.0 * k, w, h);
        self.pill = p;
        let alpha = 1.0 - k;
        if alpha < 0.02 {
            if d.s.stealth {
                // stay-hidden mode: nothing to hover at all, only a flick brings it back
                self.pill = R::new(-1000.0, 0.0, 0.0, 0.0);
            } else {
                // fully hidden: keep an invisible 3 px strip so moving the mouse to the top edge brings it back
                g.rect(R::new(WIN_W / 2.0 - 105.0, 0.0, 210.0, 3.0), C(0.0, 0.0, 0.0, 2.0 / 255.0));
                self.pill = R::new(WIN_W / 2.0 - 105.0, 0.0, 210.0, 4.0);
            }
        } else {
            if alpha < 1.0 {
                g.push_layer(None, alpha);
            }
            // soft shadow under the expanded island
            let sh = self.shadow.x.clamp(0.0, 1.0);
            if sh > 0.01 {
                for i in 0..9 {
                    let gr = i as f32 * 3.2;
                    let r = R::new(p.x - gr + 2.0, p.y + 8.0 - gr * 0.4 + i as f32 * 0.9, p.w - 4.0 + gr * 2.0, p.h + gr * 1.6);
                    g.rrect(r, 30.0 + gr, C(0.0, 0.0, 0.0, 0.032 * sh));
                }
            }
            // invisible but hit-testable bridge between the screen edge and a floating island,
            // so the mouse is not "lost" in the 10 px gap above it
            if p.y > 0.5 && (self.hovered || self.open) {
                g.rect(R::new(p.x + 12.0, 0.0, p.w - 24.0, p.y + 2.0), C(0.0, 0.0, 0.0, 2.0 / 255.0));
            }
            if let Some(geom) = g.pill_geom(p, self.rt.x, self.rb.x) {
                g.fill_geom(&geom, BLACK);
                if self.pinned {
                    g.stroke_geom(&geom, WHITE.a(0.18), 1.2);
                }
                let fade = ease_out(now.duration_since(self.view_t0).as_secs_f32() / 0.2);
                g.push_layer(Some(&geom), fade);
                match self.view {
                    1 => self.draw_open(d, g, p),
                    2 => self.draw_notif(d, g, p),
                    _ => self.draw_mini(d, g, p),
                }
                g.pop_layer();
            }
            self.draw_pop(g, p);
            if alpha < 1.0 {
                g.pop_layer();
            }
        }
        let (x, y) = self.px_pos();
        g.present(self.hwnd, &surf, x, y);
        self.surf = Some(surf);
        // notification height depends on text length; computed here where we can measure
        if let Some(n) = &self.notif {
            self.notif_height_cached = notif_height(g, n);
        }
    }

    fn draw_pop(&self, g: &Gfx, p: R) {
        let Some(pop) = &self.pop else { return };
        let now = Instant::now();
        let a = if now < pop.until { ease_out(now.duration_since(pop.t0).as_secs_f32() / 0.3) } else { 1.0 - ease_out(now.duration_since(pop.until).as_secs_f32() / 0.3) };
        if a <= 0.01 {
            return;
        }
        let r = R::new(WIN_W / 2.0 - 170.0, p.y + p.h + 8.0 - 8.0 * (1.0 - a), 340.0, 52.0);
        g.push_layer(None, a);
        for i in 0..6 {
            let gr = i as f32 * 3.0;
            g.rrect(R::new(r.x - gr + 4.0, r.y + 6.0 - gr * 0.3, r.w + gr * 2.0 - 8.0, r.h + gr * 1.4), 26.0 + gr, C(0.0, 0.0, 0.0, 0.035));
        }
        g.rrect(r, 26.0, BLACK);
        let mut x = r.x + 20.0;
        let cy = r.y + r.h / 2.0;
        g.icon(&pop.icon, x, cy - 10.0, 20.0);
        x += 32.0;
        let right = r.x + r.w - 20.0;
        let mut text_end = right;
        if let Some(lv) = pop.level {
            let vs = lv.to_string();
            let vw = g.measure(&vs, &f(12.0, 700)).max(26.0);
            g.text(&vs, R::new(right - vw, cy - 10.0, vw, 20.0), &f(12.0, 700), WHITE, Align::Rt);
            let bx = right - vw - 12.0 - 44.0;
            g.rrect(R::new(bx, cy - 2.5, 44.0, 5.0), 2.5, C::hex(0x333333));
            g.rrect(R::new(bx, cy - 2.5, 44.0 * (lv.min(100) as f32 / 100.0), 5.0), 2.5, pop.color);
            text_end = bx - 12.0;
        }
        g.text(&pop.text, R::new(x, cy - 10.0, text_end - x, 20.0), &LT, WHITE, Align::L);
        g.pop_layer();
    }

    // ----- collapsed -----
    fn mini_chunks(&self, d: &Data) -> Option<Vec<Chunk>> {
        if let Some(o) = d.ov_live() {
            return Some(match &o.kind {
                OvKind::Vol { v, mute } => vec![
                    Chunk::Icon(icons::speaker(*v, *mute), 18.0),
                    Chunk::VBar(if *mute { 0.0 } else { *v as f32 / 100.0 }, WHITE),
                    Chunk::Text { s: if *mute { "0".into() } else { v.to_string() }, ft: LT, c: WHITE, maxw: 40.0, flex: false, align: Align::Rt },
                ],
                OvKind::Bright(v) => vec![
                    Chunk::Icon(icons::sun(), 20.0),
                    Chunk::VBar(*v as f32 / 100.0, C::hex(0xffd60a)),
                    Chunk::Text { s: v.to_string(), ft: LT, c: WHITE, maxw: 40.0, flex: false, align: Align::Rt },
                ],
                OvKind::Key { name, on } => vec![
                    Chunk::Icon(icons::key(*on), 20.0),
                    Chunk::Text { s: d.t(name), ft: LT, c: WHITE, maxw: 160.0, flex: false, align: Align::L },
                    Chunk::Text { s: d.t(if *on { "on" } else { "off" }), ft: LT, c: if *on { GREEN } else { C::hex(0x8e8e93) }, maxw: 80.0, flex: false, align: Align::Rt },
                ],
            });
        }
        let it = self.items(d);
        if it.is_empty() {
            return None;
        }
        let compact = it.len() >= 2;
        let mut v = vec![];
        for (i, item) in it.iter().take(4).enumerate() {
            if i > 0 {
                v.push(Chunk::Sep);
            }
            self.item_chunks(*item, compact, d, &mut v);
        }
        if Self::claude_badge(d) {
            v.push(Chunk::Sep);
            v.push(Chunk::Spark(false, false));
        }
        Some(v)
    }
    fn item_chunks(&self, it: Item, compact: bool, d: &Data, v: &mut Vec<Chunk>) {
        let now = now_ms();
        let lt = |s: String, c: C| Chunk::Text { s, ft: LT, c, maxw: 90.0, flex: false, align: Align::L };
        match it {
            Item::Mic => {
                let m = d.mic.as_ref().unwrap();
                v.push(Chunk::Level(RED, 5));
                v.push(lt(fmt_long(now - m.since), RED));
            }
            Item::Call => {
                let m = d.mic.as_ref().unwrap();
                v.push(Chunk::Icon(icons::phone("#30d158"), 16.0));
                if !compact {
                    v.push(Chunk::Text { s: pretty_app(&m.app), ft: MT, c: WHITE, maxw: 90.0, flex: false, align: Align::L });
                }
                v.push(lt(fmt_long(now - m.since), GREEN));
                // you: deafened / muted / talking
                if d.deaf {
                    v.push(Chunk::Icon(icons::deaf("#ff453a"), 15.0));
                } else if d.muted {
                    v.push(Chunk::Icon(icons::mic_off("#ff453a"), 15.0));
                } else {
                    v.push(Chunk::Level(GREEN, 4));
                }
            }
            Item::Share => {
                let m = d.screen.as_ref().unwrap();
                let live = crate::src_priv::is_call_app(&m.app);
                if live {
                    v.push(Chunk::Live);
                } else {
                    v.push(Chunk::Icon(icons::share("#5e9eff"), 20.0));
                }
                if !compact && !live {
                    v.push(Chunk::Text { s: pretty_app(&m.app), ft: MT, c: WHITE, maxw: 100.0, flex: false, align: Align::L });
                }
                v.push(lt(fmt_long(now - m.since), if live { RED } else { SHARE_BLUE }));
            }
            Item::Dl => {
                let x = d.dl.as_ref().unwrap();
                v.push(Chunk::Icon(icons::download(), 20.0));
                if !compact {
                    v.push(Chunk::Text { s: x.name.clone(), ft: MT, c: WHITE, maxw: 999.0, flex: true, align: Align::L });
                }
                v.push(lt(if x.speed > 1024.0 { format!("{}/s", fmt_size(x.speed)) } else { fmt_size(x.size) }, BLUE));
            }
            Item::Cam => {
                v.push(Chunk::DotText(d.t("cam"), GREEN));
                if !compact {
                    let a = d.cam.as_ref().map(|c| pretty_app(&c.app)).unwrap_or_default();
                    v.push(Chunk::Text { s: a, ft: LT, c: WHITE.a(0.6), maxw: 110.0, flex: false, align: Align::L });
                }
            }
            Item::Timer => {
                let (end, total) = d.timer.unwrap();
                let rem = end - now;
                v.push(Chunk::Ring((rem as f32 / total.max(1) as f32).clamp(0.0, 1.0), ORANGE));
                v.push(lt(fmt_ms(rem), ORANGE));
            }
            Item::Sw => {
                v.push(Chunk::Icon(icons::stopwatch(), 20.0));
                v.push(lt(fmt_long(d.sw.ms()), BLUE));
            }
            Item::Claude => {
                let waiting = d.claude.iter().find(|c| c.waiting.is_some());
                let busy: Vec<&Claude> = d.claude.iter().filter(|c| c.busy).collect();
                if let Some(c) = waiting {
                    v.push(Chunk::Spark(false, true));
                    if !compact {
                        let s = if c.tool.is_empty() { "Needs you".to_string() } else { format!("Allow {}?", c.tool) };
                        v.push(Chunk::Text { s, ft: MT, c: WHITE, maxw: 999.0, flex: true, align: Align::L });
                    }
                    v.push(lt("Waiting".into(), AMBER));
                } else if let Some(c) = busy.iter().max_by_key(|c| c.since) {
                    v.push(Chunk::Spark(true, false));
                    if !compact {
                        let s = if busy.len() > 1 {
                            format!("{} sessions working", busy.len())
                        } else if c.tool.is_empty() {
                            "Thinking…".to_string()
                        } else if c.detail.is_empty() {
                            c.tool.clone()
                        } else {
                            format!("{} · {}", c.tool, c.detail)
                        };
                        v.push(Chunk::Text { s, ft: MT, c: WHITE, maxw: 999.0, flex: true, align: Align::L });
                    }
                    let since = busy.iter().map(|c| c.since).filter(|s| *s > 0).min().unwrap_or(now);
                    v.push(lt(fmt_long((now - since).max(0)), CLAUDE));
                }
            }
            Item::Music => {
                v.push(Chunk::Thumb);
                if !compact {
                    v.push(Chunk::Text { s: d.media.title.clone(), ft: MT, c: WHITE, maxw: 999.0, flex: true, align: Align::L });
                }
                v.push(Chunk::Wave(d.art.as_ref().map(|a| a.accent).unwrap_or(WAVE), 4, d.media.playing));
            }
        }
    }
    fn chunk_w(g: &Gfx, c: &Chunk) -> f32 {
        match c {
            Chunk::Icon(_, s) => *s,
            Chunk::Text { s, ft, maxw, .. } => g.measure(s, ft).min(*maxw),
            Chunk::Bars(_, n) | Chunk::Wave(_, n, _) => (*n as f32) * 4.0 - 2.0,
            Chunk::Thumb | Chunk::Ring(..) => 20.0,
            Chunk::Spark(..) => 18.0,
            Chunk::Level(_, n) => (*n as f32) * 4.0 - 2.0,
            Chunk::Live => 38.0,
            Chunk::DotText(s, _) => 14.0 + g.measure(s, &LT),
            Chunk::Sep => 1.0,
            Chunk::VBar(..) => 0.0,
        }
    }
    fn draw_mini(&self, d: &Data, g: &Gfx, p: R) {
        let row = R::new(p.x + 14.0, p.y, p.w - 28.0, 32.0);
        let Some(chunks) = self.mini_chunks(d) else {
            let s = if d.media.active {
                d.media.title.clone()
            } else if let Some(w) = &d.weather {
                format!("{}° {}  ·  {}", w.temp, crate::i18n::wx(&d.lang, w.code), d.clock())
            } else {
                d.clock()
            };
            if Self::claude_badge(d) {
                // spark on the left, the usual text centred in the rest
                draw_spark(g, row.x + 8.0, row.y + 16.0, 16.0, false, false);
                let left = row.x + 24.0;
                let avail = row.x + row.w - left;
                let tw = g.measure(&s, &MT).min(170.0).min(avail);
                g.text(&s, R::new(left + (avail - tw) / 2.0, p.y, tw + 1.0, 32.0), &MT, WHITE.a(0.9), Align::C);
                return;
            }
            let tw = g.measure(&s, &MT).min(170.0).min(row.w);
            g.text(&s, R::new(p.x + (p.w - tw) / 2.0, p.y, tw + 1.0, 32.0), &MT, WHITE.a(0.9), Align::C);
            return;
        };
        let gap = 8.0;
        let mut ws: Vec<f32> = chunks.iter().map(|c| Self::chunk_w(g, c)).collect();
        let flex: Vec<bool> = chunks.iter().map(|c| matches!(c, Chunk::Text { flex: true, .. } | Chunk::VBar(..))).collect();
        let n = chunks.len();
        let fixed: f32 = ws.iter().zip(&flex).filter(|(_, f)| !**f).map(|(w, _)| *w).sum();
        let nflex = flex.iter().filter(|f| **f).count();
        let free = row.w - fixed - gap * (n.saturating_sub(1)) as f32;
        let mut spacing = gap;
        if nflex > 0 {
            let each = (free / nflex as f32).max(0.0);
            for (i, f) in flex.iter().enumerate() {
                if *f {
                    ws[i] = ws[i].min(each).max(if matches!(chunks[i], Chunk::VBar(..)) { each } else { 0.0 });
                    if let Chunk::Text { .. } = chunks[i] {
                        ws[i] = each;
                    }
                }
            }
        } else if n > 1 {
            spacing = gap + free.max(0.0) / (n - 1) as f32;
        }
        // overflow: squeeze the widest text
        let total: f32 = ws.iter().sum::<f32>() + spacing * (n.saturating_sub(1)) as f32;
        if total > row.w + 0.5 {
            if let Some((i, _)) = ws.iter().enumerate().filter(|(i, _)| matches!(chunks[*i], Chunk::Text { .. })).max_by(|a, b| a.1.partial_cmp(b.1).unwrap()) {
                ws[i] = (ws[i] - (total - row.w)).max(10.0);
            }
        }
        let t = Instant::now().duration_since(self.view_t0).as_secs_f32() + (now_ms() % 100_000) as f32 / 1000.0;
        let cy = row.y + 16.0;
        let mut x = row.x;
        for (i, c) in chunks.iter().enumerate() {
            let w = ws[i];
            match c {
                Chunk::Icon(svg, s) => g.icon(svg, x, cy - s / 2.0, *s),
                Chunk::Text { s, ft, c, align, .. } => g.text(s, R::new(x, row.y, w + 0.5, 32.0), ft, *c, *align),
                Chunk::Bars(c, n) => {
                    let delays = [0.0, 0.1, 0.2, 0.3, 0.15, 0.25];
                    for b in 0..*n {
                        let hh = 4.0 + 12.0 * alternate(t, 0.6, delays[b % 6]);
                        g.rrect(R::new(x + b as f32 * 4.0, cy - hh / 2.0, 2.0, hh), 1.0, *c);
                    }
                }
                Chunk::Wave(c, n, play) => {
                    let bands = if d.s.viz { crate::src_viz::bands() } else { None };
                    for b in 0..*n {
                        let hh = wave_h(b, *n, *play, t, bands);
                        g.rrect(R::new(x + b as f32 * 4.0, cy - hh / 2.0, 2.0, hh), 1.0, *c);
                    }
                }
                Chunk::Thumb => {
                    let r = R::new(x, cy - 10.0, 20.0, 20.0);
                    match &d.art {
                        Some(a) => g.image_cover(&a.bmp, a.w, a.h, r, 6.0, 1.0, false),
                        None => g.rrect(r, 6.0, C::hex(0x222222)),
                    }
                }
                Chunk::Ring(fr, c) => g.ring(x + 10.0, cy, 8.0, 3.0, *fr, C::hex(0x333333), *c),
                Chunk::Spark(spin, wait) => draw_spark(g, x + 9.0, cy, 18.0, *spin, *wait),
                Chunk::Level(c, n) => draw_level(g, x, cy, *n, 16.0, *c, t),
                Chunk::Live => draw_live(g, x, cy, t),
                Chunk::DotText(s, c) => {
                    g.circle(x + 4.0, cy, 4.0, *c);
                    g.text(s, R::new(x + 14.0, row.y, w - 14.0 + 0.5, 32.0), &LT, WHITE, Align::L);
                }
                Chunk::Sep => g.rect(R::new(x, cy - 7.0, 1.0, 14.0), WHITE.a(0.15)),
                Chunk::VBar(fr, c) => {
                    g.rrect(R::new(x, cy - 2.5, w, 5.0), 2.5, WHITE.a(0.2));
                    if *fr > 0.0 {
                        g.rrect(R::new(x, cy - 2.5, (w * fr).max(5.0), 5.0), 2.5, *c);
                    }
                }
            }
            x += w + spacing;
        }
    }

    // ----- notification -----
    fn draw_notif(&mut self, _d: &Data, g: &Gfx, p: R) {
        let Some(n) = &self.notif else { return };
        let mut x = p.x + 18.0;
        let top = p.y + 14.0;
        let inner_h = p.h - 28.0;
        if n.call {
            let cx = x + 20.0;
            let cy = top + inner_h / 2.0;
            let col = if n.missed { RED } else { GREEN };
            let s = if n.missed { 1.0 } else { 1.0 + 0.14 * alternate(anim_t(), 0.5, 0.0) };
            if !n.missed {
                g.circle(cx, cy, 20.0 * s + 7.0 * (s - 1.0) / 0.14, GREEN.a(0.25 * (s - 1.0) / 0.14));
            }
            g.circle(cx, cy, 20.0 * s, col);
            g.icon(&icons::phone("#fff"), cx - 11.0, cy - 11.0, 22.0);
            x += 52.0;
        } else if let Some((_, ask)) = n.claude {
            let cx = x + 18.0;
            let cy = top + 18.0;
            g.circle(cx, cy, 18.0, if ask { AMBER.a(0.18) } else { CLAUDE.a(0.18) });
            if ask {
                draw_spark(g, cx, cy, 22.0, false, true);
            } else {
                g.icon(&icons::claude(CLAUDE_HEX), cx - 11.0, cy - 11.0, 22.0);
            }
            x += 46.0;
        }
        let w = p.x + p.w - 18.0 - x;
        let mut y = top;
        if !n.app.is_empty() {
            g.text(&n.app, R::new(x, y, w, 15.0), &f(11.0, 400), WHITE.a(0.55), Align::L);
            y += 18.0;
        }
        g.text(&n.title, R::new(x, y, w, 18.0), &f(13.0, 700), WHITE, Align::L);
        y += 20.0;
        if !n.body.is_empty() {
            g.text_lines(&n.body, R::new(x, y, w, 33.0), &f(12.0, 400), WHITE.a(0.75), Align::L, 2);
        }
    }

    // ----- expanded -----
    fn draw_open(&mut self, d: &Data, g: &Gfx, p: R) {
        let c = R::new(p.x + 18.0, p.y + 16.0, p.w - 36.0, p.h - 32.0 - 10.0);
        let t = Instant::now().duration_since(self.pg_t0).as_secs_f32();
        let k = ease_out(t / 0.26);
        let off = self.pg_dir * 28.0 * (1.0 - k);
        let saved = g.save();
        g.translate(off, 0.0);
        g.push_layer(None, k.max(0.01));
        match self.pg {
            Pg::Codex => self.pg_chat(d,g,c,&Claude{pid:u32::MAX,name:"Codex".into(),..Default::default()}),
            Pg::Media => {let body=self.codex_top(d,g,c);self.pg_media(d,g,body)},
            Pg::Timer => self.pg_timer(d, g, c),
            Pg::Sw => self.pg_sw(d, g, c),
            Pg::Call => self.pg_call(d, g, c),
            Pg::Share => self.pg_share(d, g, c),
            Pg::Dl => self.pg_dl(d, g, c),
            Pg::Claude => self.pg_claude(d, g, c),
            Pg::Status => {let body=self.codex_top(d,g,c);self.pg_status(d,g,body)},
        }
        g.pop_layer();
        g.restore(saved);
        // page dots
        let list = pages(d);
        if list.len() > 1 {
            let n = list.len() as f32;
            let total = n * 5.0 + (n - 1.0) * 5.0;
            let mut x = p.x + p.w / 2.0 - total / 2.0;
            let y = p.y + p.h - 14.0;
            for pg in &list {
                g.circle(x + 2.5, y, 2.5, if *pg == self.pg { WHITE } else { WHITE.a(0.25) });
                x += 10.0;
            }
        }
    }

    fn button(&mut self, g: &Gfx, a: Action, r: R, svg: &str, size: f32) {
        self.regions.push((r, a));
        let hov = self.hover_act == Some(a);
        let saved = g.save();
        if hov {
            g.scale_at(1.12, r.x + r.w / 2.0, r.y + r.h / 2.0);
        }
        g.push_layer(None, if hov { 1.0 } else { 0.9 });
        g.icon(svg, r.x + (r.w - size) / 2.0, r.y + (r.h - size) / 2.0, size);
        g.pop_layer();
        g.restore(saved);
    }
    fn pill_btn(&mut self, g: &Gfx, a: Action, x: f32, y: f32, label: &str, kind: u8) -> f32 {
        let ft = f(12.0, 600);
        let w = g.measure(label, &ft) + 32.0;
        let r = R::new(x, y, w, 30.0);
        self.regions.push((r, a));
        let hov = self.hover_act == Some(a);
        let (bg, fg) = match kind {
            1 => (C(1.0, 69.0 / 255.0, 58.0 / 255.0, if hov { 0.38 } else { 0.25 }), C::hex(0xff6961)),
            2 => (C(48.0 / 255.0, 209.0 / 255.0, 88.0 / 255.0, if hov { 0.38 } else { 0.25 }), C::hex(0x5dde85)),
            _ => (WHITE.a(if hov { 0.24 } else { 0.14 }), WHITE),
        };
        g.rrect(r, 15.0, bg);
        g.text(label, r, &ft, fg, Align::C);
        w
    }
    fn pill_btns(&mut self, g: &Gfx, c: R, y: f32, btns: &[(Action, String, u8)]) {
        let ft = f(12.0, 600);
        let total: f32 = btns.iter().map(|b| g.measure(&b.1, &ft) + 32.0).sum::<f32>() + 14.0 * (btns.len() as f32 - 1.0);
        let mut x = c.x + (c.w - total) / 2.0;
        for (a, l, k) in btns {
            x += self.pill_btn(g, *a, x, y, l, *k) + 14.0;
        }
    }

    fn pg_media(&mut self, d: &Data, g: &Gfx, c: R) {
        let has_art = d.art.is_some();
        let row_h = 56.0;
        let mut tx = c.x;
        if let Some(a) = &d.art {
            g.image_cover(&a.bmp, a.w, a.h, R::new(c.x, c.y, 56.0, 56.0), 12.0, 1.0, true);
            tx += 68.0;
        } else {
            g.rrect(R::new(c.x, c.y, 56.0, 56.0), 12.0, C::hex(0x1b1b1b));
            g.icon(&icons::music(), c.x + 16.0, c.y + 16.0, 24.0);
            tx += 68.0;
        }
        let _ = has_art;
        let wave_w = 18.0;
        let tw = c.x + c.w - wave_w - 12.0 - tx;
        let title = if d.media.active { if d.media.title.is_empty() { d.t("unknown") } else { d.media.title.clone() } } else { d.t("nothing") };
        let has_artist = !d.media.artist.is_empty();
        let ty = c.y + row_h / 2.0 - if has_artist { 19.0 } else { 9.0 };
        g.text(&title, R::new(tx, ty, tw, 18.0), &f(13.0, 700), WHITE, Align::L);
        if has_artist {
            g.text(&d.media.artist, R::new(tx, ty + 21.0, tw, 16.0), &f(12.0, 400), WHITE.a(0.6), Align::L);
        }
        self.regions.push((R::new(c.x, c.y, c.w - wave_w - 6.0, row_h), Action::OpenApp));
        // equaliser in the album colour
        let accent = d.art.as_ref().map(|a| a.accent).unwrap_or(WAVE);
        let t = anim_t();
        let wx = c.x + c.w - wave_w;
        let bands = if d.s.viz { crate::src_viz::bands() } else { None };
        for b in 0..5 {
            let hh = wave_h(b, 5, d.media.playing, t, bands);
            g.rrect(R::new(wx + b as f32 * 4.0, c.y + row_h / 2.0 - hh / 2.0, 2.0, hh), 1.0, accent);
        }
        // progress
        let py = c.y + row_h + 14.0;
        let mono = Font { size: 9.0, weight: 400, mono: true };
        let pos = d.media_pos();
        let dur = d.media.dur;
        let left = fmt_secs(pos);
        let right = if dur > 0.0 { format!("-{}", fmt_secs((dur - pos).max(0.0))) } else { String::new() };
        let lw = g.measure("00:00", &mono).max(g.measure(&left, &mono));
        let rw = g.measure("-00:00", &mono).max(g.measure(&right, &mono));
        g.text(&left, R::new(c.x, py, lw, 12.0), &mono, WHITE.a(0.6), Align::L);
        g.text(&right, R::new(c.x + c.w - rw, py, rw, 12.0), &mono, WHITE.a(0.6), Align::Rt);
        let track = R::new(c.x + lw + 8.0, py + 4.0, c.w - lw - rw - 16.0, 4.0);
        let hov = self.hover_act == Some(Action::Seek);
        let th = if hov { 6.0 } else { 4.0 };
        let tr = R::new(track.x, track.y + 2.0 - th / 2.0, track.w, th);
        g.rrect(tr, th / 2.0, WHITE.a(0.18));
        if dur > 0.0 {
            g.rrect(R::new(tr.x, tr.y, (tr.w * (pos / dur) as f32).clamp(0.0, tr.w), th), th / 2.0, C::hex(0xcfd3d6));
            if d.media.can_seek {
                self.regions.push((R::new(track.x, track.y - 6.0, track.w, 16.0), Action::Seek));
            }
        }
        // controls
        let cy = py + 12.0 + 14.0;
        let mid = c.x + c.w / 2.0;
        let play_svg = if d.media.playing { icons::pause() } else { icons::play() };
        self.button(g, Action::Prev, R::new(mid - 18.0 - 40.0 - 32.0, cy + 2.0, 32.0, 32.0), &icons::prev(), 24.0);
        self.button(g, Action::PlayPause, R::new(mid - 18.0, cy, 36.0, 36.0), &play_svg, 28.0);
        self.button(g, Action::Next, R::new(mid + 18.0 + 40.0, cy + 2.0, 32.0, 32.0), &icons::next(), 24.0);
    }

    fn pg_timer(&mut self, d: &Data, g: &Gfx, c: R) {
        let Some((end, total)) = d.timer else { return };
        let rem = end - now_ms();
        let y = c.y + 6.0;
        g.text(&d.t("timer"), R::new(c.x, y, 200.0, 16.0), &SUB, WHITE.a(0.6), Align::L);
        g.text(&fmt_ms(rem), R::new(c.x, y + 16.0, 220.0, 46.0), &f(34.0, 600), ORANGE, Align::L);
        g.ring(c.x + c.w - 32.0, y + 31.0, 28.0, 6.0, (rem as f32 / total.max(1) as f32).clamp(0.0, 1.0), C::hex(0x333333), ORANGE);
        self.pill_btns(g, c, y + 64.0 + 22.0, &[(Action::TimerAdd, d.t("addMin"), 0), (Action::TimerCancel, d.t("cancel"), 1)]);
    }
    fn pg_sw(&mut self, d: &Data, g: &Gfx, c: R) {
        let y = c.y + 6.0;
        g.text(&d.t("stopwatch"), R::new(c.x, y, 200.0, 16.0), &SUB, WHITE.a(0.6), Align::L);
        let ms = d.sw.ms();
        let s = format!("{}.{}", fmt_long(ms), (ms % 1000) / 100);
        g.text(&s, R::new(c.x, y + 16.0, c.w, 46.0), &f(34.0, 600), BLUE, Align::L);
        let running = d.sw.running;
        self.pill_btns(g, c, y + 64.0 + 22.0, &[(Action::SwToggle, d.t(if running { "swPause" } else { "swResume" }), if running { 0 } else { 2 }), (Action::SwReset, d.t("swReset"), 1)]);
    }
    fn pg_call(&mut self, d: &Data, g: &Gfx, c: R) {
        let Some(m) = &d.mic else { return };
        let y = c.y + 6.0;
        g.text(&d.t("call"), R::new(c.x, y, 200.0, 16.0), &SUB, WHITE.a(0.6), Align::L);
        g.text(&pretty_app(&m.app), R::new(c.x, y + 16.0, 200.0, 36.0), &f(26.0, 600), WHITE, Align::L);
        let (cx, cy) = (c.x + c.w - 27.0, y + 27.0);
        g.circle(cx, cy, 27.0, GREEN);
        g.icon(&icons::phone("#fff"), cx - 11.0, cy - 11.0, 22.0);
        let ry = y + 54.0 + 22.0;
        g.text(&fmt_long(now_ms() - m.since), R::new(c.x, ry, 200.0, 40.0), &f(30.0, 600), GREEN, Align::L);
        let mut x = c.x + c.w;
        if d.cam.is_some() {
            let s = d.t("cam");
            let w = g.measure(&s, &LT) + 14.0;
            x -= w;
            g.circle(x + 4.0, ry + 20.0, 4.0, GREEN);
            g.text(&s, R::new(x + 14.0, ry, w - 14.0, 40.0), &LT, WHITE, Align::L);
            x -= 10.0;
        }
        if d.screen.is_some() {
            x -= 38.0;
            draw_live(g, x, ry + 20.0, anim_t());
            x -= 12.0;
        }
        // you: deafened / muted (red chip) or your live mic level
        if d.deaf || d.muted {
            let (s, ic) = if d.deaf { ("Deafened", icons::deaf("#ff453a")) } else { ("Muted", icons::mic_off("#ff453a")) };
            let w = g.measure(s, &LT) + 34.0;
            x -= w;
            g.rrect(R::new(x, ry + 8.0, w, 24.0), 12.0, RED.a(0.18));
            g.icon(&ic, x + 8.0, ry + 13.0, 14.0);
            g.text(s, R::new(x + 26.0, ry, w - 26.0, 40.0), &LT, RED, Align::L);
        } else {
            x -= 30.0;
            draw_level(g, x, ry + 20.0, 8, 22.0, GREEN, anim_t());
        }
    }
    fn pg_share(&mut self, d: &Data, g: &Gfx, c: R) {
        let Some(m) = &d.screen else { return };
        let y = c.y + 6.0;
        g.text(&d.t("share"), R::new(c.x, y, 200.0, 16.0), &SUB, WHITE.a(0.6), Align::L);
        g.text(&pretty_app(&m.app), R::new(c.x, y + 16.0, 200.0, 36.0), &f(26.0, 600), WHITE, Align::L);
        let (cx, cy) = (c.x + c.w - 27.0, y + 27.0);
        g.circle(cx, cy, 27.0, C::hex(0x2563eb));
        g.icon(&icons::monitor(), cx - 13.0, cy - 13.0, 26.0);
        let ry = y + 54.0 + 22.0;
        let live = crate::src_priv::is_call_app(&m.app);
        g.text(&fmt_long(now_ms() - m.since), R::new(c.x, ry, 200.0, 40.0), &f(30.0, 600), if live { RED } else { SHARE_BLUE }, Align::L);
        if live {
            draw_live(g, c.x + c.w - 38.0, ry + 20.0, anim_t());
            if d.cam.is_some() {
                g.circle(c.x + c.w - 100.0, ry + 20.0, 4.0, GREEN);
                g.text(&d.t("cam"), R::new(c.x + c.w - 90.0, ry, 50.0, 40.0), &LT, WHITE, Align::L);
            }
        } else {
            g.text(&d.t("share"), R::new(c.x + c.w - 150.0, ry, 150.0, 40.0), &LT, WHITE.a(0.7), Align::Rt);
        }
    }
    fn pg_dl(&mut self, d: &Data, g: &Gfx, c: R) {
        let Some(x) = &d.dl else { return };
        let y = c.y + 6.0;
        g.text(&d.t("download"), R::new(c.x, y, 200.0, 16.0), &SUB, WHITE.a(0.6), Align::L);
        g.text(&x.name, R::new(c.x, y + 20.0, c.w, 20.0), &f(15.0, 600), WHITE, Align::L);
        let by = y + 40.0 + 18.0;
        g.rrect(R::new(c.x, by, c.w, 6.0), 3.0, WHITE.a(0.14));
        let k = alternate(anim_t(), 1.3, 0.0);
        g.clip(R::new(c.x, by, c.w, 6.0));
        g.rrect(R::new(c.x + c.w * 0.65 * k, by, c.w * 0.35, 6.0), 3.0, BLUE);
        g.unclip();
        let ry = by + 6.0 + 14.0;
        g.text(&fmt_size(x.size), R::new(c.x, ry, 150.0, 16.0), &LT, WHITE, Align::L);
        g.text(&format!("{}/s", fmt_size(x.speed)), R::new(c.x + c.w - 150.0, ry, 150.0, 16.0), &LT, BLUE, Align::Rt);
    }
    fn pg_claude(&mut self, d: &Data, g: &Gfx, c: R) {
        if let Some(s) = d.chat_session().cloned() {
            return self.pg_chat(d, g, c, &s);
        }
        let now = now_ms();
        let y = c.y + 2.0;
        g.icon(&icons::claude(CLAUDE_HEX), c.x, y, 18.0);
        g.text("Claude Code", R::new(c.x + 26.0, y, 160.0, 18.0), &f(13.0, 700), WHITE, Align::L);
        let nb = d.claude.iter().filter(|x| x.busy).count();
        let nw = d.claude.iter().filter(|x| x.waiting.is_some()).count();
        let summary = if nw > 0 {
            format!("{nw} waiting on you")
        } else if nb > 0 {
            format!("{nb} working")
        } else if d.claude.is_empty() {
            "Not running".into()
        } else {
            "All done".into()
        };
        g.text(&summary, R::new(c.x + c.w - 160.0, y, 160.0, 18.0), &SUB, if nw > 0 { AMBER } else if nb > 0 { CLAUDE } else { WHITE.a(0.6) }, Align::Rt);
        let mut list: Vec<&Claude> = d.claude.iter().collect();
        // waiting first, then working, then the most recently finished
        list.sort_by_key(|x| (if x.waiting.is_some() { 0 } else if x.busy { 1 } else { 2 }, -(x.since.max(x.done_at))));
        let mut ry = y + 28.0;
        if list.is_empty() {
            g.text("Start claude in a terminal and it shows up here.", R::new(c.x, ry + 10.0, c.w, 18.0), &SUB, WHITE.a(0.6), Align::L);
            return;
        }
        for s in list.into_iter().take(3) {
            let row = R::new(c.x - 8.0, ry - 4.0, c.w + 16.0, 42.0);
            let act = Action::ClaudeSel(s.pid);
            self.regions.push((row, act));
            if self.hover_act == Some(act) {
                g.rrect(row, 12.0, WHITE.a(0.07));
            }
            let cy = ry + 17.0;
            if s.waiting.is_some() {
                draw_spark(g, c.x + 10.0, cy, 20.0, false, true);
            } else if s.busy {
                draw_spark(g, c.x + 10.0, cy, 20.0, true, false);
            } else {
                g.circle(c.x + 10.0, cy, 10.0, GREEN.a(0.16));
                g.icon(&icons::check("#30d158"), c.x + 3.0, cy - 7.0, 14.0);
            }
            let tx = c.x + 30.0;
            let right_w = 70.0;
            g.text(&s.title(), R::new(tx, ry, c.w - 30.0 - right_w - 8.0, 17.0), &f(12.5, 600), WHITE, Align::L);
            let (rt, rc) = if s.waiting.is_some() {
                ("Waiting".to_string(), AMBER)
            } else if s.busy {
                (fmt_long((now - s.since).max(0)), CLAUDE)
            } else if s.done_at > 0 {
                (ago(now - s.done_at), WHITE.a(0.5))
            } else {
                ("Idle".to_string(), WHITE.a(0.5))
            };
            g.text(&rt, R::new(c.x + c.w - right_w, ry, right_w, 17.0), &f(12.0, 600), rc, Align::Rt);
            let sub = if let Some(w) = &s.waiting {
                w.clone()
            } else if s.busy {
                let what = if s.tool.is_empty() { "Thinking…".to_string() } else if s.detail.is_empty() { s.tool.clone() } else { format!("{} · {}", s.tool, s.detail) };
                if s.tools > 1 { format!("{what}  ·  {} steps", s.tools) } else { what }
            } else if !s.last.is_empty() {
                s.last.clone()
            } else if !s.project.is_empty() && s.project != s.title() {
                format!("{} · your turn", s.project)
            } else {
                "Your turn".into()
            };
            g.text(&sub, R::new(tx, ry + 18.0, c.w - 30.0, 16.0), &f(11.5, 400), if s.waiting.is_some() { AMBER } else { WHITE.a(0.6) }, Align::L);
            ry += 46.0;
        }
    }

    /// one session's conversation: session tabs on top, messages, live status at the bottom
    fn codex_top(&mut self,d:&Data,g:&Gfx,c:R)->R {
        let row=R::new(c.x,c.y-4.0,c.w,36.0);
        self.regions.push((row,Action::Codex));
        let k=(now_ms() as f64/175.0).sin() as f32;
        let y=c.y-3.0+if d.cx_wait || d.cx_busy {2.0*k}else{0.0};
        if let Some(a)=&d.pet {g.image_cover(&a.bmp,a.w,a.h,R::new(c.x,y,34.0,34.0),6.0,1.0,false);}
        if d.cx_wait {
            g.circle(c.x+29.0,y+6.0,6.0,RED);
            g.text("!",R::new(c.x+23.0,y-1.0,12.0,14.0),&f(10.0,800),WHITE,Align::C);
        }
        let label=if d.cx_wait {"Codex needs approval"}else if d.cx_busy {"Codex is thinking…"}else{"Ask Codex"};
        g.text(label,R::new(c.x+40.0,row.y,c.w-72.0,row.h),&f(13.0,600),if d.cx_wait{AMBER}else{WHITE},Align::L);
        g.text("›",R::new(c.x+c.w-24.0,row.y,24.0,row.h),&f(21.0,600),BLUE,Align::C);
        g.rect(R::new(c.x,c.y+35.0,c.w,1.0),WHITE.a(0.13));
        R::new(c.x,c.y+42.0,c.w,c.h-42.0)
    }

    fn pg_chat(&mut self, d: &Data, g: &Gfx, c: R, s: &Claude) {
        let now = now_ms();
        let top = c.y - 2.0;
        let cx=self.pg==Pg::Codex;
        let back_action=if cx && !d.picker{Action::Codex}else if cx{Action::CodexBack}else{Action::ClaudeBack};
        let back = R::new(c.x - 6.0, top, 26.0, 26.0);
        self.regions.push((back, back_action));
        let hb = self.hover_act == Some(back_action);
        if hb {
            g.circle(back.x + 13.0, back.y + 13.0, 13.0, WHITE.a(0.12));
        }
        g.text("‹", R::new(back.x, back.y - 2.0, back.w, back.h), &f(20.0, 500), WHITE.a(if hb { 1.0 } else { 0.75 }), Align::C);
        let sy = c.y+c.h-16.0;
        if cx {
            if let Some(a)=&d.pet {g.image_cover(&a.bmp,a.w,a.h,R::new(c.x+24.0,top-4.0,34.0,34.0),6.0,1.0,false);}
            let heading=if d.picker {"Codex chats"}else{d.selected.as_ref().map_or("Island chat",|t|t.title.as_str())};
            g.text(heading,R::new(c.x+64.0,top,c.w-68.0,26.0),&f(14.0,700),WHITE,Align::L);
            if d.picker {
                let mut row=|y:f32,label:&str,act:Action,color:C|{
                    let rect=R::new(c.x,y,c.w,35.0);
                    self.regions.push((rect,act));
                    g.rrect(rect,10.0,if self.hover_act==Some(act){C::hex(0x303746)}else{C::hex(0x191b20)});
                    g.text(label,R::new(c.x+12.0,y,c.w-44.0,35.0),&f(12.5,600),color,Align::L);
                    g.text("›",R::new(c.x+c.w-29.0,y,24.0,35.0),&f(18.0,600),BLUE,Align::C);
                };
                row(top+35.0,"Island chat · Message Codex",Action::ChooseChat(usize::MAX),BLUE);
                for (j,t) in d.threads.iter().skip(d.offset).take(6).enumerate(){
                    row(top+77.0+j as f32*39.0,&t.title,Action::ChooseChat(d.offset+j),WHITE);
                }
                let count=d.threads.len();
                let label=if count==0 {"No saved chats yet".into()}else{format!("{}–{} of {}",d.offset+1,(d.offset+6).min(count),count)};
                g.text(&label,R::new(c.x,sy-4.0,c.w,24.0),&f(12.0,500),WHITE.a(0.65),Align::C);
                for (enabled,x,label,next) in [(d.offset>0,c.x,"‹ Previous",d.offset.saturating_sub(6)),(d.offset+6<count,c.x+c.w-90.0,"Next ›",d.offset+6)]{
                    if enabled {
                        let rect=R::new(x,sy-6.0,90.0,28.0);
                        self.regions.push((rect,Action::ChatPage(next)));
                        g.text(label,rect,&f(12.0,600),BLUE,Align::C);
                    }
                }
                return;
            }
            let status=if d.cx_wait{"Approval needed · Review in Codex"}else if d.cx_busy{"Waiting for Codex…"}else{"Enter to send · Esc to cancel"};
            g.text(status,R::new(c.x,sy,c.w,16.0),&f(11.5,500),if d.cx_wait{AMBER}else{BLUE},Align::L);
        }else{
        // terminal button
        let tf = f(11.5, 600);
        let tl = "Terminal ↗";
        let tw = g.measure(tl, &tf) + 22.0;
        let tr = R::new(c.x + c.w - tw, top + 1.0, tw, 24.0);
        let ta = Action::ClaudeFocus(s.pid);
        self.regions.push((tr, ta));
        g.rrect(tr, 12.0, CLAUDE.a(if self.hover_act == Some(ta) { 0.38 } else { 0.22 }));
        g.text(tl, tr, &tf, C::hex(0xf2a688), Align::C);
        // session tabs: the box to pick which conversation to watch
        let mut x = c.x + 26.0;
        let end = tr.x - 8.0;
        let mut list: Vec<&Claude> = d.claude.iter().collect();
        list.sort_by_key(|x| x.pid != s.pid); // the open one always fits
        let mut drawn: Vec<(R, &Claude)> = vec![];
        for o in list {
            let label = o.title();
            let dot = o.busy || o.waiting.is_some();
            let lw = g.measure(&label, &tf).min(96.0);
            let w = lw + 20.0 + if dot { 10.0 } else { 0.0 };
            if x + w > end {
                break;
            }
            drawn.push((R::new(0.0, top + 1.0, w, 24.0), o));
            x += w + 6.0;
        }
        // keep the original order on screen
        drawn.sort_by_key(|(_, o)| d.claude.iter().position(|q| q.pid == o.pid).unwrap_or(0));
        let mut x = c.x + 26.0;
        for (r, o) in drawn {
            let r = R::new(x, r.y, r.w, r.h);
            let a = Action::ClaudeSel(o.pid);
            self.regions.push((r, a));
            let sel = o.pid == s.pid;
            let hov = self.hover_act == Some(a);
            g.rrect(r, 12.0, WHITE.a(if sel { 0.24 } else if hov { 0.13 } else { 0.07 }));
            let mut lx = r.x + 10.0;
            if o.busy || o.waiting.is_some() {
                g.circle(lx + 3.0, r.y + 12.0, 3.5, if o.waiting.is_some() { AMBER } else { CLAUDE });
                lx += 10.0;
            }
            g.text(&o.title(), R::new(lx, r.y, r.x + r.w - 10.0 - lx, r.h), &tf, if sel { WHITE } else { WHITE.a(0.7) }, Align::L);
            x += r.w + 6.0;
        }
        // live status line
        let sy = c.y + c.h - 16.0;
        let (st, sc) = if let Some(w) = &s.waiting {
            (w.clone(), AMBER)
        } else if s.busy {
            let what = if s.tool.is_empty() { "Thinking…".to_string() } else if s.detail.is_empty() { s.tool.clone() } else { format!("{} · {}", s.tool, s.detail) };
            (what, CLAUDE)
        } else if s.done_at > 0 {
            (format!("Your turn · finished {}", ago(now - s.done_at)), WHITE.a(0.5))
        } else {
            ("Your turn".into(), WHITE.a(0.5))
        };
        let mut sx = c.x;
        if s.busy || s.waiting.is_some() {
            draw_spark(g, sx + 7.0, sy + 8.0, 14.0, s.busy && s.waiting.is_none(), s.waiting.is_some());
            sx += 20.0;
        }
        let el = if s.busy { fmt_long((now - s.since).max(0)) } else { String::new() };
        let elw = if el.is_empty() { 0.0 } else { g.measure(&el, &f(11.5, 600)) + 8.0 };
        g.text(&st, R::new(sx, sy, c.x + c.w - elw - sx, 16.0), &f(11.5, 500), sc, Align::L);
        if !el.is_empty() {
            g.text(&el, R::new(c.x + c.w - elw, sy, elw, 16.0), &f(11.5, 600), CLAUDE, Align::Rt);
        }
        }
        // reply field: tapping it opens a real text box right on top of it
        let saved=cx && d.selected.is_some();
        let fr = R::new(c.x, sy - 40.0, c.w, 32.0);
        {
        let ra = Action::ClaudeReply(s.pid);
        if !cx || (!d.cx_busy && !d.loading) {self.regions.push((fr, ra));}
        self.reply_rect = Some(fr);
        let hov = self.hover_act == Some(ra);
        g.rrect(fr, 16.0, if hov { C::hex(0x363638) } else { C::hex(0x2c2c2e) });
        g.text(&if cx && d.cx_busy {"Waiting for Codex…".into()}else if cx && d.loading {"Loading chat…".into()}else{format!("Message {}…",s.title())}, R::new(fr.x + 14.0, fr.y, fr.w - 60.0, fr.h), &f(12.5, 400), WHITE.a(0.45), Align::L);
        g.circle(fr.x + fr.w - 17.0, fr.y + 16.0, 12.0, (if cx {BLUE}else{CLAUDE}).a(if hov { 1.0 } else { 0.8 }));
        g.text("↑", R::new(fr.x + fr.w - 29.0, fr.y + 1.0, 24.0, 30.0), &f(14.0, 700), WHITE, Align::C);
        }
        // messages, newest at the bottom
        let area = R::new(c.x, top + 34.0, c.w, fr.y - 8.0 - (top + 34.0));
        let ft = f(12.0, 400);
        let lh = 16.0;
        let messages=if saved{&d.history}else if cx {&d.cx_chat}else{&d.chat};
        if messages.is_empty() || (!cx && d.chat_sid != s.sid) {
            let t = if saved {if d.loading {"Loading…"}else{"No messages found"}}else if cx {"Ask Codex anything"}else if d.chat_sid != s.sid { "Loading…" } else { "No messages yet" };
            g.text(t, area, &SUB, WHITE.a(0.5), Align::C);
            self.chat_max = 0.0;
            return;
        }
        let bub_max = area.w * 0.8;
        let heights: Vec<f32> = messages
            .iter()
            .map(|m| match m.kind {
                0 => g.line_count(&m.text, bub_max - 20.0, &ft).clamp(1, if cx{4096}else{6}) as f32 * lh + 12.0,
                1 => g.line_count(&m.text, area.w - 20.0, &ft).clamp(1, if cx {4096}else{12}) as f32 * lh,
                _ => 16.0,
            })
            .collect();
        let gap = 10.0;
        let total: f32 = heights.iter().sum::<f32>() + gap * heights.len().saturating_sub(1) as f32;
        self.chat_max = (total - area.h).max(0.0);
        self.chat_scroll = self.chat_scroll.clamp(0.0, self.chat_max);
        g.clip(area);
        let mut y = area.y + area.h + self.chat_scroll;
        for (m, h) in messages.iter().zip(&heights).rev() {
            y -= h;
            if y + h < area.y {
                break;
            }
            if y < area.y + area.h {
                match m.kind {
                    0 => {
                        let one = g.measure(&m.text, &ft);
                        let bw = if m.text.contains('\n') { bub_max } else { (one + 22.0).min(bub_max) };
                        let r = R::new(area.x + area.w - bw, y, bw, *h);
                        g.rrect(r, 13.0, C::hex(0x2c2c2e));
                        g.text_lines(&m.text, R::new(r.x + 11.0, r.y + 6.0, bw - 20.0, h - 12.0), &ft, WHITE, Align::L, 6);
                    }
                    1 => {
                        if cx {g.circle(area.x+6.0,y+8.0,4.0,BLUE);}else{g.icon(&icons::claude(CLAUDE_HEX), area.x, y + 2.0, 12.0);}
                        g.text_lines(&m.text, R::new(area.x + 20.0, y, area.w - 20.0, *h), &ft, WHITE.a(0.92), Align::L, if cx{15}else{12});
                    }
                    _ => {
                        g.circle(area.x + 6.0, y + 8.0, 2.5, WHITE.a(0.3));
                        let t = if m.n > 1 { format!("{} steps · {}", m.n, m.text) } else { m.text.clone() };
                        g.text(&t, R::new(area.x + 20.0, y, area.w - 20.0, 16.0), &f(11.0, 400), WHITE.a(0.45), Align::L);
                    }
                }
            }
            y -= gap;
        }
        g.unclip();
        // soft edge at the top when there is more above
        if self.chat_max > 0.0 && self.chat_scroll < self.chat_max {
            for i in 0..8 {
                g.rect(R::new(area.x, area.y + i as f32 * 2.0, area.w, 2.0), C(0.0, 0.0, 0.0, 0.9 - i as f32 * 0.11));
            }
        }
    }

    fn pg_status(&mut self, d: &Data, g: &Gfx, c: R) {
        let y = c.y + 6.0;
        g.text(&d.clock(), R::new(c.x, y, 200.0, 46.0), &f(34.0, 600), WHITE, Align::L);
        g.text(&crate::app::fmt_date(&d.locale, &d.lang), R::new(c.x, y + 46.0, 210.0, 16.0), &SUB, WHITE.a(0.6), Align::L);
        if let Some((lvl, chg)) = d.bat {
            let col = if chg { C::hex(0x34c759) } else if lvl <= 20 { RED } else { WHITE };
            let s = format!("{}{}%", if chg { "⚡ " } else { "" }, lvl);
            g.text(&s, R::new(c.x + c.w - 120.0, y + 6.0, 120.0, 30.0), &f(22.0, 600), col, Align::Rt);
            g.text(&d.t(if chg { "charging" } else { "onBattery" }), R::new(c.x + c.w - 140.0, y + 38.0, 140.0, 16.0), &SUB, WHITE.a(0.6), Align::Rt);
        }
        let mut ry = y + 62.0 + 12.0;
        let wx = match &d.weather {
            Some(w) => format!("{}° {}", w.temp, crate::i18n::wx(&d.lang, w.code)),
            None => "—".into(),
        };
        g.text(&wx, R::new(c.x, ry, 150.0, 18.0), &LT, WHITE, Align::L);
        match &d.wifi {
            Some(w) if w.connected => {
                let tw = g.measure(&w.ssid, &LT).min(110.0);
                g.text(&w.ssid, R::new(c.x + c.w - tw, ry, tw + 0.5, 18.0), &LT, WHITE.a(0.9), Align::Rt);
                let bx = c.x + c.w - tw - 6.0 - 16.0;
                for i in 0..4 {
                    let hh = 3.0 + i as f32 * 3.5;
                    let on = w.signal as f32 >= (i + 1) as f32 * 25.0 - 12.0;
                    g.rrect(R::new(bx + i as f32 * 4.0, ry + 15.0 - hh, 3.0, hh), 1.0, if on { WHITE } else { C::hex(0x444444) });
                }
            }
            _ => {
                let on = d.online.unwrap_or(true);
                let s = d.t(if on { "online" } else { "offline" });
                let tw = g.measure(&s, &LT);
                g.text(&s, R::new(c.x + c.w - tw, ry, tw + 0.5, 18.0), &LT, WHITE, Align::Rt);
                g.circle(c.x + c.w - tw - 10.0, ry + 9.0, 4.0, if on { GREEN } else { RED });
            }
        }
        ry += 18.0;
        for b in d.bt.iter().take(3) {
            ry += 10.0;
            g.icon(&icons::bt(), c.x, ry - 1.0, 20.0);
            g.text(&b.name, R::new(c.x + 26.0, ry, 170.0, 18.0), &LT, WHITE, Align::L);
            match b.level {
                Some(l) => {
                    let s = format!("{l}%");
                    g.text(&s, R::new(c.x + c.w - 34.0, ry, 34.0, 18.0), &LT, WHITE, Align::Rt);
                    let bx = c.x + c.w - 34.0 - 6.0 - 60.0;
                    g.rrect(R::new(bx, ry + 6.5, 60.0, 5.0), 2.5, WHITE.a(0.2));
                    g.rrect(R::new(bx, ry + 6.5, 60.0 * l.min(100) as f32 / 100.0, 5.0), 2.5, if l <= 20 { RED } else { GREEN });
                }
                None => g.text(&d.t("wifiOn"), R::new(c.x + c.w - 120.0, ry, 120.0, 18.0), &SUB, WHITE.a(0.6), Align::Rt),
            }
            ry += 18.0;
        }
        if let Some((cpu, ram)) = d.stats {
            ry += 12.0;
            let colw = (c.w - 16.0) / 2.0;
            for (i, (lab, v, warn)) in [(d.t("cpu"), cpu, 85), (d.t("ram"), ram, 90)].into_iter().enumerate() {
                let x = c.x + i as f32 * (colw + 16.0);
                g.text(&lab, R::new(x, ry, colw, 16.0), &SUB, WHITE.a(0.6), Align::L);
                g.text(&format!("{v}%"), R::new(x, ry, colw, 16.0), &SUB, WHITE.a(0.6), Align::Rt);
                g.rrect(R::new(x, ry + 20.0, colw, 5.0), 2.5, WHITE.a(0.2));
                g.rrect(R::new(x, ry + 20.0, colw * v.min(100) as f32 / 100.0, 5.0), 2.5, if v > warn { RED } else { WHITE });
            }
        }
    }
}

pub fn pages(d: &Data) -> Vec<Pg> {
    let mut p = vec![];
    if d.media.active {
        p.push(Pg::Media);
    }
    if d.in_call() {
        p.push(Pg::Call);
    }
    if d.screen.is_some() {
        p.push(Pg::Share);
    }
    if d.dl.is_some() {
        p.push(Pg::Dl);
    }
    if d.timer.is_some() {
        p.push(Pg::Timer);
    }
    if d.sw.active {
        p.push(Pg::Sw);
    }
    if !d.claude.is_empty() {
        // working or waiting: put it first unless music is playing
        if d.claude_active() && !(d.media.active && d.media.playing) {
            p.insert(0, Pg::Claude);
        } else {
            p.push(Pg::Claude);
        }
    }
    p.push(Pg::Status);
    p.push(Pg::Codex);
    p
}

/// Claude's spark. Working: it turns in steps like the terminal spinner. Waiting: it pulses amber.
fn draw_spark(g: &Gfx, cx: f32, cy: f32, size: f32, spin: bool, wait: bool) {
    let step = (now_ms() / 140) as i64;
    let saved = g.save();
    if spin {
        g.rotate_at((step % 12) as f32 * 15.0, cx, cy);
        let k = [1.0, 0.94, 0.88, 0.84, 0.88, 0.94][(step % 6) as usize];
        g.scale_at(k, cx, cy);
    } else if wait {
        let k = 0.86 + 0.14 * ((step % 8) as f32 / 4.0 - 1.0).abs();
        g.scale_at(k, cx, cy);
    }
    let col = if wait { "#ffb340" } else { CLAUDE_HEX };
    g.icon(&icons::claude(col), cx - size / 2.0, cy - size / 2.0, size);
    g.restore(saved);
}

fn ago(ms: i64) -> String {
    let m = ms / 60_000;
    if m < 1 {
        "just now".into()
    } else if m < 60 {
        format!("{m}m ago")
    } else if m < 24 * 60 {
        format!("{}h ago", m / 60)
    } else {
        format!("{}d ago", m / 1440)
    }
}

fn anim_t() -> f32 {
    (now_ms() % 600_000) as f32 / 1000.0
}

fn notif_height(g: &Gfx, n: &NotifView) -> f32 {
    let w = if n.call { 380.0 - 36.0 - 52.0 } else if n.claude.is_some() { 360.0 - 36.0 - 46.0 } else { 360.0 - 36.0 };
    let mut h = 28.0;
    if !n.app.is_empty() {
        h += 18.0;
    }
    h += 20.0;
    if !n.body.is_empty() {
        let lines = g.line_count(&n.body, w, &f(12.0, 400)).min(2);
        h += 16.5 * lines as f32;
    }
    if n.call {
        h = h.max(68.0);
    }
    if n.claude.is_some() {
        h = h.max(66.0);
    }
    h.max(64.0)
}

/// live mic level: n bars shaped like a little peak, jittered so they look alive while you talk
fn draw_level(g: &Gfx, x: f32, cy: f32, n: usize, hmax: f32, c: C, t: f32) {
    let lvl = crate::src_priv::mic_level();
    for b in 0..n {
        let mid = (n as f32 - 1.0) / 2.0;
        let shape = 1.0 - ((b as f32 - mid).abs() / (mid + 1.0)) * 0.55;
        let jit = 0.75 + 0.25 * ((t * 9.0 + b as f32 * 1.7).sin() * 0.5 + 0.5);
        let hh = (3.0 + (hmax - 3.0) * (lvl * 1.3).min(1.0) * shape * jit).max(3.0);
        g.rrect(R::new(x + b as f32 * 4.0, cy - hh / 2.0, 2.0, hh), 1.0, if lvl < 0.04 { c.a(0.45) } else { c });
    }
}
/// red LIVE badge with a breathing dot
fn draw_live(g: &Gfx, x: f32, cy: f32, t: f32) {
    g.rrect(R::new(x, cy - 9.0, 38.0, 18.0), 5.0, RED);
    let k = 0.55 + 0.45 * (t * 3.2).sin().abs();
    g.circle(x + 8.0, cy, 3.0, WHITE.a(k));
    g.text("LIVE", R::new(x + 13.0, cy - 9.0, 24.0, 18.0), &f(10.0, 800), WHITE, Align::L);
}

/// equaliser bar height: the real music (bass on the left) when we can hear it, else the idle animation
fn wave_h(b: usize, n: usize, play: bool, t: f32, bands: Option<[f32; 4]>) -> f32 {
    if !play {
        return 4.0;
    }
    match bands {
        Some(v) => 3.0 + 13.0 * v[(b * 4 / n.max(1)).min(3)],
        None => {
            let delays = [0.0, 0.1, 0.25, 0.4, 0.15];
            4.0 + 12.0 * alternate(t, 0.7, delays[b % 5])
        }
    }
}

#[cfg(test)]
#[test]
#[ignore]
fn island_codex_preview() {
    unsafe {let _=windows::Win32::System::Com::CoInitializeEx(None,windows::Win32::System::Com::COINIT_MULTITHREADED);}
    let g=Gfx::new().unwrap();
    let mut d=Data::new(Default::default());
    d.pet=g.load_art(include_bytes!("../assets/codex.png"));
    assert!(d.pet.is_some());
    d.media.active=true;
    d.media.title="Night Drive".into();
    d.media.artist="Local player".into();
    let mut i=Island::new(HWND::default(),RECT::default(),1.0);
    i.open=true;
    i.pg_t0=Instant::now()-Duration::from_secs(1);
    for (pg,w,h,path) in [(Pg::Media,340.,226.,"../media.png"),(Pg::Codex,420.,384.,"../chat.png"),(Pg::Codex,420.,384.,"../picker.png")]{
        i.pg=pg;
        d.picker=path.ends_with("picker.png");
        if d.picker {
            d.threads=["CanopyWin Discord presence","Update the music controls","Add a notification animation","Review the chat layout","Fix the volume indicator","Test the Windows build","Earlier conversation"].iter().enumerate().map(|(i,t)|crate::codex_chat::Thread{id:i.to_string(),title:t.to_string(),path:Default::default()}).collect();
        }
        if pg==Pg::Codex && !d.picker {
            d.selected=Some(crate::codex_chat::Thread{id:"sample".into(),title:"CanopyWin Discord presence".into(),path:Default::default()});
            d.history=vec![crate::model::ChatMsg{kind:0,text:"Can we change the background?".into(),n:1},crate::model::ChatMsg{kind:1,text:"Yes. What color would you like?".into(),n:1}];
        }
        i.regions.clear();
        i.reply_rect=None;
        d.cx_wait=pg==Pg::Media;
        let surface=g.surface(w as u32,h as u32).unwrap();
        g.begin(&surface,1.0);
        let rect=R::new(0.,0.,w,h);
        g.rrect(rect,30.,BLACK);
        i.draw_open(&d,&g,rect);
        g.end();
        g.save_png(&surface,path).unwrap();
        if pg==Pg::Media {assert_eq!(i.hit(100.,24.),Some(Action::Codex));}
        else if d.picker {
            assert_eq!(i.hit(100.,100.),Some(Action::ChooseChat(0)));
            assert_eq!(i.hit(360.,350.),Some(Action::ChatPage(6)));
        }else {assert_eq!(i.hit(120.,310.),Some(Action::ClaudeReply(u32::MAX)));}
    }
}
