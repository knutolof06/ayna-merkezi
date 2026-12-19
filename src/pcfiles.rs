//! Başka bir bilgisayardan gelen dosyaları güvenle diske yazma (`pcshare` sunucuda, `mac::pc` istemcide). Karşı
//! tarafın verdiği hiçbir ada güvenilmez:
//!
//! - Ad tek tek bileşenlere ayrılır; `..`, ters bölü, `:` (sürücü, ADS) ve denetim karakteri olan ad reddedilir,
//!   Windows'ta başka bir şeye giden adlar (CON, sonda nokta) ve görünmez/yön karakterleri temizlenir.
//! - Yazılan her klasörü bu modül yeni açar; sembolik bağ ve bağlantı noktası izlenmez, sonuç kök klasörün altında
//!   mı diye ayrıca bakılır.
//! - Dosya geçici adla yazılır, tamamı gelince boş bir ada taşınır: var olanın üstüne yazılmaz, yarım dosya kalmaz.
//! - "İnternetten indirildi" işareti konur; hiçbir dosya açılmaz.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write as _};
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, MOVE_FILE_FLAGS};

use crate::crypto;

/// Bir seferde en çok dosya (istemcininkiyle aynı), klasör derinliği ve göreli yolun uzunluğu.
pub const MAX_FILES: usize = 2000;
const MAX_DEPTH: usize = 32;
const MAX_PATH_CHARS: usize = 1024;
/// Bir bırakmada en çok bayt.
pub const MAX_BYTES: u64 = 64 << 30;
/// Diskte boş bırakılan yer.
const KEEP_FREE: u64 = 1 << 30;

// ---------------------------------------------------------------------------------------------
// Adlar

/// Yer kaplamayan, boşluk gibi görünen ya da yazı yönünü değiştiren karakter (Unicode Cf ve dolgu harfleri).
pub fn invisible(c: char) -> bool {
    matches!(
        c as u32,
        0xAD | 0x34F | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x890..=0x891 | 0x8E2 | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F
            | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0x2800 | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB
            | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF
    )
}

/// Yolun tek bileşeni. Yapısı kuşkulu ad `None`; yalnız yazımı sorunlu olan temizlenir.
pub fn clean_name(part: &str) -> Option<String> {
    if part.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':')) {
        return None;
    }
    let mut s: String =
        part.chars().filter(|&c| !invisible(c)).map(|c| if matches!(c, '<' | '>' | '"' | '|' | '?' | '*') { '_' } else { c }).collect();
    // Windows sondaki nokta ve boşluğu kırpar ("a.exe " → "a.exe"); "." ve ".." da burada boşa düşer.
    s.truncate(s.trim_end_matches([' ', '.']).len());
    if s.trim().is_empty() || s.encode_utf16().count() > 240 {
        return None;
    }
    // Aygıt adları uzantıyla da aygıttır ("nul.txt").
    let stem = s.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let port = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$")
        || port.is_some_and(|n| matches!(n, "¹" | "²" | "³") || (n.len() == 1 && n.as_bytes()[0].is_ascii_digit()))
    {
        s.insert(0, '_');
    }
    Some(s)
}

/// "klasör/ad" biçimindeki göreli yolun temiz bileşenleri; biri bile uygunsuzsa `None`.
pub fn clean_relative(rel: &str) -> Option<Vec<String>> {
    if rel.chars().count() > MAX_PATH_CHARS {
        return None;
    }
    let parts: Vec<String> = rel.split('/').map(clean_name).collect::<Option<_>>()?;
    (parts.len() <= MAX_DEPTH).then_some(parts)
}

/// "ad.uz", "ad (2).uz", "ad (3).uz" …
fn numbered(name: &str, n: usize) -> String {
    if n < 2 {
        return name.to_string();
    }
    let p = Path::new(name);
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    format!("{stem} ({n}){ext}")
}

// ---------------------------------------------------------------------------------------------
// Disk

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

