//! Mac penceresi: görev çubuğundaki Mac ikonunun tam üstünde, sağa doğru açılan çerçevesiz,
//! yuvarlak köşeli yatay bir pencere (yan yatmış telefon/tablet gibi).
//!
//! Bağlı değilken içinde kod yazma ekranı; ilk eşleşmede Mac'te onay beklenirken iki ekranda aynı
//! görünmesi gereken 6 haneli doğrulama kodu; bağlıyken Mac'in görüntüsü. Fare ve klavye Mac'e
//! gider. Pencere gizlenince bağlantı açık kalır (yalnız görüntü durur); koparsa kendiliğinden
//! yeniden bağlanır. Mac ikonuna sağ tık boyut penceresini açar.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, IsWindowEnabled, RegisterHotKey, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent,
    UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICE_FLAGS,
    RAWINPUTHEADER, RIDEV_REMOVE, RID_INPUT, RIM_TYPEMOUSE,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::actions;
use crate::appview;
use crate::auto;
use crate::clipboard;
use crate::control;
use crate::dragout;
use crate::features::{self, Feature};
use crate::frame;
use crate::i18n::{t, tf};
use crate::ghost;
use crate::history;
use crate::gst::{self, Player};
use crate::toast;
use crate::hub::{self, card_bg, card_bg_alpha, colorref, hit, palette, point, slider, text, to_rect, Fonts};
use crate::launcher;
use crate::mac::{self, Mac, State};
use crate::macextra::{self, Power};
use crate::macscreens;
use crate::overlay;
use crate::taskbar::{self, draw_mac, Canvas, Device, WM_APP_DISCONNECT, WM_APP_PLACE, WM_APP_SHOW, WM_APP_TOGGLE};
use crate::tray;
use crate::util::{self, height, width};
use crate::wol;

pub const CLASS: PCWSTR = w!("iPhoneAyna.Mac");
pub const VIDEO_CLASS: PCWSTR = w!("iPhoneAyna.MacGoruntu");
const SIZER_CLASS: PCWSTR = w!("iPhoneAyna.MacBoyut");
/// Mac ikonuna sağ tık: boyut penceresi.
pub const WM_APP_SIZER: u32 = WM_APP + 25;
/// Kod alanında Enter.
const WM_APP_GO: u32 = WM_APP + 26;
/// Uygulamanın içinden açılış (Ayarlar düğmesi): ikon tıklaması değil, hep asıl pencere.
const WM_APP_OPEN: u32 = WM_APP + 34;
const TIMER_TICK: usize = 1;
/// Pano başka bir uygulamada açıktı: okuma biraz sonra yeniden denenir.
const TIMER_CLIP: usize = 4;
/// WM_APP_LOCK wParam: kilit ipucunu göster.
const LOCK_HINT: usize = 1;
const EDIT_ID: usize = 100;

const ENABLED_SETTING: PCWSTR = w!("MacAcik");
const SIZE_SETTING: PCWSTR = w!("MacBoyutYuzde");
const SIZE_DEFAULT: u32 = 70;
const SIZE_MIN: u32 = 30;
const SIZE_MAX: u32 = 100;
/// Ekran boyutu gelene dek kullanılan oran (Mac ekranları çoğunlukla 16:10).
const DEFAULT_ASPECT: f32 = 16.0 / 10.0;
/// Çalışma alanı kenar boşluğu (96 DPI'da piksel).
const MARGIN: f32 = 10.0;

/// Pencerenin görünüşü.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// Görev çubuğu ikonunun üstünde.
    Normal,
    /// Monitörün tamamı.
    Full,
    /// Sağ altta küçük, hep üstte.
    Mini,
}

/// Mini pencerenin eni (96 DPI'da piksel).
const MINI_W: f32 = 440.0;

/// Uykudan uyandırma: bu süre boyunca her bağlanma denemesinde uyandırma paketi de gider.
const WAKE_FOR: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ctl {
    Button,
    /// İlk eşleşmede "Kodlar aynı".
    Yes,
}

struct View {
    hwnd: HWND,
    video: HWND,
    edit: HWND,
    mac: Mac,
    scale: f32,
    fonts: Fonts,
    hover: Option<Ctl>,
    pressed: Option<Ctl>,
    tracking: bool,
    painted: Option<State>,
    /// Kullanıcı bağlantıyı kendisi kesti: kendiliğinden yeniden bağlanılmaz.
    user_closed: bool,
    reconnect_at: Option<Instant>,
    backoff: Duration,
    /// Basılı fare düğmeleri (bit 0 sol, 1 sağ, 2 orta) ve tuşlar (Mac kodu): odak gidince bırakılır.
    buttons: u8,
    keys: Vec<u16>,
    /// AltGr'nin önündeki sahte sol Ctrl yutuldu; bırakılışı da yutulacak.
    fake_ctrl: bool,
    was_connected: bool,
    /// İlk eşleşmede kullanıcı doğrulama kodunu onayladı.
    decided: bool,
    /// Son fare konumu (0..65535): odak giderken düğme bu noktada bırakılır.
    last_pos: (u16, u16),
    /// Zamanlayıcının en son gördüğü durum (pencere gizliyken de değişim anlaşılsın).
    seen: Option<State>,
    /// Basılı fareyle pencere dışına çıkıldı, Mac'e "dosya sürükleniyor mu?" soruldu.
    drag_queried: bool,
    /// Mac'ten sürüklenen dosyalar alınıyor; fare bırakılana dek Mac'e fare iletilmez.
    dragging_out: bool,
    /// Mac imlecinin şekli, penceredeki görüntü ölçeğinde (görüntüde imleç çizilmez).
    mac_cursor: HCURSOR,
    /// Mac'e en son bildirilen sürükleme önizleme yeri (aynısı yinelenmez).
    last_hover: Option<(u16, u16)>,
    /// Mac'ten çıkarılan dosya yeniden Mac penceresine bırakıldı: inen dosyalar kaydedilmez.
    drag_cancelled: bool,
    /// Mac'e "sürükleniyor mu" soruldu ama yanıt gelmeden fare Mac penceresinde bırakıldı (dosya
    /// Mac'te bırakıldı): gelen liste yok sayılır.
    released_inside: bool,
    /// Fare kilidi devrede: imleç pencereye hapsedilip gizlendi, ham hareket göreli gider.
    lock_on: bool,
    /// Kullanıcı kilidi geçiş tuşuyla bıraktı: pencereye tıklayana dek yeniden kilitlenmez.
    lock_override: bool,
    /// Kilit ipucu bu oturumda gösterildi.
    lock_hint_shown: bool,
    /// Pano: Mac'ten en son alınan içeriğin özeti (bir pano yöneticisi aynısını yeniden yazarsa geri
    /// gönderilmez), onu yazdığımız değişikliğin sıra numarası ve meşgul panoda kalan deneme sayısı.
    clip_digest: u64,
    clip_written: u32,
    clip_retries: u8,
    /// Mac'e en son bildirilen ana görüntü duraklatma durumu (bağlantı başına).
    stream_paused: Option<bool>,
    look: Look,
    /// Tam ekranın açıldığı monitör.
    full_on: RECT,
    /// Bu ana dek uyuyan Mac uyandırılmaya çalışılır.
    wake_until: Option<Instant>,
    /// Bu bilgisayar uyurken Mac'i de biz uyuttuk: uyanınca o da uyandırılır.
    slept_together: bool,
    /// Görüntü hattının hata denetimi (art arda kurulup durmasın).
    players_checked: Instant,
    playing_since: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<Option<View>> = const { RefCell::new(None) };
    static HWND_CELL: Cell<isize> = const { Cell::new(0) };
    static EDIT_PREV: Cell<isize> = const { Cell::new(0) };
    static EDIT_BRUSH: Cell<isize> = const { Cell::new(0) };
    static SIZER: RefCell<Option<Sizer>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut View) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

/// Windows'ta bir şey kopyalandı: bağlıysa Mac'e gider, açıksa pano geçmişine girer. Pano okuma mesaj
/// pompalayabilir: durum ödünç alınmadan yapılır.
fn clipboard_changed(hwnd: HWND) {
    let share = clipboard::enabled();
    if !share && !Feature::History.on() {
        // Paylaşım yeniden açılınca eski dosyalar önerilmesin.
        with(|v| v.mac.offer_files(Vec::new()));
        return;
    }
    let seq = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
    let Some((written, connected)) = with(|v| (v.clip_written, v.mac.connected())) else { return };
    if seq == written {
        return;
    }
    let read = clipboard::read();
    if matches!(read, clipboard::Read::Busy) {
        let retry = with(|v| {
            let left = v.clip_retries;
            v.clip_retries = left.saturating_sub(1);
            left > 0
        });
        if retry.unwrap_or(false) {
            unsafe {
                SetTimer(hwnd, TIMER_CLIP, 150, None);
            }
        }
        return;
    }
    // Daha yeni bir kopya var: Mac'te kopyalanan dosyalar artık beklenmez.
    mac::keep_for_clipboard(None);
    with(|v| v.mac.forget_copied());
    let clip = match read {
        clipboard::Read::Files(files) => {
            history::add(history::Entry::Files(files.clone()), false);
            with(|v| {
                v.clip_digest = 0;
                v.mac.offer_files(files);
            });
            return;
        }
        clipboard::Read::Clip(clip) => clip,
        _ => {
            with(|v| v.mac.offer_files(Vec::new()));
            return;
        }
    };
    let digest = clip.digest();
    let echo = with(|v| {
        v.mac.offer_files(Vec::new());
        v.clip_digest == digest
    });
    if echo != Some(false) {
        return;
    }
    history::add(history::Entry::Clip(clip.clone()), false);
    if !share || !connected {
        return;
    }
    with(|v| {
        // Yeni bir şey kopyalandı: sonra Mac'teki içerik yeniden kopyalanırsa o da gönderilebilsin.
        v.clip_digest = 0;
        let kind = clip.kind();
        let data = match clip {
            clipboard::Clip::Text(s) => s.into_bytes(),
            clipboard::Clip::Image(b) => b,
        };
        v.mac.send_clipboard(kind, data);
    });
}

/// Mac'te bir şey kopyalandı: Windows panosuna yazılır.
fn clipboard_received(hwnd: HWND) {
    let Some((kind, data)) = with(|v| v.mac.take_clipboard()).flatten() else { return };
    if !clipboard::enabled() {
        return;
    }
    let Some(clip) = clipboard::Clip::decode(kind, data) else { return };
    if let Some(seq) = clipboard::write(hwnd, &clip) {
        mac::keep_for_clipboard(None);
        with(|v| {
            v.clip_written = seq;
            v.clip_digest = clip.digest();
            v.mac.offer_files(Vec::new());
        });
        history::add(history::Entry::Clip(clip), true);
    }
}

/// Mac'te kopyalanan dosyalar geldi: Gezgin'de kopyalanmış gibi panoya girer.
fn files_copied(hwnd: HWND, files: Vec<std::path::PathBuf>) {
    let Some((_, bytes)) = with(|v| {
        let wanted = v.mac.copied();
        v.mac.forget_copied();
        wanted
    })
    .flatten() else {
        return;
    };
    if files.is_empty() {
        say(t("Mac'te kopyalanan dosyalar alınamadı.", "Could not receive the files copied on the Mac."));
        return;
    }
    if let Some(seq) = clipboard::write_files(hwnd, &files) {
        mac::keep_for_clipboard(files[0].parent().map(|p| p.to_path_buf()));
        with(|v| {
            v.clip_written = seq;
            v.clip_digest = 0;
            v.mac.offer_files(Vec::new());
        });
        if bytes > mac::SMALL_COPY {
            say(&tf("Mac'ten {} öğe hazır: Ctrl+V ile yapıştırın.", "{} items from the Mac are ready: press Ctrl+V.", &[&files.len()]));
        }
    }
}

/// Aranan dosya Mac'ten indi: İndirilenler'e kaydedilir.
fn downloaded(files: Vec<std::path::PathBuf>) {
    let dir = util::downloads_dir();
    let saved = files.iter().filter(|f| f.file_name().is_some_and(|n| util::move_path(f, &util::unique_in(&dir, n)))).count();
    let name = files.first().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if saved > 0 {
        say(&tf("İndirilenler'e kaydedildi: {}", "Saved to Downloads: {}", &[&name]));
    } else {
        say(t("Mac'ten dosyalar alınamadı.", "Could not receive files from the Mac."));
    }
}

/// Mac imlecinin şekli (ek ekran pencereleri de kullanır); yoksa geçersiz.
pub fn mac_cursor() -> HCURSOR {
    with(|v| v.mac.connected().then_some(v.mac_cursor)).flatten().unwrap_or_default()
}

/// Ana görüntü yalnız onu gösteren bir pencere açıkken akar: Mac penceresi ya da (aynı ekran kipinde)
/// bir ek pencere.
pub fn update_pause() {
    // Kayıt sürerken pencere gizli olsa da görüntü akar.
    let needed = unsafe { IsWindowVisible(main_hwnd()).as_bool() } || macscreens::mirror_visible() || recording();
    with(|v| {
        if v.mac.connected() && v.stream_paused != Some(!needed) {
            v.stream_paused = Some(!needed);
            v.mac.pause(!needed);
        }
    });
}

