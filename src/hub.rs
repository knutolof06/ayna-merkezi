//! Ayna: uygulamanın ana penceresi.
//!
//! Mac'i açıp kapatma (kapalıyken görev çubuğu ikonu da kalkar), Mac bağlantı durumu, Uzak
//! Masaüstü hesapları (her birinin görev çubuğu ikonu ayrı açılıp kapanır) ve genel ayarlar. Çerçevesiz, yuvarlak köşeli tek bir pencere; denetimler
//! (anahtar, kaydırıcı, düğme) kendi çizilir. Buradaki çizim yardımcılarını Mac penceresi de kullanır.

use std::cell::{Cell, RefCell};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::macview;
use crate::rdp::{self, MenuFrom, Row};
use crate::taskbar::{self, draw_mac, draw_rdp, fill, hex, round_rect_sdf, Canvas, Device, WM_APP_HUB};
use crate::i18n::t;
use crate::update;
use crate::util::{self, height, width};

pub const CLASS: PCWSTR = w!("iPhoneAyna.Merkez");
const TIMER_STATUS: usize = 1;
pub(crate) const WM_MOUSELEAVE: u32 = 0x02A3;

/// Pencere genişliği ve kart ölçüleri (96 DPI'da piksel).
const W: f32 = 400.0;
const PAD: f32 = 16.0;
const TITLE_H: f32 = 56.0;
const MAC_H: f32 = 196.0;
/// Uzak Masaüstü kartı: başlık, hesap satırları (en çok `MAX_ROWS`, ekran küçükse daha az; fazlası tekerlekle
/// kaydırılır), alt düğmeler.
const RDP_HEAD: f32 = 64.0;
const RDP_ROW: f32 = 52.0;
const RDP_LINE: f32 = 36.0;
const RDP_FOOT: f32 = 56.0;
const MAX_ROWS: usize = 6;
const GENERAL_H: f32 = 162.0;
const GAP: f32 = 12.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ctl {
    Close,
    MacSwitch,
    MacButton,
    RdpSwitch,
    Features,
    AutostartSwitch,
    Language,
    Update,
    /// Hesap satırı (bağlanır), satırdaki ikon anahtarı ve menü düğmesi.
    Row(usize),
    RowSwitch(usize),
    RowMore(usize),
    RdpAdd,
    RdpScan,
}

struct Hub {
    hwnd: HWND,
    scale: f32,
    light: bool,
    hover: Option<Ctl>,
    pressed: Option<Ctl>,
    tracking: bool,
    fonts: Fonts,
    /// Son çizimdeki durum metinleri; değişmedikçe zamanlayıcı yeniden çizmez.
    painted: (String, bool),
    painted_rdp: String,
    painted_update: Option<update::Status>,
    /// Uzak Masaüstü hesap satırları (son okunan) ve listede yukarıdan atlanan satır sayısı (kaydırma).
    rows: Vec<Row>,
    scroll: usize,
}

pub(crate) struct Fonts {
    pub title: HFONT,
    pub name: HFONT,
    pub body: HFONT,
    pub small: HFONT,
    pub code: HFONT,
    pub big: HFONT,
}

impl Fonts {
    pub(crate) fn new(scale: f32) -> Fonts {
        let make = |size: f32, weight: i32| {
            let mut lf = LOGFONTW {
                lfHeight: -(size * scale).round() as i32,
                lfWeight: weight,
                lfQuality: CLEARTYPE_QUALITY,
                ..Default::default()
            };
            for (dst, src) in lf.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
                *dst = src;
            }
            unsafe { CreateFontIndirectW(&lf) }
        };
        Fonts {
            title: make(18.0, 600),
            name: make(15.0, 600),
            body: make(14.0, 400),
            small: make(12.0, 400),
            code: make(17.0, 500),
            big: make(30.0, 600),
        }
    }

    pub(crate) fn delete(&self) {
        unsafe {
            for f in [self.title, self.name, self.body, self.small, self.code, self.big] {
                let _ = DeleteObject(f);
            }
        }
    }
}

pub(crate) struct Palette {
    pub bg: [f32; 3],
    pub card: [f32; 3],
    pub field: [f32; 3],
    pub text: [f32; 3],
    pub secondary: [f32; 3],
    pub separator: [f32; 3],
    pub accent: [f32; 3],
    pub switch_off: [f32; 3],
    pub danger: [f32; 3],
}

pub(crate) fn palette(light: bool) -> Palette {
    if light {
        Palette {
            bg: hex(0xF2F2F7),
            card: hex(0xFFFFFF),
            field: hex(0xEFEFF4),
            text: hex(0x1C1C1E),
            secondary: hex(0x6E6E73),
            separator: hex(0xE5E5EA),
            accent: hex(0x007AFF),
            switch_off: hex(0xE3E3E8),
            danger: hex(0xFF3B30),
        }
    } else {
        Palette {
            bg: hex(0x1C1C1E),
            card: hex(0x2C2C2E),
            field: hex(0x3A3A3C),
            text: hex(0xF5F5F7),
            secondary: hex(0x98989D),
            separator: hex(0x3A3A3C),
            accent: hex(0x0A84FF),
            switch_off: hex(0x48484A),
            danger: hex(0xFF453A),
        }
    }
}

pub(crate) fn colorref(c: [f32; 3]) -> COLORREF {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    util::rgb(b(c[0]), b(c[1]), b(c[2]))
}

thread_local! {
    static STATE: RefCell<Option<Hub>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Hub) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

