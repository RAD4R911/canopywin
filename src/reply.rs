// Reply to a Claude Code session from the island.
// A small text box opens over the island's "Message Claude…" field. Enter sends, Esc or clicking away cancels.
// Sending types the message into that session's terminal (exactly what you would do by hand), but only after
// checking the terminal's title belongs to that session - otherwise the text goes to the clipboard instead, so it
// can never land in a shell or another program.
use crate::model::{post, Ev};
use crate::util::*;
use std::cell::RefCell;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Target {
    pub pid: u32,
    pub title: String, // the session's title (terminal title check)
    pub name: String,
    pub waiting: bool,
}

struct State {
    win: HWND,
    edit: HWND,
    brush: HBRUSH,
    font: HFONT,
    target: Target,
    prev: HWND,
}

thread_local! {
    static ST: RefCell<Option<State>> = const { RefCell::new(None) };
}

const BG: u32 = 0x2e2c2c; // COLORREF is 0x00BBGGRR -> #2c2c2e

fn hinst() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default() }
}

pub fn register() {
    let n = wide("CanopyReply");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc_),
        hInstance: hinst(),
        lpszClassName: PCWSTR(n.as_ptr()),
        hCursor: unsafe { LoadCursorW(None, IDC_IBEAM).unwrap_or_default() },
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
}

pub fn is_open() -> bool {
    ST.with(|s| s.borrow().is_some())
}

/// open the box over `r` (screen pixels)
pub fn open(r: RECT, scale: f32, target: Target) {
    close();
    unsafe {
        let prev = GetForegroundWindow();
        let cls = wide("CanopyReply");
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let Ok(win) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, PCWSTR(cls.as_ptr()), PCWSTR::null(), WS_POPUP, r.left, r.top, w, h, None, None, hinst(), None) else { return };
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, h, h);
        let _ = SetWindowRgn(win, rgn, true);
        let ecls = wide("EDIT");
        let pad = (12.0 * scale) as i32;
        let fh = (15.0 * scale) as i32;
        let ey = (h - fh) / 2 - 1;
        let Ok(edit) = CreateWindowExW(WINDOW_EX_STYLE(0), PCWSTR(ecls.as_ptr()), PCWSTR::null(), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x80 /* ES_AUTOHSCROLL */), pad, ey, w - pad * 2 - (28.0 * scale) as i32, fh + 4, win, None, hinst(), None) else {
            let _ = DestroyWindow(win);
            return;
        };
        let face = wide("Segoe UI");
        let font = CreateFontW(-fh, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5 /* CLEARTYPE */, 0, PCWSTR(face.as_ptr()));
        SendMessageW(edit, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        SendMessageW(edit, 0x00C5 /* EM_LIMITTEXT */, WPARAM(2000), LPARAM(0));
        let brush = CreateSolidBrush(COLORREF(BG));
        ST.with(|s| *s.borrow_mut() = Some(State { win, edit, brush, font, target, prev }));
        let _ = ShowWindow(win, SW_SHOW);
        let _ = SetForegroundWindow(win);
        if GetForegroundWindow() != win {
            alt_tap();
            let _ = SetForegroundWindow(win);
        }
        let _ = SetFocus(edit);
    }
}

