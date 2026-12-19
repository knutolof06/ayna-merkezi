//! Bu bilgisayarın ekranı görülürken (`pchost` oturumu) buradaki kişiye gösterilenler:
//!
//! - **Gösterge**: yakalanan monitörün üst ortasında ince hap, "● <cihaz> görüyor". Hep üstte, tıklamayı arkasına
//!   geçirir, odak almaz, imleç yaklaşınca saydamlaşır (hiç kaybolmaz), karşı tarafın görüntüsüne girmez.
//!   Gösterilemiyorsa oturum açılmaz (`confirmed`); sürerken kaybolur ve geri getirilemezse oturum biter.
//! - **Bildirim alanı simgesi**: yalnız oturum açıkken. Sol tık küçük kartı, sağ tık aynı maddelerin menüsünü açar.
//!   Windows simgeyi taşma menüsüne gizleyebildiğinden görünürlüğü gösterge sağlar; simge eklenemezse oturum
//!   düşmez, yeniden denenir.
//! - **Oturum kilidi**: `WTSRegisterSessionNotification` ile izlenir (`locked`).

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICONDATAW,
    NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hub::{self, card_bg_alpha, colorref, hit, palette, point, to_rect, Fonts, WM_MOUSELEAVE};
use crate::i18n::{t, tf};
use crate::menu::{self, item, Item};
use crate::pcfront;
use crate::pchost::{self, Viewer};
use crate::taskbar::{self, fill, hex, present, stroke, Canvas};
use crate::util;

/// Görünmeyen denetim penceresi (simgenin, kilit iletilerinin ve zamanlayıcıların sahibi), hap ve kart.
const CLASS: PCWSTR = w!("iPhoneAyna.PcSimge");
const PILL_CLASS: PCWSTR = w!("iPhoneAyna.PcGosterge");
const CARD_CLASS: PCWSTR = w!("iPhoneAyna.PcKart");

/// Denetim penceresine: WPARAM `SHOW` (LPARAM oturum no, yanıt 1 = gösterildi), `HIDE`, `PLACE`, `OPENED`, `GUARD_ON`, `GUARD_OFF`.
const WM_APP_NOTICE: u32 = WM_APP + 80;
const SHOW: usize = 1;
const HIDE: usize = 2;
const PLACE: usize = 3;
const OPENED: usize = 4;
const GUARD_ON: usize = 5;
const GUARD_OFF: usize = 6;
const WM_APP_ICON: u32 = WM_APP + 82;
const ICON_ID: u32 = 1;

/// Arayüz iş parçacığı göstergeyi bu sürede teyit etmezse oturum açılmaz.
const CONFIRM_MS: u32 = 3000;
const TIMER_FADE: usize = 1;
const FADE_MS: u32 = 80;
/// Hap öne alınır, durumu ve simge denetlenir.
const TIMER_KEEP: usize = 2;
const KEEP_MS: u32 = 2000;
/// İmleç yakındayken hapın görünürlüğü: arkası okunur ama gösterge hiç kaybolmaz (karşı taraf imleci üstünde
/// tutarak onu gizleyemesin).
const DIM: f32 = 0.35;
const STEP: f32 = 0.22;
/// Kart kapanırken simgeye basılmışsa yeniden açılmaz (ikinci tık kapatır).
const REOPEN: Duration = Duration::from_millis(300);

static CONTROL: AtomicIsize = AtomicIsize::new(0);
static LOCKED: AtomicBool = AtomicBool::new(false);
/// Yakalanan monitörün sanal masaüstündeki yeri.
static MONITOR: Mutex<Option<RECT>> = Mutex::new(None);

struct Pill {
    place: RECT,
    scale: f32,
    /// Tam görünür hali (önceden çarpılmış BGRA).
    pixels: Vec<u32>,
    alpha: f32,
}

struct Card {
    hwnd: HWND,
    viewer: Viewer,
    fonts: Fonts,
    scale: f32,
    light: bool,
    hover: Option<Act>,
    pressed: Option<Act>,
    tracking: bool,
}

#[derive(Default)]
struct State {
    pill_window: Option<HWND>,
    pill: Option<Pill>,
    icon: isize,
    icon_on: bool,
    icon_logged: bool,
    taskbar_created: u32,
    /// Kilit iletilerine kayıt oldu (açılışta hizmet hazır değilse sonra yeniden denenir).
    watching: bool,
    card: Option<Card>,
    card_closed: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// İçinde ileti pompalayabilen Win32 çağrısı yapılmaz.
fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().map(|mut s| f(&mut s)))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    Disconnect,
    Forget,
    StopSharing,
}

const ACTS: [Act; 3] = [Act::Disconnect, Act::Forget, Act::StopSharing];

