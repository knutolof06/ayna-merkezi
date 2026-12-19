//! Görev çubuklarında Başlat düğmesinin soluna yerleşen cihaz ikonları: her cihazın (Uzak Masaüstü
//! bilgisayarları, Mac) kendi ikonu.
//!
//! Windows 11 uygulamaların Başlat'ın soluna sabitlenmesine izin vermez. Her ikon, sahibi bir
//! görev çubuğu (`Shell_TrayWnd` ya da ikinci monitörlerdeki `Shell_SecondaryTrayWnd`) olan
//! katmanlı (layered) bir açılır pencere: sahiplik onu görev çubuğunun hep üstünde tutar, konumu
//! UI Automation ile okunan o görev çubuğundaki `StartButton` sınırlarından hesaplanır. Cihaz listesi
//! çalışma anında değişir (`device_list`): her Uzak Masaüstü hesabının kendi ikonu var; sonuncusu (Mac)
//! Başlat'a bitişik. UI Automation, Explorer'a
//! eşzamanlı COM çağrısı yaptığı için ayrı bir iş parçacığında çalışır: Explorer yavaşlarsa
//! görüntü ve girdi iletimi donmaz.
//!
//! Uygulamanın görünmeyen ana penceresi de burada (`ensure`): ikonları kurar, Explorer yeniden
//! başlayınca yeniler; kapanınca ileti döngüsü biter (`quit`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, BSTR, PCWSTR, VARIANT};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_HOVER, TME_LEAVE, TRACKMOUSEEVENT};

use windows::Win32::UI::WindowsAndMessaging::*;

use crate::badge;
use crate::i18n::t;
use crate::util;

const WM_MOUSELEAVE: u32 = 0x02A3;
const CLASS: PCWSTR = w!("iPhoneAyna.Ikon");
/// Görünmeyen ana pencere (sınıf adı eski iPhone penceresinden kalma).
const HOST_CLASS: PCWSTR = w!("iPhoneAyna.Ayna");
const TIMER_POSITION: usize = 1;
const TIMER_SYNC: usize = 2;
const MENU_OPEN: usize = 1;
const MENU_EXIT: usize = 2;
const MENU_HUB: usize = 3;

/// Cihaz ikonuna tıklandı: cihaz penceresi açılır ya da gizlenir.
pub const WM_APP_TOGGLE: u32 = WM_APP + 1;
/// Cihaz penceresi yeniden yerleşsin (boyut değişti).
pub const WM_APP_PLACE: u32 = WM_APP + 3;
/// Cihaz penceresi açılsın (başka monitördeki ikona tıklandı: gizlenmez, oraya taşınır).
pub const WM_APP_SHOW: u32 = WM_APP + 6;
/// Cihazın hedef penceresine "bağlantıyı kes" isteği (ikonun menüsünden).
pub const WM_APP_DISCONNECT: u32 = WM_APP + 21;
/// Ana uygulama penceresini aç.
pub const WM_APP_HUB: u32 = WM_APP + 22;

/// Ana pencereye: cihaz listesi değişti, ikonlar yeniden kurulsun (çağıranın durumu ödünçteyken değil).
const WM_APP_SYNC: u32 = WM_APP + 30;
const WM_MOUSEHOVER: u32 = 0x02A1;
const TIP_CLASS: PCWSTR = w!("iPhoneAyna.Ipucu");

/// Görev çubuğundaki bir ikon. Liste çalışma anında değişir: her Uzak Masaüstü hesabının (ve ileride her
/// Windows eşinin) kendi ikonu olur.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Device {
    Mac,
    /// Uzak Masaüstü hesabı (`rdp::account_key`).
    Rdp(String),
    /// Hiç Uzak Masaüstü hesabı yokken: hesap ekleme ikonu (giriş ekranını açar).
    RdpSetup,
    /// Windows bilgisayar (izlenen; anahtar: 9 haneli kodu).
    Pc(String),
    /// Hiç Windows bilgisayar yokken: ekleme ikonu (giriş ekranını açar).
    PcSetup,
}

impl Device {
    fn is_mac(&self) -> bool {
        matches!(self, Device::Mac)
    }
}

/// Görev çubuğundaki sıra, soldan sağa (sonuncusu Başlat'a bitişik): Windows bilgisayarlar (hiç yoksa ekleme
/// ikonu), Uzak Masaüstü hesapları (hiç hesap yoksa ekleme ikonu), Mac. Gizlenenler listede yok; bir grubun ana
/// anahtarı kapalıysa o grubun hiçbir ikonu (ekleme ikonu da) yok.
#[allow(clippy::too_many_arguments)]
pub fn device_list(pc_on: bool, pcs: &[String], pc_hidden: &[String], rdp_on: bool, accounts: &[String], hidden: &[String], mac_on: bool) -> Vec<Device> {
    let mut v: Vec<Device> = Vec::new();
    if pc_on {
        if pcs.is_empty() {
            v.push(Device::PcSetup);
        } else {
            v.extend(pcs.iter().filter(|k| !pc_hidden.contains(k)).map(|k| Device::Pc(k.clone())));
        }
    }
    if rdp_on {
        if accounts.is_empty() {
            v.push(Device::RdpSetup);
        } else {
            v.extend(accounts.iter().filter(|k| !hidden.contains(k)).map(|k| Device::Rdp(k.clone())));
        }
    }
    if mac_on {
        v.push(Device::Mac);
    }
    v
}

struct Icon {
    hwnd: HWND,
    device: Device,
    /// Sahibi olan görev çubuğu.
    tray: HWND,
    hover: bool,
    pressed: bool,
    bounds: RECT,
    shown: bool,
    drawn_key: Option<(i32, i32, bool, bool, bool, u8, String)>,
}

/// Bir ikon grubunun kaynağı (`rdp` ya da `pcview` yazar): ana anahtar, (anahtar, ad) listesi ve gizlenenler.
#[derive(Default)]
struct RdpIcons {
    on: bool,
    accounts: Vec<(String, String)>,
    /// Hesapların ikon harfleri (aynı sırayla).
    badges: Vec<String>,
    hidden: Vec<String>,
}

