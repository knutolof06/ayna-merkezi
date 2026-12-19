//! Hesap başına ayarlar (Uzak Masaüstü hesapları ve Windows bilgisayarlar): ikon harfi ve ekran boyutu. Hesabın
//! kimliği değişince ya da hesap silinince hepsi buradan birlikte taşınır ya da silinir.

use std::cell::RefCell;

use windows::core::{w, PCWSTR};

use crate::macview;
use crate::util;

pub fn rdp_id(key: &str) -> String {
    format!("rdp:{key}")
}

pub fn pc_id(code: &str) -> String {
    format!("pc:{code}")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Setting {
    /// Kullanıcının ikona verdiği harf.
    Label,
    /// Ekran boyutu (yüzde).
    Size,
    /// Uzak Masaüstü seçenekleri (`rdpopts`).
    Options,
    /// Ekrana geçiş tuşu (`keyswitch`): sanal tuş kodu.
    Key,
    /// Son 30 saniye bellekte tutulsun (`screens`).
    Replay,
    /// Kayıtlı parolası reddedildi (`rdpview`): yenisi yazılana dek gönderilmez. Yalnız işaret, parola değil.
    Refused,
}

const ALL: [Setting; 6] = [Setting::Label, Setting::Size, Setting::Options, Setting::Key, Setting::Replay, Setting::Refused];

impl Setting {
    /// Kayıt: satır başına "kimlik\tdeğer".
    fn name(self) -> PCWSTR {
        match self {
            Setting::Label => w!("IkonEtiketleri"),
            Setting::Size => w!("EkranBoyutlari"),
            Setting::Options => w!("RdpSecenekleri"),
            Setting::Key => w!("EkranGecisTuslari"),
            Setting::Replay => w!("EkranSon30"),
            Setting::Refused => w!("RdpParolaRet"),
        }
    }
}

type Pairs = Vec<(String, String)>;

fn parse(text: &str) -> Pairs {
    text.lines()
        .filter_map(|l| {
            let (id, value) = l.trim_end_matches('\r').split_once('\t')?;
            (!id.is_empty() && !value.is_empty()).then(|| (id.to_string(), value.to_string()))
        })
        .collect()
}

fn serialize(list: &[(String, String)]) -> String {
    list.iter().map(|(id, value)| format!("{id}\t{value}")).collect::<Vec<_>>().join("\n")
}

/// Değeri değiştirir (boşsa siler); liste değişmediyse `false`.
fn put(list: &mut Pairs, id: &str, value: &str) -> bool {
    let old = list.iter().find(|p| p.0 == id).map(|p| p.1.clone()).unwrap_or_default();
    if old == value {
        return false;
    }
    list.retain(|p| p.0 != id);
    if !value.is_empty() {
        list.push((id.to_string(), value.to_string()));
    }
    true
}

thread_local! {
    static CACHE: RefCell<[Option<Pairs>; ALL.len()]> = const { RefCell::new([None, None, None, None, None, None]) };
}

pub fn all(s: Setting) -> Pairs {
    let i = s as usize;
    if let Some(v) = CACHE.with(|c| c.borrow()[i].clone()) {
        return v;
    }
    let v = util::read_text_setting(s.name()).map(|t| parse(&t)).unwrap_or_default();
    CACHE.with(|c| c.borrow_mut()[i] = Some(v.clone()));
    v
}

pub fn get(s: Setting, id: &str) -> Option<String> {
    all(s).into_iter().find(|p| p.0 == id).map(|p| p.1)
}

pub fn set(s: Setting, id: &str, value: &str) {
    let mut list = all(s);
    if !put(&mut list, id, value) {
        return;
    }
    if !util::write_text_setting(s.name(), &serialize(&list)) {
        util::log("Hesap ayarı kaydedilemedi.");
    }
    CACHE.with(|c| c.borrow_mut()[s as usize] = Some(list));
}

/// Hesabın kimliği değişti (düzenlendi): ayarları onunla gider.
pub fn rekey(old: &str, new: &str) {
    if old == new {
        return;
    }
    for s in ALL {
        if let Some(value) = get(s, old) {
            set(s, old, "");
            set(s, new, &value);
        }
    }
}

/// Hesap silindi.
pub fn forget(id: &str) {
    for s in ALL {
        set(s, id, "");
    }
}

/// Hesabın ekran boyutu; hiç ayarlanmadıysa Mac ekranınınki.
pub fn size(id: &str) -> u32 {
    let own = get(Setting::Size, id).and_then(|v| v.parse().ok());
    own.map_or_else(macview::size_percent, macview::clamp_size)
}

pub fn set_size(id: &str, pct: u32) {
    set(Setting::Size, id, &pct.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let list = vec![("rdp:burak@ofis".to_string(), "OF".to_string()), ("pc:123456789".to_string(), "80".to_string())];
        assert_eq!(parse(&serialize(&list)), list);
        assert_eq!(parse("bozuk\n\tX\nrdp:a\t\nrdp:b\tB\r\n"), vec![("rdp:b".to_string(), "B".to_string())]);
    }

    #[test]
    fn put_replaces_and_removes() {
        let mut list = Vec::new();
        assert!(!put(&mut list, "a", ""));
        assert!(put(&mut list, "a", "1") && put(&mut list, "b", "2"));
        assert!(!put(&mut list, "a", "1"));
        assert!(put(&mut list, "a", "3"));
        assert_eq!(list, vec![("b".to_string(), "2".to_string()), ("a".to_string(), "3".to_string())]);
        assert!(put(&mut list, "b", ""));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn cache_has_a_slot_for_every_setting() {
        for (i, s) in ALL.into_iter().enumerate() {
            assert_eq!(s as usize, i);
        }
    }
}
