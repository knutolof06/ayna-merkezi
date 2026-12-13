//! Mac görüntüsünün çözülüp pencereye çizilmesi: UxPlay paketindeki GStreamer kütüphaneleri çalışma
//! anında yüklenir (`bin\uxplay`). Hat: appsrc (H.264 Annex-B, erişim birimi başına) → h264parse →
//! d3d11h264dec (donanım çözücü) → d3d11videosink (verilen pencerenin içine çizer). Mac büyük ve hızlı
//! görüntüyü (4K) HEVC ile gönderir: o zaman hat h265parse → d3d11h265dec olur.
//!
//! Gecikme: çözücü `compliance=flexible` ile kareyi DPB'de bekletmeden hemen verir (akışta B-kare
//! yok; Mac ekranı yalnız değişince kare gönderdiği için bekletilen kare bir sonraki değişikliğe
//! dek ekrana çıkmazdı), çizici saate göre beklemez (`sync=false`).

use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;

use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH};

use crate::util;

type Ptr = *mut c_void;

#[allow(clippy::type_complexity)]
struct Api {
    parse_launch: unsafe extern "C" fn(*const c_char, *mut Ptr) -> Ptr,
    bin_get_by_name: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    set_state: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    unref: unsafe extern "C" fn(Ptr),
    buffer_new_allocate: unsafe extern "C" fn(Ptr, usize, Ptr) -> Ptr,
    buffer_fill: unsafe extern "C" fn(Ptr, usize, *const c_void, usize) -> usize,
    push_buffer: unsafe extern "C" fn(Ptr, Ptr) -> c_int,
    set_window_handle: unsafe extern "C" fn(Ptr, usize),
    get_bus: unsafe extern "C" fn(Ptr) -> Ptr,
    pop_filtered: unsafe extern "C" fn(Ptr, c_int) -> Ptr,
    message_unref: unsafe extern "C" fn(Ptr),
    factory_find: unsafe extern "C" fn(*const c_char) -> Ptr,
}

// İşlev işaretçileri iş parçacığından bağımsızdır.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Option<Api>> = OnceLock::new();

const GST_STATE_NULL: c_int = 1;
const GST_STATE_PLAYING: c_int = 4;
const GST_FLOW_OK: c_int = 0;
const GST_MESSAGE_ERROR: c_int = 2;

fn api() -> Option<&'static Api> {
    API.get_or_init(|| unsafe { load() }).as_ref()
}

/// GStreamer yüklenebiliyor mu (Mac görüntüsü gösterilebilir mi)?
pub fn available() -> bool {
    api().is_some()
}

unsafe fn load() -> Option<Api> {
    let dir = crate::uxplay::short_path(&util::find_uxplay_dir()?);
    let dir_s = dir.to_string_lossy().to_string();
    // Eklentiler bağımlı DLL'leri PATH'te arar; UxPlay'in kendi kaydı bozulmasın diye ayrı kayıt.
    let path = std::env::var("PATH").unwrap_or_default();
    if !path.split(';').any(|p| p.eq_ignore_ascii_case(&dir_s)) {
        std::env::set_var("PATH", format!("{dir_s};{path}"));
    }
    std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", dir.join("lib").join("gstreamer-1.0"));
    std::env::set_var("GST_PLUGIN_PATH_1_0", "");
    std::env::set_var("GST_REGISTRY_1_0", std::env::temp_dir().join("iPhoneAyna-gst.bin"));

    let open = |name: &str| -> Option<HMODULE> {
        let p = util::wide(&dir.join(name).to_string_lossy());
        LoadLibraryExW(PCWSTR(p.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH).ok()
    };
    let (core, app, video) = (open("libgstreamer-1.0-0.dll")?, open("libgstapp-1.0-0.dll")?, open("libgstvideo-1.0-0.dll")?);
    let sym = |m: HMODULE, name: &str| -> Option<unsafe extern "system" fn() -> isize> {
        let c = CString::new(name).ok()?;
        GetProcAddress(m, PCSTR(c.as_ptr() as *const u8))
    };
    macro_rules! f {
        ($m:expr, $name:expr) => {
            std::mem::transmute(sym($m, $name)?)
        };
    }
    let init: unsafe extern "C" fn(*mut c_int, *mut c_void) = f!(core, "gst_init");
    let api = Api {
        parse_launch: f!(core, "gst_parse_launch"),
        bin_get_by_name: f!(core, "gst_bin_get_by_name"),
        set_state: f!(core, "gst_element_set_state"),
        unref: f!(core, "gst_object_unref"),
        buffer_new_allocate: f!(core, "gst_buffer_new_allocate"),
        buffer_fill: f!(core, "gst_buffer_fill"),
        push_buffer: f!(app, "gst_app_src_push_buffer"),
        set_window_handle: f!(video, "gst_video_overlay_set_window_handle"),
        get_bus: f!(core, "gst_element_get_bus"),
        pop_filtered: f!(core, "gst_bus_pop_filtered"),
        message_unref: f!(core, "gst_mini_object_unref"),
        factory_find: f!(core, "gst_element_factory_find"),
    };
    init(std::ptr::null_mut(), std::ptr::null_mut());
    // Kütüphaneler süreç boyunca açık kalır (GStreamer kapanışta boşaltılmayı desteklemiyor).
    Some(api)
}

/// HEVC hattının çalışırken verdiği hata sayısı. İkincisinde uygulama kapanana dek HEVC istenmez: çözücü
/// var görünüp çalışmıyorsa (sürücü) görüntü H.264 ile sürer.
static HEVC_ERRORS: AtomicU32 = AtomicU32::new(0);

/// Bu bilgisayar HEVC çözebiliyor mu (ayrıştırıcı var mı, ekran kartı donanımla çözüyor mu, hat çalışıyor mu).
pub fn hevc_available() -> bool {
    static HEVC: OnceLock<bool> = OnceLock::new();
    HEVC_ERRORS.load(Ordering::Relaxed) < 2 && *HEVC.get_or_init(|| {
        let Some(api) = api() else { return false };
        ["h265parse", "d3d11h265dec"].iter().all(|name| unsafe {
            let name = CString::new(*name).unwrap();
            let factory = (api.factory_find)(name.as_ptr());
            if !factory.is_null() {
                (api.unref)(factory);
            }
            !factory.is_null()
        })
    })
}

/// appsrc'nin türü ve çözücüye dek olan bölüm.
fn chain(hevc: bool) -> &'static str {
    if hevc {
        // Akışta B-kare yok ve SPS bunu bildirir: çözücü kareyi bekletmez.
        "caps=video/x-h265,stream-format=byte-stream,alignment=au ! h265parse ! d3d11h265dec"
    } else {
        "caps=video/x-h264,stream-format=byte-stream,alignment=au ! h264parse ! d3d11h264dec compliance=flexible"
    }
}

