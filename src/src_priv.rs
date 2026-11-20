// Microphone / camera / screen capture in use, and voice calls.
// Windows' privacy "in use" registry (waits on change notifications instead of spawning reg.exe every 2.5 s),
// plus open UDP sockets of call apps (virtual mics), plus Discord's own call buttons via UI Automation.
// Replaces the reg.exe polling + calls.ps1 + discordui.ps1.
use crate::model::*;
use crate::util::*;
use regex::Regex;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn call_apps() -> &'static Regex {
    static R: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)discord|teams|whatsapp|skype|zoom|telegram|messenger|signal|viber|slack|webex|meet|phone ?link|yourphone|facetime|wechat|\bline\b|\bimo\b|element|hangouts|google ?chat|jami|session|mumble|teamspeak|ventrilo|guilded|clubhouse|kakao|snapchat|instagram|facebook|tiktok|bigo|botim|tango").unwrap())
}
pub fn is_call_app(a: &str) -> bool {
    call_apps().is_match(a)
}

const BASE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

fn collect(k: &Key, out: &mut Vec<Act>, depth: u32) {
    for sub in reg_subkeys(k) {
        let Some(sk) = reg_open(k.0, &sub, false) else { continue };
        if depth == 0 && sub.eq_ignore_ascii_case("NonPackaged") {
            collect(&sk, out, 1);
            continue;
        }
        let (Some(st), Some(sp)) = (reg_qword(&sk, "LastUsedTimeStart"), reg_qword(&sk, "LastUsedTimeStop")) else { continue };
        if sp != 0 || st == 0 {
            continue;
        }
        let since = filetime_to_ms(st as i64);
        if now_ms() - since > 48 * 3600_000 {
            continue; // stale entry left by a crashed app
        }
        let name = sub.rsplit('\\').next().unwrap_or(&sub).rsplit('#').next().unwrap_or(&sub).to_string();
        let name = name.strip_suffix(".exe").or_else(|| name.strip_suffix(".EXE")).map(|s| s.to_string()).unwrap_or(name);
        out.push(Act { app: name, since });
    }
}
fn in_use(kind: &str) -> Vec<Act> {
    let mut v = vec![];
    if let Some(k) = reg_open(HKEY_CURRENT_USER, &format!(r"{BASE}\{kind}"), false) {
        collect(&k, &mut v, 0);
    }
    // a call app wins over any other app that happens to hold the device
    v.sort_by(|a, b| is_call_app(&b.app).cmp(&is_call_app(&a.app)).then(a.since.cmp(&b.since)));
    v
}

const UDP_APPS: [(&str, &str); 12] = [("discord", "Discord"), ("discordptb", "Discord"), ("discordcanary", "Discord"), ("teams", "Teams"), ("ms-teams", "Teams"), ("whatsapp", "WhatsApp"), ("zoom", "Zoom"), ("telegram", "Telegram"), ("skype", "Skype"), ("signal", "Signal"), ("slack", "Slack"), ("viber", "Viber")];

fn call_pids() -> HashMap<u32, &'static str> {
    let mut m = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return m };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let n = from_wide(&e.szExeFile).to_lowercase();
                let n = n.strip_suffix(".exe").unwrap_or(&n);
                if let Some((_, pretty)) = UDP_APPS.iter().find(|(k, _)| *k == n) {
                    m.insert(e.th32ProcessID, *pretty);
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    m
}

