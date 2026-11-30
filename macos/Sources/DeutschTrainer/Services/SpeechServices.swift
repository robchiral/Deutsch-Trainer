import Foundation
import AVFoundation
import Speech

/// Native German text-to-speech via AVSpeechSynthesizer.
@MainActor
final class SpeechSpeaker: NSObject, ObservableObject, AVSpeechSynthesizerDelegate {
    private var _synth: AVSpeechSynthesizer?
    private var cachedGermanVoice: AVSpeechSynthesisVoice?
    private var resolvedVoice = false
    @Published private(set) var isSpeaking = false
    @Published var speechRate: Double = 1.0
    var lastSpoken: String = ""

    private func synthesizer() -> AVSpeechSynthesizer {
        if let s = _synth { return s }
        let s = AVSpeechSynthesizer()
        s.delegate = self
        _synth = s
        return s
    }

    func speak(_ text: String) {
        let cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return }
        lastSpoken = cleaned
        let synth = synthesizer()
        if synth.isSpeaking || synth.isPaused {
            synth.stopSpeaking(at: .immediate)
        }
        let utterance = AVSpeechUtterance(string: cleaned)
        utterance.voice = bestGermanVoice()
        // Map app setting (0.8 / 1.0 / 1.2) around AVSpeechUtteranceDefaultSpeechRate (~0.5).
        let base = Double(AVSpeechUtteranceDefaultSpeechRate)
        let scaled = base * (0.94 * max(0.6, min(1.4, speechRate)))
        utterance.rate = Float(max(Double(AVSpeechUtteranceMinimumSpeechRate), min(Double(AVSpeechUtteranceMaximumSpeechRate), scaled)))
        isSpeaking = true
        synth.speak(utterance)
    }

    func stop() {
        if let synth = _synth, synth.isSpeaking || synth.isPaused {
            synth.stopSpeaking(at: .immediate)
        }
        isSpeaking = false
    }

    private func bestGermanVoice() -> AVSpeechSynthesisVoice? {
        if resolvedVoice { return cachedGermanVoice }
        resolvedVoice = true
        let voices = AVSpeechSynthesisVoice.speechVoices().filter { $0.language.hasPrefix("de") }
        let deDE = voices.filter { $0.language == "de-DE" }
        let pool = deDE.isEmpty ? voices : deDE
        if let premium = pool.first(where: { $0.quality == .premium }) {
            cachedGermanVoice = premium
        } else if let enhanced = pool.first(where: { $0.quality == .enhanced }) {
            cachedGermanVoice = enhanced
        } else {
            cachedGermanVoice = pool.first ?? AVSpeechSynthesisVoice(language: "de-DE")
        }
        return cachedGermanVoice
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        Task { @MainActor in self.isSpeaking = false }
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        Task { @MainActor in self.isSpeaking = false }
    }
}

/// Native German speech recognition from the microphone using Apple's Speech framework.
/// Uses a fresh AVAudioEngine per session and keeps state on the MainActor so route changes
/// and start/stop races cannot leave stale audio taps.
@MainActor
final class DictationService: ObservableObject {
    @Published private(set) var activeTargetID: String?
    @Published private(set) var isStopping = false

    private var engine: AVAudioEngine?
    private var configObserver: NSObjectProtocol?
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var task: SFSpeechRecognitionTask?
    private var stopTimer: DispatchWorkItem?
    private var sessionID: UInt64 = 0
    private var lastText = ""
    private var baseText = ""
    private var onUpdate: ((String) -> Void)?
    private var onError: ((String) -> Void)?

    var isRecording: Bool { activeTargetID != nil && !isStopping }

    func toggle(targetID: String, currentText: String, onUpdate: @escaping (String) -> Void, onError: @escaping (String) -> Void) {
        if activeTargetID == targetID {
            stop()
            return
        }
        start(targetID: targetID, currentText: currentText, onUpdate: onUpdate, onError: onError)
    }

