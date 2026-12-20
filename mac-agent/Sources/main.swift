// Ayna: Mac'in menü çubuğunda duran ve Mac'i Windows'taki Ayna'ya açan program.
// Başka program gerekmez: ekran yakalama (ScreenCaptureKit), donanım H.264/HEVC kodlama (VideoToolbox),
// fare/klavye (CGEvent) ve şifreli bağlantı (CryptoKit) burada.
//
// Protokol (AYNA2), Windows tarafı src/mac.rs ile birebir:
// - Bulma, UDP 21130:
//     "AYNA1 FIND <kod> <cihaz> <nonce>" → "AYNA1 HERE <kod> <port> <imza|-> <ad>".
//   Eşleşilmiş bilgisayara giden yanıt, onun anahtarıyla imzalanır:
//     HMAC(anahtar, "here|kod|nonce|port|ad").
// - El sıkışma, TCP 21130 (satırlar):
//     Windows → "AYNA2 COMMIT2 <cihaz> <SHA256(win-açık|cihaz|ad)>"   (anahtara ve ada önceden bağlanma)
//     Mac → "AYNA2 HI <nonce> <mac-açık>"
//     Windows → "AYNA2 HELLO <cihaz> <imza|-> <win-açık> <ad>"   (Mac özeti doğrular)
//   Geçici ECDH P-256 ile ortak sır elde edilir; T = "AYNA2|nonce|mac-açık|win-açık|cihaz|ad".
//   Windows anahtarını ve adını Mac'inkini görmeden bağladığı için aradaki biri doğrulama kodunu
//   denenerek eşitleyemez; Mac de el sıkışmaları sınırlar. Eski "COMMIT" (adı bağlamıyordu: ad
//   HI'den sonra değiştirilerek kod eşitlenebiliyordu) kabul edilmez. Ad en çok 64 karakter, denetim ve
//   yön karakteri içermez.
//   HKDF-SHA256 (tuz yok) şunları türetir:
//     "keys|T"  → 64 bayt: [0..32] Windows→Mac, [32..64] Mac→Windows (AES-256-GCM)
//     "sas|T"   → 4 bayt: 6 haneli doğrulama kodu
//     "token|T" → 32 bayt: yeni eşleşme anahtarı
//   Eşleşilmiş bilgisayar HELLO'yu HMAC(anahtar, "hello|T") ile imzalar.
//   Mac yanıtı: "AYNA2 WAIT" … "AYNA2 OK NEW|SAME <HMAC(anahtar, "ok|T")>" | DENY | OFF | BUSY.
// - Şifreli çerçeveler: u32 uzunluk || şifreli metin || etiket.
//   nonce = 4 sıfır bayt || u64 sayaç (yön başına).
// - İmleç: Windows → Mac 0x1A LOCAL_CURSOR (Windows imleci kendisi çizer); bundan sonra Mac imleci
//   görüntüye çizilmez ve Mac → Windows 0x06 CURSOR [sıcak x][sıcak y][gen][yük][BGRA önceden
//   çarpılmış, görüntü pikseli ölçeğinde] gider; gen 0 = Windows kendi okunu göstersin. Bunu
//   bildirmeyen eski Windows için imleç görüntüde kalır.
// - Fare kilidi (oyunlar): Mac → Windows 0x08 LOCK [açık]: bir uygulama imleci gizleyip fareyi
//   kilitledi. Windows imleci pencereye hapseder ve ham hareketi 0x1B REL [dx i16][dy i16] olarak
//   gönderir; Mac bunu delta alanlarıyla işler (kamera döndürme). Her harekette delta alanı dolar.
// - Tanı: Mac → Windows 0x07 DIAG [ana iş parçacığında en uzun bekleme ms u16][bayraklar] her 10 sn;
//   bayrak 1 = sistem imleci okunamadı. Windows günlüğe yazar (takılmaların nedeni görülsün).
// - Sürükleme önizlemesi: Windows → Mac 0x25 HOVER [x][y][sayı][klasör mü][ad uz.][ad], 0x26 HOVER_END:
//   Windows'tan sürüklenen dosyanın simgesi ve adı Mac'te imlecin altında görünür.
// - iPhone kipi: Windows → Mac 0x18 MODE [0 kapalı | 2 ayrı pencere] (1 eski kipti, reddedilir);
//   Mac → Windows 0x05 STATE [kip][başarılı][metin]. Görünmez bir sanal ekrandaki iPhone Mirroring,
//   Mac görüntüsüyle aynı anda 0x09 PHONE_VIDEO [bayraklar][Annex-B] ve 0x0A PHONE_SCREEN [gen][yük]
//   ile gider; anahtar kare için 0x1C, pencere gizliyken 0x1D PAUSE [açık]. 0x19 TARGET [fare][klavye] (0 Mac, 1 iPhone, 2 uygulama penceresi) hangi pencerenin
//   kullanıldığını bildirir.
// - Ek ekranlar: Windows → Mac 0x1E LAYOUT [n][birincil gen][birincil yük]([sıra][gen u16][yük u16][x i16]
//   [y i16])×n — Windows'taki ek monitörler (sıra 1..; birincil monitöre göre yer). Mac her biri için sanal ekran açar; görüntü 0x0B
//   SCREEN_VIDEO [sıra][bayraklar][veri], boyut 0x0C SCREEN_SIZE [sıra][gen][yük]. 0x1F SCREEN [sıra]
//   farenin hangi ekranda olduğu (0 ana ekran), 0x29 SCREEN_PAUSE [sıra][açık], 0x2A SCREEN_KEY [sıra].
//   Mac → Windows 0x0F SCREEN_FAIL [sıra][etkin ekran sayısı]: Mac o ekranı etkinleştiremedi (çipin ekran sınırı).
// - Kodek: QUALITY'nin ikinci baytı Windows'un yeteneğidir (1 = HEVC çözülür; eski Windows göndermez). Mac
//   büyük ve hızlı ana görüntüyü (4K; 2K'da 120 kare/sn) o zaman HEVC ile kodlar ve 0x01 VIDEO'nun bayrak
//   baytında 2'yi kurar (1 = anahtar kare). H.264 kodlayıcısı 4K kareye yetişmez (M4: ~18 ms, HEVC ~10 ms).
// - Görüntü kalitesi: Windows → Mac 0x2B QUALITY [0 normal | 1 2K | 2 4K; +3: 120 kare/sn][yetenek]. Monitörsüz Mac'te ana
//   ekran yedek sanal ekrana alınır (+3'te 120 Hz): 2K ve 4K'da masaüstü Retina 1920×1080'dir
//   (3840×2160 piksel; yazılar küçülmez), akış 2K'da 2560, 4K'da 3840 piksel genişliktedir.
// - Tanı: Mac → Windows 0x0D LOG [metin] (Windows günlüğüne yazılır), 0x0E AGENT [sürüm u32] oturum başında.
// - Pano: Mac → Windows 0x36 CLIP [tür: 1 metin UTF-8 | 2 BMP][veri]; Windows → Mac 0x27 CLIP
//   [tür][bayraklar: 1 ilk, 2 son][parça] (64 KB sınırı yüzünden parçalı). Kopyalanınca gider;
//   dosyalar ve parola yöneticilerinin gizli işaretlediği içerik gitmez.
// - Dosyalar (Windows → Mac): 0x20 PUT_BEGIN [toplu][no][boy u64][x][y][ad uz.][göreli ad],
//   0x21 PUT_DATA [no][veri], 0x22 PUT_END [no]; Mac her dosyadan sonra 0x35 PUT_DONE
//   [toplu][biten sayısı][hedef klasör]. Hedef, bırakılan noktadaki Finder penceresi ya da Masaüstü.
// - Dosyalar (Mac → Windows, sürükleyip pencereden çıkarma): 0x23 DRAG_QUERY → 0x30 DRAG_LIST
//   [sayı]{[boy u64][ad uz.][göreli ad]}; Windows her biri için 0x24 GET [sıra] ister, Mac 0x31
//   GET_BEGIN [sıra][boy], 0x32 GET_DATA [sıra][veri], 0x33 GET_END | 0x34 GET_ERROR [sıra] yollar.

import AppKit
import CoreMedia
import CryptoKit
import Network
import ScreenCaptureKit
import Security
import ServiceManagement
import VideoToolbox

let agentPort: UInt16 = 21130
/// Bir oturumun görüntü ayarları. Aynı anda birkaç bilgisayar bağlı olabilir: biri ötekininkini değiştirmez.
final class StreamTuning {
    /// Ek ekran ve uygulama penceresi akışının uzun kenarı en çok (kalite ayarıyla 3840'a çıkar).
    var windowSide = 1920
    /// Ana ekran akışının uzun kenarı: 2K'da masaüstü Retina çizilir, görüntü 2560'a küçültülüp gönderilir.
    var mainSide = 1920
    /// Ana ekran akışının kare hızı sınırı (120 FPS ayarı açıksa 120).
    var frameRate = 60
    /// Mac ağa kabloyla bağlı: görüntüye daha çok veri ayrılır.
    var wired = false
    /// Windows HEVC çözebiliyor (QUALITY iletisinin yetenek baytı): büyük ve hızlı görüntü HEVC ile kodlanır.
    var hevc = false
    /// HEVC kodlayıcısı bu oturumda art arda hata verdi: bir daha denenmez.
    var hevcBroken = false
    /// Gönderilmeyi bekleyen görüntü en çok bu kadar birikir (bayt).
    var backlog: Int { wired ? 1_500_000 : 512_000 }
}

// MARK: - Yardımcılar

func hex<S: Sequence>(_ bytes: S) -> String where S.Element == UInt8 { bytes.map { String(format: "%02x", $0) }.joined() }

func unhex(_ s: String) -> Data? {
    guard s.count % 2 == 0 else { return nil }
    var out = Data()
    var i = s.startIndex
    while i < s.endIndex {
        let j = s.index(i, offsetBy: 2)
        guard let b = UInt8(s[i..<j], radix: 16) else { return nil }
        out.append(b)
        i = j
    }
    return out
}

/// Arayüz dili Mac'in diline göre: Türkçe, İngilizce ya da Lang.swift'teki tablolardan biri.
let turkishUI = Locale.preferredLanguages.first?.lowercased().hasPrefix("tr") ?? false

func L(_ turkish: String, _ english: String) -> String { turkishUI ? turkish : translated(english) }

func isHex(_ s: String, length: Int) -> Bool { s.count == length && s.allSatisfy(\.isHexDigit) }

func randomBytes(_ count: Int) -> Data {
    var g = SystemRandomNumberGenerator()
    return Data((0..<count).map { _ in UInt8.random(in: 0...255, using: &g) })
}

func hmacHex(key: Data, message: String) -> String {
    hex(HMAC<SHA256>.authenticationCode(for: Data(message.utf8), using: SymmetricKey(data: key)))
}

func hkdf(_ ikm: Data, _ info: String, _ count: Int) -> Data {
    HKDF<SHA256>.deriveKey(inputKeyMaterial: SymmetricKey(data: ikm), info: Data(info.utf8), outputByteCount: count)
        .withUnsafeBytes { Data($0) }
}

/// Sabit sürede karşılaştırma.
func sameProof(_ a: String, _ b: String) -> Bool {
    let x = Array(a.utf8), y = Array(b.utf8)
    guard x.count == y.count else { return false }
    return zip(x, y).reduce(0) { $0 | ($1.0 ^ $1.1) } == 0
}

/// Ekranda gösterilen adlardan denetim, görünmez ve yön değiştiren karakterler atılır.
func cleanName(_ s: String) -> String {
    let scalars = s.unicodeScalars.filter { sc in
        switch sc.properties.generalCategory {
        case .control, .format, .lineSeparator, .paragraphSeparator: return false
        default: return true
        }
    }
    let cleaned = String(String(String.UnicodeScalarView(scalars)).prefix(64)).trimmingCharacters(in: .whitespaces)
    return cleaned.isEmpty ? "Windows" : cleaned
}

func be16(_ v: UInt16) -> [UInt8] { [UInt8(v >> 8), UInt8(v & 0xFF)] }

func readBE16(_ d: Data, _ at: Int) -> UInt16 {
    let b = [UInt8](d)
    return UInt16(b[at]) << 8 | UInt16(b[at + 1])
}

func be32(_ v: UInt32) -> [UInt8] { [UInt8(v >> 24), UInt8((v >> 16) & 0xFF), UInt8((v >> 8) & 0xFF), UInt8(v & 0xFF)] }

func be64(_ v: UInt64) -> [UInt8] { (0..<8).map { UInt8((v >> (56 - 8 * UInt64($0))) & 0xFF) } }

func readBE32(_ b: [UInt8], _ at: Int) -> UInt32 {
    UInt32(b[at]) << 24 | UInt32(b[at + 1]) << 16 | UInt32(b[at + 2]) << 8 | UInt32(b[at + 3])
}

func readBE64(_ b: [UInt8], _ at: Int) -> UInt64 {
    (0..<8).reduce(UInt64(0)) { $0 << 8 | UInt64(b[at + $1]) }
}

// MARK: - Kalıcı ayarlar

struct TrustedDevice: Codable, Equatable {
    var id: String
    var name: String
    var ip: String
    /// Bu bilgisayarla eşleşmenin anahtarı (64 onaltılık).
    var token: String
}

enum Store {
    static let defaults = UserDefaults.standard

    /// Bu Mac'e özel, değişmeyen 9 haneli kod.
    static var code: String {
        if let c = defaults.string(forKey: "code"), c.count == 9, c.allSatisfy(\.isNumber) { return c }
        var g = SystemRandomNumberGenerator()
        let c = String(UInt32.random(in: 100_000_000...999_999_999, using: &g))
        defaults.set(c, forKey: "code")
        return c
    }

    static var trusted: [TrustedDevice] {
        get {
            guard let data = defaults.data(forKey: "trusted2"),
                  let list = try? JSONDecoder().decode([TrustedDevice].self, from: data) else { return [] }
            return list
        }
        set { defaults.set(try? JSONEncoder().encode(newValue), forKey: "trusted2") }
    }

    static var accepting: Bool {
        get { defaults.object(forKey: "accepting") as? Bool ?? true }
        set { defaults.set(newValue, forKey: "accepting") }
    }
}

// MARK: - Yerel ağ

func ipValue(_ ip: String) -> UInt32? {
    var a = in_addr()
    guard inet_pton(AF_INET, ip, &a) == 1 else { return nil }
    return UInt32(bigEndian: a.s_addr)
}

/// Bu Mac'in IPv4 alt ağları (ağ adresi, maske).
func localSubnets() -> [(UInt32, UInt32)] {
    var out: [(UInt32, UInt32)] = []
    var ifap: UnsafeMutablePointer<ifaddrs>?
    guard getifaddrs(&ifap) == 0, let first = ifap else { return out }
    defer { freeifaddrs(ifap) }
    var p: UnsafeMutablePointer<ifaddrs>? = first
    while let cur = p {
        let i = cur.pointee
        if let a = i.ifa_addr, a.pointee.sa_family == sa_family_t(AF_INET), let m = i.ifa_netmask {
            let addr = a.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { UInt32(bigEndian: $0.pointee.sin_addr.s_addr) }
            let mask = m.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { UInt32(bigEndian: $0.pointee.sin_addr.s_addr) }
            if addr >> 24 != 127 && mask != 0 {
                out.append((addr & mask, mask))
            }
        }
        p = i.ifa_next
    }
    return out
}

/// Yalnız bu Mac'in kendi alt ağlarındaki özel adresler kabul edilir.
func isLocalPeer(_ ip: String) -> Bool {
    guard let v = ipValue(ip) else { return false }
    let o = v >> 24, o2 = (v >> 16) & 0xFF
    let privateRange = o == 10 || (o == 172 && (16...31).contains(o2)) || (o == 192 && o2 == 168) || (o == 169 && o2 == 254)
    return privateRange && localSubnets().contains { v & $0.1 == $0.0 }
}

func ipv4String(_ endpoint: NWEndpoint) -> String? {
    guard case let .hostPort(host, _) = endpoint else { return nil }
    switch host {
    case let .ipv4(a):
        return "\(a)".split(separator: "%").first.map(String.init)
    case let .ipv6(a):
        guard let v4 = a.asIPv4 else { return nil }
        return "\(v4)".split(separator: "%").first.map(String.init)
    default:
        return nil
    }
}

/// UDP bulma yanıtlayıcısı.
final class Discovery {
    private var fd: Int32 = -1
    private var source: DispatchSourceRead?
    private let reply: (String, String) -> String?

    init?(port: UInt16, reply: @escaping (_ message: String, _ fromIP: String) -> String?) {
        self.reply = reply
        fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP)
        guard fd >= 0 else { return nil }
        var yes: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))
        // Yeniden kurulurken eskisi birazdan kapanır: ikisi kısa süre birlikte durabilsin.
        setsockopt(fd, SOL_SOCKET, SO_REUSEPORT, &yes, socklen_t(MemoryLayout<Int32>.size))
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        addr.sin_addr = in_addr(s_addr: INADDR_ANY)
        let bound = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bound == 0 else { close(fd); return nil }
        let s = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .main)
        s.setEventHandler { [weak self] in self?.receive() }
        let opened = fd
        s.setCancelHandler { Darwin.close(opened) }
        s.resume()
        source = s
    }

    deinit { source?.cancel() }

    private func receive() {
        let capacity = 512
        var buf = [UInt8](repeating: 0, count: capacity)
        var from = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        let n = withUnsafeMutablePointer(to: &from) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { recvfrom(fd, &buf, capacity, 0, $0, &len) }
        }
        guard n > 0 else { return }
        let message = String(decoding: buf[0..<n], as: UTF8.self)
        let ip = String(cString: inet_ntoa(from.sin_addr))
        // Önce ucuz ayrıştırma (yanıt yoksa ağ arayüzleri hiç taranmaz).
        guard let answer = reply(message, ip), isLocalPeer(ip) else { return }
        let bytes = Array(answer.utf8)
        _ = withUnsafePointer(to: &from) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { sendto(fd, bytes, bytes.count, 0, $0, len) }
        }
    }
}

// MARK: - Ekran yakalama + H.264

/// Kodlayıcının 10 sn'lik ölçümü: gelen ve kodlanan kare, kodlama süresi (ns).
struct Meter {
    var since = Date()
    /// `held`: kodlayıcı doluyken sıraya alınmayan kare (HEVC).
    var captured = 0, encoded = 0, dropped = 0, held = 0, calls = 0
    /// `call`: kodlama çağrısının sürdüğü, `wait`: karenin kodlanmış olarak dönmesine dek geçen süre.
    var call: UInt64 = 0, wait: UInt64 = 0, waitMax: UInt64 = 0
}

/// İşlemcinin adı (ör. "Apple M2").
func chipName() -> String {
    var n = 0
    sysctlbyname("machdep.cpu.brand_string", nil, &n, nil, 0)
    guard n > 0 else { return "?" }
    var b = [CChar](repeating: 0, count: n + 1)
    sysctlbyname("machdep.cpu.brand_string", &b, &n, nil, 0)
    return String(cString: b)
}

/// Ana ekranı yakalar, donanımla H.264'e kodlar; her kareyi Annex-B olarak verir.
final class Capturer: NSObject, SCStreamOutput, SCStreamDelegate {
    /// Yalnız `queue` üzerinde okunur/yazılır.
    private var scStream: SCStream?
    private var stopped = false
    private var encoder: VTCompressionSession?
    private let queue = DispatchQueue(label: "ayna.capture")
    private var paused = false
    private var forceKey = true
    private var lastBuffer: CVPixelBuffer?
    private var frameIndex: Int64 = 0
    /// 120 kare/sn: ekran o hıza çıkmayabilir, veri hızı gerçek zamana göre hesaplansın.
    private var realTime = false
    /// Windows günlüğüne not (kodlayıcının kipi ve ölçümü); başlamadan önce atanır.
    var onNote: ((String) -> Void)?
    /// Kodlayıcının dönüş işleyicisi başka iş parçacığında çalışır.
    private let meterLock = NSLock()
    private var meter = Meter()
    /// Yalnız `queue` üzerinde: kodlayıcının kurulduğu boyut ve hız.
    private var shape = (width: 0, height: 0, fps: 60)
    /// Kodlayıcı düşük gecikme kipinde mi çalışıyor.
    private var lowLatencyOn = false
    /// Yalnız `queue` üzerinde: görüntü HEVC ile kodlanıyor.
    private var hevcOn = false
    /// HEVC kodlayıcısındaki kare sayısı, son karenin verildiği an ve atlanan daha yeni bir kare var mı
    /// (`meterLock` ile korunur).
    private var inFlight = 0
    private var flightSince = Date()
    private var waiting = false
    /// Art arda düşürülen kare ve art arda hata (`meterLock` ile).
    private var dropRetries = 0
    private var hevcErrors = 0
    /// HEVC kareleri buradan verilir (yalnız ana ekran); başlamadan önce atanır.
    var onHEVCFrame: ((Data, Bool) -> Void)?
    private var wasBehind: Bool?
    private var quiet = 0
    let onFrame: (Data, Bool) -> Void
    let onSize: (Int, Int) -> Void
    let onError: (String) -> Void
    private let tuning: StreamTuning
    /// Verilirse ana ekran yerine bu ekranın bu bölümü (nokta, ekrana göre) yakalanır: görünmez
    /// ekrandaki iPhone Mirroring penceresi (ikinci yakalayıcı).
    let region: (display: SCDisplay, rect: CGRect, scale: CGFloat)?
    /// Bölgede yalnız bu uygulamanın pencereleri görünsün (boşsa ekranın tümü).
    let only: SCRunningApplication?
    /// Durdurulduktan sonra (kodlayıcıda kalan kareler dahil) hiçbir şey dışarı verilmez: yeni
    /// yakalayıcının boyut iletisinden sonra eski boyutta kare gitmesin.
    private let deadLock = NSLock()
    private var dead = false
    private var isDead: Bool {
        deadLock.lock()
        defer { deadLock.unlock() }
        return dead
    }

    /// Yalnız `queue` üzerinde: ana ekran yakalamasında imleç çizilsin mi (Windows imleci kendisi
    /// çiziyorsa hayır). Akış başlamadan gelen istek de burada saklanır, kaybolmaz.
    private var cursorWanted: Bool
    /// Yalnız `queue` üzerinde: çalışan akışın yapılandırması (imleç sonradan değiştirilebilir).
    private var config: SCStreamConfiguration?

    init(tuning: StreamTuning, region: (display: SCDisplay, rect: CGRect, scale: CGFloat)? = nil, only: SCRunningApplication? = nil, paused: Bool = false, cursor: Bool = true,
         onFrame: @escaping (Data, Bool) -> Void, onSize: @escaping (Int, Int) -> Void, onError: @escaping (String) -> Void) {
        self.tuning = tuning
        self.region = region
        self.only = only
        self.paused = paused
        self.cursorWanted = cursor
        self.onFrame = onFrame
        self.onSize = onSize
        self.onError = onError
    }

    /// Durdurulmuş yakalayıcının hatası yok sayılır: yerine başlatılan sağlam akışı etkilemesin.
    private func report(_ message: String) {
        if !isDead { onError(message) }
    }

    func start() {
        if let region {
            let pixels = (Int(region.rect.width * region.scale), Int(region.rect.height * region.scale))
            let filter = only.map { SCContentFilter(display: region.display, including: [$0], exceptingWindows: []) }
                ?? SCContentFilter(display: region.display, excludingWindows: [])
            begin(filter: filter, pixels: pixels, cursor: false, source: region.rect)
            return
        }
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { [weak self] content, _ in
            guard let self else { return }
            if let content, content.displays.isEmpty, CGPreflightScreenCaptureAccess() {
                self.report(L("Ekran şu an yakalanamıyor (uykuda ya da kilitli).", "The screen can't be captured right now (asleep or locked)."))
                return
            }
            guard let content, !content.displays.isEmpty else {
                self.report(L("Ekran Kaydı izni gerekli (Sistem Ayarları > Gizlilik ve Güvenlik > Ekran Kaydı).", "Screen Recording permission is required (System Settings > Privacy & Security > Screen Recording)."))
                return
            }
            // Yalnız ana ekran: ekran düzeni değişirken liste geride kalabilir; başka bir ekrana (görünmez
            // ekrana) geçilmez, yeniden denenir.
            guard let display = content.displays.first(where: { $0.displayID == CGMainDisplayID() }) else {
                self.report(L("Ana ekran bulunamadı.", "The main display was not found."))
                return
            }
            // Gerçek piksel boyutu (Retina), en uzun kenar sınırına ölçeklenir; kodlayıcı çift sayı ister.
            var pw = display.width, ph = display.height
            if let mode = CGDisplayCopyDisplayMode(display.displayID) {
                pw = mode.pixelWidth
                ph = mode.pixelHeight
            }
            self.begin(filter: SCContentFilter(display: display, excludingWindows: []), pixels: (pw, ph),
                       cursor: self.queue.sync { self.cursorWanted })
        }
    }

