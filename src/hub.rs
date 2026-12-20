//! Ayna: uygulamanın ana penceresi.
//!
//! Solda menü ve arama, sağda sayfa (`pages`): genel bakış, Mac, bilgisayarlar, paylaşım, özellikler, kısayollar,
//! genel ayarlar. Çerçevesiz, yuvarlak köşeli tek bir pencere; denetimler kendi çizilir (`look`).
//!
//! Sayfa bir kez piksele dökülür; farenin ışığı ve sayfa geçişi o piksellerin üstüne eklenir. Böylece fare gezinirken
//! hiçbir şey yeniden çizilmez ve pencere dururken işlemci kullanılmaz.

use std::cell::RefCell;
use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::i18n::{t, tf};
pub(crate) use crate::look::*;
use crate::pages::{self, Ctl, Edges, El, Info, Kind, Page, Spot, Touch, HEAD, L, RAIL, W};
use crate::rdp::{self, MenuFrom};
use crate::taskbar::{self, Canvas, WM_APP_HUB};
use crate::util::{self, height, width};
use crate::{actions, auto, control, macscreens, macview, pcview, scenes, update};

pub const CLASS: PCWSTR = w!("iPhoneAyna.Merkez");
const TIMER_STATUS: usize = 1;
const TIMER_SWEEP: usize = 2;
/// Sayfa değişince ışık yeni sayfayı soldan sağa açar.
const SWEEP_MS: f32 = 220.0;
/// Tekerlek çentiği başına mantıksal piksel.
const STEP: f32 = 64.0;
/// Farenin ışığının yarıçapı.
const REACH: f32 = 150.0;
const MAX_QUERY: usize = 40;
/// Paylaşım ilk açılırken uyarı bir kez gösterilir.
const SHARE_WARNED: PCWSTR = w!("PcPaylasimUyarildi");

struct Hub {
    hwnd: HWND,
    scale: f32,
    light: bool,
    fonts: Fonts,
    info: Info,
    els: Vec<El>,
    /// Gövdenin boyu ve kaydırması (mantıksal piksel).
    bottom: f32,
    scroll: f32,
    hover: Option<Spot>,
    pressed: Option<Spot>,
    /// Klavyeyle seçili denetim; `planted`: seçimi bağlı olan karşı taraf yaptı (buradaki Enter onu çalıştırmaz).
    focus: Option<Spot>,
    planted: bool,
    tracking: bool,
    /// Farenin pencere içindeki yeri (ışık).
    mouse: Option<(f32, f32)>,
    /// Son çizimin pikselleri ve ışığın değeceği kenarlar; `fresh` değilse WM_PAINT yeniden çizer.
    base: Vec<u32>,
    edges: Option<Edges>,
    fresh: bool,
    /// Şu an ışıklı olan bölgeler.
    lit: Vec<RECT>,
    /// Eski sayfanın pikselleri ve geçişin başı.
    sweep: Option<(Vec<u32>, Instant)>,
}

thread_local! {
    static STATE: RefCell<Option<Hub>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Hub) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

pub fn create() -> Option<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            hIcon: taskbar::app_icon(32),
            hIconSm: taskbar::app_icon(16),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        // Sahipli pencerenin görev çubuğu düğmesi olmaz: girişler Başlat'ın solundaki ikonlar.
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            HMENU::default(),
            instance,
            None,
        )
        .unwrap_or_default();
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!("Ayna"),
            WS_POPUP | WS_CLIPCHILDREN | WS_SYSMENU,
            0,
            0,
            400,
            500,
            owner,
            HMENU::default(),
            instance,
            None,
        )
        .ok()?;
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);

        let scale = util::scale(hwnd);
        let hub = Hub {
            hwnd,
            scale,
            light: util::light_apps(),
            fonts: Fonts::new(scale),
            info: Info::default(),
            els: Vec::new(),
            bottom: 0.0,
            scroll: 0.0,
            hover: None,
            pressed: None,
            focus: None,
            planted: false,
            tracking: false,
            mouse: None,
            base: Vec::new(),
            edges: None,
            fresh: false,
            lit: Vec::new(),
            sweep: None,
        };
        STATE.with(|c| *c.borrow_mut() = Some(hub));
        with(|h| {
            h.apply_theme();
            h.rebuild();
        });
        taskbar::set_hub(hwnd);
        SetTimer(hwnd, TIMER_STATUS, 500, None);
        Some(hwnd)
    }
}