/// Özellikler penceresindeki anahtar: kaydedilir ve hemen uygulanır.
pub fn set_feature(f: Feature, on: bool) {
    f.set(on);
    match f {
        Feature::Clipboard => {
            with(|v| {
                v.mac.set_clipboard_enabled(on);
                v.mac.apply_features();
                v.mac.refresh_offer();
            });
        }
        Feature::ClipFiles => {
            with(|v| {
                v.mac.apply_features();
                v.mac.refresh_offer();
            });
        }
        Feature::History if !on => history::clear(),
        Feature::Replay => {
            with(|v| v.mac.reset_replay());
            update_pause();
        }
        Feature::Fps120 => {
            with(|v| v.mac.apply_quality());
        }
        Feature::KeySwitch => control::set_on(on),
        Feature::Hotkeys => {
            let taken = apply_hotkeys();
            if !taken.is_empty() {
                say(&tf("Başka bir uygulama kullanıyor: {}", "In use by another app: {}", &[&taken.join(", ")]));
            }
        }
        Feature::Audio if on => {
            // Ses isteniyor: menüden kapatılmış kalmasın.
            features::set_silent(false);
            with(|v| v.mac.apply_features());
        }
        Feature::Audio | Feature::MuteMac | Feature::Mic | Feature::Notify | Feature::Awake => {
            with(|v| v.mac.apply_features());
        }
        _ => {}
    }
}

/// Ctrl+Alt kısayolları (her uygulamada çalışır).
/// Başka bir uygulamanın tuttuğu kısayolları verir.
fn apply_hotkeys() -> Vec<&'static str> {
    let hwnd = main_hwnd();
    let on = Feature::Hotkeys.on();
    let mut taken = Vec::new();
    for (i, (action, key)) in actions::HOTKEYS.iter().enumerate() {
        unsafe {
            let _ = UnregisterHotKey(hwnd, i as i32 + 1);
            if on && RegisterHotKey(hwnd, i as i32 + 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, *key).is_err() {
                util::log(&format!("Kısayol başka bir uygulamada: {}", action.shortcut()));
                taken.push(action.shortcut());
            }
        }
    }
    taken
}

/// Mac penceresinin yanında (gizliyse ikonun üstünde) kısa bildirim.
pub fn say(note: &str) {
    toast::show(main_hwnd(), note);
}

/// Oyun fareyi kilitledi (imleç pencerede hapis ve gizli).
pub fn locked() -> bool {
    with(|v| v.lock_on).unwrap_or(false)
}

/// Fare kilidi açılır; pencereye tıklanana dek yeniden kilitlenmez.
pub fn release_lock() {
    with(|v| {
        v.lock_override = true;
        v.unlock_pointer();
    });
}

pub fn release_keys() {
    with(|v| v.release_input());
}

pub fn reclip() {
    with(|v| v.reclip());
}

/// Denetim tuşla Mac'e geçti.
pub fn entered() {
    with(|v| {
        v.lock_override = false;
        v.mac.prepare_paste();
        v.update_lock();
    });
}

/// Windows'un kendine ayırdığı bir kısayol (Win, Alt+Tab…) Mac'e iletilir.
pub fn forward_key(scan: u16, down: bool) {
    with(|v| v.key(scan, down));
}

pub fn recording() -> bool {
    with(|v| v.mac.extra().recording().is_some()).unwrap_or(false)
}

/// Mac'in bir penceresi açık ya da kayıt/aktarım sürüyor.
pub fn in_use() -> bool {
    let visible = |class: PCWSTR| unsafe { FindWindowW(class, PCWSTR::null()).is_ok_and(|h| IsWindowVisible(h).as_bool()) };
    let main = unsafe { IsWindowVisible(main_hwnd()).as_bool() };
    main
        || with(|v| v.mac.extra().recording().is_some() || v.mac.transferring()).unwrap_or(false)
        || macscreens::any_visible()
        || visible(appview::CLASS)
}

/// Kayıt ya da dosya aktarımı sürüyor.
pub fn working() -> bool {
    with(|v| v.mac.extra().recording().is_some() || v.mac.transferring()).unwrap_or(false)
}

/// Mac'ten ses geliyor (pencere kapalıyken müzik dinleniyor olabilir).
pub fn playing() -> bool {
    with(|v| v.mac.extra().playing()).unwrap_or(false)
}

/// Uygulama kapanıyor: süren kayıt dosyası tamamlanır.
pub fn shutdown() {
    control::leave(false);
    control::stop();
    if let Some(extra) = with(|v| v.mac.extra().clone()) {
        extra.shutdown();
    }
}

/// Pencere gizliyken de sürüp uygulamanın kendini güncellemesini bekleten işler.
pub fn busy() -> bool {
    let visible = |class: PCWSTR| unsafe { FindWindowW(class, PCWSTR::null()).is_ok_and(|h| IsWindowVisible(h).as_bool()) };
    with(|v| v.mac.connected() && (v.still_playing() || v.mac.extra().recording().is_some() || v.mac.transferring())).unwrap_or(false)
        || macscreens::any_visible()
        || visible(appview::CLASS)
}

/// Yeniden başlayan Mac'te oturum kendiliğinden açılıyor mu.
pub fn auto_login() -> bool {
    with(|v| v.mac.extra().status()).flatten().is_some_and(|s| s.auto_login)
}

pub fn screenshot() {
    with(|v| v.mac.screenshot());
}

pub fn toggle_recording() {
    let stopping = recording();
    let started = with(|v| v.mac.toggle_recording()).unwrap_or(false);
    update_pause();
    if !started && !stopping {
        say(t("Mac'in görüntüsü henüz hazır değil.", "The Mac's picture is not ready yet."));
    }
    if started {
        say(if Feature::Hotkeys.on() {
            t("Kayıt başladı. Bitirmek için Ctrl+Alt+R.", "Recording. Press Ctrl+Alt+R to stop.")
        } else {
            t("Kayıt başladı. Özellikler'den bitirilir.", "Recording. Stop it from Features.")
        });
    }
}

/// Güç komutu. Uyuyan ya da kapanan Mac'e kendiliğinden yeniden bağlanılmaz (bağlanma onu uyandırırdı).
pub fn power(what: Power) {
    let sent = with(|v| {
        let on = v.mac.connected();
        v.mac.power(what);
        on
    })
    .unwrap_or(false);
    if !sent {
        say(t("Mac bağlı değil; komut gönderilemedi.", "The Mac is not connected; the command was not sent."));
    }
    if sent && matches!(what, Power::Sleep | Power::ShutDown) {
        disconnect();
        let sleeping = what == Power::Sleep;
        with(|v| v.mac.fail(if sleeping { t("Mac uyutuldu.", "The Mac was put to sleep.") } else { t("Mac kapatılıyor.", "The Mac is shutting down.") }));
        refresh(main_hwnd());
    }
}

/// Uyuyan Mac'i uyandırır ve bağlanır.
pub fn wake() {
    if connected() {
        say(t("Mac zaten bağlı.", "The Mac is already connected."));
    } else if wol::known().is_empty() || !saved_code().is_some_and(|c| Mac::paired(&c)) {
        say(t("Uyandırmak için Mac'e önce bir kez bağlanılmış olmalı.", "Connect to the Mac once before it can be woken."));
    } else {
        with(|v| v.start_connecting(true));
        say(t("Mac uyandırılıyor…", "Waking the Mac…"));
    }
}

/// Bağlı değilse eşleşilmiş Mac'i uyandırıp bağlanmaya başlar; eşleşilmemişse false.
pub fn connect_and_wake() -> bool {
    if !saved_code().is_some_and(|c| Mac::paired(&c)) {
        return false;
    }
    with(|v| {
        if !v.mac.connected() {
            v.start_connecting(true);
        }
    });
    true
}

/// Son 30 saniyeyi MP4 olarak kaydeder.
pub fn save_replay() {
    if !Feature::Replay.on() {
        say(t("Önce Özellikler'den \"Son 30 saniyeyi hazır tut\"u açın.", "Turn on \"Keep the last 30 seconds\" in Features first."));
    } else if with(|v| v.mac.save_replay()) == Some(false) {
        say(t("Kaydedilecek görüntü yok: Mac penceresi açık olmalı.", "Nothing to save yet: the Mac window has to be open."));
    } else {
        say(t("Son 30 saniye kaydediliyor…", "Saving the last 30 seconds…"));
    }
}

/// Mac penceresini açar ya da gizler (kısayol).
pub fn toggle() {
    if !enabled() {
        open();
        return;
    }
    unsafe {
        let hwnd = main_hwnd();
        if IsWindowVisible(hwnd).as_bool() && (GetForegroundWindow() == hwnd || look() == Look::Mini) {
            hide(hwnd);
        } else {
            show(hwnd);
        }
    }
}

/// Mac görünmüyorsa penceresini açar, görünüyorsa öne getirir.
pub fn bring() {
    if !enabled() {
        open();
        return;
    }
    unsafe {
        let hwnd = main_hwnd();
        // Mini pencere zaten üstte: büyütülmez.
        if look() != Look::Mini || !IsWindowVisible(hwnd).as_bool() {
            show(hwnd);
        }
    }
}

pub fn look() -> Look {
    with(|v| v.look).unwrap_or(Look::Normal)
}

/// Tam ekran ya da mini görünüm; zaten öyleyse olağan görünüme döner.
pub fn toggle_look(want: Look) {
    if !enabled() {
        set_enabled(true);
    }
    unsafe {
        let hwnd = main_hwnd();
        let visible = IsWindowVisible(hwnd).as_bool();
        let next = if visible && look() == want { Look::Normal } else { want };
        if next == Look::Full {
            // Pencere neredeyse o monitörde; gizliyse imlecin olduğu monitörde.
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mon = if visible { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) } else { MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY) };
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut info);
            with(|v| v.full_on = info.rcMonitor);
        }
        set_look(hwnd, next);
        if next == Look::Mini {
            prepare();
            place(hwnd);
            // Çalışılan pencerenin odağı alınmaz.
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            update_mode(hwnd);
            taskbar::refresh();
        } else {
            show(hwnd);
        }
        if next == Look::Full {
            say(t("Tam ekrandan çıkmak için Ctrl+Alt+F.", "Press Ctrl+Alt+F to leave full screen."));
        }
    }
}

