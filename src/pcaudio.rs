//! Bu bilgisayarın sesini bağlı cihaza verme (`pcshare`): varsayılan çıkışın WASAPI geri döngüsü (loopback),
//! Mac'inkiyle aynı biçimde (48 kHz, 16 bit, stereo). Sessizlikte veri gitmez.
//!
//! İstenirse hoparlör susturulur: yalnız çıkış açıkken, yalnız oturum boyunca. Eski hâline dönüş üç yerde: oturum ya
//! da istek bitince (`Muted`), uygulama kapanırken (`restore`), uygulama çökmüşse bir sonraki açılışta (kayıttaki
//! işaret). Kullanıcı arada sesi kendisi açarsa karışılmaz.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{Result, PCWSTR};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};

use crate::pchost::store;
use crate::util;

const RATE: usize = 48_000;
/// Sessizlik bu kadar sürünce gönderim durur (200 ms): kısa aralar kesinti yaratmasın.
const TAIL: usize = RATE * 4 / 5;
/// Bir iletideki en çok ses.
const CHUNK: usize = 9600;
/// Ses sürücüsü takılırsa oturumun kapanışı en çok bu kadar bekler.
const STOP_WAIT: Duration = Duration::from_secs(2);
/// Susturulan çıkışın kimliği (çökmeden sonra geri açmak için).
const MUTED_SETTING: &str = "PcSusturulan";

/// Sessizliği ayıklar.
#[derive(Default)]
struct Silence {
    quiet: usize,
}

impl Silence {
    /// Parça gönderilmeli mi.
    fn passes(&mut self, pcm: &[u8]) -> bool {
        if pcm.iter().any(|&b| b != 0) {
            self.quiet = 0;
            return true;
        }
        self.quiet = self.quiet.saturating_add(pcm.len());
        self.quiet <= TAIL
    }
}

