//! Uzak ekran pencerelerinin (Mac, Uzak Masaüstü, Windows) ortak köşe düğmeleri: imleç pencerenin sağ üst köşesine
//! gelince beliren yuvarlak düğmeler (alta al, tam ekran, kapat). Ayrı, sahipli bir katman penceresidir: Uzak Masaüstü
//! denetimi kendi alt pencerelerini açtığından üst pencereye çizilen düğme onların altında kalırdı; fare de üst
//! pencereye gelmediği için imleç yoklanır. Düğmeler köşenin biraz altında durur: uzaktaki tam ekran bir pencerenin
//! kendi kapat düğmesi tam köşededir ve üstü örtülmez.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hub::{point, WM_MOUSELEAVE};
use crate::taskbar::{fill, hex, present, round_rect_sdf, segment_sdf, stroke, Canvas};
use crate::{keyswitch, util};

const CLASS: PCWSTR = w!("iPhoneAyna.Kose");
const TIMER: usize = 1;
/// Yoklama: pencere görünürken, gizliyken ve belirme sürerken.
const POLL_MS: u32 = 60;
const IDLE_MS: u32 = 300;
const FADE_MS: u32 = 15;
/// Köşedeki duyarlı alan ve düğmelerin köşeden uzaklığı (96 DPI).
const ZONE: (f32, f32) = (150.0, 36.0);
const TOP: f32 = 38.0;
const RIGHT: f32 = 10.0;
const BUTTON: f32 = 30.0;
const GAP: f32 = 8.0;
const PAD: f32 = 2.0;
/// Köşeden geçip giden imleç düğmeleri açmaz; ayrılınca biraz beklenir.
const DWELL: Duration = Duration::from_millis(120);
const LINGER: Duration = Duration::from_millis(900);
/// Belirme adımı (her `FADE_MS`'de).
const STEP: f32 = 0.14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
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
    pub act: unsafe fn(HWND, Btn),
}

/// Ayrı bir tam ekran penceresi olmayanlar için.
pub unsafe fn no_other(_: HWND, _: HWND) -> bool {
    false
}

struct Corner {
    hwnd: HWND,
    frame: HWND,
    hooks: Hooks,
    /// Üstünde durulan pencere: ekranın kendisi ya da denetimin tam ekranı.
    surface: HWND,
    /// Köşenin ait olduğu monitör: birden çok monitöre yayılan tam ekranda imlecinki.
    area: RECT,
    dwell: Dwell,
    alpha: f32,
    visible: bool,
    full: Option<bool>,
    hover: Option<Btn>,
    pressed: Option<Btn>,
    tracking: bool,
    period: u32,
    drawn: Option<Drawn>,
}

#[derive(Clone, Copy, PartialEq)]
struct Drawn {
    x: i32,
    y: i32,
    scale: f32,
    alpha: f32,
    full: Option<bool>,
    hover: Option<Btn>,
    pressed: Option<Btn>,
}

thread_local! {
    static CORNERS: RefCell<Vec<Corner>> = const { RefCell::new(Vec::new()) };
}

fn with<R>(hwnd: HWND, f: impl FnOnce(&mut Corner) -> R) -> Option<R> {
    CORNERS.with(|c| c.try_borrow_mut().ok().and_then(|mut v| v.iter_mut().find(|x| x.hwnd == hwnd).map(f)))
}

// ---------------------------------------------------------------------------------------------
// Saf hesaplar.

/// Açılma ve kapanma: köşede `DWELL` kadar durunca açılır, ayrılınca `LINGER` sonra kapanır.
#[derive(Default, Debug)]
struct Dwell {
    open: bool,
    since: Option<Instant>,
}

impl Dwell {
    /// `here`: açıkken düğmelerin ya da köşenin üstünde; kapalıyken köşede (ve fare basılı değil).
    fn step(&mut self, here: bool, now: Instant) -> bool {
        if here == self.open {
            self.since = None;
            return self.open;
        }
        let since = *self.since.get_or_insert(now);
        if now.duration_since(since) >= if here { DWELL } else { LINGER } {
            self.open = here;
            self.since = None;
        }
        self.open
    }
}

fn buttons(full: Option<bool>) -> Vec<Btn> {
    match full {
        Some(_) => vec![Btn::Hide, Btn::Full, Btn::Close],
        None => vec![Btn::Hide, Btn::Close],
    }
}

