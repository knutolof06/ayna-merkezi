//! Bu bilgisayarın ekranını aynı yerel ağdaki başka bir Ayna'ya (Windows) açan sunucu: Mac ajanının
//! (`mac-agent/Sources/main.swift`) Rust karşılığı. Protokol (AYNA2) ve kripto `src/mac.rs` istemcisiyle birebir;
//! istemci yalnız farklı bağlantı noktasını (`PORT`) kullanır.
//!
//! - Ayar `PcPaylasim` varsayılan KAPALI; kapalıyken hiçbir bağlantı noktası dinlenmez.
//! - Bulma, UDP 21131: `AYNA1 FIND <kod> <cihaz> <nonce>` → `AYNA1 HERE <kod> 21131 <imza|-> <ad>`.
//!   Biçim Mac'inkiyle aynı; karşı tarafın Windows olduğu bağlantı noktasından anlaşılır (Mac 21130).
//! - El sıkışma, TCP 21131: COMMIT2 → HI → HELLO → WAIT … `OK NEW|SAME <imza>` | DENY | OFF | BUSY.
//!   `AYNA2 COMMIT2 <cihaz> <SHA256("win-açık|cihaz|ad")>`: ad da önceden bağlanır (aradaki biri HI'yi
//!   gördükten sonra adı değiştirip doğrulama kodunu eşitleyemesin). Eski `COMMIT` reddedilir.
//!   Anahtarlar: istemci→sunucu `keys[0..32]`, sunucu→istemci `keys[32..64]`.
//! - Oturum: birincil monitör (`pccapture`) H.264 ile gider; fare ve klavye bu masaüstüne verilir. Tuşlar Mac
//!   tuş kodu olarak gelir (`mac::mac_keycode`); burada tersine çevrilir (Ctrl→Cmd çevirisi de geri döner).
//! - Oturum sürerken ekranın üst ortasında "● … görüyor" göstergesi, saat yanında simge durur (`pcnotice`).
//! - Güven politikası: eşleşilen cihaz ya her bağlantıda sorulur (varsayılan) ya da kimliğini kanıtlayınca
//!   sorusuz bağlanır (onay penceresindeki kutucuk ya da Ayarlar).
//! - Kilit ekranı ve güvenli masaüstü (UAC) oturumu düşürmez: durum `MSG_PC_STATE` ile bildirilir, girdi verilmez.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
use windows::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL, TOKEN_QUERY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::{GetCurrentInputMessageSource, IMO_HARDWARE, INPUT_MESSAGE_ORIGIN_ID, INPUT_MESSAGE_SOURCE};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE, VK_RETURN, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::crypto::{self, ct_eq, hex, unhex, Aead, EcdhKey};
use crate::i18n::{self, tf};
use crate::mac::{self, clean_name, MSG_KEY, MSG_MOUSE_BUTTON, MSG_MOUSE_MOVE, MSG_PC_STATE, MSG_SCROLL};
use crate::pccapture::{self, Capture, Encoder, Frame, PointerShape};
use crate::pcdisplay;
use crate::pcnotice;
use crate::pcshare::{self, Link, Share};
use crate::util::{self, rgb, wide};

/// UDP (bulma) ve TCP (oturum) bağlantı noktası: Mac ajanınınkiyle (21130) çakışmasın.
pub const PORT: u16 = 21131;
const ENABLED_SETTING: &str = "PcPaylasim";
const CODE_SETTING: &str = "PcKodu";
const TRUSTED_SETTING: &str = "PcGuvenilir";
const SHARING_SETTING: &str = "PcPanoDosya";

// Sunucu → istemci (mac.rs'teki adlarla).
const MSG_VIDEO: u8 = 0x01;
const MSG_SCREEN: u8 = 0x02;
const MSG_PONG: u8 = 0x03;
const MSG_BYE: u8 = 0x04;
const MSG_STATE: u8 = 0x05;
const MSG_CURSOR: u8 = 0x06;
const MSG_AGENT: u8 = 0x0E;
// İstemci → sunucu.
const MSG_KEYFRAME: u8 = 0x14;
const MSG_PING: u8 = 0x15;
const MSG_PAUSE: u8 = 0x16;
const MSG_LEAVE: u8 = 0x17;
const MSG_LOCAL_CURSOR: u8 = 0x1A;

/// COMMIT ve HELLO bu sürede gelmeli (Mac: 10 sn).
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Onay sorusunun en uzun açık kalma süresi (Mac: 2 dk; istemci zaten 90 sn'de vazgeçer).
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);
/// İstemci 2 sn'de bir yoklar; bu süre sessizlik kopma sayılır.
const IDLE_TIMEOUT: Duration = Duration::from_secs(10);
/// Gelen şifreli çerçevenin en büyük boyu (Mac ile aynı; istemcinin en büyük iletisi 60 KB'lık parça).
const MAX_IN_FRAME: usize = 65_536;
/// El sıkışma satırının en büyük boyu.
const MAX_LINE: usize = 1024;
/// Görüntünün en uzun kenarı ve kare hızı (Mac'in varsayılanı).
const MAX_EDGE: u32 = 1920;
/// Oturum bu monitörle başlar (`pccapture` sırası; 0 birincil); istemci başkasına geçebilir (`Link::monitor_index`).
const MONITOR: usize = 0;
const FPS: u32 = 60;
/// İstemci isterse ve monitör yetiyorsa.
const MAX_FPS: u32 = 120;
const FRAME_WAIT_MS: u32 = 16;
/// Ekran durunca son kare bu süre sonra bir kez daha kodlanır: istemcinin çözücüsü kareyi bir sonraki
/// kare gelene dek tutuyor, yoksa son hal ekrana çıkmazdı.
const REPEAT_AFTER: Duration = Duration::from_millis(50);
/// Gönderilmeyi bekleyen görüntü bundan fazlaysa kare atlanır (Mac `videoBacklog`, kablosuz değeri);
/// sonra kuyruk `KEY_BACKLOG`'un altına inince anahtar kareyle sürülür.
const VIDEO_BACKLOG: usize = 512_000;
const KEY_BACKLOG: usize = 128_000;
/// Güvenilen cihaz listesinin en büyük boyu (eskiler düşer).
const MAX_TRUSTED: usize = 32;
/// Yerelde "Bağlantıyı kes" denen güvenilen cihaz bu süre her bağlantıda yeniden sorulur.
const SUSPEND_FOR: Duration = Duration::from_secs(600);
/// Onay penceresinde "İzin ver" bu süre pasif (yazı yazan kullanıcı yanlışlıkla onaylamasın).
const ALLOW_DELAY_MS: u32 = 1500;
/// Ekran bu süre yakalanamazsa (kilit ya da güvenli masaüstü de değilse) karşı tarafa söylenir.
const LOST_AFTER: Duration = Duration::from_secs(3);
/// Güvenli masaüstü denetimi ve yönetici penceresi denetimi bundan sık yapılmaz.
const DESKTOP_EVERY: Duration = Duration::from_millis(200);
const ELEVATED_EVERY: Duration = Duration::from_millis(300);
/// İzlenen monitör bundan sık değişmez (her geçiş yakalamayı ve kodlayıcıyı baştan kurar).
const SWITCH_EVERY: Duration = Duration::from_millis(400);
/// "Yönetici penceresi" ipucu sürdükçe bu arayla yinelenir.
const ELEVATED_AGAIN: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------------------------
// Ayarlar (testte kayıt defteri yerine bellek: testler kullanıcının ayarlarına dokunmasın)

#[cfg(not(test))]
pub(crate) mod store {
    use windows::core::PCWSTR;

    use crate::util::{self, wide};

    pub fn text(name: &str) -> Option<String> {
        util::read_text_setting(PCWSTR(wide(name).as_ptr()))
    }

    pub fn set_text(name: &str, value: &str) -> bool {
        util::write_text_setting(PCWSTR(wide(name).as_ptr()), value)
    }

    pub fn flag(name: &str) -> bool {
        util::read_setting(PCWSTR(wide(name).as_ptr())) == Some(1)
    }

    pub fn set_flag(name: &str, on: bool) {
        util::write_setting(PCWSTR(wide(name).as_ptr()), u32::from(on))
    }
}

#[cfg(test)]
pub(crate) mod store {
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

    pub fn flag(name: &str) -> bool {
        text(name).as_deref() == Some("1")
    }

    pub fn set_flag(name: &str, on: bool) {
        set_text(name, if on { "1" } else { "0" });
    }
}

/// Zehirlenmiş kilit de kullanılır (sürüm derlemesinde panik zaten süreci bitirir).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 0 okunmadı, 1 kapalı, 2 açık (her pakette kayıt defteri okunmasın).
static ENABLED: AtomicU8 = AtomicU8::new(0);
/// Dinleyiciler bu sayı değişince durur (kapatma ya da yeniden başlatma).
static GENERATION: AtomicU32 = AtomicU32::new(0);
static LISTENING: AtomicBool = AtomicBool::new(false);
static PORT_BUSY: AtomicBool = AtomicBool::new(false);

/// "Bu bilgisayara bağlanılabilsin" açık mı.
pub fn enabled() -> bool {
    match ENABLED.load(Ordering::SeqCst) {
        2 => true,
        1 => false,
        _ => {
            let on = store::flag(ENABLED_SETTING);
            ENABLED.store(if on { 2 } else { 1 }, Ordering::SeqCst);
            on
        }
    }
}

/// Ayarı değiştirir: açılınca dinlemeye başlar, kapanınca dinleyiciler ve süren oturum biter.
pub fn set_enabled(on: bool) {
    store::set_flag(ENABLED_SETTING, on);
    ENABLED.store(if on { 2 } else { 1 }, Ordering::SeqCst);
    if on {
        launch();
    } else {
        halt();
    }
}

/// 0 okunmadı, 1 kapalı, 2 açık.
static SHARING: AtomicU8 = AtomicU8::new(0);

/// Bağlı cihazla pano ve dosya alışverişi yapılabilir mi (varsayılan açık; oturum zaten onayla açılır).
pub fn sharing_allowed() -> bool {
    match SHARING.load(Ordering::SeqCst) {
        2 => true,
        1 => false,
        _ => {
            let on = store::text(SHARING_SETTING).as_deref() != Some("0");
            SHARING.store(if on { 2 } else { 1 }, Ordering::SeqCst);
            on
        }
    }
}

/// Kapatınca süren aktarım ve pano hemen durur; bağlı cihaza bildirilir.
pub fn set_sharing_allowed(on: bool) {
    SHARING.store(if on { 2 } else { 1 }, Ordering::SeqCst);
    if !store::set_text(SHARING_SETTING, if on { "1" } else { "0" }) {
        util::log("PC paylaşımı: pano ve dosya izni kaydedilemedi.");
    }
    pcshare::permission_changed();
}

fn valid_code(c: &str) -> bool {
    c.len() == 9 && c.bytes().all(|b| b.is_ascii_digit()) && !c.starts_with('0')
}

/// Bu bilgisayarın kalıcı, rastgele 9 haneli kodu (yoksa üretilir). Rastgele sayı üretilemezse boş:
/// boş kodla hiçbir bulma isteği eşleşmez.
pub fn code() -> String {
    // Bellekte tutulur: her bulma paketinde kayıt defteri okunmasın.
    static CODE: Mutex<Option<String>> = Mutex::new(None);
    let mut cached = lock(&CODE);
    if let Some(c) = cached.as_ref() {
        return c.clone();
    }
    let c = match store::text(CODE_SETTING).filter(|c| valid_code(c)) {
        Some(c) => c,
        None => {
            let Some(bytes) = crypto::random::<8>() else { return String::new() };
            let c = (100_000_000 + u64::from_le_bytes(bytes) % 900_000_000).to_string();
            if !store::set_text(CODE_SETTING, &c) {
                util::log("PC paylaşımı: kod kaydedilemedi.");
            }
            c
        }
    };
    *cached = Some(c.clone());
    c
}

/// Bulma yanıtındaki bu bilgisayarın adı (bir kez okunur).
fn host_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        let name = clean_name(&std::env::var("COMPUTERNAME").unwrap_or_default()).trim().to_string();
        if name.is_empty() {
            "Windows".into()
        } else {
            name
        }
    })
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

// ---------------------------------------------------------------------------------------------
// Güvenilen cihazlar (`PcGuvenilir`: satır başına `<cihaz> <anahtar> <ip>[/sorusuz] <ad…>`)

/// Adresin ekinde durur: ad karşı taraftan geldiğinden politika adla karışabilecek bir yere yazılmaz. Eki olmayan
/// (eski) kayıt "her seferinde sor" okunur; eski sürüm ekli satırı atlar, yani cihazı yeniden sorar.
const AUTO_SUFFIX: &str = "/sorusuz";

#[derive(Clone, Debug, PartialEq)]
struct Trusted {
    id: String,
    token: Vec<u8>,
    ip: Ipv4Addr,
    name: String,
    /// Kimliğini kanıtlayınca sorusuz bağlanır; değilse her bağlantıda sorulur.
    auto: bool,
}

/// Bozuk satırlar atlanır (elle değiştirilmiş kayıt oturumu açtırmasın, çökertmesin).
fn parse_trusted(text: &str) -> Vec<Trusted> {
    text.lines()
        .filter_map(|line| {
            let mut p = line.splitn(4, ' ');
            let id = p.next()?;
            let token = unhex(p.next()?).filter(|t| t.len() == 32)?;
            let address = p.next()?;
            let (address, auto) = address.strip_suffix(AUTO_SUFFIX).map_or((address, false), |a| (a, true));
            let ip = address.parse().ok()?;
            if !is_hex(id, 32) {
                return None;
            }
            Some(Trusted { id: id.to_string(), token, ip, name: display_name(p.next().unwrap_or("")), auto })
        })
        .take(MAX_TRUSTED)
        .collect()
}

