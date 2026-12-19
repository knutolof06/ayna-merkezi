//! Uzak Masaüstü ve Windows ekranlarının görüntüsünü alma: ekran görüntüsü, kayıt ve son 30 saniye. Mac'in görüntüsü
//! sıkıştırılmış geldiği için olduğu gibi kaydedilir (`macextra`); burada pencerenin kendisi yakalanır
//! (Windows.Graphics.Capture), donanımda H.264'e sıkıştırılır ve aynı yazıcıya (`record`) verilir.
//!
//! Pencere gizliyken Windows kare vermez: kayıt son kareyle bekler, görününce sürer. Ses kaydedilmez.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{Interface, Result, HSTRING};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_APP};

use crate::i18n::t;
use crate::macextra::{capture_path, saved_text};
use crate::pccapture::{Encoder, Scaler};
use crate::record::{Cut, Recorder, Replay};
use crate::{clipboard, features, toast, util};

/// İş bitti, söylenecek metin var: pencere `tell` çağırır.
pub const WM_APP_CAPTURED: u32 = WM_APP + 90;
const FPS: u32 = 60;
/// Son 30 saniyenin baştan kesilebilmesi için düzenli anahtar kare.
const KEY_EVERY: Duration = Duration::from_secs(5);
/// Kaydedilen görüntünün en uzun kenarı.
const MAX_EDGE: u32 = 3840;

/// Tamamlanmakta olan dosyalar: uygulama kapanırken beklenir.
static FINISHING: AtomicUsize = AtomicUsize::new(0);

struct Job {
    /// Bildirimlerin gösterildiği ekran penceresi.
    owner: isize,
    tx: Sender<Cmd>,
    target: Arc<AtomicIsize>,
    recording: Arc<Mutex<Option<Instant>>>,
    replay: bool,
    alive: Arc<AtomicBool>,
}

enum Cmd {
    Record(PathBuf),
    StopRecord,
    KeepReplay(bool),
    SaveReplay(PathBuf),
    Quit,
}

thread_local! {
    static JOBS: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
}

static NOTES: Mutex<Vec<(isize, String)>> = Mutex::new(Vec::new());

fn say(owner: isize, text: String) {
    NOTES.lock().unwrap().push((owner, text));
    unsafe {
        let _ = PostMessageW(HWND(owner as _), WM_APP_CAPTURED, WPARAM(0), LPARAM(0));
    }
}

/// `WM_APP_CAPTURED` geldi: bekleyen metinler gösterilir.
pub fn tell(owner: HWND) {
    let mine: Vec<String> = {
        let mut all = NOTES.lock().unwrap();
        let (mine, rest) = std::mem::take(&mut *all).into_iter().partition(|n| n.0 == owner.0 as isize);
        *all = rest;
        mine.into_iter().map(|n: (isize, String)| n.1).collect()
    };
    for text in mine {
        toast::show(owner, &text);
    }
}

fn with<R>(owner: HWND, f: impl FnOnce(&mut Job) -> R) -> Option<R> {
    JOBS.with(|j| j.try_borrow_mut().ok().and_then(|mut v| v.iter_mut().find(|x| x.owner == owner.0 as isize && x.alive.load(SeqCst)).map(f)))
}

/// Süren yakalama işini bulur ya da `surface` penceresi için başlatır.
fn ensure(owner: HWND, surface: HWND) {
    if with(owner, |j| j.target.store(surface.0 as isize, SeqCst)).is_some() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let job = Job {
        owner: owner.0 as isize,
        tx,
        target: Arc::new(AtomicIsize::new(surface.0 as isize)),
        recording: Arc::new(Mutex::new(None)),
        replay: false,
        alive: Arc::new(AtomicBool::new(true)),
    };
    let (id, target, recording, alive) = (job.owner, job.target.clone(), job.recording.clone(), job.alive.clone());
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        run(id, &rx, &target, &recording);
        *recording.lock().unwrap() = None;
        alive.store(false, SeqCst);
    });
    JOBS.with(|j| {
        let mut v = j.borrow_mut();
        v.retain(|x| x.alive.load(SeqCst) && x.owner != id);
        v.push(job);
    });
}

