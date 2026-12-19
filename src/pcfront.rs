//! Biri bu bilgisayarı izlerken öndeki pencere. Yönetici izniyle çalışan bir program ekranın dışında (ör. -20000,
//! -20000) görünür sayılan küçük bir pencere tutabilir; öndeki pencere kapanınca ya da gizlenince Windows sıradakini,
//! yani onu öne alır ve o andan sonra bütün uzaktan girdiyi engeller (UIPI). İzleyen nedenini göremez, kilitlenmiş olur.
//!
//! - Önleme: paylaşım açıkken, böyle bir pencerenin hemen üstünde bir nöbetçi (1×1, görünmez, ekranın köşesinde) durur.
//!   Sıra ona gelirse öne gerçek bir pencereyi ya da masaüstünü verir: öndeyken sırayı vermek serbesttir. Windows'un
//!   seçimi kesin değildir (ölçüldü: ekran dışı nöbetçi seçilmiyor, içerideki seçiliyor, bazen araya kötü pencere
//!   giriyor), bu yüzden tek başına güvence sayılmaz.
//! - Kurtarma: yine de öne geçmişse yarım saniyede bir denenir, izleyene programın adı söylenir. Windows 11'de öne
//!   geçme kilidinin süresi sonsuzdur ve arka plandan kaldırılamaz; görev değiştirme ve küçültüp açma da reddedilir
//!   (ölçüldü). Kesin çözüm o programın yönetici izniyle çalışmaması ya da Ayna'nın da yönetici olarak çalışmasıdır.
//!
//! Hiçbiri yönetici penceresine girdi yollamaz ya da izin sınırını aşmaz; görünen yönetici pencerelerine dokunulmaz.

use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::IntersectRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::i18n::{t, tf};
use crate::pchost::window_out_of_reach;
use crate::{pchost, pcnotice, pcshare, util};

const CLASS: PCWSTR = w!("iPhoneAyna.Nobetci");
const TIMER: usize = 1;
const EVERY_MS: u32 = 500;
const WM_APP_PASS: u32 = WM_APP + 95;
/// Bu kadar deneme olmadıysa izleyene söylenir (sürdükçe `TELL_EVERY` arayla) ve denemeler seyrekleşir: reddedilen
/// her deneme hedefin görev çubuğu düğmesini yakıp söndürür.
const TRIES: u32 = 3;
const RARE: u32 = 10;
const TELL_EVERY: Duration = Duration::from_secs(20);
const MAX_WINDOWS: usize = 1000;

/// Nöbetçi penceresi; öne alma başka iş parçacıklarından da yapılır (`pchost::read_loop`).
static SENTRY: AtomicIsize = AtomicIsize::new(0);

#[derive(Default)]
struct Guard {
    hwnd: HWND,
    /// Öndeki ulaşılamaz pencereye karşı başarısız denemeler.
    failed: u32,
    told: Option<Instant>,
}

thread_local! {
    static GUARD: RefCell<Guard> = RefCell::new(Guard::default());
}

fn guard<R: Default>(f: impl FnOnce(&mut Guard) -> R) -> R {
    GUARD.with(|g| g.try_borrow_mut().map(|mut g| f(&mut g)).unwrap_or_default())
}

// ---------------------------------------------------------------------------------------------
// Pencereler

pub fn everywhere() -> RECT {
    unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
    }
}

/// Pencere `area`'da görünüyor mu.
pub unsafe fn seen_on(hwnd: HWND, area: &RECT) -> bool {
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
    let (mut r, mut common) = (RECT::default(), RECT::default());
    let _ = GetWindowRect(hwnd, &mut r);
    IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() && cloaked == 0 && IntersectRect(&mut common, &r, area).as_bool()
}

/// Windows'un kendiliğinden öne alabileceği türden mi (araç pencereleri ve etkinleşmeyenler değil).
unsafe fn plain(hwnd: HWND) -> bool {
    let style = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
    IsWindowVisible(hwnd).as_bool() && !style.contains(WS_EX_TOOLWINDOW) && !style.contains(WS_EX_NOACTIVATE)
}

/// Yukarıdan aşağıya ilk uyan pencere; `after` verilirse ondan sonrakiler.
unsafe fn find(after: Option<HWND>, fits: impl Fn(HWND) -> bool) -> Option<HWND> {
    let mut next = match after {
        Some(h) => GetWindow(h, GW_HWNDNEXT).ok()?,
        None => GetTopWindow(HWND::default()).ok()?,
    };
    for _ in 0..MAX_WINDOWS {
        if fits(next) {
            return Some(next);
        }
        next = GetWindow(next, GW_HWNDNEXT).ok().filter(|h| !h.is_invalid())?;
    }
    None
}

