//! Pano geçmişi (Ctrl+Alt+V): bu bilgisayarda ve Mac'te kopyalananlar. Yalnız bellekte tutulur, diske
//! yazılmaz; parola yöneticilerinin gizli işaretlediği içerik hiç alınmaz. Uygulama kapanınca silinir.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::Gdi::*;

use crate::clipboard::{self, Clip};
use crate::features::Feature;
use crate::i18n::{t, tf};
use crate::macextra::ICON;

const MAX_ITEMS: usize = 50;
const MAX_IMAGES: usize = 10;
const MAX_IMAGE_BYTES: usize = 100 << 20;
const MAX_TEXT: usize = 100 << 10;

#[derive(PartialEq)]
pub enum Entry {
    Clip(Clip),
    Files(Vec<PathBuf>),
}

#[derive(Clone)]
pub struct Item {
    entry: Arc<Entry>,
    /// Mac'te kopyalandı.
    pub mac: bool,
    /// Listede görünen tek satır.
    pub label: String,
    /// Resmin küçük görüntüsü (`macextra::App` simgesi gibi).
    pub thumb: Option<Arc<[u8]>>,
}

thread_local! {
    static ITEMS: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) };
}

pub fn clear() {
    ITEMS.with(|i| i.borrow_mut().clear());
}

pub fn items() -> Vec<Item> {
    ITEMS.with(|i| i.borrow().clone())
}

pub fn remove(item: &Item) {
    ITEMS.with(|i| i.borrow_mut().retain(|x| !Arc::ptr_eq(&x.entry, &item.entry)));
}

pub fn add(entry: Entry, mac: bool) {
    if Feature::History.on() {
        ITEMS.with(|i| insert(&mut i.borrow_mut(), entry, mac));
    }
}

fn image_bytes(item: &Item) -> usize {
    match &*item.entry {
        Entry::Clip(Clip::Image(b)) => b.len(),
        _ => 0,
    }
}

fn insert(items: &mut Vec<Item>, entry: Entry, mac: bool) {
    let label = match &entry {
        Entry::Clip(Clip::Text(s)) => {
            let line = s.split_whitespace().take(40).collect::<Vec<_>>().join(" ");
            if line.is_empty() || s.len() > MAX_TEXT {
                return;
            }
            line.chars().take(200).collect()
        }
        Entry::Clip(Clip::Image(b)) => {
            let side = |at: usize| b.get(at..at + 4).map_or(0, |v| i32::from_le_bytes([v[0], v[1], v[2], v[3]]).unsigned_abs());
            tf("Resim ({}×{})", "Image ({}×{})", &[&side(18), &side(22)])
        }
        Entry::Files(files) => {
            let name = files.first().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if files.len() > 1 {
                tf("{} ve {} öğe daha", "{} and {} more", &[&name, &(files.len() - 1)])
            } else {
                name
            }
        }
    };
    // Aynı içerik yeniden kopyalandı: yalnız başa gelir.
    if let Some(i) = items.iter().position(|x| *x.entry == entry) {
        let old = items.remove(i);
        items.insert(0, old);
        return;
    }
    let thumb = match &entry {
        Entry::Clip(Clip::Image(b)) => thumbnail(b),
        _ => None,
    };
    items.insert(0, Item { entry: Arc::new(entry), mac, label, thumb });
    items.truncate(MAX_ITEMS);
    let (mut count, mut bytes) = (0, 0);
    items.retain(|i| {
        let n = image_bytes(i);
        if n == 0 {
            return true;
        }
        count += 1;
        bytes += n;
        count == 1 || (count <= MAX_IMAGES && bytes <= MAX_IMAGE_BYTES)
    });
}

