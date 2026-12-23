//! Uzak Masaüstü oturum penceresi: Windows'un Uzak Masaüstü denetimi (mstscax.dll, `MsTscAx.MsTscAx`)
//! Ayna'nın kendi penceresinde, Mac penceresi gibi çerçevesiz ve görev çubuğundaki ikonun monitöründe alt
//! ortada açılır. Her hesabın kendi penceresi var; aynı hesaba yeniden tıklanınca o pencere öne gelir.
//!
//! Denetim Windows'la gelen atl.dll'in "AtlAxWin" penceresinde barındırılır; özellikler geç bağlamayla
//! (`IDispatch`: ad → DISPID → Invoke) yazılır: tür kitaplığı ya da üretilmiş arayüz gerekmez, eski
//! Windows'ta olmayan bir özellik yalnız atlanır. Bağlantı durumu 500 ms'de bir `Connected` okunarak izlenir
//! (olay alıcısı yok). Parola yalnız bağlanırken Kimlik Bilgisi Yöneticisi'nden okunur ve denetime verilir;
//! Ayna'nın tuttuğu kopyalar sıfırlanır, denetimin kendi kopyası denetimin işidir. Alta al, tam ekran ve kapat düğmeleri ortak köşe katmanında (`frame`).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, BSTR, GUID, HRESULT, PCWSTR, VARIANT};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{
    IConnectionPointContainer, IDispatch, IDispatch_Impl, IDispatch_Vtbl, ITypeInfo, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT,
    DISPPARAMS, EXCEPINFO,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Ole::{RevokeDragDrop, DISPID_PROPERTYPUT};
use windows::Win32::System::Threading::{GetCurrentThreadId, OpenThread, WaitForSingleObject, THREAD_SYNCHRONIZE};
use windows::Win32::System::Variant::VT_DISPATCH;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetFocus, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::account::{self, Setting};
use crate::audio;
use crate::frame;
use crate::hub::{self, card_bg_alpha, hit, palette, point, text, Fonts, WM_MOUSELEAVE};
use crate::i18n::t;
use crate::macview;
use crate::rdpopts::{self, Link, Options, Screens, Sound};
use crate::rdp::{self, Pc, Secret};
use crate::taskbar::{self, Canvas};
use crate::toast;
use crate::{clipboard, dragout, keyswitch, mirror, pccapture, pchost, rdpdrag, screens, wincap};
use crate::util::{self, height, width};

const CLASS: PCWSTR = w!("iPhoneAyna.UzakOturum");
const PROG_ID: PCWSTR = w!("MsTscAx.MsTscAx");
/// LOCALE_USER_DEFAULT: adlar dilden bağımsız, yine de Invoke bir dil ister.
const LCID: u32 = 0x0400;

const TIMER_STATUS: usize = 1;
const TIMER_RESIZE: usize = 3;
const TIMER_PASTE: usize = 4;
const TIMER_DRAG: usize = 5;
const STATUS_MS: u32 = 500;
/// Boyut değişikliği uzak oturuma bu kadar durulunca bildirilir (kaydırıcı sürüklenirken her adımda değil).
const RESIZE_MS: u32 = 700;
/// Reddedilen boyut bildirimi giderek seyrekleşerek yinelenir: ilki bu kadar sonra, en seyrek 32 sn'de bir.
const RETRY_MS: u32 = 2000;
/// Bağlan çağrısından hemen sonra okunan "kopuk" sayılmaz: denetim durumu bir an geç güncelleyebilir.
const GRACE: Duration = Duration::from_millis(1500);
/// "Bağlantıyı kes"ten sonra denetimin oturumu kapatması en çok bu kadar beklenir.
const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// Bırakılan dosyaların listesi uzak panoya bu sürede ulaşır; tıklamayla Ctrl+V arası.
const PASTE_MS: u32 = 900;
const CLICK_MS: u32 = 350;

// ---------------------------------------------------------------------------------------------
// Saf hesaplar.

/// Uzak masaüstünün boyutu: pencerenin iç alanı, 4'ün katı, en az 640×480 (küçüğünü SmartSizing ölçekler).
pub fn desktop_size(w: i32, h: i32) -> (i32, i32) {
    ((w / 4 * 4).clamp(640, 8192), (h / 4 * 4).clamp(480, 8192))
}

/// Pencerenin oranı: yuvarlama farkı kadar oynayan değer alınmaz, yoksa pencere her gösterilişte bir piksel
/// küçülür ve uzak masaüstü boşuna yeniden boyutlanırdı.
fn steady_aspect(old: f32, w: i32, h: i32) -> f32 {
    let new = w as f32 / h.max(1) as f32;
    if (new - old).abs() > old * 0.01 {
        new
    } else {
        old
    }
}

/// Bu bilgisayarın ölçeği uzak oturuma: (masaüstü ölçeği %, aygıt ölçeği %). Uzak Masaüstü aygıt ölçeğinde
/// yalnız 100/140/180 kabul eder.
pub fn scale_factors(scale: f32) -> (i32, i32) {
    let desktop = ((scale * 100.0 / 25.0).round() as i32 * 25).clamp(100, 500);
    let device = if scale < 1.3 {
        100
    } else if scale < 1.7 {
        140
    } else {
        180
    };
    (desktop, device)
}

/// Fiziksel boyut (mm) 96 DPI × ölçekten; Uzak Masaüstü 10–10000 arası ister.
fn millimeters(px: i32, scale: f32) -> i32 {
    ((px as f32 * 25.4 / (96.0 * scale.max(0.5))).round() as i32).clamp(10, 10000)
}

// ---------------------------------------------------------------------------------------------
// Geç bağlama.

/// IDispatch üstünden ad ile erişim. Bilinmeyen ad (DISP_E_UNKNOWNNAME) ya da Invoke hatası `false`/`None`
/// döner; çağıran o özelliği atlar.
struct Disp(IDispatch);

impl Disp {
    unsafe fn id(&self, name: &str) -> Option<i32> {
        let wide = util::wide(name);
        let names = [PCWSTR(wide.as_ptr())];
        let mut id = 0i32;
        self.0.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, LCID, &mut id).ok()?;
        Some(id)
    }

    /// Bağımsız değişkenler COM kuralı gereği ters sırada verilir. Bilinmeyen ad DISP_E_UNKNOWNNAME döner.
    unsafe fn invoke_hr(&self, name: &str, flags: DISPATCH_FLAGS, args: &mut [VARIANT], result: Option<*mut VARIANT>) -> windows::core::Result<()> {
        let Some(id) = self.id(name) else { return Err(DISP_E_UNKNOWNNAME.into()) };
        let mut named = DISPID_PROPERTYPUT;
        let put = flags == DISPATCH_PROPERTYPUT;
        let params = DISPPARAMS {
            rgvarg: if args.is_empty() { std::ptr::null_mut() } else { args.as_mut_ptr() },
            rgdispidNamedArgs: if put { &mut named } else { std::ptr::null_mut() },
            cArgs: args.len() as u32,
            cNamedArgs: u32::from(put),
        };
        self.0.Invoke(id, &GUID::zeroed(), LCID, flags, &params, result, None, None)
    }

    unsafe fn invoke(&self, name: &str, flags: DISPATCH_FLAGS, args: &mut [VARIANT], result: Option<*mut VARIANT>) -> bool {
        self.invoke_hr(name, flags, args, result).is_ok()
    }

    unsafe fn put(&self, name: &str, value: &mut VARIANT) -> bool {
        self.invoke(name, DISPATCH_PROPERTYPUT, std::slice::from_mut(value), None)
    }

    unsafe fn set(&self, name: &str, value: impl Into<VARIANT>) -> bool {
        let mut v = value.into();
        self.put(name, &mut v)
    }

    unsafe fn get(&self, name: &str) -> Option<VARIANT> {
        let mut out = VARIANT::default();
        self.invoke(name, DISPATCH_PROPERTYGET, &mut [], Some(&mut out)).then_some(out)
    }

    unsafe fn get_i32(&self, name: &str) -> Option<i32> {
        i32::try_from(&self.get(name)?).ok()
    }

    /// Nesne döndüren özellik (ör. `AdvancedSettings2`). Dönen VARIANT düşerken kendi başvurusunu bırakır;
    /// burada ayrıca bir başvuru alınır.
    unsafe fn get_disp(&self, name: &str) -> Option<Disp> {
        let v = self.get(name)?;
        let raw = v.as_raw();
        if raw.Anonymous.Anonymous.vt != VT_DISPATCH.0 {
            return None;
        }
        let p = raw.Anonymous.Anonymous.Anonymous.pdispVal;
        IDispatch::from_raw_borrowed(&p).cloned().map(Disp)
    }

    /// Denetimin kapanma nedeni için kendi açıklaması (Windows'un dilinde).
    unsafe fn error_text(&self, reason: i32, extended: i32) -> Option<String> {
        let mut out = VARIANT::default();
        let mut args = [VARIANT::from(extended as u32), VARIANT::from(reason as u32)];
        self.invoke("GetErrorDescription", DISPATCH_METHOD, &mut args, Some(&mut out)).then_some(())?;
        BSTR::try_from(&out).ok().map(|b| b.to_string().split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty())
    }

    unsafe fn call(&self, name: &str, args: &mut [VARIANT]) -> bool {
        self.invoke(name, DISPATCH_METHOD, args, None)
    }

    /// Parola (geç bağlamayla): ham BSTR tamponu `SysAllocStringLen` ile ayrılır, VARIANT onu sahiplenmez;
    /// Invoke'tan sonra tampon sıfırlanır ve serbest bırakılır.
    unsafe fn put_secret(&self, name: &str, secret: &Secret) -> windows::core::Result<()> {
        with_secret_bstr(secret, |raw| {
            let v = VARIANT::from_raw(windows::core::imp::VARIANT {
                Anonymous: windows::core::imp::VARIANT_0 {
                    Anonymous: windows::core::imp::VARIANT_0_0 {
                        vt: windows::core::imp::VT_BSTR,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: windows::core::imp::VARIANT_0_0_0 { bstrVal: raw },
                    },
                },
            });
            // VariantClear çalışmasın: tamponu aşağıda kendimiz sıfırlayıp bırakıyoruz.
            let mut v = std::mem::ManuallyDrop::new(v);
            self.invoke_hr(name, DISPATCH_PROPERTYPUT, std::slice::from_mut(&mut *v), None)
        })
    }
}

/// Parolanın BSTR kopyası yalnız `f` süresince yaşar; ardından içeriği sıfırlanıp `SysFreeString` ile bırakılır.
/// Tampon paylaşılan bir başvurudan değil, sahip olduğumuz ham göstericiden yazılır.
unsafe fn with_secret_bstr<R>(secret: &Secret, f: impl FnOnce(*const u16) -> windows::core::Result<R>) -> windows::core::Result<R> {
    let wide = secret.as_wide();
    let raw = SysAllocStringLen(Some(wide)).into_raw();
    if raw.is_null() {
        return Err(E_OUTOFMEMORY.into());
    }
    let r = f(raw);
    rdp::wipe(std::slice::from_raw_parts_mut(raw as *mut u16, wide.len()));
    // BSTR sarmalayıcısı yalnız SysFreeString'e vermek için; kendi Drop'u ikinci kez bırakmasın.
    let owned = std::mem::ManuallyDrop::new(BSTR::from_raw(raw));
    SysFreeString(&*owned);
    r
}

// ---------------------------------------------------------------------------------------------
// Denetimin barındırılması (atl.dll).

type AxInit = unsafe extern "system" fn() -> BOOL;
type AxGetControl = unsafe extern "system" fn(HWND, *mut *mut c_void) -> HRESULT;

thread_local! {
    static GET_CONTROL: Cell<Option<AxGetControl>> = const { Cell::new(None) };
    static HOST_TRIED: Cell<bool> = const { Cell::new(false) };
    static SESSIONS: RefCell<Vec<Session>> = const { RefCell::new(Vec::new()) };
    /// Oturum pencerelerinin görünmeyen sahibi: sahipli pencerenin görev çubuğu düğmesi olmaz (giriş RDP ikonu).
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
}

