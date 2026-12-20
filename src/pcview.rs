//! Windows'tan Windows'a: başka bir bilgisayardaki Ayna'nın paylaştığı ekranı izleyen pencere (sunucu `pchost`).
//!
//! Mac penceresi gibi çerçevesiz ve yuvarlak köşeli, görev çubuğundaki ikonun monitöründe alt ortada,
//! bilgisayarın boyut ayarıyla (yoksa Mac'inkiyle). Her bilgisayarın kendi penceresi ve kendi bağlantısı (`mac::Mac`, `Kind::Pc`)
//! var. Bağlı değilken pencerede form (ad, 9 haneli kod); ilk eşleşmede iki ekranda aynı görünen doğrulama
//! kodu. Bağlıyken görüntü, fare, tekerlek ve (pencere öndeyken) klavye karşıya gider; imleç karşının
//! şeklini alır. Köşe düğmeleri ortak (`frame`).
//!
//! Liste kayıt defterinde (`PcListesi`, satır başına `ad\tkod`); görev çubuğunda gizlenenler ayrı
//! (`PcGizliIkonlar`), ikonların ana anahtarı `PcIkonlar`, bilgisayar başına seçenekler (ses, pano ve dosyalar, uzak
//! hoparlör, 120 FPS) `PcSecenekler`. Bu pencere Mac penceresi değildir: Mac'e geçiş
//! tuşu (`control`) onu Mac penceresi listesine almaz.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, GetClipboardSequenceNumber};
use windows::Win32::System::Ole::RevokeDragDrop;
use windows::Win32::UI::Controls::EM_LIMITTEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::account;
use crate::badge;
use crate::clipboard;
use crate::dragout;
use crate::features::Feature;
use crate::frame;
use crate::ghost;
use crate::gst::{self, Player};
use crate::history;
use crate::hub::{self, card_bg, card_bg_alpha, colorref, hit, palette, point, text, to_rect, Fonts, WM_MOUSELEAVE};
use crate::i18n::{t, tf};
use crate::mac::{self, Fetch, Kind, Mac, PcOptions, State};
use crate::macview::{self, Look};
use crate::overlay;
use crate::panel;
use crate::pchost::{self, Screen};
use crate::pcshare::{CAP_AUDIO, CAP_FAST, CAP_MUTE};
use crate::rdp::{self, Row};
use crate::taskbar::{self, draw_pc, Canvas, Device};
use crate::toast;
use crate::util::{self, height, width};
use crate::{keyswitch, menu, screens, wincap};

const CLASS: PCWSTR = w!("iPhoneAyna.PcPencere");
const LIST_SETTING: PCWSTR = w!("PcListesi");
const HIDDEN_SETTING: PCWSTR = w!("PcGizliIkonlar");
/// Windows bilgisayar ikonlarının ana anahtarı: kapalıyken hiçbiri (ekleme ikonu da) görünmez.
const ICONS_SETTING: PCWSTR = w!("PcIkonlar");
const OPTIONS_SETTING: PCWSTR = w!("PcSecenekler");
const MAX_PCS: usize = 32;

const TIMER_TICK: usize = 1;
const TICK_MS: u32 = 250;
/// Pano başka bir uygulamada açıktı: az sonra yeniden okunur.
const TIMER_CLIP: usize = 2;
/// Aktarım ilerlemesi bu arayla gösterilir.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);
const DEFAULT_ASPECT: f32 = 16.0 / 9.0;
/// "Dosya sürükleniyor mu" sorusunun yanıtı bu süreden sonra gelirse yok sayılır.
const DRAG_ANSWER: Duration = Duration::from_secs(3);

// ---------------------------------------------------------------------------------------------
// Liste: saf işlevler.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// Boş olabilir: o zaman kod gösterilir.
    pub name: String,
    /// Öbür bilgisayarın 9 haneli kodu (`pchost::code`); listede tekil, ikonun anahtarı.
    pub code: String,
}

impl Entry {
    pub fn label(&self) -> String {
        if self.name.is_empty() {
            format_code(&self.code)
        } else {
            self.name.clone()
        }
    }
}

/// `pchost`'un ürettiği biçim: 9 rakam, sıfırla başlamaz.
pub fn valid_code(c: &str) -> bool {
    c.len() == 9 && c.bytes().all(|b| b.is_ascii_digit()) && !c.starts_with('0')
}

