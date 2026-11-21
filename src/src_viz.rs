// Music visualizer: the 4 bars next to the album art follow what you're actually hearing.
// WASAPI loopback-captures the default output device, a 1024-point FFT splits it into
// bass / low-mid / high-mid / treble, and each band auto-levels so quiet and loud songs both move.
// Only runs while music is playing; otherwise the thread sleeps and holds no audio client.

use crate::util::*;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

static BANDS: [AtomicU32; 4] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
static ON: AtomicBool = AtomicBool::new(false);
static FRESH: AtomicI64 = AtomicI64::new(0); // now_ms of the last analysed audio

pub fn set_active(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// band levels 0..1 (bass first), or None when there's no live audio to show
pub fn bands() -> Option<[f32; 4]> {
    if !ON.load(Ordering::Relaxed) || now_ms() - FRESH.load(Ordering::Relaxed) > 400 {
        return None;
    }
    Some(std::array::from_fn(|i| f32::from_bits(BANDS[i].load(Ordering::Relaxed))))
}

const N: usize = 1024;
// band edges in Hz
const EDGES: [(f32, f32); 4] = [(35.0, 160.0), (160.0, 700.0), (700.0, 3000.0), (3000.0, 12000.0)];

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
}
impl Drop for Cap {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

fn open() -> Option<Cap> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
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
        Some(Cap { client, cap, ch, rate, float })
    }
}

pub fn start() {
    spawn("viz", || {
        let mut cap: Option<Cap> = None;
        let mut ring = vec![0f32; N];
        let mut pos = 0usize;
        let mut lvl = [0f32; 4];
        let mut peak = [1e-4f32; 4]; // per-band auto gain
        let mut last_fft = Instant::now();
        let mut reopen_at = Instant::now();
        let mut bound_at = Instant::now();
        let win: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (N - 1) as f32).cos()).collect();
        loop {
            if !ON.load(Ordering::Relaxed) {
                cap = None;
                for b in &BANDS {
                    b.store(0, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }
            // (re)open, and follow default-device changes every 10 s
            if cap.is_some() && bound_at.elapsed() > Duration::from_secs(10) {
                cap = None;
            }
            if cap.is_none() {
                if Instant::now() < reopen_at {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                cap = open();
                bound_at = Instant::now();
                if cap.is_none() {
                    logm("viz: couldn't open loopback capture");
                }
                if cap.is_none() {
                    reopen_at = Instant::now() + Duration::from_secs(3);
                    continue;
                }
            }
            let c = cap.as_ref().unwrap();
            let mut got = false;
            unsafe {
                loop {
                    let n = match c.cap.GetNextPacketSize() {
                        Ok(n) => n,
                        Err(_) => {
                            cap = None;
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
                        cap = None;
                        break;
                    }
                    let silent = flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
                    for fi in 0..frames as usize {
                        let mut s = 0f32;
                        if !silent {
                            for chn in 0..c.ch {
                                let k = fi * c.ch + chn;
                                s += if c.float { *(data as *const f32).add(k) } else { *(data as *const i16).add(k) as f32 / 32768.0 };
                            }
                            s /= c.ch as f32;
                        }
                        ring[pos] = s;
                        pos = (pos + 1) % N;
                    }
                    let _ = c.cap.ReleaseBuffer(frames);
                    got = true;
                }
            }
            let Some(c) = cap.as_ref() else { continue };
            if got {
                FRESH.store(now_ms(), Ordering::Relaxed);
            }
            if last_fft.elapsed() >= Duration::from_millis(30) {
                last_fft = Instant::now();
                let mut re: Vec<f32> = (0..N).map(|i| ring[(pos + i) % N] * win[i]).collect();
                let mut im = vec![0f32; N];
                fft(&mut re, &mut im);
                let hz = c.rate / N as f32;
                for (b, (lo, hi)) in EDGES.iter().enumerate() {
                    let (a, z) = (((lo / hz) as usize).max(1), ((hi / hz) as usize).min(N / 2 - 1));
                    let mut e = 0f32;
                    for k in a..=z {
                        e += re[k] * re[k] + im[k] * im[k];
                    }
                    let mag = (e / (z - a + 1) as f32).sqrt();
                    // auto gain: track a slowly-decaying peak per band
                    peak[b] = (peak[b] * 0.995).max(mag).max(1e-4);
                    let v = (mag / peak[b]).clamp(0.0, 1.0).powf(1.4);
                    lvl[b] = if v > lvl[b] { lvl[b] + (v - lvl[b]) * 0.75 } else { lvl[b] * 0.80 };
                    BANDS[b].store(lvl[b].to_bits(), Ordering::Relaxed);
                }
                if std::env::var_os("CANOPY_DEBUG").is_some() && now_ms() % 3000 < 30 {
                    logm(&format!("viz: {:.2} {:.2} {:.2} {:.2}", lvl[0], lvl[1], lvl[2], lvl[3]));
                }
            }
            std::thread::sleep(Duration::from_millis(12));
        }
    });
}
