// New Windows toast notifications. Official listener when Windows allows it, otherwise new <toast> XML
// appearing in the notification database (same two modes as notif.ps1, minus PowerShell).
use crate::model::{post, Ev};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::time::Duration;

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(j) = rest.find(';') else { break };
        let ent = &rest[1..j];
        let rep = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match rep {
            Some(c) if j < 12 => {
                out.push(c);
                rest = &rest[j + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn texts(xml: &str) -> Vec<String> {
    let mut v = vec![];
    let mut rest = xml;
    while let Some(i) = rest.find("<text") {
        rest = &rest[i + 5..];
        let Some(gt) = rest.find('>') else { break };
        if rest[..gt].ends_with('/') {
            rest = &rest[gt + 1..];
            continue;
        }
        rest = &rest[gt + 1..];
        let Some(end) = rest.find("</text>") else { break };
        let t = unescape(rest[..end].trim());
        if !t.is_empty() {
            v.push(t);
        }
        rest = &rest[end + 7..];
    }
    v
}

fn listener() -> bool {
    use windows::UI::Notifications::Management::*;
    use windows::UI::Notifications::*;
    let Ok(l) = UserNotificationListener::Current() else { return false };
    let ok = l.RequestAccessAsync().and_then(|o| o.get()).map(|a| a == UserNotificationListenerAccessStatus::Allowed).unwrap_or(false);
    if !ok {
        return false;
    }
    crate::util::logm("notifications: listener mode");
    let mut seen: HashSet<u32> = HashSet::new();
    let mut first = true;
    loop {
        if let Ok(items) = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|o| o.get()) {
            for n in items {
                let Ok(id) = n.Id() else { continue };
                if !seen.insert(id) || first {
                    continue;
                }
                let app = n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|h| h.to_string()).unwrap_or_default();
                let mut t: Vec<String> = vec![];
                if let Ok(b) = n.Notification().and_then(|x| x.Visual()).and_then(|v| v.GetBinding(&KnownNotificationBindings::ToastGeneric()?)) {
                    if let Ok(els) = b.GetTextElements() {
                        for e in els {
                            if let Ok(s) = e.Text() {
                                t.push(s.to_string());
                            }
                        }
                    }
                }
                if !t.is_empty() {
                    post(Ev::Notif { app, title: t[0].clone(), body: t[1..].join(" ") });
                }
            }
            first = false;
        }
        std::thread::sleep(Duration::from_millis(900));
    }
}

fn scan() {
    let dir = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Notifications");
    crate::util::logm("notifications: database mode");
    let mut seen: HashSet<u64> = HashSet::new();
    let mut stamp = String::new();
    let mut first = true;
    loop {
        let files: Vec<_> = ["wpndatabase.db-wal", "wpndatabase.db"].iter().map(|f| dir.join(f)).filter(|p| p.exists()).collect();
        let cur: String = files
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok().map(|m| format!("{}:{:?}", m.len(), m.modified().ok())))
            .collect::<Vec<_>>()
            .join("|");
        if cur != stamp {
            stamp = cur;
            for p in &files {
                // the file is open in Windows' notification service, so share everything
                use std::os::windows::fs::OpenOptionsExt;
                let Ok(mut fh) = std::fs::OpenOptions::new().read(true).share_mode(7).open(p) else { continue };
                let mut bytes = vec![];
                use std::io::Read;
                if fh.read_to_end(&mut bytes).is_err() {
                    continue;
                }
                let txt = String::from_utf8_lossy(&bytes);
                let mut rest: &str = &txt;
                while let Some(i) = rest.find("<toast") {
                    rest = &rest[i..];
                    let lim = rest.char_indices().nth(7000).map(|(b, _)| b).unwrap_or(rest.len());
                    let Some(end) = rest[..lim].find("</toast>") else {
                        rest = &rest[6..];
                        continue;
                    };
                    let xml = &rest[..end + 8];
                    rest = &rest[end + 8..];
                    let mut hs = DefaultHasher::new();
                    xml.hash(&mut hs);
                    if !seen.insert(hs.finish()) || first {
                        continue;
                    }
                    let t = texts(xml);
                    if !t.is_empty() {
                        post(Ev::Notif { app: String::new(), title: t[0].clone(), body: t[1..].join(" ") });
                    }
                }
            }
            first = false;
        }
        std::thread::sleep(Duration::from_millis(1200));
    }
}

pub fn start() {
    crate::util::spawn("notif", || {
        if !listener() {
            scan();
        }
    });
}