    private func begin(filter: SCContentFilter, pixels: (Int, Int), cursor: Bool, source: CGRect? = nil) {
        let (pw, ph) = (max(pixels.0, 2), max(pixels.1, 2))
        let scale = min(1.0, Double(source == nil ? tuning.mainSide : tuning.windowSide) / Double(max(pw, ph)))
        let w = Int(Double(pw) * scale) & ~1, h = Int(Double(ph) * scale) & ~1
        let config = SCStreamConfiguration()
        config.width = w
        config.height = h
        // Aralık ekran periyodundan biraz kısa: tam 1/60 istenince azıcık erken gelen kareler atlanıyordu (55-57 kare/sn).
        let fps = source == nil ? tuning.frameRate : 60
        config.minimumFrameInterval = CMTime(value: 1, timescale: fps == 120 ? 140 : 70)
        config.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        config.showsCursor = cursor
        config.queueDepth = 5
        if let source { config.sourceRect = source }
        let stream = SCStream(filter: filter, configuration: config, delegate: self)
        do {
            try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: self.queue)
        } catch {
            self.report(L("Ekran yakalanamadı: ", "Screen capture failed: ") + error.localizedDescription)
            return
        }
        // Oturum bu arada kapandıysa yakalama hiç başlamaz (sahipsiz yakalama kalmasın).
        // Akış bu imleç ayarıyla kuruldu. Kurulurken ya da başlarken imleç isteği değişirse
        // (Windows "imleci ben çiziyorum" dedi) akış başlayınca yeni ayar uygulanır; yoksa Mac
        // imleci görüntüye çizilir ve iki imleç görünür.
        let createdWith = cursor
        let proceed: Bool = self.queue.sync {
            guard !self.stopped else { return false }
            self.makeEncoder(width: w, height: h, fps: fps)
            self.scStream = stream
            self.config = config
            if source == nil { config.showsCursor = self.cursorWanted }
            return true
        }
        guard proceed else { return }
        stream.startCapture { [weak self] error in
            guard let self else { return }
            if let error {
                self.report(L("Ekran yakalanamadı: ", "Screen capture failed: ") + error.localizedDescription)
                return
            }
            self.queue.async {
                // Başlarken durdurulduysa hemen kapat.
                if self.stopped {
                    stream.stopCapture(completionHandler: nil)
                } else if source == nil, let config = self.config {
                    config.showsCursor = self.cursorWanted
                    if config.showsCursor != createdWith { stream.updateConfiguration(config) { _ in } }
                }
            }
        }
        if !isDead { self.onSize(w, h) }
    }

    func stop() {
        deadLock.lock()
        dead = true
        deadLock.unlock()
        queue.async {
            self.stopped = true
            self.scStream?.stopCapture(completionHandler: nil)
            self.scStream = nil
            if let e = self.encoder {
                VTCompressionSessionCompleteFrames(e, untilPresentationTimeStamp: .invalid)
                VTCompressionSessionInvalidate(e)
            }
            self.encoder = nil
            self.lastBuffer = nil
        }
    }

    /// Düşük gecikmeli kodlayıcı: kare biriktirmez (MaxFrameDelayCount = 0), önce Apple'ın düşük
    /// gecikme kipi denenir; açılmazsa olağan gerçek zamanlı kip. Büyük ve hızlı görüntüde (4K; 2K'da
    /// 120 kare/sn) H.264 kareye yetişmez: Windows çözebiliyorsa HEVC kullanılır.
    private func makeEncoder(width: Int, height: Int, fps: Int) {
        shape = (width, height, fps)
        // 1080p için 15 Mbit/sn; daha büyük görüntüde alanla orantılı (4K'da 40 Mbit/sn'de durur). Kabloda iki katı.
        let base = min(40_000_000, max(15_000_000, 15_000_000 * width * height / (1920 * 1080)))
        var rate = tuning.wired ? base * 2 : base
        if fps == 120 { rate += rate / 2 }
        realTime = fps == 120
        let heavy = width * height * fps > 1920 * 1080 * 120
        hevcOn = false
        // HEVC aynı görüntüyü daha az veriyle taşır: hedefin üçte ikisi.
        if heavy, region == nil, tuning.hevc, !tuning.hevcBroken, onHEVCFrame != nil, let s = makeHEVC(width: width, height: height, fps: fps, rate: rate / 3 * 2) {
            hevcOn = true
            lowLatencyOn = false
            meterLock.lock()
            inFlight = 0
            waiting = false
            dropRetries = 0
            hevcErrors = 0
            meterLock.unlock()
            encoder = s
            onNote?("Kodlayıcı: \(width)×\(height), \(fps) kare/sn, HEVC, \(rate / 3 * 2 / 1_000_000) Mbit/sn (\(chipName()))")
            return
        }
        func create(lowLatency: Bool) -> VTCompressionSession? {
            var session: VTCompressionSession?
            let spec: CFDictionary? = lowLatency
                ? [kVTVideoEncoderSpecification_EnableLowLatencyRateControl: true] as CFDictionary : nil
            let status = VTCompressionSessionCreate(
                allocator: kCFAllocatorDefault, width: Int32(width), height: Int32(height),
                codecType: kCMVideoCodecType_H264, encoderSpecification: spec, imageBufferAttributes: nil,
                compressedDataAllocator: nil, outputCallback: nil, refcon: nil, compressionSessionOut: &session)
            return status == noErr ? session : nil
        }
        let lowLatency = create(lowLatency: true)
        lowLatencyOn = lowLatency != nil
        guard let s = lowLatency ?? create(lowLatency: false) else {
            report(L("Görüntü kodlayıcı açılamadı.", "The video encoder could not be started."))
            return
        }
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_AllowFrameReordering, value: kCFBooleanFalse)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_MaxFrameDelayCount, value: NSNumber(value: 0))
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_ProfileLevel,
                             value: lowLatency != nil ? kVTProfileLevel_H264_ConstrainedHigh_AutoLevel : kVTProfileLevel_H264_Main_AutoLevel)
        // Büyük ve hızlı görüntü: kodlayıcı her kareye yetişsin diye hız kaliteden önce gelir (veri hızı
        // yüksek, fark görünmez). Anahtarlar adlarıyla: eski macOS bilmediğini yok sayar.
        var speed = false, ceiling = false
        if heavy {
            speed = VTSessionSetProperty(s, key: "PrioritizeEncodingSpeedOverQuality" as CFString, value: kCFBooleanTrue) == noErr
            ceiling = VTSessionSetProperty(s, key: "MaximumRealTimeFrameRate" as CFString, value: NSNumber(value: fps)) == noErr
        }
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_AverageBitRate, value: NSNumber(value: rate))
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_ExpectedFrameRate, value: NSNumber(value: fps))
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_MaxKeyFrameInterval, value: NSNumber(value: fps * 10))
        VTCompressionSessionPrepareToEncodeFrames(s)
        encoder = s
        if region == nil, heavy || fps == 120 {
            onNote?("Kodlayıcı: \(width)×\(height), \(fps) kare/sn, \(lowLatencyOn ? "düşük gecikme" : "olağan") kip, hız önceliği \(speed ? "açık" : "yok"), hız tavanı \(ceiling ? "açık" : "yok") (\(chipName()))")
        }
    }

    /// HEVC kodlayıcısı, olağan kipte (HEVC'nin düşük gecikme kipi H.264 kadar yavaş). Yalnız donanım
    /// kodlayıcısı: yazılımla 4K yetişmez. Açılamazsa nil (H.264 ile sürer).
    private func makeHEVC(width: Int, height: Int, fps: Int, rate: Int) -> VTCompressionSession? {
        var session: VTCompressionSession?
        let spec = [kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder: true] as CFDictionary
        let status = VTCompressionSessionCreate(
            allocator: kCFAllocatorDefault, width: Int32(width), height: Int32(height),
            codecType: kCMVideoCodecType_HEVC, encoderSpecification: spec, imageBufferAttributes: nil,
            compressedDataAllocator: nil, outputCallback: nil, refcon: nil, compressionSessionOut: &session)
        guard status == noErr, let s = session else { return nil }
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_AllowFrameReordering, value: kCFBooleanFalse)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_MaxFrameDelayCount, value: NSNumber(value: 0))
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_ProfileLevel, value: kVTProfileLevel_HEVC_Main_AutoLevel)
        VTSessionSetProperty(s, key: "PrioritizeEncodingSpeedOverQuality" as CFString, value: kCFBooleanTrue)
        VTSessionSetProperty(s, key: "MaximumRealTimeFrameRate" as CFString, value: NSNumber(value: fps))
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_AverageBitRate, value: NSNumber(value: rate))
        // Olağan kip hedefi aşabiliyor (H.264'te iki katı ölçüldü): saniyede en çok hedefin 1,5 katı bayt.
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_DataRateLimits,
                             value: [NSNumber(value: rate / 8 * 3 / 2), NSNumber(value: 1)] as CFArray)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_ExpectedFrameRate, value: NSNumber(value: fps))
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_MaxKeyFrameInterval, value: NSNumber(value: fps * 10))
        guard VTCompressionSessionPrepareToEncodeFrames(s) == noErr else {
            VTCompressionSessionInvalidate(s)
            return nil
        }
        return s
    }

    /// Kuyrukta: HEVC kodlayıcısı art arda hata verdi; görüntü H.264 ile sürer.
    private func fallBack() {
        guard hevcOn, !stopped else { return }
        tuning.hevcBroken = true
        if let e = encoder { VTCompressionSessionInvalidate(e) }
        encoder = nil
        makeEncoder(width: shape.width, height: shape.height, fps: shape.fps)
        forceKey = true
        onNote?("HEVC kodlayıcısı hata veriyor; H.264'e dönüldü")
        if let pb = lastBuffer { encode(pb) }
    }

    /// Kuyrukta, her karede: 10 sn'de bir kodlayıcının kareye yetişip yetişmediği Windows günlüğüne yazılır
    /// (yalnız ana ekran; 120 kare/sn ya da HEVC).
    private func measure() {
        guard region == nil, shape.fps == 120 || hevcOn else { return }
        meterLock.lock()
        let m = meter
        let secs = Date().timeIntervalSince(m.since)
        if secs >= 10 { meter = Meter() }
        meterLock.unlock()
        // Ekran az değişiyorsa (kare seyrek) ya da ölçüm aralığı uzadıysa ölçülecek bir şey yok.
        guard secs >= 10, secs < 12, m.captured >= 400, m.encoded > 0 else { return }
        let rate = Double(m.encoded) / secs
        let behind = rate < Double(shape.fps) * 0.85
        // Durum değişince ve geride kalındıkça dakikada bir satır.
        if wasBehind != behind { quiet = 0 }
        if quiet % 6 == 0 {
            let codec = hevcOn ? "HEVC" : "H.264"
            let seen = Double(m.captured) / secs
            let wait = Double(m.wait) / Double(m.encoded) / 1e6
            let longest = Double(m.waitMax) / 1e6
            let call = Double(m.call) / Double(max(m.calls, 1)) / 1e6
            onNote?(String(format: "Kare ölçümü (%@): ekrandan %.0f, kodlanan %.0f kare/sn (atlanan %ld, bekletilen %ld); kodlama ort %.1f ms en çok %.1f ms, çağrı ort %.1f ms",
                           codec, seen, rate, m.dropped, m.held, wait, longest, call))
        }
        quiet = behind ? quiet + 1 : 1
        wasBehind = behind
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sampleBuffer.isValid, let pb = sampleBuffer.imageBuffer else { return }
        if let arr = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
           let raw = arr.first?[.status] as? Int, let status = SCFrameStatus(rawValue: raw), status != .complete {
            return
        }
        lastBuffer = pb
        meterLock.lock()
        meter.captured += 1
        meterLock.unlock()
        encode(pb)
        measure()
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        guard !isDead else { return }
        report("Ekran yakalama durdu: \(error.localizedDescription)")
    }

    /// Kuyrukta çağrılır.
    private func encode(_ pb: CVPixelBuffer) {
        guard !paused, let e = encoder else { return }
        let hevc = hevcOn
        if hevc {
            // HEVC kodlayıcısı kareleri sıraya alır: yetişemediği kare biriktirilmez (gecikme büyürdü). Aynı
            // anda en çok iki kare; atlananın yerine, biri bitince en yeni kare kodlanır.
            meterLock.lock()
            if inFlight >= 2, Date().timeIntervalSince(flightSince) < 1 {
                waiting = true
                meter.held += 1
                meterLock.unlock()
                return
            }
            // Bir saniyedir dönmeyen kare: sayaç takılı kalmasın.
            if inFlight >= 2 { inFlight = 0 }
            inFlight += 1
            flightSince = Date()
            waiting = false
            meterLock.unlock()
        }
        frameIndex += 1
        var props: CFDictionary?
        if forceKey {
            props = [kVTEncodeFrameOptionKey_ForceKeyFrame: kCFBooleanTrue] as CFDictionary
            forceKey = false
        }
        let time = realTime ? CMClockGetTime(CMClockGetHostTimeClock()) : CMTime(value: frameIndex, timescale: 60)
        let began = DispatchTime.now().uptimeNanoseconds
        let submitted = VTCompressionSessionEncodeFrame(e, imageBuffer: pb, presentationTimeStamp: time,
                                                        duration: .invalid, frameProperties: props, infoFlagsOut: nil) { [weak self] status, flags, sbuf in
            guard let self else { return }
            let took = DispatchTime.now().uptimeNanoseconds - began
            let made = status == noErr && sbuf != nil && !flags.contains(.frameDropped)
            var again = false, broken = false
            self.meterLock.lock()
            if made {
                self.meter.encoded += 1
                self.meter.wait += took
                self.meter.waitMax = max(self.meter.waitMax, took)
            } else {
                self.meter.dropped += 1
            }
            if hevc {
                self.inFlight = max(0, self.inFlight - 1)
                // Atlanan daha yeni bir kare var ya da kodlayıcı bu kareyi düşürdü: ekran bu arada durduysa
                // son hali hiç gitmezdi. Düşürülen kare art arda en çok üç kez yeniden denenir (kodlayıcı
                // veri hızı sınırında hepsini düşürürken durmadan dönmesin).
                let dropped = status == noErr && !made
                if made {
                    self.dropRetries = 0
                    self.hevcErrors = 0
                } else if dropped {
                    self.dropRetries += 1
                } else {
                    self.hevcErrors += 1
                    broken = self.hevcErrors == 30
                }
                again = self.waiting || (dropped && self.dropRetries <= 3)
                self.waiting = false
            }
            self.meterLock.unlock()
            if broken {
                self.queue.async { [weak self] in self?.fallBack() }
                return
            }
            if again {
                self.queue.async { [weak self] in
                    guard let self, !self.stopped, let pb = self.lastBuffer else { return }
                    self.encode(pb)
                }
            }
            guard !self.isDead, status == noErr, let sbuf, let frame = Capturer.annexB(sbuf, hevc: hevc) else { return }
            if hevc {
                self.onHEVCFrame?(frame.0, frame.1)
            } else {
                self.onFrame(frame.0, frame.1)
            }
        }
        let call = DispatchTime.now().uptimeNanoseconds - began
        meterLock.lock()
        meter.calls += 1
        meter.call += call
        // Kare kodlayıcıya hiç girmedi: dönüş işleyicisi çağrılmaz.
        var broken = false
        if hevc, submitted != noErr {
            inFlight = max(0, inFlight - 1)
            hevcErrors += 1
            broken = hevcErrors == 30
        }
        meterLock.unlock()
        if broken { fallBack() }
    }

    /// Son karenin PNG'si (Windows'un 16 MB çerçeve sınırını aşarsa ya da kare yoksa nil).
    func snapshot(_ done: @escaping (Data?) -> Void) {
        queue.async {
            let buffer = self.lastBuffer
            DispatchQueue.global(qos: .userInitiated).async {
                done(buffer.flatMap(pngData).flatMap { $0.count < 15 << 20 ? $0 : nil })
            }
        }
    }

    /// Anahtar kare: ekran değişmiyorsa son kare yeniden kodlanır.
    func requestKeyframe() {
        queue.async {
            self.forceKey = true
            if let pb = self.lastBuffer { self.encode(pb) }
        }
    }

    /// İmleci görüntüye çizmeyi açar/kapatır (akış yeniden başlamaz).
    func setCursorShown(_ shown: Bool) {
        queue.async {
            guard self.region == nil else { return }
            self.cursorWanted = shown
            guard let stream = self.scStream, let config = self.config, config.showsCursor != shown else { return }
            config.showsCursor = shown
            stream.updateConfiguration(config) { _ in }
        }
    }

    func setPaused(_ p: Bool) {
        queue.async {
            self.paused = p
            if !p {
                self.forceKey = true
                if let pb = self.lastBuffer { self.encode(pb) }
            }
        }
    }

    /// VideoToolbox çıktısı (uzunluk önekli NAL'lar) → Annex-B; anahtar karede SPS/PPS (HEVC'de VPS de) başa eklenir.
    static func annexB(_ sb: CMSampleBuffer, hevc: Bool = false) -> (Data, Bool)? {
        guard let block = CMSampleBufferGetDataBuffer(sb) else { return nil }
        var key = true
        if let arr = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false) as NSArray?,
           let d = arr.firstObject as? NSDictionary {
            key = !((d[kCMSampleAttachmentKey_NotSync] as? Bool) ?? false)
        }
        let start: [UInt8] = [0, 0, 0, 1]
        var out = Data()
        if key, let fmt = CMSampleBufferGetFormatDescription(sb) {
            var count = 0
            if hevc {
                CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(fmt, parameterSetIndex: 0, parameterSetPointerOut: nil,
                                                                   parameterSetSizeOut: nil, parameterSetCountOut: &count,
                                                                   nalUnitHeaderLengthOut: nil)
            } else {
                CMVideoFormatDescriptionGetH264ParameterSetAtIndex(fmt, parameterSetIndex: 0, parameterSetPointerOut: nil,
                                                                   parameterSetSizeOut: nil, parameterSetCountOut: &count,
                                                                   nalUnitHeaderLengthOut: nil)
            }
            for i in 0..<count {
                var p: UnsafePointer<UInt8>?
                var n = 0
                let status = hevc
                    ? CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(fmt, parameterSetIndex: i, parameterSetPointerOut: &p,
                                                                         parameterSetSizeOut: &n, parameterSetCountOut: nil,
                                                                         nalUnitHeaderLengthOut: nil)
                    : CMVideoFormatDescriptionGetH264ParameterSetAtIndex(fmt, parameterSetIndex: i, parameterSetPointerOut: &p,
                                                                         parameterSetSizeOut: &n, parameterSetCountOut: nil,
                                                                         nalUnitHeaderLengthOut: nil)
                if status == noErr, let p {
                    out.append(contentsOf: start)
                    out.append(p, count: n)
                }
            }
        }
        var total = 0
        var ptr: UnsafeMutablePointer<CChar>?
        guard CMBlockBufferGetDataPointer(block, atOffset: 0, lengthAtOffsetOut: nil, totalLengthOut: &total,
                                          dataPointerOut: &ptr) == kCMBlockBufferNoErr, let base = ptr else { return nil }
        let bytes = UnsafeRawPointer(base).assumingMemoryBound(to: UInt8.self)
        var off = 0
        while off + 4 <= total {
            let n = Int(bytes[off]) << 24 | Int(bytes[off + 1]) << 16 | Int(bytes[off + 2]) << 8 | Int(bytes[off + 3])
            off += 4
            guard n > 0, off + n <= total else { break }
            out.append(contentsOf: start)
            out.append(bytes + off, count: n)
            off += n
        }
        return (out, key)
    }
}

// MARK: - Fare ve klavye

/// `CGCursorIsVisible` Swift'te kullanılamaz ilan edildi ama CoreGraphics'te durur: çalışma anında
/// adıyla bulunur. Bulunamazsa gizli sayılmaz (kilit yalnız "olaylar imleci taşımıyor" işaretiyle).
private let cursorIsVisibleFunction: (@convention(c) () -> Int32)? = {
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGCursorIsVisible") else { return nil }
    return unsafeBitCast(symbol, to: (@convention(c) () -> Int32).self)
}()

func systemCursorHidden() -> Bool {
    guard let isVisible = cursorIsVisibleFunction else { return false }
    return isVisible() == 0
}

/// Yazarken gizlenen imleci geri getirir. macOS bunu yalnız gerçek fare oynayınca yapar; bizim gönderdiğimiz
/// olayları saymaz (Chrome'da yazdıktan sonra imleç geri gelmiyordu). Bir oyunun gizlediği imlece dokunmaz.
/// Pencere sunucusunun işlevi çalışma anında adıyla bulunur; bulunamazsa yalnız AppKit yolu denenir. Ajanın
/// imleç yetkisi genişletilmez ("SetsCursorInBackground"): öndeki uygulamanın imleç şekline karışmasın.
private let revealCursorFunction: () -> Void = {
    typealias Connection = @convention(c) () -> Int32
    typealias Reveal = @convention(c) (Int32) -> Int32
    let all = UnsafeMutableRawPointer(bitPattern: -2)
    guard let connection = dlsym(all, "_CGSDefaultConnection"),
          let symbol = dlsym(all, "CGSRevealCursor") ?? dlsym(all, "SLSRevealCursor") else { return {} }
    let id = unsafeBitCast(connection, to: Connection.self)()
    let reveal = unsafeBitCast(symbol, to: Reveal.self)
    return { _ = reveal(id) }
}()

func revealObscuredCursor() {
    NSCursor.setHiddenUntilMouseMoves(false)
    revealCursorFunction()
}

final class Injector {
    private let source = CGEventSource(stateID: .hidSystemState)
    private var capsLock = false
    private var buttons: Set<UInt8> = []
    private var keys: Set<UInt16> = []
    private var lastClick = (time: Date.distantPast, button: UInt8(0), count: Int64(0), point: CGPoint.zero)
    /// Düğme başına, basışta verilen tıklama sayısı (bırakış aynısını taşır).
    private var clickCount: [UInt8: Int64] = [:]
    /// Windows kısayolunun Mac karşılığı: basışta seçilen çeviri bırakışta da aynen kullanılır.
    private var mapped: [UInt16: Mapping] = [:]
    /// Finder'da Ctrl+X: dosyalar kopyalanır, ardından gelen Ctrl+V taşır (Cmd+Opt+V). Kesme anındaki
    /// pano sayacı: arada başka bir şey kopyalandıysa Ctrl+V yalnız yapıştırır.
    private var finderCut: Int?
    /// Cmd+V basışında sorulur: true ise tuş yutulur (Windows'ta kopyalanan dosyalar bekleniyor).
    var pasteHook: (() -> Bool)?
    /// Basışı yutulan tuş; yinelemeleri ve bırakılışı da gitmez.
    private var swallowed: Set<UInt16> = []

    var leftDown: Bool { buttons.contains(0) }
    /// Fare iPhone penceresindeyken koordinatlar bu alana (iPhone Mirroring, genel koordinat) eşlenir.
    var area: (() -> CGRect?)?
    /// Oyun fareyi kilitledi: tıklamalar imlecin bulunduğu yerde (Windows'un imleç yeri değil).
    var relative = false {
        didSet { pen = relative ? Injector.gamePen() : nil }
    }
    /// Kilitliyken gizli imlecin kalacağı yer: oyun penceresinin içi. Gönderdiğimiz olaylar imleci
    /// gerçekten taşır; serbest kalsa Dock'a ya da menü çubuğuna varır, tıklama oyunun dışına düşerdi.
    private var pen: CGRect?

    /// Öndeki uygulamanın en büyük penceresi: Dock, menü çubuğu, başlık ve ekran kenarları (gizli Dock ve
    /// menü çubuğu kenara değince açılır) dışarıda.
    private static func gamePen() -> CGRect {
        var best = CGRect.zero
        let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        for w in list {
            guard (w[kCGWindowOwnerPID as String] as? Int).map({ pid_t($0) }) == pid,
                  let b = w[kCGWindowBounds as String], let r = CGRect(dictionaryRepresentation: b as! CFDictionary),
                  r.width > 100, r.height > 100 else { continue }
            if r.width * r.height > best.width * best.height { best = r }
        }
        if best.isEmpty { best = CGDisplayBounds(CGMainDisplayID()) }
        var id = CGMainDisplayID()
        var count: UInt32 = 0
        CGGetDisplaysWithPoint(CGPoint(x: best.midX, y: best.midY), 1, &id, &count)
        let display = CGDisplayBounds(id)
        let inner = display.insetBy(dx: 8, dy: 8)
        if best.width >= display.width && best.height >= display.height { return inner }
        var usable = inner
        let key = NSDeviceDescriptionKey("NSScreenNumber")
        if let primary = NSScreen.screens.first,
           let screen = NSScreen.screens.first(where: { ($0.deviceDescription[key] as? NSNumber)?.uint32Value == id }) {
            // Cocoa'da y aşağıdan yukarı sayılır.
            let v = screen.visibleFrame
            usable = usable.intersection(CGRect(x: v.minX, y: primary.frame.maxY - v.maxY, width: v.width, height: v.height))
        }
        let body = CGRect(x: best.minX + 8, y: best.minY + 40, width: best.width - 16, height: best.height - 48)
        let area = body.intersection(usable)
        return area.isEmpty ? inner : area
    }

    /// Son gönderilen imleç yeri ve zamanı: imleç olaya uymuyorsa bir uygulama fareyi kilitlemiştir.
    private var lastPoint: CGPoint?
    private var lastMoveTime = Date.distantPast {
        didSet { Injector.moves[ObjectIdentifier(self)] = lastMoveTime }
    }
    /// Bağlı bilgisayarların fareyi en son oynattığı anlar.
    private static var moves: [ObjectIdentifier: Date] = [:]

    deinit { Injector.moves[ObjectIdentifier(self)] = nil }

    /// Az önce başka bir bilgisayar da fareyi oynattı: imlecin gönderdiğimiz yerde olmaması kilit demek değildir.
    private var othersMoving: Bool {
        Injector.moves.contains { $0.key != ObjectIdentifier(self) && Date().timeIntervalSince($0.value) < 0.5 }
    }

    /// Son 0,15 sn'de fare olayı gönderildi mi.
    var movedRecently: Bool { Date().timeIntervalSince(lastMoveTime) < 0.15 }

    /// Son fare olayının hedefi ile imlecin gerçek yeri arasındaki uzaklık (olaydan 20-150 ms sonra; yoksa nil).
    func cursorOffset() -> CGFloat? {
        let age = Date().timeIntervalSince(lastMoveTime)
        guard let target = lastPoint, age > 0.02, age < 0.15, !othersMoving, let current = CGEvent(source: nil)?.location else { return nil }
        return hypot(current.x - target.x, current.y - target.y)
    }

    /// Fare olayları imleci taşımıyor (uygulama imleci fareden ayırmış ya da sürekli ortaya çekiyor).
    func cursorDetached() -> Bool {
        // Geniş eşik: yoğun anlarda imlecin hedefin biraz gerisinde kalması kilit sayılmasın.
        (cursorOffset() ?? 0) > 100
    }

    private func moveTypes() -> (CGEventType, CGMouseButton) {
        if buttons.contains(0) { return (.leftMouseDragged, .left) }
        if buttons.contains(1) { return (.rightMouseDragged, .right) }
        if buttons.contains(2) { return (.otherMouseDragged, .center) }
        return (.mouseMoved, .left)
    }

