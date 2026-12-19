//! Ayna: uygulamanın ana penceresi.
//!
//! Mac'i açıp kapatma (kapalıyken görev çubuğu ikonu da kalkar), Mac bağlantı durumu, Uzak
//! Masaüstü hesapları ve izlenen Windows bilgisayarlar (her birinin görev çubuğu ikonu ayrı açılıp kapanır),
//! "Bu bilgisayarı paylaş" (`pchost`) ve genel ayarlar. Çerçevesiz, yuvarlak köşeli tek bir pencere; denetimler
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
use crate::i18n::{t, tf};
use crate::pcview;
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
/// Hesap kartları (Uzak Masaüstü, Windows bilgisayarlar): başlık, satırlar (en çok `MAX_ROWS`, ekran küçükse daha
/// az; fazlası tekerlekle kaydırılır), alt düğmeler.
const RDP_HEAD: f32 = 64.0;
const RDP_ROW: f32 = 52.0;
const RDP_LINE: f32 = 36.0;
const RDP_FOOT: f32 = 56.0;
const MAX_ROWS: usize = 6;
/// "Bu bilgisayarı paylaş" kartı: başlık; açıkken kod, bağlı cihaz, güvenilen cihazlar (hepsi; sayfa kayar).
const SHARE_HEAD: f32 = 64.0;
const SHARE_CODE: f32 = 56.0;
const SHARE_ACTIVE: f32 = 44.0;
const SHARE_FILES: f32 = 44.0;
const SHARE_TRUST_HEAD: f32 = 28.0;
const SHARE_TRUST_ROW: f32 = 46.0;
/// Sayfa kaydırması: tekerlek çentiği başına mantıksal piksel.
const PAGE_STEP: f32 = 48.0;
const GENERAL_H: f32 = 162.0;
const GAP: f32 = 12.0;
/// Paylaşım ilk açılırken uyarı bir kez gösterilir.
const SHARE_WARNED: PCWSTR = w!("PcPaylasimUyarildi");

/// Hesap listesi: Uzak Masaüstü hesapları ya da Windows bilgisayarlar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum L {
    Rdp,
    Pc,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ctl {
    Close,
    MacSwitch,
    MacButton,
    Features,
    AutostartSwitch,
    Language,
    Update,
    /// Listenin ana ikon anahtarı.
    Switch(L),
    /// Satır (bağlanır), satırdaki ikon anahtarı ve menü düğmesi.
    Row(L, usize),
    RowSwitch(L, usize),
    RowMore(L, usize),
    Add(L),
    RdpScan,
    ShareSwitch,
    ShareCopy,
    ShareKick,
    ShareFiles,
    ShareDisplays,
    /// Güvenilen cihazın "Sorusuz" anahtarı.
    AutoSwitch(usize),
    Forget(usize),
}

/// Paylaşım kartının durumu (değişince yeniden çizilir, boyu değişebilir).
#[derive(Clone, Default, PartialEq, Debug)]
struct Share {
    on: bool,
    code: String,
    active: Option<String>,
    /// Pano ve dosya paylaşımına izin var mı.
    files: bool,
    /// Bağlanılınca kapalı monitörler devre dışı kalsın mı.
    displays: bool,
    /// Paylaşım açık ama çalışmıyorsa nedeni.
    problem: Option<String>,
    trusted: Vec<crate::pchost::Device>,
}

impl Share {
    fn read() -> Share {
        let on = crate::pchost::enabled();
        Share {
            on,
            code: if on { crate::pchost::code() } else { String::new() },
            active: crate::pchost::active_name(),
            files: crate::pchost::sharing_allowed(),
            displays: crate::pcdisplay::enabled(),
            problem: crate::pchost::problem(),
            trusted: if on { crate::pchost::trusted_devices() } else { Vec::new() },
        }
    }

    fn height(&self) -> f32 {
        if !self.on {
            return SHARE_HEAD;
        }
        let trusted = self.trusted.len().max(1) as f32;
        SHARE_HEAD + SHARE_CODE + if self.active.is_some() { SHARE_ACTIVE } else { 0.0 } + 2.0 * SHARE_FILES + SHARE_TRUST_HEAD + trusted * SHARE_TRUST_ROW + 8.0
    }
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
    /// Windows bilgisayar satırları ve kaydırması.
    pc_rows: Vec<Row>,
    pc_scroll: usize,
    share: Share,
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
            pc_rows: Vec::new(),
            pc_scroll: 0,
            share: Share::default(),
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
        let (pc_rows, share) = (pcview::rows(), Share::read());
        with(|h| {
            h.take_pc_rows(pc_rows);
            h.take_share(share);
        });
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
                let (w, h) = ((W * s).round() as i32, window_height(total_height(), height(&work), s));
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
    /// Kartlardaki satır sayıları ve paylaşım kartının boyu (pencere boyu ödünç almadan hesaplansın).
    static ROW_COUNT: Cell<usize> = const { Cell::new(0) };
    static PC_COUNT: Cell<usize> = const { Cell::new(0) };
    static SHARE_H: Cell<f32> = const { Cell::new(SHARE_HEAD) };
    /// Sayfanın yukarıdan kaydırılan kısmı (mantıksal piksel): pencere çalışma alanına sığmayınca kartlar kayar.
    static PAGE: Cell<f32> = const { Cell::new(0.0) };
}

/// Pencerenin boyu: içerik kadar, ama çalışma alanını asla aşmaz (fazlası sayfa kaydırmasıyla görülür).
fn window_height(total: f32, work_h: i32, s: f32) -> i32 {
    ((total * s).round() as i32).min(work_h)
}