unsafe fn set_look(hwnd: HWND, next: Look) {
    if with(|v| std::mem::replace(&mut v.look, next)) == Some(next) {
        return;
    }
    let corner = if next == Look::Full { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
    let level = if next == Look::Mini { HWND_TOPMOST } else { HWND_NOTOPMOST };
    let _ = SetWindowPos(hwnd, level, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
}

/// Köşedeki gösterge: tam ekranda kare hızı ve gecikme, kayıtta süre.
fn update_overlay(hwnd: HWND) {
    let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
    let (text, recording) = with(|v| {
        let extra = v.mac.extra();
        let rec = extra.recording();
        let mut parts: Vec<String> = Vec::new();
        // Başka bir pencere öndeyken onun üstünde asılı kalmasın (mini pencere hep üsttedir).
        let front = v.look == Look::Mini || unsafe { GetForegroundWindow() } == hwnd;
        if !visible || !front || !v.mac.connected() {
            return (String::new(), false);
        }
        if let Some(d) = rec {
            parts.push(format!("{:02}:{:02}", d.as_secs() / 60, d.as_secs() % 60));
        }
        if v.look == Look::Full && Feature::Overlay.on() {
            use std::sync::atomic::Ordering::Relaxed;
            parts.push(format!("{} FPS", extra.fps.load(Relaxed)));
            parts.push(format!("{} ms", extra.rtt.load(Relaxed)));
        }
        (parts.join("  ·  "), rec.is_some())
    })
    .unwrap_or_default();
    overlay::update(hwnd, &text, recording);
}

unsafe fn extra_event(hwnd: HWND, what: usize) {
    match what {
        macextra::EV_APPS => launcher::apps_changed(),
        macextra::EV_NOTICE => {
            while let Some((title, body)) = with(|v| v.mac.extra().take_notice()).flatten() {
                // Oyun kipinde bildirimler oyunun üstüne çıkmaz.
                if !auto::game() {
                    tray::notify(&title, &body);
                }
            }
        }
        macextra::EV_SHOT => {
            let Some(shot) = with(|v| v.mac.extra().take_shot()).flatten() else { return };
            if let Some(seq) = shot.bmp.and_then(|b| clipboard::write(hwnd, &clipboard::Clip::Image(b))) {
                // Mac'in kendi görüntüsü Mac panosuna geri gönderilmez.
                with(|v| v.clip_written = seq);
            }
            toast::show(hwnd, &macextra::saved_text(true, &shot.file, false));
        }
        macextra::EV_MESSAGE => {
            while let Some(m) = with(|v| v.mac.extra().take_message()).flatten() {
                toast::show(hwnd, &m);
            }
            // Kayıt bitmiş olabilir: pencere gizliyse görüntü durur.
            update_pause();
        }
        _ => {}
    }
}

/// Bu bilgisayar uyuyor ya da uyandı (Birlikte uyu).
unsafe fn power_event(event: u32) {
    use windows::Win32::UI::WindowsAndMessaging::{PBT_APMRESUMESUSPEND, PBT_APMSUSPEND};
    if event == PBT_APMSUSPEND && Feature::SyncSleep.on() && connected() {
        power(Power::Sleep);
        with(|v| v.slept_together = true);
        // Komut ağ kapanmadan gitsin.
        std::thread::sleep(Duration::from_millis(150));
    } else if event == PBT_APMRESUMESUSPEND && with(|v| std::mem::take(&mut v.slept_together)) == Some(true) && Feature::SyncSleep.on() {
        with(|v| v.start_connecting(true));
    }
}

/// Windows oturumu bitiyor (kapanma, yeniden başlatma, oturum kapatma ya da güncelleme için kapatma).
fn session_end(flags: u32) {
    let on = Feature::OffSleep.on() && connected();
    let sleep = on && auto::powering_off(flags & (ENDSESSION_LOGOFF | ENDSESSION_CLOSEAPP) != 0);
    if on {
        util::log(&format!("Windows oturumu bitiyor ({flags:#x}): {}", if sleep { "Mac uyutuluyor." } else { "kapanma değil, Mac uyutulmadı." }));
    }
    if sleep {
        power(Power::Sleep);
    }
    shutdown();
    if sleep {
        // Komut uygulama kapanmadan gitsin.
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Bağlantıya erişim (Mac uygulama penceresi için).
pub fn with_mac<R>(f: impl FnOnce(&Mac) -> R) -> Option<R> {
    with(|v| f(&v.mac))
}

pub fn main_hwnd() -> HWND {
    HWND(HWND_CELL.with(|c| c.get()) as _)
}

pub fn enabled() -> bool {
    util::read_setting(ENABLED_SETTING) != Some(0)
}

/// Mac'i ana uygulamadan açar/kapatır: kapalıyken ikon kalkar, bağlantı kesilir.
pub fn set_enabled(on: bool) {
    util::write_setting(ENABLED_SETTING, u32::from(on));
    taskbar::set_enabled(Device::Mac, on);
    if !on {
        with(|v| v.unlock_pointer());
        disconnect();
        unsafe { hide(main_hwnd()) }
        hide_sizer();
    }
}

pub fn connected() -> bool {
    with(|v| v.mac.connected()).unwrap_or(false)
}

/// Ana uygulamada gösterilen kısa durum.
pub fn status() -> String {
    if !enabled() {
        return t("Kapalı", "Off").into();
    }
    with(|v| v.mac.state().text()).unwrap_or_default()
}

pub fn disconnect() {
    with(|v| {
        v.user_closed = true;
        v.reconnect_at = None;
        v.mac.close_app_window();
        v.mac.disconnect();
    });
    appview::sync();
    refresh(main_hwnd());
}

/// Mac penceresini açar (ana uygulamadaki düğme).
pub fn open() {
    if !enabled() {
        set_enabled(true);
    }
    unsafe {
        let _ = PostMessageW(main_hwnd(), WM_APP_OPEN, WPARAM(0), LPARAM(0));
    }
}

pub fn size_percent() -> u32 {
    util::read_setting(SIZE_SETTING).unwrap_or(SIZE_DEFAULT).clamp(SIZE_MIN, SIZE_MAX)
}

fn saved_code() -> Option<String> {
    util::read_text_setting(mac::CODE_SETTING).filter(|c| c.len() >= 6 && c.chars().all(|ch| ch.is_ascii_digit()))
}

pub fn create() -> Option<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            hIcon: taskbar::app_icon(32),
            hIconSm: taskbar::app_icon(16),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let vc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(def_proc),
            hInstance: instance,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: VIDEO_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&vc);

        // Sahipli pencerenin görev çubuğu düğmesi olmaz: giriş Başlat'ın yanındaki Mac ikonu.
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
            w!("Mac"),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            800,
            500,
            owner,
            HMENU::default(),
            instance,
            None,
        )
        .ok()?;
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
        // Pano değişince haber gelsin (Mac'e gönderilir).
        let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(hwnd);
        let dark = BOOL::from(true);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);

        // Görüntü bu çocuk pencerenin içine çizilir. Devre dışı: fare iletileri ana pencereye gelir.
        let video = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            VIDEO_CLASS,
            w!(""),
            WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0,
            0,
            10,
            10,
            hwnd,
            HMENU::default(),
            instance,
            None,
        )
        .unwrap_or_default();

        let edit = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE((ES_CENTER | ES_NUMBER | ES_AUTOHSCROLL) as u32),
            0,
            0,
            10,
            10,
            hwnd,
            HMENU(EDIT_ID as _),
            instance,
            None,
        )
        .unwrap_or_default();
        SendMessageW(edit, 0x00C5 /* EM_LIMITTEXT */, WPARAM(12), LPARAM(0));
        let prev = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
        EDIT_PREV.with(|p| p.set(prev));
        if let Some(code) = saved_code() {
            let t = util::wide(&code);
            let _ = SetWindowTextW(edit, PCWSTR(t.as_ptr()));
        }

        let scale = util::scale(hwnd);
        let brush = CreateSolidBrush(colorref(palette(false).field));
        EDIT_BRUSH.with(|b| b.set(brush.0 as isize));
        let view = View {
            hwnd,
            video,
            edit,
            mac: Mac::new(hwnd),
            scale,
            fonts: Fonts::new(scale),
            hover: None,
            pressed: None,
            tracking: false,
            painted: None,
            user_closed: false,
            reconnect_at: None,
            backoff: Duration::from_secs(3),
            buttons: 0,
            keys: Vec::new(),
            fake_ctrl: false,
            clip_digest: 0,
            clip_written: 0,
            clip_retries: 0,
            stream_paused: None,
            look: Look::Normal,
            full_on: RECT::default(),
            wake_until: None,
            slept_together: false,
            players_checked: Instant::now(),
            playing_since: None,
            was_connected: false,
            decided: false,
            last_pos: (u16::MAX / 2, u16::MAX / 2),
            seen: None,
            drag_queried: false,
            dragging_out: false,
            mac_cursor: HCURSOR::default(),
            last_hover: None,
            drag_cancelled: false,
            released_inside: false,
            lock_on: false,
            lock_override: false,
            lock_hint_shown: false,
        };
        STATE.with(|c| *c.borrow_mut() = Some(view));
        HWND_CELL.with(|c| c.set(hwnd.0 as isize));
        SendMessageW(edit, WM_SETFONT, WPARAM(with(|v| v.fonts.code.0 as usize).unwrap_or(0)), LPARAM(1));

        // Windows'tan sürüklenen dosyalar bu pencereye bırakılınca Mac'e gider (OLE hedefi: sürüklerken
        // Mac'te dosyanın simgesi görünür).
        dragout::register_target(hwnd);
        frame::attach(hwnd, frame::Hooks { allowed: |_| !locked() && !auto::game(), other: frame::no_other, full: |_| Some(look() == Look::Full), act: corner_act });
        taskbar::set_target(Device::Mac, hwnd);
        taskbar::set_view(Device::Mac, hwnd);
        taskbar::set_enabled(Device::Mac, enabled());
        SetTimer(hwnd, TIMER_TICK, 200, None);
        control::start(hwnd);
        apply_hotkeys();
        // Bu bilgisayar kilitlenince haber gelsin (Birlikte kilitle).
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);

        // Eşleşilmiş Mac'e açılışta arka planda bağlanılır: ikona tıklayınca ekran hemen gelsin.
        if enabled() {
            if let Some(code) = saved_code().filter(|c| Mac::paired(c)) {
                with(|v| v.mac.connect(&code));
            }
        }
        Some(hwnd)
    }
}

unsafe extern "system" fn def_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Kod alanı: Enter bağlanır, Esc pencereyi gizler.
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CHAR && (wp.0 == 0x0D || wp.0 == 0x1B) {
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN && wp.0 == 0x0D {
        let _ = PostMessageW(GetParent(hwnd).unwrap_or_default(), WM_APP_GO, WPARAM(0), LPARAM(0));
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN && wp.0 == 0x1B {
        hide(GetParent(hwnd).unwrap_or_default());
        return LRESULT(0);
    }
    let prev: WNDPROC = std::mem::transmute(EDIT_PREV.with(|p| p.get()));
    CallWindowProcW(prev, hwnd, msg, wp, lp)
}

fn refresh(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(hwnd, mac::WM_APP_MAC, WPARAM(0), LPARAM(0));
    }
}

/// Pencere açılmadan: eşleşilmiş bir Mac varsa ve bağlı değilse hemen bağlanılır, görüntü başlar.
unsafe fn prepare() {
    hide_sizer();
    with(|v| {
        if matches!(v.mac.state(), State::Idle | State::Failed(_)) {
            v.start_connecting(Feature::AutoWake.on());
        }
        v.mac.pause(false);
        v.stream_paused = Some(false);
    });
}

unsafe fn show(hwnd: HWND) {
    if look() == Look::Mini {
        set_look(hwnd, Look::Normal);
    }
    prepare();
    place(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOW);
    util::bring_front(hwnd);
    update_mode(hwnd);
    taskbar::refresh();
    control::sync();
}

/// Köşe düğmeleri (`frame`): alta al, tam ekran, kapat (bağlantıyı da keser).
unsafe fn corner_act(hwnd: HWND, b: frame::Btn) {
    match b {
        frame::Btn::Hide => hide(hwnd),
        frame::Btn::Full => toggle_look(Look::Full),
        frame::Btn::Close => {
            disconnect();
            hide(hwnd);
        }
    }
}

unsafe fn hide(hwnd: HWND) {
    frame::dismiss(hwnd);
    with(|v| v.release_input());
    let _ = ShowWindow(hwnd, SW_HIDE);
    set_look(hwnd, Look::Normal);
    update_pause();
    update_overlay(hwnd);
    taskbar::refresh();
    control::sync();
}

/// Pencereyi Mac ikonunun üstüne koyar: sol kenarı ikonda, sağa doğru açılır; boyu çalışma alanı
/// yüksekliğinin ayarlanan yüzdesi, eni Mac ekranının oranında.
unsafe fn place(hwnd: HWND) {
    let aspect = with(|v| v.aspect()).unwrap_or(DEFAULT_ASPECT);
    match with(|v| (v.look, v.full_on)) {
        Some((Look::Full, on)) => {
            // Monitör çıkarıldıysa en yakındaki.
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromRect(&on, MONITOR_DEFAULTTONEAREST), &mut info);
            let r = info.rcMonitor;
            let _ = SetWindowPos(hwnd, HWND_TOP, r.left, r.top, width(&r), height(&r), util::place_flags(hwnd));
            layout(hwnd);
            return;
        }
        Some((Look::Mini, _)) => {
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut info);
            let (r, s) = (info.rcWork, util::scale(hwnd));
            let (w, m) = ((MINI_W * s) as i32, (MARGIN * s) as i32);
            let h = (w as f32 / aspect) as i32;
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, r.right - m - w, r.bottom - m - h, w, h, SWP_NOACTIVATE);
            layout(hwnd);
            return;
        }
        _ => {}
    }
    let anchor = taskbar::icon_rect_for(Device::Mac);
    let mon = match anchor {
        Some(a) => MonitorFromRect(&a, MONITOR_DEFAULTTOPRIMARY),
        None => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY)
        }
    };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(mon, &mut info).as_bool() {
        return;
    }
    let (x, y, w, h) = bottom_center(&info.rcWork, size_percent(), aspect, util::scale(hwnd));
    let _ = SetWindowPos(hwnd, HWND_TOP, x, y, w, h, util::place_flags(hwnd));
    square_when_full(hwnd, size_percent());
    layout(hwnd);
}

