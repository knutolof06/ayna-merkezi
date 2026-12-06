# Büyük özellik paketi + genel denetim — Plan

**Tarih:** 2026-12-06
**Durum:** review bitti, push onayı bekliyor

## İstek (kullanıcı)
- "Her şeyi yap ama ayar olarak ekle, bazı şeyleri kapatıp açabilelim."
- "Uygulamayı baştan aşağı kontrol et, sorun varsa gider."
- "Yaratıcı özellikler ekle, şaşırt beni."

## Bulgular (günlükten)
- Kalite 2K seçili ama 33 oturumda Mac 1920×1080: macOS sanal ekran için hatırladığı kipi geri yüklüyor → kip açıkça seçilecek.
- Günlük dosyası sınırsız büyüyor (13 MB).
- Mac Wi-Fi'de (yerel yönetimli/özel MAC adresi); Wake-on-LAN Wi-Fi'de garanti değil.

## Kararlar
- Mac tarafında yeni kod `mac-agent/Sources/Extras.swift`; Windows'ta özellik başına modül.
- Özellikler ayrı bir "Özellikler" penceresinde, her biri anahtarla. Gizliliğe/cihaza dokunanlar varsayılan kapalı:
  mikrofon, bildirimler, PC ile birlikte kilitle/uyut. Varsayılan açık: ses, kısayollar, bağlıyken uyanık tut.
- Tamamen kapalı Apple çipli Mac ağdan açılamaz; uyut/uyandır sunulur.
- Uyandırma yalnız kullanıcı isteyince (arka plan yeniden bağlanması Mac'i uyandırıp durmasın).

## Protokol (yeni)
Windows → Mac: 0x2C POWER [1 uyut|2 yeniden başlat|3 kilitle|4 kapat], 0x2D FEATURES [bit: 1 ses|2 Mac hoparlörünü
sustur|4 bildirim|8 durum], 0x2E MIC [s16 48k mono], 0x2F APP [0 liste iste | 1 aç + yol | 2 bağlantı aç + URL],
0x40 SHOT. Mac → Windows: 0x37 AUDIO [s16 48k stereo], 0x38 NOTIFY, 0x39 STATUS, 0x3A APPS, 0x3B HWADDR, 0x3C SHOT.

## Aşamalar
- [x] 1 Denetim bulguları + kalite + günlük (ayrı commit)
- [x] 2 Güç: uyut/uyandır/kilitle/yeniden başlat, durum kartı
- [x] 3 Ses (Mac → PC), mikrofon (PC → Mac, BlackHole ile)
- [x] 4 Oyun kipi (tam ekran), mini pencere, kısayollar, gösterge, ekran görüntüsü, kayıt (MP4)
- [x] 5 Bildirimler (deneysel), Mac uygulama başlatıcısı, PC ile birlikte kilitle/uyut
- [x] 6 Özellikler penceresi, README
- [x] 7 Tam review + güvenlik adımı, commit, push onayı

## Sonraki Adım
Push onayı iste; sonra CI (Swift ilk kez derleniyor) ve kullanıcının Mac denemesi.
