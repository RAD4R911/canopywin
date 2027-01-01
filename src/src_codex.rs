// Codex / ChatGPT: is it open, and is Codex mid-turn. The desktop app (ChatGPT.exe) and the CLI both run codex.exe and
// log each thread to ~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl. ChatGPT chats leave no log, so those only show as "open".
use crate::cstats::{codex_dir, walk};
use crate::util::*;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Codex {
    pub waiting: bool,
    pub working: usize, // threads mid-turn
    pub app: bool,      // the ChatGPT desktop app is open (else only the CLI)
}

static CUR: Mutex<Option<Codex>> = Mutex::new(None);

/// None when neither the app nor the CLI is running
pub fn current() -> Option<Codex> {
    *CUR.lock().unwrap()
}

/// the last turn marker decides; `whole` = `log` is the complete file, not just its tail
fn mid_turn(log: &str, whole: bool) -> bool {
    let last = |names: &[&str]| names.iter().filter_map(|n| log.rfind(&format!("\"type\":\"{n}\""))).max();
    match (last(&["task_started", "turn_started"]), last(&["task_complete", "turn_complete", "turn_aborted"])) {
        (None, None) => !whole, // the turn began before the tail
        (start, end) => start > end,
    }
}

pub fn file_mid_turn(p: &Path) -> bool {
    const TAIL: u64 = 256 * 1024;
    let Ok(mut f) = std::fs::File::open(p) else { return false };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut b = vec![];
    if f.seek(SeekFrom::Start(len.saturating_sub(TAIL))).is_err() || f.read_to_end(&mut b).is_err() {
        return false;
    }
    mid_turn(&String::from_utf8_lossy(&b), len <= TAIL)
}

/// (ChatGPT.exe running, codex.exe running)
fn running() -> (bool, bool) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut r = (false, false);
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return r };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = from_wide(&e.szExeFile);
            r.0 |= n.eq_ignore_ascii_case("ChatGPT.exe");
            r.1 |= n.eq_ignore_ascii_case("codex.exe");
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    r
}

fn pending() -> bool {
    std::fs::read_dir(data_dir().join("pending-codex")).into_iter().flatten().flatten().any(|e| {
        e.path().extension().is_some_and(|x| x=="pending") &&
        e.metadata().ok().and_then(|m|m.modified().ok()?.elapsed().ok()).is_some_and(|t|t.as_secs()<3600)
    })
}

pub fn start() {
    spawn("codex", || loop {
        let (app, cli) = running();
        let next = (app || cli).then(|| {
            let mut files = vec![];
            walk(&codex_dir().join("sessions"), &mut files);
            // a turn that went silent for 10 minutes was cut off
            let recent = |p: &Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|a| a < Duration::from_secs(600));
            Codex { waiting: pending(), working: files.iter().filter(|p| recent(p) && file_mid_turn(p)).count(), app }
        });
        let mut cur = CUR.lock().unwrap();
        if *cur != next {
            logm(&format!("codex: {next:?}"));
            *cur = next;
        }
        drop(cur);
        std::thread::sleep(Duration::from_secs(3));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turns() {
        let (s, e) = (r#"{"payload":{"type":"task_started"}}"#, r#"{"payload":{"type":"task_complete"}}"#);
        assert!(mid_turn(s, true));
        assert!(!mid_turn(&format!("{s}\n{e}"), true));
        assert!(mid_turn(&format!("{s}\n{e}\n{s}"), true));
        assert!(!mid_turn(r#"{"type":"session_meta"}"#, true));
        assert!(mid_turn(r#"{"payload":{"type":"agent_message"}}"#, false));
    }
}
