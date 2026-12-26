//! Minimal DDC/CI access through the Windows DXVA2 API.
//!
//! No external crates: every Win32 entry point is imported straight from the system
//! DLLs with `raw-dylib`.

use std::ffi::c_void;
use std::fmt;

type Bool = i32;
type Hmonitor = *mut c_void;
type Hdc = *mut c_void;
type Handle = *mut c_void;
type Hkey = *mut c_void;
type Lparam = isize;

/// MCCS VCP codes used by the app.
pub const BRIGHTNESS: u32 = 0x10;
pub const CONTRAST: u32 = 0x12;
pub const RED_GAIN: u32 = 0x16;
pub const GREEN_GAIN: u32 = 0x18;
pub const BLUE_GAIN: u32 = 0x1A;
pub const VOLUME: u32 = 0x62;

const KEY_READ: u32 = 0x20019;
const KEY_WOW64_64KEY: u32 = 0x0100;
const HKLM: Hkey = 0x8000_0002u32 as usize as Hkey;
const ERROR_SUCCESS: i32 = 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MonitorInfoExW {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    dw_flags: u32,
    sz_device: [u16; 32],
}

#[repr(C)]
struct DisplayDeviceW {
    cb: u32,
    device_name: [u16; 32],
    device_string: [u16; 128],
    state_flags: u32,
    device_id: [u16; 128],
    device_key: [u16; 128],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PhysicalMonitor {
    h_physical_monitor: Handle,
    sz_description: [u16; 128],
}

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn EnumDisplayMonitors(
        hdc: Hdc,
        clip: *const Rect,
        cb: Option<unsafe extern "system" fn(Hmonitor, Hdc, *mut Rect, Lparam) -> Bool>,
        data: Lparam,
    ) -> Bool;
    fn GetMonitorInfoW(hmonitor: Hmonitor, info: *mut MonitorInfoExW) -> Bool;
    fn EnumDisplayDevicesW(
        device: *const u16,
        dev_num: u32,
        display_device: *mut DisplayDeviceW,
        flags: u32,
    ) -> Bool;
}

#[link(name = "dxva2", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor: Hmonitor, count: *mut u32) -> Bool;
    fn GetPhysicalMonitorsFromHMONITOR(
        hmonitor: Hmonitor,
        count: u32,
        monitors: *mut PhysicalMonitor,
    ) -> Bool;
    fn DestroyPhysicalMonitors(count: u32, monitors: *const PhysicalMonitor) -> Bool;
    fn GetVCPFeatureAndVCPFeatureReply(
        hmonitor: Handle,
        code: u32,
        vcp_type: *mut u32,
        current: *mut u32,
        maximum: *mut u32,
    ) -> Bool;
    fn SetVCPFeature(hmonitor: Handle, code: u32, value: u32) -> Bool;
}

#[link(name = "advapi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        key: Hkey,
        subkey: *const u16,
        options: u32,
        sam: u32,
        result: *mut Hkey,
    ) -> i32;
    fn RegEnumKeyExW(
        key: Hkey,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        last_write: *mut c_void,
    ) -> i32;
    fn RegQueryValueExW(
        key: Hkey,
        name: *const u16,
        reserved: *mut u32,
        value_type: *mut u32,
        data: *mut u8,
        len: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: Hkey) -> i32;
}

#[derive(Debug, Clone)]
pub struct DdcError(pub String);

impl fmt::Display for DdcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DdcError {}

/// A VCP feature reading: current value and the maximum the monitor reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub current: u32,
    pub max: u32,
}

