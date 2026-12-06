//! Başlatıcı (Ctrl+Alt+L): Windows'tan Mac uygulaması, komut ya da web adresi açar. Uygulama adları
//! ve simgeleri Mac'ten gelir; Türkçe harf farkı gözetilmeden aranır.

use std::cell::RefCell;
use std::sync::Arc;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::actions::{self, Action};
use crate::hub::{self, card_bg, palette, point, text, Fonts};
use crate::i18n::{t, tf};
use crate::macextra::{App, ICON};
use crate::macview;
use crate::taskbar::Canvas;
use crate::util::{self, height, width};

const CLASS: PCWSTR = w!("iPhoneAyna.Baslatici");
const W: f32 = 560.0;
const FIELD: f32 = 58.0;
const ROW: f32 = 44.0;
const ROWS: usize = 8;
const FOOT: f32 = 30.0;
const ICON_SIZE: f32 = 28.0;

const COMMANDS: [Action; 11] = [
    Action::Window,
    Action::Full,
    Action::Mini,
    Action::Shot,
    Action::Record,
    Action::Features,
    Action::Wake,
    Action::Sleep,
    Action::Lock,
    Action::Restart,
    Action::ShutDown,
];

#[derive(Clone)]
enum Item {
    App(App),
    Do(Action),
    /// Mac'te açılacak web adresi ve görünen ad.
    Web(String, String),
}

struct Launcher {
    hwnd: HWND,
    scale: f32,
    fonts: Fonts,
    query: String,
    apps: Arc<Vec<App>>,
    items: Vec<Item>,
    selected: usize,
}

thread_local! {
    static STATE: RefCell<Option<Launcher>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Launcher) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

/// Küçük harf, Türkçe harfler ASCII karşılığıyla ("Müzik" = "muzik", "İ" = "i").
fn fold(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            'ı' | 'İ' | 'I' => Some('i'),
            'ş' | 'Ş' => Some('s'),
            'ğ' | 'Ğ' => Some('g'),
            'ü' | 'Ü' => Some('u'),
            'ö' | 'Ö' => Some('o'),
            'ç' | 'Ç' => Some('c'),
            // macOS adları ayrışık harfle verebilir (u + ¨).
            '\u{0300}'..='\u{036F}' => None,
            c => c.to_lowercase().next(),
        })
        .collect()
}

/// Eşleşme puanı (büyük iyi); eşleşmiyorsa yok.
fn score(name: &str, query: &str) -> Option<u32> {
    if query.is_empty() {
        return Some(1);
    }
    let name = fold(name);
    if name.starts_with(query) {
        return Some(400 - (name.chars().count() as u32).min(100));
    }
    if name.split([' ', '-', '\'']).any(|w| w.starts_with(query)) {
        return Some(250);
    }
    if name.contains(query) {
        return Some(150);
    }
    // Harfler sırayla geçiyor mu ("vsc" → Visual Studio Code).
    let mut rest = name.chars();
    (query.chars().count() >= 2 && query.chars().all(|q| rest.any(|c| c == q))).then_some(50)
}

/// Adres çubuğundaki gibi: adresse olduğu gibi, değilse web araması.
fn web(query: &str) -> Option<Item> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let lower = q.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(Item::Web(q.into(), tf("Mac'te aç: {}", "Open on the Mac: {}", &[&q])));
    }
    let host = q.split('/').next().unwrap_or("");
    let tld = host.rsplit('.').next().unwrap_or("");
    let domain = !q.contains(' ') && host.contains('.') && !host.starts_with('.') && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic());
    if domain {
        return Some(Item::Web(format!("https://{q}"), tf("Mac'te aç: {}", "Open on the Mac: {}", &[&q])));
    }
    let encoded: String = q.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    Some(Item::Web(format!("https://www.google.com/search?q={encoded}"), tf("Mac'te ara: {}", "Search on the Mac: {}", &[&q])))
}