pub fn create() -> Option<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            hIcon: taskbar::app_icon(32),
            hIconSm: taskbar::app_icon(16),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        // Sahipli pencerenin görev çubuğu düğmesi olmaz: girişler Başlat'ın solundaki ikonlar.
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            HMENU::default(),
            instance,
            None,
        )
        .unwrap_or_default();
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!("Ayna"),
            WS_POPUP | WS_CLIPCHILDREN | WS_SYSMENU,
            0,
            0,
            400,
            500,
            owner,
            HMENU::default(),
            instance,
            None,
        )
        .ok()?;
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);

        let scale = util::scale(hwnd);
        let hub = Hub {
            hwnd,
            scale,
            light: util::light_apps(),
            hover: None,
            pressed: None,
            tracking: false,
            fonts: Fonts::new(scale),
            painted: Default::default(),
            painted_rdp: String::new(),
            painted_update: None,
            rows: Vec::new(),
            scroll: 0,
        };
        STATE.with(|c| *c.borrow_mut() = Some(hub));
        with(|h| h.apply_theme());
        taskbar::set_hub(hwnd);
        SetTimer(hwnd, TIMER_STATUS, 500, None);
        Some(hwnd)
    }
}

/// Pencereyi imlecin bulunduğu monitörün ortasında açar.
pub fn show(hwnd: HWND) {
    unsafe {
        // Hesap satırları pencere boyu hesaplanmadan okunur.
        if let Some(rows) = rdp::rows() {
            with(|h| h.take_rows(rows));
        }
        if !IsWindowVisible(hwnd).as_bool() {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(mon, &mut info).as_bool() {
                let work = info.rcWork;
                // Önce o monitöre taşınır ki ölçek (DPI) doğru monitörden okunsun.
                let _ = SetWindowPos(hwnd, HWND::default(), work.left + 40, work.top + 40, 100, 100, SWP_NOZORDER | SWP_NOACTIVATE);
                let s = util::scale(hwnd);
                set_row_cap(height(&work), s);
                let (w, h) = ((W * s).round() as i32, (total_height() * s).round() as i32);
                let x = work.left + (width(&work) - w) / 2;
                let y = (work.top + (height(&work) - h) / 2).max(work.top);
                let _ = SetWindowPos(hwnd, HWND::default(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        with(|h| h.apply_theme());
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

thread_local! {
    /// Uzak Masaüstü kartındaki hesap sayısı (pencere boyu ödünç almadan hesaplansın).
    static ROW_COUNT: Cell<usize> = const { Cell::new(0) };
    /// Ekrana sığan hesap satırı sayısı (çalışma alanından): pencere ekrandan taşmasın, Genel kart erişilsin.
    static ROW_CAP: Cell<usize> = const { Cell::new(MAX_ROWS) };
}

/// Görünen hesap satırları: en çok `MAX_ROWS`, çalışma alanına sığdığı kadar, en az 2.
fn set_row_cap(work_h: i32, s: f32) {
    let fixed = TITLE_H + MAC_H + GAP + RDP_HEAD + RDP_FOOT + GAP + GENERAL_H + PAD;
    let room = (work_h as f32 / s.max(0.5) - fixed) / RDP_ROW;
    ROW_CAP.with(|c| c.set((room.max(0.0).floor() as usize).clamp(2, MAX_ROWS)));
}

fn visible_rows(n: usize) -> usize {
    n.min(ROW_CAP.with(|c| c.get()))
}

fn row_count() -> usize {
    ROW_COUNT.with(|c| c.get())
}

/// Hesap yoksa "henüz yok" satırı.
fn has_line(n: usize) -> bool {
    n == 0
}

fn rdp_height(n: usize) -> f32 {
    RDP_HEAD + visible_rows(n) as f32 * RDP_ROW + if has_line(n) { RDP_LINE } else { 0.0 } + RDP_FOOT
}

fn total_height() -> f32 {
    TITLE_H + MAC_H + GAP + rdp_height(row_count()) + GAP + GENERAL_H + PAD
}

/// Satırdaki ikon anahtarı ve menü düğmesi.
fn row_switch(b: &[f32; 4], s: f32) -> [f32; 4] {
    let cy = (b[1] + b[3]) / 2.0;
    [b[2] - 92.0 * s, cy - 14.0 * s, b[2] - 46.0 * s, cy + 14.0 * s]
}

fn row_more(b: &[f32; 4], s: f32) -> [f32; 4] {
    let cy = (b[1] + b[3]) / 2.0;
    [b[2] - 40.0 * s, cy - 16.0 * s, b[2] - 8.0 * s, cy + 16.0 * s]
}

/// Kartların ve denetimlerin konumları (fiziksel piksel).
struct Layout {
    close: [f32; 4],
    mac: [f32; 4],
    mac_switch: [f32; 4],
    mac_button: [f32; 4],
    features: [f32; 4],
    rdp: [f32; 4],
    rdp_switch: [f32; 4],
    rdp_rows: Vec<[f32; 4]>,
    rdp_line: [f32; 4],
    rdp_add: [f32; 4],
    rdp_scan: [f32; 4],
    general: [f32; 4],
    autostart_switch: [f32; 4],
    language: [f32; 4],
    update: [f32; 4],
}

/// `n`: Uzak Masaüstü hesap sayısı.
fn layout(s: f32, n: usize) -> Layout {
    let x0 = PAD * s;
    let x1 = (W - PAD) * s;
    let my = TITLE_H * s;
    let ry = my + (MAC_H + GAP) * s;
    let rh = rdp_height(n);
    let gy = ry + (rh + GAP) * s;
    let rows_top = ry + RDP_HEAD * s;
    // Görünen satır yuvaları (kaydırmada hangi hesabın hangi yuvada olduğunu `Hub::scroll` belirler).
    let rdp_rows: Vec<[f32; 4]> = (0..visible_rows(n))
        .map(|i| [x0 + 8.0 * s, rows_top + i as f32 * RDP_ROW * s, x1 - 8.0 * s, rows_top + (i + 1) as f32 * RDP_ROW * s])
        .collect();
    let line_y = rows_top + visible_rows(n) as f32 * RDP_ROW * s;
    let foot_y = ry + (rh - RDP_FOOT) * s;
    let mid = (x0 + x1) / 2.0;
    let sw = |y: f32| [x1 - (16.0 + 46.0) * s, y, x1 - 16.0 * s, y + 28.0 * s];
    Layout {
        close: [(W - 44.0) * s, 14.0 * s, (W - 16.0) * s, 42.0 * s],
        mac: [x0, my, x1, my + MAC_H * s],
        mac_switch: sw(my + 18.0 * s),
        mac_button: [x0 + 16.0 * s, my + 78.0 * s, x1 - 16.0 * s, my + 112.0 * s],
        features: [x0 + 16.0 * s, my + 146.0 * s, x1 - 16.0 * s, my + 180.0 * s],
        rdp: [x0, ry, x1, ry + rh * s],
        rdp_switch: sw(ry + 18.0 * s),
        rdp_rows,
        rdp_line: if has_line(n) { [x0 + 16.0 * s, line_y, x1 - 16.0 * s, line_y + RDP_LINE * s] } else { [0.0; 4] },
        rdp_add: [x0 + 16.0 * s, foot_y + 8.0 * s, mid - 6.0 * s, foot_y + 44.0 * s],
        rdp_scan: [mid + 6.0 * s, foot_y + 8.0 * s, x1 - 16.0 * s, foot_y + 44.0 * s],
        general: [x0, gy, x1, gy + GENERAL_H * s],
        autostart_switch: sw(gy + 13.0 * s),
        language: [x1 - (16.0 + 110.0) * s, gy + 67.0 * s, x1 - 16.0 * s, gy + 95.0 * s],
        update: [x1 - (16.0 + 110.0) * s, gy + 121.0 * s, x1 - 16.0 * s, gy + 149.0 * s],
    }
}

pub(crate) fn hit(b: &[f32; 4], x: i32, y: i32) -> bool {
    let (x, y) = (x as f32, y as f32);
    x >= b[0] && x < b[2] && y >= b[1] && y < b[3]
}

pub(crate) fn to_rect(b: &[f32; 4]) -> RECT {
    RECT { left: b[0].round() as i32, top: b[1].round() as i32, right: b[2].round() as i32, bottom: b[3].round() as i32 }
}

enum Action {
    None,
    Hide,
    ToggleMac,
    MacButton,
    ToggleRdp,
    /// Hesap: bağlan, ikonunu aç/kapat, menüsü.
    RdpConnect(String),
    RdpIcon(String),
    RdpMenu(String),
    RdpAdd,
    RdpScan,
    Features,
    Autostart,
    Language,
    Update,
    Paint,
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let action = match msg {
        WM_NCHITTEST => {
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            if r.0 as u32 != HTCLIENT {
                return r;
            }
            let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut pt);
            let s = util::scale(hwnd);
            // Başlık şeridi pencereyi taşır.
            if (pt.y as f32) < TITLE_H * s && !hit(&layout(s, 0).close, pt.x, pt.y) {
                return LRESULT(HTCAPTION as isize);
            }
            return r;
        }
        WM_PAINT => {
            with(|h| h.paint());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER => {
            // Hesap sayısı değiştiyse pencere boyu da (durum ödünç alınmadan).
            if with(|h| h.refresh_if_changed()) == Some(true) {
                fit_height(hwnd);
            }
            apply_update_when_idle();
            return LRESULT(0);
        }
        update::WM_APP_UPDATE => {
            UPDATE_PENDING.with(|p| p.set(true));
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => with(|h| h.mouse_move(point(lp))).unwrap_or(Action::None),
        WM_MOUSELEAVE => with(|h| {
            h.tracking = false;
            h.hover = None;
            Action::Paint
        })
        .unwrap_or(Action::None),
        WM_LBUTTONDOWN => with(|h| h.mouse_down(point(lp))).unwrap_or(Action::None),
        WM_LBUTTONUP => with(|h| h.mouse_up(point(lp))).unwrap_or(Action::None),
        WM_CAPTURECHANGED => {
            with(|h| h.pressed = None);
            Action::Paint
        }
        WM_MOUSEWHEEL => {
            let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut pt);
            // Hassas tekerleklerde 120'den küçük adımlar da bir satır sayılır.
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let notches = if delta.abs() >= 120 { delta / 120 } else { delta.signum() };
            if with(|h| h.wheel((pt.x, pt.y), notches)) == Some(true) {
                Action::Paint
            } else {
                Action::None
            }
        }
        WM_KEYDOWN if wp.0 == 0x1B => Action::Hide,
        WM_DPICHANGED => {
            let suggested = &*(lp.0 as *const RECT);
            with(|h| {
                h.scale = (wp.0 & 0xFFFF) as f32 / 96.0;
                h.fonts.delete();
                h.fonts = Fonts::new(h.scale);
                h.apply_theme();
            });
            let s = (wp.0 & 0xFFFF) as f32 / 96.0;
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                suggested.left,
                suggested.top,
                (W * s).round() as i32,
                (total_height() * s).round() as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            Action::Paint
        }
        WM_SETTINGCHANGE => {
            with(|h| h.apply_theme());
            Action::Paint
        }
        WM_CLOSE => Action::Hide,
        WM_APP_HUB => {
            show(hwnd);
            Action::None
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    };
    // Durum ödünç alınmadan: ayar değiştirmek başka pencerelere mesaj gönderebilir.
    match action {
        Action::None => {}
        Action::Hide => {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        Action::ToggleMac => {
            macview::set_enabled(!macview::enabled());
            invalidate(hwnd);
        }
        Action::MacButton => {
            if macview::connected() {
                macview::disconnect();
            } else {
                macview::open();
            }
            invalidate(hwnd);
        }
        Action::ToggleRdp => {
            crate::rdp::set_enabled(!crate::rdp::enabled());
            invalidate(hwnd);
        }
        Action::RdpConnect(k) => rdp::icon_click(&k, false),
        Action::RdpIcon(k) => {
            rdp::set_icon_shown(&k, !rdp::icon_shown(&k));
            if with(|h| h.refresh_if_changed()) == Some(true) {
                fit_height(hwnd);
            }
            invalidate(hwnd);
        }
        Action::RdpMenu(k) => {
            rdp::account_menu(hwnd, &k, MenuFrom::Hub);
            if with(|h| h.refresh_if_changed()) == Some(true) {
                fit_height(hwnd);
            }
            invalidate(hwnd);
        }
        Action::RdpAdd => rdp::open_setup(None),
        Action::RdpScan => rdp::open_panel(true),
        Action::Features => crate::featview::show(),
        Action::Autostart => {
            util::set_autostart(!util::autostart_enabled());
            invalidate(hwnd);
        }
        Action::Language => unsafe {
            // Her dil kendi adıyla; seçili olan işaretli.
            let Ok(menu) = CreatePopupMenu() else { return LRESULT(0) };
            let now = crate::i18n::lang();
            for (i, l) in crate::i18n::ALL.iter().enumerate() {
                let flags = if *l == now { MF_STRING | MF_CHECKED } else { MF_STRING };
                let _ = AppendMenuW(menu, flags, i + 1, PCWSTR(util::wide(l.name()).as_ptr()));
            }
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None).0;
            let _ = DestroyMenu(menu);
            if let Some(l) = (picked as usize).checked_sub(1).and_then(|i| crate::i18n::ALL.get(i)) {
                crate::i18n::set_lang(*l);
                taskbar::refresh();
                invalidate(hwnd);
            }
        },
        Action::Update => {
            if matches!(update::status(), update::Status::Ready(_)) {
                install_update();
            } else {
                update::check_now(hwnd);
                invalidate(hwnd);
            }
        }
        Action::Paint => invalidate(hwnd),
    }
    LRESULT(0)
}

thread_local! {
    /// Bir güncelleme indirildi; uygulama kullanılmıyorken uygulanacak.
    static UPDATE_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Başarısız kurulum denemesi sayısı ve sonuncusunun anı.
    static UPDATE_RETRY: std::cell::Cell<(u32, Option<std::time::Instant>)> = const { std::cell::Cell::new((0, None)) };
}

/// Ayarlar penceresinden ya da menüden: hemen denetler.
pub fn check_updates() {
    if let Some(hwnd) = with(|h| h.hwnd) {
        update::check_now(hwnd);
        invalidate(hwnd);
    }
}

/// Kullanıcı "Yükle" dedi: indirilmiş sürüm hemen kurulur, uygulama yeniden başlar.
fn install_update() {
    UPDATE_PENDING.with(|p| p.set(false));
    if update::apply() {
        taskbar::quit();
    } else {
        // "Yükle" düğmesi takılı kalmasın: yeniden denetlenebilir.
        update::mark_failed();
    }
}

/// İndirilmiş güncelleme, hiçbir pencere açık değilken (Mac, Ayna) uygulanır;
/// uygulama yeni sürümle yeniden başlar.
fn apply_update_when_idle() {
    if !UPDATE_PENDING.with(|p| p.get()) {
        return;
    }
    unsafe {
        let visible = |class: PCWSTR| {
            FindWindowW(class, PCWSTR::null()).is_ok_and(|h| IsWindowVisible(h).as_bool())
        };
        if visible(crate::macview::CLASS) || visible(CLASS) {
            return;
        }
        // Pencere gizli olsa da süren iş kesilmez: ses, kayıt, dosya aktarımı.
        if macview::busy() || crate::transfer::active() {
            return;
        }
        // Başarısız deneme bir dakika sonra yinelenir; üçüncüden sonra yeniden denetlenir.
        if UPDATE_RETRY.with(|r| r.get().1.is_some_and(|t: std::time::Instant| t.elapsed().as_secs() < 60)) {
            return;
        }
        let tries = UPDATE_RETRY.with(|r| {
            let n = r.get().0 + 1;
            r.set((n, Some(std::time::Instant::now())));
            n
        });
        let done = update::apply();
        if done || tries >= 3 {
            UPDATE_PENDING.with(|p| p.set(false));
            UPDATE_RETRY.with(|r| r.set((0, None)));
        }
        if !done && tries >= 3 {
            update::mark_failed();
        }
        if done {
            // Yeni sürüm bu süreç kapanınca açılır.
            taskbar::quit();
        }
    }
}

/// Pencere boyunu hesap sayısına uydurur: üst kenar yerinde kalır, çalışma alanından taşarsa yukarı kayar.
fn fit_height(hwnd: HWND) {
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return;
        }
        let s = util::scale(hwnd);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        let work = info.rcWork;
        set_row_cap(height(&work), s);
        with(|h| h.clamp_scroll());
        let h = (total_height() * s).round() as i32;
        let top = r.top.min(work.bottom - h).max(work.top);
        let _ = SetWindowPos(hwnd, HWND::default(), r.left, top, width(&r), h, SWP_NOZORDER | SWP_NOACTIVATE);
        invalidate(hwnd);
    }
}

pub(crate) fn point(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

pub(crate) fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

impl Hub {
    fn apply_theme(&mut self) {
        self.light = util::light_apps();
        let dark = BOOL::from(!self.light);
        unsafe {
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        }
    }

    /// Yeni hesap satırları; sayı değiştiyse true (pencere boyu değişmeli).
    fn take_rows(&mut self, rows: Vec<Row>) -> bool {
        let resized = rows.len() != self.rows.len();
        self.rows = rows;
        ROW_COUNT.with(|c| c.set(self.rows.len()));
        self.clamp_scroll();
        resized
    }

    fn clamp_scroll(&mut self) {
        let n = self.rows.len();
        self.scroll = self.scroll.min(n - visible_rows(n));
    }

    /// Tekerlek: hesap kartının üstündeyse satır satır kaydırır.
    fn wheel(&mut self, (x, y): (i32, i32), notches: i32) -> bool {
        let l = layout(self.scale, self.rows.len());
        if !hit(&l.rdp, x, y) || self.rows.len() <= visible_rows(self.rows.len()) {
            return false;
        }
        let before = self.scroll;
        self.scroll = (self.scroll as i32 - notches).max(0) as usize;
        self.clamp_scroll();
        self.hover = self.control_at(x, y);
        self.scroll != before
    }

    fn control_at(&self, x: i32, y: i32) -> Option<Ctl> {
        let s = self.scale;
        let l = layout(s, self.rows.len());
        for (j, b) in l.rdp_rows.iter().enumerate() {
            let i = self.scroll + j;
            if hit(b, x, y) {
                // Ana anahtar kapalıyken satır anahtarları soluk ve tıklanmaz.
                let rdp_on = crate::rdp::enabled();
                if hit(&row_switch(b, s), x, y) && !rdp_on {
                    return None;
                }
                return Some(if hit(&row_switch(b, s), x, y) {
                    Ctl::RowSwitch(i)
                } else if hit(&row_more(b, s), x, y) {
                    Ctl::RowMore(i)
                } else {
                    Ctl::Row(i)
                });
            }
        }
        [
            (Ctl::RdpAdd, l.rdp_add),
            (Ctl::RdpScan, l.rdp_scan),
            (Ctl::Close, l.close),
            (Ctl::MacSwitch, l.mac_switch),
            (Ctl::MacButton, l.mac_button),
            (Ctl::RdpSwitch, l.rdp_switch),
            (Ctl::Features, l.features),
            (Ctl::AutostartSwitch, l.autostart_switch),
            (Ctl::Language, l.language),
            (Ctl::Update, if update::build() > 0 { l.update } else { [0.0; 4] }),
        ]
        .into_iter()
        .find(|(_, b)| hit(b, x, y))
        .map(|(c, _)| c)
    }

    fn mouse_move(&mut self, (x, y): (i32, i32)) -> Action {
        if !self.tracking {
            self.tracking = true;
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
        }
        let hover = self.control_at(x, y);
        if hover != self.hover {
            self.hover = hover;
            return Action::Paint;
        }
        Action::None
    }

    fn mouse_down(&mut self, (x, y): (i32, i32)) -> Action {
        let c = self.control_at(x, y);
        self.pressed = c;
        unsafe { SetCapture(self.hwnd) };
        Action::Paint
    }

    fn mouse_up(&mut self, (x, y): (i32, i32)) -> Action {
        let pressed = self.pressed.take();
        unsafe {
            let _ = ReleaseCapture();
        }
        if pressed.is_none() || pressed != self.control_at(x, y) {
            return Action::Paint;
        }
        match pressed {
            Some(Ctl::Close) => Action::Hide,
            Some(Ctl::MacSwitch) => Action::ToggleMac,
            Some(Ctl::MacButton) => Action::MacButton,
            Some(Ctl::RdpSwitch) => Action::ToggleRdp,
            Some(Ctl::Features) => Action::Features,
            Some(Ctl::AutostartSwitch) => Action::Autostart,
            Some(Ctl::Language) => Action::Language,
            Some(Ctl::Update) => Action::Update,
            Some(Ctl::Row(i)) => self.rows.get(i).map_or(Action::Paint, |r| Action::RdpConnect(r.key.clone())),
            Some(Ctl::RowSwitch(i)) => self.rows.get(i).map_or(Action::Paint, |r| Action::RdpIcon(r.key.clone())),
            Some(Ctl::RowMore(i)) => self.rows.get(i).map_or(Action::Paint, |r| Action::RdpMenu(r.key.clone())),
            Some(Ctl::RdpAdd) => Action::RdpAdd,
            Some(Ctl::RdpScan) => Action::RdpScan,
            _ => Action::Paint,
        }
    }

    /// Durum değiştiyse yeniden çizer; hesap sayısı değiştiyse true. Açıkken hesapların çevrimiçi durumu
    /// arada bir denetlenir.
    fn refresh_if_changed(&mut self) -> bool {
        let now = (macview::status(), macview::enabled());
        let rows = rdp::rows();
        let rows_changed = rows.as_ref().is_some_and(|r| *r != self.rows);
        let resized = match rows {
            Some(r) if rows_changed => self.take_rows(r),
            _ => false,
        };
        if rows_changed || now != self.painted || crate::rdp::summary() != self.painted_rdp || Some(update::status()) != self.painted_update {
            invalidate(self.hwnd);
        }
        if unsafe { IsWindowVisible(self.hwnd).as_bool() } {
            rdp::check_if_due();
        }
        resized
    }

    fn paint(&mut self) {
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut rc);
            let (w, h) = (width(&rc), height(&rc));
            if w <= 0 || h <= 0 {
                return;
            }
            let s = self.scale;
            let p = palette(self.light);
            let l = layout(s, self.rows.len());
            let mac_status = macview::status();
            let mac_on = macview::enabled();
            let mac_connected = macview::connected();
            self.painted = (mac_status.clone(), mac_on);
            let rdp_status = crate::rdp::summary();
            self.painted_rdp = rdp_status.clone();
            let update_status = update::status();
            self.painted_update = Some(update_status.clone());

            // Şekiller: yazılım rasterleyicisi (kenar yumuşatmalı).
            let mut c = Canvas::new(w as usize, h as usize);
            c.fill_background(p.bg, 1.0);
            for card in [l.mac, l.rdp, l.general] {
                card_bg(&mut c, card, p.card, 14.0 * s);
            }
            if self.hover == Some(Ctl::Close) {
                let b = l.close;
                let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
                c.draw_in(b, p.field, 1.0, |x, y| fill(((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - 14.0 * s));
            }
            close_glyph(&mut c, l.close, p.secondary, s);

            // Mac kartı.
            let mb = l.mac;
            badge(&mut c, mb[0] + 16.0 * s, mb[1] + 16.0 * s, s, hex(0x8E8E93), Device::Mac);
            separator(&mut c, mb[0] + 16.0 * s, mb[2], mb[1] + 64.0 * s, p.separator, s);
            switch(&mut c, l.mac_switch, mac_on, p.accent, p.switch_off, s);
            let (label, color) = if mac_connected { (t("Bağlantıyı kes", "Disconnect"), p.danger) } else { (t("Mac ekranını aç", "Open Mac screen"), p.accent) };
            let pressed = self.pressed == Some(Ctl::MacButton);
            let hover = self.hover == Some(Ctl::MacButton);
            let alpha = if pressed { 0.75 } else if hover { 0.9 } else { 1.0 };
            card_bg_alpha(&mut c, l.mac_button, if mac_on { color } else { p.switch_off }, 10.0 * s, alpha);

            // Uzak Masaüstü kartı: ana ikon anahtarı, hesap satırları (çevrimiçi noktası, hesabın görev çubuğu rengi,
            // ikon anahtarı, menü), "+ Hesap ekle" ve "Ağı tara".
            let rb = l.rdp;
            let rdp_on = crate::rdp::enabled();
            badge(&mut c, rb[0] + 16.0 * s, rb[1] + 15.0 * s, s, hex(0x0078D4), Device::RdpSetup);
            switch(&mut c, l.rdp_switch, rdp_on, p.accent, p.switch_off, s);
            separator(&mut c, rb[0] + 16.0 * s, rb[2], rb[1] + (RDP_HEAD - 2.0) * s, p.separator, s);
            let (online, checking) = if self.light { (hex(0x34C759), hex(0xFFCC00)) } else { (hex(0x30D158), hex(0xFFD60A)) };
            for ((i, row), b) in self.rows.iter().enumerate().skip(self.scroll).zip(&l.rdp_rows) {
                let cy = (b[1] + b[3]) / 2.0;
                if matches!(self.hover, Some(Ctl::Row(n) | Ctl::RowSwitch(n) | Ctl::RowMore(n)) if n == i) {
                    let a = if self.pressed == Some(Ctl::Row(i)) { 0.7 } else { 1.0 };
                    card_bg_alpha(&mut c, *b, p.field, 10.0 * s, a * 0.6);
                }
                let color = match row.online {
                    Some(true) => online,
                    Some(false) => p.secondary,
                    None => checking,
                };
                let (dx, r) = (b[0] + 16.0 * s, 4.5 * s);
                c.draw_in([dx - r - 1.0, cy - r - 1.0, dx + r + 1.0, cy + r + 1.0], color, 1.0, |x, y| fill(((x - dx).powi(2) + (y - cy).powi(2)).sqrt() - r));
                // Hesabın görev çubuğu ikonundaki rengi: hangi ikonun hangi hesap olduğu buradan da görülür.
                let ax = b[0] + 30.0 * s;
                c.draw_in([ax - 1.0, cy - 10.0 * s, ax + 4.0 * s, cy + 10.0 * s], taskbar::account_color(&row.key), 1.0, |x, y| {
                    fill(round_rect_sdf(x, y, ax + 1.5 * s, cy, 1.5 * s, 9.0 * s, 1.5 * s))
                });
                switch(&mut c, row_switch(b, s), row.shown, p.accent, p.switch_off, s);
                if !rdp_on {
                    // Ana anahtar kapalı: satır anahtarı soluk (tıklanmaz).
                    card_bg_alpha(&mut c, row_switch(b, s), p.card, 14.0 * s, 0.6);
                }
                let m = row_more(b, s);
                let (mx, my) = ((m[0] + m[2]) / 2.0, (m[1] + m[3]) / 2.0);
                if self.hover == Some(Ctl::RowMore(i)) {
                    c.draw_in(m, p.field, 1.0, |x, y| fill(((x - mx).powi(2) + (y - my).powi(2)).sqrt() - 14.0 * s));
                }
                for ddx in [-5.0, 0.0, 5.0] {
                    let px = mx + ddx * s;
                    c.draw_in([px - 3.0 * s, my - 3.0 * s, px + 3.0 * s, my + 3.0 * s], p.secondary, 1.0, |x, y| {
                        fill(((x - px).powi(2) + (y - my).powi(2)).sqrt() - 1.6 * s)
                    });
                }
            }
            // Kaydırılabilir listede sağda ince konum çubuğu.
            let n = self.rows.len();
            if let (Some(first), Some(last)) = (l.rdp_rows.first(), l.rdp_rows.last()) {
                let vis = l.rdp_rows.len();
                if n > vis {
                    let (top, bottom) = (first[1] + 4.0 * s, last[3] - 4.0 * s);
                    let len = ((bottom - top) * vis as f32 / n as f32).max(20.0 * s);
                    let y0 = top + (bottom - top - len) * self.scroll as f32 / (n - vis) as f32;
                    card_bg_alpha(&mut c, [rb[2] - 6.0 * s, y0, rb[2] - 3.0 * s, y0 + len], p.secondary, 1.5 * s, 0.5);
                }
            }
            let alpha = |ctl: Ctl| if self.pressed == Some(ctl) { 0.75 } else if self.hover == Some(ctl) { 0.88 } else { 1.0 };
            card_bg_alpha(&mut c, l.rdp_add, p.accent, 8.0 * s, alpha(Ctl::RdpAdd));
            card_bg_alpha(&mut c, l.rdp_scan, p.field, 8.0 * s, alpha(Ctl::RdpScan));

            // Genel kart.
            let gb = l.general;
            separator(&mut c, gb[0] + 16.0 * s, gb[2], gb[1] + 54.0 * s, p.separator, s);
            separator(&mut c, gb[0] + 16.0 * s, gb[2], gb[1] + 108.0 * s, p.separator, s);
            let mut buttons = vec![(Ctl::Language, l.language), (Ctl::Features, l.features)];
            if update::build() > 0 {
                buttons.push((Ctl::Update, l.update));
            }
            for (ctl, b) in buttons {
                let ready = ctl == Ctl::Update && matches!(update_status, update::Status::Ready(_));
                let alpha = if self.pressed == Some(ctl) { 0.75 } else if self.hover == Some(ctl) { 0.85 } else { 1.0 };
                card_bg_alpha(&mut c, b, if ready { p.accent } else { p.field }, 8.0 * s, alpha);
            }
            switch(&mut c, l.autostart_switch, util::autostart_enabled(), p.accent, p.switch_off, s);

            blit(self.hwnd, w, h, &c, |mem| {
                // Metinler.
                let f = &self.fonts;
                text(mem, f.title, p.text, "Ayna", [20.0 * s, 16.0 * s, 300.0 * s, 42.0 * s], DT_LEFT);
                let version = match update::build() {
                    0 => t("geliştirme", "development").to_string(),
                    n => format!("{} {n}", t("sürüm", "version")),
                };
                text(mem, f.small, p.secondary, &version, [140.0 * s, 16.0 * s, (W - 52.0) * s, 42.0 * s], DT_RIGHT);

                let tx = mb[0] + 62.0 * s;
                text(mem, f.name, p.text, "Mac", [tx, mb[1] + 13.0 * s, mb[2] - 80.0 * s, mb[1] + 34.0 * s], DT_LEFT);
                text(mem, f.small, p.secondary, &mac_status, [tx, mb[1] + 34.0 * s, mb[2] - 80.0 * s, mb[1] + 54.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                text(mem, f.body, [1.0, 1.0, 1.0], label, l.mac_button, DT_CENTER);
                text(
                    mem,
                    f.small,
                    p.secondary,
                    t("Kod, Mac'teki Ayna menüsünde; Mac ekranında yazılır.", "Get the code from the Ayna menu on the Mac."),
                    [mb[0] + 16.0 * s, mb[1] + 118.0 * s, mb[2] - 16.0 * s, mb[1] + 140.0 * s],
                    DT_LEFT,
                );

                let tx = rb[0] + 62.0 * s;
                text(mem, f.name, p.text, t("Uzak Masaüstü", "Remote Desktop"), [tx, rb[1] + 12.0 * s, rb[2] - 80.0 * s, rb[1] + 33.0 * s], DT_LEFT);
                text(mem, f.small, p.secondary, &rdp_status, [tx, rb[1] + 33.0 * s, rb[2] - 80.0 * s, rb[1] + 53.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                for (row, b) in self.rows.iter().skip(self.scroll).zip(&l.rdp_rows) {
                    let cy = (b[1] + b[3]) / 2.0;
                    let (lx, right) = (b[0] + 42.0 * s, row_switch(b, s)[0] - 8.0 * s);
                    let sub = if row.open { format!("{} · {}", row.sub, t("açık", "open")) } else { row.sub.clone() };
                    text(mem, f.name, p.text, &row.label, [lx, b[1] + 6.0 * s, right, cy + 1.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                    text(mem, f.small, p.secondary, &sub, [lx, cy + 1.0 * s, right, b[3] - 6.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                }
                if self.rows.is_empty() {
                    text(mem, f.small, p.secondary, t("Henüz hesap yok.", "No accounts yet."), l.rdp_line, DT_LEFT);
                }
                text(mem, f.body, [1.0, 1.0, 1.0], t("+ Hesap ekle", "+ Add account"), l.rdp_add, DT_CENTER);
                text(mem, f.body, p.text, t("Ağı tara", "Scan network"), l.rdp_scan, DT_CENTER);

                text(mem, f.body, p.text, t("Özellikler: ses, kalite, güç, kısayollar…", "Features: sound, quality, power, shortcuts…"), l.features, DT_CENTER);
                text(mem, f.body, p.text, t("Windows ile başlat", "Start with Windows"), [gb[0] + 16.0 * s, gb[1] + 14.0 * s, gb[2] - 80.0 * s, gb[1] + 40.0 * s], DT_LEFT);
                text(mem, f.body, p.text, t("Dil", "Language"), [gb[0] + 16.0 * s, gb[1] + 68.0 * s, gb[2] - 140.0 * s, gb[1] + 94.0 * s], DT_LEFT);
                text(mem, f.body, p.text, crate::i18n::lang().name(), l.language, DT_CENTER);
                let (update_line, button) = match &update_status {
                    update::Status::Idle if update::build() == 0 => (t("Geliştirme sürümü", "Development build").to_string(), t("Denetle", "Check")),
                    update::Status::Idle => (format!("{} {}", t("Sürüm", "Version"), update::build()), t("Denetle", "Check")),
                    update::Status::Checking => (t("Denetleniyor…", "Checking…").to_string(), t("Denetle", "Check")),
                    update::Status::UpToDate => (format!("{} ({} {})", t("Güncel", "Up to date"), t("sürüm", "version"), update::build()), t("Denetle", "Check")),
                    update::Status::Ready(v) => (format!("{} {v} {}", t("Sürüm", "Version"), t("hazır", "is ready")), t("Yükle", "Install")),
                    update::Status::Failed => (t("Denetlenemedi", "Check failed").to_string(), t("Yeniden dene", "Retry")),
                };
                text(mem, f.body, p.text, t("Güncelleme", "Updates"), [gb[0] + 16.0 * s, gb[1] + 114.0 * s, gb[2] - 140.0 * s, gb[1] + 134.0 * s], DT_LEFT);
                text(mem, f.small, p.secondary, &update_line, [gb[0] + 16.0 * s, gb[1] + 133.0 * s, gb[2] - 140.0 * s, gb[1] + 153.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                let ready = matches!(update_status, update::Status::Ready(_));
                if update::build() > 0 {
                    text(mem, f.body, if ready { [1.0, 1.0, 1.0] } else { p.text }, button, l.update, DT_CENTER);
                }
            });
        }
    }
}

/// Tuvali pencereye basar; `texts` GDI ile üstüne metin yazar (ClearType).
pub(crate) unsafe fn blit(hwnd: HWND, w: i32, h: i32, c: &Canvas, texts: impl FnOnce(HDC)) {
    let pixels = c.to_premultiplied_bgra();
    let screen = GetDC(hwnd);
    let mem = CreateCompatibleDC(screen);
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
    if let Ok(bmp) = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        let old = SelectObject(mem, bmp);
        SetBkMode(mem, TRANSPARENT);
        texts(mem);
        let _ = BitBlt(screen, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
    }
    let _ = DeleteDC(mem);
    ReleaseDC(hwnd, screen);
    let _ = ValidateRect(hwnd, None);
}

pub(crate) unsafe fn text(dc: HDC, font: HFONT, color: [f32; 3], s: &str, b: [f32; 4], align: DRAW_TEXT_FORMAT) {
    // Boş metnin geçersiz adresi DrawTextW'yi çökertir.
    if s.is_empty() {
        return;
    }
    let old = SelectObject(dc, font);
    SetTextColor(dc, colorref(color));
    let mut r = to_rect(&b);
    let mut t: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(dc, &mut t, &mut r, align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
    SelectObject(dc, old);
}

pub(crate) fn card_bg(c: &mut Canvas, b: [f32; 4], rgb: [f32; 3], r: f32) {
    card_bg_alpha(c, b, rgb, r, 1.0);
}

pub(crate) fn card_bg_alpha(c: &mut Canvas, b: [f32; 4], rgb: [f32; 3], r: f32, alpha: f32) {
    let (cx, cy, hw, hh) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0, (b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0);
    c.draw_in(b, rgb, alpha, |x, y| fill(round_rect_sdf(x, y, cx, cy, hw, hh, r)));
}

pub(crate) fn separator(c: &mut Canvas, x0: f32, x1: f32, y: f32, rgb: [f32; 3], s: f32) {
    let t = s.max(1.0);
    c.draw_in([x0, y - t, x1, y + t], rgb, 1.0, |_, py| if (py - y).abs() <= t / 2.0 { 1.0 } else { 0.0 });
}

/// Renkli yuvarlak kare içinde beyaz cihaz simgesi (Ayarlar uygulamasındaki gibi).
pub(crate) fn badge(c: &mut Canvas, x: f32, y: f32, s: f32, rgb: [f32; 3], device: Device) {
    let size = 34.0 * s;
    let (cx, cy) = (x + size / 2.0, y + size / 2.0);
    c.draw_in([x, y, x + size, y + size], rgb, 1.0, |px, py| {
        fill(round_rect_sdf(px, py, cx, cy, size / 2.0, size / 2.0, 8.0 * s))
    });
    match device {
        Device::Mac => draw_mac(c, cx, cy + 1.0 * s, s * 1.05, [1.0, 1.0, 1.0]),
        Device::Rdp(_) | Device::RdpSetup => draw_rdp(c, cx, cy, s, [1.0, 1.0, 1.0]),
        Device::Pc(_) => taskbar::draw_pc(c, cx, cy + 1.0 * s, s * 1.05, [1.0, 1.0, 1.0]),
    }
}

/// iOS tarzı anahtar.
pub(crate) fn switch(c: &mut Canvas, b: [f32; 4], on: bool, accent: [f32; 3], off: [f32; 3], s: f32) {
    let (cx, cy, hw, hh) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0, (b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0);
    let track = if on { accent } else { off };
    c.draw_in(b, track, 1.0, |x, y| fill(round_rect_sdf(x, y, cx, cy, hw, hh, hh)));
    let r = hh - 2.0 * s;
    let kx = if on { b[2] - hh } else { b[0] + hh };
    c.draw_in(b, [1.0, 1.0, 1.0], 1.0, |x, y| fill(((x - kx).powi(2) + (y - cy).powi(2)).sqrt() - r));
}

/// Kaydırıcı; `t` 0..1 konum.
pub(crate) fn slider(c: &mut Canvas, b: [f32; 4], t: f32, enabled: bool, p: &Palette, s: f32, active: bool) {
    let cy = (b[1] + b[3]) / 2.0;
    let kx = b[0] + t.clamp(0.0, 1.0) * (b[2] - b[0]);
    let th = 2.0 * s;
    let tb = [b[0] - th, cy - th, b[2] + th, cy + th];
    let (mx, hw) = ((b[0] + b[2]) / 2.0, (b[2] - b[0]) / 2.0);
    c.draw_in(tb, p.switch_off, 1.0, |x, y| fill(round_rect_sdf(x, y, mx, cy, hw, th, th)));
    let fill_rgb = if enabled { p.accent } else { p.secondary };
    let (fx, fw) = ((b[0] + kx) / 2.0, (kx - b[0]) / 2.0);
    c.draw_in([b[0] - th, cy - th, kx + th, cy + th], fill_rgb, 1.0, |x, y| fill(round_rect_sdf(x, y, fx, cy, fw.max(th), th, th)));
    let r = if active { 11.0 * s } else { 10.0 * s };
    let kb = [kx - r - 2.0, cy - r - 2.0, kx + r + 2.0, cy + r + 2.0];
    c.draw_in(kb, [0.0, 0.0, 0.0], 0.12, |x, y| fill(((x - kx).powi(2) + (y - cy - 0.8 * s).powi(2)).sqrt() - r));
    c.draw_in(kb, [1.0, 1.0, 1.0], 1.0, |x, y| fill(((x - kx).powi(2) + (y - cy).powi(2)).sqrt() - r + 0.5));
}

pub(crate) fn close_glyph(c: &mut Canvas, b: [f32; 4], rgb: [f32; 3], s: f32) {
    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let (len, t) = (5.0 * s, 0.8 * s);
    c.draw_in(b, rgb, 1.0, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        let d1 = ((dx - dy).abs() / std::f32::consts::SQRT_2 - t).max((dx + dy).abs() / std::f32::consts::SQRT_2 - len);
        let d2 = ((dx + dy).abs() / std::f32::consts::SQRT_2 - t).max((dx - dy).abs() / std::f32::consts::SQRT_2 - len);
        fill(d1.min(d2))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_is_safe() {
        unsafe {
            let dc = CreateCompatibleDC(HDC::default());
            text(dc, HFONT::default(), [0.0; 3], "", [0.0, 0.0, 10.0, 10.0], DT_LEFT);
            let _ = DeleteDC(dc);
        }
    }
}