pub struct Monitor {
    phys: Vec<PhysicalMonitor>,
    /// e.g. `\\.\DISPLAY1`
    pub device: String,
    /// Hardware id from the EDID path, e.g. `HKC2496`
    pub hwid: String,
    /// Friendly name parsed from the EDID descriptor, e.g. `24E4`
    pub name: String,
    /// Manufacturer letters decoded from the EDID, e.g. `HKC`
    pub vendor: String,
    pub width: i32,
    pub height: i32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

struct Candidate {
    device: String,
    width: i32,
    height: i32,
    primary: bool,
    phys: Vec<PhysicalMonitor>,
}

unsafe extern "system" fn collect_monitors(
    hmonitor: Hmonitor,
    _hdc: Hdc,
    _rect: *mut Rect,
    data: Lparam,
) -> Bool {
    unsafe {
        let out = &mut *(data as *mut Vec<Candidate>);
        let mut info: MonitorInfoExW = std::mem::zeroed();
        info.cb_size = std::mem::size_of::<MonitorInfoExW>() as u32;
        if GetMonitorInfoW(hmonitor, &mut info) == 0 {
            return 1;
        }
        let mut count = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) == 0 || count == 0 {
            return 1;
        }
        let mut phys = vec![
            PhysicalMonitor {
                h_physical_monitor: std::ptr::null_mut(),
                sz_description: [0; 128],
            };
            count as usize
        ];
        if GetPhysicalMonitorsFromHMONITOR(hmonitor, count, phys.as_mut_ptr()) != 0 {
            out.push(Candidate {
                device: from_wide(&info.sz_device),
                width: info.rc_monitor.right - info.rc_monitor.left,
                height: info.rc_monitor.bottom - info.rc_monitor.top,
                primary: info.dw_flags & 1 != 0,
                phys,
            });
        }
        1
    }
}

fn hardware_id(device: &str) -> Option<(String, String)> {
    // \\.\DISPLAY1 -> adapter \\.\DISPLAY1, monitor 0 -> MONITOR\HKC2496\{guid}\0002
    let wide_dev = wide(device);
    let mut dd: DisplayDeviceW = unsafe { std::mem::zeroed() };
    dd.cb = std::mem::size_of::<DisplayDeviceW>() as u32;
    let ok = unsafe { EnumDisplayDevicesW(wide_dev.as_ptr(), 0, &mut dd, 0) };
    if ok == 0 {
        return None;
    }
    let id = from_wide(&dd.device_id);
    let mut parts = id.split('\\');
    let _class = parts.next()?;
    let hwid = parts.next()?.to_string();
    let instance = parts.next()?.to_string();
    Some((hwid, instance))
}

fn decode_vendor(edid: &[u8]) -> Option<String> {
    if edid.len() < 16 {
        return None;
    }
    let v = ((edid[8] as u16) << 8) | edid[9] as u16;
    let letters = [
        ((v >> 10) & 0x1F) as u8,
        ((v >> 5) & 0x1F) as u8,
        (v & 0x1F) as u8,
    ];
    if letters.iter().any(|&c| !(1..=26).contains(&c)) {
        return None;
    }
    Some(letters.iter().map(|&c| (b'A' + c - 1) as char).collect())
}

