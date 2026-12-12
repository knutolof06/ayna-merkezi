//! Özellikler penceresi: açılıp kapatılabilen özellikler, Mac görüntü ayarları, Mac'in durumu, araçlar ve
//! güç düğmeleri. Ayarlar penceresindeki "Özellikler" düğmesinden açılır.

use std::cell::RefCell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::actions::{self, Action};
use crate::features::{Feature, ALL};
use crate::hub::{self, card_bg, card_bg_alpha, close_glyph, hit, palette, point, separator, switch, text, Fonts, Palette};
use crate::i18n::{t, tf};
use crate::macextra::Status;
use crate::taskbar::{self, fill, Canvas};
use crate::util::{self, height, width};
use crate::{auto, control, mac, macscreens, macview};

const CLASS: PCWSTR = w!("iPhoneAyna.Ozellikler");
const W: f32 = 1120.0;
const PAD: f32 = 16.0;
const TITLE_H: f32 = 56.0;
const ROW: f32 = 46.0;
/// Özellikler iki sütun.
const COLUMN: f32 = 360.0;
const ROWS: usize = ALL.len().div_ceil(2);
const GAP: f32 = 12.0;
const LIST_H: f32 = ROWS as f32 * ROW + 8.0;
const STATE_H: f32 = 108.0;
const PICTURE_H: f32 = 4.0 * ROW + 8.0;
const BODY_H: f32 = LIST_H + GAP + STATE_H;

