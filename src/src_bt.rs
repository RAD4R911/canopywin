// Connected Bluetooth devices + battery, with connect / disconnect / low-battery pop-ups.
// Battery sources, in order: Windows' own battery property on the device nodes, BLE GATT Battery Service,
// AirPods/Beats broadcast. Same logic as bt.ps1, without launching PowerShell every 8 seconds.
use crate::model::*;
use crate::util::*;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Devices::Bluetooth::Advertisement::*;
use windows::Devices::Bluetooth::GenericAttributeProfile::*;
use windows::Devices::Bluetooth::*;
use windows::Devices::Enumeration::*;
use windows::Foundation::Collections::IIterable;
use windows::Foundation::*;
use windows::Storage::Streams::DataReader;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;

fn wait<T: RuntimeType + 'static>(op: IAsyncOperation<T>, ms: u64) -> Option<T> {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        match op.Status().ok()? {
            AsyncStatus::Completed => return op.GetResults().ok(),
            AsyncStatus::Started => {
                if Instant::now() > end {
                    let _ = op.Cancel();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            _ => return None,
        }
    }
}

fn connected() -> Vec<(String, Option<String>)> {
    let aqs = h(r#"(System.Devices.Aep.ProtocolId:="{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}" OR System.Devices.Aep.ProtocolId:="{bb7bb05e-5972-42b5-94fc-76eaa7084d49}") AND System.Devices.Aep.IsConnected:=System.StructuredQueryType.Boolean#True"#);
    let props: IIterable<HSTRING> = match vec![h("System.Devices.Aep.DeviceAddress"), h("System.Devices.Aep.IsConnected")].try_into() {
        Ok(p) => p,
        Err(_) => return vec![],
    };
    let Ok(op) = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&aqs, &props, DeviceInformationKind::AssociationEndpoint) else { return vec![] };
    let Some(col) = wait(op, 8000) else { return vec![] };
    let mut out: Vec<(String, Option<String>)> = vec![];
    for d in col {
        let name = d.Name().map(|h| h.to_string()).unwrap_or_default();
        if name.is_empty() || out.iter().any(|(n, _)| *n == name) {
            continue;
        }
        let mac = d
            .Properties()
            .and_then(|p| p.Lookup(&h("System.Devices.Aep.DeviceAddress")))
            .and_then(|v| v.cast::<IPropertyValue>())
            .and_then(|v| v.GetString())
            .ok()
            .map(|s| s.to_string().chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_uppercase())
            .filter(|s| s.len() == 12);
        out.push((name, mac));
    }
    out
}

