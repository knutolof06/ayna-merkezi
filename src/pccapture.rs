//! Windows ekranını yakalayıp H.264'e sıkıştırma ve fare/klavye girdisi verme: başka bir bilgisayardan bu
//! PC'yi görüp yönetmenin sunucu tarafı (Mac ajanındaki ScreenCaptureKit + VideoToolbox'ın karşılığı).
//!
//! Hat GPU'da kalır: DXGI Masaüstü Çoğaltma ekranı BGRA doku olarak verir → ID3D11VideoProcessor tek geçişte
//! ölçekler ve NV12'ye çevirir → Media Foundation donanım H.264 kodlayıcısı aynı aygıttaki dokuyu okur.
//! Belleğe kopya yalnız yazılım kodlayıcıya düşülünce olur.
//!
//! İmleç görüntüye çizilmez (istemci kendi imlecini çizer); şekli ve konumu `Capture::pointer` ile ayrı alınır.

#![allow(dead_code)]

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{Error, Interface, Result, VARIANT};
use windows::Win32::Foundation::{BOOL, E_ACCESSDENIED, E_FAIL, E_INVALIDARG, E_NOTIMPL, HMODULE, LUID, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, XBUTTON1, XBUTTON2,
};

/// 100 ns birimleri.
const SECOND: i64 = 10_000_000;
/// Kullanılmayan yüzeyler bundan fazla tutulmaz (çağıran kareleri saklarsa yenisi açılır).
const POOL: usize = 4;
/// Kodlayıcının bir kareyi vermesi için beklenen en uzun süre.
const ENCODE_WAIT: Duration = Duration::from_millis(250);

// ---------------------------------------------------------------------------------------------------------
// Monitörler

/// Masaüstüne bağlı bir monitör. Liste sırası `Capture::new`'in sırasıdır; birincil monitör hep ilk sıradadır.
#[derive(Clone, Debug)]
pub struct Monitor {
    pub name: String,
    /// Sanal masaüstündeki yeri, fiziksel piksel.
    pub rect: RECT,
    pub primary: bool,
    /// Monitörü süren ekran kartı.
    pub adapter: String,
}

struct Found {
    adapter: IDXGIAdapter1,
    output: IDXGIOutput1,
    info: Monitor,
}

fn wide_str(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

unsafe fn outputs() -> Result<Vec<Found>> {
    let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
    let mut list = Vec::new();
    let mut a = 0;
    while let Ok(adapter) = factory.EnumAdapters1(a) {
        a += 1;
        let name = wide_str(&adapter.GetDesc1()?.Description);
        let mut o = 0;
        while let Ok(output) = adapter.EnumOutputs(o) {
            o += 1;
            let desc = output.GetDesc()?;
            if !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            let Ok(output) = output.cast::<IDXGIOutput1>() else { continue };
            let r = desc.DesktopCoordinates;
            list.push(Found {
                adapter: adapter.clone(),
                output,
                // Birincil monitörün sol üst köşesi sanal masaüstünün başlangıcıdır.
                info: Monitor { name: wide_str(&desc.DeviceName), rect: r, primary: r.left == 0 && r.top == 0, adapter: name.clone() },
            });
        }
    }
    list.sort_by_key(|f| !f.info.primary);
    Ok(list)
}

/// Masaüstüne bağlı monitörler; ilki birincil.
pub fn monitors() -> Result<Vec<Monitor>> {
    unsafe { Ok(outputs()?.into_iter().map(|f| f.info).collect()) }
}

// ---------------------------------------------------------------------------------------------------------
// Yakalama

/// Kodlanmaya hazır kare: GPU'daki NV12 doku. Çoğaltılabilir (aynı kare ekran durgunken yeniden kodlanabilir);
/// tutulduğu sürece yüzeyi yeni karelere verilmez.
#[derive(Clone)]
pub struct Frame {
    surface: Arc<Surface>,
    width: u32,
    height: u32,
    /// Ekranın değiştiği an.
    pub at: Instant,
}

impl Frame {
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.surface.texture
    }
}

struct Surface {
    texture: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
}

/// İmleç: konum her harekette, şekil yalnız değişince gelir.
#[derive(Clone, Default)]
pub struct Pointer {
    /// Şeklin sol üst köşesi, monitörün sol üstüne göre fiziksel piksel (`monitor_size` ölçeği; sıcak nokta şeklin içindedir).
    pub x: i32,
    pub y: i32,
    /// İmleç bu monitörde ve görünür mü.
    pub visible: bool,
    pub shape: Option<Arc<PointerShape>>,
    /// Şekil her değiştiğinde artar (istemciye yalnız değişince gönderilsin diye).
    pub serial: u32,
}

/// İmleç resmi: düz (premultiplied olmayan) BGRA, satır başına `width * 4` bayt.
pub struct PointerShape {
    pub width: u32,
    pub height: u32,
    pub hot_x: i32,
    pub hot_y: i32,
    pub bgra: Vec<u8>,
}

/// Bir monitörü DXGI Masaüstü Çoğaltma ile yakalar; ölçekleme ve NV12 dönüşümü GPU'da.
pub struct Capture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    video: ID3D11VideoDevice,
    vcontext: ID3D11VideoContext,
    /// Monitör yakalanmıyorsa (`Scaler`) yok.
    output: Option<IDXGIOutput1>,
    rect: RECT,
    /// Monitörün fiziksel piksel boyutu (çoğaltmanın kipi; DPI'ya duyarsız süreçte `rect` ölçeklenmiş gelir).
    mode: (u32, u32),
    max_edge: Option<u32>,
    /// Çıkış boyutu sabitse (kayıt dosyası tek boyutludur).
    fixed: Option<(u32, u32)>,
    dup: Option<IDXGIOutputDuplication>,
    conv: Option<Converter>,
    pointer: Pointer,
    /// Çoğaltma dokusuna doğrudan görünüm açılamıyorsa (sürücüye bağlı) önce kendi dokumuza kopyalanır.
    copy_input: bool,
}

/// Giriş/çıkış boyutuna bağlı dönüştürücü; boyut değişince yeniden kurulur.
struct Converter {
    input: (u32, u32),
    output: (u32, u32),
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    pool: Vec<Arc<Surface>>,
    copy: Option<ID3D11Texture2D>,
}

/// Monitör boyutundan kodlanacak boyut: en uzun kenar `max_edge`'i geçmez, en-boy oranı korunur, NV12 için çift.
fn scaled(w: u32, h: u32, max_edge: Option<u32>) -> (u32, u32) {
    let long = w.max(h).max(1) as u64;
    let (w, h) = match max_edge {
        Some(m) if long > m as u64 => ((w as u64 * m as u64 / long) as u32, (h as u64 * m as u64 / long) as u32),
        _ => (w, h),
    };
    (w.max(2) & !1, h.max(2) & !1)
}