    func start(targetID: String, currentText: String, onUpdate: @escaping (String) -> Void, onError: @escaping (String) -> Void) {
        cancel()
        let id = sessionID
        self.activeTargetID = targetID
        self.isStopping = false
        let trimmed = currentText.trimmingCharacters(in: .whitespacesAndNewlines)
        self.baseText = trimmed.isEmpty ? "" : "\(trimmed) "
        self.onUpdate = onUpdate
        self.onError = onError

        SFSpeechRecognizer.requestAuthorization { [weak self] status in
            Task { @MainActor [weak self] in
                guard let self, self.sessionID == id else { return }
                guard status == .authorized else {
                    self.fail("Spracherkennung nicht erlaubt – Systemeinstellungen → Datenschutz → Spracherkennung.")
                    return
                }
                AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                    Task { @MainActor [weak self] in
                        guard let self, self.sessionID == id else { return }
                        guard granted else {
                            self.fail("Kein Zugriff aufs Mikrofon – Systemeinstellungen → Datenschutz → Mikrofon.")
                            return
                        }
                        self.begin(id: id)
                    }
                }
            }
        }
    }

    private func begin(id: UInt64) {
        guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: "de-DE")), recognizer.isAvailable else {
            fail("Spracherkennung für Deutsch ist gerade nicht verfügbar.")
            return
        }
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            fail("Kein aktives Mikrofon gefunden – bitte Audioeingabe prüfen.")
            return
        }

        let request = SFSpeechAudioBufferRecognitionRequest()
        request.shouldReportPartialResults = true
        request.addsPunctuation = true
        request.taskHint = .dictation

        let tapBlock: AVAudioNodeTapBlock = { buffer, _ in
            request.append(buffer)
        }
        input.installTap(onBus: 0, bufferSize: 1024, format: nil, block: tapBlock)

        engine.prepare()
        do {
            try engine.start()
        } catch {
            input.removeTap(onBus: 0)
            engine.reset()
            fail("Mikrofon konnte nicht starten: \(error.localizedDescription)")
            return
        }

        self.engine = engine
        self.request = request
        self.lastText = ""
        self.isStopping = false
        self.configObserver = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange,
            object: engine,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.sessionID == id, !self.isStopping else { return }
                if self.engine?.isRunning == false { self.stop() }
            }
        }

        task = recognizer.recognitionTask(with: request) { [weak self] result, error in
            Task { @MainActor [weak self] in
                self?.handle(id: id, result: result, error: error)
            }
        }
    }

    private func handle(id: UInt64, result: SFSpeechRecognitionResult?, error: Error?) {
        guard sessionID == id else { return }
        if let result {
            let text = result.bestTranscription.formattedString
            if !text.isEmpty { lastText = text }
            let out = text.isEmpty ? lastText : text
            if !out.isEmpty {
                onUpdate?(baseText + out)
            }
            if result.isFinal {
                finish()
            }
            return
        }
        if let error {
            let ns = error as NSError
            let benignAfterStop = isStopping && (!lastText.isEmpty || [203, 216, 1110].contains(ns.code))
            if benignAfterStop {
                if !lastText.isEmpty { onUpdate?(baseText + lastText) }
                finish()
            } else {
                fail("Spracherkennung: \(error.localizedDescription)")
            }
        }
    }

    func stop() {
        guard !isStopping else { return }
        if engine == nil && task == nil && request == nil {
            finish()
            return
        }
        isStopping = true
        teardownAudio()
        request?.endAudio()
        request = nil
        let id = sessionID
        let timeout = DispatchWorkItem { [weak self] in
            Task { @MainActor [weak self] in
                guard let self, self.sessionID == id else { return }
                if !self.lastText.isEmpty { self.onUpdate?(self.baseText + self.lastText) }
                self.finish()
            }
        }
        stopTimer = timeout
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5, execute: timeout)
    }

    func cancel() {
        sessionID &+= 1
        cleanup()
    }

    private func finish() {
        sessionID &+= 1
        cleanup()
    }

    private func fail(_ message: String) {
        let err = onError
        sessionID &+= 1
        cleanup()
        err?(message)
    }

    private func teardownAudio() {
        if let obs = configObserver {
            NotificationCenter.default.removeObserver(obs)
            configObserver = nil
        }
        if let engine {
            engine.inputNode.removeTap(onBus: 0)
            if engine.isRunning { engine.stop() }
            engine.reset()
            self.engine = nil
        }
    }

    private func cleanup() {
        stopTimer?.cancel()
        stopTimer = nil
        isStopping = false
        activeTargetID = nil
        teardownAudio()
        request?.endAudio()
        request = nil
        task?.cancel()
        task = nil
        lastText = ""
        baseText = ""
        onUpdate = nil
        onError = nil
    }
}
