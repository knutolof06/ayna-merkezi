//! Uzak ekran pencerelerinin (Mac, Uzak Masaüstü, Windows) ortak köşe düğmeleri: alta al, tam ekran, kapat. Pencerenin
//! dışında, sağ üst köşesinin hemen üstünde dururlar ve görünmezler; imleç yaklaştıkça, imleçten yayılan bir ışık
//! onları karanlıktan çıkarır: ışığa yakın düğme parlak, uzaktaki soluktur.
//!
//! Dışarıda yer yoksa (pencere ekranı kaplıyor) düğmeler aynı ışıkla içeride, köşenin biraz altında belirir: uzaktaki
//! tam ekran bir pencerenin kendi kapat düğmesi tam köşededir ve üstü örtülmez. Geçiş tuşu imleci pencerede tutarken
//! düğmeler yine dışarıdadır: hapis onların hizasında bir geçit kadar açılır (`cage`).
//!
//! Düğmeler pencereye ait ayrı bir katman penceresidir: Uzak Masaüstü denetimi kendi alt pencerelerini açtığından üst
//! pencereye çizilen düğme onların altında kalırdı; fare de üst pencereye gelmediği için imleç yoklanır. Katman, imleç
//! bir düğmenin üstünde değilken tıklamayı arkasına geçirir.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hub::point;
use crate::taskbar::{fill, hex, present, round_rect_sdf, segment_sdf, Canvas};
use crate::{keyswitch, util};

const CLASS: PCWSTR = w!("iPhoneAyna.Kose");
const TIMER: usize = 1;
/// Yoklama: imleç uzaktayken, pencere gizliyken, imleç yakınlardayken ve ışık değişirken.
const POLL_MS: u32 = 60;
const IDLE_MS: u32 = 300;
const NEAR_MS: u32 = 30;
const GLOW_MS: u32 = 15;
/// Işık düğmelere bu uzaklıktan yanmaya başlar (96 DPI).
const REACH: f32 = 120.0;
/// Işığın aydınlattığı alanın yarıçapı.
const SPOT: f32 = 92.0;
/// Katmanın düğmelerin çevresinde taşıdığı ışık payı; ışık bu pay bitmeden söner.
const HALO: f32 = 52.0;
const BUTTON: f32 = 30.0;
const GAP: f32 = 8.0;
const PAD: f32 = 2.0;
/// Dışarıdayken pencereyle arası; içerideyken köşeden uzaklığı.
const AWAY: f32 = 8.0;
const TOP: f32 = 38.0;
const RIGHT: f32 = 10.0;
/// Hapisteki imleç düğmelere bu kadar yaklaşınca geçit açılır (pencereyle aradaki boşluktan biraz çok).
const PASSAGE: f32 = AWAY + 10.0;
/// Hapis 50 ms'de bir yenilenir; bu süre yenilenmediyse bitmiştir.
const CAGE_AGE: Duration = Duration::from_millis(400);
/// Işık hedefine her adımda (`GLOW_MS`) bu kadar yaklaşır: yanışı sönüşünden hızlı.
const RISE: f32 = 0.24;
const FALL: f32 = 0.13;
/// Düğme ancak bu kadar aydınlanınca tıklanır: önünden geçen imleç bir şeye basmasın.
const CLICKABLE: f32 = 0.45;
const WARM: [f32; 3] = [1.0, 0.95, 0.84];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    /// Uzaktaki sıradaki monitör.
    Screen,
    /// Uzakta yalnız izlenen monitör kalsın ya da hepsi geri gelsin.
    Only,
    Hide,
    Full,
    Close,
}

/// Pencerenin verdiği bilgiler ve düğmelerin işi. Durum ödünç alınmadan çağrılır.
#[derive(Clone, Copy)]
pub struct Hooks {
    /// Düğmeler şu an çıkabilir mi (ör. oyun fareyi kilitlemedi).
    pub allowed: fn(HWND) -> bool,
    /// İmlecin altındaki ikinci pencere, bu ekranın ayrı tam ekran penceresi mi (Uzak Masaüstü denetimi).
    pub other: unsafe fn(HWND, HWND) -> bool,
    /// Tam ekranda mı; tam ekran yapılamıyorsa `None` (düğme çıkmaz).
    pub full: fn(HWND) -> Option<bool>,
    /// Uzakta izlenen monitörün sırası (1'den); tek monitör varsa `None` (düğme çıkmaz).
    pub screen: fn(HWND) -> Option<u8>,
    /// Uzakta yalnız izlenen monitör mü açık; değiştirilemiyorsa `None` (düğme çıkmaz).
    pub only: fn(HWND) -> Option<bool>,
    pub act: unsafe fn(HWND, Btn),
}

/// Çıkan düğmeleri belirleyen durum.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Set {
    full: Option<bool>,
    screen: Option<u8>,
    only: Option<bool>,
}

/// Ayrı bir tam ekran penceresi olmayanlar için.
pub unsafe fn no_other(_: HWND, _: HWND) -> bool {
    false
}

