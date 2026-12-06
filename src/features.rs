//! Açılıp kapatılabilen özellikler (Ayarlar › Özellikler). Her biri kayıt defterinde bir ayardır.
//! Gizliliğe ya da başka bir cihazın durumuna dokunanlar (mikrofon, bildirimler, birlikte kilitle/uyut)
//! varsayılan kapalıdır.

use windows::core::{w, PCWSTR};

use crate::i18n::t;
use crate::util;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Feature {
    /// Mac'in sesi bu bilgisayarda çalar.
    Audio,
    /// Ses buraya gelirken Mac'in kendi hoparlörü susar.
    MuteMac,
    /// Bu bilgisayarın mikrofonu Mac'e gider.
    Mic,
    /// Mac bildirimleri Windows'ta görünür.
    Notify,
    /// Mac kullanılırken kendiliğinden uykuya dalmaz.
    Awake,
    /// Mac penceresi açılınca uyuyan Mac uyandırılır.
    AutoWake,
    /// Her yerde çalışan Ctrl+Alt kısayolları.
    Hotkeys,
    /// Tam ekranda FPS ve gecikme göstergesi.
    Overlay,
    /// Bu bilgisayar kilitlenince Mac de kilitlenir.
    SyncLock,
    /// Bu bilgisayar uyuyunca Mac uyur, uyanınca Mac de uyandırılır.
    SyncSleep,
    /// Pano paylaşımı (`clipboard` modülünün ayarı).
    Clipboard,
}

/// Özellikler penceresindeki sıra.
pub const ALL: [Feature; 11] = [
    Feature::Audio,
    Feature::MuteMac,
    Feature::Mic,
    Feature::Clipboard,
    Feature::Notify,
    Feature::Hotkeys,
    Feature::Overlay,
    Feature::Awake,
    Feature::AutoWake,
    Feature::SyncLock,
    Feature::SyncSleep,
];

impl Feature {
    fn setting(self) -> (PCWSTR, bool) {
        match self {
            Feature::Audio => (w!("OzSes"), true),
            Feature::MuteMac => (w!("OzMacSustur"), true),
            Feature::Mic => (w!("OzMikrofon"), false),
            Feature::Notify => (w!("OzBildirim"), false),
            Feature::Awake => (w!("OzUyanik"), true),
            Feature::AutoWake => (w!("OzUyandir"), true),
            Feature::Hotkeys => (w!("OzKisayol"), true),
            Feature::Overlay => (w!("OzGosterge"), true),
            Feature::SyncLock => (w!("OzBirlikteKilit"), false),
            Feature::SyncSleep => (w!("OzBirlikteUyku"), false),
            Feature::Clipboard => (w!("PanoPaylas"), true),
        }
    }

    pub fn on(self) -> bool {
        let (key, default) = self.setting();
        util::read_setting(key).map_or(default, |v| v != 0)
    }

    pub fn set(self, on: bool) {
        util::write_setting(self.setting().0, u32::from(on));
    }

    pub fn title(self) -> &'static str {
        match self {
            Feature::Audio => t("Mac sesi bu bilgisayarda", "Mac sound on this PC"),
            Feature::MuteMac => t("Mac'in hoparlörünü sustur", "Mute the Mac's own speaker"),
            Feature::Mic => t("Mikrofonu Mac'e aktar", "Send microphone to the Mac"),
            Feature::Notify => t("Mac bildirimleri (deneysel)", "Mac notifications (experimental)"),
            Feature::Awake => t("Kullanırken Mac uyumasın", "Keep the Mac awake while in use"),
            Feature::AutoWake => t("Pencere açılınca Mac'i uyandır", "Wake the Mac when opening it"),
            Feature::Hotkeys => t("Ctrl+Alt kısayolları", "Ctrl+Alt shortcuts"),
            Feature::Overlay => t("Tam ekranda FPS göstergesi", "FPS overlay in full screen"),
            Feature::SyncLock => t("Birlikte kilitle", "Lock together"),
            Feature::SyncSleep => t("Birlikte uyu, birlikte uyan", "Sleep and wake together"),
            Feature::Clipboard => t("Pano paylaşımı", "Shared clipboard"),
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Feature::Audio => t("Oyun, video ve müzik buradan duyulur", "Games, video and music play here"),
            Feature::MuteMac => t("Ses iki yerden birden gelmesin", "So the sound isn't heard twice"),
            Feature::Mic => t("Mac'te ücretsiz BlackHole sürücüsü gerekir", "Needs the free BlackHole driver on the Mac"),
            Feature::Notify => t("Mac'e gelen bildirim sağ altta çıkar", "Shown at the bottom right"),
            Feature::Awake => t("Mac penceresi açıkken uykuya dalmaz", "While its window is open"),
            Feature::AutoWake => t("Kablolu ağda güvenilir, Wi-Fi'de değişir", "Reliable on Ethernet, varies on Wi-Fi"),
            Feature::Hotkeys => t("M, F (tam ekran), K (mini), P, R, L", "M, F (full screen), K (mini), P, R, L"),
            Feature::Overlay => t("Köşede kare hızı ve gecikme", "Frame rate and latency in the corner"),
            Feature::SyncLock => t("Mac'i açmak için parolası pencerede yazılır", "Unlock the Mac by typing its password"),
            Feature::SyncSleep => t("Bu bilgisayar uyuyunca Mac de uyur", "The Mac follows this PC"),
            Feature::Clipboard => t("Metin ve resim iki yönde", "Text and images, both ways"),
        }
    }
}

/// Mac'e bildirilen bitler (0x2D FEATURES).
pub const BIT_AUDIO: u8 = 1;
pub const BIT_MUTE: u8 = 2;
pub const BIT_NOTIFY: u8 = 4;
pub const BIT_AWAKE: u8 = 8;
pub const BIT_MIC: u8 = 16;
/// Mac şu an kullanılıyor (ekranı uyansın).
pub const BIT_IN_USE: u8 = 32;

pub fn bits(in_use: bool) -> u8 {
    let bit = |f: Feature, b: u8| if f.on() { b } else { 0 };
    bit(Feature::Audio, BIT_AUDIO)
        | bit(Feature::MuteMac, BIT_MUTE)
        | bit(Feature::Notify, BIT_NOTIFY)
        | if in_use { bit(Feature::Awake, BIT_AWAKE) | BIT_IN_USE } else { 0 }
        | bit(Feature::Mic, BIT_MIC)
}
