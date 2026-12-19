//! Tuşla geçiş: fare Mac penceresinin üstüne gelse de Mac'e bir şey gitmez; atanan tuşa bir kez basınca
//! denetim Mac'e geçer, aynı tuş 5 sn basılı tutulunca (`Feature::HoldBack` kapalıysa bir basışla) Windows'a döner.
//!
//! * Windows tarafı: Mac pencerelerinin fare ve klavye iletileri `filter`'da durur. Dosya bırakma (OLE)
//!   bu iletilerden geçmez, aynen çalışır.
//! * Mac tarafı: imleç Mac penceresinden çıkamaz, Windows'un kendi kısayolları (Win, Alt+Tab…) Mac'e gider.
//!   Durum 50 ms'de bir yeniden kurulur (`guard`): odağı başka bir uygulama alsa da geri gelir.
//!
//! Tuşu düşük düzey bir klavye kancası görür; kanca kendi iş parçacığındadır (arayüz takılsa da Windows'un
//! klavyesi beklemez) ve yalnız gerekirken kuruludur. Arayüz 2 sn yanıt vermezse kanca hiçbir şeyi tutmaz.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, ReleaseCapture, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC_EX, MAPVK_VSC_TO_VK_EX, VIRTUAL_KEY,
};
use windows::Win32::UI::Input::{RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::features::Feature;
use crate::i18n::{t, tf};
use crate::{actions, appview, countdown, keyswitch, macscreens, macview, util};

/// Kancadan Mac penceresine: wParam olay (`EV_*`), lParam tarama kodu ve basış (bit 16).
pub const WM_APP_CONTROL: u32 = WM_APP + 60;
/// Mac penceresindeki zamanlayıcılar: denetim ve bilgi şeridinin kalkması.
pub const TIMER: usize = 2;
pub const TIMER_NOTE: usize = 3;

const EV_PRESS: usize = 1;
const EV_TAP: usize = 2;
const EV_RELEASE: usize = 3;
const EV_FORWARD: usize = 4;
const EV_SHOT: usize = 5;

const HOLD: Duration = Duration::from_secs(5);
/// Sayaç bu kadar basılı tutulunca görünür (kısa basışta çıkmaz).
const COUNT_AFTER: Duration = Duration::from_millis(600);
const TAP: Duration = Duration::from_millis(400);
/// Dönerken daha uzun basış da sayılır (yanlışlıkla olmaz); bundan uzunu oyunda tutulan tuştur.
const TAP_BACK: Duration = Duration::from_millis(1000);
/// Windows geciken bir kancayı haber vermeden kaldırabilir: Windows tarafındayken arada yeniden kurulur.
const REHOOK: Duration = Duration::from_secs(60);
/// Başka bir uygulama 10 sn içinde bu kadar öne geçerse uğraşılmaz.
const RETAKES: u32 = 20;
const KEY_SETTING: PCWSTR = w!("GecisTusu");
const VK_RCTRL: u32 = 0xA3;
const VK_RSHIFT: u32 = 0xA1;
const VK_PRINT: u32 = 0x2C;
/// Hiçbir işi olmayan tuş (`take_front`).
const VK_NOTHING: u32 = 0xE8;
/// Mac tarafındayken Mac penceresinin çerçevesi (COLORREF).
const BORDER: u32 = 0x00FF_840A;
const BORDER_DEFAULT: u32 = 0xFFFF_FFFF;

static ON: AtomicBool = AtomicBool::new(false);
static MAC: AtomicBool = AtomicBool::new(false);
static KEY: AtomicU32 = AtomicU32::new(VK_RCTRL);
/// Tuş atanırken kanca hiçbir şey yapmaz.
static PAUSED: AtomicBool = AtomicBool::new(false);
/// Güvenli masaüstünde (Ctrl+Alt+Del) bırakılan tuşları kanca görmez: baştan başlar.
static RESET: AtomicBool = AtomicBool::new(false);
static MAIN: AtomicIsize = AtomicIsize::new(0);
/// Mac tarafında arayüzün son yaşam belirtisi (`GetTickCount`).
static BEAT: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------------------------------------
// Klavye kuralları (kanca iş parçacığı)

#[derive(Clone, Copy)]
struct Now {
    key: u32,
    on: bool,
    mac: bool,
    /// Öndeki pencere başka bir uygulamanın.
    foreign: bool,
    alt: bool,
    ctrl: bool,
}

/// Basılı atanan tuş ve Windows'a iletilmeyen basışlar (bırakılışları da iletilmez).
#[derive(Default)]
struct Keys {
    held: bool,
    alone: bool,
    swallowed: Vec<u32>,
}

impl Keys {
    /// (Windows'tan gizlensin mi, arayüze giden olay)
    fn step(&mut self, vk: u32, down: bool, now: Now) -> (bool, Option<usize>) {
        if !down {
            let ours = self.swallowed.contains(&vk);
            self.swallowed.retain(|&k| k != vk);
            if vk == now.key {
                let held = std::mem::take(&mut self.held);
                return (ours, held.then_some(if self.alone { EV_TAP } else { EV_RELEASE }));
            }
            return (ours, (ours && now.mac && vk != VK_PRINT).then_some(EV_FORWARD));
        }
        let repeat = self.swallowed.contains(&vk);
        if vk == now.key {
            // Değiştirici tuş (Sağ Ctrl) kendi işini de görür; öbür tuşlar yalnız geçiş içindir.
            let swallow = repeat || (now.on && !modifier(vk));
            if swallow && !repeat {
                self.swallowed.push(vk);
            }
            if std::mem::replace(&mut self.held, true) {
                return (swallow, None);
            }
            self.alone = true;
            return (swallow, Some(EV_PRESS));
        }
        self.alone = false;
        if !now.mac {
            return (repeat, None);
        }
        // Print Screen Windows'un ekran alıntısını açardı: Mac'in ekran görüntüsü alınır.
        let shot = vk == VK_PRINT;
        let escapes = matches!(vk, 0x5B | 0x5C) || (vk == 0x09 && now.alt) || (vk == 0x1B && (now.alt || now.ctrl));
        // Ses ve medya tuşları hep Windows'undur.
        let media = (0xA6..=0xB7).contains(&vk);
        if shot || escapes || repeat || (now.foreign && !media) {
            if !repeat {
                self.swallowed.push(vk);
            }
            return (true, if shot { (!repeat).then_some(EV_SHOT) } else { Some(EV_FORWARD) });
        }
        (false, None)
    }
}

fn modifier(vk: u32) -> bool {
    matches!(vk, VK_RCTRL | VK_RSHIFT)
}

thread_local! {
    static KEYS: RefCell<Keys> = RefCell::new(Keys::default());
    /// Atanan tuşun son olayı.
    static LAST: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
    if k.vkCode == VK_NOTHING {
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    let vk = k.vkCode;
    let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    let mut mac = MAC.load(SeqCst);
    if mac && GetTickCount().wrapping_sub(BEAT.load(SeqCst)) > 2000 {
        // Arayüz takıldı: klavye ve fare Windows'a bırakılır. Kendine gelince `guard` yeniden kurar.
        mac = false;
        let _ = ClipCursor(None);
    }
    let now = Now {
        key: KEY.load(SeqCst),
        on: ON.load(SeqCst),
        mac,
        foreign: mac && !ours(GetForegroundWindow()),
        alt: k.flags.0 & LLKHF_ALTDOWN.0 != 0,
        ctrl: GetAsyncKeyState(0x11) < 0,
    };
    let paused = PAUSED.load(SeqCst);
    let (swallow, event) = KEYS.with(|keys| {
        let keys = &mut *keys.borrow_mut();
        if RESET.swap(false, SeqCst) || paused {
            *keys = Keys::default();
        }
        if paused {
            return (false, None);
        }
        if vk == now.key {
            // Bırakılışı görülmemiş (başka masaüstünde bırakıldı): basılı tuş en geç 1 sn'de yinelenir,
            // bundan uzun aradan sonraki basış yenidir.
            let gap = k.time.wrapping_sub(LAST.with(|l| l.replace(k.time)));
            if down && (gap > 1500 || (modifier(vk) && GetAsyncKeyState(vk as i32) >= 0)) {
                keys.held = false;
                keys.swallowed.retain(|&s| s != vk);
            }
        }
        keys.step(vk, down, now)
    });
    if let Some(event) = event {
        let mut scan = k.scanCode & 0xFF;
        if scan == 0 {
            scan = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX);
        } else if k.flags.0 & LLKHF_EXTENDED.0 != 0 {
            scan |= 0xE000;
        }
        let data = (scan & 0xFFFF) | (u32::from(down) << 16);
        let _ = PostMessageW(HWND(MAIN.load(SeqCst) as _), WM_APP_CONTROL, WPARAM(event), LPARAM(data as isize));
    }
    if swallow {
        return LRESULT(1);
    }
    CallNextHookEx(HHOOK::default(), code, wp, lp)
}

/// Kancayı kendi iş parçacığında kurar; iş parçacığının numarasını verir.
fn start_hook() -> Option<u32> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut msg = MSG::default();
        // Kuyruk şimdi oluşsun: WM_QUIT hemen gelebilir.
        let _ = PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_NOREMOVE);
        let module: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0);
        let _ = tx.send(hook.is_ok().then(|| GetCurrentThreadId()));
        let Ok(hook) = hook else { return };
        while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {}
        let _ = UnhookWindowsHookEx(hook);
    });
    rx.recv().ok().flatten()
}

