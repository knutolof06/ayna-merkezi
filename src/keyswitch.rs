//! Uzak Masaüstü ve Windows ekranları için geçiş tuşu (Mac'inki `control`). Tuş atanan ekrana fare ve klavye
//! kendiliğinden geçmez: tuşa basınca o ekrana geçilir (imleç pencerede kalır), aynı tuşla bu bilgisayara dönülür.
//!
//! Ekrana geçilmemişken üstünde neredeyse saydam bir perde durur: fareyi o alır, uzağa bir şey gitmez; klavye odağı
//! da ekrana verilmez (`blocked`). Perde dosya sürüklenirken geçirgendir. Tuşlar Windows'un genel kısayol kaydıyla
//! dinlenir ve yalnız ekran açık ve bağlıyken kayıtlıdır; klavye kancası kurulmaz.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetFocus, RegisterHotKey, SetFocus, UnregisterHotKey, MOD_NOREPEAT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::account::{self, Setting};
use crate::features::Feature;
use crate::i18n::{t, tf};
use crate::screens::{self, Screen};
use crate::{control, countdown, util};

const CLASS: PCWSTR = w!("iPhoneAyna.Perde");
const HOST_CLASS: PCWSTR = w!("iPhoneAyna.GecisTusu");
const TIMER: usize = 1;
const TIMER_NOTE: usize = 2;
const IDLE_MS: u32 = 200;
const BUSY_MS: u32 = 50;

/// Atanabilen tuşlar: yazarken ve uzak ekranda kısayol olarak az kullanılanlar. F12 Windows'ta hata ayıklayıcıya
/// ayrılmıştır, genel kısayol olamaz.
pub const KEYS: [u32; 14] = [0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x2D, 0x13, 0x91];

const HOLD: Duration = Duration::from_secs(5);
const COUNT_AFTER: Duration = Duration::from_millis(600);
/// "5 saniye basılı tut" açıkken bu arayla iki basış da döndürür: tuşun basılı kaldığı okunamasa da çıkılabilsin.
const DOUBLE: Duration = Duration::from_millis(900);
/// Başka bir uygulama bu kadar önde kalırsa geçiş biter.
const LOST: Duration = Duration::from_millis(400);
const HINT_EVERY: Duration = Duration::from_secs(3);

struct Entered {
    id: String,
    frame: HWND,
    vk: u32,
    /// Geçmeden önceki imleç yeri ve öndeki pencere.
    back: POINT,
    front: HWND,
    held: Option<Instant>,
    tapped: Option<Instant>,
    counting: bool,
    lost: Option<Instant>,
}

struct Guard {
    id: String,
    frame: HWND,
    hwnd: HWND,
    surface: HWND,
    place: RECT,
    /// Fareye perdenin üstünde basıldı: perde geçirgen yapılmaz.
    pressed: bool,
    passing: bool,
}

#[derive(Default)]
struct Ui {
    host: HWND,
    /// Kayıtlı kısayollar: (tuş, hesap). Kısayol numarası tuşun kendisidir.
    keys: Vec<(u32, String)>,
    entered: Option<Entered>,
    guards: Vec<Guard>,
    hinted: Option<Instant>,
    /// Başka bir uygulamanın tuttuğu tuş bir kez söylenir.
    refused: Vec<u32>,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
    static PERIOD: Cell<u32> = const { Cell::new(0) };
}

/// İçinde pencere çağrısı yapılmaz.
fn ui<R: Default>(f: impl FnOnce(&mut Ui) -> R) -> R {
    UI.with(|u| u.try_borrow_mut().map(|mut u| f(&mut u)).unwrap_or_default())
}

// ---------------------------------------------------------------------------------------------
// Ayar.

pub fn name(vk: u32) -> String {
    control::key_name(vk)
}

pub fn key_of(id: &str) -> Option<u32> {
    account::get(Setting::Key, id)?.parse().ok().filter(|k| KEYS.contains(k))
}

/// Tuşu başka bir ekran ya da Mac kullanmıyor mu.
pub fn free(vk: u32) -> bool {
    let mac = Feature::KeySwitch.on() && control::key() == vk;
    !mac && !taken(vk)
}

