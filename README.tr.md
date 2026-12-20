<p align="center">
  <a href="README.md"><img src="assets/readme/flags/gb.svg" width="30" alt="English" title="English"></a>&nbsp;
  <a href="README.zh.md"><img src="assets/readme/flags/cn.svg" width="30" alt="中文" title="中文"></a>&nbsp;
  <a href="README.hi.md"><img src="assets/readme/flags/in.svg" width="30" alt="हिन्दी" title="हिन्दी"></a>&nbsp;
  <a href="README.es.md"><img src="assets/readme/flags/es.svg" width="30" alt="Español" title="Español"></a>&nbsp;
  <a href="README.fr.md"><img src="assets/readme/flags/fr.svg" width="30" alt="Français" title="Français"></a>&nbsp;
  <a href="README.tr.md"><img src="assets/readme/flags/tr.svg" width="30" alt="Türkçe" title="Türkçe"></a>
</p>

<p align="center"><a href="https://knutolof06.github.io/ayna-merkezi/"><img src="assets/readme/hero.svg" width="100%" alt="Ayna: çizginin üstünde Windows, yansıması Mac"></a></p>

<h1 align="center">Ayna</h1>

<p align="center">
  <b>Masanızdaki her ekran, Windows görev çubuğunda bir tık uzağınızda.</b><br>
  Ağınızdaki bir Mac'i bir pencereymiş gibi görün ve yönetin; Uzak Masaüstü bilgisayarlarına adres aramadan geçin.
</p>

<p align="center">
  <a href="https://knutolof06.github.io/ayna-merkezi/"><b>Web sitesi</b></a> &nbsp;·&nbsp; <a href="https://youtu.be/WSmlyFI1zSM"><b>30 saniyelik film</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaMerkezi-Setup.exe"><b>Windows için indir</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaAjan.dmg"><b>Mac yardımcısı</b></a>
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="Son sürüm" src="https://img.shields.io/github/v/release/knutolof06/ayna-merkezi?label=download&color=ffe8ba&labelColor=0f1517"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-6aaeff?labelColor=0f1517">
  <img alt="macOS 13+" src="https://img.shields.io/badge/macOS-13%2B-ffb169?labelColor=0f1517">
  <img alt="Diller" src="https://img.shields.io/badge/languages-6-d5dedf?labelColor=0f1517">
</p>

> **Ayna**, Türkçede bildiğimiz *ayna*; Hintçe ve Urducada *āīnā* (आईना) da aynı anlama gelir. Küçücük bir kelime, altı dilimizden ikisinde ortak.

<p align="center">
  <a href="https://youtu.be/WSmlyFI1zSM"><img src="assets/readme/film.webp" width="100%" alt="Bir Windows masaüstü: görev çubuğu simgesi Mac'i açar, Windows'ta kopyalanan metin oraya yapıştırılır, bir dosya içine bırakılır"></a><br>
  <a href="https://youtu.be/WSmlyFI1zSM"><b>▶ 30 saniyelik seslendirmeli filmi izleyin</b></a>
</p>

## Ne yapar