/// atl.dll (yalnız System32'den: çalışma dizinindeki bir kopya yüklenmesin) ve "AtlAxWin" sınıfı, bir kez.
unsafe fn host() -> Option<AxGetControl> {
    if let Some(f) = GET_CONTROL.with(|c| c.get()) {
        return Some(f);
    }
    if HOST_TRIED.with(|c| c.replace(true)) {
        return None;
    }
    let Ok(module) = LoadLibraryExW(w!("atl.dll"), HANDLE::default(), LOAD_LIBRARY_SEARCH_SYSTEM32) else {
        util::log("Uzak Masaüstü: atl.dll yüklenemedi.");
        return None;
    };
    let (Some(init), Some(get)) =
        (GetProcAddress(module, windows::core::s!("AtlAxWinInit")), GetProcAddress(module, windows::core::s!("AtlAxGetControl")))
    else {
        util::log("Uzak Masaüstü: atl.dll'de AtlAxWinInit/AtlAxGetControl yok.");
        return None;
    };
    let init: AxInit = std::mem::transmute(init);
    let get: AxGetControl = std::mem::transmute(get);
    if !init().as_bool() {
        util::log("Uzak Masaüstü: AtlAxWinInit başarısız.");
        return None;
    }
    GET_CONTROL.with(|c| c.set(Some(get)));
    Some(get)
}

