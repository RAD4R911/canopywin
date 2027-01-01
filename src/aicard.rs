// The AI part of the Discord card: titles, pictures and the stats pages for Claude, Codex or both.
// Shared by CanopyWin and the standalone ClawdRPC / CodexRPC / ClaudeCodexRPC.
use crate::cstats::{self, Src, Stats};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Claude,
    Codex,
    ClaudeCodex, // both, Claude first
    CodexClaude, // both, Codex first
}
impl Mode {
    pub fn both(self) -> bool {
        matches!(self, Mode::ClaudeCodex | Mode::CodexClaude)
    }
    pub fn codex_first(self) -> bool {
        matches!(self, Mode::Codex | Mode::CodexClaude)
    }
}

/// puts Claude's and Codex's text in the order the mode wants
pub fn order<T>(m: Mode, claude: T, codex: T) -> (T, T) {
    if m.codex_first() { (codex, claude) } else { (claude, codex) }
}


/// Clawd GIFs from totallyrad1's public claude-rpc-assets repo
pub fn clawd(f: &str) -> String {
    format!("https://raw.githubusercontent.com/totallyrad1/claude-rpc-assets/HEAD/clawd-{f}.gif")
}

pub fn title(m: Mode) -> &'static str {
    match m {
        Mode::Claude => "Claude Code",
        Mode::Codex => "Codex",
        Mode::ClaudeCodex => "Claude Code + Codex",
        Mode::CodexClaude => "Codex + Claude Code",
    }
}

/// what Codex is doing: (long, short)
pub fn codex_status(c: &crate::src_codex::Codex) -> (String, String) {
    if c.waiting { return ("Codex needs approval".into(), "Codex needs approval".into()); }
    match c.working {
        0 if c.app => ("ChatGPT & Codex open".into(), "Codex open".into()),
        0 => ("Coding with Codex".into(), "Codex open".into()),
        1 => ("Codex is working".into(), "Codex working".into()),
        n => (format!("{n} Codex threads working"), format!("{n} Codex working")),
    }
}

fn week(s: &Stats) -> String {
    format!("{} tokens this week", cstats::fmt(s.week))
}

fn pages_for(claude: Option<Stats>, codex: Option<Stats>, m: Mode) -> Vec<(String, String)> {
    let one = |s: Stats| {
        vec![
            (format!("{} tokens all time", cstats::fmt(s.all)), format!("{} this week · {} today", cstats::fmt(s.week), cstats::fmt(s.today))),
            (format!("All time: {}", cstats::models_text(&s.models_all)), if s.week > 0 { format!("This week: {}", cstats::models_text(&s.models)) } else { "Nothing yet this week".into() }),
            cstats::totals(&s),
        ]
    };
    // nothing to brag about until there's some usage
    let used = |s: Option<Stats>| s.filter(|s| s.all > 0);
    match (m, used(claude), used(codex)) {
        (Mode::Claude, Some(s), _) | (Mode::Codex, _, Some(s)) => one(s),
        (_, Some(a), Some(b)) => vec![
            order(m, format!("Claude: {}", week(&a)), format!("Codex: {}", week(&b))),
            order(m, format!("Claude: {}", cstats::models_text(&a.models_all)), format!("Codex: {}", cstats::models_text(&b.models_all))),
            cstats::totals(&cstats::merged(&a, &b)),
        ],
        // only one of them has been used so far: its own pages, labelled
        (m, Some(s), None) if m.both() => one(s).into_iter().map(|(a, b)| (format!("Claude · {a}"), b)).collect(),
        (m, None, Some(s)) if m.both() => one(s).into_iter().map(|(a, b)| (format!("Codex · {a}"), b)).collect(),
        _ => vec![],
    }
}

