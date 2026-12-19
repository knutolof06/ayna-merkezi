//! Paylaşılan bilgisayarda takılı ama kapalı monitörler: pencereler ve imleç izleyenin göremediği bir ekranda kaybolur.
//! Biri bağlanınca kapalı monitörler masaüstünden geçici olarak çıkarılır, pencereler görünen ekranda toplanır. Hepsi
//! kapalıysa yalnız biri kalır: Windows ona çizmeyi sürdürdüğü için sanal ekran yerine geçer (gerçek sanal ekran ayrı
//! bir ekran sürücüsü ve yönetici kurulumu isterdi).
//!
//! - Monitörün gücü DDC/CI ile sorulur (VCP D6). Kapalıyken hiç yanıt vermeyen de vardır: yalnız önceden yanıt verdiği
//!   bilinenler kapalı sayılır, hiç yanıt vermemiş olana dokunulmaz.
//! - Düzen Windows'un veritabanına yazılmaz. Oturum bitince, bu bilgisayarın kendi faresi ya da klavyesi kullanılınca
//!   ve Ayna kapanınca eski hâline döner; Ayna çökerse bir sonraki açılışta.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, DISPLAY_DEVICEW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

use crate::mac::MSG_PC_STATE;
use crate::{dragout, pccapture};
use crate::pchost::{self, store};
use crate::pcshare::Link;
use crate::util;

/// "0": kapalı. Varsayılan açık.
const SETTING: &str = "PcKapaliEkranlar";
/// Gücünü bildirebildiği görülmüş monitörler (satır başına aygıt yolu).
const KNOWN: &str = "PcEkranYanitlari";
/// Düzen şu an değiştirilmiş: çökme sonrası geri alınsın.
const CHANGED: &str = "PcEkranDuzeni";
const MAX_KNOWN: usize = 64;
const POWER: u8 = 0xD6;
/// Uyuyan ekranların uyanması ve okumalar arası.
const WAKE: Duration = Duration::from_secs(3);
const AGAIN: Duration = Duration::from_millis(1500);
/// Kapalı olduğunu kendisi söyleyen monitöre bu kadar, yalnız susana bu kadar kez bakılır.
const ROUNDS: usize = 2;
const ROUNDS_SILENT: usize = 5;
const CHECK_EVERY: Duration = Duration::from_millis(400);
/// Geri alma başarısızsa yeniden deneme aralığı.
const RETRY: Duration = Duration::from_secs(5);
/// Oturum bitince bu kadar beklenir: kısa kopmada düzen gidip gelmesin.
const LINGER: Duration = Duration::from_secs(30);
/// İzleyenin istekleri arası: art arda gelen istekler düzeni durmadan değiştirmesin, yerel kullanım da görülsün.
const ASK_EVERY: Duration = Duration::from_secs(1);
const LEARN_FIRST: Duration = Duration::from_secs(20);
const LEARN_EVERY: Duration = Duration::from_secs(30 * 60);
/// Girdinin buradan olduğu, gönderdiğimiz son girdiden bu kadar sonraysa anlaşılır (ms).
const LOCAL_GAP: i32 = 250;
const APPLY: SET_DISPLAY_CONFIG_FLAGS = SET_DISPLAY_CONFIG_FLAGS(SDC_APPLY.0 | SDC_USE_SUPPLIED_DISPLAY_CONFIG.0 | SDC_ALLOW_CHANGES.0);
const NO_MODE: u32 = u32::MAX;

type Config = (Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>);

/// Oturumlardan bekçiye (`keeper`) giden bilgi. Düzeni yalnız o değiştirir: oturumlar üst üste binse de tek sıra.
struct State {
    live: u32,
    /// Açılan oturumların sayısı ve sonuncusu.
    session: u32,
    link: Weak<Link>,
    running: bool,
    /// Ayna kapanıyor: düzen hemen geri gelsin.
    quit: bool,
    /// İzleyenin isteği: yalnız izlenen monitör kalsın ya da hepsi geri gelsin.
    ask: Option<bool>,
    /// Monitörler şu an çıkarılmış.
    small: bool,
}

static STATE: Mutex<State> = Mutex::new(State { live: 0, session: 0, link: Weak::new(), running: false, quit: false, ask: None, small: false });

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn enabled() -> bool {
    store::text(SETTING).as_deref() != Some("0")
}

