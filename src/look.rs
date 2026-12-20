//! Ayna'nın görünümü: renkler, yazı tipleri ve bütün pencerelerin paylaştığı çizim yardımcıları (anahtar, kaydırıcı,
//! düğme, kart). Pencereler kendi çizilir; metin GDI ile üstüne yazılır (ClearType).

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;

use crate::taskbar::{fill, hex, round_rect_sdf, segment_sdf, Canvas};
use crate::util;

pub(crate) const WM_MOUSELEAVE: u32 = 0x02A3;

pub(crate) struct Fonts {
    pub title: HFONT,
    pub name: HFONT,
    pub body: HFONT,
    pub small: HFONT,
    pub code: HFONT,
    pub big: HFONT,
    /// Pencere ve bölüm başlıkları.
    pub head: HFONT,
    /// Segoe MDL2 simgeleri.
    pub icon: HFONT,
}

/// Başlıkların ve kodların yazı tipi; Windows'ta yoksa gövdeninki.
fn display_face() -> &'static str {
    static FACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let there = *FACE.get_or_init(|| unsafe {
        let font = make_font("Bahnschrift", 20.0, 400, CLEARTYPE_QUALITY);
        let dc = CreateCompatibleDC(HDC::default());
        let old = SelectObject(dc, font);
        let mut name = [0u16; 32];
        let n = GetTextFaceW(dc, Some(&mut name)).max(1) as usize;
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(font);
        String::from_utf16_lossy(&name[..n - 1]) == "Bahnschrift"
    });
    if there {
        "Bahnschrift"
    } else {
        "Segoe UI"
    }
}

fn make_font(face: &str, px: f32, weight: i32, quality: FONT_QUALITY) -> HFONT {
    let mut lf = LOGFONTW { lfHeight: -px.round() as i32, lfWeight: weight, lfQuality: quality, ..Default::default() };
    for (dst, src) in lf.lfFaceName.iter_mut().zip(face.encode_utf16()) {
        *dst = src;
    }
    unsafe { CreateFontIndirectW(&lf) }
}

impl Fonts {
    pub(crate) fn new(scale: f32) -> Fonts {
        let make = |size: f32, weight: i32| make_font("Segoe UI", size * scale, weight, CLEARTYPE_QUALITY);
        let display = |size: f32, weight: i32| make_font(display_face(), size * scale, weight, CLEARTYPE_QUALITY);
        Fonts {
            title: display(18.0, 600),
            name: make(15.0, 600),
            body: make(14.0, 400),
            small: make(12.0, 400),
            code: display(17.0, 500),
            big: display(32.0, 600),
            head: display(23.0, 600),
            icon: make_font("Segoe MDL2 Assets", 16.0 * scale, 400, ANTIALIASED_QUALITY),
        }
    }

    pub(crate) fn delete(&self) {
        unsafe {
            for f in [self.title, self.name, self.body, self.small, self.code, self.big, self.head, self.icon] {
                let _ = DeleteObject(f);
            }
        }
    }
}

/// Renkler: karanlık bir oda ve ışığın değdiği ayna. Mavi Windows tarafı, kehribar Mac tarafı, lamba ikisinin arası.
pub(crate) struct Palette {
    pub bg: [f32; 3],
    pub card: [f32; 3],
    pub field: [f32; 3],
    pub text: [f32; 3],
    pub secondary: [f32; 3],
    pub separator: [f32; 3],
    pub accent: [f32; 3],
    /// Vurgu renginin üstündeki yazı.
    pub on_accent: [f32; 3],
    pub switch_off: [f32; 3],
    /// Uyarı yazısı; `stop` beyaz yazılı kırmızı düğme.
    pub danger: [f32; 3],
    pub stop: [f32; 3],
    pub mac: [f32; 3],
    pub lamp: [f32; 3],
    pub good: [f32; 3],
    /// Klavye seçimi ve seçili simge: zeminden iyi ayrılan lamba rengi.
    pub ring: [f32; 3],
    /// Kartların ince kenarı.
    pub edge: [f32; 3],
}

pub(crate) fn palette(light: bool) -> Palette {
    if light {
        Palette {
            bg: hex(0xE7ECED),
            card: hex(0xFAFCFC),
            field: hex(0xE3E9EB),
            text: hex(0x131A1C),
            secondary: hex(0x566468),
            separator: hex(0xDFE6E7),
            accent: hex(0x175FBF),
            on_accent: hex(0xFFFFFF),
            switch_off: hex(0x7B898E),
            danger: hex(0xB9281E),
            stop: hex(0xC5322A),
            mac: hex(0x98540A),
            lamp: hex(0xEE9F26),
            good: hex(0x13703B),
            ring: hex(0x98540A),
            edge: hex(0xD3DCDE),
        }
    } else {
        Palette {
            bg: hex(0x0C1113),
            card: hex(0x151C1F),
            field: hex(0x243034),
            text: hex(0xE9EFEF),
            secondary: hex(0x94A2A6),
            separator: hex(0x232C30),
            accent: hex(0x6AAEFF),
            on_accent: hex(0x06121F),
            switch_off: hex(0x5E6D73),
            danger: hex(0xFF8073),
            stop: hex(0xC93A2E),
            mac: hex(0xFFB169),
            lamp: hex(0xFFE8BA),
            good: hex(0x45D483),
            ring: hex(0xFFE8BA),
            edge: hex(0x222B2F),
        }
    }
}

pub(crate) fn colorref(c: [f32; 3]) -> COLORREF {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    util::rgb(b(c[0]), b(c[1]), b(c[2]))
}

pub(crate) fn hit(b: &[f32; 4], x: i32, y: i32) -> bool {
    let (x, y) = (x as f32, y as f32);
    x >= b[0] && x < b[2] && y >= b[1] && y < b[3]
}

