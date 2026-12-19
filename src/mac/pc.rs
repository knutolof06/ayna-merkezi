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

/// Karşı taraf istemeden ve kullanıcının bir hareketi olmadan olabilecekler sınırlıdır: paylaşan bilgisayar ele
/// geçirilmiş olabilir.
///
/// - Buradaki dosyalar (`0x3F WANT`): iletilen her Ctrl+V için bir kez, bu süre içinde istenebilir.
const PASTE_KEY: Duration = Duration::from_secs(10);
/// - Orada kopyalandı haberi bu süre içinde iletilen bir kopyalama hareketine (Ctrl+C, sağ tık menüsü) bağlıysa
///   kullanıcı istemiş sayılır; her hareket bir haber içindir.
const COPY_GESTURE: Duration = Duration::from_secs(15);
/// - Kopyalayıp hemen pencereden çıkan kullanıcıya içerik yine ulaşsın.
const COPY_FRESH: Duration = Duration::from_secs(3);
/// - Arka plandayken gelen içerik pencere öne gelene dek en çok bu kadar bekler.
pub const HOLD: Duration = Duration::from_secs(60);
/// - Hareketsiz alınan dosyalar oturum başına en çok bu kadardır (tek kopya `SMALL_COPY`).
const AUTO_TOTAL: u64 = 100 << 20;
/// Boş dosyalar da sınırdan yer.
const FILE_COST: u64 = 4096;

/// Karşıda kopyalanan dosyalarla ne yapılacağı.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fetch {
    /// Hemen, kendiliğinden (küçük).
    Auto,
    /// Kullanıcı orada kopyalayıp bu pencereden ayrıldı: yapıştıracak.
    Asked,
    Wait,
    TooBig,
    /// Büyük ama kullanıcının kopyaladığı bilinmiyor: alınmaz.
    Unasked,
    Forget,
}

/// `front`: izleyici penceresi önde; `asked`: kopyalama hareketine bağlı; `room`: kendiliğinden alma payı var.
fn plan(front: bool, asked: bool, age: Duration, bytes: u64, room: bool) -> Fetch {
    if bytes <= SMALL_COPY && room && (front || (asked && age < COPY_FRESH)) {
        Fetch::Auto
    } else if front {
        Fetch::Wait
    } else if asked {
        if bytes > LARGE_COPY { Fetch::TooBig } else { Fetch::Asked }
    } else if bytes > SMALL_COPY || !room {
        Fetch::Unasked
    } else if age < HOLD {
        Fetch::Wait
    } else {
        Fetch::Forget
    }
}

