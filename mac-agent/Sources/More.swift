// Ayna — dosya panosu (Ctrl+C / Ctrl+V ile dosya), dosya arama ve bir uygulamanın Windows'ta ayrı penceresi.
//
// Windows → Mac: 0x41 OFFER [panoda dosya var], 0x42 PASTE [toplu iş u32], 0x43 PASTE_END [toplu iş u32][tamam],
// 0x44 LIST_COPIED, 0x45 FIND [sıra u32][metin], 0x46 FOUND_DO [sıra u32][no u16][0 aç | 1 indir | 2 göster],
// 0x47 APPWIN [0] | [1][yol], 0x48 SIZE [gen u16][yük u16], 0x49 PAUSE [açık], 0x4A KEY.
// Mac → Windows: 0x3F WANT_FILES, 0x40 LIST [1 pano | 2 indirme][0x30 gövdesi], 0x41 COPIED [sayı u16][bayt u64],
// 0x42 FOUND [sıra u32][n u16]([klasör][boy u64][uz. u16][yol])×n, 0x43 APPWIN_VIDEO [anahtar][H.264],
// 0x44 APPWIN_STATE [gen u16][yük u16][piksel/nokta] ya da kapandı [0][0][neden].

import AppKit
import CoreServices
import ScreenCaptureKit

// MARK: - Dosya panosu

/// Kopyalanan dosyalar hemen taşınmaz. Windows'ta kopyalananlar yalnız bildirilir; Mac'te yapıştırılınca
/// (ya da küçükse önceden) hazırlık klasörüne gelir ve Mac panosuna konur. Ana kuyrukta kullanılır.
final class FileClip {
    private let send: (Data) -> Void
    private let paste: () -> Void
    /// Mac panosuna bizim yazdığımız değişiklik Windows'a geri bildirilmesin.
    private let wrote: (Int) -> Void

    /// Windows'taki her kopyalamada artar: önceki kopyanın gecikmiş dosyaları panoya konmaz.
    private var serial = 0
    private var offered = false
    /// Dosyalar Mac panosunda; yapıştırma olağan yoldan sürer.
    private var ready = false
    /// Teklif (ya da hazır dosyalar) sırasındaki pano sayacı: değiştiyse Mac'te daha yeni bir şey kopyalandı.
    private var offerCount = -1
    private var wanted: Date?
    private var progress = Date.distantPast
    private var batchSerial: [UInt32: Int] = [:]

    /// Mac'te kopyalanan dosyalar bildirilsin mi (Windows'taki ayar).
    var share = false {
        didSet { if !share { copied = [] } }
    }
    private(set) var copied: [URL] = []
    private var copySerial = 0
    private let countQueue = DispatchQueue(label: "ayna.files.count", qos: .utility)

    init(send: @escaping (Data) -> Void, paste: @escaping () -> Void, wrote: @escaping (Int) -> Void) {
        self.send = send
        self.paste = paste
        self.wrote = wrote
    }

    static var root: URL { FileManager.default.temporaryDirectory.appendingPathComponent("AynaPano", isDirectory: true) }

