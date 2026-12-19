//! Uzak Masaüstü penceresinden bu bilgisayara dosya sürükleme. Denetim uzakta neyin sürüklendiğini söylemez ve uzakta
//! Ayna çalışmıyor olabilir; elde yalnız fare, klavye ve ortak pano var:
//!
//! 1. Basılı fareyle pencereden çıkılınca, gidilen yönde biraz ötede bir kapı belirir ("Dosyayı buraya getirin").
//! 2. Kapının üstünde durulursa uzaktaki sürükleme Esc ile iptal edilir, seçili dosyalar Ctrl+Insert ile kopyalanır.
//!    Kapıya gelinmezse uzağa hiçbir şey gönderilmez: pencere taşırken ya da yazı seçerken dışarı taşmak bozulmaz.
//!    Ctrl+C değil Ctrl+Insert: öndeki bir konsolda çalışan komutu kesmez.
//! 3. Dosyalar ortak panoya düşünce, farenin bırakıldığı klasöre (Gezgin penceresi, yoksa Masaüstü) Kabuk'un kendi
//!    bırakma hedefiyle kopyalanır: ilerleme penceresi ve ad çakışması Windows'un.

use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Com::{IBindCtx, IDataObject};
use windows::Win32::System::DataExchange::{GetClipboardSequenceNumber, IsClipboardFormatAvailable, RegisterClipboardFormatW};
use windows::Win32::System::Ole::{IDropTarget, OleGetClipboard, OleInitialize, OleUninitialize, DROPEFFECT_COPY, DROPEFFECT_NONE};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Shell::{BHID_SFUIObject, IDataObjectAsyncCapability, IShellItem, SHCreateItemFromParsingName};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::i18n::t;
use crate::transfer::Busy;
use crate::{countdown, dragout, pccapture, pcshare, toast, util};

/// Yoklama aralığı.
pub const EVERY_MS: u32 = 40;
/// Pencereden bu kadar (96 DPI) uzakta bu süre kalınca kapı belirir.
const EDGE: f32 = 14.0;
const OUT: Duration = Duration::from_millis(120);
/// Kapının pencereye uzaklığı ve boyutu (96 DPI): küçük taşmalar ona değmez.
const AWAY: f32 = 56.0;
const GATE: (f32, f32) = (250.0, 56.0);
const DWELL: Duration = Duration::from_millis(250);
/// Esc'ten sonra Gezgin'in kendine gelmesi.
const SETTLE: Duration = Duration::from_millis(200);
const GIVE_UP: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Idle,
    /// Uzak ekranda basıldı; ne zamandır dışarıda.
    Pressed(Option<Instant>),
    /// Kapı açık; ne zamandır üstünde.
    Open(RECT, Option<Instant>),
    /// Uzaktaki sürükleme iptal edildi, dosyalar bekleniyor.
    Taking { since: Instant, copied: bool, dropped: Option<(i32, i32)> },
}

/// Bir oturumun sürükleme durumu.
#[derive(Clone, Copy, Default)]
pub struct Drag {
    phase: Phase,
    was_down: bool,
    /// Kopyalama gönderilmeden önceki pano sırası.
    seq: u32,
}

struct Input {
    now: Instant,
    down: bool,
    at: (i32, i32),
    /// İmleç uzak ekranın üstünde.
    on_it: bool,
    surface: RECT,
    /// İmlecin monitörü ve ölçek.
    room: RECT,
    scale: f32,
    allowed: bool,
    /// Ctrl, Shift, Alt ya da Windows tuşu basılı: uzağa giden tuşlar başka bir kısayola dönüşürdü.
    modifier: bool,
    /// Uzaktan kopyalanan dosyalar panoda.
    files: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    None,
    Gate(RECT),
    /// Kapı kapanır.
    Shut,
    Cancel,
    Copy,
    /// Bırakılacak yer aranıyor: şerit imleci izler.
    Follow,
    Drop(i32, i32),
    /// Uzak ekrana geri bırakıldı.
    Quit,
    Fail,
}

