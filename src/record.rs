//! Mac ekranını MP4 olarak kaydetme. Gelen H.264 (ya da HEVC) yeniden kodlanmadan dosyaya yazılır (kalite kaybı ve
//! işlemci yükü yok), ses AAC'ye kodlanır. Windows'un Media Foundation bileşenini kullanır; Windows "N"
//! sürümlerinde Medya Özellik Paketi gerekir.
//!
//! Mac yalnız ekran değişince kare gönderir: her karenin süresi bir sonraki kareye kadardır. Ses yokken
//! Mac veri göndermez: boşluk sessizlikle doldurulur, yoksa ses görüntünün önüne geçerdi.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{Result, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::util;

const RATE: i64 = 48_000;
/// 100 ns birimleri.
const SECOND: i64 = 10_000_000;

enum Item {
    Video { at: Duration, key: bool, hevc: bool, data: Vec<u8> },
    Audio { at: Duration, pcm: Vec<u8> },
    End { at: Duration },
}

/// Süren kayıt; bırakılınca dosya tamamlanır.
pub struct Recorder {
    tx: Option<Sender<Item>>,
    started: Instant,
    thread: Option<std::thread::JoinHandle<bool>>,
}

impl Recorder {
    /// `size`: görüntünün boyutu. Dosya ilk anahtar kareyle başlar.
    pub fn start(path: PathBuf, size: (u16, u16)) -> Recorder {
        let (tx, rx) = mpsc::channel::<Item>();
        let file = path.clone();
        let thread = std::thread::spawn(move || {
            let mut writer: Option<Writer> = None;
            let mut ok = false;
            let mut end = None;
            for item in rx {
                match item {
                    Item::End { at } => end = Some(at),
                    Item::Video { at, key, hevc, data } => {
                        // Kodek değişti (görüntü kalitesi): MP4 tek kodeklidir, kayıt burada biter.
                        if writer.as_ref().is_some_and(|w| w.hevc != hevc) {
                            break;
                        }
                        if writer.is_none() && key {
                            match Writer::open(&file, size, hevc, &data, at) {
                                Ok(w) => writer = Some(w),
                                Err(e) => {
                                    util::log(&format!("Kayıt başlatılamadı: {e}"));
                                    return false;
                                }
                            }
                        }
                        if let Some(w) = writer.as_mut() {
                            if let Err(e) = w.video(at, key, data) {
                                util::log(&format!("Kayıt yazılamadı: {e}"));
                                break;
                            }
                        }
                    }
                    Item::Audio { at, pcm } => {
                        if let Some(w) = writer.as_mut() {
                            let _ = w.audio(at, &pcm);
                        }
                    }
                }
            }
            if let Some(w) = writer {
                match w.finish(end) {
                    Ok(()) => ok = true,
                    Err(e) => util::log(&format!("Kayıt tamamlanamadı: {e}")),
                }
            }
            ok
        });
        Recorder { tx: Some(tx), started: Instant::now(), thread: Some(thread) }
    }

    pub fn video(&self, key: bool, hevc: bool, data: &[u8]) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Item::Video { at: self.started.elapsed(), key, hevc, data: data.to_vec() });
        }
    }

    pub fn audio(&self, pcm: &[u8]) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Item::Audio { at: self.started.elapsed(), pcm: pcm.to_vec() });
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// Yazma sürüyor mu (disk dolduysa ya da dosya açılamadıysa yazıcı durmuştur).
    pub fn alive(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Dosyayı tamamlar; kayıt oluştuysa true. Bekletir (arayüz iş parçacığında çağrılmaz).
    pub fn finish(mut self) -> bool {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Item::End { at: self.started.elapsed() });
        }
        self.thread.take().is_some_and(|t| t.join().unwrap_or(false))
    }
}

