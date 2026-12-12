use windows::core::{s, Interface, Result, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8_UNORM};

use super::gpu::Gpu;

const HLSL: &str = r#"
Texture2D<float4> src : register(t0);
SamplerState smp : register(s0);
struct VO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VO vs(uint id : SV_VertexID) {
    VO o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}
static const float3 KY = float3(0.2126, 0.7152, 0.0722);
float ps_y(VO i) : SV_Target {
    float3 c = src.Sample(smp, i.uv).rgb;
    return (16.0 + 219.0 * dot(c, KY)) / 255.0;
}
float2 ps_uv(VO i) : SV_Target {
    float3 c = src.Sample(smp, i.uv).rgb;
    float y = dot(c, KY);
    return float2(128.0 + 224.0 * (c.b - y) / 1.8556, 128.0 + 224.0 * (c.r - y) / 1.5748) / 255.0;
}
Texture2D<float4> ovl : register(t1);
cbuffer P : register(b0) { float2 osc; float cr; float useov; float cas; float2 px; float pad2; float4 d0; float4 s0; float4 d1; float4 s1; float4 m0; float4 m1; float4 m2; float4 tr[4]; };
float3 sample_cr(float2 uv) {
    float2 size;
    src.GetDimensions(size.x, size.y);
    float2 sp = uv * size;
    float2 t1 = floor(sp - 0.5) + 0.5;
    float2 f = sp - t1;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    float2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    float2 w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2;
    float2 t12 = (t1 + w2 / w12) / size;
    float2 t0 = (t1 - 1.0) / size;
    float2 t3 = (t1 + 2.0) / size;
    float3 r = 0;
    r += src.SampleLevel(smp, float2(t0.x, t0.y), 0).rgb * w0.x * w0.y;
    r += src.SampleLevel(smp, float2(t12.x, t0.y), 0).rgb * w12.x * w0.y;
    r += src.SampleLevel(smp, float2(t3.x, t0.y), 0).rgb * w3.x * w0.y;
    r += src.SampleLevel(smp, float2(t0.x, t12.y), 0).rgb * w0.x * w12.y;
    r += src.SampleLevel(smp, float2(t12.x, t12.y), 0).rgb * w12.x * w12.y;
    r += src.SampleLevel(smp, float2(t3.x, t12.y), 0).rgb * w3.x * w12.y;
    r += src.SampleLevel(smp, float2(t0.x, t3.y), 0).rgb * w0.x * w3.y;
    r += src.SampleLevel(smp, float2(t12.x, t3.y), 0).rgb * w12.x * w3.y;
    r += src.SampleLevel(smp, float2(t3.x, t3.y), 0).rgb * w3.x * w3.y;
    return saturate(r);
}
float lz(float x) {
    x = abs(x);
    if (x < 1e-4) return 1.0;
    if (x >= 3.0) return 0.0;
    float p = 3.14159265 * x;
    return 3.0 * sin(p) * sin(p / 3.0) / (p * p);
}
float3 sample_lz_h(float2 uv) {
    float2 size;
    src.GetDimensions(size.x, size.y);
    float sp = uv.x * size.x;
    float c0 = floor(sp - 0.5) + 0.5;
    float3 r = 0;
    float ws = 0;
    [unroll] for (int k = -2; k <= 3; k++) {
        float px = c0 + k;
        float w = lz(sp - px);
        r += src.SampleLevel(smp, float2(px / size.x, uv.y), 0).rgb * w;
        ws += w;
    }
    return saturate(r / ws);
}
float3 sample_cas(float2 uv) {
    float3 a = src.SampleLevel(smp, uv + float2(0, -px.y), 0).rgb;
    float3 b = src.SampleLevel(smp, uv + float2(-px.x, 0), 0).rgb;
    float3 c = src.SampleLevel(smp, uv, 0).rgb;
    float3 d = src.SampleLevel(smp, uv + float2(px.x, 0), 0).rgb;
    float3 e = src.SampleLevel(smp, uv + float2(0, px.y), 0).rgb;
    float3 mn = min(a, min(b, min(c, min(d, e))));
    float3 mx = max(a, max(b, max(c, max(d, e))));
    float3 amp = sqrt(saturate(min(mn, 1.0 - mx) / max(mx, 1e-4)));
    float3 w = amp * (-1.0 / lerp(8.0, 5.0, cas));
    return saturate((a * w + b * w + d * w + e * w + c) / (1.0 + 4.0 * w));
}
float3 scaled_rgb(float2 uv) {
    return cr > 1.5 ? sample_lz_h(uv) : cr > 0.5 ? sample_cr(uv) : src.Sample(smp, uv).rgb;
}
float4 ps_scale(VO i) : SV_Target {
    return float4(scaled_rgb(i.uv), 1.0);
}
float3 tile(float3 c, float2 p, float4 d, float4 s) {
    if (d.z <= 0.0) return c;
    float2 q = (p - d.xy) / d.zw;
    if (any(q < 0.0) || any(q > 1.0)) return c;
    float4 o = ovl.SampleLevel(smp, s.xy + q * s.zw, 0);
    return o.rgb + c * (1.0 - o.a);
}
float aa(float d) { return saturate(0.5 - d); }
float3 mouse_dot(float3 c, float2 q) {
    if (m1.y < 0.5 || distance(q, m0.xy) > m2.z) return c;
    float2 ctr = m0.xy;
    float2 dp = m0.zw;
    float u = m1.x;
    float k = m1.z;
    float3 glowc = float3(0.78, 0.45, 1.0);
    bool neon = m1.y < 1.5;
    if (neon) {
        int n = (int)m1.w;
        [loop] for (int i = 0; i < 8; i++) {
            if (i >= n) break;
            float4 t4 = tr[i / 2];
            float2 pt = (i % 2 == 0) ? t4.xy : t4.zw;
            float tt = (i + 1.0) / (n + 1.0);
            c = lerp(c, float3(0.75, 0.4, 1.0), 0.3 * tt * aa(distance(q, pt) - u * 0.11 * tt));
        }
    }
    if (k > 0.02) {
        float2 ab = dp - ctr;
        float t = saturate(dot(q - ctr, ab) / max(dot(ab, ab), 1e-4));
        float d = distance(q, ctr + ab * t);
        float3 g = t < 0.5 ? lerp(float3(0.486, 0.361, 1.0), float3(0.765, 0.294, 1.0), t * 2.0) : lerp(float3(0.765, 0.294, 1.0), float3(1.0, 0.31, 0.639), t * 2.0 - 1.0);
        c = lerp(c, g, aa(d - max(u * 0.07, 2.0) * 0.5));
    }
    float dd = distance(q, dp);
    if (neon) {
        c = lerp(c, glowc, 0.08 * aa(dd - u * 0.32));
        c = lerp(c, glowc, 0.16 * aa(dd - u * 0.22));
        c = lerp(c, glowc, 0.32 * aa(dd - u * 0.15));
        c = lerp(c, float3(1.0, 1.0, 1.0), aa(dd - u * 0.09));
    } else {
        bool mv = k > 0.02;
        c = lerp(c, glowc, (mv ? 0.35 : 0.15) * aa(dd - u * 0.2));
        c = lerp(c, float3(1.0, 1.0, 1.0), (mv ? 1.0 : 0.6) * aa(dd - u * 0.08));
    }
    return c;
}
float3 comp(float2 uv) {
    float3 c = cas > 0.0 ? sample_cas(uv) : scaled_rgb(uv);
    if (useov > 0.5) {
        float2 p = uv * osc;
        c = tile(c, p, d0, s0);
        c = tile(c, p, d1, s1);
        c = mouse_dot(c, p * m2.xy);
    }
    return c;
}
float ps_y_ov(VO i) : SV_Target {
    float3 c = comp(i.uv);
    return (16.0 + 219.0 * dot(c, KY)) / 255.0;
}
float2 ps_uv_ov(VO i) : SV_Target {
    float3 c = comp(i.uv);
    float y = dot(c, KY);
    return float2(128.0 + 224.0 * (c.b - y) / 1.8556, 128.0 + 224.0 * (c.r - y) / 1.5748) / 255.0;
}
"#;

