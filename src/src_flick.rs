// "Stay hidden" mode: the island only comes out when the mouse is flicked fast up to the top edge.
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

pub fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

const WINDOW: Duration = Duration::from_millis(100); // the flick has to happen within this time
const MIN_TRAVEL: f32 = 0.22; // ...and cover this share of the monitor height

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
        let mut at_top = true; // starts armed only after the cursor has left the top once
        loop {
            if !ON.load(Ordering::Relaxed) {
                hist.clear();
                at_top = true;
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
                    let top = p.y <= m.top + 1;
                    if top && !at_top {
                        let mh = (m.bottom - m.top).max(1) as f32;
                        let low = hist.iter().map(|h| h.2).max().unwrap_or(p.y);
                        if (low - p.y) as f32 >= mh * MIN_TRAVEL {
                            post(Ev::Flick(p.x, p.y));
                        }
                    }
                    // re-arm once the cursor is clearly away from the edge
                    if top {
                        at_top = true;
                    } else if p.y > m.top + 24 {
                        at_top = false;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    });
}
