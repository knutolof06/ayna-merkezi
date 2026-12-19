//! Windows bilgisayar oturumunun (`Kind::Pc`) ek kısımları, izleyen tarafta: ses, pano, dosyalar, 120 FPS. İletiler
//! Mac'inkilerle aynı, paylaşan taraf `pcshare`. İstekler ancak karşı taraf yeteneklerini bildirince gider: eski bir
//! sürüme hiçbir şey gönderilmez.

use super::*;
use crate::audio::Output;
use crate::clipboard::Clip;
use crate::pcshare::{self, ClipParts, CAP_AUDIO, CAP_FAST, CAP_MUTE, CAP_SHARE};
use crate::transfer::Busy;

/// Bilgisayar başına seçenekler (kaydı `pcview` tutar).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PcOptions {
    /// Uzaktaki ses burada çalar.
    pub sound: bool,
    /// Ses buraya gelirken uzak hoparlör susar.
    pub mute: bool,
    /// Pano ve dosyalar.
    pub share: bool,
    /// 120 kare/sn.
    pub fast: bool,
}

#[derive(Default)]
pub(super) struct Pc {
    options: Mutex<PcOptions>,
    /// Karşı tarafın bildirdiği `CAP_*`; 0 bildirmedi (eski sürüm).
    caps: AtomicU8,
    audio: Mutex<Option<Output>>,
    /// Gelen ses (bayt); testler için de okunur.
    heard: AtomicUsize,
    parts: Mutex<ClipParts>,
    clip: Mutex<Option<Clip>>,
    /// Vazgeçilince artar.
    cancel: AtomicU32,
    /// Giden dosyalar: gönderilen ve toplam bayt.
    sending: Mutex<Option<(u64, u64, Busy)>>,
    /// Alınan dosyaların toplamı.
    incoming: Mutex<Option<(u64, Busy)>>,
}

impl Pc {
    fn has(&self, cap: u8) -> bool {
        self.caps.load(Ordering::SeqCst) & cap != 0
    }

    fn options(&self) -> PcOptions {
        *self.options.lock().unwrap()
    }
}

/// Pano ve dosya alışverişi iki tarafta da açık mı.
pub(super) fn shares(shared: &Shared) -> bool {
    shared.pc.options().share && shared.pc.has(CAP_SHARE)
}

pub(super) fn session_opened(shared: &Shared) {
    let pc = &shared.pc;
    pc.caps.store(0, Ordering::SeqCst);
    pc.heard.store(0, Ordering::SeqCst);
    *pc.parts.lock().unwrap() = ClipParts::default();
    *pc.clip.lock().unwrap() = None;
}

pub(super) fn session_ended(shared: &Shared) {
    let pc = &shared.pc;
    pc.caps.store(0, Ordering::SeqCst);
    let old = pc.audio.lock().unwrap().take();
    drop(old);
    *pc.incoming.lock().unwrap() = None;
    shared.extra.fps.store(0, Ordering::SeqCst);
    shared.extra.rtt.store(0, Ordering::SeqCst);
}

fn send(shared: &Shared, m: Vec<u8>) {
    if let Some(tx) = &shared.inner.lock().unwrap().tx {
        let _ = tx.send(m);
    }
}

/// Seçenekleri karşı tarafa bildirir; sesi açar ya da kapatır.
fn apply(shared: &Shared) {
    let pc = &shared.pc;
    if pc.caps.load(Ordering::SeqCst) == 0 {
        return;
    }
    let o = pc.options();
    let sound = o.sound && pc.has(CAP_AUDIO);
    let bit = |on: bool, b: u8| if on { b } else { 0 };
    let bits = bit(sound, pcshare::BIT_AUDIO) | bit(sound && o.mute && pc.has(CAP_MUTE), pcshare::BIT_MUTE) | bit(shares(shared), pcshare::BIT_FILES);
    let old = {
        let mut audio = pc.audio.lock().unwrap();
        if sound && audio.is_none() {
            *audio = Some(Output::new());
        }
        if sound { None } else { audio.take() }
    };
    drop(old);
    send(shared, vec![pcshare::MSG_FEATURES, bits]);
    send(shared, vec![pcshare::MSG_CLIP_ENABLE, u8::from(shares(shared))]);
    send(shared, vec![pcshare::MSG_QUALITY, bit(o.fast && pc.has(CAP_FAST), 3), 0]);
}

/// Karşı taraf yeteneklerini bildirdi (oturum başında ve orada izin değişince).
pub(super) fn set_caps(shared: &Shared, caps: u8) {
    let before = shares(shared);
    shared.pc.caps.store(caps, Ordering::SeqCst);
    apply(shared);
    if shares(shared) != before {
        more::refresh_offer(shared);
    }
}

