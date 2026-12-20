//! Mac bağlantısı (AYNA2): aynı ağdaki Mac'i koduyla bulur, Mac'teki Ayna'yla şifreli bir oturum
//! açar; Mac'in ekran görüntüsünü (H.264) alır, fareyi ve klavyeyi gönderir. Başka program gerekmez.
//!
//! 1. Bul (UDP 21130): `AYNA1 FIND <kod> <cihaz> <nonce>` →
//!    `AYNA1 HERE <kod> <port> <imza|-> <ad>`. Eşleşilmiş Mac imzalı yanıt verir.
//! 2. El sıkışma (TCP 21130, satırlar):
//!    Windows: `AYNA2 COMMIT <cihaz> <SHA256(win-açık-anahtar|cihaz)>` (anahtara önceden bağlanma);
//!    Mac: `AYNA2 HI <nonce> <mac-açık-anahtar>`;
//!    Windows: `AYNA2 HELLO <cihaz> <imza|-> <win-açık-anahtar> <ad>` (Mac özeti doğrular).
//!    İki taraf geçici ECDH P-256 anahtarlarından ortak sır çıkarır;
//!    T = `AYNA2|nonce|mac-anahtar|win-anahtar|cihaz|ad` bağlamıyla HKDF-SHA256 yön başına AES-256-GCM
//!    anahtarlarını, ilk eşleşme için 6 haneli doğrulama kodunu ve yeni eşleşme anahtarını verir.
//!    Windows anahtarını Mac'inkini görmeden önce bağladığı için aradaki biri iki ekranda aynı kod
//!    çıkana dek anahtar deneyemez. İlk eşleşmede kodu iki tarafta da kullanıcı onaylar.
//!    Eşleşilmiş cihazlar T'yi anahtarla imzalar (HMAC).
//!    Mac: `AYNA2 WAIT` (onay soruluyor) … `AYNA2 OK NEW|SAME <imza>` | `DENY` | `OFF` | `BUSY`.
//! 3. Şifreli çerçeveler: `u32 uzunluk || AES-GCM(şifreli metin || etiket)`, nonce = 4 sıfır bayt ||
//!    64 bit sayaç (yön başına). Düz metnin ilk baytı mesaj türü (bkz. `MSG_*`).
//! 4. Dosyalar aynı şifreli oturumdan geçer. Windows → Mac: `PUT_BEGIN` (toplu iş, dosya no, boyut,
//!    bırakılan nokta, göreli ad) · `PUT_DATA` · `PUT_END`; Mac her dosyadan sonra `PUT_DONE`.
//!    Mac → Windows: Windows `DRAG_QUERY` sorar (Mac'te dosya sürüklenip pencere dışına çıkıldı),
//!    Mac `DRAG_LIST` ile sürüklenen dosyaları bildirir, Windows her birini `GET` ile ister, Mac
//!    `GET_BEGIN` · `GET_DATA` · `GET_END` ile gönderir.
//! 5. Windows'un eski iPhone kipine ait iletiler (`0x09`, `0x0A`, `0x18`, `0x1C`, `0x1D`) artık
//!    kullanılmıyor; numaraları ayrılmış kalır (Mac ajanıyla ortak protokol). Gelirse yok sayılır.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::crypto::{self, ct_eq, hex, unhex, Aead, EcdhKey};
use crate::gst::Player;
use crate::i18n::{self, tf};
use crate::macextra::{self, Extra};
use crate::{features, util};

mod more;
mod pc;
pub use pc::{Fetch, PcOptions, HOLD};
pub use more::{Found as FoundFile, Purpose, LARGE_COPY, SMALL_COPY, TARGET_APP, TARGET_MAC};

/// Durum değişti (iş parçacığı → Mac penceresi).
pub const WM_APP_MAC: u32 = WM_APP + 23;
/// Ayna'nın UDP (bulma) ve TCP (oturum) bağlantı noktası.
pub const AGENT_PORT: u16 = 21130;
const DEVICE_SETTING: &str = "CihazKimligi";
/// Son bağlanılan Mac'in kodu.
pub const CODE_SETTING: PCWSTR = w!("MacKodu");
/// Mac'teki onay sorusuna yanıt için bekleme süresi.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(90);
/// Bu süre hiç veri gelmezse (Mac'ten yanıt yok) bağlantı kopmuş sayılır.
const IDLE_TIMEOUT: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(2);
/// Bir çerçevenin en büyük boyu (4K anahtar kare bile bunun çok altında).
const MAX_FRAME: usize = 16 << 20;

// Mac → Windows
/// Ana görüntü [bayraklar: 1 anahtar kare, 2 HEVC (yoksa H.264)][Annex-B].
const MSG_VIDEO: u8 = 0x01;
const MSG_SCREEN: u8 = 0x02;
const MSG_PONG: u8 = 0x03;
const MSG_BYE: u8 = 0x04;
/// Mac → Windows: durum [kip][başarılı][metin]. Eskiden iPhone kipinin yanıtıydı; Mac bunu başka
/// uyarılar için de (ek ekran açılamadı) kullanır: metin varsa gösterilir, gerisi yok sayılır.
const MSG_STATE: u8 = 0x05;
/// Mac → Windows: imleç şekli [sıcak x][sıcak y][gen][yük][BGRA önceden çarpılmış]; gen 0 = ok.
const MSG_CURSOR: u8 = 0x06;
/// Windows → Mac: imleci Windows çizer; Mac imlecini görüntüden çıkarıp şeklini göndersin.
const MSG_LOCAL_CURSOR: u8 = 0x1A;
/// Mac → Windows: tanı [ana iş parçacığında en uzun bekleme ms][bayraklar: 1 = imleç okunamadı].
const MSG_DIAG: u8 = 0x07;
/// Fare hareketleri en çok bu sıklıkta gönderilir (Mac her olayı ayrı işler; boğulmasın).
const MOVE_INTERVAL: Duration = Duration::from_millis(5);
/// Mac → Windows: bir uygulama (oyun) fareyi kilitledi [açık]; kalkarken Mac imlecinin yeri [x u16][y u16].
const MSG_POINTER_LOCK: u8 = 0x08;
/// Windows → Mac: göreli fare hareketi [dx i16][dy i16] (fare kilitliyken).
const MSG_REL_MOVE: u8 = 0x1B;
// 0x09, 0x0A (Mac → Windows: iPhone görüntüsü ve boyutu): eski iPhone kipi, ayrılmış.
/// Windows → Mac: kullanılan pencere [fare][klavye]; 0 Mac, 2 ayrı uygulama penceresi (1 eski iPhone
/// penceresiydi, ayrılmış).
const MSG_TARGET: u8 = 0x19;
// 0x1C, 0x1D (Windows → Mac: iPhone anahtar karesi ve duraklatma): eski iPhone kipi, ayrılmış.
/// Windows → Mac: ek monitörler [n][birincil gen u16][birincil yük u16]([sıra][gen u16][yük u16][x i16][y i16])×n
/// (ayrı ekranlar kipi; yer birincil monitörün sol üstüne göre).
const MSG_LAYOUT: u8 = 0x1E;
/// Windows → Mac: fare hangi ek ekranda [sıra] (0 ana ekran).
const MSG_SCREEN_TARGET: u8 = 0x1F;
/// Windows → Mac: ek ekran penceresi gizli [sıra][açık]; anahtar kare [sıra].
const MSG_SCREEN_PAUSE: u8 = 0x29;
const MSG_SCREEN_KEYFRAME: u8 = 0x2A;
/// Windows → Mac: görüntü kalitesi [0 normal | 1 2K | 2 4K; 120 kare/sn istenirse +3][yetenek: 1 = HEVC çözülür].
const MSG_QUALITY: u8 = 0x2B;
const QUALITY_SETTING: PCWSTR = w!("MacKalite");

/// Ayarlardaki Mac görüntü kalitesi (0 normal, 1 2K, 2 4K).
pub fn quality() -> u8 {
    // 3, önceki sürümün "1080p ve 120 FPS" seçeneğiydi.
    util::read_setting(QUALITY_SETTING).filter(|q| *q < 3).unwrap_or(0) as u8
}

pub fn quality_label(q: u8) -> &'static str {
    match q {
        1 => i18n::t("2K (net)", "2K (sharp)"),
        2 => i18n::t("4K (en net)", "4K (sharpest)"),
        _ => i18n::t("Normal (1080p)", "Normal (1080p)"),
    }
}
/// Mac → Windows: ek ekranın görüntüsü [sıra][bayraklar][Annex-B] ve boyutu [sıra][gen][yük].
const MSG_SCREEN_VIDEO: u8 = 0x0B;
const MSG_SCREEN_SIZE: u8 = 0x0C;
/// Mac → Windows: günlük satırı [metin]; ajanın sürümü [u32] (oturum başında; eski ajan göndermez).
const MSG_LOG: u8 = 0x0D;
/// Mac → Windows: ek ekran etkinleşmedi [sıra][Mac'teki etkin ekran sayısı] (çipin ekran sınırı).
const MSG_SCREEN_FAIL: u8 = 0x0F;
const MSG_AGENT: u8 = 0x0E;
// Windows → Mac
pub const MSG_MOUSE_MOVE: u8 = 0x10;
pub const MSG_MOUSE_BUTTON: u8 = 0x11;
pub const MSG_SCROLL: u8 = 0x12;
pub const MSG_KEY: u8 = 0x13;
/// Windows (`pchost`) → istemci: [ne][değer]; ekranın durumu (kilitli, güvenli masaüstü…) ya da tek seferlik ipucu
/// (`pchost::PC_SCREEN`, `PC_NOTICE`). Mac ajanı göndermez.
pub const MSG_PC_STATE: u8 = 0x50;
const MSG_KEYFRAME: u8 = 0x14;
const MSG_PING: u8 = 0x15;
const MSG_PAUSE: u8 = 0x16;
const MSG_LEAVE: u8 = 0x17;
// 0x18 (Windows → Mac: iPhone kipi): artık gönderilmiyor, ayrılmış.
const MSG_PUT_BEGIN: u8 = 0x20;
const MSG_PUT_DATA: u8 = 0x21;
const MSG_PUT_END: u8 = 0x22;
const MSG_DRAG_QUERY: u8 = 0x23;
const MSG_GET: u8 = 0x24;
/// Windows → Mac: sürüklenen dosya Mac penceresinin üstünde [x][y][sayı][klasör][ad uz.][ad].
const MSG_HOVER: u8 = 0x25;
const MSG_HOVER_END: u8 = 0x26;
/// Windows → Mac: pano [tür][bayraklar: 1 ilk, 2 son][parça]. Mac 64 KB'tan büyük ileti almaz: parçalı.
const MSG_CLIP_OUT: u8 = 0x27;
/// Mac → Windows: pano [tür][veri] (tek ileti).
const MSG_CLIP_IN: u8 = 0x36;
const CLIP_CHUNK: usize = 60_000;
/// Pano parçaları yazıcı kuyruğunda en çok bu kadar birikir (girdi iletileri arada kalsın).
const CLIP_QUEUE_LIMIT: usize = 256 << 10;
/// Windows → Mac: pano paylaşımı açık mı [açık] (kapalıyken Mac panosunu göndermez).
const MSG_CLIP_ENABLE: u8 = 0x28;
// Mac → Windows (dosyalar)
const MSG_DRAG_LIST: u8 = 0x30;
const MSG_GET_BEGIN: u8 = 0x31;
const MSG_GET_DATA: u8 = 0x32;
const MSG_GET_END: u8 = 0x33;
const MSG_GET_ERROR: u8 = 0x34;
const MSG_PUT_DONE: u8 = 0x35;

/// Dosya olayı (iş parçacığı → Mac penceresi); WPARAM `FILES_*`.
pub const WM_APP_FILES: u32 = WM_APP + 28;
/// Mac imlecinin şekli değişti.
pub const WM_APP_CURSOR: u32 = WM_APP + 29;
/// Mac'te fare kilidi açıldı/kapandı.
pub const WM_APP_LOCK: u32 = WM_APP + 30;
// WM_APP + 31: eski iPhone kipi iletisiydi, boş.
/// Mac'te bir şey kopyalandı (`Mac::take_clipboard`).
pub const WM_APP_CLIP: u32 = WM_APP + 32;
/// Bir ek ekranın görüntü boyutu geldi.
pub const WM_APP_SCREENS: u32 = WM_APP + 33;
/// Mac'te sürüklenen dosyalar bildirildi; alınmaya başlanabilir.
pub const FILES_LISTED: usize = 1;
/// Mac'ten sürüklenen dosyaların hepsi geldi.
pub const FILES_READY: usize = 2;
/// Mac'te dosya sürüklenmiyordu.
pub const FILES_NONE: usize = 3;
/// Kullanıcıya gösterilecek not var (`Mac::take_note`).
pub const FILES_NOTE: usize = 4;
/// Mac'te dosya kopyalandı (`Mac::copied`).
pub const FILES_COPIED: usize = 5;
/// Arama sonucu geldi (`Mac::found`).
pub const FILES_FOUND: usize = 6;
/// Uygulama penceresinin durumu değişti.
pub const FILES_APPWIN: usize = 7;
/// Gönderim parçası ve gönderilmeyi bekleyen en çok dosya verisi.
const CHUNK: usize = 60_000;
const QUEUE_LIMIT: usize = 4 << 20;
const MAX_ITEMS: usize = 2000;

/// Karşı taraf: Mac (ajan, TCP/UDP 21130) ya da Ayna'nın çalıştığı başka bir Windows (`pchost`, 21131). Protokol
/// ve kripto aynı; eşleşme anahtarı ve son adres ayarları ayrı, Mac'e özgü iletiler (pano, dosya, ek ekran, ses,
/// kalite, uygulama penceresi, güç) Windows'a gönderilmez.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Mac,
    Pc,
}

