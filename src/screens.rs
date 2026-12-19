//! Uzak Masaüstü ve Windows ekranlarının ortak yüzü: hangi ekran açık ve önde, ekran görüntüsü, kayıt, son 30
//! saniye, Ctrl+Alt kısayolları ve geçiş tuşu seçimi. Mac ekranı kendi modülünde (`macview`, `control`) kalır.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic};

use crate::account::{self, Setting};
use crate::actions::Action;
use crate::i18n::t;
use crate::menu::{self, check, sub, Item};
use crate::taskbar::Device;
use crate::{keyswitch, panel, pcview, rdp, rdpview, toast, wincap};

/// Görünür bir ekran.
pub struct Screen {
    pub device: Device,
    /// Hesap kimliği (`account`).
    pub id: String,
    pub name: String,
    pub frame: HWND,
    pub connected: bool,
}

impl Screen {
    /// Görüntünün bulunduğu pencere: Uzak Masaüstü tam ekranda ayrı bir pencere açar.
    pub fn surface(&self) -> HWND {
        match &self.device {
            Device::Rdp(_) => unsafe { rdpview::surface(self.frame) },
            _ => self.frame,
        }
    }
}

pub fn id_of(device: &Device) -> Option<String> {
    match device {
        Device::Rdp(k) => Some(account::rdp_id(k)),
        Device::Pc(c) => Some(account::pc_id(c)),
        _ => None,
    }
}

/// Ekranı açık ve görünür olan hesaplar.
pub fn visible() -> Vec<Screen> {
    let mut v: Vec<Screen> = rdpview::visible()
        .into_iter()
        .map(|(key, name, frame, connected)| Screen { id: account::rdp_id(&key), device: Device::Rdp(key), name, frame, connected })
        .collect();
    v.extend(pcview::rows().into_iter().filter_map(|r| {
        let frame = pcview::frame(&r.key)?;
        Some(Screen { id: account::pc_id(&r.key), device: Device::Pc(r.key), name: r.label, frame, connected: r.open })
    }));
    v.retain(|s| unsafe { !IsIconic(s.frame).as_bool() });
    v
}

fn find(device: &Device) -> Option<Screen> {
    visible().into_iter().find(|s| s.device == *device)
}

/// Önde duran ekran.
pub fn front() -> Option<Screen> {
    let f = unsafe { GetForegroundWindow() };
    // Tam ekranda geçiş tuşu beklenirken öndeki pencere perdedir.
    let f = keyswitch::guarded(f).map_or(f, |g| g.0);
    visible().into_iter().find(|s| s.frame == f || s.surface() == f)
}

/// Ctrl+Alt kısayolu öndeki ekrana uygulanır; önde bu ekranlardan biri yoksa `false` (Mac'inki çalışır).
pub fn run(action: Action) -> bool {
    if !matches!(action, Action::Window | Action::Full | Action::Mini | Action::Shot | Action::Record | Action::Replay) {
        return false;
    }
    let Some(s) = front() else { return false };
    let panel_act = |a| match &s.device {
        Device::Rdp(k) => rdp::panel_act(k, a),
        Device::Pc(c) => pcview::panel_act(c, a),
        _ => {}
    };
    match action {
        Action::Window => match &s.device {
            Device::Rdp(k) => rdpview::hide_key(k),
            Device::Pc(c) => pcview::icon_click(c, false),
            _ => {}
        },
        Action::Full => panel_act(panel::Act::Full),
        Action::Mini => panel_act(panel::Act::Mini),
        _ => tool(&s, action),
    }
    true
}

fn tool(s: &Screen, action: Action) {
    if !s.connected && wincap::recording(s.frame).is_none() {
        toast::show(s.frame, t("Önce bağlanın.", "Connect first."));
        return;
    }
    match action {
        Action::Shot => wincap::screenshot(s.frame, s.surface(), &s.name),
        Action::Record => wincap::toggle_recording(s.frame, s.surface(), &s.name),
        Action::Replay => wincap::save_replay(s.frame, &s.name),
        _ => {}
    }
}