/// %100'de pencere çalışma alanını kaplar: köşeler yuvarlak kalsa ekranın köşelerinde masaüstü görünürdü.
pub(crate) unsafe fn square_when_full(hwnd: HWND, pct: u32) {
    let corner = if pct >= SIZE_MAX { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
}

/// Pencerenin yeri ve boyutu: yatayda ortada, altta görev çubuğuna hafif bir payla yaslı; büyüdükçe yukarı ve
/// iki yana açılır, %100'de çalışma alanını kaplar.
pub(crate) fn bottom_center(work: &RECT, pct: u32, aspect: f32, scale: f32) -> (i32, i32, i32, i32) {
    let (w, h) = centered_size(work, pct, aspect, scale);
    let gap = (height(work) - h).min((MARGIN * scale) as i32).max(0);
    (work.left + (width(work) - w) / 2, work.bottom - gap - h, w, h)
}

/// Pencere boyutu: `pct` çalışma alanı yüksekliğinin yüzdesi, oran Mac ekranınınki. Kenar payı büyüdükçe
/// daralır; %100'de pencere çalışma alanının tamamını kaplar (görüntü oranı bozulmadan ortada, kalan şerit siyah).
pub(crate) fn centered_size(work: &RECT, pct: u32, aspect: f32, scale: f32) -> (i32, i32) {
    let (ww, wh) = (width(work), height(work));
    if pct >= SIZE_MAX {
        return (ww, wh);
    }
    let left = (SIZE_MAX - pct) as f32 / (SIZE_MAX - SIZE_MIN) as f32;
    let m = (MARGIN * scale * left) as i32;
    let max_w = (ww - 2 * m).max(200);
    let mut h = ((wh - 2 * m) * pct as i32 / 100).max(150);
    let mut w = (h as f32 * aspect) as i32;
    if w > max_w {
        w = max_w;
        h = (w as f32 / aspect) as i32;
    }
    (w, h)
}

/// Çocuk pencerelerin yerleşimi: görüntü tüm iç alanı kaplar; kod alanı formun ortasında.
unsafe fn layout(hwnd: HWND) {
    let mut c = RECT::default();
    let _ = GetClientRect(hwnd, &mut c);
    with(|v| {
        let r = v.video_rect();
        let _ = SetWindowPos(v.video, HWND::default(), r.left, r.top, width(&r), height(&r), SWP_NOZORDER | SWP_NOACTIVATE);
        let f = to_rect(&form_layout(&c, v.scale).field);
        let inset = (12.0 * v.scale) as i32;
        let text_h = (26.0 * v.scale) as i32;
        let _ = SetWindowPos(
            v.edit,
            HWND::default(),
            f.left + inset,
            f.top + (height(&f) - text_h) / 2,
            width(&f) - 2 * inset,
            text_h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    });
}

/// Bağlıyken görüntü, değilken form. Oynatıcı ilk bağlantıda kurulur ve bağlantı sürdükçe kalır.
unsafe fn update_mode(hwnd: HWND) {
    let Some((connected, video, edit, form_edit)) = with(|v| {
        let state = v.mac.state();
        let connected = matches!(state, State::Connected(_));
        (connected, v.video, v.edit, matches!(state, State::Idle | State::Failed(_)))
    }) else {
        return;
    };
    // Kod alanı gizlenmeden önce odak pencereye alınır (gizlenen denetimde kalmasın).
    if connected && GetFocus() == edit {
        let _ = SetFocus(hwnd);
    }
    let _ = ShowWindow(video, if connected { SW_SHOWNA } else { SW_HIDE });
    let _ = ShowWindow(edit, if form_edit && !connected { SW_SHOWNA } else { SW_HIDE });
    if connected {
        let needs = with(|v| !v.mac.has_player()).unwrap_or(false);
        if needs && gst::available() {
            let player = Player::new(video, with(|v| v.mac.main_hevc()).unwrap_or(false));
            with(|v| v.mac.set_player(player));
        }
        // GStreamer'ın çizim penceresi de devre dışı kalır: fare ve klavye bu pencereye gelsin.
        disable_children(video);
    } else {
        with(|v| {
            if v.mac.has_player() {
                v.mac.set_player(None);
            }
        });
        if form_edit && IsWindowVisible(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            let _ = SetFocus(edit);
        }
    }
    hub::invalidate(hwnd);
}

pub unsafe fn disable_children(parent: HWND) {
    unsafe extern "system" fn each(child: HWND, _: LPARAM) -> BOOL {
        if IsWindowEnabled(child).as_bool() {
            let _ = EnableWindow(child, false);
        }
        // Çizim penceresi GStreamer'ın iş parçacığında: girdi kuyruğu bizimkinden ayrılır.
        util::detach_input(child);
        TRUE
    }
    let _ = EnumChildWindows(parent, Some(each), LPARAM(0));
}

enum After {
    None,
    Show,
    Hide,
    Toggle,
    Place,
    Mode,
    Sizer,
    Go,
    Decide,
    Paint,
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(done) = control::filter(hwnd, msg, wp, lp) {
        return done;
    }
    // AltGr: Windows sağ Alt'tan önce sahte bir sol Ctrl gönderir; Mac'e Command gitmesin.
    if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && ((lp.0 >> 16) & 0x1FF) == 0x1D {
        let mut next = MSG::default();
        let altgr = PeekMessageW(&mut next, hwnd, WM_KEYDOWN, WM_SYSKEYDOWN, PM_NOREMOVE).as_bool()
            && ((next.lParam.0 >> 16) & 0x1FF) == 0x138
            && next.time == GetMessageTime() as u32;
        if altgr {
            with(|v| v.fake_ctrl = true);
            return LRESULT(0);
        }
    }
    let after = match msg {
        WM_PAINT => {
            with(|v| v.paint());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_CTLCOLOREDIT => {
            let dc = HDC(wp.0 as _);
            let p = palette(false);
            SetTextColor(dc, colorref(p.text));
            SetBkColor(dc, colorref(p.field));
            return LRESULT(EDIT_BRUSH.with(|b| b.get()));
        }
        WM_TIMER if wp.0 == TIMER_CLIP => {
            let _ = KillTimer(hwnd, TIMER_CLIP);
            clipboard_changed(hwnd);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == control::TIMER => {
            control::tick();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == control::TIMER_NOTE => {
            control::note_done();
            return LRESULT(0);
        }
        control::WM_APP_CONTROL => {
            control::event(wp.0, lp.0);
            return LRESULT(0);
        }
        WM_TIMER => {
            let in_use = in_use();
            let after = with(|v| {
                v.mac.set_in_use(in_use);
                v.mac.extra().check_recording(hwnd.0 as isize);
                v.tick()
            })
            .unwrap_or(After::None);
            macscreens::sync();
            appview::sync();
            control::sync();
            auto::tick();
            update_overlay(hwnd);
            after
        }
        WM_HOTKEY => {
            if let Some((action, _)) = actions::HOTKEYS.get(wp.0.wrapping_sub(1)) {
                actions::run(*action);
            }
            return LRESULT(0);
        }
        macextra::WM_APP_EXTRA => {
            extra_event(hwnd, wp.0);
            return LRESULT(0);
        }
        WM_COPYDATA => {
            // Masaüstündeki Mac uygulaması kısayolu (ikinci kopya iletir).
            let Some((path, window)) = auto::received(lp) else { return LRESULT(0) };
            auto::launch(&path, window);
            return LRESULT(1);
        }
        WM_POWERBROADCAST => {
            power_event(wp.0 as u32);
            return LRESULT(1);
        }
        WM_WTSSESSION_CHANGE => {
            if wp.0 as u32 == WTS_SESSION_LOCK {
                control::leave(false);
                if Feature::SyncLock.on() && connected() {
                    power(Power::Lock);
                }
            }
            return LRESULT(0);
        }
        mac::WM_APP_SCREENS => {
            macscreens::sync();
            return LRESULT(0);
        }
        WM_CLIPBOARDUPDATE => {
            with(|v| v.clip_retries = 3);
            clipboard_changed(hwnd);
            return LRESULT(0);
        }
        mac::WM_APP_CLIP => {
            clipboard_received(hwnd);
            return LRESULT(0);
        }
        mac::WM_APP_MAC => After::Mode,
        // Çoklu ekran kipinde ek monitördeki Mac ikonu o monitörün Mac penceresini açar.
        WM_APP_TOGGLE | WM_APP_SHOW if macscreens::handle_click(msg == WM_APP_SHOW) => return LRESULT(0),
        WM_APP_TOGGLE => After::Toggle,
        WM_APP_SHOW | WM_APP_OPEN => After::Show,
        WM_APP_PLACE => After::Place,
        WM_APP_SIZER => After::Sizer,
        WM_APP_DISCONNECT => {
            disconnect();
            After::Mode
        }
        WM_APP_GO => After::Go,
        mac::WM_APP_FILES => {
            files_event(hwnd, wp.0);
            return LRESULT(0);
        }
        mac::WM_APP_CURSOR => {
            with(|v| v.rebuild_cursor());
            return LRESULT(0);
        }
        mac::WM_APP_LOCK => {
            if wp.0 == LOCK_HINT {
                toast::show(hwnd, &control::lock_hint());
                return LRESULT(0);
            }
            with(|v| {
                if !v.mac.pointer_lock() {
                    v.lock_override = false;
                }
                v.update_lock();
            });
            return LRESULT(0);
        }
        WM_MOVE => {
            // Hapis bölgesi pencereyle birlikte taşınır.
            with(|v| v.reclip());
            return LRESULT(0);
        }
        WM_DESTROY | WM_ENDSESSION => {
            with(|v| v.unlock_pointer());
            if msg == WM_ENDSESSION && wp.0 != 0 {
                session_end(lp.0 as u32);
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_INPUT => {
            toast::expire();
            // Fare kilitliyken ham hareket (ivmesiz, pencere kenarında durmayan) Mac'e göreli gider.
            let mut raw = RAWINPUT::default();
            let mut size = std::mem::size_of::<RAWINPUT>() as u32;
            let got = GetRawInputData(
                HRAWINPUT(lp.0 as _),
                RID_INPUT,
                Some(&mut raw as *mut _ as *mut _),
                &mut size,
                std::mem::size_of::<RAWINPUTHEADER>() as u32,
            );
            if got != u32::MAX && raw.header.dwType == RIM_TYPEMOUSE.0 {
                let mouse = raw.data.mouse;
                if mouse.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0 == 0 && (mouse.lLastX != 0 || mouse.lLastY != 0) {
                    let locked = with(|v| {
                        if v.lock_on {
                            v.mac.rel_move(mouse.lLastX, mouse.lLastY);
                        }
                        v.lock_on
                    });
                    if locked == Some(false) {
                        control::push(mouse.lLastX, mouse.lLastY);
                    }
                }
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_SETCURSOR => {
            // Görüntünün üstünde Windows imleci Mac imlecinin şeklini alır (çift imleç olmasın).
            let hit = (lp.0 & 0xFFFF) as u16;
            if (hit == HTCLIENT as u16 || hit == HTERROR as u16) && with(|v| v.lock_on).unwrap_or(false) {
                // Fare kilitliyken imleç gizli (oyun kendi nişangahını çizer).
                SetCursor(HCURSOR::default());
                return LRESULT(1);
            }
            if hit == HTCLIENT as u16 || hit == HTERROR as u16 {
                if let Some(c) = with(|v| v.mac.connected().then_some(v.mac_cursor)).flatten().filter(|c| !c.is_invalid()) {
                    SetCursor(c);
                    return LRESULT(1);
                }
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_SIZE => {
            layout(hwnd);
            with(|v| v.reclip());
            After::Paint
        }
        WM_DPICHANGED => {
            with(|v| {
                v.scale = (wp.0 & 0xFFFF) as f32 / 96.0;
                v.fonts.delete();
                v.fonts = Fonts::new(v.scale);
                SendMessageW(v.edit, WM_SETFONT, WPARAM(v.fonts.code.0 as usize), LPARAM(1));
                // İmleç DPI'a göre boyutlanır.
                v.rebuild_cursor();
            });
            After::Place
        }
        WM_DISPLAYCHANGE => {
            // Monitör eklendi/çıkarıldı ya da çözünürlük değişti: ek ekranlar yeniden düzenlenir.
            macscreens::apply();
            After::Place
        }
        WM_CLOSE => After::Hide,
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF != 0 {
                with(|v| {
                    // Klavye yeniden Mac'e (uygulama penceresinden dönüldü).
                    v.mac.set_target(None, Some(mac::TARGET_MAC));
                    if !control::windows_side() {
                        v.mac.prepare_paste();
                    }
                    v.update_lock();
                });
            }
            if wp.0 & 0xFFFF == 0 {
                with(|v| v.release_input());
            } else if with(|v| matches!(v.mac.state(), State::Idle | State::Failed(_))).unwrap_or(false) {
                if let Some(edit) = with(|v| v.edit) {
                    let _ = SetFocus(edit);
                }
            } else {
                // Bağlıyken klavye Mac'e gitsin diye odak pencerenin kendisinde.
                let _ = SetFocus(hwnd);
            }
            taskbar::refresh();
            After::None
        }
        WM_KILLFOCUS => {
            with(|v| v.release_input());
            After::None
        }
        WM_MOUSEMOVE => {
            util::note_input_lag("Mac");
            with(|v| v.mouse_move(point(lp))).unwrap_or(After::None)
        }
        hub::WM_MOUSELEAVE => with(|v| {
            v.tracking = false;
            v.hover = None;
            After::Paint
        })
        .unwrap_or(After::None),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let button = match msg {
                WM_LBUTTONDOWN => 0,
                WM_RBUTTONDOWN => 1,
                _ => 2,
            };
            with(|v| v.button(button, true, point(lp))).unwrap_or(After::None)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let button = match msg {
                WM_LBUTTONUP => 0,
                WM_RBUTTONUP => 1,
                _ => 2,
            };
            with(|v| v.button(button, false, point(lp))).unwrap_or(After::None)
        }
        WM_CAPTURECHANGED => {
            with(|v| {
                if v.buttons != 0 {
                    v.release_input();
                }
                v.pressed = None;
            });
            After::Paint
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            // Bir tekerlek çentiği (120) ≈ 3 satır.
            let px = (delta * 36 / 120).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            with(|v| {
                if v.mac.connected() {
                    // Tekerlek fare oynatılmadan da çevrilebilir: hedef bu pencere olsun.
                    v.mac.set_target(Some(mac::TARGET_MAC), None);
                    v.mac.set_screen_target(0);
                    let m = if msg == WM_MOUSEWHEEL { mac::scroll(0, px) } else { mac::scroll(px, 0) };
                    v.mac.send(m);
                }
            });
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            // Kısayollar kapalı olsa da tam ekrandan çıkılabilsin.
            if down && wp.0 == 0x46 && look() == Look::Full && GetKeyState(0x11) < 0 && GetKeyState(0x12) < 0 {
                toggle_look(Look::Full);
                return LRESULT(0);
            }
            let scan = ((lp.0 >> 16) & 0xFF) as u16 | if (lp.0 >> 24) & 1 == 1 { 0xE000 } else { 0 };
            let sent = with(|v| v.key(scan, down)).unwrap_or(false);
            if sent {
                return LRESULT(0);
            }
            if msg == WM_KEYDOWN && wp.0 == 0x1B {
                After::Hide
            } else {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        // Tuşlar Mac'e gidince bip sesi ve Alt menüsü olmasın.
        WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR if connected() => return LRESULT(0),
        WM_SYSCOMMAND if (wp.0 & 0xFFF0) == SC_KEYMENU as usize && connected() => return LRESULT(0),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    };
    match after {
        After::None => {}
        After::Show => show(hwnd),
        After::Hide => hide(hwnd),
        After::Toggle => {
            if IsWindowVisible(hwnd).as_bool() && GetForegroundWindow() == hwnd {
                hide(hwnd);
            } else {
                show(hwnd);
            }
        }
        After::Place => {
            if IsWindowVisible(hwnd).as_bool() {
                place(hwnd);
            }
        }
        After::Mode => {
            // Bağlantı durumu değişti: fare kilidi de güncellenir (koptuysa hapis kalkar).
            with(|v| v.update_lock());
            // Ekran boyutu gelmiş olabilir (oran).
            if IsWindowVisible(hwnd).as_bool() {
                place(hwnd);
            }
            update_mode(hwnd);
            taskbar::refresh();
        }
        After::Sizer => show_sizer(),
        After::Go => {
            with(|v| v.go());
            update_mode(hwnd);
        }
        After::Decide => {
            with(|v| {
                v.decided = true;
                v.mac.confirm(true);
            });
            hub::invalidate(hwnd);
        }
        After::Paint => hub::invalidate(hwnd),
    }
    LRESULT(0)
}

/// Form düzeni (fiziksel piksel): ortada sütun.
struct Form {
    glyph: (f32, f32),
    title: [f32; 4],
    subtitle: [f32; 4],
    field: [f32; 4],
    button: [f32; 4],
    /// Doğrulama kodu adımında iki düğme: "Kodlar aynı" ve "Vazgeç".
    yes: [f32; 4],
    no: [f32; 4],
    note: [f32; 4],
    sas: [f32; 4],
}

fn form_layout(c: &RECT, s: f32) -> Form {
    let (w, h) = (width(c) as f32, height(c) as f32);
    let col = (360.0 * s).min(w - 40.0 * s);
    let x0 = (w - col) / 2.0;
    let x1 = x0 + col;
    let top = (h / 2.0 - 140.0 * s).max(12.0 * s);
    Form {
        glyph: (w / 2.0, top + 30.0 * s),
        title: [x0, top + 70.0 * s, x1, top + 100.0 * s],
        subtitle: [x0 - 40.0 * s, top + 102.0 * s, x1 + 40.0 * s, top + 124.0 * s],
        field: [x0 + 30.0 * s, top + 140.0 * s, x1 - 30.0 * s, top + 182.0 * s],
        button: [x0 + 30.0 * s, top + 194.0 * s, x1 - 30.0 * s, top + 232.0 * s],
        yes: [x0 + 30.0 * s, top + 194.0 * s, (x0 + x1) / 2.0 - 6.0 * s, top + 232.0 * s],
        no: [(x0 + x1) / 2.0 + 6.0 * s, top + 194.0 * s, x1 - 30.0 * s, top + 232.0 * s],
        note: [x0 - 60.0 * s, top + 240.0 * s, x1 + 60.0 * s, top + 280.0 * s],
        sas: [x0, top + 132.0 * s, x1, top + 186.0 * s],
    }
}

impl View {
    /// Mac'in sesi çalıyor. Gün boyu süren müzik güncellemeyi sonsuza dek ertelemesin: 3 saat sonra sayılmaz.
    fn still_playing(&mut self) -> bool {
        if !self.mac.extra().playing() {
            self.playing_since = None;
            return false;
        }
        self.playing_since.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(3 * 3600)
    }

    /// Görüntünün oranı.
    fn aspect(&self) -> f32 {
        self.mac.screen().map_or(DEFAULT_ASPECT, |(w, h)| w as f32 / h as f32)
    }

    /// Görüntünün pencere içindeki yeri: oranı bozulmadan ortada. Pencere oranı görüntününkiyse tüm alan
    /// (`fit` birkaç piksellik farkta şerit bırakmaz); tam ekranda ve %100 boyutta kenarlarda şerit kalır.
    fn video_rect(&self) -> RECT {
        let mut c = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut c);
        }
        fit(&c, self.aspect())
    }

    /// Kullanıcı Mac'i istiyor: eşleşilmiş Mac'e hemen bağlanılır; `wake` ise uyuyorsa uyandırılır.
    fn start_connecting(&mut self, wake: bool) {
        let Some(code) = saved_code().filter(|c| Mac::paired(c)) else { return };
        self.user_closed = false;
        self.reconnect_at = None;
        self.backoff = Duration::from_secs(3);
        self.wake_until = (wake && !wol::known().is_empty()).then(|| Instant::now() + WAKE_FOR);
        self.connect_now(&code);
    }

    fn connect_now(&mut self, code: &str) {
        if self.wake_until.is_some_and(|t| Instant::now() < t) {
            // Uyanana dek sık denenir.
            self.backoff = Duration::from_secs(3);
            let code = code.to_string();
            std::thread::spawn(move || wol::wake(mac::last_ip(&code)));
        }
        self.mac.connect(code);
    }

    fn tick(&mut self) -> After {
        // Ekran kartı sıfırlandıysa görüntü hattı durur: yenisi kurulur. Kodek değişince (4K'da HEVC) beklenmez.
        if self.mac.take_codec_changed() || self.players_checked.elapsed() > Duration::from_secs(2) {
            self.players_checked = Instant::now();
            if self.mac.drop_failed_players() {
                return After::Mode;
            }
        }
        // Kendiliğinden yeniden bağlanma: koptuysa (kullanıcı kesmediyse) artan aralıkla.
        let state = self.mac.state();
        let connected = matches!(state, State::Connected(_));
        if connected {
            if !self.was_connected {
                self.backoff = Duration::from_secs(3);
                self.wake_until = None;
                // Pencere kapalıyken bağlandı (açılışta ya da yeniden bağlanınca): görüntü bekler.
                self.stream_paused = None;
                if unsafe { !IsWindowVisible(self.hwnd).as_bool() } && !macscreens::mirror_visible() {
                    self.mac.pause(true);
                    self.stream_paused = Some(true);
                }
            }
            self.reconnect_at = None;
            // GStreamer'ın çizim penceresi ilk kareyle oluşur: devre dışı ve girdi kuyruğu ayrı kalsın.
            unsafe { disable_children(self.video) };
        } else if self.mac.dropped() && !self.user_closed && enabled() {
            match self.reconnect_at {
                None => self.reconnect_at = Some(Instant::now() + self.backoff),
                Some(t) if Instant::now() >= t => {
                    self.reconnect_at = None;
                    self.backoff = (self.backoff * 2).min(Duration::from_secs(30));
                    if let Some(code) = saved_code() {
                        self.connect_now(&code);
                    }
                }
                Some(_) => {}
            }
        }
        self.was_connected = connected;
        if matches!(state, State::Idle | State::Searching | State::Failed(_)) {
            self.decided = false;
        }
        if self.seen.as_ref() != Some(&state) {
            self.seen = Some(state);
            return After::Mode;
        }
        After::None
    }

    fn code(&self) -> String {
        let mut buf = [0u16; 32];
        let n = unsafe { GetWindowTextW(self.edit, &mut buf) } as usize;
        String::from_utf16_lossy(&buf[..n]).chars().filter(|c| c.is_ascii_digit()).collect()
    }

    /// Form düğmesi: bağlı değilse bağlan, bağlanırken vazgeç.
    fn go(&mut self) {
        match self.mac.state() {
            State::Idle | State::Failed(_) => {
                self.decided = false;
                let code = self.code();
                if code.len() < 6 {
                    self.mac.fail(t("Mac'teki Ayna menüsündeki kodu yazın.", "Enter the code shown in the Ayna menu on the Mac."));
                    return;
                }
                self.user_closed = false;
                self.backoff = Duration::from_secs(3);
                self.mac.connect(&code);
            }
            State::Connected(_) => {}
            _ => {
                self.user_closed = true;
                self.mac.disconnect();
            }
        }
    }

    fn release_input(&mut self) {
        self.fake_ctrl = false;
        self.unlock_pointer();
        self.drag_queried = false;
        self.drag_cancelled = false;
        self.released_inside = false;
        if std::mem::take(&mut self.dragging_out) {
            ghost::hide();
        }
        if !self.mac.connected() {
            self.keys.clear();
            self.buttons = 0;
            return;
        }
        for k in std::mem::take(&mut self.keys) {
            self.mac.send(mac::key(k, false));
        }
        let (x, y) = self.last_pos;
        for b in 0..3u8 {
            if self.buttons & (1 << b) != 0 {
                self.mac.send(mac::mouse_button(b, false, x, y));
            }
        }
        self.buttons = 0;
    }

    /// Mac'teki uygulama fareyi kilitlediyse (oyun) ve pencere öndeyse, imleç pencerenin içindeyse:
    /// imleç pencereye hapsedilir, gizlenir, ham fare hareketi göreli gönderilir.
    fn update_lock(&mut self) {
        let want = unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mut c = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut c);
            let _ = ScreenToClient(self.hwnd, &mut pt);
            self.mac.connected()
                && self.mac.pointer_lock()
                && !control::windows_side()
                && !self.lock_override
                && !self.dragging_out
                && IsWindowVisible(self.hwnd).as_bool()
                && GetForegroundWindow() == self.hwnd
                && util::contains(&c, pt.x, pt.y)
        };
        if want && !self.lock_on {
            self.lock_pointer();
        } else if !want && self.lock_on {
            self.unlock_pointer();
            // Oyun kilidi kendisi bıraktıysa (envanter, menü) imleç Mac'teki yerinde belirir. Kilitliyken
            // gizli Windows imleci başka yere kaymıştı; Mac imleci oraya sıçramasın.
            if let Some(at) = self.mac.take_lock_exit().filter(|_| !self.mac.pointer_lock() && !control::windows_side()) {
                let (x, y) = from_normalized(&self.video_rect(), at);
                let mut pt = POINT { x, y };
                unsafe {
                    if GetForegroundWindow() == self.hwnd && ClientToScreen(self.hwnd, &mut pt).as_bool() {
                        let _ = SetCursorPos(pt.x, pt.y);
                    }
                }
            }
        }
    }

    fn lock_pointer(&mut self) {
        unsafe {
            let device = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RAWINPUTDEVICE_FLAGS(0), hwndTarget: self.hwnd };
            if RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32).is_err() {
                return;
            }
            let mut c = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut c);
            let mut tl = POINT { x: c.left, y: c.top };
            let mut br = POINT { x: c.right, y: c.bottom };
            let _ = ClientToScreen(self.hwnd, &mut tl);
            let _ = ClientToScreen(self.hwnd, &mut br);
            let clip = RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y };
            let _ = ClipCursor(Some(&clip));
            SetCursor(HCURSOR::default());
        }
        self.lock_on = true;
        if !self.lock_hint_shown {
            self.lock_hint_shown = true;
            // İpucu bu ödünç almanın dışında gösterilir.
            unsafe {
                let _ = PostMessageW(self.hwnd, mac::WM_APP_LOCK, WPARAM(LOCK_HINT), LPARAM(0));
            }
        }
    }

    /// Pencere taşındı ya da boyutu değişti: hapis bölgesi yeni yere.
    fn reclip(&mut self) {
        if !self.lock_on {
            return;
        }
        unsafe {
            let mut c = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut c);
            let mut tl = POINT { x: c.left, y: c.top };
            let mut br = POINT { x: c.right, y: c.bottom };
            let _ = ClientToScreen(self.hwnd, &mut tl);
            let _ = ClientToScreen(self.hwnd, &mut br);
            let _ = ClipCursor(Some(&RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y }));
        }
    }

    fn unlock_pointer(&mut self) {
        if !std::mem::take(&mut self.lock_on) {
            return;
        }
        unsafe {
            let device = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_REMOVE, hwndTarget: HWND::default() };
            let _ = RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
            control::raw_lost();
            let _ = ClipCursor(None);
            SetCursor(if self.mac_cursor.is_invalid() || control::windows_side() { LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default() } else { self.mac_cursor });
        }
    }

    /// Mac imlecinin resmini penceredeki görüntü ölçeğine getirip Windows imleci yapar.
    fn rebuild_cursor(&mut self) {
        let image = self.mac.cursor();
        // Mac imleci nokta başına 2 piksel gelir; Windows'ta olağan imleç boyutunda (DPI'a göre).
        let new = match image {
            Some(img) => make_cursor(&img, util::scale(self.hwnd) / 2.0),
            None => HCURSOR::default(),
        };
        let old = std::mem::replace(&mut self.mac_cursor, new);
        unsafe {
            // İmleç penceredeyse hemen değişir.
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            if control::windows_side() {
                // İmleç şimdi Windows'un.
                if !old.is_invalid() {
                    let _ = DestroyCursor(old);
                }
                return;
            }
            let over = WindowFromPoint(pt) == self.hwnd || IsChild(self.hwnd, WindowFromPoint(pt)).as_bool();
            let lp = LPARAM(((pt.y as u16 as isize) << 16) | (pt.x as u16 as isize));
            if over && SendMessageW(self.hwnd, WM_NCHITTEST, WPARAM(0), lp).0 == HTCLIENT as isize {
                SetCursor(if new.is_invalid() { LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default() } else { new });
            } else if !over {
                // Ek ekran ya da uygulama penceresindeyse şekli o pencere uygular.
                let root = GetAncestor(WindowFromPoint(pt), GA_ROOT);
                if macscreens::is_window(root) || appview::is_window(root) {
                    let _ = PostMessageW(root, WM_SETCURSOR, WPARAM(root.0 as usize), LPARAM(((WM_MOUSEMOVE << 16) | HTCLIENT) as isize));
                }
            }
            if !old.is_invalid() {
                let _ = DestroyCursor(old);
            }
        }
    }

    fn normalized(&self, (x, y): (i32, i32)) -> (u16, u16) {
        let c = self.video_rect();
        let nx = ((x - c.left) as f32 / width(&c).max(1) as f32).clamp(0.0, 1.0);
        let ny = ((y - c.top) as f32 / height(&c).max(1) as f32).clamp(0.0, 1.0);
        ((nx * 65535.0) as u16, (ny * 65535.0) as u16)
    }

    fn mouse_move(&mut self, pt: (i32, i32)) -> After {
        if !self.tracking {
            self.tracking = true;
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
        }
        if self.mac.connected() {
            if self.dragging_out {
                ghost::follow();
                return After::None;
            }
            if self.lock_on {
                return After::None;
            }
            if self.mac.pointer_lock() && !self.lock_override {
                self.update_lock();
                if self.lock_on {
                    return After::None;
                }
            }
            // Basılı fareyle pencerenin dışına çıkıldı: Mac'te dosya sürükleniyorsa Windows'a alınır.
            let mut c = RECT::default();
            unsafe {
                let _ = GetClientRect(self.hwnd, &mut c);
            }
            if self.buttons & 1 != 0 && !self.drag_queried && !util::contains(&c, pt.0, pt.1) {
                self.drag_queried = true;
                self.mac.query_drag();
            }
            let (x, y) = self.normalized(pt);
            self.last_pos = (x, y);
            // Fare uygulama penceresinden döndüyse olaylar yeniden Mac ekranına eşlensin.
            self.mac.set_target(Some(mac::TARGET_MAC), None);
            self.mac.set_screen_target(0);
            self.mac.send(mac::mouse_move(x, y));
            return After::None;
        }
        let hover = self.control_at(pt);
        if hover != self.hover {
            self.hover = hover;
            return After::Paint;
        }
        After::None
    }

    fn button(&mut self, button: u8, down: bool, pt: (i32, i32)) -> After {
        if self.mac.connected() {
            if button == 0 && down {
                self.drag_queried = false;
                self.released_inside = false;
                if self.lock_override && self.mac.pointer_lock() {
                    self.lock_override = false;
                    self.update_lock();
                }
            }
            if button == 0 && !down {
                let mut c = RECT::default();
                unsafe {
                    let _ = GetClientRect(self.hwnd, &mut c);
                }
                self.released_inside = self.drag_queried && !self.dragging_out && util::contains(&c, pt.0, pt.1);
                self.drag_queried = false;
                if std::mem::take(&mut self.dragging_out) {
                    ghost::hide();
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    // Mac penceresine geri getirilip bırakıldı: vazgeçildi (Windows'a kaydedilmez).
                    let mut c = RECT::default();
                    unsafe {
                        let _ = GetClientRect(self.hwnd, &mut c);
                    }
                    if util::contains(&c, pt.0, pt.1) {
                        self.drag_cancelled = true;
                        toast::show(self.hwnd, t("Sürükleme iptal edildi.", "Drag cancelled."));
                    }
                    return After::None;
                }
            }
            let (x, y) = self.normalized(pt);
            self.last_pos = (x, y);
            self.mac.set_target(Some(mac::TARGET_MAC), None);
            self.mac.set_screen_target(0);
            unsafe {
                if down {
                    SetCapture(self.hwnd);
                    self.buttons |= 1 << button;
                } else {
                    self.buttons &= !(1 << button);
                    if self.buttons == 0 {
                        let _ = ReleaseCapture();
                    }
                }
            }
            self.mac.send(mac::mouse_button(button, down, x, y));
            return After::None;
        }
        if button != 0 {
            return After::None;
        }
        if down {
            self.pressed = self.control_at(pt);
            return After::Paint;
        }
        let pressed = self.pressed.take();
        match (pressed, self.control_at(pt)) {
            (Some(Ctl::Button), Some(Ctl::Button)) => After::Go,
            (Some(Ctl::Yes), Some(Ctl::Yes)) => After::Decide,
            _ => After::Paint,
        }
    }

    fn control_at(&self, pt: (i32, i32)) -> Option<Ctl> {
        let mut c = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut c);
        }
        let f = form_layout(&c, self.scale);
        if self.asks_code() {
            if hit(&f.yes, pt.0, pt.1) {
                return Some(Ctl::Yes);
            }
            return hit(&f.no, pt.0, pt.1).then_some(Ctl::Button);
        }
        (!self.mac.connected() && hit(&f.button, pt.0, pt.1)).then_some(Ctl::Button)
    }

    /// İlk eşleşmenin doğrulama kodu adımı (henüz onaylanmadı): iki düğme gösterilir.
    fn asks_code(&self) -> bool {
        !self.decided && matches!(self.mac.state(), State::Waiting { .. } | State::Confirm { .. })
    }

    /// Bağlıyken tuşları Mac'e iletir; iletildiyse true.
    fn key(&mut self, scan: u16, down: bool) -> bool {
        if !self.mac.connected() {
            return false;
        }
        if scan == 0x1D && self.fake_ctrl {
            if !down {
                self.fake_ctrl = false;
            }
            return true;
        }
        let Some(code) = mac::mac_keycode(scan) else { return true };
        if down {
            if !self.keys.contains(&code) {
                self.keys.push(code);
            }
        } else {
            self.keys.retain(|&k| k != code);
        }
        self.mac.send(mac::key(code, down));
        true
    }

    fn paint(&mut self) {
        let state = self.mac.state();
        self.painted = Some(state.clone());
        if matches!(state, State::Connected(_)) {
            // Görüntü çocuk penceresi tüm alanı kaplar; altta yalnız siyah zemin.
            unsafe {
                let mut c = RECT::default();
                let _ = GetClientRect(self.hwnd, &mut c);
                let dc = GetDC(self.hwnd);
                FillRect(dc, &c, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                // Çözücü yoksa görüntü hiç gelmez: siyah ekran yerine nedeni yazılır.
                if !gst::available() {
                    let note = t(
                        "Mac'e bağlı, ama görüntü çözücü bulunamadı (bin\\uxplay klasörü yok).\n\nGitHub'daki AynaMerkezi-Windows.zip'i indirip açın ve iPhoneAyna.exe'yi o klasörden çalıştırın.",
                        "Connected to the Mac, but the video decoder was not found (no bin\\uxplay folder).\n\nDownload AynaMerkezi-Windows.zip from GitHub, extract it and run iPhoneAyna.exe from that folder.",
                    );
                    let mut r = RECT { left: c.left + 40, top: c.top + 40, right: c.right - 40, bottom: c.bottom - 40 };
                    let mut text: Vec<u16> = note.encode_utf16().collect();
                    let old = SelectObject(dc, self.fonts.body);
                    SetBkMode(dc, TRANSPARENT);
                    SetTextColor(dc, COLORREF(0x00FF_FFFF));
                    DrawTextW(dc, &mut text, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
                    SelectObject(dc, old);
                }
                ReleaseDC(self.hwnd, dc);
                let _ = ValidateRect(self.hwnd, None);
            }
            return;
        }
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut rc);
            let (w, h) = (width(&rc), height(&rc));
            if w <= 0 || h <= 0 {
                return;
            }
            let s = self.scale;
            let p = palette(false);
            let f = form_layout(&rc, s);
            let mut c = Canvas::new(w as usize, h as usize);
            c.fill_background(p.bg, 1.0);
            draw_mac(&mut c, f.glyph.0, f.glyph.1, s * 2.6, p.secondary);

            let (title, subtitle, button, note, note_color) = match &state {
                State::Waiting { name, .. } => (
                    t("Doğrulama kodu", "Verification code").to_string(),
                    tf("{} ekranındaki kod bu mu?", "Is this the code on {}'s screen?", &[name]),
                    t("Vazgeç", "Cancel"),
                    if self.decided {
                        t("Şimdi Mac'te \"İzin ver\"e basın.", "Now click \"Allow\" on the Mac.").to_string()
                    } else {
                        t(
                            "Aynıysa burada \"Kodlar aynı\"ya, Mac'te \"İzin ver\"e basın.",
                            "If it matches, click \"Codes match\" here and \"Allow\" on the Mac.",
                        )
                        .to_string()
                    },
                    p.secondary,
                ),
                State::Confirm { name, .. } => (
                    t("Doğrulama kodu", "Verification code").to_string(),
                    tf("{} onayladı. Mac'in ekranındaki kod bu mu?", "{} approved. Is this the code on the Mac's screen?", &[name]),
                    t("Vazgeç", "Cancel"),
                    t(
                        "Kod farklıysa Vazgeç'e basın: ağdaki başka bir cihaz kendini Mac gibi gösteriyor olabilir.",
                        "If the code differs, click Cancel: another device on the network may be posing as the Mac.",
                    )
                    .to_string(),
                    p.secondary,
                ),
                State::Searching | State::Connecting(_) => (
                    t("Bağlanılıyor…", "Connecting…").to_string(),
                    state.text(),
                    t("Vazgeç", "Cancel"),
                    String::new(),
                    p.secondary,
                ),
                State::Failed(why) => (
                    t("Mac'e bağlan", "Connect to Mac").to_string(),
                    t("Mac'teki Ayna menüsündeki kodu yazın.", "Enter the code shown in the Ayna menu on the Mac.").to_string(),
                    t("Bağlan", "Connect"),
                    why.clone(),
                    p.danger,
                ),
                _ => (
                    t("Mac'e bağlan", "Connect to Mac").to_string(),
                    t("Mac'teki Ayna menüsündeki kodu yazın.", "Enter the code shown in the Ayna menu on the Mac.").to_string(),
                    t("Bağlan", "Connect"),
                    if gst::available() { String::new() } else { t("Görüntü çözücü yok (bin\\uxplay): GitHub'daki AynaMerkezi-Windows.zip'i kullanın.", "Video decoder missing (bin\\uxplay): use AynaMerkezi-Windows.zip from GitHub.").into() },
                    p.danger,
                ),
            };
            let show_field = matches!(state, State::Idle | State::Failed(_));
            if show_field {
                card_bg(&mut c, f.field, p.field, 12.0 * s);
            }
            let two = self.asks_code();
            let shade = |ctl: Ctl| {
                if self.pressed == Some(ctl) {
                    0.75
                } else if self.hover == Some(ctl) {
                    0.9
                } else {
                    1.0
                }
            };
            if two {
                card_bg_alpha(&mut c, f.yes, p.accent, 12.0 * s, shade(Ctl::Yes));
                card_bg_alpha(&mut c, f.no, p.switch_off, 12.0 * s, shade(Ctl::Button));
            } else {
                let color = if button == t("Bağlan", "Connect") { p.accent } else { p.switch_off };
                card_bg_alpha(&mut c, f.button, color, 12.0 * s, shade(Ctl::Button));
            }
            let fonts = &self.fonts;
            hub::blit(self.hwnd, w, h, &c, |mem| {
                text(mem, fonts.title, p.text, &title, f.title, DT_CENTER);
                text(mem, fonts.body, p.secondary, &subtitle, f.subtitle, DT_CENTER | DT_END_ELLIPSIS);
                if let State::Waiting { sas, .. } | State::Confirm { sas, .. } = &state {
                    text(mem, fonts.big, p.text, sas, f.sas, DT_CENTER);
                }
                if two {
                    text(mem, fonts.body, [1.0, 1.0, 1.0], t("Kodlar aynı", "Codes match"), f.yes, DT_CENTER);
                    text(mem, fonts.body, [1.0, 1.0, 1.0], t("Vazgeç", "Cancel"), f.no, DT_CENTER);
                } else {
                    text(mem, fonts.body, [1.0, 1.0, 1.0], button, f.button, DT_CENTER);
                }
                if !note.is_empty() {
                    let mut r = to_rect(&f.note);
                    let old = SelectObject(mem, fonts.small);
                    SetTextColor(mem, colorref(note_color));
                    let mut t: Vec<u16> = note.encode_utf16().collect();
                    DrawTextW(mem, &mut t, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
                    SelectObject(mem, old);
                }
            });
        }
    }
}

