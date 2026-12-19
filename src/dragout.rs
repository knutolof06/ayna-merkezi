//! Mac'ten sürüklenip Mac penceresinin dışına çıkarılan dosyalar için Windows'ta gerçek bir
//! sürükle-bırak başlatır: kullanıcı fareyi bıraktığı yere (Masaüstü, Explorer klasörü, bir
//! uygulama) dosyalar kopyalanır. Veri nesnesini Kabuk üretir (SHCreateDataObject), biz yalnız
//! sürükleme kaynağını (IDropSource) sağlarız.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::core::{implement, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx, IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, CF_HDROP, DROPEFFECT,
    DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::Shell::{DragQueryFileW, ILFindLastID, SHCreateDataObject, SHDoDragDrop, SHParseDisplayName, HDROP};

use crate::util;

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}

/// Sürükleme sürüyor mu (bırakma Mac penceresine düşerse dosyalar geri gönderilmesin).
pub fn active() -> bool {
    ACTIVE.with(|a| a.get())
}

#[implement(IDropSource)]
struct Source;

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> windows::core::HRESULT {
        if escape.as_bool() || keys.0 & (MK_RBUTTON.0 | MK_MBUTTON.0) != 0 {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> windows::core::HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Kabuk öğe kimliği; bırakılınca serbest kalır.
struct Pidl(*mut ITEMIDLIST);

impl Drop for Pidl {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CoTaskMemFree(Some(self.0 as *const _)) };
        }
    }
}

fn pidl(path: &Path) -> Option<Pidl> {
    let w = util::wide(&path.to_string_lossy());
    let mut p: *mut ITEMIDLIST = std::ptr::null_mut();
    unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None::<&IBindCtx>, &mut p, 0, None).ok()? };
    (!p.is_null()).then_some(Pidl(p))
}

/// Aynı klasördeki öğelerin Kabuk veri nesnesi.
pub fn data_object(items: &[PathBuf]) -> Option<IDataObject> {
    let folder = pidl(items.first()?.parent()?)?;
    let abs: Vec<Pidl> = items.iter().filter_map(|p| pidl(p)).collect();
    if abs.is_empty() {
        return None;
    }
    unsafe {
        let children: Vec<*const ITEMIDLIST> = abs.iter().map(|p| ILFindLastID(p.0) as *const ITEMIDLIST).collect();
        SHCreateDataObject(Some(folder.0), Some(&children), None::<&IDataObject>).ok()
    }
}

/// Aynı klasördeki öğeleri sürükler; fare bırakılınca döner. Bırakıldıysa (iptal değil) true. Kabuk
/// sürükleme görüntüsünü (simge ve ad) kendisi çizer.
pub fn drag(hwnd: HWND, items: &[PathBuf]) -> bool {
    let Some(data) = data_object(items) else { return false };
    unsafe {
        let source: IDropSource = Source.into();
        ACTIVE.with(|a| a.set(true));
        let result = SHDoDragDrop(hwnd, &data, &source, DROPEFFECT_COPY);
        ACTIVE.with(|a| a.set(false));
        result.is_ok_and(|e| e != DROPEFFECT_NONE)
    }
}

// ---------------------------------------------------------------------------------------------
// Windows'tan Mac penceresine bırakma (OLE hedefi): sürüklenirken Mac'te dosyanın simgesi ve adı
// gösterilir; Windows kendi sürükleme görüntüsünü çizmez (aynı şey iki kez görünmesin).

/// Bırakma hedefinin sahibi: ekranın modülü. Konumlar ekran koordinatıdır.
#[derive(Clone, Copy)]
pub struct Sink {
    /// (pencere, x, y, öğe sayısı, ilki klasör mü, ilkinin adı, yeni mi girdi) → buraya bırakılabilir mi.
    pub hover: fn(HWND, i32, i32, usize, bool, &str, bool) -> bool,
    pub leave: fn(HWND),
    pub drop: fn(HWND, i32, i32, Vec<PathBuf>) -> bool,
}

