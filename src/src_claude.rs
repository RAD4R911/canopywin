// Claude Code on the island.
//  * Live status: Claude Code keeps one small JSON file per running session in ~/.claude/sessions
//    (pid, name, cwd, "busy"/"idle"). A thread watches that folder - no polling, no config needed.
//  * Details: Claude Code hooks run `CanopyWin.exe --hook`, which reads the hook JSON from stdin,
//    keeps only what the island shows (tool, file/command, permission message, last reply) and hands it
//    to the running CanopyWin through WM_COPYDATA, then exits. It never blocks Claude: always exit code 0.
use crate::model::{post, ClaudeFile, ClaudeHook, Ev};
use crate::util::*;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Console::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const COPY_TAG: usize = 0xC1A0_DE01;

pub fn claude_dir() -> PathBuf {
    if let Ok(d) = std::env::var("CLAUDE_CONFIG_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(".claude")
}

pub fn pid_alive(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        let _ = CloseHandle(h);
        ok
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn scan(dir: &PathBuf) -> Vec<ClaudeFile> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Ok(txt) = std::fs::read_to_string(&p) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&txt) else { continue };
        // background SDK sessions (memory plugins, scripts) are not something you are waiting on
        if s(&v, "entrypoint").starts_with("sdk") {
            continue;
        }
        let pid = v.get("pid").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        if pid == 0 || !pid_alive(pid) {
            continue;
        }
        let status = s(&v, "status");
        out.push(ClaudeFile {
            pid,
            sid: s(&v, "sessionId"),
            name: s(&v, "name"),
            cwd: s(&v, "cwd"),
            busy: status == "busy",
            status,
            status_at: v.get("statusUpdatedAt").and_then(|x| x.as_i64()).unwrap_or(0),
            started: v.get("startedAt").and_then(|x| x.as_i64()).unwrap_or(0),
        });
    }
    out.sort_by(|a, b| a.started.cmp(&b.started));
    out
}

