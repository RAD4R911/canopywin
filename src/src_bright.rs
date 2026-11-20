// Laptop panel brightness via WMI. Waits on WmiMonitorBrightnessEvent instead of polling.
// Replaces brightness.ps1 (a Get-CimInstance every 500 ms).
use crate::model::{post, Ev};
use windows::core::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Rpc::*;
use windows::Win32::System::Wmi::*;

fn connect() -> Option<IWbemServices> {
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let svc = loc.ConnectServer(&BSTR::from("root\\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None).ok()?;
        let _ = CoSetProxyBlanket(&svc, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE);
        Some(svc)
    }
}

fn read_prop(obj: &IWbemClassObject, name: &str) -> Option<u32> {
    unsafe {
        let mut v = VARIANT::default();
        let w = crate::util::wide(name);
        obj.Get(PCWSTR(w.as_ptr()), 0, &mut v, None, None).ok()?;
        u32::try_from(&v).ok().or_else(|| i32::try_from(&v).ok().map(|x| x as u32))
    }
}

fn current(svc: &IWbemServices) -> Option<u32> {
    unsafe {
        let en = svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from("SELECT CurrentBrightness FROM WmiMonitorBrightness"), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).ok()?;
        let mut objs = [None];
        let mut n = 0u32;
        let _ = en.Next(WBEM_INFINITE, &mut objs, &mut n);
        if n == 0 {
            return None;
        }
        read_prop(objs[0].as_ref()?, "CurrentBrightness")
    }
}

pub fn supported() -> bool {
    connect().and_then(|s| current(&s)).is_some()
}

pub fn start() {
    crate::util::spawn("bright", || unsafe {
        let Some(svc) = connect() else { return };
        if current(&svc).is_none() {
            return; // desktop monitor: nothing to show
        }
        let Ok(en) = svc.ExecNotificationQuery(&BSTR::from("WQL"), &BSTR::from("SELECT * FROM WmiMonitorBrightnessEvent"), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None) else {
            return;
        };
        let mut last = current(&svc);
        loop {
            let mut objs = [None];
            let mut n = 0u32;
            let hr = en.Next(WBEM_INFINITE, &mut objs, &mut n);
            if hr.is_err() {
                std::thread::sleep(std::time::Duration::from_secs(2));
                continue;
            }
            if n == 0 {
                continue;
            }
            if let Some(b) = objs[0].as_ref().and_then(|o| read_prop(o, "Brightness")) {
                if Some(b) != last {
                    last = Some(b);
                    post(Ev::Bright(b));
                }
            }
        }
    });
}
