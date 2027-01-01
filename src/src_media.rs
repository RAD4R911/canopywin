// Now playing (Windows media sessions / SMTC). Event driven with a slow fallback poll.
// Replaces media.ps1 (which re-queried everything every second and base64'd the album art).
use crate::model::{post, Ev, MediaInfo};
use crate::src_spotify::Direct;
use crate::util::{filetime_to_ms, now_ms};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::DataReader;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub enum Cmd {
    PlayPause,
    Next,
    Prev,
    Seek(f64),
    Poll,
}
static CMD: OnceLock<Mutex<Sender<Cmd>>> = OnceLock::new();
pub fn send(c: Cmd) {
    if let Some(m) = CMD.get() {
        if let Ok(tx) = m.lock() {
            let _ = tx.send(c);
        }
    }
}

fn media_key(vk: VIRTUAL_KEY) {
    unsafe {
        let mut i = [INPUT::default(), INPUT::default()];
        i[0].r#type = INPUT_KEYBOARD;
        i[0].Anonymous.ki = KEYBDINPUT { wVk: vk, ..Default::default() };
        i[1].r#type = INPUT_KEYBOARD;
        i[1].Anonymous.ki = KEYBDINPUT { wVk: vk, dwFlags: KEYEVENTF_KEYUP, ..Default::default() };
        SendInput(&i, std::mem::size_of::<INPUT>() as i32);
    }
}

