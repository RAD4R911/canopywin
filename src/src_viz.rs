// Music visualizer: the 4 bars next to the album art follow what you're actually hearing.
// WASAPI loopback-captures the default output device, a 1024-point FFT splits it into
// bass / low-mid / high-mid / treble, and each band is levelled in dB against its own recent peak,
// so quiet and loud songs both move. Only runs while music is playing.

use crate::util::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

static BANDS: [AtomicU32; 4] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
static ON: AtomicBool = AtomicBool::new(false);
static OPEN: AtomicBool = AtomicBool::new(false); // capture is running
static FAILED: AtomicBool = AtomicBool::new(false); // loopback capture can't be opened on this PC

pub fn set_active(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// band levels 0..1 (bass first). While the capture is starting this is all zeros (flat bars that then
/// rise with the music) - never the fake animation, which looked out of sync. None only if capture can't work.
pub fn bands() -> Option<[f32; 4]> {
    if FAILED.load(Ordering::Relaxed) && !OPEN.load(Ordering::Relaxed) {
        return None;
    }
    if !ON.load(Ordering::Relaxed) || !OPEN.load(Ordering::Relaxed) {
        return Some([0.0; 4]);
    }
    Some(std::array::from_fn(|i| f32::from_bits(BANDS[i].load(Ordering::Relaxed))))
}

const N: usize = 1024;
// band edges in Hz
const EDGES: [(f32, f32); 4] = [(35.0, 160.0), (160.0, 700.0), (700.0, 3000.0), (3000.0, 12000.0)];
const RANGE_DB: f32 = 30.0; // a full bar spans this many dB below the band's recent peak
const FLOOR_DB: f32 = 8.0; // the reference never drops below this, so near-silence stays low instead of being amplified
const FALL_DB_S: f32 = 6.0; // how fast the reference peak relaxes (dB per second)

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let a = -2.0 * std::f32::consts::PI / len as f32;
        let (ws, wc) = a.sin_cos();
        for i in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (ur, ui) = (re[i + k], im[i + k]);
                let (xr, xi) = (re[i + k + len / 2], im[i + k + len / 2]);
                let (vr, vi) = (xr * cr - xi * ci, xr * ci + xi * cr);
                re[i + k] = ur + vr;
                im[i + k] = ui + vi;
                re[i + k + len / 2] = ur - vr;
                im[i + k + len / 2] = ui - vi;
                let t = cr * wc - ci * ws;
                ci = cr * ws + ci * wc;
                cr = t;
            }
        }
        len <<= 1;
    }
}

struct Cap {
    client: IAudioClient,
    cap: IAudioCaptureClient,
    ch: usize,
    rate: f32,
    float: bool,
    dev: String, // endpoint id, to notice when the default output changes
}
impl Drop for Cap {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

fn dev_id(dev: &IMMDevice) -> Option<String> {
    unsafe {
        let id = dev.GetId().ok()?;
        let s = id.to_string().ok();
        CoTaskMemFree(Some(id.0 as _));
        s
    }
}

fn default_dev() -> Option<IMMDevice> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        en.GetDefaultAudioEndpoint(eRender, eConsole).ok()
    }
}

fn open() -> Option<Cap> {
    unsafe {
        let dev = default_dev()?;
        let id = dev_id(&dev).unwrap_or_default();
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
        let fmt = client.GetMixFormat().ok()?;
        let f = *fmt;
        let ch = f.nChannels as usize;
        let rate = f.nSamplesPerSec as f32;
        // shared-mode mix formats are float32 (tag 3, or EXTENSIBLE with 32 bits); 16-bit PCM handled too
        let float = f.wFormatTag == 3 || (f.wFormatTag == 0xFFFE && f.wBitsPerSample == 32);
        let ok16 = f.wBitsPerSample == 16;
        let r = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 200_000, 0, fmt, None);
        CoTaskMemFree(Some(fmt as *const _ as _));
        r.ok()?;
        if !(float || ok16) || ch == 0 {
            return None;
        }
        let cap: IAudioCaptureClient = client.GetService().ok()?;
        client.Start().ok()?;
        Some(Cap { client, cap, ch, rate, float, dev: id })
    }
}

fn publish(lvl: &[f32; 4]) {
    for b in 0..4 {
        BANDS[b].store(lvl[b].to_bits(), Ordering::Relaxed);
    }
}

