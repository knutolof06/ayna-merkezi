# Ekran Eşitliği — Plan

**Başlangıç:** 2026-12-16 (v48 yayında)
**Durum:** tamamlandı — Faz 0–5 v49 ile yayında (1c23bd8, 2026-12-19); kullanıcının elle denemesi bekleniyor.

Fikir: Mac, RDP ve Windows ekranları üç ayrı uygulama gibi değil, **aynı çerçevenin üç kanalı** gibi davransın.
Ortak bir "ekran çerçevesi" katmanı (`src/frame.rs`) kurulur; köşe düğmeleri, sağ tık paneli, boyut, mini
pencere, tam ekran, geçiş tuşu ve kayıt araçları bir kez yazılır, her tür yalnız kendi "kanalını"
(görüntü kaynağı + girdi hedefi) bağlar. Böylece "bire bir aynı" istek kopya kodla değil yapıyla sağlanır.

## İstekler (kullanıcının sözleriyle, kısaltılmış)
1. Windows→Windows: her seferinde "İzin ver" kalsın, ama **güven** seçeneğiyle o cihaz için sormayı kapatmak mümkün olsun.
2. Bağlanılan Windows'ta üstteki "Güveni kaldır / Bağlantıyı kes" şeridi kalksın; **bildirim alanında (saat yanı)
   simge** çıksın, bağlantı oradan sonlandırılsın.
3. RDP ve Windows ekranlarında ikon sağ tıkı **Mac'inkiyle bire bir aynı** panel: tam ekran, mini pencere, ayarlar,
   çık, boyutlandırma, ses… RDP'de ek olarak **Hesap ekle**.
4. RDP'ye Mac gibi **çözünürlük ayarı**. Hata: gizlenen RDP ekranı ikona yeniden tıklanınca geri geliyor ama **ekran yenileniyor**.
5. RDP ve Windows ekranlarına Mac'teki özellikler — **uyku/kapanma gibi güç ayarları hariç**; özellikle geçiş tuşu.
6. Eklenen ikonlarda **renk olmasın**; sağ alt köşede **küçük bir harf**.
7. Her ekranın üst köşesinde **gizli, üzerine gelince açılan** "alta al" ve "kapat" düğmeleri.
8. Mac ekranındaki gibi **dosya sürükle-bırak** RDP ve Windows ekranlarına da gelsin.

## Fazlar (sıra: önce görünür ve ucuz olanlar, sonra protokol işleri)

### Faz 0 — Doğrulama (kod yok, yarım gün)
- Bugün Windows→Windows'ta eşleşmiş cihaz neden her seferinde soruluyor? Beklenen: OK SAME, soru yok. Şüpheliler:
  (a) "Bağlantıyı kes" sonrası 10 dk yeniden onay kuralı, (b) istemci anahtarı farklı kayıtta (PcAnahtari) tutuluyor,
  (c) kod değişince anahtar siliniyor. Günlükten (`ayna.log`) bakılır, kullanıcıya bir deneme yaptırılır.
- RDP yenilenme nedeni: `rdpview::open` → `show(hwnd)` pencereyi yeniden yerleştiriyor; boyut değişirse denetim
  masaüstü boyutunu güncelliyor (yeniden çizim / kısa yeniden bağlanma). `WM_SIZE` ve
  `UpdateSessionDisplaySettings` çağrıları günlüğe yazılarak doğrulanır.
- **Köşe katmanı prototipi (RDP):** mstscax kendi alt pencerelerini açar; üst pencereye çizilen düğme onların altında
  kalır ve fare olayı üst pencereye gelmez. Yarım saatlik prototip: RDP penceresine ait (owned) ayrı bir
  `WS_POPUP | WS_EX_LAYERED | WS_EX_NOACTIVATE` katman + 50 ms imleç yoklaması (`GetCursorPos`). Pencere kipinde,
  tam ekranda ve RDP odaktayken belirip tıklanabildiği **kullanıcının elle denemesiyle** doğrulanır (yapay fare testi yok).
- RDP klavye kancası sırası: `KeyboardHookMode` değeri ve control.rs'in düşük düzey kancasının RDP odaktayken tuşu
  önce görüp görmediği günlükle ölçülür (Faz 5a geçiş tuşu buna bağlı).

**Sonuçlar (2026-12-19):**
- Her seferinde soru: kodda iki neden var — yerel "Bağlantıyı kes"ten sonra 10 dk askı (`SUSPENDED`) ve IP değişince
  yeniden onay (`k.ip == ip`). Bu bilgisayarın günlüğünde paylaşım satırı yok, hangisinin yaşandığı ölçülemedi.
  İkisi de Faz 4'teki güven politikasıyla ele alınır.
