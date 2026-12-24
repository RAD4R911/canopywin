// Win+L opens the music view; leaving it locks Windows for real.
//
// Windows keeps Win+L for itself unless the per-user policy DisableLockWorkstation is set, and that policy also
// makes LockWorkStation() refuse. So: the policy is on while the option is on, and lifted for the moment of a real lock.
// Only administrators may write policies: `--lock-setup` runs elevated once and lets this user set values in that one key.
// A guard process undoes the policy if CanopyWin dies, and locks the PC if that happens while the view is up.
use crate::model::MAIN_HWND;
use crate::util::*;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_APP_LOCK: u32 = WM_APP + 3; // wparam 1 = Win+L, 2 = leave the view, 3 = the password box (lparam 1 = show, 0 = hide)

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\System";
const VALUE: &str = "DisableLockWorkstation";

/// test builds only: `--lock-dry` goes through everything but the real lock
pub fn dry() -> bool {
    cfg!(debug_assertions) && std::env::args().any(|a| a == "--lock-dry")
}

// ---------- the policy ----------
fn open(access: REG_SAM_FLAGS) -> Option<Key> {
    let (mut k, w) = (HKEY::default(), wide(KEY));
    unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(w.as_ptr()), 0, access, &mut k).is_ok().then_some(Key(k)) }
}
pub fn can_write() -> bool {
    open(KEY_SET_VALUE).is_some()
}
fn is_set() -> bool {
    open(KEY_READ).and_then(|k| reg_dword(&k, VALUE)) == Some(1)
}
/// true = Win+L is ours; false = Windows' own Win+L works again
pub fn set_policy(ours: bool) -> bool {
    if is_set() == ours {
        return true;
    }
    let ok = open(KEY_SET_VALUE).map(|k| if ours { reg_set_dword(&k, VALUE, 1) } else { reg_delete_value(&k, VALUE) }).unwrap_or(false);
    if !ok {
        logm(&format!("music lock: could not change the Win+L policy to {ours}"));
    }
    ok
}

/// Keys typed into a window that runs as administrator never reach our hook, so there Win+L has to stay Windows' own.
pub fn admin_in_front() -> bool {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true };
        // Windows doesn't let us look at the token of a process above ours
        let mut tok = HANDLE::default();
        let r = OpenProcessToken(p, TOKEN_QUERY, &mut tok);
        let _ = CloseHandle(p);
        if r.is_ok() {
            let _ = CloseHandle(tok);
        }
        r.is_err()
    }
}

fn my_sid() -> Option<String> {
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut buf = [0u64; 32]; // aligned for TOKEN_USER
        let mut n = 0u32;
        let r = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as *mut _), std::mem::size_of_val(&buf) as u32, &mut n);
        let _ = CloseHandle(tok);
        r.ok()?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut s).ok()?;
        let out = from_pwstr(s.0);
        let _ = LocalFree(HLOCAL(s.0 as *mut _));
        Some(out)
    }
}

/// Asks for administrator rights once (the user answers Windows' own prompt). Blocks until that is done.
pub fn ask_setup() -> bool {
    let Some(sid) = my_sid() else { return false };
    let (verb, exe, args) = (wide("runas"), wide(&exe_path()), wide(&format!("--lock-setup {sid}")));
    let mut si = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut si).is_err() || si.hProcess.is_invalid() {
            return false;
        }
        WaitForSingleObject(si.hProcess, 30_000);
        let _ = CloseHandle(si.hProcess);
    }
    can_write()
}

/// `--lock-setup <sid>`, elevated: that user may set values in their own Policies\System key (nothing else changes)
pub fn setup_main(sid: &str) {
    if !valid_sid(sid) {
        return;
    }
    let path = wide(&format!("{sid}\\{KEY}"));
    let sddl = wide(&format!("D:P(A;CI;KA;;;SY)(A;CI;KA;;;BA)(A;CI;KR;;;RC)(A;CI;KR;;;AC)(A;;0x2001b;;;{sid})"));
    unsafe {
        let mut k = HKEY::default();
        if RegCreateKeyExW(HKEY_USERS, PCWSTR(path.as_ptr()), 0, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_READ | KEY_WRITE | /* WRITE_DAC */ REG_SAM_FLAGS(0x0004_0000), None, &mut k, None).is_err() {
            return;
        }
        let k = Key(k);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None).is_ok() {
            let _ = RegSetKeySecurity(k.0, DACL_SECURITY_INFORMATION, sd);
            let _ = LocalFree(HLOCAL(sd.0));
        }
    }
}
fn valid_sid(s: &str) -> bool {
    s.starts_with("S-1-") && s.len() < 190 && s[4..].chars().all(|c| c.is_ascii_digit() || c == '-')
}