impl Kind {
    pub fn port(self) -> u16 {
        match self {
            Kind::Mac => AGENT_PORT,
            Kind::Pc => crate::pchost::PORT,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Idle,
    Searching,
    /// Mac'te onay bekleniyor; iki ekranda aynı görünmesi gereken doğrulama kodu.
    Waiting { name: String, sas: String },
    /// Mac onayladı; ilk eşleşmede Windows kullanıcısı da kodun aynı olduğunu onaylamalı.
    Confirm { name: String, sas: String },
    Connecting(String),
    Connected(String),
    Failed(String),
}

impl State {
    pub fn text(&self) -> String {
        match self {
            State::Idle => i18n::t("Bağlı değil", "Not connected").into(),
            State::Searching => i18n::t("Ağda aranıyor…", "Searching the network…").into(),
            State::Waiting { name, .. } => tf("{}: Mac'te onay bekleniyor…", "{}: waiting for approval on the Mac…", &[name]),
            State::Confirm { name, .. } => tf("{}: doğrulama kodunu onaylayın", "{}: confirm the verification code", &[name]),
            State::Connecting(name) => tf("{}: bağlanılıyor…", "{}: connecting…", &[name]),
            State::Connected(name) => tf("Bağlı: {}", "Connected: {}", &[name]),
            State::Failed(why) => why.clone(),
        }
    }
}

#[derive(Clone, Debug)]
struct Peer {
    ip: Ipv4Addr,
    port: u16,
    name: String,
}

struct Inner {
    state: State,
    /// Her deneme bir numara alır; vazgeçilen eski denemenin sonucu yok sayılır. Durumla aynı kilit
    /// altında: kontrol ile yazım arasına vazgeçme giremez.
    attempt: u32,
    /// Açık oturuma giden mesajlar.
    tx: Option<Sender<Vec<u8>>>,
    /// Açık oturumun soketi (vazgeçince hemen kapatmak için).
    socket: Option<TcpStream>,
    /// Mac ekranının görüntü boyutu.
    screen: Option<(u16, u16)>,
    /// Kopma kullanıcıdan değil ağdan: yeniden bağlanılabilir.
    dropped: bool,
    /// İlk eşleşmede Windows kullanıcısının doğrulama kodu kararı (beklerken de verilebilir).
    decision: Option<bool>,
}

struct Shared {
    inner: Mutex<Inner>,
    player: Mutex<Option<Player>>,
    /// Yazıcı kuyruğundaki dosya verisi (bayt): gönderen bunu aşınca bekler. Oturum başına yenidir;
    /// yazıcı biterken sıfırlanır (bekleyen gönderici uyanır, kapanmış kanalı görüp durur).
    queued: Mutex<Arc<AtomicUsize>>,
    /// Mac'e gönderilen toplu işler: beklenen ve tamamlanan dosya sayısı.
    batches: Mutex<HashMap<u32, Batch>>,
    /// Mac'ten gelen (sürüklenen) dosyalar.
    incoming: Mutex<Option<DragIn>>,
    /// Mac'e "dosya sürükleniyor mu?" soruldu; Mac'in listesi yalnız o zaman kabul edilir.
    drag_asked: AtomicBool,
    /// Mac imlecinin şekli (görüntü pikseli ölçeğinde); yoksa olağan ok.
    cursor: Mutex<Option<CursorImage>>,
    /// Mac'te bir uygulama fareyi kilitledi (göreli hareket istenir).
    pointer_lock: AtomicBool,
    /// Kilit kalkınca Mac imlecinin bulunduğu yer (0..65535).
    lock_exit: Mutex<Option<(u16, u16)>>,
    /// Mac'ten gelen, panoya yazılmayı bekleyen içerik [tür][veri].
    clip_in: Mutex<Option<(u8, Vec<u8>)>>,
    /// Aynı anda tek pano gönderilir.
    clip_lock: Mutex<()>,
    /// Ek Mac ekranlarının oynatıcıları ve görüntü boyutları (Windows'taki sıra numarasıyla).
    screen_players: Mutex<HashMap<u8, Player>>,
    screen_sizes: Mutex<HashMap<u8, (u16, u16)>>,
    /// Aynı ekran kipi: ana görüntü ek pencerelere de gider.
    mirror: AtomicBool,
    /// Ana görüntü HEVC ile geliyor (büyük ve hızlı görüntü); değilse H.264.
    hevc: AtomicBool,
    /// Kodek değişti: oynatıcılar beklemeden yeniden kurulsun.
    codec_changed: AtomicBool,
    /// Mac'e bildirilen düzen iletisi (yeniden bağlanınca yinelenir), duraklatılan ek ekranlar ve
    /// farenin bulunduğu ek ekran.
    layout: Mutex<Vec<u8>>,
    screen_paused: Mutex<HashMap<u8, bool>>,
    screen_target: AtomicU32,
    /// Mac'teki Ayna'nın sürümü (0: bildirmedi, yani eski).
    agent_build: AtomicU32,
    /// Mac'in açamadığı ek ekranlar → o an Mac'teki etkin ekran sayısı.
    screen_failed: Mutex<HashMap<u8, u8>>,
    /// Farenin ve klavyenin bulunduğu pencere (`TARGET_*`, Mac'e en son bildirilen).
    target_mouse: AtomicU8,
    target_keyboard: AtomicU8,
    note: Mutex<Option<String>>,
    /// Ses, kayıt, durum, uygulamalar…
    extra: Arc<Extra>,
    in_use: AtomicBool,
    more: more::More,
    /// Karşı taraf (oturum boyunca değişmez).
    kind: Kind,
    /// Yalnız `Kind::Pc`: karşıdaki ekranın durumu (`pchost::Screen`), bekleyen ipucu (0 yok) ve bu denemede kayıtlı
    /// eşleşme anahtarı var mı.
    pc_screen: AtomicU8,
    /// Windows bilgisayarın izlenen monitörü ve monitör sayısı.
    pc_monitors: Mutex<(u8, u8)>,
    pc_notice: AtomicU8,
    /// Öbür bilgisayarda yalnız izlenen monitör mü açık (0/1); bildirmediyse 255.
    pc_only: AtomicU8,
    pc_known: AtomicBool,
    /// Yalnız `Kind::Pc`: ses, pano, dosyalar.
    pc: pc::Pc,
}

/// Mac'e gönderilen toplu iş: beklenen, Mac'in bitirdiği ve yarıda okunamayan dosya sayısı.
#[derive(Default)]
struct Batch {
    expected: usize,
    done: usize,
    broken: usize,
    /// Mac'in yazamadıkları (klasör izni, dolu disk).
    refused: usize,
    /// Yapıştırma için: bittiğinde "kopyalandı" bildirilmez.
    quiet: bool,
}

/// Oturum hatası. `retry`: ağdan kaynaklanabilir, eşleşilmiş Mac'e kendiliğinden yeniden denenir;
/// ret ve kimlik hataları denenmez.
struct Fail {
    why: String,
    retry: bool,
}

impl From<String> for Fail {
    fn from(why: String) -> Fail {
        Fail { why, retry: true }
    }
}

impl From<&str> for Fail {
    fn from(why: &str) -> Fail {
        Fail { why: why.into(), retry: true }
    }
}

fn refused(why: &str) -> Fail {
    Fail { why: why.into(), retry: false }
}

/// Mac'ten sürüklenip alınan dosyalar.
struct DragIn {
    purpose: Purpose,
    /// Dosyalar istendi (aynı liste iki kez istenip karışmasın).
    requested: bool,
    dir: PathBuf,
    /// Doğrulanmış göreli yollar (`dir` altında kalır).
    names: Vec<PathBuf>,
    /// Mac'in bildirdiği boyut: fazlası yazılmaz.
    left: Vec<u64>,
    files: Vec<Option<std::fs::File>>,
    /// Sıra başına: bitti mi (bitiş iletisi yinelenirse bir kez sayılır).
    finished: Vec<bool>,
    done: usize,
    /// Eksik gelen ya da diske yazılamayan dosya sayısı.
    failed: usize,
}

/// Mac imlecinin resmi.
#[derive(Clone)]
pub struct CursorImage {
    pub hot: (u16, u16),
    pub width: usize,
    pub height: usize,
    /// Önceden çarpılmış BGRA, üst satır önce.
    pub bgra: Vec<u8>,
}

/// Dosya numaraları tüm toplu işlerde tektir (Mac dosyaları numarayla ayırır; üst üste iki
/// bırakma karışmasın).
static NEXT_FILE_ID: AtomicU32 = AtomicU32::new(0);
/// Mac'ten sürüklenen her parti kendi geçici klasörüne.
static NEXT_DRAG_DIR: AtomicU32 = AtomicU32::new(0);

impl Shared {
    /// Kapanan pencere artık fare ve klavyenin hedefi değil.
    fn reset_target(&self, which: u8) {
        for t in [&self.target_mouse, &self.target_keyboard] {
            let _ = t.compare_exchange(which, TARGET_MAC, Ordering::SeqCst, Ordering::SeqCst);
        }
    }

    fn publish(&self, attempt: u32, f: impl FnOnce(&mut Inner)) -> bool {
        let mut inner = self.inner.lock().unwrap();
        if inner.attempt != attempt {
            return false;
        }
        f(&mut inner);
        true
    }

    fn alive(&self, attempt: u32) -> bool {
        self.inner.lock().unwrap().attempt == attempt
    }
}

pub struct Mac {
    notify: HWND,
    shared: Arc<Shared>,
}

impl Mac {
    pub fn new(notify: HWND) -> Mac {
        // Önceki çalıştırmalarda Mac'ten sürüklenenlerin geçici kopyaları.
        std::thread::spawn(|| clean_old_drags(&drag_root(), Path::new("")));
        Mac::with_kind(notify, Kind::Mac)
    }

    /// Başka bir Windows'a (Ayna'nın "Bu bilgisayarı paylaş" sunucusu) bağlantı.
    pub fn new_pc(notify: HWND) -> Mac {
        Mac::with_kind(notify, Kind::Pc)
    }

    fn with_kind(notify: HWND, kind: Kind) -> Mac {
        Mac {
            notify,
            shared: Arc::new(Shared {
                inner: Mutex::new(Inner {
                    state: State::Idle,
                    attempt: 0,
                    tx: None,
                    socket: None,
                    screen: None,
                    dropped: false,
                    decision: None,
                }),
                player: Mutex::new(None),
                queued: Mutex::new(Arc::new(AtomicUsize::new(0))),
                batches: Mutex::new(HashMap::new()),
                incoming: Mutex::new(None),
                drag_asked: AtomicBool::new(false),
                cursor: Mutex::new(None),
                pointer_lock: AtomicBool::new(false),
                lock_exit: Mutex::new(None),
                clip_in: Mutex::new(None),
                clip_lock: Mutex::new(()),
                screen_players: Mutex::new(HashMap::new()),
                screen_sizes: Mutex::new(HashMap::new()),
                mirror: AtomicBool::new(false),
                hevc: AtomicBool::new(false),
                codec_changed: AtomicBool::new(false),
                layout: Mutex::new(vec![MSG_LAYOUT, 0]),
                screen_paused: Mutex::new(HashMap::new()),
                screen_target: AtomicU32::new(0),
                agent_build: AtomicU32::new(0),
                screen_failed: Mutex::new(HashMap::new()),
                target_mouse: AtomicU8::new(TARGET_MAC),
                target_keyboard: AtomicU8::new(TARGET_MAC),
                note: Mutex::new(None),
                extra: Arc::new(Extra::new()),
                in_use: AtomicBool::new(false),
                more: Default::default(),
                kind,
                pc_screen: AtomicU8::new(0),
                pc_monitors: Mutex::new((0, 1)),
                pc_notice: AtomicU8::new(0),
                pc_only: AtomicU8::new(u8::MAX),
                pc_known: AtomicBool::new(false),
                pc: Default::default(),
            }),
        }
    }

    // --- Ek özellikler

    pub fn extra(&self) -> &Arc<Extra> {
        &self.shared.extra
    }

    /// Özellik ayarları değişti: Mac'e bildirilir, ses ve mikrofon açılır/kapanır.
    pub fn apply_features(&self) {
        apply_features(&self.shared);
    }

    /// Mac şu an kullanılıyor mu (bir penceresi açık, kayıt ya da aktarım var). Yalnız o zaman uyanık
    /// tutulur: arka plandaki bağlantı Mac'in uyumasını engellemez.
    pub fn set_in_use(&self, on: bool) {
        if self.shared.in_use.swap(on, Ordering::SeqCst) != on {
            apply_features(&self.shared);
        }
    }

    pub fn power(&self, what: macextra::Power) {
        self.send(vec![macextra::MSG_POWER, what as u8]);
    }

    pub fn request_apps(&self) {
        if self.connected() && self.shared.extra.may_ask_apps() {
            self.send(vec![macextra::MSG_APP, 0]);
        }
    }

    /// Mac'te uygulama (`url` false: yol) ya da web adresi açar.
    pub fn open_on_mac(&self, target: &str, url: bool) {
        let mut m = vec![macextra::MSG_APP, 1 + u8::from(url)];
        m.extend_from_slice(target.as_bytes());
        self.send(m);
    }

    pub fn screenshot(&self) {
        self.shared.extra.ask_shot();
        self.send(vec![macextra::MSG_SHOT_ASK]);
    }

    /// Ekran kaydını başlatır ya da bitirir; başladıysa true.
    pub fn toggle_recording(&self) -> bool {
        if self.shared.extra.recording().is_some() {
            self.shared.extra.stop_recording(self.notify.0 as isize);
            return false;
        }
        let Some(size) = self.screen().filter(|_| self.connected()) else { return false };
        self.shared.extra.start_recording(size);
        self.send(vec![MSG_KEYFRAME]);
        true
    }

    /// Dosya alışverişi sürüyor mu.
    pub fn transferring(&self) -> bool {
        self.connected() && (!self.shared.batches.lock().unwrap().is_empty() || self.shared.incoming.lock().unwrap().is_some())
    }

    /// Hata verip duran ya da akışın kodeğine uymayan görüntü hatları bırakılır (pencereler yenisini kurar);
    /// varsa true.
    pub fn drop_failed_players(&self) -> bool {
        let hevc_worked = crate::gst::hevc_available();
        let (want, want_screen) = (self.main_hevc(), self.screen_hevc());
        let main = self.shared.player.lock().unwrap().as_ref().is_some_and(|p| p.failed() || p.is_hevc() != want);
        let app = self.shared.more.app_player.lock().unwrap().as_ref().is_some_and(|p| p.failed());
        let screens: Vec<u8> =
            self.shared.screen_players.lock().unwrap().iter().filter(|(_, p)| p.failed() || p.is_hevc() != want_screen).map(|(i, _)| *i).collect();
        if main {
            self.set_player(None);
        }
        if app {
            self.set_app_player(None);
        }
        for &i in &screens {
            self.set_screen_player(i, None);
        }
        let any = main || app || !screens.is_empty();
        if any {
            util::log("Görüntü hattı yeniden kuruluyor (hata ya da kodek değişimi).");
        }
        // HEVC hattı çalışırken hata veriyor: Mac'e artık çözülemediği bildirilir, görüntü H.264'e döner.
        if hevc_worked && !crate::gst::hevc_available() {
            util::log("HEVC çözücü hata veriyor; görüntü H.264'e alınıyor.");
            self.apply_quality();
        }
        any
    }

    /// Dosya ve klasörleri Mac'e gönderir; (x, y) Mac penceresinde bırakılan nokta (0..65535).
    /// Mac, o noktadaki Finder klasörüne (yoksa Masaüstü'ne) kaydeder. Bağlı değilse false.
    pub fn send_files(&self, paths: Vec<PathBuf>, x: u16, y: u16) -> bool {
        let Some(tx) = self.shared.inner.lock().unwrap().tx.clone() else { return false };
        let queued = self.shared.queued.lock().unwrap().clone();
        let (shared, notify) = (self.shared.clone(), self.notify.0 as isize);
        if shared.kind == Kind::Pc {
            std::thread::spawn(move || pc::send_files(shared, tx, queued, notify, paths, x, y));
            return true;
        }
        std::thread::spawn(move || {
            let mut files = list_files(&paths);
            if files.len() > MAX_ITEMS {
                *shared.note.lock().unwrap() =
                    Some(tf("En çok {} dosya kopyalanır; kalanlar gönderilmedi.", "At most {} files are copied; the rest were not sent.", &[&MAX_ITEMS]));
                post_files(notify, FILES_NOTE);
            }
            files.truncate(MAX_ITEMS);
            if files.is_empty() {
                *shared.note.lock().unwrap() = Some(i18n::t("Gönderilecek dosya yok.", "There are no files to send.").into());
                post_files(notify, FILES_NOTE);
                return;
            }
            let batch = crypto::random::<4>().map_or(1, u32::from_be_bytes);
            shared.batches.lock().unwrap().insert(batch, Batch { expected: files.len(), ..Default::default() });
            for (path, rel) in files {
                let id = NEXT_FILE_ID.fetch_add(1, Ordering::SeqCst);
                match send_file(&tx, &queued, batch, id, &path, &rel, x, y, &|| true) {
                    Sent::Done => {}
                    Sent::Skipped => {
                        let mut batches = shared.batches.lock().unwrap();
                        if let Some(entry) = batches.get_mut(&batch) {
                            entry.expected -= 1;
                        }
                        finish_batch(&shared, &mut batches, batch, None, notify);
                    }
                    Sent::Broken => {
                        // Mac eksik gelen dosyayı yerine koymaz ama "bitti" sayar.
                        if let Some(entry) = shared.batches.lock().unwrap().get_mut(&batch) {
                            entry.broken += 1;
                        }
                        if tx.send(put_end(id)).is_err() {
                            break;
                        }
                    }
                    Sent::Closed => break,
                }
            }
        });
        true
    }

    /// Mac'te dosya sürükleniyor mu? Yanıt `WM_APP_FILES` ile gelir.
    pub fn query_drag(&self) {
        // Süren indirme bölünmesin.
        if self.incoming_purpose() == Some(Purpose::Download) {
            post_files(self.notify.0 as isize, FILES_NONE);
            return;
        }
        self.shared.drag_asked.store(true, Ordering::SeqCst);
        self.send(vec![MSG_DRAG_QUERY]);
    }

    /// Sürükleme dışarı çıkmadan bitti: gecikmiş yanıt artık dosya getirmesin.
    pub fn forget_drag(&self) {
        self.shared.drag_asked.store(false, Ordering::SeqCst);
    }

    /// Windows'tan sürüklenen dosya Mac penceresinin üstünde: Mac'te simgesi ve adı gösterilir.
    pub fn drag_hover(&self, x: u16, y: u16, count: usize, folder: bool, name: &str) {
        let name = &name.as_bytes()[..name.len().min(1024)];
        let mut m = vec![MSG_HOVER];
        m.extend_from_slice(&x.to_be_bytes());
        m.extend_from_slice(&y.to_be_bytes());
        m.extend_from_slice(&(count.min(u16::MAX as usize) as u16).to_be_bytes());
        m.push(u8::from(folder));
        m.extend_from_slice(&(name.len() as u16).to_be_bytes());
        m.extend_from_slice(name);
        self.send(m);
    }

    pub fn drag_hover_end(&self) {
        self.send(vec![MSG_HOVER_END]);
    }

    pub fn take_lock_exit(&self) -> Option<(u16, u16)> {
        self.shared.lock_exit.lock().ok()?.take()
    }

    /// Görüntünün kodeği değişti mi (bir kez true): eski oynatıcılar hemen bırakılmalı.
    pub fn take_codec_changed(&self) -> bool {
        self.shared.codec_changed.swap(false, Ordering::SeqCst)
    }

    /// Ana pencerenin oynatıcısı hangi kodekle kurulmalı.
    pub fn main_hevc(&self) -> bool {
        self.shared.hevc.load(Ordering::SeqCst)
    }

    /// Ek pencerenin oynatıcısı: "aynı ekran" kipinde ana görüntüyü gösterir, yoksa kendi H.264 akışını.
    pub fn screen_hevc(&self) -> bool {
        self.shared.mirror.load(Ordering::SeqCst) && self.main_hevc()
    }

    pub fn pointer_lock(&self) -> bool {
        self.shared.pointer_lock.load(Ordering::SeqCst)
    }

    /// Göreli fare hareketi (fare kilitliyken; ham fare verisi).
    pub fn rel_move(&self, dx: i32, dy: i32) {
        let clamp = |v: i32| (v.clamp(i16::MIN as i32, i16::MAX as i32) as i16).to_be_bytes();
        let mut m = vec![MSG_REL_MOVE];
        m.extend_from_slice(&clamp(dx));
        m.extend_from_slice(&clamp(dy));
        self.send(m);
    }

    pub fn cursor(&self) -> Option<CursorImage> {
        self.shared.cursor.lock().unwrap().clone()
    }

    /// Mac'ten alınmakta olan öğeler için önizleme: ilk en üst öğenin adı, klasör mü, öğe sayısı.
    pub fn dragged_preview(&self) -> Option<(String, bool, usize)> {
        let guard = self.shared.incoming.lock().unwrap();
        let d = guard.as_ref()?;
        let mut tops: Vec<&std::ffi::OsStr> = Vec::new();
        let mut first_is_dir = false;
        for n in &d.names {
            let mut parts = n.iter();
            let Some(top) = parts.next() else { continue };
            if tops.is_empty() {
                first_is_dir = parts.next().is_some();
            }
            if !tops.contains(&top) {
                tops.push(top);
            }
        }
        let first = tops.first()?.to_string_lossy().to_string();
        Some((first, first_is_dir, tops.len()))
    }

    /// Bildirilen sürüklenen dosyaları ister.
    pub fn request_dragged(&self) {
        let count = match self.shared.incoming.lock().unwrap().as_mut() {
            Some(d) if !d.requested => {
                d.requested = true;
                d.names.len()
            }
            _ => return,
        };
        for i in 0..count as u32 {
            let mut m = vec![MSG_GET];
            m.extend_from_slice(&i.to_be_bytes());
            self.send(m);
        }
    }

    pub fn dragged_count(&self) -> usize {
        self.shared.incoming.lock().unwrap().as_ref().map_or(0, |d| d.names.len())
    }

    /// Alınmış sürüklenen dosyalar: en üst düzey öğeler (dosya ya da klasör), hepsi aynı klasörde.
    pub fn take_dragged(&self) -> Vec<PathBuf> {
        let Some(d) = self.shared.incoming.lock().unwrap().take() else { return Vec::new() };
        let mut top: Vec<PathBuf> = Vec::new();
        for n in &d.names {
            if let Some(first) = n.components().next() {
                let p = d.dir.join(first);
                if p.parent() == Some(d.dir.as_path()) && !top.contains(&p) && p.exists() {
                    top.push(p);
                }
            }
        }
        top
    }

    /// Kullanılan pencereyi Mac'e bildirir (değiştiyse): fare imlecin üstünde olduğu, klavye etkin
    /// olan pencereyi izler (`TARGET_*`).
    pub fn set_target(&self, mouse: Option<u8>, keyboard: Option<u8>) {
        if !self.shared.more.app_open() {
            return;
        }
        let s = &self.shared;
        let m = mouse.unwrap_or_else(|| s.target_mouse.load(Ordering::SeqCst));
        let k = keyboard.unwrap_or_else(|| s.target_keyboard.load(Ordering::SeqCst));
        let moved = s.target_mouse.swap(m, Ordering::SeqCst) != m;
        let switched = s.target_keyboard.swap(k, Ordering::SeqCst) != k;
        if moved || switched {
            self.send(vec![MSG_TARGET, m, k]);
        }
    }

    /// Windows'ta kopyalanan içerik Mac'e. Ayrı iş parçacığında ve kuyruk sınırıyla: büyük bir resim
    /// fare ve klavyeyi bekletmesin. Bir pano bitmeden sonraki başlamaz (parçalar karışmasın).
    pub fn send_clipboard(&self, kind: u8, data: Vec<u8>) {
        let Some(tx) = self.shared.inner.lock().unwrap().tx.clone() else { return };
        let queued = self.shared.queued.lock().unwrap().clone();
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let _turn = shared.clip_lock.lock().unwrap();
            let parts: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(CLIP_CHUNK).collect() };
            let last = parts.len() - 1;
            for (i, part) in parts.into_iter().enumerate() {
                while queued.load(Ordering::SeqCst) > CLIP_QUEUE_LIMIT {
                    std::thread::sleep(Duration::from_millis(2));
                }
                let flags = u8::from(i == 0) | (u8::from(i == last) << 1);
                let mut m = Vec::with_capacity(3 + part.len());
                m.extend_from_slice(&[MSG_CLIP_OUT, kind, flags]);
                m.extend_from_slice(part);
                queued.fetch_add(m.len(), Ordering::SeqCst);
                if tx.send(m).is_err() {
                    return;
                }
            }
        });
    }

    // --- Ek ekranlar

    /// Aynı ekran kipi: ana görüntü ek pencerelerde de gösterilir.
    pub fn set_mirror(&self, on: bool) {
        self.shared.mirror.store(on, Ordering::SeqCst);
        // Ek pencerelerin göstereceği akış (ve kodeği) değişti.
        self.shared.codec_changed.store(true, Ordering::SeqCst);
    }

    /// Ayrı ekranlar kipinde Mac'te açılacak ek ekranlar (boşsa hepsi kapanır).
    pub fn set_layout(&self, primary: (u16, u16), screens: &[(u8, u16, u16, i16, i16)]) {
        let mut m = vec![MSG_LAYOUT, screens.len() as u8];
        if !screens.is_empty() {
            m.extend_from_slice(&primary.0.to_be_bytes());
            m.extend_from_slice(&primary.1.to_be_bytes());
        }
        for &(index, w, h, x, y) in screens {
            m.push(index);
            m.extend_from_slice(&w.to_be_bytes());
            m.extend_from_slice(&h.to_be_bytes());
            m.extend_from_slice(&x.to_be_bytes());
            m.extend_from_slice(&y.to_be_bytes());
        }
        let mut layout = self.shared.layout.lock().unwrap();
        if *layout == m {
            return;
        }
        *layout = m.clone();
        drop(layout);
        util::log(&format!("Mac ek ekran düzeni: {screens:?}"));
        self.shared.screen_failed.lock().unwrap().clear();
        self.shared.screen_sizes.lock().unwrap().retain(|i, _| screens.iter().any(|s| s.0 == *i));
        self.shared.screen_paused.lock().unwrap().retain(|i, _| screens.iter().any(|s| s.0 == *i));
        self.send(m);
    }

    /// Mac'teki Ayna'nın sürümü (0: bilinmiyor, eski bir sürüm).
    pub fn agent_build(&self) -> u32 {
        self.shared.agent_build.load(Ordering::SeqCst)
    }

    /// Mac bu ek ekranı açamadıysa Mac'teki etkin ekran sayısı.
    pub fn screen_failed(&self, index: u8) -> Option<u8> {
        self.shared.screen_failed.lock().unwrap().get(&index).copied()
    }

    pub fn screen_size(&self, index: u8) -> Option<(u16, u16)> {
        self.shared.screen_sizes.lock().unwrap().get(&index).copied()
    }

    pub fn has_screen_player(&self, index: u8) -> bool {
        self.shared.screen_players.lock().unwrap().contains_key(&index)
    }

    /// Ek ekran penceresinin oynatıcısı; yenisi kurulunca anahtar kare istenir.
    pub fn set_screen_player(&self, index: u8, player: Option<Player>) {
        let fresh = player.is_some();
        let old = match player {
            Some(p) => self.shared.screen_players.lock().unwrap().insert(index, p),
            None => self.shared.screen_players.lock().unwrap().remove(&index),
        };
        // Eski hat kilit dışında ve ayrı iş parçacığında kapatılır.
        if let Some(old) = old {
            std::thread::spawn(move || drop(old));
        }
        if fresh {
            if self.shared.mirror.load(Ordering::SeqCst) {
                self.send(vec![MSG_KEYFRAME]);
            } else {
                self.send(vec![MSG_SCREEN_KEYFRAME, index]);
            }
        }
    }

    /// Ek ekran penceresi gizlendi ya da açıldı (Mac o ekranın görüntüsünü durdurur/sürdürür).
    pub fn set_screen_paused(&self, index: u8, paused: bool) {
        self.shared.screen_paused.lock().unwrap().insert(index, paused);
        self.send(vec![MSG_SCREEN_PAUSE, index, u8::from(paused)]);
    }

    /// Fare bu ek ekranda (0: ana ekran); değiştiyse Mac'e bildirilir.
    pub fn set_screen_target(&self, index: u8) {
        if self.shared.screen_target.swap(index as u32, Ordering::SeqCst) != index as u32 {
            self.send(vec![MSG_SCREEN_TARGET, index]);
        }
    }

    /// Ayarlardaki görüntü kalitesi değişti (sıradakine geçer).
    pub fn cycle_quality(&self) {
        self.set_quality((quality() + 1) % 3);
    }

    pub fn set_quality(&self, q: u8) {
        util::write_setting(QUALITY_SETTING, u32::from(q));
        self.apply_quality();
    }

    /// Görüntü kalitesi ya da 120 FPS ayarı değişti.
    pub fn apply_quality(&self) {
        self.send(vec![MSG_QUALITY, more::effective_quality(), more::decoders()]);
    }

    /// Ayarlarda pano paylaşımı açıldı ya da kapandı.
    pub fn set_clipboard_enabled(&self, on: bool) {
        self.send(vec![MSG_CLIP_ENABLE, u8::from(on)]);
    }

    /// Mac'te kopyalanan, panoya yazılmayı bekleyen içerik.
    pub fn take_clipboard(&self) -> Option<(u8, Vec<u8>)> {
        self.shared.clip_in.lock().unwrap().take()
    }

    pub fn take_note(&self) -> Option<String> {
        self.shared.note.lock().unwrap().take()
    }

    /// Windows bilgisayarın ekran durumu: kilitliyken görüntü gelmez, bağlantı sürer.
    pub fn pc_screen(&self) -> crate::pchost::Screen {
        crate::pchost::Screen::from_code(self.shared.pc_screen.load(Ordering::SeqCst))
    }

    /// Windows bilgisayarda izlenen monitör (0'dan) ve monitör sayısı.
    pub fn pc_monitors(&self) -> (u8, u8) {
        *self.shared.pc_monitors.lock().unwrap()
    }

    /// Sıradaki monitöre geçer; tek monitör varsa `None`.
    pub fn pc_next_monitor(&self) -> Option<(u8, u8)> {
        let (on, count) = self.pc_monitors();
        if count < 2 {
            return None;
        }
        let next = (on + 1) % count;
        self.send(vec![crate::pcshare::MSG_PC_MONITOR, next]);
        // Yanıt beklenmeden: art arda basılınca ilerlesin (sunucu gerçekte izlenene göre düzeltir).
        *self.shared.pc_monitors.lock().unwrap() = (next, count);
        Some((next, count))
    }

    /// Windows bilgisayarda yalnız izlenen monitör mü açık; değiştirilemiyorsa (tek monitör ya da eski sürüm) `None`.
    pub fn pc_only(&self) -> Option<bool> {
        match self.shared.pc_only.load(Ordering::SeqCst) {
            0 => (self.pc_monitors().1 > 1).then_some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Öteki monitörleri devre dışı bıraktırır ya da geri getirtir; sonucu öbür bilgisayar bildirir.
    pub fn pc_toggle_only(&self) {
        if let Some(on) = self.pc_only() {
            self.send(vec![crate::pcshare::MSG_PC_ONLY, u8::from(!on)]);
        }
    }

    /// Windows bilgisayardan gelen, gösterilmemiş ipucu (`pchost::NOTICE_*`).
    pub fn take_pc_notice(&self) -> Option<u8> {
        Some(self.shared.pc_notice.swap(0, Ordering::SeqCst)).filter(|&n| n != 0)
    }

    /// Bu Windows bilgisayarla önceden eşleşildi: onay beklenirken kod karşılaştırması gerekmez.
    pub fn pc_known(&self) -> bool {
        self.shared.pc_known.load(Ordering::SeqCst)
    }

    pub fn state(&self) -> State {
        self.shared.inner.lock().unwrap().state.clone()
    }

    pub fn connected(&self) -> bool {
        matches!(self.state(), State::Connected(_))
    }

    /// Bağlantı ağ yüzünden koptu (kullanıcı kesmedi): yeniden denenebilir.
    pub fn dropped(&self) -> bool {
        self.shared.inner.lock().unwrap().dropped
    }

    pub fn screen(&self) -> Option<(u16, u16)> {
        self.shared.inner.lock().unwrap().screen
    }

    pub fn fail(&self, why: &str) {
        self.shared.inner.lock().unwrap().state = State::Failed(why.into());
    }

    /// Görüntünün çizileceği oynatıcı (pencere açılınca kurulur, kapanınca bırakılır).
    pub fn set_player(&self, player: Option<Player>) {
        let fresh = player.is_some();
        let old = std::mem::replace(&mut *self.shared.player.lock().unwrap(), player);
        // Eski hat kilit dışında ve ayrı iş parçacığında kapatılır (kapanırken ağ ve arayüz beklemesin).
        if let Some(old) = old {
            std::thread::spawn(move || drop(old));
        }
        if fresh {
            self.send(vec![MSG_KEYFRAME]);
        }
    }

    /// İlk eşleşmede: iki ekrandaki doğrulama kodu aynı mı?
    pub fn confirm(&self, same: bool) {
        self.shared.inner.lock().unwrap().decision = Some(same);
    }

    pub fn has_player(&self) -> bool {
        self.shared.player.lock().unwrap().is_some()
    }

    pub fn connect(&mut self, code: &str) {
        self.disconnect();
        let attempt = {
            let mut inner = self.shared.inner.lock().unwrap();
            inner.attempt = inner.attempt.wrapping_add(1);
            inner.state = State::Searching;
            inner.decision = None;
            inner.attempt
        };
        // Mac kodu açılışta kendiliğinden bağlanmak için saklanır; Windows bilgisayarların kodu kendi listesinde.
        if self.shared.kind == Kind::Mac {
            let _ = util::write_text_setting(CODE_SETTING, code);
        }
        let (shared, notify, code) = (self.shared.clone(), self.notify.0 as isize, code.to_string());
        std::thread::spawn(move || {
            util::log(&format!("Mac aranıyor, yerel adresler: {:?}", local_ipv4()));
            let result = session(&code, &shared, attempt, notify);
            // Oturum bitti: Mac'teki fare kilidi de biter (imleç Windows'ta hapis kalmasın).
            if shared.pointer_lock.swap(false, Ordering::SeqCst) {
                post_lock(notify);
            }
            let mut opened = false;
            let applied = shared.publish(attempt, |inner| {
                opened = inner.tx.take().is_some();
                if let Some(s) = inner.socket.take() {
                    let _ = s.shutdown(Shutdown::Both);
                }
                match &result {
                    // Mac'te bağlantı kesildi: kendiliğinden yeniden bağlanılmaz.
                    Ok(true) => {
                        inner.dropped = false;
                        inner.state = State::Failed(match shared.kind {
                            Kind::Mac => i18n::t("Mac'te bağlantı kesildi.", "Disconnected on the Mac.").into(),
                            Kind::Pc => i18n::t("Öbür bilgisayarda bağlantı kesildi.", "Disconnected on the other computer.").into(),
                        });
                    }
                    Ok(false) => {
                        // Bağlantı koptu (ağ, uyku).
                        util::log("Mac bağlantısı koptu.");
                        inner.dropped = true;
                        inner.state = State::Failed(match shared.kind {
                            Kind::Mac => i18n::t("Mac bağlantısı koptu; yeniden bağlanılıyor…", "Connection to the Mac was lost; reconnecting…").into(),
                            Kind::Pc => i18n::t("Bağlantı koptu; yeniden bağlanılıyor…", "Connection lost; reconnecting…").into(),
                        });
                    }
                    Err(fail) => {
                        util::log(&format!("Mac bağlantısı başarısız: {}", fail.why));
                        // Mac uykuda/ağ geçici olarak yoksa eşleşilmiş Mac'e yeniden denenir.
                        inner.dropped = fail.retry && Mac::paired_as(shared.kind, &code);
                        inner.state = State::Failed(fail.why.clone());
                    }
                }
            });
            if opened {
                session_ended(&shared, notify);
            } else if shared.kind == Kind::Mac {
                // Tam açılırken vazgeçilmiş olabilir: oturum yokken mikrofon ve ses açık kalmasın.
                apply_features(&shared);
            }
            if applied {
                post(notify);
            }
        });
    }

    /// Süren denemeden vazgeçer ya da açık oturumu kapatır.
    pub fn disconnect(&mut self) {
        let (tx, socket) = {
            let mut inner = self.shared.inner.lock().unwrap();
            inner.attempt = inner.attempt.wrapping_add(1);
            inner.state = State::Idle;
            inner.dropped = false;
            inner.screen = None;
            (inner.tx.take(), inner.socket.take())
        };
        if let Some(tx) = tx {
            let _ = tx.send(vec![MSG_LEAVE]);
            util::log("Mac oturumu bu bilgisayardan kapatıldı.");
            session_ended(&self.shared, self.notify.0 as isize);
        }
        if let Some(s) = socket {
            // Yazıcı LEAVE'i gönderebilsin diye kısa bir an tanınır, sonra soket kapanır.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                let _ = s.shutdown(Shutdown::Both);
            });
        }
    }

    /// Açık oturuma mesaj (fare, klavye…). Oturum yoksa yok sayılır.
    pub fn send(&self, msg: Vec<u8>) {
        if let Some(tx) = &self.shared.inner.lock().unwrap().tx {
            let _ = tx.send(msg);
        }
    }

    /// Pencere gizlenince görüntü durur (bağlantı açık kalır); açılınca anahtar kareyle sürer.
    pub fn pause(&self, paused: bool) {
        self.send(vec![MSG_PAUSE, u8::from(paused)]);
        if !paused {
            self.send(vec![MSG_KEYFRAME]);
        }
    }

    /// Bu kodla daha önce eşleşildi mi (açılışta kendiliğinden bağlanmak için).
    pub fn paired(code: &str) -> bool {
        Mac::paired_as(Kind::Mac, code)
    }

    pub fn paired_as(kind: Kind, code: &str) -> bool {
        mac_key(kind, code).is_some()
    }

    /// Eşleşmeyi bu bilgisayardan siler (karşı tarafta da güven kaldırılmalı).
    pub fn forget_as(kind: Kind, code: &str) {
        store::delete(&key_setting(kind, code));
        store::delete(&address_setting(kind, code));
    }
}

