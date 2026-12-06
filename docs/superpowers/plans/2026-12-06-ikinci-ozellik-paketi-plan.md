# İkinci özellik paketi — Plan ve aktif state

**Başlangıç:** 2026-12-06
**Durum:** implementation

## Karar Geçmişi
- 2026-12-06: Kullanıcı önerilen dokuz özelliğin hepsini istedi ("Hepsini ekle"); Özellikler'den açılıp kapanır.

## Tasarım
1. **Dosya panosu:** dosya kopyalanınca taşınmaz, yalnız bildirilir. Windows → Mac: Mac'te Ctrl+V'ye basılınca (ya da
   25 MB'tan küçükse Mac penceresi öne gelince) gider, Mac panosuna dosya olarak yazılır. Mac → Windows: 25 MB'tan
   küçükse hemen, 2 GB'a kadar Mac penceresinden çıkılınca iner, CF_HDROP olarak yazılır.
2. **Son 30 saniye:** `record::Replay` bellekte tutar (en çok 120 MB), `Ctrl+Alt+B` MP4 yapar.
3. **Ekrandan yazı:** `ocr.rs`, ekrandaki herhangi bir alan, Windows'un kendi OCR'ı (internetsiz). `Ctrl+Alt+C`.
4. **Mac uygulaması kısayolu:** başlatıcıda sağ tık; `.lnk` → `--mac-uygulama <yol>` / `--mac-pencere <yol>`.
5. **Mac'te dosya ara:** başlatıcıda 3+ harf; Spotlight (MDQuery), yalnız ev klasörü. Enter açar, Ctrl+Enter indirir.
6. **Zamanlı uyku:** saat seçimi; o saatte Mac kullanılıyorsa boşta kalınca. "Aktarım bitince uyut" bir kerelik.
7. **Pano geçmişi:** `Ctrl+Alt+V`, yalnız bellekte, gizli içerik alınmaz, varsayılan kapalı.
8. **Oyun kipi:** `Ctrl+Alt+O`: tam ekran, geçici 1080p, bildirimler susar. (Ctrl+Alt+G başka uygulamada dolu.)
9. **Ayrı pencere (deneysel):** Mac'te yalnız o uygulamanın pencereleri yakalanır (ScreenCaptureKit uygulama süzgeci);
   yeni ekran açılmaz (2 ekran sınırı). Tek imleç ve tek etkin uygulama sınırı sürer.

## Protokol
- Windows → Mac: 0x41 FILES_OFFER [0|1], 0x42 PASTE_BATCH [toplu u32], 0x43 PASTE_END [toplu u32][yapıştır],
  0x44 LIST_COPIED, 0x45 FIND [sıra u32][metin], 0x46 FOUND_DO [sıra u32][no u16][0 aç|1 indir|2 göster],
  0x47 APPWIN [0 kapat|1 + yol], 0x48 APPWIN_SIZE [gen u16][yük u16], 0x49 APPWIN_PAUSE [açık], 0x4A APPWIN_KEY.
  0x2D FEATURES biti 64: dosya panosu. 0x19 TARGET değeri 2: uygulama penceresi.
- Mac → Windows: 0x3F WANT_FILES, 0x41 COPIED [sayı u16][bayt u64], 0x42 FOUND [sıra u32][n u16]([klasör][boy u64][uz. u16][yol]),
  0x43 APPWIN_VIDEO [bayrak][Annex-B], 0x44 APPWIN_STATE [gen][yük] ya da [0][0][metin] (kapandı); açıkken 5. bayt = nokta başına piksel.

## Sonraki Adım
Push öncesi genel denetim yapıldı, düzeltmeler commit edildi. Push edildi: CI (Swift ilk kez derlenir) ve kullanıcının Mac denemesi. Açık karar: eşleşmiş bilgisayarın IP adresi değişince Mac onay soruyor.

## İlerleme
- [x] Rust: mac/more.rs, auto.rs, history.rs, shortcut.rs, record::Replay, clipboard dosya, features/actions/launcher yamaları
- [x] Rust: ocr.rs, appview.rs, featview düzeni; derleme, testler ve görsel kontrol tamam
- [x] Swift: More.swift (0x40 dosya listesi iletisi [1 pano|2 indirme] de var)
- [x] README (en, tr)
- [x] Review düzeltmeleri, commit
- [ ] Push onayı, CI, Mac'te deneme
