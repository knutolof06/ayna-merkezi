//! Arayüz dili: Türkçe, İngilizce, Çince (basitleştirilmiş), Hintçe, İspanyolca ya da Fransızca. Ayar ("Dil")
//! yoksa Windows'un arayüz diline göre (bilinmeyen dil İngilizce).
//!
//! Metinler kullanıldıkları yerde Türkçe ve İngilizce yazılır: `t("…", "…")`. Öbür diller İngilizce metinden
//! `i18n_data` tablolarıyla bulunur; tabloda olmayan metin İngilizce görünür. Bir test kaynak koddaki her
//! metnin bütün tablolarda bulunduğunu denetler (yeni metin eklenince çevirisi de eklenmeli).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use windows::core::{w, PCWSTR};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

use crate::util;

// Tablolar ayrı dosyada (uzun); bu modülün alt modülü.
#[path = "i18n_data.rs"]
mod i18n_data;

const SETTING: PCWSTR = w!("Dil");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Tr,
    En,
    Zh,
    Hi,
    Es,
    Fr,
}

/// Seçicideki sıra.
pub const ALL: [Lang; 6] = [Lang::En, Lang::Zh, Lang::Hi, Lang::Es, Lang::Fr, Lang::Tr];

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Tr => "tr",
            Lang::En => "en",
            Lang::Zh => "zh",
            Lang::Hi => "hi",
            Lang::Es => "es",
            Lang::Fr => "fr",
        }
    }

    /// Dilin kendi adıyla.
    pub fn name(self) -> &'static str {
        match self {
            Lang::Tr => "Türkçe",
            Lang::En => "English",
            Lang::Zh => "中文",
            Lang::Hi => "हिन्दी",
            Lang::Es => "Español",
            Lang::Fr => "Français",
        }
    }

    fn from_code(code: &str) -> Option<Lang> {
        ALL.into_iter().find(|l| l.code() == code)
    }

    /// Windows'un birincil dil kimliği (alt 10 bit).
    fn from_windows(id: u16) -> Lang {
        match id & 0x3FF {
            0x1F => Lang::Tr,
            0x04 => Lang::Zh,
            0x39 => Lang::Hi,
            0x0A => Lang::Es,
            0x0C => Lang::Fr,
            _ => Lang::En,
        }
    }

    fn index(self) -> u8 {
        self as u8 + 1
    }
}

#[cfg(test)]
thread_local! {
    /// Testin iş parçacığında dil (ayara yazılmaz, öbür testleri etkilemez).
    pub(crate) static TEST_LANG: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

/// 0: henüz okunmadı; yoksa `Lang::index`.
static LANG: AtomicU8 = AtomicU8::new(0);

pub fn lang() -> Lang {
    #[cfg(test)]
    if let Some(l) = TEST_LANG.with(|l| l.get()) {
        return l;
    }
    let stored = LANG.load(Ordering::Relaxed);
    if let Some(l) = ALL.into_iter().find(|l| l.index() == stored) {
        return l;
    }
    let l = util::read_text_setting(SETTING)
        .as_deref()
        .and_then(Lang::from_code)
        .unwrap_or_else(|| Lang::from_windows(unsafe { GetUserDefaultUILanguage() }));
    LANG.store(l.index(), Ordering::Relaxed);
    l
}

pub fn set_lang(l: Lang) {
    let _ = util::write_text_setting(SETTING, l.code());
    LANG.store(l.index(), Ordering::Relaxed);
}

fn table(l: Lang) -> Option<&'static HashMap<&'static str, &'static str>> {
    static TABLES: OnceLock<[HashMap<&'static str, &'static str>; 4]> = OnceLock::new();
    let tables = TABLES.get_or_init(|| {
        [i18n_data::ZH, i18n_data::HI, i18n_data::ES, i18n_data::FR].map(|pairs| pairs.iter().copied().collect())
    });
    match l {
        Lang::Zh => Some(&tables[0]),
        Lang::Hi => Some(&tables[1]),
        Lang::Es => Some(&tables[2]),
        Lang::Fr => Some(&tables[3]),
        Lang::Tr | Lang::En => None,
    }
}

/// Seçili dildeki metin.
pub fn t<'a>(turkish: &'a str, in_english: &'a str) -> &'a str {
    match lang() {
        Lang::Tr => turkish,
        Lang::En => in_english,
        l => table(l).and_then(|m| m.get(in_english).copied()).unwrap_or(in_english),
    }
}