fn udp_counts(pids: &HashMap<u32, &'static str>) -> HashMap<&'static str, u32> {
    let mut c: HashMap<&'static str, u32> = HashMap::new();
    if pids.is_empty() {
        return c;
    }
    unsafe {
        for af in [AF_INET.0 as u32, AF_INET6.0 as u32] {
            let mut size = 0u32;
            let _ = GetExtendedUdpTable(None, &mut size, false, af, UDP_TABLE_OWNER_PID, 0);
            if size == 0 {
                continue;
            }
            let mut buf = vec![0u8; size as usize + 256];
            if GetExtendedUdpTable(Some(buf.as_mut_ptr() as _), &mut size, false, af, UDP_TABLE_OWNER_PID, 0) != 0 {
                continue;
            }
            if af == AF_INET.0 as u32 {
                let t = &*(buf.as_ptr() as *const MIB_UDPTABLE_OWNER_PID);
                let rows = std::slice::from_raw_parts(t.table.as_ptr(), t.dwNumEntries as usize);
                for r in rows {
                    if r.dwLocalAddr == u32::from_ne_bytes([127, 0, 0, 1]) {
                        continue;
                    }
                    if let Some(n) = pids.get(&r.dwOwningPid) {
                        *c.entry(n).or_default() += 1;
                    }
                }
            } else {
                let t = &*(buf.as_ptr() as *const MIB_UDP6TABLE_OWNER_PID);
                let rows = std::slice::from_raw_parts(t.table.as_ptr(), t.dwNumEntries as usize);
                for r in rows {
                    let a = r.ucLocalAddr;
                    if a[..15].iter().all(|&b| b == 0) && a[15] == 1 {
                        continue;
                    }
                    if let Some(n) = pids.get(&r.dwOwningPid) {
                        *c.entry(n).or_default() += 1;
                    }
                }
            }
        }
    }
    c
}

#[derive(Default, Clone, PartialEq, Debug)]
struct Dui {
    cam: bool,
    stream: bool,
}

struct DiscordUi {
    uia: IUIAutomation,
    cond: IUIAutomationCondition,
}
impl DiscordUi {
    fn new() -> Option<DiscordUi> {
        unsafe {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let names = ["Turn Off Camera", "Stop Streaming", "Stop Sharing", "Stop Sharing Screen"];
            let mut cond: Option<IUIAutomationCondition> = None;
            for n in names {
                let v = VARIANT::from(BSTR::from(n));
                let c = uia.CreatePropertyConditionEx(UIA_NamePropertyId, &v, PropertyConditionFlags_IgnoreCase).ok()?;
                cond = Some(match cond {
                    None => c,
                    Some(o) => uia.CreateOrCondition(&o, &c).ok()?,
                });
            }
            Some(DiscordUi { uia, cond: cond? })
        }
    }
    fn read(&self, pids: &[u32]) -> Dui {
        let mut d = Dui::default();
        let mut wins: Vec<HWND> = vec![];
        unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
            let v = &mut *(l.0 as *mut (Vec<u32>, Vec<HWND>));
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if v.0.contains(&pid) && IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 && GetWindow(h, GW_OWNER).map(|o| o.0.is_null()).unwrap_or(true) {
                v.1.push(h);
            }
            TRUE
        }
        let mut st: (Vec<u32>, Vec<HWND>) = (pids.to_vec(), vec![]);
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut st as *mut _ as isize));
        }
        wins.extend(st.1);
        for h in wins {
            unsafe {
                let Ok(el) = self.uia.ElementFromHandle(h) else { continue };
                let Ok(arr) = el.FindAll(TreeScope_Descendants, &self.cond) else { continue };
                let n = arr.Length().unwrap_or(0);
                for i in 0..n {
                    if let Ok(e) = arr.GetElement(i) {
                        let nm = e.CurrentName().map(|b| b.to_string()).unwrap_or_default().to_lowercase();
                        if nm == "turn off camera" {
                            d.cam = true;
                        } else if nm.starts_with("stop sharing") || nm == "stop streaming" {
                            d.stream = true;
                        }
                    }
                }
            }
        }
        d
    }
}

