// Spotify without Windows' help. On some PCs Spotify does not register with the Windows media controls, so nothing
// shows although it plays. Its window title is "Artist - Song" while it plays and "Spotify ..." while paused.
// No length is known this way, and the position counts from when the song was first seen.
use crate::util::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const APP: &str = "Spotify.exe";

#[derive(Default)]
pub struct Direct {
    win: isize,
    pub artist: String,
    pub title: String,
    pub playing: bool,
    pub pos: f64, // at `at_ms`
    pub at_ms: i64,
}
impl Direct {
    /// look at Spotify's window again
    pub fn update(&mut self) {
        let old = HWND(self.win as *mut _);
        let mut t = if self.win != 0 && unsafe { IsWindow(old) }.as_bool() { Some(text(old)) } else { None };
        if !t.as_deref().is_some_and(|t| split(t).is_some()) {
            if let Some((h, s)) = find() {
                self.win = h;
                t = Some(s);
            }
        }
        if t.is_none() {
            self.win = 0;
        }
        self.step(t.as_deref(), now_ms());
    }
    fn step(&mut self, window: Option<&str>, now: i64) {
        let Some(t) = window else {
            *self = Direct::default();
            return;
        };
        if self.playing {
            // the position is only moved on when the song stops
            if let Some((a, s)) = split(t) {
                if a == self.artist && s == self.title {
                    return;
                }
            }
            self.pos += (now - self.at_ms) as f64 / 1000.0;
        }
        self.at_ms = now;
        self.playing = false;
        if let Some((a, s)) = split(t) {
            if a != self.artist || s != self.title {
                self.pos = 0.0;
                self.artist = a.into();
                self.title = s.into();
            }
            self.playing = true;
        }
    }
    /// play/pause, next, previous: what the media keys of a keyboard send, but to Spotify only
    pub fn command(&self, c: u32) -> bool {
        let h = HWND(self.win as *mut _);
        self.win != 0 && unsafe { PostMessageW(h, WM_APPCOMMAND, WPARAM(self.win as usize), LPARAM((c << 16) as isize)) }.is_ok()
    }
}

fn split(t: &str) -> Option<(&str, &str)> {
    let (a, s) = t.split_once(" - ")?;
    let (a, s) = (a.trim(), s.trim());
    (!a.is_empty() && !s.is_empty()).then_some((a, s))
}
fn text(h: HWND) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut b) }.max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}
/// Spotify's window with a song in its title (also when minimized or in the tray)
fn find() -> Option<(isize, String)> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let t = text(h);
        if split(&t).is_some() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if crate::src_game::exe_path(pid).is_some_and(|p| p.to_lowercase().ends_with("\\spotify.exe")) {
                *(l.0 as *mut Option<(isize, String)>) = Some((h.0 as isize, t));
                return FALSE;
            }
        }
        TRUE
    }
    let mut out: Option<(isize, String)> = None;
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn songs_from_the_window_title() {
        let mut d = Direct::default();
        d.step(Some("Spotify Free"), 0);
        assert!(!d.playing && d.title.is_empty());
        d.step(Some("Msaweb Hakka - Cabo Marsilia"), 1000);
        assert_eq!((d.artist.as_str(), d.title.as_str(), d.playing, d.pos), ("Msaweb Hakka", "Cabo Marsilia", true, 0.0));
        d.step(Some("Msaweb Hakka - Cabo Marsilia"), 5000);
        assert_eq!((d.pos, d.at_ms), (0.0, 1000));
        d.step(Some("Spotify Free"), 11000); // paused, the song stays
        assert_eq!((d.title.as_str(), d.playing, d.pos), ("Cabo Marsilia", false, 10.0));
        d.step(Some("Spotify Free"), 20000);
        assert_eq!(d.pos, 10.0);
        d.step(Some("Msaweb Hakka - Cabo Marsilia"), 30000);
        assert_eq!((d.playing, d.pos, d.at_ms), (true, 10.0, 30000));
        d.step(Some("X - Song - Remastered 2011"), 40000);
        assert_eq!((d.title.as_str(), d.pos), ("Song - Remastered 2011", 0.0));
        d.step(None, 50000); // closed
        assert!(d.title.is_empty() && !d.playing);
    }
    /// cargo test live_spotify -- --ignored --nocapture : 15 s of what the window says; sends one "next" at 6 s
    #[test]
    #[ignore]
    fn live_spotify() {
        let (mut d, mut said) = (Direct::default(), String::new());
        for i in 0..30 {
            d.update();
            let s = format!("playing {} artist {:?} title {:?}", d.playing, d.artist, d.title);
            if s != said {
                println!("{:.1}s {s} pos {:.1}", i as f32 / 2.0, d.pos);
                said = s;
            }
            if i == 12 && d.playing {
                println!("next sent: {}", d.command(11));
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}
