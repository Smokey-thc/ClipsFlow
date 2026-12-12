use std::time::Instant;

use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WAIT_TIMEOUT, WPARAM},
    Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DeleteDC,
        DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor, SetWindowRgn,
        CreatePen, DT_CENTER, DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER, PAINTSTRUCT, PS_NULL, SRCCOPY, TRANSPARENT,
    },
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{OpenMutexW, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    },
    UI::{
        HiDpi::GetDpiForSystem,
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, DrawIconEx, GetMessageW, GetSystemMetrics, LoadImageW,
            PostQuitMessage, RegisterClassW, SetLayeredWindowAttributes, SetTimer, ShowWindow, TranslateMessage, DI_NORMAL, HICON,
            IMAGE_ICON, LWA_ALPHA, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNOACTIVATE, WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WM_TIMER,
            WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        },
    },
};

const W: f32 = 420.0;
const H: f32 = 236.0;
const MUTEX: &str = "Local\\LightClips-Einzelinstanz";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

#[derive(PartialEq)]
enum Phase {
    Closing,
    Installing,
    Done,
}

struct State {
    pid: u32,
    title: Vec<u16>,
    sub: Vec<u16>,
    phase: Phase,
    started: Instant,
    done_at: Option<Instant>,
    scale: f32,
    icon: HICON,
    done_title: Vec<u16>,
    done_sub: Vec<u16>,
    restart_sub: Vec<u16>,
}

static mut ST: Option<State> = None;

#[allow(static_mut_refs)]
fn st() -> &'static mut State {
    unsafe { ST.as_mut().unwrap() }
}

fn process_running(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return false;
        }
        let r = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
        CloseHandle(h);
        r
    }
}

