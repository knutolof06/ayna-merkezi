//! Sahneler: birlikte anlamlı ayarları tek tıkla değiştirir, yeniden tıklanınca önceki hâline döner.
//!
//! Hiçbir sahne gizliliğe ya da Mac'in durumuna dokunan bir şeyi (mikrofon, bildirimler, pano geçmişi, birlikte
//! kilitleme/uyutma) açmaz; yalnız kapatabilir.

use windows::core::{w, PCWSTR};

use crate::features::{self, Feature};
use crate::i18n::t;
use crate::{mac, macview, util};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scene {
    Work,
    Smooth,
    Present,
    Quiet,
}

pub const ALL: [Scene; 4] = [Scene::Work, Scene::Smooth, Scene::Present, Scene::Quiet];

/// Seçili sahnenin sırası + 1 (0: yok).
const SETTING: PCWSTR = w!("Sahne");
/// Sahneden önceki ayarlar ve hangilerinin değiştiği (`pack`).
const BEFORE: PCWSTR = w!("SahneOnce");
const TOUCHED: PCWSTR = w!("SahneDegisen");

/// `None`: sahne buna dokunmaz.
struct Plan {
    features: &'static [(Feature, bool)],
    quality: Option<u8>,
    silent: Option<bool>,
}

impl Scene {
    pub fn title(self) -> &'static str {
        match self {
            Scene::Work => t("Çalışma", "Work"),
            Scene::Smooth => t("Akıcı", "Smooth"),
            Scene::Present => t("Sunum", "Presentation"),
            Scene::Quiet => t("Sessiz", "Quiet"),
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Scene::Work => t("4K, ses, ortak pano", "4K, sound, clipboard"),
            Scene::Smooth => t("1080p, 120 FPS", "1080p, 120 FPS"),
            Scene::Present => t("4K, gösterge yok", "4K, no overlay"),
            Scene::Quiet => t("Ses, mikrofon yok", "No sound, no mic"),
        }
    }

    /// Segoe MDL2 simgesi.
    pub fn icon(self) -> &'static str {
        match self {
            Scene::Work => "\u{E821}",
            Scene::Smooth => "\u{E945}",
            Scene::Present => "\u{E786}",
            Scene::Quiet => "\u{E74F}",
        }
    }

    fn plan(self) -> Plan {
        use Feature::*;
        match self {
            Scene::Work => Plan { features: &[(Audio, true), (Clipboard, true), (ClipFiles, true), (Awake, true), (Fps120, false)], quality: Some(2), silent: Some(false) },
            Scene::Smooth => Plan { features: &[(Audio, true), (Overlay, true), (Fps120, true)], quality: Some(0), silent: Some(false) },
            Scene::Present => Plan { features: &[(Audio, true), (Overlay, false), (Notify, false), (Awake, true), (Fps120, false)], quality: Some(2), silent: Some(false) },
            Scene::Quiet => Plan { features: &[(Mic, false), (Notify, false)], quality: None, silent: Some(true) },
        }
    }
}

const QUALITY_SHIFT: u32 = 24;
const SILENT_BIT: u32 = 1 << 26;
const _: () = assert!(features::ALL.len() <= QUALITY_SHIFT as usize);

fn bit(f: Feature) -> u32 {
    1 << features::ALL.iter().position(|x| *x == f).expect("listede olmayan özellik")
}

/// Ayarların tek sayıya sığdırılmış hâli: özellik başına bir bit, görüntü kalitesi, sessizlik.
fn pack(on: impl Fn(Feature) -> bool, quality: u8, silent: bool) -> u32 {
    let bits = features::ALL.iter().filter(|f| on(**f)).fold(0, |a, f| a | bit(*f));
    bits | u32::from(quality.min(3)) << QUALITY_SHIFT | if silent { SILENT_BIT } else { 0 }
}

/// Sahnenin istediği değerler ve dokunduğu bitler.
fn wanted(s: Scene) -> (u32, u32) {
    let p = s.plan();
    let (mut value, mut mask) = (0, 0);
    for (f, on) in p.features {
        mask |= bit(*f);
        value |= if *on { bit(*f) } else { 0 };
    }
    if let Some(q) = p.quality {
        mask |= 3 << QUALITY_SHIFT;
        value |= u32::from(q) << QUALITY_SHIFT;
    }
    if let Some(on) = p.silent {
        mask |= SILENT_BIT;
        value |= if on { SILENT_BIT } else { 0 };
    }
    (value, mask)
}