/// Monitörden bağımsız doku dönüştürücü (pencere yakalama): BGRA → ölçek → NV12, ya da belleğe okuma.
pub struct Scaler(Capture);

impl Scaler {
    pub fn new(max_edge: Option<u32>) -> Result<Scaler> {
        unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            let context = context.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(BOOL::from(true));
            Ok(Scaler(Capture {
                video: device.cast()?,
                vcontext: context.cast()?,
                device,
                context,
                output: None,
                rect: RECT::default(),
                mode: (0, 0),
                max_edge,
                fixed: None,
                dup: None,
                conv: None,
                pointer: Pointer::default(),
                copy_input: false,
            }))
        }
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.0.device
    }

    /// Kodlanacak kare. İlk karenin boyutu sonrakiler için de geçerlidir.
    pub fn scale(&mut self, texture: &ID3D11Texture2D) -> Result<Frame> {
        let frame = unsafe { self.0.convert(texture)? };
        self.0.fixed.get_or_insert(frame.size());
        Ok(frame)
    }

    /// Dokunun pikselleri: en, boy, BGRA.
    pub unsafe fn read(&self, texture: &ID3D11Texture2D) -> Result<(u32, u32, Vec<u8>)> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut d);
        let staging = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, MiscFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..d };
        let mut copy = None;
        self.0.device.CreateTexture2D(&staging, None, Some(&mut copy))?;
        let copy = copy.ok_or_else(|| Error::from_hresult(E_FAIL))?;
        self.0.context.CopyResource(&copy, texture);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        self.0.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let row = d.Width as usize * 4;
        let mut out = Vec::with_capacity(row * d.Height as usize);
        for y in 0..d.Height as usize {
            out.extend_from_slice(std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize), row));
        }
        self.0.context.Unmap(&copy, 0);
        Ok((d.Width, d.Height, out))
    }
}

impl Capture {
    /// `monitor_index`: `monitors()` sırası (0 birincil). `max_edge`: kodlanacak görüntünün en uzun kenarı
    /// (ör. 1920); `None` ise monitörün kendi boyutu.
    pub fn new(monitor_index: usize, max_edge: Option<u32>) -> Result<Capture> {
        unsafe {
            let found = outputs()?
                .into_iter()
                .nth(monitor_index)
                .ok_or_else(|| Error::new(DXGI_ERROR_NOT_FOUND, "monitör yok"))?;
            // Çoğaltma yalnız monitörü süren kartın aygıtıyla çalışır (karma grafikli dizüstünde iki kart var).
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                &found.adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            let context = context.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            // Kodlayıcı aygıtı kendi iş parçacıklarından kullanır.
            let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(BOOL::from(true));
            let mut c = Capture {
                video: device.cast()?,
                vcontext: context.cast()?,
                device,
                context,
                output: Some(found.output),
                rect: found.info.rect,
                mode: (0, 0),
                max_edge,
                fixed: None,
                dup: None,
                conv: None,
                pointer: Pointer::default(),
                copy_input: false,
            };
            if !c.reopen()? {
                return Err(Error::new(E_ACCESSDENIED, "ekran şu an yakalanamıyor (güvenli masaüstü?)"));
            }
            Ok(c)
        }
    }

    /// Kodlayıcı bu aygıtla kurulmalı ki kareler GPU'dan çıkmasın.
    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// Monitörün sanal masaüstündeki yeri (girdi enjeksiyonu için).
    pub fn monitor_rect(&self) -> RECT {
        self.rect
    }

    /// Monitörün fiziksel piksel boyutu; `Pointer` konumu bu ölçektedir.
    pub fn monitor_size(&self) -> (u32, u32) {
        self.mode
    }

    /// Kodlanacak kare boyutu (çözünürlük değişince değişir; kodlayıcı yeniden kurulmalı).
    pub fn size(&self) -> (u32, u32) {
        scaled(self.mode.0, self.mode.1, self.max_edge)
    }

    pub fn pointer(&self) -> &Pointer {
        &self.pointer
    }

