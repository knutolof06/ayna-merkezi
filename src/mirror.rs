//! Ekranın öbür monitörlerde canlı kopyası ("çoğalt"): her ek monitörde, ekranın penceresini gösteren bir ayna
//! penceresi. Görüntüyü Windows'un masaüstü birleştiricisi (DWM küçük resmi) çizer: kopyalanan piksel yoktur,
//! gecikme ve işlemci yükü eklenmez. Ayna yalnız gösterir; tıklanınca ekranın kendisi o monitöre gelir.

use std::cell::RefCell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::util::{self, height, width};
use crate::{frame, macview};

const CLASS: PCWSTR = w!("iPhoneAyna.EkranAynasi");

struct Mirror {
    frame: HWND,
    hwnd: HWND,
    monitor: HMONITOR,
    surface: HWND,
    thumb: isize,
    /// Son yerleşim: değişmedikçe yeniden kurulmaz.
    place: RECT,
    picture: RECT,
    /// Tıklanınca: ekranı bu monitöre getirir.
    bring: fn(HWND, HMONITOR),
}

thread_local! {
    static MIRRORS: RefCell<Vec<Mirror>> = const { RefCell::new(Vec::new()) };
    /// Kullanıcının kapattığı aynalar (ekran, monitör): ekran yeniden gösterilene dek açılmaz.
    static CLOSED: RefCell<Vec<(isize, isize)>> = const { RefCell::new(Vec::new()) };
}

/// Aynaların gösterimi için gerekenler.
pub struct Source {
    pub frame: HWND,
    /// Görüntünün bulunduğu pencere (tam ekranda ayrıdır).
    pub surface: HWND,
    pub aspect: f32,
    /// Boyut yüzdesi (ekranın kendi ayarı).
    pub size: u32,
    pub bring: fn(HWND, HMONITOR),
}

// ---------------------------------------------------------------------------------------------
// Saf hesap.

/// `area` içinde oranı koruyan en büyük dikdörtgen, ortada (kalan kenar siyah). Pencere koordinatı.
fn fit(area: (i32, i32), aspect: f32) -> RECT {
    let (w, h) = (area.0.max(1), area.1.max(1));
    let (fw, fh) = if w as f32 / h as f32 > aspect { ((h as f32 * aspect).round() as i32, h) } else { (w, (w as f32 / aspect).round() as i32) };
    let (x, y) = ((w - fw) / 2, (h - fh) / 2);
    RECT { left: x, top: y, right: x + fw, bottom: y + fh }
}

// ---------------------------------------------------------------------------------------------

fn monitors() -> Vec<(HMONITOR, MONITORINFO)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        (*(lp.0 as *mut Vec<HMONITOR>)).push(m);
        BOOL::from(true)
    }
    let mut all: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    all.into_iter()
        .filter_map(|m| {
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            unsafe { GetMonitorInfoW(m, &mut info) }.as_bool().then_some((m, info))
        })
        .collect()
}

pub fn count() -> usize {
    monitors().len()
}

/// Aynaları ekranın durumuna uydurur: eksikleri açar, fazlaları kapatır, yerlerine oturtur.
pub unsafe fn sync(s: &Source) {
    let home = MonitorFromWindow(s.surface, MONITOR_DEFAULTTONEAREST);
    let all = monitors();
    let closed = |m: HMONITOR| CLOSED.with(|c| c.borrow().contains(&(s.frame.0 as isize, m.0 as isize)));
    let want: Vec<(HMONITOR, MONITORINFO)> = all.into_iter().filter(|(m, _)| *m != home && !closed(*m)).collect();
    let stale: Vec<HWND> = MIRRORS.with(|c| {
        c.borrow().iter().filter(|x| x.frame == s.frame && (x.surface != s.surface || !want.iter().any(|(m, _)| *m == x.monitor))).map(|x| x.hwnd).collect()
    });
    for h in stale {
        let _ = DestroyWindow(h);
    }
    for (m, info) in want {
        show(s, m, &info);
    }
}

unsafe fn show(s: &Source, monitor: HMONITOR, info: &MONITORINFO) {
    let existing = MIRRORS.with(|c| c.borrow().iter().find(|x| x.frame == s.frame && x.monitor == monitor).map(|x| (x.hwnd, x.place, x.thumb, x.picture)));
    let hwnd = match existing {
        Some(x) => x.0,
        None => match create(s, monitor, info) {
            Some(h) => h,
            None => return,
        },
    };
    // Ekran tam ekrandaysa ayna da monitörü kaplar; değilse ekranın penceresi gibi alt ortada.
    let place = if s.surface != s.frame {
        info.rcMonitor
    } else {
        let (x, y, w, h) = macview::bottom_center(&info.rcWork, s.size, s.aspect, util::scale(hwnd));
        RECT { left: x, top: y, right: x + w, bottom: y + h }
    };
    let picture = fit((width(&place), height(&place)), s.aspect);
    let Some((was, old_picture, thumb)) = MIRRORS.with(|c| c.borrow().iter().find(|x| x.hwnd == hwnd).map(|x| (x.place, x.picture, x.thumb))) else { return };
    if was == place && old_picture == picture {
        return;
    }
    let _ = SetWindowPos(hwnd, HWND_TOP, place.left, place.top, width(&place), height(&place), SWP_NOACTIVATE | SWP_SHOWWINDOW);
    macview::square_when_full(hwnd, if s.surface != s.frame { 100 } else { s.size });
    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: picture,
        opacity: 255,
        fVisible: BOOL::from(true),
        fSourceClientAreaOnly: BOOL::from(true),
        ..Default::default()
    };
    if let Err(e) = DwmUpdateThumbnailProperties(thumb, &props) {
        util::log(&format!("Ekran aynası çizilemedi: {e}"));
    }
    MIRRORS.with(|c| {
        if let Some(x) = c.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd) {
            x.place = place;
            x.picture = picture;
        }
    });
}

