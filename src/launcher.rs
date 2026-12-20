//! Başlatıcı (Ctrl+Alt+L): Windows'tan Mac uygulaması, komut ya da web adresi açar. Uygulama adları
//! ve simgeleri Mac'ten gelir; Türkçe harf farkı gözetilmeden aranır. Üç harften sonra Mac'teki dosyalar
//! da aranır. Aynı pencere pano geçmişini de gösterir (Ctrl+Alt+V).

use std::cell::RefCell;
use std::sync::Arc;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
    VIRTUAL_KEY, VK_CONTROL, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::actions::{self, Action};
use crate::features::Feature;
use crate::history;
use crate::hub::{self, card_bg, palette, point, text, Fonts};
use crate::i18n::{t, tf};
use crate::mac::FoundFile;
use crate::macextra::{App, ICON};
use crate::macview;
use crate::scenes::{self, Scene};
use crate::shortcut;
use crate::taskbar::Canvas;
use crate::util::{self, height, width};
use crate::{appview, auto};

const CLASS: PCWSTR = w!("iPhoneAyna.Baslatici");
const W: f32 = 560.0;
const FIELD: f32 = 58.0;
const ROW: f32 = 44.0;
const ROWS: usize = 8;
const FOOT: f32 = 30.0;
const ICON_SIZE: f32 = 28.0;
/// Yazma durunca Mac'te dosya aranır.
const TIMER_FIND: usize = 1;
/// Pano geçmişinden seçilen, önceki pencereye yapıştırılır.
const TIMER_PASTE: usize = 2;

const COMMANDS: [Action; 16] = [
    Action::Window,
    Action::Full,
    Action::Mini,
    Action::Shot,
    Action::Record,
    Action::Replay,
    Action::Ocr,
    Action::History,
    Action::Game,
    Action::Features,
    Action::Wake,
    Action::Sleep,
    Action::SleepAfter,
    Action::Lock,
    Action::Restart,
    Action::ShutDown,
];

#[derive(Clone)]
enum Item {
    App(App),
    Do(Action),
    Scene(Scene),
    /// Mac'te açılacak web adresi ve görünen ad.
    Web(String, String),
    /// Mac'te bulunan dosya: aramanın numarası, sırası.
    File(u32, u16, FoundFile),
    Clip(history::Item),
    /// Pano geçmişi kapalı: seçilince açılır.
    TurnOn,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Launch,
    History,
}

struct Launcher {
    hwnd: HWND,
    scale: f32,
    fonts: Fonts,
    query: String,
    apps: Arc<Vec<App>>,
    items: Vec<Item>,
    selected: usize,
    mode: Mode,
    found: (u32, Vec<FoundFile>),
    /// Başlatıcıdan önce önde olan pencere.
    before: HWND,
}

thread_local! {
    static STATE: RefCell<Option<Launcher>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Launcher) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

/// Küçük harf, Türkçe harfler ASCII karşılığıyla ("Müzik" = "muzik", "İ" = "i").
pub(crate) fn fold(s: &str) -> String {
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
    // "rapor.pdf" adres değil, aranan dosyadır.
    const FILES: &str = " pdf doc docx xls xlsx ppt pptx txt rtf csv json xml html png jpg jpeg gif heic webp svg psd tif tiff mov avi mkv wav zip rar gz dmg pkg pages numbers key ";
    let file = FILES.contains(&format!(" {} ", tld.to_ascii_lowercase()));
    let domain = !q.contains(' ') && !file && host.contains('.') && !host.starts_with('.') && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic());
    if domain {
        return Some(Item::Web(format!("https://{q}"), tf("Mac'te aç: {}", "Open on the Mac: {}", &[&q])));
    }
    let encoded: String = q.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    Some(Item::Web(format!("https://www.google.com/search?q={encoded}"), tf("Mac'te ara: {}", "Search on the Mac: {}", &[&q])))
}

