//! Uzak Masaüstü (RDP): görev çubuğundaki ikonun açtığı bilgisayar listesi paneli.
//!
//! Bağlantıyı Windows'un kendi istemcisi (mstsc) kurar: her bağlanışta o bilgisayar için bir .rdp
//! dosyası yazılıp mstsc'ye verilir. Parola burada ne sorulur ne saklanır; mstsc kendisi sorar ve
//! istenirse Kimlik Bilgisi Yöneticisi'nde tutar. Liste kayıt defterinde (`RdpListesi`), satır başına
//! `ad\tadres\tkullanıcı\tdonanım adresi`. Panel açıkken her bilgisayarın Uzak Masaüstü kapısına
//! bağlanılmayı denenerek açık olup olmadığı gösterilir; ağ taraması yerel /24 ağlarında aynı kapıyı
//! arar. Ağ işleri ayrı iş parçacıklarında: sonuç `PostMessageW` ile arayüze döner, panel donmaz.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_SHIFT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hub::{self, card_bg, card_bg_alpha, colorref, hit, palette, point, separator, text, Fonts, Palette, WM_MOUSELEAVE};
use crate::i18n::{t, tf};
use crate::taskbar::{self, fill, hex, Canvas, Device, WM_APP_SHOW, WM_APP_TOGGLE};
use crate::util::{self, height, width};
use crate::wol;

const CLASS: PCWSTR = w!("iPhoneAyna.UzakMasaustu");
const LIST_SETTING: PCWSTR = w!("RdpListesi");
const ENABLED_SETTING: PCWSTR = w!("RdpAcik");
/// Satıra tıklayınca: 1 pencerede, yoksa tam ekran (en son seçilen).
const WINDOWED_SETTING: PCWSTR = w!("RdpPencere");
const DEFAULT_PORT: u16 = 3389;
const MAX_PCS: usize = 64;

/// İş parçacıklarından: çevrimiçi denetimi ya da tarama ilerledi.
const WM_APP_RESULT: u32 = WM_APP + 70;
const WM_APP_SCAN: u32 = WM_APP + 71;
/// Formdaki alanlardan: Enter kaydeder, Esc vazgeçer.
const WM_APP_SAVE: u32 = WM_APP + 72;
const WM_APP_CANCEL: u32 = WM_APP + 73;
const TIMER_CHECK: usize = 1;
const CHECK_EVERY_MS: u32 = 10_000;
const CHECK_TIMEOUT: Duration = Duration::from_millis(700);
const SCAN_TIMEOUT: Duration = Duration::from_millis(400);
const SCAN_BATCH: usize = 64;

/// Ölçüler (96 DPI'da piksel).
const W: f32 = 360.0;
const TITLE_H: f32 = 52.0;
const ROW: f32 = 52.0;
const FOUND_ROW: f32 = 44.0;
const HEADER_H: f32 = 32.0;
const EMPTY_H: f32 = 112.0;
const FOOT_H: f32 = 60.0;
const MARGIN: f32 = 12.0;
const FIELD_STEP: f32 = 64.0;
const FORM_H: f32 = TITLE_H + 3.0 * FIELD_STEP + 120.0;

// ---------------------------------------------------------------------------------------------
// Kayıt: saf işlevler.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pc {
    pub name: String,
    /// "ad", "ad:kapı" ya da IPv4.
    pub addr: String,
    /// İsteğe bağlı; boşsa mstsc sorar.
    pub user: String,
    /// Wake-on-LAN için öğrenilen donanım adresi (boş olabilir).
    pub mac: String,
}

/// Satır sonu ve denetim karakterleri atılır: alan ne kayıttaki satır düzenini ne de .rdp dosyasını
/// bozabilir (ör. adrese gizlenmiş "\r\nalternate shell:s:…" ek ayar satırı olamaz).
pub fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')).collect::<String>().trim().to_string()
}

/// Bozuk ya da adressiz satırlar atlanır; adı boşsa adresi kullanılır.
pub fn parse(list: &str) -> Vec<Pc> {
    list.lines()
        .filter_map(|line| {
            let mut f = line.split('\t').map(clean);
            let name = f.next().unwrap_or_default();
            let addr = f.next().unwrap_or_default();
            let user = f.next().unwrap_or_default();
            let mac = f.next().filter(|m| wol::parse(m).is_some()).unwrap_or_default();
            if addr.is_empty() || !valid_addr(&addr) {
                return None;
            }
            Some(Pc { name: if name.is_empty() { addr.clone() } else { name }, addr, user, mac })
        })
        .take(MAX_PCS)
        .collect()
}

pub fn serialize(pcs: &[Pc]) -> String {
    pcs.iter().map(|p| [&p.name, &p.addr, &p.user, &p.mac].map(|f| clean(f)).join("\t")).collect::<Vec<_>>().join("\n")
}

/// "ad", "ad:kapı" ya da IPv4 → (ad, kapı). IPv6 ve geçersiz kapı desteklenmez.
pub fn split_addr(addr: &str) -> Option<(String, u16)> {
    let a = addr.trim();
    match a.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && !h.is_empty() => p.parse::<u16>().ok().filter(|&p| p > 0).map(|p| (h.to_string(), p)),
        Some(_) => None,
        None => (!a.is_empty()).then(|| (a.to_string(), DEFAULT_PORT)),
    }
}