impl Act {
    fn label(self) -> &'static str {
        match self {
            Act::Disconnect => t("Bağlantıyı kes", "Disconnect"),
            Act::Forget => t("Güveni kaldır", "Remove trust"),
            Act::StopSharing => t("Paylaşımı kapat", "Turn sharing off"),
        }
    }

    /// `viewer`: kart ya da menü açılırkenki cihaz (bu arada oturum değişmişse başkasına dokunulmaz).
    fn run(self, viewer: &Viewer) {
        match self {
            Act::Disconnect if pchost::viewer().is_some_and(|v| v.id == viewer.id) => pchost::disconnect(),
            Act::Disconnect => {}
            Act::Forget => {
                util::log("PC paylaşımı: bağlı cihazın güveni kaldırıldı.");
                pchost::forget(&viewer.id);
            }
            Act::StopSharing => pchost::set_enabled(false),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// `pchost`'un kullandıkları (`create` dışında her iş parçacığından)

/// Arayüz iş parçacığında, uygulama açılırken bir kez.
pub fn create() {
    if CONTROL.load(Ordering::SeqCst) != 0 {
        return;
    }
    unsafe {
        let Some(hwnd) = window(CLASS, Some(control_proc), WINDOW_EX_STYLE::default(), WNDCLASS_STYLES::default()) else {
            util::log("PC paylaşımı: gösterge penceresi kurulamadı; oturum açılamayacak.");
            return;
        };
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        with(|s| s.taskbar_created = created);
        watch_session(hwnd);
        CONTROL.store(hwnd.0 as isize, Ordering::SeqCst);
    }
}

/// Paylaşım açıldı ya da kapandı: öndeki pencerenin nöbetçisi (`pcfront`) onunla birlikte durur.
pub fn sharing(on: bool) {
    post(if on { GUARD_ON } else { GUARD_OFF });
}

/// Gösterge penceresi kuruldu mu (kurulamadıysa hiçbir oturum açılmaz).
pub fn ready() -> bool {
    CONTROL.load(Ordering::SeqCst) != 0
}

/// Göstergeyi arayüz iş parçacığına gösterttirir ve gerçekten göründüğünü bekler. Pencere yoksa, arayüz yanıt
/// vermiyorsa ya da gösteremediyse false: oturum açılmaz.
pub fn confirmed(serial: u64) -> bool {
    let h = CONTROL.load(Ordering::SeqCst);
    if h == 0 {
        return false;
    }
    let mut result = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            HWND(h as _),
            WM_APP_NOTICE,
            WPARAM(SHOW),
            LPARAM(serial as isize),
            SMTO_ABORTIFHUNG | SMTO_NORMAL,
            CONFIRM_MS,
            Some(&mut result),
        )
    };
    sent.0 != 0 && result == 1
}

fn post(what: usize) {
    let h = CONTROL.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as _), WM_APP_NOTICE, WPARAM(what), LPARAM(0));
        }
    }
}

/// Oturum bitti: yeni bir oturum açılmadıysa gösterge ve simge kalkar.
pub fn ended() {
    post(HIDE);
}

/// Çıkışta simge kaldırılır (Windows'ta artık simge kalmasın), bağlı cihaz için susturulan hoparlör açılır.
pub fn remove() {
    crate::pcaudio::restore(true);
    let h = CONTROL.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe {
            hide(HWND(h as _));
            pcfront::stop();
        }
    }
}

/// Yakalanan monitörün yeri; değiştiyse hap oraya taşınır.
pub fn set_monitor(r: RECT) {
    let old = MONITOR.lock().unwrap_or_else(|e| e.into_inner()).replace(r);
    if old != Some(r) {
        post(PLACE);
    }
}

/// Windows oturumu kilitli mi.
pub fn locked() -> bool {
    LOCKED.load(Ordering::SeqCst)
}

// ---------------------------------------------------------------------------------------------
// Pencereler

unsafe fn window(class: PCWSTR, proc_: WNDPROC, ex: WINDOW_EX_STYLE, style: WNDCLASS_STYLES) -> Option<HWND> {
    let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style,
        lpfnWndProc: proc_,
        hInstance: instance,
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        lpszClassName: class,
        ..Default::default()
    };
    // İkinci kayıt başarısız olur ama sınıf zaten vardır.
    RegisterClassExW(&wc);
    CreateWindowExW(ex, class, w!("Ayna"), WS_POPUP, 0, 0, 1, 1, HWND::default(), HMENU::default(), instance, None).ok()
}

unsafe fn watch_session(hwnd: HWND) {
    let ok = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION).is_ok();
    with(|s| s.watching = ok);
}

