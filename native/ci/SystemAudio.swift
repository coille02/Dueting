// Opt-in Mac helper. Only the two audio outputs are registered.
import Foundation
import AVFoundation
import CoreMedia
import ScreenCaptureKit
import Darwin

private let rate = 16_000
private enum Failure: String, Error {
    case permission = "마이크 및 화면과 시스템 오디오 녹음 권한을 확인하고 앱을 다시 여세요."
    case format = "입력 오디오 형식이 바뀌었거나 변환할 수 없습니다. 입력 장치를 확인하세요."
    case gap = "시스템 소리 또는 마이크 입력이 중단되었거나 두 입력의 시간이 맞지 않습니다."
    case disk = "녹음 파일을 저장할 수 없습니다. 남은 공간과 폴더 권한을 확인하세요."
    case lost = "녹음 연결이 끊어졌습니다. 저장된 구간을 확인하세요."
}

private func emit(_ fields: [String: Any]) {
    guard var data = try? JSONSerialization.data(withJSONObject: fields) else { return }
    data.append(10)
    try? FileHandle.standardOutput.write(contentsOf: data)
}

private func warn(_ text: String) { emit(["type": "warning", "message": text]) }

private typealias Frame = SIMD2<Float> // x = system, y = microphone

private final class Wave {
    private let path: String
    private let file: FileHandle
    private(set) var frames = 0

    init(_ path: String) throws {
        let fd = Darwin.open(path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
        guard fd >= 0 else { throw Failure.disk }
        self.path = path
        file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        do { try checkpoint() }
        catch { removeEmpty(); throw Failure.disk }
    }

    func removeEmpty() {
        guard frames == 0, let size = try? file.seekToEnd(), size <= 44 else { return }
        try? file.close()
        try? FileManager.default.removeItem(atPath: path)
    }

    func checkpoint() throws {
        let bytes = UInt32(frames * 2)
        var header = Data("RIFF".utf8)
        func word(_ n: UInt32) {
            var v = n.littleEndian
            withUnsafeBytes(of: &v) { header.append(contentsOf: $0) }
        }
        word(36 + bytes)
        header.append(contentsOf: "WAVEfmt ".utf8)
        word(16)
        word(1 | (1 << 16))  // PCM, mono
        word(UInt32(rate))
        word(UInt32(rate * 2))
        word(2 | (16 << 16)) // frame size, bit depth
        header.append(contentsOf: "data".utf8)
        word(bytes)
        try file.seek(toOffset: 0)
        try file.write(contentsOf: header)
        try file.seek(toOffset: UInt64(44 + frames * 2))
    }

    func append(_ samples: ArraySlice<Frame>, value: (Frame) -> Float) throws {
        guard !samples.isEmpty else { return }
        guard frames + samples.count <= (Int(UInt32.max) - 36) / 2 else { throw Failure.disk }
        var pcm: [Int16] = []
        pcm.reserveCapacity(samples.count)
        for frame in samples {
            let sample = value(frame)
            guard sample.isFinite else { throw Failure.format }
            let x = max(-1, min(1, Double(sample)))
            pcm.append(Int16(clamping: Int((x * 32768).rounded())).littleEndian)
        }
        try file.write(contentsOf: pcm.withUnsafeBytes { Data($0) })
        frames += samples.count
    }

    func close() throws {
        try checkpoint()
        try file.synchronize()
        try file.close()
    }
}

private struct Meter {
    private var energy = 0.0
    private var measured = 0
    private(set) var quiet = 0

    mutating func add(_ sample: Float) {
        let x = max(-1, min(1, Double(sample)))
        energy += x * x
        measured += 1
    }

