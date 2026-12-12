use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{factory, IInspectable, Interface, Result};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

use super::gpu::Gpu;
use super::Log;

const BUFFERS: i32 = 3;

pub struct Capture {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    device: IDirect3DDevice,
    latest: Arc<Mutex<Option<Direct3D11CaptureFrame>>>,
    pool_size: Mutex<SizeInt32>,
    pub arrived: Arc<AtomicU64>,
    closed: Arc<AtomicBool>,
    item: GraphicsCaptureItem,
    tokens: (i64, i64),
}

pub struct Frame {
    pub tex: ID3D11Texture2D,
    pub w: u32,
    pub h: u32,
    _frame: Direct3D11CaptureFrame,
}

pub fn find_window(pid: u32) -> Option<(HWND, i32, i32)> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{LPARAM, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClientRect, GetWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible, GW_OWNER};
    struct S {
        pid: u32,
        best: Option<(HWND, i32, i32)>,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let s = &mut *(lp.0 as *mut S);
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        if p != s.pid || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return true.into();
        }
        let mut r = RECT::default();
        if GetClientRect(h, &mut r).is_ok() {
            let (w, hh) = (r.right - r.left, r.bottom - r.top);
            if w >= 320 && hh >= 200 && s.best.is_none_or(|b| w * hh > b.1 * b.2) {
                s.best = Some((h, w, hh));
            }
        }
        true.into()
    }
    let mut s = S { pid, best: None };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut S as isize));
    }
    s.best
}

pub fn foreground_pid() -> Option<u32> {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() {
            return None;
        }
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        (p != 0).then_some(p)
    }
}

pub fn window_icon(pid: u32) -> Option<isize> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{GetClassLongPtrW, SendMessageTimeoutW, GCLP_HICON, ICON_BIG, SMTO_ABORTIFHUNG, WM_GETICON};
    let (h, _, _) = find_window(pid).or_else(|| {
        let mut best = None;
        for_each_window(pid, |h| best = Some((h, 0, 0)));
        best
    })?;
    unsafe {
        let mut r = 0usize;
        let _ = SendMessageTimeoutW(h, WM_GETICON, WPARAM(ICON_BIG as usize), LPARAM(0), SMTO_ABORTIFHUNG, 500, Some(&mut r));
        if r == 0 {
            r = GetClassLongPtrW(h, GCLP_HICON);
        }
        (r != 0).then_some(r as isize)
    }
}

fn for_each_window(pid: u32, mut f: impl FnMut(HWND)) {
    use windows::core::BOOL;
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
    struct S<'a> {
        pid: u32,
        f: &'a mut dyn FnMut(HWND),
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let s = &mut *(lp.0 as *mut S);
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        if p == s.pid && IsWindowVisible(h).as_bool() {
            (s.f)(h);
        }
        true.into()
    }
    let mut s = S { pid, f: &mut f };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut S as isize));
    }
}

pub fn has_window(pid: u32) -> bool {
    use windows::core::BOOL;
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, GW_OWNER};
    struct S {
        pid: u32,
        found: bool,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let s = &mut *(lp.0 as *mut S);
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        if p == s.pid && IsWindowVisible(h).as_bool() && !GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) && GetWindowTextLengthW(h) > 0 {
            s.found = true;
            return false.into();
        }
        true.into()
    }
    let mut s = S { pid, found: false };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut S as isize));
    }
    s.found
}

impl Capture {
    pub fn start(gpu: &Gpu, mon: HMONITOR, log: &Log) -> Result<Self> {
        let item: GraphicsCaptureItem = unsafe { factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(mon)? };
        Self::start_item(gpu, item, log)
    }

    pub fn start_window(gpu: &Gpu, hwnd: HWND, log: &Log) -> Result<Self> {
        let item: GraphicsCaptureItem = unsafe { factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(hwnd)? };
        Self::start_item(gpu, item, log)
    }

    fn start_item(gpu: &Gpu, item: GraphicsCaptureItem, log: &Log) -> Result<Self> {
        let size = item.Size()?;
        let device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&gpu.device.cast::<IDXGIDevice>()?)?.cast()? };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, BUFFERS, size)?;
        let latest: Arc<Mutex<Option<Direct3D11CaptureFrame>>> = Arc::new(Mutex::new(None));
        let frame_token;
        let arrived = Arc::new(AtomicU64::new(0));
        {
            let latest = latest.clone();
            let arrived = arrived.clone();
            frame_token = pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |p, _| {
                if let Some(p) = p.as_ref() {
                    if let Ok(f) = p.TryGetNextFrame() {
                        arrived.fetch_add(1, Ordering::Relaxed);
                        *latest.lock().unwrap() = Some(f);
                    }
                }
                Ok(())
            }))?;
        }
        let closed = Arc::new(AtomicBool::new(false));
        let closed_token;
        {
            let closed = closed.clone();
            closed_token = item.Closed(&TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                closed.store(true, Ordering::SeqCst);
                Ok(())
            }))?;
        }
        let session = pool.CreateCaptureSession(&item)?;
        match session.SetIsCursorCaptureEnabled(false) {
            Ok(()) => {}
            Err(e) => log.line(&format!("WGC: Mauszeiger ausblenden nicht möglich ({})", super::hr(&e))),
        }
        match session.SetIsBorderRequired(false) {
            Ok(()) => {}
            Err(e) => log.line(&format!("WGC: Rahmen ausblenden nicht möglich ({}) – ältere Windows-Version?", super::hr(&e))),
        }
        session.StartCapture()?;
        log.line(&format!("WGC: Aufnahme gestartet, Quelle {}×{}", size.Width, size.Height));
        Ok(Self { session, pool, device, latest, pool_size: Mutex::new(size), arrived, closed, item, tokens: (frame_token, closed_token) })
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn latest(&self, log: &Log) -> Option<Frame> {
        let f = self.latest.lock().unwrap().clone()?;
        let size = f.ContentSize().ok()?;
        {
            let mut ps = self.pool_size.lock().unwrap();
            if size.Width != ps.Width || size.Height != ps.Height {
                log.line(&format!("WGC: Auflösung {}×{} -> {}×{}", ps.Width, ps.Height, size.Width, size.Height));
                *ps = size;
                if let Err(e) = self.pool.Recreate(&self.device, DirectXPixelFormat::B8G8R8A8UIntNormalized, BUFFERS, size) {
                    log.line(&format!("WGC: Puffer anpassen fehlgeschlagen ({})", super::hr(&e)));
                }
            }
        }
        let surface = f.Surface().ok()?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().ok()?;
        let tex: ID3D11Texture2D = unsafe { access.GetInterface().ok()? };
        let mut desc = Default::default();
        unsafe { tex.GetDesc(&mut desc) };
        let w = (size.Width as u32).min(desc.Width);
        let h = (size.Height as u32).min(desc.Height);
        Some(Frame { tex, w, h, _frame: f })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.tokens.0);
        let _ = self.item.RemoveClosed(self.tokens.1);
        *self.latest.lock().unwrap() = None;
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