/// Kapatılınca değişmiş düzen hemen geri gelir (bekçi görür).
pub fn set_enabled(on: bool) {
    store::set_text(SETTING, if on { "1" } else { "0" });
}

// ---------------------------------------------------------------------------------------------
// Karar (saf)

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Power {
    On,
    Off,
    /// Bu monitör gücünü hiç bildirmedi.
    Unknown,
}

/// `reply`: VCP D6 yanıtı (1 açık, 2–3 uykuda, 4–5 kapalı). Uykudaki monitör kapalı sayılmaz.
fn judge(reply: Option<u32>, known: bool) -> Power {
    match reply.map(|v| v & 0xFF) {
        Some(4 | 5) => Power::Off,
        Some(_) => Power::On,
        None if known => Power::Off,
        None => Power::Unknown,
    }
}

/// Hangi monitörler kalsın (`all`: birincil mi, gücü). Değişiklik gerekmiyorsa yok.
fn plan(all: &[(bool, Power)]) -> Option<Vec<bool>> {
    if all.len() < 2 || all.iter().all(|m| m.1 != Power::Off) {
        return None;
    }
    let mut keep: Vec<bool> = all.iter().map(|m| m.1 != Power::Off).collect();
    if !keep.contains(&true) {
        // Hepsi kapalı: biri sanal ekran gibi kalır.
        let one = all.iter().position(|m| m.0).unwrap_or(0);
        keep[one] = true;
    }
    Some(keep)
}

/// Yalnız `keep` olan yollardan oluşan düzen; birincil çıkarıldıysa kalanlardan ilki başlangıç noktasına kayar.
fn reduced((paths, modes): &Config, keep: &[bool]) -> Config {
    let mut kept: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    let mut used: Vec<u32> = Vec::new();
    let mut renumber = |i: u32| {
        if i as usize >= modes.len() {
            return NO_MODE;
        }
        let at = used.iter().position(|u| *u == i).unwrap_or_else(|| {
            used.push(i);
            used.len() - 1
        });
        at as u32
    };
    for (path, _) in paths.iter().zip(keep).filter(|p| *p.1) {
        let mut p = *path;
        unsafe {
            p.sourceInfo.Anonymous.modeInfoIdx = renumber(path.sourceInfo.Anonymous.modeInfoIdx);
            p.targetInfo.Anonymous.modeInfoIdx = renumber(path.targetInfo.Anonymous.modeInfoIdx);
        }
        kept.push(p);
    }
    let mut left: Vec<DISPLAYCONFIG_MODE_INFO> = used.iter().map(|i| modes[*i as usize]).collect();
    let sources = || left.iter().filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE).map(|m| unsafe { m.Anonymous.sourceMode.position });
    let home = sources().find(|p| p.x == 0 && p.y == 0).or_else(|| sources().next()).unwrap_or_default();
    for m in left.iter_mut().filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) {
        unsafe {
            m.Anonymous.sourceMode.position.x -= home.x;
            m.Anonymous.sourceMode.position.y -= home.y;
        }
    }
    (kept, left)
}

// ---------------------------------------------------------------------------------------------
// Monitörler

struct Screen {
    /// "\\.\DISPLAY1".
    name: [u16; 32],
    primary: bool,
    /// Monitörün kalıcı aygıt yolu.
    id: String,
    /// Okunmadıysa da yok.
    reply: Option<u32>,
}

fn screens(read: bool) -> Vec<Screen> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        (*(lp.0 as *mut Vec<HMONITOR>)).push(m);
        BOOL::from(true)
    }
    let mut all: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    all.into_iter().filter_map(|m| unsafe { screen(m, read) }).collect()
}

unsafe fn screen(m: HMONITOR, read: bool) -> Option<Screen> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    GetMonitorInfoW(m, &mut info as *mut _ as *mut MONITORINFO).as_bool().then_some(())?;
    let mut device = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
    // 1: EDD_GET_DEVICE_INTERFACE_NAME.
    let found = EnumDisplayDevicesW(windows::core::PCWSTR(info.szDevice.as_ptr()), 0, &mut device, 1).as_bool();
    let end = device.DeviceID.iter().position(|c| *c == 0).unwrap_or(0);
    Some(Screen {
        name: info.szDevice,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        id: if found { String::from_utf16_lossy(&device.DeviceID[..end]) } else { String::new() },
        reply: if read { power(m) } else { None },
    })
}