/// Anahtar karenin başındaki SPS ve PPS (HEVC'de VPS de), Annex-B, başlangıç kodlarıyla.
fn sequence_header(frame: &[u8], hevc: bool) -> Vec<u8> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 < frame.len() && starts.len() < 16 {
        if frame[i] == 0 && frame[i + 1] == 0 && frame[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (k, &s) in starts.iter().enumerate() {
        let wanted = if hevc { matches!((frame[s] >> 1) & 0x3F, 32..=34) } else { matches!(frame[s] & 0x1F, 7 | 8) };
        if !wanted {
            continue;
        }
        let mut end = starts.get(k + 1).map_or(frame.len(), |n| n - 3);
        while end > s && frame[end - 1] == 0 {
            end -= 1;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&frame[s..end]);
    }
    out
}

struct Writer {
    sink: IMFSinkWriter,
    video: u32,
    audio: u32,
    hevc: bool,
    base: Duration,
    pending: Option<(i64, bool, Vec<u8>)>,
    /// Yazılan ses (kare).
    sound: i64,
}

fn ticks(d: Duration) -> i64 {
    (d.as_nanos() / 100) as i64
}

unsafe fn sample(data: &[u8], time: i64, duration: i64) -> Result<IMFSample> {
    let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
    let mut p = std::ptr::null_mut();
    buffer.Lock(&mut p, None, None)?;
    std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
    buffer.Unlock()?;
    buffer.SetCurrentLength(data.len() as u32)?;
    let s = MFCreateSample()?;
    s.AddBuffer(&buffer)?;
    s.SetSampleTime(time)?;
    s.SetSampleDuration(duration)?;
    Ok(s)
}

impl Writer {
    fn open(path: &Path, (w, h): (u16, u16), hevc: bool, key: &[u8], base: Duration) -> Result<Writer> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            // Ekran uzun süre değişmeyip ses sürerse yazıcı ses hattını bekletirdi (parça başına 1 sn).
            let mut options = None;
            MFCreateAttributes(&mut options, 1)?;
            if let Some(o) = &options {
                o.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            }
            let sink = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, options.as_ref())?;
            let v = MFCreateMediaType()?;
            v.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            v.SetGUID(&MF_MT_SUBTYPE, if hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 })?;
            v.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
            v.SetUINT64(&MF_MT_FRAME_RATE, 60u64 << 32 | 1)?;
            v.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1u64 << 32 | 1)?;
            v.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            v.SetUINT32(&MF_MT_AVG_BITRATE, 15_000_000)?;
            v.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &sequence_header(key, hevc))?;
            let video = sink.AddStream(&v)?;
            // Aynı tür giriş olarak verilince yazıcı kodlamaz, olduğu gibi yazar.
            sink.SetInputMediaType(video, &v, None)?;

            let audio_type = |subtype: &windows::core::GUID, rate: u32, align: u32| -> Result<IMFMediaType> {
                let a = MFCreateMediaType()?;
                a.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                a.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                a.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
                a.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                a.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                a.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate)?;
                a.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, align)?;
                Ok(a)
            };
            let audio = sink.AddStream(&audio_type(&MFAudioFormat_AAC, 24_000, 1)?)?;
            sink.SetInputMediaType(audio, &audio_type(&MFAudioFormat_PCM, RATE as u32 * 4, 4)?, None)?;
            sink.BeginWriting()?;
            Ok(Writer { sink, video, audio, hevc, base, pending: None, sound: 0 })
        }
    }

    fn video(&mut self, at: Duration, key: bool, data: Vec<u8>) -> Result<()> {
        let t = ticks(at.saturating_sub(self.base));
        self.flush(t)?;
        self.pending = Some((t, key, data));
        // Ses yokken de ses hattı görüntüyle ilerler (yazıcı iki hattı birlikte harmanlar).
        self.silence_until(t - SECOND / 2)
    }

    /// Bekleyen kareyi, süresi `now`'a dek olacak biçimde yazar.
    fn flush(&mut self, now: i64) -> Result<()> {
        if let Some((t, key, data)) = self.pending.take() {
            unsafe {
                let s = sample(&data, t, (now - t).max(SECOND / 1000))?;
                if key {
                    s.SetUINT32(&MFSampleExtension_CleanPoint, 1)?;
                }
                self.sink.WriteSample(self.video, &s)?;
            }
        }
        Ok(())
    }

    fn silence_until(&mut self, t: i64) -> Result<()> {
        let want = t.max(0) * RATE / SECOND;
        while want - self.sound >= RATE / 100 {
            let n = (want - self.sound).min(RATE / 2);
            self.pcm(&vec![0u8; n as usize * 4])?;
        }
        Ok(())
    }

    fn audio(&mut self, at: Duration, pcm: &[u8]) -> Result<()> {
        let t = ticks(at.saturating_sub(self.base));
        // Küçük düzensizlik (ağ) boşluk sayılmaz.
        if t * RATE / SECOND - self.sound > RATE / 5 {
            self.silence_until(t)?;
        }
        self.pcm(&pcm[..pcm.len() & !3])
    }

    fn pcm(&mut self, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let frames = (data.len() / 4) as i64;
        unsafe {
            let s = sample(data, self.sound * SECOND / RATE, frames * SECOND / RATE)?;
            self.sink.WriteSample(self.audio, &s)?;
        }
        self.sound += frames;
        Ok(())
    }

    /// Son kare `stopped` anına dek sürer. Son parça yazılamasa da dosya kapatılır ki öncesi oynatılabilsin.
    fn finish(mut self, stopped: Option<Duration>) -> Result<()> {
        let last = self.pending.as_ref().map_or(0, |p| p.0 + SECOND / 30);
        let end = stopped.map_or(last, |d| ticks(d.saturating_sub(self.base)).max(last));
        if let Err(e) = self.flush(end).and_then(|_| self.silence_until(end)) {
            util::log(&format!("Kaydın son parçası yazılamadı: {e}"));
        }
        unsafe { self.sink.Finalize() }
    }
}