/// Sayfanın en çok kaydırılabileceği yer (mantıksal piksel).
fn page_limit(total: f32, client_h: i32, s: f32) -> f32 {
    (total - client_h as f32 / s.max(0.5)).max(0.0)
}

fn page() -> f32 {
    PAGE.with(|c| c.get())
}

/// Görünen satırlar (liste başına): en çok `MAX_ROWS`; fazlası listenin içinde kaydırılır.
fn visible_rows(n: usize) -> usize {
    n.min(MAX_ROWS)
}

/// Liste boşsa "henüz yok" satırı.
fn has_line(n: usize) -> bool {
    n == 0
}

fn list_height(n: usize) -> f32 {
    RDP_HEAD + visible_rows(n) as f32 * RDP_ROW + if has_line(n) { RDP_LINE } else { 0.0 } + RDP_FOOT
}

fn total_height() -> f32 {
    let (rdp, pc) = (ROW_COUNT.with(|c| c.get()), PC_COUNT.with(|c| c.get()));
    TITLE_H + MAC_H + GAP + list_height(rdp) + GAP + list_height(pc) + GAP + SHARE_H.with(|c| c.get()) + GAP + GENERAL_H + PAD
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

/// Bir hesap kartının konumları.
struct ListLayout {
    card: [f32; 4],
    switch: [f32; 4],
    /// Görünen satır yuvaları (hangi satırın hangi yuvada olduğunu kaydırma belirler).
    rows: Vec<[f32; 4]>,
    line: [f32; 4],
    add: [f32; 4],
    /// Yalnız Uzak Masaüstü: "Ağı tara".
    scan: [f32; 4],
}

/// Paylaşım kartının konumları.
struct ShareLayout {
    card: [f32; 4],
    switch: [f32; 4],
    code: [f32; 4],
    copy: [f32; 4],
    active: [f32; 4],
    kick: [f32; 4],
    files: [f32; 4],
    files_switch: [f32; 4],
    displays: [f32; 4],
    displays_switch: [f32; 4],
    trust_head: [f32; 4],
    trusted: Vec<[f32; 4]>,
}

/// Kartların ve denetimlerin konumları (fiziksel piksel).
struct Layout {
    close: [f32; 4],
    mac: [f32; 4],
    mac_switch: [f32; 4],
    mac_button: [f32; 4],
    features: [f32; 4],
    rdp: ListLayout,
    pc: ListLayout,
    share: ShareLayout,
    general: [f32; 4],
    autostart_switch: [f32; 4],
    language: [f32; 4],
    update: [f32; 4],
}

fn list_layout(s: f32, x0: f32, x1: f32, y: f32, n: usize, scan: bool) -> ListLayout {
    let h = list_height(n);
    let rows_top = y + RDP_HEAD * s;
    let vis = visible_rows(n);
    let rows = (0..vis).map(|i| [x0 + 8.0 * s, rows_top + i as f32 * RDP_ROW * s, x1 - 8.0 * s, rows_top + (i + 1) as f32 * RDP_ROW * s]).collect();
    let line_y = rows_top + vis as f32 * RDP_ROW * s;
    let foot_y = y + (h - RDP_FOOT) * s;
    let mid = (x0 + x1) / 2.0;
    let (add, scan) = if scan {
        ([x0 + 16.0 * s, foot_y + 8.0 * s, mid - 6.0 * s, foot_y + 44.0 * s], [mid + 6.0 * s, foot_y + 8.0 * s, x1 - 16.0 * s, foot_y + 44.0 * s])
    } else {
        ([x0 + 16.0 * s, foot_y + 8.0 * s, x1 - 16.0 * s, foot_y + 44.0 * s], [0.0; 4])
    };
    ListLayout {
        card: [x0, y, x1, y + h * s],
        switch: [x1 - (16.0 + 46.0) * s, y + 18.0 * s, x1 - 16.0 * s, y + 46.0 * s],
        rows,
        line: if has_line(n) { [x0 + 16.0 * s, line_y, x1 - 16.0 * s, line_y + RDP_LINE * s] } else { [0.0; 4] },
        add,
        scan,
    }
}

fn share_layout(s: f32, x0: f32, x1: f32, y: f32, share: &Share) -> ShareLayout {
    let h = share.height();
    let mut cy = y + SHARE_HEAD * s;
    let code = [x0 + 16.0 * s, cy, x1 - 110.0 * s, cy + SHARE_CODE * s];
    let copy = [x1 - 104.0 * s, cy + 12.0 * s, x1 - 16.0 * s, cy + 44.0 * s];
    if share.on {
        cy += SHARE_CODE * s;
    }
    let (active, kick) = if share.on && share.active.is_some() {
        let r = ([x0 + 16.0 * s, cy, x1 - 140.0 * s, cy + SHARE_ACTIVE * s], [x1 - 134.0 * s, cy + 6.0 * s, x1 - 16.0 * s, cy + 38.0 * s]);
        cy += SHARE_ACTIVE * s;
        r
    } else {
        ([0.0; 4], [0.0; 4])
    };
    let row = |cy: f32| {
        let mid = cy + SHARE_FILES * s / 2.0;
        if share.on {
            ([x0 + 16.0 * s, cy, x1 - 74.0 * s, cy + SHARE_FILES * s], [x1 - 62.0 * s, mid - 14.0 * s, x1 - 16.0 * s, mid + 14.0 * s])
        } else {
            ([0.0; 4], [0.0; 4])
        }
    };
    let (files, files_switch) = row(cy);
    let (displays, displays_switch) = row(cy + SHARE_FILES * s);
    cy += 2.0 * SHARE_FILES * s;
    let trust_head = [x0 + 16.0 * s, cy, x1 - 16.0 * s, cy + SHARE_TRUST_HEAD * s];
    cy += SHARE_TRUST_HEAD * s;
    let trusted = if share.on {
        (0..share.trusted.len().max(1))
            .map(|i| [x0 + 16.0 * s, cy + i as f32 * SHARE_TRUST_ROW * s, x1 - 16.0 * s, cy + (i + 1) as f32 * SHARE_TRUST_ROW * s])
            .collect()
    } else {
        Vec::new()
    };
    ShareLayout {
        card: [x0, y, x1, y + h * s],
        switch: [x1 - (16.0 + 46.0) * s, y + 18.0 * s, x1 - 16.0 * s, y + 46.0 * s],
        code: if share.on { code } else { [0.0; 4] },
        copy: if share.on { copy } else { [0.0; 4] },
        active,
        kick,
        files,
        files_switch,
        displays,
        displays_switch,
        trust_head: if share.on { trust_head } else { [0.0; 4] },
        trusted,
    }
}

/// Güvenilen cihaz satırının "Unut" düğmesi.
fn forget_rect(b: &[f32; 4], s: f32) -> [f32; 4] {
    let cy = (b[1] + b[3]) / 2.0;
    [b[2] - 72.0 * s, cy - 13.0 * s, b[2], cy + 13.0 * s]
}

/// Güvenilen cihaz satırının "Sorusuz" anahtarı.
fn auto_rect(b: &[f32; 4], s: f32) -> [f32; 4] {
    let (cy, right) = ((b[1] + b[3]) / 2.0, b[2] - 82.0 * s);
    [right - 46.0 * s, cy - 14.0 * s, right, cy + 14.0 * s]
}

fn layout(s: f32, share: &Share) -> Layout {
    let x0 = PAD * s;
    let x1 = (W - PAD) * s;
    let my = (TITLE_H - page()) * s;
    let (n_rdp, n_pc) = (ROW_COUNT.with(|c| c.get()), PC_COUNT.with(|c| c.get()));
    let ry = my + (MAC_H + GAP) * s;
    let py = ry + (list_height(n_rdp) + GAP) * s;
    let sy = py + (list_height(n_pc) + GAP) * s;
    let gy = sy + (share.height() + GAP) * s;
    let sw = |y: f32| [x1 - (16.0 + 46.0) * s, y, x1 - 16.0 * s, y + 28.0 * s];
    Layout {
        close: [(W - 44.0) * s, 14.0 * s, (W - 16.0) * s, 42.0 * s],
        mac: [x0, my, x1, my + MAC_H * s],
        mac_switch: sw(my + 18.0 * s),
        mac_button: [x0 + 16.0 * s, my + 78.0 * s, x1 - 16.0 * s, my + 112.0 * s],
        features: [x0 + 16.0 * s, my + 146.0 * s, x1 - 16.0 * s, my + 180.0 * s],
        rdp: list_layout(s, x0, x1, ry, n_rdp, true),
        pc: list_layout(s, x0, x1, py, n_pc, false),
        share: share_layout(s, x0, x1, sy, share),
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
    TogglePc,
    /// Satır: bağlan, ikonunu aç/kapat, menüsü.
    Connect(L, String),
    Icon(L, String),
    Menu(L, String),
    Add(L),
    RdpScan,
    ToggleShare,
    /// Pano ve dosya paylaşımına izin.
    Files(bool),
    /// Bağlanılınca kapalı monitörleri devre dışı bırak.
    Displays(bool),
    CopyCode,
    Kick,
    /// (kimlik, ad)
    Forget(String, String),
    /// Güvenilen cihazın politikası: (kimlik, sorusuz mu).
    Auto(String, bool),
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
            if (pt.y as f32) < TITLE_H * s && !hit(&[(W - 44.0) * s, 14.0 * s, (W - 16.0) * s, 42.0 * s], pt.x, pt.y) {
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
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromRect(suggested, MONITOR_DEFAULTTONEAREST), &mut info);
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                suggested.left,
                suggested.top,
                (W * s).round() as i32,
                window_height(total_height(), height(&info.rcWork), s),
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
        Action::TogglePc => {
            pcview::set_enabled(!pcview::enabled());
            invalidate(hwnd);
        }
        Action::Connect(L::Rdp, k) => rdp::icon_click(&k, false),
        Action::Connect(L::Pc, k) => pcview::icon_click(&k, false),
        Action::Icon(which, k) => {
            match which {
                L::Rdp => rdp::set_icon_shown(&k, !rdp::icon_shown(&k)),
                L::Pc => pcview::set_icon_shown(&k, !pcview::icon_shown(&k)),
            }
            refresh_now(hwnd);
        }
        Action::Menu(which, k) => {
            match which {
                L::Rdp => rdp::account_menu(hwnd, &k, MenuFrom::Hub),
                L::Pc => pcview::account_menu(hwnd, &k),
            }
            refresh_now(hwnd);
        }
        Action::Add(L::Rdp) => rdp::open_setup(None),
        Action::Add(L::Pc) => pcview::open_setup(),
        Action::RdpScan => rdp::open_panel(true),
        Action::ToggleShare => {
            let on = !crate::pchost::enabled();
            // İlk açılışta ne anlama geldiği bir kez söylenir; vazgeçilirse açılmaz.
            if on && util::read_setting(SHARE_WARNED) != Some(1) {
                let text = util::wide(t(
                    "Bu bilgisayar, aynı ağdaki ve sizin onayladığınız cihazlarca görülüp fare ve klavyeyle kontrol edilebilir. Windows Güvenlik Duvarı izin isteyebilir.\n\nPaylaşım açılsın mı?",
                    "Devices on the same network that you approve will be able to see this computer and control it with the mouse and keyboard. Windows Firewall may ask for permission.\n\nTurn sharing on?",
                ));
                if MessageBoxW(hwnd, PCWSTR(text.as_ptr()), w!("Ayna"), MB_OKCANCEL | MB_ICONINFORMATION) != IDOK {
                    return LRESULT(0);
                }
                util::write_setting(SHARE_WARNED, 1);
            }
            crate::pchost::set_enabled(on);
            refresh_now(hwnd);
        }
        Action::CopyCode => {
            // Yalnız rakamlar: yapıştırılan yerde (kod alanı) boşluklar sorun olmasın.
            let code = crate::pchost::code();
            if copy_text(hwnd, &code) {
                crate::toast::show(hwnd, t("Kod kopyalandı.", "Code copied."));
            }
        }
        Action::Kick => {
            crate::pchost::disconnect();
            refresh_now(hwnd);
        }
        // Kapalıysa bağlı olan karşı taraf uzaktan açamaz; kapatmak serbest.
        Action::Files(true) if crate::pchost::clicked_remotely() => {}
        Action::Files(on) => {
            crate::pchost::set_sharing_allowed(on);
            refresh_now(hwnd);
        }
        Action::Displays(on) => {
            crate::pcdisplay::set_enabled(on);
            refresh_now(hwnd);
        }
        // Bağlı olan karşı taraf kendine sorusuz bağlanma izni veremez; kapatmak serbest.
        Action::Auto(_, true) if crate::pchost::clicked_remotely() => {}
        Action::Auto(id, auto) => {
            crate::pchost::set_auto(&id, auto);
            refresh_now(hwnd);
        }
        Action::Forget(id, name) => {
            let q = util::wide(&tf(
                "“{}” unutulsun mu? Bu cihaz yeniden bağlanmak isterse yeniden onayınız istenir.",
                "Forget “{}”? If this device wants to connect again, it will need your approval again.",
                &[&name],
            ));
            if MessageBoxW(hwnd, PCWSTR(q.as_ptr()), w!("Ayna"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES {
                crate::pchost::forget(&id);
                refresh_now(hwnd);
            }
        }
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
        if macview::busy() || crate::wincap::busy() || crate::transfer::active() {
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

/// Durum hemen yeniden okunur; boy değiştiyse pencere uydurulur.
fn refresh_now(hwnd: HWND) {
    if with(|h| h.refresh_if_changed()) == Some(true) {
        fit_height(hwnd);
    }
    invalidate(hwnd);
}

/// Metni panoya yazar (bu bilgisayarın kodu).
fn copy_text(owner: HWND, text: &str) -> bool {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    let wide = util::wide(text);
    unsafe {
        if OpenClipboard(owner).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut ok = false;
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                let _ = GlobalUnlock(mem);
                // CF_UNICODETEXT = 13; başarıda bellek panonundur.
                ok = SetClipboardData(13, HANDLE(mem.0)).is_ok();
            }
        }
        let _ = CloseClipboard();
        ok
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
        with(|h| h.clamp_scroll());
        let h = window_height(total_height(), height(&work), s);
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

    fn take_pc_rows(&mut self, rows: Vec<Row>) -> bool {
        let resized = rows.len() != self.pc_rows.len();
        self.pc_rows = rows;
        PC_COUNT.with(|c| c.set(self.pc_rows.len()));
        self.clamp_scroll();
        resized
    }

    fn take_share(&mut self, share: Share) -> bool {
        let resized = share.height() != self.share.height();
        SHARE_H.with(|c| c.set(share.height()));
        self.share = share;
        resized
    }

    fn clamp_scroll(&mut self) {
        let (n, m) = (self.rows.len(), self.pc_rows.len());
        self.scroll = self.scroll.min(n - visible_rows(n));
        self.pc_scroll = self.pc_scroll.min(m - visible_rows(m));
    }

    fn list(&self, which: L) -> (&[Row], usize) {
        match which {
            L::Rdp => (&self.rows, self.scroll),
            L::Pc => (&self.pc_rows, self.pc_scroll),
        }
    }

    /// Tekerlek: bir hesap kartının üstündeyse satır satır kaydırır.
    fn wheel(&mut self, (x, y): (i32, i32), notches: i32) -> bool {
        let l = layout(self.scale, &self.share);
        let (n, m) = (self.rows.len(), self.pc_rows.len());
        let target = if hit(&l.rdp.card, x, y) && n > visible_rows(n) {
            &mut self.scroll
        } else if hit(&l.pc.card, x, y) && m > visible_rows(m) {
            &mut self.pc_scroll
        } else {
            // İmleç kaydırılabilir bir listede değil: sayfa kayar.
            let mut rc = RECT::default();
            unsafe {
                let _ = GetClientRect(self.hwnd, &mut rc);
            }
            let limit = page_limit(total_height(), height(&rc), self.scale);
            let before = page();
            let after = (before - notches as f32 * PAGE_STEP).clamp(0.0, limit);
            PAGE.with(|c| c.set(after));
            self.hover = self.control_at(x, y);
            return after != before;
        };
        let before = *target;
        *target = (*target as i32 - notches).max(0) as usize;
        self.clamp_scroll();
        let after = if hit(&l.rdp.card, x, y) { self.scroll } else { self.pc_scroll };
        self.hover = self.control_at(x, y);
        after != before
    }

    fn control_at(&self, x: i32, y: i32) -> Option<Ctl> {
        let s = self.scale;
        let l = layout(s, &self.share);
        // Başlık şeridinin altına kaymış denetimler tıklanmaz.
        if (y as f32) < TITLE_H * s {
            return hit(&l.close, x, y).then_some(Ctl::Close);
        }
        for (which, ll, on) in [(L::Rdp, &l.rdp, crate::rdp::enabled()), (L::Pc, &l.pc, pcview::enabled())] {
            let (_, scroll) = self.list(which);
            for (j, b) in ll.rows.iter().enumerate() {
                let i = scroll + j;
                if hit(b, x, y) {
                    // Ana anahtar kapalıyken satır anahtarları soluk ve tıklanmaz.
                    if hit(&row_switch(b, s), x, y) && !on {
                        return None;
                    }
                    return Some(if hit(&row_switch(b, s), x, y) {
                        Ctl::RowSwitch(which, i)
                    } else if hit(&row_more(b, s), x, y) {
                        Ctl::RowMore(which, i)
                    } else {
                        Ctl::Row(which, i)
                    });
                }
            }
        }
        for (i, b) in l.share.trusted.iter().enumerate().take(self.share.trusted.len()) {
            if hit(&forget_rect(b, s), x, y) {
                return Some(Ctl::Forget(i));
            }
            if hit(&auto_rect(b, s), x, y) {
                return Some(Ctl::AutoSwitch(i));
            }
        }
        [
            (Ctl::Add(L::Rdp), l.rdp.add),
            (Ctl::RdpScan, l.rdp.scan),
            (Ctl::Add(L::Pc), l.pc.add),
            (Ctl::Switch(L::Rdp), l.rdp.switch),
            (Ctl::Switch(L::Pc), l.pc.switch),
            (Ctl::ShareSwitch, l.share.switch),
            (Ctl::ShareCopy, l.share.copy),
            (Ctl::ShareKick, l.share.kick),
            (Ctl::ShareFiles, l.share.files_switch),
            (Ctl::ShareDisplays, l.share.displays_switch),
            (Ctl::Close, l.close),
            (Ctl::MacSwitch, l.mac_switch),
            (Ctl::MacButton, l.mac_button),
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
            Some(Ctl::Switch(L::Rdp)) => Action::ToggleRdp,
            Some(Ctl::Switch(L::Pc)) => Action::TogglePc,
            Some(Ctl::Features) => Action::Features,
            Some(Ctl::AutostartSwitch) => Action::Autostart,
            Some(Ctl::Language) => Action::Language,
            Some(Ctl::Update) => Action::Update,
            Some(Ctl::Row(w, i)) => self.list(w).0.get(i).map_or(Action::Paint, |r| Action::Connect(w, r.key.clone())),
            Some(Ctl::RowSwitch(w, i)) => self.list(w).0.get(i).map_or(Action::Paint, |r| Action::Icon(w, r.key.clone())),
            Some(Ctl::RowMore(w, i)) => self.list(w).0.get(i).map_or(Action::Paint, |r| Action::Menu(w, r.key.clone())),
            Some(Ctl::Add(w)) => Action::Add(w),
            Some(Ctl::RdpScan) => Action::RdpScan,
            Some(Ctl::ShareSwitch) => Action::ToggleShare,
            Some(Ctl::ShareCopy) => Action::CopyCode,
            Some(Ctl::ShareKick) => Action::Kick,
            Some(Ctl::ShareFiles) => Action::Files(!self.share.files),
            Some(Ctl::ShareDisplays) => Action::Displays(!self.share.displays),
            Some(Ctl::Forget(i)) => self.share.trusted.get(i).map_or(Action::Paint, |d| Action::Forget(d.id.clone(), d.name.clone())),
            Some(Ctl::AutoSwitch(i)) => self.share.trusted.get(i).map_or(Action::Paint, |d| Action::Auto(d.id.clone(), !d.auto)),
            _ => Action::Paint,
        }
    }

    /// Durum değiştiyse yeniden çizer; hesap sayısı değiştiyse true. Açıkken hesapların çevrimiçi durumu
    /// arada bir denetlenir.
    fn refresh_if_changed(&mut self) -> bool {
        let now = (macview::status(), macview::enabled());
        let rows = rdp::rows();
        let rows_changed = rows.as_ref().is_some_and(|r| *r != self.rows);
        let mut resized = match rows {
            Some(r) if rows_changed => self.take_rows(r),
            _ => false,
        };
        let pc_rows = pcview::rows();
        let pc_changed = pc_rows != self.pc_rows;
        if pc_changed {
            resized |= self.take_pc_rows(pc_rows);
        }
        let share = Share::read();
        let share_changed = share != self.share;
        if share_changed {
            resized |= self.take_share(share);
        }
        if rows_changed || pc_changed || share_changed || now != self.painted || crate::rdp::summary() != self.painted_rdp || Some(update::status()) != self.painted_update {
            invalidate(self.hwnd);
        }
        if unsafe { IsWindowVisible(self.hwnd).as_bool() } {
            rdp::check_if_due();
        }
        resized
    }

    /// Hesap kartının şekilleri: başlık çizgisi, ana anahtar, satırlar, kaydırma çubuğu.
    fn paint_list(&self, c: &mut Canvas, p: &Palette, which: L, l: &ListLayout, on: bool) {
        let s = self.scale;
        let b0 = l.card;
        switch(c, l.switch, on, p.accent, p.switch_off, s);
        separator(c, b0[0] + 16.0 * s, b0[2], b0[1] + (RDP_HEAD - 2.0) * s, p.separator, s);
        let (online, checking) = if self.light { (hex(0x34C759), hex(0xFFCC00)) } else { (hex(0x30D158), hex(0xFFD60A)) };
        let (rows, scroll) = self.list(which);
        for ((i, row), b) in rows.iter().enumerate().skip(scroll).zip(&l.rows) {
            let cy = (b[1] + b[3]) / 2.0;
            if matches!(self.hover, Some(Ctl::Row(w, n) | Ctl::RowSwitch(w, n) | Ctl::RowMore(w, n)) if n == i && w == which) {
                let a = if self.pressed == Some(Ctl::Row(which, i)) { 0.7 } else { 1.0 };
                card_bg_alpha(c, *b, p.field, 10.0 * s, a * 0.6);
            }
            let color = match row.online {
                Some(true) => online,
                Some(false) => p.secondary,
                None => checking,
            };
            let (dx, r) = (b[0] + 16.0 * s, 4.5 * s);
            c.draw_in([dx - r - 1.0, cy - r - 1.0, dx + r + 1.0, cy + r + 1.0], color, 1.0, |x, y| fill(((x - dx).powi(2) + (y - cy).powi(2)).sqrt() - r));
            // Görev çubuğu ikonundaki harf: hangi ikonun hangisi olduğu buradan da görülür.
            if !row.badge.is_empty() {
                crate::badge::draw(c, (b[0] + 37.0 * s).round(), cy.round(), s, &row.badge, p.text, p.card);
            }
            switch(c, row_switch(b, s), row.shown, p.accent, p.switch_off, s);
            if !on {
                // Ana anahtar kapalı: satır anahtarı soluk (tıklanmaz).
                card_bg_alpha(c, row_switch(b, s), p.card, 14.0 * s, 0.6);
            }
            let m = row_more(b, s);
            let (mx, my) = ((m[0] + m[2]) / 2.0, (m[1] + m[3]) / 2.0);
            if self.hover == Some(Ctl::RowMore(which, i)) {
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
        let n = rows.len();
        if let (Some(first), Some(last)) = (l.rows.first(), l.rows.last()) {
            let vis = l.rows.len();
            if n > vis {
                let (top, bottom) = (first[1] + 4.0 * s, last[3] - 4.0 * s);
                let len = ((bottom - top) * vis as f32 / n as f32).max(20.0 * s);
                let y0 = top + (bottom - top - len) * scroll as f32 / (n - vis) as f32;
                card_bg_alpha(c, [b0[2] - 6.0 * s, y0, b0[2] - 3.0 * s, y0 + len], p.secondary, 1.5 * s, 0.5);
            }
        }
    }

    /// Hesap kartının metinleri.
    #[allow(clippy::too_many_arguments)]
    unsafe fn list_texts(&self, mem: HDC, p: &Palette, l: &ListLayout, which: L, title: &str, status: &str, empty: &str) {
        let (s, f) = (self.scale, &self.fonts);
        let b0 = l.card;
        let tx = b0[0] + 62.0 * s;
        text(mem, f.name, p.text, title, [tx, b0[1] + 12.0 * s, b0[2] - 80.0 * s, b0[1] + 33.0 * s], DT_LEFT);
        text(mem, f.small, p.secondary, status, [tx, b0[1] + 33.0 * s, b0[2] - 80.0 * s, b0[1] + 53.0 * s], DT_LEFT | DT_END_ELLIPSIS);
        let (rows, scroll) = self.list(which);
        for (row, b) in rows.iter().skip(scroll).zip(&l.rows) {
            let cy = (b[1] + b[3]) / 2.0;
            let (lx, right) = (b[0] + 54.0 * s, row_switch(b, s)[0] - 8.0 * s);
            let sub = if row.open { format!("{} · {}", row.sub, t("açık", "open")) } else { row.sub.clone() };
            text(mem, f.name, p.text, &row.label, [lx, b[1] + 6.0 * s, right, cy + 1.0 * s], DT_LEFT | DT_END_ELLIPSIS);
            text(mem, f.small, p.secondary, &sub, [lx, cy + 1.0 * s, right, b[3] - 6.0 * s], DT_LEFT | DT_END_ELLIPSIS);
        }
        if rows.is_empty() {
            text(mem, f.small, p.secondary, empty, l.line, DT_LEFT);
        }
    }

    /// Paylaşım kartının metinleri: durum, kod, bağlı cihaz, güvenilen cihazlar.
    unsafe fn share_texts(&self, mem: HDC, p: &Palette, l: &ShareLayout) {
        let (s, f) = (self.scale, &self.fonts);
        let b0 = l.card;
        let tx = b0[0] + 62.0 * s;
        let status = if self.share.on { t("Açık · onayladığınız cihazlar bağlanabilir", "On · devices you approve can connect") } else { t("Kapalı", "Off") };
        let problem = self.share.problem.as_deref();
        text(mem, f.name, p.text, t("Bu bilgisayarı paylaş", "Share this computer"), [tx, b0[1] + 12.0 * s, b0[2] - 80.0 * s, b0[1] + 33.0 * s], DT_LEFT);
        text(mem, f.small, if problem.is_some() { p.danger } else { p.secondary }, problem.unwrap_or(status), [tx, b0[1] + 33.0 * s, b0[2] - 80.0 * s, b0[1] + 53.0 * s], DT_LEFT | DT_END_ELLIPSIS);
        if !self.share.on {
            return;
        }
        text(mem, f.big, p.text, &pcview::format_code(&self.share.code), l.code, DT_LEFT);
        text(mem, f.small, p.text, t("Kopyala", "Copy"), l.copy, DT_CENTER);
        if let Some(name) = &self.share.active {
            text(mem, f.body, p.text, &tf("{} bağlı", "{} is connected", &[name]), l.active, DT_LEFT | DT_END_ELLIPSIS);
            text(mem, f.small, p.danger, t("Bağlantıyı kes", "Disconnect"), l.kick, DT_CENTER);
        }
        text(mem, f.body, p.text, t("Pano ve dosya paylaşımına izin ver", "Allow clipboard and file sharing"), l.files, DT_LEFT | DT_END_ELLIPSIS);
        text(mem, f.body, p.text, t("Bağlanılınca kapalı monitörleri devre dışı bırak", "Disable monitors that are off while connected"), l.displays, DT_LEFT | DT_END_ELLIPSIS);
        text(mem, f.small, p.secondary, t("Güvenilen cihazlar", "Trusted devices"), l.trust_head, DT_LEFT);
        if self.share.trusted.is_empty() {
            if let Some(b) = l.trusted.first() {
                text(mem, f.small, p.secondary, t("Henüz güvenilen cihaz yok.", "No trusted devices yet."), *b, DT_LEFT);
            }
            return;
        }
        for (d, b) in self.share.trusted.iter().zip(&l.trusted) {
            let (right, cy) = (auto_rect(b, s)[0] - 8.0 * s, (b[1] + b[3]) / 2.0);
            let policy = if d.auto { t("Sorusuz", "Without asking") } else { t("Her seferinde sor", "Ask every time") };
            text(mem, f.body, p.text, &d.name, [b[0], b[1] + 4.0 * s, right, cy + 1.0 * s], DT_LEFT | DT_END_ELLIPSIS);
            text(mem, f.small, p.secondary, &format!("{policy} · {}", d.ip), [b[0], cy + 1.0 * s, right, b[3] - 4.0 * s], DT_LEFT | DT_END_ELLIPSIS);
            text(mem, f.small, p.text, t("Unut", "Forget"), forget_rect(b, s), DT_CENTER);
        }
    }

    fn paint(&mut self) {
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut rc);
            let (w, h) = (width(&rc), height(&rc));
            if w <= 0 || h <= 0 {
                return;
            }
            // İçerik kısaldıysa sayfa sınırın ötesinde kalmasın.
            let limit = page_limit(total_height(), h, self.scale);
            PAGE.with(|c| c.set(c.get().clamp(0.0, limit)));
            let s = self.scale;
            let p = palette(self.light);
            let l = layout(s, &self.share);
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
            for card in [l.mac, l.rdp.card, l.pc.card, l.share.card, l.general] {
                card_bg(&mut c, card, p.card, 14.0 * s);
            }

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

            // Hesap kartları: ana ikon anahtarı, satırlar (çevrimiçi noktası, görev çubuğu rengi, ikon anahtarı, menü),
            // alt düğmeler.
            let (rb, pb) = (l.rdp.card, l.pc.card);
            badge(&mut c, rb[0] + 16.0 * s, rb[1] + 15.0 * s, s, hex(0x0078D4), Device::RdpSetup);
            badge(&mut c, pb[0] + 16.0 * s, pb[1] + 15.0 * s, s, hex(0x5E5CE6), Device::PcSetup);
            self.paint_list(&mut c, &p, L::Rdp, &l.rdp, crate::rdp::enabled());
            self.paint_list(&mut c, &p, L::Pc, &l.pc, pcview::enabled());
            let alpha = |ctl: Ctl| if self.pressed == Some(ctl) { 0.75 } else if self.hover == Some(ctl) { 0.88 } else { 1.0 };
            card_bg_alpha(&mut c, l.rdp.add, p.accent, 8.0 * s, alpha(Ctl::Add(L::Rdp)));
            card_bg_alpha(&mut c, l.rdp.scan, p.field, 8.0 * s, alpha(Ctl::RdpScan));
            card_bg_alpha(&mut c, l.pc.add, p.accent, 8.0 * s, alpha(Ctl::Add(L::Pc)));

            // Paylaşım kartı.
            let sb = l.share.card;
            badge(&mut c, sb[0] + 16.0 * s, sb[1] + 15.0 * s, s, hex(0x34C759), Device::PcSetup);
            switch(&mut c, l.share.switch, self.share.on, p.accent, p.switch_off, s);
            if self.share.on {
                separator(&mut c, sb[0] + 16.0 * s, sb[2], sb[1] + (SHARE_HEAD - 2.0) * s, p.separator, s);
                card_bg_alpha(&mut c, l.share.copy, p.field, 8.0 * s, alpha(Ctl::ShareCopy));
                switch(&mut c, l.share.files_switch, self.share.files, p.accent, p.switch_off, s);
                switch(&mut c, l.share.displays_switch, self.share.displays, p.accent, p.switch_off, s);
                if self.share.active.is_some() {
                    card_bg_alpha(&mut c, l.share.kick, p.field, 8.0 * s, alpha(Ctl::ShareKick));
                }
                for ((i, b), d) in l.share.trusted.iter().enumerate().zip(&self.share.trusted) {
                    switch(&mut c, auto_rect(b, s), d.auto, p.accent, p.switch_off, s);
                    card_bg_alpha(&mut c, forget_rect(b, s), p.field, 8.0 * s, alpha(Ctl::Forget(i)));
                }
            }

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

            // Başlık şeridi sabit: altına kayan kartların üstünü örter.
            let (wf, hf, top) = (w as f32, h as f32, TITLE_H * s);
            c.draw_in([0.0, 0.0, wf, top], p.bg, 1.0, |_, _| 1.0);
            if self.hover == Some(Ctl::Close) {
                let b = l.close;
                let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
                c.draw_in(b, p.field, 1.0, |x, y| fill(((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - 14.0 * s));
            }
            close_glyph(&mut c, l.close, p.secondary, s);
            // Sayfa kayabiliyorsa sağda ince konum çubuğu.
            let total = total_height();
            let limit = page_limit(total, h, s);
            if limit > 0.0 {
                let track = hf - top - 8.0 * s;
                let len = (track * (hf / s - TITLE_H) / (total - TITLE_H)).clamp(24.0 * s, track);
                let y0 = top + 4.0 * s + (track - len) * (page() / limit).clamp(0.0, 1.0);
                card_bg_alpha(&mut c, [wf - 5.0 * s, y0, wf - 2.0 * s, y0 + len], p.secondary, 1.5 * s, 0.5);
            }

            blit(self.hwnd, w, h, &c, |mem| {
                // Metinler: kart metinleri başlık şeridinin altında kırpılır.
                let f = &self.fonts;
                let saved = SaveDC(mem);
                IntersectClipRect(mem, 0, top as i32, w, h);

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

                self.list_texts(mem, &p, &l.rdp, L::Rdp, t("Uzak Masaüstü", "Remote Desktop"), &rdp_status, t("Henüz hesap yok.", "No accounts yet."));
                text(mem, f.body, [1.0, 1.0, 1.0], t("+ Hesap ekle", "+ Add account"), l.rdp.add, DT_CENTER);
                text(mem, f.body, p.text, t("Ağı tara", "Scan network"), l.rdp.scan, DT_CENTER);
                self.list_texts(mem, &p, &l.pc, L::Pc, t("Windows bilgisayarlar", "Windows computers"), &pcview::summary(), t("Henüz bilgisayar yok.", "No computers yet."));
                text(mem, f.body, [1.0, 1.0, 1.0], t("+ Bilgisayar ekle", "+ Add a computer"), l.pc.add, DT_CENTER);
                self.share_texts(mem, &p, &l.share);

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
                let _ = RestoreDC(mem, saved);
                text(mem, f.title, p.text, "Ayna", [20.0 * s, 16.0 * s, 300.0 * s, 42.0 * s], DT_LEFT);
                let version = match update::build() {
                    0 => t("geliştirme", "development").to_string(),
                    n => format!("{} {n}", t("sürüm", "version")),
                };
                text(mem, f.small, p.secondary, &version, [140.0 * s, 16.0 * s, (W - 52.0) * s, 42.0 * s], DT_RIGHT);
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
        Device::Pc(_) | Device::PcSetup => taskbar::draw_pc(c, cx, cy + 1.0 * s, s * 1.05, [1.0, 1.0, 1.0]),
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

    /// Pencere çalışma alanını hiç aşmaz; Genel kartın altı sayfa kaydırmasıyla hep görülebilir.
    #[test]
    fn settings_fit_small_screens() {
        // (ekran, ölçek, fiziksel çalışma alanı yüksekliği: ekran − görev çubuğu 48 mantıksal px)
        let screens = [("1366×768 %100", 1.0f32, 768 - 48), ("1920×1080 %125", 1.25, 1080 - 60), ("1920×1080 %150", 1.5, 1080 - 72)];
        // En az (listeler boş, paylaşım kapalı) ve dolu içerik (6+6 satır, paylaşım açık, bağlı cihaz, 8 güvenilen).
        let full_share = Share {
            on: true,
            code: "123456789".into(),
            active: Some("x".into()),
            files: true,
            displays: true,
            problem: None,
            trusted: (0..8).map(|i| crate::pchost::Device { id: i.to_string(), name: "c".into(), ip: "10.0.0.2".into(), auto: i % 2 == 0 }).collect(),
        };
        let contents = [
            ("boş", TITLE_H + MAC_H + GAP + list_height(0) + GAP + list_height(0) + GAP + SHARE_HEAD + GAP + GENERAL_H + PAD),
            ("dolu", TITLE_H + MAC_H + GAP + list_height(9) + GAP + list_height(9) + GAP + full_share.height() + GAP + GENERAL_H + PAD),
        ];
        for (name, s, work) in screens {
            for (what, total) in contents {
                let h = window_height(total, work, s);
                let limit = page_limit(total, h, s);
                println!("{name}, {what}: içerik {total} px, pencere {h} px (alan {work}), kaydırma {limit:.0} px");
                assert!(h <= work, "{name} {what}: pencere çalışma alanını aşıyor");
                // En alta kaydırınca içeriğin sonu (Genel kartın altı) pencerenin içinde.
                assert!(total - limit <= h as f32 / s + 0.5, "{name} {what}: Genel kart görülemiyor");
            }
        }
        // İçerik sığıyorsa pencere içerik kadar ve kaydırma yok.
        assert_eq!(window_height(500.0, 1000, 1.0), 500);
        assert_eq!(page_limit(500.0, 500, 1.0), 0.0);
    }

    #[test]
    fn empty_text_is_safe() {
        unsafe {
            let dc = CreateCompatibleDC(HDC::default());
            text(dc, HFONT::default(), [0.0; 3], "", [0.0, 0.0, 10.0, 10.0], DT_LEFT);
            let _ = DeleteDC(dc);
        }
    }
}
