import Foundation
import AppKit

/// Manages the bundled Rust API server (`deutsch-server`) while the Mac app is open.
/// Data lives in `~/Library/Application Support/Deutsch Trainer` by default (overridable via `DEUTSCH_DB_PATH`).
@MainActor
final class BackendManager: ObservableObject {
    enum State: Equatable {
        case starting
        case ready(URL)
        case failed(String)
    }

    @Published private(set) var state: State = .starting
    var onReady: ((URL) -> Void)?
    private var process: Process?
    private var portFileURL: URL?

    var baseURL: URL? {
        if case .ready(let url) = state { return url }
        return nil
    }

    static var appSupportDir: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support")
        return base.appendingPathComponent("Deutsch Trainer", isDirectory: true)
    }

    static var defaultDatabaseURL: URL {
        if let override = ProcessInfo.processInfo.environment["DEUTSCH_DB_PATH"], !override.isEmpty {
            return URL(fileURLWithPath: override)
        }
        return appSupportDir.appendingPathComponent("deutsch.db")
    }

    static var logsDirectoryURL: URL {
        let base = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library")
        return base.appendingPathComponent("Logs/Deutsch Trainer", isDirectory: true)
    }

    static var backupsDirectoryURL: URL {
        defaultDatabaseURL.deletingLastPathComponent().appendingPathComponent("backups", isDirectory: true)
    }

    func start() {
        state = .starting

        // Allow connecting to an already-running dev server via DEUTSCH_API_URL (for testing).
        if let external = ProcessInfo.processInfo.environment["DEUTSCH_API_URL"],
           let url = URL(string: external) {
            Task {
                if await Self.waitUntilHealthy(url: url, process: nil) {
                    self.onReady?(url)
                    self.state = .ready(url)
                } else {
                    self.state = .failed("Externer Server unter \(external) antwortet nicht.")
                }
            }
            return
        }

        let fm = FileManager.default
        let dbURL = Self.defaultDatabaseURL
        let dataDir = dbURL.deletingLastPathComponent()
        try? fm.createDirectory(at: dataDir, withIntermediateDirectories: true)

        guard let serverBinary = resolveServerBinary() else {
            state = .failed("Server-Programm „deutsch-server“ wurde nicht gefunden. Bitte ./scripts/make-app.sh ausführen.")
            return
        }
        guard let (bankDir, formsDir) = resolveDataDirectories() else {
            state = .failed("Übungsdaten (data/uebungen, data/formen) wurden nicht gefunden.")
            return
        }

        let logsDir = Self.logsDirectoryURL
        try? fm.createDirectory(at: logsDir, withIntermediateDirectories: true)
        let logFile = logsDir.appendingPathComponent("app.log")
        if let attrs = try? fm.attributesOfItem(atPath: logFile.path),
           let size = attrs[.size] as? UInt64, size > 2 * 1024 * 1024 {
            try? Data().write(to: logFile)
        }
        if !fm.fileExists(atPath: logFile.path) {
            fm.createFile(atPath: logFile.path, contents: nil)
        }
        let logHandle = try? FileHandle(forWritingTo: logFile)
        logHandle?.seekToEndOfFile()

        let portFile = FileManager.default.temporaryDirectory
            .appendingPathComponent("deutsch-trainer-port-\(ProcessInfo.processInfo.processIdentifier)-\(UUID().uuidString).txt")
        try? fm.removeItem(at: portFile)
        self.portFileURL = portFile

        let proc = Process()
        proc.executableURL = serverBinary
        proc.currentDirectoryURL = dataDir
        var env = ProcessInfo.processInfo.environment
        env["DB_PATH"] = dbURL.path
        env["BANK_DIR"] = bankDir.path
        env["FORMS_DIR"] = formsDir.path
        env["PORT"] = env["DEUTSCH_PORT"] ?? "3000"
        env["DEUTSCH_PORT_FALLBACK"] = "1"
        env["DEUTSCH_PORT_FILE"] = portFile.path
        env["DEUTSCH_EXIT_WITH_PARENT"] = "1"
        proc.environment = env
        proc.standardOutput = logHandle
        proc.standardError = logHandle

        do {
            try proc.run()
        } catch {
            state = .failed("Start des lokalen Servers fehlgeschlagen: \(error.localizedDescription)")
            return
        }
        self.process = proc

        Task {
            guard let port = await Self.waitForPortFile(portFile, process: proc) else {
                let msg = proc.isRunning
                    ? "Der lokale Server antwortet nicht. Details in \(logFile.path)."
                    : "Der lokale Server wurde unerwartet beendet (Code \(proc.terminationStatus)). Details in \(logFile.path)."
                self.state = .failed(msg)
                return
            }
            let url = URL(string: "http://127.0.0.1:\(port)")!
            if await Self.waitUntilHealthy(url: url, process: proc) {
                self.onReady?(url)
                self.state = .ready(url)
            } else {
                self.state = .failed("Der lokale Server ist nicht erreichbar. Details in \(logFile.path).")
            }
        }
    }

    func stop() {
        if let portFileURL {
            try? FileManager.default.removeItem(at: portFileURL)
            self.portFileURL = nil
        }
        guard let proc = process else { return }
        process = nil
        guard proc.isRunning else { return }
        proc.terminate()
        let deadline = Date().addingTimeInterval(3.0)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.05)
        }
        if proc.isRunning {
            kill(proc.processIdentifier, SIGKILL)
        }
    }

    private func resolveServerBinary() -> URL? {
        let fm = FileManager.default
        if let envBin = ProcessInfo.processInfo.environment["DEUTSCH_SERVER_BIN"],
           fm.isExecutableFile(atPath: envBin) {
            return URL(fileURLWithPath: envBin)
        }
        if let execDir = Bundle.main.executableURL?.deletingLastPathComponent() {
            let bundled = execDir.appendingPathComponent("deutsch-server")
            if fm.isExecutableFile(atPath: bundled.path) { return bundled }
        }
        // Development fallback when launched from SwiftPM build dir inside the repo.
        let candidates = [
            URL(fileURLWithPath: fm.currentDirectoryPath).appendingPathComponent("target/release/deutsch"),
            URL(fileURLWithPath: fm.currentDirectoryPath).appendingPathComponent("target/debug/deutsch"),
        ]
        return candidates.first { fm.isExecutableFile(atPath: $0.path) }
    }

    private func resolveDataDirectories() -> (URL, URL)? {
        let fm = FileManager.default
        var roots: [URL] = []
        if let envData = ProcessInfo.processInfo.environment["DEUTSCH_DATA_DIR"] {
            roots.append(URL(fileURLWithPath: envData))
        }
        if let res = Bundle.main.resourceURL {
            roots.append(res.appendingPathComponent("data"))
        }
        roots.append(URL(fileURLWithPath: fm.currentDirectoryPath).appendingPathComponent("data"))

        for root in roots {
            let bank = root.appendingPathComponent("uebungen")
            let forms = root.appendingPathComponent("formen")
            if fm.fileExists(atPath: bank.path) && fm.fileExists(atPath: forms.path) {
                return (bank, forms)
            }
        }
        return nil
    }

    private static func waitForPortFile(_ file: URL, process: Process) async -> Int? {
        for _ in 0..<480 {
            if !process.isRunning { return nil }
            if let text = try? String(contentsOf: file, encoding: .utf8),
               let port = Int(text.trimmingCharacters(in: .whitespacesAndNewlines)),
               port > 0 {
                return port
            }
            try? await Task.sleep(nanoseconds: 25_000_000)
        }
        return nil
    }

    private static func waitUntilHealthy(url: URL, process: Process?) async -> Bool {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.urlCache = nil
        cfg.connectionProxyDictionary = [:]
        cfg.waitsForConnectivity = false
        let session = URLSession(configuration: cfg)
        defer { session.invalidateAndCancel() }
        let healthURL = url.appendingPathComponent("api/health")
        var req = URLRequest(url: healthURL)
        req.timeoutInterval = 1.5
        for _ in 0..<400 {
            if let process, !process.isRunning { return false }
            if let (_, resp) = try? await session.data(for: req),
               let http = resp as? HTTPURLResponse, http.statusCode == 200 {
                return true
            }
            try? await Task.sleep(nanoseconds: 30_000_000)
        }
        return false
    }
}
