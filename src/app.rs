// The UI-thread application: owns the islands, the widget, the tray icon and all shown state.
use crate::data::*;
use crate::gfx::*;
use crate::icons;
use crate::island::*;
use crate::model::*;
use crate::settings;
use crate::util::*;
use crate::widget::*;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::Storage::FileSystem::GetLogicalDrives;
use windows::Win32::System::Power::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ID_FRAME: usize = 1;
pub const ID_TICK: usize = 2;
pub const ID_DEADLINE: usize = 3;
pub const ID_POLLCUR: usize = 4;
pub const ID_TOPMOST: usize = 5;
pub const ID_REBUILD: usize = 6;
pub const ID_DRIVES: usize = 7;

pub const HK_VUP: i32 = 1;
pub const HK_VDOWN: i32 = 2;
pub const HK_VMUTE: i32 = 3;
pub const HK_WIDGET: i32 = 10;
pub const HK_NOW: i32 = 11;
pub const HK_LOCK: i32 = 12;

const M_WIDGET: u32 = 100;
const M_LOGIN: u32 = 101;
const M_HIDEOSD: u32 = 102;
const M_PIN: u32 = 103;
const M_HIDEFS: u32 = 104;
const M_CLIP: u32 = 105;
const M_WHEEL: u32 = 106;
const M_TIMER0: u32 = 110;
const M_TIMERX: u32 = 119;
const M_SWTOGGLE: u32 = 120;
const M_SWRESET: u32 = 121;
const M_LANGAUTO: u32 = 130;
const M_LANG0: u32 = 131;
const M_REDETECT: u32 = 190;
const M_DIAG: u32 = 191;
const M_QUIT: u32 = 199;
const M_CHECKIN: u32 = 107;
const M_DISCORD: u32 = 108;
const M_STEALTH: u32 = 109;
const M_FLICK: u32 = 180;
const M_KNOCK: u32 = 181;
const M_SETTINGS: u32 = 182;
const M_NOW: u32 = 183;
/// small "hi" messages the island drops in now and then
const CHECKINS: [&str; 10] = [
    "Hi 👋",
    "Hey, how's it going?",
    "Still working on something?",
    "Remember to drink some water 💧",
    "Hi again 👋",
    "Take a short break if you need one",
    "Hope your day is going well",
    "I'm here if you need anything",
    "Don't forget to stretch",
    "Hey 👋 just checking in",
];
const TIMERS: [i64; 6] = [5, 10, 15, 25, 45, 60];

pub fn fmt_time(locale: &[u16]) -> String {
    let mut buf = [0u16; 64];
    let loc = if locale.is_empty() { PCWSTR::null() } else { PCWSTR(locale.as_ptr()) };
    let n = unsafe { GetTimeFormatEx(loc, TIME_NOSECONDS, None, PCWSTR::null(), Some(&mut buf)) };
    if n > 0 {
        from_wide(&buf)
    } else {
        String::new()
    }
}
pub fn fmt_date(locale: &[u16], lang: &str) -> String {
    let mut buf = [0u16; 128];
    let loc = if locale.is_empty() { PCWSTR::null() } else { PCWSTR(locale.as_ptr()) };
    let fmt = wide(if lang == "en" { "dddd, MMMM d" } else if lang == "ja" || lang == "zh" || lang == "ko" { "M/d dddd" } else { "dddd d MMMM" });
    let n = unsafe { GetDateFormatEx(loc, ENUM_DATE_FORMATS_FLAGS(0), None, PCWSTR(fmt.as_ptr()), Some(&mut buf), PCWSTR::null()) };
    if n > 0 {
        from_wide(&buf)
    } else {
        String::new()
    }
}

pub struct App {
    pub d: Data,
    pub g: Gfx,
    pub islands: Vec<Island>,
    pub widget: Option<Widget>,
    pub settings_win: Option<crate::settings_ui::SettingsWin>,
    pub audio: Option<crate::src_audio::Audio>,
    pub main: HWND,
    rx: Receiver<Ev>,
    frame_iv: u32,
    deadline: Option<Instant>,
    first_media: bool,
    prev_key: Option<String>,
    bat_alert: u32,
    full_shown: bool,
    drives: u32,
    clip_t: Instant,
    checkin_at: Instant,
    checkin_n: usize,
    wheel_acc: i32,
    hotkeys: bool,
    pub tray_icon: HICON,
    pub np: Option<crate::nowplaying::NowPlaying>,
    hist: crate::nowplaying::History,
    lyrics: Option<(String, Option<crate::lyrics::Lines>)>,
    np_hk: bool,
    lock_hk: bool,
    covers: Vec<HWND>,              // black windows on the other screens while locked
    locking: Option<(Instant, bool)>, // a real lock was asked for
    lock_at: Option<Instant>,         // the same, once the fade to black is done
    pin_fails: u32,
    power_off: bool,     // asleep, or the screen is off
    power_back: Instant, // when to take Win+L again after that
    slept: bool,         // the view stands in for the lock while the PC sleeps
    wake_grace: Instant, // time for the view to get the keyboard back after waking
    win_locked: bool,    // Windows' own lock screen is up
}

impl App {
    pub fn new(main: HWND, rx: Receiver<Ev>, g: Gfx) -> App {
        let s = settings::load();
        let mut d = Data::new(s);
        apply_lang(&mut d);
        let mut a = App {
            d,
            g,
            islands: vec![],
            widget: None,
            audio: crate::src_audio::Audio::new(),
            main,
            rx,
            frame_iv: 0,
            deadline: None,
            first_media: true,
            prev_key: None,
            bat_alert: 100,
            full_shown: false,
            drives: unsafe { GetLogicalDrives() },
            clip_t: Instant::now(),
            checkin_at: Instant::now() + Duration::from_secs(10 * 60),
            checkin_n: (now_ms() as usize / 1000) % CHECKINS.len(),
            wheel_acc: 0,
            hotkeys: false,
            tray_icon: HICON::default(),
            settings_win: None,
            np: None,
            hist: crate::nowplaying::History::load(),
            lyrics: None,
            np_hk: false,
            lock_hk: false,
            covers: vec![],
            locking: None,
            lock_at: None,
            pin_fails: 0,
            power_off: false,
            power_back: Instant::now(),
            slept: false,
            wake_grace: Instant::now(),
            win_locked: false,
        };
        a.d.vol = a.audio.as_ref().and_then(|x| x.state());
        a.read_battery(false);
        a
    }

