// DeepSeek Harness (dsh): is it open, is it working, and on which model. Used by the Discord presence.
// dsh keeps each session as ~/.dsh/sessions/<workspace>/<session>/session.v4.jsonl.zstd; the newest one is the
// live session, and its records name the provider/model of every turn.
use crate::util::*;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Idle,
    Thinking,
    Tool(String), // running this tool
    Approval,     // waiting for you to allow something
    Compacting,
    Retrying,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Dsh {
    pub state: State,
    pub model: String, // display name, "" if unknown
    pub title: String, // the session's title, "" if it has none yet
}

/// what the agent is doing: the last meaningful record of the log decides
fn state(log: &str) -> State {
    for line in log.lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let ty = v["type"].as_str().unwrap_or("");
        return match ty {
            "turn/end" => State::Idle,
            "approval/asked" => State::Approval,
            "tool/call" => State::Tool(v["data"]["name"].as_str().unwrap_or("a tool").to_string()),
            "compaction/start" => State::Compacting,
            "llm/retry-started" | "llm/retry" => State::Retrying,
            "turn/start" | "user/message" | "step/start" | "step/end" | "assistant/attempt" | "assistant/message" | "tool/result"
            | "approval/decided" | "compaction/end" => State::Thinking,
            _ => continue, // jobs, headers, todos... say nothing about the state
        };
    }
    State::Idle
}

/// the newest real title (dsh's fallback title is just the start of the prompt)
fn title(log: &str) -> String {
    log.lines()
        .rev()
        .filter(|l| l.contains("\"session/title\""))
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["data"]["source"]["kind"].as_str() != Some("fallback"))
        .and_then(|v| v["data"]["title"].as_str().map(|s| s.trim().to_string()))
        .unwrap_or_default()
}

static CUR: Mutex<Option<Dsh>> = Mutex::new(None);

pub fn current() -> Option<Dsh> {
    CUR.lock().unwrap().clone()
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(".dsh")
}

/// newest session log and when it last changed
fn newest_session(dir: &Path) -> Option<(PathBuf, SystemTime)> {
    let mut best: Option<(PathBuf, SystemTime)> = None;
    for ws in std::fs::read_dir(dir).ok()?.flatten() {
        for s in std::fs::read_dir(ws.path()).into_iter().flatten().flatten() {
            let f = s.path().join("session.v4.jsonl.zstd");
            if let Ok(t) = std::fs::metadata(&f).and_then(|m| m.modified()) {
                if best.as_ref().map(|b| t > b.1).unwrap_or(true) {
                    best = Some((f, t));
                }
            }
        }
    }
    best
}

/// the file can hold several zstd frames back to back (one per save); a torn last frame is skipped
fn decode(bytes: &[u8]) -> String {
    use std::io::Read;
    let mut rest = bytes;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let Ok(mut d) = ruzstd::decoding::StreamingDecoder::new(&mut rest) else { break };
        if d.read_to_end(&mut out).is_err() {
            break;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// the model of the last turn: the last "model":"..." in the log
fn last_model(log: &str) -> Option<String> {
    let i = log.rfind("\"model\":\"")? + 9;
    let end = log[i..].find('"')? + i;
    Some(log[i..end].to_string())
}

/// a readable name: the one the user gave it in the desktop config, else tidied from the id
pub fn pretty(id: &str, cfg: &str) -> String {
    let key = format!("- id: {id}");
    if let Some(i) = cfg.find(&key) {
        if let Some(line) = cfg[i + key.len()..].lines().skip(1).take(2).find_map(|l| l.trim().strip_prefix("name:")) {
            return line.trim().trim_matches('"').to_string();
        }
    }
    let base = id.rsplit('/').next().unwrap_or(id).split(':').next().unwrap_or(id);
    base.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| if w.eq_ignore_ascii_case("deepseek") { "DeepSeek".to_string() } else { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() })
        .collect::<Vec<_>>()
        .join(" ")
}

fn app_running() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                if from_wide(&e.szExeFile).eq_ignore_ascii_case("DeepSeek Harness.exe") {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        found
    }
}

pub fn start() {
    spawn("dsh", || {
        let mut seen: Option<(PathBuf, SystemTime)> = None;
        let mut info = (State::Idle, String::new(), String::new());
        loop {
            let dir = home();
            let next = newest_session(&dir.join("sessions")).and_then(|(f, t)| {
                let age = t.elapsed().unwrap_or(Duration::MAX);
                // shortcut: the CLI (`dsh`) is only seen through its session log, not its process
                if !app_running() && age > Duration::from_secs(120) {
                    return None;
                }
                if seen.as_ref() != Some(&(f.clone(), t)) {
                    let log = std::fs::read(&f).map(|b| decode(&b)).unwrap_or_default();
                    let cfg = std::fs::read_to_string(dir.join("profiles/desktop/cordis.patch.yml")).unwrap_or_default();
                    info = (state(&log), last_model(&log).map(|m| pretty(&m, &cfg)).unwrap_or_default(), title(&log));
                    seen = Some((f, t));
                }
                // a turn that went silent for 10 minutes was cut off (app closed mid-turn)
                let st = if age > Duration::from_secs(600) { State::Idle } else { info.0.clone() };
                Some(Dsh { state: st, model: info.1.clone(), title: info.2.clone() })
            });
            let mut cur = CUR.lock().unwrap();
            if *cur != next {
                logm(&format!("dsh: {next:?}"));
                *cur = next;
            }
            drop(cur);
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        let cfg = "          - id: nvidia/nemotron-3-ultra-550b-a55b\n            name: Nemotron 3 Ultra (NVIDIA)\n";
        assert_eq!(pretty("nvidia/nemotron-3-ultra-550b-a55b", cfg), "Nemotron 3 Ultra (NVIDIA)");
        assert_eq!(pretty("deepseek-flash", ""), "DeepSeek Flash");
        assert_eq!(pretty("openrouter/foo-bar:free", ""), "Foo Bar");
        assert_eq!(last_model(r#"{"model":"a"}{"model":"b"}"#).as_deref(), Some("b"));
        let log = "{\"type\":\"turn/start\"}\n{\"type\":\"tool/call\",\"data\":{\"name\":\"pwsh\"}}\n{\"type\":\"job/registered\"}\n";
        assert_eq!(state(log), State::Tool("pwsh".into()));
        assert_eq!(state(&format!("{log}{{\"type\":\"approval/asked\"}}\n")), State::Approval);
        assert_eq!(state(&format!("{log}{{\"type\":\"tool/result\"}}\n{{\"type\":\"turn/end\"}}")), State::Idle);
        let t = "{\"type\":\"session/title\",\"data\":{\"title\":\"Fix the agent\",\"source\":{\"kind\":\"llm\"}}}\n{\"type\":\"session/title\",\"data\":{\"title\":\"<junk\",\"source\":{\"kind\":\"fallback\"}}}";
        assert_eq!(title(t), "Fix the agent");
    }
}
