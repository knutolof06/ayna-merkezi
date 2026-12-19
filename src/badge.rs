//! Hesap ikonlarının sağ alt köşesindeki küçük harf: hesabın adının ilk harfi; aynı harfli hesaplarda ikinci bir
//! karakterle ayrılır (addaki son rakam, yoksa sıra). Kullanıcı Ayarlar'dan kendi 1–2 karakterini verebilir.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::i18n::{lang, t, tf, Lang};
use crate::taskbar::{fill, round_rect_sdf, Canvas};
use crate::util;

/// Satır başına "tür:anahtar\tetiket".
const SETTING: PCWSTR = w!("IkonEtiketleri");
const MAX_CHARS: usize = 2;

pub fn rdp_id(key: &str) -> String {
    format!("rdp:{key}")
}

pub fn pc_id(code: &str) -> String {
    format!("pc:{code}")
}

// ---------------------------------------------------------------------------------------------
// Saf işlevler.

/// Büyük harf; Türkçede i → İ, ı → I. Tek karaktere sığmayan büyük biçim (ß → SS) olduğu gibi kalır.
fn upper(c: char, turkish: bool) -> char {
    if turkish && c == 'i' {
        return 'İ';
    }
    let mut up = c.to_uppercase();
    match (up.next(), up.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

/// Kullanıcının yazdığı etiket: en çok iki harf/rakam, büyük.
pub fn clean(text: &str, turkish: bool) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).take(MAX_CHARS).map(|c| upper(c, turkish)).collect()
}

fn parse(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (id, label) = l.trim_end_matches('\r').split_once('\t')?;
            (!id.is_empty() && !label.is_empty() && label.chars().count() <= MAX_CHARS).then(|| (id.to_string(), label.to_string()))
        })
        .collect()
}

fn serialize(list: &[(String, String)]) -> String {
    list.iter().map(|(id, label)| format!("{id}\t{label}")).collect::<Vec<_>>().join("\n")
}

/// Hesapların etiketleri (listedeki sırayla). `accounts`: (kimlik, ad); `custom`: kullanıcının verdikleri.
/// İlk harf tekse yalnız o; çakışıyorsa yanına addaki son rakam ("Sunucu-2" → "S2"), o da çakışıyorsa ya da
/// rakam yoksa kullanılmayan ilk sıra (1–9, sonra A–Z).
pub fn compute(accounts: &[(String, String)], custom: &[(String, String)], turkish: bool) -> Vec<String> {
    let own: Vec<Option<String>> = accounts.iter().map(|(id, _)| custom.iter().find(|c| &c.0 == id).map(|c| c.1.clone())).collect();
    let taken: HashSet<String> = own.iter().flatten().cloned().collect();
    let mut used = taken.clone();
    let first: Vec<String> = accounts
        .iter()
        .map(|(_, name)| name.chars().find(|c| c.is_alphanumeric()).map_or_else(|| "?".into(), |c| upper(c, turkish).to_string()))
        .collect();
    let digit: Vec<Option<String>> =
        accounts.iter().zip(&first).map(|((_, name), f)| name.chars().rev().find(|c| c.is_ascii_digit()).map(|d| format!("{f}{d}"))).collect();
    let auto: Vec<usize> = (0..accounts.len()).filter(|i| own[*i].is_none()).collect();
    let mut out = own;
    for &i in &auto {
        if auto.iter().filter(|j| first[**j] == first[i]).count() == 1 && !taken.contains(&first[i]) {
            out[i] = Some(first[i].clone());
            used.insert(first[i].clone());
        }
    }
    for &i in &auto {
        let Some(d) = digit[i].as_ref().filter(|_| out[i].is_none()) else { continue };
        if auto.iter().filter(|j| digit[**j].as_ref() == Some(d)).count() == 1 && !taken.contains(d) {
            out[i] = Some(d.clone());
            used.insert(d.clone());
        }
    }
    for &i in &auto {
        if out[i].is_none() {
            let label = "123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().map(|n| format!("{}{n}", first[i])).find(|l| !used.contains(l)).unwrap_or_else(|| first[i].clone());
            used.insert(label.clone());
            out[i] = Some(label);
        }
    }
    out.into_iter().map(|l| l.unwrap_or_default()).collect()
}

// ---------------------------------------------------------------------------------------------
// Kullanıcının etiketleri.

thread_local! {
    static CUSTOM: RefCell<Option<Vec<(String, String)>>> = const { RefCell::new(None) };
}

fn custom() -> Vec<(String, String)> {
    if let Some(v) = CUSTOM.with(|c| c.borrow().clone()) {
        return v;
    }
    let v = util::read_text_setting(SETTING).map(|s| parse(&s)).unwrap_or_default();
    CUSTOM.with(|c| *c.borrow_mut() = Some(v.clone()));
    v
}