/// Formdan gelen adres: bilgisayar adı ya da IP'de yalnız harf, rakam, nokta, tire, alt çizgi.
pub fn valid_addr(addr: &str) -> bool {
    split_addr(addr).is_some_and(|(h, _)| h.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_')))
}

/// Kayıttaki ve durum tablosundaki anahtar: büyük/küçük harf farkı yok.
fn key(addr: &str) -> String {
    addr.trim().to_lowercase()
}

/// .rdp dosyasının içeriği. `window` verilirse pencerede (o boyutta), yoksa tam ekran.
pub fn rdp_content(addr: &str, user: &str, window: Option<(i32, i32)>) -> String {
    let (addr, user) = (clean(addr), clean(user));
    let mut lines: Vec<String> = Vec::new();
    match window {
        Some((w, h)) => {
            lines.push("screen mode id:i:1".into());
            lines.push(format!("desktopwidth:i:{w}"));
            lines.push(format!("desktopheight:i:{h}"));
        }
        None => lines.push("screen mode id:i:2".into()),
    }
    lines.push("use multimon:i:0".into());
    lines.push(format!("full address:s:{addr}"));
    if !user.is_empty() {
        lines.push(format!("username:s:{user}"));
    }
    for fixed in [
        "dynamic resolution:i:1",
        "smart sizing:i:1",
        "redirectclipboard:i:1",
        "audiomode:i:0",
        "authentication level:i:2",
        "prompt for credentials:i:0",
    ] {
        lines.push(fixed.into());
    }
    lines.join("\r\n") + "\r\n"
}

/// Dosya adına uygun biçim: harf, rakam, boşluk, nokta, tire, alt çizgi kalır; Windows'un ayrılmış
/// adları (CON, COM1…) başına alt çizgi alır.
pub fn safe_file_name(name: &str) -> String {
    let mapped: String =
        name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') { c } else { '_' }).collect();
    let short: String = mapped.trim_matches(['.', ' ']).chars().take(60).collect();
    let short = short.trim_end_matches(['.', ' ']).to_string();
    if short.is_empty() {
        return "bilgisayar".into();
    }
    let stem = short.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    if reserved {
        format!("_{short}")
    } else {
        short
    }
}

/// Bir yerel adresin /24 ağındaki diğer adresler (1..254).
pub fn subnet_hosts(ip: Ipv4Addr) -> Vec<Ipv4Addr> {
    let o = ip.octets();
    (1..=254u8).map(|i| Ipv4Addr::new(o[0], o[1], o[2], i)).filter(|&a| a != ip).collect()
}

/// Taranacak adresler: her yerel /24 ağı bir kez; bu bilgisayarın kendi adresleri hariç.
pub fn scan_targets(local: &[Ipv4Addr]) -> Vec<Ipv4Addr> {
    let mut nets: Vec<[u8; 3]> = Vec::new();
    let mut out = Vec::new();
    for ip in local {
        let o = ip.octets();
        let net = [o[0], o[1], o[2]];
        if nets.contains(&net) {
            continue;
        }
        // En çok dört ağ: sanal ve VPN bağdaştırıcıları tek tıkla çok sayıda ağ taratmasın.
        if nets.len() == 4 {
            break;
        }
        nets.push(net);
        out.extend(subnet_hosts(*ip).into_iter().filter(|a| !local.contains(a)));
    }
    out
}

/// Ters DNS adının ilk parçası ("masaustu.fritz.box" → "masaustu").
pub fn short_host(name: &str) -> String {
    if name.parse::<Ipv4Addr>().is_ok() {
        return name.into();
    }
    name.split('.').next().filter(|s| !s.is_empty()).unwrap_or(name).to_string()
}

fn same_subnet(ip: Ipv4Addr, local: &[Ipv4Addr]) -> bool {
    local.iter().any(|l| l.octets()[..3] == ip.octets()[..3])
}

fn fmt_mac(m: &wol::HwAddr) -> String {
    m.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

// ---------------------------------------------------------------------------------------------
// Ayarlar.

thread_local! {
    /// Ayarlar penceresinin özeti için bilgisayar sayısı (her çizimde kayıt defteri okunmasın).
    static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
    static STATE: RefCell<Option<Panel>> = const { RefCell::new(None) };
    /// Alanların zemin fırçası, tema başına (açık mı, fırça).
    static BRUSH: Cell<(bool, isize)> = const { Cell::new((false, 0)) };
    /// Soru kutusu açıkken panel etkinliği kaybedince kapanmaz.
    static MODAL: Cell<bool> = const { Cell::new(false) };
    static EDIT_PREV: Cell<isize> = const { Cell::new(0) };
}

fn load() -> Vec<Pc> {
    let pcs = util::read_text_setting(LIST_SETTING).map(|s| parse(&s)).unwrap_or_default();
    COUNT.with(|c| c.set(Some(pcs.len())));
    pcs
}

fn save(pcs: &[Pc]) {
    if !util::write_text_setting(LIST_SETTING, &serialize(pcs)) {
        util::log("Uzak Masaüstü listesi kaydedilemedi.");
    }
    COUNT.with(|c| c.set(Some(pcs.len())));
}

pub fn enabled() -> bool {
    util::read_setting(ENABLED_SETTING) != Some(0)
}

/// Görev çubuğu ikonunu açar/kapatır (ayarlar penceresinden).
pub fn set_enabled(on: bool) {
    util::write_setting(ENABLED_SETTING, u32::from(on));
    taskbar::set_enabled(Device::Rdp, on);
    if !on {
        hide(panel_hwnd());
    }
}

/// Ayarlar penceresindeki kısa durum.
pub fn summary() -> String {
    if !enabled() {
        return t("Kapalı", "Off").into();
    }
    let n = COUNT.with(|c| c.get()).unwrap_or_else(|| load().len());
    match n {
        0 => t("Görev çubuğunda; henüz bilgisayar yok", "On the taskbar; no computers yet").into(),
        n => tf("Görev çubuğunda · {} bilgisayar", "On the taskbar · {} computers", &[&n]),
    }
}

fn windowed_default() -> bool {
    util::read_setting(WINDOWED_SETTING) == Some(1)
}

// ---------------------------------------------------------------------------------------------
// Bağlanma: .rdp dosyası + mstsc.

fn rdp_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("AynaMerkezi").join("Rdp")
}

/// Ada adresin kısa özeti eklenir: aynı adlı iki bilgisayar aynı dosyayı paylaşmasın (mstsc dosyayı geç
/// okursa yanlış bilgisayara bağlanırdı).
fn rdp_path(pc: &Pc) -> PathBuf {
    let tag = pc.addr.to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    rdp_dir().join(format!("{} {:06x}.rdp", safe_file_name(&pc.name), tag & 0xFF_FFFF))
}

/// Pencerede bağlanırken: ikonun monitöründeki çalışma alanının %80'i (4'ün katı).
unsafe fn window_size() -> (i32, i32) {
    let mon = match taskbar::icon_rect_for(Device::Rdp) {
        Some(a) => MonitorFromRect(&a, MONITOR_DEFAULTTOPRIMARY),
        None => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY)
        }
    };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(mon, &mut info).as_bool() {
        return (1280, 800);
    }
    let w = ((width(&info.rcWork) as f32 * 0.8) as i32 / 4 * 4).max(640);
    let h = ((height(&info.rcWork) as f32 * 0.8) as i32 / 4 * 4).max(480);
    (w, h)
}

/// Dosyayı yazar (UTF-16LE, BOM'lu: mstsc'nin kendi kaydettiği biçim; Türkçe kullanıcı adı bozulmaz) ve
/// mstsc'yi açar. Parola dosyaya hiç yazılmaz.
unsafe fn connect(pc: &Pc, windowed: bool) {
    let content = rdp_content(&pc.addr, &pc.user, if windowed { Some(window_size()) } else { None });
    let path = rdp_path(pc);
    let mut bytes = vec![0xFFu8, 0xFE];
    for u in content.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    if let Err(e) = std::fs::create_dir_all(rdp_dir()).and_then(|_| std::fs::write(&path, bytes)) {
        util::log(&format!("Uzak Masaüstü dosyası yazılamadı: {e}"));
        alert(HWND::default(), t("Bağlantı dosyası yazılamadı.", "Could not write the connection file."));
        return;
    }
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let file = util::wide(&system.join("System32").join("mstsc.exe").to_string_lossy());
    let args = util::wide(&format!("\"{}\"", path.display()));
    let r = ShellExecuteW(HWND::default(), w!("open"), PCWSTR(file.as_ptr()), PCWSTR(args.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL);
    if r.0 as isize <= 32 {
        util::log(&format!("mstsc açılamadı ({})", r.0 as isize));
        alert(HWND::default(), t("Uzak Masaüstü istemcisi (mstsc) açılamadı.", "Could not start the Remote Desktop client (mstsc)."));
    }
}

unsafe fn alert(owner: HWND, msg: &str) {
    let m = util::wide(msg);
    MODAL.with(|c| c.set(true));
    MessageBoxW(owner, PCWSTR(m.as_ptr()), w!("Ayna"), MB_OK | MB_ICONWARNING);
    MODAL.with(|c| c.set(false));
}

// ---------------------------------------------------------------------------------------------
// Ağ: çevrimiçi denetimi, donanım adresi, tarama. Hepsi arayüz dışı iş parçacıklarında.

static PANEL: AtomicIsize = AtomicIsize::new(0);
static CHECKING: AtomicBool = AtomicBool::new(false);
static RESULTS: Mutex<Vec<Checked>> = Mutex::new(Vec::new());
static SCAN: Mutex<Scan> = Mutex::new(Scan { running: false, finished: false, done: 0, total: 0, found: Vec::new() });

struct Checked {
    addr: String,
    ip: Option<Ipv4Addr>,
    online: bool,
    mac: Option<wol::HwAddr>,
}

struct Scan {
    running: bool,
    finished: bool,
    done: usize,
    total: usize,
    /// Ad (ters DNS ya da IP) ve adres.
    found: Vec<(String, Ipv4Addr)>,
}

fn panel_hwnd() -> HWND {
    HWND(PANEL.load(Ordering::Relaxed) as _)
}

fn post(msg: u32) {
    let h = panel_hwnd();
    if !h.is_invalid() {
        unsafe {
            let _ = PostMessageW(h, msg, WPARAM(0), LPARAM(0));
        }
    }
}

/// Önceki tur bitmediyse yenisi başlamaz (yavaş ad çözümü turları üst üste bindirmesin).
fn start_check(addrs: Vec<String>) {
    if addrs.is_empty() || CHECKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let started = std::thread::Builder::new().spawn(move || {
        let local = crate::mac::local_ipv4();
        let handles: Vec<_> = addrs
            .into_iter()
            .filter_map(|addr| {
                let local = local.clone();
                std::thread::Builder::new()
                    .stack_size(256 * 1024)
                    .spawn(move || {
                        let r = check_one(&addr, &local);
                        if let Ok(mut v) = RESULTS.lock() {
                            v.push(r);
                        }
                        post(WM_APP_RESULT);
                    })
                    .ok()
            })
            .collect();
        for h in handles {
            let _ = h.join();
        }
        CHECKING.store(false, Ordering::SeqCst);
    });
    // İş parçacığı açılamadıysa bayrak takılı kalmasın.
    if started.is_err() {
        CHECKING.store(false, Ordering::SeqCst);
    }
}

fn check_one(addr: &str, local: &[Ipv4Addr]) -> Checked {
    let mut out = Checked { addr: addr.to_string(), ip: None, online: false, mac: None };
    let Some((host, port)) = split_addr(addr) else { return out };
    let Ok(found) = (host.as_str(), port).to_socket_addrs() else { return out };
    let mut addrs: Vec<SocketAddr> = found.collect();
    addrs.sort_by_key(|a| !a.is_ipv4());
    for a in addrs.iter().take(3) {
        if TcpStream::connect_timeout(a, CHECK_TIMEOUT).is_ok() {
            out.online = true;
            if let IpAddr::V4(v4) = a.ip() {
                out.ip = Some(v4);
                // Yalnız aynı ağda: başka ağdaki adresin yanıtı yönlendiricininki olabilir.
                if same_subnet(v4, local) {
                    out.mac = arp(v4);
                }
            }
            break;
        }
    }
    if out.ip.is_none() {
        out.ip = addrs.iter().find_map(|a| match a.ip() {
            IpAddr::V4(v) => Some(v),
            _ => None,
        });
    }
    out
}

fn arp(ip: Ipv4Addr) -> Option<wol::HwAddr> {
    use windows::Win32::NetworkManagement::IpHelper::SendARP;
    let mut buf = [0u8; 8];
    let mut len = buf.len() as u32;
    let r = unsafe { SendARP(u32::from_ne_bytes(ip.octets()), 0, buf.as_mut_ptr() as _, &mut len) };
    if r != 0 || len != 6 {
        return None;
    }
    let m: wol::HwAddr = [buf[0], buf[1], buf[2], buf[3], buf[4], buf[5]];
    wol::parse(&fmt_mac(&m))
}

fn reverse_name(ip: Ipv4Addr) -> Option<String> {
    use windows::Win32::Networking::WinSock::*;
    unsafe {
        let mut data = WSADATA::default();
        if WSAStartup(0x0202, &mut data) != 0 {
            return None;
        }
        let sa = SOCKADDR_IN {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes(ip.octets()) } },
            sin_zero: [0; 8],
        };
        let mut host = [0u16; 256];
        let r = GetNameInfoW(
            &sa as *const SOCKADDR_IN as *const SOCKADDR,
            socklen_t(std::mem::size_of::<SOCKADDR_IN>() as i32),
            Some(&mut host),
            None,
            NI_NAMEREQD as i32,
        );
        WSACleanup();
        if r != 0 {
            return None;
        }
        let n = host.iter().position(|&c| c == 0).unwrap_or(host.len());
        let name = clean(&String::from_utf16_lossy(&host[..n]));
        (!name.is_empty() && name.parse::<Ipv4Addr>().is_err()).then_some(name)
    }
}

