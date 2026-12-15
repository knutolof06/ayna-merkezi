//! Süren dosya işlerinin sayımı: kayıt yazılırken ya da dosya aktarılırken uygulama kendini güncelleyip
//! kapanmasın.

/// Süren dosya işi sayısı (güncelleme yarım dosya bırakmasın).
static ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn active() -> bool {
    ACTIVE.load(std::sync::atomic::Ordering::SeqCst) > 0
}

/// Dosya işi sürdükçe tutulur.
pub struct Busy;

impl Busy {
    pub fn new() -> Busy {
        ACTIVE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Busy
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}