pub fn set_key(id: &str, vk: Option<u32>) {
    // Menü soluk gösterse de: iki ekran aynı tuşu paylaşamaz.
    if vk.is_some_and(|k| key_of(id) != Some(k) && !free(k)) {
        return;
    }
    if entered(id) {
        leave(false);
    }
    account::set(Setting::Key, id, &vk.map(|k| k.to_string()).unwrap_or_default());
    ui(|u| u.refused.clear());
    start();
    unsafe { sync() };
    if let (Some(vk), Some(s)) = (vk, screens::visible().into_iter().find(|s| s.id == id)) {
        note(s.frame, &tf("{} ekranına geçmek için {} tuşuna basın.", "To go to {}, press {}.", &[&s.name, &name(vk)]), 3000);
    }
}

// ---------------------------------------------------------------------------------------------
// Durum.

fn entered(id: &str) -> bool {
    ui(|u| u.entered.as_ref().is_some_and(|e| e.id == id))
}

/// Ekranın tuşu var ve ona geçilmemiş: fare ve klavye uzağa gitmez.
pub fn blocked(frame: HWND) -> bool {
    ui(|u| u.guards.iter().any(|g| g.frame == frame))
}

/// Pencere bir perdeyse örttüğü ekran ve görüntünün penceresi.
pub fn guarded(hwnd: HWND) -> Option<(HWND, HWND)> {
    ui(|u| u.guards.iter().find(|g| g.hwnd == hwnd).map(|g| (g.frame, g.surface)))
}

/// Ekran bağlandı ya da gösterildi: perde yoklama beklenmeden kurulur, o arada uzağa tuş gitmez.
pub fn refresh() {
    unsafe { sync() };
}

/// Tuş bir ekrana atanmış mı (Mac'in geçiş tuşu olarak seçilemesin).
pub fn taken(vk: u32) -> bool {
    account::all(Setting::Key).iter().any(|k| k.1.parse() == Ok(vk))
}

/// Atanmış tuş varsa dinlemeye başlar (açılışta ve tuş atanınca).
pub fn start() {
    let any = account::all(Setting::Key).iter().any(|k| !k.1.is_empty());
    let host = ui(|u| u.host);
    if !any || !host.is_invalid() {
        return;
    }
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(host_proc), hInstance: instance, lpszClassName: HOST_CLASS, ..Default::default() };
        RegisterClassExW(&wc);
        let gc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(guard_proc),
            hInstance: instance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&gc);
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE::default(), HOST_CLASS, w!(""), WS_POPUP, 0, 0, 0, 0, HWND_MESSAGE, HMENU::default(), instance, None) else { return };
        ui(|u| u.host = h);
        period(IDLE_MS);
    }
}

fn period(ms: u32) {
    let host = ui(|u| u.host);
    if !host.is_invalid() && PERIOD.with(|p| p.replace(ms)) != ms {
        unsafe { SetTimer(host, TIMER, ms, None) };
    }
}

/// Açık ekranlara göre kısayolları ve perdeleri günceller.
unsafe fn sync() {
    let host = ui(|u| u.host);
    if host.is_invalid() {
        return;
    }
    let list: Vec<(Screen, u32)> = screens::visible().into_iter().filter(|s| s.connected).filter_map(|s| key_of(&s.id).map(|k| (s, k))).collect();
    let current = ui(|u| u.entered.as_ref().map(|e| e.id.clone()));
    if current.as_ref().is_some_and(|id| !list.iter().any(|(s, _)| s.id == *id)) {
        leave(true);
    }
    let current = ui(|u| u.entered.as_ref().map(|e| e.id.clone()));

    // Kısayollar.
    let want: Vec<(u32, String)> = list.iter().map(|(s, k)| (*k, s.id.clone())).collect();
    for (vk, _) in ui(|u| u.keys.clone()) {
        if !want.iter().any(|w| w.0 == vk) {
            let _ = UnregisterHotKey(host, vk as i32);
            ui(|u| u.keys.retain(|k| k.0 != vk));
        }
    }
    for (s, vk) in &list {
        // Kayıt tuşa aittir; hesabın kimliği değiştiyse (düzenlendi) yenisine bağlanır.
        if ui(|u| u.keys.iter_mut().find(|k| k.0 == *vk).map(|k| k.1 = s.id.clone())).is_some() {
            continue;
        }
        if RegisterHotKey(host, *vk as i32, MOD_NOREPEAT, *vk).is_ok() {
            ui(|u| u.keys.push((*vk, s.id.clone())));
        } else if !ui(|u| {
            let told = u.refused.contains(vk);
            u.refused.push(*vk);
            u.refused.dedup();
            told
        }) {
            util::log("Geçiş tuşu başka bir uygulamada kayıtlı.");
            note(s.frame, &tf("{} tuşunu başka bir uygulama kullanıyor; başka bir geçiş tuşu seçin.", "Another app is using {}; choose another switch key.", &[&name(*vk)]), 4000);
        }
    }

    // Perdeler: yalnız tuşu çalışan ekranlarda (tuş kaydedilemediyse ekran kilitli kalmasın).
    let held: Vec<String> = ui(|u| u.keys.iter().map(|k| k.1.clone()).collect());
    let gone: Vec<HWND> = ui(|u| {
        let stays = |g: &Guard| held.contains(&g.id) && current.as_ref() != Some(&g.id) && list.iter().any(|(s, _)| s.id == g.id && s.frame == g.frame);
        let (keep, gone): (Vec<Guard>, Vec<Guard>) = std::mem::take(&mut u.guards).into_iter().partition(stays);
        u.guards = keep;
        gone.into_iter().map(|g| g.hwnd).collect()
    });
    for h in gone {
        if IsWindow(h).as_bool() {
            let _ = DestroyWindow(h);
        }
    }
    for (s, _) in list.iter().filter(|(s, _)| held.contains(&s.id) && current.as_ref() != Some(&s.id)) {
        cover(s);
    }
}