fn decode_name(edid: &[u8]) -> Option<String> {
    if edid.len() < 126 {
        return None;
    }
    for i in 0..4 {
        let d = &edid[54 + i * 18..54 + (i + 1) * 18];
        if d[0] == 0 && d[1] == 0 && d[3] == 0xFC {
            let raw = &d[5..18];
            let end = raw.iter().position(|&c| c == 0x0A || c == 0).unwrap_or(raw.len());
            let name = String::from_utf8_lossy(&raw[..end]).trim().to_string();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

fn read_edid(hwid: &str) -> Option<Vec<u8>> {
    unsafe {
        let base = format!("SYSTEM\\CurrentControlSet\\Enum\\DISPLAY\\{hwid}");
        let base_w = wide(&base);
        let mut root: Hkey = std::ptr::null_mut();
        if RegOpenKeyExW(HKLM, base_w.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut root)
            != ERROR_SUCCESS
        {
            return None;
        }
        let mut result = None;
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 256];
            let mut name_len = name.len() as u32;
            let rc = RegEnumKeyExW(
                root,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc != ERROR_SUCCESS {
                break;
            }
            index += 1;
            let sub = format!(
                "{base}\\{}\\Device Parameters",
                String::from_utf16_lossy(&name[..name_len as usize])
            );
            let sub_w = wide(&sub);
            let mut key: Hkey = std::ptr::null_mut();
            if RegOpenKeyExW(HKLM, sub_w.as_ptr(), 0, KEY_READ, &mut key) == ERROR_SUCCESS {
                let val_w = wide("EDID");
                let mut len = 0u32;
                let mut ty = 0u32;
                let rc = RegQueryValueExW(
                    key,
                    val_w.as_ptr(),
                    std::ptr::null_mut(),
                    &mut ty,
                    std::ptr::null_mut(),
                    &mut len,
                );
                if rc == ERROR_SUCCESS && len > 0 && len < 4096 {
                    let mut buf = vec![0u8; len as usize];
                    let mut got = len;
                    let rc = RegQueryValueExW(
                        key,
                        val_w.as_ptr(),
                        std::ptr::null_mut(),
                        &mut ty,
                        buf.as_mut_ptr(),
                        &mut got,
                    );
                    if rc == ERROR_SUCCESS {
                        buf.truncate(got as usize);
                        result = Some(buf);
                    }
                }
                RegCloseKey(key);
            }
            if result.is_some() {
                break;
            }
        }
        RegCloseKey(root);
        result
    }
}

impl Monitor {
    /// Opens the primary display's first physical monitor (or the first DDC-capable
    /// display if the primary exposes none).
    pub fn open() -> Result<Self, DdcError> {
        let mut candidates: Vec<Candidate> = Vec::new();
        let ok = unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(collect_monitors),
                &mut candidates as *mut Vec<Candidate> as Lparam,
            )
        };
        if ok == 0 || candidates.is_empty() {
            return Err(DdcError("No DDC/CI-capable display found".into()));
        }
        let index = candidates.iter().position(|c| c.primary).unwrap_or(0);
        let chosen = candidates.swap_remove(index);
        // Anything we did not pick has to be released explicitly.
        for other in candidates {
            unsafe {
                DestroyPhysicalMonitors(other.phys.len() as u32, other.phys.as_ptr());
            }
        }

        let (hwid, _instance) = hardware_id(&chosen.device).unwrap_or_default();
        let edid = read_edid(&hwid);
        let name = edid
            .as_deref()
            .and_then(decode_name)
            .unwrap_or_else(|| if hwid.is_empty() { "Monitor".into() } else { hwid.clone() });
        let vendor = edid.as_deref().and_then(decode_vendor).unwrap_or_default();

        Ok(Self {
            phys: chosen.phys,
            device: chosen.device,
            hwid,
            name,
            vendor,
            width: chosen.width,
            height: chosen.height,
        })
    }

    fn handle(&self) -> Handle {
        self.phys[0].h_physical_monitor
    }

    /// Reads a VCP code. Retries once if the monitor does not answer the first time.
    pub fn read(&self, code: u32) -> Result<Reading, DdcError> {
        let mut last_err = String::new();
        for attempt in 0..2 {
            let mut vcp_type = 0u32;
            let mut current = 0u32;
            let mut max = 0u32;
            let ok = unsafe {
                GetVCPFeatureAndVCPFeatureReply(
                    self.handle(),
                    code,
                    &mut vcp_type,
                    &mut current,
                    &mut max,
                )
            };
            if ok != 0 {
                return Ok(Reading { current, max });
            }
            last_err = format!("VCP 0x{code:02X} read failed: {}", std::io::Error::last_os_error());
            if attempt == 0 {
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
        }
        Err(DdcError(last_err))
    }

    /// Writes a VCP code.
    pub fn write(&self, code: u32, value: u32) -> Result<(), DdcError> {
        let ok = unsafe { SetVCPFeature(self.handle(), code, value) };
        if ok == 0 {
            Err(DdcError(format!(
                "VCP 0x{code:02X} write failed: {}",
                std::io::Error::last_os_error()
            )))
        } else {
            Ok(())
        }
    }

    /// Human-readable name, e.g. `HKC 24E4`.
    pub fn display_name(&self) -> String {
        match (self.vendor.as_str(), self.name.as_str()) {
            ("", "") => "Monitor".into(),
            ("", n) => n.into(),
            (v, "") => v.into(),
            (v, n) if n.to_ascii_uppercase().starts_with(v) => n.into(),
            (v, n) => format!("{v} {n}"),
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        unsafe {
            DestroyPhysicalMonitors(self.phys.len() as u32, self.phys.as_ptr());
        }
    }
}