    /// Çoğaltmayı (yeniden) kurar. Geçici olarak olmuyorsa (güvenli masaüstü, kip değişimi) false.
    unsafe fn reopen(&mut self) -> Result<bool> {
        self.dup = None;
        let Some(output) = &self.output else { return Ok(false) };
        match output.DuplicateOutput(&self.device) {
            Ok(d) => {
                self.rect = output.GetDesc()?.DesktopCoordinates;
                let m = d.GetDesc().ModeDesc;
                self.mode = (m.Width, m.Height);
                self.dup = Some(d);
                Ok(true)
            }
            Err(e)
                if [E_ACCESSDENIED, DXGI_ERROR_UNSUPPORTED, DXGI_ERROR_SESSION_DISCONNECTED, DXGI_ERROR_NOT_CURRENTLY_AVAILABLE]
                    .contains(&e.code()) =>
            {
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// Bir sonraki ekran görüntüsü. Ekran `timeout_ms` içinde değişmediyse (ya da yalnız imleç oynadıysa) None.
    /// Kip/çözünürlük değişiminde ve güvenli masaüstünden dönüşte çoğaltma kendiliğinden yeniden kurulur.
    pub fn next_frame(&mut self, timeout_ms: u32) -> Result<Option<Frame>> {
        unsafe {
            if self.dup.is_none() && !self.reopen()? {
                // Döngü boşa dönmesin.
                std::thread::sleep(Duration::from_millis(timeout_ms.min(100) as u64));
                return Ok(None);
            }
            let Some(dup) = self.dup.clone() else { return Ok(None) };
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource = None;
            match dup.AcquireNextFrame(timeout_ms, &mut info, &mut resource) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    self.dup = None;
                    return Ok(None);
                }
                Err(e) => return Err(e),
            }
            let r = self.take(&dup, &info, resource);
            let _ = dup.ReleaseFrame();
            r
        }
    }

    unsafe fn take(&mut self, dup: &IDXGIOutputDuplication, info: &DXGI_OUTDUPL_FRAME_INFO, resource: Option<IDXGIResource>) -> Result<Option<Frame>> {
        if info.LastMouseUpdateTime != 0 {
            let p = info.PointerPosition;
            self.pointer.x = p.Position.x;
            self.pointer.y = p.Position.y;
            self.pointer.visible = p.Visible.as_bool();
        }
        if info.PointerShapeBufferSize > 0 {
            let mut buf = vec![0u8; info.PointerShapeBufferSize as usize];
            let (mut need, mut shape) = (0, DXGI_OUTDUPL_POINTER_SHAPE_INFO::default());
            if dup.GetFramePointerShape(buf.len() as u32, buf.as_mut_ptr().cast(), &mut need, &mut shape).is_ok() {
                if let Some((height, bgra)) = shape_to_bgra(shape.Type, shape.Width, shape.Height, shape.Pitch, &buf) {
                    self.pointer.shape = Some(Arc::new(PointerShape {
                        width: shape.Width,
                        height,
                        hot_x: shape.HotSpot.x,
                        hot_y: shape.HotSpot.y,
                        bgra,
                    }));
                    self.pointer.serial = self.pointer.serial.wrapping_add(1);
                }
            }
        }
        // Görüntü değişmedi (yalnız imleç).
        if info.LastPresentTime == 0 {
            return Ok(None);
        }
        let Some(resource) = resource else { return Ok(None) };
        let texture: ID3D11Texture2D = resource.cast()?;
        self.convert(&texture).map(Some)
    }

    unsafe fn convert(&mut self, texture: &ID3D11Texture2D) -> Result<Frame> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        let input = (desc.Width, desc.Height);
        let output = self.fixed.unwrap_or_else(|| scaled(desc.Width, desc.Height, self.max_edge));
        if self.conv.as_ref().map_or(true, |c| c.input != input || c.output != output) {
            self.conv = None;
            self.conv = Some(self.converter(input, output)?);
        }
        let surface = self.surface()?;
        let conv = self.conv.as_mut().ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 } },
        };
        let mut view = None;
        if !self.copy_input && self.video.CreateVideoProcessorInputView(texture, &conv.enumerator, &view_desc, Some(&mut view)).is_err() {
            self.copy_input = true;
        }
        if self.copy_input {
            if conv.copy.is_none() {
                let d = D3D11_TEXTURE2D_DESC {
                    MiscFlags: 0,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    Usage: D3D11_USAGE_DEFAULT,
                    ..desc
                };
                let mut t = None;
                self.device.CreateTexture2D(&d, None, Some(&mut t))?;
                conv.copy = t;
            }
            let copy = conv.copy.as_ref().ok_or_else(|| Error::from_hresult(E_FAIL))?;
            self.context.CopyResource(copy, texture);
            self.video.CreateVideoProcessorInputView(copy, &conv.enumerator, &view_desc, Some(&mut view))?;
        }
        let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM { Enable: BOOL::from(true), pInputSurface: ManuallyDrop::new(view), ..Default::default() }];
        let r = self.vcontext.VideoProcessorBlt(&conv.processor, &surface.view, 0, &streams);
        ManuallyDrop::drop(&mut streams[0].pInputSurface);
        r?;
        Ok(Frame { surface, width: output.0, height: output.1, at: Instant::now() })
    }

    unsafe fn converter(&self, input: (u32, u32), output: (u32, u32)) -> Result<Converter> {
        let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input.0,
            InputHeight: input.1,
            OutputFrameRate: rate,
            OutputWidth: output.0,
            OutputHeight: output.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let enumerator = self.video.CreateVideoProcessorEnumerator(&content)?;
        let processor = self.video.CreateVideoProcessor(&enumerator, 0)?;
        let vc = &self.vcontext;
        vc.VideoProcessorSetStreamFrameFormat(&processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        // Sürücünün kendi iyileştirmeleri (keskinleştirme, gürültü) metni bozar ve vakit alır.
        vc.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, BOOL::from(false));
        // Giriş tam aralık RGB, çıkış BT.709 sınırlı aralık (kodlayıcının VUI'si de böyle).
        if let Ok(vc1) = vc.cast::<ID3D11VideoContext1>() {
            vc1.VideoProcessorSetStreamColorSpace1(&processor, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            vc1.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
        } else {
            // Bit alanı: Usage(0) RGB_Range(1) YCbCr_Matrix(2) xvYCC(3) Nominal_Range(4-5).
            vc.VideoProcessorSetStreamColorSpace(&processor, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
            vc.VideoProcessorSetOutputColorSpace(&processor, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 2 | 1 << 4 });
        }
        Ok(Converter { input, output, enumerator, processor, pool: Vec::new(), copy: None })
    }

    /// Kimsenin tutmadığı bir çıkış yüzeyi; yoksa yenisi.
    unsafe fn surface(&mut self) -> Result<Arc<Surface>> {
        let conv = self.conv.as_mut().ok_or_else(|| Error::from_hresult(E_FAIL))?;
        if let Some(s) = conv.pool.iter().find(|s| Arc::strong_count(s) == 1) {
            return Ok(s.clone());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: conv.output.0,
            Height: conv.output.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture = None;
        self.device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture = texture.ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } },
        };
        let mut view = None;
        self.video.CreateVideoProcessorOutputView(&texture, &conv.enumerator, &view_desc, Some(&mut view))?;
        let surface = Arc::new(Surface { texture, view: view.ok_or_else(|| Error::from_hresult(E_FAIL))? });
        if conv.pool.len() < POOL {
            conv.pool.push(surface.clone());
        }
        Ok(surface)
    }
}