/// 0..65535 → görüntüdeki nokta (`View::normalized`in tersi).
fn from_normalized(r: &RECT, (x, y): (u16, u16)) -> (i32, i32) {
    let axis = |v: u16, a: i32, b: i32| (a + (v as f32 / 65535.0 * (b - a) as f32).round() as i32).clamp(a, (b - 1).max(a));
    (axis(x, r.left, r.right), axis(y, r.top, r.bottom))
}

/// `c` içine `aspect` oranıyla sığan, ortalanmış alan. Birkaç piksellik fark için şerit bırakılmaz.
pub(crate) fn fit(c: &RECT, aspect: f32) -> RECT {
    let (w, h) = (width(c), height(c));
    let fw = ((h as f32 * aspect).round() as i32).min(w);
    let fh = ((w as f32 / aspect).round() as i32).min(h);
    let (fw, fh) = (if w - fw <= 4 { w } else { fw }, if h - fh <= 4 { h } else { fh });
    let (x, y) = (c.left + (w - fw) / 2, c.top + (h - fh) / 2);
    RECT { left: x, top: y, right: x + fw, bottom: y + fh }
}

// ---------------------------------------------------------------------------------------------
// Windows'tan Mac penceresine sürükleme (OLE hedefinden çağrılır; ekran koordinatı)