struct Corner {
    hwnd: HWND,
    frame: HWND,
    hooks: Hooks,
    /// Düğmelerin ait olduğu pencere: ekranın kendisi ya da denetimin tam ekranı.
    surface: HWND,
    /// Işığın şiddeti (0 karanlık).
    level: f32,
    visible: bool,
    /// Katman şu an tıklamayı arkasına geçiriyor.
    passing: bool,
    /// Düğmelerin dışarıdaki yeri; içerideyse yok.
    bar: Option<RECT>,
    set: Set,
    vertical: bool,
    hover: Option<Btn>,
    pressed: Option<Btn>,
    period: u32,
    drawn: Option<Drawn>,
}

#[derive(Clone, Copy, PartialEq)]
struct Drawn {
    x: i32,
    y: i32,
    scale: f32,
    set: Set,
    vertical: bool,
    /// Işığın (imlecin) katmandaki yeri.
    light: (i32, i32),
    level: f32,
    hover: Option<Btn>,
    pressed: Option<Btn>,
    /// Düğmelerin arası da fareyi tutar (görünmeden).
    solid: bool,
}

thread_local! {
    /// İmlecin içinde tutulduğu ekran penceresi ve hapsin en son yenilendiği an.
    static CAGED: Cell<Option<(isize, Instant)>> = const { Cell::new(None) };
    static CORNERS: RefCell<Vec<Corner>> = const { RefCell::new(Vec::new()) };
}

fn with<R>(hwnd: HWND, f: impl FnOnce(&mut Corner) -> R) -> Option<R> {
    CORNERS.with(|c| c.try_borrow_mut().ok().and_then(|mut v| v.iter_mut().find(|x| x.hwnd == hwnd).map(f)))
}

// ---------------------------------------------------------------------------------------------
// Saf hesaplar.

fn buttons(set: Set) -> Vec<Btn> {
    let all = [(Btn::Screen, set.screen.is_some()), (Btn::Only, set.only.is_some()), (Btn::Hide, true), (Btn::Full, set.full.is_some()), (Btn::Close, true)];
    all.into_iter().filter(|b| b.1).map(|b| b.0).collect()
}

/// Düğme şeridinin boyutu ve düğmelerin merkezleri (şeridin sol üstüne göre).
fn layout(set: Set, s: f32, vertical: bool) -> (i32, i32, Vec<(Btn, f32, f32)>) {
    let mut list = buttons(set);
    if vertical {
        // Yan kenarda kapat en üstte: köşeye en yakın.
        list.reverse();
    }
    let n = list.len() as f32;
    let long = ((2.0 * PAD + n * BUTTON + (n - 1.0) * GAP) * s).ceil() as i32;
    let short = ((2.0 * PAD + BUTTON) * s).ceil() as i32;
    let along = |i: usize| (PAD + BUTTON / 2.0 + i as f32 * (BUTTON + GAP)) * s;
    let across = (PAD + BUTTON / 2.0) * s;
    let at = list.into_iter().enumerate().map(|(i, b)| if vertical { (b, across, along(i)) } else { (b, along(i), across) }).collect();
    if vertical {
        (short, long, at)
    } else {
        (long, short, at)
    }
}

/// Şeritteki nokta bir düğmenin üstünde mi.
fn button_at(set: Set, s: f32, vertical: bool, x: f32, y: f32) -> Option<Btn> {
    layout(set, s, vertical).2.into_iter().find(|(_, cx, cy)| (x - cx).hypot(y - cy) <= BUTTON / 2.0 * s).map(|(b, _, _)| b)
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Place {
    bar: RECT,
    vertical: bool,
    inside: bool,
}

/// Düğmelerin yeri (ekran koordinatı): pencerenin üstünde, sığmazsa sağında, o da olmazsa içeride köşenin altında.
/// `room`: imlecin gidebildiği alan (monitör; imleç pencerede tutuluyorsa o pencere).
fn place(r: &RECT, room: &RECT, set: Set, s: f32, outside: bool) -> Place {
    let away = (AWAY * s) as i32;
    let at = |x: i32, y: i32, w: i32, h: i32| RECT { left: x, top: y, right: x + w, bottom: y + h };
    let fits = |b: &RECT| b.left >= room.left && b.top >= room.top && b.right <= room.right && b.bottom <= room.bottom;
    let (w, h, _) = layout(set, s, false);
    if outside {
        let above = at((r.right - w).max(room.left), r.top - away - h, w, h);
        if fits(&above) {
            return Place { bar: above, vertical: false, inside: false };
        }
        let (vw, vh, _) = layout(set, s, true);
        let beside = at(r.right + away, r.top.max(room.top), vw, vh);
        if fits(&beside) {
            return Place { bar: beside, vertical: true, inside: false };
        }
    }
    Place { bar: at((r.right - (RIGHT * s) as i32 - w).max(r.left), r.top + (TOP * s) as i32, w, h), vertical: false, inside: true }
}

/// Noktanın dikdörtgene uzaklığı (içindeyse 0).
fn distance(r: &RECT, x: i32, y: i32) -> f32 {
    let dx = (r.left - x).max(x - r.right).max(0) as f32;
    let dy = (r.top - y).max(y - r.bottom).max(0) as f32;
    dx.hypot(dy)
}

/// Işığın `d` uzaklıktaki şiddeti: merkezde 1, `reach`'te 0, arada yumuşak.
fn glow(d: f32, reach: f32) -> f32 {
    let t = (1.0 - d / reach).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ease(level: f32, target: f32) -> f32 {
    let next = level + (target - level) * if target > level { RISE } else { FALL };
    if (next - target).abs() < 0.012 {
        target
    } else {
        next
    }
}

/// Tam ekran penceresinin `monitor`'e düşen bölümü (tek monitördeyse kendisi).
fn on_monitor(r: RECT, monitor: &RECT) -> RECT {
    let c = common(&r, monitor);
    if c.right > c.left && c.bottom > c.top {
        c
    } else {
        r
    }
}

/// Penceresinde (`base`) tutulan imlecin gidebileceği alan: düğmelere yaklaşınca onlara uzanan bir geçit eklenir,
/// geçitteyken alan düğmelerin genişliğine daralır (yanlardaki başka pencerelere kaçılmasın).
fn passage(base: &RECT, bar: &RECT, at: (i32, i32), s: f32) -> RECT {
    if distance(bar, at.0, at.1) > PASSAGE * s {
        return *base;
    }
    let all = RECT { left: base.left.min(bar.left), top: base.top.min(bar.top), right: base.right.max(bar.right), bottom: base.bottom.max(bar.bottom) };
    if util::contains(base, at.0, at.1) {
        all
    } else if bar.bottom <= base.top {
        RECT { left: bar.left, ..all }
    } else {
        RECT { top: bar.top, bottom: bar.bottom, ..all }
    }
}

fn common(a: &RECT, b: &RECT) -> RECT {
    RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) }
}