impl Drag {
    fn step(&mut self, i: &Input) -> Act {
        let was = std::mem::replace(&mut self.was_down, i.down);
        let pressed = i.down && !was;
        let inside = util::contains(&i.surface, i.at.0, i.at.1);
        match self.phase {
            Phase::Idle => {
                if pressed && i.on_it && i.allowed {
                    self.phase = Phase::Pressed(None);
                }
                Act::None
            }
            Phase::Pressed(_) if !i.down => {
                self.phase = Phase::Idle;
                Act::None
            }
            Phase::Pressed(since) => {
                if outside(&i.surface, i.at) < EDGE * i.scale {
                    self.phase = Phase::Pressed(None);
                    return Act::None;
                }
                let since = since.unwrap_or(i.now);
                self.phase = Phase::Pressed(Some(since));
                if i.now.duration_since(since) < OUT {
                    return Act::None;
                }
                let gate = gate(&i.surface, &i.room, i.at, i.scale);
                self.phase = Phase::Open(gate, None);
                Act::Gate(gate)
            }
            Phase::Open(gate, over) => {
                let here = util::contains(&gate, i.at.0, i.at.1);
                if !i.down || (inside && !here) {
                    self.phase = if i.down { Phase::Pressed(None) } else { Phase::Idle };
                    return Act::Shut;
                }
                let over = (here && !i.modifier).then(|| over.unwrap_or(i.now));
                self.phase = Phase::Open(gate, over);
                if over.is_some_and(|t| i.now.duration_since(t) >= DWELL) {
                    self.phase = Phase::Taking { since: i.now, copied: false, dropped: None };
                    return Act::Cancel;
                }
                Act::None
            }
            Phase::Taking { since, copied, dropped } => {
                // Beklemenin sınırı fare bırakılınca başlar.
                let released = dropped.is_none() && !i.down;
                let (since, dropped) = if released { (i.now, Some(i.at)) } else { (since, dropped) };
                self.phase = Phase::Taking { since, copied, dropped };
                let waited = i.now.duration_since(since);
                if dropped.is_some_and(|d| util::contains(&i.surface, d.0, d.1)) {
                    self.phase = Phase::Idle;
                    return Act::Quit;
                }
                if !copied {
                    if dropped.is_some() && waited > GIVE_UP {
                        self.phase = Phase::Idle;
                        return Act::Fail;
                    }
                    if waited < SETTLE || i.modifier {
                        return Act::None;
                    }
                    self.phase = Phase::Taking { since, copied: true, dropped };
                    return Act::Copy;
                }
                match dropped {
                    Some((x, y)) if i.files => {
                        self.phase = Phase::Idle;
                        Act::Drop(x, y)
                    }
                    Some(_) if waited > GIVE_UP => {
                        self.phase = Phase::Idle;
                        Act::Fail
                    }
                    Some(_) if released => Act::Shut,
                    Some(_) => Act::None,
                    None => Act::Follow,
                }
            }
        }
    }
}

/// Noktanın dikdörtgenin dışına taşması (içindeyse 0).
fn outside(r: &RECT, at: (i32, i32)) -> f32 {
    let dx = (r.left - at.0).max(at.0 - r.right).max(0);
    let dy = (r.top - at.1).max(at.1 - r.bottom).max(0);
    dx.max(dy) as f32
}