fn device_ids() -> Vec<String> {
    unsafe {
        let mut len = 0u32;
        if CM_Get_Device_ID_List_SizeW(&mut len, PCWSTR::null(), CM_GETIDLIST_FILTER_PRESENT) != CR_SUCCESS || len == 0 {
            return vec![];
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_ID_ListW(PCWSTR::null(), &mut buf, CM_GETIDLIST_FILTER_PRESENT) != CR_SUCCESS {
            return vec![];
        }
        buf.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

fn pnp_battery(ids: &[String], mac: &str) -> Option<u32> {
    let key = DEVPROPKEY { fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5), pid: 2 };
    for id in ids.iter().filter(|i| i.to_uppercase().contains(mac)) {
        unsafe {
            let w = wide(id);
            let mut inst = 0u32;
            if CM_Locate_DevNodeW(&mut inst, PCWSTR(w.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                continue;
            }
            let mut ty = DEVPROPTYPE(0);
            let mut buf = [0u8; 8];
            let mut size = buf.len() as u32;
            if CM_Get_DevNode_PropertyW(inst, &key, &mut ty, Some(buf.as_mut_ptr()), &mut size, 0) == CR_SUCCESS && size >= 1 {
                let v = buf[0] as u32;
                if v <= 100 {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn gatt_battery(mac: &str) -> Option<u32> {
    let addr = u64::from_str_radix(mac, 16).ok()?;
    let dev = wait(BluetoothLEDevice::FromBluetoothAddressAsync(addr).ok()?, 5000)?;
    let r = (|| {
        let sv = wait(dev.GetGattServicesForUuidAsync(GUID::from_u128(0x0000180f_0000_1000_8000_00805f9b34fb)).ok()?, 5000)?;
        let svc = sv.Services().ok()?.GetAt(0).ok()?;
        let ch = wait(svc.GetCharacteristicsForUuidAsync(GUID::from_u128(0x00002a19_0000_1000_8000_00805f9b34fb)).ok()?, 5000)?;
        let c = ch.Characteristics().ok()?.GetAt(0).ok()?;
        let rd = wait(c.ReadValueAsync().ok()?, 5000)?;
        let v = DataReader::FromBuffer(&rd.Value().ok()?).ok()?.ReadByte().ok()? as u32;
        let _ = svc.Close();
        (v <= 100).then_some(v)
    })();
    let _ = dev.Close();
    r
}

/// AirPods / Beats broadcast their battery in Apple's BLE advertisement (company 0x004C, type 0x07)
fn airpods_battery() -> Option<u32> {
    let w = BluetoothLEAdvertisementWatcher::new().ok()?;
    let _ = w.SetScanningMode(BluetoothLEScanningMode::Active);
    let best: Arc<Mutex<(i16, i32)>> = Arc::new(Mutex::new((-999, -1)));
    let b2 = best.clone();
    let tok = w
        .Received(&TypedEventHandler::new(move |_, a: &Option<BluetoothLEAdvertisementReceivedEventArgs>| {
            let Some(a) = a else { return Ok(()) };
            let rssi = a.RawSignalStrengthInDBm()?;
            for md in a.Advertisement()?.ManufacturerData()? {
                if md.CompanyId()? != 0x4C {
                    continue;
                }
                let buf = md.Data()?;
                let n = buf.Length()? as usize;
                let mut bytes = vec![0u8; n];
                DataReader::FromBuffer(&buf)?.ReadBytes(&mut bytes)?;
                if n >= 8 && bytes[0] == 0x07 {
                    let p: Vec<u8> = [bytes[6] >> 4, bytes[6] & 15].into_iter().filter(|x| *x <= 10).collect();
                    if let Some(m) = p.iter().min() {
                        let mut g = b2.lock().unwrap();
                        if rssi > g.0 {
                            *g = (rssi, *m as i32 * 10);
                        }
                    }
                }
            }
            Ok(())
        }))
        .ok()?;
    w.Start().ok()?;
    std::thread::sleep(Duration::from_secs(5));
    let _ = w.Stop();
    let _ = w.RemoveReceived(tok);
    let g = *best.lock().unwrap();
    (g.1 >= 0 && g.0 > -80).then_some(g.1 as u32)
}

fn has_radio() -> bool {
    use windows::Devices::Radios::*;
    Radio::GetRadiosAsync().and_then(|o| o.get()).map(|rs| rs.into_iter().any(|r| r.Kind().map(|k| k == RadioKind::Bluetooth).unwrap_or(false))).unwrap_or(false)
}

pub fn start() {
    spawn("bt", || {
        let mut prev: Option<HashSet<String>> = None;
        let mut lvl: HashMap<String, Option<u32>> = HashMap::new();
        let mut known: HashMap<String, u32> = HashMap::new();
        let mut last_full = Instant::now() - Duration::from_secs(3600);
        let mut sig = String::new();
        loop {
            if !has_radio() {
                std::thread::sleep(Duration::from_secs(60));
                continue;
            }
            let need_full = last_full.elapsed() > Duration::from_secs(45) && (prev.is_none() || lvl.values().any(|v| v.is_none()) || lvl.is_empty());
            if need_full {
                last_full = Instant::now();
            }
            let devs = connected();
            let ids = if devs.is_empty() { vec![] } else { device_ids() };
            let mut list: Vec<BtDev> = vec![];
            for (name, mac) in &devs {
                let mut level = None;
                let mut src = String::new();
                if let Some(m) = mac {
                    if let Some(v) = pnp_battery(&ids, m) {
                        level = Some(v);
                        src = "pnp".into();
                    } else if need_full {
                        if let Some(v) = gatt_battery(m) {
                            level = Some(v);
                            src = "gatt".into();
                        }
                    }
                }
                list.push(BtDev { name: name.clone(), level, src });
            }
            if need_full {
                let ap: Vec<usize> = list.iter().enumerate().filter(|(_, d)| d.level.is_none() && (d.name.contains("AirPods") || d.name.contains("Beats"))).map(|(i, _)| i).collect();
                if !ap.is_empty() {
                    if let Some(v) = airpods_battery() {
                        for i in ap {
                            list[i].level = Some(v);
                            list[i].src = "adv".into();
                        }
                    }
                }
            }
            for d in list.iter_mut() {
                if d.level.is_none() && !need_full {
                    if let Some(k) = known.get(&d.name) {
                        d.level = Some(*k);
                    }
                }
                if let Some(v) = d.level {
                    known.insert(d.name.clone(), v);
                }
            }
            let names: HashSet<String> = list.iter().map(|d| d.name.clone()).collect();
            post(Ev::BtList(list.clone()));
            let s: String = {
                let mut v: Vec<String> = list.iter().map(|d| format!("{}{}", d.name, d.level.map(|l| format!(" {l}%")).unwrap_or_default())).collect();
                v.sort();
                v.join(", ")
            };
            if s != sig {
                sig = s;
                logm(&format!("bluetooth: {}", if sig.is_empty() { "none" } else { &sig }));
            }
            if let Some(p) = &prev {
                for d in list.iter().filter(|d| !p.contains(&d.name)) {
                    post(Ev::BtPop { name: d.name.clone(), level: d.level, gone: false, low: false });
                }
                for n in p.iter().filter(|n| !names.contains(*n)) {
                    post(Ev::BtPop { name: n.clone(), level: None, gone: true, low: false });
                }
                for d in &list {
                    let old = lvl.get(&d.name).copied().flatten();
                    if let Some(v) = d.level {
                        if v <= 20 && old.map(|o| o > 20).unwrap_or(true) {
                            post(Ev::BtPop { name: d.name.clone(), level: Some(v), gone: false, low: true });
                        } else if p.contains(&d.name) && lvl.get(&d.name).map(|o| o.is_none()).unwrap_or(false) {
                            post(Ev::BtPop { name: d.name.clone(), level: Some(v), gone: false, low: false });
                        }
                    }
                }
            }
            lvl = list.iter().map(|d| (d.name.clone(), d.level)).collect();
            prev = Some(names);
            std::thread::sleep(Duration::from_secs(8));
        }
    });
}
