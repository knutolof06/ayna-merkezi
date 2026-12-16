//! Windows'tan Windows'a: başka bir bilgisayardaki Ayna'nın paylaştığı ekranı izleyen pencere (sunucu `pchost`).
//!
//! Mac penceresi gibi çerçevesiz ve yuvarlak köşeli, görev çubuğundaki ikonun monitöründe alt ortada,
//! Mac'in boyut ayarıyla. Her bilgisayarın kendi penceresi ve kendi bağlantısı (`mac::Mac`, `Kind::Pc`)
//! var. Bağlı değilken pencerede form (ad, 9 haneli kod); ilk eşleşmede iki ekranda aynı görünen doğrulama
//! kodu. Bağlıyken görüntü, fare, tekerlek ve (pencere öndeyken) klavye karşıya gider; imleç karşının
//! şeklini alır. Üst kenarda ince şerit: ad, tam ekran, bağlantıyı kes, gizle.
//!
//! Liste kayıt defterinde (`PcListesi`, satır başına `ad\tkod`); görev çubuğunda gizlenenler ayrı
//! (`PcGizliIkonlar`), ikonların ana anahtarı `PcIkonlar`. Bu pencere Mac penceresi değildir: Mac'e geçiş
//! tuşu (`control`) onu Mac penceresi listesine almaz.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::EM_LIMITTEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gst::{self, Player};
use crate::hub::{self, card_bg, card_bg_alpha, colorref, hit, palette, point, text, to_rect, Fonts, WM_MOUSELEAVE};
use crate::i18n::{t, tf};
use crate::mac::{self, Kind, Mac, State};
use crate::macview;
use crate::rdp::{self, MenuFrom, Row};
use crate::taskbar::{self, draw_pc, Canvas};
use crate::util::{self, height, width};

const CLASS: PCWSTR = w!("iPhoneAyna.PcPencere");
const BAR_CLASS: PCWSTR = w!("iPhoneAyna.PcSerit");
const LIST_SETTING: PCWSTR = w!("PcListesi");
const HIDDEN_SETTING: PCWSTR = w!("PcGizliIkonlar");
/// Windows bilgisayar ikonlarının ana anahtarı: kapalıyken hiçbiri (ekleme ikonu da) görünmez.
const ICONS_SETTING: PCWSTR = w!("PcIkonlar");
const MAX_PCS: usize = 32;

const TIMER_TICK: usize = 1;
const TIMER_BAR: usize = 2;
const TICK_MS: u32 = 250;
const BAR_MS: u32 = 100;
const BAR_H: f32 = 36.0;
const EDGE: f32 = 6.0;
const BAR_LINGER: Duration = Duration::from_millis(600);
const DEFAULT_ASPECT: f32 = 16.0 / 9.0;

// ---------------------------------------------------------------------------------------------
// Liste: saf işlevler.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// Boş olabilir: o zaman kod gösterilir.
    pub name: String,
    /// Öbür bilgisayarın 9 haneli kodu (`pchost::code`); listede tekil, ikonun anahtarı.
    pub code: String,
}

impl Entry {
    pub fn label(&self) -> String {
        if self.name.is_empty() {
            format_code(&self.code)
        } else {
            self.name.clone()
        }
    }
}

/// `pchost`'un ürettiği biçim: 9 rakam, sıfırla başlamaz.
pub fn valid_code(c: &str) -> bool {
    c.len() == 9 && c.bytes().all(|b| b.is_ascii_digit()) && !c.starts_with('0')
}

