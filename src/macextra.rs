//! Mac bağlantısının ek kısımları: Mac sesi, mikrofon, bildirimler, sistem durumu, uygulama listesi,
//! ekran görüntüsü ve kayıt. İletiler `mac` modülündeki şifreli oturumdan geçer; ayarları `features` tutar.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::audio::{Mic, Output};
use crate::features::{self, Feature};
use crate::i18n::{t, tf};
use crate::record::{Recorder, Replay};
use crate::util;
use crate::wol;

/// Windows → Mac: güç [1 uyut | 2 yeniden başlat | 3 kilitle | 4 kapat].
pub const MSG_POWER: u8 = 0x2C;
/// Windows → Mac: açık özellikler (`features::bits`).
pub const MSG_FEATURES: u8 = 0x2D;
/// Windows → Mac: mikrofon [s16le 48 kHz mono].
pub const MSG_MIC: u8 = 0x2E;
/// Windows → Mac: uygulamalar [0 liste | 1 yol: aç | 2 adres: aç].
pub const MSG_APP: u8 = 0x2F;
/// Windows → Mac: ekran görüntüsü iste.
pub const MSG_SHOT_ASK: u8 = 0x40;
// Mac → Windows
const MSG_AUDIO: u8 = 0x37;
const MSG_NOTIFY: u8 = 0x38;
const MSG_STATUS: u8 = 0x39;
const MSG_APPS: u8 = 0x3A;
const MSG_HWADDR: u8 = 0x3B;
const MSG_SHOT: u8 = 0x3C;
const MSG_NOTE: u8 = 0x3D;
/// Mac mikrofon sesini kullanamıyor.
const MSG_MIC_OFF: u8 = 0x3E;

/// Ek olay (iş parçacığı → Mac penceresi); WPARAM `EV_*`.
pub const WM_APP_EXTRA: u32 = WM_APP + 35;
pub const EV_APPS: usize = 1;
pub const EV_NOTICE: usize = 2;
pub const EV_SHOT: usize = 3;
pub const EV_MESSAGE: usize = 4;

/// Uygulama simgesinin kenarı (piksel).
pub const ICON: usize = 64;
const ICON_BYTES: usize = ICON * ICON * 4;
const MAX_APPS: usize = 500;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Power {
    Sleep = 1,
    Restart = 2,
    Lock = 3,
    ShutDown = 4,
}

/// Mac'in 2 sn'de bir bildirdiği durum.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Status {
    pub cpu: u8,
    pub memory: u8,
    pub free_gb: u16,
    pub total_gb: u16,
    pub uptime_hours: u16,
    /// 0 normal … 3 kritik.
    pub thermal: u8,
    /// Yeniden başlayınca oturum kendiliğinden açılıyor.
    pub auto_login: bool,
}

#[derive(Clone)]
pub struct App {
    pub path: String,
    pub name: String,
    /// 64×64 önceden çarpılmış BGRA.
    pub icon: Arc<[u8]>,
}

/// Alınan ekran görüntüsü: kaydedilen dosya ve panoya yazılacak BMP.
pub struct Shot {
    pub file: PathBuf,
    pub bmp: Option<Vec<u8>>,
}

/// Tamamlanmakta olan kayıt dosyaları.
static FINISHING: AtomicU32 = AtomicU32::new(0);

pub struct Extra {
    audio: Mutex<Option<Output>>,
    /// Ses gelir (kayıtlar için) ama çalınmaz.
    silent: AtomicBool,
    heard: Mutex<Option<Instant>>,
    mic: Mutex<Option<Mic>>,
    /// Mac mikrofonu kullanamıyor (BlackHole yok): özellik kapatılıp açılana dek mikrofon dinlenmez.
    mic_refused: AtomicBool,
    apps_asked: Mutex<Option<Instant>>,
    recorder: Mutex<Option<(Recorder, PathBuf)>>,
    recorded_size: Mutex<Option<(u16, u16)>>,
    replay: Mutex<Replay>,
    replay_on: AtomicBool,
    status: Mutex<Option<Status>>,
    apps: Mutex<Arc<Vec<App>>>,
    notices: Mutex<VecDeque<(String, String)>>,
    messages: Mutex<VecDeque<String>>,
    /// Yalnız istenen ekran görüntüsü kabul edilir (Mac kendiliğinden dosya yazdıramaz).
    shot_asked: AtomicBool,
    shot: Mutex<Option<Shot>>,
    /// Son saniyede gelen kare ve son gidiş-dönüş süresi (ms).
    pub fps: AtomicU32,
    pub rtt: AtomicU32,
}