/// Sürüklenen dosya pencerenin üstünde: Mac'te simgesi ve adı gösterilir. Kabul edilirse true.
/// `enter`: yeni sürükleme (önceki konum unutulur).
pub fn drop_hover(x: i32, y: i32, count: usize, folder: bool, name: &str, enter: bool) -> bool {
    let accepted = with(|v| {
        if !v.mac.connected() {
            return false;
        }
        // OLE sürüklemesi fare iletisi üretmez: fare uygulama penceresinden geldiyse burada Mac'e dönülür.
        v.mac.set_target(Some(mac::TARGET_MAC), None);
        v.mac.set_screen_target(0);
        if enter {
            v.last_hover = None;
        }
        let mut pt = POINT { x, y };
        unsafe {
            let _ = ScreenToClient(v.hwnd, &mut pt);
        }
        let pos = v.normalized((pt.x, pt.y));
        if v.last_hover != Some(pos) {
            v.last_hover = Some(pos);
            v.mac.drag_hover(pos.0, pos.1, count, folder, name);
        }
        true
    })
    .unwrap_or(false);
    if enter && !accepted && !connected() {
        toast::show(main_hwnd(), t("Dosya göndermek için önce Mac'e bağlanın.", "Connect to the Mac first to send files."));
    }
    accepted
}