unsafe fn push_to(api: &Api, src: Ptr, data: &[u8]) -> bool {
    let buf = (api.buffer_new_allocate)(std::ptr::null_mut(), data.len(), std::ptr::null_mut());
    if buf.is_null() {
        return false;
    }
    (api.buffer_fill)(buf, 0, data.as_ptr() as *const c_void, data.len());
    // Tampon sahipliği appsrc'ye geçer.
    (api.push_buffer)(src, buf) == GST_FLOW_OK
}

/// Bir pencereye çizen H.264 ya da HEVC oynatıcısı.
pub struct Player {
    pipeline: Ptr,
    src: Ptr,
    hevc: bool,
    /// Akışın kodeği değişti: bu hat çözemez, yenisi kurulmalı.
    stale: AtomicBool,
}

// GStreamer nesneleri iş parçacığı güvenli; ağ iş parçacığı kareleri doğrudan iter.
unsafe impl Send for Player {}
unsafe impl Sync for Player {}

impl Player {
    /// `hevc`: akış HEVC mi. Yanlışsa öbür kodeğin ilk karesi atlanır ve `failed` true olur: pencere doğrusunu kurar.
    pub fn new(hwnd: HWND, hevc: bool) -> Option<Player> {
        let api = api()?;
        let desc = CString::new(format!(
            "appsrc name=src is-live=true do-timestamp=true format=time {} ! d3d11videosink name=sink sync=false",
            chain(hevc)
        ))
        .ok()?;
        unsafe {
            let mut err: Ptr = std::ptr::null_mut();
            let pipeline = (api.parse_launch)(desc.as_ptr(), &mut err);
            if pipeline.is_null() {
                util::log("Mac görüntü hattı kurulamadı (GStreamer).");
                return None;
            }
            let name = |s: &str| CString::new(s).unwrap();
            let sink = (api.bin_get_by_name)(pipeline, name("sink").as_ptr());
            let src = (api.bin_get_by_name)(pipeline, name("src").as_ptr());
            if sink.is_null() || src.is_null() {
                (api.unref)(pipeline);
                return None;
            }
            (api.set_window_handle)(sink, hwnd.0 as usize);
            (api.unref)(sink);
            (api.set_state)(pipeline, GST_STATE_PLAYING);
            Some(Player { pipeline, src, hevc, stale: AtomicBool::new(false) })
        }
    }

    /// Hat hata verip durdu mu (ekran kartı sıfırlandı, sürücü güncellendi): yenisi kurulmalı.
    pub fn failed(&self) -> bool {
        if self.stale.load(Ordering::Relaxed) {
            return true;
        }
        let Some(api) = api() else { return false };
        unsafe {
            let bus = (api.get_bus)(self.pipeline);
            if bus.is_null() {
                return false;
            }
            let message = (api.pop_filtered)(bus, GST_MESSAGE_ERROR);
            (api.unref)(bus);
            if message.is_null() {
                return false;
            }
            (api.message_unref)(message);
            if self.hevc {
                HEVC_ERRORS.fetch_add(1, Ordering::Relaxed);
            }
            true
        }
    }