    /// Göreli hareket (fare kilitliyken): imleç yeri + delta, oyun penceresinden çıkmadan; delta alanları
    /// oyunlar için dolu.
    func relMove(_ dx: Int16, _ dy: Int16) {
        // Kilit kalkarken yolda kalan hareketler: imleç oyunun koyduğu yerde kalsın.
        guard relative else { return }
        let current = CGEvent(source: nil)?.location ?? lastPoint ?? .zero
        let b = pen ?? area?() ?? CGDisplayBounds(CGMainDisplayID())
        let p = CGPoint(x: min(max(current.x + CGFloat(dx), b.minX), b.maxX - 1),
                        y: min(max(current.y + CGFloat(dy), b.minY), b.maxY - 1))
        let (type, button) = moveTypes()
        let e = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: p, mouseButton: button)
        e?.setIntegerValueField(.mouseEventDeltaX, value: Int64(dx))
        e?.setIntegerValueField(.mouseEventDeltaY, value: Int64(dy))
        e?.flags = flags
        e?.post(tap: .cghidEventTap)
        lastPoint = p
        lastMoveTime = Date()
    }

    /// Basılı değiştirici tuşlardan (sol/sağ ayrı) bayraklar.
    private var flags: CGEventFlags {
        var f: CGEventFlags = capsLock ? [.maskAlphaShift] : []
        for k in keys { if let m = Injector.modifier(k) { f.insert(m) } }
        if switching {
            f.remove(.maskAlternate)
            f.insert(.maskCommand)
        }
        return f
    }

    /// iPhone kipinde pencerenin yeri bilinmiyorsa (açılıyor, taşınıyor) nil: fare Mac masaüstüne gitmez.
    private func point(_ x: UInt16, _ y: UInt16) -> CGPoint? {
        let b: CGRect
        if let area {
            guard let r = area() else { return nil }
            b = r
        } else {
            b = CGDisplayBounds(CGMainDisplayID())
        }
        return CGPoint(x: min(b.minX + CGFloat(x) / 65535 * b.width, b.maxX - 1),
                       y: min(b.minY + CGFloat(y) / 65535 * b.height, b.maxY - 1))
    }

    func move(_ x: UInt16, _ y: UInt16) {
        let (type, button) = moveTypes()
        guard let p = point(x, y) else { return }
        let e = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: p, mouseButton: button)
        // Delta alanları: hareket miktarını okuyan uygulamalar (oyunlar) için. Uzun aradan sonraki ilk
        // olayda delta yok (kamera sıçramasın).
        if let last = lastPoint, Date().timeIntervalSince(lastMoveTime) < 0.3 {
            e?.setIntegerValueField(.mouseEventDeltaX, value: Int64((p.x - last.x).rounded()))
            e?.setIntegerValueField(.mouseEventDeltaY, value: Int64((p.y - last.y).rounded()))
        }
        e?.flags = flags
        e?.post(tap: .cghidEventTap)
        lastPoint = p
        lastMoveTime = Date()
    }

    func button(_ b: UInt8, down: Bool, _ x: UInt16, _ y: UInt16) {
        // Bırakış hiç düşürülmez (düğme basılı kalmasın): yer bilinmiyorsa imlecin olduğu yerde.
        // Fare kilitliyken imlecin bulunduğu yerde (oyunun imleci ortada tutmasını bozmasın).
        let here = CGEvent(source: nil)?.location
        guard let p = relative ? here : point(x, y) ?? (down ? nil : here) else { return }
        let (downType, upType, mb): (CGEventType, CGEventType, CGMouseButton) = switch b {
        case 0: (.leftMouseDown, .leftMouseUp, .left)
        case 1: (.rightMouseDown, .rightMouseUp, .right)
        default: (.otherMouseDown, .otherMouseUp, .center)
        }
        if down {
            // Çift tıklama: aynı düğme, kısa süre ve yakın nokta.
            let near = abs(p.x - lastClick.point.x) < 5 && abs(p.y - lastClick.point.y) < 5
            let count: Int64 = (lastClick.button == b && near && Date().timeIntervalSince(lastClick.time) < NSEvent.doubleClickInterval)
                ? lastClick.count + 1 : 1
            lastClick = (Date(), b, count, p)
            clickCount[b] = count
            buttons.insert(b)
        } else {
            buttons.remove(b)
        }
        let e = CGEvent(mouseEventSource: source, mouseType: down ? downType : upType, mouseCursorPosition: p, mouseButton: mb)
        e?.setIntegerValueField(.mouseEventClickState, value: clickCount[b] ?? 1)
        e?.flags = flags
        e?.post(tap: .cghidEventTap)
    }

    func scroll(dx: Int16, dy: Int16) {
        // CG'de yatay tekerleğin pozitif yönü sola; protokolde pozitif dx sağa.
        let e = CGEvent(scrollWheelEvent2Source: source, units: .pixel, wheelCount: 2, wheel1: Int32(dy), wheel2: Int32(-Int(dx)), wheel3: 0)
        e?.flags = flags
        e?.post(tap: .cghidEventTap)
    }

    private static func modifier(_ code: UInt16) -> CGEventFlags? {
        switch code {
        case 0x37, 0x36: return .maskCommand
        case 0x38, 0x3C: return .maskShift
        case 0x3A, 0x3D: return .maskAlternate
        case 0x3B, 0x3E: return .maskControl
        default: return nil
        }
    }

    /// Windows'taki Alt+Tab: Mac'in uygulama değiştiricisi Cmd ister. Alt bırakılana dek Alt yerine Cmd
    /// basılı görünür.
    private var switching = false
    private func command(_ down: Bool) {
        var f = flags
        f.remove(.maskAlternate)
        let e = CGEvent(keyboardEventSource: source, virtualKey: 0x37, keyDown: down)
        e?.type = .flagsChanged
        e?.flags = f
        e?.post(tap: .cghidEventTap)
    }

    func key(_ code: UInt16, down: Bool) {
        if switching && !down && (code == 0x3A || code == 0x3D) {
            switching = false
            command(false)
        }
        if code == Injector.kTab && down && !switching && flags.contains(.maskAlternate)
            && flags.isDisjoint(with: [.maskCommand, .maskControl]) {
            switching = true
            command(true)
        }
        if Injector.modifier(code) != nil {
            if down { keys.insert(code) } else { keys.remove(code) }
            let e = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)
            e?.type = .flagsChanged
            e?.flags = flags
            e?.post(tap: .cghidEventTap)
            if !flags.contains(.maskCommand) { holdControl(false) }
            return
        }
        if code == 0x39 { // Caps Lock: basışta durum değişir, flagsChanged olarak gider
            if down { capsLock.toggle() }
            let e = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)
            e?.type = .flagsChanged
            e?.flags = flags
            e?.post(tap: .cghidEventTap)
            return
        }
        if down {
            if swallowed.contains(code) { return }
            if code == Injector.kV, mapped[code] == nil, flags.contains(.maskCommand),
               flags.isDisjoint(with: [.maskAlternate, .maskShift, .maskControl]), pasteHook?() == true {
                finderCut = nil
                swallowed.insert(code)
                return
            }
            // Ctrl+Q Windows'ta uygulamayı kapatmaz, Mac'te Cmd+Q kapatır: uygulamaya hiç gitmez.
            // Minecraft'ta Ctrl+Q elindeki yığını atar.
            if code == Injector.kQ, mapped[code] == nil, flags.contains(.maskCommand),
               flags.isDisjoint(with: [.maskAlternate, .maskControl]) {
                guard !switching, Injector.javaInFront() else {
                    swallowed.insert(code)
                    return
                }
                holdControl(true)
            }
        } else if swallowed.remove(code) != nil {
            return
        }
        if down { keys.insert(code) } else { keys.remove(code) }
        let m: Mapping
        if down {
            // Basılı tutulup yinelenen tuş ilk basıştaki çeviriyi korur.
            m = mapped[code] ?? translate(code)
            mapped[code] = m
        } else {
            m = mapped.removeValue(forKey: code) ?? Mapping(code)
        }
        var f = flags
        f.subtract(m.remove)
        f.formUnion(m.add)
        let e = CGEvent(keyboardEventSource: source, virtualKey: m.code, keyDown: down)
        e?.flags = f
        e?.post(tap: .cghidEventTap)
    }

    /// Java oyunları (Minecraft) Ctrl'yi olayın bayrağından değil tuşun durumundan okur: Ctrl+Q'dan sonra
    /// Ctrl (Mac'e gelen Cmd) bırakılana dek gerçek Control da basılı tutulur. Cmd'ye atanmış eğilme sürer.
    private var controlHeld = false
    private func holdControl(_ down: Bool) {
        guard controlHeld != down else { return }
        controlHeld = down
        let e = CGEvent(keyboardEventSource: source, virtualKey: 0x3B, keyDown: down)
        e?.type = .flagsChanged
        e?.flags = down ? flags.union(.maskControl) : flags
        e?.post(tap: .cghidEventTap)
    }

    /// Öndeki uygulama doğrudan java ile mi çalışıyor (Minecraft)?
    private static func javaInFront() -> Bool {
        guard let app = NSWorkspace.shared.frontmostApplication else { return false }
        return app.executableURL?.lastPathComponent == "java" || app.bundleIdentifier?.hasPrefix("com.azul.zulu") == true
    }

    /// Beklenen dosyalar panoya kondu: yutulan Cmd+V şimdi basılır.
    func paste() {
        for down in [true, false] {
            let e = CGEvent(keyboardEventSource: source, virtualKey: Injector.kV, keyDown: down)
            e?.flags = .maskCommand
            e?.post(tap: .cghidEventTap)
        }
    }

    struct Mapping {
        var code: UInt16
        var add: CGEventFlags = []
        var remove: CGEventFlags = []
        init(_ code: UInt16, add: CGEventFlags = [], remove: CGEventFlags = []) {
            self.code = code
            self.add = add
            self.remove = remove
        }
    }

    // Mac tuş kodları (kVK_*)
    private static let kReturn: UInt16 = 0x24, kEnter: UInt16 = 0x4C, kTab: UInt16 = 0x30, kBackspace: UInt16 = 0x33
    private static let kDelete: UInt16 = 0x75, kHome: UInt16 = 0x73, kEnd: UInt16 = 0x77, kF2: UInt16 = 0x78, kF4: UInt16 = 0x76
    private static let kLeft: UInt16 = 0x7B, kRight: UInt16 = 0x7C, kDown: UInt16 = 0x7D, kUp: UInt16 = 0x7E
    private static let kC: UInt16 = 0x08, kD: UInt16 = 0x02, kI: UInt16 = 0x22, kV: UInt16 = 0x09, kW: UInt16 = 0x0D
    private static let kX: UInt16 = 0x07, kY: UInt16 = 0x10, kZ: UInt16 = 0x06, kOpenBracket: UInt16 = 0x21, kCloseBracket: UInt16 = 0x1E
    private static let kQ: UInt16 = 0x0C, kH: UInt16 = 0x04, kM: UInt16 = 0x2E
    /// Finder'da dosya işlemine çevrilen tuşlar (öbür tuşlarda odak sorulmaz).
    private static let finderKeys: Set<UInt16> = [kDelete, kD, kReturn, kEnter, kF2, kBackspace, kUp, kX, kC, kV]

    /// Windows alışkanlığı → Mac karşılığı. Windows'ta Ctrl Mac'e Cmd, Alt Option, Windows tuşu
    /// Control olarak gelir; burada Windows'taki anlamı korunacak biçimde tuş/değiştirici değişir.
    /// Finder'da dosya işlemleri (Delete çöpe atar, Enter açar, F2 yeniden adlandırır), yazı
    /// alanlarında satır başı/sonu, her yerde kelime atlama ve geri al/yinele.
    private func translate(_ code: UInt16) -> Mapping {
        if switching { return Mapping(code) } // uygulama değiştirici açık: Tab, Shift+Tab, oklar, Esc
        typealias K = Injector
        let f = flags
        let cmd = f.contains(.maskCommand), opt = f.contains(.maskAlternate), shift = f.contains(.maskShift)
        if f.contains(.maskControl) { return Mapping(code) } // Windows tuşuyla basılanlar olduğu gibi
        // Odak yalnız gerektiğinde sorulur (Erişilebilirlik çağrısı).
        var textCache: Bool?
        func text() -> Bool {
            if textCache == nil { textCache = Injector.focusIsText() }
            return textCache!
        }
        let finder = NSWorkspace.shared.frontmostApplication?.bundleIdentifier == "com.apple.finder"
        if finder && K.finderKeys.contains(code) && Injector.finderFileViewFocused() {
            switch code {
            case K.kDelete where !cmd && !opt:
                // Delete: çöpe at; Shift+Delete: kalıcı sil (Finder yine onay sorar).
                return shift ? Mapping(K.kBackspace, add: [.maskCommand, .maskAlternate], remove: [.maskShift])
                             : Mapping(K.kBackspace, add: [.maskCommand])
            case K.kD where cmd && !opt && !shift:
                return Mapping(K.kBackspace)
            case K.kReturn where !cmd && !opt && !shift, K.kEnter where !cmd && !opt && !shift:
                return Mapping(K.kDown, add: [.maskCommand])
            case K.kReturn where opt && !cmd, K.kEnter where opt && !cmd:
                return Mapping(K.kI, add: [.maskCommand], remove: [.maskAlternate])
            case K.kF2 where !cmd && !opt && !shift:
                return Mapping(K.kReturn)
            case K.kBackspace where !cmd && !opt && !shift:
                return Mapping(K.kOpenBracket, add: [.maskCommand])
            case K.kUp where opt && !cmd:
                return Mapping(K.kUp, add: [.maskCommand], remove: [.maskAlternate])
            case K.kX where cmd && !opt && !shift:
                finderCut = NSPasteboard.general.changeCount
                return Mapping(K.kC)
            case K.kC where cmd && !opt:
                finderCut = nil
            case K.kV where cmd && !opt && !shift:
                // Yalnız kesmenin kopyası panodaysa (sayaç bir arttı) taşınır.
                defer { finderCut = nil }
                if let base = finderCut, NSPasteboard.general.changeCount == base + 1 {
                    return Mapping(K.kV, add: [.maskAlternate])
                }
            default:
                break
            }
        }
        switch code {
        case K.kLeft where cmd && !opt, K.kRight where cmd && !opt,
             K.kBackspace where cmd && !opt, K.kDelete where cmd && !opt:
            // Ctrl+ok / Ctrl+Backspace / Ctrl+Delete: kelime kelime.
            return Mapping(code, add: [.maskAlternate], remove: [.maskCommand])
        case K.kQ where cmd && !opt && K.javaInFront():
            return Mapping(code, add: [.maskControl], remove: [.maskCommand])
        case K.kH where cmd && !opt && K.javaInFront(), K.kM where cmd && !opt && K.javaInFront():
            // Oyunda Ctrl ile eğilirken harita vb. tuşlar pencereyi gizlemesin (Cmd+H / Cmd+M).
            return Mapping(code, remove: [.maskCommand])
        case K.kY where cmd && !opt && !shift:
            return Mapping(K.kZ, add: [.maskShift])
        case K.kTab where cmd && !opt:
            return Mapping(K.kTab, add: [.maskControl], remove: [.maskCommand])
        case K.kHome where cmd && !opt, K.kEnd where cmd && !opt:
            // Ctrl+Home/End: metnin başı/sonu.
            return text() ? Mapping(code == K.kHome ? K.kUp : K.kDown) : Mapping(code, remove: [.maskCommand])
        case K.kHome where !opt, K.kEnd where !opt:
            return text() ? Mapping(code == K.kHome ? K.kLeft : K.kRight, add: [.maskCommand]) : Mapping(code)
        case K.kLeft where opt && !cmd, K.kRight where opt && !cmd:
            // Alt+ok: geri/ileri (yazı alanında Option+ok kelime atlar, dokunulmaz).
            return text() ? Mapping(code)
                          : Mapping(code == K.kLeft ? K.kOpenBracket : K.kCloseBracket, add: [.maskCommand], remove: [.maskAlternate])
        case K.kF4 where opt && !cmd:
            return Mapping(K.kW, add: [.maskCommand], remove: [.maskAlternate])
        case K.kF4 where cmd && !opt:
            return Mapping(K.kW)
        default:
            return Mapping(code)
        }
    }

    /// Finder'da odak bir dosya görünümünde mi (simge, liste, sütun görünümü ya da Masaüstü)? Yalnız
    /// bilinen roller ve olağan bir Finder penceresi (diyalog/sayfa değil) kabul edilir; herhangi bir
    /// Erişilebilirlik çağrısı başarısızsa hayır: Delete dosya silmeye, Enter açmaya dönmez.
    private static func finderFileViewFocused() -> Bool {
        let system = AXUIElementCreateSystemWide()
        AXUIElementSetMessagingTimeout(system, 0.15)
        var focused: CFTypeRef?
        guard AXUIElementCopyAttributeValue(system, kAXFocusedUIElementAttribute as CFString, &focused) == .success,
              let f = focused, CFGetTypeID(f) == AXUIElementGetTypeID() else { return false }
        let element = f as! AXUIElement
        var role: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXRoleAttribute as CFString, &role) == .success,
              let r = role as? String,
              ["AXList", "AXOutline", "AXBrowser", "AXTable", "AXScrollArea", "AXGroup"].contains(r) else { return false }
        var window: CFTypeRef?
        let ws = AXUIElementCopyAttributeValue(element, kAXWindowAttribute as CFString, &window)
        // Masaüstü simgelerinin bir penceresi yoktur.
        if ws == .noValue || ws == .attributeUnsupported { return true }
        guard ws == .success, let w = window, CFGetTypeID(w) == AXUIElementGetTypeID() else { return false }
        var subrole: CFTypeRef?
        guard AXUIElementCopyAttributeValue(w as! AXUIElement, kAXSubroleAttribute as CFString, &subrole) == .success else { return false }
        return (subrole as? String) == (kAXStandardWindowSubrole as String)
    }

    /// Klavye odağı yazı yazılan bir alanda mı? Odak öğrenilemezse (izin yok, yanıt yok) evet
    /// sayılır: dosya silme gibi çeviriler yanlışlıkla yazı alanında çalışmasın.
    private static func focusIsText() -> Bool {
        let system = AXUIElementCreateSystemWide()
        AXUIElementSetMessagingTimeout(system, 0.15)
        var focused: CFTypeRef?
        let status = AXUIElementCopyAttributeValue(system, kAXFocusedUIElementAttribute as CFString, &focused)
        if status == .noValue { return false }
        guard status == .success, let f = focused, CFGetTypeID(f) == AXUIElementGetTypeID() else { return true }
        let element = f as! AXUIElement
        var role: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXRoleAttribute as CFString, &role) == .success else { return true }
        if let r = role as? String, ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField"].contains(r) { return true }
        var subrole: CFTypeRef?
        AXUIElementCopyAttributeValue(element, kAXSubroleAttribute as CFString, &subrole)
        if (subrole as? String) == "AXSearchField" { return true }
        var settable: DarwinBoolean = false
        var range: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, &range) == .success
            && AXUIElementIsAttributeSettable(element, kAXValueAttribute as CFString, &settable) == .success
            && settable.boolValue
    }

    /// Oturum biterken basılı kalan her şey bırakılır.
    func releaseAll() {
        for k in keys { key(k, down: false) }
        for b in buttons {
            let p = CGEvent(source: nil)?.location ?? .zero
            let t: CGEventType = b == 0 ? .leftMouseUp : b == 1 ? .rightMouseUp : .otherMouseUp
            CGEvent(mouseEventSource: source, mouseType: t, mouseCursorPosition: p, mouseButton: b == 0 ? .left : b == 1 ? .right : .center)?
                .post(tap: .cghidEventTap)
        }
        buttons.removeAll()
        keys.removeAll()
        mapped.removeAll()
        swallowed.removeAll()
        holdControl(false)
    }
}

// MARK: - Dosya aktarımı

/// Windows'tan gelmekte olan bir dosya: önce geçici dosyaya yazılır, bitince yerine taşınır.
final class IncomingFile {
    let batch: UInt32
    let temp: URL
    let target: URL?
    let handle: FileHandle?
    var remaining: UInt64

    init(batch: UInt32, temp: URL, target: URL?, handle: FileHandle?, remaining: UInt64) {
        self.batch = batch
        self.temp = temp
        self.target = target
        self.handle = handle
        self.remaining = remaining
    }
}

struct IncomingBatch {
    var dest: URL
    /// Gelen en üst düzey ad → hedefte çakışmayan ad ("Rapor 2.pdf" gibi).
    var names: [String: String] = [:]
    var done: UInt16 = 0
    /// Yapıştırma için hazırlık klasörüne gelen toplu iş; bir dosyası yerine konamadı mı.
    var staged = false
    var failed = false
}

enum Files {
    static let maxItems = 2000
    static let chunk = 60_000

    static var desktop: URL { FileManager.default.urls(for: .desktopDirectory, in: .userDomainMask)[0] }

    /// Windows'tan gelen göreli adın parçaları; "..", boş parça, mutlak yol kabul edilmez.
    static func safeParts(_ name: String) -> [String]? {
        let parts = name.split(separator: "/", omittingEmptySubsequences: false).map(String.init)
        guard !parts.isEmpty, parts.count <= 33 else { return nil }
        for p in parts where p.isEmpty || p == "." || p == ".." || p.contains(":") || p.unicodeScalars.contains(where: { $0.value < 0x20 }) {
            return nil
        }
        return parts
    }

    /// Windows dosya adlarında olamayan karakterler "_" olur.
    static func windowsSafe(_ part: String) -> String {
        let bad = Set("\\:<>\"|?*")
        let s = String(part.map { bad.contains($0) || ($0.unicodeScalars.first?.value ?? 32) < 0x20 ? "_" : $0 })
        let trimmed = s.replacingOccurrences(of: "[ .]+$", with: "", options: .regularExpression)
        if trimmed.isEmpty { return "_" }
        let stem = (trimmed.split(separator: ".").first.map(String.init) ?? "").uppercased()
        let reserved = ["CON", "PRN", "AUX", "NUL"].contains(stem)
            || (stem.count == 4 && (stem.hasPrefix("COM") || stem.hasPrefix("LPT")) && stem.last!.isNumber)
        return reserved ? "_" + trimmed : trimmed
    }

    /// `dir` içinde `name` boştaysa kendisi, doluysa Finder gibi "ad 2.uzantı".
    static func unique(_ name: String, in dir: URL) -> String {
        let fm = FileManager.default
        if !fm.fileExists(atPath: dir.appendingPathComponent(name).path) { return name }
        let ext = (name as NSString).pathExtension
        let stem = (name as NSString).deletingPathExtension
        for i in 2..<10_000 {
            let candidate = ext.isEmpty ? "\(stem) \(i)" : "\(stem) \(i).\(ext)"
            if !fm.fileExists(atPath: dir.appendingPathComponent(candidate).path) { return candidate }
        }
        return name
    }

    /// Başka bilgisayardan gelen dosya: Gatekeeper açılışta indirilmiş dosya gibi denetler.
    static func quarantine(_ url: URL) {
        let value = String(format: "0081;%08lx;Ayna;", Int(Date().timeIntervalSince1970))
        _ = value.withCString { setxattr(url.path, "com.apple.quarantine", $0, strlen($0), 0, 0) }
    }

    /// Ekrandaki bir noktaya bırakılan dosyaların klasörü: noktadaki en üst pencere bir Finder
    /// penceresiyse onun klasörü, değilse Masaüstü. Finder'a sormak Otomasyon izni ister (bir kez).
    static func dropFolder(at point: CGPoint) -> URL {
        guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
        else { return desktop }
        var topIsFinder = false
        for w in list {
            guard (w[kCGWindowLayer as String] as? Int) == 0,
                  let bounds = w[kCGWindowBounds as String],
                  let r = CGRect(dictionaryRepresentation: bounds as! CFDictionary), r.contains(point) else { continue }
            let pid = (w[kCGWindowOwnerPID as String] as? Int).map { pid_t($0) } ?? 0
            topIsFinder = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier == "com.apple.finder"
            break
        }
        guard topIsFinder else { return desktop }
        let script = """
        tell application "Finder"
            set out to ""
            repeat with w in (every Finder window)
                try
                    set b to bounds of w
                    set out to out & ((item 1 of b) as text) & "," & ((item 2 of b) as text) & "," & ((item 3 of b) as text) & "," & ((item 4 of b) as text) & "," & (POSIX path of (target of w as alias)) & linefeed
                end try
            end repeat
            return out
        end tell
        """
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        proc.arguments = ["-e", script]
        let pipe = Pipe()
        proc.standardOutput = pipe
        proc.standardError = FileHandle.nullDevice
        guard (try? proc.run()) != nil else { return desktop }
        // İzin sorusu yanıtsız kalırsa dosyalar Masaüstü'ne gider. Uzun beklenmez: gelen veri birikince
        // Windows 15 sn'de bağlantıyı koparır.
        DispatchQueue.global().asyncAfter(deadline: .now() + 8) { if proc.isRunning { proc.terminate() } }
        let out = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        proc.waitUntilExit()
        // Finder pencereleri önden arkaya sıralı gelir; noktayı içeren ilk pencere.
        for line in out.split(separator: "\n") {
            let f = line.split(separator: ",", maxSplits: 4).map(String.init)
            guard f.count == 5, let l = Double(f[0]), let t = Double(f[1]), let r = Double(f[2]), let b = Double(f[3]),
                  CGRect(x: l, y: t, width: r - l, height: b - t).contains(point) else { continue }
            var isDir: ObjCBool = false
            if FileManager.default.fileExists(atPath: f[4], isDirectory: &isDir), isDir.boolValue {
                return URL(fileURLWithPath: f[4], isDirectory: true)
            }
            break
        }
        return desktop
    }

    /// Sürüklenen öğeler: dosyalar ve klasörlerin içindeki dosyalar (bağlantılar atlanır),
    /// göreli adlarla ("Klasör/alt/dosya.txt").
    static func expand(_ urls: [URL]) -> [(url: URL, name: String, size: UInt64)] {
        var out: [(url: URL, name: String, size: UInt64)] = []
        let fm = FileManager.default
        let keys: [URLResourceKey] = [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey]
        for u in urls {
            let top = windowsSafe(u.lastPathComponent)
            guard let v = try? u.resourceValues(forKeys: Set(keys + [.isDirectoryKey])), v.isSymbolicLink != true else { continue }
            if v.isRegularFile == true {
                out.append((u, top, UInt64(v.fileSize ?? 0)))
            } else if v.isDirectory == true, let en = fm.enumerator(at: u, includingPropertiesForKeys: keys) {
                let base = u.standardizedFileURL.path
                for case let f as URL in en {
                    guard out.count < maxItems else { return out }
                    guard let fv = try? f.resourceValues(forKeys: Set(keys)), fv.isRegularFile == true, fv.isSymbolicLink != true,
                          f.lastPathComponent != ".DS_Store" else { continue }
                    let path = f.standardizedFileURL.path
                    guard path.hasPrefix(base + "/") else { continue }
                    let rel = path.dropFirst(base.count + 1).split(separator: "/").map { windowsSafe(String($0)) }
                    out.append((f, ([top] + rel).joined(separator: "/"), UInt64(fv.fileSize ?? 0)))
                }
            }
            if out.count >= maxItems { break }
        }
        return Array(out.prefix(maxItems))
    }
}

// MARK: - Ana ekranı koruyan yedek ekran

/// Monitörsüz Mac'te macOS'un kendi sahte ekranı ilk sanal ekran eklenince kalkar ve masaüstü o sanal
/// ekrana geçer. Sanal ekran isteyen her kullanıcı (iPhone kipi, ek ekranlar) önce bunu ister: özgün
/// boyutta bir yedek ekran açılır; özgün ekran kalkarsa (monitörsüz Mac) yedek ana ekran olarak kalır,
/// kalkmazsa (monitörlü Mac) 2 sn'de kapatılır. Son kullanıcı bırakınca yedek de kalkar.
enum MainKeeper {
    private static var users = 0
    private(set) static var standIn: CGVirtualDisplay?
    private static var original: CGDirectDisplayID = 0
    private static var since = Date()
    private static var settled = true
    /// Ek ekranların yeri (ana ekrana göre) ve ana ekranların sağına konan görünmez ekranlar.
    static var origins: [CGDirectDisplayID: CGPoint] = [:]
    static var hidden: Set<CGDirectDisplayID> = []
    /// Kalite ayarının istediği ana ekran kipi (nil: özgün boyut, Retina'sız).
    typealias Mode = (pixels: (Int, Int), hiDPI: Bool, hz: Double)
    /// Her oturumun istediği kip. Ekran ortaktır: en büyük boyut ve en yüksek hız geçerli olur.
    private static var wishes: [ObjectIdentifier: Mode] = [:]
    static func wish(_ owner: AnyObject, _ mode: Mode?) { wishes[ObjectIdentifier(owner)] = mode }
    static var preferred: Mode? {
        var best: Mode?
        for mode in wishes.values {
            guard let b = best else {
                best = mode
                continue
            }
            let big = mode.pixels.0 > b.pixels.0 ? mode : b
            best = (pixels: big.pixels, hiDPI: big.hiDPI, hz: max(mode.hz, b.hz))
        }
        return best
    }
    static var inUse: Bool { users > 0 }
    /// Ek ekranları açmış olan oturum: aynı anda bir bilgisayar kullanır (ekran yerleri ve kimlikleri ortak).
    static weak var screensOwner: AnyObject?
    private static var originalSize = (1920, 1080)

    private static var pending = false
    /// Bizim sanal ekranlarımızın üretici numarası ("AY").
    static let vendor: UInt32 = 0x4159

    /// Son kullanıcı bıraktıktan sonra yedeğin kalkması (kısa süre beklenir: kopan bağlantı geri gelince
    /// masaüstü iki kez yer değiştirmesin, çözünürlük korunsun).
    private static var removal: DispatchWorkItem?

    static func acquire() {
        users += 1
        guard users == 1 else { return }
        if removal != nil, standIn != nil {
            // Az önce bırakılan yedek hâlâ duruyor: olduğu gibi sürer.
            removal?.cancel()
            removal = nil
            // Yeni oturum kalite istemezse eski oturumun kipi kalmasın.
            DispatchQueue.main.asyncAfter(deadline: .now() + 3) {
                if users > 0, standIn != nil, !modeIsRight { applyMode() }
            }
            return
        }
        since = Date()
        settled = false
        pending = true
    }

    /// Özgün ekran belirlenip yedek açılır. Az önce bırakılan sanal ekranlarımız henüz kalkmadıysa ana
    /// ekran onlardan biri görünebilir: kalkmaları beklenir (en çok 3 sn).
    private static func begin() -> Bool {
        let main = CGMainDisplayID()
        if CGDisplayVendorNumber(main) == vendor && Date().timeIntervalSince(since) < 10 { return false }
        pending = false
        original = main
        since = Date()
        guard CGDisplayIsBuiltin(original) == 0 else {
            settled = true
            return true
        }
        let mode = CGDisplayCopyDisplayMode(original)
        let size = (mode?.width ?? 1920, mode?.height ?? 1080)
        originalSize = size
        let want: Mode = preferred ?? (pixels: size, hiDPI: false, hz: 60)
        appliedHz = want.hz
        // 96 dpi: bir piksel yaklaşık 0,26 mm. Kip sonradan 4K'ya kadar değiştirilebilsin.
        func open(_ list: [CGVirtualDisplayMode]) -> CGVirtualDisplay? {
            PhoneMirror.makeDisplay(name: "Ayna Mac", product: 2, pixels: want.pixels, hiDPI: want.hiDPI,
                                    millimeters: CGSize(width: Double(size.0) * 0.26, height: Double(size.1) * 0.26),
                                    maxPixels: (3840, 2160), modes: list)
        }
        standIn = open(modes(want))
        if standIn == nil && want.hz > 60 { standIn = open(modes((pixels: want.pixels, hiDPI: want.hiDPI, hz: 60))) }
        if standIn == nil { settled = true }
        return true
    }

    /// Retina'da kip nokta boyutuyla da verilir: macOS iki kat pikselli kipi ondan türetir (yalnız piksel
    /// boyutu verilince Retina kipi oluşmuyor, her şey yarı boyda kalıyordu).
    /// 120 Hz'te 60 da sunulur: macOS 120'yi kabul etmezse ekran yine açılır.
    private static func modes(_ want: Mode) -> [CGVirtualDisplayMode] {
        let (w, h) = want.pixels
        var list: [CGVirtualDisplayMode] = []
        for hz in want.hz > 60 ? [want.hz, 60.0] : [60.0] {
            if want.hiDPI { list.append(CGVirtualDisplayMode(width: UInt32(w / 2), height: UInt32(h / 2), refreshRate: hz)) }
            list.append(CGVirtualDisplayMode(width: UInt32(w), height: UInt32(h), refreshRate: hz))
        }
        return list
    }

