//! Mac penceresinin zamanlayıcısıyla yürüyen işler: Mac'te kopyalanan dosyaların alınması, zamanlı uyku,
//! aktarım bitince uyutma, oyun kipi ve bağlantıyı bekleyen uygulama kısayolu.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::EventLog::{
    EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender, EvtRenderEventXml, EVT_HANDLE,
};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount, GetTickCount64};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible, SendMessageTimeoutW, SMTO_ABORTIFHUNG,
    WM_COPYDATA,
};

use crate::i18n::{t, tf};
use crate::macextra::Power;
use crate::macview::{self, Look};
use crate::{appview, mac, util};

/// Zamanlı uyku ayarı: 0 kapalı, yoksa gece yarısından dakika + 1.
const SLEEP_SETTING: PCWSTR = w!("OzUykuSaati");
const SLEEP_TIMES: [u32; 9] = [22 * 60, 23 * 60, 23 * 60 + 30, 0, 30, 60, 90, 120, 180];
/// Saat gelince Mac kullanılıyorsa bitmesi bu süre boyunca beklenir.
const SLEEP_WINDOW: u32 = 6 * 60;
/// Mac penceresi açık kalsa da bu kadar süre dokunulmadıysa kullanılmıyor sayılır.
const IDLE: Duration = Duration::from_secs(600);
/// Uygulama kısayolu Mac'in uyanıp bağlanmasını bu kadar bekler.
const LAUNCH_WAIT: Duration = Duration::from_secs(90);
const COPY_MAGIC: usize = 0x41594E41;

pub const APP_FLAG: &str = "--mac-uygulama";
pub const WINDOW_FLAG: &str = "--mac-pencere";

struct Launch {
    path: String,
    window: bool,
    until: Instant,
}

#[derive(Default)]
struct Jobs {
    launch: Option<Launch>,
    /// Aktarım bitince uyut: en son iş görülen an.
    sleep_after: Option<Instant>,
    game: bool,
    /// Zamanlı uyku bu gece henüz yapılmadı (saat penceresinin dışındayken kurulur).
    armed: bool,
    sleep_checked: Option<Instant>,
}

thread_local! {
    static JOBS: RefCell<Jobs> = RefCell::default();
}

fn jobs<R>(f: impl FnOnce(&mut Jobs) -> R) -> R {
    JOBS.with(|j| f(&mut j.borrow_mut()))
}

/// 200 ms'de bir (Mac durumu ödünç alınmadan).
pub fn tick() {
    fetch_copied();
    launch_tick();
    sleep_after_tick();
    sleep_time_tick();
    if game() && (macview::look() != Look::Full || !unsafe { IsWindowVisible(macview::main_hwnd()).as_bool() }) {
        end_game();
    }
}

// --- Bilgisayarın kapanması

/// Biten oturum bilgisayar kapandığı için mi bitiyor? `WM_ENDSESSION` kapanmayı yeniden başlatmadan ayırmaz
/// (Hızlı başlatmada oturum kapatma gibi de gelebilir); Windows türünü kapanış başlarken Sistem günlüğüne
/// yazar (User32, 1074). `logoff`: ileti oturum ya da uygulama kapatma diyor; yeni kayıt yoksa öyledir.
pub fn powering_off(logoff: bool) -> bool {
    let uptime = unsafe { GetTickCount64() };
    match last_shutdown(uptime.min(120_000)) {
        Some(xml) => !is_restart(&xml),
        None if logoff => false,
        // Süreli kapatmada (shutdown /t) kayıt daha eskidir; bu açılıştan öncekiler sayılmaz.
        None => !last_shutdown(uptime).is_some_and(|xml| is_restart(&xml)),
    }
}