/// Kapının yeri: çıkılan kenarın ötesinde, imlecin hizasında; monitöre sığdırılır.
fn gate(surface: &RECT, room: &RECT, at: (i32, i32), s: f32) -> RECT {
    let (w, h, away) = ((GATE.0 * s) as i32, (GATE.1 * s) as i32, (AWAY * s) as i32);
    let over = [surface.left - at.0, at.0 - surface.right, surface.top - at.1, at.1 - surface.bottom];
    let side = (0..4).max_by_key(|&i| over[i]).unwrap_or(0);
    let (x, y) = match side {
        0 => (surface.left - away - w, at.1 - h / 2),
        1 => (surface.right + away, at.1 - h / 2),
        2 => (at.0 - w / 2, surface.top - away - h),
        _ => (at.0 - w / 2, surface.bottom + away),
    };
    let x = x.min(room.right - w).max(room.left);
    let y = y.min(room.bottom - h).max(room.top);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// Sol düğme (solaklar için düğmeler değiştirilmişse sağdaki).
fn left_down() -> bool {
    unsafe { GetAsyncKeyState(if GetSystemMetrics(SM_SWAPBUTTON) != 0 { 0x02 } else { 0x01 }) < 0 }
}

/// Yapılacak bir şey var mı: fare basılı değilken ve sürükleme yokken pencereler ve denetim sorgulanmaz.
pub fn idle(drag: &mut Drag) -> bool {
    let idle = matches!(drag.phase, Phase::Idle) && !left_down();
    if idle {
        drag.was_down = false;
    }
    idle
}

/// `EVERY_MS`'de bir: `surface` uzak ekranın penceresi (denetimin tam ekranı ya da çerçeve), `allowed` pano açık ve
/// oturum bağlı mı. Durum ödünç alınmadan çağrılır.
pub unsafe fn tick(drag: &mut Drag, frame: HWND, surface: HWND, allowed: bool) {
    let mut at = POINT::default();
    let mut r = RECT::default();
    if GetCursorPos(&mut at).is_err() || GetWindowRect(surface, &mut r).is_err() {
        return;
    }
    let down = left_down();
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info);
    let files = matches!(drag.phase, Phase::Taking { copied: true, .. }) && GetClipboardSequenceNumber() != drag.seq && has_files();
    let act = drag.step(&Input {
        now: Instant::now(),
        down,
        at: (at.x, at.y),
        on_it: GetAncestor(WindowFromPoint(at), GA_ROOT) == surface,
        surface: r,
        room: info.rcMonitor,
        scale: util::scale(surface),
        allowed,
        modifier: [0x10, 0x11, 0x12, 0x5B, 0x5C].iter().any(|k| GetAsyncKeyState(*k) < 0),
        files,
    });
    match act {
        Act::None => {}
        Act::Gate(g) => countdown::strip(&g, util::scale(surface), t("Dosyayı buraya getirin", "Bring the file here")),
        Act::Shut => countdown::strip_away(),
        // Uzak ekran artık önde değilse tuşlar başka bir uygulamaya giderdi.
        Act::Cancel | Act::Copy if GetAncestor(GetForegroundWindow(), GA_ROOT) != surface => {
            drag.phase = Phase::Idle;
            countdown::strip_away();
        }
        Act::Cancel => {
            press(&[(0x01, false)]);
            follow(frame, at);
        }
        Act::Copy => {
            drag.seq = GetClipboardSequenceNumber();
            // Ctrl + Insert.
            press(&[(0x1D, false), (0x52, true)]);
        }
        Act::Follow => follow(frame, at),
        Act::Drop(x, y) => {
            countdown::strip_away();
            toast::show(frame, t("Uzak bilgisayardan kopyalanıyor…", "Copying from the remote PC…"));
            let owner = frame.0 as isize;
            std::thread::spawn(move || drop_at(POINT { x, y }, owner));
        }
        Act::Quit => {
            countdown::strip_away();
            toast::show(frame, t("Sürükleme iptal edildi.", "Drag cancelled."));
        }
        Act::Fail => {
            countdown::strip_away();
            toast::show(frame, t("Sürüklenen bir dosya bulunamadı.", "No dragged file was found."));
        }
    }
}

/// Kapı açıkken oturum gizlendi ya da koptu.
pub fn reset(drag: &mut Drag) {
    if !matches!(std::mem::take(drag).phase, Phase::Idle | Phase::Pressed(_)) {
        countdown::strip_away();
    }
}

unsafe fn follow(frame: HWND, at: POINT) {
    let s = util::scale(frame);
    let (w, h, gap) = ((GATE.0 * s) as i32, (GATE.1 * s * 0.7) as i32, (22.0 * s) as i32);
    let r = RECT { left: at.x + gap, top: at.y + gap, right: at.x + gap + w, bottom: at.y + gap + h };
    countdown::strip(&r, s, t("İstediğiniz klasöre bırakın", "Drop it in the folder you want"));
}

/// Tuşlara sırayla basar, tersinden bırakır: (tarama kodu, genişletilmiş mi).
fn press(keys: &[(u16, bool)]) {
    for &(scan, extended) in keys {
        pccapture::key(scan, extended, true);
    }
    for &(scan, extended) in keys.iter().rev() {
        pccapture::key(scan, extended, false);
    }
}

unsafe fn has_files() -> bool {
    let format = RegisterClipboardFormatW(w!("FileGroupDescriptorW"));
    format != 0 && IsClipboardFormatAvailable(format).is_ok()
}

/// Kopyalama yapılamadı (lParam 1: bırakılan yer klasör değil); oturum penceresine gönderilir, `failed` gösterir.
pub const WM_APP_DRAG_FAILED: u32 = WM_APP + 92;

pub fn failed(frame: HWND, nowhere: bool) {
    let text = if nowhere {
        t("Burası bir klasör değil. Dosyalar panoda: istediğiniz klasörde Ctrl+V'ye basın.", "This is not a folder. The files are on the clipboard: press Ctrl+V in the folder you want.")
    } else {
        t("Dosyalar kopyalanamadı.", "The files could not be copied.")
    };
    toast::show(frame, text);
}