fn post(notify: isize) {
    unsafe {
        let _ = PostMessageW(HWND(notify as _), WM_APP_MAC, WPARAM(0), LPARAM(0));
    }
}

// ---------------------------------------------------------------------------------------------
// Bulma

enum Found {
    Signed(Peer),
    /// Son bilinen adres doğrudan bağlantıyı kabul etti (kimlik el sıkışmada doğrulanır).
    Direct(Peer, TcpStream),
    FirstTime(Peer),
    /// Eşleşilmiş Mac'ten yalnız imzasız (ya da yanlış imzalı) yanıt geldi.
    UnsignedOnly(Peer),
    Nothing,
}

/// Yerel ağa (her ağ bağdaştırıcısından ayrı) kodu yayınlar. Bu Mac'le daha önce eşleşildiyse yanıt
/// anahtarla imzalı olmalıdır (bağlantı noktası ve ad dahil).
fn discover(kind: Kind, code: &str) -> Result<Found, String> {
    let port = kind.port();
    let key = mac_key(kind, code);
    let nonce = hex(&crypto::random::<16>().ok_or(i18n::t("Rastgele sayı üretilemedi.", "Could not generate a random number."))?);
    let query = format!("AYNA1 FIND {code} {} {nonce}", device_id()?);
    let mut sockets = Vec::new();
    for ip in local_ipv4() {
        if let Ok(s) = UdpSocket::bind(SocketAddr::new(IpAddr::V4(ip), 0)) {
            let _ = s.set_broadcast(true);
            let _ = s.set_nonblocking(true);
            sockets.push(s);
        }
    }
    if sockets.is_empty() {
        let s = UdpSocket::bind("0.0.0.0:0").map_err(|e| tf("Ağ kullanılamıyor ({}).", "Network unavailable ({}).", &[&e]))?;
        let _ = s.set_broadcast(true);
        let _ = s.set_nonblocking(true);
        sockets.push(s);
    }
    let last = key.as_ref().and_then(|_| last_address(kind, code));
    let mut targets = vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port)];
    if let Some(p) = &last {
        targets.push(SocketAddr::new(IpAddr::V4(p.ip), port));
    }
    let mut buf = [0u8; 512];
    let mut unsigned: Option<Peer> = None;
    for round in 0..4 {
        // Mac UDP'ye yanıt veremiyorsa (macOS "Yerel Ağ" izni sıfırlanmış) kalan turlar beklenmez.
        if round == 1 && unsigned.is_none() {
            if let Some(p) = &last {
                if let Ok(s) = TcpStream::connect_timeout(&SocketAddr::new(IpAddr::V4(p.ip), p.port), Duration::from_millis(700)) {
                    return Ok(Found::Direct(p.clone(), s));
                }
            }
        }
        for s in &sockets {
            for t in &targets {
                let _ = s.send_to(query.as_bytes(), t);
            }
        }
        let until = Instant::now() + Duration::from_millis(900);
        while Instant::now() < until {
            for s in &sockets {
                while let Ok((n, from)) = s.recv_from(&mut buf) {
                    let IpAddr::V4(ip) = from.ip() else { continue };
                    if !(ip.is_private() || ip.is_link_local()) {
                        continue;
                    }
                    let msg = String::from_utf8_lossy(&buf[..n]);
                    let Some(here) = parse_here(&msg, code, ip) else { continue };
                    let Some(k) = &key else { return Ok(Found::FirstTime(here.peer)) };
                    let signed = format!("here|{code}|{nonce}|{}|{}", here.peer.port, here.raw_name);
                    if proof_matches(k, &signed, &here.proof) {
                        return Ok(Found::Signed(here.peer));
                    }
                    util::log(&format!("Mac kodu {code} için imzasız/yanlış yanıt ({ip})."));
                    unsigned.get_or_insert(here.peer);
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    Ok(unsigned.map_or(Found::Nothing, Found::UnsignedOnly))
}

struct Here {
    peer: Peer,
    proof: String,
    raw_name: String,
}

/// `AYNA1 HERE <kod> <port> <imza|-> <ad…>`
fn parse_here(msg: &str, code: &str, ip: Ipv4Addr) -> Option<Here> {
    let mut parts = msg.trim().splitn(6, ' ');
    if parts.next()? != "AYNA1" || parts.next()? != "HERE" || parts.next()? != code {
        return None;
    }
    let port = parts.next()?.parse().ok()?;
    let proof = parts.next()?.to_string();
    let raw_name = parts.next().unwrap_or("Mac").to_string();
    let name = clean_name(&raw_name);
    let name = if name.trim().is_empty() { "Mac".into() } else { name };
    Some(Here { peer: Peer { ip, port, name }, proof, raw_name })
}

/// Ekranda gösterilen adlardan denetim, görünmez ve yön değiştiren karakterler atılır.
pub(crate) fn clean_name(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFEFF | 0x2028 | 0x2029)
        })
        .take(64)
        .collect()
}

