//! Ekrandan yazı kopyala (Ctrl+Alt+C): ekran donar, fareyle alan seçilir, içindeki yazı panoya girer.
//! Mac, iPhone ve Windows görüntüsünde çalışır. Windows'un kendi yazı tanıması kullanılır: görüntü
//! bilgisayardan çıkmaz, kaydedilmez.

use std::cell::RefCell;

use windows::core::{w, Interface, Result, HSTRING, PCWSTR};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::Buffer;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::IBufferByteAccess;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::clipboard::{self, Clip};
use crate::hub::point;
use crate::i18n::{t, tf};
use crate::{macview, util};

const CLASS: PCWSTR = w!("iPhoneAyna.YaziSec");
/// Yazı tanındı (iş parçacığı → seçim penceresi).
const WM_APP_TEXT: u32 = WM_APP + 1;

/// BGRA, üst satır önce.
#[derive(Clone)]
struct Image {
    w: i32,
    h: i32,
    px: Vec<u32>,
}

struct Picker {
    hwnd: HWND,
    shot: Image,
    /// Karartılmış kopya (seçimin dışı).
    dim: Vec<u32>,
    from: Option<(i32, i32)>,
    to: (i32, i32),
    text: Option<std::result::Result<String, String>>,
}

thread_local! {
    static STATE: RefCell<Option<Picker>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Picker) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

fn info(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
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
    }
}

/// Bütün monitörlerin görüntüsü.
unsafe fn capture(x: i32, y: i32, w: i32, h: i32) -> Option<Image> {
    let screen = GetDC(HWND::default());
    let mem = CreateCompatibleDC(screen);
    let bitmap = CreateCompatibleBitmap(screen, w, h);
    let old = SelectObject(mem, bitmap);
    let copied = BitBlt(mem, 0, 0, w, h, screen, x, y, SRCCOPY | CAPTUREBLT).is_ok();
    SelectObject(mem, old);
    let mut px = vec![0u32; (w * h) as usize];
    let lines = GetDIBits(mem, bitmap, 0, h as u32, Some(px.as_mut_ptr() as _), &mut info(w, h), DIB_RGB_COLORS);
    let _ = DeleteObject(bitmap);
    let _ = DeleteDC(mem);
    ReleaseDC(HWND::default(), screen);
    (copied && lines == h).then_some(Image { w, h, px })
}

/// Seçimi başlatır (açıksa kapatır).
pub fn pick() {
    unsafe {
        if let Some(hwnd) = with(|p| p.hwnd) {
            let _ = DestroyWindow(hwnd);
            return;
        }
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        if w <= 0 || h <= 0 {
            return;
        }
        let Some(shot) = capture(x, y, w, h) else {
            macview::say(t("Ekran görüntüsü alınamadı.", "Could not capture the screen."));
            return;
        };
        let Ok(module) = GetModuleHandleW(None) else { return };
        let instance: HINSTANCE = module.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_CROSS).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let Ok(hwnd) = CreateWindowExW(style, CLASS, w!("Ayna Merkezi"), WS_POPUP, x, y, w, h, HWND::default(), HMENU::default(), instance, None) else {
            return;
        };
        let dim = shot.px.iter().map(|p| (p >> 1) & 0x007F_7F7F).collect();
        STATE.with(|c| *c.borrow_mut() = Some(Picker { hwnd, shot, dim, from: None, to: (0, 0), text: None }));
        // Oyun fareyi pencereye hapsetmişse seçim için bırakılır.
        let _ = ClipCursor(None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// İki köşeden sıralı dikdörtgen (sol, üst, sağ, alt), görüntünün içinde.
fn area(a: (i32, i32), b: (i32, i32), w: i32, h: i32) -> [i32; 4] {
    let x = |v: i32| v.clamp(0, w);
    let y = |v: i32| v.clamp(0, h);
    [x(a.0.min(b.0)), y(a.1.min(b.1)), x(a.0.max(b.0)), y(a.1.max(b.1))]
}

fn crop(img: &Image, [l, t, r, b]: [i32; 4]) -> Image {
    let (w, h) = (r - l, b - t);
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in t..b {
        let at = (y * img.w) as usize;
        px.extend_from_slice(&img.px[at + l as usize..at + r as usize]);
    }
    Image { w, h, px }
}

/// Küçük yazı daha iyi tanınsın diye iki katına büyütür; çevresine zemin renginde boşluk bırakır.
fn prepare(img: &Image, max: i32) -> Image {
    let pad = 16;
    let k = if img.h < 900 && (img.w.max(img.h) + 2 * pad) * 2 <= max { 2 } else { 1 };
    let (w, h) = (((img.w + 2 * pad) * k).min(max), ((img.h + 2 * pad) * k).min(max));
    let back = img.px.first().copied().unwrap_or(0);
    let at = |x: i32, y: i32| if (0..img.w).contains(&x) && (0..img.h).contains(&y) { img.px[(y * img.w + x) as usize] } else { back };
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = (x / k - pad, y / k - pad);
            // Ara pikseller komşuların ortalaması (düz büyütme kenarları basamaklı yapar).
            let mix = |a: u32, b: u32| ((a & 0x00FE_FEFE) >> 1) + ((b & 0x00FE_FEFE) >> 1);
            let mut c = at(sx, sy);
            if k == 2 && x % 2 == 1 {
                c = mix(c, at(sx + 1, sy));
            }
            if k == 2 && y % 2 == 1 {
                c = mix(c, at(sx, sy + 1));
            }
            px.push(c | 0xFF00_0000);
        }
    }
    Image { w, h, px }
}