thread_local! {
    static ICONS: RefCell<Vec<Icon>> = const { RefCell::new(Vec::new()) };
    static LAST_SYNC: Cell<Option<Instant>> = const { Cell::new(None) };
    /// Mac: tıklamaların gönderildiği pencere, alt göstergenin izlediği pencere, ikon açık mı.
    static MAC_TARGET: Cell<isize> = const { Cell::new(0) };
    static MAC_VIEW: Cell<isize> = const { Cell::new(0) };
    static MAC_ON: Cell<bool> = const { Cell::new(false) };
    static RDP: RefCell<RdpIcons> = RefCell::new(RdpIcons::default());
    /// Windows bilgisayarlar (`pcview` yazar): ana anahtar, (kod, ad), gizlenenler.
    static PCS: RefCell<RdpIcons> = RefCell::new(RdpIcons::default());
    /// En son tıklanan ikonun görev çubuğu; pencere o monitörde açılır. Mac'inki ayrı (davranışı aynen kalsın);
    /// öbür cihazlarda ikon başına (B hesabına başka monitörden tıklamak A'nınkini değiştirmez) ve hangisi olursa
    /// olsun en sonuncusu (ikonu olmayan pencereler, ör. panel, için).
    static ANCHOR_MAC: Cell<isize> = const { Cell::new(0) };
    static ANCHORS: RefCell<HashMap<String, isize>> = RefCell::new(HashMap::new());
    static ANCHOR_LAST: Cell<isize> = const { Cell::new(0) };
    static HUB: Cell<isize> = const { Cell::new(0) };
    /// Görünmeyen ana pencere ve Explorer'ın "TaskbarCreated" iletisi.
    static HOST: Cell<isize> = const { Cell::new(0) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    /// İlk kurulum zamanı: Başlat düğmesi okunamazsa bu kadar sonra yedek konuma geçilir.
    static FIRST_SYNC: Cell<Option<Instant>> = const { Cell::new(None) };
    /// Hesap ikonlarının ad ipucu penceresi.
    static TIP: Cell<isize> = const { Cell::new(0) };
    static TIP_TEXT: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Arka plan iş parçacığının en son okuduğu Başlat düğmesi sınırları, görev çubuğu başına
/// (fiziksel piksel).
static START_RECTS: Mutex<Vec<(isize, RECT)>> = Mutex::new(Vec::new());
static WATCHER: std::sync::Once = std::sync::Once::new();

/// Şu anki cihaz listesi (soldan sağa).
fn devices() -> Vec<Device> {
    let read = |r: &RefCell<RdpIcons>| {
        r.try_borrow()
            .map(|r| (r.on, r.accounts.iter().map(|a| a.0.clone()).collect::<Vec<_>>(), r.hidden.clone()))
            .unwrap_or_default()
    };
    let (pc_on, pcs, pc_hidden) = PCS.with(read);
    let (on, accounts, hidden) = RDP.with(read);
    device_list(pc_on, &pcs, &pc_hidden, on, &accounts, &hidden, MAC_ON.with(|m| m.get()))
}

/// İpucunda görünen ad (Mac'te ipucu yok).
fn label(device: &Device) -> Option<String> {
    match device {
        Device::Mac => None,
        Device::RdpSetup => Some(t("Uzak Masaüstü hesabı ekle", "Add a Remote Desktop account").into()),
        Device::Rdp(k) => RDP.with(|r| r.try_borrow().ok()?.accounts.iter().find(|a| &a.0 == k).map(|a| a.1.clone())),
        Device::Pc(k) => PCS.with(|p| p.try_borrow().ok()?.accounts.iter().find(|a| &a.0 == k).map(|a| a.1.clone())),
        Device::PcSetup => Some(t("Windows bilgisayar ekle", "Add a Windows computer").into()),
    }
}

fn badges(accounts: &[(String, String)], id: fn(&str) -> String) -> Vec<String> {
    badge::labels(&accounts.iter().map(|(key, name)| (id(key), name.clone())).collect::<Vec<_>>())
}

/// İkonun köşesindeki harf (Mac'te ve ekleme ikonunda yok).
pub fn badge_of(device: &Device) -> String {
    let find = |r: &RefCell<RdpIcons>, key: &str| {
        let r = r.try_borrow().ok()?;
        r.badges.get(r.accounts.iter().position(|a| a.0 == key)?).cloned()
    };
    match device {
        Device::Rdp(k) => RDP.with(|r| find(r, k)),
        Device::Pc(k) => PCS.with(|p| find(p, k)),
        _ => None,
    }
    .unwrap_or_default()
}

/// Görünmeyen ana pencereyi açar ve ikonları kurar. Ana pencere kapanınca uygulama biter.
pub fn ensure() -> Option<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_proc),
            hInstance: instance,
            hIcon: app_icon(32),
            hIconSm: app_icon(16),
            lpszClassName: HOST_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        // Üst düzey (yalnız-ileti değil): "TaskbarCreated" yalnız üst düzey pencerelere yayınlanır.
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            HOST_CLASS,
            w!("Ayna"),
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
        .ok()?;
        HOST.with(|h| h.set(hwnd.0 as isize));
        TASKBAR_CREATED.with(|c| c.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
        // Yeni monitörün görev çubuğu da ikonunu alsın.
        SetTimer(hwnd, TIMER_SYNC, 500, None);
        sync(false);
        Some(hwnd)
    }
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == TASKBAR_CREATED.with(|c| c.get()) && msg != 0 {
        recreate();
        return LRESULT(0);
    }
    match msg {
        WM_TIMER if wp.0 == TIMER_SYNC => {
            sync(false);
            LRESULT(0)
        }
        WM_APP_SYNC => {
            sync(true);
            refresh();
            LRESULT(0)
        }
        // Eski ana pencere gibi: WM_CLOSE uygulamayı kapatmaz (çıkış menüden).
        WM_CLOSE => LRESULT(0),
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_SYNC);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// İkonlar bir sonraki iletide yeniden kurulur (çağıran kendi durumunu ödünç almışken de güvenli).
fn request_sync() {
    let host = HWND(HOST.with(|h| h.get()) as _);
    if !host.is_invalid() {
        unsafe {
            let _ = PostMessageW(host, WM_APP_SYNC, WPARAM(0), LPARAM(0));
        }
    }
}

/// Mac ikonuna tıklanınca `WM_APP_TOGGLE`/`WM_APP_SHOW` alacak pencere. Öbür cihazlar kendi modüllerini çağırır.
pub fn set_target(device: Device, hwnd: HWND) {
    if device.is_mac() {
        MAC_TARGET.with(|t| t.set(hwnd.0 as isize));
    }
}

/// Mac ikonunun altındaki göstergenin durumunu izlediği pencere (Mac oturum penceresi).
pub fn set_view(device: Device, hwnd: HWND) {
    if device.is_mac() {
        MAC_VIEW.with(|t| t.set(hwnd.0 as isize));
    }
    refresh();
}

pub fn set_hub(hwnd: HWND) {
    HUB.with(|h| h.set(hwnd.0 as isize));
}

/// Mac ikonunu gösterir/gizler (Mac ana uygulamada kapatıldı ya da açıldı).
pub fn set_enabled(device: Device, on: bool) {
    if device.is_mac() && MAC_ON.with(|m| m.replace(on)) != on {
        request_sync();
    }
}

/// Windows bilgisayar ikonları: ana anahtar, (kod, ad) ve gizlenen bilgisayarlar.
pub fn set_pcs(on: bool, accounts: Vec<(String, String)>, hidden: Vec<String>) {
    let badges = badges(&accounts, badge::pc_id);
    PCS.with(|r| {
        if let Ok(mut r) = r.try_borrow_mut() {
            *r = RdpIcons { on, accounts, badges, hidden };
        }
    });
    request_sync();
}

/// Uzak Masaüstü ikonları: ana anahtar, hesaplar (anahtar, ad; listedeki sırayla) ve gizlenen hesaplar.
pub fn set_rdp(on: bool, accounts: Vec<(String, String)>, hidden: Vec<String>) {
    let badges = badges(&accounts, badge::rdp_id);
    RDP.with(|r| {
        if let Ok(mut r) = r.try_borrow_mut() {
            *r = RdpIcons { on, accounts, badges, hidden };
        }
    });
    request_sync();
}

fn mac_target() -> HWND {
    HWND(MAC_TARGET.with(|t| t.get()) as _)
}

/// Alt göstergenin izlediği pencere: Mac penceresi, hesabın oturum penceresi ya da giriş ekranı.
fn view(device: &Device) -> HWND {
    match device {
        Device::Mac => {
            let v = MAC_VIEW.with(|t| t.get());
            if v != 0 {
                HWND(v as _)
            } else {
                mac_target()
            }
        }
        Device::Rdp(k) => crate::rdpview::frame(k).unwrap_or_default(),
        Device::RdpSetup => crate::rdp::setup_window(),
        Device::Pc(k) => crate::pcview::frame(k).unwrap_or_default(),
        Device::PcSetup => crate::pcview::setup_window(),
    }
}

/// Explorer yeniden başladığında ("TaskbarCreated") eski ikonlar artık sahipsizdir.
fn recreate() {
    let old: Vec<HWND> = ICONS.with(|c| c.borrow_mut().drain(..).map(|i| i.hwnd).collect());
    for h in old {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
    sync(true);
}

/// Pencere açılıp kapandığında alt göstergeleri günceller.
pub fn refresh() {
    let hwnds: Vec<HWND> = ICONS.with(|c| c.try_borrow().map(|v| v.iter().map(|i| i.hwnd).collect()).unwrap_or_default());
    for h in hwnds {
        unsafe {
            let _ = PostMessageW(h, WM_TIMER, WPARAM(TIMER_POSITION), LPARAM(0));
        }
    }
}

/// Cihazın en son tıklanan ikonunun ekrandaki yeri (görünürse; yoksa ana görev çubuğundaki ya da
/// herhangi bir görünür ikonu). Cihaz penceresi bunun tam üstünde açılır.
pub fn icon_rect_for(device: Device) -> Option<RECT> {
    let anchor = anchor_of(&device);
    icon_rect_where(|d| *d == device, anchor)
}

/// Cihazın anahtarı (Mac dışı ikonların sabitleme tablosu için).
fn anchor_key(device: &Device) -> String {
    match device {
        Device::Mac => "mac".into(),
        Device::Rdp(k) => format!("rdp:{k}"),
        Device::RdpSetup => "rdp+".into(),
        Device::Pc(k) => format!("pc:{k}"),
        Device::PcSetup => "pc+".into(),
    }
}

fn anchor_of(device: &Device) -> isize {
    if device.is_mac() {
        ANCHOR_MAC.with(|a| a.get())
    } else {
        ANCHORS.with(|a| a.borrow().get(&anchor_key(device)).copied().unwrap_or(0))
    }
}

/// Herhangi bir Uzak Masaüstü ikonunun (hesap ya da ekleme ikonu) yeri: hesabın kendi ikonu yoksa (gizli)
/// pencere yine o görev çubuğunda açılsın.
pub fn rdp_icon_rect(key: Option<&str>) -> Option<RECT> {
    key.and_then(|k| icon_rect_for(Device::Rdp(k.to_string())))
        .or_else(|| icon_rect_where(|d| matches!(d, Device::Rdp(_) | Device::RdpSetup), ANCHOR_LAST.with(|a| a.get())))
}

/// Bilgisayarın ikonunun (yoksa herhangi bir Windows bilgisayar ikonunun) yeri.
pub fn pc_icon_rect(code: Option<&str>) -> Option<RECT> {
    code.and_then(|k| icon_rect_for(Device::Pc(k.to_string())))
        .or_else(|| icon_rect_where(|d| matches!(d, Device::Pc(_) | Device::PcSetup), ANCHOR_LAST.with(|a| a.get())))
}

fn icon_rect_where(f: impl Fn(&Device) -> bool, anchor: isize) -> Option<RECT> {
    let primary = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default() };
    ICONS.with(|c| {
        let v = c.try_borrow().ok()?;
        let shown = |i: &&Icon| f(&i.device) && i.shown;
        v.iter()
            .filter(shown)
            .find(|i| i.tray.0 as isize == anchor)
            .or_else(|| v.iter().filter(shown).find(|i| i.tray == primary))
            .or_else(|| v.iter().find(shown))
            .map(|i| i.bounds)
    })
}

/// Açık görev çubuklarını bulur; eksik ikonları kurar, görev çubuğu kapanmış (monitör çıkarıldı) ya da
/// listeden çıkmış cihazın ikonlarını kaldırır. Saniyede bir kez; `force` beklemeden.
fn sync(force: bool) {
    let recent = LAST_SYNC.with(|t| t.get().is_some_and(|t| t.elapsed() < Duration::from_secs(1)));
    if recent && !force {
        return;
    }
    LAST_SYNC.with(|t| t.set(Some(Instant::now())));
    FIRST_SYNC.with(|t| {
        if t.get().is_none() {
            t.set(Some(Instant::now()));
        }
    });
    WATCHER.call_once(|| {
        std::thread::spawn(watch_start_buttons);
    });
    let trays = unsafe { taskbars() };
    let list = devices();
    let stale: Vec<HWND> = ICONS.with(|c| {
        let Ok(mut v) = c.try_borrow_mut() else { return Vec::new() };
        let mut stale = Vec::new();
        v.retain(|i| {
            let keep = trays.contains(&i.tray) && list.contains(&i.device) && unsafe { IsWindow(i.hwnd).as_bool() };
            if !keep {
                stale.push(i.hwnd);
            }
            keep
        });
        stale
    });
    let removed = !stale.is_empty();
    for h in stale {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
    let mut added = false;
    for &tray in &trays {
        for device in &list {
            let exists = ICONS.with(|c| {
                c.try_borrow().map(|v| v.iter().any(|i| i.tray == tray && i.device == *device)).unwrap_or(true)
            });
            if !exists {
                unsafe { create(tray, device.clone()) };
                added = true;
            }
        }
    }
    // Sıra değişti: kalan ikonlar da yeni yerlerine.
    if removed || added {
        refresh();
    }
}

/// Ana görev çubuğu ve diğer monitörlerdeki görev çubukları.
pub(crate) unsafe fn taskbars() -> Vec<HWND> {
    let mut out: Vec<HWND> = Vec::new();
    if let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
        out.push(primary);
    }
    let mut after = HWND::default();
    while let Ok(h) = FindWindowExW(HWND::default(), after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null()) {
        if h.0.is_null() {
            break;
        }
        out.push(h);
        after = h;
    }
    out
}

unsafe fn create(tray: HWND, device: Device) {
    let instance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc),
        hInstance: instance,
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);

    let title = match device {
        Device::Mac => w!("Mac"),
        Device::Rdp(_) | Device::RdpSetup => w!("RDP"),
        Device::Pc(_) | Device::PcSetup => w!("PC"),
    };
    let Ok(hwnd) = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
        CLASS,
        title,
        WS_POPUP,
        0,
        0,
        1,
        1,
        tray,
        HMENU::default(),
        instance,
        None,
    ) else {
        util::log(&format!("görev çubuğu ikonu oluşturulamadı: {}", windows::core::Error::from_win32().message()));
        return;
    };

    ICONS.with(|c| {
        c.borrow_mut().push(Icon {
            hwnd,
            device,
            tray,
            hover: false,
            pressed: false,
            bounds: RECT::default(),
            shown: false,
            drawn_key: None,
        })
    });
    SetTimer(hwnd, TIMER_POSITION, 500, None);
    update(hwnd);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            update(hwnd);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let start_tracking = with(hwnd, |i| {
                let first = !i.hover;
                i.hover = true;
                first.then_some(i.device.is_mac())
            })
            .flatten();
            if let Some(mac) = start_tracking {
                // Hesap ikonlarında üstünde bekleyince adı görünür (Mac ikonu eskisi gibi).
                let flags = if mac { TME_LEAVE } else { TME_LEAVE | TME_HOVER };
                let mut t = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: flags,
                    hwndTrack: hwnd,
                    dwHoverTime: windows::Win32::UI::Controls::HOVER_DEFAULT,
                };
                let _ = TrackMouseEvent(&mut t);
                update(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEHOVER => {
            if let Some((device, bounds)) = with(hwnd, |i| (i.device.clone(), i.bounds)) {
                if let Some(text) = label(&device) {
                    show_tip(&text, bounds, util::scale(hwnd));
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(hwnd, |i| {
                i.hover = false;
                i.pressed = false;
            });
            hide_tip();
            update(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            with(hwnd, |i| i.pressed = true);
            hide_tip();
            update(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let clicked = with(hwnd, |i| {
                let was = i.pressed;
                i.pressed = false;
                was.then(|| (i.device.clone(), i.tray))
            })
            .flatten();
            update(hwnd);
            if let Some((device, tray)) = clicked {
                // Başka monitördeki ikona tıklandıysa açık pencere gizlenmez, o monitöre taşınır.
                let moved = set_anchor(&device, tray);
                match &device {
                    Device::Mac => {
                        let open = IsWindowVisible(view(&device)).as_bool();
                        let msg = if moved && open { WM_APP_SHOW } else { WM_APP_TOGGLE };
                        let _ = PostMessageW(mac_target(), msg, WPARAM(0), LPARAM(0));
                    }
                    Device::Rdp(key) => crate::rdp::icon_click(key, moved),
                    Device::RdpSetup => crate::rdp::open_setup(None),
                    Device::Pc(code) => crate::pcview::icon_click(code, moved),
                    Device::PcSetup => crate::pcview::open_setup(),
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            hide_tip();
            // Mac ikonunda sağ tık boyut penceresini açar (menü onun "Ayna" bağlantısında); hesap ikonunda
            // hesabın menüsü; ekleme ikonunda küçük bir menü.
            match with(hwnd, |i| (i.device.clone(), i.tray)) {
                Some((Device::Mac, tray)) => {
                    set_anchor(&Device::Mac, tray);
                    let _ = PostMessageW(mac_target(), crate::macview::WM_APP_SIZER, WPARAM(0), LPARAM(0));
                }
                Some((device @ Device::Rdp(_), tray)) => {
                    set_anchor(&device, tray);
                    if let Device::Rdp(key) = device {
                        crate::rdp::account_menu(hwnd, &key, crate::rdp::MenuFrom::Taskbar);
                    }
                }
                Some((device @ Device::Pc(_), tray)) => {
                    set_anchor(&device, tray);
                    if let Device::Pc(code) = device {
                        crate::pcview::account_menu(hwnd, &code, crate::rdp::MenuFrom::Taskbar);
                    }
                }
                _ => show_menu(hwnd),
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_POSITION);
            // Kaldırılan ikonun (hesap silindi, ikon gizlendi) ipucu ortada kalmasın.
            hide_tip();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Cihaz penceresinin açılacağı görev çubuğunu kaydeder; öncekinden farklıysa true. Henüz hiç
/// tıklanmadıysa ana görev çubuğu sayılır.
unsafe fn set_anchor(device: &Device, tray: HWND) -> bool {
    let primary = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
    let tray = tray.0 as isize;
    let fresh = |old: isize| if old == 0 { primary.0 as isize } else { old };
    if device.is_mac() {
        return ANCHOR_MAC.with(|a| fresh(a.replace(tray))) != tray;
    }
    ANCHOR_LAST.with(|a| a.set(tray));
    let old = ANCHORS.with(|a| a.borrow_mut().insert(anchor_key(device), tray)).unwrap_or(0);
    fresh(old) != tray
}

fn with<R>(hwnd: HWND, f: impl FnOnce(&mut Icon) -> R) -> Option<R> {
    ICONS.with(|c| c.try_borrow_mut().ok().and_then(|mut v| v.iter_mut().find(|i| i.hwnd == hwnd).map(f)))
}

/// Ayarlar (Ayna) penceresini açar.
pub fn open_hub() {
    let hub = HWND(HUB.with(|h| h.get()) as _);
    unsafe {
        let _ = PostMessageW(hub, WM_APP_HUB, WPARAM(0), LPARAM(0));
    }
}

/// Uygulamadan çıkar (ana pencere kapanınca ileti döngüsü biter).
pub fn quit() {
    let host = HWND(HOST.with(|h| h.get()) as _);
    unsafe {
        if host.is_invalid() || DestroyWindow(host).is_err() {
            PostQuitMessage(0);
        }
    }
}

/// Hesap ekleme ikonunun sağ tık menüsü: hesap ekle, ayarlar, çıkış.
unsafe fn show_menu(hwnd: HWND) {
    let Some((device, tray)) = with(hwnd, |i| (i.device.clone(), i.tray)) else { return };
    let Ok(menu) = CreatePopupMenu() else { return };
    let add = if device == Device::PcSetup { t("Bilgisayar ekle", "Add a computer") } else { t("Hesap ekle", "Add account") };
    let items = [util::wide(add), util::wide(t("Ayarlar", "Settings")), util::wide(t("Çık", "Quit"))];
    let item = |i: usize| PCWSTR(items[i].as_ptr());
    let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN, item(0));
    let _ = AppendMenuW(menu, MF_STRING, MENU_HUB, item(1));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, item(2));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);

    match cmd.0 as usize {
        MENU_OPEN => {
            set_anchor(&device, tray);
            if device == Device::PcSetup {
                crate::pcview::open_setup();
            } else {
                crate::rdp::open_setup(None);
            }
        }
        MENU_HUB => open_hub(),
        MENU_EXIT => quit(),
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// İpucu: hesap ikonunun üstünde adı.

unsafe fn tip_window() -> HWND {
    let h = HWND(TIP.with(|t| t.get()) as _);
    if !h.is_invalid() && IsWindow(h).as_bool() {
        return h;
    }
    let instance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(tip_proc),
        hInstance: instance,
        lpszClassName: TIP_CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    let h = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        TIP_CLASS,
        w!(""),
        WS_POPUP,
        0,
        0,
        10,
        10,
        HWND::default(),
        HMENU::default(),
        instance,
        None,
    )
    .unwrap_or_default();
    let corner = windows::Win32::Graphics::Dwm::DWMWCP_ROUNDSMALL;
    let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
        h,
        windows::Win32::Graphics::Dwm::DWMWA_WINDOW_CORNER_PREFERENCE,
        &corner as *const _ as _,
        4,
    );
    TIP.with(|t| t.set(h.0 as isize));
    h
}

/// İkonun üstünde (görev çubuğu üstteyse altında), ortalı.
unsafe fn show_tip(text: &str, icon: RECT, s: f32) {
    let tip = tip_window();
    if tip.is_invalid() {
        return;
    }
    TIP_TEXT.with(|t| *t.borrow_mut() = text.to_string());
    let fonts = crate::hub::Fonts::new(s);
    let tw = measure(fonts.small, text);
    fonts.delete();
    let (w, h) = ((tw + 20.0 * s).round() as i32, (26.0 * s).round() as i32);
    let mon = MonitorFromRect(&icon, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(mon, &mut info);
    let m = info.rcMonitor;
    let gap = (6.0 * s) as i32;
    let x = (icon.left + util::width(&icon) / 2 - w / 2).clamp(m.left, (m.right - w).max(m.left));
    let above = icon.top - gap - h;
    let y = if above >= m.top { above } else { icon.bottom + gap };
    let _ = SetWindowPos(tip, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let _ = InvalidateRect(tip, None, false);
}

fn hide_tip() {
    let h = HWND(TIP.with(|t| t.get()) as _);
    if !h.is_invalid() {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

unsafe fn measure(font: HFONT, s: &str) -> f32 {
    let dc = GetDC(HWND::default());
    let old = SelectObject(dc, font);
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut size = SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &wide, &mut size);
    SelectObject(dc, old);
    ReleaseDC(HWND::default(), dc);
    size.cx as f32
}

unsafe extern "system" fn tip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let (w, h) = (util::width(&rc), util::height(&rc));
            if w > 0 && h > 0 {
                let light = util::light_taskbar();
                let p = crate::hub::palette(light);
                let s = util::scale(hwnd);
                let fonts = crate::hub::Fonts::new(s);
                let mut c = Canvas::new(w as usize, h as usize);
                c.fill_background(p.card, 1.0);
                let text = TIP_TEXT.with(|t| t.borrow().clone());
                crate::hub::blit(hwnd, w, h, &c, |mem| {
                    crate::hub::text(mem, fonts.small, p.text, &text, [0.0, 0.0, w as f32, h as f32], DT_CENTER);
                });
                fonts.delete();
            }
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}


/// Konumu yeniden hesaplar, gerekirse yeniden çizer.
unsafe fn update(hwnd: HWND) {
    let Some((device, tray)) = with(hwnd, |i| (i.device.clone(), i.tray)) else { return };
    if !IsWindow(tray).as_bool() {
        let _ = ShowWindow(hwnd, SW_HIDE);
        return;
    }
    if GetWindow(hwnd, GW_OWNER).unwrap_or_default() != tray {
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, tray.0 as isize);
    }

    let mut bar = RECT::default();
    let _ = GetWindowRect(tray, &mut bar);
    let start = START_RECTS.lock().unwrap().iter().find(|(t, _)| *t == tray.0 as isize).map(|(_, r)| *r);

    let scale = util::scale(tray);
    let w = (44.0 * scale).round() as i32;
    let h = util::height(&bar);
    // Başlat'tan sola doğru sıra: sağındaki ikonlar kadar kayar (listede olmayan cihaz yer tutmaz).
    let list = devices();
    let pos = list.iter().position(|d| *d == device);
    let count = list.len() as i32;
    let slot = pos.map_or(0, |p| (list.len() - 1 - p) as i32);
    let x = match start {
        // Görev çubuğu sola hizalı (Başlat'ın solunda bütün grup için yer yok): grup Başlat'ın
        // sağına, aynı sırayla.
        Some(s) if s.left - w * count < bar.left + 2 => s.right + w * (count - 1 - slot),
        Some(s) => s.left - w * (slot + 1),
        None => bar.left + w * slot,
    };
    let y = bar.top;

    // Başlat düğmesi henüz okunmadıysa ikon yanlış yerde görünüp sonra zıplamasın; okunamıyorsa
    // birkaç saniye sonra yedek konumda görünür.
    let located =
        start.is_some() || FIRST_SYNC.with(|t| t.get().is_some_and(|t| t.elapsed() > Duration::from_secs(8)));
    let visible = pos.is_some()
        && located
        && IsWindowVisible(tray).as_bool()
        && taskbar_on_screen(&bar)
        && !fullscreen_app(&bar);
    let v = view(&device);
    let indicator = if !IsWindowVisible(v).as_bool() || IsIconic(v).as_bool() {
        0
    } else if GetForegroundWindow() == v {
        2
    } else {
        1
    };

    let badge = badge_of(&device);
    let Some((hover, pressed, changed)) = with(hwnd, |i| {
        let key = (x, y, i.hover, i.pressed, util::light_taskbar(), indicator, badge.clone());
        let moved = i.bounds != RECT { left: x, top: y, right: x + w, bottom: y + h };
        let changed = moved || i.drawn_key.as_ref() != Some(&key) || i.shown != visible;
        i.drawn_key = Some(key);
        i.bounds = RECT { left: x, top: y, right: x + w, bottom: y + h };
        i.shown = visible;
        (i.hover, i.pressed, changed)
    }) else {
        return;
    };

    if !visible {
        let _ = ShowWindow(hwnd, SW_HIDE);
        return;
    }
    if changed && h > 0 {
        let pixels = render_taskbar_icon(&device, &badge, w, h, scale, util::light_taskbar(), hover, pressed, indicator);
        present(hwnd, x, y, w, h, &pixels);
    }
    if !IsWindowVisible(hwnd).as_bool() {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    // Explorer görev çubuğunu yeniden en üste aldığında (ör. bir pencere ekranı kaplayınca)
    // başka sürece ait sahipli ikon her zaman onunla yükselmiyor ve altında kalıyor. İkonun
    // ortası başka pencereye denk geliyorsa yeniden en üste alınır.
    // Yalnız örten görev çubuğunun kendisiyse: kullanıcının oraya sürüklediği başka bir
    // her-zaman-üstte pencereyle (ekran klavyesi, resim içinde resim) z-sırası kavgası çıkmasın.
    let center = POINT { x: x + w / 2, y: y + h / 2 };
    let cover = GetAncestor(WindowFromPoint(center), GA_ROOT);
    if cover != hwnd && is_taskbar(cover) {
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

unsafe fn is_taskbar(hwnd: HWND) -> bool {
    let mut class = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut class) as usize;
    matches!(String::from_utf16_lossy(&class[..n]).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

/// Her görev çubuğundaki Başlat düğmesinin konumunu 400 ms'de bir okuyup `START_RECTS`'e yazar.
fn watch_start_buttons() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: Option<IUIAutomation> = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
        let Some(uia) = uia else { return };
        let mut elements: HashMap<isize, IUIAutomationElement> = HashMap::new();
        let mut last_rect: HashMap<isize, RECT> = HashMap::new();
        // Görev çubuğu başına: sonraki arama zamanı ve art arda başarısız arama sayısı.
        let mut next_search: HashMap<isize, (Instant, u32)> = HashMap::new();
        loop {
            let trays = taskbars();
            let alive = |k: &isize| trays.iter().any(|t| t.0 as isize == *k);
            elements.retain(|k, _| alive(k));
            last_rect.retain(|k, _| alive(k));
            next_search.retain(|k, _| alive(k));
            let mut rects = Vec::new();
            for &tray in &trays {
                let key = tray.0 as isize;
                let mut rect =
                    elements.get(&key).and_then(|e| e.CurrentBoundingRectangle().ok()).filter(|r| util::width(r) > 0);
                if rect.is_none() {
                    elements.remove(&key);
                    // Tam ağaç taraması pahalı: hiç bulunamayan görev çubuğunda aralık 5 sn'den
                    // 60 sn'ye kadar uzar. Daha önce bulunmuş düğme (Explorer ağacı yeniledi) hemen
                    // yeniden aranır; bulunana dek son konum kullanılır, ikonlar zıplamaz.
                    let (due, fails) = next_search.get(&key).copied().unwrap_or((Instant::now(), 0));
                    if Instant::now() >= due || last_rect.contains_key(&key) {
                        match find_start_button(&uia, tray) {
                            Some(e) => {
                                rect = e.CurrentBoundingRectangle().ok().filter(|r| util::width(r) > 0);
                                elements.insert(key, e);
                                next_search.remove(&key);
                            }
                            None => {
                                let wait = Duration::from_secs((5u64 << fails.min(4)).min(60));
                                next_search.insert(key, (Instant::now() + wait, fails + 1));
                                last_rect.remove(&key);
                            }
                        }
                    }
                }
                if let Some(r) = rect.or_else(|| last_rect.get(&key).copied()) {
                    last_rect.insert(key, r);
                    rects.push((key, r));
                }
            }
            *START_RECTS.lock().unwrap() = rects;
            std::thread::sleep(Duration::from_millis(400));
        }
    }
}

unsafe fn find_start_button(uia: &IUIAutomation, tray: HWND) -> Option<IUIAutomationElement> {
    let root = uia.ElementFromHandle(tray).ok()?;
    let id = VARIANT::from(BSTR::from("StartButton"));
    let cond = uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &id).ok()?;
    root.FindFirst(TreeScope_Descendants, &cond).ok()
}

/// Otomatik gizlenen görev çubuğu kenara kaydığında ikon da gizlenir.
unsafe fn taskbar_on_screen(bar: &RECT) -> bool {
    let mon = MonitorFromRect(bar, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(mon, &mut info).as_bool() {
        return true;
    }
    let m = info.rcMonitor;
    let visible = bar.bottom.min(m.bottom) - bar.top.max(m.top);
    visible as f32 >= util::height(bar) as f32 * 0.6
}

/// Görev çubuğunun bulunduğu monitörü ön plandaki bir pencere tamamen kaplıyorsa (oyun, video)
/// ikon da çekilir. Sistem geneli "meşgul" durumu kullanılmaz: başka monitördeki tam ekran
/// pencere de onu tetikliyor.
unsafe fn fullscreen_app(bar: &RECT) -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null() {
        return false;
    }
    let mut class = [0u16; 64];
    let n = GetClassNameW(fg, &mut class) as usize;
    let class = String::from_utf16_lossy(&class[..n]);
    if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        return false;
    }
    let mon = MonitorFromRect(bar, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let mut r = RECT::default();
    if !GetMonitorInfoW(mon, &mut info).as_bool() || GetWindowRect(fg, &mut r).is_err() {
        return false;
    }
    let m = info.rcMonitor;
    r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
}

pub(crate) unsafe fn present(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, pixels: &[u32]) {
    let screen = GetDC(HWND::default());
    let mem = CreateCompatibleDC(screen);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        let old = SelectObject(mem, bmp);
        let dst = POINT { x, y };
        let size = SIZE { cx: w, cy: h };
        let src = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            screen,
            Some(&dst),
            Some(&size),
            mem,
            Some(&src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
    }
    let _ = DeleteDC(mem);
    ReleaseDC(HWND::default(), screen);
}

// ---------------------------------------------------------------------------------------------
// Çizim: işaretli uzaklık alanlarıyla (SDF) kenar yumuşatmalı küçük bir yazılım rasterleyici.

pub(crate) struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>, // önceden çarpılmış RGBA
}

impl Canvas {
    pub(crate) fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![[0.0; 4]; w * h] }
    }

    pub(crate) fn fill_background(&mut self, rgb: [f32; 3], a: f32) {
        for p in &mut self.px {
            *p = [rgb[0] * a, rgb[1] * a, rgb[2] * a, a];
        }
    }

    /// `coverage(x, y)` 0..1 döner; renk "üstüne" kipinde karıştırılır.
    pub(crate) fn draw(&mut self, rgb: [f32; 3], alpha: f32, coverage: impl Fn(f32, f32) -> f32) {
        for y in 0..self.h {
            for x in 0..self.w {
                let a = coverage(x as f32 + 0.5, y as f32 + 0.5) * alpha;
                if a <= 0.0 {
                    continue;
                }
                let p = &mut self.px[y * self.w + x];
                for c in 0..3 {
                    p[c] = rgb[c] * a + p[c] * (1.0 - a);
                }
                p[3] = a + p[3] * (1.0 - a);
            }
        }
    }

    /// `draw` gibi, ama yalnız (x0, y0)-(x1, y1) kutusunun içini tarar: büyük tuvalde küçük şekiller.
    pub(crate) fn draw_in(&mut self, bx: [f32; 4], rgb: [f32; 3], alpha: f32, coverage: impl Fn(f32, f32) -> f32) {
        let x0 = (bx[0].floor().max(0.0) as usize).min(self.w);
        let y0 = (bx[1].floor().max(0.0) as usize).min(self.h);
        let x1 = (bx[2].ceil().max(0.0) as usize).min(self.w);
        let y1 = (bx[3].ceil().max(0.0) as usize).min(self.h);
        for y in y0..y1 {
            for x in x0..x1 {
                let a = coverage(x as f32 + 0.5, y as f32 + 0.5) * alpha;
                if a <= 0.0 {
                    continue;
                }
                let p = &mut self.px[y * self.w + x];
                for c in 0..3 {
                    p[c] = rgb[c] * a + p[c] * (1.0 - a);
                }
                p[3] = a + p[3] * (1.0 - a);
            }
        }
    }

    /// (cx, cy) çevresindeki `r` yarıçaplı daireyi zemine döndürür (neredeyse saydam, tıklanabilir kalır).
    fn punch(&mut self, cx: f32, cy: f32, r: f32) {
        self.erase([cx - r, cy - r, cx + r, cy + r], |x, y| fill(((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r));
    }

    /// Şeklin içini zemine döndürür.
    fn erase(&mut self, b: [f32; 4], coverage: impl Fn(f32, f32) -> f32) {
        let ground = [1.0 / 255.0; 4];
        let (x0, y0) = ((b[0] - 1.0).floor().max(0.0) as usize, (b[1] - 1.0).floor().max(0.0) as usize);
        let (x1, y1) = (((b[2] + 1.0).ceil().max(0.0) as usize).min(self.w), ((b[3] + 1.0).ceil().max(0.0) as usize).min(self.h));
        for y in y0..y1 {
            for x in x0..x1 {
                let k = coverage(x as f32 + 0.5, y as f32 + 0.5);
                if k <= 0.0 {
                    continue;
                }
                let p = &mut self.px[y * self.w + x];
                for (c, g) in p.iter_mut().zip(ground) {
                    *c = *c * (1.0 - k) + g * k;
                }
            }
        }
    }

    pub(crate) fn to_premultiplied_bgra(&self) -> Vec<u32> {
        self.px
            .iter()
            .map(|p| {
                let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                b(p[2]) | b(p[1]) << 8 | b(p[0]) << 16 | b(p[3]) << 24
            })
            .collect()
    }
}

pub(crate) fn round_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hw + r;
    let qy = (py - cy).abs() - hh + r;
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

pub(crate) fn fill(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

pub(crate) fn stroke(d: f32, width: f32) -> f32 {
    (0.5 - (d.abs() - width / 2.0)).clamp(0.0, 1.0)
}

pub(crate) fn hex(v: u32) -> [f32; 3] {
    [((v >> 16) & 0xFF) as f32 / 255.0, ((v >> 8) & 0xFF) as f32 / 255.0, (v & 0xFF) as f32 / 255.0]
}

/// Mac ekranı: monitör çerçevesi ve ayak, (cx, cy) merkezli, `s` ölçekli.
pub(crate) fn draw_mac(c: &mut Canvas, cx: f32, cy: f32, s: f32, rgb: [f32; 3]) {
    let (hw, hh, r, sw) = (9.0 * s, 6.2 * s, 1.6 * s, 1.4 * s);
    let my = cy - 1.6 * s;
    c.draw(rgb, 1.0, |x, y| stroke(round_rect_sdf(x, y, cx, my, hw - sw / 2.0, hh - sw / 2.0, r), sw));
    let neck = my + hh + 1.4 * s;
    c.draw(rgb, 1.0, |x, y| fill(round_rect_sdf(x, y, cx, neck, 1.1 * s, 1.4 * s, 0.3 * s)));
    let foot = neck + 1.9 * s;
    c.draw(rgb, 1.0, |x, y| fill(round_rect_sdf(x, y, cx, foot, 4.2 * s, 0.7 * s, 0.7 * s)));
}

/// Uzak Masaüstü: arkada bir ekran, önünde ayaklı bir ekran ve içinde ona doğru çapraz bir ok.
/// Öndeki ekranın çevresinde arkadakinin çizgisi kesilir: üst üste binen iki çerçeve küçük boyutta
/// tek bir karmaşık şekle dönmesin.
pub(crate) fn draw_rdp(c: &mut Canvas, cx: f32, cy: f32, s: f32, rgb: [f32; 3]) {
    let sw = 1.4 * s;
    let (bx, by, bhw, bhh) = (cx + 3.4 * s, cy - 4.3 * s, 6.6 * s, 4.4 * s);
    let (fx, fy, fhw, fhh) = (cx - 2.4 * s, cy + 0.4 * s, 7.2 * s, 4.9 * s);
    let gap = 1.3 * s;
    c.draw(rgb, 1.0, |x, y| {
        let back = stroke(round_rect_sdf(x, y, bx, by, bhw - sw / 2.0, bhh - sw / 2.0, 1.3 * s), sw);
        // Öndeki ekranın dış sınırı + boşluk içinde kalan kısım silinir.
        let mask = fill(round_rect_sdf(x, y, fx, fy, fhw + gap, fhh + gap, 1.6 * s + gap));
        back * (1.0 - mask)
    });
    c.draw(rgb, 1.0, |x, y| stroke(round_rect_sdf(x, y, fx, fy, fhw - sw / 2.0, fhh - sw / 2.0, 1.5 * s), sw));
    // Ayak.
    let neck = fy + fhh + 1.1 * s;
    c.draw(rgb, 1.0, |x, y| fill(round_rect_sdf(x, y, fx, neck, 1.0 * s, 1.1 * s, 0.3 * s)));
    let foot = neck + 1.6 * s;
    c.draw(rgb, 1.0, |x, y| fill(round_rect_sdf(x, y, fx, foot, 3.6 * s, 0.65 * s, 0.65 * s)));
    // Ekranın içinde sağ üste (arkadaki bilgisayara) giden ok.
    let (t0, t1) = ((fx - 2.6 * s, fy + 2.0 * s), (fx + 2.4 * s, fy - 2.0 * s));
    let head = 2.4 * s;
    let w = 1.25 * s;
    c.draw(rgb, 1.0, |x, y| {
        let d = segment_sdf(x, y, t0, t1)
            .min(segment_sdf(x, y, t1, (t1.0 - head, t1.1)))
            .min(segment_sdf(x, y, t1, (t1.0, t1.1 + head)));
        fill(d - w / 2.0)
    });
}

/// Windows bilgisayarı: ayaklı ekran, içinde dört bölmeli Windows logosu.
pub(crate) fn draw_pc(c: &mut Canvas, cx: f32, cy: f32, s: f32, rgb: [f32; 3]) {
    let (hw, hh, r, sw) = (9.0 * s, 6.2 * s, 1.6 * s, 1.4 * s);
    let my = cy - 1.6 * s;
    c.draw(rgb, 1.0, |x, y| stroke(round_rect_sdf(x, y, cx, my, hw - sw / 2.0, hh - sw / 2.0, r), sw));
    let neck = my + hh + 1.4 * s;
    c.draw(rgb, 1.0, |x, y| fill(round_rect_sdf(x, y, cx, neck, 1.1 * s, 1.4 * s, 0.3 * s)));
    let foot = neck + 1.9 * s;
    c.draw(rgb, 1.0, |x, y| fill(round_rect_sdf(x, y, cx, foot, 4.2 * s, 0.7 * s, 0.7 * s)));
    // Logo: 2×2 kare, aralarında ince boşluk.
    let (q, g) = (1.5 * s, 0.45 * s);
    for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let (qx, qy) = (cx + dx * (q + g / 2.0), my + dy * (q + g / 2.0));
        c.draw(rgb, 1.0, |x, y| fill(round_rect_sdf(x, y, qx, qy, q, q, 0.2 * s)));
    }
}

/// Noktanın (a, b) doğru parçasına uzaklığı.
pub(crate) fn segment_sdf(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let (wx, wy) = (px - a.0, py - a.1);
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 0.0 { ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (dx, dy) = (wx - vx * t, wy - vy * t);
    (dx * dx + dy * dy).sqrt()
}

/// Hesabın harfi glifin sağ alt köşesinde: çevresi boşaltılır ki alttaki çizgilerle karışmasın.
fn draw_badge(c: &mut Canvas, cx: f32, gy: f32, s: f32, label: &str, fg: [f32; 3], light: bool) {
    if label.is_empty() {
        return;
    }
    let (hw, hh) = badge::half(label, s);
    // Sağ kenar iki karakterde de aynı yerde kalır.
    let (bx, by) = ((cx + 15.0 * s - hw).round(), (gy + 7.0 * s).round());
    let gap = 1.6 * s;
    c.erase([bx - hw - gap, by - hh - gap, bx + hw + gap, by + hh + gap], |x, y| fill(round_rect_sdf(x, y, bx, by, hw + gap, hh + gap, 4.4 * s)));
    badge::draw(c, bx, by, s, label, fg, if light { hex(0xFFFFFF) } else { hex(0x1A1A1A) });
}

#[allow(clippy::too_many_arguments)]
fn render_taskbar_icon(
    device: &Device,
    badge: &str,
    w: i32,
    h: i32,
    s: f32,
    light: bool,
    hover: bool,
    pressed: bool,
    indicator: u8,
) -> Vec<u32> {
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    let mut c = Canvas::new(w, h);
    // Alfa 0 olan pikseller tıklamayı alttaki pencereye geçirir; neredeyse görünmez bir zemin
    // ikonun tüm alanını tıklanabilir yapar.
    c.fill_background([1.0, 1.0, 1.0], 1.0 / 255.0);

    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let box_hw = (w as f32 / 2.0 - 2.0 * s).min(20.0 * s);
    let box_hh = (h as f32 / 2.0 - 4.0 * s).min(20.0 * s);
    if hover {
        let (rgb, a) = if light { ([0.0, 0.0, 0.0], 0.05) } else { ([1.0, 1.0, 1.0], 0.085) };
        let a = if pressed { a * 0.6 } else { a };
        c.draw(rgb, a, |x, y| fill(round_rect_sdf(x, y, cx, cy, box_hw, box_hh, 4.0 * s)));
    }

    let fg = if light { hex(0x1A1A1A) } else { hex(0xFFFFFF) };
    let glyph_s = if pressed { s * 0.92 } else { s };
    let gy = cy - 1.0 * s;
    // Ekleme ikonunun artısı glifin sağ üstünde: çevresi boşaltılır, küçük boyutta da ayrı okunsun.
    let (mx, my) = (cx + 8.6 * glyph_s, gy - 7.4 * glyph_s);
    match device {
        Device::Mac => draw_mac(&mut c, cx, gy, glyph_s, fg),
        Device::Rdp(_) => {
            draw_rdp(&mut c, cx, gy, glyph_s, fg);
            draw_badge(&mut c, cx, gy, glyph_s, badge, fg, light);
        }
        Device::RdpSetup => {
            draw_rdp(&mut c, cx, gy, glyph_s, fg);
            c.punch(mx, my, 5.2 * glyph_s);
            let (arm, w) = (3.6 * glyph_s, 1.4 * glyph_s);
            c.draw_in([mx - 5.0 * s, my - 5.0 * s, mx + 5.0 * s, my + 5.0 * s], fg, 1.0, |x, y| {
                let d = segment_sdf(x, y, (mx - arm, my), (mx + arm, my)).min(segment_sdf(x, y, (mx, my - arm), (mx, my + arm)));
                fill(d - w / 2.0)
            });
        }
        Device::Pc(_) => {
            draw_pc(&mut c, cx, gy, glyph_s, fg);
            draw_badge(&mut c, cx, gy, glyph_s, badge, fg, light);
        }
        Device::PcSetup => {
            draw_pc(&mut c, cx, gy, glyph_s, fg);
            c.punch(mx, my, 5.2 * glyph_s);
            let (arm, w) = (3.6 * glyph_s, 1.4 * glyph_s);
            c.draw_in([mx - 5.0 * s, my - 5.0 * s, mx + 5.0 * s, my + 5.0 * s], fg, 1.0, |x, y| {
                let d = segment_sdf(x, y, (mx - arm, my), (mx + arm, my)).min(segment_sdf(x, y, (mx, my - arm), (mx, my + arm)));
                fill(d - w / 2.0)
            });
        }
    }

    if indicator > 0 {
        let (half, rgb) = if indicator == 2 {
            (8.0 * s, if light { hex(0x005FB8) } else { hex(0x4CC2FF) })
        } else {
            (3.0 * s, if light { hex(0x616161) } else { hex(0x9A9A9A) })
        };
        let iy = cy + box_hh - 1.5 * s;
        c.draw(rgb, 1.0, |x, y| fill(round_rect_sdf(x, y, cx, iy, half, 1.5 * s, 1.5 * s)));
    }
    c.to_premultiplied_bgra()
}

/// Uygulama logosu (assets/icon.ico gömülü): pencere başlığı, Alt+Tab, bildirim alanı.
static APP_ICO: &[u8] = include_bytes!("../assets/icon.ico");

thread_local! {
    /// Boyut başına bir simge: pencereler yeniden kuruldukça simge tutamacı birikmesin.
    static APP_ICONS: RefCell<Vec<(i32, isize)>> = const { RefCell::new(Vec::new()) };
}

pub fn app_icon(size: i32) -> HICON {
    APP_ICONS.with(|c| {
        let mut icons = c.borrow_mut();
        if let Some((_, h)) = icons.iter().find(|i| i.0 == size) {
            return HICON(*h as _);
        }
        let icon = load_icon(size);
        if !icon.is_invalid() {
            icons.push((size, icon.0 as isize));
        }
        icon
    })
}

/// Logodan `size` piksellik simge: istenen boyuta en yakın büyük görüntü kullanılır.
fn load_icon(size: i32) -> HICON {
    let ico = APP_ICO;
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut best: Option<(i32, usize, usize)> = None;
    for i in 0..count {
        let e = &ico[6 + 16 * i..6 + 16 * (i + 1)];
        let w = if e[0] == 0 { 256 } else { e[0] as i32 };
        let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        let better = match best {
            None => true,
            Some((bw, _, _)) => (w >= size && (bw < size || w < bw)) || (bw < size && w > bw),
        };
        if better {
            best = Some((w, off, len));
        }
    }
    let Some((_, off, len)) = best else { return HICON::default() };
    unsafe {
        CreateIconFromResourceEx(&ico[off..off + len], TRUE, 0x0003_0000, size, size, LR_DEFAULTCOLOR).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn device_order_left_to_right() {
        // Hesap yokken ekleme ikonu; sıra: Windows eşleri, RDP, Mac (Başlat'a bitişik).
        assert_eq!(device_list(false, &[], &[], true, &[], &[], true), vec![Device::RdpSetup, Device::Mac]);
        let acc = keys(&["burak@ofis", "özge@ofis", "@ev"]);
        assert_eq!(
            device_list(true, &keys(&["pc1"]), &[], true, &acc, &[], true),
            vec![
                Device::Pc("pc1".into()),
                Device::Rdp("burak@ofis".into()),
                Device::Rdp("özge@ofis".into()),
                Device::Rdp("@ev".into()),
                Device::Mac
            ]
        );
        // Gizlenen hesap listede yok; hepsi gizliyse ekleme ikonu da çıkmaz (hesap var).
        assert_eq!(device_list(false, &[], &[], true, &acc, &keys(&["özge@ofis"]), false), vec![Device::Rdp("burak@ofis".into()), Device::Rdp("@ev".into())]);
        assert_eq!(device_list(false, &[], &[], true, &acc, &acc, true), vec![Device::Mac]);
        // Ana anahtar kapalı: hiçbir RDP ikonu yok.
        assert_eq!(device_list(false, &[], &[], false, &acc, &[], true), vec![Device::Mac]);
        assert_eq!(device_list(false, &[], &[], false, &[], &[], false), vec![]);
        // Windows bilgisayarlar en solda; hiç yokken ekleme ikonu, gizlenen listede yok.
        assert_eq!(device_list(true, &[], &[], false, &[], &[], true), vec![Device::PcSetup, Device::Mac]);
        let pcs = keys(&["111111111", "222222222"]);
        assert_eq!(
            device_list(true, &pcs, &keys(&["111111111"]), true, &[], &[], true),
            vec![Device::Pc("222222222".into()), Device::RdpSetup, Device::Mac]
        );
        assert_eq!(device_list(true, &pcs, &pcs, false, &[], &[], false), vec![]);
    }

    /// Elle: `AYNA_ONIZLEME=<klasör> cargo test --release --locked icon_preview -- --ignored`. İkonları ham BGRA
    /// olarak yazar (dosya adında en ve boy); ekranda hiçbir şey açılmaz.
    #[test]
    #[ignore]
    fn icon_preview() {
        let dir = std::path::PathBuf::from(std::env::var("AYNA_ONIZLEME").expect("AYNA_ONIZLEME"));
        for (n, s) in [1.0f32, 1.25, 1.5, 2.0].into_iter().enumerate() {
            let (w, h) = ((44.0 * s) as i32, (48.0 * s) as i32);
            for light in [false, true] {
                let icons = [(Device::Mac, ""), (Device::Rdp("a".into()), "O"), (Device::Rdp("b".into()), "S2"), (Device::Pc("c".into()), "İ"), (Device::Pc("d".into()), "W9"), (Device::RdpSetup, "")];
                for (i, (device, badge)) in icons.iter().enumerate() {
                    let px = render_taskbar_icon(device, badge, w, h, s, light, i == 2, false, if i == 1 { 2 } else { 0 });
                    let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
                    std::fs::write(dir.join(format!("ikon_{n}_{}_{i}_{w}x{h}.raw", light as u8)), bytes).unwrap();
                }
            }
        }
    }
}
