# Bağlantı Merkezi: telefonsuz, Mac + Windows + RDP, 6 dil — Plan

**Başlangıç:** 2026-12-15
**Durum:** implementation

## İstek (kullanıcının sözleri)
1. "telefon bağlantısı özelliğini kaldır"
2. "mac için ekran bağlanınca monitörü ortalasın ve büyüdükçe ekranı kaplasın"
3. "aynı ağda bulunan windows pc bağlantısı da yapılabilir olsun, hatta macten de windows bağlanılabilsin"
4. "rdp bilgisayarlara bağlantı olsun"; "bunların her biri alt kısımda ayrı ikonları olsun"
5. "github kısmını daha detaylı yaratıcı animasyonlu şekilde güncelle"; ana dil İngilizce, üstte bayraklar,
   tıklayınca o dile geçsin
6. "uygulamaya dünyada en çok tercih edilen 5 dil ve türkçe dili ekle"
7. "farklı özellikler de yap, yaratıcı takıl"
8. "fable değil opus ile yap" (model tercihi, 2026-12-15)
9. "telefon bağlantısını kaldırdığımız için güzel bir logo tasarla"; "güzel yaratıcı bir isim yap"
   → seçilen ad: **Ayna** (2026-12-15). Mac yardımcısının görünen adı "Ayna for Mac".

## Kararlar (Claude; kullanıcı değiştirebilir)
- **Telefon tümüyle kalkar:** AirPlay alıcısı, Bluetooth dokunmatik, iCloud'a dosya, "iPhone'u Mac üzerinden
  göster" (iki tarafta). Geri dönüş: git geçmişi (son telefonlu sürüm v45, `adb5a32`).
- **`bin\uxplay` kalır:** Mac görüntüsünü çözen GStreamer orada. `uxplay-windows.exe` hiç çalıştırılmaz.
- **Görünen ad "Ayna"** (eskisi "Ayna Merkezi"; Mac'te "Ayna Ajan" → "Ayna for Mac"): pencere başlıkları,
  bildirim alanı, kurulum programının AppName'i (AppId aynı kalır), README. Logo: iki ekran (önde bu
  bilgisayar, arkada yarı saydam ikinci ekran) + camda ayna parıltısı (`tools/make_icon.py`).
- **Adlar değişmez:** `iPhoneAyna.exe`, `HKCU\Software\iPhoneAyna`, pencere sınıfları, kurulum kimliği. Kurulu
  kopyaların güncelleyicisi bu dosya adını arar; değişirse kimse güncelleme alamaz.
- **Windows bağlantısı Ayna Ajan protokolünü konuşur** (`AYNA2` el sıkışması, 9 haneli kod, iki ekranda 6 haneli
  doğrulama, ECDH + AES-GCM, VIDEO/SCREEN/MOVE/KEY iletileri). Aynı istemci kodu Mac'e de Windows'a da bağlanır;
  Windows Home'da da çalışır, karşıdaki ekran kilitlenmez.
- **"Bu bilgisayara bağlanılabilsin" varsayılan KAPALI.** Açılmadan hiçbir bağlantı noktası dinlenmez. İlk
  bağlanan her cihaz ekranda onaylanır, yalnız yerel ağ kabul edilir, bağlıyken görünür bir şerit durur.
- **RDP Windows'un kendi istemcisiyle** (`mstsc`): uygulama parola sormaz, görmez, saklamaz.
- **Diller:** English, 中文, हिन्दी, Español, Français, Türkçe. Arapça alınmadı: arayüz elle çiziliyor ve sağdan
  sola yerleşimi yok; yarım görünürdü.
- **Çeviri yöntemi:** `t("tr", "en")` çağrıları kalır; öbür diller İngilizce metinden tabloyla bulunur. Bir test
  kaynak koddaki her metnin bütün tablolarda olduğunu denetler; eksik metin İngilizce görünür.

## Aşamalar (her biri ayrı commit; push kullanıcı onayıyla)
- [x] **1. Telefonu kaldır.** (25496bc) Windows: `mirror, phoneview, ble, hid, buttons, corners, uxplay` silinir;
      `short_path` → `util`; `transfer`tan iCloud bölümü çıkar (`Busy`/`active` kalır); `macview`, `taskbar`,
      `hub`, `control`, `mac` temizlenir; Bluetooth bağımlılıkları düşer. Mac: `PhoneMirror` ve 0x18'in iPhone
      kipi kalkar (eski Windows isterse "desteklenmiyor" yanıtı).