    mutating func read(paused: Bool) -> Double? {
        let available = !paused && measured > 0
        let power = energy / Double(max(1, measured))
        quiet = paused || power >= 1e-6 ? 0 : quiet + measured
        energy = 0
        measured = 0
        return available ? max(0, min(1, 1 + 10 * log10(max(power, 1e-10)) / 55)) : nil
    }
}

// Commit the identical span to every output. Optional tracks keep full input
// amplitude. The normal transcription WAV retains the original 50/50 mix.
private final class Tracks {
    private let files: [Wave]
    private var mixMeter = Meter()
    private var sources = [Meter(), Meter()]
    private var quietNotified = Set<Int>()
    var quiet: Int { mixMeter.quiet }
    var mixed: Wave { files[0] }

    init(_ path: String, separate: Bool) throws {
        var outputs = [try Wave(path)]
        if separate {
            let folder = URL(fileURLWithPath: path).deletingLastPathComponent()
            do {
                for name in ["system.wav", "microphone.wav"] {
                    outputs.append(try Wave(folder.appendingPathComponent(name).path))
                }
            } catch {
                for file in outputs { file.removeEmpty() }
                throw Failure.disk
            }
        }
        files = outputs
    }

    func append(_ frames: ArraySlice<Frame>) throws {
        try mixed.append(frames) { frame in
            let mix = frame.x * 0.5 + frame.y * 0.5
            mixMeter.add(mix)
            sources[0].add(frame.x)
            sources[1].add(frame.y)
            return mix
        }
        if files.count == 3 {
            try files[1].append(frames) { $0.x }
            try files[2].append(frames) { $0.y }
        }
    }

    func meter(paused: Bool, report: (String) -> Void = warn)
        -> (mixed: Double?, system: Double?, mic: Double?) {
        let threshold = 30 * rate
        let wasQuiet = quiet >= threshold
        let level = mixMeter.read(paused: paused)
        let system = sources[0].read(paused: paused)
        let mic = sources[1].read(paused: paused)
        if !wasQuiet && quiet >= threshold {
            report("30초 이상 입력 소리가 매우 작습니다. 음소거와 재생 장치를 확인하세요.")
        }
        // One source can mask a muted input in the combined meter.
        for i in sources.indices {
            if sources[i].quiet == 0 { quietNotified.remove(i) }
            if quiet < threshold && sources[i].quiet >= threshold && quietNotified.insert(i).inserted {
                report(i == 0 ? "Mac 소리가 30초 이상 매우 작습니다. 원격 발언이 있다면 출력을 확인하세요."
                    : "마이크 소리가 30초 이상 매우 작습니다. 발언 중이라면 음소거를 확인하세요.")
            }
        }
        return (level, system, mic)
    }

    func checkpoint() throws {
        for file in files { try file.checkpoint() }
    }

    func close() throws {
        // An I/O failure on one output must not prevent closing the others.
        var failed = false
        for file in files {
            if file.frames == 0 { file.removeEmpty(); failed = true; continue }
            do { try file.close() } catch { failed = true }
            if file.frames != mixed.frames { failed = true }
        }
        if failed { throw Failure.disk }
    }
}

// Hold only the interval not yet covered by both clocks. Adjacent buffers
// from a single input can arrive before the other input delivers its first.
private struct Mixer {
    private var origin: Int64?
    private var ends: [Int64?] = [nil, nil]
    private var pending: [Frame] = []

