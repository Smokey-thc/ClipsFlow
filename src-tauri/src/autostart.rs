use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Clips Flow";
pub const ARG: &str = "--autostart";

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn apply(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    apply_for(&exe, enabled)
}

pub fn apply_for(exe: &std::path::Path, enabled: bool) -> Result<(), String> {
    unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, w(RUN).as_ptr(), w("LightClips").as_ptr());
        if !enabled {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, w(RUN).as_ptr(), w(VALUE).as_ptr());
            return Ok(());
        }
        let cmd = w(&format!("\"{}\" {ARG}", exe.display()));
        let r = RegSetKeyValueW(HKEY_CURRENT_USER, w(RUN).as_ptr(), w(VALUE).as_ptr(), REG_SZ, cmd.as_ptr() as _, (cmd.len() * 2) as u32);
        if r != 0 {
            return Err(format!("Autostart konnte nicht eingetragen werden (Fehler {r})"));
        }
    }
    Ok(())
}

pub fn is_installed() -> bool {
    match (std::env::current_exe(), std::env::var("LOCALAPPDATA")) {
        (Ok(exe), Ok(local)) => exe.starts_with(local),
        _ => false,
    }
}
