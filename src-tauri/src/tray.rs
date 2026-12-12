use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Open,
    Save,
    Quit,
}

const WM_TRAY: u32 = WM_APP + 7;
const ID_OPEN: usize = 1;
const ID_SAVE: usize = 2;
const ID_QUIT: usize = 3;

struct State {
    on: Box<dyn Fn(Cmd) + Send>,
    taskbar_created: u32,
}
static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static HWND_: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_into(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

unsafe fn base_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = std::mem::zeroed();
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d
}

unsafe fn add(hwnd: HWND) {
    let mut d = base_data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    let sz = GetSystemMetrics(SM_CXSMICON);
    d.hIcon = LoadImageW(GetModuleHandleW(std::ptr::null()), 32512 as *const u16, IMAGE_ICON, sz, sz, 0) as HICON;
    copy_into(&mut d.szTip, "Clips Flow");
    Shell_NotifyIconW(NIM_ADD, &d);
}

pub fn start(on: impl Fn(Cmd) + Send + 'static) {
    std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let class = wide("ClipsFlowTray");
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
            };
            RegisterClassW(&wc);
            let _ = STATE.set(Mutex::new(State { on: Box::new(on), taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) }));
            let hwnd = CreateWindowExW(0, class.as_ptr(), wide("Clips Flow Tray").as_ptr(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null());
            HWND_.store(hwnd as isize, std::sync::atomic::Ordering::SeqCst);
            add(hwnd);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .expect("Tray-Thread");
}

pub fn remove() {
    let hwnd = HWND_.load(std::sync::atomic::Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        unsafe {
            let d = base_data(hwnd);
            Shell_NotifyIconW(NIM_DELETE, &d);
        }
    }
}

pub fn balloon(title: &str, text: &str) {
    let hwnd = HWND_.load(std::sync::atomic::Ordering::SeqCst) as HWND;
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let mut d = base_data(hwnd);
        d.uFlags = NIF_INFO;
        copy_into(&mut d.szInfoTitle, title);
        copy_into(&mut d.szInfo, text);
        d.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        let sz = GetSystemMetrics(SM_CXICON);
        d.hBalloonIcon = LoadImageW(GetModuleHandleW(std::ptr::null()), 32512 as *const u16, IMAGE_ICON, sz, sz, 0) as HICON;
        Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

fn fire(c: Cmd) {
    if let Some(s) = STATE.get() {
        (s.lock().unwrap().on)(c);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(s) = STATE.get() {
        if msg == s.lock().unwrap().taskbar_created {
            add(hwnd);
            return 0;
        }
    }
    match msg {
        WM_TRAY => {
            match (lp & 0xFFFF) as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => fire(Cmd::Open),
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let menu = CreatePopupMenu();
                    AppendMenuW(menu, MF_STRING, ID_OPEN, wide("Clips Flow öffnen").as_ptr());
                    AppendMenuW(menu, MF_STRING, ID_SAVE, wide("Clip speichern").as_ptr());
                    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                    AppendMenuW(menu, MF_STRING, ID_QUIT, wide("Beenden").as_ptr());
                    SetMenuDefaultItem(menu, ID_OPEN as u32, 0);
                    let mut pt: POINT = std::mem::zeroed();
                    GetCursorPos(&mut pt);
                    SetForegroundWindow(hwnd);
                    let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
                    DestroyMenu(menu);
                    match id as usize {
                        ID_OPEN => fire(Cmd::Open),
                        ID_SAVE => fire(Cmd::Save),
                        ID_QUIT => fire(Cmd::Quit),
                        _ => {}
                    }
                }
                NIN_BALLOONUSERCLICK => fire(Cmd::Open),
                _ => {}
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