/// Sahne açılırken saklanacaklar: önceki sahneden kalanlar korunur, yalnız yeni dokunulanlar eklenir.
fn remember((before, touched): (u32, u32), now: u32, mask: u32) -> (u32, u32) {
    let new = mask & !touched;
    (before & touched | now & new, touched | mask)
}

fn current() -> u32 {
    pack(Feature::on, mac::quality(), features::silent())
}

/// Seçili sahne; ayarlardan biri elle değiştirildiyse artık seçili sayılmaz.
pub fn active() -> Option<Scene> {
    let s = *ALL.get((util::read_setting(SETTING)? as usize).checked_sub(1)?)?;
    let (value, mask) = wanted(s);
    if current() & mask == value {
        return Some(s);
    }
    // Sonradan aynı değerlere dönülse de sahne geri gelmez: ayarlar artık kullanıcının kendi seçimi.
    if !cfg!(test) {
        util::write_setting(SETTING, 0);
    }
    None
}

/// Sahneyi açar; seçiliyse önceki ayarlara döner.
pub fn toggle(s: Scene) {
    let was = active();
    // Elle değiştirilmiş bir sahneden kalan kayıt geçersizdir: o ayarlar kullanıcının kendi seçimi.
    let kept = if was.is_some() { (util::read_setting(BEFORE).unwrap_or(0), util::read_setting(TOUCHED).unwrap_or(0)) } else { (0, 0) };
    if was == Some(s) {
        util::write_setting(SETTING, 0);
        util::write_setting(TOUCHED, 0);
        apply(kept.0, kept.1);
        return;
    }
    let (value, mask) = wanted(s);
    let (before, touched) = remember(kept, current(), mask);
    util::write_setting(BEFORE, before);
    util::write_setting(TOUCHED, touched);
    // Önceki sahnenin değiştirip bunun dokunmadığı ayarlar eski hâline döner.
    apply(before & !mask | value, touched);
    util::write_setting(SETTING, ALL.iter().position(|x| *x == s).map_or(0, |i| i as u32 + 1));
}

/// `mask`taki ayarları `value`ya getirir; zaten öyle olana dokunmaz.
fn apply(value: u32, mask: u32) {
    let change = (current() ^ value) & mask;
    for f in features::ALL.into_iter().filter(|f| change & bit(*f) != 0) {
        macview::set_feature(f, value & bit(f) != 0);
    }
    // Sesi açmak sessizliği kaldırır: sessizlik sonra yazılır.
    if mask & SILENT_BIT != 0 {
        features::set_silent(value & SILENT_BIT != 0);
        macview::with_mac(|m| m.apply_features());
    }
    if change & (3 << QUALITY_SHIFT) != 0 {
        macview::with_mac(|m| m.set_quality((value >> QUALITY_SHIFT & 3) as u8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenes_never_turn_on_private_features() {
        use Feature::*;
        for s in ALL {
            for (f, on) in s.plan().features {
                assert!(!on || !matches!(f, Mic | Notify | History | AutoConnect | SyncLock | SyncSleep | KeySwitch), "{s:?}: {f:?}");
            }
        }
    }

    #[test]
    fn leaving_a_scene_restores_everything() {
        let start = pack(|f| matches!(f, Feature::Audio | Feature::Overlay | Feature::Notify), 1, false);
        // Sunum, sonra Akıcı: ilk hâl unutulmaz.
        let (v1, m1) = wanted(Scene::Present);
        let kept = remember((0, 0), start, m1);
        let now = start & !m1 | v1;
        assert_ne!(now, start);
        let (v2, m2) = wanted(Scene::Smooth);
        let (before, touched) = remember(kept, now, m2);
        let now = now & !touched | (before & !m2 | v2) & touched;
        assert_eq!(now & m2, v2);
        // Yalnız Sunum'un dokunduğu bildirim Akıcı'ya geçince geri gelir.
        assert_ne!(now & bit(Feature::Notify), 0);
        assert_eq!(now & !touched | before & touched, start);
    }

    #[test]
    fn packed_settings_do_not_collide() {
        let features: u32 = features::ALL.iter().map(|f| bit(*f)).sum();
        assert_eq!(features.count_ones() as usize, features::ALL.len());
        assert_eq!(features & (3 << QUALITY_SHIFT | SILENT_BIT), 0);
        assert_eq!(3 << QUALITY_SHIFT & SILENT_BIT, 0);
    }
}
