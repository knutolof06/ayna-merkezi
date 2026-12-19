//! Mac oturumunun ek iletileri: dosya panosu (Ctrl+C / Ctrl+V), Mac'te dosya arama, bir Mac uygulamasının
//! ayrı penceresi.
//!
//! Kopyalanan dosyalar hemen taşınmaz, yalnız bildirilir. Windows'ta kopyalanan dosyalar Mac'te
//! yapıştırılınca (ya da küçükse Mac penceresi öne gelince) gider; Mac'te kopyalananları Windows ister.

use super::*;

// Windows → Mac
/// Windows panosunda dosya var [1] ya da artık yok [0].
const MSG_OFFER: u8 = 0x41;
/// Sıradaki toplu iş [toplu iş u32] yapıştırma içindir; bittiğinde [toplu iş u32][tamam].
const MSG_PASTE_BATCH: u8 = 0x42;
const MSG_PASTE_END: u8 = 0x43;
/// Mac'te kopyalanan dosyaların listesini iste.
const MSG_LIST_COPIED: u8 = 0x44;
/// Mac'te dosya ara [sıra u32][metin]; bulunanla ne yapılacağı [sıra u32][no u16][0 aç | 1 indir | 2 Finder'da göster].
const MSG_FIND: u8 = 0x45;
const MSG_FOUND_DO: u8 = 0x46;
/// Uygulama penceresi: [0] kapat, [1][yol] aç; boyut [gen u16][yük u16]; duraklat [açık]; anahtar kare.
const MSG_APPWIN: u8 = 0x47;
const MSG_APPWIN_SIZE: u8 = 0x48;
const MSG_APPWIN_PAUSE: u8 = 0x49;
const MSG_APPWIN_KEY: u8 = 0x4A;
// Mac → Windows
/// Mac'te yapıştırıldı: Windows'ta kopyalanan dosyalar istenir.
pub(super) const MSG_WANT: u8 = 0x3F;
/// İstenen dosya listesi [1 pano | 2 indirme][gövde `MSG_DRAG_LIST` gibi].
pub(super) const MSG_LIST: u8 = 0x40;
/// Mac'te dosya kopyalandı [sayı u16][bayt u64]; sayı 0: artık yok.
pub(super) const MSG_COPIED: u8 = 0x41;
/// Arama sonucu [sıra u32][n u16]([klasör][boy u64][uz. u16][yol])×n.
const MSG_FOUND: u8 = 0x42;
const MSG_APPWIN_VIDEO: u8 = 0x43;
/// Uygulama penceresinin görüntü boyutu [gen][yük][piksel/nokta] ya da kapandı [0][0][neden].
const MSG_APPWIN_STATE: u8 = 0x44;

/// Bundan küçük kopyalar yapıştırma beklenmeden taşınır.
pub const SMALL_COPY: u64 = 25 << 20;
const SMALL_COUNT: usize = 200;
/// Bundan büyüğü pano yerine sürükleyerek taşınır.
pub const LARGE_COPY: u64 = 2 << 30;
/// Arama sonucu en çok.
const MAX_FOUND: usize = 30;

/// Fare ve klavyenin bulunduğu pencere (0x19 TARGET). 1 eski iPhone penceresiydi: ayrılmış, numaralar
/// Mac ajanıyla ortak olduğu için değişmez.
pub const TARGET_MAC: u8 = 0;
pub const TARGET_APP: u8 = 2;

/// Mac'ten alınan dosyalar ne için.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    Drag,
    Clip,
    Download,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub path: String,
    pub folder: bool,
    pub size: u64,
}

impl Found {
    pub fn name(&self) -> &str {
        self.path.trim_end_matches('/').rsplit('/').next().unwrap_or(&self.path)
    }

    /// İçinde bulunduğu klasör ("/Users/ad" yerine "~").
    pub fn place(&self) -> String {
        let dir = self.path.trim_end_matches('/').rsplit_once('/').map_or("", |(d, _)| d);
        match dir.strip_prefix("/Users/").map(|r| r.split_once('/').map_or("", |(_, rest)| rest)) {
            Some("") => "~".into(),
            Some(rest) => format!("~/{rest}"),
            None => dir.into(),
        }
    }
}

