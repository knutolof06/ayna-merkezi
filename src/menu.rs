//! Açılır menü: iç içe, işaretli ve soluk satırlarıyla bir ağaçtan kurulur, seçilen satırın kimliğini verir.

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::util;

pub enum Item {
    Do { label: String, id: usize, checked: bool, enabled: bool },
    Sub { label: String, items: Vec<Item> },
    Line,
}

/// Olağan satır.
pub fn item(label: impl Into<String>, id: usize) -> Item {
    Item::Do { label: label.into(), id, checked: false, enabled: true }
}

/// Açık/kapalı ya da seçili satır.
pub fn check(label: impl Into<String>, id: usize, checked: bool) -> Item {
    Item::Do { label: label.into(), id, checked, enabled: true }
}

pub fn sub(label: impl Into<String>, items: Vec<Item>) -> Item {
    Item::Sub { label: label.into(), items }
}

/// Alt menüler üst menüyle birlikte silinir.
unsafe fn build(items: &[Item]) -> Option<HMENU> {
    let menu = CreatePopupMenu().ok()?;
    for i in items {
        match i {
            Item::Do { label, id, checked, enabled } => {
                let mut flags = MF_STRING;
                if *checked {
                    flags |= MF_CHECKED;
                }
                if !enabled {
                    flags |= MF_GRAYED;
                }
                // Menü metnin kopyasını tutar; "&" kısayol sayılmasın (hesap adında olabilir).
                let w = util::wide(&label.replace('&', "&&"));
                let _ = AppendMenuW(menu, flags, *id, PCWSTR(w.as_ptr()));
            }
            Item::Sub { label, items } => {
                if let Some(child) = build(items) {
                    let w = util::wide(&label.replace('&', "&&"));
                    let _ = AppendMenuW(menu, MF_POPUP, child.0 as usize, PCWSTR(w.as_ptr()));
                }
            }
            Item::Line => {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
        }
    }
    Some(menu)
}

/// İmlecin yerinde açar. Kimlikler 1'den başlar. İleti pompalar: durum ödünçteyken çağrılmaz.
pub fn popup(owner: HWND, items: &[Item]) -> Option<usize> {
    unsafe {
        let menu = build(items)?;
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Dışarı tıklanınca kapansın.
        let _ = SetForegroundWindow(owner);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, owner, None).0;
        let _ = PostMessageW(owner, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        (picked > 0).then_some(picked as usize)
    }
}