const TOOLS: [Action; 16] = [
    Action::Full,
    Action::Mini,
    Action::Shot,
    Action::Record,
    Action::Replay,
    Action::Ocr,
    Action::Launcher,
    Action::History,
    Action::Game,
    Action::Wake,
    Action::Sleep,
    Action::SleepAfter,
    Action::Lock,
    Action::Window,
    Action::Restart,
    Action::ShutDown,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ctl {
    Close,
    Switch(Feature),
    Screens,
    Quality,
    SleepTime,
    /// Mac'e geçiş tuşu.
    Key,
    Do(Action),
}

struct View {
    hwnd: HWND,
    scale: f32,
    fonts: Fonts,
    hover: Option<Ctl>,
    pressed: Option<Ctl>,
    tracking: bool,
    /// Yeni geçiş tuşu bekleniyor.
    waiting: bool,
}

thread_local! {
    static STATE: RefCell<Option<View>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut View) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

fn total_height() -> f32 {
    TITLE_H + BODY_H + PAD
}

/// Kartlar (96 DPI): özellikler, görüntü, durum, araçlar.
fn cards() -> [[f32; 4]; 4] {
    let (x0, x1) = (PAD, PAD + 2.0 * COLUMN);
    let (r0, r1) = (x1 + GAP, W - PAD);
    let (top, bottom) = (TITLE_H, TITLE_H + BODY_H);
    [
        [x0, top, x1, top + LIST_H],
        [r0, top, r1, top + PICTURE_H],
        [x0, bottom - STATE_H, x1, bottom],
        [r0, top + PICTURE_H + GAP, r1, bottom],
    ]
}

/// Özelliğin satırı (96 DPI): sol üst köşesi.
fn row(i: usize) -> (f32, f32) {
    (PAD + (i / ROWS) as f32 * COLUMN, TITLE_H + 4.0 + (i % ROWS) as f32 * ROW)
}

/// Denetimler (96 DPI).
fn controls() -> Vec<(Ctl, [f32; 4])> {
    let [_, picture, _, tools] = cards();
    let mut out = vec![(Ctl::Close, [W - 44.0, 14.0, W - 16.0, 42.0])];
    for (i, f) in ALL.iter().enumerate() {
        let (x, y) = row(i);
        out.push((Ctl::Switch(*f), [x + COLUMN - 62.0, y + 9.0, x + COLUMN - 16.0, y + 37.0]));
    }
    for (i, ctl) in [Ctl::Screens, Ctl::Quality, Ctl::SleepTime, Ctl::Key].into_iter().enumerate() {
        let y = picture[1] + 4.0 + i as f32 * ROW;
        out.push((ctl, [picture[2] - 166.0, y + 9.0, picture[2] - 12.0, y + 37.0]));
    }
    let step = (tools[3] - tools[1] - 22.0 + 7.0) / (TOOLS.len() / 2) as f32;
    let half = (tools[2] - tools[0] - 24.0 - 8.0) / 2.0;
    for (i, a) in TOOLS.iter().enumerate() {
        let x = tools[0] + 12.0 + (i % 2) as f32 * (half + 8.0);
        let y = tools[1] + 11.0 + (i / 2) as f32 * step;
        out.push((Ctl::Do(*a), [x, y, x + half, y + step - 7.0]));
    }
    out
}

fn scaled(b: &[f32; 4], s: f32) -> [f32; 4] {
    [b[0] * s, b[1] * s, b[2] * s, b[3] * s]
}

/// Başka bir özellik açık değilse işe yaramayan anahtarlar soluk görünür.
fn usable(f: Feature) -> bool {
    match f {
        Feature::MuteMac => Feature::Audio.on(),
        Feature::ClipFiles => Feature::Clipboard.on(),
        _ => true,
    }
}

pub fn show() {
    unsafe {
        let Some(hwnd) = with(|v| v.hwnd).or_else(|| create()) else { return };
        if !IsWindowVisible(hwnd).as_bool() {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY), &mut info);
            let work = info.rcWork;
            let _ = SetWindowPos(hwnd, HWND::default(), work.left + 40, work.top + 40, 100, 100, SWP_NOZORDER | SWP_NOACTIVATE);
            let s = util::scale(hwnd);
            rescale(s);
            let (w, h) = ((W * s).round() as i32, (total_height() * s).round() as i32);
            let x = (work.left + (width(&work) - w) / 2).max(work.left);
            let y = (work.top + (height(&work) - h) / 2).max(work.top);
            let _ = SetWindowPos(hwnd, HWND::default(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let dark = BOOL::from(!util::light_apps());
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        SetTimer(hwnd, 1, 1000, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        hub::invalidate(hwnd);
    }
}

fn rescale(s: f32) {
    with(|v| {
        if (v.scale - s).abs() > 0.01 {
            v.fonts.delete();
            v.fonts = Fonts::new(s);
            v.scale = s;
        }
    });
}

unsafe fn create() -> Option<HWND> {
    let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(proc),
        hInstance: instance,
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        hIcon: taskbar::app_icon(32),
        hIconSm: taskbar::app_icon(16),
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        CLASS,
        w!("Ayna Merkezi"),
        WS_POPUP | WS_SYSMENU,
        0,
        0,
        100,
        100,
        HWND::default(),
        HMENU::default(),
        instance,
        None,
    )
    .ok()?;
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
    let scale = util::scale(hwnd);
    STATE.with(|c| *c.borrow_mut() = Some(View { hwnd, scale, fonts: Fonts::new(scale), hover: None, pressed: None, tracking: false, waiting: false }));
    Some(hwnd)
}

/// Geçiş tuşu ataması başlar ya da biter.
fn wait_key(hwnd: HWND, on: bool) {
    if !on {
        control::pause(false);
    }
    if with(|v| std::mem::replace(&mut v.waiting, on)) == Some(!on) {
        control::pause(on);
        hub::invalidate(hwnd);
    }
}

unsafe fn close(hwnd: HWND) {
    wait_key(hwnd, false);
    let _ = KillTimer(hwnd, 1);
    let _ = ShowWindow(hwnd, SW_HIDE);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            let (x, y) = point(lp);
            let mut pt = POINT { x, y };
            let _ = ScreenToClient(hwnd, &mut pt);
            // Başlık şeridi pencereyi taşır.
            let title = (pt.y as f32) < TITLE_H * util::scale(hwnd) && with(|v| v.control_at((pt.x, pt.y))).flatten().is_none();
            return if r.0 as u32 == HTCLIENT && title { LRESULT(HTCAPTION as isize) } else { r };
        }
        WM_PAINT => {
            with(|v| v.paint());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER => hub::invalidate(hwnd),
        WM_MOUSEMOVE => {
            let changed = with(|v| {
                if !v.tracking {
                    v.tracking = true;
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut t);
                }
                let over = v.control_at(point(lp));
                std::mem::replace(&mut v.hover, over) != over
            });
            if changed == Some(true) {
                hub::invalidate(hwnd);
            }
        }
        hub::WM_MOUSELEAVE => {
            with(|v| {
                v.tracking = false;
                v.hover = None;
                v.pressed = None;
            });
            hub::invalidate(hwnd);
        }
        WM_LBUTTONDOWN => {
            with(|v| v.pressed = v.control_at(point(lp)));
            hub::invalidate(hwnd);
        }
        WM_LBUTTONUP => {
            let clicked = with(|v| {
                let pressed = v.pressed.take();
                pressed.filter(|_| pressed == v.control_at(point(lp)))
            })
            .flatten();
            let waiting = with(|v| v.waiting).unwrap_or(false);
            wait_key(hwnd, false);
            // Durum ödünç alınmadan: eylemler başka pencere açar, soru kutusu gösterir.
            match clicked {
                Some(Ctl::Close) => close(hwnd),
                Some(Ctl::Switch(f)) => macview::set_feature(f, !f.on()),
                Some(Ctl::Screens) => macscreens::cycle_mode(),
                Some(Ctl::Quality) => {
                    macview::with_mac(|m| m.cycle_quality());
                }
                Some(Ctl::SleepTime) => auto::cycle_sleep_time(),
                Some(Ctl::Key) if !waiting => wait_key(hwnd, true),
                Some(Ctl::Key) => {}
                Some(Ctl::Do(a)) => actions::run(a),
                None => {}
            }
            hub::invalidate(hwnd);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP if with(|v| v.waiting).unwrap_or(false) => {
            let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
            let vk = control::resolve(wp.0 as u32, lp);
            if vk == 0x1B {
                // Bırakılınca: aynı Esc pencereyi kapatmasın.
                if !down {
                    wait_key(hwnd, false);
                }
            } else if down && !control::assignable(vk) && (lp.0 >> 30) & 1 == 0 && !matches!(vk, 0xA0..=0xA5 | 0x5B | 0x5C) {
                macview::say(t("Bu tuş yazarken gerekiyor. F1–F12, Sağ Ctrl, Sağ Shift, Caps Lock, Pause ya da Insert seçin.", "That key is needed for typing. Choose F1–F12, Right Ctrl, Right Shift, Caps Lock, Pause or Insert."));
            } else if !down && control::set_key(vk) {
                // Bırakılışta atanır: aynı basış Mac'e geçirmesin.
                wait_key(hwnd, false);
            }
        }
        WM_KILLFOCUS => wait_key(hwnd, false),
        WM_KEYDOWN if wp.0 == 0x1B => close(hwnd),
        WM_CLOSE => close(hwnd),
        WM_DPICHANGED => {
            let s = (wp.0 & 0xFFFF) as f32 / 96.0;
            rescale(s);
            let r = &*(lp.0 as *const RECT);
            let (w, h) = ((W * s).round() as i32, (total_height() * s).round() as i32);
            let _ = SetWindowPos(hwnd, HWND::default(), r.left, r.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            hub::invalidate(hwnd);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

/// Durum kartının çubukları: ad, değer, doluluk.
fn bars(st: &Status) -> [(&'static str, String, f32); 3] {
    let used = st.total_gb.saturating_sub(st.free_gb);
    [
        (t("İşlemci", "CPU"), tf("%{}", "{}%", &[&st.cpu]), st.cpu as f32 / 100.0),
        (t("Bellek", "Memory"), tf("%{}", "{}%", &[&st.memory]), st.memory as f32 / 100.0),
        (t("Disk", "Disk"), tf("{} GB boş", "{} GB free", &[&st.free_gb]), used as f32 / st.total_gb.max(1) as f32),
    ]
}

fn uptime(hours: u16) -> String {
    if hours >= 48 {
        tf("{} gündür açık", "up {} days", &[&(hours / 24)])
    } else {
        tf("{} saattir açık", "up {} hours", &[&hours])
    }
}

fn thermal(v: u8) -> &'static str {
    match v {
        0 => t("ısı normal", "temperature normal"),
        1 => t("ılık", "warm"),
        2 => t("sıcak", "hot"),
        _ => t("çok sıcak", "very hot"),
    }
}

fn bar(c: &mut Canvas, b: [f32; 4], part: f32, p: &Palette) {
    let r = (b[3] - b[1]) / 2.0;
    card_bg(c, b, p.field, r);
    let w = ((b[2] - b[0]) * part.clamp(0.0, 1.0)).max(2.0 * r);
    card_bg(c, [b[0], b[1], b[0] + w, b[3]], if part > 0.9 { p.danger } else { p.accent }, r);
}

impl View {
    fn control_at(&self, (x, y): (i32, i32)) -> Option<Ctl> {
        controls().into_iter().find(|(_, b)| hit(&scaled(b, self.scale), x, y)).map(|(c, _)| c)
    }

    unsafe fn paint(&mut self) {
        let mut rc = RECT::default();
        let _ = GetClientRect(self.hwnd, &mut rc);
        let (w, h) = (width(&rc), height(&rc));
        if w <= 0 || h <= 0 {
            return;
        }
        let s = self.scale;
        let p = palette(util::light_apps());
        let connected = macview::connected();
        let recording = macview::recording();
        let status = macview::with_mac(|m| m.extra().status()).flatten();
        let all = controls();
        let cards = cards().map(|b| scaled(&b, s));
        let [_, picture, state, _] = cards;

        let mut c = Canvas::new(w as usize, h as usize);
        c.fill_background(p.bg, 1.0);
        for b in cards {
            card_bg(&mut c, b, p.card, 14.0 * s);
        }
        for i in (0..ALL.len()).filter(|i| i % ROWS != 0) {
            let (x, y) = row(i);
            separator(&mut c, (x + 16.0) * s, (x + COLUMN - 16.0) * s, y * s, p.separator, s);
        }
        for i in 1..4 {
            separator(&mut c, picture[0] + 16.0 * s, picture[2], picture[1] + (4.0 + i as f32 * ROW) * s, p.separator, s);
        }
        for (ctl, b) in &all {
            let b = scaled(b, s);
            let shade = if self.pressed == Some(*ctl) {
                0.7
            } else if self.hover == Some(*ctl) {
                0.85
            } else {
                1.0
            };
            match ctl {
                Ctl::Close => {
                    if self.hover == Some(Ctl::Close) {
                        let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
                        c.draw_in(b, p.field, 1.0, |x, y| fill(((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - 14.0 * s));
                    }
                    close_glyph(&mut c, b, p.secondary, s);
                }
                Ctl::Switch(f) => switch(&mut c, b, f.on() && usable(*f), p.accent, p.switch_off, s),
                Ctl::Key if self.waiting => card_bg_alpha(&mut c, b, p.accent, 8.0 * s, shade),
                Ctl::Do(Action::Game) if auto::game() => card_bg_alpha(&mut c, b, p.accent, 8.0 * s, shade),
                Ctl::Do(Action::SleepAfter) if auto::sleep_after_on() => card_bg_alpha(&mut c, b, p.accent, 8.0 * s, shade),
                Ctl::Do(Action::Record) if recording => card_bg_alpha(&mut c, b, p.danger, 8.0 * s, shade),
                _ => card_bg_alpha(&mut c, b, p.field, 8.0 * s, shade),
            }
        }
        let bar_rows = status.as_ref().map(bars);
        // Üç çubuk yan yana.
        let cell = |i: usize| {
            let w = (state[2] - state[0] - 64.0 * s) / 3.0;
            let x = state[0] + 16.0 * s + i as f32 * (w + 16.0 * s);
            (x, x + w)
        };
        if let Some(rows) = &bar_rows {
            for (i, (_, _, part)) in rows.iter().enumerate() {
                let y = state[1] + 40.0 * s;
                let (x0, x1) = cell(i);
                bar(&mut c, [x0, y, x1, y + 5.0 * s], *part, &p);
            }
        }

        let f = &self.fonts;
        hub::blit(self.hwnd, w, h, &c, |mem| {
            text(mem, f.title, p.text, t("Özellikler", "Features"), [20.0 * s, 16.0 * s, 400.0 * s, 42.0 * s], DT_LEFT);
            for (i, feature) in ALL.iter().enumerate() {
                let (x, y) = row(i);
                let (x0, x1, y) = ((x + 16.0) * s, (x + COLUMN - 70.0) * s, y * s);
                let color = if usable(*feature) { p.text } else { p.secondary };
                text(mem, f.body, color, feature.title(), [x0, y + 4.0 * s, x1, y + 25.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                text(mem, f.small, p.secondary, feature.detail(), [x0, y + 24.0 * s, x1, y + 42.0 * s], DT_LEFT | DT_END_ELLIPSIS);
            }
            let labels = [t("Ekranlar", "Screens"), t("Görüntü kalitesi", "Picture quality"), t("Mac'i her gece uyut", "Sleep the Mac nightly"), t("Mac'e geçiş tuşu", "Key for the Mac")];
            for (i, label) in labels.iter().enumerate() {
                let y = picture[1] + (4.0 + i as f32 * ROW) * s;
                text(mem, f.body, p.text, label, [picture[0] + 16.0 * s, y, picture[2] - 170.0 * s, y + ROW * s], DT_LEFT);
            }
            for (ctl, b) in &all {
                let b = scaled(b, s);
                match ctl {
                    Ctl::Screens => text(mem, f.body, p.text, macscreens::mode_label(macscreens::mode()), b, DT_CENTER),
                    Ctl::Quality => text(mem, f.body, p.text, mac::quality_label(mac::quality()), b, DT_CENTER),
                    Ctl::SleepTime => text(mem, f.body, p.text, &auto::sleep_label(), b, DT_CENTER),
                    Ctl::Key if self.waiting => text(mem, f.body, [1.0; 3], t("Bir tuşa basın…", "Press a key…"), b, DT_CENTER),
                    Ctl::Key => text(mem, f.body, p.text, &control::key_name(control::key()), b, DT_CENTER),
                    Ctl::Do(a) => {
                        let color = match a {
                            Action::Game if auto::game() => [1.0; 3],
                            Action::SleepAfter if auto::sleep_after_on() => [1.0; 3],
                            Action::Record if recording => [1.0; 3],
                            _ if a.needs_mac() && !connected => p.secondary,
                            Action::ShutDown | Action::Restart => p.danger,
                            _ => p.text,
                        };
                        text(mem, f.body, color, a.title(), b, DT_CENTER | DT_END_ELLIPSIS);
                    }
                    _ => {}
                }
            }
            match (&bar_rows, &status) {
                (Some(rows), Some(st)) => {
                    for (i, (name, value, _)) in rows.iter().enumerate() {
                        let (x0, x1) = cell(i);
                        let b = [x0, state[1] + 14.0 * s, x1, state[1] + 36.0 * s];
                        text(mem, f.small, p.text, name, b, DT_LEFT);
                        text(mem, f.small, p.secondary, value, b, DT_RIGHT);
                    }
                    let line = format!("{} · {}", uptime(st.uptime_hours), thermal(st.thermal));
                    let y = state[1] + 64.0 * s;
                    text(mem, f.small, p.secondary, &line, [state[0] + 16.0 * s, y, state[2] - 16.0 * s, y + 22.0 * s], DT_LEFT | DT_END_ELLIPSIS);
                }
                _ => {
                    let note = if connected {
                        t("Mac'in durumu bekleniyor…", "Waiting for the Mac's status…")
                    } else {
                        t("Mac bağlı değil", "The Mac is not connected")
                    };
                    text(mem, f.body, p.secondary, note, state, DT_CENTER);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_do_not_overlap_and_fit() {
        let all = controls();
        for (i, (a, b)) in all.iter().enumerate() {
            assert!(b[0] >= 0.0 && b[2] <= W && b[3] <= total_height(), "{a:?}");
            for (c, d) in &all[i + 1..] {
                assert!(b[2] <= d[0] || d[2] <= b[0] || b[3] <= d[1] || d[3] <= b[1], "{a:?} {c:?}");
            }
        }
        // %150 ölçekli 1080p ekrana sığar.
        assert!(total_height() * 1.5 <= 1040.0);
    }
}