// ---------------------------------------------------------------------------------------------
// Durum (arayüz iş parçacığı)

#[derive(Default)]
struct Ui {
    hook: Option<u32>,
    hooked: Option<Instant>,
    hook_failed: Option<Instant>,
    /// Atanan tuşun basıldığı an; bu basış işini gördüyse `fired`.
    held: Option<Instant>,
    fired: bool,
    /// Basış kancadan değil yoklamadan geldi (kanca düşmüş).
    polled: bool,
    /// Tuş basılı görünüyor ama kancadan haber yok: kaç yoklamadır.
    unseen: u32,
    /// Tuş basılıyken fareye de basıldı (kısayol gibi kullanılıyor).
    clicked: bool,
    counting: bool,
    /// Geçerken imlecin Windows'taki yeri ve öndeki pencere: dönünce geri gelir.
    back: Option<(i32, i32)>,
    front: isize,
    /// Denetimin bulunduğu Mac penceresi ve imlecin orada bırakıldığı yer.
    current: isize,
    spot: Option<(isize, i32, i32)>,
    retakes: u32,
    retaken: Option<Instant>,
    raw: bool,
    /// Çerçevesi renklenen pencereler.
    framed: Vec<isize>,
    /// Öndeki pencere yok (güvenli masaüstü ya da bir geçiş anı).
    blank: Option<Instant>,
    /// Windows tarafında imlecin Mac penceresinde en son görüldüğü an.
    over: Option<Instant>,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

/// İçinde pencere çağrısı yapılmaz (ileti pompalayabilir).
fn ui<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
    UI.with(|u| f(&mut u.borrow_mut()))
}

