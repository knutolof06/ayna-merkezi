<p align="center">
  <a href="README.md"><img src="assets/readme/flags/gb.svg" width="30" alt="English" title="English"></a>&nbsp;
  <a href="README.zh.md"><img src="assets/readme/flags/cn.svg" width="30" alt="中文" title="中文"></a>&nbsp;
  <a href="README.hi.md"><img src="assets/readme/flags/in.svg" width="30" alt="हिन्दी" title="हिन्दी"></a>&nbsp;
  <a href="README.es.md"><img src="assets/readme/flags/es.svg" width="30" alt="Español" title="Español"></a>&nbsp;
  <a href="README.fr.md"><img src="assets/readme/flags/fr.svg" width="30" alt="Français" title="Français"></a>&nbsp;
  <a href="README.tr.md"><img src="assets/readme/flags/tr.svg" width="30" alt="Türkçe" title="Türkçe"></a>
</p>

<p align="center"><img src="assets/logo.png" width="112" alt="Ayna logosu"></p>

<h1 align="center">Ayna</h1>

<p align="center">
  <b>Masanızdaki her ekran, Windows görev çubuğunda bir tık uzağınızda.</b><br>
  Ağınızdaki bir Mac'i bir pencereymiş gibi görün ve yönetin; Uzak Masaüstü bilgisayarlarına adres aramadan geçin.
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="Son sürüm" src="https://img.shields.io/github/v/release/knutolof06/ayna-merkezi?label=download&color=5a5be8"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-1683ff">
  <img alt="macOS 13+" src="https://img.shields.io/badge/macOS-13%2B-111827">
  <img alt="Diller" src="https://img.shields.io/badge/languages-6-22c55e">
</p>

<p align="center"><img src="assets/readme/hero.svg" width="100%" alt="Ayna bu bilgisayarı bir Mac'e, başka Windows bilgisayarlarına ve Uzak Masaüstü makinelerine bağlar"></p>

> **Ayna**, Türkçede bildiğimiz *ayna*; Hintçe ve Urducada *āīnā* (आईना) da aynı anlama gelir. Küçücük bir kelime, altı dilimizden ikisinde ortak.

## Ne yapar

