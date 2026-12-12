use std::path::{Path, PathBuf};

use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink, KNOWN_FOLDER_FLAG};
use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};

const OLD_NAME: &str = "LightClips";
const NEW_NAME: &str = "Clips Flow";

fn known(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

fn shortcut(path: &Path, exe: &Path) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        if let Some(dir) = exe.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)?;
        link.SetDescription(&HSTRING::from(NEW_NAME))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)
    }
}

fn reg_delete(sub: &str) {
    let w: Vec<u16> = sub.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, w.as_ptr());
    }
}

pub fn remove_ffmpeg() -> bool {
    let Some(f) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("ffmpeg.exe"))) else { return false };
    f.exists() && std::fs::remove_file(f).is_ok()
}

pub fn migrate(marker_dir: &Path) -> Option<String> {
    let marker = marker_dir.join("alte-installation-entfernt");
    if marker.exists() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let local = PathBuf::from(std::env::var("LOCALAPPDATA").ok()?);
    let old_dir = local.join(OLD_NAME);
    if exe.parent().map(|d| d == old_dir).unwrap_or(true) || !exe.starts_with(&local) {
        return None;
    }
    let mut done = Vec::new();
    let mut retry = false;

    let exe2 = exe.clone();
    let links = std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let mut out = Vec::new();
        for folder in [known(&FOLDERID_Desktop), known(&FOLDERID_Programs)].into_iter().flatten() {
            let old = folder.join(format!("{OLD_NAME}.lnk"));
            let new = folder.join(format!("{NEW_NAME}.lnk"));
            if old.exists() {
                if !new.exists() {
                    match shortcut(&new, &exe2) {
                        Ok(()) => out.push(format!("Verknüpfung {} angelegt", new.display())),
                        Err(e) => out.push(format!("Verknüpfung {} nicht angelegt: {e}", new.display())),
                    }
                }
                let _ = std::fs::remove_file(&old);
            }
        }
        out
    })
    .join()
    .unwrap_or_default();
    done.extend(links);

    if old_dir.exists() {
        reg_delete(&format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{OLD_NAME}"));
        reg_delete(&format!(r"Software\lightclips\{OLD_NAME}"));
        match std::fs::remove_dir_all(&old_dir) {
            Ok(()) => done.push(format!("alte Installation {} entfernt", old_dir.display())),
            Err(e) => {
                retry = true;
                done.push(format!("alter Ordner {} noch gesperrt ({e}) – nächster Versuch beim nächsten Start", old_dir.display()));
            }
        }
    }
    if !retry {
        let _ = std::fs::create_dir_all(marker_dir);
        let _ = std::fs::write(&marker, done.join("\n"));
    }
    Some(if done.is_empty() { "Umzug zu Clips Flow: nichts aufzuräumen".into() } else { format!("Umzug zu Clips Flow: {}", done.join(" · ")) })
}