/// Son 30 saniye: kareler ve ses bellekte tutulur, istenince MP4 olur.
#[derive(Default)]
pub struct Replay {
    frames: VecDeque<(Instant, bool, Arc<[u8]>)>,
    sound: VecDeque<(Instant, Arc<[u8]>)>,
    sound_bytes: usize,
    bytes: usize,
    size: (u16, u16),
    hevc: bool,
}

pub const REPLAY: Duration = Duration::from_secs(30);
const REPLAY_BYTES: usize = 320 << 20;
/// 48 kHz stereo sesin 45 saniyesi 8,6 MB.
const REPLAY_SOUND: usize = 16 << 20;
/// Anahtar kare bundan eskiyse (ekran uzun süre durgundu) ondan sonraki eski kareler hızla geçilir.
const REPLAY_LEAD: Duration = Duration::from_secs(45);

/// Kaydedilecek parça: kareler ve ses, başa göre zamanlarıyla.
pub struct Cut {
    size: (u16, u16),
    hevc: bool,
    frames: Vec<(Duration, bool, Arc<[u8]>)>,
    sound: Vec<(Duration, Arc<[u8]>)>,
    end: Duration,
}

impl Replay {
    pub fn clear(&mut self) {
        *self = Replay { size: self.size, hevc: self.hevc, ..Default::default() };
    }

    /// Boyut değişti: eski kareler yeni görüntüyle aynı dosyaya giremez.
    pub fn resize(&mut self, size: (u16, u16)) {
        if self.size != size {
            *self = Replay { size, hevc: self.hevc, ..Default::default() };
        }
    }

    pub fn video(&mut self, now: Instant, key: bool, hevc: bool, data: &[u8]) {
        // Kodek değişti: eski kareler yeni görüntüyle aynı dosyaya giremez.
        if self.hevc != hevc {
            *self = Replay { size: self.size, hevc, ..Default::default() };
        }
        if self.frames.is_empty() && !key {
            return;
        }
        self.bytes += data.len();
        self.frames.push_back((now, key, data.into()));
        if !key && self.bytes <= REPLAY_BYTES {
            return;
        }
        // Baştaki anahtar kare bölümü: sonraki anahtar kare yeterince eskiyse ya da yer dolduysa atılır.
        while let Some(next) = self.frames.iter().skip(1).position(|f| f.1).map(|i| i + 1) {
            if now.duration_since(self.frames[next].0) < REPLAY && self.bytes <= REPLAY_BYTES {
                return;
            }
            for (_, _, data) in self.frames.drain(..next) {
                self.bytes -= data.len();
            }
        }
        if self.bytes > REPLAY_BYTES {
            self.clear();
        }
    }

    pub fn audio(&mut self, now: Instant, pcm: &[u8]) {
        self.sound.push_back((now, pcm.into()));
        self.sound_bytes += pcm.len();
        while self.sound.front().is_some_and(|s| now.duration_since(s.0) > REPLAY_LEAD) || self.sound_bytes > REPLAY_SOUND {
            let Some((_, old)) = self.sound.pop_front() else { break };
            self.sound_bytes -= old.len();
        }
    }