fn thumb(p: &GlobalSystemMediaTransportControlsSessionMediaProperties) -> Option<Vec<u8>> {
    let r = p.Thumbnail().ok()?;
    let s = r.OpenReadAsync().ok()?.get().ok()?;
    let size = s.Size().ok()?;
    if size == 0 || size > 12_000_000 {
        return None;
    }
    let rd = DataReader::CreateDataReader(&s).ok()?;
    rd.LoadAsync(size as u32).ok()?.get().ok()?;
    let mut buf = vec![0u8; size as usize];
    rd.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

/// Which player to follow, from (app, is playing) with the one Windows calls current first. Windows can keep naming
/// a paused browser tab while another app plays, so one that plays wins; with all paused, stay on the last one.
fn choose(v: &[(String, bool)], last: &str) -> Option<usize> {
    if v.first().is_some_and(|x| x.1) {
        return Some(0);
    }
    v.iter()
        .position(|x| x.1 && x.0 == last)
        .or_else(|| v.iter().position(|x| x.1))
        .or_else(|| v.iter().position(|x| x.0 == last))
        .or(if v.is_empty() { None } else { Some(0) })
}
/// the player to follow, whether it plays, and whether Windows knows Spotify at all
fn pick(mgr: &GlobalSystemMediaTransportControlsSessionManager, last: &str, said: &mut String) -> (Option<GlobalSystemMediaTransportControlsSession>, bool, bool) {
    let mut all: Vec<_> = mgr.GetCurrentSession().ok().into_iter().collect();
    if let Ok(l) = mgr.GetSessions() {
        all.extend((0..l.Size().unwrap_or(0)).filter_map(|i| l.GetAt(i).ok()));
    }
    #[cfg(test)]
    if tests::NO_SPOTIFY.load(Relaxed) {
        all.retain(|s| !s.SourceAppUserModelId().is_ok_and(|i| i.to_string().to_lowercase().contains("spotify")));
    }
    let v: Vec<(String, bool)> = all
        .iter()
        .map(|s| {
            let id = s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
            let on = s.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).is_ok_and(|x| x == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
            (id, on)
        })
        .collect();
    let at = choose(&v, last);
    let now = format!("media: following {:?} of {v:?}", at.map(|i| &v[i].0));
    if now != *said {
        crate::util::logm(&now);
        *said = now;
    }
    let playing = at.is_some_and(|i| v[i].1);
    (at.map(|i| all.swap_remove(i)), playing, v.iter().any(|x| x.0.to_lowercase().contains("spotify")))
}

struct Sub {
    s: GlobalSystemMediaTransportControlsSession,
    id: String,
    t1: windows::Foundation::EventRegistrationToken,
    t2: windows::Foundation::EventRegistrationToken,
    t3: windows::Foundation::EventRegistrationToken,
}

pub fn start() {
    let (tx, rx) = channel::<Cmd>();
    let _ = CMD.set(Mutex::new(tx.clone()));
    crate::util::spawn("media", move || {
        let mgr = loop {
            match GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|o| o.get()) {
                Ok(m) => break m,
                Err(e) => {
                    crate::util::logm(&format!("media manager: {e:?}"));
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        };
        let p0 = poker(&tx);
        let _ = mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            p0();
            Ok(())
        }));
        let p0 = poker(&tx);
        let _ = mgr.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            p0();
            Ok(())
        }));
        let (mut followed, mut said) = (String::new(), String::new());
        let props_new = Arc::new(AtomicBool::new(false)); // title or cover changed: look at the cover again
        let mut sub: Option<Sub> = None;
        let mut last = MediaInfo::default();
        let mut first = true;
        let (mut art_key, mut art_tries, mut art) = (String::from("\u{1}"), 0, None::<Vec<u8>>);
        // Spotify read from its own window, for when Windows does not know it
        let (mut sp, mut direct, mut known) = (Direct::default(), false, false);
        loop {
            match rx.recv_timeout(Duration::from_millis(if direct { 500 } else if known { 2000 } else { 1000 })) {
                Ok(c) => {
                    let s = if direct || matches!(c, Cmd::Poll) { None } else { pick(&mgr, &followed, &mut said).0 };
                    let acted = match (&c, &s) {
                        (Cmd::Poll, _) => false,
                        (Cmd::PlayPause, _) if direct => sp.command(14),
                        (Cmd::Next, _) if direct => sp.command(11),
                        (Cmd::Prev, _) if direct => sp.command(12),
                        (Cmd::PlayPause, Some(s)) => s.TryTogglePlayPauseAsync().and_then(|o| o.get()).unwrap_or(false),
                        (Cmd::Next, Some(s)) => s.TrySkipNextAsync().and_then(|o| o.get()).unwrap_or(false),
                        (Cmd::Prev, Some(s)) => s.TrySkipPreviousAsync().and_then(|o| o.get()).unwrap_or(false),
                        (Cmd::Seek(sec), Some(s)) => s.TryChangePlaybackPositionAsync((sec * 1e7) as i64).and_then(|o| o.get()).unwrap_or(false),
                        _ => false,
                    };
                    if !acted {
                        match c {
                            Cmd::PlayPause => media_key(VK_MEDIA_PLAY_PAUSE),
                            Cmd::Next => media_key(VK_MEDIA_NEXT_TRACK),
                            Cmd::Prev => media_key(VK_MEDIA_PREV_TRACK),
                            _ => {}
                        }
                    }
                    if !matches!(c, Cmd::Poll) {
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    while rx.try_recv().is_ok() {}
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
            let (mut session, playing, has) = pick(&mgr, &followed, &mut said);
            known = has;
            if known {
                sp = Direct::default();
            } else {
                sp.update();
            }
            let was = direct;
            // a paused song stays up until something else plays
            direct = !playing && !sp.title.is_empty() && (sp.playing || was);
            if direct != was {
                crate::util::logm(&format!("media: Spotify read from its window: {direct}"));
            }
            if direct {
                session = None;
            }
            // keep change events attached to the current session
            let sid = session.as_ref().and_then(|s| s.SourceAppUserModelId().ok()).map(|h| h.to_string()).unwrap_or_default();
            if !direct {
                followed = sid.clone();
            }
            if sub.as_ref().map(|x| x.id.as_str()) != Some(sid.as_str()) || (session.is_none() && sub.is_some()) {
                if let Some(o) = sub.take() {
                    let _ = o.s.RemoveMediaPropertiesChanged(o.t1);
                    let _ = o.s.RemovePlaybackInfoChanged(o.t2);
                    let _ = o.s.RemoveTimelinePropertiesChanged(o.t3);
                }
                if let Some(s) = &session {
                    let (a, b, c) = (poker(&tx), poker(&tx), poker(&tx));
                    let pn = props_new.clone();
                    let t1 = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| { pn.store(true, Relaxed); a(); Ok(()) }));
                    let t2 = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| { b(); Ok(()) }));
                    let t3 = s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| { c(); Ok(()) }));
                    if let (Ok(t1), Ok(t2), Ok(t3)) = (t1, t2, t3) {
                        sub = Some(Sub { s: s.clone(), id: sid.clone(), t1, t2, t3 });
                    }
                }
            }
            let mut info = MediaInfo::default();
            let mut props = None;
            if let Some(s) = &session {
                if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|o| o.get()) {
                    info.title = p.Title().map(|h| h.to_string()).unwrap_or_default();
                    info.artist = p.Artist().map(|h| h.to_string()).unwrap_or_default();
                    props = Some(p);
                }
                if let Ok(pb) = s.GetPlaybackInfo() {
                    info.playing = pb.PlaybackStatus().map(|x| x == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing).unwrap_or(false);
                    info.can_seek = pb.Controls().and_then(|c| c.IsPlaybackPositionEnabled()).unwrap_or(false);
                }
                if let Ok(tl) = s.GetTimelineProperties() {
                    let st = tl.StartTime().map(|t| t.Duration).unwrap_or(0) as f64 / 1e7;
                    info.pos = (tl.Position().map(|t| t.Duration).unwrap_or(0) as f64 / 1e7 - st).max(0.0);
                    info.dur = (tl.EndTime().map(|t| t.Duration).unwrap_or(0) as f64 / 1e7 - st).max(0.0);
                    let upd = tl.LastUpdatedTime().map(|t| t.UniversalTime).unwrap_or(0);
                    let n = now_ms();
                    info.at_ms = if upd > 0 { filetime_to_ms(upd).min(n) } else { n };
                    if n - info.at_ms > 6 * 3600_000 {
                        info.at_ms = n;
                    }
                } else {
                    info.at_ms = now_ms();
                }
                info.app = sid.clone();
                info.active = !info.title.is_empty() || info.playing;
            }
            if direct {
                info = MediaInfo { active: true, title: sp.title.clone(), artist: sp.artist.clone(), playing: sp.playing, pos: sp.pos, dur: 0.0, at_ms: sp.at_ms, app: crate::src_spotify::APP.into(), can_seek: false };
            }
            // only send when something that matters changed (the UI moves the progress bar itself)
            let expect = if last.playing { last.pos + (info.at_ms - last.at_ms) as f64 / 1000.0 } else { last.pos };
            let jumped = (info.pos - expect).abs() > 1.5;
            let changed = first || info.active != last.active || info.title != last.title || info.artist != last.artist || info.playing != last.playing || (info.dur - last.dur).abs() > 0.9 || info.app != last.app || info.can_seek != last.can_seek || jumped;
            if changed {
                first = false;
                post(Ev::Media(info.clone()));
                last = info.clone();
            }
            // album art
            let key = if info.active { format!("{}|{}|{}", info.title, info.artist, info.app) } else { String::new() };
            if key != art_key {
                art_key = key.clone();
                art_tries = 0;
                art = None;
                if key.is_empty() {
                    post(Ev::MediaArt(None));
                }
            }
            if props_new.swap(false, Relaxed) {
                art_tries = 0;
            }
            // browsers show their own logo first and the real cover a moment later, so look a few times more
            if direct {
                if art.is_none() {
                    art = crate::src_queue::current_cover(&sp.title);
                    if art.is_some() || art_tries == 0 {
                        post(Ev::MediaArt(art.clone()));
                    }
                    art_tries = 1;
                }
            } else if !key.is_empty() && art_tries < if art.is_some() { 4 } else { 8 } {
                art_tries += 1;
                let bytes = props.as_ref().and_then(thumb);
                if bytes.is_some() && bytes != art {
                    art = bytes.clone();
                    post(Ev::MediaArt(bytes));
                } else if art.is_none() && art_tries == 1 {
                    post(Ev::MediaArt(None));
                }
                // thumbnails often show up a moment after the title
                let p = poker(&tx);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(700));
                    p();
                });
            }
        }
    });
}

