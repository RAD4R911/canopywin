// Weather (IP location -> Open-Meteo) and the Windows notification-banner silencer.
use crate::model::{post, Ev, Weather};
use crate::util::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn, HRGN};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn get(url: &str) -> Option<serde_json::Value> {
    use windows::Foundation::Uri;
    use windows::Web::Http::HttpClient;
    let c = HttpClient::new().ok()?;
    let s = c.GetStringAsync(&Uri::CreateUri(&h(url)).ok()?).ok()?.get().ok()?;
    serde_json::from_str(&s.to_string()).ok()
}

pub fn start_weather() {
    spawn("weather", || loop {
        let ok = (|| {
            let g = get("https://ipwho.is/")?;
            if g.get("success").and_then(|v| v.as_bool()) == Some(false) {
                return None;
            }
            let (lat, lon) = (g.get("latitude")?.as_f64()?, g.get("longitude")?.as_f64()?);
            let w = get(&format!("https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code"))?;
            let cur = w.get("current")?;
            post(Ev::Weather(Weather {
                temp: cur.get("temperature_2m")?.as_f64()?.round() as i32,
                code: cur.get("weather_code")?.as_i64()? as i32,
                city: g.get("city").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            }));
            Some(())
        })();
        std::thread::sleep(Duration::from_secs(if ok.is_some() { 20 * 60 } else { 120 }));
    });
}

// ---------- Windows 10's volume / media flyout ----------
// Owning the volume keys isn't enough on Windows 10: media keys and other volume changes still open the flyout.
// It is one Explorer window (volume bar + song panel) that Windows keeps showing and hiding, so it gets an empty
// region: it still "shows", but nothing is drawn. Newer Windows 11 has no such window and this does nothing.
static FLYOUT_OFF: AtomicBool = AtomicBool::new(false);
static FLYOUT_LOCK: Mutex<()> = Mutex::new(());

unsafe fn flyouts() -> Vec<HWND> {
    let mut out = vec![];
    let mut shell = 0u32;
    GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell));
    if shell == 0 {
        return out; // Explorer is restarting
    }
    let (host, dui) = (wide("NativeHWNDHost"), wide("DirectUIHWND"));
    let mut h = HWND::default();
    while let Ok(n) = FindWindowExW(HWND::default(), h, PCWSTR(host.as_ptr()), PCWSTR::null()) {
        if n.0.is_null() {
            break;
        }
        h = n;
        // other Explorer dialogs use the same class: only the flyout is a topmost window that never takes focus
        let want = (WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0) as isize;
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let has_dui = FindWindowExW(h, HWND::default(), PCWSTR(dui.as_ptr()), PCWSTR::null()).map(|c| !c.0.is_null()).unwrap_or(false);
        if pid == shell && GetWindowLongPtrW(h, GWL_EXSTYLE) & want == want && has_dui {
            out.push(h);
        }
    }
    out
}

pub fn hide_flyout(on: bool) {
    if !on {
        FLYOUT_OFF.store(false, Ordering::SeqCst);
        let _g = FLYOUT_LOCK.lock();
        unsafe {
            for h in flyouts() {
                SetWindowRgn(h, HRGN::default(), true); // also repairs one left hidden by a crash
            }
        }
        return;
    }
    if FLYOUT_OFF.swap(true, Ordering::SeqCst) {
        return;
    }
    spawn("flyout", || unsafe {
        // Explorer creates the window late, and again after a restart: watch for a new one
        let mut done: Vec<isize> = vec![];
        while FLYOUT_OFF.load(Ordering::SeqCst) {
            {
                let _g = FLYOUT_LOCK.lock();
                if !FLYOUT_OFF.load(Ordering::SeqCst) {
                    break;
                }
                let now = flyouts();
                for h in &now {
                    if !done.contains(&(h.0 as isize)) {
                        // the window owns the region once this succeeds
                        let ok = SetWindowRgn(*h, CreateRectRgn(0, 0, 0, 0), true) != 0;
                        logm(&format!("windows volume flyout hidden: {ok}"));
                    }
                }
                done = now.iter().map(|h| h.0 as isize).collect();
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

// ---------- notification banners ----------
// Turns off "Show notification banners" for every app while CanopyWin runs (notifications still reach the
// notification center, so the island can show them). Same backup file as the Electron build, so either can restore.
const NBASE: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
static BANNERS_ON: AtomicBool = AtomicBool::new(false);
static BLOCK: Mutex<()> = Mutex::new(());
fn bak() -> std::path::PathBuf {
    appdata().join("canopywin-banners.json")
}
fn load() -> BTreeMap<String, i64> {
    std::fs::read_to_string(bak()).ok().and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok()).unwrap_or_default()
}

pub fn quiet_banners(on: bool) {
    if on {
        if BANNERS_ON.swap(true, Ordering::SeqCst) {
            return;
        }
        spawn("banners", || unsafe {
            let ev = CreateEventW(None, false, false, None).unwrap_or_default();
            // keep the watched key open: closing it would signal the event and spin this loop
            let mut watch: Option<Key> = None;
            while BANNERS_ON.load(Ordering::SeqCst) {
                {
                    let _g = BLOCK.lock();
                    if !BANNERS_ON.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Some(root) = reg_open(HKEY_CURRENT_USER, NBASE, true) {
                        let mut h = load();
                        let mut dirty = false;
                        for name in reg_subkeys(&root) {
                            let Some(k) = reg_open(root.0, &name, true) else { continue };
                            let cur = reg_dword(&k, "ShowBanner");
                            if cur == Some(0) {
                                continue;
                            }
                            if !h.contains_key(&name) {
                                h.insert(name.clone(), cur.map(|v| v as i64).unwrap_or(-1));
                                dirty = true;
                            }
                            if dirty {
                                if let Ok(j) = serde_json::to_string(&h) {
                                    let _ = std::fs::write(bak(), j);
                                }
                            }
                            reg_set_dword(&k, "ShowBanner", 0);
                        }
                        let _ = RegNotifyChangeKeyValue(root.0, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, ev, true);
                        watch = Some(root);
                    }
                }
                WaitForSingleObject(ev, 5000);
                // our own ShowBanner writes also signal it; let bursts settle
                std::thread::sleep(Duration::from_millis(300));
            }
            drop(watch);
        });
    } else {
        BANNERS_ON.store(false, Ordering::SeqCst);
        restore_banners();
    }
}

/// puts every app's banner setting back the way it was (also fixes a crash of an older run)
pub fn restore_banners() {
    let _g = BLOCK.lock();
    let h = load();
    if h.is_empty() {
        let _ = std::fs::remove_file(bak());
        return;
    }
    if let Some(root) = reg_open(HKEY_CURRENT_USER, NBASE, true) {
        for (k, v) in &h {
            if let Some(key) = reg_open(root.0, k, true) {
                if *v < 0 {
                    reg_delete_value(&key, "ShowBanner");
                } else {
                    reg_set_dword(&key, "ShowBanner", *v as u32);
                }
            }
        }
    }
    let _ = std::fs::remove_file(bak());
    let _ = HANDLE::default();
}