/// Monitörün bildirdiği güç; aynı görüntüyü gösteren birkaç monitörden biri açıksa açık.
unsafe fn power(m: HMONITOR) -> Option<u32> {
    let mut n = 0;
    GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).ok()?;
    let mut list = vec![PHYSICAL_MONITOR::default(); n as usize];
    GetPhysicalMonitorsFromHMONITOR(m, &mut list).ok()?;
    let mut best: Option<u32> = None;
    for p in &list {
        let handle = p.hPhysicalMonitor;
        // DDC hattı ara sıra yanıtsız kalır.
        for _ in 0..3 {
            let mut value = 0;
            if GetVCPFeatureAndVCPFeatureReply(handle, POWER, None, &mut value, None) != 0 {
                best = Some(best.map_or(value & 0xFF, |b| b.min(value & 0xFF)));
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    let _ = DestroyPhysicalMonitors(&list);
    best
}

static LEARNING: Mutex<()> = Mutex::new(());

/// Yanıt veren monitörleri hatırlar.
fn learn(all: &[Screen]) {
    let _one = LEARNING.lock().unwrap_or_else(|e| e.into_inner());
    let old = store::text(KNOWN).unwrap_or_default();
    let mut known: Vec<&str> = old.lines().collect();
    for s in all.iter().filter(|s| s.reply.is_some() && !s.id.is_empty()) {
        if !known.contains(&s.id.as_str()) {
            known.push(&s.id);
        }
    }
    let skip = known.len().saturating_sub(MAX_KNOWN);
    let new = known[skip..].join("\n");
    if new != old {
        store::set_text(KNOWN, &new);
    }
}

/// Susması kapalı olduğu anlamına gelmiyormuş (bilgisayarın başında biri vardı): yeniden yanıt verene dek sayılmaz.
fn unlearn(ids: &[String]) {
    let _one = LEARNING.lock().unwrap_or_else(|e| e.into_inner());
    let old = store::text(KNOWN).unwrap_or_default();
    let new = old.lines().filter(|k| !ids.iter().any(|i| i == k)).collect::<Vec<_>>().join("\n");
    if new != old {
        store::set_text(KNOWN, &new);
    }
}

/// Aynı sırada her monitörün gücü.
fn powers(all: &[Screen]) -> Vec<Power> {
    let known = store::text(KNOWN).unwrap_or_default();
    all.iter().map(|s| judge(s.reply, !s.id.is_empty() && known.lines().any(|k| k == s.id))).collect()
}

// ---------------------------------------------------------------------------------------------
// Düzen

fn current() -> Option<Config> {
    unsafe {
        let (mut p, mut m) = (0, 0);
        (GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut p, &mut m) == ERROR_SUCCESS).then_some(())?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); p as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); m as usize];
        (QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut p, paths.as_mut_ptr(), &mut m, modes.as_mut_ptr(), None) == ERROR_SUCCESS).then_some(())?;
        paths.truncate(p as usize);
        modes.truncate(m as usize);
        Some((paths, modes))
    }
}

/// Yolun masaüstündeki adı ("\\.\DISPLAY1").
fn source_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<[u16; 32]> {
    let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
    name.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
    name.header.adapterId = path.sourceInfo.adapterId;
    name.header.id = path.sourceInfo.id;
    (unsafe { DisplayConfigGetDeviceInfo(&mut name.header) } == 0).then_some(name.viewGdiDeviceName)
}

/// Yol başına kalsın mı; bir yolun monitörü bulunamazsa hiçbir şeye dokunulmaz.
fn keep_paths(paths: &[DISPLAYCONFIG_PATH_INFO], all: &[Screen], keep: &[bool]) -> Option<Vec<bool>> {
    paths
        .iter()
        .map(|p| {
            let name = source_name(p)?;
            all.iter().position(|s| s.name == name).map(|i| keep[i])
        })
        .collect()
}

fn set(config: &Config, flags: SET_DISPLAY_CONFIG_FLAGS) -> i32 {
    unsafe { SetDisplayConfig(Some(&config.0), Some(&config.1), flags) }
}

/// Eski düzeni geri getirir; olmazsa Windows'un kayıtlı düzenini.
fn put_back(before: &Config, why: &str) -> bool {
    let mut code = set(before, APPLY);
    if code != 0 {
        code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_USE_DATABASE_CURRENT) };
    }
    if code == 0 {
        store::set_flag(CHANGED, false);
    }
    util::log(&format!("PC paylaşımı: monitör düzeni geri alındı ({why}, sonuç {code})."));
    code == 0
}