fn save(list: Vec<(String, String)>) {
    if !util::write_text_setting(SETTING, &serialize(&list)) {
        util::log("İkon etiketleri kaydedilemedi.");
    }
    CUSTOM.with(|c| *c.borrow_mut() = Some(list));
}

/// Hesabın etiketini değiştirir; boşsa addan hesaplanana döner.
pub fn set(id: &str, label: &str) {
    let mut list = custom();
    let had = list.iter().any(|c| c.0 == id);
    list.retain(|c| c.0 != id);
    if !label.is_empty() {
        list.push((id.to_string(), label.to_string()));
    } else if !had {
        return;
    }
    save(list);
}

/// Hesabın kimliği değişti (düzenlendi): etiketi onunla gider.
pub fn rekey(old: &str, new: &str) {
    if let Some(label) = custom().into_iter().find(|c| c.0 == old).map(|c| c.1) {
        set(old, "");
        set(new, &label);
    }
}

/// Güncel etiketler.
pub fn labels(accounts: &[(String, String)]) -> Vec<String> {
    compute(accounts, &custom(), lang() == Lang::Tr)
}

// ---------------------------------------------------------------------------------------------
// Çizim.

/// Rozetin yarı eni ve yarı boyu (`s` ölçeğinde).
pub fn half(label: &str, s: f32) -> (f32, f32) {
    (if label.chars().count() > 1 { 8.5 * s } else { 6.0 * s }, 6.0 * s)
}

/// Yuvarlak köşeli küçük kutu, içinde harf (kutu `fg`, harf `bg` renginde).
pub fn draw(c: &mut Canvas, cx: f32, cy: f32, s: f32, label: &str, fg: [f32; 3], bg: [f32; 3]) {
    let (hw, hh) = half(label, s);
    c.draw_in([cx - hw - 1.0, cy - hh - 1.0, cx + hw + 1.0, cy + hh + 1.0], fg, 1.0, |x, y| fill(round_rect_sdf(x, y, cx, cy, hw, hh, 3.2 * s)));
    let Some((w, h, mask)) = fitted(label, s) else { return };
    // Tam piksele oturur: küçük boyda harf bulanıklaşmasın.
    let (x0, y0) = ((cx - w as f32 / 2.0).round(), (cy - h as f32 / 2.0).round());
    c.draw_in([x0, y0, x0 + w as f32, y0 + h as f32], bg, 1.0, |x, y| {
        let (ix, iy) = ((x - x0) as usize, (y - y0) as usize);
        if ix < w && iy < h {
            mask[iy * w + ix]
        } else {
            0.0
        }
    });
}

/// En, boy ve örtü (0..1).
type Mask = (usize, usize, Vec<f32>);

thread_local! {
    /// İkonlar her fare hareketinde yeniden çizilir: harf bir kez üretilir.
    static MASKS: RefCell<HashMap<(String, u32), Mask>> = RefCell::new(HashMap::new());
}

/// Kutuya pay bırakarak sığan en büyük harf (geniş "W9" ve noktalı "İ" küçülür).
fn fitted(label: &str, s: f32) -> Option<Mask> {
    let key = (label.to_string(), s.to_bits());
    if let Some(m) = MASKS.with(|c| c.borrow().get(&key).cloned()) {
        return Some(m);
    }
    let mask = fit(label, s)?;
    MASKS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 128 {
            c.clear();
        }
        c.insert(key, mask.clone());
    });
    Some(mask)
}

fn fit(label: &str, s: f32) -> Option<Mask> {
    let (hw, hh) = half(label, s);
    let mut px = 10.0 * s;
    loop {
        let mask = unsafe { text_mask(label, px) }?;
        if (mask.0 as f32 <= 2.0 * hw - 3.0 * s && mask.1 as f32 <= 2.0 * hh - 3.0 * s) || px <= 6.0 * s {
            return Some(mask);
        }
        px -= (0.5 * s).max(0.5);
    }
}