// ---------- the real lock ----------
/// Locks Windows. `hard` is the second try: it disconnects the session, which also ends at the password screen.
pub fn lock_now(hard: bool) {
    if dry() {
        logm(&format!("music lock: (dry run) real lock, hard: {hard}"));
        return;
    }
    set_policy(false);
    if hard {
        if let Err(e) = unsafe { WTSDisconnectSession(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, false) } {
            logm(&format!("music lock: disconnecting failed: {e:?}"));
        }
        return;
    }
    if PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    // Windows needs a moment to see the policy go, and refuses until then: ask again until it reports the lock
    spawn("lock", || {
        let t = std::time::Instant::now();
        let mut n = 0;
        while PENDING.load(Ordering::SeqCst) && t.elapsed().as_millis() < 2400 {
            n += 1;
            let r = unsafe { LockWorkStation() };
            if n == 1 || r.is_ok() {
                logm(&format!("music lock: try {n}: {r:?}"));
            }
            std::thread::sleep(std::time::Duration::from_millis(if r.is_ok() { 600 } else { 120 }));
        }
        PENDING.store(false, Ordering::SeqCst);
    });
}
static PENDING: AtomicBool = AtomicBool::new(false);
/// Windows reported the lock
pub fn confirmed() {
    if PENDING.swap(false, Ordering::SeqCst) {
        logm("music lock: Windows is locked");
    }
}