/// `parent` içinde denetimi barındıran çocuk pencere ve denetimin IDispatch'i. Denetim kayıtlı değilse
/// (mstscax yok) pencere yine oluşur ama denetim alınamaz: o zaman pencere de kaldırılır.
unsafe fn create_control(parent: HWND, instance: HINSTANCE) -> Option<(HWND, IDispatch)> {
    let get = host()?;
    let ax = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        w!("AtlAxWin"),
        PROG_ID,
        WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        0,
        0,
        640,
        480,
        parent,
        HMENU::default(),
        instance,
        None,
    )
    .ok()?;
    let mut raw: *mut c_void = std::ptr::null_mut();
    let unknown = (get(ax, &mut raw).is_ok() && !raw.is_null()).then(|| windows::core::IUnknown::from_raw(raw));
    match unknown.and_then(|u| u.cast::<IDispatch>().ok()) {
        Some(d) => Some((ax, d)),
        None => {
            let _ = DestroyWindow(ax);
            util::log("Uzak Masaüstü denetimi (MsTscAx) oluşturulamadı.");
            None
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Denetimin geç bağlamayla verilmeyen ayarları ve olayları.

/// IMsRdpClientNonScriptable5. Yöntemlerin yerleri (vtable) mstscax.dll'in kendi tür kitaplığından okundu; testte
/// (`activex_host_reads_back_properties`) yazılıp geri okunarak doğrulanır.
const NON_SCRIPTABLE5: GUID = GUID::from_u128(0x4f6996d5_d7b1_412c_b0ff_063718566907);
const PUT_USE_MULTIMON: usize = 53;
const PUT_ALLOW_PROMPTING: usize = 63;

/// Açık/kapalı ayarı yazar; arayüz yoksa (eski Windows) `false`.
unsafe fn put_flag(disp: &IDispatch, slot: usize, on: bool) -> bool {
    let mut p: *mut c_void = std::ptr::null_mut();
    if disp.query(&NON_SCRIPTABLE5, &mut p).is_err() || p.is_null() {
        return false;
    }
    let _owner = windows::core::IUnknown::from_raw(p);
    let table = *(p as *const *const *const c_void);
    let put: unsafe extern "system" fn(*mut c_void, i16) -> HRESULT = std::mem::transmute(*table.add(slot));
    put(p, if on { -1 } else { 0 }).is_ok()
}

#[cfg(test)]
unsafe fn get_flag(disp: &IDispatch, put_slot: usize) -> Option<bool> {
    let mut p: *mut c_void = std::ptr::null_mut();
    disp.query(&NON_SCRIPTABLE5, &mut p).ok().ok()?;
    let _owner = windows::core::IUnknown::from_raw(p);
    let table = *(p as *const *const *const c_void);
    let get: unsafe extern "system" fn(*mut c_void, *mut i16) -> HRESULT = std::mem::transmute(*table.add(put_slot + 1));
    let mut v = 0i16;
    get(p, &mut v).is_ok().then_some(v != 0)
}

/// IMsRdpExtendedSettings: 3 put_Property(BSTR, VARIANT*), 4 get_Property(BSTR, VARIANT*). Ölçek bağlanmadan önce
/// buradan verilir (mstsc gibi): yoksa oturum her girişte %100 sanılıyor, doğru ölçek ancak bağlandıktan sonra
/// geliyordu ve açık uygulamalar boyutunu yitiriyordu.
const EXTENDED_SETTINGS: GUID = GUID::from_u128(0x302d8188_0052_4807_806a_362b628f9ac5);

/// Arayüz yoksa ya da ad tanınmıyorsa `false`.
unsafe fn put_property(disp: &IDispatch, name: &str, value: &VARIANT) -> bool {
    let mut p: *mut c_void = std::ptr::null_mut();
    if disp.query(&EXTENDED_SETTINGS, &mut p).is_err() || p.is_null() {
        return false;
    }
    let _owner = windows::core::IUnknown::from_raw(p);
    let table = *(p as *const *const *const c_void);
    let put: unsafe extern "system" fn(*mut c_void, *const u16, *const VARIANT) -> HRESULT = std::mem::transmute(*table.add(3));
    let name = BSTR::from(name);
    put(p, name.as_ptr(), value).is_ok()
}

#[cfg(test)]
unsafe fn get_property(disp: &IDispatch, name: &str) -> Option<VARIANT> {
    let mut p: *mut c_void = std::ptr::null_mut();
    disp.query(&EXTENDED_SETTINGS, &mut p).ok().ok()?;
    let _owner = windows::core::IUnknown::from_raw(p);
    let table = *(p as *const *const *const c_void);
    let get: unsafe extern "system" fn(*mut c_void, *const u16, *mut VARIANT) -> HRESULT = std::mem::transmute(*table.add(4));
    let name = BSTR::from(name);
    let mut v = VARIANT::default();
    get(p, name.as_ptr(), &mut v).is_ok().then_some(v)
}

// ---------------------------------------------------------------------------------------------
// İmleç.
//
// Uzak oturum imleci kendi ölçeğinde gönderir (%200'de iki kat büyük) ve denetim onu olduğu gibi gösterir. Hesapta
// bu bilgisayarınkinden farklı bir ölçek seçilmişse (laptopta %200) imleç koskoca kalırdı. İmleci koyan pencere
// (IHWindowClass) denetimin kendi iş parçacığında: pencere kancası oraya takılamaz (ölçüldü,
// `control_reports_the_end`), o iş parçacığına ileti kancası takılır. Her WM_SETCURSOR'dan sonra imlecin bu
// bilgisayarın ölçeğine getirilmiş kopyası konur. Oturum bu bilgisayarın ölçeğindeyse imlece dokunulmaz.

/// Takılı kancalar: (iş parçacığı, kanca, oran, oturum penceresi, iş parçacığının tutamacı). Kanca başka iş
/// parçacığında çalışır: durum burada, kilitle. Tutamaç açıkken Windows o numarayı yeni bir iş parçacığına vermez;
/// iş parçacığı bitince kaydı atılır (yoksa aynı numarayı alan yeni girdi iş parçacığına kanca takılmazdı).
static CURSOR_HOOKS: std::sync::Mutex<Vec<(u32, isize, f32, isize, isize)>> = std::sync::Mutex::new(Vec::new());
/// (özgün imleç, oran yüzdesi, kopya). İmleçler süreç genelinde geçerli.
static RESIZED: std::sync::Mutex<Vec<(isize, i32, isize)>> = std::sync::Mutex::new(Vec::new());

/// İmlecin çizileceği oran: bu bilgisayarın ölçeği / oturuma verilmiş ölçek (verilemediyse 1).
fn cursor_ratio(here: f32, session: Option<i32>) -> f32 {
    session.filter(|p| *p > 0).map_or(1.0, |p| here / (p as f32 / 100.0))
}

/// Oranı günceller; denetimin pencerelerinin iş parçacıklarına (bağlanınca oluşurlar) kanca takar.
unsafe fn hook_cursor(hwnd: HWND) {
    let Some((ax, ratio)) = with(hwnd, |s| (s.ax, cursor_ratio(s.scale, s.given))) else { return };
    let mut threads: Vec<u32> = Vec::new();
    unsafe extern "system" fn each(child: HWND, list: LPARAM) -> BOOL {
        let list = &mut *(list.0 as *mut Vec<u32>);
        let t = GetWindowThreadProcessId(child, None);
        // Ayna'nın kendi iş parçacığındaki pencereler imleç koymuyor: oraya kanca gerekmez.
        if t != 0 && t != GetCurrentThreadId() && !list.contains(&t) {
            list.push(t);
        }
        TRUE
    }
    let _ = EnumChildWindows(ax, Some(each), LPARAM(&mut threads as *mut Vec<u32> as isize));
    let mut hooks = CURSOR_HOOKS.lock().unwrap_or_else(|e| e.into_inner());
    hooks.retain(|e| {
        let ended = WaitForSingleObject(HANDLE(e.4 as _), 0) == WAIT_OBJECT_0;
        if ended {
            drop_hook(e);
        }
        !ended
    });
    for e in hooks.iter_mut().filter(|e| e.3 == hwnd.0 as isize) {
        e.2 = ratio;
    }
    for t in threads {
        if hooks.iter().any(|e| e.0 == t) {
            continue;
        }
        let Ok(thread) = OpenThread(THREAD_SYNCHRONIZE, false, t) else { continue };
        match SetWindowsHookExW(WH_CALLWNDPROCRET, Some(cursor_hook), HINSTANCE::default(), t) {
            Ok(h) => hooks.push((t, h.0 as isize, ratio, hwnd.0 as isize, thread.0 as isize)),
            Err(_) => {
                let _ = CloseHandle(thread);
            }
        }
    }
}

/// Oturum kapandı: kancaları kalkar.
fn unhook_cursor(hwnd: HWND) {
    let mut hooks = CURSOR_HOOKS.lock().unwrap_or_else(|e| e.into_inner());
    hooks.retain(|e| {
        let mine = e.3 == hwnd.0 as isize;
        if mine {
            drop_hook(e);
        }
        !mine
    });
}

fn drop_hook(e: &(u32, isize, f32, isize, isize)) {
    unsafe {
        let _ = UnhookWindowsHookEx(HHOOK(e.1 as _));
        let _ = CloseHandle(HANDLE(e.4 as _));
    }
}

unsafe extern "system" fn cursor_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && lp.0 != 0 {
        let m = &*(lp.0 as *const CWPRETSTRUCT);
        if m.message == WM_SETCURSOR {
            let thread = GetCurrentThreadId();
            // Kanca yalnız denetimin kendi iş parçacıklarında: oradaki her imleç o oturumun.
            let ratio = CURSOR_HOOKS.lock().ok().and_then(|h| h.iter().find(|e| e.0 == thread).map(|e| e.2));
            if let Some(ratio) = ratio {
                if let Some(c) = resized_cursor(GetCursor(), ratio) {
                    SetCursor(c);
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wp, lp)
}

/// İmlecin `ratio` oranında kopyası; gerekmiyorsa (oran 1'e yakın, Windows'un kendi imleci, zaten kopya) `None`.
/// Windows'un imleçleri bu bilgisayarın boyutunda gelir: onlara dokunulmaz.
unsafe fn resized_cursor(c: HCURSOR, ratio: f32) -> Option<HCURSOR> {
    if c.is_invalid() || (ratio - 1.0).abs() < 0.08 {
        return None;
    }
    let pct = (ratio * 100.0).round() as i32;
    {
        let r = RESIZED.lock().ok()?;
        if r.iter().any(|e| e.2 == c.0 as isize) {
            return None;
        }
        if let Some(e) = r.iter().find(|e| e.0 == c.0 as isize && e.1 == pct) {
            return Some(HCURSOR(e.2 as _));
        }
    }
    const SYSTEM: [PCWSTR; 14] = [IDC_ARROW, IDC_IBEAM, IDC_WAIT, IDC_CROSS, IDC_UPARROW, IDC_SIZENWSE, IDC_SIZENESW, IDC_SIZEWE, IDC_SIZENS, IDC_SIZEALL, IDC_NO, IDC_HAND, IDC_APPSTARTING, IDC_HELP];
    if SYSTEM.iter().any(|id| LoadCursorW(HINSTANCE::default(), *id).is_ok_and(|s| s == c)) {
        return None;
    }
    let (w, h) = cursor_size(c)?;
    let (nw, nh) = (((w as f32 * ratio).round() as i32).max(8), ((h as f32 * ratio).round() as i32).max(8));
    if nw == w {
        return None;
    }
    let copy = HCURSOR(CopyImage(HANDLE(c.0), IMAGE_CURSOR, nw, nh, IMAGE_FLAGS(0)).ok()?.0);
    let mut r = RESIZED.lock().ok()?;
    // Uzak imleçler değiştikçe birikmesin: gösterilmekte olan dışındakiler bırakılır.
    if r.len() >= 64 {
        let now = GetCursor().0 as isize;
        r.retain(|e| {
            let keep = e.2 == now;
            if !keep {
                let _ = DestroyCursor(HCURSOR(e.2 as _));
            }
            keep
        });
    }
    r.push((c.0 as isize, pct, copy.0 as isize));
    Some(copy)
}

/// İmlecin piksel boyutu (tek renkli imlecin maskesi iki kat yüksektir).
unsafe fn cursor_size(c: HCURSOR) -> Option<(i32, i32)> {
    let mut info = ICONINFO::default();
    GetIconInfo(HICON(c.0), &mut info).ok()?;
    let color = !info.hbmColor.is_invalid();
    let mut bm = BITMAP::default();
    let got = GetObjectW(if color { info.hbmColor } else { info.hbmMask }, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut BITMAP as _));
    for b in [info.hbmColor, info.hbmMask] {
        if !b.is_invalid() {
            let _ = DeleteObject(b);
        }
    }
    (got > 0).then_some((bm.bmWidth, if color { bm.bmHeight } else { bm.bmHeight / 2 }))
}

/// Denetim bağlantının kapandığını bildirdi: wParam neden.
const WM_APP_SIGNED_OUT: u32 = WM_APP + 91;
const EVENT_DISCONNECTED: i32 = 4;

#[windows::core::interface("336d5562-efa8-482e-8cb3-c5c0fc7a7db6")]
unsafe trait IMsTscAxEvents: IDispatch {}

#[windows::core::implement(IMsTscAxEvents, IDispatch)]
struct Events {
    hwnd: HWND,
}

impl IMsTscAxEvents_Impl for Events_Impl {}

impl IDispatch_Impl for Events_Impl {
    fn GetTypeInfoCount(&self) -> windows::core::Result<u32> {
        Ok(0)
    }

    fn GetTypeInfo(&self, _: u32, _: u32) -> windows::core::Result<ITypeInfo> {
        Err(E_NOTIMPL.into())
    }

    fn GetIDsOfNames(&self, _: *const GUID, _: *const PCWSTR, _: u32, _: u32, _: *mut i32) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Invoke(
        &self,
        id: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        params: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> windows::core::Result<()> {
        if id == EVENT_DISCONNECTED && !params.is_null() {
            unsafe {
                let p = &*params;
                if p.cArgs >= 1 && !p.rgvarg.is_null() {
                    let reason = i32::try_from(&*p.rgvarg).unwrap_or(0);
                    // Denetimin içinden çağrılıyor: iş pencerenin kendi iletisinde yapılır.
                    let _ = PostMessageW(self.hwnd, WM_APP_SIGNED_OUT, WPARAM(reason as usize), LPARAM(0));
                }
            }
        }
        Ok(())
    }
}

/// Denetimin olaylarını pencereye bağlar.
unsafe fn listen(disp: &IDispatch, hwnd: HWND) -> windows::core::Result<()> {
    let container: IConnectionPointContainer = disp.cast()?;
    let point = container.FindConnectionPoint(&IMsTscAxEvents::IID)?;
    let sink: IMsTscAxEvents = Events { hwnd }.into();
    point.Advise(&sink.cast::<windows::core::IUnknown>()?)?;
    Ok(())
}

/// Oturum açılamadıysa nedeni.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Login {
    /// Kullanıcı adı ya da parola yanlış.
    Wrong,
    Locked,
    Disabled,
    Expired,
    /// Sunucu parola dışında bir şey istiyor olabilir (akıllı kart, ağ geçidi): Ayna soramaz.
    Other,
}

/// Denetimin kapanma nedeni (OnDisconnected) bir oturum açma sorunu mu.
fn login_problem(reason: i32) -> Option<Login> {
    match reason {
        2055 | 2567 => Some(Login::Wrong),
        3335 => Some(Login::Locked),
        2823 | 3079 => Some(Login::Disabled),
        3591 | 3847 | 4615 => Some(Login::Expired),
        // Alt bayt 7: güvenlik katmanı (kimlik doğrulama) hatası.
        r if r > 0xFF && r & 0xFF == 7 => Some(Login::Other),
        _ => None,
    }
}

/// Hesabın kayıtlı parolası reddedildi mi: yenisi yazılana dek o parola yeniden gönderilmez (yinelenen yanlış
/// denemeler etki alanı hesabını kilitleyebilir). Uygulama yeniden açılınca da geçerlidir.
fn refused(key: &str) -> bool {
    account::get(Setting::Refused, &account::rdp_id(key)).is_some()
}

/// Hesaba yeni parola yazıldı ya da kullanıcısı/adresi değişti.
pub fn password_changed(key: &str) {
    account::set(Setting::Refused, &account::rdp_id(key), "");
}

// ---------------------------------------------------------------------------------------------
// Oturumlar.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Conn {
    Connecting,
    Connected,
    /// Kopuk: denetim gizlenir, yerine durum metni ve "Yeniden bağlan".
    Down,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Btn {
    Reconnect,
    Close,
}

/// Bırakılan dosyalar uzak panoda: bırakılan yere (ekran koordinatı) tıklanıp Ctrl+V gönderilecek.
#[derive(Clone, Copy)]
struct Paste {
    x: i32,
    y: i32,
    clicked: bool,
}

struct Session {
    /// Hesap anahtarı (`rdp::account_key`).
    key: String,
    title: String,
    /// Bağlantı bilgisi (parola yok).
    pc: Pc,
    hwnd: HWND,
    ax: HWND,
    disp: IDispatch,
    conn: Conn,
    /// Son bağlan çağrısının anı ve o denemede bağlanılıp bağlanılmadığı.
    started: Instant,
    ever: bool,
    /// "Bağlantıyı kes" istendi: oturum kapanınca pencere kaldırılır.
    closing: Option<Instant>,
    /// Pencerenin oranı: önce monitörünki, sonra uzak masaüstününki.
    aspect: f32,
    /// Uzak oturuma en son bildirilen boyut ve ölçek: aynısı yeniden gönderilmez (her bildirim uzak ekranı yeniler).
    sent: Option<(i32, i32, i32, i32)>,
    /// Boyut bildirimi kaç kez başarısız oldu (oturum açılırken ya da kilit ekranında uzak taraf kabul etmez).
    failed: u32,
    /// Mini pencere: sağ altta küçük, hep üstte; uzak masaüstünün boyutu değişmez, görüntü küçülür.
    mini: bool,
    /// Son bağlantı denemesi oturum açamadıysa nedeni; değilse denetimin açıklaması.
    login: Option<Login>,
    why: String,
    /// Denetime parola verildi: hesabın parolası silinirse geri alınır.
    gave: bool,
    /// Bütün monitörlere yayılmış olarak bağlandı: uzak masaüstünün boyutunu denetim yönetir.
    multi: bool,
    /// Ekran düzeni değişti: oturum kapanınca yeni ayarla kendiliğinden yeniden bağlanılır.
    again: Option<Instant>,
    /// Denetimin dosya bırakma hedefi yapılmış tam ekran penceresi.
    full_target: isize,
    paste: Option<Paste>,
    /// Uzaktan buraya sürükleme.
    drag: rdpdrag::Drag,
    /// Aynasına tıklanarak getirildiği monitör; ikonuna tıklanınca unutulur.
    on: Option<HMONITOR>,
    /// Bağlanınca tam ekrana geçilecek (panelden, bağlantı yokken istendi).
    want_full: bool,
    scale: f32,
    /// Oturuma verilmiş masaüstü ölçeği (%); verilemediyse yok. İmleç buna göre ölçeklenir.
    given: Option<i32>,
    fonts: Fonts,
    hover: Option<Btn>,
    pressed: Option<Btn>,
    tracking: bool,
}

/// Oturum penceresinden bulunur. İçinden ileti pompalayan çağrı yapılmaz.
fn with<R>(hwnd: HWND, f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    SESSIONS.with(|c| c.try_borrow_mut().ok().and_then(|mut v| v.iter_mut().find(|s| s.hwnd == hwnd).map(f)))
}

fn find(key: &str) -> Option<HWND> {
    SESSIONS.with(|c| c.try_borrow().ok().and_then(|v| v.iter().find(|s| s.key == key && s.closing.is_none()).map(|s| s.hwnd)))
}

/// Hesabın Ayna penceresinde açık (kapatılmakta olmayan) bir oturumu var mı (panelin "açık" rozeti).
pub fn is_open(key: &str) -> bool {
    find(key).is_some()
}

/// Hesabın görünür oturum penceresi (görev çubuğu ikonunun alt göstergesi için).
pub fn frame(key: &str) -> Option<HWND> {
    find(key).filter(|h| unsafe { IsWindowVisible(*h).as_bool() })
}

/// Oturum penceresi görünür ve önde mi ya da mini mi (hep üsttedir): ikona tıklamak onu gizler.
pub fn is_front(key: &str) -> bool {
    frame(key).is_some_and(|h| unsafe { GetForegroundWindow() == h } || with(h, |s| s.mini) == Some(true))
}

/// Oturum sürüyor ya da kuruluyor mu (kopuk pencere sayılmaz).
pub fn is_live(key: &str) -> bool {
    find(key).and_then(|h| with(h, |s| s.conn != Conn::Down)).unwrap_or(false)
}

/// Görünür oturumlar: (hesap, ad, pencere, bağlı mı).
pub fn visible() -> Vec<(String, String, HWND, bool)> {
    let all: Vec<_> = SESSIONS
        .with(|c| c.try_borrow().map(|v| v.iter().filter(|s| s.closing.is_none()).map(|s| (s.key.clone(), s.title.clone(), s.hwnd, s.conn == Conn::Connected)).collect()))
        .unwrap_or_default();
    all.into_iter().filter(|s: &(String, String, HWND, bool)| unsafe { IsWindowVisible(s.2).as_bool() }).collect()
}

/// Görüntünün bulunduğu pencere: denetimin tam ekranı ya da çerçevenin kendisi.
pub unsafe fn surface(hwnd: HWND) -> HWND {
    if !control_full(hwnd) {
        return hwnd;
    }
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        if IsWindowVisible(h).as_bool() {
            (*(lp.0 as *mut Vec<HWND>)).push(h);
        }
        BOOL::from(true)
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = EnumThreadWindows(GetCurrentThreadId(), Some(collect), LPARAM(&mut all as *mut _ as isize));
    // Geçiş tuşunun perdesi de monitörü kaplar: o değil.
    all.into_iter().find(|h| *h != hwnd && keyswitch::guarded(*h).is_none() && is_full_window(hwnd, *h)).unwrap_or(hwnd)
}

/// Son 30 saniye isteniyorsa yakalama başlar; süren yakalama görüntünün bulunduğu pencereyi izler.
unsafe fn capture(hwnd: HWND) {
    if let Some(s) = screens::visible().into_iter().find(|s| s.frame == hwnd) {
        screens::apply_replay(&s);
        if wincap::active(hwnd) {
            wincap::retarget(hwnd, s.surface());
        }
    }
}

// Pencereye bırakılan dosyalar: uzak ekranda hangi klasörün açık olduğu bilinemez, dosyalar uzak panoya konur.

fn can_drop(hwnd: HWND) -> bool {
    with(hwnd, |s| s.conn == Conn::Connected && rdpopts::load(&s.key).clipboard).unwrap_or(false)
}

/// Denetim yerel panoyu uzak oturumla paylaşır: dosyalar panoya konur, sonra bırakılan yere yapıştırılır.
fn drop_files(hwnd: HWND, x: i32, y: i32, files: Vec<std::path::PathBuf>) -> bool {
    let ok = can_drop(hwnd) && clipboard::write_files(hwnd, &files).is_some();
    if !ok {
        toast::show(hwnd, t("Dosyalar panoya konamadı.", "Could not put the files on the clipboard."));
        return false;
    }
    with(hwnd, |s| s.paste = Some(Paste { x, y, clicked: false }));
    unsafe {
        SetTimer(hwnd, TIMER_PASTE, PASTE_MS, None);
    }
    true
}

/// Önce bırakılan yere tıklanır (uzaktaki klasör penceresi öne gelsin), sonra Ctrl+V. Arada kullanıcı başka bir şey
/// yapmaya başladıysa hiçbiri gönderilmez: dosyalar uzak panoda kalır.
unsafe fn paste_step(hwnd: HWND) {
    let _ = KillTimer(hwnd, TIMER_PASTE);
    let Some(p) = with(hwnd, |s| s.paste.take().filter(|_| s.conn == Conn::Connected)).flatten() else { return };
    let top = surface(hwnd);
    // Fare düğmeleri, Shift, Ctrl, Alt ve Windows tuşları.
    let busy = [0x01, 0x02, 0x04, 0x10, 0x11, 0x12, 0x5B, 0x5C].iter().any(|k| GetAsyncKeyState(*k) < 0);
    let free = !busy && !keyswitch::blocked(hwnd) && GetAncestor(WindowFromPoint(POINT { x: p.x, y: p.y }), GA_ROOT) == top;
    // Tıklamadan sonra imleç başka yere gittiyse kullanıcı başka bir şey yapıyor.
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let near = (pt.x - p.x).abs().max((pt.y - p.y).abs()) < 40;
    if free && !p.clicked {
        let _ = SetCursorPos(p.x, p.y);
        pccapture::mouse_button(0, true);
        pccapture::mouse_button(0, false);
        with(hwnd, |s| s.paste = Some(Paste { clicked: true, ..p }));
        SetTimer(hwnd, TIMER_PASTE, CLICK_MS, None);
    } else if free && near && GetForegroundWindow() == top {
        const CTRL: u16 = 0x1D;
        const V: u16 = 0x2F;
        for (scan, down) in [(CTRL, true), (V, true), (V, false), (CTRL, false)] {
            pccapture::key(scan, false, down);
        }
        toast::show(hwnd, t("Dosyalar bıraktığınız yere yapıştırılıyor…", "Pasting the files where you dropped them…"));
    } else {
        toast::show(
            hwnd,
            t("Dosyalar uzak panoda: istediğiniz klasörde Ctrl+V'ye basın.", "The files are on the remote clipboard: press Ctrl+V in the folder you want."),
        );
    }
}

/// Uzak ekrandan dışarı sürükleme (`rdpdrag`): yalnız görünen, bağlı ve panosu açık oturumda.
unsafe fn drag_step(hwnd: HWND) {
    let Some(mut drag) = with(hwnd, |s| s.drag) else { return };
    if rdpdrag::idle(&mut drag) {
    } else if can_drop(hwnd) && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
        rdpdrag::tick(&mut drag, hwnd, surface(hwnd), !keyswitch::blocked(hwnd));
    } else {
        rdpdrag::reset(&mut drag);
    }
    with(hwnd, |s| s.drag = drag);
}

const SINK: dragout::Sink = dragout::Sink { hover: |h, _, _, _, _, _, _| can_drop(h), leave: |_| {}, drop: drop_files };

/// Denetimin tam ekranı ayrı bir pencere: öbür monitörden sürüklenen dosya oraya da bırakılabilsin.
unsafe fn accept_drops(hwnd: HWND) {
    let full = surface(hwnd);
    let target = if full == hwnd { 0 } else { full.0 as isize };
    let Some(old) = with(hwnd, |s| std::mem::replace(&mut s.full_target, target)).filter(|old| *old != target) else { return };
    if old != 0 {
        let _ = RevokeDragDrop(HWND(old as _));
    }
    if target != 0 {
        dragout::register_on(full, hwnd, SINK);
    }
}

/// Bu hesap bütün monitörlere yayılmalı mı.
fn extends(key: &str) -> bool {
    rdpopts::load(key).screens == Screens::All && mirror::count() > 1
}

/// Görüntü seçenekleri değişti. Çözünürlük ve ölçek hemen uygulanır; monitörlere yayılma için kendiliğinden yeniden
/// bağlanılır (uzaktaki oturum açık kalır); öbürleri bir sonraki bağlantıda verilir.
pub fn options_changed(key: &str, later: bool) {
    let Some(h) = find(key) else { return };
    let all = extends(key);
    if later && with(h, |s| s.conn != Conn::Down && s.multi != all) == Some(true) {
        toast::show(h, t("Ekran düzeni değişiyor: yeniden bağlanılıyor…", "Changing the screen layout: reconnecting…"));
        unsafe { reconnect(h) };
        return;
    }
    if later {
        toast::show(h, t("Yeniden bağlanınca geçerli olur.", "Takes effect when you reconnect."));
        return;
    }
    with(h, |s| s.failed = 0);
    unsafe {
        if IsWindowVisible(h).as_bool() {
            place(h);
        }
        SetTimer(h, TIMER_RESIZE, 50, None);
    }
}

/// Oturumu kapatıp yeni ayarlarla yeniden bağlanır.
unsafe fn reconnect(hwnd: HWND) {
    leave_full(hwnd);
    mirror::clear(hwnd);
    let Some(disp) = with(hwnd, |s| {
        s.again = Some(Instant::now());
        s.conn = Conn::Connecting;
        s.want_full = false;
        s.disp.clone()
    }) else {
        return;
    };
    let d = Disp(disp);
    if d.get_i32("Connected") == Some(0) || !d.call("Disconnect", &mut []) {
        connect(hwnd);
    }
}

/// Pencerenin oranı: bütün monitörlere yayılmış oturumda onların tümününki (görüntü pencereye ezilerek sığmasın),
/// sabit çözünürlükte onunki.
fn shape(s: &Session) -> f32 {
    if s.multi {
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) };
        return w.max(1) as f32 / h.max(1) as f32;
    }
    rdpopts::load(&s.key).size.map_or(s.aspect, |(w, h)| w as f32 / h as f32)
}

