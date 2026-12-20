//! Ayarlar penceresinin sayfaları. Bir sayfa, durumdan (`Info`) üretilen düz bir parça listesidir (`El`): hem çizim
//! hem tıklama hem klavye aynı listeden okur, böylece görünen yer ile tıklanan yer ayrışamaz.
//!
//! Ölçüler 96 DPI'da pikseldir; pencere ölçekler ve kaydırır (`hub`).

use windows::Win32::Graphics::Gdi::*;

use crate::actions::{self, Action};
use crate::features::Feature;
use crate::i18n::{self, t, tf};
use crate::look::*;
use crate::macextra::Status;
use crate::macview;
use crate::rdp::{self, Row};
use crate::scenes::{self, Scene};
use crate::taskbar::{draw_mac, draw_pc, draw_rdp, fill, round_rect_sdf, stroke, Canvas};
use crate::{auto, control, launcher, mac, macscreens, pcview, update, util};

pub const W: f32 = 960.0;
pub const H: f32 = 656.0;
/// Soldaki menü.
pub const RAIL: f32 = 212.0;
/// Sayfa başlığı; altındaki gövde kayar.
pub const HEAD: f32 = 64.0;
const PAD: f32 = 20.0;
const X0: f32 = RAIL + PAD;
const X1: f32 = W - PAD;
const GAP: f32 = 12.0;
/// İki sütunlu sayfalar.
const COL: f32 = (X1 - X0 - GAP) / 2.0;
const ROW: f32 = 45.0;
const ACCOUNT: f32 = 54.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Home,
    Mac,
    Computers,
    Share,
    Features,
    Keys,
    General,
}

impl Page {
    pub const ALL: [Page; 7] = [Page::Home, Page::Mac, Page::Computers, Page::Share, Page::Features, Page::Keys, Page::General];

    pub fn title(self) -> &'static str {
        match self {
            Page::Home => t("Genel bakış", "Overview"),
            Page::Mac => "Mac",
            Page::Computers => t("Bilgisayarlar", "Computers"),
            Page::Share => t("Paylaşım", "Sharing"),
            Page::Features => t("Özellikler", "Features"),
            Page::Keys => t("Kısayollar", "Shortcuts"),
            Page::General => t("Genel", "General"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Page::Home => "\u{E80F}",
            Page::Mac => "\u{E7F4}",
            Page::Computers => "\u{E977}",
            Page::Share => "\u{E72D}",
            Page::Features => "\u{E9E9}",
            Page::Keys => "\u{E765}",
            Page::General => "\u{E713}",
        }
    }
}

/// Hesap listesi: Uzak Masaüstü hesapları ya da Windows bilgisayarlar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum L {
    Rdp,
    Pc,
}

/// Tıklanan (ya da klavyeyle seçilen) şey.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ctl {
    /// Soluk denetim: tıklama altındaki satıra geçmesin.
    Nothing,
    Close,
    Go(Page),
    Search,
    MacSwitch,
    MacButton,
    Screens,
    Quality,
    SleepTime,
    /// Mac'e geçiş tuşu.
    Key,
    Feature(Feature),
    Scene(Scene),
    Do(Action),
    /// Listenin ana ikon anahtarı.
    Switch(L),
    /// Satır (bağlanır), satırdaki ikon anahtarı ve menü düğmesi.
    Row(L, usize),
    RowSwitch(L, usize),
    RowMore(L, usize),
    Add(L),
    RdpScan,
    ShareSwitch,
    ShareCopy,
    ShareKick,
    ShareFiles,
    ShareDisplays,
    /// Güvenilen cihazın "Sorusuz" anahtarı.
    AutoSwitch(usize),
    Forget(usize),
    Autostart,
    Language,
    Update,
    Theme(u32),
    Log,
}

/// "Bu bilgisayarı paylaş"ın durumu.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Share {
    pub on: bool,
    pub code: String,
    pub active: Option<String>,
    /// Pano ve dosya paylaşımına izin var mı.
    pub files: bool,
    /// Bağlanılınca kapalı monitörler devre dışı kalsın mı.
    pub displays: bool,
    /// Paylaşım açık ama çalışmıyorsa nedeni.
    pub problem: Option<String>,
    pub trusted: Vec<crate::pchost::Device>,
}

impl Share {
    fn read() -> Share {
        let on = crate::pchost::enabled();
        Share {
            on,
            code: if on { crate::pchost::code() } else { String::new() },
            active: crate::pchost::active_name(),
            files: crate::pchost::sharing_allowed(),
            displays: crate::pcdisplay::enabled(),
            problem: crate::pchost::problem(),
            trusted: if on { crate::pchost::trusted_devices() } else { Vec::new() },
        }
    }
}

/// Sayfaların gösterdiği durum.
#[derive(Clone, Default)]
pub struct Info {
    pub page: Option<Page>,
    pub query: String,
    /// Pencerenin boyu (mantıksal piksel; 0: `H`): menünün altı kısa pencerede de görünür.
    pub view: f32,
    /// Yeni geçiş tuşu bekleniyor.
    pub waiting: bool,
    pub pc_name: String,
    pub mac_on: bool,
    pub mac_connected: bool,
    pub mac_status: String,
    pub stats: Option<Status>,
    pub recording: bool,
    pub rdp_on: bool,
    pub pc_on: bool,
    pub rows: Vec<Row>,
    pub pc_rows: Vec<Row>,
    pub share: Share,
    pub update: Option<update::Status>,
    pub build: u32,
    pub autostart: bool,
}