    /// Eski hazırlık klasörleri; Finder yeni olanlardan hâlâ kopyalıyor olabilir.
    static func clean(olderThan age: TimeInterval) {
        let fm = FileManager.default
        let dirs = (try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: [.creationDateKey])) ?? []
        for dir in dirs {
            let made = (try? dir.resourceValues(forKeys: [.creationDateKey]))?.creationDate ?? .distantPast
            if Date().timeIntervalSince(made) >= age { try? fm.removeItem(at: dir) }
        }
    }

    // --- Windows → Mac

    func offer(_ available: Bool) {
        serial += 1
        offered = available
        ready = false
        wanted = nil
        offerCount = NSPasteboard.general.changeCount
    }

    /// Cmd+V basıldı. Windows'taki dosyalar henüz gelmediyse istenir ve tuş yutulur (true).
    func pasteKey() -> Bool {
        guard offered, !ready, NSPasteboard.general.changeCount == offerCount else { return false }
        if let wanted, Date().timeIntervalSince(max(wanted, progress)) < 10 { return true }
        wanted = Date()
        send(Data([0x3F]))
        return true
    }

    func received() {
        if wanted != nil { progress = Date() }
    }

    func begin(_ batch: UInt32) {
        batchSerial[batch] = serial
    }

    /// Toplu iş bitti; `dir` hazırlık klasörü (eksikse nil).
    func end(_ batch: UInt32, _ dir: URL?, ok: Bool) {
        let fm = FileManager.default
        func drop() { if let dir { try? fm.removeItem(at: dir) } }
        guard let made = batchSerial.removeValue(forKey: batch), made == serial, offered else {
            drop()
            return
        }
        let askedAt = wanted
        wanted = nil
        let pb = NSPasteboard.general
        let items = dir.flatMap { try? fm.contentsOfDirectory(at: $0, includingPropertiesForKeys: nil) } ?? []
        // Bu arada Mac'te başka bir şey kopyalandıysa üstüne yazılmaz.
        guard ok, !items.isEmpty, pb.changeCount == offerCount else {
            offered = false
            drop()
            return
        }
        pb.clearContents()
        pb.writeObjects(items.map { $0 as NSURL })
        offerCount = pb.changeCount
        wrote(offerCount)
        ready = true
        guard let since = askedAt else { return }
        if Date().timeIntervalSince(since) < 5 {
            paste()
        } else {
            // Uzun sürdü: kullanıcı başka yere geçmiş olabilir, kendiliğinden yapıştırılmaz.
            send(Data([0x3D]) + Data(L("Dosyalar Mac'te hazır: yapıştırmak için yeniden Ctrl+V.", "The files are ready on the Mac: press Ctrl+V again to paste.").utf8))
        }
    }

    // --- Mac → Windows

    /// Mac'te kopyalanan dosyalar (boş: panoda artık dosya yok).
    func setCopied(_ urls: [URL]) {
        guard share, !(urls.isEmpty && copied.isEmpty) else { return }
        copied = urls
        announce()
    }

    func announce() {
        copySerial += 1
        let (urls, mine) = (copied, copySerial)
        countQueue.async { [weak self] in
            let items = Files.expand(urls)
            let bytes = items.reduce(UInt64(0)) { $0 &+ $1.size }
            DispatchQueue.main.async {
                guard let self, self.copySerial == mine else { return }
                self.send(Data([0x41] + be16(UInt16(clamping: items.count)) + be64(bytes)))
            }
        }
    }
}

// MARK: - Dosya arama

enum FileFinder {
    struct Hit {
        let url: URL
        let folder: Bool
        let size: UInt64
    }

    /// Ana klasörde ada göre (Spotlight). Sistem, gizli ve paket içi dosyalar elenir.
    static func find(_ text: String) -> [Hit] {
        let words = text.prefix(100).split(separator: " ").prefix(6)
            .map { String($0.filter { c in !"*\"\\'".contains(c) && c != "\0" }) }.filter { !$0.isEmpty }
        guard !words.isEmpty else { return [] }
        let expression = words.map { "(kMDItemFSName == \"*\($0)*\"cd)" }.joined(separator: " && ")
        guard let query = MDQueryCreate(kCFAllocatorDefault, expression as CFString, nil, nil) else { return [] }
        MDQuerySetSearchScope(query, [NSHomeDirectory()] as CFArray, 0)
        MDQuerySetMaxCount(query, 1000)
        // 1: eşzamanlı (kMDQuerySynchronous).
        guard MDQueryExecute(query, 1) else { return [] }
        let home = NSHomeDirectory() + "/"
        var ranked: [(path: String, rank: Int, used: Date)] = []
        for i in 0..<MDQueryGetResultCount(query) {
            guard let raw = MDQueryGetResultAtIndex(query, i) else { continue }
            let item = Unmanaged<MDItem>.fromOpaque(raw).takeUnretainedValue()
            guard let path = MDItemCopyAttribute(item, kMDItemPath) as? String, path.hasPrefix(home) else { continue }
            let parts = path.dropFirst(home.count).split(separator: "/")
            guard let name = parts.last, parts.first != "Library", !name.hasSuffix(".app"),
                  !parts.contains(where: { $0.hasPrefix(".") || $0 == "node_modules" }),
                  !parts.dropLast().contains(where: { $0.hasSuffix(".app") || $0.hasSuffix(".photoslibrary") }) else { continue }
            let starts = name.range(of: words[0], options: [.anchored, .caseInsensitive, .diacriticInsensitive]) != nil
            let used = MDItemCopyAttribute(item, kMDItemLastUsedDate) as? Date ?? .distantPast
            ranked.append((path, starts ? 0 : 1, used))
        }
        ranked.sort { ($0.rank, $1.used, $0.path.count) < ($1.rank, $0.used, $1.path.count) }
        var hits: [Hit] = []
        for r in ranked where hits.count < 20 {
            let url = URL(fileURLWithPath: r.path)
            guard let v = try? url.resourceValues(forKeys: [.isDirectoryKey, .fileSizeKey]) else { continue }
            hits.append(Hit(url: url, folder: v.isDirectory == true, size: UInt64(v.fileSize ?? 0)))
        }
        return hits
    }

