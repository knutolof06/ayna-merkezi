//! Ses: Mac'in sesini çalma ve mikrofonu yakalama (WASAPI, paylaşımlı kip). Biçim iki yönde de 48 kHz,
//! 16 bit: Mac → Windows stereo, Windows → Mac mono. Yerel ağda ham PCM küçüktür (1,5 Mbit/sn) ve
//! kodlama gecikmesi eklemez.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::core::{Interface, Result, GUID};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};

use crate::util;

const RATE: usize = 48_000;
/// Çalmaya başlamadan biriken ses: Wi-Fi'deki düzensizliği örter (stereo örnek sayısı).
const START: usize = RATE * 2 * 50 / 1000;
/// Bundan çok birikirse (ağ duraklayıp toplu geldi) gecikme büyümesin diye `START`'a inilir.
const LIMIT: usize = RATE * 2 * 180 / 1000;
/// Aygıtta tutulan ses (kare).
const DEVICE: u32 = (RATE * 25 / 1000) as u32;
/// Bu kadar süre ses gelmezse aygıt bırakılır (açık ses akışı bilgisayarın uyumasını engeller).
const IDLE: Duration = Duration::from_secs(3);

/// Ayna'nın kendi çaldığı sesin oturumu. Uzak Masaüstü denetimi sesini bu süreçte, başka bir oturumda çalar: o
/// susturulunca (`remote`) Mac'in sesi etkilenmez.
const SESSION: GUID = GUID::from_u128(0x6d1f0a52_8c3e_4b7a_9f24_51c7e0a9b3d6);
/// Uzak Masaüstü sesinin oturumu ilk seste doğar ve Windows'un hatırladığı susturmayla gelebilir: bağlıyken bu
/// aralıkla denetlenir.
const REMOTE_CHECK: Duration = Duration::from_secs(2);

struct Shared {
    queue: Mutex<VecDeque<i16>>,
    wake: Condvar,
    stop: AtomicBool,
}

/// Mac sesinin çalındığı yer; bırakılınca susar.
pub struct Output {
    shared: Arc<Shared>,
}

impl Output {
    pub fn new() -> Output {
        let shared = Arc::new(Shared { queue: Mutex::new(VecDeque::new()), wake: Condvar::new(), stop: AtomicBool::new(false) });
        let s = shared.clone();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            while !s.stop.load(Ordering::SeqCst) {
                {
                    let q = s.queue.lock().unwrap();
                    if q.is_empty() {
                        drop(s.wake.wait_timeout(q, Duration::from_secs(1)).unwrap());
                        continue;
                    }
                }
                if let Err(e) = unsafe { play(&s) } {
                    util::log(&format!("Ses aygıtı açılamadı ya da değişti: {e}"));
                    std::thread::sleep(Duration::from_secs(1));
                    s.queue.lock().unwrap().clear();
                } else {
                    // Başlamaya yetmeyen artık, aygıtı boşuna yeniden açtırmasın.
                    let mut q = s.queue.lock().unwrap();
                    if q.len() < START {
                        q.clear();
                    }
                }
            }
        });
        Output { shared }
    }

    /// Küçük uçlu 16 bit stereo örnekler.
    pub fn push(&self, pcm: &[u8]) {
        let mut q = self.shared.queue.lock().unwrap();
        q.extend(pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
        trim(&mut q);
        drop(q);
        self.shared.wake.notify_one();
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.wake.notify_one();
    }
}

/// Fazla biriken ses atılır; stereo çift bozulmaz.
fn trim(q: &mut VecDeque<i16>) {
    if q.len() > LIMIT {
        let extra = (q.len() - START) & !1;
        q.drain(..extra);
    }
}

fn format(channels: u16) -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: channels,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * channels as u32 * 2,
        nBlockAlign: channels * 2,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

unsafe fn device_id(d: &IMMDevice) -> String {
    let Ok(p) = d.GetId() else { return String::new() };
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    s
}

