use std::ffi::c_void;

pub type AmfResult = i32;
pub const AMF_OK: i32 = 0;
pub const AMF_EOF: i32 = 23;
pub const AMF_REPEAT: i32 = 24;
pub const AMF_INPUT_FULL: i32 = 25;
pub const AMF_NEED_MORE_INPUT: i32 = 44;

pub const SURFACE_NV12: i32 = 1;
pub const DX11_1: i32 = 111;

pub fn result_name(r: AmfResult) -> String {
    const N: [&str; 46] = [
        "OK", "FAIL", "UNEXPECTED", "ACCESS_DENIED", "INVALID_ARG", "OUT_OF_RANGE", "OUT_OF_MEMORY", "INVALID_POINTER", "NO_INTERFACE", "NOT_IMPLEMENTED",
        "NOT_SUPPORTED", "NOT_FOUND", "ALREADY_INITIALIZED", "NOT_INITIALIZED", "INVALID_FORMAT", "WRONG_STATE", "FILE_NOT_OPEN", "NO_DEVICE", "DIRECTX_FAILED",
        "OPENCL_FAILED", "GLX_FAILED", "XV_FAILED", "ALSA_FAILED", "EOF", "REPEAT", "INPUT_FULL", "RESOLUTION_CHANGED", "RESOLUTION_UPDATED", "INVALID_DATA_TYPE",
        "INVALID_RESOLUTION", "CODEC_NOT_SUPPORTED", "SURFACE_FORMAT_NOT_SUPPORTED", "SURFACE_MUST_BE_SHARED", "DECODER_NOT_PRESENT", "DECODER_SURFACE_ALLOCATION_FAILED",
        "DECODER_NO_FREE_SURFACES", "ENCODER_NOT_PRESENT", "DEM_ERROR", "DEM_PROPERTY_READONLY", "DEM_REMOTE_DISPLAY_CREATE_FAILED", "DEM_START_ENCODING_FAILED",
        "DEM_QUERY_OUTPUT_FAILED", "TAN_CLIPPING_WAS_REQUIRED", "TAN_UNSUPPORTED_VERSION", "NEED_MORE_INPUT", "VULKAN_FAILED",
    ];
    format!("{} ({r})", N.get(r as usize).copied().unwrap_or("?"))
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Variant {
    pub ty: i32,
    _pad: i32,
    pub v: [u64; 2],
}
impl Variant {
    pub fn empty() -> Self {
        Self { ty: 0, _pad: 0, v: [0, 0] }
    }
    pub fn int(x: i64) -> Self {
        Self { ty: 2, _pad: 0, v: [x as u64, 0] }
    }
    pub fn boolean(b: bool) -> Self {
        Self { ty: 1, _pad: 0, v: [b as u64, 0] }
    }
    pub fn size(w: i32, h: i32) -> Self {
        Self { ty: 5, _pad: 0, v: [(w as u32 as u64) | ((h as u32 as u64) << 32), 0] }
    }
    pub fn rate(num: u32, den: u32) -> Self {
        Self { ty: 7, _pad: 0, v: [(num as u64) | ((den as u64) << 32), 0] }
    }
}

#[repr(C)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);
pub const IID_BUFFER: Guid = Guid(0xb04b7248, 0xb6f0, 0x4321, [0xb6, 0x91, 0xba, 0xa4, 0x74, 0x0f, 0x9f, 0xcb]);

unsafe fn vf<T: Copy>(obj: *mut c_void, idx: usize) -> T {
    let vt = *(obj as *const *const usize);
    std::mem::transmute_copy(&*vt.add(idx))
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub unsafe fn release(obj: *mut c_void) {
    if !obj.is_null() {
        vf::<extern "system" fn(*mut c_void) -> i32>(obj, 1)(obj);
    }
}
pub unsafe fn query_interface(obj: *mut c_void, iid: &Guid) -> Result<*mut c_void, AmfResult> {
    let mut out = std::ptr::null_mut();
    let r = vf::<extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32>(obj, 2)(obj, iid, &mut out);
    if r == AMF_OK { Ok(out) } else { Err(r) }
}
pub unsafe fn set_property(obj: *mut c_void, name: &str, v: Variant) -> AmfResult {
    let n = wide(name);
    vf::<extern "system" fn(*mut c_void, *const u16, Variant) -> i32>(obj, 3)(obj, n.as_ptr(), v)
}
pub unsafe fn get_property(obj: *mut c_void, name: &str) -> Option<Variant> {
    let n = wide(name);
    let mut v = Variant::empty();
    (vf::<extern "system" fn(*mut c_void, *const u16, *mut Variant) -> i32>(obj, 4)(obj, n.as_ptr(), &mut v) == AMF_OK).then_some(v)
}

pub struct Runtime {
    _lib: windows::Win32::Foundation::HMODULE,
    pub version: u64,
    pub path: String,
    factory: *mut c_void,
}

pub fn version_text(v: u64) -> String {
    format!("{}.{}.{}.{}", v >> 48, (v >> 32) & 0xFFFF, (v >> 16) & 0xFFFF, v & 0xFFFF)
}

impl Runtime {
    pub fn load() -> Result<Self, String> {
        use windows::core::{s, w};
        use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetProcAddress, LoadLibraryW};
        unsafe {
            let lib = LoadLibraryW(w!("amfrt64.dll")).map_err(|e| format!("amfrt64.dll nicht ladbar: {}", super::hr(&e)))?;
            let mut buf = [0u16; 400];
            let n = GetModuleFileNameW(Some(lib), &mut buf) as usize;
            let path = String::from_utf16_lossy(&buf[..n]);
            let qv = GetProcAddress(lib, s!("AMFQueryVersion")).ok_or("AMFQueryVersion fehlt")?;
            let init = GetProcAddress(lib, s!("AMFInit")).ok_or("AMFInit fehlt")?;
            let qv: extern "C" fn(*mut u64) -> i32 = std::mem::transmute(qv);
            let init: extern "C" fn(u64, *mut *mut c_void) -> i32 = std::mem::transmute(init);
            let mut version = 0u64;
            let r = qv(&mut version);
            if r != AMF_OK {
                return Err(format!("AMFQueryVersion: {}", result_name(r)));
            }
            let mut factory = std::ptr::null_mut();
            let r = init(version, &mut factory);
            if r != AMF_OK || factory.is_null() {
                return Err(format!("AMFInit({}): {}", version_text(version), result_name(r)));
            }
            Ok(Self { _lib: lib, version, path, factory })
        }
    }

    pub fn create_context(&self) -> Result<*mut c_void, AmfResult> {
        let mut ctx = std::ptr::null_mut();
        let r = unsafe { vf::<extern "system" fn(*mut c_void, *mut *mut c_void) -> i32>(self.factory, 0)(self.factory, &mut ctx) };
        if r == AMF_OK { Ok(ctx) } else { Err(r) }
    }

    pub fn create_component(&self, ctx: *mut c_void, id: &str) -> Result<*mut c_void, AmfResult> {
        let mut comp = std::ptr::null_mut();
        let n = wide(id);
        let r = unsafe { vf::<extern "system" fn(*mut c_void, *mut c_void, *const u16, *mut *mut c_void) -> i32>(self.factory, 1)(self.factory, ctx, n.as_ptr(), &mut comp) };
        if r == AMF_OK { Ok(comp) } else { Err(r) }
    }
}

pub unsafe fn ctx_init_dx11(ctx: *mut c_void, device: *mut c_void) -> AmfResult {
    vf::<extern "system" fn(*mut c_void, *mut c_void, i32) -> i32>(ctx, 18)(ctx, device, DX11_1)
}
pub unsafe fn ctx_terminate(ctx: *mut c_void) -> AmfResult {
    vf::<extern "system" fn(*mut c_void) -> i32>(ctx, 13)(ctx)
}
pub unsafe fn ctx_surface_from_dx11(ctx: *mut c_void, tex: *mut c_void) -> Result<*mut c_void, AmfResult> {
    let mut s = std::ptr::null_mut();
    let r = vf::<extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void, *mut c_void) -> i32>(ctx, 49)(ctx, tex, &mut s, std::ptr::null_mut());
    if r == AMF_OK { Ok(s) } else { Err(r) }
}