impl Extra {
    pub fn new() -> Extra {
        Extra {
            audio: Mutex::new(None),
            silent: AtomicBool::new(false),
            heard: Mutex::new(None),
            mic: Mutex::new(None),
            mic_refused: AtomicBool::new(false),
            apps_asked: Mutex::new(None),
            recorder: Mutex::new(None),
            recorded_size: Mutex::new(None),
            replay: Mutex::default(),
            replay_on: AtomicBool::new(Feature::Replay.on()),
            status: Mutex::new(None),
            apps: Mutex::new(Arc::new(Vec::new())),
            notices: Mutex::new(VecDeque::new()),
            messages: Mutex::new(VecDeque::new()),
            shot_asked: AtomicBool::new(false),
            shot: Mutex::new(None),
            fps: AtomicU32::new(0),
            rtt: AtomicU32::new(0),
        }
    }

    /// Ses ve mikrofon ayarlara göre açılır ya da kapanır. `send_mic`: mikrofon parçasını Mac'e yollar.
    pub fn apply(&self, connected: bool, send_mic: impl Fn(Vec<u8>) + Send + 'static) {
        self.silent.store(features::silent(), Ordering::Relaxed);
        let old_audio = {
            let mut audio = self.audio.lock().unwrap();
            let want = connected && Feature::Audio.on();
            if want && audio.is_none() {
                *audio = Some(Output::new());
            }
            if want { None } else { audio.take() }
        };
        let old_mic = {
            let mut mic = self.mic.lock().unwrap();
            let wanted = connected && Feature::Mic.on();
            if !wanted {
                self.mic_refused.store(false, Ordering::SeqCst);
            }
            let want = wanted && !self.mic_refused.load(Ordering::SeqCst);
            if want && mic.is_none() {
                *mic = Some(Mic::start(send_mic));
            }
            if want { None } else { mic.take() }
        };
        drop(old_audio);
        drop(old_mic);
    }

    /// Oturum bitti: ses ve mikrofon kapanır, kayıt dosyası tamamlanır.
    pub fn session_ended(self: &Arc<Self>, notify: isize) {
        self.apply(false, |_| {});
        self.stop_recording(notify);
        self.replay.lock().unwrap().clear();
        *self.status.lock().unwrap() = None;
        *self.apps_asked.lock().unwrap() = None;
        self.shot_asked.store(false, Ordering::SeqCst);
        self.fps.store(0, Ordering::SeqCst);
        self.rtt.store(0, Ordering::SeqCst);
    }

    pub fn status(&self) -> Option<Status> {
        *self.status.lock().unwrap()
    }

    pub fn apps(&self) -> Arc<Vec<App>> {
        self.apps.lock().unwrap().clone()
    }

    /// Liste büyüktür (simgeler, birkaç MB): eldeyse en çok 5 dakikada bir yenilenir.
    pub fn may_ask_apps(&self) -> bool {
        let wait = if self.apps().is_empty() { 30 } else { 300 };
        let mut asked = self.apps_asked.lock().unwrap();
        let may = asked.map_or(true, |t| t.elapsed() > Duration::from_secs(wait));
        if may {
            *asked = Some(Instant::now());
        }
        may
    }

    pub fn take_notice(&self) -> Option<(String, String)> {
        self.notices.lock().unwrap().pop_front()
    }

    pub fn take_message(&self) -> Option<String> {
        self.messages.lock().unwrap().pop_front()
    }

    pub fn take_shot(&self) -> Option<Shot> {
        self.shot.lock().unwrap().take()
    }

    pub fn ask_shot(&self) {
        self.shot_asked.store(true, Ordering::SeqCst);
    }