fn search(query: &str, apps: &[App], connected: bool) -> Vec<Item> {
    let q = fold(query.trim());
    let mut found: Vec<(u32, Item)> = Vec::new();
    if connected {
        found.extend(apps.iter().filter_map(|a| Some((score(&a.name, &q)? + 5, Item::App(a.clone())))));
    }
    if !q.is_empty() || apps.is_empty() || !connected {
        found.extend(COMMANDS.iter().filter(|a| connected || !a.needs_mac()).filter_map(|a| Some((score(a.title(), &q)?, Item::Do(*a)))));
    }
    // Kararlı sıralama: eşit puanda alfabetik sıra korunur.
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut items: Vec<Item> = found.into_iter().map(|f| f.1).collect();
    if let Some(w) = web(query).filter(|_| connected) {
        // Adres yazıldıysa en üstte, arama en altta.
        let address = matches!(&w, Item::Web(u, _) if !u.contains("/search?q="));
        items.insert(if address { 0 } else { items.len().min(ROWS - 1) }, w);
    }
    items
}

impl Launcher {
    fn refresh(&mut self) {
        self.items = search(&self.query, &self.apps, macview::connected());
        self.selected = 0;
        hub::invalidate(self.hwnd);
    }

    /// Görünen ilk satır (seçim hep görünür).
    fn first(&self) -> usize {
        self.selected.saturating_sub(ROWS - 1)
    }

    fn row_at(&self, y: i32) -> Option<usize> {
        let i = ((y as f32 / self.scale - FIELD) / ROW).floor();
        let i = (i >= 0.0 && i < ROWS as f32).then_some(i as usize + self.first())?;
        (i < self.items.len()).then_some(i)
    }
}

/// Mac'in uygulama listesi geldi.
pub fn apps_changed() {
    let apps = macview::with_mac(|m| m.extra().apps());
    with(|l| {
        if let Some(apps) = apps {
            // Yazarken gelirse seçim yerinde kalsın.
            let selected = l.selected;
            l.apps = apps;
            l.refresh();
            l.selected = selected.min(l.items.len().saturating_sub(1));
        }
    });
}

pub fn toggle() {
    unsafe {
        if let Some(h) = with(|l| l.hwnd).filter(|h| IsWindowVisible(*h).as_bool()) {
            let _ = ShowWindow(h, SW_HIDE);
            return;
        }
        let Some(hwnd) = with(|l| l.hwnd).or_else(|| create()) else { return };
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY), &mut info);
        let work = info.rcWork;
        // Önce o monitöre taşınır ki ölçek doğru okunsun.
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, work.left + 40, work.top + 40, 100, 100, SWP_NOACTIVATE);
        let s = util::scale(hwnd);
        let apps = macview::with_mac(|m| {
            // Her açılışta tazelenir (yeni kurulan uygulamalar); eldeki liste hemen gösterilir.
            m.request_apps();
            m.extra().apps()
        });
        with(|l| {
            if (l.scale - s).abs() > 0.01 {
                l.fonts.delete();
                l.fonts = Fonts::new(s);
                l.scale = s;
            }
            l.query.clear();
            l.apps = apps.unwrap_or_default();
            l.refresh();
        });
        let (w, h) = ((W * s) as i32, ((FIELD + ROWS as f32 * ROW + FOOT) * s) as i32);
        let x = work.left + (width(&work) - w) / 2;
        let y = work.top + ((height(&work) - h) / 3).max(0);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

unsafe fn create() -> Option<HWND> {
    let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(proc),
        hInstance: instance,
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    let style = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    let hwnd =
        CreateWindowExW(style, CLASS, w!("Ayna Merkezi"), WS_POPUP, 0, 0, 100, 100, HWND::default(), HMENU::default(), instance, None).ok()?;
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
    let scale = util::scale(hwnd);
    let l = Launcher { hwnd, scale, fonts: Fonts::new(scale), query: String::new(), apps: Default::default(), items: Vec::new(), selected: 0 };
    STATE.with(|c| *c.borrow_mut() = Some(l));
    Some(hwnd)
}