pub fn start() {
    spawn("priv", || unsafe {
        let mut root = reg_open(HKEY_CURRENT_USER, BASE, false);
        let ev = CreateEventW(None, false, false, None).unwrap_or_default();
        let arm = |root: &Option<Key>| {
            if let Some(k) = root {
                let _ = RegNotifyChangeKeyValue(k.0, true, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME, ev, true);
            }
        };
        arm(&root);
        let mut last: Option<(Option<Act>, Option<Act>, Option<Act>)> = None;
        let mut udp_since: HashMap<&'static str, i64> = HashMap::new();
        let mut dui_since: HashMap<&'static str, i64> = HashMap::new();
        let mut last_udp = Instant::now() - Duration::from_secs(60);
        let mut udp: HashMap<&'static str, u32> = HashMap::new();
        let mut discord_pids: Vec<u32> = vec![];
        let mut dui_obj: Option<DiscordUi> = None;
        let mut dui = Dui::default();
        let mut last_dui = Instant::now() - Duration::from_secs(60);
        let mut reg_dirty = true;
        let mut last_reg = Instant::now();
        let mut regc: (Option<Act>, Option<Act>, Option<Act>) = (None, None, None);
        loop {
            // voice sockets every 3 s
            if last_udp.elapsed() >= Duration::from_secs(3) {
                last_udp = Instant::now();
                let pids = call_pids();
                udp = udp_counts(&pids);
                for k in udp.keys() {
                    udp_since.entry(*k).or_insert_with(now_ms);
                }
                udp_since.retain(|k, _| udp.contains_key(k));
                discord_pids = pids.iter().filter(|(_, n)| **n == "Discord").map(|(p, _)| *p).collect();
            }
            // Discord's call buttons every 2 s, only while Discord holds a voice connection
            if udp.get("Discord").copied().unwrap_or(0) > 0 {
                if last_dui.elapsed() >= Duration::from_secs(2) {
                    last_dui = Instant::now();
                    if dui_obj.is_none() {
                        dui_obj = DiscordUi::new();
                    }
                    if let Some(o) = &dui_obj {
                        dui = o.read(&discord_pids);
                    }
                }
            } else {
                dui = Dui::default();
                dui_obj = None;
            }
            for (k, on) in [("cam", dui.cam), ("stream", dui.stream)] {
                if on {
                    dui_since.entry(k).or_insert_with(now_ms);
                } else {
                    dui_since.remove(k);
                }
            }
            if root.is_none() {
                root = reg_open(HKEY_CURRENT_USER, BASE, false);
                arm(&root);
            }
            if reg_dirty || last_reg.elapsed() >= Duration::from_secs(10) {
                reg_dirty = false;
                last_reg = Instant::now();
                regc = (
                    in_use("microphone").into_iter().next(),
                    in_use("webcam").into_iter().next(),
                    in_use("graphicsCaptureProgrammatic").into_iter().next().or_else(|| in_use("graphicsCaptureWithoutBorder").into_iter().next()),
                );
            }
            let (mic_r, cam_r, scr_r) = regc.clone();
            let mut mic = mic_r;
            if mic.as_ref().map(|m| !is_call_app(&m.app)).unwrap_or(true) && udp.get("Discord").copied().unwrap_or(0) > 0 {
                mic = Some(Act { app: "Discord".into(), since: *udp_since.get("Discord").unwrap_or(&now_ms()) });
            }
            let cam = cam_r.or_else(|| if dui.cam { Some(Act { app: "Discord".into(), since: *dui_since.get("cam").unwrap_or(&now_ms()) }) } else { None });
            let screen = scr_r.or_else(|| if dui.stream { Some(Act { app: "Discord".into(), since: *dui_since.get("stream").unwrap_or(&now_ms()) }) } else { None });
            let cur = (mic, cam, screen);
            if last.as_ref() != Some(&cur) {
                post(Ev::Priv { mic: cur.0.clone(), cam: cur.1.clone(), screen: cur.2.clone() });
                last = Some(cur);
            }
            // sleep until the registry changes, or 1.5 s for the socket / Discord checks
            if WaitForSingleObject(ev, 1500) == WAIT_OBJECT_0 {
                std::thread::sleep(Duration::from_millis(60)); // let a burst of writes settle
                reg_dirty = true;
            }
            arm(&root);
        }
    });
}
