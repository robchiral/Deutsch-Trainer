import Foundation

struct APIError: LocalizedError {
    let message: String
    let statusCode: Int?

    var errorDescription: String? { message }

    var isAIUnavailable: Bool {
        message.hasPrefix("Kein Modell hat geantwortet")
            || message.hasPrefix("Kein nutzbares Modell")
            || message.hasPrefix("Alle Modelle pausieren gerade")
    }
}

/// Async JSON HTTP client talking to the local Rust API server on 127.0.0.1.
/// Runs URLSession transfers and JSON encoding/decoding off the main thread so large
/// responses never stall SwiftUI rendering.
final class APIClient: @unchecked Sendable {
    private let lock = NSLock()
    private var _baseURL: URL?
    private var _onCountsMaybeChanged: (@MainActor () -> Void)?

    var baseURL: URL? {
        get { lock.withLock { _baseURL } }
        set { lock.withLock { _baseURL = newValue } }
    }

    var onCountsMaybeChanged: (@MainActor () -> Void)? {
        get { lock.withLock { _onCountsMaybeChanged } }
        set { lock.withLock { _onCountsMaybeChanged = newValue } }
    }

    private let session: URLSession

    init() {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 120
        cfg.timeoutIntervalForResource = 180
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        cfg.urlCache = nil
        cfg.httpCookieStorage = nil
        cfg.httpShouldSetCookies = false
        // Bypass macOS PAC/system proxy checks for local 127.0.0.1 calls.
        cfg.connectionProxyDictionary = [:]
        cfg.waitsForConnectivity = false
        cfg.httpMaximumConnectionsPerHost = 12
        self.session = URLSession(configuration: cfg)
    }

    private static let countChangingPrefixes = [
        "/api/drill/rate", "/api/drill/undo",
        "/api/forms/answer", "/api/forms/override", "/api/forms/undo", "/api/forms/rate",
        "/api/bank/answer", "/api/bank/undo", "/api/vocab", "/api/reset", "/api/settings", "/api/extra-new",
        "/api/write",
    ]

    private func shouldRefreshCounts(method: String, path: String) -> Bool {
        guard method != "GET" else { return false }
        if path == "/api/write" { return true }
        if path.hasPrefix("/api/cards/") && (path.hasSuffix("/prioritize") || path.hasSuffix("/suspend")) {
            return true
        }
        return Self.countChangingPrefixes.contains { prefix in
            if prefix == "/api/write" { return path == "/api/write" }
            return path.hasPrefix(prefix)
        }
    }

    func get<T: Decodable>(_ path: String) async throws -> T {
        try await request(path, method: "GET", bodyData: nil)
    }

    func post<T: Decodable, Body: Encodable>(_ path: String, body: Body) async throws -> T {
        let data = try JSONEncoder().encode(body)
        return try await request(path, method: "POST", bodyData: data)
    }

    func post<T: Decodable>(_ path: String) async throws -> T {
        let data = Data("{}".utf8)
        return try await request(path, method: "POST", bodyData: data)
    }

    func postJSONObject<T: Decodable>(_ path: String, object: [String: Any]) async throws -> T {
        let data = try JSONSerialization.data(withJSONObject: object)
        return try await request(path, method: "POST", bodyData: data)
    }

    func put<T: Decodable, Body: Encodable>(_ path: String, body: Body) async throws -> T {
        let data = try JSONEncoder().encode(body)
        return try await request(path, method: "PUT", bodyData: data)
    }

    func delete<T: Decodable>(_ path: String) async throws -> T {
        try await request(path, method: "DELETE", bodyData: nil)
    }

    func postRaw<T: Decodable>(_ path: String, data: Data, contentType: String = "application/octet-stream") async throws -> T {
        try await request(path, method: "POST", bodyData: data, contentType: contentType)
    }

    private func request<T: Decodable>(_ path: String, method: String, bodyData: Data?, contentType: String = "application/json") async throws -> T {
        guard let baseURL = self.baseURL else {
            throw APIError(message: "Der lokale Server ist noch nicht bereit.", statusCode: nil)
        }
        guard let url = URL(string: path, relativeTo: baseURL) else {
            throw APIError(message: "Ungültige Anfrage-URL: \(path)", statusCode: nil)
        }
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let bodyData {
            req.httpBody = bodyData
            req.setValue(contentType, forHTTPHeaderField: "Content-Type")
        }
        let (data, response): (Data, URLResponse)
        do {
            (data, response) = try await session.data(for: req)
        } catch {
            throw APIError(message: "Verbindung zum lokalen Server fehlgeschlagen: \(error.localizedDescription)", statusCode: nil)
        }
        guard let http = response as? HTTPURLResponse else {
            throw APIError(message: "Ungültige Serverantwort", statusCode: nil)
        }
        if !(200...299).contains(http.statusCode) {
            if let errObj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let msg = errObj["error"] as? String, !msg.isEmpty {
                throw APIError(message: msg, statusCode: http.statusCode)
            }
            throw APIError(message: "HTTP \(http.statusCode)", statusCode: http.statusCode)
        }
        if shouldRefreshCounts(method: method, path: path), let cb = self.onCountsMaybeChanged {
            Task { @MainActor in cb() }
        }
        do {
            return try JSONDecoder().decode(T.self, from: data)
        } catch {
            throw APIError(message: "Antwort konnte nicht gelesen werden (\(path)): \(error.localizedDescription)", statusCode: http.statusCode)
        }
    }
}

struct OKResponse: Decodable {
    let ok: Bool?
}
