// Ayna — ek özellikler: Mac sesi, PC mikrofonu, bildirimler, güç komutları, uyanık tutma, durum,
// uygulama listesi, ekran görüntüsü. Hepsi Windows'taki Ayna › Özellikler'den açılıp kapatılır.
//
// Windows → Mac: 0x2C POWER [1 uyut | 2 yeniden başlat | 3 kilitle | 4 kapat], 0x2D FEATURES [bitler: 1 ses,
// 2 Mac hoparlörünü sustur, 4 bildirim, 8 uyanık tut, 16 mikrofon, 32 kullanılıyor], 0x2E MIC [s16le 48 kHz mono],
// 0x2F APP [0 liste | 1 + yol: aç | 2 + adres: bağlantı aç], 0x40 SHOT.
// Mac → Windows: 0x37 AUDIO [s16le 48 kHz stereo], 0x38 NOTIFY [başlık uz. u16][başlık][metin],
// 0x39 STATUS [işlemci %][bellek %][boş GB u16][toplam GB u16][açık saat u16][ısı 0-3][otomatik oturum],
// 0x3A APPS [n u16]([yol uz. u16][yol][ad uz. u16][ad][64×64 BGRA])×n, 0x3B HWADDR [adresler],
// 0x3C SHOT [PNG; boşsa alınamadı], 0x3D NOTE [metin], 0x3E MIC_OFF (BlackHole yok, mikrofon gönderme).

import AppKit
import AudioToolbox
import CoreAudio
import CoreImage
import CoreMedia
import IOKit.pwr_mgt
import ScreenCaptureKit

/// Bir oturumun ek özellikleri. Ana kuyrukta kullanılır; oturum kapanınca `stop()` her şeyi geri alır.
final class Extras {
    private let send: (Data) -> Void
    private let log: (String) -> Void
    private var bits: UInt8 = 0
    private var audio: AudioTap?
    private var mic: MicPlayer?
    private var micFailed = false
    private var notices: NoticeWatcher?
    private var awake: [IOPMAssertionID] = []
    private var statusTimer: Timer?
    private var cpu = CPUMeter()
    private var muted = false
    private var stopped = false

    init(send: @escaping (Data) -> Void, log: @escaping (String) -> Void) {
        self.send = send
        self.log = log
        let addresses = hardwareAddresses()
        if !addresses.isEmpty { send(Data([0x3B]) + Data(addresses.joined(separator: ",").utf8)) }
        let t = Timer(timeInterval: 2, repeats: true) { [weak self] _ in self?.sendStatus() }
        RunLoop.main.add(t, forMode: .common)
        statusTimer = t
        _ = cpu.percent()
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        statusTimer?.invalidate()
        statusTimer = nil
        apply(0)
    }

    /// Ekran düzeni değişti: ses yakalama ekrana bağlı olduğundan yeniden kurulur.
    func displaysChanged() {
        audio?.restart()
    }

    func handle(_ type: UInt8, _ m: Data) -> Bool {
        let b = [UInt8](m)
        switch type {
        case 0x2C where b.count >= 2: power(b[1])
        case 0x2D where b.count >= 2: apply(b[1])
        case 0x2E where b.count > 2: mic?.play(Data(b[1...]))
        case 0x2F where b.count >= 2: appCommand(b[1], String(decoding: b[2...], as: UTF8.self))
        default: return false
        }
        return true
    }

    private func apply(_ value: UInt8) {
        func on(_ bit: UInt8) -> Bool { value & bit != 0 }
        if on(32), bits & 32 == 0 {
            // Uyku sonrası yarı uyanık ("dark wake") Mac tam uyansın, ekran yakalanabilsin. Yalnız kullanılırken:
            // arka plandaki yeniden bağlanma Mac'i uyandırmaz.
            var id: IOPMAssertionID = 0
            IOPMAssertionDeclareUserActivity("Ayna" as CFString, kIOPMUserActiveRemote, &id)
        }
        bits = value
        if on(1) {
            if audio == nil {
                let tap = AudioTap(onPCM: { [send] pcm in send(Data([0x37]) + pcm) }, log: log)
                audio = tap
                tap.start()
            }
        } else {
            audio?.stop()
            audio = nil
        }
        setMuted(on(1) && on(2))
        if on(4) {
            if notices == nil {
                notices = NoticeWatcher { [send] title, body in
                    let t = Data(title.utf8.prefix(400))
                    send(Data([0x38]) + Data(be16(UInt16(t.count))) + t + Data(body.utf8.prefix(1500)))
                }
            }
        } else {
            notices?.stop()
            notices = nil
        }
        setAwake(on(8))
        if on(16) {
            if mic == nil && !micFailed {
                mic = MicPlayer()
                if mic == nil {
                    micFailed = true
                    send(Data([0x3E]))
                    note(L("Mikrofon için Mac'e ücretsiz BlackHole 2ch ses sürücüsünü kurun (existential.audio/blackhole).",
                           "To use the microphone, install the free BlackHole 2ch audio driver on the Mac (existential.audio/blackhole)."))
                }
            }
        } else {
            mic?.stop()
            mic = nil
            micFailed = false
        }
    }