fn compile(entry: PCSTR, target: PCSTR) -> std::result::Result<ID3DBlob, String> {
    unsafe {
        let mut code = None;
        let mut err = None;
        let r = D3DCompile(HLSL.as_ptr() as _, HLSL.len(), s!("lightclips"), None, None, entry, target, 0, 0, &mut code, Some(&mut err));
        if let Err(e) = r {
            let msg = err
                .map(|b: ID3DBlob| String::from_utf8_lossy(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize())).into_owned())
                .unwrap_or_default();
            return Err(format!("{} {msg}", super::hr(&e)));
        }
        Ok(code.unwrap())
    }
}

fn bytes(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }
}

pub type OvIn<'a> = (&'a ID3D11ShaderResourceView, [f32; 44]);

pub struct Shader {
    vs: ID3D11VertexShader,
    ps_y: ID3D11PixelShader,
    ps_uv: ID3D11PixelShader,
    smp: ID3D11SamplerState,
    srvs: std::cell::RefCell<Vec<(ID3D11Texture2D, ID3D11ShaderResourceView)>>,
    ov: std::cell::RefCell<Option<(ID3D11PixelShader, ID3D11PixelShader, ID3D11Buffer)>>,
    stretch: std::cell::RefCell<Option<(ID3D11PixelShader, u32, u32, ID3D11RenderTargetView, ID3D11ShaderResourceView)>>,
}