#[implement(IDropTarget)]
struct Target {
    hwnd: HWND,
    sink: Sink,
    paths: RefCell<Vec<PathBuf>>,
    /// İlk öğenin adı ve klasör olup olmadığı: girişte bir kez okunur (her fare hareketinde dosya
    /// sistemine sorulmaz; ağ paylaşımında arayüz takılmasın).
    first: RefCell<(String, bool)>,
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Option<&IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        // Mac'ten gelen dosya yeniden Mac penceresine sürüklenirse kabul edilmez.
        let paths = if active() || !copy_allowed(effect) { Vec::new() } else { data.map(dropped_files).unwrap_or_default() };
        let first = paths.first().map(|p| {
            (p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), p.is_dir())
        });
        let ok = match &first {
            Some((name, folder)) => (self.sink.hover)(self.hwnd, pt.x, pt.y, paths.len(), *folder, name, true),
            None => false,
        };
        *self.first.borrow_mut() = first.unwrap_or_default();
        *self.paths.borrow_mut() = if ok { paths } else { Vec::new() };
        set_effect(effect, ok);
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let count = self.paths.borrow().len();
        let (name, folder) = self.first.borrow().clone();
        let ok = count > 0 && copy_allowed(effect) && (self.sink.hover)(self.hwnd, pt.x, pt.y, count, folder, &name, false);
        set_effect(effect, ok);
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        if !std::mem::take(&mut *self.paths.borrow_mut()).is_empty() {
            (self.sink.leave)(self.hwnd);
        }
        Ok(())
    }

    fn Drop(&self, _data: Option<&IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let paths = std::mem::take(&mut *self.paths.borrow_mut());
        if paths.is_empty() {
            set_effect(effect, false);
            return Ok(());
        }
        (self.sink.leave)(self.hwnd);
        let ok = (self.sink.drop)(self.hwnd, pt.x, pt.y, paths);
        set_effect(effect, ok);
        Ok(())
    }
}

/// Kaynak kopyalamaya izin veriyor mu (yalnız taşıma/bağlantı veren kaynaktan kopya istenmez).
fn copy_allowed(effect: *mut DROPEFFECT) -> bool {
    !effect.is_null() && unsafe { (*effect).0 & DROPEFFECT_COPY.0 != 0 }
}

fn set_effect(effect: *mut DROPEFFECT, ok: bool) {
    if !effect.is_null() {
        unsafe { *effect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
    }
}

/// Sürüklenen veri nesnesindeki dosya yolları (CF_HDROP).
fn dropped_files(data: &IDataObject) -> Vec<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else { return Vec::new() };
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
        }
        ReleaseStgMedium(&mut medium);
        paths
    }
}

/// Pencereyi OLE bırakma hedefi yapar.
pub fn register_target(hwnd: HWND, sink: Sink) {
    register_on(hwnd, hwnd, sink);
}

/// `window`'u bırakma hedefi yapar; `sink` işlevleri `owner` ile çağrılır.
pub fn register_on(window: HWND, owner: HWND, sink: Sink) {
    let target: IDropTarget = Target { hwnd: owner, sink, paths: RefCell::new(Vec::new()), first: RefCell::new((String::new(), false)) }.into();
    if let Err(e) = unsafe { RegisterDragDrop(window, &target) } {
        util::log(&format!("Pencere bırakma hedefi olamadı: {e}"));
    }
}

// ---------------------------------------------------------------------------------------------
// Bu bilgisayarda başka bir uygulamadan sürüklenen dosyalar (`pcshare`: öbür bilgisayarın ekranında fare basılıyken
// pencereden çıkıldı). İmlecin altına bir an görünmez bir bırakma hedefi konur: dosya sürükleniyorsa Windows verisini
// ona kendisi gösterir. Sürüklenen bir şey yoksa hiçbir şey olmaz; kanca yok, hiçbir şey bırakılmaz ve değişmez.

const CATCH_CLASS: PCWSTR = windows::core::w!("iPhoneAyna.Yakala");
const CATCH_SIDE: i32 = 24;
/// Liste alındıktan sonra hedef bu kadar daha durur: o anda bırakılan fare dosyayı uzakta bir yere düşürmesin.
const CATCH_LINGER: Duration = Duration::from_millis(600);

#[implement(IDropTarget)]
struct Catcher {
    found: Rc<RefCell<Option<Vec<PathBuf>>>>,
    over: Rc<Cell<bool>>,
}