    static func message(_ serial: UInt32, _ hits: [Hit]) -> Data {
        var out = Data([0x42] + be32(serial) + be16(UInt16(hits.count)))
        for h in hits {
            let path = Data(h.url.path.utf8)
            var head: [UInt8] = [h.folder ? 1 : 0]
            head += be64(h.size)
            head += be16(UInt16(clamping: path.count))
            out.append(contentsOf: head)
            out.append(path.prefix(65535))
        }
        return out
    }
}

// MARK: - Uygulamanın ayrı penceresi

/// Windows'un istediği uygulama yolu yalnız listede sunulan klasörlerdense kabul edilir.
func allowedApp(_ text: String) -> URL? {
    let url = URL(fileURLWithPath: text).standardizedFileURL
    guard url.path.hasSuffix(".app"), url.path == finderPath || appFolders.contains(where: { url.path.hasPrefix($0 + "/") }),
          FileManager.default.fileExists(atPath: url.path) else { return nil }
    return url
}

/// Bir uygulamanın ana ekrandaki penceresini izler; yalnız o uygulama yakalanır (üstüne gelen başka
/// pencereler görünmez). Yeni ekran açılmaz. Ana kuyrukta kullanılır.
final class AppMirror {
    private let url: URL
    private let name: String
    private var app: NSRunningApplication?
    private var timer: Timer?
    private let started = Date()
    private var windowID: CGWindowID?
    private var missingSince: Date?
    private var reported = CGRect.null
    private var candidate = CGRect.null
    private var lookingUp = false
    /// `refresh()` ile artar: öncesinde başlamış ekran sorgusunun sonucu kullanılmaz.
    private var round = 0
    /// Öne alma başarısız olduysa hemen yeniden denenmez (girdi ana kuyrukta beklemesin).
    private var focusRetry = Date.distantPast
    private var finished = false
    private var placed = false
    /// Windows penceresinin istediği boyut (nokta); pencere bulununca uygulanır.
    private var wantedSize: CGSize?
    /// Pencerenin görünen yeri (genel koordinat); fare buna eşlenir.
    private(set) var frame: CGRect?
    /// Fare basılıyken yer dondurulur: başlığından sürüklenen pencere fareyle birlikte kaçmasın.
    private let dragging: () -> Bool
    /// Oturumun görüntü ayarları (başlamadan önce atanır).
    var tuning = StreamTuning()
    private let onReady: (SCDisplay, SCRunningApplication, CGRect, CGFloat) -> Void
    private let onEnd: (String) -> Void

    init(url: URL, dragging: @escaping () -> Bool, onReady: @escaping (SCDisplay, SCRunningApplication, CGRect, CGFloat) -> Void,
         onEnd: @escaping (String) -> Void) {
        self.url = url
        self.name = FileManager.default.displayName(atPath: url.path).replacingOccurrences(of: ".app", with: "")
        self.dragging = dragging
        self.onReady = onReady
        self.onEnd = onEnd
    }