- RDP yenilenmesi: `place()` gizli pencereyi önce 100×100 yapıyordu → WM_SIZE → `UpdateSessionDisplaySettings`.
- Köşe katmanı: RDP'nin eski şeridi zaten owned popup + imleç yoklamasıydı; pencere kipinde yöntem kanıtlı. Denetimin
  kendi tam ekranında (ayrı üst pencere) elle deneme bekliyor.
- `KeyboardHookMode` ölçüldü: varsayılan 2 (yalnız tam ekranda uzağa) → mini/pencere kipi için ek iş yok. control.rs
  kancasının tam ekrandaki sırası Faz 5a'da ölçülecek.

### Faz 1 — Hızlı kazançlar (6, 4-hata, 7) → bir sürüm
- **İkon harfi (6):** RDP/Windows ikonlarındaki renkli nokta kalkar. Sağ altta küçük, yuvarlak köşeli bir rozet içinde
  hesabın adının **ilk harfi** (büyük harf; Türkçe İ/I doğru). Çakışma kuralı, sırayla: (1) ilk harf tekse yalnız o;
  (2) çakışıyorsa ilk harf + addaki son rakam (`Sunucu-1`→`S1`, `Sunucu-2`→`S2`); (3) rakam yoksa ilk harf + sıra
  (`İ1`, `İ2`). Ayarlar'daki hesap satırından 1–2 karakterlik **özel etiket** de verilebilir (kural yerine geçer).
  Rozet tema renginde, kontrastı açık/koyu temada denetlenir; %100, %125, %150 DPI'da piksel hizası test edilir
  (ikonlar sistem 16×16 simgesi değil, görev çubuğu boyunda kendi çizdiğimiz pencereler). Mac ikonu değişmez.
- **RDP yenilenme hatası (4):** gizli pencere yeniden gösterilirken boyut/konum değişmiyorsa `SetWindowPos` yapılmaz,
  `SW_SHOWNA` ile gösterilir; denetimin masaüstü boyutu yalnız gerçekten değişince güncellenir (aynı boyutta çağrı yok,
  300 ms debounce). Bağlantı kopuksa yeniden bağlanma aynen kalır.
- **Köşe düğmeleri (7) — `frame.rs`'in ilk parçası:** pencerenin sağ üst köşesinde görünmez 48×24 px alan; imleç
  gelince yumuşakça beliren iki yuvarlak düğme: **–** (alta al = gizle, ikon görev çubuğunda kalır) ve **×** (kapat =
  bağlantıyı kes ve gizle). Tam ekranda da çalışır; 1,5 sn hareketsizlikte kaybolur. Uzak tarafa giden fare olayları
  bu alanda yutulur (uzak ekranın kendi kapat düğmesine yanlışlıkla basılmasın diye köşeden 2 px içeride, kısa gecikmeli).
  Mac, RDP ve Windows pencerelerinin üçünde aynı kod. **Uygulama biçimi:** düğmeler pencereye çizilmez; ekran
  penceresine ait (owned) ayrı katman penceresidir (`WS_POPUP | WS_EX_LAYERED | WS_EX_NOACTIVATE`; owned olduğu için
  sahibinin üstünde durur, `WS_EX_TOPMOST` gerekmez ve başka uygulamaların üstüne çıkmaz). Belirme 50 ms imleç
  yoklamasıyla (düşük düzey fare kancası gerekmez). Faz 0 prototipi geçmeden RDP'ye uygulanmaz.
- Windows izleyicisinin (pcview) üst şeridi bu düğmelere taşınır; RDP'nin üst şeridi de.

**Uygulanan sayılar:** duyarlı köşe 150×36, düğmeler köşenin 38 birim altında, 120 ms durunca belirir, ayrılınca
900 ms sonra kaybolur; tam ekran düğmesi eklendi (kalkan şeritte vardı). Fare yutulmaz: düğmeler uzaktaki × ile çakışmaz.

### Faz 2 — Ortak sağ tık paneli (3) → bir sürüm
- **Uygulandı:** `src/panel.rs` (üç ekranın ortak paneli; bilgi ve işi ekranın modülü verir: `panel_info`/`panel_act`),
  `src/account.rs` (hesap başına harf ve boyut; `rekey`/`forget` tek yerde). Çizim ilkeleri `gfx.rs`'e TAŞINMADI:
  yalnız düzen, on dosya değişirdi. RDP sesi süreçteki tüm denetimlerin ortak oturumu → susturma bütün RDP
  hesaplarında birlikte (`RdpSessiz`); Mac sesi kendi oturum GUID'inde, ölçüldü. RDP mini: uzak çözünürlük değişmez.
  Bilinen küçük: kapalı ekranı panelden doğrudan mini açınca pencere bir an büyük görünür.
