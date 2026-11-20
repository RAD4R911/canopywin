// Lightweight system watchers on one thread: Caps/Num Lock, keyboard layout, full-screen apps, CPU/RAM,
// Do Not Disturb, VPN, Wi-Fi/Bluetooth radios, Wi-Fi network, internet, downloads in progress.
// Replaces vol.ps1 (keys part), extras.ps1, probe.ps1, netsh polling and the Node download scanner.
use crate::model::*;
use crate::util::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::AF_UNSPEC;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn ft(f: &FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

/// Wi-Fi name + signal from the connection profile. (The WLAN API makes Windows 11 show a
/// "Location has been turned off" prompt, so it is not used.) None = this PC has no Wi-Fi adapter.
pub fn wifi_now() -> Option<Wifi> {
    use windows::Networking::Connectivity::*;
    let has = windows::Devices::Radios::Radio::GetRadiosAsync()
        .and_then(|o| o.get())
        .map(|rs| rs.into_iter().any(|r| r.Kind().map(|k| k == windows::Devices::Radios::RadioKind::WiFi).unwrap_or(false)))
        .unwrap_or(false);
    if !has {
        return None;
    }
    let mut w = Wifi::default();
    if let Ok(p) = NetworkInformation::GetInternetConnectionProfile() {
        if p.IsWlanConnectionProfile().unwrap_or(false) {
            w.connected = true;
            w.ssid = p.ProfileName().map(|h| h.to_string()).unwrap_or_default();
            w.signal = p.GetSignalBars().and_then(|b| b.Value()).map(|b| b as u32 * 20).unwrap_or(60);
        }
    }
    Some(w)
}

fn vpn_up() -> bool {
    const NAMES: [&str; 13] = ["vpn", "tap-windows", "wireguard", "wintun", "tailscale", "nordlynx", "openvpn", "anyconnect", "fortinet", "proton", "mullvad", "warp", "zerotier"];
    unsafe {
        let mut size = 16_000u32;
        let mut buf = vec![0u8; size as usize];
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut r = GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buf.as_mut_ptr() as _), &mut size);
        if r == ERROR_BUFFER_OVERFLOW.0 {
            buf = vec![0u8; size as usize];
            r = GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buf.as_mut_ptr() as _), &mut size);
        }
        if r != 0 {
            return false;
        }
        let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            let a = &*p;
            if a.OperStatus == IfOperStatusUp {
                let d = from_pwstr(a.Description.0).to_lowercase();
                let n = from_pwstr(a.FriendlyName.0).to_lowercase();
                if NAMES.iter().any(|k| d.contains(k) || n.contains(k)) {
                    return true;
                }
            }
            p = a.Next;
        }
        false
    }
}

fn online() -> bool {
    use windows::Networking::Connectivity::*;
    NetworkInformation::GetInternetConnectionProfile()
        .and_then(|p| p.GetNetworkConnectivityLevel())
        .map(|l| l == NetworkConnectivityLevel::InternetAccess || l == NetworkConnectivityLevel::ConstrainedInternetAccess)
        .unwrap_or(false)
}

fn radios() -> Option<(bool, bool)> {
    use windows::Devices::Radios::*;
    let rs = Radio::GetRadiosAsync().ok()?.get().ok()?;
    let (mut w, mut b) = (true, true);
    for r in rs {
        let on = r.State().map(|s| s == RadioState::On).unwrap_or(true);
        match r.Kind() {
            Ok(RadioKind::WiFi) => w = on,
            Ok(RadioKind::Bluetooth) => b = on,
            _ => {}
        }
    }
    Some((w, b))
}

fn dnd() -> bool {
    reg_open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings", false)
        .and_then(|k| reg_dword(&k, "NOC_GLOBAL_SETTING_TOASTS_ENABLED"))
        .map(|v| v == 0)
        .unwrap_or(false)
}

fn downloads_dir() -> Option<std::path::PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Downloads, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(std::path::PathBuf::from)
    }
}

fn lang_code(lid: u32) -> String {
    let mut buf = [0u16; 85];
    let n = unsafe { LCIDToLocaleName(lid, Some(&mut buf), 0) };
    if n <= 0 {
        return String::new();
    }
    from_wide(&buf).split('-').next().unwrap_or("").to_uppercase()
}

pub fn probe() -> Hw {
    let mut hw = Hw { done: true, ..Default::default() };
    unsafe {
        let mut ps = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
        if windows::Win32::System::Power::GetSystemPowerStatus(&mut ps).is_ok() {
            hw.battery = ps.BatteryFlag != 128 && ps.BatteryFlag != 255;
        }
    }
    hw.wifi = wifi_now().is_some();
    hw.bluetooth = {
        use windows::Devices::Radios::*;
        Radio::GetRadiosAsync().and_then(|o| o.get()).map(|rs| rs.into_iter().any(|r| r.Kind().map(|k| k == RadioKind::Bluetooth).unwrap_or(false))).unwrap_or(false)
    };
    hw.brightness = crate::src_bright::supported();
    hw
}