pub fn drop_leave() {
    with(|v| {
        v.last_hover = None;
        v.mac.drag_hover_end();
    });
}

/// Bırakıldı: dosyalar Mac'te bırakılan noktadaki klasöre gider.
pub fn drop_files(x: i32, y: i32, paths: Vec<std::path::PathBuf>) -> bool {
    let sent = with(|v| {
        let mut pt = POINT { x, y };
        unsafe {
            let _ = ScreenToClient(v.hwnd, &mut pt);
        }
        let (nx, ny) = v.normalized((pt.x, pt.y));
        v.mac.set_target(Some(mac::TARGET_MAC), None);
        v.mac.set_screen_target(0);
        v.mac.send_files(paths, nx, ny)
    })
    .unwrap_or(false);
    if sent {
        toast::show(main_hwnd(), t("Mac'e gönderiliyor…", "Sending to Mac…"));
    }
    sent
}

/// Mac imleci resmini (önceden çarpılmış BGRA) `k` oranında ölçekleyip Windows imleci yapar.
pub(crate) fn make_cursor(img: &mac::CursorImage, k: f32) -> HCURSOR {
    let (sw, sh) = (img.width, img.height);
    let w = ((sw as f32 * k).round() as usize).clamp(1, 256);
    let h = ((sh as f32 * k).round() as usize).clamp(1, 256);
    // Çift doğrusal örnekleme (önceden çarpılmış değerlerde doğru), sonra düz alfaya çevrilir.
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * sh as f32 / h as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) * sw as f32 / w as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            let px = |xx: usize, yy: usize, c: usize| img.bgra[(yy * sw + xx) * 4 + c] as f32;
            let mut v = [0f32; 4];
            for (c, slot) in v.iter_mut().enumerate() {
                let top = px(x0, y0, c) * (1.0 - tx) + px(x1, y0, c) * tx;
                let bottom = px(x0, y1, c) * (1.0 - tx) + px(x1, y1, c) * tx;
                *slot = top * (1.0 - ty) + bottom * ty;
            }
            let a = v[3];
            let o = (y * w + x) * 4;
            for c in 0..3 {
                out[o + c] = if a > 0.0 { (v[c] * 255.0 / a).round().clamp(0.0, 255.0) as u8 } else { 0 };
            }
            out[o + 3] = a.round().clamp(0.0, 255.0) as u8;
        }
    }
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = GetDC(HWND::default());
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0);
        ReleaseDC(HWND::default(), screen);
        let Ok(color) = color else { return HCURSOR::default() };
        std::ptr::copy_nonoverlapping(out.as_ptr(), bits as *mut u8, out.len());
        // Tek renkli maske boş: şeffaflığı alfa belirler.
        let mask_bytes = vec![0u8; w.div_ceil(16) * 2 * h];
        let mask = CreateBitmap(w as i32, h as i32, 1, 1, Some(mask_bytes.as_ptr() as _));
        let icon = ICONINFO {
            fIcon: FALSE,
            xHotspot: ((img.hot.0 as usize * w / sw) as u32).min(w as u32 - 1),
            yHotspot: ((img.hot.1 as usize * h / sh) as u32).min(h as u32 - 1),
            hbmMask: mask,
            hbmColor: color,
        };
        let cursor = CreateIconIndirect(&icon).map(|h| HCURSOR(h.0)).unwrap_or_default();
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        cursor
    }
}

// ---------------------------------------------------------------------------------------------
// Mac'ten Windows'a sürüklenen dosyalar