/// Yerel /24 ağlarında 3389'u açık adresler: 64'lük gruplar, her biri kendi iş parçacığında.
fn start_scan() {
    {
        let Ok(mut s) = SCAN.lock() else { return };
        if s.running {
            return;
        }
        *s = Scan { running: true, finished: false, done: 0, total: 0, found: Vec::new() };
    }
    post(WM_APP_SCAN);
    let started = std::thread::Builder::new().spawn(|| {
        let targets = scan_targets(&crate::mac::local_ipv4());
        if let Ok(mut s) = SCAN.lock() {
            s.total = targets.len();
        }
        for chunk in targets.chunks(SCAN_BATCH) {
            let handles: Vec<_> = chunk
                .iter()
                .filter_map(|&ip| {
                    std::thread::Builder::new()
                        .stack_size(128 * 1024)
                        .spawn(move || {
                            let open = TcpStream::connect_timeout(&SocketAddr::from((ip, DEFAULT_PORT)), SCAN_TIMEOUT).is_ok();
                            open.then(|| (reverse_name(ip).unwrap_or_else(|| ip.to_string()), ip))
                        })
                        .ok()
                })
                .collect();
            let found: Vec<(String, Ipv4Addr)> = handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect();
            if let Ok(mut s) = SCAN.lock() {
                s.found.extend(found);
                s.done += chunk.len();
            }
            post(WM_APP_SCAN);
        }
        if let Ok(mut s) = SCAN.lock() {
            s.running = false;
            s.finished = true;
            s.found.sort_by_key(|f| f.1);
        }
        post(WM_APP_SCAN);
    });
    // İş parçacığı açılamadıysa bayrak takılı kalmasın.
    if started.is_err() {
        if let Ok(mut s) = SCAN.lock() {
            s.running = false;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Panel.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Row(usize),
    More(usize),
    Found(usize),
    Add,
    Scan,
    Save,
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Checking,
    Online,
    Offline,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    List,
    /// Ekleme (yok) ya da o sıradaki bilgisayarı düzenleme.
    Form(Option<usize>),
}

#[derive(Clone, Copy)]
enum Line {
    Pc(usize),
    Empty,
    Header,
    Found(usize),
    NoneFound,
}

struct Panel {
    hwnd: HWND,
    scale: f32,
    fonts: Fonts,
    pcs: Vec<Pc>,
    status: HashMap<String, Status>,
    ips: HashMap<String, Ipv4Addr>,
    /// Taramada bulunup listede olmayanlar.
    found: Vec<(String, Ipv4Addr)>,
    /// Tarama sürüyorsa (bitti, toplam); bittiyse ya da hiç yapılmadıysa yok.
    scanning: Option<(usize, usize)>,
    scanned: bool,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    tracking: bool,
    /// Liste kaydırma (mantıksal piksel) ve listenin en çok yüksekliği.
    scroll: f32,
    max_list: f32,
    mode: Mode,
    edits: [HWND; 3],
    error: String,
}

fn with<R>(f: impl FnOnce(&mut Panel) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

/// Paneli (gizli) kurar ve görev çubuğu ikonuna bağlar.
pub fn create() -> Option<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!("Uzak Masaüstü"),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            100,
            100,
            HWND::default(),
            HMENU::default(),
            instance,
            None,
        )
        .ok()?;
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);

        let limits = [64usize, 255, 104];
        let mut edits = [HWND::default(); 3];
        for (i, e) in edits.iter_mut().enumerate() {
            *e = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                w!(""),
                WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                10,
                10,
                hwnd,
                HMENU((100 + i) as _),
                instance,
                None,
            )
            .unwrap_or_default();
            SendMessageW(*e, EM_LIMITTEXT, WPARAM(limits[i]), LPARAM(0));
            let prev = SetWindowLongPtrW(*e, GWLP_WNDPROC, edit_proc as *const () as isize);
            EDIT_PREV.with(|p| p.set(prev));
        }

        let scale = util::scale(hwnd);
        let panel = Panel {
            hwnd,
            scale,
            fonts: Fonts::new(scale),
            pcs: load(),
            status: HashMap::new(),
            ips: HashMap::new(),
            found: Vec::new(),
            scanning: None,
            scanned: false,
            hover: None,
            pressed: None,
            tracking: false,
            scroll: 0.0,
            max_list: 6.0 * ROW,
            mode: Mode::List,
            edits,
            error: String::new(),
        };
        let font = panel.fonts.body;
        STATE.with(|c| *c.borrow_mut() = Some(panel));
        for e in edits {
            SendMessageW(e, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(0));
        }
        PANEL.store(hwnd.0 as isize, Ordering::Relaxed);
        taskbar::set_target(Device::Rdp, hwnd);
        taskbar::set_view(Device::Rdp, hwnd);
        taskbar::set_enabled(Device::Rdp, enabled());
        Some(hwnd)
    }
}