/// Seçilen öğe çalıştırılır; durum ödünç alınmadan (komut soru kutusu açabilir).
unsafe fn choose(hwnd: HWND, index: Option<usize>) {
    let Some(item) = with(|l| l.items.get(index.unwrap_or(l.selected)).cloned()).flatten() else { return };
    let _ = ShowWindow(hwnd, SW_HIDE);
    match item {
        Item::Do(a) => actions::run(a),
        Item::App(a) => {
            macview::with_mac(|m| m.open_on_mac(&a.path, false));
            macview::bring();
        }
        Item::Web(url, _) => {
            macview::with_mac(|m| m.open_on_mac(&url, true));
            macview::bring();
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            with(|l| l.paint());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        WM_CHAR => {
            with(|l| {
                match wp.0 as u32 {
                    0x08 => {
                        l.query.pop();
                    }
                    // Ctrl+Geri: hepsi silinir.
                    0x7F => l.query.clear(),
                    c if c >= 0x20 => {
                        if let Some(c) = char::from_u32(c).filter(|_| l.query.chars().count() < 200) {
                            l.query.push(c);
                        }
                    }
                    _ => return,
                }
                l.refresh();
            });
        }
        WM_KEYDOWN => match wp.0 {
            0x1B => {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            0x0D => choose(hwnd, None),
            0x26 | 0x28 => {
                with(|l| {
                    let last = l.items.len().saturating_sub(1);
                    l.selected = if wp.0 == 0x26 { l.selected.saturating_sub(1) } else { (l.selected + 1).min(last) };
                    hub::invalidate(l.hwnd);
                });
            }
            _ => {}
        },
        WM_MOUSEWHEEL => {
            let up = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 > 0;
            with(|l| {
                let last = l.items.len().saturating_sub(1);
                l.selected = if up { l.selected.saturating_sub(3) } else { (l.selected + 3).min(last) };
                hub::invalidate(l.hwnd);
            });
        }
        WM_LBUTTONUP => {
            if let Some(i) = with(|l| l.row_at(point(lp).1)).flatten() {
                choose(hwnd, Some(i));
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

/// Simgeyi `size` piksele küçültüp `bg` üstüne karıştırır (0x00RRGGBB).
fn icon_pixels(icon: &[u8], size: usize, bg: [f32; 3]) -> Vec<u32> {
    let mut out = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            // Hedef pikselin kapladığı alandan dört örnek.
            let mut sum = [0f32; 4];
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let sx = (((x as f32 + dx) * ICON as f32 / size as f32) as usize).min(ICON - 1);
                let sy = (((y as f32 + dy) * ICON as f32 / size as f32) as usize).min(ICON - 1);
                for (c, v) in sum.iter_mut().enumerate() {
                    *v += icon[(sy * ICON + sx) * 4 + c] as f32 / 4.0;
                }
            }
            let keep = 1.0 - sum[3] / 255.0;
            let mix = |c: usize, back: f32| ((sum[c] + back * 255.0 * keep).round() as u32).min(255);
            out.push(mix(0, bg[2]) | mix(1, bg[1]) << 8 | mix(2, bg[0]) << 16);
        }
    }
    out
}

impl Launcher {
    unsafe fn paint(&mut self) {
        let mut rc = RECT::default();
        let _ = GetClientRect(self.hwnd, &mut rc);
        let (w, h) = (width(&rc), height(&rc));
        if w <= 0 || h <= 0 {
            return;
        }
        let s = self.scale;
        let p = palette(util::light_apps());
        let wf = w as f32;
        let mut c = Canvas::new(w as usize, h as usize);
        c.fill_background(p.card, 1.0);
        hub::separator(&mut c, 0.0, wf, FIELD * s, p.separator, s);
        let first = self.first();
        let rows: Vec<(usize, [f32; 4])> = (first..self.items.len().min(first + ROWS))
            .map(|i| {
                let y = (FIELD + (i - first) as f32 * ROW) * s;
                (i, [8.0 * s, y + 3.0 * s, wf - 8.0 * s, y + (ROW - 1.0) * s])
            })
            .collect();
        for (i, b) in &rows {
            if *i == self.selected {
                card_bg(&mut c, *b, p.accent, 8.0 * s);
            }
        }
        let f = &self.fonts;
        hub::blit(self.hwnd, w, h, &c, |mem| {
            let field = [20.0 * s, 0.0, wf - 20.0 * s, FIELD * s];
            if self.query.is_empty() {
                text(mem, f.title, p.secondary, t("Mac'te uygulama, komut ya da adres…", "Mac app, command or address…"), field, DT_LEFT);
            } else {
                text(mem, f.title, p.text, &format!("{}|", self.query), field, DT_LEFT | DT_END_ELLIPSIS);
            }
            for (i, b) in &rows {
                let on = *i == self.selected;
                let (color, dim) = if on { ([1.0; 3], [0.9; 3]) } else { (p.text, p.secondary) };
                let (name, hint) = match &self.items[*i] {
                    Item::App(a) => (a.name.as_str(), ""),
                    Item::Do(a) => (a.title(), a.shortcut()),
                    Item::Web(_, label) => (label.as_str(), ""),
                };
                let size = (ICON_SIZE * s) as usize;
                let (ix, iy) = ((b[0] + 10.0 * s) as i32, ((b[1] + b[3]) / 2.0) as i32 - size as i32 / 2);
                if let Item::App(a) = &self.items[*i] {
                    let pixels = icon_pixels(&a.icon, size, if on { p.accent } else { p.card });
                    let info = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: size as i32,
                            biHeight: -(size as i32),
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    SetDIBitsToDevice(mem, ix, iy, size as u32, size as u32, 0, 0, 0, size as u32, pixels.as_ptr() as _, &info, DIB_RGB_COLORS);
                } else {
                    let mark = if matches!(self.items[*i], Item::Web(..)) { "↗" } else { "›" };
                    text(mem, f.title, dim, mark, [ix as f32, b[1], ix as f32 + size as f32, b[3]], DT_CENTER);
                }
                text(mem, f.body, color, name, [ix as f32 + size as f32 + 12.0 * s, b[1], b[2] - 130.0 * s, b[3]], DT_LEFT | DT_END_ELLIPSIS);
                text(mem, f.small, dim, hint, [b[2] - 130.0 * s, b[1], b[2] - 12.0 * s, b[3]], DT_RIGHT);
            }
            let foot = if !macview::connected() {
                t("Mac bağlı değil", "The Mac is not connected")
            } else if self.apps.is_empty() {
                t("Mac'teki uygulamalar alınıyor…", "Getting the apps from the Mac…")
            } else {
                t("↑ ↓ seç   Enter aç   Esc kapat", "↑ ↓ select   Enter open   Esc close")
            };
            text(mem, f.small, p.secondary, foot, [20.0 * s, h as f32 - FOOT * s, wf - 20.0 * s, h as f32], DT_LEFT);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_turkish_names_and_initials() {
        assert_eq!(fold("MÜZİK Işık"), "muzik isik");
        assert!(score("Müzik", "muz") > score("Apple Müzik", "muz"));
        assert!(score("Visual Studio Code", "vsc").is_some());
        assert!(score("Safari", "xz").is_none());
    }

    #[test]
    fn tells_addresses_from_searches() {
        let url = |q: &str| match web(q) {
            Some(Item::Web(u, _)) => u,
            _ => String::new(),
        };
        assert_eq!(url("github.com/x"), "https://github.com/x");
        assert_eq!(url("https://a.b"), "https://a.b");
        assert_eq!(url("hava ç"), "https://www.google.com/search?q=hava%20%C3%A7");
        assert_eq!(url("3.5"), "https://www.google.com/search?q=3%2E5");
        assert_eq!(url("  "), "");
    }

    #[test]
    fn icon_blends_over_background() {
        let clear = vec![0u8; ICON * ICON * 4];
        assert!(icon_pixels(&clear, 28, [1.0, 0.0, 0.0]).iter().all(|&p| p == 0x00FF_0000));
    }
}