/// Ekranın perdesi: yoksa kurulur, varsa yerine oturtulur.
unsafe fn cover(s: &Screen) {
    let surface = s.surface();
    let mut r = RECT::default();
    let _ = GetWindowRect(surface, &mut r);
    let existing = ui(|u| u.guards.iter().find(|g| g.id == s.id).map(|g| (g.hwnd, g.place, g.surface, g.pressed, g.passing)));
    // Dışarıdan dosya sürükleniyor olabilir: fare basılıyken perde geçirgendir.
    let down = GetAsyncKeyState(0x01) < 0 || GetAsyncKeyState(0x02) < 0;
    // Tam ekrana geçildi ya da çıkıldı: perde baştan kurulur (en üstte kalıp başka pencereleri örtmesin).
    let existing = existing.filter(|g| {
        let same = (g.2 == s.frame) == (surface == s.frame);
        if !same {
            let _ = DestroyWindow(g.0);
        }
        same
    });
    if let Some((hwnd, place, was, pressed, passing)) = existing {
        hold_focus(s.frame, surface, hwnd);
        if pressed && !down {
            ui(|u| u.guards.iter_mut().filter(|g| g.hwnd == hwnd).for_each(|g| g.pressed = false));
        }
        let pass = down && !pressed;
        if pass != passing {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let bit = WS_EX_TRANSPARENT.0 as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, if pass { style | bit } else { style & !bit });
            ui(|u| u.guards.iter_mut().filter(|g| g.hwnd == hwnd).for_each(|g| g.passing = pass));
        }
        if place != r || was != surface {
            put(hwnd, &r, surface != s.frame);
            ui(|u| {
                u.guards.iter_mut().filter(|g| g.hwnd == hwnd).for_each(|g| {
                    g.place = r;
                    g.surface = surface;
                })
            });
        }
        return;
    }
    let instance: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
    let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let Ok(hwnd) = CreateWindowExW(style, CLASS, w!(""), WS_POPUP, r.left, r.top, 1, 1, s.frame, HMENU::default(), instance, None) else { return };
    // Alfa 1: görünmez ama fareyi alır (0 olsaydı tıklama alttaki pencereye geçerdi).
    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
    ui(|u| u.guards.push(Guard { id: s.id.clone(), frame: s.frame, hwnd, surface, place: r, pressed: false, passing: false }));
    put(hwnd, &r, surface != s.frame);
    hold_focus(s.frame, surface, hwnd);
}

/// Ekran öndeyken klavye odağı görüntüden alınır: yazılanlar uzağa gitmez. Uzak Masaüstü denetimi odağı bağlanırken
/// kendisi de alabildiği için her turda bakılır. Denetimin tam ekranında odak perdenindir.
unsafe fn hold_focus(frame: HWND, surface: HWND, guard: HWND) {
    let front = GetForegroundWindow();
    let keeper = if surface != frame && front == surface {
        guard
    } else if front == frame {
        frame
    } else {
        return;
    };
    if GetFocus() != keeper {
        let _ = SetFocus(keeper);
    }
}