/// "123 456 789".
pub fn format_code(c: &str) -> String {
    let chars: Vec<char> = c.chars().collect();
    chars.chunks(3).map(|g| g.iter().collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// Satır başına `ad\tkod`; geçersiz kodlu ve yinelenen satırlar atlanır.
pub fn parse(list: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for line in list.lines() {
        let mut f = line.split('\t').map(rdp::clean);
        let name = f.next().unwrap_or_default();
        let code: String = f.next().unwrap_or_default().chars().filter(|c| !c.is_whitespace()).collect();
        if valid_code(&code) && !out.iter().any(|e| e.code == code) {
            out.push(Entry { name, code });
        }
        if out.len() == MAX_PCS {
            break;
        }
    }
    out
}

pub fn serialize(list: &[Entry]) -> String {
    list.iter().map(|e| format!("{}\t{}", rdp::clean(&e.name), e.code)).collect::<Vec<_>>().join("\n")
}

// ---------------------------------------------------------------------------------------------
// Ayarlar.

thread_local! {
    static LIST: RefCell<Option<Vec<Entry>>> = const { RefCell::new(None) };
    static HIDDEN: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    static VIEWS: RefCell<Vec<View>> = const { RefCell::new(Vec::new()) };
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
    /// Ad ve kod alanlarının özgün pencere işlevi (ikisi de EDIT).
    static EDIT_PREV: Cell<isize> = const { Cell::new(0) };
    static EDIT_BRUSH: Cell<isize> = const { Cell::new(0) };
}

pub fn list() -> Vec<Entry> {
    if let Some(v) = LIST.with(|l| l.borrow().clone()) {
        return v;
    }
    let v = util::read_text_setting(LIST_SETTING).map(|s| parse(&s)).unwrap_or_default();
    LIST.with(|l| *l.borrow_mut() = Some(v.clone()));
    v
}

fn save_list(v: Vec<Entry>) {
    if !util::write_text_setting(LIST_SETTING, &serialize(&v)) {
        util::log("Windows bilgisayar listesi kaydedilemedi.");
    }
    LIST.with(|l| *l.borrow_mut() = Some(v));
    push_taskbar();
}

fn hidden() -> Vec<String> {
    if let Some(v) = HIDDEN.with(|h| h.borrow().clone()) {
        return v;
    }
    let v = util::read_text_setting(HIDDEN_SETTING).map(|s| rdp::parse_hidden(&s)).unwrap_or_default();
    HIDDEN.with(|h| *h.borrow_mut() = Some(v.clone()));
    v
}

fn write_hidden(keys: Vec<String>) {
    if !util::write_text_setting(HIDDEN_SETTING, &rdp::serialize_hidden(&keys)) {
        util::log("Windows bilgisayar ikon ayarı kaydedilemedi.");
    }
    HIDDEN.with(|h| *h.borrow_mut() = Some(keys));
}

pub fn enabled() -> bool {
    util::read_setting(ICONS_SETTING) != Some(0)
}

/// Windows bilgisayar ikonlarının ana anahtarı (Ayarlar).
pub fn set_enabled(on: bool) {
    util::write_setting(ICONS_SETTING, u32::from(on));
    push_taskbar();
}

pub fn icon_shown(code: &str) -> bool {
    !hidden().iter().any(|k| k == code)
}

pub fn set_icon_shown(code: &str, shown: bool) {
    let mut keys = hidden();
    keys.retain(|k| k != code);
    if !shown {
        keys.push(code.to_string());
    }
    write_hidden(keys);
    push_taskbar();
}

fn push_taskbar() {
    taskbar::set_pcs(enabled(), list().iter().map(|e| (e.code.clone(), e.label())).collect(), hidden());
}

/// Açılışta: görev çubuğuna bilgisayarların ikonları bildirilir.
pub fn init() {
    push_taskbar();
}

/// Ayarlar penceresindeki kısa durum.
pub fn summary() -> String {
    if !enabled() {
        return t("Kapalı", "Off").into();
    }
    match list().len() {
        0 => t("Görev çubuğunda; henüz bilgisayar yok", "On the taskbar; no computers yet").into(),
        n => tf("Görev çubuğunda · {} bilgisayar", "On the taskbar · {} computers", &[&n]),
    }
}

/// Ayarlar penceresindeki satırlar (anahtar: kod).
pub fn rows() -> Vec<Row> {
    let hidden = hidden();
    list()
        .iter()
        .map(|e| {
            let connected = find(&e.code).and_then(|h| with(h, |v| v.mac.connected())).unwrap_or(false);
            Row {
                key: e.code.clone(),
                label: e.label(),
                sub: format_code(&e.code),
                online: Some(connected),
                shown: !hidden.contains(&e.code),
                open: connected,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Pencere durumu.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ctl {
    /// Bağlan / Yeniden bağlan / Vazgeç.
    Button,
    /// Doğrulama kodu adımında "Kodlar aynı".
    Yes,
    Full,
    Disconnect,
    Hide,
}

struct View {
    /// Listedeki kodu; yoksa henüz kaydedilmemiş (giriş ekranı).
    code: Option<String>,
    title: String,
    hwnd: HWND,
    video: HWND,
    bar: HWND,
    name_edit: HWND,
    code_edit: HWND,
    mac: Mac,
    scale: f32,
    fonts: Fonts,
    hover: Option<Ctl>,
    pressed: Option<Ctl>,
    tracking: bool,
    bar_tracking: bool,
    bar_shown: bool,
    bar_left: Option<Instant>,
    /// Karşıda basılı tuşlar ve fare düğmeleri (pencere odağı kaybedince bırakılır).
    keys: Vec<u16>,
    buttons: u8,
    last_pos: (u16, u16),
    /// AltGr'nin sahte sol Ctrl'ü karşıya gitmez.
    fake_ctrl: bool,
    cursor: HCURSOR,
    /// Kullanıcı kesti: kendiliğinden yeniden bağlanılmaz.
    user_closed: bool,
    reconnect_at: Option<Instant>,
    backoff: Duration,
    /// İlk eşleşmede "Kodlar aynı" denildi.
    decided: bool,
    seen: Option<State>,
    /// Tam ekrandan önceki pencere yeri.
    full: Option<RECT>,
    error: String,
    /// Görüntü duraklatıldı (pencere gizli): görünür olunca sürer.
    paused: bool,
}

fn with<R>(hwnd: HWND, f: impl FnOnce(&mut View) -> R) -> Option<R> {
    VIEWS.with(|c| c.try_borrow_mut().ok().and_then(|mut v| v.iter_mut().find(|x| x.hwnd == hwnd || x.bar == hwnd).map(f)))
}

fn find(code: &str) -> Option<HWND> {
    VIEWS.with(|c| c.try_borrow().ok().and_then(|v| v.iter().find(|x| x.code.as_deref() == Some(code)).map(|x| x.hwnd)))
}

fn find_setup() -> Option<HWND> {
    VIEWS.with(|c| c.try_borrow().ok().and_then(|v| v.iter().find(|x| x.code.is_none()).map(|x| x.hwnd)))
}

fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

/// Bilgisayarın görünür penceresi (ikonun alt göstergesi).
pub fn frame(code: &str) -> Option<HWND> {
    find(code).filter(|h| visible(*h))
}

/// Görünür giriş ekranı (ekleme ikonunun göstergesi).
pub fn setup_window() -> HWND {
    find_setup().filter(|h| visible(*h)).unwrap_or_default()
}

/// Görev çubuğu ikonu: pencere öndeyse gizlenir; değilse gösterilir, bağlı değilse bağlanılır.
pub fn icon_click(code: &str, moved: bool) {
    unsafe {
        match find(code) {
            Some(h) if !moved && visible(h) && GetForegroundWindow() == h => hide(h),
            Some(h) => {
                show(h);
                start(h);
            }
            None => {
                if let Some(h) = create(Some(code.to_string())) {
                    start(h);
                }
            }
        }
    }
}

/// Giriş ekranı: yeni bilgisayar (açıksa öne gelir, yazılanlar silinmez).
pub fn open_setup() {
    unsafe {
        match find_setup() {
            Some(h) => show(h),
            None => {
                create(None);
            }
        }
    }
}

/// Bilgisayarın penceresi formuyla açılır (bağlıysa önce kesilir): ad ya da kod değiştirilebilir.
pub fn open_edit(code: &str) {
    unsafe {
        let h = match find(code) {
            Some(h) => h,
            None => match create(Some(code.to_string())) {
                Some(h) => h,
                None => return,
            },
        };
        let edits = with(h, |v| {
            v.user_closed = true;
            v.reconnect_at = None;
            v.error.clear();
            v.mac.disconnect();
            [v.name_edit, v.code_edit]
        });
        // Alanlar kayıtlı ad ve kodla (yarım kalmış bir yazım değil).
        if let (Some([name_edit, code_edit]), Some(e)) = (edits, list().into_iter().find(|e| e.code == code)) {
            for (edit, value) in [(name_edit, e.name), (code_edit, e.code)] {
                let w = util::wide(&value);
                let _ = SetWindowTextW(edit, PCWSTR(w.as_ptr()));
            }
        }
        show(h);
        refresh(h);
    }
}

/// Uygulama kapanırken bağlantılar kesilir.
pub fn shutdown() {
    let all: Vec<HWND> = VIEWS.with(|c| c.try_borrow().map(|v| v.iter().map(|x| x.hwnd).collect()).unwrap_or_default());
    for h in all {
        unsafe { destroy(h) };
    }
}

/// Bağlı değilse ve kullanıcı kesmediyse bağlanır (ikon tıklaması).
unsafe fn start(h: HWND) {
    let code = with(h, |v| {
        let idle = matches!(v.mac.state(), State::Idle | State::Failed(_));
        (idle && v.code.is_some()).then(|| {
            v.error.clear();
            v.user_closed = false;
            v.backoff = Duration::from_secs(3);
            v.decided = false;
            v.code.clone().unwrap_or_default()
        })
    })
    .flatten();
    if let Some(code) = code {
        with(h, |v| v.mac.connect(&code));
        refresh(h);
    }
}

unsafe fn register(instance: HINSTANCE) {
    if REGISTERED.with(|r| r.replace(true)) {
        return;
    }
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc),
        hInstance: instance,
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        hIcon: taskbar::app_icon(32),
        hIconSm: taskbar::app_icon(16),
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    let bc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(bar_proc),
        hInstance: instance,
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        lpszClassName: BAR_CLASS,
        ..Default::default()
    };
    RegisterClassExW(&bc);
    let brush = CreateSolidBrush(colorref(palette(false).field));
    EDIT_BRUSH.with(|b| b.set(brush.0 as isize));
}

/// Pencerelerin görünmeyen sahibi: görev çubuğu düğmesi olmaz (giriş bilgisayarın ikonu).
unsafe fn owner(instance: HINSTANCE) -> HWND {
    let h = HWND(OWNER.with(|o| o.get()) as _);
    if !h.is_invalid() && IsWindow(h).as_bool() {
        return h;
    }
    let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 0, 0, HWND::default(), HMENU::default(), instance, None)
        .unwrap_or_default();
    OWNER.with(|o| o.set(h.0 as isize));
    h
}

unsafe fn create(code: Option<String>) -> Option<HWND> {
    let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
    register(instance);
    let entry = code.as_ref().and_then(|c| list().into_iter().find(|e| &e.code == c));
    let title = entry.as_ref().map_or_else(|| "Windows".to_string(), |e| e.label());
    let wt = util::wide(&title);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        CLASS,
        PCWSTR(wt.as_ptr()),
        WS_POPUP | WS_CLIPCHILDREN,
        0,
        0,
        800,
        500,
        owner(instance),
        HMENU::default(),
        instance,
        None,
    )
    .ok()?;
    let dark = BOOL::from(true);
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
    // Görüntü bu çocuk pencereye çizilir (Mac penceresinin sınıfı); devre dışı: fare bu pencereye gelir.
    let video = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        macview::VIDEO_CLASS,
        w!(""),
        WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        0,
        0,
        10,
        10,
        hwnd,
        HMENU::default(),
        instance,
        None,
    )
    .unwrap_or_default();
    let edit = |style: u32, limit: usize, value: &str| {
        let e = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32 | style),
            0,
            0,
            10,
            10,
            hwnd,
            HMENU::default(),
            instance,
            None,
        )
        .unwrap_or_default();
        SendMessageW(e, EM_LIMITTEXT, WPARAM(limit), LPARAM(0));
        let v = util::wide(value);
        let _ = SetWindowTextW(e, PCWSTR(v.as_ptr()));
        let prev = SetWindowLongPtrW(e, GWLP_WNDPROC, edit_proc as *const () as isize);
        EDIT_PREV.with(|p| p.set(prev));
        e
    };
    let name_edit = edit(ES_CENTER as u32, 64, entry.as_ref().map_or("", |e| e.name.as_str()));
    // 11: boşluklu yapıştırma ("123 456 789") kesilmesin; rakamlar `go`'da süzülür.
    let code_edit = edit((ES_CENTER | ES_NUMBER) as u32, 11, entry.as_ref().map_or("", |e| e.code.as_str()));
    let bar = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        BAR_CLASS,
        w!(""),
        WS_POPUP,
        0,
        0,
        10,
        10,
        hwnd,
        HMENU::default(),
        instance,
        None,
    )
    .unwrap_or_default();
    let corner = DWMWCP_ROUNDSMALL;
    let _ = DwmSetWindowAttribute(bar, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
    let _ = DwmSetWindowAttribute(bar, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
    // Önce ikonun monitörüne: ölçek oradan okunur.
    if let Some(info) = monitor_info(code.as_deref()) {
        let work = info.rcWork;
        let _ = SetWindowPos(hwnd, HWND::default(), work.left + 40, work.top + 40, 100, 100, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    let scale = util::scale(hwnd);
    let fonts = Fonts::new(scale);
    for e in [name_edit, code_edit] {
        SendMessageW(e, WM_SETFONT, WPARAM(fonts.code.0 as usize), LPARAM(0));
    }
    VIEWS.with(|c| {
        c.borrow_mut().push(View {
            code,
            title,
            hwnd,
            video,
            bar,
            name_edit,
            code_edit,
            mac: Mac::new_pc(hwnd),
            scale,
            fonts,
            hover: None,
            pressed: None,
            tracking: false,
            bar_tracking: false,
            bar_shown: false,
            bar_left: None,
            keys: Vec::new(),
            buttons: 0,
            last_pos: (u16::MAX / 2, u16::MAX / 2),
            fake_ctrl: false,
            cursor: HCURSOR::default(),
            user_closed: false,
            reconnect_at: None,
            backoff: Duration::from_secs(3),
            decided: false,
            seen: None,
            full: None,
            error: String::new(),
            paused: false,
        })
    });
    SetTimer(hwnd, TIMER_TICK, TICK_MS, None);
    show(hwnd);
    update_mode(hwnd);
    Some(hwnd)
}

/// Bilgisayarın görev çubuğu ikonunun (yoksa herhangi bir Windows ikonunun) monitörü; yoksa imlecinki.
unsafe fn monitor_info(code: Option<&str>) -> Option<MONITORINFO> {
    let mon = match taskbar::pc_icon_rect(code) {
        Some(a) => MonitorFromRect(&a, MONITOR_DEFAULTTOPRIMARY),
        None => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY)
        }
    };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    GetMonitorInfoW(mon, &mut info).as_bool().then_some(info)
}

/// Mac penceresi gibi: alt ortada, Mac'in boyut ayarıyla, görüntünün oranında; %100'de köşesiz. Tam ekranda monitör.
unsafe fn place(hwnd: HWND) {
    let Some((code, aspect, full)) = with(hwnd, |v| (v.code.clone(), v.mac.screen().map(|(w, h)| w as f32 / h.max(1) as f32), v.full.is_some())) else {
        return;
    };
    if full {
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        let r = info.rcMonitor;
        let _ = SetWindowPos(hwnd, HWND_TOP, r.left, r.top, width(&r), height(&r), util::place_flags(hwnd));
        macview::square_when_full(hwnd, 100);
        layout(hwnd);
        return;
    }
    let Some(info) = monitor_info(code.as_deref()) else { return };
    let work = info.rcWork;
    if !visible(hwnd) {
        let _ = SetWindowPos(hwnd, HWND::default(), work.left + 40, work.top + 40, 100, 100, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    let scale = util::scale(hwnd);
    rescale(hwnd, scale);
    let m = info.rcMonitor;
    let aspect = aspect.unwrap_or(width(&m) as f32 / height(&m).max(1) as f32);
    let pct = macview::size_percent();
    let (x, y, w, h) = macview::bottom_center(&work, pct, aspect, scale);
    let _ = SetWindowPos(hwnd, HWND_TOP, x, y, w, h, util::place_flags(hwnd));
    macview::square_when_full(hwnd, pct);
    layout(hwnd);
}

unsafe fn rescale(hwnd: HWND, scale: f32) {
    let Some(edits) = with(hwnd, |v| {
        if (v.scale - scale).abs() < 0.01 {
            return None;
        }
        v.fonts.delete();
        v.fonts = Fonts::new(scale);
        v.scale = scale;
        Some(([v.name_edit, v.code_edit], v.fonts.code))
    })
    .flatten() else {
        return;
    };
    for e in edits.0 {
        SendMessageW(e, WM_SETFONT, WPARAM(edits.1 .0 as usize), LPARAM(1));
    }
}

/// Form düzeni (fiziksel piksel): ortada sütun.
struct Form {
    glyph: (f32, f32),
    title: [f32; 4],
    subtitle: [f32; 4],
    name_label: [f32; 4],
    name: [f32; 4],
    code_label: [f32; 4],
    code: [f32; 4],
    sas: [f32; 4],
    button: [f32; 4],
    yes: [f32; 4],
    no: [f32; 4],
    note: [f32; 4],
}

fn form_layout(c: &RECT, s: f32) -> Form {
    let (w, h) = (width(c) as f32, height(c) as f32);
    let col = (360.0 * s).min(w - 40.0 * s);
    let (x0, x1) = ((w - col) / 2.0, (w + col) / 2.0);
    let top = (h / 2.0 - 170.0 * s).max(12.0 * s);
    let mid = (x0 + x1) / 2.0;
    Form {
        glyph: (w / 2.0, top + 30.0 * s),
        title: [x0 - 40.0 * s, top + 64.0 * s, x1 + 40.0 * s, top + 94.0 * s],
        subtitle: [x0 - 60.0 * s, top + 96.0 * s, x1 + 60.0 * s, top + 136.0 * s],
        name_label: [x0 + 30.0 * s, top + 142.0 * s, x1 - 30.0 * s, top + 160.0 * s],
        name: [x0 + 30.0 * s, top + 162.0 * s, x1 - 30.0 * s, top + 198.0 * s],
        code_label: [x0 + 30.0 * s, top + 206.0 * s, x1 - 30.0 * s, top + 224.0 * s],
        code: [x0 + 30.0 * s, top + 226.0 * s, x1 - 30.0 * s, top + 266.0 * s],
        sas: [x0, top + 150.0 * s, x1, top + 210.0 * s],
        button: [x0 + 30.0 * s, top + 280.0 * s, x1 - 30.0 * s, top + 318.0 * s],
        yes: [x0 + 30.0 * s, top + 280.0 * s, mid - 6.0 * s, top + 318.0 * s],
        no: [mid + 6.0 * s, top + 280.0 * s, x1 - 30.0 * s, top + 318.0 * s],
        note: [x0 - 60.0 * s, top + 326.0 * s, x1 + 60.0 * s, top + 372.0 * s],
    }
}

fn client(hwnd: HWND) -> RECT {
    let mut c = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut c);
    }
    c
}

/// Çocuk pencereler: görüntü oranı bozulmadan ortada; alanlar formdaki yerlerinde.
unsafe fn layout(hwnd: HWND) {
    let c = client(hwnd);
    let Some((video, edits, aspect, s)) =
        with(hwnd, |v| (v.video, [v.name_edit, v.code_edit], v.mac.screen().map_or(DEFAULT_ASPECT, |(w, h)| w as f32 / h.max(1) as f32), v.scale))
    else {
        return;
    };
    let r = macview::fit(&c, aspect);
    let _ = SetWindowPos(video, HWND::default(), r.left, r.top, width(&r), height(&r), SWP_NOZORDER | SWP_NOACTIVATE);
    let f = form_layout(&c, s);
    for (e, b) in edits.iter().zip([f.name, f.code]) {
        let inset = 12.0 * s;
        let th = 26.0 * s;
        let cy = (b[1] + b[3]) / 2.0;
        let _ = SetWindowPos(
            *e,
            HWND::default(),
            (b[0] + inset) as i32,
            (cy - th / 2.0) as i32,
            (b[2] - b[0] - 2.0 * inset) as i32,
            th as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Bağlıyken görüntü, değilken form; oynatıcı bağlantı sürdükçe kalır.
unsafe fn update_mode(hwnd: HWND) {
    let Some((connected, form, video, edits)) = with(hwnd, |v| {
        let state = v.mac.state();
        (matches!(state, State::Connected(_)), matches!(state, State::Idle | State::Failed(_)), v.video, [v.name_edit, v.code_edit])
    }) else {
        return;
    };
    if connected && edits.contains(&GetFocus()) {
        let _ = SetFocus(hwnd);
    }
    let _ = ShowWindow(video, if connected { SW_SHOWNA } else { SW_HIDE });
    for e in edits {
        let _ = ShowWindow(e, if form { SW_SHOWNA } else { SW_HIDE });
    }
    if connected {
        let needs = with(hwnd, |v| !v.mac.has_player()).unwrap_or(false);
        if needs && gst::available() {
            let hevc = with(hwnd, |v| v.mac.main_hevc()).unwrap_or(false);
            let player = Player::new(video, hevc);
            with(hwnd, |v| v.mac.set_player(player));
        }
        macview::disable_children(video);
    } else {
        with(hwnd, |v| {
            if v.mac.has_player() {
                v.mac.set_player(None);
            }
        });
        if form && visible(hwnd) && GetForegroundWindow() == hwnd && !edits.contains(&GetFocus()) {
            let _ = SetFocus(edits[1]);
        }
    }
    hub::invalidate(hwnd);
}

unsafe fn show(hwnd: HWND) {
    place(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOW);
    util::bring_front(hwnd);
    SetTimer(hwnd, TIMER_BAR, BAR_MS, None);
    // Gizliyken duran görüntü sürer (son kare anahtar kareyle gelir).
    with(hwnd, |v| {
        if v.mac.connected() {
            v.mac.pause(false);
            v.paused = false;
        }
    });
    update_mode(hwnd);
    taskbar::refresh();
}

unsafe fn hide(hwnd: HWND) {
    hide_bar(hwnd);
    let _ = KillTimer(hwnd, TIMER_BAR);
    with(hwnd, |v| {
        v.release_input();
        if v.mac.connected() {
            v.mac.pause(true);
            v.paused = true;
        }
    });
    let _ = ShowWindow(hwnd, SW_HIDE);
    taskbar::refresh();
}

unsafe fn destroy(hwnd: HWND) {
    let Some(mut v) = VIEWS.with(|c| {
        let mut list = c.try_borrow_mut().ok()?;
        let i = list.iter().position(|x| x.hwnd == hwnd)?;
        Some(list.remove(i))
    }) else {
        return;
    };
    for id in [TIMER_TICK, TIMER_BAR] {
        let _ = KillTimer(hwnd, id);
    }
    v.mac.disconnect();
    v.mac.set_player(None);
    v.fonts.delete();
    if !v.cursor.is_invalid() {
        let _ = DestroyCursor(v.cursor);
    }
    let bar = v.bar;
    drop(v);
    let _ = DestroyWindow(bar);
    let _ = DestroyWindow(hwnd);
    taskbar::refresh();
}

fn refresh(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(hwnd, mac::WM_APP_MAC, WPARAM(0), LPARAM(0));
    }
}

fn edit_text(e: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(e).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = GetWindowTextW(e, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..got.min(n)])
    }
}

/// Form düğmesi: bağlı değilse (kaydedip) bağlan, bağlanırken vazgeç.
unsafe fn go(hwnd: HWND) {
    let Some((state, old, name_edit, code_edit)) = with(hwnd, |v| (v.mac.state(), v.code.clone(), v.name_edit, v.code_edit)) else { return };
    match state {
        State::Idle | State::Failed(_) => {}
        State::Connected(_) => return,
        _ => {
            with(hwnd, |v| {
                v.user_closed = true;
                v.mac.disconnect();
            });
            refresh(hwnd);
            return;
        }
    }
    let name = rdp::clean(&edit_text(name_edit));
    let code: String = edit_text(code_edit).chars().filter(|c| c.is_ascii_digit()).collect();
    let fail = |msg: &str| {
        with(hwnd, |v| v.error = msg.to_string());
        hub::invalidate(hwnd);
    };
    if !valid_code(&code) {
        fail(t("Öbür bilgisayardaki 9 haneli kodu yazın.", "Enter the 9-digit code from the other computer."));
        return;
    }
    let mut entries = list();
    if entries.iter().any(|e| e.code == code) && old.as_deref() != Some(code.as_str()) {
        fail(t("Bu bilgisayar zaten listede.", "This computer is already in the list."));
        return;
    }
    match old.as_ref().and_then(|o| entries.iter_mut().find(|e| &e.code == o)) {
        Some(e) => {
            if e.code != code {
                // Kod başka bir bilgisayarın: eski eşleşme ve gizli ikon kaydı yeni koda geçmez/taşınır.
                Mac::forget_as(Kind::Pc, &e.code);
                let keys = hidden();
                if keys.contains(&e.code) {
                    write_hidden(rdp::rekey_hidden(&keys, &e.code, &code));
                }
            }
            *e = Entry { name, code: code.clone() };
        }
        None => {
            if entries.len() >= MAX_PCS {
                fail(t("Liste dolu.", "The list is full."));
                return;
            }
            entries.push(Entry { name, code: code.clone() });
        }
    }
    let label = entries.iter().find(|e| e.code == code).map(|e| e.label()).unwrap_or_default();
    save_list(entries);
    let wt = util::wide(&label);
    let _ = SetWindowTextW(hwnd, PCWSTR(wt.as_ptr()));
    with(hwnd, |v| {
        v.code = Some(code.clone());
        v.title = label;
        v.error.clear();
        v.user_closed = false;
        v.backoff = Duration::from_secs(3);
        v.decided = false;
        v.mac.connect(&code);
    });
    refresh(hwnd);
}

impl View {
    fn connected(&self) -> bool {
        self.mac.connected()
    }

    /// İlk eşleşmenin doğrulama kodu adımı (henüz onaylanmadı).
    fn asks_code(&self) -> bool {
        !self.decided && matches!(self.mac.state(), State::Waiting { .. } | State::Confirm { .. })
    }

    fn control_at(&self, pt: (i32, i32)) -> Option<Ctl> {
        if self.connected() {
            return None;
        }
        let f = form_layout(&client(self.hwnd), self.scale);
        if self.asks_code() {
            if hit(&f.yes, pt.0, pt.1) {
                return Some(Ctl::Yes);
            }
            return hit(&f.no, pt.0, pt.1).then_some(Ctl::Button);
        }
        hit(&f.button, pt.0, pt.1).then_some(Ctl::Button)
    }

    fn normalized(&self, (x, y): (i32, i32)) -> (u16, u16) {
        let aspect = self.mac.screen().map_or(DEFAULT_ASPECT, |(w, h)| w as f32 / h.max(1) as f32);
        let c = macview::fit(&client(self.hwnd), aspect);
        let nx = ((x - c.left) as f32 / width(&c).max(1) as f32).clamp(0.0, 1.0);
        let ny = ((y - c.top) as f32 / height(&c).max(1) as f32).clamp(0.0, 1.0);
        ((nx * 65535.0) as u16, (ny * 65535.0) as u16)
    }

    /// Odak gidince karşıda basılı kalan tuş ve düğme bırakılır.
    fn release_input(&mut self) {
        self.fake_ctrl = false;
        if !self.connected() {
            self.keys.clear();
            self.buttons = 0;
            return;
        }
        for k in std::mem::take(&mut self.keys) {
            self.mac.send(mac::key(k, false));
        }
        let (x, y) = self.last_pos;
        for b in 0..3u8 {
            if self.buttons & (1 << b) != 0 {
                self.mac.send(mac::mouse_button(b, false, x, y));
            }
        }
        self.buttons = 0;
    }

    /// Bağlıyken tuşu karşıya iletir; iletildiyse true.
    fn key(&mut self, scan: u16, down: bool) -> bool {
        if !self.connected() {
            return false;
        }
        if scan == 0x1D && self.fake_ctrl {
            if !down {
                self.fake_ctrl = false;
            }
            return true;
        }
        let Some(code) = mac::mac_keycode(scan) else { return true };
        if down {
            if !self.keys.contains(&code) {
                self.keys.push(code);
            }
        } else {
            self.keys.retain(|&k| k != code);
        }
        self.mac.send(mac::key(code, down));
        true
    }

    /// Karşının imleç resmi bu pencerenin ölçeğinde (resim nokta başına 2 piksel gelir).
    fn rebuild_cursor(&mut self) {
        let new = match self.mac.cursor() {
            Some(img) => macview::make_cursor(&img, util::scale(self.hwnd) / 2.0),
            None => HCURSOR::default(),
        };
        let old = std::mem::replace(&mut self.cursor, new);
        unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            if GetAncestor(WindowFromPoint(pt), GA_ROOT) == self.hwnd {
                SetCursor(if new.is_invalid() { LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default() } else { new });
            }
            if !old.is_invalid() {
                let _ = DestroyCursor(old);
            }
        }
    }

    /// Kendiliğinden yeniden bağlanma ve durum değişimi; değiştiyse true.
    fn tick(&mut self) -> bool {
        if self.mac.take_codec_changed() && self.mac.has_player() {
            self.mac.set_player(None);
        }
        let _ = self.mac.drop_failed_players();
        let state = self.mac.state();
        if matches!(state, State::Connected(_)) {
            self.reconnect_at = None;
            self.backoff = Duration::from_secs(3);
            unsafe { macview::disable_children(self.video) };
        } else if self.mac.dropped() && !self.user_closed {
            match (self.reconnect_at, self.code.clone()) {
                (None, _) => self.reconnect_at = Some(Instant::now() + self.backoff),
                (Some(at), Some(code)) if Instant::now() >= at => {
                    self.reconnect_at = None;
                    self.backoff = (self.backoff * 2).min(Duration::from_secs(30));
                    self.mac.connect(&code);
                }
                _ => {}
            }
        }
        if matches!(state, State::Idle | State::Searching | State::Failed(_)) {
            self.decided = false;
        }
        let changed = self.seen.as_ref() != Some(&state);
        if changed && matches!(state, State::Failed(_)) {
            self.error.clear();
        }
        self.seen = Some(state);
        // Bağlıyken oynatıcı henüz yoksa (ilk kare, kodek değişimi) kurulsun; çözücü hiç yoksa her turda denenmez.
        changed || (self.connected() && !self.mac.has_player() && gst::available())
    }

    unsafe fn paint(&mut self) {
        let rc = client(self.hwnd);
        let (w, h) = (width(&rc), height(&rc));
        if w <= 0 || h <= 0 {
            return;
        }
        let state = self.mac.state();
        if matches!(state, State::Connected(_)) {
            let dc = GetDC(self.hwnd);
            FillRect(dc, &rc, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            ReleaseDC(self.hwnd, dc);
            let _ = ValidateRect(self.hwnd, None);
            return;
        }
        let s = self.scale;
        let p = palette(false);
        let f = form_layout(&rc, s);
        let mut c = Canvas::new(w as usize, h as usize);
        c.fill_background(p.bg, 1.0);
        draw_pc(&mut c, f.glyph.0, f.glyph.1, s * 2.6, p.secondary);
        let form = matches!(state, State::Idle | State::Failed(_));
        let two = self.asks_code();
        let (title, subtitle, button, note, note_color) = match &state {
            State::Waiting { name, .. } => (
                t("Doğrulama kodu", "Verification code").to_string(),
                tf("{} ekranındaki kod bu mu?", "Is this the code on {}'s screen?", &[name]),
                t("Vazgeç", "Cancel"),
                if self.decided {
                    t("Şimdi öbür bilgisayarda \"Evet\"e basın.", "Now click \"Yes\" on the other computer.").to_string()
                } else {
                    t(
                        "Aynıysa burada \"Kodlar aynı\"ya, öbür bilgisayarda \"Evet\"e basın.",
                        "If it matches, click \"Codes match\" here and \"Yes\" on the other computer.",
                    )
                    .to_string()
                },
                p.secondary,
            ),
            State::Confirm { name, .. } => (
                t("Doğrulama kodu", "Verification code").to_string(),
                tf("{} ekranındaki kod bu mu?", "Is this the code on {}'s screen?", &[name]),
                t("Vazgeç", "Cancel"),
                t(
                    "Kod farklıysa Vazgeç'e basın: ağdaki başka bir cihaz kendini o bilgisayar gibi gösteriyor olabilir.",
                    "If the code differs, click Cancel: another device on the network may be posing as that computer.",
                )
                .to_string(),
                p.secondary,
            ),
            State::Searching | State::Connecting(_) => {
                (t("Bağlanılıyor…", "Connecting…").to_string(), self.title.clone(), t("Vazgeç", "Cancel"), String::new(), p.secondary)
            }
            State::Failed(why) => (
                self.title.clone(),
                t(
                    "Öbür bilgisayarda Ayna > Ayarlar > \"Bu bilgisayarı paylaş\"taki 9 haneli kod.",
                    "The 9-digit code from Ayna > Settings > \"Share this computer\" on the other computer.",
                )
                .to_string(),
                t("Yeniden bağlan", "Reconnect"),
                if self.error.is_empty() { why.clone() } else { self.error.clone() },
                p.danger,
            ),
            _ => (
                if self.code.is_some() { self.title.clone() } else { t("Windows bilgisayara bağlan", "Connect to a Windows computer").to_string() },
                t(
                    "Öbür bilgisayarda Ayna > Ayarlar > \"Bu bilgisayarı paylaş\"taki 9 haneli kod.",
                    "The 9-digit code from Ayna > Settings > \"Share this computer\" on the other computer.",
                )
                .to_string(),
                t("Bağlan", "Connect"),
                if !self.error.is_empty() {
                    self.error.clone()
                } else if gst::available() {
                    String::new()
                } else {
                    t("Görüntü çözücü yok (bin\\uxplay): GitHub'daki AynaMerkezi-Windows.zip'i kullanın.", "Video decoder missing (bin\\uxplay): use AynaMerkezi-Windows.zip from GitHub.").into()
                },
                p.danger,
            ),
        };
        if form {
            card_bg(&mut c, f.name, p.field, 10.0 * s);
            card_bg(&mut c, f.code, p.field, 12.0 * s);
        }
        let shade = |ctl: Ctl| if self.pressed == Some(ctl) { 0.75 } else if self.hover == Some(ctl) { 0.9 } else { 1.0 };
        if two {
            card_bg_alpha(&mut c, f.yes, p.accent, 12.0 * s, shade(Ctl::Yes));
            card_bg_alpha(&mut c, f.no, p.switch_off, 12.0 * s, shade(Ctl::Button));
        } else {
            card_bg_alpha(&mut c, f.button, if form { p.accent } else { p.switch_off }, 12.0 * s, shade(Ctl::Button));
        }
        let fonts = &self.fonts;
        hub::blit(self.hwnd, w, h, &c, |mem| {
            text(mem, fonts.title, p.text, &title, f.title, DT_CENTER | DT_END_ELLIPSIS);
            let wrap = |mem: HDC, font: HFONT, color: [f32; 3], s: &str, b: [f32; 4]| {
                if s.is_empty() {
                    return;
                }
                let mut r = to_rect(&b);
                let old = SelectObject(mem, font);
                SetTextColor(mem, colorref(color));
                let mut t: Vec<u16> = s.encode_utf16().collect();
                DrawTextW(mem, &mut t, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
                SelectObject(mem, old);
            };
            wrap(mem, fonts.small, p.secondary, &subtitle, f.subtitle);
            if form {
                text(mem, fonts.small, p.secondary, t("Ad (isteğe bağlı)", "Name (optional)"), f.name_label, DT_LEFT);
                text(mem, fonts.small, p.secondary, t("Kod", "Code"), f.code_label, DT_LEFT);
            }
            if let State::Waiting { sas, .. } | State::Confirm { sas, .. } = &state {
                text(mem, fonts.big, p.text, sas, f.sas, DT_CENTER);
            }
            if two {
                text(mem, fonts.body, [1.0, 1.0, 1.0], t("Kodlar aynı", "Codes match"), f.yes, DT_CENTER);
                text(mem, fonts.body, [1.0, 1.0, 1.0], t("Vazgeç", "Cancel"), f.no, DT_CENTER);
            } else {
                text(mem, fonts.body, [1.0, 1.0, 1.0], button, f.button, DT_CENTER);
            }
            wrap(mem, fonts.small, note_color, &note, f.note);
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Pencere işlevi.

/// Ad ve kod alanları: Enter bağlanır, Tab öbür alana, Esc pencereyi gizler.
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CHAR && matches!(wp.0, 0x09 | 0x0D | 0x1B) {
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN {
        let parent = GetParent(hwnd).unwrap_or_default();
        match wp.0 {
            0x0D => {
                let _ = PostMessageW(parent, WM_APP_GO, WPARAM(0), LPARAM(0));
                return LRESULT(0);
            }
            0x1B => {
                hide(parent);
                return LRESULT(0);
            }
            0x09 => {
                if let Some([a, b]) = with(parent, |v| [v.name_edit, v.code_edit]) {
                    let _ = GetKeyState(VK_SHIFT.0 as i32);
                    let next = if hwnd == a { b } else { a };
                    let _ = SetFocus(next);
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }
    let prev: WNDPROC = std::mem::transmute(EDIT_PREV.with(|p| p.get()));
    CallWindowProcW(prev, hwnd, msg, wp, lp)
}

const WM_APP_GO: u32 = WM_APP + 81;

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // AltGr: Windows sağ Alt'tan önce sahte bir sol Ctrl gönderir; karşıya Ctrl gitmesin.
    if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && ((lp.0 >> 16) & 0x1FF) == 0x1D {
        let mut next = MSG::default();
        let altgr = PeekMessageW(&mut next, hwnd, WM_KEYDOWN, WM_SYSKEYDOWN, PM_NOREMOVE).as_bool()
            && ((next.lParam.0 >> 16) & 0x1FF) == 0x138
            && next.time == GetMessageTime() as u32;
        if altgr {
            with(hwnd, |v| v.fake_ctrl = true);
            return LRESULT(0);
        }
    }
    let connected = with(hwnd, |v| v.connected()).unwrap_or(false);
    match msg {
        WM_PAINT => {
            with(hwnd, |v| v.paint());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_CTLCOLOREDIT => {
            let dc = HDC(wp.0 as _);
            let p = palette(false);
            SetTextColor(dc, colorref(p.text));
            SetBkColor(dc, colorref(p.field));
            LRESULT(EDIT_BRUSH.with(|b| b.get()))
        }
        WM_TIMER if wp.0 == TIMER_BAR => {
            bar_tick(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            if with(hwnd, |v| v.tick()) == Some(true) {
                after_state(hwnd);
            }
            LRESULT(0)
        }
        mac::WM_APP_MAC => {
            with(hwnd, |v| v.tick());
            after_state(hwnd);
            LRESULT(0)
        }
        mac::WM_APP_CURSOR => {
            with(hwnd, |v| v.rebuild_cursor());
            LRESULT(0)
        }
        WM_APP_GO => {
            go(hwnd);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let ht = (lp.0 & 0xFFFF) as u16;
            if connected && (ht == HTCLIENT as u16 || ht == HTERROR as u16) {
                if let Some(c) = with(hwnd, |v| v.cursor).filter(|c| !c.is_invalid()) {
                    SetCursor(c);
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SIZE => {
            layout(hwnd);
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            if visible(hwnd) {
                place(hwnd);
            }
            with(hwnd, |v| v.rebuild_cursor());
            LRESULT(0)
        }
        WM_CLOSE => {
            hide(hwnd);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF == 0 {
                with(hwnd, |v| v.release_input());
            } else {
                let focus = with(hwnd, |v| (matches!(v.mac.state(), State::Idle | State::Failed(_)), v.code_edit));
                match focus {
                    Some((true, edit)) => {
                        let _ = SetFocus(edit);
                    }
                    _ => {
                        let _ = SetFocus(hwnd);
                    }
                }
            }
            taskbar::refresh();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            with(hwnd, |v| v.release_input());
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let pt = point(lp);
            let repaint = with(hwnd, |v| {
                if !v.tracking {
                    v.tracking = true;
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                if v.connected() {
                    let pos = v.normalized(pt);
                    v.last_pos = pos;
                    v.mac.send(mac::mouse_move(pos.0, pos.1));
                    return false;
                }
                let h = v.control_at(pt);
                std::mem::replace(&mut v.hover, h) != h
            });
            if repaint == Some(true) {
                hub::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(hwnd, |v| {
                v.tracking = false;
                v.hover = None;
            });
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let down = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN);
            let button: u8 = match msg {
                WM_LBUTTONDOWN | WM_LBUTTONUP => 0,
                WM_RBUTTONDOWN | WM_RBUTTONUP => 1,
                _ => 2,
            };
            let pt = point(lp);
            if connected {
                let release = with(hwnd, |v| {
                    let pos = v.normalized(pt);
                    v.last_pos = pos;
                    if down {
                        v.buttons |= 1 << button;
                    } else {
                        v.buttons &= !(1 << button);
                    }
                    v.mac.send(mac::mouse_button(button, down, pos.0, pos.1));
                    v.buttons == 0
                });
                if down {
                    SetCapture(hwnd);
                } else if release == Some(true) {
                    let _ = ReleaseCapture();
                }
                return LRESULT(0);
            }
            if button != 0 {
                return LRESULT(0);
            }
            if down {
                with(hwnd, |v| v.pressed = v.control_at(pt));
                hub::invalidate(hwnd);
                return LRESULT(0);
            }
            let clicked = with(hwnd, |v| {
                let p = v.pressed.take();
                (p == v.control_at(pt)).then_some(p).flatten()
            })
            .flatten();
            hub::invalidate(hwnd);
            match clicked {
                Some(Ctl::Button) => go(hwnd),
                Some(Ctl::Yes) => {
                    with(hwnd, |v| {
                        v.decided = true;
                        v.mac.confirm(true);
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with(hwnd, |v| {
                if v.buttons != 0 {
                    v.release_input();
                }
                v.pressed = None;
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            // Bir tekerlek çentiği (120) ≈ 3 satır (Mac penceresindeki ölçek).
            let px = (delta * 36 / 120).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            with(hwnd, |v| {
                if v.connected() {
                    v.mac.send(if msg == WM_MOUSEWHEEL { mac::scroll(0, px) } else { mac::scroll(px, 0) });
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let scan = ((lp.0 >> 16) & 0xFF) as u16 | if (lp.0 >> 24) & 1 == 1 { 0xE000 } else { 0 };
            if with(hwnd, |v| v.key(scan, down)).unwrap_or(false) {
                return LRESULT(0);
            }
            if msg == WM_KEYDOWN && wp.0 == 0x1B {
                hide(hwnd);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        // Tuşlar karşıya gidince bip sesi ve Alt menüsü olmasın.
        WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR if connected => LRESULT(0),
        WM_SYSCOMMAND if (wp.0 & 0xFFF0) == SC_KEYMENU as usize && connected => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Bağlantı durumu değişti: yer (görüntü oranı gelmiş olabilir), kip, çizim, ikon göstergesi.
unsafe fn after_state(hwnd: HWND) {
    let shown = visible(hwnd);
    if shown {
        place(hwnd);
    }
    update_mode(hwnd);
    // Gizliyken (yeniden) bağlandı: görüntü duraklatılır; görünürken duraklatılmışsa anahtar kareyle sürer
    // (Mac penceresindeki `update_pause` gibi).
    with(hwnd, |v| {
        if v.mac.connected() {
            if !shown {
                v.mac.pause(true);
                v.paused = true;
            } else if v.paused {
                v.mac.pause(false);
                v.paused = false;
            }
        }
    });
    taskbar::refresh();
}

unsafe fn toggle_full(hwnd: HWND) {
    hide_bar(hwnd);
    let mut r = RECT::default();
    let _ = GetWindowRect(hwnd, &mut r);
    let was = with(hwnd, |v| match v.full.take() {
        Some(prev) => Some(prev),
        None => {
            v.full = Some(r);
            None
        }
    })
    .flatten();
    if was.is_some() {
        // Pencereye dönüş: Mac penceresi gibi yeniden yerleşir.
        place(hwnd);
    } else {
        place(hwnd);
        util::bring_front(hwnd);
    }
}

unsafe fn act(hwnd: HWND, c: Ctl) {
    match c {
        Ctl::Full => toggle_full(hwnd),
        Ctl::Disconnect => {
            hide_bar(hwnd);
            with(hwnd, |v| {
                v.user_closed = true;
                v.reconnect_at = None;
                v.release_input();
                v.mac.disconnect();
            });
            refresh(hwnd);
        }
        Ctl::Hide => hide(hwnd),
        Ctl::Button | Ctl::Yes => {}
    }
}

// ---------------------------------------------------------------------------------------------
// Şerit: üst kenara gelince açılır (Uzak Masaüstü penceresindeki gibi).

fn bar_labels(full: bool) -> [(Ctl, &'static str); 3] {
    [
        (Ctl::Full, if full { t("Tam ekrandan çık", "Exit full screen") } else { t("Tam ekran", "Full screen") }),
        (Ctl::Disconnect, t("Bağlantıyı kes", "Disconnect")),
        (Ctl::Hide, t("Gizle", "Hide")),
    ]
}

unsafe fn measure(font: HFONT, s: &str) -> f32 {
    let dc = GetDC(HWND::default());
    let old = SelectObject(dc, font);
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut size = SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &wide, &mut size);
    SelectObject(dc, old);
    ReleaseDC(HWND::default(), dc);
    size.cx as f32
}

impl View {
    /// (genişlik, yükseklik, ad kutusu, düğmeler)
    unsafe fn bar_layout(&self) -> (f32, f32, [f32; 4], Vec<(Ctl, [f32; 4], &'static str)>) {
        let s = self.scale;
        let (pad, gap, h) = (12.0 * s, 4.0 * s, BAR_H * s);
        let title_w = measure(self.fonts.name, &self.title).min(240.0 * s);
        let mut x = pad + title_w + 12.0 * s;
        let mut buttons = Vec::new();
        for (k, label) in bar_labels(self.full.is_some()) {
            let bw = measure(self.fonts.small, label) + 24.0 * s;
            buttons.push((k, [x, 5.0 * s, x + bw, h - 5.0 * s], label));
            x += bw + gap;
        }
        (x - gap + pad / 2.0, h, [pad, 0.0, pad + title_w, h], buttons)
    }

    unsafe fn bar_hit(&self, x: i32, y: i32) -> Option<Ctl> {
        self.bar_layout().3.into_iter().find(|(_, b, _)| hit(b, x, y)).map(|(k, _, _)| k)
    }

    unsafe fn paint_bar(&self) {
        let (_, _, title, buttons) = self.bar_layout();
        let r = client(self.bar);
        let (w, h) = (width(&r), height(&r));
        if w <= 0 || h <= 0 {
            return;
        }
        let p = palette(false);
        let s = self.scale;
        let mut c = Canvas::new(w as usize, h as usize);
        c.fill_background(p.card, 1.0);
        for (k, b, _) in &buttons {
            if self.hover == Some(*k) {
                card_bg_alpha(&mut c, *b, p.field, 6.0 * s, if self.pressed == Some(*k) { 0.7 } else { 1.0 });
            }
        }
        let f = &self.fonts;
        hub::blit(self.bar, w, h, &c, |mem| {
            text(mem, f.name, p.text, &self.title, title, DT_LEFT | DT_END_ELLIPSIS);
            for (k, b, label) in &buttons {
                text(mem, f.small, if *k == Ctl::Disconnect { p.danger } else { p.text }, label, *b, DT_CENTER);
            }
        });
    }
}

unsafe fn show_bar(hwnd: HWND) {
    let Some((bar, (bw, bh, _, _))) = with(hwnd, |v| {
        v.bar_shown = true;
        v.bar_left = None;
        v.hover = None;
        (v.bar, v.bar_layout())
    }) else {
        return;
    };
    let mut fr = RECT::default();
    let _ = GetWindowRect(hwnd, &mut fr);
    let (bw, bh) = (bw.round() as i32, bh.round() as i32);
    let _ = SetWindowPos(bar, HWND_TOP, fr.left + (width(&fr) - bw) / 2, fr.top, bw, bh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    hub::invalidate(bar);
}

unsafe fn hide_bar(hwnd: HWND) {
    if let Some(bar) = with(hwnd, |v| {
        v.bar_shown = false;
        v.bar_left = None;
        v.bar
    }) {
        let _ = ShowWindow(bar, SW_HIDE);
    }
}

/// 100 ms'de bir: imleç pencerenin üst bandındaysa şerit açılır, ayrılınca biraz bekleyip kapanır. Yalnız
/// bağlıyken (formda düğmeler zaten görünür); basılı fareyle açılmaz.
unsafe fn bar_tick(hwnd: HWND) {
    let Some((bar, shown, left, scale, connected)) = with(hwnd, |v| (v.bar, v.bar_shown, v.bar_left, v.scale, v.connected())) else { return };
    if !visible(hwnd) || !connected {
        if shown {
            hide_bar(hwnd);
        }
        return;
    }
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let mut fr = RECT::default();
    let _ = GetWindowRect(hwnd, &mut fr);
    let over = GetAncestor(WindowFromPoint(pt), GA_ROOT) == hwnd;
    let edge = over && pt.y < fr.top + (EDGE * scale).round().max(2.0) as i32 && GetAsyncKeyState(0x01) >= 0;
    let in_bar = shown && {
        let mut br = RECT::default();
        let _ = GetWindowRect(bar, &mut br);
        util::contains(&br, pt.x, pt.y)
    };
    if edge && !shown {
        show_bar(hwnd);
    } else if shown && !(edge || in_bar) {
        match left {
            None => {
                with(hwnd, |v| v.bar_left = Some(Instant::now()));
            }
            Some(at) if at.elapsed() >= BAR_LINGER => hide_bar(hwnd),
            _ => {}
        }
    } else if shown && left.is_some() {
        with(hwnd, |v| v.bar_left = None);
    }
}

unsafe extern "system" fn bar_proc(bar: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            with(bar, |v| v.paint_bar());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(bar, &mut ps);
            let _ = EndPaint(bar, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (x, y) = point(lp);
            let changed = with(bar, |v| {
                if !v.bar_tracking {
                    v.bar_tracking = true;
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: bar, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                let h = v.bar_hit(x, y);
                std::mem::replace(&mut v.hover, h) != h
            });
            if changed == Some(true) {
                hub::invalidate(bar);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(bar, |v| {
                v.bar_tracking = false;
                v.hover = None;
            });
            hub::invalidate(bar);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point(lp);
            with(bar, |v| v.pressed = v.bar_hit(x, y));
            SetCapture(bar);
            hub::invalidate(bar);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            let pressed = with(bar, |v| v.pressed.take()).flatten();
            let _ = ReleaseCapture();
            let now = with(bar, |v| v.bar_hit(x, y)).flatten();
            let frame = GetWindow(bar, GW_OWNER).unwrap_or_default();
            hub::invalidate(bar);
            if let Some(b) = pressed.filter(|_| pressed == now) {
                act(frame, b);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with(bar, |v| v.pressed = None);
            LRESULT(0)
        }
        _ => DefWindowProcW(bar, msg, wp, lp),
    }
}

// ---------------------------------------------------------------------------------------------
// Menü ve silme.

/// Bilgisayarın menüsü. Görev çubuğunda: Bağlan / Bağlantıyı kes, Düzenle, Ayarlar, Görev çubuğundan kaldır.
/// Ayarlar'da: Bağlan, Düzenle, Sil.
pub fn account_menu(owner: HWND, code: &str, from: MenuFrom) {
    unsafe {
        let Ok(popup) = CreatePopupMenu() else { return };
        let connected = find(code).and_then(|h| with(h, |v| v.connected())).unwrap_or(false);
        let taskbar_menu = from == MenuFrom::Taskbar;
        let labels = [
            t("Bağlan", "Connect"),
            t("Bağlantıyı kes", "Disconnect"),
            t("Düzenle", "Edit"),
            t("Ayarlar", "Settings"),
            t("Görev çubuğundan kaldır", "Remove from the taskbar"),
            t("Sil", "Delete"),
        ];
        let wide: Vec<Vec<u16>> = labels.iter().map(|l| util::wide(l)).collect();
        let item = |n: usize| PCWSTR(wide[n].as_ptr());
        if connected {
            let _ = AppendMenuW(popup, MF_STRING, 2, item(1));
        } else {
            let _ = AppendMenuW(popup, MF_STRING, 1, item(0));
            let _ = SetMenuDefaultItem(popup, 1, 0);
        }
        let _ = AppendMenuW(popup, MF_STRING, 3, item(2));
        if taskbar_menu {
            let _ = AppendMenuW(popup, MF_STRING, 4, item(3));
            let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(popup, MF_STRING, 5, item(4));
        } else {
            let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(popup, MF_STRING, 6, item(5));
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        if taskbar_menu {
            let _ = SetForegroundWindow(owner);
        }
        let picked = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, owner, None).0;
        if taskbar_menu {
            let _ = PostMessageW(owner, WM_NULL, WPARAM(0), LPARAM(0));
        }
        let _ = DestroyMenu(popup);
        match picked {
            1 => icon_click(code, false),
            2 => {
                if let Some(h) = find(code) {
                    act(h, Ctl::Disconnect);
                }
            }
            3 => open_edit(code),
            4 => taskbar::open_hub(),
            5 => set_icon_shown(code, false),
            6 => delete(owner, code),
            _ => {}
        }
    }
}

/// Bilgisayarı (sorarak) listeden siler: penceresi, eşleşmesi ve gizli ikon kaydı da gider.
unsafe fn delete(owner: HWND, code: &str) {
    let Some(entry) = list().into_iter().find(|e| e.code == code) else { return };
    let q = util::wide(&tf("“{}” listeden silinsin mi?", "Remove “{}” from the list?", &[&entry.label()]));
    if MessageBoxW(owner, PCWSTR(q.as_ptr()), w!("Ayna"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES {
        return;
    }
    if let Some(h) = find(code) {
        destroy(h);
    }
    Mac::forget_as(Kind::Pc, code);
    let mut keys = hidden();
    if keys.iter().any(|k| k == code) {
        keys.retain(|k| k != code);
        write_hidden(keys);
    }
    save_list(list().into_iter().filter(|e| e.code != code).collect());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computer_list_parses() {
        let got = parse("Ofis\t123456789\n\t987 654 321\nbozuk\t012345678\nkısa\t12345\nyine\t123456789\n\n");
        assert_eq!(
            got,
            vec![Entry { name: "Ofis".into(), code: "123456789".into() }, Entry { name: String::new(), code: "987654321".into() }]
        );
        assert_eq!(got[1].label(), "987 654 321");
        assert_eq!(parse(&serialize(&got)), got);
        assert!(valid_code("100000000") && !valid_code("099999999") && !valid_code("12345678a"));
    }
}
