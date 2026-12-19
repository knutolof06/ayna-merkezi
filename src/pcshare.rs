//! Windows → Windows oturumunun görüntü ve girdi dışındaki kısmı, paylaşan tarafta (`pchost`): ses, pano ve dosyalar.
//! İletiler Mac ajanınınkilerle aynı (bayt düzenleri `mac.rs`, `mac/more.rs`, `mac-agent/Sources/main.swift`):
//!
//! - Sunucu oturum başında yeteneklerini bildirir (`MSG_PC_STATE` [2][`CAP_*`]); istemci ancak ondan sonra istek
//!   yollar. Bunu bilmeyen eski sürümler iki yönde de iletiyi yok sayar: hiçbir şey açılmaz.
//! - İstemci → sunucu: 0x2D FEATURES (ses 1, hoparlörü sustur 2, dosya panosu 64), 0x28 pano açık, 0x2B kalite
//!   (≥3: 120 kare/sn), 0x27 pano parçası, 0x20–0x22 dosya, 0x41–0x44 ve 0x24 dosya panosu, 0x51 aktarımı durdur,
//!   0x52 başka monitöre geç.
//! - Sunucu → istemci: 0x37 ses, 0x27 pano parçası (Mac'in tek parça 0x36'sı yerine: büyük resim görüntüyü
//!   bekletmez), 0x35 dosya yazıldı, 0x3F/0x40/0x41 ve 0x31–0x34 dosya panosu.
//!
//! - Sürükleyip çıkarma (Mac'teki gibi): istemci fare basılıyken penceresinden çıkınca 0x23 sorar; o anda dosya
//!   sürükleniyorsa 0x30 ile listesi gider, istemci dosyaları aynı 0x24 ile ister.
//!
//! Güvenlik: gelen dosyalar yalnız `pcfiles` ile yazılır. Dışarı yalnız bu bilgisayarda panoya kopyalanmış ya da o
//! anda sürüklenen dosyalar verilir; istemci yol söyleyemez, sıra numarasıyla ister. Ayarlar'daki izin kapanınca, ekran kilitlenince ya da
//! güvenli masaüstü açılınca pano ve dosyalar durur.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::clipboard::{self, Clip};
use crate::dragout;
use crate::mac::MSG_PC_STATE;
use crate::pcaudio::Loopback;
use crate::pcdisplay;
use crate::pcfiles::{self, Folder, Incoming};
use crate::pchost::{self, Screen};
use crate::transfer::Busy;
use crate::util;

/// `MSG_PC_STATE` [2][bitler]: bu oturumda kullanılabilenler; izin değişince yeniden gönderilir.
pub const PC_CAPS: u8 = 2;
pub const CAP_AUDIO: u8 = 1;
pub const CAP_MUTE: u8 = 2;
/// Pano ve dosyalar (Ayarlar'daki izin açık).
pub const CAP_SHARE: u8 = 4;
/// Monitör 120 kare/sn'ye yetiyor.
pub const CAP_FAST: u8 = 8;

// İstemci → sunucu.
pub const MSG_FEATURES: u8 = 0x2D;
pub const MSG_CLIP_ENABLE: u8 = 0x28;
pub const MSG_QUALITY: u8 = 0x2B;
/// Pano parçası [tür][1 ilk | 2 son][veri]; burada iki yönde de.
pub const MSG_CLIP: u8 = 0x27;
const MSG_PUT_BEGIN: u8 = 0x20;
const MSG_PUT_DATA: u8 = 0x21;
const MSG_PUT_END: u8 = 0x22;
const MSG_DRAG_QUERY: u8 = 0x23;
const MSG_GET: u8 = 0x24;
const MSG_OFFER: u8 = 0x41;
const MSG_PASTE_BATCH: u8 = 0x42;
const MSG_PASTE_END: u8 = 0x43;
const MSG_LIST_COPIED: u8 = 0x44;
/// İstemci kopyalanan dosyaları almaktan vazgeçti.
pub const MSG_PC_STOP: u8 = 0x51;
/// İstemci başka bir monitöre bakmak istiyor [sıra].
pub const MSG_PC_MONITOR: u8 = 0x52;
/// İstemci yalnız izlediği monitör kalsın [1] ya da hepsi geri gelsin [0] istiyor (`pcdisplay`).
pub const MSG_PC_ONLY: u8 = 0x53;
// Sunucu → istemci.
pub const MSG_AUDIO: u8 = 0x37;
const MSG_DRAG_LIST: u8 = 0x30;
const MSG_GET_BEGIN: u8 = 0x31;
const MSG_GET_DATA: u8 = 0x32;
const MSG_GET_END: u8 = 0x33;
const MSG_GET_ERROR: u8 = 0x34;
const MSG_PUT_DONE: u8 = 0x35;
const MSG_WANT: u8 = 0x3F;
const MSG_LIST: u8 = 0x40;
const MSG_COPIED: u8 = 0x41;

/// `MSG_FEATURES` bitleri (Mac'inkiyle aynı).
pub const BIT_AUDIO: u8 = 1;
pub const BIT_MUTE: u8 = 2;
pub const BIT_FILES: u8 = 64;

/// Pano ve dosya parçası; istemci de 64 KB'tan büyük ileti yollamaz.
const CHUNK: usize = 60_000;
/// Yazıcıda bekleyen pano ve dosya baytı bunu aşınca beklenir (görüntü ve girdi arada kalsın).
const QUEUE: usize = 512 << 10;
const MAX_TEXT: usize = 4 << 20;
const MAX_IMAGE: usize = 40 << 20;
/// Panoya girecek dosyalar en çok (Mac'teki sınır).
const MAX_STAGED: u64 = 2 << 30;
/// Kilitlendiğinde yolda olan veri: istemci kilidi öğrenip duraklayana dek bu kadarı yazılır, fazlası aktarımı keser.
const GRACE: usize = 16 << 20;
/// Aynı anda açık dosya ve hatırlanan bırakma sayısı (istemci sırayla gönderir).
const MAX_OPEN: usize = 16;
const MAX_BATCHES: usize = 8;
/// Dosya iş parçacığına bekleyen ileti (60 KB'lık); dolunca okuyucu bekler, istemci yavaşlar.
const BACKLOG: usize = 64;
const STUCK: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 5000 });
/// Yazıcıda bekleyen ses bunu aşınca yenisi atılır (200 ms): tıkalı ağda gecikme birikmesin.
const AUDIO_QUEUE: usize = 48_000 * 4 / 5;
/// Ctrl+V dosyalar gelince bu süre içinde, öndeki pencere değişmediyse kendiliğinden uygulanır.
const PASTE_WAIT: Duration = Duration::from_secs(20);
/// Büyük kopyada tuş bu süre boyunca bekler.
const PASTE_GIVE_UP: Duration = Duration::from_secs(60);
/// Sürüklenen dosya bu sürede anlaşılır.
const CATCH: Duration = Duration::from_millis(700);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn be16(m: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(m.get(at..at + 2)?.try_into().ok()?))
}

fn be32(m: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(m.get(at..at + 4)?.try_into().ok()?))
}

fn be64(m: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(m.get(at..at + 8)?.try_into().ok()?))
}

fn tagged(kind: u8, n: u32) -> Vec<u8> {
    let mut m = vec![kind];
    m.extend_from_slice(&n.to_be_bytes());
    m
}

// ---------------------------------------------------------------------------------------------
// Pano iletileri (istemci de kullanır)

/// Parçalı gelen pano içeriği.
#[derive(Default)]
pub struct ClipParts {
    open: Option<(u8, Vec<u8>)>,
}

