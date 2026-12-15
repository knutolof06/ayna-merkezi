//! Bir Mac uygulamasının kendi Windows penceresi (deneysel): olağan çerçeveli, görev çubuğunda düğmesi
//! olan bir pencere. Mac yalnız o uygulamanın pencerelerini gösterir; yeni ekran açılmaz.
//!
//! Mac'te tek imleç ve tek etkin uygulama vardır: bu pencere kullanılırken Mac'te de o uygulama öndedir.
//! Uygulamanın menü çubuğu bu pencerede görünmez (kısayolları çalışır). Aynı anda bir uygulama açılır.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gst::{self, Player};
use crate::i18n::t;
use crate::{mac, macview, shortcut, taskbar, util};

pub const CLASS: PCWSTR = w!("iPhoneAyna.MacUygulama");
/// Mac bu sürede hiç yanıt vermezse ajan bu özelliği bilmiyordur (uygulama açılamazsa Mac kendisi söyler).
const ANSWER: Duration = Duration::from_secs(30);

struct App {
    hwnd: HWND,
    video: HWND,
    icon: HICON,
    /// Mac'in bildirdiği görüntü boyutu ve görüntünün penceredeki yeri.
    screen: Option<(u16, u16)>,
    rect: RECT,
    opened: Instant,
    /// Windows'ta yapılan son boyutlandırma: Mac'in yanıtı pencereyi yeniden boyutlandırmaz.
    resized: Option<Instant>,
    maximized: bool,
    buttons: u8,
    keys: Vec<u16>,
    fake_ctrl: bool,
    last_pos: (u16, u16),
}

thread_local! {
    static STATE: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Görüntü oranını koruyarak pencereye ortalar.
fn video_rect(w: i32, h: i32, screen: Option<(u16, u16)>) -> RECT {
    let Some((sw, sh)) = screen.filter(|s| s.0 > 0 && s.1 > 0) else {
        return RECT { left: 0, top: 0, right: w, bottom: h };
    };
    let aspect = sw as f32 / sh as f32;
    let (vw, vh) = if w as f32 / (h.max(1) as f32) > aspect {
        ((h as f32 * aspect).round() as i32, h)
    } else {
        (w, (w as f32 / aspect).round() as i32)
    };
    let (x, y) = ((w - vw) / 2, (h - vh) / 2);
    RECT { left: x, top: y, right: x + vw, bottom: y + vh }
}

/// Pencere noktası → görüntüde 0..65535 (görüntünün dışı kenara çekilir).
fn normalized(r: &RECT, x: i32, y: i32) -> (u16, u16) {
    let axis = |v: i32, a: i32, b: i32| {
        let span = (b - a - 1).max(1) as f32;
        (((v - a) as f32 / span).clamp(0.0, 1.0) * 65535.0).round() as u16
    };
    (axis(x, r.left, r.right), axis(y, r.top, r.bottom))
}

fn point(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as u16 as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32)
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

pub fn window() -> Option<HWND> {
    with(|a| a.hwnd)
}

pub fn is_window(hwnd: HWND) -> bool {
    with(|a| a.hwnd == hwnd).unwrap_or(false)
}

fn create() -> Option<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            hIcon: taskbar::app_icon(32),
            hIconSm: taskbar::app_icon(16),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!("Mac"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1200,
            800,
            HWND::default(),
            HMENU::default(),
            instance,
            None,
        )
        .ok()?;
        // Görüntü bu çocuk pencereye çizilir. Devre dışı: fare iletileri ana pencereye gelir.
        let video = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            macview::VIDEO_CLASS,
            w!(""),
            WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            hwnd,
            HMENU::default(),
            instance,
            None,
        );
        let Ok(video) = video else {
            let _ = DestroyWindow(hwnd);
            return None;
        };
        STATE.with(|c| {
            *c.borrow_mut() = Some(App {
                hwnd,
                video,
                icon: HICON::default(),
                screen: None,
                rect: RECT::default(),
                opened: Instant::now(),
                resized: None,
                maximized: false,
                buttons: 0,
                keys: Vec::new(),
                fake_ctrl: false,
                last_pos: (0, 0),
            });
        });
        Some(hwnd)
    }
}

