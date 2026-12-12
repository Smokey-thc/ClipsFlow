use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::paths::{install_dir, install_exe, APP_NAME, VERSION};

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Clips Flow";

pub fn wanted(args: &[String]) -> bool {
    let exe = std::env::current_exe().ok();
    let name = exe.as_ref().and_then(|e| e.file_name()).map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let flagged = args.iter().skip(1).any(|a| a.eq_ignore_ascii_case("/S") || a.eq_ignore_ascii_case("/UPDATE") || a == "--install");
    let is_installed = exe.map(|e| same_file(&e, &install_exe())).unwrap_or(false);
    !is_installed && (flagged || name.contains("setup"))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn log(msg: &str) {
    crate::recorder::log_line(&crate::paths::log_file(), &format!("Installer: {msg}"));
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

mod reg {
    use super::wide;
    use windows_sys::Win32::System::Registry::*;

    pub fn set_str(key: &str, name: &str, val: &str) {
        let v = wide(val);
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr(), REG_SZ, v.as_ptr() as _, (v.len() * 2) as u32);
        }
    }
    pub fn set_dword(key: &str, name: &str, val: u32) {
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr(), REG_DWORD, &val as *const u32 as _, 4);
        }
    }
    pub fn delete_tree(key: &str) {
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr());
        }
    }
    pub fn delete_value(key: &str, name: &str) {
        unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr());
        }
    }
}

fn known(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

fn shortcut(path: &Path, exe: &Path) -> windows::core::Result<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        if let Some(dir) = exe.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)?;
        link.SetDescription(&HSTRING::from(APP_NAME))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)
    }
}

fn shortcut_paths() -> (Option<PathBuf>, Option<PathBuf>) {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs};
    let lnk = format!("{APP_NAME}.lnk");
    (known(&FOLDERID_Programs).map(|d| d.join(&lnk)), known(&FOLDERID_Desktop).map(|d| d.join(&lnk)))
}

fn app_running() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::OpenMutexW;
    unsafe {
        let h = OpenMutexW(0x0010_0000, 0, wide(crate::single::MUTEX).as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

fn stop_running_app(wait: Duration) {
    let t = Instant::now();
    while app_running() && t.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(200));
    }
    if app_running() {
        log("laufende App wird beendet");
        let me = std::process::id().to_string();
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/IM", &format!("{APP_NAME}.exe"), "/FI", &format!("PID ne {me}")])
            .creation_flags_hidden()
            .status();
        std::thread::sleep(Duration::from_millis(800));
    }
}

trait Hidden {
    fn creation_flags_hidden(&mut self) -> &mut Self;
}
impl Hidden for std::process::Command {
    fn creation_flags_hidden(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000)
    }
}