    private func note(_ text: String) {
        send(Data([0x3D]) + Data(text.utf8))
    }

    // MARK: Uyanık tutma

    private func setAwake(_ on: Bool) {
        if on, awake.isEmpty {
            // Ekran uykusu da engellenir: uyuyan ekran yakalanmaz.
            for kind in ["PreventUserIdleSystemSleep", "PreventUserIdleDisplaySleep"] {
                var id: IOPMAssertionID = 0
                if IOPMAssertionCreateWithName(kind as CFString, IOPMAssertionLevel(kIOPMAssertionLevelOn),
                                               "Ayna bağlı" as CFString, &id) == kIOReturnSuccess {
                    awake.append(id)
                }
            }
        } else if !on {
            awake.forEach { IOPMAssertionRelease($0) }
            awake = []
        }
    }

    // MARK: Hoparlör

    private static let muteKey = "SusturulanAygit"

    /// Hoparlörü bu özellik susturduysa geri açar (ajan çöktüyse bir sonraki açılışta). Varsayılan aygıt bu
    /// arada değişmiş olabilir: susturulan aygıtın kendisi açılır.
    static func restoreSpeaker() {
        guard let uid = UserDefaults.standard.string(forKey: muteKey) else { return }
        UserDefaults.standard.removeObject(forKey: muteKey)
        if let id = audioDevices().first(where: { deviceUID($0) == uid }) { setDeviceMute(id, false) }
    }

    /// Hoparlörü susturmuş oturum sayısı: sonuncusu bırakınca açılır.
    private static var muters = 0

    private func setMuted(_ on: Bool) {
        guard on != muted else { return }
        if on, Self.muters > 0 {
            // Başka bir bilgisayar zaten susturdu.
            Self.muters += 1
            muted = true
        } else if on {
            // Zaten kısılıysa dokunulmaz (bitince de açılmaz).
            guard let id = outputDevice(), let uid = deviceUID(id), let now = deviceMute(id) else {
                log("Mac'in ses çıkışı susturulamıyor")
                return
            }
            guard !now else { return }
            UserDefaults.standard.set(uid, forKey: Self.muteKey)
            setDeviceMute(id, true)
            Self.muters = 1
            muted = true
        } else {
            muted = false
            Self.muters -= 1
            if Self.muters == 0 { Self.restoreSpeaker() }
        }
    }

    // MARK: Güç