#[derive(Default)]
pub(super) struct More {
    /// Windows panosundaki dosyalar (Mac'e bildirildi).
    offer: Mutex<Vec<PathBuf>>,
    /// Her kopyalamada artar: eski kopyanın gönderimi durur.
    offer_serial: AtomicU32,
    /// Süren gönderimin kopya numarası (0: yok); aynı kopya iki kez gönderilmez.
    pasting: AtomicU32,
    /// Mac'te yapıştırıldı: ön gönderim kopyayı büyük bulup bıraksa da gönderilir.
    paste_wanted: AtomicBool,
    /// Mac'e tamamı gitmiş olan kopya.
    pasted: AtomicU32,
    /// Mac'te kopyalanmış, henüz alınmamış dosyalar: sayı ve bayt.
    copied: Mutex<Option<(u16, u64)>>,
    list_asked: AtomicBool,
    download_asked: AtomicBool,
    find_serial: AtomicU32,
    found: Mutex<(u32, Vec<Found>)>,
    /// Ayrı penceresi istenen uygulamanın yolu.
    app: Mutex<Option<String>>,
    pub(super) app_player: Mutex<Option<Player>>,
    app_size: Mutex<Option<(u16, u16)>>,
    /// Nokta başına piksel (Mac ekranının ölçeği).
    app_scale: AtomicU8,
    app_paused: AtomicBool,
    /// Windows penceresinin son istenen boyutu (yeniden bağlanınca yinelenir).
    app_wanted: Mutex<Option<(u16, u16)>>,
}

impl More {
    /// İstenen liste boş geldi (dosya silinmiş ya da kopya değişmiş).
    pub(super) fn nothing_listed(&self, purpose: Purpose) {
        if purpose == Purpose::Clip {
            *self.copied.lock().unwrap() = None;
        }
    }

    /// Kendiliğinden alınabilecek en büyük pano kopyası (Mac'in bildirdiğine göre).
    pub(super) fn copied_limit(&self) -> u64 {
        match *self.copied.lock().unwrap() {
            Some((_, bytes)) if bytes > SMALL_COPY => LARGE_COPY,
            _ => SMALL_COPY,
        }
    }

    pub(super) fn app_open(&self) -> bool {
        self.app.lock().unwrap().is_some()
    }
}

/// Oyun kipi: ayar değişmeden görüntü 1080p.
static GAME: AtomicBool = AtomicBool::new(false);

/// Mac'e bildirilen görüntü kalitesi (MSG_QUALITY).
pub(super) fn effective_quality() -> u8 {
    let q = if GAME.load(Ordering::SeqCst) { 0 } else { quality() };
    if features::Feature::Fps120.on() {
        q + 3
    } else {
        q
    }
}

fn shares_files(shared: &Shared) -> bool {
    if shared.kind == Kind::Pc {
        return pc::shares(shared);
    }
    features::Feature::ClipFiles.on() && crate::clipboard::enabled()
}

/// Mac'e bildirilen çözücü yetenekleri (MSG_QUALITY'nin ikinci baytı): 1 = HEVC.
pub(super) fn decoders() -> u8 {
    u8::from(crate::gst::hevc_available())
}

/// Oturum açılışında yinelenenler.
pub(super) fn session_opened(shared: &Shared, tx: &Sender<Vec<u8>>) {
    let m = &shared.more;
    *m.copied.lock().unwrap() = None;
    m.pasting.store(0, Ordering::SeqCst);
    m.paste_wanted.store(false, Ordering::SeqCst);
    m.pasted.store(0, Ordering::SeqCst);
    if !m.offer.lock().unwrap().is_empty() && shares_files(shared) {
        let _ = tx.send(vec![MSG_OFFER, 1]);
    }
    if let Some(path) = m.app.lock().unwrap().clone() {
        *m.app_size.lock().unwrap() = None;
        let _ = tx.send(app_open_message(&path));
        if let Some((w, h)) = *m.app_wanted.lock().unwrap() {
            let _ = tx.send(app_size_message(w, h));
        }
        let _ = tx.send(vec![MSG_APPWIN_PAUSE, u8::from(m.app_paused.load(Ordering::SeqCst))]);
    }
}