pub fn raise() {
    if let Some(w) = ST.with(|s| s.borrow().as_ref().map(|st| st.win)) {
        unsafe {
            let _ = SetWindowPos(w, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

pub fn close() {
    let st = ST.with(|s| s.borrow_mut().take());
    if let Some(st) = st {
        unsafe {
            let _ = DestroyWindow(st.win);
            let _ = DeleteObject(st.brush);
            let _ = DeleteObject(st.font);
        }
    }
}

/// called from the message loop: Enter / Esc in the box
pub fn key(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN && msg.message != WM_CHAR {
        return false;
    }
    let is_edit = ST.with(|s| s.borrow().as_ref().map(|st| st.edit == msg.hwnd).unwrap_or(false));
    if !is_edit {
        return false;
    }
    let vk = msg.wParam.0 as u16;
    if msg.message == WM_CHAR {
        // swallow the beep chars of Enter / Esc
        return vk == 13 || vk == 27;
    }
    if vk == VK_ESCAPE.0 {
        cancel();
        return true;
    }
    if vk == VK_RETURN.0 {
        send();
        return true;
    }
    false
}

fn cancel() {
    let prev = ST.with(|s| s.borrow().as_ref().map(|st| st.prev));
    close();
    if let Some(p) = prev {
        unsafe {
            if !p.0.is_null() {
                let _ = SetForegroundWindow(p);
            }
        }
    }
}

fn send() {
    let Some((text, target, prev)) = ST.with(|s| {
        let b = s.borrow();
        let st = b.as_ref()?;
        let mut buf = vec![0u16; 2100];
        let n = unsafe { GetWindowTextW(st.edit, &mut buf) } as usize;
        Some((from_wide(&buf[..n]), Target { pid: st.target.pid, title: st.target.title.clone(), name: st.target.name.clone(), waiting: st.target.waiting }, st.prev))
    }) else { return };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        close();
        unsafe {
            if !prev.0.is_null() {
                let _ = SetForegroundWindow(prev);
            }
        }
        return;
    }
    if target.pid == u32::MAX {
        close();
        post(Ev::CodexSend(text,target.title));
        return;
    }
    let term = if target.waiting { None } else { crate::src_claude::terminal_window(target.pid) };
    if let Some(h) = term {
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        }
    }
    close();
    let (prev_raw, term_raw) = (prev.0 as isize, term.map(|h| h.0 as isize).unwrap_or(0));
    spawn("reply", move || deliver(&text, &target, HWND(term_raw as _), HWND(prev_raw as _)));
}

fn deliver(text: &str, t: &Target, h: HWND, prev: HWND) {
    let pop = |s: &str| post(Ev::Pop(s.to_string()));
    if t.waiting {
        set_clipboard(text);
        pop("Claude is asking for permission. Answer it first. Message copied");
        return;
    }
    if h.0.is_null() {
        logm(&format!("reply: no terminal window for pid {}", t.pid));
        set_clipboard(text);
        pop("Couldn't find the terminal. Message copied, paste it with Ctrl+V");
        return;
    }
    unsafe {
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(120));
            if GetForegroundWindow() == h {
                break;
            }
            alt_tap();
            let _ = SetForegroundWindow(h);
        }
        if GetForegroundWindow() != h {
            logm(&format!("reply: terminal {:?} would not come to the front (front is {:?})", h, GetForegroundWindow()));
            set_clipboard(text);
            pop("Couldn't switch to the terminal. Message copied");
            return;
        }
        // the open tab must be this session: Claude Code names the terminal after it
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(h, &mut buf) as usize;
        let wt = from_wide(&buf[..n]).to_lowercase();
        let want = |s: &str| {
            let s: String = s.trim().to_lowercase().chars().take(24).collect();
            !s.is_empty() && wt.contains(&s)
        };
        // title unknown (very old session): accept a tab that Claude Code has named (it starts with its status mark)
        let claude_tab = t.title.is_empty() && wt.chars().next().map(|c| !c.is_ascii()).unwrap_or(false) && wt.chars().nth(1) == Some(' ');
        if !(want(&t.title) || want(&t.name) || claude_tab) {
            logm(&format!("reply: terminal title {:?} is not session {:?} / {:?}", wt, t.title, t.name));
            set_clipboard(text);
            pop("Another tab is open there. Message copied, switch tabs and press Ctrl+V");
            return;
        }
        type_text(text);
        std::thread::sleep(Duration::from_millis(60));
        key_tap(VK_RETURN);
        // let the terminal take the keys before handing focus back
        std::thread::sleep(Duration::from_millis(250 + text.len() as u64 / 4));
        if !prev.0.is_null() && prev != h {
            let _ = SetForegroundWindow(prev);
        }
    }
    pop("Sent to Claude");
}