/// Metnin örtü maskesi, çevresindeki boşluk atılmış (mürekkep kutusu): en, boy, 0..1.
unsafe fn text_mask(label: &str, px: f32) -> Option<Mask> {
    let text: Vec<u16> = label.encode_utf16().collect();
    let (w, h) = ((px * 4.0).ceil() as i32, (px * 2.0).ceil() as i32);
    if text.is_empty() || w <= 0 || h <= 0 {
        return None;
    }
    let mem = CreateCompatibleDC(HDC::default());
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
    let mut out = None;
    if let Ok(bmp) = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
        let mut lf = LOGFONTW { lfHeight: -px.round().max(1.0) as i32, lfWeight: FW_BOLD.0 as i32, lfQuality: ANTIALIASED_QUALITY, ..Default::default() };
        for (dst, src) in lf.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
            *dst = src;
        }
        let font = CreateFontIndirectW(&lf);
        let (old_bmp, old_font) = (SelectObject(mem, bmp), SelectObject(mem, font));
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, COLORREF(0x00FF_FFFF));
        let _ = TextOutW(mem, px as i32, 0, &text);
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
        let cover = |x: i32, y: i32| ((pixels[(y * w + x) as usize] >> 8) & 0xFF) as f32 / 255.0;
        let ink: Vec<(i32, i32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|(x, y)| cover(*x, *y) > 0.1).collect();
        if let (Some(x0), Some(x1), Some(y0), Some(y1)) =
            (ink.iter().map(|p| p.0).min(), ink.iter().map(|p| p.0).max(), ink.iter().map(|p| p.1).min(), ink.iter().map(|p| p.1).max())
        {
            let mask = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).map(|(x, y)| cover(x, y)).collect();
            out = Some(((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize, mask));
        }
        SelectObject(mem, old_font);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(font);
        let _ = DeleteObject(bmp);
    }
    let _ = DeleteDC(mem);
    out
}

// ---------------------------------------------------------------------------------------------
// Etiketi soran küçük pencere.

const ID_EDIT: u16 = 100;

