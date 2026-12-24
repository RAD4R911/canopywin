// Checks what is typed into the music lock against the Windows account itself. Nothing is stored, so there is nothing to
// keep in step: change the password in Windows and the next unlock wants the new one.
use crate::util::*;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Threading::*;

/// Wrong tries before the real Windows lock takes over (Windows itself blocks an account after more).
pub const TRIES: u32 = 5;
const MAX: usize = 127; // Windows' own limit

/// Typed text (UTF-16) that is wiped when it goes. It never reallocates, so no copies stay behind in memory.
pub struct Secret(Vec<u16>);
impl Secret {
    pub fn new() -> Secret {
        Secret(Vec::with_capacity(MAX + 1))
    }
    pub fn push(&mut self, unit: u16) {
        if self.0.len() < MAX {
            self.0.push(unit);
        }
    }
    pub fn pop(&mut self) {
        let low = self.0.last().is_some_and(|u| (0xDC00..0xE000).contains(u));
        for _ in 0..if low { 2 } else { 1 } {
            if let Some(l) = self.0.last_mut() {
                unsafe { std::ptr::write_volatile(l, 0) };
                self.0.pop();
            }
        }
    }
    pub fn clear(&mut self) {
        for u in self.0.iter_mut() {
            unsafe { std::ptr::write_volatile(u, 0) };
        }
        self.0.clear();
    }
    /// characters, for the dots
    pub fn count(&self) -> usize {
        self.0.iter().filter(|u| !(0xDC00..0xE000).contains(*u)).count()
    }
    /// hands the text over and leaves an empty one
    pub fn take(&mut self) -> Secret {
        std::mem::replace(self, Secret::new())
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Answer {
    Right,
    Wrong,
    /// Windows has something to say itself (account blocked, password expired...): over to its own screen
    Windows(u32),
}

/// this user's account name and domain, from the process token
fn account() -> Option<(Vec<u16>, Vec<u16>)> {
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut buf = [0u64; 32]; // aligned for TOKEN_USER
        let mut n = 0u32;
        let r = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as *mut _), std::mem::size_of_val(&buf) as u32, &mut n);
        let _ = CloseHandle(tok);
        r.ok()?;
        let sid = (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid;
        let (mut name, mut dom) = (vec![0u16; 257], vec![0u16; 257]);
        let (mut nl, mut dl) = (257u32, 257u32);
        let mut kind = SID_NAME_USE::default();
        LookupAccountSidW(PCWSTR::null(), sid, PWSTR(name.as_mut_ptr()), &mut nl, PWSTR(dom.as_mut_ptr()), &mut dl, &mut kind).ok()?;
        Some((name, dom))
    }
}

fn ask(name: &[u16], dom: &[u16], pw: &mut Secret) -> Answer {
    pw.0.push(0); // fits: one more than MAX was set aside
    let mut tok = HANDLE::default();
    let r = unsafe { LogonUserW(PCWSTR(name.as_ptr()), PCWSTR(dom.as_ptr()), PCWSTR(pw.0.as_ptr()), LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, &mut tok) };
    pw.clear();
    match r {
        Ok(()) => {
            unsafe {
                let _ = CloseHandle(tok);
            }
            Answer::Right
        }
        Err(e) => judge(WIN32_ERROR::from_error(&e).unwrap_or(ERROR_LOGON_FAILURE)),
    }
}
fn judge(e: WIN32_ERROR) -> Answer {
    match e {
        ERROR_LOGON_FAILURE => Answer::Wrong,
        // only a completed logon opens the view; anything unusual is for Windows' own screen
        e => Answer::Windows(e.0),
    }
}

/// Takes a moment: not for the UI thread.
pub fn check(mut pw: Secret) -> Answer {
    if crate::lock::dry() {
        // practice never tries the real account (wrong tries count towards Windows blocking it)
        let word: Vec<u16> = "Kite-7é".encode_utf16().collect();
        return if pw.0 == word { Answer::Right } else { Answer::Wrong };
    }
    match account() {
        Some((n, d)) => ask(&n, &d, &mut pw),
        None => Answer::Windows(0),
    }
}

/// the first letters of the keyboard language in use, when there is more than one to choose from
pub fn layout() -> Option<String> {
    use windows::Win32::Globalization::LCIDToLocaleName;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        if GetKeyboardLayoutList(None) < 2 {
            return None;
        }
        let id = GetKeyboardLayout(0).0 as usize as u32 & 0xFFFF;
        let mut b = [0u16; 85];
        LCIDToLocaleName(id, Some(&mut b), 0);
        from_wide(&b).split('-').next().filter(|s| !s.is_empty()).map(|s| s.to_uppercase())
    }
}
pub fn next_layout() {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        let _ = ActivateKeyboardLayout(HKL(1 as _), KLF_SETFORPROCESS); // 1 = the next one
    }
}
pub fn caps() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe { GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn secret(s: &str) -> Secret {
        let mut x = Secret::new();
        s.encode_utf16().for_each(|u| x.push(u));
        x
    }
    #[test]
    fn typing_and_erasing() {
        let mut s = secret("aé😀");
        assert_eq!(s.count(), 3);
        s.pop();
        assert_eq!((s.count(), s.0.len()), (2, 2));
        let at = s.0.as_ptr();
        (0..500).for_each(|_| s.push(65));
        assert_eq!((s.0.len(), s.0.as_ptr()), (MAX, at)); // capped, never moved
        let t = s.take();
        assert_eq!((s.count(), t.count()), (0, MAX));
        s.pop();
    }
    #[test]
    fn windows_does_the_checking() {
        // a name that doesn't exist, so no real account collects a failed try
        let (n, d) = (wide("canopy-no-such-user"), wide("."));
        assert_eq!(ask(&n, &d, &mut secret("anything")), Answer::Wrong);
        assert!(account().is_some_and(|(n, d)| n[0] != 0 && d[0] != 0));
    }
    #[test]
    fn answers() {
        assert_eq!(judge(ERROR_LOGON_FAILURE), Answer::Wrong);
        assert_eq!(judge(ERROR_ACCOUNT_RESTRICTION), Answer::Windows(1327));
        assert_eq!(judge(ERROR_ACCOUNT_LOCKED_OUT), Answer::Windows(1909));
    }
}