/// Boyut ayarı değişti: görünen pencere yeniden yerleşir.
pub fn replace(key: &str) {
    if let Some(h) = frame(key) {
        unsafe { place(h) };
    }
}

/// Tam ekran ya da pencere. Bağlantı henüz yoksa kurulunca tam ekrana geçilir.
pub fn toggle_full(key: &str) {
    let Some(h) = find(key) else { return };
    unsafe {
        if leave_full(h) {
            return;
        }
        show(h);
        if connected_or_later(h) {
            full_screen(h);
        }
    }
}

/// Bağlıysa `true`; kuruluyorsa tam ekran bağlanınca yapılmak üzere not edilir (kopukken edilmez).
fn connected_or_later(hwnd: HWND) -> bool {
    with(hwnd, |s| {
        s.want_full = s.conn == Conn::Connecting;
        s.conn == Conn::Connected
    })
    .unwrap_or(false)
}

/// Mini pencere; zaten öyleyse olağan pencere.
pub fn toggle_mini(key: &str) {
    let Some(h) = find(key) else { return };
    unsafe {
        if IsWindowVisible(h).as_bool() && with(h, |s| s.mini) == Some(true) {
            show(h);
            return;
        }
        leave_full(h);
        with(h, |s| s.want_full = false);
        set_mini(h, true);
        place(h);
        // Çalışılan pencerenin odağı alınmaz.
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        taskbar::refresh();
    }
}

/// Hesabın oturum penceresini gizler; oturum sürer.
pub fn hide_key(key: &str) {
    if let Some(h) = find(key) {
        unsafe { hide(h) };
    }
}

/// Hesap panelde düzenlendi: açık oturum yeni anahtara, ada ve bağlantı bilgisine geçer ("Yeniden bağlan"
/// yeni adres/kullanıcıyla ve yeni hedefteki parolayla bağlansın).
pub fn rekey(old: &str, pc: &Pc) {
    let Some(hwnd) = find(old) else { return };
    let title = pc.label();
    with(hwnd, |s| {
        s.key = pc.key();
        s.title = title.clone();
        s.pc = pc.clone();
    });
    let t = util::wide(&title);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(t.as_ptr()));
    }
}

/// Hesap silindi: açık oturumu kapanır.
pub fn close_key(key: &str) {
    if let Some(hwnd) = find(key) {
        unsafe { close(hwnd) };
    }
}

/// Hesabın oturumunu Ayna'nın penceresinde açar; açıksa öne getirir (kopuksa yeniden bağlanır). Denetim
/// kurulamazsa false: çağıran Windows'un istemcisine düşer.
pub fn open(pc: &Pc) -> bool {
    let key = pc.key();
    unsafe {
        if let Some(hwnd) = find(&key) {
            let down = with(hwnd, |s| {
                s.pc = pc.clone();
                s.on = None;
                s.conn == Conn::Down
            })
            .unwrap_or(false);
            show(hwnd);
            if down {
                connect(hwnd);
            } else if with(hwnd, |s| s.multi) == Some(true) {
                // Bütün monitörlere yayılmış oturumun yeri tam ekran; pencerede ince bir şerit olurdu.
                full_screen(hwnd);
            }
            return true;
        }
        create(pc, key)
    }
}