/// Oturumun ses yakalayıcısı; bırakılınca durur ve hoparlör eski hâline döner.
pub struct Loopback {
    stop: Arc<AtomicBool>,
    on: Arc<AtomicBool>,
    mute: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Loopback {
    /// `send`: küçük uçlu 16 bit stereo parçalar.
    pub fn start(send: impl Fn(Vec<u8>) + Send + 'static) -> Loopback {
        let flag = || Arc::new(AtomicBool::new(false));
        let (stop, on, mute) = (flag(), flag(), flag());
        let (s, o, m) = (stop.clone(), on.clone(), mute.clone());
        let thread = std::thread::spawn(move || run(&s, &o, &m, &send));
        Loopback { stop, on, mute, thread: Some(thread) }
    }

    pub fn set(&self, on: bool, mute: bool) {
        self.mute.store(mute, Ordering::SeqCst);
        self.on.store(on, Ordering::SeqCst);
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let Some(t) = self.thread.take() else { return };
        let until = Instant::now() + STOP_WAIT;
        while !t.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        if !t.is_finished() {
            util::log("PC paylaşımı: ses aygıtı yanıt vermiyor; oturum onsuz kapatılıyor.");
            restore(false);
        }
    }
}

fn run(stop: &AtomicBool, on: &AtomicBool, mute: &AtomicBool, send: &impl Fn(Vec<u8>)) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let live = || on.load(Ordering::SeqCst) && !stop.load(Ordering::SeqCst);
    let mut logged = false;
    while !stop.load(Ordering::SeqCst) {
        if !live() {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        #[cfg(test)]
        if tests::FAKE.load(Ordering::SeqCst) {
            tests::fake(&live, send);
            continue;
        }
        if let Err(e) = unsafe { capture(&live, mute, send) } {
            if !std::mem::replace(&mut logged, true) {
                util::log(&format!("PC paylaşımı: ses yakalanamadı ({e}); yeniden denenecek."));
            }
            let until = Instant::now() + Duration::from_secs(2);
            while live() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

unsafe fn device_id(d: &IMMDevice) -> String {
    let Ok(p) = d.GetId() else { return String::new() };
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    s
}

/// Varsayılan çıkışı dinler; aygıt değişince ya da istek bitince döner.
unsafe fn capture(live: &impl Fn() -> bool, mute: &AtomicBool, send: &impl Fn(Vec<u8>)) -> Result<()> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
    let id = device_id(&device);
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 2,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * 4,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        2_000_000,
        0,
        &format,
        None,
    )?;
    let cap: IAudioCaptureClient = client.GetService()?;
    client.Start()?;
    let mut silence = Silence::default();
    let mut muted: Option<Muted> = None;
    let mut asked = false;
    let mut checked = Instant::now();
    let result = (|| {
        while live() {
            // Yalnız istek değişince: kullanıcı arada sesi kendisi açtıysa yeniden susturulmaz.
            if mute.load(Ordering::SeqCst) != asked {
                asked = !asked;
                muted = if asked { Muted::new(&device, &id) } else { None };
            }
            if checked.elapsed() > Duration::from_secs(2) {
                checked = Instant::now();
                match devices.GetDefaultAudioEndpoint(eRender, eConsole) {
                    Ok(d) if device_id(&d) == id => {}
                    _ => return Ok(()),
                }
            }
            let mut out: Vec<u8> = Vec::new();
            while cap.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let bytes = frames as usize * 4;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    out.resize(out.len() + bytes, 0);
                } else {
                    out.extend_from_slice(std::slice::from_raw_parts(data, bytes));
                }
                cap.ReleaseBuffer(frames)?;
            }
            for part in out.chunks(CHUNK) {
                if silence.passes(part) {
                    send(part.to_vec());
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    })();
    let _ = client.Stop();
    drop(muted);
    result
}

/// Susturulmuş çıkış; bırakılınca geri açılır.
struct Muted {
    volume: IAudioEndpointVolume,
}

impl Muted {
    /// Zaten sessizse dokunulmaz (kullanıcının kendi ayarı).
    unsafe fn new(device: &IMMDevice, id: &str) -> Option<Muted> {
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        if volume.GetMute().ok()?.as_bool() {
            return None;
        }
        // İşaret yazılamıyorsa susturulmaz: çökme hoparlörü kapalı bırakmasın.
        if !store::set_text(MUTED_SETTING, id) {
            return None;
        }
        let muted = Muted { volume };
        muted.volume.SetMute(true, std::ptr::null()).ok()?;
        util::log("PC paylaşımı: hoparlör bağlı cihazın isteğiyle susturuldu.");
        Some(muted)
    }
}

impl Drop for Muted {
    fn drop(&mut self) {
        unsafe {
            if self.volume.SetMute(false, std::ptr::null()).is_ok() {
                store::set_text(MUTED_SETTING, "");
                util::log("PC paylaşımı: hoparlör yeniden açıldı.");
            }
        }
    }
}

/// Önceki çalışmadan (çökme, zorla kapatma) ya da süren oturumdan kalan susturmayı kaldırır. Ses aygıtına bağlı
/// olduğundan kısa bir iş parçacığında yapılır; `wait`: bitmesi beklenir (çıkışta).
pub fn restore(wait: bool) {
    let Some(id) = store::text(MUTED_SETTING).filter(|i| !i.is_empty()) else { return };
    let t = std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let open = || -> Result<()> {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let volume: IAudioEndpointVolume = devices.GetDevice(PCWSTR(util::wide(&id).as_ptr()))?.Activate(CLSCTX_ALL, None)?;
            volume.SetMute(false, std::ptr::null())
        };
        if open().is_ok() {
            store::set_text(MUTED_SETTING, "");
            util::log("PC paylaşımı: susturulmuş kalan hoparlör yeniden açıldı.");
        }
    });
    if wait {
        let began = Instant::now();
        while !t.is_finished() && began.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Uçtan uca testte gerçek hoparlör dinlenmez: bilinen bir örnek dizisi, ardından sessizlik üretilir.
    pub static FAKE: AtomicBool = AtomicBool::new(false);

    pub fn fake(live: &impl Fn() -> bool, send: &impl Fn(Vec<u8>)) {
        let mut silence = Silence::default();
        for n in 0..200u32 {
            if !live() {
                return;
            }
            let pcm: Vec<u8> = if n < 5 { [0x34, 0x12, 0xCC, 0xED].repeat(480) } else { vec![0; 1920] };
            if silence.passes(&pcm) {
                send(pcm);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Takılan ses sürücüsü oturumun kapanmasını engellemez.
    #[test]
    fn a_hung_driver_does_not_block_closing() {
        let flag = || Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn(|| std::thread::sleep(STOP_WAIT + Duration::from_secs(20)));
        let began = Instant::now();
        drop(Loopback { stop: flag(), on: flag(), mute: flag(), thread: Some(thread) });
        assert!(began.elapsed() >= STOP_WAIT && began.elapsed() < STOP_WAIT + Duration::from_secs(1));
    }

    #[test]
    fn silence_is_not_sent() {
        let mut s = Silence::default();
        let (sound, quiet) = (vec![0, 1, 0, 0], vec![0u8; 1920]);
        assert!(s.passes(&sound));
        // Kısa ara (200 ms) sürer, sonrası gitmez.
        for _ in 0..TAIL / 1920 {
            assert!(s.passes(&quiet));
        }
        assert!(!s.passes(&quiet) && !s.passes(&quiet));
        assert!(s.passes(&sound) && s.passes(&quiet));
    }

    /// Elle (ses aygıtı ister): hoparlör susturulmuşken geri döngü ses veriyor mu, sonra eski hâline dönüyor mu.
    /// Kısık ton yalnız hoparlör susturulduktan sonra çalınır. `cargo test --release --locked muted_loopback --
    /// --ignored --nocapture`.
    #[test]
    #[ignore]
    fn muted_loopback_still_hears() {
        use std::sync::atomic::AtomicUsize;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).unwrap();
            let before = volume.GetMute().unwrap().as_bool();
            let (peak, sent) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let (p, n) = (peak.clone(), sent.clone());
            let loopback = Loopback::start(move |pcm| {
                let top = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() as usize).max().unwrap_or(0);
                p.fetch_max(top, Ordering::SeqCst);
                n.fetch_add(pcm.len(), Ordering::SeqCst);
            });
            loopback.set(true, true);
            let began = Instant::now();
            while !volume.GetMute().unwrap().as_bool() && began.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(volume.GetMute().unwrap().as_bool(), "susturulamadı");
            peak.store(0, Ordering::SeqCst);
            let out = crate::audio::Output::new();
            for n in 0..40u32 {
                let pcm: Vec<u8> = (0..960u32)
                    .flat_map(|i| {
                        let v = (((n * 960 + i) as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 300.0) as i16;
                        [v, v]
                    })
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                out.push(&pcm);
                std::thread::sleep(Duration::from_millis(20));
            }
            let heard = peak.load(Ordering::SeqCst);
            drop(out);
            drop(loopback);
            let after = volume.GetMute().unwrap().as_bool();
            println!("susturulmuşken tepe {heard}, {} bayt; hoparlör önce sessiz mi: {before}, sonra: {after}", sent.load(Ordering::SeqCst));
            assert_eq!(after, before, "hoparlör eski hâline dönmedi");
            assert!(heard > 0, "susturulmuş çıkışta geri döngü ses vermiyor");
        }
    }
}