impl ClipParts {
    /// `m`: `MSG_CLIP` iletisi. Son parçayla birlikte içerik; sınırı aşan ya da düzensiz gelen atılır.
    pub fn push(&mut self, m: &[u8]) -> Option<Clip> {
        let [_, kind, flags, part @ ..] = m else { return None };
        if flags & 1 != 0 {
            self.open = Some((*kind, Vec::new()));
        }
        let (k, data) = self.open.as_mut()?;
        let limit = if *k == clipboard::KIND_TEXT { MAX_TEXT } else { MAX_IMAGE };
        if *k != *kind || data.len() + part.len() > limit {
            self.open = None;
            return None;
        }
        data.extend_from_slice(part);
        if flags & 2 == 0 {
            return None;
        }
        let (kind, data) = self.open.take()?;
        match kind {
            clipboard::KIND_TEXT => String::from_utf8(data).ok().map(Clip::Text),
            clipboard::KIND_BMP => clipboard::dib_from_bmp(&data).is_some().then_some(Clip::Image(data)),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Oturumun ortak durumu

pub struct Link {
    pub tx: Sender<Vec<u8>>,
    pub stop: Arc<AtomicBool>,
    /// Karşı tarafa en son bildirilen ekran durumu (`Screen`).
    pub screen: AtomicU8,
    /// Yakalanan monitörün sanal masaüstündeki yeri (fare ve bırakma noktası için).
    pub monitor: Mutex<RECT>,
    /// İstemcinin bakmak istediği monitör (`pccapture` sırası).
    pub monitor_index: AtomicUsize,
    /// Monitör düzeni değişti: yakalama baştan kurulsun.
    pub remake: AtomicBool,
    /// Yazıcıda bekleyen pano ve dosya baytı.
    queued: AtomicUsize,
    /// Yazıcıda bekleyen ses baytı.
    audio: AtomicUsize,
    /// Dosya iş parçacığında bekleyen ileti.
    backlog: AtomicUsize,
    /// İstemcinin istedikleri (`BIT_*`), pano ve 120 kare/sn.
    want: AtomicU8,
    clip: AtomicBool,
    fast: AtomicBool,
    paste: Paste,
    /// Giden dosyalar durdurulunca artar.
    cancelled: AtomicUsize,
    /// Yazım takıldığı için gelen dosya verisi atlandı.
    skipped: AtomicBool,
    /// Sürüklenen dosyaya bakılıyor: aynı anda bir kez.
    catching: AtomicBool,
}

/// İstemcinin kopyaladığı, henüz burada olmayan dosyalar.
#[derive(Default)]
struct Paste {
    offered: AtomicBool,
    staged: AtomicBool,
    /// Ctrl+V basıldı: öndeki pencere ve ne zaman.
    waiting: Mutex<Option<(isize, Instant)>>,
}

impl Link {
    pub fn new(tx: Sender<Vec<u8>>, stop: Arc<AtomicBool>, monitor: RECT) -> Link {
        Link {
            tx,
            stop,
            screen: AtomicU8::new(Screen::Open as u8),
            monitor: Mutex::new(monitor),
            monitor_index: AtomicUsize::new(0),
            remake: AtomicBool::new(false),
            queued: AtomicUsize::new(0),
            audio: AtomicUsize::new(0),
            backlog: AtomicUsize::new(0),
            want: AtomicU8::new(0),
            clip: AtomicBool::new(false),
            fast: AtomicBool::new(false),
            paste: Paste::default(),
            cancelled: AtomicUsize::new(0),
            skipped: AtomicBool::new(false),
            catching: AtomicBool::new(false),
        }
    }

    pub fn alive(&self) -> bool {
        !self.stop.load(Ordering::SeqCst)
    }

    /// Kilit ekranı ya da güvenli masaüstü açık: girdi verilmez, pano ve dosyalar durur.
    pub fn blocked(&self) -> bool {
        crate::pcnotice::locked() || [Screen::Locked as u8, Screen::Secure as u8].contains(&self.screen.load(Ordering::SeqCst))
    }

    fn clip_open(&self) -> bool {
        self.clip.load(Ordering::SeqCst) && pchost::sharing_allowed()
    }

    fn files_open(&self) -> bool {
        self.want.load(Ordering::SeqCst) & BIT_FILES != 0 && pchost::sharing_allowed()
    }

    /// İstemci 120 kare/sn istiyor.
    pub fn fast(&self) -> bool {
        self.fast.load(Ordering::SeqCst)
    }

    /// Büyük ileti: yazıcı yetişene dek bekler. Oturum bittiyse false.
    fn send_bulk(&self, m: Vec<u8>) -> bool {
        while self.queued.load(Ordering::SeqCst) > QUEUE {
            if !self.alive() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.queued.fetch_add(m.len(), Ordering::SeqCst);
        self.tx.send(m).is_ok()
    }

    /// Yazıcı gönderdi (`send_bulk` ve `send_audio` ile gelen türler).
    pub fn sent(&self, m: &[u8]) {
        match m.first() {
            Some(&MSG_CLIP) | Some(&MSG_GET_DATA) => self.queued.fetch_sub(m.len(), Ordering::SeqCst),
            Some(&MSG_AUDIO) => self.audio.fetch_sub(m.len(), Ordering::SeqCst),
            _ => 0,
        };
    }

    /// Ses parçası: kilit ekranında gitmez, ağ tıkalıysa atılır.
    fn send_audio(&self, pcm: &[u8]) {
        if self.blocked() || self.audio.load(Ordering::SeqCst) > AUDIO_QUEUE {
            return;
        }
        let mut m = Vec::with_capacity(1 + pcm.len());
        m.push(MSG_AUDIO);
        m.extend_from_slice(pcm);
        self.audio.fetch_add(m.len(), Ordering::SeqCst);
        let _ = self.tx.send(m);
    }

    fn send_clip(&self, clip: &Clip) {
        let parts: Vec<&[u8]> = clip.bytes().chunks(CHUNK).collect();
        let last = parts.len().saturating_sub(1);
        for (i, part) in parts.into_iter().enumerate() {
            let mut m = Vec::with_capacity(3 + part.len());
            m.extend_from_slice(&[MSG_CLIP, clip.kind(), u8::from(i == 0) | (u8::from(i == last) << 1)]);
            m.extend_from_slice(part);
            if !self.send_bulk(m) {
                return;
            }
        }
    }
}

/// Etkin oturum: izin değişince yetenekler yeniden bildirilir.
static CURRENT: Mutex<Weak<Link>> = Mutex::new(Weak::new());

fn caps(link: &Link) -> Vec<u8> {
    let monitor = *lock(&link.monitor);
    let fast = refresh_rate(monitor) >= 100;
    let share = pchost::sharing_allowed();
    vec![MSG_PC_STATE, PC_CAPS, CAP_AUDIO | CAP_MUTE | if share { CAP_SHARE } else { 0 } | if fast { CAP_FAST } else { 0 }]
}

/// "Pano ve dosya paylaşımına izin ver" değişti.
pub fn permission_changed() {
    let current = lock(&CURRENT).upgrade();
    if let Some(link) = current {
        let _ = link.tx.send(caps(&link));
    }
}

/// Süren oturumun izleyicisine kısa bir not gösterir.
pub fn tell(text: &str) {
    if let Some(link) = lock(&CURRENT).upgrade() {
        let _ = link.tx.send(pchost::state_message(text));
    }
}

/// Monitörün yenileme hızı (Hz); bilinmiyorsa 60.
pub fn refresh_rate(monitor: RECT) -> u32 {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let m = MonitorFromRect(&monitor, MONITOR_DEFAULTTOPRIMARY);
        let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        let ok = GetMonitorInfoW(m, &mut info as *mut _ as *mut MONITORINFO).as_bool()
            && EnumDisplaySettingsW(windows::core::PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool();
        if ok && mode.dmDisplayFrequency > 1 {
            mode.dmDisplayFrequency
        } else {
            60
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Oturumun paylaşım tarafı

/// Okuyucu iş parçacığında yaşar; işler ilk gerektiğinde kendi iş parçacıklarında başlar, bırakılınca hepsi biter.
pub struct Share {
    link: Arc<Link>,
    audio: Option<Loopback>,
    clip_in: ClipParts,
    board: Option<Sender<Board>>,
    files: Option<SyncSender<Vec<u8>>>,
    serve: Option<Sender<Serve>>,
    threads: Vec<JoinHandle<()>>,
    /// Yutulan V tuşunun bırakılışı da yutulur.
    held_v: bool,
    /// Dosya yazımı takıldı: kuyruk boşalana dek gelen dosya verisi beklenmeden atılır.
    stuck: bool,
}

impl Share {
    /// Yetenekler hemen bildirilir.
    pub fn new(link: Arc<Link>) -> Share {
        *lock(&CURRENT) = Arc::downgrade(&link);
        let _ = link.tx.send(caps(&link));
        Share { link, audio: None, clip_in: ClipParts::default(), board: None, files: None, serve: None, threads: Vec::new(), held_v: false, stuck: false }
    }

    fn board(&mut self) -> Sender<Board> {
        if let Some(b) = &self.board {
            return b.clone();
        }
        let serve = self.serve();
        let (tx, rx) = mpsc::channel();
        let link = self.link.clone();
        self.threads.push(std::thread::spawn(move || board_loop(&link, &rx, &serve)));
        self.board = Some(tx.clone());
        tx
    }

    fn serve(&mut self) -> Sender<Serve> {
        if let Some(s) = &self.serve {
            return s.clone();
        }
        let (tx, rx) = mpsc::channel();
        let link = self.link.clone();
        self.threads.push(std::thread::spawn(move || serve_loop(&link, &rx)));
        self.serve = Some(tx.clone());
        tx
    }

    fn file(&mut self, m: &[u8]) {
        let files = match &self.files {
            Some(f) => f.clone(),
            None => {
                let board = self.board();
                let (tx, rx) = mpsc::sync_channel(BACKLOG);
                let link = self.link.clone();
                self.threads.push(std::thread::spawn(move || files_loop(link, &rx, board)));
                self.files = Some(tx.clone());
                tx
            }
        };
        if self.stuck && self.link.backlog.load(Ordering::SeqCst) > 0 {
            self.link.skipped.store(true, Ordering::SeqCst);
            return;
        }
        self.stuck = false;
        let began = Instant::now();
        let mut m = m.to_vec();
        self.link.backlog.fetch_add(1, Ordering::SeqCst);
        loop {
            match files.try_send(m) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(back)) if self.link.alive() && began.elapsed() < STUCK => {
                    m = back;
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TrySendError::Full(_)) => {
                    // Disk ya da Gezgin yanıt vermiyor: bağlantı (fare, klavye) beklemesin. Eksik kalan dosya atılır.
                    self.link.backlog.fetch_sub(1, Ordering::SeqCst);
                    self.link.skipped.store(true, Ordering::SeqCst);
                    self.stuck = true;
                    util::log("PC paylaşımı: dosya yazımı takıldı; kuyruk boşalana dek gelen dosya verisi atılıyor.");
                    return;
                }
            }
        }
    }

    /// İstemcinin iletisi bu modülünse işler ve true döner.
    pub fn handle(&mut self, m: &[u8]) -> bool {
        match m[0] {
            MSG_FEATURES if m.len() >= 2 => {
                self.link.want.store(m[1], Ordering::SeqCst);
                let on = m[1] & BIT_AUDIO != 0;
                if on && self.audio.is_none() {
                    let link = self.link.clone();
                    self.audio = Some(Loopback::start(move |pcm| link.send_audio(&pcm)));
                }
                if let Some(a) = &self.audio {
                    a.set(on, on && m[1] & BIT_MUTE != 0);
                }
                if m[1] & BIT_FILES != 0 {
                    self.board();
                }
            }
            MSG_CLIP_ENABLE if m.len() >= 2 => {
                self.link.clip.store(m[1] == 1, Ordering::SeqCst);
                if m[1] == 1 {
                    self.board();
                }
            }
            MSG_QUALITY if m.len() >= 2 => self.link.fast.store(m[1] >= 3, Ordering::SeqCst),
            MSG_CLIP => {
                let clip = self.clip_in.push(m);
                if let Some(clip) = clip.filter(|_| self.link.clip_open() && !self.link.blocked()) {
                    let _ = self.board().send(Board::Write(clip));
                }
            }
            MSG_OFFER if m.len() >= 2 => {
                let p = &self.link.paste;
                p.staged.store(false, Ordering::SeqCst);
                p.offered.store(m[1] == 1, Ordering::SeqCst);
                if m[1] != 1 {
                    *lock(&p.waiting) = None;
                }
            }
            MSG_PUT_BEGIN | MSG_PUT_DATA | MSG_PUT_END | MSG_PASTE_BATCH | MSG_PASTE_END => self.file(m),
            MSG_DRAG_QUERY => {
                if self.link.files_open() && !self.link.blocked() && !self.link.catching.swap(true, Ordering::SeqCst) {
                    let (serve, link) = (self.serve(), self.link.clone());
                    self.threads.retain(|t| !t.is_finished());
                    self.threads.push(std::thread::spawn(move || {
                        dragout::catch(CATCH, |paths| {
                            let _ = serve.send(Serve::Dragged(paths));
                        });
                        link.catching.store(false, Ordering::SeqCst);
                    }));
                }
            }
            MSG_LIST_COPIED => {
                let _ = self.serve().send(Serve::List);
            }
            MSG_GET => {
                if let Some(i) = be32(m, 1) {
                    let _ = self.serve().send(Serve::Get(i));
                }
            }
            MSG_PC_MONITOR if m.len() >= 2 => self.link.monitor_index.store(m[1] as usize, Ordering::SeqCst),
            MSG_PC_ONLY if m.len() >= 2 => pcdisplay::only(&self.link, m[1] != 0),
            MSG_PC_STOP => {
                self.link.cancelled.fetch_add(1, Ordering::SeqCst);
                let _ = self.serve().send(Serve::Stop);
            }
            _ => return false,
        }
        true
    }

    /// Ctrl+V: istemcinin kopyaladığı dosyalar henüz burada değilse istenir ve tuş, gelene dek bekletilir. True: tuş
    /// yutuldu. `v`: tuş V mi; `ctrl_only`: basılı tek değiştirici Ctrl mi.
    pub fn takes_key(&mut self, v: bool, down: bool, ctrl_only: bool) -> bool {
        if !v {
            return false;
        }
        if !down {
            return std::mem::take(&mut self.held_v);
        }
        let p = &self.link.paste;
        if !ctrl_only || !p.offered.load(Ordering::SeqCst) || p.staged.load(Ordering::SeqCst) || !self.link.files_open() {
            return false;
        }
        let mut waiting = lock(&p.waiting);
        match *waiting {
            Some((_, at)) if at.elapsed() < PASTE_GIVE_UP => {}
            // Dosyalar gelmedi: panoda ne varsa o yapışsın.
            Some(_) => {
                *waiting = None;
                p.offered.store(false, Ordering::SeqCst);
                return false;
            }
            None => {
                *waiting = Some((unsafe { GetForegroundWindow() }.0 as isize, Instant::now()));
                let _ = self.link.tx.send(vec![MSG_WANT]);
            }
        }
        self.held_v = true;
        true
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.link.stop.store(true, Ordering::SeqCst);
        self.audio = None;
        self.board = None;
        self.files = None;
        self.serve = None;
        // Yarım dosyalar silinmeden oturum bitmiş sayılmaz. Takılan (ağ sürücüsü, yanıt vermeyen Gezgin) beklenmez.
        let until = Instant::now() + Duration::from_secs(3);
        for t in self.threads.drain(..) {
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Bu bilgisayarın panosu

enum Board {
    Write(Clip),
    /// Geçici klasöre inen dosyalar; yanıt: yazıldı mı.
    Files(Vec<PathBuf>, Sender<bool>),
}

/// Gerçek pano; testte bellek (kullanıcının panosuna dokunulmasın).
#[cfg(not(test))]
mod board {
    pub use crate::clipboard::{is_remote, read, write_files_remote as write_files, write_remote as write};

    pub fn seq() -> u32 {
        unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
    }
}

#[cfg(test)]
pub(crate) mod board {
    use super::*;

    #[derive(Clone, PartialEq, Debug)]
    pub enum Item {
        Nothing,
        Clip(Clip),
        Files(Vec<PathBuf>),
    }

    static CONTENT: Mutex<(u32, Item)> = Mutex::new((1, Item::Nothing));

    /// Kullanıcı (ya da bir uygulama) kopyaladı.
    pub fn copy(i: Item) -> u32 {
        let mut c = lock(&CONTENT);
        *c = (c.0 + 1, i);
        c.0
    }

    pub fn content() -> Item {
        lock(&CONTENT).1.clone()
    }

    static REMOTE: AtomicUsize = AtomicUsize::new(0);

    /// Bu bilgisayardaki Ayna, başka bir uzak ekrandan geleni yazdı.
    pub fn copy_remote(i: Item) -> u32 {
        let mut c = lock(&CONTENT);
        *c = (c.0 + 1, i);
        REMOTE.store(c.0 as usize, Ordering::SeqCst);
        c.0
    }

    pub fn is_remote(seq: u32) -> bool {
        REMOTE.load(Ordering::SeqCst) == seq as usize
    }

    pub fn seq() -> u32 {
        lock(&CONTENT).0
    }

    pub fn read() -> clipboard::Read {
        match content() {
            Item::Nothing => clipboard::Read::Nothing,
            Item::Clip(c) => clipboard::Read::Clip(c),
            Item::Files(f) => clipboard::Read::Files(f),
        }
    }

    pub fn write(_: HWND, clip: &Clip) -> Option<u32> {
        Some(copy_remote(Item::Clip(clip.clone())))
    }

    pub fn write_files(_: HWND, files: &[PathBuf]) -> Option<u32> {
        Some(copy_remote(Item::Files(files.to_vec())))
    }
}

/// Panoyu izler ve yazar. Panonun sahibi olacak pencere bu iş parçacığınındır; sahibine gönderilen iletiler için
/// kuyruk pompalanır.
fn board_loop(link: &Link, orders: &Receiver<Board>, serve: &Sender<Serve>) {
    let owner = unsafe {
        CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 0, 0, HWND_MESSAGE, HMENU::default(), HINSTANCE::default(), None)
    }
    .unwrap_or_default();
    // Oturumdan önce kopyalananlar gönderilmez.
    let mut seen = board::seq();
    // Yankı önleme: en son yazdığımız içerik (bir pano yöneticisi aynısını yeniden yazarsa geri gitmesin).
    let mut digest = 0;
    let mut retries = 0;
    while link.alive() {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        match orders.recv_timeout(Duration::from_millis(50)) {
            Ok(order) => {
                let allowed = !link.blocked();
                let wrote = match &order {
                    Board::Write(clip) if allowed && link.clip_open() => board::write(owner, clip),
                    Board::Files(files, _) if allowed && link.files_open() => board::write_files(owner, files),
                    _ => None,
                };
                if let Some(seq) = wrote {
                    seen = seq;
                    digest = if let Board::Write(clip) = &order { clip.digest() } else { 0 };
                    let _ = serve.send(Serve::Copied(Vec::new()));
                }
                if let Board::Files(_, reply) = order {
                    let _ = reply.send(wrote.is_some());
                }
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let seq = board::seq();
        if seq == seen {
            continue;
        }
        let (clip_on, files_on) = (link.clip_open(), link.files_open());
        if link.blocked() || !(clip_on || files_on) || board::is_remote(seq) {
            // Kilitliyken ya da izin yokken kopyalanan sonradan da gitmez. Bu bilgisayarın başka bir uzak ekranından
            // gelen de gitmez; istemcinin dosyaları artık beklenmez.
            seen = seq;
            digest = 0;
            link.paste.offered.store(false, Ordering::SeqCst);
            *lock(&link.paste.waiting) = None;
            let _ = serve.send(Serve::Copied(Vec::new()));
            continue;
        }
        let read = board::read();
        if matches!(read, clipboard::Read::Busy) && retries < 10 {
            retries += 1;
            continue;
        }
        (seen, retries) = (seq, 0);
        // Burada daha yeni bir şey kopyalandı: istemcinin dosyaları artık beklenmez.
        link.paste.offered.store(false, Ordering::SeqCst);
        *lock(&link.paste.waiting) = None;
        let (files, clip) = match read {
            clipboard::Read::Files(files) if files_on => (files, None),
            clipboard::Read::Clip(clip) if clip_on => (Vec::new(), Some(clip)),
            _ => (Vec::new(), None),
        };
        let _ = serve.send(Serve::Copied(files));
        if let Some(clip) = clip.filter(|c| c.digest() != digest) {
            link.send_clip(&clip);
        }
        digest = 0;
    }
    if !owner.is_invalid() {
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Burada kopyalanan dosyaların istemciye verilmesi

enum Serve {
    /// Panodaki dosyalar (boşsa artık yok).
    Copied(Vec<PathBuf>),
    /// O anda sürüklenen öğeler (boşsa yok).
    Dragged(Vec<PathBuf>),
    List,
    Get(u32),
    Stop,
}

/// Kopyalanan öğelerin içindeki dosyalar: yer, göreli ad, boyut.
type Listing = Vec<(PathBuf, String, u64)>;

fn listing(paths: &[PathBuf]) -> Listing {
    let mut files = crate::mac::list_files(paths);
    files.truncate(pcfiles::MAX_FILES);
    files
        .into_iter()
        .map(|(p, rel)| {
            let size = std::fs::metadata(&p).map_or(0, |m| m.len());
            (p, rel, size)
        })
        .collect()
}

fn list_message(files: &Listing) -> Vec<u8> {
    let mut m = vec![MSG_LIST, 1];
    m.extend_from_slice(&(files.len() as u16).to_be_bytes());
    for (_, rel, size) in files {
        let name = &rel.as_bytes()[..rel.len().min(u16::MAX as usize)];
        m.extend_from_slice(&size.to_be_bytes());
        m.extend_from_slice(&(name.len() as u16).to_be_bytes());
        m.extend_from_slice(name);
    }
    m
}

fn serve_loop(link: &Link, orders: &Receiver<Serve>) {
    let mut copied: Vec<PathBuf> = Vec::new();
    // Verilmiş liste: istemci yalnız bunun sıra numaralarını, her birini bir kez isteyebilir.
    let mut listed: Listing = Vec::new();
    let mut queue: VecDeque<u32> = VecDeque::new();
    let mut given: HashSet<u32> = HashSet::new();
    while link.alive() {
        let order = if queue.is_empty() {
            match orders.recv_timeout(Duration::from_millis(200)) {
                Ok(o) => Some(o),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            orders.try_recv().ok()
        };
        match order {
            Some(Serve::Copied(paths)) => {
                // Pano değişti: eski liste geçersiz. İstenmiş ama verilmemiş dosyalar bildirilir ki istemci beklemesin.
                listed.clear();
                given.clear();
                for i in queue.drain(..) {
                    let _ = link.tx.send(tagged(MSG_GET_ERROR, i));
                }
                if paths.is_empty() && copied.is_empty() {
                    continue;
                }
                let files = listing(&paths);
                copied = if files.is_empty() { Vec::new() } else { paths };
                let mut m = vec![MSG_COPIED];
                m.extend_from_slice(&(files.len() as u16).to_be_bytes());
                m.extend_from_slice(&files.iter().fold(0u64, |sum, f| sum.saturating_add(f.2)).to_be_bytes());
                let _ = link.tx.send(m);
            }
            Some(Serve::List) => {
                let open = link.files_open() && !link.blocked();
                listed = if open { listing(&copied) } else { Vec::new() };
                queue.clear();
                given.clear();
                let _ = link.tx.send(list_message(&listed));
            }
            Some(Serve::Dragged(paths)) => {
                let open = link.files_open() && !link.blocked();
                let files = if open { listing(&paths) } else { Vec::new() };
                if files.is_empty() {
                    let _ = link.tx.send(vec![MSG_DRAG_LIST, 0, 0]);
                    continue;
                }
                listed = files;
                queue.clear();
                given.clear();
                let mut m = vec![MSG_DRAG_LIST];
                m.extend_from_slice(&list_message(&listed)[2..]);
                let _ = link.tx.send(m);
            }
            Some(Serve::Get(i)) => {
                if i as usize >= listed.len() {
                    let _ = link.tx.send(tagged(MSG_GET_ERROR, i));
                } else if given.insert(i) {
                    queue.push_back(i);
                }
            }
            Some(Serve::Stop) => {
                queue.clear();
                listed.clear();
            }
            None => {
                let Some(i) = queue.pop_front() else { continue };
                let Some((path, _, size)) = listed.get(i as usize) else { continue };
                let _busy = Busy::new();
                let ok = give(link, i, path, *size);
                let _ = link.tx.send(tagged(if ok { MSG_GET_END } else { MSG_GET_ERROR }, i));
            }
        }
    }
}

/// Dosyayı gönderir; kilitliyken bekler, izin kapanınca ya da vazgeçilince yarıda keser (false).
fn give(link: &Link, i: u32, path: &std::path::Path, size: u64) -> bool {
    use std::io::Read as _;
    let began = link.cancelled.load(Ordering::SeqCst);
    let going = || link.alive() && link.files_open() && link.cancelled.load(Ordering::SeqCst) == began;
    let wanted = || {
        while link.blocked() && going() {
            std::thread::sleep(Duration::from_millis(100));
        }
        going()
    };
    // Kopyalandıktan sonra yerine bağ ya da başka bir dosya konmuş olabilir: açmadan önce ve açtıktan sonra bakılır.
    let plain = || std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    if !wanted() || !plain() {
        return false;
    }
    let Ok(f) = std::fs::File::open(path) else { return false };
    if !plain() || !f.metadata().is_ok_and(|m| m.is_file() && m.len() == size) {
        return false;
    }
    if link.tx.send(tagged(MSG_GET_BEGIN, i)).is_err() {
        return false;
    }
    let mut f = f.take(size);
    let mut buf = vec![0u8; CHUNK];
    loop {
        match f.read(&mut buf) {
            Ok(0) => return true,
            Ok(n) if wanted() => {
                let mut m = tagged(MSG_GET_DATA, i);
                m.extend_from_slice(&buf[..n]);
                if !link.send_bulk(m) {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Gelen dosyalar

/// Bir bırakma ya da yapıştırma.
struct Batch {
    id: u32,
    /// Hedef; alınamıyorsa yok.
    folder: Option<Folder>,
    done: u16,
    /// Panoya girecek (geçici klasörde); tamamlanmadan bırakılırsa klasör silinir.
    paste: bool,
}

impl Drop for Batch {
    fn drop(&mut self) {
        if let Some(f) = self.folder.take().filter(|_| self.paste) {
            let _ = std::fs::remove_dir_all(f.path());
        }
    }
}

struct Slot {
    id: u32,
    batch: u32,
    /// Alınamayan dosyanın verisi atılır, sonunda istemciye söylenir.
    file: Option<Incoming>,
    refused: bool,
}

struct Files {
    link: Arc<Link>,
    board: Sender<Board>,
    /// Açık dosyalar klasörlerinden önce bırakılır (açıkken klasör silinemez).
    slots: Vec<Slot>,
    batches: VecDeque<Batch>,
    /// Kilitlendiğinden beri gelen bayt.
    grace: usize,
    /// Dosya sürerken uygulama kendini güncelleyip kapanmasın.
    _busy: Option<Busy>,
}

fn files_loop(link: Arc<Link>, frames: &Receiver<Vec<u8>>, board: Sender<Board>) {
    let mut f = Files { link: link.clone(), board, batches: VecDeque::new(), slots: Vec::new(), grace: 0, _busy: None };
    while link.alive() {
        match frames.recv_timeout(Duration::from_millis(200)) {
            Ok(m) => {
                f.frame(&m);
                link.backlog.fetch_sub(1, Ordering::SeqCst);
            }
            Err(RecvTimeoutError::Timeout) => f.check(0),
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

impl Files {
    /// İzin kapandıysa ya da kilitliyken gelen veri payı aştıysa süren dosyalar silinir.
    fn check(&mut self, bytes: usize) {
        self.grace = if self.link.blocked() { self.grace.saturating_add(bytes) } else { 0 };
        if self.open() {
            return;
        }
        for s in self.slots.iter_mut().filter(|s| s.file.is_some()) {
            s.file = None;
            s.refused = true;
            util::log("PC paylaşımı: dosya aktarımı durduruldu (izin kapalı ya da ekran kilitli).");
        }
    }

    fn open(&self) -> bool {
        pchost::sharing_allowed() && self.grace <= GRACE
    }

    /// Yeni dosya alınabilir mi: kilitliyken yalnız yoldaki dosyalar sürer.
    fn starts(&self) -> bool {
        self.open() && !self.link.blocked()
    }

    fn frame(&mut self, m: &[u8]) {
        self.check(m.len());
        match m[0] {
            MSG_PASTE_BATCH => {
                if let Some(id) = be32(m, 1) {
                    // Alınmayan da hatırlanır: dosyaları bırakma sanılıp başka klasöre yazılmasın.
                    let ok = self.starts() && self.link.files_open();
                    let folder = if ok { pcfiles::staging().and_then(|d| Folder::new(&d, MAX_STAGED)).ok() } else { None };
                    self.add(Batch { id, folder, done: 0, paste: true });
                }
            }
            MSG_PASTE_END => {
                if let Some(id) = be32(m, 1) {
                    self.pasted(id, m.get(5) == Some(&1));
                }
            }
            MSG_PUT_BEGIN => self.begin(m),
            MSG_PUT_DATA => {
                let Some(s) = be32(m, 1).and_then(|id| self.slots.iter_mut().find(|s| s.id == id)) else { return };
                if let Some(Err(why)) = s.file.as_mut().map(|f| f.write(&m[5..])) {
                    util::log(&format!("PC paylaşımı: gelen dosya yazılamadı: {why}"));
                    s.file = None;
                    s.refused = true;
                }
            }
            MSG_PUT_END => self.end(m),
            _ => {}
        }
        match (self.slots.is_empty(), self._busy.is_some()) {
            (false, false) => self._busy = Some(Busy::new()),
            (true, true) => self._busy = None,
            _ => {}
        }
    }

    fn add(&mut self, b: Batch) {
        let oldest = (self.batches.len() >= MAX_BATCHES).then(|| self.batches[0].id);
        self.slots.retain(|s| s.batch != b.id && Some(s.batch) != oldest);
        self.batches.retain(|x| x.id != b.id && Some(x.id) != oldest);
        self.batches.push_back(b);
    }

    /// [toplu iş][no][boy u64][x][y][ad uz.][göreli ad]
    fn begin(&mut self, m: &[u8]) {
        let (Some(batch), Some(id), Some(size), Some(x), Some(y), Some(len)) =
            (be32(m, 1), be32(m, 5), be64(m, 9), be16(m, 17), be16(m, 19), be16(m, 21))
        else {
            return;
        };
        let name = m.get(23..23 + len as usize).and_then(|n| std::str::from_utf8(n).ok());
        if self.slots.len() >= MAX_OPEN {
            self.slots.remove(0);
        }
        self.slots.retain(|s| s.id != id);
        let allowed = self.starts();
        if allowed && !self.batches.iter().any(|b| b.id == batch) {
            let folder = Folder::new(&drop_folder(&self.link, x, y), pcfiles::MAX_BYTES);
            if let Err(e) = &folder {
                util::log(&format!("PC paylaşımı: hedef klasör açılamadı: {e}"));
            }
            self.add(Batch { id: batch, folder: folder.ok(), done: 0, paste: false });
        }
        let file = match (self.batches.iter_mut().find(|b| b.id == batch).and_then(|b| b.folder.as_mut()), name) {
            (Some(f), Some(name)) if allowed => f.open(name, size),
            _ => Err("alınmıyor (izin kapalı, ekran kilitli ya da klasör yok)".into()),
        };
        if let Err(why) = &file {
            // Ad günlüğe yazılmaz: karşı tarafın metni.
            util::log(&format!("PC paylaşımı: gelen dosya alınmadı: {why}"));
        }
        self.slots.push(Slot { id, batch, refused: file.is_err(), file: file.ok() });
    }

    /// İstemciye [toplu iş][biten sayısı][klasör adı] döner; ad boşsa yazılamadı. Eksik gelen (istemci okuyamadı ya da
    /// vazgeçti) yerine konmaz ama yazılamadı da sayılmaz.
    fn end(&mut self, m: &[u8]) {
        let Some(at) = be32(m, 1).and_then(|id| self.slots.iter().position(|s| s.id == id)) else { return };
        let s = self.slots.remove(at);
        let mut refused = s.refused;
        let (mut done, mut label) = (1, String::new());
        if let Some(b) = self.batches.iter_mut().find(|b| b.id == s.batch) {
            b.done = b.done.saturating_add(1);
            done = b.done;
            if let Some(folder) = b.folder.as_mut() {
                label = folder.label();
                match s.file {
                    Some(f) if f.complete() => {
                        if let Err(why) = folder.finish(f) {
                            util::log(&format!("PC paylaşımı: gelen dosya yerine konamadı: {why}"));
                            refused = true;
                        }
                    }
                    // Verisi burada atlandıysa kopyalandı denmez.
                    Some(_) => refused |= self.link.skipped.swap(false, Ordering::SeqCst),
                    None => {}
                }
            }
        }
        let mut reply = tagged(MSG_PUT_DONE, s.batch);
        reply.extend_from_slice(&done.to_be_bytes());
        if !refused {
            reply.extend_from_slice(label.as_bytes());
        }
        let _ = self.link.tx.send(reply);
    }

    /// İstemcinin kopyaladığı dosyalar indi: panoya girer, bekleyen Ctrl+V uygulanır.
    fn pasted(&mut self, id: u32, whole: bool) {
        let Some(at) = self.batches.iter().position(|b| b.id == id && b.paste) else { return };
        let Some(mut batch) = self.batches.remove(at) else { return };
        self.slots.retain(|s| s.batch != id);
        let p = &self.link.paste;
        let items = batch.folder.as_ref().map(|f| f.items.clone()).unwrap_or_default();
        let mut ok = whole && !items.is_empty() && p.offered.load(Ordering::SeqCst);
        if ok {
            let (tx, rx) = mpsc::channel();
            ok = self.board.send(Board::Files(items, tx)).is_ok() && rx.recv_timeout(Duration::from_secs(5)) == Ok(true);
        }
        let waiting = lock(&p.waiting).take();
        if !ok {
            // Gelmedi: Ctrl+V artık bekletilmez. Klasör `batch` ile silinir.
            p.offered.store(false, Ordering::SeqCst);
            return;
        }
        // Dosyalar panoda: klasör kalır.
        batch.folder = None;
        p.staged.store(true, Ordering::SeqCst);
        let Some((window, since)) = waiting else { return };
        if since.elapsed() < PASTE_WAIT && unsafe { GetForegroundWindow() }.0 as isize == window && !self.link.blocked() {
            paste_now();
        } else {
            // Kullanıcı bu arada başka yere geçti: yanlış yere yapışmasın.
            let _ = self.link.tx.send(vec![MSG_PC_STATE, pchost::PC_NOTICE, pchost::NOTICE_PASTE_READY]);
        }
    }
}

/// Bekletilen Ctrl+V. Testte hiçbir tuş gönderilmez.
#[cfg(not(test))]
fn paste_now() {
    use crate::pccapture::key;
    const CTRL: u16 = 0x1D;
    const V: u16 = 0x2F;
    let held = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x11) } < 0;
    if !held {
        key(CTRL, false, true);
    }
    key(V, false, true);
    key(V, false, false);
    if !held {
        key(CTRL, false, false);
    }
}

#[cfg(test)]
fn paste_now() {
    tests::PASTES.fetch_add(1, Ordering::SeqCst);
}

// ---------------------------------------------------------------------------------------------
// Bırakılan yer

/// Bırakılan noktadaki klasör: Gezgin penceresiyse gösterdiği klasör, masaüstüyse Masaüstü, değilse İndirilenler.
fn drop_folder(link: &Link, x: u16, y: u16) -> PathBuf {
    #[cfg(test)]
    if let Some(d) = lock(&tests::DROP).clone() {
        return d;
    }
    let r = *lock(&link.monitor);
    let at = |n: u16, start: i32, len: i32| start + (n as i64 * (len.max(1) - 1) as i64 / u16::MAX as i64) as i32;
    let pt = POINT { x: at(x, r.left, r.right - r.left), y: at(y, r.top, r.bottom - r.top) };
    folder_at(pt).unwrap_or_else(util::downloads_dir)
}

/// Ekrandaki noktada görünen klasör: masaüstü ya da Gezgin penceresinin gösterdiği.
pub fn folder_at(pt: POINT) -> Option<PathBuf> {
    let (root, class) = unsafe {
        let root = GetAncestor(WindowFromPoint(pt), GA_ROOT);
        let mut name = [0u16; 64];
        let n = GetClassNameW(root, &mut name) as usize;
        (root, String::from_utf16_lossy(&name[..n]))
    };
    match class.as_str() {
        "Progman" | "WorkerW" => Some(util::desktop_dir()),
        "CabinetWClass" => {
            // Gezgin yanıt vermezse beklenmez.
            let (tx, rx) = mpsc::channel();
            let h = root.0 as isize;
            std::thread::spawn(move || {
                let _ = tx.send(unsafe { explorer_folder(HWND(h as _)) });
            });
            rx.recv_timeout(Duration::from_secs(2)).ok().flatten()
        }
        _ => None,
    }
}

/// Gezgin penceresinin (açık sekmesinin) gösterdiği klasör; sanal klasörse (Bu bilgisayar, arama) yok.
unsafe fn explorer_folder(root: HWND) -> Option<PathBuf> {
    use windows::core::{Interface, VARIANT};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IServiceProvider, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows::Win32::UI::Shell::{IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, SHGetPathFromIDListW, SID_STopLevelBrowser, ShellWindows};
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    // Windows 11 sekmeleri: öndeki sekme ilk ShellTabWindowClass çocuğudur; pencere her sekme için ayrı listelenir.
    let tab = FindWindowExW(root, HWND::default(), w!("ShellTabWindowClass"), None).unwrap_or_default();
    let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
    for i in 0..windows.Count().ok()?.min(256) {
        let Ok(item) = windows.Item(&VARIANT::from(i)) else { continue };
        let Ok(browser) = item.cast::<IServiceProvider>().and_then(|s| s.QueryService::<IShellBrowser>(&SID_STopLevelBrowser)) else { continue };
        let Ok(own) = browser.GetWindow() else { continue };
        let ours = if tab.is_invalid() { own == root || GetAncestor(own, GA_ROOT) == root } else { own == tab };
        if !ours {
            continue;
        }
        let folder: IPersistFolder2 = browser.QueryActiveShellView().ok()?.cast::<IFolderView>().ok()?.GetFolder().ok()?;
        let pidl = folder.GetCurFolder().ok()?;
        let mut path = [0u16; 260];
        let real = SHGetPathFromIDListW(pidl, &mut path).as_bool();
        CoTaskMemFree(Some(pidl as *const _));
        let len = path.iter().position(|&c| c == 0).unwrap_or(0);
        let path = PathBuf::from(String::from_utf16_lossy(&path[..len]));
        return (real && path.is_absolute() && path.is_dir()).then_some(path);
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pcfiles::TestDir;

    /// Bırakma hedefi (gerçek pencerelere bakılmasın).
    pub static DROP: Mutex<Option<PathBuf>> = Mutex::new(None);
    /// Uygulanan Ctrl+V sayısı (tuş gönderilmez).
    pub static PASTES: AtomicUsize = AtomicUsize::new(0);
    /// `sharing_allowed` değiştiren testler sırayla çalışır.
    pub static PERMISSION: Mutex<()> = Mutex::new(());

    #[test]
    fn clipboard_parts_are_joined_and_limited() {
        let mut c = ClipParts::default();
        let m = |kind, flags, data: &[u8]| [&[MSG_CLIP, kind, flags], data].concat();
        assert_eq!(c.push(&m(1, 3, b"tek")), Some(Clip::Text("tek".into())));
        // Çok baytlı karakter parça sınırında bölünebilir.
        let (a, b) = "çay".as_bytes().split_at(1);
        assert_eq!(c.push(&m(1, 1, a)), None);
        assert_eq!(c.push(&m(1, 2, b)), Some(Clip::Text("çay".into())));
        // Başlangıçsız, tür değiştiren ve bozuk parça.
        assert_eq!(c.push(&m(1, 2, b"x")), None);
        assert_eq!(c.push(&m(1, 1, b"x")), None);
        assert_eq!(c.push(&m(2, 2, b"x")), None);
        assert_eq!(c.push(&m(1, 2, b"x")), None);
        assert_eq!(c.push(&m(2, 3, b"resim degil")), None);
        assert_eq!(c.push(&m(9, 3, b"x")), None);
        assert_eq!(c.push(&m(1, 3, &[0xFF])), None);
        assert_eq!(c.push(&[MSG_CLIP, 1]), None);
        // Metin sınırı.
        let part = vec![b'a'; CHUNK];
        assert_eq!(c.push(&m(1, 1, &part)), None);
        for _ in 0..MAX_TEXT / CHUNK {
            assert_eq!(c.push(&m(1, 0, &part)), None);
        }
        assert_eq!(c.push(&m(1, 2, b"son")), None, "sınırı aşan metin atılır");
    }

    fn put(batch: u32, id: u32, size: u64, name: &str) -> Vec<u8> {
        let mut m = vec![MSG_PUT_BEGIN];
        m.extend_from_slice(&batch.to_be_bytes());
        m.extend_from_slice(&id.to_be_bytes());
        m.extend_from_slice(&size.to_be_bytes());
        m.extend_from_slice(&[0; 4]);
        m.extend_from_slice(&(name.len() as u16).to_be_bytes());
        m.extend_from_slice(name.as_bytes());
        m
    }

    fn data(id: u32, d: &[u8]) -> Vec<u8> {
        [tagged(MSG_PUT_DATA, id), d.to_vec()].concat()
    }

    /// Kilit: yoldaki veri yazılır, fazlası dosyayı siler; kilit açılınca yenisi alınır. Bozuk iletiler çökertmez.
    #[test]
    fn locked_screen_stops_a_transfer() {
        let _one = lock(&PERMISSION);
        let d = TestDir::new();
        let (tx, rx) = mpsc::channel();
        let link = Arc::new(Link::new(tx, Arc::new(AtomicBool::new(false)), RECT::default()));
        let mut f = Files { link: link.clone(), board: mpsc::channel().0, batches: VecDeque::new(), slots: Vec::new(), grace: 0, _busy: None };
        // Kilitliyken yapıştırma da başlamaz; dosyaları bırakma sanılmaz.
        *lock(&DROP) = Some(d.0.clone());
        link.want.store(BIT_FILES, Ordering::SeqCst);
        link.screen.store(Screen::Locked as u8, Ordering::SeqCst);
        f.frame(&tagged(MSG_PASTE_BATCH, 5));
        link.screen.store(Screen::Open as u8, Ordering::SeqCst);
        f.frame(&put(5, 50, 0, "yapıştırılan.txt"));
        f.frame(&tagged(MSG_PUT_END, 50));
        assert!(d.tree().is_empty());
        assert_eq!(rx.try_recv().unwrap().len(), 7, "yazılamadı");
        *lock(&DROP) = None;
        f.add(Batch { id: 7, folder: Folder::new(&d.0, pcfiles::MAX_BYTES).ok(), done: 0, paste: false });
        let part = vec![1u8; CHUNK];
        f.frame(&put(7, 1, (2 * GRACE) as u64, "büyük.bin"));
        f.frame(&data(1, &part));
        link.screen.store(Screen::Locked as u8, Ordering::SeqCst);
        f.frame(&data(1, &part));
        assert_eq!(d.tree().len(), 1, "yoldaki dosya kısa süre sürer");
        f.frame(&put(7, 8, 0, "yeni.txt"));
        f.frame(&tagged(MSG_PUT_END, 8));
        assert_eq!((d.tree().len(), rx.try_recv().unwrap().len()), (1, 7), "kilitliyken yeni dosya başlamaz");
        for _ in 0..GRACE / CHUNK + 2 {
            f.frame(&data(1, &part));
        }
        assert!(d.tree().is_empty(), "yarım dosya silinmedi");
        f.frame(&put(7, 2, 1, "kilitliyken.txt"));
        f.frame(&tagged(MSG_PUT_END, 2));
        f.frame(&tagged(MSG_PUT_END, 1));
        assert_eq!(rx.try_iter().map(|m| m.len()).collect::<Vec<_>>(), [7, 7], "ikisi de yazılamadı bildirilir");
        link.screen.store(Screen::Open as u8, Ordering::SeqCst);
        f.frame(&put(7, 3, 2, "sonra.txt"));
        f.frame(&data(3, b"ok"));
        f.frame(&tagged(MSG_PUT_END, 3));
        assert_eq!(d.tree(), ["sonra.txt"]);
        let full = put(7, 4, 2, "x");
        for n in 1..full.len() {
            f.frame(&full[..n]);
        }
        for kind in [MSG_PUT_DATA, MSG_PUT_END, MSG_PASTE_BATCH, MSG_PASTE_END] {
            for n in 1..5 {
                f.frame(&[kind, 0, 0, 0, 9][..n]);
            }
        }
        f.frame(&data(77, b"bilinmeyen"));
        f.slots.clear();
        assert_eq!(d.tree(), ["sonra.txt"]);
    }

    /// Ctrl+V dosyalar gelene dek bekler; başka tuşlar ve dosya önerilmemişken Ctrl+V olduğu gibi geçer.
    #[test]
    fn paste_key_waits_for_the_files() {
        let _one = lock(&PERMISSION);
        let (tx, rx) = mpsc::channel();
        let link = Arc::new(Link::new(tx, Arc::new(AtomicBool::new(false)), RECT::default()));
        let mut s = Share::new(link.clone());
        assert_eq!(rx.recv().unwrap()[..2], [MSG_PC_STATE, PC_CAPS]);
        assert!(!s.takes_key(true, true, true), "öneri yok");
        link.want.store(BIT_FILES, Ordering::SeqCst);
        assert!(s.handle(&[MSG_OFFER, 1]));
        assert!(!s.takes_key(false, true, true) && !s.takes_key(true, true, false));
        assert!(s.takes_key(true, true, true) && s.takes_key(true, true, true), "tuş yinelemesi de yutulur");
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [vec![MSG_WANT]], "bir kez istenir");
        assert!(s.takes_key(true, false, true) && !s.takes_key(true, false, true), "yalnız yutulan basışın bırakılışı");
        link.paste.staged.store(true, Ordering::SeqCst);
        assert!(!s.takes_key(true, true, true), "dosyalar panoda");
        assert!(s.handle(&[MSG_OFFER, 0]) && lock(&link.paste.waiting).is_none());
        // Tanınmayan ve girdi iletileri bu modülün değil; eksik iletiler yok sayılır.
        for m in [&[0x10u8, 1, 2, 3, 4][..], &[0x13, 0, 1, 1], &[0x99], &[MSG_FEATURES], &[MSG_OFFER]] {
            assert!(!s.handle(m), "{m:?}");
        }
        assert!(s.handle(&[MSG_GET]) && s.handle(&[MSG_CLIP]) && s.handle(&[MSG_PUT_BEGIN]));
        assert!(s.handle(&[MSG_PC_MONITOR, 2]) && !s.handle(&[MSG_PC_MONITOR]));
        assert_eq!(link.monitor_index.load(Ordering::SeqCst), 2);
        assert!(s.handle(&[MSG_PC_ONLY, 1]) && !s.handle(&[MSG_PC_ONLY]));
    }

    fn link() -> (Arc<Link>, Receiver<Vec<u8>>) {
        let (tx, rx) = mpsc::channel();
        (Arc::new(Link::new(tx, Arc::new(AtomicBool::new(false)), RECT::default())), rx)
    }

    /// Yarım kalan yapıştırmanın geçici klasörü oturum bitince, vazgeçilince ve yenileri gelince silinir.
    #[test]
    fn unfinished_pastes_leave_no_folders() {
        let _one = lock(&PERMISSION);
        let (link, _rx) = link();
        link.want.store(BIT_FILES, Ordering::SeqCst);
        let mut f = Files { link, board: mpsc::channel().0, batches: VecDeque::new(), slots: Vec::new(), grace: 0, _busy: None };
        let begin = |f: &mut Files, id: u32| {
            f.frame(&tagged(MSG_PASTE_BATCH, id));
            f.frame(&put(id, id, 10, "yarım.bin"));
            f.frame(&data(id, b"123"));
            let dir = f.batches.back().unwrap().folder.as_ref().unwrap().path().to_path_buf();
            assert!(std::fs::read_dir(&dir).unwrap().count() == 1);
            dir
        };
        let a = begin(&mut f, 1);
        f.frame(&[tagged(MSG_PASTE_END, 1), vec![0]].concat());
        assert!(!a.exists(), "vazgeçildi");
        let first = begin(&mut f, 10);
        let rest: Vec<PathBuf> = (11..11 + MAX_BATCHES as u32).map(|id| begin(&mut f, id)).collect();
        assert!(!first.exists(), "en eskisi yenilere yer açtı");
        assert!(rest.iter().all(|d| d.exists()));
        drop(f);
        assert!(rest.iter().all(|d| !d.exists()), "oturum bitti");
    }

    /// Disk takılınca okuyucu bir kez bekler, sonra kuyruk boşalana dek veriyi beklemeden atar.
    #[test]
    fn a_stuck_disk_does_not_hold_the_session() {
        let (link, _rx) = link();
        let mut s = Share::new(link.clone());
        let (tx, frames) = mpsc::sync_channel(BACKLOG);
        s.files = Some(tx);
        let m = data(1, b"x");
        for _ in 0..BACKLOG {
            s.file(&m);
        }
        let began = Instant::now();
        s.file(&m);
        assert!(began.elapsed() >= STUCK && link.skipped.load(Ordering::SeqCst));
        let began = Instant::now();
        for _ in 0..100 {
            s.file(&m);
        }
        assert!(began.elapsed() < STUCK, "her kare yeniden bekletti");
        // Kuyruk boşalınca sürer.
        while frames.try_recv().is_ok() {
            link.backlog.fetch_sub(1, Ordering::SeqCst);
        }
        s.file(&m);
        assert!(frames.try_recv().is_ok() && !s.stuck);
    }

    #[test]
    fn sound_stops_at_the_lock_screen_and_on_a_slow_network() {
        let (link, rx) = link();
        let pcm = vec![1u8; 1920];
        link.send_audio(&pcm);
        assert_eq!(rx.try_iter().count(), 1);
        for screen in [Screen::Locked, Screen::Secure] {
            link.screen.store(screen as u8, Ordering::SeqCst);
            link.send_audio(&pcm);
        }
        assert_eq!(rx.try_iter().count(), 0, "kilitliyken ses gitti");
        link.screen.store(Screen::Open as u8, Ordering::SeqCst);
        for _ in 0..1000 {
            link.send_audio(&pcm);
        }
        let waiting: Vec<_> = rx.try_iter().collect();
        assert!(waiting.len() < 25, "tıkalı ağda ses birikti: {}", waiting.len());
        waiting.iter().for_each(|m| link.sent(m));
        link.send_audio(&pcm);
        assert_eq!(rx.try_iter().count(), 1, "ağ açılınca sürer");
    }

    /// Yalnız geçerli listedeki, değişmemiş dosya verilir; pano değişince eski liste biter.
    #[test]
    fn only_the_current_list_is_served() {
        let _one = lock(&PERMISSION);
        let d = TestDir::new();
        let (a, b) = (d.0.join("a.txt"), d.0.join("b.txt"));
        std::fs::write(&a, "aaa").unwrap();
        std::fs::write(&b, "bbb").unwrap();
        let (link, rx) = link();
        link.want.store(BIT_FILES, Ordering::SeqCst);
        let (tx, orders) = mpsc::channel();
        let l = link.clone();
        let t = std::thread::spawn(move || serve_loop(&l, &orders));
        let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        tx.send(Serve::Copied(vec![a.clone(), b.clone()])).unwrap();
        assert_eq!(next()[..3], [MSG_COPIED, 0, 2]);
        tx.send(Serve::Get(0)).unwrap();
        assert_eq!(next(), tagged(MSG_GET_ERROR, 0), "liste verilmeden dosya yok");
        tx.send(Serve::List).unwrap();
        assert_eq!(next()[..4], [MSG_LIST, 1, 0, 2]);
        tx.send(Serve::Get(0)).unwrap();
        assert_eq!([next()[0], next()[0], next()[0]], [MSG_GET_BEGIN, MSG_GET_DATA, MSG_GET_END]);
        // Listelendikten sonra değişen dosya verilmez.
        std::fs::write(&b, "bambaşka").unwrap();
        tx.send(Serve::Get(1)).unwrap();
        assert_eq!(next(), tagged(MSG_GET_ERROR, 1));
        tx.send(Serve::Copied(Vec::new())).unwrap();
        assert_eq!(next()[..3], [MSG_COPIED, 0, 0]);
        tx.send(Serve::Get(0)).unwrap();
        assert_eq!(next(), tagged(MSG_GET_ERROR, 0), "eski liste sürdü");
        // Sürüklenen dosya: aynı yolla, yalnız listelenen. İzin kapalıyken ya da kilitliyken liste boş.
        tx.send(Serve::Dragged(vec![a.clone()])).unwrap();
        assert_eq!(next(), [&[MSG_DRAG_LIST, 0, 1, 0, 0, 0, 0, 0, 0, 0, 3, 0, 5][..], b"a.txt"].concat());
        tx.send(Serve::Get(1)).unwrap();
        assert_eq!(next(), tagged(MSG_GET_ERROR, 1));
        tx.send(Serve::Get(0)).unwrap();
        assert_eq!([next()[0], next()[0], next()[0]], [MSG_GET_BEGIN, MSG_GET_DATA, MSG_GET_END]);
        link.screen.store(Screen::Locked as u8, Ordering::SeqCst);
        tx.send(Serve::Dragged(vec![a.clone()])).unwrap();
        assert_eq!(next(), [MSG_DRAG_LIST, 0, 0]);
        link.screen.store(Screen::Open as u8, Ordering::SeqCst);
        link.want.store(0, Ordering::SeqCst);
        tx.send(Serve::Dragged(vec![a])).unwrap();
        assert_eq!(next(), [MSG_DRAG_LIST, 0, 0]);
        link.stop.store(true, Ordering::SeqCst);
        t.join().unwrap();
    }

    /// Kilit beklenirken vazgeçilirse kilit açılmadan biter.
    #[test]
    fn a_waiting_file_can_be_cancelled() {
        let _one = lock(&PERMISSION);
        let d = TestDir::new();
        std::fs::write(d.0.join("a.txt"), "aaa").unwrap();
        let (link, _rx) = link();
        link.want.store(BIT_FILES, Ordering::SeqCst);
        link.screen.store(Screen::Locked as u8, Ordering::SeqCst);
        let (l, path) = (link.clone(), d.0.join("a.txt"));
        let t = std::thread::spawn(move || give(&l, 0, &path, 3));
        std::thread::sleep(Duration::from_millis(150));
        assert!(!t.is_finished());
        link.cancelled.fetch_add(1, Ordering::SeqCst);
        let began = Instant::now();
        assert!(!t.join().unwrap() && began.elapsed() < Duration::from_secs(1));
    }

    /// Uçtan uca testte sunucunun kendiliğinden ileti göndermesi için.
    pub fn send_raw(m: Vec<u8>) {
        let _ = lock(&CURRENT).upgrade().unwrap().tx.send(m);
    }

    #[test]
    fn list_message_matches_the_client_parser() {
        let m = list_message(&vec![(PathBuf::from("C:\\a"), "K/ç.txt".into(), 258)]);
        assert_eq!(m, [&[MSG_LIST, 1, 0, 1, 0, 0, 0, 0, 0, 0, 1, 2, 0, 8][..], "K/ç.txt".as_bytes()].concat());
        println!("yenileme hızı {} Hz", refresh_rate(RECT::default()));
    }
}
