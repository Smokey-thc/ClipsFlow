use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, ShellExecuteW, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub fn open(target: &str) {
    unsafe {
        ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

pub fn reveal(path: &Path) {
    if path.is_dir() {
        open(&path.to_string_lossy());
        return;
    }
    let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{}", path.display())).spawn();
}

pub fn pick(title: &str, filter: Option<(&str, &[&str])>, folder: bool, owner: isize) -> std::sync::mpsc::Receiver<Option<PathBuf>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let title = title.to_string();
    let filter = filter.map(|(n, exts)| (n.to_string(), exts.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";")));
    std::thread::spawn(move || {
        let r = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            (|| -> windows::core::Result<Option<PathBuf>> {
                let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
                let mut opts = d.GetOptions()? | FOS_FORCEFILESYSTEM;
                if folder {
                    opts |= FOS_PICKFOLDERS;
                }
                d.SetOptions(opts)?;
                d.SetTitle(&HSTRING::from(title.as_str()))?;
                let (fname, fspec);
                if let Some((n, s)) = &filter {
                    fname = HSTRING::from(n.as_str());
                    fspec = HSTRING::from(s.as_str());
                    d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(fname.as_ptr()), pszSpec: PCWSTR(fspec.as_ptr()) }])?;
                }
                let hwnd = windows::Win32::Foundation::HWND(owner as *mut _);
                if d.Show(Some(hwnd)).is_err() {
                    return Ok(None);
                }
                let item = d.GetResult()?;
                let p = item.GetDisplayName(SIGDN_FILESYSPATH)?;
                let s = p.to_string().ok();
                CoTaskMemFree(Some(p.0 as _));
                Ok(s.map(PathBuf::from))
            })()
        };
        let _ = tx.send(r.ok().flatten());
    });
    rx
}
