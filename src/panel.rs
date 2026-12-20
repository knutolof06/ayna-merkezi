//! Görev çubuğu ikonlarının sağ tık paneli: Mac, Uzak Masaüstü ve Windows ekranlarında aynı. Ekran boyutu
//! kaydırıcısı, ses, bağlantı, tam ekran, mini pencere, (varsa) ek satır, ayarlar ve çık. Panel hangi ekrana ait
//! olduğunu ikonun cihazından bilir; bilgiyi ve işi o ekranın modülü verir (`panel_info`, `panel_act`).

use std::cell::RefCell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::actions::Action;
use crate::hub::{self, card_bg_alpha, hit, palette, point, slider, text, Fonts, WM_MOUSELEAVE};
use crate::i18n::{t, tf};
use crate::macview::{self, MARGIN, SIZE_MAX, SIZE_MIN};
use crate::taskbar::{self, Canvas, Device};
use crate::util::{self, height, width};
use crate::{pcview, rdp};

const CLASS: PCWSTR = w!("iPhoneAyna.EkranPaneli");
const W: f32 = 300.0;
const H: f32 = 238.0;
const ROW: f32 = 44.0;

/// Hoparlör düğmesi.
pub struct Sound {
    /// Kapalı mı; bu ekranda ses yoksa `None` (düğme soluk, tıklanmaz).
    pub muted: Option<bool>,
    /// Üstünde durunca başlıkta yazan durum.
    pub note: &'static str,
}

/// Panelin gösterdikleri.
pub struct Info {
    pub title: String,
    pub size: u32,
    pub sound: Sound,
    pub connected: bool,
    /// Bağlı değilken bağlantı düğmesinin metni.
    pub open: &'static str,
    /// Ekrana özgü ek satırlar (Mac: ek monitör; Uzak Masaüstü: seçenekler, hesap ekle).
    pub extras: Vec<Extra>,
}

pub struct Extra {
    pub label: &'static str,
    /// Menü açar: panel menü kapanana dek durur.
    pub menu: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Size(u32),
    Sound,
    Connection,
    Full,
    Mini,
    /// Kaçıncı ek satır.
    Extra(usize),
}

fn info(device: &Device) -> Option<Info> {
    match device {
        Device::Mac => Some(macview::panel_info()),
        Device::Rdp(key) => rdp::panel_info(key),
        Device::Pc(code) => pcview::panel_info(code),
        Device::RdpSetup | Device::PcSetup => None,
    }
}