/// "123 456 789".
pub fn format_code(c: &str) -> String {
    let chars: Vec<char> = c.chars().collect();
    chars.chunks(3).map(|g| g.iter().collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// Satır başına `ad\tkod`; geçersiz kodlu ve yinelenen satırlar atlanır.
pub fn parse(list: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for line in list.lines() {
        let mut f = line.split('\t').map(rdp::clean);
        let name = f.next().unwrap_or_default();
        let code: String = f.next().unwrap_or_default().chars().filter(|c| !c.is_whitespace()).collect();
        if valid_code(&code) && !out.iter().any(|e| e.code == code) {
            out.push(Entry { name, code });
        }
        if out.len() == MAX_PCS {
            break;
        }
    }
    out
}

pub fn serialize(list: &[Entry]) -> String {
    list.iter().map(|e| format!("{}\t{}", rdp::clean(&e.name), e.code)).collect::<Vec<_>>().join("\n")
}

// ---------------------------------------------------------------------------------------------
// Ayarlar.

thread_local! {
    static LIST: RefCell<Option<Vec<Entry>>> = const { RefCell::new(None) };
    static HIDDEN: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    static VIEWS: RefCell<Vec<View>> = const { RefCell::new(Vec::new()) };
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
    /// Ad ve kod alanlarının özgün pencere işlevi (ikisi de EDIT).
    static EDIT_PREV: Cell<isize> = const { Cell::new(0) };
    static EDIT_BRUSH: Cell<isize> = const { Cell::new(0) };
}

pub fn list() -> Vec<Entry> {
    if let Some(v) = LIST.with(|l| l.borrow().clone()) {
        return v;
    }
    let v = util::read_text_setting(LIST_SETTING).map(|s| parse(&s)).unwrap_or_default();
    LIST.with(|l| *l.borrow_mut() = Some(v.clone()));
    v
}

fn save_list(v: Vec<Entry>) {
    if !util::write_text_setting(LIST_SETTING, &serialize(&v)) {
        util::log("Windows bilgisayar listesi kaydedilemedi.");
    }
    LIST.with(|l| *l.borrow_mut() = Some(v));
    push_taskbar();
}

fn hidden() -> Vec<String> {
    if let Some(v) = HIDDEN.with(|h| h.borrow().clone()) {
        return v;
    }
    let v = util::read_text_setting(HIDDEN_SETTING).map(|s| rdp::parse_hidden(&s)).unwrap_or_default();
    HIDDEN.with(|h| *h.borrow_mut() = Some(v.clone()));
    v
}

fn write_hidden(keys: Vec<String>) {
    if !util::write_text_setting(HIDDEN_SETTING, &rdp::serialize_hidden(&keys)) {
        util::log("Windows bilgisayar ikon ayarı kaydedilemedi.");
    }
    HIDDEN.with(|h| *h.borrow_mut() = Some(keys));
}

/// Seçenekler (satır başına `kod\tbitler`): ses 1, uzak hoparlörü sustur 2, pano ve dosyalar 4, 120 FPS 8. Kaydı
/// olmayan bilgisayarda ses ile pano ve dosyalar açıktır.
fn parse_options(text: &str) -> Vec<(String, PcOptions)> {
    text.lines()
        .filter_map(|l| {
            let (code, bits) = l.trim_end_matches('\r').split_once('\t')?;
            let bits: u32 = bits.parse().ok()?;
            let on = |b: u32| bits & b != 0;
            valid_code(code).then(|| (code.to_string(), PcOptions { sound: on(1), mute: on(2), share: on(4), fast: on(8) }))
        })
        .collect()
}

fn format_options(list: &[(String, PcOptions)]) -> String {
    let bits = |o: &PcOptions| u32::from(o.sound) | u32::from(o.mute) << 1 | u32::from(o.share) << 2 | u32::from(o.fast) << 3;
    list.iter().map(|(code, o)| format!("{code}\t{}", bits(o))).collect::<Vec<_>>().join("\n")
}

const DEFAULT_OPTIONS: PcOptions = PcOptions { sound: true, mute: false, share: true, fast: false };

fn options(code: &str) -> PcOptions {
    let all = util::read_text_setting(OPTIONS_SETTING).map(|t| parse_options(&t)).unwrap_or_default();
    all.into_iter().find(|o| o.0 == code).map_or(DEFAULT_OPTIONS, |o| o.1)
}

/// `None`: kayıt silinir (bilgisayar listeden çıktı ya da kodu değişti).
fn set_options(code: &str, o: Option<PcOptions>) {
    let mut all = util::read_text_setting(OPTIONS_SETTING).map(|t| parse_options(&t)).unwrap_or_default();
    all.retain(|x| x.0 != code);
    all.extend(o.map(|o| (code.to_string(), o)));
    util::write_text_setting(OPTIONS_SETTING, &format_options(&all));
    if let (Some(h), Some(o)) = (find(code), o) {
        with(h, |v| v.mac.set_pc_options(o));
    }
}

const FEATURE_SHARE: usize = 1;
const FEATURE_MUTE: usize = 2;
const FEATURE_FAST: usize = 3;
const FEATURE_CANCEL: usize = 4;

/// Bilgisayarın menüdeki anahtarları: (ad, kimlik, açık mı). Bağlıyken karşı tarafta olmayanlar çıkmaz; aktarım
/// sürerken iptal satırı da vardır. Ses panelin hoparlör düğmesindedir.
pub fn features(code: &str) -> Vec<(String, usize, bool)> {
    let o = options(code);
    let (caps, busy) = find(code).and_then(|h| with(h, |v| (v.connected().then(|| v.mac.pc_caps()), v.mac.pc_progress().is_some()))).unwrap_or_default();
    let has = |cap: u8| caps.map_or(true, |c| c & cap != 0);
    let mut out = vec![(t("Pano ve dosya paylaşımı", "Clipboard and file sharing").to_string(), FEATURE_SHARE, o.share)];
    if has(CAP_MUTE) {
        out.push((t("Uzak hoparlörü sustur", "Mute the remote speaker").to_string(), FEATURE_MUTE, o.mute));
    }
    if has(CAP_FAST) {
        out.push((t("120 FPS (deneysel)", "120 FPS (experimental)").to_string(), FEATURE_FAST, o.fast));
    }
    if busy {
        out.push((t("Dosya aktarımını iptal et", "Cancel the file transfer").to_string(), FEATURE_CANCEL, false));
    }
    out
}

pub fn toggle_feature(code: &str, id: usize) {
    let mut o = options(code);
    match id {
        FEATURE_SHARE => o.share = !o.share,
        FEATURE_MUTE => o.mute = !o.mute,
        FEATURE_FAST => o.fast = !o.fast,
        FEATURE_CANCEL => {
            if let Some(h) = find(code) {
                with(h, |v| v.mac.pc_cancel());
                say(h, t("Aktarım iptal edildi.", "The transfer was cancelled."));
            }
            return;
        }
        _ => return,
    }
    set_options(code, Some(o));
}

pub fn enabled() -> bool {
    util::read_setting(ICONS_SETTING) != Some(0)
}

/// Windows bilgisayar ikonlarının ana anahtarı (Ayarlar).
pub fn set_enabled(on: bool) {
    util::write_setting(ICONS_SETTING, u32::from(on));
    push_taskbar();
}

pub fn icon_shown(code: &str) -> bool {
    !hidden().iter().any(|k| k == code)
}

pub fn set_icon_shown(code: &str, shown: bool) {
    let mut keys = hidden();
    keys.retain(|k| k != code);
    if !shown {
        keys.push(code.to_string());
    }
    write_hidden(keys);
    push_taskbar();
}

fn push_taskbar() {
    taskbar::set_pcs(enabled(), list().iter().map(|e| (e.code.clone(), e.label())).collect(), hidden());
}

/// Açılışta: görev çubuğuna bilgisayarların ikonları bildirilir.
pub fn init() {
    push_taskbar();
}

/// Ayarlar penceresindeki kısa durum.
pub fn summary() -> String {
    if !enabled() {
        return t("Kapalı", "Off").into();
    }
    match list().len() {
        0 => t("Görev çubuğunda; henüz bilgisayar yok", "On the taskbar; no computers yet").into(),
        n => tf("Görev çubuğunda · {} bilgisayar", "On the taskbar · {} computers", &[&n]),
    }
}

/// Ayarlar penceresindeki satırlar (anahtar: kod).
pub fn rows() -> Vec<Row> {
    let hidden = hidden();
    list()
        .iter()
        .map(|e| {
            let connected = find(&e.code).and_then(|h| with(h, |v| v.mac.connected())).unwrap_or(false);
            Row {
                key: e.code.clone(),
                label: e.label(),
                sub: format_code(&e.code),
                online: Some(connected),
                shown: !hidden.contains(&e.code),
                open: connected,
                badge: taskbar::badge_of(&Device::Pc(e.code.clone())),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Pencere durumu.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ctl {
    /// Bağlan / Yeniden bağlan / Vazgeç.
    Button,
    /// Doğrulama kodu adımında "Kodlar aynı".
    Yes,
}

struct View {
    /// Listedeki kodu; yoksa henüz kaydedilmemiş (giriş ekranı).
    code: Option<String>,
    title: String,
    hwnd: HWND,
    video: HWND,
    name_edit: HWND,
    code_edit: HWND,
    mac: Mac,
    scale: f32,
    fonts: Fonts,
    hover: Option<Ctl>,
    pressed: Option<Ctl>,
    tracking: bool,
    /// Karşıda basılı tuşlar ve fare düğmeleri (pencere odağı kaybedince bırakılır).
    keys: Vec<u16>,
    buttons: u8,
    last_pos: (u16, u16),
    /// AltGr'nin sahte sol Ctrl'ü karşıya gitmez.
    fake_ctrl: bool,
    cursor: HCURSOR,
    /// Kullanıcı kesti: kendiliğinden yeniden bağlanılmaz.
    user_closed: bool,
    reconnect_at: Option<Instant>,
    backoff: Duration,
    /// İlk eşleşmede "Kodlar aynı" denildi.
    decided: bool,
    seen: Option<State>,
    look: Look,
    error: String,
    /// Görüntü duraklatıldı (pencere gizli): görünür olunca sürer.
    paused: bool,
    /// Pano: karşıdan en son alınan içeriğin özeti, onu yazdığımız değişikliğin sıra numarası ve meşgul panoda kalan
    /// deneme sayısı (Mac penceresindeki gibi).
    clip_digest: u64,
    clip_written: u32,
    clip_retries: u8,
    /// Aktarım ilerlemesi en son ne zaman gösterildi.
    progress_at: Option<Instant>,
    /// Pencere arkadayken inen dosyalar: öne gelince panoya girer, gelmezse silinir.
    waiting: Option<(Vec<std::path::PathBuf>, Instant)>,
    /// Öbür bilgisayarda sürüklenen dosyanın pencereden çıkarılması: ne zaman soruldu (basış başına bir kez) ve oradaki
    /// sürükleme bırakılıp dosyalar inerken simgesi imleci izliyor mu.
    drag_asked: Option<Instant>,
    carrying: bool,
}

fn with<R>(hwnd: HWND, f: impl FnOnce(&mut View) -> R) -> Option<R> {
    VIEWS.with(|c| c.try_borrow_mut().ok().and_then(|mut v| v.iter_mut().find(|x| x.hwnd == hwnd).map(f)))
}

fn find(code: &str) -> Option<HWND> {
    VIEWS.with(|c| c.try_borrow().ok().and_then(|v| v.iter().find(|x| x.code.as_deref() == Some(code)).map(|x| x.hwnd)))
}

fn find_setup() -> Option<HWND> {
    VIEWS.with(|c| c.try_borrow().ok().and_then(|v| v.iter().find(|x| x.code.is_none()).map(|x| x.hwnd)))
}

fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

/// Bilgisayarın görünür penceresi (ikonun alt göstergesi).
pub fn frame(code: &str) -> Option<HWND> {
    find(code).filter(|h| visible(*h))
}

/// Görünür giriş ekranı (ekleme ikonunun göstergesi).
pub fn setup_window() -> HWND {
    find_setup().filter(|h| visible(*h)).unwrap_or_default()
}

/// Görev çubuğu ikonu: pencere öndeyse gizlenir; değilse gösterilir, bağlı değilse bağlanılır.
pub fn icon_click(code: &str, moved: bool) {
    unsafe {
        match find(code) {
            // Mini pencere hep üsttedir: öndeki gibi gizlenir.
            Some(h) if !moved && visible(h) && (GetForegroundWindow() == h || look(h) == Look::Mini) => hide(h),
            Some(h) => {
                show(h);
                start(h);
            }
            None => {
                if let Some(h) = create(Some(code.to_string())) {
                    start(h);
                }
            }
        }
    }
}

/// Giriş ekranı: yeni bilgisayar (açıksa öne gelir, yazılanlar silinmez).
pub fn open_setup() {
    unsafe {
        match find_setup() {
            Some(h) => show(h),
            None => {
                create(None);
            }
        }
    }
}

/// Bilgisayarın penceresi formuyla açılır (bağlıysa önce kesilir): ad ya da kod değiştirilebilir.
pub fn open_edit(code: &str) {
    unsafe {
        let h = match find(code) {
            Some(h) => h,
            None => match create(Some(code.to_string())) {
                Some(h) => h,
                None => return,
            },
        };
        let edits = with(h, |v| {
            v.user_closed = true;
            v.reconnect_at = None;
            v.error.clear();
            v.mac.disconnect();
            [v.name_edit, v.code_edit]
        });
        // Alanlar kayıtlı ad ve kodla (yarım kalmış bir yazım değil).
        if let (Some([name_edit, code_edit]), Some(e)) = (edits, list().into_iter().find(|e| e.code == code)) {
            for (edit, value) in [(name_edit, e.name), (code_edit, e.code)] {
                let w = util::wide(&value);
                let _ = SetWindowTextW(edit, PCWSTR(w.as_ptr()));
            }
        }
        show(h);
        refresh(h);
    }
}

/// Uygulama kapanırken bağlantılar kesilir.
pub fn shutdown() {
    let all: Vec<HWND> = VIEWS.with(|c| c.try_borrow().map(|v| v.iter().map(|x| x.hwnd).collect()).unwrap_or_default());
    for h in all {
        unsafe { destroy(h) };
    }
}

/// Bağlı değilse ve kullanıcı kesmediyse bağlanır (ikon tıklaması).
unsafe fn start(h: HWND) {
    let code = with(h, |v| {
        let idle = matches!(v.mac.state(), State::Idle | State::Failed(_));
        (idle && v.code.is_some()).then(|| {
            v.error.clear();
            v.user_closed = false;
            v.backoff = Duration::from_secs(3);
            v.decided = false;
            v.code.clone().unwrap_or_default()
        })
    })
    .flatten();
    if let Some(code) = code {
        with(h, |v| {
            v.mac.set_pc_options(options(&code));
            v.mac.connect(&code);
        });
        refresh(h);
    }
}

unsafe fn register(instance: HINSTANCE) {
    if REGISTERED.with(|r| r.replace(true)) {
        return;
    }
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc),
        hInstance: instance,
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        hIcon: taskbar::app_icon(32),
        hIconSm: taskbar::app_icon(16),
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    let brush = CreateSolidBrush(colorref(palette(false).field));
    EDIT_BRUSH.with(|b| b.set(brush.0 as isize));
}

/// Pencerelerin görünmeyen sahibi: görev çubuğu düğmesi olmaz (giriş bilgisayarın ikonu).
unsafe fn owner(instance: HINSTANCE) -> HWND {
    let h = HWND(OWNER.with(|o| o.get()) as _);
    if !h.is_invalid() && IsWindow(h).as_bool() {
        return h;
    }
    let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 0, 0, HWND::default(), HMENU::default(), instance, None)
        .unwrap_or_default();
    OWNER.with(|o| o.set(h.0 as isize));
    h
}

unsafe fn create(code: Option<String>) -> Option<HWND> {
    let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
    register(instance);
    let entry = code.as_ref().and_then(|c| list().into_iter().find(|e| &e.code == c));
    let title = entry.as_ref().map_or_else(|| "Windows".to_string(), |e| e.label());
    let wt = util::wide(&title);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        CLASS,
        PCWSTR(wt.as_ptr()),
        WS_POPUP | WS_CLIPCHILDREN,
        0,
        0,
        800,
        500,
        owner(instance),
        HMENU::default(),
        instance,
        None,
    )
    .ok()?;
    let dark = BOOL::from(true);
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
    // Görüntü bu çocuk pencereye çizilir (Mac penceresinin sınıfı); devre dışı: fare bu pencereye gelir.
    let video = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        macview::VIDEO_CLASS,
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
    let edit = |style: u32, limit: usize, value: &str| {
        let e = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32 | style),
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
        SendMessageW(e, EM_LIMITTEXT, WPARAM(limit), LPARAM(0));
        let v = util::wide(value);
        let _ = SetWindowTextW(e, PCWSTR(v.as_ptr()));
        let prev = SetWindowLongPtrW(e, GWLP_WNDPROC, edit_proc as *const () as isize);
        EDIT_PREV.with(|p| p.set(prev));
        e
    };
    let name_edit = edit(ES_CENTER as u32, 64, entry.as_ref().map_or("", |e| e.name.as_str()));
    // 11: boşluklu yapıştırma ("123 456 789") kesilmesin; rakamlar `go`'da süzülür.
    let code_edit = edit((ES_CENTER | ES_NUMBER) as u32, 11, entry.as_ref().map_or("", |e| e.code.as_str()));
    // Önce ikonun monitörüne: ölçek oradan okunur.
    if let Some(info) = monitor_info(code.as_deref()) {
        let work = info.rcWork;
        let _ = SetWindowPos(hwnd, HWND::default(), work.left + 40, work.top + 40, 100, 100, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    let scale = util::scale(hwnd);
    let fonts = Fonts::new(scale);
    for e in [name_edit, code_edit] {
        SendMessageW(e, WM_SETFONT, WPARAM(fonts.code.0 as usize), LPARAM(0));
    }
    VIEWS.with(|c| {
        c.borrow_mut().push(View {
            code,
            title,
            hwnd,
            video,
            name_edit,
            code_edit,
            mac: Mac::new_pc(hwnd),
            scale,
            fonts,
            hover: None,
            pressed: None,
            tracking: false,
            keys: Vec::new(),
            buttons: 0,
            last_pos: (u16::MAX / 2, u16::MAX / 2),
            fake_ctrl: false,
            cursor: HCURSOR::default(),
            user_closed: false,
            reconnect_at: None,
            backoff: Duration::from_secs(3),
            decided: false,
            seen: None,
            look: Look::Normal,
            error: String::new(),
            paused: false,
            clip_digest: 0,
            clip_written: 0,
            clip_retries: 0,
            progress_at: None,
            waiting: None,
            drag_asked: None,
            carrying: false,
        })
    });
    let _ = AddClipboardFormatListener(hwnd);
    dragout::register_target(hwnd, dragout::Sink { hover: drop_hover, leave: |_| {}, drop: drop_files });
    frame::attach(hwnd, frame::Hooks { allowed: |_| true, other: frame::no_other, full: corner_full, screen: corner_screen, only: corner_only, act: corner_act });
    SetTimer(hwnd, TIMER_TICK, TICK_MS, None);
    show(hwnd);
    update_mode(hwnd);
    Some(hwnd)
}

/// Bilgisayarın görev çubuğu ikonunun (yoksa herhangi bir Windows ikonunun) monitörü; yoksa imlecinki.
unsafe fn monitor_info(code: Option<&str>) -> Option<MONITORINFO> {
    let mon = match taskbar::pc_icon_rect(code) {
        Some(a) => MonitorFromRect(&a, MONITOR_DEFAULTTOPRIMARY),
        None => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY)
        }
    };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    GetMonitorInfoW(mon, &mut info).as_bool().then_some(info)
}

/// Mac penceresi gibi: alt ortada, bilgisayarın boyut ayarıyla (yoksa Mac'inkiyle), görüntünün oranında; %100'de köşesiz. Tam ekranda monitör.
unsafe fn place(hwnd: HWND) {
    let Some((code, aspect, look)) = with(hwnd, |v| (v.code.clone(), v.mac.screen().map(|(w, h)| w as f32 / h.max(1) as f32), v.look)) else {
        return;
    };
    if look == Look::Full {
        // Pencere neredeyse o monitörde; gizliyse ikonunkinde.
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        if let Some(icon) = monitor_info(code.as_deref()).filter(|_| !visible(hwnd)) {
            info = icon;
        }
        let r = info.rcMonitor;
        let _ = SetWindowPos(hwnd, HWND_TOP, r.left, r.top, width(&r), height(&r), util::place_flags(hwnd));
        macview::square_when_full(hwnd, 100);
        layout(hwnd);
        return;
    }
    let Some(info) = monitor_info(code.as_deref()) else { return };
    let work = info.rcWork;
    if !visible(hwnd) {
        let _ = SetWindowPos(hwnd, HWND::default(), work.left + 40, work.top + 40, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    let scale = util::scale(hwnd);
    rescale(hwnd, scale);
    let m = info.rcMonitor;
    let aspect = aspect.unwrap_or(width(&m) as f32 / height(&m).max(1) as f32);
    if look == Look::Mini {
        let (x, y, w, h) = macview::mini_corner(&work, aspect, scale);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        macview::square_when_full(hwnd, 0);
        layout(hwnd);
        return;
    }
    let pct = code.as_deref().map_or_else(macview::size_percent, |c| account::size(&account::pc_id(c)));
    let (x, y, w, h) = macview::bottom_center(&work, pct, aspect, scale);
    let _ = SetWindowPos(hwnd, HWND_TOP, x, y, w, h, util::place_flags(hwnd));
    macview::square_when_full(hwnd, pct);
    layout(hwnd);
}

unsafe fn rescale(hwnd: HWND, scale: f32) {
    let Some(edits) = with(hwnd, |v| {
        if (v.scale - scale).abs() < 0.01 {
            return None;
        }
        v.fonts.delete();
        v.fonts = Fonts::new(scale);
        v.scale = scale;
        Some(([v.name_edit, v.code_edit], v.fonts.code))
    })
    .flatten() else {
        return;
    };
    for e in edits.0 {
        SendMessageW(e, WM_SETFONT, WPARAM(edits.1 .0 as usize), LPARAM(1));
    }
}

/// Form düzeni (fiziksel piksel): ortada sütun.
struct Form {
    glyph: (f32, f32),
    title: [f32; 4],
    subtitle: [f32; 4],
    name_label: [f32; 4],
    name: [f32; 4],
    code_label: [f32; 4],
    code: [f32; 4],
    sas: [f32; 4],
    button: [f32; 4],
    yes: [f32; 4],
    no: [f32; 4],
    note: [f32; 4],
}

fn form_layout(c: &RECT, s: f32) -> Form {
    let (w, h) = (width(c) as f32, height(c) as f32);
    let col = (360.0 * s).min(w - 40.0 * s);
    let (x0, x1) = ((w - col) / 2.0, (w + col) / 2.0);
    let top = (h / 2.0 - 170.0 * s).max(12.0 * s);
    let mid = (x0 + x1) / 2.0;
    Form {
        glyph: (w / 2.0, top + 30.0 * s),
        title: [x0 - 40.0 * s, top + 64.0 * s, x1 + 40.0 * s, top + 94.0 * s],
        subtitle: [x0 - 60.0 * s, top + 96.0 * s, x1 + 60.0 * s, top + 136.0 * s],
        name_label: [x0 + 30.0 * s, top + 142.0 * s, x1 - 30.0 * s, top + 160.0 * s],
        name: [x0 + 30.0 * s, top + 162.0 * s, x1 - 30.0 * s, top + 198.0 * s],
        code_label: [x0 + 30.0 * s, top + 206.0 * s, x1 - 30.0 * s, top + 224.0 * s],
        code: [x0 + 30.0 * s, top + 226.0 * s, x1 - 30.0 * s, top + 266.0 * s],
        sas: [x0, top + 150.0 * s, x1, top + 210.0 * s],
        button: [x0 + 30.0 * s, top + 280.0 * s, x1 - 30.0 * s, top + 318.0 * s],
        yes: [x0 + 30.0 * s, top + 280.0 * s, mid - 6.0 * s, top + 318.0 * s],
        no: [mid + 6.0 * s, top + 280.0 * s, x1 - 30.0 * s, top + 318.0 * s],
        note: [x0 - 60.0 * s, top + 326.0 * s, x1 + 60.0 * s, top + 372.0 * s],
    }
}

fn client(hwnd: HWND) -> RECT {
    let mut c = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut c);
    }
    c
}

/// Çocuk pencereler: görüntü oranı bozulmadan ortada; alanlar formdaki yerlerinde.
unsafe fn layout(hwnd: HWND) {
    let c = client(hwnd);
    let Some((video, edits, aspect, s)) =
        with(hwnd, |v| (v.video, [v.name_edit, v.code_edit], v.mac.screen().map_or(DEFAULT_ASPECT, |(w, h)| w as f32 / h.max(1) as f32), v.scale))
    else {
        return;
    };
    let r = macview::fit(&c, aspect);
    let _ = SetWindowPos(video, HWND::default(), r.left, r.top, width(&r), height(&r), SWP_NOZORDER | SWP_NOACTIVATE);
    let f = form_layout(&c, s);
    for (e, b) in edits.iter().zip([f.name, f.code]) {
        let inset = 12.0 * s;
        let th = 26.0 * s;
        let cy = (b[1] + b[3]) / 2.0;
        let _ = SetWindowPos(
            *e,
            HWND::default(),
            (b[0] + inset) as i32,
            (cy - th / 2.0) as i32,
            (b[2] - b[0] - 2.0 * inset) as i32,
            th as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Bağlıyken görüntü, değilken form; oynatıcı bağlantı sürdükçe kalır.
unsafe fn update_mode(hwnd: HWND) {
    let Some((connected, covered, form, video, edits)) = with(hwnd, |v| {
        let state = v.mac.state();
        (matches!(state, State::Connected(_)), v.covered(), matches!(state, State::Idle | State::Failed(_)), v.video, [v.name_edit, v.code_edit])
    }) else {
        return;
    };
    if connected && edits.contains(&GetFocus()) {
        let _ = SetFocus(hwnd);
    }
    // Karşıdaki ekran kilitliyken son kare durmasın: yerine açıklama çizilir, oynatıcı hazır kalır.
    let _ = ShowWindow(video, if connected && !covered { SW_SHOWNA } else { SW_HIDE });
    for e in edits {
        let _ = ShowWindow(e, if form { SW_SHOWNA } else { SW_HIDE });
    }
    if connected {
        let needs = with(hwnd, |v| !v.mac.has_player()).unwrap_or(false);
        if needs && gst::available() {
            let hevc = with(hwnd, |v| v.mac.main_hevc()).unwrap_or(false);
            let player = Player::new(video, hevc);
            with(hwnd, |v| v.mac.set_player(player));
        }
        macview::disable_children(video);
    } else {
        with(hwnd, |v| {
            if v.mac.has_player() {
                v.mac.set_player(None);
            }
        });
        if form && visible(hwnd) && GetForegroundWindow() == hwnd && !edits.contains(&GetFocus()) {
            let _ = SetFocus(edits[1]);
        }
    }
    hub::invalidate(hwnd);
}

unsafe fn show(hwnd: HWND) {
    if look(hwnd) == Look::Mini {
        set_look(hwnd, Look::Normal);
    }
    place(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOW);
    util::bring_front(hwnd);
    resume(hwnd);
}

unsafe fn resume(hwnd: HWND) {
    // Gizliyken duran görüntü sürer (son kare anahtar kareyle gelir).
    with(hwnd, |v| {
        if v.mac.connected() {
            v.mac.pause(false);
            v.paused = false;
        }
    });
    update_mode(hwnd);
    keyswitch::refresh();
    capture(hwnd);
    taskbar::refresh();
}

unsafe fn hide(hwnd: HWND) {
    frame::dismiss(hwnd);
    with(hwnd, |v| {
        v.release_input();
        if v.mac.connected() {
            v.mac.pause(true);
            v.paused = true;
        }
    });
    pchost::before_hide(hwnd);
    let _ = ShowWindow(hwnd, SW_HIDE);
    overlay::update(hwnd, "", false);
    // Yeniden açılınca olağan pencere olarak açılır (Mac penceresindeki gibi).
    set_look(hwnd, Look::Normal);
    taskbar::refresh();
}

unsafe fn destroy(hwnd: HWND) {
    let Some(mut v) = VIEWS.with(|c| {
        let mut list = c.try_borrow_mut().ok()?;
        let i = list.iter().position(|x| x.hwnd == hwnd)?;
        Some(list.remove(i))
    }) else {
        return;
    };
    let _ = KillTimer(hwnd, TIMER_TICK);
    let _ = RevokeDragDrop(hwnd);
    wincap::stop(hwnd);
    overlay::update(hwnd, "", false);
    v.mac.disconnect();
    v.discard_waiting();
    v.mac.set_player(None);
    v.fonts.delete();
    if !v.cursor.is_invalid() {
        let _ = DestroyCursor(v.cursor);
    }
    drop(v);
    let _ = DestroyWindow(hwnd);
    taskbar::refresh();
}

fn refresh(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(hwnd, mac::WM_APP_MAC, WPARAM(0), LPARAM(0));
    }
}

fn edit_text(e: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(e).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = GetWindowTextW(e, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..got.min(n)])
    }
}

/// Form düğmesi: bağlı değilse (kaydedip) bağlan, bağlanırken vazgeç.
unsafe fn go(hwnd: HWND) {
    let Some((state, old, name_edit, code_edit)) = with(hwnd, |v| (v.mac.state(), v.code.clone(), v.name_edit, v.code_edit)) else { return };
    match state {
        State::Idle | State::Failed(_) => {}
        State::Connected(_) => return,
        _ => {
            with(hwnd, |v| {
                v.user_closed = true;
                v.mac.disconnect();
            });
            refresh(hwnd);
            return;
        }
    }
    let name = rdp::clean(&edit_text(name_edit));
    let code: String = edit_text(code_edit).chars().filter(|c| c.is_ascii_digit()).collect();
    let fail = |msg: &str| {
        with(hwnd, |v| v.error = msg.to_string());
        hub::invalidate(hwnd);
    };
    if !valid_code(&code) {
        fail(t("Öbür bilgisayardaki 9 haneli kodu yazın.", "Enter the 9-digit code from the other computer."));
        return;
    }
    let mut entries = list();
    if entries.iter().any(|e| e.code == code) && old.as_deref() != Some(code.as_str()) {
        fail(t("Bu bilgisayar zaten listede.", "This computer is already in the list."));
        return;
    }
    match old.as_ref().and_then(|o| entries.iter_mut().find(|e| &e.code == o)) {
        Some(e) => {
            if e.code != code {
                // Kod başka bir bilgisayarın: eski eşleşme ve gizli ikon kaydı yeni koda geçmez/taşınır.
                Mac::forget_as(Kind::Pc, &e.code);
                set_options(&e.code, None);
                let keys = hidden();
                if keys.contains(&e.code) {
                    write_hidden(rdp::rekey_hidden(&keys, &e.code, &code));
                }
                account::rekey(&account::pc_id(&e.code), &account::pc_id(&code));
            }
            *e = Entry { name, code: code.clone() };
        }
        None => {
            if entries.len() >= MAX_PCS {
                fail(t("Liste dolu.", "The list is full."));
                return;
            }
            entries.push(Entry { name, code: code.clone() });
        }
    }
    let label = entries.iter().find(|e| e.code == code).map(|e| e.label()).unwrap_or_default();
    save_list(entries);
    let wt = util::wide(&label);
    let _ = SetWindowTextW(hwnd, PCWSTR(wt.as_ptr()));
    with(hwnd, |v| {
        v.code = Some(code.clone());
        v.title = label;
        v.error.clear();
        v.user_closed = false;
        v.backoff = Duration::from_secs(3);
        v.decided = false;
        v.mac.set_pc_options(options(&code));
        v.mac.connect(&code);
    });
    refresh(hwnd);
}

/// Panoya girmeyecek inmiş dosyaların geçici klasörü silinir.
fn remove_received(files: &[std::path::PathBuf]) {
    if let Some(dir) = files.first().and_then(|f| f.parent()) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

impl View {
    fn discard_waiting(&mut self) {
        if let Some((files, _)) = self.waiting.take() {
            remove_received(&files);
        }
    }

    fn connected(&self) -> bool {
        self.mac.connected()
    }

    /// Bağlı ama karşıdaki ekran görülemiyor (kilitli, UAC): yerine açıklama çizilir.
    fn covered(&self) -> bool {
        self.connected() && self.mac.pc_screen() != Screen::Open
    }

    /// İlk eşleşmenin doğrulama kodu adımı (henüz onaylanmadı). Önceden eşleşilmiş bilgisayar yalnız izin bekler.
    fn asks_code(&self) -> bool {
        !self.decided && !self.mac.pc_known() && matches!(self.mac.state(), State::Waiting { .. } | State::Confirm { .. })
    }

    fn control_at(&self, pt: (i32, i32)) -> Option<Ctl> {
        if self.connected() {
            return None;
        }
        let f = form_layout(&client(self.hwnd), self.scale);
        if self.asks_code() {
            if hit(&f.yes, pt.0, pt.1) {
                return Some(Ctl::Yes);
            }
            return hit(&f.no, pt.0, pt.1).then_some(Ctl::Button);
        }
        hit(&f.button, pt.0, pt.1).then_some(Ctl::Button)
    }

    fn normalized(&self, (x, y): (i32, i32)) -> (u16, u16) {
        let aspect = self.mac.screen().map_or(DEFAULT_ASPECT, |(w, h)| w as f32 / h.max(1) as f32);
        let c = macview::fit(&client(self.hwnd), aspect);
        let nx = ((x - c.left) as f32 / width(&c).max(1) as f32).clamp(0.0, 1.0);
        let ny = ((y - c.top) as f32 / height(&c).max(1) as f32).clamp(0.0, 1.0);
        ((nx * 65535.0) as u16, (ny * 65535.0) as u16)
    }

    /// Nokta pencerenin içinde mi.
    fn inside(&self, (x, y): (i32, i32)) -> bool {
        let mut c = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut c) };
        util::contains(&c, x, y)
    }

    fn forget_drag(&mut self) {
        self.drag_asked = None;
        self.mac.forget_drag();
    }

    /// Odak gidince karşıda basılı kalan tuş ve düğme bırakılır.
    fn release_input(&mut self) {
        self.fake_ctrl = false;
        self.forget_drag();
        if std::mem::take(&mut self.carrying) {
            // Sürükleme yarıda kesildi (odak gitti): dosyalar sessizce Masaüstü'ne düşmesin.
            ghost::hide();
            self.mac.pc_cancel();
        }
        if !self.connected() {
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

    /// Bağlıyken tuşu karşıya iletir; iletildiyse true.
    fn key(&mut self, scan: u16, down: bool) -> bool {
        if !self.connected() {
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
                // Basılı tek değiştirici Ctrl mi (karşıda Ctrl'e dönen Command kodları); Shift, Alt ve Windows değil.
                let held = |list: &[u16]| self.keys.iter().any(|k| list.contains(k));
                self.mac.pc_key(code, held(&[0x37, 0x36]) && !held(&[0x38, 0x3C, 0x3A, 0x3D, 0x3B, 0x3E]));
                self.keys.push(code);
            }
        } else {
            self.keys.retain(|&k| k != code);
        }
        self.mac.send(mac::key(code, down));
        true
    }

    /// Karşının imleç resmi bu pencerenin ölçeğinde (resim nokta başına 2 piksel gelir). Karşı imlecini gizlediyse
    /// (yazı yazılırken, fare takılı değilken) son şekil kalır: öbür ekranı buradaki imleç yönetiyor, kaybolmasın.
    fn rebuild_cursor(&mut self) {
        let image = self.mac.cursor();
        if image.as_ref().is_some_and(blank) {
            return;
        }
        let new = match image {
            Some(img) => macview::make_cursor(&img, util::scale(self.hwnd) / 2.0),
            None => HCURSOR::default(),
        };
        let old = std::mem::replace(&mut self.cursor, new);
        unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            if GetAncestor(WindowFromPoint(pt), GA_ROOT) == self.hwnd {
                SetCursor(if new.is_invalid() { LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default() } else { new });
            }
            if !old.is_invalid() {
                let _ = DestroyCursor(old);
            }
        }
    }

    /// Kendiliğinden yeniden bağlanma ve durum değişimi; değiştiyse true.
    fn tick(&mut self) -> bool {
        if self.mac.take_codec_changed() && self.mac.has_player() {
            self.mac.set_player(None);
        }
        let _ = self.mac.drop_failed_players();
        let state = self.mac.state();
        if matches!(state, State::Connected(_)) {
            self.reconnect_at = None;
            self.backoff = Duration::from_secs(3);
            unsafe { macview::disable_children(self.video) };
        } else if self.mac.dropped() && !self.user_closed {
            match (self.reconnect_at, self.code.clone()) {
                (None, _) => self.reconnect_at = Some(Instant::now() + self.backoff),
                (Some(at), Some(code)) if Instant::now() >= at => {
                    self.reconnect_at = None;
                    self.backoff = (self.backoff * 2).min(Duration::from_secs(30));
                    self.mac.connect(&code);
                }
                _ => {}
            }
        }
        if matches!(state, State::Idle | State::Searching | State::Failed(_)) {
            self.decided = false;
        }
        let changed = self.seen.as_ref() != Some(&state);
        if changed && matches!(state, State::Failed(_)) {
            self.error.clear();
        }
        self.seen = Some(state);
        // Bağlıyken oynatıcı henüz yoksa (ilk kare, kodek değişimi) kurulsun; çözücü hiç yoksa her turda denenmez.
        changed || (self.connected() && !self.mac.has_player() && gst::available())
    }

    unsafe fn paint(&mut self) {
        let rc = client(self.hwnd);
        let (w, h) = (width(&rc), height(&rc));
        if w <= 0 || h <= 0 {
            return;
        }
        let state = self.mac.state();
        if matches!(state, State::Connected(_)) && self.covered() {
            self.paint_covered(w, h);
            return;
        }
        if matches!(state, State::Connected(_)) {
            let dc = GetDC(self.hwnd);
            FillRect(dc, &rc, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            ReleaseDC(self.hwnd, dc);
            let _ = ValidateRect(self.hwnd, None);
            return;
        }
        let s = self.scale;
        let p = palette(false);
        let f = form_layout(&rc, s);
        let mut c = Canvas::new(w as usize, h as usize);
        c.fill_background(p.bg, 1.0);
        hub::glow(&mut c, f.glyph.0, f.glyph.1, 170.0 * s, p.accent, 0.16);
        draw_pc(&mut c, f.glyph.0, f.glyph.1, s * 2.6, p.accent);
        let form = matches!(state, State::Idle | State::Failed(_));
        let two = self.asks_code();
        let known = self.mac.pc_known();
        let (title, subtitle, button, note, note_color) = match &state {
            State::Waiting { name, sas } if known => (
                t("İzin bekleniyor", "Waiting for permission").to_string(),
                tf("{} ekranında \"İzin ver\"e basılması bekleniyor.", "Waiting for \"Allow\" to be clicked on {}.", &[name]),
                t("Vazgeç", "Cancel"),
                // Eski sürüm, adres değişince eşleşilmiş cihaz için de kod gösterir.
                tf("Orada bir kod görünüyorsa bu olmalı: {}", "If a code is shown there, it must be: {}", &[sas]),
                p.secondary,
            ),
            State::Waiting { name, .. } => (
                t("Doğrulama kodu", "Verification code").to_string(),
                tf("{} ekranındaki kod bu mu?", "Is this the code on {}'s screen?", &[name]),
                t("Vazgeç", "Cancel"),
                if self.decided {
                    t("Şimdi öbür bilgisayarda \"Evet\"e basın.", "Now click \"Yes\" on the other computer.").to_string()
                } else {
                    t(
                        "Aynıysa burada \"Kodlar aynı\"ya, öbür bilgisayarda \"Evet\"e basın.",
                        "If it matches, click \"Codes match\" here and \"Yes\" on the other computer.",
                    )
                    .to_string()
                },
                p.secondary,
            ),
            State::Confirm { name, .. } => (
                t("Doğrulama kodu", "Verification code").to_string(),
                tf("{} ekranındaki kod bu mu?", "Is this the code on {}'s screen?", &[name]),
                t("Vazgeç", "Cancel"),
                t(
                    "Kod farklıysa Vazgeç'e basın: ağdaki başka bir cihaz kendini o bilgisayar gibi gösteriyor olabilir.",
                    "If the code differs, click Cancel: another device on the network may be posing as that computer.",
                )
                .to_string(),
                p.secondary,
            ),
            State::Searching | State::Connecting(_) => {
                (t("Bağlanılıyor…", "Connecting…").to_string(), self.title.clone(), t("Vazgeç", "Cancel"), String::new(), p.secondary)
            }
            State::Failed(why) => (
                self.title.clone(),
                t(
                    "Öbür bilgisayarda Ayna > Ayarlar > \"Bu bilgisayarı paylaş\"taki 9 haneli kod.",
                    "The 9-digit code from Ayna > Settings > \"Share this computer\" on the other computer.",
                )
                .to_string(),
                t("Yeniden bağlan", "Reconnect"),
                if self.error.is_empty() { why.clone() } else { self.error.clone() },
                p.danger,
            ),
            _ => (
                if self.code.is_some() { self.title.clone() } else { t("Windows bilgisayara bağlan", "Connect to a Windows computer").to_string() },
                t(
                    "Öbür bilgisayarda Ayna > Ayarlar > \"Bu bilgisayarı paylaş\"taki 9 haneli kod.",
                    "The 9-digit code from Ayna > Settings > \"Share this computer\" on the other computer.",
                )
                .to_string(),
                t("Bağlan", "Connect"),
                if !self.error.is_empty() {
                    self.error.clone()
                } else if gst::available() {
                    String::new()
                } else {
                    t("Görüntü çözücü yok (bin\\uxplay): GitHub'daki AynaMerkezi-Windows.zip'i kullanın.", "Video decoder missing (bin\\uxplay): use AynaMerkezi-Windows.zip from GitHub.").into()
                },
                p.danger,
            ),
        };
        if form {
            card_bg(&mut c, f.name, p.field, 10.0 * s);
            card_bg(&mut c, f.code, p.field, 12.0 * s);
        }
        let shade = |ctl: Ctl| if self.pressed == Some(ctl) { 0.75 } else if self.hover == Some(ctl) { 0.9 } else { 1.0 };
        if two {
            card_bg_alpha(&mut c, f.yes, p.accent, 12.0 * s, shade(Ctl::Yes));
            card_bg_alpha(&mut c, f.no, p.switch_off, 12.0 * s, shade(Ctl::Button));
        } else {
            card_bg_alpha(&mut c, f.button, if form { p.accent } else { p.switch_off }, 12.0 * s, shade(Ctl::Button));
        }
        let fonts = &self.fonts;
        hub::blit(self.hwnd, w, h, &c, |mem| {
            text(mem, fonts.title, p.text, &title, f.title, DT_CENTER | DT_END_ELLIPSIS);
            let wrap = |mem: HDC, font: HFONT, color: [f32; 3], s: &str, b: [f32; 4]| {
                if s.is_empty() {
                    return;
                }
                let mut r = to_rect(&b);
                let old = SelectObject(mem, font);
                SetTextColor(mem, colorref(color));
                let mut t: Vec<u16> = s.encode_utf16().collect();
                DrawTextW(mem, &mut t, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
                SelectObject(mem, old);
            };
            wrap(mem, fonts.small, p.secondary, &subtitle, f.subtitle);
            if form {
                text(mem, fonts.small, p.secondary, t("Ad (isteğe bağlı)", "Name (optional)"), f.name_label, DT_LEFT);
                text(mem, fonts.small, p.secondary, t("Kod", "Code"), f.code_label, DT_LEFT);
            }
            if let (State::Waiting { sas, .. } | State::Confirm { sas, .. }, false) = (&state, known) {
                text(mem, fonts.big, p.text, sas, f.sas, DT_CENTER);
            }
            if two {
                text(mem, fonts.body, p.on_accent, t("Kodlar aynı", "Codes match"), f.yes, DT_CENTER);
                text(mem, fonts.body, p.text, t("Vazgeç", "Cancel"), f.no, DT_CENTER);
            } else {
                text(mem, fonts.body, if form { p.on_accent } else { p.text }, button, f.button, DT_CENTER);
            }
            wrap(mem, fonts.small, note_color, &note, f.note);
        });
    }

    /// Karşıdaki ekran kilitliyken görüntünün yerine: ne olduğu ve bağlantının sürdüğü.
    unsafe fn paint_covered(&self, w: i32, h: i32) {
        let (title, note) = match self.mac.pc_screen() {
            Screen::Locked => (
                t("Ekran kilitli", "The screen is locked"),
                t(
                    "Bağlantı sürüyor; öbür bilgisayarın kilidi açılınca görüntü geri gelir.",
                    "The connection stays open; the picture returns when the other computer is unlocked.",
                ),
            ),
            Screen::Secure => (
                t("Güvenli ekran açık", "A secure screen is open"),
                t(
                    "Öbür bilgisayarda yönetici onayı ya da oturum açma ekranı var; buradan görülemez ve kontrol edilemez.",
                    "The other computer is showing an administrator prompt or the sign-in screen; it cannot be seen or controlled from here.",
                ),
            ),
            _ => (
                t("Görüntü alınamıyor", "No picture right now"),
                t(
                    "Öbür bilgisayarın ekranı şu an yakalanamıyor; bağlantı sürüyor, yeniden deneniyor.",
                    "The other computer's screen cannot be captured right now; the connection stays open and it is being retried.",
                ),
            ),
        };
        let s = self.scale;
        let p = palette(false);
        let mut c = Canvas::new(w as usize, h as usize);
        c.fill_background(p.bg, 1.0);
        let (wf, mid) = (w as f32, h as f32 / 2.0);
        draw_pc(&mut c, wf / 2.0, mid - 46.0 * s, s * 2.2, p.secondary);
        let side = ((wf - 380.0 * s) / 2.0).max(12.0 * s);
        hub::blit(self.hwnd, w, h, &c, |mem| {
            text(mem, self.fonts.title, p.text, title, [side, mid - 14.0 * s, wf - side, mid + 16.0 * s], DT_CENTER | DT_END_ELLIPSIS);
            let old = SelectObject(mem, self.fonts.small);
            SetTextColor(mem, colorref(p.secondary));
            let mut r = to_rect(&[side, mid + 20.0 * s, wf - side, h as f32 - 4.0 * s]);
            let mut line: Vec<u16> = note.encode_utf16().collect();
            DrawTextW(mem, &mut line, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(mem, old);
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Pencere işlevi.

/// Ad ve kod alanları: Enter bağlanır, Tab öbür alana, Esc pencereyi gizler.
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CHAR && matches!(wp.0, 0x09 | 0x0D | 0x1B) {
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN {
        let parent = GetParent(hwnd).unwrap_or_default();
        match wp.0 {
            0x0D => {
                let _ = PostMessageW(parent, WM_APP_GO, WPARAM(0), LPARAM(0));
                return LRESULT(0);
            }
            0x1B => {
                hide(parent);
                return LRESULT(0);
            }
            0x09 => {
                if let Some([a, b]) = with(parent, |v| [v.name_edit, v.code_edit]) {
                    let _ = GetKeyState(VK_SHIFT.0 as i32);
                    let next = if hwnd == a { b } else { a };
                    let _ = SetFocus(next);
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }
    let prev: WNDPROC = std::mem::transmute(EDIT_PREV.with(|p| p.get()));
    CallWindowProcW(prev, hwnd, msg, wp, lp)
}

const WM_APP_GO: u32 = WM_APP + 81;

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // AltGr: Windows sağ Alt'tan önce sahte bir sol Ctrl gönderir; karşıya Ctrl gitmesin.
    if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && ((lp.0 >> 16) & 0x1FF) == 0x1D {
        let mut next = MSG::default();
        let altgr = PeekMessageW(&mut next, hwnd, WM_KEYDOWN, WM_SYSKEYDOWN, PM_NOREMOVE).as_bool()
            && ((next.lParam.0 >> 16) & 0x1FF) == 0x138
            && next.time == GetMessageTime() as u32;
        if altgr {
            with(hwnd, |v| v.fake_ctrl = true);
            return LRESULT(0);
        }
    }
    let connected = with(hwnd, |v| v.connected()).unwrap_or(false);
    match msg {
        WM_PAINT => {
            with(hwnd, |v| v.paint());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_CTLCOLOREDIT => {
            let dc = HDC(wp.0 as _);
            let p = palette(false);
            SetTextColor(dc, colorref(p.text));
            SetBkColor(dc, colorref(p.field));
            LRESULT(EDIT_BRUSH.with(|b| b.get()))
        }
        WM_TIMER if wp.0 == TIMER_CLIP => {
            let _ = KillTimer(hwnd, TIMER_CLIP);
            clipboard_changed(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            if with(hwnd, |v| v.tick()) == Some(true) {
                after_state(hwnd);
            }
            show_progress(hwnd);
            fetch_copied(hwnd);
            files_waiting(hwnd);
            update_overlay(hwnd);
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE => {
            with(hwnd, |v| v.clip_retries = 10);
            clipboard_changed(hwnd);
            LRESULT(0)
        }
        mac::WM_APP_CLIP => {
            clipboard_received(hwnd);
            files_waiting(hwnd);
            LRESULT(0)
        }
        mac::WM_APP_FILES => {
            files_event(hwnd, wp.0);
            LRESULT(0)
        }
        wincap::WM_APP_CAPTURED => {
            wincap::tell(hwnd);
            LRESULT(0)
        }
        mac::WM_APP_MAC => {
            with(hwnd, |v| v.tick());
            after_state(hwnd);
            match with(hwnd, |v| v.mac.take_pc_notice()).flatten() {
                Some(pchost::NOTICE_ELEVATED) => {
                    say(hwnd, t("Bu pencere yönetici izniyle çalışıyor; buradan kontrol edilemez.", "This window runs as administrator; it cannot be controlled from here."));
                }
                Some(pchost::NOTICE_DISPLAYS) => {
                    say(
                        hwnd,
                        t(
                            "Öbür bilgisayardaki kapalı monitörler devre dışı: her şey bu ekranda.",
                            "The monitors that are off on the other computer are disabled: everything is on this screen.",
                        ),
                    );
                }
                Some(pchost::NOTICE_ONLY) => {
                    say(
                        hwnd,
                        t(
                            "Öbür bilgisayarda yalnız bu ekran açık. Aynı düğmeyle, bağlantı bitince ya da orada biri kullanınca ötekiler geri gelir.",
                            "Only this screen is on at the other computer. The others return with the same button, when you disconnect, or when someone uses it there.",
                        ),
                    );
                }
                Some(pchost::NOTICE_ALL) => {
                    say(hwnd, t("Öbür bilgisayarın bütün ekranları yeniden açık.", "All screens of the other computer are on again."));
                }
                Some(pchost::NOTICE_ONLY_FAILED) => {
                    say(hwnd, t("Öbür bilgisayarın ekran düzeni değiştirilemedi.", "The other computer's screen layout could not be changed."));
                }
                Some(pchost::NOTICE_PASTE_READY) => {
                    say(hwnd, t("Dosyalar öbür bilgisayarda hazır: yeniden Ctrl+V'ye basın.", "The files are ready on the other computer: press Ctrl+V again."));
                }
                _ => {}
            }
            LRESULT(0)
        }
        mac::WM_APP_CURSOR => {
            with(hwnd, |v| v.rebuild_cursor());
            LRESULT(0)
        }
        WM_APP_GO => {
            go(hwnd);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let ht = (lp.0 & 0xFFFF) as u16;
            if connected && (ht == HTCLIENT as u16 || ht == HTERROR as u16) {
                if let Some(c) = with(hwnd, |v| v.cursor).filter(|c| !c.is_invalid()) {
                    SetCursor(c);
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SIZE => {
            layout(hwnd);
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            if visible(hwnd) {
                place(hwnd);
            }
            with(hwnd, |v| v.rebuild_cursor());
            LRESULT(0)
        }
        WM_CLOSE => {
            hide(hwnd);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF == 0 {
                with(hwnd, |v| v.release_input());
            } else {
                // Küçük kopyalar şimdiden gider: karşıda sağ tık › Yapıştır da çalışsın.
                with(hwnd, |v| v.mac.prepare_paste());
                // Pencere arkadayken karşıda kopyalananlar.
                let _ = PostMessageW(hwnd, mac::WM_APP_CLIP, WPARAM(0), LPARAM(0));
                let focus = with(hwnd, |v| (matches!(v.mac.state(), State::Idle | State::Failed(_)), v.code_edit));
                match focus {
                    Some((true, edit)) => {
                        let _ = SetFocus(edit);
                    }
                    _ => {
                        let _ = SetFocus(hwnd);
                    }
                }
            }
            taskbar::refresh();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            with(hwnd, |v| v.release_input());
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let pt = point(lp);
            let repaint = with(hwnd, |v| {
                if !v.tracking {
                    v.tracking = true;
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                if v.connected() {
                    if v.carrying {
                        ghost::follow();
                        return false;
                    }
                    // Basılı fareyle pencereden çıkıldı: öbür bilgisayarda dosya sürükleniyorsa buraya alınır. Süren
                    // bir aktarım bölünmez.
                    if v.buttons == 1 && v.drag_asked.is_none() && !v.inside(pt) && v.mac.pc_shares() && v.mac.incoming_purpose().is_none() {
                        v.drag_asked = Some(Instant::now());
                        v.mac.query_drag();
                    }
                    let pos = v.normalized(pt);
                    v.last_pos = pos;
                    v.mac.send(mac::mouse_move(pos.0, pos.1));
                    return false;
                }
                let h = v.control_at(pt);
                std::mem::replace(&mut v.hover, h) != h
            });
            if repaint == Some(true) {
                hub::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(hwnd, |v| {
                v.tracking = false;
                v.hover = None;
            });
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let down = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN);
            let button: u8 = match msg {
                WM_LBUTTONDOWN | WM_LBUTTONUP => 0,
                WM_RBUTTONDOWN | WM_RBUTTONUP => 1,
                _ => 2,
            };
            let pt = point(lp);
            if connected {
                let mut dropped = false;
                let release = with(hwnd, |v| {
                    if button == 0 && !down && std::mem::take(&mut v.carrying) {
                        // Karşıya bırakma zaten bildirildi. Pencereye geri getirildiyse vazgeçildi.
                        ghost::hide();
                        v.forget_drag();
                        if v.inside(pt) {
                            v.mac.pc_cancel();
                            dropped = true;
                        }
                        return v.buttons == 0;
                    }
                    if button == 0 {
                        v.forget_drag();
                    }
                    let pos = v.normalized(pt);
                    v.last_pos = pos;
                    if down {
                        v.buttons |= 1 << button;
                    } else {
                        v.buttons &= !(1 << button);
                    }
                    v.mac.send(mac::mouse_button(button, down, pos.0, pos.1));
                    if button == 1 && down {
                        v.mac.pc_menu_click();
                    }
                    v.buttons == 0
                });
                if dropped {
                    toast::show(hwnd, t("Sürükleme iptal edildi.", "Drag cancelled."));
                }
                if down {
                    SetCapture(hwnd);
                } else if release == Some(true) {
                    let _ = ReleaseCapture();
                }
                return LRESULT(0);
            }
            if button != 0 {
                return LRESULT(0);
            }
            if down {
                with(hwnd, |v| v.pressed = v.control_at(pt));
                hub::invalidate(hwnd);
                return LRESULT(0);
            }
            let clicked = with(hwnd, |v| {
                let p = v.pressed.take();
                (p == v.control_at(pt)).then_some(p).flatten()
            })
            .flatten();
            hub::invalidate(hwnd);
            match clicked {
                Some(Ctl::Button) => go(hwnd),
                Some(Ctl::Yes) => {
                    with(hwnd, |v| {
                        v.decided = true;
                        v.mac.confirm(true);
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with(hwnd, |v| {
                if v.buttons != 0 || v.carrying {
                    v.release_input();
                }
                v.pressed = None;
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            // Bir tekerlek çentiği (120) ≈ 3 satır (Mac penceresindeki ölçek).
            let px = (delta * 36 / 120).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            with(hwnd, |v| {
                if v.connected() {
                    v.mac.send(if msg == WM_MOUSEWHEEL { mac::scroll(0, px) } else { mac::scroll(px, 0) });
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
            // Geçiş tuşu bekleniyor: yazılanlar karşıya gitmez, karşıda basılı kalan bırakılır.
            if keyswitch::blocked(hwnd) {
                with(hwnd, |v| v.release_input());
                // Alt+F4 ve Alt+boşluk bu pencere içindir.
                return if matches!(msg, WM_SYSKEYDOWN | WM_SYSKEYUP) { DefWindowProcW(hwnd, msg, wp, lp) } else { LRESULT(0) };
            }
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let scan = ((lp.0 >> 16) & 0xFF) as u16 | if (lp.0 >> 24) & 1 == 1 { 0xE000 } else { 0 };
            if with(hwnd, |v| v.key(scan, down)).unwrap_or(false) {
                return LRESULT(0);
            }
            if msg == WM_KEYDOWN && wp.0 == 0x1B {
                hide(hwnd);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        // Tuşlar karşıya gidince bip sesi ve Alt menüsü olmasın.
        WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR if connected => LRESULT(0),
        WM_SYSCOMMAND if (wp.0 & 0xFFF0) == SC_KEYMENU as usize && connected => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Bağlantı durumu değişti: yer (görüntü oranı gelmiş olabilir), kip, çizim, ikon göstergesi.
unsafe fn after_state(hwnd: HWND) {
    let shown = visible(hwnd);
    if shown {
        place(hwnd);
    }
    update_mode(hwnd);
    // Gizliyken (yeniden) bağlandı: görüntü duraklatılır; görünürken duraklatılmışsa anahtar kareyle sürer
    // (Mac penceresindeki `update_pause` gibi).
    with(hwnd, |v| {
        if v.mac.connected() {
            if !shown {
                v.mac.pause(true);
                v.paused = true;
            } else if v.paused {
                v.mac.pause(false);
                v.paused = false;
            }
        }
    });
    if shown {
        keyswitch::refresh();
        capture(hwnd);
    }
    taskbar::refresh();
}

fn look(hwnd: HWND) -> Look {
    with(hwnd, |v| v.look).unwrap_or(Look::Normal)
}

unsafe fn set_look(hwnd: HWND, next: Look) {
    let was = with(hwnd, |v| std::mem::replace(&mut v.look, next)).unwrap_or(next);
    if (was == Look::Mini) != (next == Look::Mini) {
        let level = if next == Look::Mini { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(hwnd, level, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Tam ekran ya da mini görünüm; zaten öyleyse olağan görünüme döner (Mac penceresindeki gibi).
unsafe fn toggle_look(hwnd: HWND, want: Look) {
    let next = if visible(hwnd) && look(hwnd) == want { Look::Normal } else { want };
    set_look(hwnd, next);
    if next == Look::Mini {
        place(hwnd);
        // Çalışılan pencerenin odağı alınmaz.
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        resume(hwnd);
    } else {
        show(hwnd);
    }
}

// Görev çubuğu ikonunun sağ tık paneli (`panel`).

/// Bağlı, bağlanıyor ya da yeniden bağlanmayı bekliyor: panel "Bağlantıyı kes" gösterir.
fn live(code: &str) -> Option<HWND> {
    find(code).filter(|h| with(*h, |v| v.reconnect_at.is_some() || !matches!(v.mac.state(), State::Idle | State::Failed(_))) == Some(true))
}

pub fn panel_info(code: &str) -> Option<panel::Info> {
    let entry = list().into_iter().find(|e| e.code == code)?;
    Some(panel::Info {
        title: tf("{} ekran boyutu", "{} screen size", &[&entry.label()]),
        size: account::size(&account::pc_id(code)),
        sound: sound(code),
        connected: live(code).is_some(),
        open: t("Bağlan", "Connect"),
        extras: vec![panel::Extra { label: t("Görüntü ve özellikler…", "Display and features…"), menu: true }],
    })
}

/// Hoparlör düğmesi: bu bilgisayarın sesi burada çalsın mı. Karşıdaki Ayna sesi bilmiyorsa soluk.
fn sound(code: &str) -> panel::Sound {
    let old = find(code).and_then(|h| with(h, |v| v.connected() && v.mac.pc_caps() & CAP_AUDIO == 0)).unwrap_or(false);
    if old {
        return panel::Sound { muted: None, note: t("Ses için öbür bilgisayardaki Ayna'yı güncelleyin", "Update Ayna on the other computer for sound") };
    }
    let on = options(code).sound;
    panel::Sound { muted: Some(!on), note: if on { t("Ses açık", "Sound is on") } else { t("Ses kapalı", "Sound is off") } }
}

pub fn panel_act(code: &str, a: panel::Act) {
    // Pencere yoksa açılır; bağlı değilse bağlanılır.
    let open = || unsafe {
        let h = find(code).or_else(|| create(Some(code.to_string())));
        if let Some(h) = h {
            start(h);
        }
        h
    };
    unsafe {
        match a {
            panel::Act::Size(pct) => {
                account::set_size(&account::pc_id(code), pct);
                if let Some(h) = frame(code) {
                    place(h);
                }
            }
            panel::Act::Connection => match live(code) {
                Some(h) => {
                    disconnect(h);
                    // Mini ya da tam ekranda boş bir form kalmasın.
                    if visible(h) && look(h) != Look::Normal {
                        set_look(h, Look::Normal);
                        place(h);
                    }
                }
                None => {
                    if let Some(h) = open() {
                        show(h);
                    }
                }
            },
            panel::Act::Full | panel::Act::Mini => {
                if let Some(h) = open() {
                    toggle_look(h, if a == panel::Act::Full { Look::Full } else { Look::Mini });
                }
            }
            panel::Act::Sound => {
                let mut o = options(code);
                o.sound = !o.sound;
                set_options(code, Some(o));
            }
            panel::Act::Extra(_) => features_menu(code),
        }
    }
}

/// Ekranın özellikler menüsü: ortak satırlar ve bu bilgisayarın anahtarları.
fn features_menu(code: &str) {
    let own = features(code).into_iter().map(|(label, id, on)| menu::check(label, id, on)).collect();
    if let Some(id) = screens::open_menu(&Device::Pc(code.to_string()), own) {
        toggle_feature(code, id);
    }
}

/// Son 30 saniye isteniyorsa yakalama başlar.
fn capture(hwnd: HWND) {
    if let Some(s) = screens::visible().into_iter().find(|s| s.frame == hwnd) {
        screens::apply_replay(&s);
    }
}

/// Kullanıcı kesti: kendiliğinden yeniden bağlanılmaz.
unsafe fn disconnect(hwnd: HWND) {
    with(hwnd, |v| {
        v.user_closed = true;
        v.reconnect_at = None;
        v.release_input();
        v.mac.disconnect();
    });
    refresh(hwnd);
}

// ---------------------------------------------------------------------------------------------
// Pano, dosyalar, kare hızı göstergesi.

fn say(hwnd: HWND, text: &str) {
    if visible(hwnd) {
        toast::show(hwnd, text);
    }
}

/// Bu bilgisayarda bir şey kopyalandı: paylaşan bağlı bilgisayara gider (dosyaların yalnız haberi). Pano okumak ileti
/// pompalayabilir: durum ödünç alınmadan yapılır.
fn clipboard_changed(hwnd: HWND) {
    let Some((shares, written)) = with(hwnd, |v| (v.mac.pc_shares(), v.clip_written)) else { return };
    if !shares {
        // Paylaşım sonra açılınca eski dosyalar önerilmesin.
        with(hwnd, |v| v.mac.offer_files(Vec::new()));
        return;
    }
    let seq = unsafe { GetClipboardSequenceNumber() };
    if seq == written {
        return;
    }
    // Burada daha yeni bir içerik var: karşıdan gelip bekleyenler eskidi.
    with(hwnd, |v| {
        v.mac.drop_pc_clip();
        v.discard_waiting();
    });
    if clipboard::is_remote(seq) {
        // Başka bir uzak ekrandan geldi: bu bilgisayara iletilmez, önceki teklif de geçersizdir.
        with(hwnd, |v| {
            v.clip_digest = 0;
            v.mac.forget_copied();
            v.mac.offer_files(Vec::new());
        });
        return;
    }
    let read = clipboard::read();
    if matches!(read, clipboard::Read::Busy) {
        let again = with(hwnd, |v| {
            v.clip_retries = v.clip_retries.saturating_sub(1);
            v.clip_retries > 0
        });
        if again == Some(true) {
            unsafe { SetTimer(hwnd, TIMER_CLIP, 150, None) };
        }
        return;
    }
    let front = front(hwnd);
    with(hwnd, |v| {
        // Daha yeni bir kopya var: karşıda kopyalanan dosyalar artık beklenmez.
        v.mac.forget_copied();
        let (files, clip) = match read {
            clipboard::Read::Files(files) => (files, None),
            clipboard::Read::Clip(clip) => (Vec::new(), Some(clip)),
            _ => (Vec::new(), None),
        };
        v.mac.offer_files(files);
        if front {
            v.mac.prepare_paste();
        }
        // Karşıdan geleni bir pano yöneticisi yeniden yazdıysa geri gitmez.
        let echo = v.clip_digest;
        v.clip_digest = 0;
        if let Some(clip) = clip.filter(|c| c.digest() != echo) {
            let kind = clip.kind();
            let data = match clip {
                clipboard::Clip::Text(s) => s.into_bytes(),
                clipboard::Clip::Image(b) => b,
            };
            v.mac.send_clipboard(kind, data);
        }
    });
}

fn front(hwnd: HWND) -> bool {
    unsafe { GetForegroundWindow() == hwnd }
}

/// Karşıda bir şey kopyalandı: bu pencere öndeyken bu bilgisayarın panosuna yazılır, arkadayken öne gelene dek bekler.
fn clipboard_received(hwnd: HWND) {
    let Some(clip) = with(hwnd, |v| v.mac.take_pc_clip(front(hwnd)).filter(|_| v.mac.pc_shares())).flatten() else { return };
    if let Some(seq) = clipboard::write_remote(hwnd, &clip) {
        mac::keep_for_clipboard(None);
        with(hwnd, |v| {
            v.clip_written = seq;
            v.clip_digest = clip.digest();
            v.mac.offer_files(Vec::new());
        });
        history::add(history::Entry::Clip(clip), true);
    }
}

/// Karşıda kopyalanan dosyalar: küçükler bu pencere öndeyken hemen, büyükler kullanıcı orada kopyalayıp bu pencereden
/// çıkınca alınır (orada kopyalanıp orada yapıştırılan büyük dosya boşuna inmesin). Kurallar `mac::pc`de.
fn fetch_copied(hwnd: HWND) {
    let Some((plan, count)) = with(hwnd, |v| {
        let ready = v.connected() && v.mac.incoming_purpose().is_none() && v.waiting.is_none();
        ready.then(|| v.mac.pc_fetch_plan(front(hwnd))).flatten()
    })
    .flatten() else {
        return;
    };
    match plan {
        Fetch::Wait => {}
        Fetch::Auto => {
            with(hwnd, |v| v.mac.pc_fetch(true));
        }
        Fetch::Asked => {
            if with(hwnd, |v| v.mac.pc_fetch(false)) == Some(true) {
                say(hwnd, &tf("Orada kopyalanan {} dosya alınıyor…", "Receiving {} files copied there…", &[&count]));
            }
        }
        Fetch::TooBig | Fetch::Unasked | Fetch::Forget => {
            with(hwnd, |v| v.mac.forget_copied());
            if plan == Fetch::TooBig {
                say(hwnd, t("Orada kopyalanan dosyalar 2 GB'tan büyük: alınmadı.", "The files copied there are over 2 GB: not received."));
            } else if plan == Fetch::Unasked {
                say(hwnd, t("Oradaki dosyalar alınmadı: o pencerede Ctrl+C ile kopyalayın.", "The files there were not received: copy them with Ctrl+C in that window."));
            }
        }
    }
}

/// İnen dosyalar Gezgin'de kopyalanmış gibi panoya girer.
fn files_to_clipboard(hwnd: HWND, files: Vec<std::path::PathBuf>, tell: bool) {
    let Some(seq) = clipboard::write_files_remote(hwnd, &files) else { return };
    mac::keep_for_clipboard(files[0].parent().map(|p| p.to_path_buf()));
    with(hwnd, |v| {
        v.clip_written = seq;
        v.clip_digest = 0;
        v.mac.offer_files(Vec::new());
    });
    if tell {
        say(hwnd, &tf("{} öğe hazır: Ctrl+V ile yapıştırın.", "{} items are ready: press Ctrl+V.", &[&files.len()]));
    }
}

/// Pencere arkadayken inmiş dosyalar: öne gelince panoya, uzun beklerse silinir.
fn files_waiting(hwnd: HWND) {
    let files = with(hwnd, |v| {
        if v.waiting.as_ref().is_some_and(|w| w.1.elapsed() > mac::HOLD) {
            v.discard_waiting();
        }
        if front(hwnd) { v.waiting.take().map(|w| w.0) } else { None }
    })
    .flatten();
    if let Some(files) = files {
        files_to_clipboard(hwnd, files, false);
    }
}

/// Öbür bilgisayarda dosya sürükleniyormuş: oradaki sürükleme iptal edilir (Esc, sonra bırakma; bir yere düşmesin),
/// dosyalar alınır. Yalnız fare hâlâ basılı ve pencerenin dışındaysa: sıradan bir seçimden yararlanan karşı taraf
/// buraya dosya bırakamasın.
fn drag_listed(hwnd: HWND) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = ScreenToClient(hwnd, &mut pt);
    }
    let shown = with(hwnd, |v| {
        let fresh = v.drag_asked.take().is_some_and(|t| t.elapsed() < DRAG_ANSWER);
        if !fresh || v.buttons & 1 == 0 || v.inside((pt.x, pt.y)) {
            v.mac.pc_cancel();
            return None;
        }
        v.carrying = true;
        v.mac.send(mac::key(0x35, true));
        v.mac.send(mac::key(0x35, false));
        let (x, y) = v.last_pos;
        v.mac.send(mac::mouse_button(0, false, x, y));
        v.buttons &= !1;
        let preview = v.mac.dragged_preview();
        v.mac.request_dragged();
        preview
    })
    .flatten();
    if let Some((name, folder, items)) = shown {
        ghost::show(&name, folder, items);
    }
}

/// Sürüklenen dosyalar indi: fare hâlâ basılıysa sürükleme burada sürer, değilse Masaüstü'ne kaydedilir.
fn drag_ready(hwnd: HWND) {
    let Some((items, carrying)) = with(hwnd, |v| {
        v.mac.pc_received();
        v.forget_drag();
        (v.mac.take_dragged(), std::mem::take(&mut v.carrying))
    }) else {
        return;
    };
    ghost::hide();
    if carrying {
        unsafe {
            let _ = ReleaseCapture();
        }
    }
    if items.is_empty() {
        say(hwnd, t("Öbür bilgisayardan dosyalar alınamadı.", "Could not receive files from the other computer."));
    } else if carrying && unsafe { GetAsyncKeyState(0x01) } < 0 {
        dragout::drag(hwnd, &items);
    } else {
        say(hwnd, &macview::save_to_desktop(&items));
    }
}

fn files_event(hwnd: HWND, what: usize) {
    let dragged = with(hwnd, |v| v.mac.incoming_purpose()).flatten() == Some(mac::Purpose::Drag);
    match what {
        mac::FILES_LISTED if dragged => drag_listed(hwnd),
        mac::FILES_READY if dragged => drag_ready(hwnd),
        mac::FILES_COPIED => {
            // Yalnız en son kopya bekletilir.
            with(hwnd, |v| v.discard_waiting());
            fetch_copied(hwnd);
        }
        mac::FILES_LISTED => {
            with(hwnd, |v| v.mac.request_dragged());
        }
        mac::FILES_READY => {
            let Some((files, wanted, asked)) = with(hwnd, |v| {
                let wanted = v.mac.copied();
                v.mac.forget_copied();
                v.mac.pc_received();
                (v.mac.take_dragged(), wanted, v.mac.pc_asked())
            }) else {
                return;
            };
            // Bu arada burada daha yeni bir şey kopyalandı ya da vazgeçildi.
            let Some((_, bytes)) = wanted else {
                remove_received(&files);
                return;
            };
            if files.is_empty() {
                say(hwnd, t("Öbür bilgisayardan dosyalar alınamadı.", "Could not receive files from the other computer."));
            } else if asked || front(hwnd) {
                files_to_clipboard(hwnd, files, bytes > mac::SMALL_COPY);
            } else {
                with(hwnd, |v| v.waiting = Some((files, Instant::now())));
            }
        }
        mac::FILES_NOTE => {
            if let Some(note) = with(hwnd, |v| v.mac.take_note()).flatten() {
                say(hwnd, &note);
            }
        }
        _ => {}
    }
}

/// Dosya pencerenin üstünde sürükleniyor: bırakılabilir mi.
fn drop_hover(hwnd: HWND, _x: i32, _y: i32, _count: usize, _folder: bool, _name: &str, enter: bool) -> bool {
    let Some((connected, shares, covered)) = with(hwnd, |v| (v.connected(), v.mac.pc_shares(), v.covered())) else { return false };
    if enter && connected && !shares {
        say(
            hwnd,
            t(
                "Dosya paylaşımı kapalı: ikonun menüsünden ve öbür bilgisayardaki Ayna ayarlarından açılır.",
                "File sharing is off: turn it on in the icon's menu and in Ayna's settings on the other computer.",
            ),
        );
    }
    shares && !covered
}

/// Bırakıldı: karşıda o noktadaki klasöre (Gezgin penceresi, masaüstü) ya da İndirilenler'e gider.
fn drop_files(hwnd: HWND, x: i32, y: i32, paths: Vec<std::path::PathBuf>) -> bool {
    let mut pt = POINT { x, y };
    unsafe {
        let _ = ScreenToClient(hwnd, &mut pt);
    }
    let sent = with(hwnd, |v| {
        let (nx, ny) = v.normalized((pt.x, pt.y));
        v.mac.pc_shares() && v.mac.send_files(paths, nx, ny)
    })
    .unwrap_or(false);
    if sent {
        say(hwnd, t("Öbür bilgisayara gönderiliyor…", "Sending to the other computer…"));
    }
    sent
}

/// Uzun süren aktarımda yüzde.
fn show_progress(hwnd: HWND) {
    let text = with(hwnd, |v| {
        let Some((sending, done, total)) = v.mac.pc_progress() else {
            v.progress_at = None;
            return None;
        };
        // İlk anda gösterilmez: küçük dosyalar zaten biter.
        if v.progress_at.get_or_insert_with(Instant::now).elapsed() < PROGRESS_EVERY {
            return None;
        }
        v.progress_at = Some(Instant::now());
        let percent = if total == 0 { 100 } else { (done as f64 * 100.0 / total as f64) as u32 };
        let (done, total) = (done >> 20, total >> 20);
        Some(if sending {
            tf("Gönderiliyor: %{} ({} / {} MB). İptal: ikonun menüsü.", "Sending: {}% ({} / {} MB). To cancel, use the icon's menu.", &[&percent, &done, &total])
        } else {
            tf("Alınıyor: %{} ({} / {} MB). İptal: ikonun menüsü.", "Receiving: {}% ({} / {} MB). To cancel, use the icon's menu.", &[&percent, &done, &total])
        })
    })
    .flatten();
    if let Some(text) = text {
        say(hwnd, &text);
    }
}

/// Tam ekranda köşedeki kare hızı ve gecikme (Mac penceresindeki gibi).
fn update_overlay(hwnd: HWND) {
    let front = visible(hwnd) && unsafe { GetForegroundWindow() } == hwnd;
    let text = with(hwnd, |v| {
        if !front || v.look != Look::Full || !v.connected() || v.covered() || !Feature::Overlay.on() {
            return String::new();
        }
        use std::sync::atomic::Ordering::Relaxed;
        let extra = v.mac.extra();
        format!("{} FPS  ·  {} ms", extra.fps.load(Relaxed), extra.rtt.load(Relaxed))
    })
    .unwrap_or_default();
    overlay::update(hwnd, &text, false);
}

// Köşe düğmeleri (`frame`).

fn corner_full(hwnd: HWND) -> Option<bool> {
    let full = look(hwnd) == Look::Full;
    (full || with(hwnd, |v| v.connected()) == Some(true)).then_some(full)
}

/// Öbür bilgisayarın izlenen monitörü (1'den); tek monitörü varsa yok.
fn corner_screen(hwnd: HWND) -> Option<u8> {
    with(hwnd, |v| v.connected().then(|| v.mac.pc_monitors())).flatten().filter(|m| m.1 > 1).map(|m| m.0 + 1)
}

/// Öbür bilgisayarda yalnız bu ekran mı açık; değiştirilemiyorsa yok.
fn corner_only(hwnd: HWND) -> Option<bool> {
    with(hwnd, |v| if v.connected() { v.mac.pc_only() } else { None }).flatten()
}

unsafe fn corner_act(hwnd: HWND, b: frame::Btn) {
    match b {
        frame::Btn::Only => {
            with(hwnd, |v| v.mac.pc_toggle_only());
        }
        frame::Btn::Screen => {
            if let Some((on, count)) = with(hwnd, |v| v.mac.pc_next_monitor()).flatten() {
                toast::show(hwnd, &tf("Ekran {}/{}", "Screen {}/{}", &[&(on + 1), &count]));
            }
        }
        frame::Btn::Hide => hide(hwnd),
        frame::Btn::Full => toggle_look(hwnd, Look::Full),
        frame::Btn::Close => {
            disconnect(hwnd);
            hide(hwnd);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Menü ve silme.

/// Bilgisayarın Ayarlar'daki menüsü: Bağlan / Bağlantıyı kes, Düzenle, İkon harfi, Sil.
pub fn account_menu(owner: HWND, code: &str) {
    unsafe {
        let Ok(popup) = CreatePopupMenu() else { return };
        let connected = find(code).and_then(|h| with(h, |v| v.connected())).unwrap_or(false);
        let labels = [
            t("Bağlan", "Connect"),
            t("Bağlantıyı kes", "Disconnect"),
            t("Düzenle", "Edit"),
            t("Sil", "Delete"),
            t("İkon harfi…", "Icon letter…"),
        ];
        let wide: Vec<Vec<u16>> = labels.iter().map(|l| util::wide(l)).collect();
        let item = |n: usize| PCWSTR(wide[n].as_ptr());
        if connected {
            let _ = AppendMenuW(popup, MF_STRING, 2, item(1));
        } else {
            let _ = AppendMenuW(popup, MF_STRING, 1, item(0));
            let _ = SetMenuDefaultItem(popup, 1, 0);
        }
        let _ = AppendMenuW(popup, MF_STRING, 3, item(2));
        let _ = AppendMenuW(popup, MF_STRING, 7, item(4));
        let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(popup, MF_STRING, 6, item(3));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let picked = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, owner, None).0;
        let _ = DestroyMenu(popup);
        match picked {
            1 => icon_click(code, false),
            2 => {
                if let Some(h) = find(code) {
                    disconnect(h);
                }
            }
            3 => open_edit(code),
            6 => delete(owner, code),
            7 => {
                let name = list().into_iter().find(|e| e.code == code).map(|e| e.label()).unwrap_or_default();
                if badge::ask(owner, &account::pc_id(code), &name) {
                    push_taskbar();
                }
            }
            _ => {}
        }
    }
}

/// Bilgisayarı (sorarak) listeden siler: penceresi, eşleşmesi ve gizli ikon kaydı da gider.
unsafe fn delete(owner: HWND, code: &str) {
    let Some(entry) = list().into_iter().find(|e| e.code == code) else { return };
    let q = util::wide(&tf("“{}” listeden silinsin mi?", "Remove “{}” from the list?", &[&entry.label()]));
    if MessageBoxW(owner, PCWSTR(q.as_ptr()), w!("Ayna"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES {
        return;
    }
    if let Some(h) = find(code) {
        destroy(h);
    }
    Mac::forget_as(Kind::Pc, code);
    account::forget(&account::pc_id(code));
    set_options(code, None);
    let mut keys = hidden();
    if keys.iter().any(|k| k == code) {
        keys.retain(|k| k != code);
        write_hidden(keys);
    }
    save_list(list().into_iter().filter(|e| e.code != code).collect());
}

/// İmleç resminde görünen hiçbir piksel yok.
fn blank(img: &mac::CursorImage) -> bool {
    img.bgra.chunks_exact(4).all(|p| p[3] == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_remote_pointer_is_told_apart() {
        let image = |bgra: Vec<u8>| mac::CursorImage { hot: (0, 0), width: 2, height: 1, bgra };
        assert!(blank(&image(vec![0; 8])));
        assert!(!blank(&image(vec![0, 0, 0, 0, 0, 0, 0, 255])));
    }

    #[test]
    fn options_round_trip() {
        let list = vec![("123456789".to_string(), DEFAULT_OPTIONS), ("987654321".to_string(), PcOptions { sound: false, mute: true, share: false, fast: true })];
        assert_eq!(format_options(&list), "123456789\t5\n987654321\t10");
        assert_eq!(parse_options(&format_options(&list)), list);
        assert!(parse_options("bozuk\n123\t5\n123456789\tx\n").is_empty());
    }

    #[test]
    fn computer_list_parses() {
        let got = parse("Ofis\t123456789\n\t987 654 321\nbozuk\t012345678\nkısa\t12345\nyine\t123456789\n\n");
        assert_eq!(
            got,
            vec![Entry { name: "Ofis".into(), code: "123456789".into() }, Entry { name: String::new(), code: "987654321".into() }]
        );
        assert_eq!(got[1].label(), "987 654 321");
        assert_eq!(parse(&serialize(&got)), got);
        assert!(valid_code("100000000") && !valid_code("099999999") && !valid_code("12345678a"));
    }
}