| | | |
|---|---|---|
| <img src="assets/readme/simge/mac.svg" width="40" alt=""> | **Pencerede Mac** | Mac'inizin ekranı Windows'a anlık akar (H.264, 4K'da ise yaklaşık 100 fps için HEVC). Fare, klavye, pano, dosyalar ve ses iki yönlü çalışır. Mac'e uzak masaüstü sunucusu kurulmaz, menü çubuğunda küçük bir yardımcı çalışması yeter. |
| <img src="assets/readme/simge/uzak.svg" width="40" alt=""> | **Derli toplu Uzak Masaüstü** | RDP hesaplarınız: açık olanlar canlı bir noktayla görünür, ağ taraması makineleri sizin yerinize bulur, Wake-on-LAN ile uyandırır. Oturumlar Mac gibi Ayna'nın kendi penceresinde açılır. Her hesap kendi parolasını Windows Kimlik Bilgileri Yöneticisi'nde saklar. |
| <img src="assets/readme/simge/cubuk.svg" width="40" alt=""> | **Görev çubuğunda durur** | Her bağlantı türünün, her monitörde Başlat'ın solunda kendi simgesi var. Açmak için tıklayın, gizlemek için bir daha tıklayın. |
| <img src="assets/readme/simge/dil.svg" width="40" alt=""> | **Altı dil** | English, 中文, हिन्दी, Español, Français, Türkçe. Varsayılan olarak Windows'un dilini seçer. |
| <img src="assets/readme/simge/sir.svg" width="40" alt=""> | **Gizlilik baştan düşünüldü** | Yalnız yerel ağ; bulut yok, hesap yok. Her oturum yeni anahtarlarla açılır (ECDH P-256 + AES-256-GCM); yeni cihazlar iki ekranda da onaylanır. |
| <img src="assets/readme/simge/yeni.svg" width="40" alt=""> | **Kendini günceller** | Her sürüm imzalıdır; uygulamalar kendilerini yenilemeden önce imzayı kontrol eder. |

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Başlarken

1. **Windows:** [son sürümden](../../releases/latest) **`AynaMerkezi-Setup.exe`** dosyasını indirip çalıştırın. Yönetici izni gerekmez. *(Kurulum programı kod imzalı olmadığı için SmartScreen uyarı verebilir: Ek bilgi → Yine de çalıştır.)*
2. **Mac:** aynı sürümdeki `AynaAjan.dmg` ile **Ayna**'yı kurun. Sistem Ayarları → Gizlilik ve Güvenlik'te **Ekran Kaydı** ve **Erişilebilirlik** izinlerini verin. Menü çubuğundaki simge Mac'in 9 haneli kodunu gösterir.
3. **Bağlanın:** Windows görev çubuğundaki **Mac** simgesine tıklayın, kodu yazın, **Bağlan**'a basın. İlk seferde iki ekranda da aynı 6 haneli doğrulama kodu çıkar: iki tarafta da onaylayın. Sonrasında birbirlerini kendileri bulurlar.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Mac penceresi

<details open>
<summary><b>Görmek ve yönetmek</b></summary>

- Yalnız **Bağlan**'a bastığınızda bağlanır. Açılışta ve pencereyi her açtığınızda bağlansın isterseniz Özellikler'den *Mac'e kendiliğinden bağlan*'ı açın.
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

- **Birden çok bilgisayar:** Mac'e aynı anda dört bilgisayar bağlanabilir. Hepsi aynı ekranı görür, fare ve klavyeyi paylaşır; ek Mac ekranlarını bir anda bir bilgisayar kullanır.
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

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Uzak Masaüstü

**Uzak Masaüstü** simgesi RDP makinelerinizin listesini açar.

- Bir hesap **ekleyin**: bilgisayarın adı ya da adresi, kullanıcı adı ve isterseniz parolası. Aynı bilgisayardaki birden çok hesap ayrı kalır: her parola yalnızca o hesap için, Windows Kimlik Bilgileri Yöneticisi'nde saklanır; Ayna'nın ayarlarına, dosyalarına ya da günlüğüne asla yazılmaz.
- **Ağı tarayın:** Ayna yerel ağınızda Uzak Masaüstü bağlantı noktasından yanıt veren makineleri arar ve eklemeyi önerir.
- **Canlı durum:** makine yanıt veriyorsa yeşil, vermiyorsa gri nokta.
- **Uyandırın:** Ayna bir makineyi bir kez açık gördüğünde ağ adresini hatırlar ve onu Wake-on-LAN ile uyandırabilir.
- **Bağlanın:** oturum Ayna'nın kendi penceresinde, Mac penceresi gibi ekranın alt ortasında açılır ve aynı boyut ayarını izler. Üç yuvarlak düğme (gizle, tam ekran, kapat) pencerenin sağ üst köşesinin hemen dışında görünmeden durur: imleç yaklaşınca üzerlerine ışık tutulmuş gibi belirirler. Tam ekranda içeride belirirler. Hesabın simgesine sağ tıklayınca Mac'inkiyle aynı panel açılır: boyut, ses, tam ekran, mini pencere. Windows'un kendi Uzak Masaüstü penceresi yedek olarak durur.
- **Görüntü sizin istediğiniz gibi:** aynı panelde *Görüntü ve özellikler* var: pencereye uy ya da 4K'ya kadar sabit çözünürlük, ölçek, renk derinliği, bağlantı hızı, sesin çalacağı yer, mikrofon ve pano. Birden çok monitörde aynı ekranı her birinde çoğaltın ya da uzak masaüstünü hepsine yayın.
- **Dosyalar:** pencereye bıraktığınız dosyaları Ayna, oraya tıklayıp Ctrl+V'ye basarak bıraktığınız yere yapıştırır. Dosya getirmek için onu pencerenin yanında beliren kapıdan geçirip istediğiniz klasöre bırakın ya da orada Ctrl+C, burada Ctrl+V'ye basın.
- **Ekran görüntüsü, kayıt ve son 30 saniye**, tam ekran ve mini pencere: Mac'teki Ctrl+Alt kısayollarıyla, öndeki ekrana uygulanır.
- **Geçiş tuşu:** her Uzak Masaüstü ya da Windows ekranına kendi tuşunu verin. Basana kadar fare bu bilgisayarda kalır, aynı tuş geri getirir.

Hedef bilgisayarda Uzak Masaüstü açık olmalıdır (Windows Pro, Enterprise ya da Server).

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Windows'tan Windows'a

Aynı ağdaki başka bir Windows bilgisayarı Mac'i açtığınız gibi açın. Windows Home da olur; baktığınız bilgisayarın ekranı açık kalır.

- **Paylaşın:** o bilgisayarda *Ayarlar → Paylaşım*'ı açın (varsayılan kapalı) ve 9 haneli kodu okuyun.
- **Bağlanın:** burada *Ayarlar → Bilgisayarlar*'a ekleyin. Kendi görev çubuğu simgesi, penceresi, boyutu ve mini penceresi olur. Birden çok monitörü varsa pencerenin üstündeki numaralı ekran düğmesi sıradakine geçer. Paylaşan bilgisayarın takılı ama kapalı monitörleri siz bağlıyken devre dışı kalır, hiçbir pencere göremediğiniz bir ekranda kaybolmaz; sonra eski düzen geri gelir (Ayarlar'dan kapatılabilir). Bazı monitörler kapalıyken de açık olduğunu bildirir: numaralı düğmenin yanındaki düğme yalnız baktığınız ekranı bırakır, bir daha basınca ötekileri geri getirir.
- **Karar sizde:** yeni cihazda iki ekranda aynı 6 haneli kod görünür. Sonrasında paylaşılan bilgisayar her seferinde sorar; *Bu cihaza güven*'i işaretlerseniz sormaz.
- **Her zaman görünür:** biri izlerken üstte kim olduğunu yazan küçük bir gösterge, saatin yanında da bağlantıyı bitiren bir simge durur. Gösterge yoksa bağlantı da yok.
- **İstediğiniz an kilitleyin:** paylaşılan bilgisayar kilitlenince ya da yönetici izni penceresi açılınca görüntü ve girdi durur; izleyene nedeni yazılır.
- **Ses, pano ve dosyalar:** o bilgisayarın sesi burada çalar, metin ve resim iki yönde kopyalanır; bıraktığınız dosyalar imlecin altındaki Gezgin klasörüne (yoksa masaüstüne ya da İndirilenler'e) gider. Dosya getirmek için pencereden dışarı sürükleyin ya da orada Ctrl+C, burada Ctrl+V'ye basın. Gelen dosya açılmaz, var olanın üstüne yazılmaz; paylaşan bilgisayar bunu kapatabilir.

Mac'ten bir Windows bilgisayarı açmak planda.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Her şey tek pencerede

<p align="center"><img src="assets/readme/ayarlar.png" width="860" alt="Ayna penceresi: aynanın bir yüzünde bu bilgisayar, öbür yüzünde Mac"></p>

- **Genel bakış:** aynanın bir yüzünde bu bilgisayar, öbür yüzünde Mac. Bağlıyken aradaki çizgi yanar; bilgisayarlarınız hemen altında, bir tık ötede.
- **Sahneler:** *Çalışma*, *Akıcı*, *Sunum* ve *Sessiz* birkaç ayarı birden değiştirir. Aynısına yeniden tıklayınca kendi ayarlarınız geri gelir. Hiçbir sahne mikrofonu, bildirimleri ya da özel bir şeyi açmaz.
- **Yazmanız yeter:** pencerede yazmaya başlayınca ayarlar, araçlar ve bilgisayarlar aranır; Enter ilk sonucu seçer, bir daha basınca çalıştırır. Tab, Enter ve Ctrl+1–7 her yerde işler.
- **Kısayollar** bir klavyenin üstünde: aydınlık tuşlar Ctrl+Alt ile çalışır, tıklayabilirsiniz de.
- **Koyu, açık** ya da Windows gibi.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Güvenlik

- Yalnız yerel ağınızda çalışır. Sunucu yok, hesap yok, telemetri yok.
- Her oturumda: geçici **ECDH P-256**, **HKDF-SHA256**, her yön için ayrı **AES-256-GCM**.
- İlk eşleştirme iki ekranda 6 haneli bir kodla onaylanır; sonrasında cihazlar kim olduklarını eşleştirme anahtarıyla kanıtlar.
- Güncellemeler: her sürüm, projenin RSA anahtarıyla imzalanmış bir manifest taşır; uygulamalar buna uymayan hiçbir şeyi kabul etmez ve hiçbir zaman daha eski bir sürüm kurmaz.

Protokolün ayrıntıları [`src/mac.rs`](src/mac.rs) ve [`mac-agent/Sources/main.swift`](mac-agent/Sources/main.swift) dosyalarının başında anlatılıyor.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Diller

Windows: Ayarlar → Genel → Dil (English, 中文, हिन्दी, Español, Français, Türkçe). Varsayılan dil Windows'un görüntü dilini izler. Mac yardımcısı macOS'un dilini izler.

Çeviriler [`src/i18n_data.rs`](src/i18n_data.rs) dosyasında; arayüzdeki herhangi bir metnin çevirisi eksikse bir test başarısız olur. Düzeltmelerinizi memnuniyetle bekliyoruz.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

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

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Teşekkürler

Görüntü çözme, [leapbtw/uxplay-windows](https://github.com/leapbtw/uxplay-windows) projesindeki GStreamer'ı kullanır (`bin\uxplay` olarak birlikte gelir, sürüm 2.0.0.1736; UxPlay GPL-3.0 lisanslıdır, bkz. `bin\uxplay\LICENSE.rtf`).
