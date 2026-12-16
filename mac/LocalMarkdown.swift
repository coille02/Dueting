import Foundation
import CryptoKit

/// Session-owned Markdown snapshots. Only transcript fields and the user's notes
/// are rendered, never preferences, service URLs, access tokens or audio.
enum LocalMarkdown {
    private static let names = [
        ("final", "전사문.md"), ("a", "원문-A.md"), ("b", "원문-B.md"), ("minutes", "회의록.md")
    ]

    private static func clean(_ value: Any?) -> String {
        (value as? String ?? "")
            .replacingOccurrences(of: #"\r\n?|[\u2028\u2029]"#, with: "\n", options: .regularExpression)
            .replacingOccurrences(of: "\t", with: " ")
            .replacingOccurrences(of: #"[\x00-\x09\x0b-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]"#, with: "", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    // Keep titles and transcript data literal, matching ui/documents.js.
    private static func literal(_ text: String) -> String {
        text.replacingOccurrences(of: #"[\\`*_<\[~|]"#, with: #"\\$0"#, options: .regularExpression)
            .replacingOccurrences(of: #"(?m)^([^\S\n]*)([#>+-])"#, with: #"$1\\$2"#, options: .regularExpression)
            .replacingOccurrences(of: #"(?m)^([^\S\n]*[0-9]+)([.)])(?=[^\S\n])"#, with: #"$1\\$2"#, options: .regularExpression)
    }

    static func document(_ doc: Object, kind: String) -> Data? {
        let rawTitle = clean(doc["title"]).replacingOccurrences(of: "\n+", with: " ", options: .regularExpression)
        let title = literal(rawTitle.isEmpty ? "회의 기록" : rawTitle)
        if kind == "minutes" {
            guard let body = doc["minutes"] as? String, !clean(body).isEmpty else { return nil }
            let text = "# 회의록 · " + title + "\n\n" + body + (body.hasSuffix("\n") ? "" : "\n")
            return Data(text.utf8)
        }
        guard ["final", "a", "b"].contains(kind), let rows = doc["rows"] as? [Object], !rows.isEmpty else { return nil }
        let selected = kind == "final"
        let field = selected ? "text" : kind
        var blocks = ["# " + title + (selected ? "" : " · 전사 원문 " + kind.uppercased())]
        var hasText = false
        for row in rows {
            let body = clean(row[field])
            if !body.isEmpty { hasText = true }
            let status = row["status"] as? String ?? ""
            let flag = selected && !["manual", "match"].contains(status) ? " · 재확인" : ""
            let seconds = (row["start"] as? NSNumber)?.doubleValue ?? 0
            let safe = seconds.isFinite && seconds >= 0 && seconds < 9e12 ? seconds : 0
            let timestamp = DocumentExport.clock(safe, subtitle: false)
            blocks.append("**" + timestamp + flag + "**  \n" + (body.isEmpty ? "[인식 결과 없음]" : literal(body)))
        }
        guard selected || hasText else { return nil }
        return Data((blocks.joined(separator: "\n\n") + "\n").utf8)
    }

    private static func requireType(_ url: URL, _ type: FileAttributeType) throws {
        let attrs = try FileManager.default.attributesOfItem(atPath: url.path)
        guard (attrs[.type] as? FileAttributeType) == type else { throw CocoaError(.fileWriteInvalidFileName) }
    }

    private static func fingerprint(_ file: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: file)
        defer { try? handle.close() }
        var hash = SHA256()
        while let chunk = try handle.read(upToCount: 65536), !chunk.isEmpty { hash.update(data: chunk) }
        return Data(hash.finalize()).base64EncodedString()
    }

    static func sync(_ doc: Object, in folder: URL) throws {
        let fm = FileManager.default
        try requireType(folder, .typeDirectory)
        let output = folder.appendingPathComponent("Markdown", isDirectory: true)
        if !fm.fileExists(atPath: output.path) {
            try fm.createDirectory(at: output, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        }
        try requireType(output, .typeDirectory)
        let manifest = output.appendingPathComponent(".dueting-hashes.json")
        var saved = [String: String]()
        if fm.fileExists(atPath: manifest.path) {
            try requireType(manifest, .typeRegular)
            let handle = try FileHandle(forReadingFrom: manifest)
            defer { try? handle.close() }
            if let data = try handle.read(upToCount: 4096) {
                saved = (try? JSONDecoder().decode([String: String].self, from: data)) ?? [:]
            }
        }
        var next = saved
        for (kind, name) in names {
            let file = output.appendingPathComponent(name)
            let present = fm.fileExists(atPath: file.path)
            if present { try requireType(file, .typeRegular) }
            guard let data = document(doc, kind: kind) else {
                // Keep prior results out of the current file set if a new run
                // no longer contains that source. Never remove external edits.
                if let previous = saved[name], present, try fingerprint(file) == previous {
                    let archive = file.deletingPathExtension().lastPathComponent + "-이전-" + UUID().uuidString + ".md"
                    try fm.moveItem(at: file, to: output.appendingPathComponent(archive))
                }
                next.removeValue(forKey: name)
                continue
            }
            let digest = Data(SHA256.hash(data: data)).base64EncodedString()
            if present && saved[name] == digest { continue }
            if present {
                let current = try fingerprint(file)
                if current == digest { next[name] = digest; continue }
                if current != saved[name] {
                    let backup = file.deletingPathExtension().lastPathComponent + "-외부편집-" + UUID().uuidString + ".md"
                    try fm.copyItem(at: file, to: output.appendingPathComponent(backup))
                }
            }
            try data.write(to: file, options: .atomic)
            next[name] = digest
        }
        if next != saved {
            try JSONEncoder().encode(next).write(to: manifest, options: .atomic)
        }
    }
}