- [x] **2. Mac penceresi ortada.** (25496bc) Bağlanınca tıklanan monitörün ortasında açılır, boyut arttıkça merkezden
      büyür, %100'de ekranı kaplar.
- [ ] **3. İkonlar ve RDP.** `Device::{Mac, Pc, Rdp}`; her ikon ayrı açılıp kapanır. RDP listesi: ad, adres,
      kullanıcı adı (parolasız), ağda 3389 taraması, çevrimiçi noktası, uyandırma.
- [~] **4a. Windows sunucusu**: yakalama + kodlama + girdi modülü `src/pccapture.rs` hazır (0c78d8d, henüz
      bağlı değil). Kalan: protokol sunucusu (`pchost`), ayar, onay, şerit. NOT: GStreamer d3d11 H.264 çözücüsü
      her kareyi bir sonraki kareye dek tutuyor (Mac H.264 akışında da 1 kare gecikme olabilir); HEVC'de yok →
      PC sunucusu NVIDIA/AMD HEVC MFT ile kodlasın ya da kareden sonra tekrar kare gönderilsin.
- [ ] **4b. Windows istemcisi** (`pcview`): ikinci bağlantı penceresi, Mac ile aynı anda açık kalabilir.
- [ ] **4c. Mac istemcisi:** Ayna Ajan menüsünden "Windows'a bağlan" penceresi (VideoToolbox çözme).
- [ ] **5. Altı dil** (Windows + Mac) ve dil seçici.
- [ ] **6. GitHub:** İngilizce ana README, üstte bayraklar, 5 çeviri, hareketli SVG'ler, depo açıklaması (depo
      ayarını değiştirmek dış yazmadır: önce sorulur).
- [ ] **7. Ek fikirler:** Bağlantı merkezi kartları (canlı durum), RDP/PC uyandırma, bağlantı başına renk.
- [ ] **8. Tam inceleme:** hata + mimari + güvenlik (4a kritik alan: ağdan gelen girdiyle bilgisayar denetimi).

## Doğrulama sınırları
- Swift yalnız CI'da derlenir; Mac tarafı kullanıcının denemesiyle doğrulanır.
- Windows → Windows bu bilgisayarda yerel döngüyle (127.0.0.1) denenebilir; kullanıcının masaüstüne yapay
  fare/sürükleme gönderilmez.

## Sonraki Adım
Yerelde hazır, push bekliyor: 595f78e (RDP hesap başına ikon) + 37a2066 (Windows'tan Windows'a: pchost sunucu,
pcview izleyici, bilgisayar başına ikon, Ayarlar kaydırma, COMMIT2 el sıkışma düzeltmesi). Kullanıcı "push et" derse
push + CI (macOS koşucu kapasite hatasında `gh run rerun --failed`). Sonra: README'ye Windows↔Windows, Mac→Windows
istemcisi (Mac yardımcısı Windows'u izlesin) henüz yok, GitHub açıklaması (dış yazma, onay), 17 Mac ara metni çevrilmedi.
Not: yeni Mac yardımcısı yalnız COMMIT2 kabul eder; güncellenmemiş Windows Ayna yeni Mac'e bağlanamaz (kısa geçiş).

## Bitenler
- v47 0d2f2bc: Mac/RDP alt orta, RDP Ayna penceresinde, hesap başına parola
- 595f78e RDP hesap başına ikon, giriş ekranı
- 37a2066 Windows'tan Windows'a + COMMIT2 (tam inceleme + güvenlik: bulgu yok; uçtan uca 127.0.0.1 testi geçti)
- 25496bc telefon kaldırma, Ayna adı, logo, Mac penceresi ortada, 6 dil altyapısı
- 62d5710 dört dil çevirisi (270 metin)
- 0c78d8d pccapture (yakalama/kodlama/girdi)
- Yeni README (İngilizce, bayraklar, hareketli SVG'ler: hero, taskbar) — commit bekliyor
