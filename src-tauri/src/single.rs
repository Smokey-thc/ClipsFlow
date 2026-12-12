use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE};

pub const MUTEX: &str = "Local\\LightClips-Einzelinstanz";
const EVENT: &str = "Local\\LightClips-FensterZeigen";

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn acquire() -> bool {
    unsafe {
        let name = w(MUTEX);
        let h: HANDLE = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if h.is_null() {
            return true;
        }
        if GetLastError() != ERROR_ALREADY_EXISTS {
            WaitForSingleObject(h, 0);
            return true;
        }
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY);
        let ev = OpenEventW(EVENT_MODIFY_STATE, 0, w(EVENT).as_ptr());
        if !ev.is_null() {
            SetEvent(ev);
            CloseHandle(ev);
        }
        match WaitForSingleObject(h, 5000) {
            WAIT_OBJECT_0 | WAIT_ABANDONED => true,
            _ => {
                CloseHandle(h);
                false
            }
        }
    }
}

pub fn listen(on_show: impl Fn() + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let ev = CreateEventW(std::ptr::null(), 0, 0, w(EVENT).as_ptr());
        if ev.is_null() {
            return;
        }
        loop {
            if WaitForSingleObject(ev, INFINITE) == WAIT_OBJECT_0 {
                on_show();
            } else {
                return;
            }
        }
    });
}