    pub fn cut(&self, now: Instant) -> Option<Cut> {
        let ago = |t: Instant| now.saturating_duration_since(t);
        let first = self.frames.iter().rposition(|f| f.1 && ago(f.0) >= REPLAY).unwrap_or(0);
        let frames: Vec<_> = self.frames.iter().skip(first).collect();
        let lead = ago(frames.first()?.0);
        let old = frames.iter().filter(|f| ago(f.0) > REPLAY).count() as u32;
        let squeeze = lead > REPLAY_LEAD;
        let end = if squeeze { REPLAY + Duration::from_millis(old as u64) } else { lead };
        let frames = frames
            .into_iter()
            .enumerate()
            .map(|(i, (t, key, data))| {
                let at = if squeeze && ago(*t) > REPLAY { Duration::from_millis(i as u64) } else { end - ago(*t) };
                (at, *key, data.clone())
            })
            .collect();
        let sound = self.sound.iter().filter(|s| ago(s.0) <= end.min(lead)).map(|(t, d)| (end - ago(*t), d.clone())).collect();
        Some(Cut { size: self.size, hevc: self.hevc, frames, sound, end })
    }
}

impl Cut {
    /// Bekletir (arayüz iş parçacığında çağrılmaz).
    pub fn write(self, path: &Path) -> Result<()> {
        let mut writer = Writer::open(path, self.size, self.hevc, &self.frames[0].2, Duration::ZERO)?;
        let mut sound = self.sound.into_iter().peekable();
        for (at, key, data) in self.frames {
            while let Some((t, pcm)) = sound.next_if(|s| s.0 <= at) {
                writer.audio(t, &pcm)?;
            }
            writer.video(at, key, data.to_vec())?;
        }
        for (t, pcm) in sound {
            writer.audio(t, &pcm)?;
        }
        writer.finish(Some(self.end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_sps_and_pps() {
        let frame = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9, 9];
        assert_eq!(sequence_header(&frame, false), vec![0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3]);
        assert!(sequence_header(&[0, 0, 1, 0x41, 1], false).is_empty());
        assert!(sequence_header(&[], false).is_empty());
    }

    #[test]
    fn finds_the_hevc_parameter_sets() {
        // AUD (35), VPS (32), SPS (33), PPS (34), IDR (20): tür, ilk baytın 1-6. bitleri.
        let frame = [0, 0, 0, 1, 0x46, 1, 0, 0, 0, 1, 0x40, 1, 7, 0, 0, 0, 1, 0x42, 1, 8, 0, 0, 1, 0x44, 1, 9, 0, 0, 0, 1, 0x28, 1, 5];
        assert_eq!(sequence_header(&frame, true), vec![0, 0, 0, 1, 0x40, 1, 7, 0, 0, 0, 1, 0x42, 1, 8, 0, 0, 0, 1, 0x44, 1, 9]);
    }

    #[test]
    fn replay_starts_over_when_the_codec_changes() {
        let now = Instant::now();
        let mut r = Replay::default();
        r.resize((3840, 2160));
        r.video(now, true, false, &[1; 4]);
        r.video(now, false, false, &[2; 4]);
        // HEVC'ye geçildi: eski H.264 kareleri aynı dosyaya giremez; ilk anahtar kareye dek beklenir.
        r.video(now, false, true, &[3; 4]);
        assert!(r.cut(now).is_none());
        r.video(now, true, true, &[4; 4]);
        let cut = r.cut(now).unwrap();
        assert!(cut.hevc && cut.frames.len() == 1 && cut.size == (3840, 2160));
        r.clear();
        assert!(r.hevc);
    }

    #[test]
    fn replay_keeps_thirty_seconds_from_a_key_frame() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut r = Replay::default();
        r.resize((640, 360));
        r.video(at(0), false, false, &[1]);
        assert!(r.cut(at(0)).is_none());
        for s in 0..100 {
            r.video(at(s), s % 10 == 0, false, &[s as u8; 10]);
            r.audio(at(s), &[0; 4]);
        }
        let cut = r.cut(at(99)).unwrap();
        assert!(cut.frames[0].1 && cut.frames[0].2[0] == 60);
        assert_eq!(cut.end, Duration::from_secs(39));
        assert_eq!(r.bytes, r.frames.len() * 10);
        assert!(r.frames.len() <= 50);
        // Durgun ekran: anahtar kare çok eski, aradaki kareler başa sıkışır.
        let mut r = Replay::default();
        r.video(at(0), true, false, &[0]);
        r.video(at(1), false, false, &[1]);
        r.video(at(90), false, false, &[2]);
        let cut = r.cut(at(100)).unwrap();
        let times: Vec<u128> = cut.frames.iter().map(|f| f.0.as_millis()).collect();
        assert_eq!(times, [0, 1, 20_002]);
        assert_eq!(cut.end.as_millis(), 30_002);
    }

    /// Elle: `AYNA_H264` (Annex-B dosyası, 640×360) → `AYNA_MP4`. Dosya dışarıda doğrulanır.
    #[test]
    #[ignore]
    fn writes_an_mp4() {
        let src = std::fs::read(std::env::var("AYNA_H264").unwrap()).unwrap();
        let out = PathBuf::from(std::env::var("AYNA_MP4").unwrap());
        // Erişim birimlerine böl: her VCL (1 ya da 5) diliminde bir kare.
        let mut cuts = Vec::new();
        let mut i = 0;
        while i + 4 < src.len() {
            if src[i..i + 3] == [0, 0, 1] {
                cuts.push(if i > 0 && src[i - 1] == 0 { (i - 1, i + 3) } else { (i, i + 3) });
                i += 3;
            }
            i += 1;
        }
        let rec = Recorder::start(out, (640, 360));
        let mut begin = 0;
        for (k, &(_, nal)) in cuts.iter().enumerate() {
            let kind = src[nal] & 0x1F;
            if kind == 1 || kind == 5 {
                let end = cuts.get(k + 1).map_or(src.len(), |c| c.0);
                rec.video(kind == 5, false, &src[begin..end]);
                begin = end;
                if k % 2 == 0 {
                    rec.audio(&[0u8; 960 * 4]);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        assert!(rec.finish());
        // Aynı kareler son 30 saniye olarak (dosya adına "-son30" eklenir).
        let mut replay = Replay::default();
        replay.resize((640, 360));
        let (mut begin, mut now) = (0, Instant::now());
        for (k, &(_, nal)) in cuts.iter().enumerate() {
            let kind = src[nal] & 0x1F;
            if kind == 1 || kind == 5 {
                let end = cuts.get(k + 1).map_or(src.len(), |c| c.0);
                replay.video(now, kind == 5, false, &src[begin..end]);
                replay.audio(now, &[0u8; 960 * 4]);
                begin = end;
                now += Duration::from_millis(20);
            }
        }
        let out = PathBuf::from(std::env::var("AYNA_MP4").unwrap().replace(".mp4", "-son30.mp4"));
        replay.cut(now).unwrap().write(&out).unwrap();
    }

    /// Elle: `AYNA_BIN` ([u32 uzunluk][u8 anahtar][Annex-B] kayıtları, 3840×2160; `AYNA_HEVC` varsa HEVC)
    /// → `AYNA_MP4` ve "-son30". Dosyalar dışarıda doğrulanır.
    #[test]
    #[ignore]
    fn writes_an_mp4_from_packets() {
        let bin = std::fs::read(std::env::var("AYNA_BIN").unwrap()).unwrap();
        let hevc = std::env::var("AYNA_HEVC").is_ok();
        let path = std::env::var("AYNA_MP4").unwrap();
        let mut frames = Vec::new();
        let mut i = 0;
        while i + 5 <= bin.len() {
            let n = u32::from_le_bytes(bin[i..i + 4].try_into().unwrap()) as usize;
            if i + 5 + n > bin.len() {
                break;
            }
            frames.push((bin[i + 4] != 0, &bin[i + 5..i + 5 + n]));
            i += 5 + n;
        }
        let rec = Recorder::start(PathBuf::from(&path), (3840, 2160));
        let mut replay = Replay::default();
        replay.resize((3840, 2160));
        let mut now = Instant::now();
        for (key, data) in &frames {
            rec.video(*key, hevc, data);
            rec.audio(&[0u8; 800 * 4]);
            replay.video(now, *key, hevc, data);
            replay.audio(now, &[0u8; 800 * 4]);
            now += Duration::from_millis(16);
            std::thread::sleep(Duration::from_millis(16));
        }
        assert!(rec.finish());
        replay.cut(now).unwrap().write(&PathBuf::from(path.replace(".mp4", "-son30.mp4"))).unwrap();
    }
}