fn search(query: &str, apps: &[App], (serial, files): &(u32, Vec<FoundFile>), connected: bool) -> Vec<Item> {
    let q = fold(query.trim());
    let mut found: Vec<(u32, Item)> = Vec::new();
    if connected {
        found.extend(apps.iter().filter_map(|a| Some((score(&a.name, &q)? + 5, Item::App(a.clone())))));
    }
    if !q.is_empty() || apps.is_empty() || !connected {
        found.extend(COMMANDS.iter().filter(|a| connected || !a.needs_mac()).filter_map(|a| Some((score(a.title(), &q)?, Item::Do(*a)))));
        if !q.is_empty() {
            found.extend(scenes::ALL.into_iter().filter_map(|s| Some((score(s.title(), &q).or_else(|| score(t("Sahneler", "Scenes"), &q))?, Item::Scene(s)))));
        }
    }
    if connected {
        // Adı aynı başlayan uygulama dosyanın önünde, zayıf eşleşen arkasında.
        let files = files.iter().take(u16::MAX as usize).enumerate();
        found.extend(files.map(|(i, f)| (score(f.name(), &q).map_or(140, |s| s.clamp(140, 240)), Item::File(*serial, i as u16, f.clone()))));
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
        self.items = match self.mode {
            Mode::Launch => search(&self.query, &self.apps, &self.found, macview::connected()),
            Mode::History if !Feature::History.on() => vec![Item::TurnOn],
            Mode::History => {
                let q = fold(self.query.trim());
                history::items().into_iter().filter(|i| fold(&i.label).contains(&q)).map(Item::Clip).collect()
            }
        };
        self.selected = 0;
        hub::invalidate(self.hwnd);
    }

    /// Yazı değişti: eski dosya sonuçları gider, yazma durunca yenisi istenir.
    fn typed(&mut self) {
        if !std::mem::take(&mut self.found.1).is_empty() {
            macview::with_mac(|m| m.clear_found());
        }
        if self.mode == Mode::Launch {
            unsafe {
                SetTimer(self.hwnd, TIMER_FIND, 250, None);
            }
        }
        self.refresh();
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

/// Mac'teki dosya aramasının sonucu geldi.
pub fn files_found() {
    let found = macview::with_mac(|m| m.found()).unwrap_or_default();
    with(|l| {
        if l.mode == Mode::Launch && !l.query.is_empty() {
            let selected = l.selected;
            l.found = found;
            l.refresh();
            l.selected = selected.min(l.items.len().saturating_sub(1));
        }
    });
}

/// Pano geçmişini açar ya da kapatır.
pub fn history() {
    open(Mode::History);
}

pub fn toggle() {
    open(Mode::Launch);
}

fn open(mode: Mode) {
    unsafe {
        let shown = with(|l| (l.hwnd, l.mode)).filter(|(h, _)| IsWindowVisible(*h).as_bool());
        if let Some((h, _)) = shown.filter(|s| s.1 == mode) {
            let _ = ShowWindow(h, SW_HIDE);
            return;
        }
        let Some(hwnd) = with(|l| l.hwnd).or_else(|| create()) else { return };
        if shown.is_none() {
            with(|l| l.before = auto::front());
        }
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
            l.found.1.clear();
            l.mode = mode;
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
        CreateWindowExW(style, CLASS, w!("Ayna"), WS_POPUP, 0, 0, 100, 100, HWND::default(), HMENU::default(), instance, None).ok()?;
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
    let scale = util::scale(hwnd);
    #[rustfmt::skip]
    let l = Launcher { hwnd, scale, fonts: Fonts::new(scale), query: String::new(), apps: Default::default(), items: Vec::new(), selected: 0, mode: Mode::Launch, found: Default::default(), before: HWND::default() };
    STATE.with(|c| *c.borrow_mut() = Some(l));
    Some(hwnd)
}

/// Seçilen öğe çalıştırılır; durum ödünç alınmadan (komut soru kutusu açabilir).
unsafe fn choose(hwnd: HWND, index: Option<usize>) {
    let Some(item) = with(|l| l.items.get(index.unwrap_or(l.selected)).cloned()).flatten() else { return };
    if let Item::TurnOn = item {
        macview::set_feature(Feature::History, true);
        with(|l| l.refresh());
        return;
    }
    let _ = ShowWindow(hwnd, SW_HIDE);
    match item {
        Item::Do(a) => actions::run(a),
        Item::Scene(s) => {
            scenes::toggle(s);
            let on = scenes::active() == Some(s);
            macview::say(&if on { tf("Sahne açık: {}", "Scene on: {}", &[&s.title()]) } else { t("Önceki ayarlara dönüldü.", "Back to your previous settings.").into() });
        }
        Item::App(a) => {
            macview::with_mac(|m| m.open_on_mac(&a.path, false));
            macview::bring();
        }
        Item::Web(url, _) => {
            macview::with_mac(|m| m.open_on_mac(&url, true));
            macview::bring();
        }
        Item::File(serial, index, _) => file_do(serial, index, if GetKeyState(VK_CONTROL.0 as i32) < 0 { 1 } else { 0 }),
        Item::Clip(item) => match history::restore(hwnd, &item) {
            Ok(()) => {
                // Seçilen, başlatıcıdan önce çalışılan pencereye yapıştırılır.
                let before = with(|l| l.before).unwrap_or_default();
                if !before.is_invalid() && SetForegroundWindow(before).as_bool() {
                    SetTimer(hwnd, TIMER_PASTE, 150, None);
                }
            }
            Err(why) => macview::say(why),
        },
        Item::TurnOn => {}
    }
}

/// Bulunan dosya: 0 Mac'te aç, 1 bu bilgisayara indir, 2 Finder'da göster.
fn file_do(serial: u32, index: u16, what: u8) {
    let sent = macview::with_mac(|m| m.found_do(serial, index, what)).unwrap_or(false);
    match what {
        1 if sent => macview::say(t("Mac'ten indiriliyor…", "Downloading from the Mac…")),
        1 => macview::say(t("Başka bir dosya alımı sürüyor; bitince yeniden deneyin.", "Another transfer is running; try again when it is done.")),
        _ => macview::bring(),
    }
}

/// Ctrl+V. Kullanıcı başka bir pencereye geçtiyse gönderilmez.
unsafe fn paste() {
    if with(|l| l.before) != Some(auto::front()) {
        return;
    }
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as u16,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                ..Default::default()
            },
        },
    };
    SendInput(&[key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)], std::mem::size_of::<INPUT>() as i32);
}

