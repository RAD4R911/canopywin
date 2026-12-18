// ClawdRPC: standalone Claude-only Discord Rich Presence. Big Clawd art, status line, and stats that rotate
// (tokens this week / all time / today, model mix). No window; Claude Code open => shown, closed => cleared.
// Own Discord app: put its Application ID in %APPDATA%\CanopyWin\clawd_rpc_client_id.txt (its name becomes the card title).
#![windows_subsystem = "windows"]
mod cstats;
mod discord;
mod util;

use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::*;

fn art(f: &str) -> String {
    format!("https://raw.githubusercontent.com/totallyrad1/claude-rpc-assets/HEAD/clawd-{f}.gif")
}

fn alive(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code).is_ok() && code == 259;
        let _ = CloseHandle(h);
        ok
    }
}

fn sessions() -> usize {
    let d = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(".claude").join("sessions");
    std::fs::read_dir(d)
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json")?.parse::<u32>().ok()).filter(|p| alive(*p)).count())
        .unwrap_or(0)
}

/// a transcript written to in the last 8 s means Claude is mid-turn
fn working() -> bool {
    fn newest(d: &std::path::Path, best: &mut Option<SystemTime>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                newest(&p, best);
            } else if p.extension().is_some_and(|x| x == "jsonl") {
                if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                    if best.is_none_or(|b| m > b) {
                        *best = Some(m);
                    }
                }
            }
        }
    }
    let d = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(".claude").join("projects");
    let mut best = None;
    newest(&d, &mut best);
    best.and_then(|t| t.elapsed().ok()).is_some_and(|e| e < Duration::from_secs(8))
}

fn main() {
    // one copy only
    unsafe {
        let name = util::wide("Local\\ClawdRPC");
        let _ = CreateMutexW(None, true, windows::core::PCWSTR(name.as_ptr()));
        if windows::Win32::Foundation::GetLastError() == windows::Win32::Foundation::ERROR_ALREADY_EXISTS {
            return;
        }
    }
    let id = std::fs::read_to_string(util::data_dir().join("clawd_rpc_client_id.txt")).unwrap_or_default();
    if !id.trim().is_empty() {
        *discord::CLIENT_OVERRIDE.lock().unwrap() = Some(id.trim().to_string());
    }
    cstats::start();
    discord::start();
    let started = util::now_ms() as u64 / 1000;
    loop {
        let n = sessions();
        let busy = n > 0 && working();
        let (status, img) = if busy { ("Claude is working", art("working-typing")) } else { ("Idle", art("sleeping")) };
        let mut hover = String::from("Claude Code");
        if let Some(s) = cstats::get() {
            hover = format!("Claude Code · {} tokens this week", cstats::fmt(s.week));
        }
        // 15 s pages: status + weekly tokens, model mix, totals (Discord rate-limits presence updates)
        let pages = cstats::pages();
        let phase = (util::now_ms() / 15_000) as usize % (pages.len() + 1);
        let (details, state) = match phase.checked_sub(1).and_then(|i| pages.get(i)) {
            Some((a, b)) => (a.clone(), b.clone()),
            None => (status.to_string(), cstats::lines().into_iter().next().unwrap_or_default()),
        };
        let state = if n > 1 && phase == 0 { format!("{state} · {n} sessions") } else { state };
        discord::update(discord::Presence {
            on: n > 0,
            name: "Claude Code".into(),
            details,
            state,
            start: Some(started),
            elapsed: true,
            big_img: img,
            hover,
            ..Default::default()
        });
        std::thread::sleep(Duration::from_secs(1));
    }
}