    /// Son birkaç saniyede Mac'ten ses geldi mi.
    pub fn playing(&self) -> bool {
        self.heard.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(30))
    }

    // --- Kayıt

    pub fn recording(&self) -> Option<Duration> {
        self.recorder.lock().unwrap().as_ref().map(|r| r.0.elapsed())
    }

    pub fn start_recording(&self, size: (u16, u16)) {
        let mut slot = self.recorder.lock().unwrap();
        if slot.is_none() {
            let path = capture_path("Mac", true);
            *self.recorded_size.lock().unwrap() = Some(size);
            *slot = Some((Recorder::start(path.clone(), size), path));
        }
    }

    /// Kayıt biter; dosya ayrı iş parçacığında tamamlanır, sonra kullanıcıya bildirilir.
    pub fn stop_recording(self: &Arc<Self>, notify: isize) {
        let Some((recorder, path)) = self.recorder.lock().unwrap().take() else { return };
        let me = self.clone();
        // Dosya tamamlanırken uygulama kendini güncelleyip kapanmasın.
        let busy = crate::transfer::Busy::new();
        FINISHING.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let saved = recorder.finish();
            if !saved && std::fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
                let _ = std::fs::remove_file(&path);
            }
            me.say(notify, saved_text(saved, &path, true));
            drop(busy);
            FINISHING.fetch_sub(1, Ordering::SeqCst);
        });
    }

    /// Yazıcı kendiliğinden durduysa (disk doldu, dosya açılamadı) kayıt biter, kullanıcıya bildirilir.
    pub fn check_recording(self: &Arc<Self>, notify: isize) {
        if self.recorder.lock().unwrap().as_ref().is_some_and(|r| !r.0.alive()) {
            self.stop_recording(notify);
        }
    }

    /// Uygulama kapanıyor: süren kaydın dosyası tamamlanmadan çıkılmaz (en çok 5 sn).
    pub fn shutdown(self: &Arc<Self>) {
        self.stop_recording(0);
        let start = Instant::now();
        while FINISHING.load(Ordering::SeqCst) > 0 && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn video(&self, key: bool, hevc: bool, data: &[u8]) {
        if let Some((r, _)) = self.recorder.lock().unwrap().as_ref() {
            r.video(key, hevc, data);
        }
        if self.replay_on.load(Ordering::Relaxed) {
            self.replay.lock().unwrap().video(Instant::now(), key, hevc, data);
        }
    }

    /// "Son 30 saniye" ayarı değişti.
    pub fn reset_replay(&self) {
        self.replay_on.store(Feature::Replay.on(), Ordering::Relaxed);
        self.replay.lock().unwrap().clear();
    }

    /// Son 30 saniyeyi ayrı iş parçacığında dosyaya yazar; hiç görüntü yoksa false.
    pub fn save_replay(self: &Arc<Self>, notify: isize) -> bool {
        let Some(cut) = self.replay.lock().unwrap().cut(Instant::now()) else { return false };
        let me = self.clone();
        let busy = crate::transfer::Busy::new();
        FINISHING.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let path = capture_path("Mac", true);
            let saved = cut.write(&path);
            if let Err(e) = &saved {
                util::log(&format!("Son 30 saniye kaydedilemedi: {e}"));
                let _ = std::fs::remove_file(&path);
            }
            me.say(notify, saved_text(saved.is_ok(), &path, true));
            drop(busy);
            FINISHING.fetch_sub(1, Ordering::SeqCst);
        });
        true
    }

    /// Görüntünün kodeği değişti: MP4 tek kodeklidir, kayıt burada biter (kullanıcıya bildirilir).
    pub fn codec_changed(self: &Arc<Self>, notify: isize) {
        if self.recording().is_some() {
            self.stop_recording(notify);
        }
    }

    /// Görüntünün boyutu değişti: MP4 tek boyutludur, kayıt burada biter.
    pub fn video_size(self: &Arc<Self>, size: (u16, u16), notify: isize) {
        if self.recording().is_some() && *self.recorded_size.lock().unwrap() != Some(size) {
            self.stop_recording(notify);
        }
        self.replay.lock().unwrap().resize(size);
    }

    // --- Gelen iletiler

    pub fn say(&self, notify: isize, text: String) {
        let mut q = self.messages.lock().unwrap();
        if q.len() < 8 {
            q.push_back(text);
        }
        drop(q);
        post(notify, EV_MESSAGE);
    }

    /// Mac'ten gelen ek ileti; tanındıysa true.
    pub fn receive(self: &Arc<Self>, m: &[u8], notify: isize) -> bool {
        match m[0] {
            MSG_AUDIO => {
                let pcm = &m[1..];
                match self.audio.lock().unwrap().as_ref() {
                    // "Mac sesi bu bilgisayarda" kapalı: ses yalnız Mac sussun diye istendi.
                    None => return true,
                    Some(_) if self.silent.load(Ordering::Relaxed) => {}
                    Some(out) => {
                        out.push(pcm);
                        *self.heard.lock().unwrap() = Some(Instant::now());
                    }
                }
                if let Some((r, _)) = self.recorder.lock().unwrap().as_ref() {
                    r.audio(pcm);
                }
                if self.replay_on.load(Ordering::Relaxed) {
                    self.replay.lock().unwrap().audio(Instant::now(), pcm);
                }
            }
            MSG_STATUS => {
                if let Some(s) = parse_status(m) {
                    *self.status.lock().unwrap() = Some(s);
                }
            }
            MSG_NOTIFY => {
                if let Some(n) = parse_notice(m).filter(|_| Feature::Notify.on()) {
                    let mut q = self.notices.lock().unwrap();
                    if q.len() < 8 {
                        q.push_back(n);
                    }
                    drop(q);
                    post(notify, EV_NOTICE);
                }
            }
            MSG_APPS => {
                let apps = parse_apps(m);
                util::log(&format!("Mac uygulama listesi: {}", apps.len()));
                *self.apps.lock().unwrap() = Arc::new(apps);
                post(notify, EV_APPS);
            }
            MSG_HWADDR => wol::remember(&String::from_utf8_lossy(&m[1..])),
            MSG_SHOT => {
                if !self.shot_asked.swap(false, Ordering::SeqCst) {
                    return true;
                }
                let (me, png) = (self.clone(), m[1..].to_vec());
                std::thread::spawn(move || {
                    let path = capture_path("Mac", false);
                    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || std::fs::write(&path, &png).is_err() {
                        me.say(notify, saved_text(false, &path, false));
                        return;
                    }
                    let bmp = bmp_from_png(&png);
                    *me.shot.lock().unwrap() = Some(Shot { file: path, bmp });
                    post(notify, EV_SHOT);
                });
            }
            MSG_MIC_OFF => {
                self.mic_refused.store(true, Ordering::SeqCst);
                let old = self.mic.lock().unwrap().take();
                drop(old);
            }
            MSG_NOTE => self.say(notify, clean_text(&String::from_utf8_lossy(&m[1..]), 300)),
            _ => return false,
        }
        true
    }
}