/// Uygulamayı kendi penceresinde açar; Mac bağlı değilse önce bağlanılır (`auto::launch`).
pub fn open(path: &str) {
    if !macview::connected() {
        crate::auto::launch(path, true);
        return;
    }
    let Some(hwnd) = with(|a| a.hwnd).or_else(create) else { return };
    release_input();
    let app = macview::with_mac(|m| m.extra().apps()).and_then(|apps| apps.iter().find(|a| a.path == path).cloned());
    let file = path.trim_end_matches(".app").rsplit('/').next().unwrap_or("Mac").to_string();
    let name = app.as_ref().map_or(file, |a| a.name.clone());
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(util::wide(&format!("{name} (Mac)")).as_ptr()));
        let icon = app.and_then(|a| CreateIconFromResourceEx(&shortcut::ico(&a.icon)[22..], true, 0x0003_0000, 64, 64, LR_DEFAULTCOLOR).ok());
        let shown = icon.unwrap_or_else(|| taskbar::app_icon(32));
        for kind in [ICON_BIG, ICON_SMALL] {
            SendMessageW(hwnd, WM_SETICON, WPARAM(kind as usize), LPARAM(shown.0 as isize));
        }
        let old = with(|a| {
            a.screen = None;
            a.opened = Instant::now();
            a.resized = None;
            std::mem::replace(&mut a.icon, icon.unwrap_or_default())
        });
        if let Some(old) = old.filter(|i| !i.is_invalid()) {
            let _ = DestroyIcon(old);
        }
        macview::with_mac(|m| {
            m.open_app_window(path);
            m.pause_app_window(false);
        });
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, true);
    }
    sync();
}

/// Pencere kapandı: uygulama Mac'te açık kalır.
fn close() {
    release_input();
    macview::with_mac(|m| m.close_app_window());
    sync();
}

