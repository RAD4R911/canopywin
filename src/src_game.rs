// Which game are you playing? Used by the Discord presence.
//
// A process counts as a game when either
//   - its exe lives in a game library folder (Steam, Epic, Riot, Xbox, EA, Ubisoft, GOG, Battle.net, Rockstar, Roblox...), or
//   - it is the foreground window, covers the whole monitor, and isn't a browser / player / system app.
// Once found, the game sticks until its process exits (alt-tabbing to Discord doesn't clear it).

use crate::util::*;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::PWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, PartialEq, Debug)]
pub struct Game {
    pub pid: u32,
    pub name: String,
    pub since: u64, // unix seconds
}

static CUR: Mutex<Option<Game>> = Mutex::new(None);

pub fn current() -> Option<Game> {
    CUR.lock().unwrap().clone()
}

const LIBS: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\xboxgames\\",
    "\\ea games\\",
    "\\electronic arts\\",
    "\\ubisoft game launcher\\games\\",
    "\\gog galaxy\\games\\",
    "\\gog games\\",
    "\\rockstar games\\",
    "\\battle.net\\",
    "\\blizzard\\",
    "\\roblox\\versions\\",
    "\\minecraft launcher\\",
    "\\itch\\apps\\",
];

// launchers, helpers and anti-cheat that sit in game folders but aren't the game
const NOT_GAME: &[&str] = &[
    "steam", "steamwebhelper", "epicgameslauncher", "epicwebhelper", "riotclientservices", "riotclientux", "riotclientuxrender",
    "riotclientcrashhandler", "vgc", "vgtray", "eadesktop", "eabackgroundservice", "ealauncher", "upc", "ubisoftconnect",
    "uplaywebcore", "galaxyclient", "battle.net", "agent", "rockstarlauncher", "socialclubhelper", "robloxplayerlauncher",
    "minecraftlauncher", "crashreportclient", "unrealcefsubprocess", "easyanticheat", "easyanticheat_eos", "beservice",
    "battleye", "crashpad_handler", "unitycrashhandler64", "unitycrashhandler32", "cefprocess", "overlay",
];

// full-screen apps that aren't games
const NOT_FS_GAME: &[&str] = &[
    "explorer", "chrome", "msedge", "firefox", "opera", "opera_gx", "brave", "vivaldi", "arc", "iexplore", "vlc", "mpv",
    "mpc-hc64", "mpc-hc", "mpc-be64", "potplayermini64", "wmplayer", "video.ui", "microsoft.media.player", "spotify",
    "discord", "applicationframehost", "windowsterminal", "code", "devenv", "powerpnt", "obs64", "photos", "lockapp",
    "searchhost", "startmenuexperiencehost", "shellexperiencehost", "textinputhost", "claude", "canopywin", "taskmgr",
    "netflix", "acrobat", "acrord32", "winword", "excel", "zoom", "teams", "ms-teams", "streamlabs", "capcut", "premiere pro",
    "afterfx", "resolve", "photoshop", "snippingtool", "screenclippinghost", "screensketch", "gamebar", "gamebarftserver",
    "xboxpcapp", "gameoverlayui", "nvidia overlay", "nvidia share", "steam", "steamwebhelper", "mspaint", "notepad",
    "screenrecorder", "sharex", "lightshot", "greenshot", "medal", "outplayed", "overwolf", "rtss", "msiafterburner",
    "magnify", "osk", "rundll32", "consent", "logonui", "vlc", "plex", "kodi", "stremio", "mstsc", "vmware", "virtualboxvm",
];

pub fn exe_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }
}

fn stem(path: &str) -> String {
    let f = path.rsplit('\\').next().unwrap_or(path);
    f.strip_suffix(".exe").or_else(|| f.strip_suffix(".EXE")).unwrap_or(f).to_lowercase()
}

fn processes() -> Vec<u32> {
    let mut out = vec![];
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                out.push(e.th32ProcessID);
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// the title of the process's biggest visible top-level window
fn window_title(pid: u32) -> Option<String> {
    struct S {
        pid: u32,
        best: (i64, String),
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let s = &mut *(l.0 as *mut S);
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        if p == s.pid && IsWindowVisible(h).as_bool() && GetWindow(h, GW_OWNER).map(|o| o.0.is_null()).unwrap_or(true) {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(h, &mut buf);
            if n > 0 && area > s.best.0 {
                s.best = (area, String::from_utf16_lossy(&buf[..n as usize]));
            }
        }
        TRUE
    }
    let mut s = S { pid, best: (0, String::new()) };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut s as *mut S as isize));
    }
    if s.best.1.trim().is_empty() {
        None
    } else {
        Some(s.best.1)
    }
}