/// Bir gönderim; `finish` yalnız kendi ilerlemesini kaldırır.
pub(super) struct Sending {
    id: u32,
    _busy: Option<Busy>,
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
    /// Karşıdan gelen son içerik ve ne zaman geldiği.
    clip: Mutex<Option<(Clip, Instant)>>,
    /// İletilen son Ctrl+V (kullanılınca silinir), kopyalama hareketi (bir habere bağlanınca silinir) ve son Ctrl+C.
    paste_key: Mutex<Option<Instant>>,
    copy_gesture: Mutex<Option<Instant>>,
    copy_key: Mutex<Option<Instant>>,
    /// Son "kopyalandı" haberi: kullanıcının hareketine mi bağlı, ne zaman geldi.
    copied: Mutex<Option<(bool, Instant)>>,
    /// İstenen listenin en büyük toplamı ve kendiliğinden mi istendiği.
    allowed: Mutex<(u64, bool)>,
    /// Bu oturumda kendiliğinden alınan bayt.
    auto_used: Mutex<u64>,
    next_sending: AtomicU32,
    /// Vazgeçilince artar.
    cancel: AtomicU32,
    /// Giden dosyalar: hangi gönderim, gönderilen ve toplam bayt.
    sending: Mutex<Option<(u32, u64, u64)>>,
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
    for gesture in [&pc.paste_key, &pc.copy_gesture, &pc.copy_key] {
        *gesture.lock().unwrap() = None;
    }
    *pc.copied.lock().unwrap() = None;
    *pc.auto_used.lock().unwrap() = 0;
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
                *pc.clip.lock().unwrap() = Some((clip, Instant::now()));
                unsafe {
                    let _ = PostMessageW(HWND(notify as _), WM_APP_CLIP, WPARAM(0), LPARAM(0));
                }
            }
        }
        more::MSG_WANT if shares(shared) => {
            let asked = pc.paste_key.lock().unwrap().take().is_some_and(|t| t.elapsed() < PASTE_KEY);
            if asked {
                more::wanted(shared, notify);
            } else {
                util::log("Öbür bilgisayar Ctrl+V olmadan dosya istedi: gönderilmedi.");
            }
        }
        more::MSG_COPIED if shares(shared) => {
            let asked = pc.copy_gesture.lock().unwrap().take().is_some_and(|t| t.elapsed() < COPY_GESTURE);
            *pc.copied.lock().unwrap() = Some((asked, Instant::now()));
            more::receive(shared, m, notify);
        }
        more::MSG_LIST if shares(shared) => {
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

/// Gönderim başladı; `finish`e dek ilerleme gösterilir (iki gönderim üst üsteyse sonuncununki).
pub(super) fn start(shared: &Shared, total: u64) -> Sending {
    if shared.kind != Kind::Pc {
        return Sending { id: 0, _busy: None };
    }
    let id = shared.pc.next_sending.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
    *shared.pc.sending.lock().unwrap() = Some((id, 0, total));
    Sending { id, _busy: Some(Busy::new()) }
}

pub(super) fn finish(shared: &Shared, s: Sending) {
    let _ = shared.pc.sending.lock().unwrap().take_if(|x| x.0 == s.id);
}

/// Gönderim sürmeli mi: vazgeçilmedi, bağlantı ve paylaşım açık. Mac'te hep true.
pub(super) fn going(shared: &Shared, cancel: u32) -> bool {
    shared.kind != Kind::Pc || (ticket(shared) == cancel && shares(shared) && connected(shared))
}

/// Yapıştırma için gönderilebilecek en büyük kopya aşıldı: karşıdaki bekleyiş biter, kullanıcıya söylenir.
pub(super) fn too_big(shared: &Shared, bytes: u64, notify: isize) -> bool {
    if shared.kind != Kind::Pc || bytes <= LARGE_COPY {
        return false;
    }
    more::withdraw(shared);
    let text = i18n::t("Kopyalanan dosyalar 2 GB'tan büyük: sürükleyip bırakın.", "The copied files are over 2 GB: drag and drop them instead.");
    *shared.note.lock().unwrap() = Some(text.into());
    post_files(notify, FILES_NOTE);
    true
}

/// Gelen liste alınabilir mi. Sınır karşının bildirdiği boyuta değil, isteğin türüne bağlıdır; kendiliğinden alınan
/// liste oturumun payından düşülür.
pub(super) fn admit(shared: &Shared, files: usize, bytes: u64) -> bool {
    let pc = &shared.pc;
    let (limit, auto) = *pc.allowed.lock().unwrap();
    if bytes > limit {
        return false;
    }
    if auto {
        let mut used = pc.auto_used.lock().unwrap();
        let after = used.saturating_add(bytes).saturating_add(files as u64 * FILE_COST);
        if after > AUTO_TOTAL {
            return false;
        }
        *used = after;
    }
    true
}

/// Her parçadan önce: karşıdaki ekran kilitliyken (yazma orada durur) bekler, ilerlemeyi yazar; sürmeyecekse false.
/// Mac'te etkisiz.
pub(super) fn step(shared: &Shared, cancel: u32, s: &Sending) -> bool {
    if shared.kind != Kind::Pc {
        return true;
    }
    while matches!(shared.pc_screen.load(Ordering::SeqCst), 1 | 2) && going(shared, cancel) {
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some((_, done, total)) = shared.pc.sending.lock().unwrap().as_mut().filter(|x| x.0 == s.id) {
        *done = (*done + CHUNK as u64).min(*total);
    }
    going(shared, cancel)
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

    /// Karşıda kopyalanan, panoya yazılmayı bekleyen son içerik. `front` (izleyici önde) değilken ve kullanıcı az önce
    /// orada kopyalamadıysa bekler; uzun bekleyen düşer.
    pub fn take_pc_clip(&self, front: bool) -> Option<Clip> {
        let pc = &self.shared.pc;
        let mut clip = pc.clip.lock().unwrap();
        if clip.as_ref().is_some_and(|c| c.1.elapsed() > HOLD) {
            *clip = None;
        }
        if front || self.just_copied() { clip.take().map(|c| c.0) } else { None }
    }

    /// Kullanıcı az önce bu pencerede Ctrl+C'ye bastı.
    fn just_copied(&self) -> bool {
        self.shared.pc.copy_key.lock().unwrap().is_some_and(|t| t.elapsed() < COPY_FRESH)
    }

    /// Burada daha yeni bir şey kopyalandı: bekleyen eskidi.
    pub fn drop_pc_clip(&self) {
        *self.shared.pc.clip.lock().unwrap() = None;
    }

    /// Kullanıcının bu penceredeki tuşu karşıya iletildi (Mac tuş kodu; `ctrl`: basılı tek değiştirici Ctrl).
    pub fn pc_key(&self, code: u16, ctrl: bool) {
        let now = Some(Instant::now());
        match code {
            // V
            0x09 if ctrl => *self.shared.pc.paste_key.lock().unwrap() = now,
            // C, X
            0x08 | 0x07 if ctrl => {
                *self.shared.pc.copy_gesture.lock().unwrap() = now;
                *self.shared.pc.copy_key.lock().unwrap() = now;
            }
            _ => {}
        }
    }

    /// Sağ tık iletildi: menüden kopyalanabilir.
    pub fn pc_menu_click(&self) {
        *self.shared.pc.copy_gesture.lock().unwrap() = Some(Instant::now());
    }

    /// Karşıda kopyalanan dosyalar için yapılacak iş ve dosya sayısı; haber yoksa `None`.
    pub fn pc_fetch_plan(&self, front: bool) -> Option<(Fetch, u16)> {
        let (count, bytes) = self.copied()?;
        let (asked, at) = (*self.shared.pc.copied.lock().unwrap())?;
        let cost = bytes.saturating_add(count as u64 * FILE_COST);
        let room = self.shared.pc.auto_used.lock().unwrap().saturating_add(cost) <= AUTO_TOTAL;
        Some((plan(front, asked, at.elapsed(), bytes, room), count))
    }

    /// Listeyi ister; `auto`: kullanıcı istemeden (dar sınırla).
    pub fn pc_fetch(&self, auto: bool) -> bool {
        *self.shared.pc.allowed.lock().unwrap() = (if auto { SMALL_COPY } else { LARGE_COPY }, auto);
        self.request_copied()
    }

    /// İnen dosyalar pencere arkadayken de panoya yazılabilir mi: kullanıcı istedi ya da az önce orada kopyaladı.
    pub fn pc_asked(&self) -> bool {
        !self.shared.pc.allowed.lock().unwrap().1 || self.just_copied()
    }

    /// Süren aktarım: gönderiliyor mu, biten ve toplam bayt.
    pub fn pc_progress(&self) -> Option<(bool, u64, u64)> {
        if let Some((_, done, total)) = self.shared.pc.sending.lock().unwrap().as_ref() {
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
    let job = start(&shared, files.iter().filter_map(|(p, _)| p.metadata().ok()).fold(0, |sum, m| sum + m.len()));
    let batch = crypto::random::<4>().map_or(1, u32::from_be_bytes);
    shared.batches.lock().unwrap().insert(batch, Batch { expected: files.len(), ..Default::default() });
    let wanted = || step(&shared, cancel, &job);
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
        if !going(&shared, cancel) {
            break;
        }
    }
    let stopped = !going(&shared, cancel);
    finish(&shared, job);
    if stopped {
        let unfinished = shared.batches.lock().unwrap().remove(&batch).is_some();
        // Vazgeçildiyse ve bağlantı koptuysa zaten söylendi.
        if unfinished && connected(&shared) && ticket(&shared) == cancel {
            say(i18n::t("Aktarım durdu: dosya paylaşımı kapandı.", "The transfer stopped: file sharing was turned off.").into());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Kullanıcı bir şey yapmadan yalnız küçük kopya, yalnız pencere öndeyken alınır.
    #[test]
    fn files_are_fetched_only_when_expected() {
        let (now, soon, late) = (Duration::ZERO, Duration::from_secs(10), HOLD);
        let (small, big, huge) = (SMALL_COPY, SMALL_COPY + 1, LARGE_COPY + 1);
        assert_eq!(plan(true, false, now, small, true), Fetch::Auto);
        assert_eq!(plan(false, true, now, small, true), Fetch::Auto, "kopyalayıp hemen ayrıldı");
        // Arka planda kendiliğinden hiçbir şey alınmaz.
        assert_eq!(plan(false, false, now, small, true), Fetch::Wait);
        assert_eq!(plan(false, false, late, small, true), Fetch::Forget);
        assert_eq!(plan(false, false, now, big, true), Fetch::Unasked);
        assert_eq!(plan(false, false, now, small, false), Fetch::Unasked, "oturum payı bitti");
        // Büyükler yalnız kullanıcı orada kopyalayıp ayrılınca.
        assert_eq!(plan(true, true, now, big, true), Fetch::Wait);
        assert_eq!(plan(true, false, now, big, true), Fetch::Wait);
        assert_eq!(plan(false, true, soon, big, true), Fetch::Asked);
        assert_eq!(plan(false, true, soon, small, false), Fetch::Asked);
        assert_eq!(plan(false, true, now, huge, true), Fetch::TooBig);
    }

    /// Sınır karşının bildirdiğine değil isteğin türüne bağlı; kendiliğinden alınanlar oturum boyunca toplanır.
    #[test]
    fn automatic_copies_have_a_budget() {
        let m = Mac::new_pc(HWND::default());
        let (s, pc) = (&m.shared, &m.shared.pc);
        *pc.allowed.lock().unwrap() = (SMALL_COPY, true);
        assert!(!admit(s, 1, SMALL_COPY + 1), "tek kopya sınırı");
        for _ in 0..3 {
            assert!(admit(s, 1, SMALL_COPY));
        }
        assert!(!admit(s, 1, SMALL_COPY), "oturum toplamı");
        *pc.auto_used.lock().unwrap() = 0;
        let empty = (0..1000).take_while(|_| admit(s, MAX_ITEMS, 0)).count();
        assert!((1..20).contains(&empty), "boş dosyalar da sınırlı: {empty}");
        // Kullanıcının istediği paydan düşmez ama o da sınırlıdır.
        *pc.allowed.lock().unwrap() = (LARGE_COPY, false);
        assert!(admit(s, 1, LARGE_COPY) && !admit(s, 1, LARGE_COPY + 1));
    }

    /// Arka plandayken yalnız son içerik, kısa süre bekletilir; az önce orada Ctrl+C basıldıysa hemen verilir.
    #[test]
    fn clipboard_waits_for_the_window() {
        let m = Mac::new_pc(HWND::default());
        let put = |s: &str, age: u64| {
            *m.shared.pc.clip.lock().unwrap() = Instant::now().checked_sub(Duration::from_secs(age)).map(|t| (Clip::Text(s.into()), t));
        };
        put("iki", 0);
        assert_eq!(m.take_pc_clip(false), None);
        assert_eq!(m.take_pc_clip(true), Some(Clip::Text("iki".into())));
        assert_eq!(m.take_pc_clip(true), None);
        put("eski", 61);
        assert_eq!(m.take_pc_clip(true), None, "uzun bekleyen düşer");
        put("ölü", 0);
        m.drop_pc_clip();
        assert_eq!(m.take_pc_clip(true), None);
        put("kopya", 0);
        m.pc_key(0x08, false);
        assert_eq!(m.take_pc_clip(false), None, "Ctrl'süz C");
        m.pc_key(0x08, true);
        assert_eq!(m.take_pc_clip(false), Some(Clip::Text("kopya".into())));
    }

    /// Bir gönderimin bitişi, üstüne binen öbürünün ilerlemesini silmez.
    #[test]
    fn overlapping_sends_keep_their_progress() {
        let m = Mac::new_pc(HWND::default());
        let a = start(&m.shared, 100);
        let b = start(&m.shared, 200);
        finish(&m.shared, a);
        assert_eq!(m.pc_progress(), Some((true, 0, 200)));
        finish(&m.shared, b);
        assert_eq!(m.pc_progress(), None);
    }
}