    private func power(_ command: UInt8) {
        switch command {
        case 1:
            log("Güç: uyutuluyor")
            // Windows bağlantıyı kapatsın, sanal ekranlar kalksın.
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: "/usr/bin/pmset")
                p.arguments = ["sleepnow"]
                try? p.run()
            }
        case 3:
            log("Güç: kilitleniyor")
            lockScreen()
        case 2, 4:
            log(command == 2 ? "Güç: yeniden başlatılıyor" : "Güç: kapatılıyor")
            let id: AEEventID = command == 2 ? 0x72657374 : 0x73687574 // 'rest' : 'shut'
            let note = self.note
            DispatchQueue.global().async {
                let target = NSAppleEventDescriptor(bundleIdentifier: "com.apple.loginwindow")
                let event = NSAppleEventDescriptor(eventClass: 0x61657674, eventID: id, targetDescriptor: target, // 'aevt'
                                                   returnID: AEReturnID(kAutoGenerateReturnID),
                                                   transactionID: AETransactionID(kAnyTransactionID))
                do {
                    _ = try event.sendEvent(options: [.noReply], timeout: 10)
                } catch {
                    DispatchQueue.main.async { note(L("Mac komutu kabul etmedi: ", "The Mac refused the command: ") + error.localizedDescription) }
                }
            }
        default: break
        }
    }

    // MARK: Durum

    private func sendStatus() {
        var message = Data([0x39, cpu.percent(), memoryPercent()])
        let root = try? URL(fileURLWithPath: "/").resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey, .volumeTotalCapacityKey])
        message += Data(be16(UInt16(clamping: (root?.volumeAvailableCapacityForImportantUsage ?? 0) / 1_000_000_000)))
        message += Data(be16(UInt16(clamping: (root?.volumeTotalCapacity ?? 0) / 1_000_000_000)))
        message += Data(be16(UInt16(clamping: Int(ProcessInfo.processInfo.systemUptime / 3600))))
        message.append(UInt8(clamping: ProcessInfo.processInfo.thermalState.rawValue))
        message.append(autoLogin ? 1 : 0)
        send(message)
    }

    /// Yeniden başlayınca oturum kendiliğinden açılıyor mu (açılmıyorsa uzaktan bağlanılamaz).
    private lazy var autoLogin: Bool =
        NSDictionary(contentsOfFile: "/Library/Preferences/com.apple.loginwindow.plist")?["autoLoginUser"] != nil

    // MARK: Uygulamalar

    private func appCommand(_ command: UInt8, _ text: String) {
        switch command {
        case 0:
            let send = self.send
            DispatchQueue.global(qos: .userInitiated).async {
                let list = appList()
                DispatchQueue.main.async { send(list) }
            }
        case 1:
            // Yalnız listede sunulan klasörlerdeki uygulamalar.
            guard let url = allowedApp(text) else { return }
            let config = NSWorkspace.OpenConfiguration()
            config.activates = true
            NSWorkspace.shared.openApplication(at: url, configuration: config) { _, _ in }
        case 2:
            guard let url = URL(string: text), let scheme = url.scheme?.lowercased(), ["http", "https"].contains(scheme) else { return }
            NSWorkspace.shared.open(url)
        default: break
        }
    }
}

// MARK: - Sistem bilgisi

struct CPUMeter {
    private var last: (busy: UInt64, total: UInt64) = (0, 0)

    mutating func percent() -> UInt8 {
        var info = host_cpu_load_info()
        var count = mach_msg_type_number_t(MemoryLayout<host_cpu_load_info>.size / MemoryLayout<integer_t>.size)
        let ok = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { host_statistics(mach_host_self(), HOST_CPU_LOAD_INFO, $0, &count) }
        }
        guard ok == KERN_SUCCESS else { return 0 }
        let (user, system, idle, nice) = (UInt64(info.cpu_ticks.0), UInt64(info.cpu_ticks.1), UInt64(info.cpu_ticks.2), UInt64(info.cpu_ticks.3))
        let now = (busy: user + system + nice, total: user + system + nice + idle)
        defer { last = now }
        guard now.total > last.total, now.busy >= last.busy else { return 0 }
        return UInt8(clamping: (now.busy - last.busy) * 100 / (now.total - last.total))
    }
}

func memoryPercent() -> UInt8 {
    var info = vm_statistics64()
    var count = mach_msg_type_number_t(MemoryLayout<vm_statistics64>.size / MemoryLayout<integer_t>.size)
    let ok = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { host_statistics64(mach_host_self(), HOST_VM_INFO64, $0, &count) }
    }
    guard ok == KERN_SUCCESS else { return 0 }
    // Etkinlik Monitörü'ndeki "kullanılan" gibi: uygulama + sabit + sıkıştırılmış.
    let app = UInt64(info.internal_page_count) - min(UInt64(info.purgeable_count), UInt64(info.internal_page_count))
    let used = (app + UInt64(info.wire_count) + UInt64(info.compressor_page_count)) * UInt64(getpagesize())
    return UInt8(clamping: used * 100 / max(1, ProcessInfo.processInfo.physicalMemory))
}

