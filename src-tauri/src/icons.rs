use std::path::Path;
use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNE_UPDATEITEM, SHCNF_IDLIST, SHCNF_PATHW};

fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

pub fn refresh_once(marker_dir: &Path, version: &str) -> bool {
    let marker = marker_dir.join("icons-aufgefrischt");
    if std::fs::read_to_string(&marker).map(|v| v.trim() == version).unwrap_or(false) {
        return false;
    }
    notify_changed();
    let _ = std::fs::create_dir_all(marker_dir);
    let _ = std::fs::write(&marker, version);
    true
}

pub fn notify_changed() {
    let mut items = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        items.push(exe);
    }
    for var in ["USERPROFILE", "PUBLIC"] {
        if let Ok(base) = std::env::var(var) {
            for name in ["LightClips.lnk", "Clips Flow.lnk"] {
                items.push(Path::new(&base).join("Desktop").join(name));
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        for name in ["LightClips.lnk", "Clips Flow.lnk"] {
            items.push(Path::new(&appdata).join(r"Microsoft\Windows\Start Menu\Programs").join(name));
        }
    }
    unsafe {
        for p in items.iter().filter(|p| p.exists()) {
            let w = wide(p);
            SHChangeNotify(SHCNE_UPDATEITEM as i32, SHCNF_PATHW, w.as_ptr() as _, std::ptr::null());
        }
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
    }
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("ie4uinit.exe").arg("-show").creation_flags(0x0800_0000).spawn();
}