fn type_text(s: &str) {
    let mut v: Vec<INPUT> = vec![];
    for u in s.encode_utf16() {
        for up in [false, true] {
            let mut i = INPUT { r#type: INPUT_KEYBOARD, ..Default::default() };
            i.Anonymous.ki = KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: u, dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() };
            v.push(i);
        }
    }
    for chunk in v.chunks(64) {
        unsafe {
            SendInput(chunk, std::mem::size_of::<INPUT>() as i32);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn key_tap(vk: VIRTUAL_KEY) {
    let mut a = [INPUT { r#type: INPUT_KEYBOARD, ..Default::default() }, INPUT { r#type: INPUT_KEYBOARD, ..Default::default() }];
    a[0].Anonymous.ki = KEYBDINPUT { wVk: vk, ..Default::default() };
    a[1].Anonymous.ki = KEYBDINPUT { wVk: vk, dwFlags: KEYEVENTF_KEYUP, ..Default::default() };
    unsafe {
        SendInput(&a, std::mem::size_of::<INPUT>() as i32);
    }
}
fn alt_tap() {
    key_tap(VK_MENU);
}

pub fn set_clipboard(s: &str) {
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        let w: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        if let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(hg) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(hg);
                if SetClipboardData(13 /* CF_UNICODETEXT */, HANDLE(hg.0)).is_err() {
                    let _ = GlobalFree(hg);
                }
            }
        }
        let _ = CloseClipboard();
    }
}

extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_CTLCOLOREDIT => {
                let hdc = HDC(w.0 as _);
                SetTextColor(hdc, COLORREF(0x00ffffff));
                SetBkColor(hdc, COLORREF(BG));
                let b = ST.with(|s| s.borrow().as_ref().map(|st| st.brush)).unwrap_or_default();
                return LRESULT(b.0 as isize);
            }
            WM_ERASEBKGND => {
                let mut rc = RECT::default();
                let _ = GetClientRect(h, &mut rc);
                let b = ST.with(|s| s.borrow().as_ref().map(|st| st.brush)).unwrap_or_default();
                FillRect(HDC(w.0 as _), &rc, b);
                return LRESULT(1);
            }
            WM_PAINT => {
                // Match the island send button for the active chat.
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(h, &mut rc);
                let r = (rc.bottom - rc.top) / 2 - 4;
                let cx = rc.right - r - 6;
                let cy = (rc.bottom - rc.top) / 2;
                let codex = ST.with(|s| s.borrow().as_ref().is_some_and(|st| st.target.pid == u32::MAX));
                let br = CreateSolidBrush(COLORREF(if codex { 0x00ffd264 } else { 0x005777d9 }));
                let old = SelectObject(dc, br);
                let pen = CreatePen(PS_NULL, 0, COLORREF(0));
                let oldp = SelectObject(dc, pen);
                let _ = Ellipse(dc, cx - r, cy - r, cx + r, cy + r);
                SelectObject(dc, old);
                SelectObject(dc, oldp);
                let _ = DeleteObject(br);
                let _ = DeleteObject(pen);
                let wp = CreatePen(PS_SOLID, 2, COLORREF(0x00ffffff));
                let oldp = SelectObject(dc, wp);
                let k = r / 2;
                let _ = MoveToEx(dc, cx, cy + k, None);
                let _ = LineTo(dc, cx, cy - k);
                let _ = MoveToEx(dc, cx - k + 1, cy - 1, None);
                let _ = LineTo(dc, cx, cy - k);
                let _ = LineTo(dc, cx + k - 1, cy - 1);
                SelectObject(dc, oldp);
                let _ = DeleteObject(wp);
                let _ = EndPaint(h, &ps);
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                // the send arrow
                let mut rc = RECT::default();
                let _ = GetClientRect(h, &mut rc);
                let x = (l.0 & 0xFFFF) as i16 as i32;
                if x > rc.right - (rc.bottom - rc.top) - 4 {
                    send();
                }
                return LRESULT(0);
            }
            WM_ACTIVATE => {
                if (w.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    // clicked somewhere else: drop the box (the message is kept nowhere; nothing was sent)
                    let me = ST.with(|s| s.borrow().as_ref().map(|st| st.win == h).unwrap_or(false));
                    if me {
                        let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
            }
            WM_CLOSE => {
                let me = ST.with(|s| s.borrow().as_ref().map(|st| st.win == h).unwrap_or(false));
                if me {
                    close();
                } else {
                    let _ = DestroyWindow(h);
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}