pub unsafe fn comp_init(c: *mut c_void, format: i32, w: i32, h: i32) -> AmfResult {
    vf::<extern "system" fn(*mut c_void, i32, i32, i32) -> i32>(c, 17)(c, format, w, h)
}
pub unsafe fn comp_terminate(c: *mut c_void) -> AmfResult {
    vf::<extern "system" fn(*mut c_void) -> i32>(c, 19)(c)
}
pub unsafe fn comp_drain(c: *mut c_void) -> AmfResult {
    vf::<extern "system" fn(*mut c_void) -> i32>(c, 20)(c)
}
pub unsafe fn comp_submit(c: *mut c_void, data: *mut c_void) -> AmfResult {
    vf::<extern "system" fn(*mut c_void, *mut c_void) -> i32>(c, 22)(c, data)
}
pub unsafe fn comp_query(c: *mut c_void) -> (AmfResult, *mut c_void) {
    let mut d = std::ptr::null_mut();
    let r = vf::<extern "system" fn(*mut c_void, *mut *mut c_void) -> i32>(c, 23)(c, &mut d);
    (r, d)
}

pub unsafe fn data_set_pts(d: *mut c_void, pts: i64) {
    vf::<extern "system" fn(*mut c_void, i64)>(d, 19)(d, pts)
}
pub unsafe fn data_get_pts(d: *mut c_void) -> i64 {
    vf::<extern "system" fn(*mut c_void) -> i64>(d, 20)(d)
}
pub unsafe fn data_set_duration(d: *mut c_void, dur: i64) {
    vf::<extern "system" fn(*mut c_void, i64)>(d, 21)(d, dur)
}
pub unsafe fn buffer_bytes(b: *mut c_void) -> Vec<u8> {
    let size = vf::<extern "system" fn(*mut c_void) -> usize>(b, 24)(b);
    let ptr = vf::<extern "system" fn(*mut c_void) -> *const u8>(b, 25)(b);
    if ptr.is_null() || size == 0 {
        return Vec::new();
    }
    std::slice::from_raw_parts(ptr, size).to_vec()
}