| | |
|---|---|
| 🖥️ **Pencerede Mac** | Mac'inizin ekranı Windows'a anlık akar (H.264, 4K'da ise yaklaşık 100 fps için HEVC). Fare, klavye, pano, dosyalar ve ses iki yönlü çalışır. Mac'e uzak masaüstü sunucusu kurulmaz, menü çubuğunda küçük bir yardımcı çalışması yeter. |
| 🗂️ **Derli toplu Uzak Masaüstü** | RDP hesaplarınız: açık olanlar canlı bir noktayla görünür, ağ taraması makineleri sizin yerinize bulur, Wake-on-LAN ile uyandırır. Oturumlar Mac gibi Ayna'nın kendi penceresinde açılır. Her hesap kendi parolasını Windows Kimlik Bilgileri Yöneticisi'nde saklar. |
| 📍 **Görev çubuğunda durur** | Her bağlantı türünün, her monitörde Başlat'ın solunda kendi simgesi var. Açmak için tıklayın, gizlemek için bir daha tıklayın. |
| 🌍 **Altı dil** | English, 中文, हिन्दी, Español, Français, Türkçe. Varsayılan olarak Windows'un dilini seçer. |
| 🔒 **Gizlilik baştan düşünüldü** | Yalnız yerel ağ; bulut yok, hesap yok. Her oturum yeni anahtarlarla açılır (ECDH P-256 + AES-256-GCM); yeni cihazlar iki ekranda da onaylanır. |
| 🔄 **Kendini günceller** | Her sürüm imzalıdır; uygulamalar kendilerini yenilemeden önce imzayı kontrol eder. |

<p align="center"><img src="assets/readme/taskbar.svg" width="100%" alt="Mac simgesine tıklayınca Mac ekranın alt ortasında açılır; Uzak Masaüstü simgesine tıklayınca bilgisayar listesi açılır"></p>

## Başlarken

1. **Windows:** [son sürümden](../../releases/latest) **`AynaMerkezi-Setup.exe`** dosyasını indirip çalıştırın. Yönetici izni gerekmez. *(Kurulum programı kod imzalı olmadığı için SmartScreen uyarı verebilir: Ek bilgi → Yine de çalıştır.)*
2. **Mac:** aynı sürümdeki `AynaAjan.dmg` ile **Ayna**'yı kurun. Sistem Ayarları → Gizlilik ve Güvenlik'te **Ekran Kaydı** ve **Erişilebilirlik** izinlerini verin. Menü çubuğundaki simge Mac'in 9 haneli kodunu gösterir.
3. **Bağlanın:** Windows görev çubuğundaki **Mac** simgesine tıklayın, kodu yazın, **Bağlan**'a basın. İlk seferde iki ekranda da aynı 6 haneli doğrulama kodu çıkar: iki tarafta da onaylayın. Sonrasında birbirlerini kendileri bulurlar.

## Mac penceresi

<details open>
<summary><b>Görmek ve yönetmek</b></summary>

- **Monitörün alt ortasında**, görev çubuğunun hemen üstünde açılır; boyut kaydırıcısını sürükleyin (Mac simgesine sağ tıklayın), pencere yukarı ve iki yana doğru büyür ve **%100'de ekranı doldurur**.
- **Tam ekran** (Ctrl+Alt+F) ve hep üstte duran bir **mini pencere** (Ctrl+Alt+K).
- **Görüntü kalitesi:** Normal (1080p), 2K, 4K ve isteğe bağlı **120 FPS** modu. 4K'da, bu bilgisayar çözebiliyorsa Mac kendiliğinden HEVC'ye geçer (Apple M4, 4K'da saniyede yaklaşık 100 kareye çıkar).
- **Tek imleç:** Windows imleci, Mac imlecinin şeklini hiç gecikmeden alır. Fareyi yakalayan oyunlar (Minecraft ve benzerleri) ham göreli hareketi alır, kamera rahatça döner.
- **Tuşlar Windows'taki gibi:** Ctrl, Command; Alt, Option gibi çalışır. Finder'da Delete Çöp Sepeti'ne taşır, Enter açar, F2 yeniden adlandırır; metinde Home/End ve Ctrl+←/→ beklediğiniz gibi çalışır.
- **Tuşla geçiş** (isteğe bağlı): fare artık yanlışlıkla Mac'e kaymaz. Mac'e geçmek için Right Ctrl'ye bir kez basın, dönmek için bir daha basın (ya da tercihinize göre 5 sn basılı tutun).
- **Birden çok monitör:** tek pencere, her monitörde aynı ekran ya da her monitör ayrı bir Mac ekranı.
</details>

<details>
<summary><b>İki taraf arasında aktarım</b></summary>

- **Pano** iki yönlü: metin, görseller ve kopyalanan dosyalar (bir tarafta Ctrl+C, öbür tarafta Ctrl+V).
- Dosyaları Mac penceresine **sürükleyip bırakın** ya da pencereden Windows'a sürükleyin.
- **Ses:** Mac'in sesi bu bilgisayardan çalar; isterseniz Mac'in kendi hoparlörünü susturabilirsiniz.
- **Mikrofon:** bu bilgisayarın mikrofonunu Mac'e gönderin ([BlackHole](https://github.com/ExistentialAudio/BlackHole) gerekir).
</details>

<details>
<summary><b>Diğerleri</b></summary>

- **Uygulama başlatıcı** (Ctrl+Alt+L): Mac uygulamalarını, komutları ve web adreslerini açın, Mac'teki dosyalarda arayın.
- **Ekran görüntüsü** (Ctrl+Alt+P), **kayıt** (Ctrl+Alt+R), bellekte tutulan **son 30 saniye** (Ctrl+Alt+B).
- **Ekrandan metin** (Ctrl+Alt+C): herhangi bir alanı seçip içindeki metni kopyalayın, internet gerekmez.
- **Pano geçmişi** (Ctrl+Alt+V), **oyun modu** (Ctrl+Alt+O).
- **Güç:** uyutma, uyandırma, kilitleme, yeniden başlatma, kapatma; zamanlı uyku; bu bilgisayarla birlikte kilitlenme ve uyuma.
- **Kendi penceresinde bir Mac uygulaması** (deneysel), Windows'ta Mac bildirimleri (deneysel).
</details>

| Kısayol | İşlev |
|---|---|
| Ctrl+Alt+M | Mac penceresini göster / gizle |
| Ctrl+Alt+F | Tam ekran |
| Ctrl+Alt+K | Mini pencere |
| Ctrl+Alt+P | Ekran görüntüsü |
| Ctrl+Alt+R | Kaydı başlat / durdur |
| Ctrl+Alt+L | Uygulama başlatıcı ve dosya arama |
| Ctrl+Alt+B | Son 30 saniyeyi kaydet |
| Ctrl+Alt+C | Ekrandaki metni kopyala |
| Ctrl+Alt+V | Pano geçmişi |
| Ctrl+Alt+O | Oyun modu |

## Uzak Masaüstü

**Uzak Masaüstü** simgesi RDP makinelerinizin listesini açar.

- Bir hesap **ekleyin**: bilgisayarın adı ya da adresi, kullanıcı adı ve isterseniz parolası. Aynı bilgisayardaki birden çok hesap ayrı kalır: her parola yalnızca o hesap için, Windows Kimlik Bilgileri Yöneticisi'nde saklanır; Ayna'nın ayarlarına, dosyalarına ya da günlüğüne asla yazılmaz.
- **Ağı tarayın:** Ayna yerel ağınızda Uzak Masaüstü bağlantı noktasından yanıt veren makineleri arar ve eklemeyi önerir.
- **Canlı durum:** makine yanıt veriyorsa yeşil, vermiyorsa gri nokta.
- **Uyandırın:** Ayna bir makineyi bir kez açık gördüğünde ağ adresini hatırlar ve onu Wake-on-LAN ile uyandırabilir.
- **Bağlanın:** oturum Ayna'nın kendi penceresinde, Mac penceresi gibi ekranın alt ortasında açılır ve aynı boyut ayarını izler. İmleci sağ üst köşeye götürünce üç yuvarlak düğme belirir: gizle, tam ekran ve kapat. Hesabın simgesine sağ tıklayınca Mac'inkiyle aynı panel açılır: boyut, ses, tam ekran, mini pencere. Windows'un kendi Uzak Masaüstü penceresi yedek olarak durur.

Hedef bilgisayarda Uzak Masaüstü açık olmalıdır (Windows Pro, Enterprise ya da Server).

## Windows'tan Windows'a, Mac'ten Windows'a

Sırada bu var: aynı ağdaki ikinci bir Windows bilgisayar ve Mac'in kendisi de *bu* bilgisayarı bir pencerede açabilecek; tıpkı bugün Windows'un Mac'i açtığı gibi (Windows Home da dahil, izlenen bilgisayarın ekranı kilitlenmeden). Paylaşım siz açana kadar kapalı kalacak ve her yeni cihazın ekranda onaylanması gerekecek.

## Güvenlik

- Yalnız yerel ağınızda çalışır. Sunucu yok, hesap yok, telemetri yok.
- Her oturumda: geçici **ECDH P-256**, **HKDF-SHA256**, her yön için ayrı **AES-256-GCM**.
- İlk eşleştirme iki ekranda 6 haneli bir kodla onaylanır; sonrasında cihazlar kim olduklarını eşleştirme anahtarıyla kanıtlar.
- Güncellemeler: her sürüm, projenin RSA anahtarıyla imzalanmış bir manifest taşır; uygulamalar buna uymayan hiçbir şeyi kabul etmez ve hiçbir zaman daha eski bir sürüm kurmaz.

Protokolün ayrıntıları [`src/mac.rs`](src/mac.rs) ve [`mac-agent/Sources/main.swift`](mac-agent/Sources/main.swift) dosyalarının başında anlatılıyor.

## Diller

Windows: Ayarlar → Dil (English, 中文, हिन्दी, Español, Français, Türkçe). Varsayılan dil Windows'un görüntü dilini izler. Mac yardımcısı macOS'un dilini izler.

Çeviriler [`src/i18n_data.rs`](src/i18n_data.rs) dosyasında; arayüzdeki herhangi bir metnin çevirisi eksikse bir test başarısız olur. Düzeltmelerinizi memnuniyetle bekliyoruz.

## Kendiniz derleyin

```
cargo build --release
copy target\release\iphone-ayna.exe iPhoneAyna.exe
```

- **Windows uygulaması:** Rust + `windows` crate'i. Görüntü, birlikte gelen `bin\uxplay` klasöründeki GStreamer ile çözülür.
- **Mac yardımcısı:** Swift (`mac-agent/`); `build.sh` evrensel (universal) bir uygulama, `.zip` ve `.dmg` üretir.
- **Logo:** `tools/make_icon.py`, `assets/logo.png`, `icon.ico` ve `icon.res` dosyalarını çizer.
- **Kurulum programı:** `installer/AynaMerkezi.iss` (Inno Setup 6).
- **CI:** `main`'e yapılan her push iki uygulamayı derler, kurulum programını test eder, manifest'i imzalar ve `vN` sürümünü yayımlar ([`build.yml`](.github/workflows/build.yml)).

Günlükler: Windows'ta `%TEMP%\iPhoneAyna.log`. Dosya adları ve yollar projenin eski adını taşır; böylece kurulu kopyalar güncellenmeye devam eder.

## Teşekkürler

Görüntü çözme, [leapbtw/uxplay-windows](https://github.com/leapbtw/uxplay-windows) projesindeki GStreamer'ı kullanır (`bin\uxplay` olarak birlikte gelir, sürüm 2.0.0.1736; UxPlay GPL-3.0 lisanslıdır, bkz. `bin\uxplay\LICENSE.rtf`).