fn app_running() -> bool {
    unsafe {
        let h = OpenMutexW(0x0010_0000 , 0, wide(MUTEX).as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

pub fn run(pid: u32, version: &str) {
    run_with(pid, "Clips Flow wird aktualisiert", &format!("Version {version} wird installiert …"), "Update fertig", "Clips Flow ist auf dem neuesten Stand", "Gleich geschafft – Clips Flow startet neu …");
}

pub fn run_install(version: &str) {
    run_with(0, "Clips Flow wird installiert", &format!("Version {version} …"), "Fertig installiert", "Clips Flow startet …", "Gleich geschafft – Clips Flow startet …");
}

fn run_with(pid: u32, title: &str, sub: &str, done_title: &str, done_sub: &str, restart_sub: &str) {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let scale = GetDpiForSystem().max(96) as f32 / 96.0;
        let icon = LoadImageW(hinst, 32512 as *const u16, IMAGE_ICON, (88.0 * scale) as i32, (88.0 * scale) as i32, 0) as HICON;
        ST = Some(State {
            pid,
            title: wide(title),
            sub: wide(sub),
            done_title: wide(done_title),
            done_sub: wide(done_sub),
            restart_sub: wide(restart_sub),
            phase: Phase::Closing,
            started: Instant::now(),
            done_at: None,
            scale,
            icon,
        });
        let class = wide("ClipsFlowUpdate");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let (w, h) = ((W * scale) as i32, (H * scale) as i32);
        let x = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
        let y = (GetSystemMetrics(SM_CYSCREEN) - h) / 2;
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("Clips Flow Update").as_ptr(),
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
            return;
        }
        let r = (22.0 * scale) as i32;
        SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, r, r), 1);
        SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, 1, 16, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let s = st();
            let t = s.started.elapsed().as_secs_f32();
            match s.phase {
                Phase::Closing if !process_running(s.pid) => {
                    s.phase = Phase::Installing;
                    s.sub = s.restart_sub.clone();
                }
                Phase::Installing if app_running() => {
                    s.phase = Phase::Done;
                    s.done_at = Some(Instant::now());
                    s.title = s.done_title.clone();
                    s.sub = s.done_sub.clone();
                }
                _ => {}
            }
            if t > 180.0 && s.phase != Phase::Done {
                s.phase = Phase::Done;
                s.done_at = Some(Instant::now());
            }
            let alpha = match s.done_at {
                Some(d) => {
                    let k = d.elapsed().as_secs_f32();
                    if k < 0.9 {
                        1.0
                    } else {
                        1.0 - (k - 0.9) / 0.35
                    }
                }
                None => (t / 0.25).min(1.0),
            };
            if alpha <= 0.0 {
                DestroyWindow(hwnd);
                return 0;
            }
            SetLayeredWindowAttributes(hwnd, 0, (alpha.clamp(0.0, 1.0) * 255.0) as u8, LWA_ALPHA);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let s = st();
            let px = |v: f32| (v * s.scale) as i32;
            let (w, h) = (px(W), px(H));
            let mem = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, w, h);
            let old_bmp = SelectObject(mem, bmp);

            let full = RECT { left: 0, top: 0, right: w, bottom: h };
            let bg = CreateSolidBrush(rgb(12, 12, 20));
            FillRect(mem, &full, bg);
            DeleteObject(bg);
            let accent = CreateSolidBrush(rgb(124, 92, 255));
            FillRect(mem, &RECT { left: 0, top: 0, right: w, bottom: px(3.0) }, accent);
            DeleteObject(accent);

            if !s.icon.is_null() {
                let sz = px(88.0);
                DrawIconEx(mem, (w - sz) / 2, px(22.0), s.icon, sz, sz, 0, std::ptr::null_mut(), DI_NORMAL);
            }

            SetBkMode(mem, TRANSPARENT as _);
            let face = wide("Segoe UI");
            let font = |size: f32, weight: i32| CreateFontW(-px(size), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            let f1 = font(18.0, 700);
            let old_font = SelectObject(mem, f1);
            SetTextColor(mem, rgb(242, 242, 250));
            let mut r1 = RECT { left: px(16.0), top: px(118.0), right: w - px(16.0), bottom: px(146.0) };
            DrawTextW(mem, s.title.as_mut_ptr(), -1, &mut r1, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            let f2 = font(13.0, 400);
            SelectObject(mem, f2);
            SetTextColor(mem, rgb(165, 165, 190));
            let mut r2 = RECT { left: px(16.0), top: px(148.0), right: w - px(16.0), bottom: px(170.0) };
            DrawTextW(mem, s.sub.as_mut_ptr(), -1, &mut r2, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            SelectObject(mem, old_font);
            DeleteObject(f1);
            DeleteObject(f2);

            let (bx, by, bw, bh) = (px(60.0), px(192.0), w - px(120.0), px(6.0));
            let no_pen = CreatePen(PS_NULL, 0, 0);
            let old_pen = SelectObject(mem, no_pen);
            let track = CreateSolidBrush(rgb(36, 34, 56));
            let ob = SelectObject(mem, track);
            RoundRect(mem, bx, by, bx + bw, by + bh, bh, bh);
            SelectObject(mem, ob);
            DeleteObject(track);
            if s.phase == Phase::Done {
                let b = CreateSolidBrush(rgb(61, 220, 151));
                let ob = SelectObject(mem, b);
                RoundRect(mem, bx, by, bx + bw, by + bh, bh, bh);
                SelectObject(mem, ob);
                DeleteObject(b);
            } else {
                let t = s.started.elapsed().as_secs_f32();
                let seg = bw * 2 / 5;
                let pos = ((t * 0.7).fract() * (bw + seg) as f32) as i32 - seg;
                let stops = [(124.0f32, 92.0f32, 255.0f32), (195.0, 75.0, 255.0), (255.0, 79.0, 163.0)];
                let n = 24;
                for i in 0..n {
                    let f = i as f32 / (n - 1) as f32;
                    let (c0, c1, k) = if f < 0.5 { (stops[0], stops[1], f * 2.0) } else { (stops[1], stops[2], (f - 0.5) * 2.0) };
                    let mix = |a: f32, b: f32| (a + (b - a) * k) as u8;
                    let a = (bx + pos + seg * i / n).max(bx);
                    let e = (bx + pos + seg * (i + 1) / n).min(bx + bw);
                    if e > a {
                        let b = CreateSolidBrush(rgb(mix(c0.0, c1.0), mix(c0.1, c1.1), mix(c0.2, c1.2)));
                        FillRect(mem, &RECT { left: a, top: by, right: e, bottom: by + bh }, b);
                        DeleteObject(b);
                    }
                }
            }
            SelectObject(mem, old_pen);
            DeleteObject(no_pen);

            BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old_bmp);
            DeleteObject(bmp);
            DeleteDC(mem);
            EndPaint(hwnd, &ps);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn spawn(version: &str) {
    let Ok(exe) = std::env::current_exe() else { return };
    let copy = std::env::temp_dir().join(format!("ClipsFlow-Update-{}.exe", std::process::id()));
    if std::fs::copy(&exe, &copy).is_err() {
        return;
    }
    let _ = std::process::Command::new(&copy).args(["--update-splash", &std::process::id().to_string(), version]).spawn();
}

pub fn cleanup() {
    if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("ClipsFlow-Update-") && n.ends_with(".exe") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}