- `macview`'daki boyut paneli (`SizerButton`: ses, bağlantı, tam ekran, mini, ekran ekle, ayarlar, çık + boyut kaydırıcı)
  `frame.rs`'e taşınır ve **cihazdan bağımsız** olur: panel bir "kanal" arabirimine bakar
  (`connected()`, `toggle_connection()`, `speaker()`, `set_size()`, `look(Full|Mini|Window)`, `extra_items()`).
- Mac: davranış bit bit aynı kalır (gerileme testi).
- RDP: ek madde **Hesap ekle** (giriş ekranını açar). **Ses düğmesi** RDP ayarını değiştirmez (`AudioRedirectionMode`
  yalnız bağlanmadan önce ayarlanabilir): bağlıyken yerel ses oturumunu susturur (Core Audio `ISimpleAudioVolume`).
  RDP sesi denetim Ayna sürecinde çaldığı için Mac sesi ayrı bir ses oturumuna alınır (audio.rs akışı kendi oturum
  GUID'iyle açılır); böylece RDP susturulunca Mac sesi etkilenmez. "Sesi uzakta çal / burada çal" seçimi ayrı bir
  ayardır ve **bir sonraki bağlantıda** uygulanır (panelde bunu söyleyen not).
- Windows: ses = Faz 4'teki ses akışı gelene dek gri ve "yakında" ipucu.
- **Mini pencere** RDP ve Windows için yeni: köşede, her zaman üstte, küçük ve etkileşimli (Mac'teki gibi).
  RDP mini ve pencere kipinde `KeyboardHookMode = 0` (Alt+Tab, Win, Ctrl+Alt yerelde kalır); yalnız tam ekranda
  uzak tarafa verilir — mini pencereye yanlışlıkla tıklayan kullanıcı yerel kısayollarını ve geçiş tuşunu kaybetmez.
  Kanca modu bağlantı sırasında değiştirilemiyorsa kip değişiminde değil bağlanırken pencere kipine göre ayarlanır
  ve tam ekranda Ayna kendi kancasıyla Alt+Tab/Win'i uzak tarafa iletir (Faz 0 ölçümüne göre seçilir).
- Panelin "boyut" kaydırıcısı her hesap için ayrı saklanır (`EkranBoyutu{tür}{anahtar}`).

### Faz 3 — RDP çözünürlüğü (4) → bir sürüm
- Hesap başına seçim (sağ tık paneli ve Ayarlar'daki hesap satırı ⋯ menüsü):
  **Pencereye uy (dinamik)** — varsayılan; pencere boyutlanınca uzak masaüstü de boyutlanır (IMsRdpClient9
  `UpdateSessionDisplaySettings`) — ya da sabit: 1280×720, 1600×900, 1920×1080, 2560×1440, 3840×2160; ayrıca
  **Ölçek** (%100/%125/%150/%200, uzak taraftaki DPI) ve **Renk derinliği** (32/24/16 bit, yavaş ağ için).
- Sabit çözünürlükte pencere orana uyar, akıllı ölçekleme (SmartSizing) açılır.
- **Geri düşüş:** `UpdateSessionDisplaySettings` eski sunucularda (Windows 7 / 2008 R2), grup ilkesiyle kapalıyken ya
  da oturum kilit ekranındayken hata verir → sessizce SmartSizing'e (istemci tarafı ölçekleme) geçilir ve o hesap için
  "dinamik desteklenmiyor" hatırlanır (her boyutlamada yeniden denenmez). **Ölçek** ve **renk derinliği** canlı
  uygulanmaz: değişince "yeniden bağlanınca geçerli" denir (bazı sunucularda ölçek değişimi oturumu sıfırlar).
- Mac'teki "Görüntü kalitesi" satırının RDP karşılığı: **Bağlantı türü** (LAN / geniş bant / otomatik) — duvar kâğıdı,
  yazı yumuşatma, pencere sürükleme görselleri buna göre.

### Faz 4 — Paylaşılan Windows: güven ve bildirim alanı (1, 2) → KRİTİK ALAN
Onay kapısını değiştirir ⇒ uygulamadan önce **karar konseyi** (decision-council), sonra tam inceleme + güvenlik adımı.
- **Güven seçeneği (1):** onay penceresine kutucuk: **"Bu cihaza güven, bir daha sorma"** (varsayılan işaretsiz).
  İşaretliyse o cihaz bundan sonra sorusuz bağlanır; işaretsizse her bağlantıda yeniden sorulur (eşleşme anahtarı yine
  saklanır, yalnız onay politikası "her seferinde sor" olur). Ayarlar → "Bu bilgisayarı paylaş" kartındaki güvenilen
  cihaz satırında aynı anahtar: **Sorusuz / Her seferinde sor**, ayrıca **Unut**.
- **Şerit yerine bildirim alanı simgesi (2):** bağlantı açıkken saat yanında Ayna simgesi (canlı bir "yayında" noktasıyla).
  Sol tık: küçük kart — "<cihaz> bu bilgisayarı görüyor · 12 dk", düğmeler **Bağlantıyı kes**, **Güveni kaldır**,
  **Paylaşımı kapat**. Sağ tık: aynı maddeler menüde.
  Bağlantı açılınca bir kez Windows bildirimi ("<cihaz> bağlandı — saat yanındaki simgeden kesebilirsiniz").
- Güvenlik dengesi: şerit, karşı tarafın görmediği görünür bir uyarıydı ve "şerit yoksa oturum yok" kuralı vardı.
  Yeni kural: **simge eklenemezse oturum açılmaz** (Shell_NotifyIcon başarısızsa OFF) + açılış bildirimi zorunlu.
  **Dış inceleme düzeltmesi:** Windows 10/11 yeni bildirim alanı simgelerini varsayılan olarak `^` taşma menüsüne
  gizler; Rahatsız Etmeyin / odak / tam ekran uygulama açılış bildirimini bastırır. `Shell_NotifyIcon` yine başarılı
  döner → "simge eklendi" görünür bir uyarı garantisi DEĞİLDİR. Bu yüzden tek başına yetmez; şeridin yerine
  **küçük, düğmesiz, kalıcı bir gösterge** gerekir (konseyin birinci maddesi). Önerilen biçim: ekranın üst ortasında
  ince bir hap ("● <cihaz> görüyor"), yakalamaya girmez (`WDA_EXCLUDEFROMCAPTURE`), tıklamayı geçirir, üzerine
  gelince saydamlaşır; tıklayınca bildirim alanı kartını açar. Alternatif: ekran kenarında 2 px renkli çerçeve.
  "Gösterge yoksa oturum yok" kuralı korunur. (Simgeyi taşma menüsünden zorla çıkarmak için kayıt defterine yazmak
  — `NotifyIconSettings\IsPromoted` — kullanıcının sistem ayarını değiştirir; yapılmaz.)
- **Explorer ve oturum geçişleri:** `TaskbarCreated` iletisi dinlenir; explorer.exe yeniden başlayınca simge yeniden
  eklenir (bu arada gösterge hap zaten görünür olduğundan oturum düşürülmez). `WTSRegisterSessionNotification` ile
  kilit (Win+L), kilit açma, oturum değişimi ve güvenli masaüstü (UAC) ayırt edilir: kilitliyken yakalama zaten
  durur (DXGI erişimi kaybolur) → izleyene "Ekran kilitli" gösterilir, bağlantı **düşürülmez**, kilit açılınca sürer.
  Gerçek hata (simge + gösterge ikisi de kurulamıyor, kilit yokken) → oturum kapanır.
- UAC ve yönetici pencereleri: Ayna yönetici olarak çalışmadığı için uzaktan gelen girdi yönetici pencerelerine
  ulaşmaz (UIPI); izleyene bir kez "Bu pencere yönetici izniyle çalışıyor, buradan kontrol edilemez" ipucu.

### Faz 5 — Özellik eşitliği (5) → iki sürüm (5a RDP, 5b Windows)
Mac'teki özellikler (features.rs) ve RDP/Windows'a gelişi. **Gelmeyenler:** uyku, uyandırma, kilitleme, yeniden başlatma,
kapatma, birlikte uyu/kilitle, gece uyut, açıkken uyumasın, kapanınca uyusun.

| Özellik | RDP (5a) | Windows (5b) |
|---|---|---|
| Ekrana tuşla geçiş (geçiş tuşu) + "dönerken 5 sn say" | var — her ekran için ayrı tuş | var — her ekran için ayrı tuş |
| Ctrl+Alt kısayolları (pencere, tam ekran, mini, görüntü, kayıt…) | odaktaki/son kullanılan ekrana uygulanır | aynı |
| Ekran görüntüsü, kayıt, son 30 saniye | görüntü: `PrintWindow(PW_RENDERFULLCONTENT)`; kayıt ve son 30 sn: WGC, sarı kenarlık `IsBorderRequired=false` ile (destekleyen Windows'ta; eskide kenarlık görünür, belirtilir). Pencere gizliyken/alttayken tampon **duraklar** (RDP gizliyken çizim yapmaz); mini pencerede küçük boyutta yakalar, kayıt boyutu sabit tutulup ölçeklenir | gelen görüntü akışından (Mac yolu gibi) |
| Ses bu bilgisayarda / uzak hoparlörü sustur | yerel susturma canlı (Core Audio); "uzakta çal / burada çal" bir sonraki bağlantıda | yeni: pchost'ta WASAPI loopback → AAC/Opus akışı |
| Pano paylaşımı (metin, resim) | RDP pano yönlendirmesi | yeni: Mac'in pano iletileri (MSG_CLIP_*) pchost'a |
| Dosya kopyala/yapıştır | RDP sürücü/pano yönlendirmesi | yeni: Mac'in dosya iletileri (MSG_PUT_*) |
| Tam ekranda FPS göstergesi | yok (denetim vermiyor) | var |
| 120 FPS | yok | var (pccapture zaten destekliyor) |
| Mikrofonu aktar | RDP mikrofon yönlendirmesi | sonra (ayrı iş) |
| Dosya sürükle-bırak (8) — içeri | uzak ekrandaki klasör bilinemez (denetim uzak pencere ağacını vermez) → dosyalar RDP pano yönlendirmesiyle **uzak panoya** konur, bildirim: "Uzak tarafta istediğiniz klasörde Ctrl+V". Ctrl+V otomatik gönderilmez (yanlış uygulamaya yapışabilir) | dosyayı pencereye bırak → Mac'in dosya iletileri (MSG_PUT_*) ile pchost'a; pchost bırakılan noktada `WindowFromPoint` → kök pencere bir Gezgin penceresi **ve** en üstteyse (`IShellWindows` ile yolu bulunur) oraya, masaüstü görünürse Masaüstü'ne, aksi hâlde İndirilenler'e yazar; ilerleme çubuğu Mac'teki gibi |
| Dosya sürükle-bırak (8) — dışarı | denetim izin vermiyor: yerine uzaktaki dosyayı Ctrl+C, burada Ctrl+V | uzakta sürüklenen dosya pencereden çıkınca buraya bırakılır (Mac'in MSG_DRAG_LIST yolu, dragout.rs yeniden kullanılır) |
| Pano geçmişi, ekrandan yazı al, başlatıcı | zaten genel — tüm ekranlarda çalışır | aynı |

- Özellikler penceresi sekmeli olur: **Mac · <RDP hesapları> · <Windows bilgisayarlar>**; her sekmede yalnız o türün
  desteklediği anahtarlar; ayarlar hesap/bilgisayar başına saklanır.
- Sürükle-bırak: Windows tarafında pchost yeni bir sınır kazanır (gelen dosya yalnız onaylı oturumda, boyut/ad
  denetimi, yol kaçışı yok, hedef klasör kullanıcının kendi klasörleri) → Faz 5b güvenlik incelemesine girer.
  Test: yalnız birim ve 127.0.0.1 döngü testleri; kullanıcının masaüstünde yapay sürükleme testi YAPILMAZ.
- Geçiş tuşu: control.rs bugün tek hedef (Mac) biliyor → hedef listesi; bir tuş = bir ekran; çakışma Ayarlar'da uyarılır.

### Faz 3–5 uygulama notları
- Faz 3: `rdpopts.rs` (hesap başına seçenekler), `menu.rs`. Özellikler sekmeli pencere DEĞİL: sağ tık panelindeki
  "Görüntü ve özellikler…" menüsü (RDP ve Windows). Renk/hız/ses/mikrofon/pano yeniden bağlanınca.
- Faz 4: `pcnotice.rs` (hap + simge + kart). Konsey atlandı: kararların hepsini kullanıcı vermişti. Eski kayıtlar
  "her seferinde sor" okunur; sorusuz cihazda IP'ye bakılmaz. Uzaktan üretilen tıklama izin veremez.
- Faz 5a: `keyswitch.rs` (RegisterHotKey + perde; Mac'in `control.rs`'inden ayrı), `screens.rs`, `wincap.rs` (WGC; kayıtlar
  sessiz). RDP'ye bırakılan dosya uzak panoya.
- Faz 5b: `pcshare/pcaudio/pcfiles.rs`, `mac/pc.rs`. Dışarı sürükleme YOK (başka uygulamanın sürüklemesi kanca olmadan
  okunamaz) → uzakta Ctrl+C, burada Ctrl+V.
- Kalan: Windows kayıtlarında ses, Windows'a mikrofon, Mac→Windows istemcisi.

## Riskler
- Faz 2 Mac panelini taşır: Mac'te gerileme riski en yüksek yer. Mac yolu için önce davranış testleri, sonra taşıma.
- Faz 4 onay kapısı ve kullanıcı görünürlüğü değişir: konsey + güvenlik incelemesi şart.
- Faz 5b protokol ekler (ses, pano, dosya Windows sunucusunda): eski sürümle uyum — yeni iletiler özellik bitiyle anlaşılır.
- Mini pencere ve köşe düğmeleri tam ekranda oyun/uygulama ile çakışabilir; Mac'teki "oyun kipi" kuralları uygulanır.
- RDP ActiveX kısıtları (alt pencereler, bağlanınca değişmeyen ayarlar, eski sunucular) her RDP maddesinde Faz 0
  ölçümüne bağlı; ölçüm planı bozarsa madde daraltılır, kullanıcıya söylenir.

## Dış inceleme (2026-12-16) — değerlendirme
Kabul edildi ve yukarıya işlendi: RDP sürükle-bırakta hedef klasör bilinemez; köşe düğmeleri ayrı katman penceresi
olmalı; bildirim alanı simgesi gizlenebilir ve bildirim bastırılabilir → kalıcı gösterge şart; RDP ses yönlendirmesi
bağlıyken değişmez; `UpdateSessionDisplaySettings` geri düşüşü; `TaskbarCreated` + kilit ekranı ayrımı; RDP klavye
kancası ve mini pencere; üçüncü hesapta harf çakışması; WGC'nin gizli pencerede durması ve sarı kenarlık.
Düzeltilerek kabul edildi: (a) `WS_EX_TOPMOST` gereksiz — owned popup sahibinin üstünde kalır, topmost başka
uygulamaların da üstüne çıkardı; (b) imleç takibi için `WH_MOUSE_LL` gerekmez, 50 ms yoklama yeter ve daha ucuz;
(c) "16×16 simgede 2 harf okunmaz" kaygısı bu ikonlar için geçerli değil (görev çubuğu boyunda kendi pencerelerimiz),
yine de DPI testleri eklendi.

## Açık Sorular (yanıtlandı 2026-12-16)
- [x] İkon harfi: hesabın adının ilk harfi.
- [x] Geçiş tuşu RDP/Windows'a gelsin.
- [x] Köşedeki ×: bağlantıyı kesip gizler.
- [x] Şerit kalkınca bağlantı açılışında bir kez Windows bildirimi: evet.
- [x] Güven kutusu varsayılan işaretsiz.
- [x] Şerit yerine üst ortada küçük, düğmesiz kalıcı gösterge: evet (kullanıcı 2026-12-16).

## Karar Geçmişi
- 2026-12-16: Kullanıcı yedi maddeyi verdi; "yaratıcı şekilde planla ama hemen yapma".
- 2026-12-16: Kullanıcı kalıcı göstergeyi kabul etti: büyük şerit kalkar, üst ortada ince hap + bildirim alanı simgesi.
- 2026-12-16: Dış teknik inceleme değerlendirildi, plana işlendi (bkz. "Dış inceleme").
- 2026-12-16: Açık soruların beşi de önerildiği gibi yanıtlandı (harf = ad ilk harfi). 8. madde eklendi: dosya sürükle-bırak RDP/Windows'a (Faz 5).

## v49 sonrası (2026-12-19)
- Kullanıcı: "Kimlik bilgileriniz çalışmadı" penceresi sürekli çıkıyor (rds1). Neden: Ayna reddedilen kayıtlı parolayı her
  bağlantıda yeniden gönderiyordu. Artık OnDisconnected nedeni okunur, hesap `RdpParolaRet` ile işaretlenir, Ayna'nın formu
  parolayı sorar, Windows'un penceresi kayıtlı parola varken kapalıdır (NonScriptable5, vtable 63).
- Kullanıcı: "RDP için ekran çoğaltma". İki kip: Çoğalt (`mirror.rs`, DWM küçük resmi) ve Genişlet (UseMultimon, vtable 53).
  Kullanıcının 3 monitörü var.

## v50 sonrası (2026-12-19)
- Kullanıcı: "Köşe düğmeleri ekranın dışında olsun, gizli, yakınına gelince görünsün, üzerine ışık tutulur gibi"
  (`frame.rs`: yer `place`, ışık `glow`/`render`). Dışarıda yer yoksa ya da imleç pencerede tutuluyorsa içeride.
- "Genişlet çalışmıyor" + "bağlantıyı kesip yeniden bağlanınca görüntü bozuluyor": seçim ancak sonraki bağlantıda
  geçerliydi ve 11520×2160'lık masaüstü 16:9 pencereye eziliyordu. Artık seçilince yeniden bağlanır, pencerenin oranı
  bütün monitörlerinki, ikon tam ekranı açar.
- "Windows'tan Windows'a imleç yok oluyor": karşı taraf imlecini gizli bildiriyordu (günlükte 2×2). Son şekil kalır.
- "RDP sürükle-bırak çalışmıyor": bırakılan dosya artık bırakılan yere tıklanıp Ctrl+V ile yapıştırılır (önceki "kendiliğinden
  gönderilmez" kararı değişti). RDP'den buraya sürükleme denetimle olanaksız: uzaktaki sürükleme bilinemez, kestirmek
  (Esc + kopyala) pencere taşımayı bozar. Olası yol: uzak oturumda da çalışan Ayna + sanal kanal (yapılmadı, öneri).
- "Bağlandığım bilgisayardan bu bilgisayara sürükleyemiyorum": Windows'tan Windows'a eklendi (0x23/0x30, `dragout::catch`).

## v52 sonrası (2026-12-19)
- "Bağlandığım Windows bilgisayarı kilitlendi": yeniden üretme: uzaktan o bilgisayarın Mac simgesine tıkla, sonra alta al.
  Açıklama (kasanın günlüğüyle kanıtlanmadı): gizlenen pencerenin yerine, izlenmeyen monitördeki bir yönetici penceresi öne
  geçiyor, UIPI bütün SendInput'u engelliyor. `pchost::before_hide` önler, `pass_front` kurtarır ve günlüğe yazar.
  Yine olursa kasanın günlüğünde "öndeki yönetici penceresi" satırına bak.
- "Kasada birden çok ekran var": pencerenin üstünde numaralı ekran düğmesi (0x52, `PC_MONITORS`).
- "RDP'den sürüklemeyi sunucuda Ayna olmadan yap": `rdpdrag.rs` (kapı → Esc + Ctrl+Insert → ortak pano → bırakılan klasör).

## v53 sonrası (2026-12-19, "bir sonraki güncellemede yapılacaklar")
- Tuşla geçince köşe düğmeleri içeri giriyordu: hapis artık düğmelere geçit verir (`frame::cage`/`way`), hep dışarıda.
- Işık kare görünüyordu: düğme dizisinin çevresinde yuvarlak söner (test: `the_light_has_no_square_edge`).
- Bağlanınca kapalı monitörler pasife: `pcdisplay.rs` (DDC D6 + SetDisplayConfig, kalıcı değil). Gerçek sanal ekran sürücü ve
  yönetici kurulumu ister, yapılmadı. Kasada ve gerçekten kapalı monitörle denenmedi. Günlük: "kapalı monitör devre dışı".

## v54 sonrası (2026-12-19)
- Kasanın günlüğü kilitlenmenin nedenini kanıtladı: yönetici izniyle çalışan bir programın -20000,-20000'deki 4×4 penceresi
  (WindowsForms) öne geçiyor, UIPI uzaktan girdiyi engelliyor. v53'ün kurtarması iki kez tuttu, v54 açılışında tutmadı.
- `pcfront.rs`: nöbetçi pencere, sürekli deneme, izleyene programın adı. Güvence değil (ölçümler dosyanın başında). Kesin
  çözüm: o program yönetici izniyle çalışmasın ya da kasadaki Ayna yönetici olarak çalışsın (kullanıcı kararı bekliyor).
- Kapalı monitör: günlükte hiç iz yoktu; artık her oturumda "monitörlerin gücü" satırı yazılır.
- Mac'e aynı anda birden çok bilgisayar (en çok 4): oturum başına `StreamTuning`, ortak `MainKeeper.wishes`, ek ekranlar
  bir anda bir bilgisayarın, hoparlör sayaçlı. Swift burada derlenemedi: ilk derleme CI'da.
  iPhone Mirroring de bir anda bir bilgisayarın; bir bilgisayardan gelen pano öbürüne geçmez. Bilinen: iki bilgisayar
  birden mikrofon açarsa sesler karışır; aynı uygulama penceresini ikisi birden aynalarsa boyutu çekişir.

## v55 sonrası (2026-12-19)
- Kasanın günlüğü: Mac'in redleri Mac hâlâ v54'teykendi (kasanın saati 62 sn ileride); red yazısı düzeltildi. Üç monitör de
  DDC'de "açık" diyor: kapalı olanı bulmak bu monitörlerde mümkün değil.
- Kullanıcı kararı: Bağlan demeden Mac'e bağlanılmasın → `Feature::AutoConnect`, varsayılan kapalı. Kopmada yeniden deneme sürer.
- Kullanıcı kararı: öteki ekranları elle kapatan köşe düğmesi → `MSG_PC_ONLY` (0x53), `PC_ONLY`, `pcdisplay::keep_one`.
  Düğmeyle, oturum bitince ya da o bilgisayar yerelde kullanılınca eski düzen döner. Gerçek çok monitörde denenmedi.

## Tanıtım (2026-12-19)
- Ortak dil: karanlık oda, ayna çizgisi, fener; Windows mavi (#6aaeff), Mac kehribar (#ffb169), ışık #ffe8ba.
- `site/`: kütüphanesiz TR/EN sayfa; `.github/workflows/pages.yml` ile GitHub Pages'e çıkar (ilk kez için Pages'in "GitHub
  Actions" kaynağıyla açılması gerekir). Site, README ve film değişikliği uygulama sürümü çıkarmaz (`paths-ignore`).
- YouTube: https://youtu.be/WSmlyFI1zSM (Burhan Bağcı kanalı, herkese açık, Türkçe + İngilizce ses). Dosyaları `yap.py --cift youtube` üretir.
- `tools/video/yap.py <klasör>`: 30 sn film (TR/EN); MP4 Chrome'un kodlayıcısıyla.
  Seslendirme (kullanıcı kararı): Chatterbox Multilingual (MIT), `C:\Users\burha\ayna-ses` içinde yerel; seçilen
  cümleler `tools/video/ses/`. Yeniden okutma: `ses_yz.py`. Müzik ve efektler `ses_karis.py`'de hesaplanır.
  `--onizleme`: README önizlemesi ve paylaşım resmi. `tools/readme_gorsel.py`: README'nin SVG'leri.

## Ayarlar'ın yeni tasarımı (2026-12-20)
- Kullanıcı isteği: "ayarlar kısmını güzel, yaratıcı tasarla, yeni özellikler ekle, full kontrol et". Dil, site ve filmle aynı.
- `look.rs` renkler/yazı/çizim (bütün pencereler), `pages.rs` sayfalar (durumdan üretilen parça listesi: çizim, tıklama ve
  klavye aynı listeden), `hub.rs` pencere, `scenes.rs` sahneler. `featview.rs` silindi: Özellikler artık bir sayfa.
- Yeni: genel bakış (ayna), sahneler (başlatıcıda da), arama, klavye haritası, tema, sorun günlüğü düğmesi, tam klavye kullanımı.
- `hub::patch` yalnız üstüne gelinen parçayı çizer; `gallery` testi (elle) bunun tam çizimle aynı olduğunu denetler ve bütün
  sayfaları ekranda açmadan resme döker. Yeni metin eklerken `texts_fit_in_every_language` taşmayı yakalar.

## Sonraki Adım
Yeni Ayarlar tasarımı v57 olarak yayına gönderildi (9ad0f73, Mac'te Ctrl+Q ile birlikte). Gerçek kullanımda denenmedi: kullanıcının izlenimini bekle.
v56 ve tanıtım sitesi (https://knutolof06.github.io/ayna-merkezi/) yayında. İki bilgisayar da yeni sürüm olmalı. Kullanıcının deneme sonuçlarını bekle; hata bildirirse önce `%TEMP%\\iPhoneAyna.log`. Elle denenmemiş olanlar:
RDP tam ekranında köşe düğmeleri ve perde, RDP mini pencere, sabit çözünürlükte ölçekleme, RDP'ye dosya bırakma, geçiş
tuşları, gösterge/simge/kart, gerçek kilit ve UAC, iki gerçek bilgisayar arasında ses/pano/dosya.
Bilinen küçükler: RDP/Windows kayıtları sessiz; 25 MB üstü dosya yalnız Ctrl+V ile; kapalı ekran mini açılırken bir an büyük.
Kalan istekler: Mac→Windows istemcisi, Windows'a mikrofon, GitHub açıklaması (dış yazma, onay ister).