unsafe fn show(hwnd: HWND) {
    let light = util::light_apps();
    let dark = BOOL::from(!light);
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
    let pcs = load();
    let addrs = with(|p| {
        p.pcs = pcs;
        p.mode = Mode::List;
        p.hover = None;
        p.pressed = None;
        p.scroll = 0.0;
        p.error.clear();
        // Hiç denetlenmemiş bilgisayar "denetleniyor"; bilineni yeni sonuç gelene dek kalır.
        for pc in &p.pcs {
            p.status.entry(key(&pc.addr)).or_insert(Status::Checking);
        }
        p.refresh_found();
        p.pcs.iter().map(|pc| pc.addr.clone()).collect::<Vec<_>>()
    })
    .unwrap_or_default();
    show_edits(hwnd, false);
    place(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = SetFocus(hwnd);
    SetTimer(hwnd, TIMER_CHECK, CHECK_EVERY_MS, None);
    start_check(addrs);
    taskbar::refresh();
}

fn hide(hwnd: HWND) {
    unsafe {
        if hwnd.is_invalid() || !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let _ = KillTimer(hwnd, TIMER_CHECK);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    // Biten taramanın sonuçları bir sonraki açılışta eskimiş olur; süren tarama sürer.
    if let Ok(mut s) = SCAN.lock() {
        if !s.running {
            s.finished = false;
            s.found.clear();
        }
    }
    taskbar::refresh();
}

/// İkonun üstüne yerleştirir: sol kenarı ikonla hizalı, boyu içeriğe göre (en çok çalışma alanının
/// dörtte üçü; fazlası kaydırılır).
unsafe fn place(hwnd: HWND) {
    let anchor = taskbar::icon_rect_for(Device::Rdp);
    let mon = match anchor {
        Some(a) => MonitorFromRect(&a, MONITOR_DEFAULTTOPRIMARY),
        None => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY)
        }
    };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(mon, &mut info).as_bool() {
        return;
    }
    let work = info.rcWork;
    if !IsWindowVisible(hwnd).as_bool() {
        // Önce o monitöre: ölçek (DPI) doğru monitörden okunsun.
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, work.left + 40, work.top + 40, 100, 100, SWP_NOACTIVATE);
    }
    let s = util::scale(hwnd);
    let Some(logical_h) = with(|p| {
        p.rescale(s);
        p.max_list = (height(&work) as f32 / s * 0.75 - TITLE_H - FOOT_H).max(ROW);
        p.clamp_scroll();
        p.logical_height()
    }) else {
        return;
    };
    let (w, h) = ((W * s).round() as i32, (logical_h * s).round() as i32);
    let m = (MARGIN * s) as i32;
    let left = anchor.map_or(work.left + m, |a| a.left);
    let x = left.clamp(work.left + m, (work.right - m - w).max(work.left + m));
    // Görev çubuğu üstteyse panel onun altında açılır.
    let top_bar = anchor.is_some_and(|a| a.bottom <= work.top + 2);
    let y = if top_bar { work.top + m } else { (work.bottom - m - h).max(work.top) };
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
    place_edits(hwnd);
    hub::invalidate(hwnd);
}

unsafe fn show_edits(_hwnd: HWND, on: bool) {
    let edits = with(|p| p.edits).unwrap_or_default();
    for e in edits {
        let _ = ShowWindow(e, if on { SW_SHOW } else { SW_HIDE });
    }
}

unsafe fn place_edits(_hwnd: HWND) {
    let Some((edits, s)) = with(|p| (p.edits, p.scale)) else { return };
    let f = form_layout(s);
    for (e, b) in edits.iter().zip(f.fields) {
        let cy = (b[1] + b[3]) / 2.0;
        let r = [b[0] + 10.0 * s, cy - 11.0 * s, b[2] - 10.0 * s, cy + 11.0 * s];
        let _ = SetWindowPos(
            *e,
            HWND::default(),
            r[0].round() as i32,
            r[1].round() as i32,
            (r[2] - r[0]).round() as i32,
            (r[3] - r[1]).round() as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

struct FormLayout {
    labels: [[f32; 4]; 3],
    fields: [[f32; 4]; 3],
    note: [f32; 4],
    error: [f32; 4],
    cancel: [f32; 4],
    save: [f32; 4],
}

fn form_layout(s: f32) -> FormLayout {
    let (x0, x1, mid) = (16.0 * s, (W - 16.0) * s, W / 2.0 * s);
    let row = |i: usize| (TITLE_H + i as f32 * FIELD_STEP) * s;
    let y = (TITLE_H + 3.0 * FIELD_STEP) * s;
    FormLayout {
        labels: [0, 1, 2].map(|i| [x0 + 2.0 * s, row(i), x1, row(i) + 20.0 * s]),
        fields: [0, 1, 2].map(|i| [x0, row(i) + 22.0 * s, x1, row(i) + 56.0 * s]),
        note: [x0 + 2.0 * s, y, x1, y + 36.0 * s],
        error: [x0 + 2.0 * s, y + 36.0 * s, x1, y + 58.0 * s],
        cancel: [x0, y + 66.0 * s, mid - 6.0 * s, y + 102.0 * s],
        save: [mid + 6.0 * s, y + 66.0 * s, x1, y + 102.0 * s],
    }
}

/// Liste görünümünün alt düğmeleri: "+ Ekle" ve "Ağı tara".
fn foot_buttons(s: f32, w: f32, h: f32) -> ([f32; 4], [f32; 4]) {
    let (y0, y1) = (h - (FOOT_H - 12.0) * s, h - 12.0 * s);
    ([16.0 * s, y0, w / 2.0 - 6.0 * s, y1], [w / 2.0 + 6.0 * s, y0, w - 16.0 * s, y1])
}

fn more_rect(b: &[f32; 4], s: f32) -> [f32; 4] {
    let cy = (b[1] + b[3]) / 2.0;
    [b[2] - 40.0 * s, cy - 16.0 * s, b[2] - 8.0 * s, cy + 16.0 * s]
}

impl Panel {
    fn rescale(&mut self, s: f32) {
        if (self.scale - s).abs() < 0.01 {
            return;
        }
        self.fonts.delete();
        self.fonts = Fonts::new(s);
        self.scale = s;
        for e in self.edits {
            unsafe {
                SendMessageW(e, WM_SETFONT, WPARAM(self.fonts.body.0 as usize), LPARAM(1));
            }
        }
    }

    fn lines(&self) -> Vec<(Line, f32)> {
        let mut v: Vec<(Line, f32)> = if self.pcs.is_empty() {
            vec![(Line::Empty, EMPTY_H)]
        } else {
            (0..self.pcs.len()).map(|i| (Line::Pc(i), ROW)).collect()
        };
        if self.scanning.is_some() || self.scanned {
            v.push((Line::Header, HEADER_H));
            v.extend((0..self.found.len()).map(|j| (Line::Found(j), FOUND_ROW)));
            if self.scanning.is_none() && self.found.is_empty() {
                v.push((Line::NoneFound, FOUND_ROW));
            }
        }
        v
    }

    fn content_height(&self) -> f32 {
        self.lines().iter().map(|l| l.1).sum::<f32>() + 4.0
    }

    fn list_height(&self) -> f32 {
        self.content_height().min(self.max_list)
    }

    fn logical_height(&self) -> f32 {
        match self.mode {
            Mode::List => TITLE_H + self.list_height() + FOOT_H,
            Mode::Form(_) => FORM_H,
        }
    }

    fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0.0, (self.content_height() - self.list_height()).max(0.0));
    }

    /// Görünen satırlar ve konumları (fiziksel piksel).
    fn geometry(&self, w: f32) -> Vec<(Line, [f32; 4])> {
        let s = self.scale;
        let (top, bottom) = (TITLE_H * s, (TITLE_H + self.list_height()) * s);
        let mut y = top - self.scroll * s;
        let mut out = Vec::new();
        for (line, lh) in self.lines() {
            let b = [8.0 * s, y, w - 8.0 * s, y + lh * s];
            y += lh * s;
            if b[3] > top && b[1] < bottom {
                out.push((line, b));
            }
        }
        out
    }

    fn client(&self) -> (f32, f32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        (width(&rc) as f32, height(&rc) as f32)
    }

    fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        let s = self.scale;
        let (w, h) = self.client();
        match self.mode {
            Mode::Form(_) => {
                let f = form_layout(s);
                if hit(&f.save, x, y) {
                    Some(Hit::Save)
                } else if hit(&f.cancel, x, y) {
                    Some(Hit::Cancel)
                } else {
                    None
                }
            }
            Mode::List => {
                let (add, scan) = foot_buttons(s, w, h);
                if hit(&add, x, y) {
                    return Some(Hit::Add);
                }
                if hit(&scan, x, y) {
                    return Some(Hit::Scan);
                }
                let (top, bottom) = (TITLE_H * s, (TITLE_H + self.list_height()) * s);
                if (y as f32) < top || (y as f32) >= bottom {
                    return None;
                }
                self.geometry(w).into_iter().find(|(_, b)| hit(b, x, y)).and_then(|(line, b)| match line {
                    Line::Pc(i) if hit(&more_rect(&b, s), x, y) => Some(Hit::More(i)),
                    Line::Pc(i) => Some(Hit::Row(i)),
                    Line::Found(j) => Some(Hit::Found(j)),
                    _ => None,
                })
            }
        }
    }

    /// Tarama sonuçlarından listede olmayanlar (adres ya da ad eşleşmesi).
    fn refresh_found(&mut self) {
        let Ok(scan) = SCAN.lock() else { return };
        self.scanning = scan.running.then_some((scan.done, scan.total));
        self.scanned = scan.running || scan.finished;
        let known: Vec<String> = self
            .pcs
            .iter()
            .flat_map(|p| {
                let host = split_addr(&p.addr).map(|h| h.0.to_lowercase()).unwrap_or_default();
                let ip = self.ips.get(&key(&p.addr)).map(|i| i.to_string()).unwrap_or_default();
                [host, p.name.to_lowercase(), ip]
            })
            .filter(|k| !k.is_empty())
            .collect();
        self.found = scan
            .found
            .iter()
            .filter(|(name, ip)| {
                let (name, short) = (name.to_lowercase(), short_host(name).to_lowercase());
                !known.iter().any(|k| *k == ip.to_string() || *k == name || *k == short)
            })
            .cloned()
            .collect();
    }

    /// Denetim sonuçlarını işler; yeni öğrenilen donanım adresi kaydedilir.
    fn take_results(&mut self) {
        let results: Vec<Checked> = RESULTS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
        let mut changed = false;
        for r in results {
            let k = key(&r.addr);
            self.status.insert(k.clone(), if r.online { Status::Online } else { Status::Offline });
            if let Some(ip) = r.ip {
                self.ips.insert(k.clone(), ip);
            }
            if let Some(m) = r.mac {
                let m = fmt_mac(&m);
                for pc in self.pcs.iter_mut().filter(|pc| key(&pc.addr) == k && pc.mac != m) {
                    pc.mac = m.clone();
                    changed = true;
                }
            }
        }
        if changed {
            save(&self.pcs);
        }
        self.refresh_found();
    }

    fn open_form(&mut self, index: Option<usize>) {
        self.mode = Mode::Form(index);
        self.error.clear();
        self.hover = None;
        let pc = index.and_then(|i| self.pcs.get(i)).cloned().unwrap_or_default();
        for (e, v) in self.edits.iter().zip([&pc.name, &pc.addr, &pc.user]) {
            let t = util::wide(v);
            unsafe {
                let _ = SetWindowTextW(*e, PCWSTR(t.as_ptr()));
            }
        }
    }

    /// Formu kaydeder; geçersizse hata metni kalır ve false.
    fn save_form(&mut self) -> bool {
        let Mode::Form(index) = self.mode else { return false };
        let [name, addr, user] = self.edits.map(|e| clean(&edit_text(e)));
        if !valid_addr(&addr) {
            self.error = t("Adres yazın: bilgisayar adı, IP ya da ad:kapı.", "Enter an address: computer name, IP or name:port.").into();
            return false;
        }
        let dup = self.pcs.iter().enumerate().any(|(i, p)| Some(i) != index && key(&p.addr) == key(&addr));
        if dup {
            self.error = t("Bu adres zaten listede.", "This address is already in the list.").into();
            return false;
        }
        if index.is_none() && self.pcs.len() >= MAX_PCS {
            self.error = t("Liste dolu.", "The list is full.").into();
            return false;
        }
        let name = if name.is_empty() { split_addr(&addr).map(|h| h.0).unwrap_or_else(|| addr.clone()) } else { name };
        match index.and_then(|i| self.pcs.get_mut(i)) {
            Some(pc) => {
                // Adres değiştiyse eski donanım adresi artık o bilgisayarın değil.
                let mac = if key(&pc.addr) == key(&addr) { pc.mac.clone() } else { String::new() };
                *pc = Pc { name, addr, user, mac };
            }
            None => self.pcs.push(Pc { name, addr, user, mac: String::new() }),
        }
        save(&self.pcs);
        self.mode = Mode::List;
        self.error.clear();
        self.refresh_found();
        true
    }
}