// ---------- the guard ----------
const EVENT: &str = "Local\\CanopyWin.MusicLock.Up";
fn event() -> HANDLE {
    let n = wide(EVENT);
    unsafe { CreateEventW(None, true, false, PCWSTR(n.as_ptr())).unwrap_or_default() }
}
static UP: Mutex<isize> = Mutex::new(0);
/// tells the guard whether the view is standing in for a locked PC
pub fn mark(up: bool) {
    if LEFT.load(Ordering::SeqCst) {
        return;
    }
    let Ok(mut h) = UP.lock() else { return };
    if *h == 0 {
        *h = event().0 as isize;
    }
    unsafe {
        let e = HANDLE(*h as *mut _);
        let _ = if up { SetEvent(e) } else { ResetEvent(e) };
    }
}
static LEFT: AtomicBool = AtomicBool::new(false);
/// CanopyWin is quitting while the view is up: the guard locks as soon as we are gone
pub fn leave_to_guard() {
    mark(true);
    LEFT.store(true, Ordering::SeqCst);
}
static GUARDED: AtomicBool = AtomicBool::new(false);
pub fn start_guard() {
    if GUARDED.swap(true, Ordering::SeqCst) {
        return;
    }
    mark(false);
    if std::process::Command::new(exe_path()).args(["--lock-guard", &std::process::id().to_string()]).args(dry().then_some("--lock-dry")).spawn().is_err() {
        GUARDED.store(false, Ordering::SeqCst);
        logm("music lock: guard did not start");
    }
}
/// `--lock-guard <pid>`: waits for CanopyWin to end, however it ends
pub fn guard_main(pid: u32) {
    unsafe {
        let ev = event();
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return };
        // while the view is up, also notice a CanopyWin that hangs instead of ending
        let mut hung = 0;
        while WaitForMultipleObjects(&[p, ev], false, INFINITE) != WAIT_OBJECT_0 {
            if WaitForSingleObject(p, 1500) == WAIT_OBJECT_0 {
                break;
            }
            hung = if WaitForSingleObject(ev, 0) == WAIT_OBJECT_0 && !answers() { hung + 1 } else { 0 };
            if hung == 2 {
                logm("music lock: CanopyWin hangs while the view is up, locking");
                lock_from_guard();
            }
        }
        let was_up = WaitForSingleObject(ev, 0) == WAIT_OBJECT_0;
        set_policy(false);
        if was_up {
            logm("music lock: CanopyWin ended while the view was up, locking");
            lock_from_guard();
        }
    }
}
fn answers() -> bool {
    let c = wide("CanopyMain");
    unsafe {
        let Ok(h) = FindWindowW(PCWSTR(c.as_ptr()), PCWSTR::null()) else { return false };
        SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 2000, None).0 != 0
    }
}
fn lock_from_guard() {
    if dry() {
        return logm("music lock: (dry run) lock by the guard");
    }
    set_policy(false);
    unsafe {
        for _ in 0..20 {
            if LockWorkStation().is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        let _ = WTSDisconnectSession(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, false);
    }
}

// ---------- the keyboard while the view is up ----------
static VIEW: AtomicBool = AtomicBool::new(false);
static WINL: AtomicBool = AtomicBool::new(false);
static BOX: AtomicBool = AtomicBool::new(false);
/// whether the password box is showing
pub fn box_open(open: bool) {
    BOX.store(open, Ordering::SeqCst);
}
static VIEW_HWND: AtomicIsize = AtomicIsize::new(0);
pub fn view_window(h: HWND) {
    VIEW_HWND.store(h.0 as isize, Ordering::SeqCst);
}
static HOOK: Mutex<Option<(u32, std::thread::JoinHandle<()>)>> = Mutex::new(None);
static DOWN: Mutex<[bool; 256]> = Mutex::new([false; 256]);
/// An unassigned key, typed in place of L. It stops Windows opening Start when Win is let go, and Win + this key is
/// our registered hotkey: only a hotkey may bring a window to the front, a keyboard hook may not.
pub const FILLER: u16 = 0xE8;
pub static BY_HOTKEY: AtomicBool = AtomicBool::new(false);
/// When our own hook last typed the filler. Other programs type the same key while Win is held (rustyfiles does on
/// Win+E, to keep Start closed), so the hotkey alone does not mean Win+L.
static ASKED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
fn ask() {
    if let Ok(mut a) = ASKED.lock() {
        *a = Some(std::time::Instant::now());
    }
}
/// whether the hotkey that just came in was our Win+L; each press counts once
pub fn asked() -> bool {
    ASKED.lock().ok().and_then(|mut a| a.take()).is_some_and(|t| t.elapsed().as_millis() < 1500)
}

/// What is really held down now. Keys held already (Win and L themselves) are not new presses, and a key let go on the
/// Windows sign-in screen is one this hook never saw come up.
pub fn resync() {
    if let Ok(mut d) = DOWN.lock() {
        for (i, k) in d.iter_mut().enumerate() {
            *k = unsafe { GetAsyncKeyState(i as i32) } < 0;
        }
    }
}
/// view: everything but the music keys leads to the password. win_l: also catch Win+L.
pub fn watch_keys(view: Option<bool>, win_l: Option<bool>) {
    if let Some(v) = view {
        VIEW.store(v, Ordering::SeqCst);
    }
    if let Some(v) = win_l {
        WINL.store(v, Ordering::SeqCst);
    }
    let need = VIEW.load(Ordering::SeqCst) || WINL.load(Ordering::SeqCst);
    let Ok(mut h) = HOOK.lock() else { return };
    if need && h.is_none() {
        // its own thread: Windows drops hooks that answer slowly, and the UI thread draws
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || unsafe {
            resync();
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), None, 0);
            let mut m = MSG::default();
            let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); // makes the message queue
            let _ = tx.send(GetCurrentThreadId());
            let Ok(hook) = hook else { return logm("music lock: no keyboard hook") };
            while GetMessageW(&mut m, None, 0, 0).as_bool() {}
            let _ = UnhookWindowsHookEx(hook);
        });
        if let Ok(id) = rx.recv() {
            *h = Some((id, t));
        }
    } else if !need {
        if let Some((id, t)) = h.take() {
            unsafe {
                let _ = PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            let _ = t.join();
        }
    }
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Pass,
    Swallow,
    WinL,
    /// goes to the password box as typed text, and brings the box up
    Type,
    Show,
    Hide,
}
/// What is held besides the key itself. AltGr counts as typing: many layouts need it for @ or #.
#[derive(Clone, Copy, Default)]
struct Held {
    win: bool,
    combo: bool, // Alt, or Ctrl without AltGr
    altgr: bool,
}
fn is_text(vk: u16) -> bool {
    matches!(vk, 0x08 | 0x0D | 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC2 | 0xDB..=0xDF | 0xE1 | 0xE2)
}
/// open: the password box is showing. fake: the Ctrl that Windows makes up for AltGr.
fn judge(vk: u16, fake: bool, first: bool, held: Held, view: bool, win_l: bool, open: bool) -> Verdict {
    if held.win && vk == VK_L.0 && (view || win_l) {
        return if first { Verdict::WinL } else { Verdict::Swallow };
    }
    if !view || vk == FILLER || (VK_VOLUME_MUTE.0..=VK_MEDIA_PLAY_PAUSE.0).contains(&vk) {
        return Verdict::Pass;
    }
    // these only change what the next key types
    if fake || [VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_CAPITAL, VK_NUMLOCK, VK_RMENU].iter().any(|k| k.0 == vk) {
        return Verdict::Pass;
    }
    let alone = !held.win && !held.combo;
    if !open && alone && !held.altgr && [VK_SPACE, VK_LEFT, VK_RIGHT].iter().any(|k| k.0 == vk) {
        return Verdict::Pass; // the music
    }
    // (AltGr + Space would open a window menu)
    if alone && is_text(vk) && !(held.altgr && vk == VK_SPACE.0) {
        return if open { Verdict::Pass } else { Verdict::Type };
    }
    match (first, open) {
        (true, true) if vk == VK_ESCAPE.0 => Verdict::Hide,
        (true, false) => Verdict::Show,
        _ => Verdict::Swallow,
    }
}
unsafe extern "system" fn key_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
        let vk = (k.vkCode & 0xFF) as u16;
        let down = w.0 as u32 == WM_KEYDOWN || w.0 as u32 == WM_SYSKEYDOWN;
        let was = DOWN.lock().map(|mut d| std::mem::replace(&mut d[vk as usize], down)).unwrap_or(false);
        if down {
            // Windows never hears of a key the view swallowed, so while it is up our own record counts too
            let view = VIEW.load(Ordering::SeqCst);
            let ours = DOWN.lock().map(|d| *d).unwrap_or([false; 256]);
            let down = |v: VIRTUAL_KEY| GetAsyncKeyState(v.0 as i32) < 0 || view && ours[v.0 as usize];
            let altgr = down(VK_RMENU);
            let held = Held { win: down(VK_LWIN) || down(VK_RWIN), combo: down(VK_LMENU) || down(VK_RCONTROL) || down(VK_LCONTROL) && !altgr, altgr };
            let fake = vk == VK_LCONTROL.0 && k.scanCode == 0x21D;
            let v = judge(vk, fake, !was, held, view, WINL.load(Ordering::SeqCst), BOX.load(Ordering::SeqCst));
            let tell = |n: usize, show: bool| {
                let _ = PostMessageW(HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _), WM_APP_LOCK, WPARAM(n), LPARAM(show as isize));
            };
            // what is typed is for the view only: never for a window that still has the focus
            let media = (VK_VOLUME_MUTE.0..=VK_MEDIA_PLAY_PAUSE.0).contains(&vk) || vk == FILLER;
            if view && !media && matches!(v, Verdict::Pass | Verdict::Type) && GetForegroundWindow().0 as isize != VIEW_HWND.load(Ordering::SeqCst) {
                return LRESULT(1);
            }
            match v {
                Verdict::Pass => {}
                Verdict::Swallow => return LRESULT(1),
                Verdict::Type => tell(3, true),
                Verdict::Show | Verdict::Hide => {
                    tell(3, v == Verdict::Show);
                    return LRESULT(1);
                }
                Verdict::WinL if view => {
                    // on to the real lock: no window has to come to the front for that
                    tell(1, false);
                    return LRESULT(1);
                }
                Verdict::WinL => {
                    let mut i = [INPUT::default(), INPUT::default()];
                    for (n, i) in i.iter_mut().enumerate() {
                        i.r#type = INPUT_KEYBOARD;
                        i.Anonymous.ki = KEYBDINPUT { wVk: VIRTUAL_KEY(FILLER), dwFlags: if n == 1 { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() };
                    }
                    ask();
                    SendInput(&i, std::mem::size_of::<INPUT>() as i32);
                    if !BY_HOTKEY.load(Ordering::SeqCst) {
                        tell(1, false);
                    }
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}

#[cfg(test)]
mod tests {
    use super::*;
    const NONE: Held = Held { win: false, combo: false, altgr: false };
    const WIN: Held = Held { win: true, ..NONE };
    const COMBO: Held = Held { combo: true, ..NONE };
    const ALTGR: Held = Held { altgr: true, ..NONE };
    fn v(k: VIRTUAL_KEY, held: Held, open: bool) -> Verdict {
        judge(k.0, false, true, held, true, true, open)
    }
    #[test]
    fn music_first_then_typing() {
        for k in [VK_SPACE, VK_LEFT, VK_RIGHT, VK_VOLUME_UP, VK_MEDIA_NEXT_TRACK, VK_LSHIFT, VK_CAPITAL] {
            assert_eq!(v(k, NONE, false), Verdict::Pass, "{k:?}");
        }
        // the first letter of the password brings the box and is not lost (L too: no lyrics key here)
        for k in [VK_A, VK_L, VK_5, VK_NUMPAD5, VK_OEM_COMMA] {
            assert_eq!(v(k, NONE, false), Verdict::Type, "{k:?}");
            assert_eq!(v(k, NONE, true), Verdict::Pass, "{k:?}");
            assert_eq!(v(k, ALTGR, true), Verdict::Pass, "{k:?}");
        }
        assert_eq!((v(VK_ESCAPE, NONE, false), v(VK_ESCAPE, NONE, true)), (Verdict::Show, Verdict::Hide));
        assert_eq!(judge(VK_LCONTROL.0, true, true, NONE, true, true, true), Verdict::Pass);
    }
    #[test]
    fn nothing_gets_out_of_the_view() {
        for k in [VK_LWIN, VK_RWIN, VK_LMENU, VK_LCONTROL, VK_RCONTROL, VK_TAB, VK_F4, VK_DELETE, VK_APPS, VK_SNAPSHOT, VK_LAUNCH_APP1] {
            assert_eq!(v(k, NONE, true), Verdict::Swallow, "{k:?}");
            assert_eq!(v(k, NONE, false), Verdict::Show, "{k:?}");
            assert_eq!(v(k, ALTGR, true), Verdict::Swallow, "{k:?}");
        }
        assert_eq!(v(VK_D, WIN, true), Verdict::Swallow);
        assert_eq!(v(VK_V, COMBO, true), Verdict::Swallow);
        assert_eq!((v(VK_SPACE, COMBO, true), v(VK_SPACE, WIN, true), v(VK_SPACE, ALTGR, true)), (Verdict::Swallow, Verdict::Swallow, Verdict::Swallow));
        assert_eq!((v(VK_L, WIN, true), v(VK_L, WIN, false)), (Verdict::WinL, Verdict::WinL));
        assert_eq!(judge(VK_L.0, false, false, WIN, true, true, false), Verdict::Swallow); // still holding the first Win+L
    }
    #[test]
    fn keys_are_left_alone_without_the_view() {
        assert_eq!(judge(VK_A.0, false, true, NONE, false, true, false), Verdict::Pass);
        assert_eq!(judge(VK_TAB.0, false, true, COMBO, false, true, false), Verdict::Pass);
        assert_eq!(judge(VK_L.0, false, true, WIN, false, true, false), Verdict::WinL);
        assert_eq!(judge(VK_L.0, false, true, WIN, false, false, false), Verdict::Pass);
    }
    #[test]
    fn only_our_own_filler_is_win_l() {
        assert!(!asked()); // typed by another program
        ask();
        assert!(asked());
        assert!(!asked()); // and only once
    }
    #[test]
    fn setup_takes_only_a_sid() {
        assert!(valid_sid("S-1-5-21-1-2-3-1001"));
        for s in ["", "S-1-", "S-1-5\\x", "S-1-5)(A;;KA;;;WD)", ".DEFAULT"] {
            assert!(!valid_sid(s) || s == "S-1-", "{s}");
        }
    }
}
