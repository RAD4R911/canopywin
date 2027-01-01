// The settings window: every option in one place, drawn like the island (dark, rounded, Direct2D).
// Sidebar of pages on the left, rows of switches / pickers / buttons on the right. Changes apply at once.
use crate::gfx::*;
use crate::icons;
use crate::settings::Settings;
use windows::Win32::Foundation::*;

pub const W: f32 = 800.0;
pub const H: f32 = 560.0;
const M: f32 = 14.0; // transparent margin for the shadow
const SIDE: f32 = 206.0;
const ROW_H: f32 = 62.0;
const ROW_GAP: f32 = 8.0;
const TOP: f32 = 96.0; // first row, from the card top

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Opt {
    Login, Lang, Pin, HideFs, HideOsd, Wheel, Clip, Widget,
    Idle, Stealth, Flick, Knock, FlickSens, Peek, Viz, SongPop,
    Notifs, BtPops, NetPops, DlPops, KbPops, DevPops, CallPop,
    Calls, Share, Cam, MicItem,
    Discord, DcAccount, DcGame, DcSong, DcAi, DcClawd, DcStats, DcTitle, DcDsh, DcTimer, DcIdle,
    Checkins, CheckinMins,
    NpOn, NpKey, NpLyrics, NpOpen, NpLock,
    Version, OpenLog, Report, Redetect, Quit,
}

pub enum Kind {
    Toggle(bool),
    Choice(String),
    Button(String),
    Info,
}
pub struct Row {
    pub opt: Opt,
    pub label: String,
    pub sub: String,
    pub kind: Kind,
    pub enabled: bool,
}
fn account_name(s: &Settings) -> String {
    if s.dc_account.is_empty() {
        return "All accounts".into();
    }
    match crate::discord::accounts().into_iter().find(|a| a.0 == s.dc_account) {
        Some((_, n)) if n.chars().count() > 13 => n.chars().take(12).collect::<String>() + "…",
        Some((_, n)) => n,
        None => "Not logged in".into(),
    }
}
/// the choices of "AI on the card", as (Claude, Codex, Codex first)
pub const AI: [(bool, bool, bool); 5] = [(true, true, false), (true, true, true), (true, false, false), (false, true, false), (false, false, false)];
fn ai_choice(s: &Settings) -> &'static str {
    match (s.dc_claude, s.dc_codex) {
        (true, true) if s.dc_codex_first => "Codex + Claude",
        (true, true) => "Claude + Codex",
        (true, false) => "Claude only",
        (false, true) => "Codex only",
        (false, false) => "Off",
    }
}
fn row(opt: Opt, label: &str, sub: &str, kind: Kind) -> Row {
    Row { opt, label: label.into(), sub: sub.into(), kind, enabled: true }
}

pub const PAGES: [(&str, &str); 8] = [
    ("General", "How CanopyWin starts and behaves"),
    ("Island", "When the island shows, hides and comes back"),
    ("Notifications", "Which pop-ups the island shows you"),
    ("Calls & streams", "Call, screen-share, camera and mic indicators"),
    ("Discord", "What your Discord profile shows (Rich Presence)"),
    ("Claude Code", "Claude Code on the island"),
    ("Music view", "Covers and lyrics on the whole screen"),
    ("About", "Version, logs and troubleshooting"),
];

pub const IDLE: [u32; 6] = [0, 5, 10, 20, 30, 60];
pub const PEEK: [u32; 5] = [3, 5, 10, 20, 30];
pub const SENS: [&str; 3] = ["Easy", "Normal", "Hard"];
pub const CHECKIN: [u32; 4] = [10, 20, 30, 60];

/// what the rows need to know besides the settings file
pub struct View<'a> {
    pub s: &'a Settings,
    pub login: bool,
    pub widget: bool,
    pub lang: String,
    pub capture: bool, // waiting for a new shortcut
    pub note: String,  // why the last one didn't work
    pub lock_note: String,
}

