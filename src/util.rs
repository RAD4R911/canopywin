// Small helpers shared by every module: wide strings, time, registry, logging.
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
pub fn h(s: &str) -> HSTRING {
    HSTRING::from(s)
}
pub fn from_wide(p: &[u16]) -> String {
    let n = p.iter().position(|&c| c == 0).unwrap_or(p.len());
    String::from_utf16_lossy(&p[..n])
}
pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}
/// FILETIME ticks (100 ns since 1601) -> unix ms
pub fn filetime_to_ms(ft: i64) -> i64 {
    ft / 10_000 - 11_644_473_600_000
}

pub fn temp_dir() -> PathBuf {
    std::env::temp_dir()
}
pub fn appdata() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into()))
}
pub fn data_dir() -> PathBuf {
    let d = appdata().join("CanopyWin");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn log(file: &str, msg: &str) {
    let p = temp_dir().join(file);
    if let Ok(m) = std::fs::metadata(&p) {
        if m.len() > 300_000 {
            let _ = std::fs::remove_file(&p);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{} {}", now_ms(), msg.trim());
    }
}
pub fn logm(msg: &str) {
    log("canopywin.log", msg)
}

// ---------- registry ----------
pub struct Key(pub HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
pub fn reg_open(root: HKEY, path: &str, write: bool) -> Option<Key> {
    let mut k = HKEY::default();
    let w = wide(path);
    let access = if write { KEY_READ | KEY_WRITE } else { KEY_READ };
    unsafe {
        if RegOpenKeyExW(root, PCWSTR(w.as_ptr()), 0, access, &mut k).is_ok() {
            Some(Key(k))
        } else {
            None
        }
    }
}
pub fn reg_subkeys(k: &Key) -> Vec<String> {
    let mut out = vec![];
    let mut i = 0u32;
    loop {
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let r = unsafe {
            RegEnumKeyExW(k.0, i, windows::core::PWSTR(buf.as_mut_ptr()), &mut len, None, windows::core::PWSTR::null(), None, None)
        };
        if r.is_err() {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
        i += 1;
    }
    out
}
pub fn reg_dword(k: &Key, name: &str) -> Option<u32> {
    let w = wide(name);
    let mut v = 0u32;
    let mut sz = 4u32;
    let mut ty = REG_VALUE_TYPE(0);
    unsafe {
        if RegQueryValueExW(k.0, PCWSTR(w.as_ptr()), None, Some(&mut ty), Some(&mut v as *mut u32 as *mut u8), Some(&mut sz)).is_ok() && ty == REG_DWORD {
            Some(v)
        } else {
            None
        }
    }
}
pub fn reg_qword(k: &Key, name: &str) -> Option<u64> {
    let w = wide(name);
    let mut v = 0u64;
    let mut sz = 8u32;
    let mut ty = REG_VALUE_TYPE(0);
    unsafe {
        if RegQueryValueExW(k.0, PCWSTR(w.as_ptr()), None, Some(&mut ty), Some(&mut v as *mut u64 as *mut u8), Some(&mut sz)).is_ok() && ty == REG_QWORD {
            Some(v)
        } else {
            None
        }
    }
}
pub fn reg_str(k: &Key, name: &str) -> Option<String> {
    let w = wide(name);
    let mut buf = vec![0u16; 2048];
    let mut sz = (buf.len() * 2) as u32;
    let mut ty = REG_VALUE_TYPE(0);
    unsafe {
        if RegQueryValueExW(k.0, PCWSTR(w.as_ptr()), None, Some(&mut ty), Some(buf.as_mut_ptr() as *mut u8), Some(&mut sz)).is_ok() && (ty == REG_SZ || ty == REG_EXPAND_SZ) {
            Some(from_wide(&buf[..(sz as usize / 2).min(buf.len())]))
        } else {
            None
        }
    }
}
pub fn reg_set_dword(k: &Key, name: &str, v: u32) -> bool {
    let w = wide(name);
    unsafe { RegSetValueExW(k.0, PCWSTR(w.as_ptr()), 0, REG_DWORD, Some(&v.to_le_bytes())).is_ok() }
}
pub fn reg_set_str(k: &Key, name: &str, v: &str) -> bool {
    let w = wide(name);
    let data = wide(v);
    let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2) };
    unsafe { RegSetValueExW(k.0, PCWSTR(w.as_ptr()), 0, REG_SZ, Some(bytes)).is_ok() }
}
pub fn reg_delete_value(k: &Key, name: &str) -> bool {
    let w = wide(name);
    unsafe { RegDeleteValueW(k.0, PCWSTR(w.as_ptr())).is_ok() }
}

// ---------- formatting ----------
pub fn fmt_ms(ms: i64) -> String {
    let s = (ms.max(0) / 1000) as i64;
    format!("{}:{:02}", s / 60, s % 60)
}
pub fn fmt_long(ms: i64) -> String {
    let s = (ms.max(0) / 1000) as i64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s % 60)
    } else {
        format!("{}:{:02}", m, s % 60)
    }
}
pub fn fmt_secs(s: f64) -> String {
    let s = s.max(0.0) as i64;
    format!("{}:{:02}", s / 60, s % 60)
}
pub fn fmt_size(b: f64) -> String {
    if b >= 1073741824.0 {
        format!("{:.2} GB", b / 1073741824.0)
    } else if b >= 1048576.0 {
        format!("{:.1} MB", b / 1048576.0)
    } else {
        format!("{} KB", (b / 1024.0).round() as i64)
    }
}

pub fn is_rtl(s: &str) -> bool {
    for c in s.chars() {
        let u = c as u32;
        if (0x0590..=0x08FF).contains(&u) || (0xFB1D..=0xFEFC).contains(&u) {
            return true;
        }
        if c.is_alphabetic() {
            return false;
        }
    }
    false
}

pub fn exe_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

pub fn com_init() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
}

pub fn spawn<F: FnOnce() + Send + 'static>(name: &str, f: F) {
    let n = name.to_string();
    let _ = std::thread::Builder::new().name(n.clone()).spawn(move || {
        com_init();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        if r.is_err() {
            logm(&format!("thread {} panicked", n));
        }
    });
}

#[allow(dead_code)]
pub fn last_err() -> String {
    unsafe { format!("{:?}", GetLastError()) }
}

/// the file can hold several zstd frames back to back (one per save); a torn last frame is skipped
pub fn decode(bytes: &[u8]) -> String {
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