fn edit_text(e: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(e).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = GetWindowTextW(e, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..got.min(n)])
    }
}

/// Form alanları: Tab sonraki alana, Enter kaydeder, Esc vazgeçer.
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CHAR && matches!(wp.0, 0x09 | 0x0D | 0x1B) {
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN {
        let parent = GetParent(hwnd).unwrap_or_default();
        match wp.0 {
            0x09 => {
                let edits = with(|p| p.edits).unwrap_or_default();
                if let Some(i) = edits.iter().position(|e| *e == hwnd) {
                    let back = GetKeyState(VK_SHIFT.0 as i32) < 0;
                    let next = if back { (i + 2) % 3 } else { (i + 1) % 3 };
                    let _ = SetFocus(edits[next]);
                    SendMessageW(edits[next], EM_SETSEL, WPARAM(0), LPARAM(-1));
                }
                return LRESULT(0);
            }
            0x0D => {
                let _ = PostMessageW(parent, WM_APP_SAVE, WPARAM(0), LPARAM(0));
                return LRESULT(0);
            }
            0x1B => {
                let _ = PostMessageW(parent, WM_APP_CANCEL, WPARAM(0), LPARAM(0));
                return LRESULT(0);
            }
            _ => {}
        }
    }
    let prev: WNDPROC = std::mem::transmute(EDIT_PREV.with(|p| p.get()));
    CallWindowProcW(prev, hwnd, msg, wp, lp)
}