/// `\\?\C:\…` → `C:\…` (Gezgin ve pano uzun yol önekini tanımaz).
pub fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => match rest.strip_prefix(r"UNC\") {
            Some(unc) => PathBuf::from(format!(r"\\{unc}")),
            None => PathBuf::from(rest),
        },
        None => p.to_path_buf(),
    }
}

/// Klasörün bulunduğu birimde bu kadar yer var mı (biraz boşluk bırakarak). Sorulamıyorsa var sayılır: yazarken
/// hata zaten görülür.
pub fn has_room(dir: &Path, bytes: u64) -> bool {
    let mut free = 0u64;
    let asked = unsafe { GetDiskFreeSpaceExW(PCWSTR(wide(dir).as_ptr()), Some(&mut free), None, None) };
    asked.is_err() || free >= bytes.saturating_add(KEEP_FREE)
}

/// "İnternetten indirildi" işareti (Mark of the Web): programlar açılırken Windows uyarır. NTFS olmayan birimde
/// konamaz.
pub fn mark(path: &Path) {
    let mut zone = path.as_os_str().to_owned();
    zone.push(":Zone.Identifier");
    let _ = fs::write(zone, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).map_or(true, |m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0)
}

/// Üstüne yazmadan boş bir ada taşır.
fn place(temp: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    let from = wide(temp);
    for n in 1..10_000 {
        let to = dir.join(numbered(name, n));
        match unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(wide(&to).as_ptr()), MOVE_FILE_FLAGS(0)) } {
            Ok(()) => return Ok(to),
            Err(_) if fs::symlink_metadata(&to).is_ok() => continue,
            Err(e) => return Err(io::Error::from_raw_os_error(e.code().0 & 0xFFFF)),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Şu an yazılan geçici dosyalar.
static WRITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn writing() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    WRITING.lock().unwrap_or_else(|e| e.into_inner())
}

