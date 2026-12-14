use windows::core::{Interface, Result};
use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
use windows::Win32::Graphics::Gdi::HMONITOR;

use super::Log;

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub name: String,
    pub vendor: u32,
    pub luid: LUID,
    pub driver: String,
}

pub struct GpuLock(ID3D11Multithread);
impl Drop for GpuLock {
    fn drop(&mut self) {
        unsafe { self.0.Leave() };
    }
}
impl Gpu {
    pub fn lock(&self) -> Option<GpuLock> {
        use windows::core::Interface;
        let mt = self.ctx.cast::<ID3D11Multithread>().ok()?;
        unsafe { mt.Enter() };
        Some(GpuLock(mt))
    }
}

pub fn vendor_name(id: u32) -> &'static str {
    match id {
        0x10DE => "NVIDIA",
        0x1002 | 0x1022 => "AMD",
        0x8086 => "Intel",
        0x1414 => "Microsoft (Software)",
        _ => "unbekannt",
    }
}

fn wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

pub fn primary_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| unsafe {
        CreateDXGIFactory1::<IDXGIFactory1>()
            .ok()
            .and_then(|f| f.EnumAdapters1(0).ok())
            .and_then(|a| a.GetDesc1().ok())
            .map(|d| wide(&d.Description))
            .unwrap_or_default()
    })
    .clone()
}

pub fn log_adapters(log: &Log) {
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return log.line("DXGI: Factory nicht erstellbar") };
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            if let Ok(d) = a.GetDesc1() {
                let mut outs = Vec::new();
                let mut o = 0;
                while let Ok(out) = a.EnumOutputs(o) {
                    if let Ok(od) = out.GetDesc() {
                        let r = od.DesktopCoordinates;
                        outs.push(format!("{} {}×{}{}", wide(&od.DeviceName), r.right - r.left, r.bottom - r.top, if r.left == 0 && r.top == 0 { " (Haupt)" } else { "" }));
                    }
                    o += 1;
                }
                log.line(&format!(
                    "GPU {i}: {} · {} (Vendor {:04X}, Device {:04X}) · {} MB VRAM · LUID {:08X}:{:08X}{} · Monitore: {}",
                    wide(&d.Description),
                    vendor_name(d.VendorId),
                    d.VendorId,
                    d.DeviceId,
                    d.DedicatedVideoMemory / 1_048_576,
                    d.AdapterLuid.HighPart,
                    d.AdapterLuid.LowPart,
                    if (d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 { " · Software" } else { "" },
                    if outs.is_empty() { "keine".into() } else { outs.join(", ") }
                ));
            }
            i += 1;
        }
    }
}

fn adapter_for_monitor(mon: HMONITOR) -> Option<IDXGIAdapter1> {
    unsafe {
        let f = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            let mut o = 0;
            while let Ok(out) = a.EnumOutputs(o) {
                if out.GetDesc().map(|d| d.Monitor == mon).unwrap_or(false) {
                    return Some(a);
                }
                o += 1;
            }
            i += 1;
        }
        None
    }
}

pub fn create(mon: HMONITOR, log: &Log) -> Result<Gpu> {
    unsafe {
        let adapter = adapter_for_monitor(mon);
        let mut device = None;
        let mut ctx = None;
        let levels: [D3D_FEATURE_LEVEL; 2] = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        let r = match &adapter {
            Some(a) => D3D11CreateDevice(a, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), flags, Some(&levels), D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)),
            None => D3D11CreateDevice(
                None,
                windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            ),
        };
        if let Err(e) = r {
            log.line(&format!("D3D11-Gerät: FEHLER {}", super::hr(&e)));
            return Err(e);
        }
        let device: ID3D11Device = device.unwrap();
        let ctx: ID3D11DeviceContext = ctx.unwrap();
        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        let dx_adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
        let d = dx_adapter.GetDesc()?;
        let driver = dx_adapter
            .CheckInterfaceSupport(&IDXGIDevice::IID)
            .map(|v| format!("{}.{}.{}.{}", (v >> 48) & 0xFFFF, (v >> 32) & 0xFFFF, (v >> 16) & 0xFFFF, v & 0xFFFF))
            .unwrap_or_default();
        let gpu = Gpu { device, ctx, name: wide(&d.Description), vendor: d.VendorId, luid: d.AdapterLuid, driver };
        log.line(&format!(
            "D3D11-Gerät auf: {} ({}, Treiber {}){}",
            gpu.name,
            vendor_name(gpu.vendor),
            gpu.driver,
            if adapter.is_none() { " – Monitor-GPU nicht gefunden, Standard-GPU genommen" } else { "" }
        ));
        Ok(gpu)
    }
}