pub fn start() {
    spawn("viz", || {
        let mut cap: Option<Cap> = None;
        let mut ring = vec![0f32; N];
        let mut pos = 0usize;
        let mut lvl = [0f32; 4];
        let mut peak_db = [FLOOR_DB; 4];
        let mut last_fft = Instant::now();
        let mut last_pkt = Instant::now();
        let mut opened_at = Instant::now();
        let mut reopen_at = Instant::now();
        let mut dev_check = Instant::now();
        let mut fails = 0u32;
        let raw = std::env::var_os("CANOPY_VIZ_RAW").is_some();
        let win: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (N - 1) as f32).cos()).collect();
        loop {
            if !ON.load(Ordering::Relaxed) {
                if cap.take().is_some() {
                    OPEN.store(false, Ordering::Relaxed);
                }
                lvl = [0.0; 4];
                publish(&lvl);
                std::thread::sleep(Duration::from_millis(60)); // react quickly when music starts
                continue;
            }
            // follow the default output device with a cheap id check (reopening blindly glitches the bars)
            if cap.is_some() && dev_check.elapsed() > Duration::from_secs(3) {
                dev_check = Instant::now();
                let now_id = default_dev().and_then(|d| dev_id(&d));
                if now_id.is_some() && now_id.as_deref() != cap.as_ref().map(|c| c.dev.as_str()) {
                    cap = None;
                }
            }
            if cap.is_none() {
                OPEN.store(false, Ordering::Relaxed);
                if Instant::now() < reopen_at {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                cap = open();
                if cap.is_none() {
                    fails += 1;
                    if fails >= 2 {
                        FAILED.store(true, Ordering::Relaxed);
                    }
                    if fails == 1 {
                        logm("viz: couldn't open loopback capture");
                    }
                    reopen_at = Instant::now() + Duration::from_secs(3);
                    continue;
                }
                fails = 0;
                FAILED.store(false, Ordering::Relaxed);
                // fresh start: no stale audio, bars rise from zero
                ring.iter_mut().for_each(|x| *x = 0.0);
                lvl = [0.0; 4];
                peak_db = [FLOOR_DB; 4];
                opened_at = Instant::now();
                last_pkt = Instant::now();
                dev_check = Instant::now();
                OPEN.store(true, Ordering::Relaxed);
            }
            let c = cap.as_ref().unwrap();
            let mut broken = false;
            unsafe {
                loop {
                    let n = match c.cap.GetNextPacketSize() {
                        Ok(n) => n,
                        Err(_) => {
                            broken = true;
                            break;
                        }
                    };
                    if n == 0 {
                        break;
                    }
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    if c.cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() {
                        broken = true;
                        break;
                    }
                    let silent = flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null();
                    for fi in 0..frames as usize {
                        let mut s = 0f32;
                        if !silent {
                            for chn in 0..c.ch {
                                let k = fi * c.ch + chn;
                                s += if c.float { *(data as *const f32).add(k) } else { *(data as *const i16).add(k) as f32 / 32768.0 };
                            }
                            s /= c.ch as f32;
                        }
                        ring[pos] = if s.is_finite() { s } else { 0.0 };
                        pos = (pos + 1) % N;
                    }
                    let _ = c.cap.ReleaseBuffer(frames);
                    last_pkt = Instant::now();
                }
            }
            if broken {
                // device unplugged / format changed: reopen shortly
                cap = None;
                reopen_at = Instant::now() + Duration::from_millis(500);
                continue;
            }
            // Windows stops sending loopback packets during silence (pause, gaps between songs):
            // treat that as silence, otherwise the last bit of audio keeps the bars frozen
            if last_pkt.elapsed() > Duration::from_millis(120) {
                ring.iter_mut().for_each(|x| *x = 0.0);
            }
            let rate = cap.as_ref().map(|c| c.rate).unwrap_or(48000.0);
            let dt = last_fft.elapsed().as_secs_f32();
            if dt >= 0.03 {
                last_fft = Instant::now();
                let mut re: Vec<f32> = (0..N).map(|i| ring[(pos + i) % N] * win[i]).collect();
                let mut im = vec![0f32; N];
                fft(&mut re, &mut im);
                let hz = rate / N as f32;
                // ease in over the first half second so starting a song doesn't slam every bar to the top
                let warm = (opened_at.elapsed().as_secs_f32() / 0.5).min(1.0);
                let mut dbs = [0f32; 4];
                for (b, (lo, hi)) in EDGES.iter().enumerate() {
                    let (a, z) = (((lo / hz) as usize).max(1), ((hi / hz) as usize).min(N / 2 - 1));
                    let mut e = 0f32;
                    for k in a..=z {
                        e += re[k] * re[k] + im[k] * im[k];
                    }
                    let mag = (e / (z - a + 1) as f32).sqrt();
                    let db = 20.0 * (mag + 1e-6).log10();
                    dbs[b] = db;
                    peak_db[b] = (peak_db[b] - FALL_DB_S * dt).max(db).max(FLOOR_DB);
                    let v = ((db - (peak_db[b] - RANGE_DB)) / RANGE_DB).clamp(0.0, 1.0).powf(1.6) * warm;
                    lvl[b] = if v > lvl[b] { lvl[b] + (v - lvl[b]) * 0.6 } else { lvl[b] + (v - lvl[b]) * 0.22 };
                }
                publish(&lvl);
                if raw {
                    eprintln!("db {:6.1} {:6.1} {:6.1} {:6.1}  lvl {:.2} {:.2} {:.2} {:.2}", dbs[0], dbs[1], dbs[2], dbs[3], lvl[0], lvl[1], lvl[2], lvl[3]);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}