fn is_part(name: &str) -> bool {
    name.strip_prefix("~ayna-").and_then(|n| n.strip_suffix(".part")).is_some_and(|t| t.len() == 16 && t.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Önceki çalışmadan (çökme, elektrik) klasörde kalmış yarım dosyaları siler; süren aktarımlarınkine dokunmaz.
fn sweep(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        if is_part(&e.file_name().to_string_lossy()) && e.file_type().is_ok_and(|t| t.is_file()) {
            let path = e.path();
            let active = writing();
            if !active.contains(&path) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

/// Dosyaların yazıldığı klasör: bir bırakmanın hedefi ya da panoya girecek dosyaların geçici klasörü.
pub struct Folder {
    /// Gerçek (çözülmüş) yol.
    root: PathBuf,
    /// Gelen üst klasör adı → burada açılan klasör ("ad (2)" olabilir).
    tops: HashMap<String, String>,
    /// Yerine konan en üst öğeler, geliş sırasıyla.
    pub items: Vec<PathBuf>,
    files: usize,
    bytes: u64,
    limit: u64,
}

impl Folder {
    pub fn new(dir: &Path, limit: u64) -> io::Result<Folder> {
        let root = fs::canonicalize(dir)?;
        if !root.is_dir() {
            return Err(ErrorKind::NotFound.into());
        }
        sweep(&root);
        Ok(Folder { root, tops: HashMap::new(), items: Vec::new(), files: 0, bytes: 0, limit })
    }

    /// Kullanıcıya gösterilen klasör adı.
    pub fn label(&self) -> String {
        let p = plain(&self.root);
        p.file_name().map_or_else(|| p.to_string_lossy().to_string(), |n| n.to_string_lossy().to_string())
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Üst klasörü bir kez, boş bir adla açar.
    fn top(&mut self, name: &str) -> io::Result<String> {
        let key = name.to_lowercase();
        if let Some(t) = self.tops.get(&key) {
            return Ok(t.clone());
        }
        for n in 1..10_000 {
            let candidate = numbered(name, n);
            match fs::create_dir(self.root.join(&candidate)) {
                Ok(()) => {
                    self.items.push(plain(&self.root.join(&candidate)));
                    self.tops.insert(key, candidate.clone());
                    return Ok(candidate);
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    /// Gelecek dosyayı açar. Hata: neden alınmadığı (günlük için).
    pub fn open(&mut self, rel: &str, size: u64) -> Result<Incoming, String> {
        let mut parts = clean_relative(rel).ok_or("uygunsuz ad")?;
        self.files += 1;
        self.bytes = self.bytes.saturating_add(size);
        if self.files > MAX_FILES {
            return Err("çok fazla dosya".into());
        }
        if self.bytes > self.limit {
            return Err("boyut sınırı aşıldı".into());
        }
        if !has_room(&self.root, size) {
            return Err("diskte yer yok".into());
        }
        let name = parts.pop().ok_or("uygunsuz ad")?;
        let text = |e: io::Error| e.to_string();
        let mut dir = self.root.clone();
        for (i, part) in parts.iter().enumerate() {
            if i == 0 {
                dir.push(self.top(part).map_err(text)?);
                continue;
            }
            dir.push(part);
            match fs::create_dir(&dir) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists && dir.is_dir() => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        // Klasörleri biz açtık; arada yerine bağ konmuşsa dışarı yazılmaz.
        if !parts.is_empty() && (is_link(&dir) || !fs::canonicalize(&dir).is_ok_and(|real| real.starts_with(&self.root))) {
            return Err("klasör kökün dışında".into());
        }
        let tag = crypto::random::<8>().ok_or("rastgele sayı yok")?;
        let temp = dir.join(format!("~ayna-{}.part", crypto::hex(&tag)));
        writing().push(temp.clone());
        let file = OpenOptions::new().write(true).create_new(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(&temp).map_err(|e| {
            writing().retain(|p| *p != temp);
            e.to_string()
        })?;
        Ok(Incoming { file: Some(file), temp: Some(temp), dir, name, left: size, top: parts.is_empty() })
    }

    /// Dosya tamamlandı: işaretlenip yerine konur.
    pub fn finish(&mut self, mut f: Incoming) -> Result<PathBuf, String> {
        let file = f.file.take().ok_or("dosya kapandı")?;
        if f.left > 0 {
            return Err("eksik geldi".into());
        }
        drop(file);
        let temp = f.temp.clone().ok_or("dosya kapandı")?;
        mark(&temp);
        let at = place(&temp, &f.dir, &f.name).map_err(|e| e.to_string())?;
        f.temp = None;
        writing().retain(|p| *p != temp);
        if f.top {
            self.items.push(plain(&at));
        }
        Ok(at)
    }
}

/// Yazılmakta olan dosya; tamamlanmadan bırakılırsa silinir.
pub struct Incoming {
    file: Option<File>,
    temp: Option<PathBuf>,
    dir: PathBuf,
    name: String,
    left: u64,
    /// Hedefin doğrudan içinde (bir klasörün parçası değil).
    top: bool,
}

impl Incoming {
    /// Bildirilen boyuttan fazlası yazılmaz.
    pub fn write(&mut self, data: &[u8]) -> Result<(), String> {
        let f = self.file.as_mut().ok_or("dosya kapandı")?;
        if data.len() as u64 > self.left {
            return Err("bildirilenden büyük".into());
        }
        f.write_all(data).map_err(|e| e.to_string())?;
        self.left -= data.len() as u64;
        Ok(())
    }

    pub fn complete(&self) -> bool {
        self.left == 0
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        self.file = None;
        if let Some(t) = self.temp.take() {
            let _ = fs::remove_file(&t);
            writing().retain(|p| *p != t);
        }
    }
}

/// Panoya girecek dosyalar için yeni, boş bir geçici klasör. Eskiler (panoda kalmış olabilir) bir gün sonra silinir.
pub fn staging() -> io::Result<PathBuf> {
    let root = std::env::temp_dir().join("AynaMerkezi-Pc");
    fs::create_dir_all(&root)?;
    for e in fs::read_dir(&root)?.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(24 * 3600));
        if old && !is_link(&e.path()) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
    let tag = crypto::random::<8>().ok_or(ErrorKind::Other)?;
    let dir = root.join(crypto::hex(&tag));
    fs::create_dir(&dir)?;
    Ok(dir)
}

/// Testler için kendini silen klasör.
#[cfg(test)]
pub struct TestDir(pub PathBuf);

#[cfg(test)]
impl TestDir {
    pub fn new() -> TestDir {
        let dir = std::env::temp_dir().join(format!("ayna-test-{}", crypto::hex(&crypto::random::<8>().unwrap())));
        fs::create_dir(&dir).unwrap();
        TestDir(dir)
    }

    /// Klasördeki her şey, göreli yollarla (sıralı).
    pub fn tree(&self) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).unwrap().flatten() {
                out.push(e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                if e.path().is_dir() && !is_link(&e.path()) {
                    walk(root, &e.path(), out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.0, &self.0, &mut out);
        out.sort();
        out
    }
}

#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receive(f: &mut Folder, rel: &str, data: &[u8]) -> Result<PathBuf, String> {
        let mut i = f.open(rel, data.len() as u64)?;
        i.write(data)?;
        f.finish(i)
    }

    #[test]
    fn names_that_could_escape_are_refused() {
        for bad in [
            "", ".", "..", "...", " ", "a/../b", "../a", "/a", "a//b", "a/", "C:", "C:/a", "C:\\a", "\\\\sunucu\\pay\\a", "a\\b", "a:gizli", "a.txt:b.exe",
            "a.txt::$DATA", "a\0b", "a\nb", "a\u{7F}b", "a\u{85}b", "\\\\?\\C:\\a", "\\\\.\\pipe\\a", "\u{200F}", "a/..\u{200B}/b", "a/. ./b",
        ] {
            assert_eq!(clean_relative(bad), None, "{bad:?}");
        }
        assert_eq!(clean_relative(&vec!["a"; 33].join("/")), None, "derinlik");
        assert_eq!(clean_relative(&"a".repeat(241)), None, "uzun ad");
        assert_eq!(clean_relative(&vec!["a".repeat(200); 6].join("/")), None, "uzun yol");
    }

    #[test]
    fn odd_names_are_cleaned() {
        for (given, want) in [
            ("rapor.pdf", "rapor.pdf"),
            ("Çalışma ğüşiöç.docx", "Çalışma ğüşiöç.docx"),
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("Com1.tar.gz", "_Com1.tar.gz"),
            ("LPT¹", "_LPT¹"),
            ("aux .txt", "_aux .txt"),
            ("console.txt", "console.txt"),
            ("com10", "com10"),
            ("a.exe. . ", "a.exe"),
            ("a?b*<c>|\".txt", "a_b__c___.txt"),
            // Yön değiştiren karakterle uzantı gizlenemez.
            ("foto\u{202E}gpj.exe", "fotogpj.exe"),
            (".gizli", ".gizli"),
        ] {
            assert_eq!(clean_name(given).as_deref(), Some(want), "{given:?}");
        }
        assert_eq!(clean_relative("Klasör/alt/a.txt"), Some(vec!["Klasör".into(), "alt".into(), "a.txt".into()]));
    }

    #[test]
    fn files_land_marked_and_never_overwrite() {
        let d = TestDir::new();
        fs::write(d.0.join("a.txt"), "eski").unwrap();
        fs::create_dir(d.0.join("Klasör")).unwrap();
        let mut f = Folder::new(&d.0, MAX_BYTES).unwrap();
        let at = receive(&mut f, "a.txt", b"yeni").unwrap();
        receive(&mut f, "Klasör/b.txt", b"b").unwrap();
        receive(&mut f, "klasör/alt/c.txt", b"").unwrap();
        receive(&mut f, "Klasör/b.txt", b"b2").unwrap();
        assert_eq!(fs::read(d.0.join("a.txt")).unwrap(), b"eski");
        assert_eq!(fs::read(&at).unwrap(), b"yeni");
        assert_eq!(d.tree(), ["Klasör", "Klasör (2)", "Klasör (2)/alt", "Klasör (2)/alt/c.txt", "Klasör (2)/b (2).txt", "Klasör (2)/b.txt", "a (2).txt", "a.txt"]);
        // Panoya girecek yollar uzun yol öneki taşımaz; klasör bir kez sayılır.
        assert_eq!(f.items.len(), 2);
        assert!(f.items.iter().all(|p| p.exists() && !p.to_string_lossy().starts_with(r"\\?\")));
        // İnternetten indirildi işareti.
        let zone = format!("{}:Zone.Identifier", at.display());
        assert!(fs::read_to_string(zone).unwrap().contains("ZoneId=3"));
    }

    #[test]
    fn unfinished_and_oversized_files_leave_nothing() {
        let d = TestDir::new();
        let mut f = Folder::new(&d.0, 100).unwrap();
        // Yarım kalan.
        let mut i = f.open("yarim.bin", 10).unwrap();
        i.write(b"12345").unwrap();
        assert!(!i.complete());
        assert!(f.finish(i).is_err());
        // Bildirilenden fazlası.
        let mut i = f.open("fazla.bin", 3).unwrap();
        assert!(i.write(b"1234").is_err());
        drop(i);
        assert!(f.open("büyük.bin", 100).is_err(), "toplam sınır");
        let mut f = Folder::new(&d.0, u64::MAX).unwrap();
        assert!(f.open("dev.bin", u64::MAX / 4).is_err(), "disk");
        for bad in ["../dışarı.txt", "C:\\a.txt", "a.txt:b"] {
            assert!(f.open(bad, 1).is_err());
        }
        assert_eq!(d.tree(), Vec::<String>::new());
        // Adet sınırı.
        f.bytes = 0;
        f.files = MAX_FILES;
        assert!(f.open("son.txt", 0).is_err());
    }

    /// Klasörün yerine bağ konursa dışarı yazılmaz (bağlantı noktası yönetici izni istemez).
    #[test]
    fn junctions_are_not_followed() {
        let (d, outside) = (TestDir::new(), TestDir::new());
        let mut f = Folder::new(&d.0, MAX_BYTES).unwrap();
        receive(&mut f, "K/ilk.txt", b"1").unwrap();
        fs::remove_dir_all(d.0.join("K")).unwrap();
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(d.0.join("K")).arg(&outside.0).output().unwrap();
        assert!(made.status.success(), "bağlantı noktası açılamadı");
        assert!(receive(&mut f, "K/kaçak.txt", b"2").is_err());
        assert!(receive(&mut f, "K/alt/kaçak.txt", b"2").is_err());
        assert!(outside.tree().iter().all(|p| !p.contains("kaçak") && !p.contains(".part")), "{:?}", outside.tree());
        fs::remove_dir(d.0.join("K")).unwrap();
    }

    /// Çökmeden kalan yarım dosya bir sonraki aktarımda silinir; sürenler ve benzer adlılar kalır.
    #[test]
    fn leftovers_of_a_crash_are_swept() {
        let d = TestDir::new();
        for name in ["~ayna-0123456789abcdef.part", "~ayna-rapor.part", "~ayna-0123456789abcdef.part.txt", "x.part"] {
            fs::write(d.0.join(name), "x").unwrap();
        }
        let mut first = Folder::new(&d.0, MAX_BYTES).unwrap();
        assert_eq!(d.tree(), ["x.part", "~ayna-0123456789abcdef.part.txt", "~ayna-rapor.part"]);
        let mut active = first.open("süren.bin", 2).unwrap();
        active.write(b"a").unwrap();
        let _second = Folder::new(&d.0, MAX_BYTES).unwrap();
        active.write(b"b").unwrap();
        assert_eq!(fs::read(first.finish(active).unwrap()).unwrap(), b"ab", "süren aktarımın dosyası silindi");
    }

    #[test]
    fn long_path_prefix_is_removed() {
        assert_eq!(plain(Path::new(r"\\?\C:\a")), PathBuf::from(r"C:\a"));
        assert_eq!(plain(Path::new(r"\\?\UNC\s\p\a")), PathBuf::from(r"\\s\p\a"));
        assert_eq!(plain(Path::new(r"C:\a")), PathBuf::from(r"C:\a"));
    }
}