/// Pencereyi imlecin bulunduğu monitörün ortasında açar.
pub fn show(hwnd: HWND) {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(mon, &mut info).as_bool() {
                let work = info.rcWork;
                // Önce o monitöre taşınır ki ölçek (DPI) doğru monitörden okunsun.
                let _ = SetWindowPos(hwnd, HWND::default(), work.left + 40, work.top + 40, 100, 100, SWP_NOZORDER | SWP_NOACTIVATE);
                let s = fit_scale(util::scale(hwnd), width(&work));
                with(|h| h.rescale(s));
                let (w, h) = ((W * s).round() as i32, window_height(height(&work), s));
                let x = (work.left + (width(&work) - w) / 2).max(work.left);
                let y = (work.top + (height(&work) - h) / 2).max(work.top);
                let _ = SetWindowPos(hwnd, HWND::default(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        with(|h| h.apply_theme());
        changed(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Pencereyi belirli bir sayfada açar (başlatıcı, "Özellikler" eylemi).
pub fn open(page: Page) {
    let hwnd = with(|h| {
        h.go(page);
        // Pencere öne gelirken canlandırma oynatılmaz.
        h.sweep = None;
        h.hwnd
    });
    if let Some(hwnd) = hwnd {
        show(hwnd);
    }
}

/// Yüksek ölçekli küçük ekranda pencere enine sığacak kadar küçülür.
fn fit_scale(dpi: f32, work_w: i32) -> f32 {
    dpi.min(work_w as f32 / W)
}

/// Pencerenin boyu çalışma alanını aşmaz; sığmayan sayfa kayar.
fn window_height(work_h: i32, s: f32) -> i32 {
    ((pages::H * s).round() as i32).min(work_h)
}

/// Gövdenin en çok kaydırılabileceği yer (mantıksal piksel).
fn scroll_limit(bottom: f32, client_h: i32, s: f32) -> f32 {
    (bottom - client_h as f32 / s.max(0.5)).max(0.0)
}

/// Durumu yeniden okur ve çizdirir.
fn changed(hwnd: HWND) {
    with(|h| {
        h.info.refresh();
        h.rebuild();
        h.fresh = false;
    });
    invalidate(hwnd);
}

/// Yalnız görünüş değişti (üstüne gelme, kaydırma, yazılan arama).
fn redraw(hwnd: HWND) {
    with(|h| h.fresh = false);
    invalidate(hwnd);
}

/// Geçiş tuşu ataması başlar ya da biter.
fn wait_key(hwnd: HWND, on: bool) {
    if !on {
        control::pause(false);
    }
    if with(|h| std::mem::replace(&mut h.info.waiting, on)) == Some(!on) {
        control::pause(on);
        with(|h| h.rebuild());
        redraw(hwnd);
    }
}

unsafe fn hide(hwnd: HWND) {
    wait_key(hwnd, false);
    let _ = ShowWindow(hwnd, SW_HIDE);
    with(|h| {
        h.info.query.clear();
        (h.mouse, h.hover, h.pressed, h.focus, h.sweep) = (None, None, None, None, None);
        h.lit.clear();
        h.rebuild();
        h.fresh = false;
    });
}

fn held(key: i32) -> bool {
    unsafe { GetKeyState(key) < 0 }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            let (x, y) = point(lp);
            let mut pt = POINT { x, y };
            let _ = ScreenToClient(hwnd, &mut pt);
            // Başlık şeridi pencereyi taşır.
            let title = with(|h| (pt.y as f32) < HEAD * h.scale && h.control_at((pt.x, pt.y)).is_none()).unwrap_or(false);
            return if r.0 as u32 == HTCLIENT && title { LRESULT(HTCAPTION as isize) } else { r };
        }
        WM_PAINT => {
            with(|h| h.paint());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if wp.0 == TIMER_SWEEP => {
            if with(|h| h.sweep_step()) == Some(false) {
                let _ = KillTimer(hwnd, TIMER_SWEEP);
            }
        }
        WM_TIMER => {
            if IsWindowVisible(hwnd).as_bool() {
                let moved = with(|h| {
                    h.info.refresh();
                    h.rebuild()
                });
                if moved == Some(true) {
                    redraw(hwnd);
                }
                rdp::check_if_due();
            }
            apply_update_when_idle();
        }
        update::WM_APP_UPDATE => {
            UPDATE_PENDING.with(|p| p.set(true));
            changed(hwnd);
        }
        WM_MOUSEMOVE => {
            with(|h| h.mouse_move(point(lp)));
        }
        WM_MOUSELEAVE => {
            with(|h| {
                (h.tracking, h.mouse) = (false, None);
                if let Some(c) = h.hover.take() {
                    h.patch([Some(c), None]);
                }
                h.relight();
            });
        }
        WM_LBUTTONDOWN => {
            with(|h| {
                h.pressed = h.control_at(point(lp));
                let focus = h.focus.take();
                h.patch([h.pressed, focus]);
            });
            SetCapture(hwnd);
        }
        WM_LBUTTONUP => {
            let clicked = with(|h| {
                let pressed = h.pressed.take();
                h.patch([pressed, None]);
                pressed.filter(|_| pressed == h.control_at(point(lp)))
            })
            .flatten();
            let _ = ReleaseCapture();
            if let Some((ctl, _)) = clicked {
                run(hwnd, ctl);
            } else {
                wait_key(hwnd, false);
            }
        }
        WM_CAPTURECHANGED => {
            with(|h| {
                if let Some(c) = h.pressed.take() {
                    h.patch([Some(c), None]);
                }
            });
        }
        WM_MOUSEWHEEL => {
            let (x, y) = point(lp);
            let mut pt = POINT { x, y };
            let _ = ScreenToClient(hwnd, &mut pt);
            let notches = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as f32 / 120.0;
            let moved = with(|h| {
                let moved = h.scroll_by(-notches * STEP);
                h.hover = h.control_at((pt.x, pt.y));
                moved
            });
            if moved == Some(true) {
                redraw(hwnd);
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP if with(|h| h.info.waiting).unwrap_or(false) => {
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
        WM_KEYDOWN => key_down(hwnd, wp.0 as u32, (lp.0 >> 30) & 1 == 1),
        // Geçiş tuşu beklenirken basılan harf aramaya yazılmaz.
        WM_CHAR if with(|h| h.info.waiting).unwrap_or(false) => {}
        WM_CHAR => {
            if with(|h| h.typed(char::from_u32(wp.0 as u32))) == Some(true) {
                redraw(hwnd);
            }
        }
        WM_KILLFOCUS => wait_key(hwnd, false),
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
                return LRESULT(0);
            }
            let s = fit_scale((wp.0 & 0xFFFF) as f32 / 96.0, width(&info.rcWork));
            with(|h| h.rescale(s));
            let _ = SetWindowPos(hwnd, HWND::default(), r.left, r.top, (W * s).round() as i32, window_height(height(&info.rcWork), s), SWP_NOZORDER | SWP_NOACTIVATE);
            changed(hwnd);
        }
        WM_SETTINGCHANGE => {
            with(|h| h.apply_theme());
            redraw(hwnd);
        }
        WM_CLOSE => hide(hwnd),
        WM_APP_HUB => show(hwnd),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

/// Klavye: Tab gezer, Enter/boşluk çalıştırır, Ctrl+1–7 ve Ctrl+Tab sayfa değiştirir, yazmak arar.
unsafe fn key_down(hwnd: HWND, vk: u32, repeat: bool) {
    // AltGr, Ctrl+Alt olarak görünür: yazılan karakter sayfa değiştirmesin.
    let ctrl = held(VK_CONTROL.0 as i32) && !held(VK_MENU.0 as i32);
    let back = held(VK_SHIFT.0 as i32);
    match vk {
        0x1B => {
            let searching = with(|h| {
                let searching = !h.info.query.is_empty();
                h.info.query.clear();
                h.focus = None;
                h.rebuild();
                searching
            });
            if searching == Some(true) {
                redraw(hwnd);
            } else {
                hide(hwnd);
            }
        }
        0x09 if ctrl => {
            let n = Page::ALL.len();
            let now = with(|h| h.info.page()).and_then(|p| Page::ALL.iter().position(|x| *x == p)).unwrap_or(0);
            run(hwnd, Ctl::Go(Page::ALL[(now + if back { n - 1 } else { 1 }) % n]));
        }
        0x09 => {
            let remote = crate::pchost::clicked_remotely();
            with(|h| {
                h.move_focus(back);
                h.planted = remote;
            });
            redraw(hwnd);
        }
        // Basılı tutulan Enter anahtarı açıp kapatmasın.
        0x0D | 0x20 if !repeat => {
            let remote = crate::pchost::clicked_remotely();
            let ctl = with(|h| h.enter(vk == 0x0D, remote)).flatten();
            redraw(hwnd);
            if let Some(ctl) = ctl {
                run(hwnd, ctl);
            }
        }
        0x31..=0x37 if ctrl => run(hwnd, Ctl::Go(Page::ALL[(vk - 0x31) as usize])),
        0x21 | 0x22 | 0x26 | 0x28 => {
            let by = match vk {
                0x21 => -400.0,
                0x22 => 400.0,
                0x26 => -STEP,
                _ => STEP,
            };
            if with(|h| h.scroll_by(by)) == Some(true) {
                redraw(hwnd);
            }
        }
        _ => {}
    }
}

/// Denetimi çalıştırır. Durum ödünç alınmadan: ayar değiştirmek başka pencerelere ileti gönderir, sorular ileti pompalar.
unsafe fn run(hwnd: HWND, ctl: Ctl) {
    let waiting = with(|h| h.info.waiting).unwrap_or(false);
    wait_key(hwnd, false);
    let key = |which: L, i: usize| with(|h| h.info.list(which).get(i).map(|r| r.key.clone())).flatten();
    let device = |i: usize| with(|h| h.info.share.trusted.get(i).cloned()).flatten();
    match ctl {
        Ctl::Close => return hide(hwnd),
        Ctl::Search | Ctl::Nothing => return,
        Ctl::Go(page) => {
            if with(|h| h.go(page)) == Some(true) {
                SetTimer(hwnd, TIMER_SWEEP, 15, None);
            }
        }
        Ctl::MacSwitch => macview::set_enabled(!macview::enabled()),
        Ctl::MacButton if macview::connected() => macview::disconnect(),
        Ctl::MacButton => macview::open(),
        Ctl::Screens => macscreens::cycle_mode(),
        Ctl::Quality => {
            macview::with_mac(|m| m.cycle_quality());
        }
        Ctl::SleepTime => auto::cycle_sleep_time(),
        Ctl::Key if waiting => {}
        Ctl::Key => wait_key(hwnd, true),
        Ctl::Feature(f) => macview::set_feature(f, !f.on()),
        Ctl::Scene(s) => scenes::toggle(s),
        Ctl::Do(a) => actions::run(a),
        Ctl::Switch(L::Rdp) => rdp::set_enabled(!rdp::enabled()),
        Ctl::Switch(L::Pc) => pcview::set_enabled(!pcview::enabled()),
        Ctl::Row(which, i) => match (which, key(which, i)) {
            (L::Rdp, Some(k)) => rdp::icon_click(&k, false),
            (L::Pc, Some(k)) => pcview::icon_click(&k, false),
            _ => {}
        },
        Ctl::RowSwitch(which, i) => match (which, key(which, i)) {
            (L::Rdp, Some(k)) => rdp::set_icon_shown(&k, !rdp::icon_shown(&k)),
            (L::Pc, Some(k)) => pcview::set_icon_shown(&k, !pcview::icon_shown(&k)),
            _ => {}
        },
        Ctl::RowMore(which, i) => match (which, key(which, i)) {
            (L::Rdp, Some(k)) => rdp::account_menu(hwnd, &k, MenuFrom::Hub),
            (L::Pc, Some(k)) => pcview::account_menu(hwnd, &k),
            _ => {}
        },
        Ctl::Add(L::Rdp) => rdp::open_setup(None),
        Ctl::Add(L::Pc) => pcview::open_setup(),
        Ctl::RdpScan => rdp::open_panel(true),
        Ctl::ShareSwitch => toggle_share(hwnd),
        Ctl::ShareCopy => {
            // Yalnız rakamlar: yapıştırılan yerde (kod alanı) boşluklar sorun olmasın.
            if copy_text(hwnd, &crate::pchost::code()) {
                crate::toast::show(hwnd, t("Kod kopyalandı.", "Code copied."));
            }
        }
        Ctl::ShareKick => crate::pchost::disconnect(),
        Ctl::ShareFiles => {
            let on = !crate::pchost::sharing_allowed();
            // Kapalıysa bağlı olan karşı taraf uzaktan açamaz; kapatmak serbest.
            if !(on && crate::pchost::clicked_remotely()) {
                crate::pchost::set_sharing_allowed(on);
            }
        }
        Ctl::ShareDisplays => crate::pcdisplay::set_enabled(!crate::pcdisplay::enabled()),
        Ctl::AutoSwitch(i) => {
            // Bağlı olan karşı taraf kendine sorusuz bağlanma izni veremez; kapatmak serbest.
            if let Some(d) = device(i).filter(|d| d.auto || !crate::pchost::clicked_remotely()) {
                crate::pchost::set_auto(&d.id, !d.auto);
            }
        }
        Ctl::Forget(i) => {
            if let Some(d) = device(i) {
                let q = util::wide(&tf(
                    "“{}” unutulsun mu? Bu cihaz yeniden bağlanmak isterse yeniden onayınız istenir.",
                    "Forget “{}”? If this device wants to connect again, it will need your approval again.",
                    &[&d.name],
                ));
                if MessageBoxW(hwnd, PCWSTR(q.as_ptr()), w!("Ayna"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES {
                    crate::pchost::forget(&d.id);
                }
            }
        }
        Ctl::Autostart => util::set_autostart(!util::autostart_enabled()),
        Ctl::Language => pick_language(hwnd),
        Ctl::Update => {
            if matches!(update::status(), update::Status::Ready(_)) {
                install_update();
            } else {
                update::check_now(hwnd);
            }
        }
        Ctl::Theme(v) => {
            util::set_theme(v);
            with(|h| h.apply_theme());
        }
        Ctl::Log => {
            let args = util::wide(&format!("/select,\"{}\"", util::log_path().display()));
            ShellExecuteW(HWND::default(), w!("open"), w!("explorer.exe"), PCWSTR(args.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL);
        }
    }
    changed(hwnd);
}

unsafe fn toggle_share(hwnd: HWND) {
    let on = !crate::pchost::enabled();
    // İlk açılışta ne anlama geldiği bir kez söylenir; vazgeçilirse açılmaz.
    if on && util::read_setting(SHARE_WARNED) != Some(1) {
        let text = util::wide(t(
            "Bu bilgisayar, aynı ağdaki ve sizin onayladığınız cihazlarca görülüp fare ve klavyeyle kontrol edilebilir. Windows Güvenlik Duvarı izin isteyebilir.\n\nPaylaşım açılsın mı?",
            "Devices on the same network that you approve will be able to see this computer and control it with the mouse and keyboard. Windows Firewall may ask for permission.\n\nTurn sharing on?",
        ));
        if MessageBoxW(hwnd, PCWSTR(text.as_ptr()), w!("Ayna"), MB_OKCANCEL | MB_ICONINFORMATION) != IDOK {
            return;
        }
        util::write_setting(SHARE_WARNED, 1);
    }
    crate::pchost::set_enabled(on);
}

/// Her dil kendi adıyla; seçili olan işaretli.
unsafe fn pick_language(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let now = crate::i18n::lang();
    for (i, l) in crate::i18n::ALL.iter().enumerate() {
        let flags = if *l == now { MF_STRING | MF_CHECKED } else { MF_STRING };
        let _ = AppendMenuW(menu, flags, i + 1, PCWSTR(util::wide(l.name()).as_ptr()));
    }
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None).0;
    let _ = DestroyMenu(menu);
    if let Some(l) = (picked as usize).checked_sub(1).and_then(|i| crate::i18n::ALL.get(i)) {
        crate::i18n::set_lang(*l);
        taskbar::refresh();
    }
}

thread_local! {
    /// Bir güncelleme indirildi; uygulama kullanılmıyorken uygulanacak.
    static UPDATE_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Başarısız kurulum denemesi sayısı ve sonuncusunun anı.
    static UPDATE_RETRY: std::cell::Cell<(u32, Option<std::time::Instant>)> = const { std::cell::Cell::new((0, None)) };
}

/// Ayarlar penceresinden ya da menüden: hemen denetler.
pub fn check_updates() {
    if let Some(hwnd) = with(|h| h.hwnd) {
        update::check_now(hwnd);
        changed(hwnd);
    }
}

/// Kullanıcı "Yükle" dedi: indirilmiş sürüm hemen kurulur, uygulama yeniden başlar.
fn install_update() {
    UPDATE_PENDING.with(|p| p.set(false));
    if update::apply() {
        taskbar::quit();
    } else {
        // "Yükle" düğmesi takılı kalmasın: yeniden denetlenebilir.
        update::mark_failed();
    }
}

/// İndirilmiş güncelleme, hiçbir pencere açık değilken (Mac, Ayna) uygulanır;
/// uygulama yeni sürümle yeniden başlar.
fn apply_update_when_idle() {
    if !UPDATE_PENDING.with(|p| p.get()) {
        return;
    }
    unsafe {
        let visible = |class: PCWSTR| {
            FindWindowW(class, PCWSTR::null()).is_ok_and(|h| IsWindowVisible(h).as_bool())
        };
        if visible(crate::macview::CLASS) || visible(CLASS) {
            return;
        }
        // Pencere gizli olsa da süren iş kesilmez: ses, kayıt, dosya aktarımı.
        if macview::busy() || crate::wincap::busy() || crate::transfer::active() {
            return;
        }
        // Başarısız deneme bir dakika sonra yinelenir; üçüncüden sonra yeniden denetlenir.
        if UPDATE_RETRY.with(|r| r.get().1.is_some_and(|t: std::time::Instant| t.elapsed().as_secs() < 60)) {
            return;
        }
        let tries = UPDATE_RETRY.with(|r| {
            let n = r.get().0 + 1;
            r.set((n, Some(std::time::Instant::now())));
            n
        });
        let done = update::apply();
        if done || tries >= 3 {
            UPDATE_PENDING.with(|p| p.set(false));
            UPDATE_RETRY.with(|r| r.set((0, None)));
        }
        if !done && tries >= 3 {
            update::mark_failed();
        }
        if done {
            // Yeni sürüm bu süreç kapanınca açılır.
            taskbar::quit();
        }
    }
}

/// Metni panoya yazar (bu bilgisayarın kodu).
fn copy_text(owner: HWND, text: &str) -> bool {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    let wide = util::wide(text);
    unsafe {
        if OpenClipboard(owner).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut ok = false;
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                let _ = GlobalUnlock(mem);
                // CF_UNICODETEXT = 13; başarıda bellek panonundur.
                ok = SetClipboardData(13, HANDLE(mem.0)).is_ok();
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

/// Windows'ta animasyonlar açık mı (Erişilebilirlik > Görsel efektler).
fn animations() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut BOOL as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    on.as_bool()
}

/// Yumuşak ışık lekesi.
struct Lamp {
    x: f32,
    y: f32,
    r: f32,
    rgb: [f32; 3],
    /// Yüzeye ve kenarlara düşen pay.
    fill: f32,
    edge: f32,
    /// Yalnız bu bölgede (piksel).
    within: RECT,
}

impl Lamp {
    fn area(&self) -> RECT {
        let w = &self.within;
        RECT {
            left: ((self.x - self.r) as i32).clamp(w.left, w.right),
            top: ((self.y - self.r) as i32).clamp(w.top, w.bottom),
            right: ((self.x + self.r).ceil() as i32).clamp(w.left, w.right),
            bottom: ((self.y + self.r).ceil() as i32).clamp(w.top, w.bottom),
        }
    }
}

/// Pikseli (BGRX) renge doğru `k` kadar çeker.
fn tint(px: u32, rgb: [f32; 3], k: f32) -> u32 {
    let mix = |shift: u32, v: f32| {
        let a = (px >> shift & 0xFF) as f32;
        ((a + (v * 255.0 - a) * k + 0.5) as u32).min(255) << shift
    };
    mix(16, rgb[0]) | mix(8, rgb[1]) | mix(0, rgb[2])
}

impl Hub {
    fn apply_theme(&mut self) {
        self.light = util::light_apps();
        self.fresh = false;
        let dark = BOOL::from(!self.light);
        unsafe {
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        }
    }

    fn rescale(&mut self, s: f32) {
        if (self.scale - s).abs() > 0.01 {
            self.fonts.delete();
            self.fonts = Fonts::new(s);
            self.scale = s;
            self.fresh = false;
        }
    }

    fn client(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        (width(&rc), height(&rc))
    }

    /// Parçaları durumdan yeniden kurar; görünen bir şey değiştiyse true.
    fn rebuild(&mut self) -> bool {
        self.info.view = self.client().1 as f32 / self.scale;
        let (els, bottom) = pages::build(&self.info);
        let changed = els != self.els || bottom != self.bottom;
        (self.els, self.bottom) = (els, bottom);
        self.scroll = self.scroll.min(scroll_limit(bottom, self.client().1, self.scale));
        changed
    }

    /// Sayfayı değiştirir; geçiş canlandırılacaksa true.
    fn go(&mut self, page: Page) -> bool {
        let same = self.info.page() == page && self.info.query.is_empty();
        self.info.page = Some(page);
        self.info.query.clear();
        if same {
            return false;
        }
        self.scroll = 0.0;
        self.rebuild();
        self.fresh = false;
        let visible = unsafe { IsWindowVisible(self.hwnd).as_bool() };
        if visible && !self.base.is_empty() && animations() {
            self.sweep = Some((self.base.clone(), Instant::now()));
            return true;
        }
        false
    }

    /// Parçanın pencere pikselindeki yeri.
    fn place(&self, e: &El) -> [f32; 4] {
        let s = self.scale;
        let dy = if e.body { (self.scroll * s).round() } else { 0.0 };
        [e.b[0] * s, e.b[1] * s - dy, e.b[2] * s, e.b[3] * s - dy]
    }

    fn control_at(&self, (x, y): (i32, i32)) -> Option<Spot> {
        let s = self.scale;
        // Başlığın altına kaymış parçalar tıklanmaz.
        let body = x as f32 >= RAIL * s && y as f32 >= HEAD * s;
        // Satırın düğmeleri satır zemininden sonra gelir: sondan aranır.
        self.els.iter().rev().filter(|e| e.ctl.is_some() && (body || !e.body)).find(|e| hit(&self.place(e), x, y)).and_then(El::spot)
    }

    /// Işık fareyi izler; üstüne gelinen değiştiyse yalnız o parçalar çizilir.
    fn mouse_move(&mut self, (x, y): (i32, i32)) {
        if !self.tracking {
            self.tracking = true;
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
        }
        self.mouse = Some((x as f32, y as f32));
        let over = self.control_at((x, y));
        let was = std::mem::replace(&mut self.hover, over);
        if was != over {
            self.patch([was, over]);
        }
        if self.fresh && self.sweep.is_none() {
            self.relight();
        }
    }

    fn scroll_by(&mut self, by: f32) -> bool {
        let limit = scroll_limit(self.bottom, self.client().1, self.scale);
        let after = (self.scroll + by).clamp(0.0, limit);
        std::mem::replace(&mut self.scroll, after) != after
    }

    /// Yazılan harf aramaya eklenir; bir şey değiştiyse true.
    fn typed(&mut self, ch: Option<char>) -> bool {
        match ch {
            Some('\u{8}') => {
                if self.info.query.pop().is_none() {
                    return false;
                }
            }
            // Boşluk seçili denetimi çalıştırdı.
            Some(' ') if self.focus.is_some_and(|f| f.0 != Ctl::Search) || self.info.query.is_empty() => return false,
            Some(c) if !c.is_control() && self.info.query.chars().count() < MAX_QUERY => self.info.query.push(c),
            _ => return false,
        }
        self.focus = None;
        self.scroll = 0.0;
        self.rebuild();
        true
    }

    /// Enter (ya da boşluk): seçili denetimin işi. Seçim yokken ya da arama kutusundayken Enter yalnız ilk sonucu
    /// seçer; görmeden bir ayar değişmesin. Seçimi uzaktaki yaptıysa buradaki basış onu çalıştırmaz, seçimi kaldırır.
    fn enter(&mut self, enter: bool, remote: bool) -> Option<Ctl> {
        match self.focus {
            Some((ctl, _)) if ctl != Ctl::Search => {
                if self.planted && !remote {
                    (self.focus, self.planted) = (None, false);
                    return None;
                }
                Some(ctl)
            }
            _ if enter && !self.info.query.trim().is_empty() => {
                self.focus = self.els.iter().filter(|e| e.body).find_map(El::spot);
                self.planted = remote;
                None
            }
            _ => None,
        }
    }

    /// Klavyeyle bir sonraki (öncekine `back`) denetime geçer ve onu görünür yere kaydırır.
    fn move_focus(&mut self, back: bool) {
        let all: Vec<&El> = self.els.iter().filter(|e| e.spot().is_some()).collect();
        if all.is_empty() {
            return;
        }
        let n = all.len();
        let next = match self.focus.and_then(|f| all.iter().position(|e| e.spot() == Some(f))) {
            None if back => n - 1,
            None => 0,
            Some(i) => (i + if back { n - 1 } else { 1 }) % n,
        };
        let (spot, b, body) = (all[next].spot(), all[next].b, all[next].body);
        self.focus = spot;
        if body {
            let view = self.client().1 as f32 / self.scale;
            let (low, high) = (b[3] + 16.0 - view, b[1] - HEAD - 16.0);
            let want = self.scroll.clamp(low.min(high), high.max(low));
            self.scroll = want.clamp(0.0, scroll_limit(self.bottom, self.client().1, self.scale));
        }
    }

    // --- Çizim

    unsafe fn paint(&mut self) {
        let (w, h) = self.client();
        if w <= 0 || h <= 0 {
            return;
        }
        if !self.fresh || self.base.len() != (w * h) as usize {
            self.render(w, h);
        }
        self.present(RECT { left: 0, top: 0, right: w, bottom: h });
        self.lit = self.lamps().iter().map(Lamp::area).collect();
        let _ = ValidateRect(self.hwnd, None);
    }

    /// Sayfayı piksele döker.
    unsafe fn render(&mut self, w: i32, h: i32) {
        self.scroll = self.scroll.min(scroll_limit(self.bottom, h, self.scale));
        let (base, edges) = self.render_region(RECT { left: 0, top: 0, right: w, bottom: h }, h);
        self.base = base;
        self.edges = Some(edges);
        self.fresh = true;
    }

    /// Pencerenin bir bölgesi: pikselleri ve ışığın değeceği kenarlar. `view_h` pencerenin boyu.
    unsafe fn render_region(&self, r: RECT, view_h: i32) -> (Vec<u32>, Edges) {
        let s = self.scale;
        let (w, h) = (width(&r), height(&r));
        let (ox, oy) = (r.left as f32, r.top as f32);
        let p = palette(self.light);
        let (rail, head) = ((RAIL * s) as i32, (HEAD * s) as i32);
        let mut c = Canvas::new(w as usize, h as usize);
        let mut edges = Edges::new(w as usize, h as usize, rail - r.left, head - r.top);
        c.fill_background(p.bg, 1.0);
        let touch = |e: &El| Touch {
            hover: e.spot().is_some() && e.spot() == self.hover,
            pressed: e.spot().is_some() && e.spot() == self.pressed,
            focus: e.spot().is_some() && e.spot() == self.focus,
        };
        // Bölgeye değen parçalar, bölgenin kendi ölçüsünde (seçim çerçevesi kutudan biraz taşar).
        let margin = 6.0 * s;
        let els: Vec<(&El, [f32; 4])> = self
            .els
            .iter()
            .map(|e| (e, self.place(e)))
            .map(|(e, b)| (e, [b[0] - ox, b[1] - oy, b[2] - ox, b[3] - oy]))
            .filter(|(_, b)| b[2] > -margin && b[0] < w as f32 + margin && b[3] > -margin && b[1] < h as f32 + margin)
            .collect();
        for (e, b) in els.iter().filter(|(e, _)| e.body) {
            pages::draw(e, *b, &mut c, &mut edges, &p, s, touch(e));
        }
        // Menü ve başlık kayan gövdenin üstünü örter.
        c.draw_in([0.0, 0.0, w as f32, (head - r.top) as f32], p.bg, 1.0, |_, _| 1.0);
        c.draw_in([0.0, 0.0, (rail - r.left) as f32, h as f32], p.bg, 1.0, |_, _| 1.0);
        for (e, b) in els.iter().filter(|(e, _)| !e.body) {
            pages::draw(e, *b, &mut c, &mut edges, &p, s, touch(e));
        }
        let limit = scroll_limit(self.bottom, view_h, s);
        if limit > 0.0 {
            let (wf, hf) = (W * s, view_h as f32);
            let track = (hf - HEAD * s - 8.0 * s).max(24.0 * s);
            let len = (track * (hf / s - HEAD) / (self.bottom - HEAD)).clamp(24.0 * s, track);
            let y0 = HEAD * s + 4.0 * s + (track - len) * (self.scroll / limit).clamp(0.0, 1.0);
            card_bg_alpha(&mut c, [wf - 8.0 * s - ox, y0 - oy, wf - 5.0 * s - ox, y0 + len - oy], p.secondary, 1.5 * s, 0.6);
        }
        let base = raster(w, h, &c, |mem| {
            for body in [true, false] {
                let saved = SaveDC(mem);
                if body {
                    IntersectClipRect(mem, rail - r.left, head - r.top, w, h);
                }
                for (e, b) in els.iter().filter(|(e, _)| e.body == body) {
                    pages::write(e, *b, mem, &self.fonts, &p, s, touch(e));
                }
                let _ = RestoreDC(mem, saved);
            }
        });
        (base, edges)
    }

    /// Üstüne gelinen ya da basılan değişti: yalnız bu denetimlerin bölgeleri yeniden çizilir.
    fn patch(&mut self, spots: [Option<Spot>; 2]) {
        let (w, h) = self.client();
        if !self.fresh || self.sweep.is_some() || self.base.len() != (w * h) as usize {
            self.fresh = false;
            invalidate(self.hwnd);
            return;
        }
        let areas: Vec<RECT> = self
            .els
            .iter()
            .filter(|e| e.spot().is_some() && spots.contains(&e.spot()))
            .map(|e| {
                let (b, m) = (to_rect(&self.place(e)), (6.0 * self.scale) as i32);
                RECT { left: (b.left - m).max(0), top: (b.top - m).max(0), right: (b.right + m).min(w), bottom: (b.bottom + m).min(h) }
            })
            .filter(|r| r.left < r.right && r.top < r.bottom)
            .collect();
        for r in areas {
            let (px, part) = unsafe { self.render_region(r, h) };
            let cols = width(&r) as usize;
            // Bellek yetmediyse bölge boş gelir: sonra baştan çizilir.
            if px.len() != part.px.len() {
                self.fresh = false;
                continue;
            }
            for y in 0..height(&r) as usize {
                let (to, from) = ((r.top as usize + y) * w as usize + r.left as usize, y * cols);
                self.base[to..to + cols].copy_from_slice(&px[from..from + cols]);
                if let Some(e) = &mut self.edges {
                    e.px[to..to + cols].copy_from_slice(&part.px[from..from + cols]);
                }
            }
            unsafe { self.present(r) };
        }
    }

    /// Farenin ışığı; aynanın üstündeyken karşı yüzde eşi belirir.
    fn lamps(&self) -> Vec<Lamp> {
        let Some((x, y)) = self.mouse else { return Vec::new() };
        let s = self.scale;
        let (w, h) = self.client();
        let p = palette(self.light);
        let all = RECT { left: 0, top: 0, right: w, bottom: h };
        let mut out = vec![Lamp { x, y, r: REACH * s, rgb: p.lamp, fill: if self.light { 0.05 } else { 0.035 }, edge: 0.85, within: all }];
        let stage = self.els.iter().find(|e| matches!(e.kind, Kind::Stage { .. })).map(|e| self.place(e));
        if let Some(b) = stage.filter(|b| hit(b, x as i32, y as i32) && y >= HEAD * s) {
            let inset = 2.0 * s;
            let within = to_rect(&[b[0] + inset, (b[1] + inset).max(HEAD * s), b[2] - inset, (b[3] - inset).max(HEAD * s)]);
            let mid = (b[0] + b[2]) / 2.0;
            let other = 2.0 * mid - x;
            out[0].fill = 0.10;
            out.push(Lamp { x: other, y, r: REACH * s * 0.8, rgb: if other < mid { p.accent } else { p.mac }, fill: 0.26, edge: 0.4, within });
        }
        out
    }

    /// Fare gezindi: yalnız eski ve yeni ışık bölgeleri yeniden basılır.
    fn relight(&mut self) {
        let now: Vec<RECT> = self.lamps().iter().map(Lamp::area).collect();
        let old = std::mem::replace(&mut self.lit, now.clone());
        for (i, r) in now.iter().enumerate() {
            // Eski ve yeni yer tek seferde: arada eski ışık görünmesin.
            let r = old.get(i).map_or(*r, |o| RECT { left: r.left.min(o.left), top: r.top.min(o.top), right: r.right.max(o.right), bottom: r.bottom.max(o.bottom) });
            unsafe { self.present(r) };
        }
        for r in old.iter().skip(now.len()) {
            unsafe { self.present(*r) };
        }
    }

    /// Bölgeyi ışığıyla (ve süren sayfa geçişiyle) pencereye basar.
    unsafe fn present(&self, r: RECT) {
        let (w, h) = self.client();
        let (x0, y0, x1, y1) = (r.left.max(0), r.top.max(0), r.right.min(w), r.bottom.min(h));
        if x0 >= x1 || y0 >= y1 || self.base.len() != (w * h) as usize {
            return;
        }
        let px = self.compose(w, x0, y0, x1, y1);
        let dc = GetDC(self.hwnd);
        put(dc, x0, y0, x1 - x0, y1 - y0, &px);
        ReleaseDC(self.hwnd, dc);
        #[cfg(test)]
        if (x0, y0, x1, y1) == (0, 0, w, h) {
            shots::take(w, h, &px);
        }
    }

    fn compose(&self, w: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<u32> {
        let s = self.scale;
        let cols = (x1 - x0) as usize;
        let mut out = Vec::with_capacity(cols * (y1 - y0) as usize);
        for y in y0..y1 {
            let at = (y * w + x0) as usize;
            out.extend_from_slice(&self.base[at..at + cols]);
        }
        // Süpürme: ışık çizgisinin sağında hâlâ eski sayfa.
        if let Some((old, start)) = self.sweep.as_ref().filter(|(old, _)| old.len() == self.base.len()) {
            let k = (start.elapsed().as_secs_f32() * 1000.0 / SWEEP_MS).clamp(0.0, 1.0);
            let k = 1.0 - (1.0 - k).powi(3);
            let left = RAIL * s;
            let reach = 70.0 * s;
            let edge = left + (w as f32 - left + reach) * k;
            let lamp = palette(self.light).lamp;
            for y in y0..y1 {
                let row = ((y - y0) as usize) * cols;
                for x in x0.max(left as i32)..x1 {
                    let i = row + (x - x0) as usize;
                    if x as f32 >= edge {
                        out[i] = old[(y * w + x) as usize];
                    }
                    let d = (x as f32 - edge).abs() / reach;
                    if d < 1.0 {
                        out[i] = tint(out[i], lamp, (1.0 - d).powi(3) * 0.5);
                    }
                }
            }
        }
        let Some(edges) = &self.edges else { return out };
        for lamp in self.lamps() {
            let a = lamp.area();
            for y in a.top.max(y0)..a.bottom.min(y1) {
                for x in a.left.max(x0)..a.right.min(x1) {
                    let (dx, dy) = (x as f32 + 0.5 - lamp.x, y as f32 + 0.5 - lamp.y);
                    let d = (dx * dx + dy * dy).sqrt() / lamp.r;
                    if d >= 1.0 {
                        continue;
                    }
                    let line = f32::from(edges.px[y as usize * edges.w + x as usize]) / 255.0;
                    let i = ((y - y0) as usize) * cols + (x - x0) as usize;
                    out[i] = tint(out[i], lamp.rgb, (1.0 - d) * (1.0 - d) * (lamp.fill + lamp.edge * line).min(1.0));
                }
            }
        }
        out
    }

    /// Geçişin bir adımı; bittiyse false.
    fn sweep_step(&mut self) -> bool {
        let going = self.sweep.as_ref().is_some_and(|(_, start)| start.elapsed().as_secs_f32() * 1000.0 < SWEEP_MS);
        if !going {
            self.sweep = None;
        }
        if self.fresh {
            let (w, h) = self.client();
            unsafe { self.present(RECT { left: (RAIL * self.scale) as i32, top: 0, right: w, bottom: h }) };
        }
        going
    }
}

/// Galeri: sayfayı örnek durumla çizer; `mouse` ışığın yeri (mantıksal piksel).
#[cfg(test)]
pub(crate) fn sample(hwnd: HWND, page: Page, full: bool, query: &str, mouse: Option<(f32, f32)>) {
    unsafe {
        let s = std::env::var("AYNA_OLCEK").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
        with(|h| {
            h.rescale(s);
            h.info = Info { page: Some(page), query: query.into(), ..pages::tests::info(full) };
            h.rebuild();
            h.scroll = 0.0;
            h.apply_theme();
            h.mouse = mouse.map(|(x, y)| (x * s, y * s));
            h.hover = h.mouse.and_then(|(x, y)| h.control_at((x as i32, y as i32)));
        });
        let _ = SetWindowPos(hwnd, HWND::default(), 0, 0, (W * s).round() as i32, (pages::H * s).round() as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
        with(|h| {
            h.rebuild();
            h.fresh = false;
            let start = Instant::now();
            h.paint();
            let full = start.elapsed();
            let start = Instant::now();
            h.relight();
            let light = start.elapsed();
            // Parça parça çizim, baştan çizilenle aynı olmalı.
            let all: Vec<Spot> = h.els.iter().filter_map(El::spot).collect();
            let shown = h.hover;
            let start = Instant::now();
            for c in &all {
                let was = h.hover.replace(*c);
                h.patch([was, Some(*c)]);
            }
            let each = start.elapsed() / all.len().max(1) as u32;
            let was = std::mem::replace(&mut h.hover, shown);
            h.patch([was, shown]);
            let (patched, edges) = (h.base.clone(), h.edges.as_ref().map(|e| e.px.clone()));
            h.fresh = false;
            h.paint();
            // Yumuşatılmış kenarlar bölge başlangıcına göre yuvarlanır: renk en çok birkaç basamak oynar.
            let channels = |p: u32| [p >> 16 & 0xFF, p >> 8 & 0xFF, p & 0xFF];
            let off = patched.iter().zip(&h.base).map(|(a, b)| channels(*a).iter().zip(channels(*b)).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0));
            let (worst, count) = off.fold((0, 0), |(m, n), d| (m.max(d), n + usize::from(d > 0)));
            assert!(worst <= 2, "{page:?}: parça çizimi tam çizimden farklı (en çok {worst}, {count} piksel)");
            let gap = edges.iter().flatten().zip(h.edges.iter().flat_map(|e| &e.px)).map(|(a, b)| a.abs_diff(*b)).max();
            assert!(gap <= Some(2), "{page:?}: kenarlar farklı ({gap:?})");
            let ms = |d: std::time::Duration| d.as_secs_f32() * 1000.0;
            // Uzaktan yapılan seçimi buradaki Enter çalıştırmaz; buradan yapılanı çalıştırır.
            h.focus = Some((Ctl::Go(Page::Mac), 0));
            h.planted = true;
            assert_eq!((h.enter(true, false), h.focus), (None, None));
            h.focus = Some((Ctl::Go(Page::Mac), 0));
            assert_eq!(h.enter(true, false), Some(Ctl::Go(Page::Mac)));
            // Tab her denetime bir kez uğrayıp başa döner.
            h.focus = None;
            let mut seen = Vec::new();
            for _ in &all {
                h.move_focus(false);
                seen.extend(h.focus.filter(|f| !seen.contains(f)));
            }
            assert_eq!(seen.len(), all.len(), "{page:?}: Tab bazı denetimlere uğramıyor");
            // Aramada Enter önce yalnız seçer.
            h.focus = None;
            assert_eq!(h.enter(true, false), None);
            h.focus = None;
            println!("{page:?}: çizim {:.1} ms, ışık {:.1} ms, üstüne gelme {:.1} ms", ms(full), ms(light), ms(each));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pencere çalışma alanını hiç aşmaz; her sayfanın sonu kaydırarak görülebilir.
    #[test]
    fn settings_fit_small_screens() {
        // (ekran, ölçek, eni, fiziksel çalışma alanı: ekran − görev çubuğu 48 mantıksal px)
        for (name, s, wide, work) in [("1366×768 %100", 1.0f32, 1366, 768 - 48), ("1366×768 %125", 1.25, 1366, 768 - 60), ("1920×1080 %150", 1.5, 1920, 1080 - 72), ("1280×800 %150", 1.5, 1280, 800 - 72)] {
            let s = fit_scale(s, wide);
            assert!((W * s) as i32 <= wide, "{name}");
            let h = window_height(work, s);
            assert!(h <= work, "{name}");
            for page in Page::ALL {
                let (_, bottom) = pages::build(&Info { page: Some(page), ..pages::tests::info(true) });
                let limit = scroll_limit(bottom, h, s);
                assert!(bottom - limit <= h as f32 / s + 0.5, "{name} {page:?}: sayfanın sonu görülemiyor");
            }
        }
        assert_eq!(scroll_limit(500.0, 600, 1.0), 0.0);
    }

    #[test]
    fn light_only_touches_the_pixels_it_covers() {
        assert_eq!(tint(0x0010_2030, [1.0, 1.0, 1.0], 0.0), 0x0010_2030);
        assert_eq!(tint(0x0010_2030, [1.0, 1.0, 1.0], 1.0), 0x00FF_FFFF);
        let within = RECT { left: 10, top: 10, right: 50, bottom: 50 };
        let lamp = Lamp { x: 12.0, y: 30.0, r: 100.0, rgb: [1.0; 3], fill: 0.1, edge: 0.1, within };
        assert_eq!(lamp.area(), within);
    }

    #[test]
    fn empty_text_is_safe() {
        unsafe {
            let dc = CreateCompatibleDC(HDC::default());
            text(dc, HFONT::default(), [0.0; 3], "", [0.0, 0.0, 10.0, 10.0], DT_LEFT);
            let _ = DeleteDC(dc);
        }
    }
}