/// Oyun fareyi kilitleyince gösterilen ipucu.
pub fn lock_hint() -> String {
    let key = key_name(key());
    if Feature::HoldBack.on() {
        tf("Oyun fareyi kilitledi. Bırakmak için {} tuşunu 5 sn basılı tutun.", "The game captured the mouse. Hold {} for 5 s to release it.", &[&key])
    } else {
        tf("Oyun fareyi kilitledi. Bırakmak için {} tuşuna basın.", "The game captured the mouse. Press {} to release it.", &[&key])
    }
}

pub fn start(main: HWND) {
    MAIN.store(main.0 as isize, SeqCst);
    KEY.store(util::read_setting(KEY_SETTING).filter(|&k| assignable(k)).unwrap_or(VK_RCTRL), SeqCst);
    ON.store(Feature::KeySwitch.on(), SeqCst);
}

/// Özellikler'deki anahtar.
pub fn set_on(on: bool) {
    if !on {
        leave(false);
    }
    ON.store(on, SeqCst);
    if on {
        // Fare şu an Mac penceresinde bir şey tutuyorsa basılı kalmasın.
        macview::release_lock();
        release_all();
        macview::say(&tf("Mac penceresi açıkken {} tuşuna basınca Mac'e geçilir.", "With the Mac window open, press {} to go to the Mac.", &[&key_name(key())]));
    }
    sync();
}

/// Ayar açık ve denetim Windows'ta: Mac'e fare ve klavye gitmez.
pub fn windows_side() -> bool {
    ON.load(SeqCst) && !MAC.load(SeqCst)
}

pub fn key() -> u32 {
    KEY.load(SeqCst)
}

/// Tuş atanırken kanca durur.
pub fn pause(on: bool) {
    PAUSED.store(on, SeqCst);
    if on {
        ui(|u| u.held = None);
    }
}

/// Yazarken gerekmeyen tuşlar: F1–F24, Sağ Ctrl, Sağ Shift, Caps Lock, Pause, Scroll Lock, Insert, Menü.
pub fn assignable(vk: u32) -> bool {
    matches!(vk, 0x70..=0x87 | VK_RCTRL | VK_RSHIFT | 0x14 | 0x13 | 0x91 | 0x2D | 0x5D)
}

pub fn set_key(vk: u32) -> bool {
    if !assignable(vk) || keyswitch::taken(vk) {
        return false;
    }
    util::write_setting(KEY_SETTING, vk);
    KEY.store(vk, SeqCst);
    true
}

/// WM_KEYDOWN'daki tuş; sağ/sol Ctrl ve Shift ayrılmış.
pub fn resolve(vk: u32, lp: LPARAM) -> u32 {
    let scan = ((lp.0 >> 16) & 0xFF) as u32;
    let extended = (lp.0 >> 24) & 1 == 1;
    match vk {
        0x11 => 0xA2 + u32::from(extended),
        0x12 => 0xA4 + u32::from(extended),
        0x10 => unsafe { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX) },
        _ => vk,
    }
}

pub fn key_name(vk: u32) -> String {
    match vk {
        VK_RCTRL => t("Sağ Ctrl", "Right Ctrl").into(),
        VK_RSHIFT => t("Sağ Shift", "Right Shift").into(),
        0x14 => "Caps Lock".into(),
        0x13 => "Pause".into(),
        0x91 => "Scroll Lock".into(),
        0x2D => "Insert".into(),
        0x5D => t("Menü", "Menu").into(),
        _ => format!("F{}", vk.saturating_sub(0x6F)),
    }
}

fn all_windows() -> Vec<HWND> {
    let mut all = vec![macview::main_hwnd()];
    all.extend(macscreens::windows());
    all.extend(appview::window());
    all
}

/// Açık Mac pencereleri; ilki ana pencere (açıksa).
fn windows() -> Vec<HWND> {
    let mut all = all_windows();
    all.retain(|h| unsafe { !h.is_invalid() && IsWindowVisible(*h).as_bool() && !IsIconic(*h).as_bool() });
    all
}

fn ours(hwnd: HWND) -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

/// Pencerenin görünen dikdörtgeni (gölge ve görünmez kenarlar olmadan).
fn frame(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let size = std::mem::size_of::<RECT>() as u32;
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, size).is_err() {
            let _ = GetWindowRect(hwnd, &mut r);
        }
    }
    r
}

fn cursor() -> (i32, i32) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

fn button_down() -> bool {
    [1, 2, 4].iter().any(|&b| unsafe { GetAsyncKeyState(b) } < 0)
}