impl Shader {
    pub fn new(gpu: &Gpu) -> std::result::Result<Self, String> {
        let vs_b = compile(s!("vs"), s!("vs_5_0"))?;
        let y_b = compile(s!("ps_y"), s!("ps_5_0"))?;
        let uv_b = compile(s!("ps_uv"), s!("ps_5_0"))?;
        let e = |e: windows::core::Error| super::hr(&e);
        unsafe {
            let (mut vs, mut py, mut puv, mut smp) = (None, None, None, None);
            gpu.device.CreateVertexShader(bytes(&vs_b), None, Some(&mut vs)).map_err(e)?;
            gpu.device.CreatePixelShader(bytes(&y_b), None, Some(&mut py)).map_err(e)?;
            gpu.device.CreatePixelShader(bytes(&uv_b), None, Some(&mut puv)).map_err(e)?;
            let sd = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            gpu.device.CreateSamplerState(&sd, Some(&mut smp)).map_err(e)?;
            Ok(Self { vs: vs.unwrap(), ps_y: py.unwrap(), ps_uv: puv.unwrap(), smp: smp.unwrap(), srvs: Default::default(), ov: Default::default(), stretch: Default::default() })
        }
    }

    pub fn targets(gpu: &Gpu, nv12: &ID3D11Texture2D) -> Result<(ID3D11RenderTargetView, ID3D11RenderTargetView)> {
        unsafe {
            let mk = |fmt| D3D11_RENDER_TARGET_VIEW_DESC {
                Format: fmt,
                ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 } },
            };
            let (mut y, mut uv) = (None, None);
            gpu.device.CreateRenderTargetView(nv12, Some(&mk(DXGI_FORMAT_R8_UNORM)), Some(&mut y))?;
            gpu.device.CreateRenderTargetView(nv12, Some(&mk(DXGI_FORMAT_R8G8_UNORM)), Some(&mut uv))?;
            Ok((y.unwrap(), uv.unwrap()))
        }
    }

    fn ov_shaders(&self, gpu: &Gpu) -> Result<(ID3D11PixelShader, ID3D11PixelShader, ID3D11Buffer)> {
        if let Some(o) = self.ov.borrow().as_ref() {
            return Ok(o.clone());
        }
        let fail = |e: String| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e);
        let y_b = compile(s!("ps_y_ov"), s!("ps_5_0")).map_err(fail)?;
        let uv_b = compile(s!("ps_uv_ov"), s!("ps_5_0")).map_err(fail)?;
        unsafe {
            let (mut py, mut puv, mut cb) = (None, None, None);
            gpu.device.CreatePixelShader(bytes(&y_b), None, Some(&mut py))?;
            gpu.device.CreatePixelShader(bytes(&uv_b), None, Some(&mut puv))?;
            let bd = D3D11_BUFFER_DESC { ByteWidth: 208, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
            gpu.device.CreateBuffer(&bd, None, Some(&mut cb))?;
            let o = (py.unwrap(), puv.unwrap(), cb.unwrap());
            *self.ov.borrow_mut() = Some(o.clone());
            Ok(o)
        }
    }

    fn stretch_target(&self, gpu: &Gpu, w: u32, h: u32) -> Result<(ID3D11PixelShader, ID3D11RenderTargetView, ID3D11ShaderResourceView)> {
        if let Some((ps, sw, sh, rtv, srv)) = self.stretch.borrow().as_ref() {
            if (*sw, *sh) == (w, h) {
                return Ok((ps.clone(), rtv.clone(), srv.clone()));
            }
        }
        let fail = |e: String| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e);
        let b = compile(s!("ps_scale"), s!("ps_5_0")).map_err(fail)?;
        unsafe {
            let mut ps = None;
            gpu.device.CreatePixelShader(bytes(&b), None, Some(&mut ps))?;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            gpu.device.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let tex = tex.unwrap();
            let (mut rtv, mut srv) = (None, None);
            gpu.device.CreateRenderTargetView(&tex, None, Some(&mut rtv))?;
            gpu.device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
            let (ps, rtv, srv) = (ps.unwrap(), rtv.unwrap(), srv.unwrap());
            *self.stretch.borrow_mut() = Some((ps.clone(), w, h, rtv.clone(), srv.clone()));
            Ok((ps, rtv, srv))
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, gpu: &Gpu, src: &ID3D11Texture2D, in_w: u32, in_h: u32, rt: &(ID3D11RenderTargetView, ID3D11RenderTargetView), out_w: u32, out_h: u32, ovl: Option<OvIn>) -> Result<()> {
        let overlay = ovl.map(|o| o.0);
        let tiles = ovl.map(|o| o.1).unwrap_or([0.0; 44]);
        static ENV: std::sync::OnceLock<(bool, bool, f32)> = std::sync::OnceLock::new();
        let &(bilinear, force_cr, cas_env) = ENV.get_or_init(|| {
            (std::env::var("LC_STRETCH_BILINEAR").is_ok(), std::env::var("LC_STRETCH_CR").is_ok(), std::env::var("LC_STRETCH_CAS").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.8))
        });
        let scaled = (in_w != out_w || in_h != out_h) && !bilinear;
        let ov = if overlay.is_some() || (in_w != out_w || in_h != out_h) { Some(self.ov_shaders(gpu)?) } else { None };
        unsafe {
            let mut td = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut td);
            let srv = {
                let mut cache = self.srvs.borrow_mut();
                match cache.iter().find(|(t, _)| t == src) {
                    Some((_, v)) => Some(v.clone()),
                    None => {
                        let mut v = None;
                        gpu.device.CreateShaderResourceView(src, None, Some(&mut v))?;
                        if cache.len() >= 6 {
                            cache.clear();
                        }
                        cache.push((src.clone(), v.clone().unwrap()));
                        v
                    }
                }
            };
            let ctx = &gpu.ctx;
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShaderResources(0, Some(&[srv]));
            ctx.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            ctx.OMSetBlendState(None, None, u32::MAX);
            ctx.RSSetState(None);
            let sx = td.Width as f32 / in_w.max(1) as f32;
            let sy = td.Height as f32 / in_h.max(1) as f32;
            let mut stretch_pass = false;
            let (ps_y, ps_uv) = match (&ov, overlay) {
                (Some((py, puv, cb)), o) => {
                    ctx.OMSetRenderTargets(None, None);
                    ctx.GSSetShader(None, None);
                    ctx.HSSetShader(None, None);
                    ctx.DSSetShader(None, None);
                    ctx.OMSetDepthStencilState(None, 0);
                    ctx.PSSetSamplers(1, Some(&[None]));
                    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                    ctx.Map(cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
                    let filt = if !scaled { 0.0f32 } else if in_h == out_h && !force_cr { 2.0 } else { 1.0 };
                    let cas = if scaled { cas_env } else { 0.0 };
                    let put = |m: &D3D11_MAPPED_SUBRESOURCE, head: [f32; 8]| {
                        let mut all = [0.0f32; 52];
                        all[..8].copy_from_slice(&head);
                        all[8..].copy_from_slice(&tiles);
                        std::ptr::copy_nonoverlapping(all.as_ptr(), m.pData as *mut f32, 52);
                    };
                    if cas > 0.0 {
                        put(&m, [sx, sy, filt, 0.0, 0.0, 0.0, 0.0, 0.0f32]);
                        ctx.Unmap(cb, 0);
                        ctx.PSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
                        let (ps_s, rtv_s, srv_s) = self.stretch_target(gpu, out_w, out_h)?;
                        ctx.OMSetRenderTargets(Some(&[Some(rtv_s)]), None);
                        ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: out_w as f32 * sx, Height: out_h as f32 * sy, MinDepth: 0.0, MaxDepth: 1.0 }]));
                        ctx.PSSetShader(&ps_s, None);
                        ctx.Draw(3, 0);
                        ctx.OMSetRenderTargets(None, None);
                        ctx.PSSetShaderResources(0, Some(&[Some(srv_s)]));
                        let mut m2 = D3D11_MAPPED_SUBRESOURCE::default();
                        ctx.Map(cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m2))?;
                        put(&m2, [1.0, 1.0, 0.0, o.is_some() as u8 as f32, cas, 1.0 / out_w as f32, 1.0 / out_h as f32, 0.0f32]);
                        ctx.Unmap(cb, 0);
                        stretch_pass = true;
                    } else {
                        put(&m, [sx, sy, filt, o.is_some() as u8 as f32, 0.0, 0.0, 0.0, 0.0f32]);
                        ctx.Unmap(cb, 0);
                    }
                    ctx.PSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
                    if let Some(o) = o {
                        ctx.PSSetShaderResources(1, Some(&[Some(o.clone())]));
                    }
                    (py, puv)
                }
                _ => (&self.ps_y, &self.ps_uv),
            };
            for (rtv, ps, w, h) in [(&rt.0, ps_y, out_w, out_h), (&rt.1, ps_uv, out_w / 2, out_h / 2)] {
                ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                let (vx, vy) = if stretch_pass { (1.0, 1.0) } else { (sx, sy) };
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: w as f32 * vx, Height: h as f32 * vy, MinDepth: 0.0, MaxDepth: 1.0 }]));
                ctx.PSSetShader(ps, None);
                ctx.Draw(3, 0);
            }
            ctx.OMSetRenderTargets(None, None);
            ctx.PSSetShaderResources(0, Some(&[None]));
            if overlay.is_some() {
                ctx.PSSetShaderResources(1, Some(&[None]));
            }
            let _ = gpu.device.cast::<ID3D11Device>();
        }
        Ok(())
    }
}
