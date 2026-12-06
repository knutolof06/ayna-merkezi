//! Mac uygulaması için Windows masaüstü kısayolu ("Safari (Mac)"), uygulamanın kendi simgesiyle.

use std::path::{Path, PathBuf};

use windows::core::{Interface, Result, HSTRING};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

use crate::auto::{APP_FLAG, WINDOW_FLAG};
use crate::i18n::t;
use crate::macextra::{App, ICON};
use crate::util;

/// Kısayolun adı (dosya adında olamayacak karakterler "_" olur).
fn file_name(name: &str, window: bool) -> String {
    let name: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).take(80).collect();
    if window {
        format!("{} ({}).lnk", name.trim(), t("Mac, ayrı pencere", "Mac, own window"))
    } else {
        format!("{} (Mac).lnk", name.trim())
    }
}

/// 64×64 önceden çarpılmış BGRA'dan .ico dosyası.
pub fn ico(icon: &[u8]) -> Vec<u8> {
    let mask = ICON * ICON / 8;
    let size = (40 + ICON * ICON * 4 + mask) as u32;
    let side = ICON as u8;
    let mut out = vec![0, 0, 1, 0, 1, 0, side, side, 0, 0, 1, 0, 32, 0];
    out.extend(size.to_le_bytes());
    out.extend(22u32.to_le_bytes());
    for v in [40, ICON as u32, 2 * ICON as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    // Alt satır önce; renkler alfayla çarpılmamış ister.
    for row in icon.chunks_exact(ICON * 4).take(ICON).rev() {
        for p in row.chunks_exact(4) {
            let a = p[3] as u32;
            let plain = |c: u8| if a == 0 { 0 } else { (c as u32 * 255 / a).min(255) as u8 };
            out.extend([plain(p[0]), plain(p[1]), plain(p[2]), p[3]]);
        }
    }
    out.resize(22 + size as usize, 0);
    out
}

fn icon_file(app: &App) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AynaMerkezi").join("Simgeler");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(file_name(&app.name, false)).with_extension("ico");
    std::fs::write(&path, ico(&app.icon)).ok()?;
    Some(path)
}

fn save(link: &Path, app: &App, window: bool) -> Result<()> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(util::exe_path().as_os_str()))?;
        let flag = if window { WINDOW_FLAG } else { APP_FLAG };
        shell.SetArguments(&HSTRING::from(format!("{flag} \"{}\"", app.path)))?;
        shell.SetDescription(&HSTRING::from(t("Mac uygulamasını Ayna Merkezi ile açar", "Opens the Mac app with Ayna Merkezi")))?;
        if let Some(icon) = icon_file(app) {
            shell.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)?;
        }
        shell.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)
    }
}

/// Masaüstüne kısayol koyar (aynı adlısının yerine geçer); kısayolun adını verir.
pub fn create(app: &App, window: bool) -> Option<String> {
    if app.path.contains('"') {
        return None;
    }
    let name = file_name(&app.name, window);
    match save(&util::desktop_dir().join(&name), app, window) {
        Ok(()) => Some(name.trim_end_matches(".lnk").into()),
        Err(e) => {
            util::log(&format!("Kısayol oluşturulamadı: {e}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_is_well_formed() {
        let mut px = vec![0u8; ICON * ICON * 4];
        px[..4].copy_from_slice(&[64, 32, 0, 128]);
        let ico = ico(&px);
        assert_eq!(ico.len(), 22 + 40 + ICON * ICON * 4 + ICON * ICON / 8);
        // İlk piksel (üst sol) son satırda ve çarpım geri alınmış.
        assert_eq!(ico[62 + (ICON - 1) * ICON * 4..][..4], [127, 63, 0, 128]);
        assert_eq!(file_name("A/B", false), "A_B (Mac).lnk");
    }

    #[test]
    fn saves_a_link() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let link = std::env::temp_dir().join(format!("ayna-test-{}.lnk", std::process::id()));
        let app = App { path: "/Applications/Safari.app".into(), name: "AynaTest".into(), icon: vec![200u8; ICON * ICON * 4].into() };
        save(&link, &app, false).unwrap();
        assert!(std::fs::metadata(&link).unwrap().len() > 100);
        let _ = std::fs::remove_file(link);
        if let Some(icon) = icon_file(&app) {
            let _ = std::fs::remove_file(icon);
        }
    }
}