unsafe extern "system" fn control_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP_NOTICE => {
            let done = match wp.0 {
                SHOW => show(hwnd, lp.0 as u64),
                // Aynı cihaz yeniden bağlandıysa eski oturumun kapanışı göstergeyi kaldırmasın.
                HIDE => {
                    if pchost::viewer().is_none() {
                        hide(hwnd);
                    }
                    true
                }
                PLACE => {
                    replace_pill();
                    true
                }
                OPENED => {
                    opened(hwnd);
                    true
                }
                GUARD_ON => {
                    pcfront::start(hwnd);
                    true
                }
                GUARD_OFF => {
                    pcfront::stop();
                    true
                }
                _ => false,
            };
            LRESULT(isize::from(done))
        }
        WM_APP_ICON => {
            // Sürüm 4: olay LPARAM'ın alt 16 bitinde (NIN_SELECT / NIN_KEYSELECT), yer WPARAM'da.
            match (lp.0 & 0xFFFF) as u32 {
                0x0400 | 0x0401 => open_card(point(LPARAM(wp.0 as isize))),
                WM_CONTEXTMENU => open_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                TIMER_FADE => fade(),
                TIMER_KEEP => keep(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            let now = session_locked(locked(), wp.0 as u32);
            if LOCKED.swap(now, Ordering::SeqCst) != now {
                if let Some(v) = pchost::viewer() {
                    util::log(&format!("PC paylaşımı: ekran {}; {} bağlı kalıyor.", if now { "kilitlendi" } else { "kilidi açıldı" }, v.name));
                }
            }
            LRESULT(0)
        }
        // Monitör düzeni, ölçek ya da çalışma alanı değişti.
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            replace_pill();
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ if msg != 0 && with(|s| s.taskbar_created) == Some(msg) => {
            // Gezgin yeniden başladı: simge yeniden eklenir (gösterge bu arada görünür kaldı).
            with(|s| s.icon_on = false);
            add_icon(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Oturum iletisinden (`WM_WTSSESSION_CHANGE`) sonra kilitli mi.
fn session_locked(now: bool, event: u32) -> bool {
    match event {
        WTS_SESSION_LOCK => true,
        WTS_SESSION_UNLOCK | WTS_SESSION_LOGON => false,
        _ => now,
    }
}

/// `serial` oturumu hâlâ etkinse göstergeyi gösterir; ekranda göründüyse true. Simge ve bildirim sonra gelir:
/// Gezgin yanıt vermiyorsa teyit gecikmesin.
unsafe fn show(hwnd: HWND, serial: u64) -> bool {
    let Some(v) = pchost::viewer().filter(|v| v.serial == serial) else { return false };
    if !place_pill(&v) {
        return false;
    }
    SetTimer(hwnd, TIMER_FADE, FADE_MS, None);
    SetTimer(hwnd, TIMER_KEEP, KEEP_MS, None);
    let _ = PostMessageW(hwnd, WM_APP_NOTICE, WPARAM(OPENED), LPARAM(0));
    true
}

unsafe fn opened(hwnd: HWND) {
    let Some(v) = pchost::viewer() else { return };
    add_icon(hwnd);
    crate::tray::notify(
        "Ayna",
        &tf("{} bağlandı. Saat yanındaki simgeden kesebilirsiniz.", "{} connected. You can disconnect it from the icon next to the clock.", &[&v.name]),
    );
}

unsafe fn hide(hwnd: HWND) {
    let _ = KillTimer(hwnd, TIMER_FADE);
    let _ = KillTimer(hwnd, TIMER_KEEP);
    let Some((pill, card)) = with(|s| {
        s.pill = None;
        s.icon_on = false;
        s.icon_logged = false;
        (s.pill_window, s.card.as_ref().map(|c| c.hwnd))
    }) else {
        return;
    };
    if let Some(p) = pill {
        let _ = ShowWindow(p, SW_HIDE);
    }
    if let Some(c) = card {
        let _ = DestroyWindow(c);
    }
    let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
}

unsafe fn keep(hwnd: HWND) {
    let Some(v) = pchost::viewer() else {
        hide(hwnd);
        return;
    };
    let pill = with(|s| s.pill_window.zip(s.pill.as_ref().map(|p| p.place))).flatten();
    match pill.filter(|(p, r)| visible_at(*p, util::width(r), util::height(r))) {
        // Başka "hep önde" pencereler üste çıkabilir: hap arada bir yeniden öne alınır.
        Some((p, _)) => {
            let _ = SetWindowPos(p, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        None if !place_pill(&v) && !locked() => {
            util::log("PC paylaşımı: gösterge artık gösterilemiyor; oturum kapatıldı.");
            pchost::stop_viewer(v.serial);
            return;
        }
        None => {}
    }
    if with(|s| s.icon_on) == Some(false) {
        add_icon(hwnd);
    }
    if with(|s| s.watching) == Some(false) {
        watch_session(hwnd);
    }
    // Karttaki süre.
    if let Some(c) = with(|s| s.card.as_ref().map(|c| c.hwnd)).flatten() {
        hub::invalidate(c);
    }
}

// ---------------------------------------------------------------------------------------------
// Gösterge (hap)

unsafe extern "system" fn plain_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe fn pill_window() -> Option<HWND> {
    if let Some(h) = with(|s| s.pill_window).flatten().filter(|h| IsWindow(*h).as_bool()) {
        return Some(h);
    }
    // Katmanlı + saydam: tıklama her zaman arkadaki pencereye geçer.
    let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    let hwnd = window(PILL_CLASS, Some(plain_proc), ex, WNDCLASS_STYLES::default())?;
    // Yalnız bu bilgisayardaki kişi için: karşı tarafın görüntüsünde yer kaplamasın.
    if let Err(e) = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) {
        util::log(&format!("PC paylaşımı: gösterge karşı tarafın görüntüsünde de görünecek ({e})."));
    }
    with(|s| s.pill_window = Some(hwnd));
    Some(hwnd)
}

/// Pencere görünür ve istenen boyutta mı (katman çizimi başarısızsa 1×1 kalır).
unsafe fn visible_at(hwnd: HWND, w: i32, h: i32) -> bool {
    let mut r = RECT::default();
    w > 1 && IsWindowVisible(hwnd).as_bool() && GetWindowRect(hwnd, &mut r).is_ok() && (util::width(&r), util::height(&r)) == (w, h)
}

unsafe fn monitor_area(monitor: HMONITOR) -> (RECT, f32) {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let work = if GetMonitorInfoW(monitor, &mut info).as_bool() { info.rcWork } else { RECT { left: 0, top: 0, right: 1280, bottom: 720 } };
    let (mut x, mut y) = (96, 96);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    (work, x.max(48) as f32 / 96.0)
}

/// Yakalanan monitörün çalışma alanı ve ölçeği (henüz bilinmiyorsa birincil monitör).
unsafe fn captured_area() -> (RECT, f32) {
    let known = *MONITOR.lock().unwrap_or_else(|e| e.into_inner());
    monitor_area(match known {
        Some(r) => MonitorFromRect(&r, MONITOR_DEFAULTTOPRIMARY),
        None => MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
    })
}

/// Üst ortada.
fn pill_place(work: &RECT, w: i32, h: i32, s: f32) -> RECT {
    let x = ((work.left + work.right - w) / 2).max(work.left);
    let y = work.top + (4.0 * s).round() as i32;
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// Uzun ad kısaltılır: "görüyor" sözü hep sığsın.
fn short(name: &str) -> String {
    if name.chars().count() <= 28 {
        return name.to_string();
    }
    format!("{}…", name.chars().take(27).collect::<String>().trim_end())
}

fn pill_text(v: &Viewer) -> String {
    tf("{} görüyor", "{} is viewing", &[&short(&v.name)])
}

unsafe fn place_pill(v: &Viewer) -> bool {
    let Some(hwnd) = pill_window() else { return false };
    let (work, scale) = captured_area();
    let (w, h, pixels) = render_pill(&pill_text(v), scale);
    let place = pill_place(&work, w, h, scale);
    present(hwnd, place.left, place.top, w, h, &pixels);
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    with(|s| s.pill = Some(Pill { place, scale, pixels, alpha: 1.0 }));
    visible_at(hwnd, w, h)
}

/// Gösterge açıksa yeni yerine ve ölçeğine alınır.
unsafe fn replace_pill() {
    if with(|s| s.pill.is_some()) == Some(true) {
        if let Some(v) = pchost::viewer() {
            place_pill(&v);
        }
    }
}

/// Bir adım saydamlaşma ya da belirme; değişmediyse `None`.
fn fade_step(alpha: f32, near: bool) -> Option<f32> {
    let target = if near { DIM } else { 1.0 };
    let next = if alpha < target { (alpha + STEP).min(target) } else { (alpha - STEP).max(target) };
    (next != alpha).then_some(next)
}

unsafe fn fade() {
    let mut pt = POINT::default();
    let cursor = GetCursorPos(&mut pt).is_ok();
    let drawn = with(|s| {
        let hwnd = s.pill_window?;
        let p = s.pill.as_mut()?;
        let m = (22.0 * p.scale) as i32;
        let around = RECT { left: p.place.left - m, top: p.place.top - m, right: p.place.right + m, bottom: p.place.bottom + m };
        p.alpha = fade_step(p.alpha, cursor && util::contains(&around, pt.x, pt.y))?;
        Some((hwnd, p.place, scaled(&p.pixels, p.alpha)))
    })
    .flatten();
    if let Some((hwnd, r, pixels)) = drawn {
        present(hwnd, r.left, r.top, util::width(&r), util::height(&r), &pixels);
    }
}

/// Önceden çarpılmış pikseller `a` ile soldurulur.
fn scaled(pixels: &[u32], a: f32) -> Vec<u32> {
    let k = (a.clamp(0.0, 1.0) * 256.0) as u32;
    pixels.iter().map(|p| ((((p & 0x00FF_00FF) * k) >> 8) & 0x00FF_00FF) | ((((p >> 8) & 0x00FF_00FF) * k) & 0xFF00_FF00)).collect()
}

/// Üst satırı önde 32 bit tuval.
unsafe fn dib(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u32)> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0).ok()?;
    (!bits.is_null()).then_some((bmp, bits as *mut u32))
}

unsafe fn render_pill(text: &str, s: f32) -> (i32, i32, Vec<u32>) {
    let mem = CreateCompatibleDC(HDC::default());
    let font = CreateFontW(
        -(12.0 * s).round() as i32,
        0,
        0,
        0,
        FW_SEMIBOLD.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        ANTIALIASED_QUALITY.0 as u32,
        0,
        w!("Segoe UI"),
    );
    let old_font = SelectObject(mem, font);
    let mut line: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    let _ = GetTextExtentPoint32W(mem, &line, &mut size);
    let (pad, dot, gap) = (10.0 * s, 8.0 * s, 6.0 * s);
    let left = (pad + dot + gap).round() as i32;
    let (w, h) = (left + size.cx + pad.round() as i32, (22.0 * s).round() as i32);
    let mut canvas = Canvas::new(w as usize, h as usize);
    let (wf, hf) = (w as f32, h as f32);
    card_bg_alpha(&mut canvas, [0.0, 0.0, wf, hf], [0.08, 0.08, 0.1], hf / 2.0, 0.86);
    // İnce açık çizgi: koyu bir pencerenin üstünde de seçilsin.
    canvas.draw_in([0.0, 0.0, wf, hf], [1.0; 3], 0.2, |x, y| {
        stroke(taskbar::round_rect_sdf(x, y, wf / 2.0, hf / 2.0, wf / 2.0 - 0.5, hf / 2.0 - 0.5, hf / 2.0 - 0.5), 1.0)
    });
    let (cx, cy, r) = (pad + dot / 2.0, hf / 2.0, dot / 2.0);
    canvas.draw_in([cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0], hex(0xFF453A), 1.0, |x, y| fill((x - cx).hypot(y - cy) - r));
    let mut pixels = canvas.to_premultiplied_bgra();
    if let Some((bmp, bits)) = dib(mem, w, h) {
        let old = SelectObject(mem, bmp);
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, COLORREF(0x00FF_FFFF));
        let mut r = RECT { left, top: 0, right: w, bottom: h };
        // Boş metnin geçersiz adresi DrawTextW'yi çökertir.
        if !line.is_empty() {
            DrawTextW(mem, &mut line, &mut r, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        }
        let _ = GdiFlush();
        // GDI alfayı korumaz: beyaz metin örtü olarak karıştırılır.
        for (dst, m) in pixels.iter_mut().zip(std::slice::from_raw_parts(bits, (w * h) as usize)) {
            let cov = (m & 0xFF) as f32 / 255.0;
            if cov > 0.0 {
                let blend = |shift: u32| {
                    let d = ((*dst >> shift) & 0xFF) as f32;
                    ((255.0 * cov + d * (1.0 - cov)).round() as u32).min(255) << shift
                };
                *dst = blend(0) | blend(8) | blend(16) | blend(24);
            }
        }
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
    }
    SelectObject(mem, old_font);
    let _ = DeleteObject(font);
    let _ = DeleteDC(mem);
    (w, h, pixels)
}

// ---------------------------------------------------------------------------------------------
// Bildirim alanı simgesi

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: ICON_ID, ..Default::default() }
}

/// Oturum açıksa simgeyi ekler (varsa yeniler). Olmazsa bir kez günlüğe yazılır; `keep` yeniden dener.
unsafe fn add_icon(hwnd: HWND) {
    let Some(v) = pchost::viewer() else { return };
    let icon = match with(|s| s.icon) {
        Some(0) => {
            let size = GetSystemMetrics(SM_CXSMICON).max(16);
            let made = live_icon(size).unwrap_or_else(|| taskbar::app_icon(size)).0 as isize;
            with(|s| s.icon = made);
            made
        }
        Some(i) => i,
        None => return,
    };
    let mut d = icon_data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = WM_APP_ICON;
    d.hIcon = HICON(icon as _);
    let tip: Vec<u16> = format!("Ayna · {}", pill_text(&v)).encode_utf16().take(d.szTip.len() - 1).collect();
    d.szTip[..tip.len()].copy_from_slice(&tip);
    // Ekleme başarısızsa simge zaten duruyor olabilir.
    let on = Shell_NotifyIconW(NIM_ADD, &d).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &d).as_bool();
    if on {
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
    // Gezgin beklenirken oturum bitmiş olabilir: simge geride kalmasın.
    if pchost::viewer().is_none() {
        hide(hwnd);
        return;
    }
    let log = with(|s| {
        s.icon_on = on;
        !on && !std::mem::replace(&mut s.icon_logged, true)
    });
    if log == Some(true) {
        util::log("PC paylaşımı: saat yanındaki simge eklenemedi; gösterge açık, yeniden denenecek.");
    }
}

/// Uygulama logosu, köşesinde kırmızı "yayında" noktası.
unsafe fn live_icon(size: i32) -> Option<HICON> {
    let mem = CreateCompatibleDC(HDC::default());
    let icon = dib(mem, size, size).and_then(|(bmp, bits)| {
        let old = SelectObject(mem, bmp);
        let drawn = DrawIconEx(mem, 0, 0, taskbar::app_icon(size), size, size, 0, HBRUSH::default(), DI_NORMAL);
        let _ = GdiFlush();
        SelectObject(mem, old);
        let made = drawn.ok().and_then(|()| {
            add_dot(std::slice::from_raw_parts_mut(bits, (size * size) as usize), size as usize);
            // Maske: tek bitlik satırlar 16 bite hizalı; saydamlığı alfa verir.
            let zeros = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
            let mask = CreateBitmap(size, size, 1, 1, Some(zeros.as_ptr() as _));
            let info = ICONINFO { fIcon: TRUE, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: bmp };
            let icon = CreateIconIndirect(&info).ok();
            let _ = DeleteObject(mask);
            icon
        });
        let _ = DeleteObject(bmp);
        made
    });
    let _ = DeleteDC(mem);
    icon
}

/// Önceden çarpılmış simge piksellerine sağ altta nokta ekler; sonuç, simgelerin beklediği gibi çarpılmamış.
fn add_dot(px: &mut [u32], n: usize) {
    let s = n as f32;
    let (c, r) = (s * 0.74, s * 0.25);
    let red = [58.0f32, 69.0, 255.0, 255.0];
    for (i, p) in px.iter_mut().enumerate() {
        let d = ((i % n) as f32 + 0.5 - c).hypot((i / n) as f32 + 0.5 - c);
        // Noktanın çevresinde saydam halka: logodan ayrılsın.
        let (keep, dot) = (1.0 - fill(d - r - s * 0.06), fill(d - r));
        let pre: [f32; 4] = std::array::from_fn(|k| ((*p >> (8 * k)) & 0xFF) as f32 * keep * (1.0 - dot) + red[k] * dot);
        let a = pre[3] / 255.0;
        let straight = |v: f32| if a > 0.0 { (v / a).round().clamp(0.0, 255.0) as u32 } else { 0 };
        *p = straight(pre[0]) | straight(pre[1]) << 8 | straight(pre[2]) << 16 | (pre[3].round() as u32) << 24;
    }
}

/// "<cihaz> bu bilgisayarı görüyor · 12 dk".
fn status(v: &Viewer) -> String {
    let minutes = (v.since.elapsed().as_secs() / 60).max(1);
    tf("{} bu bilgisayarı görüyor · {} dk", "{} is viewing this computer · {} min", &[&short(&v.name), &minutes])
}

unsafe fn open_menu(hwnd: HWND) {
    let Some(v) = pchost::viewer() else { return };
    let mut items = vec![Item::Do { label: status(&v), id: 100, checked: false, enabled: false }, Item::Line];
    items.extend(ACTS.iter().enumerate().map(|(i, a)| item(a.label(), i + 1)));
    if let Some(a) = menu::popup(hwnd, &items).and_then(|id| ACTS.get(id - 1)) {
        a.run(&v);
    }
}

// ---------------------------------------------------------------------------------------------
// Kart

const CARD_W: f32 = 300.0;
const CARD_H: f32 = 198.0;

fn card_button(a: Act, s: f32) -> [f32; 4] {
    let i = ACTS.iter().position(|x| *x == a).unwrap_or(0) as f32;
    let y = 62.0 + i * 42.0;
    [16.0 * s, y * s, (CARD_W - 16.0) * s, (y + 34.0) * s]
}

fn card_hit(s: f32, (x, y): (i32, i32)) -> Option<Act> {
    ACTS.into_iter().find(|a| hit(&card_button(*a, s), x, y))
}

/// Tıklanan yerin yanında, çalışma alanının içinde.
fn card_place(work: &RECT, (x, y): (i32, i32), w: i32, h: i32, m: i32) -> (i32, i32) {
    let inside = |v: i32, lo: i32, hi: i32| v.min(hi).max(lo);
    (inside(x - w / 2, work.left + m, work.right - w - m), inside(y - h - m, work.top + m, work.bottom - h - m))
}

unsafe fn open_card(at: (i32, i32)) {
    let Some(viewer) = pchost::viewer() else { return };
    // Açıkken simgeye basılınca kart odağı kaybedip kapanır; aynı tık onu yeniden açmasın.
    let skip = with(|s| s.card.is_some() || s.card_closed.is_some_and(|t| t.elapsed() < REOPEN)).unwrap_or(true);
    if skip {
        return;
    }
    let Some(hwnd) = window(CARD_CLASS, Some(card_proc), WS_EX_TOPMOST | WS_EX_TOOLWINDOW, CS_DROPSHADOW) else { return };
    let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
    let (work, scale) = monitor_area(MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTONEAREST));
    let (w, h) = ((CARD_W * scale).round() as i32, (CARD_H * scale).round() as i32);
    let (x, y) = card_place(&work, at, w, h, (8.0 * scale) as i32);
    let card = Card { hwnd, viewer, fonts: Fonts::new(scale), scale, light: util::light_apps(), hover: None, pressed: None, tracking: false };
    with(|s| s.card = Some(card));
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
    let _ = SetForegroundWindow(hwnd);
}

fn with_card<R>(hwnd: HWND, f: impl FnOnce(&mut Card) -> R) -> Option<R> {
    with(|s| s.card.as_mut().filter(|c| c.hwnd == hwnd).map(f)).flatten()
}

unsafe extern "system" fn card_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_card(hwnd);
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let (changed, track) = with_card(hwnd, |c| {
                let now = card_hit(c.scale, point(lp));
                (std::mem::replace(&mut c.hover, now) != now, !std::mem::replace(&mut c.tracking, true))
            })
            .unwrap_or_default();
            if track {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
            }
            if changed {
                hub::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_card(hwnd, |c| {
                c.hover = None;
                c.tracking = false;
            });
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            with_card(hwnd, |c| c.pressed = card_hit(c.scale, point(lp)));
            SetCapture(hwnd);
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let chosen = with_card(hwnd, |c| {
                let on = card_hit(c.scale, point(lp));
                c.pressed.take().filter(|p| on == Some(*p)).map(|p| (p, c.viewer.clone()))
            })
            .flatten();
            let _ = ReleaseCapture();
            hub::invalidate(hwnd);
            if let Some((act, viewer)) = chosen {
                let _ = DestroyWindow(hwnd);
                act.run(&viewer);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == 0x1B => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        // Odak başka pencereye geçti: kart kapanır (etkinleşme sürerken yok edilmesin diye ileti ile).
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let gone = with(|s| {
                s.card_closed = Some(Instant::now());
                s.card.take_if(|c| c.hwnd == hwnd)
            })
            .flatten();
            if let Some(c) = gone {
                c.fonts.delete();
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn paint_card(hwnd: HWND) {
    with_card(hwnd, |card| {
        let s = card.scale;
        let p = palette(card.light);
        let (w, h) = ((CARD_W * s).round() as i32, (CARD_H * s).round() as i32);
        let mut c = Canvas::new(w as usize, h as usize);
        c.fill_background(p.card, 1.0);
        for a in ACTS {
            let shade = if card.pressed == Some(a) { 0.75 } else if card.hover == Some(a) { 0.88 } else { 1.0 };
            card_bg_alpha(&mut c, card_button(a, s), if a == Act::Disconnect { p.danger } else { p.field }, 9.0 * s, shade);
        }
        let line = status(&card.viewer);
        hub::blit(hwnd, w, h, &c, |mem| {
            let old = SelectObject(mem, card.fonts.body);
            SetTextColor(mem, colorref(p.text));
            let mut r = to_rect(&[16.0 * s, 14.0 * s, (CARD_W - 16.0) * s, 56.0 * s]);
            let mut text: Vec<u16> = line.encode_utf16().collect();
            DrawTextW(mem, &mut text, &mut r, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(mem, old);
            for a in ACTS {
                let color = if a == Act::Disconnect { [1.0; 3] } else { p.text };
                hub::text(mem, card.fonts.body, color, a.label(), card_button(a, s), DT_CENTER | DT_END_ELLIPSIS);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_follows_session_events() {
        assert!(session_locked(false, WTS_SESSION_LOCK));
        assert!(!session_locked(true, WTS_SESSION_UNLOCK));
        assert!(!session_locked(true, WTS_SESSION_LOGON));
        // Konsol/uzak bağlantı değişimi kilidi değiştirmez (kilit iletisi ayrı gelir).
        for other in [WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT] {
            assert!(session_locked(true, other) && !session_locked(false, other));
        }
    }

    #[test]
    fn pill_dims_but_never_disappears() {
        let mut a = 1.0;
        while let Some(next) = fade_step(a, true) {
            assert!(next < a && next >= DIM);
            a = next;
        }
        assert_eq!(a, DIM);
        while let Some(next) = fade_step(a, false) {
            assert!(next > a);
            a = next;
        }
        assert_eq!(a, 1.0);
        assert_eq!(scaled(&[0xFF80_4020, 0], 1.0), [0xFF80_4020, 0]);
        assert_eq!(scaled(&[0xFF80_4020], 0.5), [0x7F40_2010]);
    }

    #[test]
    fn pill_sits_on_the_captured_monitor() {
        // Birincilin solundaki monitör.
        let work = RECT { left: -1920, top: 40, right: 0, bottom: 1040 };
        let r = pill_place(&work, 200, 22, 1.0);
        assert_eq!((r.left, r.top, r.right, r.bottom), (-1060, 44, -860, 66));
        // Uzun ad hapı taşırmaz, "görüyor" sözü kalır.
        assert_eq!(short(&"x".repeat(28)), "x".repeat(28));
        assert_eq!(short(&"x".repeat(64)).chars().count(), 28);
    }

    #[test]
    fn card_stays_on_screen() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        assert_eq!(card_place(&work, (1800, 1060), 300, 200, 8), (1612, 832));
        assert_eq!(card_place(&work, (0, 0), 300, 200, 8), (8, 8));
        for a in ACTS {
            let b = card_button(a, 1.5);
            assert_eq!(card_hit(1.5, (b[0] as i32 + 2, b[1] as i32 + 2)), Some(a));
            assert!(b[3] <= CARD_H * 1.5);
        }
        assert_eq!(card_hit(1.0, (5, 5)), None);
    }

    #[test]
    fn live_icon_keeps_the_logo_and_adds_a_dot() {
        let n = 32;
        let mut px = vec![0xFF00_FF00u32; n * n];
        add_dot(&mut px, n);
        assert_eq!(px[0], 0xFF00_FF00, "logo yerinde");
        assert_eq!(px[23 * n + 23], 0xFFFF_453A, "nokta kırmızı");
        // Nokta ile logo arasında saydam halka.
        assert!(px.iter().any(|p| p >> 24 < 0x40));
    }

    /// Hap bellekte çizilir; ekranda bir şey gösterilmez. `AYNA_ONIZLEME=<klasör>` verilirse ham BGRA yazılır.
    #[test]
    fn pill_is_drawn() {
        for (i, s) in [1.0f32, 1.5].into_iter().enumerate() {
            let (w, h, px) = unsafe { render_pill("OFİS-PC görüyor", s) };
            assert!(w > 60 && h == (22.0 * s) as i32 && px.len() == (w * h) as usize);
            assert!(px.iter().any(|p| p & 0xFF > 0xE0 && p >> 24 > 0xE0), "metin yok");
            if let Ok(dir) = std::env::var("AYNA_ONIZLEME") {
                let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
                std::fs::write(std::path::Path::new(&dir).join(format!("hap_{i}_{w}x{h}.raw")), bytes).unwrap();
            }
        }
    }

    /// Elle: gizli katman penceresinde çizim boyutu verir ve yakalamadan hariç tutma kabul edilir. Pencere
    /// GÖSTERİLMEZ.
    #[test]
    #[ignore]
    fn pill_window_is_excluded_from_capture() {
        unsafe {
            let hwnd = pill_window().unwrap();
            let (w, h, px) = render_pill("TEST görüyor", 1.0);
            present(hwnd, 0, 0, w, h, &px);
            let mut r = RECT::default();
            GetWindowRect(hwnd, &mut r).unwrap();
            assert_eq!((util::width(&r), util::height(&r)), (w, h));
            let mut affinity = 0u32;
            GetWindowDisplayAffinity(hwnd, &mut affinity).unwrap();
            assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);
            assert!(!visible_at(hwnd, w, h), "gösterilmeyen pencere görünür sayılmaz");
            assert!(live_icon(16).is_some() && live_icon(32).is_some());
            let _ = DestroyWindow(hwnd);
        }
    }
}