/// Paylaşım açıldı ya da kapandı: karşı taraftaki teklif buna göre yenilenir.
pub(super) fn refresh_offer(shared: &Shared) {
    let m = &shared.more;
    let any = !m.offer.lock().unwrap().is_empty();
    if any {
        m.offer_serial.fetch_add(1, Ordering::SeqCst);
    }
    let shares = shares_files(shared);
    if let Some(tx) = &shared.inner.lock().unwrap().tx {
        let _ = tx.send(vec![MSG_OFFER, u8::from(any && shares)]);
    }
    if !shares {
        *m.copied.lock().unwrap() = None;
    }
}

/// Windows bilgisayarda Ctrl+V'ye basıldı (`pc` denetledi): kopya gönderilir; tamamı gitmişse yeniden gitmez.
pub(super) fn wanted(shared: &Arc<Shared>, notify: isize) {
    shared.more.paste_wanted.store(true, Ordering::SeqCst);
    paste(shared, notify, false);
}

/// Karşı taraftaki teklif geri alınır.
pub(super) fn withdraw(shared: &Shared) {
    if let Some(tx) = &shared.inner.lock().unwrap().tx {
        let _ = tx.send(vec![MSG_OFFER, 0]);
    }
}

pub(super) fn session_ended(shared: &Shared) {
    let m = &shared.more;
    *m.copied.lock().unwrap() = None;
    m.list_asked.store(false, Ordering::SeqCst);
    m.download_asked.store(false, Ordering::SeqCst);
    // Süren gönderim kapanan kanalda kendiliğinden durur.
    m.pasting.store(0, Ordering::SeqCst);
    m.paste_wanted.store(false, Ordering::SeqCst);
}

fn app_open_message(path: &str) -> Vec<u8> {
    let mut m = vec![MSG_APPWIN, 1];
    m.extend_from_slice(path.as_bytes());
    m
}

fn app_size_message(w: u16, h: u16) -> Vec<u8> {
    let mut m = vec![MSG_APPWIN_SIZE];
    m.extend_from_slice(&w.to_be_bytes());
    m.extend_from_slice(&h.to_be_bytes());
    m
}

/// Kopyalanan dosyaları Mac'in hazırlık klasörüne gönderir. `only_small`: büyükse hiç göndermez
/// (Mac'te yapıştırılınca gider).
fn paste(shared: &Arc<Shared>, notify: isize, only_small: bool) {
    let m = &shared.more;
    let serial = m.offer_serial.load(Ordering::SeqCst);
    let paths = m.offer.lock().unwrap().clone();
    if paths.is_empty() || !shares_files(shared) || m.pasted.load(Ordering::SeqCst) == serial {
        return;
    }
    let Some(tx) = shared.inner.lock().unwrap().tx.clone() else { return };
    let queued = shared.queued.lock().unwrap().clone();
    if m.pasting.swap(serial, Ordering::SeqCst) == serial {
        return;
    }
    let shared = shared.clone();
    std::thread::spawn(move || {
        let m = &shared.more;
        let free = || {
            let _ = m.pasting.compare_exchange(serial, 0, Ordering::SeqCst, Ordering::SeqCst);
        };
        let mut files = list_files(&paths);
        let bytes: u64 = files.iter().filter_map(|(p, _)| p.metadata().ok()).map(|f| f.len()).sum();
        if only_small && (bytes > SMALL_COPY || files.len() > SMALL_COUNT || files.is_empty()) {
            free();
            if m.paste_wanted.swap(false, Ordering::SeqCst) {
                paste(&shared, notify, false);
            }
            return;
        }
        m.paste_wanted.store(false, Ordering::SeqCst);
        if pc::too_big(&shared, bytes, notify) {
            free();
            return;
        }
        let say = |text: String| {
            *shared.note.lock().unwrap() = Some(text);
            post_files(notify, FILES_NOTE);
        };
        if bytes > SMALL_COPY && shared.kind == Kind::Mac {
            say(tf("{} dosya Mac'e gönderiliyor…", "Sending {} files to the Mac…", &[&files.len()]));
        }
        let empty = files.is_empty();
        let cut = files.len() > MAX_ITEMS;
        files.truncate(MAX_ITEMS);
        let batch = crypto::random::<4>().map_or(1, u32::from_be_bytes);
        let tagged = |kind: u8| {
            let mut msg = vec![kind];
            msg.extend_from_slice(&batch.to_be_bytes());
            msg
        };
        let cancel = pc::ticket(&shared);
        let current = || m.offer_serial.load(Ordering::SeqCst) == serial && pc::going(&shared, cancel);
        let job = pc::start(&shared, bytes);
        let wanted = || pc::step(&shared, cancel, &job) && current();
        let _ = tx.send(tagged(MSG_PASTE_BATCH));
        shared.batches.lock().unwrap().insert(batch, Batch { expected: files.len(), quiet: true, ..Default::default() });
        let mut whole = !files.is_empty();
        for (path, rel) in &files {
            let id = NEXT_FILE_ID.fetch_add(1, Ordering::SeqCst);
            match send_file(&tx, &queued, batch, id, path, rel, 0, 0, &wanted) {
                Sent::Done => {}
                Sent::Skipped => whole = false,
                Sent::Broken => {
                    whole = false;
                    let _ = tx.send(put_end(id));
                }
                Sent::Closed => {
                    whole = false;
                    break;
                }
            }
            if !current() {
                whole = false;
                break;
            }
        }
        pc::finish(&shared, job);
        let mut end = tagged(MSG_PASTE_END);
        end.push(u8::from(whole));
        let _ = tx.send(end);
        shared.batches.lock().unwrap().remove(&batch);
        if whole {
            m.pasted.store(serial, Ordering::SeqCst);
        }
        free();
        let problem = if !current() {
            None
        } else if cut {
            Some(tf("En çok {} dosya yapıştırılır; kalanlar kopyalanmadı.", "At most {} files are pasted; the rest were not copied.", &[&MAX_ITEMS]))
        } else if empty {
            Some(i18n::t("Kopyalanan klasör boş.", "The copied folder is empty.").to_string())
        } else if !whole && shared.kind == Kind::Pc {
            Some(pc::paste_failed().to_string())
        } else if !whole {
            Some(i18n::t("Kopyalanan dosyalar Mac'e gönderilemedi.", "The copied files could not be sent to the Mac.").to_string())
        } else {
            None
        };
        if let Some(text) = problem {
            say(text);
        }
    });
}

