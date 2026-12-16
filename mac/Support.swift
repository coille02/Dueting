import Darwin
import AppKit
import Foundation
import Security

typealias Object = [String: Any]

enum Locations {
    static let files = FileManager.default
    static let support = files.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support/Dueting", isDirectory: true)
    static let sessions = support.appendingPathComponent("Sessions", isDirectory: true)
    static let python = support.appendingPathComponent("venv/bin/python3")
    static let resources = Bundle.main.resourceURL!
    static func directory(_ id: String) -> URL? {
        guard let uuid = UUID(uuidString: id), uuid.uuidString == id else { return nil }
        return sessions.appendingPathComponent(id, isDirectory: true)
    }
    static func read(_ id: String) -> Object? {
        guard let dir = directory(id),
              let bytes = try? Data(contentsOf: dir.appendingPathComponent("session.json")),
              let obj = (try? JSONSerialization.jsonObject(with: bytes)) as? Object,
              obj["id"] as? String == id else { return nil }
        return obj
    }
    static func recent() -> [Object] {
        let ids = (try? files.contentsOfDirectory(atPath: sessions.path)) ?? []
        let items: [Object] = ids.compactMap { id in
            guard let session = read(id) else { return nil }
            return session.filter { ["id", "title", "duration", "created", "state"].contains($0.key) }
        }
        return items.sorted { ($0["created"] as? Double ?? 0) > ($1["created"] as? Double ?? 0) }
    }
    static func save(_ obj: Object) throws {
        guard let id = obj["id"] as? String, let dir = directory(id) else { throw CocoaError(.fileWriteInvalidFileName) }
        try files.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let bytes = try JSONSerialization.data(withJSONObject: obj)
        try bytes.write(to: dir.appendingPathComponent("session.json"), options: .atomic)
    }
}

enum Credentials {
    static var baseURL = ""
    private static var query: Object { [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: "local.dueting.mac",
        kSecAttrAccount as String: baseURL
    ] }
    static var environment: String {
        guard !baseURL.isEmpty, baseURL == ProcessInfo.processInfo.environment["DUETING_BASE_URL"] else { return "" }
        return ProcessInfo.processInfo.environment["DUETING_API_KEY"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    }
    static var source: String {
        guard !baseURL.isEmpty else { return "" }
        if !environment.isEmpty { return "환경 변수" }
        var q = query
        q[kSecReturnAttributes as String] = true
        var result: CFTypeRef?
        return SecItemCopyMatching(q as CFDictionary, &result) == errSecSuccess ? "키체인" : ""
    }
    static func read() -> String? {
        if !environment.isEmpty { return environment }
        var q = query
        q[kSecReturnData as String] = true
        var result: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &result) == errSecSuccess, let data = result as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }
    static func store(_ value: String) -> Bool {
        let fields: Object = [kSecValueData as String: Data(value.utf8)]
        let status = SecItemUpdate(query as CFDictionary, fields as CFDictionary)
        if status == errSecItemNotFound {
            var add = query
            add[kSecValueData as String] = Data(value.utf8)
            return SecItemAdd(add as CFDictionary, nil) == errSecSuccess
        }
        return status == errSecSuccess
    }
    static func remove() -> Bool {
        let rc = SecItemDelete(query as CFDictionary)
        return rc == errSecSuccess || rc == errSecItemNotFound
    }
}

/// A single request over anonymous pipes. No localhost listener, secret argument or shell.
final class Worker: @unchecked Sendable {
    let name: String
    let process = Process()
    var cancelled = false
    var finished = false
    init(_ name: String) { self.name = name }

    func launch(_ request: Object, event: @escaping (Object) -> Void, ended: @escaping () -> Void) throws {
        let input = Pipe(), output = Pipe()
        let data = try JSONSerialization.data(withJSONObject: request)
        process.executableURL = Locations.python
        process.arguments = ["-B", "-s", "-u", Locations.resources.appendingPathComponent("engine/worker.py").path]
        var env = ProcessInfo.processInfo.environment
        for key in Array(env.keys) where key.hasSuffix("_API_KEY") || ["DUETING_BASE_URL", "PYTHONPATH", "PYTHONHOME", "PYTHONSTARTUP", "PYTHONINSPECT"].contains(key) { env.removeValue(forKey: key) }
        env["PYTHONUTF8"] = "1"
        env["HF_HUB_DISABLE_TELEMETRY"] = "1"
        env["HF_HUB_DISABLE_IMPLICIT_TOKEN"] = "1"
        env["TOKENIZERS_PARALLELISM"] = "false"
        process.environment = env
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        try process.run()
        DispatchQueue.global(qos: .userInitiated).async { [self] in
            let write = input.fileHandleForWriting
            do { try write.write(contentsOf: data) } catch { /* worker closed early */ }
            try? write.close()
            let read = output.fileHandleForReading
            var buffer = Data()
            while true {
                let chunk = read.availableData
                if chunk.isEmpty { break }
                buffer.append(chunk)
                while let index = buffer.firstIndex(of: 10) {
                    let line = buffer.prefix(upTo: index)
                    if let json = (try? JSONSerialization.jsonObject(with: line)) as? Object {
                        DispatchQueue.main.async { event(json) }
                    }
                    buffer.removeSubrange(...index)
                }
            }
            process.waitUntilExit()
            DispatchQueue.main.async { ended() }
        }
    }
    func cancel() {
        cancelled = true
        if process.isRunning { process.terminate() }
        // Native Metal calls may delay a Python signal handler.
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [self] in
            if process.isRunning { Darwin.kill(process.processIdentifier, SIGKILL) }
        }
    }
}

enum DocumentExport {
    static func clock(_ seconds: Double, subtitle: Bool) -> String {
        let m = max(0, Int((seconds * 1000).rounded()))
        let hhmmss = String(format: "%02d:%02d:%02d", m / 3600000, (m / 60000) % 60, (m / 1000) % 60)
        return subtitle ? hhmmss + String(format: ",%03d", m % 1000) : hhmmss
    }
    static func data(_ doc: Object, _ format: String) throws -> Data {
        if format == "json" { return try JSONSerialization.data(withJSONObject: doc, options: [.prettyPrinted, .sortedKeys]) }
        let rows = doc["rows"] as? [Object] ?? []
        var lines = [String]()
        if format == "md" { lines.append("# " + (doc["title"] as? String ?? "회의 기록")) }
        for row in rows {
            let start = row["start"] as? Double ?? 0, end = row["end"] as? Double ?? 0
            let txt = (row["text"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let body = txt.isEmpty ? "[인식 결과 없음]" : txt
            if format == "srt" {
                let range = clock(start, subtitle: true) + " --> " + clock(end, subtitle: true)
                lines.append("\(lines.count + 1)\n\(range)\n" + body.components(separatedBy: .newlines).joined(separator: " "))
            } else if format == "md" {
                let status = row["status"] as? String ?? ""
                let flag = ["manual", "match"].contains(status) ? "" : " · 재확인"
                lines.append("**" + clock(start, subtitle: false) + flag + "**  \n" + body)
            } else {
                lines.append(body)
            }
        }
        return Data((lines.joined(separator: format == "txt" ? "\n" : "\n\n") + "\n").utf8)
    }
}