/// Öne geçmesi uygun pencere: `area`'da görünen ve girdi alabilen ilki, yoksa masaüstü. Ayna'nınkiler yalnız `ours`
/// ise; nöbetçi hiçbir zaman.
unsafe fn pick(after: Option<HWND>, area: &RECT, ours: bool) -> HWND {
    let fits = |h: HWND| {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        h.0 as isize != SENTRY.load(Ordering::SeqCst) && (ours || pid != std::process::id()) && plain(h) && seen_on(h, area) && !window_out_of_reach(h)
    };
    find(after, fits).unwrap_or_else(|| GetShellWindow())
}

pub unsafe fn next_front(after: Option<HWND>) -> HWND {
    pick(after, &everywhere(), true)
}

/// Ayna kapanırken: kendi pencereleri dışında.
pub unsafe fn next_foreign(after: Option<HWND>) -> HWND {
    pick(after, &everywhere(), false)
}

/// Nöbetçi kurulu mu (değilse engeli izleyene söyleyen de yoktur).
pub fn running() -> bool {
    SENTRY.load(Ordering::SeqCst) != 0
}

/// Öndeki pencere uzaktan girdiyi engelliyor ve `area`'da görünmüyor.
pub unsafe fn hidden_block(area: &RECT) -> bool {
    let front = GetForegroundWindow();
    !front.is_invalid() && window_out_of_reach(front) && !seen_on(front, area)
}

/// Öne `area`'da görünen uygun bir pencere almayı dener; öndeki artık girdi alıyorsa true.
pub unsafe fn recover(area: &RECT) -> bool {
    let _ = SetForegroundWindow(pick(None, area, true));
    !window_out_of_reach(GetForegroundWindow())
}

/// Pencerenin programı ("ad.exe"); okunamazsa boş.
pub unsafe fn program(hwnd: HWND) -> String {
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    let read = QueryFullProcessImageNameW(process, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut n);
    let _ = CloseHandle(process);
    if read.is_err() {
        return String::new();
    }
    let path = String::from_utf16_lossy(&buf[..n as usize]);
    path.rsplit('\\').next().unwrap_or_default().to_string()
}

/// Günlük için: program, sınıf, yer ve boyut.
pub unsafe fn describe(hwnd: HWND) -> String {
    let mut name = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut name) as usize;
    let mut r = RECT::default();
    let _ = GetWindowRect(hwnd, &mut r);
    format!("{} {} {},{} {}×{}", program(hwnd), String::from_utf16_lossy(&name[..n]), r.left, r.top, r.right - r.left, r.bottom - r.top)
}

// ---------------------------------------------------------------------------------------------
// Nöbetçi (arayüz iş parçacığı)

/// Paylaşım açıldı (`pchost::launch`). `owner`: görünmeyen denetim penceresi; nöbetçinin görev çubuğunda düğmesi olmaz.
pub unsafe fn start(owner: HWND) {
    let old = guard(|g| g.hwnd);
    if old.is_invalid() || !IsWindow(old).as_bool() {
        let Some(hwnd) = create(owner) else {
            util::log("PC paylaşımı: nöbetçi pencere kurulamadı.");
            return;
        };
        guard(|g| *g = Guard { hwnd, ..Default::default() });
        SENTRY.store(hwnd.0 as isize, Ordering::SeqCst);
        SetTimer(hwnd, TIMER, EVERY_MS, None);
    }
    tend();
}

pub unsafe fn stop() {
    let hwnd = guard(|g| std::mem::take(g).hwnd);
    if !hwnd.is_invalid() {
        pass(hwnd);
        SENTRY.store(0, Ordering::SeqCst);
        let _ = DestroyWindow(hwnd);
    }
}

/// Nöbetçi öndeyse sırayı gerçek bir pencereye verir.
unsafe fn pass(hwnd: HWND) {
    if GetForegroundWindow() == hwnd {
        let _ = SetForegroundWindow(next_front(Some(hwnd)));
    }
}