    mutating func put(_ samples: [Float], from index: Int, at pts: Int64, into wav: Tracks) throws {
        guard !samples.isEmpty else { return }
        guard samples.count <= rate * 5, samples.allSatisfy({ $0.isFinite }) else { throw Failure.format }
        var start = pts
        if let last = ends[index] {
            let jump = pts - last
            // Only allow rounding jitter. A real overlap must fail even if
            // the other input is late and we have not written these frames.
            guard jump >= -2, jump > -Int64(samples.count), jump <= Int64(rate / 4)
            else { throw Failure.gap }
            if abs(jump) <= 2 { start = last }
        }
        if origin == nil { origin = start }
        guard let base = origin, abs(start - base) <= Int64(rate * 5) else { throw Failure.gap }
        if start < base {
            guard ends[index] == nil else { throw Failure.gap }
            pending.insert(contentsOf: repeatElement(Frame.zero, count: Int(base - start)), at: 0)
            origin = start
        }
        let offset = Int(start - min(base, start))
        let size = offset + samples.count
        if pending.count < size { pending.append(contentsOf: repeatElement(Frame.zero, count: size - pending.count)) }
        for (i, v) in samples.enumerated() { pending[offset + i][index] = v }
        ends[index] = start + Int64(samples.count)
        if let a = ends[0], let b = ends[1], let base = origin {
            let n = Int(min(a, b) - base)
            guard n >= 0 && n <= pending.count else { throw Failure.gap }
            do { try wav.append(pending.prefix(n)) }
            catch {
                // A write may already have reached one file. Never replay it during end().
                self = Mixer()
                throw error
            }
            pending.removeFirst(n)
            origin = min(a, b)
        }
    }

    mutating func drain(into wav: Tracks) throws {
        guard origin != nil else { return }
        let complete = ends[0] != nil && ends[1] != nil && pending.count <= rate / 4
        let tail = pending
        self = Mixer()
        try wav.append(tail[...])
        if !complete { throw Failure.gap }
    }
}

private final class Input {
    var last = Date()
    private var converter: AVAudioConverter?

    typealias Write = ([Float], Int64) throws -> Void
    private var nextPacket: Int64?
    private var start: Int64 = 0
    private var inputFrames = 0
    private var outputFrames = 0

    func receive(_ sample: CMSampleBuffer, write: Write) throws {
        let count = CMSampleBufferGetNumSamples(sample)
        // An empty marker has no presentation time or PCM to convert.
        guard count > 0 else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sample)
        guard sample.isValid, pts.isNumeric, count <= 192_000,
              let desc = CMSampleBufferGetFormatDescription(sample),
              let asbd = CMAudioFormatDescriptionGetStreamBasicDescription(desc),
              asbd.pointee.mFormatID == kAudioFormatLinearPCM,
              let format = AVAudioFormat(streamDescription: asbd),
              (8_000...192_000).contains(format.sampleRate),
              let pcm = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(count))
        else { throw Failure.format }
        pcm.frameLength = AVAudioFrameCount(count)
        guard CMSampleBufferCopyPCMDataIntoAudioBufferList(sample, at: 0, frameCount: Int32(count),
                                                            into: pcm.mutableAudioBufferList) == noErr
        else { throw Failure.format }
        let stamp = CMTimeConvertScale(pts, timescale: Int32(rate), method: .roundHalfAwayFromZero).value
        try append(pcm, at: stamp, write: write)
    }

    // Input timestamps describe the original packets. The rate converter can
    // retain a partial block, then emit more than one packet on its next call.
    func append(_ pcm: AVAudioPCMBuffer, at stamp: Int64, write: Write) throws {
        let format = pcm.format
        let duration = Double(pcm.frameLength) * Double(rate) / format.sampleRate
        guard stamp >= 0, stamp < Int64.max - 1_000_000 else { throw Failure.gap }
        if let nextPacket = nextPacket {
            let jump = stamp - nextPacket
            guard jump >= -2, jump <= Int64(rate / 4) else { throw Failure.gap }
            if jump > 2 { try finish(write: write) }
        }
        if converter == nil {
            guard let target = AVAudioFormat(standardFormatWithSampleRate: Double(rate), channels: 1),
                  let c = AVAudioConverter(from: format, to: target) else { throw Failure.format }
            c.downmix = true
            converter = c
            start = stamp
        }
        guard let c = converter, c.inputFormat.isEqual(format) else { throw Failure.format }
        nextPacket = stamp + Int64(duration.rounded())
        inputFrames += Int(pcm.frameLength)
        try convert(c, pcm, write: write)
        last = Date()
    }

    func finish(write: Write) throws {
        guard let c = converter else { return }
        defer {
            converter = nil
            nextPacket = nil
            inputFrames = 0
            outputFrames = 0
        }
        try convert(c, nil, write: write)
        guard abs(expected(c) - outputFrames) <= 1 else { throw Failure.gap }
    }

    private func expected(_ c: AVAudioConverter) -> Int {
        Int((Double(inputFrames) * Double(rate) / c.inputFormat.sampleRate).rounded())
    }

    private func convert(_ c: AVAudioConverter, _ pcm: AVAudioPCMBuffer?, write: Write) throws {
        let limit = expected(c)
        guard (0...(rate * 5)).contains(limit - outputFrames) else { throw Failure.gap }
        let capacity = AVAudioFrameCount(limit - outputFrames + 2048)
        guard let out = AVAudioPCMBuffer(pcmFormat: c.outputFormat, frameCapacity: capacity)
        else { throw Failure.format }
        var used = false
        while true {
            var error: NSError?
            out.frameLength = 0
            let status = c.convert(to: out, error: &error) { _, flag in
                guard let pcm = pcm else { flag.pointee = .endOfStream; return nil }
                if used { flag.pointee = .noDataNow; return nil }
                used = true
                flag.pointee = .haveData
                return pcm
            }
            guard status != .error, error == nil, let channel = out.floatChannelData?[0]
            else { throw Failure.format }
            let count = min(Int(out.frameLength), limit - outputFrames)
            if count > 0 {
                let stamp = start + Int64(outputFrames)
                outputFrames += count
                try write(Array(UnsafeBufferPointer(start: channel, count: count)), stamp)
            }
            if status != .haveData || count == 0 || outputFrames >= limit { break }
        }
        if pcm != nil && !used { throw Failure.format }
    }
}

