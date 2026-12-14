use serde::Serialize;
use windows_sys::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, DISPLAYCONFIG_TARGET_PREFERRED_MODE, QDC_ONLY_ACTIVE_PATHS,
};
use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
pub struct Res {
    pub w: u32,
    pub h: u32,
}

#[derive(Serialize, Clone, Copy, Debug)]
pub struct DisplayInfo {
    pub native: Option<Res>,
    pub desktop: Res,
}

#[derive(Clone, Debug)]
pub struct Monitor {
    pub device: String,
    pub model: String,
    pub x: i32,
    pub y: i32,
    pub res: Res,
    pub native: Option<Res>,
    pub primary: bool,
    pub handle: isize,
}

impl Monitor {
    pub fn label(&self, idx: usize) -> String {
        let mut s = format!("Monitor {}", idx + 1);
        if !self.model.is_empty() {
            s.push_str(&format!(" · {}", self.model));
        }
        s.push_str(&format!(" · {}×{}", self.res.w, self.res.h));
        if self.primary {
            s.push_str(" (Hauptmonitor)");
        }
        s
    }
}

fn config_by_position() -> Vec<((i32, i32), Option<Res>, String)> {
    let mut out = Vec::new();
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != 0 {
            return out;
        }
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![std::mem::zeroed(); np as usize];
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![std::mem::zeroed(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), std::ptr::null_mut()) != 0 {
            return out;
        }
        for p in &paths[..np as usize] {
            let idx = p.sourceInfo.Anonymous.modeInfoIdx as usize;
            let Some(m) = modes.get(idx).filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) else { continue };
            let pos = (m.Anonymous.sourceMode.position.x, m.Anonymous.sourceMode.position.y);
            let mut req: DISPLAYCONFIG_TARGET_PREFERRED_MODE = std::mem::zeroed();
            req.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE;
            req.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_PREFERRED_MODE>() as u32;
            req.header.adapterId = p.targetInfo.adapterId;
            req.header.id = p.targetInfo.id;
            let native = (DisplayConfigGetDeviceInfo(&mut req.header) == 0 && req.width > 0 && req.height > 0).then(|| Res { w: req.width, h: req.height });
            let mut name: DISPLAYCONFIG_TARGET_DEVICE_NAME = std::mem::zeroed();
            name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            name.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            name.header.adapterId = p.targetInfo.adapterId;
            name.header.id = p.targetInfo.id;
            let model = if DisplayConfigGetDeviceInfo(&mut name.header) == 0 {
                let n = name.monitorFriendlyDeviceName.iter().position(|&c| c == 0).unwrap_or(64);
                String::from_utf16_lossy(&name.monitorFriendlyDeviceName[..n])
            } else {
                String::new()
            };
            out.push((pos, native, model));
        }
    }
    out
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let list = &mut *(lp as *mut Vec<Monitor>);
        let mut mi: MONITORINFOEXW = std::mem::zeroed();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(h, &mut mi as *mut _ as *mut _) != 0 {
            let r = mi.monitorInfo.rcMonitor;
            let n = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(32);
            list.push(Monitor {
                device: String::from_utf16_lossy(&mi.szDevice[..n]),
                model: String::new(),
                x: r.left,
                y: r.top,
                res: Res { w: (r.right - r.left).max(1) as u32, h: (r.bottom - r.top).max(1) as u32 },
                native: None,
                primary: mi.monitorInfo.dwFlags & 1 != 0,
                handle: h as isize,
            });
        }
        1
    }
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(cb), &mut list as *mut _ as LPARAM);
    }
    let cfg = config_by_position();
    for m in list.iter_mut() {
        if let Some((_, native, model)) = cfg.iter().find(|(p, _, _)| *p == (m.x, m.y)) {
            m.native = *native;
            m.model = model.clone();
        }
    }
    list.sort_by_key(|m| (!m.primary, m.x, m.y));
    list
}

pub fn handle_of(device: &str) -> Option<isize> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let (want, out) = &mut *(lp as *mut (Vec<u16>, (isize, isize)));
        let mut mi: MONITORINFOEXW = std::mem::zeroed();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(h, &mut mi as *mut _ as *mut _) != 0 {
            let n = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(32);
            if !want.is_empty() && mi.szDevice[..n] == want[..] {
                out.0 = h as isize;
            }
            if mi.monitorInfo.dwFlags & 1 != 0 {
                out.1 = h as isize;
            }
        }
        1
    }
    let mut st: (Vec<u16>, (isize, isize)) = (device.encode_utf16().collect(), (0, 0));
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(cb), &mut st as *mut _ as LPARAM);
    }
    let (sel, primary) = st.1;
    if sel != 0 { Some(sel) } else if primary != 0 { Some(primary) } else { None }
}

pub fn selected(device: &str) -> Option<Monitor> {
    let list = monitors();
    list.iter().find(|m| !device.is_empty() && m.device == device).or_else(|| list.iter().find(|m| m.primary)).or(list.first()).cloned()
}

pub fn desktop_of(device: &str) -> Res {
    selected(device).map(|m| m.res).unwrap_or(Res { w: 1920, h: 1080 })
}

pub fn desktop() -> Res {
    desktop_of("")
}

pub fn info_of(device: &str) -> DisplayInfo {
    let m = selected(device);
    DisplayInfo { native: m.as_ref().and_then(|m| m.native), desktop: m.map(|m| m.res).unwrap_or(Res { w: 1920, h: 1080 }) }
}

pub fn refresh_of(device: &str) -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    let Some(m) = selected(device) else { return 60 };
    let name: Vec<u16> = m.device.encode_utf16().chain(std::iter::once(0)).collect();
    let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
    dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    if unsafe { EnumDisplaySettingsW(name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) } != 0 && dm.dmDisplayFrequency > 1 {
        dm.dmDisplayFrequency
    } else {
        60
    }
}

pub fn stretch_target_of(device: &str) -> Option<Res> {
    selected(device).and_then(|m| m.native).map(|r| Res { w: r.w & !1, h: r.h & !1 })
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn show() {
        for (i, m) in super::monitors().iter().enumerate() {
            println!("{} {:?}", m.label(i), m);
        }
    }
}
