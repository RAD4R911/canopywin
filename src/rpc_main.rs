// Standalone Discord Rich Presence without CanopyWin: big art, live status and stats pages. No window.
// Built four times: ClawdRPC (Claude only), CodexRPC (Codex / ChatGPT only), and both together as
// ClaudeCodexRPC (Claude leads) and CodexClaudeRPC (Codex leads).
// The card clears when the app it shows is closed. Only one runs at a time: starting another one replaces it.
#![windows_subsystem = "windows"]
mod aicard;
mod cstats;
mod discord;
mod src_codex;
#[allow(dead_code)]
mod util;

use aicard::Mode;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;

fn alive(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code).is_ok() && code == 259;
        let _ = CloseHandle(h);
        ok
    }
}

/// (open, busy, waiting for approval) Claude Code sessions, from ~/.claude/sessions/<pid>.json
fn claude() -> (usize, usize, usize) {
    let d = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(".claude").join("sessions");
    let mut r = (0, 0, 0);
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_string_lossy().strip_suffix(".json").and_then(|p| p.parse::<u32>().ok()) else { continue };
        if !alive(pid) {
            continue;
        }
        let v: serde_json::Value = std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // scripts and agents built on the SDK aren't you using Claude Code
        if v["entrypoint"].as_str().is_some_and(|x| x.starts_with("sdk-")) {
            continue;
        }
        r.0 += 1;
        r.1 += (v["status"] == "busy") as usize;
        r.2 += v["waitingFor"].is_string() as usize;
    }
    r
}

/// the account picked in CanopyWin's settings; empty = all
fn account() -> String {
    let v: serde_json::Value = std::fs::read(util::data_dir().join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    v["dc_account"].as_str().unwrap_or("").to_string()
}

/// true once this is the only one running; any other standalone card is told to quit first
fn take_over(quit: HANDLE) -> bool {
    unsafe {
        let name = util::wide("Local\\ClawdRPC"); // CanopyWin looks for this one to leave the card alone
        let Ok(m) = CreateMutexW(None, false, PCWSTR(name.as_ptr())) else { return false };
        let mine = |r: WAIT_EVENT| r == WAIT_OBJECT_0 || r == WAIT_ABANDONED;
        if mine(WaitForSingleObject(m, 0)) {
            return true;
        }
        let _ = SetEvent(quit);
        mine(WaitForSingleObject(m, 8000))
    }
}

fn main() {
    let mode = match env!("CARGO_BIN_NAME") {
        "CodexRPC" => Mode::Codex,
        "ClaudeCodexRPC" => Mode::ClaudeCodex,
        "CodexClaudeRPC" => Mode::CodexClaude,
        _ => Mode::Claude,
    };
    let name = util::wide("Local\\ClawdRPC-quit");
    let Ok(quit) = (unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())) }) else { return };
    if !take_over(quit) {
        util::logm("rpc: another standalone card is running and would not quit");
        return;
    }
    cstats::start();
    src_codex::start();
    discord::start();
    std::thread::sleep(std::time::Duration::from_millis(700)); // first look at Codex, else the card opens on "closed"
    let started = util::now_ms() as u64 / 1000;
    loop {
        let (open, busy, waiting) = if mode == Mode::Codex { (0, 0, 0) } else { claude() };
        let codex = src_codex::current().filter(|_| mode != Mode::Claude);
        let (cl, art) = match (waiting, busy) {
            _ if open == 0 => ("Claude closed".to_string(), "sleeping"),
            (1.., _) => ("Claude needs approval".into(), "notification"),
            (0, 0) => ("Claude idle".into(), "sleeping"),
            (0, 1) => ("Claude is working".into(), "working-typing"),
            (0, n) => (format!("{n} Claudes working"), "working-building"),
        };
        let cx = codex.as_ref().map(|c| aicard::codex_status(c).0).unwrap_or_else(|| "Codex closed".into());
        let (_, stats) = aicard::page(mode, true);
        let ask = codex.is_some_and(|c| c.waiting);
        let (details, state) = stats.filter(|_| !ask).unwrap_or_else(|| match mode {
            Mode::Claude => (cl, aicard::week_line(mode)),
            Mode::Codex => (cx, aicard::week_line(mode)),
            _ => aicard::order(mode, cl, cx),
        });
        let codex_art = ask || mode.codex_first(); // the leader is the big picture
        discord::update(discord::Presence {
            on: open > 0 || codex.is_some(),
            account: account(),
            name: aicard::title(mode).into(),
            details,
            state,
            start: Some(started),
            elapsed: true,
            big_img: if codex_art { aicard::pet(codex) } else { aicard::clawd(art) },
            // combined: the other one sits in the corner
            badge: mode.both().then(|| if codex_art { "Claude Code".into() } else { "Codex".into() }),
            badge_img: if codex_art { "claude_code".into() } else { aicard::pet(codex) },
            hover: aicard::title(mode).into(),
        });
        if unsafe { WaitForSingleObject(quit, 2000) } == WAIT_OBJECT_0 {
            return;
        }
    }
}