/// En yakın piksel; yarımlar hep aynı yöne (`round` eksilerde ters yöne gider, parça çizimi kayardı).
pub(crate) fn snap(v: f32) -> f32 {
    (v + 0.5).floor()
}

pub(crate) fn to_rect(b: &[f32; 4]) -> RECT {
    let [left, top, right, bottom] = b.map(|v| snap(v) as i32);
    RECT { left, top, right, bottom }
}

pub(crate) fn point(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

pub(crate) fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

/// Tuvali pencereye basar; `texts` GDI ile üstüne metin yazar (ClearType).
pub(crate) unsafe fn blit(hwnd: HWND, w: i32, h: i32, c: &Canvas, texts: impl FnOnce(HDC)) {
    let screen = GetDC(hwnd);
    with_dib(screen, w, h, c, texts, |mem, _| {
        let _ = BitBlt(screen, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    });
    ReleaseDC(hwnd, screen);
    let _ = ValidateRect(hwnd, None);
}

/// Tuval ve metinleri piksellere döker (BGRX): pencere ışığı sonradan ekler.
pub(crate) unsafe fn raster(w: i32, h: i32, c: &Canvas, texts: impl FnOnce(HDC)) -> Vec<u32> {
    let mut out = Vec::new();
    with_dib(HDC::default(), w, h, c, texts, |_, px| out = px.to_vec());
    out
}

/// Pikselleri pencerenin (x, y) noktasına yazar.
pub(crate) unsafe fn put(dc: HDC, x: i32, y: i32, w: i32, h: i32, px: &[u32]) {
    debug_assert_eq!(px.len(), (w * h) as usize);
    SetDIBitsToDevice(dc, x, y, w as u32, h as u32, 0, 0, 0, h as u32, px.as_ptr() as _, &dib_info(w, h), DIB_RGB_COLORS);
}

fn dib_info(w: i32, h: i32) -> BITMAPINFO {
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

unsafe fn with_dib(screen: HDC, w: i32, h: i32, c: &Canvas, texts: impl FnOnce(HDC), done: impl FnOnce(HDC, &[u32])) {
    let pixels = c.to_premultiplied_bgra();
    let mem = CreateCompatibleDC(screen);
    let info = dib_info(w, h);
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        let old = SelectObject(mem, bmp);
        SetBkMode(mem, TRANSPARENT);
        texts(mem);
        let _ = GdiFlush();
        let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
        #[cfg(test)]
        shots::take(w, h, px);
        done(mem, px);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
    }
    let _ = DeleteDC(mem);
}

/// Testlerde son çizilen pencerenin resmi: pencereler ekranda açılmadan görülebilsin (`gallery`).
#[cfg(test)]
pub(crate) mod shots {
    use std::cell::RefCell;

    thread_local! {
        static LAST: RefCell<Option<(i32, i32, Vec<u32>)>> = const { RefCell::new(None) };
    }

    pub fn take(w: i32, h: i32, px: &[u32]) {
        LAST.with(|l| *l.borrow_mut() = Some((w, h, px.to_vec())));
    }

    /// Ham BGRA; dosya adında en ve boy.
    pub fn save(dir: &std::path::Path, name: &str) {
        let (w, h, px) = LAST.with(|l| l.borrow_mut().take()).unwrap_or_else(|| panic!("{name} çizilmedi"));
        let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
        std::fs::write(dir.join(format!("{name}_{w}x{h}.raw")), bytes).unwrap();
    }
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

/// Işık lekesi: merkezde `alpha`, `r` uzaklıkta sıfır.
pub(crate) fn glow(c: &mut Canvas, x: f32, y: f32, r: f32, rgb: [f32; 3], alpha: f32) {
    c.draw_in([x - r, y - r, x + r, y + r], rgb, alpha, |px, py| (1.0 - ((px - x).powi(2) + (py - y).powi(2)).sqrt() / r).max(0.0).powi(2));
}

pub(crate) fn separator(c: &mut Canvas, x0: f32, x1: f32, y: f32, rgb: [f32; 3], s: f32) {
    let t = s.max(1.0);
    c.draw_in([x0, y - t, x1, y + t], rgb, 1.0, |_, py| if (py - y).abs() <= t / 2.0 { 1.0 } else { 0.0 });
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

/// "ΛYNΛ": harfler ayna gibi simetrik, çizgiyle çizilir. (x, y) sol üst köşe, `h` harf boyu; genişliği döner.
pub(crate) fn wordmark(c: &mut Canvas, x: f32, y: f32, h: f32, rgb: [f32; 3]) -> f32 {
    const STROKES: [&[(f32, f32)]; 5] = [
        &[(20.0, 236.0), (114.0, 20.0), (208.0, 236.0)],
        &[(272.0, 4.0), (364.0, 120.0), (456.0, 4.0)],
        &[(364.0, 112.0), (364.0, 236.0)],
        &[(548.0, 236.0), (548.0, 30.0), (708.0, 210.0), (708.0, 4.0)],
        &[(772.0, 236.0), (866.0, 20.0), (960.0, 236.0)],
    ];
    let k = h / 240.0;
    let half = 13.0 * k;
    for line in STROKES {
        let p: Vec<(f32, f32)> = line.iter().map(|(a, b)| (x + a * k, y + b * k)).collect();
        let (l, r) = p.iter().fold((f32::MAX, f32::MIN), |(l, r), q| (l.min(q.0), r.max(q.0)));
        c.draw_in([l - 2.0, y - 2.0, r + 2.0, y + h + 2.0], rgb, 1.0, |px, py| fill(p.windows(2).map(|w| segment_sdf(px, py, w[0], w[1])).fold(f32::MAX, f32::min) - half));
    }
    980.0 * k
}