/// DXGI imleç şeklini düz BGRA'ya çevirir; (gerçek yükseklik, pikseller). Ekranla XOR'lanan (ters çeviren)
/// pikseller istemcide yapılamaz: beyaz kenarlı siyah çizilir (metin imleci açık zeminde de koyuda da görünsün).
fn shape_to_bgra(kind: u32, width: u32, height: u32, pitch: u32, data: &[u8]) -> Option<(u32, Vec<u8>)> {
    let (w, pitch) = (width as usize, pitch as usize);
    if kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32 {
        // Üst yarı AND, alt yarı XOR maskesi; piksel başına bir bit, en anlamlı bit solda.
        let h = height as usize / 2;
        if data.len() < pitch * h * 2 {
            return None;
        }
        let bit = |row: usize, x: usize| data[row * pitch + x / 8] & (0x80 >> (x % 8)) != 0;
        let mut out = Vec::with_capacity(w * h * 4);
        let mut inverted = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if bit(y, x) && bit(y + h, x) {
                    inverted.push((x, y));
                }
                out.extend_from_slice(match (bit(y, x), bit(y + h, x)) {
                    (true, false) => &[0, 0, 0, 0],
                    (false, false) => &[0, 0, 0, 255],
                    (false, true) => &[255, 255, 255, 255],
                    (true, true) => &[0, 0, 0, 255],
                });
            }
        }
        outline(&mut out, w, h, &inverted);
        return Some((h as u32, out));
    }
    let h = height as usize;
    if data.len() < pitch * h.saturating_sub(1) + w * 4 {
        return None;
    }
    let masked = kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32;
    if !masked && kind != DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 as u32 {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4);
    let mut inverted = Vec::new();
    for y in 0..h {
        for (x, px) in data[y * pitch..y * pitch + w * 4].chunks_exact(4).enumerate() {
            if !masked {
                out.extend_from_slice(px);
            } else if px[3] == 0 {
                // Maske 0: renk olduğu gibi.
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            } else if px[..3] == [0, 0, 0] {
                // Siyahla XOR: ekran değişmez.
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                inverted.push((x, y));
                out.extend_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    outline(&mut out, w, h, &inverted);
    Some((height, out))
}

/// Ters çeviren piksellerin saydam komşularını beyaz yapar.
fn outline(bgra: &mut [u8], w: usize, h: usize, inverted: &[(usize, usize)]) {
    for &(x, y) in inverted {
        for ny in y.saturating_sub(1)..(y + 2).min(h) {
            for nx in x.saturating_sub(1)..(x + 2).min(w) {
                let px = &mut bgra[(ny * w + nx) * 4..][..4];
                if px[3] == 0 {
                    px.fill(255);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Annex-B yardımcıları

/// NAL birimleri: (başlangıç kodunun ilk baytı, NAL başlığının konumu).
fn nal_units(data: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 < data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            out.push((if i > 0 && data[i - 1] == 0 { i - 1 } else { i }, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    out
}

fn has_nal(data: &[u8], kind: u8) -> bool {
    nal_units(data).iter().any(|&(_, p)| data[p] & 0x1F == kind)
}

/// Anahtar karenin başına SPS/PPS koyar. Erişim birimi AUD (9) ile başlıyorsa AUD ilk kalmalı, başlık ondan sonra.
fn with_parameter_sets(au: &[u8], header: &[u8]) -> Vec<u8> {
    let units = nal_units(au);
    let at = match units.first() {
        Some(&(_, p)) if au[p] & 0x1F == 9 => units.get(1).map_or(au.len(), |u| u.0),
        _ => 0,
    };
    let mut out = Vec::with_capacity(au.len() + header.len());
    out.extend_from_slice(&au[..at]);
    out.extend_from_slice(header);
    out.extend_from_slice(&au[at..]);
    out
}

// ---------------------------------------------------------------------------------------------------------
// Kodlama

/// Media Foundation H.264 kodlayıcısı: önce monitörü süren kartın donanım kodlayıcısı, olmazsa yazılım.
/// Düşük gecikme: B-kare yok, kare biriktirilmez, uzun GOP (anahtar kare istenince `force_key`).
pub struct Encoder {
    transform: IMFTransform,
    activate: IMFActivate,
    codec: Option<ICodecAPI>,
    /// Donanım kodlayıcıları zaman uyumsuzdur: girdi/çıktı olaylarla istenir.
    events: Option<IMFMediaEventGenerator>,
    _manager: Option<IMFDXGIDeviceManager>,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    /// Yazılım kodlayıcı GPU dokusu okuyamaz: kare bu dokuyla belleğe alınır.
    staging: Option<ID3D11Texture2D>,
    width: u32,
    height: u32,
    fps: u32,
    in_id: u32,
    out_id: u32,
    /// Çıktı örneğini kodlayıcı mı ayırıyor; değilse bu boyutta biz ayırırız.
    provides: bool,
    out_bytes: u32,
    need: u32,
    sent: u64,
    received: u64,
    /// Kodlayıcı çıktı vermeden önce bu kadar kare istiyor (düşük gecikmede 0 olmalı).
    lag: u64,
    header: Vec<u8>,
    started: Instant,
    last_time: i64,
    name: String,
    hardware: bool,
}

/// Kodlayıcıdan çıkan erişim birimi: (Annex-B, anahtar kare mi).
pub type Packet = (Vec<u8>, bool);

unsafe fn enumerate(flags: MFT_ENUM_FLAG, luid: Option<LUID>) -> Vec<IMFActivate> {
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
    let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut n = 0u32;
    let r = match luid {
        Some(luid) => {
            let mut attrs = None;
            let _ = MFCreateAttributes(&mut attrs, 1);
            let Some(attrs) = attrs else { return Vec::new() };
            let bytes = std::slice::from_raw_parts(&luid as *const LUID as *const u8, std::mem::size_of::<LUID>());
            if attrs.SetBlob(&MFT_ENUM_ADAPTER_LUID, bytes).is_err() {
                return Vec::new();
            }
            MFTEnum2(MFT_CATEGORY_VIDEO_ENCODER, flags, Some(&input), Some(&output), &attrs, &mut list, &mut n)
        }
        None => MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, Some(&input), Some(&output), &mut list, &mut n),
    };
    if r.is_err() || list.is_null() {
        return Vec::new();
    }
    let found = std::slice::from_raw_parts_mut(list, n as usize).iter_mut().filter_map(|a| a.take()).collect();
    CoTaskMemFree(Some(list as *const _));
    found
}

unsafe fn friendly_name(a: &IMFActivate) -> String {
    let mut p = windows::core::PWSTR::null();
    let mut n = 0;
    if a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut p, &mut n).is_err() {
        return String::from("?");
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

unsafe fn set_codec(codec: &ICodecAPI, api: &windows::core::GUID, value: VARIANT) -> bool {
    codec.SetValue(api, &value).is_ok()
}

impl Encoder {
    /// `device`: karelerin aygıtı (`Capture::device`). `bitrate`: bit/sn. Boyut `Capture`'ın kare boyutudur.
    pub fn new(device: &ID3D11Device, width: u32, height: u32, fps: u32, bitrate: u32) -> Result<Encoder> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let r = Self::create(device, width, height, fps.max(1), bitrate, true);
            if r.is_err() {
                let _ = MFShutdown();
            }
            r
        }
    }

    /// `hardware`: false ise yalnız yazılım kodlayıcı denenir (test için).
    unsafe fn create(device: &ID3D11Device, width: u32, height: u32, fps: u32, bitrate: u32, hardware: bool) -> Result<Encoder> {
        if width % 2 != 0 || height % 2 != 0 || width == 0 || height == 0 {
            return Err(Error::new(E_INVALIDARG, "NV12 için boyut çift olmalı"));
        }
        let _ = device.cast::<ID3D11Multithread>().map(|m| m.SetMultithreadProtected(BOOL::from(true)));
        let luid = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.AdapterLuid;
        let mut token = 0;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or_else(|| Error::from_hresult(E_FAIL))?;
        manager.ResetDevice(device, token)?;

        // Sıra: bu kartın donanım kodlayıcısı, herhangi bir donanım kodlayıcısı (aygıtı kabul ederse), yazılım.
        let hw = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
        let mut candidates: Vec<(IMFActivate, bool)> = Vec::new();
        if hardware {
            candidates.extend(enumerate(hw, Some(luid)).into_iter().map(|a| (a, true)));
        }
        if hardware && candidates.is_empty() {
            candidates.extend(enumerate(hw, None).into_iter().map(|a| (a, true)));
        }
        let sw = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER;
        candidates.extend(enumerate(sw, None).into_iter().map(|a| (a, false)));

        let mut errors = Vec::new();
        for (activate, hardware) in candidates {
            let name = friendly_name(&activate);
            match Self::open(&manager, &activate, width, height, fps, bitrate) {
                Ok((transform, codec, events, gpu)) => {
                    let mut e = Encoder {
                        transform,
                        activate,
                        codec,
                        events,
                        _manager: if gpu { Some(manager.clone()) } else { None },
                        context: device.GetImmediateContext()?,
                        device: device.clone(),
                        staging: None,
                        width,
                        height,
                        fps,
                        in_id: 0,
                        out_id: 0,
                        provides: false,
                        out_bytes: 0,
                        need: 0,
                        sent: 0,
                        received: 0,
                        lag: 0,
                        header: Vec::new(),
                        started: Instant::now(),
                        last_time: -1,
                        name,
                        hardware,
                    };
                    e.start()?;
                    return Ok(e);
                }
                Err(err) => {
                    errors.push(format!("{name}: {err}"));
                    let _ = activate.ShutdownObject();
                }
            }
        }
        Err(Error::new(E_FAIL, format!("H.264 kodlayıcı açılamadı: {}", errors.join("; "))))
    }

    /// Kodlayıcıyı açıp ayarlar; (dönüşüm, codec API, olay üreticisi, GPU dokusu alıyor mu).
    #[allow(clippy::type_complexity)]
    unsafe fn open(
        manager: &IMFDXGIDeviceManager,
        activate: &IMFActivate,
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
    ) -> Result<(IMFTransform, Option<ICodecAPI>, Option<IMFMediaEventGenerator>, bool)> {
        let transform: IMFTransform = activate.ActivateObject()?;
        let attrs = transform.GetAttributes()?;
        let async_mft = attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0;
        if async_mft {
            attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
        }
        let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
        let gpu = attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0
            && transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize).is_ok();
        if async_mft && !gpu {
            // Donanım kodlayıcı bu kartın aygıtını kabul etmedi (başka kartın kodlayıcısı).
            return Err(Error::new(E_NOTIMPL, "aygıt kabul edilmedi"));
        }

        // Kodlayıcı ayarları tür verilmeden önce: bazı sürücüler hız denetimini akış kurulurken okur.
        let codec: Option<ICodecAPI> = transform.cast().ok();
        if let Some(c) = &codec {
            set_codec(c, &CODECAPI_AVLowLatencyMode, VARIANT::from(true));
            set_codec(c, &CODECAPI_AVEncCommonRateControlMode, VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32));
            set_codec(c, &CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(bitrate));
            set_codec(c, &CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
            // Uzun GOP: kayıp olursa istemci anahtar kare ister.
            set_codec(c, &CODECAPI_AVEncMPVGOPSize, VARIANT::from(fps * 300));
        }

        let video_type = |subtype: &windows::core::GUID| -> Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, (width as u64) << 32 | height as u64)?;
            t.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1)?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1u64 << 32 | 1)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            // Dönüştürücünün ürettiği renk uzayı; akışın VUI'sine de yazılır.
            t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            Ok(t)
        };
        let (in_id, out_id) = stream_ids(&transform);
        let out = video_type(&MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        if transform.SetOutputType(out_id, &out, 0).is_err() {
            // Yüksek profil desteklenmiyorsa kodlayıcı kendisi seçsin.
            out.DeleteItem(&MF_MT_MPEG2_PROFILE)?;
            transform.SetOutputType(out_id, &out, 0)?;
        }
        transform.SetInputType(in_id, &video_type(&MFVideoFormat_NV12)?, 0)?;
        let events = if async_mft { Some(transform.cast::<IMFMediaEventGenerator>()?) } else { None };
        Ok((transform, codec, events, gpu))
    }

    unsafe fn start(&mut self) -> Result<()> {
        (self.in_id, self.out_id) = stream_ids(&self.transform);
        self.stream_info()?;
        // Yazılım kodlayıcı akış başlamadan boşaltmayı reddeder; zaten boştur.
        let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        Ok(())
    }

    unsafe fn stream_info(&mut self) -> Result<()> {
        let info = self.transform.GetOutputStreamInfo(self.out_id)?;
        let flags = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
        self.provides = info.dwFlags & flags != 0;
        self.out_bytes = info.cbSize.max(self.width * self.height * 3 / 2);
        Ok(())
    }

    /// Kodlayıcının adı (ör. "NVIDIA H.264 Encoder MFT").
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn hardware(&self) -> bool {
        self.hardware
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Kareyi kodlar; çıkan erişim birimleri (Annex-B, anahtar mı). Düşük gecikmeli kodlayıcıda her kare için
    /// bir tane; anahtar karede SPS/PPS baştadır. Aynı kare tekrar verilebilir (ekran durgunken).
    pub fn encode(&mut self, frame: &Frame, force_key: bool) -> Result<Vec<Packet>> {
        if frame.size() != self.size() {
            return Err(Error::new(E_INVALIDARG, "kare boyutu kodlayıcınınkinden farklı"));
        }
        unsafe {
            if force_key {
                if let Some(c) = &self.codec {
                    set_codec(c, &CODECAPI_AVEncVideoForceKeyFrame, VARIANT::from(1u32));
                }
            }
            let sample = self.sample(frame)?;
            let mut out = Vec::new();
            if self.events.is_some() {
                self.encode_async(&sample, &mut out)?;
            } else {
                self.encode_sync(&sample, &mut out)?;
            }
            Ok(out)
        }
    }

    unsafe fn sample(&mut self, frame: &Frame) -> Result<IMFSample> {
        let buffer = if self._manager.is_some() {
            let b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, frame.texture(), 0, BOOL::from(false))?;
            b.SetCurrentLength(b.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
            b
        } else {
            self.read_back(frame)?
        };
        let s = MFCreateSample()?;
        s.AddBuffer(&buffer)?;
        // Gerçek zaman damgası: hız denetimi kare aralığını buradan görür. Hep artmalı.
        let t = (self.started.elapsed().as_nanos() / 100) as i64;
        let t = t.max(self.last_time + 1);
        self.last_time = t;
        s.SetSampleTime(t)?;
        s.SetSampleDuration(SECOND / self.fps as i64)?;
        Ok(s)
    }

    /// Yazılım kodlayıcı için NV12 dokuyu belleğe alır.
    unsafe fn read_back(&mut self, frame: &Frame) -> Result<IMFMediaBuffer> {
        let (w, h) = (self.width as usize, self.height as usize);
        if self.staging.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut t = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut t))?;
            self.staging = t;
        }
        let staging = self.staging.as_ref().ok_or_else(|| Error::from_hresult(E_FAIL))?;
        self.context.CopyResource(staging, frame.texture());
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let size = w * h * 3 / 2;
        let buffer = MFCreateMemoryBuffer(size as u32);
        if let Ok(b) = &buffer {
            let mut p = std::ptr::null_mut();
            if b.Lock(&mut p, None, None).is_ok() {
                // Y düzlemi `h` satır, hemen ardından UV düzlemi `h/2` satır (aynı satır aralığıyla).
                let src = mapped.pData as *const u8;
                let pitch = mapped.RowPitch as usize;
                for row in 0..h + h / 2 {
                    std::ptr::copy_nonoverlapping(src.add(row * pitch), p.add(row * w), w);
                }
                let _ = b.Unlock();
                let _ = b.SetCurrentLength(size as u32);
            }
        }
        self.context.Unmap(staging, 0);
        buffer
    }

    unsafe fn encode_sync(&mut self, sample: &IMFSample, out: &mut Vec<Packet>) -> Result<()> {
        loop {
            match self.transform.ProcessInput(self.in_id, sample, 0) {
                Ok(()) => break,
                // Önce bekleyen çıktı alınmalı.
                Err(e) if e.code() == MF_E_NOTACCEPTING => {
                    if !self.pull(out)? {
                        return Err(e);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        while self.pull(out)? {}
        Ok(())
    }

    unsafe fn encode_async(&mut self, sample: &IMFSample, out: &mut Vec<Packet>) -> Result<()> {
        let deadline = Instant::now() + ENCODE_WAIT;
        while self.need == 0 {
            if !self.pump(out, deadline)? {
                return Err(Error::new(E_FAIL, "kodlayıcı girdi istemedi"));
            }
        }
        self.transform.ProcessInput(self.in_id, sample, 0)?;
        self.need -= 1;
        self.sent += 1;
        // Bu karenin çıktısı beklenir: kare kodlayıcıda bir sonraki kareye dek bekletilmez.
        let deadline = Instant::now() + ENCODE_WAIT;
        while self.received + self.lag < self.sent {
            if !self.pump(out, deadline)? {
                // Kodlayıcı çıktı vermeden önce daha çok kare istiyor: sonraki karelerde bu kadar beklenmez.
                if self.need > 0 {
                    self.lag += 1;
                }
                break;
            }
        }
        // Hazır olanlar da alınır.
        while self.poll(out)? {}
        Ok(())
    }

    /// Bir olay işler; `deadline`'a dek olay gelmezse false.
    unsafe fn pump(&mut self, out: &mut Vec<Packet>, deadline: Instant) -> Result<bool> {
        loop {
            if self.poll(out)? {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            // GetEvent'in zaman aşımı yok: bekleyen bir okuma kodlayıcı takılırsa sonsuza dek sürerdi.
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// Bekleyen bir olay varsa işler.
    unsafe fn poll(&mut self, out: &mut Vec<Packet>) -> Result<bool> {
        let Some(events) = &self.events else { return Ok(false) };
        let event = match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
            Ok(e) => e,
            Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(false),
            Err(e) => return Err(e),
        };
        let status = event.GetStatus()?;
        status.ok()?;
        let kind = event.GetType()?;
        if kind == METransformNeedInput.0 as u32 {
            self.need += 1;
        } else if kind == METransformHaveOutput.0 as u32 {
            self.pull(out)?;
        } else if kind == MEError.0 as u32 {
            return Err(Error::new(if status.is_err() { status } else { E_FAIL }, "kodlayıcı hatası"));
        }
        Ok(true)
    }

    /// Bir çıktı alır; çıktı yoksa false.
    unsafe fn pull(&mut self, out: &mut Vec<Packet>) -> Result<bool> {
        let own = if self.provides {
            None
        } else {
            let s = MFCreateSample()?;
            s.AddBuffer(&MFCreateMemoryBuffer(self.out_bytes)?)?;
            Some(s)
        };
        let mut buf = MFT_OUTPUT_DATA_BUFFER { dwStreamID: self.out_id, pSample: ManuallyDrop::new(own), dwStatus: 0, pEvents: ManuallyDrop::new(None) };
        let mut status = 0;
        let r = self.transform.ProcessOutput(0, std::slice::from_mut(&mut buf), &mut status);
        let sample = ManuallyDrop::take(&mut buf.pSample);
        drop(ManuallyDrop::take(&mut buf.pEvents));
        match r {
            Ok(()) => {}
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(false),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                // Kodlayıcı çıktı türünü değiştirdi: yenisi kabul edilir, başlık yeniden okunur.
                let t = self.transform.GetOutputAvailableType(self.out_id, 0)?;
                self.transform.SetOutputType(self.out_id, &t, 0)?;
                self.header.clear();
                self.stream_info()?;
                return Ok(true);
            }
            Err(e) => return Err(e),
        }
        let Some(sample) = sample else { return Ok(true) };
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        buffer.Lock(&mut p, None, Some(&mut len))?;
        let data = std::slice::from_raw_parts(p, len as usize).to_vec();
        buffer.Unlock()?;
        self.received += 1;
        if data.is_empty() {
            return Ok(true);
        }
        let key = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0 || has_nal(&data, 5);
        let data = if key && !(has_nal(&data, 7) && has_nal(&data, 8)) {
            // Kodlayıcı SPS/PPS'i karede değil türde veriyor: istemci her anahtar kareden başlayabilsin.
            let header = self.header()?;
            with_parameter_sets(&data, &header)
        } else {
            data
        };
        out.push((data, key));
        Ok(true)
    }

    /// Çıktı türündeki SPS/PPS (Annex-B).
    unsafe fn header(&mut self) -> Result<Vec<u8>> {
        if self.header.is_empty() {
            let t = self.transform.GetOutputCurrentType(self.out_id)?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
            if t.GetAllocatedBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut p, &mut n).is_ok() {
                let blob = std::slice::from_raw_parts(p, n as usize).to_vec();
                CoTaskMemFree(Some(p as *const _));
                if !nal_units(&blob).is_empty() {
                    self.header = blob;
                }
            }
        }
        Ok(self.header.clone())
    }
}

unsafe fn stream_ids(t: &IMFTransform) -> (u32, u32) {
    let (mut i, mut o) = ([0u32], [0u32]);
    match t.GetStreamIDs(&mut i, &mut o) {
        Ok(()) => (i[0], o[0]),
        // E_NOTIMPL: akışlar sabit, numaraları 0.
        Err(_) => (0, 0),
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            // Zaman uyumsuz kodlayıcı kapatılmazsa iş parçacıkları ve GPU kaynakları kalır.
            if let Ok(s) = self.transform.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
            let _ = self.activate.ShutdownObject();
            let _ = MFShutdown();
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Girdi enjeksiyonu (bu masaüstüne). Yükseltilmiş (yönetici) pencerelere UIPI yüzünden etmez.

/// Normalize konumun (0..=65535) aralıktaki pikseli.
fn norm_to_pixel(norm: u16, start: i32, len: i32) -> i32 {
    start + ((norm as i64 * (len as i64 - 1).max(0) + 32767) / 65535) as i32
}

/// Pikselin `MOUSEEVENTF_VIRTUALDESK` ölçeğindeki (0..=65535) karşılığı. Windows geri çevirirken
/// `dx * genişlik / 65536`'yı aşağı yuvarlar: yukarı yuvarlanınca tam aynı piksele düşer.
fn pixel_to_absolute(px: i32, origin: i32, len: i32) -> i32 {
    let len = len.max(1) as i64;
    (((px - origin) as i64 * 65536 + len - 1) / len).clamp(0, 65535) as i32
}

/// Gönderdiğimiz son girdinin anı (`GetTickCount`): bu bilgisayarın kendi girdisinden ayırmak için (`pcdisplay`).
static LAST_SENT: AtomicU32 = AtomicU32::new(0);

pub fn last_sent() -> u32 {
    LAST_SENT.load(Ordering::SeqCst)
}

unsafe fn send(inputs: &[INPUT]) -> bool {
    // Önce de yazılır: girdi işlenirken bakan onu yerel sanmasın.
    LAST_SENT.store(windows::Win32::System::SystemInformation::GetTickCount(), Ordering::SeqCst);
    let ok = SendInput(inputs, std::mem::size_of::<INPUT>() as i32) as usize == inputs.len();
    LAST_SENT.store(windows::Win32::System::SystemInformation::GetTickCount(), Ordering::SeqCst);
    ok
}

/// İmleci bir piksel oynatıp geri alır: uyuyan ekran uyanır.
pub fn nudge() {
    unsafe {
        send(&[mouse(1, 0, 0, MOUSEEVENTF_MOVE), mouse(-1, 0, 0, MOUSEEVENTF_MOVE)]);
    }
}

fn mouse(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

/// İmleci monitördeki normalize konuma (0..=65535, sol üst 0,0) götürür. `monitor`: `Capture::monitor_rect`.
/// Süreç DPI'ya duyarlı olmalı (uygulama öyle), yoksa sanal masaüstü ölçüsü fiziksel pikselle uyuşmaz.
pub fn move_mouse(x_norm: u16, y_norm: u16, monitor: RECT) -> bool {
    unsafe {
        let (vx, vy) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (vw, vh) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let px = norm_to_pixel(x_norm, monitor.left, monitor.right - monitor.left);
        let py = norm_to_pixel(y_norm, monitor.top, monitor.bottom - monitor.top);
        let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        send(&[mouse(pixel_to_absolute(px, vx, vw), pixel_to_absolute(py, vy, vh), 0, flags)])
    }
}

/// Fare düğmesi: 0 sol, 1 sağ, 2 orta, 3 geri, 4 ileri.
pub fn mouse_button(button: u8, down: bool) -> bool {
    let (flags, data) = match (button, down) {
        (0, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (0, false) => (MOUSEEVENTF_LEFTUP, 0),
        (1, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (1, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (2, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (2, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (3, d) => (if d { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, XBUTTON1 as i32),
        (4, d) => (if d { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, XBUTTON2 as i32),
        _ => return false,
    };
    unsafe { send(&[mouse(0, 0, data, flags)]) }
}

/// Tekerlek, `WHEEL_DELTA` (120 = bir çentik) biriminde. `dy` artı: yukarı (içerik aşağı iner); `dx` artı: sağa.
pub fn wheel(dx: i16, dy: i16) -> bool {
    let mut inputs = Vec::with_capacity(2);
    if dy != 0 {
        inputs.push(mouse(0, 0, dy as i32, MOUSEEVENTF_WHEEL));
    }
    if dx != 0 {
        inputs.push(mouse(0, 0, dx as i32, MOUSEEVENTF_HWHEEL));
    }
    inputs.is_empty() || unsafe { send(&inputs) }
}

/// Tuş, tarama koduyla (klavye düzeninden bağımsız; düzeni bu PC'ninki uygular). `extended`: E0 önekli tuşlar
/// (oklar, sağ Ctrl/Alt, Insert/Delete/Home/End/PgUp/PgDn, Win …).
pub fn key(scan: u16, extended: bool, down: bool) -> bool {
    let mut flags = KEYEVENTF_SCANCODE;
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    unsafe { send(&[input]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_nal_units() {
        let au = [0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 0, 1, 0x65, 9, 9];
        let types: Vec<u8> = nal_units(&au).iter().map(|&(_, p)| au[p] & 0x1F).collect();
        assert_eq!(types, [7, 8, 5]);
        assert_eq!(nal_units(&au)[0], (0, 4));
        assert_eq!(nal_units(&au)[1], (6, 9));
        assert!(has_nal(&au, 5) && !has_nal(&au, 1));
        assert!(nal_units(&[]).is_empty() && nal_units(&[0, 0, 1]).is_empty());
    }

    #[test]
    fn puts_parameter_sets_before_the_slice() {
        let header = [0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2];
        let idr = [0, 0, 0, 1, 0x65, 9];
        let mut want = header.to_vec();
        want.extend_from_slice(&idr);
        assert_eq!(with_parameter_sets(&idr, &header), want);
        // AUD ilk kalır.
        let with_aud = [0, 0, 0, 1, 0x09, 0xF0, 0, 0, 0, 1, 0x65, 9];
        let mut want = vec![0, 0, 0, 1, 0x09, 0xF0];
        want.extend_from_slice(&header);
        want.extend_from_slice(&idr);
        assert_eq!(with_parameter_sets(&with_aud, &header), want);
    }

    #[test]
    fn scales_to_the_longest_edge() {
        assert_eq!(scaled(3840, 2160, Some(1920)), (1920, 1080));
        assert_eq!(scaled(3840, 2160, None), (3840, 2160));
        assert_eq!(scaled(1280, 720, Some(1920)), (1280, 720));
        // Dikey ve tek sayılı boyut: çifte yuvarlanır.
        assert_eq!(scaled(1200, 1920, Some(1000)), (624, 1000));
        assert_eq!(scaled(1366, 767, None), (1366, 766));
    }

    #[test]
    fn absolute_coordinates_land_on_the_same_pixel() {
        // Windows: piksel = dx * genişlik / 65536 (aşağı yuvarlanır).
        for (origin, len) in [(0, 3840), (-1920, 5760), (0, 1366), (-3840, 7680)] {
            for px in origin..origin + len {
                let dx = pixel_to_absolute(px, origin, len) as i64;
                assert_eq!(origin as i64 + dx * len as i64 / 65536, px as i64, "{origin} {len} {px}");
            }
        }
        assert_eq!(norm_to_pixel(0, 100, 1920), 100);
        assert_eq!(norm_to_pixel(65535, 100, 1920), 100 + 1919);
        assert_eq!(norm_to_pixel(32768, 0, 3), 1);
    }

    #[test]
    fn converts_monochrome_pointer() {
        // 8×1 imleç: AND satırı 0b0011_1111 (ilk iki piksel opak), XOR satırı 0b0100_0001.
        let data = [0b0011_1111, 0b0100_0001];
        let (h, bgra) = shape_to_bgra(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32, 8, 2, 1, &data).unwrap();
        assert_eq!(h, 1);
        let px = |i: usize| &bgra[i * 4..i * 4 + 4];
        assert_eq!(px(0), [0, 0, 0, 255]); // AND 0, XOR 0: siyah
        assert_eq!(px(1), [255, 255, 255, 255]); // AND 0, XOR 1: beyaz
        assert_eq!(px(2), [0, 0, 0, 0]); // AND 1, XOR 0: saydam
        assert_eq!(px(5), [0, 0, 0, 0]);
        assert_eq!(px(6), [255, 255, 255, 255]); // ters çevirenin komşusu: beyaz kenar
        assert_eq!(px(7), [0, 0, 0, 255]); // AND 1, XOR 1: ters çevirme, siyah
    }

    #[test]
    fn converts_masked_color_pointer() {
        // 3×1, satır aralığı 16: maske 0 renk, maske FF ve siyah saydam (burada beyaz kenar), maske FF ve renkli siyah.
        let mut data = vec![0u8; 16];
        data[..12].copy_from_slice(&[10, 20, 30, 0, 0, 0, 0, 255, 255, 255, 255, 255]);
        let (h, bgra) = shape_to_bgra(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32, 3, 1, 16, &data).unwrap();
        assert_eq!(h, 1);
        assert_eq!(bgra, [10, 20, 30, 255, 255, 255, 255, 255, 0, 0, 0, 255]);
        let (_, color) = shape_to_bgra(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 as u32, 3, 1, 16, &data).unwrap();
        assert_eq!(color, data[..12]);
        assert!(shape_to_bgra(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 as u32, 5, 1, 16, &data).is_none());
    }


    /// Elle: birincil monitör yakalanıp ~120 kare kodlanır (ekran durgunsa son kare yeniden kodlanır) →
    /// `AYNA_BIN` ([u32 uzunluk][u8 anahtar][Annex-B] kayıtları; gst `decodes_a_stream` okur).
    /// `AYNA_MAX_EDGE`: en uzun kenar (varsayılan 1920, 0 sınırsız); `AYNA_MONITOR`: monitör sırası;
    /// `AYNA_SOFTWARE`: yazılım kodlayıcı. Girdi enjeksiyonu kullanılmaz.
    #[test]
    #[ignore]
    fn captures_and_encodes() {
        // Uygulama gibi: DPI'ya duyarsız süreçte monitör konumları ölçeklenmiş gelir.
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let max = std::env::var("AYNA_MAX_EDGE").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(1920);
        for m in monitors().unwrap() {
            println!("monitör {} {:?} birincil={} kart={}", m.name, m.rect, m.primary, m.adapter);
        }
        let index = std::env::var("AYNA_MONITOR").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut cap = Capture::new(index, if max == 0 { None } else { Some(max) }).unwrap();
        let began = Instant::now();
        let mut last = loop {
            if let Some(f) = cap.next_frame(500).unwrap() {
                break f;
            }
            assert!(began.elapsed() < Duration::from_secs(5), "ilk kare gelmedi");
        };
        let (w, h) = last.size();
        let (mw, mh) = cap.monitor_size();
        assert_eq!(cap.size(), (w, h));
        let mut enc = if std::env::var("AYNA_SOFTWARE").is_ok() {
            unsafe {
                MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
                Encoder::create(cap.device(), w, h, 60, 10_000_000, false).unwrap()
            }
        } else {
            Encoder::new(cap.device(), w, h, 60, 10_000_000).unwrap()
        };
        println!(
            "monitör {mw}×{mh} {:?} → kare {w}×{h}, kodlayıcı: {} ({})",
            cap.monitor_rect(),
            enc.name(),
            if enc.hardware() { "donanım" } else { "yazılım" }
        );
        let mut file = Vec::new();
        let (mut packets, mut keys, mut bytes, mut fresh) = (0usize, 0usize, 0usize, 0usize);
        let (mut capture_time, mut encode_time, mut slowest) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        let mut forced_key_ok = false;
        for i in 0..120 {
            let t = Instant::now();
            if let Some(f) = cap.next_frame(16).unwrap() {
                // Bekleme değil yalnız yeni kare gelince geçen süre sayılır (çoğaltma ekran yenilemesini bekletir).
                capture_time += t.elapsed();
                fresh += 1;
                last = f;
            }
            let t = Instant::now();
            let out = enc.encode(&last, i == 0 || i == 60).unwrap();
            let took = t.elapsed();
            encode_time += took;
            slowest = slowest.max(took);
            for (k, (data, key)) in out.iter().enumerate() {
                if packets == 0 {
                    assert!(*key && has_nal(data, 7) && has_nal(data, 8), "ilk paket SPS/PPS'li anahtar kare değil");
                }
                if i == 60 && k == 0 && *key {
                    forced_key_ok = true;
                }
                file.extend_from_slice(&(data.len() as u32).to_le_bytes());
                file.push(*key as u8);
                file.extend_from_slice(data);
                packets += 1;
                keys += *key as usize;
                bytes += data.len();
            }
        }
        let p = cap.pointer();
        println!(
            "yeni kare {fresh}, yakalama+dönüşüm {:.2} ms/kare; kodlama {:.2} ms/kare (en yavaş {} ms); {packets} paket, {keys} anahtar, \
             ortalama {} KB, gecikme payı {}; zorla anahtar kare {}; imleç ({}, {}) görünür={} şekil={}",
            capture_time.as_secs_f64() * 1000.0 / fresh.max(1) as f64,
            encode_time.as_secs_f64() * 1000.0 / 120.0,
            slowest.as_millis(),
            bytes / packets.max(1) / 1024,
            enc.lag,
            if forced_key_ok { "geldi" } else { "GELMEDİ" },
            p.x,
            p.y,
            p.visible,
            p.shape.as_ref().map_or("yok".to_string(), |s| format!("{}×{}", s.width, s.height)),
        );
        assert!(packets >= 60);
        std::fs::write(std::env::var("AYNA_BIN").unwrap(), file).unwrap();
    }
}