/// Etkin ağ kartlarının (en*) donanım adresleri: Windows uyandırma paketi gönderebilsin.
func hardwareAddresses() -> [String] {
    var head: UnsafeMutablePointer<ifaddrs>?
    guard getifaddrs(&head) == 0 else { return [] }
    defer { freeifaddrs(head) }
    var addresses: [String: String] = [:]
    var active: Set<String> = []
    var item = head
    while let p = item {
        let name = String(cString: p.pointee.ifa_name)
        if name.hasPrefix("en"), let addr = p.pointee.ifa_addr {
            if addr.pointee.sa_family == UInt8(AF_INET) { active.insert(name) }
            if addr.pointee.sa_family == UInt8(AF_LINK) {
                addr.withMemoryRebound(to: sockaddr_dl.self, capacity: 1) { dl in
                    guard dl.pointee.sdl_alen == 6 else { return }
                    let offset = MemoryLayout<sockaddr_dl>.offset(of: \sockaddr_dl.sdl_data)! + Int(dl.pointee.sdl_nlen)
                    let bytes = UnsafeRawPointer(dl).advanced(by: offset)
                    addresses[name] = (0..<6).map { String(format: "%02x", bytes.load(fromByteOffset: $0, as: UInt8.self)) }.joined(separator: ":")
                }
            }
        }
        item = p.pointee.ifa_next
    }
    return active.sorted().compactMap { addresses[$0] }
}

/// Ekranı kilitler (Apple menüsü › Ekranı Kilitle ile aynı işlev; belgelenmemiş, çalışma anında bulunur).
func lockScreen() {
    guard let lib = dlopen("/System/Library/PrivateFrameworks/login.framework/Versions/Current/login", RTLD_LAZY),
          let symbol = dlsym(lib, "SACLockScreenImmediate") else { return }
    typealias Lock = @convention(c) () -> Int32
    _ = unsafeBitCast(symbol, to: Lock.self)()
}

let appFolders = ["/Applications", "/System/Applications", NSHomeDirectory() + "/Applications"]
let finderPath = "/System/Library/CoreServices/Finder.app"

/// Kurulu uygulamalar: ad, yol ve 64×64 simge (0x3A iletisi).
func appList() -> Data {
    let fm = FileManager.default
    var paths: [String] = []
    func scan(_ dir: String, _ depth: Int) {
        for name in (try? fm.contentsOfDirectory(atPath: dir)) ?? [] where !name.hasPrefix(".") {
            let path = dir + "/" + name
            var isDir: ObjCBool = false
            if name.hasSuffix(".app") {
                paths.append(path)
            } else if depth > 0, fm.fileExists(atPath: path, isDirectory: &isDir), isDir.boolValue {
                scan(path, depth - 1)
            }
        }
    }
    for folder in appFolders { scan(folder, 1) }
    paths = [finderPath] + paths.prefix(399)
    var out = Data([0x3A]) + Data(be16(UInt16(paths.count)))
    for path in paths {
        let name = fm.displayName(atPath: path).replacingOccurrences(of: ".app", with: "")
        for text in [path, name] {
            let d = Data(text.utf8)
            out += Data(be16(UInt16(clamping: d.count)))
            out += d.prefix(65535)
        }
        out += iconPixels(path)
    }
    return out
}

private func iconPixels(_ path: String) -> Data {
    let side = 64
    var pixels = [UInt8](repeating: 0, count: side * side * 4)
    autoreleasepool {
        pixels.withUnsafeMutableBytes { raw in
            guard let ctx = CGContext(data: raw.baseAddress, width: side, height: side, bitsPerComponent: 8, bytesPerRow: side * 4,
                                      space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
            else { return }
            ctx.interpolationQuality = .high
            var rect = CGRect(x: 0, y: 0, width: side, height: side)
            if let image = NSWorkspace.shared.icon(forFile: path).cgImage(forProposedRect: &rect, context: nil, hints: nil) {
                ctx.draw(image, in: CGRect(x: 0, y: 0, width: side, height: side))
            }
        }
    }
    return Data(pixels)
}

/// Yakalanan kare → PNG.
func pngData(_ buffer: CVPixelBuffer) -> Data? {
    let image = CIImage(cvPixelBuffer: buffer)
    guard let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
    return CIContext().pngRepresentation(of: image, format: .RGBA8, colorSpace: space)
}

// MARK: - Hoparlör

private func outputDevice() -> AudioDeviceID? {
    var id = AudioDeviceID(0)
    var size = UInt32(MemoryLayout<AudioDeviceID>.size)
    var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultOutputDevice,
                                             mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
    guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &id) == noErr, id != 0 else { return nil }
    return id
}

func audioDevices() -> [AudioDeviceID] {
    var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDevices, mScope: kAudioObjectPropertyScopeGlobal,
                                             mElement: kAudioObjectPropertyElementMain)
    let system = AudioObjectID(kAudioObjectSystemObject)
    var size: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(system, &address, 0, nil, &size) == noErr, size > 0 else { return [] }
    var ids = [AudioDeviceID](repeating: 0, count: Int(size) / MemoryLayout<AudioDeviceID>.size)
    guard AudioObjectGetPropertyData(system, &address, 0, nil, &size, &ids) == noErr else { return [] }
    return ids
}