private final class Recorder: NSObject, SCStreamOutput, SCStreamDelegate {
    private let queue = DispatchQueue(label: "dueting.system-audio")
    private let target: String
    private let separate: Bool
    private var stream: SCStream?
    private var inputDevice: String?
    private var timer: DispatchSourceTimer?
    private var inputs = [Input(), Input()]
    private var mixer = Mixer()
    private var wave: Tracks?
    private var paused = false
    private var ending = false
    private var beat = Date()
    private var checkpoint = Date.distantPast
    private var diskWarning = false

    init(target: String, separate: Bool) {
        self.target = target
        self.separate = separate
        super.init()
    }

    func run() {
        DispatchQueue.global().async {
            while let line = readLine() {
                if line == "finish" { self.queue.async { self.end(nil) }; return }
                if line == "pause" { self.queue.async { self.toggle() } }
            }
            self.queue.async { self.end(.lost) }
        }
        Task {
            do {
                guard await AVCaptureDevice.requestAccess(for: .audio) else { throw Failure.permission }
                let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
                guard let display = content.displays.first else { throw Failure.permission }
                let config = SCStreamConfiguration()
                let microphone = AVCaptureDevice.default(for: .audio)
                config.microphoneCaptureDeviceID = microphone?.uniqueID
                let name = microphone?.localizedName
                config.captureMicrophone = true
                config.capturesAudio = true
                config.excludesCurrentProcessAudio = true
                config.sampleRate = rate
                config.channelCount = 1
                let filter = SCContentFilter(display: display, excludingWindows: [])
                let capture = SCStream(filter: filter, configuration: config, delegate: self)
                try capture.addStreamOutput(self, type: .audio, sampleHandlerQueue: queue)
                try capture.addStreamOutput(self, type: .microphone, sampleHandlerQueue: queue)
                queue.async {
                    self.inputDevice = name
                    self.stream = capture
                }
                try await capture.startCapture()
                queue.async { self.watch() }
            } catch { queue.async { self.end(.permission) } }
        }
    }

    private func watch() {
        guard !ending else { return }
        beat = Date()
        for input in inputs { input.last = beat }
        let source = DispatchSource.makeTimerSource(queue: queue)
        source.schedule(deadline: .now(), repeating: .milliseconds(200))
        source.setEventHandler { [weak self] in self?.tick() }
        timer = source
        source.resume()
    }