// ---------------------------------------------------------------------------------------------
// Pencere.

/// Pencereye köşe düğmeleri takar. Katman pencereye ait olduğundan onunla birlikte yok olur.
pub fn attach(frame: HWND, hooks: Hooks) {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let Ok(hwnd) = CreateWindowExW(style, CLASS, w!(""), WS_POPUP, 0, 0, 1, 1, frame, HMENU::default(), instance, None) else {
            util::log("Köşe düğmeleri oluşturulamadı.");
            return;
        };
        CORNERS.with(|c| {
            c.borrow_mut().push(Corner {
                hwnd,
                frame,
                hooks,
                surface: frame,
                level: 0.0,
                visible: false,
                passing: true,
                bar: None,
                set: Set::default(),
                vertical: false,
                hover: None,
                pressed: None,
                period: IDLE_MS,
                drawn: None,
            })
        });
        SetTimer(hwnd, TIMER, IDLE_MS, None);
    }
}

/// Köşe düğmeleri takılı bir ekran penceresi mi.
pub fn is_frame(hwnd: HWND) -> bool {
    CORNERS.with(|c| c.try_borrow().is_ok_and(|v| v.iter().any(|x| x.frame == hwnd)))
}

/// Geçiş tuşu imleci `frame`'de (`base` dikdörtgeninde) tutuyor: kurulacak hapis. Her yenilemede çağrılır.
pub fn cage(frame: HWND, base: &RECT) -> RECT {
    CAGED.with(|c| c.set(Some((frame.0 as isize, Instant::now()))));
    way(frame, base)
}

/// İmlecin o anda gidebileceği alan (`cage`); hapsi yenilemez.
pub fn way(frame: HWND, base: &RECT) -> RECT {
    let bar = CORNERS.with(|c| c.try_borrow().ok().and_then(|v| v.iter().find(|x| x.frame == frame).and_then(|x| x.bar)));
    let mut pt = POINT::default();
    match bar {
        Some(bar) if unsafe { GetCursorPos(&mut pt) }.is_ok() => passage(base, &bar, (pt.x, pt.y), util::scale(frame)),
        _ => *base,
    }
}

fn caged(frame: HWND) -> bool {
    CAGED.with(|c| c.get()).is_some_and(|(f, at)| f == frame.0 as isize && at.elapsed() < CAGE_AGE)
}

/// Düğmeleri hemen gizler (pencere gizlenirken yoklama beklenmesin).
pub fn dismiss(frame: HWND) {
    let hwnd = CORNERS.with(|c| c.try_borrow().ok().and_then(|v| v.iter().find(|x| x.frame == frame).map(|x| x.hwnd)));
    if let Some(hwnd) = hwnd {
        unsafe { vanish(hwnd) };
    }
}