/// Bu bilgisayarın IPv4 adresleri (bağlantı-yerel ve geri döngü hariç).
pub(crate) fn local_ipv4() -> Vec<Ipv4Addr> {
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".into());
    let mut out: Vec<Ipv4Addr> = (host.as_str(), 0)
        .to_socket_addrs()
        .map(|it| {
            it.filter_map(|a| match a.ip() {
                IpAddr::V4(v) if !v.is_loopback() && !v.is_link_local() => Some(v),
                _ => None,
            })
            .collect()
        })
        .unwrap_or_default();
    out.dedup();
    out
}

fn ask_repair(peer: &Peer, pc: bool) -> bool {
    let text = if pc {
        tf(
            "“{}” ({}) yanıt verdi ama bu bilgisayarla yapılmış eşleşmeyi kanıtlayamadı.\n\nO bilgisayarda bu bilgisayarın güvenini kaldırdıysanız ya da orada Ayna'yı yeniden kurduysanız \"Evet\" deyin; orada yeniden onay istenir.\n\nBöyle bir şey yapmadıysanız \"Hayır\" deyin: ağdaki başka bir cihaz kendini o bilgisayar gibi gösteriyor olabilir.\n\nYeniden eşleşilsin mi?",
            "\"{}\" ({}) replied but could not prove the pairing made with this computer.\n\nChoose \"Yes\" if you removed this computer's trust on that computer or reinstalled Ayna there; it will ask for approval again.\n\nIf you did not, choose \"No\": another device on the network may be posing as that computer.\n\nPair again?",
            &[&peer.name, &peer.ip],
        )
    } else {
        ask_repair_mac(peer)
    };
    let text = util::wide(&text);
    // Sahipsiz: soru bu iş parçacığında, pencereler arayüzünkinde (girdi kuyrukları birbirine bağlanmasın).
    let style = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST;
    unsafe { MessageBoxW(HWND::default(), PCWSTR(text.as_ptr()), w!("Ayna"), style) == IDYES }
}

fn ask_repair_mac(peer: &Peer) -> String {
    tf(
        "“{}” ({}) yanıt verdi ama bu bilgisayarla yapılmış eşleşmeyi kanıtlayamadı.\n\n\
         Mac'te bu bilgisayarın güvenini kaldırdıysanız ya da Ayna'yı yeniden kurduysanız \
         \"Evet\" deyin; Mac'te yeniden onay istenir.\n\n\
         Böyle bir şey yapmadıysanız \"Hayır\" deyin: ağdaki başka bir cihaz kendini bu Mac gibi \
         gösteriyor olabilir.\n\nYeniden eşleşilsin mi?",
        "\"{}\" ({}) replied but could not prove the pairing made with this computer.\n\n\
         Choose \"Yes\" if you removed this computer's trust on the Mac or reinstalled Ayna; \
         the Mac will ask for approval again.\n\n\
         If you did not, choose \"No\": another device on the network may be posing as this Mac.\n\n\
         Pair again?",
        &[&peer.name, &peer.ip],
    )
}

// ---------------------------------------------------------------------------------------------
// Oturum

/// Bulur, el sıkışır ve oturum bitene dek görüntüyü alır. `Ok(true)`: Mac oturumu kapattı;
/// `Ok(false)`: bağlantı koptu ya da vazgeçildi.
fn session(code: &str, shared: &Arc<Shared>, attempt: u32, notify: isize) -> Result<bool, Fail> {
    let kind = shared.kind;
    let pc = kind == Kind::Pc;
    let mut open = None;
    #[cfg(test)]
    let found = match tests::direct_target() {
        // Testte bulma atlanır: doğrudan 127.0.0.1'deki sunucuya.
        Some(port) => {
            let a = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
            let s = TcpStream::connect_timeout(&a, Duration::from_secs(2)).map_err(|e| e.to_string())?;
            Found::Direct(Peer { ip: Ipv4Addr::LOCALHOST, port, name: "test".into() }, s)
        }
        None => discover(kind, code)?,
    };
    #[cfg(not(test))]
    let found = discover(kind, code)?;
    let peer = match found {
        Found::Signed(peer) | Found::FirstTime(peer) => {
            util::log(&format!("Mac bulundu: {} ({}:{})", peer.name, peer.ip, peer.port));
            peer
        }
        Found::Direct(peer, stream) => {
            util::log(&format!("Bulma yanıtı yok; son bilinen adres bağlantıyı kabul etti: {}:{}", peer.ip, peer.port));
            open = Some(stream);
            peer
        }
        Found::UnsignedOnly(peer) => {
            // Soru açıkken vazgeçilmiş olabilir: eşleşme ancak deneme hâlâ geçerliyse silinir.
            if !shared.alive(attempt) || !ask_repair(&peer, pc) || !shared.alive(attempt) {
                return Err(refused(if pc {
                    i18n::t("Öbür bilgisayarın kimliği doğrulanamadı; eşleşme yenilenmedi.", "Could not verify the other computer's identity; pairing was not renewed.")
                } else {
                    i18n::t("Mac'in kimliği doğrulanamadı; eşleşme yenilenmedi.", "Could not verify the Mac's identity; pairing was not renewed.")
                }));
            }
            Mac::forget_as(kind, code);
            util::log(&format!("Mac kodu {code} için eşleşme kullanıcı onayıyla sıfırlandı."));
            peer
        }
        // Bulma yanıtı gelmedi: eşleşilmiş Mac'in son bilinen adresi doğrudan denenir. macOS'un
        // "Yerel Ağ" izni güncelleme sonrası sıfırlanınca Mac UDP ile yanıt veremez ama gelen TCP
        // bağlantısını kabul eder. Kimlik yine el sıkışmada kayıtlı anahtarla doğrulanır (OK SAME).
        Found::Nothing => match last_address(kind, code).filter(|_| mac_key(kind, code).is_some()) {
            Some(peer) => {
                util::log(&format!("Bulma yanıtı yok; son bilinen adres deneniyor: {}:{}", peer.ip, peer.port));
                peer
            }
            None if pc => {
                return Err(i18n::t(
                    "Bilgisayar bulunamadı. Orada Ayna'da \"Bu bilgisayarı paylaş\" açık mı, kod doğru mu, iki bilgisayar aynı ağda mı?",
                    "Computer not found. Is \"Share this computer\" on in Ayna there, is the code right, and are both computers on the same network?",
                )
                .into())
            }
            None => return Err(i18n::t("Mac bulunamadı. Mac'te Ayna açık mı, iki cihaz aynı ağda mı?", "Mac not found. Is Ayna running on the Mac, and are both devices on the same network?").into()),
        },
    };
    if !shared.publish(attempt, |i| i.state = State::Connecting(peer.name.clone())) {
        return Err("".into());
    }
    post(notify);

    let addr = SocketAddr::new(IpAddr::V4(peer.ip), peer.port);
    let open_conn = |pre: Option<TcpStream>| -> Result<(TcpStream, BufReader<TcpStream>), Fail> {
        let stream = match pre {
            Some(s) => s,
            None => TcpStream::connect_timeout(&addr, Duration::from_secs(4))
                .map_err(|e| {
                    if pc {
                        tf("Öbür bilgisayardaki Ayna'ya bağlanılamadı ({}).", "Could not connect to Ayna on the other computer ({}).", &[&e])
                    } else {
                        tf("Mac'teki Ayna'ya bağlanılamadı ({}).", "Could not connect to Ayna on the Mac ({}).", &[&e])
                    }
                })?,
        };
        // Mac donup okumayı bırakırsa yazıcı (ve onu bekleyen dosya/pano gönderimi) sonsuza dek asılmasın.
        let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
        let _ = stream.set_nodelay(true);
        // Kısa okuma süresi: vazgeçme ve süre aşımı her saniye denetlenir.
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let socket = stream.try_clone().map_err(|e| e.to_string())?;
        if !shared.publish(attempt, |i| i.socket = Some(socket)) {
            return Err("".into());
        }
        let writer = stream.try_clone().map_err(|e| e.to_string())?;
        Ok((writer, BufReader::new(stream)))
    };
    let (mut writer, mut reader) = open_conn(open)?;
    let alive = || shared.alive(attempt);

    // --- El sıkışma
    let id = device_id()?;
    let ecdh = EcdhKey::generate().ok_or(i18n::t("Anahtar üretilemedi.", "Could not generate a key."))?;
    let win_pub = hex(&ecdh.public_x963().ok_or(i18n::t("Anahtar üretilemedi.", "Could not generate a key."))?);
    let computer = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into());
    // COMMIT2: açık anahtar ve HELLO'da gidecek ad, karşının anahtarı görülmeden önce özetle bağlanır (doğrulama
    // kodu ne anahtar ne ad değiştirilerek eşitlenebilir).
    let name_v2 = hello_name(&computer.replace(' ', "_"));
    let mut legacy = false;
    let mut started;
    let mut pending = String::new();
    let first = loop {
        let line = commit_line(&id, &win_pub, (!legacy).then_some(name_v2.as_str())).ok_or(i18n::t("Özet hesaplanamadı.", "Could not compute the digest."))?;
        writer.write_all(line.as_bytes()).map_err(|e| unreachable_peer(pc, &e))?;
        started = Instant::now();
        pending.clear();
        let first = read_line_limited(&mut reader, &mut pending, started, &alive, pc)?;
        if falls_back_to_commit1(kind, legacy, &first) {
            // Eski Mac ajanı COMMIT2'yi tanımaz: aynı denemede bir kez eski biçimle, yeni bağlantıyla.
            if !LEGACY_LOGGED.swap(true, Ordering::SeqCst) {
                util::log("Mac'teki Ayna eski el sıkışmayı kullanıyor (COMMIT); güncellenmesi önerilir.");
            }
            legacy = true;
            let (w, r) = open_conn(None)?;
            writer = w;
            reader = r;
            continue;
        }
        break first;
    };
    let mut parts = first.split(' ');
    let (Some("AYNA2"), Some("HI"), Some(nonce), Some(mac_pub), None) =
        (parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
    else {
        // Kısa sürede çok bağlantı denendi: birazdan kendiliğinden yeniden denenir.
        if first.trim() == "AYNA2 BUSY" {
            return Err(i18n::t("Çok sık bağlantı denendi; birazdan yeniden denenecek.", "Too many connection attempts; trying again shortly.").into());
        }
        return Err(unexpected(pc, &first).into());
    };
    if nonce.len() != 32 || !nonce.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(if pc {
            i18n::t("Öbür bilgisayardan geçersiz el sıkışma.", "Invalid handshake from the other computer.")
        } else {
            i18n::t("Mac'ten geçersiz el sıkışma.", "Invalid handshake from the Mac.")
        }
        .into());
    }
    let mac_pub_bytes = unhex(mac_pub).filter(|b| b.len() == 65).ok_or(if pc {
        i18n::t("Öbür bilgisayardan geçersiz anahtar.", "Invalid key from the other computer.")
    } else {
        i18n::t("Mac'ten geçersiz anahtar.", "Invalid key from the Mac.")
    })?;
    let shared_secret = ecdh.agree(&mac_pub_bytes).ok_or(if pc {
        i18n::t("Öbür bilgisayarın anahtarı geçersiz.", "The other computer's key is invalid.")
    } else {
        i18n::t("Mac'in anahtarı geçersiz.", "The Mac's key is invalid.")
    })?;
    let name = if legacy {
        // Eski ajana eskisi gibi.
        let name = clean_name(&computer).replace(' ', "_");
        if name.is_empty() { "Windows".to_string() } else { name }
    } else {
        name_v2
    };
    let t = format!("AYNA2|{nonce}|{mac_pub}|{win_pub}|{id}|{name}");
    let key = mac_key(kind, code);
    if pc {
        pc::session_opened(shared);
        shared.pc_known.store(key.is_some(), Ordering::SeqCst);
        shared.pc_screen.store(0, Ordering::SeqCst);
        *shared.pc_monitors.lock().unwrap() = (0, 1);
        shared.pc_notice.store(0, Ordering::SeqCst);
        shared.pc_only.store(u8::MAX, Ordering::SeqCst);
    }
    let proof = match &key {
        Some(k) => hex(&crypto::hmac(k, format!("hello|{t}").as_bytes()).ok_or(i18n::t("İmza hesaplanamadı.", "Could not compute the signature."))?),
        None => "-".to_string(),
    };
    writer
        .write_all(format!("AYNA2 HELLO {id} {proof} {win_pub} {name}\n").as_bytes())
        .map_err(|e| unreachable_peer(pc, &e))?;

    let derive = |info: &str, n: usize| crypto::hkdf(&shared_secret, &[], format!("{info}|{t}").as_bytes(), n);
    let keys = derive("keys", 64).ok_or(i18n::t("Anahtar türetilemedi.", "Could not derive the key."))?;
    let sas_bytes = derive("sas", 4).ok_or(i18n::t("Anahtar türetilemedi.", "Could not derive the key."))?;
    let sas_n = u32::from_be_bytes([sas_bytes[0], sas_bytes[1], sas_bytes[2], sas_bytes[3]]) % 1_000_000;
    let sas = format!("{:03} {:03}", sas_n / 1000, sas_n % 1000);

    loop {
        let line = read_line_limited(&mut reader, &mut pending, started, &alive, pc)?;
        let parts: Vec<&str> = line.split(' ').collect();
        match parts.as_slice() {
            ["AYNA2", "WAIT"] => {
                let (n, s) = (peer.name.clone(), sas.clone());
                if !shared.publish(attempt, |i| i.state = State::Waiting { name: n, sas: s }) {
                    return Err("".into());
                }
                post(notify);
            }
            ["AYNA2", "OK", kind, proof] => {
                let ok_msg = format!("ok|{t}");
                match (&key, *kind) {
                    // Eşleşilmiş Mac onayını kayıtlı anahtarla imzalar; anahtar değiştirilemez.
                    (Some(k), "SAME") if proof_matches(k, &ok_msg, proof) => {}
                    (None, "NEW") => {
                        let token = derive("token", 32).ok_or(i18n::t("Anahtar türetilemedi.", "Could not derive the key."))?;
                        if !proof_matches(&token, &ok_msg, proof) {
                            return Err(refused(approval_unverified(pc)));
                        }
                        // Sahte bir Mac de "OK" diyebilir: eşleşme, Windows kullanıcısı Mac'in
                        // ekranında aynı kodu gördüğünü onaylamadan kurulmaz.
                        wait_for_decision(shared, attempt, notify, &peer.name, &sas, &alive)?;
                        if !store::set_text(&key_setting(shared.kind, code), &hex(&token)) {
                            util::log("Mac anahtarı kaydedilemedi; sonraki bağlantıda yeniden onay istenecek.");
                        }
                    }
                    _ => return Err(refused(approval_unverified(pc))),
                }
                break;
            }
            ["AYNA2", "DENY"] if pc => return Err(refused(i18n::t("Öbür bilgisayar bu bağlantıyı reddetti.", "The other computer refused this connection."))),
            ["AYNA2", "OFF"] if pc => return Err(refused(i18n::t("Öbür bilgisayarda paylaşım kapalı.", "Sharing is off on the other computer."))),
            ["AYNA2", "BUSY"] if pc => return Err(i18n::t("Öbür bilgisayara şu an başka bir cihaz bağlı.", "Another device is connected to the other computer right now.").into()),
            ["AYNA2", "DENY"] => return Err(refused(i18n::t("Mac bu bilgisayarın bağlanmasını reddetti.", "The Mac refused this computer's connection."))),
            ["AYNA2", "OFF"] => return Err(refused(i18n::t("Mac'te Ayna bağlantılara kapalı.", "Ayna on the Mac is not accepting connections."))),
            ["AYNA2", "BUSY"] => return Err(i18n::t("Mac'e başka bir bilgisayar bağlı. Mac'teki Ayna güncelse aynı anda en çok 4 bilgisayar bağlanabilir.", "Another computer is connected to the Mac. Once Ayna on the Mac is up to date, up to 4 computers can connect at the same time.").into()),
            _ => return Err(unexpected(pc, &line).into()),
        }
    }

    // --- Şifreli oturum
    let rx_aead = Aead::new(&keys[32..64]).ok_or(i18n::t("Şifreleme başlatılamadı.", "Could not start encryption."))?;
    let tx_aead = Aead::new(&keys[0..32]).ok_or(i18n::t("Şifreleme başlatılamadı.", "Could not start encryption."))?;
    let (tx, out) = mpsc::channel::<Vec<u8>>();
    let pname = peer.name.clone();
    if !shared.publish(attempt, |i| {
        i.tx = Some(tx.clone());
        i.dropped = false;
        i.state = State::Connected(pname);
    }) {
        return Err("".into());
    }
    util::log(&format!("Mac oturumu açıldı: {}", peer.name));
    *shared.cursor.lock().unwrap() = None;
    shared.pointer_lock.store(false, Ordering::SeqCst);
    // Mac her oturuma H.264 ile başlar: önceki oturumdan kalan HEVC hattı beklemeden yenilenir.
    shared.hevc.store(false, Ordering::SeqCst);
    shared.codec_changed.store(true, Ordering::SeqCst);
    post_lock(notify);
    let saved = format!("{}:{} {}", peer.ip, peer.port, peer.name);
    let _ = store::set_text(&address_setting(kind, code), &saved);
    post(notify);
    if shared.player.lock().unwrap().is_some() {
        let _ = tx.send(vec![MSG_KEYFRAME]);
    }
    let _ = tx.send(vec![MSG_LOCAL_CURSOR]);
    if pc {
        // Ses, pano ve dosyalar karşı taraf yeteneklerini bildirince açılır; ek ekran ve uygulama iletileri hiç gitmez.
        more::session_opened(shared, &tx);
        return run_session(shared, attempt, notify, &peer, tx, out, writer, reader, rx_aead, tx_aead, kind, &alive);
    }
    let _ = tx.send(vec![MSG_CLIP_ENABLE, u8::from(crate::clipboard::enabled())]);
    // Normalde gönderilmez (eski davranış); seçildiyse yeni oturumda da uygulanır.
    if more::effective_quality() != 0 {
        let _ = tx.send(vec![MSG_QUALITY, more::effective_quality(), more::decoders()]);
    }
    // Ek ekranlar: düzen ve pencere durumları yeni oturuma yinelenir.
    // Ek ekran yoksa (tek pencere / aynı ekran) hiçbir şey gönderilmez: eski davranışla aynı.
    let layout = shared.layout.lock().unwrap().clone();
    if layout.len() > 2 {
        let _ = tx.send(layout);
    }
    for (&index, &paused) in shared.screen_paused.lock().unwrap().iter() {
        let _ = tx.send(vec![MSG_SCREEN_PAUSE, index, u8::from(paused)]);
    }
    shared.screen_target.store(0, Ordering::SeqCst);
    shared.screen_failed.lock().unwrap().clear();
    shared.screen_sizes.lock().unwrap().clear();
    apply_features(shared);
    more::session_opened(shared, &tx);
    let (m, k) = (shared.target_mouse.load(Ordering::SeqCst), shared.target_keyboard.load(Ordering::SeqCst));
    if (m, k) != (TARGET_MAC, TARGET_MAC) {
        let _ = tx.send(vec![MSG_TARGET, m, k]);
    }
    run_session(shared, attempt, notify, &peer, tx, out, writer, reader, rx_aead, tx_aead, kind, &alive)
}