    /// Yedek ekrana en son verilen hız (ekran kendi hızını bildirmeyebilir).
    private static var appliedHz = 60.0

    /// Yedek ekran açıksa istenen kipe geçer (pencereler yerinde kalır, yalnız çözünürlük değişir).
    @discardableResult
    static func applyMode() -> Bool {
        guard let standIn else { return true }
        let mode: Mode = preferred ?? (pixels: originalSize, hiDPI: false, hz: 60)
        // 2K ile 4K arasında masaüstü aynıdır, yalnız akış değişir.
        if modeIsRight && appliedHz == mode.hz {
            watchMode()
            return true
        }
        appliedHz = mode.hz
        let settings = CGVirtualDisplaySettings()
        settings.hiDPI = mode.hiDPI ? 1 : 0
        settings.modes = modes(mode)
        var ok = standIn.apply(settings)
        if !ok && mode.hz > 60 {
            settings.modes = modes((pixels: mode.pixels, hiDPI: mode.hiDPI, hz: 60))
            ok = standIn.apply(settings)
        }
        // Kip listesi yenilenince istenen kip açıkça seçilir.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { selectMode() }
        watchMode()
        return ok
    }

    /// macOS bir ekran için en son kullanılan çözünürlüğü hatırlayıp geri yükler (2K istense de 1920×1080
    /// açılıyordu): istenen kip listeden bulunup açıkça seçilir.
    static func selectMode() {
        guard let id = standIn?.displayID, CGDisplayIsActive(id) != 0, !modeIsRight else { return }
        let all = allModes(id)
        var found = all.first(where: { isWanted($0) })
        if found == nil {
            // 120 Hz yok: aynı görüntünün 60 Hz'i (zaten oysa dokunulmaz).
            if let now = CGDisplayCopyDisplayMode(id), isWanted(now, anyRate: true) { return }
            found = all.first(where: { isWanted($0, anyRate: true) }) ?? sameSize(id, all)
        }
        guard let mode = found else { return }
        // Kalıcı seçilir: macOS'un bu ekran için hatırladığı kip de bu olsun, eskisini geri yüklemesin.
        var config: CGDisplayConfigRef?
        guard CGBeginDisplayConfiguration(&config) == .success else { return }
        _ = CGConfigureDisplayWithDisplayMode(config, id, mode, nil)
        if CGCompleteDisplayConfiguration(config, .permanently) != .success { CGDisplaySetDisplayMode(id, mode, nil) }
    }

    /// macOS hatırladığı kipi birkaç saniye sonra da geri yükleyebilir (2K istenip 1920×1080'de kalıyordu): bir
    /// dakika boyunca denetlenir, en çok 4 kez düzeltilir (ekran sürekli titremesin).
    private static var modeTimer: Timer?
    private static var modeTicks = 0
    private static var modeFixes = 0
    private static func watchMode() {
        modeTimer?.invalidate()
        modeTicks = 0
        modeFixes = 0
        let t = Timer(timeInterval: 3, repeats: true) { timer in
            modeTicks += 1
            guard users > 0, standIn != nil, modeTicks <= 20, modeFixes < 4 else {
                timer.invalidate()
                return
            }
            if !modeIsRight {
                modeFixes += 1
                selectMode()
            }
        }
        RunLoop.main.add(t, forMode: .common)
        modeTimer = t
    }

    /// Yedek açıkken Mac'e gerçek monitör takıldı: yedek kalkar, pencereler görünmeyen ekranda kalmaz.
    /// Gerçek monitörün üretici numarası 16 bitliktir (EDID); macOS'un sahte ekranınınki değildir.
    static func dropIfMonitor() -> Bool {
        guard settled, let id = standIn?.displayID, CGDisplayIsActive(id) != 0,
              activeDisplays().contains(where: {
                  let v = CGDisplayVendorNumber($0)
                  return v != vendor && v > 0 && v < 0xFFFF
              }) else { return false }
        standIn = nil
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { arrange() }
        return true
    }

    private static func allModes(_ id: CGDirectDisplayID) -> [CGDisplayMode] {
        let options = [kCGDisplayShowDuplicateLowResolutionModes as String: true] as CFDictionary
        return CGDisplayCopyAllDisplayModes(id, options) as? [CGDisplayMode] ?? []
    }

    /// Retina kipi yoksa aynı nokta boyutundaki kip: yazılar küçülmez.
    private static func sameSize(_ id: CGDirectDisplayID, _ all: [CGDisplayMode]) -> CGDisplayMode? {
        guard let want = preferred else { return nil }
        let scale = want.hiDPI ? 2 : 1
        let (w, h) = (want.pixels.0 / scale, want.pixels.1 / scale)
        if let now = CGDisplayCopyDisplayMode(id), now.width == w, now.height == h { return nil }
        return all.first(where: { $0.width == w && $0.height == h })
    }

    private static func isWanted(_ m: CGDisplayMode, anyRate: Bool = false) -> Bool {
        let want: Mode = preferred ?? (pixels: originalSize, hiDPI: false, hz: 60)
        let scale = want.hiDPI ? 2 : 1
        // Sanal ekran hızını bildirmeyebilir (0).
        let rateOK = anyRate || m.refreshRate == 0 || abs(m.refreshRate - want.hz) < 2
        return rateOK && m.width == want.pixels.0 / scale && m.height == want.pixels.1 / scale && m.pixelWidth == want.pixels.0
    }

    private static var modeIsRight: Bool {
        guard let id = standIn?.displayID, let current = CGDisplayCopyDisplayMode(id) else { return false }
        return isWanted(current)
    }

    /// Ana ekranın şu anki gerçek piksel boyutu (günlük için).
    static var currentPixels: String {
        let size = CGDisplayCopyDisplayMode(CGMainDisplayID()).map { "\($0.pixelWidth)×\($0.pixelHeight) piksel, \($0.width)×\($0.height) nokta, \(Int($0.refreshRate.rounded())) Hz" } ?? "?"
        var missing = ""
        if let id = standIn?.displayID, !modeIsRight {
            let list = allModes(id).prefix(16).map { "\($0.width)×\($0.height)/\($0.pixelWidth)@\(Int($0.refreshRate.rounded()))" }
            missing = "; istenen kip seçilemedi, kipler: " + list.joined(separator: " ")
        }
        let role = standIn == nil ? "yedek yok" : standIn?.displayID == CGMainDisplayID() ? "yedek ekran" : "yedek ana ekran değil"
        return "\(size) (\(role), \(activeDisplays().count) ekran)\(missing)"
    }

    static func release() {
        guard users > 0 else { return }
        users -= 1
        guard users == 0 else { return }
        origins = [:]
        hidden = []
        pending = false
        guard standIn != nil, settled else {
            standIn = nil
            settled = true
            return
        }
        removal?.cancel()
        let work = DispatchWorkItem {
            removal = nil
            guard users == 0 else { return }
            standIn = nil
        }
        removal = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 12, execute: work)
    }

    /// Yedek ekranın sonucu belli mi (true: başka sanal ekran eklenebilir).
    static func ready() -> Bool {
        if pending && !begin() { return false }
        if settled { return true }
        guard let standIn else {
            settled = true
            return true
        }
        let waited = Date().timeIntervalSince(since)
        if !activeDisplays().contains(original) {
            settled = CGDisplayIsActive(standIn.displayID) != 0 || waited > 5
            if settled {
                selectMode()
                watchMode()
            }
            return settled
        }
        // "Özgün" ekran kalkmakta olan eski sanal ekranımızsa Mac'te monitör var demek değildir.
        guard waited > (CGDisplayVendorNumber(original) == vendor ? 15 : 2) else { return false }
        self.standIn = nil
        settled = true
        return true
    }

    static func activeDisplays() -> [CGDirectDisplayID] {
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        var count: UInt32 = 0
        _ = CGGetActiveDisplayList(16, &ids, &count)
        return Array(ids.prefix(Int(count)))
    }

    /// Ana ekran (yedek varsa o) 0,0'da; ek ekranlar Windows'taki yerlerinde; görünmez ekranlar hepsinin
    /// sağında (fare oraya kendiliğinden kaymaz, masaüstü oraya geçmez).
    static func arrange() {
        // Yedek yoksa ana ekran Mac'in kendi ekranıdır (listenin ilki ana ekrandır), bizimkiler olmaz.
        let main = standIn?.displayID ?? activeDisplays().first(where: { CGDisplayVendorNumber($0) != vendor }) ?? CGMainDisplayID()
        guard CGMainDisplayID() != main || !origins.isEmpty || !hidden.isEmpty else { return }
        var right = CGDisplayBounds(main).width
        for (id, p) in origins where id != main {
            right = max(right, p.x + CGDisplayBounds(id).width)
        }
        var config: CGDisplayConfigRef?
        guard CGBeginDisplayConfiguration(&config) == .success else { return }
        _ = CGConfigureDisplayOrigin(config, main, 0, 0)
        for (id, p) in origins where id != main {
            _ = CGConfigureDisplayOrigin(config, id, Int32(p.x), Int32(p.y))
        }
        for id in hidden {
            _ = CGConfigureDisplayOrigin(config, id, Int32(right), 0)
            right += CGDisplayBounds(id).width
        }
        _ = CGCompleteDisplayConfiguration(config, .forSession)
    }
}

// MARK: - iPhone Mirroring (görünmez ekranda)

/// iPhone Mirroring'i Mac'in hiçbir monitöründe görünmeyen bir sanal ekranda açar; yalnız o ekranın
/// pencereye düşen bölümü Windows'a gönderilir. Bitince uygulama kapatılır; sanal ekran ancak uygulama
/// gerçekten kapandıktan sonra kaldırılır (önce kalksa pencere ana ekrana düşerdi).
final class PhoneMirror {
    static let bundleID = "com.apple.ScreenContinuity"
    /// Uygulamanın kapanmasını bekleyen sanal ekranlar.
    private static var parked: [CGVirtualDisplay] = []
    /// Açık olan (bir anda bir bilgisayarın).
    static weak var current: PhoneMirror?
    private var display: CGVirtualDisplay?
    /// Ana ekranı koruyan yedek ekran istendi (MainKeeper); bırakılması iPhone Mirroring kapanınca.
    private var acquired = false
    private var mainChecked = false
    private var appURL: URL?
    private var timer: Timer?
    private let started = Date()
    /// Açılış isteği sonuçlandı (o zamana dek uygulama listede görünmeyebilir).
    private var openFinished = false
    private var seenRunning = false
    private var moveStarted: Date?
    private var windowID: CGWindowID?
    /// En son bildirilen bölge (ekrana göre) ve iki ölçümdür aynı kalan aday (boyut animasyonu biter).
    private var reported = CGRect.null
    private var candidate = CGRect.null
    private var lookingUp = false
    private var finished = false
    /// Pencerenin şu anki yeri (genel koordinat); fare buna eşlenir. Bilinmiyorsa nil.
    private(set) var frame: CGRect?
    /// Sanal ekranın piksel/nokta oranı.
    private var scale: CGFloat = 2
    let onReady: (SCDisplay, CGRect, CGFloat) -> Void
    let onError: (String) -> Void

    init(onReady: @escaping (SCDisplay, CGRect, CGFloat) -> Void, onError: @escaping (String) -> Void) {
        self.onReady = onReady
        self.onError = onError
    }

    func start() {
        guard AXIsProcessTrusted() else {
            fail(L("Erişilebilirlik izni gerekli (Sistem Ayarları > Gizlilik ve Güvenlik > Erişilebilirlik > Ayna).", "Accessibility permission is required (System Settings > Privacy & Security > Accessibility > Ayna)."))
            return
        }
        guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: Self.bundleID) else {
            fail(L("Bu Mac'te iPhone Mirroring yok (macOS 15 Sequoia ve Apple çipli Mac gerekir).", "iPhone Mirroring is not available on this Mac (requires macOS 15 Sequoia and an Apple silicon Mac)."))
            return
        }
        appURL = url
        // Ortak kip: Mac'te bir uyarı penceresi açıkken de işler (yoksa kip "açılıyor"da kalır).
        let t = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in self?.tick() }
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }

    /// Görünmez ekranı açar ve iPhone Mirroring'i başlatır.
    private func openHidden() {
        guard let url = appURL else { return }
        guard let d = Self.makeDisplay(name: "Ayna iPhone", product: 1, pixels: (1800, 2000), hiDPI: true,
                                       millimeters: CGSize(width: 300, height: 333)) else {
            fail(L("Görünmez ekran açılamadı.", "The hidden display could not be created."))
            return
        }
        display = d
        if let mode = CGDisplayCopyDisplayMode(d.displayID), mode.width > 0 {
            scale = CGFloat(mode.pixelWidth) / CGFloat(mode.width)
        }
        let config = NSWorkspace.OpenConfiguration()
        config.activates = false
        NSWorkspace.shared.openApplication(at: url, configuration: config) { [weak self] _, error in
            DispatchQueue.main.async {
                self?.openFinished = true
                if let error { self?.fail(L("iPhone Mirroring açılamadı: ", "iPhone Mirroring could not be opened: ") + error.localizedDescription) }
            }
        }
    }

    /// Uygulamayı kapatır; sanal ekran uygulama kapanınca kaldırılır.
    func stop() {
        guard !finished else { return }
        finished = true
        if Self.current === self { Self.current = nil }
        frame = nil
        timer?.invalidate()
        timer = nil
        let acquired = self.acquired
        // iPhone Mirroring henüz açılmadıysa kapatılacak bir şey yok (kullanıcının kendi açtığına dokunulmaz).
        guard let hiddenDisplay = display else {
            if acquired { MainKeeper.release() }
            return
        }
        let displays = [hiddenDisplay]
        display = nil
        Self.parked += displays
        let begun = Date()
        let openFinished = { [weak self] in self?.openFinished ?? true }
        func check() {
            let waited = Date().timeIntervalSince(begun)
            let apps = NSRunningApplication.runningApplications(withBundleIdentifier: PhoneMirror.bundleID).filter { !$0.isTerminated }
            for app in apps { _ = waited > 3 ? app.forceTerminate() : app.terminate() }
            // Açılış isteği sonuçlanmadıysa uygulama birazdan belirebilir: o da kapatılana dek beklenir.
            if (apps.isEmpty && (openFinished() || waited > 8)) || waited > 20 {
                PhoneMirror.parked.removeAll { p in displays.contains { $0 === p } }
                MainKeeper.hidden.remove(hiddenDisplay.displayID)
                // Görünmez ekran kalkınca yedek de bırakılır (önce kalksa pencere ana ekrana düşerdi).
                DispatchQueue.main.async { if acquired { MainKeeper.release() } }
                return
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { check() }
        }
        check()
    }

    /// Ayna kapanırken (sanal ekran süreçle birlikte gider): önce iPhone Mirroring kapatılır.
    static func shutdown() {
        guard !parked.isEmpty else { return }
        let deadline = Date().addingTimeInterval(3)
        while Date() < deadline {
            let apps = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).filter { !$0.isTerminated }
            if apps.isEmpty { return }
            apps.forEach { $0.terminate() }
            RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        }
        NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).forEach { $0.forceTerminate() }
    }

    /// Görüntü yeniden kurulsun: pencere bir sonraki ölçümde yeniden bildirilir (ekran düzeni değişti
    /// ya da yakalama durdu).
    func refresh() {
        reported = .null
        candidate = .null
    }

    /// Klavye iPhone Mirroring'e gitsin. Öndeyse true; değilse Erişilebilirlikle öne alınır (false).
    func focus() -> Bool {
        guard let app = NSRunningApplication.runningApplications(withBundleIdentifier: Self.bundleID).first else { return false }
        if NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier { return true }
        AXUIElementSetAttributeValue(AXUIElementCreateApplication(app.processIdentifier), kAXFrontmostAttribute as CFString,
                                     kCFBooleanTrue)
        return false
    }

    private func fail(_ message: String) {
        guard !finished else { return }
        onError(message)
    }

    private func tick() {
        guard !finished else { return }
        guard let display else {
            if !acquired {
                // Önceki kipin ekranları kalkmadan başlanmaz: ana ekran yanlış belirlenirdi.
                if Self.parked.isEmpty {
                    acquired = true
                    MainKeeper.acquire()
                }
            } else if MainKeeper.ready() {
                openHidden()
            }
            return
        }
        let id = display.displayID
        let elapsed = Date().timeIntervalSince(started)
        if windowID == nil && elapsed > 45 {
            fail(L("iPhone Mirroring hazır olmadı. Mac'te açılıp iPhone'a bağlanabildiğini denetleyin.", "iPhone Mirroring did not get ready. Check that it opens and connects to the iPhone on the Mac."))
            return
        }
        let bounds = CGDisplayBounds(id)
        // Sanal ekran hazır olmadan taşınırsa pencere ana ekranda bir yere gider.
        guard CGDisplayIsActive(id) != 0, bounds.width >= 300, bounds.height >= 300 else {
            if elapsed > 15 { fail(L("Görünmez ekran hazır olmadı.", "The hidden display did not become ready.")) }
            return
        }
        if !mainChecked {
            mainChecked = true
            MainKeeper.hidden.insert(id)
            MainKeeper.arrange()
        }
        guard let app = NSRunningApplication.runningApplications(withBundleIdentifier: Self.bundleID).first(where: { !$0.isTerminated })
        else {
            if seenRunning { fail(L("iPhone Mirroring kapandı.", "iPhone Mirroring quit.")) } else if elapsed > 20 { fail(L("iPhone Mirroring açılmadı.", "iPhone Mirroring did not open.")) }
            return
        }
        seenRunning = true
        guard let found = Self.mainWindow(pid: app.processIdentifier) else {
            if windowID == nil && elapsed > 30 { fail(L("iPhone Mirroring penceresi bulunamadı.", "The iPhone Mirroring window was not found.")) }
            return
        }
        let (wid, rect) = found
        // Pencere görünmez ekranda değilse oraya taşınır (açılışta ve sistem/kullanıcı taşırsa).
        if !bounds.contains(CGPoint(x: rect.midX, y: rect.midY)) {
            frame = nil
            let since = moveStarted ?? Date()
            moveStarted = since
            if Date().timeIntervalSince(since) > 10 {
                fail(L("iPhone Mirroring penceresi görünmez ekrana taşınamadı.", "The iPhone Mirroring window could not be moved to the hidden display."))
            } else {
                Self.move(pid: app.processIdentifier, to: CGPoint(x: bounds.minX + 40, y: bounds.minY + 40))
            }
            return
        }
        moveStarted = nil
        frame = rect
        let local = rect.offsetBy(dx: -bounds.minX, dy: -bounds.minY)
        guard wid != windowID || local != reported else {
            candidate = .null
            return
        }
        // Yeni yer/boyut iki ölçümde aynı kalınca bildirilir (boyut animasyonunda yakalama yeniden başlamasın).
        guard candidate == local else {
            candidate = local
            return
        }
        guard !lookingUp else { return }
        lookingUp = true
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { content, _ in
            let found = content?.displays.first(where: { $0.displayID == id })
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.lookingUp = false
                // Bulunamadıysa bir sonraki ölçümde yeniden denenir.
                guard !self.finished, let found else { return }
                self.windowID = wid
                self.reported = local
                self.candidate = .null
                self.onReady(found, local, self.scale)
            }
        }
    }

    /// Uygulamanın en büyük olağan penceresi (katman 0); `prefer` ekrandaysa o.
    static func mainWindow(pid: pid_t, prefer: CGWindowID? = nil) -> (CGWindowID, CGRect)? {
        guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
        else { return nil }
        var best: (CGWindowID, CGRect)?
        for w in list {
            guard (w[kCGWindowOwnerPID as String] as? Int).map({ pid_t($0) }) == pid,
                  (w[kCGWindowLayer as String] as? Int) == 0,
                  let id = (w[kCGWindowNumber as String] as? Int).map({ CGWindowID($0) }),
                  let b = w[kCGWindowBounds as String], let r = CGRect(dictionaryRepresentation: b as! CFDictionary),
                  r.width > 100, r.height > 100 else { continue }
            if id == prefer { return (id, r) }
            if best == nil || r.width * r.height > best!.1.width * best!.1.height { best = (id, r) }
        }
        return best
    }

    private static func move(pid: pid_t, to point: CGPoint) {
        let app = AXUIElementCreateApplication(pid)
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &value) == .success,
              let windows = value as? [AXUIElement] else { return }
        var p = point
        guard let position = AXValueCreate(.cgPoint, &p) else { return }
        for w in windows {
            AXUIElementSetAttributeValue(w, kAXPositionAttribute as CFString, position)
        }
    }

    /// 900×1000 noktalık Retina sanal ekran (iPhone penceresine yeter).
    static func makeDisplay(name: String, product: UInt32, pixels: (Int, Int), hiDPI: Bool,
                                    millimeters: CGSize, maxPixels: (Int, Int)? = nil,
                                    modes: [CGVirtualDisplayMode]? = nil) -> CGVirtualDisplay? {
        guard NSClassFromString("CGVirtualDisplay") != nil else { return nil }
        let descriptor = CGVirtualDisplayDescriptor()
        if descriptor.responds(to: NSSelectorFromString("setDispatchQueue:")) {
            descriptor.setDispatchQueue(DispatchQueue.main)
        } else if descriptor.responds(to: NSSelectorFromString("setQueue:")) {
            descriptor.queue = DispatchQueue.main
        } else {
            return nil
        }
        descriptor.name = name
        descriptor.maxPixelsWide = UInt32(max(pixels.0, maxPixels?.0 ?? 0))
        descriptor.maxPixelsHigh = UInt32(max(pixels.1, maxPixels?.1 ?? 0))
        descriptor.sizeInMillimeters = millimeters
        descriptor.vendorID = 0x4159
        descriptor.productID = product
        descriptor.serialNum = product
        guard let display = CGVirtualDisplay(descriptor: descriptor) else { return nil }
        let settings = CGVirtualDisplaySettings()
        settings.hiDPI = hiDPI ? 1 : 0
        settings.modes = modes ?? [CGVirtualDisplayMode(width: UInt32(pixels.0), height: UInt32(pixels.1), refreshRate: 60)]
        guard display.apply(settings), display.displayID != 0 else { return nil }
        return display
    }
}

// MARK: - Sürükleme önizlemesi

/// Windows'tan Mac penceresine sürüklenen dosyanın simgesi ve adı: Mac'te imlecin altında, Finder'ın
/// sürükleme görüntüsü gibi. Fareyi yakalamaz, görüntüyle birlikte Windows'a gider.
final class DragPreview {
    private let panel: NSPanel
    private let icon = NSImageView()
    private let label = NSTextField(labelWithString: "")
    private let badge = NSTextField(labelWithString: "")
    private static let size = NSSize(width: 200, height: 100)

    init() {
        panel = NSPanel(contentRect: NSRect(origin: .zero, size: DragPreview.size), styleMask: [.borderless, .nonactivatingPanel],
                        backing: .buffered, defer: false)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.level = .screenSaver
        panel.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle, .fullScreenAuxiliary]
        let content = NSView(frame: NSRect(origin: .zero, size: DragPreview.size))
        icon.frame = NSRect(x: (DragPreview.size.width - 64) / 2, y: 32, width: 64, height: 64)
        icon.imageScaling = .scaleProportionallyUpOrDown
        icon.alphaValue = 0.85
        label.frame = NSRect(x: 4, y: 6, width: DragPreview.size.width - 8, height: 22)
        label.alignment = .center
        label.lineBreakMode = .byTruncatingMiddle
        label.font = .systemFont(ofSize: 12, weight: .medium)
        label.textColor = .white
        label.wantsLayer = true
        label.layer?.backgroundColor = NSColor.controlAccentColor.withAlphaComponent(0.85).cgColor
        label.layer?.cornerRadius = 5
        badge.frame = NSRect(x: DragPreview.size.width / 2 + 18, y: 74, width: 26, height: 20)
        badge.alignment = .center
        badge.font = .systemFont(ofSize: 12, weight: .bold)
        badge.textColor = .white
        badge.wantsLayer = true
        badge.layer?.backgroundColor = NSColor.systemRed.cgColor
        badge.layer?.cornerRadius = 10
        content.addSubview(icon)
        content.addSubview(label)
        content.addSubview(badge)
        panel.contentView = content
    }

    /// `point`: genel koordinat (sol üst köşe başlangıç, Mac'in fare koordinatları gibi).
    func show(at point: CGPoint, name: String, count: Int, folder: Bool) {
        if label.stringValue != name {
            label.stringValue = name
            let ext = (name as NSString).pathExtension
            icon.image = folder ? NSImage(named: NSImage.folderName)
                : NSWorkspace.shared.icon(forFileType: ext.isEmpty ? "public.data" : ext)
            // Etiket, ada göre daralır (Finder'daki gibi).
            let width = min(DragPreview.size.width - 8, (name as NSString).size(withAttributes: [.font: label.font!]).width + 16)
            label.frame = NSRect(x: (DragPreview.size.width - width) / 2, y: 6, width: width, height: 22)
        }
        badge.isHidden = count < 2
        badge.stringValue = "\(count)"
        // Cocoa ekran koordinatı: başlangıç ana ekranın sol alt köşesi. İmleç simgenin ortasında.
        let primary = NSScreen.screens.first?.frame.height ?? CGDisplayBounds(CGMainDisplayID()).height
        let origin = NSPoint(x: point.x - DragPreview.size.width / 2, y: primary - point.y - 64)
        panel.setFrameOrigin(origin)
        if !panel.isVisible { panel.orderFrontRegardless() }
    }

    func hide() {
        panel.orderOut(nil)
        label.stringValue = ""
    }
}

// MARK: - Oturum

/// Windows'taki bir ek monitörün Mac'teki sanal ekranı.
final class ExtraScreen {
    let index: UInt8
    let display: CGVirtualDisplay
    let width: Int
    let height: Int
    var capturer: Capturer?
    var lookingUp = false
    var misses = 0
    /// Etkinleşmesi bu andan sayılır.
    let created = Date()

    init(index: UInt8, display: CGVirtualDisplay, width: Int, height: Int) {
        self.index = index
        self.display = display
        self.width = width
        self.height = height
    }
}

