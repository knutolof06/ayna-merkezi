//! Geçiş tuşu basılı tutulurken Mac penceresinin ortasında büyük bir sayı, kısa açıklama ve boşalan çubuk;
//! geçişlerde pencerenin üstünde kısa bilgi şeridi. Yalnız Windows'ta görünür, tıklanamaz, odak almaz.

use std::cell::{Cell, RefCell};
use std::thread::LocalKey;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hub::card_bg_alpha;
use crate::taskbar::{present, Canvas};
use crate::util;

const CLASS: PCWSTR = w!("iPhoneAyna.Sayac");
const WIDTH: f32 = 300.0;
const HEIGHT: f32 = 160.0;
const PILL_H: f32 = 40.0;

thread_local! {
    static WINDOW: Cell<HWND> = Cell::new(HWND::default());
    static STRIP: Cell<HWND> = Cell::new(HWND::default());
    /// Şeritte çizili olan: metin, genişlik, yükseklik. Yalnız yeri değişince yeniden çizilmez.
    static SHOWN: RefCell<(String, i32, i32)> = const { RefCell::new((String::new(), 0, 0)) };
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe fn ensure(slot: &'static LocalKey<Cell<HWND>>) -> HWND {
    let existing = slot.with(|w| w.get());
    if !existing.is_invalid() {
        return existing;
    }
    let Ok(module) = GetModuleHandleW(None) else { return HWND::default() };
    let instance: HINSTANCE = module.into();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        CLASS,
        w!(""),
        WS_POPUP,
        0,
        0,
        1,
        1,
        HWND::default(),
        HMENU::default(),
        instance,
        None,
    )
    .unwrap_or_default();
    slot.with(|w| w.set(hwnd));
    hwnd
}

/// Karttaki bir yazı: metin, boy, kalınlık, yer (96 DPI).
type Line<'a> = (&'a str, f32, i32, [f32; 4]);

/// `over` penceresinin ortasında `big` (sayı), `small` (açıklama) ve `part` kadar dolu çubuk.
pub fn show(over: HWND, big: &str, small: &str, part: f32) {
    let lines = [
        (big, 56.0, FW_BOLD.0 as i32, [0.0, 12.0, WIDTH, 96.0]),
        (small, 14.0, FW_SEMIBOLD.0 as i32, [12.0, 98.0, WIDTH - 12.0, 126.0]),
    ];
    put(over, WIDTH, HEIGHT, 18.0, &lines, Some(part), |r, h| (r.top + r.bottom - h) / 2);
}

/// `over` penceresinin üst kenarında tek satırlık bilgi şeridi.
pub fn pill(over: HWND, label: &str) {
    let w = label.chars().count() as f32 * 7.6 + 44.0;
    let lines = [(label, 14.0, FW_SEMIBOLD.0 as i32, [12.0, 0.0, w - 12.0, PILL_H])];
    put(over, w, PILL_H, PILL_H / 2.0, &lines, None, |r, h| r.top + h / 2);
}

fn put(over: HWND, w: f32, h: f32, radius: f32, lines: &[Line], part: Option<f32>, top: impl Fn(&RECT, i32) -> i32) {
    unsafe {
        let hwnd = ensure(&WINDOW);
        if hwnd.is_invalid() {
            return;
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(over, &mut r);
        let s = util::scale(over);
        let pixels = render(w, h, s, radius, lines, part);
        let (w, h) = ((w * s).round() as i32, (h * s).round() as i32);
        // Dar pencerede monitörün dışına taşmasın.
        let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(over, MONITOR_DEFAULTTONEAREST), &mut m);
        let x = ((r.left + r.right - w) / 2).min(m.rcMonitor.right - w).max(m.rcMonitor.left);
        present(hwnd, x, top(&r, h), w, h, &pixels);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

/// Verilen dikdörtgende tek satırlık şerit (`rdpdrag`); bilgi şeridinden ayrı penceredir.
pub fn strip(r: &RECT, s: f32, label: &str) {
    unsafe {
        let hwnd = ensure(&STRIP);
        if hwnd.is_invalid() {
            return;
        }
        let (w, h) = (util::width(r), util::height(r));
        let now = (label.to_string(), w, h);
        if SHOWN.with(|c| c.replace(now.clone())) != now {
            let (fw, fh) = (w as f32 / s, h as f32 / s);
            let lines = [(label, 14.0, FW_SEMIBOLD.0 as i32, [12.0, 0.0, fw - 12.0, fh])];
            let pixels = render(fw, fh, s, fh / 2.0, &lines, None);
            if pixels.len() == (w * h) as usize {
                present(hwnd, r.left, r.top, w, h, &pixels);
            }
        }
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

pub fn strip_away() {
    let hwnd = STRIP.with(|w| w.get());
    if !hwnd.is_invalid() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

pub fn hide() {
    let hwnd = WINDOW.with(|w| w.get());
    if !hwnd.is_invalid() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// Koyu yarı saydam kart üstüne beyaz metin (önceden çarpılmış BGRA).
unsafe fn render(w: f32, h: f32, s: f32, radius: f32, lines: &[Line], part: Option<f32>) -> Vec<u32> {
    let (w, h) = ((w * s).round() as i32, (h * s).round() as i32);
    let mut canvas = Canvas::new(w as usize, h as usize);
    card_bg_alpha(&mut canvas, [0.0, 0.0, w as f32, h as f32], [0.08, 0.08, 0.1], radius * s, 0.82);
    if let Some(part) = part {
        let (x0, x1, y, t) = (24.0 * s, w as f32 - 24.0 * s, h as f32 - 22.0 * s, 5.0 * s);
        card_bg_alpha(&mut canvas, [x0, y, x1, y + t], [1.0; 3], t / 2.0, 0.22);
        let x1 = x0 + ((x1 - x0) * part.clamp(0.0, 1.0)).max(t);
        card_bg_alpha(&mut canvas, [x0, y, x1, y + t], [0.04, 0.52, 1.0], t / 2.0, 1.0);
    }
    let mut pixels = canvas.to_premultiplied_bgra();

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
    let screen = GetDC(HWND::default());
    let mem = CreateCompatibleDC(screen);
    let font = |px: f32, weight: i32| {
        CreateFontW(
            -(px * s) as i32,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            ANTIALIASED_QUALITY.0 as u32,
            0,
            w!("Segoe UI"),
        )
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
        let old = SelectObject(mem, bmp);
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, COLORREF(0x00FF_FFFF));
        for (line, size, weight, b) in lines {
            let font = font(*size, *weight);
            let old_font = SelectObject(mem, font);
            let mut line: Vec<u16> = line.encode_utf16().collect();
            let mut r = RECT { left: (b[0] * s) as i32, top: (b[1] * s) as i32, right: (b[2] * s) as i32, bottom: (b[3] * s) as i32 };
            DrawTextW(mem, &mut line, &mut r, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
            SelectObject(mem, old_font);
            let _ = DeleteObject(font);
        }
        // GDI alfayı korumaz: beyaz metin örtü olarak karta karıştırılır.
        let mask = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
        for (dst, m) in pixels.iter_mut().zip(mask) {
            let cov = (m & 0xFF) as f32 / 255.0;
            if cov <= 0.0 {
                continue;
            }
            let blend = |shift: u32| {
                let d = ((*dst >> shift) & 0xFF) as f32;
                ((255.0 * cov + d * (1.0 - cov)).round() as u32).min(255) << shift
            };
            *dst = blend(0) | blend(8) | blend(16) | blend(24);
        }
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
    }
    let _ = DeleteDC(mem);
    ReleaseDC(HWND::default(), screen);
    pixels
}