/// Katman penceresinin boyutu ve düğmelerin merkezleri.
fn layout(full: Option<bool>, s: f32) -> (i32, i32, Vec<(Btn, f32, f32)>) {
    let list = buttons(full);
    let n = list.len() as f32;
    let w = (2.0 * PAD + n * BUTTON + (n - 1.0) * GAP) * s;
    let h = (2.0 * PAD + BUTTON) * s;
    let at = |i: usize| (PAD + BUTTON / 2.0 + i as f32 * (BUTTON + GAP)) * s;
    (w.ceil() as i32, h.ceil() as i32, list.into_iter().enumerate().map(|(i, b)| (b, at(i), h / 2.0)).collect())
}

fn button_at(full: Option<bool>, s: f32, x: i32, y: i32) -> Option<Btn> {
    let r = BUTTON / 2.0 * s;
    layout(full, s).2.into_iter().find(|(_, cx, cy)| (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) <= r).map(|(b, _, _)| b)
}

/// Köşedeki duyarlı alan ve düğmelerin yeri (ekran koordinatı).
fn corner(r: &RECT, (w, h): (i32, i32), s: f32) -> (RECT, RECT) {
    let zone = RECT { left: (r.right - (ZONE.0 * s) as i32).max(r.left), top: r.top, right: r.right, bottom: (r.top + (ZONE.1 * s) as i32).min(r.bottom) };
    let x = (r.right - (RIGHT * s) as i32 - w).max(r.left);
    let y = r.top + (TOP * s) as i32;
    (zone, RECT { left: x, top: y, right: x + w, bottom: y + h })
}

/// Tam ekran penceresinin `monitor`'e düşen bölümü (tek monitördeyse kendisi).
fn on_monitor(r: RECT, monitor: &RECT) -> RECT {
    let c = RECT { left: r.left.max(monitor.left), top: r.top.max(monitor.top), right: r.right.min(monitor.right), bottom: r.bottom.min(monitor.bottom) };
    if c.right > c.left && c.bottom > c.top {
        c
    } else {
        r
    }
}