final class Session {
    let conn: NWConnection
    let ip: String
    private weak var app: AppDelegate?
    private var buffer = Data()
    private enum Stage { case commit, hello, approval, streaming, closed }
    private var stage = Stage.commit
    private let started = Date()
    private var approvalStarted = Date()
    private var commitID = ""
    private var commitHash = ""
    private let nonce = hex(randomBytes(16))
    private let ecdh = P256.KeyAgreement.PrivateKey()
    private lazy var macPub = hex(ecdh.publicKey.x963Representation)
    private var txKey: SymmetricKey?
    private var rxKey: SymmetricKey?
    private var txCounter: UInt64 = 0
    private var rxCounter: UInt64 = 0
    private let sendQueue = DispatchQueue(label: "ayna.send")
    private var inFlight = 0
    private var needKey = false
    private var capturer: Capturer?
    /// Ekran düzeni değişince yakalama yeniden başlatılır (görünmez ekran eklenince akış durur).
    private var screenObserver: NSObjectProtocol?
    private var lastLayout = ""
    private var restartWork: DispatchWorkItem?
    private var wakeObservers: [NSObjectProtocol] = []
    /// Ses, bildirim, güç ve benzeri ek özellikler (Extras.swift).
    private var extras: Extras?
    /// Ek ekranlar (Windows'taki ek monitörler). Windows'un istediği düzen, açılan ekranlar, duraklatılanlar.
    private var wantedScreens: [(index: UInt8, width: Int, height: Int, x: Int, y: Int)] = []
    private var screens: [UInt8: ExtraScreen] = [:]
    private var screenPaused: [UInt8: Bool] = [:]
    private var screensAcquired = false
    private var screenTimer: Timer?
    private var screensArranged = true
    private var screenRestarts: [UInt8: [Date]] = [:]
    /// Ek ekran başına açma denemesi (sanal ekran açılamazsa sonsuza dek denenmez).
    private var screenAttempts: [UInt8: Int] = [:]
    /// Windows'un istediği ekran (henüz açılmamış olabilir: açılınca uygulanır).
    private var wantedMouse: UInt8 = 0
    /// Görüntü kalitesi (0 normal, 1 2K, 2 4K; +3: 120 kare/sn) ve bunun için yedek ekran istendi mi.
    private var quality: UInt8 = 0
    private var qualityAcquired = false
    private var qualityTimer: Timer?
    private var screenWaitLogged = false
    /// Etkinleşmediği için bırakılan ek ekranlar (yeni düzene dek yeniden denenmez).
    private var failedScreens: Set<UInt8> = []
    /// Ek ekranları başka bir bilgisayar kullandığı için geri çevrilen düzen.
    private var refusedLayout: [UInt8]?
    private var screenWaitSince = Date()
    /// Windows'un birincil monitörünün boyutu (ek ekranların yeri buna göre).
    private var windowsPrimary = (width: 1920, height: 1080)
    /// Yalnız `sendQueue` üzerinde: ekran başına anahtar kare bekleniyor mu.
    private var screenNeedKey: [UInt8: Bool] = [:]
    /// Farenin bulunduğu ek ekran (0: ana ekran).
    private var screenMouse: UInt8 = 0
    /// Pano: en son görülen değişiklik sayacı, en son gönderilen ya da alınan içeriğin özeti ve
    /// Windows'tan parça parça gelen içerik.
    private var clipTimer: Timer?
    private var clipCount = 0
    /// Bağlı bilgisayarlardan birinin Mac panosuna yazdığı son değişiklik: bir bilgisayarda kopyalanan, Mac
    /// üzerinden öbür bilgisayara kendiliğinden gitmez (yalnız Mac'te kopyalanan gider).
    private static var clipWritten = -1
    private var clipDigest = Data()
    private var clipKind: UInt8 = 0
    private var clipBuffer = Data()
    /// Windows'ta pano paylaşımı kapatılabilir (0x28); eski Windows sürümleri bildirmez: açık sayılır.
    private var clipEnabled = true
    /// Son yeniden başlatmalar: üst üste başarısız olursa kullanıcıya bildirilir.
    private var captureRestarts: [Date] = []
    private var captureWarned = false
    private var phoneRestarts: [Date] = []
    /// iPhone kipindeyken görünmez ekrandaki iPhone Mirroring.
    private var phone: PhoneMirror?
    private var phoneAnnounced = false
    /// iPhone Mirroring'i yakalayan ikinci yakalayıcı; Mac ekranının yakalaması onunla birlikte sürer.
    private var phoneCapturer: Capturer?
    private var needPhoneKey = false
    /// Windows'taki iPhone penceresi gizli: görüntü gönderilmez, iPhone Mirroring açık kalır.
    private var phonePaused = false
    /// Fare Windows'taki iPhone penceresinin üstünde: fare olayları iPhone Mirroring'e eşlenir.
    private var phoneMouse = false
    /// Windows'ta iPhone penceresi etkin: klavye iPhone Mirroring'e gider.
    private var phoneKeyboard = false
    /// iPhone Mirroring öne alınmadan önce öndeki uygulama (Mac penceresine dönülünce geri gelir).
    private var previousApp: NSRunningApplication?
    /// Windows imleci kendisi çiziyor: Mac imleci görüntüye çizilmez, şekli 0x06 ile gider.
    private var localCursor = false
    /// Bir uygulama (oyun) fareyi kilitledi; işaretin sürdüğü an (kısa titreşimler sayılmaz).
    private var pointerLocked = false
    private var lockSignalSince: Date?
    /// Kilit imleç gizliyken başladı: imleç yeniden görünürse (envanter, menü) kilit hemen kalkar.
    private var lockedHidden = false
    /// Olağan bir uygulamada (oyun değil) imleç bir tuş basışının hemen ardından gizlendi: yazarken gizlenen
    /// imleçtir. Fare kilidi açılmaz, Windows imleci görünür kalır, imleç geri getirilmeye çalışılır.
    private var typingHidden = false
    /// Uygulama başına: olağan uygulama mı (`isOrdinary`).
    private var ordinaryApps: [pid_t: Bool] = [:]
    /// İmleci geri getirme ilk kez ne zaman denendi ve sonucu günlüğe yazıldı mı.
    private var revealAsked: Date?
    private var revealLogged = false
    private var hiddenAfterKey = false
    private var wasHidden = false
    private var hiddenApp: pid_t = 0
    private var lastKeyDown = Date.distantPast
    /// Kilit kaç ölçümdür sürüyor (takılı kalan kilidin nedeni günlükte görünsün).
    private var lockTicks = 0
    /// Art arda kaç ölçümde fare olayları imleci taşımadı.
    private var detachedTicks = 0
    /// Tanı: ana iş parçacığının en uzun gecikmesi (10 sn'lik pencerede) ve imleç okunamadı mı.
    private var diagTimer: Timer?
    private var diagLastTick = Date()
    private var diagMaxStall: TimeInterval = 0
    private var diagWindowStart = Date()
    private var cursorUnreadable = false
    /// Mac imleci kaç ardışık denetimde (0,05 sn) gizli göründü: tek bir okuma Windows imlecini gizlemez.
    private var hiddenTicks = 0
    /// Mac imlecinin şeklini Windows'a taşır (görüntüde imleç yok).
    private var cursorTimer: Timer?
    private var lastCursor = Data()
    private var dragPreview: DragPreview?
    /// Windows penceresi gizli: görüntü durur (yeni yakalayıcıya da geçer).
    private var videoPaused = false
    private let injector = Injector()
    private let tuning = StreamTuning()
    private var lastData = Date()
    private var watchdog: Timer?
    // Dosya aktarımı: dosya okuma/yazma kendi kuyruğunda (görüntü ve girdi beklemesin).
    private let fileQueue = DispatchQueue(label: "ayna.files")
    /// Mac'ten Windows'a dosya okuma ayrı kuyrukta (Finder'a sorarken yazma beklese de okuma sürer).
    private let readQueue = DispatchQueue(label: "ayna.files.read")
    /// Ana kuyrukta: dosya kuyruğuna verilmiş ama diske yazılmamış bayt. Çoksa okuma bekletilir
    /// (Windows TCP'de durur, bellek şişmez).
    private var pendingWrite = 0
    /// Gönderim kuyruğunda: gönderilmeyi bekleyen dosya verisi ve oturum kapandı mı.
    private var fileInFlight = 0
    private var filesCancelled = false
    /// Sol tuşa basıldığındaki sürükleme panosu sayacı: değiştiyse Mac'te bir şey sürükleniyor.
    private var dragBaseline = NSPasteboard(name: .drag).changeCount
    /// Windows'un sırasıyla isteyebileceği dosyalar: sürüklenen, kopyalanan ya da indirilen. Her yeni liste
    /// öncekinin süren gönderimini durdurur (`sentList` yalnız gönderim kuyruğunda).
    private var listed: [URL] = []
    private var listIsDrag = false
    private var listSerial = 0
    private var sentList = 0
    /// Hazırlanmakta olan pano ya da indirme listesi (1 | 2); araya sürükleme girerse bırakılır.
    private var listing: UInt8 = 0
    private var listingSerial = 0
    private let listQueue = DispatchQueue(label: "ayna.files.list", qos: .userInitiated)
    /// Kopyalanan dosyalar (More.swift).
    private lazy var fileClip = FileClip(
        send: { [weak self] data in self?.send(data) },
        paste: { [weak self] in
            guard let self, self.stage == .streaming, !self.phoneKeyboard else { return }
            self.injector.paste()
        },
        wrote: { [weak self] count in
            self?.clipCount = count
            Session.clipWritten = count
        })
    /// Son dosya araması.
    private var findWork: DispatchWorkItem?
    private var found: (serial: UInt32, hits: [FileFinder.Hit]) = (0, [])
    private let findQueue = DispatchQueue(label: "ayna.find", qos: .userInitiated)
    /// Windows'ta ayrı penceresi açık uygulama (More.swift); fare ve klavye o pencerede mi.
    private var appMirror: AppMirror?
    private var appCapturer: Capturer?
    private var appMouse = false
    private var appKeyboard = false
    private var appPaused = false
    private var appRestarts: [Date] = []
    /// Yalnız `sendQueue` üzerinde.
    private var needAppKey = false
    /// Dosya kuyruğunda.
    private var incoming: [UInt32: IncomingFile] = [:]
    private var batches: [UInt32: IncomingBatch] = [:]
    private(set) var name = "Windows"
    private(set) var deviceID = ""

    init(conn: NWConnection, ip: String, app: AppDelegate) {
        self.conn = conn
        self.ip = ip
        self.app = app
    }

