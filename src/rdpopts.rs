//! Uzak Masaüstü hesabının görüntü ve aktarım seçenekleri: çözünürlük, ölçek, renk, bağlantı hızı, sesin çaldığı
//! yer, mikrofon, pano. Hesap başına tek satırda saklanır ("boyut=1920x1080;olcek=125;…"); yalnız varsayılandan
//! farklı olanlar yazılır.

use crate::account::{self, Setting};
use crate::i18n::{t, tf};
use crate::menu::{check, sub, Item};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Link {
    #[default]
    Auto,
    Fast,
    Slow,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sound {
    #[default]
    Here,
    There,
    Off,
}

/// Birden çok monitörde.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Screens {
    #[default]
    One,
    /// Aynı ekran her monitörde (`mirror`).
    Same,
    /// Uzak masaüstü bütün monitörlere yayılır (tam ekranda).
    All,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Options {
    pub screens: Screens,
    /// Uzak masaüstünün boyutu; yoksa pencereye uyar.
    pub size: Option<(i32, i32)>,
    /// Uzak masaüstünün ölçeği (yüzde); yoksa bu ekranınki.
    pub scale: Option<u32>,
    pub depth: i32,
    pub link: Link,
    pub sound: Sound,
    pub mic: bool,
    pub clipboard: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options { screens: Screens::One, size: None, scale: None, depth: 32, link: Link::Auto, sound: Sound::Here, mic: false, clipboard: true }
    }
}

pub const SIZES: [(i32, i32); 5] = [(1280, 720), (1600, 900), (1920, 1080), (2560, 1440), (3840, 2160)];
/// Laptopta 4K'da açılmış bir oturumu aynı görünümde tutmak için %200'ün üstü de (Uzak Masaüstü %500'e dek alır).
pub const SCALES: [u32; 7] = [100, 125, 150, 175, 200, 250, 300];
pub const DEPTHS: [i32; 3] = [32, 24, 16];

/// Menüden yapılan değişiklik.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Screens(Screens),
    Size(Option<(i32, i32)>),
    Scale(Option<u32>),
    Depth(i32),
    Link(Link),
    Sound(Sound),
    Mic,
    Clipboard,
}

impl Options {
    /// `next`'e geçmek için yeniden bağlanmak gerekir mi (denetim bu ayarları yalnız bağlanırken alır).
    pub fn needs_reconnect(&self, next: &Options) -> bool {
        let live = Options { screens: self.screens, size: self.size, scale: self.scale, ..*next };
        live != *self || (self.screens == Screens::All) != (next.screens == Screens::All)
    }

    pub fn parse(text: &str) -> Options {
        let mut o = Options::default();
        for (name, value) in text.split(';').filter_map(|p| p.split_once('=')) {
            match name {
                "ekran" => {
                    o.screens = match value {
                        "ayni" => Screens::Same,
                        "hepsi" => Screens::All,
                        _ => Screens::One,
                    }
                }
                "boyut" => {
                    let size = value.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                    o.size = size.filter(|s| SIZES.contains(s));
                }
                "olcek" => o.scale = value.parse().ok().filter(|s| SCALES.contains(s)),
                "renk" => o.depth = value.parse().ok().filter(|d| DEPTHS.contains(d)).unwrap_or(o.depth),
                "hiz" => {
                    o.link = match value {
                        "hizli" => Link::Fast,
                        "yavas" => Link::Slow,
                        _ => Link::Auto,
                    }
                }
                "ses" => {
                    o.sound = match value {
                        "uzak" => Sound::There,
                        "kapali" => Sound::Off,
                        _ => Sound::Here,
                    }
                }
                "mikrofon" => o.mic = value == "1",
                "pano" => o.clipboard = value != "0",
                _ => {}
            }
        }
        o
    }

    pub fn format(&self) -> String {
        let mut v = Vec::new();
        match self.screens {
            Screens::One => {}
            Screens::Same => v.push("ekran=ayni".into()),
            Screens::All => v.push("ekran=hepsi".into()),
        }
        if let Some((w, h)) = self.size {
            v.push(format!("boyut={w}x{h}"));
        }
        if let Some(s) = self.scale {
            v.push(format!("olcek={s}"));
        }
        if self.depth != 32 {
            v.push(format!("renk={}", self.depth));
        }
        match self.link {
            Link::Auto => {}
            Link::Fast => v.push("hiz=hizli".into()),
            Link::Slow => v.push("hiz=yavas".into()),
        }
        match self.sound {
            Sound::Here => {}
            Sound::There => v.push("ses=uzak".into()),
            Sound::Off => v.push("ses=kapali".into()),
        }
        if self.mic {
            v.push("mikrofon=1".into());
        }
        if !self.clipboard {
            v.push("pano=0".into());
        }
        v.join(";")
    }

    pub fn with(mut self, c: Change) -> Options {
        match c {
            Change::Screens(s) => self.screens = s,
            Change::Size(s) => self.size = s,
            Change::Scale(s) => self.scale = s,
            Change::Depth(d) => self.depth = d,
            Change::Link(l) => self.link = l,
            Change::Sound(s) => self.sound = s,
            Change::Mic => self.mic = !self.mic,
            Change::Clipboard => self.clipboard = !self.clipboard,
        }
        self
    }
}

pub fn load(key: &str) -> Options {
    account::get(Setting::Options, &account::rdp_id(key)).map(|s| Options::parse(&s)).unwrap_or_default()
}

pub fn store(key: &str, o: &Options) {
    account::set(Setting::Options, &account::rdp_id(key), &o.format());
}