func deviceUID(_ id: AudioDeviceID) -> String? {
    var address = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyDeviceUID, mScope: kAudioObjectPropertyScopeGlobal,
                                             mElement: kAudioObjectPropertyElementMain)
    var value: Unmanaged<CFString>?
    var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
    guard AudioObjectGetPropertyData(id, &address, 0, nil, &size, &value) == noErr, let found = value else { return nil }
    return found.takeRetainedValue() as String
}

/// Aygıtın susturma denetimleri: ana denetim, yoksa sol ve sağ kanal.
private func muteControls(_ id: AudioDeviceID) -> [AudioObjectPropertyAddress] {
    func control(_ element: UInt32) -> AudioObjectPropertyAddress? {
        var address = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyMute, mScope: kAudioDevicePropertyScopeOutput, mElement: element)
        var settable: DarwinBoolean = false
        guard AudioObjectHasProperty(id, &address), AudioObjectIsPropertySettable(id, &address, &settable) == noErr, settable.boolValue else { return nil }
        return address
    }
    if let main = control(0) { return [main] }
    return [UInt32(1), UInt32(2)].compactMap { control($0) }
}

/// Aygıt kısılı mı; desteklemiyorsa nil.
private func deviceMute(_ id: AudioDeviceID) -> Bool? {
    guard var address = muteControls(id).first else { return nil }
    var value: UInt32 = 0
    var size = UInt32(MemoryLayout<UInt32>.size)
    guard AudioObjectGetPropertyData(id, &address, 0, nil, &size, &value) == noErr else { return nil }
    return value != 0
}

private func setDeviceMute(_ id: AudioDeviceID, _ on: Bool) {
    for control in muteControls(id) {
        var address = control
        var value: UInt32 = on ? 1 : 0
        AudioObjectSetPropertyData(id, &address, 0, nil, UInt32(MemoryLayout<UInt32>.size), &value)
    }
}

// MARK: - Mac sesi

/// Geçersiz (NaN) örnek dönüşümde uygulamayı çökertirdi: sessizlik sayılır.
@inline(__always) private func sample16(_ v: Float32) -> Int16 {
    v.isFinite ? Int16(max(-1, min(1, v)) * 32767) : 0
}

/// Sistem sesini yakalar (Ayna'nın kendi sesi hariç). Ekran Kaydı izniyle çalışır; görüntü akışından
/// ayrı bir akıştır, ekran yakalama yeniden başlasa da ses sürer.
final class AudioTap: NSObject, SCStreamOutput, SCStreamDelegate {
    private let onPCM: (Data) -> Void
    private let log: (String) -> Void
    private let queue = DispatchQueue(label: "ayna.audio", qos: .userInteractive)
    /// Ana kuyrukta.
    private var scStream: SCStream?
    private var stopped = false
    private var generation = 0
    private var failures = 0
    /// `queue` üzerinde: art arda sessiz parça sayısı.
    private var silent = 0
    /// `queue` üzerinde: ses geldiği son bildirim (başarısızlık sayacı sıfırlansın).
    private var healthyAt = Date.distantPast

    init(onPCM: @escaping (Data) -> Void, log: @escaping (String) -> Void) {
        self.onPCM = onPCM
        self.log = log
    }

    func start() {
        guard !stopped else { return }
        generation += 1
        let mine = generation
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { content, _ in
            let display = content?.displays.first(where: { $0.displayID == CGMainDisplayID() }) ?? content?.displays.first
            DispatchQueue.main.async { [weak self] in
                guard let self, !self.stopped, mine == self.generation else { return }
                guard let display else { self.retry("ekran yok"); return }
                let config = SCStreamConfiguration()
                config.capturesAudio = true
                config.excludesCurrentProcessAudio = true
                config.sampleRate = 48_000
                config.channelCount = 2
                // Görüntü istenmiyor: en küçük boyut, saniyede bir kare (ve hiç işlenmez).
                config.width = 2
                config.height = 2
                config.minimumFrameInterval = CMTime(value: 1, timescale: 1)
                let s = SCStream(filter: SCContentFilter(display: display, excludingWindows: []), configuration: config, delegate: self)
                do {
                    try s.addStreamOutput(self, type: .audio, sampleHandlerQueue: self.queue)
                } catch {
                    self.retry(error.localizedDescription)
                    return
                }
                self.scStream = s
                s.startCapture { error in
                    guard let error else { return }
                    DispatchQueue.main.async { [weak self] in
                        guard let self, mine == self.generation else { return }
                        self.retry(error.localizedDescription)
                    }
                }
            }
        }
    }