/// Köşe, düğmeler ve aralarındaki yol: açıkken imleç buradayken kapanmaz.
fn keep(zone: &RECT, bar: &RECT) -> RECT {
    RECT { left: zone.left.min(bar.left), top: zone.top, right: zone.right, bottom: bar.bottom }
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
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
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
                area: RECT::default(),
                dwell: Dwell::default(),
                alpha: 0.0,
                visible: false,
                full: None,
                hover: None,
                pressed: None,
                tracking: false,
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

/// Düğmeleri hemen gizler (pencere gizlenirken yoklama beklenmesin).
pub fn dismiss(frame: HWND) {
    let hwnd = CORNERS.with(|c| c.try_borrow().ok().and_then(|v| v.iter().find(|x| x.frame == frame).map(|x| x.hwnd)));
    if let Some(hwnd) = hwnd {
        unsafe { vanish(hwnd) };
    }
}

unsafe fn vanish(hwnd: HWND) {
    let was = with(hwnd, |c| {
        c.dwell = Dwell::default();
        c.alpha = 0.0;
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

unsafe fn tick(hwnd: HWND) {
    let Some((frame, hooks, shown, surface, full, pressed)) = with(hwnd, |c| (c.frame, c.hooks, c.visible, c.surface, c.full, c.pressed.is_some())) else {
        return;
    };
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
    // İmlecin altındaki: bu düğmeler, ekran penceresi, denetimin tam ekranı ya da başka bir şey.
    let over = if root == hwnd && shown {
        Some(surface)
    } else if let Some((_, under)) = keyswitch::guarded(root).filter(|g| g.0 == frame) {
        // Geçiş tuşunun perdesi ekranı örtüyor: altındaki sayılır.
        Some(under)
    } else if root == frame || (!root.is_invalid() && (hooks.other)(frame, root)) {
        Some(root)
    } else {
        None
    };
    let s = util::scale(frame);
    let area = {
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut info);
        info.rcMonitor
    };
    let here = over.is_some_and(|on| {
        if !(hooks.allowed)(frame) {
            return false;
        }
        // `full` son çizimdeki: denetime yalnız düğmeler görünürken sorulur (`draw`).
        let (w, h, _) = layout(full, s);
        let mut r = RECT::default();
        if GetWindowRect(on, &mut r).is_err() {
            return false;
        }
        if on != frame {
            r = on_monitor(r, &area);
        }
        let (zone, bar) = corner(&r, (w, h), s);
        if shown {
            util::contains(&keep(&zone, &bar), pt.x, pt.y)
        } else {
            util::contains(&zone, pt.x, pt.y) && GetAsyncKeyState(0x01) >= 0
        }
    });
    let Some((open, alpha)) = with(hwnd, |c| {
        if let Some(on) = over.filter(|_| here && !c.visible) {
            c.surface = on;
            c.area = area;
        }
        let open = c.dwell.step(here || pressed, Instant::now());
        c.alpha = if open { (c.alpha + STEP).min(1.0) } else { (c.alpha - STEP).max(0.0) };
        (open, c.alpha)
    }) else {
        return;
    };
    if open || alpha > 0.0 {
        draw(hwnd);
    } else if shown {
        vanish(hwnd);
    }
    set_period(hwnd, if alpha > 0.0 && alpha < 1.0 { FADE_MS } else { POLL_MS });
}

/// Değiştiyse yeniden çizer ve yerine koyar; ilk çizimde gösterir.
unsafe fn draw(hwnd: HWND) {
    let Some((frame, hooks, surface, area)) = with(hwnd, |c| (c.frame, c.hooks, c.surface, c.area)) else { return };
    let mut r = RECT::default();
    if !IsWindowVisible(surface).as_bool() || GetWindowRect(surface, &mut r).is_err() {
        // Denetimin tam ekranı kapandı: düğmeler boşlukta kalmasın.
        vanish(hwnd);
        return;
    }
    if surface != frame {
        r = on_monitor(r, &area);
    }
    let full = (hooks.full)(frame);
    let s = util::scale(frame);
    let (w, h, _) = layout(full, s);
    let (_, bar) = corner(&r, (w, h), s);
    let Some((now, changed, first)) = with(hwnd, |c| {
        c.full = full;
        let now = Drawn { x: bar.left, y: bar.top, scale: s, alpha: c.alpha, full, hover: c.hover, pressed: c.pressed };
        let changed = c.drawn.replace(now) != Some(now);
        (now, changed, !std::mem::replace(&mut c.visible, true))
    }) else {
        return;
    };
    if changed {
        present(hwnd, now.x, now.y, w, h, &render(&now, w, h));
    }
    if first {
        // Denetimin tam ekranı ayrı bir pencere: düğmeler onun üstüne çıkar.
        let level = if surface == frame { HWND_TOP } else { HWND_TOPMOST };
        let _ = SetWindowPos(hwnd, level, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

fn render(d: &Drawn, w: i32, h: i32) -> Vec<u32> {
    let s = d.scale;
    let mut c = Canvas::new(w.max(1) as usize, h.max(1) as usize);
    let white = [1.0, 1.0, 1.0];
    for (b, cx, cy) in layout(d.full, s).2 {
        let hot = d.hover == Some(b);
        let ground = match (b, hot) {
            (Btn::Close, true) => hex(0xD92B2B),
            (_, true) => hex(0x4A4A4E),
            _ => hex(0x1C1C1E),
        };
        let r = (BUTTON / 2.0 - 1.0) * s * if d.pressed == Some(b) { 0.93 } else { 1.0 };
        let bx = [cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0];
        let a = d.alpha;
        c.draw_in(bx, ground, a * if hot { 0.97 } else { 0.84 }, |x, y| fill((x - cx).hypot(y - cy) - r));
        // İnce açık çizgi: koyu bir ekranın üstünde de seçilsin.
        c.draw_in(bx, white, a * 0.22, |x, y| stroke((x - cx).hypot(y - cy) - r + 0.5, 1.0));
        let line = 1.5 * s;
        match b {
            Btn::Hide => c.draw_in(bx, white, a, |x, y| fill(segment_sdf(x, y, (cx - 5.0 * s, cy), (cx + 5.0 * s, cy)) - line / 2.0)),
            Btn::Close => {
                let k = 4.4 * s;
                c.draw_in(bx, white, a, |x, y| {
                    let (p, q) = (segment_sdf(x, y, (cx - k, cy - k), (cx + k, cy + k)), segment_sdf(x, y, (cx - k, cy + k), (cx + k, cy - k)));
                    fill(p.min(q) - line / 2.0)
                });
            }
            Btn::Full if d.full == Some(true) => {
                // Pencereye dön: öndeki küçük kare ve arkasındakinin görünen iki kenarı.
                let (k, o) = (3.6 * s, 1.6 * s);
                c.draw_in(bx, white, a, |x, y| stroke(round_rect_sdf(x, y, cx - o, cy + o, k, k, 1.0 * s), line * 0.9));
                let (left, top) = (cx - o - k + 3.0 * s, cy - k - o);
                let (right, bottom) = (cx + k + o, cy + k - o - 1.4 * s);
                c.draw_in(bx, white, a, |x, y| {
                    fill(segment_sdf(x, y, (left, top), (right, top)).min(segment_sdf(x, y, (right, top), (right, bottom))) - line * 0.45)
                });
            }
            Btn::Full => c.draw_in(bx, white, a, |x, y| stroke(round_rect_sdf(x, y, cx, cy, 4.8 * s, 4.8 * s, 1.2 * s), line)),
        }
    }
    c.to_premultiplied_bgra()
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let at = |x: i32, y: i32| with(hwnd, |c| button_at(c.full, util::scale(c.frame), x, y)).flatten();
    match msg {
        WM_TIMER => {
            tick(hwnd);
            LRESULT(0)
        }
        // Tıklama odağı uzak ekrandan almasın.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (x, y) = point(lp);
            let b = at(x, y);
            let track = with(hwnd, |c| {
                c.hover = b;
                !std::mem::replace(&mut c.tracking, true)
            });
            if track == Some(true) {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
            }
            redraw(hwnd);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(hwnd, |c| {
                c.tracking = false;
                c.hover = None;
            });
            redraw(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point(lp);
            let b = at(x, y);
            with(hwnd, |c| c.pressed = b);
            SetCapture(hwnd);
            redraw(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            let pressed = with(hwnd, |c| c.pressed.take()).flatten();
            let _ = ReleaseCapture();
            let now = at(x, y);
            if let Some(b) = pressed.filter(|_| pressed == now) {
                let target = with(hwnd, |c| (c.frame, c.hooks));
                vanish(hwnd);
                if let Some((frame, hooks)) = target {
                    (hooks.act)(frame, b);
                }
            } else {
                redraw(hwnd);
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

unsafe fn redraw(hwnd: HWND) {
    if with(hwnd, |c| c.visible) == Some(true) {
        draw(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_after_a_pause_and_lingers() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut d = Dwell::default();
        // Köşeden geçip giden imleç açmaz.
        assert!(!d.step(true, ms(0)));
        assert!(!d.step(false, ms(60)));
        assert!(!d.step(true, ms(120)));
        assert!(!d.step(true, ms(180)));
        assert!(d.step(true, ms(240)));
        // Kısa ayrılma kapatmaz, uzun olan kapatır.
        assert!(d.step(false, ms(300)));
        assert!(d.step(true, ms(900)));
        assert!(d.step(false, ms(1000)));
        assert!(d.step(false, ms(1800)));
        assert!(!d.step(false, ms(1900)));
    }

    #[test]
    fn buttons_leave_the_remote_close_button_free() {
        for s in [1.0f32, 1.25, 1.5, 2.0] {
            let r = RECT { left: 100, top: 50, right: 1700, bottom: 950 };
            let (w, h, _) = layout(Some(false), s);
            let (zone, bar) = corner(&r, (w, h), s);
            // Uzaktaki tam ekran pencerenin başlık düğmeleri (32 birim) örtülmez.
            assert!(bar.top >= r.top + (32.0 * s) as i32);
            assert!(bar.right <= r.right && bar.left >= r.left);
            let k = keep(&zone, &bar);
            assert!(util::contains(&k, bar.left, bar.bottom - 1) && util::contains(&k, zone.right - 1, zone.top));
        }
        // Küçük pencerede alan taşmaz.
        let small = RECT { left: 0, top: 0, right: 90, bottom: 60 };
        let (zone, bar) = corner(&small, (114, 34), 1.0);
        assert!(zone.left >= 0 && bar.left >= 0);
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
        for full in [None, Some(false), Some(true)] {
            let (_, _, list) = layout(full, 1.5);
            assert_eq!(list.iter().map(|b| b.0).collect::<Vec<_>>(), buttons(full));
            for (b, cx, cy) in list {
                assert_eq!(button_at(full, 1.5, cx as i32, cy as i32), Some(b));
            }
            assert_eq!(button_at(full, 1.5, 0, 0), None);
        }
    }

    /// Elle: `AYNA_ONIZLEME=<klasör> cargo test --release --locked corner_preview -- --ignored`.
    #[test]
    #[ignore]
    fn corner_preview() {
        let dir = std::path::PathBuf::from(std::env::var("AYNA_ONIZLEME").expect("AYNA_ONIZLEME"));
        for (n, (scale, full, hover)) in
            [(1.0, Some(false), None), (1.0, Some(true), Some(Btn::Close)), (1.5, Some(false), Some(Btn::Hide)), (2.0, Some(true), None)].into_iter().enumerate()
        {
            let (w, h, _) = layout(full, scale);
            let d = Drawn { x: 0, y: 0, scale, alpha: 1.0, full, hover, pressed: None };
            let bytes: Vec<u8> = render(&d, w, h).iter().flat_map(|p| p.to_le_bytes()).collect();
            std::fs::write(dir.join(format!("kose_{n}_{w}x{h}.raw")), bytes).unwrap();
        }
    }
}