/// Bağlantı, pencere ya da ayar değişmiş olabilir: kanca kurulur ya da kaldırılır, Mac'e erişim kalmadıysa
/// Windows'a dönülür. Mac penceresinin zamanlayıcısından da çağrılır.
pub fn sync() {
    let usable = macview::connected() && !windows().is_empty();
    if !usable {
        leave(true);
    }
    let locked = macview::locked();
    if locked {
        // Kanca kurulamasa da fare kilidinden çıkılabilsin: `tick` tuşu yoklar.
        unsafe {
            SetTimer(macview::main_hwnd(), TIMER, 50, None);
        }
    }
    let want = usable && (ON.load(SeqCst) || locked);
    if want && !MAC.load(SeqCst) && ui(|u| u.held.is_none() && u.hooked.is_some_and(|at| at.elapsed() > REHOOK)) {
        stop();
    }
    let (hook, failed) = ui(|u| (u.hook, u.hook_failed));
    if want && hook.is_none() && failed.map_or(true, |at| at.elapsed() > Duration::from_secs(5)) {
        let hook = start_hook();
        if hook.is_none() && failed.is_none() {
            util::log("Geçiş tuşu: klavye kancası kurulamadı.");
        }
        ui(|u| {
            u.hook = hook;
            u.hooked = hook.map(|_| Instant::now());
            u.hook_failed = hook.is_none().then(Instant::now);
        });
    } else if !want {
        stop();
    }
}

/// Kancayı kaldırır (uygulama kapanırken de).
pub fn stop() {
    let hook = ui(|u| {
        u.hooked = None;
        u.hook.take()
    });
    if let Some(thread) = hook {
        ui(|u| u.held = None);
        unsafe {
            let _ = PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Geçiş

fn enter() {
    let list = windows();
    // Sürükleme sürerken geçilmez: bırakılacak yer değişmesin.
    if !windows_side() || list.is_empty() || !macview::connected() || button_down() {
        return;
    }
    // Başka bir ekrana geçilmişse oradan dönülür: imleci iki ekran birden tutmasın.
    keyswitch::leave(false);
    let pos = cursor();
    let (under, front) = unsafe { (GetAncestor(WindowFromPoint(POINT { x: pos.0, y: pos.1 }), GA_ROOT), GetForegroundWindow()) };
    let (last, spot) = ui(|u| (HWND(u.current as _), u.spot));
    let target = if list.contains(&under) {
        under
    } else if list.contains(&last) {
        last
    } else {
        list[0]
    };
    ui(|u| {
        u.back = Some(pos);
        u.front = if list.contains(&front) { 0 } else { front.0 as isize };
        u.current = target.0 as isize;
        u.retakes = 0;
        u.over = None;
        u.blank = None;
    });
    beat();
    MAC.store(true, SeqCst);
    unsafe {
        util::bring_front(target);
        take_front(target);
        if target != under {
            let r = frame(target);
            let (x, y) = match spot {
                Some((h, x, y)) if h == target.0 as isize && util::contains(&r, x, y) => (x, y),
                _ => ((r.left + r.right) / 2, (r.top + r.bottom) / 2),
            };
            let _ = SetCursorPos(x, y);
        }
        SetTimer(macview::main_hwnd(), TIMER, 50, None);
    }
    macview::entered();
    guard();
    note(target, &format!("{} {}", t("Mac'tesiniz.", "You are on the Mac."), how_back()), 2500);
}

/// Windows'a döner. `restore`: imleç ve öndeki pencere geçmeden önceki hâline gelir.
pub fn leave(restore: bool) {
    if !MAC.swap(false, SeqCst) {
        return;
    }
    let pos = cursor();
    let (current, back, front, raw) = ui(|u| {
        u.counting = false;
        u.fired = true;
        (HWND(u.current as _), u.back.take(), HWND(u.front as _), std::mem::take(&mut u.raw))
    });
    if util::contains(&frame(current), pos.0, pos.1) {
        ui(|u| u.spot = Some((current.0 as isize, pos.0, pos.1)));
    }
    macview::release_lock();
    release_all();
    unsafe {
        let _ = ReleaseCapture();
        if raw {
            raw_input(false);
        }
        let _ = ClipCursor(None);
        if restore {
            if let Some((x, y)) = back {
                let _ = SetCursorPos(x, y);
            }
            if !front.is_invalid() && IsWindow(front).as_bool() && IsWindowVisible(front).as_bool() {
                take_front(front);
            }
        }
    }
    ui(|u| u.framed.clear());
    all_windows().into_iter().for_each(|h| border(h, BORDER_DEFAULT));
    countdown::hide();
    if unsafe { IsWindowVisible(current).as_bool() } {
        note(current, t("Windows'tasınız.", "You are on Windows."), 1500);
    }
}

/// Mac'te basılı kalan tuş ve düğme olmasın.
fn release_all() {
    macview::release_keys();
    macscreens::release_all();
    appview::release_input();
}

/// Pencereyi öne alır. Windows bunu arka plandaki uygulamalara izin vermez: gerekirse öndeki uygulamanın
/// girdi kuyruğuna geçici olarak bağlanılır.
pub(crate) unsafe fn take_front(hwnd: HWND) {
    let _ = SetForegroundWindow(hwnd);
    let front = GetForegroundWindow();
    if front == hwnd {
        return;
    }
    let theirs = GetWindowThreadProcessId(front, None);
    let mine = GetCurrentThreadId();
    if theirs != 0 && theirs != mine && !IsHungAppWindow(front).as_bool() && AttachThreadInput(mine, theirs, true).as_bool() {
        let _ = SetForegroundWindow(hwnd);
        let _ = AttachThreadInput(mine, theirs, false);
    }
    if GetForegroundWindow() != hwnd {
        // Son girdiyi gönderen uygulama öne geçebilir: hiçbir işi olmayan bir tuş.
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(VK_NOTHING as u16), dwFlags: flags, ..Default::default() } },
        };
        SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], std::mem::size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(hwnd);
    }
}

fn beat() {
    BEAT.store(unsafe { GetTickCount() }, SeqCst);
}