pub fn start() {
    spawn("claude", || unsafe {
        let dir = claude_dir().join("sessions");
        let mut last: Option<Vec<ClaudeFile>> = None;
        loop {
            let w = wide(&dir.to_string_lossy());
            let ch = FindFirstChangeNotificationW(PCWSTR(w.as_ptr()), false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE);
            let Ok(ch) = ch else {
                // Claude Code not installed / never run yet
                if last.as_ref().map(|l| !l.is_empty()).unwrap_or(true) {
                    last = Some(vec![]);
                    post(Ev::ClaudeSessions(vec![]));
                }
                std::thread::sleep(Duration::from_secs(15));
                continue;
            };
            loop {
                let now = scan(&dir);
                if last.as_ref() != Some(&now) {
                    last = Some(now.clone());
                    post(Ev::ClaudeSessions(now));
                }
                // wake on any change; every 4 s anyway so a closed terminal disappears
                let r = WaitForSingleObject(ch, 4000);
                if r == WAIT_OBJECT_0 {
                    std::thread::sleep(Duration::from_millis(120)); // let the writer finish
                    if FindNextChangeNotification(ch).is_err() {
                        break;
                    }
                } else if r != WAIT_TIMEOUT {
                    break;
                }
            }
            let _ = FindCloseChangeNotification(ch);
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

// ---------- hook side (runs in a short-lived CanopyWin.exe --hook process) ----------
fn short(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > n {
        one.chars().take(n).collect::<String>() + "…"
    } else {
        one
    }
}
fn file_name(p: &str) -> String {
    p.rsplit(['\\', '/']).next().unwrap_or(p).to_string()
}
/// "Bash" + {command: "cargo build"} -> "cargo build"
fn tool_detail(tool: &str, inp: &Value) -> String {
    let g = |k: &str| inp.get(k).and_then(|x| x.as_str()).unwrap_or("");
    let d = match tool {
        "Bash" | "PowerShell" => {
            let desc = g("description");
            if desc.is_empty() { g("command").to_string() } else { desc.to_string() }
        }
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => file_name(if g("file_path").is_empty() { g("notebook_path") } else { g("file_path") }),
        "Grep" | "Glob" => g("pattern").to_string(),
        "WebFetch" => g("url").to_string(),
        "WebSearch" => g("query").to_string(),
        "Agent" | "Task" => g("description").to_string(),
        "Skill" => g("skill").to_string(),
        _ => {
            for k in ["description", "file_path", "command", "query", "url", "prompt", "pattern", "path"] {
                if !g(k).is_empty() {
                    return short(g(k), 90);
                }
            }
            String::new()
        }
    };
    short(&d, 90)
}
fn pretty_tool(t: &str) -> String {
    // "mcp__claude-in-chrome__navigate" -> "navigate"
    if let Some(rest) = t.strip_prefix("mcp__") {
        return rest.rsplit("__").next().unwrap_or(rest).replace('_', " ");
    }
    t.to_string()
}
/// the last thing Claude wrote, from the end of the transcript
fn last_reply(path: &str) -> String {
    let Ok(mut f) = std::fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let take = len.min(512 * 1024);
    if f.seek(SeekFrom::Start(len - take)).is_err() {
        return String::new();
    }
    let mut buf = vec![];
    let _ = f.take(take).read_to_end(&mut buf);
    let txt = String::from_utf8_lossy(&buf);
    for line in txt.lines().rev() {
        if !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v.get("type").and_then(|x| x.as_str()) != Some("assistant") {
            continue;
        }
        if let Some(arr) = v.pointer("/message/content").and_then(|c| c.as_array()) {
            if let Some(t) = arr.iter().rev().filter(|b| b.get("type").and_then(|x| x.as_str()) == Some("text")).filter_map(|b| b.get("text").and_then(|x| x.as_str())).find(|t| !t.trim().is_empty()) {
                return plain(t);
            }
        }
    }
    String::new()
}
/// markdown -> one readable line
fn plain(t: &str) -> String {
    let mut out = vec![];
    for l in t.lines() {
        let l = l.trim().trim_start_matches(['#', '>', '-', '*', '|', ' ']).trim();
        if l.is_empty() || l.starts_with("```") || l.chars().all(|c| c == '-' || c == '|' || c == ':' || c == ' ') {
            continue;
        }
        out.push(l.replace("**", "").replace('`', "").replace(" | ", " · "));
        if out.iter().map(|s| s.len()).sum::<usize>() > 260 {
            break;
        }
    }
    short(&out.join(" "), 220)
}

/// `CanopyWin.exe --hook`: forward one Claude Code hook event to the island
pub fn hook_main() {
    let mut inp = String::new();
    let r = std::io::stdin().take(4 * 1024 * 1024).read_to_string(&mut inp);
    if std::env::var("CANOPY_DEBUG").is_ok() {
        logm(&format!("hook stdin {:?} len={} head={:?}", r.as_ref().err(), inp.len(), inp.chars().take(80).collect::<String>()));
    }
    let v: Value = serde_json::from_str(&inp).unwrap_or(Value::Null);
    let ev = s(&v, "hook_event_name");
    let tool = s(&v, "tool_name");
    let mut h = ClaudeHook { sid: s(&v, "session_id"), ev: ev.clone(), tool: pretty_tool(&tool), cwd: s(&v, "cwd"), pid: 0, ..Default::default() };
    match ev.as_str() {
        "PreToolUse" | "PostToolUse" => h.detail = tool_detail(&tool, v.get("tool_input").unwrap_or(&Value::Null)),
        "Notification" => {
            h.msg = short(&s(&v, "message"), 160);
            h.detail = s(&v, "notification_type");
        }
        "UserPromptSubmit" => h.msg = short(&s(&v, "prompt"), 160),
        "Stop" => {
            let m = s(&v, "last_assistant_message");
            h.msg = if m.is_empty() { last_reply(&s(&v, "transcript_path")) } else { plain(&m) };
        }
        _ => {}
    }
    // the claude process is our parent's parent (claude -> shell -> us); the island uses it to find the terminal
    h.pid = claude_ancestor();
    let Ok(j) = serde_json::to_vec(&h) else { return };
    unsafe {
        let cls = wide("CanopyMain");
        let win = match FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) {
            Ok(w) => w,
            Err(e) => {
                if std::env::var("CANOPY_DEBUG").is_ok() {
                    logm(&format!("hook {}: no CanopyMain ({e:?})", h.ev));
                }
                return;
            }
        };
        let cd = COPYDATASTRUCT { dwData: COPY_TAG, cbData: j.len() as u32, lpData: j.as_ptr() as *mut _ };
        let mut res = 0usize;
        let r = SendMessageTimeoutW(win, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG | SMTO_BLOCK, 800, Some(&mut res));
        if std::env::var("CANOPY_DEBUG").is_ok() {
            logm(&format!("hook {} -> {:?} r={} res={} err={:?}", h.ev, win, r.0, res, GetLastError()));
        }
    }
}

fn parents() -> std::collections::HashMap<u32, (u32, String)> {
    let mut m = std::collections::HashMap::new();
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            if Process32FirstW(snap, &mut e).is_ok() {
                loop {
                    m.insert(e.th32ProcessID, (e.th32ParentProcessID, from_wide(&e.szExeFile).to_lowercase()));
                    if Process32NextW(snap, &mut e).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }
    m
}
fn claude_ancestor() -> u32 {
    let m = parents();
    let mut p = std::process::id();
    for _ in 0..8 {
        let Some((pp, _)) = m.get(&p) else { break };
        p = *pp;
        if m.get(&p).map(|(_, n)| n.starts_with("claude")).unwrap_or(false) {
            return p;
        }
    }
    0
}

// ---------- bringing the terminal back ----------
fn top_window_of(pids: &[u32]) -> Option<HWND> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut (Vec<u32>, Vec<(usize, HWND)>));
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if let Some(i) = v.0.iter().position(|p| *p == pid) {
            if IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 && GetWindow(h, GW_OWNER).map(|o| o.0.is_null()).unwrap_or(true) {
                v.1.push((i, h));
            }
        }
        TRUE
    }
    let mut st: (Vec<u32>, Vec<(usize, HWND)>) = (pids.to_vec(), vec![]);
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut st as *mut _ as isize));
    }
    // closest ancestor wins (the terminal hosting this exact session)
    st.1.sort_by_key(|(i, _)| *i);
    st.1.first().map(|(_, h)| *h)
}