/// Türkçe ve İngilizce denenir; daha çok harf bulan sonuç alınır (eşitse Türkçe).
fn recognize(img: &Image) -> Result<String> {
    let img = prepare(img, OcrEngine::MaxImageDimension()?.min(8000) as i32);
    let bytes = img.px.len() as u32 * 4;
    let buffer = Buffer::Create(bytes)?;
    unsafe {
        let to = buffer.cast::<IBufferByteAccess>()?.Buffer()?;
        std::ptr::copy_nonoverlapping(img.px.as_ptr() as *const u8, to, bytes as usize);
    }
    buffer.SetLength(bytes)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, img.w, img.h)?;
    let mut engines: Vec<OcrEngine> = ["tr", "en-US"]
        .iter()
        .filter_map(|tag| {
            let lang = Language::CreateLanguage(&HSTRING::from(*tag)).ok()?;
            OcrEngine::IsLanguageSupported(&lang).ok()?.then(|| OcrEngine::TryCreateFromLanguage(&lang).ok()).flatten()
        })
        .collect();
    if engines.is_empty() {
        engines.push(OcrEngine::TryCreateFromUserProfileLanguages()?);
    }
    let mut best = String::new();
    for engine in engines {
        let mut out = String::new();
        for line in engine.RecognizeAsync(&bitmap)?.get()?.Lines()? {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&line.Text()?.to_string());
        }
        let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).count();
        // İngilizce ancak belirgin biçimde daha çok bulduysa Türkçe'nin yerine geçer (ı, ş, ğ korunur).
        if letters(&out) > letters(&best) + letters(&best) / 10 {
            best = out;
        }
    }
    Ok(best)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            with(|p| paint(dc, p, &ps.rcPaint));
            let _ = EndPaint(hwnd, &ps);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONDOWN => {
            SetCapture(hwnd);
            with(|p| {
                p.from = Some(point(lp));
                p.to = point(lp);
            });
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_MOUSEMOVE => {
            let dirty = with(|p| {
                let from = p.from?;
                let old = area(from, p.to, p.shot.w, p.shot.h);
                p.to = point(lp);
                let new = area(from, p.to, p.shot.w, p.shot.h);
                // Yalnız değişen bölge çizilir (4K ekranlarda akıcı kalsın).
                Some(RECT { left: old[0].min(new[0]) - 3, top: old[1].min(new[1]) - 3, right: old[2].max(new[2]) + 3, bottom: old[3].max(new[3]) + 3 })
            })
            .flatten();
            if let Some(r) = dirty {
                let _ = InvalidateRect(hwnd, Some(&r), false);
            }
        }
        WM_LBUTTONUP => {
            let picked = with(|p| {
                let a = area(p.from.take()?, point(lp), p.shot.w, p.shot.h);
                (a[2] - a[0] >= 8 && a[3] - a[1] >= 8).then(|| crop(&p.shot, a))
            })
            .flatten();
            let _ = ReleaseCapture();
            let Some(img) = picked else {
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            };
            // Seçim ekranı hemen kalkar; pencere sonuç gelene dek gizli bekler.
            let _ = ShowWindow(hwnd, SW_HIDE);
            let target = hwnd.0 as isize;
            std::thread::spawn(move || {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
                let text = Box::new(recognize(&img).map_err(|e| e.to_string()));
                let raw = Box::into_raw(text);
                if PostMessageW(HWND(target as _), WM_APP_TEXT, WPARAM(0), LPARAM(raw as isize)).is_err() {
                    drop(Box::from_raw(raw));
                }
            });
        }
        WM_APP_TEXT => {
            // Yalnız bu süreçteki iş parçacığı bu iletiyi gönderir.
            let text = *Box::from_raw(lp.0 as *mut std::result::Result<String, String>);
            with(|p| p.text = Some(text));
            finish(hwnd);
        }
        WM_RBUTTONUP => {
            let _ = DestroyWindow(hwnd);
        }
        WM_KEYDOWN if wp.0 == 0x1B => {
            let _ = DestroyWindow(hwnd);
        }
        // Başka pencereye geçildi: vazgeçilir (sonuç bekleniyorsa pencere zaten gizlidir).
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 && IsWindowVisible(hwnd).as_bool() => {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        WM_CLOSE => {
            if IsWindowVisible(hwnd).as_bool() {
                let _ = DestroyWindow(hwnd);
            }
        }
        WM_NCDESTROY => {
            STATE.with(|c| {
                if let Ok(mut s) = c.try_borrow_mut() {
                    *s = None;
                }
            });
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

unsafe fn finish(hwnd: HWND) {
    let text = with(|p| p.text.take()).flatten();
    let _ = DestroyWindow(hwnd);
    match text {
        Some(Ok(s)) if !s.trim().is_empty() => {
            let chars = s.chars().count();
            if clipboard::write(macview::main_hwnd(), &Clip::Text(s)).is_some() {
                macview::say(&tf("Yazı panoda: {} karakter.", "Text copied: {} characters.", &[&chars]));
            }
        }
        Some(Err(e)) => {
            util::log(&format!("Yazı tanınamadı: {e}"));
            macview::say(t("Bu Windows'ta yazı tanıma kurulu değil.", "Text recognition is not installed on this Windows."));
        }
        _ => macview::say(t("Seçilen alanda yazı bulunamadı.", "No text found in the selected area.")),
    }
}

unsafe fn paint(dc: HDC, p: &Picker, dirty: &RECT) {
    let (w, h) = (p.shot.w, p.shot.h);
    let sel = p.from.map(|f| area(f, p.to, w, h));
    let [l, t, r, b] = area((dirty.left, dirty.top), (dirty.right, dirty.bottom), w, h);
    if r <= l || b <= t {
        return;
    }
    let mut out = Vec::with_capacity(((r - l) * (b - t)) as usize);
    for y in t..b {
        let row = (y * w) as usize;
        out.extend_from_slice(&p.dim[row + l as usize..row + r as usize]);
        let start = out.len() - (r - l) as usize;
        if let Some([sl, st, sr, sb]) = sel.filter(|s| y >= s[1] - 2 && y < s[3] + 2) {
            let edge = y < st || y >= sb;
            for x in (sl - 2).max(l)..(sr + 2).min(r) {
                let inside = !edge && x >= sl && x < sr;
                out[start + (x - l) as usize] = if inside { p.shot.px[row + x as usize] } else { 0x00_0A84FF };
            }
        }
    }
    SetDIBitsToDevice(dc, l, t, (r - l) as u32, (b - t) as u32, 0, 0, 0, (b - t) as u32, out.as_ptr() as _, &info(r - l, b - t), DIB_RGB_COLORS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_the_selected_area() {
        let img = Image { w: 4, h: 3, px: (0..12).collect() };
        let a = area((3, 2), (1, 0), 4, 3);
        assert_eq!(a, [1, 0, 3, 2]);
        assert_eq!(crop(&img, a).px, [1, 2, 5, 6]);
        assert_eq!(area((-5, -5), (99, 99), 4, 3), [0, 0, 4, 3]);
        let p = prepare(&img, 8000);
        assert_eq!((p.w, p.h, p.px.len()), (72, 70, 72 * 70));
    }

    /// GDI ile çizilen Türkçe yazı geri okunur (Windows'ta yazı tanıma kuruluysa).
    #[test]
    fn reads_turkish_text() {
        let (w, h) = (700, 90);
        let img = unsafe {
            let mem = CreateCompatibleDC(HDC::default());
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(mem, &info(w, h), DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0).unwrap();
            let old = SelectObject(mem, bitmap);
            let font = CreateFontW(-30, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, w!("Segoe UI"));
            let old_font = SelectObject(mem, font);
            let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
            FillRect(mem, &r, HBRUSH(GetStockObject(WHITE_BRUSH).0));
            let mut text: Vec<u16> = "Ekran paylaşımı çalışıyor 2026".encode_utf16().collect();
            DrawTextW(mem, &mut text, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            let _ = GdiFlush();
            let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).to_vec();
            SelectObject(mem, old_font);
            SelectObject(mem, old);
            let _ = DeleteObject(font);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(mem);
            Image { w, h, px }
        };
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        match recognize(&img) {
            Ok(s) => assert!(s.contains("Ekran") && s.contains("2026"), "{s}"),
            Err(e) => eprintln!("yazı tanıma yok: {e}"),
        }
    }
}
