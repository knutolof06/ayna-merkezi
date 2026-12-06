//! Kısayollardan, başlatıcıdan ve Özellikler penceresinden çalıştırılan eylemler.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::i18n::t;
use crate::macextra::Power;
use crate::macview::{self, Look};
use crate::{featview, launcher, util};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Window,
    Full,
    Mini,
    Shot,
    Record,
    Launcher,
    Wake,
    Sleep,
    Lock,
    Restart,
    ShutDown,
    Features,
}

/// Ctrl+Alt kısayolları (eylem, sanal tuş). Türkçe klavyede Ctrl+Alt = AltGr: karakter üreten tuşlar
/// (Q @, E €, T ₺, S ß) kullanılmaz.
pub const HOTKEYS: [(Action, u32); 6] =
    [(Action::Window, 0x4D), (Action::Full, 0x46), (Action::Mini, 0x4B), (Action::Shot, 0x50), (Action::Record, 0x52), (Action::Launcher, 0x4C)];

impl Action {
    pub fn title(self) -> &'static str {
        match self {
            Action::Window => t("Mac penceresi", "Mac window"),
            Action::Full => t("Tam ekran", "Full screen"),
            Action::Mini => t("Mini pencere", "Mini window"),
            Action::Shot => t("Ekran görüntüsü", "Screenshot"),
            Action::Record => {
                if macview::recording() {
                    t("Kaydı bitir", "Stop recording")
                } else {
                    t("Ekranı kaydet", "Record screen")
                }
            }
            Action::Launcher => t("Uygulama başlat", "Launch an app"),
            Action::Wake => t("Mac'i uyandır", "Wake the Mac"),
            Action::Sleep => t("Mac'i uyut", "Sleep the Mac"),
            Action::Lock => t("Mac'i kilitle", "Lock the Mac"),
            Action::Restart => t("Yeniden başlat", "Restart the Mac"),
            Action::ShutDown => t("Mac'i kapat", "Shut down the Mac"),
            Action::Features => t("Özellikler", "Features"),
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Action::Window => "Ctrl+Alt+M",
            Action::Full => "Ctrl+Alt+F",
            Action::Mini => "Ctrl+Alt+K",
            Action::Shot => "Ctrl+Alt+P",
            Action::Record => "Ctrl+Alt+R",
            Action::Launcher => "Ctrl+Alt+L",
            _ => "",
        }
    }

    /// Yalnız Mac bağlıyken yapılabilir.
    pub fn needs_mac(self) -> bool {
        matches!(self, Action::Shot | Action::Record | Action::Sleep | Action::Lock | Action::Restart | Action::ShutDown)
    }
}

fn ask(text: &str) -> bool {
    let text = util::wide(text);
    let style = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST;
    unsafe { MessageBoxW(HWND::default(), PCWSTR(text.as_ptr()), w!("Ayna Merkezi"), style) == IDYES }
}

/// Arayüz iş parçacığında ve pencere durumu ödünç alınmadan çağrılır (soru kutusu ileti pompalar).
pub fn run(action: Action) {
    if action.needs_mac() && !macview::connected() {
        macview::say(t("Önce Mac'e bağlanın.", "Connect to the Mac first."));
        return;
    }
    match action {
        Action::Window => macview::toggle(),
        Action::Full => macview::toggle_look(Look::Full),
        Action::Mini => macview::toggle_look(Look::Mini),
        Action::Shot => macview::screenshot(),
        Action::Record => macview::toggle_recording(),
        Action::Launcher => launcher::toggle(),
        Action::Wake => macview::wake(),
        Action::Features => featview::show(),
        Action::Sleep => macview::power(Power::Sleep),
        Action::Lock => {
            if ask(t(
                "Mac kilitlensin mi?\n\nAçmak için parolanızı Mac penceresinde yazarsınız. Mac'e bağlı klavye ya da ekran yoksa önce Mac parolanızı bildiğinizden emin olun.",
                "Lock the Mac?\n\nTo unlock it, type your password in the Mac window. If no keyboard or display is attached to the Mac, make sure you know its password first.",
            )) {
                macview::power(Power::Lock);
            }
        }
        Action::Restart => {
            let text = if macview::auto_login() {
                t("Mac yeniden başlatılsın mı? Kaydedilmemiş işler kaybolabilir.", "Restart the Mac? Unsaved work may be lost.")
            } else {
                t(
                    "Mac yeniden başlatılsın mı?\n\nBu Mac'te otomatik oturum açma kapalı: açılınca birisi Mac'in başında parolayı girene dek bu bilgisayardan BAĞLANILAMAZ. Mac'te ekran ya da klavye yoksa \"Hayır\" deyin.",
                    "Restart the Mac?\n\nAutomatic login is off on this Mac: after the restart you CANNOT connect from this PC until someone enters the password at the Mac. Choose \"No\" if the Mac has no display or keyboard.",
                )
            };
            if ask(text) {
                macview::power(Power::Restart);
            }
        }
        Action::ShutDown => {
            if ask(t(
                "Mac tamamen kapatılsın mı?\n\nKapalı bir Mac bu bilgisayardan AÇILAMAZ; güç düğmesine basmanız gerekir. Yeniden buradan kullanacaksanız \"Mac'i uyut\" seçin.",
                "Shut down the Mac completely?\n\nA Mac that is off CANNOT be turned on from this PC; you have to press its power button. To use it from here again, choose \"Sleep the Mac\" instead.",
            )) {
                macview::power(Power::ShutDown);
            }
        }
    }
}