unsafe fn create(owner: HWND) -> Option<HWND> {
    let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
    let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: instance, lpszClassName: CLASS, ..Default::default() };
    RegisterClassExW(&wc);
    let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT, CLASS, w!("Ayna"), WS_POPUP, 0, 0, 1, 1, owner, HMENU::default(), instance, None).ok()?;
    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
    Some(hwnd)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            tend();
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // Sıra nöbetçiye geldi; etkinleşme bitince verilir.
            if wp.0 & 0xFFFF != 0 {
                let _ = PostMessageW(hwnd, WM_APP_PASS, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_APP_PASS => {
            pass(hwnd);
            LRESULT(0)
        }
        // Alt+F4 ile kapanmaz.
        WM_CLOSE => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Nöbetçiyi `over`'ın hemen üstüne koyar.
unsafe fn stand(hwnd: HWND, over: HWND) {
    if IsWindowVisible(hwnd).as_bool() && GetWindow(over, GW_HWNDPREV).ok() == Some(hwnd) {
        return;
    }
    let topmost = WINDOW_EX_STYLE(GetWindowLongPtrW(over, GWL_EXSTYLE) as u32).contains(WS_EX_TOPMOST);
    let first = if topmost { HWND_TOPMOST } else { HWND_TOP };
    let above = GetWindow(over, GW_HWNDPREV).ok().filter(|h| !h.is_invalid()).unwrap_or(first);
    let _ = SetWindowPos(hwnd, above, 0, 0, 1, 1, SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
}

unsafe fn tend() {
    let hwnd = guard(|g| g.hwnd);
    if hwnd.is_invalid() || pcnotice::locked() {
        return;
    }
    let area = everywhere();
    match find(None, |h| h != hwnd && plain(h) && !IsIconic(h).as_bool() && !seen_on(h, &area) && window_out_of_reach(h)) {
        Some(h) => stand(hwnd, h),
        None if IsWindowVisible(hwnd).as_bool() => {
            pass(hwnd);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        None => {}
    }
    // Kimse izlemiyorken bu bilgisayarı kullananın öndeki penceresine karışılmaz.
    if pchost::active_name().is_none() || !hidden_block(&area) {
        if guard(|g| std::mem::take(&mut g.failed)) > 0 {
            util::log("PC paylaşımı: uzaktan kullanım yeniden açık.");
        }
        return;
    }
    let front = GetForegroundWindow();
    let before = guard(|g| g.failed);
    if (before < TRIES || before % RARE == 0) && recover(&area) {
        guard(|g| g.failed = 0);
        util::log(&format!("PC paylaşımı: uzaktan kullanımı engelleyen görünmez pencere öndeydi ({}); kurtarıldı.", describe(front)));
        return;
    }
    let (failed, tell) = guard(|g| {
        g.failed += 1;
        let tell = g.failed >= TRIES && g.told.map_or(true, |t| t.elapsed() > TELL_EVERY);
        if tell {
            g.told = Some(Instant::now());
        }
        (g.failed, tell)
    });
    if failed == 1 {
        util::log(&format!("PC paylaşımı: uzaktan kullanımı engelleyen görünmez pencere önde ({}); öne başkası alınamadı, denenmeye devam edilecek.", describe(front)));
    }
    if tell {
        let mut name = program(front);
        if name.is_empty() {
            name = t("bir program", "a program").to_string();
        }
        pcshare::tell(&tf(
            "Öbür bilgisayarda “{}” yönetici izniyle çalışıyor ve uzaktan kullanımı engelliyor. Orada fareyle masaüstüne bir kez tıklayın ya da o programı kapatın.",
            "On the other computer “{}” runs as administrator and blocks remote control. Click the desktop there once with its own mouse, or close that program.",
            &[&name],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AWAY: i32 = -19_000;

    unsafe fn window() -> HWND {
        let h = create(HWND::default()).unwrap();
        let _ = SetWindowPos(h, HWND_TOP, AWAY, AWAY, 4, 4, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        h
    }

    /// Nöbetçi ekran dışı pencerenin hemen üstünde durur; pencere yükselse de yeniden yerine geçer. Pencereler
    /// görünmez, odak alınmaz.
    #[test]
    fn the_guard_stands_right_above() {
        std::thread::spawn(|| unsafe {
            let (bad, owner) = (window(), create(HWND::default()).unwrap());
            let sentry = create(owner).unwrap();
            for _ in 0..2 {
                let _ = SetWindowPos(bad, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                stand(sentry, bad);
                assert_eq!(GetWindow(bad, GW_HWNDPREV).unwrap(), sentry);
            }
            let _ = SetWindowPos(bad, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            stand(sentry, bad);
            assert_eq!(GetWindow(bad, GW_HWNDPREV).unwrap(), sentry);
            assert!(!seen_on(bad, &everywhere()) && plain(bad) && !window_out_of_reach(bad));
            assert!(program(bad).ends_with(".exe"), "{}", describe(bad));
            for h in [sentry, owner, bad] {
                let _ = DestroyWindow(h);
            }
        })
        .join()
        .unwrap();
    }
}