/// Ses geldikçe çalar; aygıt değişirse, ses kesilirse ya da durdurulursa döner.
unsafe fn play(s: &Shared) -> Result<()> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
    let id = device_id(&device);
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        600_000,
        0,
        &format(2),
        Some(&SESSION),
    )?;
    let size = client.GetBufferSize()?;
    let target = DEVICE.min(size);
    let render: IAudioRenderClient = client.GetService()?;
    client.Start()?;
    let (mut buffering, mut last_sound, mut checked) = (true, Instant::now(), Instant::now());
    let result = loop {
        if s.stop.load(Ordering::SeqCst) || last_sound.elapsed() > IDLE {
            break Ok(());
        }
        if checked.elapsed() > Duration::from_secs(2) {
            checked = Instant::now();
            // Kulaklık takıldı, varsayılan aygıt değişti: yenisine geçilir.
            match devices.GetDefaultAudioEndpoint(eRender, eConsole) {
                Ok(d) if device_id(&d) == id => {}
                _ => break Ok(()),
            }
        }
        let free = match client.GetCurrentPadding() {
            Ok(p) => target.saturating_sub(p),
            Err(e) => break Err(e),
        };
        if free > 0 {
            let want = free as usize * 2;
            let mut q = s.queue.lock().unwrap();
            if buffering && q.len() >= START {
                buffering = false;
            }
            if !buffering {
                let n = want.min(q.len()) & !1;
                if n == 0 {
                    buffering = true;
                } else {
                    let chunk: Vec<i16> = q.drain(..n).collect();
                    drop(q);
                    last_sound = Instant::now();
                    let frames = (n / 2) as u32;
                    match render.GetBuffer(frames) {
                        Ok(p) => {
                            std::ptr::copy_nonoverlapping(chunk.as_ptr(), p as *mut i16, n);
                            if let Err(e) = render.ReleaseBuffer(frames, 0) {
                                break Err(e);
                            }
                        }
                        Err(e) => break Err(e),
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(4));
    };
    let _ = client.Stop();
    result
}

/// Mikrofon yakalama; bırakılınca durur.
pub struct Mic {
    stop: Arc<AtomicBool>,
}

impl Mic {
    /// `send`: 48 kHz mono 16 bit parçalar (küçük uçlu bayt).
    pub fn start(send: impl Fn(Vec<u8>) + Send + 'static) -> Mic {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            while !s.load(Ordering::SeqCst) {
                if let Err(e) = unsafe { capture(&s, &send) } {
                    util::log(&format!("Mikrofon açılamadı: {e}"));
                    for _ in 0..50 {
                        if s.load(Ordering::SeqCst) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        });
        Mic { stop }
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

unsafe fn capture(stop: &AtomicBool, send: &impl Fn(Vec<u8>)) -> Result<()> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = devices.GetDefaultAudioEndpoint(eCapture, eCommunications)?;
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        1_000_000,
        0,
        &format(1),
        None,
    )?;
    let cap: IAudioCaptureClient = client.GetService()?;
    client.Start()?;
    let result = (|| {
        while !stop.load(Ordering::SeqCst) {
            let mut out: Vec<u8> = Vec::new();
            while cap.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let bytes = frames as usize * 2;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    out.resize(out.len() + bytes, 0);
                } else {
                    out.extend_from_slice(std::slice::from_raw_parts(data, bytes));
                }
                cap.ReleaseBuffer(frames)?;
            }
            for part in out.chunks(9600) {
                send(part.to_vec());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    })();
    let _ = client.Stop();
    result
}

// ---------------------------------------------------------------------------------------------
// Uzak Masaüstü sesini susturma (bu bilgisayarda; uzak oturumun ses ayarı bağlıyken değişmez).

struct Remote {
    /// Bağlı oturum var mı ve sesi kapalı mı.
    state: Mutex<(bool, bool)>,
    wake: Condvar,
}

static REMOTE: Remote = Remote { state: Mutex::new((false, false)), wake: Condvar::new() };
static REMOTE_THREAD: std::sync::Once = std::sync::Once::new();

/// Uzak Masaüstü'nün durumu: bağlı oturum varken sesi istenen hâlde tutulur.
pub fn remote(connected: bool, muted: bool) {
    *REMOTE.state.lock().unwrap() = (connected, muted);
    REMOTE.wake.notify_one();
    if connected {
        REMOTE_THREAD.call_once(|| {
            std::thread::spawn(|| {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                loop {
                    let (connected, muted) = *REMOTE.state.lock().unwrap();
                    if connected {
                        // Ses aygıtı yoksa hata verir: sonraki turda yeniden denenir.
                        let _ = unsafe { mute_others(muted) };
                    }
                    let state = REMOTE.state.lock().unwrap();
                    if *state != (connected, muted) {
                        continue;
                    }
                    if connected {
                        drop(REMOTE.wake.wait_timeout(state, REMOTE_CHECK).unwrap());
                    } else {
                        drop(REMOTE.wake.wait(state).unwrap());
                    }
                }
            });
        });
    }
}

/// Bu sürecin, Ayna'nın kendi sesi dışındaki ses oturumları.
unsafe fn other_sessions() -> Result<Vec<ISimpleAudioVolume>> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let manager: IAudioSessionManager2 = devices.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
    let list = manager.GetSessionEnumerator()?;
    let own = format!("{SESSION:?}").to_uppercase();
    let mut out = Vec::new();
    for i in 0..list.GetCount()? {
        let Ok(control) = list.GetSession(i).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
        if control.GetProcessId().ok() != Some(std::process::id()) {
            continue;
        }
        let id = control.GetSessionIdentifier().ok().filter(|p| !p.is_null()).map(|p| {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            s
        });
        if id.is_some_and(|id| !id.to_uppercase().contains(&own)) {
            out.extend(control.cast().ok());
        }
    }
    Ok(out)
}

unsafe fn mute_others(on: bool) -> Result<()> {
    for v in other_sessions()? {
        // Biri hata verirse (o sırada kapandı) ötekiler atlanmasın.
        if v.GetMute().is_ok_and(|m| m.as_bool() != on) {
            let _ = v.SetMute(on, std::ptr::null());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backlog_is_trimmed_in_whole_frames() {
        let mut q: VecDeque<i16> = (0..LIMIT + 3).map(|i| i as i16).collect();
        trim(&mut q);
        assert!(q.len() >= START && q.len() <= START + 1);
        // Kalan ilk örnek sol kanal (çift sıra) olmalı.
        assert_eq!(q[0] & 1, 0);
        let mut small: VecDeque<i16> = vec![0; 100].into();
        trim(&mut small);
        assert_eq!(small.len(), 100);
    }

    /// Elle: kısa, kısık bir ton çalar (`cargo test plays_a_tone -- --ignored`).
    #[test]
    #[ignore]
    fn plays_a_tone() {
        let out = Output::new();
        for n in 0..50u32 {
            let pcm: Vec<u8> = (0..960u32)
                .flat_map(|i| {
                    let v = (((n * 960 + i) as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 600.0) as i16;
                    [v, v]
                })
                .flat_map(|v| v.to_le_bytes())
                .collect();
            out.push(&pcm);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(out.shared.queue.lock().unwrap().len() < LIMIT, "ses aygıtı kuyruğu boşaltmadı");
        std::thread::sleep(Duration::from_millis(300));
        assert!(out.shared.queue.lock().unwrap().len() < START, "kuyruk boşalmadı");
    }

    /// Elle (ses aygıtı ister, yalnız sessizlik çalar):
    /// `cargo test --release --locked remote_mute_leaves_our_sound -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn remote_mute_leaves_our_sound() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            // Ayna'nın sesi: kendi oturumunda.
            let ours = Output::new();
            let feed = || ours.push(&vec![0u8; START * 2 + 4096]);
            feed();
            // Uzak Masaüstü denetimi gibi: sürecin varsayılan oturumunda ikinci bir akış.
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, 600_000, 0, &format(2), None).unwrap();
            client.Start().unwrap();
            let own: IAudioSessionManager = device.Activate(CLSCTX_ALL, None).unwrap();
            let own = own.GetSimpleAudioVolume(Some(&SESSION), 0).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            feed();
            assert!(!own.GetMute().unwrap().as_bool());
            let began = Instant::now();
            mute_others(true).unwrap();
            println!("susturma {:?}", began.elapsed());
            let others = other_sessions().unwrap();
            println!("başka oturum: {}", others.len());
            assert!(!others.is_empty() && others.iter().all(|v| v.GetMute().unwrap().as_bool()));
            assert!(!own.GetMute().unwrap().as_bool(), "Ayna'nın kendi sesi de sustu");
            mute_others(false).unwrap();
            assert!(other_sessions().unwrap().iter().all(|v| !v.GetMute().unwrap().as_bool()));
            client.Stop().unwrap();
        }
    }
}