fn post(notify: isize, what: usize) {
    unsafe {
        let _ = PostMessageW(HWND(notify as _), WM_APP_EXTRA, WPARAM(what), LPARAM(0));
    }
}

/// "Kaydedildi" ya da neden kaydedilemediği.
pub fn saved_text(ok: bool, path: &std::path::Path, video: bool) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    match (ok, video) {
        (true, true) => tf("Kayıt Videolar › Ayna klasöründe: {}", "Recording saved to Videos › Ayna: {}", &[&name]),
        (true, false) => tf("Ekran görüntüsü panoda ve Resimler › Ayna klasöründe: {}", "Screenshot copied and saved to Pictures › Ayna: {}", &[&name]),
        (false, true) => t("Kayıt oluşturulamadı.", "The recording could not be saved.").into(),
        (false, false) => t("Ekran görüntüsü alınamadı.", "Could not take the screenshot.").into(),
    }
}

/// `Videolar\Ayna\Mac 2026-12-06 14.03.22.mp4` (ya da Resimler, .png). `who`: ekranın adı (dosya adına uymayan
/// karakterler atılır).
pub fn capture_path(who: &str, video: bool) -> PathBuf {
    let who: String = who.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).take(40).collect();
    let dir = util::media_dir(video).join("Ayna");
    let _ = std::fs::create_dir_all(&dir);
    let n = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let name = format!(
        "{} {:04}-{:02}-{:02} {:02}.{:02}.{:02}.{}",
        if who.trim().is_empty() { "Ayna" } else { who.trim() },
        n.wYear,
        n.wMonth,
        n.wDay,
        n.wHour,
        n.wMinute,
        n.wSecond,
        if video { "mp4" } else { "png" }
    );
    util::unique_in(&dir, std::ffi::OsStr::new(&name))
}

/// Mac'ten gelen metin: denetim, görünmez ve yön değiştiren karakterler atılır (satır sonu kalır).
pub fn clean_text(s: &str, max: usize) -> String {
    s.chars()
        .filter(|&c| {
            c == '\n' || (!c.is_control() && !matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFEFF | 0x2028 | 0x2029))
        })
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

fn be16(m: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(m.get(at..at + 2)?.try_into().ok()?))
}

