//! Açılıp kapatılabilen özellikler (Ayarlar › Özellikler). Her biri kayıt defterinde bir ayardır.
//! Gizliliğe ya da başka bir cihazın durumuna dokunanlar (mikrofon, bildirimler, pano geçmişi,
//! birlikte kilitle/uyut)
//! varsayılan kapalıdır. Bilgisayar kapanınca Mac'in uyuması açıktır (kullanıcı isteği).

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
    /// Açılışta ve Mac penceresi açılınca bağlanılır; kapalıyken yalnız Bağlan düğmesiyle.
    AutoConnect,
    /// Bağlanırken uyuyan Mac uyandırılır.
    AutoWake,
    /// Her yerde çalışan Ctrl+Alt kısayolları.
    Hotkeys,
    /// Tam ekranda FPS ve gecikme göstergesi.
    Overlay,
    /// Fare Mac'e geçmez: atanan tuşla geçilir (`control`).
    KeySwitch,
    /// Mac'ten Windows'a dönüş (ve oyunun fare kilidinden çıkış) tuşu 5 sn basılı tutmak ister; kapalıyken
    /// bir basış yeter.
    HoldBack,
    /// Mac ekranı 120 Hz (her görüntü kalitesinde).
    Fps120,
    /// Bu bilgisayar kilitlenince Mac de kilitlenir.
    SyncLock,
    /// Bu bilgisayar uyuyunca Mac uyur, uyanınca Mac de uyandırılır.
    SyncSleep,
    /// Bu bilgisayar kapatılınca Mac uyur (yeniden başlatma ve oturum kapatma sayılmaz).
    OffSleep,
    /// Pano paylaşımı (`clipboard` modülünün ayarı).
    Clipboard,
    /// Kopyalanan dosyalar da panoyla taşınır.
    ClipFiles,
    /// Son 30 saniye bellekte tutulur (Ctrl+Alt+B kaydeder).
    Replay,
    /// Başlatıcı Mac'teki dosyaları da arar.
    FileSearch,
    /// Kopyalananların listesi (Ctrl+Alt+V); yalnız bellekte.
    History,
}

/// Sabit sıra (sahneler bit numarası olarak da kullanır: yenisi sona eklenir).
pub const ALL: [Feature; 20] = [
    Feature::Audio,
    Feature::MuteMac,
    Feature::Mic,
    Feature::Clipboard,
    Feature::ClipFiles,
    Feature::History,
    Feature::FileSearch,
    Feature::Replay,
    Feature::KeySwitch,
    Feature::HoldBack,
    Feature::Hotkeys,
    Feature::Overlay,
    Feature::Fps120,
    Feature::Notify,
    Feature::Awake,
    Feature::AutoConnect,
    Feature::AutoWake,
    Feature::SyncLock,
    Feature::SyncSleep,
    Feature::OffSleep,
];

