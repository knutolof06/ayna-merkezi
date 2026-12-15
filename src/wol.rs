//! Uyuyan Mac'i ağdan uyandırma (Wake-on-LAN). Mac'in donanım adresleri bağlıyken Ayna'dan gelir
//! ve saklanır. Apple çipli Mac tamamen kapalıyken ağdan açılamaz; yalnız uykudan uyanır (Mac'te "Ağ
//! erişimi için uyandır" açık olmalı).

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};

use windows::core::{w, PCWSTR};

use crate::util;

const SETTING: PCWSTR = w!("MacDonanimAdresi");

pub type HwAddr = [u8; 6];

/// `aa:bb:cc:dd:ee:ff` (ayraç `:` ya da `-`); hepsi sıfır ya da yayın adresi geçersizdir.
pub fn parse(s: &str) -> Option<HwAddr> {
    let mut out = [0u8; 6];
    let mut parts = s.trim().split([':', '-']);
    for b in &mut out {
        let p = parts.next()?;
        if p.len() != 2 {
            return None;
        }
        *b = u8::from_str_radix(p, 16).ok()?;
    }
    (parts.next().is_none() && out != [0; 6] && out[0] & 1 == 0).then_some(out)
}

/// Uyandırma paketi: 6 × 0xFF + adres × 16.
pub fn packet(mac: &HwAddr) -> Vec<u8> {
    let mut p = vec![0xFFu8; 6];
    for _ in 0..16 {
        p.extend_from_slice(mac);
    }
    p
}

/// Ajanın bildirdiği adresler saklanır (en çok 4, virgülle).
pub fn remember(list: &str) {
    let good: Vec<&str> = list.split(',').map(str::trim).filter(|a| parse(a).is_some()).take(4).collect();
    if !good.is_empty() {
        let _ = util::write_text_setting(SETTING, &good.join(","));
    }
}

pub fn known() -> Vec<HwAddr> {
    util::read_text_setting(SETTING).map(|s| s.split(',').filter_map(parse).collect()).unwrap_or_default()
}

/// Uyandırma paketlerini yayınlar: tüm yerel adreslerden genel yayına ve Mac'in /24 ağının yayınına,
/// ayrıca son bilinen adresine. Arka planda birkaç kez (Wi-Fi'de paket kaybolabilir).
/// Adres bilinmiyorsa false.
pub fn wake(last_ip: Option<Ipv4Addr>) -> bool {
    let macs = known();
    if macs.is_empty() {
        return false;
    }
    util::log("Mac'e uyandırma paketi gönderiliyor.");
    broadcast(macs, last_ip);
    true
}

/// Tek bir bilgisayarı (ör. Uzak Masaüstü listesindeki) uyandırır; Mac'teki gibi yayınlanır.
pub fn wake_addr(mac: HwAddr, last_ip: Option<Ipv4Addr>) {
    broadcast(vec![mac], last_ip);
}

/// Arka planda birkaç kez: tüm yerel adreslerden genel yayına, hedefin /24 yayınına ve son adresine.
fn broadcast(macs: Vec<HwAddr>, last_ip: Option<Ipv4Addr>) {
    std::thread::spawn(move || {
        let mut targets = vec![Ipv4Addr::BROADCAST];
        if let Some(ip) = last_ip {
            let o = ip.octets();
            targets.push(Ipv4Addr::new(o[0], o[1], o[2], 255));
            targets.push(ip);
        }
        for _ in 0..5 {
            for local in crate::mac::local_ipv4() {
                let Ok(s) = UdpSocket::bind(SocketAddrV4::new(local, 0)) else { continue };
                let _ = s.set_broadcast(true);
                for m in &macs {
                    let p = packet(m);
                    for t in &targets {
                        let _ = s.send_to(&p, SocketAddrV4::new(*t, 9));
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_addresses() {
        assert_eq!(parse("36:ba:7F:b9:93:a6"), Some([0x36, 0xBA, 0x7F, 0xB9, 0x93, 0xA6]));
        assert_eq!(parse("36-ba-7f-b9-93-a6"), Some([0x36, 0xBA, 0x7F, 0xB9, 0x93, 0xA6]));
        for bad in ["", "36:ba", "00:00:00:00:00:00", "ff:ff:ff:ff:ff:ff", "36:ba:7f:b9:93:a6:01", "zz:ba:7f:b9:93:a6"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn magic_packet_layout() {
        let p = packet(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(p.len(), 102);
        assert!(p[..6].iter().all(|&b| b == 0xFF));
        assert!(p[6..].chunks(6).all(|c| c == [1, 2, 3, 4, 5, 6]));
    }
}
