//! Bildirim alanı ("gizli simgeleri göster") simgesi: uygulamanın logosu. Sol tık ayarları açar,
//! sağ tık menü (Ayarlar, güncelleme, çık).

use std::cell::Cell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NONE, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICONDATAW,
    NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::i18n::t;
use crate::taskbar;
use crate::util;

const CLASS: PCWSTR = w!("iPhoneAyna.Bildirim");
const WM_APP_TRAY: u32 = WM_APP + 40;
const ICON_ID: u32 = 1;
const MENU_SETTINGS: usize = 1;
const MENU_UPDATE: usize = 2;
const MENU_EXIT: usize = 3;

thread_local! {
    static WINDOW: Cell<HWND> = Cell::new(HWND::default());
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    /// Bildirim simgesi (bir kez oluşturulur).
    static ICON: Cell<isize> = const { Cell::new(0) };
}

pub fn create() {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let instance: HINSTANCE = module.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE::default(), CLASS, w!(""), WS_POPUP, 0, 0, 0, 0, HWND::default(), HMENU::default(), instance, None)
        else {
            return;
        };
        WINDOW.with(|w| w.set(hwnd));
        TASKBAR_CREATED.with(|c| c.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
        add(hwnd);
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: ICON_ID, ..Default::default() }
}

unsafe fn add(hwnd: HWND) {
    let mut d = data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = WM_APP_TRAY;
    let icon = ICON.with(|i| {
        if i.get() == 0 {
            i.set(taskbar::app_icon(GetSystemMetrics(SM_CXSMICON).max(16)).0 as isize);
        }
        i.get()
    });
    d.hIcon = HICON(icon as _);
    let tip: Vec<u16> = "Ayna".encode_utf16().collect();
    d.szTip[..tip.len()].copy_from_slice(&tip);
    let _ = Shell_NotifyIconW(NIM_ADD, &d);
    d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
}

/// Windows bildirimi (Mac'ten gelen bildirimler).
pub fn notify(title: &str, body: &str) {
    let hwnd = WINDOW.with(|w| w.get());
    if hwnd.is_invalid() {
        return;
    }
    fn put<const N: usize>(dst: &mut [u16; N], s: &str) {
        // Vekil çift ortasından kesilmesin diye karakter karakter.
        let mut at = 0;
        for c in s.chars() {
            let mut b = [0u16; 2];
            let u = c.encode_utf16(&mut b);
            if at + u.len() >= N {
                break;
            }
            dst[at..at + u.len()].copy_from_slice(u);
            at += u.len();
        }
    }
    let mut d = data(hwnd);
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_NONE;
    put(&mut d.szInfoTitle, title);
    // Boş metinli bildirim gösterilmez.
    put(&mut d.szInfo, if body.is_empty() { " " } else { body });
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

/// Çıkışta simge kaldırılır (Windows'ta artık simge kalmasın).
pub fn remove() {
    let hwnd = WINDOW.with(|w| w.get());
    if !hwnd.is_invalid() {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_APP_TRAY {
        // Sürüm 4: olay alt 16 bitte.
        // Sürüm 4'te tıklama NIN_SELECT/NIN_KEYSELECT, sağ tık WM_CONTEXTMENU olarak bir kez gelir.
        match (lp.0 & 0xFFFF) as u32 {
            0x0400 | 0x0401 => taskbar::open_hub(),
            WM_CONTEXTMENU => menu(hwnd),
            _ => {}
        }
        return LRESULT(0);
    }
    if msg == TASKBAR_CREATED.with(|c| c.get()) && msg != 0 {
        // Gezgin yeniden başladı: simge yeniden eklenir.
        add(hwnd);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe fn menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let items = [util::wide(t("Ayarları aç", "Settings")), util::wide(t("Güncellemeleri denetle", "Check for updates")), util::wide(t("Çık", "Quit"))];
    let _ = AppendMenuW(menu, MF_STRING, MENU_SETTINGS, PCWSTR(items[0].as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, MENU_UPDATE, PCWSTR(items[1].as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, PCWSTR(items[2].as_ptr()));
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
    match cmd.0 as usize {
        MENU_SETTINGS => taskbar::open_hub(),
        MENU_UPDATE => {
            taskbar::open_hub();
            crate::hub::check_updates();
        }
        MENU_EXIT => taskbar::quit(),
        _ => {}
    }
}
