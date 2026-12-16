# Ekran Eşitliği — Plan (henüz uygulanmadı)

**Başlangıç:** 2026-12-16 (v48 yayında)
**Durum:** planning — kullanıcı "planla ama hemen yapma" dedi. Uygulama kullanıcı başlat deyince.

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

### Faz 1 — Hızlı kazançlar (6, 4-hata, 7) → bir sürüm
- **İkon harfi (6):** RDP/Windows ikonlarındaki renkli nokta kalkar. Sağ altta küçük, yuvarlak köşeli bir rozet içinde
  hesabın adının **ilk harfi** (büyük harf; Türkçe İ/I doğru). Aynı harfli iki hesapta ikinci harf eklenir (`Ev`, `Eş`).
  Rozet tema renginde, kontrastı açık/koyu temada denetlenir. Mac ikonu değişmez.
- **RDP yenilenme hatası (4):** gizli pencere yeniden gösterilirken boyut/konum değişmiyorsa `SetWindowPos` yapılmaz,
  `SW_SHOWNA` ile gösterilir; denetimin masaüstü boyutu yalnız gerçekten değişince güncellenir (aynı boyutta çağrı yok,
  300 ms debounce). Bağlantı kopuksa yeniden bağlanma aynen kalır.
- **Köşe düğmeleri (7) — `frame.rs`'in ilk parçası:** pencerenin sağ üst köşesinde görünmez 48×24 px alan; imleç
  gelince yumuşakça beliren iki yuvarlak düğme: **–** (alta al = gizle, ikon görev çubuğunda kalır) ve **×** (kapat =
  bağlantıyı kes ve gizle). Tam ekranda da çalışır; 1,5 sn hareketsizlikte kaybolur. Uzak tarafa giden fare olayları
  bu alanda yutulur (uzak ekranın kendi kapat düğmesine yanlışlıkla basılmasın diye köşeden 2 px içeride, kısa gecikmeli).
  Mac, RDP ve Windows pencerelerinin üçünde aynı kod.
- Windows izleyicisinin (pcview) üst şeridi bu düğmelere taşınır; RDP'nin üst şeridi de.

### Faz 2 — Ortak sağ tık paneli (3) → bir sürüm
- `macview`'daki boyut paneli (`SizerButton`: ses, bağlantı, tam ekran, mini, ekran ekle, ayarlar, çık + boyut kaydırıcı)
  `frame.rs`'e taşınır ve **cihazdan bağımsız** olur: panel bir "kanal" arabirimine bakar
  (`connected()`, `toggle_connection()`, `speaker()`, `set_size()`, `look(Full|Mini|Window)`, `extra_items()`).