unsafe fn vanish(hwnd: HWND) {
    let was = with(hwnd, |c| {
        c.level = 0.0;
        c.hover = None;
        c.pressed = None;
        c.drawn = None;
        let raised = std::mem::replace(&mut c.surface, c.frame) != c.frame;
        std::mem::take(&mut c.visible).then_some(raised)
    })
    .flatten();
    if let Some(raised) = was {
        let _ = ShowWindow(hwnd, SW_HIDE);
        if raised {
            let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

fn set_period(hwnd: HWND, ms: u32) {
    if with(hwnd, |c| std::mem::replace(&mut c.period, ms) != ms) == Some(true) {
        unsafe { SetTimer(hwnd, TIMER, ms, None) };
    }
}

/// Katman yalnız imleç bir düğmenin üstündeyken fareyi alır; ışığı tıklamayı arkasına geçirir.
unsafe fn pass_through(hwnd: HWND, on: bool) {
    if with(hwnd, |c| std::mem::replace(&mut c.passing, on) != on) == Some(true) {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let bit = WS_EX_TRANSPARENT.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, if on { style | bit } else { style & !bit });
    }
}

unsafe fn monitor_rect(m: HMONITOR) -> RECT {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(m, &mut info);
    info.rcMonitor
}

unsafe fn tick(hwnd: HWND) {
    let Some((frame, hooks, shown, kept, mut set, pressed)) = with(hwnd, |c| (c.frame, c.hooks, c.visible, c.surface, c.set, c.pressed)) else { return };
    if !IsWindowVisible(frame).as_bool() || IsIconic(frame).as_bool() {
        if shown {
            vanish(hwnd);
        }
        set_period(hwnd, IDLE_MS);
        return;
    }
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let root = GetAncestor(WindowFromPoint(pt), GA_ROOT);
    // İmlecin altındaki: bu düğmeler, ekranın penceresi (ya da geçiş tuşunun onu örten perdesi), denetimin tam ekranı
    // ya da başka bir şey.
    let (surface, on_it) = if root == hwnd && shown {
        (kept, true)
    } else if let Some((_, under)) = keyswitch::guarded(root).filter(|g| g.0 == frame) {
        (under, true)
    } else if root == frame {
        (frame, true)
    } else if !root.is_invalid() && (hooks.other)(frame, root) {
        (root, true)
    } else {
        (frame, false)
    };
    let mut r = RECT::default();
    if (shown && surface != kept) || !IsWindowVisible(surface).as_bool() || GetWindowRect(surface, &mut r).is_err() {
        // Denetimin tam ekranı açıldı ya da kapandı: düğmeler eski yerinde kalmasın, yenisinde baştan belirsin.
        vanish(hwnd);
        return;
    }
    let s = util::scale(frame);
    let own = surface == frame;
    let mut room = monitor_rect(MonitorFromWindow(frame, MONITOR_DEFAULTTONEAREST));
    if !own {
        // Birden çok monitöre yayılan tam ekranda imlecin monitörü.
        r = on_monitor(r, &monitor_rect(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)));
    }
    // İmleci başka bir şey (oyun) bir alanda tutuyorsa oranın dışındaki düğmeye ulaşılamaz: içeride çıkarlar.
    // Geçiş tuşunun hapsi düğmelere geçit verir (`cage`).
    let caged = caged(frame);
    let mut clip = RECT::default();
    if !caged && GetClipCursor(&mut clip).is_ok() {
        room = common(&room, &clip);
    }
    let held = [1, 2, 4].iter().any(|b| GetAsyncKeyState(*b) < 0);
    let reach = REACH * s;
    let wanted = |p: &Place| pressed.is_some() || ((!p.inside || on_it) && !held && distance(&p.bar, pt.x, pt.y) < reach);
    let mut p = place(&r, &room, set, s, own);
    let allowed = (shown || wanted(&p)) && (hooks.allowed)(frame);
    if allowed {
        // Düğme sayısı yalnız gerekince sorulur: Uzak Masaüstü'nde denetime bir çağrı demek.
        set = Set { full: (hooks.full)(frame), screen: (hooks.screen)(frame), only: (hooks.only)(frame) };
        p = place(&r, &room, set, s, own);
    }
    let near = distance(&p.bar, pt.x, pt.y);
    let target = if !allowed || !wanted(&p) {
        0.0
    } else if pressed.is_some() {
        1.0
    } else {
        glow(near, reach)
    };
    let Some((level, hover)) = with(hwnd, |c| {
        c.surface = surface;
        c.level = ease(c.level, target);
        c.set = set;
        c.vertical = p.vertical;
        c.bar = (!p.inside).then_some(p.bar);
        let on = button_at(set, s, p.vertical, (pt.x - p.bar.left) as f32 + 0.5, (pt.y - p.bar.top) as f32 + 0.5);
        c.hover = on.filter(|_| c.level >= CLICKABLE && target > 0.0);
        (c.level, c.hover)
    }) else {
        return;
    };
    if level <= 0.0 {
        if shown {
            vanish(hwnd);
        }
        set_period(hwnd, if near < 3.0 * reach { NEAR_MS } else { POLL_MS });
        return;
    }
    // Geçitteyken düğmelerin arasına düşen tıklama arkadaki uygulamaya gitmesin.
    let solid = caged && !p.inside;
    pass_through(hwnd, hover.is_none() && pressed.is_none() && !(solid && near <= PASSAGE * s));
    let halo = (HALO * s) as i32;
    let now = Drawn {
        x: p.bar.left - halo,
        y: p.bar.top - halo,
        scale: s,
        set,
        vertical: p.vertical,
        light: (pt.x - p.bar.left + halo, pt.y - p.bar.top + halo),
        level,
        hover,
        pressed,
        solid,
    };
    let Some((changed, first)) = with(hwnd, |c| (c.drawn.replace(now) != Some(now), !std::mem::replace(&mut c.visible, true))) else { return };
    if changed {
        let (w, h) = (util::width(&p.bar) + 2 * halo, util::height(&p.bar) + 2 * halo);
        present(hwnd, now.x, now.y, w, h, &render(&now, w, h));
    }
    if first {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        let _ = if !own {
            // Denetimin tam ekranı ayrı bir pencere: düğmeler onun üstüne çıkar.
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags)
        } else if p.inside {
            SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, flags)
        } else {
            // Dışarıda: ekranın penceresiyle aynı sırada kalır, önündeki başka pencereleri örtmez.
            SetWindowPos(hwnd, HWND::default(), 0, 0, 0, 0, flags | SWP_NOZORDER)
        };
    }
    // İmleç duruyor ve ışık oturdu: seyrek bakılır.
    set_period(hwnd, if changed { GLOW_MS } else { NEAR_MS });
}

