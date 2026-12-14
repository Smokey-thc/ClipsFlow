use std::path::{Path, PathBuf};
use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, PrivateExtractIconsW, DI_NORMAL, HICON};

pub const SIZE: usize = 64;

pub fn dir() -> PathBuf {
    let d = crate::paths::local_dir().join("game-icons");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn path(id: &str) -> PathBuf {
    let safe: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    dir().join(format!("{safe}.rgba"))
}

pub fn ensure(id: &str, exe: Option<&Path>, pid: u32) {
    if id.is_empty() || id == crate::games::DESKTOP.id || path(id).exists() {
        return;
    }
    let px = exe.filter(|e| e.is_file()).and_then(extract).or_else(|| {
        let icon = crate::native::capture::window_icon(pid)? as HICON;
        unsafe { render(icon) }
    });
    if let Some(px) = px {
        let out = path(id);
        let tmp = out.with_extension("tmp");
        if std::fs::write(&tmp, &px).is_ok() {
            let _ = std::fs::rename(&tmp, &out);
        }
    }
}

pub fn load(id: &str) -> Option<Vec<u8>> {
    let px = std::fs::read(path(id)).ok()?;
    (px.len() == SIZE * SIZE * 4).then_some(px)
}

fn extract(exe: &Path) -> Option<Vec<u8>> {
    let mut wide: Vec<u16> = exe.as_os_str().encode_wide_vec();
    wide.resize(wide.len().max(260), 0);
    let mut icon: HICON = std::ptr::null_mut();
    let n = unsafe { PrivateExtractIconsW(wide.as_ptr(), 0, SIZE as i32, SIZE as i32, &mut icon, std::ptr::null_mut(), 1, 0) };
    if n == 0 || n == u32::MAX || icon.is_null() {
        return None;
    }
    let px = unsafe { render(icon) };
    unsafe { DestroyIcon(icon) };
    px
}

unsafe fn draw_on(icon: HICON, bg: u8) -> Option<Vec<u8>> {
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: SIZE as i32,
        biHeight: -(SIZE as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..std::mem::zeroed()
    };
    let dc = CreateCompatibleDC(std::ptr::null_mut());
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        DeleteDC(dc);
        return None;
    }
    let old = SelectObject(dc, bmp);
    std::ptr::write_bytes(bits as *mut u8, bg, SIZE * SIZE * 4);
    let ok = DrawIconEx(dc, 0, 0, icon, SIZE as i32, SIZE as i32, 0, std::ptr::null_mut(), DI_NORMAL) != 0;
    let px = std::slice::from_raw_parts(bits as *const u8, SIZE * SIZE * 4).to_vec();
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    ok.then_some(px)
}

unsafe fn render(icon: HICON) -> Option<Vec<u8>> {
    let black = draw_on(icon, 0)?;
    let white = draw_on(icon, 255)?;
    let mut out = vec![0u8; SIZE * SIZE * 4];
    for i in 0..SIZE * SIZE {
        let (b, w) = (&black[i * 4..i * 4 + 3], &white[i * 4..i * 4 + 3]);
        let diff = (0..3).map(|k| w[k] as i32 - b[k] as i32).max().unwrap_or(255).clamp(0, 255);
        let a = 255 - diff;
        out[i * 4 + 3] = a as u8;
        if a > 0 {
            for k in 0..3 {
                out[i * 4 + 2 - k] = ((b[k] as i32 * 255) / a).min(255) as u8;
            }
        }
    }
    out.as_chunks::<4>().0.iter().any(|p| p[3] > 0).then_some(out)
}

trait WideVec {
    fn encode_wide_vec(&self) -> Vec<u16>;
}

impl WideVec for std::ffi::OsStr {
    fn encode_wide_vec(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(std::iter::once(0)).collect()
    }
}