/// Açılmış şifreli oturumun okuma döngüsü (yazıcı kendi iş parçacığında).
#[allow(clippy::too_many_arguments)]
fn run_session(
    shared: &Arc<Shared>,
    attempt: u32,
    notify: isize,
    peer: &Peer,
    tx: Sender<Vec<u8>>,
    out: Receiver<Vec<u8>>,
    writer: TcpStream,
    mut reader: BufReader<TcpStream>,
    mut rx_aead: Aead,
    tx_aead: Aead,
    kind: Kind,
    alive: &dyn Fn() -> bool,
) -> Result<bool, Fail> {
    let mac = kind == Kind::Mac;
    drop(tx);
    // Ortak zaman başlangıcı: yoklama (ping) zaman damgası yanıtla (pong) geri gelir, gidiş-dönüş
    // süresi ölçülür (Mac'te biriken gönderim kuyruğu da bunda görünür).
    let epoch = Instant::now();
    let queued = Arc::new(AtomicUsize::new(0));
    *shared.queued.lock().unwrap() = queued.clone();
    shared.batches.lock().unwrap().clear();
    std::thread::spawn(move || {
        if let Some(w) = write_loop(writer, tx_aead, out, epoch, &queued) {
            // Yazılamadı: okuyan taraf da hemen bitsin.
            let _ = w.shutdown(Shutdown::Both);
        }
        queued.store(0, Ordering::SeqCst);
    });

    let mut stats = Stats::new();
    let mut cursor_logged = false;
    let mut last_data = Instant::now();
    loop {
        let mut len = [0u8; 4];
        if !read_exact_patient(&mut reader, &mut len, alive, &mut last_data) {
            return Ok(false);
        }
        let n = u32::from_be_bytes(len) as usize;
        if !(crypto::TAG_LEN + 1..=MAX_FRAME).contains(&n) {
            return Err(if mac {
                i18n::t("Mac'ten geçersiz veri geldi.", "Invalid data from the Mac.")
            } else {
                i18n::t("Öbür bilgisayardan geçersiz veri geldi.", "Invalid data from the other computer.")
            }
            .into());
        }
        let mut frame = vec![0u8; n];
        if !read_exact_patient(&mut reader, &mut frame, alive, &mut last_data) {
            return Ok(false);
        }
        let plain = rx_aead.open(&frame).ok_or(if mac {
            i18n::t("Mac'ten gelen veri doğrulanamadı.", "Could not verify data from the Mac.")
        } else {
            i18n::t("Öbür bilgisayardan gelen veri doğrulanamadı.", "Could not verify data from the other computer.")
        })?;
        stats.report(&peer.name, &shared.extra);
        match plain[0] {
            MSG_VIDEO if plain.len() > 2 => {
                // Bayraklar: 1 anahtar kare, 2 HEVC.
                let (key, hevc) = (plain[1] & 1 == 1, plain[1] & 2 != 0);
                stats.frame(plain.len(), key);
                #[cfg(test)]
                tests::saw_video(key, &plain[2..]);
                if shared.hevc.swap(hevc, Ordering::SeqCst) != hevc {
                    util::log(if hevc { "Mac görüntüsü HEVC ile geliyor." } else { "Mac görüntüsü H.264 ile geliyor." });
                    shared.codec_changed.store(true, Ordering::SeqCst);
                    if mac {
                        shared.extra.codec_changed(notify);
                    }
                }
                // Kayıt ve "son anlar" yalnız Mac görüntüsünde.
                if mac {
                    shared.extra.video(key, hevc, &plain[2..]);
                }
                if let Some(p) = shared.player.lock().unwrap().as_ref() {
                    p.push(&plain[2..], hevc);
                }
                if shared.mirror.load(Ordering::SeqCst) {
                    for p in shared.screen_players.lock().unwrap().values() {
                        p.push(&plain[2..], hevc);
                    }
                }
            }
            MSG_SCREEN_VIDEO if plain.len() > 3 => {
                stats.screen_frame(plain[1]);
                if !shared.mirror.load(Ordering::SeqCst) {
                    if let Some(p) = shared.screen_players.lock().unwrap().get(&plain[1]) {
                        p.push(&plain[3..], false);
                    }
                }
            }
            MSG_SCREEN_FAIL if plain.len() >= 3 => {
                shared.screen_failed.lock().unwrap().insert(plain[1], plain[2]);
                unsafe {
                    let _ = PostMessageW(HWND(notify as _), WM_APP_SCREENS, WPARAM(0), LPARAM(0));
                }
            }
            MSG_LOG => {
                let text = macextra::clean_text(&String::from_utf8_lossy(&plain[1..]), 300).replace('\n', " ");
                util::log(&format!("Mac: {text}"));
            }
            MSG_AGENT if plain.len() >= 5 => {
                let build = u32::from_be_bytes([plain[1], plain[2], plain[3], plain[4]]);
                shared.agent_build.store(build, Ordering::SeqCst);
                util::log(&format!("Mac'teki Ayna sürümü: {build}"));
            }
            MSG_SCREEN_SIZE if plain.len() >= 6 => {
                if shared.screen_sizes.lock().unwrap().get(&plain[1]).is_none() {
                    util::log(&format!("Mac ek ekran {}: görüntü geliyor", plain[1]));
                }
                let size = (u16::from_be_bytes([plain[2], plain[3]]), u16::from_be_bytes([plain[4], plain[5]]));
                if size.0 > 0 && size.1 > 0 {
                    shared.screen_sizes.lock().unwrap().insert(plain[1], size);
                    unsafe {
                        let _ = PostMessageW(HWND(notify as _), WM_APP_SCREENS, WPARAM(0), LPARAM(0));
                    }
                }
            }
            MSG_CLIP_IN if plain.len() >= 2 => {
                *shared.clip_in.lock().unwrap() = Some((plain[1], plain[2..].to_vec()));
                unsafe {
                    let _ = PostMessageW(HWND(notify as _), WM_APP_CLIP, WPARAM(0), LPARAM(0));
                }
            }
            MSG_SCREEN if plain.len() >= 5 => {
                let size = (u16::from_be_bytes([plain[1], plain[2]]), u16::from_be_bytes([plain[3], plain[4]]));
                if size.0 > 0 && size.1 > 0 {
                    if shared.inner.lock().unwrap().screen != Some(size) {
                        util::log(&format!("Mac ekranı: {}×{}", size.0, size.1));
                    }
                    shared.publish(attempt, |i| i.screen = Some(size));
                    if mac {
                        shared.extra.video_size(size, notify);
                    }
                    post(notify);
                }
            }
            MSG_PONG if plain.len() >= 9 => {
                let sent = u64::from_be_bytes(plain[1..9].try_into().unwrap_or([0; 8]));
                let ms = (epoch.elapsed().as_millis() as u64).saturating_sub(sent);
                stats.rtt(ms);
                shared.extra.rtt.store(ms.min(9999) as u32, Ordering::Relaxed);
            }
            MSG_BYE => return Ok(true),
            MSG_POINTER_LOCK if plain.len() >= 2 => {
                let on = plain[1] == 1;
                util::log(if on { "Mac'te fare kilitlendi (oyun)." } else { "Mac'te fare kilidi kalktı." });
                let be = |i: usize| u16::from_be_bytes([plain[i], plain[i + 1]]);
                if let Ok(mut exit) = shared.lock_exit.lock() {
                    *exit = (!on && plain.len() >= 6).then(|| (be(2), be(4)));
                }
                shared.pointer_lock.store(on, Ordering::SeqCst);
                post_lock(notify);
            }
            MSG_DIAG if plain.len() >= 4 => {
                // Yalnız dikkat çekici durumlar günlüğe yazılır (her 10 sn'de bir satır olmasın).
                let stall = u16::from_be_bytes([plain[1], plain[2]]);
                let unreadable = plain[3] & 1 != 0;
                if stall >= 50 || unreadable {
                    let note = if unreadable { ", sistem imleci okunamıyor" } else { "" };
                    util::log(&format!("Mac tanı: ana iş parçacığında en uzun bekleme {stall} ms{note}"));
                }
            }
            MSG_CURSOR if plain.len() >= 9 => {
                let be = |i: usize| u16::from_be_bytes([plain[i], plain[i + 1]]);
                let (width, height) = (be(5) as usize, be(7) as usize);
                let image = (width > 0 && height > 0 && width <= 256 && height <= 256 && plain.len() == 9 + width * height * 4)
                    .then(|| CursorImage { hot: (be(1), be(3)), width, height, bgra: plain[9..].to_vec() });
                if !cursor_logged {
                    cursor_logged = true;
                    util::log(&format!("Mac imleci alınıyor ({width}×{height})."));
                }
                *shared.cursor.lock().unwrap() = image;
                unsafe {
                    let _ = PostMessageW(HWND(notify as _), WM_APP_CURSOR, WPARAM(0), LPARAM(0));
                }
            }
            // Kip alanları artık anlamsız (iPhone kipi yok); metin varsa kullanıcıya gösterilir.
            MSG_STATE if plain.len() >= 3 => {
                let text: String = String::from_utf8_lossy(&plain[3..]).chars().take(200).collect();
                if !text.is_empty() {
                    util::log(&format!("Mac durumu: {text}"));
                    *shared.note.lock().unwrap() = Some(text);
                    post_files(notify, FILES_NOTE);
                }
            }
            MSG_DRAG_LIST..=MSG_PUT_DONE => receive_file_message(shared, &plain, notify),
            MSG_PC_STATE if !mac => {
                match plain[1..] {
                    [crate::pchost::PC_SCREEN, v, ..] => shared.pc_screen.store(v, Ordering::SeqCst),
                    [crate::pchost::PC_MONITORS, on, count, ..] => *shared.pc_monitors.lock().unwrap() = (on, count),
                    [crate::pchost::PC_ONLY, v, ..] => shared.pc_only.store(v.min(1), Ordering::SeqCst),
                    [crate::pchost::PC_NOTICE, v, ..] => shared.pc_notice.store(v, Ordering::SeqCst),
                    [crate::pcshare::PC_CAPS, v, ..] => pc::set_caps(shared, v),
                    // Daha yeni bir sürümün iletisi.
                    _ => {}
                }
                post(notify);
            }
            _ if !mac => pc::receive(shared, &plain, notify),
            _ => {
                if !more::receive(shared, &plain, notify) {
                    shared.extra.receive(&plain, notify);
                }
            }
        }
    }
}

/// Özellik ayarlarını Mac'e bildirir; ses ve mikrofonu açar ya da kapatır.
fn apply_features(shared: &Arc<Shared>) {
    let connected = shared.inner.lock().unwrap().tx.is_some();
    let mic = shared.clone();
    shared.extra.apply(connected, move |pcm| {
        if let Some(tx) = &mic.inner.lock().unwrap().tx {
            let mut m = Vec::with_capacity(1 + pcm.len());
            m.push(macextra::MSG_MIC);
            m.extend_from_slice(&pcm);
            let _ = tx.send(m);
        }
    });
    if let Some(tx) = &shared.inner.lock().unwrap().tx {
        let _ = tx.send(vec![macextra::MSG_FEATURES, features::bits(shared.in_use.load(Ordering::SeqCst))]);
    }
}

/// Açık oturum bitti: ses, kayıt ve yarım kalan dosyalar toplanır.
fn session_ended(shared: &Arc<Shared>, notify: isize) {
    if shared.kind == Kind::Pc {
        pc::session_ended(shared);
    } else {
        shared.extra.session_ended(notify);
    }
    more::session_ended(shared);
    shared.batches.lock().unwrap().clear();
    shared.drag_asked.store(false, Ordering::SeqCst);
    let mut incoming = shared.incoming.lock().unwrap();
    // Hepsi inmişse pencere birazdan alır.
    if let Some(d) = incoming.take_if(|d| d.done < d.names.len()) {
        drop(d.files);
        let _ = std::fs::remove_dir_all(&d.dir);
    }
}