fn format_trusted(list: &[Trusted]) -> String {
    list.iter()
        .map(|d| format!("{} {} {}{} {}", d.id, hex(&d.token), d.ip, if d.auto { AUTO_SUFFIX } else { "" }, clean_name(&d.name).trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Kayıtlı liste DPAPI (kullanıcı kapsamı) ile şifreli: `dpapi:<onaltılık>`. Eşleşme anahtarları başka bir
/// kullanıcı hesabından ya da kayıt defteri yedeğinden okunamasın.
const DPAPI_PREFIX: &str = "dpapi:";
const DPAPI_ENTROPY: &[u8] = b"Ayna.PcGuvenilir.1";

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() > 1 << 20 {
        return None;
    }
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let entropy = CRYPT_INTEGER_BLOB { cbData: DPAPI_ENTROPY.len() as u32, pbData: DPAPI_ENTROPY.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let r = if protect {
            CryptProtectData(&input, PCWSTR::null(), Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if r.is_err() || out.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(out.pbData as _));
        Some(v)
    }
}

fn seal_trusted(list: &[Trusted]) -> Option<String> {
    if list.is_empty() {
        return Some(String::new());
    }
    dpapi(format_trusted(list).as_bytes(), true).map(|b| format!("{DPAPI_PREFIX}{}", hex(&b)))
}

/// Şifreli ya da eski (düz) kayıt; ikinci değer: düz kayıttı (şifreli yazılmalı).
fn open_trusted(text: &str) -> (Vec<Trusted>, bool) {
    match text.strip_prefix(DPAPI_PREFIX) {
        Some(h) => {
            let plain = unhex(h).and_then(|b| dpapi(&b, false)).and_then(|p| String::from_utf8(p).ok());
            if plain.is_none() {
                util::log("PC paylaşımı: güvenilen cihaz listesi çözülemedi; cihazlar yeniden sorulacak.");
            }
            (plain.map(|p| parse_trusted(&p)).unwrap_or_default(), false)
        }
        // Düz kayıt yalnız eski sürümden taşınır; eski sürümde "sorusuz" yoktu. Kayıt defterine düz satır yazan biri
        // (ör. bağlı cihaz) yeniden başlatmadan sonra sorusuz giremesin. Sınır: bu kullanıcı olarak program
        // çalıştırabilen DPAPI'yi de çağırabilir; ona karşı korumaz.
        None => (parse_trusted(text).into_iter().map(|d| Trusted { auto: false, ..d }).collect(), !text.trim().is_empty()),
    }
}

/// Bellekteki liste (her bağlantıda DPAPI çözülmesin); yalnız `save_trusted` değiştirir.
static TRUSTED_CACHE: Mutex<Option<Vec<Trusted>>> = Mutex::new(None);

fn trusted() -> Vec<Trusted> {
    if let Some(list) = lock(&TRUSTED_CACHE).as_ref() {
        return list.clone();
    }
    let (list, legacy) = store::text(TRUSTED_SETTING).map(|t| open_trusted(&t)).unwrap_or_default();
    if legacy {
        // Eski düz kayıt şifrelenip yeniden yazılır.
        save_trusted(&list);
    } else {
        *lock(&TRUSTED_CACHE) = Some(list.clone());
    }
    list
}

fn save_trusted(list: &[Trusted]) {
    *lock(&TRUSTED_CACHE) = Some(list.to_vec());
    let saved = seal_trusted(list).is_some_and(|text| store::set_text(TRUSTED_SETTING, &text));
    if !saved {
        util::log("PC paylaşımı: güvenilen cihaz listesi kaydedilemedi; uygulama yeniden açılınca cihazlar yeniden sorulacak.");
    }
}

/// Listeyi oku-değiştir-yaz tek kilit altında: o sırada unutulan bir cihaz eski kopyayla geri gelmesin.
fn edit_trusted(f: impl FnOnce(&mut Vec<Trusted>)) {
    static EDIT: Mutex<()> = Mutex::new(());
    let _one = lock(&EDIT);
    let before = trusted();
    let mut list = before.clone();
    f(&mut list);
    if list != before {
        save_trusted(&list);
    }
}

/// Cihazı (yeniden) güvenilenlere ekler; aynı kimliğin eski kaydı yenisiyle değişir.
fn remember(device: Trusted) {
    edit_trusted(|list| {
        list.retain(|d| d.id != device.id);
        list.push(device);
        let extra = list.len().saturating_sub(MAX_TRUSTED);
        list.drain(..extra);
    });
}

/// Yerelde kesilen güvenilen cihazlar: süre dolana dek SAME yerine onay sorulur.
static SUSPENDED: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

fn suspend(id: &str) {
    let mut s = lock(&SUSPENDED);
    let now = Instant::now();
    s.retain(|(i, until)| i != id && *until > now);
    s.push((id.to_string(), now + SUSPEND_FOR));
}

fn suspended(id: &str) -> bool {
    let mut s = lock(&SUSPENDED);
    let now = Instant::now();
    s.retain(|(_, until)| *until > now);
    s.iter().any(|(i, _)| i == id)
}

/// Ayarlar'da gösterilen güvenilen cihaz.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// Son bağlandığı adres.
    pub ip: String,
    /// Sorusuz bağlanır (değilse her seferinde sorulur).
    pub auto: bool,
}

pub fn trusted_devices() -> Vec<Device> {
    trusted().into_iter().map(|d| Device { id: d.id, name: d.name, ip: d.ip.to_string(), auto: d.auto }).collect()
}

/// Güvenilen cihazın politikası: sorusuz mu, her seferinde mi sorulsun. Süren oturuma dokunmaz.
pub fn set_auto(id: &str, auto: bool) {
    edit_trusted(|list| {
        if let Some(d) = list.iter_mut().find(|d| d.id == id) {
            d.auto = auto;
        }
    });
}

/// Soru sorulmadan açılır mı: cihaz kimliğini (256 bit anahtarla HMAC) kanıtladı, "Sorusuz" seçili ve yerelde yeni
/// kesilmedi. Adres değişmesi sormaya yol açmaz.
fn connects_silently(known: Option<&Trusted>, authenticated: bool, suspended: bool) -> bool {
    authenticated && !suspended && known.is_some_and(|k| k.auto)
}

/// Cihazın güvenini kaldırır; bağlıysa oturumu da biter.
pub fn forget(id: &str) {
    edit_trusted(|list| list.retain(|d| d.id != id));
    if let Some(a) = lock(&ACTIVE).as_ref().filter(|a| a.id == id) {
        a.stop.store(true, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------------------------
// Yerel ağ

fn is_private(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

/// (ağ adresi, maske), ana bilgisayar sırasında.
fn in_subnets(ip: Ipv4Addr, nets: &[(u32, u32)]) -> bool {
    let v = u32::from(ip);
    nets.iter().any(|&(net, mask)| mask != 0 && v & mask == net)
}

/// Bu bilgisayarın IPv4 alt ağları (geri döngü hariç).
fn local_subnets() -> Vec<(u32, u32)> {
    use windows::Win32::NetworkManagement::IpHelper::{GetIpAddrTable, MIB_IPADDRROW_XP, MIB_IPADDRTABLE};
    let mut out = Vec::new();
    unsafe {
        let mut size = 0u32;
        let _ = GetIpAddrTable(None, &mut size, BOOL::from(false));
        // Arada bağdaştırıcı eklenirse boyut büyür: birkaç kez denenir.
        for _ in 0..3 {
            if size < 4 || size > 1 << 20 {
                return out;
            }
            // u64 tampon: tablo hizalı olsun.
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let table = buf.as_mut_ptr() as *mut MIB_IPADDRTABLE;
            let mut got = (buf.len() * 8) as u32;
            match GetIpAddrTable(Some(table), &mut got, BOOL::from(false)) {
                0 => {
                    let room = (buf.len() * 8 - 4) / std::mem::size_of::<MIB_IPADDRROW_XP>();
                    let n = ((*table).dwNumEntries as usize).min(room);
                    let rows = std::slice::from_raw_parts((*table).table.as_ptr(), n);
                    for r in rows {
                        let addr = u32::from(Ipv4Addr::from(r.dwAddr.to_ne_bytes()));
                        let mask = u32::from(Ipv4Addr::from(r.dwMask.to_ne_bytes()));
                        if addr >> 24 != 127 && addr != 0 && mask != 0 {
                            out.push((addr & mask, mask));
                        }
                    }
                    return out;
                }
                _ => size = got.max(size + 256),
            }
        }
    }
    out
}

/// Yalnız bu bilgisayarın kendi alt ağlarındaki özel adresler (Mac `isLocalPeer`). Testte geri döngü de.
fn is_local_peer(ip: Ipv4Addr) -> bool {
    if cfg!(test) && ip.is_loopback() {
        return true;
    }
    if !is_private(ip) {
        return false;
    }
    // Alt ağlar 5 sn önbellekte: paket yağmurunda her pakette bağdaştırıcı tablosu okunmasın.
    static NETS: Mutex<Option<(Instant, Vec<(u32, u32)>)>> = Mutex::new(None);
    let mut nets = lock(&NETS);
    if nets.as_ref().map_or(true, |(at, _)| at.elapsed() > Duration::from_secs(5)) {
        *nets = Some((Instant::now(), local_subnets()));
    }
    nets.as_ref().is_some_and(|(_, n)| in_subnets(ip, n))
}

/// Adres başına günlük satırı sınırı (dakikada 5): ağdaki biri günlüğü doldurmasın.
fn log_peer(ip: Ipv4Addr, msg: &str) {
    static SEEN: Mutex<Vec<(Ipv4Addr, Instant, u32)>> = Mutex::new(Vec::new());
    let now = Instant::now();
    let allowed = {
        let mut s = lock(&SEEN);
        s.retain(|(_, at, _)| now.saturating_duration_since(*at) < MINUTE);
        if let Some(e) = s.iter_mut().find(|(a, _, _)| *a == ip) {
            e.2 += 1;
            e.2 <= 5
        } else if s.len() < 256 {
            s.push((ip, now, 1));
            true
        } else {
            false
        }
    };
    if allowed {
        util::log(msg);
    }
}

// ---------------------------------------------------------------------------------------------
// Sınırlar

/// El sıkışma ve onay sorusu sınırları (Mac `allowHandshake`, `mayAsk`): doğrulama kodunu denenerek
/// eşitlemeye, soru yağdırmaya ve yük bindirmeye karşı.
#[derive(Default)]
struct Limits {
    accepts: Vec<(Instant, Ipv4Addr)>,
    handshakes: Vec<(Instant, Ipv4Addr)>,
    denied: HashMap<Ipv4Addr, Instant>,
    prompts: Vec<Instant>,
    asking: bool,
}

const MINUTE: Duration = Duration::from_secs(60);
const TEN_MINUTES: Duration = Duration::from_secs(600);

impl Limits {
    /// TCP kabulü, COMMIT beklenmeden: adres başına dakikada 10, toplam dakikada 60 bağlantı.
    fn allow_accept(&mut self, ip: Ipv4Addr, now: Instant) -> bool {
        self.accepts.retain(|(t, _)| now.saturating_duration_since(*t) < MINUTE);
        if self.accepts.len() >= 60 || self.accepts.iter().filter(|(_, a)| *a == ip).count() >= 10 {
            return false;
        }
        self.accepts.push((now, ip));
        true
    }

    /// Adres başına dakikada 5, toplam dakikada 20 el sıkışma.
    fn allow_handshake(&mut self, ip: Ipv4Addr, now: Instant) -> bool {
        self.handshakes.retain(|(t, _)| now.saturating_duration_since(*t) < MINUTE);
        if self.handshakes.len() >= 20 || self.handshakes.iter().filter(|(_, a)| *a == ip).count() >= 5 {
            return false;
        }
        self.handshakes.push((now, ip));
        true
    }

    /// Başarılı bağlantı sınıra sayılmaz (Wi-Fi kopup duran bilgisayar "meşgul" yanıtı almasın).
    fn session_started(&mut self, ip: Ipv4Addr) {
        if let Some(i) = self.handshakes.iter().rposition(|(_, a)| *a == ip) {
            self.handshakes.remove(i);
        }
    }

    /// Aynı anda tek soru; reddedilen adres 10 dk sorulmaz; sorular arası en az 10 sn, 10 dk'da en çok 6.
    fn may_ask(&mut self, ip: Ipv4Addr, now: Instant) -> bool {
        self.denied.retain(|_, until| *until > now);
        self.prompts.retain(|t| now.saturating_duration_since(*t) < TEN_MINUTES);
        if self.asking || self.denied.contains_key(&ip) {
            return false;
        }
        if self.prompts.last().is_some_and(|t| now.saturating_duration_since(*t) < Duration::from_secs(10)) {
            return false;
        }
        if self.prompts.len() >= 6 {
            return false;
        }
        self.asking = true;
        self.prompts.push(now);
        true
    }

    /// Kullanıcı bu adresi son 10 dk içinde reddetti.
    fn refused(&self, ip: Ipv4Addr, now: Instant) -> bool {
        self.denied.get(&ip).is_some_and(|until| *until > now)
    }

    /// Soru kapandı; kullanıcı açıkça reddettiyse adres 10 dk sorulmaz.
    fn asked(&mut self, ip: Ipv4Addr, denied: bool, now: Instant) {
        self.asking = false;
        if denied {
            self.denied.insert(ip, now + TEN_MINUTES);
        }
    }
}

fn limits() -> MutexGuard<'static, Limits> {
    static L: OnceLock<Mutex<Limits>> = OnceLock::new();
    lock(L.get_or_init(|| Mutex::new(Limits::default())))
}

/// Açık bağlantılar: adres başına en çok 2, el sıkışmada bekleyen en çok 8 (Mac `accept`).
#[derive(Default)]
struct Conns {
    by_ip: HashMap<Ipv4Addr, u32>,
    pending: usize,
}

fn conns() -> MutexGuard<'static, Conns> {
    static C: OnceLock<Mutex<Conns>> = OnceLock::new();
    lock(C.get_or_init(|| Mutex::new(Conns::default())))
}

struct ConnGuard {
    ip: Ipv4Addr,
    pending: bool,
}

fn admit(ip: Ipv4Addr) -> Option<ConnGuard> {
    let mut c = conns();
    let n = c.by_ip.get(&ip).copied().unwrap_or(0);
    if n >= 2 || c.pending >= 8 {
        return None;
    }
    c.by_ip.insert(ip, n + 1);
    c.pending += 1;
    Some(ConnGuard { ip, pending: true })
}

impl ConnGuard {
    /// El sıkışma bitti: bekleyenlerden çıkar (adres sayımı oturum boyunca sürer).
    fn promote(&mut self) {
        if std::mem::take(&mut self.pending) {
            let mut c = conns();
            c.pending = c.pending.saturating_sub(1);
        }
    }
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        let mut c = conns();
        if self.pending {
            c.pending = c.pending.saturating_sub(1);
        }
        if let Some(n) = c.by_ip.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                c.by_ip.remove(&self.ip);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Etkin oturum

struct Active {
    serial: u64,
    id: String,
    name: String,
    stop: Arc<AtomicBool>,
    since: Instant,
}

/// Bu bilgisayarı gören cihaz (`pcnotice` için).
#[derive(Clone, Debug)]
pub struct Viewer {
    pub serial: u64,
    pub id: String,
    pub name: String,
    pub since: Instant,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// Aynı anda tek oturum; yalnız kimliğini kanıtlayan aynı cihaz (ağ kopup geri geldi) eskisini devralır.
fn may_start(id: &str, authenticated: bool) -> bool {
    match &*lock(&ACTIVE) {
        None => true,
        Some(a) => authenticated && a.id == id,
    }
}

/// Oturumu kaydeder. `may_start`, ayar ve dinleyici kuşağı aynı kilit altında denetlenir (arada ayar kapanır
/// ya da başka oturum açılırsa yarış olmasın). Ardından gösterge (hap) gösterilir; arayüz iş parçacığı göstermeyi teyit
/// etmezse oturum açılmaz (uyarısız kontrol olmasın). Hata: istemciye gidecek yanıt.
fn activate(id: &str, name: &str, authenticated: bool, gen: u32) -> Result<(u64, Arc<AtomicBool>), &'static str> {
    let stop = Arc::new(AtomicBool::new(false));
    let serial = SERIAL.fetch_add(1, Ordering::SeqCst) + 1;
    {
        let mut a = lock(&ACTIVE);
        if !live(gen) || !enabled() {
            return Err("AYNA2 OFF");
        }
        if a.as_ref().is_some_and(|x| !(authenticated && x.id == id)) {
            return Err("AYNA2 BUSY");
        }
        // Aynı cihaz yeniden bağlandı: eski oturum biter.
        if let Some(old) = a.replace(Active { serial, id: id.to_string(), name: name.to_string(), stop: stop.clone(), since: Instant::now() }) {
            old.stop.store(true, Ordering::SeqCst);
        }
    }
    if !indicator_confirmed(serial) {
        util::log("PC paylaşımı: gösterge gösterilemedi; oturum açılmadı.");
        deactivate(serial);
        return Err("AYNA2 OFF");
    }
    Ok((serial, stop))
}

/// Göstergeyi yakalanacak monitörde gösterttirir ve göründüğünü bekler.
fn indicator_confirmed(serial: u64) -> bool {
    #[cfg(test)]
    match INDICATOR.load(Ordering::SeqCst) {
        1 => return true,
        2 => return false,
        _ => {}
    }
    if let Some(r) = captured_monitor() {
        pcnotice::set_monitor(r);
    }
    pcnotice::confirmed(serial)
}

/// Yakalanacak monitörün yeri.
fn captured_monitor() -> Option<RECT> {
    pccapture::monitors().ok()?.into_iter().nth(MONITOR).map(|m| m.rect)
}

/// Oturum kaydını (hâlâ bu oturumunsa) kaldırır, göstergeyi ve simgeyi indirir.
fn deactivate(serial: u64) {
    {
        let mut a = lock(&ACTIVE);
        if a.as_ref().is_some_and(|a| a.serial == serial) {
            *a = None;
        }
    }
    pcnotice::ended();
}

/// Bu bilgisayardaki kullanıcı oturumu kesti: o cihaz 10 dk boyunca kimliğini kanıtlasa, "Sorusuz" olsa da
/// yeniden sorulur.
pub fn disconnect() {
    if let Some(a) = lock(&ACTIVE).as_ref() {
        suspend(&a.id);
        a.stop.store(true, Ordering::SeqCst);
    }
}

/// Ayar kapanınca: cihaz askıya alınmadan oturum biter.
fn stop_active() {
    if let Some(a) = lock(&ACTIVE).as_ref() {
        a.stop.store(true, Ordering::SeqCst);
    }
}

/// Göstergesi kaybolan oturum biter (hâlâ oysa).
pub fn stop_viewer(serial: u64) {
    if let Some(a) = lock(&ACTIVE).as_ref().filter(|a| a.serial == serial) {
        a.stop.store(true, Ordering::SeqCst);
    }
}

pub fn viewer() -> Option<Viewer> {
    lock(&ACTIVE).as_ref().map(|a| Viewer { serial: a.serial, id: a.id.clone(), name: a.name.clone(), since: a.since })
}

/// İşlenen fare iletisini bu bilgisayara bağlı olan karşı taraf mı üretti: kendi onayını ya da sorusuz bağlanmayı
/// kendisi veremesin. Biri bağlıyken açıkça donanımdan gelmeyen her tıklama uzaktan sayılır.
pub fn clicked_remotely() -> bool {
    let mut source = INPUT_MESSAGE_SOURCE::default();
    let known = unsafe { GetCurrentInputMessageSource(&mut source) }.is_ok();
    remote_click(viewer().is_some(), known.then_some(source.originId))
}

fn remote_click(watched: bool, origin: Option<INPUT_MESSAGE_ORIGIN_ID>) -> bool {
    watched && origin != Some(IMO_HARDWARE)
}

/// Bağlı cihazın adı.
pub fn active_name() -> Option<String> {
    lock(&ACTIVE).as_ref().map(|a| a.name.clone())
}

// ---------------------------------------------------------------------------------------------
// Başlatma

/// Arayüz iş parçacığında, uygulama açılırken: gösterge kurulur; ayar açıksa dinlemeye başlanır.
pub fn start() {
    pcnotice::create();
    crate::pcaudio::restore(false);
    if enabled() {
        launch();
    }
}

/// Paylaşım açık ama kimse bağlanamıyorsa nedeni (Ayarlar kartı için).
pub fn problem() -> Option<String> {
    if !enabled() {
        None
    } else if !pcnotice::ready() {
        Some(
            i18n::t(
                "Ekran göstergesi kurulamadı; kimse bağlanamaz. Ayna'yı yeniden başlatın.",
                "The on-screen indicator could not be set up; no one can connect. Restart Ayna.",
            )
            .into(),
        )
    } else if PORT_BUSY.load(Ordering::SeqCst) {
        Some(tf(
            "{} numaralı bağlantı noktası başka bir programda; kimse bağlanamaz.",
            "Port {} is used by another program; no one can connect.",
            &[&PORT],
        ))
    } else {
        None
    }
}

fn live(gen: u32) -> bool {
    GENERATION.load(Ordering::SeqCst) == gen
}

fn launch() {
    if LISTENING.swap(true, Ordering::SeqCst) {
        return;
    }
    let gen = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || discovery_loop(gen));
    std::thread::spawn(move || {
        let mut logged = false;
        let listener = loop {
            if !live(gen) {
                return;
            }
            match TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT))) {
                Ok(l) => break l,
                Err(e) => {
                    PORT_BUSY.store(true, Ordering::SeqCst);
                    if !std::mem::replace(&mut logged, true) {
                        util::log(&format!("PC paylaşımı: TCP {PORT} açılamadı ({e}); yeniden denenecek."));
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        };
        PORT_BUSY.store(false, Ordering::SeqCst);
        util::log(&format!("PC paylaşımı açık: TCP/UDP {PORT}."));
        serve(listener, gen);
    });
}

fn halt() {
    LISTENING.store(false, Ordering::SeqCst);
    GENERATION.fetch_add(1, Ordering::SeqCst);
    stop_active();
    util::log("PC paylaşımı kapandı.");
}

// ---------------------------------------------------------------------------------------------
// Bulma

/// `AYNA1 FIND <kod> <cihaz> <nonce>` → `AYNA1 HERE <kod> <port> <imza|-> <ad>`. Güvenilen cihaza giden
/// yanıt onun anahtarıyla imzalanır: HMAC(anahtar, "here|kod|nonce|port|ad") (mac.rs `discover` doğrular).
fn here_reply(msg: &str, code: &str, name: &str, token: impl Fn(&str) -> Option<Vec<u8>>) -> Option<String> {
    let parts: Vec<&str> = msg.trim().split(' ').filter(|p| !p.is_empty()).collect();
    let ["AYNA1", "FIND", c, id, nonce] = parts.as_slice() else { return None };
    if !valid_code(code) || *c != code || !is_hex(id, 32) || !is_hex(nonce, 32) {
        return None;
    }
    let signed = format!("here|{code}|{nonce}|{PORT}|{name}");
    let proof = token(id).and_then(|k| crypto::hmac(&k, signed.as_bytes())).map_or_else(|| "-".to_string(), |h| hex(&h));
    Some(format!("AYNA1 HERE {code} {PORT} {proof} {name}"))
}

/// `AYNA1 FIND <9> <32> <32>` = 86 bayt; sonda satır sonu ya da boşluk olabilir.
const FIND_LEN: std::ops::RangeInclusive<usize> = 86..=90;

fn discovery_loop(gen: u32) {
    let mut logged = false;
    let socket = loop {
        if !live(gen) {
            return;
        }
        match UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT))) {
            Ok(s) => break s,
            Err(e) => {
                if !std::mem::replace(&mut logged, true) {
                    util::log(&format!("PC paylaşımı: UDP {PORT} açılamadı ({e}); yeniden denenecek."));
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 512];
    while live(gen) {
        // Hata (zaman aşımı, ICMP'den gelen "bağlantı sıfırlandı") yok sayılır.
        let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
        let SocketAddr::V4(from4) = from else { continue };
        // Ucuz ön denetim (boy, önek, yerel alt ağ önbellekte); kod ve ad bellekte, imza yalnız eşleşen
        // ve güvenilen cihaza.
        let data = &buf[..n.min(buf.len())];
        if !(FIND_LEN.contains(&data.len()) && data.starts_with(b"AYNA1 FIND ")) || !is_local_peer(*from4.ip()) {
            continue;
        }
        let Ok(msg) = std::str::from_utf8(data) else { continue };
        if let Some(reply) = here_reply(msg, &code(), host_name(), |id| trusted().into_iter().find(|d| d.id == id).map(|d| d.token)) {
            let _ = socket.send_to(reply.as_bytes(), from);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// El sıkışma

#[derive(Debug, PartialEq)]
struct Commit {
    id: String,
    hash: String,
}

/// `AYNA2 COMMIT2 <cihaz 32 hex> <SHA256(win-açık|cihaz|ad) 64 hex>`. Adı bağlamayan eski `COMMIT` kabul
/// edilmez (doğrulama kodu adla eşitlenebiliyordu).
fn parse_commit(line: &str) -> Option<Commit> {
    let parts: Vec<&str> = line.split(' ').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        ["AYNA2", "COMMIT2", id, hash] if is_hex(id, 32) && is_hex(hash, 64) => Some(Commit { id: id.to_string(), hash: hash.to_string() }),
        _ => None,
    }
}

/// COMMIT2 özeti: `SHA256("{win_pub}|{id}|{name}")`, onaltılık küçük harf.
fn commit_digest(win_pub: &str, id: &str, name: &str) -> Option<String> {
    crypto::sha256(format!("{win_pub}|{id}|{name}").as_bytes()).map(|h| hex(&h))
}

/// HELLO'daki ham ad (Mac ajanıyla aynı kural): en çok 64 karakter; denetim, görünmez ve yön değiştiren
/// karakter yok. İstemci adı bu kurala göre temizleyip gönderir.
fn valid_hello_name(name: &str) -> bool {
    name.chars().count() <= 64
        && !name.chars().any(|c| {
            matches!(c as u32, 0x00..=0x1F | 0x7F..=0x9F | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF)
        })
}

#[derive(Debug, PartialEq)]
struct Hello {
    id: String,
    proof: String,
    win_pub: String,
    /// İstemcinin gönderdiği ad, olduğu gibi (T'ye bu girer).
    raw_name: String,
}

/// `AYNA2 HELLO <cihaz> <imza|-> <açık anahtar 130 hex> <ad…>`.
fn parse_hello(line: &str) -> Option<Hello> {
    let mut p = line.splitn(6, ' ');
    let (Some("AYNA2"), Some("HELLO"), Some(id), Some(proof), Some(win_pub)) = (p.next(), p.next(), p.next(), p.next(), p.next()) else {
        return None;
    };
    let raw_name = p.next().unwrap_or("");
    if !is_hex(id, 32) || !is_hex(win_pub, 130) || proof.is_empty() || proof.len() > 128 || !valid_hello_name(raw_name) {
        return None;
    }
    Some(Hello { id: id.into(), proof: proof.into(), win_pub: win_pub.into(), raw_name: raw_name.into() })
}

/// HKDF bağlamı: T = `AYNA2|nonce|sunucu-anahtar|istemci-anahtar|cihaz|ad`.
fn transcript(nonce: &str, host_pub: &str, hello: &Hello) -> String {
    format!("AYNA2|{nonce}|{host_pub}|{}|{}|{}", hello.win_pub, hello.id, hello.raw_name)
}

fn derive(shared: &[u8], t: &str, info: &str, n: usize) -> Option<Vec<u8>> {
    crypto::hkdf(shared, &[], format!("{info}|{t}").as_bytes(), n)
}

/// 6 haneli doğrulama kodu ("123 456"); iki ekranda aynı çıkar.
fn sas_code(bytes: &[u8]) -> Option<String> {
    let b: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    let n = u32::from_be_bytes(b) % 1_000_000;
    Some(format!("{:03} {:03}", n / 1000, n % 1000))
}

fn proof(key: &[u8], msg: &str) -> Option<String> {
    crypto::hmac(key, msg.as_bytes()).map(|h| hex(&h))
}

/// Sabit sürede karşılaştırma; HMAC hesaplanamazsa eşleşme yok sayılır.
fn proof_matches(key: &[u8], msg: &str, given: &str) -> bool {
    match (unhex(given), crypto::hmac(key, msg.as_bytes())) {
        (Some(g), Some(e)) => ct_eq(&g, &e),
        _ => false,
    }
}

/// Gösterilen ad. El sıkışmanın kabul ettiği ad değişmez (Mac ajanı ve istemciyle ortak kural); yalnız görünmeyen
/// karakterler gösterilmez, başka bir adın taklidi ya da boş görünen ad çıkmasın.
fn display_name(raw: &str) -> String {
    let visible: String = raw.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|&c| !crate::pcfiles::invisible(c)).collect();
    let n = clean_name(&visible).split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        "Windows".into()
    } else {
        n
    }
}

/// Tek satır: en çok `MAX_LINE` bayt, `deadline`'a dek.
fn read_line(reader: &mut BufReader<TcpStream>, deadline: Instant) -> Option<String> {
    use std::io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    let mut line = Vec::new();
    loop {
        if Instant::now() > deadline {
            return None;
        }
        let room = MAX_LINE.saturating_sub(line.len());
        if room == 0 {
            return None;
        }
        match reader.by_ref().take(room as u64).read_until(b'\n', &mut line) {
            Ok(0) => return None,
            Ok(_) if line.last() == Some(&b'\n') => {
                line.pop();
                return String::from_utf8(line).ok();
            }
            Ok(_) => continue,
            Err(e) if matches!(e.kind(), WouldBlock | TimedOut | Interrupted) => continue,
            Err(_) => return None,
        }
    }
}

fn send_line(w: &mut TcpStream, s: &str) -> Result<(), String> {
    w.write_all(format!("{s}\n").as_bytes()).map_err(|e| e.to_string())
}

/// Onaylanan (ve `ACTIVE`'e kaydedilip göstergesi gösterilen) oturum.
struct Granted {
    name: String,
    ip: Ipv4Addr,
    rx: Vec<u8>,
    tx: Vec<u8>,
    serial: u64,
    stop: Arc<AtomicBool>,
}

fn refuse(w: &mut TcpStream, reply: &str, why: &str) -> Result<Granted, String> {
    let _ = send_line(w, reply);
    Err(why.to_string())
}

fn handshake(reader: &mut BufReader<TcpStream>, writer: &mut TcpStream, ip: Ipv4Addr, gen: u32) -> Result<Granted, String> {
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let line = read_line(reader, deadline).ok_or("COMMIT2 gelmedi")?;
    let Some(commit) = parse_commit(&line) else { return refuse(writer, "AYNA2 DENY", "geçersiz ya da eski COMMIT") };
    if !limits().allow_handshake(ip, Instant::now()) {
        return refuse(writer, "AYNA2 BUSY", "el sıkışma sınırı aşıldı");
    }
    let ecdh = EcdhKey::generate().ok_or("anahtar üretilemedi")?;
    let host_pub = hex(&ecdh.public_x963().ok_or("anahtar üretilemedi")?);
    let nonce = hex(&crypto::random::<16>().ok_or("rastgele sayı yok")?);
    send_line(writer, &format!("AYNA2 HI {nonce} {host_pub}"))?;

    let line = read_line(reader, deadline).ok_or("HELLO gelmedi")?;
    let Some(hello) = parse_hello(&line) else { return refuse(writer, "AYNA2 DENY", "geçersiz HELLO ya da ad") };
    // Açılan anahtar ve ad, el sıkışmanın başında bağlanılanla aynı olmalı (doğrulama kodu anahtar ya da ad
    // denenerek eşitlenemesin).
    let expected = commit_digest(&hello.win_pub, &hello.id, &hello.raw_name);
    if hello.id != commit.id || !expected.is_some_and(|e| ct_eq(e.as_bytes(), commit.hash.as_bytes())) {
        return refuse(writer, "AYNA2 DENY", "COMMIT ile HELLO uyuşmuyor");
    }
    // İstemci onaydan önce başka bir şey göndermez.
    if !reader.buffer().is_empty() {
        return refuse(writer, "AYNA2 DENY", "onaydan önce veri geldi");
    }
    let Some(shared) = unhex(&hello.win_pub).and_then(|k| ecdh.agree(&k)) else {
        return refuse(writer, "AYNA2 DENY", "geçersiz açık anahtar");
    };
    let t = transcript(&nonce, &host_pub, &hello);
    let keys = derive(&shared, &t, "keys", 64).ok_or("anahtar türetilemedi")?;
    let sas = derive(&shared, &t, "sas", 4).and_then(|b| sas_code(&b)).ok_or("anahtar türetilemedi")?;
    if !live(gen) || !enabled() {
        return refuse(writer, "AYNA2 OFF", "paylaşım kapalı");
    }

    let name = display_name(&hello.raw_name);
    let known = trusted().into_iter().find(|d| d.id == hello.id);
    let hello_msg = format!("hello|{t}");
    let authenticated = known.as_ref().is_some_and(|k| proof_matches(&k.token, &hello_msg, &hello.proof));
    if !may_start(&hello.id, authenticated) {
        return refuse(writer, "AYNA2 BUSY", "başka oturum sürüyor");
    }
    let silent = connects_silently(known.as_ref(), authenticated, suspended(&hello.id));
    let mut upgrade = false;
    let (token, kind) = match &known {
        Some(k) if silent => {
            util::log(&format!("PC paylaşımı: {name} ({ip}) sorusuz bağlanıyor (güvenilen cihaz)."));
            (k.token.clone(), "SAME")
        }
        _ => {
            send_line(writer, "AYNA2 WAIT")?;
            let twin = !authenticated && trusted().iter().any(|d| d.id != hello.id && d.name.to_lowercase() == name.to_lowercase());
            let ask = Ask { name: name.clone(), ip, id: hello.id.clone(), sas, known: known.clone(), authenticated, twin };
            let auto = match ask_user(&ask, writer, gen) {
                Answer::Allow { trust } => trust,
                // Sık soruldu: kimliğini kanıtlayan cihaz (Wi-Fi kopup geldi) reddedilmiş sayılmaz, az sonra yine dener.
                Answer::Later if authenticated => return refuse(writer, "AYNA2 BUSY", "soru sınırı; yeniden denenecek"),
                Answer::Later | Answer::Deny => return refuse(writer, "AYNA2 DENY", "onay verilmedi"),
            };
            let token = match (&known, authenticated) {
                (Some(k), true) => k.token.clone(),
                _ => derive(&shared, &t, "token", 32).ok_or("anahtar türetilemedi")?,
            };
            // "Sorusuz" yalnız oturum gerçekten açılınca yazılır; o ana dek "her seferinde sor".
            remember(Trusted { id: hello.id.clone(), token: token.clone(), ip, name: name.clone(), auto: false });
            upgrade = auto;
            (token, if authenticated { "SAME" } else { "NEW" })
        }
    };
    let ok = proof(&token, &format!("ok|{t}")).ok_or("imza hesaplanamadı")?;
    let (serial, stop) = match activate(&hello.id, &name, authenticated, gen) {
        Ok(a) => a,
        Err(reply) => return refuse(writer, reply, "oturum açılamadı (meşgul, kapalı ya da gösterge yok)"),
    };
    // Arada unutulan (ya da sorusuzluğu kaldırılan, yerelde kesilen) cihaz içeri girmesin: `forget` önce listeyi
    // yazar sonra etkin oturumu durdurur, burada önce oturum kaydedilir sonra listeye bakılır.
    let now = trusted().into_iter().find(|d| d.id == hello.id);
    if now.is_none() || (silent && !connects_silently(now.as_ref(), true, suspended(&hello.id))) {
        deactivate(serial);
        return refuse(writer, "AYNA2 DENY", "güven bu sırada kaldırıldı");
    }
    if silent {
        // Ayarlar'da son adres ve ad görünsün.
        edit_trusted(|list| {
            if let Some(d) = list.iter_mut().find(|d| d.id == hello.id) {
                d.ip = ip;
                d.name = name.clone();
            }
        });
    }
    if let Err(e) = send_line(writer, &format!("AYNA2 OK {kind} {ok}")) {
        deactivate(serial);
        return Err(e);
    }
    if upgrade {
        // "Bir daha sorma" denildi: önceki "Bağlantıyı kes" de artık beklemez.
        set_auto(&hello.id, true);
        lock(&SUSPENDED).retain(|(i, _)| *i != hello.id);
    }
    Ok(Granted { name, ip, rx: keys[..32].to_vec(), tx: keys[32..64].to_vec(), serial, stop })
}

// ---------------------------------------------------------------------------------------------
// Onay sorusu

struct Ask {
    name: String,
    ip: Ipv4Addr,
    id: String,
    sas: String,
    known: Option<Trusted>,
    authenticated: bool,
    /// Kimliği kanıtlanmadı ve adı, güvenilen başka bir cihazınkiyle aynı.
    twin: bool,
}

enum Answer {
    /// `trust`: "Bu cihaza güven, bir daha sorma" işaretlendi.
    Allow { trust: bool },
    Deny,
    /// Sorulmadı: soru sınırı.
    Later,
}

/// Testte soru sorulmadan onaylanır (`cfg(test)` dışında yok); `TRUST`: kutucuk işaretli sayılır.
#[cfg(test)]
static AUTO_APPROVE: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static TRUST: AtomicBool = AtomicBool::new(false);
/// Testte göstergenin yanıtı: 0 gerçek, 1 göründü, 2 gösterilemedi.
#[cfg(test)]
static INDICATOR: AtomicU8 = AtomicU8::new(0);

/// Yalnız testte (istemcinin uçtan uca testi, `mac.rs`): sunucu 127.0.0.1'de açılır; onay ve gösterge teyidi
/// kendiliğinden, ayarlar bellekte (`store`; kayıt defterine yazılmaz). Bağlantı noktası döner.
#[cfg(test)]
pub(crate) fn loopback_for_tests() -> u16 {
    store::set_flag(ENABLED_SETTING, true);
    ENABLED.store(2, Ordering::SeqCst);
    AUTO_APPROVE.store(true, Ordering::SeqCst);
    INDICATOR.store(1, Ordering::SeqCst);
    let listener = TcpListener::bind("127.0.0.1:0").expect("127.0.0.1'de dinlenemedi");
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let gen = GENERATION.load(Ordering::SeqCst);
    std::thread::spawn(move || serve(listener, gen));
    port
}

/// Sorular arası süre testte beklenmez.
#[cfg(test)]
pub(crate) fn forget_limits_for_tests() {
    *limits() = Limits::default();
}

/// Bağlantı kapandı ya da istemci onaydan önce veri gönderdi mi (Mac: o zaman kapatır).
fn peer_gone(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let mut b = [0u8; 1];
    let gone = match stream.peek(&mut b) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
    };
    let _ = stream.set_nonblocking(false);
    gone
}

/// Sorusuz bağlanmayan her cihaz için bu bilgisayarda sorar. Soru ayrı iş parçacığında (kendi ileti döngüsüyle)
/// açılır; bağlantı koparsa ya da süre dolarsa kapatılır.
fn ask_user(ask: &Ask, stream: &TcpStream, gen: u32) -> Answer {
    {
        let (mut l, now) = (limits(), Instant::now());
        if !l.may_ask(ask.ip, now) {
            let refused = l.refused(ask.ip, now);
            drop(l);
            log_peer(ask.ip, &format!("PC paylaşımı: {} için soru sınırı (reddedildi ya da sık soruldu).", ask.ip));
            return if refused { Answer::Deny } else { Answer::Later };
        }
    }
    #[cfg(test)]
    if AUTO_APPROVE.load(Ordering::SeqCst) {
        limits().asked(ask.ip, false, Instant::now());
        return Answer::Allow { trust: TRUST.load(Ordering::SeqCst) };
    }
    let text = question(ask);
    let title = i18n::t("Ayna: bağlantı isteği", "Ayna: connection request").to_string();
    let (tx, rx) = mpsc::channel();
    let window = Arc::new(AtomicIsize::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let (w, c) = (window.clone(), cancel.clone());
    std::thread::spawn(move || {
        let answer = unsafe { run_question(&title, &text, &w, &c) };
        let _ = tx.send(answer);
    });
    let deadline = Instant::now() + APPROVAL_TIMEOUT;
    let answer = loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(a) => break a,
            Err(RecvTimeoutError::Timeout) => {
                if Instant::now() > deadline || !live(gen) || peer_gone(stream) {
                    // Önce bayrak, sonra pencere: pencere henüz açılmadıysa iş parçacığı bayrağı görür.
                    cancel.store(true, Ordering::SeqCst);
                    let h = window.load(Ordering::SeqCst);
                    if h != 0 {
                        unsafe {
                            let _ = PostMessageW(HWND(h as _), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                    }
                    break None;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break None,
        }
    };
    // Bağlantı yanıttan önce koptuysa yanıt geçersiz (istemci çoktan vazgeçti).
    let answer = answer.filter(|_| !peer_gone(stream));
    limits().asked(ask.ip, matches!(answer, Some(Reply { allow: false, .. })), Instant::now());
    let (answer, how) = match answer {
        Some(Reply { allow: true, trust: true }) => (Answer::Allow { trust: true }, "verildi, bir daha sorulmayacak"),
        Some(Reply { allow: true, .. }) => (Answer::Allow { trust: false }, "verildi"),
        Some(_) => (Answer::Deny, "reddedildi"),
        None => (Answer::Deny, "yanıtsız"),
    };
    util::log(&format!("PC paylaşımı: {} ({}) için onay: {how}", ask.name, ask.ip));
    answer
}

/// Kimliğini kanıtlayan cihazda kod karşılaştırması istenmez (eşleşme zaten kurulu), yalnız izin sorulur.
fn question(ask: &Ask) -> String {
    let head = match (&ask.known, ask.authenticated) {
        (Some(k), true) if k.ip == ask.ip => tf(
            "Daha önce eşleştiğiniz “{}” ({}) bu bilgisayarın bütün ekranlarını görmek, fare ve klavyeyle kontrol etmek istiyor. Kimliği doğrulandı.",
            "“{}” ({}), which you paired before, wants to see all of this computer's screens and control it with the mouse and keyboard. Its identity is verified.",
            &[&ask.name, &ask.ip],
        ),
        (Some(k), true) => tf(
            "Güvenilen “{}” yeni bir adresten bağlanıyor: {} (önceden {}).",
            "The trusted “{}” is connecting from a new address: {} (previously {}).",
            &[&k.name, &ask.ip, &k.ip],
        ),
        (Some(k), false) => tf(
            "“{}” ({}) kimliğini kanıtlayamadı: kendini güvendiğiniz “{}” gibi gösteriyor ama onun anahtarı yok. O bilgisayarın eşleşmesini siz sıfırlamadıysanız reddedin.",
            "“{}” ({}) could not prove its identity: it claims to be your trusted “{}” but does not have its key. Deny unless you reset that computer's pairing yourself.",
            &[&ask.name, &ask.ip, &k.name],
        ),
        (None, _) => tf(
            "“{}” ({}) bu bilgisayarın bütün ekranlarını görmek, fare ve klavyeyle kontrol etmek istiyor. İzin verirseniz eşleşir; kutuyu işaretlemezseniz her bağlantıda yeniden sorulur.",
            "“{}” ({}) wants to see all of this computer's screens and control it with the mouse and keyboard. If you allow it, it is paired; unless you tick the box, you are asked again for every connection.",
            &[&ask.name, &ask.ip],
        ),
    };
    let head = if ask.twin {
        let warning = i18n::t(
            "Bu adla güvendiğiniz başka bir cihaz var; bu o cihaz değil.",
            "You already trust another device with this name; this is not that device.",
        );
        format!("{head}\n\n{warning}")
    } else {
        head
    };
    let suffix: String = ask.id.chars().skip(ask.id.len().saturating_sub(6)).collect::<String>().to_uppercase();
    let tail = if ask.authenticated {
        tf("Cihaz: …{}\n\nİzin verilsin mi?", "Device: …{}\n\nAllow?", &[&suffix])
    } else {
        tf(
            "Diğer bilgisayarda görünen kod bununla aynı olmalı:\n{}\n\nCihaz: …{}\n\nİzin verilsin mi?",
            "The code shown on the other computer must match:\n{}\n\nDevice: …{}\n\nAllow?",
            &[&ask.sas, &suffix],
        )
    };
    format!("{head}\n\n{tail}")
}

// ---------------------------------------------------------------------------------------------
// Bağlantı ve oturum

fn serve(listener: TcpListener, gen: u32) {
    let _ = listener.set_nonblocking(true);
    while live(gen) {
        match listener.accept() {
            Ok((stream, SocketAddr::V4(addr))) => {
                let ip = *addr.ip();
                // Yerel alt ağ dışı ve sınırı aşan bağlantı hemen kapanır (soket düşer).
                if !is_local_peer(ip) || !limits().allow_accept(ip, Instant::now()) {
                    continue;
                }
                let Some(guard) = admit(ip) else { continue };
                std::thread::spawn(move || connection(stream, ip, gen, guard));
            }
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn connection(stream: TcpStream, ip: Ipv4Addr, gen: u32, mut guard: ConnGuard) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_nodelay(true);
    // Kısa okuma süresi: durma isteği ve sessizlik yarım saniyede bir denetlenir.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    // İstemci okumayı bırakırsa yazıcı sonsuza dek asılmasın.
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(mut writer) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    match handshake(&mut reader, &mut writer, ip, gen) {
        Ok(granted) => {
            guard.promote();
            session(reader, writer, granted);
        }
        Err(why) => log_peer(ip, &format!("PC paylaşımı: {ip} bağlanmadı: {why}")),
    }
}

/// Oturumun iş parçacıkları arasında paylaşılan durum.
struct Ctx {
    stop: Arc<AtomicBool>,
    /// Yazıcı kuyruğunda bekleyen görüntü baytı.
    pending: AtomicUsize,
    want_key: AtomicBool,
    paused: AtomicBool,
    /// İstemci imleci kendisi çiziyor: şekil `MSG_CURSOR` ile gider.
    local_cursor: AtomicBool,
    cursor_dirty: AtomicBool,
    /// Verilen girdi; kilitlenince ve kilit açılınca yakalama döngüsü de basılı kalanları bırakır.
    input: Mutex<Input>,
    /// Ekran durumu, yakalanan monitör, ses/pano/dosya (`pcshare`).
    link: Arc<Link>,
}

impl Ctx {
    fn alive(&self) -> bool {
        !self.stop.load(Ordering::SeqCst)
    }
}

/// Okuma neden bitti: karşı taraf (kapandı, sustu, ayrıldı, bozuk veri) ya da bu taraf (durma isteği).
#[derive(PartialEq)]
enum End {
    Peer,
    Local,
}

/// Gösterge gösterilip `ACTIVE`'e kaydedildikten sonra (`activate`) çalışır.
fn session(mut reader: BufReader<TcpStream>, writer: TcpStream, g: Granted) {
    let (serial, stop) = (g.serial, g.stop.clone());
    let (Some(mut rx_aead), Some(tx_aead)) = (Aead::new(&g.rx), Aead::new(&g.tx)) else {
        deactivate(serial);
        return;
    };
    limits().session_started(g.ip);
    util::log(&format!("PC paylaşımı: oturum açıldı: {} ({})", g.name, g.ip));

    let (tx, out) = mpsc::channel::<Vec<u8>>();
    let link = Arc::new(Link::new(tx.clone(), stop.clone(), captured_monitor().unwrap_or_default()));
    let ctx = Arc::new(Ctx {
        stop: stop.clone(),
        pending: AtomicUsize::new(0),
        want_key: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        local_cursor: AtomicBool::new(false),
        cursor_dirty: AtomicBool::new(false),
        input: Mutex::new(Input::default()),
        link: link.clone(),
    });
    let w_ctx = ctx.clone();
    let writer_thread = std::thread::spawn(move || write_loop(writer, tx_aead, out, &w_ctx));
    let mut agent = vec![MSG_AGENT];
    agent.extend_from_slice(&crate::update::build().to_be_bytes());
    let _ = tx.send(agent);
    let (c_ctx, c_tx) = (ctx.clone(), tx.clone());
    let capture_thread = std::thread::spawn(move || capture_loop(&c_ctx, &c_tx));

    pcdisplay::follow(&link);
    let mut share = Share::new(link);
    let end = read_loop(&mut reader, &mut rx_aead, &ctx, &tx, &mut share);
    stop.store(true, Ordering::SeqCst);
    // Basılı kalan tuşlar ve düğmeler bırakılır (bağlantı bir tuş basılıyken kopmuş olabilir).
    lock(&ctx.input).release_all();
    // Hoparlör eski hâline döner, yarım dosyalar silinir.
    drop(share);
    let _ = capture_thread.join();
    if end == End::Local {
        let _ = tx.send(vec![MSG_BYE]);
    }
    // Boş ileti yazıcıyı bitirir (kanalın bir ucu `Link`te durduğundan kapanmasını beklemez).
    let _ = tx.send(Vec::new());
    let _ = writer_thread.join();
    let _ = reader.get_ref().shutdown(Shutdown::Both);
    deactivate(serial);
    pcdisplay::ended();
    util::log(&format!("PC paylaşımı: oturum bitti: {} ({})", g.name, g.ip));
}

/// `buf`'ı doldurur; durma isteği ve sessizlik her okuma zaman aşımında denetlenir.
fn read_full(reader: &mut BufReader<TcpStream>, buf: &mut [u8], ctx: &Ctx, last_data: &mut Instant) -> Result<(), End> {
    use std::io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    let mut filled = 0;
    while filled < buf.len() {
        if !ctx.alive() {
            return Err(End::Local);
        }
        match reader.read(&mut buf[filled..]) {
            Ok(0) => return Err(End::Peer),
            Ok(n) => {
                filled += n;
                *last_data = Instant::now();
            }
            Err(e) if matches!(e.kind(), WouldBlock | TimedOut | Interrupted) => {
                if last_data.elapsed() > IDLE_TIMEOUT {
                    return Err(End::Peer);
                }
            }
            Err(_) => return Err(End::Peer),
        }
    }
    Ok(())
}

fn read_loop(reader: &mut BufReader<TcpStream>, aead: &mut Aead, ctx: &Ctx, tx: &Sender<Vec<u8>>, share: &mut Share) -> End {
    let mut last_data = Instant::now();
    let mut elevated = ElevatedHint::default();
    loop {
        let mut len = [0u8; 4];
        if let Err(e) = read_full(reader, &mut len, ctx, &mut last_data) {
            return e;
        }
        let n = u32::from_be_bytes(len) as usize;
        if !(crypto::TAG_LEN + 1..=MAX_IN_FRAME).contains(&n) {
            util::log("PC paylaşımı: geçersiz çerçeve boyu; oturum kapatıldı.");
            return End::Peer;
        }
        let mut frame = vec![0u8; n];
        if let Err(e) = read_full(reader, &mut frame, ctx, &mut last_data) {
            return e;
        }
        let Some(plain) = aead.open(&frame) else {
            util::log("PC paylaşımı: doğrulanamayan veri; oturum kapatıldı.");
            return End::Peer;
        };
        let Some(&kind) = plain.first() else { continue };
        match kind {
            MSG_PING if plain.len() >= 9 => {
                let mut m = vec![MSG_PONG];
                m.extend_from_slice(&plain[1..9]);
                let _ = tx.send(m);
            }
            MSG_KEYFRAME => ctx.want_key.store(true, Ordering::SeqCst),
            MSG_PAUSE if plain.len() >= 2 => {
                let paused = plain[1] == 1;
                ctx.paused.store(paused, Ordering::SeqCst);
                if !paused {
                    ctx.want_key.store(true, Ordering::SeqCst);
                }
            }
            MSG_LEAVE => return End::Peer,
            MSG_LOCAL_CURSOR => {
                ctx.local_cursor.store(true, Ordering::SeqCst);
                ctx.cursor_dirty.store(true, Ordering::SeqCst);
            }
            // Ses, pano ve dosyalar.
            _ if share.handle(&plain) => {}
            // Fare/klavye; tanınmayan iletiler (ek ekran, uygulama penceresi …) bu sunucuda yok sayılır.
            _ => {
                if let Some(ev) = parse_input(&plain) {
                    let mut input = lock(&ctx.input);
                    // Bu sırada bırakılan tuşu, kilit kalkınca yakalama döngüsü bırakır.
                    if ctx.link.blocked() {
                        continue;
                    }
                    if let InputEvent::Key { code, down } = ev {
                        if share.takes_key(windows_scan(code) == Some(0x2F), down, input.only_ctrl()) {
                            continue;
                        }
                    }
                    let press = matches!(ev, InputEvent::Button { down: true, .. } | InputEvent::Key { down: true, .. });
                    let monitor = *lock(&ctx.link.monitor);
                    input.apply(ev, monitor);
                    drop(input);
                    if press && elevated.due(Instant::now()) && input_out_of_reach() {
                        if unsafe { pass_front(monitor) } && !ctx.link.blocked() {
                            // İlk basış yutulmuştu: şimdi ulaşır.
                            lock(&ctx.input).apply(ev, monitor);
                            continue;
                        }
                        elevated.told = Some(Instant::now());
                        util::log(&format!("PC paylaşımı: öndeki pencere yönetici izniyle çalışıyor; uzaktan girdi ulaşmıyor ({}).", unsafe { describe_front() }));
                        let _ = tx.send(vec![MSG_PC_STATE, PC_NOTICE, NOTICE_ELEVATED]);
                    }
                }
            }
        }
    }
}

/// Giden iletileri şifreleyip yazar. Yazılamazsa oturum biter.
fn write_loop(mut writer: TcpStream, mut aead: Aead, out: Receiver<Vec<u8>>, ctx: &Ctx) {
    while let Ok(first) = out.recv() {
        let mut batch = vec![first];
        let mut size = batch[0].len();
        while size < 1 << 20 {
            match out.try_recv() {
                Ok(m) => {
                    size += m.len();
                    batch.push(m);
                }
                Err(_) => break,
            }
        }
        let mut bytes = Vec::with_capacity(size + batch.len() * (4 + crypto::TAG_LEN));
        let mut video = 0;
        let mut sealed_all = true;
        let last = batch.iter().position(|m| m.is_empty());
        batch.truncate(last.unwrap_or(batch.len()));
        for m in &batch {
            if m.first() == Some(&MSG_VIDEO) {
                video += m.len();
            }
            let Some(sealed) = aead.seal(m) else {
                sealed_all = false;
                break;
            };
            bytes.extend_from_slice(&(sealed.len() as u32).to_be_bytes());
            bytes.extend_from_slice(&sealed);
        }
        let ok = sealed_all && writer.write_all(&bytes).is_ok();
        ctx.pending.fetch_sub(video, Ordering::SeqCst);
        batch.iter().for_each(|m| ctx.link.sent(m));
        if last.is_some() {
            return;
        }
        if !ok {
            ctx.stop.store(true, Ordering::SeqCst);
            let _ = writer.shutdown(Shutdown::Both);
            return;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Görüntü

fn screen_message(w: u32, h: u32) -> Vec<u8> {
    let mut m = vec![MSG_SCREEN];
    m.extend_from_slice(&(w.min(u16::MAX as u32) as u16).to_be_bytes());
    m.extend_from_slice(&(h.min(u16::MAX as u32) as u16).to_be_bytes());
    m
}

/// İstemcide gösterilecek not (`MSG_STATE` [kip][başarılı][metin]).
fn state_message(text: &str) -> Vec<u8> {
    let mut m = vec![MSG_STATE, 0, 0];
    m.extend_from_slice(text.as_bytes());
    m
}

fn bitrate(w: u32, h: u32) -> u32 {
    (w as u64 * h as u64 * 5).clamp(2_000_000, 16_000_000) as u32
}

/// `MSG_PC_STATE` [ne][değer]: `PC_SCREEN` ekran durumu (`Screen`), `PC_NOTICE` tek seferlik ipucu. Eski istemci
/// iletiyi yok sayar; görüntüsü kilit boyunca donar.
pub const PC_SCREEN: u8 = 0;
pub const PC_NOTICE: u8 = 1;
/// `MSG_PC_STATE` [3][izlenen monitör][monitör sayısı]: değişince ve izleyen başka monitöre geçince.
pub const PC_MONITORS: u8 = 3;
/// Öndeki pencere yönetici izniyle çalışıyor: girdi ulaşmaz.
pub const NOTICE_ELEVATED: u8 = 1;
/// İstemcinin kopyaladığı dosyalar geldi ama Ctrl+V'nin yeri değişmişti: yeniden basılmalı.
pub const NOTICE_PASTE_READY: u8 = 2;
/// Kapalı monitörler devre dışı bırakıldı (`pcdisplay`).
pub const NOTICE_DISPLAYS: u8 = 3;

/// Yakalanan ekranın durumu; sayılar protokolde.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Open = 0,
    /// Windows oturumu kilitli.
    Locked = 1,
    /// Güvenli masaüstü: yönetici onayı (UAC), Ctrl+Alt+Del ya da oturum açma ekranı.
    Secure = 2,
    /// Başka bir nedenle yakalanamıyor.
    Unavailable = 3,
}

impl Screen {
    pub fn from_code(v: u8) -> Screen {
        match v {
            1 => Screen::Locked,
            2 => Screen::Secure,
            3 => Screen::Unavailable,
            _ => Screen::Open,
        }
    }
}

/// Kilit durum makinesi: ne zaman hangi durum bildirilir. Kısa yakalama kaybı (çözünürlük değişimi) bildirilmez;
/// kilit kalkınca durum, yakalama yeniden kurulunca "açık" olur.
struct ScreenWatch {
    shown: Screen,
    lost_since: Option<Instant>,
}

impl ScreenWatch {
    fn new() -> ScreenWatch {
        ScreenWatch { shown: Screen::Open, lost_since: None }
    }

    /// `secure`: girdi masaüstü bizimki değil; `lost`: yakalama kurulu değil. Durum değiştiyse yenisi.
    fn step(&mut self, locked: bool, secure: bool, lost: bool, now: Instant) -> Option<Screen> {
        let next = if locked || secure || !lost {
            self.lost_since = None;
            match (locked, secure) {
                (true, _) => Screen::Locked,
                (_, true) => Screen::Secure,
                _ => Screen::Open,
            }
        } else {
            let since = *self.lost_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= LOST_AFTER {
                Screen::Unavailable
            } else {
                self.shown
            }
        };
        (std::mem::replace(&mut self.shown, next) != next).then_some(next)
    }
}

// `windows` paketinin bu işlevleri ayrı bir özellikte; üç işlev için eklenmedi.
#[link(name = "user32")]
extern "system" {
    fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> isize;
    fn CloseDesktop(desktop: isize) -> i32;
    fn GetUserObjectInformationW(object: isize, index: i32, info: *mut std::ffi::c_void, length: u32, needed: *mut u32) -> i32;
}

/// Klavye ve farenin bağlı olduğu masaüstü kullanıcınınki mi. Kilit ekranında ve UAC sorusunda Winlogon'unkidir:
/// açılamaz. Ekran koruyucununki de kullanıcınındır (kilitliyse kilit iletisi zaten gelir).
fn on_user_desktop() -> bool {
    const DESKTOP_READOBJECTS: u32 = 1;
    const UOI_NAME: i32 = 2;
    unsafe {
        let d = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if d == 0 {
            return false;
        }
        let mut name = [0u16; 64];
        let mut need = 0;
        let ok = GetUserObjectInformationW(d, UOI_NAME, name.as_mut_ptr() as _, std::mem::size_of_val(&name) as u32, &mut need) != 0;
        CloseDesktop(d);
        let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let name = String::from_utf16_lossy(&name[..len]);
        ok && ["Default", "Screen-saver"].iter().any(|n| name.eq_ignore_ascii_case(n))
    }
}

/// Ekranı yakalar ve kodlar. Kilit ekranında ve güvenli masaüstünde oturum sürer: yakalama bırakılır, durum
/// bildirilir; dönünce yakalama yeniden kurulur ve görüntü anahtar kareyle sürer.
fn capture_loop(ctx: &Ctx, tx: &Sender<Vec<u8>>) {
    let mut cap: Option<Capture> = None;
    let mut enc: Option<Encoder> = None;
    let mut last: Option<Frame> = None;
    let mut repeat_at: Option<Instant> = None;
    let mut need_key = true;
    let mut key_misses = 0;
    let mut retry_at = Instant::now();
    let mut failing = false;
    let mut encoder_noted = false;
    let mut watch = ScreenWatch::new();
    let mut secure = false;
    let mut closed = false;
    let mut held = false;
    let mut next_at = Instant::now();
    let mut fps = FPS;
    let mut refresh = 0;
    let mut desktop_at: Option<Instant> = None;
    let mut on = MONITOR;
    let mut switched = Instant::now();
    let (mut plugged, mut monitors) = (0, 1u8);
    let mut told = None;
    let mut sent_cursor: Option<(u32, bool)> = None;
    let cursor_k = cursor_factor();
    while ctx.alive() {
        let now = Instant::now();
        if desktop_at.map_or(true, |t| now.saturating_duration_since(t) >= DESKTOP_EVERY) {
            desktop_at = Some(now);
            secure = !on_user_desktop();
            let attached = unsafe { GetSystemMetrics(SM_CMONITORS) };
            if std::mem::replace(&mut plugged, attached) != attached || cap.is_none() {
                monitors = pccapture::monitors().map_or(1, |m| m.len().clamp(1, 9)) as u8;
            }
        }
        if ctx.link.remake.swap(false, Ordering::SeqCst) {
            // Monitör düzeni değişti: sayısı da yeniden okunur.
            desktop_at = None;
            cap = None;
            enc = None;
            last = None;
            retry_at = now;
        }
        let want_on = ctx.link.monitor_index.load(Ordering::SeqCst);
        if want_on != on && switched.elapsed() >= SWITCH_EVERY {
            switched = Instant::now();
            on = want_on;
            cap = None;
            enc = None;
            last = None;
            retry_at = now;
        }
        let locked = pcnotice::locked();
        if let Some(s) = watch.step(locked, secure, cap.is_none(), now) {
            util::log(&format!("PC paylaşımı: ekran durumu: {s:?}."));
            ctx.link.screen.store(s as u8, Ordering::SeqCst);
            let _ = tx.send(vec![MSG_PC_STATE, PC_SCREEN, s as u8]);
        }
        // Basılı kalanlar: kapanırken en iyi çabayla (güvenli masaüstünde ulaşmayabilir), açılınca kesin bırakılır.
        if std::mem::replace(&mut closed, locked || secure) != (locked || secure) {
            let mut input = lock(&ctx.input);
            if closed {
                input.try_release();
            } else {
                input.release_all();
            }
        }
        if locked || secure {
            // Kilitliyken hiçbir kare gitmez; dönünce çoğaltma ve kodlayıcı baştan kurulur.
            if cap.take().is_some() {
                enc = None;
                last = None;
            }
            retry_at = now;
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        if cap.is_none() {
            if now < retry_at {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            match Capture::new(on, Some(MAX_EDGE)) {
                Ok(c) => {
                    *lock(&ctx.link.monitor) = c.monitor_rect();
                    refresh = pcshare::refresh_rate(c.monitor_rect());
                    pcnotice::set_monitor(c.monitor_rect());
                    cap = Some(c);
                    enc = None;
                    last = None;
                    need_key = true;
                    failing = false;
                    ctx.cursor_dirty.store(true, Ordering::SeqCst);
                }
                Err(_) if on != MONITOR && on >= pccapture::monitors().map_or(0, |m| m.len()) => {
                    // O monitör çıkarılmış: birincile dönülür.
                    ctx.link.monitor_index.store(MONITOR, Ordering::SeqCst);
                    continue;
                }
                Err(e) => {
                    if !std::mem::replace(&mut failing, true) {
                        util::log(&format!("PC paylaşımı: ekran yakalanamıyor ({e}); yeniden denenecek."));
                    }
                    retry_at = now + Duration::from_secs(1);
                    continue;
                }
            }
        }
        let Some(c) = cap.as_mut() else { continue };
        if told.replace((on, monitors)) != Some((on, monitors)) {
            let _ = tx.send(vec![MSG_PC_STATE, PC_MONITORS, on as u8, monitors]);
        }
        // Ekran istenenden hızlıysa aradaki kareler birleşir: son hâl sırası gelince gider.
        let want = if ctx.link.fast() { refresh.clamp(FPS, MAX_FPS) } else { FPS };
        let interval = Duration::from_secs(1) / want;
        let paced = refresh > want + want / 5;
        let wait = if held && paced { (next_at.saturating_duration_since(Instant::now()).as_millis() as u32).min(FRAME_WAIT_MS) } else { FRAME_WAIT_MS };
        let fresh = match c.next_frame(wait) {
            Ok(f) => f,
            Err(e) => {
                util::log(&format!("PC paylaşımı: yakalama hatası ({e}); yeniden kuruluyor."));
                cap = None;
                enc = None;
                last = None;
                retry_at = Instant::now() + Duration::from_secs(1);
                continue;
            }
        };
        if std::mem::replace(&mut *lock(&ctx.link.monitor), c.monitor_rect()) != c.monitor_rect() {
            pcnotice::set_monitor(c.monitor_rect());
        }
        if ctx.local_cursor.load(Ordering::SeqCst) {
            let p = c.pointer();
            let state = (p.serial, p.visible);
            if ctx.cursor_dirty.swap(false, Ordering::SeqCst) || sent_cursor != Some(state) {
                sent_cursor = Some(state);
                let _ = tx.send(cursor_message(p.visible, p.shape.as_deref(), cursor_k));
            }
        }

        let now = Instant::now();
        if let Some(f) = fresh {
            last = Some(f);
            held = true;
            repeat_at = Some(now + REPEAT_AFTER);
        }
        if ctx.want_key.swap(false, Ordering::SeqCst) {
            need_key = true;
        }
        if ctx.paused.load(Ordering::SeqCst) {
            need_key = true;
            continue;
        }
        let Some(frame) = last.clone() else { continue };
        let due_repeat = !held && repeat_at.is_some_and(|t| now >= t);
        if !(held || due_repeat || need_key) || (paced && !need_key && now < next_at) {
            continue;
        }
        if due_repeat {
            repeat_at = None;
        }
        // Ağ yavaş: kare biriktirilmez, atlanır; kuyruk boşalınca anahtar kareyle sürülür.
        let pending = ctx.pending.load(Ordering::SeqCst);
        if pending > if need_key { KEY_BACKLOG } else { VIDEO_BACKLOG } {
            need_key = true;
            continue;
        }
        held = false;
        // Gecikme birikmesin, ama küçük oynamalar hızı düşürmesin.
        next_at = if now > next_at + interval { now + interval } else { next_at + interval };
        if enc.as_ref().map_or(true, |e| e.size() != frame.size()) || fps != want {
            fps = want;
            enc = None;
            let (w, h) = frame.size();
            match Encoder::new(c.device(), w, h, fps, bitrate(w, h) * fps.max(90) / 90) {
                Ok(e) => {
                    util::log(&format!(
                        "PC paylaşımı: {w}×{h}, {fps} kare/sn kodlanıyor ({}, {}).",
                        e.name(),
                        if e.hardware() { "donanım" } else { "yazılım" }
                    ));
                    let _ = tx.send(screen_message(w, h));
                    ctx.cursor_dirty.store(true, Ordering::SeqCst);
                    enc = Some(e);
                    need_key = true;
                }
                Err(e) => {
                    util::log(&format!("PC paylaşımı: kodlayıcı açılamadı ({e})."));
                    if !std::mem::replace(&mut encoder_noted, true) {
                        let _ = tx.send(state_message(i18n::t("Görüntü kodlayıcısı açılamadı.", "The video encoder could not be started.")));
                    }
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
        }
        let Some(e) = enc.as_mut() else { continue };
        let wanted_key = need_key;
        match e.encode(&frame, wanted_key) {
            Ok(packets) => {
                for (data, key) in packets {
                    if key {
                        need_key = false;
                        key_misses = 0;
                    }
                    // Anahtar kare beklenirken ara kare gönderilmez (istemcinin başvurusu yok).
                    if need_key {
                        continue;
                    }
                    let mut m = Vec::with_capacity(data.len() + 2);
                    m.push(MSG_VIDEO);
                    m.push(u8::from(key));
                    m.extend_from_slice(&data);
                    ctx.pending.fetch_add(m.len(), Ordering::SeqCst);
                    if tx.send(m).is_err() {
                        return;
                    }
                }
                if wanted_key && need_key {
                    // Sürücü zorla anahtar kareyi yok sayıyor: yeni kodlayıcının ilk karesi anahtardır.
                    key_misses += 1;
                    if key_misses >= 3 {
                        key_misses = 0;
                        enc = None;
                    }
                }
            }
            Err(err) => {
                util::log(&format!("PC paylaşımı: kodlama hatası ({err}); kodlayıcı yeniden kuruluyor."));
                enc = None;
                need_key = true;
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

/// İstemci imleci Mac'teki gibi 2× (Retina) ölçekte bekler (`make_cursor`, ölçek/2): bu bilgisayarın
/// DPI'sındaki imleç o ölçeğe getirilir, iki tarafta olağan imleç boyunda görünsün.
fn cursor_factor() -> f32 {
    let dpi = unsafe { GetDpiForSystem() };
    if dpi == 0 {
        2.0
    } else {
        2.0 * 96.0 / dpi as f32
    }
}

/// `MSG_CURSOR` [sıcak x][sıcak y][gen][yük][BGRA önceden çarpılmış]; gen 0: istemci kendi okunu çizer;
/// gizli imleç 2×2 saydam (Mac'teki gibi).
fn cursor_message(visible: bool, shape: Option<&PointerShape>, k: f32) -> Vec<u8> {
    let mut m = vec![MSG_CURSOR, 0, 0, 0, 0, 0, 0, 0, 0];
    if !visible {
        m[6] = 2;
        m[8] = 2;
        m.extend_from_slice(&[0u8; 16]);
        return m;
    }
    let Some(s) = shape else { return m };
    let (sw, sh) = (s.width as usize, s.height as usize);
    if sw == 0 || sh == 0 || sw > 1024 || sh > 1024 || s.bgra.len() < sw * sh * 4 {
        return m;
    }
    // İstemci 256'dan büyüğünü almaz.
    let k = if k.is_finite() && k > 0.0 { k.min(256.0 / sw.max(sh) as f32) } else { 1.0 };
    let dw = ((sw as f32 * k).round() as usize).clamp(1, 256);
    let dh = ((sh as f32 * k).round() as usize).clamp(1, 256);
    let pre: Vec<u8> = s.bgra[..sw * sh * 4]
        .chunks_exact(4)
        .flat_map(|p| {
            let a = p[3] as u32;
            let f = |c: u8| ((c as u32 * a + 127) / 255) as u8;
            [f(p[0]), f(p[1]), f(p[2]), p[3]]
        })
        .collect();
    let pixels = if (dw, dh) == (sw, sh) { pre } else { resize(&pre, sw, sh, dw, dh) };
    let hot = |v: i32, src: usize, dst: usize| ((v.max(0) as usize * dst / src).min(dst - 1)) as u16;
    for (i, v) in [hot(s.hot_x, sw, dw), hot(s.hot_y, sh, dh), dw as u16, dh as u16].into_iter().enumerate() {
        m[1 + i * 2..3 + i * 2].copy_from_slice(&v.to_be_bytes());
    }
    m.extend_from_slice(&pixels);
    m
}

/// Önceden çarpılmış BGRA'yı çift doğrusal örneklemeyle ölçekler.
fn resize(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        let fy = ((y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..dw {
            let fx = ((x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            for c in 0..4 {
                let p = |xx: usize, yy: usize| src[(yy * sw + xx) * 4 + c] as f32;
                let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
                let bottom = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
                out[(y * dw + x) * 4 + c] = (top * (1.0 - ty) + bottom * ty).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Girdi

#[derive(Clone, Copy, Debug, PartialEq)]
enum InputEvent {
    Move { x: u16, y: u16 },
    Button { button: u8, down: bool, x: u16, y: u16 },
    Scroll { dx: i16, dy: i16 },
    Key { code: u16, down: bool },
}

/// İstemcinin girdi iletileri (mac.rs `mouse_move`, `mouse_button`, `scroll`, `key`); kısa ileti `None`.
fn parse_input(m: &[u8]) -> Option<InputEvent> {
    let be = |i: usize| -> Option<u16> { Some(u16::from_be_bytes([*m.get(i)?, *m.get(i + 1)?])) };
    Some(match *m.first()? {
        MSG_MOUSE_MOVE => InputEvent::Move { x: be(1)?, y: be(3)? },
        MSG_MOUSE_BUTTON => InputEvent::Button { button: *m.get(1)?, down: *m.get(2)? == 1, x: be(3)?, y: be(5)? },
        MSG_SCROLL => InputEvent::Scroll { dx: be(1)? as i16, dy: be(3)? as i16 },
        MSG_KEY => InputEvent::Key { code: be(1)?, down: *m.get(3)? == 1 },
        _ => return None,
    })
}

/// Mac tuş kodu → Windows tarama kodu (genişletilmiş tuşlarda 0xE000 eklidir): `mac::mac_keycode`'un
/// tersi. İstemcinin Ctrl→Command, Alt→Option, Windows→Control çevirisi de böylece geri döner.
fn windows_scan(mac_code: u16) -> Option<u16> {
    static TABLE: OnceLock<[u16; 128]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u16; 128];
        for scan in (0x00..=0xFFu16).chain(0xE000..=0xE0FF) {
            if let Some(m) = mac::mac_keycode(scan).filter(|&m| (m as usize) < t.len()) {
                if t[m as usize] == 0 {
                    t[m as usize] = scan;
                }
            }
        }
        t
    });
    table.get(mac_code as usize).copied().filter(|&s| s != 0)
}

/// (tarama kodu, genişletilmiş mi).
fn split_scan(scan: u16) -> (u16, bool) {
    (scan & 0xFF, scan & 0xFF00 == 0xE000)
}

/// İstemci tekerleği piksel gönderir (bir çentik 120 → 36 px, mac.rs): geri `WHEEL_DELTA` birimine
/// çevrilir; artık yuvarlama kaybolmasın diye biriktirilir.
fn wheel_delta(acc: &mut i32, px: i16) -> i16 {
    *acc = acc.saturating_add(px as i32 * 10);
    let d = *acc / 3;
    *acc -= d * 3;
    d.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

/// Bu masaüstüne verilen girdi; oturum bitince basılı kalanlar bırakılır.
#[derive(Default)]
struct Input {
    keys: Vec<u16>,
    buttons: u8,
    wheel: (i32, i32),
}

impl Input {
    fn apply(&mut self, ev: InputEvent, monitor: RECT) {
        match ev {
            InputEvent::Move { x, y } => {
                pccapture::move_mouse(x, y, monitor);
            }
            InputEvent::Button { button, down, x, y } if button < 5 => {
                pccapture::move_mouse(x, y, monitor);
                if pccapture::mouse_button(button, down) {
                    if down {
                        self.buttons |= 1 << button;
                    } else {
                        self.buttons &= !(1 << button);
                    }
                }
            }
            InputEvent::Button { .. } => {}
            InputEvent::Scroll { dx, dy } => {
                let wy = wheel_delta(&mut self.wheel.1, dy);
                let wx = wheel_delta(&mut self.wheel.0, dx);
                pccapture::wheel(wx, wy);
            }
            InputEvent::Key { code, down } => {
                let Some(scan) = windows_scan(code) else { return };
                let (s, extended) = split_scan(scan);
                pccapture::key(s, extended, down);
                if down {
                    if !self.keys.contains(&scan) {
                        self.keys.push(scan);
                    }
                } else {
                    self.keys.retain(|&k| k != scan);
                }
            }
        }
    }

    /// Basılı görünenleri bırakmayı dener; ulaşmamış olabileceğinden unutmaz.
    fn try_release(&self) {
        for &scan in self.keys.iter().rev() {
            let (s, extended) = split_scan(scan);
            pccapture::key(s, extended, false);
        }
        for b in 0..5u8 {
            if self.buttons & (1 << b) != 0 {
                pccapture::mouse_button(b, false);
            }
        }
    }

    fn release_all(&mut self) {
        self.try_release();
        self.keys.clear();
        self.buttons = 0;
    }

    /// Basılı tek değiştirici Ctrl mi.
    fn only_ctrl(&self) -> bool {
        let has = |list: &[u16]| self.keys.iter().any(|k| list.contains(k));
        has(&[0x1D, 0xE01D]) && !has(&[0x2A, 0x36, 0x38, 0xE038, 0xE05B, 0xE05C])
    }
}

// ---------------------------------------------------------------------------------------------
// Yönetici pencereleri: Ayna yönetici olarak çalışmaz, Windows (UIPI) girdiyi daha yüksek bütünlükteki pencereye
// ulaştırmaz.

/// İpucu `ELEVATED_AGAIN`'de bir; denetim seyrek.
#[derive(Default)]
struct ElevatedHint {
    told: Option<Instant>,
    checked: Option<Instant>,
}

impl ElevatedHint {
    fn due(&mut self, now: Instant) -> bool {
        if self.told.is_some_and(|t| now.saturating_duration_since(t) < ELEVATED_AGAIN) || self.checked.is_some_and(|t| now.saturating_duration_since(t) < ELEVATED_EVERY) {
            return false;
        }
        self.checked = Some(now);
        true
    }
}

/// Sürecin bütünlük düzeyi (orta 0x2000, yüksek 0x3000); okunamazsa hata.
unsafe fn integrity(process: HANDLE) -> windows::core::Result<u32> {
    let mut token = HANDLE::default();
    OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
    // u64: yapı hizalı olsun.
    let mut buf = [0u64; 16];
    let mut size = 0;
    let r = GetTokenInformation(token, TokenIntegrityLevel, Some(buf.as_mut_ptr() as _), std::mem::size_of_val(&buf) as u32, &mut size);
    let _ = CloseHandle(token);
    r?;
    let sid = (*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
    let n = *GetSidSubAuthorityCount(sid);
    if n == 0 {
        return Err(E_FAIL.into());
    }
    Ok(*GetSidSubAuthority(sid, n as u32 - 1))
}

/// Pencerenin süreci bizimkinden yüksek bütünlükte mi. Yükseltilmiş sürecin belirteci okunamaz (erişim engeli): o
/// da yüksek sayılır; kapanmış süreç sayılmaz.
unsafe fn window_out_of_reach(hwnd: HWND) -> bool {
    static OWN: OnceLock<u32> = OnceLock::new();
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let own = *OWN.get_or_init(|| integrity(GetCurrentProcess()).unwrap_or(0x2000));
    let level = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL::from(false), pid).and_then(|p| {
        let level = integrity(p);
        let _ = CloseHandle(p);
        level
    });
    match level {
        Ok(l) => l > own,
        Err(e) => e.code() == E_ACCESSDENIED,
    }
}

/// Pencere `monitor`'de görünüyor mu (izleyen onu görebiliyor mu).
unsafe fn seen_on(hwnd: HWND, monitor: &RECT) -> bool {
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
    let (mut r, mut common) = (RECT::default(), RECT::default());
    let _ = GetWindowRect(hwnd, &mut r);
    IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() && cloaked == 0 && IntersectRect(&mut common, &r, monitor).as_bool()
}

/// Öndeki yönetici penceresi izlenen ekranda görünmüyorsa (başka monitörde ya da gizli) öne masaüstünü alır: Windows
/// bütün uzaktan girdiyi öndeki pencereye göre engeller, izleyen nedenini göremeden kilitlenmiş olurdu. Görünen
/// pencereye dokunulmaz.
unsafe fn pass_front(monitor: RECT) -> bool {
    let front = GetForegroundWindow();
    if !window_out_of_reach(front) || seen_on(front, &monitor) {
        return false;
    }
    let what = describe_front();
    let _ = SetForegroundWindow(GetShellWindow());
    let passed = !window_out_of_reach(GetForegroundWindow());
    util::log(&format!("PC paylaşımı: öndeki yönetici penceresi izlenen ekranda değil ({what}); masaüstü öne {}.", if passed { "alındı" } else { "alınamadı" }));
    passed
}

unsafe fn describe_front() -> String {
    let front = GetForegroundWindow();
    let mut name = [0u16; 64];
    let n = GetClassNameW(front, &mut name) as usize;
    let mut r = RECT::default();
    let _ = GetWindowRect(front, &mut r);
    format!("{} {},{} {}×{}", String::from_utf16_lossy(&name[..n]), r.left, r.top, r.right - r.left, r.bottom - r.top)
}

/// Ayna'nın penceresi gizlenmeden önce çağrılır. Biri bu bilgisayarı izliyorsa sıradaki pencereyi Windows seçmez:
/// yönetici izniyle çalışan bir program öne geçerse uzaktan girdi bütünüyle engellenir, izleyen kilitlenmiş olurdu.
/// Öndeyken sırayı vermek serbesttir, sonradan geri almak değildir.
pub fn before_hide(hwnd: HWND) {
    unsafe {
        if GetForegroundWindow() != hwnd || lock(&ACTIVE).is_none() {
            return;
        }
        let everywhere = {
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
        };
        let mut next = hwnd;
        for _ in 0..500 {
            next = GetWindow(next, GW_HWNDNEXT).unwrap_or_default();
            if next.is_invalid() {
                break;
            }
            let style = WINDOW_EX_STYLE(GetWindowLongPtrW(next, GWL_EXSTYLE) as u32);
            let plain = !style.contains(WS_EX_TOOLWINDOW) && !style.contains(WS_EX_NOACTIVATE);
            if plain && seen_on(next, &everywhere) && !window_out_of_reach(next) {
                let _ = SetForegroundWindow(next);
                return;
            }
        }
        let _ = SetForegroundWindow(GetShellWindow());
    }
}

/// Girdinin gideceği pencere (öndeki ya da imlecin altındaki) yönetici izniyle mi çalışıyor.
fn input_out_of_reach() -> bool {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        window_out_of_reach(GetForegroundWindow()) || window_out_of_reach(WindowFromPoint(pt))
    }
}

// ---------------------------------------------------------------------------------------------
// Onay penceresi

const QUESTION_CLASS: PCWSTR = w!("iPhoneAyna.PcOnay");
const TIMER_READY: usize = 2;

fn ui_font(scale: f32, size: f32, weight: i32) -> HFONT {
    let mut lf = LOGFONTW { lfHeight: -(size * scale).round() as i32, lfWeight: weight, lfQuality: CLEARTYPE_QUALITY, ..Default::default() };
    for (dst, src) in lf.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
        *dst = src;
    }
    unsafe { CreateFontIndirectW(&lf) }
}

fn system_scale() -> f32 {
    let dpi = unsafe { GetDpiForSystem() };
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

fn text_buf(text: &str) -> Vec<u16> {
    let mut v = wide(text);
    v.pop();
    v
}

/// Metnin boyutu; `width` verilirse o genişlikte satırlara bölünür.
unsafe fn measure(font: HFONT, text: &str, width: Option<i32>) -> (i32, i32) {
    let dc = CreateCompatibleDC(HDC::default());
    let prev = SelectObject(dc, font);
    let mut buf = text_buf(text);
    let mut r = RECT { left: 0, top: 0, right: width.unwrap_or(0), bottom: 0 };
    let wrap = if width.is_some() { DT_WORDBREAK } else { DT_SINGLELINE };
    DrawTextW(dc, &mut buf, &mut r, DT_CALCRECT | DT_NOPREFIX | wrap);
    SelectObject(dc, prev);
    let _ = DeleteDC(dc);
    (r.right - r.left, r.bottom - r.top)
}

unsafe fn fill_round(dc: HDC, r: RECT, radius: i32, color: COLORREF) {
    let brush = CreateSolidBrush(color);
    let rgn = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, radius, radius);
    let _ = FillRgn(dc, rgn, brush);
    let _ = DeleteObject(rgn);
    let _ = DeleteObject(brush);
}

unsafe fn draw_text(dc: HDC, font: HFONT, text: &str, r: RECT, color: COLORREF, flags: DRAW_TEXT_FORMAT) {
    let prev = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, color);
    let mut r = r;
    let mut buf = text_buf(text);
    DrawTextW(dc, &mut buf, &mut r, flags | DT_NOPREFIX);
    SelectObject(dc, prev);
}

/// Birincil monitörün çalışma alanı.
unsafe fn primary_work_area() -> RECT {
    let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        info.rcWork
    } else {
        RECT { left: 0, top: 0, right: 1280, bottom: 720 }
    }
}

fn point(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as u16 as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32)
}

unsafe fn set_cursor(hand: bool) {
    SetCursor(LoadCursorW(HINSTANCE::default(), if hand { IDC_HAND } else { IDC_ARROW }).unwrap_or_default());
}

/// İmlecin pencere içindeki yeri.
unsafe fn cursor_in(hwnd: HWND) -> (i32, i32) {
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = ScreenToClient(hwnd, &mut pt);
    (pt.x, pt.y)
}

unsafe fn register(class: PCWSTR, proc_: WNDPROC) -> Option<HINSTANCE> {
    let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: proc_,
        hInstance: instance,
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        lpszClassName: class,
        ..Default::default()
    };
    // İkinci kayıt başarısız olur ama sınıf zaten vardır.
    RegisterClassExW(&wc);
    Some(instance)
}

// --- Onay penceresi: harf kısayolu yok; "İzin ver" ilk 1,5 sn pasif ve yalnız fareyle seçilir;
// Enter, boşluk ve Esc "Reddet" sayılır (o an yazı yazan kullanıcı yanlışlıkla izin vermesin). Güven kutucuğu da
// aynı kurala uyar: işaretsiz açılır, o süre dolmadan ve klavyeyle işaretlenemez.

#[derive(Clone, Copy, PartialEq, Debug)]
struct Reply {
    allow: bool,
    /// "Bu cihaza güven, bir daha sorma".
    trust: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Choice {
    Allow,
    Deny,
    Trust,
}

struct Question {
    title: String,
    text: String,
    deny_text: String,
    allow_text: String,
    trust_text: String,
    title_font: HFONT,
    font: HFONT,
    title_rect: RECT,
    body: RECT,
    /// Kutucuk ve yazısı (tıklanan alan); kutunun kendisi solda, satır yüksekliğinde.
    trust_row: RECT,
    deny: RECT,
    allow: RECT,
    ready: bool,
    trust: bool,
    pressed: Option<Choice>,
    answer: Option<Reply>,
}

impl Question {
    fn hit(&self, x: i32, y: i32) -> Option<Choice> {
        if util::contains(&self.deny, x, y) {
            Some(Choice::Deny)
        } else if self.ready && util::contains(&self.allow, x, y) {
            Some(Choice::Allow)
        } else if self.ready && util::contains(&self.trust_row, x, y) {
            Some(Choice::Trust)
        } else {
            None
        }
    }

    /// Basıldığı yerde bırakılan tıklama; yanıt verildiyse (pencere kapanmalı) true.
    fn release(&mut self, x: i32, y: i32) -> bool {
        let chosen = self.pressed.take().filter(|&p| self.hit(x, y) == Some(p));
        match chosen {
            Some(Choice::Trust) => {
                self.trust = !self.trust;
                false
            }
            Some(c) => {
                let allow = c == Choice::Allow;
                self.answer = Some(Reply { allow, trust: allow && self.trust });
                true
            }
            None => false,
        }
    }

    /// Klavyenin tek işi reddetmek.
    fn key(&mut self, vk: u16) -> bool {
        let deny = vk == VK_RETURN.0 || vk == VK_SPACE.0 || vk == VK_ESCAPE.0;
        if deny {
            self.answer = Some(Reply { allow: false, trust: false });
        }
        deny
    }
}

thread_local! {
    static QUESTION: RefCell<Option<Question>> = const { RefCell::new(None) };
}

fn with_question<R>(f: impl FnOnce(&mut Question) -> R) -> Option<R> {
    QUESTION.with(|q| q.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Pencerenin yazıları, yerleri ve boyu. Yazı tiplerini çağıran siler.
unsafe fn lay_out_question(title: &str, text: &str, scale: f32) -> (Question, i32, i32) {
    let px = |v: f32| (v * scale).round() as i32;
    let title_font = ui_font(scale, 16.0, 600);
    let font = ui_font(scale, 14.0, 400);
    let deny_text = i18n::t("Reddet", "Deny").to_string();
    let allow_text = i18n::t("İzin ver", "Allow").to_string();
    let trust_text = i18n::t("Bu cihaza güven, bir daha sorma", "Trust this device, don't ask again").to_string();
    let (w, pad) = (px(460.0), px(22.0));
    let inner = w - 2 * pad;
    let th = measure(title_font, title, Some(inner)).1;
    let bh = measure(font, text, Some(inner)).1;
    let bw = measure(font, &deny_text, None).0.max(measure(font, &allow_text, None).0) + px(40.0);
    let button_h = px(34.0);
    let title_rect = RECT { left: pad, top: pad, right: w - pad, bottom: pad + th };
    let body = RECT { left: pad, top: title_rect.bottom + px(10.0), right: w - pad, bottom: title_rect.bottom + px(10.0) + bh };
    let (box_h, box_gap) = (px(20.0), px(10.0));
    let trust_top = body.bottom + px(16.0);
    let trust_w = box_h + box_gap + measure(font, &trust_text, None).0;
    let trust_row = RECT { left: pad, top: trust_top, right: (pad + trust_w).min(w - pad), bottom: trust_top + box_h };
    let h = trust_row.bottom + px(20.0) + button_h + pad;
    let allow = RECT { left: w - pad - bw, top: h - pad - button_h, right: w - pad, bottom: h - pad };
    let deny = RECT { left: allow.left - px(10.0) - bw, top: allow.top, right: allow.left - px(10.0), bottom: allow.bottom };
    let q = Question {
        title: title.to_string(),
        text: text.to_string(),
        deny_text,
        allow_text,
        trust_text,
        title_font,
        font,
        title_rect,
        body,
        trust_row,
        deny,
        allow,
        ready: false,
        trust: false,
        pressed: None,
        answer: None,
    };
    (q, w, h)
}

/// Soruyu bu iş parçacığında açar ve yanıtı bekler (kendi ileti döngüsü). `window`'a pencere yazılır;
/// `cancel` kurulursa (bağlantı koptu, süre doldu) pencere hiç gösterilmez. Yanıt yoksa `None`.
unsafe fn run_question(title: &str, text: &str, window: &AtomicIsize, cancel: &AtomicBool) -> Option<Reply> {
    let instance = register(QUESTION_CLASS, Some(question_proc))?;
    let (q, w, h) = lay_out_question(title, text, system_scale());
    let work = primary_work_area();
    let (x, y) = ((work.left + work.right - w) / 2, (work.top + work.bottom - h) / 2);
    let caption = wide(title);
    let Ok(hwnd) = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        QUESTION_CLASS,
        PCWSTR(caption.as_ptr()),
        WS_POPUP,
        x,
        y,
        w,
        h,
        HWND::default(),
        HMENU::default(),
        instance,
        None,
    ) else {
        let _ = DeleteObject(q.title_font);
        let _ = DeleteObject(q.font);
        return None;
    };
    // Karşı taraf (ya da başka bir yakalayıcı) pencereyi görmesin.
    let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    QUESTION.with(|slot| *slot.borrow_mut() = Some(q));
    // Önce pencere yazılır, sonra bayrağa bakılır: iptal eden taraf ya pencereyi ya bayrağı görür.
    window.store(hwnd.0 as isize, Ordering::SeqCst);
    if cancel.load(Ordering::SeqCst) {
        let _ = DestroyWindow(hwnd);
    } else {
        // Odak çalınmaz: yazı yazan kullanıcının tuşları pencereye gitmez; tıklayınca etkinleşir.
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_READY, ALLOW_DELAY_MS, None);
    }
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    let q = QUESTION.with(|q| q.borrow_mut().take())?;
    let _ = DeleteObject(q.title_font);
    let _ = DeleteObject(q.font);
    q.answer
}

unsafe extern "system" fn question_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == TIMER_READY => {
            let _ = KillTimer(hwnd, TIMER_READY);
            with_question(|q| q.ready = true);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let (x, y) = cursor_in(hwnd);
            set_cursor(with_question(|q| q.hit(x, y).is_some()).unwrap_or(false));
            LRESULT(1)
        }
        // Sorunun yanıtını buradaki kişi verir.
        WM_LBUTTONDOWN if clicked_remotely() => LRESULT(0),
        WM_LBUTTONDOWN => {
            let (x, y) = point(lp);
            if with_question(|q| {
                q.pressed = q.hit(x, y);
                q.pressed.is_some()
            }) == Some(true)
            {
                SetCapture(hwnd);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            let done = with_question(|q| q.release(x, y));
            let _ = ReleaseCapture();
            let _ = InvalidateRect(hwnd, None, false);
            if done == Some(true) {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if with_question(|q| q.key(wp.0 as u16)) == Some(true) {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        // Karakter iletileri yutulur (bip sesi ve kısayol yok).
        WM_CHAR | WM_SYSCHAR => LRESULT(0),
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            paint_question(hwnd, dc);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn paint_question(hwnd: HWND, dc: HDC) {
    let mut c = RECT::default();
    let _ = GetClientRect(hwnd, &mut c);
    with_question(|q| draw_question(q, dc, c));
}

unsafe fn draw_question(q: &Question, dc: HDC, c: RECT) {
    let bg = CreateSolidBrush(rgb(0x2C, 0x2C, 0x2E));
    FillRect(dc, &c, bg);
    let _ = DeleteObject(bg);
    let frame = CreateSolidBrush(rgb(0x5A, 0x5A, 0x5E));
    FrameRect(dc, &c, frame);
    let _ = DeleteObject(frame);
    draw_text(dc, q.title_font, &q.title, q.title_rect, rgb(0xFF, 0xFF, 0xFF), DT_WORDBREAK);
    draw_text(dc, q.font, &q.text, q.body, rgb(0xD1, 0xD1, 0xD6), DT_WORDBREAK);

    // Güven kutucuğu; pasifken soluk.
    let r = q.trust_row;
    let side = r.bottom - r.top;
    let square = RECT { left: r.left, top: r.top, right: r.left + side, bottom: r.bottom };
    let (blue, gray) = (rgb(0x0A, 0x84, 0xFF), rgb(0x8E, 0x8E, 0x93));
    fill_round(dc, square, side / 3, if q.trust { blue } else if q.ready { gray } else { rgb(0x5A, 0x5A, 0x5E) });
    if q.trust {
        let pen = CreatePen(PS_SOLID, (side / 9).max(2), rgb(0xFF, 0xFF, 0xFF));
        let old = SelectObject(dc, pen);
        let at = |x: i32, y: i32| POINT { x: square.left + side * x / 20, y: square.top + side * y / 20 };
        let _ = Polyline(dc, &[at(5, 10), at(9, 14), at(15, 6)]);
        SelectObject(dc, old);
        let _ = DeleteObject(pen);
    } else {
        let b = (side / 12).max(1);
        let inner = RECT { left: square.left + b, top: square.top + b, right: square.right - b, bottom: square.bottom - b };
        fill_round(dc, inner, side / 3, rgb(0x2C, 0x2C, 0x2E));
    }
    let label = RECT { left: square.right + side / 2, ..r };
    draw_text(dc, q.font, &q.trust_text, label, if q.ready { rgb(0xF2, 0xF2, 0xF7) } else { gray }, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);

    let radius = (q.deny.bottom - q.deny.top) / 2;
    let deny = if q.pressed == Some(Choice::Deny) { rgb(0x3A, 0x3A, 0x3C) } else { rgb(0x48, 0x48, 0x4A) };
    fill_round(dc, q.deny, radius, deny);
    draw_text(dc, q.font, &q.deny_text, q.deny, rgb(0xFF, 0xFF, 0xFF), DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    let (fill, fg) = match (q.ready, q.pressed == Some(Choice::Allow)) {
        (false, _) => (rgb(0x3A, 0x3A, 0x3C), gray),
        (true, true) => (rgb(0x00, 0x60, 0xDF), rgb(0xFF, 0xFF, 0xFF)),
        (true, false) => (blue, rgb(0xFF, 0xFF, 0xFF)),
    };
    fill_round(dc, q.allow, radius, fill);
    draw_text(dc, q.font, &q.allow_text, q.allow, fg, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_scan_inverts_mac_keycode() {
        let mut mapped = 0;
        let mut seen = std::collections::HashSet::new();
        for scan in (0x00..=0xFFu16).chain(0xE000..=0xE0FF) {
            if let Some(m) = mac::mac_keycode(scan) {
                // Tek eşleme: iki tarama kodu aynı Mac koduna düşmez, yoksa tersi belirsiz olurdu.
                assert!(seen.insert(m), "Mac kodu {m:#x} iki kez");
                assert!(m < 128);
                assert_eq!(windows_scan(m), Some(scan), "Mac {m:#x} → {scan:#x}");
                assert_eq!(mac::mac_keycode(windows_scan(m).unwrap()), Some(m));
                mapped += 1;
            }
        }
        assert!(mapped > 90, "{mapped}");
        // Değiştiriciler: Command → Ctrl, Option → Alt, Control → Windows tuşu (istemcinin tersi).
        assert_eq!(windows_scan(0x37), Some(0x1D));
        assert_eq!(windows_scan(0x36), Some(0xE01D));
        assert_eq!(windows_scan(0x3A), Some(0x38));
        assert_eq!(windows_scan(0x3B), Some(0xE05B));
        assert_eq!(split_scan(0xE048), (0x48, true));
        assert_eq!(split_scan(0x1E), (0x1E, false));
        assert_eq!(windows_scan(0x7F), None);
        assert_eq!(windows_scan(0xFFFF), None);
    }

    #[test]
    fn discovery_reply_is_signed_for_trusted_devices() {
        let (code, id, nonce) = ("123456789", "0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210");
        let key = vec![7u8; 32];
        let token = |d: &str| (d == id).then(|| key.clone());
        let msg = format!("AYNA1 FIND {code} {id} {nonce}\n");
        let reply = here_reply(&msg, code, "OFIS PC", token).unwrap();
        let signed = format!("here|{code}|{nonce}|{PORT}|OFIS PC");
        let expected = hex(&crypto::hmac(&key, signed.as_bytes()).unwrap());
        assert_eq!(reply, format!("AYNA1 HERE {code} {PORT} {expected} OFIS PC"));
        // İstemcinin ayrıştırması (mac.rs `parse_here`): splitn(6), ad kalanın tamamı.
        let p: Vec<&str> = reply.trim().splitn(6, ' ').collect();
        assert_eq!((p[2], p[3], p[5]), (code, PORT.to_string().as_str(), "OFIS PC"));
        // Tanınmayan cihaz: imza yok.
        let other = format!("AYNA1 FIND {code} {} {nonce}", "a".repeat(32));
        assert_eq!(here_reply(&other, code, "PC", token).unwrap(), format!("AYNA1 HERE {code} {PORT} - PC"));
        for bad in [
            format!("AYNA1 FIND 999999999 {id} {nonce}"),
            format!("AYNA1 FIND {code} {id}"),
            format!("AYNA1 FIND {code} {id} {nonce} fazla"),
            format!("AYNA1 FIND {code} xyz {nonce}"),
            format!("AYNA1 FIND {code} {id} {}", "g".repeat(32)),
            format!("AYNA2 FIND {code} {id} {nonce}"),
            String::new(),
        ] {
            assert!(here_reply(&bad, code, "PC", token).is_none(), "{bad}");
        }
        // Kod geçersizse (üretilemediyse) hiçbir şey eşleşmez.
        assert!(here_reply("AYNA1 FIND  x y", "", "PC", token).is_none());
    }

    #[test]
    fn parses_handshake_lines() {
        let id = "0123456789abcdef0123456789abcdef";
        let hash = "a".repeat(64);
        let pubkey = format!("04{}", "b".repeat(128));
        assert_eq!(parse_commit(&format!("AYNA2 COMMIT2 {id} {hash}")), Some(Commit { id: id.into(), hash: hash.clone() }));
        // Adı bağlamayan eski COMMIT reddedilir.
        assert!(parse_commit(&format!("AYNA2 COMMIT {id} {hash}")).is_none());
        assert!(parse_commit(&format!("AYNA2 COMMIT2 {id} {}", "a".repeat(63))).is_none());
        assert!(parse_commit(&format!("AYNA2 COMMIT2 {id}")).is_none());
        assert!(parse_commit(&format!("AYNA2 HELLO {id} {hash}")).is_none());
        // COMMIT2 özeti: SHA256("win_pub|id|ad").
        assert_eq!(
            commit_digest(&pubkey, id, "PC 1").unwrap(),
            hex(&crypto::sha256(format!("{pubkey}|{id}|PC 1").as_bytes()).unwrap())
        );
        assert_ne!(commit_digest(&pubkey, id, "PC 1"), commit_digest(&pubkey, id, "PC 2"));
        // HELLO adı: en çok 64 karakter; denetim, görünmez ve yön değiştiren karakter yok.
        let hello = |name: &str| parse_hello(&format!("AYNA2 HELLO {id} - {pubkey} {name}"));
        assert!(hello(&"ç".repeat(64)).is_some());
        assert!(hello(&"ç".repeat(65)).is_none());
        for bad in ['\u{0}', '\u{1F}', '\u{7F}', '\u{9F}', '\u{200B}', '\u{200F}', '\u{202A}', '\u{202E}', '\u{2060}', '\u{2064}', '\u{2066}', '\u{206F}', '\u{FEFF}', '\r'] {
            assert!(hello(&format!("PC{bad}x")).is_none(), "{:#x}", bad as u32);
        }
        for ok in ['\u{A0}', '\u{2065}', '\u{2010}', 'ğ', '中'] {
            assert!(hello(&format!("PC{ok}x")).is_some(), "{:#x}", ok as u32);
        }
        let h = parse_hello(&format!("AYNA2 HELLO {id} - {pubkey} OFIS_PC")).unwrap();
        assert_eq!((h.id.as_str(), h.proof.as_str(), h.win_pub.as_str(), h.raw_name.as_str()), (id, "-", pubkey.as_str(), "OFIS_PC"));
        // Ad boşluk içerebilir ve boş olabilir.
        assert_eq!(parse_hello(&format!("AYNA2 HELLO {id} - {pubkey} a b  c")).unwrap().raw_name, "a b  c");
        assert_eq!(parse_hello(&format!("AYNA2 HELLO {id} - {pubkey}")).unwrap().raw_name, "");
        assert!(parse_hello(&format!("AYNA2 HELLO {id} - {}", &pubkey[2..])).is_none());
        assert!(parse_hello(&format!("AYNA2 HELLO {id}  {pubkey} x")).is_none());
        assert!(parse_hello("AYNA2 HELLO").is_none());
        assert_eq!(sas_code(&[0, 0x01, 0xE2, 0x40]).as_deref(), Some("123 456"));
        assert_eq!(sas_code(&[0, 0, 0, 7]).as_deref(), Some("000 007"));
        assert!(sas_code(&[1, 2]).is_none());
    }

    /// İki taraf (istemci mac.rs'teki gibi, sunucu bu dosyadaki gibi) aynı anahtarları, kodu ve imzaları üretir.
    #[test]
    fn handshake_crypto_matches_the_client() {
        let (client, server) = (EcdhKey::generate().unwrap(), EcdhKey::generate().unwrap());
        let (win_pub, host_pub) = (hex(&client.public_x963().unwrap()), hex(&server.public_x963().unwrap()));
        let id = hex(&crypto::random::<16>().unwrap());
        let nonce = hex(&crypto::random::<16>().unwrap());
        let commit = hex(&crypto::sha256(format!("{win_pub}|{id}|PC_1").as_bytes()).unwrap());
        let commit = parse_commit(&format!("AYNA2 COMMIT2 {id} {commit}")).unwrap();
        let hello = parse_hello(&format!("AYNA2 HELLO {id} - {win_pub} PC_1")).unwrap();
        assert_eq!(Some(commit.hash.clone()), commit_digest(&hello.win_pub, &hello.id, &hello.raw_name));
        // Aradaki biri adı değiştirirse özet tutmaz (doğrulama kodu adla eşitlenemez).
        let forged = parse_hello(&format!("AYNA2 HELLO {id} - {win_pub} PC_2")).unwrap();
        assert_ne!(Some(commit.hash.clone()), commit_digest(&forged.win_pub, &forged.id, &forged.raw_name));

        let t = transcript(&nonce, &host_pub, &hello);
        assert_eq!(t, format!("AYNA2|{nonce}|{host_pub}|{win_pub}|{id}|PC_1"));
        let s_shared = server.agree(&unhex(&win_pub).unwrap()).unwrap();
        let c_shared = client.agree(&unhex(&host_pub).unwrap()).unwrap();
        let c = |info: &str, n| crypto::hkdf(&c_shared, &[], format!("{info}|{t}").as_bytes(), n).unwrap();
        assert_eq!(derive(&s_shared, &t, "keys", 64).unwrap(), c("keys", 64));
        assert_eq!(sas_code(&derive(&s_shared, &t, "sas", 4).unwrap()), sas_code(&c("sas", 4)));

        // İstemcinin gönderdiği sunucuda açılır, tersi de.
        let keys = derive(&s_shared, &t, "keys", 64).unwrap();
        let (mut client_tx, mut server_rx) = (Aead::new(&c("keys", 64)[..32]).unwrap(), Aead::new(&keys[..32]).unwrap());
        assert_eq!(server_rx.open(&client_tx.seal(&[MSG_PING, 1]).unwrap()).unwrap(), [MSG_PING, 1]);
        let (mut server_tx, mut client_rx) = (Aead::new(&keys[32..]).unwrap(), Aead::new(&c("keys", 64)[32..]).unwrap());
        assert_eq!(client_rx.open(&server_tx.seal(&[MSG_VIDEO]).unwrap()).unwrap(), [MSG_VIDEO]);

        // OK NEW: istemci yeni anahtarı kendisi türetip imzayı doğrular.
        let token = derive(&s_shared, &t, "token", 32).unwrap();
        let ok = proof(&token, &format!("ok|{t}")).unwrap();
        assert!(proof_matches(&c("token", 32), &format!("ok|{t}"), &ok));
        // Sonraki bağlantı: HELLO kayıtlı anahtarla imzalı; yanlış anahtar ya da başka T geçmez.
        let hello_proof = proof(&token, &format!("hello|{t}")).unwrap();
        assert!(proof_matches(&token, &format!("hello|{t}"), &hello_proof));
        assert!(!proof_matches(&[9u8; 32], &format!("hello|{t}"), &hello_proof));
        assert!(!proof_matches(&token, &format!("hello|{t}x"), &hello_proof));
        assert!(!proof_matches(&token, &format!("hello|{t}"), "-"));
        assert!(!proof_matches(&token, &format!("hello|{t}"), &hello_proof[..62]));
    }

    #[test]
    fn rate_limits() {
        let mut l = Limits::default();
        let now = Instant::now();
        let (a, b) = (Ipv4Addr::new(192, 168, 1, 5), Ipv4Addr::new(192, 168, 1, 6));
        for _ in 0..5 {
            assert!(l.allow_handshake(a, now));
        }
        assert!(!l.allow_handshake(a, now), "adres başına dakikada 5");
        assert!(l.allow_handshake(b, now));
        l.session_started(a);
        assert!(l.allow_handshake(a, now), "başarılı oturum sayılmaz");
        assert!(l.allow_handshake(a, now + MINUTE), "dakika geçince yeniden");
        // Toplam sınır: dakikada 20.
        let mut l = Limits::default();
        for i in 0..20u8 {
            assert!(l.allow_handshake(Ipv4Addr::new(10, 0, 0, i), now));
        }
        assert!(!l.allow_handshake(Ipv4Addr::new(10, 0, 1, 1), now));

        let mut l = Limits::default();
        assert!(l.may_ask(a, now));
        assert!(!l.may_ask(b, now), "aynı anda tek soru");
        l.asked(a, true, now);
        assert!(!l.may_ask(b, now + Duration::from_secs(5)), "sorular arası 10 sn");
        assert!(!l.may_ask(a, now + Duration::from_secs(60)), "reddedilen adres 10 dk sorulmaz");
        assert!(l.may_ask(b, now + Duration::from_secs(11)));
        l.asked(b, false, now + Duration::from_secs(11));
        assert!(l.may_ask(a, now + TEN_MINUTES + Duration::from_secs(1)));
        l.asked(a, false, now);
        // 10 dk'da en çok 6 soru.
        let mut l = Limits::default();
        for i in 0..6 {
            let t = now + Duration::from_secs(11 * i);
            assert!(l.may_ask(b, t));
            l.asked(b, false, t);
        }
        assert!(!l.may_ask(b, now + Duration::from_secs(120)));
        assert!(l.may_ask(b, now + TEN_MINUTES + Duration::from_secs(1)));
        // TCP kabulü (COMMIT öncesi): adres başına dakikada 10, toplam 60.
        let mut l = Limits::default();
        for _ in 0..10 {
            assert!(l.allow_accept(a, now));
        }
        assert!(!l.allow_accept(a, now));
        // Dakika dolunca eskiler düşer: şimdi 1 kayıt var, toplam 60'a 59 daha.
        assert!(l.allow_accept(a, now + MINUTE));
        for i in 0..59u8 {
            assert!(l.allow_accept(Ipv4Addr::new(10, 0, 0, i), now + MINUTE));
        }
        assert!(!l.allow_accept(Ipv4Addr::new(10, 0, 9, 9), now + MINUTE));
    }

    #[test]
    fn trusted_list_is_stored_encrypted() {
        let list = vec![Trusted { id: "ab".repeat(16), token: vec![5; 32], ip: Ipv4Addr::new(192, 168, 1, 9), name: "Ofis".into(), auto: true }];
        let sealed = seal_trusted(&list).unwrap();
        assert!(sealed.starts_with(DPAPI_PREFIX));
        assert!(!sealed.contains(&hex(&[5u8; 32])), "anahtar düz yazılmamalı");
        assert_eq!(open_trusted(&sealed), (list.clone(), false));
        // Eski düz kayıt okunur ve şifreli yazılması istenir; sorusuz izni düz kayıttan ALINMAZ (kayıt defterine düz
        // satır yazan bağlı cihaz kendine kalıcı erişim veremesin).
        let plain = format_trusted(&list);
        assert!(plain.contains(AUTO_SUFFIX));
        assert_eq!(open_trusted(&plain), (vec![Trusted { auto: false, ..list[0].clone() }], true));
        // Bozulmuş şifreli kayıt boş liste (çökme yok).
        let mut bad = sealed.clone();
        let last = bad.pop().unwrap();
        bad.push(if last == '0' { '1' } else { '0' });
        assert_eq!(open_trusted(&bad).0, vec![]);
        assert_eq!(open_trusted("dpapi:zz").0, vec![]);
        assert_eq!(seal_trusted(&[]).as_deref(), Some(""));
    }

    #[test]
    fn locally_disconnected_device_is_asked_again() {
        let id = "cd".repeat(16);
        assert!(!suspended(&id));
        suspend(&id);
        assert!(suspended(&id));
        assert!(!suspended(&"ef".repeat(16)));
    }

    #[test]
    fn trusted_list_round_trips() {
        let d = |n: u8, name: &str| Trusted { id: format!("{n:032x}"), token: vec![n; 32], ip: Ipv4Addr::new(192, 168, 0, n), name: name.into(), auto: n == 2 };
        let list = vec![d(1, "Ofis PC"), d(2, "Ev")];
        assert_eq!(parse_trusted(&format_trusted(&list)), list);
        // Ad içindeki satır sonu ve yön karakterleri listeyi bozmaz.
        let tricky = vec![d(3, "kötü\nfffffffffffffffffffffffffffffff0 x 1.2.3.4 sahte\u{202E}")];
        let back = parse_trusted(&format_trusted(&tricky));
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, tricky[0].id);
        assert!(!back[0].name.contains('\n') && !back[0].name.contains('\u{202E}'));
        // Bozuk satırlar atlanır.
        let text = format!(
            "{}\nkısa\n{} {} 1.2.3.4 a\n{} {} 999.1.1.1 b\n{} {} 10.0.0.1\n",
            format_trusted(&[d(4, "x")]),
            "z".repeat(32),
            "00".repeat(32),
            "a".repeat(32),
            "00".repeat(32),
            "b".repeat(32),
            "00".repeat(31),
        );
        let parsed = parse_trusted(&text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, d(4, "x").id);
        // Adsız kayıt "Windows" olur.
        let unnamed = parse_trusted(&format!("{} {} 10.0.0.2", "c".repeat(32), "11".repeat(32)));
        assert_eq!(unnamed[0].name, "Windows");
    }

    /// Eski kayıtta politika yok: "her seferinde sor". Yeni biçim yalnız sorusuz cihazın adresine ek koyar.
    #[test]
    fn trust_policy_is_stored_and_old_records_ask() {
        let (id, token) = ("ab".repeat(16), "05".repeat(32));
        let old = parse_trusted(&format!("{id} {token} 192.168.1.9 Ofis PC"));
        assert_eq!((old.len(), old[0].auto, old[0].name.as_str()), (1, false, "Ofis PC"));
        // Sorulan cihazın satırı eski biçimin aynısı (eski sürüm de okur).
        assert_eq!(format_trusted(&old), format!("{id} {token} 192.168.1.9 Ofis PC"));
        let auto = vec![Trusted { auto: true, ..old[0].clone() }];
        let line = format_trusted(&auto);
        assert_eq!(line, format!("{id} {token} 192.168.1.9/sorusuz Ofis PC"));
        assert_eq!(parse_trusted(&line), auto);
        // Eski sürümün ayrıştırması (adres alanı) sorusuz satırı atlar: cihaz yeniden sorulur.
        assert!(line.split(' ').nth(2).unwrap().parse::<Ipv4Addr>().is_err());
        // Politika karşı tarafın verdiği adla elde edilemez.
        for name in ["/sorusuz", "/sorusuz PC", "1.2.3.4/sorusuz"] {
            assert!(!parse_trusted(&format!("{id} {token} 192.168.1.9 {name}"))[0].auto, "{name}");
        }
        for bad in ["192.168.1.9/", "192.168.1.9/evet", "192.168.1.9/sorusuz/sorusuz"] {
            assert!(parse_trusted(&format!("{id} {token} {bad} PC")).is_empty(), "{bad}");
        }
    }

    #[test]
    fn only_a_proven_unsuspended_auto_device_skips_the_question() {
        let k = |auto| Trusted { id: "ab".repeat(16), token: vec![1; 32], ip: Ipv4Addr::new(10, 0, 0, 1), name: "x".into(), auto };
        assert!(connects_silently(Some(&k(true)), true, false));
        assert!(!connects_silently(Some(&k(false)), true, false), "kutu işaretsiz: her seferinde sorulur");
        assert!(!connects_silently(Some(&k(true)), false, false), "kimliğini kanıtlayamadı");
        assert!(!connects_silently(Some(&k(true)), true, true), "yerelde kesildi");
        assert!(!connects_silently(None, true, false));
    }

    #[test]
    fn question_asks_for_the_code_only_without_proof() {
        let k = Trusted { id: "ab".repeat(16), token: vec![1; 32], ip: Ipv4Addr::new(10, 0, 0, 1), name: "Ofis".into(), auto: false };
        let ask = |known: Option<&Trusted>, authenticated, last| {
            question(&Ask { name: "Ofis".into(), ip: Ipv4Addr::new(10, 0, 0, last), id: "ab".repeat(16), sas: "123 456".into(), known: known.cloned(), authenticated, twin: false })
        };
        assert!(ask(None, false, 1).contains("123 456"));
        assert!(ask(Some(&k), false, 1).contains("123 456"));
        for last in [1, 2] {
            let q = ask(Some(&k), true, last);
            assert!(!q.contains("123 456") && q.contains("…ABABAB"), "{q}");
        }
        assert!(ask(Some(&k), true, 2).contains("10.0.0.1"), "eski adres de söylenir");
    }

    fn sample_question() -> Question {
        let r = |left: i32, top: i32| RECT { left, top, right: left + 50, bottom: top + 20 };
        let f = HFONT::default();
        let s = String::new;
        Question {
            title: s(),
            text: s(),
            deny_text: s(),
            allow_text: s(),
            trust_text: s(),
            title_font: f,
            font: f,
            title_rect: r(0, 0),
            body: r(0, 0),
            trust_row: r(0, 100),
            deny: r(0, 200),
            allow: r(100, 200),
            ready: false,
            trust: false,
            pressed: None,
            answer: None,
        }
    }

    /// Kutucuk ve "İzin ver" ilk anda ölü, klavye yalnız reddeder.
    #[test]
    fn approval_needs_a_deliberate_click() {
        let click = |q: &mut Question, x: i32, y: i32| {
            q.pressed = q.hit(x, y);
            q.release(x, y)
        };
        let mut q = sample_question();
        assert!(!click(&mut q, 5, 105) && !q.trust, "süre dolmadan kutucuk işaretlenmez");
        assert!(!click(&mut q, 105, 205) && q.answer.is_none());
        q.ready = true;
        assert!(click(&mut q, 105, 205));
        assert_eq!(q.answer, Some(Reply { allow: true, trust: false }), "kutucuk kendiliğinden işaretsiz");

        let mut q = Question { ready: true, ..sample_question() };
        assert!(!click(&mut q, 5, 105) && q.trust);
        assert!(click(&mut q, 105, 205));
        assert_eq!(q.answer, Some(Reply { allow: true, trust: true }));
        // Reddederken kutucuk anlamsız.
        let mut q = Question { ready: true, trust: true, ..sample_question() };
        assert!(click(&mut q, 5, 205));
        assert_eq!(q.answer, Some(Reply { allow: false, trust: false }));
        // Başka yerde bırakılan tıklama sayılmaz.
        let mut q = Question { ready: true, ..sample_question() };
        q.pressed = q.hit(105, 205);
        assert!(!q.release(5, 105) && q.answer.is_none() && !q.trust);
        for vk in [VK_RETURN.0, VK_SPACE.0, VK_ESCAPE.0] {
            let mut q = Question { ready: true, trust: true, ..sample_question() };
            assert!(q.key(vk));
            assert_eq!(q.answer, Some(Reply { allow: false, trust: false }));
        }
        let mut q = Question { ready: true, ..sample_question() };
        assert!(!q.key(b'T' as u16) && q.answer.is_none() && !q.trust);
    }

    /// Elle: `AYNA_ONIZLEME=<klasör> cargo test --release --locked question_preview -- --ignored`. Onay penceresini
    /// belleğe çizer; ekranda hiçbir şey açılmaz.
    #[test]
    #[ignore]
    fn question_preview() {
        let Ok(dir) = std::env::var("AYNA_ONIZLEME").map(std::path::PathBuf::from) else { return };
        let k = Trusted { id: "ab".repeat(16), token: vec![1; 32], ip: Ipv4Addr::new(10, 0, 0, 1), name: "OFİS-PC".into(), auto: false };
        for (i, (known, scale)) in [(None, 1.0f32), (Some(k), 1.5)].into_iter().enumerate() {
            let authenticated = known.is_some();
            let text = question(&Ask { name: "OFİS-PC".into(), ip: Ipv4Addr::new(10, 0, 0, 1), id: "ab".repeat(16), sas: "123 456".into(), known, authenticated, twin: !authenticated });
            unsafe {
                let (mut q, w, h) = lay_out_question("Ayna: bağlantı isteği", &text, scale);
                (q.ready, q.trust) = (authenticated, authenticated);
                let dc = CreateCompatibleDC(HDC::default());
                let screen = GetDC(HWND::default());
                let bmp = CreateCompatibleBitmap(screen, w, h);
                ReleaseDC(HWND::default(), screen);
                let old = SelectObject(dc, bmp);
                draw_question(&q, dc, RECT { left: 0, top: 0, right: w, bottom: h });
                SelectObject(dc, old);
                let mut info = BITMAPINFO::default();
                info.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
                let mut px = vec![0u8; (w * h * 4) as usize];
                GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
                let _ = DeleteObject(bmp);
                let _ = DeleteDC(dc);
                std::fs::write(dir.join(format!("onay_{i}_{w}x{h}.raw")), px).unwrap();
            }
        }
    }

    #[test]
    fn lock_state_machine() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = ScreenWatch::new();
        // Oturum açılırken yakalama henüz kurulmadı, sonra kuruldu: söylenecek bir şey yok.
        assert_eq!(w.step(false, false, true, at(0)), None);
        assert_eq!(w.step(false, false, false, at(200)), None);
        // Win+L: hemen bildirilir, yinelenmez; güvenli masaüstü de açıktır ama asıl neden kilit.
        assert_eq!(w.step(true, true, false, at(1000)), Some(Screen::Locked));
        assert_eq!(w.step(true, true, true, at(60_000)), None);
        // Kilit kalktı; yakalama yeniden kurulana dek "açık" denmez.
        assert_eq!(w.step(false, false, true, at(61_000)), None);
        assert_eq!(w.step(false, false, false, at(61_500)), Some(Screen::Open));
        // UAC sorusu.
        assert_eq!(w.step(false, true, false, at(70_000)), Some(Screen::Secure));
        assert_eq!(w.step(false, false, true, at(71_000)), None);
        assert_eq!(w.step(false, false, false, at(71_100)), Some(Screen::Open));
        // Çözünürlük değişimindeki kısa kayıp bildirilmez, uzun süren bildirilir.
        assert_eq!(w.step(false, false, true, at(80_000)), None);
        assert_eq!(w.step(false, false, false, at(81_000)), None);
        assert_eq!(w.step(false, false, true, at(90_000)), None);
        assert_eq!(w.step(false, false, true, at(92_900)), None);
        assert_eq!(w.step(false, false, true, at(93_000)), Some(Screen::Unavailable));
        // Yakalanamazken kilitlendi, kilit kalkınca süre baştan sayılır.
        assert_eq!(w.step(true, false, true, at(94_000)), Some(Screen::Locked));
        assert_eq!(w.step(false, false, true, at(99_000)), None);
        assert_eq!(w.step(false, false, true, at(101_900)), None);
        assert_eq!(w.step(false, false, true, at(102_000)), Some(Screen::Unavailable));
        for s in [Screen::Open, Screen::Locked, Screen::Secure, Screen::Unavailable] {
            assert_eq!(Screen::from_code(s as u8), s);
        }
        assert_eq!(Screen::from_code(99), Screen::Open);
    }

    #[test]
    fn elevated_hint_is_rare() {
        let t0 = Instant::now();
        let mut h = ElevatedHint::default();
        assert!(h.due(t0) && !h.due(t0 + Duration::from_millis(100)) && h.due(t0 + ELEVATED_EVERY));
        h.told = Some(t0);
        assert!(!h.due(t0 + ELEVATED_AGAIN - Duration::from_secs(1)) && h.due(t0 + ELEVATED_AGAIN));
        unsafe {
            assert!(!window_out_of_reach(HWND::default()));
            // Kendi bütünlüğümüz okunur (orta ya da yüksek).
            assert!(integrity(GetCurrentProcess()).unwrap() >= 0x1000);
        }
    }

    /// `handshake`, gerçek sokette, 127.0.0.1'de; `ip`: istemci bu adresten gelmiş sayılır. Döner: istemcinin gördüğü
    /// satırlar (HI'den sonra), eşleşme anahtarı ve sunucunun sonucu.
    fn shake(id: &str, key: Option<&[u8]>, ip: Ipv4Addr) -> (Vec<String>, Vec<u8>, bool) {
        forget_limits_for_tests();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        let host = std::thread::spawn(move || {
            server.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
            let mut writer = server.try_clone().unwrap();
            let granted = handshake(&mut BufReader::new(server), &mut writer, ip, GENERATION.load(Ordering::SeqCst));
            granted.map(|g| deactivate(g.serial)).is_ok()
        });
        stream.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let ecdh = EcdhKey::generate().unwrap();
        let win_pub = hex(&ecdh.public_x963().unwrap());
        writeln!(writer, "AYNA2 COMMIT2 {id} {}", commit_digest(&win_pub, id, "DENEME").unwrap()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let hi = read_line(&mut reader, deadline).unwrap();
        let p: Vec<&str> = hi.split(' ').collect();
        let t = format!("AYNA2|{}|{}|{win_pub}|{id}|DENEME", p[2], p[3]);
        let shown = key.map_or("-".to_string(), |k| proof(k, &format!("hello|{t}")).unwrap());
        writeln!(writer, "AYNA2 HELLO {id} {shown} {win_pub} DENEME").unwrap();
        let token = derive(&ecdh.agree(&unhex(p[3]).unwrap()).unwrap(), &t, "token", 32).unwrap();
        let mut lines = Vec::new();
        while let Some(line) = read_line(&mut reader, deadline) {
            let more = line == "AYNA2 WAIT";
            // "OK SAME <imza>" → "OK SAME".
            lines.push(line.split(' ').skip(1).take(2).collect::<Vec<_>>().join(" "));
            if !more {
                break;
            }
        }
        (lines, token, host.join().unwrap())
    }

    /// Güven politikası ve gösterge kuralı uçtan uca (yakalama ve girdi yok; ayarlar bellekte).
    #[test]
    fn handshake_follows_the_trust_policy_and_the_indicator() {
        store::set_flag(ENABLED_SETTING, true);
        ENABLED.store(2, Ordering::SeqCst);
        AUTO_APPROVE.store(true, Ordering::SeqCst);
        INDICATOR.store(1, Ordering::SeqCst);
        let id = hex(&crypto::random::<16>().unwrap());
        let (home, cafe) = (Ipv4Addr::new(192, 168, 1, 5), Ipv4Addr::new(192, 168, 7, 7));
        let policy = || trusted_devices().into_iter().find(|d| d.id == id).map(|d| (d.auto, d.ip));

        let (lines, token, ok) = shake(&id, None, home);
        assert_eq!((lines, ok), (vec!["WAIT".into(), "OK NEW".into()], true));
        assert_eq!(policy(), Some((false, "192.168.1.5".into())), "kutu işaretlenmedi");
        // İşaretsiz: aynı adresten, kimliğini kanıtlasa da her seferinde sorulur; anahtar aynı kalır.
        for _ in 0..2 {
            assert_eq!(shake(&id, Some(&token), home).0, ["WAIT", "OK SAME"]);
        }
        // Kutu işaretlendi: bundan sonra sorulmaz, adres değişse de.
        TRUST.store(true, Ordering::SeqCst);
        assert_eq!(shake(&id, Some(&token), home).0, ["WAIT", "OK SAME"]);
        TRUST.store(false, Ordering::SeqCst);
        assert_eq!(shake(&id, Some(&token), home).0, ["OK SAME"]);
        assert_eq!(shake(&id, Some(&token), cafe).0, ["OK SAME"]);
        assert_eq!(policy(), Some((true, "192.168.7.7".into())), "son adres yazılır, politika kalır");
        // Yerelde kesildi: 10 dk boyunca sorusuz cihaz da sorulur. İşaretlemeden izin verilirse hep sorulur.
        suspend(&id);
        assert_eq!(shake(&id, Some(&token), home).0, ["WAIT", "OK SAME"]);
        assert_eq!(policy().map(|p| p.0), Some(false));
        // Yeniden işaretlenirse askı da biter.
        TRUST.store(true, Ordering::SeqCst);
        assert_eq!(shake(&id, Some(&token), home).0, ["WAIT", "OK SAME"]);
        TRUST.store(false, Ordering::SeqCst);
        assert_eq!(shake(&id, Some(&token), home).0, ["OK SAME"]);
        // Oturum açılamazsa kutucuk kalıcı olmaz.
        set_auto(&id, false);
        TRUST.store(true, Ordering::SeqCst);
        INDICATOR.store(2, Ordering::SeqCst);
        assert_eq!(shake(&id, Some(&token), home).0, ["WAIT", "OFF"]);
        assert_eq!(policy().map(|p| p.0), Some(false), "açılmayan oturumda sorusuz yazıldı");
        TRUST.store(false, Ordering::SeqCst);
        set_auto(&id, true);
        // Gösterge gösterilemiyorsa oturum açılmaz, sorusuz cihazda da.
        INDICATOR.store(2, Ordering::SeqCst);
        let (lines, _, ok) = shake(&id, Some(&token), home);
        assert_eq!((lines, ok), (vec!["OFF".into()], false));
        assert!(viewer().is_none(), "reddedilen oturum kayıtlı kalmaz");
        INDICATOR.store(1, Ordering::SeqCst);
        // Yanlış anahtar sorusuz geçemez; izin verilirse yeni eşleşme "her seferinde sor" başlar.
        let (lines, fresh, _) = shake(&id, Some(&[1u8; 32]), home);
        assert_eq!(lines, ["WAIT", "OK NEW"]);
        assert_eq!(policy().map(|p| p.0), Some(false));
        // Ayarlar'daki anahtar.
        set_auto(&id, true);
        assert_eq!(shake(&id, Some(&fresh), home).0, ["OK SAME"]);
        set_auto(&id, false);
        assert_eq!(shake(&id, Some(&fresh), home).0, ["WAIT", "OK SAME"]);
        forget(&id);
        assert_eq!(policy(), None);
    }

    #[test]
    fn displayed_names_have_no_hidden_characters() {
        for empty in ["", " ", "\u{3164}", "\u{115F}\u{1160}", "\u{2800}\u{AD}", "\u{34F}\u{61C}\u{180E}", "\u{A0}\u{3000}", "\u{E0041}"] {
            assert_eq!(display_name(empty), "Windows", "{empty:?}");
        }
        assert_eq!(display_name("OF\u{3164}IS\u{AD}-PC"), "OFIS-PC");
        assert_eq!(display_name(" Ofis\u{3000}\u{2800} PC "), "Ofis PC");
        assert_eq!(display_name("Büro-PC 中文"), "Büro-PC 中文");
        // Kabul kuralı değişmedi (Mac ajanı ve istemciyle ortak).
        assert!(valid_hello_name("a\u{3164}b") && valid_hello_name("a\u{AD}b") && !valid_hello_name("a\u{200B}b"));
    }

    #[test]
    fn a_stranger_with_a_trusted_name_is_pointed_out() {
        let ask = |twin| question(&Ask { name: "Ofis".into(), ip: Ipv4Addr::LOCALHOST, id: "ab".repeat(16), sas: "123 456".into(), known: None, authenticated: false, twin });
        let warning = i18n::t("Bu adla güvendiğiniz başka bir cihaz var; bu o cihaz değil.", "You already trust another device with this name; this is not that device.");
        assert!(ask(true).contains(warning) && !ask(false).contains(warning));
    }

    #[test]
    fn only_hardware_clicks_count_while_watched() {
        use windows::Win32::UI::Input::{IMO_INJECTED, IMO_SYSTEM, IMO_UNAVAILABLE};
        for origin in [None, Some(IMO_INJECTED), Some(IMO_UNAVAILABLE), Some(IMO_SYSTEM)] {
            assert!(remote_click(true, origin) && !remote_click(false, origin));
        }
        assert!(!remote_click(true, Some(IMO_HARDWARE)));
    }

    #[test]
    fn ctrl_v_is_told_from_other_shortcuts() {
        let keys = |k: &[u16]| Input { keys: k.to_vec(), ..Input::default() }.only_ctrl();
        assert!(keys(&[0x1D]) && keys(&[0xE01D, 0x1E]));
        assert!(!keys(&[]) && !keys(&[0x1D, 0x2A]) && !keys(&[0x1D, 0x38]) && !keys(&[0xE05B]));
    }

    #[test]
    fn a_refused_address_is_told_apart_from_a_busy_question() {
        let (mut l, now, a) = (Limits::default(), Instant::now(), Ipv4Addr::new(192, 168, 1, 5));
        assert!(l.may_ask(a, now) && !l.may_ask(a, now) && !l.refused(a, now), "sık soruldu, reddedilmedi");
        l.asked(a, true, now);
        assert!(l.refused(a, now) && !l.refused(a, now + TEN_MINUTES));
    }

    #[test]
    fn input_messages_are_bounds_checked() {
        assert_eq!(parse_input(&mac::mouse_move(1, 65535)), Some(InputEvent::Move { x: 1, y: 65535 }));
        assert_eq!(parse_input(&mac::mouse_button(1, true, 2, 3)), Some(InputEvent::Button { button: 1, down: true, x: 2, y: 3 }));
        assert_eq!(parse_input(&mac::scroll(-36, 72)), Some(InputEvent::Scroll { dx: -36, dy: 72 }));
        assert_eq!(parse_input(&mac::key(0x37, false)), Some(InputEvent::Key { code: 0x37, down: false }));
        for full in [mac::mouse_move(1, 2), mac::mouse_button(0, true, 1, 2), mac::scroll(1, 2), mac::key(1, true)] {
            for n in 0..full.len() {
                assert_eq!(parse_input(&full[..n]), None, "{:?}", &full[..n]);
            }
        }
        assert_eq!(parse_input(&[0x99, 1, 2, 3, 4]), None);
        // Tekerlek: bir çentik (120) istemcide 36 px, burada yeniden 120; küçük adımlar kaybolmaz.
        let mut acc = 0;
        assert_eq!(wheel_delta(&mut acc, 36), 120);
        assert_eq!(wheel_delta(&mut acc, -36), -120);
        let total: i32 = (0..3).map(|_| wheel_delta(&mut acc, 1) as i32).sum();
        assert_eq!(total, 10);
        let mut acc = 0;
        assert_eq!(wheel_delta(&mut acc, i16::MAX), i16::MAX);
    }

    #[test]
    fn cursor_messages_match_the_client_format() {
        let hidden = cursor_message(false, None, 2.0);
        assert_eq!(hidden.len(), 9 + 16);
        assert_eq!(hidden[..9], [MSG_CURSOR, 0, 0, 0, 0, 0, 2, 0, 2]);
        assert_eq!(cursor_message(true, None, 2.0), [MSG_CURSOR, 0, 0, 0, 0, 0, 0, 0, 0]);
        // 2×1, yarı saydam beyaz ve saydam: önceden çarpılır; 2× ölçekte boyut ve sıcak nokta ikiye katlanır.
        let shape = PointerShape { width: 2, height: 1, hot_x: 1, hot_y: 0, bgra: vec![255, 255, 255, 128, 10, 20, 30, 0] };
        let m = cursor_message(true, Some(&shape), 1.0);
        assert_eq!(m, [MSG_CURSOR, 0, 1, 0, 0, 0, 2, 0, 1, 128, 128, 128, 128, 0, 0, 0, 0]);
        let m = cursor_message(true, Some(&shape), 2.0);
        let be = |i: usize| u16::from_be_bytes([m[i], m[i + 1]]) as usize;
        assert_eq!((be(1), be(3), be(5), be(7)), (2, 0, 4, 2));
        assert_eq!(m.len(), 9 + 4 * 2 * 4);
        // İstemci 256'dan büyüğünü almaz; bozuk şekil ok olur.
        let big = PointerShape { width: 200, height: 100, hot_x: 199, hot_y: 99, bgra: vec![255; 200 * 100 * 4] };
        let m = cursor_message(true, Some(&big), 2.0);
        let be = |i: usize| u16::from_be_bytes([m[i], m[i + 1]]) as usize;
        assert_eq!((be(5), be(7)), (256, 128));
        assert!(be(1) < 256 && be(3) < 128);
        assert_eq!(m.len(), 9 + 256 * 128 * 4);
        let broken = PointerShape { width: 4, height: 4, hot_x: 0, hot_y: 0, bgra: vec![0; 10] };
        assert_eq!(cursor_message(true, Some(&broken), 2.0).len(), 9);
    }

    #[test]
    fn only_local_private_subnets_are_accepted() {
        let nets = [(u32::from(Ipv4Addr::new(192, 168, 1, 0)), u32::from(Ipv4Addr::new(255, 255, 255, 0)))];
        assert!(in_subnets(Ipv4Addr::new(192, 168, 1, 77), &nets));
        assert!(!in_subnets(Ipv4Addr::new(192, 168, 2, 77), &nets));
        assert!(!in_subnets(Ipv4Addr::new(8, 8, 8, 8), &[(0, 0)]), "maske 0 her şeyi kabul etmez");
        assert!(is_private(Ipv4Addr::new(10, 1, 2, 3)) && is_private(Ipv4Addr::new(169, 254, 1, 1)));
        assert!(!is_private(Ipv4Addr::new(8, 8, 8, 8)) && !is_private(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(!is_local_peer(Ipv4Addr::new(8, 8, 8, 8)));
        // Bu makinede en az bir bağdaştırıcı okunur (geri döngü hariç).
        println!("yerel alt ağlar: {:?}", local_subnets().iter().map(|&(n, m)| (Ipv4Addr::from(n), Ipv4Addr::from(m))).collect::<Vec<_>>());
        assert_eq!(screen_message(1920, 1080), [MSG_SCREEN, 0x07, 0x80, 0x04, 0x38]);
        assert!(valid_code("123456789") && !valid_code("012345678") && !valid_code("12345678") && !valid_code("12345678a"));
    }

    /// İstemci tarafı, mac.rs `session`'daki el sıkışmanın birebir eşdeğeri. Ekran görüntüsünü (MSG_SCREEN ve ilk
    /// anahtar kare) alıp yoklar, sonra ayrılır. Hiçbir girdi iletisi göndermez. (onay türü, yeni anahtar)
    fn client_session(port: u16, id: &str, key: Option<&[u8]>) -> (String, Vec<u8>, bool) {
        let began = Instant::now();
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let ecdh = EcdhKey::generate().unwrap();
        let win_pub = hex(&ecdh.public_x963().unwrap());
        let name = "TEST_ISTEMCI";
        // COMMIT2: açık anahtar, kimlik ve ad önceden bağlanır.
        let commit = hex(&crypto::sha256(format!("{win_pub}|{id}|{name}").as_bytes()).unwrap());
        writer.write_all(format!("AYNA2 COMMIT2 {id} {commit}\n").as_bytes()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let hi = read_line(&mut reader, deadline).unwrap();
        let p: Vec<&str> = hi.split(' ').collect();
        assert_eq!((p[0], p[1], p.len()), ("AYNA2", "HI", 4), "{hi}");
        let (nonce, host_pub) = (p[2], p[3]);
        let shared = ecdh.agree(&unhex(host_pub).unwrap()).unwrap();
        let t = format!("AYNA2|{nonce}|{host_pub}|{win_pub}|{id}|{name}");
        let proof_text = key.map_or("-".to_string(), |k| proof(k, &format!("hello|{t}")).unwrap());
        writer.write_all(format!("AYNA2 HELLO {id} {proof_text} {win_pub} {name}\n").as_bytes()).unwrap();
        let d = |info: &str, n| crypto::hkdf(&shared, &[], format!("{info}|{t}").as_bytes(), n).unwrap();
        let keys = d("keys", 64);
        let sas = sas_code(&d("sas", 4)).unwrap();
        let mut waited = false;
        let (kind, token) = loop {
            let line = read_line(&mut reader, deadline).unwrap();
            let parts: Vec<&str> = line.split(' ').collect();
            match parts.as_slice() {
                ["AYNA2", "WAIT"] => {
                    waited = true;
                    println!("  WAIT (doğrulama kodu {sas})");
                }
                ["AYNA2", "OK", kind, ok] => {
                    let token = if *kind == "NEW" { d("token", 32) } else { key.unwrap().to_vec() };
                    assert!(proof_matches(&token, &format!("ok|{t}"), ok), "OK imzası doğrulanmadı");
                    break (kind.to_string(), token);
                }
                _ => panic!("beklenmeyen yanıt: {line}"),
            }
        };
        println!("  AYNA2 OK {kind} ({} ms)", began.elapsed().as_millis());
        let mut tx = Aead::new(&keys[..32]).unwrap();
        let mut rx = Aead::new(&keys[32..]).unwrap();
        let mut send = |w: &mut TcpStream, m: &[u8]| {
            let sealed = tx.seal(m).unwrap();
            w.write_all(&(sealed.len() as u32).to_be_bytes()).unwrap();
            w.write_all(&sealed).unwrap();
        };
        send(&mut writer, &[MSG_LOCAL_CURSOR]);
        let mut ping = vec![MSG_PING];
        ping.extend_from_slice(&42u64.to_be_bytes());
        send(&mut writer, &ping);
        let (mut screen, mut first_key, mut pong, mut cursor, mut agent, mut videos) = (None, None, false, None, None, 0);
        let until = Instant::now() + Duration::from_secs(15);
        while Instant::now() < until && (screen.is_none() || first_key.is_none() || !pong || cursor.is_none() || videos < 2) {
            let mut len = [0u8; 4];
            if reader.read_exact(&mut len).is_err() {
                continue;
            }
            let mut frame = vec![0u8; u32::from_be_bytes(len) as usize];
            reader.read_exact(&mut frame).unwrap();
            let plain = rx.open(&frame).expect("sunucu çerçevesi doğrulanmadı");
            match plain[0] {
                MSG_SCREEN => screen = Some((u16::from_be_bytes([plain[1], plain[2]]), u16::from_be_bytes([plain[3], plain[4]]))),
                MSG_VIDEO => {
                    if videos == 0 {
                        assert_eq!(plain[1] & 1, 1, "ilk görüntü anahtar kare olmalı");
                        let sps = plain[2..].windows(4).any(|w| w[..3] == [0, 0, 1] && w[3] & 0x1F == 7);
                        first_key = Some((plain.len() - 2, sps, began.elapsed().as_millis()));
                    }
                    videos += 1;
                }
                MSG_PONG => {
                    assert_eq!(plain[1..9], 42u64.to_be_bytes());
                    pong = true;
                }
                MSG_CURSOR => cursor = Some(plain.len()),
                MSG_AGENT => agent = Some(u32::from_be_bytes([plain[1], plain[2], plain[3], plain[4]])),
                MSG_PC_STATE => println!("  ekran durumu: {:?}", &plain[1..]),
                MSG_STATE => println!("  not: {}", String::from_utf8_lossy(&plain[3..])),
                // İstemci istemedikçe ses, pano ya da dosya iletisi gelmez (eski sürümle uyum).
                other => panic!("istenmeyen ileti {other:#04x} ({} bayt)", plain.len()),
            }
        }
        println!(
            "  sürüm {agent:?}, ekran {screen:?}, ilk anahtar kare (bayt, SPS, ms) {first_key:?}, görüntü iletisi {videos}, \
             imleç iletisi {cursor:?} bayt, yoklama yanıtı {pong}"
        );
        assert!(screen.is_some() && first_key.is_some_and(|k| k.1) && pong && cursor.is_some());
        send(&mut writer, &[MSG_LEAVE]);
        (kind, token, waited)
    }

    /// Eski `COMMIT` (adı bağlamayan) ya da kuralı çiğneyen ad: sunucu DENY der.
    fn refused_line(port: u16, first: &str) -> String {
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        writer.write_all(format!("{first}\n").as_bytes()).unwrap();
        read_line(&mut reader, Instant::now() + Duration::from_secs(10)).unwrap_or_default()
    }

    fn wait_until_idle() {
        let wait = Instant::now();
        while active_name().is_some() && wait.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Elle: sunucu 127.0.0.1'de açılır, istemci (COMMIT2) el sıkışmasıyla "OK NEW"e (onay ve gösterge teyidi test
    /// kancasıyla verilir) ve ilk anahtar kareye dek gelinir; ardından sorularak SAME, sorusuz SAME, yerelde kesilmiş cihaz (sorulur),
    /// yanlış anahtar (NEW), eski COMMIT ve ad değiştirme (DENY) denenir. Ekranı YAKALAR, hiçbir fare/klavye
    /// girdisi vermez; ayarlar bellektedir (kayıt defterine yazılmaz).
    #[test]
    #[ignore]
    fn loopback_session_reaches_first_keyframe() {
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        store::set_flag(ENABLED_SETTING, true);
        ENABLED.store(2, Ordering::SeqCst);
        AUTO_APPROVE.store(true, Ordering::SeqCst);
        INDICATOR.store(1, Ordering::SeqCst);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let gen = GENERATION.load(Ordering::SeqCst);
        std::thread::spawn(move || serve(listener, gen));
        let id = hex(&crypto::random::<16>().unwrap());
        println!("kod {}, port {port}", code());
        // Aynı süreçte daha önce koşan test cihaz bırakmış olabilir.
        let before = trusted().len();
        println!("1. bağlantı (yeni cihaz):");
        let (kind, token, waited) = client_session(port, &id, None);
        assert_eq!((kind.as_str(), waited), ("NEW", true));
        assert_eq!(trusted().len(), before + 1);
        wait_until_idle();
        forget_limits_for_tests();
        println!("2. bağlantı (eşleşilmiş cihaz, her seferinde sorulur):");
        let (kind, _, waited) = client_session(port, &id, Some(&token));
        assert_eq!((kind.as_str(), waited), ("SAME", true));
        wait_until_idle();
        set_auto(&id, true);
        println!("   bağlantı (sorusuz cihaz):");
        let (kind, _, waited) = client_session(port, &id, Some(&token));
        assert_eq!((kind.as_str(), waited), ("SAME", false));
        wait_until_idle();
        // Bu bilgisayarda "Bağlantıyı kes" denmiş gibi: cihaz kimliğini kanıtlasa da yeniden sorulur.
        suspend(&id);
        forget_limits_for_tests();
        println!("3. bağlantı (yerelde kesilmiş, doğru anahtar):");
        let (kind, _, waited) = client_session(port, &id, Some(&token));
        assert_eq!((kind.as_str(), waited), ("SAME", true));
        wait_until_idle();
        forget_limits_for_tests();
        println!("4. bağlantı (yanlış anahtar):");
        let (kind, _, waited) = client_session(port, &id, Some(&[1u8; 32]));
        assert_eq!((kind.as_str(), waited), ("NEW", true));
        wait_until_idle();
        // Eski COMMIT (ad bağlanmamış) reddedilir.
        let commit = "a".repeat(64);
        let reply = refused_line(port, &format!("AYNA2 COMMIT {id} {commit}"));
        println!("5. bağlantı (eski COMMIT): {reply}");
        assert_eq!(reply, "AYNA2 DENY");
        // COMMIT2 ile bağlanan ama HELLO'da başka ad gönderen (doğrulama kodunu adla eşitlemeye çalışan) reddedilir.
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let ecdh = EcdhKey::generate().unwrap();
        let win_pub = hex(&ecdh.public_x963().unwrap());
        let commit = commit_digest(&win_pub, &id, "ASIL_AD").unwrap();
        writer.write_all(format!("AYNA2 COMMIT2 {id} {commit}\n").as_bytes()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        assert!(read_line(&mut reader, deadline).unwrap().starts_with("AYNA2 HI "));
        writer.write_all(format!("AYNA2 HELLO {id} - {win_pub} SAHTE_AD\n").as_bytes()).unwrap();
        let reply = read_line(&mut reader, deadline).unwrap();
        println!("6. bağlantı (COMMIT2'den sonra ad değişti): {reply}");
        assert_eq!(reply, "AYNA2 DENY");
        GENERATION.fetch_add(1, Ordering::SeqCst);
    }
}