/// Son `within` milisaniyedeki en yeni kapanış kaydı (XML).
fn last_shutdown(within: u64) -> Option<String> {
    let query = util::wide(&format!(
        "*[System[Provider[@Name='User32'] and EventID=1074 and TimeCreated[timediff(@SystemTime) <= {within}]]]"
    ));
    unsafe {
        let found = EvtQuery(None, w!("System"), PCWSTR(query.as_ptr()), EvtQueryChannelPath.0 | EvtQueryReverseDirection.0).ok()?;
        let mut events = [0isize; 1];
        let mut count = 0;
        let next = EvtNext(found, &mut events, 1000, 0, &mut count);
        let _ = EvtClose(found);
        if next.is_err() || count == 0 {
            return None;
        }
        let event = EVT_HANDLE(events[0]);
        let mut buf = vec![0u16; 16 * 1024];
        let (mut used, mut props) = (0, 0);
        let size = (buf.len() * 2) as u32;
        let drawn = EvtRender(None, event, EvtRenderEventXml.0, size, Some(buf.as_mut_ptr() as _), &mut used, &mut props);
        let _ = EvtClose(event);
        drawn.ok()?;
        Some(String::from_utf16_lossy(&buf[..(used as usize / 2).min(buf.len())]))
    }
}

/// Kapanış türü Windows'un dilinde yazılır ("kapat" / "yeniden başlat", "power off" / "restart").
fn is_restart(xml: &str) -> bool {
    let kind = xml.split("param5").nth(1).and_then(|s| s.split('<').next()).unwrap_or("").to_lowercase();
    ["restart", "yeniden", "neu", "marrer", "reinici", "riavvi"].iter().any(|w| kind.contains(w))
}

// --- Mac'te kopyalanan dosyalar

/// Küçük kopyalar hemen, büyükler kullanıcı Mac'ten başka bir pencereye geçince alınır (Mac'ten Mac'e
/// kopyalanan büyük dosya boşuna inmesin).
pub fn fetch_copied() {
    let Some((count, bytes)) = macview::with_mac(|m| m.copied().filter(|_| m.connected() && m.incoming_purpose().is_none())).flatten() else {
        return;
    };
    let away = unsafe {
        let mut pid = 0;
        let front = GetForegroundWindow();
        GetWindowThreadProcessId(front, Some(&mut pid));
        !front.is_invalid() && pid != 0 && pid != GetCurrentProcessId()
    };
    if bytes <= mac::SMALL_COPY {
        macview::with_mac(|m| m.request_copied());
    } else if away && bytes > mac::LARGE_COPY {
        macview::with_mac(|m| m.forget_copied());
        macview::say(t("Mac'te kopyalanan dosyalar 2 GB'tan büyük: sürükleyip bırakın.", "The files copied on the Mac are over 2 GB: drag and drop them instead."));
    } else if away && macview::with_mac(|m| m.request_copied()) == Some(true) {
        macview::say(&tf("Mac'te kopyalanan {} dosya alınıyor…", "Receiving {} files copied on the Mac…", &[&count]));
    }
}

// --- Mac uygulaması başlatma

/// Uygulamayı Mac penceresinde ya da kendi penceresinde açar; Mac uyuyorsa önce uyandırılıp bağlanılır.
pub fn launch(path: &str, window: bool) {
    if macview::connected() {
        open_app(path, window);
        return;
    }
    jobs(|j| j.launch = Some(Launch { path: path.into(), window, until: Instant::now() + LAUNCH_WAIT }));
    if !macview::enabled() {
        macview::set_enabled(true);
    }
    if macview::connect_and_wake() {
        macview::say(t("Mac'e bağlanılıyor…", "Connecting to the Mac…"));
    } else {
        macview::bring();
    }
}

fn open_app(path: &str, window: bool) {
    if window {
        appview::open(path);
    } else {
        macview::with_mac(|m| m.open_on_mac(path, false));
        macview::bring();
    }
}

fn launch_tick() {
    let connected = macview::connected();
    let (ready, late) = jobs(|j| match &j.launch {
        Some(_) if connected => (j.launch.take(), false),
        Some(l) if Instant::now() > l.until => (j.launch.take(), true),
        _ => (None, false),
    });
    if late {
        macview::say(t("Mac'e bağlanılamadı; uygulama açılmadı.", "Could not connect to the Mac; the app was not opened."));
    } else if let Some(l) = ready {
        open_app(&l.path, l.window);
    }
}