/// Durum ödünç alınmadan çağrılır (bağlanmak ve pencere açmak ileti pompalar).
fn act(device: &Device, a: Act) {
    match device {
        Device::Mac => macview::panel_act(a),
        Device::Rdp(key) => rdp::panel_act(key, a),
        Device::Pc(code) => pcview::panel_act(code, a),
        Device::RdpSetup | Device::PcSetup => {}
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Button {
    Speaker,
    Connection,
    Full,
    Mini,
    Extra(usize),
    Settings,
    Exit,
}

struct Panel {
    hwnd: HWND,
    device: Device,
    /// Ek satır sayısı: panel açılırken okunur (boyu açıkken değişmez).
    extra: usize,
    scale: f32,
    fonts: Fonts,
    /// Hoparlör simgesi.
    icons: HFONT,
    dragging: bool,
    /// Son uygulanan boyut: sürüklerken aynı değer yeniden uygulanmaz.
    size: u32,
    hover: Option<Button>,
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Panel) -> R) -> Option<R> {
    PANEL.with(|c| c.try_borrow_mut().ok().and_then(|mut p| p.as_mut().map(f)))
}

// ---------------------------------------------------------------------------------------------
// Yerleşim.

fn panel_height(extra: usize) -> f32 {
    H + ROW * extra as f32
}

/// Kaydırıcı ve düğmeler: hoparlör simgesi, bağlantı, tam | mini, (ek satırlar), ayarlar | çık.
fn layout(s: f32, extra: usize) -> ([f32; 4], Vec<(Button, [f32; 4])>) {
    let slider = [20.0 * s, 64.0 * s, (W - 20.0) * s, 84.0 * s];
    let mid = W / 2.0;
    let row = |top: f32| [16.0 * s, top * s, (W - 16.0) * s, (top + 34.0) * s];
    let left = |top: f32| [16.0 * s, top * s, (mid - 5.0) * s, (top + 34.0) * s];
    let right = |top: f32| [(mid + 5.0) * s, top * s, (W - 16.0) * s, (top + 34.0) * s];
    let speaker = [(W - 50.0) * s, 11.0 * s, (W - 16.0) * s, 41.0 * s];
    let mut y = 146.0;
    let mut buttons = vec![(Button::Speaker, speaker), (Button::Connection, row(102.0)), (Button::Full, left(y)), (Button::Mini, right(y))];
    y += ROW;
    for n in 0..extra {
        buttons.push((Button::Extra(n), row(y)));
        y += ROW;
    }
    buttons.push((Button::Settings, left(y)));
    buttons.push((Button::Exit, right(y)));
    (slider, buttons)
}

fn button_at(s: f32, extra: usize, x: i32, y: i32) -> Option<Button> {
    layout(s, extra).1.into_iter().find(|(_, b)| hit(b, x, y)).map(|(k, _)| k)
}

fn value_at(s: f32, x: i32) -> u32 {
    let (sl, _) = layout(s, 0);
    let t = ((x as f32 - sl[0]) / (sl[2] - sl[0])).clamp(0.0, 1.0);
    let v = SIZE_MIN as f32 + t * (SIZE_MAX - SIZE_MIN) as f32;
    ((v / 5.0).round() as u32 * 5).clamp(SIZE_MIN, SIZE_MAX)
}

// ---------------------------------------------------------------------------------------------
// Pencere.

fn icon_font(scale: f32) -> HFONT {
    let mut lf = LOGFONTW { lfHeight: -(16.0 * scale).round() as i32, lfQuality: ANTIALIASED_QUALITY, ..Default::default() };
    for (dst, src) in lf.lfFaceName.iter_mut().zip("Segoe MDL2 Assets".encode_utf16()) {
        *dst = src;
    }
    unsafe { CreateFontIndirectW(&lf) }
}

/// Panelin penceresi (açtığı menünün sahibi).
pub fn window() -> HWND {
    with(|p| p.hwnd).unwrap_or_default()
}

pub fn hide() {
    if let Some(h) = with(|p| p.hwnd) {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

unsafe fn create(device: &Device) -> Option<HWND> {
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
    let h = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        CLASS,
        w!("Ayna"),
        WS_POPUP,
        0,
        0,
        300,
        150,
        HWND::default(),
        HMENU::default(),
        instance,
        None,
    )
    .ok()?;
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
    let dark = BOOL::from(true);
    let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
    let scale = util::scale(h);
    let panel = Panel { hwnd: h, device: device.clone(), extra: 0, scale, fonts: Fonts::new(scale), icons: icon_font(scale), dragging: false, size: 0, hover: None };
    PANEL.with(|c| *c.borrow_mut() = Some(panel));
    Some(h)
}

/// İkonun paneli: ikonun üstünde, sol kenarı onunla hizalı.
pub fn show(device: &Device) {
    let Some(info) = info(device) else { return };
    unsafe {
        let existing = PANEL.with(|c| c.try_borrow().map(|p| p.as_ref().map(|p| p.hwnd)));
        let Some(hwnd) = existing.map_or(None, |h| h.or_else(|| create(device))) else { return };
        let anchor = taskbar::icon_rect_for(device.clone()).unwrap_or_default();
        let mon = MonitorFromRect(&anchor, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let work = mi.rcWork;
        // Önce ikonun monitörüne: ölçek oradan okunur.
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, anchor.left, work.bottom - 200, 100, 100, SWP_NOACTIVATE);
        let s = util::scale(hwnd);
        let extra = info.extras.len();
        with(|p| {
            p.device = device.clone();
            p.extra = extra;
            p.dragging = false;
            p.size = info.size;
            p.hover = None;
            if (p.scale - s).abs() > 0.01 {
                p.fonts.delete();
                p.fonts = Fonts::new(s);
                let _ = DeleteObject(std::mem::replace(&mut p.icons, icon_font(s)));
                p.scale = s;
            }
        });
        let (w, h) = ((W * s) as i32, (panel_height(extra) * s) as i32);
        let m = (MARGIN * s) as i32;
        let x = anchor.left.clamp(work.left + m, (work.right - m - w).max(work.left + m));
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, work.bottom - m - h, w, h, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(hwnd);
        hub::invalidate(hwnd);
    }
}

fn set_size(device: &Device, pct: u32) {
    if with(|p| std::mem::replace(&mut p.size, pct) != pct) == Some(true) {
        act(device, Act::Size(pct));
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF == 0 {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == 0x1B => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point(lp);
            let Some((device, extra, s)) = with(|p| (p.device.clone(), p.extra, p.scale)) else { return LRESULT(0) };
            let (sl, _) = layout(s, extra);
            let grab = [sl[0] - 12.0 * s, sl[1] - 10.0 * s, sl[2] + 12.0 * s, sl[3] + 10.0 * s];
            if hit(&grab, x, y) {
                with(|p| p.dragging = true);
                SetCapture(hwnd);
                set_size(&device, value_at(s, x));
                hub::invalidate(hwnd);
                return LRESULT(0);
            }
            let Some(button) = button_at(s, extra, x, y) else { return LRESULT(0) };
            if button == Button::Speaker {
                // Panel açık kalır, simge değişir.
                if info(&device).is_some_and(|i| i.sound.muted.is_some()) {
                    act(&device, Act::Sound);
                }
                hub::invalidate(hwnd);
                return LRESULT(0);
            }
            // Menü açan satırda panel menünün sahibidir; seçimden sonra gizlenir.
            if let Button::Extra(n) = button {
                if info(&device).is_some_and(|i| i.extras.get(n).is_some_and(|e| e.menu)) {
                    act(&device, Act::Extra(n));
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    return LRESULT(0);
                }
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            match button {
                Button::Speaker => {}
                Button::Connection => act(&device, Act::Connection),
                Button::Full => act(&device, Act::Full),
                Button::Mini => act(&device, Act::Mini),
                Button::Extra(n) => act(&device, Act::Extra(n)),
                Button::Settings => taskbar::open_hub(),
                Button::Exit => taskbar::quit(),
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = point(lp);
            let Some((device, extra, s, dragging)) = with(|p| (p.device.clone(), p.extra, p.scale, p.dragging)) else { return LRESULT(0) };
            if dragging {
                set_size(&device, value_at(s, x));
                hub::invalidate(hwnd);
                return LRESULT(0);
            }
            let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut track);
            let over = button_at(s, extra, x, y);
            if with(|p| std::mem::replace(&mut p.hover, over) != over) == Some(true) {
                hub::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(|p| p.hover = None);
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            with(|p| p.dragging = false);
            if msg == WM_LBUTTONUP {
                let _ = ReleaseCapture();
            }
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let (w, h) = (width(&rc), height(&rc));
    let Some((device, has_extra, s, dragging, hover)) = with(|p| (p.device.clone(), p.extra, p.scale, p.dragging, p.hover)) else { return };
    let Some(i) = info(&device).filter(|_| w > 0 && h > 0) else { return };
    let p = palette(false);
    let white = [1.0, 1.0, 1.0];
    let (sl, buttons) = layout(s, has_extra);
    let mut c = Canvas::new(w as usize, h as usize);
    c.fill_background(p.card, 1.0);
    let frac = (i.size.clamp(SIZE_MIN, SIZE_MAX) - SIZE_MIN) as f32 / (SIZE_MAX - SIZE_MIN) as f32;
    slider(&mut c, sl, frac, true, &p, s, dragging);
    let mut labels: Vec<(&str, [f32; 4], [f32; 3])> = Vec::new();
    for (kind, b) in buttons {
        let (ground, label, color) = match kind {
            Button::Speaker if i.sound.muted == Some(true) => (p.accent, "\u{E74F}", p.on_accent),
            Button::Speaker if i.sound.muted.is_none() => (p.field, "\u{E74F}", p.secondary),
            Button::Speaker => (p.field, "\u{E767}", p.text),
            Button::Connection if i.connected => (p.stop, t("Bağlantıyı kes", "Disconnect"), white),
            Button::Connection => (p.accent, i.open, p.on_accent),
            Button::Full => (p.field, Action::Full.title(), p.text),
            Button::Mini => (p.field, Action::Mini.title(), p.text),
            Button::Extra(n) => (p.field, i.extras.get(n).map_or("", |e| e.label), p.text),
            Button::Settings => (p.field, t("Ayarları aç", "Settings"), p.text),
            Button::Exit => (p.field, t("Çık", "Quit"), p.text),
        };
        let dead = kind == Button::Speaker && i.sound.muted.is_none();
        let alpha = if dead { 0.5 } else if hover == Some(kind) { 0.8 } else { 1.0 };
        card_bg_alpha(&mut c, b, ground, 10.0 * s, alpha);
        labels.push((label, b, color));
    }
    let percent = tf("%{}", "{}%", &[&i.size]);
    with(|panel| {
        hub::blit(hwnd, w, h, &c, |mem| {
            let head = [20.0 * s, 14.0 * s, w as f32 - 60.0 * s, 38.0 * s];
            if hover == Some(Button::Speaker) {
                // Simgenin ne olduğu başlıkta yazar.
                text(mem, panel.fonts.name, p.text, i.sound.note, head, DT_LEFT | DT_END_ELLIPSIS);
            } else {
                // Uzun hesap adı yüzdenin üstüne binmesin.
                let name = [head[0], head[1], head[2] - 46.0 * s, head[3]];
                text(mem, panel.fonts.name, p.text, &i.title, name, DT_LEFT | DT_END_ELLIPSIS);
                text(mem, panel.fonts.body, p.secondary, &percent, head, DT_RIGHT);
            }
            for (n, (label, b, color)) in labels.iter().enumerate() {
                // İlk düğme hoparlör simgesidir.
                text(mem, if n == 0 { panel.icons } else { panel.fonts.body }, *color, label, *b, DT_CENTER | DT_END_ELLIPSIS);
            }
        });
    });
}

/// Galeri.
#[cfg(test)]
pub(crate) fn sample(device: &Device) {
    unsafe {
        let hwnd = with(|p| p.hwnd).or_else(|| create(device)).unwrap();
        let i = info(device).unwrap();
        let s = util::scale(hwnd);
        with(|p| (p.device, p.extra, p.size) = (device.clone(), i.extras.len(), i.size));
        let _ = SetWindowPos(hwnd, HWND::default(), 0, 0, (W * s) as i32, (panel_height(i.extras.len()) * s) as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
        paint(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_is_reachable_and_inside() {
        for s in [1.0f32, 1.25, 1.5, 2.0] {
            for extra in 0..4 {
                let (_, buttons) = layout(s, extra);
                assert_eq!(buttons.len(), 6 + extra);
                for (k, b) in &buttons {
                    let (x, y) = (((b[0] + b[2]) / 2.0) as i32, ((b[1] + b[3]) / 2.0) as i32);
                    assert_eq!(button_at(s, extra, x, y), Some(*k));
                    assert!(b[0] >= 0.0 && b[2] <= W * s && b[3] <= panel_height(extra) * s - 10.0 * s);
                }
            }
        }
    }

    #[test]
    fn the_slider_steps_by_five() {
        let (sl, _) = layout(1.0, 0);
        assert_eq!(value_at(1.0, sl[0] as i32 - 50), SIZE_MIN);
        assert_eq!(value_at(1.0, sl[2] as i32 + 50), SIZE_MAX);
        for x in 0..W as i32 {
            assert_eq!(value_at(1.0, x) % 5, 0);
        }
    }
}