fn border(hwnd: HWND, color: u32) {
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &color as *const _ as _, 4);
    }
}

/// Pencerenin üst kenarında kısa bilgi şeridi.
fn note(over: HWND, text: &str, ms: u32) {
    countdown::pill(over, text);
    unsafe {
        SetTimer(macview::main_hwnd(), TIMER_NOTE, ms, None);
    }
}

/// `TIMER_NOTE` doldu.
pub fn note_done() {
    unsafe {
        let _ = KillTimer(macview::main_hwnd(), TIMER_NOTE);
    }
    if !ui(|u| u.counting) {
        countdown::hide();
    }
}

/// Kancadan gelen olay (Mac penceresinin iş parçacığında).
pub fn event(what: usize, data: isize) {
    match what {
        EV_PRESS => press(false),
        EV_TAP => release(true),
        EV_RELEASE => release(false),
        EV_FORWARD => {
            let front = unsafe { GetForegroundWindow() };
            let down = data & 0x1_0000 != 0;
            if !MAC.load(SeqCst) {
                return;
            }
            if down && !ours(front) && ui(|u| u.retakes > RETAKES) {
                // Öne geçmekte direten pencere (parola sorusu olabilir): yazılanlar Mac'e gitmez.
                let over = HWND(ui(|u| u.current) as _);
                note(over, &format!("{} {}", t("Başka bir pencere önde.", "Another window is in front."), how_back()), 2500);
            } else if !down || !ours(front) || windows().contains(&front) {
                // Kendi penceremiz (başlatıcı gibi) öndeyse Windows kısayolu yalnız yutulur.
                macview::forward_key((data & 0xFFFF) as u16, down);
            }
        }
        EV_SHOT => actions::run(actions::Action::Shot),
        _ => {}
    }
}

/// Windows'a nasıl dönülür.
fn how_back() -> String {
    let key = key_name(key());
    if Feature::HoldBack.on() {
        tf("Windows için {} tuşunu 5 sn basılı tutun.", "Hold {} for 5 s for Windows.", &[&key])
    } else {
        tf("Windows için {} tuşuna basın.", "Press {} for Windows.", &[&key])
    }
}

/// Mac tarafından Windows'a; ayar kapalıyken yalnız oyunun fare kilidi açılır.
fn go_back() {
    ui(|u| {
        u.fired = true;
        u.counting = false;
    });
    if MAC.load(SeqCst) {
        leave(true);
    } else if macview::locked() {
        macview::release_lock();
        note(macview::main_hwnd(), t("Fare serbest. Yeniden kilitlemek için pencereye tıklayın.", "Mouse released. Click the window to lock it again."), 2500);
    }
}

fn press(polled: bool) {
    unsafe {
        // Tuşla birlikte tıklandı mı: eski tıklamalar unutulur.
        let _ = (GetAsyncKeyState(1), GetAsyncKeyState(2));
    }
    ui(|u| {
        u.held = Some(Instant::now());
        u.fired = false;
        u.polled = polled;
        u.clicked = false;
    });
    if MAC.load(SeqCst) || macview::locked() {
        unsafe {
            SetTimer(macview::main_hwnd(), TIMER, 50, None);
        }
        // Değiştirici tuş (Sağ Ctrl) bırakılışta: Mac'te kısayol olarak da kullanılabilir. Yoklamada tek
        // başına basıldığı bilinemez, hemen dönülür.
        if !Feature::HoldBack.on() && (polled || !modifier(key())) {
            go_back();
        }
    } else if windows_side() && !modifier(key()) {
        ui(|u| u.fired = true);
        enter();
    }
}

fn release(alone: bool) {
    let (held, fired, counting) = ui(|u| (u.held.take(), u.fired, std::mem::take(&mut u.counting)));
    if counting {
        countdown::hide();
    }
    let clicked = ui(|u| u.clicked) || unsafe { (GetAsyncKeyState(1) | GetAsyncKeyState(2)) & 1 != 0 };
    let Some(held) = held.filter(|_| !fired && alone && !clicked) else { return };
    if (MAC.load(SeqCst) || macview::locked()) && !Feature::HoldBack.on() {
        if held.elapsed() <= TAP_BACK {
            go_back();
        }
        return;
    }
    if !ON.load(SeqCst) || held.elapsed() > TAP {
        return;
    }
    if MAC.load(SeqCst) {
        let over = HWND(ui(|u| u.current) as _);
        note(over, &how_back(), 1800);
    } else {
        enter();
    }
}