    // ---------- windows ----------
    pub fn rebuild_islands(&mut self) {
        // its size no longer fits the screen; as a lock screen it must not just vanish
        if self.is_locked() {
            self.real_lock("key, button or system");
        } else {
            self.drop_now();
        }
        for i in self.islands.drain(..) {
            unsafe {
                let _ = DestroyWindow(i.hwnd);
            }
        }
        let mut mons: Vec<(RECT, f32)> = vec![];
        unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
            let v = &mut *(l.0 as *mut Vec<(RECT, f32)>);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(hm, &mut mi).as_bool() {
                let (mut dx, mut dy) = (96u32, 96u32);
                let _ = GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                v.push((mi.rcMonitor, dx as f32 / 96.0));
            }
            TRUE
        }
        unsafe {
            let _ = EnumDisplayMonitors(HDC::default(), None, Some(cb), LPARAM(&mut mons as *mut _ as isize));
        }
        logm(&format!("displays: {}", mons.len()));
        for (r, s) in mons {
            let hw = crate::create_island_window();
            if hw.is_none() {
                logm(&format!("island window failed: {:?}", windows::core::Error::from_win32()));
            }
            if let Some(h) = hw {
                let mut isl = Island::new(h, r, s);
                let (x, y) = isl.px_pos();
                let (w, hh) = isl.px_size();
                unsafe {
                    let _ = SetWindowPos(h, HWND_TOPMOST, x, y, w, hh, SWP_NOACTIVATE);
                }
                if self.d.s.pin_open {
                    isl.pin(true, &self.d);
                }
                isl.render(&self.d, &self.g);
                unsafe {
                    let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                }
                self.islands.push(isl);
            }
        }
        self.apply_fs();
        self.pump();
    }

    pub fn toggle_widget(&mut self) {
        if let Some(w) = self.widget.take() {
            unsafe {
                let _ = DestroyWindow(w.hwnd);
            }
            self.d.s.widget_open = false;
            settings::save(&self.d.s);
            return;
        }
        let Some(h) = crate::create_widget_window() else { return };
        let scale = unsafe { GetDpiForWindow(h) as f32 / 96.0 }.max(1.0);
        let mut w = Widget::new(h, scale);
        let (pw, ph) = w.px();
        let pos = self.d.s.widget_pos.filter(|(x, y)| on_screen(*x, *y)).unwrap_or_else(|| unsafe {
            let mut wa = RECT::default();
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            (wa.right - pw - 16, wa.bottom - ph - 16)
        });
        unsafe {
            let _ = SetWindowPos(h, HWND_TOPMOST, pos.0, pos.1, pw, ph, SWP_NOACTIVATE);
        }
        w.render(&self.d, &self.g);
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        self.widget = Some(w);
        self.d.s.widget_open = true;
        settings::save(&self.d.s);
    }
    pub fn widget_moved(&mut self) {
        if let Some(w) = &self.widget {
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(w.hwnd, &mut r);
            }
            self.d.s.widget_pos = Some((r.left, r.top));
            settings::save(&self.d.s);
        }
    }

    fn apply_fs(&mut self) {
        // the music view covers the screen and has its own controls
        let hide = self.np.is_some() || (self.d.s.hide_fs && self.d.fullscreen);
        for i in &mut self.islands {
            if hide != i.hidden {
                i.hidden = hide;
                unsafe {
                    let _ = ShowWindow(i.hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
                }
                i.dirty = true;
            }
        }
    }

    pub fn set_hotkeys(&mut self, on: bool) {
        unsafe {
            if on && !self.hotkeys {
                // owning the volume keys means Windows never draws its own volume pop-up
                let _ = RegisterHotKey(self.main, HK_VUP, HOT_KEY_MODIFIERS(0), VK_VOLUME_UP.0 as u32);
                let _ = RegisterHotKey(self.main, HK_VDOWN, HOT_KEY_MODIFIERS(0), VK_VOLUME_DOWN.0 as u32);
                let _ = RegisterHotKey(self.main, HK_VMUTE, HOT_KEY_MODIFIERS(0), VK_VOLUME_MUTE.0 as u32);
            } else if !on && self.hotkeys {
                let _ = UnregisterHotKey(self.main, HK_VUP);
                let _ = UnregisterHotKey(self.main, HK_VDOWN);
                let _ = UnregisterHotKey(self.main, HK_VMUTE);
            }
        }
        self.hotkeys = on;
    }
    pub fn hotkey(&mut self, id: i32) {
        match id {
            HK_VUP => self.vol_step(2),
            HK_VDOWN => self.vol_step(-2),
            HK_VMUTE => self.vol_step(0),
            HK_WIDGET => self.toggle_widget(),
            HK_NOW => self.toggle_now(),
            HK_LOCK if crate::lock::asked() => self.music_lock(),
            _ => {}
        }
    }

    // ---------- the full-screen music view ----------
    /// (un)registers its shortcut to match the settings; false when another program already owns the keys
    pub fn sync_now_key(&mut self) -> bool {
        unsafe {
            if self.np_hk {
                let _ = UnregisterHotKey(self.main, HK_NOW);
                self.np_hk = false;
            }
            if !self.d.s.np_on {
                return true;
            }
            self.np_hk = RegisterHotKey(self.main, HK_NOW, HOT_KEY_MODIFIERS(self.d.s.np_mods) | MOD_NOREPEAT, self.d.s.np_vk).is_ok();
        }
        if !self.np_hk {
            logm(&format!("music view: {} is taken by another program", settings::key_name(self.d.s.np_mods, self.d.s.np_vk)));
        }
        self.np_hk
    }
    /// a key press in the settings window while it waits for a new shortcut; true = used up
    pub fn capture_key(&mut self, vk: u32) -> bool {
        if !self.settings_win.as_ref().map(|s| s.capture).unwrap_or(false) {
            return false;
        }
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let mods = [(VK_MENU, 1), (VK_CONTROL, 2), (VK_SHIFT, 4), (VK_LWIN, 8), (VK_RWIN, 8)].iter().fold(0, |m, (k, b)| if down(*k) { m | b } else { m });
        // a modifier on its own: keep waiting
        if [0x10, 0x11, 0x12, 0x5B, 0x5C].contains(&vk) || (0xA0..=0xA5).contains(&vk) {
            return true;
        }
        if vk == VK_ESCAPE.0 as u32 {
            self.end_capture(String::new());
            return true;
        }
        if !settings::key_ok(mods, vk) {
            self.set_note("Use Ctrl, Alt or Win with a key, or an F key", true);
            return true;
        }
        let old = (self.d.s.np_mods, self.d.s.np_vk);
        (self.d.s.np_mods, self.d.s.np_vk) = (mods, vk);
        if self.sync_now_key() {
            settings::save(&self.d.s);
            self.end_capture(String::new());
        } else {
            let n = format!("{} is used by another program", settings::key_name(mods, vk));
            (self.d.s.np_mods, self.d.s.np_vk) = old;
            self.end_capture(n);
        }
        true
    }
    fn lock_note(&mut self, n: &str) {
        if let Some(sw) = &mut self.settings_win {
            sw.lock_note = n.into();
            sw.dirty = true;
        }
        self.pump();
    }
    fn set_note(&mut self, n: &str, capture: bool) {
        if let Some(sw) = &mut self.settings_win {
            sw.note = n.into();
            sw.capture = capture;
            sw.dirty = true;
        }
        self.pump();
    }
    pub fn end_capture(&mut self, note: String) {
        if self.settings_win.as_ref().map(|s| s.capture).unwrap_or(false) {
            self.sync_now_key();
            self.set_note(&note, false);
        }
    }
    // ---------- as the lock screen (Win+L) ----------
    fn is_locked(&self) -> bool {
        self.np.as_ref().map(|n| n.locked).unwrap_or(false)
    }
    /// makes Win+L ours or gives it back, to match the settings
    pub fn sync_lock(&mut self) {
        let on = self.d.s.np_on && self.d.s.np_lock;
        unsafe {
            if self.lock_hk {
                let _ = UnregisterHotKey(self.main, HK_LOCK);
                self.lock_hk = false;
            }
            if !on || !crate::lock::set_policy(true) {
                crate::lock::watch_keys(None, Some(false));
                if self.d.s.np_lock {
                    crate::lock::set_policy(false);
                }
                return;
            }
            crate::lock::start_guard();
            self.lock_hk = RegisterHotKey(self.main, HK_LOCK, MOD_WIN | MOD_NOREPEAT, crate::lock::FILLER as u32).is_ok();
            crate::lock::BY_HOTKEY.store(self.lock_hk, std::sync::atomic::Ordering::SeqCst);
        }
        logm(&format!("music lock: on (hotkey: {})", self.lock_hk));
        crate::lock::watch_keys(None, Some(true));
    }
    pub fn lock_key(&mut self, what: usize, show: bool) {
        match what {
            1 => self.music_lock(),
            3 => {
                if let Some(np) = self.np.as_mut().filter(|n| n.locked && n.pin_open != show) {
                    np.pin_show(show);
                }
            }
            _ => self.leave_lock(),
        }
    }
    /// typed into the view while it is the lock screen; true = used up
    pub fn lock_char(&mut self, c: u16) -> bool {
        let Some(np) = self.np.as_mut().filter(|n| n.locked) else { return false };
        if let Some(pw) = np.pin_char(c) {
            crate::util::spawn("sign-in", move || post(Ev::SignIn(crate::signin::check(pw))));
        }
        true
    }
    pub fn lock_typing(&self) -> bool {
        self.np.as_ref().is_some_and(|n| n.locked && n.pin_open)
    }
    pub fn is_locked_view(&self) -> bool {
        self.is_locked()
    }
    fn sign_in(&mut self, a: crate::signin::Answer) {
        use crate::signin::Answer;
        // a real lock that is already on its way wins
        if !self.is_locked() || self.locking.is_some() || self.lock_at.is_some() {
            return;
        }
        if let Answer::Windows(code) = a {
            logm(&format!("music lock: Windows wants its own screen (error {code})"));
            return self.fade_lock();
        }
        if a == Answer::Right {
            self.pin_fails = 0;
            logm("music lock: unlocked");
            if let Some(np) = &mut self.np {
                np.unlock();
            }
            self.end_lock();
            return;
        }
        self.pin_fails += 1;
        logm(&format!("music lock: wrong password ({})", self.pin_fails));
        if self.pin_fails >= crate::signin::TRIES {
            return self.fade_lock();
        }
        let left = crate::signin::TRIES - self.pin_fails;
        if let Some(np) = &mut self.np {
            np.pin_wrong(left);
        }
    }
    /// a click or key that means "let me in": the password box
    pub fn leave_lock(&mut self) {
        match &mut self.np {
            Some(np) if np.locked => {
                let on = !np.pin_open;
                np.pin_show(on);
            }
            _ => {}
        }
    }
    /// the real lock, after a short fade to black (Windows' own switch is abrupt)
    fn fade_lock(&mut self) {
        if let (Some(np), None) = (&mut self.np, self.lock_at) {
            np.leaving = true;
            self.lock_at = Some(Instant::now() + Duration::from_millis(200));
        }
    }
    /// the view no longer stands in for a lock
    fn end_lock(&mut self) {
        crate::lock::watch_keys(Some(false), None);
        crate::lock::mark(false);
        crate::lock::box_open(false);
        for c in self.covers.drain(..) {
            unsafe {
                let _ = DestroyWindow(c);
            }
        }
    }
    /// Win+L: the view covers every screen. A second Win+L locks for real.
    pub fn music_lock(&mut self) {
        if self.is_locked() {
            return self.real_lock("key, button or system");
        }
        self.drop_now();
        self.close_settings();
        crate::reply::close(); // a text box that stays above everything
        self.open_now(true);
        if let (true, Some(np)) = (self.is_locked(), &self.np) {
            crate::lock::view_window(np.hwnd);
            crate::lock::box_open(false);
            crate::lock::mark(true);
            crate::lock::resync();
            crate::lock::watch_keys(Some(true), None);
        } else {
            logm("music lock: no view, locking directly");
            self.real_lock("key, button or system");
        }
    }
    /// The view stays up until Windows reports the lock, so the desktop never shows in between.
    pub fn real_lock(&mut self, why: &str) {
        if self.locking.is_none() {
            self.locking = Some((Instant::now(), false));
            logm(&format!("music lock: locking ({why})"));
            crate::lock::lock_now(false);
            if crate::lock::dry() {
                self.session_locked();
            }
        }
    }
    /// Windows is locked now (by us or by anything else)
    pub fn session_locked(&mut self) {
        self.locking = None;
        self.lock_at = None;
        self.pin_fails = 0;
        crate::lock::confirmed();
        crate::lock::resync();
        if self.is_locked() {
            self.drop_now();
        }
        self.sync_policy();
    }
    pub fn windows_locked(&mut self, on: bool) {
        self.win_locked = on;
    }
    /// The policy that gives us Win+L also stops Windows from locking by itself. So it is only on while it is needed:
    /// not while the screen is off, and not while an administrator's window is in front. While the view is the lock
    /// screen it stays on, or Windows would put its own on top after sleep.
    fn sync_policy(&self) {
        if self.d.s.np_on && self.d.s.np_lock && self.locking.is_none() && crate::lock::can_write() {
            crate::lock::set_policy(self.is_locked() || !self.power_off && Instant::now() >= self.power_back && !crate::lock::admin_in_front());
        }
    }
    /// going to sleep or the screen going dark / coming back
    pub fn power(&mut self, off: bool) {
        if off == self.power_off {
            return;
        }
        self.power_off = off;
        logm(&format!("music lock: screen {}", if off { "off or going to sleep" } else { "back on" }));
        if !off {
            // time for Windows to ask for the password on waking, if it wants to
            self.power_back = Instant::now() + Duration::from_secs(10);
        } else if self.is_locked() && !self.slept {
            self.real_lock("screen off"); // left alone: make it a true lock
        } else {
            self.sync_policy();
        }
    }
    /// The PC goes to sleep: it wakes up at the view, as after Win+L.
    pub fn suspend(&mut self) {
        let ours = self.d.s.np_on && self.d.s.np_lock && !self.win_locked && self.locking.is_none() && crate::lock::can_write();
        self.slept |= ours; // before power(), which locks for real when the view is up
        self.power(true);
        if ours && !self.is_locked() {
            logm("music lock: going to sleep");
            self.music_lock();
        }
        self.sync_policy();
    }
    /// someone is back at the PC: from here on the view has to have the keyboard again
    pub fn woke(&mut self) {
        if std::mem::take(&mut self.slept) {
            self.wake_grace = Instant::now() + Duration::from_secs(2);
            if let Some(np) = self.np.as_mut().filter(|n| n.locked) {
                np.had_focus = false;
            }
        }
    }
    pub fn display_changed(&mut self) {
        // another screen may show the desktop
        if self.is_locked() {
            self.real_lock("screens changed");
        }
    }
    /// every 3 s
    fn check_lock(&mut self) {
        if let Some((t, hard)) = self.locking {
            if t.elapsed() > Duration::from_millis(2500) {
                logm("music lock: Windows has not locked yet, trying again");
                self.locking = Some((Instant::now(), !hard));
                crate::lock::lock_now(!hard);
            }
        }
        if let (true, Some(np)) = (self.is_locked(), &self.np) {
            unsafe {
                for h in self.covers.iter().chain([&np.hwnd]) {
                    let _ = SetWindowPos(*h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }

    pub fn toggle_now(&mut self) {
        if self.is_locked() {
            return self.real_lock("key, button or system");
        }
        if let Some(np) = &mut self.np {
            if np.is_closing() { np.reopen() } else { np.close() }
            return;
        }
        if self.d.s.np_on {
            self.open_now(false);
        }
    }
    fn open_now(&mut self, locked: bool) {
        unsafe {
            let prev = GetForegroundWindow();
            let mut p = POINT::default();
            if !locked {
                // the lock screen is always on the main screen, which has (0, 0)
                let _ = GetCursorPos(&mut p);
            }
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY), &mut mi).as_bool() {
                return;
            }
            let r = mi.rcMonitor;
            let Some(h) = crate::create_now_window(r) else {
                logm(&format!("music view: window failed: {}", last_err()));
                return;
            };
            let np = Gfx::new_hw().ok().and_then(|g| crate::nowplaying::NowPlaying::new(h, r, g, false));
            let Some(mut np) = np else {
                let _ = DestroyWindow(h);
                return;
            };
            np.prev_fg = prev;
            np.locked = locked;
            np.render(&self.d, &self.hist, None);
            self.np = Some(np);
            self.apply_fs();
            let _ = SetWindowPos(h, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(h);
            if locked {
                let mons: Vec<RECT> = self.islands.iter().map(|i| i.mon).filter(|m| *m != r).collect();
                for m in mons {
                    if let Some(c) = crate::create_cover_window() {
                        let _ = SetWindowPos(c, HWND_TOPMOST, m.left, m.top, m.right - m.left, m.bottom - m.top, SWP_SHOWWINDOW | SWP_NOACTIVATE);
                        self.covers.push(c);
                    }
                }
            }
        }
    }
    fn drop_now(&mut self) {
        let Some(np) = self.np.take() else { return };
        if np.locked {
            self.end_lock();
        }
        let (h, prev) = (np.hwnd, np.prev_fg);
        drop(np);
        unsafe {
            // hand the focus back to whatever was in front, unless the user already went elsewhere
            if GetForegroundWindow() == h && IsWindow(prev).as_bool() {
                let _ = SetForegroundWindow(prev);
            }
            let _ = DestroyWindow(h);
        }
        self.apply_fs();
    }
    fn pump_now(&mut self) -> bool {
        if self.lock_at.is_some_and(|t| Instant::now() >= t) {
            self.lock_at = None;
            self.real_lock("left the view");
        }
        if self.is_locked() {
            // nothing has the focus while the PC sleeps
            let quiet = self.slept || Instant::now() < self.wake_grace;
            let Some(np) = &mut self.np else { return false };
            crate::lock::box_open(np.pin_open);
            let front = unsafe { GetForegroundWindow() } == np.hwnd;
            if front && !np.had_focus {
                logm(&format!("music lock: view has the keyboard after {:.2} s", np.age()));
            }
            np.had_focus |= front;
            if !front && !np.had_focus {
                // the window that was in front can still be holding on: ask again until the time is up
                let _ = unsafe { SetForegroundWindow(np.hwnd) };
            }
            // something got in front, or the view can't be drawn: that ends in the real lock, never at the desktop
            if (!front && !quiet && (np.had_focus || np.age() > 0.8)) || np.broken() {
                let mut c = [0u16; 64];
                unsafe { GetClassNameW(GetForegroundWindow(), &mut c) };
                let had = np.had_focus;
                self.real_lock(&format!("{} '{}'", if had { "focus went to" } else { "never got the focus from" }, from_wide(&c)));
            }
        }
        let Some(np) = &mut self.np else { return false };
        if np.locked && np.broken() {
            return true;
        }
        if !np.locked { unsafe {
            // another window came to the front on this screen: get out of its way
            let fg = GetForegroundWindow();
            if fg == np.hwnd {
                np.had_focus = true;
            } else if np.had_focus && !fg.0.is_null() && !np.is_closing() && MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(np.hwnd, MONITOR_DEFAULTTONEAREST) {
                np.close();
            }
        } }
        let key = format!("{}|{}", self.d.media.title, self.d.media.artist);
        // the length follows the title a moment later, and the lyrics are matched by it
        let ready = np.song_age() > 0.7 && (self.d.media.dur > 0.0 || np.song_age() > 2.0);
        if self.d.s.np_lyrics && self.d.media.active && !self.d.media.title.is_empty() && np.lyr_asked != key && ready {
            np.lyr_asked = key.clone();
            crate::lyrics::request(key.clone(), self.d.media.title.clone(), self.d.media.artist.clone(), self.d.media.dur);
        }
        for u in self.hist.wanted() {
            crate::src_queue::cover(u);
        }
        let found = self.lyrics.as_ref().filter(|l| l.0 == key).map(|l| &l.1);
        if matches!(found, Some(None)) {
            np.say("No synced lyrics for this song");
        }
        np.render(&self.d, &self.hist, found.and_then(|l| l.as_ref()));
        if np.closed() && !np.locked {
            if np.broken() {
                logm("music view: display device lost");
            }
            self.drop_now();
            return false;
        }
        true
    }
    pub fn now_action(&mut self, a: crate::nowplaying::NAct, frac: f32) {
        use crate::nowplaying::NAct;
        if self.is_locked() {
            match a {
                NAct::OpenApp | NAct::Close => return self.leave_lock(),
                NAct::WinLock => return self.fade_lock(),
                NAct::Layout => return crate::signin::next_layout(),
                _ => {}
            }
        }
        match a {
            NAct::Panel | NAct::WinLock | NAct::Layout => {}
            NAct::Prev => self.island_action(Action::Prev, 0.0),
            NAct::PlayPause => self.island_action(Action::PlayPause, 0.0),
            NAct::Next => self.island_action(Action::Next, 0.0),
            NAct::Seek => self.island_action(Action::Seek, frac),
            NAct::Lyrics => {
                self.d.s.np_lyrics = !self.d.s.np_lyrics;
                settings::save(&self.d.s);
            }
            NAct::OpenApp => {
                let id = self.d.media.app.clone();
                self.drop_now();
                open_media_app(&id);
            }
            NAct::Close => {
                if let Some(np) = &mut self.np {
                    np.close();
                }
            }
        }
    }
    pub fn now_wheel(&mut self, delta: i32) {
        self.wheel_acc += delta;
        while self.wheel_acc.abs() >= 120 {
            let up = self.wheel_acc > 0;
            self.vol_step(if up { 2 } else { -2 });
            self.wheel_acc -= if up { 120 } else { -120 };
        }
    }

    fn vol_step(&mut self, d: i32) {
        if let Some(a) = &self.audio {
            a.step(d);
        }
    }

    // ---------- events ----------
    fn pop_all(&mut self, icon: String, text: String, level: Option<u32>, color: C) {
        for i in &mut self.islands {
            i.show_pop(icon.clone(), text.clone(), level, color);
        }
    }
    fn dirty_all(&mut self) {
        for i in &mut self.islands {
            i.dirty = true;
        }
        if let Some(w) = &mut self.widget {
            w.dirty = true;
        }
    }
    pub fn drain(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            self.on_event(ev);
        }
        self.pump();
    }
    fn on_event(&mut self, ev: Ev) {
        let t = |d: &Data, k: &str| d.t(k);
        match ev {
            Ev::Media(m) => {
                // a new song pops the island open for 3 s (not on start-up)
                let key = format!("{}|{}", m.title, m.artist);
                let old_key = format!("{}|{}", self.d.media.title, self.d.media.artist);
                let pop_open = self.d.s.song_pop && m.active && key != old_key && key != "|" && !self.first_media && self.prev_key.is_some();
                if m.active && key != "|" {
                    self.prev_key = Some(key);
                }
                self.first_media = false;
                let started = m.active && !self.d.media.active;
                self.d.media = m;
                self.hist.source(&self.d.media.app);
                if self.d.media.active {
                    self.hist.touch(&self.d.media.title, &self.d.media.artist);
                }
                if started {
                    for i in &mut self.islands {
                        i.media_started();
                    }
                }
                if pop_open {
                    for i in &mut self.islands {
                        i.auto_open(&self.d);
                    }
                }
                self.dirty_all();
            }
            Ev::MediaArt(b) => {
                if let (Some(b), true) = (&b, self.d.media.active) {
                    self.hist.art(b);
                }
                self.d.art = b.and_then(|b| self.g.load_art(&b));
                self.dirty_all();
            }
            Ev::Vol { vol, mute } => {
                if self.d.vol == Some((vol, mute)) {
                    return;
                }
                self.d.vol = Some((vol, mute));
                self.show_ov(OvKind::Vol { v: vol, mute }, 1800);
                if self.islands.iter().any(|i| i.open) {
                    let s = if mute { "0".to_string() } else { vol.to_string() };
                    for i in &mut self.islands {
                        if i.open {
                            i.show_pop(icons::speaker(vol, mute), format!("{s}%"), Some(if mute { 0 } else { vol }), WHITE);
                        }
                    }
                }
            }
            Ev::AudioDefaultChanged => {
                if let Some(a) = &mut self.audio {
                    if a.attach() {
                        let n = a.dev_name.clone();
                        self.d.vol = a.state();
                        let low = n.to_lowercase();
                        let head = ["head", "buds", "airpod", "earbud", "bluetooth", "hands-free", "handsfree", "headset", "casque", "سماع"].iter().any(|k| low.contains(k));
                        if self.d.s.dev_pops {
                            self.pop_all(if head { icons::headphones() } else { icons::speaker_dev() }, n, None, WHITE);
                        }
                    }
                }
            }
            Ev::SignIn(a) => self.sign_in(a),
            Ev::LockSetup(ok) => {
                self.d.s.np_lock = ok;
                settings::save(&self.d.s);
                self.sync_lock();
                self.lock_note(if ok { "" } else { "Needs your OK in the Windows permission prompt" });
            }
            Ev::Lyrics(key, l) => self.lyrics = Some((key, l)),
            Ev::Queue(q) => self.hist.set_queue(q),
            Ev::QueueArt(url, b) => self.hist.queue_art(url, b),
            Ev::Bright(v) => self.show_ov(OvKind::Bright(v), 1800),
            Ev::LockKey { caps, num, changed_caps } => {
                let k = if changed_caps { OvKind::Key { name: "caps", on: caps } } else { OvKind::Key { name: "num", on: num } };
                self.show_ov(k, 1600);
            }
            Ev::Kb(c) => {
                if !self.d.s.kb_pops {
                    return;
                }
                let s = format!("{} · {}", t(&self.d, "keyboard"), c);
                self.pop_all(icons::keyboard(), s, None, WHITE);
            }
            Ev::Fullscreen(fs) => {
                self.d.fullscreen = fs;
                self.apply_fs();
                self.sync_stealth();
            }
            Ev::Flick(x, y) => {
                logm(&format!("flick: event at {x},{y}, islands {:?}, fullscreen {}", self.islands.iter().map(|i| (i.mon.left, i.mon.top, i.mon.right, i.mon.bottom, i.hidden)).collect::<Vec<_>>(), self.d.fullscreen));
                if self.d.s.stealth {
                    let ps = self.d.s.peek_secs;
                    for i in &mut self.islands {
                        let m = i.mon;
                        if x >= m.left && x < m.right && y >= m.top && y < m.bottom {
                            i.peek(ps);
                        }
                    }
                }
            }
            Ev::Priv { mic, cam, screen, muted, deaf } => {
                let was_call = if self.d.in_call() { self.d.mic.clone() } else { None };
                let was_share = self.d.screen.clone();
                self.d.mic = mic;
                self.d.cam = cam.filter(|_| self.d.s.cam);
                self.d.screen = screen.filter(|_| self.d.s.share);
                self.d.muted = muted;
                self.d.deaf = deaf;
                // a short "how long was that" when a call or a stream ends
                if let Some(c) = was_call.filter(|_| !self.d.in_call()) {
                    let dur = now_ms() - c.since;
                    if dur > 15_000 && self.d.s.call_pop {
                        let s = format!("Call ended · {}", fmt_long(dur));
                        self.pop_all(icons::phone("#ff453a"), s, None, WHITE);
                    }
                } else if let Some(sh) = was_share.filter(|_| self.d.screen.is_none()) {
                    let dur = now_ms() - sh.since;
                    if dur > 15_000 && self.d.s.call_pop {
                        let s = format!("Stream ended · {}", fmt_long(dur));
                        self.pop_all(icons::share("#5e9eff"), s, None, WHITE);
                    }
                }
                if self.d.in_call() {
                    for i in &mut self.islands {
                        if i.notif.as_ref().map(|n| n.call && !n.missed).unwrap_or(false) {
                            i.notif = None;
                        }
                    }
                }
                self.dirty_all();
            }
            Ev::Notif { app, title, body } => {
                if !self.d.s.notifs {
                    return;
                }
                for i in &mut self.islands {
                    i.show_notif(&app, &title, &body, &self.d);
                }
            }
            Ev::BtList(l) => {
                self.d.bt = l;
                self.dirty_all();
            }
            Ev::BtPop { name, level, gone, low } => {
                if !self.d.s.bt_pops {
                    return;
                }
                if gone {
                    let s = format!("{} · {}", name, t(&self.d, "btOff"));
                    self.pop_all(icons::bt(), s, None, WHITE);
                } else if low {
                    let s = format!("{} · {}", name, t(&self.d, "btLow"));
                    self.pop_all(icons::bat_low(), s, level, C::hex(0xff453a));
                } else {
                    let s = if level.is_none() { format!("{} · {}", name, t(&self.d, "wifiOn")) } else { name };
                    self.pop_all(icons::bt(), s, level, C::hex(0x34c759));
                }
            }
            Ev::Wifi(w, changed) => {
                if changed && self.d.s.net_pops {
                    let s = if w.connected { format!("{} · {}", t(&self.d, "wifiOn"), w.ssid) } else { t(&self.d, "wifiOff") };
                    self.pop_all(icons::wifi(w.connected), s, if w.connected { Some(w.signal) } else { None }, WHITE);
                }
                self.d.wifi = Some(w);
                self.dirty_all();
            }
            Ev::Online(o) => {
                if self.d.s.net_pops && self.d.online.is_some() && self.d.online != Some(o) {
                    let s = t(&self.d, if o { "online" } else { "offline" });
                    self.pop_all(icons::wifi(o), s, None, WHITE);
                }
                self.d.online = Some(o);
            }
            Ev::Dl(x) => {
                self.d.dl = x;
                self.dirty_all();
            }
            Ev::DlDone(n) => {
                if !self.d.s.dl_pops {
                    return;
                }
                let s = format!("{} · {}", t(&self.d, "dlDone"), n);
                self.pop_all(icons::download(), s, None, WHITE);
            }
            Ev::Stats { cpu, ram } => {
                self.d.stats = Some((cpu, ram));
                for i in &mut self.islands {
                    if i.open && i.pg == Pg::Status {
                        i.dirty = true;
                    }
                }
            }
            Ev::Weather(w) => {
                self.d.weather = Some(w);
                self.dirty_all();
            }
            Ev::Dnd(b) => {
                let s = t(&self.d, if b { "dndOn" } else { "dndOff" });
                self.pop_all(icons::moon(), s, None, WHITE);
            }
            Ev::Vpn(b) => {
                if !self.d.s.net_pops {
                    return;
                }
                let s = t(&self.d, if b { "vpnOn" } else { "vpnOff" });
                self.pop_all(icons::shield(), s, None, WHITE);
            }
            Ev::Radio { wifi, bt } => {
                if !self.d.s.net_pops {
                    return;
                }
                if !wifi {
                    let s = t(&self.d, "wifiOff");
                    self.pop_all(icons::wifi(false), s, None, WHITE);
                } else if !bt {
                    let s = t(&self.d, "btOff");
                    self.pop_all(icons::bt(), s, None, WHITE);
                } else {
                    let s = t(&self.d, "radiosOn");
                    self.pop_all(icons::bt(), s, None, WHITE);
                }
            }
            Ev::Threads(threads)=>{
                self.d.threads=threads;
                if self.d.offset>=self.d.threads.len(){self.d.offset=0;}
            }
            Ev::History(id,msgs,stamp)=>{
                if self.d.selected.as_ref().is_some_and(|t|t.id==id){
                    self.d.history=msgs;
                    self.d.stamp=stamp;
                    self.d.loading=false;
                }
            }
            Ev::CodexSend(text,target) if !target.is_empty()=>{
                if let Some(t)=self.d.threads.iter().find(|t|t.id==target).cloned(){
                    if !self.d.cx_busy {
                        self.d.cx_busy=true;
                        if self.d.selected.as_ref().is_some_and(|s|s.id==target){
                            self.d.history.push(ChatMsg{kind:0,text:text.clone(),n:1});
                        }
                        crate::codex_chat::reply(t,text);
                    }
                }else{self.pop_all(icons::bell(),"Chat unavailable".into(),None,WHITE);}
            }
            Ev::SavedReply(id,result)=>{
                self.d.cx_busy=false;
                if self.d.selected.as_ref().is_some_and(|s|s.id==id){
                    match result {
                        Ok(answer)=>{
                            if !self.d.history.last().is_some_and(|m|m.kind==1 && m.text==answer){
                                self.d.history.push(ChatMsg{kind:1,text:answer,n:1});
                            }
                            self.d.stamp=None;
                        }
                        Err(msg)=>self.d.history.push(ChatMsg{kind:1,text:msg,n:1}),
                    }
                    for i in &mut self.islands {if i.pg==Pg::Codex {i.chat_scroll=0.0;}}
                }else if let Err(msg)=result{self.pop_all(icons::bell(),msg,None,WHITE);}
            }
            Ev::CodexSend(text,_) => {
                if !self.d.cx_busy {
                    self.d.cx_busy=true;
                    self.d.cx_chat.push(ChatMsg{kind:0,text:text.clone(),n:1});
                    crate::codex_chat::send(text,self.d.cx_id.clone());
                }
            }
            Ev::CodexAnswer(answer,id) => {
                self.d.cx_busy=false;
                self.d.cx_id=id;
                self.d.cx_chat.push(ChatMsg{kind:1,text:answer,n:1});
                for i in &mut self.islands {if i.pg==Pg::Codex {i.chat_scroll=0.0;}}
            }
            Ev::ClaudeSessions(list) => self.claude_files(list),
            Ev::Pop(s) => self.pop_all(icons::claude("#d97757"), s, None, WHITE),
            Ev::ClaudeChat(sid, msgs, title) => {
                if self.d.chat_session().map(|c| c.sid == sid).unwrap_or(false) {
                    self.d.chat = msgs;
                    self.d.chat_sid = sid;
                    self.d.chat_title = title;
                    self.dirty_all();
                }
            }
            Ev::Hw(h) => {
                logm(&format!("this PC has: {h:?}"));
                self.d.hw = h;
                if !self.d.hw.battery {
                    self.d.bat = None;
                }
            }
        }
    }
    // ---------- Claude Code ----------
    fn claude_idx(&mut self, sid: &str, pid: u32) -> Option<usize> {
        // one claude process is one entry (its session id changes on /clear)
        self.d.claude.iter().position(|c| !sid.is_empty() && c.sid == sid).or_else(|| self.d.claude.iter().position(|c| pid != 0 && c.pid == pid))
    }
    /// the session files: who is running, busy or idle
    fn claude_files(&mut self, list: Vec<ClaudeFile>) {
        let mut next: Vec<Claude> = vec![];
        let mut finished = vec![];
        for f in &list {
            let mut c = self.d.claude.iter().find(|c| c.pid == f.pid).cloned().unwrap_or_else(|| Claude {
                since: f.status_at,
                done_at: if f.busy { 0 } else { f.status_at },
                busy: f.busy,
                ..Default::default()
            });
            c.pid = f.pid;
            c.sid = f.sid.clone();
            c.name = f.name.clone();
            c.project = project_of(&f.cwd);
            c.cwd = f.cwd.clone();
            // a hook is fresher than a file written before it
            if f.status_at >= c.hook_at && f.busy != c.busy {
                if f.busy {
                    c.busy = true;
                    c.since = f.status_at;
                    c.tools = 0;
                    c.tool.clear();
                    c.detail.clear();
                } else {
                    c.busy = false;
                    c.waiting = None;
                    c.done_at = f.status_at;
                    finished.push(c.clone());
                }
            }
            next.push(c);
        }
        // sessions only known from hooks (no status file): keep while their process lives
        for c in &self.d.claude {
            if c.pid != 0 && !next.iter().any(|n| n.pid == c.pid) && !list.iter().any(|f| f.pid == c.pid) && crate::src_claude::pid_alive(c.pid) {
                next.push(c.clone());
            }
        }
        self.d.claude = next;
        self.chat_watch();
        for c in finished {
            self.claude_done(&c);
        }
        self.dirty_all();
    }
    /// the hook events: what Claude is doing right now
    pub fn claude_hook(&mut self, h: ClaudeHook) {
        if h.ev.is_empty() || (h.sid.is_empty() && h.pid == 0) {
            return;
        }
        let now = now_ms();
        let i = match self.claude_idx(&h.sid, h.pid) {
            Some(i) => i,
            None => {
                if h.ev == "SessionEnd" {
                    return;
                }
                self.d.claude.push(Claude { pid: h.pid, sid: h.sid.clone(), project: project_of(&h.cwd), cwd: h.cwd.clone(), since: now, ..Default::default() });
                self.d.claude.len() - 1
            }
        };
        let mut done = None;
        let mut ask = None;
        {
            let c = &mut self.d.claude[i];
            if c.pid == 0 {
                c.pid = h.pid;
            }
            if !h.sid.is_empty() {
                c.sid = h.sid.clone();
            }
            c.hook_at = now;
            let start_turn = |c: &mut Claude| {
                if !c.busy {
                    c.busy = true;
                    c.since = now;
                    c.tools = 0;
                }
            };
            match h.ev.as_str() {
                "UserPromptSubmit" => {
                    c.busy = false;
                    start_turn(c);
                    c.waiting = None;
                    c.tool.clear();
                    c.detail.clear();
                    c.prompt = h.msg.clone();
                }
                "PreToolUse" => {
                    start_turn(c);
                    c.waiting = None;
                    c.tool = h.tool.clone();
                    c.detail = h.detail.clone();
                    c.tools += 1;
                }
                "PostToolUse" => {
                    start_turn(c);
                    c.waiting = None;
                }
                "Notification" => {
                    // permission prompts and questions; "waiting for your input" after a finished turn is not news
                    let idle = h.detail == "idle_prompt" || h.msg.to_lowercase().contains("waiting for your input");
                    if !idle {
                        c.waiting = Some(if h.msg.is_empty() { "Claude needs your attention".into() } else { h.msg.clone() });
                        ask = Some(c.clone());
                    }
                }
                "Stop" => {
                    if !h.msg.is_empty() {
                        c.last = h.msg.clone();
                    }
                    c.waiting = None;
                    if c.busy {
                        c.busy = false;
                        c.done_at = now;
                        done = Some(c.clone());
                    }
                    c.tool.clear();
                    c.detail.clear();
                }
                "SessionEnd" => {
                    self.d.claude.remove(i);
                    self.dirty_all();
                    return;
                }
                _ => {}
            }
        }
        self.chat_watch();
        if let Some(c) = done {
            self.claude_done(&c);
        }
        if let Some(c) = ask {
            let msg = c.waiting.clone().unwrap_or_default();
            let body = if c.detail.is_empty() { c.tool.clone() } else { format!("{} · {}", c.tool, c.detail) };
            for isl in &mut self.islands {
                isl.show_claude(&format!("Claude Code · {}", c.title()), &msg, &body, c.pid, true);
            }
        }
        self.dirty_all();
    }
    /// keep the chat reader pointed at the selected session (its id changes on /clear)
    fn chat_watch(&mut self) {
        if self.d.claude_sel.is_some() && self.d.chat_session().is_none() {
            self.d.claude_sel = None;
        }
        let t = self.d.chat_session().filter(|c| !c.sid.is_empty()).map(|c| (c.sid.clone(), c.cwd.clone()));
        if let Some((sid, _)) = &t {
            if *sid != self.d.chat_sid {
                self.d.chat.clear();
            }
        }
        crate::src_claude::watch(t);
    }
    fn claude_done(&mut self, c: &Claude) {
        let took = if c.since > 0 && c.done_at > c.since { c.done_at - c.since } else { 0 };
        // you are looking at that terminal already: a small pop is enough
        if crate::src_claude::is_foreground(c.pid) {
            if took > 15_000 {
                self.pop_all(icons::check("#30d158"), format!("Claude finished · {}", fmt_dur(took)), None, WHITE);
            }
            return;
        }
        let head = if took > 0 { format!("Finished in {} · {}", fmt_dur(took), c.title()) } else { format!("Finished · {}", c.title()) };
        let body = if c.last.is_empty() { "Your turn.".to_string() } else { c.last.clone() };
        for isl in &mut self.islands {
            isl.show_claude("Claude Code", &head, &body, c.pid, false);
        }
    }

    fn show_ov(&mut self, kind: OvKind, ms: u64) {
        self.d.ov = Some(Overlay { kind, until: Instant::now() + Duration::from_millis(ms) });
        self.dirty_all();
    }

    // ---------- system messages ----------
    pub fn read_battery(&mut self, notify: bool) {
        let mut ps = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut ps) }.is_err() || ps.BatteryFlag == 128 || ps.BatteryFlag == 255 || ps.BatteryLifePercent > 100 {
            self.d.bat = None;
            return;
        }
        let (l, chg) = (ps.BatteryLifePercent as u32, ps.ACLineStatus == 1);
        if let (true, Some((ol, oc))) = (notify, self.d.bat) {
            if oc != chg {
                if chg {
                    self.bat_alert = 100;
                }
                let s = self.d.t(if chg { "charging" } else { "onBattery" });
                self.pop_all(icons::bolt(), s, Some(l), if chg { C::hex(0x34c759) } else { C::hex(0xfbbf24) });
            } else if ol != l {
                if chg {
                    if l >= 100 && !self.full_shown {
                        self.full_shown = true;
                        let s = self.d.t("fullBattery");
                        self.pop_all(icons::bat_full(), s, Some(100), C::hex(0x34c759));
                    }
                    if l < 100 {
                        self.full_shown = false;
                    }
                } else if let Some(th) = [20u32, 10, 5].iter().filter(|x| l <= **x).last() {
                    if *th < self.bat_alert {
                        self.bat_alert = *th;
                        let s = self.d.t("lowBattery");
                        self.pop_all(icons::bat_low(), s, Some(l), C::hex(0xff453a));
                    }
                }
            }
        }
        self.d.bat = Some((l, chg));
        self.dirty_all();
    }
    pub fn check_drives(&mut self) {
        let cur = unsafe { GetLogicalDrives() };
        let old = self.drives;
        self.drives = cur;
        for i in 3..26u32 {
            let b = 1u32 << i;
            let letter = (b'A' + i as u8) as char;
            if cur & b != 0 && old & b == 0 {
                let s = format!("{} ({}:)", self.d.t("usbIn"), letter);
                self.pop_all(icons::usb(), s, None, WHITE);
            } else if cur & b == 0 && old & b != 0 {
                let s = format!("{} ({}:)", self.d.t("usbOut"), letter);
                self.pop_all(icons::usb(), s, None, WHITE);
            }
        }
        self.pump();
    }
    pub fn clipboard(&mut self) {
        if !self.d.s.clip_alert || self.clip_t.elapsed() < Duration::from_millis(400) {
            return;
        }
        let kind = unsafe {
            if IsClipboardFormatAvailable(13).is_ok() || IsClipboardFormatAvailable(1).is_ok() {
                Some("copied")
            } else if IsClipboardFormatAvailable(2).is_ok() || IsClipboardFormatAvailable(8).is_ok() || IsClipboardFormatAvailable(17).is_ok() {
                Some("copiedImg")
            } else {
                None
            }
        };
        if let Some(k) = kind {
            self.clip_t = Instant::now();
            let s = self.d.t(k);
            self.pop_all(icons::clipboard(), s, None, WHITE);
            self.pump();
        }
    }
    pub fn unlocked(&mut self) {
        let s = self.d.t("unlocked");
        self.pop_all(icons::lock(), s, None, WHITE);
        self.pump();
    }

    // ---------- timers / stopwatch ----------
    fn start_timer(&mut self, min: i64) {
        self.d.timer = Some((now_ms() + min * 60_000, min * 60_000));
        self.dirty_all();
    }
    fn sw_cmd(&mut self, c: &str) {
        let sw = &mut self.d.sw;
        match c {
            "start" => {
                if !sw.active {
                    *sw = Stopwatch { active: true, running: true, start: now_ms(), acc: 0 };
                } else if !sw.running {
                    sw.running = true;
                    sw.start = now_ms();
                }
            }
            "pause" => {
                if sw.running {
                    sw.acc += now_ms() - sw.start;
                    sw.running = false;
                }
            }
            _ => *sw = Stopwatch::default(),
        }
        self.dirty_all();
    }

    // ---------- input ----------
    pub fn island_index(&self, h: HWND) -> Option<usize> {
        self.islands.iter().position(|i| i.hwnd == h)
    }
    pub fn island_action(&mut self, a: Action, frac: f32) {
        use crate::src_media::{send, Cmd};
        match a {
            Action::Prev => send(Cmd::Prev),
            Action::Next => send(Cmd::Next),
            Action::PlayPause => send(Cmd::PlayPause),
            Action::Seek => {
                if self.d.media.dur > 0.0 {
                    let to = self.d.media.dur * frac as f64;
                    self.d.media.pos = to;
                    self.d.media.at_ms = now_ms();
                    send(Cmd::Seek(to));
                }
            }
            Action::OpenApp => open_media_app(&self.d.media.app),
            Action::TimerAdd => {
                if let Some((e, t)) = self.d.timer {
                    self.d.timer = Some((e + 5 * 60_000, t + 5 * 60_000));
                }
            }
            Action::TimerCancel => self.d.timer = None,
            Action::SwToggle => {
                let c = if self.d.sw.running { "pause" } else { "start" };
                self.sw_cmd(c)
            }
            Action::SwReset => self.sw_cmd("stop"),
            Action::ChatPage(offset)=>self.d.offset=offset,
            Action::ChooseChat(index)=>{
                self.d.picker=false;
                self.d.selected=self.d.threads.get(index).cloned();
                self.d.history.clear();
                self.d.stamp=None;
                self.d.loading=self.d.selected.is_some();
                if let Some(t)=self.d.selected.clone(){crate::codex_chat::load(t);}
                for i in &mut self.islands {i.chat_scroll=0.0;i.dirty=true;}
            }
            Action::Codex | Action::CodexBack => {
                if a==Action::Codex {
                    self.d.picker=true;
                    self.d.selected=None;
                    crate::codex_chat::refresh();
                }
                for i in &mut self.islands {
                    if i.open {
                        i.pg=if a==Action::Codex {Pg::Codex} else {pages(&self.d)[0]};
                        i.dirty=true;
                        i.chat_scroll=0.0;
                    }
                }
            }
            Action::ClaudeSel(pid) => {
                if self.d.claude_sel != Some(pid) {
                    self.d.claude_sel = Some(pid);
                    self.d.chat.clear();
                    self.d.chat_sid.clear();
                }
                for i in &mut self.islands {
                    i.show_chat();
                }
                self.chat_watch();
            }
            Action::ClaudeReply(pid) => {
                let c = if pid==u32::MAX {Claude::default()} else if let Some(c)=self.d.claude.iter().find(|c|c.pid==pid){c.clone()}else{return};
                let Some(isl) = self.islands.iter().find(|i| i.reply_rect.is_some() && i.in_chat(&self.d) && i.hovered).or_else(|| self.islands.iter().find(|i| i.reply_rect.is_some())) else { return };
                let r = isl.reply_rect.unwrap();
                let (x, y) = isl.px_pos();
                let s = isl.scale;
                let rc = RECT { left: x + (r.x * s) as i32, top: y + (r.y * s) as i32, right: x + ((r.x + r.w) * s) as i32, bottom: y + ((r.y + r.h) * s) as i32 };
                let title = if pid==u32::MAX {self.d.selected.as_ref().map(|t|t.id.clone()).unwrap_or_default()}else if c.sid == self.d.chat_sid { self.d.chat_title.clone() } else { String::new() };
                crate::reply::open(rc, s, crate::reply::Target { pid, title, name: c.name.clone(), waiting: c.waiting.is_some() });
            }
            Action::ClaudeBack => {
                self.d.claude_sel = None;
                self.chat_watch();
            }
            Action::ClaudeFocus(pid) => {
                for i in &mut self.islands {
                    i.notif = None;
                    i.dirty = true;
                }
                crate::src_claude::focus(pid);
            }
        }
        self.dirty_all();
    }
    pub fn widget_action(&mut self, a: WAct, frac: f32) {
        match a {
            WAct::Prev => self.island_action(Action::Prev, 0.0),
            WAct::Next => self.island_action(Action::Next, 0.0),
            WAct::PlayPause => self.island_action(Action::PlayPause, 0.0),
            WAct::Seek => self.island_action(Action::Seek, frac),
            WAct::Close => self.toggle_widget(),
        }
    }
    pub fn wheel(&mut self, delta: i32) {
        // over an open chat: scroll it
        let mut used = false;
        for i in &mut self.islands {
            if i.hovered && i.in_chat(&self.d) {
                if i.pg==Pg::Codex && self.d.picker {
                    if delta>0 {self.d.offset=self.d.offset.saturating_sub(6);}
                    else if self.d.offset+6<self.d.threads.len(){self.d.offset+=6;}
                    i.dirty=true;
                }else{i.chat_wheel(delta);}
                used = true;
            }
        }
        if used {
            return;
        }
        if !self.d.s.wheel_volume {
            return;
        }
        self.wheel_acc += delta;
        while self.wheel_acc.abs() >= 120 {
            let up = self.wheel_acc > 0;
            self.vol_step(if up { 2 } else { -2 });
            self.wheel_acc -= if up { 120 } else { -120 };
        }
    }

    // ---------- frame scheduling ----------
    /// Advance animations, draw what changed, and arm only the timers that are really needed.
    pub fn pump(&mut self) {
        let now = Instant::now();
        // start listening the moment music plays (not on the next 1 s tick), so the bars are in sync from the start
        crate::src_viz::set_active(self.d.media.active && self.d.media.playing && (self.np.is_some() || self.d.s.viz && !(self.d.s.hide_fs && self.d.fullscreen)));
        let typing = crate::reply::is_open();
        for i in &mut self.islands {
            if i.hold != typing {
                i.hold = typing && i.reply_rect.is_some();
                i.dirty = true;
            }
        }
        if let Some((end, _)) = self.d.timer {
            if end <= now_ms() {
                self.d.timer = None;
                let s = self.d.t("timerDone");
                self.pop_all(icons::bell(), s, None, WHITE);
            }
        }
        if self.d.ov.as_ref().map(|o| now >= o.until).unwrap_or(false) {
            self.d.ov = None;
            for i in &mut self.islands {
                i.dirty = true;
            }
        }
        let mut cur = POINT::default();
        let have_cur = unsafe { GetCursorPos(&mut cur) }.is_ok();
        let (mut fast, mut amb) = (self.pump_now(), false);
        let mut next: Option<Instant> = None;
        let pin_forever = self.d.s.pin_open;
        for i in &mut self.islands {
            let c = if have_cur { Some(i.to_local(cur.x, cur.y)) } else { None };
            let (f, a, n) = i.update(&self.d, pin_forever, c);
            if !i.hidden {
                fast |= f;
                amb |= a;
            }
            if let Some(n) = n {
                next = Some(next.map(|x: Instant| x.min(n)).unwrap_or(n));
            }
            if i.dirty && !i.hidden {
                i.render(&self.d, &self.g);
                if i.hold {
                    crate::reply::raise();
                }
            }
        }
        if let Some(w) = &mut self.widget {
            if w.dirty {
                w.render(&self.d, &self.g);
            }
        }
        if let Some(sw) = &mut self.settings_win {
            if sw.dirty {
                let s = &self.d.s;
                let lang = if s.lang == "auto" { "Automatic".to_string() } else { crate::i18n::name(&s.lang) };
                let v = crate::settings_ui::View { s, login: settings::autostart_enabled(), widget: self.widget.is_some(), lang, capture: sw.capture, note: sw.note.clone(), lock_note: sw.lock_note.clone() };
                sw.render(&self.g, &v);
            }
        }
        if *self.g.broken.borrow() {
            logm("render device lost; recreating");
            if let Ok(g) = Gfx::new() {
                self.g = g;
                self.d.art = None;
                crate::src_media::send(crate::src_media::Cmd::Poll);
            }
        }
        if let Some((end, _)) = self.d.timer {
            let n = now + Duration::from_millis((end - now_ms()).max(0) as u64 + 5);
            next = Some(next.map(|x| x.min(n)).unwrap_or(n));
        }
        let sw_visible = self.d.sw.running && self.islands.iter().any(|i| !i.hidden && (i.open && i.pg == Pg::Sw));
        let iv = if fast { 15 } else if amb { 33 } else if sw_visible { 100 } else { 0 };
        if iv != self.frame_iv {
            self.frame_iv = iv;
            unsafe {
                if iv == 0 {
                    let _ = KillTimer(self.main, ID_FRAME);
                } else {
                    SetTimer(self.main, ID_FRAME, iv, None);
                }
            }
        }
        if next != self.deadline {
            self.deadline = next;
            unsafe {
                match next {
                    Some(t) => {
                        let ms = t.saturating_duration_since(Instant::now()).as_millis().clamp(1, 600_000) as u32;
                        SetTimer(self.main, ID_DEADLINE, ms + 1, None);
                    }
                    None => {
                        let _ = KillTimer(self.main, ID_DEADLINE);
                    }
                }
            }
        }
    }
    pub fn deadline_fired(&mut self) {
        self.deadline = None;
        unsafe {
            let _ = KillTimer(self.main, ID_DEADLINE);
        }
        self.pump();
    }
    /// once a second: clocks, call / timer durations, progress bars
    /// every ~20-35 min: a short hello, or "are you still here?" when the PC has been left alone
    /// what Discord shows under "Playing CanopyWin"
    fn discord(&self) {
        let d = &self.d;
        // (long text, short text for sharing a line with the game). No emoji: Discord's card shows them as blanks.
        let busy = d.claude.iter().filter(|c| c.busy).count();
        let claude = if d.claude.iter().any(|c| c.waiting.is_some()) {
            Some(("Claude Code needs approval".to_string(), "Claude needs approval".to_string()))
        } else if busy > 1 {
            Some((format!("{busy} Claude Code sessions working"), format!("{busy} Claudes working")))
        } else if busy == 1 {
            Some(("Claude Code is working".to_string(), "Claude working".to_string()))
        } else if !d.claude.is_empty() {
            Some(("Coding with Claude Code".to_string(), "Claude open".to_string()))
        } else {
            None
        };
        let claude = claude.filter(|_| d.s.dc_claude);
        let current_codex = crate::src_codex::current().filter(|_| d.s.dc_codex);
        let codex = current_codex.map(|c| crate::aicard::codex_status(&c));
        use crate::aicard::{self, Mode};
        // whichever is open (and allowed) is on the card; with both, they share a line
        let mode = match (&claude, &codex) {
            (Some(_), Some(_)) => Some(if d.s.dc_codex_first { Mode::CodexClaude } else { Mode::ClaudeCodex }),
            (Some(_), None) => Some(Mode::Claude),
            (None, Some(_)) => Some(Mode::Codex),
            _ => None,
        };
        let claude_badge = claude.as_ref().map(|(l, _)| if d.claude.len() > 1 { format!("{l} · {} sessions open", d.claude.len()) } else { l.clone() });
        let ai = match (claude, codex) {
            (Some((_, a)), Some((_, b))) => {
                let (x, y) = if d.s.dc_codex_first { (b, a) } else { (a, b) };
                Some((format!("{x} · {y}"), format!("{x} · {y}")))
            },
            (a, b) => a.or(b),
        };
        let dsh = crate::src_dsh::current().filter(|_| d.s.dc_dsh).map(|x| {
            // "Nemotron 3 Ultra (NVIDIA)" -> "Nemotron 3 Ultra": the card has little room
            let m = x.model.split(" (").next().unwrap_or("").trim().to_string();
            let m = if m.is_empty() { String::new() } else { format!(" · {m}") };
            use crate::src_dsh::State;
            let what = match &x.state {
                State::Idle => "idle".to_string(),
                State::Thinking => "thinking".to_string(),
                State::Tool(t) => format!("running {t}"),
                State::Approval => "needs approval".to_string(),
                State::Compacting => "compacting".to_string(),
                State::Retrying => "retrying".to_string(),
            };
            let line = format!("DeepSeek {what}{m}");
            // the badge's hover text has room for everything
            let mut full = format!("DeepSeek Harness · {what}");
            if !x.model.is_empty() {
                full += &format!(" · {}", x.model);
            }
            if !x.title.is_empty() {
                full += &format!(" · {}", x.title.chars().take(50).collect::<String>());
            }
            (line, full)
        });
        let (turn, stats) = mode.map(|m| aicard::page(m, d.s.dc_stats)).unwrap_or_default();
        let ask = current_codex.is_some_and(|c| c.waiting);
        let stats=stats.filter(|_| !ask);
        let codex_art = ask || mode.is_some_and(|m| aicard::codex_art(m, turn));
        let ai_art = if codex_art { aicard::pet(current_codex) }
            else if d.claude.iter().any(|c| c.waiting.is_some()) { aicard::clawd("notification") }
            else if busy > 1 { aicard::clawd("working-building") }
            else if busy == 1 { aicard::clawd("working-typing") }
            else { aicard::clawd("sleeping") };
        let big = mode.is_some() && d.s.dc_clawd;
        let (badge, badge_img) = match (&ai, &dsh) {
            (Some(b), _) => {
                let text = if mode == Some(Mode::Claude) { claude_badge.unwrap_or_default() } else { b.0.clone() };
                (Some(text), if big { "canopywin" } else if codex_art { ai_art.as_str() } else { "claude_code" })
            }
            (None, Some((_, full))) => (Some(full.clone()), "deepseek"),
            _ => (None, ""),
        };
        let song = if d.media.active && d.media.playing && !d.media.title.is_empty() && d.s.dc_song {
            let t: String = d.media.title.chars().take(60).collect();
            Some(if d.media.artist.is_empty() { t } else { format!("{t} · {}", d.media.artist.chars().take(40).collect::<String>()) })
        } else {
            None
        };
        let game = crate::src_game::current().filter(|_| d.s.dc_game);
        let gname = game.as_ref().map(|g| g.name.chars().take(40).collect::<String>());
        // Discord shows two lines: game, Claude / Codex, DeepSeek, song in that order, one per line.
        // With 3+ things the game shares its line with the AI; what's left goes to the logo's hover text.
        let count = [gname.is_some(), ai.is_some(), dsh.is_some(), song.is_some()].iter().filter(|x| **x).count();
        let mut lines: Vec<String> = vec![];
        match (&gname, &ai) {
            (Some(g), Some((_, short))) if count > 2 => lines.push(format!("Playing {g} · {short}")),
            (Some(g), c) => {
                lines.push(format!("Playing {g}"));
                lines.extend(c.as_ref().map(|c| c.0.clone()));
            }
            (None, c) => lines.extend(c.as_ref().map(|c| c.0.clone())),
        }
        lines.extend(dsh.map(|x| x.0));
        lines.extend(song);
        if lines.len() < 2 && d.timer.is_some() {
            lines.push("Timer running".into());
        }
        let idle = lines.is_empty();
        if idle {
            lines.push("Dynamic Island for Windows".into());
        }
        let hover = lines.get(2..).map(|r| r.join(" · ")).unwrap_or_default();
        // an AI alone on the card has a free second line
        if big && d.s.dc_stats && lines.len() == 1 && ai.is_some() {
            lines.extend(mode.map(aicard::week_line).filter(|l| !l.is_empty()));
        }
        // stats pages take over both lines for their turn
        if let (true, Some((a, b))) = (big, stats) {
            lines = vec![a, b];
        }
        if ask { lines=vec!["Codex needs approval".into(),"Review in Codex".into()]; }
        let p = crate::discord::Presence {
            account: d.s.dc_account.clone(),
            badge_img: badge_img.into(),
            big_img: if big { ai_art } else { String::new() },
            name: mode.filter(|_| big && d.s.dc_title).map(|m| aicard::title(m).to_string()).unwrap_or_default(),
            on: d.s.discord && (d.s.dc_idle || !idle) && !clawd_rpc_running(),
            elapsed: d.s.dc_timer,

            details: lines[0].clone(),
            state: lines.get(1).cloned().unwrap_or_default(),
            hover,
            start: game.map(|g| g.since),
            badge,
        };
        crate::discord::update(p);
    }

    fn checkin(&mut self) {
        let now = Instant::now();
        if now < self.checkin_at {
            return;
        }
        let mins = self.d.s.checkin_mins.max(5) as u64;
        let jitter = (now_ms() as u64 / 1000) % (mins * 30);
        self.checkin_at = now + Duration::from_secs(mins * 60 + jitter);
        if !self.d.s.checkins || self.d.fullscreen || self.islands.iter().any(|i| i.notif.is_some()) {
            return;
        }
        let idle_ms = unsafe {
            let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
            if GetLastInputInfo(&mut li).as_bool() { windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(li.dwTime) as i64 } else { 0 }
        };
        let msg = if idle_ms > 5 * 60_000 {
            "Are you still here? 👀".to_string()
        } else {
            self.checkin_n = (self.checkin_n + 1) % CHECKINS.len();
            CHECKINS[self.checkin_n].to_string()
        };
        for i in &mut self.islands {
            i.show_claude("Claude", &msg, "", 0, false);
        }
    }

    // ---------- settings window ----------
    pub fn open_settings(&mut self) {
        if let Some(sw) = &self.settings_win {
            unsafe {
                let _ = ShowWindow(sw.hwnd, SW_RESTORE);
                let _ = SetWindowPos(sw.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                let _ = SetWindowPos(sw.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                let _ = SetForegroundWindow(sw.hwnd);
            }
            return;
        }
        let Some(h) = crate::create_settings_window() else {
            logm(&format!("settings: window create failed: {}", last_err()));
            return;
        };
        let scale = unsafe { GetDpiForWindow(h) as f32 / 96.0 }.max(1.0);
        let mut sw = crate::settings_ui::SettingsWin::new(h, scale);
        let (pw, ph) = sw.px();
        unsafe {
            let mut wa = RECT::default();
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            let (x, y) = (wa.left + (wa.right - wa.left - pw) / 2, wa.top + (wa.bottom - wa.top - ph) / 2);
            let _ = SetWindowPos(h, None, x, y, pw, ph, SWP_NOZORDER | SWP_NOACTIVATE);
            if !self.tray_icon.is_invalid() {
                SendMessageW(h, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(self.tray_icon.0 as isize));
                SendMessageW(h, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(self.tray_icon.0 as isize));
            }
        }
        sw.dirty = true;
        self.settings_win = Some(sw);
        self.pump();
        unsafe {
            let _ = ShowWindow(h, SW_SHOW);
            // come to the front even when Windows doesn't hand us the focus
            let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            let _ = SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            let _ = SetForegroundWindow(h);
        }
    }
    pub fn close_settings(&mut self) {
        self.end_capture(String::new());
        if let Some(sw) = self.settings_win.take() {
            unsafe {
                let _ = DestroyWindow(sw.hwnd);
            }
        }
    }
    /// a click in the settings window; true = quit the app
    pub fn settings_click(&mut self, hit: crate::settings_ui::Hit) -> bool {
        use crate::settings_ui::Hit;
        match hit {
            Hit::Close => {
                self.close_settings();
                false
            }
            Hit::Page(p) => {
                if let Some(sw) = &mut self.settings_win {
                    sw.go(p);
                }
                self.pump();
                false
            }
            Hit::Row(i, dir) => {
                let page = self.settings_win.as_ref().map(|s| s.page).unwrap_or(0);
                let opt = {
                    let s = &self.d.s;
                    let v = crate::settings_ui::View { s, login: false, widget: false, lang: String::new(), capture: false, note: String::new(), lock_note: String::new() };
                    crate::settings_ui::rows(page, &v).get(i).filter(|r| r.enabled).map(|r| r.opt)
                };
                match opt {
                    Some(o) => self.set_opt(o, dir),
                    None => false,
                }
            }
        }
    }
    fn set_opt(&mut self, o: crate::settings_ui::Opt, dir: i32) -> bool {
        use crate::settings_ui::{cycle, Opt::*, AI, CHECKIN, IDLE, PEEK};
        let menu = match o {
            Login => Some(M_LOGIN),
            Pin => Some(M_PIN),
            HideFs => Some(M_HIDEFS),
            HideOsd => Some(M_HIDEOSD),
            Wheel => Some(M_WHEEL),
            Clip => Some(M_CLIP),
            Widget => Some(M_WIDGET),
            Stealth => Some(M_STEALTH),
            Flick => Some(M_FLICK),
            Knock => Some(M_KNOCK),
            Discord => Some(M_DISCORD),
            Checkins => Some(M_CHECKIN),
            Redetect => Some(M_REDETECT),
            Report => Some(M_DIAG),
            Quit => Some(M_QUIT),
            _ => None,
        };
        if let Some(id) = menu {
            let q = self.menu_cmd(id);
            if !q {
                self.discord();
            }
            return q;
        }
        let s = &mut self.d.s;
        match o {
            Lang => {
                let mut list = vec!["auto".to_string()];
                list.extend(crate::i18n::langs());
                let i = list.iter().position(|x| *x == s.lang).unwrap_or(0) as i32;
                let n = list.len() as i32;
                let step = if dir == 0 { 1 } else { dir };
                s.lang = list[(((i + step) % n + n) % n) as usize].clone();
                apply_lang(&mut self.d);
            }
            Idle => s.idle_secs = cycle(&IDLE, s.idle_secs, dir),
            Peek => s.peek_secs = cycle(&PEEK, s.peek_secs, dir),
            FlickSens => s.flick_sens = cycle(&[0u32, 1, 2], s.flick_sens.min(2), dir),
            CheckinMins => s.checkin_mins = cycle(&CHECKIN, s.checkin_mins, dir),
            Viz => s.viz = !s.viz,
            SongPop => s.song_pop = !s.song_pop,
            Notifs => s.notifs = !s.notifs,
            BtPops => s.bt_pops = !s.bt_pops,
            NetPops => s.net_pops = !s.net_pops,
            DlPops => s.dl_pops = !s.dl_pops,
            KbPops => s.kb_pops = !s.kb_pops,
            DevPops => s.dev_pops = !s.dev_pops,
            CallPop => s.call_pop = !s.call_pop,
            Calls => s.calls = !s.calls,
            Share => s.share = !s.share,
            Cam => s.cam = !s.cam,
            MicItem => s.mic_item = !s.mic_item,
            DcAccount => {
                let ids: Vec<String> = std::iter::once(String::new()).chain(crate::discord::accounts().into_iter().map(|a| a.0)).collect();
                let i = ids.iter().position(|x| *x == s.dc_account).unwrap_or(0) as i32;
                let step = if dir == 0 { 1 } else { dir };
                s.dc_account = ids[(i + step).rem_euclid(ids.len() as i32) as usize].clone();
            }
            DcGame => s.dc_game = !s.dc_game,
            DcSong => s.dc_song = !s.dc_song,
            DcAi => {
                let i = AI.iter().position(|x| *x == (s.dc_claude, s.dc_codex, s.dc_codex_first)).unwrap_or(0) as i32;
                let step = if dir == 0 { 1 } else { dir };
                (s.dc_claude, s.dc_codex, s.dc_codex_first) = AI[(i + step).rem_euclid(AI.len() as i32) as usize];
            }
            DcDsh => s.dc_dsh = !s.dc_dsh,
            DcClawd => s.dc_clawd = !s.dc_clawd,
            DcStats => s.dc_stats = !s.dc_stats,
            DcTitle => s.dc_title = !s.dc_title,
            DcTimer => s.dc_timer = !s.dc_timer,
            DcIdle => s.dc_idle = !s.dc_idle,
            NpOn => {
                s.np_on = !s.np_on;
                let on = s.np_on;
                if !on {
                    self.drop_now();
                }
                let ok = self.sync_now_key();
                self.sync_lock();
                self.set_note(if ok { "" } else { "Used by another program. Click to change it" }, false);
            }
            NpKey => {
                // let go of the old keys, so pressing them again counts too
                unsafe {
                    let _ = UnregisterHotKey(self.main, HK_NOW);
                }
                self.np_hk = false;
                self.set_note("", true);
            }
            NpLyrics => s.np_lyrics = !s.np_lyrics,
            NpOpen => self.toggle_now(),
            NpLock if s.np_lock => {
                s.np_lock = false;
                crate::lock::set_policy(false);
                self.sync_lock();
                self.lock_note("");
            }
            NpLock => {
                if crate::lock::can_write() {
                    s.np_lock = true;
                    self.sync_lock();
                } else {
                    self.lock_note("Waiting for the Windows permission prompt\u{2026}");
                    crate::util::spawn("lock-setup", || post(Ev::LockSetup(crate::lock::ask_setup())));
                }
            }
            OpenLog => {
                let _ = std::process::Command::new("notepad.exe").arg(temp_dir().join("canopywin.log")).spawn();
            }
            _ => {}
        }
        settings::save(&self.d.s);
        self.sync_stealth();
        self.discord();
        self.dirty_all();
        if let Some(sw) = &mut self.settings_win {
            sw.dirty = true;
        }
        self.pump();
        false
    }

    fn sync_stealth(&self) {
        crate::src_flick::set_on(self.d.s.stealth && !(self.d.s.hide_fs && self.d.fullscreen), self.d.s.flick, self.d.s.knock, self.d.s.flick_sens);
    }
    pub fn tick(&mut self) {
        if self.d.pet.is_none(){crate::codex_chat::refresh();}
        if !self.d.loading && self.islands.iter().any(|i|i.open && i.pg==Pg::Codex){
            if let Some(t)=self.d.selected.clone(){
                if t.path.metadata().ok().map(|m|m.len())!=self.d.stamp {
                    self.d.loading=true;
                    crate::codex_chat::load(t);
                }
            }
        }
        if self.d.pet.is_none(){ self.d.pet=self.g.load_art(include_bytes!("../assets/codex.png")); }
        let waiting=crate::src_codex::current().is_some_and(|c| c.waiting);
        if waiting && !self.d.cx_wait {
            self.pop_all(icons::bell(),"Codex needs approval".into(),None,WHITE);
        }
        self.d.cx_wait=waiting;
        self.sync_policy();
        self.checkin();
        self.sync_stealth();
        crate::src_viz::set_active(self.d.media.active && self.d.media.playing && (self.np.is_some() || self.d.s.viz && !(self.d.s.hide_fs && self.d.fullscreen)));
        self.discord();
        let playing = self.d.media.playing;
        let live = self.d.mic.is_some() || self.d.screen.is_some() || self.d.timer.is_some() || self.d.sw.active || self.d.dl.is_some() || self.d.claude_active();
        for i in &mut self.islands {
            if i.open || i.notif.is_some() || live || !i.hidden {
                i.dirty = true;
            }
        }
        if let Some(w) = &mut self.widget {
            if playing || self.d.mic.is_some() {
                w.dirty = true;
            }
        }
        self.pump();
    }
    pub fn reassert_topmost(&mut self) {
        self.check_lock();
        // typing a reply: the text box must stay above the island, never under it
        if crate::reply::is_open() {
            crate::reply::raise();
            return;
        }
        for i in &self.islands {
            if !i.hidden {
                unsafe {
                    let _ = SetWindowPos(i.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                }
            }
        }
    }

    // ---------- tray ----------
    pub fn build_menu(&self) -> HMENU {
        let d = &self.d;
        let t = |k: &str| d.t(k);
        unsafe {
            let m = CreatePopupMenu().unwrap_or_default();
            let add = |m: HMENU, id: u32, label: &str, checked: bool| {
                let w = wide(label);
                let fl = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
                let _ = AppendMenuW(m, fl, id as usize, PCWSTR(w.as_ptr()));
            };
            let sep = |m: HMENU| {
                let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
            };
            let sub = |m: HMENU, s: HMENU, label: &str| {
                let w = wide(label);
                let _ = AppendMenuW(m, MF_POPUP, s.0 as usize, PCWSTR(w.as_ptr()));
            };
            add(m, M_SETTINGS, "Settings\u{2026}", false);
            sep(m);
            if d.s.np_on {
                add(m, M_NOW, &format!("Full-screen music\t{}", settings::key_name(d.s.np_mods, d.s.np_vk)), self.np.is_some());
            }
            add(m, M_WIDGET, &format!("{}\tCtrl+Alt+E", t("widget")), self.widget.is_some());
            // timer
            let tm = CreatePopupMenu().unwrap_or_default();
            for (i, n) in TIMERS.iter().enumerate() {
                add(tm, M_TIMER0 + i as u32, &format!("{} {}", n, t("min")), false);
            }
            if d.timer.is_some() {
                sep(tm);
                add(tm, M_TIMERX, &t("timerCancel"), false);
            }
            sub(m, tm, &t("timer"));
            let sm = CreatePopupMenu().unwrap_or_default();
            add(sm, M_SWTOGGLE, &t(if d.sw.active { if d.sw.running { "swPause" } else { "swResume" } } else { "swStart" }), false);
            if d.sw.active {
                add(sm, M_SWRESET, &t("swReset"), false);
            }
            sub(m, sm, &t("stopwatch"));
            sep(m);
            add(m, M_QUIT, &t("quit"), false);
            m
        }
    }
    /// returns true when the app should quit
    pub fn menu_cmd(&mut self, id: u32) -> bool {
        match id {
            M_WIDGET => self.toggle_widget(),
            M_SETTINGS => self.open_settings(),
            M_NOW => self.toggle_now(),
            M_LOGIN => settings::set_autostart(!settings::autostart_enabled()),
            M_HIDEOSD => {
                self.d.s.hide_osd = !self.d.s.hide_osd;
                self.set_hotkeys(self.d.s.hide_osd);
                crate::src_misc::quiet_banners(self.d.s.hide_osd);
                crate::src_misc::hide_flyout(self.d.s.hide_osd);
            }
            M_PIN => {
                self.d.s.pin_open = !self.d.s.pin_open;
                let v = self.d.s.pin_open;
                for i in &mut self.islands {
                    i.pin(v, &self.d);
                    if !v {
                        i.set_open(false, &self.d);
                    }
                }
            }
            M_HIDEFS => {
                self.d.s.hide_fs = !self.d.s.hide_fs;
                self.apply_fs();
            }
            M_CLIP => self.d.s.clip_alert = !self.d.s.clip_alert,
            M_WHEEL => self.d.s.wheel_volume = !self.d.s.wheel_volume,
            M_DISCORD => self.d.s.discord = !self.d.s.discord,
            M_FLICK => {
                self.d.s.flick = !self.d.s.flick;
                self.sync_stealth();
            }
            M_KNOCK => {
                self.d.s.knock = !self.d.s.knock;
                self.sync_stealth();
            }
            M_STEALTH => {
                self.d.s.stealth = !self.d.s.stealth;
                self.sync_stealth();
                for i in &mut self.islands {
                    i.dirty = true;
                }
            }
            M_CHECKIN => {
                self.d.s.checkins = !self.d.s.checkins;
                self.checkin_at = Instant::now() + Duration::from_secs(20 * 60);
            }
            x if (M_TIMER0..M_TIMER0 + 6).contains(&x) => self.start_timer(TIMERS[(x - M_TIMER0) as usize]),
            M_TIMERX => self.d.timer = None,
            M_SWTOGGLE => {
                let c = if self.d.sw.running { "pause" } else { "start" };
                self.sw_cmd(c);
            }
            M_SWRESET => self.sw_cmd("stop"),
            M_LANGAUTO => {
                self.d.s.lang = "auto".into();
                apply_lang(&mut self.d);
            }
            x if x >= M_LANG0 && x < M_LANG0 + 60 => {
                if let Some(c) = crate::i18n::langs().get((x - M_LANG0) as usize) {
                    self.d.s.lang = c.clone();
                    apply_lang(&mut self.d);
                }
            }
            M_REDETECT => crate::util::spawn("probe", || post(Ev::Hw(crate::src_sys::probe()))),
            M_DIAG => self.save_report(),
            M_QUIT => return true,
            _ => return false,
        }
        settings::save(&self.d.s);
        self.dirty_all();
        if let Some(sw) = &mut self.settings_win {
            sw.dirty = true;
        }
        self.pump();
        false
    }

    fn save_report(&self) {
        let d = &self.d;
        let tail = std::fs::read_to_string(temp_dir().join("canopywin.log")).unwrap_or_default();
        let tail: Vec<&str> = tail.lines().rev().take(80).collect::<Vec<_>>().into_iter().rev().collect();
        let out = format!(
            "CanopyWin diagnostic report (native Rust build)\nVersion: {}\nTime: {}\nDisplays: {}\nSettings: {:?}\nThis PC has: {:?}\nMedia: {:?}\nVolume: {:?}  Audio device: {}\nMic: {:?}\nCam: {:?}\nScreen: {:?}\nBluetooth: {:?}\nWi-Fi: {:?}  Online: {:?}\nBattery: {:?}\nWeather: {:?}\nFull-screen app: {}\nClaude: {:?}\n\n--- log ---\n{}\n",
            env!("CARGO_PKG_VERSION"),
            now_ms(),
            self.islands.len(),
            d.s,
            d.hw,
            d.media,
            d.vol,
            self.audio.as_ref().map(|a| a.dev_name.clone()).unwrap_or_default(),
            d.mic,
            d.cam,
            d.screen,
            d.bt,
            d.wifi,
            d.online,
            d.bat,
            d.weather,
            d.fullscreen,
            d.claude,
            tail.join("\n")
        );
        let desk = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Desktop").join("canopywin-report.txt");
        let file = if std::fs::write(&desk, &out).is_ok() { desk } else {
            let f = temp_dir().join("canopywin-report.txt");
            let _ = std::fs::write(&f, &out);
            f
        };
        let args = wide(&format!("/select,\"{}\"", file.display()));
        let exe = wide("explorer.exe");
        unsafe {
            ShellExecuteW(None, PCWSTR::null(), PCWSTR(exe.as_ptr()), PCWSTR(args.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL);
        }
    }

    pub fn shutdown(&mut self) {
        // give Win+L back first; if the view was the lock screen, lock for real before it goes
        if self.d.s.np_lock {
            crate::lock::set_policy(false);
        }
        if self.is_locked() {
            crate::lock::leave_to_guard();
        }
        self.drop_now();
        self.set_hotkeys(false);
        crate::src_misc::quiet_banners(false);
        crate::src_misc::hide_flyout(false);
        settings::save(&self.d.s);
    }
}

pub fn apply_lang(d: &mut Data) {
    if d.s.lang == "auto" {
        let mut buf = [0u16; 85];
        let lid = unsafe { GetUserDefaultUILanguage() } as u32;
        let n = unsafe { LCIDToLocaleName(lid, Some(&mut buf), 0) };
        let code = if n > 0 { from_wide(&buf) } else { "en".to_string() };
        d.lang = crate::i18n::pick(&code);
        d.locale = vec![]; // Windows' own format settings
    } else {
        d.lang = crate::i18n::pick(&d.s.lang);
        let mut buf = [0u16; 85];
        let w = wide(&d.lang);
        let n = unsafe { ResolveLocaleName(PCWSTR(w.as_ptr()), Some(&mut buf)) };
        d.locale = if n > 0 { buf[..n as usize].to_vec() } else { vec![] };
    }
}

fn project_of(cwd: &str) -> String {
    cwd.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

/// 75 s -> "1m 15s", 3 h 4 m -> "3h 4m"
pub fn fmt_dur(ms: i64) -> String {
    let s = ms / 1000;
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        if s % 60 == 0 { format!("{}m", s / 60) } else { format!("{}m {}s", s / 60, s % 60) }
    } else {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    }
}

fn on_screen(x: i32, y: i32) -> bool {
    unsafe { !MonitorFromPoint(POINT { x: x + 40, y: y + 40 }, MONITOR_DEFAULTTONULL).is_invalid() }
}

/// bring the app that is playing to the front
fn open_media_app(id: &str) {
    if id.is_empty() {
        return;
    }
    unsafe {
        if id.contains('!') {
            let exe = wide("explorer.exe");
            let arg = wide(&format!("shell:AppsFolder\\{id}"));
            ShellExecuteW(None, PCWSTR::null(), PCWSTR(exe.as_ptr()), PCWSTR(arg.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL);
            return;
        }
        let want = id.to_lowercase();
        let want = want.strip_suffix(".exe").unwrap_or(&want).to_string();
        let mut pids: Vec<u32> = vec![];
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            if Process32FirstW(snap, &mut e).is_ok() {
                loop {
                    let n = from_wide(&e.szExeFile).to_lowercase();
                    if n.strip_suffix(".exe").unwrap_or(&n).starts_with(&want) {
                        pids.push(e.th32ProcessID);
                    }
                    if Process32NextW(snap, &mut e).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
            let v = &mut *(l.0 as *mut (Vec<u32>, HWND));
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if v.0.contains(&pid) && IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 && GetWindow(h, GW_OWNER).map(|o| o.0.is_null()).unwrap_or(true) {
                v.1 = h;
                return FALSE;
            }
            TRUE
        }
        let mut st = (pids, HWND::default());
        let _ = EnumWindows(Some(cb), LPARAM(&mut st as *mut _ as isize));
        let h = st.1;
        if !h.0.is_null() {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        }
    }
}

/// Standalone ClawdRPC.exe uses the same Discord app, so while it runs it owns the card and CanopyWin stays quiet.
fn clawd_rpc_running() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    let name = crate::util::wide("Local\\ClawdRPC");
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, windows::core::PCWSTR(name.as_ptr())) {
            Ok(h) => { let _ = CloseHandle(h); true }
            Err(_) => false,
        }
    }
}