    func start() {
        conn.stateUpdateHandler = { [weak self] state in
            switch state {
            case .failed, .cancelled: self?.close()
            default: break
            }
        }
        conn.start(queue: .main)
        receive()
        // El sıkışma 10 sn'de biter (veri gelse de uzamaz); onay en çok 2 dk sürer; oturum 10 sn
        // sessiz kalırsa kapanır.
        watchdog = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            guard let self else { return }
            let now = Date()
            switch self.stage {
            case .commit, .hello: if now.timeIntervalSince(self.started) > 10 { self.close() }
            case .approval: if now.timeIntervalSince(self.approvalStarted) > 120 { self.close() }
            case .streaming: if now.timeIntervalSince(self.lastData) > 10 { self.close() }
            case .closed: break
            }
        }
    }

    private func sendLine(_ s: String) {
        conn.send(content: Data((s + "\n").utf8), completion: .contentProcessed { _ in })
    }

    private func receive() {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] data, _, complete, error in
            guard let self, self.stage != .closed else { return }
            if let data, !data.isEmpty {
                // Onay beklenirken Windows bir şey göndermez; gelen veri bağlantıyı kapatır.
                if self.stage == .approval || self.buffer.count + data.count > 140_000 {
                    self.close()
                    return
                }
                self.buffer.append(data)
                self.lastData = Date()
                self.process()
            }
            if complete || error != nil { self.close() } else { self.receiveWhenReady() }
        }
    }

    private func receiveWhenReady() {
        guard stage != .closed else { return }
        if pendingWrite > 8_000_000 {
            // Bilerek okunmuyor: sessizlik bekçisi bunu kopma saymasın.
            lastData = Date()
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.01) { [weak self] in self?.receiveWhenReady() }
            return
        }
        receive()
    }

    private func take(_ n: Int) -> Data {
        let d = Data(buffer.prefix(n))
        buffer = Data(buffer.dropFirst(n))
        return d
    }

    private func process() {
        while stage != .closed {
            switch stage {
            case .commit, .hello:
                guard let nl = buffer.firstIndex(of: 0x0A) else {
                    if buffer.count > 1024 { close() }
                    return
                }
                let line = String(decoding: take(nl - buffer.startIndex + 1).dropLast(), as: UTF8.self)
                if stage == .commit { commit(line) } else { hello(line) }
            case .approval:
                return
            case .streaming:
                // Gelen tüm tam çerçeveler çözülür; art arda fare hareketlerinden yalnız sonuncusu
                // uygulanır (her biri sisteme ayrı olay olarak işlenip ana iş parçacığını tıkamasın).
                var messages: [Data] = []
                while buffer.count >= 4 {
                    let b = [UInt8](buffer.prefix(4))
                    let n = Int(b[0]) << 24 | Int(b[1]) << 16 | Int(b[2]) << 8 | Int(b[3])
                    guard n >= 17, n <= 65_536 else { close(); return }
                    guard buffer.count >= 4 + n else { break }
                    _ = take(4)
                    let sealed = take(n)
                    guard let plain = open(sealed) else { close(); return }
                    messages.append(plain)
                }
                for (i, message) in messages.enumerated() {
                    if message.first == 0x10, i + 1 < messages.count, messages[i + 1].first == 0x10 { continue }
                    handle(message)
                    if stage == .closed { return }
                }
                return
            case .closed:
                return
            }
        }
    }

    private func nonceData(_ c: UInt64) -> AES.GCM.Nonce {
        var b = [UInt8](repeating: 0, count: 12)
        for i in 0..<8 { b[4 + i] = UInt8((c >> (56 - 8 * UInt64(i))) & 0xFF) }
        return try! AES.GCM.Nonce(data: b)
    }

    private func open(_ sealed: Data) -> Data? {
        guard let key = rxKey, sealed.count >= 16 else { return nil }
        let n = nonceData(rxCounter)
        rxCounter += 1
        guard let box = try? AES.GCM.SealedBox(nonce: n, ciphertext: sealed.prefix(sealed.count - 16), tag: sealed.suffix(16)) else {
            return nil
        }
        return try? AES.GCM.open(box, using: key)
    }

    /// Şifreleyip gönderir (gönderim kuyruğunda; sayaç sırası korunur).
    private func send(_ plain: Data) {
        sendQueue.async { [weak self] in self?.sendNow(plain) }
    }

    private func sendNow(_ plain: Data, file: Bool = false) {
        guard let key = txKey, let box = try? AES.GCM.seal(plain, using: key, nonce: nonceData(txCounter)) else { return }
        txCounter += 1
        var frame = Data()
        let sealed = box.ciphertext + box.tag
        let n = UInt32(sealed.count)
        frame.append(contentsOf: [UInt8(n >> 24), UInt8((n >> 16) & 0xFF), UInt8((n >> 8) & 0xFF), UInt8(n & 0xFF)])
        frame.append(sealed)
        let size = frame.count
        inFlight += size
        if file { fileInFlight += size }
        conn.send(content: frame, completion: .contentProcessed { [weak self] _ in
            self?.sendQueue.async {
                self?.inFlight -= size
                if file { self?.fileInFlight -= size }
            }
        })
    }

    /// Ağ yavaşsa kareler biriktirilmez: bekleyen veri çoksa kare atlanır, sonra anahtar kareyle sürer.
    private func sendVideo(_ data: Data, key: Bool, phone: Bool = false, hevc: Bool = false) {
        sendQueue.async { [weak self] in
            guard let self else { return }
            // Gönderilmeyi bekleyen veri az tutulur (~0,3 sn): birikirse gecikme büyür.
            // Dosya aktarımı kendi sınırıyla bekler; görüntü sınırı yalnız görüntü verisine bakar.
            let pending = self.inFlight - self.fileInFlight
            if pending > self.tuning.backlog {
                if phone { self.needPhoneKey = true } else { self.needKey = true }
                return
            }
            if (phone ? self.needPhoneKey : self.needKey) && !key {
                if pending < 128_000 {
                    DispatchQueue.main.async { (phone ? self.phoneCapturer : self.capturer)?.requestKeyframe() }
                }
                return
            }
            if key {
                if phone { self.needPhoneKey = false } else { self.needKey = false }
            }
            // Bayraklar: 1 anahtar kare, 2 HEVC.
            let kind: UInt8 = phone ? 0x09 : 0x01
            let flags: UInt8 = (key ? 1 : 0) | (hevc ? 2 : 0)
            self.sendNow(Data([kind, flags]) + data)
        }
    }

    // --- El sıkışma

    /// `AYNA2 COMMIT2 <cihaz> <özet>`: Windows açık anahtarına ve adına bağlanır; ancak bundan sonra
    /// Mac'in anahtarı gönderilir. Eski `COMMIT` reddedilir (yeni Windows ona yalnız eski Mac için düşer).
    private func commit(_ line: String) {
        guard let app else { close(); return }
        let parts = line.split(separator: " ").map(String.init)
        guard parts.count == 4, parts[0] == "AYNA2", parts[1] == "COMMIT2", isHex(parts[2], length: 32),
              isHex(parts[3], length: 64) else {
            sendLine("AYNA2 DENY")
            close()
            return
        }
        guard app.allowHandshake(ip: ip) else {
            sendLine("AYNA2 BUSY")
            close()
            return
        }
        commitID = parts[2]
        commitHash = parts[3]
        stage = .hello
        sendLine("AYNA2 HI \(nonce) \(macPub)")
    }

    /// HELLO'daki ad: en çok 64 karakter; denetim ve görünmez yön/biçim karakteri yok (Windows aynı
    /// kuralla temizleyip gönderir).
    private func acceptableName(_ name: String) -> Bool {
        guard name.count <= 64 else { return false }
        return name.unicodeScalars.allSatisfy { u in
            let v = u.value
            if v < 0x20 || (0x7F...0x9F).contains(v) { return false }
            if (0x200B...0x200F).contains(v) || (0x202A...0x202E).contains(v) || (0x2060...0x2064).contains(v)
                || (0x2066...0x206F).contains(v) || v == 0xFEFF { return false }
            return true
        }
    }

    private func hello(_ line: String) {
        guard let app else { close(); return }
        let parts = line.split(separator: " ", maxSplits: 5).map(String.init)
        guard parts.count >= 5, parts[0] == "AYNA2", parts[1] == "HELLO", isHex(parts[2], length: 32),
              isHex(parts[4], length: 130), let winPubData = unhex(parts[4]),
              let peerKey = try? P256.KeyAgreement.PublicKey(x963Representation: winPubData),
              let secret = try? ecdh.sharedSecretFromKeyAgreement(with: peerKey)
        else {
            sendLine("AYNA2 DENY")
            close()
            return
        }
        let id = parts[2], proof = parts[3], winPub = parts[4]
        let rawName = parts.count > 5 ? parts[5] : ""
        // Açılan anahtar ve ad, el sıkışmanın başında bağlanılanla aynı olmalı.
        guard id == commitID, acceptableName(rawName),
              sameProof(hex(SHA256.hash(data: Data("\(winPub)|\(id)|\(rawName)".utf8))), commitHash) else {
            sendLine("AYNA2 DENY")
            close()
            return
        }
        name = cleanName(rawName.isEmpty ? "Windows" : rawName)
        let shared = secret.withUnsafeBytes { Data($0) }
        let t = "AYNA2|\(nonce)|\(macPub)|\(winPub)|\(id)|\(rawName)"
        let keys = hkdf(shared, "keys|" + t, 64)
        let sasBytes = [UInt8](hkdf(shared, "sas|" + t, 4))
        let sasN = (UInt32(sasBytes[0]) << 24 | UInt32(sasBytes[1]) << 16 | UInt32(sasBytes[2]) << 8 | UInt32(sasBytes[3])) % 1_000_000
        let sas = String(format: "%03d %03d", Int(sasN / 1000), Int(sasN % 1000))
        rxKey = SymmetricKey(data: keys.prefix(32))
        txKey = SymmetricKey(data: keys.suffix(32))

        guard Store.accepting else { sendLine("AYNA2 OFF"); close(); return }
        let known = Store.trusted.first { $0.id == id }
        let knownToken = known.flatMap { unhex($0.token) }
        let authenticated = knownToken.map { sameProof(hmacHex(key: $0, message: "hello|" + t), proof) } ?? false
        deviceID = id
        // Aynı anda birkaç bilgisayar bağlı olabilir (`AppDelegate.maxSessions`). Kimliğini kanıtlayan aynı
        // bilgisayar (ağ kopup geri geldi) kendi eski oturumunu devralır.
        if !app.mayStart(deviceID: id, authenticated: authenticated) {
            sendLine("AYNA2 BUSY")
            close()
            return
        }

        if authenticated, let known, let token = knownToken, known.ip == ip {
            approve(token: token, kind: "SAME", t: t)
            return
        }
        stage = .approval
        approvalStarted = Date()
        app.ask(session: self, name: name, ip: ip, id: id, sas: sas, known: known, authenticated: authenticated) { [weak self] allowed in
            guard let self, self.stage == .approval else { return }
            guard allowed else {
                self.sendLine("AYNA2 DENY")
                self.close()
                return
            }
            // Soru beklerken başkaları bağlanmış olabilir.
            guard self.app?.hasRoom(for: id) == true else {
                self.sendLine("AYNA2 BUSY")
                self.close()
                return
            }
            let token = authenticated ? (knownToken ?? Data()) : hkdf(shared, "token|" + t, 32)
            var list = Store.trusted.filter { $0.id != id }
            list.append(TrustedDevice(id: id, name: self.name, ip: self.ip, token: hex(token)))
            Store.trusted = list
            self.approve(token: token, kind: authenticated ? "SAME" : "NEW", t: t)
        }
        if stage == .approval {
            sendLine("AYNA2 WAIT")
        }
    }

    private func approve(token: Data, kind: String, t: String) {
        sendLine("AYNA2 OK \(kind) \(hmacHex(key: token, message: "ok|" + t))")
        stage = .streaming
        lastData = Date()
        app?.sessionStarted(self)
        tuning.wired = conn.currentPath?.usesInterfaceType(.wiredEthernet) ?? false
        startCapture()
        // Windows, eski bir ajanla konuştuğunu anlasın (yeni özellikler için güncelleme uyarısı).
        send(Data([0x0E]) + Data(be32(UInt32(clamping: max(0, Updater.build)))))
        remoteLog(tuning.wired ? "Ağ: kablolu" : "Ağ: kablosuz")
        lastLayout = displayLayout()
        screenObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
        ) { [weak self] _ in self?.screensChanged() }
        // Uyku, ekran uykusu ya da kilit sonrası akış sessizce durmuş olabilir: yeniden kurulur.
        for name in [NSWorkspace.didWakeNotification, NSWorkspace.screensDidWakeNotification, NSWorkspace.sessionDidBecomeActiveNotification] {
            wakeObservers.append(NSWorkspace.shared.notificationCenter.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                self?.restartCapture()
            })
        }
        extras = Extras(send: { [weak self] data in self?.sendExtra(data) }, log: { [weak self] text in self?.remoteLog(text) })
        diagLastTick = Date()
        diagWindowStart = Date()
        // Ortak kip: menü açıkken de ölçülsün (yoksa menü süresi takılma sanılır).
        let diag = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in self?.diagTick() }
        diag.tolerance = 0
        RunLoop.main.add(diag, forMode: .common)
        diagTimer = diag
        // Pano: oturumdan önce kopyalanan gönderilmez, yalnız bundan sonraki değişiklikler.
        clipCount = NSPasteboard.general.changeCount
        injector.pasteHook = { [weak self] in
            guard let self, self.clipEnabled, !self.phoneKeyboard else { return false }
            return self.fileClip.pasteKey()
        }
        let clip = Timer(timeInterval: 0.5, repeats: true) { [weak self] _ in self?.clipTick() }
        RunLoop.main.add(clip, forMode: .common)
        clipTimer = clip
        process()
    }

    // --- Pano

    private static let maxClipText = 4 << 20
    /// Windows'a giden resim tek iletidir (Windows çerçeve sınırı 16 MB); Windows'tan gelen parçalıdır.
    private static let maxClipImageOut = 15 << 20
    private static let maxClipImageIn = 40 << 20
    private let clipQueue = DispatchQueue(label: "ayna.clipboard", qos: .utility)

    private static func clipHash(_ kind: UInt8, _ data: Data) -> Data {
        Data([kind]) + Data(SHA256.hash(data: data))
    }

    /// Mac'te bir şey kopyalandıysa Windows'a gönderir.
    private func clipTick() {
        let pb = NSPasteboard.general
        guard stage == .streaming, pb.changeCount != clipCount else { return }
        clipCount = pb.changeCount
        guard clipCount != Session.clipWritten else {
            fileClip.setCopied([])
            return
        }
        guard clipEnabled else { return }
        let types = pb.types ?? []
        // Parola yöneticilerinin gizli ya da geçici işaretlediği içerik gönderilmez.
        let hidden: [NSPasteboard.PasteboardType] = [
            .init("org.nspasteboard.ConcealedType"), .init("org.nspasteboard.TransientType"),
            .init("org.nspasteboard.AutoGeneratedType"),
        ]
        guard !types.contains(where: { hidden.contains($0) }) else {
            fileClip.setCopied([])
            return
        }
        // Dosyalar (Finder'da kopyala) yalnız bildirilir; Windows isteyince gider.
        if types.contains(.fileURL) {
            fileClip.setCopied(pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? [])
            return
        }
        fileClip.setCopied([])
        if let text = pb.string(forType: .string), !text.isEmpty {
            let data = Data(text.utf8)
            guard data.count <= Self.maxClipText else { return }
            sendClip(1, data)
        } else if let image = NSImage(pasteboard: pb) {
            // Dönüştürme ana iş parçacığının dışında: büyük bir resim girdiyi bekletmesin.
            clipQueue.async { [weak self] in
                guard let bmp = Self.bmpData(image) else { return }
                DispatchQueue.main.async { self?.sendClip(2, bmp) }
            }
        }
    }

    private func sendClip(_ kind: UInt8, _ data: Data) {
        guard stage == .streaming else { return }
        // Windows'tan gelip yazdığımız içerik (bir pano yöneticisi yeniden yazmış olabilir) geri gitmez.
        guard Self.clipHash(kind, data) != clipDigest else { return }
        clipDigest = Data()
        let message = Data([0x36, kind]) + data
        // Dosya verisi gibi sayılır: büyük bir resim görüntü sınırını doldurup kare düşürtmesin.
        sendQueue.async { [weak self] in self?.sendNow(message, file: true) }
    }

    /// 24 bit, sıkıştırmasız, alttan üste BMP: her Windows uygulaması okur. Saydam yerler beyaz olur.
    private static func bmpData(_ image: NSImage) -> Data? {
        guard let cg = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return nil }
        let (w, h) = (cg.width, cg.height)
        let stride = (w * 3 + 3) & ~3
        guard w > 0, h > 0, w <= 16384, h <= 16384, 54 + stride * h <= maxClipImageOut else { return nil }
        var rgba = [UInt8](repeating: 0, count: w * h * 4)
        let drawn: Bool = rgba.withUnsafeMutableBytes { raw in
            guard let ctx = CGContext(data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                      space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return false }
            ctx.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
            ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        guard drawn else { return nil }
        var out = Data(capacity: 54 + stride * h)
        func le32(_ v: Int) -> [UInt8] { [UInt8(v & 0xFF), UInt8((v >> 8) & 0xFF), UInt8((v >> 16) & 0xFF), UInt8((v >> 24) & 0xFF)] }
        // Dosya başlığı (14) + BITMAPINFOHEADER (40).
        var header: [UInt8] = [0x42, 0x4D]
        header += le32(54 + stride * h)
        header += [0, 0, 0, 0]
        header += le32(54)
        header += le32(40)
        header += le32(w)
        header += le32(h)
        header += [1, 0, 24, 0]
        header += le32(0)
        header += le32(stride * h)
        header += le32(2835)
        header += le32(2835)
        header += le32(0)
        header += le32(0)
        out.append(contentsOf: header)
        // Bellekteki ilk satır resmin üstüdür; BMP alttan başlar. Bayt sırası RGBX → BGR.
        var row = [UInt8](repeating: 0, count: stride)
        for y in (0..<h).reversed() {
            let base = y * w * 4
            for x in 0..<w {
                row[x * 3] = rgba[base + x * 4 + 2]
                row[x * 3 + 1] = rgba[base + x * 4 + 1]
                row[x * 3 + 2] = rgba[base + x * 4]
            }
            out.append(contentsOf: row)
        }
        return out
    }

    /// Yalnız olağan, makul boyutlu, sıkıştırmasız BMP açılır: başka biçim ya da dev boyut bildiren bozuk
    /// bir dosya ajanı çökertmesin.
    private static func safeBMP(_ data: Data) -> Bool {
        let b = [UInt8](data.prefix(34))
        guard b.count == 34, b[0] == 0x42, b[1] == 0x4D else { return false }
        func u32(_ i: Int) -> UInt32 { UInt32(b[i]) | UInt32(b[i + 1]) << 8 | UInt32(b[i + 2]) << 16 | UInt32(b[i + 3]) << 24 }
        let header = u32(14)
        let width = Int32(bitPattern: u32(18)), height = Int32(bitPattern: u32(22))
        let compression = u32(30)
        return (40...124).contains(header) && width > 0 && width <= 16384 && height != 0
            && abs(Int(height)) <= 16384 && (compression == 0 || compression == 3)
    }

    /// Windows'ta kopyalanan içerik Mac panosuna yazılır.
    private func applyClip(_ kind: UInt8, _ data: Data) {
        let pb = NSPasteboard.general
        switch kind {
        case 1:
            guard let text = String(data: data, encoding: .utf8) else { return }
            pb.clearContents()
            pb.setString(text, forType: .string)
        case 2:
            guard Self.safeBMP(data), let image = NSImage(data: data) else { return }
            pb.clearContents()
            pb.writeObjects([image])
        default:
            return
        }
        // Yazdığımız değişiklik Windows'a geri gönderilmez.
        clipCount = pb.changeCount
        Session.clipWritten = clipCount
        clipDigest = Self.clipHash(kind, data)
    }

    /// 0,1 sn'lik zamanlayıcının gecikmesi ana iş parçacığının ne kadar meşgul kaldığını gösterir.
    private func diagTick() {
        let now = Date()
        diagMaxStall = max(diagMaxStall, now.timeIntervalSince(diagLastTick) - 0.1)
        diagLastTick = now
        guard now.timeIntervalSince(diagWindowStart) >= 10 else { return }
        let ms = UInt16(clamping: Int(max(0, diagMaxStall) * 1000))
        var report: [UInt8] = [0x07]
        report += be16(ms)
        report.append(cursorUnreadable ? 1 : 0)
        send(Data(report))
        diagMaxStall = 0
        diagWindowStart = now
    }

    /// Öndeki uygulama olağan bir uygulama mı: bildirdiği kategori oyun olmayanlar ve bilinen tarayıcılar.
    /// Paketi olmayan süreçler (Java ile çalışan Minecraft) ve kategori bildirmeyen uygulamalar oyun olabilir:
    /// onlarda gizlenen imleç her zaman oyun kilidi sayılır. İmlecin fare olaylarını izlemesi ayırt etmez:
    /// oyunda da imleç gönderilen konuma gider.
    private func isOrdinary(_ app: NSRunningApplication?) -> Bool {
        guard let app, let id = app.bundleIdentifier else { return false }
        if let known = ordinaryApps[app.processIdentifier] { return known }
        let browsers: Set<String> = [
            "com.google.Chrome", "com.apple.Safari", "org.mozilla.firefox", "com.microsoft.edgemac",
            "com.brave.Browser", "company.thebrowser.Browser", "com.operasoftware.Opera", "com.vivaldi.Vivaldi",
        ]
        var ordinary = browsers.contains(id)
        if !ordinary, let url = app.bundleURL,
           let category = Bundle(url: url)?.object(forInfoDictionaryKey: "LSApplicationCategoryType") as? String {
            ordinary = !category.contains("games")
        }
        if ordinaryApps.count > 64 { ordinaryApps.removeAll() }
        ordinaryApps[app.processIdentifier] = ordinary
        return ordinary
    }

    /// Yazarken gizlenen imleç mi (bkz. `typingHidden`). Oyun da bir tuşla imleci gizleyebilir (envanteri
    /// kapatmak): bu yüzden yalnız olağan uygulamalarda.
    private func trackTyping(_ hidden: Bool) {
        let front = NSWorkspace.shared.frontmostApplication
        let app = front?.processIdentifier ?? 0
        if hidden, !wasHidden {
            hiddenAfterKey = Date().timeIntervalSince(lastKeyDown) < 0.5
            hiddenApp = app
        }
        wasHidden = hidden
        if !hidden || app != hiddenApp { hiddenAfterKey = false }
        let typing = hidden && hiddenAfterKey && isOrdinary(front)
        if typing, !typingHidden {
            remoteLog("İmleç yazarken gizlendi; gösteriliyor (\(front?.bundleIdentifier ?? "?"))")
        }
        if !typing {
            // İmleç geri geldi mi (bizim isteğimizle ya da uygulamanın kendisiyle).
            if let asked = revealAsked, !revealLogged, !hidden {
                remoteLog(String(format: "İmleç %.0f ms'de geri geldi", Date().timeIntervalSince(asked) * 1000))
            }
            revealAsked = nil
            revealLogged = false
        }
        typingHidden = typing
        // Sistem bu imleci yalnız gerçek fare oynayınca geri getirir: fare oynadıysa biz getiririz.
        guard typing, injector.movedRecently else { return }
        revealObscuredCursor()
        if let asked = revealAsked {
            if !revealLogged, Date().timeIntervalSince(asked) > 1 {
                revealLogged = true
                remoteLog("İmleç geri getirilemedi; Windows imleci gösteriliyor")
            }
        } else {
            revealAsked = Date()
        }
    }

    /// Fare kilidi: imleç gizliyken fare oynuyorsa ya da fare olayları imleci taşımıyorsa bir
    /// uygulama fareyi kilitlemiştir (yazarken gizlenen imleç sayılmaz).
    private func updatePointerLock() {
        let signal: Bool
        let hidden = systemCursorHidden()
        if phoneMouse || appMouse {
            signal = false
            detachedTicks = 0
            typingHidden = false
            hiddenAfterKey = false
            wasHidden = false
            revealAsked = nil
            revealLogged = false
        } else {
            detachedTicks = injector.cursorDetached() ? detachedTicks + 1 : 0
            trackTyping(hidden)
            if pointerLocked {
                // Kilit, ancak fare olağan biçimde kullanılırken kalkar (imleç görünür ve olayları
                // izliyor); fare dururken kilit sürer (açılıp kapanıp durmasın). Yazarken gizlenen imleç
                // yüzünden açılmış kilit hemen kalkar.
                signal = !typingHidden && !((injector.movedRecently || lockedHidden) && !hidden && detachedTicks == 0)
            } else {
                signal = (hidden && !typingHidden && injector.movedRecently) || detachedTicks >= 3
            }
        }
        guard signal != pointerLocked else {
            lockSignalSince = nil
            lockTicks = pointerLocked ? lockTicks + 1 : 0
            // 50 ms'lik ölçümle 30 sn'de bir.
            if lockTicks > 0, lockTicks % 600 == 0 { logLock("sürüyor", hidden: hidden) }
            return
        }
        let since = lockSignalSince ?? Date()
        lockSignalSince = since
        guard Date().timeIntervalSince(since) >= (signal ? 0.25 : lockedHidden || typingHidden ? 0.1 : 0.4) else { return }
        lockSignalSince = nil
        pointerLocked = signal
        lockedHidden = signal && hidden
        lockTicks = 0
        logLock(signal ? "açıldı" : "kalktı", hidden: hidden)
        injector.relative = signal
        var message: [UInt8] = [0x08, signal ? 1 : 0]
        // Oyun imleci kendi istediği yere koydu (envanterde pencerenin ortası): Windows imleci de orada
        // belirsin, yoksa Mac imleci Windows'takinin yerine sıçrardı.
        let screen = CGDisplayBounds(CGMainDisplayID())
        if !signal, !phoneMouse, !appMouse, let at = CGEvent(source: nil)?.location, screen.contains(at) {
            message += be16(UInt16(clamping: Int((at.x - screen.minX) / screen.width * 65535)))
            message += be16(UInt16(clamping: Int((at.y - screen.minY) / screen.height * 65535)))
        }
        send(Data(message))
    }

    /// Tanı: kilidin neden açıldığı, kalktığı ya da sürdüğü (hangi uygulama öndeyken).
    private func logLock(_ what: String, hidden: Bool) {
        let app = NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "?"
        remoteLog("Fare kilidi \(what): imleç \(hidden ? "gizli" : "görünür"), kopuk \(detachedTicks), hareket \(injector.movedRecently ? "var" : "yok"), tuş sonrası \(hiddenAfterKey ? "evet" : "hayır"), öndeki \(app)")
    }

    /// Mac imlecinin şekli değiştiyse resmini (nokta başına 2 piksel) Windows'a gönderir.
    private func sendCursor() {
        guard stage == .streaming else { return }
        updatePointerLock()
        // Fare iPhone penceresindeyken imleç görünmez ekrandadır; Mac penceresinin imleci değişmesin.
        guard !phoneMouse else { return }
        var message = Data([0x06, 0, 0, 0, 0, 0, 0, 0, 0])
        // Bir uygulama imleci gizlediyse (oyun kendi imlecini ya da nişangahını çizer, video
        // oynatıcı gizler) Windows imleci de görünmesin: saydam 2×2 imleç gönderilir. Eski Windows
        // sürümleri de bunu olağan bir imleç resmi olarak işler.
        hiddenTicks = systemCursorHidden() ? hiddenTicks + 1 : 0
        // Yazarken gizlenen imleç Windows'ta görünür kalır.
        let hidden = hiddenTicks >= 3 && !typingHidden
        let current = hidden ? nil : NSCursor.currentSystem
        cursorUnreadable = !hidden && current == nil
        if hidden {
            message = Data([0x06, 0, 0, 0, 0, 0, 2, 0, 2] + [UInt8](repeating: 0, count: 2 * 2 * 4))
        } else if let cursor = current {
            // Sabit ölçek: Windows imleci pencere boyutundan bağımsız, olağan imleç boyutunda gösterir.
            let scale: CGFloat = 2
            let size = cursor.image.size
            let w = Int((size.width * scale).rounded()), h = Int((size.height * scale).rounded())
            if (1...256).contains(w), (1...256).contains(h) {
                var pixels = [UInt8](repeating: 0, count: w * h * 4)
                let drawn: Bool = pixels.withUnsafeMutableBytes { raw in
                    guard let ctx = CGContext(data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                              space: CGColorSpaceCreateDeviceRGB(),
                                              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
                    else { return false }
                    NSGraphicsContext.saveGraphicsState()
                    NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: false)
                    // En yüksek çözünürlüklü temsil (Retina imleci küçültülerek keskin kalır).
                    let rect = NSRect(x: 0, y: 0, width: w, height: h)
                    if let best = cursor.image.representations.max(by: { $0.pixelsWide < $1.pixelsWide }) {
                        best.draw(in: rect)
                    } else {
                        cursor.image.draw(in: rect)
                    }
                    NSGraphicsContext.restoreGraphicsState()
                    return true
                }
                if drawn {
                    let hot = cursor.hotSpot
                    let hx = UInt16(clamping: Int(hot.x * scale))
                    let hy = UInt16(clamping: Int(hot.y * scale))
                    var head: [UInt8] = [0x06]
                    head += be16(hx)
                    head += be16(hy)
                    head += be16(UInt16(w))
                    head += be16(UInt16(h))
                    message = Data(head)
                    message.append(contentsOf: pixels)
                }
            }
        }
        guard message != lastCursor else { return }
        lastCursor = message
        send(message)
    }

    /// Ana ekranı yakalamaya başlar.
    private func startCapture() {
        capturer?.stop()
        let cap = Capturer(
            tuning: tuning,
            paused: videoPaused,
            cursor: !localCursor,
            onFrame: { [weak self] data, key in self?.sendVideo(data, key: key) },
            onSize: { [weak self] w, h in
                self?.send(Data([0x02] + be16(UInt16(clamping: w)) + be16(UInt16(clamping: h))))
                // Yeni boyut iletisinden sonra imleç yeniden gönderilsin.
                DispatchQueue.main.async { self?.lastCursor = Data() }
            },
            onError: { [weak self] message in
                DispatchQueue.main.async { self?.captureFailed(message) }
            })
        cap.onNote = { [weak self] text in DispatchQueue.main.async { self?.remoteLog(text) } }
        cap.onHEVCFrame = { [weak self] data, key in self?.sendVideo(data, key: key, hevc: true) }
        capturer = cap
        cap.start()
    }

    private func displayLayout() -> String {
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        var count: UInt32 = 0
        _ = CGGetActiveDisplayList(16, &ids, &count)
        let main = CGMainDisplayID()
        return "\(ids.prefix(Int(count))) \(CGDisplayBounds(main)) \(CGDisplayCopyDisplayMode(main)?.pixelWidth ?? 0)"
    }

    /// Ekran eklendi, kalktı ya da boyutu değişti (Dock gibi küçük değişiklikler sayılmaz).
    private func screensChanged() {
        let layout = displayLayout()
        guard layout != lastLayout else { return }
        lastLayout = layout
        restartCapture()
        phone?.refresh()
        appMirror?.refresh()
        // Uyanma gibi geçici durumlarda macOS'un kendi sahte ekranı kısa süre görünebilir: 5 sn beklenir.
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [weak self] in
            guard let self, self.stage == .streaming, MainKeeper.dropIfMonitor() else { return }
            self.remoteLog("Mac'e monitör takılmış: yedek ekran kapatıldı")
        }
    }

    /// Yakalama durdu. Ekran düzeni değişince macOS akışı durdurabilir: uyarı açılmaz, yeniden başlatılır.
    /// Uyarı yalnız üst üste başarısız olursa açılır (örneğin Ekran Kaydı izni yoksa).
    private func captureFailed(_ message: String) {
        guard stage == .streaming else { return }
        // Pes edilmez (monitörsüz Mac'te uyarıyı kimse göremez, görüntü bir daha gelmezdi): sık
        // başarısızlıkta aralık uzar, neden Windows günlüğüne yazılır.
        let calm = allowRestart(&captureRestarts)
        if !calm { remoteLog("Yakalama: \(message)") }
        if !calm && !CGPreflightScreenCaptureAccess() && !captureWarned {
            captureWarned = true
            app?.show(error: message)
        }
        restartCapture(after: calm ? 1 : 10)
    }

    /// iPhone görüntüsü durdu: yeniden kurulur; olmazsa Mac ekranında uyarı açılmaz, Windows'ta bildirim çıkar.
    private func phoneCaptureFailed(_ message: String) {
        guard stage == .streaming, phone != nil else { return }
        guard allowRestart(&phoneRestarts) else {
            sendState(mode: 2, ok: true, message)
            return
        }
        phone?.refresh()
    }

    /// Son 30 sn'de en çok 5 yeniden başlatma: sürekli başarısız olan yakalama döngüye girmesin.
    private func allowRestart(_ history: inout [Date]) -> Bool {
        let now = Date()
        history = history.filter { now.timeIntervalSince($0) < 30 } + [now]
        guard history.count > 5 else { return true }
        history = []
        return false
    }

    /// Son değişiklikten 1 sn sonra başlar: ekran düzeni oturmadan başlatılan akış yanlış ekrana gitmesin.
    private func restartCapture(after delay: TimeInterval = 1) {
        restartWork?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.stage == .streaming else { return }
            self.startCapture()
            self.restartScreens()
            self.extras?.displaysChanged()
            self.appMirror?.refresh()
        }
        restartWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: work)
    }

    /// Ek özelliklerin verisi; ses ve resimler görüntü sınırını doldurmasın diye dosya verisi gibi sayılır.
    private func sendExtra(_ data: Data) {
        sendQueue.async { [weak self] in
            guard let self else { return }
            // Ağ tıkandıysa ses biriktirilmez (gecikmesi büyürdü).
            if data.first == 0x37 && self.inFlight > 1_500_000 { return }
            self.sendNow(data, file: true)
        }
    }

    /// Görünmez ekrandaki iPhone Mirroring penceresini yakalamaya başlar (pencere yer ya da boyut
    /// değiştirdiyse yeniden).
    private func startPhoneCapture(_ display: SCDisplay, _ rect: CGRect, _ scale: CGFloat) {
        phoneCapturer?.stop()
        let cap = Capturer(
            tuning: tuning,
            region: (display, rect, scale),
            paused: phonePaused,
            cursor: false,
            onFrame: { [weak self] data, key in self?.sendVideo(data, key: key, phone: true) },
            onSize: { [weak self] w, h in
                self?.send(Data([0x0A] + be16(UInt16(clamping: w)) + be16(UInt16(clamping: h))))
            },
            onError: { [weak self] message in
                DispatchQueue.main.async { self?.phoneCaptureFailed(message) }
            })
        phoneCapturer = cap
        cap.start()
    }

    // --- iPhone kipi

    private func setPhoneMode(_ on: Bool) {
        guard on != (phone != nil) else {
            // Yinelenen istek de yanıtlanır (Windows yanıt bekler).
            sendState(mode: on ? 2 : 0, ok: true, "")
            return
        }
        if on {
            // iPhone Mirroring tektir: ikinci bilgisayar aynı pencereyi çekiştirir, kapanışı öbürününkini de kapatırdı.
            if PhoneMirror.current != nil {
                sendState(mode: 0, ok: false, L("iPhone'u şu an başka bir bilgisayar kullanıyor.", "Another computer is using the iPhone right now."))
                return
            }
            let p = PhoneMirror(
                onReady: { [weak self] display, rect, scale in self?.phoneReady(display, rect, scale) },
                onError: { [weak self] message in self?.phoneFailed(message) })
            phone = p
            PhoneMirror.current = p
            phoneAnnounced = false
            rememberFront()
            sendState(mode: 2, ok: true, L("iPhone Mirroring açılıyor…", "Opening iPhone Mirroring…"))
            p.start()
        } else {
            endPhone()
            sendState(mode: 0, ok: true, "")
        }
    }

    /// Fare olaylarının eşlendiği alan: iPhone penceresi, ek ekran ya da ana ekran.
    private func updateArea() {
        if phoneMouse, let p = phone {
            injector.area = { [weak p] in p?.frame }
        } else if appMouse {
            // Pencere henüz bulunmadıysa nil: fare Mac masaüstüne gitmez.
            injector.area = { [weak self] in self?.appMirror?.frame }
        } else if wantedMouse != 0, let s = screens[wantedMouse] {
            screenMouse = wantedMouse
            let id = s.display.displayID
            injector.area = { CGDisplayBounds(id) }
        } else {
            screenMouse = 0
            injector.area = nil
        }
    }

    // --- Ek ekranlar

    /// Görüntü kalitesi: monitörsüz Mac'te ana ekran istenen çözünürlükteki yedek ekrana alınır. Monitörlü
    /// Mac'te (yedek kapatılır) yalnız akış sınırı değişir.
    private func setQuality(_ value: UInt8) {
        let q = min(value, 5)
        let size = Int(q % 3)
        let fast = q >= 3
        guard q != quality else { return }
        quality = q
        tuning.windowSide = size == 0 ? 1920 : 3840
        tuning.mainSide = [1920, 2560, 3840][size]
        tuning.frameRate = fast ? 120 : 60
        switch q {
        case 0: MainKeeper.wish(self, nil)
        case 3: MainKeeper.wish(self, (pixels: (1920, 1080), hiDPI: false, hz: 120))
        default: MainKeeper.wish(self, (pixels: (3840, 2160), hiDPI: true, hz: fast ? 120 : 60))
        }
        if !MainKeeper.applyMode() { remoteLog("Görüntü kalitesi: ana ekran kipi değiştirilemedi") }
        remoteLog("Görüntü kalitesi: \(["normal", "2K", "4K"][size])\(fast ? ", 120 kare/sn" : "")")
        if q == 0 {
            qualityTimer?.invalidate()
            qualityTimer = nil
            if qualityAcquired {
                qualityAcquired = false
                MainKeeper.release()
            }
            qualitySettled()
            return
        }
        guard !qualityAcquired else {
            qualitySettled()
            return
        }
        qualityAcquired = true
        MainKeeper.acquire()
        // Yedek ekran hazır olunca (monitörsüz Mac'te ana ekran olur) yakalama yeni boyutla başlar.
        qualityTimer?.invalidate()
        let t = Timer(timeInterval: 0.2, repeats: true) { [weak self] timer in
            guard MainKeeper.ready() else { return }
            timer.invalidate()
            self?.qualityTimer = nil
            if MainKeeper.standIn == nil { self?.remoteLog("Görüntü kalitesi: yedek ekran yok (Mac'te monitör var ya da sanal ekran açılamadı), çözünürlük değişmedi") }
            MainKeeper.applyMode()
            self?.qualitySettled()
        }
        RunLoop.main.add(t, forMode: .common)
        qualityTimer = t
    }

    /// Ana ekranın çözünürlüğü değişti: ek ekranların yeri ana ekranın yeni boyutuna göre düzeltilir.
    private func qualitySettled() {
        restartCapture(after: 1.5)
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in
            guard let self, self.stage == .streaming else { return }
            self.remoteLog("Ana ekran: \(MainKeeper.currentPixels)")
            if !self.wantedScreens.isEmpty { self.applyScreens() }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 15) { [weak self] in
            guard let self, self.stage == .streaming else { return }
            self.remoteLog("Ana ekran (15 sn sonra): \(MainKeeper.currentPixels)")
        }
    }

    /// Windows günlüğüne bir satır (ek ekranlar gibi Mac'te görünmeyen adımlar izlenebilsin).
    private func remoteLog(_ text: String) {
        send(Data([0x0D]) + Data(text.utf8))
    }

    /// Windows ek monitör düzenini bildirdi: eksik ekranlar açılır, fazlalar kaldırılır.
    private func setLayout(_ b: [UInt8]) {
        var wanted: [(index: UInt8, width: Int, height: Int, x: Int, y: Int)] = []
        let n = Int(b[1])
        if n > 0, b.count >= 6 {
            windowsPrimary = (Int(b[2]) << 8 | Int(b[3]), Int(b[4]) << 8 | Int(b[5]))
        }
        for i in 0..<n {
            let o = 6 + i * 9
            guard b.count >= o + 9 else { break }
            let w = Int(b[o + 1]) << 8 | Int(b[o + 2]), h = Int(b[o + 3]) << 8 | Int(b[o + 4])
            let x = Int(Int16(bitPattern: UInt16(b[o + 5]) << 8 | UInt16(b[o + 6])))
            let y = Int(Int16(bitPattern: UInt16(b[o + 7]) << 8 | UInt16(b[o + 8])))
            guard b[o] != 0, (320...7680).contains(w), (240...4320).contains(h),
                  !wanted.contains(where: { $0.index == b[o] }) else { continue }
            wanted.append((b[o], w, h, x, y))
        }
        refusedLayout = nil
        screenAttempts = [:]
        failedScreens = []
        remoteLog("Ek ekranlar istendi: \(wanted.map { "\($0.index) \($0.width)×\($0.height) @\($0.x),\($0.y)" }.joined(separator: ", "))")
        screenWaitLogged = false
        if !wanted.isEmpty, let owner = MainKeeper.screensOwner, owner !== self {
            remoteLog("Ek ekranlar: şu an başka bir bilgisayar kullanıyor")
            // Sayı 0: sınır değil, başka bir bilgisayar kullanıyor. O bırakınca yeniden denenir.
            for want in wanted { send(Data([0x0F, want.index, 0])) }
            refusedLayout = b
            sendState(mode: 2, ok: true, L("Ek Mac ekranlarını şu an başka bir bilgisayar kullanıyor.", "Another computer is using the extra Mac displays right now."))
            wanted = []
        }
        wantedScreens = Array(wanted.prefix(8))
        applyScreens()
    }

    /// Ek ekranlar boşaldı: daha önce geri çevrilen düzen yeniden denenir.
    func retryLayout() {
        guard stage == .streaming, let b = refusedLayout else { return }
        setLayout(b)
    }

    private func applyScreens() {
        for (index, s) in screens {
            let keep = wantedScreens.contains { $0.index == index && $0.width == s.width && $0.height == s.height }
            guard !keep else { continue }
            removeScreen(index)
        }
        for want in wantedScreens {
            if let s = screens[want.index] { MainKeeper.origins[s.display.displayID] = macOrigin(want.x, want.y) }
        }
        if wantedScreens.isEmpty {
            if MainKeeper.screensOwner === self {
                MainKeeper.screensOwner = nil
                let app = self.app
                DispatchQueue.main.async { app?.screensFreed() }
            }
            screenTimer?.invalidate()
            screenTimer = nil
            if screensAcquired {
                screensAcquired = false
                MainKeeper.release()
            }
            return
        }
        MainKeeper.screensOwner = self
        if !screensAcquired {
            screensAcquired = true
            MainKeeper.acquire()
        }
        screensArranged = false
        screenWaitSince = Date()
        startScreenTimer()
    }

    private func removeScreen(_ index: UInt8) {
        guard let s = screens.removeValue(forKey: index) else { return }
        s.capturer?.stop()
        MainKeeper.origins.removeValue(forKey: s.display.displayID)
        if screenMouse == index { updateArea() }
    }

    /// Windows'taki yer (birincil monitöre göre) → Mac'teki yer (ana ekrana göre). Mac'in ana ekranı
    /// Windows'un birincil monitöründen farklı boyutta olabilir: sağdaki/alttaki ekranlar ana ekranın
    /// kenarına bitiştirilir (üst üste binmesin).
    private func macOrigin(_ x: Int, _ y: Int) -> CGPoint {
        let main = CGDisplayBounds(MainKeeper.standIn?.displayID ?? CGMainDisplayID())
        let mx = x >= windowsPrimary.width ? x - windowsPrimary.width + Int(main.width) : x
        let my = y >= windowsPrimary.height ? y - windowsPrimary.height + Int(main.height) : y
        return CGPoint(x: mx, y: my)
    }

    private func startScreenTimer() {
        guard screenTimer == nil else { return }
        let t = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in self?.screenTick() }
        RunLoop.main.add(t, forMode: .common)
        screenTimer = t
    }

    /// Yedek ekran hazır olunca ek ekranlar açılır, yerlerine konur, yakalanır.
    private func screenTick() {
        guard stage == .streaming else { return }
        guard MainKeeper.ready() else {
            if !screenWaitLogged && Date().timeIntervalSince(screenWaitSince) > 6 {
                screenWaitLogged = true
                remoteLog("Ek ekranlar: ana ekran yedeği hazır olmadı (ana ekran \(CGMainDisplayID()))")
            }
            return
        }
        for want in wantedScreens where screens[want.index] == nil && !failedScreens.contains(want.index) {
            let tries = screenAttempts[want.index, default: 0]
            guard tries < 20 else { continue }
            screenAttempts[want.index] = tries + 1
            let mm = CGSize(width: Double(want.width) * 0.26, height: Double(want.height) * 0.26)
            guard let d = PhoneMirror.makeDisplay(name: "Ayna Mac \(Int(want.index) + 1)", product: 10 + UInt32(want.index),
                                                  pixels: (want.width, want.height), hiDPI: false, millimeters: mm) else {
                if tries + 1 == 20 {
                    remoteLog("Ek ekran \(want.index): sanal ekran açılamadı")
                    sendState(mode: 2, ok: true, L("Ek Mac ekranı açılamadı.", "An extra Mac display could not be created."))
                }
                continue
            }
            remoteLog("Ek ekran \(want.index): sanal ekran \(d.displayID) açıldı")
            screens[want.index] = ExtraScreen(index: want.index, display: d, width: want.width, height: want.height)
            MainKeeper.origins[d.displayID] = macOrigin(want.x, want.y)
            screensArranged = false
            if wantedMouse == want.index { updateArea() }
        }
        // Apple çipleri aynı anda belli sayıda ekran çalıştırır (sanal ekranlar da sayılır): sınırı aşan ekran
        // açılır ama etkinleşmez. 6 sn'de etkinleşmeyen bırakılır, Windows'a bildirilir; kalanlarla sürülür.
        let inactive = screens.values.filter { CGDisplayIsActive($0.display.displayID) == 0 }
        if !inactive.isEmpty {
            guard inactive.allSatisfy({ Date().timeIntervalSince($0.created) > 6 }) else { return }
            let activeCount = MainKeeper.activeDisplays().count
            for s in inactive {
                remoteLog("Ek ekran \(s.index): etkinleşmedi, bırakıldı (etkin ekranlar \(MainKeeper.activeDisplays()))")
                send(Data([0x0F, s.index, UInt8(clamping: activeCount)]))
                failedScreens.insert(s.index)
                removeScreen(s.index)
            }
            screensArranged = false
        }
        if !screensArranged {
            screensArranged = true
            MainKeeper.arrange()
        }
        var done = wantedScreens.allSatisfy {
            screens[$0.index] != nil || failedScreens.contains($0.index) || screenAttempts[$0.index, default: 0] >= 20
        }
        for s in screens.values where s.capturer == nil {
            done = false
            if !s.lookingUp { startScreenCapture(s) }
        }
        if done {
            screenTimer?.invalidate()
            screenTimer = nil
        }
    }

    private func startScreenCapture(_ s: ExtraScreen) {
        s.lookingUp = true
        let id = s.display.displayID
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { content, _ in
            let found = content?.displays.first(where: { $0.displayID == id })
            DispatchQueue.main.async { [weak self, weak s] in
                guard let self, let s else { return }
                s.lookingUp = false
                guard self.stage == .streaming, self.screens[s.index] === s else { return }
                guard let found else {
                    s.misses += 1
                    if s.misses == 1 { self.remoteLog("Ek ekran \(s.index): ekran yakalama listesinde yok (yeniden denenecek)") }
                    // Liste geç yenilenebilir: arada beklenir.
                    s.lookingUp = true
                    DispatchQueue.main.asyncAfter(deadline: .now() + min(5, 0.2 * Double(s.misses))) { [weak s] in s?.lookingUp = false }
                    return
                }
                s.misses = 0
                let index = s.index
                let bounds = CGDisplayBounds(id)
                self.remoteLog("Ek ekran \(index): yakalanıyor \(Int(bounds.width))×\(Int(bounds.height)) @\(Int(bounds.minX)),\(Int(bounds.minY))")
                let cap = Capturer(
                    tuning: self.tuning,
                    region: (found, CGRect(origin: .zero, size: bounds.size), 1),
                    paused: self.screenPaused[index] ?? true,
                    cursor: false,
                    onFrame: { [weak self] data, key in self?.sendScreenVideo(index, data, key: key) },
                    onSize: { [weak self] w, h in
                        self?.send(Data([0x0C, index] + be16(UInt16(clamping: w)) + be16(UInt16(clamping: h))))
                    },
                    onError: { [weak self] message in
                        DispatchQueue.main.async {
                            self?.remoteLog("Ek ekran \(index): \(message)")
                            self?.screenCaptureFailed(index)
                        }
                    })
                s.capturer?.stop()
                s.capturer = cap
                cap.start()
            }
        }
    }

    private func screenCaptureFailed(_ index: UInt8) {
        guard stage == .streaming, let s = screens[index] else { return }
        s.capturer?.stop()
        guard allowRestart(&screenRestarts[index, default: []]) else {
            // Sık başarısızlıkta pes edilmez, ara verilir.
            let dead = s.capturer
            remoteLog("Ek ekran \(index): yakalama sık duruyor, 10 sn sonra yeniden denenecek")
            DispatchQueue.main.asyncAfter(deadline: .now() + 10) { [weak self, weak s] in
                guard let self, let s, self.stage == .streaming, self.screens[index] === s, s.capturer === dead else { return }
                s.capturer = nil
                self.startScreenTimer()
            }
            return
        }
        s.capturer = nil
        startScreenTimer()
    }

    /// Ekran düzeni değişti: ek ekranların yakalaması yeniden kurulur.
    private func restartScreens() {
        guard !screens.isEmpty else { return }
        for s in screens.values {
            s.capturer?.stop()
            s.capturer = nil
        }
        startScreenTimer()
    }

    private func sendScreenVideo(_ index: UInt8, _ data: Data, key: Bool) {
        sendQueue.async { [weak self] in
            guard let self else { return }
            let pending = self.inFlight - self.fileInFlight
            if pending > self.tuning.backlog {
                self.screenNeedKey[index] = true
                return
            }
            if self.screenNeedKey[index] == true && !key {
                if pending < 128_000 {
                    DispatchQueue.main.async { self.screens[index]?.capturer?.requestKeyframe() }
                }
                return
            }
            if key { self.screenNeedKey[index] = false }
            self.sendNow(Data([0x0B, index, key ? 1 : 0]) + data)
        }
    }

    // --- Uygulama penceresi

    private func openApp(_ path: String) {
        endApp()
        guard let url = allowedApp(path) else {
            sendAppClosed(L("Uygulama Mac'te bulunamadı.", "The app was not found on the Mac."))
            return
        }
        let mirror = AppMirror(
            url: url,
            dragging: { [weak self] in self?.injector.leftDown ?? false },
            onReady: { [weak self] display, running, rect, scale in self?.startAppCapture(display, running, rect, scale) },
            onEnd: { [weak self] message in
                self?.closeApp()
                self?.sendAppClosed(message)
            })
        mirror.tuning = tuning
        appMirror = mirror
        appRestarts = []
        mirror.start()
    }

    private func endApp() {
        appMirror?.stop()
        appMirror = nil
        appCapturer?.stop()
        appCapturer = nil
    }

    /// Fare ve klavye de Mac'e döner (yoksa fare olmayan pencereye eşlenip düşerdi).
    private func closeApp() {
        setAppTarget(mouse: false, keyboard: false)
        endApp()
    }

    private func sendAppClosed(_ reason: String) {
        send(Data([0x44, 0, 0, 0, 0]) + Data(reason.utf8))
    }

    private func startAppCapture(_ display: SCDisplay, _ running: SCRunningApplication, _ rect: CGRect, _ scale: CGFloat) {
        guard stage == .streaming, appMirror != nil else { return }
        appCapturer?.stop()
        let cap = Capturer(
            tuning: tuning,
            region: (display, rect, scale),
            only: running,
            paused: appPaused,
            cursor: false,
            onFrame: { [weak self] data, key in self?.sendAppVideo(data, key: key) },
            onSize: { [weak self] w, h in
                var message: [UInt8] = [0x44]
                message += be16(UInt16(clamping: w))
                message += be16(UInt16(clamping: h))
                message.append(UInt8(clamping: Int(scale)))
                self?.send(Data(message))
            },
            onError: { [weak self] message in
                DispatchQueue.main.async { self?.appCaptureFailed(message) }
            })
        appCapturer = cap
        cap.start()
    }

    private func appCaptureFailed(_ message: String) {
        guard stage == .streaming, let mirror = appMirror else { return }
        guard allowRestart(&appRestarts) else {
            closeApp()
            sendAppClosed(message)
            return
        }
        mirror.refresh()
    }

    private func sendAppVideo(_ data: Data, key: Bool) {
        sendQueue.async { [weak self] in
            guard let self else { return }
            let pending = self.inFlight - self.fileInFlight
            if pending > self.tuning.backlog {
                self.needAppKey = true
                return
            }
            if self.needAppKey && !key {
                if pending < 128_000 {
                    DispatchQueue.main.async { self.appCapturer?.requestKeyframe() }
                }
                return
            }
            if key { self.needAppKey = false }
            self.sendNow(Data([0x43, key ? 1 : 0]) + data)
        }
    }

    private func setAppTarget(mouse: Bool, keyboard: Bool) {
        if mouse != appMouse {
            appMouse = mouse
            if mouse { releasePointerLock() }
            updateArea()
        }
        if keyboard != appKeyboard {
            appKeyboard = keyboard
            if keyboard { appMirror?.focus() }
        }
    }

    private func releasePointerLock() {
        guard pointerLocked else { return }
        pointerLocked = false
        injector.relative = false
        send(Data([0x08, 0]))
    }

    private func endPhone() {
        setPhoneTarget(mouse: false, keyboard: false)
        phoneCapturer?.stop()
        phoneCapturer = nil
        phone?.stop()
        phone = nil
    }

    private func phoneReady(_ display: SCDisplay, _ rect: CGRect, _ scale: CGFloat) {
        guard phone != nil, stage == .streaming else { return }
        startPhoneCapture(display, rect, scale)
        if phoneKeyboard { _ = focusPhone() }
        if !phoneAnnounced {
            phoneAnnounced = true
            sendState(mode: 2, ok: true, L("iPhone hazır: görev çubuğundaki iPhone simgesine tıklayın.", "iPhone is ready: click the iPhone icon on the taskbar."))
        }
    }

    private func phoneFailed(_ message: String) {
        guard phone != nil else { return }
        endPhone()
        sendState(mode: 0, ok: false, message)
    }

    /// Windows hangi pencerenin kullanıldığını bildirdi. Fare imlecin üstünde durduğu pencereyi,
    /// klavye etkin pencereyi izler: fare Mac penceresinden geçerken öndeki uygulama değişmez.
    private func setPhoneTarget(mouse: Bool, keyboard: Bool) {
        let mouse = mouse && phone != nil
        let keyboard = keyboard && phone != nil
        if mouse != phoneMouse {
            phoneMouse = mouse
            if mouse { releasePointerLock() }
            updateArea()
        }
        if keyboard != phoneKeyboard {
            phoneKeyboard = keyboard
            if keyboard { _ = focusPhone() } else { restoreFront() }
        }
    }

    /// iPhone Mirroring'i öne alır; öndeyse true. Öndeki uygulama geri getirilmek üzere hatırlanır.
    private func focusPhone() -> Bool {
        guard let phone else { return false }
        rememberFront()
        return phone.focus()
    }

    private func rememberFront() {
        if let front = NSWorkspace.shared.frontmostApplication, front.bundleIdentifier != PhoneMirror.bundleID {
            previousApp = front
        }
    }

    /// Klavye Mac'e döndü. Önceki uygulama bilinmiyorsa (iPhone Mirroring baştan öndeydi) Finder öne
    /// gelir; yoksa tuşlar görünmez ekrandaki iPhone Mirroring'e gitmeyi sürdürürdü.
    private func restoreFront() {
        let front = NSWorkspace.shared.frontmostApplication
        let finder = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.finder").first
        let target = previousApp ?? (front?.bundleIdentifier == PhoneMirror.bundleID ? finder : nil)
        previousApp = nil
        guard let app = target, !app.isTerminated else { return }
        AXUIElementSetAttributeValue(AXUIElementCreateApplication(app.processIdentifier), kAXFrontmostAttribute as CFString,
                                     kCFBooleanTrue)
    }

    private func sendState(mode: UInt8, ok: Bool, _ text: String) {
        send(Data([0x05, mode, ok ? 1 : 0]) + Data(text.utf8))
    }

    // --- Oturum mesajları

    private func handle(_ m: Data) {
        guard let type = m.first else { return }
        let b = [UInt8](m)
        switch type {
        case 0x10 where b.count >= 5:
            injector.move(readBE16(m, 1), readBE16(m, 3))
        case 0x11 where b.count >= 7:
            if b[1] == 0 && b[2] == 1 {
                // Yeni basış: önceki sürüklemenin dosyaları artık istenemez.
                dragBaseline = NSPasteboard(name: .drag).changeCount
                if listIsDrag { listed = [] }
            }
            if b[2] == 1 && appMouse { appMirror?.focus() }
            injector.button(b[1], down: b[2] == 1, readBE16(m, 3), readBE16(m, 5))
        case 0x12 where b.count >= 5:
            if appMouse { appMirror?.focus() }
            injector.scroll(dx: Int16(bitPattern: readBE16(m, 1)), dy: Int16(bitPattern: readBE16(m, 3)))
        case 0x13 where b.count >= 4:
            // iPhone penceresindeyken tuş basışı yalnız iPhone Mirroring öndeyken gider (yoksa öne
            // alınır, basış düşer); bırakış her zaman gider (tuş basılı kalmasın).
            if b[3] == 1, phoneKeyboard, !focusPhone() { return }
            if b[3] == 1 && appKeyboard { appMirror?.focus() }
            if b[3] == 1 { lastKeyDown = Date() }
            injector.key(readBE16(m, 1), down: b[3] == 1)
        case 0x14:
            capturer?.requestKeyframe()
        case 0x15 where b.count >= 9:
            send(Data([0x03]) + m.dropFirst().prefix(8))
        case 0x16 where b.count >= 2:
            videoPaused = b[1] == 1
            capturer?.setPaused(videoPaused)
        case 0x17:
            close()
        case 0x18 where b.count >= 2:
            switch b[1] {
            case 0: setPhoneMode(false)
            case 2: setPhoneMode(true)
            default:
                // Eski Windows sürümü iPhone'u Mac penceresinde bekler; yeni görüntü iletisini tanımaz.
                sendState(mode: 0, ok: false, L("Windows'taki Ayna'yı güncelleyin.", "Update Ayna on Windows."))
            }
        case 0x19 where b.count >= 3:
            setPhoneTarget(mouse: b[1] == 1, keyboard: b[2] == 1)
            setAppTarget(mouse: b[1] == 2, keyboard: b[2] == 2)
        case 0x1C:
            phoneCapturer?.requestKeyframe()
        case 0x2B where b.count >= 2:
            // Yetenek baytı (yeni Windows): 1 = HEVC çözülür.
            let hevc = b.count >= 3 && b[2] & 1 != 0
            if hevc != tuning.hevc {
                tuning.hevc = hevc
                // Kalite aynı kaldıysa da kodlayıcı yeni yeteneğe göre yeniden kurulur (yalnız HEVC'nin
                // kullanıldığı kalitelerde: 4K ve 2K'da 120 kare/sn).
                if min(b[1], 5) == quality, quality == 2 || quality >= 4 { restartCapture(after: 0.1) }
            }
            setQuality(b[1])
        case 0x1E where b.count >= 2:
            setLayout(b)
        case 0x1F where b.count >= 2:
            wantedMouse = b[1]
            updateArea()
        case 0x29 where b.count >= 3:
            screenPaused[b[1]] = b[2] == 1
            screens[b[1]]?.capturer?.setPaused(b[2] == 1)
        case 0x2A where b.count >= 2:
            screens[b[1]]?.capturer?.requestKeyframe()
        case 0x1D where b.count >= 2:
            phonePaused = b[1] == 1
            phoneCapturer?.setPaused(phonePaused)
        case 0x20 where b.count >= 23:
            putBegin(b)
        case 0x21 where b.count >= 5:
            let id = readBE32(b, 1)
            let data = Data(b[5...])
            pendingWrite += data.count
            fileClip.received()
            fileQueue.async { [weak self] in
                self?.putData(id, data)
                DispatchQueue.main.async { self?.pendingWrite -= data.count }
            }
        case 0x22 where b.count >= 5:
            let id = readBE32(b, 1)
            fileQueue.async { [weak self] in self?.putEnd(id) }
        case 0x23:
            dragQuery()
        case 0x24 where b.count >= 5:
            get(readBE32(b, 1))
        case 0x25 where b.count >= 10:
            let (x, y) = (readBE16(m, 1), readBE16(m, 3))
            let count = Int(readBE16(m, 5)), folder = b[7] == 1
            let len = Int(UInt16(b[8]) << 8 | UInt16(b[9]))
            guard b.count >= 10 + len else { break }
            let name = String(decoding: b[10..<(10 + len)], as: UTF8.self)
            injector.move(x, y)
            let screen = CGDisplayBounds(CGMainDisplayID())
            let point = CGPoint(x: screen.minX + CGFloat(x) / 65535 * screen.width, y: screen.minY + CGFloat(y) / 65535 * screen.height)
            let preview = dragPreview ?? DragPreview()
            dragPreview = preview
            preview.show(at: point, name: name, count: count, folder: folder)
        case 0x26:
            dragPreview?.hide()
        case 0x28 where b.count >= 2:
            clipEnabled = b[1] == 1
            if !clipEnabled { clipKind = 0; clipBuffer = Data() }
        case 0x27 where b.count >= 3 && clipEnabled:
            if b[2] & 1 != 0 {
                clipKind = b[1]
                clipBuffer = Data()
            }
            // Sınırı aşan içerik bütünüyle bırakılır (sonraki parçalar da yok sayılır).
            guard clipKind != 0, clipBuffer.count + (b.count - 3) <= Self.maxClipImageIn else {
                clipKind = 0
                clipBuffer = Data()
                break
            }
            clipBuffer.append(m.dropFirst(3))
            if b[2] & 2 != 0 {
                applyClip(clipKind, clipBuffer)
                clipKind = 0
                clipBuffer = Data()
            }
        case 0x1B where b.count >= 5:
            injector.relMove(Int16(bitPattern: readBE16(m, 1)), Int16(bitPattern: readBE16(m, 3)))
        case 0x1A:
            // Windows imleci kendisi çiziyor: Mac imleci görüntüden çıkar, şekli ayrıca gönderilir.
            guard !localCursor else { break }
            localCursor = true
            capturer?.setCursorShown(false)
            let timer = Timer(timeInterval: 0.05, repeats: true) { [weak self] _ in self?.sendCursor() }
            RunLoop.main.add(timer, forMode: .common)
            cursorTimer = timer
        case 0x40:
            let send: (Data) -> Void = { [weak self] data in self?.sendExtra(data) }
            guard let capturer else { send(Data([0x3C])); break }
            capturer.snapshot { png in send(Data([0x3C]) + (png ?? Data())) }
        case 0x2D where b.count >= 2:
            fileClip.share = b[1] & 64 != 0
            _ = extras?.handle(type, m)
        case 0x41 where b.count >= 2:
            fileClip.offer(b[1] == 1)
        case 0x42 where b.count >= 5:
            let batch = readBE32(b, 1)
            fileClip.begin(batch)
            fileQueue.async { [weak self] in self?.stageBegin(batch) }
        case 0x43 where b.count >= 6:
            let batch = readBE32(b, 1), ok = b[5] == 1
            // Dosya kuyruğundan geçer: son dosya yerine konduktan sonra.
            fileQueue.async { [weak self] in
                let staged = self?.batches.removeValue(forKey: batch)
                DispatchQueue.main.async {
                    guard let self, self.stage == .streaming else {
                        if let dir = staged?.dest { try? FileManager.default.removeItem(at: dir) }
                        return
                    }
                    if ok && staged?.failed == true {
                        self.note(L("Kopyalanan dosyalar Mac'e yazılamadı.", "The copied files could not be written on the Mac."))
                    }
                    self.fileClip.end(batch, staged?.dest, ok: ok && staged?.failed == false)
                }
            }
        case 0x44:
            sendList(1, fileClip.copied)
        case 0x45 where b.count >= 5:
            find(readBE32(b, 1), String(decoding: b[5...], as: UTF8.self))
        case 0x46 where b.count >= 8:
            foundDo(readBE32(b, 1), Int(readBE16(m, 5)), b[7])
        case 0x47 where b.count >= 2:
            if b[1] == 1 { openApp(String(decoding: b[2...], as: UTF8.self)) } else { closeApp() }
        case 0x48 where b.count >= 5:
            appMirror?.resize(CGSize(width: Int(readBE16(m, 1)), height: Int(readBE16(m, 3))))
        case 0x49 where b.count >= 2:
            appPaused = b[1] == 1
            appCapturer?.setPaused(appPaused)
        case 0x4A:
            appCapturer?.requestKeyframe()
        default:
            _ = extras?.handle(type, m)
        }
    }

    // --- Dosyalar: Windows → Mac

    private func putBegin(_ b: [UInt8]) {
        let batch = readBE32(b, 1), id = readBE32(b, 5), size = readBE64(b, 9)
        let x = UInt16(b[17]) << 8 | UInt16(b[18]), y = UInt16(b[19]) << 8 | UInt16(b[20])
        let len = Int(UInt16(b[21]) << 8 | UInt16(b[22]))
        guard b.count >= 23 + len else { return }
        let name = String(decoding: b[23..<(23 + len)], as: UTF8.self)
        let screen = CGDisplayBounds(CGMainDisplayID())
        let point = CGPoint(x: screen.minX + CGFloat(x) / 65535 * screen.width, y: screen.minY + CGFloat(y) / 65535 * screen.height)
        fileQueue.async { [weak self] in self?.putOpen(batch: batch, id: id, size: size, point: point, name: name) }
    }

    private func note(_ text: String) {
        send(Data([0x3D]) + Data(text.utf8))
    }

    /// Yapıştırılacak dosyalar Masaüstü'ne değil, hazırlık klasörüne gelir.
    private func stageBegin(_ batch: UInt32) {
        FileClip.clean(olderThan: 3600)
        let dir = FileClip.root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let made = (try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)) != nil
        batches[batch] = IncomingBatch(dest: dir, staged: true, failed: !made)
    }

    private func putOpen(batch: UInt32, id: UInt32, size: UInt64, point: CGPoint, name: String) {
        if let old = incoming.removeValue(forKey: id) { discard(old) }
        if batches[batch] == nil {
            if batches.count > 64 { batches = batches.filter { $0.value.staged } }
            batches[batch] = IncomingBatch(dest: Files.dropFolder(at: point))
        }
        let fm = FileManager.default
        let temp = fm.temporaryDirectory.appendingPathComponent("ayna-\(UUID().uuidString)")
        guard incoming.count < 8 else {
            // Aynı anda çok dosya açılmaz; yine de "bitti" sayılır.
            incoming[id] = IncomingFile(batch: batch, temp: temp, target: nil, handle: nil, remaining: size)
            return
        }
        var target: URL?
        var handle: FileHandle?
        // Uygunsuz ad atlanır ama yine de "bitti" sayılır (Windows'taki sayaç tamamlansın).
        if var b = batches[batch], let parts = Files.safeParts(name) {
            let top = b.names[parts[0]] ?? Files.unique(parts[0], in: b.dest)
            b.names[parts[0]] = top
            batches[batch] = b
            target = parts.dropFirst().reduce(b.dest.appendingPathComponent(top)) { $0.appendingPathComponent($1) }
            if fm.createFile(atPath: temp.path, contents: nil) {
                handle = try? FileHandle(forWritingTo: temp)
            }
        }
        incoming[id] = IncomingFile(batch: batch, temp: temp, target: target, handle: handle, remaining: size)
    }

    private func putData(_ id: UInt32, _ data: Data) {
        guard let f = incoming[id], let h = f.handle else { return }
        let n = Int(min(UInt64(data.count), f.remaining))
        guard n > 0 else { return }
        if (try? h.write(contentsOf: data.prefix(n))) == nil {
            discard(f)
            incoming[id] = IncomingFile(batch: f.batch, temp: f.temp, target: nil, handle: nil, remaining: 0)
            return
        }
        f.remaining -= UInt64(n)
    }

    private func putEnd(_ id: UInt32) {
        guard let f = incoming.removeValue(forKey: id) else { return }
        try? f.handle?.close()
        // Bildirilen boyut gelmediyse dosya eksiktir, yerine konmaz.
        var placed = false
        if let target = f.target, f.handle != nil, f.remaining == 0 {
            let fm = FileManager.default
            let dir = target.deletingLastPathComponent()
            try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
            let final = dir.appendingPathComponent(Files.unique(target.lastPathComponent, in: dir))
            if (try? fm.moveItem(at: f.temp, to: final)) == nil {
                try? fm.removeItem(at: f.temp)
            } else {
                Files.quarantine(final)
                placed = true
            }
        } else {
            try? FileManager.default.removeItem(at: f.temp)
        }
        guard var b = batches[f.batch] else { return }
        b.done &+= 1
        if !placed { b.failed = true }
        batches[f.batch] = b
        // Dosya tam geldi ama yazılamadı (klasör izni, dolu disk): klasör adı boş gider, Windows bunu söyler.
        let refused = !placed && (f.handle == nil || f.remaining == 0)
        send(Data([0x35] + be32(f.batch) + be16(b.done)) + Data((refused ? "" : b.dest.path).utf8))
    }

    private func discard(_ f: IncomingFile) {
        try? f.handle?.close()
        try? FileManager.default.removeItem(at: f.temp)
    }

    // --- Dosyalar: Mac → Windows

    /// Windows sorar: fare basılıyken pencereden çıkıldı; Mac'te dosya sürükleniyor mu?
    private func dragQuery() {
        let pb = NSPasteboard(name: .drag)
        var items: [(url: URL, name: String, size: UInt64)] = []
        if injector.leftDown && pb.changeCount != dragBaseline,
           let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] {
            items = Files.expand(urls)
        }
        guard !items.isEmpty else {
            if listIsDrag { listed = [] }
            send(Data([0x30, 0, 0]))
            return
        }
        // Hazırlanan pano ya da indirme listesi sürüklemeyi bozmasın: boş yanıtlanır, kopya yeniden bildirilir.
        if listing != 0 {
            listingSerial += 1
            send(Data([0x40, listing, 0, 0]))
            if listing == 1 { fileClip.announce() }
            listing = 0
        }
        publish(items, [0x30])
        listIsDrag = true
    }

    /// Listeyi gönderir; Windows dosyaları sırasıyla ister (0x24).
    private func publish(_ items: [(url: URL, name: String, size: UInt64)], _ header: [UInt8]) {
        var body = Data()
        var urls: [URL] = []
        for item in items {
            let name = Data(item.name.utf8)
            guard name.count <= 4096, body.count < 2_000_000 else { break }
            body.append(contentsOf: be64(item.size) + be16(UInt16(name.count)))
            body.append(name)
            urls.append(item.url)
        }
        listed = urls
        listIsDrag = false
        listSerial += 1
        let serial = listSerial
        let message = Data(header + be16(UInt16(urls.count))) + body
        sendQueue.async { [weak self] in
            self?.sentList = serial
            self?.sendNow(message)
        }
    }

    /// Kopyalanan (1) ya da indirilecek (2) dosyaların listesi.
    private func sendList(_ purpose: UInt8, _ urls: [URL]) {
        if listing != 0 && listing != purpose { send(Data([0x40, listing, 0, 0])) }
        listing = purpose
        listingSerial += 1
        let serial = listingSerial
        listQueue.async { [weak self] in
            let items = Files.expand(urls)
            DispatchQueue.main.async {
                guard let self, self.listingSerial == serial, self.stage == .streaming else { return }
                self.listing = 0
                guard !items.isEmpty else {
                    self.send(Data([0x40, purpose, 0, 0]))
                    if purpose == 2 { self.note(L("İndirilecek dosya bulunamadı.", "There is no file to download.")) }
                    return
                }
                self.publish(items, [0x40, purpose])
                if items.count >= Files.maxItems {
                    self.note(L("En çok \(Files.maxItems) dosya alınır; kalanlar alınmadı.", "At most \(Files.maxItems) files are received; the rest were left out."))
                }
            }
        }
    }

    // --- Dosya arama

    private func find(_ serial: UInt32, _ text: String) {
        findWork?.cancel()
        let work = DispatchWorkItem { [weak self] in
            let hits = FileFinder.find(text)
            DispatchQueue.main.async {
                guard let self, self.stage == .streaming else { return }
                self.found = (serial, hits)
                self.send(FileFinder.message(serial, hits))
            }
        }
        findWork = work
        findQueue.async(execute: work)
    }

    /// Yalnız son aramada bulunanlar açılır ya da gönderilir.
    private func foundDo(_ serial: UInt32, _ index: Int, _ what: UInt8) {
        guard found.serial == serial, index < found.hits.count else {
            if what == 1 { send(Data([0x40, 2, 0, 0])) }
            return
        }
        let url = found.hits[index].url
        switch what {
        case 0: NSWorkspace.shared.open(url)
        case 1: sendList(2, [url])
        case 2: NSWorkspace.shared.activateFileViewerSelecting([url])
        default: break
        }
    }

    private func get(_ index: UInt32) {
        guard Int(index) < listed.count else {
            send(Data([0x34] + be32(index)))
            return
        }
        let url = listed[Int(index)], list = listSerial
        readQueue.async { [weak self] in self?.stream(url, index, list) }
    }

    /// Windows yeni bir listeye geçtiyse eskisinin dosyası gönderilmez (sıra numaraları karışmasın).
    private func sendFile(_ message: Data, _ list: Int) {
        sendQueue.async { [weak self] in
            guard let self, self.sentList == list else { return }
            self.sendNow(message, file: true)
        }
    }

    private func stream(_ url: URL, _ index: UInt32, _ list: Int) {
        // Listeden sonra bağlantıya dönüştürülmüş yol izlenmez; yalnız olağan dosya okunur.
        let fd = Darwin.open(url.path, O_RDONLY | O_NOFOLLOW)
        var st = stat()
        guard fd >= 0, fstat(fd, &st) == 0, (Int(st.st_mode) & Int(S_IFMT)) == Int(S_IFREG) else {
            if fd >= 0 { Darwin.close(fd) }
            sendFile(Data([0x34] + be32(index)), list)
            return
        }
        let h = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? h.close() }
        let size = UInt64(st.st_size)
        sendFile(Data([0x31] + be32(index) + be64(size)), list)
        while true {
            // Geri basınç: bekleyen dosya verisi ~1 MB'ı geçmez (görüntü ve girdi akmaya devam eder).
            while true {
                let (cancelled, pending) = sendQueue.sync { (filesCancelled || sentList != list, fileInFlight) }
                if cancelled { return }
                if pending < 1_000_000 { break }
                usleep(2_000)
            }
            guard let chunk = try? h.read(upToCount: Files.chunk), !chunk.isEmpty else { break }
            sendFile(Data([0x32] + be32(index)) + chunk, list)
        }
        sendFile(Data([0x33] + be32(index)), list)
    }

    func close() {
        guard stage != .closed else { return }
        let wasStreaming = stage == .streaming
        stage = .closed
        watchdog?.invalidate()
        cursorTimer?.invalidate()
        cursorTimer = nil
        diagTimer?.invalidate()
        diagTimer = nil
        clipTimer?.invalidate()
        clipTimer = nil
        clipBuffer = Data()
        if let screenObserver { NotificationCenter.default.removeObserver(screenObserver) }
        screenObserver = nil
        wakeObservers.forEach { NSWorkspace.shared.notificationCenter.removeObserver($0) }
        wakeObservers = []
        extras?.stop()
        extras = nil
        dragPreview?.hide()
        capturer?.stop()
        capturer = nil
        endPhone()
        closeApp()
        injector.pasteHook = nil
        findWork?.cancel()
        wantedScreens = []
        for index in Array(screens.keys) { removeScreen(index) }
        applyScreens()
        qualityTimer?.invalidate()
        qualityTimer = nil
        // Yalnız bu oturum değiştirdiyse: yarım kalmış bir bağlantının kapanışı süren oturumun çözünürlüğünü
        // bozmasın.
        if quality != 0 { MainKeeper.wish(self, nil) }
        if qualityAcquired {
            qualityAcquired = false
            MainKeeper.release()
        }
        // Başka bir bilgisayar hâlâ bağlıysa ekran onun istediği kipe döner.
        if quality != 0, MainKeeper.inUse { MainKeeper.applyMode() }
        injector.releaseAll()
        sendQueue.async { [self] in filesCancelled = true }
        fileQueue.async { [self] in
            for f in incoming.values { discard(f) }
            incoming.removeAll()
            for b in batches.values where b.staged { try? FileManager.default.removeItem(at: b.dest) }
            batches.removeAll()
        }
        if wasStreaming {
            // Güçlü yakalama: oturum listeden çıksa da veda iletisi gidip bağlantı kapanana dek yaşar.
            sendQueue.async { [self] in
                sendNow(Data([0x04]))
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { self.conn.cancel() }
            }
        } else {
            conn.cancel()
        }
        app?.sessionEnded(self)
    }
}

