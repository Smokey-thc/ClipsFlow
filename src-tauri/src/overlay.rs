use std::{
    sync::{mpsc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{
        BeginPaint, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
        GetStockObject, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
        NULL_PEN, PAINTSTRUCT, TRANSPARENT,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForSystem,
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetSystemMetrics, IsWindow, KillTimer,
            RegisterClassW, SetLayeredWindowAttributes, SetTimer, SetWindowDisplayAffinity, ShowWindow, SystemParametersInfoW, WDA_EXCLUDEFROMCAPTURE, TranslateMessage, LWA_ALPHA, MSG, SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA,
            SW_SHOWNOACTIVATE, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Ok,
    Err,
    Info,
}

struct Note {
    title: String,
    sub: String,
    kind: Kind,
    pos: String,
}

pub const POSITIONS: &[&str] = &["tl", "tc", "tr", "bl", "bc", "br"];

fn place(pos: &str, w: i32, h: i32, margin: i32) -> (i32, i32) {
    let mut wa = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0) } != 0;
    if !ok || wa.right <= wa.left {
        wa = unsafe { RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) } };
    }
    let b = pos.as_bytes();
    let x = match b.get(1) {
        Some(b'l') => wa.left + margin,
        Some(b'c') => wa.left + (wa.right - wa.left - w) / 2,
        _ => wa.right - w - margin,
    };
    let y = if b.first() == Some(&b'b') { wa.bottom - h - margin } else { wa.top + margin };
    (x, y)
}

struct Current {
    title: Vec<u16>,
    sub: Vec<u16>,
    kind: Kind,
    started: Instant,
    scale: f32,
}

static TX: OnceLock<Mutex<mpsc::Sender<Note>>> = OnceLock::new();
static CUR: Mutex<Option<Current>> = Mutex::new(None);

const MAX_ALPHA: f32 = 200.0;
const FADE_IN: f32 = 0.15;
const HOLD: f32 = 2.2;
const FADE_OUT: f32 = 0.35;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

pub fn show(title: &str, sub: &str, kind: Kind, pos: &str) {
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Note>();
        std::thread::Builder::new().name("overlay".into()).spawn(move || run(rx)).ok();
        Mutex::new(tx)
    });
    let _ = tx.lock().unwrap().send(Note { title: title.into(), sub: sub.into(), kind, pos: pos.into() });
}

fn run(rx: mpsc::Receiver<Note>) {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("LightClipsOverlay");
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

        let mut next: Option<Note> = None;
        while let Some(mut note) = next.take().or_else(|| rx.recv().ok()) {
            while let Ok(n) = rx.try_recv() {
                note = n;
            }
            let scale = GetDpiForSystem().max(96) as f32 / 96.0;
            let (w, h) = ((290.0 * scale) as i32, (50.0 * scale) as i32);
            let margin = (18.0 * scale) as i32;
            let (x, y) = place(&note.pos, w, h, margin);

            *CUR.lock().unwrap() = Some(Current {
                title: wide(&note.title),
                sub: wide(&note.sub),
                kind: note.kind,
                started: Instant::now(),
                scale,
            });

            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                x,
                y,
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                continue;
            }
            let r = (14.0 * scale) as i32;
            SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, r, r), 1);
            SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(hwnd, 1, 15, None);

            let mut msg: MSG = std::mem::zeroed();
            while IsWindow(hwnd) != 0 && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
                // e.g. an error right after "Clip gespeichert": show it now, not after the fade-out
                if next.is_none() {
                    if let Ok(n) = rx.try_recv() {
                        next = Some(n);
                        DestroyWindow(hwnd);
                    }
                }
            }
            *CUR.lock().unwrap() = None;
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let t = CUR.lock().unwrap().as_ref().map(|c| c.started.elapsed()).unwrap_or(Duration::from_secs(99)).as_secs_f32();
            let a = if t < FADE_IN {
                t / FADE_IN
            } else if t < FADE_IN + HOLD {
                1.0
            } else {
                1.0 - (t - FADE_IN - HOLD) / FADE_OUT
            };
            if a <= 0.0 {
                KillTimer(hwnd, 1);
                DestroyWindow(hwnd);
            } else {
                SetLayeredWindowAttributes(hwnd, 0, (a.clamp(0.0, 1.0) * MAX_ALPHA) as u8, LWA_ALPHA);
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if let Some(c) = CUR.lock().unwrap().as_mut() {
                let s = c.scale;
                let px = |v: f32| (v * s) as i32;
                let rc = ps.rcPaint;
                let full = RECT { left: 0, top: 0, right: rc.right.max(px(290.0)), bottom: rc.bottom.max(px(50.0)) };

                let bg = CreateSolidBrush(rgb(14, 14, 24));
                FillRect(hdc, &full, bg);
                DeleteObject(bg);

                let accent = match c.kind {
                    Kind::Ok => rgb(61, 220, 151),
                    Kind::Err => rgb(255, 61, 90),
                    Kind::Info => rgb(195, 75, 255),
                };
                let dot = CreateSolidBrush(accent);
                let d = px(9.0);
                let dy = (full.bottom - d) / 2;
                let old_brush = SelectObject(hdc, dot);
                let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
                Ellipse(hdc, px(16.0), dy, px(16.0) + d + 1, dy + d + 1);
                SelectObject(hdc, old_pen);
                SelectObject(hdc, old_brush);
                DeleteObject(dot);

                SetBkMode(hdc, TRANSPARENT as _);
                let face = wide("Segoe UI");
                let font = |size: f32, weight: i32| {
                    CreateFontW(-px(size), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr())
                };

                let f1 = font(14.5, 700);
                let old = SelectObject(hdc, f1);
                SetTextColor(hdc, rgb(242, 242, 250));
                let mut r1 = RECT { left: px(36.0), top: px(6.0), right: full.right - px(12.0), bottom: px(27.0) };
                DrawTextW(hdc, c.title.as_mut_ptr(), -1, &mut r1, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);

                let f2 = font(12.0, 400);
                SelectObject(hdc, f2);
                SetTextColor(hdc, rgb(160, 160, 185));
                let mut r2 = RECT { left: px(36.0), top: px(25.0), right: full.right - px(12.0), bottom: px(44.0) };
                DrawTextW(hdc, c.sub.as_mut_ptr(), -1, &mut r2, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);

                SelectObject(hdc, old);
                DeleteObject(f1);
                DeleteObject(f2);
            }
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn demo() {
        super::show("Clip gespeichert", "Rob Run · letzte 30 Sekunden", super::Kind::Ok, "tr");
        crate::sound::saved("pling", 70, std::path::Path::new(""));
        std::thread::sleep(std::time::Duration::from_secs(4));
    }
}
