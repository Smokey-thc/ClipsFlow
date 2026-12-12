use std::path::PathBuf;

pub const IDENT: &str = "app.lightclips.desktop";
pub const APP_NAME: &str = "Clips Flow";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn env_dir(var: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

pub fn config_dir() -> PathBuf {
    let d = env_dir("APPDATA").join(IDENT);
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn local_dir() -> PathBuf {
    let d = env_dir("LOCALAPPDATA").join(IDENT);
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn install_dir() -> PathBuf {
    env_dir("LOCALAPPDATA").join(APP_NAME)
}

pub fn install_exe() -> PathBuf {
    install_dir().join(format!("{APP_NAME}.exe"))
}

pub fn log_file() -> PathBuf {
    local_dir().join("recorder.log")
}

pub fn desktop_dir() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Desktop, KNOWN_FOLDER_FLAG(0), None) {
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            if let Some(s) = s {
                return PathBuf::from(s);
            }
        }
    }
    env_dir("USERPROFILE").join("Desktop")
}

pub fn videos_dir() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Videos, SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Videos, KNOWN_FOLDER_FLAG(0), None) {
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            if let Some(s) = s {
                return PathBuf::from(s);
            }
        }
    }
    env_dir("USERPROFILE").join("Videos")
}