/// Uygulama kapanırken: açık oturumlar kesilir, pencereler kaldırılır.
pub fn shutdown() {
    let all: Vec<HWND> = SESSIONS.with(|c| c.try_borrow().map(|v| v.iter().map(|s| s.hwnd).collect()).unwrap_or_default());
    for h in all {
        unsafe {
            if let Some(d) = with(h, |s| s.disp.clone()) {
                let d = Disp(d);
                // Durum okunamasa da kesmek denenir.
                if d.get_i32("Connected") != Some(0) {
                    d.call("Disconnect", &mut []);
                }
            }
            destroy(h);
        }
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
}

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

/// Hesabın görev çubuğu ikonunun (gizliyse herhangi bir RDP ikonunun) monitörü; yoksa imlecinki.
unsafe fn monitor_info(key: &str) -> Option<MONITORINFO> {
    let chosen = find(key).and_then(|h| with(h, |s| s.on)).flatten();
    if let Some(m) = chosen {
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(m, &mut info).as_bool() {
            return Some(info);
        }
    }
    let mon = match taskbar::rdp_icon_rect(Some(key)) {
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

unsafe fn create(pc: &Pc, key: String) -> bool {
    let Ok(module) = GetModuleHandleW(None) else { return false };
    let instance: HINSTANCE = module.into();
    if host().is_none() {
        return false;
    }
    register(instance);
    let title = pc.label();
    let wt = util::wide(&title);
    let Ok(hwnd) = CreateWindowExW(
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
    ) else {
        return false;
    };
    let Some((ax, disp)) = create_control(hwnd, instance) else {
        let _ = DestroyWindow(hwnd);
        return false;
    };
    let dark = BOOL::from(true);
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
    // Önce ikonun monitörüne: ölçek (DPI) ve oran oradan okunur.
    let aspect = match monitor_info(&key) {
        Some(info) => {
            let work = info.rcWork;
            let _ = SetWindowPos(hwnd, HWND::default(), work.left + 40, work.top + 40, 100, 100, SWP_NOZORDER | SWP_NOACTIVATE);
            let m = info.rcMonitor;
            width(&m) as f32 / height(&m).max(1) as f32
        }
        None => 16.0 / 9.0,
    };
    let scale = util::scale(hwnd);
    SESSIONS.with(|c| {
        c.borrow_mut().push(Session {
            key,
            title,
            pc: pc.clone(),
            hwnd,
            ax,
            disp,
            conn: Conn::Connecting,
            started: Instant::now(),
            ever: false,
            closing: None,
            aspect,
            sent: None,
            given: None,
            failed: 0,
            mini: false,
            login: None,
            why: String::new(),
            gave: false,
            multi: false,
            again: None,
            full_target: 0,
            paste: None,
            drag: rdpdrag::Drag::default(),
            on: None,
            want_full: false,
            scale,
            fonts: Fonts::new(scale),
            hover: None,
            pressed: None,
            tracking: false,
        })
    });
    if let Some(Err(e)) = with(hwnd, |s| s.disp.clone()).map(|d| listen(&d, hwnd)) {
        util::log(&format!("Uzak Masaüstü: denetimin olayları dinlenemedi ({:#010x}).", e.code().0));
    }
    frame::attach(hwnd, frame::Hooks { allowed: corner_allowed, other: is_full_window, full: corner_full, screen: |_| None, only: |_| None, act: corner_act });
    dragout::register_target(hwnd, SINK);
    SetTimer(hwnd, TIMER_DRAG, rdpdrag::EVERY_MS, None);
    show(hwnd);
    connect(hwnd);
    rdp::sessions_changed();
    true
}

/// Mac penceresi gibi: ikonun monitöründe alt ortada, hesabın boyut ayarıyla (yoksa Mac'inkiyle); %100'de köşesiz.
unsafe fn place(hwnd: HWND) {
    let Some(key) = with(hwnd, |s| s.key.clone()) else { return };
    let Some(info) = monitor_info(&key) else { return };
    let work = info.rcWork;
    // Gizliyken önce ikonun monitörüne (ölçek oradan okunur); boyut değişmez: küçültülüp büyütülseydi uzak masaüstü
    // her gösterilişte yeniden boyutlanır ve ekran yenilenirdi.
    if !IsWindowVisible(hwnd).as_bool() {
        let _ = SetWindowPos(hwnd, HWND::default(), work.left + 40, work.top + 40, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    let scale = util::scale(hwnd);
    let Some((aspect, mini)) = with(hwnd, |s| {
        if (s.scale - scale).abs() > 0.01 {
            s.fonts.delete();
            s.fonts = Fonts::new(scale);
            s.scale = scale;
        }
        (shape(s), s.mini)
    }) else {
        return;
    };
    if mini {
        let (x, y, w, h) = macview::mini_corner(&work, aspect, scale);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        macview::square_when_full(hwnd, 0);
        return;
    }
    let pct = account::size(&account::rdp_id(&key));
    let (x, y, w, h) = macview::bottom_center(&work, pct, aspect, scale);
    let _ = SetWindowPos(hwnd, HWND_TOP, x, y, w, h, util::place_flags(hwnd));
    macview::square_when_full(hwnd, pct);
}

unsafe fn set_mini(hwnd: HWND, on: bool) {
    if with(hwnd, |s| std::mem::replace(&mut s.mini, on)) == Some(!on) {
        let level = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(hwnd, level, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Olağan pencere olarak gösterir ve öne alır.
unsafe fn show(hwnd: HWND) {
    set_mini(hwnd, false);
    if !IsWindowVisible(hwnd).as_bool() {
        // Gizliyken yeniden gösteriliyor: kullanıcının kapattığı aynalar da geri gelir.
        mirror::reopen(hwnd);
    }
    place(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOW);
    util::bring_front(hwnd);
    keyswitch::refresh();
    focus(hwnd);
    capture(hwnd);
    taskbar::refresh();
}

unsafe fn hide(hwnd: HWND) {
    frame::dismiss(hwnd);
    mirror::clear(hwnd);
    pchost::before_hide(hwnd);
    let _ = ShowWindow(hwnd, SW_HIDE);
    set_mini(hwnd, false);
    with(hwnd, |s| s.want_full = false);
    taskbar::refresh();
}

/// Klavye denetime: pencere öndeyken ve bağlantı sürerken.
unsafe fn focus(hwnd: HWND) {
    let Some((ax, conn)) = with(hwnd, |s| (s.ax, s.conn)) else { return };
    if conn != Conn::Down && GetForegroundWindow() == hwnd && !keyswitch::blocked(hwnd) {
        let _ = SetFocus(ax);
    }
}

/// Uzak masaüstünün boyutu: hesapta seçilen çözünürlük, yoksa pencerenin içi; mini pencerede olağan pencereninki (uzaktaki pencereler
/// küçücük bir masaüstüne sıkışmasın).
unsafe fn session_area(hwnd: HWND) -> (i32, i32) {
    let Some((key, mini, aspect, scale)) = with(hwnd, |s| (s.key.clone(), s.mini, s.aspect, s.scale)) else { return (800, 600) };
    if let Some(size) = rdpopts::load(&key).size {
        return size;
    }
    if mini {
        if let Some(info) = monitor_info(&key) {
            let (_, _, w, h) = macview::bottom_center(&info.rcWork, account::size(&account::rdp_id(&key)), aspect, scale);
            return (w, h);
        }
    }
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    (width(&rc), height(&rc))
}

/// Bağlantı ayarlarını yazar ve bağlanır. Her denemede yeniden: parola her seferinde Kimlik Bilgisi
/// Yöneticisi'nden okunur, denetime verildikten sonra Ayna'nın kopyaları sıfırlanır.
unsafe fn connect(hwnd: HWND) {
    // Her çıkışta temiz: yoksa `poll` yeniden ve yeniden bağlanmayı denerdi.
    with(hwnd, |s| s.again = None);
    let Some((key, saved)) = with(hwnd, |s| (s.key.clone(), s.pc.clone())).map(|(k, pc)| (k, if pc.user.is_empty() { None } else { rdp::read_password(&pc.addr, &pc.user) })) else {
        return;
    };
    if saved.is_some() && refused(&key) {
        // Reddedilmiş parola yeniden gönderilmez: önce doğrusu yazılır.
        with(hwnd, |s| {
            s.conn = Conn::Down;
            s.login = Some(Login::Wrong);
        });
        hub::invalidate(hwnd);
        rdp::ask_password(&key);
        return;
    }
    let Some((disp, ax, pc, title)) = with(hwnd, |s| {
        s.conn = Conn::Connecting;
        s.started = Instant::now();
        s.ever = false;
        s.sent = None;
        s.failed = 0;
        s.login = None;
        s.why.clear();
        (s.disp.clone(), s.ax, s.pc.clone(), s.title.clone())
    }) else {
        return;
    };
    let d = Disp(disp);
    let multi = extends(&key);
    let multi = put_flag(&d.0, PUT_USE_MULTIMON, multi) && multi;
    if with(hwnd, |s| std::mem::replace(&mut s.multi, multi) != multi) == Some(true) && IsWindowVisible(hwnd).as_bool() {
        // Pencerenin oranı değişti.
        place(hwnd);
    }
    let (w, h) = session_area(hwnd);
    let (dw, dh) = desktop_size(w, h);
    let _ = ShowWindow(ax, SW_SHOW);
    hub::invalidate(hwnd);

    let (host, port) = rdp::split_addr(&pc.addr).unwrap_or((pc.addr.clone(), 3389));
    d.set("Server", host.as_str());
    if !pc.user.is_empty() {
        d.set("UserName", pc.user.as_str());
    }
    d.set("DesktopWidth", dw);
    d.set("DesktopHeight", dh);
    let options = rdpopts::load(&pc.key());
    // Oturum bu ölçekle açılır (açık oturuma yeniden bağlanırken de): uygulamalar baştan doğru boyutta çizilir.
    let scale = options.scale.map_or_else(|| with(hwnd, |s| s.scale).unwrap_or(1.0), |p| p as f32 / 100.0);
    let (desktop, device) = scale_factors(scale);
    let given = put_property(&d.0, "DesktopScaleFactor", &VARIANT::from(desktop as u32)) && put_property(&d.0, "DeviceScaleFactor", &VARIANT::from(device as u32));
    with(hwnd, |s| s.given = given.then_some(desktop));
    util::log(&format!("Uzak Masaüstü: {dw}×{dh} piksel, ölçek %{desktop} (aygıt %{device}){}", if given { "" } else { "; ölçek bağlanırken verilemedi" }));
    d.set("ColorDepth", options.depth);
    // Denetimin kendi tam ekranında başlık ve bağlanırken gösterdiği metin.
    d.set("FullScreenTitle", title.as_str());
    d.set("ConnectingText", t("Bağlanıyor…", "Connecting…"));
    if let Some(adv) = d.get_disp("AdvancedSettings2") {
        adv.set("RDPPort", i32::from(port));
        // Pencere boyutu değişince görüntü ölçeklenir (uzak çözünürlük ayrıca güncellenir).
        adv.set("SmartSizing", true);
        adv.set("EnableCredSspSupport", true);
        // 2: sunucu kimliği doğrulanamazsa denetim sorar (ev bilgisayarlarının kendi imzalı sertifikası).
        adv.set("AuthenticationLevel", 2i32);
        adv.set("RedirectClipboard", options.clipboard);
        adv.set("EnableAutoReconnect", true);
        apply_options(&d, &adv, &options);
        if with(hwnd, |s| std::mem::replace(&mut s.gave, saved.is_some())) == Some(true) && saved.is_none() {
            adv.set("ClearTextPassword", "");
        }
        if let Some(secret) = &saved {
            if let Err(e) = adv.put_secret("ClearTextPassword", secret) {
                util::log(&format!("Uzak Masaüstü: kayıtlı parola denetime verilemedi ({:#010x}).", e.code().0));
            }
        }
        // Kayıtlı parola varsa Windows'un parola penceresi çıkmaz: yazılan oraya değil Ayna'ya kaydedilmeliydi ve
        // eski parola her bağlantıda yeniden denenirdi. Yanlışsa Ayna sorar (`signed_out`).
        put_flag(&d.0, PUT_ALLOW_PROMPTING, saved.is_none());
    } else {
        util::log("Uzak Masaüstü: AdvancedSettings2 alınamadı.");
    }
    drop(saved);
    // Denetim bütün monitörlere yalnız tam ekranda yayılır; bağlanmadan önce istenir. Öbür durumda önceki bağlantıdan
    // kalan istek geri alınır.
    d.set("FullScreen", multi);
    if !d.call("Connect", &mut []) {
        util::log("Uzak Masaüstü: Connect çağrısı başarısız.");
        went_down(hwnd);
    }
    SetTimer(hwnd, TIMER_STATUS, STATUS_MS, None);
    focus(hwnd);
}

/// Bağlanırken verilen ses, mikrofon ve bağlantı hızı. Her bağlantıda hepsi yazılır: önceki seçimden iz kalmasın.
unsafe fn apply_options(d: &Disp, adv: &Disp, o: &Options) {
    let mode = match o.sound {
        Sound::Here => 0i32,
        Sound::There => 1,
        Sound::Off => 2,
    };
    if let Some(s) = d.get_disp("SecuredSettings2") {
        s.set("AudioRedirectionMode", mode);
    }
    // 0x80 yazı yumuşatma, 0x100 masaüstü efektleri; 0x1 duvar kâğıdı, 0x2 pencere içeriğiyle sürükleme, 0x4 menü
    // canlandırmaları, 0x8 temalar kapalı.
    let (flags, kind, detect) = match o.link {
        Link::Auto => (0i32, 0i32, true),
        Link::Fast => (0x180, 6, false),
        Link::Slow => (0x0F, 2, false),
    };
    adv.set("PerformanceFlags", flags);
    // Yeni ayar kümeleri eski Windows'ta yok: o zaman yalnız atlanır.
    if let Some(a) = d.get_disp("AdvancedSettings9") {
        a.set("BandwidthDetection", detect);
        if kind != 0 {
            a.set("NetworkConnectionType", kind);
        }
        a.set("AudioCaptureRedirectionMode", o.mic);
    }
}

/// Oturum kapandı: denetim gizlenir, yerine neden ve düğmeler gelir.
unsafe fn went_down(hwnd: HWND) {
    leave_full(hwnd);
    mirror::clear(hwnd);
    let Some(ax) = with(hwnd, |s| {
        s.conn = Conn::Down;
        s.want_full = false;
        s.ax
    }) else {
        return;
    };
    apply_sound();
    if GetFocus() == ax || IsChild(ax, GetFocus()).as_bool() {
        let _ = SetFocus(hwnd);
    }
    let _ = ShowWindow(ax, SW_HIDE);
    hub::invalidate(hwnd);
}

/// Denetim bağlantının kapandığını söyledi (OnDisconnected). Yanlış parolada Ayna doğrusunu sorar.
unsafe fn signed_out(hwnd: HWND, reason: i32) {
    let Some((disp, key, pc, closing)) = with(hwnd, |s| (s.disp.clone(), s.key.clone(), s.pc.clone(), s.closing.is_some())) else { return };
    if closing || with(hwnd, |s| s.again.is_some()) == Some(true) {
        return;
    }
    let d = Disp(disp);
    let extended = d.get_i32("ExtendedDisconnectReason").unwrap_or(0);
    util::log(&format!("Uzak Masaüstü bağlantısı kapandı (neden {reason}, ek {extended})."));
    let login = login_problem(reason);
    let why = d.error_text(reason, extended).unwrap_or_default();
    with(hwnd, |s| {
        s.login = login;
        s.why = why;
    });
    went_down(hwnd);
    if login == Some(Login::Wrong) && rdp::has_password(&pc.addr, &pc.user) {
        account::set(Setting::Refused, &account::rdp_id(&key), "1");
        if IsWindowVisible(hwnd).as_bool() {
            rdp::ask_password(&key);
        }
    }
}

/// "Çoğalt" kipinde öbür monitörlerdeki aynalar; değilse ya da ekran görünmüyorsa kapalı.
unsafe fn copies(hwnd: HWND, connected: bool) {
    let source = with(hwnd, |s| (connected && s.conn == Conn::Connected && !s.mini && !s.multi).then(|| (s.key.clone(), shape(s)))).flatten();
    let source = source.filter(|(key, _)| IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() && rdpopts::load(key).screens == Screens::Same);
    let Some((key, aspect)) = source else {
        mirror::clear(hwnd);
        return;
    };
    mirror::sync(&mirror::Source { frame: hwnd, surface: surface(hwnd), aspect, size: account::size(&account::rdp_id(&key)), bring });
}

/// Aynaya tıklandı: ekranın kendisi o monitöre gelir (tam ekrandaysa orada da tam ekran).
fn bring(hwnd: HWND, monitor: HMONITOR) {
    unsafe {
        let full = leave_full(hwnd);
        mirror::clear(hwnd);
        with(hwnd, |s| s.on = Some(monitor));
        show(hwnd);
        if full {
            full_screen(hwnd);
        }
        copies(hwnd, true);
    }
}

/// 500 ms'de bir: `Connected` (0 kopuk, 1 bağlı, 2 bağlanıyor).
unsafe fn poll(hwnd: HWND) {
    let Some((disp, ax, conn, started, closing)) = with(hwnd, |s| (s.disp.clone(), s.ax, s.conn, s.started, s.closing)) else {
        let _ = KillTimer(hwnd, TIMER_STATUS);
        return;
    };
    let d = Disp(disp);
    // Okunamadıysa (Invoke hatası) bu tur atlanır: "kopuk" sayılmaz.
    let state = d.get_i32("Connected");
    if let Some(at) = closing {
        if state == Some(0) || at.elapsed() > CLOSE_WAIT {
            destroy(hwnd);
        }
        return;
    }
    if let Some(at) = with(hwnd, |s| s.again).flatten() {
        if state == Some(0) || at.elapsed() > CLOSE_WAIT {
            connect(hwnd);
        }
        return;
    }
    let Some(state) = state else { return };
    copies(hwnd, state == 1);
    if state == 1 {
        accept_drops(hwnd);
        hook_cursor(hwnd);
    }
    match state {
        1 if conn != Conn::Connected => {
            with(hwnd, |s| {
                s.conn = Conn::Connected;
                s.ever = true;
            });
            let _ = ShowWindow(ax, SW_SHOW);
            // Bu bilgisayarın ölçeği (DPI) uzak oturuma da verilir; yazılar küçük kalmasın.
            resize_session(hwnd);
            keyswitch::refresh();
            focus(hwnd);
            hub::invalidate(hwnd);
            apply_sound();
            capture(hwnd);
            if with(hwnd, |s| std::mem::take(&mut s.want_full)) == Some(true) && IsWindowVisible(hwnd).as_bool() {
                full_screen(hwnd);
            }
        }
        2 if conn == Conn::Connected => {
            // Denetim kendiliğinden yeniden bağlanıyor (kısa ağ kopması).
            with(hwnd, |s| {
                s.conn = Conn::Connecting;
                s.sent = None;
                s.failed = 0;
            });
        }
        0 if conn != Conn::Down && started.elapsed() > GRACE => {
            let reason = d.get_i32("ExtendedDisconnectReason").unwrap_or(0);
            util::log(&format!("Uzak Masaüstü oturumu kapandı (ek neden {reason})."));
            went_down(hwnd);
        }
        1 if wincap::active(hwnd) => capture(hwnd),
        _ => {}
    }
}

/// Pencere boyutu değişti: uzak masaüstünün çözünürlüğü ve ölçeği de değişir (Windows 8.1 ve sonrası;
/// desteklemeyen oturumda SmartSizing ölçekler).
unsafe fn resize_session(hwnd: HWND) {
    let Some((disp, conn, scale, sent, options, multi)) = with(hwnd, |s| (s.disp.clone(), s.conn, s.scale, s.sent, rdpopts::load(&s.key), s.multi)) else { return };
    if conn != Conn::Connected || multi {
        return;
    }
    let (w, h) = session_area(hwnd);
    let (w, h) = (w.clamp(200, 8192) & !1, h.clamp(200, 8192) & !1);
    let scale = options.scale.map_or(scale, |p| p as f32 / 100.0);
    let (desktop, device) = scale_factors(scale);
    if sent == Some((w, h, desktop, device)) {
        return;
    }
    // UpdateSessionDisplaySettings(genişlik, yükseklik, fiziksel genişlik, fiziksel yükseklik, yön, masaüstü
    // ölçeği, aygıt ölçeği): ters sırada.
    let mut args = [
        VARIANT::from(device),
        VARIANT::from(desktop),
        VARIANT::from(0i32),
        VARIANT::from(millimeters(h, scale)),
        VARIANT::from(millimeters(w, scale)),
        VARIANT::from(h),
        VARIANT::from(w),
    ];
    if Disp(disp).call("UpdateSessionDisplaySettings", &mut args) {
        with(hwnd, |s| {
            s.sent = Some((w, h, desktop, device));
            s.given = Some(desktop);
            s.failed = 0;
            if options.size.is_none() {
                s.aspect = steady_aspect(s.aspect, w, h);
            }
        });
    } else if let Some(n) = with(hwnd, |s| {
        s.failed += 1;
        s.failed
    }) {
        // Oturum daha açılıyor ya da uzak ekran kilitli olabilir. Eski sunucu hiç kabul etmezse SmartSizing ölçekler.
        SetTimer(hwnd, TIMER_RESIZE, RETRY_MS << (n - 1).min(4), None);
    }
}

/// "Bağlantıyı kes": pencere hemen gizlenir, oturum kapanınca (ya da en geç 5 sn sonra) kaldırılır.
unsafe fn close(hwnd: HWND) {
    // Denetimin tam ekranı ayrı bir pencere: oturum kapanana dek ekranda asılı kalmasın.
    leave_full(hwnd);
    let Some(disp) = with(hwnd, |s| {
        s.closing = Some(Instant::now());
        s.disp.clone()
    }) else {
        return;
    };
    hide(hwnd);
    rdp::sessions_changed();
    let d = Disp(disp);
    // Durum okunamasa da kesmek denenir; kesme isteği gittiyse kapanış zamanlayıcıyla beklenir.
    if d.get_i32("Connected") != Some(0) && d.call("Disconnect", &mut []) {
        SetTimer(hwnd, TIMER_STATUS, STATUS_MS, None);
    } else {
        destroy(hwnd);
    }
}

const MUTED_SETTING: PCWSTR = w!("RdpSessiz");

/// Uzak Masaüstü sesi bu bilgisayarda kapalı mı (bütün hesaplar: denetimler sesi ortak çalar).
pub fn muted() -> bool {
    util::read_setting(MUTED_SETTING) == Some(1)
}

pub fn set_muted(on: bool) {
    util::write_setting(MUTED_SETTING, u32::from(on));
    apply_sound();
}

fn apply_sound() {
    // Liste o an ödünçteyse eski durum sürer ("bağlı değil" sanılmasın).
    let Some(connected) = SESSIONS.with(|c| c.try_borrow().ok().map(|v| v.iter().any(|s| s.conn != Conn::Down))) else { return };
    audio::remote(connected, muted());
}

/// Oturum listeden çıkar; önce kendi başvurumuz bırakılır, denetimi pencereyle birlikte ATL bırakır.
unsafe fn destroy(hwnd: HWND) {
    let Some(mut s) = SESSIONS.with(|c| {
        let mut v = c.try_borrow_mut().ok()?;
        let i = v.iter().position(|s| s.hwnd == hwnd)?;
        Some(v.remove(i))
    }) else {
        return;
    };
    wincap::stop(hwnd);
    unhook_cursor(hwnd);
    mirror::clear(hwnd);
    mirror::reopen(hwnd);
    let _ = RevokeDragDrop(hwnd);
    for id in [TIMER_STATUS, TIMER_RESIZE, TIMER_PASTE, TIMER_DRAG] {
        let _ = KillTimer(hwnd, id);
    }
    rdpdrag::reset(&mut s.drag);
    s.fonts.delete();
    drop(s);
    let _ = DestroyWindow(hwnd);
    apply_sound();
    rdp::sessions_changed();
    taskbar::refresh();
}

unsafe fn full_screen(hwnd: HWND) {
    // Yalnız bağlıyken: bağlanırken ya da kopukken denetimin tam ekranı boş bir siyah ekran olurdu.
    let Some(disp) = with(hwnd, |s| (s.conn == Conn::Connected).then(|| s.disp.clone())).flatten() else { return };
    // Denetimin kendi tam ekranı: kendi bağlantı çubuğuyla geri dönülür; Windows tuşu kısayolları uzağa gider.
    if !Disp(disp).set("FullScreen", true) {
        util::log("Uzak Masaüstü: tam ekrana geçilemedi.");
    }
}

// ---------------------------------------------------------------------------------------------
// Çerçeve penceresi.

fn overlay_buttons(w: f32, h: f32, s: f32) -> [(Btn, [f32; 4]); 2] {
    let (bw, y0) = (150.0 * s, h / 2.0 + 34.0 * s);
    let mid = w / 2.0;
    [
        (Btn::Reconnect, [mid - 6.0 * s - bw, y0, mid - 6.0 * s, y0 + 38.0 * s]),
        (Btn::Close, [mid + 6.0 * s, y0, mid + 6.0 * s + bw, y0 + 38.0 * s]),
    ]
}

fn client(hwnd: HWND) -> (f32, f32) {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    (width(&rc) as f32, height(&rc) as f32)
}

impl Session {
    fn overlay_hit(&self, x: i32, y: i32) -> Option<Btn> {
        if self.conn != Conn::Down {
            return None;
        }
        let (w, h) = client(self.hwnd);
        overlay_buttons(w, h, self.scale).into_iter().find(|(_, b)| hit(b, x, y)).map(|(k, _)| k)
    }

    /// Kopukken: hesap adı, durum, ipucu ve düğmeler. Bağlıyken denetim iç alanı kaplar; arkası siyah.
    unsafe fn paint(&self) {
        let (wf, hf) = client(self.hwnd);
        if wf <= 0.0 || hf <= 0.0 {
            return;
        }
        let p = palette(false);
        let s = self.scale;
        let mut c = Canvas::new(wf as usize, hf as usize);
        if self.conn != Conn::Down {
            c.fill_background([0.0, 0.0, 0.0], 1.0);
            hub::blit(self.hwnd, wf as i32, hf as i32, &c, |_| {});
            return;
        }
        c.fill_background(p.bg, 1.0);
        let buttons = overlay_buttons(wf, hf, s);
        for (k, b) in buttons {
            let alpha = if self.pressed == Some(k) { 0.75 } else if self.hover == Some(k) { 0.88 } else { 1.0 };
            card_bg_alpha(&mut c, b, if k == Btn::Reconnect { p.accent } else { p.field }, 8.0 * s, alpha);
        }
        let f = &self.fonts;
        let (x0, x1, cy) = (24.0 * s, wf - 24.0 * s, hf / 2.0);
        hub::blit(self.hwnd, wf as i32, hf as i32, &c, |mem| {
            text(mem, f.title, p.text, &self.title, [x0, cy - 76.0 * s, x1, cy - 46.0 * s], DT_CENTER | DT_END_ELLIPSIS);
            let msg = match self.login {
                Some(Login::Wrong) => t("Kullanıcı adı ya da parola kabul edilmedi.", "The user name or password was not accepted."),
                Some(Login::Locked) => t("Hesap kilitli.", "The account is locked."),
                Some(Login::Disabled) => t("Bu hesapla oturum açılamıyor.", "This account can't sign in."),
                Some(Login::Expired) => t("Parolanın süresi dolmuş.", "The password has expired."),
                Some(Login::Other) => t("Kimlik doğrulanamadı.", "Could not verify the sign-in."),
                None if self.ever => t("Bağlantı kesildi.", "Disconnected."),
                None => t("Bağlanılamadı.", "Could not connect."),
            };
            text(mem, f.body, p.text, msg, [x0, cy - 44.0 * s, x1, cy - 20.0 * s], DT_CENTER);
            let hint = match self.login {
                Some(Login::Wrong) => t("Parolayı bir kez doğru yazın; Ayna onu kaydeder, eskisini yeniden denemez.", "Type the right password once; Ayna saves it and stops trying the old one."),
                Some(Login::Locked) => t("Çok sayıda yanlış deneme olmuş. Bir süre bekleyin ya da yöneticinize başvurun.", "Too many wrong attempts. Wait a while or ask your administrator."),
                Some(Login::Disabled) => t("Hesap kapalı ya da bu bilgisayara izni yok. Yöneticinize başvurun.", "The account is disabled or not allowed on this computer. Ask your administrator."),
                Some(Login::Expired) => t("Ayarlar'da hesabın menüsünden \"Windows'un penceresinde bağlan\"ı seçip yeni parola belirleyin.", "In Settings, choose \"Connect in Windows' own window\" from the account's menu and set a new password."),
                Some(Login::Other) => t("Sunucu ek bir doğrulama istiyor olabilir. Ayarlar'da hesabın menüsünden \"Windows'un penceresinde bağlan\"ı deneyin.", "The server may want an extra check. In Settings, try \"Connect in Windows' own window\" from the account's menu."),
                None if self.ever => "",
                None if !self.why.is_empty() => self.why.as_str(),
                None => t(
                    "Bilgisayar açık ve Uzak Masaüstü etkin mi; kullanıcı adı ve parola doğru mu?",
                    "Is the computer on with Remote Desktop enabled, and are the user name and password correct?",
                ),
            };
            if !hint.is_empty() {
                let old = SelectObject(mem, f.small);
                SetTextColor(mem, hub::colorref(p.secondary));
                let mut r = hub::to_rect(&[(wf / 2.0 - 220.0 * s).max(x0), cy - 16.0 * s, (wf / 2.0 + 220.0 * s).min(x1), cy + 28.0 * s]);
                let mut wide: Vec<u16> = hint.encode_utf16().collect();
                DrawTextW(mem, &mut wide, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
                SelectObject(mem, old);
            }
            let again = if self.login == Some(Login::Wrong) { t("Parolayı yaz", "Enter password") } else { t("Yeniden bağlan", "Reconnect") };
            text(mem, f.body, p.on_accent, again, buttons[0].1, DT_CENTER);
            text(mem, f.body, p.text, t("Kapat", "Close"), buttons[1].1, DT_CENTER);
        });
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            with(hwnd, |s| s.paint());
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_APP_SIGNED_OUT => {
            signed_out(hwnd, wp.0 as i32);
            LRESULT(0)
        }
        rdpdrag::WM_APP_DRAG_FAILED => {
            rdpdrag::failed(hwnd, lp.0 == 1);
            LRESULT(0)
        }
        wincap::WM_APP_CAPTURED => {
            wincap::tell(hwnd);
            LRESULT(0)
        }
        WM_SIZE => {
            let (w, h) = ((lp.0 & 0xFFFF) as i32, ((lp.0 >> 16) & 0xFFFF) as i32);
            if let Some((ax, conn)) = with(hwnd, |s| (s.ax, s.conn)) {
                let _ = SetWindowPos(ax, HWND::default(), 0, 0, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                if conn == Conn::Connected {
                    SetTimer(hwnd, TIMER_RESIZE, RESIZE_MS, None);
                }
            }
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                TIMER_STATUS => poll(hwnd),
                TIMER_RESIZE => {
                    let _ = KillTimer(hwnd, TIMER_RESIZE);
                    resize_session(hwnd);
                }
                TIMER_PASTE => paste_step(hwnd),
                TIMER_DRAG => drag_step(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            if wp.0 & 0xFFFF != 0 {
                focus(hwnd);
            }
            r
        }
        WM_SETFOCUS => {
            // Geçiş tuşu bekleniyorsa odak çerçevede kalır: yazılanlar uzağa gitmez.
            if keyswitch::blocked(hwnd) {
                return LRESULT(0);
            }
            if let Some((ax, Conn::Connecting | Conn::Connected)) = with(hwnd, |s| (s.ax, s.conn)) {
                let _ = SetFocus(ax);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = point(lp);
            let changed = with(hwnd, |s| {
                if !s.tracking {
                    s.tracking = true;
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                let h = s.overlay_hit(x, y);
                std::mem::replace(&mut s.hover, h) != h
            });
            if changed == Some(true) {
                hub::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(hwnd, |s| {
                s.tracking = false;
                s.hover = None;
            });
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point(lp);
            with(hwnd, |s| s.pressed = s.overlay_hit(x, y));
            SetCapture(hwnd);
            hub::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            let pressed = with(hwnd, |s| s.pressed.take()).flatten();
            let _ = ReleaseCapture();
            let now = with(hwnd, |s| s.overlay_hit(x, y)).flatten();
            hub::invalidate(hwnd);
            if let Some(b) = pressed.filter(|_| pressed == now) {
                act(hwnd, b);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with(hwnd, |s| s.pressed = None);
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            if IsWindowVisible(hwnd).as_bool() {
                place(hwnd);
            }
            LRESULT(0)
        }
        // Alt+F4 ya da görev değiştiricide kapatma: oturum sürer, pencere gizlenir (panelden geri gelir).
        WM_CLOSE => {
            hide(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Düğme işleri: durum ödünç alınmadan (denetim iletiler ve iletişim kutuları doğurabilir).
unsafe fn act(hwnd: HWND, b: Btn) {
    match b {
        // Reddedilmiş parola varsa `connect` onu sordurur; yenisi yazıldıysa bağlanır.
        Btn::Reconnect => connect(hwnd),
        Btn::Close => close(hwnd),
    }
}

// ---------------------------------------------------------------------------------------------
// Köşe düğmeleri (`frame`).

/// Denetim kendi tam ekranında mı (tam ekrandayken yeniden bağlanıyor da olabilir).
unsafe fn control_full(hwnd: HWND) -> bool {
    let disp = with(hwnd, |s| s.disp.clone());
    disp.is_some_and(|d| matches!(Disp(d).get_i32("FullScreen"), Some(v) if v != 0))
}

fn corner_allowed(hwnd: HWND) -> bool {
    with(hwnd, |s| s.closing.is_none()).unwrap_or(false)
}

fn corner_full(hwnd: HWND) -> Option<bool> {
    // Yalnız bağlıyken tam ekran olur.
    with(hwnd, |s| s.conn == Conn::Connected).filter(|c| *c)?;
    Some(unsafe { control_full(hwnd) })
}

/// Denetim tam ekranda ayrı bir üst pencere açar: aynı süreçten ve bir monitörü kaplıyorsa odur.
unsafe fn is_full_window(hwnd: HWND, root: HWND) -> bool {
    let mut pid = 0u32;
    GetWindowThreadProcessId(root, Some(&mut pid));
    if pid != std::process::id() {
        return false;
    }
    // Tam ekran, oturum penceresinin monitörünü kaplar (yayılmışsa öbürlerini de): öbür monitördeki başka bir oturumun
    // tam ekranı karışmaz.
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut r = RECT::default();
    let _ = GetWindowRect(root, &mut r);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return false;
    }
    let m = info.rcMonitor;
    let covers = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
    // Ayna'nın öbür ekranlarından birinin tam ekranı değil: o pencerenin kendi köşesi var.
    covers && !frame::is_frame(root) && control_full(hwnd)
}

/// Denetimin tam ekranından çıkar; tam ekranda değilse `false`.
unsafe fn leave_full(hwnd: HWND) -> bool {
    if !control_full(hwnd) {
        return false;
    }
    if let Some(disp) = with(hwnd, |s| s.disp.clone()) {
        Disp(disp).set("FullScreen", false);
    }
    true
}

unsafe fn corner_act(hwnd: HWND, b: frame::Btn) {
    // Tam ekran ayrı bir penceredir: bırakılmazsa gizle ve kapat onu ekranda bırakırdı.
    let full = leave_full(hwnd);
    match b {
        frame::Btn::Screen | frame::Btn::Only => {}
        frame::Btn::Hide => hide(hwnd),
        frame::Btn::Full if full => {}
        frame::Btn::Full => {
            show(hwnd);
            full_screen(hwnd);
        }
        frame::Btn::Close => close(hwnd),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uzak imleç görüntüyle aynı oranda küçülür, ucu (tıklama noktası) da; Windows'un kendi imleci küçülmez.
    #[test]
    fn remote_cursor_follows_the_picture() {
        unsafe {
            let size = 64;
            let mask = CreateBitmap(size, size, 1, 1, None);
            let screen = GetDC(HWND::default());
            let color = CreateCompatibleBitmap(screen, size, size);
            ReleaseDC(HWND::default(), screen);
            let info = ICONINFO { fIcon: FALSE, xHotspot: 32, yHotspot: 10, hbmMask: mask, hbmColor: color };
            let big = HCURSOR(CreateIconIndirect(&info).unwrap().0);
            let _ = DeleteObject(mask);
            let _ = DeleteObject(color);
            let small = resized_cursor(big, 0.5).expect("küçültülmedi");
            assert_eq!(cursor_size(small), Some((32, 32)));
            let mut back = ICONINFO::default();
            GetIconInfo(HICON(small.0), &mut back).unwrap();
            assert_eq!((back.xHotspot, back.yHotspot), (16, 5));
            for b in [back.hbmColor, back.hbmMask] {
                let _ = DeleteObject(b);
            }
            // Aynı istek aynı kopyayı verir; kopya yeniden küçültülmez.
            assert_eq!(resized_cursor(big, 0.5), Some(small));
            assert_eq!(resized_cursor(small, 0.5), None);
            assert_eq!(resized_cursor(big, 1.03), None);
            assert_eq!(resized_cursor(LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap(), 0.5), None);
            let _ = DestroyCursor(big);
        }
        assert_eq!(cursor_ratio(1.0, Some(200)), 0.5);
        assert_eq!(cursor_ratio(2.0, Some(100)), 2.0);
        assert_eq!(cursor_ratio(1.0, None), 1.0);
        assert_eq!(cursor_ratio(1.0, Some(0)), 1.0);
    }

    #[test]
    fn desktop_size_is_a_multiple_of_four_with_a_floor() {
        assert_eq!(desktop_size(1923, 1081), (1920, 1080));
        assert_eq!(desktop_size(300, 200), (640, 480));
        assert_eq!(desktop_size(20000, 9000), (8192, 8192));
        let (w, h) = desktop_size(1366, 767);
        assert!(w % 4 == 0 && h % 4 == 0);
    }

    /// Gizlenip yeniden gösterilen pencere aynı boyutta açılır: uzak masaüstüne yeni boyut gitmez.
    #[test]
    fn showing_again_keeps_the_size() {
        for (right, bottom) in [(1920, 1032), (1366, 720), (2560, 1392), (3840, 2112)] {
            let work = RECT { left: 0, top: 0, right, bottom };
            for pct in [40u32, 63, 80, 99, 100] {
                let mut aspect = 16.0 / 9.0;
                let first = macview::bottom_center(&work, pct, aspect, 1.25);
                for _ in 0..5 {
                    let (_, _, w, h) = macview::bottom_center(&work, pct, aspect, 1.25);
                    aspect = steady_aspect(aspect, w & !1, h & !1);
                    assert_eq!(macview::bottom_center(&work, pct, aspect, 1.25), first, "%{pct} {right}x{bottom}");
                }
            }
        }
        // Gerçekten değişen oran alınır.
        assert!((steady_aspect(16.0 / 9.0, 1280, 1024) - 1.25).abs() < 0.001);
    }

    #[test]
    fn sign_in_failures_are_told_apart() {
        assert_eq!(login_problem(2055), Some(Login::Wrong));
        assert_eq!(login_problem(3335), Some(Login::Locked));
        assert_eq!(login_problem(3847), Some(Login::Expired));
        // Tanınmayan güvenlik hatası (ör. akıllı kart): Windows'un penceresi önerilir.
        assert_eq!(login_problem(7175), Some(Login::Other));
        // Ağ hataları ve kullanıcının kesmesi parola sorunu değildir.
        for other in [0, 1, 2, 3, 260, 264, 516, 2308] {
            assert_eq!(login_problem(other), None, "{other}");
        }
    }

    /// Elle: kapalı bir yerel kapıya bağlanıp denetimin kapanma olayını bekler (kimlik bilgisi verilmez, ağa çıkılmaz).
    /// `cargo test --release --locked control_reports_the_end -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn control_reports_the_end() {
        use windows::Win32::System::Ole::OleInitialize;
        unsafe {
            OleInitialize(None).expect("OleInitialize");
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            let parent =
                CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 800, 600, HWND::default(), HMENU::default(), instance, None)
                    .unwrap();
            let (_ax, disp) = create_control(parent, instance).expect("MsTscAx");
            listen(&disp, parent).expect("olaylar");
            let d = Disp(disp);
            d.set("Server", "127.0.0.1");
            let adv = d.get_disp("AdvancedSettings2").unwrap();
            adv.set("RDPPort", 1i32);
            assert!(put_flag(&d.0, PUT_ALLOW_PROMPTING, false));
            assert!(d.call("Connect", &mut []));
            let start = Instant::now();
            let mut reason = None;
            let mut looked = false;
            while reason.is_none() && start.elapsed() < Duration::from_secs(30) {
                // Bağlanırken denetimin pencereleri: imleci koyan pencerenin iş parçacığına kanca takılabiliyor mu.
                if !looked && start.elapsed() > Duration::from_millis(300) {
                    looked = true;
                    unsafe extern "system" fn each(child: HWND, found: LPARAM) -> BOOL {
                        let mut name = [0u16; 64];
                        let n = GetClassNameW(child, &mut name) as usize;
                        let name = String::from_utf16_lossy(&name[..n]);
                        let thread = GetWindowThreadProcessId(child, None);
                        println!("pencere {name}: iş parçacığı {thread} (bu {})", GetCurrentThreadId());
                        if name == "IHWindowClass" {
                            let hook = SetWindowsHookExW(WH_CALLWNDPROCRET, Some(cursor_hook), HINSTANCE::default(), thread).expect("kanca takılamadı");
                            let _ = UnhookWindowsHookEx(hook);
                            *(found.0 as *mut bool) = true;
                        }
                        TRUE
                    }
                    let mut found = false;
                    let _ = EnumChildWindows(parent, Some(each), LPARAM(&mut found as *mut bool as isize));
                    assert!(found, "IHWindowClass yok");
                }
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    if msg.hwnd == parent && msg.message == WM_APP_SIGNED_OUT {
                        reason = Some(msg.wParam.0 as i32);
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let reason = reason.expect("kapanma olayı gelmedi");
            println!("neden {reason} ({:?}) {:?}: {:?}", login_problem(reason), start.elapsed(), d.error_text(reason, 0));
            assert_eq!(login_problem(reason), None);
            let _ = DestroyWindow(parent);
        }
    }

    #[test]
    fn local_scale_goes_to_the_session() {
        assert_eq!(scale_factors(1.0), (100, 100));
        assert_eq!(scale_factors(1.25), (125, 100));
        assert_eq!(scale_factors(1.5), (150, 140));
        assert_eq!(scale_factors(2.0), (200, 180));
        assert_eq!(scale_factors(0.5), (100, 100));
        assert_eq!(scale_factors(9.0), (500, 180));
        assert_eq!(millimeters(1920, 1.0), 508);
        assert_eq!(millimeters(1, 1.0), 10);
    }

    /// Elle: `cargo test --release --locked activex_host_reads_back_properties -- --ignored --nocapture`.
    /// Gizli bir pencerede denetimi kurar, özellik yazıp geri okur. Connect ÇAĞIRMAZ (bağlantı kurulmaz).
    #[test]
    #[ignore]
    fn activex_host_reads_back_properties() {
        use windows::Win32::System::Ole::OleInitialize;
        unsafe {
            OleInitialize(None).expect("OleInitialize");
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            assert!(host().is_some(), "atl.dll / AtlAxWinInit");
            // Görünmeyen sahip pencere (WS_VISIBLE yok): masaüstünde hiçbir şey açılmaz.
            let parent =
                CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 800, 600, HWND::default(), HMENU::default(), instance, None)
                    .unwrap();
            let (ax, disp) = create_control(parent, instance).expect("MsTscAx denetimi oluşturulamadı");
            let d = Disp(disp);
            println!("Version = {:?}", d.get("Version").and_then(|v| BSTR::try_from(&v).ok()).map(|b| b.to_string()));
            assert!(d.set("Server", "ayna-deneme.invalid"));
            assert!(d.set("DesktopWidth", 1024i32));
            assert!(d.set("DesktopHeight", 768i32));
            assert!(d.set("ColorDepth", 32i32));
            let server = d.get("Server").and_then(|v| BSTR::try_from(&v).ok()).map(|b| b.to_string());
            println!("Server = {server:?}");
            assert_eq!(server.as_deref(), Some("ayna-deneme.invalid"));
            assert_eq!(d.get_i32("DesktopWidth"), Some(1024));
            assert_eq!(d.get_i32("DesktopHeight"), Some(768));
            assert_eq!(d.get_i32("ColorDepth"), Some(32));
            assert_eq!(d.get_i32("Connected"), Some(0));
            println!("DesktopWidth/Height/ColorDepth = 1024/768/32, Connected = 0");
            let adv = d.get_disp("AdvancedSettings2").expect("AdvancedSettings2");
            assert!(adv.set("RDPPort", 3390i32));
            assert!(adv.set("SmartSizing", true));
            assert_eq!(adv.get_i32("RDPPort"), Some(3390));
            assert!(matches!(adv.get_i32("SmartSizing"), Some(v) if v != 0), "SmartSizing");
            println!("RDPPort = 3390, SmartSizing = true");
            for name in ["EnableCredSspSupport", "AuthenticationLevel", "RedirectClipboard", "EnableAutoReconnect", "ClearTextPassword"] {
                println!("AdvancedSettings2.{name}: {}", if adv.id(name).is_some() { "var" } else { "YOK" });
            }
            // Tür kitaplığındaki yerler: yazılan değer kendi okuma yönteminden döner, öbürü değişmez.
            for (slot, other) in [(PUT_USE_MULTIMON, PUT_ALLOW_PROMPTING), (PUT_ALLOW_PROMPTING, PUT_USE_MULTIMON)] {
                let before = get_flag(&d.0, other);
                for on in [true, false, true] {
                    assert!(put_flag(&d.0, slot, on));
                    assert_eq!(get_flag(&d.0, slot), Some(on));
                }
                assert_eq!(get_flag(&d.0, other), before);
                assert!(put_flag(&d.0, slot, false));
            }
            // Ölçek bağlanmadan önce verilir: yazılan değer geri okunur.
            for (name, value) in [("DesktopScaleFactor", 200u32), ("DeviceScaleFactor", 180u32)] {
                assert!(put_property(&d.0, name, &VARIANT::from(value)), "{name} yazılamadı");
                let back = get_property(&d.0, name).and_then(|v| u32::try_from(&v).ok());
                println!("{name} = {back:?}");
                assert_eq!(back, Some(value), "{name}");
            }
            assert!(!put_property(&d.0, "BoyleBirOzellikYok", &VARIANT::from(1u32)));
            println!("2055: {:?}", d.error_text(2055, 0));
            let adv9 = d.get_disp("AdvancedSettings9").expect("AdvancedSettings9");
            let options = Options { link: Link::Fast, sound: Sound::There, mic: true, ..Default::default() };
            apply_options(&d, &adv, &options);
            assert_eq!(adv.get_i32("PerformanceFlags"), Some(0x180));
            assert_eq!(d.get_disp("SecuredSettings2").and_then(|s| s.get_i32("AudioRedirectionMode")), Some(1));
            assert_eq!(adv9.get_i32("NetworkConnectionType"), Some(6));
            println!("BandwidthDetection: var={} yaz={} oku={:?}", adv9.id("BandwidthDetection").is_some(), adv9.set("BandwidthDetection", false), adv9.get("BandwidthDetection").map(|v| format!("{v:?}")));
            assert!(matches!(adv9.get_i32("AudioCaptureRedirectionMode"), Some(v) if v != 0));
            for settings in ["SecuredSettings2"] {
                let found = d.get_disp(settings);
                println!("{settings}.KeyboardHookMode = {:?}", found.and_then(|s| s.get_i32("KeyboardHookMode")));
            }
            for name in ["Connect", "Disconnect", "FullScreen", "FullScreenTitle", "ConnectingText", "UpdateSessionDisplaySettings", "ExtendedDisconnectReason"] {
                println!("{name}: {}", if d.id(name).is_some() { "var" } else { "YOK" });
            }
            assert!(d.id("BoyleBirOzellikYok").is_none());
            assert!(!d.set("BoyleBirOzellikYok", 1i32));
            // Sahte parola (gerçek değil): geç bağlamayla yazılabiliyor mu? HRESULT yazdırılır.
            let fake = rdp::Secret::from_test("test-ayna-123");
            let r = adv.put_secret("ClearTextPassword", &fake);
            println!("AdvancedSettings2.ClearTextPassword PUT: {}", match &r { Ok(()) => "S_OK".to_string(), Err(e) => format!("{:#010x}", e.code().0) });
            assert!(r.is_ok(), "ClearTextPassword yazılamadı");
            // Bilgi için: betiklenemeyen arayüz de var mı (yalnız QueryInterface, yöntem çağrılmaz).
            let iid = GUID::from_u128(0xC1E6743A_41C1_4A74_832A_0DD06C1C7A0E);
            let mut nonscript: *mut c_void = std::ptr::null_mut();
            let hr = d.0.query(&iid, &mut nonscript);
            println!("QueryInterface(IMsTscNonScriptable): {:#010x}", hr.0);
            if !nonscript.is_null() {
                drop(windows::core::IUnknown::from_raw(nonscript));
            }
            assert!(adv.set("EnableCredSspSupport", true));
            assert!(adv.set("AuthenticationLevel", 2i32));
            assert!(adv.set("RedirectClipboard", true));
            drop(adv);
            drop(d);
            let _ = DestroyWindow(ax);
            let _ = DestroyWindow(parent);
        }
    }
}