unsafe fn put(hwnd: HWND, r: &RECT, above_full: bool) {
    let level = if above_full { HWND_TOPMOST } else { HWND_TOP };
    let _ = SetWindowPos(hwnd, level, r.left, r.top, util::width(r), util::height(r), SWP_NOACTIVATE | SWP_SHOWWINDOW);
}

// ---------------------------------------------------------------------------------------------
// Geçiş.

/// `from`: başka bir ekrandan geçiliyorsa ilk çıkılan yer (dönüş oraya olur).
unsafe fn enter(id: &str, from: Option<(POINT, HWND)>) {
    let Some(s) = screens::visible().into_iter().find(|s| s.id == id && s.connected) else { return };
    let Some(vk) = key_of(id) else { return };
    // Mac'e geçilmişse önce oradan dönülür: iki ekran imleci birden tutmasın.
    control::leave(false);
    let mut back = POINT::default();
    let _ = GetCursorPos(&mut back);
    let (back, front) = from.unwrap_or((back, GetForegroundWindow()));
    ui(|u| {
        u.entered = Some(Entered { id: id.into(), frame: s.frame, vk, back, front, held: None, tapped: None, counting: false, lost: None });
    });
    sync();
    // Perde kalktıktan sonra: görüntünün penceresi artık o.
    let surface = s.surface();
    util::bring_front(surface);
    control::take_front(surface);
    // Çerçeve zaten öndeyse etkinleşme iletisi gelmez: odak görüntüye böyle geçer.
    SendMessageW(s.frame, WM_SETFOCUS, WPARAM(0), LPARAM(0));
    let mut r = RECT::default();
    let _ = GetWindowRect(surface, &mut r);
    let mut now = POINT::default();
    let _ = GetCursorPos(&mut now);
    if !util::contains(&r, now.x, now.y) {
        let _ = SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    }
    period(BUSY_MS);
    hold_cursor(&crate::frame::cage(s.frame, &r));
    note(surface, &format!("{} {}", tf("{} ekranındasınız.", "You are on {}.", &[&s.name]), how_back(vk)), 2500);
}

fn how_back(vk: u32) -> String {
    if Feature::HoldBack.on() {
        tf("Dönmek için {} tuşunu 5 sn basılı tutun ya da iki kez basın.", "Hold {} for 5 s or press it twice to come back.", &[&name(vk)])
    } else {
        tf("Dönmek için {} tuşuna basın.", "Press {} to come back.", &[&name(vk)])
    }
}

/// Bu bilgisayara döner. `restore`: imleç ve öndeki pencere geçmeden önceki hâline gelir.
pub fn leave(restore: bool) {
    let Some(e) = ui(|u| u.entered.take()) else { return };
    unsafe {
        let _ = ClipCursor(None);
        if e.counting {
            countdown::hide();
        }
        period(IDLE_MS);
        sync();
        if restore {
            let _ = SetCursorPos(e.back.x, e.back.y);
            if !e.front.is_invalid() && e.front != e.frame && IsWindow(e.front).as_bool() && IsWindowVisible(e.front).as_bool() {
                control::take_front(e.front);
            }
            if IsWindowVisible(e.frame).as_bool() {
                note(e.frame, t("Bu bilgisayardasınız.", "You are on this computer."), 1500);
            }
        }
    }
}

/// Uygulama kapanırken imleç hapsi kalmasın.
pub fn stop() {
    leave(false);
}

/// Basılı fareyle dışarı çıkılabilir (sürükleme); bırakınca imleç yeniden pencerede tutulur.
unsafe fn hold_cursor(r: &RECT) {
    if [1, 2, 4].iter().any(|b| GetAsyncKeyState(*b) < 0) {
        let _ = ClipCursor(None);
        return;
    }
    let mut now = RECT::default();
    if util::width(r) > 0 && util::height(r) > 0 && (GetClipCursor(&mut now).is_err() || now != *r) {
        let _ = ClipCursor(Some(r));
    }
}

unsafe fn pressed(vk: u32) {
    let Some(id) = ui(|u| u.keys.iter().find(|k| k.0 == vk).map(|k| k.1.clone())) else { return };
    if !entered(&id) {
        let from = ui(|u| u.entered.as_ref().map(|e| (e.back, e.front)));
        leave(false);
        enter(&id, from);
        if let Some((back, _)) = from.filter(|_| !entered(&id)) {
            // Geçilecek ekran o arada kapandı: ilk çıkılan yere dönülür.
            let _ = SetCursorPos(back.x, back.y);
        }
        return;
    }
    if !Feature::HoldBack.on() {
        leave(true);
        return;
    }
    let now = Instant::now();
    let twice = ui(|u| {
        u.entered.as_mut().is_some_and(|e| {
            e.held = Some(now);
            e.tapped.replace(now).is_some_and(|at| now.duration_since(at) < DOUBLE)
        })
    });
    if twice {
        leave(true);
    }
}

