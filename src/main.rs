// CanopyWin 2 - a Dynamic-Island-style overlay for Windows, rewritten natively in Rust.
// One small process, no browser engine, no PowerShell helpers, software rendering only when something changes.
#![windows_subsystem = "windows"]

mod aicard;
mod anim;
mod app;
mod data;
mod cstats;
mod discord;
mod gfx;
mod i18n;
mod icons;
mod island;
mod lock;
mod lyrics;
mod nowplaying;
mod reply;
mod model;
mod settings;
mod signin;
mod src_audio;
mod src_bright;
mod src_bt;
mod src_claude;
mod src_game;
mod src_media;
mod src_misc;
mod src_notif;
mod src_priv;
mod src_queue;
mod src_spotify;
mod src_sys;
mod src_viz;
mod src_flick;
mod src_codex;
mod codex_chat;
mod src_dsh;
mod settings_ui;
mod util;
mod widget;

use app::*;
use model::*;
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use util::*;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::AddClipboardFormatListener;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::RegisterPowerSettingNotification;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: RefCell<u32> = const { RefCell::new(0) };
}

/// Run f on the app if it is not already borrowed (window messages can re-enter while we draw).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

fn lo(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as i16 as i32
}
fn hi(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as i16 as i32
}

fn hinst() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default() }
}

fn register(name: &str, proc_: WNDPROC) {
    let n = wide(name);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: proc_,
        hInstance: hinst(),
        lpszClassName: PCWSTR(n.as_ptr()),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
}