    private func tick() {
        guard !ending else { return }
        let now = Date()
        if !paused && (now.timeIntervalSince(beat) > 5 ||
            inputs.contains(where: { now.timeIntervalSince($0.last) > 5 })) {
            end(.gap)
            return
        }
        beat = now
        if now.timeIntervalSince(checkpoint) >= 1 {
            do { try wave?.checkpoint() } catch { end(.disk); return }
            checkpoint = now
            let folder = (target as NSString).deletingLastPathComponent
            if let stats = try? FileManager.default.attributesOfFileSystem(forPath: folder),
               let free = stats[.systemFreeSize] as? NSNumber {
                let seconds = max(0, free.intValue - 64 * 1024 * 1024) / (2 * rate * (separate ? 3 : 1))
                if seconds == 0 { end(.disk); return }
                if !diskWarning && seconds <= 600 { warn("녹음 가능한 저장 공간이 약 10분 이하입니다.") }
                diskWarning = seconds <= 600
            }
        }
        let levels = wave?.meter(paused: paused)
        var event: [String: Any] = [
            "type":"recording", "seconds":Double(wave?.mixed.frames ?? 0) / Double(rate),
            "level":levels?.mixed ?? 0, "paused":paused, "systemAudio":true, "separateTracks":separate,
            "silenceSeconds":(wave?.quiet ?? 0) / rate
        ]
        if let name = inputDevice { event["inputDevice"] = name }
        switch AVCaptureDevice.activeMicrophoneMode {
        case .standard: event["micMode"] = "standard"
        case .voiceIsolation: event["micMode"] = "voiceIsolation"
        case .wideSpectrum: event["micMode"] = "wideSpectrum"
        @unknown default: break
        }
        if let mic = levels?.mic { event["micLevel"] = mic }
        if let system = levels?.system { event["systemLevel"] = system }
        emit(event)
    }

    private func drain(_ wav: Tracks) throws {
        var failure: Error?
        for (index, input) in inputs.enumerated() {
            do {
                try input.finish { values, stamp in
                    try mixer.put(values, from: index, at: stamp, into: wav)
                }
            } catch { failure = error }
        }
        try mixer.drain(into: wav)
        if let failure = failure { throw failure }
    }

    private func toggle() {
        guard !ending else { return }
        do {
            if !paused, let wave = wave { try drain(wave); try wave.checkpoint() }
            paused.toggle()
            inputs = [Input(), Input()]
            beat = Date()
            tick()
        } catch { end(error as? Failure ?? .disk) }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of outputType: SCStreamOutputType) {
        guard !ending, !paused, outputType == .audio || outputType == .microphone else { return }
        let index = outputType == .audio ? 0 : 1
        guard CMSampleBufferGetNumSamples(sampleBuffer) > 0 else { return }
        do {
            if wave == nil { wave = try Tracks(target, separate: separate) }
            guard let out = wave else { throw Failure.disk }
            try inputs[index].receive(sampleBuffer) { values, stamp in
                try mixer.put(values, from: index, at: stamp, into: out)
            }
        } catch { end(error as? Failure ?? .disk) }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        queue.async { self.end(.lost) }
    }

    private func end(_ failure: Failure?) {
        guard !ending else { return }
        ending = true
        timer?.cancel()
        var reason = failure
        if let wav = wave {
            do { try drain(wav) } catch { reason = error as? Failure ?? .disk }
            do { try wav.close() } catch { reason = .disk }
        }
        if reason == nil && (wave?.mixed.frames ?? 0) == 0 { reason = .gap }
        if let reason = reason { warn(reason.rawValue) }
        let status: Int32 = reason == nil ? 0 : 1
        guard let stream = stream else { exit(status) }
        stream.stopCapture(completionHandler: { error in exit(error == nil ? status : 1) })
        queue.asyncAfter(deadline: .now() + 2) { exit(1) }
    }
}