/// a tidy game name: the window title without engine noise, else the exe name
fn game_name(pid: u32, path: &str) -> String {
    let st = path.rsplit('\\').next().unwrap_or(path);
    let st = st.strip_suffix(".exe").or_else(|| st.strip_suffix(".EXE")).unwrap_or(st);
    let mut t = window_title(pid).unwrap_or_default();
    for cut in [" (64-bit", " (32-bit", " - ", " – ", " — ", " (DX1", " [DX1", "  ", " | ", " v0.", " v1.", " v2.", " Build "] {
        if let Some(i) = t.find(cut) {
            t.truncate(i);
        }
    }
    let t = t.trim().to_string();
    // steam folder name is usually the real title ("steamapps\common\<Game>\...")
    let lp = path.to_lowercase();
    let folder = lp.find("\\steamapps\\common\\").map(|i| {
        let rest = &path[i + 18..];
        rest.split('\\').next().unwrap_or("").to_string()
    });
    if let Some(f) = folder.filter(|f| !f.is_empty()) {
        f
    } else if !t.is_empty() && t.chars().count() <= 48 {
        t
    } else {
        let s = st.replace(['_', '-'], " ");
        let s = s.trim_end_matches(" Win64 Shipping").trim_end_matches("Win64-Shipping").trim().to_string();
        let mut c = s.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => s,
        }
    }
}

fn library_game(pid: u32) -> Option<String> {
    let p = exe_path(pid)?;
    let lp = p.to_lowercase();
    if !LIBS.iter().any(|l| lp.contains(l)) {
        return None;
    }
    let st = stem(&p);
    if NOT_GAME.iter().any(|n| st == *n) || st.contains("launcher") || st.contains("crash") || st.contains("helper") || st.contains("updater") {
        return None;
    }
    // needs a real window, so background services in game folders don't count
    window_title(pid)?;
    Some(p)
}

fn fullscreen_game() -> Option<(u32, String)> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == GetShellWindow() || fg == GetDesktopWindow() {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(fg, &mut r).ok()?;
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }
        let m = mi.rcMonitor;
        if !(r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom) {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let p = exe_path(pid)?;
        let lp = p.to_lowercase();
        if lp.contains("\\windows\\") || lp.contains("\\windowsapps\\microsoft.") {
            return None;
        }
        let st = stem(&p);
        if NOT_FS_GAME.iter().any(|n| st == *n) {
            return None;
        }
        Some((pid, p))
    }
}

fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn start() {
    spawn("game", || {
        let mut tick = 0u32;
        let mut fs_prev: Option<u32> = None;
        loop {
            let cur = current();
            // keep the current game while it runs
            let alive = cur.as_ref().map(|g| exe_path(g.pid).is_some()).unwrap_or(false);
            let mut next = if alive { cur.clone() } else { None };
            // a full-screen game in front wins (that's what you're playing right now)
            let fs = fullscreen_game();
            let fs_pid = fs.as_ref().map(|f| f.0);
            let steady = fs_pid.is_some() && fs_pid == fs_prev;
            fs_prev = fs_pid;
            if let (true, Some((pid, p))) = (steady, fs) {
                if next.as_ref().map(|g| g.pid) != Some(pid) {
                    next = Some(Game { pid, name: game_name(pid, &p), since: now_s() });
                }
            } else if fs_pid.is_some() && next.is_none() {
                // a full-screen app just appeared: wait for the next check before counting it
            } else if next.is_none() && tick % 3 == 0 {
                // scan the process list every ~15 s for a game in a library folder
                next = processes().into_iter().find_map(|pid| library_game(pid).map(|p| Game { pid, name: game_name(pid, &p), since: now_s() }));
            }
            // titles change (loading screens): refresh the name now and then, keep the start time
            if let (Some(n), Some(c)) = (next.as_mut(), cur.as_ref()) {
                if n.pid == c.pid {
                    n.since = c.since;
                    if tick % 6 == 0 {
                        if let Some(p) = exe_path(n.pid) {
                            let nm = game_name(n.pid, &p);
                            if !nm.is_empty() {
                                n.name = nm;
                            }
                        }
                    }
                }
            }
            if next != cur {
                logm(&format!("game: {:?}", next.as_ref().map(|g| &g.name)));
                *CUR.lock().unwrap() = next;
            }
            tick = tick.wrapping_add(1);
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}