/// Komut satırındaki uygulama isteği (masaüstü kısayolu).
pub fn launch_request(args: &[String]) -> Option<(String, bool)> {
    let i = args.iter().position(|a| a == APP_FLAG || a == WINDOW_FLAG)?;
    let path = args.get(i + 1).filter(|p| valid_app(p))?;
    Some((path.clone(), args[i] == WINDOW_FLAG))
}

fn valid_app(path: &str) -> bool {
    path.len() <= 1024 && path.starts_with('/') && path.ends_with(".app") && !path.chars().any(|c| c.is_control())
}

/// Çalışan uygulamaya iletir; ulaştıysa true.
pub fn forward(path: &str, window: bool) -> bool {
    let text = format!("{}{path}", u8::from(window));
    let data = COPYDATASTRUCT { dwData: COPY_MAGIC, cbData: text.len() as u32, lpData: text.as_ptr() as _ };
    unsafe {
        let Ok(hwnd) = FindWindowW(macview::CLASS, PCWSTR::null()) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let mut answer = 0usize;
        let lp = LPARAM(&data as *const _ as isize);
        SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), lp, SMTO_ABORTIFHUNG, 5000, Some(&mut answer)).0 != 0 && answer == 1
    }
}

/// `forward` ile gelen istek (WM_COPYDATA).
pub unsafe fn received(lp: LPARAM) -> Option<(String, bool)> {
    let data = (lp.0 as *const COPYDATASTRUCT).as_ref()?;
    if data.dwData != COPY_MAGIC || data.lpData.is_null() || !(2..=1100).contains(&data.cbData) {
        return None;
    }
    let bytes = std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
    let (window, path) = std::str::from_utf8(bytes).ok()?.split_at_checked(1)?;
    valid_app(path).then(|| (path.to_string(), window == "1"))
}

// --- Uyku

pub fn sleep_time() -> Option<u32> {
    util::read_setting(SLEEP_SETTING).filter(|v| (1..=1440).contains(v)).map(|v| v - 1)
}

pub fn sleep_label() -> String {
    sleep_time().map_or(t("Kapalı", "Off").into(), |m| format!("{:02}:{:02}", m / 60, m % 60))
}

/// Ayardaki sıradaki saat (sonuncudan sonra kapalı).
pub fn cycle_sleep_time() {
    let next = match sleep_time() {
        None => Some(SLEEP_TIMES[0]),
        Some(m) => SLEEP_TIMES.iter().position(|&x| x == m).and_then(|i| SLEEP_TIMES.get(i + 1)).copied(),
    };
    util::write_setting(SLEEP_SETTING, next.map_or(0, |m| m + 1));
    jobs(|j| j.armed = next.is_some_and(|m| since(m, now_minutes()) >= SLEEP_WINDOW));
}

fn now_minutes() -> u32 {
    let now = unsafe { GetLocalTime() };
    now.wHour as u32 * 60 + now.wMinute as u32
}

/// Saatin üstünden geçen dakika (gece yarısı dönümüyle).
fn since(target: u32, now: u32) -> u32 {
    (now + 1440 - target) % 1440
}

fn idle() -> Duration {
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return Duration::ZERO;
        }
        Duration::from_millis(GetTickCount().wrapping_sub(info.dwTime) as u64)
    }
}

fn sleep_time_tick() {
    let Some(target) = sleep_time() else { return };
    let due = jobs(|j| {
        if j.sleep_checked.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
            return false;
        }
        j.sleep_checked = Some(Instant::now());
        if since(target, now_minutes()) >= SLEEP_WINDOW {
            j.armed = true;
            return false;
        }
        j.armed
    });
    if !due {
        return;
    }
    if !macview::connected() {
        // Saatten çok sonra bağlanan Mac (biri uyandırdı) karşısında kapanmasın: bu gece geçilir.
        if since(target, now_minutes()) >= 2 {
            jobs(|j| j.armed = false);
        }
        return;
    }
    if macview::working() || macview::playing() || (macview::in_use() && idle() < IDLE) {
        return;
    }
    jobs(|j| j.armed = false);
    util::log("Zamanlı uyku: Mac uyutuluyor.");
    macview::power(Power::Sleep);
}

pub fn sleep_after_on() -> bool {
    jobs(|j| j.sleep_after.is_some())
}