    func start() {
        guard AXIsProcessTrusted() else {
            fail(L("Erişilebilirlik izni gerekli (Sistem Ayarları > Gizlilik ve Güvenlik > Erişilebilirlik > Ayna).", "Accessibility permission is required (System Settings > Privacy & Security > Accessibility > Ayna)."))
            return
        }
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        NSWorkspace.shared.openApplication(at: url, configuration: config) { [weak self] running, error in
            DispatchQueue.main.async {
                guard let self else { return }
                if let running {
                    self.app = running
                } else {
                    self.fail(L("\(self.name) açılamadı. ", "\(self.name) could not be opened. ") + (error?.localizedDescription ?? ""))
                }
            }
        }
        let t = Timer(timeInterval: 0.2, repeats: true) { [weak self] _ in self?.tick() }
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }

    /// İzlemeyi bırakır; uygulama Mac'te açık kalır.
    func stop() {
        finished = true
        frame = nil
        timer?.invalidate()
        timer = nil
    }

    /// Ekran düzeni değişti ya da yakalama durdu: pencere bir sonraki ölçümde yeniden bildirilir.
    func refresh() {
        round += 1
        reported = .null
        candidate = .null
    }

    func resize(_ size: CGSize) {
        wantedSize = size
    }

    /// Uygulamayı ve penceresini öne alır; en çok 0,15 sn bekler (tıklama arkadaki pencereye gitmesin).
    func focus() {
        guard let app, !finished, Date() >= focusRetry else { return }
        if NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier { return }
        let element = axApp(app.processIdentifier)
        var front: CFTypeRef?
        func isFront() -> Bool {
            AXUIElementCopyAttributeValue(element, kAXFrontmostAttribute as CFString, &front) == .success && (front as? Bool) == true
        }
        if isFront() { return }
        if let window = axWindow(app.processIdentifier) { AXUIElementPerformAction(window, kAXRaiseAction as CFString) }
        AXUIElementSetAttributeValue(element, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        let limit = Date().addingTimeInterval(0.15)
        while Date() < limit {
            if isFront() { return }
            usleep(10_000)
        }
        focusRetry = Date().addingTimeInterval(1)
    }

    private func fail(_ message: String) {
        guard !finished else { return }
        stop()
        onEnd(message)
    }

    private func tick() {
        guard !finished, !dragging() else { return }
        let elapsed = Date().timeIntervalSince(started)
        guard let app else {
            if elapsed > 25 { fail(L("\(name) açılmadı.", "\(name) did not open.")) }
            return
        }
        if app.isTerminated {
            fail(L("\(name) kapandı.", "\(name) quit."))
            return
        }
        let pid = app.processIdentifier
        guard let (id, rect) = PhoneMirror.mainWindow(pid: pid, prefer: windowID) else {
            frame = nil
            let since = missingSince ?? Date()
            if missingSince == nil {
                missingSince = since
                // Küçültülmüş ya da gizlenmiş pencere geri gelir.
                if app.isHidden { app.unhide() }
                restoreWindow(pid)
            }
            if windowID == nil ? elapsed > 25 : Date().timeIntervalSince(since) > 3 {
                fail(L("\(name) uygulamasının açık penceresi yok.", "\(name) has no open window."))
            }
            return
        }
        missingSince = nil
        let display = CGMainDisplayID()
        let bounds = CGDisplayBounds(display)
        if id != windowID {
            windowID = id
            placed = false
        }
        if let size = wantedSize {
            wantedSize = nil
            placed = true
            place(pid, rect, size, in: bounds)
            return
        }
        if !placed || !bounds.contains(CGPoint(x: rect.midX, y: rect.midY)) {
            // Pencere başta ana ekrana sığdırılır; sonra kullanıcı taşıyabilir.
            let first = !placed
            placed = true
            if !bounds.contains(rect) {
                place(pid, rect, rect.size, in: bounds)
                if first { return }
            }
        }
        let visible = rect.intersection(bounds)
        guard !visible.isNull, visible.width > 60, visible.height > 40 else {
            frame = nil
            return
        }
        frame = visible
        let local = visible.offsetBy(dx: -bounds.minX, dy: -bounds.minY)
        guard local != reported else {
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
        var factor: CGFloat = 1
        if let mode = CGDisplayCopyDisplayMode(display), mode.width > 0 {
            factor = max(1, (CGFloat(mode.pixelWidth) / CGFloat(mode.width)).rounded(.down))
        }
        let scale = max(local.width, local.height) * factor > CGFloat(tuning.windowSide) ? 1 : factor
        let asked = round
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { content, _ in
            let screen = content?.displays.first { $0.displayID == display }
            let running = content?.applications.first { $0.processID == pid }
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.lookingUp = false
                // Bulunamadıysa bir sonraki ölçümde yeniden denenir.
                guard !self.finished, self.round == asked, let screen, let running else { return }
                self.reported = local
                self.candidate = .null
                self.onReady(screen, running, local, scale)
            }
        }
    }

    // --- Erişilebilirlik

    private func axApp(_ pid: pid_t) -> AXUIElement {
        let element = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(element, 0.3)
        return element
    }

    private func axWindows(_ pid: pid_t) -> [AXUIElement] {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(axApp(pid), kAXWindowsAttribute as CFString, &value) == .success else { return [] }
        let windows = value as? [AXUIElement] ?? []
        windows.forEach { AXUIElementSetMessagingTimeout($0, 0.3) }
        return windows
    }

    private func axFrame(_ window: AXUIElement) -> CGRect? {
        var p: CFTypeRef?
        var s: CFTypeRef?
        guard AXUIElementCopyAttributeValue(window, kAXPositionAttribute as CFString, &p) == .success,
              AXUIElementCopyAttributeValue(window, kAXSizeAttribute as CFString, &s) == .success,
              let position = p, let extent = s,
              CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(extent) == AXValueGetTypeID() else { return nil }
        var origin = CGPoint.zero
        var size = CGSize.zero
        guard AXValueGetValue(position as! AXValue, .cgPoint, &origin), AXValueGetValue(extent as! AXValue, .cgSize, &size) else { return nil }
        return CGRect(origin: origin, size: size)
    }

    /// İzlenen pencerenin Erişilebilirlik öğesi (yeri en yakın olan).
    private func axWindow(_ pid: pid_t, near rect: CGRect? = nil) -> AXUIElement? {
        guard let target = rect ?? PhoneMirror.mainWindow(pid: pid, prefer: windowID)?.1 else { return nil }
        func distance(_ r: CGRect) -> CGFloat {
            abs(r.minX - target.minX) + abs(r.minY - target.minY) + abs(r.width - target.width) + abs(r.height - target.height)
        }
        return axWindows(pid).compactMap { w in axFrame(w).map { (w, distance($0)) } }.min { $0.1 < $1.1 }?.0
    }

    private func restoreWindow(_ pid: pid_t) {
        for w in axWindows(pid) {
            var value: CFTypeRef?
            if AXUIElementCopyAttributeValue(w, kAXMinimizedAttribute as CFString, &value) == .success, (value as? Bool) == true {
                AXUIElementSetAttributeValue(w, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
                return
            }
        }
    }

    /// Pencereyi istenen boyuta getirir ve ana ekranın içine (menü çubuğunun altına) alır.
    private func place(_ pid: pid_t, _ rect: CGRect, _ wanted: CGSize, in bounds: CGRect) {
        guard let window = axWindow(pid, near: rect) else { return }
        let top = bounds.minY + 25
        var size = CGSize(width: min(max(wanted.width, 200), bounds.width), height: min(max(wanted.height, 150), bounds.maxY - top))
        var origin = CGPoint(x: max(bounds.minX, min(rect.minX, bounds.maxX - size.width)),
                             y: max(top, min(rect.minY, bounds.maxY - size.height)))
        if origin != rect.origin, let value = AXValueCreate(.cgPoint, &origin) {
            AXUIElementSetAttributeValue(window, kAXPositionAttribute as CFString, value)
        }
        if size != rect.size, let value = AXValueCreate(.cgSize, &size) {
            AXUIElementSetAttributeValue(window, kAXSizeAttribute as CFString, value)
        }
    }
}
