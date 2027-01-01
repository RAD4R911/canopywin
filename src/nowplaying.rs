// The full-screen music view: blurred cover backdrop, a turning carousel of covers, big animated lyrics,
// rays around the cover that follow the audio, a clock and a glass control bar.
// It has its own renderer on the graphics card, which exists only while the view is open.
use crate::anim::*;
use crate::data::*;
use crate::gfx::*;
use crate::icons;
use crate::lyrics::Lines;
use crate::util::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1Geometry};
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;

// ---------- recent songs (the carousel) ----------
const KEEP: usize = 12; // more than fit, to fill in for songs that are skipped
const SIDE: usize = 2; // cards on each side of the playing one

#[derive(Clone, Serialize, Deserialize)]
pub struct Song {
    pub title: String,
    pub artist: String,
    #[serde(skip)]
    pub art: Option<Arc<Vec<u8>>>,
    #[serde(default)]
    file: String,
}
impl Song {
    pub fn new(title: &str, artist: &str, art: Option<Vec<u8>>) -> Song {
        Song { title: title.into(), artist: artist.into(), art: art.map(Arc::new), file: String::new() }
    }
    pub fn key(&self) -> String {
        format!("{}|{}", self.title, self.artist)
    }
    /// Windows may name only the first artist where the queue names them all
    fn card_key(&self) -> String {
        format!("{}|{}", self.title.trim(), self.artist.split(',').next().unwrap_or("").trim()).to_lowercase()
    }
}