    pub fn is_hevc(&self) -> bool {
        self.hevc
    }

    /// Bir erişim birimi (Annex-B) iter. Kodek bu hattınkinden farklıysa kare atlanır.
    pub fn push(&self, data: &[u8], hevc: bool) -> bool {
        if hevc != self.hevc {
            if !self.stale.swap(true, Ordering::Relaxed) {
                util::log(if hevc { "Görüntü HEVC'ye geçti; hat yeniden kurulacak." } else { "Görüntü H.264'e geçti; hat yeniden kurulacak." });
            }
            return false;
        }
        let Some(api) = api() else { return false };
        unsafe { push_to(api, self.src, data) }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Some(api) = api() {
            unsafe {
                (api.set_state)(self.pipeline, GST_STATE_NULL);
                (api.unref)(self.src);
                (api.unref)(self.pipeline);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Elle: `AYNA_BIN` ([u32 uzunluk][u8 anahtar][Annex-B] kayıtları; `AYNA_HEVC` varsa HEVC) donanımla
    /// çözülür. Önce kare kare (her kare bir sonraki verilmeden çıkıyor mu, kaç ms), sonra toplu (kare/sn).
    #[test]
    #[ignore]
    fn decodes_a_stream() {
        let api = api().expect("GStreamer bulunamadı");
        let hevc = std::env::var("AYNA_HEVC").is_ok();
        assert!(!hevc || hevc_available(), "HEVC çözücü yok");
        let bin = std::fs::read(std::env::var("AYNA_BIN").unwrap()).unwrap();
        let mut frames = Vec::new();
        let mut i = 0;
        while i + 5 <= bin.len() {
            let n = u32::from_le_bytes(bin[i..i + 4].try_into().unwrap()) as usize;
            if i + 5 + n > bin.len() {
                break;
            }
            frames.push(&bin[i + 5..i + 5 + n]);
            i += 5 + n;
        }
        let name = |s: &str| CString::new(s).unwrap();
        unsafe {
            let dir = crate::uxplay::short_path(&util::find_uxplay_dir().unwrap());
            let p = util::wide(&dir.join("libgstapp-1.0-0.dll").to_string_lossy());
            let app = LoadLibraryExW(PCWSTR(p.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH).unwrap();
            let pull: unsafe extern "C" fn(Ptr, u64) -> Ptr =
                std::mem::transmute(GetProcAddress(app, PCSTR(b"gst_app_sink_try_pull_sample\0".as_ptr())).unwrap());
            for batch in [false, true] {
                let desc = name(&format!("appsrc name=src is-live=true do-timestamp=true format=time {} ! appsink name=sink sync=false", chain(hevc)));
                let mut err: Ptr = std::ptr::null_mut();
                let pipeline = (api.parse_launch)(desc.as_ptr(), &mut err);
                assert!(!pipeline.is_null());
                let src = (api.bin_get_by_name)(pipeline, name("src").as_ptr());
                let sink = (api.bin_get_by_name)(pipeline, name("sink").as_ptr());
                (api.set_state)(pipeline, GST_STATE_PLAYING);
                let began = Instant::now();
                let (mut out, mut late, mut slowest) = (0, 0, Duration::ZERO);
                if batch {
                    for f in &frames {
                        assert!(push_to(api, src, f));
                    }
                    while out < frames.len() {
                        let s = pull(sink, 2_000_000_000);
                        if s.is_null() {
                            break;
                        }
                        (api.message_unref)(s);
                        out += 1;
                    }
                } else {
                    for f in &frames {
                        let at = Instant::now();
                        assert!(push_to(api, src, f));
                        let s = pull(sink, 300_000_000);
                        if s.is_null() {
                            late += 1;
                            continue;
                        }
                        (api.message_unref)(s);
                        out += 1;
                        slowest = slowest.max(at.elapsed());
                    }
                }
                let secs = began.elapsed().as_secs_f64();
                println!(
                    "{}: {} kareden {} çıktı, {:.1} ms/kare ({:.0} kare/sn), bekletilen {late}, en yavaş {} ms",
                    if batch { "toplu" } else { "kare kare" },
                    frames.len(),
                    out,
                    secs * 1000.0 / out.max(1) as f64,
                    out as f64 / secs,
                    slowest.as_millis()
                );
                (api.set_state)(pipeline, GST_STATE_NULL);
                (api.unref)(src);
                (api.unref)(sink);
                (api.unref)(pipeline);
                assert_eq!(out, frames.len());
            }
        }
    }
}