/// 50 ms'de bir (yalnız Mac tarafındayken ya da fare kilitliyken).
pub fn tick() {
    beat();
    let down = unsafe { GetAsyncKeyState(key() as i32) } < 0;
    let (held, polled) = ui(|u| (u.held, u.polled));
    let unseen = ui(|u| {
        u.unseen = if held.is_none() && down { u.unseen + 1 } else { 0 };
        u.unseen
    });
    // Kanca düşmüş (yuttuğu tuşları `GetAsyncKeyState` göstermez). Tuş bırakılırken de bir an böyle görünür.
    if unseen >= 3 && !PAUSED.load(SeqCst) {
        press(true);
    } else if held.is_some() && !down && (polled || modifier(key())) {
        release(false);
    }
    let mac = MAC.load(SeqCst);
    let active = mac || macview::locked();
    match ui(|u| u.held.filter(|_| !u.fired)) {
        Some(at) if active && Feature::HoldBack.on() && at.elapsed() >= HOLD => go_back(),
        Some(at) if active && Feature::HoldBack.on() && at.elapsed() >= COUNT_AFTER => {
            ui(|u| u.counting = true);
            let gone = at.elapsed().as_secs_f32() / HOLD.as_secs_f32();
            let left = (HOLD.saturating_sub(at.elapsed()).as_millis() as u64).div_ceil(1000);
            let over = if mac { HWND(ui(|u| u.current) as _) } else { macview::main_hwnd() };
            let text = if mac {
                t("Windows'a dönülüyor, basılı tutun", "Going to Windows, keep holding")
            } else {
                t("Fareyi bırakmak için basılı tutun", "Keep holding to release the mouse")
            };
            countdown::show(over, &left.to_string(), text, 1.0 - gone);
        }
        _ => {
            if !active && ui(|u| std::mem::take(&mut u.counting)) {
                countdown::hide();
            }
        }
    }
    if MAC.load(SeqCst) {
        guard();
    } else if !macview::locked() {
        unsafe {
            let _ = KillTimer(macview::main_hwnd(), TIMER);
        }
    }
}

/// Mac tarafının kuralları yeniden kurulur: öndeki pencere, imlecin hapsi, ekranlar arası geçiş.
fn guard() {
    let list = windows();
    if list.is_empty() || !macview::connected() {
        leave(true);
        return;
    }
    let current = HWND(ui(|u| u.current) as _);
    let current = if list.contains(&current) { current } else { list[0] };
    ui(|u| u.current = current.0 as isize);
    let locked = macview::locked();
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() {
            // Güvenli masaüstü (UAC, Ctrl+Alt+Del): dokunulmaz, sayım baştan başlar. Pencereler arasında da
            // bir an olur, o zaman beklenir.
            if ui(|u| u.blank.get_or_insert_with(Instant::now).elapsed()) > Duration::from_millis(300) {
                RESET.store(true, SeqCst);
                if ui(|u| {
                    u.held = None;
                    std::mem::take(&mut u.counting)
                }) {
                    countdown::hide();
                }
            }
            return;
        }
        ui(|u| u.blank = None);
        for h in &list {
            let id = h.0 as isize;
            if !ui(|u| u.framed.contains(&id)) {
                ui(|u| u.framed.push(id));
                border(*h, BORDER);
            }
        }
        // Basılı fareyle dışarı çıkılabilir: Mac'ten Windows'a dosya böyle sürüklenir. Bırakınca geri döner.
        if button_down() && !locked {
            let _ = ClipCursor(None);
            return;
        }
        let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(GetCurrentThreadId(), &mut info).is_ok() && info.flags.0 & (GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0) != 0 {
            let _ = ClipCursor(None);
            return;
        }
        let mut cage = current;
        if !list.contains(&front) {
            if ours(front) {
                cage = front;
            } else {
                retake(current);
            }
        }
        if locked && cage == current {
            macview::reclip();
            return;
        }
        let r = crate::frame::cage(cage, &frame(cage));
        let mut now = RECT::default();
        if util::width(&r) > 0 && util::height(&r) > 0 && (GetClipCursor(&mut now).is_err() || now != r) {
            let _ = ClipCursor(Some(&r));
        }
        let want = list.len() > 1;
        if want != ui(|u| std::mem::replace(&mut u.raw, want)) {
            raw_input(want);
        }
    }
}

/// Başka bir uygulama öne geçti: Mac penceresi geri alınır. Israr ederse uğraşılmaz (`event`).
unsafe fn retake(hwnd: HWND) {
    let go = ui(|u| {
        if u.retaken.map_or(true, |at| at.elapsed() > Duration::from_secs(10)) {
            u.retakes = 0;
            u.retaken = Some(Instant::now());
        }
        u.retakes += 1;
        u.retakes <= RETAKES
    });
    if go {
        util::bring_front(hwnd);
        take_front(hwnd);
    }
}

// ---------------------------------------------------------------------------------------------
// Mac pencereleri arasında (ayrı ekranlar, uygulama pencereleri)

/// Ham fare hareketi: imleç kenara dayanmışken itilince öbür pencereye geçilir.
unsafe fn raw_input(on: bool) {
    let (flags, target) = if on { (RIDEV_INPUTSINK, macview::main_hwnd()) } else { (RIDEV_REMOVE, HWND::default()) };
    let device = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: flags, hwndTarget: target };
    let _ = RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
}

/// Fare kilidi ham girdi kaydını kaldırdı: gerekirse yeniden yapılır.
pub fn raw_lost() {
    let _ = UI.with(|u| u.try_borrow_mut().map(|mut u| u.raw = false));
}

/// Ham hareket (fare kilitli değilken).
pub fn push(dx: i32, dy: i32) {
    if !MAC.load(SeqCst) || button_down() {
        return;
    }
    let current = HWND(ui(|u| u.current) as _);
    let (cur, (x, y)) = (frame(current), cursor());
    // Çoğu hareket kenarda değildir: gerisi hesaplanmaz.
    if x > cur.left && x < cur.right - 1 && y > cur.top && y < cur.bottom - 1 {
        return;
    }
    // Köşe düğmelerine gidiliyor: öbür pencereye atlanmaz.
    if crate::frame::way(current, &cur) != cur {
        return;
    }
    let list = windows();
    if !list.contains(&current) || !list.contains(&unsafe { GetForegroundWindow() }) {
        return;
    }
    let others: Vec<HWND> = list.into_iter().filter(|h| *h != current).collect();
    let rects: Vec<RECT> = others.iter().map(|h| frame(*h)).collect();
    if let Some((i, (x, y))) = hop(&cur, &rects, (x, y), (dx, dy)) {
        ui(|u| u.current = others[i].0 as isize);
        unsafe {
            let _ = ClipCursor(Some(&rects[i]));
            let _ = SetCursorPos(x, y);
            // Klavye de o pencereye.
            take_front(others[i]);
        }
    }
}