/// Öğeyi panoya koyar (Mac'e de her zamanki gibi gider).
pub fn restore(owner: HWND, item: &Item) -> Result<(), &'static str> {
    let written = match &*item.entry {
        Entry::Clip(clip) => clipboard::write(owner, clip),
        Entry::Files(files) => {
            let left: Vec<PathBuf> = files.iter().filter(|f| f.exists()).cloned().collect();
            if left.is_empty() {
                return Err(t("Dosya artık yerinde değil.", "The file is no longer there."));
            }
            clipboard::write_files(owner, &left)
        }
    };
    written.map(|_| ()).ok_or(t("Pano başka bir uygulamada açık; yeniden deneyin.", "The clipboard is in use by another app; try again."))
}

/// BMP'nin kareye sığdırılmış küçük görüntüsü (BGRA, kenarlar saydam).
fn thumbnail(bmp: &[u8]) -> Option<Arc<[u8]>> {
    let offset = u32::from_le_bytes(bmp.get(10..14)?.try_into().ok()?) as usize;
    let dib = bmp.get(14..)?.to_vec();
    let side = |at: usize| i32::from_le_bytes([dib[at], dib[at + 1], dib[at + 2], dib[at + 3]]);
    let (w, h) = (side(4), side(8).abs());
    let k = ICON as f32 / w.max(h).max(1) as f32;
    let (tw, th) = (((w as f32 * k) as i32).max(1), ((h as f32 * k) as i32).max(1));
    let (tx, ty) = ((ICON as i32 - tw) / 2, (ICON as i32 - th) / 2);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: ICON as i32,
            biHeight: -(ICON as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mem = CreateCompatibleDC(HDC::default());
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let out = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0).ok().map(|bitmap| {
            let old = SelectObject(mem, bitmap);
            SetStretchBltMode(mem, HALFTONE);
            StretchDIBits(
                mem,
                tx,
                ty,
                tw,
                th,
                0,
                0,
                w,
                h,
                Some(dib.as_ptr().add(offset - 14) as _),
                dib.as_ptr() as *const BITMAPINFO,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            let _ = GdiFlush();
            let mut px = std::slice::from_raw_parts(bits as *const u8, ICON * ICON * 4).to_vec();
            for (i, p) in px.chunks_exact_mut(4).enumerate() {
                let (x, y) = ((i % ICON) as i32 - tx, (i / ICON) as i32 - ty);
                p[3] = if (0..tw).contains(&x) && (0..th).contains(&y) { 255 } else { 0 };
            }
            SelectObject(mem, old);
            let _ = DeleteObject(bitmap);
            px.into()
        });
        let _ = DeleteDC(mem);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Entry {
        Entry::Clip(Clip::Text(s.into()))
    }

    fn image(shade: u8, w: i32, h: i32) -> Vec<u8> {
        let mut dib = vec![0u8; 40];
        dib[0] = 40;
        dib[4..8].copy_from_slice(&w.to_le_bytes());
        dib[8..12].copy_from_slice(&h.to_le_bytes());
        dib[12] = 1;
        dib[14] = 32;
        dib.extend(std::iter::repeat_n(shade, (w * h * 4) as usize));
        clipboard::bmp_from_dib(&dib).unwrap()
    }

    #[test]
    fn newest_first_without_repeats() {
        let mut items = Vec::new();
        for s in ["a", "b", "  ", "a"] {
            insert(&mut items, text(s), false);
        }
        assert_eq!(items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        for n in 0..80 {
            insert(&mut items, text(&format!("n{n}")), true);
        }
        assert_eq!((items.len(), items[0].label.as_str()), (MAX_ITEMS, "n79"));
    }

    #[test]
    fn images_are_limited_and_have_thumbnails() {
        let mut items = Vec::new();
        for shade in 0..15 {
            insert(&mut items, Entry::Clip(Clip::Image(image(shade * 10, 8, 4))), false);
        }
        assert_eq!(items.len(), MAX_IMAGES);
        assert!(items[0].label.contains("8×4"));
        let thumb = items[0].thumb.clone().unwrap();
        // Yatay resim: ortası dolu, üstü saydam.
        assert_eq!(thumb[(32 * ICON + 32) * 4..][..4], [140, 140, 140, 255]);
        assert_eq!(thumb[3], 0);
    }
}
