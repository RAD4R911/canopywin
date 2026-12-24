// SVG icons (24x24 viewBox), drawn natively by Direct2D's SVG renderer.
fn fill(p: &str, c: &str) -> String {
    format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="{c}">{p}</svg>"##)
}
fn raw(attrs: &str, p: &str) -> String {
    format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" {attrs}>{p}</svg>"##)
}

pub fn play() -> String { fill(r##"<path d="M8 5v14l11-7z"/>"##, "#fff") }
pub fn pause() -> String { fill(r##"<path d="M7 5h4v14H7zM13 5h4v14h-4z"/>"##, "#fff") }
pub fn prev() -> String { fill(r##"<path d="M6 6h2v12H6zM9.5 12 18 6v12z"/>"##, "#fff") }
pub fn next() -> String { fill(r##"<path d="M16 6h2v12h-2zM6 18V6l8.5 6z"/>"##, "#fff") }
pub fn bolt() -> String { fill(r##"<path d="M13 2 4 14h6l-1 8 9-12h-6z"/>"##, "#fbbf24") }
pub fn lock() -> String { raw(r##"fill="none" stroke="#fff" stroke-width="2""##, r##"<rect x="5" y="11" width="14" height="9" rx="2"/><path d="M8 11V8a4 4 0 0 1 7.5-2"/>"##) }
pub fn padlock() -> String { raw(r##"fill="none" stroke="#fff" stroke-width="2" stroke-linejoin="round""##, r##"<rect x="5" y="11" width="14" height="9" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/>"##) }
pub fn bell() -> String { fill(r##"<path d="M12 22a2 2 0 0 0 2-2h-4a2 2 0 0 0 2 2zm6-6V11a6 6 0 0 0-4.5-5.8V4.5a1.5 1.5 0 0 0-3 0v.7A6 6 0 0 0 6 11v5l-2 2v1h16v-1z"/>"##, "#ff9f0a") }
pub fn bt() -> String { raw(r##"fill="none" stroke="#fff" stroke-width="2""##, r##"<path d="M7 7l10 10-5 4V3l5 4L7 17"/>"##) }
pub fn bat_low() -> String { fill(r##"<path d="M16 4h-1V2H9v2H8a1 1 0 0 0-1 1v16a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V5a1 1 0 0 0-1-1zm-3 13h-2v-2h2zm0-4h-2V8h2z"/>"##, "#ff453a") }
pub fn bat_full() -> String { fill(r##"<path d="M16 4h-1V2H9v2H8a1 1 0 0 0-1 1v16a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V5a1 1 0 0 0-1-1z"/>"##, "#34c759") }
pub fn wifi(ok: bool) -> String {
    let c = if ok { "#fff" } else { "#ff453a" };
    let slash = if ok { "" } else { r##"<path d="M3 3l18 18"/>"## };
    raw(&format!(r##"fill="none" stroke="{c}" stroke-width="2" stroke-linecap="round""##), &format!(r##"<path d="M2 9a15 15 0 0 1 20 0M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0"/><circle cx="12" cy="19.5" r="1" fill="{c}"/>{slash}"##))
}
pub fn usb() -> String { fill(r##"<path d="M3 7h13V5H3zM3 19h18V9H3zm2-8h14v6H5zM16 5h5v2h-5z"/>"##, "#fff") }
pub fn phone(c: &str) -> String { fill(r##"<path d="M6.6 10.8a15 15 0 0 0 6.6 6.6l2.2-2.2a1 1 0 0 1 1-.25 11.4 11.4 0 0 0 3.6.57 1 1 0 0 1 1 1V20a1 1 0 0 1-1 1A17 17 0 0 1 3 4a1 1 0 0 1 1-1h3.5a1 1 0 0 1 1 1c0 1.25.2 2.45.57 3.6a1 1 0 0 1-.25 1z"/>"##, c) }
pub fn mic_off(c: &str) -> String { raw(&format!(r##"fill="none" stroke="{c}" stroke-width="2.2" stroke-linecap="round""##), r##"<path d="M9 9V6a3 3 0 0 1 5.8-1M15 11v1a3 3 0 0 1-4.6 2.5M5.5 11a6.5 6.5 0 0 0 10.6 5M18.5 11a6.4 6.4 0 0 1-.6 2.7M12 18.5V21M4 4l16 16"/>"##) }
pub fn deaf(c: &str) -> String { raw(&format!(r##"fill="none" stroke="{c}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round""##), r##"<path d="M4 17v-5a8 8 0 0 1 13-6.2M20 12v5a2 2 0 0 1-2 2h-2v-5M4 14h4v5H6a2 2 0 0 1-2-2M4 4l16 16"/>"##) }
pub fn download() -> String { raw(r##"fill="none""##, r##"<path d="M12 3v11m0 0-4-4m4 4 4-4M5 19h14" stroke="#64d2ff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>"##) }
pub fn headphones() -> String { fill(r##"<path d="M12 3a8 8 0 0 0-8 8v6a2 2 0 0 0 2 2h2v-7H6v-1a6 6 0 0 1 12 0v1h-2v7h2a2 2 0 0 0 2-2v-6a8 8 0 0 0-8-8z"/>"##, "#fff") }
pub fn speaker_dev() -> String { fill(r##"<path fill-rule="evenodd" d="M5 3h14a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zm7 3a1.6 1.6 0 1 0 0 3.2 1.6 1.6 0 0 0 0-3.2zm0 5a4 4 0 1 0 0 8 4 4 0 0 0 0-8z"/>"##, "#fff") }
pub fn keyboard() -> String { fill(r##"<path fill-rule="evenodd" d="M3 6h18a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1zm2 3v2h2V9zm4 0v2h2V9zm4 0v2h2V9zm4 0v2h2V9zM7 13v2h10v-2z"/>"##, "#fff") }
pub fn clipboard() -> String { fill(r##"<path fill-rule="evenodd" d="M9 2h6a1 1 0 0 1 1 1v1h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2V3a1 1 0 0 1 1-1zm1 2v2h4V4z"/>"##, "#fff") }
pub fn share(c: &str) -> String { fill(r##"<path fill-rule="evenodd" d="M3 4h18a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1h-7l1 3h2v2H7v-2h2l1-3H3a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zm9 2.5-3.5 3.5h2.2V14h2.6v-4h2.2z"/>"##, c) }
pub fn sun() -> String { raw(r##"fill="#ffd60a""##, r##"<circle cx="12" cy="12" r="4.5"/><path d="M12 1.5v3M12 19.5v3M1.5 12h3M19.5 12h3M4.6 4.6l2.1 2.1M17.3 17.3l2.1 2.1M4.6 19.4l2.1-2.1M17.3 6.7l2.1-2.1" stroke="#ffd60a" stroke-width="2" stroke-linecap="round"/>"##) }
pub fn stopwatch() -> String { fill(r##"<path fill-rule="evenodd" d="M9 1h6v2H9zM12 5a8 8 0 1 0 0 16 8 8 0 0 0 0-16zm1 8.6-4-2.3.8-1.4 3.2 1.8V8h2z"/>"##, "#64d2ff") }
pub fn key(on: bool) -> String {
    let c = if on { "#30d158" } else { "#fff" };
    raw(&format!(r##"fill="none" stroke="{c}" stroke-width="2" stroke-linejoin="round""##), r##"<path d="M12 3l8 9h-5v6H9v-6H4z"/>"##)
}
pub fn speaker(v: u32, mute: bool) -> String {
    let waves = if mute || v == 0 {
        r##"<path d="M16 9l5 6M21 9l-5 6" stroke="#fff" stroke-width="2" fill="none"/>"##
    } else if v < 34 {
        r##"<path d="M15 9.5a3.5 3.5 0 0 1 0 5" stroke="#fff" stroke-width="2" fill="none"/>"##
    } else {
        r##"<path d="M15 9.5a3.5 3.5 0 0 1 0 5M17.5 7a7 7 0 0 1 0 10" stroke="#fff" stroke-width="2" fill="none"/>"##
    };
    fill(&format!(r##"<path d="M3 9v6h4l5 4V5L7 9z"/>{waves}"##), "#fff")
}
pub fn moon() -> String { fill(r##"<path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/>"##, "#bf5af2") }
pub fn shield() -> String { fill(r##"<path d="M12 2 4 5v6c0 5 3.4 9.7 8 11 4.6-1.3 8-6 8-11V5z"/>"##, "#30d158") }
pub fn monitor() -> String { fill(r##"<path d="M3 4h18a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1h-7l1 3h2v2H7v-2h2l1-3H3a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z"/>"##, "#fff") }
pub fn close() -> String { raw(r##"fill="none" stroke="#fff" stroke-width="2.2" stroke-linecap="round""##, r##"<path d="M6 6l12 12M18 6 6 18"/>"##) }
pub fn lyrics() -> String { raw(r##"fill="none" stroke="#fff" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round""##, r##"<path d="M4 4h16a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1h-8l-5 4v-4H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM7.5 8.7h9M7.5 12.5h5.5"/>"##) }
pub fn open_app() -> String { raw(r##"fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round""##, r##"<path d="M13 4h7v7M20 4l-9 9M9 5H5a1 1 0 0 0-1 1v13a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1v-4"/>"##) }
pub fn music() -> String { raw(r##"fill="none" stroke="#fff" stroke-opacity="0.35" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round""##, r##"<path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/>"##) }

/// Claude's spark: rays of slightly different lengths around a small core
pub fn claude(c: &str) -> String {
    let lens = [10.0f32, 7.5, 9.0, 8.0, 10.5, 7.0, 9.5, 8.0, 10.0, 7.5, 9.0, 8.5];
    let mut p = String::new();
    for (i, l) in lens.iter().enumerate() {
        let a = (i as f32 * 30.0 + 8.0).to_radians();
        let (s, co) = a.sin_cos();
        p += &format!(r##"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}"/>"##, 12.0 + co * 1.5, 12.0 + s * 1.5, 12.0 + co * l, 12.0 + s * l);
    }
    raw(&format!(r##"fill="none" stroke="{c}" stroke-width="2.6" stroke-linecap="round""##), &p)
}
pub fn check(c: &str) -> String { raw(&format!(r##"fill="none" stroke="{c}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round""##), r##"<path d="M5 12.5l4.5 4.5L19 7.5"/>"##) }
pub fn hand(c: &str) -> String { fill(r##"<path d="M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm1 15h-2v-2h2zm0-4h-2V7h2z"/>"##, c) }