/// Geçilmişken 50 ms'de bir.
unsafe fn watch() {
    let Some((id, vk, held)) = ui(|u| u.entered.as_ref().map(|e| (e.id.clone(), e.vk, e.held))) else { return };
    let Some(s) = screens::visible().into_iter().find(|s| s.id == id && s.connected) else {
        leave(true);
        return;
    };
    let surface = s.surface();
    let front = GetForegroundWindow();
    // Kendi pencerelerimiz (panel, soru) sayılmaz; güvenli masaüstünde öndeki pencere yoktur.
    let ours = {
        let mut pid = 0;
        GetWindowThreadProcessId(front, Some(&mut pid));
        pid == std::process::id()
    };
    if front == surface || front == s.frame || front.is_invalid() {
        ui(|u| u.entered.as_mut().map(|e| e.lost = None));
    } else {
        let _ = ClipCursor(None);
        let lost = ui(|u| u.entered.as_mut().map(|e| e.lost.get_or_insert_with(Instant::now).elapsed())).unwrap_or_default();
        if !ours && lost > LOST {
            leave(false);
        }
        return;
    }
    let mut r = RECT::default();
    let _ = GetWindowRect(surface, &mut r);
    hold_cursor(&crate::frame::cage(s.frame, &r));

    let Some(at) = held else { return };
    if GetAsyncKeyState(vk as i32) >= 0 {
        let counting = ui(|u| u.entered.as_mut().is_some_and(|e| {
            e.held = None;
            std::mem::take(&mut e.counting)
        }));
        if counting {
            countdown::hide();
        } else {
            note(surface, &how_back(vk), 1800);
        }
    } else if at.elapsed() >= HOLD {
        leave(true);
    } else if at.elapsed() >= COUNT_AFTER {
        ui(|u| u.entered.as_mut().map(|e| e.counting = true));
        let left = (HOLD.saturating_sub(at.elapsed()).as_millis() as u64).div_ceil(1000);
        let part = 1.0 - at.elapsed().as_secs_f32() / HOLD.as_secs_f32();
        countdown::show(surface, &left.to_string(), t("Windows'a dönülüyor, basılı tutun", "Going to Windows, keep holding"), part);
    }
}

fn note(over: HWND, text: &str, ms: u32) {
    countdown::pill(over, text);
    let host = ui(|u| u.host);
    unsafe { SetTimer(host, TIMER_NOTE, ms, None) };
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            pressed(wp.0 as u32);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_NOTE => {
            let _ = KillTimer(hwnd, TIMER_NOTE);
            if !ui(|u| u.entered.as_ref().is_some_and(|e| e.counting)) {
                countdown::hide();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            sync();
            watch();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn guard_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
                ui(|u| u.guards.iter_mut().filter(|g| g.hwnd == hwnd).for_each(|g| g.pressed = true));
            }
            let clicked = msg != WM_MOUSEMOVE;
            let hint = ui(|u| {
                let due = clicked || u.hinted.map_or(true, |at| at.elapsed() > HINT_EVERY);
                if due {
                    u.hinted = Some(Instant::now());
                }
                due.then(|| u.guards.iter().find(|g| g.hwnd == hwnd).map(|g| (g.id.clone(), g.surface))).flatten()
            });
            if let Some((id, surface)) = hint {
                if let Some(vk) = key_of(&id) {
                    note(surface, &tf("Bu ekrana geçmek için {} tuşuna basın.", "Press {} to go to this screen.", &[&name(vk)]), 1800);
                }
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            ui(|u| u.guards.retain(|g| g.hwnd != hwnd));
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_keys_have_names_and_are_allowed() {
        for vk in KEYS {
            assert!(control::assignable(vk), "{vk:#x}");
            assert!(!name(vk).is_empty());
        }
        assert_eq!(name(0x77), "F8");
        // F12 genel kısayol olamaz; değiştirici tuşlar tek başına kaydedilemez.
        assert!(!KEYS.contains(&0x7B) && !KEYS.contains(&0xA3));
    }
}