pub(super) fn receive(shared: &Arc<Shared>, m: &[u8], notify: isize) -> bool {
    let more = &shared.more;
    match m[0] {
        MSG_WANT => {
            // Mac'in hazırlık klasörü temizlenmiş olabilir: istenirse yeniden gönderilir.
            more.pasted.store(0, Ordering::SeqCst);
            more.paste_wanted.store(true, Ordering::SeqCst);
            paste(shared, notify, false);
        }
        MSG_LIST if m.len() >= 4 => {
            let (asked, purpose) = match m[1] {
                1 => (&more.list_asked, Purpose::Clip),
                2 => (&more.download_asked, Purpose::Download),
                _ => return true,
            };
            // Yalnız bizim isteğimize gelen yanıt (pano kopyası boyutu `copied_limit` ile sınırlı).
            if asked.swap(false, Ordering::SeqCst) {
                receive_list(shared, &m[2..], purpose, notify);
            }
        }
        MSG_COPIED if m.len() >= 11 => {
            let count = u16::from_be_bytes([m[1], m[2]]);
            let bytes = be64(m, 3).unwrap_or(0);
            *more.copied.lock().unwrap() = (count > 0 && shares_files(shared)).then_some((count, bytes));
            post_files(notify, FILES_COPIED);
        }
        MSG_FOUND => {
            if let Some((serial, list)) = parse_found(m) {
                if serial == more.find_serial.load(Ordering::SeqCst) {
                    *more.found.lock().unwrap() = (serial, list);
                    post_files(notify, FILES_FOUND);
                }
            }
        }
        MSG_APPWIN_VIDEO if m.len() > 2 => {
            if let Some(p) = more.app_player.lock().unwrap().as_ref() {
                p.push(&m[2..], false);
            }
        }
        MSG_APPWIN_STATE if m.len() >= 5 => {
            let size = (u16::from_be_bytes([m[1], m[2]]), u16::from_be_bytes([m[3], m[4]]));
            if size.0 > 0 && size.1 > 0 {
                more.app_scale.store(m.get(5).copied().unwrap_or(1).clamp(1, 4), Ordering::SeqCst);
                *more.app_size.lock().unwrap() = Some(size);
            } else if more.app.lock().unwrap().take().is_some() {
                *more.app_size.lock().unwrap() = None;
                shared.reset_target(TARGET_APP);
                let text = macextra::clean_text(&String::from_utf8_lossy(&m[5..]), 200);
                if !text.is_empty() {
                    *shared.note.lock().unwrap() = Some(text);
                    post_files(notify, FILES_NOTE);
                }
            }
            post_files(notify, FILES_APPWIN);
        }
        _ => return false,
    }
    true
}