/// the window that shows this Claude session: Windows Terminal / VS Code / a classic console
pub fn terminal_window(pid: u32) -> Option<HWND> {
    // ask the session's console: a classic console window, or (Windows Terminal, VS Code) a hidden
    // pseudo-console window whose owner is the real terminal window
    unsafe {
        if AttachConsole(pid).is_ok() {
            let h = GetConsoleWindow();
            let _ = FreeConsole();
            if !h.0.is_null() {
                let owner = GetAncestor(h, GA_ROOTOWNER);
                for w in [owner, h] {
                    if !w.0.is_null() && IsWindowVisible(w).as_bool() && GetWindowTextLengthW(w) > 0 {
                        return Some(w);
                    }
                }
            }
        }
    }
    let m = parents();
    let mut chain = vec![pid];
    let mut p = pid;
    for _ in 0..10 {
        match m.get(&p) {
            Some((pp, _)) if *pp != 0 && !chain.contains(pp) => {
                chain.push(*pp);
                p = *pp;
            }
            _ => break,
        }
    }
    if let Some(h) = top_window_of(&chain) {
        return Some(h);
    }
    None
}

pub fn is_foreground(pid: u32) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        !fg.0.is_null() && terminal_window(pid).map(|h| h == fg).unwrap_or(false)
    }
}