fn parse_status(m: &[u8]) -> Option<Status> {
    Some(Status {
        cpu: (*m.get(1)?).min(100),
        memory: (*m.get(2)?).min(100),
        free_gb: be16(m, 3)?,
        total_gb: be16(m, 5)?,
        uptime_hours: be16(m, 7)?,
        thermal: *m.get(9)?,
        auto_login: *m.get(10)? == 1,
    })
}

fn parse_notice(m: &[u8]) -> Option<(String, String)> {
    let len = be16(m, 1)? as usize;
    let title = clean_text(&String::from_utf8_lossy(m.get(3..3 + len)?), 60);
    let body = clean_text(&String::from_utf8_lossy(m.get(3 + len..)?), 240);
    (!title.is_empty()).then_some((title, body))
}

fn parse_apps(m: &[u8]) -> Vec<App> {
    let mut out = Vec::new();
    let mut at = 3;
    let text = |at: &mut usize| -> Option<String> {
        let len = be16(m, *at)? as usize;
        let s = std::str::from_utf8(m.get(*at + 2..*at + 2 + len)?).ok()?.to_string();
        *at += 2 + len;
        Some(s)
    };
    for _ in 0..be16(m, 1).unwrap_or(0).min(MAX_APPS as u16) {
        let (Some(path), Some(name)) = (text(&mut at), text(&mut at)) else { break };
        let Some(icon) = m.get(at..at + ICON_BYTES) else { break };
        at += ICON_BYTES;
        let name = clean_text(&name, 64);
        if !name.is_empty() {
            out.push(App { path, name, icon: icon.into() });
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// PNG → 24 bit BMP dosyası (pano için).
fn bmp_from_png(png: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(png).ok()?;
        let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat24bppBGR, &frame).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        source.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > 8192 || h > 8192 {
            return None;
        }
        let stride = (w * 3).div_ceil(4) * 4;
        let mut pixels = vec![0u8; (stride * h) as usize];
        source.CopyPixels(std::ptr::null(), stride, &mut pixels).ok()?;
        let mut bmp = Vec::with_capacity(54 + pixels.len());
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&(54 + pixels.len() as u32).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&w.to_le_bytes());
        bmp.extend_from_slice(&h.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&24u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&(pixels.len() as u32).to_le_bytes());
        bmp.extend_from_slice(&[0; 16]);
        // BMP'de alt satır önce gelir.
        for row in pixels.chunks(stride as usize).rev() {
            bmp.extend_from_slice(row);
        }
        Some(bmp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_status_and_notice() {
        let s = parse_status(&[MSG_STATUS, 12, 55, 0, 100, 1, 0, 0, 30, 1, 1]).unwrap();
        assert_eq!((s.cpu, s.memory, s.free_gb, s.total_gb, s.uptime_hours, s.thermal, s.auto_login), (12, 55, 100, 256, 30, 1, true));
        assert!(parse_status(&[MSG_STATUS, 12, 55]).is_none());
        let mut m = vec![MSG_NOTIFY, 0, 4];
        m.extend_from_slice("MailAyşe\u{202E}: merhaba".as_bytes());
        assert_eq!(parse_notice(&m), Some(("Mail".into(), "Ayşe: merhaba".into())));
        assert!(parse_notice(&[MSG_NOTIFY, 255, 255, 1]).is_none());
    }

    #[test]
    fn reads_apps_and_stops_at_truncation() {
        let mut m = vec![MSG_APPS, 0, 2];
        for name in ["Safari", "Mail"] {
            for s in [format!("/Applications/{name}.app"), name.to_string()] {
                m.extend_from_slice(&(s.len() as u16).to_be_bytes());
                m.extend_from_slice(s.as_bytes());
            }
            m.extend_from_slice(&vec![7u8; ICON_BYTES]);
        }
        let apps = parse_apps(&m);
        assert_eq!(apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Mail", "Safari"]);
        assert_eq!(apps[1].path, "/Applications/Safari.app");
        m.pop();
        assert_eq!(parse_apps(&m).len(), 1);
    }

    #[test]
    fn png_becomes_a_valid_bmp() {
        // 1×1 kırmızı PNG.
        let png = [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90,
            0x77, 0x53, 0xDE, 0, 0, 0, 0x0C, b'I', b'D', b'A', b'T', 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00,
            0x18, 0xDD, 0x8D, 0xB0, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
        ];
        let bmp = bmp_from_png(&png).unwrap();
        assert_eq!(&bmp[54..57], &[0, 0, 255]);
        assert!(crate::clipboard::dib_from_bmp(&bmp).is_some());
    }
}
