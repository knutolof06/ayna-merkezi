#![windows_subsystem = "windows"]

mod account;
mod actions;
mod appview;
mod audio;
mod auto;
mod badge;
mod clipboard;
mod crypto;
mod control;
mod countdown;
mod dragout;
mod features;
mod frame;
mod ghost;
mod history;
mod i18n;
mod install;
mod keyswitch;
mod launcher;
mod look;
mod gst;
mod hub;
mod mac;
mod macextra;
mod macscreens;
mod macview;
mod menu;
mod mirror;
mod ocr;
mod overlay;
mod pages;
mod pccapture;
mod pcdisplay;
mod pchost;
mod pcaudio;
mod pcfiles;
mod pcfront;
mod pcnotice;
mod pcshare;
mod pcview;
mod panel;
mod rdp;
mod rdpdrag;
mod rdpopts;
mod rdpview;
mod scenes;
mod record;
mod screens;
mod shortcut;
mod taskbar;
mod toast;
mod transfer;
mod tray;
mod util;
mod update;
mod wincap;
mod wol;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Windows ile başlarken kullanılan bayrak: pencere açılmaz, yalnız görev çubuğu ikonu gelir.
pub const BACKGROUND_FLAG: &str = "--arka-plan";

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Güncellemeden sonra: eski sürüm kapanana dek beklenir (tek kopya kilidi ondan alınır).
        update::on_startup();

        // Tek kopya: ikinci açılış mevcut pencereyi öne getirir.
        let _mutex = CreateMutexW(None, true, w!("Local\\iPhoneAyna.TekKopya"));
        let second = GetLastError() == ERROR_ALREADY_EXISTS;
        // Masaüstündeki Mac uygulaması kısayolu.
        let launch = auto::launch_request(&std::env::args().collect::<Vec<_>>());
        if second {
            if let Some((path, window)) = &launch {
                // Uygulama o sırada açılıyorsa Mac penceresi birazdan oluşur.
                for _ in 0..20 {
                    if auto::forward(path, *window) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            }
            if let Ok(existing) = FindWindowW(hub::CLASS, PCWSTR::null()) {
                // Ön plandaki bu kopya, çalışan kopyanın penceresini öne getirmesine izin verir;
                // yoksa Windows'un ön plan kilidi pencereyi diğerlerinin arkasında bırakır.
                let mut pid = 0u32;
                GetWindowThreadProcessId(existing, Some(&mut pid));
                if pid != 0 {
                    let _ = AllowSetForegroundWindow(pid);
                }
                let _ = PostMessageW(existing, taskbar::WM_APP_HUB, WPARAM(0), LPARAM(0));
            }
            return;
        }

        // Yalnız çalışan tek kopya: Programlar ve Özellikler sürümü, Windows ile başlat yolu.
        install::on_startup();

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Sürükle-bırak (OLE) için.
        let _ = windows::Win32::System::Ole::OleInitialize(None);

        // Görünmeyen ana pencere ve görev çubuğu ikonları; ana pencere kapanınca uygulama biter.
        let Some(host) = taskbar::ensure() else { return };
        let Some(hub) = hub::create() else { return };
        macview::create();
        // Uzak Masaüstü paneli (görev çubuğundaki ikonu).
        rdp::create();
        // Windows bilgisayar ikonları (izlenenler).
        pcview::init();
        // Bu bilgisayarın ekranını paylaşma (ayar kapalıysa yalnız gösterge penceresi kurulur, dinlenmez).
        pcdisplay::start();
        pchost::start();
        // Çoklu ekran kipi: Mac'e bildirilecek düzen hazırlanır (bağlanınca gider).
        macscreens::apply();
        keyswitch::start();
        update::start(hub);
        tray::create();
        if update::just_updated() {
            toast::show(host, &crate::i18n::tf("Ayna güncellendi (sürüm {}).", "Ayna was updated (version {}).", &[&update::build()]));
        }

        // Uygulamayı açmak ayarlar penceresini açar; Mac ekranı görev çubuğundaki ikondan.
        if let Some((path, window)) = launch {
            auto::launch(&path, window);
        } else if !std::env::args().any(|a| a == BACKGROUND_FLAG) {
            hub::show(hub);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        pchost::before_exit();
        // Mac penceresi fareyi hapsetmişse çıkışta kesin bırakılır; bildirim simgesi kalkar.
        control::stop();
        keyswitch::stop();
        let _ = ClipCursor(None);
        tray::remove();
        pcnotice::remove();
        // Bağlantı için değiştirilmiş monitör düzeni.
        pcdisplay::shutdown();
        // Ayna penceresindeki Uzak Masaüstü oturumları düzgünce kesilir.
        wincap::shutdown();
        rdpview::shutdown();
        pcview::shutdown();
        macview::shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Elle: açılıştaki pencereler ekranda gösterilmeden kurulur, çizdirilir ve bir süre ileti işler (bir ödünç
    /// çakışması ya da yerleşim hatası uygulamayı açılışta düşürürdü). Görev çubuğuna ikon konmaz, ağa çıkılmaz.
    /// `cargo test --release --locked startup_windows -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn startup_windows_open_and_paint() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = windows::Win32::System::Ole::OleInitialize(None);
            let hub = hub::create().expect("Ayarlar penceresi");
            let mac = macview::create().expect("Mac penceresi");
            rdp::create();
            pcview::init();
            keyswitch::start();
            let until = std::time::Instant::now() + std::time::Duration::from_millis(1500);
            while std::time::Instant::now() < until {
                for h in [hub, mac] {
                    SendMessageW(h, WM_PAINT, WPARAM(0), LPARAM(0));
                    SendMessageW(h, WM_TIMER, WPARAM(1), LPARAM(0));
                }
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(!IsWindowVisible(hub).as_bool() && !IsWindowVisible(mac).as_bool());
            // Ekran panelinin bilgisi ve özellik menüleri (menü açılmadan).
            let info = macview::panel_info();
            println!("Mac paneli: {} %{}", info.title, info.size);
            for row in rdp::rows().unwrap_or_default() {
                assert!(rdp::panel_info(&row.key).is_some());
                assert!(!screens::items(&taskbar::Device::Rdp(row.key)).is_empty());
            }
            for row in pcview::rows() {
                assert!(pcview::panel_info(&row.key).is_some());
                assert!(!screens::items(&taskbar::Device::Pc(row.key)).is_empty());
            }
            assert!(screens::visible().is_empty() && screens::front().is_none());
            control::stop();
            keyswitch::stop();
            wincap::shutdown();
            rdpview::shutdown();
            pcview::shutdown();
            let _ = DestroyWindow(hub);
        }
    }

    /// Elle: `AYNA_ONIZLEME=<klasör> cargo test --release --locked gallery -- --ignored`. Ayna'nın pencerelerini iki
    /// temada da ham resim olarak yazar; ekranda hiçbir şey açılmaz. `AYNA_DIL=hi`, `AYNA_OLCEK=1.5` isteğe bağlı.
    #[test]
    #[ignore]
    fn gallery() {
        let dir = std::path::PathBuf::from(std::env::var("AYNA_ONIZLEME").expect("AYNA_ONIZLEME"));
        if let Ok(code) = std::env::var("AYNA_DIL") {
            i18n::TEST_LANG.with(|l| l.set(i18n::ALL.into_iter().find(|x| x.code() == code)));
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = windows::Win32::System::Ole::OleInitialize(None);
            let hub = hub::create().expect("Ayarlar penceresi");
            let mac = macview::create().expect("Mac penceresi");
            for theme in ["koyu", "acik"] {
                std::env::set_var("AYNA_TEMA", theme);
                let all = pages::Page::ALL.map(|p| (p, true, "", None));
                let extra = [
                    (pages::Page::Home, false, "", Some((420.0, 170.0))),
                    (pages::Page::Computers, false, "", None),
                    (pages::Page::Share, false, "", None),
                    (pages::Page::Home, true, "mac", None),
                    (pages::Page::Features, true, "", Some((560.0, 300.0))),
                ];
                for (n, (page, full, query, mouse)) in all.into_iter().chain(extra).enumerate() {
                    hub::sample(hub, page, full, query, mouse);
                    hub::shots::save(&dir, &format!("{theme}_{n:02}"));
                }
                launcher::sample();
                hub::shots::save(&dir, &format!("{theme}_baslatici"));
                panel::sample(&taskbar::Device::Mac);
                hub::shots::save(&dir, &format!("{theme}_panel"));
            }
            let _ = SetWindowPos(mac, HWND::default(), 0, 0, 1280, 800, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
            SendMessageW(mac, WM_PAINT, WPARAM(0), LPARAM(0));
            hub::shots::save(&dir, "koyu_mac");
            assert!(!IsWindowVisible(hub).as_bool() && !IsWindowVisible(mac).as_bool());
            control::stop();
            let _ = DestroyWindow(hub);
        }
    }
}
