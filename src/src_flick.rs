// "Stay hidden" mode: the island only comes out when the mouse is flicked fast up to the top edge,
// or knocks on it twice (bump into the top edge, pull back a little, bump again).
// A light poll of the cursor position (no mouse hook, so no input lag in games). A flick counts when the
// cursor reaches the top of its monitor after travelling up a big part of the screen in a short moment.

use crate::model::{post, Ev};
use crate::util::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static ON: AtomicBool = AtomicBool::new(false);
static FLICK: AtomicBool = AtomicBool::new(true);
static KNOCK: AtomicBool = AtomicBool::new(true);
static SENS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
/// share of the screen height the flick must cover: easy / normal / hard
fn min_travel() -> f32 {
    [0.14, MIN_TRAVEL, 0.32][(SENS.load(Ordering::Relaxed) as usize).min(2)]
}

pub fn set_on(on: bool, flick: bool, knock: bool, sens: u32) {
    SENS.store(sens, Ordering::Relaxed);
    FLICK.store(flick, Ordering::Relaxed);
    KNOCK.store(knock, Ordering::Relaxed);
    let on = on && (flick || knock);
    if ON.swap(on, Ordering::Relaxed) != on {
        logm(&format!("flick: watching = {on}"));
    }
}

const WINDOW: Duration = Duration::from_millis(100); // the flick has to happen within this time
const MIN_TRAVEL: f32 = 0.22; // ...and cover this share of the monitor height
// knock-knock: bump the cursor into the top edge twice, quickly, without going far down in between
const KNOCK_GAP: Duration = Duration::from_millis(700);
const KNOCK_DIP: i32 = 200;

fn monitor_at(x: i32, y: i32) -> Option<RECT> {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(mon, &mut mi).as_bool().then_some(mi.rcMonitor)
    }
}

pub fn start() {
    spawn("flick", || {
        let mut hist: VecDeque<(Instant, i32, i32)> = VecDeque::new();
        let mut armed = false; // the cursor has left the top edge since it last arrived there
        let mut dip = 0i32; // how far it went down since the last arrival
        let mut last_tap: Option<Instant> = None; // first half of a knock-knock
        loop {
            if !ON.load(Ordering::Relaxed) {
                hist.clear();
                armed = false;
                last_tap = None;
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
            let mut p = POINT::default();
            if unsafe { GetCursorPos(&mut p) }.is_ok() {
                let now = Instant::now();
                hist.push_back((now, p.x, p.y));
                while hist.front().map(|h| now.duration_since(h.0) > WINDOW).unwrap_or(false) {
                    hist.pop_front();
                }
                if let Some(m) = monitor_at(p.x, p.y) {
                    let below = p.y - m.top;
                    if below <= 1 {
                        if armed {
                            // the cursor just hit the top edge
                            let mh = (m.bottom - m.top).max(1) as f32;
                            let low = hist.iter().map(|h| h.2).max().unwrap_or(p.y);
                            let share = (low - p.y) as f32 / mh;
                            let knock = last_tap.map(|t| now.duration_since(t) <= KNOCK_GAP).unwrap_or(false) && dip <= KNOCK_DIP;
                            logm(&format!("flick: hit top at {},{} travel {:.2} (flick needs {:.2}) dip {} knock {}", p.x, p.y, share, min_travel(), dip, knock));
                            if (share >= min_travel() && FLICK.load(Ordering::Relaxed)) || (knock && KNOCK.load(Ordering::Relaxed)) {
                                post(Ev::Flick(p.x, p.y));
                                last_tap = None;
                            } else {
                                last_tap = Some(now);
                            }
                        }
                        armed = false;
                        dip = 0;
                    } else {
                        dip = dip.max(below);
                        if below >= 10 {
                            armed = true;
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    });
}