/// Ayna kapanırken (arayüz iş parçacığında): değişmiş düzen geri gelene dek, en çok birkaç saniye beklenir.
pub fn shutdown() {
    state().quit = true;
    let until = Instant::now() + Duration::from_secs(6);
    while state().running && Instant::now() < until {
        // Düzen değişirken Windows pencerelere ileti yollar: işlenmezse o da bizi beklerdi.
        unsafe { dragout::pump(Duration::from_millis(50)) };
    }
}

/// Açılışta: çökmeden kalan düzen geri alınır, yanıt veren monitörler öğrenilir.
pub fn start() {
    if cfg!(test) {
        return;
    }
    if store::flag(CHANGED) {
        let code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_USE_DATABASE_CURRENT) };
        // Olmadıysa bir sonraki açılışta yeniden denenir.
        store::set_flag(CHANGED, code != 0);
        util::log(&format!("PC paylaşımı: önceki çalışmadan kalan monitör düzeni geri alındı (sonuç {code})."));
    }
    std::thread::spawn(|| {
        std::thread::sleep(LEARN_FIRST);
        loop {
            if pchost::enabled() && enabled() {
                learn(&screens(true));
            }
            std::thread::sleep(LEARN_EVERY);
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Oturum

/// Bu bilgisayarın kendi faresi ya da klavyesi `since` anından sonra kullanıldı mı (`GetTickCount`). Uzaktan
/// gönderdiğimiz girdi de Windows'un "son girdi" zamanını ilerletir: ondan ayrılır.
fn used_here(since: u32) -> bool {
    let mut last = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // Önce bu okunur: arada gönderilen uzaktan girdi yerel sanılmasın.
    let read = unsafe { GetLastInputInfo(&mut last) }.as_bool();
    local(last.dwTime, pccapture::last_sent(), since) && read
}

fn local(last: u32, sent: u32, since: u32) -> bool {
    last.wrapping_sub(since) as i32 > 0 && last.wrapping_sub(sent) as i32 > LOCAL_GAP
}

/// Oturum açıldı. Her çağrının karşılığı bir `ended`.
pub fn follow(link: &Arc<Link>) {
    let mut s = state();
    s.live += 1;
    s.session += 1;
    s.link = Arc::downgrade(link);
    s.ask = None;
    let _ = link.tx.send(vec![MSG_PC_STATE, pchost::PC_ONLY, u8::from(s.small)]);
    if !cfg!(test) && !s.running && !s.quit && enabled() {
        s.running = true;
        std::thread::spawn(keeper);
    }
}

/// İzleyen yalnız izlediği monitör kalsın ya da hepsi geri gelsin istedi (`SETTING` kapalıyken de). Sonuç bildirilir.
pub fn only(link: &Arc<Link>, on: bool) {
    let mut s = state();
    if !std::ptr::eq(s.link.as_ptr(), Arc::as_ptr(link)) {
        return;
    }
    s.ask = Some(on);
    if !cfg!(test) && !s.running && !s.quit {
        s.running = true;
        std::thread::spawn(keeper);
    }
}

pub fn ended() {
    let mut s = state();
    s.live = s.live.saturating_sub(1);
}

/// Çıkarılmış monitörler.
struct Reduced {
    before: Config,
    /// Yalnız sustuğu için kapalı sayılanların aygıt yolları.
    silent: Vec<String>,
    since: u32,
    /// İzleyen istedi: kapalı monitör ayarına bağlı değil.
    asked: bool,
}

/// Düzenin tek sahibi: oturum açılınca kapalı monitörleri çıkarır, gerekince geri getirir. Oturum kalmayınca biter.
fn keeper() {
    let mut reduced: Option<Reduced> = None;
    // Bakılan son oturum: her oturumda bir kez denenir.
    let mut seen = 0;
    let mut idle: Option<Instant> = None;
    let mut asked_at: Option<Instant> = None;
    loop {
        let (live, session, link, quit, ask) = {
            let mut s = state();
            if reduced.is_none() && (s.live == 0 || s.quit || (!enabled() && s.ask.is_none())) {
                s.running = false;
                return;
            }
            // Yeni oturumun isteğine, oturumun kendisine bakıldıktan sonra bakılır.
            let ready = s.session == seen && !s.quit && asked_at.map_or(true, |t| t.elapsed() >= ASK_EVERY);
            let ask = if ready { s.ask.take() } else { None };
            (s.live, s.session, s.link.upgrade(), s.quit, ask)
        };
        if session != seen {
            seen = session;
            match (&mut reduced, &link) {
                // Önceki oturumdan kalan düzen bu oturumda da sürer.
                (Some(r), Some(link)) => {
                    r.since = unsafe { GetTickCount() };
                    changed(link, r.asked);
                }
                (none, Some(link)) if enabled() => *none = reduce(link),
                _ => {}
            }
            continue;
        }
        if let (Some(on), Some(link)) = (ask, &link) {
            let looking = shown(link);
            let done = if on {
                keep_one(link, &mut reduced)
            } else {
                reduced.as_ref().map_or(true, |r| put_back(&r.before, "izleyen istedi"))
            };
            if !done {
                let _ = link.tx.send(vec![MSG_PC_STATE, pchost::PC_NOTICE, pchost::NOTICE_ONLY_FAILED]);
            } else if !on {
                reduced = None;
                restored(link, looking);
            }
            asked_at = Some(Instant::now());
            continue;
        }
        idle = if live == 0 { idle.or_else(|| Some(Instant::now())) } else { None };
        if let Some(r) = &reduced {
            let here = used_here(r.since);
            let why = if quit {
                "Ayna kapanıyor"
            } else if !enabled() && !r.asked {
                "ayar kapatıldı"
            } else if here {
                // Biri bilgisayarın başına geçti: monitörlerini açabilir.
                "bu bilgisayar kullanılıyor"
            } else if idle.is_some_and(|t| t.elapsed() > LINGER) {
                "oturum bitti"
            } else {
                ""
            };
            if !why.is_empty() {
                if here {
                    unlearn(&r.silent);
                }
                let looking = link.as_ref().and_then(|l| shown(l));
                if put_back(&r.before, why) {
                    reduced = None;
                    state().small = false;
                    if let Some(link) = &link {
                        restored(link, looking);
                    }
                } else if quit {
                    // Bir sonraki açılış düzeltir (`start`).
                    state().running = false;
                    return;
                } else {
                    std::thread::sleep(RETRY);
                }
                continue;
            }
        }
        std::thread::sleep(CHECK_EVERY);
    }
}

/// Yakalama yeni düzene geçer, izleyene haber verilir.
fn changed(link: &Link, asked: bool) {
    tell(link, true, 0, if asked { pchost::NOTICE_ONLY } else { pchost::NOTICE_DISPLAYS });
}

/// `looking`: izlenen monitör; hepsi geri gelince yine o izlenir.
fn restored(link: &Link, looking: Option<String>) {
    let at = looking.and_then(|name| pccapture::monitors().ok()?.iter().position(|m| m.name == name));
    tell(link, false, at.unwrap_or(0), pchost::NOTICE_ALL);
}

/// İzleyenin şu an gördüğü monitörün adı: istediğine henüz geçilmemiş olabilir.
fn shown(link: &Link) -> Option<String> {
    let seen = *link.monitor.lock().unwrap_or_else(|e| e.into_inner());
    let all = pccapture::monitors().ok()?;
    all.iter().find(|m| m.rect == seen).or(all.get(link.monitor_index.load(Ordering::SeqCst))).map(|m| m.name.clone())
}

fn tell(link: &Link, small: bool, at: usize, notice: u8) {
    state().small = small;
    link.monitor_index.store(at, Ordering::SeqCst);
    link.remake.store(true, Ordering::SeqCst);
    let _ = link.tx.send(vec![MSG_PC_STATE, pchost::PC_ONLY, u8::from(small)]);
    let _ = link.tx.send(vec![MSG_PC_STATE, pchost::PC_NOTICE, notice]);
}

/// Yalnız izlenen monitör kalır; önceden çıkarılmış olanlar varsa ilk düzen saklı kalır. Olmadıysa false.
fn keep_one(link: &Link, reduced_now: &mut Option<Reduced>) -> bool {
    let kept = || -> Option<Config> {
        // Kilit ekranında ve güvenli masaüstünde Windows düzen değiştirtmez.
        (!link.blocked()).then_some(())?;
        let all = screens(false);
        let name = shown(link)?;
        let keep: Vec<bool> = all.iter().map(|s| String::from_utf16_lossy(&s.name).trim_end_matches('\0') == name).collect();
        let before = current()?;
        let paths = keep_paths(&before.0, &all, &keep)?;
        (paths.contains(&true) && paths.contains(&false)).then_some(())?;
        store::set_flag(CHANGED, true);
        let code = set(&reduced(&before, &paths), APPLY);
        let off = paths.iter().filter(|k| !**k).count();
        util::log(&format!("PC paylaşımı: izleyen istedi, {off} monitör devre dışı, {name} kaldı (sonuç {code})."));
        if code != 0 {
            store::set_flag(CHANGED, reduced_now.is_some());
            return None;
        }
        Some(before)
    };
    let Some(now) = kept() else {
        // Zaten tek monitör kalmıştı.
        return reduced_now.is_some() && pccapture::monitors().is_ok_and(|m| m.len() == 1);
    };
    let (before, silent) = reduced_now.take().map_or((now, Vec::new()), |r| (r.before, r.silent));
    *reduced_now = Some(Reduced { before, silent, since: unsafe { GetTickCount() }, asked: true });
    changed(link, true);
    true
}

fn wait(link: &Link, time: Duration) -> bool {
    let until = Instant::now() + time;
    while link.alive() && Instant::now() < until && state().ask.is_none() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let s = state();
    // İzleyenin kendi isteği beklemez.
    link.alive() && enabled() && !s.quit && s.ask.is_none()
}

/// Kapalı monitörleri çıkarır; gerek yoksa ya da emin olunamıyorsa yok.
fn reduce(link: &Link) -> Option<Reduced> {
    // Kilit ekranında ve güvenli masaüstünde Windows düzen değiştirtmez.
    while link.blocked() {
        wait(link, Duration::from_millis(500)).then_some(())?;
    }
    let opened = unsafe { GetTickCount() };
    // Ekranlar uykudaysa önce uyansın: uyuyan kapalı sanılmasın.
    pccapture::nudge();
    wait(link, WAKE).then_some(())?;
    let all = screens(true);
    learn(&all);
    let mut powers_now = powers(&all);
    let mut silent = vec![false; all.len()];
    let mut round = 1;
    while powers_now.contains(&Power::Off) {
        let quiet = all.iter().zip(&powers_now).any(|(s, p)| *p == Power::Off && s.reply.is_none());
        if round >= ROUNDS && !(quiet || silent.contains(&true)) || round >= ROUNDS_SILENT {
            break;
        }
        wait(link, AGAIN).then_some(())?;
        round += 1;
        let again = screens(true);
        (again.len() == all.len() && again.iter().zip(&all).all(|(a, b)| a.name == b.name)).then_some(())?;
        for (i, p) in powers(&again).into_iter().enumerate() {
            // Her bakışta kapalı olmalı.
            if p != Power::Off && powers_now[i] == Power::Off {
                powers_now[i] = Power::On;
            }
            silent[i] |= again[i].reply.is_none() && powers_now[i] == Power::Off;
        }
    }
    let seen: Vec<(bool, Power)> = all.iter().zip(&powers_now).map(|(s, p)| (s.primary, *p)).collect();
    let list: Vec<String> = all.iter().zip(&seen).map(|(s, (primary, p))| format!("{}{p:?} (yanıt {:?})", if *primary { "birincil " } else { "" }, s.reply)).collect();
    util::log(&format!("PC paylaşımı: monitörlerin gücü: {}; {round} bakış.", list.join(", ")));
    let keep = plan(&seen)?;
    let before = current()?;
    let paths = keep_paths(&before.0, &all, &keep)?;
    if !paths.contains(&true) || !paths.contains(&false) || link.blocked() || used_here(opened) || !wait(link, Duration::ZERO) {
        return None;
    }
    store::set_flag(CHANGED, true);
    let code = set(&reduced(&before, &paths), APPLY);
    let off = paths.iter().filter(|k| !**k).count();
    util::log(&format!("PC paylaşımı: {off} kapalı monitör devre dışı bırakıldı, {} kaldı (sonuç {code}).", paths.len() - off));
    if code != 0 {
        store::set_flag(CHANGED, false);
        return None;
    }
    changed(link, false);
    let gone = |i: usize| !keep[i] && (silent[i] || all[i].reply.is_none());
    Some(Reduced { before, silent: (0..all.len()).filter(|i| gone(*i)).map(|i| all[i].id.clone()).collect(), since: unsafe { GetTickCount() }, asked: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_monitors_known_to_be_off_go() {
        use Power::*;
        assert_eq!([Some(1), Some(2), Some(4), Some(5), Some(0x0104)].map(|r| judge(r, true)), [On, On, Off, Off, Off]);
        assert_eq!((judge(None, true), judge(None, false)), (Off, Unknown));
        assert_eq!(plan(&[(true, On), (false, On)]), None);
        assert_eq!(plan(&[(true, On), (false, Unknown)]), None, "emin olunamayana dokunulmaz");
        assert_eq!(plan(&[(true, Off)]), None, "tek monitör kalır");
        assert_eq!(plan(&[(false, On), (true, Off), (false, Off)]), Some(vec![true, false, false]));
        assert_eq!(plan(&[(false, Off), (true, Off), (false, Off)]), Some(vec![false, true, false]), "hepsi kapalı: birincil kalır");
        assert_eq!(plan(&[(true, Off), (false, Unknown)]), Some(vec![false, true]));
    }

    #[test]
    fn the_rest_starts_at_the_origin() {
        let source = |x: i32| {
            let mut m = DISPLAYCONFIG_MODE_INFO { infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, ..Default::default() };
            m.Anonymous.sourceMode.position = POINTL { x, y: 10 * i32::from(x != 0) };
            m
        };
        let target = DISPLAYCONFIG_MODE_INFO { infoType: DISPLAYCONFIG_MODE_INFO_TYPE_TARGET, ..Default::default() };
        let path = |s: u32, t: u32| {
            let mut p = DISPLAYCONFIG_PATH_INFO::default();
            p.sourceInfo.Anonymous.modeInfoIdx = s;
            p.targetInfo.Anonymous.modeInfoIdx = t;
            p
        };
        let config: Config = (vec![path(0, 1), path(2, 3), path(4, NO_MODE)], vec![source(0), target, source(1920), target, source(3840)]);
        let at = |c: &Config, i: usize| unsafe {
            let m = c.1[c.0[i].sourceInfo.Anonymous.modeInfoIdx as usize].Anonymous.sourceMode.position;
            (m.x, m.y)
        };
        // Birincil çıkınca kalanların ilki (0,0)'a, öbürü aynı aralıkla.
        let c = reduced(&config, &[false, true, true]);
        assert_eq!((c.0.len(), c.1.len(), at(&c, 0), at(&c, 1)), (2, 3, (0, 0), (1920, 0)));
        assert_eq!(unsafe { c.0[1].targetInfo.Anonymous.modeInfoIdx }, NO_MODE);
        // Birincil kalınca yerler değişmez.
        let c = reduced(&config, &[true, false, true]);
        assert_eq!((at(&c, 0), at(&c, 1)), ((0, 0), (3840, 10)));
    }

    #[test]
    fn remote_input_is_not_local_use() {
        assert!(!local(5000, 5000, 1000), "uzaktan gönderilen");
        assert!(!local(5100, 5000, 1000));
        assert!(local(5400, 5000, 1000));
        assert!(!local(900, 100, 1000), "izleme başlamadan önce");
        // Sayaç başa dönerken.
        assert!(local(300, u32::MAX - 100, u32::MAX - 500));
    }

    /// Elle: `cargo test --release --locked displays_can_be_reduced -- --ignored --nocapture`. Monitörlerin gücünü
    /// okur ve her birini tek başına bırakan düzeni Windows'a yalnız DOĞRULATIR (SDC_VALIDATE): ekran değişmez.
    #[test]
    #[ignore]
    fn displays_can_be_reduced() {
        let all = screens(true);
        let before = current().expect("düzen okunamadı");
        println!("{} monitör, {} yol", all.len(), before.0.len());
        for s in &all {
            println!("  birincil {} güç {:?} {}", s.primary, s.reply, s.id);
        }
        let check = SET_DISPLAY_CONFIG_FLAGS(SDC_VALIDATE.0 | SDC_USE_SUPPLIED_DISPLAY_CONFIG.0 | SDC_ALLOW_CHANGES.0);
        assert_eq!(set(&before, check), 0, "bugünkü düzen");
        for one in 0..all.len() {
            let keep: Vec<bool> = (0..all.len()).map(|i| i == one).collect();
            let keep = keep_paths(&before.0, &all, &keep).expect("yol eşleşmedi");
            let after = reduced(&before, &keep);
            assert_eq!((after.0.len(), set(&after, check)), (1, 0), "{one}");
        }
        let after = current().unwrap();
        assert_eq!(after.0.len(), before.0.len(), "düzen değişmemeli");
    }
}