/// Seçili dildeki biçimli metin: şablondaki her `{}` sırayla `args` ile değiştirilir.
pub fn tf(turkish: &str, in_english: &str, args: &[&dyn std::fmt::Display]) -> String {
    let template = t(turkish, in_english);
    let mut out = String::with_capacity(template.len() + 16);
    let mut it = args.iter();
    let mut rest = template;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(a) = it.next() {
            out.push_str(&a.to_string());
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kaynak koddaki `t("…", "…")` ve `tf("…", "…", …)` çağrılarının İngilizce metinleri (ham yazımıyla).
    fn english_texts() -> Vec<(String, String)> {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("i18n_data.rs") {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        let mut found = Vec::new();
        for f in files {
            let src = std::fs::read_to_string(&f).unwrap();
            let b = src.as_bytes();
            let mut i = 0;
            while let Some(at) = src[i..].find('t').map(|k| k + i) {
                i = at + 1;
                let start = if src[at..].starts_with("tf(") {
                    at + 3
                } else if src[at..].starts_with("t(") {
                    at + 2
                } else {
                    continue;
                };
                if at > 0 && (b[at - 1].is_ascii_alphanumeric() || b[at - 1] == b'_' || b[at - 1] == b'.') {
                    continue;
                }
                let Some((_, after)) = literal(&src, start) else { continue };
                let Some(comma) = src[after..].find(|c: char| !c.is_whitespace()).map(|k| k + after) else { continue };
                if b[comma] != b',' {
                    continue;
                }
                if let Some((english, _)) = literal(&src, comma + 1) {
                    found.push((english, f.display().to_string()));
                }
            }
        }
        found
    }

    /// `at`'tan sonraki ilk dize sabiti (boşluk atlanır): ham içeriği ve bitişi.
    fn literal(src: &str, at: usize) -> Option<(String, usize)> {
        let b = src.as_bytes();
        let mut i = at;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b.get(i) != Some(&b'"') {
            return None;
        }
        let begin = i + 1;
        i = begin;
        while i < b.len() {
            match b[i] {
                b'\\' => i += 2,
                b'"' => return Some((src[begin..i].to_string(), i + 1)),
                _ => i += 1,
            }
        }
        None
    }

    /// Tablo dosyasındaki anahtarlar (ham yazımıyla), dil başına.
    fn table_keys() -> HashMap<&'static str, std::collections::HashSet<String>> {
        let src = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/i18n_data.rs")).unwrap();
        let mut out = HashMap::new();
        for name in ["ZH", "HI", "ES", "FR"] {
            let head = format!("pub static {name}: &[(&str, &str)] = &[");
            let start = src.find(&head).unwrap_or_else(|| panic!("{name} tablosu yok")) + head.len();
            let end = src[start..].find("\n];").unwrap() + start;
            let mut keys = std::collections::HashSet::new();
            let mut i = start;
            while let Some(open) = src[i..end].find('(').map(|k| k + i) {
                let (key, after) = literal(&src, open + 1).unwrap();
                keys.insert(key);
                i = after;
                // Değer de atlanır.
                let comma = src[i..].find(',').unwrap() + i;
                let (_, after) = literal(&src, comma + 1).unwrap();
                i = after;
            }
            out.insert(name, keys);
        }
        out
    }

    #[test]
    fn every_text_has_a_translation() {
        let texts = english_texts();
        assert!(texts.len() > 100, "kaynak taraması metin bulamadı");
        let tables = table_keys();
        let mut missing = Vec::new();
        for (name, keys) in &tables {
            for (english, file) in &texts {
                if !keys.contains(english) {
                    missing.push(format!("{name}: {english:?} ({file})"));
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "{} çeviri eksik:\n{}", missing.len(), missing.join("\n"));
    }

    #[test]
    fn placeholders_survive_translation() {
        for pairs in [i18n_data::ZH, i18n_data::HI, i18n_data::ES, i18n_data::FR] {
            for (en, tr) in pairs {
                assert_eq!(en.matches("{}").count(), tr.matches("{}").count(), "{en:?} → {tr:?}");
                assert_eq!(en.matches('\n').count(), tr.matches('\n').count(), "satır sayısı: {en:?} → {tr:?}");
            }
        }
    }

    #[test]
    fn windows_languages_map() {
        assert_eq!(Lang::from_windows(0x041F), Lang::Tr);
        assert_eq!(Lang::from_windows(0x0804), Lang::Zh);
        assert_eq!(Lang::from_windows(0x0439), Lang::Hi);
        assert_eq!(Lang::from_windows(0x0C0A), Lang::Es);
        assert_eq!(Lang::from_windows(0x040C), Lang::Fr);
        assert_eq!(Lang::from_windows(0x0407), Lang::En);
        assert_eq!(Lang::from_code("hi"), Some(Lang::Hi));
    }
}