unsafe fn files_event(hwnd: HWND, what: usize) {
    let purpose = with(|v| v.mac.incoming_purpose()).flatten().unwrap_or(mac::Purpose::Drag);
    match what {
        mac::FILES_COPIED => auto::fetch_copied(),
        mac::FILES_FOUND => launcher::files_found(),
        mac::FILES_APPWIN => appview::sync(),
        mac::FILES_LISTED if purpose != mac::Purpose::Drag => {
            with(|v| v.mac.request_dragged());
        }
        mac::FILES_READY if purpose != mac::Purpose::Drag => {
            let files = with(|v| v.mac.take_dragged()).unwrap_or_default();
            if purpose == mac::Purpose::Clip {
                files_copied(hwnd, files);
            } else {
                downloaded(files);
            }
        }
        mac::FILES_LISTED => {
            // Mac'teki sürükleme iptal edilir (Esc, sonra fare bırakılır): dosya orada bir yere
            // düşmesin. Windows'ta fare hâlâ basılı; dosyalar gelince sürükleme burada sürer.
            // Fare Windows'ta zaten bırakıldıysa (dosyalar Masaüstü'ne kaydedilir) iptal gerekmez.
            // İmleç bu arada Mac penceresine geri döndüyse Mac'teki sürükleme sürer: liste unutulur.
            let back_inside = with(|v| {
                let mut pt = POINT::default();
                let mut c = RECT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(v.hwnd, &mut pt);
                let _ = GetClientRect(v.hwnd, &mut c);
                let inside = (v.buttons & 1 != 0 && util::contains(&c, pt.x, pt.y)) || std::mem::take(&mut v.released_inside);
                if inside {
                    v.drag_queried = false;
                    let _ = v.mac.take_dragged();
                }
                inside
            })
            .unwrap_or(false);
            if back_inside {
                return;
            }
            with(|v| v.drag_cancelled = false);
            let count = with(|v| {
                if v.buttons & 1 != 0 {
                    v.dragging_out = true;
                    v.mac.send(mac::key(0x35, true));
                    v.mac.send(mac::key(0x35, false));
                    let (x, y) = v.last_pos;
                    v.mac.send(mac::mouse_button(0, false, x, y));
                    v.buttons &= !1;
                }
                v.mac.request_dragged();
                v.mac.dragged_count()
            })
            .unwrap_or(0);
            // Mac'teki sürükleme iptal edildi: dosyalar inene dek simgesi ve adı imleci izler.
            if let Some((name, folder, items)) = with(|v| if v.dragging_out { v.mac.dragged_preview() } else { None }).flatten() {
                ghost::show(&name, folder, items);
            } else if count > 0 {
                toast::show(hwnd, &tf("Mac'ten alınıyor: {} dosya…", "Receiving from Mac: {} files…", &[&count]));
            }
        }
        mac::FILES_READY => {
            let Some((items, cancelled)) = with(|v| {
                // OLE sürüklemesi fare bırakışını pencereye ulaştırmaz: bayraklar burada sıfırlanır.
                v.dragging_out = false;
                v.drag_queried = false;
                (v.mac.take_dragged(), std::mem::take(&mut v.drag_cancelled))
            }) else {
                return;
            };
            let _ = ReleaseCapture();
            ghost::hide();
            if cancelled {
                // Kabuk bunları kopyalamadı: geçici klasör hemen silinir.
                if let Some(dir) = items.first().and_then(|p| p.parent()) {
                    let _ = std::fs::remove_dir_all(dir);
                }
                return;
            }
            if items.is_empty() {
                toast::show(hwnd, t("Mac'ten dosyalar alınamadı.", "Could not receive files from the Mac."));
                return;
            }
            let held = windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01 /* VK_LBUTTON */) < 0;
            if held {
                dragout::drag(hwnd, &items);
            } else {
                // Fare dosyalar gelmeden bırakıldı: Masaüstü'ne kaydedilir.
                let desktop = util::desktop_dir();
                let mut saved = 0;
                for item in &items {
                    if let Some(name) = item.file_name() {
                        let target = util::unique_in(&desktop, name);
                        if util::move_path(item, &target) {
                            saved += 1;
                        }
                    }
                }
                let note = if saved == items.len() {
                    tf("Masaüstüne kaydedildi: {} öğe", "Saved to Desktop: {} items", &[&saved])
                } else {
                    tf("Masaüstüne kaydedildi: {}/{} öğe", "Saved to Desktop: {}/{} items", &[&saved, &items.len()])
                };
                toast::show(hwnd, &note);
            }
        }
        mac::FILES_NOTE => {
            if let Some(note) = with(|v| v.mac.take_note()).flatten() {
                toast::show(hwnd, &note);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// Boyut penceresi (Mac ikonuna sağ tık)

struct Sizer {
    hwnd: HWND,
    scale: f32,
    fonts: Fonts,
    /// Hoparlör simgesi.
    icons: HFONT,
    dragging: bool,
    /// Üstünde durulan düğme (`SizerButton`).
    hover: Option<SizerButton>,
}

const SIZER_W: f32 = 300.0;
const SIZER_H: f32 = 238.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SizerButton {
    /// Mac'in sesini kapat / aç (başlıktaki simge).
    Speaker,
    Connection,
    Full,
    Mini,
    /// Çoklu ekran kipinde, ek monitördeki ikondan: bu monitörü Mac'e ekle/kaldır.
    Screen,
    Settings,
    Exit,
}

thread_local! {
    /// Menü açılırken hesaplanır (her fare hareketinde monitörler sayılmasın).
    static SIZER_SCREEN: Cell<bool> = const { Cell::new(false) };
}

fn icon_font(scale: f32) -> HFONT {
    let mut lf = LOGFONTW { lfHeight: -(16.0 * scale).round() as i32, lfQuality: ANTIALIASED_QUALITY, ..Default::default() };
    for (dst, src) in lf.lfFaceName.iter_mut().zip("Segoe MDL2 Assets".encode_utf16()) {
        *dst = src;
    }
    unsafe { CreateFontIndirectW(&lf) }
}

/// Menüde ek monitör düğmesi var mı (çoklu ekran kipi ve ikon ek monitörde).
fn sizer_screen_row() -> bool {
    SIZER_SCREEN.with(|c| c.get())
}

fn sizer_height() -> f32 {
    SIZER_H + if sizer_screen_row() { 44.0 } else { 0.0 }
}

/// Kaydırıcı ve düğmeler: hoparlör simgesi, bağlantı, tam | mini, (ek monitör), ayarlar | çık.
fn sizer_layout(s: f32) -> ([f32; 4], Vec<(SizerButton, [f32; 4])>) {
    let slider = [20.0 * s, 64.0 * s, (SIZER_W - 20.0) * s, 84.0 * s];
    let mid = SIZER_W / 2.0;
    let row = |top: f32| [16.0 * s, top * s, (SIZER_W - 16.0) * s, (top + 34.0) * s];
    let speaker = [(SIZER_W - 50.0) * s, 11.0 * s, (SIZER_W - 16.0) * s, 41.0 * s];
    let mut buttons = vec![(SizerButton::Speaker, speaker), (SizerButton::Connection, row(102.0))];
    let mut y = 146.0;
    buttons.push((SizerButton::Full, [16.0 * s, y * s, (mid - 5.0) * s, (y + 34.0) * s]));
    buttons.push((SizerButton::Mini, [(mid + 5.0) * s, y * s, (SIZER_W - 16.0) * s, (y + 34.0) * s]));
    y += 44.0;
    if sizer_screen_row() {
        buttons.push((SizerButton::Screen, row(y)));
        y += 44.0;
    }
    buttons.push((SizerButton::Settings, [16.0 * s, y * s, (mid - 5.0) * s, (y + 34.0) * s]));
    buttons.push((SizerButton::Exit, [(mid + 5.0) * s, y * s, (SIZER_W - 16.0) * s, (y + 34.0) * s]));
    (slider, buttons)
}

fn sizer_button_at(s: f32, x: i32, y: i32) -> Option<SizerButton> {
    sizer_layout(s).1.into_iter().find(|(_, b)| hit(b, x, y)).map(|(k, _)| k)
}

fn hide_sizer() {
    if let Some(h) = SIZER.with(|c| c.try_borrow().ok().and_then(|o| o.as_ref().map(|z| z.hwnd))) {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

unsafe fn show_sizer() {
    SIZER_SCREEN.with(|c| c.set(macscreens::anchor_screen().is_some()));
    let existing = SIZER.with(|c| c.borrow().as_ref().map(|z| z.hwnd));
    let hwnd = match existing {
        Some(h) => h,
        None => {
            let Ok(module) = GetModuleHandleW(None) else { return };
            let instance: HINSTANCE = module.into();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DROPSHADOW,
                lpfnWndProc: Some(sizer_proc),
                hInstance: instance,
                hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
                lpszClassName: SIZER_CLASS,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let Ok(h) = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                SIZER_CLASS,
                w!("Mac"),
                WS_POPUP,
                0,
                0,
                300,
                150,
                main_hwnd(),
                HMENU::default(),
                instance,
                None,
            ) else {
                return;
            };
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
            let dark = BOOL::from(true);
            let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let scale = util::scale(h);
            SIZER.with(|c| *c.borrow_mut() = Some(Sizer { hwnd: h, scale, fonts: Fonts::new(scale), icons: icon_font(scale), dragging: false, hover: None }));
            h
        }
    };
    // İkonun üstünde, sol kenarı ikonla hizalı.
    let anchor = taskbar::icon_rect_for(Device::Mac).unwrap_or_default();
    let mon = MonitorFromRect(&anchor, MONITOR_DEFAULTTOPRIMARY);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(mon, &mut info);
    let work = info.rcWork;
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, anchor.left, work.bottom - 200, 100, 100, SWP_NOACTIVATE);
    let s = util::scale(hwnd);
    SIZER.with(|c| {
        if let Some(z) = c.borrow_mut().as_mut() {
            z.dragging = false;
            z.hover = None;
            if (z.scale - s).abs() > 0.01 {
                z.fonts.delete();
                z.fonts = Fonts::new(s);
                let _ = DeleteObject(std::mem::replace(&mut z.icons, icon_font(s)));
                z.scale = s;
            }
        }
    });
    let (w, h) = ((SIZER_W * s) as i32, (sizer_height() * s) as i32);
    let m = (MARGIN * s) as i32;
    let x = anchor.left.clamp(work.left + m, (work.right - m - w).max(work.left + m));
    let y = work.bottom - m - h;
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
    let _ = SetForegroundWindow(hwnd);
    hub::invalidate(hwnd);
}

fn sizer_value(s: f32, x: i32) -> u32 {
    let (sl, _) = sizer_layout(s);
    let t = ((x as f32 - sl[0]) / (sl[2] - sl[0])).clamp(0.0, 1.0);
    let v = SIZE_MIN as f32 + t * (SIZE_MAX - SIZE_MIN) as f32;
    ((v / 5.0).round() as u32 * 5).clamp(SIZE_MIN, SIZE_MAX)
}

fn set_size(pct: u32) {
    if pct == size_percent() {
        return;
    }
    util::write_setting(SIZE_SETTING, pct);
    unsafe {
        let _ = PostMessageW(main_hwnd(), WM_APP_PLACE, WPARAM(0), LPARAM(0));
    }
    macscreens::replace();
}

unsafe extern "system" fn sizer_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let s = util::scale(hwnd);
    match msg {
        WM_PAINT => {
            paint_sizer(hwnd, s);
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF == 0 {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == 0x1B => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point(lp);
            let (sl, _) = sizer_layout(s);
            let grab = [sl[0] - 12.0 * s, sl[1] - 10.0 * s, sl[2] + 12.0 * s, sl[3] + 10.0 * s];
            if hit(&grab, x, y) {
                SIZER.with(|c| c.borrow_mut().as_mut().map(|z| z.dragging = true));
                SetCapture(hwnd);
                set_size(sizer_value(s, x));
                hub::invalidate(hwnd);
                return LRESULT(0);
            }
            let Some(button) = sizer_button_at(s, x, y) else { return LRESULT(0) };
            if button == SizerButton::Speaker {
                // Menü açık kalır, simge değişir.
                features::set_silent(!features::silent());
                with(|v| v.mac.apply_features());
                hub::invalidate(hwnd);
                return LRESULT(0);
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            match button {
                SizerButton::Speaker => {}
                SizerButton::Connection => {
                    if connected() {
                        disconnect();
                    } else {
                        open();
                    }
                }
                SizerButton::Screen => {
                    if let Some((_, m)) = macscreens::anchor_screen() {
                        macscreens::set_monitor_enabled(&m.name, !macscreens::monitor_enabled(&m.name));
                    }
                }
                SizerButton::Full => toggle_look(Look::Full),
                SizerButton::Mini => toggle_look(Look::Mini),
                SizerButton::Settings => taskbar::open_hub(),
                SizerButton::Exit => taskbar::quit(),
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = point(lp);
            let dragging = SIZER.with(|c| c.borrow().as_ref().is_some_and(|z| z.dragging));
            if dragging {
                set_size(sizer_value(s, x));
                hub::invalidate(hwnd);
            } else {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
                let over = sizer_button_at(s, x, y);
                let changed = SIZER.with(|c| {
                    c.borrow_mut().as_mut().is_some_and(|z| {
                        let ch = z.hover != over;
                        z.hover = over;
                        ch
                    })
                });
                if changed {
                    hub::invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        hub::WM_MOUSELEAVE => {
            SIZER.with(|c| c.borrow_mut().as_mut().map(|z| z.hover = None));
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            SIZER.with(|c| c.borrow_mut().as_mut().map(|z| z.dragging = false));
            if msg == WM_LBUTTONUP {
                let _ = ReleaseCapture();
            }
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn paint_sizer(hwnd: HWND, s: f32) {
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let (w, h) = (width(&rc), height(&rc));
    if w <= 0 || h <= 0 {
        return;
    }
    let p = palette(false);
    let pct = size_percent();
    let (sl, buttons) = sizer_layout(s);
    let (dragging, hover) = SIZER.with(|c| c.borrow().as_ref().map_or((false, None), |z| (z.dragging, z.hover)));
    let is_connected = connected();
    let mut c = Canvas::new(w as usize, h as usize);
    c.fill_background(p.card, 1.0);
    let frac = (pct - SIZE_MIN) as f32 / (SIZE_MAX - SIZE_MIN) as f32;
    slider(&mut c, sl, frac, true, &p, s, dragging);
    let muted = features::silent();
    let mut labels: Vec<(&str, [f32; 4], [f32; 3])> = Vec::new();
    for (kind, b) in buttons {
        let (fill_color, label, text_color) = match kind {
            SizerButton::Speaker if muted => (p.accent, "\u{E74F}", [1.0, 1.0, 1.0]),
            SizerButton::Speaker => (p.field, "\u{E767}", p.text),
            SizerButton::Connection => (
                if is_connected { p.danger } else { p.accent },
                if is_connected { t("Bağlantıyı kes", "Disconnect") } else { t("Mac ekranını aç", "Open Mac screen") },
                [1.0, 1.0, 1.0],
            ),
            SizerButton::Full => (p.field, actions::Action::Full.title(), p.text),
            SizerButton::Mini => (p.field, actions::Action::Mini.title(), p.text),
            SizerButton::Settings => (p.field, t("Ayarları aç", "Settings"), p.text),
            SizerButton::Exit => (p.field, t("Çık", "Quit"), p.text),
            SizerButton::Screen => (
                p.field,
                if macscreens::anchor_screen().is_some_and(|(_, m)| macscreens::monitor_enabled(&m.name)) {
                    t("Bu monitörü Mac'ten kaldır", "Remove this monitor from the Mac")
                } else {
                    t("Bu monitörü Mac'e ekle", "Add this monitor to the Mac")
                },
                p.text,
            ),
        };
        let alpha = if hover == Some(kind) { 0.8 } else { 1.0 };
        card_bg_alpha(&mut c, b, fill_color, 10.0 * s, alpha);
        labels.push((label, b, text_color));
    }
    SIZER.with(|cell| {
        if let Some(z) = cell.borrow().as_ref() {
            hub::blit(hwnd, w, h, &c, |mem| {
                let head = [20.0 * s, 14.0 * s, w as f32 - 60.0 * s, 38.0 * s];
                if hover == Some(SizerButton::Speaker) {
                    // Simgenin ne olduğu başlıkta yazar.
                    let state = if muted { t("Mac sesi kapalı", "Mac sound is off") } else { t("Mac sesi açık", "Mac sound is on") };
                    text(mem, z.fonts.name, p.text, state, head, DT_LEFT);
                } else {
                    text(mem, z.fonts.name, p.text, t("Mac ekran boyutu", "Mac screen size"), head, DT_LEFT);
                    text(mem, z.fonts.body, p.secondary, &crate::i18n::tf("%{}", "{}%", &[&pct]), head, DT_RIGHT);
                }
                for (i, (label, b, color)) in labels.iter().enumerate() {
                    // İlk düğme hoparlör simgesidir.
                    text(mem, if i == 0 { z.icons } else { z.fonts.body }, *color, label, *b, DT_CENTER);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_grows_from_the_middle_to_the_whole_screen() {
        let work = RECT { left: 0, top: 0, right: 3840, bottom: 2100 };
        // Küçükken oranı korur, kenar payı bırakır.
        let (w, h) = centered_size(&work, 50, 16.0 / 9.0, 1.0);
        assert!((w as f32 / h as f32 - 16.0 / 9.0).abs() < 0.01 && h < 2100 / 2 + 10);
        // %100: çalışma alanının tamamı.
        assert_eq!(centered_size(&work, SIZE_MAX, 16.0 / 9.0, 1.0), (3840, 2100));
        // Büyüdükçe hiç küçülmez.
        let mut last = 0;
        for pct in SIZE_MIN..=SIZE_MAX {
            let (w, h) = centered_size(&work, pct, 16.0 / 9.0, 1.5);
            assert!(w * h >= last, "{pct}");
            last = w * h;
        }
    }

    #[test]
    fn the_window_sits_at_the_bottom_middle() {
        let work = RECT { left: 0, top: 0, right: 3840, bottom: 2100 };
        let (x, y, w, h) = bottom_center(&work, 60, 16.0 / 9.0, 1.0);
        // Yatayda ortada (tek genişlikte bir piksel sapabilir).
        assert!((x + w / 2 - 1920).abs() <= 1, "{x} {w}");
        assert_eq!(y + h, 2100 - MARGIN as i32);
        assert_eq!(bottom_center(&work, SIZE_MAX, 16.0 / 9.0, 1.0), (0, 0, 3840, 2100));
    }

    #[test]
    fn the_cursor_returns_where_the_mac_left_it() {
        let r = RECT { left: 96, top: 0, right: 1824, bottom: 1080 };
        assert_eq!(from_normalized(&r, (0, 0)), (96, 0));
        assert_eq!(from_normalized(&r, (32768, 32768)), (960, 540));
        assert_eq!(from_normalized(&r, (65535, 65535)), (1823, 1079));
    }

    #[test]
    fn full_screen_picture_keeps_its_shape() {
        let c = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert_eq!(fit(&c, 16.0 / 9.0), c);
        assert_eq!(fit(&c, 1.6), RECT { left: 96, top: 0, right: 1824, bottom: 1080 });
        let tall = RECT { left: 0, top: 0, right: 1200, bottom: 1920 };
        assert_eq!(fit(&tall, 1.6), RECT { left: 0, top: 585, right: 1200, bottom: 1335 });
    }
}