/// The card turns a page every 15 s (Discord rate-limits updates). Page 0 is the live status, which the caller writes;
/// the rest are stats. Returns the page number and, past page 0, its two lines.
pub fn page(m: Mode, stats: bool) -> (usize, Option<(String, String)>) {
    let pages = if stats { pages_for(cstats::get(Src::Claude), cstats::get(Src::Codex), m) } else { vec![] };
    let turn = (crate::util::now_ms() / 15_000) as usize;
    let i = turn % (pages.len() + 1);
    (turn, i.checked_sub(1).map(|i| pages[i].clone()))
}

/// does this turn show Codex's picture? Combined on CanopyWin's card the two take turns, the first one starting.
pub fn codex_art(m: Mode, turn: usize) -> bool {
    m.codex_first() != (m.both() && turn % 2 == 1)
}

/// the second line of the status page
pub fn week_line(m: Mode) -> String {
    let (a, b) = (cstats::get(Src::Claude).unwrap_or_default(), cstats::get(Src::Codex).unwrap_or_default());
    let s = match m {
        Mode::Claude => a,
        Mode::Codex => b,
        _ => cstats::merged(&a, &b),
    };
    if s.week > 0 { week(&s) } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn st(model: &str, t: u64) -> Stats {
        Stats { week: t, today: t, all: t, models: [(model.to_string(), t)].into(), models_all: [(model.to_string(), t)].into(), prompts_all: 2, prompts_week: 1, agents_all: 1, active_week: 60 }
    }
    #[test]
    fn pet_follows_thread_count() {
        for (count, pose) in [(0, "sleeping"), (1, "working-typing"), (2, "working-building"), (9, "working-building")] {
            assert!(codex_pet(count).ends_with(&format!("/codex-{pose}.gif")));
        }
    }
    #[test]
    fn pages() {
        let (a, b) = (st("Opus 5.5", 3_000_000), st("GPT-6.3 Astra", 1_000_000));
        let p = pages_for(Some(a.clone()), Some(b.clone()), Mode::ClaudeCodex);
        let q = pages_for(Some(a.clone()), Some(b.clone()), Mode::CodexClaude);
        assert_eq!((&q[0].0, &q[0].1), (&p[0].1, &p[0].0));
        assert_eq!(q[2], p[2]);
        assert_eq!([Mode::Claude, Mode::Codex, Mode::ClaudeCodex, Mode::CodexClaude].map(|m| (codex_art(m, 0), codex_art(m, 1))), [(false, false), (true, true), (false, true), (true, false)]);
        assert_eq!(p[0], ("Claude: 3.0M tokens this week".into(), "Codex: 1.0M tokens this week".into()));
        assert_eq!(p[1].1, "Codex: GPT-6.3 Astra 100%");
        assert_eq!(p[2], ("All time: 4.0M tokens · 4 prompts · 2 agents".into(), "This week: 2 prompts · 0h 2m active".into()));
        assert_eq!(pages_for(Some(a.clone()), Some(b), Mode::Codex)[0].0, "1.0M tokens all time");
        assert!(pages_for(Some(a.clone()), Some(Stats::default()), Mode::Codex).is_empty());
        assert_eq!(pages_for(Some(a), Some(Stats::default()), Mode::ClaudeCodex)[0].0, "Claude · 3.0M tokens all time");
    }
}

/// Use the same thread count as the status text, including on stats pages.
pub fn pet(c: Option<crate::src_codex::Codex>) -> String {
    if c.is_some_and(|c| c.waiting) {return "https://raw.githubusercontent.com/RAD4R911/canopywin/5fb7906f2c75172476c3fa12aed5a445da018fc4/codex-notification.gif".into();}
    codex_pet(c.map_or(0, |c| c.working))
}
fn codex_pet(working: usize) -> String {
    let pose = match working {
        0 => "sleeping",
        1 => "working-typing",
        _ => "working-building",
    };
    format!("https://raw.githubusercontent.com/RAD4R911/canopywin/a0ede6a765104f543c0b0307ae893259a76742b5/codex-{pose}.gif")
}
