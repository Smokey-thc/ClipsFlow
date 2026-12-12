use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Default)]
pub struct RawMouse {
    pub dx: AtomicI32,
    pub dy: AtomicI32,
    pub wheel: AtomicI32,
    thread: AtomicU32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn register(hwnd: HWND) {
    let dev = RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x02, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd };
    RegisterRawInputDevices(&dev, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_INPUT => {
            let me = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RawMouse;
            if !me.is_null() {
                let mut raw: RAWINPUT = std::mem::zeroed();
                let mut size = std::mem::size_of::<RAWINPUT>() as u32;
                if GetRawInputData(lp as HRAWINPUT, RID_INPUT, &mut raw as *mut _ as _, &mut size, std::mem::size_of::<RAWINPUTHEADER>() as u32) != u32::MAX
                    && raw.header.dwType == RIM_TYPEMOUSE
                {
                    let m = raw.data.mouse;
                    if m.usFlags as u32 & MOUSE_MOVE_ABSOLUTE as u32 == 0 {
                        (*me).dx.fetch_add(m.lLastX, Ordering::Relaxed);
                        (*me).dy.fetch_add(m.lLastY, Ordering::Relaxed);
                    }
                    let flags = m.Anonymous.Anonymous.usButtonFlags as u32;
                    if flags & RI_MOUSE_WHEEL != 0 {
                        let d = m.Anonymous.Anonymous.usButtonData as i16 as i32;
                        (*me).wheel.fetch_add(d.signum(), Ordering::Relaxed);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_TIMER => {
            register(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn start() -> Arc<RawMouse> {
    let me = Arc::new(RawMouse::default());
    let m2 = me.clone();
    std::thread::Builder::new()
        .name("lc-maus".into())
        .spawn(move || unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let class = wide("ClipsFlowRawMouse");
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
            let hwnd = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), hinst, std::ptr::null());
            if hwnd.is_null() {
                return;
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Arc::as_ptr(&m2) as isize);
            register(hwnd);
            SetTimer(hwnd, 1, 2000, None);
            m2.thread.store(GetCurrentThreadId(), Ordering::SeqCst);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                DispatchMessageW(&msg);
            }
            let dev = RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x02, dwFlags: RIDEV_REMOVE, hwndTarget: std::ptr::null_mut() };
            RegisterRawInputDevices(&dev, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DestroyWindow(hwnd);
            drop(m2);
        })
        .ok();
    me
}

impl RawMouse {
    pub fn stop(&self) {
        let t = self.thread.load(Ordering::SeqCst);
        if t != 0 {
            unsafe {
                PostThreadMessageW(t, WM_QUIT, 0, 0);
            }
        }
    }
}