fn copy_retry(src: &Path, dst: &Path) -> Result<(), String> {
    let tmp = dst.with_extension("new");
    std::fs::copy(src, &tmp).map_err(|e| format!("Kopieren fehlgeschlagen: {e}"))?;
    let t = Instant::now();
    loop {
        match std::fs::rename(&tmp, dst) {
            Ok(()) => return Ok(()),
            Err(_) if t.elapsed() < Duration::from_secs(15) => {
                let old = dst.with_extension("old");
                let _ = std::fs::remove_file(&old);
                let _ = std::fs::rename(dst, &old);
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(e) => return Err(format!("Programmdatei gesperrt: {e}")),
        }
    }
}

fn do_install(update: bool) -> Result<PathBuf, String> {
    let src = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = install_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Ordner {}: {e}", dir.display()))?;
    stop_running_app(if update { Duration::from_secs(10) } else { Duration::from_secs(2) });
    let exe = install_exe();
    copy_retry(&src, &exe)?;
    for f in ["uninstall.exe", "ffmpeg.exe", "Clips Flow.old"] {
        let _ = std::fs::remove_file(dir.join(f));
    }

    let exe_s = exe.to_string_lossy().into_owned();
    let size_kb = std::fs::metadata(&exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    reg::delete_tree(UNINSTALL_KEY);
    reg::set_str(UNINSTALL_KEY, "DisplayName", APP_NAME);
    reg::set_str(UNINSTALL_KEY, "DisplayVersion", VERSION);
    reg::set_str(UNINSTALL_KEY, "Publisher", APP_NAME);
    reg::set_str(UNINSTALL_KEY, "DisplayIcon", &format!("\"{exe_s}\",0"));
    reg::set_str(UNINSTALL_KEY, "InstallLocation", &dir.to_string_lossy());
    reg::set_str(UNINSTALL_KEY, "UninstallString", &format!("\"{exe_s}\" --uninstall"));
    reg::set_str(UNINSTALL_KEY, "QuietUninstallString", &format!("\"{exe_s}\" --uninstall --quiet"));
    reg::set_str(UNINSTALL_KEY, "URLInfoAbout", "https://clips.smokey.gripe");
    reg::set_dword(UNINSTALL_KEY, "NoModify", 1);
    reg::set_dword(UNINSTALL_KEY, "NoRepair", 1);
    reg::set_dword(UNINSTALL_KEY, "EstimatedSize", size_kb);

    let (start_menu, desktop) = shortcut_paths();
    if let Some(p) = start_menu {
        let _ = shortcut(&p, &exe);
    }
    if let Some(p) = desktop {
        if !update || p.exists() {
            let _ = shortcut(&p, &exe);
        }
    }
    if crate::autostart::is_installed() {
        let s = crate::settings::read();
        if s.autostart {
            let _ = crate::autostart::apply_for(&exe, true);
        }
    }
    crate::icons::notify_changed();
    Ok(exe)
}

pub fn run(args: &[String]) -> i32 {
    let silent = args.iter().any(|a| a.eq_ignore_ascii_case("/S"));
    let update = args.iter().any(|a| a.eq_ignore_ascii_case("/UPDATE"));
    log(&format!("{VERSION} wird installiert (still: {silent}, Update: {update})"));
    let splash = (!silent).then(|| std::thread::spawn(|| crate::update_splash::run_install(VERSION)));
    match do_install(update) {
        Ok(exe) => {
            log(&format!("installiert nach {}", exe.display()));
            let mut cmd = std::process::Command::new(&exe);
            if std::env::var("LC_TEST_MINIMIZED").is_ok() {
                cmd.arg(crate::autostart::ARG);
            }
            let _ = cmd.current_dir(install_dir()).spawn();
            if let Some(s) = splash {
                let _ = s.join();
            }
            0
        }
        Err(e) => {
            log(&format!("fehlgeschlagen: {e}"));
            message(&format!("Clips Flow konnte nicht installiert werden:\n\n{e}"), false);
            1
        }
    }
}

fn message(text: &str, ask: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let flags = if ask { MB_YESNO | MB_ICONQUESTION } else { MB_OK | MB_ICONERROR };
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(APP_NAME).as_ptr(), flags | MB_SETFOREGROUND) == IDYES }
}

pub fn uninstall(args: &[String]) -> i32 {
    let quiet = args.iter().any(|a| a == "--quiet");
    if !quiet && !message("Clips Flow deinstallieren?\n\nDeine Clips bleiben erhalten.", true) {
        return 0;
    }
    stop_running_app(Duration::from_secs(1));
    let (start_menu, desktop) = shortcut_paths();
    for p in [start_menu, desktop].into_iter().flatten() {
        let _ = std::fs::remove_file(p);
    }
    let _ = crate::autostart::apply(false);
    reg::delete_tree(UNINSTALL_KEY);
    reg::delete_tree(r"Software\lightclips\Clips Flow");
    reg::delete_value(r"Software\Microsoft\Windows\CurrentVersion\Run", APP_NAME);
    let dir = install_dir();
    let cmd = format!("ping 127.0.0.1 -n 3 > nul & rmdir /s /q \"{}\"", dir.display());
    let _ = std::process::Command::new("cmd").args(["/C", &cmd]).creation_flags_hidden().spawn();
    log("deinstalliert");
    0
}