pub fn focus(pid: u32) {
    if pid == 0 {
        return;
    }
    let Some(h) = terminal_window(pid) else { return };
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
        if GetForegroundWindow() == h {
            return;
        }
        // our window never takes focus, so Windows may refuse; a no-op Alt press lets it hand over
        let mut inp = [INPUT::default(), INPUT::default()];
        inp[0].r#type = INPUT_KEYBOARD;
        inp[0].Anonymous.ki = KEYBDINPUT { wVk: VK_MENU, ..Default::default() };
        inp[1].r#type = INPUT_KEYBOARD;
        inp[1].Anonymous.ki = KEYBDINPUT { wVk: VK_MENU, dwFlags: KEYEVENTF_KEYUP, ..Default::default() };
        SendInput(&inp, std::mem::size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(h);
    }
}

// ---------- the conversation, for the island's chat view ----------
use crate::model::ChatMsg;
use std::sync::{Condvar, Mutex};

static WATCH: Mutex<Option<(String, String)>> = Mutex::new(None); // (session id, cwd)
static WAKE: Condvar = Condvar::new();

/// show this session's conversation (None = stop reading)
pub fn watch(t: Option<(String, String)>) {
    if let Ok(mut w) = WATCH.lock() {
        if *w != t {
            *w = t;
            WAKE.notify_all();
        }
    }
}

fn transcript(sid: &str, cwd: &str) -> Option<PathBuf> {
    let projects = claude_dir().join("projects");
    let enc: String = cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let p = projects.join(&enc).join(format!("{sid}.jsonl"));
    if p.exists() {
        return Some(p);
    }
    std::fs::read_dir(&projects).ok()?.flatten().map(|d| d.path().join(format!("{sid}.jsonl"))).find(|p| p.exists())
}

/// keeps line breaks, drops markdown noise
fn tidy(t: &str, max: usize) -> String {
    let mut out: Vec<String> = vec![];
    let mut in_code = false;
    for l in t.lines() {
        let tl = l.trim();
        if tl.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if tl.is_empty() || (!in_code && tl.chars().all(|c| c == '-' || c == '|' || c == ':' || c == ' ')) {
            continue;
        }
        let tl = if in_code { tl.to_string() } else { tl.trim_start_matches('#').trim().trim_start_matches("> ").replace("**", "").replace('`', "") };
        let tl = if tl.starts_with('|') { tl.trim_matches('|').split('|').map(|x| x.trim()).collect::<Vec<_>>().join(" · ") } else { tl };
        out.push(tl);
    }
    let s = out.join("\n");
    if s.chars().count() > max {
        s.chars().take(max).collect::<String>() + "…"
    } else {
        s
    }
}