/// `cur` içinde kenara dayanmış imleç (dx, dy) yönünde itildi: o yönde en yakın pencere ve giriş noktası.
fn hop(cur: &RECT, others: &[RECT], (x, y): (i32, i32), (dx, dy): (i32, i32)) -> Option<(usize, (i32, i32))> {
    let mut best: Option<(i32, usize, (i32, i32))> = None;
    for (i, r) in others.iter().enumerate() {
        let inside = |v: i32, lo: i32, hi: i32| v.clamp(lo + 1, (hi - 2).max(lo + 1));
        let mut offer = |p: (i32, i32), cost: i32| {
            if best.map_or(true, |b| cost < b.0) {
                best = Some((cost, i, p));
            }
        };
        let (px, py) = (inside(x, r.left, r.right), inside(y, r.top, r.bottom));
        let (side_x, side_y) = (2 * (px - x).abs(), 2 * (py - y).abs());
        if dx > 0 && x >= cur.right - 1 && r.right > cur.right + 2 {
            let nx = r.left.max(cur.right) + 2;
            offer((nx, py), nx - x + side_y);
        }
        if dx < 0 && x <= cur.left && r.left < cur.left - 2 {
            let nx = r.right.min(cur.left) - 3;
            offer((nx, py), x - nx + side_y);
        }
        if dy > 0 && y >= cur.bottom - 1 && r.bottom > cur.bottom + 2 {
            let ny = r.top.max(cur.bottom) + 2;
            offer((px, ny), ny - y + side_x);
        }
        if dy < 0 && y <= cur.top && r.top < cur.top - 2 {
            let ny = r.bottom.min(cur.top) - 3;
            offer((px, ny), y - ny + side_x);
        }
    }
    best.map(|(_, i, p)| (i, p))
}

// ---------------------------------------------------------------------------------------------
// Mac pencerelerinin iletileri