unsafe fn create(s: &Source, monitor: HMONITOR, info: &MONITORINFO) -> Option<HWND> {
    let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc),
        hInstance: instance,
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_HAND).unwrap_or_default(),
        hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    // Ekranın penceresine ait: onunla birlikte yok olur, görev çubuğunda düğmesi olmaz. Odak almaz.
    let w = info.rcWork;
    let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let hwnd = CreateWindowExW(style, CLASS, w!(""), WS_POPUP, w.left + 40, w.top + 40, 100, 100, s.frame, HMENU::default(), instance, None).ok()?;
    let thumb = match DwmRegisterThumbnail(hwnd, s.surface) {
        Ok(t) => t,
        Err(e) => {
            util::log(&format!("Ekran aynası kurulamadı: {e}"));
            let _ = DestroyWindow(hwnd);
            return None;
        }
    };
    MIRRORS.with(|c| {
        c.borrow_mut().push(Mirror { frame: s.frame, hwnd, monitor, surface: s.surface, thumb, place: RECT::default(), picture: RECT::default(), bring: s.bring })
    });
    frame::attach(hwnd, frame::Hooks { allowed: |_| true, other: frame::no_other, full: |_| None, screen: |_| None, only: |_| None, act: |h, _| close(h) });
    Some(hwnd)
}

/// Köşe düğmesi: bu monitördeki ayna kapanır.
unsafe fn close(hwnd: HWND) {
    if let Some(key) = MIRRORS.with(|c| c.borrow().iter().find(|x| x.hwnd == hwnd).map(|x| (x.frame.0 as isize, x.monitor.0 as isize))) {
        CLOSED.with(|c| c.borrow_mut().push(key));
    }
    let _ = DestroyWindow(hwnd);
}

/// Ekranın bütün aynalarını kapatır (gizlendi, koptu ya da kip kapandı).
pub fn clear(frame: HWND) {
    let all: Vec<HWND> = MIRRORS.with(|c| c.borrow().iter().filter(|x| x.frame == frame).map(|x| x.hwnd).collect());
    for h in all {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

/// Ekran yeniden gösteriliyor: kullanıcının kapattığı aynalar da geri gelir.
pub fn reopen(frame: HWND) {
    CLOSED.with(|c| c.borrow_mut().retain(|x| x.0 != frame.0 as isize));
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            let target = MIRRORS.with(|c| c.borrow().iter().find(|x| x.hwnd == hwnd).map(|x| (x.bring, x.frame, x.monitor)));
            if let Some((bring, frame, monitor)) = target {
                bring(frame, monitor);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let gone = MIRRORS.with(|c| {
                let mut v = c.borrow_mut();
                let i = v.iter().position(|x| x.hwnd == hwnd)?;
                Some(v.remove(i).thumb)
            });
            if let Some(thumb) = gone {
                let _ = DwmUnregisterThumbnail(thumb);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_keeps_its_shape() {
        assert_eq!(fit((1920, 1080), 16.0 / 9.0), RECT { left: 0, top: 0, right: 1920, bottom: 1080 });
        // Geniş monitörde yanlar, dik monitörde üst ve alt siyah.
        assert_eq!(fit((3440, 1440), 16.0 / 9.0), RECT { left: 440, top: 0, right: 3000, bottom: 1440 });
        assert_eq!(fit((1080, 1920), 16.0 / 9.0), RECT { left: 0, top: 656, right: 1080, bottom: 1264 });
        assert!(fit((0, 0), 1.0).right >= 1);
    }

    /// Elle: gizli iki pencereyle DWM'nin aynayı kabul ettiğini doğrular (ekranda bir şey görünmez).
    /// `cargo test --release --locked dwm_accepts_the_copy -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn dwm_accepts_the_copy() {
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            let make = || CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 640, 360, HWND::default(), HMENU::default(), instance, None).unwrap();
            let (source, dest) = (make(), make());
            let thumb = DwmRegisterThumbnail(dest, source).expect("küçük resim");
            let props = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE, rcDestination: RECT { left: 0, top: 0, right: 640, bottom: 360 }, fVisible: BOOL::from(true), ..Default::default() };
            DwmUpdateThumbnailProperties(thumb, &props).unwrap();
            println!("monitör sayısı {}, kaynak {:?}", count(), DwmQueryThumbnailSourceSize(thumb));
            DwmUnregisterThumbnail(thumb).unwrap();
            let _ = DestroyWindow(source);
            let _ = DestroyWindow(dest);
        }
    }
}
