use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub lang: String,
    pub hide_osd: bool,
    pub hide_fs: bool,
    pub clip_alert: bool,
    pub pin_open: bool,
    pub wheel_volume: bool,
    pub widget_open: bool,
    pub widget_pos: Option<(i32, i32)>,
    pub migrated: bool,
    pub checkins: bool,
    pub discord: bool,
    pub stealth: bool,
    pub flick: bool,
    pub knock: bool,
    pub idle_secs: u32,
    pub peek_secs: u32,
    pub flick_sens: u32,
    pub viz: bool,
    pub song_pop: bool,
    pub notifs: bool,
    pub bt_pops: bool,
    pub net_pops: bool,
    pub dl_pops: bool,
    pub kb_pops: bool,
    pub dev_pops: bool,
    pub call_pop: bool,
    pub calls: bool,
    pub share: bool,
    pub cam: bool,
    pub mic_item: bool,
    pub dc_account: String, // Discord user id, empty = every account
    pub dc_game: bool,
    pub dc_song: bool,
    pub dc_claude: bool,
    pub dc_codex: bool,
    pub dc_codex_first: bool,
    pub dc_dsh: bool,
    pub dc_clawd: bool,
    pub dc_stats: bool,
    pub dc_title: bool,
    pub dc_timer: bool,
    pub dc_idle: bool,
    pub checkin_mins: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { lang: "auto".into(), hide_osd: true, hide_fs: true, clip_alert: true, pin_open: false, wheel_volume: true, widget_open: false, widget_pos: None, migrated: false, checkins: true, discord: true, stealth: false, flick: true, knock: true, idle_secs: 10, peek_secs: 10, flick_sens: 1, viz: true, song_pop: true, notifs: true, bt_pops: true, net_pops: true, dl_pops: true, kb_pops: true, dev_pops: true, call_pop: true, calls: true, share: true, cam: true, mic_item: true, dc_account: String::new(), dc_game: true, dc_song: true, dc_claude: true, dc_codex: true, dc_codex_first: false, dc_dsh: true, dc_clawd: true, dc_stats: true, dc_title: false, dc_timer: true, dc_idle: true, checkin_mins: 20 }
    }
}
fn file() -> std::path::PathBuf {
    crate::util::data_dir().join("settings.json")
}
pub fn load() -> Settings {
    std::fs::read_to_string(file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
pub fn save(s: &Settings) {
    if let Ok(j) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(file(), j);
    }
}

// ---------- launch at login (HKCU Run) ----------
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
pub fn autostart_enabled() -> bool {
    crate::util::reg_open(HKEY_CURRENT_USER, RUN, false).and_then(|k| crate::util::reg_str(&k, "CanopyWin")).is_some()
}
pub fn set_autostart(on: bool) {
    if let Some(k) = crate::util::reg_open(HKEY_CURRENT_USER, RUN, true) {
        if on {
            crate::util::reg_set_str(&k, "CanopyWin", &format!("\"{}\"", crate::util::exe_path()));
        } else {
            crate::util::reg_delete_value(&k, "CanopyWin");
        }
    }
}
/// The Electron build registered itself as "electron.app.Electron". Replace that with this build (once).
pub fn migrate_old_autostart() -> bool {
    let Some(k) = crate::util::reg_open(HKEY_CURRENT_USER, RUN, true) else { return false };
    if let Some(v) = crate::util::reg_str(&k, "electron.app.Electron") {
        if v.to_lowercase().contains("canopywin") {
            crate::util::reg_delete_value(&k, "electron.app.Electron");
            return true;
        }
    }
    false
}