/// Ses, pano ve dosya panosu; gerisi (Mac'e özgü iletiler) yok sayılır.
pub(super) fn receive(shared: &Arc<Shared>, m: &[u8], notify: isize) {
    let pc = &shared.pc;
    match m[0] {
        pcshare::MSG_AUDIO => {
            if let Some(out) = pc.audio.lock().unwrap().as_ref() {
                out.push(&m[1..]);
                pc.heard.fetch_add(m.len() - 1, Ordering::SeqCst);
            }
        }
        pcshare::MSG_CLIP => {
            let clip = pc.parts.lock().unwrap().push(m);
            if let Some(clip) = clip.filter(|_| shares(shared)) {
                *pc.clip.lock().unwrap() = Some(clip);
                unsafe {
                    let _ = PostMessageW(HWND(notify as _), WM_APP_CLIP, WPARAM(0), LPARAM(0));
                }
            }
        }
        // Dosya panosu: istendi, liste, kopyalandı.
        0x3F..=0x41 if shares(shared) => {
            more::receive(shared, m, notify);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// Dosyalar

fn connected(shared: &Shared) -> bool {
    shared.inner.lock().unwrap().tx.is_some()
}

/// Gönderim başladı; `finish`e dek ilerleme gösterilir.
pub(super) fn start(shared: &Shared, total: u64) {
    if shared.kind == Kind::Pc {
        *shared.pc.sending.lock().unwrap() = Some((0, total, Busy::new()));
    }
}

pub(super) fn finish(shared: &Shared) {
    *shared.pc.sending.lock().unwrap() = None;
}

/// Her parçadan önce: karşıdaki ekran kilitliyken (yazma orada durur) bekler, ilerlemeyi yazar. Vazgeçildiyse ya da
/// bağlantı bittiyse false. Mac'te etkisiz.
pub(super) fn step(shared: &Shared, cancel: u32) -> bool {
    if shared.kind != Kind::Pc {
        return true;
    }
    let pc = &shared.pc;
    let go = || pc.cancel.load(Ordering::SeqCst) == cancel && connected(shared);
    while matches!(shared.pc_screen.load(Ordering::SeqCst), 1 | 2) && go() {
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some((done, total, _)) = pc.sending.lock().unwrap().as_mut() {
        *done = (*done + CHUNK as u64).min(*total);
    }
    go()
}

pub(super) fn ticket(shared: &Shared) -> u32 {
    shared.pc.cancel.load(Ordering::SeqCst)
}

/// Alınacak liste geldi.
pub(super) fn listed(shared: &Shared, total: u64) {
    *shared.pc.incoming.lock().unwrap() = Some((total, Busy::new()));
}

impl Mac {
    pub fn set_pc_options(&self, o: PcOptions) {
        let before = shares(&self.shared);
        if std::mem::replace(&mut *self.shared.pc.options.lock().unwrap(), o) == o {
            return;
        }
        apply(&self.shared);
        if shares(&self.shared) != before {
            more::refresh_offer(&self.shared);
        }
    }

    /// Bağlıyken karşı tarafın yetenekleri (`CAP_*`); 0: bildirmedi.
    pub fn pc_caps(&self) -> u8 {
        self.shared.pc.caps.load(Ordering::SeqCst)
    }

    pub fn pc_shares(&self) -> bool {
        self.connected() && shares(&self.shared)
    }

    #[cfg(test)]
    pub fn pc_heard(&self) -> usize {
        self.shared.pc.heard.load(Ordering::SeqCst)
    }

    /// Karşıda kopyalanan, panoya yazılmayı bekleyen içerik.
    pub fn take_pc_clip(&self) -> Option<Clip> {
        self.shared.pc.clip.lock().unwrap().take()
    }

    /// Süren aktarım: gönderiliyor mu, biten ve toplam bayt.
    pub fn pc_progress(&self) -> Option<(bool, u64, u64)> {
        if let Some((done, total, _)) = self.shared.pc.sending.lock().unwrap().as_ref() {
            return Some((true, *done, *total));
        }
        let total = self.shared.pc.incoming.lock().unwrap().as_ref().map(|i| i.0)?;
        let left = self.shared.incoming.lock().unwrap().as_ref().map(|d| d.left.iter().fold(0u64, |sum, n| sum.saturating_add(*n)))?;
        Some((false, total.saturating_sub(left), total))
    }

    /// Süren aktarımdan vazgeçer: yarım dosyalar iki tarafta da silinir.
    pub fn pc_cancel(&self) {
        let s = &self.shared;
        s.pc.cancel.fetch_add(1, Ordering::SeqCst);
        *s.pc.incoming.lock().unwrap() = None;
        let incoming = s.incoming.lock().unwrap().take();
        if let Some(d) = incoming {
            self.send(vec![pcshare::MSG_PC_STOP]);
            self.forget_copied();
            drop(d.files);
            let _ = std::fs::remove_dir_all(&d.dir);
        }
    }

    /// Alınan dosyalar pencerece alındı.
    pub fn pc_received(&self) {
        *self.shared.pc.incoming.lock().unwrap() = None;
    }
}

/// `Mac::send_files`in Windows bilgisayar hâli: ilerleme, vazgeçme ve kilitte duraklama ile.
pub(super) fn send_files(shared: Arc<Shared>, tx: Sender<Vec<u8>>, queued: Arc<AtomicUsize>, notify: isize, paths: Vec<PathBuf>, x: u16, y: u16) {
    let say = |text: String| {
        *shared.note.lock().unwrap() = Some(text);
        post_files(notify, FILES_NOTE);
    };
    let cancel = ticket(&shared);
    let mut files = list_files(&paths);
    if files.len() > MAX_ITEMS {
        say(tf("En çok {} dosya kopyalanır; kalanlar gönderilmedi.", "At most {} files are copied; the rest were not sent.", &[&MAX_ITEMS]));
    }
    files.truncate(MAX_ITEMS);
    if files.is_empty() {
        say(i18n::t("Gönderilecek dosya yok.", "There are no files to send.").into());
        return;
    }
    start(&shared, files.iter().filter_map(|(p, _)| p.metadata().ok()).fold(0, |sum, m| sum + m.len()));
    let batch = crypto::random::<4>().map_or(1, u32::from_be_bytes);
    shared.batches.lock().unwrap().insert(batch, Batch { expected: files.len(), ..Default::default() });
    let wanted = || step(&shared, cancel);
    let cancelled = || ticket(&shared) != cancel;
    for (path, rel) in files {
        let id = NEXT_FILE_ID.fetch_add(1, Ordering::SeqCst);
        match send_file(&tx, &queued, batch, id, &path, &rel, x, y, &wanted) {
            Sent::Done => {}
            Sent::Skipped => {
                let mut batches = shared.batches.lock().unwrap();
                if let Some(entry) = batches.get_mut(&batch) {
                    entry.expected -= 1;
                }
                finish_batch(&shared, &mut batches, batch, None, notify);
            }
            Sent::Broken => {
                if let Some(entry) = shared.batches.lock().unwrap().get_mut(&batch) {
                    entry.broken += 1;
                }
                if tx.send(put_end(id)).is_err() {
                    break;
                }
            }
            Sent::Closed => break,
        }
        if cancelled() {
            break;
        }
    }
    finish(&shared);
    if cancelled() || !connected(&shared) {
        shared.batches.lock().unwrap().remove(&batch);
    }
}

// ---------------------------------------------------------------------------------------------
// Bildirim metinleri (Mac'inkilerin karşılığı)

pub(super) fn refused_note(n: usize) -> String {
    tf(
        "{} dosya öbür bilgisayara yazılamadı (izin kapalı, uygunsuz ad ya da dolu disk).",
        "{} files could not be written on the other computer (sharing is off there, unsuitable name or full disk).",
        &[&n],
    )
}

pub(super) fn broken_note(done: usize, broken: usize) -> String {
    tf("Öbür bilgisayara kopyalanan: {}, okunamayan: {} dosya", "Copied to the other computer: {}, unreadable: {} files", &[&done, &broken])
}

pub(super) fn done_note(n: usize, folder: &str) -> String {
    tf("Öbür bilgisayara kopyalandı: {} dosya → {}", "Copied to the other computer: {} files → {}", &[&n, &macextra::clean_text(folder, 80)])
}

pub(super) fn receive_failed() -> &'static str {
    i18n::t("Öbür bilgisayardan dosyalar alınamadı.", "Could not receive files from the other computer.")
}

pub(super) fn receive_partial(n: usize) -> String {
    tf("Öbür bilgisayardan alınamayan dosya: {}", "Files that could not be received from the other computer: {}", &[&n])
}

pub(super) fn paste_failed() -> &'static str {
    i18n::t("Kopyalanan dosyalar öbür bilgisayara gönderilemedi.", "The copied files could not be sent to the other computer.")
}
