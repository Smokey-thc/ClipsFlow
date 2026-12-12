use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::{implement, Interface, Ref, Result};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, BLOB, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::VT_BLOB;

const RATE: u32 = 48_000;

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(Mutex<Option<mpsc::Sender<()>>>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _op: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        if let Some(tx) = self.0.lock().unwrap().take() {
            let _ = tx.send(());
        }
        Ok(())
    }
}

pub struct ProcLoopback {
    stop: Arc<AtomicBool>,
}

impl Drop for ProcLoopback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

pub fn start(pid: u32, include: bool, ring: Arc<Mutex<VecDeque<f32>>>, last: Arc<AtomicU64>, now_ms: fn() -> u64) -> std::result::Result<ProcLoopback, String> {
    let exclude_pid = pid;
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel::<std::result::Result<(), String>>();
    let st = stop.clone();
    std::thread::Builder::new()
        .name("lc-ton-programme".into())
        .spawn(move || {
            let client = match unsafe { activate(exclude_pid, include) } {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(()));
            unsafe { run(client, &st, &ring, &last, now_ms) };
        })
        .map_err(|e| e.to_string())?;
    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(ProcLoopback { stop }),
        Ok(Err(e)) => Err(e),
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            Err("Prozess-Loopback antwortet nicht".into())
        }
    }
}

unsafe fn activate(pid: u32, include: bool) -> std::result::Result<(IAudioClient, IAudioCaptureClient), String> {
    fn e(w: &'static str) -> impl Fn(windows::core::Error) -> String {
        move |x| format!("{w}: {}", x.message())
    }
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: if include { PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } else { PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE },
            },
        },
    };
    let mut pv: PROPVARIANT = std::mem::zeroed();
    {
        let inner = &mut *pv.Anonymous.Anonymous;
        inner.vt = VT_BLOB;
        inner.Anonymous.blob = BLOB { cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32, pBlobData: &mut params as *mut _ as *mut u8 };
    }
    let (tx, rx) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Done(Mutex::new(Some(tx))).into();
    let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&pv), &handler).map_err(e("Aktivieren"))?;
    std::mem::forget(pv);
    rx.recv_timeout(Duration::from_secs(4)).map_err(|_| "Aktivieren: keine Antwort".to_string())?;
    let mut hr = windows::core::HRESULT(0);
    let mut unk: Option<windows::core::IUnknown> = None;
    op.GetActivateResult(&mut hr, &mut unk).map_err(e("Ergebnis"))?;
    hr.ok().map_err(e("Aktivieren"))?;
    let client: IAudioClient = unk.ok_or("kein Ton-Objekt")?.cast().map_err(e("IAudioClient"))?;
    let fmt = WAVEFORMATEX { wFormatTag: 3 , nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
    client
        .Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, 2_000_000, 0, &fmt, None)
        .map_err(e("Initialize"))?;
    let cap: IAudioCaptureClient = client.GetService().map_err(e("CaptureClient"))?;
    client.Start().map_err(e("Start"))?;
    Ok((client, cap))
}

pub fn sessions_report() -> String {
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(en): windows::core::Result<IMMDeviceEnumerator> = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return "kein Geräte-Enumerator".into() };
        let Ok(devs) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return "keine Geräte".into() };
        let n = devs.GetCount().unwrap_or(0);
        let mut meters = Vec::new();
        for i in 0..n {
            let Ok(d) = devs.Item(i) else { continue };
            let id = d.GetId().ok().and_then(|p| p.to_string().ok()).unwrap_or_default();
            let Ok(mgr) = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let Ok(se) = mgr.GetSessionEnumerator() else { continue };
            for k in 0..se.GetCount().unwrap_or(0) {
                let Ok(c) = se.GetSession(k) else { continue };
                let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
                let pid = c2.GetProcessId().unwrap_or(0);
                let name = if pid == 0 {
                    "Systemklänge".to_string()
                } else {
                    let mut buf = [0u16; 260];
                    let mut len = buf.len() as u32;
                    match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                        Ok(h) => {
                            let _ = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len);
                            let _ = windows::Win32::Foundation::CloseHandle(h);
                            String::from_utf16_lossy(&buf[..len as usize]).rsplit('\\').next().unwrap_or("").to_string()
                        }
                        Err(_) => format!("pid {pid}"),
                    }
                };
                let state = c.GetState().map(|s| match s.0 { 1 => "aktiv", 0 => "inaktiv", _ => "abgelaufen" }).unwrap_or("?");
                let vol = c.cast::<ISimpleAudioVolume>().ok().map(|v| (v.GetMasterVolume().unwrap_or(-1.0), v.GetMute().map(|m| m.as_bool()).unwrap_or(false)));
                meters.push((id.clone(), name, pid, state, vol, c.cast::<IAudioMeterInformation>().ok(), 0f32));
            }
        }
        for _ in 0..20 {
            for m in meters.iter_mut() {
                if let Some(mi) = &m.5 {
                    m.6 = m.6.max(mi.GetPeakValue().unwrap_or(0.0));
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        for (id, name, pid, state, vol, _, peak) in meters {
            let short = id.rsplit('}').nth(1).map(|s| s.trim_start_matches('.').trim_start_matches('{')).unwrap_or(&id).to_string();
            let (v, mute) = vol.unwrap_or((-1.0, false));
            out.push(format!("{name:<32} pid {pid:<6} {state:<9} Spitze {peak:.3}  Lautstärke {:.0} %{}  Gerät {short}", v * 100.0, if mute { " STUMM" } else { "" }));
        }
    }
    out.join("\n")
}

unsafe fn run((client, cap): (IAudioClient, IAudioCaptureClient), stop: &AtomicBool, ring: &Mutex<VecDeque<f32>>, last: &AtomicU64, now_ms: fn() -> u64) {
    let max = RATE as usize * 4;
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
        last.store(now_ms(), Ordering::Relaxed);
        loop {
            let Ok(n) = cap.GetNextPacketSize() else { return };
            if n == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let (mut frames, mut flags) = (0u32, 0u32);
            if cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() {
                return;
            }
            {
                let mut q = ring.lock().unwrap();
                if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    q.extend(std::iter::repeat(0.0).take(frames as usize * 2));
                } else {
                    let s = std::slice::from_raw_parts(data as *const f32, frames as usize * 2);
                    q.extend(s.iter().map(|v| if v.is_finite() { *v } else { 0.0 }));
                }
                while q.len() > max {
                    q.pop_front();
                }
            }
            let _ = cap.ReleaseBuffer(frames);
        }
    }
    let _ = client.Stop();
}