impl Feature {
    fn setting(self) -> (PCWSTR, bool) {
        match self {
            Feature::Audio => (w!("OzSes"), true),
            Feature::MuteMac => (w!("OzMacSustur"), true),
            Feature::Mic => (w!("OzMikrofon"), false),
            Feature::Notify => (w!("OzBildirim"), false),
            Feature::Awake => (w!("OzUyanik"), true),
            Feature::AutoConnect => (w!("OzKendiBaglan"), false),
            Feature::AutoWake => (w!("OzUyandir"), true),
            Feature::Hotkeys => (w!("OzKisayol"), true),
            Feature::Overlay => (w!("OzGosterge"), true),
            Feature::KeySwitch => (w!("OzTuslaGecis"), false),
            Feature::HoldBack => (w!("OzGecis5Sn"), true),
            Feature::Fps120 => (w!("Oz120Fps"), false),
            Feature::SyncLock => (w!("OzBirlikteKilit"), false),
            Feature::SyncSleep => (w!("OzBirlikteUyku"), false),
            Feature::OffSleep => (w!("OzKapaninca"), true),
            Feature::Clipboard => (w!("PanoPaylas"), true),
            Feature::ClipFiles => (w!("OzDosyaPano"), true),
            Feature::Replay => (w!("OzTekrar"), true),
            Feature::FileSearch => (w!("OzDosyaAra"), true),
            Feature::History => (w!("OzPanoGecmisi"), false),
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
            Feature::AutoConnect => t("Mac'e kendiliğinden bağlan", "Connect to the Mac automatically"),
            Feature::AutoWake => t("Bağlanırken Mac'i uyandır", "Wake the Mac when connecting"),
            Feature::Hotkeys => t("Ctrl+Alt kısayolları", "Ctrl+Alt shortcuts"),
            Feature::Overlay => t("Tam ekranda FPS göstergesi", "FPS overlay in full screen"),
            Feature::KeySwitch => t("Mac'e tuşla geç", "Switch to the Mac by key"),
            Feature::HoldBack => t("Dönerken 5 saniye say", "5-second hold to return"),
            Feature::Fps120 => t("120 FPS (deneysel)", "120 FPS (experimental)"),
            Feature::SyncLock => t("Birlikte kilitle", "Lock together"),
            Feature::SyncSleep => t("Birlikte uyu, birlikte uyan", "Sleep and wake together"),
            Feature::OffSleep => t("Bilgisayar kapanınca Mac uyusun", "Sleep the Mac at shutdown"),
            Feature::Clipboard => t("Pano paylaşımı", "Shared clipboard"),
            Feature::ClipFiles => t("Dosyaları kopyala / yapıştır", "Copy and paste files"),
            Feature::Replay => t("Son 30 saniyeyi hazır tut", "Keep the last 30 seconds"),
            Feature::FileSearch => t("Başlatıcıda Mac dosyaları", "Mac files in the launcher"),
            Feature::History => t("Pano geçmişi", "Clipboard history"),
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Feature::Audio => t("Kapalıyken kayıtlar da sessiz olur", "When off, recordings are silent too"),
            Feature::MuteMac => t("Ses iki yerden birden gelmesin", "So the sound isn't heard twice"),
            Feature::Mic => t("Mac'te ücretsiz BlackHole sürücüsü gerekir", "Needs the free BlackHole driver on the Mac"),
            Feature::Notify => t("Mac'e gelen bildirim sağ altta çıkar", "Shown at the bottom right"),
            Feature::Awake => t("Mac penceresi açıkken uykuya dalmaz", "While its window is open"),
            Feature::AutoConnect => t("Kapalıysa yalnız Bağlan düğmesiyle", "When off, only the Connect button does"),
            Feature::AutoWake => t("Kablolu ağda güvenilir, Wi-Fi'de değişir", "Reliable on Ethernet, varies on Wi-Fi"),
            Feature::Hotkeys => t("M, F, K, P, R, L, B, C, V, O", "M, F, K, P, R, L, B, C, V, O"),
            Feature::Overlay => t("Köşede kare hızı ve gecikme", "Frame rate and latency in the corner"),
            Feature::KeySwitch => t("Fare Mac'e geçmez, atanan tuş geçirir", "The chosen key switches, not the mouse"),
            Feature::HoldBack => t("Kapalıysa tuşa bir kez basmak yeter", "When off, one press is enough"),
            Feature::Fps120 => t("Monitörsüz Mac'te; Mac'i daha çok yorar", "For a Mac without a monitor; more load"),
            Feature::SyncLock => t("Mac'i açmak için parolası pencerede yazılır", "Unlock the Mac by typing its password"),
            Feature::SyncSleep => t("Bu bilgisayar uyuyunca Mac de uyur", "The Mac follows this PC"),
            Feature::OffSleep => t("Yeniden başlatınca uyumaz", "Not when this PC restarts"),
            Feature::Clipboard => t("Metin ve resim iki yönde", "Text and images, both ways"),
            Feature::ClipFiles => t("Ctrl+C ile kopyala, öbür tarafta Ctrl+V", "Ctrl+C here, Ctrl+V there, both ways"),
            Feature::Replay => t("Ctrl+Alt+B ile kaydedilir", "Ctrl+Alt+B saves it"),
            Feature::FileSearch => t("Ctrl+Alt+L'de dosya adı yazın", "Type a file name in Ctrl+Alt+L"),
            Feature::History => t("Ctrl+Alt+V ile açılır, diske yazılmaz", "Ctrl+Alt+V opens it; never saved to disk"),
        }
    }
}

const SILENT: PCWSTR = w!("OzSessiz");

/// Mac simgesinin menüsündeki hoparlör: Mac'in sesi ne burada ne Mac'te duyulur.
pub fn silent() -> bool {
    util::read_setting(SILENT).is_some_and(|v| v != 0)
}

pub fn set_silent(on: bool) {
    util::write_setting(SILENT, u32::from(on));
}

/// Mac'e bildirilen bitler (0x2D FEATURES).
pub const BIT_AUDIO: u8 = 1;
pub const BIT_MUTE: u8 = 2;
pub const BIT_NOTIFY: u8 = 4;
pub const BIT_AWAKE: u8 = 8;
pub const BIT_MIC: u8 = 16;
/// Mac şu an kullanılıyor (ekranı uyansın).
pub const BIT_IN_USE: u8 = 32;
/// Mac'te kopyalanan dosyalar bildirilsin.
pub const BIT_FILES: u8 = 64;

pub fn bits(in_use: bool) -> u8 {
    let bit = |f: Feature, b: u8| if f.on() { b } else { 0 };
    bit(Feature::Audio, BIT_AUDIO)
        | bit(Feature::MuteMac, BIT_MUTE)
        // Mac hoparlörünü yalnız ses buraya gelirken susturur: sessizken ikisi birden istenir.
        | if silent() { BIT_AUDIO | BIT_MUTE } else { 0 }
        | bit(Feature::Notify, BIT_NOTIFY)
        | if in_use { bit(Feature::Awake, BIT_AWAKE) | BIT_IN_USE } else { 0 }
        | bit(Feature::Mic, BIT_MIC)
        | if Feature::Clipboard.on() { bit(Feature::ClipFiles, BIT_FILES) } else { 0 }
}