/// Görüntünün alındığı pencere değişti (ör. denetimin tam ekranı ayrı bir pencere).
pub fn retarget(owner: HWND, surface: HWND) {
    with(owner, |j| j.target.store(surface.0 as isize, SeqCst));
}

/// Bu ekran için süren bir iş var mı.
pub fn active(owner: HWND) -> bool {
    with(owner, |_| ()).is_some()
}

pub fn recording(owner: HWND) -> Option<Duration> {
    with(owner, |j| j.recording.lock().unwrap().map(|at| at.elapsed())).flatten()
}

/// Kaydı başlatır ya da bitirir; `name` dosya adının başıdır.
pub fn toggle_recording(owner: HWND, surface: HWND, name: &str) {
    if recording(owner).is_some() {
        with(owner, |j| {
            *j.recording.lock().unwrap() = None;
            let _ = j.tx.send(Cmd::StopRecord);
        });
        return;
    }
    ensure(owner, surface);
    with(owner, |j| {
        *j.recording.lock().unwrap() = Some(Instant::now());
        let _ = j.tx.send(Cmd::Record(capture_path(name, true)));
    });
    toast::show(
        owner,
        if features::Feature::Hotkeys.on() {
            t("Kayıt başladı (sessiz). Bitirmek için Ctrl+Alt+R.", "Recording (no sound). Press Ctrl+Alt+R to stop.")
        } else {
            t("Kayıt başladı (sessiz). Sağ tık panelinden bitirilir.", "Recording (no sound). Stop it from the right-click panel.")
        },
    );
}

/// Son 30 saniye bellekte tutulsun mu.
pub fn keep_replay(owner: HWND, surface: HWND, on: bool) {
    if !on && !active(owner) {
        return;
    }
    ensure(owner, surface);
    with(owner, |j| {
        if std::mem::replace(&mut j.replay, on) != on {
            let _ = j.tx.send(Cmd::KeepReplay(on));
        }
    });
}

pub fn save_replay(owner: HWND, name: &str) {
    let sent = with(owner, |j| j.replay && j.tx.send(Cmd::SaveReplay(capture_path(name, true))).is_ok());
    let note = if sent == Some(true) {
        t("Son 30 saniye kaydediliyor…", "Saving the last 30 seconds…")
    } else {
        t("Önce sağ tık panelinden \"Son 30 saniyeyi hazır tut\"u açın.", "Turn on \"Keep the last 30 seconds\" in the right-click panel first.")
    };
    toast::show(owner, note);
}

/// Pencere kapanıyor: süren kayıt tamamlanır.
pub fn stop(owner: HWND) {
    with(owner, |j| {
        let _ = j.tx.send(Cmd::Quit);
    });
    JOBS.with(|j| {
        if let Ok(mut v) = j.try_borrow_mut() {
            v.retain(|x| x.owner != owner.0 as isize);
        }
    });
}

/// Kayıt ya da dosya tamamlama sürüyor: uygulama kendini güncellemek için kapanmasın.
pub fn busy() -> bool {
    FINISHING.load(SeqCst) > 0 || JOBS.with(|j| j.try_borrow().is_ok_and(|v| v.iter().any(|x| x.alive.load(SeqCst) && x.recording.lock().unwrap().is_some())))
}