- Mac: davranış bit bit aynı kalır (gerileme testi).
- RDP: ses = RDP ses yönlendirmesi aç/kapa; ek madde **Hesap ekle** (giriş ekranını açar).
- Windows: ses = Faz 4'teki ses akışı gelene dek gri ve "yakında" ipucu.
- **Mini pencere** RDP ve Windows için yeni: köşede, her zaman üstte, küçük ve etkileşimli (Mac'teki gibi).
- Panelin "boyut" kaydırıcısı her hesap için ayrı saklanır (`EkranBoyutu{tür}{anahtar}`).

### Faz 3 — RDP çözünürlüğü (4) → bir sürüm
- Hesap başına seçim (sağ tık paneli ve Ayarlar'daki hesap satırı ⋯ menüsü):
  **Pencereye uy (dinamik)** — varsayılan; pencere boyutlanınca uzak masaüstü de boyutlanır (IMsRdpClient9
  `UpdateSessionDisplaySettings`) — ya da sabit: 1280×720, 1600×900, 1920×1080, 2560×1440, 3840×2160; ayrıca
  **Ölçek** (%100/%125/%150/%200, uzak taraftaki DPI) ve **Renk derinliği** (32/24/16 bit, yavaş ağ için).
- Sabit çözünürlükte pencere orana uyar, akıllı ölçekleme (SmartSizing) açılır.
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
  Konseyde tartışılacak seçenek: ekran kenarında 2 px ince, yakalamaya girmeyen renkli çerçeve (isteğe bağlı ayar).

### Faz 5 — Özellik eşitliği (5) → iki sürüm (5a RDP, 5b Windows)
Mac'teki özellikler (features.rs) ve RDP/Windows'a gelişi. **Gelmeyenler:** uyku, uyandırma, kilitleme, yeniden başlatma,
kapatma, birlikte uyu/kilitle, gece uyut, açıkken uyumasın, kapanınca uyusun.

| Özellik | RDP (5a) | Windows (5b) |
|---|---|---|
| Ekrana tuşla geçiş (geçiş tuşu) + "dönerken 5 sn say" | var — her ekran için ayrı tuş | var — her ekran için ayrı tuş |
| Ctrl+Alt kısayolları (pencere, tam ekran, mini, görüntü, kayıt…) | odaktaki/son kullanılan ekrana uygulanır | aynı |
| Ekran görüntüsü, kayıt, son 30 saniye | pencere yakalama (WGC) ile | gelen görüntü akışından (Mac yolu gibi) |
| Ses bu bilgisayarda / uzak hoparlörü sustur | RDP ses yönlendirme modları | yeni: pchost'ta WASAPI loopback → AAC/Opus akışı |
| Pano paylaşımı (metin, resim) | RDP pano yönlendirmesi | yeni: Mac'in pano iletileri (MSG_CLIP_*) pchost'a |
| Dosya kopyala/yapıştır | RDP sürücü/pano yönlendirmesi | yeni: Mac'in dosya iletileri (MSG_PUT_*) |
| Tam ekranda FPS göstergesi | yok (denetim vermiyor) | var |
| 120 FPS | yok | var (pccapture zaten destekliyor) |
| Mikrofonu aktar | RDP mikrofon yönlendirmesi | sonra (ayrı iş) |
| Dosya sürükle-bırak (8) — içeri | dosyayı pencereye bırak → RDP pano/sürücü yönlendirmesiyle uzak tarafa kopyalanır (bırakılan yerdeki Gezgin klasörüne; yoksa uzak Masaüstü) | dosyayı pencereye bırak → Mac'in dosya iletileri (MSG_PUT_*) ile pchost'a; bırakılan noktadaki Gezgin klasörüne ya da masaüstüne yazılır, ilerleme çubuğu Mac'teki gibi |
| Dosya sürükle-bırak (8) — dışarı | denetim izin vermiyor: yerine uzaktaki dosyayı Ctrl+C, burada Ctrl+V | uzakta sürüklenen dosya pencereden çıkınca buraya bırakılır (Mac'in MSG_DRAG_LIST yolu, dragout.rs yeniden kullanılır) |
| Pano geçmişi, ekrandan yazı al, başlatıcı | zaten genel — tüm ekranlarda çalışır | aynı |

- Özellikler penceresi sekmeli olur: **Mac · <RDP hesapları> · <Windows bilgisayarlar>**; her sekmede yalnız o türün
  desteklediği anahtarlar; ayarlar hesap/bilgisayar başına saklanır.
- Sürükle-bırak: Windows tarafında pchost yeni bir sınır kazanır (gelen dosya yalnız onaylı oturumda, boyut/ad
  denetimi, yol kaçışı yok, hedef klasör kullanıcının kendi klasörleri) → Faz 5b güvenlik incelemesine girer.
  Test: yalnız birim ve 127.0.0.1 döngü testleri; kullanıcının masaüstünde yapay sürükleme testi YAPILMAZ.
- Geçiş tuşu: control.rs bugün tek hedef (Mac) biliyor → hedef listesi; bir tuş = bir ekran; çakışma Ayarlar'da uyarılır.

## Riskler
- Faz 2 Mac panelini taşır: Mac'te gerileme riski en yüksek yer. Mac yolu için önce davranış testleri, sonra taşıma.
- Faz 4 onay kapısı ve kullanıcı görünürlüğü değişir: konsey + güvenlik incelemesi şart.
- Faz 5b protokol ekler (ses, pano, dosya Windows sunucusunda): eski sürümle uyum — yeni iletiler özellik bitiyle anlaşılır.
- Mini pencere ve köşe düğmeleri tam ekranda oyun/uygulama ile çakışabilir; Mac'teki "oyun kipi" kuralları uygulanır.

## Açık Sorular (yanıtlandı 2026-12-16)
- [x] İkon harfi: hesabın adının ilk harfi.
- [x] Geçiş tuşu RDP/Windows'a gelsin.
- [x] Köşedeki ×: bağlantıyı kesip gizler.
- [x] Şerit kalkınca bağlantı açılışında bir kez Windows bildirimi: evet.
- [x] Güven kutusu varsayılan işaretsiz.

## Karar Geçmişi
- 2026-12-16: Kullanıcı yedi maddeyi verdi; "yaratıcı şekilde planla ama hemen yapma".
- 2026-12-16: Açık soruların beşi de önerildiği gibi yanıtlandı (harf = ad ilk harfi). 8. madde eklendi: dosya sürükle-bırak RDP/Windows'a (Faz 5).

## Sonraki Adım
Kullanıcı başlat deyince: Faz 0 doğrulama → Faz 1 (bir sürüm). Faz 4'ten önce decision-council.