impl IDropTarget_Impl for Catcher_Impl {
    fn DragEnter(&self, data: Option<&IDataObject>, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        *self.found.borrow_mut() = Some(data.map(dropped_files).unwrap_or_default());
        set_effect(effect, false);
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        set_effect(effect, false);
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.over.set(true);
        Ok(())
    }

    fn Drop(&self, _data: Option<&IDataObject>, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.over.set(true);
        set_effect(effect, false);
        Ok(())
    }
}

unsafe extern "system" fn catch_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// İmlecin altında sürüklenen dosyaların yolları `found`'a verilir (en geç `wait` sonra ya da sol düğme bırakılınca;
/// yoksa boş). Çağıran iş
/// parçacığı bu işe ayrılmış olmalı.
pub fn catch(wait: Duration, found: impl FnOnce(Vec<PathBuf>)) {
    unsafe {
        if OleInitialize(None).is_err() {
            return found(Vec::new());
        }
        let paths = Rc::new(RefCell::new(None));
        let over = Rc::new(Cell::new(false));
        let instance: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(catch_proc), hInstance: instance, lpszClassName: CATCH_CLASS, ..Default::default() };
        RegisterClassExW(&wc);
        let style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = CreateWindowExW(style, CATCH_CLASS, PCWSTR::null(), WS_POPUP, 0, 0, CATCH_SIDE, CATCH_SIDE, HWND::default(), HMENU::default(), instance, None);
        if let Ok(hwnd) = window {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
            let target: IDropTarget = Catcher { found: paths.clone(), over: over.clone() }.into();
            if RegisterDragDrop(hwnd, &target).is_ok() {
                let began = Instant::now();
                while paths.borrow().is_none() && began.elapsed() < wait && GetAsyncKeyState(0x01) < 0 {
                    // İmleç yürüdükçe altında kalır.
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
                    let _ = SetWindowPos(hwnd, HWND_TOPMOST, pt.x - CATCH_SIDE / 2, pt.y - CATCH_SIDE / 2, 0, 0, flags);
                    pump(Duration::from_millis(10));
                }
            }
            let list = paths.borrow_mut().take().unwrap_or_default();
            let caught = !list.is_empty();
            found(list);
            let began = Instant::now();
            while caught && !over.get() && began.elapsed() < CATCH_LINGER {
                pump(Duration::from_millis(10));
            }
            let _ = RevokeDragDrop(hwnd);
            let _ = DestroyWindow(hwnd);
        } else {
            found(Vec::new());
        }
        OleUninitialize();
    }
}

/// İletileri işleyerek en çok `wait` bekler.
pub unsafe fn pump(wait: Duration) {
    MsgWaitForMultipleObjects(None, false, wait.as_millis() as u32, QS_ALLINPUT);
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gerçek sürükleme yapılmaz: Kabuk'un veri nesnesi hedefe doğrudan verilir.
    #[test]
    fn the_catcher_reads_files_and_accepts_nothing() {
        unsafe {
            let _ = OleInitialize(None);
        }
        let dir = std::env::temp_dir().join(format!("ayna-yakala-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ödev (1).txt");
        std::fs::write(&file, "x").unwrap();
        let (folder, item) = (pidl(&dir).unwrap(), pidl(&file).unwrap());
        let found = Rc::new(RefCell::new(None));
        let over = Rc::new(Cell::new(false));
        let target: IDropTarget = Catcher { found: found.clone(), over: over.clone() }.into();
        unsafe {
            let children = [ILFindLastID(item.0) as *const ITEMIDLIST];
            let data: IDataObject = SHCreateDataObject(Some(folder.0), Some(&children), None::<&IDataObject>).unwrap();
            let mut effect = DROPEFFECT_COPY;
            target.DragEnter(&data, MK_LBUTTON, POINTL::default(), &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            // Geçici klasörün yolu kısa adla (RUNNER~1) gelebilir, Kabuk uzununu verir: aynı dosya mı diye bakılır.
            let real = |p: &PathBuf| std::fs::canonicalize(p).unwrap();
            let got = found.borrow_mut().take().unwrap();
            assert_eq!(got.iter().map(real).collect::<Vec<_>>(), [real(&file)]);
            effect = DROPEFFECT_COPY;
            target.Drop(&data, MK_LBUTTON, POINTL::default(), &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
        }
        assert!(over.get());
        let _ = std::fs::remove_dir_all(dir);
    }
}