/// Yedi parçalı rakam (merkeze göre; `w`, `h` yarı boyut).
fn digit_sdf(n: u8, x: f32, y: f32, w: f32, h: f32) -> f32 {
    // Üst, sağ üst, sağ alt, alt, sol alt, sol üst, orta.
    const PARTS: [u8; 10] = [0b0111111, 0b0000110, 0b1011011, 0b1001111, 0b1100110, 0b1101101, 0b1111101, 0b0000111, 0b1111111, 0b1101111];
    let lines = [((-w, -h), (w, -h)), ((w, -h), (w, 0.0)), ((w, 0.0), (w, h)), ((-w, h), (w, h)), ((-w, 0.0), (-w, h)), ((-w, -h), (-w, 0.0)), ((-w, 0.0), (w, 0.0))];
    let on = PARTS.get(n as usize).copied().unwrap_or(0);
    // 1 ortalanır.
    let x = if n == 1 { x + w } else { x };
    lines.iter().enumerate().filter(|(i, _)| on & (1 << i) != 0).map(|(_, (a, b))| segment_sdf(x, y, *a, *b)).fold(f32::MAX, f32::min)
}

/// Katmanın resmi: ışık ve aydınlattığı düğmeler.
fn render(d: &Drawn, w: i32, h: i32) -> Vec<u32> {
    let s = d.scale;
    let mut c = Canvas::new(w.max(1) as usize, h.max(1) as usize);
    let white = [1.0, 1.0, 1.0];
    let halo = (HALO * s).floor();
    let (lx, ly) = (d.light.0 as f32 + 0.5, d.light.1 as f32 + 0.5);
    let spot = SPOT * s;
    let all = layout(d.set, s, d.vertical).2;
    let (first, last) = (all[0], all[all.len() - 1]);
    let (first, last) = ((first.1 + halo, first.2 + halo), (last.1 + halo, last.2 + halo));
    // Düğme dizisinin yuvarlak uçlu çerçevesine uzaklık.
    let off = |x: f32, y: f32| (segment_sdf(x, y, first, last) - BUTTON / 2.0 * s).max(0.0);
    // Işığın kendisi: imlecin çevresinde belli belirsiz. Düğmelerden uzaklaştıkça yuvarlak biçimde söner; katmanın
    // dikdörtgeni hiçbir yerde belli olmaz.
    c.draw(WARM, 0.12 * d.level, |x, y| glow((x - lx).hypot(y - ly), spot * 0.8) * glow(off(x, y), halo - 2.0 * s));
    if d.solid {
        // Göze görünmez (1/255), ama fareyi tutar.
        c.draw([0.0; 3], 0.0041, |x, y| if off(x, y) <= (PASSAGE + PAD) * s { 1.0 } else { 0.0 });
    }
    for (b, bx, by) in all {
        let (cx, cy) = (bx + halo, by + halo);
        let hot = d.hover == Some(b);
        // Noktanın aydınlığı: üstünde durulan düğme tümüyle, ötekiler ışığa uzaklıklarınca.
        let lit = |x: f32, y: f32| d.level * if hot { 1.0 } else { 0.16 + 0.84 * glow((x - lx).hypot(y - ly), spot) };
        let ground = match (b, hot) {
            (Btn::Close, true) => hex(0xD92B2B),
            (_, true) => hex(0x4A4A4E),
            _ => hex(0x1C1C1E),
        };
        let r = (BUTTON / 2.0 - 1.0) * s * if d.pressed == Some(b) { 0.93 } else { 1.0 };
        let area = [cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0];
        c.draw_in(area, ground, 0.9, |x, y| fill((x - cx).hypot(y - cy) - r) * lit(x, y));
        // Yüzeye vuran ışık ve ışığa bakan kenarın parlaması.
        c.draw_in(area, WARM, 0.2, |x, y| fill((x - cx).hypot(y - cy) - r) * d.level * glow((x - lx).hypot(y - ly), spot * 0.55));
        let (tx, ty) = (lx - cx, ly - cy);
        let far = tx.hypot(ty).max(0.001);
        let rim = 1.2 * s.max(1.0);
        c.draw_in(area, WARM, 1.0, |x, y| {
            let q = (x - cx).hypot(y - cy);
            let facing = if far < r { 0.6 } else { (((x - cx) * tx + (y - cy) * ty) / (q.max(0.001) * far)).max(0.0) };
            (0.5 - ((q - r + rim / 2.0).abs() - rim / 2.0)).clamp(0.0, 1.0) * lit(x, y) * (0.14 + 0.66 * facing * facing)
        });
        let line = 1.5 * s;
        let k = 4.4 * s;
        let glyph = |x: f32, y: f32| match b {
            Btn::Screen => {
                // Monitör, ayağı ve içinde sırası.
                let case = round_rect_sdf(x, y, cx, cy - 1.2 * s, 8.0 * s, 6.2 * s, 1.6 * s).abs() - line * 0.4;
                let foot = segment_sdf(x, y, (cx - 3.4 * s, cy + 7.8 * s), (cx + 3.4 * s, cy + 7.8 * s)) - line * 0.4;
                fill(case.min(foot).min(digit_sdf(d.set.screen.unwrap_or(0), x - cx, y - cy + 1.2 * s, 1.7 * s, 3.1 * s) - line * 0.36))
            }
            Btn::Only => {
                // Ortada izlenen monitör; yanlardaki çizgiler ötekiler, kapalılarsa yoklar ve ortadaki dolu.
                let alone = d.set.only == Some(true);
                let case = round_rect_sdf(x, y, cx, cy, 5.0 * s, 4.4 * s, 1.4 * s);
                let side = |at: f32| segment_sdf(x, y, (cx + at, cy - 3.0 * s), (cx + at, cy + 3.0 * s)) - line * 0.45;
                fill(if alone { case } else { (case.abs() - line * 0.4).min(side(-8.4 * s)).min(side(8.4 * s)) })
            }
            Btn::Hide => fill(segment_sdf(x, y, (cx - 5.0 * s, cy), (cx + 5.0 * s, cy)) - line / 2.0),
            Btn::Close => {
                let (p, q) = (segment_sdf(x, y, (cx - k, cy - k), (cx + k, cy + k)), segment_sdf(x, y, (cx - k, cy + k), (cx + k, cy - k)));
                fill(p.min(q) - line / 2.0)
            }
            Btn::Full if d.set.full == Some(true) => {
                // Pencereye dön: öndeki küçük kare ve arkasındakinin görünen iki kenarı.
                let (k, o) = (3.6 * s, 1.6 * s);
                let front = fill(round_rect_sdf(x, y, cx - o, cy + o, k, k, 1.0 * s).abs() - line * 0.45);
                let (left, top) = (cx - o - k + 3.0 * s, cy - k - o);
                let (right, bottom) = (cx + k + o, cy + k - o - 1.4 * s);
                front.max(fill(segment_sdf(x, y, (left, top), (right, top)).min(segment_sdf(x, y, (right, top), (right, bottom))) - line * 0.45))
            }
            Btn::Full => fill(round_rect_sdf(x, y, cx, cy, 4.8 * s, 4.8 * s, 1.2 * s).abs() - line / 2.0),
        };
        c.draw_in(area, white, 1.0, |x, y| glyph(x, y) * lit(x, y));
    }
    c.to_premultiplied_bgra()
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let at = || {
        let (x, y) = point(lp);
        with(hwnd, |c| {
            let s = util::scale(c.frame);
            let halo = (HALO * s) as i32;
            button_at(c.set, s, c.vertical, (x - halo) as f32 + 0.5, (y - halo) as f32 + 0.5)
        })
        .flatten()
    };
    match msg {
        WM_TIMER => {
            tick(hwnd);
            LRESULT(0)
        }
        // Tıklama odağı uzak ekrandan almasın.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            let b = at().filter(|_| with(hwnd, |c| c.level >= CLICKABLE) == Some(true));
            with(hwnd, |c| c.pressed = b);
            if b.is_some() {
                SetCapture(hwnd);
            }
            tick(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let pressed = with(hwnd, |c| c.pressed.take()).flatten();
            let _ = ReleaseCapture();
            let now = at();
            if let Some(b) = pressed.filter(|_| pressed == now) {
                let target = with(hwnd, |c| (c.frame, c.hooks));
                // Monitör değiştirirken düğmeler yerinde kalır: art arda basılabilir.
                if b != Btn::Screen {
                    vanish(hwnd);
                }
                if let Some((frame, hooks)) = target {
                    (hooks.act)(frame, b);
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with(hwnd, |c| c.pressed = None);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let _ = KillTimer(hwnd, TIMER);
            CORNERS.with(|c| {
                if let Ok(mut v) = c.try_borrow_mut() {
                    v.retain(|x| x.hwnd != hwnd);
                }
            });
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THREE: Set = Set { full: Some(false), screen: None, only: None };
    const MONITOR: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };

    fn apart(a: &RECT, b: &RECT) -> bool {
        a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top
    }

    #[test]
    fn buttons_sit_outside_the_screen_when_there_is_room() {
        for s in [1.0f32, 1.25, 1.5, 2.0] {
            let r = RECT { left: 300, top: 200, right: 1500, bottom: 1030 };
            let p = place(&r, &MONITOR, THREE, s, true);
            assert!(!p.inside && !p.vertical && apart(&p.bar, &r));
            // Sağ kenarla hizalı, hemen üstünde.
            assert_eq!(p.bar.right, r.right);
            assert!(r.top - p.bar.bottom >= 0 && r.top - p.bar.bottom <= (AWAY * s).ceil() as i32);
            // Üstte yer yoksa sağda, dikey.
            let tall = RECT { left: 300, top: 10, right: 1500, bottom: 1030 };
            let p = place(&tall, &MONITOR, THREE, s, true);
            assert!(!p.inside && p.vertical && apart(&p.bar, &tall));
        }
    }

    #[test]
    fn a_screen_that_fills_the_monitor_keeps_them_inside() {
        for s in [1.0f32, 1.5, 2.0] {
            let p = place(&MONITOR, &MONITOR, Set { full: Some(true), screen: Some(2), only: Some(false) }, s, true);
            assert!(p.inside && !apart(&p.bar, &MONITOR));
            // Uzaktaki tam ekran pencerenin başlık düğmeleri (32 birim) örtülmez.
            assert!(p.bar.top >= (32.0 * s) as i32);
        }
        // Geçiş tuşuyla imleç pencerede tutuluyor: dışarıya gidemez, düğmeler içeride.
        let r = RECT { left: 300, top: 200, right: 1500, bottom: 1030 };
        assert!(place(&r, &r, THREE, 1.0, true).inside);
        // Denetimin ayrı tam ekranında hep içeride.
        assert!(place(&r, &MONITOR, Set::default(), 1.0, false).inside);
    }

    #[test]
    fn a_held_pointer_can_reach_the_buttons() {
        for s in [1.0f32, 2.0] {
            let r = RECT { left: 300, top: 200, right: 1500, bottom: 1030 };
            let bar = place(&r, &MONITOR, THREE, s, true).bar;
            let mid = (bar.left + bar.right) / 2;
            // Uzaktayken hapis penceredir; üst kenarda düğmelerin altındayken geçit açılır.
            assert_eq!(passage(&r, &bar, (800, 600), s), r);
            assert_eq!(passage(&r, &bar, (bar.left - (40.0 * s) as i32, r.top), s), r);
            let open = passage(&r, &bar, (mid, r.top), s);
            assert_eq!((open.left, open.top, open.right, open.bottom), (r.left, bar.top, r.right, r.bottom));
            // Geçitte yanlara kaçılmaz, pencereye dönülür.
            let way = passage(&r, &bar, (mid, r.top - 3), s);
            assert_eq!((way.left, way.top, way.right, way.bottom), (bar.left, bar.top, r.right, r.bottom));
            assert_eq!(passage(&r, &bar, (mid, bar.top), s), way);
            // Başka yerde (sürükleme dışarıda bitti): pencereye çekilir.
            assert_eq!(passage(&r, &bar, (100, 100), s), r);
            // Düğmeler yandayken geçit de yana.
            let tall = RECT { left: 300, top: 10, right: 1500, bottom: 1030 };
            let bar = place(&tall, &MONITOR, THREE, s, true).bar;
            let way = passage(&tall, &bar, (tall.right + 2, bar.top + 20), s);
            assert_eq!((way.left, way.top, way.right, way.bottom), (tall.left, bar.top, bar.right, bar.bottom));
        }
    }

    /// Işık katmanın kenarına varmadan söner: dikdörtgeni belli olmaz.
    #[test]
    fn the_light_has_no_square_edge() {
        for s in [1.0f32, 1.5, 2.0] {
            let halo = (HALO * s) as i32;
            for vertical in [false, true] {
                let (bw, bh, _) = layout(THREE, s, vertical);
                let (w, h) = (bw + 2 * halo, bh + 2 * halo);
                for light in [(0, h), (w / 2, h), (w / 2, h / 2), (w, 0), (-20, h / 2)] {
                    let d = Drawn { x: 0, y: 0, scale: s, set: THREE, vertical, light, level: 1.0, hover: None, pressed: None, solid: true };
                    let px = render(&d, w, h);
                    let alpha = |x: i32, y: i32| px[(y * w + x) as usize] >> 24;
                    for x in 0..w {
                        assert_eq!((alpha(x, 0), alpha(x, h - 1)), (0, 0), "{s} {light:?}");
                    }
                    for y in 0..h {
                        assert_eq!((alpha(0, y), alpha(w - 1, y)), (0, 0), "{s} {light:?}");
                        // Düğmelerin dışında komşu pikseller arasında basamak yok.
                        for x in 1..w {
                            if x < halo - 2 || y < halo - 2 {
                                assert!(alpha(x, y).abs_diff(alpha(x - 1, y)) <= 2, "{s} {light:?} {x},{y}");
                            }
                        }
                    }
                    // Düğmelerin arası fareyi tutar.
                    assert!(alpha(w / 2, halo - 1) >= 1);
                }
            }
        }
    }

    #[test]
    fn light_fades_with_distance_and_settles() {
        assert_eq!(glow(0.0, 100.0), 1.0);
        assert_eq!(glow(100.0, 100.0), 0.0);
        assert_eq!(glow(500.0, 100.0), 0.0);
        let mut last = 2.0;
        for d in 0..=100 {
            let g = glow(d as f32, 100.0);
            assert!(g <= last);
            last = g;
        }
        // Önünden geçen imleç düğmeyi tıklanır hâle getirmez; ışık yanar ve tümüyle söner (sonsuza dek çizilmesin).
        let mut level = 0.0;
        for _ in 0..2 {
            level = ease(level, 1.0);
        }
        assert!(level > 0.0 && level < CLICKABLE);
        for _ in 0..60 {
            level = ease(level, 1.0);
        }
        assert_eq!(level, 1.0);
        for _ in 0..80 {
            level = ease(level, 0.0);
        }
        assert_eq!(level, 0.0);
        let r = RECT { left: 10, top: 10, right: 20, bottom: 20 };
        assert_eq!(distance(&r, 15, 15), 0.0);
        assert_eq!(distance(&r, 23, 24), 5.0);
    }

    #[test]
    fn a_spanning_screen_uses_the_monitor_under_the_pointer() {
        let all = RECT { left: 0, top: -200, right: 4480, bottom: 1440 };
        let left = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };
        assert_eq!(on_monitor(all, &left), left);
        assert_eq!(on_monitor(left, &left), left);
        // Kesişmiyorsa pencere olduğu gibi.
        assert_eq!(on_monitor(left, &RECT { left: 5000, top: 0, right: 6000, bottom: 900 }), left);
    }

    #[test]
    fn hits_the_drawn_buttons() {
        for vertical in [false, true] {
            for set in [Set::default(), THREE, Set { full: Some(true), screen: Some(3), only: None }, Set { full: Some(true), screen: None, only: Some(true) }] {
                let (w, h, list) = layout(set, 1.5, vertical);
                assert_eq!(list.len(), 2 + usize::from(set.full.is_some()) + usize::from(set.screen.is_some()) + usize::from(set.only.is_some()));
                for (b, cx, cy) in list {
                    assert_eq!(button_at(set, 1.5, vertical, cx, cy), Some(b));
                    assert!(cx > 0.0 && cy > 0.0 && cx < w as f32 && cy < h as f32);
                }
                assert_eq!(button_at(set, 1.5, vertical, 0.0, 0.0), None);
            }
        }
    }

    /// Elle: `AYNA_ONIZLEME=<klasör> cargo test --release --locked corner_preview -- --ignored --nocapture`. İmleç
    /// düğmelere yaklaşırken katmanın kareleri ham BGRA olarak yazılır; ekranda bir şey açılmaz.
    #[test]
    #[ignore]
    fn corner_preview() {
        let dir = std::path::PathBuf::from(std::env::var("AYNA_ONIZLEME").expect("AYNA_ONIZLEME"));
        let s = 2.0;
        let halo = (HALO * s) as i32;
        // AYNA_YALNIZ varsa öteki monitörler kapalıyken.
        let alone = std::env::var("AYNA_YALNIZ").is_ok();
        let set = Set { full: Some(false), screen: (!alone).then_some(2), only: Some(alone) };
        let (bw, bh, at) = layout(set, s, false);
        let (w, h) = (bw + 2 * halo, bh + 2 * halo);
        let bar = RECT { left: halo, top: halo, right: halo + bw, bottom: halo + bh };
        let close = at.iter().find(|b| b.0 == Btn::Close).unwrap();
        let spots = [(-90, h + 30), (-40, h - 30), (30, h - 40), (halo + bw / 3, halo + bh + 30), (close.1 as i32 + halo, close.2 as i32 + halo)];
        for (n, light) in spots.into_iter().enumerate() {
            let level = glow(distance(&bar, light.0, light.1), REACH * s);
            let hover = button_at(set, s, false, (light.0 - halo) as f32, (light.1 - halo) as f32);
            let d = Drawn { x: 0, y: 0, scale: s, set, vertical: false, light, level, hover, pressed: None, solid: false };
            let began = std::time::Instant::now();
            let px = render(&d, w, h);
            println!("{n}: ışık {light:?}, şiddet {level:.2}, {hover:?}, çizim {:?}", began.elapsed());
            let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
            std::fs::write(dir.join(format!("isik_{n}_{w}x{h}_{}_{}.raw", light.0, light.1)), bytes).unwrap();
        }
    }
}