/// Panodaki dosyaları noktadaki klasöre kopyalar; klasör değilse hiçbir yere yazmaz. Kendi iş parçacığında: uzaktan okumak sürer, arayüz beklemez.
fn drop_at(pt: POINT, owner: isize) {
    let tell = |nowhere: bool| unsafe {
        let _ = PostMessageW(HWND(owner as _), WM_APP_DRAG_FAILED, WPARAM(0), LPARAM(isize::from(nowhere)));
    };
    let Some(dir) = pcshare::folder_at(pt) else { return tell(true) };
    // Kopya sürerken uygulama kendini güncelleyip kapanmasın.
    let _busy = Busy::new();
    unsafe {
        if OleInitialize(None).is_err() {
            return;
        }
        let done = OleGetClipboard().and_then(|data| give(&data, &dir, pt));
        if let Err(e) = done {
            util::log(&format!("Uzak Masaüstü'nden sürüklenen dosyalar kopyalanamadı: {e}"));
            tell(false);
        }
        OleUninitialize();
    }
}

/// Veri nesnesini klasörün kendi bırakma hedefine verir; kopyalama bitene dek bekler.
unsafe fn give(data: &IDataObject, dir: &Path, pt: POINT) -> windows::core::Result<()> {
    let path = util::wide(&dir.to_string_lossy());
    let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None::<&IBindCtx>)?;
    let target: IDropTarget = item.BindToHandler(None::<&IBindCtx>, &BHID_SFUIObject)?;
    let at = POINTL { x: pt.x, y: pt.y };
    let mut effect = DROPEFFECT_COPY;
    target.DragEnter(data, MK_LBUTTON, at, &mut effect)?;
    if effect.0 & DROPEFFECT_COPY.0 == 0 {
        let _ = target.DragLeave();
        return Err(windows::core::Error::new(E_ACCESSDENIED, "klasör kabul etmedi"));
    }
    // Arka plana bırakılmasın: veri nesnesi bu iş parçacığında yaşıyor.
    let later = data.cast::<IDataObjectAsyncCapability>();
    if let Ok(later) = &later {
        let _ = later.SetAsyncMode(false);
    }
    effect = DROPEFFECT_COPY;
    target.Drop(data, MODIFIERKEYS_FLAGS(0), at, &mut effect)?;
    // Kabuk yine de arka planda sürdürüyorsa bitmesi beklenir.
    if let Ok(later) = later {
        while later.InOperation().is_ok_and(|b| b.as_bool()) {
            dragout::pump(Duration::from_millis(50));
        }
    }
    if effect == DROPEFFECT_NONE {
        return Err(windows::core::Error::new(E_ABORT, "kopyalanmadı"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SURFACE: RECT = RECT { left: 400, top: 300, right: 1500, bottom: 1000 };
    const ROOM: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };

    struct Hand {
        drag: Drag,
        now: Instant,
        files: bool,
        ctrl: bool,
    }

    impl Hand {
        fn new() -> Hand {
            Hand { drag: Drag::default(), now: Instant::now(), files: false, ctrl: false }
        }

        fn at(&mut self, ms: u64, down: bool, x: i32, y: i32) -> Act {
            self.now += Duration::from_millis(ms);
            let on_it = util::contains(&SURFACE, x, y);
            self.drag.step(&Input { now: self.now, down, at: (x, y), on_it, surface: SURFACE, room: ROOM, scale: 1.0, allowed: true, modifier: self.ctrl, files: self.files })
        }

        /// Uzak ekranda basıp sağdan çıkar; kapıyı döndürür.
        fn open(&mut self) -> RECT {
            assert_eq!(self.at(0, true, 1400, 600), Act::None);
            assert_eq!(self.at(40, true, 1530, 600), Act::None);
            let Act::Gate(g) = self.at(130, true, 1530, 600) else { panic!("kapı açılmadı") };
            g
        }
    }

    #[test]
    fn only_the_gate_touches_the_remote() {
        let mut h = Hand::new();
        // Kısa taşma, dışarıda bırakma ve geri dönme uzağa hiçbir şey göndermez.
        h.at(0, true, 1400, 600);
        assert_eq!(h.at(40, true, 1530, 600), Act::None);
        assert_eq!(h.at(40, true, 1450, 600), Act::None);
        assert_eq!(h.at(40, false, 1450, 600), Act::None);
        let g = h.open();
        assert!(!util::contains(&g, 1530, 600) && g.left >= SURFACE.right);
        assert_eq!(h.at(40, true, 1450, 600), Act::Shut);
        assert_eq!(h.at(40, false, 1450, 600), Act::None);
        h.open();
        assert_eq!(h.at(40, false, 1530, 600), Act::Shut);
        // Dışarıda başlayan basış (başka uygulamanın sürüklemesi) sayılmaz.
        assert_eq!(h.at(40, true, 1600, 600), Act::None);
        assert_eq!(h.at(500, true, 1450, 600), Act::None);
        assert_eq!(h.at(500, true, 1600, 600), Act::None);
    }

    #[test]
    fn files_go_where_the_button_is_released() {
        let mut h = Hand::new();
        let g = h.open();
        let (x, y) = ((g.left + g.right) / 2, (g.top + g.bottom) / 2);
        // Ctrl basılıyken uzağa tuş gitmez (Ctrl+Esc Başlat'ı açardı).
        h.ctrl = true;
        assert_eq!(h.at(40, true, x, y), Act::None);
        assert_eq!(h.at(400, true, x, y), Act::None);
        h.ctrl = false;
        assert_eq!(h.at(40, true, x, y), Act::None);
        assert_eq!(h.at(260, true, x, y), Act::Cancel);
        h.ctrl = true;
        assert_eq!(h.at(240, true, x, y), Act::None);
        h.ctrl = false;
        assert_eq!(h.at(40, true, x, y), Act::Copy);
        assert_eq!(h.at(40, true, 200, 200), Act::Follow);
        // Dosyalar geç gelirse bırakılan yer unutulmaz.
        assert_eq!(h.at(40, false, 150, 180), Act::Shut);
        h.files = true;
        assert_eq!(h.at(900, false, 900, 50), Act::Drop(150, 180));
        assert_eq!(h.at(40, false, 900, 50), Act::None);
    }

    #[test]
    fn giving_up_and_going_back() {
        let mut h = Hand::new();
        let take = |h: &mut Hand| {
            let g = h.open();
            h.at(40, true, g.left + 5, g.top + 5);
            assert_eq!(h.at(260, true, g.left + 5, g.top + 5), Act::Cancel);
            assert_eq!(h.at(210, true, g.left + 5, g.top + 5), Act::Copy);
        };
        take(&mut h);
        assert_eq!(h.at(40, false, 800, 600), Act::Quit);
        take(&mut h);
        assert_eq!(h.at(9000, true, 100, 100), Act::Follow);
        assert_eq!(h.at(40, false, 100, 100), Act::Shut);
        assert_eq!(h.at(7000, false, 100, 100), Act::Fail);
        // Dosya elde tutulurken süre dolmaz.
        take(&mut h);
        h.files = true;
        assert_eq!(h.at(20_000, true, 100, 100), Act::Follow);
        assert_eq!(h.at(40, false, 100, 100), Act::Drop(100, 100));
    }

    #[test]
    fn the_gate_stays_on_the_monitor() {
        for at in [(390, 600), (1530, 600), (900, 280), (900, 1020)] {
            for s in [1.0, 2.0] {
                let g = gate(&SURFACE, &ROOM, at, s);
                assert!(g.left >= 0 && g.top >= 0 && g.right <= 1920 && g.bottom <= 1080, "{at:?} {s}");
            }
        }
    }

    /// Kabuk'un bırakma hedefi dosyayı klasöre gerçekten kopyalar (pano ve fare kullanılmaz).
    #[test]
    fn the_shell_copies_into_the_folder() {
        let root = std::env::temp_dir().join(format!("ayna-birak-{}", std::process::id()));
        let (from, to) = (root.join("uzak"), root.join("burası"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("ödev.txt"), "içerik").unwrap();
        let (file, dir) = (from.join("ödev.txt"), to.clone());
        std::thread::spawn(move || unsafe {
            OleInitialize(None).unwrap();
            let data = dragout::data_object(&[file]).unwrap();
            give(&data, &dir, POINT::default()).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while !dir.join("ödev.txt").exists() && Instant::now() < until {
                dragout::pump(Duration::from_millis(20));
            }
            drop(data);
            OleUninitialize();
        })
        .join()
        .unwrap();
        assert_eq!(std::fs::read_to_string(to.join("ödev.txt")).unwrap(), "içerik");
        assert!(from.join("ödev.txt").exists(), "taşınmamalı");
        let _ = std::fs::remove_dir_all(root);
    }
}