/// İlk eşleşmede kullanıcının "kodlar aynı" onayını bekler.
fn wait_for_decision(
    shared: &Shared,
    attempt: u32,
    notify: isize,
    name: &str,
    sas: &str,
    alive: &dyn Fn() -> bool,
) -> Result<(), Fail> {
    let (n, s) = (name.to_string(), sas.to_string());
    if !shared.publish(attempt, |i| {
        if i.decision.is_none() {
            i.state = State::Confirm { name: n, sas: s };
        }
    }) {
        return Err("".into());
    }
    post(notify);
    let started = Instant::now();
    loop {
        if !alive() {
            return Err("".into());
        }
        match shared.inner.lock().unwrap().decision {
            Some(true) => return Ok(()),
            Some(false) => return Err(refused(i18n::t("Doğrulama kodu onaylanmadı; eşleşme kurulmadı.", "The verification code was not confirmed; pairing was not set up."))),
            None => {}
        }
        if started.elapsed() > APPROVAL_TIMEOUT {
            return Err(refused(i18n::t("Doğrulama kodu onaylanmadı (süre doldu).", "The verification code was not confirmed (timed out).")));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

// ---------------------------------------------------------------------------------------------
// Dosyalar

/// Seçilen öğelerin içindeki bütün dosyalar; sınırı aşarsa `MAX_ITEMS`'ten bir fazla döner.
pub(crate) fn list_files(paths: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    for p in paths {
        let base = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        collect(p, &base, &mut files, 0);
    }
    files
}

/// Bir dosyayı ya da klasörü (içiyle) göreli adlarla listeler; bağlantılar ve çok derin yapılar atlanır.
fn collect(path: &Path, rel: &str, out: &mut Vec<(PathBuf, String)>, depth: usize) {
    if out.len() > MAX_ITEMS || depth > 32 {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else { return };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir() {
        let Ok(entries) = std::fs::read_dir(path) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            collect(&e.path(), &format!("{rel}/{name}"), out, depth + 1);
        }
    } else if meta.is_file() {
        out.push((path.to_path_buf(), rel.to_string()));
    }
}

enum Sent {
    Done,
    /// Açılamadı (kilitli, silinmiş): Mac'e hiç gitmedi.
    Skipped,
    /// Yarıda okunamadı (ağ sürücüsü koptu); bitiş iletisi gönderilmedi.
    Broken,
    /// Bağlantı kapandı.
    Closed,
}

fn put_end(id: u32) -> Vec<u8> {
    let mut e = vec![MSG_PUT_END];
    e.extend_from_slice(&id.to_be_bytes());
    e
}

/// `wanted` false olunca yarıda bırakılır (`Broken`).
#[allow(clippy::too_many_arguments)]
fn send_file(
    tx: &Sender<Vec<u8>>,
    queued: &AtomicUsize,
    batch: u32,
    id: u32,
    path: &Path,
    rel: &str,
    x: u16,
    y: u16,
    wanted: &dyn Fn() -> bool,
) -> Sent {
    use std::io::Read as _;
    let Ok(mut f) = std::fs::File::open(path) else { return Sent::Skipped };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let name = rel.as_bytes();
    let mut m = vec![MSG_PUT_BEGIN];
    m.extend_from_slice(&batch.to_be_bytes());
    m.extend_from_slice(&id.to_be_bytes());
    m.extend_from_slice(&size.to_be_bytes());
    m.extend_from_slice(&x.to_be_bytes());
    m.extend_from_slice(&y.to_be_bytes());
    m.extend_from_slice(&(name.len().min(u16::MAX as usize) as u16).to_be_bytes());
    m.extend_from_slice(&name[..name.len().min(u16::MAX as usize)]);
    if tx.send(m).is_err() {
        return Sent::Closed;
    }
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) if wanted() => n,
            _ => return Sent::Broken,
        };
        // Geri basınç: yazıcı yetişene dek beklenir (bellek şişmez, görüntü ve fare de akar).
        while queued.load(Ordering::SeqCst) > QUEUE_LIMIT {
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut d = Vec::with_capacity(5 + n);
        d.push(MSG_PUT_DATA);
        d.extend_from_slice(&id.to_be_bytes());
        d.extend_from_slice(&buf[..n]);
        queued.fetch_add(d.len(), Ordering::SeqCst);
        if tx.send(d).is_err() {
            return Sent::Closed;
        }
    }
    if tx.send(put_end(id)).is_ok() { Sent::Done } else { Sent::Closed }
}

/// Toplu işte beklenen dosyaların hepsi Mac'e ulaştıysa bildirim yazılır.
fn finish_batch(shared: &Shared, batches: &mut HashMap<u32, Batch>, batch: u32, dest: Option<&str>, notify: isize) {
    if batches.get(&batch).is_none_or(|b| b.done < b.expected && b.expected > 0) {
        return;
    }
    let Some(Batch { done, broken, refused, quiet, .. }) = batches.remove(&batch) else { return };
    if quiet {
        return;
    }
    if shared.kind == Kind::Pc {
        let folder = dest.filter(|d| !d.is_empty());
        *shared.note.lock().unwrap() = Some(match folder {
            _ if refused > 0 => pc::refused_note(refused),
            _ if broken > 0 => pc::broken_note(done.saturating_sub(broken), broken),
            Some(f) if done > 0 => pc::done_note(done, f),
            _ => return,
        });
        post_files(notify, FILES_NOTE);
        return;
    }
    if refused > 0 {
        *shared.note.lock().unwrap() = Some(tf(
            "{} dosya Mac'e yazılamadı (klasör izni ya da dolu disk).",
            "{} files could not be written on the Mac (folder permission or full disk).",
            &[&refused],
        ));
        post_files(notify, FILES_NOTE);
        return;
    }
    if broken > 0 {
        *shared.note.lock().unwrap() =
            Some(tf("Mac'e kopyalanan: {}, okunamayan: {} dosya", "Copied to Mac: {}, unreadable: {} files", &[&done.saturating_sub(broken), &broken]));
        post_files(notify, FILES_NOTE);
        return;
    }
    if done == 0 {
        return;
    }
    let folder = dest.map(|d| d.trim_end_matches('/').rsplit('/').next().unwrap_or("Mac").to_string());
    *shared.note.lock().unwrap() = Some(match folder {
        Some(f) => tf("Mac'e kopyalandı: {} dosya → {}", "Copied to Mac: {} files → {}", &[&done, &f]),
        None => tf("Mac'e kopyalandı: {} dosya", "Copied to Mac: {} files", &[&done]),
    });
    post_files(notify, FILES_NOTE);
}

/// Mac'ten gelen göreli adı güvenli bir Windows yoluna çevirir (`..`, mutlak yol, sürücü yok). Mac'te
/// geçerli olup Windows'ta olmayan karakterler `_` olur.
fn safe_relative(name: &str) -> Option<PathBuf> {
    let mut p = PathBuf::new();
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        let mut part: String =
            part.chars().map(|c| if c.is_control() || matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*') { '_' } else { c }).collect();
        // CON, NUL, COM1… ve sonda nokta/boşluk Windows'ta başka bir şeye (aygıta, kırpılmış ada) gider.
        if part.ends_with(['.', ' ']) {
            part.push('_');
        }
        let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
        let port = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || port.is_some_and(|n| matches!(n, "¹" | "²" | "³") || (n.len() == 1 && n.as_bytes()[0].is_ascii_digit()))
        {
            part.insert(0, '_');
        }
        p.push(part);
    }
    (!p.as_os_str().is_empty()).then_some(p)
}

/// Windows büyük/küçük harf ayırmaz: aynı yere düşen ikinci ad "ad (2)" olur.
fn distinct(path: PathBuf, seen: &mut std::collections::HashSet<String>) -> PathBuf {
    let mut p = path.clone();
    let mut n = 2;
    while !seen.insert(p.to_string_lossy().to_lowercase()) {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        p = path.with_file_name(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    p
}

fn drag_root() -> PathBuf {
    std::env::temp_dir().join("AynaMerkezi-Mac")
}

/// Windows panosundaki dosyaların geçici klasörü: yenisi kopyalanana dek silinmez.
static IN_CLIPBOARD: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn keep_for_clipboard(dir: Option<PathBuf>) {
    *IN_CLIPBOARD.lock().unwrap() = dir;
}

/// Önceki sürüklemelerin bir saatten eski geçici klasörleri (bu sürüklemeninki ve panodaki hariç).
fn clean_old_drags(root: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for e in entries.flatten() {
        let path = e.path();
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(3600));
        if path != keep && old && IN_CLIPBOARD.lock().unwrap().as_ref() != Some(&path) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn post_lock(notify: isize) {
    unsafe {
        let _ = PostMessageW(HWND(notify as _), WM_APP_LOCK, WPARAM(0), LPARAM(0));
    }
}

fn post_files(notify: isize, what: usize) {
    unsafe {
        let _ = PostMessageW(HWND(notify as _), WM_APP_FILES, WPARAM(what), LPARAM(0));
    }
}

/// Mac'in bildirdiği dosya listesi [sayı u16]([boy u64][ad uz. u16][ad])×sayı.
/// Mac'ten gelen program ya da betik, indirilmiş dosya gibi açılırken Windows'un uyarısından geçer
/// (Mac tarafındaki karantina işaretinin karşılığı). Belgeler işaretlenmez.
fn mark_program(path: &Path) {
    const PROGRAMS: &str = " exe com scr pif cpl dll msi msp msix appx appinstaller bat cmd ps1 psm1 vbs vbe js jse wsf wsh hta lnk url reg jar chm iso img vhd vhdx scf inf ";
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !ext.is_empty() && PROGRAMS.contains(&format!(" {ext} ")) {
        let mut zone = path.as_os_str().to_owned();
        zone.push(":Zone.Identifier");
        let _ = std::fs::write(zone, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

fn receive_list(shared: &Shared, m: &[u8], purpose: Purpose, notify: isize) {
    let from_pc = shared.kind == Kind::Pc;
    let count = m.get(0..2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize);
    let mut names = Vec::new();
    let mut left = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut at = 2;
    for _ in 0..count.min(MAX_ITEMS) {
        let (Some(size), Some(len)) = (be64(m, at), m.get(at + 8..at + 10)) else { break };
        let len = u16::from_be_bytes([len[0], len[1]]) as usize;
        let Some(name) = m.get(at + 10..at + 10 + len) else { break };
        // Uygunsuz bir ad (mutlak yol, "..") varsa liste bütünüyle reddedilir.
        let clean = |n: &str| if from_pc { crate::pcfiles::clean_relative(n).map(|parts| parts.iter().collect()) } else { safe_relative(n) };
        let Some(rel) = std::str::from_utf8(name).ok().and_then(clean) else {
            util::log("Mac'ten gelen dosya listesinde uygunsuz ad: reddedildi.");
            *shared.note.lock().unwrap() = Some(
                if from_pc { pc::receive_failed() } else { i18n::t("Mac'ten dosyalar alınamadı.", "Could not receive files from the Mac.") }.into(),
            );
            shared.more.nothing_listed(purpose);
            post_files(notify, FILES_NOTE);
            return;
        };
        names.push(distinct(rel, &mut seen));
        left.push(size);
        at += 10 + len;
    }
    if names.is_empty() {
        if purpose == Purpose::Drag {
            post_files(notify, FILES_NONE);
        } else {
            shared.more.nothing_listed(purpose);
        }
        return;
    }
    // Pano dosyaları kendiliğinden alınır: Mac bildirdiğinden çok daha fazlasını gönderemez.
    let total = left.iter().fold(0u64, |sum, n| sum.saturating_add(*n));
    let fits = || if from_pc { pc::admit(shared, left.len(), total) } else { total <= shared.more.copied_limit() };
    if purpose == Purpose::Clip && !fits() {
        util::log("Mac'te kopyalanan dosyalar bildirilenden büyük: alınmadı.");
        shared.more.nothing_listed(purpose);
        return;
    }
    // Sürükleme, panodaki dosyaların alınmasının önüne geçer (pano sonra yeniden istenir).
    // Windows bilgisayarda ise süren aktarım biter: sürükleme zaten yalnız o yokken sorulur.
    if (from_pc || purpose != Purpose::Drag) && shared.incoming.lock().unwrap().is_some() {
        return;
    }
    // Her sürükleme kendi geçici klasörüne. Kabuk bırakmadan sonra da arka planda
    // kopyalayabildiği için önceki klasörler hemen silinmez; bir saatten eskiler temizlenir.
    let root = drag_root();
    let n = NEXT_DRAG_DIR.fetch_add(1, Ordering::SeqCst);
    let dir = root.join(format!("{}-{n}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    if from_pc {
        if !crate::pcfiles::has_room(&dir, total) {
            let _ = std::fs::remove_dir_all(&dir);
            *shared.note.lock().unwrap() = Some(pc::receive_failed().into());
            shared.more.nothing_listed(purpose);
            post_files(notify, FILES_NOTE);
            return;
        }
        pc::listed(shared, total);
    }
    let keep = dir.clone();
    std::thread::spawn(move || clean_old_drags(&root, &keep));
    let files = names.iter().map(|_| None).collect();
    let finished = vec![false; names.len()];
    *shared.incoming.lock().unwrap() = Some(DragIn { purpose, requested: false, dir, names, left, files, finished, done: 0, failed: 0 });
    post_files(notify, FILES_LISTED);
}

fn receive_file_message(shared: &Shared, m: &[u8], notify: isize) {
    use std::io::Write as _;
    match m[0] {
        MSG_DRAG_LIST => {
            // Yalnız bizim sorumuza gelen yanıt; Mac kendiliğinden dosya dayatamaz.
            if !shared.drag_asked.swap(false, Ordering::SeqCst) {
                return;
            }
            receive_list(shared, &m[1..], Purpose::Drag, notify);
        }
        MSG_GET_BEGIN | MSG_GET_DATA | MSG_GET_END | MSG_GET_ERROR => {
            let Some(index) = be32(m, 1).map(|i| i as usize) else { return };
            let mut guard = shared.incoming.lock().unwrap();
            let Some(d) = guard.as_mut() else { return };
            if index >= d.names.len() {
                return;
            }
            match m[0] {
                MSG_GET_BEGIN => {
                    if !d.finished[index] && d.files[index].is_none() {
                        let path = d.dir.join(&d.names[index]);
                        if let Some(parent) = path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        d.files[index] = std::fs::File::create(path).ok();
                    }
                }
                MSG_GET_DATA => {
                    let data = &m[5..];
                    let n = (data.len() as u64).min(d.left[index]) as usize;
                    d.left[index] -= n as u64;
                    // Disk doldu: dosya bırakılır, sonda alınamadı sayılır.
                    if d.files[index].as_mut().is_some_and(|f| f.write_all(&data[..n]).is_err()) {
                        d.files[index] = None;
                        d.left[index] = u64::MAX;
                    }
                }
                _ => {
                    let opened = d.files[index].take().is_some();
                    if std::mem::replace(&mut d.finished[index], true) {
                        return;
                    }
                    d.done += 1;
                    // Mac hata bildirdi ya da dosya eksik: yarım kopya bırakılmaz.
                    if m[0] == MSG_GET_ERROR || !opened || d.left[index] > 0 {
                        d.failed += 1;
                        let _ = std::fs::remove_file(d.dir.join(&d.names[index]));
                    } else if shared.kind == Kind::Pc {
                        crate::pcfiles::mark(&d.dir.join(&d.names[index]));
                    } else {
                        mark_program(&d.dir.join(&d.names[index]));
                    }
                    if d.done == d.names.len() {
                        let failed = d.failed;
                        let all = failed == d.names.len();
                        drop(guard);
                        post_files(notify, FILES_READY);
                        if failed > 0 && !all {
                            *shared.note.lock().unwrap() = Some(if shared.kind == Kind::Pc {
                                pc::receive_partial(failed)
                            } else {
                                tf("Mac'ten alınamayan dosya: {}", "Files that could not be received from the Mac: {}", &[&failed])
                            });
                            post_files(notify, FILES_NOTE);
                        }
                    }
                }
            }
        }
        MSG_PUT_DONE => {
            let (Some(batch), Some(count)) = (be32(m, 1), m.get(5..7)) else { return };
            let count = u16::from_be_bytes([count[0], count[1]]) as usize;
            let dest = String::from_utf8_lossy(m.get(7..).unwrap_or_default()).to_string();
            let mut batches = shared.batches.lock().unwrap();
            if let Some(entry) = batches.get_mut(&batch) {
                entry.done = count;
                entry.refused += usize::from(dest.is_empty());
                finish_batch(shared, &mut batches, batch, Some(&dest), notify);
            }
        }
        _ => {}
    }
}

/// Oturum ölçümleri: 10 sn'de bir günlüğe kare hızı, bant genişliği ve gidiş-dönüş süresi.
struct Stats {
    since: Instant,
    frames: u32,
    keys: u32,
    bytes: usize,
    rtts: Vec<u64>,
    /// Ek ekran başına gelen kare.
    screens: std::collections::BTreeMap<u8, u32>,
    /// Göstergedeki anlık kare hızı: son saniyenin başı ve o ana dek gelen kare.
    second: (Instant, u32),
}

impl Stats {
    fn new() -> Stats {
        let now = Instant::now();
        Stats { since: now, frames: 0, keys: 0, bytes: 0, rtts: Vec::new(), screens: Default::default(), second: (now, 0) }
    }

    fn frame(&mut self, len: usize, key: bool) {
        self.frames += 1;
        self.second.1 += 1;
        self.keys += u32::from(key);
        self.bytes += len;
    }

    fn screen_frame(&mut self, index: u8) {
        *self.screens.entry(index).or_insert(0) += 1;
    }

    fn rtt(&mut self, ms: u64) {
        self.rtts.push(ms);
    }

    fn report(&mut self, name: &str, extra: &Extra) {
        let second = self.second.0.elapsed().as_secs_f32();
        if second >= 1.0 {
            extra.fps.store((self.second.1 as f32 / second).round() as u32, Ordering::Relaxed);
            self.second = (Instant::now(), 0);
        }
        let secs = self.since.elapsed().as_secs_f32();
        if secs < 10.0 {
            return;
        }
        let avg = if self.rtts.is_empty() { 0 } else { self.rtts.iter().sum::<u64>() / self.rtts.len() as u64 };
        let max = self.rtts.iter().copied().max().unwrap_or(0);
        util::log(&format!(
            "Mac {name}: {:.0} kare/sn ({} anahtar), {:.1} Mbit/sn, gidiş-dönüş ort {avg} ms en çok {max} ms",
            self.frames as f32 / secs,
            self.keys,
            self.bytes as f32 * 8.0 / secs / 1_000_000.0,
        ));
        if !self.screens.is_empty() {
            let parts: Vec<String> = self.screens.iter().map(|(i, n)| format!("{i}: {:.0}", *n as f32 / secs)).collect();
            util::log(&format!("Mac ek ekranlar (kare/sn): {}", parts.join(", ")));
        }
        *self = Stats { second: self.second, ..Stats::new() };
    }
}

/// Giden mesajları şifreleyip yazar; arada bir canlılık yoklaması gönderir. Yazılamadıysa soketi döndürür.
fn write_loop(mut writer: TcpStream, mut aead: Aead, out: Receiver<Vec<u8>>, started: Instant, queued: &AtomicUsize) -> Option<TcpStream> {
    let mut last_ping = Instant::now();
    let mut last_move = Instant::now();
    loop {
        let mut batch = Vec::new();
        match out.recv_timeout(PING_EVERY) {
            Ok(m) => batch.push(m),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
        // Fare hareketi çok sık geliyorsa (1000 Hz fareler) kısa beklenir; arada gelenler birleşir.
        if matches!(batch.first().and_then(|m| m.first()), Some(&MSG_MOUSE_MOVE) | Some(&MSG_REL_MOVE)) {
            let since = last_move.elapsed();
            if since < MOVE_INTERVAL {
                std::thread::sleep(MOVE_INTERVAL - since);
            }
        }
        // Birikmiş fare hareketlerinden yalnız sonuncusu gönderilir.
        while let Ok(m) = out.try_recv() {
            let last = batch.last().and_then(|l: &Vec<u8>| l.first()).copied();
            if m.first() == Some(&MSG_MOUSE_MOVE) && last == Some(MSG_MOUSE_MOVE) {
                batch.pop();
            }
            // Art arda göreli hareketler toplanır (hiçbiri kaybolmaz).
            if m.first() == Some(&MSG_REL_MOVE) && last == Some(MSG_REL_MOVE) && m.len() >= 5 {
                if let Some(prev) = batch.last_mut().filter(|p| p.len() >= 5) {
                    let get = |b: &[u8], i: usize| i16::from_be_bytes([b[i], b[i + 1]]) as i32;
                    let dx = (get(prev, 1) + get(&m, 1)).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                    let dy = (get(prev, 3) + get(&m, 3)).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                    prev[1..3].copy_from_slice(&dx.to_be_bytes());
                    prev[3..5].copy_from_slice(&dy.to_be_bytes());
                    continue;
                }
            }
            batch.push(m);
        }
        if last_ping.elapsed() >= PING_EVERY {
            last_ping = Instant::now();
            let mut ping = vec![MSG_PING];
            ping.extend_from_slice(&(started.elapsed().as_millis() as u64).to_be_bytes());
            batch.push(ping);
        }
        let mut bytes = Vec::new();
        for m in &batch {
            let Some(sealed) = aead.seal(m) else { return Some(writer) };
            bytes.extend_from_slice(&(sealed.len() as u32).to_be_bytes());
            bytes.extend_from_slice(&sealed);
        }
        if writer.write_all(&bytes).is_err() {
            return Some(writer);
        }
        if batch.iter().any(|m| matches!(m.first(), Some(&MSG_MOUSE_MOVE) | Some(&MSG_REL_MOVE))) {
            last_move = Instant::now();
        }
        let sent: usize = batch.iter().filter(|m| matches!(m.first(), Some(&MSG_PUT_DATA) | Some(&MSG_CLIP_OUT))).map(|m| m.len()).sum();
        if sent > 0 {
            queued.fetch_sub(sent.min(queued.load(Ordering::SeqCst)), Ordering::SeqCst);
        }
        if batch.iter().any(|m| m.first() == Some(&MSG_LEAVE)) {
            return None;
        }
    }
}

/// `buf`'ı tamamen doldurur; okuma zaman aşımlarında (1 sn) vazgeçmeyi ve sessizliği denetler.
/// `false`: bağlantı kapandı, sustu ya da vazgeçildi.
fn read_exact_patient(reader: &mut BufReader<TcpStream>, buf: &mut [u8], alive: &dyn Fn() -> bool, last_data: &mut Instant) -> bool {
    use std::io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    let mut filled = 0;
    while filled < buf.len() {
        if !alive() {
            return false;
        }
        match reader.read(&mut buf[filled..]) {
            Ok(0) => return false,
            Ok(n) => {
                filled += n;
                *last_data = Instant::now();
            }
            Err(e) if matches!(e.kind(), WouldBlock | TimedOut | Interrupted) => {
                if last_data.elapsed() > IDLE_TIMEOUT {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    true
}

/// Tek satır okur: en fazla 512 bayt, toplam onay süresi ve vazgeçme her saniye denetlenir.
fn read_line_limited(
    reader: &mut BufReader<TcpStream>,
    pending: &mut String,
    started: Instant,
    alive: &dyn Fn() -> bool,
    pc: bool,
) -> Result<String, Fail> {
    use std::io::ErrorKind::{TimedOut, WouldBlock};
    loop {
        if !alive() {
            return Err("".into());
        }
        if started.elapsed() > APPROVAL_TIMEOUT {
            return Err(refused(if pc {
                i18n::t("Öbür bilgisayarda onay verilmedi (süre doldu).", "Approval was not given on the other computer (timed out).")
            } else {
                i18n::t("Mac'te onay verilmedi (süre doldu).", "Approval was not given on the Mac (timed out).")
            }));
        }
        let room = 512u64.saturating_sub(pending.len() as u64);
        if room == 0 {
            return Err(if pc {
                i18n::t("Öbür bilgisayardan çok uzun yanıt geldi.", "The other computer sent an overly long reply.")
            } else {
                i18n::t("Mac'ten çok uzun yanıt geldi.", "The Mac sent an overly long reply.")
            }
            .into());
        }
        match reader.by_ref().take(room).read_line(pending) {
            Ok(0) if pc => return Err(i18n::t("Öbür bilgisayar bağlantıyı kapattı.", "The other computer closed the connection.").into()),
            Ok(0) => return Err(i18n::t("Mac bağlantıyı kapattı.", "The Mac closed the connection.").into()),
            Ok(_) if pending.ends_with('\n') => return Ok(std::mem::take(pending).trim().to_string()),
            Ok(_) => continue,
            Err(e) if matches!(e.kind(), WouldBlock | TimedOut) => continue,
            Err(_) if pc => return Err(i18n::t("Öbür bilgisayardan geçersiz yanıt geldi.", "Invalid reply from the other computer.").into()),
            Err(_) => return Err(i18n::t("Mac'ten geçersiz yanıt geldi.", "Invalid reply from the Mac.").into()),
        }
    }
}

/// Karşı tarafa yazılamadı (Mac metni değişmedi).
fn unreachable_peer(pc: bool, e: &dyn std::fmt::Display) -> String {
    if pc {
        tf("Öbür bilgisayara ulaşılamadı ({}).", "Could not reach the other computer ({}).", &[e])
    } else {
        tf("Mac'e ulaşılamadı ({}).", "Could not reach the Mac ({}).", &[e])
    }
}

fn unexpected(pc: bool, line: &str) -> String {
    if pc {
        tf("Öbür bilgisayardan beklenmeyen yanıt: {}", "Unexpected reply from the other computer: {}", &[&clean_name(line)])
    } else {
        tf("Mac'ten beklenmeyen yanıt: {}", "Unexpected reply from the Mac: {}", &[&clean_name(line)])
    }
}

fn approval_unverified(pc: bool) -> &'static str {
    if pc {
        i18n::t("Öbür bilgisayarın onayı doğrulanamadı.", "Could not verify the other computer's approval.")
    } else {
        i18n::t("Mac'in onayı doğrulanamadı.", "Could not verify the Mac's approval.")
    }
}

// ---------------------------------------------------------------------------------------------
// Anahtarlar

/// Eşleşme, son adres ve cihaz kimliği ayarları. Sürümde kayıt defteri (`util`); testte bellek: uçtan uca test
/// kullanıcının gerçek eşleşmelerine dokunmasın.
#[cfg(not(test))]
mod store {
    use crate::util;
    use windows::core::PCWSTR;

    pub fn text(name: &str) -> Option<String> {
        util::read_text_setting(PCWSTR(util::wide(name).as_ptr()))
    }

    pub fn set_text(name: &str, value: &str) -> bool {
        util::write_text_setting(PCWSTR(util::wide(name).as_ptr()), value)
    }

    pub fn delete(name: &str) {
        util::delete_setting(PCWSTR(util::wide(name).as_ptr()))
    }
}

#[cfg(test)]
mod store {
    use std::sync::Mutex;

    static MEMORY: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

    pub fn text(name: &str) -> Option<String> {
        MEMORY.lock().unwrap().iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    pub fn set_text(name: &str, value: &str) -> bool {
        let mut m = MEMORY.lock().unwrap();
        m.retain(|(k, _)| k != name);
        m.push((name.to_string(), value.to_string()));
        true
    }

    pub fn delete(name: &str) {
        MEMORY.lock().unwrap().retain(|(k, _)| k != name);
    }
}

/// Eski Mac'e eski el sıkışmayla bağlanıldığı günlüğe bir kez yazılır.
static LEGACY_LOGGED: AtomicBool = AtomicBool::new(false);

/// HELLO'da gönderilen ve COMMIT2 özetine giren ad (Mac ajanı ve `pchost` birebir aynı kuralı denetler):
/// C0/C1 denetim, sıfır genişlikli ve yön değiştiren karakterler atılır, baş/son boşluk kırpılır, en çok 64
/// karakter; boşsa "Windows".
pub(crate) fn hello_name(raw: &str) -> String {
    let kept: String = raw
        .chars()
        .filter(|&c| {
            !matches!(c as u32, 0x0000..=0x001F | 0x007F..=0x009F | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF)
        })
        .collect();
    let name: String = kept.trim().chars().take(64).collect();
    if name.is_empty() {
        "Windows".into()
    } else {
        name
    }
}

/// El sıkışmanın ilk satırı. `name` varsa COMMIT2 (SHA256(win_pub|id|ad)), yoksa eski COMMIT (SHA256(win_pub|id)).
fn commit_line(id: &str, win_pub: &str, name: Option<&str>) -> Option<String> {
    let (verb, input) = match name {
        Some(n) => ("COMMIT2", format!("{win_pub}|{id}|{n}")),
        None => ("COMMIT", format!("{win_pub}|{id}")),
    };
    Some(format!("AYNA2 {verb} {id} {}\n", hex(&crypto::sha256(input.as_bytes())?)))
}

/// COMMIT2'ye ilk yanıt DENY ise eski COMMIT'e bir kez düşülür: yalnız Mac'te (eski ajan COMMIT2'yi tanımaz).
/// Windows sunucusu hep yenidir; ezme yönü sunucuya istemci gibi gelen saldırgandır ve yeni sunucular eski
/// COMMIT'i reddeder, bu yüzden bu düşüş güvenlidir.
fn falls_back_to_commit1(kind: Kind, legacy: bool, first: &str) -> bool {
    kind == Kind::Mac && !legacy && first.trim() == "AYNA2 DENY"
}

/// Eşleşme anahtarının ayarı: Mac'inki ile Windows bilgisayarınki ayrı (aynı kod iki türde karışmasın).
fn key_setting(kind: Kind, code: &str) -> String {
    match kind {
        Kind::Mac => format!("MacAnahtari{code}"),
        Kind::Pc => format!("PcAnahtari{code}"),
    }
}

fn address_setting(kind: Kind, code: &str) -> String {
    match kind {
        Kind::Mac => format!("MacAdresi{code}"),
        Kind::Pc => format!("PcAdres{code}"),
    }
}

/// Bu Mac'le son kurulan oturumun adresi ve adı ("ip:port ad").
fn last_address(kind: Kind, code: &str) -> Option<Peer> {
    let text = store::text(&address_setting(kind, code))?;
    let (addr, name) = text.split_once(' ').unwrap_or((text.as_str(), "Mac"));
    let (ip, port) = addr.split_once(':')?;
    let ip: Ipv4Addr = ip.parse().ok()?;
    // Yalnız bu bilgisayar o ağdayken (aynı /24): başka bir ağda aynı adres başka bir cihazdır.
    let same_net = local_ipv4().iter().any(|l| l.octets()[..3] == ip.octets()[..3]);
    if !(ip.is_private() || ip.is_link_local()) || !same_net {
        return None;
    }
    Some(Peer { ip, port: port.parse().ok()?, name: clean_name(name) })
}

/// Mac'in son bilinen adresi (uyandırma paketi için).
pub fn last_ip(code: &str) -> Option<Ipv4Addr> {
    last_address(Kind::Mac, code).map(|p| p.ip)
}

/// Bu Mac'le eşleşmenin anahtarı (yoksa daha önce eşleşilmemiştir).
fn mac_key(kind: Kind, code: &str) -> Option<Vec<u8>> {
    let text = store::text(&key_setting(kind, code))?;
    unhex(&text).filter(|k| k.len() == 32)
}

/// Sabit sürede karşılaştırma; HMAC hesaplanamazsa eşleşme yok sayılır.
fn proof_matches(key: &[u8], msg: &str, proof: &str) -> bool {
    match (unhex(proof), crypto::hmac(key, msg.as_bytes())) {
        (Some(given), Some(expected)) => ct_eq(&given, &expected),
        _ => false,
    }
}

/// Bu bilgisayarın Mac'teki güvenilenler listesinde tanındığı kalıcı rastgele kimlik.
fn device_id() -> Result<String, String> {
    if let Some(id) = store::text(DEVICE_SETTING).filter(|s| s.len() == 32 && s.chars().all(|c| c.is_ascii_hexdigit())) {
        return Ok(id);
    }
    let id = hex(&crypto::random::<16>().ok_or(i18n::t("Rastgele sayı üretilemedi.", "Could not generate a random number."))?);
    let _ = store::set_text(DEVICE_SETTING, &id);
    Ok(id)
}

// ---------------------------------------------------------------------------------------------
// Girdi mesajları

/// 0..=65535 aralığına ölçeklenmiş konum.
pub fn mouse_move(x: u16, y: u16) -> Vec<u8> {
    let mut m = vec![MSG_MOUSE_MOVE];
    m.extend_from_slice(&x.to_be_bytes());
    m.extend_from_slice(&y.to_be_bytes());
    m
}

/// `button`: 0 sol, 1 sağ, 2 orta.
pub fn mouse_button(button: u8, down: bool, x: u16, y: u16) -> Vec<u8> {
    let mut m = vec![MSG_MOUSE_BUTTON, button, u8::from(down)];
    m.extend_from_slice(&x.to_be_bytes());
    m.extend_from_slice(&y.to_be_bytes());
    m
}

/// Piksel cinsinden kaydırma (pozitif dy: yukarı, pozitif dx: sağa).
pub fn scroll(dx: i16, dy: i16) -> Vec<u8> {
    let mut m = vec![MSG_SCROLL];
    m.extend_from_slice(&dx.to_be_bytes());
    m.extend_from_slice(&dy.to_be_bytes());
    m
}

/// macOS sanal tuş kodu (kVK_*).
pub fn key(code: u16, down: bool) -> Vec<u8> {
    let mut m = vec![MSG_KEY];
    m.extend_from_slice(&code.to_be_bytes());
    m.push(u8::from(down));
    m
}

/// Windows tarama kodu (genişletilmiş tuşlarda 0xE000 eklenir) → macOS sanal tuş kodu. Konuma
/// göre eşlenir: iki tarafta aynı klavye düzeni (ör. Türkçe Q) seçiliyse karakterler aynı çıkar.
/// Ctrl → Command, Alt → Option, Windows tuşu → Control.
pub fn mac_keycode(scan: u16) -> Option<u16> {
    Some(match scan {
        0x01 => 0x35,
        0x02 => 0x12,
        0x03 => 0x13,
        0x04 => 0x14,
        0x05 => 0x15,
        0x06 => 0x17,
        0x07 => 0x16,
        0x08 => 0x1A,
        0x09 => 0x1C,
        0x0A => 0x19,
        0x0B => 0x1D,
        0x0C => 0x1B,
        0x0D => 0x18,
        0x0E => 0x33,
        0x0F => 0x30,
        0x10 => 0x0C,
        0x11 => 0x0D,
        0x12 => 0x0E,
        0x13 => 0x0F,
        0x14 => 0x11,
        0x15 => 0x10,
        0x16 => 0x20,
        0x17 => 0x22,
        0x18 => 0x1F,
        0x19 => 0x23,
        0x1A => 0x21,
        0x1B => 0x1E,
        0x1C => 0x24,
        0x1D => 0x37,
        0x1E => 0x00,
        0x1F => 0x01,
        0x20 => 0x02,
        0x21 => 0x03,
        0x22 => 0x05,
        0x23 => 0x04,
        0x24 => 0x26,
        0x25 => 0x28,
        0x26 => 0x25,
        0x27 => 0x29,
        0x28 => 0x27,
        0x29 => 0x32,
        0x2A => 0x38,
        0x2B => 0x2A,
        0x2C => 0x06,
        0x2D => 0x07,
        0x2E => 0x08,
        0x2F => 0x09,
        0x30 => 0x0B,
        0x31 => 0x2D,
        0x32 => 0x2E,
        0x33 => 0x2B,
        0x34 => 0x2F,
        0x35 => 0x2C,
        0x36 => 0x3C,
        0x37 => 0x43,
        0x38 => 0x3A,
        0x39 => 0x31,
        0x3A => 0x39,
        0x3B => 0x7A,
        0x3C => 0x78,
        0x3D => 0x63,
        0x3E => 0x76,
        0x3F => 0x60,
        0x40 => 0x61,
        0x41 => 0x62,
        0x42 => 0x64,
        0x43 => 0x65,
        0x44 => 0x6D,
        0x45 => 0x47,
        0x47 => 0x59,
        0x48 => 0x5B,
        0x49 => 0x5C,
        0x4A => 0x4E,
        0x4B => 0x56,
        0x4C => 0x57,
        0x4D => 0x58,
        0x4E => 0x45,
        0x4F => 0x53,
        0x50 => 0x54,
        0x51 => 0x55,
        0x52 => 0x52,
        0x53 => 0x41,
        0x56 => 0x0A,
        0x57 => 0x67,
        0x58 => 0x6F,
        0xE01C => 0x4C,
        0xE01D => 0x36,
        0xE035 => 0x4B,
        0xE038 => 0x3D,
        0xE047 => 0x73,
        0xE048 => 0x7E,
        0xE049 => 0x74,
        0xE04B => 0x7B,
        0xE04D => 0x7C,
        0xE04F => 0x77,
        0xE050 => 0x7D,
        0xE051 => 0x79,
        0xE052 => 0x72,
        0xE053 => 0x75,
        0xE05B => 0x3B,
        0xE05C => 0x3E,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uçtan uca testte bulma atlanır: istemci doğrudan 127.0.0.1'deki bu bağlantı noktasına bağlanır.
    static DIRECT: Mutex<Option<u16>> = Mutex::new(None);
    /// Gelen ilk anahtar kare: (bayt, SPS var mı).
    static FIRST_KEY: Mutex<Option<(usize, bool)>> = Mutex::new(None);

    pub(super) fn direct_target() -> Option<u16> {
        *DIRECT.lock().unwrap()
    }

    pub(super) fn saw_video(key: bool, data: &[u8]) {
        let mut first = FIRST_KEY.lock().unwrap();
        if key && first.is_none() {
            *first = Some((data.len(), has_sps(data)));
        }
    }

    /// Annex-B akışında H.264 SPS (NAL türü 7) var mı.
    fn has_sps(d: &[u8]) -> bool {
        d.windows(4).any(|w| w[0] == 0 && w[1] == 0 && w[2] == 1 && w[3] & 0x1F == 7)
    }

    /// Bağlanana dek bekler; doğrulama kodu sorulursa (yeni cihaz) test onaylar. Görülen durumlar döner.
    fn wait_connected(m: &Mac, limit: Duration) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        let started = Instant::now();
        while started.elapsed() < limit {
            let state = m.state();
            let name = match &state {
                State::Waiting { sas, .. } => format!("Waiting({sas})"),
                State::Confirm { sas, .. } => {
                    m.confirm(true);
                    format!("Confirm({sas}) → onaylandı")
                }
                other => format!("{other:?}"),
            };
            if seen.last() != Some(&name) {
                println!("  durum: {name}");
                seen.push(name);
            }
            if matches!(state, State::Connected(_)) || matches!(state, State::Failed(_)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        seen
    }

    /// Uçtan uca testler aynı sunucuyu ve adresi paylaşır: sırayla.
    static ONE: Mutex<()> = Mutex::new(());

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(10), "olmadı: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
        println!("  {what} ({} ms)", began.elapsed().as_millis());
    }

    /// Elle: `cargo test --release --locked pc_client_shares -- --ignored --nocapture`. Ses, pano ve dosyalar gerçek
    /// istemci ile sunucu arasında, 127.0.0.1'de. Hoparlör dinlenmez (üretilen örnekler), iki taraftaki pano bellektedir,
    /// dosyalar geçici klasörlere gider; fare/klavye GÖNDERİLMEZ. Sunucu ekranı yakalar.
    #[test]
    #[ignore]
    fn pc_client_shares_sound_clipboard_and_files() {
        use crate::clipboard::Clip;
        use crate::pcfiles::TestDir;
        use crate::pcshare::board::{self, Item};
        use crate::pcshare::{CAP_AUDIO, CAP_SHARE};
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let (source, target) = (TestDir::new(), TestDir::new());
        crate::pcaudio::tests::FAKE.store(true, Ordering::SeqCst);
        *crate::pcshare::tests::DROP.lock().unwrap() = Some(target.0.clone());
        crate::pchost::forget_limits_for_tests();
        *DIRECT.lock().unwrap() = Some(crate::pchost::loopback_for_tests());
        let mut m = Mac::new_pc(HWND::default());
        m.set_pc_options(PcOptions { sound: true, share: true, ..Default::default() });
        m.connect(&crate::pchost::code());
        wait_connected(&m, Duration::from_secs(30));
        assert!(m.connected(), "{:?}", m.state());
        until("yetenekler bildirildi", || m.pc_caps() & (CAP_AUDIO | CAP_SHARE) == CAP_AUDIO | CAP_SHARE);
        assert!(m.pc_shares());

        until("ses geldi", || m.pc_heard() >= 5 * 1920);
        m.set_pc_options(PcOptions { share: true, ..Default::default() });
        std::thread::sleep(Duration::from_millis(200));
        let quiet = m.pc_heard();
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(m.pc_heard(), quiet, "ses kapalıyken yakalanmamalı");

        println!("pano:");
        std::thread::sleep(Duration::from_millis(200));
        let text = Clip::Text("merhaba\nçay ☕".into());
        m.send_clipboard(text.kind(), text.bytes().to_vec());
        until("metin gitti", || board::content() == Item::Clip(text.clone()));
        std::thread::sleep(Duration::from_millis(300));
        assert!(m.take_pc_clip(true).is_none(), "aynı metin geri yansıdı");
        // Paylaşan bilgisayarın başka bir uzak ekranından (Mac, PC) gelen içerik buraya sızmaz.
        board::copy_remote(Item::Clip(Clip::Text("başka uzak ekrandan".into())));
        std::thread::sleep(Duration::from_millis(300));
        assert!(m.take_pc_clip(true).is_none(), "uzak ekranlar arası sızıntı");
        board::copy_remote(Item::Files(vec![source.0.clone()]));
        std::thread::sleep(Duration::from_millis(300));
        assert!(m.copied().is_none());
        m.send_clipboard(text.kind(), text.bytes().to_vec());
        until("metin yeniden gitti", || board::content() == Item::Clip(text.clone()));
        board::copy(Item::Clip(text.clone()));
        std::thread::sleep(Duration::from_millis(300));
        assert!(m.take_pc_clip(true).is_none(), "pano yöneticisinin yeniden yazdığı içerik geri gitmemeli");
        let reply = Clip::Text("oradan".into());
        board::copy(Item::Clip(reply.clone()));
        let mut got = None;
        until("metin geldi", || {
            got = got.take().or_else(|| m.take_pc_clip(true));
            got.is_some()
        });
        assert_eq!(got, Some(reply));
        let pixels: Vec<u8> = (0..500 * 300 * 4).map(|i| (i % 251) as u8).collect();
        let image = Clip::image(500, 300, &pixels).unwrap();
        m.send_clipboard(image.kind(), image.bytes().to_vec());
        until("resim gitti (parçalı)", || board::content() == Item::Clip(image.clone()));
        let other = Clip::image(400, 300, &pixels[..400 * 300 * 4]).unwrap();
        board::copy(Item::Clip(other.clone()));
        until("resim geldi (parçalı)", || m.take_pc_clip(true).as_ref() == Some(&other));

        println!("bırakılan dosyalar:");
        let big: Vec<u8> = (0..300_000u32).flat_map(|i| i.to_le_bytes()).collect();
        std::fs::create_dir_all(source.0.join("Klasör/alt")).unwrap();
        std::fs::write(source.0.join("Klasör/alt/büyük.bin"), &big).unwrap();
        std::fs::write(source.0.join("Klasör/boş.txt"), "").unwrap();
        std::fs::write(source.0.join("not.txt"), "not").unwrap();
        std::fs::write(target.0.join("not.txt"), "eski").unwrap();
        assert!(m.send_files(vec![source.0.join("Klasör"), source.0.join("not.txt")], 0, 0));
        let all = ["Klasör", "Klasör/alt", "Klasör/alt/büyük.bin", "Klasör/boş.txt", "not (2).txt", "not.txt"];
        until("dosyalar gitti", || target.tree() == all && !m.transferring());
        assert_eq!(std::fs::read(target.0.join("Klasör/alt/büyük.bin")).unwrap(), big);
        assert_eq!(std::fs::read(target.0.join("not.txt")).unwrap(), b"eski", "üstüne yazıldı");
        let note = m.take_note().unwrap_or_default();
        assert!(note.contains(&target.0.file_name().unwrap().to_string_lossy().to_string()), "{note}");

        println!("kötü adlar ve yarım dosya:");
        let put = |batch: u32, id: u32, size: u64, name: &str| {
            let mut b = vec![MSG_PUT_BEGIN];
            b.extend_from_slice(&[batch.to_be_bytes(), id.to_be_bytes()].concat());
            b.extend_from_slice(&size.to_be_bytes());
            b.extend_from_slice(&[0; 4]);
            b.extend_from_slice(&(name.len() as u16).to_be_bytes());
            b.extend_from_slice(name.as_bytes());
            m.send(b);
        };
        let data = |id: u32, d: &[u8]| m.send([&[MSG_PUT_DATA][..], &id.to_be_bytes(), d].concat());
        for (i, bad) in ["../kaçak.txt", "..\\kaçak.txt", "C:\\kaçak.txt", "/kaçak.txt", "a/../../kaçak.txt", "not.txt:kaçak", "a\0b"].iter().enumerate() {
            let id = 9000 + i as u32;
            put(77, id, 1, bad);
            data(id, b"x");
            m.send(put_end(id));
        }
        // Bildirilenden az ve çok gelen.
        put(77, 9100, 10, "az.bin");
        data(9100, b"123");
        m.send(put_end(9100));
        put(77, 9101, 2, "çok.bin");
        data(9101, b"123");
        m.send(put_end(9101));
        // Sırada en son sağlam bir dosya: öncekiler işlenmiş olur.
        put(77, 9102, 2, "con.txt");
        data(9102, b"ok");
        m.send(put_end(9102));
        until("kötü adlar reddedildi", || target.tree().contains(&"_con.txt".to_string()));
        std::fs::remove_file(target.0.join("_con.txt")).unwrap();
        assert_eq!(target.tree(), all);
        assert!(!target.0.parent().unwrap().join("kaçak.txt").exists());

        println!("vazgeçme:");
        std::fs::File::create(source.0.join("dev.bin")).unwrap().set_len(2 << 30).unwrap();
        assert!(m.send_files(vec![source.0.join("dev.bin")], 0, 0));
        until("aktarım başladı", || target.tree().iter().any(|f| f.contains(".part")) && m.pc_progress().is_some_and(|p| p.0 && p.1 > 0));
        m.pc_cancel();
        until("yarım dosya silindi", || target.tree() == all && m.pc_progress().is_none() && !m.transferring());

        println!("aktarım sürerken izin kapanınca:");
        assert!(m.send_files(vec![source.0.join("dev.bin")], 0, 0));
        until("aktarım başladı", || m.pc_progress().is_some_and(|p| p.0 && p.1 > 0));
        crate::pchost::set_sharing_allowed(false);
        until("gönderim durdu", || target.tree() == all && m.pc_progress().is_none() && !m.transferring());
        crate::pchost::set_sharing_allowed(true);
        until("izin geri geldi", || m.pc_shares());

        println!("paylaşan kendiliğinden dosya isteyemez:");
        std::fs::File::create(source.0.join("orta.bin")).unwrap().set_len(SMALL_COPY + 1).unwrap();
        board::copy(Item::Nothing);
        // Oradaki pano değişikliği önceki teklifi düşürür: önce o görülsün.
        std::thread::sleep(Duration::from_millis(300));
        m.offer_files(vec![source.0.join("orta.bin")]);
        m.prepare_paste();
        let want = || crate::pcshare::tests::send_raw(vec![0x3F]);
        want();
        want();
        std::thread::sleep(Duration::from_millis(500));
        assert!(board::content() == Item::Nothing && m.pc_progress().is_none(), "Ctrl+V olmadan dosya gitti");
        // Kullanıcı Ctrl+V'ye bastı: bir kez gider, tamamı gitmişken bir daha gitmez.
        m.pc_key(0x09, true);
        want();
        until("Ctrl+V ile gitti", || matches!(board::content(), Item::Files(_)));
        let Item::Files(first) = board::content() else { unreachable!() };
        want();
        m.pc_key(0x09, true);
        want();
        std::thread::sleep(Duration::from_millis(500));
        assert!(board::content() == Item::Files(first.clone()) && m.pc_progress().is_none(), "ikinci kez gitti");
        std::fs::remove_dir_all(first[0].parent().unwrap()).unwrap();
        // 2 GB sınırı.
        std::fs::File::create(source.0.join("çok.bin")).unwrap().set_len(LARGE_COPY + 1).unwrap();
        m.take_note();
        m.offer_files(vec![source.0.join("çok.bin")]);
        m.pc_key(0x09, true);
        want();
        until("2 GB'tan büyüğü reddedildi", || m.take_note().is_some());
        assert!(m.pc_progress().is_none());
        std::fs::remove_file(source.0.join("çok.bin")).unwrap();

        println!("kopyalanan dosyalar (buradan oraya):");
        m.offer_files(vec![source.0.join("Klasör")]);
        m.prepare_paste();
        let staged = |item: Item| if let Item::Files(f) = item { f } else { Vec::new() };
        until("karşı panoya girdi", || staged(board::content()).first().is_some_and(|f| f.ends_with("Klasör")));
        let there = staged(board::content());
        assert_eq!((there.len(), there[0].file_name().unwrap().to_str()), (1, Some("Klasör")));
        assert_eq!(std::fs::read(there[0].join("alt/büyük.bin")).unwrap(), big);
        std::fs::remove_dir_all(there[0].parent().unwrap()).unwrap();

        println!("kopyalanan dosyalar (oradan buraya):");
        // İstemci yol isteyemez: verilmemiş listeden dosya gelmez.
        m.send([&[MSG_GET][..], &0u32.to_be_bytes()].concat());
        board::copy(Item::Files(vec![source.0.join("Klasör"), source.0.join("not.txt")]));
        until("haber geldi", || m.copied() == Some((3, big.len() as u64 + 3)));
        assert!(matches!(m.pc_fetch_plan(true), Some((Fetch::Auto, 3))) && matches!(m.pc_fetch_plan(false), Some((Fetch::Wait, 3))));
        assert!(m.pc_fetch(true));
        until("liste geldi", || m.incoming_purpose() == Some(Purpose::Clip));
        m.request_dragged();
        until("dosyalar geldi", || m.shared.incoming.lock().unwrap().as_ref().is_some_and(|d| d.done == d.names.len()));
        let here = m.take_dragged();
        assert_eq!(here.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["Klasör", "not.txt"]);
        assert_eq!(std::fs::read(here[0].join("alt/büyük.bin")).unwrap(), big);
        assert!(std::fs::read_to_string(format!("{}:Zone.Identifier", here[1].display())).unwrap().contains("ZoneId=3"));
        std::fs::remove_dir_all(here[0].parent().unwrap()).unwrap();
        m.pc_received();
        // Kendiliğinden alınan 25 MB'ı geçemez; kullanıcı isteyince gelir.
        board::copy(Item::Files(vec![source.0.join("orta.bin")]));
        until("büyük kopyanın haberi geldi", || m.copied() == Some((1, SMALL_COPY + 1)));
        assert!(matches!(m.pc_fetch_plan(true), Some((Fetch::Wait, 1))) && matches!(m.pc_fetch_plan(false), Some((Fetch::Unasked, 1))));
        assert!(m.pc_fetch(true));
        until("sınırı aşan liste reddedildi", || m.copied().is_none());
        assert!(m.incoming_purpose().is_none());
        m.pc_key(0x08, true);
        board::copy(Item::Files(vec![source.0.join("orta.bin")]));
        until("Ctrl+C'ye bağlı haber geldi", || matches!(m.pc_fetch_plan(false), Some((Fetch::Asked, 1))));
        assert!(m.pc_fetch(false));
        until("liste geldi", || m.incoming_purpose() == Some(Purpose::Clip));
        m.pc_cancel();

        println!("izin kapalı:");
        crate::pchost::set_sharing_allowed(false);
        until("izin bildirildi", || !m.pc_shares());
        let before = board::content();
        m.send_clipboard(text.kind(), text.bytes().to_vec());
        put(78, 9200, 2, "izinsiz.txt");
        data(9200, b"ok");
        m.send(put_end(9200));
        std::thread::sleep(Duration::from_millis(500));
        assert!(board::content() == before && target.tree() == all, "izin kapalıyken alındı");
        board::copy(Item::Clip(Clip::Text("gizli".into())));
        std::thread::sleep(Duration::from_millis(300));
        assert!(m.take_pc_clip(true).is_none());
        crate::pchost::set_sharing_allowed(true);
        until("izin geri geldi", || m.pc_shares());
        std::thread::sleep(Duration::from_millis(200));
        assert!(m.take_pc_clip(true).is_none(), "izin yokken kopyalanan sonradan gitti");

        println!("kopan bağlantı:");
        put(79, 9300, 100, "kopan.bin");
        data(9300, b"yarim");
        until("yarım dosya açıldı", || target.tree().iter().any(|f| f.contains(".part")));
        m.disconnect();
        until("yarım dosya silindi", || target.tree() == all);
        until("oturum bitti", || crate::pchost::active_name().is_none());
        *DIRECT.lock().unwrap() = None;
        crate::pcaudio::tests::FAKE.store(false, Ordering::SeqCst);
        *crate::pcshare::tests::DROP.lock().unwrap() = None;
    }

    /// Elle: `cargo test --release --locked pc_client_reaches_the_windows_server -- --ignored --nocapture`.
    /// Gerçek `Mac::new_pc` istemcisi 127.0.0.1'deki `pchost` sunucusuna bağlanır (bulma atlanır): yeni cihaz
    /// akışında doğrulama kodunu test onaylar, OK NEW, ekran boyutu ve ilk anahtar kare (SPS); ikinci bağlantıda
    /// izin yeniden sorulur ama kod onayı istenmez; "Sorusuz" seçilince soru olmadan (OK SAME). Penceresiz;
    /// fare/klavye GÖNDERMEZ. Sunucu ekranı yakalar.
    /// Ayarlar (eşleşme anahtarı, cihaz kimliği) iki tarafta da bellekte: kayıt defterine yazılmaz.
    #[test]
    #[ignore]
    fn pc_client_reaches_the_windows_server() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let port = crate::pchost::loopback_for_tests();
        *DIRECT.lock().unwrap() = Some(port);
        let code = crate::pchost::code();
        Mac::forget_as(Kind::Pc, &code);
        crate::pchost::forget_limits_for_tests();
        println!("sunucu 127.0.0.1:{port}, kod {code}");
        assert!(!Mac::paired_as(Kind::Pc, &code));
        // Bildirimler sahipsiz (HWND 0): pencere gerekmez, iletiler yok sayılır.
        let mut m = Mac::new_pc(HWND::default());

        println!("1. bağlantı (yeni cihaz):");
        m.connect(&code);
        let seen = wait_connected(&m, Duration::from_secs(30));
        assert!(m.connected(), "bağlanılamadı: {:?}", m.state());
        assert!(seen.iter().any(|s| s.starts_with("Confirm")), "doğrulama kodu sorulmadı (OK NEW beklenirdi)");
        assert!(Mac::paired_as(Kind::Pc, &code), "OK NEW sonrası anahtar kaydedilmedi");
        assert!(!Mac::paired_as(Kind::Mac, &code), "Mac ayarına yazılmamalı");
        // Görüntü: oynatıcı yok, anahtar kare açıkça istenir.
        m.send(vec![MSG_KEYFRAME]);
        let started = Instant::now();
        while (m.screen().is_none() || FIRST_KEY.lock().unwrap().is_none()) && started.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let first = *FIRST_KEY.lock().unwrap();
        println!("  ekran {:?}, ilk anahtar kare (bayt, SPS) {:?}, {} ms", m.screen(), first, started.elapsed().as_millis());
        assert!(m.screen().is_some(), "MSG_SCREEN gelmedi");
        assert!(first.is_some_and(|f| f.1), "SPS'li anahtar kare gelmedi");
        let idle = || {
            let wait = Instant::now();
            while crate::pchost::active_name().is_some() && wait.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        m.disconnect();
        idle();

        println!("2. bağlantı (eşleşilmiş cihaz, her seferinde sorulur):");
        crate::pchost::forget_limits_for_tests();
        m.connect(&code);
        let seen = wait_connected(&m, Duration::from_secs(20));
        assert!(m.connected() && m.pc_known(), "ikinci bağlantı açılmadı: {:?}", m.state());
        assert!(!seen.iter().any(|s| s.starts_with("Confirm")), "eşleşilmiş cihazda kod onayı istendi: {seen:?}");
        m.disconnect();
        idle();

        println!("3. bağlantı (sorusuz cihaz):");
        for d in crate::pchost::trusted_devices() {
            assert!(!d.auto, "kutucuk işaretlenmeden sorusuz olmamalı");
            crate::pchost::set_auto(&d.id, true);
        }
        *FIRST_KEY.lock().unwrap() = None;
        m.connect(&code);
        let seen = wait_connected(&m, Duration::from_secs(20));
        assert!(m.connected(), "üçüncü bağlantı açılmadı: {:?}", m.state());
        assert!(!seen.iter().any(|s| s.starts_with("Waiting") || s.starts_with("Confirm")), "sorusuz cihaza soru soruldu (OK SAME beklenirdi): {seen:?}");
        println!("  OK SAME: soru sorulmadan bağlandı");
        m.disconnect();
        *DIRECT.lock().unwrap() = None;
    }

    #[test]
    fn mac_and_windows_keep_separate_pairings() {
        // Mac yolu değişmedi: ayar adları ve bağlantı noktası eskisi gibi.
        assert_eq!(key_setting(Kind::Mac, "123456"), "MacAnahtari123456");
        assert_eq!(address_setting(Kind::Mac, "123456"), "MacAdresi123456");
        assert_eq!(Kind::Mac.port(), 21130);
        // Windows bilgisayar: ayrı ayarlar ve 21131 (aynı kod iki türde karışmaz).
        assert_eq!(key_setting(Kind::Pc, "123456789"), "PcAnahtari123456789");
        assert_eq!(address_setting(Kind::Pc, "123456789"), "PcAdres123456789");
        assert_eq!(Kind::Pc.port(), crate::pchost::PORT);
        assert_ne!(key_setting(Kind::Mac, "1"), key_setting(Kind::Pc, "1"));
    }

    #[test]
    fn hello_names_follow_the_shared_rule() {
        assert_eq!(hello_name("MASAUSTU-1"), "MASAUSTU-1");
        assert_eq!(hello_name("  Ofis PC  "), "Ofis PC");
        assert_eq!(hello_name("a\u{0}b\u{1F}c\u{7F}d\u{9F}e"), "abcde");
        assert_eq!(hello_name("x\u{200B}\u{200F}\u{202A}\u{202E}\u{2060}\u{2064}\u{2066}\u{206F}\u{FEFF}y"), "xy");
        // Kurala girmeyenler kalır (U+2065, U+2028).
        assert_eq!(hello_name("a\u{2065}\u{2028}b"), "a\u{2065}\u{2028}b");
        assert_eq!(hello_name(&"ğ".repeat(70)).chars().count(), 64);
        assert_eq!(hello_name(" \u{200B} "), "Windows");
        assert_eq!(hello_name(""), "Windows");
        // Kırpma temizlikten sonra: görünmez karakterle sarılmış boşluk da gider.
        assert_eq!(hello_name("\u{FEFF} ad \u{FEFF}"), "ad");
    }

    #[test]
    fn commit_lines_bind_the_name() {
        let (id, win_pub) = ("00112233445566778899aabbccddeeff", "04ab");
        // SHA256("04ab|00112233445566778899aabbccddeeff|MASAUSTU-1") ve SHA256("04ab|00112233445566778899aabbccddeeff").
        assert_eq!(
            commit_line(id, win_pub, Some("MASAUSTU-1")).unwrap(),
            "AYNA2 COMMIT2 00112233445566778899aabbccddeeff 20f1c1683fcc3775e59ce4c2286acf5189da98260176975721c0edbb4748207d\n"
        );
        assert_eq!(
            commit_line(id, win_pub, None).unwrap(),
            "AYNA2 COMMIT 00112233445566778899aabbccddeeff cf405f772e5cfdc0d11173e355a012dc0203e80c9a84a173dfa9cc03c0848fc5\n"
        );
        // Ad değişirse özet de değişir (aradaki biri adı değiştirip doğrulama kodunu eşitleyemez).
        assert_ne!(commit_line(id, win_pub, Some("A")), commit_line(id, win_pub, Some("B")));
    }

    #[test]
    fn only_an_old_mac_gets_the_old_commit() {
        assert!(falls_back_to_commit1(Kind::Mac, false, "AYNA2 DENY"));
        assert!(falls_back_to_commit1(Kind::Mac, false, "AYNA2 DENY\r"));
        // Bir kez: eski biçim de reddedilirse yeniden denenmez.
        assert!(!falls_back_to_commit1(Kind::Mac, true, "AYNA2 DENY"));
        // Windows sunucusu hep yeni: geri düşüş yok.
        assert!(!falls_back_to_commit1(Kind::Pc, false, "AYNA2 DENY"));
        // Yalnız ilk yanıt DENY ise; HI, OFF, BUSY geri düşürmez.
        for other in ["AYNA2 HI 00 04", "AYNA2 OFF", "AYNA2 BUSY", ""] {
            assert!(!falls_back_to_commit1(Kind::Mac, false, other), "{other}");
        }
    }

    #[test]
    fn marks_only_programs() {
        let dir = std::env::temp_dir().join(format!("ayna-isaret-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zone = |name: &str| {
            let path = dir.join(name);
            std::fs::write(&path, b"x").unwrap();
            mark_program(&path);
            std::fs::read_to_string(format!("{}:Zone.Identifier", path.display())).is_ok_and(|s| s.contains("ZoneId=3"))
        };
        assert!(zone("kurulum.EXE"));
        assert!(!zone("rapor.pdf"));
        assert!(!zone("uzantisiz"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn parses_agent_reply() {
        let ip = Ipv4Addr::new(192, 168, 1, 20);
        let here = parse_here("AYNA1 HERE 123456789 21130 - Ev Mac mini\n", "123456789", ip).unwrap();
        assert_eq!(here.peer.port, 21130);
        assert_eq!(here.proof, "-");
        assert_eq!(here.peer.name, "Ev Mac mini");
        assert!(parse_here("AYNA1 HERE 999 21130 - x", "123456789", ip).is_none());
        assert_eq!(clean_name("a\u{202E}b\u{200B}c"), "abc");
    }

    #[test]
    fn mac_file_names_become_valid_windows_names() {
        let ok = |s: &str| safe_relative(s).map(|p| p.to_string_lossy().replace('\\', "/"));
        assert_eq!(ok("Klasör/not 1:2?.txt").as_deref(), Some("Klasör/not 1_2_.txt"));
        assert_eq!(ok("C:/x").as_deref(), Some("C_/x"));
        assert_eq!(ok("a\\..\\b").as_deref(), Some("a_.._b"));
        assert_eq!(ok("con.txt").as_deref(), Some("_con.txt"));
        assert_eq!(ok("son. ").as_deref(), Some("son. _"));
        for bad in ["", "/etc/passwd", "../x", "a/../b", "a//b", "a/."] {
            assert_eq!(ok(bad), None, "{bad}");
        }
        let mut seen = std::collections::HashSet::new();
        assert_eq!(distinct("A.txt".into(), &mut seen), PathBuf::from("A.txt"));
        assert_eq!(distinct("a.txt".into(), &mut seen), PathBuf::from("a (2).txt"));
    }

    #[test]
    fn maps_keys_by_position() {
        assert_eq!(mac_keycode(0x1E), Some(0x00)); // A
        assert_eq!(mac_keycode(0x1D), Some(0x37)); // Ctrl → Command
        assert_eq!(mac_keycode(0xE048), Some(0x7E)); // yukarı ok
        assert_eq!(mac_keycode(0x5D), None);
        assert_eq!(mouse_button(0, true, 1, 2), vec![MSG_MOUSE_BUTTON, 0, 1, 0, 1, 0, 2]);
    }
}