    /// Ekran düzeni değişince akış durabilir: yenisi kurulur.
    func restart() {
        scStream?.stopCapture(completionHandler: nil)
        scStream = nil
        start()
    }

    func stop() {
        stopped = true
        scStream?.stopCapture(completionHandler: nil)
        scStream = nil
    }

    private func retry(_ why: String) {
        scStream = nil
        failures += 1
        guard !stopped, failures <= 20 else { return }
        log("Ses yakalama: \(why); yeniden denenecek")
        let mine = generation
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in
            guard let self, mine == self.generation else { return }
            self.start()
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.scStream === stream else { return }
            self.retry(error.localizedDescription)
        }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .audio, sampleBuffer.isValid else { return }
        let frames = CMSampleBufferGetNumSamples(sampleBuffer)
        guard frames > 0 else { return }
        if Date().timeIntervalSince(healthyAt) > 30 {
            healthyAt = Date()
            DispatchQueue.main.async { [weak self] in self?.failures = 0 }
        }
        var pcm = [Int16](repeating: 0, count: frames * 2)
        var loud = false
        try? sampleBuffer.withAudioBufferList { list, _ in
            // 32 bit kayan nokta: kanal başına ayrı tampon ya da tek tamponda iç içe.
            guard let first = list.first, let a = first.mData?.assumingMemoryBound(to: Float32.self) else { return }
            let planar = list.count > 1
            let right = planar ? list[1].mData?.assumingMemoryBound(to: Float32.self) : nil
            let channels = planar ? 1 : max(1, Int(first.mNumberChannels))
            let available = Int(first.mDataByteSize) / 4 / channels
            for i in 0..<min(frames, available) {
                let l = a[i * channels]
                let r = right?[i] ?? (channels > 1 ? a[i * channels + 1] : l)
                let li = sample16(l), ri = sample16(r)
                pcm[i * 2] = li
                pcm[i * 2 + 1] = ri
                if li != 0 || ri != 0 { loud = true }
            }
        }
        // Yarım saniyeden uzun sessizlik gönderilmez (ağ ve Windows'un ses aygıtı boşta kalsın).
        silent = loud ? 0 : silent + 1
        guard silent < 25 else { return }
        onPCM(pcm.withUnsafeBytes { Data($0) })
    }
}

// MARK: - PC mikrofonu

/// Windows'tan gelen mikrofon sesini BlackHole sanal ses aygıtına çalar; Mac uygulamaları mikrofon olarak
/// BlackHole'u seçer. Aygıt kurulu değilse oluşturulamaz.
final class MicPlayer {
    private var queue: AudioQueueRef?
    private var free: [AudioQueueBufferRef] = []
    private let lock = NSLock()
    private static let bufferSize: UInt32 = 9600

    init?() {
        guard let uid = Self.blackHole() else { return nil }
        var format = AudioStreamBasicDescription(
            mSampleRate: 48_000, mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked,
            mBytesPerPacket: 2, mFramesPerPacket: 1, mBytesPerFrame: 2, mChannelsPerFrame: 1, mBitsPerChannel: 16, mReserved: 0)
        let done: AudioQueueOutputCallback = { user, _, buffer in
            guard let user else { return }
            let me = Unmanaged<MicPlayer>.fromOpaque(user).takeUnretainedValue()
            me.lock.lock()
            me.free.append(buffer)
            me.lock.unlock()
        }
        guard AudioQueueNewOutput(&format, done, Unmanaged.passUnretained(self).toOpaque(), nil, nil, 0, &queue) == noErr, let q = queue else { return nil }
        var device = uid as CFString
        guard AudioQueueSetProperty(q, kAudioQueueProperty_CurrentDevice, &device, UInt32(MemoryLayout<CFString>.size)) == noErr else {
            AudioQueueDispose(q, true)
            queue = nil
            return nil
        }
        for _ in 0..<12 {
            var buffer: AudioQueueBufferRef?
            if AudioQueueAllocateBuffer(q, Self.bufferSize, &buffer) == noErr, let buffer { free.append(buffer) }
        }
        AudioQueueStart(q, nil)
    }