// MARK: - Otomatik güncelleme

/// GitHub'daki son sürümü denetler; yeni sürümü indirip doğrular, uygulamayı değiştirip yeniden
/// başlatır. Sürüm numarası GitHub Actions çalıştırma numarasıdır (CFBundleVersion); 0 olan yerel
/// derlemelerde kapalıdır.
///
/// Güven: CI her sürümde bir bildirge ("AYNA-SURUM <n>" + dosya özetleri) üretip projenin imza
/// anahtarıyla (bu uygulamayı imzalayan, yalnız GitHub gizli değişkenlerinde duran RSA anahtarı)
/// imzalar. Güncelleme yalnız imzası doğrulanan, sürümü etiketle aynı ve bu sürümden yeni olan
/// bildirgedeki özetle eşleşirse; açılan uygulama da aynı anahtarla imzalı ve içindeki sürüm
/// numarası aynıysa kurulur.
enum Updater {
    static let latest = URL(string: "https://api.github.com/repos/knutolof06/ayna-merkezi/releases/latest")!
    static let downloadPrefix = "https://github.com/knutolof06/ayna-merkezi/releases/download/"
    static let asset = "AynaAjan.zip"
    /// Yalnız bu kimlik ve bu sertifikayla imzalanmış uygulama kabul edilir.
    static let requirement =
        "identifier \"tr.ayna.ajan\" and certificate leaf = H\"c7251ef44643fc0dcf58efe33fd4d5e02a215fa0\""
    /// Sürüm imza anahtarının açık kısmı (PKCS#1, RSA-2048).
    static let releaseKey = Data(base64Encoded: "MIIBCgKCAQEAtl0vDk4BMuQsHY1T/SwwsojdabRdGzAmQh/hEvarWYtYbHbcpE/nBbqZfLYAW3rchGwtgPfoqWwukaw0CZMFL1LmAQTQSu1WjCBiU4tOfvgRVEy0qzDbvOEFUYu9DyHKum+GetVAeK611XQuGDPOmarnFpiqsEB6knSoa0Jnz+UsKTy6TVbNSiy7GLPOUOgz4VN+ax4Z2/defvuPG7aXdIgcUioE987Hru6OheByjbWFpHOIBWcOgspfaavq0zBC+nyolCsWjcC9xepqaXsSc6IKr4KhTsVbAtQytA5YicGyz16qiSUAzDsI4dnMRMp5Ld8nApkearU7XA7IQ3LEOwIDAQAB")!