/// Mac penceresinin noktalarını bu pencerenin iç boyutuna çevirir ve uygular.
unsafe fn fit(hwnd: HWND, points: (u16, u16), first: bool) {
    if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return;
    }
    let s = util::scale(hwnd);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
    let work = info.rcWork;
    let mut frame = RECT::default();
    let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
    let _ = AdjustWindowRectExForDpi(&mut frame, style, false, WINDOW_EX_STYLE::default(), GetDpiForWindow(hwnd));
    let (fw, fh) = (util::width(&frame), util::height(&frame));
    let (pw, ph) = (points.0 as f32 * s, points.1 as f32 * s);
    let k = ((util::width(&work) - fw) as f32 / pw).min((util::height(&work) - fh) as f32 / ph).min(1.0);
    let (w, h) = ((pw * k) as i32 + fw, (ph * k) as i32 + fh);
    let mut now = RECT::default();
    let _ = GetWindowRect(hwnd, &mut now);
    let (mut x, mut y) = (now.left, now.top);
    if first {
        (x, y) = (work.left + (util::width(&work) - w) / 2, work.top + (util::height(&work) - h) / 2);
    }
    x = x.min(work.right - w).max(work.left);
    y = y.min(work.bottom - h).max(work.top);
    let _ = SetWindowPos(hwnd, HWND::default(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
}

/// Pencereyi bağlantının durumuna getirir; Mac penceresinin zamanlayıcısından ve Mac'ten ileti gelince.
pub fn sync() {
    let Some((hwnd, video, sized, opened)) = with(|a| (a.hwnd, a.video, a.screen, a.opened)) else { return };
    let Some((wanted, connected, screen, points, has_player)) =
        macview::with_mac(|m| (m.app_window().is_some(), m.connected(), m.app_window_size(), m.app_window_points(), m.has_app_player()))
    else {
        return;
    };
    unsafe {
        let visible = IsWindowVisible(hwnd).as_bool();
        if !wanted {
            if visible {
                release_input();
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = ShowWindow(video, SW_HIDE);
            }
            if has_player {
                macview::with_mac(|m| m.set_app_player(None));
            }
            with(|a| a.screen = None);
            return;
        }
        if connected && screen.is_none() && sized.is_none() && opened.elapsed() > ANSWER {
            close();
            macview::say(t("Mac'teki Ayna bu özelliği bilmiyor: Mac'te menüden \"Güncellemeleri denetle\".", "Ayna on the Mac does not support this yet: choose \"Check for updates\" in its menu."));
            return;
        }
        macview::with_mac(|m| m.pause_app_window(IsIconic(hwnd).as_bool()));
        if screen.is_some() && screen != sized {
            let ours = with(|a| {
                a.screen = screen;
                a.resized.is_some_and(|t| t.elapsed() < Duration::from_secs(2))
            });
            if let Some(points) = points.filter(|_| ours == Some(false)) {
                fit(hwnd, points, sized.is_none());
            }
            layout(hwnd);
        }
        if !connected || screen.is_none() {
            // Donmuş son kare yerine bekleme yazısı.
            if has_player {
                macview::with_mac(|m| m.set_app_player(None));
            }
            if IsWindowVisible(video).as_bool() {
                let _ = ShowWindow(video, SW_HIDE);
                let _ = InvalidateRect(hwnd, None, true);
            }
        } else if visible {
            let _ = ShowWindow(video, SW_SHOWNA);
            if !has_player && gst::available() {
                let player = Player::new(video, false);
                macview::with_mac(|m| m.set_app_player(player));
            }
            macview::disable_children(video);
        }
    }
}

unsafe fn layout(hwnd: HWND) {
    let mut c = RECT::default();
    let _ = GetClientRect(hwnd, &mut c);
    let Some((video, rect)) = with(|a| {
        a.rect = video_rect(util::width(&c), util::height(&c), a.screen);
        (a.video, a.rect)
    }) else {
        return;
    };
    let _ = MoveWindow(video, rect.left, rect.top, util::width(&rect), util::height(&rect), true);
}

/// Kullanıcı pencereyi boyutlandırdı: Mac'teki pencere de aynı boyu alsın.
unsafe fn resized(hwnd: HWND) {
    if IsIconic(hwnd).as_bool() || with(|a| a.screen.is_none()) != Some(false) {
        return;
    }
    let mut c = RECT::default();
    let _ = GetClientRect(hwnd, &mut c);
    let s = util::scale(hwnd);
    let points = |v: i32| (v as f32 / s).round().clamp(200.0, 8000.0) as u16;
    let size = (points(util::width(&c)), points(util::height(&c)));
    if macview::with_mac(|m| m.app_window_points()).flatten() == Some(size) {
        return;
    }
    with(|a| a.resized = Some(Instant::now()));
    macview::with_mac(|m| m.resize_app_window(size.0, size.1));
}

/// Odak giderken basılı tuş ve düğmeler Mac'te basılı kalmasın.
pub fn release_input() {
    let Some((keys, buttons, pos)) = with(|a| (std::mem::take(&mut a.keys), std::mem::take(&mut a.buttons), a.last_pos)) else { return };
    macview::with_mac(|m| {
        if !m.connected() {
            return;
        }
        for k in keys {
            m.send(mac::key(k, false));
        }
        for b in 0..3u8 {
            if buttons & (1 << b) != 0 {
                m.send(mac::mouse_button(b, false, pos.0, pos.1));
            }
        }
    });
}

unsafe fn mouse(hwnd: HWND, msg: u32, lp: LPARAM) {
    let pt = point(lp);
    let button = match msg {
        WM_LBUTTONDOWN | WM_LBUTTONUP => Some(0u8),
        WM_RBUTTONDOWN | WM_RBUTTONUP => Some(1),
        WM_MBUTTONDOWN | WM_MBUTTONUP => Some(2),
        _ => None,
    };
    let down = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN);
    let Some((pos, held, inside, known)) = with(|a| {
        a.last_pos = normalized(&a.rect, pt.0, pt.1);
        let known = button.is_some_and(|b| a.buttons & (1 << b) != 0);
        let inside = util::contains(&a.rect, pt.0, pt.1) && a.screen.is_some();
        if let Some(b) = button {
            if down && inside {
                a.buttons |= 1 << b;
            } else {
                a.buttons &= !(1 << b);
            }
        }
        (a.last_pos, a.buttons, inside, known)
    }) else {
        return;
    };
    if let Some(b) = button {
        // Siyah kenara basış ve dışarıda başlamış basışın bırakılışı iletilmez.
        if (down && !inside) || (!down && !known) {
            return;
        }
        if down {
            SetCapture(hwnd);
        } else if held == 0 {
            let _ = ReleaseCapture();
        }
        macview::with_mac(|m| {
            if m.connected() {
                m.set_target(Some(mac::TARGET_APP), None);
                m.send(mac::mouse_button(b, down, pos.0, pos.1));
            }
        });
    } else if inside || held != 0 {
        macview::with_mac(|m| {
            if m.connected() {
                m.set_target(Some(mac::TARGET_APP), None);
                m.send(mac::mouse_move(pos.0, pos.1));
            }
        });
    }
}