fn read_chat(path: &PathBuf) -> (Vec<ChatMsg>, String) {
    let Ok(mut f) = std::fs::File::open(path) else { return (vec![], String::new()) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let take = len.min(2 * 1024 * 1024);
    if f.seek(SeekFrom::Start(len - take)).is_err() {
        return (vec![], String::new());
    }
    let mut title = String::new();
    let mut buf = vec![];
    let _ = f.take(take).read_to_end(&mut buf);
    let txt = String::from_utf8_lossy(&buf);
    let mut out: Vec<ChatMsg> = vec![];
    let mut push_tool = |out: &mut Vec<ChatMsg>, label: String| {
        if let Some(last) = out.last_mut() {
            if last.kind == 2 {
                last.n += 1;
                last.text = label;
                return;
            }
        }
        out.push(ChatMsg { kind: 2, text: label, n: 1 });
    };
    for (i, line) in txt.lines().enumerate() {
        if i == 0 && take < len {
            continue; // cut in the middle
        }
        // the session's title: the terminal shows it, so sending can check it has the right tab
        if line.contains("\"type\":\"custom-title\"") || line.contains("\"type\":\"ai-title\"") {
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                let t = s(&v, "customTitle");
                let t = if t.is_empty() { s(&v, "aiTitle") } else { t };
                if !t.is_empty() {
                    title = t;
                }
            }
            continue;
        }
        if !(line.contains("\"type\":\"user\"") || line.contains("\"type\":\"assistant\"")) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v.get("isSidechain").and_then(|x| x.as_bool()) == Some(true) || v.get("isMeta").and_then(|x| x.as_bool()) == Some(true) || v.get("isCompactSummary").and_then(|x| x.as_bool()) == Some(true) {
            continue;
        }
        let ty = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
        let content = v.pointer("/message/content");
        match ty {
            "user" => {
                let text = match content {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Array(a)) => a.iter().filter(|b| b.get("type").and_then(|x| x.as_str()) == Some("text")).filter_map(|b| b.get("text").and_then(|x| x.as_str())).collect::<Vec<_>>().join("\n"),
                    _ => String::new(),
                };
                let t = text.trim();
                // slash commands, hook output, reminders: not something you typed
                if t.is_empty() || t.starts_with('<') || t.starts_with("Caveat:") || t.starts_with("This session is being continued") {
                    continue;
                }
                out.push(ChatMsg { kind: 0, text: tidy(t, 500), n: 1 });
            }
            "assistant" => {
                let Some(arr) = content.and_then(|c| c.as_array()) else { continue };
                for b in arr {
                    match b.get("type").and_then(|x| x.as_str()) {
                        Some("text") => {
                            let t = b.get("text").and_then(|x| x.as_str()).unwrap_or("").trim();
                            if !t.is_empty() {
                                out.push(ChatMsg { kind: 1, text: tidy(t, 900), n: 1 });
                            }
                        }
                        Some("tool_use") => {
                            let name = b.get("name").and_then(|x| x.as_str()).unwrap_or("");
                            let d = tool_detail(name, b.get("input").unwrap_or(&Value::Null));
                            let n = pretty_tool(name);
                            push_tool(&mut out, if d.is_empty() { n } else { format!("{n} · {d}") });
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let skip = out.len().saturating_sub(40);
    out.drain(..skip);
    (out, title)
}

pub fn start_chat() {
    spawn("claude-chat", || {
        let mut cur: Option<(String, String)> = None;
        let mut path: Option<PathBuf> = None;
        let mut stamp = (0u64, None::<std::time::SystemTime>);
        loop {
            let target = {
                let g = WATCH.lock().unwrap_or_else(|e| e.into_inner());
                let g = if g.is_none() { WAKE.wait_timeout(g, Duration::from_secs(30)).map(|r| r.0).unwrap_or_else(|e| e.into_inner().0) } else { g };
                g.clone()
            };
            let Some((sid, cwd)) = target else {
                cur = None;
                continue;
            };
            if cur.as_ref() != Some(&(sid.clone(), cwd.clone())) {
                cur = Some((sid.clone(), cwd.clone()));
                path = transcript(&sid, &cwd);
                stamp = (u64::MAX, None);
            }
            if path.is_none() {
                path = transcript(&sid, &cwd);
            }
            if let Some(p) = &path {
                let m = std::fs::metadata(p).ok();
                let st = (m.as_ref().map(|m| m.len()).unwrap_or(0), m.and_then(|m| m.modified().ok()));
                if st != stamp {
                    stamp = st;
                    let (msgs, title) = read_chat(p);
                    post(Ev::ClaudeChat(sid.clone(), msgs, title));
                }
            } else if stamp.0 == u64::MAX {
                stamp = (0, None);
                post(Ev::ClaudeChat(sid.clone(), vec![], String::new()));
            }
            let g = WATCH.lock().unwrap_or_else(|e| e.into_inner());
            let _ = WAKE.wait_timeout(g, Duration::from_millis(700));
        }
    });
}

/// `CanopyWin.exe --chat-dump <session id> <cwd>`: write what the chat view would show (for testing)
pub fn chat_dump(sid: &str, cwd: &str) {
    let out = match transcript(sid, cwd) {
        Some(p) => read_chat(&p).0.iter().map(|m| format!("[{}{}] {}", m.kind, if m.n > 1 { format!(" x{}", m.n) } else { String::new() }, m.text.replace('\n', " / "))).collect::<Vec<_>>().join("\n"),
        None => "no transcript".into(),
    };
    let _ = std::fs::write(temp_dir().join("canopy-chat-dump.txt"), out);
}