/// newest first; kept on disk so the carousel isn't empty after a restart
#[derive(Default)]
pub struct History {
    pub songs: Vec<Song>,
    pub gen: u32, // goes up with every change
    queue: crate::src_queue::Queue,
    queue_on: bool, // the playing app is the one the queue comes from
    covers: std::collections::HashMap<String, Option<Arc<Vec<u8>>>>, // of the queue, by address; None = asked for
}
impl History {
    fn dir() -> std::path::PathBuf {
        data_dir().join("covers")
    }
    pub fn load() -> History {
        let dir = Self::dir();
        let mut songs: Vec<Song> = std::fs::read_to_string(dir.join("recent.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        for s in &mut songs {
            s.art = std::fs::read(dir.join(&s.file)).ok().map(Arc::new);
        }
        songs.retain(|s| s.art.is_some());
        songs.truncate(KEEP);
        History { songs, gen: 1, ..Default::default() }
    }
    pub fn set_queue(&mut self, q: crate::src_queue::Queue) {
        self.covers.retain(|u, _| q.next.iter().chain([&q.current]).any(|i| i.img == *u));
        self.queue = q;
        self.gen += 1;
    }
    /// which app plays now
    pub fn source(&mut self, app: &str) {
        let on = app.to_lowercase().contains("spotify");
        if on != self.queue_on {
            self.queue_on = on;
            self.gen += 1;
        }
    }
    pub fn queue_art(&mut self, url: String, b: Option<Vec<u8>>) {
        if let (Some(b), Some(c)) = (b, self.covers.get_mut(&url)) {
            *c = Some(Arc::new(b));
            self.gen += 1;
        }
    }
    /// covers of the next songs nobody asked for yet
    pub fn wanted(&mut self) -> Vec<String> {
        let v: Vec<String> = self.upcoming().into_iter().take(SIDE + 1).map(|i| i.img.clone()).filter(|u| !u.is_empty() && !self.covers.contains_key(u)).collect();
        for u in &v {
            self.covers.insert(u.clone(), None);
        }
        v
    }
    /// The songs after the playing one. Windows and Spotify report a change at slightly different moments, so the
    /// playing song can already be further along in the queue, or not have reached its start yet.
    fn upcoming(&self) -> Vec<&crate::src_queue::Item> {
        let Some(cur) = self.songs.first().filter(|_| self.queue_on) else { return vec![] };
        let all: Vec<_> = [&self.queue.current].into_iter().chain(&self.queue.next).filter(|i| !i.title.is_empty()).collect();
        let at = all.iter().position(|i| Song::new(&i.title, &i.artist, None).card_key() == cur.card_key());
        all[at.map(|i| i + 1).unwrap_or(0)..].to_vec()
    }
    /// what the carousel shows: (key, place, song). Left = played before, middle = playing, right = next.
    fn layout(&self) -> Vec<(String, f32, Song)> {
        let mut out: Vec<(String, f32, Song)> = vec![];
        let mut put = |at: f32, s: Song| {
            // the queue can hold a song twice
            let mut k = s.card_key();
            while out.iter().any(|o| o.0 == k) {
                k.push('+');
            }
            out.push((k, at, s));
        };
        if let Some(s) = self.songs.first() {
            put(0.0, s.clone());
        }
        for (i, q) in self.upcoming().into_iter().take(SIDE).enumerate() {
            let mut s = Song::new(&q.title, &q.artist, None);
            s.art = self.covers.get(&q.img).cloned().flatten();
            put(i as f32 + 1.0, s);
        }
        // a song that comes next is not shown again as played; older ones move up instead
        // (sounds of web pages have no artist and are not songs)
        let next: Vec<String> = self.upcoming().into_iter().take(SIDE).map(|q| Song::new(&q.title, &q.artist, None).card_key()).collect();
        for (i, s) in self.songs.iter().skip(1).filter(|s| !s.artist.is_empty() && !next.contains(&s.card_key())).take(SIDE).enumerate() {
            put(-(i as f32) - 1.0, s.clone());
        }
        out
    }
    /// a song started playing
    pub fn touch(&mut self, title: &str, artist: &str) {
        if title.is_empty() {
            return;
        }
        let mut s = Song::new(title, artist, None);
        match self.songs.iter().position(|x| x.title == title && x.artist == artist) {
            Some(0) => return,
            Some(i) => s = self.songs.remove(i),
            None => {}
        }
        // songs whose cover never came are no use as neighbours
        self.songs.retain(|x| x.art.is_some());
        self.songs.insert(0, s);
        self.songs.truncate(KEEP);
        self.gen += 1;
    }
    /// the cover of the playing song arrived
    pub fn art(&mut self, bytes: &[u8]) {
        let Some(s) = self.songs.first_mut() else { return };
        if s.art.as_ref().map(|a| a.as_slice() == bytes).unwrap_or(false) {
            return;
        }
        s.art = Some(Arc::new(bytes.to_vec()));
        self.gen += 1;
        self.save();
    }
    fn save(&mut self) {
        let dir = Self::dir();
        let _ = std::fs::create_dir_all(&dir);
        // one file per song, named by a hash of its title and artist
        for s in &mut self.songs {
            let n = s.key().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
            s.file = format!("{n:016x}.img");
        }
        if let Some((s, a)) = self.songs.first().and_then(|s| Some((s, s.art.as_ref()?))) {
            let _ = std::fs::write(dir.join(&s.file), a.as_slice());
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.ends_with(".img") && !self.songs.iter().any(|s| s.file == n) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let keep: Vec<&Song> = self.songs.iter().filter(|s| s.art.is_some()).collect();
        if let Ok(j) = serde_json::to_string(&keep) {
            let _ = std::fs::write(dir.join("recent.json"), j);
        }
    }
}

// ---------- the view ----------
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NAct {
    Prev,
    PlayPause,
    Next,
    Seek,
    Lyrics,
    OpenApp,
    Close,
    Panel,   // the password box itself
    Layout,  // its keyboard language
    WinLock, // its way out to the Windows sign-in
}

const CW: f32 = 350.0; // card
const CH: f32 = 440.0;
const CM: f32 = 40.0; // room for its shadow
const BACK: f32 = 400.0; // the backdrop is smoothed at this size once, then only stretched

struct Card {
    key: String,
    art_len: usize, // changes when the cover does
    surf: Option<Surface>,
    blur: Option<ID2D1Bitmap>,
    accent: C,
    slot: Spring, // 0 = the middle, -1 / 1 = its neighbours...
    vis: f32,
    live: bool,
}

struct Word {
    l: IDWriteTextLayout,
    x: f32,
    y: f32,
    w: f32,
    c: C,
}
struct Verse {
    idx: usize,
    words: Vec<Word>,
    h: f32,
    size: f32,
}

pub struct NowPlaying {
    pub hwnd: HWND,
    pub prev_fg: HWND,
    pub had_focus: bool,
    pub locked: bool, // standing in for the lock screen
    pub pin_open: bool,
    pin_buf: crate::signin::Secret,
    pin_a: f32,    // how far the box is in
    pin_key_t: f32,
    pin_bad_t: f32,
    pin_busy: bool,
    pin_dots: usize, // shown while Windows checks
    pin_msg: String,
    unlocked: bool, // the password was right: fade to the desktop
    pub leaving: bool, // to the Windows sign-in: fade to black
    black: f32,    pub lyr_asked: String,
    pub bands_test: Option<[f32; 4]>,
    g: Gfx,
    stage: Option<Stage>,
    pub shot: Option<Surface>,
    scale: f32,
    w: f32,
    h: f32,
    last: Instant,
    t: f32,
    open: f32,
    closing: bool,
    cards: Vec<Card>,
    gen: u32,
    changed: f32, // when the song last changed
    back: Option<(ID2D1Bitmap, ID2D1Bitmap)>, // the backdrop fades from .0 to .1
    back_t: f32,
    back_key: String,
    accent: C,
    focus: Spring, // 0 = carousel, 100 = cover on the left with lyrics
    verse: Option<Verse>,
    verse_key: String,
    bands: [f32; 4],
    clock_geo: Option<(String, ID2D1Geometry, f32)>,
    vol: Option<(u32, bool)>,
    vol_t: f32,
    note: Option<(String, f32)>,
    noted: String,
    regions: Vec<(R, NAct)>,
    pub hover: Option<NAct>,
    pub press: Option<NAct>,
    mouse_t: f32,
    mouse: (i32, i32),
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn mixc(a: C, b: C, t: f32) -> C {
    C(mix(a.0, b.0, t), mix(a.1, b.1, t), mix(a.2, b.2, t), mix(a.3, b.3, t))
}
fn rnd(i: usize, k: f32) -> f32 {
    ((i as f32 * 12.9898 + k * 78.233).sin() * 43758.547).rem_euclid(1.0)
}

impl NowPlaying {
    pub fn new(hwnd: HWND, mon: RECT, g: Gfx, test: bool) -> Option<NowPlaying> {
        let (pw, ph) = ((mon.right - mon.left) as u32, (mon.bottom - mon.top) as u32);
        let (stage, shot) = if test {
            (None, Some(g.surface(pw, ph)?))
        } else {
            match g.stage(hwnd, pw, ph) {
                Ok(s) => (Some(s), None),
                Err(e) => {
                    logm(&format!("music view: no surface: {e:?}"));
                    return None;
                }
            }
        };
        // drawn for a 1080-high screen; tall or narrow screens shrink it so the bar still fits
        let scale = (ph as f32 / 1080.0).min(pw as f32 / 1300.0);
        Some(NowPlaying {
            hwnd, prev_fg: HWND::default(), had_focus: false, locked: false, pin_open: false, pin_buf: crate::signin::Secret::new(), pin_a: 0.0, pin_key_t: -9.0, pin_bad_t: -9.0, pin_busy: false, pin_dots: 0, pin_msg: String::new(), unlocked: false, leaving: false, black: 0.0, lyr_asked: String::new(), bands_test: None,
            g, stage, shot, scale, w: pw as f32 / scale, h: ph as f32 / scale,
            last: Instant::now(), t: 0.0, open: 0.0, closing: false, cards: vec![], gen: 0, changed: 0.0,
            back: None, back_t: 0.0, back_key: String::new(), accent: C(0.85, 0.87, 0.9, 1.0),
            focus: Spring::soft(0.0), verse: None, verse_key: String::new(), bands: [0.0; 4], clock_geo: None,
            vol: None, vol_t: -9.0, note: None, noted: String::new(), regions: vec![], hover: None, press: None, mouse_t: 0.0, mouse: (-1, -1),
        })
    }
    pub fn close(&mut self) {
        self.closing = true;
    }
    pub fn is_closing(&self) -> bool {
        self.closing
    }
    pub fn reopen(&mut self) {
        self.closing = false;
    }
    pub fn closed(&self) -> bool {
        (self.closing && self.open <= 0.0) || *self.g.broken.borrow()
    }
    pub fn broken(&self) -> bool {
        *self.g.broken.borrow()
    }
    // ---------- the PIN box ----------
    pub fn pin_show(&mut self, on: bool) {
        self.pin_open = on;
        self.pin_buf.clear();
        self.pin_msg.clear();
        self.pin_key_t = self.t;
    }
    /// a typed character (UTF-16 unit); returns the password on Enter
    pub fn pin_char(&mut self, c: u16) -> Option<crate::signin::Secret> {
        if self.pin_busy || !self.pin_open && c == 0x20 {
            return None; // (the space bar is play / pause until the box is up)
        }
        if !self.pin_open {
            self.pin_show(true);
        }
        self.pin_key_t = self.t;
        match c {
            0x08 => self.pin_buf.pop(),
            0x0D => {
                self.pin_busy = true;
                self.pin_msg.clear();
                self.pin_dots = self.pin_buf.count();
                return Some(self.pin_buf.take());
            }
            0..=0x1F | 0x7F => {}
            c => {
                self.pin_buf.push(c);
                self.pin_msg.clear();
            }
        }
        None
    }
    pub fn pin_wrong(&mut self, left: u32) {
        self.pin_busy = false;
        self.pin_buf.clear();
        self.pin_bad_t = self.t;
        self.pin_key_t = self.t;
        self.pin_msg = match left {
            _ if crate::signin::caps() => "Wrong password. Caps Lock is on".into(),
            1 => "Wrong password. Last try before the Windows sign-in".into(),
            2 => "Wrong password. 2 tries left".into(),
            _ => "Wrong password".into(),
        };
    }
    pub fn unlock(&mut self) {
        self.locked = false;
        self.unlocked = true;
        self.closing = true;
    }
    fn pin_box(&mut self) {
        let a = ease_out(self.pin_a);
        if a <= 0.0 {
            return;
        }
        let g = &self.g;
        g.rect(R::new(-100.0, -100.0, self.w + 200.0, self.h + 200.0), BLACK.a(0.45 * a));
        let bad = self.t - self.pin_bad_t;
        let shake = if bad < 0.5 { (bad * 42.0).sin() * 18.0 * (1.0 - bad / 0.5) } else { 0.0 };
        let r = R::new(self.w / 2.0 - 220.0 + shake, self.h / 2.0 - 140.0 + (1.0 - a) * 60.0, 440.0, 280.0);
        g.push_layer_in(r.grow(50.0), None, a);
        for i in 0..8 {
            let d = i as f32 * 5.0;
            g.rrect(R::new(r.x - d, r.y - d + 8.0, r.w + d * 2.0, r.h + d * 2.0), 34.0 + d, BLACK.a(0.04));
        }
        g.rrect(r, 34.0, mixc(self.accent, C::hex(0x14161c), 0.86).a(0.90));
        g.rrect_stroke(r.grow(-0.75), 33.0, WHITE.a(0.35), 1.5);
        g.icon(&icons::padlock(), r.x + r.w / 2.0 - 20.0, r.y + 30.0, 40.0);
        g.text("Enter your Windows password", R::new(r.x, r.y + 78.0, r.w, 30.0), &f(21.0, 700), WHITE, Align::C);
        // dots for what is typed; how many are needed is not given away
        let field = R::new(r.x + 60.0, r.y + 122.0, r.w - 120.0, 54.0);
        g.rrect(field, 27.0, BLACK.a(0.35));
        let n = if self.pin_busy { self.pin_dots } else { self.pin_buf.count() };
        let gap = (250.0 / n.max(1) as f32).min(23.0);
        for i in 0..n {
            let x = field.x + field.w / 2.0 + (i as f32 - (n as f32 - 1.0) / 2.0) * gap;
            let pop = if i + 1 == n { 1.0 + 0.6 * (1.0 - ease_out((self.t - self.pin_key_t) / 0.2)) } else { 1.0 };
            let o = if self.pin_busy { 0.4 + 0.6 * alternate(self.t, 0.25, i as f32 * 0.05) } else { 1.0 };
            g.circle(x, field.y + field.h / 2.0, (gap * 0.3).clamp(1.5, 6.5) * pop, WHITE.a(o));
        }
        if n == 0 && !self.pin_busy {
            // a blinking caret
            g.rrect(R::new(field.x + field.w / 2.0 - 1.0, field.y + 15.0, 2.0, 24.0), 1.0, WHITE.a(0.25 + 0.6 * alternate(self.t, 0.5, 0.0)));
        }
        let (msg, col) = if !self.pin_msg.is_empty() { (self.pin_msg.as_str(), C::hex(0xff8a80)) } else if self.pin_busy { ("Checking\u{2026}", WHITE.a(0.7)) } else if crate::signin::caps() { ("Caps Lock is on", C::hex(0xffd60a)) } else { ("", WHITE) };
        g.text(msg, R::new(r.x, r.y + 182.0, r.w, 24.0), &f(14.0, 600), col, Align::C);
        // which language the keys type in; a click takes the next one
        let lang = crate::signin::layout();
        let lr = R::new(r.x + r.w - 62.0, r.y + 18.0, 44.0, 28.0);
        if let Some(l) = &lang {
            g.rrect(lr, 14.0, WHITE.a(if self.hover == Some(NAct::Layout) { 0.24 } else { 0.12 }));
            g.text(l, lr, &f(13.0, 700), WHITE.a(0.9), Align::C);
        }
        let link = R::new(r.x + 110.0, r.y + 222.0, r.w - 220.0, 34.0);
        let hot = self.hover == Some(NAct::WinLock);
        if hot {
            g.rrect(link, 17.0, WHITE.a(0.12));
        }
        g.text("Use Windows sign-in", link, &f(14.0, 600), WHITE.a(if hot { 1.0 } else { 0.7 }), Align::C);
        g.pop_layer();
        if self.pin_open {
            self.regions.push((r, NAct::Panel));
            self.regions.push((link, NAct::WinLock));
            if lang.is_some() {
                self.regions.push((lr, NAct::Layout));
            }
        }
    }
    pub fn age(&self) -> f32 {
        self.t
    }
    /// seconds the current song has been on
    pub fn song_age(&self) -> f32 {
        self.t - self.changed
    }
    pub fn at(&self, px: i32, py: i32) -> (f32, f32) {
        (px as f32 / self.scale, py as f32 / self.scale)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<NAct> {
        self.regions.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }
    pub fn frac(&self, a: NAct, x: f32) -> f32 {
        self.regions.iter().find(|(_, b)| *b == a).map(|(r, _)| ((x - r.x) / r.w).clamp(0.0, 1.0)).unwrap_or(0.0)
    }
    pub fn mouse_move(&mut self, px: i32, py: i32) {
        // Windows also sends moves when nothing moved
        if (px, py) != self.mouse {
            self.mouse = (px, py);
            self.mouse_t = self.t;
        }
        let (x, y) = self.at(px, py);
        self.hover = self.hit(x, y);
    }
    pub fn cursor_visible(&self) -> bool {
        self.t - self.mouse_t < 3.0
    }

    // ---------- cards ----------
    fn draw_card(g: &Gfx, s: &Song, art: Option<&Art>, scale: f32) -> Option<Surface> {
        let (w, h) = (CW + CM * 2.0, CH + CM * 2.0);
        let surf = g.surface((w * scale).ceil() as u32, (h * scale).ceil() as u32)?;
        g.begin(&surf, scale);
        let r = R::new(CM, CM, CW, CH);
        for i in 0..9 {
            let d = i as f32 * 3.6;
            g.rrect(R::new(r.x - d, r.y - d + 6.0, r.w + d * 2.0, r.h + d * 2.0), 26.0 + d, BLACK.a(0.045));
        }
        let geom = g.rrect_geom(r, 26.0);
        g.push_layer(geom.as_ref(), 1.0);
        match art {
            Some(a) => g.image_cover(&a.bmp, a.w, a.h, r, 0.0, 1.0, true),
            None => {
                g.rect(r, C::hex(0x23262e));
                g.icon(&icons::music(), r.x + r.w / 2.0 - 55.0, r.y + r.h / 2.0 - 75.0, 110.0);
            }
        }
        for i in 0..40 {
            g.rect(R::new(r.x, r.y + r.h - 160.0 + i as f32 * 4.0, r.w, 4.0), BLACK.a((i as f32 / 40.0).powf(1.5) * 0.78));
        }
        g.text(&s.title, R::new(r.x + 24.0, r.y + r.h - 78.0, r.w - 48.0, 32.0), &f(23.0, 700), WHITE, Align::L);
        g.text(&s.artist, R::new(r.x + 24.0, r.y + r.h - 48.0, r.w - 48.0, 24.0), &f(16.0, 500), WHITE.a(0.8), Align::L);
        g.pop_layer();
        g.rrect_stroke(r.grow(-0.75), 25.0, WHITE.a(0.38), 1.5);
        g.end();
        Some(surf)
    }

    fn sync(&mut self, hist: &History) {
        if self.gen == hist.gen {
            return;
        }
        let first = self.gen == 0;
        self.gen = hist.gen;
        for c in &mut self.cards {
            c.live = false;
        }
        for (key, to, s) in &hist.layout() {
            let (key, to) = (key.clone(), *to);
            let len = s.art.as_ref().map(|a| a.len()).unwrap_or(0);
            let i = match self.cards.iter().position(|c| c.key == key) {
                Some(i) => i,
                None => {
                    // new songs come in from their own side
                    let from = if first { to * 1.6 } else if to < 0.0 { to - 1.4 } else { to + 1.4 };
                    self.cards.push(Card { key, art_len: usize::MAX, surf: None, blur: None, accent: C(0.85, 0.87, 0.9, 1.0), slot: Spring::soft(from), vis: 0.0, live: true });
                    self.cards.len() - 1
                }
            };
            let c = &mut self.cards[i];
            c.live = true;
            // (a song that moves up from the queue keeps its cover until Windows sends its own)
            if c.art_len != len && (len > 0 || c.surf.is_none()) {
                c.art_len = len;
                let art = s.art.as_ref().and_then(|b| self.g.load_cover(b));
                c.blur = s.art.as_ref().and_then(|b| self.g.load_blur(b)).and_then(|b| {
                    let big = self.g.surface(BACK as u32, BACK as u32)?;
                    self.g.begin(&big, 1.0);
                    self.g.image_cover(&b, 64.0, 64.0, R::new(0.0, 0.0, BACK, BACK), 0.0, 1.0, true);
                    self.g.end();
                    Some(big.bmp.into())
                });
                if let Some(a) = &art {
                    c.accent = a.accent;
                }
                c.surf = Self::draw_card(&self.g, s, art.as_ref(), self.scale);
            }
            if (to - c.slot.x).abs() > 2.2 {
                // too far to slide past the others: vanish here, appear there
                c.slot.snap(to + (to - c.slot.x).signum() * 0.5);
                c.vis = 0.0;
            }
            // the spring counts in hundredths, it settles at 0.05
            c.slot.set(to);
        }
        let key = hist.songs.first().map(|s| s.card_key()).unwrap_or_default();
        if key != self.back_key {
            self.changed = self.t;
        }
        if let Some(c) = self.cards.iter().find(|c| c.key == key) {
            if let Some(b) = &c.blur {
                if key != self.back_key || self.back.is_none() {
                    let old = self.back.take().map(|b| b.1).unwrap_or_else(|| b.clone());
                    self.back = Some((old, b.clone()));
                    self.back_t = self.t;
                }
            }
        }
        self.back_key = key;
    }

    // ---------- lyrics ----------
    fn build_verse(&self, idx: usize, text: &str) -> Verse {
        let warm = mixc(self.accent, WHITE, 0.62);
        let strong = mixc(self.accent, WHITE, 0.2);
        // (first half, second half, colours, upper case, size)
        let sans = |italic| Face { family: "Segoe UI Black", weight: 900, italic, condensed: false };
        let (a, b, ca, cb, upper, size) = match idx % 4 {
            0 => (Face { family: "Georgia", weight: 700, italic: false, condensed: false }, None, warm, warm, false, 96.0),
            1 => (Face { family: "Bahnschrift", weight: 700, italic: false, condensed: true }, None, strong, strong, true, 118.0),
            2 => (sans(false), Some(sans(true)), WHITE, warm, false, 88.0),
            _ => (Face { family: "Georgia", weight: 700, italic: true, condensed: false }, None, WHITE, WHITE, false, 98.0),
        };
        let text = if upper { text.to_uppercase() } else { text.to_string() };
        let mut parts: Vec<String> = text.split_whitespace().map(|s| s.to_string()).collect();
        // Chinese and Japanese have no spaces: break between characters
        let cjk = |c: char| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF);
        let tight = text.chars().filter(|c| cjk(*c)).count() * 2 > text.chars().count();
        if tight {
            parts = text.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_string()).collect();
        }
        let half = parts.len().div_ceil(2);
        let rtl = is_rtl(&text);
        let maxw = self.w * 0.50;
        let mut size = size;
        let mut limit = maxw;
        let mut rows = usize::MAX; // set once the size fits: then the lines are evened out
        loop {
            let (gap, lh) = (if tight { 0.0 } else { size * 0.25 }, size * 1.16);
            let (mut x, mut row, mut widest, mut total) = (0f32, 0usize, 0f32, 0f32);
            let mut words = vec![];
            for (i, p) in parts.iter().enumerate() {
                let second = i >= half && b.is_some();
                let Some((l, w)) = self.g.word(p, if second { b.as_ref().unwrap() } else { &a }, size) else { continue };
                if x > 0.0 && x + w > limit {
                    x = 0.0;
                    row += 1;
                }
                words.push(Word { l, x, y: row as f32 * lh, w, c: if second { cb } else { ca } });
                widest = widest.max(x + w);
                x += w + gap;
                total += w + gap;
            }
            if rows == usize::MAX && row > 0 && row < 3 && widest <= maxw {
                rows = row;
                limit = (total / (row + 1) as f32 * 1.02).min(maxw);
                continue;
            }
            if rows != usize::MAX && row > rows && limit < maxw {
                limit = (limit * 1.06).min(maxw);
                continue;
            }
            if (row < 3 && widest <= maxw) || size < 36.0 {
                if rtl {
                    for w in &mut words {
                        w.x = widest - w.x - w.w;
                    }
                }
                return Verse { idx, words, h: (row + 1) as f32 * lh, size };
            }
            size *= 0.9;
        }
    }

    fn draw_lyrics(&mut self, lines: &Lines, pos: f64, a: f32) {
        let x = self.w * 0.40;
        let mid = self.h * 0.49;
        let cur = lines.iter().rposition(|l| l.0 <= pos);
        let next = cur.map(|c| c + 1).unwrap_or(0);
        let end = lines.get(next).map(|l| l.0).unwrap_or(f64::MAX);
        let small = |g: &Gfx, s: &str, y: f32, o: f32, w: f32| g.text(s, R::new(x, y, w, 40.0), &f(27.0, 600), WHITE.a(o), Align::L);
        let full = self.w * 0.52;
        let text = cur.map(|c| lines[c].1.clone()).unwrap_or_default();
        let after = lines.get(next).map(|l| l.1.as_str()).unwrap_or("");
        if text.is_empty() {
            // a break: three dots that breathe with the music, and what comes next
            for i in 0..3 {
                let p = alternate(self.t, 0.7, i as f32 * 0.22);
                self.g.circle(x + 16.0 + i as f32 * 42.0, mid, 9.0 + 3.0 * p + 5.0 * self.bands[0], WHITE.a(a * (0.35 + 0.55 * p)));
            }
            small(&self.g, after, mid + 40.0, 0.55 * a, full);
            return;
        }
        let c = cur.unwrap_or(0);
        if self.verse.as_ref().map(|v| v.idx != c).unwrap_or(true) {
            self.verse = Some(self.build_verse(c, &text));
        }
        let Some(v) = &self.verse else { return };
        let g = &self.g;
        let age = (pos - lines[c].0) as f32;
        let left = (end - pos).min(1e6) as f32;
        let n = v.words.len().max(1) as f32;
        let step = ((end - lines[c].0).min(8.0) as f32 * 0.65 / n).min(0.24);
        let out = (left / 0.16).clamp(0.0, 1.0);
        let top = mid - v.h / 2.0;
        let push = 1.0 + 0.012 * self.bands[0];
        let m = g.save();
        g.scale_at(push, x, mid);
        for (i, w) in v.words.iter().enumerate() {
            let p = ease_out((age - i as f32 * step) / 0.34);
            if p <= 0.0 {
                continue;
            }
            let o = a * p * out;
            let y = top + w.y + (1.0 - p) * v.size * 0.35 - (1.0 - out) * 18.0;
            let m = g.save();
            g.scale_at(0.9 + 0.1 * p, x + w.x + w.w / 2.0, y + v.size * 0.6);
            g.draw_word(&w.l, x + w.x, y + 4.0, BLACK.a(0.30 * o));
            g.draw_word(&w.l, x + w.x, y, w.c.a(o));
            g.restore(m);
        }
        g.restore(m);
        let rise = (1.0 - ease_out(age / 0.3)) * 16.0;
        if c > 0 {
            small(g, &lines[c - 1].1, top - 56.0 + rise, 0.55 * a, full);
        }
        small(g, after, top + v.h + 18.0 + rise, 0.75 * a, full);
    }

    // ---------- one frame ----------
    pub fn render(&mut self, d: &Data, hist: &History, lyr: Option<&Lines>) {
        let dt = self.last.elapsed().as_secs_f32().min(0.1);
        self.last = Instant::now();
        self.frame(dt, d, hist, lyr);
    }
    pub fn frame(&mut self, dt: f32, d: &Data, hist: &History, lyr: Option<&Lines>) {
        self.t += dt;
        self.sync(hist);
        let (w, h, t) = (self.w, self.h, self.t);
        self.open = (self.open + if self.closing { -dt / if self.unlocked { 0.45 } else { 0.18 } } else { dt / 0.30 }).clamp(0.0, 1.0);
        // the audio, quick up and slow down
        let want = self.bands_test.or_else(crate::src_viz::bands).filter(|_| d.media.playing).unwrap_or([0.0; 4]);
        for (b, n) in self.bands.iter_mut().zip(want) {
            *b += (n - *b) * (dt * if n > *b { 22.0 } else { 7.0 }).min(1.0);
        }
        let cur_key = hist.songs.first().map(|s| s.card_key()).unwrap_or_default();
        let target = self.cards.iter().find(|c| c.key == cur_key).map(|c| c.accent).unwrap_or(self.accent);
        self.accent = mixc(self.accent, target, (dt * 4.0).min(1.0));
        let pos = d.media_pos() + 0.12; // the eye wants the words a touch early
        let lyr = lyr.filter(|_| d.s.np_lyrics && d.media.active);
        // the covers get the stage first; the words take over when there is something to sing
        let sing = lyr.map(|l| self.song_age() > 1.6 && l.iter().find(|x| !x.1.is_empty()).map(|x| pos > x.0 - 3.0).unwrap_or(false)).unwrap_or(false);
        self.focus.set(if sing { 100.0 } else { 0.0 });
        self.focus.step(dt);
        let fo = (self.focus.x / 100.0).clamp(0.0, 1.1);
        for c in &mut self.cards {
            // springs settle within 0.05, far too coarse for slots: step them scaled up
            let mut s = Spring { x: c.slot.x * 100.0, v: c.slot.v * 100.0, target: c.slot.target * 100.0, ..c.slot };
            s.step(dt);
            c.slot.x = s.x / 100.0;
            c.slot.v = s.v / 100.0;
            c.vis = (c.vis + if c.live { dt / 0.45 } else { -dt / 0.3 }).clamp(0.0, 1.0);
        }
        self.cards.retain(|c| c.live || c.vis > 0.0);
        if d.vol != self.vol {
            if self.vol.is_some() {
                self.vol_t = t;
            }
            self.vol = d.vol;
        }

        match (&self.stage, &self.shot) {
            (Some(s), _) => self.g.begin(&s.surf, self.scale),
            (_, Some(s)) => self.g.begin(s, self.scale),
            _ => return,
        }
        self.regions.clear();
        // the box goes away by itself when nobody types
        if self.pin_open && !self.pin_busy && t - self.pin_key_t > 20.0 {
            self.pin_show(false);
        }
        self.pin_a = (self.pin_a + if self.pin_open && !self.unlocked { dt / 0.28 } else { -dt / 0.2 }).clamp(0.0, 1.0);
        self.black = (self.black + if self.leaving { dt / 0.16 } else { -dt / 0.2 }).clamp(0.0, 1.0);
        if self.unlocked {
            // the view comes towards you as it goes
            self.g.scale_at(1.0 + 0.07 * (1.0 - self.open), w / 2.0, h / 2.0);
        }
        let o = if self.unlocked { ease_in_out(self.open) } else { ease_out(self.open) };
        let layered = o < 1.0;
        if layered {
            self.g.push_layer(None, o);
        }
        let full = R::new(0.0, 0.0, w, h);
        self.g.rect(full, C::hex(0x101217));
        if let Some((old, new)) = &self.back {
            let grow = 60.0 + 26.0 * self.bands[0];
            let dr = R::new((t * 0.13).sin() * 46.0, (t * 0.17).cos() * 34.0, w, h).grow(grow);
            let k = ease_in_out((t - self.back_t) / 0.9);
            if k < 1.0 {
                self.g.image_cover(old, BACK, BACK, dr, 0.0, 1.0, false);
            }
            self.g.image_cover(new, BACK, BACK, dr, 0.0, k, false);
        }
        self.g.rect(full, BLACK.a(0.26 + 0.10 * fo.min(1.0)));
        // dust
        for i in 0..34 {
            let sp = 5.0 + rnd(i, 1.0) * 12.0;
            let x = (rnd(i, 2.0) * w + (t * 0.2 + i as f32).sin() * 24.0).rem_euclid(w);
            let y = (rnd(i, 3.0) * h - t * sp).rem_euclid(h);
            let tw = alternate(t, 1.6 + rnd(i, 4.0) * 2.0, rnd(i, 5.0) * 4.0);
            self.g.circle(x, y, 1.0 + rnd(i, 6.0) * 1.6, WHITE.a(0.08 + 0.42 * tw));
        }
        self.clock(d);
        self.draw_cards(d, &cur_key, fo);
        if let Some(l) = lyr {
            let a = ((fo - 0.45) / 0.5).clamp(0.0, 1.0);
            if a > 0.0 {
                if self.verse_key != cur_key {
                    self.verse_key = cur_key.clone();
                    self.verse = None;
                }
                self.draw_lyrics(l, pos, a);
            }
        }
        if hist.songs.is_empty() || !d.media.active {
            let y = if hist.songs.is_empty() { h * 0.5 } else { h * 0.79 };
            self.g.text(&d.t("nothing"), R::new(0.0, y - 20.0, w, 40.0), &f(24.0, 600), WHITE.a(0.75), Align::C);
        }
        self.bar(d, hist, lyr.is_some());
        self.pin_box();
        if self.black > 0.0 {
            self.g.rect(full, BLACK.a(ease_in_out(self.black)));
        }
        if layered {
            self.g.pop_layer();
        }
        match &self.stage {
            Some(s) => self.g.end_stage(s),
            None => self.g.end(),
        }
    }

    pub fn say(&mut self, s: &str) {
        // once per song
        if self.noted != self.back_key {
            self.noted = self.back_key.clone();
            self.note = Some((s.into(), self.t));
        }
    }

    fn clock(&mut self, d: &Data) {
        let g = &self.g;
        let (w, y) = (self.w, 74.0);
        g.text(&crate::app::fmt_date(&d.locale, &d.lang).to_uppercase(), R::new(0.0, y, w, 24.0), &f(17.0, 700), WHITE.a(0.92), Align::C);
        // digits only, so the outline font always has them
        let time: String = d.clock().chars().filter(|c| c.is_ascii_digit() || *c == ':').collect();
        if self.clock_geo.as_ref().map(|c| c.0 != time).unwrap_or(true) {
            self.clock_geo = g.text_outline(&time, "Bahnschrift", 700, 96.0).map(|(geo, tw)| (time, geo, tw));
        }
        if let Some((_, geo, tw)) = &self.clock_geo {
            let m = g.save();
            g.translate((w - tw) / 2.0, y + 108.0);
            g.fill_geom(geo, WHITE.a(0.07));
            g.stroke_geom(geo, WHITE.a(0.92), 2.0);
            g.restore(m);
        }
    }

    fn draw_cards(&self, d: &Data, cur: &str, fo: f32) {
        let g = &self.g;
        let cy = self.h * 0.52;
        let mut order: Vec<&Card> = self.cards.iter().collect();
        order.sort_by(|a, b| b.slot.x.abs().total_cmp(&a.slot.x.abs()));
        for c in order {
            let Some(s) = &c.surf else { continue };
            let sl = c.slot.x;
            let ab = sl.abs();
            let mine = c.key == cur;
            let side = ab.min(1.0); // 0 in the middle
            let mut sc = 1.0 - 0.17 * ab.min(3.0);
            let mut x = self.w / 2.0 + sl.signum() * (ab.min(1.0) * 330.0 + (ab - 1.0).max(0.0) * 225.0);
            let mut o = (1.0 - 0.28 * ab).max(0.0);
            if mine {
                x = mix(x, self.w * 0.225, fo);
                sc *= if d.media.playing || !d.media.active { 1.0 + 0.012 * self.bands[0] } else { 0.96 };
            } else {
                o *= mix(1.0, 0.12, fo.min(1.0));
                x += 120.0 * fo;
            }
            // a slow sway keeps the middle card alive
            let sway = (self.t * 0.6).sin() * 3.0 * (1.0 - side) + if mine { 9.0 * fo } else { 0.0 };
            let y = cy + (self.t * 0.8 + sl).sin() * 5.0;
            if mine {
                self.rays(x, y, sc, (1.0 - side) * mix(0.55, 1.0, fo.min(1.0)));
            }
            let (cw, ch) = ((CW + CM * 2.0) * sc, (CH + CM * 2.0) * sc);
            g.image_3d(&s.bmp, cw, ch, x, y, sway - sl.clamp(-1.6, 1.6) * 27.0, o * ease_out(c.vis));
        }
        // what the two sides are
        for (side, name) in [(-1.0, "RECENTLY PLAYED"), (1.0, "UP NEXT")] {
            let a = self.cards.iter().filter(|c| c.live && c.slot.target * side > 0.5).map(|c| c.vis).fold(0.0, f32::max) * (1.0 - fo.min(1.0));
            if a > 0.0 {
                g.text(name, R::new(self.w / 2.0 + side * 440.0 - 150.0, cy - 262.0, 300.0, 24.0), &f(14.0, 700), WHITE.a(0.8 * a), Align::C);
            }
        }
    }

    /// short light rays all around the cover, as long as the music is loud
    fn rays(&self, cx: f32, cy: f32, sc: f32, a: f32) {
        const N: usize = 112;
        let (hw, hh) = (CW / 2.0 * sc + 16.0, CH / 2.0 * sc + 16.0);
        for i in 0..N {
            let an = i as f32 / N as f32 * std::f32::consts::TAU + self.t * 0.05;
            let (s, c) = an.sin_cos();
            // out from a rounded box
            let k = 1.0 / ((c.abs() / hw).powi(6) + (s.abs() / hh).powi(6)).powf(1.0 / 6.0);
            let band = self.bands[(rnd(i, 1.0) * 4.0) as usize % 4];
            let len = band * (22.0 + 62.0 * rnd(i, 2.0)) * (0.75 + 0.25 * (self.t * 5.0 + i as f32 * 1.7).sin());
            if len < 1.5 {
                continue;
            }
            let from = k + 4.0;
            self.g.line(cx + c * from, cy + s * from, cx + c * (from + len), cy + s * (from + len), mixc(self.accent, WHITE, 0.55).a(a * (0.25 + 0.5 * band)), 2.2);
        }
    }

    fn glass(&self, r: R) {
        let g = &self.g;
        let rad = r.h / 2.0;
        for i in 0..5 {
            let d = i as f32 * 4.0;
            g.rrect(R::new(r.x - d, r.y - d + 5.0, r.w + d * 2.0, r.h + d * 2.0), rad + d, BLACK.a(0.035));
        }
        g.rrect(r, rad, mixc(self.accent, C(0.5, 0.5, 0.5, 1.0), 0.5).a(0.30));
        g.rrect(r, rad, WHITE.a(0.10));
        g.rrect(R::new(r.x + 10.0, r.y + 2.0, r.w - 20.0, r.h * 0.45), rad * 0.45, WHITE.a(0.05));
        g.rrect_stroke(r.grow(-0.75), rad, WHITE.a(0.55), 1.5);
    }

    fn btn(&mut self, a: NAct, cx: f32, cy: f32, size: f32, svg: &str, o: f32) {
        let r = R::new(cx - 24.0, cy - 24.0, 48.0, 48.0);
        self.regions.push((r, a));
        let hov = self.hover == Some(a);
        let g = &self.g;
        if hov {
            g.circle(cx, cy, 23.0, WHITE.a(0.16));
        }
        let s = size * if self.press == Some(a) { 0.88 } else if hov { 1.08 } else { 1.0 };
        if o < 1.0 {
            g.push_layer_in(r, None, o);
        }
        g.icon(svg, cx - s / 2.0, cy - s / 2.0, s);
        if o < 1.0 {
            g.pop_layer();
        }
    }

    fn bar(&mut self, d: &Data, hist: &History, has_lyrics: bool) {
        let r = R::new(self.w / 2.0 - 410.0, self.h - 142.0, 820.0, 80.0);
        self.glass(r);
        let cy = r.y + r.h / 2.0;
        self.btn(NAct::Prev, r.x + 50.0, cy, 30.0, &icons::prev(), 1.0);
        self.btn(NAct::PlayPause, r.x + 108.0, cy, 36.0, &if d.media.playing { icons::pause() } else { icons::play() }, 1.0);
        self.btn(NAct::Next, r.x + 166.0, cy, 30.0, &icons::next(), 1.0);
        // now playing
        let m = R::new(r.x + 212.0, r.y + 10.0, 398.0, 60.0);
        self.g.rrect(m, 18.0, BLACK.a(0.42));
        let art = R::new(m.x + 8.0, m.y + 8.0, 44.0, 44.0);
        let vol = self.vol.filter(|_| self.t - self.vol_t < 1.6);
        let g = &self.g;
        let cur = hist.songs.first().map(|s| s.card_key()).unwrap_or_default();
        match self.cards.iter().find(|c| c.key == cur).and_then(|c| c.surf.as_ref()) {
            // the cover part of the finished card
            Some(s) if d.media.active => {
                let geom = g.rrect_geom(art, 10.0);
                g.push_layer_in(art, geom.as_ref(), 1.0);
                let k = art.w / (CW * 0.98);
                g.image_3d(&s.bmp, (CW + CM * 2.0) * k, (CH + CM * 2.0) * k, art.x + art.w / 2.0, art.y + art.h / 2.0 + 4.0, 0.0, 1.0);
                g.pop_layer();
            }
            _ => {
                g.rrect(art, 10.0, WHITE.a(0.10));
                g.icon(&icons::music(), art.x + 11.0, art.y + 11.0, 22.0);
            }
        }
        let (tx, tw) = (m.x + 64.0, m.w - 80.0);
        if let Some((v, mute)) = vol {
            let v = if mute { 0 } else { v };
            g.icon(&icons::speaker(v, mute), tx, m.y + 12.0, 20.0);
            g.text(&format!("{v}%"), R::new(tx + 28.0, m.y + 11.0, 100.0, 22.0), &f(15.0, 700), WHITE, Align::L);
            g.rrect(R::new(tx, m.y + 42.0, tw, 5.0), 2.5, WHITE.a(0.22));
            g.rrect(R::new(tx, m.y + 42.0, (tw * v as f32 / 100.0).max(5.0), 5.0), 2.5, WHITE);
        } else {
            let title = if d.media.active { if d.media.title.is_empty() { d.t("unknown") } else { d.media.title.clone() } } else { d.t("nothing") };
            g.text(&title, R::new(tx, m.y + 6.0, tw - 44.0, 20.0), &f(14.5, 700), WHITE, Align::L);
            if d.media.active {
                g.text(&d.media.artist, R::new(tx, m.y + 24.0, tw - 44.0, 17.0), &f(12.0, 500), WHITE.a(0.65), Align::L);
            }
            for i in 0..4 {
                let bh = 4.0 + 18.0 * self.bands[i];
                g.rrect(R::new(tx + tw - 28.0 + i as f32 * 7.0, m.y + 32.0 - bh, 4.0, bh), 2.0, mixc(self.accent, WHITE, 0.5));
            }
            let (pos, dur) = (d.media_pos(), d.media.dur);
            let time = f(11.0, 600);
            let br = R::new(tx + 40.0, m.y + 46.0, tw - 80.0, 4.0);
            g.text(&fmt_secs(pos), R::new(tx, br.y - 7.0, 38.0, 18.0), &time, WHITE.a(0.6), Align::L);
            g.text(&if dur > 0.0 { fmt_secs(dur) } else { String::new() }, R::new(tx + tw - 38.0, br.y - 7.0, 38.0, 18.0), &time, WHITE.a(0.6), Align::Rt);
            let hot = self.hover == Some(NAct::Seek);
            let b = if hot { br.grow(1.0) } else { br };
            g.rrect(b, b.h / 2.0, WHITE.a(0.24));
            if dur > 0.0 {
                let fw = (b.w * (pos / dur) as f32).clamp(b.h, b.w);
                g.rrect(R::new(b.x, b.y, fw, b.h), b.h / 2.0, WHITE);
                if d.media.can_seek {
                    if hot {
                        g.circle(b.x + fw, b.y + b.h / 2.0, 6.0, WHITE);
                    }
                    self.regions.push((R::new(br.x, br.y - 9.0, br.w, 20.0), NAct::Seek));
                }
            }
        }
        let lo = if !d.s.np_lyrics { 0.35 } else if has_lyrics { 1.0 } else { 0.6 };
        if self.locked {
            self.btn(NAct::Lyrics, r.x + 676.0, cy, 27.0, &icons::lyrics(), lo);
            self.btn(NAct::Close, r.x + 750.0, cy, 27.0, &icons::padlock(), 1.0);
        } else {
            self.btn(NAct::Lyrics, r.x + 654.0, cy, 27.0, &icons::lyrics(), lo);
            self.btn(NAct::OpenApp, r.x + 712.0, cy, 26.0, &icons::open_app(), 1.0);
            self.btn(NAct::Close, r.x + 770.0, cy, 24.0, &icons::close(), 1.0);
        }
        // one quiet line under the bar
        let (msg, a) = match (&self.note, self.hover) {
            (Some((s, t0)), _) if self.t - t0 < 3.5 => (s.clone(), ((3.5 - (self.t - t0)) / 0.5).min(1.0)),
            (_, Some(NAct::Lyrics)) => (if d.s.np_lyrics { "Turn lyrics off  (L)" } else { "Turn lyrics on  (L)" }.to_string(), 1.0),
            (_, Some(NAct::OpenApp)) => ("Open the player".to_string(), 1.0),
            _ if self.locked => ("Click or start typing to unlock".to_string(), 1.0),
            (_, Some(NAct::Close)) => ("Close  (Esc)".to_string(), 1.0),
            _ if self.t < 4.5 => (format!("Esc or {} to close", crate::settings::key_name(d.s.np_mods, d.s.np_vk)), ((4.5 - self.t) / 0.6).min(1.0)),
            _ => return,
        };
        self.g.text(&msg, R::new(0.0, r.y + r.h + 14.0, self.w, 24.0), &f(14.0, 500), WHITE.a(0.7 * a), Align::C);
    }
}

// ---------- test: `CanopyWin.exe --np-shot <folder> [cover images...]` draws sample frames to PNG files ----------
pub fn shot_main(args: &[String]) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let Some(dir) = args.first() else { return };
    let g = match Gfx::new_hw() {
        Ok(g) => g,
        Err(e) => return logm(&format!("np-shot: {e:?}")),
    };
    let mut d = Data::new(crate::settings::Settings::default());
    crate::app::apply_lang(&mut d);
    d.vol = Some((40, false));
    let mut hist = History::default();
    let names = [("Paper Lanterns", "The Night Bus"), ("Low Tide", "Mira Vale"), ("Glasshouse", "Oh, Meridian"), ("Second Sun", "Kite Season"), ("Slow Orbit", "Juniper Lane")];
    for (i, (t, a)) in names.iter().enumerate() {
        hist.songs.push(Song::new(t, a, args.get(1 + i).and_then(|p| std::fs::read(p).ok())));
    }
    hist.gen = 1;
    // the last two covers double as the queue
    let q = |i: usize| crate::src_queue::Item { title: names[i].0.into(), artist: names[i].1.into(), img: format!("{i}") };
    let queue = |cur: usize, next: &[usize]| { let mut x = crate::src_queue::Queue::default(); x.current = q(cur); x.next = next.iter().map(|i| q(*i)).collect(); x };
    let more: Vec<Song> = hist.songs.split_off(3);
    hist.source("Spotify.exe");
    hist.set_queue(queue(0, &[3, 4]));
    for (i, s) in more.iter().enumerate() {
        hist.covers.insert(format!("{}", i + 3), s.art.clone());
    }
    d.media = crate::model::MediaInfo { active: true, title: names[0].0.into(), artist: names[0].1.into(), playing: true, pos: 0.0, dur: 214.0, at_ms: now_ms(), app: String::new(), can_seek: true };
    let lines: Lines = Arc::new(crate::lyrics::parse_lrc("[00:06.00]Lanterns on the water\n[00:10.00]carry every little wish away\n[00:14.00]slow down, stay with me\n[00:18.00]ضوء القمر على الطريق\n[00:22.00]\n[00:26.00]紙の灯りが揺れている夜の川"));
    let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    let Some(mut np) = NowPlaying::new(HWND::default(), mon, g, true) else { return };
    np.bands_test = Some([0.8, 0.6, 0.7, 0.5]);
    let shots = [(0.15, "0-opening"), (1.5, "1-carousel"), (5.0, "2-before"), (8.0, "3-serif"), (10.7, "4-reveal"), (12.5, "5-condensed"), (16.0, "6-mixed"), (20.0, "7-arabic"), (24.0, "8-break"), (28.5, "9-japanese"), (30.45, "a-change"), (31.4, "b-changed")];
    let (mut t, mut k, mut n) = (0f64, 0, 0u32);
    let mut spent = std::time::Duration::ZERO;
    let mut worst = 0f64;
    while k < shots.len() {
        t += 1.0 / 60.0;
        if t > 30.0 && hist.songs[0].title == names[0].0 {
            // the next song starts: everything moves one place to the left
            let s = more[0].clone();
            d.media.title = s.title.clone();
            d.media.artist = s.artist.clone();
            hist.touch(&s.title, &s.artist);
            hist.set_queue(queue(3, &[4, 2]));
        }
        d.media.pos = t;
        d.media.at_ms = now_ms();
        let t0 = Instant::now();
        np.frame(1.0 / 60.0, &d, &hist, if t < 30.0 { Some(&lines) } else { None });
        n += 1;
        spent += t0.elapsed();
        worst = worst.max(t0.elapsed().as_secs_f64() * 1000.0);
        if t >= shots[k].0 {
            if let Some(s) = &np.shot {
                if let Err(e) = np.g.save_png(s, &format!("{dir}\\{}.png", shots[k].1)) {
                    logm(&format!("np-shot: {e:?}"));
                }
            }
            k += 1;
        }
    }
    let _ = std::fs::write(format!("{dir}\\result.txt"), format!("{n} frames, {:.2} ms each, worst {worst:.1} ms, broken: {}\n", spent.as_secs_f64() * 1000.0 / n as f64, np.broken()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn played_songs_go_left_and_the_queue_goes_right() {
        let item = |t: &str| crate::src_queue::Item { title: t.into(), artist: "x, y".into(), img: String::new() };
        let show = |h: &History| h.layout().iter().map(|(_, p, s)| (*p as i32, s.title.clone())).collect::<Vec<_>>();
        let want = |v: &[(i32, &str)]| v.iter().map(|(p, t)| (*p, t.to_string())).collect::<Vec<_>>();
        let mut h = History::default();
        for t in ["older", "old", "b", "a", "now"] {
            h.songs.insert(0, Song::new(t, "x", None));
        }
        h.songs.insert(1, Song::new("(4) WhatsApp", "", None));
        let left = [(-1, "a"), (-2, "b")];
        assert_eq!(show(&h), want(&[&[(0, "now")][..], &left].concat()));
        let mut q = crate::src_queue::Queue::default();
        q.current = item("now");
        q.next = ["n1", "a", "n3"].map(item).to_vec();
        h.set_queue(q);
        // another app plays: its queue is unknown
        h.source("chrome");
        assert_eq!(show(&h).len(), 3);
        h.source("Spotify.exe");
        // "a" comes next again: not on the left too, the older ones move up
        assert_eq!(show(&h), want(&[(0, "now"), (1, "n1"), (2, "a"), (-1, "b"), (-2, "old")]));
        let mut k: Vec<String> = h.layout().into_iter().map(|c| c.0).collect();
        k.sort();
        k.dedup();
        assert_eq!(k.len(), 5);
        // Windows was quicker than Spotify's script
        h.songs.insert(0, Song::new("n1", "x", None));
        assert_eq!(show(&h)[1..3], want(&[(1, "a"), (2, "n3")]));
    }
    #[test]
    fn history_moves_songs_to_the_front() {
        let mut h = History::default();
        for t in ["a", "b", "c"] {
            h.touch(t, "x");
            h.songs[0].art = Some(Arc::new(vec![1]));
        }
        h.touch("a", "x");
        assert_eq!(h.songs.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["a", "c", "b"]);
        assert!(h.songs[0].art.is_some());
        let g = h.gen;
        h.touch("a", "x");
        h.touch("", "x");
        assert_eq!(h.gen, g);
        // a song that never got a cover drops out when the next one starts
        h.touch("d", "x");
        h.touch("e", "x");
        assert_eq!(h.songs.len(), 4);
    }
}