pub fn start() {
    spawn("sys", || {
        let mut tick: u64 = 0;
        let mut keys: Option<(bool, bool)> = None;
        let mut kb_last: (isize, u32) = (0, 0);
        let mut fs_last: Option<bool> = None;
        let (mut idle0, mut tot0) = (0u64, 0u64);
        let mut dnd_last: Option<bool> = None;
        let mut vpn_last: Option<bool> = None;
        let mut radio_last: Option<(bool, bool)> = None;
        let mut wifi_last: Option<Wifi> = None;
        let mut online_last: Option<bool> = None;
        let mut dl_seen: HashMap<String, (u64, Instant)> = HashMap::new();
        let mut dl_any = false;
        let dl_dir = downloads_dir();
        let mut has_wifi = true;
        loop {
            // ---- every 150 ms: lock keys + keyboard layout
            unsafe {
                let caps = GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0;
                let num = GetKeyState(VK_NUMLOCK.0 as i32) & 1 != 0;
                if let Some((c0, n0)) = keys {
                    if c0 != caps || n0 != num {
                        post(Ev::LockKey { caps, num, changed_caps: c0 != caps });
                    }
                }
                keys = Some((caps, num));
                let fg = GetForegroundWindow();
                if !fg.0.is_null() {
                    let tid = GetWindowThreadProcessId(fg, None);
                    let lid = (GetKeyboardLayout(tid).0 as usize & 0xFFFF) as u32;
                    if kb_last.0 == fg.0 as isize && kb_last.1 != lid && kb_last.1 != 0 {
                        let c = lang_code(lid);
                        if !c.is_empty() {
                            post(Ev::Kb(c));
                        }
                    }
                    kb_last = (fg.0 as isize, lid);
                }
            }
            // ---- every 450 ms: full-screen app in front?
            if tick % 3 == 0 {
                unsafe {
                    if let Ok(s) = SHQueryUserNotificationState() {
                        let fs = s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE;
                        if fs_last != Some(fs) {
                            fs_last = Some(fs);
                            post(Ev::Fullscreen(fs));
                        }
                    }
                }
            }
            // ---- every 1.5 s: downloads
            if tick % 10 == 0 {
                if let Some(dir) = &dl_dir {
                    let now = Instant::now();
                    let mut cur: HashMap<String, (u64, Instant)> = HashMap::new();
                    let mut best: Option<Dl> = None;
                    if let Ok(rd) = std::fs::read_dir(dir) {
                        for e in rd.flatten() {
                            let n = e.file_name().to_string_lossy().to_string();
                            let low = n.to_lowercase();
                            let ext = [".crdownload", ".part", ".opdownload", ".download"].iter().find(|x| low.ends_with(*x));
                            let Some(ext) = ext else { continue };
                            let Ok(md) = e.metadata() else { continue };
                            let fresh = md.modified().ok().and_then(|m| m.elapsed().ok()).map(|d| d.as_secs() < 15).unwrap_or(false);
                            if !fresh {
                                continue;
                            }
                            let size = md.len();
                            let speed = dl_seen.get(&n).map(|(s0, t0)| (size.saturating_sub(*s0)) as f64 / now.duration_since(*t0).as_secs_f64().max(0.2)).unwrap_or(0.0);
                            cur.insert(n.clone(), (size, now));
                            let name = n[..n.len() - ext.len()].to_string();
                            if best.as_ref().map(|b| size as f64 > b.size).unwrap_or(true) {
                                best = Some(Dl { name, size: size as f64, speed });
                            }
                        }
                    }
                    let finished: Vec<String> = dl_seen.keys().filter(|k| !cur.contains_key(*k)).cloned().collect();
                    dl_seen = cur;
                    if best.is_some() || dl_any {
                        dl_any = best.is_some();
                        let none = best.is_none();
                        post(Ev::Dl(best));
                        if none && !finished.is_empty() {
                            let f = &finished[0];
                            let low = f.to_lowercase();
                            let cut = [".crdownload", ".part", ".opdownload", ".download"].iter().find(|x| low.ends_with(*x)).map(|x| x.len()).unwrap_or(0);
                            post(Ev::DlDone(f[..f.len() - cut].to_string()));
                        }
                    }
                }
            }
            // ---- every 2.1 s: CPU / RAM, DND
            if tick % 14 == 0 {
                unsafe {
                    let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
                    if GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).is_ok() {
                        let idle = ft(&i);
                        let tot = ft(&k) + ft(&u);
                        let cpu = if tot0 > 0 && tot > tot0 { (100.0 * (1.0 - (idle - idle0) as f64 / (tot - tot0) as f64)).round().clamp(0.0, 100.0) as u32 } else { 0 };
                        idle0 = idle;
                        tot0 = tot;
                        let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
                        let ram = if GlobalMemoryStatusEx(&mut ms).is_ok() { ms.dwMemoryLoad } else { 0 };
                        post(Ev::Stats { cpu, ram });
                    }
                }
                let d = dnd();
                if dnd_last.is_some() && dnd_last != Some(d) {
                    post(Ev::Dnd(d));
                }
                dnd_last = Some(d);
            }
            // ---- every 4.5 s: VPN, radios, Wi-Fi, internet
            if tick % 30 == 5 {
                let v = vpn_up();
                if vpn_last.is_some() && vpn_last != Some(v) {
                    post(Ev::Vpn(v));
                }
                vpn_last = Some(v);
                if let Some(r) = radios() {
                    if radio_last.is_some() && radio_last != Some(r) {
                        post(Ev::Radio { wifi: r.0, bt: r.1 });
                    }
                    radio_last = Some(r);
                }
                if has_wifi {
                    match wifi_now() {
                        None => has_wifi = false,
                        Some(w) => {
                            let changed = wifi_last.as_ref().map(|o| o.connected != w.connected || o.ssid != w.ssid).unwrap_or(false);
                            if wifi_last.as_ref() != Some(&w) {
                                post(Ev::Wifi(w.clone(), changed));
                            }
                            wifi_last = Some(w);
                        }
                    }
                }
                let o = online();
                if online_last != Some(o) {
                    post(Ev::Online(o));
                    online_last = Some(o);
                }
            }
            tick += 1;
            std::thread::sleep(Duration::from_millis(150));
        }
    });
}