pub fn rows(page: usize, v: &View) -> Vec<Row> {
    use Kind::*;
    use Opt::*;
    let s = v.s;
    let ai = s.discord && (s.dc_claude || s.dc_codex);
    let secs = |n: u32| if n == 0 { "Never".to_string() } else { format!("{n} s") };
    match page {
        0 => vec![
            row(Login, "Launch at login", "Start CanopyWin when you sign in to Windows", Toggle(v.login)),
            row(Lang, "Language", "Language of the island's labels", Choice(v.lang.clone())),
            row(HideFs, "Hide in full-screen apps", "Get out of the way of games and videos", Toggle(s.hide_fs)),
            row(HideOsd, "Replace the Windows volume pop-up", "Volume and brightness show on the island instead", Toggle(s.hide_osd)),
            row(Wheel, "Scroll to change volume", "Scroll the mouse wheel over the island", Toggle(s.wheel_volume)),
            row(Clip, "Clipboard alerts", "A small pop when you copy something", Toggle(s.clip_alert)),
            row(Widget, "Floating music widget", "A draggable player card  (Ctrl+Alt+E)", Toggle(v.widget)),
        ],
        1 => vec![
            row(Pin, "Keep the island open", "Always show the expanded island", Toggle(s.pin_open)),
            row(Idle, "Auto-hide when idle", "Slide away when only music is on it", Choice(secs(s.idle_secs))),
            row(SongPop, "Open on a new song", "Pop the island open for a moment when the song changes", Toggle(s.song_pop)),
            row(Viz, "Music-synced bars", "The bars next to the album art follow the real audio", Toggle(s.viz)),
            row(Stealth, "Stay hidden", "Only come out when you call it with the mouse", Toggle(s.stealth)),
            Row { enabled: s.stealth, ..row(Flick, "Show with a fast flick", "Flick the mouse up into the top edge", Toggle(s.flick)) },
            Row { enabled: s.stealth && s.flick, ..row(FlickSens, "Flick sensitivity", "How fast the flick has to be", Choice(SENS[(s.flick_sens as usize).min(2)].into())) },
            Row { enabled: s.stealth, ..row(Knock, "Show with a knock-knock", "Bump the top edge twice, quickly", Toggle(s.knock)) },
            Row { enabled: s.stealth, ..row(Peek, "Stay out for", "How long the island stays after you call it", Choice(secs(s.peek_secs))) },
        ],
        2 => vec![
            row(Notifs, "App notifications", "Messages from Discord, WhatsApp, mail and other apps", Toggle(s.notifs)),
            row(BtPops, "Bluetooth devices", "Connected, disconnected and low battery", Toggle(s.bt_pops)),
            row(NetPops, "Network", "Wi-Fi, internet and VPN changes", Toggle(s.net_pops)),
            row(DevPops, "Audio device changes", "When your sound output switches", Toggle(s.dev_pops)),
            row(DlPops, "Downloads", "When a download finishes", Toggle(s.dl_pops)),
            row(KbPops, "Keyboard layout", "When you switch the input language", Toggle(s.kb_pops)),
        ],
        3 => vec![
            row(Calls, "Detect calls", "Discord, Teams, WhatsApp, Zoom and other call apps", Toggle(s.calls)),
            Row { enabled: s.calls, ..row(CallPop, "Call summary", "\"Call ended · 12 min\" when you hang up", Toggle(s.call_pop)) },
            row(Share, "Detect screen sharing", "Streams and screen shares, with a LIVE badge", Toggle(s.share)),
            row(Cam, "Camera indicator", "Show when an app uses your camera", Toggle(s.cam)),
            row(MicItem, "Microphone indicator", "Show when an app outside a call uses your mic", Toggle(s.mic_item)),
        ],
        4 => vec![
            row(Discord, "Show CanopyWin on Discord", "Rich Presence on your Discord profile", Toggle(s.discord)),
            Row { enabled: s.discord, ..row(DcAccount, "Discord account", "Which logged-in account shows the card (the standalone cards follow this too)", Choice(account_name(s))) },
            Row { enabled: s.discord, ..row(DcGame, "The game you're playing", "\"Playing War Thunder\"", Toggle(s.dc_game)) },
            Row { enabled: s.discord, ..row(DcSong, "The song you're listening to", "Title and artist", Toggle(s.dc_song)) },
            Row { enabled: s.discord, ..row(DcAi, "AI on the card", "Status, art and stats of Claude Code, Codex / ChatGPT, or both", Choice(ai_choice(s).into())) },
            Row { enabled: ai, ..row(DcClawd, "Big AI art", "Clawd or the animated Codex pet as the big picture, CanopyWin in the corner", Toggle(s.dc_clawd)) },
            Row { enabled: ai, ..row(DcStats, "AI usage stats", "Take turns showing tokens, models, prompts and active time", Toggle(s.dc_stats)) },
            Row { enabled: ai && s.dc_clawd, ..row(DcTitle, "Use the AI's name as title", "\"Claude Code\" or \"Codex\" instead of \"CanopyWin\"", Toggle(s.dc_title)) },
            Row { enabled: s.discord, ..row(DcDsh, "DeepSeek Harness status", "Working / open, the model, with the DeepSeek badge", Toggle(s.dc_dsh)) },
            Row { enabled: s.discord, ..row(DcTimer, "Elapsed time", "\"00:42 elapsed\" on the card", Toggle(s.dc_timer)) },
            Row { enabled: s.discord, ..row(DcIdle, "Show when nothing's going on", "Otherwise the card disappears until something happens", Toggle(s.dc_idle)) },
        ],
        5 => vec![
            row(Checkins, "Hello messages", "Small check-ins from Claude now and then", Toggle(s.checkins)),
            Row { enabled: s.checkins, ..row(CheckinMins, "How often", "Roughly how often a check-in comes", Choice(format!("{} min", s.checkin_mins))) },
        ],
        6 => vec![
            row(NpOn, "Full-screen music view", "Covers, synced lyrics and controls over the whole screen", Toggle(s.np_on)),
            Row {
                enabled: s.np_on,
                ..row(
                    NpKey,
                    "Shortcut",
                    if !v.note.is_empty() { &v.note } else if v.capture { "Press the new keys, or Esc to cancel" } else { "Opens and closes the view. Click to change it" },
                    Button(if v.capture { "Press keys\u{2026}".into() } else { crate::settings::key_name(s.np_mods, s.np_vk) }),
                )
            },
            Row { enabled: s.np_on, ..row(NpLyrics, "Synced lyrics", "Looks up the title and artist on lrclib.net while the view is open", Toggle(s.np_lyrics)) },
            Row {
                enabled: s.np_on,
                ..row(NpLock, "Replace Win+L", if v.lock_note.is_empty() { "Win+L and sleep show the music view. Opens with your Windows password" } else { &v.lock_note }, Toggle(s.np_lock))
            },
            Row { enabled: s.np_on, ..row(NpOpen, "Try it", "Open the view now", Button("Open".into())) },
        ],
        _ => vec![
            row(Version, &format!("CanopyWin {}", env!("CARGO_PKG_VERSION")), "Dynamic Island for Windows · native build", Info),
            row(OpenLog, "Log file", "What CanopyWin has been doing", Button("Open".into())),
            row(Report, "Diagnostic report", "Saves a report you can share when something's wrong", Button("Save".into())),
            row(Redetect, "Hardware", "Look again for battery, brightness, Wi-Fi and Bluetooth", Button("Re-detect".into())),
            row(Quit, "Quit CanopyWin", "Close the island until you start it again", Button("Quit".into())),
        ],
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Page(usize),
    Row(usize, i32), // row index, direction (0 = the whole row / toggle)
    Close,
}

pub struct SettingsWin {
    pub hwnd: HWND,
    pub scale: f32,
    surf: Option<Surface>,
    pub page: usize,
    pub hover: Option<Hit>,
    pub press: Option<Hit>,
    regions: Vec<(R, Hit)>,
    pub scroll: f32,
    max_scroll: f32,
    pub dirty: bool,
    pub capture: bool,
    pub note: String,
    pub lock_note: String,
}

impl SettingsWin {
    pub fn new(hwnd: HWND, scale: f32) -> SettingsWin {
        SettingsWin { hwnd, scale, surf: None, page: 0, hover: None, press: None, regions: vec![], scroll: 0.0, max_scroll: 0.0, dirty: true, capture: false, note: String::new(), lock_note: String::new() }
    }
    pub fn px(&self) -> (i32, i32) {
        ((W * self.scale).ceil() as i32, (H * self.scale).ceil() as i32)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.regions.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }
    /// empty parts of the header and sidebar drag the window
    pub fn is_drag(&self, x: f32, y: f32) -> bool {
        let card = R::new(M, M, W - 2.0 * M, H - 2.0 * M);
        card.contains(x, y) && self.hit(x, y).is_none() && (y < card.y + 78.0 || x < card.x + SIDE)
    }
    pub fn set_hover(&mut self, h: Option<Hit>) {
        if h != self.hover {
            self.hover = h;
            self.dirty = true;
        }
    }
    pub fn wheel(&mut self, delta: f32) {
        let s = (self.scroll - delta).clamp(0.0, self.max_scroll);
        if s != self.scroll {
            self.scroll = s;
            self.dirty = true;
        }
    }
    pub fn go(&mut self, page: usize) {
        if page != self.page {
            self.page = page;
            self.note.clear();
            self.scroll = 0.0;
            self.dirty = true;
        }
    }

    pub fn render(&mut self, g: &Gfx, v: &View) {
        self.dirty = false;
        let (pw, ph) = self.px();
        if self.surf.as_ref().map(|s| s.w != pw as u32 || s.h != ph as u32).unwrap_or(true) {
            self.surf = g.surface(pw as u32, ph as u32);
        }
        let Some(surf) = self.surf.take() else { return };
        g.begin(&surf, self.scale);
        self.regions.clear();
        let card = R::new(M, M, W - 2.0 * M, H - 2.0 * M);
        let rad = 18.0;
        // shadow
        for i in 0..7 {
            let gr = i as f32 * 2.0;
            g.rrect(R::new(card.x - gr, card.y - gr + 4.0, card.w + gr * 2.0, card.h + gr * 2.0), rad + gr, C(0.0, 0.0, 0.0, 0.035));
        }
        let geom = g.rrect_geom(card, rad);
        g.push_layer(geom.as_ref(), 1.0);
        g.rect(card, C::hex(0x15171c));
        let side = R::new(card.x, card.y, SIDE, card.h);
        g.rect(side, C::hex(0x0d0e12));
        g.rect(R::new(side.x + side.w - 1.0, side.y, 1.0, side.h), WHITE.a(0.06));

        // ---- sidebar ----
        let pill = R::new(side.x + 22.0, side.y + 26.0, 46.0, 16.0);
        g.rrect(pill, 8.0, BLACK);
        g.rrect_stroke(pill, 8.0, WHITE.a(0.25), 1.0);
        g.circle(pill.x + pill.w - 9.0, pill.y + 8.0, 2.6, C::hex(0x34c759));
        g.text("CanopyWin", R::new(side.x + 78.0, side.y + 18.0, 120.0, 20.0), &f(15.0, 700), WHITE, Align::L);
        g.text("Settings", R::new(side.x + 78.0, side.y + 37.0, 120.0, 16.0), &f(11.5, 400), WHITE.a(0.5), Align::L);
        for (i, (name, _)) in PAGES.iter().enumerate() {
            let r = R::new(side.x + 12.0, side.y + 84.0 + i as f32 * 40.0, SIDE - 24.0, 34.0);
            let sel = i == self.page;
            let hov = self.hover == Some(Hit::Page(i));
            if sel {
                g.rrect(r, 10.0, WHITE.a(0.10));
                g.rrect(R::new(r.x, r.y + 9.0, 3.0, 16.0), 1.5, C::hex(0x0a84ff));
            } else if hov {
                g.rrect(r, 10.0, WHITE.a(0.05));
            }
            let ic = match i {
                0 => icons::monitor(),
                1 => icons::sun(),
                2 => icons::bell(),
                3 => icons::phone("#ffffff"),
                4 => icons::bolt(),
                5 => icons::claude("#d97757"),
                6 => icons::lyrics(),
                _ => icons::shield(),
            };
            g.push_layer(None, if sel { 1.0 } else { 0.7 });
            g.icon(&ic, r.x + 12.0, r.y + 9.0, 16.0);
            g.pop_layer();
            g.text(name, R::new(r.x + 38.0, r.y, r.w - 44.0, r.h), &f(13.0, if sel { 600 } else { 400 }), WHITE.a(if sel { 1.0 } else { 0.7 }), Align::L);
            self.regions.push((r, Hit::Page(i)));
        }
        g.text(&format!("v{}", env!("CARGO_PKG_VERSION")), R::new(side.x + 22.0, side.y + side.h - 34.0, 120.0, 16.0), &f(11.0, 400), WHITE.a(0.3), Align::L);

        // ---- content ----
        let cx = side.x + SIDE;
        let cw = card.x + card.w - cx;
        let (title, desc) = PAGES[self.page.min(PAGES.len() - 1)];
        g.text(title, R::new(cx + 30.0, card.y + 24.0, cw - 100.0, 28.0), &f(22.0, 700), WHITE, Align::L);
        g.text(desc, R::new(cx + 30.0, card.y + 52.0, cw - 100.0, 18.0), &f(12.0, 400), WHITE.a(0.5), Align::L);
        let cr = R::new(card.x + card.w - 44.0, card.y + 16.0, 28.0, 28.0);
        if self.hover == Some(Hit::Close) {
            g.rrect(cr, 8.0, C::hex(0xff453a).a(0.9));
        }
        g.icon(&icons::close(), cr.x + 8.0, cr.y + 8.0, 12.0);
        self.regions.push((cr, Hit::Close));

        let list = R::new(cx, card.y + TOP - 8.0, cw, card.h - TOP);
        let rows = rows(self.page, v);
        let total = rows.len() as f32 * (ROW_H + ROW_GAP) + 16.0;
        self.max_scroll = (total - list.h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll);
        g.clip(list);
        for (i, r) in rows.iter().enumerate() {
            let y = list.y + 8.0 - self.scroll + i as f32 * (ROW_H + ROW_GAP);
            let rr = R::new(cx + 24.0, y, cw - 48.0, ROW_H);
            if rr.y + rr.h < list.y || rr.y > list.y + list.h {
                continue;
            }
            let hov = matches!(self.hover, Some(Hit::Row(j, _)) if j == i) && r.enabled && !matches!(r.kind, Kind::Info);
            g.rrect(rr, 12.0, WHITE.a(if hov { 0.065 } else { 0.035 }));
            let a = if r.enabled { 1.0 } else { 0.35 };
            let ctrl_w = match &r.kind {
                Kind::Toggle(_) => 60.0,
                Kind::Choice(_) => 170.0,
                Kind::Button(b) => g.measure(b, &f(12.5, 600)) + 50.0,
                Kind::Info => 0.0,
            };
            let tw = rr.w - 32.0 - ctrl_w;
            g.text(&r.label, R::new(rr.x + 18.0, rr.y + 11.0, tw, 22.0), &f(13.5, 600), WHITE.a(a), Align::L);
            g.text(&r.sub, R::new(rr.x + 18.0, rr.y + 33.0, tw, 18.0), &f(11.5, 400), WHITE.a(0.5 * a), Align::L);
            let vis = |rg: R| rg.y >= list.y && rg.y + rg.h <= list.y + list.h;
            if r.enabled && !matches!(r.kind, Kind::Info) && vis(rr) {
                self.regions.push((rr, Hit::Row(i, 0)));
            }
            let right = rr.x + rr.w - 18.0;
            match &r.kind {
                Kind::Toggle(on) => {
                    let t = R::new(right - 44.0, rr.y + (ROW_H - 24.0) / 2.0, 44.0, 24.0);
                    g.rrect(t, 12.0, if *on { C::hex(0x34c759).a(a) } else { WHITE.a(0.16 * a) });
                    let kx = if *on { t.x + t.w - 12.0 } else { t.x + 12.0 };
                    g.circle(kx, t.y + 12.0, 9.5, WHITE.a(a));
                }
                Kind::Choice(val) => {
                    let c = R::new(right - 160.0, rr.y + (ROW_H - 30.0) / 2.0, 160.0, 30.0);
                    g.rrect(c, 15.0, WHITE.a(0.08 * a));
                    let l = R::new(c.x, c.y, 34.0, c.h);
                    let rt = R::new(c.x + c.w - 34.0, c.y, 34.0, c.h);
                    for (rg, dir, s) in [(l, -1, "‹"), (rt, 1, "›")] {
                        if self.hover == Some(Hit::Row(i, dir)) && r.enabled {
                            g.rrect(rg.grow(-3.0), 12.0, WHITE.a(0.10));
                        }
                        g.text(s, R::new(rg.x, rg.y - 2.0, rg.w, rg.h), &f(18.0, 600), WHITE.a(0.8 * a), Align::C);
                        if r.enabled && vis(rr) {
                            self.regions.push((rg, Hit::Row(i, dir)));
                        }
                    }
                    g.text(val, R::new(c.x + 34.0, c.y, c.w - 68.0, c.h), &f(12.5, 600), WHITE.a(a), Align::C);
                }
                Kind::Button(b) => {
                    let bw = g.measure(b, &f(12.5, 600)) + 32.0;
                    let br = R::new(right - bw, rr.y + (ROW_H - 30.0) / 2.0, bw, 30.0);
                    let danger = r.opt == Opt::Quit;
                    let base = if danger { C::hex(0xff453a) } else { WHITE };
                    g.rrect(br, 15.0, base.a(if hov { 0.30 } else { 0.16 }));
                    g.text(b, br, &f(12.5, 600), if danger { C::hex(0xff6961) } else { WHITE }, Align::C);
                }
                Kind::Info => {}
            }
        }
        g.unclip();
        // scroll hint
        if self.max_scroll > 0.0 {
            let track = list.h - 16.0;
            let th = (track * list.h / total).max(30.0);
            let ty = list.y + 8.0 + (track - th) * (self.scroll / self.max_scroll);
            g.rrect(R::new(card.x + card.w - 8.0, ty, 3.0, th), 1.5, WHITE.a(0.18));
        }
        g.pop_layer();
        g.rrect_stroke(card, rad, WHITE.a(0.09), 1.0);
        g.present_keep(self.hwnd, &surf);
        self.surf = Some(surf);
    }
}

/// next value in a list of choices (wraps around)
pub fn cycle<T: PartialEq + Copy>(list: &[T], cur: T, dir: i32) -> T {
    let i = list.iter().position(|x| *x == cur).unwrap_or(0) as i32;
    let n = list.len() as i32;
    list[(((i + if dir == 0 { 1 } else { dir }) % n + n) % n) as usize]
}