    static var build: Int { Int(Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "") ?? 0 }

    private struct Release: Decodable {
        let tag_name: String
        let assets: [Asset]
    }

    private struct Asset: Decodable {
        let name: String
        let browser_download_url: String
    }

    /// Yeni sürüm hazırlanırsa (indirilip doğrulandıysa) ana kuyrukta sürüm ve açılmış uygulama yolu.
    static func check(completion: @escaping (Int, URL) -> Void, failed: @escaping (String) -> Void) {
        guard build > 0 else { return }
        DispatchQueue.global().async {
            do {
                var req = URLRequest(url: latest)
                req.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
                let release = try JSONDecoder().decode(Release.self, from: try fetch(req))
                guard let version = Int(release.tag_name.dropFirst()), version > build else { return }
                func download(_ name: String) throws -> Data {
                    guard let a = release.assets.first(where: { $0.name == name }),
                          a.browser_download_url.hasPrefix(downloadPrefix), let url = URL(string: a.browser_download_url)
                    else { throw UpdateError(L("Sürüm \(version) eksik yayınlanmış (\(name)).", "Version \(version) was published incomplete (\(name)).")) }
                    return try fetch(URLRequest(url: url))
                }
                let manifest = try download("manifest.txt")
                let sigText = String(decoding: try download("manifest.sig"), as: UTF8.self)
                guard let sig = unhex(sigText.trimmingCharacters(in: .whitespacesAndNewlines)), verify(manifest, sig) else {
                    throw UpdateError(L("Güncellemenin imzası doğrulanamadı.", "The update signature could not be verified."))
                }
                let text = String(decoding: manifest, as: UTF8.self)
                guard text.split(whereSeparator: \.isNewline).first.map(String.init) == "AYNA-SURUM \(version)",
                      let expected = sha256(in: text, for: asset) else {
                    throw UpdateError(L("Güncelleme bildirgesi sürümle uyuşmuyor.", "The update manifest does not match the version."))
                }
                let zip = try download(asset)
                guard hex(SHA256.hash(data: zip)) == expected else { throw UpdateError(L("İndirilen güncellemenin özeti tutmuyor.", "The downloaded update failed its checksum.")) }
                let dir = FileManager.default.temporaryDirectory.appendingPathComponent("AynaAjan-\(version)")
                try? FileManager.default.removeItem(at: dir)
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                let zipURL = dir.appendingPathComponent(asset)
                let app = dir.appendingPathComponent("Ayna Ajan.app")
                try zip.write(to: zipURL)
                guard run("/usr/bin/ditto", ["-x", "-k", zipURL.path, dir.path]), signatureValid(app),
                      bundleVersion(app) == version else {
                    throw UpdateError(L("Güncelleme doğrulanamadı (imza ya da sürüm).", "The update could not be verified (signature or version)."))
                }
                DispatchQueue.main.async { completion(version, app) }
            } catch let e as UpdateError {
                failed(e.message)
            } catch {
                // Ağ yok, GitHub'a ulaşılamadı: sessizce sonraki denemeye kalır.
            }
        }
    }

    /// Yeni uygulamayı eskisinin yerine koyar (hemen önce imzası yeniden doğrulanır) ve bu süreç
    /// kapandıktan sonra yeniden açar.
    static func install(_ app: URL) -> Bool {
        guard signatureValid(app) else { return false }
        let current = Bundle.main.bundleURL
        do {
            _ = try FileManager.default.replaceItemAt(current, withItemAt: app)
        } catch {
            return false
        }
        let path = current.path.replacingOccurrences(of: "'", with: "'\\''")
        let pid = ProcessInfo.processInfo.processIdentifier
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = ["-c", "while kill -0 \(pid) 2>/dev/null; do sleep 0.2; done; /usr/bin/open '\(path)'"]
        try? p.run()
        return true
    }

    private struct UpdateError: Error {
        let message: String
        init(_ m: String) { message = m }
    }

    private static func fetch(_ req: URLRequest) throws -> Data {
        var result: Result<Data, Error> = .failure(URLError(.unknown))
        let done = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: req) { data, response, error in
            if let data, (response as? HTTPURLResponse)?.statusCode == 200 {
                result = .success(data)
            } else {
                result = .failure(error ?? URLError(.badServerResponse))
            }
            done.signal()
        }.resume()
        done.wait()
        return try result.get()
    }

    private static func verify(_ manifest: Data, _ sig: Data) -> Bool {
        let attrs: [String: Any] = [
            kSecAttrKeyType as String: kSecAttrKeyTypeRSA,
            kSecAttrKeyClass as String: kSecAttrKeyClassPublic,
            kSecAttrKeySizeInBits as String: 2048,
        ]
        guard let key = SecKeyCreateWithData(releaseKey as CFData, attrs as CFDictionary, nil) else { return false }
        return SecKeyVerifySignature(key, .rsaSignatureMessagePKCS1v15SHA256, manifest as CFData, sig as CFData, nil)
    }

    private static func signatureValid(_ app: URL) -> Bool {
        run("/usr/bin/codesign", ["--verify", "--deep", "--strict", "-R=\(requirement)", app.path])
    }

    private static func bundleVersion(_ app: URL) -> Int? {
        let plist = app.appendingPathComponent("Contents/Info.plist")
        guard let dict = NSDictionary(contentsOf: plist), let v = dict["CFBundleVersion"] as? String else { return nil }
        return Int(v)
    }

    private static func sha256(in body: String, for name: String) -> String? {
        for line in body.split(whereSeparator: \.isNewline) {
            let parts = line.split(separator: " ", omittingEmptySubsequences: true)
            if parts.count >= 2, parts[1].trimmingCharacters(in: CharacterSet(charactersIn: "*")) == name,
               isHex(String(parts[0]), length: 64) {
                return parts[0].lowercased()
            }
        }
        return nil
    }

    @discardableResult
    private static func run(_ tool: String, _ args: [String]) -> Bool {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: tool)
        p.arguments = args
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        do { try p.run() } catch { return false }
        p.waitUntilExit()
        return p.terminationStatus == 0
    }
}

// MARK: - Uygulama

final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private var statusItem: NSStatusItem!
    private var discovery: Discovery?
    private var listener: NWListener?
    /// Bağlı bilgisayarlar. Hepsi aynı ekranı görür, fare ve klavyeyi paylaşır.
    private var active: [Session] = []
    private static let maxSessions = 4
    private var pending: [Session] = []
    private var connectionsByIP: [String: Int] = [:]
    private var asking = false
    /// Reddedilen adresler bir süre yeniden sorulmaz; ağdan gelen soru seli olmasın.
    private var deniedUntil: [String: Date] = [:]
    private var recentPrompts: [Date] = []
    private var handshakes: [(Date, String)] = []
    /// İndirilmiş, uygulanmayı bekleyen güncelleme (oturum yokken uygulanır).
    private var pendingUpdate: (Int, URL)?
    private var activity: NSObjectProtocol?
    private var updateNote: String?
    /// Bilgisayar adı bir kez okunur (her bulma isteğinde ağ adı çözümlemesi yapılmasın).
    private lazy var macName = cleanName(Host.current().localizedName ?? "Mac")

    func applicationDidFinishLaunching(_ notification: Notification) {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        updateIcon()
        let menu = NSMenu()
        menu.delegate = self
        statusItem.menu = menu
        Extras.restoreSpeaker()
        DispatchQueue.global(qos: .utility).async { FileClip.clean(olderThan: 0) }
        // Menü çubuğu uygulamaları boştayken macOS zamanlayıcılarını ve ağını yavaşlatır (App Nap): takılmaların
        // ve yanıtsız kalan bulma sorgularının bir nedeni. Mac'in uykuya geçmesini engellemez.
        activity = ProcessInfo.processInfo.beginActivity(options: [.userInitiatedAllowingIdleSystemSleep, .latencyCritical],
                                                         reason: "Windows bağlantısı")
        startNetwork()
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { [weak self] _ in
            // Uyanınca ağ birkaç saniyede gelir.
            DispatchQueue.main.asyncAfter(deadline: .now() + 3) { self?.startDiscovery() }
        }
        requestPermissions()
        // Güncelleme: açılıştan 1 dk sonra, sonra 6 saatte bir; indirilen sürüm oturum yokken kurulur.
        DispatchQueue.main.asyncAfter(deadline: .now() + 60) { [weak self] in self?.checkForUpdate() }
        Timer.scheduledTimer(withTimeInterval: 6 * 3600, repeats: true) { [weak self] _ in self?.checkForUpdate() }
        Timer.scheduledTimer(withTimeInterval: 60, repeats: true) { [weak self] _ in self?.installIfIdle() }
    }

    private func checkForUpdate() {
        guard pendingUpdate == nil else { return }
        Updater.check(completion: { [weak self] version, app in
            self?.pendingUpdate = (version, app)
            self?.updateNote = L("Sürüm \(version) hazır", "Version \(version) is ready")
            self?.installIfIdle()
        }, failed: { [weak self] message in
            DispatchQueue.main.async { self?.updateNote = message }
        })
    }

    private func installIfIdle() {
        guard let update = pendingUpdate, active.isEmpty, pending.isEmpty else { return }
        install(update)
    }

    private func install(_ update: (Int, URL)) {
        let (version, app) = update
        pendingUpdate = nil
        if Updater.install(app) {
            NSApp.terminate(nil)
        } else {
            updateNote = L("Sürüm \(version) kurulamadı (Uygulamalar klasörüne yazılamadı).", "Version \(version) could not be installed (cannot write to Applications).")
        }
    }

    /// Menüdeki "Yükle": bağlantı varsa da hemen kurulur; Windows yeni sürüme kendiliğinden yeniden bağlanır.
    @objc private func installNow() {
        guard let update = pendingUpdate else { return }
        pendingUpdate = nil
        closeAll()
        // Veda iletisi gitsin diye kısa bir bekleme.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [weak self] in self?.install(update) }
    }

    @objc private func checkNow() {
        guard pendingUpdate == nil else { return }
        updateNote = L("Güncelleme denetleniyor…", "Checking for updates…")
        checkForUpdate()
    }

    private func updateIcon() {
        let symbol = active.isEmpty ? "display" : "display.and.arrow.down"
        statusItem.button?.image = NSImage(systemSymbolName: symbol, accessibilityDescription: "Ayna")
            ?? NSImage(systemSymbolName: "display", accessibilityDescription: "Ayna")
    }

    private func formatted(_ code: String) -> String {
        var out = ""
        for (i, c) in code.enumerated() {
            if i > 0 && (code.count - i) % 3 == 0 { out.append(" ") }
            out.append(c)
        }
        return out
    }

    // MARK: İzinler

    private var screenAllowed: Bool { CGPreflightScreenCaptureAccess() }
    private var inputAllowed: Bool { AXIsProcessTrusted() }

    private func requestPermissions() {
        if !screenAllowed { CGRequestScreenCaptureAccess() }
        if !inputAllowed {
            let options = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
            _ = AXIsProcessTrustedWithOptions(options)
        }
    }

    // MARK: Ağ

    private func startNetwork() {
        startDiscovery()
        startListener()
    }

    /// Bulma yanıtlayıcısını (yeniden) kurar; bağlantı noktası o an açılamazsa 5 sn'de bir dener.
    private func startDiscovery() {
        discovery = nil
        discovery = Discovery(port: agentPort) { [weak self] message, _ in
            guard let self, Store.accepting else { return nil }
            let code = Store.code
            let parts = message.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: " ").map(String.init)
            guard parts.count == 5, parts[0] == "AYNA1", parts[1] == "FIND", parts[2] == code,
                  isHex(parts[3], length: 32), isHex(parts[4], length: 32) else { return nil }
            let name = self.macName
            let signed = "here|\(code)|\(parts[4])|\(agentPort)|\(name)"
            let proof = Store.trusted.first { $0.id == parts[3] }.flatMap { unhex($0.token) }
                .map { hmacHex(key: $0, message: signed) } ?? "-"
            return "AYNA1 HERE \(code) \(agentPort) \(proof) \(name)"
        }
        if discovery == nil {
            DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [weak self] in
                if let self, self.discovery == nil { self.startDiscovery() }
            }
        }
    }

    private func startListener() {
        do {
            // Nagle kapalı: küçük paketler (fare, yoklama yanıtı) bekletilmeden gider.
            let tcp = NWProtocolTCP.Options()
            tcp.noDelay = true
            let params = NWParameters(tls: nil, tcp: tcp)
            params.allowLocalEndpointReuse = true
            let l = try NWListener(using: params, on: NWEndpoint.Port(rawValue: agentPort)!)
            l.newConnectionHandler = { [weak self] conn in self?.accept(conn) }
            // Dinleyici düşerse (ağ değişimi, uyku) yeniden kurulur; yoksa Mac'e bir daha bağlanılamazdı.
            l.stateUpdateHandler = { [weak self, weak l] state in
                guard case .failed = state else { return }
                l?.cancel()
                guard let self, let l, self.listener === l else { return }
                DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak self] in self?.startListener() }
            }
            l.start(queue: .main)
            listener = l
        } catch {
            show(error: L("Bağlantı noktası \(agentPort) açılamadı: ", "Port \(agentPort) could not be opened: ") + error.localizedDescription)
        }
    }

    private func accept(_ conn: NWConnection) {
        guard let ip = ipv4String(conn.endpoint), isLocalPeer(ip), connectionsByIP[ip, default: 0] < 2,
              pending.count < 8 else { conn.cancel(); return }
        connectionsByIP[ip, default: 0] += 1
        let s = Session(conn: conn, ip: ip, app: self)
        pending.append(s)
        s.start()
    }

    /// Bağlı bir bilgisayarın yerine yalnız kendisi (kimliğini kanıtlayarak) geçebilir; başka bilgisayarlar sınıra dek eklenir.
    func mayStart(deviceID: String, authenticated: Bool) -> Bool {
        if active.contains(where: { $0.deviceID == deviceID }) { return authenticated }
        return hasRoom(for: deviceID)
    }

    func hasRoom(for deviceID: String) -> Bool {
        active.count < AppDelegate.maxSessions || active.contains { $0.deviceID == deviceID }
    }

    func screensFreed() {
        for s in active { s.retryLayout() }
    }

    private func closeAll() {
        for s in active { s.close() }
    }

    func sessionStarted(_ s: Session) {
        pending.removeAll { $0 === s }
        // Başarılı bağlantı deneme sınırına sayılmaz (Wi-Fi kopup duran bilgisayar "meşgul" yanıtı almasın).
        if let i = handshakes.lastIndex(where: { $0.1 == s.ip }) { handshakes.remove(at: i) }
        for old in active where old !== s && old.deviceID == s.deviceID { old.close() }
        active.append(s)
        updateIcon()
    }

    func sessionEnded(_ s: Session) {
        pending.removeAll { $0 === s }
        connectionsByIP[s.ip, default: 1] -= 1
        if connectionsByIP[s.ip] == 0 { connectionsByIP[s.ip] = nil }
        active.removeAll { $0 === s }
        updateIcon()
    }

    /// El sıkışma sınırı: adres başına dakikada 5, toplam dakikada 20. Doğrulama kodunu denenerek
    /// eşitlemeye (ve yük bindirmeye) karşı.
    func allowHandshake(ip: String) -> Bool {
        let now = Date()
        handshakes = handshakes.filter { now.timeIntervalSince($0.0) < 60 }
        guard handshakes.count < 20, handshakes.filter({ $0.1 == ip }).count < 5 else { return false }
        handshakes.append((now, ip))
        return true
    }

    /// Onay sorusu sınırı: adres başına reddedildikten sonra 10 dk; genel olarak 10 sn'de bir ve
    /// 10 dk'da en fazla 6 soru.
    private func mayAsk(ip: String) -> Bool {
        let now = Date()
        deniedUntil = deniedUntil.filter { $0.value > now }
        recentPrompts = recentPrompts.filter { now.timeIntervalSince($0) < 600 }
        if deniedUntil[ip] != nil || asking { return false }
        if let last = recentPrompts.last, now.timeIntervalSince(last) < 10 { return false }
        return recentPrompts.count < 6
    }

    /// Yeni (ya da kimliğini kanıtlayamayan, ya da adresi değişen) bilgisayar için onay sorusu.
    func ask(session: Session, name: String, ip: String, id: String, sas: String, known: TrustedDevice?,
             authenticated: Bool, completion: @escaping (Bool) -> Void) {
        guard mayAsk(ip: ip) else { completion(false); return }
        asking = true
        recentPrompts.append(Date())
        // Soru, GCD ana kuyruğunun dışında (çalışma döngüsünde) açılır: kipli pencere açıkken ağ
        // olayları (ana kuyruk) işlenmeye devam eder; "WAIT" de önce gönderilmiş olur.
        RunLoop.main.perform(inModes: [.common]) { [self] in
            defer { asking = false }
            NSApp.activate(ignoringOtherApps: true)
            let alert = NSAlert()
            switch (known, authenticated) {
            case (.some(let k), true):
                alert.messageText = L("“\(k.name)” yeni bir adresten bağlanıyor", "“\(k.name)” is connecting from a new address")
                alert.informativeText = L("Güvenilen bu bilgisayar artık \(ip) adresinde (önceden \(k.ip)).", "This trusted computer is now at \(ip) (previously \(k.ip)).")
            case (.some(let k), false):
                alert.alertStyle = .critical
                alert.messageText = L("“\(name)” kimliğini kanıtlayamadı", "“\(name)” could not prove its identity")
                alert.informativeText = L("""
                    Bu cihaz kendini güvendiğiniz “\(k.name)” gibi gösteriyor ama onun anahtarına sahip değil. \
                    Kendi bilgisayarınızın eşleşmesini sıfırlamadıysanız reddedin.
                    """, """
                    This device claims to be your trusted “\(k.name)” but does not have its key. \
                    Deny unless you reset the pairing on your own computer.
                    """)
            default:
                alert.messageText = L("“\(name)” bu Mac'e bağlanmak istiyor", "“\(name)” wants to connect to this Mac")
                alert.informativeText = L("""
                    İzin verirseniz bu bilgisayar Mac'in ekranını görüp fare ve klavyeyle kontrol edebilir \
                    ve güvenilenler listesine eklenir.
                    """, """
                    If you allow it, this computer can see the Mac's screen, control it with mouse and keyboard, \
                    and is added to the trusted list.
                    """)
            }
            alert.informativeText += L("""


                Windows'taki Mac penceresinde görünen kod bununla aynı olmalı:
                \(sas)

                Adres: \(ip)   Cihaz: …\(id.suffix(6).uppercased())
                """, """


                The code shown in the Mac window on Windows must match:
                \(sas)

                Address: \(ip)   Device: …\(id.suffix(6).uppercased())
                """)
            // Varsayılan (Enter) düğme "Reddet": o an yazı yazan kullanıcı yanlışlıkla izin vermesin.
            alert.addButton(withTitle: L("Reddet", "Deny"))
            alert.addButton(withTitle: L("İzin ver", "Allow"))
            guard case .ready = session.conn.state else { completion(false); return }
            let allowed = alert.runModal() == .alertSecondButtonReturn
            // Yanıt geç verildiyse Windows çoktan vazgeçmiştir.
            guard case .ready = session.conn.state else { completion(false); return }
            if !allowed { deniedUntil[ip] = Date().addingTimeInterval(600) }
            completion(allowed)
        }
    }

    // MARK: Menü

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        let codeItem = item(L("Kod: ", "Code: ") + formatted(Store.code), #selector(copyCode))
        codeItem.toolTip = L("Kopyalamak için tıklayın", "Click to copy")
        menu.addItem(codeItem)
        for s in active {
            menu.addItem(item(L("Bağlı: ", "Connected: ") + "\(s.name) (\(s.ip))", nil))
            let cut = item(L("Bağlantıyı kes", "Disconnect"), #selector(disconnect(_:)))
            cut.representedObject = s.deviceID
            cut.indentationLevel = 1
            menu.addItem(cut)
        }
        let accepting = item(L("Bağlantılara izin ver", "Allow connections"), #selector(toggleAccepting))
        accepting.state = Store.accepting ? .on : .off
        menu.addItem(accepting)
        menu.addItem(.separator())

        let trustedItem = item(L("Güvenilen bilgisayarlar", "Trusted computers"), nil)
        let sub = NSMenu()
        if Store.trusted.isEmpty { sub.addItem(item(L("Henüz yok", "None yet"), nil)) }
        for device in Store.trusted {
            let entry = NSMenuItem(title: "\(device.name) (\(device.ip))", action: nil, keyEquivalent: "")
            let actions = NSMenu()
            let remove = item(L("Güveni kaldır", "Remove trust"), #selector(removeTrusted(_:)))
            remove.representedObject = device.id
            actions.addItem(remove)
            entry.submenu = actions
            sub.addItem(entry)
        }
        trustedItem.submenu = sub
        menu.addItem(trustedItem)
        menu.addItem(.separator())
        menu.addItem(item(screenAllowed ? L("Ekran Kaydı izni: verildi", "Screen Recording: allowed") : L("Ekran Kaydı izni ver…", "Allow Screen Recording…"), #selector(openScreenPrivacy)))
        menu.addItem(item(inputAllowed ? L("Erişilebilirlik izni: verildi", "Accessibility: allowed") : L("Erişilebilirlik izni ver…", "Allow Accessibility…"), #selector(openInputPrivacy)))
        let version = Updater.build > 0 ? L("Sürüm ", "Version ") + "\(Updater.build)" : L("Geliştirme sürümü", "Development build")
        menu.addItem(item(updateNote.map { "\(version) · \($0)" } ?? version, nil))
        if let update = pendingUpdate {
            menu.addItem(item(L("Sürüm \(update.0) yükle", "Install Version \(update.0)"), #selector(installNow)))
        } else {
            menu.addItem(item(L("Güncellemeleri denetle", "Check for Updates"), #selector(checkNow)))
        }
        let login = item(L("Oturum açınca başlat", "Open at Login"), #selector(toggleLogin))
        login.state = SMAppService.mainApp.status == .enabled ? .on : .off
        menu.addItem(login)
        menu.addItem(.separator())
        menu.addItem(item(L("Çıkış", "Quit"), #selector(quit)))
    }

    private func item(_ title: String, _ action: Selector?) -> NSMenuItem {
        let i = NSMenuItem(title: title, action: action, keyEquivalent: "")
        i.target = self
        i.isEnabled = action != nil
        return i
    }

    @objc private func copyCode() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(Store.code, forType: .string)
    }

    @objc private func disconnect(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String else { return }
        for s in active where s.deviceID == id { s.close() }
    }

    @objc private func toggleAccepting() {
        Store.accepting.toggle()
        if !Store.accepting { closeAll() }
    }

    @objc private func removeTrusted(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String else { return }
        Store.trusted = Store.trusted.filter { $0.id != id }
    }

    @objc private func openScreenPrivacy() {
        if !screenAllowed { CGRequestScreenCaptureAccess() }
        open("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
    }

    @objc private func openInputPrivacy() {
        requestPermissions()
        open("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
    }

    private func open(_ url: String) {
        if let u = URL(string: url) { NSWorkspace.shared.open(u) }
    }

    @objc private func toggleLogin() {
        do {
            if SMAppService.mainApp.status == .enabled {
                try SMAppService.mainApp.unregister()
            } else {
                try SMAppService.mainApp.register()
            }
        } catch {
            show(error: L("Oturum açılış ayarı değiştirilemedi.", "The login item setting could not be changed."), detail: error.localizedDescription)
        }
    }

    @objc private func quit() {
        closeAll()
        NSApp.terminate(nil)
    }

    func applicationWillTerminate(_ notification: Notification) {
        PhoneMirror.shutdown()
        Extras.restoreSpeaker()
    }

    /// Uyarı, GCD ana kuyruğunun dışında açılır (açıkken oturumun ağ olayları durmasın).
    func show(error: String, detail: String = "") {
        RunLoop.main.perform(inModes: [.common]) {
            NSApp.activate(ignoringOtherApps: true)
            let alert = NSAlert()
            alert.alertStyle = .warning
            alert.messageText = error
            alert.informativeText = detail
            alert.runModal()
        }
    }
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