/// Sağ tık menüsü: uygulama ve dosyalar için diğer seçenekler.
unsafe fn menu(hwnd: HWND, index: usize) {
    let Some(item) = with(|l| {
        l.selected = index;
        hub::invalidate(l.hwnd);
        l.items.get(index).cloned()
    })
    .flatten() else {
        return;
    };
    let rows: &[&str] = match &item {
        Item::App(_) => &[
            t("Mac penceresinde aç", "Open in the Mac window"),
            t("Ayrı pencerede aç (deneysel)", "Open in its own window (experimental)"),
            t("Masaüstüne kısayol koy", "Put a shortcut on the desktop"),
            t("Masaüstüne kısayol koy (ayrı pencere)", "Put a shortcut on the desktop (own window)"),
        ],
        Item::File(..) => &[t("Mac'te aç", "Open on the Mac"), t("Bu bilgisayara indir", "Download to this PC"), t("Finder'da göster", "Show in Finder")],
        Item::Clip(_) => &[t("Geçmişten sil", "Remove from history")],
        _ => return,
    };
    let Ok(popup) = CreatePopupMenu() else { return };
    for (i, label) in rows.iter().enumerate() {
        let _ = AppendMenuW(popup, MF_STRING, i + 1, PCWSTR(util::wide(label).as_ptr()));
    }
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let picked = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None).0;
    let _ = DestroyMenu(popup);
    if picked <= 0 {
        return;
    }
    if let Item::Clip(i) = &item {
        history::remove(i);
        with(|l| l.refresh());
        return;
    }
    let _ = ShowWindow(hwnd, SW_HIDE);
    match item {
        Item::App(a) => match picked {
            1 => auto::launch(&a.path, false),
            2 => appview::open(&a.path),
            _ => match shortcut::create(&a, picked == 4) {
                Some(name) => macview::say(&tf("Masaüstüne eklendi: {}", "Added to the desktop: {}", &[&name])),
                None => macview::say(t("Kısayol oluşturulamadı.", "Could not create the shortcut.")),
            },
        },
        Item::File(serial, index, _) => file_do(serial, index, picked as u8 - 1),
        _ => {}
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
                l.typed();
            });
        }
        WM_TIMER => {
            let _ = KillTimer(hwnd, wp.0);
            if wp.0 == TIMER_PASTE {
                paste();
            } else if wp.0 == TIMER_FIND && IsWindowVisible(hwnd).as_bool() {
                let query = with(|l| l.query.trim().to_string()).unwrap_or_default();
                if query.chars().count() >= 3 && Feature::FileSearch.on() && macview::connected() {
                    macview::with_mac(|m| m.find_files(&query));
                }
            }
        }
        WM_RBUTTONUP => {
            if let Some(i) = with(|l| l.row_at(point(lp).1)).flatten() {
                menu(hwnd, i);
            }
        }
        WM_KEYDOWN => match wp.0 {
            0x1B => {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            0x0D => choose(hwnd, None),
            // Delete: geçmişten siler.
            0x2E => {
                with(|l| {
                    if let Some(Item::Clip(i)) = l.items.get(l.selected) {
                        history::remove(i);
                        let selected = l.selected;
                        l.refresh();
                        l.selected = selected.min(l.items.len().saturating_sub(1));
                    }
                });
            }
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
                let hint = match self.mode {
                    Mode::Launch => t("Mac'te uygulama, dosya, komut ya da adres…", "Mac app, file, command or address…"),
                    Mode::History => t("Pano geçmişinde ara…", "Search clipboard history…"),
                };
                text(mem, f.title, p.secondary, hint.trim_end_matches('…'), field, DT_LEFT);
            } else {
                text(mem, f.title, p.text, &format!("{}|", self.query), field, DT_LEFT | DT_END_ELLIPSIS);
            }
            for (i, b) in &rows {
                let on = *i == self.selected;
                let (color, dim) = if on { (p.on_accent, p.on_accent) } else { (p.text, p.secondary) };
                let (name, hint) = match &self.items[*i] {
                    Item::App(a) => (a.name.as_str(), String::new()),
                    Item::Do(a) => (a.title(), if Feature::Hotkeys.on() { a.shortcut() } else { "" }.into()),
                    Item::Scene(x) => (x.title(), if scenes::active() == Some(*x) { t("Geri al", "Undo") } else { t("Sahneler", "Scenes") }.into()),
                    Item::Web(_, label) => (label.as_str(), String::new()),
                    Item::File(_, _, f) => (f.name(), f.place()),
                    Item::Clip(i) => (i.label.as_str(), if i.mac { "Mac" } else { "Windows" }.into()),
                    Item::TurnOn => (t("Pano geçmişi kapalı. Açmak için Enter", "Clipboard history is off. Press Enter to turn it on"), String::new()),
                };
                let side = match &self.items[*i] {
                    Item::File(..) => 200.0,
                    Item::Clip(_) => 80.0,
                    Item::TurnOn => 12.0,
                    _ => 130.0,
                } * s;
                let size = (ICON_SIZE * s) as usize;
                let (ix, iy) = ((b[0] + 10.0 * s) as i32, ((b[1] + b[3]) / 2.0) as i32 - size as i32 / 2);
                let picture = match &self.items[*i] {
                    Item::App(a) => Some(&a.icon),
                    Item::Clip(i) => i.thumb.as_ref(),
                    _ => None,
                };
                if let Some(icon) = picture {
                    let pixels = icon_pixels(icon, size, if on { p.accent } else { p.card });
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
                    let mark = match &self.items[*i] {
                        Item::Web(..) => "↗",
                        Item::File(_, _, f) if !f.folder => "≡",
                        Item::Clip(_) => "≡",
                        _ => "›",
                    };
                    text(mem, f.title, dim, mark, [ix as f32, b[1], ix as f32 + size as f32, b[3]], DT_CENTER);
                }
                text(mem, f.body, color, name, [ix as f32 + size as f32 + 12.0 * s, b[1], b[2] - side, b[3]], DT_LEFT | DT_END_ELLIPSIS);
                text(mem, f.small, dim, &hint, [b[2] - side + 8.0 * s, b[1], b[2] - 12.0 * s, b[3]], DT_RIGHT | DT_END_ELLIPSIS);
            }
            let foot = if self.mode == Mode::History {
                if Feature::History.on() && self.items.is_empty() {
                    t("Henüz bir şey kopyalanmadı", "Nothing copied yet")
                } else {
                    t("Enter yapıştır   Delete sil   Esc kapat   ·   yalnız bellekte tutulur", "Enter paste   Delete remove   Esc close   ·   kept in memory only")
                }
            } else if !macview::connected() {
                t("Mac bağlı değil", "The Mac is not connected")
            } else if self.apps.is_empty() {
                t("Mac'teki uygulamalar alınıyor…", "Getting the apps from the Mac…")
            } else {
                match self.items.get(self.selected) {
                    Some(Item::File(..)) => t("Enter Mac'te aç   Ctrl+Enter indir   Sağ tık: diğerleri", "Enter open on the Mac   Ctrl+Enter download   Right-click: more"),
                    Some(Item::App(_)) => t("Enter aç   Sağ tık: kısayol, ayrı pencere   Esc kapat", "Enter open   Right-click: shortcut, own window   Esc close"),
                    _ => t("↑ ↓ seç   Enter aç   Esc kapat", "↑ ↓ select   Enter open   Esc close"),
                }
            };
            text(mem, f.small, p.secondary, foot, [20.0 * s, h as f32 - FOOT * s, wf - 20.0 * s, h as f32], DT_LEFT);
        });
    }
}

/// Galeri.
#[cfg(test)]
pub(crate) fn sample() {
    unsafe {
        let hwnd = with(|l| l.hwnd).or_else(|| create()).unwrap();
        let s = util::scale(hwnd);
        let _ = SetWindowPos(hwnd, HWND::default(), 0, 0, (W * s) as i32, ((FIELD + ROWS as f32 * ROW + FOOT) * s) as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
        with(|l| {
            l.refresh();
            l.paint();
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
        assert_eq!(url("rapor.pdf"), "https://www.google.com/search?q=rapor%2Epdf");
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