/// Bir iş: durum ödünç alınmadan yapılır (menü, soru kutusu, mstsc başka iletiler doğurur).
enum Act {
    None,
    Paint,
    Hide,
    Connect(usize, Option<bool>),
    Menu(usize),
    AddFound(usize),
    Form(Option<usize>),
    Scan,
    Save,
    Cancel,
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let act = match msg {
        WM_PAINT => {
            with(|p| p.paint());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_CTLCOLOREDIT => {
            let light = util::light_apps();
            let p = palette(light);
            let dc = HDC(wp.0 as _);
            SetTextColor(dc, colorref(p.text));
            SetBkColor(dc, colorref(p.field));
            return LRESULT(field_brush(light, &p));
        }
        WM_ACTIVATE => {
            // Dışarı tıklandı: kapanır (soru kutusu açıkken değil).
            if wp.0 & 0xFFFF == 0 && !MODAL.with(|m| m.get()) {
                hide(hwnd);
            }
            return LRESULT(0);
        }
        WM_APP_TOGGLE => {
            if IsWindowVisible(hwnd).as_bool() {
                hide(hwnd);
            } else {
                show(hwnd);
            }
            Act::None
        }
        WM_APP_SHOW => {
            show(hwnd);
            Act::None
        }
        WM_TIMER if wp.0 == TIMER_CHECK => {
            if !IsWindowVisible(hwnd).as_bool() {
                let _ = KillTimer(hwnd, TIMER_CHECK);
                return LRESULT(0);
            }
            if let Some(addrs) = with(|p| p.pcs.iter().map(|pc| pc.addr.clone()).collect::<Vec<_>>()) {
                start_check(addrs);
            }
            Act::None
        }
        WM_APP_RESULT => {
            let before = with(|p| p.lines().len());
            with(|p| p.take_results());
            // Bulunanlardan biri listedeki bir bilgisayar çıktıysa satır sayısı değişir.
            if with(|p| p.lines().len()) != before {
                place(hwnd);
            }
            Act::Paint
        }
        WM_APP_SCAN => {
            let before = with(|p| p.lines().len());
            with(|p| p.refresh_found());
            if with(|p| p.lines().len()) != before && IsWindowVisible(hwnd).as_bool() {
                place(hwnd);
            }
            Act::Paint
        }
        WM_APP_SAVE => Act::Save,
        WM_APP_CANCEL => Act::Cancel,
        WM_MOUSEMOVE => with(|p| {
            if !p.tracking {
                p.tracking = true;
                let mut t = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut t);
            }
            let (x, y) = point(lp);
            let h = p.hit_at(x, y);
            if h != p.hover {
                p.hover = h;
                Act::Paint
            } else {
                Act::None
            }
        })
        .unwrap_or(Act::None),
        WM_MOUSELEAVE => with(|p| {
            p.tracking = false;
            p.hover = None;
            Act::Paint
        })
        .unwrap_or(Act::None),
        WM_LBUTTONDOWN => {
            let (x, y) = point(lp);
            with(|p| p.pressed = p.hit_at(x, y));
            SetCapture(hwnd);
            Act::Paint
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            // Basılı düğme yakalama bırakılmadan alınır: ReleaseCapture eşzamanlı WM_CAPTURECHANGED gönderir,
            // o da basılı düğmeyi siler.
            let pressed = with(|p| p.pressed.take()).flatten();
            let _ = ReleaseCapture();
            with(|p| {
                if pressed.is_none() || pressed != p.hit_at(x, y) {
                    return Act::Paint;
                }
                match pressed {
                    Some(Hit::Row(i)) => Act::Connect(i, None),
                    Some(Hit::More(i)) => Act::Menu(i),
                    Some(Hit::Found(j)) => Act::AddFound(j),
                    Some(Hit::Add) => Act::Form(None),
                    Some(Hit::Scan) => Act::Scan,
                    Some(Hit::Save) => Act::Save,
                    Some(Hit::Cancel) => Act::Cancel,
                    None => Act::Paint,
                }
            })
            .unwrap_or(Act::None)
        }
        WM_CAPTURECHANGED => {
            with(|p| p.pressed = None);
            Act::Paint
        }
        WM_RBUTTONUP => {
            let (x, y) = point(lp);
            match with(|p| p.hit_at(x, y)).flatten() {
                Some(Hit::Row(i) | Hit::More(i)) => Act::Menu(i),
                _ => Act::None,
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as f32 / 120.0;
            with(|p| {
                if p.mode == Mode::List {
                    p.scroll -= delta * ROW;
                    p.clamp_scroll();
                }
            });
            Act::Paint
        }
        WM_KEYDOWN if wp.0 == 0x1B => match with(|p| p.mode) {
            Some(Mode::Form(_)) => Act::Cancel,
            _ => Act::Hide,
        },
        WM_DPICHANGED | WM_SETTINGCHANGE => {
            if IsWindowVisible(hwnd).as_bool() {
                place(hwnd);
            }
            Act::Paint
        }
        WM_CLOSE => Act::Hide,
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    };
    run(hwnd, act);
    LRESULT(0)
}

unsafe fn run(hwnd: HWND, act: Act) {
    match act {
        Act::None => {}
        Act::Paint => hub::invalidate(hwnd),
        Act::Hide => hide(hwnd),
        Act::Connect(i, windowed) => {
            let Some(pc) = with(|p| p.pcs.get(i).cloned()).flatten() else { return };
            if let Some(w) = windowed {
                util::write_setting(WINDOWED_SETTING, u32::from(w));
            }
            hide(hwnd);
            connect(&pc, windowed.unwrap_or_else(windowed_default));
        }
        Act::Menu(i) => menu(hwnd, i),
        Act::AddFound(j) => {
            let addrs = with(|p| {
                let (name, ip) = p.found.get(j).cloned()?;
                if p.pcs.len() >= MAX_PCS {
                    return None;
                }
                p.pcs.push(Pc { name: short_host(&name), addr: ip.to_string(), user: String::new(), mac: String::new() });
                p.status.insert(ip.to_string(), Status::Checking);
                save(&p.pcs);
                p.refresh_found();
                Some(vec![ip.to_string()])
            })
            .flatten();
            if let Some(addrs) = addrs {
                // Donanım adresi hemen öğrenilsin (uyandırma için).
                start_check(addrs);
                place(hwnd);
            }
        }
        Act::Form(index) => {
            with(|p| p.open_form(index));
            show_edits(hwnd, true);
            place(hwnd);
            let first = with(|p| p.edits[if index.is_none() { 1 } else { 0 }]).unwrap_or_default();
            // Eklerken adresten başlanır: ad boşsa adresten alınır.
            let _ = SetFocus(first);
            SendMessageW(first, EM_SETSEL, WPARAM(0), LPARAM(-1));
        }
        Act::Scan => start_scan(),
        Act::Save => {
            if with(|p| p.save_form()) == Some(true) {
                show_edits(hwnd, false);
                let _ = SetFocus(hwnd);
                place(hwnd);
                if let Some(addrs) = with(|p| p.pcs.iter().map(|pc| pc.addr.clone()).collect::<Vec<_>>()) {
                    start_check(addrs);
                }
            } else {
                hub::invalidate(hwnd);
            }
        }
        Act::Cancel => {
            with(|p| {
                p.mode = Mode::List;
                p.error.clear();
            });
            show_edits(hwnd, false);
            let _ = SetFocus(hwnd);
            place(hwnd);
        }
    }
}

/// Satırın menüsü: bağlan, pencerede/tam ekran, uyandır (donanım adresi biliniyorsa), düzenle, sil.
unsafe fn menu(hwnd: HWND, i: usize) {
    let Some((pc, ip)) = with(|p| p.pcs.get(i).cloned().map(|pc| (pc.clone(), p.ips.get(&key(&pc.addr)).copied()))).flatten() else {
        return;
    };
    let Ok(popup) = CreatePopupMenu() else { return };
    let mac = wol::parse(&pc.mac);
    let labels = [
        t("Bağlan", "Connect"),
        t("Pencerede bağlan", "Connect in a window"),
        t("Tam ekran bağlan", "Connect full screen"),
        t("Uyandır", "Wake"),
        t("Düzenle", "Edit"),
        t("Sil", "Delete"),
    ];
    // Menü metinleri menü yaşadıkça bellekte kalmalı.
    let wide: Vec<Vec<u16>> = labels.iter().map(|l| util::wide(l)).collect();
    let item = |n: usize| PCWSTR(wide[n].as_ptr());
    let _ = AppendMenuW(popup, MF_STRING, 1, item(0));
    let _ = SetMenuDefaultItem(popup, 1, 0);
    let _ = AppendMenuW(popup, MF_STRING, 2, item(1));
    let _ = AppendMenuW(popup, MF_STRING, 3, item(2));
    let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
    if mac.is_some() {
        let _ = AppendMenuW(popup, MF_STRING, 4, item(3));
    }
    let _ = AppendMenuW(popup, MF_STRING, 5, item(4));
    let _ = AppendMenuW(popup, MF_STRING, 6, item(5));
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let picked = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None).0;
    let _ = DestroyMenu(popup);
    match picked {
        1 => run(hwnd, Act::Connect(i, None)),
        2 => run(hwnd, Act::Connect(i, Some(true))),
        3 => run(hwnd, Act::Connect(i, Some(false))),
        4 => {
            if let Some(m) = mac {
                let ip = ip.or_else(|| split_addr(&pc.addr).and_then(|(h, _)| h.parse().ok()));
                // Uyandırma yalnız yerel ağda anlamlı: uzak adrese paket yollanmaz.
                let ip = ip.filter(|a| same_subnet(*a, &crate::mac::local_ipv4()));
                wol::wake_addr(m, ip);
                // Açılana dek "denetleniyor"; on saniyelik denetim durumu günceller.
                with(|p| p.status.insert(key(&pc.addr), Status::Checking));
                hub::invalidate(hwnd);
            }
        }
        5 => run(hwnd, Act::Form(Some(i))),
        6 => {
            let q = util::wide(&tf("“{}” listeden silinsin mi?", "Remove “{}” from the list?", &[&pc.name]));
            MODAL.with(|m| m.set(true));
            let answer = MessageBoxW(hwnd, PCWSTR(q.as_ptr()), w!("Ayna"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2);
            MODAL.with(|m| m.set(false));
            if answer == IDYES {
                with(|p| {
                    if p.pcs.get(i).is_some_and(|x| x.addr == pc.addr) {
                        p.pcs.remove(i);
                        save(&p.pcs);
                        p.refresh_found();
                    }
                });
                let _ = std::fs::remove_file(rdp_path(&pc));
                place(hwnd);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        _ => {}
    }
}

/// Alanların zemin fırçası: tema değişince yenisi.
fn field_brush(light: bool, p: &Palette) -> isize {
    BRUSH.with(|b| {
        let (was, h) = b.get();
        if h != 0 && was == light {
            return h;
        }
        unsafe {
            if h != 0 {
                let _ = DeleteObject(HBRUSH(h as _));
            }
            let n = CreateSolidBrush(colorref(p.field)).0 as isize;
            b.set((light, n));
            n
        }
    })
}

/// Çok satırlı metin (sözcükten kırılır).
unsafe fn wrap_text(dc: HDC, font: HFONT, color: [f32; 3], s: &str, b: [f32; 4]) {
    if s.is_empty() {
        return;
    }
    let old = SelectObject(dc, font);
    SetTextColor(dc, colorref(color));
    let mut r = hub::to_rect(&b);
    let mut t: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(dc, &mut t, &mut r, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
    SelectObject(dc, old);
}

fn dot(c: &mut Canvas, x: f32, y: f32, r: f32, rgb: [f32; 3]) {
    c.draw_in([x - r - 1.0, y - r - 1.0, x + r + 1.0, y + r + 1.0], rgb, 1.0, |px, py| {
        fill(((px - x).powi(2) + (py - y).powi(2)).sqrt() - r)
    });
}

impl Panel {
    unsafe fn paint(&mut self) {
        let (wf, hf) = self.client();
        let (w, h) = (wf as i32, hf as i32);
        if w <= 0 || h <= 0 {
            return;
        }
        let light = util::light_apps();
        let p = palette(light);
        let mut c = Canvas::new(w as usize, h as usize);
        c.fill_background(p.bg, 1.0);
        match self.mode {
            Mode::List => self.paint_list(&mut c, &p, light, wf, hf),
            Mode::Form(index) => self.paint_form(&mut c, &p, index, wf),
        }
    }

    unsafe fn paint_list(&self, c: &mut Canvas, p: &Palette, light: bool, wf: f32, hf: f32) {
        let s = self.scale;
        let (top, bottom) = (TITLE_H * s, (TITLE_H + self.list_height()) * s);
        let rows = self.geometry(wf);
        let (online, checking) = if light { (hex(0x34C759), hex(0xFFCC00)) } else { (hex(0x30D158), hex(0xFFD60A)) };
        for (line, b) in &rows {
            let cy = (b[1] + b[3]) / 2.0;
            match *line {
                Line::Pc(i) => {
                    let on = matches!(self.hover, Some(Hit::Row(n) | Hit::More(n)) if n == i);
                    if on {
                        let a = if matches!(self.pressed, Some(Hit::Row(n)) if n == i) { 0.7 } else { 1.0 };
                        card_bg_alpha(c, *b, p.card, 10.0 * s, a);
                    }
                    let color = match self.status.get(&key(&self.pcs[i].addr)) {
                        Some(Status::Online) => online,
                        Some(Status::Offline) => p.secondary,
                        _ => checking,
                    };
                    dot(c, b[0] + 16.0 * s, cy, 4.5 * s, color);
                    let m = more_rect(b, s);
                    let (mx, my) = ((m[0] + m[2]) / 2.0, (m[1] + m[3]) / 2.0);
                    if self.hover == Some(Hit::More(i)) {
                        dot(c, mx, my, 14.0 * s, p.field);
                    }
                    for dx in [-5.0, 0.0, 5.0] {
                        dot(c, mx + dx * s, my, 1.6 * s, p.secondary);
                    }
                }
                Line::Found(j) => {
                    if self.hover == Some(Hit::Found(j)) {
                        card_bg(c, *b, p.card, 10.0 * s);
                    }
                    let pill = [b[2] - 66.0 * s, cy - 13.0 * s, b[2] - 10.0 * s, cy + 13.0 * s];
                    card_bg_alpha(c, pill, p.accent, 13.0 * s, 0.16);
                }
                Line::Header => separator(c, b[0] + 8.0 * s, b[2] - 8.0 * s, b[1] + 4.0 * s, p.separator, s),
                Line::Empty | Line::NoneFound => {}
            }
        }
        // Kaydırılan satırlar başlık ve alt şeridin altında kalsın.
        c.draw_in([0.0, 0.0, wf, top], p.bg, 1.0, |_, _| 1.0);
        c.draw_in([0.0, bottom, wf, hf], p.bg, 1.0, |_, _| 1.0);
        separator(c, 0.0, wf, bottom, p.separator, s);
        let content = self.content_height();
        let list = self.list_height();
        if content > list + 0.5 {
            let track = bottom - top - 8.0 * s;
            let len = (track * list / content).max(24.0 * s);
            let y0 = top + 4.0 * s + (track - len) * (self.scroll / (content - list)).clamp(0.0, 1.0);
            card_bg_alpha(c, [wf - 6.0 * s, y0, wf - 3.0 * s, y0 + len], p.secondary, 1.5 * s, 0.5);
        }
        let (add, scan) = foot_buttons(s, wf, hf);
        let alpha = |hit: Hit| if self.pressed == Some(hit) { 0.75 } else if self.hover == Some(hit) { 0.88 } else { 1.0 };
        card_bg_alpha(c, add, p.accent, 8.0 * s, alpha(Hit::Add));
        card_bg_alpha(c, scan, p.field, 8.0 * s, if self.scanning.is_some() { 0.6 } else { alpha(Hit::Scan) });

        let f = &self.fonts;
        hub::blit(self.hwnd, wf as i32, hf as i32, c, |mem| {
            text(mem, f.title, p.text, t("Uzak Masaüstü", "Remote Desktop"), [20.0 * s, 0.0, wf - 20.0 * s, TITLE_H * s], DT_LEFT);
            let saved = SaveDC(mem);
            IntersectClipRect(mem, 0, top as i32, wf as i32, bottom as i32);
            for (line, b) in &rows {
                let cy = (b[1] + b[3]) / 2.0;
                let tx = b[0] + 32.0 * s;
                match *line {
                    Line::Pc(i) => {
                        let pc = &self.pcs[i];
                        let sub = if pc.user.is_empty() { pc.addr.clone() } else { format!("{} · {}", pc.addr, pc.user) };
                        let right = b[2] - 44.0 * s;
                        text(mem, f.name, p.text, &pc.name, [tx, b[1] + 6.0 * s, right, cy + 1.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                        text(mem, f.small, p.secondary, &sub, [tx, cy + 1.0 * s, right, b[3] - 6.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                    }
                    Line::Empty => wrap_text(
                        mem,
                        f.small,
                        p.secondary,
                        t(
                            "Windows bilgisayarlarına Uzak Masaüstü ile bağlanın. Bağlanılacak bilgisayarda Ayarlar > Sistem > Uzak Masaüstü açık olmalı (Windows Pro ya da Enterprise). Eklemek için \"+ Ekle\" ya da \"Ağı tara\".",
                            "Connect to Windows PCs with Remote Desktop. On the PC you connect to, Settings > System > Remote Desktop must be on (Windows Pro or Enterprise). To add one, use \"+ Add\" or \"Scan network\".",
                        ),
                        [b[0] + 12.0 * s, b[1] + 10.0 * s, b[2] - 12.0 * s, b[3] - 6.0 * s],
                    ),
                    Line::Header => {
                        let hb = [b[0] + 8.0 * s, b[1] + 6.0 * s, b[2] - 8.0 * s, b[3]];
                        text(mem, f.small, p.secondary, t("Bulunanlar", "Found on the network"), hb, DT_LEFT);
                        let progress = match self.scanning {
                            Some((done, total)) if total > 0 => format!("{}/{}", done, total),
                            Some(_) => t("Taranıyor…", "Scanning…").into(),
                            None => String::new(),
                        };
                        text(mem, f.small, p.secondary, &progress, hb, DT_RIGHT);
                    }
                    Line::Found(j) => {
                        let (name, ip) = &self.found[j];
                        let right = b[2] - 74.0 * s;
                        let ip = ip.to_string();
                        let lx = b[0] + 8.0 * s;
                        text(mem, f.body, p.text, &short_host(name), [lx, b[1] + 3.0 * s, right, cy + 2.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                        if short_host(name) != ip {
                            text(mem, f.small, p.secondary, &ip, [lx, cy + 1.0 * s, right, b[3] - 3.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                        }
                        let pill = [b[2] - 66.0 * s, cy - 13.0 * s, b[2] - 10.0 * s, cy + 13.0 * s];
                        text(mem, f.small, p.accent, t("Ekle", "Add"), pill, DT_CENTER);
                    }
                    Line::NoneFound => text(
                        mem,
                        f.small,
                        p.secondary,
                        t("Uzak Masaüstü açık başka bilgisayar bulunamadı.", "No other computers with Remote Desktop on were found."),
                        [b[0] + 8.0 * s, b[1], b[2] - 8.0 * s, b[3]],
                        DT_LEFT | DT_END_ELLIPSIS,
                    ),
                }
            }
            let _ = RestoreDC(mem, saved);
            text(mem, f.body, [1.0, 1.0, 1.0], t("+ Ekle", "+ Add"), add, DT_CENTER);
            let scan_label = match self.scanning {
                Some((done, total)) if total > 0 => tf("Taranıyor… %{}", "Scanning… {}%", &[&(done * 100 / total)]),
                Some(_) => t("Taranıyor…", "Scanning…").into(),
                None => t("Ağı tara", "Scan network").into(),
            };
            text(mem, f.body, if self.scanning.is_some() { p.secondary } else { p.text }, &scan_label, scan, DT_CENTER);
        });
    }

    unsafe fn paint_form(&self, c: &mut Canvas, p: &Palette, index: Option<usize>, wf: f32) {
        let s = self.scale;
        let l = form_layout(s);
        for b in l.fields {
            card_bg(c, b, p.field, 8.0 * s);
        }
        let alpha = |hit: Hit| if self.pressed == Some(hit) { 0.75 } else if self.hover == Some(hit) { 0.88 } else { 1.0 };
        card_bg_alpha(c, l.cancel, p.field, 8.0 * s, alpha(Hit::Cancel));
        card_bg_alpha(c, l.save, p.accent, 8.0 * s, alpha(Hit::Save));
        let f = &self.fonts;
        let (_, hf) = self.client();
        hub::blit(self.hwnd, wf as i32, hf as i32, c, |mem| {
            let title = if index.is_some() { t("Bilgisayarı düzenle", "Edit computer") } else { t("Bilgisayar ekle", "Add a computer") };
            text(mem, f.title, p.text, title, [20.0 * s, 0.0, wf - 20.0 * s, TITLE_H * s], DT_LEFT);
            let labels = [t("Ad", "Name"), t("Adres (ad, IP ya da ad:kapı)", "Address (name, IP or name:port)"), t("Kullanıcı adı (isteğe bağlı)", "User name (optional)")];
            for (label, b) in labels.iter().zip(l.labels) {
                text(mem, f.small, p.secondary, label, b, DT_LEFT);
            }
            wrap_text(mem, f.small, p.secondary, t("Parolayı Windows soracak ve isterseniz hatırlayacak.", "Windows will ask for the password and can remember it."), l.note);
            text(mem, f.small, p.danger, &self.error, l.error, DT_LEFT | DT_END_ELLIPSIS);
            text(mem, f.body, p.text, t("İptal", "Cancel"), l.cancel, DT_CENTER);
            text(mem, f.body, [1.0, 1.0, 1.0], t("Kaydet", "Save"), l.save, DT_CENTER);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(name: &str, addr: &str, user: &str, mac: &str) -> Pc {
        Pc { name: name.into(), addr: addr.into(), user: user.into(), mac: mac.into() }
    }

    #[test]
    fn list_round_trips() {
        let pcs = vec![pc("Ofis", "ofis-pc", "burak", "36:ba:7f:b9:93:a6"), pc("Sunucu", "10.0.0.5:3390", "", "")];
        assert_eq!(parse(&serialize(&pcs)), pcs);
    }

    #[test]
    fn parse_skips_bad_lines_and_fills_names() {
        let got = parse("\n\tpc1\t\t\r\nadsız\t\t\t\nİç\tic.local\tÖzge\tbozuk-mac\n");
        assert_eq!(got, vec![pc("pc1", "pc1", "", ""), pc("İç", "ic.local", "Özge", "")]);
    }

    #[test]
    fn serialize_cannot_break_lines() {
        let pcs = vec![pc("a\tb\nc", "host\r\nx", "u\u{2028}v", "")];
        let s = serialize(&pcs);
        assert_eq!(s.lines().count(), 1);
        assert_eq!(s.split('\t').count(), 4);
        assert_eq!(parse(&s), vec![pc("abc", "hostx", "uv", "")]);
    }

    #[test]
    fn splits_addresses() {
        assert_eq!(split_addr("pc"), Some(("pc".into(), 3389)));
        assert_eq!(split_addr(" pc:3390 "), Some(("pc".into(), 3390)));
        assert_eq!(split_addr("192.168.1.20"), Some(("192.168.1.20".into(), 3389)));
        for bad in ["", "pc:0", "pc:abc", "pc:70000", ":3389", "::1", "fe80::1"] {
            assert_eq!(split_addr(bad), None, "{bad}");
        }
        assert!(valid_addr("masaüstü-1.lan:3390"));
        assert!(!valid_addr("iki kelime"));
        assert!(!valid_addr("a;b"));
    }

    #[test]
    fn rdp_file_full_screen_and_window() {
        let full = rdp_content("ofis-pc", "burak", None);
        assert!(full.starts_with("screen mode id:i:2\r\n"));
        assert!(!full.contains("desktopwidth"));
        assert!(full.contains("\r\nfull address:s:ofis-pc\r\n"));
        assert!(full.contains("\r\nusername:s:burak\r\n"));
        for k in ["use multimon:i:0", "dynamic resolution:i:1", "smart sizing:i:1", "redirectclipboard:i:1", "audiomode:i:0", "authentication level:i:2", "prompt for credentials:i:0"] {
            assert!(full.contains(&format!("{k}\r\n")), "{k}");
        }
        assert!(!full.to_lowercase().contains("password"));

        let win = rdp_content("10.0.0.5:3390", "", Some((1536, 864)));
        assert!(win.starts_with("screen mode id:i:1\r\ndesktopwidth:i:1536\r\ndesktopheight:i:864\r\n"));
        assert!(!win.contains("username"));
        assert!(win.contains("full address:s:10.0.0.5:3390\r\n"));
    }

    #[test]
    fn rdp_file_rejects_injected_settings() {
        let evil = rdp_content("pc\r\nalternate shell:s:cmd.exe", "u\nremoteapplicationprogram:s:x\u{0}", None);
        let lines: Vec<&str> = evil.split("\r\n").filter(|l| !l.is_empty()).collect();
        assert_eq!(lines.len(), 10);
        assert!(lines.iter().all(|l| !l.starts_with("alternate shell") && !l.starts_with("remoteapplicationprogram")));
        assert!(evil.contains("full address:s:pcalternate shell:s:cmd.exe\r\n"));
        assert!(!evil.contains('\0'));
        assert_eq!(evil.matches('\n').count(), evil.matches("\r\n").count());
    }

    #[test]
    fn safe_file_names() {
        assert_eq!(safe_file_name("Ofis PC"), "Ofis PC");
        assert_eq!(safe_file_name("Çalışma Odası"), "Çalışma Odası");
        assert_eq!(safe_file_name("a/b\\c:d*?\"<>|"), "a_b_c_d______");
        assert_eq!(safe_file_name("..\\..\\x"), "_.._x");
        for empty in ["", "..", " . ", "\r\n"] {
            let got = safe_file_name(empty);
            assert!(got == "bilgisayar" || !got.contains(['\\', '/', '\r', '\n']), "{empty:?} → {got}");
        }
        assert_eq!(safe_file_name(".."), "bilgisayar");
        assert_eq!(safe_file_name("CON"), "_CON");
        assert_eq!(safe_file_name("com1.ev"), "_com1.ev");
        assert_eq!(safe_file_name("COM0"), "COM0");
        assert_eq!(safe_file_name("Console"), "Console");
        assert_eq!(safe_file_name(&"x".repeat(200)).chars().count(), 60);
        assert_eq!(safe_file_name("ad. "), "ad");
    }

    #[test]
    fn subnet_addresses() {
        let hosts = subnet_hosts(Ipv4Addr::new(192, 168, 1, 7));
        assert_eq!(hosts.len(), 253);
        assert_eq!(hosts[0], Ipv4Addr::new(192, 168, 1, 1));
        assert_eq!(*hosts.last().unwrap(), Ipv4Addr::new(192, 168, 1, 254));
        assert!(!hosts.contains(&Ipv4Addr::new(192, 168, 1, 7)));
        assert!(!hosts.contains(&Ipv4Addr::new(192, 168, 1, 0)) && !hosts.contains(&Ipv4Addr::new(192, 168, 1, 255)));

        // Aynı ağdaki iki yerel adres: ağ bir kez taranır, ikisi de hariç.
        let local = [Ipv4Addr::new(10, 0, 0, 2), Ipv4Addr::new(10, 0, 0, 3), Ipv4Addr::new(172, 16, 5, 9)];
        let targets = scan_targets(&local);
        assert_eq!(targets.len(), 252 + 253);
        assert!(local.iter().all(|l| !targets.contains(l)));
        assert!(same_subnet(Ipv4Addr::new(172, 16, 5, 200), &local));
        assert!(!same_subnet(Ipv4Addr::new(172, 16, 6, 200), &local));
    }

    #[test]
    fn short_names() {
        assert_eq!(short_host("masaustu.fritz.box"), "masaustu");
        assert_eq!(short_host("OFIS"), "OFIS");
        assert_eq!(short_host("10.0.0.5"), "10.0.0.5");
        assert_eq!(fmt_mac(&[0x36, 0xBA, 0x7F, 0xB9, 0x93, 0xA6]), "36:ba:7f:b9:93:a6");
    }
}