    deinit { stop() }

    func play(_ pcm: Data) {
        guard let q = queue, !pcm.isEmpty, pcm.count <= Int(Self.bufferSize) else { return }
        lock.lock()
        let buffer = free.popLast()
        lock.unlock()
        // Boş tampon yoksa ses birikmiştir: parça atlanır, gecikme büyümez.
        guard let buffer else { return }
        pcm.copyBytes(to: buffer.pointee.mAudioData.assumingMemoryBound(to: UInt8.self), count: pcm.count)
        buffer.pointee.mAudioDataByteSize = UInt32(pcm.count)
        if AudioQueueEnqueueBuffer(q, buffer, 0, nil) != noErr {
            lock.lock()
            free.append(buffer)
            lock.unlock()
        }
    }

    func stop() {
        guard let q = queue else { return }
        queue = nil
        AudioQueueDispose(q, true)
    }

    /// Kurulu BlackHole aygıtının kimliği.
    private static func blackHole() -> String? {
        audioDevices().compactMap { deviceUID($0) }.first { $0.hasPrefix("BlackHole") }
    }
}

// MARK: - Bildirimler (deneysel)

/// macOS başka uygulamaların bildirimlerini vermez; ekranda beliren bildirim kutularının metni
/// Erişilebilirlik ile okunur (Odak/Rahatsız Etme açıkken kutu çıkmadığı için iletilmez). Hiçbir yere yazılmaz.
final class NoticeWatcher {
    private let onNotice: (String, String) -> Void
    private let queue = DispatchQueue(label: "ayna.notices", qos: .utility)
    private var timer: DispatchSourceTimer?
    /// Ekranda duran kutular (aynı kutu bir kez iletilir).
    private var shown: Set<String> = []

    init(_ onNotice: @escaping (String, String) -> Void) {
        self.onNotice = onNotice
        let t = DispatchSource.makeTimerSource(queue: queue)
        t.schedule(deadline: .now() + 1, repeating: 0.8)
        t.setEventHandler { [weak self] in self?.poll() }
        t.resume()
        timer = t
    }

    func stop() {
        timer?.cancel()
        timer = nil
    }

    deinit { timer?.cancel() }

    private func poll() {
        guard let app = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.notificationcenterui").first else { return }
        let element = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetMessagingTimeout(element, 0.5)
        var found: [[String]] = []
        var budget = 400
        for window in children(element, kAXWindowsAttribute) { search(window, 0, &budget, &found) }
        var now: Set<String> = []
        for texts in found {
            let key = texts.joined(separator: "\n")
            guard now.insert(key).inserted, !shown.contains(key) else { continue }
            let (title, body) = (texts[0], texts.dropFirst().joined(separator: "\n"))
            DispatchQueue.main.async { [onNotice] in onNotice(title, body) }
        }
        shown = now
    }

    private func search(_ e: AXUIElement, _ depth: Int, _ budget: inout Int, _ found: inout [[String]]) {
        guard depth < 12, budget > 0 else { return }
        budget -= 1
        let subrole = text(e, kAXSubroleAttribute) ?? ""
        if subrole == "AXNotificationCenterBanner" || subrole == "AXNotificationCenterAlert" {
            var texts: [String] = []
            collect(e, 0, &texts)
            if texts.isEmpty, let d = text(e, kAXDescriptionAttribute) { texts = [d] }
            if !texts.isEmpty { found.append(texts) }
            return
        }
        for child in children(e, kAXChildrenAttribute) { search(child, depth + 1, &budget, &found) }
    }

    private func collect(_ e: AXUIElement, _ depth: Int, _ out: inout [String]) {
        guard depth < 6, out.count < 6 else { return }
        if text(e, kAXRoleAttribute) == kAXStaticTextRole, let value = text(e, kAXValueAttribute), !value.isEmpty { out.append(value) }
        for child in children(e, kAXChildrenAttribute) { collect(child, depth + 1, &out) }
    }

    private func text(_ e: AXUIElement, _ attribute: String) -> String? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(e, attribute as CFString, &value) == .success else { return nil }
        return value as? String
    }

    private func children(_ e: AXUIElement, _ attribute: String) -> [AXUIElement] {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(e, attribute as CFString, &value) == .success else { return [] }
        return value as? [AXUIElement] ?? []
    }
}