@main
enum SystemAudio {
    static func main() {
        signal(SIGPIPE, SIG_IGN)
        let args = CommandLine.arguments
        let separate = args.count == 3 && args[2] == "--separate"
        guard args.count == 2 || separate else { exit(2) }
        let path = args[1]
        if path == "--self-test" && !separate {
            do { try selfTest() } catch { print("Recording self-test failed", error); exit(1) }
            return
        }
        guard (path as NSString).isAbsolutePath else { exit(2) }
        Recorder(target: path, separate: separate).run()
        dispatchMain()
    }

    private static func check(_ url: URL, _ samples: [Int16]) throws {
        let data = try Data(contentsOf: url)
        guard data.count == 44 + samples.count * 2, data[4] == UInt8(data.count - 8),
              data[40] == UInt8(samples.count * 2) else { throw Failure.format }
        for (i, expected) in samples.enumerated() {
            let v = UInt16(data[44 + i * 2]) | (UInt16(data[45 + i * 2]) << 8)
            guard Int16(bitPattern: v) == expected else { throw Failure.format }
        }
    }

    private static func checkResampling(_ hz: Int, channels: AVAudioChannelCount) throws {
        guard let format = AVAudioFormat(standardFormatWithSampleRate: Double(hz), channels: channels),
              let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(hz / 100)),
              let data = buffer.floatChannelData else { throw Failure.format }
        buffer.frameLength = buffer.frameCapacity
        let input = Input()
        for pass in 0..<2 {
            let begin = Int64(pass * 3 * rate)
            var frames = 0
            var endEnergy = 0.0
            let sink: Input.Write = { samples, pts in
                guard pts == begin + Int64(frames) else { throw Failure.gap }
                for v in samples {
                    if frames >= rate - 80 { endEnergy += Double(v * v) }
                    frames += 1
                }
            }
            for i in 0..<100 {
                for channel in 0..<Int(channels) {
                    for k in 0..<Int(buffer.frameLength) {
                        data[channel][k] = i == 99 ? 0.25 : 0
                    }
                }
                try input.append(buffer, at: begin + Int64(i * 160), write: sink)
            }
            do { try input.finish(write: sink) }
            catch { print("PCM drain failed", hz, frames); throw error }
            print("PCM", hz, "channels", channels, "pass", pass + 1, "frames", frames, "last 5ms energy", endEnergy)
            guard frames == rate, endEnergy > 1 else { throw Failure.format }
        }
    }

    private static func selfTest() throws {
        let fm = FileManager.default
        let folder = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try fm.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? fm.removeItem(at: folder) }
        let main = folder.appendingPathComponent("audio.wav")
        let system = folder.appendingPathComponent("system.wav")
        let mic = folder.appendingPathComponent("microphone.wav")
        var mixer = Mixer()
        let single = try Tracks(main.path, separate: false)
        try mixer.put([0.5,0.5], from: 0, at: 100, into: single)
        try mixer.put([0.5,0.5], from: 1, at: 100, into: single)
        try mixer.drain(into: single)
        guard single.meter(paused: true).mic == nil else { throw Failure.format }
        try single.append([Frame(0.5, 0)][...])
        let systemOnly = single.meter(paused: false)
        guard systemOnly.mic == 0, let active = systemOnly.system, active > 0.8,
              single.meter(paused: false).system == nil else { throw Failure.format }
        try single.close()
        try check(main, [16384,16384,8192])
        guard !fm.fileExists(atPath: system.path), !fm.fileExists(atPath: mic.path)
        else { throw Failure.format }
        try fm.removeItem(at: main)

        // If one source path already exists, protect it and roll back both empty outputs.
        try Data([7]).write(to: mic)
        do { _ = try Tracks(main.path, separate: true); throw Failure.format } catch Failure.disk {}
        let existing = try Data(contentsOf: mic)
        guard existing == Data([7]), !fm.fileExists(atPath: main.path), !fm.fileExists(atPath: system.path)
        else { throw Failure.format }
        try fm.removeItem(at: mic)

        let wave = try Tracks(main.path, separate: true)
        try mixer.put([0.5, 0.5, 0.5, 0.5], from: 0, at: 100, into: wave)
        try mixer.put([-0.5, -0.5, -0.5, -0.5], from: 1, at: 102, into: wave)
        try mixer.drain(into: wave)
        try wave.checkpoint()
        let levels = wave.meter(paused: false)
        guard let micLevel = levels.mic, let mixedLevel = levels.mixed,
              levels.system == micLevel, micLevel > mixedLevel else { throw Failure.format }
        try check(main, [8192,8192,0,0,-8192,-8192])
        try check(system, [16384,16384,16384,16384,0,0])
        try check(mic, [0,0,-16384,-16384,-16384,-16384])

        // The second callback can carry an earlier timestamp after resume.
        try mixer.put([0.5, 0.5, 0.5, 0.5], from: 0, at: 10002, into: wave)
        try mixer.put([-0.5, -0.5, -0.5, -0.5], from: 1, at: 10000, into: wave)
        try mixer.drain(into: wave)
        // Four missing samples in the system stream must remain silent.
        try mixer.put([0.5,0.5], from: 0, at: 20000, into: wave)
        try mixer.put([0.5,0.5], from: 0, at: 20006, into: wave)
        try mixer.put([Float](repeating: -0.5, count: 8), from: 1, at: 20000, into: wave)
        try mixer.drain(into: wave)
        try wave.close()
        try check(main, [8192,8192,0,0,-8192,-8192, -8192,-8192,0,0,8192,8192,
                         0,0,-8192,-8192,-8192,-8192,0,0])
        try check(system, [16384,16384,16384,16384,0,0, 0,0,16384,16384,16384,16384,
                           16384,16384,0,0,0,0,16384,16384])
        try check(mic, [0,0,-16384,-16384,-16384,-16384, -16384,-16384,-16384,-16384,0,0,
                        -16384,-16384,-16384,-16384,-16384,-16384,-16384,-16384])
        let muted = folder.appendingPathComponent("muted")
        try fm.createDirectory(at: muted, withIntermediateDirectories: false)
        let oneVoice = try Tracks(muted.appendingPathComponent("audio.wav").path, separate: true)
        let segment = [Frame](repeating: Frame(0.5, 0), count: rate)
        let both = [Frame](repeating: Frame(0.5, 0.5), count: rate)
        var reports: [String] = []
        for episode in 1...2 {
            if episode == 2 {
                try oneVoice.append(both[...])
                _ = oneVoice.meter(paused: false) { reports.append($0) }
            }
            for second in 1...31 {
                try oneVoice.append(segment[...])
                _ = oneVoice.meter(paused: false) { reports.append($0) }
                guard reports.count == (second < 30 ? episode - 1 : episode) else { throw Failure.format }
            }
        }
        try oneVoice.close()
        guard reports.allSatisfy({ $0.contains("마이크") }) else { throw Failure.format }

        let partial = try Tracks(folder.appendingPathComponent("partial.wav").path, separate: false)
        let packet = [Float](repeating: 0.5, count: 160)
        for otherArrived in [false, true] {
            var overlap = Mixer()
            try overlap.put(packet, from: 0, at: 0, into: partial)
            if otherArrived { try overlap.put(packet, from: 1, at: 0, into: partial) }
            do {
                try overlap.put(packet, from: 0, at: 156, into: partial)
                throw Failure.format
            } catch Failure.gap {}
        }
        try mixer.put([0.5], from: 1, at: 0, into: partial)
        do { try mixer.drain(into: partial); throw Failure.format } catch Failure.gap {}
        try partial.close()
        try checkResampling(16000, channels: 1)
        try checkResampling(44100, channels: 2)
        try checkResampling(48000, channels: 1)
    }
}
