// Master volume + default output device, via Core Audio callbacks (no polling).
// Replaces vol.ps1, which polled every 120 ms.
use crate::model::{post, Ev};
use windows::core::*;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;

#[implement(IAudioEndpointVolumeCallback)]
struct VolCb;
impl IAudioEndpointVolumeCallback_Impl for VolCb_Impl {
    fn OnNotify(&self, p: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        unsafe {
            if let Some(d) = p.as_ref() {
                post(Ev::Vol { vol: (d.fMasterVolume * 100.0).round() as u32, mute: d.bMuted.as_bool() });
            }
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DevCb;
impl IMMNotificationClient_Impl for DevCb_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _s: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _id: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            post(Ev::AudioDefaultChanged);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _k: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

pub struct Audio {
    en: IMMDeviceEnumerator,
    vol: Option<IAudioEndpointVolume>,
    cb: IAudioEndpointVolumeCallback,
    _nc: IMMNotificationClient,
    pub dev_id: String,
    pub dev_name: String,
}

impl Audio {
    pub fn new() -> Option<Audio> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let nc: IMMNotificationClient = DevCb.into();
            let _ = en.RegisterEndpointNotificationCallback(&nc);
            let mut a = Audio { en, vol: None, cb: VolCb.into(), _nc: nc, dev_id: String::new(), dev_name: String::new() };
            a.attach();
            Some(a)
        }
    }
    /// (re)binds to the default output device; returns true when it is a different device
    pub fn attach(&mut self) -> bool {
        unsafe {
            if let Some(v) = self.vol.take() {
                let _ = v.UnregisterControlChangeNotify(&self.cb);
            }
            let Ok(dev) = self.en.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return false };
            let id = dev.GetId().ok().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                s
            });
            if let Ok(v) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                let _ = v.RegisterControlChangeNotify(&self.cb);
                self.vol = Some(v);
            }
            let mut name = String::from("Audio device");
            if let Ok(store) = dev.OpenPropertyStore(STGM_READ) {
                if let Ok(pv) = store.GetValue(&PKEY_Device_FriendlyName) {
                    if let Ok(s) = PropVariantToStringAlloc(&pv) {
                        name = s.to_string().unwrap_or(name);
                        CoTaskMemFree(Some(s.0 as _));
                    }
                }
            }
            let id = id.unwrap_or_default();
            let changed = id != self.dev_id;
            self.dev_id = id;
            self.dev_name = name;
            changed
        }
    }
    pub fn state(&self) -> Option<(u32, bool)> {
        unsafe {
            let v = self.vol.as_ref()?;
            let l = v.GetMasterVolumeLevelScalar().ok()?;
            let m = v.GetMute().ok()?;
            Some(((l * 100.0).round() as u32, m.as_bool()))
        }
    }
    /// d = 0 toggles mute, otherwise moves the volume by d percent (and unmutes)
    pub fn step(&self, d: i32) {
        unsafe {
            let Some(v) = &self.vol else { return };
            let g = GUID::zeroed();
            if d == 0 {
                let m = v.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                let _ = v.SetMute(!m, &g);
                return;
            }
            if v.GetMute().map(|b| b.as_bool()).unwrap_or(false) {
                let _ = v.SetMute(false, &g);
            }
            let cur = v.GetMasterVolumeLevelScalar().unwrap_or(0.0);
            // snap to whole steps so 2% steps land on even numbers like Windows does
            let pct = ((cur * 100.0).round() as i32 + d).clamp(0, 100);
            let _ = v.SetMasterVolumeLevelScalar(pct as f32 / 100.0, &g);
        }
    }
}