/// Süren dosya aktarımı ve kayıt bitince Mac'i uyutur; yeniden çağrılınca vazgeçer.
pub fn toggle_sleep_after() {
    if jobs(|j| j.sleep_after.take()).is_some() {
        macview::say(t("Vazgeçildi: Mac uyutulmayacak.", "Cancelled: the Mac will stay awake."));
    } else if macview::working() {
        jobs(|j| j.sleep_after = Some(Instant::now()));
        macview::say(t("Aktarım bitince Mac uyutulacak.", "The Mac will sleep when the transfer is done."));
    } else {
        macview::say(t("Süren bir dosya aktarımı ya da kayıt yok.", "No file transfer or recording is in progress."));
    }
}

fn sleep_after_tick() {
    let Some(last) = jobs(|j| j.sleep_after) else { return };
    if !macview::connected() {
        jobs(|j| j.sleep_after = None);
        macview::say(t("Bağlantı koptu: Mac uyutulmadı.", "Connection lost: the Mac was not put to sleep."));
    } else if macview::working() {
        jobs(|j| j.sleep_after = Some(Instant::now()));
    } else if last.elapsed() > Duration::from_secs(3) {
        jobs(|j| j.sleep_after = None);
        macview::power(Power::Sleep);
    }
}

// --- Oyun kipi

pub fn game() -> bool {
    jobs(|j| j.game)
}

/// Tam ekran, geçici olarak 1080p (en düşük gecikme), susan Mac bildirimleri ve yükseltilmiş öncelik.
pub fn toggle_game() {
    if game() {
        end_game();
        if macview::look() == Look::Full {
            macview::toggle_look(Look::Full);
        }
        return;
    }
    if macview::look() != Look::Full || !unsafe { IsWindowVisible(macview::main_hwnd()).as_bool() } {
        macview::toggle_look(Look::Full);
    }
    jobs(|j| j.game = true);
    macview::with_mac(|m| m.set_game(true));
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
    macview::say(t("Oyun kipi açık. Çıkmak için Ctrl+Alt+O.", "Game mode is on. Press Ctrl+Alt+O to leave."));
}

fn end_game() {
    jobs(|j| j.game = false);
    macview::with_mac(|m| m.set_game(false));
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
    }
}

/// Öndeki pencere (başlatıcı açılırken yapıştırılacak yer olarak hatırlanır).
pub fn front() -> HWND {
    unsafe { GetForegroundWindow() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_restart_from_shutdown() {
        let xml = |kind: &str| format!("<Data Name='param4'>0x0</Data><Data Name='param5'>{kind}</Data><Data Name='param6'>yeniden</Data>");
        assert!(is_restart(&xml("yeniden başlat")));
        assert!(is_restart(&xml("restart")));
        assert!(!is_restart(&xml("kapat")));
        assert!(!is_restart(&xml("power off")));
        assert!(!is_restart(""));
    }

    /// Elle: bu bilgisayarın son 30 gündeki son kapanış kaydını ve okuma süresini yazdırır.
    #[test]
    #[ignore]
    fn reads_last_shutdown() {
        let start = Instant::now();
        let xml = last_shutdown(30 * 24 * 3600 * 1000).expect("kayit yok");
        println!("{} ms, yeniden baslatma: {}\n{xml}", start.elapsed().as_millis(), is_restart(&xml));
        assert!(xml.contains("param5"));
    }

    #[test]
    fn sleep_window_crosses_midnight() {
        assert_eq!(since(23 * 60 + 30, 30), 60);
        assert_eq!(since(30, 30), 0);
        assert!(since(30, 29) >= SLEEP_WINDOW);
    }

    #[test]
    fn reads_shortcut_arguments() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(launch_request(&args(&["x", APP_FLAG, "/Applications/Safari.app"])), Some(("/Applications/Safari.app".into(), false)));
        assert_eq!(launch_request(&args(&["x", WINDOW_FLAG, "/A b.app"])), Some(("/A b.app".into(), true)));
        assert_eq!(launch_request(&args(&["x", APP_FLAG, "/bin/sh"])), None);
        assert_eq!(launch_request(&args(&["x", APP_FLAG])), None);
    }
}
