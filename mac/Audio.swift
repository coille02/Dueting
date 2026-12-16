import Foundation
import AVFoundation

/// UI-owned on the main thread. AVFoundation delegates and permission callbacks
/// re-enter on the main queue and discard events from superseded sessions.
final class AudioController: NSObject, AVAudioRecorderDelegate, AVAudioPlayerDelegate, @unchecked Sendable {
    var emit: (([String: Any]) -> Void)?
    var recording: Bool { permissionRequest != nil || recorder != nil }

    private var permissionRequest: UUID?
    private var recorder: AVAudioRecorder?
    private var paused = false
    private var recordTimer: Timer?
    private var player: AVAudioPlayer?
    private var playEnd: TimeInterval = 0
    private var playTimer: Timer?
    private var closed = false

    func start(to url: URL) {
        guard !closed, !recording else { return }
        stopPlaying()
        let request = UUID()
        permissionRequest = request
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized:
            begin(url, request: request, allowed: true)
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] allowed in
                DispatchQueue.main.async {
                    self?.begin(url, request: request, allowed: allowed)
                }
            }
        default:
            begin(url, request: request, allowed: false)
        }
    }

    private func begin(_ url: URL, request: UUID, allowed: Bool) {
        guard permissionRequest == request, !closed else { return }
        permissionRequest = nil
        guard allowed else {
            recordFailure("시스템 설정 → 개인정보 보호 및 보안 → 마이크에서 앱의 접근을 허용해 주세요.")
            return
        }
        guard url.isFileURL, !FileManager.default.fileExists(atPath: url.path) else {
            recordFailure("새 녹음 파일을 만들 수 없습니다. 저장 위치를 확인해 주세요.")
            return
        }
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatMPEG4AAC,
            AVSampleRateKey: 44_100.0,
            AVNumberOfChannelsKey: 1,
            AVEncoderBitRateKey: 96_000
        ]
        do {
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(),
                                                    withIntermediateDirectories: true,
                                                    attributes: [.posixPermissions: 0o700])
            let input = try AVAudioRecorder(url: url, settings: settings)
            recorder = input
            input.delegate = self
            input.isMeteringEnabled = true
            guard input.prepareToRecord(), input.record() else {
                recordFailure("녹음을 시작하지 못했습니다. 마이크 연결과 저장 공간을 확인해 주세요.")
                return
            }
            paused = false
            let timer = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in
                self?.sendMeter()
            }
            recordTimer = timer
            RunLoop.main.add(timer, forMode: .common)
            sendMeter()
        } catch {
            recordFailure("녹음 장치 또는 저장 폴더를 열 수 없습니다. 마이크와 폴더 권한을 확인해 주세요.")
        }
    }

    private func sendMeter() {
        guard let input = recorder else { return }
        var level = 0.0
        if !paused {
            input.updateMeters()
            let power = Double(input.averagePower(forChannel: 0))
            if power.isFinite { level = min(1, max(0, (power + 55) / 55)) }
        }
        emit?(["type": "recording", "seconds": max(0, input.currentTime),
               "level": level, "paused": paused])
    }

    func togglePause() {
        guard let input = recorder else { return }
        if paused {
            guard input.record() else {
                recordFailure("녹음을 재개할 수 없습니다. 마이크 연결을 확인해 주세요. 기존 녹음 파일은 유지됩니다.")
                return
            }
        } else {
            input.pause()
        }
        paused.toggle()
        sendMeter()
    }

    func stopRecording() {
        if permissionRequest != nil {
            permissionRequest = nil
            recordFailure("마이크 권한 요청 중 녹음을 취소했습니다.")
            return
        }
        guard let input = recorder else { return }
        let url = input.url
        releaseRecorder()
        // stop() finalizes the AAC container. Read its actual duration because
        // currentTime can reset after stop, and wall time includes pauses.
        guard let file = try? AVAudioFile(forReading: url),
              file.length > 0, file.fileFormat.sampleRate > 0 else {
            recordFailure("녹음된 소리를 읽지 못했습니다. 마이크와 남은 저장 공간을 확인해 주세요.")
            return
        }
        emit?(["type": "recorded", "seconds": Double(file.length) / file.fileFormat.sampleRate])
    }

    private func releaseRecorder() {
        recordTimer?.invalidate()
        recordTimer = nil
        recorder?.delegate = nil
        recorder?.stop()
        recorder = nil
        paused = false
    }

    private func recordFailure(_ message: String) {
        releaseRecorder()
        emit?(["type": "recordError", "message": message])
    }

    func audioRecorderDidFinishRecording(_ sender: AVAudioRecorder, successfully flag: Bool) {
        DispatchQueue.main.async { [weak self] in
            guard let self, sender === self.recorder else { return }
            if flag { self.stopRecording() }
            else { self.recordFailure("녹음이 중단되었습니다. 마이크 연결과 남은 저장 공간을 확인해 주세요.") }
        }
    }

    func audioRecorderEncodeErrorDidOccur(_ sender: AVAudioRecorder, error: Error?) {
        DispatchQueue.main.async { [weak self] in
            guard let self, sender === self.recorder else { return }
            self.recordFailure("녹음 저장 중 오류가 발생했습니다. 남은 저장 공간을 확인해 주세요.")
        }
    }

    func play(_ url: URL, start: Double, end: Double?) {
        guard !closed else { return }
        guard !recording else {
            emit?(["type": "playError", "message": "녹음을 마친 뒤 재생해 주세요."])
            return
        }
        stopPlaying()
        guard url.isFileURL, let output = try? AVAudioPlayer(contentsOf: url),
              output.duration.isFinite, output.duration > 0 else {
            emit?(["type": "playError", "message": "음성 파일을 열 수 없습니다. 파일 위치와 형식을 확인해 주세요."])
            return
        }
        let from = max(0, start)
        let to = min(end ?? output.duration, output.duration)
        guard start.isFinite, (end ?? to).isFinite, from < to else {
            emit?(["type": "playError", "message": "재생할 구간을 다시 선택해 주세요."])
            return
        }
        output.delegate = self
        output.currentTime = from
        guard output.play() else {
            emit?(["type": "playError", "message": "재생을 시작할 수 없습니다. 오디오 출력 장치를 확인해 주세요."])
            return
        }
        player = output
        playEnd = to
        let timer = Timer(timeInterval: 0.05, repeats: true) { [weak self] _ in
            guard let self, let current = self.player else { return }
            let time = current.currentTime
            if time >= self.playEnd {
                self.finishPlaying(at: self.playEnd)
            } else {
                self.emit?(["type": "playback", "seconds": max(0, time), "playing": true])
            }
        }
        playTimer = timer
        RunLoop.main.add(timer, forMode: .common)
        emit?(["type": "playback", "seconds": from, "playing": true])
    }

    func stopPlaying() {
        guard let output = player else { return }
        finishPlaying(at: min(playEnd, max(0, output.currentTime)))
    }

    private func finishPlaying(at time: Double) {
        playTimer?.invalidate()
        playTimer = nil
        player?.delegate = nil
        player?.stop()
        player = nil
        emit?(["type": "playback", "seconds": time, "playing": false])
    }

    func audioPlayerDidFinishPlaying(_ sender: AVAudioPlayer, successfully flag: Bool) {
        DispatchQueue.main.async { [weak self] in
            guard let self, sender === self.player else { return }
            if flag { self.finishPlaying(at: self.playEnd) }
            else { self.playFailure() }
        }
    }

    func audioPlayerDecodeErrorDidOccur(_ sender: AVAudioPlayer, error: Error?) {
        DispatchQueue.main.async { [weak self] in
            guard let self, sender === self.player else { return }
            self.playFailure()
        }
    }

    private func playFailure() {
        stopPlaying()
        emit?(["type": "playError", "message": "음성 파일을 재생하는 중 오류가 발생했습니다."])
    }

    func shutdown() {
        closed = true
        permissionRequest = nil
        emit = nil
        stopPlaying()
        releaseRecorder()
    }
}