thread_local! {
    static ANSWER: RefCell<String> = const { RefCell::new(String::new()) };
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Etiketi sorar ve kaydeder; değiştiyse `true`. İleti pompalar: durum ödünçteyken çağrılmaz.
pub fn ask(owner: HWND, id: &str, name: &str) -> bool {
    if OPEN.with(|o| o.replace(true)) {
        return false;
    }
    let before = custom().into_iter().find(|c| c.0 == id).map(|c| c.1).unwrap_or_default();
    ANSWER.with(|a| *a.borrow_mut() = before.clone());
    let prompt = tf("“{}” ikonundaki harf (1–2 karakter). Boş bırakırsanız addan alınır.", "Letter on the “{}” icon (1–2 characters). Leave it empty to use the name.", &[&name]);
    let template = template(&prompt);
    let ok = unsafe {
        let module: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        DialogBoxIndirectParamW(module, template.as_ptr() as *const DLGTEMPLATE, owner, Some(dialog), LPARAM(0)) == IDOK.0 as isize
    };
    OPEN.with(|o| o.set(false));
    let after = clean(&ANSWER.with(|a| a.borrow().clone()), lang() == Lang::Tr);
    if !ok || after == before {
        return false;
    }
    set(id, &after);
    true
}

/// Bellekteki iletişim kutusu tanımı (DLGTEMPLATE); `u32` dizisi: DWORD hizası.
fn template(prompt: &str) -> Vec<u32> {
    fn text(v: &mut Vec<u16>, s: &str) {
        v.extend(s.encode_utf16());
        v.push(0);
    }
    fn dword(v: &mut Vec<u16>, n: u32) {
        v.extend([n as u16, (n >> 16) as u16]);
    }
    let mut v: Vec<u16> = Vec::new();
    let style = WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0 | (DS_MODALFRAME | DS_SETFONT | DS_CENTER) as u32;
    dword(&mut v, style);
    dword(&mut v, 0);
    // Öğe sayısı, x, y, en, boy; menü ve sınıf yok.
    v.extend([4, 0, 0, 190, 88]);
    v.extend([0, 0]);
    text(&mut v, "Ayna");
    v.push(9);
    text(&mut v, "Segoe UI");
    let child = WS_CHILD.0 | WS_VISIBLE.0;
    // (stil, [x, y, en, boy], kimlik, sınıf, metin); sınıf: 0x80 düğme, 0x81 alan, 0x82 metin.
    let items: [(u32, [u16; 4], u16, u16, &str); 4] = [
        // 0x80 SS_NOPREFIX: addaki "&" olduğu gibi görünür.
        (child | 0x80, [8, 8, 174, 30], 0xFFFF, 0x82, prompt),
        (child | WS_BORDER.0 | WS_TABSTOP.0 | ES_CENTER as u32, [8, 42, 40, 14], ID_EDIT, 0x81, ""),
        (child | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32, [74, 66, 52, 15], IDOK.0 as u16, 0x80, t("Kaydet", "Save")),
        (child | WS_TABSTOP.0, [130, 66, 52, 15], IDCANCEL.0 as u16, 0x80, t("Vazgeç", "Cancel")),
    ];
    for (style, rect, id, class, label) in items {
        if v.len() % 2 == 1 {
            v.push(0);
        }
        dword(&mut v, style);
        dword(&mut v, 0);
        v.extend(rect);
        v.push(id);
        v.extend([0xFFFF, class]);
        text(&mut v, label);
        v.push(0);
    }
    v.chunks(2).map(|c| c[0] as u32 | (c.get(1).copied().unwrap_or(0) as u32) << 16).collect()
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            if let Ok(edit) = GetDlgItem(hwnd, ID_EDIT as i32) {
                // 0x00C5 EM_LIMITTEXT, 0x00B1 EM_SETSEL.
                SendMessageW(edit, 0x00C5, WPARAM(MAX_CHARS), LPARAM(0));
                let text = util::wide(&ANSWER.with(|a| a.borrow().clone()));
                let _ = SetWindowTextW(edit, PCWSTR(text.as_ptr()));
                SendMessageW(edit, 0x00B1, WPARAM(0), LPARAM(-1));
                let _ = SetFocus(edit);
            }
            // Odak elle verildi.
            0
        }
        WM_COMMAND => {
            let id = (wp.0 & 0xFFFF) as i32;
            if id == IDOK.0 {
                let mut buf = [0u16; 16];
                let n = GetDlgItemTextW(hwnd, ID_EDIT as i32, &mut buf) as usize;
                ANSWER.with(|a| *a.borrow_mut() = String::from_utf16_lossy(&buf[..n.min(buf.len())]));
            }
            if id == IDOK.0 || id == IDCANCEL.0 {
                let _ = EndDialog(hwnd, id as isize);
                return 1;
            }
            0
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<(String, String)> {
        v.iter().enumerate().map(|(i, n)| (format!("k{i}"), n.to_string())).collect()
    }

    #[test]
    fn first_letter_when_unique() {
        assert_eq!(compute(&names(&["Ofis", "ev", "izmir"]), &[], true), ["O", "E", "İ"]);
        assert_eq!(compute(&names(&["izmir"]), &[], false), ["I"]);
        assert_eq!(compute(&names(&["(şube) 2"]), &[], true), ["Ş"]);
        assert_eq!(compute(&names(&["***"]), &[], true), ["?"]);
        assert!(compute(&[], &[], true).is_empty());
    }

    #[test]
    fn clashing_letters_get_a_digit() {
        assert_eq!(compute(&names(&["Sunucu-1", "Sunucu-2", "Ev"]), &[], true), ["S1", "S2", "E"]);
        // Rakamsız: sıra. Adında rakam olan kendi rakamını korur.
        assert_eq!(compute(&names(&["İş PC", "İş Laptop"]), &[], true), ["İ1", "İ2"]);
        assert_eq!(compute(&names(&["Sunucu", "Sunucu 1"]), &[], true), ["S2", "S1"]);
        // Aynı rakamla bitenler de ayrılır.
        assert_eq!(compute(&names(&["Sunucu 1", "Sunum 1"]), &[], true), ["S1", "S2"]);
        let set: HashSet<String> = compute(&names(&["a"; 30]), &[], true).into_iter().collect();
        assert_eq!(set.len(), 30);
    }

    #[test]
    fn own_label_wins_and_is_not_reused() {
        let custom = vec![("k1".to_string(), "S".to_string())];
        assert_eq!(compute(&names(&["Sunucu", "Ofis"]), &custom, true), ["S1", "S"]);
        assert_eq!(clean(" ab c", true), "AB");
        assert_eq!(clean("i2", true), "İ2");
        assert_eq!(clean("-*", true), "");
    }

    #[test]
    fn labels_setting_round_trips() {
        let list = vec![("rdp:burak@ofis".to_string(), "OF".to_string()), ("pc:123456789".to_string(), "E".to_string())];
        assert_eq!(parse(&serialize(&list)), list);
        assert_eq!(parse("bozuk\n\tX\nrdp:a\tABC\nrdp:b\tB\r\n"), vec![("rdp:b".to_string(), "B".to_string())]);
    }

    #[test]
    fn letters_fit_their_box_at_every_scale() {
        for s in [1.0f32, 1.25, 1.5, 2.0] {
            for label in ["İ", "S2", "Ş", "W", "W9", "İ2", "Q8"] {
                let (w, h, mask) = fitted(label, s).expect("maske");
                let (hw, hh) = half(label, s);
                assert!(w as f32 <= 2.0 * hw - 2.0 * s && h as f32 <= 2.0 * hh - 2.0 * s, "{label} %{}: {w}×{h}", s * 100.0);
                assert!(mask.iter().cloned().fold(0.0, f32::max) > 0.8, "{label}");
            }
        }
    }
}