impl Info {
    /// Güncel durumu okur. Hesap listesi o an meşgulse öncekiler kalır.
    pub fn refresh(&mut self) {
        if self.pc_name.is_empty() {
            self.pc_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into());
        }
        self.mac_on = macview::enabled();
        self.mac_connected = macview::connected();
        self.mac_status = macview::status();
        self.stats = macview::with_mac(|m| m.extra().status()).flatten();
        self.recording = macview::recording();
        self.rdp_on = rdp::enabled();
        self.pc_on = pcview::enabled();
        if let Some(rows) = rdp::rows() {
            self.rows = rows;
        }
        self.pc_rows = pcview::rows();
        self.share = Share::read();
        self.update = Some(update::status());
        self.build = update::build();
        self.autostart = util::autostart_enabled();
    }

    pub fn page(&self) -> Page {
        self.page.unwrap_or(Page::Home)
    }

    fn view(&self) -> f32 {
        if self.view > 0.0 {
            self.view.max(490.0)
        } else {
            H
        }
    }

    pub fn list(&self, which: L) -> &[Row] {
        match which {
            L::Rdp => &self.rows,
            L::Pc => &self.pc_rows,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Parçalar

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Face {
    Head,
    Name,
    Body,
    Small,
    Title,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ink {
    Text,
    Dim,
    Accent,
    Good,
    Danger,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Primary,
    Plain,
    /// Kırmızı zemin.
    Stop,
    /// Sade zemin, kırmızı yazı.
    Risky,
    /// Şu an yapılamaz (Mac bağlı değil).
    Faint,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Glyph {
    Mac,
    Rdp,
    Pc,
    Share,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    Card,
    /// Ayna: solda bu bilgisayar, sağda Mac, arada sır çizgisi.
    Stage { lit: bool, shared: bool },
    Line,
    /// `trim`: sığmazsa üç noktayla kesilebilir (ad, durum gibi dışarıdan gelen metin).
    Text { s: String, face: Face, ink: Ink, side: Side, trim: bool },
    /// Çok satırlı açıklama.
    Wrap(String),
    Switch { on: bool, dead: bool },
    Button { s: String, tone: Tone, icon: &'static str },
    Badge(Glyph),
    Dot(Option<bool>),
    Letter(String),
    Bar(f32),
    /// Klavye tuşu; `lit`: kısayolu var.
    Key { s: String, lit: bool },
    Segment { s: String, on: bool },
    Nav { icon: &'static str, s: &'static str, on: bool, dot: bool },
    Field { s: String, hint: &'static str },
    Tile { title: String, sub: String, online: Option<bool>, letter: String },
    AddTile(&'static str),
    Scene { icon: &'static str, title: &'static str, sub: &'static str, on: bool },
    /// Kodun üç hanelik parçası.
    Digits(String),
    /// Tıklanabilir satır zemini (yalnız üstüne gelince görünür).
    Hover,
    Close,
    Wordmark,
}

#[derive(Clone, PartialEq, Debug)]
pub struct El {
    pub b: [f32; 4],
    pub kind: Kind,
    pub ctl: Option<Ctl>,
    /// Aynı işi yapan kaçıncı parça (menüdeki ve sayfadaki "Paylaşım" ayrı ayrı seçilir).
    pub nth: u8,
    /// Gövdede (kayar) ya da sabit (menü, başlık).
    pub body: bool,
}

/// Bir denetimin kimliği: işi ve aynı işi yapanlar arasındaki sırası.
pub type Spot = (Ctl, u8);

impl El {
    /// Seçilebilen, çalıştırılabilen denetim.
    pub fn spot(&self) -> Option<Spot> {
        self.ctl.filter(|c| *c != Ctl::Nothing).map(|c| (c, self.nth))
    }
}

#[derive(Default)]
struct Builder {
    els: Vec<El>,
    fixed: bool,
}

impl Builder {
    fn add(&mut self, b: [f32; 4], kind: Kind, ctl: Option<Ctl>) {
        let nth = ctl.map_or(0, |c| self.els.iter().filter(|e| e.ctl == Some(c)).count() as u8);
        self.els.push(El { b, kind, ctl, nth, body: !self.fixed });
    }

    fn card(&mut self, b: [f32; 4]) {
        self.add(b, Kind::Card, None);
    }

    fn line(&mut self, x0: f32, x1: f32, y: f32) {
        self.add([x0, y - 0.5, x1, y + 0.5], Kind::Line, None);
    }

    fn text(&mut self, b: [f32; 4], s: &str, face: Face, ink: Ink) {
        self.put(b, s, face, ink, Side::Left, false);
    }

    /// Dışarıdan gelen, uzunluğu bilinmeyen metin.
    fn name(&mut self, b: [f32; 4], s: &str, face: Face, ink: Ink) {
        self.put(b, s, face, ink, Side::Left, true);
    }

    fn put(&mut self, b: [f32; 4], s: &str, face: Face, ink: Ink, side: Side, trim: bool) {
        self.add(b, Kind::Text { s: s.into(), face, ink, side, trim }, None);
    }

    fn switch(&mut self, right: f32, cy: f32, on: bool, dead: bool, ctl: Ctl) {
        self.add([right - 44.0, cy - 13.0, right, cy + 13.0], Kind::Switch { on, dead }, Some(if dead { Ctl::Nothing } else { ctl }));
    }

    fn button(&mut self, b: [f32; 4], s: &str, tone: Tone, ctl: Ctl) {
        self.add(b, Kind::Button { s: s.into(), tone, icon: "" }, Some(ctl));
    }

    /// Kart başlığı: simge, ad, durum satırı.
    fn header(&mut self, x: f32, y: f32, right: f32, glyph: Glyph, title: &str, status: &str, ink: Ink) {
        self.add([x + 16.0, y + 15.0, x + 50.0, y + 49.0], Kind::Badge(glyph), None);
        self.text([x + 62.0, y + 12.0, right, y + 33.0], title, Face::Name, Ink::Text);
        self.name([x + 62.0, y + 33.0, right, y + 52.0], status, Face::Small, ink);
    }

    /// İki satırlı ayar (ad, açıklama); sağda denetime yer bırakılır.
    fn setting(&mut self, x: f32, y: f32, right: f32, title: &str, detail: &str, dim: bool) {
        self.text([x, y + 3.0, right, y + 24.0], title, Face::Body, if dim { Ink::Dim } else { Ink::Text });
        self.text([x, y + 23.0, right, y + 41.0], detail, Face::Small, Ink::Dim);
    }

    fn feature(&mut self, x: f32, x1: f32, y: f32, f: Feature) {
        let why = blocked(f);
        let dead = why.is_some();
        self.setting(x + 16.0, y, x1 - 68.0, f.title(), why.unwrap_or(f.detail()), dead);
        self.switch(x1 - 16.0, y + ROW / 2.0, f.on() && !dead, dead, Ctl::Feature(f));
    }
}

/// Başka bir özellik kapalıyken işe yaramayan anahtar soluktur; nedeni açıklamasında yazar.
fn blocked(f: Feature) -> Option<&'static str> {
    match f {
        Feature::MuteMac if !Feature::Audio.on() => Some(t("Önce Mac sesini açın", "Turn on the Mac's sound first")),
        Feature::ClipFiles if !Feature::Clipboard.on() => Some(t("Önce pano paylaşımını açın", "Turn on the shared clipboard first")),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Sayfalar

/// Pencerenin bütün parçaları ve gövdenin boyu (başlık dahil; `H`yi aşarsa kayar).
pub fn build(i: &Info) -> (Vec<El>, f32) {
    let mut b = Builder { fixed: true, ..Default::default() };
    rail(&mut b, i);
    b.fixed = false;
    let bottom = if i.query.trim().is_empty() {
        match i.page() {
            Page::Home => home(&mut b, i),
            Page::Mac => mac_page(&mut b, i),
            Page::Computers => computers(&mut b, i),
            Page::Share => share(&mut b, i),
            Page::Features => features(&mut b),
            Page::Keys => keys(&mut b, i),
            Page::General => general(&mut b, i),
        }
    } else {
        results(&mut b, i)
    };
    (b.els, bottom + PAD)
}

fn rail(b: &mut Builder, i: &Info) {
    b.add([22.0, 24.0, 130.0, 46.0], Kind::Wordmark, None);
    b.add([14.0, 66.0, RAIL - 14.0, 98.0], Kind::Field { s: i.query.clone(), hint: t("Ayarlarda ara", "Search settings") }, Some(Ctl::Search));
    let searching = !i.query.trim().is_empty();
    for (n, p) in Page::ALL.into_iter().enumerate() {
        let y = 112.0 + n as f32 * 40.0;
        let dot = match p {
            Page::Mac => i.mac_connected,
            Page::Share => i.share.active.is_some(),
            _ => false,
        };
        b.add([14.0, y, RAIL - 14.0, y + 36.0], Kind::Nav { icon: p.icon(), s: p.title(), on: !searching && i.page() == p, dot }, Some(Ctl::Go(p)));
    }
    if let Some(update::Status::Ready(v)) = &i.update {
        let bottom = i.view();
        b.button([14.0, bottom - 84.0, RAIL - 14.0, bottom - 50.0], &tf("Sürüm {} hazır: yükle", "Install version {}", &[v]), Tone::Primary, Ctl::Update);
    }
    b.text([22.0, i.view() - 38.0, RAIL - 14.0, i.view() - 18.0], &version(i), Face::Small, Ink::Dim);
    let title = if searching { t("Arama sonuçları", "Search results") } else { i.page().title() };
    b.text([X0 + 2.0, 18.0, X1 - 60.0, 48.0], title, Face::Head, Ink::Text);
    b.add([W - 46.0, 18.0, W - 18.0, 46.0], Kind::Close, Some(Ctl::Close));
}

fn version(i: &Info) -> String {
    match i.build {
        0 => t("Geliştirme sürümü", "Development build").to_string(),
        n => format!("{} {n}", t("Sürüm", "Version")),
    }
}

/// Kısa durum: paylaşım.
fn share_status(i: &Info) -> (String, Ink) {
    if let Some(p) = &i.share.problem {
        return (p.clone(), Ink::Danger);
    }
    match &i.share.active {
        Some(name) => (tf("{} bağlı", "{} is connected", &[name]), Ink::Good),
        None if i.share.on => (t("Paylaşım açık", "Sharing is on").into(), Ink::Dim),
        None => (t("Paylaşılmıyor", "Not shared").into(), Ink::Dim),
    }
}

fn mac_button(i: &Info) -> (&'static str, Tone) {
    if i.mac_connected {
        (t("Bağlantıyı kes", "Disconnect"), Tone::Risky)
    } else {
        (t("Mac ekranını aç", "Open Mac screen"), if i.mac_on { Tone::Primary } else { Tone::Plain })
    }
}

fn home(b: &mut Builder, i: &Info) -> f32 {
    // Alttakiler sabit; kalan yer aynanın.
    let count = i.rows.len() + i.pc_rows.len();
    let tiles = (count + 1).min(6);
    let tile_rows = tiles.div_ceil(3) as f32;
    let below = 30.0 + tile_rows * 66.0 + 6.0 + 30.0 + 64.0;
    let top = HEAD;
    let stage = (i.view() - PAD - top - below - 12.0).clamp(230.0, 330.0);
    let mid = (X0 + X1) / 2.0;
    b.add([X0, top, X1, top + stage], Kind::Stage { lit: i.mac_connected, shared: i.share.active.is_some() }, None);
    let base = top + stage - 104.0;
    let (status, ink) = share_status(i);
    let half = |left: bool| if left { (X0 + 16.0, mid - 20.0) } else { (mid + 20.0, X1 - 16.0) };
    for (left, name, status, ink) in [(true, i.pc_name.as_str(), status.as_str(), ink), (false, "Mac", i.mac_status.as_str(), if i.mac_connected { Ink::Good } else { Ink::Dim })] {
        let (x0, x1) = half(left);
        b.put([x0, base, x1, base + 24.0], name, Face::Title, Ink::Text, Side::Center, true);
        b.put([x0, base + 23.0, x1, base + 42.0], status, Face::Small, ink, Side::Center, true);
    }
    let button = |left: bool| {
        let (x0, x1) = half(left);
        let c = (x0 + x1) / 2.0;
        [c - 92.0, base + 52.0, c + 92.0, base + 86.0]
    };
    let (label, tone) = mac_button(i);
    b.button(button(true), t("Bu bilgisayarı paylaş", "Share this computer"), Tone::Plain, Ctl::Go(Page::Share));
    b.button(button(false), label, tone, Ctl::MacButton);

    let mut y = top + stage + 14.0;
    b.text([X0 + 2.0, y, X1, y + 22.0], Page::Computers.title(), Face::Name, Ink::Text);
    y += 28.0;
    let w = (X1 - X0 - 2.0 * 10.0) / 3.0;
    let cell = |n: usize| {
        let (x, y) = (X0 + (n % 3) as f32 * (w + 10.0), y + (n / 3) as f32 * 66.0);
        [x, y, x + w, y + 58.0]
    };
    let all = i.rows.iter().enumerate().map(|(n, r)| (L::Rdp, n, r)).chain(i.pc_rows.iter().enumerate().map(|(n, r)| (L::Pc, n, r)));
    for (n, (which, index, r)) in all.take(tiles - 1).enumerate() {
        b.add(cell(n), Kind::Tile { title: r.label.clone(), sub: r.sub.clone(), online: r.online, letter: r.badge.clone() }, Some(Ctl::Row(which, index)));
    }
    let label = if count >= tiles { t("Tüm bilgisayarlar", "All computers") } else { t("Bilgisayar ekle", "Add a computer") };
    b.add(cell(tiles - 1), Kind::AddTile(label), Some(Ctl::Go(Page::Computers)));
    y += tile_rows * 66.0 + 6.0;

    b.text([X0 + 2.0, y, X0 + 200.0, y + 22.0], t("Sahneler", "Scenes"), Face::Name, Ink::Text);
    b.put([X0 + 200.0, y, X1 - 2.0, y + 22.0], t("Yeniden tıklayınca önceki ayarlara döner", "Click again to go back to your settings"), Face::Small, Ink::Dim, Side::Right, false);
    y += 28.0;
    let active = scenes::active();
    let w = (X1 - X0 - 3.0 * 10.0) / 4.0;
    for (n, s) in scenes::ALL.into_iter().enumerate() {
        let x = X0 + n as f32 * (w + 10.0);
        b.add([x, y, x + w, y + 64.0], scene(s, active), Some(Ctl::Scene(s)));
    }
    y + 64.0
}

fn scene(s: Scene, active: Option<Scene>) -> Kind {
    Kind::Scene { icon: s.icon(), title: s.title(), sub: s.detail(), on: active == Some(s) }
}

const TOOLS: [Action; 16] = [
    Action::Full,
    Action::Mini,
    Action::Shot,
    Action::Record,
    Action::Replay,
    Action::Ocr,
    Action::Launcher,
    Action::History,
    Action::Game,
    Action::Window,
    Action::Wake,
    Action::Sleep,
    Action::SleepAfter,
    Action::Lock,
    Action::Restart,
    Action::ShutDown,
];

fn tone(a: Action, i: &Info) -> Tone {
    match a {
        Action::Game if auto::game() => Tone::Primary,
        Action::SleepAfter if auto::sleep_after_on() => Tone::Primary,
        Action::Record if i.recording => Tone::Stop,
        _ if a.needs_mac() && !i.mac_connected => Tone::Faint,
        Action::ShutDown | Action::Restart => Tone::Risky,
        _ => Tone::Plain,
    }
}

fn mac_page(b: &mut Builder, i: &Info) -> f32 {
    // Bağlantı.
    let y = HEAD;
    b.card([X0, y, X1, y + 116.0]);
    b.header(X0, y, X1 - 80.0, Glyph::Mac, "Mac", &i.mac_status, if i.mac_connected { Ink::Good } else { Ink::Dim });
    b.switch(X1 - 16.0, y + 32.0, i.mac_on, false, Ctl::MacSwitch);
    let (label, tone_) = mac_button(i);
    b.button([X0 + 16.0, y + 66.0, X0 + 216.0, y + 100.0], label, tone_, Ctl::MacButton);
    if !i.mac_connected {
        b.text([X0 + 232.0, y + 66.0, X1 - 16.0, y + 100.0], t("Kod, Mac'teki Ayna menüsünde; Mac ekranında yazılır.", "Get the code from the Ayna menu on the Mac."), Face::Small, Ink::Dim);
    }

    // Görüntü ve tuş.
    let top = y + 116.0 + GAP;
    let (l1, r0) = (X0 + COL, X1 - COL);
    let picture = 4.0 * ROW + 8.0;
    b.card([X0, top, l1, top + picture]);
    let rows = [
        (Ctl::Screens, t("Ekranlar", "Screens"), macscreens::mode_label(macscreens::mode()).to_string()),
        (Ctl::Quality, t("Görüntü kalitesi", "Picture quality"), mac::quality_label(mac::quality()).to_string()),
        (Ctl::SleepTime, t("Mac'i her gece uyut", "Sleep the Mac nightly"), auto::sleep_label()),
        (Ctl::Key, t("Mac'e geçiş tuşu", "Key for the Mac"), control::key_name(control::key())),
    ];
    for (n, (ctl, label, value)) in rows.into_iter().enumerate() {
        let y = top + 4.0 + n as f32 * ROW;
        if n > 0 {
            b.line(X0 + 16.0, l1 - 16.0, y);
        }
        b.text([X0 + 16.0, y, l1 - 164.0, y + ROW], label, Face::Body, Ink::Text);
        let waiting = ctl == Ctl::Key && i.waiting;
        let value = if waiting { t("Bir tuşa basın…", "Press a key…").to_string() } else { value };
        b.button([l1 - 162.0, y + 7.0, l1 - 12.0, y + ROW - 7.0], &value, if waiting { Tone::Primary } else { Tone::Plain }, ctl);
    }

    // Araçlar.
    let lines = (TOOLS.len() / 2) as f32;
    let tools = lines * 42.0 + 16.0;
    b.card([r0, top, X1, top + tools]);
    let half = (COL - 24.0 - 8.0) / 2.0;
    for (n, a) in TOOLS.into_iter().enumerate() {
        let (x, y) = (r0 + 12.0 + (n % 2) as f32 * (half + 8.0), top + 12.0 + (n / 2) as f32 * 42.0);
        b.button([x, y, x + half, y + 34.0], a.title(), tone(a, i), Ctl::Do(a));
    }

    // Mac'in durumu.
    let s0 = top + picture + GAP;
    let s1 = top + tools;
    b.card([X0, s0, l1, s1]);
    match &i.stats {
        Some(st) => {
            for (n, (name, value, part)) in bars(st).into_iter().enumerate() {
                let y = s0 + 12.0 + n as f32 * 30.0;
                b.text([X0 + 16.0, y, X0 + 200.0, y + 18.0], name, Face::Small, Ink::Text);
                b.put([X0 + 200.0, y, l1 - 16.0, y + 18.0], &value, Face::Small, Ink::Dim, Side::Right, false);
                b.add([X0 + 16.0, y + 20.0, l1 - 16.0, y + 24.0], Kind::Bar(part), None);
            }
            let line = format!("{} · {}", uptime(st.uptime_hours), thermal(st.thermal));
            b.name([X0 + 16.0, s1 - 32.0, l1 - 16.0, s1 - 12.0], &line, Face::Small, Ink::Dim);
        }
        None => {
            let note = if !i.mac_on { t("Kapalı", "Off") } else if i.mac_connected { t("Mac'in durumu bekleniyor…", "Waiting for the Mac's status…") } else { t("Mac bağlı değil", "The Mac is not connected") };
            b.put([X0 + 16.0, s0, l1 - 16.0, s1], note, Face::Body, Ink::Dim, Side::Center, false);
        }
    }
    s1
}

/// Durum kartının çubukları: ad, değer, doluluk.
fn bars(st: &Status) -> [(&'static str, String, f32); 3] {
    let used = st.total_gb.saturating_sub(st.free_gb);
    [
        (t("İşlemci", "CPU"), tf("%{}", "{}%", &[&st.cpu]), st.cpu as f32 / 100.0),
        (t("Bellek", "Memory"), tf("%{}", "{}%", &[&st.memory]), st.memory as f32 / 100.0),
        (t("Disk", "Disk"), tf("{} GB boş", "{} GB free", &[&st.free_gb]), used as f32 / st.total_gb.max(1) as f32),
    ]
}

fn uptime(hours: u16) -> String {
    if hours >= 48 {
        tf("{} gündür açık", "up {} days", &[&(hours / 24)])
    } else {
        tf("{} saattir açık", "up {} hours", &[&hours])
    }
}

fn thermal(v: u8) -> &'static str {
    match v {
        0 => t("ısı normal", "temperature normal"),
        1 => t("ılık", "warm"),
        2 => t("sıcak", "hot"),
        _ => t("çok sıcak", "very hot"),
    }
}

fn computers(b: &mut Builder, i: &Info) -> f32 {
    let y = list(b, i, L::Rdp, HEAD);
    list(b, i, L::Pc, y + GAP)
}

fn list(b: &mut Builder, i: &Info, which: L, y: f32) -> f32 {
    let rows = i.list(which);
    let (glyph, title, status, empty, on) = match which {
        L::Rdp => (Glyph::Rdp, t("Uzak Masaüstü", "Remote Desktop"), rdp::summary(), t("Henüz hesap yok.", "No accounts yet."), i.rdp_on),
        L::Pc => (Glyph::Pc, t("Windows bilgisayarlar", "Windows computers"), pcview::summary(), t("Henüz bilgisayar yok.", "No computers yet."), i.pc_on),
    };
    let body = if rows.is_empty() { 40.0 } else { rows.len() as f32 * ACCOUNT };
    let h = 64.0 + body + 58.0;
    b.card([X0, y, X1, y + h]);
    b.header(X0, y, X1 - 80.0, glyph, title, &status, Ink::Dim);
    b.switch(X1 - 16.0, y + 32.0, on, false, Ctl::Switch(which));
    b.line(X0 + 16.0, X1 - 16.0, y + 63.0);
    if rows.is_empty() {
        b.text([X0 + 16.0, y + 68.0, X1 - 16.0, y + 100.0], empty, Face::Small, Ink::Dim);
    }
    for (n, r) in rows.iter().enumerate() {
        account(b, r, which, n, on, y + 64.0 + n as f32 * ACCOUNT);
    }
    let foot = y + h - 48.0;
    match which {
        L::Rdp => {
            b.button([X0 + 16.0, foot, X0 + 206.0, foot + 34.0], t("+ Hesap ekle", "+ Add account"), Tone::Primary, Ctl::Add(which));
            b.button([X0 + 216.0, foot, X0 + 406.0, foot + 34.0], t("Ağı tara", "Scan network"), Tone::Plain, Ctl::RdpScan);
        }
        L::Pc => b.button([X0 + 16.0, foot, X0 + 206.0, foot + 34.0], t("+ Bilgisayar ekle", "+ Add a computer"), Tone::Primary, Ctl::Add(which)),
    }
    y + h
}

fn account(b: &mut Builder, r: &Row, which: L, n: usize, on: bool, y: f32) {
    let (x0, x1, cy) = (X0 + 8.0, X1 - 8.0, y + ACCOUNT / 2.0);
    b.add([x0, y + 2.0, x1, y + ACCOUNT - 2.0], Kind::Hover, Some(Ctl::Row(which, n)));
    b.add([x0 + 10.0, cy - 6.0, x0 + 22.0, cy + 6.0], Kind::Dot(r.online), None);
    if !r.badge.is_empty() {
        b.add([x0 + 30.0, cy - 10.0, x0 + 50.0, cy + 10.0], Kind::Letter(r.badge.clone()), None);
    }
    let sub = if r.open { format!("{} · {}", r.sub, t("açık", "open")) } else { r.sub.clone() };
    b.name([x0 + 62.0, cy - 20.0, x1 - 120.0, cy + 1.0], &r.label, Face::Name, Ink::Text);
    b.name([x0 + 62.0, cy, x1 - 120.0, cy + 19.0], &sub, Face::Small, Ink::Dim);
    // Ana anahtar kapalıyken satır anahtarı soluk ve tıklanmaz.
    b.switch(x1 - 52.0, cy, r.shown && on, !on, Ctl::RowSwitch(which, n));
    b.add([x1 - 42.0, cy - 16.0, x1 - 10.0, cy + 16.0], Kind::Button { s: String::new(), tone: Tone::Plain, icon: "\u{E712}" }, Some(Ctl::RowMore(which, n)));
}

fn share(b: &mut Builder, i: &Info) -> f32 {
    let s = &i.share;
    let mut y = HEAD;
    let status = match &s.problem {
        Some(_) => (t("Çalışmıyor", "Not working"), Ink::Danger),
        None if s.on => (t("Açık · onayladığınız cihazlar bağlanabilir", "On · devices you approve can connect"), Ink::Dim),
        None => (t("Kapalı", "Off"), Ink::Dim),
    };
    // Kimse bağlanamıyorken kod gösterilmez: yerine nedeni yazar.
    let ready = s.on && s.problem.is_none() && s.code.len() == 9;
    let h = if ready { 178.0 } else { 150.0 };
    b.card([X0, y, X1, y + h]);
    b.header(X0, y, X1 - 80.0, Glyph::Share, t("Bu bilgisayarı paylaş", "Share this computer"), status.0, status.1);
    b.switch(X1 - 16.0, y + 32.0, s.on, false, Ctl::ShareSwitch);
    b.line(X0 + 16.0, X1 - 16.0, y + 63.0);
    if !ready {
        let off = t(
            "Açtığınızda burada 9 haneli bir kod görünür. Aynı ağdaki başka bir bilgisayar bu kodla bağlanmak ister; siz onaylamadan kimse bağlanamaz.",
            "When it's on, a 9-digit code appears here. Another computer on the same network uses it to ask to connect; nobody gets in until you approve.",
        );
        let note = match (&s.problem, s.on) {
            (Some(p), _) => p.as_str(),
            (None, true) => "",
            (None, false) => off,
        };
        b.add([X0 + 16.0, y + 74.0, X1 - 16.0, y + h - 10.0], Kind::Wrap(note.into()), None);
    }
    if !s.on {
        return y + h;
    }
    if ready {
    // Kod üçer haneli kutularda.
    for (n, part) in s.code.as_bytes().chunks(3).enumerate().take(3) {
        let x = X0 + 16.0 + n as f32 * 116.0;
        b.add([x, y + 76.0, x + 106.0, y + 132.0], Kind::Digits(String::from_utf8_lossy(part).into()), None);
    }
    b.button([X0 + 376.0, y + 87.0, X0 + 496.0, y + 121.0], t("Kopyala", "Copy"), Tone::Primary, Ctl::ShareCopy);
    b.text([X0 + 16.0, y + 142.0, X1 - 16.0, y + 162.0], t("Bağlanacak bilgisayarda Ayna'yı açıp bu kodu yazın.", "Open Ayna on the other computer and type this code."), Face::Small, Ink::Dim);
    }
    y += h + GAP;

    if let Some(name) = &s.active {
        b.card([X0, y, X1, y + 58.0]);
        b.add([X0 + 18.0, y + 23.0, X0 + 30.0, y + 35.0], Kind::Dot(Some(true)), None);
        b.name([X0 + 42.0, y, X1 - 180.0, y + 58.0], &tf("{} bağlı", "{} is connected", &[name]), Face::Name, Ink::Text);
        b.button([X1 - 166.0, y + 12.0, X1 - 16.0, y + 46.0], t("Bağlantıyı kes", "Disconnect"), Tone::Stop, Ctl::ShareKick);
        y += 58.0 + GAP;
    }

    b.card([X0, y, X1, y + 2.0 * ROW + 8.0]);
    for (n, (text, on, ctl)) in [
        (t("Pano ve dosya paylaşımına izin ver", "Allow clipboard and file sharing"), s.files, Ctl::ShareFiles),
        (t("Bağlanılınca kapalı monitörleri devre dışı bırak", "Disable monitors that are off while connected"), s.displays, Ctl::ShareDisplays),
    ]
    .into_iter()
    .enumerate()
    {
        let y = y + 4.0 + n as f32 * ROW;
        if n > 0 {
            b.line(X0 + 16.0, X1 - 16.0, y);
        }
        b.text([X0 + 16.0, y, X1 - 80.0, y + ROW], text, Face::Body, Ink::Text);
        b.switch(X1 - 16.0, y + ROW / 2.0, on, false, ctl);
    }
    y += 2.0 * ROW + 8.0 + GAP;

    let h = 40.0 + s.trusted.len().max(1) as f32 * ACCOUNT;
    b.card([X0, y, X1, y + h]);
    b.text([X0 + 16.0, y + 10.0, X1 - 16.0, y + 32.0], t("Güvenilen cihazlar", "Trusted devices"), Face::Name, Ink::Text);
    if s.trusted.is_empty() {
        b.text([X0 + 16.0, y + 36.0, X1 - 16.0, y + 72.0], t("Henüz güvenilen cihaz yok.", "No trusted devices yet."), Face::Small, Ink::Dim);
    }
    for (n, d) in s.trusted.iter().enumerate() {
        let y = y + 36.0 + n as f32 * ACCOUNT;
        let cy = y + ACCOUNT / 2.0;
        if n > 0 {
            b.line(X0 + 16.0, X1 - 16.0, y);
        }
        b.name([X0 + 16.0, cy - 20.0, X1 - 170.0, cy + 1.0], &d.name, Face::Body, Ink::Text);
        let policy = if d.auto { t("Sorusuz", "Without asking") } else { t("Her seferinde sor", "Ask every time") };
        b.name([X0 + 16.0, cy, X1 - 170.0, cy + 19.0], &format!("{policy} · {}", d.ip), Face::Small, Ink::Dim);
        b.switch(X1 - 110.0, cy, d.auto, false, Ctl::AutoSwitch(n));
        b.button([X1 - 98.0, cy - 15.0, X1 - 16.0, cy + 15.0], t("Unut", "Forget"), Tone::Plain, Ctl::Forget(n));
    }
    y + h
}

/// Özellik grupları; iki sütun.
fn groups() -> [Vec<(&'static str, &'static [Feature])>; 2] {
    use Feature::*;
    [
        vec![
            (t("Ses", "Sound"), &[Audio, MuteMac, Mic]),
            (t("Pano ve dosya", "Clipboard and files"), &[Clipboard, ClipFiles, History, FileSearch]),
            (t("Fare ve klavye", "Mouse and keyboard"), &[KeySwitch, HoldBack, Hotkeys]),
        ],
        vec![
            (t("Görüntü", "Picture"), &[Fps120, Overlay, Replay, Notify]),
            (t("Bağlantı ve uyku", "Connection and sleep"), &[AutoConnect, AutoWake, Awake, SyncLock, SyncSleep, OffSleep]),
        ],
    ]
}

fn features(b: &mut Builder) -> f32 {
    let mut bottom = HEAD;
    for (n, column) in groups().into_iter().enumerate() {
        let x = X0 + n as f32 * (COL + GAP);
        let mut y = HEAD;
        for (title, list) in column {
            b.text([x + 4.0, y - 2.0, x + COL, y + 18.0], title, Face::Small, Ink::Accent);
            y += 22.0;
            let h = list.len() as f32 * ROW + 4.0;
            b.card([x, y, x + COL, y + h]);
            for (k, f) in list.iter().enumerate() {
                let fy = y + 2.0 + k as f32 * ROW;
                if k > 0 {
                    b.line(x + 16.0, x + COL - 16.0, fy);
                }
                b.feature(x, x + COL, fy, *f);
            }
            y += h + 10.0;
        }
        bottom = bottom.max(y - 10.0);
    }
    bottom
}

const KEYBOARD: [&str; 3] = ["QWERTYUIOP", "ASDFGHJKL", "ZXCVBNM"];

fn keys(b: &mut Builder, i: &Info) -> f32 {
    let on = Feature::Hotkeys.on();
    let y = HEAD;
    // Klavye: kısayolu olan tuşlar aydınlık; tıklayınca eylem çalışır.
    b.card([X0, y, X1, y + 232.0]);
    let (size, step) = (44.0, 50.0);
    let left = (X0 + X1) / 2.0 - 5.0 * step + 3.0;
    for (r, line) in KEYBOARD.iter().enumerate() {
        for (n, ch) in line.chars().enumerate() {
            let x = left + n as f32 * step + r as f32 * 20.0;
            let ky = y + 18.0 + r as f32 * step;
            let action = actions::HOTKEYS.iter().find(|h| h.1 == ch as u32).map(|h| h.0);
            b.add([x, ky, x + size, ky + size], Kind::Key { s: ch.to_string(), lit: on && action.is_some() }, action.filter(|_| on).map(Ctl::Do));
        }
    }
    let ky = y + 18.0 + 3.0 * step;
    for (x, w, s) in [(left, 66.0, "Ctrl"), (left + 72.0, 66.0, "Alt")] {
        b.add([x, ky, x + w, ky + size], Kind::Key { s: s.into(), lit: on }, None);
    }
    b.text([left + 154.0, ky, X1 - 16.0, ky + size], t("Bu ikisi basılıyken, aydınlık tuşlardan biri", "Hold these two, then press a lit key"), Face::Small, Ink::Dim);

    let y = y + 232.0 + GAP;
    let lines = actions::HOTKEYS.len().div_ceil(2) as f32;
    let h = lines * 34.0 + 16.0;
    b.card([X0, y, X1, y + h]);
    for (n, (a, _)) in actions::HOTKEYS.iter().enumerate() {
        let (x, ry) = (X0 + (n % 2) as f32 * (COL + GAP), y + 8.0 + (n / 2) as f32 * 34.0);
        b.text([x + 16.0, ry, x + COL - 110.0, ry + 34.0], a.title(), Face::Body, if on { Ink::Text } else { Ink::Dim });
        b.put([x + COL - 110.0, ry, x + COL - 16.0, ry + 34.0], a.shortcut(), Face::Small, Ink::Dim, Side::Right, false);
    }
    let y = y + h + GAP;
    b.card([X0, y, X1, y + 2.0 * ROW + 8.0]);
    b.feature(X0, X1, y + 4.0, Feature::Hotkeys);
    b.line(X0 + 16.0, X1 - 16.0, y + 4.0 + ROW);
    let ky = y + 4.0 + ROW;
    b.text([X0 + 16.0, ky, X1 - 180.0, ky + ROW], t("Mac'e geçiş tuşu", "Key for the Mac"), Face::Body, Ink::Text);
    let label = if i.waiting { t("Bir tuşa basın…", "Press a key…").to_string() } else { control::key_name(control::key()) };
    b.button([X1 - 166.0, ky + 6.0, X1 - 16.0, ky + ROW - 6.0], &label, if i.waiting { Tone::Primary } else { Tone::Plain }, Ctl::Key);
    y + 2.0 * ROW + 8.0
}

fn update_line(i: &Info) -> (String, &'static str) {
    use update::Status::*;
    match i.update.as_ref().unwrap_or(&Idle) {
        Idle => (version(i), t("Denetle", "Check")),
        Checking => (t("Denetleniyor…", "Checking…").into(), t("Denetle", "Check")),
        UpToDate => (format!("{} ({} {})", t("Güncel", "Up to date"), t("sürüm", "version"), i.build), t("Denetle", "Check")),
        Ready(v) => (format!("{} {v} {}", t("Sürüm", "Version"), t("hazır", "is ready")), t("Yükle", "Install")),
        Failed => (t("Denetlenemedi", "Check failed").into(), t("Yeniden dene", "Retry")),
    }
}

const GENERAL_ROW: f32 = 58.0;

fn general(b: &mut Builder, i: &Info) -> f32 {
    let y = HEAD;
    b.card([X0, y, X1, y + 5.0 * GENERAL_ROW + 8.0]);
    let row = |n: usize| y + 4.0 + n as f32 * GENERAL_ROW;
    let (line, check) = update_line(i);
    let rows = [
        (t("Görünüm", "Appearance"), t("Ayarlar, başlatıcı ve listeler", "Settings, launcher and lists").to_string()),
        (t("Dil", "Language"), t("Menüler ve bütün pencereler", "Menus and all windows").to_string()),
        (t("Windows ile başlat", "Start with Windows"), t("Simgeler açılışta hazır olur", "The icons are ready at sign-in").to_string()),
        (t("Güncelleme", "Updates"), line),
        (t("Sorun günlüğü", "Problem log"), t("Bir sorun bildirirken bu dosyayı ekleyin", "Attach this file when you report a problem").to_string()),
    ];
    for (n, (title, detail)) in rows.iter().enumerate() {
        let y = row(n);
        if n > 0 {
            b.line(X0 + 16.0, X1 - 16.0, y);
        }
        b.text([X0 + 16.0, y + 9.0, X1 - 330.0, y + 30.0], title, Face::Body, Ink::Text);
        b.text([X0 + 16.0, y + 29.0, X1 - 330.0, y + 48.0], detail, Face::Small, Ink::Dim);
    }
    let right = |n: usize, w: f32| [X1 - 16.0 - w, row(n) + 12.0, X1 - 16.0, row(n) + GENERAL_ROW - 12.0];
    let theme = util::theme();
    for (n, s) in [t("Windows gibi", "Like Windows"), t("Koyu", "Dark"), t("Açık", "Light")].into_iter().enumerate() {
        let x = X1 - 16.0 - (3 - n) as f32 * 102.0;
        b.add([x, row(0) + 12.0, x + 100.0, row(0) + GENERAL_ROW - 12.0], Kind::Segment { s: s.into(), on: theme == n as u32 }, Some(Ctl::Theme(n as u32)));
    }
    b.button(right(1, 150.0), i18n::lang().name(), Tone::Plain, Ctl::Language);
    b.switch(X1 - 16.0, row(2) + GENERAL_ROW / 2.0, i.autostart, false, Ctl::Autostart);
    if i.build > 0 {
        let ready = matches!(i.update, Some(update::Status::Ready(_)));
        b.button(right(3, 150.0), check, if ready { Tone::Primary } else { Tone::Plain }, Ctl::Update);
    }
    b.button(right(4, 150.0), t("Klasörde göster", "Show in folder"), Tone::Plain, Ctl::Log);
    y + 5.0 * GENERAL_ROW + 8.0
}

// ---------------------------------------------------------------------------------------------
// Arama

/// Aranan bütün sözcükler metinde geçiyor mu (harf büyüklüğü ve Türkçe işaretler önemsiz).
fn matches(query: &str, text: &str) -> bool {
    let text = launcher::fold(text);
    launcher::fold(query).split_whitespace().all(|w| text.contains(w))
}

fn results(b: &mut Builder, i: &Info) -> f32 {
    let q = i.query.trim();
    let mut y = HEAD;
    let row = |b: &mut Builder, y: &mut f32| {
        let top = *y;
        b.card([X0, top, X1, top + ROW + 2.0]);
        *y += ROW + 8.0;
        top + 1.0
    };
    for s in scenes::ALL.into_iter().filter(|s| matches(q, &format!("{} {} {}", t("Sahneler", "Scenes"), s.title(), s.detail()))) {
        let top = row(b, &mut y);
        b.setting(X0 + 16.0, top, X1 - 180.0, &format!("{} · {}", t("Sahneler", "Scenes"), s.title()), s.detail(), false);
        let on = scenes::active() == Some(s);
        b.button([X1 - 166.0, top + 6.0, X1 - 12.0, top + ROW - 6.0], if on { t("Geri al", "Undo") } else { t("Uygula", "Apply") }, if on { Tone::Plain } else { Tone::Primary }, Ctl::Scene(s));
    }
    for f in crate::features::ALL.into_iter().filter(|f| matches(q, &format!("{} {}", f.title(), f.detail()))) {
        let top = row(b, &mut y);
        b.feature(X0, X1, top, f);
    }
    for which in [L::Rdp, L::Pc] {
        for (n, r) in i.list(which).iter().enumerate().filter(|(_, r)| matches(q, &format!("{} {}", r.label, r.sub))) {
            let top = row(b, &mut y);
            b.name([X0 + 16.0, top + 3.0, X1 - 180.0, top + 24.0], &r.label, Face::Body, Ink::Text);
            b.name([X0 + 16.0, top + 23.0, X1 - 180.0, top + 41.0], &r.sub, Face::Small, Ink::Dim);
            b.button([X1 - 166.0, top + 6.0, X1 - 12.0, top + ROW - 6.0], t("Bağlan", "Connect"), Tone::Primary, Ctl::Row(which, n));
        }
    }
    for a in TOOLS.into_iter().filter(|a| matches(q, &format!("{} {}", a.title(), a.shortcut()))) {
        let top = row(b, &mut y);
        b.text([X0 + 16.0, top, X1 - 290.0, top + ROW], a.title(), Face::Body, Ink::Text);
        b.put([X1 - 290.0, top, X1 - 180.0, top + ROW], a.shortcut(), Face::Small, Ink::Dim, Side::Right, false);
        let tone = match tone(a, i) {
            Tone::Faint => Tone::Faint,
            _ => Tone::Plain,
        };
        b.button([X1 - 166.0, top + 6.0, X1 - 12.0, top + ROW - 6.0], t("Çalıştır", "Run"), tone, Ctl::Do(a));
    }
    // Anahtar sözcükler: sayfada yazan öbür metinler de bulunur.
    let words = |list: &[&str]| list.join(" ");
    let places: Vec<(&str, String, Page)> = vec![
        (t("Mac ekranını aç", "Open Mac screen"), words(&[t("Bağlan", "Connect"), t("İşlemci", "CPU"), t("Bellek", "Memory"), t("Disk", "Disk")]), Page::Mac),
        (t("Ekranlar", "Screens"), String::new(), Page::Mac),
        (t("Görüntü kalitesi", "Picture quality"), "4K 2K 1080p".into(), Page::Mac),
        (t("Mac'i her gece uyut", "Sleep the Mac nightly"), String::new(), Page::Mac),
        (t("Mac'e geçiş tuşu", "Key for the Mac"), String::new(), Page::Keys),
        (t("Uzak Masaüstü", "Remote Desktop"), words(&["RDP", t("+ Hesap ekle", "+ Add account"), t("Ağı tara", "Scan network")]), Page::Computers),
        (t("Windows bilgisayarlar", "Windows computers"), t("+ Bilgisayar ekle", "+ Add a computer").into(), Page::Computers),
        (t("Bu bilgisayarı paylaş", "Share this computer"), words(&[t("Kod", "Code"), t("Pano ve dosya paylaşımına izin ver", "Allow clipboard and file sharing"), t("Bağlanılınca kapalı monitörleri devre dışı bırak", "Disable monitors that are off while connected")]), Page::Share),
        (t("Güvenilen cihazlar", "Trusted devices"), words(&[t("Sorusuz", "Without asking"), t("Unut", "Forget")]), Page::Share),
        (t("Görünüm", "Appearance"), words(&["tema theme", t("Koyu", "Dark"), t("Açık", "Light")]), Page::General),
        (t("Dil", "Language"), "language English Türkçe Español Français 中文 हिन्दी".into(), Page::General),
        (t("Windows ile başlat", "Start with Windows"), String::new(), Page::General),
        (t("Güncelleme", "Updates"), t("Sürüm", "Version").into(), Page::General),
        (t("Sorun günlüğü", "Problem log"), "log".into(), Page::General),
    ];
    for (title, _, page) in places.into_iter().filter(|(s, w, p)| matches(q, &format!("{s} {w} {}", p.title()))) {
        let top = row(b, &mut y);
        b.setting(X0 + 16.0, top, X1 - 180.0, title, page.title(), false);
        b.button([X1 - 166.0, top + 6.0, X1 - 12.0, top + ROW - 6.0], t("Sayfaya git", "Go to page"), Tone::Plain, Ctl::Go(page));
    }
    if y == HEAD {
        b.put([X0, y + 160.0, X1, y + 190.0], t("Eşleşen bir ayar yok.", "No matching setting."), Face::Body, Ink::Dim, Side::Center, false);
        return y + 190.0;
    }
    y - 6.0
}

// ---------------------------------------------------------------------------------------------
// Çizim

/// Parçanın çizilirken bilmesi gerekenler.
#[derive(Clone, Copy, Default)]
pub struct Touch {
    pub hover: bool,
    pub pressed: bool,
    /// Klavyeyle seçili.
    pub focus: bool,
}

/// Işığın değdiği kenarlar: el fenerinin altında parlayacak piksellerin ağırlığı.
pub struct Edges {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
    /// Bu satırın üstü (başlık) ve bu sütunun solu (menü) gövde parçalarına kapalı (bölgenin kendi ölçüsünde).
    top: usize,
    left: usize,
}

impl Edges {
    pub fn new(w: usize, h: usize, left: i32, top: i32) -> Edges {
        Edges { w, h, px: vec![0; w * h], top: top.max(0) as usize, left: left.max(0) as usize }
    }

    /// Yuvarlak dikdörtgenin çizgisi.
    fn ring(&mut self, b: [f32; 4], r: f32, t: f32, weight: f32, body: bool) {
        let (cx, cy, hw, hh) = middle(&b);
        let (x0, y0) = if body { (self.left, self.top) } else { (0, 0) };
        let range = |a: f32, b: f32, min: usize, max: usize| (a.max(0.0) as usize).max(min)..(b.ceil().max(0.0) as usize).min(max);
        for y in range(b[1], b[3], y0, self.h) {
            let fy = y as f32 + 0.5;
            // Düz kenarlarda yalnız iki uç taranır.
            let inner = fy > b[1] + r + t && fy < b[3] - r - t;
            let spans = if inner { [(b[0], b[0] + t + 1.0), (b[2] - t - 1.0, b[2])] } else { [(b[0], b[2]), (0.0, 0.0)] };
            for (a, z) in spans {
                for x in range(a, z, x0, self.w) {
                    let k = stroke(round_rect_sdf(x as f32 + 0.5, fy, cx, cy, hw - t / 2.0, hh - t / 2.0, r), t);
                    if k > 0.0 {
                        let p = &mut self.px[y * self.w + x];
                        *p = (*p).max((k * weight * 255.0) as u8);
                    }
                }
            }
        }
    }
}

fn middle(b: &[f32; 4]) -> (f32, f32, f32, f32) {
    ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0, (b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0)
}

fn grow(b: [f32; 4], d: f32) -> [f32; 4] {
    [b[0] - d, b[1] - d, b[2] + d, b[3] + d]
}

fn blend(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k)
}

fn outline(c: &mut Canvas, b: [f32; 4], r: f32, rgb: [f32; 3], t: f32, alpha: f32) {
    let (cx, cy, hw, hh) = middle(&b);
    c.draw_in(b, rgb, alpha, |x, y| stroke(round_rect_sdf(x, y, cx, cy, hw - t / 2.0, hh - t / 2.0, r), t));
}

fn circle(c: &mut Canvas, x: f32, y: f32, r: f32, rgb: [f32; 3], alpha: f32) {
    c.draw_in([x - r - 1.0, y - r - 1.0, x + r + 1.0, y + r + 1.0], rgb, alpha, |px, py| fill(((px - x).powi(2) + (py - y).powi(2)).sqrt() - r));
}

/// Parçanın şekli. `b` pencere pikselinde.
pub fn draw(el: &El, b: [f32; 4], c: &mut Canvas, edges: &mut Edges, p: &Palette, s: f32, at: Touch) {
    let shade = if at.pressed { 0.84 } else if at.hover { 0.92 } else { 1.0 };
    let line = s.max(1.0);
    let mut radius = 9.0 * s;
    match &el.kind {
        Kind::Card => {
            radius = 14.0 * s;
            card_bg(c, b, p.card, radius);
            outline(c, b, radius, p.edge, line, 1.0);
            edges.ring(b, radius, line, 1.0, el.body);
        }
        Kind::Stage { lit, shared } => {
            stage(c, b, p, s, *lit, *shared);
            edges.ring(b, 18.0 * s, line, 1.0, el.body);
        }
        Kind::Line => c.draw_in([b[0], snap(b[1]), b[2], snap(b[1]) + line.round()], p.separator, 1.0, |_, _| 1.0),
        Kind::Switch { on, dead } => {
            radius = 13.0 * s;
            switch(c, b, *on, p.accent, p.switch_off, s);
            if *dead {
                card_bg_alpha(c, b, p.card, radius, 0.6);
            } else if at.hover {
                outline(c, b, radius, p.text, line, 0.25);
            }
        }
        Kind::Button { tone, .. } => {
            let ground = match tone {
                Tone::Primary => p.accent,
                Tone::Stop => p.stop,
                _ => p.field,
            };
            card_bg_alpha(c, b, ground, radius, shade * if *tone == Tone::Faint { 0.55 } else { 1.0 });
            edges.ring(b, radius, line, 0.6, el.body);
        }
        Kind::Badge(g) => {
            let rgb = match g {
                Glyph::Mac => p.mac,
                Glyph::Share => p.good,
                _ => p.accent,
            };
            let (cx, cy, ..) = middle(&b);
            card_bg_alpha(c, b, rgb, 10.0 * s, 0.16);
            match g {
                Glyph::Mac => draw_mac(c, cx, cy + s, s * 1.05, rgb),
                Glyph::Rdp => draw_rdp(c, cx, cy, s, rgb),
                Glyph::Pc | Glyph::Share => draw_pc(c, cx, cy + s, s * 1.05, rgb),
            }
        }
        Kind::Dot(online) => {
            let (cx, cy, ..) = middle(&b);
            lamp_dot(c, cx, cy, s, p, *online);
        }
        Kind::Letter(l) => {
            let (cx, cy, ..) = middle(&b);
            crate::badge::draw(c, snap(cx), snap(cy), s, l, p.text, p.card);
        }
        Kind::Bar(part) => {
            let r = (b[3] - b[1]) / 2.0;
            card_bg(c, b, p.field, r);
            let w = ((b[2] - b[0]) * part.clamp(0.0, 1.0)).max(2.0 * r);
            card_bg(c, [b[0], b[1], b[0] + w, b[3]], if *part > 0.9 { p.danger } else { p.mac }, r);
        }
        Kind::Key { lit, .. } => {
            radius = 8.0 * s;
            // Tuşun alt kenarı kalın: basılınca iner.
            let sink = if at.pressed { 2.0 * s } else { 0.0 };
            card_bg_alpha(c, b, if *lit { blend(p.lamp, p.mac, 0.55) } else { p.separator }, radius, if *lit { 0.9 } else { 1.0 });
            let face = [b[0], b[1] + sink, b[2], b[3] - 3.0 * s + sink];
            let top = if *lit { blend(p.card, p.lamp, if at.hover { 0.42 } else { 0.26 }) } else { p.field };
            card_bg(c, face, top, radius);
            edges.ring(b, radius, line, if *lit { 1.0 } else { 0.7 }, el.body);
        }
        Kind::Segment { on, .. } => {
            card_bg_alpha(c, b, if *on { p.accent } else { p.field }, radius, shade);
            edges.ring(b, radius, line, 0.6, el.body);
        }
        Kind::Nav { on, dot, .. } => {
            if *on {
                // Açık temada alan rengi zemine çok yakın: kart rengi.
                card_bg(c, b, if p.bg[0] > 0.5 { p.card } else { p.field }, radius);
                let cy = (b[1] + b[3]) / 2.0;
                card_bg(c, [b[0], cy - 9.0 * s, b[0] + 3.0 * s, cy + 9.0 * s], p.lamp, 1.5 * s);
            } else if at.hover || at.pressed {
                card_bg_alpha(c, b, p.field, radius, 0.5);
            }
            if *dot {
                circle(c, b[2] - 14.0 * s, (b[1] + b[3]) / 2.0, 3.5 * s, p.good, 1.0);
            }
        }
        Kind::Field { .. } => {
            card_bg(c, b, p.card, radius);
            outline(c, b, radius, p.edge, line, 1.0);
            edges.ring(b, radius, line, 0.9, el.body);
        }
        Kind::Tile { online, .. } => {
            radius = 12.0 * s;
            card_bg(c, b, if at.hover { blend(p.card, p.field, 0.6) } else { p.card }, radius);
            outline(c, b, radius, p.edge, line, 1.0);
            edges.ring(b, radius, line, 1.0, el.body);
            lamp_dot(c, b[0] + 18.0 * s, (b[1] + b[3]) / 2.0, s, p, *online);
        }
        Kind::AddTile(_) => {
            radius = 12.0 * s;
            if at.hover {
                card_bg_alpha(c, b, p.card, radius, 1.0);
            }
            outline(c, b, radius, p.switch_off, line, 0.8);
            edges.ring(b, radius, line, 1.0, el.body);
        }
        Kind::Scene { on, .. } => {
            radius = 12.0 * s;
            let ground = if *on { blend(p.card, p.lamp, 0.12) } else if at.hover { blend(p.card, p.field, 0.6) } else { p.card };
            card_bg(c, b, ground, radius);
            outline(c, b, radius, if *on { p.lamp } else { p.edge }, line, if *on { 0.8 } else { 1.0 });
            edges.ring(b, radius, line, 1.0, el.body);
        }
        Kind::Digits(_) => {
            radius = 10.0 * s;
            card_bg(c, b, p.field, radius);
            edges.ring(b, radius, line, 1.0, el.body);
        }
        Kind::Hover => {
            if at.hover || at.pressed {
                card_bg_alpha(c, b, p.field, 10.0 * s, if at.pressed { 0.8 } else { 0.5 });
            }
        }
        Kind::Close => {
            radius = 14.0 * s;
            if at.hover {
                let (cx, cy, ..) = middle(&b);
                circle(c, cx, cy, 14.0 * s, p.field, 1.0);
            }
            close_glyph(c, b, p.secondary, s);
        }
        Kind::Wordmark => {
            wordmark(c, b[0], b[1], b[3] - b[1], p.text);
        }
        Kind::Text { .. } | Kind::Wrap(_) => {}
    }
    if at.focus {
        outline(c, grow(b, 3.0 * s), radius + 3.0 * s, p.ring, 2.0 * s, 1.0);
    }
}

/// Çevrimiçi: dolu ve ışıklı; kapalı: içi boş halka; bilinmiyor: soluk lamba. Renk tek başına taşımasın.
fn lamp_dot(c: &mut Canvas, x: f32, y: f32, s: f32, p: &Palette, online: Option<bool>) {
    match online {
        Some(true) => {
            circle(c, x, y, 7.0 * s, p.good, 0.18);
            circle(c, x, y, 4.0 * s, p.good, 1.0);
        }
        Some(false) => {
            let r = 4.0 * s;
            outline(c, [x - r, y - r, x + r, y + r], r, p.secondary, 1.4 * s, 1.0);
        }
        None => circle(c, x, y, 3.5 * s, p.lamp, 0.6),
    }
}

/// Aynanın iki yüzü. Bağlıyken sır çizgisi yanar ve iki yarı da aydınlanır.
fn stage(c: &mut Canvas, b: [f32; 4], p: &Palette, s: f32, lit: bool, shared: bool) {
    let r = 18.0 * s;
    let (cx, cy, hw, hh) = middle(&b);
    let inside = |x: f32, y: f32| fill(round_rect_sdf(x, y, cx, cy, hw, hh, r));
    card_bg(c, b, p.card, r);
    // Her yarının kendi ışığı.
    let gy = b[1] + (b[3] - b[1] - 104.0 * s) / 2.0 + 4.0 * s;
    for (gx, rgb, on) in [(b[0] + hw / 2.0, p.accent, lit || shared), (b[2] - hw / 2.0, p.mac, lit)] {
        let (rx, ry) = (hw * 0.62, hh * 1.05);
        c.draw_in([gx - rx, gy - ry, gx + rx, gy + ry], rgb, if on { 0.30 } else { 0.13 }, |x, y| {
            let d = (((x - gx) / rx).powi(2) + ((y - gy) / ry).powi(2)).sqrt();
            (1.0 - d).max(0.0).powi(2) * inside(x, y)
        });
    }
    // Sır çizgisi.
    let (t0, t1) = (b[1] + 20.0 * s, b[3] - 20.0 * s);
    let half = (t1 - t0) / 2.0;
    let silver = if lit { p.lamp } else { p.secondary };
    if lit {
        let reach = 46.0 * s;
        c.draw_in([cx - reach, t0, cx + reach, t1], p.lamp, 0.34, |x, y| {
            let k = (1.0 - (x - cx).abs() / reach).max(0.0).powi(2);
            k * (1.0 - ((y - cy) / half).abs()).clamp(0.0, 1.0).sqrt()
        });
    }
    let w = 1.1 * s;
    c.draw_in([cx - w - 1.0, t0, cx + w + 1.0, t1], silver, if lit { 1.0 } else { 0.55 }, |x, y| {
        // Uçlara doğru incelir.
        let k = (1.0 - ((y - cy) / half).powi(2)).clamp(0.0, 1.0);
        fill((x - cx).abs() - w * k) * k.sqrt()
    });
    // İki ekran birbirinin yansıması.
    let size = s * 4.4;
    draw_pc(c, b[0] + hw / 2.0, gy, size, p.accent);
    draw_mac(c, b[2] - hw / 2.0, gy, size, if lit { p.mac } else { blend(p.card, p.mac, 0.72) });
    outline(c, b, r, p.edge, s.max(1.0), 1.0);
}

fn rgb(p: &Palette, ink: Ink) -> [f32; 3] {
    match ink {
        Ink::Text => p.text,
        Ink::Dim => p.secondary,
        Ink::Accent => p.accent,
        Ink::Good => p.good,
        Ink::Danger => p.danger,
    }
}

fn font(f: &Fonts, face: Face) -> HFONT {
    match face {
        Face::Head => f.head,
        Face::Name => f.name,
        Face::Body => f.body,
        Face::Small => f.small,
        Face::Title => f.title,
    }
}

/// Parçanın yazısı.
pub unsafe fn write(el: &El, b: [f32; 4], dc: HDC, f: &Fonts, p: &Palette, s: f32, at: Touch) {
    let inset = |l: f32, r: f32| [b[0] + l * s, b[1], b[2] - r * s, b[3]];
    let cut = DT_END_ELLIPSIS;
    match &el.kind {
        Kind::Text { s: t, face, ink, side, .. } => {
            let align = match side {
                Side::Left => DT_LEFT,
                Side::Center => DT_CENTER,
                Side::Right => DT_RIGHT,
            };
            text(dc, font(f, *face), rgb(p, *ink), t, b, align | cut);
        }
        Kind::Wrap(t) => {
            let old = SelectObject(dc, f.body);
            SetTextColor(dc, colorref(p.secondary));
            let mut r = to_rect(&b);
            let mut t: Vec<u16> = t.encode_utf16().collect();
            DrawTextW(dc, &mut t, &mut r, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(dc, old);
        }
        Kind::Button { s: t, tone, icon } => {
            let color = match tone {
                Tone::Primary => p.on_accent,
                Tone::Stop => [1.0; 3],
                Tone::Risky => p.danger,
                Tone::Faint => p.secondary,
                Tone::Plain => p.text,
            };
            if icon.is_empty() {
                text(dc, f.body, color, t, inset(6.0, 6.0), DT_CENTER | cut);
            } else {
                text(dc, f.icon, color, icon, b, DT_CENTER);
            }
        }
        Kind::Segment { s: t, on } => text(dc, f.body, if *on { p.on_accent } else { p.text }, t, inset(4.0, 4.0), DT_CENTER | cut),
        Kind::Key { s: t, lit } => {
            let sink = if at.pressed { 1.0 * s } else { -1.0 * s };
            let b = [b[0], b[1] + sink, b[2], b[3] + sink];
            text(dc, if t.chars().count() > 1 { f.small } else { f.code }, if *lit { p.text } else { p.secondary }, t, b, DT_CENTER);
        }
        Kind::Nav { icon, s: t, on, .. } => {
            let color = if *on { p.text } else { p.secondary };
            text(dc, f.icon, if *on { p.ring } else { p.secondary }, icon, [b[0] + 8.0 * s, b[1], b[0] + 36.0 * s, b[3]], DT_CENTER);
            text(dc, f.body, if at.hover { p.text } else { color }, t, inset(44.0, 24.0), DT_LEFT | cut);
        }
        Kind::Field { s: t, hint } => {
            text(dc, f.icon, p.secondary, "\u{E721}", [b[0] + 6.0 * s, b[1], b[0] + 32.0 * s, b[3]], DT_CENTER);
            if t.is_empty() {
                text(dc, f.body, p.secondary, hint, inset(36.0, 8.0), DT_LEFT | cut);
            } else {
                // Uzun yazının sonu görünsün.
                let room = inset(36.0, 8.0);
                let shown = format!("{t}|");
                let long = measure(dc, f.body, &shown) > room[2] - room[0];
                let saved = SaveDC(dc);
                let r = to_rect(&room);
                IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
                text(dc, f.body, p.text, &shown, room, if long { DT_RIGHT } else { DT_LEFT });
                let _ = RestoreDC(dc, saved);
            }
        }
        Kind::Tile { title, sub, letter, .. } => {
            let cy = (b[1] + b[3]) / 2.0;
            let x = b[0] + 34.0 * s;
            let right = b[2] - if letter.is_empty() { 10.0 } else { 40.0 } * s;
            text(dc, f.name, p.text, title, [x, cy - 20.0 * s, right, cy + 1.0 * s], DT_LEFT | cut);
            text(dc, f.small, p.secondary, sub, [x, cy, right, cy + 19.0 * s], DT_LEFT | cut);
            text(dc, f.title, p.secondary, letter, [b[2] - 38.0 * s, b[1], b[2] - 10.0 * s, b[3]], DT_CENTER);
        }
        Kind::AddTile(t) => {
            text(dc, f.icon, p.secondary, "\u{E710}", [b[0] + 8.0 * s, b[1], b[0] + 34.0 * s, b[3]], DT_CENTER);
            text(dc, f.body, p.text, t, inset(40.0, 10.0), DT_LEFT | cut);
        }
        Kind::Scene { icon, title, sub, on } => {
            let cy = (b[1] + b[3]) / 2.0;
            text(dc, f.icon, if *on { p.ring } else { p.secondary }, icon, [b[0] + 10.0 * s, b[1], b[0] + 38.0 * s, b[3]], DT_CENTER);
            let x = b[0] + 46.0 * s;
            text(dc, f.name, p.text, title, [x, cy - 20.0 * s, b[2] - 8.0 * s, cy + 1.0 * s], DT_LEFT | cut);
            text(dc, f.small, p.secondary, sub, [x, cy, b[2] - 6.0 * s, cy + 19.0 * s], DT_LEFT | cut);
        }
        Kind::Digits(t) => text(dc, f.big, p.text, t, b, DT_CENTER),
        _ => {}
    }
}

unsafe fn measure(dc: HDC, font: HFONT, s: &str) -> f32 {
    let old = SelectObject(dc, font);
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut size = windows::Win32::Foundation::SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &wide, &mut size);
    SelectObject(dc, old);
    size.cx as f32
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Örnek durum: boş ya da dolu (uzun adlar, açık paylaşım, bağlı cihaz).
    pub(crate) fn info(full: bool) -> Info {
        let row = |key: &str, label: &str, sub: &str, online, badge: &str| Row { key: key.into(), label: label.into(), sub: sub.into(), online, shown: true, open: false, badge: badge.into() };
        let device = |i: usize, name: &str| crate::pchost::Device { id: i.to_string(), name: name.into(), ip: format!("192.168.1.{}", 20 + i), auto: i == 0 };
        Info {
            pc_name: "DESKTOP-PC".into(),
            mac_on: true,
            mac_connected: full,
            mac_status: if full { "Mac mini".into() } else { "Bağlı değil".into() },
            stats: full.then_some(Status { cpu: 34, memory: 61, free_gb: 212, total_gb: 494, uptime_hours: 77, thermal: 0, auto_login: true }),
            rdp_on: true,
            pc_on: true,
            rows: if full {
                vec![row("a", "Studio", "192.168.1.30 · admin", Some(true), "S1"), row("b", "Server", "server-01 · admin", Some(false), "S2"), row("d", "Design workstation on the second floor", "192.168.1.31 · a.very.long.user.name", None, "D")]
            } else {
                Vec::new()
            },
            pc_rows: if full { vec![row("c", "Front desk", "413 208 775", Some(true), "F")] } else { Vec::new() },
            share: Share {
                on: full,
                code: "123456789".into(),
                active: full.then(|| "LAPTOP".to_string()),
                files: true,
                displays: true,
                problem: None,
                trusted: vec![device(0, "LAPTOP"), device(1, "Salon")],
            },
            update: Some(if full { update::Status::Ready(57) } else { update::Status::Idle }),
            build: 56,
            ..Default::default()
        }
    }

    fn every_view() -> Vec<(String, Vec<El>, f32)> {
        let mut out = Vec::new();
        for full in [false, true] {
            for page in Page::ALL {
                let i = Info { page: Some(page), ..info(full) };
                let (els, bottom) = build(&i);
                out.push((format!("{page:?} dolu={full}"), els, bottom));
            }
            for q in ["a", "mac", "zzz"] {
                let (els, bottom) = build(&Info { query: q.into(), ..info(full) });
                out.push((format!("ara {q} dolu={full}"), els, bottom));
            }
        }
        out
    }

    /// Denetimler pencerenin içinde ve üst üste binmez (satır zemini üstündeki düğmeler hariç).
    #[test]
    fn controls_stay_inside_and_apart() {
        for (name, els, bottom) in every_view() {
            let controls: Vec<&El> = els.iter().filter(|e| e.ctl.is_some()).collect();
            let spots: Vec<Spot> = els.iter().filter_map(El::spot).collect();
            assert!(spots.iter().enumerate().all(|(n, s)| !spots[..n].contains(s)), "{name}: aynı kimlikte iki denetim");
            for (n, e) in controls.iter().enumerate() {
                assert!(e.b[0] >= 0.0 && e.b[2] <= W && e.b[3] <= if e.body { bottom } else { H }, "{name}: {:?} {:?}", e.ctl, e.b);
                assert!(!e.body || (e.b[0] >= RAIL && e.b[1] >= HEAD), "{name}: {:?}", e.ctl);
                for o in &controls[n + 1..] {
                    let apart = e.b[2] <= o.b[0] || o.b[2] <= e.b[0] || e.b[3] <= o.b[1] || o.b[3] <= e.b[1];
                    assert!(apart || e.body != o.body || e.kind == Kind::Hover, "{name}: {:?} {:?}", e.ctl, o.ctl);
                }
            }
        }
    }

    /// Altı dilin hiçbirinde sabit bir metin yerinden taşmaz (kesilebilen adlar hariç).
    #[test]
    fn texts_fit_in_every_language() {
        let mut bad = Vec::new();
        unsafe {
            let dc = CreateCompatibleDC(HDC::default());
            let f = Fonts::new(1.0);
            for lang in i18n::ALL {
                i18n::TEST_LANG.with(|l| l.set(Some(lang)));
                for (name, els, _) in every_view() {
                    for e in &els {
                        let w = e.b[2] - e.b[0];
                        let checks: Vec<(&str, HFONT, f32)> = match &e.kind {
                            Kind::Text { s, face, trim: false, .. } => vec![(s, font(&f, *face), w)],
                            Kind::Button { s, .. } => vec![(s, f.body, w - 12.0)],
                            Kind::Segment { s, .. } => vec![(s, f.body, w - 8.0)],
                            Kind::Nav { s, .. } => vec![(s, f.body, w - 68.0)],
                            Kind::Field { hint, .. } => vec![(hint, f.body, w - 44.0)],
                            Kind::AddTile(s) => vec![(s, f.body, w - 50.0)],
                            Kind::Scene { title, sub, .. } => vec![(title, f.name, w - 54.0), (sub, f.small, w - 52.0)],
                            _ => Vec::new(),
                        };
                        for (s, font, room) in checks {
                            let need = measure(dc, font, s);
                            if need > room + 0.5 {
                                bad.push(format!("{lang:?} {name}: {s:?} {need} > {room}"));
                            }
                        }
                    }
                }
            }
            i18n::TEST_LANG.with(|l| l.set(None));
            f.delete();
            let _ = DeleteDC(dc);
        }
        bad.sort();
        bad.dedup();
        assert!(bad.is_empty(), "{} metin sığmıyor:\n{}", bad.len(), bad.join("\n"));
    }

    /// Kısa pencerede menünün altındaki güncelleme düğmesi de görünür ve menüye binmez.
    #[test]
    fn rail_fits_short_windows() {
        for view in [525.0, 566.0, H] {
            let (els, _) = build(&Info { view, ..info(true) });
            let at = |c: Ctl| els.iter().find(|e| !e.body && e.ctl == Some(c)).map(|e| e.b).unwrap();
            assert!(at(Ctl::Update)[3] <= view && at(Ctl::Update)[1] >= at(Ctl::Go(Page::General))[3], "{view}");
        }
    }

    /// Ana anahtar kapalıyken satırın soluk anahtarı tıklamayı yutar: altındaki satır bağlanmasın.
    #[test]
    fn dead_switch_does_not_connect() {
        let (els, _) = build(&Info { page: Some(Page::Computers), rdp_on: false, ..info(true) });
        let row = els.iter().position(|e| e.ctl == Some(Ctl::Row(L::Rdp, 0))).unwrap();
        let switch = els[row..].iter().find(|e| matches!(e.kind, Kind::Switch { .. })).unwrap();
        assert_eq!((switch.ctl, switch.spot()), (Some(Ctl::Nothing), None));
    }

    /// Paylaşım çalışmıyorken kod gösterilmez, kopyalanmaz.
    #[test]
    fn broken_sharing_hides_the_code() {
        let mut i = Info { page: Some(Page::Share), ..info(true) };
        i.share.problem = Some("x".into());
        let (els, _) = build(&i);
        assert!(!els.iter().any(|e| matches!(e.kind, Kind::Digits(_)) || e.ctl == Some(Ctl::ShareCopy)));
        assert!(els.iter().any(|e| e.ctl == Some(Ctl::ShareFiles)));
    }

    /// Her özellik bir kez ve yalnız bir grupta.
    #[test]
    fn every_feature_is_on_the_page() {
        let shown: Vec<Feature> = groups().into_iter().flatten().flat_map(|g| g.1.to_vec()).collect();
        assert_eq!(shown.len(), crate::features::ALL.len());
        assert!(crate::features::ALL.iter().all(|f| shown.contains(f)));
    }

    #[test]
    fn search_ignores_case_and_turkish_marks() {
        assert!(matches("GORUNTU kalite", "Görüntü kalitesi"));
        assert!(matches("", "x"));
        assert!(!matches("pano ses", "Pano paylaşımı"));
        i18n::TEST_LANG.with(|l| l.set(Some(i18n::Lang::Tr)));
        let (els, _) = build(&Info { query: "mikrofon".into(), ..info(false) });
        assert!(els.iter().any(|e| e.ctl == Some(Ctl::Feature(Feature::Mic))));
        let (els, _) = build(&Info { query: "front".into(), ..info(true) });
        assert!(els.iter().any(|e| e.ctl == Some(Ctl::Row(L::Pc, 0))));
        for (q, page) in [("tema", Page::General), ("koyu", Page::General), ("kapalı monitör", Page::Share), ("kod", Page::Share), ("ağı tara", Page::Computers), ("işlemci", Page::Mac)] {
            let (els, _) = build(&Info { query: q.into(), ..info(false) });
            assert!(els.iter().any(|e| e.body && e.ctl == Some(Ctl::Go(page))), "{q}");
        }
        i18n::TEST_LANG.with(|l| l.set(None));
    }
}