fn create(class: &str, ex: WINDOW_EX_STYLE) -> Option<HWND> {
    let c = wide(class);
    let t = wide("CanopyWin");
    unsafe { CreateWindowExW(ex, PCWSTR(c.as_ptr()), PCWSTR(t.as_ptr()), WS_POPUP, 0, 0, 10, 10, None, None, hinst(), None).ok() }
}
pub fn create_island_window() -> Option<HWND> {
    create("CanopyIsland", WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
}
pub fn create_widget_window() -> Option<HWND> {
    create("CanopyWidget", WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
}

pub fn create_now_window(r: RECT) -> Option<HWND> {
    let c = wide("CanopyNow");
    let t = wide("CanopyWin music");
    // drawn by DirectComposition, so Windows keeps no copy of its own
    let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
    unsafe { CreateWindowExW(ex, PCWSTR(c.as_ptr()), PCWSTR(t.as_ptr()), WS_POPUP, r.left, r.top, r.right - r.left, r.bottom - r.top, None, None, hinst(), None).ok() }
}

pub fn create_cover_window() -> Option<HWND> {
    create("CanopyCover", WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
}

pub fn create_settings_window() -> Option<HWND> {
    let c = wide("CanopySettings");
    let t = wide("CanopyWin Settings");
    unsafe { CreateWindowExW(WS_EX_LAYERED | WS_EX_APPWINDOW, PCWSTR(c.as_ptr()), PCWSTR(t.as_ptr()), WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX, 0, 0, 10, 10, None, None, hinst(), None).ok() }
}

// ---------- settings window ----------
extern "system" fn settings_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_NCHITTEST => {
                let drag = with_app(|a| {
                    let sw = a.settings_win.as_ref()?;
                    let mut rc = RECT::default();
                    let _ = GetWindowRect(h, &mut rc);
                    let (x, y) = ((lo(l) - rc.left) as f32 / sw.scale, (hi(l) - rc.top) as f32 / sw.scale);
                    Some(sw.is_drag(x, y))
                })
                .flatten()
                .unwrap_or(false);
                return LRESULT(if drag { HTCAPTION } else { HTCLIENT } as isize);
            }
            WM_MOUSEMOVE => {
                with_app(|a| {
                    if let Some(sw) = &mut a.settings_win {
                        let (x, y) = (lo(l) as f32 / sw.scale, hi(l) as f32 / sw.scale);
                        let hh = sw.hit(x, y);
                        sw.set_hover(hh);
                        let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                        let _ = TrackMouseEvent(&mut t);
                    }
                    a.pump();
                });
                return LRESULT(0);
            }
            0x02A3 | WM_NCMOUSEMOVE => { // WM_MOUSELEAVE
                with_app(|a| {
                    if let Some(sw) = &mut a.settings_win {
                        sw.set_hover(None);
                    }
                    a.pump();
                });
            }
            WM_SETCURSOR => {
                let btn = with_app(|a| a.settings_win.as_ref().map(|s| s.hover.is_some())).flatten().unwrap_or(false);
                if btn { gfx::cursor_hand() } else { gfx::cursor_arrow() }
                return LRESULT(1);
            }
            WM_LBUTTONDOWN => {
                SetCapture(h);
                with_app(|a| {
                    if let Some(sw) = &mut a.settings_win {
                        let (x, y) = (lo(l) as f32 / sw.scale, hi(l) as f32 / sw.scale);
                        sw.press = sw.hit(x, y);
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                let quit_main = with_app(|a| {
                    let sw = a.settings_win.as_mut()?;
                    let (x, y) = (lo(l) as f32 / sw.scale, hi(l) as f32 / sw.scale);
                    let p = sw.press.take()?;
                    if sw.hit(x, y) != Some(p) {
                        return None;
                    }
                    a.settings_click(p).then_some(a.main)
                })
                .flatten();
                if let Some(main) = quit_main {
                    quit(main);
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((w.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0 * 70.0;
                with_app(|a| {
                    if let Some(sw) = &mut a.settings_win {
                        sw.wheel(delta);
                    }
                    a.pump();
                });
                return LRESULT(0);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if with_app(|a| a.capture_key(w.0 as u32)).unwrap_or(false) => return LRESULT(0),
            WM_KILLFOCUS => {
                with_app(|a| a.end_capture(String::new()));
            }
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => {
                with_app(|a| a.close_settings());
                return LRESULT(0);
            }
            WM_CLOSE => {
                with_app(|a| a.close_settings());
                return LRESULT(0);
            }
            WM_NCLBUTTONDBLCLK => return LRESULT(0),
            WM_DPICHANGED => {
                with_app(|a| {
                    if let Some(sw) = &mut a.settings_win {
                        sw.scale = ((w.0 & 0xFFFF) as f32 / 96.0).max(1.0);
                        sw.dirty = true;
                        let (pw, ph) = sw.px();
                        let mut rc = RECT::default();
                        let _ = GetWindowRect(h, &mut rc);
                        let _ = SetWindowPos(h, None, rc.left, rc.top, pw, ph, SWP_NOACTIVATE | SWP_NOZORDER);
                    }
                    a.pump();
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

// ---------- the other screens while the music view is the lock screen ----------
extern "system" fn cover_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        match m {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => {
                let mut rc = RECT::default();
                let _ = GetClientRect(h, &mut rc);
                FillRect(HDC(w.0 as *mut _), &rc, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                return LRESULT(1);
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                with_app(|a| a.leave_lock());
                return LRESULT(0);
            }
            WM_CLOSE => return LRESULT(0),
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

// ---------- full-screen music view ----------
extern "system" fn now_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    use nowplaying::NAct;
    unsafe {
        match m {
            WM_ERASEBKGND => return LRESULT(1),
            WM_SETCURSOR => {
                let (show, btn) = with_app(|a| a.np.as_ref().map(|n| (n.cursor_visible(), n.hover.is_some()))).flatten().unwrap_or((true, false));
                if !show { SetCursor(None); } else if btn { gfx::cursor_hand() } else { gfx::cursor_arrow() }
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                with_app(|a| {
                    if let Some(n) = &mut a.np {
                        n.mouse_move(lo(l), hi(l));
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                SetCapture(h);
                with_app(|a| {
                    if let Some(n) = &mut a.np {
                        n.mouse_move(lo(l), hi(l));
                        n.press = n.hover;
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                with_app(|a| {
                    let Some(n) = &mut a.np else { return };
                    let (x, y) = n.at(lo(l), hi(l));
                    let hit = n.hit(x, y);
                    match n.press.take() {
                        Some(p) if hit == Some(p) => {
                            let f = n.frac(p, x);
                            a.now_action(p, f);
                        }
                        None if hit.is_none() && n.locked => a.leave_lock(),
                        _ => {}
                    }
                });
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                with_app(|a| a.leave_lock());
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                with_app(|a| a.now_wheel(((w.0 >> 16) & 0xFFFF) as i16 as i32));
                return LRESULT(0);
            }
            WM_CHAR if with_app(|a| a.lock_char(w.0 as u16)).unwrap_or(false) => return LRESULT(0),
            // Alt on its own must not start a window menu
            WM_SYSCOMMAND if w.0 & 0xFFF0 == SC_KEYMENU as usize => return LRESULT(0),
            WM_KEYDOWN if with_app(|a| a.lock_typing() || a.is_locked_view() && w.0 == VK_L.0 as usize).unwrap_or(false) => return LRESULT(0),
            // bit 30: the key is being held down
            WM_KEYDOWN if l.0 & (1 << 30) == 0 => {
                let act = match VIRTUAL_KEY(w.0 as u16) {
                    VK_ESCAPE => NAct::Close,
                    VK_SPACE => NAct::PlayPause,
                    VK_LEFT => NAct::Prev,
                    VK_RIGHT => NAct::Next,
                    VK_L => NAct::Lyrics,
                    _ => return LRESULT(0),
                };
                with_app(|a| a.now_action(act, 0.0));
                return LRESULT(0);
            }
            WM_CLOSE => {
                with_app(|a| a.now_action(NAct::Close, 0.0));
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

fn set_transparent(h: HWND, on: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let t = WS_EX_TRANSPARENT.0 as isize;
        let nv = if on { ex | t } else { ex & !t };
        if nv != ex {
            SetWindowLongPtrW(h, GWL_EXSTYLE, nv);
        }
    }
}

// ---------- island windows ----------
extern "system" fn island_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_NCHITTEST => {
                // only the island itself takes the mouse; its shadow and the empty area stay click-through
                let r = with_app(|a| {
                    let i = a.island_index(h)?;
                    let isl = &mut a.islands[i];
                    let (x, y) = isl.to_local(lo(l), hi(l));
                    if isl.in_pill(x, y) {
                        return Some(true);
                    }
                    isl.transparent = true;
                    set_transparent(h, true);
                    SetTimer(a.main, ID_POLLCUR, 40, None);
                    Some(false)
                })
                .flatten();
                if std::env::var("CANOPY_DEBUG").is_ok() { logm(&format!("nchittest {:?} at {},{}", r, lo(l), hi(l))); }
                return LRESULT(match r {
                    Some(true) | None => HTCLIENT as isize,
                    Some(false) => HTTRANSPARENT as isize,
                });
            }
            WM_SETCURSOR => {
                let btn = with_app(|a| a.island_index(h).map(|i| a.islands[i].cursor_is_button())).flatten().unwrap_or(false);
                if btn { gfx::cursor_hand() } else { gfx::cursor_arrow() }
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                if std::env::var("CANOPY_DEBUG").is_ok() { logm(&format!("mousemove {},{}", lo(l), hi(l))); }
                with_app(|a| {
                    if let Some(i) = a.island_index(h) {
                        let s = a.islands[i].scale;
                        if !a.islands[i].hovered {
                            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                            let _ = TrackMouseEvent(&mut t);
                        }
                        let (x, y) = (lo(l) as f32 / s, hi(l) as f32 / s);
                        let d = &a.d;
                        a.islands[i].mouse_move(x, y, d);
                        a.pump();
                    }
                });
                return LRESULT(0);
            }
            0x02A3 => {
                // WM_MOUSELEAVE
                if std::env::var("CANOPY_DEBUG").is_ok() { logm("WM_MOUSELEAVE"); }
                with_app(|a| {
                    if let Some(i) = a.island_index(h) {
                        a.islands[i].mouse_leave();
                        a.pump();
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                SetCapture(h);
                with_app(|a| {
                    if let Some(i) = a.island_index(h) {
                        let s = a.islands[i].scale;
                        a.islands[i].down(lo(l) as f32 / s, hi(l) as f32 / s);
                        a.pump();
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                with_app(|a| {
                    if let Some(i) = a.island_index(h) {
                        let s = a.islands[i].scale;
                        let pf = a.d.s.pin_open;
                        let d = &a.d;
                        let act = a.islands[i].up(lo(l) as f32 / s, hi(l) as f32 / s, d, pf);
                        if let Some((act, frac)) = act {
                            a.island_action(act, frac);
                        }
                        a.pump();
                    }
                });
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((w.0 >> 16) & 0xFFFF) as i16 as i32;
                with_app(|a| {
                    a.wheel(delta);
                    a.pump();
                });
                return LRESULT(0);
            }
            WM_MOUSEHWHEEL => {
                let delta = ((w.0 >> 16) & 0xFFFF) as i16 as i32;
                with_app(|a| {
                    if let Some(i) = a.island_index(h) {
                        let d = &a.d;
                        a.islands[i].wheel_h(if delta > 0 { 1 } else { -1 }, d);
                        a.pump();
                    }
                });
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                with_app(|a| {
                    SetTimer(a.main, ID_REBUILD, 300, None);
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

// ---------- widget window ----------
extern "system" fn widget_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_NCHITTEST => {
                // buttons are clickable; everything else drags the widget
                let r = with_app(|a| {
                    let main = a.main;
                    let d = &a.d;
                    let wg = a.widget.as_mut()?;
                    let mut rc = RECT::default();
                    let _ = GetWindowRect(h, &mut rc);
                    let (x, y) = ((lo(l) - rc.left) as f32 / wg.scale, (hi(l) - rc.top) as f32 / wg.scale);
                    let act = wg.hit(x, y);
                    if !wg.hovered || act != wg.hover_act {
                        wg.hovered = true;
                        wg.hover_act = act;
                        wg.dirty = true;
                        SetTimer(main, ID_POLLCUR, 60, None);
                    }
                    let on_card = wg.on_card(x, y, d);
                    a.pump();
                    Some(if act.is_some() { HTCLIENT } else if on_card { HTCAPTION } else { HTCAPTION })
                })
                .flatten();
                return LRESULT(r.unwrap_or(HTCLIENT) as isize);
            }
            WM_SETCURSOR => {
                let btn = with_app(|a| a.widget.as_ref().map(|w| w.hover_act.is_some())).flatten().unwrap_or(false);
                if btn { gfx::cursor_hand() } else { gfx::cursor_arrow() }
                return LRESULT(1);
            }
            WM_LBUTTONDOWN => {
                SetCapture(h);
                with_app(|a| {
                    if let Some(wg) = &mut a.widget {
                        let (x, y) = (lo(l) as f32 / wg.scale, hi(l) as f32 / wg.scale);
                        wg.press = wg.hit(x, y);
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                with_app(|a| {
                    let Some(wg) = &mut a.widget else { return };
                    let (x, y) = (lo(l) as f32 / wg.scale, hi(l) as f32 / wg.scale);
                    let p = wg.press.take();
                    if let Some(act) = p.filter(|p| wg.hit(x, y) == Some(*p)) {
                        let frac = wg.region(act).map(|r| ((x - r.x) / r.w).clamp(0.0, 1.0)).unwrap_or(0.0);
                        a.widget_action(act, frac);
                    }
                    a.pump();
                });
                return LRESULT(0);
            }
            WM_EXITSIZEMOVE => {
                with_app(|a| a.widget_moved());
                return LRESULT(0);
            }
            WM_NCLBUTTONDBLCLK => return LRESULT(0),
            WM_DPICHANGED => {
                with_app(|a| {
                    if let Some(wg) = &mut a.widget {
                        wg.scale = ((w.0 & 0xFFFF) as f32 / 96.0).max(1.0);
                        wg.dirty = true;
                        let (pw, ph) = wg.px();
                        let mut rc = RECT::default();
                        let _ = GetWindowRect(h, &mut rc);
                        let _ = SetWindowPos(h, None, rc.left, rc.top, pw, ph, SWP_NOACTIVATE | SWP_NOZORDER);
                    }
                    a.pump();
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

// ---------- hidden main window: events, timers, tray, hotkeys, system broadcasts ----------
fn add_tray(main: HWND, icon: HICON, modify: bool) {
    let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: main, uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: WM_APP_TRAY, hIcon: icon, ..Default::default() };
    let tip = wide("CanopyWin");
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe {
        let _ = Shell_NotifyIconW(if modify { NIM_MODIFY } else { NIM_ADD }, &nid);
    }
}
fn remove_tray(main: HWND) {
    let nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: main, uID: 1, ..Default::default() };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn quit(main: HWND) {
    with_app(|a| {
        a.shutdown();
        for i in &a.islands {
            unsafe {
                let _ = DestroyWindow(i.hwnd);
            }
        }
        if let Some(w) = &a.widget {
            unsafe {
                let _ = DestroyWindow(w.hwnd);
            }
        }
    });
    remove_tray(main);
    unsafe {
        let _ = DestroyWindow(main);
    }
}

extern "system" fn main_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if m == TASKBAR_CREATED.with(|t| *t.borrow()) && m != 0 {
            let icon = with_app(|a| a.tray_icon).unwrap_or_default();
            add_tray(h, icon, false);
            return LRESULT(0);
        }
        match m {
            WM_APP_EV => {
                with_app(|a| a.drain());
                return LRESULT(0);
            }
            WM_TIMER => {
                match w.0 {
                    ID_FRAME => {
                        with_app(|a| a.pump());
                    }
                    ID_DEADLINE => {
                        with_app(|a| a.deadline_fired());
                    }
                    ID_TICK => {
                        with_app(|a| a.tick());
                    }
                    ID_TOPMOST => {
                        with_app(|a| a.reassert_topmost());
                    }
                    ID_REBUILD => {
                        let _ = KillTimer(h, ID_REBUILD);
                        with_app(|a| a.rebuild_islands());
                    }
                    ID_DRIVES => {
                        let _ = KillTimer(h, ID_DRIVES);
                        with_app(|a| a.check_drives());
                    }
                    ID_POLLCUR => {
                        // the cursor is over a click-through part of a window: watch for it entering the island or leaving
                        with_app(|a| {
                            let mut p = POINT::default();
                            let _ = GetCursorPos(&mut p);
                            let mut keep = false;
                            for i in &mut a.islands {
                                if !i.transparent {
                                    continue;
                                }
                                let (x, y) = i.to_local(p.x, p.y);
                                let inside_win = x >= 0.0 && y >= 0.0 && x < island::WIN_W && y < island::WIN_H;
                                if i.in_pill(x, y) || !inside_win {
                                    i.transparent = false;
                                    set_transparent(i.hwnd, false);
                                } else {
                                    keep = true;
                                }
                            }
                            if let Some(wg) = &mut a.widget {
                                if wg.hovered {
                                    let mut rc = RECT::default();
                                    let _ = GetWindowRect(wg.hwnd, &mut rc);
                                    if p.x < rc.left || p.x >= rc.right || p.y < rc.top || p.y >= rc.bottom {
                                        wg.hovered = false;
                                        wg.hover_act = None;
                                        wg.dirty = true;
                                    } else {
                                        keep = true;
                                    }
                                }
                            }
                            if !keep {
                                let _ = KillTimer(a.main, ID_POLLCUR);
                            }
                            a.pump();
                        });
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            lock::WM_APP_LOCK => {
                with_app(|a| {
                    a.lock_key(w.0, l.0 != 0);
                    a.pump();
                });
                return LRESULT(0);
            }
            WM_HOTKEY => {
                with_app(|a| {
                    a.hotkey(w.0 as i32);
                    a.pump();
                });
                return LRESULT(0);
            }
            WM_APP_TRAY => {
                let ev = (l.0 & 0xFFFF) as u32;
                if ev == WM_LBUTTONUP {
                    // left click: the settings window; right click: the quick menu
                    with_app(|a| a.open_settings());
                    return LRESULT(0);
                }
                if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                    let menu = with_app(|a| a.build_menu());
                    if let Some(menu) = menu {
                        let mut p = POINT::default();
                        let _ = GetCursorPos(&mut p);
                        let _ = SetForegroundWindow(h);
                        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, p.x, p.y, 0, h, None);
                        let _ = PostMessageW(h, WM_NULL, WPARAM(0), LPARAM(0));
                        let _ = DestroyMenu(menu);
                        if cmd.0 != 0 && with_app(|a| a.menu_cmd(cmd.0 as u32)).unwrap_or(false) {
                            quit(h);
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_DISPLAYCHANGE => {
                with_app(|a| a.display_changed());
                SetTimer(h, ID_REBUILD, 500, None);
            }
            WM_SETTINGCHANGE => {
                if w.0 as u32 == SPI_SETWORKAREA.0 {
                    SetTimer(h, ID_REBUILD, 500, None);
                }
            }
            WM_DEVICECHANGE => {
                SetTimer(h, ID_DRIVES, 400, None);
            }
            WM_POWERBROADCAST => {
                with_app(|a| {
                    match w.0 as u32 {
                        4 => a.suspend(), // PBT_APMSUSPEND
                        7 => {
                            a.power(false); // resumed by the user
                            a.woke();
                        }
                        18 => a.power(false), // resumed, maybe only for a moment and with the screen off
                        0x8013 if l.0 != 0 => {
                            // a power setting we asked for: the screen (0 off, 1 on, 2 dimmed)
                            let s = &*(l.0 as *const windows::Win32::System::Power::POWERBROADCAST_SETTING);
                            if s.PowerSetting == windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE {
                                a.power(s.Data[0] == 0);
                                if s.Data[0] != 0 {
                                    a.woke();
                                }
                            }
                        }
                        _ => {}
                    }
                    a.read_battery(true);
                    a.pump();
                });
                return LRESULT(1);
            }
            WM_WTSSESSION_CHANGE => {
                if [WTS_SESSION_LOCK, WTS_CONSOLE_DISCONNECT, WTS_SESSION_UNLOCK].contains(&(w.0 as u32)) {
                    with_app(|a| a.session_locked());
                }
                if [WTS_SESSION_LOCK, WTS_SESSION_UNLOCK].contains(&(w.0 as u32)) {
                    with_app(|a| a.windows_locked(w.0 as u32 == WTS_SESSION_LOCK));
                }
                if w.0 as u32 == WTS_SESSION_UNLOCK {
                    with_app(|a| a.unlocked());
                }
                return LRESULT(0);
            }
            WM_COPYDATA => {
                let cd = &*(l.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
                if cd.dwData == src_claude::COPY_TAG && !cd.lpData.is_null() && cd.cbData < 1 << 20 {
                    let b = std::slice::from_raw_parts(cd.lpData as *const u8, cd.cbData as usize);
                    if let Ok(hk) = serde_json::from_slice::<ClaudeHook>(b) {
                        // answer the hook process at once; handle the event after
                        let _ = ReplyMessage(LRESULT(1));
                        with_app(|a| {
                            a.claude_hook(hk);
                            a.pump();
                        });
                    }
                    return LRESULT(1);
                }
            }
            WM_CLIPBOARDUPDATE => {
                with_app(|a| a.clipboard());
                return LRESULT(0);
            }
            WM_QUERYENDSESSION => return LRESULT(1),
            WM_ENDSESSION => {
                if w.0 != 0 {
                    with_app(|a| a.shutdown());
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

fn main() {
    // Claude Code hook: forward the event to the running island and leave
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a=="--codex-event") {return codex_chat::hook();}
    if args.len() >= 4 && args[1] == "--chat-dump" {
        src_claude::chat_dump(&args[2], &args[3]);
        return;
    }
    // prints the visualizer bands for 4 s to %TEMP%\canopy-viz.txt (play some audio meanwhile)
    if std::env::args().any(|a| a == "--viz-test") {
        src_viz::start();
        src_viz::set_active(true);
        let mut out = String::new();
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            out += &format!("{:?}
", src_viz::bands());
        }
        let _ = std::fs::write(std::env::temp_dir().join("canopy-viz.txt"), out);
        return;
    }
    if std::env::args().any(|a| a == "--hook") {
        src_claude::hook_main();
        return;
    }
    if args.len() >= 3 && args[1] == "--lock-setup" {
        return lock::setup_main(&args[2]);
    }
    if args.len() >= 3 && args[1] == "--lock-guard" {
        return lock::guard_main(args[2].parse().unwrap_or(0));
    }
    if args.len() >= 3 && args[1] == "--np-shot" {
        nowplaying::shot_main(&args[2..]);
        return;
    }
    unsafe {
        // one copy only
        let name = wide("Local\\CanopyWin.Native.Single");
        let _mutex = CreateMutexW(None, true, PCWSTR(name.as_ptr()));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = CoInitializeSecurity(None, -1, None, None, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE, None);

        let rx = init_channel();
        register("CanopyMain", Some(main_proc));
        register("CanopyIsland", Some(island_proc));
        register("CanopyWidget", Some(widget_proc));
        register("CanopySettings", Some(settings_proc));
        register("CanopyNow", Some(now_proc));
        register("CanopyCover", Some(cover_proc));
        reply::register();
        let Some(main) = create("CanopyMain", WS_EX_TOOLWINDOW) else { return };
        MAIN_HWND.store(main.0 as isize, Ordering::SeqCst);
        let tc = wide("TaskbarCreated");
        TASKBAR_CREATED.with(|t| *t.borrow_mut() = RegisterWindowMessageW(PCWSTR(tc.as_ptr())));

        let g = match gfx::Gfx::new() {
            Ok(g) => g,
            Err(e) => {
                logm(&format!("graphics init failed: {e:?}"));
                return;
            }
        };
        let mut app = App::new(main, rx, g);

        // first run of the native build: take over the Electron build's launch-at-login entry
        if !app.d.s.migrated {
            if settings::migrate_old_autostart() {
                settings::set_autostart(true);
            }
            app.d.s.migrated = true;
            settings::save(&app.d.s);
        }
        // banners: put back anything a crashed run left switched off, then silence again if wanted
        if !app.d.s.hide_osd {
            src_misc::restore_banners();
        }

        // tray icon from the original artwork
        let png = include_bytes!("../assets/tray.png");
        let sz = GetSystemMetrics(SM_CXSMICON);
        let icon = CreateIconFromResourceEx(png, true, 0x0003_0000, sz, sz, LR_DEFAULTCOLOR).unwrap_or_default();
        app.tray_icon = icon;
        add_tray(main, icon, false);

        let _ = RegisterHotKey(main, HK_WIDGET, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'E' as u32);
        app.sync_now_key();
        app.sync_lock();
        if app.d.s.hide_osd {
            app.set_hotkeys(true);
            src_misc::quiet_banners(true);
        }
        src_misc::hide_flyout(app.d.s.hide_osd);
        let _ = AddClipboardFormatListener(main);
        let _ = WTSRegisterSessionNotification(main, NOTIFY_FOR_THIS_SESSION);
        let _ = RegisterPowerSettingNotification(HANDLE(main.0), &windows::Win32::System::SystemServices::GUID_BATTERY_PERCENTAGE_REMAINING, REGISTER_NOTIFICATION_FLAGS(0));
        let _ = RegisterPowerSettingNotification(HANDLE(main.0), &windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE, REGISTER_NOTIFICATION_FLAGS(0))
            .map_err(|e| logm(&format!("music lock: no screen notifications: {e:?}")));
        // PCs with modern standby only tell windows about sleep when asked
        let _ = windows::Win32::System::Power::RegisterSuspendResumeNotification(HANDLE(main.0), REGISTER_NOTIFICATION_FLAGS(0))
            .map_err(|e| logm(&format!("music lock: no sleep notifications: {e:?}")));
        // a hung view must not be swapped for a ghost window that can be closed
        DisableProcessWindowsGhosting();

        let widget_open = app.d.s.widget_open;
        APP.with(|c| *c.borrow_mut() = Some(app));
        with_app(|a| {
            a.rebuild_islands();
            if widget_open {
                a.d.s.widget_open = false;
                a.toggle_widget();
            }
            if std::env::args().any(|x| x == "--settings") {
                a.open_settings();
            }
        });

        // background sources (all native, all cheap)
        src_media::start();
        src_queue::start();
        src_sys::start();
        src_priv::start();
        src_notif::start();
        src_bt::start();
        src_bright::start();
        src_misc::start_weather();
        src_claude::start();
        src_claude::start_chat();
        discord::start();
        cstats::start();
        src_codex::start();
        src_game::start();
        src_viz::start();
        src_flick::start();
        src_dsh::start();
        util::spawn("probe", || post(Ev::Hw(src_sys::probe())));

        SetTimer(main, ID_TICK, 1000, None);
        SetTimer(main, ID_TOPMOST, 3000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if reply::key(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // free the renderer here: left to process exit, its worker threads are already gone and it crashes (0xc000000d)
        let app = APP.with(|c| c.borrow_mut().take());
        drop(app);
    }
}