fn keeps_replay(id: &str) -> bool {
    account::get(Setting::Replay, id).is_some()
}

/// Ekran bağlandı ya da ayar değişti: son 30 saniye isteniyorsa tutulmaya başlanır.
pub fn apply_replay(s: &Screen) {
    wincap::keep_replay(s.frame, s.surface(), keeps_replay(&s.id) && s.connected);
}

// ---------------------------------------------------------------------------------------------
// Menü: ekranın özellikler menüsünün ortak satırları.

const SHOT: usize = 1000;
const RECORD: usize = 1001;
const REPLAY: usize = 1002;
const KEEP: usize = 1003;
/// Geçiş tuşu: `KEYS` yok, sonrası `keyswitch::KEYS` sırasıyla.
const KEYS: usize = 1100;

pub fn items(device: &Device) -> Vec<Item> {
    let Some(id) = id_of(device) else { return Vec::new() };
    let open = find(device).filter(|s| s.connected);
    let recording = open.as_ref().is_some_and(|s| wincap::recording(s.frame).is_some());
    let keep = keeps_replay(&id);
    let line = |label: String, id, enabled| Item::Do { label, id, checked: false, enabled };
    let with_key = |a: Action, title: &str| format!("{title}\t{}", a.shortcut());
    let current = keyswitch::key_of(&id);
    let mut keys = vec![check(t("Kapalı", "Off"), KEYS, current.is_none()), Item::Line];
    for (i, vk) in keyswitch::KEYS.into_iter().enumerate() {
        keys.push(Item::Do { label: keyswitch::name(vk), id: KEYS + 1 + i, checked: current == Some(vk), enabled: current == Some(vk) || keyswitch::free(vk) });
    }
    vec![
        line(with_key(Action::Shot, t("Ekran görüntüsü", "Screenshot")), SHOT, open.is_some()),
        line(with_key(Action::Record, if recording { t("Kaydı bitir", "Stop recording") } else { t("Ekranı kaydet", "Record screen") }), RECORD, open.is_some()),
        line(with_key(Action::Replay, t("Son 30 saniye", "Last 30 seconds")), REPLAY, open.is_some() && keep),
        check(t("Son 30 saniyeyi hazır tut", "Keep the last 30 seconds"), KEEP, keep),
        Item::Line,
        sub(t("Geçiş tuşu", "Switch key"), keys),
    ]
}

/// Ortak satırlardan biri seçildiyse işini yapar.
pub fn pick(device: &Device, id: usize) -> bool {
    let Some(account) = id_of(device) else { return false };
    let action = match id {
        SHOT => Action::Shot,
        RECORD => Action::Record,
        REPLAY => Action::Replay,
        KEEP => {
            account::set(Setting::Replay, &account, if keeps_replay(&account) { "" } else { "1" });
            if let Some(s) = find(device) {
                apply_replay(&s);
            }
            return true;
        }
        KEYS => {
            keyswitch::set_key(&account, None);
            return true;
        }
        _ => {
            let Some(vk) = id.checked_sub(KEYS + 1).and_then(|i| keyswitch::KEYS.get(i)) else { return false };
            keyswitch::set_key(&account, Some(*vk));
            return true;
        }
    };
    if let Some(s) = find(device) {
        tool(&s, action);
    }
    true
}

/// Ekranın özellikler menüsünü açar: ortak satırlar, altında ekrana özgü olanlar (`own`, kimlikleri 1–999).
/// Ekrana özgü bir satır seçildiyse kimliğini verir.
pub fn open_menu(device: &Device, own: Vec<Item>) -> Option<usize> {
    let mut all = items(device);
    if !own.is_empty() {
        all.push(Item::Line);
        all.extend(own);
    }
    menu::popup(panel::window(), &all).filter(|id| !pick(device, *id))
}