fn poker(tx: &Sender<Cmd>) -> impl Fn() + Send + Sync + 'static {
    let t = tx.clone();
    move || {
        let _ = t.send(Cmd::Poll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub static NO_SPOTIFY: AtomicBool = AtomicBool::new(false);
    /// cargo test live_direct -- --ignored --nocapture : 15 s of the real loop on a PC where Windows does not know Spotify
    #[test]
    #[ignore]
    fn live_direct() {
        NO_SPOTIFY.store(true, Relaxed);
        let rx = crate::model::init_channel();
        start();
        let t = std::time::Instant::now();
        while t.elapsed().as_secs() < 15 {
            if let Ok(Ev::Media(m)) = rx.recv_timeout(Duration::from_millis(300)) {
                println!("{:.1}s {m:?}", t.elapsed().as_secs_f32());
            }
        }
    }
    /// cargo test live_players -- --ignored --nocapture : prints what Windows reports and what is followed
    #[test]
    #[ignore]
    fn live_players() {
        let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().unwrap().get().unwrap();
        let (mut last, mut said) = (String::new(), String::new());
        for _ in 0..40 {
            let old = said.clone();
            let s = pick(&mgr, &last, &mut said).0;
            last = s.and_then(|s| s.SourceAppUserModelId().ok()).map(|h| h.to_string()).unwrap_or_default();
            if said != old {
                let cur = mgr.GetCurrentSession().and_then(|s| s.SourceAppUserModelId()).map(|h| h.to_string());
                println!("current {cur:?} -> {said}");
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }    #[test]
    fn the_player_that_plays_is_followed() {
        let go = |v: &[(&str, bool)], last: &str| choose(&v.iter().map(|x| (x.0.to_string(), x.1)).collect::<Vec<_>>(), last);
        assert_eq!(go(&[], "Spotify"), None);
        // paused YouTube tab is current, Spotify plays
        assert_eq!(go(&[("Chrome", false), ("Chrome", false), ("Spotify", true)], "Chrome"), Some(2));
        // both play: what Windows says
        assert_eq!(go(&[("Chrome", true), ("Spotify", true)], "Spotify"), Some(0));
        // all paused: no jumping away from the last one
        assert_eq!(go(&[("Chrome", false), ("Spotify", false)], "Spotify"), Some(1));
        assert_eq!(go(&[("Chrome", false), ("Spotify", false)], "Gone"), Some(0));
        // Windows' choice is paused: the one followed before wins over another that plays
        assert_eq!(go(&[("Chrome", false), ("Vlc", true), ("Spotify", true)], "Spotify"), Some(2));
    }
}
