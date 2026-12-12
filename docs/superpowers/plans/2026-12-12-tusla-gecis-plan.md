# Tuşla geçiş: Mac'e fareyle değil, atanan tuşla geçilir

**Başlangıç:** 2026-12-12
**Durum:** implementation

## Kullanıcının isteği
- Ctrl'yi 10 sn basılı tutma sayacı kalksın.
- Yeni ayar: Mac ekranı açıkken fare üstüne gelse bile Mac'e geçmesin. Atanan tuşa bir kez basınca Mac'e geçilsin;
  ne yapılırsa yapılsın Windows'a ancak aynı tuş 5 sn basılı tutulunca dönülsün.
- Windows tarafındayken Mac penceresine dokunulsa da Mac'e hiçbir şey gitmesin.
- Windows'tan Mac penceresine dosya sürükleme aynen çalışsın.

## Kararlar
- `src/control.rs`: iki taraf (Windows | Mac). Ayar kapalıyken davranış eskisi gibi.
- **Windows tarafı:** dört Mac penceresinin (ana, ek ekran, uygulama, iPhone) fare/klavye iletileri `control::filter`'da
  durur; pencere tıklamayla öne gelmez, imleç Windows oku kalır. OLE bırakma ayrı yoldan geldiği için etkilenmez.
- **Mac tarafı:** imleç Mac penceresine hapsedilir, klavye Mac'e gider. Win, Alt+Tab, Alt+Esc, Ctrl+Esc Windows'a
  ulaşmaz (düşük düzey klavye kancası, kendi iş parçacığında). Başka bir uygulama öne atlarsa tuşlar yine Mac'e gider ve
  Mac penceresi öne alınır. Kendi pencerelerimiz (başlatıcı, Özellikler) açıkken imleç onlara hapsolur.
- **Mac'ten Windows'a dosya:** düğme basılıyken hapis kalkar, dosya dışarı taşınabilir; bırakınca imleç Mac'e döner.
- **Çıkış güvencesi:** bağlantı koparsa, pencere gizlenirse, oturum kilitlenirse, ayar kapanırsa kendiliğinden Windows.
  Ctrl+Alt+Del her zaman çalışır. Kanca düşerse tuş `GetAsyncKeyState` ile yoklanır.
- **Tuş:** varsayılan Sağ Ctrl. Yalnız yazarken gerekmeyen tuşlar atanır. Değiştirici tuşlar (Sağ Ctrl, Sağ Shift) yine
  kendi işini görür: tek başına kısa basış geçiştir.
- Ayar kapalıyken oyunun fare kilidinden çıkış da aynı tuşu 5 sn basılı tutmaktır (eski Ctrl sayacının yerine).

## Eklenen fikirler
- Geçişte imleç iki tarafta da bırakıldığı yere döner; Windows'ta önceki pencere yeniden öne gelir.
- Mac tarafındayken Mac penceresinin çerçevesi renklenir; geçişte kısa bilgi şeridi.
- Windows tarafında fare Mac'in üstüne gelince "Mac'e geçmek için Sağ Ctrl'ye basın" ipucu.
- Ayrı ekranlarda imleç kenara itilince öbür Mac penceresine atlar (arada Windows olsa da).
- Alt+Tab Mac'te son kullanılan uygulamaya geçer (Ayna Ajan eşlemesi).

## Adımlar
- [x] Girdi akışını oku
- [x] `control.rs`, pencerelere bağlama
- [x] Özellikler: anahtar ve tuş atama
- [x] Ctrl sayacını kaldır, belgeler
- [x] Test, inceleme (üç denetçi), commit

## Sonraki Adım
Push onayı iste, sonra kullanıcının gerçek Mac'le denemesi.
