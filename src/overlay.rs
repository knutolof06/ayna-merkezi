//! Mac penceresinin sol üst köşesindeki küçük gösterge: tam ekranda kare hızı ve gecikme, kayıtta süre.
//! Tıklanamaz, odak almaz.

use std::cell::RefCell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hub::card_bg_alpha;
use crate::taskbar::{fill, hex, present, Canvas};
use crate::util;

const CLASS: PCWSTR = w!("iPhoneAyna.Gosterge");

struct Shown {
    hwnd: HWND,
    /// Hangi ekranın göstergesi: başka bir ekranın boş metni bunu gizlemez.
    over: HWND,
    /// Metin, kayıt noktası ve yer; değişmedikçe yeniden çizilmez.
    key: Option<(String, bool, i32, i32)>,
}

thread_local! {
    static STATE: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe fn create() -> Option<HWND> {
    let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    CreateWindowExW(style, CLASS, w!(""), WS_POPUP, 0, 0, 1, 1, HWND::default(), HMENU::default(), instance, None).ok()
}

/// `text` boşsa gizlenir.
pub fn update(over: HWND, text: &str, recording: bool) {
    STATE.with(|c| unsafe {
        let Ok(mut state) = c.try_borrow_mut() else { return };
        if text.is_empty() {
            if let Some(s) = state.as_mut() {
                if s.over == over && s.key.take().is_some() {
                    let _ = ShowWindow(s.hwnd, SW_HIDE);
                }
            }
            return;
        }
        if state.is_none() {
            let Some(hwnd) = create() else { return };
            *state = Some(Shown { hwnd, over, key: None });
        }
        let Some(s) = state.as_mut() else { return };
        let scale = util::scale(over);
        let mut r = RECT::default();
        let _ = GetWindowRect(over, &mut r);
        let m = (10.0 * scale) as i32;
        let (x, y) = (r.left + m, r.top + m);
        let key = (text.to_string(), recording, x, y);
        if s.over == over && s.key.as_ref() == Some(&key) {
            return;
        }
        s.over = over;
        let fresh = s.key.is_none();
        s.key = Some(key);
        let (w, h, pixels) = render(text, recording, scale);
        present(s.hwnd, x, y, w, h, &pixels);
        if fresh {
            let _ = SetWindowPos(s.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    });
}

unsafe fn render(text: &str, recording: bool, s: f32) -> (i32, i32, Vec<u32>) {
    let screen = GetDC(HWND::default());
    let mem = CreateCompatibleDC(screen);
    let font = CreateFontW(
        -(13.0 * s) as i32,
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
    let mut t: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    let _ = GetTextExtentPoint32W(mem, &t, &mut size);
    let pad = (10.0 * s) as i32;
    let dot = if recording { (16.0 * s) as i32 } else { 0 };
    let (w, h) = (size.cx + 2 * pad + dot, (26.0 * s) as i32);

    let mut canvas = Canvas::new(w as usize, h as usize);
    card_bg_alpha(&mut canvas, [0.0, 0.0, w as f32, h as f32], [0.08, 0.08, 0.1], h as f32 / 2.0, 0.72);
    if recording {
        let (cx, cy, r) = (pad as f32 + 4.0 * s, h as f32 / 2.0, 4.5 * s);
        canvas.draw_in([cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0], hex(0xFF453A), 1.0, |x, y| {
            fill(((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r)
        });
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
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
        let old = SelectObject(mem, bmp);
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, COLORREF(0x00FF_FFFF));
        let mut r = RECT { left: pad + dot, top: 0, right: w, bottom: h };
        DrawTextW(mem, &mut t, &mut r, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        let _ = GdiFlush();
        // GDI alfayı korumaz: beyaz metin örtü olarak karıştırılır.
        let mask = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
        for (dst, m) in pixels.iter_mut().zip(mask) {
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
    ReleaseDC(HWND::default(), screen);
    (w, h, pixels)
}