/// Uygulama kapanıyor: dosyalar tamamlanmadan çıkılmaz (en çok 5 sn).
pub fn shutdown() {
    JOBS.with(|j| {
        if let Ok(mut v) = j.try_borrow_mut() {
            for job in v.drain(..) {
                let _ = job.tx.send(Cmd::Quit);
                // İş parçacığı kaydı bitirmeye başlayana dek beklenir.
                let start = Instant::now();
                while job.alive.load(SeqCst) && start.elapsed() < Duration::from_secs(3) {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    });
    let start = Instant::now();
    while FINISHING.load(SeqCst) > 0 && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ---------------------------------------------------------------------------------------------
// Yakalama.

/// Bir pencerenin Windows.Graphics.Capture oturumu.
struct Session {
    window: isize,
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: (i32, i32),
}

impl Session {
    fn open(d3d: &ID3D11Device, window: isize, cursor: bool) -> Result<Session> {
        unsafe {
            let dxgi: IDXGIDevice = d3d.cast()?;
            let device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = interop.CreateForWindow(HWND(window as _))?;
            let size = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
            let session = pool.CreateCaptureSession(&item)?;
            // Eski Windows 10'da bu ayarlar yok: sarı çerçeve görünür, kayıt yine çalışır.
            let _ = session.SetIsBorderRequired(false);
            let _ = session.SetIsCursorCaptureEnabled(cursor);
            session.StartCapture()?;
            Ok(Session { window, device, pool, session, size: (size.Width, size.Height) })
        }
    }

    /// Bekleyen en yeni kare; pencere boyutlandıysa havuz yenilenir.
    fn next(&mut self) -> Result<Option<ID3D11Texture2D>> {
        let mut last = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            last = Some(f);
        }
        let Some(frame) = last else { return Ok(None) };
        let size = frame.ContentSize()?;
        if (size.Width, size.Height) != self.size && size.Width > 0 && size.Height > 0 {
            self.size = (size.Width, size.Height);
            drop(frame);
            self.pool.Recreate(&self.device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
            return Ok(None);
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
        Ok(Some(texture))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn bitrate(w: u32, h: u32) -> u32 {
    // 1080p60'ta 12 Mbit/sn.
    ((w as u64 * h as u64 * 6) as u32).clamp(4_000_000, 40_000_000)
}

/// Yakalama hattı: pencere → ölçek → H.264. Kayıt başlarken ve hatadan sonra yeniden kurulur.
struct Line {
    scaler: Scaler,
    session: Option<Session>,
    encoder: Option<Encoder>,
}

impl Line {
    /// Pencerenin yeni karesini sıkıştırır; yeni kare yoksa `None`.
    fn step(&mut self, window: isize, key: bool) -> Result<Option<((u16, u16), Vec<(Vec<u8>, bool)>)>> {
        if self.session.as_ref().is_some_and(|s| s.window != window) {
            self.session = None;
        }
        let session = match &mut self.session {
            Some(s) => s,
            none => none.insert(Session::open(self.scaler.device(), window, true)?),
        };
        let Some(texture) = session.next()? else { return Ok(None) };
        // Dosya tek boyutludur: ilk karenin boyutu kalır, pencere büyüyüp küçülse de görüntü ona ölçeklenir.
        let frame = self.scaler.scale(&texture)?;
        let (w, h) = frame.size();
        let encoder = match &mut self.encoder {
            Some(e) => e,
            none => none.insert(Encoder::new(self.scaler.device(), w, h, FPS, bitrate(w, h))?),
        };
        Ok(Some(((w as u16, h as u16), encoder.encode(&frame, key)?)))
    }
}

/// Görüntü bu kadar süre alınamazsa (pencere yok, ekran kartı hatası) kayıt olduğu yerde bitirilir.
const GIVE_UP: Duration = Duration::from_secs(5);

/// İş parçacığı: komutları uygular, gerektikçe kare alıp sıkıştırır. İş yokken ekran kartı kaynağı tutmadan bekler;
/// `Quit` gelince ya da ekran kapanınca biter.
fn run(owner: isize, rx: &mpsc::Receiver<Cmd>, target: &AtomicIsize, recording: &Mutex<Option<Instant>>) {
    let mut line: Option<Line> = None;
    let mut recorder: Option<(Recorder, PathBuf)> = None;
    let mut replay: Option<Replay> = None;
    let mut waiting: Option<PathBuf> = None;
    let (mut want_key, mut last_key, mut tick, mut last_frame) = (true, Instant::now(), Instant::now(), Instant::now());
    // Görüntünün alınamamaya başladığı an.
    let mut broken: Option<Instant> = None;
    loop {
        let idle = waiting.is_none() && recorder.is_none() && replay.is_none();
        if idle {
            line = None;
            broken = None;
        }
        let mut next = if idle { rx.recv().ok().or(Some(Cmd::Quit)) } else { poll(rx) };
        while let Some(cmd) = next {
            match cmd {
                Cmd::Record(path) => {
                    // Hat yeniden kurulur: dosyanın boyutu pencerenin şimdiki boyutu olsun.
                    line = None;
                    waiting = Some(path);
                    broken = None;
                }
                Cmd::StopRecord => {
                    waiting = None;
                    finish(owner, recorder.take());
                }
                Cmd::KeepReplay(on) => {
                    replay = on.then(Replay::default);
                    want_key = true;
                }
                Cmd::SaveReplay(path) => save(owner, replay.as_ref().and_then(|r| r.cut(Instant::now())), path),
                Cmd::Quit => {
                    finish(owner, recorder.take());
                    return;
                }
            }
            next = poll(rx);
        }
        if waiting.is_none() && recorder.is_none() && replay.is_none() {
            continue;
        }
        if recorder.as_ref().is_some_and(|r| !r.0.alive()) {
            // Disk doldu ya da dosya açılamadı.
            finish(owner, recorder.take());
            *recording.lock().unwrap() = None;
        }
        let window = target.load(SeqCst);
        let key = want_key || line.is_none() || (replay.is_some() && last_key.elapsed() > KEY_EVERY);
        let got = if unsafe { IsWindow(HWND(window as _)) }.as_bool() {
            let made = match line.take() {
                Some(l) => Ok(l),
                None => Scaler::new(Some(MAX_EDGE)).map(|scaler| Line { scaler, session: None, encoder: None }),
            };
            made.and_then(|mut l| {
                let got = l.step(window, key);
                line = Some(l);
                got
            })
        } else {
            Err(windows::core::Error::new(windows::Win32::Foundation::E_HANDLE, "pencere yok"))
        };
        let (size, packets) = match got {
            Ok(Some(got)) => got,
            Ok(None) => {
                broken = None;
                // Pencere gizliyken ya da görüntü dururken boşuna uyanılmaz.
                std::thread::sleep(Duration::from_millis(if last_frame.elapsed() > Duration::from_secs(1) { 40 } else { 4 }));
                continue;
            }
            Err(e) => {
                // Pencere değişiyor (tam ekrana geçiş) ya da ekran kartı sıfırlandı: hat yeniden kurulur.
                line = None;
                if broken.get_or_insert_with(Instant::now).elapsed() > GIVE_UP && (waiting.is_some() || recorder.is_some()) {
                    util::log(&format!("Pencere yakalama durdu: {e}"));
                    if recorder.is_none() {
                        say(owner, t("Bu ekran kaydedilemiyor.", "This screen can't be recorded.").into());
                    }
                    waiting = None;
                    finish(owner, recorder.take());
                    *recording.lock().unwrap() = None;
                }
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
        };
        broken = None;
        want_key = false;
        last_frame = Instant::now();
        for (data, key) in packets {
            if key {
                last_key = Instant::now();
                if let Some(path) = waiting.take() {
                    recorder = Some((Recorder::start(path.clone(), size), path));
                }
            }
            if let Some((r, _)) = &recorder {
                r.video(key, false, &data);
            }
            if let Some(r) = &mut replay {
                r.resize(size);
                r.video(Instant::now(), key, false, &data);
            }
        }
        // En çok 60 kare/sn.
        let pace = Duration::from_micros(1_000_000 / u64::from(FPS));
        if let Some(rest) = pace.checked_sub(tick.elapsed()) {
            std::thread::sleep(rest);
        }
        tick = Instant::now();
    }
}

/// Bekleyen komut; ekran kapandıysa (gönderen kalmadı) `Quit`.
fn poll(rx: &mpsc::Receiver<Cmd>) -> Option<Cmd> {
    match rx.try_recv() {
        Ok(c) => Some(c),
        Err(mpsc::TryRecvError::Empty) => None,
        Err(mpsc::TryRecvError::Disconnected) => Some(Cmd::Quit),
    }
}

fn save(owner: isize, cut: Option<Cut>, path: PathBuf) {
    let Some(cut) = cut else {
        say(owner, t("Kaydedilecek görüntü yok.", "Nothing to save yet.").into());
        return;
    };
    FINISHING.fetch_add(1, SeqCst);
    std::thread::spawn(move || {
        let saved = cut.write(&path);
        if saved.is_err() {
            let _ = std::fs::remove_file(&path);
        }
        say(owner, saved_text(saved.is_ok(), &path, true));
        FINISHING.fetch_sub(1, SeqCst);
    });
}

fn finish(owner: isize, recorder: Option<(Recorder, PathBuf)>) {
    let Some((recorder, path)) = recorder else { return };
    FINISHING.fetch_add(1, SeqCst);
    std::thread::spawn(move || {
        let saved = recorder.finish();
        if !saved && std::fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
            let _ = std::fs::remove_file(&path);
        }
        say(owner, saved_text(saved, &path, true));
        FINISHING.fetch_sub(1, SeqCst);
    });
}

// ---------------------------------------------------------------------------------------------
// Ekran görüntüsü.

/// Pencerenin görüntüsünü Resimler › Ayna'ya yazar ve panoya koyar.
pub fn screenshot(owner: HWND, surface: HWND, name: &str) {
    let (id, window) = (owner.0 as isize, surface.0 as isize);
    let path = capture_path(name, false);
    FINISHING.fetch_add(1, SeqCst);
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let saved = grab(window).and_then(|(w, h, px)| {
            write_png(&path, w, h, &px)?;
            if let Some(clip) = clipboard::Clip::image(w, h, &px) {
                clipboard::write(HWND::default(), &clip);
            }
            Ok(())
        });
        if let Err(e) = &saved {
            util::log(&format!("Ekran görüntüsü alınamadı: {e}"));
            let _ = std::fs::remove_file(&path);
        }
        say(id, saved_text(saved.is_ok(), &path, false));
        FINISHING.fetch_sub(1, SeqCst);
    });
}

/// Pencerenin bir karesi: en, boy, BGRA.
fn grab(window: isize) -> Result<(u32, u32, Vec<u8>)> {
    let scaler = Scaler::new(None)?;
    let mut s = Session::open(scaler.device(), window, false)?;
    let start = Instant::now();
    loop {
        if let Some(texture) = s.next()? {
            let shot = unsafe { scaler.read(&texture)? };
            // İlk kare daha çizilmemiş (tümüyle saydam) olabilir.
            if shot.2.chunks_exact(4).any(|p| p[3] != 0) {
                return Ok(shot);
            }
        }
        if start.elapsed() > Duration::from_secs(2) {
            return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "pencere kare vermedi"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn write_png(path: &std::path::Path, w: u32, h: u32, bgra: &[u8]) -> Result<()> {
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        // Saydamlık kaydedilmez: pencere köşelerinin dışı siyah kalır.
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        let rgb: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        frame.WritePixels(h, w * 3, &rgb)?;
        frame.Commit()?;
        encoder.Commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, RECT};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    #[test]
    fn bitrate_follows_the_size() {
        assert_eq!(bitrate(1920, 1080), 12_441_600);
        assert_eq!(bitrate(320, 200), 4_000_000);
        assert_eq!(bitrate(3840, 2160), 40_000_000);
    }

    /// Elle: pencerelerin arkasında, odak almayan bir pencere açıp onu yakalar.
    /// `cargo test --release --locked window_is_recorded -- --ignored --nocapture`. Dosyalar geçici klasörde.
    #[test]
    #[ignore]
    fn window_is_recorded() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            // Uygulama gibi: boyutlar fiziksel pikseldir.
            let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            // Ekran dışında kalan bölüm hiç çizilmez: pencere ekranda ama bütün pencerelerin arkasında durur.
            let x = 40;
            let h = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("STATIC"), w!("Ayna deneme"), WS_POPUP, x, 100, 640, 360, HWND::default(), HMENU::default(), instance, None).unwrap();
            let _ = SetWindowPos(h, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let paint = |n: u32| {
                let dc = GetDC(h);
                let brush = CreateSolidBrush(COLORREF(0x0020_40FF ^ (n % 200)));
                FillRect(dc, &RECT { left: 0, top: 0, right: 640, bottom: 360 }, brush);
                let _ = DeleteObject(brush);
                ReleaseDC(h, dc);
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            };
            for _ in 0..20 {
                paint(0);
                std::thread::sleep(Duration::from_millis(16));
            }
            let window = h.0 as isize;
            let shot = std::thread::spawn(move || {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                grab(window)
            });
            while !shot.is_finished() {
                paint(0);
                std::thread::sleep(Duration::from_millis(16));
            }
            let (w, hh, px) = shot.join().unwrap().expect("kare");
            println!("görüntü {w}×{hh}, orta piksel {:?}", &px[((hh / 2 * w + w / 2) * 4) as usize..][..4]);
            assert_eq!((w, hh), (640, 360));
            assert_eq!(&px[((hh / 2 * w + w / 2) * 4) as usize..][..3], &[0x20, 0x40, 0xFF]);
            let dir = std::env::temp_dir();
            let (png, mp4, last) = (dir.join("ayna-deneme.png"), dir.join("ayna-deneme.mp4"), dir.join("ayna-deneme-30.mp4"));
            write_png(&png, w, hh, &px).unwrap();

            let (tx, rx) = mpsc::channel();
            let target = Arc::new(AtomicIsize::new(window));
            let at = target.clone();
            let t = std::thread::spawn(move || {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                run(0, &rx, &at, &Mutex::new(None))
            });
            tx.send(Cmd::KeepReplay(true)).unwrap();
            tx.send(Cmd::Record(mp4.clone())).unwrap();
            for n in 0..90u32 {
                // Yarısında pencere büyür: dosya aynı boyutta sürmeli.
                if n == 45 {
                    let _ = SetWindowPos(h, HWND::default(), 0, 0, 800, 450, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
                paint(n);
                std::thread::sleep(Duration::from_millis(16));
            }
            tx.send(Cmd::SaveReplay(last.clone())).unwrap();
            tx.send(Cmd::StopRecord).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            tx.send(Cmd::Quit).unwrap();
            t.join().unwrap();
            while FINISHING.load(SeqCst) > 0 {
                std::thread::sleep(Duration::from_millis(20));
            }
            let size = |p: &PathBuf| std::fs::metadata(p).map_or(0, |m| m.len());
            println!("png {} B, mp4 {} B, son 30 sn {} B: {}", size(&png), size(&mp4), size(&last), mp4.display());
            assert!(size(&png) > 100 && size(&mp4) > 2000 && size(&last) > 2000);
            // Pencere kayıt sürerken yok olur: kayıt kendiliğinden biter, iş parçacığı takılmaz.
            let (tx, rx) = mpsc::channel();
            let last = dir.join("ayna-deneme-kapanan.mp4");
            let flag = Arc::new(Mutex::new(Some(Instant::now())));
            let seen = flag.clone();
            let t = std::thread::spawn(move || {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                run(0, &rx, &target, &seen)
            });
            tx.send(Cmd::Record(last.clone())).unwrap();
            for n in 0..40u32 {
                paint(n);
                std::thread::sleep(Duration::from_millis(16));
            }
            let _ = DestroyWindow(h);
            let gone = Instant::now();
            while flag.lock().unwrap().is_some() && gone.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(50));
            }
            println!("pencere kapandı, kayıt {:?} sonra bitti", gone.elapsed());
            assert!(flag.lock().unwrap().is_none());
            drop(tx);
            t.join().unwrap();
            while FINISHING.load(SeqCst) > 0 {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(size(&last) > 2000);
        }
    }
}