/// Görüntü ve aktarım satırları; seçilen kimlik `base` + dizin olarak `changes`'a düşer.
pub fn items(o: &Options, base: usize) -> (Vec<Item>, Vec<Change>) {
    let mut changes = Vec::new();
    let mut add = |c: Change| {
        changes.push(c);
        base + changes.len() - 1
    };
    let screens = vec![
        check(t("Tek monitör", "One monitor"), add(Change::Screens(Screens::One)), o.screens == Screens::One),
        check(t("Çoğalt: aynı ekran her monitörde", "Duplicate: same screen on every monitor"), add(Change::Screens(Screens::Same)), o.screens == Screens::Same),
        check(t("Genişlet: bütün monitörlere yay", "Extend: spread over all monitors"), add(Change::Screens(Screens::All)), o.screens == Screens::All),
    ];
    let mut sizes = vec![check(t("Pencereye uy", "Fit the window"), add(Change::Size(None)), o.size.is_none()), Item::Line];
    sizes.extend(SIZES.map(|s| check(format!("{} × {}", s.0, s.1), add(Change::Size(Some(s))), o.size == Some(s))));
    let mut scales = vec![check(t("Bu ekran gibi", "Same as this screen"), add(Change::Scale(None)), o.scale.is_none()), Item::Line];
    scales.extend(SCALES.map(|s| check(tf("%{}", "{}%", &[&s]), add(Change::Scale(Some(s))), o.scale == Some(s))));
    let depths = DEPTHS.map(|d| check(tf("{} bit", "{}-bit", &[&d]), add(Change::Depth(d)), o.depth == d)).into();
    let links = vec![
        check(t("Otomatik", "Automatic"), add(Change::Link(Link::Auto)), o.link == Link::Auto),
        check(t("Hızlı ağ (en iyi görüntü)", "Fast network (best picture)"), add(Change::Link(Link::Fast)), o.link == Link::Fast),
        check(t("Yavaş ağ (daha az veri)", "Slow network (less data)"), add(Change::Link(Link::Slow)), o.link == Link::Slow),
    ];
    let sounds = vec![
        check(t("Bu bilgisayarda çal", "Play on this computer"), add(Change::Sound(Sound::Here)), o.sound == Sound::Here),
        check(t("Uzak bilgisayarda çal", "Play on the remote computer"), add(Change::Sound(Sound::There)), o.sound == Sound::There),
        check(t("Çalma", "Don't play"), add(Change::Sound(Sound::Off)), o.sound == Sound::Off),
    ];
    let items = vec![
        sub(t("Ekranlar", "Screens"), screens),
        sub(t("Çözünürlük", "Resolution"), sizes),
        sub(t("Ölçek", "Scale"), scales),
        sub(t("Renk derinliği", "Colour depth"), depths),
        sub(t("Bağlantı hızı", "Connection speed"), links),
        Item::Line,
        sub(t("Uzak ses", "Remote sound"), sounds),
        check(t("Mikrofonu aktar", "Send microphone"), add(Change::Mic), o.mic),
        check(t("Pano ve dosya paylaşımı", "Share clipboard and files"), add(Change::Clipboard), o.clipboard),
    ];
    (items, changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_round_trip() {
        assert_eq!(Options::default().format(), "");
        assert_eq!(Options::parse(""), Options::default());
        let o = Options { screens: Screens::Same, size: Some((1920, 1080)), scale: Some(125), depth: 16, link: Link::Slow, sound: Sound::There, mic: true, clipboard: false };
        assert_eq!(Options::parse(&o.format()), o);
        // Bozuk ve tanınmayan değerler varsayılanda kalır.
        assert_eq!(Options::parse("boyut=1x1;olcek=7;renk=x;hiz=?;yeni=1;bozuk"), Options::default());
    }

    #[test]
    fn every_menu_row_changes_what_it_says() {
        let o = Options::default();
        let (items, changes) = items(&o, 100);
        let mut ids = Vec::new();
        fn walk(items: &[Item], ids: &mut Vec<(usize, bool)>) {
            for i in items {
                match i {
                    Item::Do { id, checked, .. } => ids.push((*id, *checked)),
                    Item::Sub { items, .. } => walk(items, ids),
                    Item::Line => {}
                }
            }
        }
        walk(&items, &mut ids);
        ids.sort();
        assert_eq!(ids.iter().map(|i| i.0).collect::<Vec<_>>(), (100..100 + changes.len()).collect::<Vec<_>>());
        for (id, checked) in ids {
            let c = changes[id - 100];
            let same = o.with(c) == o;
            // Seçili satır seçili kalır; açık/kapalı satır tersine döner.
            assert_eq!(same, checked && !matches!(c, Change::Mic | Change::Clipboard), "{c:?}");
        }
        // Boyut, ölçek ve çoğaltma hemen; bütün monitörlere yayılma ve öbürleri yeniden bağlanınca.
        for c in [Change::Size(Some((1280, 720))), Change::Scale(Some(150)), Change::Screens(Screens::Same)] {
            assert!(!o.needs_reconnect(&o.with(c)), "{c:?}");
        }
        for c in [Change::Mic, Change::Clipboard, Change::Depth(16), Change::Sound(Sound::Off), Change::Link(Link::Slow), Change::Screens(Screens::All)] {
            assert!(o.needs_reconnect(&o.with(c)), "{c:?}");
        }
        let all = o.with(Change::Screens(Screens::All));
        assert!(all.needs_reconnect(&o) && !all.needs_reconnect(&all));
    }
}