fn parse_found(m: &[u8]) -> Option<(u32, Vec<Found>)> {
    let serial = be32(m, 1)?;
    let count = u16::from_be_bytes([*m.get(5)?, *m.get(6)?]) as usize;
    let (mut at, mut list) = (7, Vec::new());
    for _ in 0..count.min(MAX_FOUND) {
        let folder = *m.get(at)? == 1;
        let size = be64(m, at + 1)?;
        let len = u16::from_be_bytes([*m.get(at + 9)?, *m.get(at + 10)?]) as usize;
        let path = macextra::clean_text(std::str::from_utf8(m.get(at + 11..at + 11 + len)?).ok()?, 1000);
        list.push(Found { path, folder, size });
        at += 11 + len;
    }
    Some((serial, list))
}

impl Mac {
    // --- Dosya panosu

    /// Windows panosundaki dosyalar (boşsa artık dosya yok).
    pub fn offer_files(&self, paths: Vec<PathBuf>) {
        let m = &self.shared.more;
        let mut offer = m.offer.lock().unwrap();
        if offer.is_empty() && paths.is_empty() {
            return;
        }
        m.offer_serial.fetch_add(1, Ordering::SeqCst);
        m.paste_wanted.store(false, Ordering::SeqCst);
        let any = !paths.is_empty();
        *offer = paths;
        drop(offer);
        self.send(vec![MSG_OFFER, u8::from(any && shares_files(&self.shared))]);
    }

    /// Özellik açıldı ya da kapandı: Mac'teki teklif buna göre yenilenir.
    pub fn refresh_offer(&self) {
        refresh_offer(&self.shared);
    }

    /// Mac penceresi öne geldi: küçük kopyalar şimdiden gider (Mac'te sağ tık › Yapıştır da çalışsın).
    pub fn prepare_paste(&self) {
        paste(&self.shared, self.notify.0 as isize, true);
    }

    pub fn copied(&self) -> Option<(u16, u64)> {
        *self.shared.more.copied.lock().unwrap()
    }

    /// Windows'ta daha yeni bir şey kopyalandı.
    pub fn forget_copied(&self) {
        *self.shared.more.copied.lock().unwrap() = None;
    }

    /// Mac'te kopyalanan dosyaları ister (istendiyse true); başka bir alım sürüyorsa sonra.
    pub fn request_copied(&self) -> bool {
        let ask = self.shared.incoming.lock().unwrap().is_none() && !self.shared.more.list_asked.swap(true, Ordering::SeqCst);
        if ask {
            self.send(vec![MSG_LIST_COPIED]);
        }
        ask
    }

    pub fn incoming_purpose(&self) -> Option<Purpose> {
        self.shared.incoming.lock().unwrap().as_ref().map(|d| d.purpose)
    }

    // --- Dosya arama

    /// Mac'te ada göre dosya arar; sonuç `FILES_FOUND` ile gelir.
    pub fn find_files(&self, query: &str) {
        let serial = self.shared.more.find_serial.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let mut m = vec![MSG_FIND];
        m.extend_from_slice(&serial.to_be_bytes());
        m.extend_from_slice(query.as_bytes());
        self.send(m);
    }

    /// Bekleyen arama ve sonuçları unutulur.
    pub fn clear_found(&self) {
        self.shared.more.find_serial.fetch_add(1, Ordering::SeqCst);
        self.shared.more.found.lock().unwrap().1.clear();
    }

    pub fn found(&self) -> (u32, Vec<Found>) {
        self.shared.more.found.lock().unwrap().clone()
    }