fn key(scan: u16, down: bool) {
    let code = with(|a| {
        if scan == 0x1D && a.fake_ctrl {
            if !down {
                a.fake_ctrl = false;
            }
            return None;
        }
        let code = mac::mac_keycode(scan)?;
        if down {
            if !a.keys.contains(&code) {
                a.keys.push(code);
            }
        } else {
            a.keys.retain(|&k| k != code);
        }
        Some(code)
    })
    .flatten();
    if let Some(code) = code {
        macview::with_mac(|m| {
            if m.connected() {
                m.send(mac::key(code, down));
            }
        });
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    if with(|a| !IsWindowVisible(a.video).as_bool()).unwrap_or(false) {
        let mut c = RECT::default();
        let _ = GetClientRect(hwnd, &mut c);
        let connected = macview::connected();
        let label = if connected { t("Mac uygulaması açılıyor…", "Opening the Mac app…") } else { t("Mac'e bağlanılıyor…", "Connecting to the Mac…") };
        let mut label: Vec<u16> = label.encode_utf16().collect();
        let font = CreateFontW(
            -(15.0 * util::scale(hwnd)) as i32,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            w!("Segoe UI"),
        );
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, util::rgb(220, 220, 220));
        DrawTextW(dc, &mut label, &mut c, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        SelectObject(dc, old);
        let _ = DeleteObject(font);
    }
    let _ = EndPaint(hwnd, &ps);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(done) = crate::control::filter(hwnd, msg, wp, lp) {
        return done;
    }
    // AltGr: Windows sağ Alt'tan önce sahte bir sol Ctrl gönderir; Mac'e Command gitmesin.
    if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && ((lp.0 >> 16) & 0x1FF) == 0x1D {
        let mut next = MSG::default();
        let altgr = PeekMessageW(&mut next, hwnd, WM_KEYDOWN, WM_SYSKEYDOWN, PM_NOREMOVE).as_bool()
            && ((next.lParam.0 >> 16) & 0x1FF) == 0x138
            && next.time == GetMessageTime() as u32;
        if altgr {
            with(|a| a.fake_ctrl = true);
            return LRESULT(0);
        }
    }
    match msg {
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_SIZE => {
            layout(hwnd);
            // Sürüklemenin sonu WM_EXITSIZEMOVE ile gelir; burada yalnız tam boy ve geri alma.
            let full = wp.0 as u32 == SIZE_MAXIMIZED;
            if full || wp.0 as u32 == SIZE_RESTORED {
                let was = with(|a| std::mem::replace(&mut a.maximized, full)) == Some(true);
                if full || was {
                    resized(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            resized(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            close();
            LRESULT(0)
        }
        WM_SETFOCUS => {
            macview::with_mac(|m| {
                m.set_target(None, Some(mac::TARGET_APP));
                m.prepare_paste();
            });
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            release_input();
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if with(|a| a.buttons != 0).unwrap_or(false) {
                release_input();
            }
            LRESULT(0)
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u16 == HTCLIENT as u16 => {
            let c = macview::mac_cursor();
            if c.is_invalid() {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            SetCursor(c);
            LRESULT(1)
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP => {
            mouse(hwnd, msg, lp);
            LRESULT(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            // Bir tekerlek çentiği (120) ≈ 3 satır.
            let px = (delta * 36 / 120).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            macview::with_mac(|m| {
                if m.connected() {
                    m.set_target(Some(mac::TARGET_APP), None);
                    m.send(if msg == WM_MOUSEWHEEL { mac::scroll(0, px) } else { mac::scroll(px, 0) });
                }
            });
            LRESULT(0)
        }
        // Alt+F4 bu pencereyi kapatır.
        WM_SYSKEYDOWN if wp.0 == 0x73 => DefWindowProcW(hwnd, msg, wp, lp),
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            key(((lp.0 >> 16) & 0xFF) as u16 | if (lp.0 >> 24) & 1 == 1 { 0xE000 } else { 0 }, down);
            LRESULT(0)
        }
        // Tuşlar Mac'e gidince bip sesi ve Alt menüsü olmasın.
        WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR => LRESULT(0),
        WM_SYSCOMMAND if (wp.0 & 0xFFF0) == SC_KEYMENU as usize => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_keeps_aspect_and_centres() {
        // Geniş pencerede yanlardan boşluk kalır.
        let r = video_rect(1000, 500, Some((500, 1000)));
        assert_eq!((r.left, r.top, r.right, r.bottom), (375, 0, 625, 500));
        // Dar pencerede üstten ve alttan.
        let r = video_rect(250, 1000, Some((500, 500)));
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 375, 250, 625));
        // Boyut bilinmiyorsa tüm pencere.
        let r = video_rect(300, 400, None);
        assert_eq!((r.right, r.bottom), (300, 400));
    }

    #[test]
    fn points_map_to_the_video_and_clamp() {
        let r = RECT { left: 100, top: 0, right: 301, bottom: 201 };
        assert_eq!(normalized(&r, 100, 0), (0, 0));
        assert_eq!(normalized(&r, 300, 200), (65535, 65535));
        assert_eq!(normalized(&r, 200, 100), (32768, 32768));
        // Görüntünün dışı kenara çekilir.
        assert_eq!(normalized(&r, 0, 500), (0, 65535));
    }
}