/// Mac pencerelerinin yordamlarında en başta çağrılır. `Some`: ileti burada bitti.
pub fn filter(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let mouse = (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg);
    let key = (WM_KEYFIRST..=WM_KEYLAST).contains(&msg);
    if mouse && msg != WM_MOUSEMOVE {
        ui(|u| u.clicked = true);
    }
    if !(mouse || key || matches!(msg, WM_SETCURSOR | WM_MOUSEACTIVATE)) || !ON.load(SeqCst) || !macview::connected() {
        return None;
    }
    if MAC.load(SeqCst) {
        if msg == WM_MOUSEMOVE && ui(|u| std::mem::replace(&mut u.current, hwnd.0 as isize)) != hwnd.0 as isize {
            guard();
        } else if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) && !macview::locked() {
            unsafe {
                let _ = ClipCursor(None);
            }
        }
        return None;
    }
    unsafe {
        match msg {
            WM_MOUSEACTIVATE if matches!(lp.0 as u32 as u16 as i16, 1 | -2) => Some(LRESULT(MA_NOACTIVATE as isize)),
            // HTCLIENT ya da HTERROR (devre dışı çocuk pencere): Mac'in değil Windows'un oku.
            WM_SETCURSOR if matches!(lp.0 as u32 as u16 as i16, 1 | -2) => {
                SetCursor(LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default());
                Some(LRESULT(1))
            }
            WM_SETCURSOR | WM_MOUSEACTIVATE => None,
            // Ctrl+Alt+F: tam ekrandan çıkış her zaman çalışır.
            WM_KEYDOWN | WM_SYSKEYDOWN
                if wp.0 == 0x46 && hwnd == macview::main_hwnd() && macview::look() == macview::Look::Full && GetAsyncKeyState(0x11) < 0 && GetAsyncKeyState(0x12) < 0 =>
            {
                None
            }
            // Alt+F4 pencereyi kapatır.
            WM_SYSKEYDOWN | WM_SYSKEYUP => Some(DefWindowProcW(hwnd, msg, wp, lp)),
            _ if key => Some(LRESULT(0)),
            _ => {
                // Pencereye yeni gelindi ya da tıklandı: nasıl geçileceği yazılır.
                let fresh = ui(|u| u.over.replace(Instant::now())).map_or(true, |at| at.elapsed() > Duration::from_secs(2));
                if fresh || matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
                    note(hwnd, &tf("Mac'e geçmek için {} tuşuna basın.", "Press {} to go to the Mac.", &[&key_name(self::key())]), 1800);
                }
                Some(LRESULT(0))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: Now = Now { key: VK_RCTRL, on: true, mac: false, foreign: false, alt: false, ctrl: false };
    const F8: u32 = 0x77;

    #[test]
    fn a_lone_tap_of_the_modifier_switches_and_shortcuts_do_not() {
        let mut k = Keys::default();
        assert_eq!(k.step(VK_RCTRL, true, WINDOWS), (false, Some(EV_PRESS)));
        assert_eq!(k.step(VK_RCTRL, true, WINDOWS), (false, None));
        assert_eq!(k.step(VK_RCTRL, false, WINDOWS), (false, Some(EV_TAP)));
        // Sağ Ctrl+C: geçiş değil, Windows da görür.
        k.step(VK_RCTRL, true, WINDOWS);
        assert_eq!(k.step(0x43, true, WINDOWS), (false, None));
        assert_eq!(k.step(0x43, false, WINDOWS), (false, None));
        assert_eq!(k.step(VK_RCTRL, false, WINDOWS), (false, Some(EV_RELEASE)));
    }

    #[test]
    fn a_plain_key_is_hidden_from_windows_only_while_the_option_is_on() {
        let on = Now { key: F8, ..WINDOWS };
        let mut k = Keys::default();
        assert_eq!(k.step(F8, true, on), (true, Some(EV_PRESS)));
        // Basış sırasında Mac'e geçildi: bırakılış da gizli.
        assert_eq!(k.step(F8, false, Now { mac: true, ..on }), (true, Some(EV_TAP)));
        let off = Now { on: false, ..on };
        assert_eq!(k.step(F8, true, off), (false, Some(EV_PRESS)));
        assert_eq!(k.step(F8, false, off), (false, Some(EV_TAP)));
    }

    #[test]
    fn windows_shortcuts_go_to_the_mac_and_never_stick() {
        let mac = Now { mac: true, ..WINDOWS };
        let mut k = Keys::default();
        assert_eq!(k.step(0x5B, true, mac), (true, Some(EV_FORWARD)));
        // Win basılıyken Windows'a dönüldü: Windows basışı görmedi, bırakılışı da görmez.
        assert_eq!(k.step(0x5B, false, WINDOWS), (true, None));
        assert_eq!(k.step(0x09, true, Now { alt: true, ..mac }), (true, Some(EV_FORWARD)));
        assert_eq!(k.step(0x09, false, mac), (true, Some(EV_FORWARD)));
        assert_eq!(k.step(0x09, true, mac), (false, None));
        assert_eq!(k.step(0x1B, true, Now { ctrl: true, ..mac }), (true, Some(EV_FORWARD)));
        // Windows'ta basılmış Win Mac tarafında bırakılırsa Windows bırakılışı görür.
        let mut k = Keys::default();
        assert_eq!(k.step(0x5B, true, WINDOWS), (false, None));
        assert_eq!(k.step(0x5B, false, mac), (false, None));
    }

    #[test]
    fn another_app_in_front_does_not_get_the_keys() {
        let mac = Now { mac: true, foreign: true, ..WINDOWS };
        let mut k = Keys::default();
        assert_eq!(k.step(0x41, true, mac), (true, Some(EV_FORWARD)));
        // Pencere öne gelince de aynı basış aynı yoldan sürer ve biter.
        let front = Now { foreign: false, ..mac };
        assert_eq!(k.step(0x41, true, front), (true, Some(EV_FORWARD)));
        assert_eq!(k.step(0x41, false, front), (true, Some(EV_FORWARD)));
        // Ses tuşu Windows'undur.
        assert_eq!(k.step(0xAF, true, mac), (false, None));
        assert_eq!(k.step(VK_PRINT, true, mac), (true, Some(EV_SHOT)));
        assert_eq!(k.step(VK_PRINT, true, mac), (true, None));
        assert_eq!(k.step(VK_PRINT, false, mac), (true, None));
    }

    #[test]
    fn the_pointer_hops_to_the_nearest_mac_window() {
        let main = RECT { left: 0, top: 100, right: 1000, bottom: 700 };
        let right = RECT { left: 1920, top: 0, right: 3000, bottom: 600 };
        let far = RECT { left: 4000, top: 0, right: 5000, bottom: 600 };
        let list = [far, right];
        assert_eq!(hop(&main, &list, (999, 300), (3, 0)), Some((1, (1922, 300))));
        // Yükseklik öbür pencerenin dışındaysa kenarına çekilir.
        assert_eq!(hop(&main, &list, (999, 690), (3, 0)), Some((1, (1922, 598))));
        // Kenarda değilken ya da o yönde pencere yokken geçilmez.
        assert_eq!(hop(&main, &list, (500, 300), (3, 0)), None);
        assert_eq!(hop(&main, &list, (0, 300), (-3, 0)), None);
        assert_eq!(hop(&right, &[main], (1920, 300), (-1, 0)), Some((0, (997, 300))));
        // Üst üste binen pencerede öbürünün görünen yanına çıkılır.
        let app = RECT { left: 200, top: 200, right: 600, bottom: 500 };
        assert_eq!(hop(&app, &[main], (599, 300), (1, 0)), Some((0, (602, 300))));
        assert_eq!(hop(&app, &[main], (300, 200), (0, -1)), Some((0, (300, 197))));
    }

    #[test]
    fn only_keys_not_needed_for_typing_can_be_assigned() {
        for vk in [0x70, 0x7B, VK_RCTRL, VK_RSHIFT, 0x14, 0x13, 0x5D] {
            assert!(assignable(vk), "{vk:#x}");
        }
        for vk in [0x41, 0x30, 0x20, 0x0D, 0x1B, 0xA2, 0xA5, 0x5B, 0x09] {
            assert!(!assignable(vk), "{vk:#x}");
        }
        assert_eq!(key_name(0x70), "F1");
        assert_eq!(key_name(0x87), "F24");
        assert_eq!(resolve(0x11, LPARAM(1 << 24)), VK_RCTRL);
        assert_eq!(resolve(0x11, LPARAM(0)), 0xA2);
    }
}