    /// Bulunan dosyayı Mac'te açar (0), indirir (1) ya da Finder'da gösterir (2).
    pub fn found_do(&self, serial: u32, index: u16, what: u8) -> bool {
        if what == 1 {
            if self.shared.incoming.lock().unwrap().is_some() {
                return false;
            }
            self.shared.more.download_asked.store(true, Ordering::SeqCst);
        }
        let mut m = vec![MSG_FOUND_DO];
        m.extend_from_slice(&serial.to_be_bytes());
        m.extend_from_slice(&index.to_be_bytes());
        m.push(what);
        self.send(m);
        true
    }

    // --- Uygulama penceresi

    pub fn open_app_window(&self, path: &str) {
        let m = &self.shared.more;
        *m.app.lock().unwrap() = Some(path.to_string());
        *m.app_size.lock().unwrap() = None;
        self.send(app_open_message(path));
    }

    pub fn close_app_window(&self) {
        let m = &self.shared.more;
        if m.app.lock().unwrap().take().is_some() {
            *m.app_size.lock().unwrap() = None;
            *m.app_wanted.lock().unwrap() = None;
            self.shared.reset_target(TARGET_APP);
            self.send(vec![MSG_APPWIN, 0]);
        }
        self.set_app_player(None);
    }

    pub fn app_window(&self) -> Option<String> {
        self.shared.more.app.lock().unwrap().clone()
    }

    pub fn app_window_size(&self) -> Option<(u16, u16)> {
        *self.shared.more.app_size.lock().unwrap()
    }

    /// Mac'teki pencerenin nokta cinsinden boyutu.
    pub fn app_window_points(&self) -> Option<(u16, u16)> {
        let k = self.shared.more.app_scale.load(Ordering::SeqCst).max(1) as u16;
        self.app_window_size().map(|(w, h)| (w / k, h / k))
    }

    /// Windows penceresi boyutlandı: Mac'teki pencere de (nokta cinsinden) o boyu alsın.
    pub fn resize_app_window(&self, w: u16, h: u16) {
        *self.shared.more.app_wanted.lock().unwrap() = Some((w, h));
        self.send(app_size_message(w, h));
    }

    pub fn pause_app_window(&self, paused: bool) {
        if self.shared.more.app_paused.swap(paused, Ordering::SeqCst) != paused {
            self.send(vec![MSG_APPWIN_PAUSE, u8::from(paused)]);
        }
    }

    pub fn has_app_player(&self) -> bool {
        self.shared.more.app_player.lock().unwrap().is_some()
    }

    pub fn set_app_player(&self, player: Option<Player>) {
        let fresh = player.is_some();
        let old = std::mem::replace(&mut *self.shared.more.app_player.lock().unwrap(), player);
        if let Some(old) = old {
            std::thread::spawn(move || drop(old));
        }
        if fresh {
            self.send(vec![MSG_APPWIN_KEY]);
        }
    }

    // --- Son 30 saniye

    /// Ayar değişti: tampon boşalır; açıldıysa yeni anahtar kareyle dolmaya başlar.
    pub fn reset_replay(&self) {
        self.shared.extra.reset_replay();
        self.send(vec![MSG_KEYFRAME]);
    }

    pub fn save_replay(&self) -> bool {
        self.shared.extra.save_replay(self.notify.0 as isize)
    }

    // --- Oyun kipi

    pub fn set_game(&self, on: bool) {
        if GAME.swap(on, Ordering::SeqCst) != on && quality() != 0 {
            self.send(vec![MSG_QUALITY, effective_quality()]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_found_files_and_rejects_truncation() {
        let mut m = vec![MSG_FOUND, 0, 0, 0, 7, 0, 2];
        for (folder, size, path) in [(0u8, 1234u64, "/Users/ali/Belgeler/rapor.pdf"), (1, 0, "/Users/ali/Rapor")] {
            m.push(folder);
            m.extend_from_slice(&size.to_be_bytes());
            m.extend_from_slice(&(path.len() as u16).to_be_bytes());
            m.extend_from_slice(path.as_bytes());
        }
        let (serial, list) = parse_found(&m).unwrap();
        assert_eq!((serial, list.len()), (7, 2));
        assert_eq!((list[0].name(), list[0].place().as_str(), list[0].size), ("rapor.pdf", "~/Belgeler", 1234));
        assert_eq!((list[1].name(), list[1].place().as_str(), list[1].folder), ("Rapor", "~", true));
        assert!(parse_found(&m[..m.len() - 3]).is_none());
    }
}
