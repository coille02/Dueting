// From the repository root on macOS:
// xcrun swiftc -swift-version 5 mac/Support.swift mac/LocalMarkdown.swift tests/LocalMarkdownTest.swift -o /tmp/dueting-md-test && /tmp/dueting-md-test
import Foundation

@main
enum LocalMarkdownTest {
    static func main() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try fm.createDirectory(at: root, withIntermediateDirectories: false)
        defer { try? fm.removeItem(at: root) }
        let dir = root.appendingPathComponent("Markdown", isDirectory: true)
        let transcript = dir.appendingPathComponent("전사문.md")
        let originalA = dir.appendingPathComponent("원문-A.md")
        let originalB = dir.appendingPathComponent("원문-B.md")
        let notes = dir.appendingPathComponent("회의록.md")
        let rows: [Object] = [
            ["start": 1.25, "a": "원문 하나", "b": "", "text": "수정 문장", "status": "manual"],
            ["start": 3599.9999, "a": "", "b": "일정", "text": "예정", "status": "suggested"]
        ]
        var doc: Object = ["title": "운영 회의", "rows": rows, "state": "partial"]
        try LocalMarkdown.sync(doc, in: root)
        let initial = try String(contentsOf: transcript, encoding: .utf8)
        precondition(initial == "# 운영 회의\n\n**00:00:01**  \n수정 문장\n\n**01:00:00 · 재확인**  \n예정\n")
        let a = try String(contentsOf: originalA, encoding: .utf8)
        let b = try String(contentsOf: originalB, encoding: .utf8)
        precondition(a.contains("원문 하나") && !a.contains("일정") && !a.contains("수정 문장"))
        precondition(b.contains("일정") && !b.contains("원문 하나") && !b.contains("재확인"))
        precondition(!fm.fileExists(atPath: notes.path))

        let external = "맥에서 따로 편집한 내용"
        try external.write(to: transcript, atomically: true, encoding: .utf8)
        doc["minutes"] = "## 안건\n- 확인\n"
        try LocalMarkdown.sync(doc, in: root)
        let existing = try String(contentsOf: transcript, encoding: .utf8)
        let markdown = try String(contentsOf: notes, encoding: .utf8)
        precondition(existing == external)
        precondition(markdown == "# 회의록 · 운영 회의\n\n## 안건\n- 확인\n")
        doc["title"] = "[회의](url)"
        try LocalMarkdown.sync(doc, in: root)
        try LocalMarkdown.sync(doc, in: root)
        let revised = try String(contentsOf: transcript, encoding: .utf8)
        precondition(revised.hasPrefix("# \\[회의](url)"))
        let copies = try fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
            .filter { $0.lastPathComponent.contains("-외부편집-") }
        precondition(copies.count == 1)
        let recovered = try String(contentsOf: copies[0], encoding: .utf8)
        precondition(recovered == external)

        let sibling = root.appendingPathComponent("sibling.txt")
        try external.write(to: sibling, atomically: true, encoding: .utf8)
        try fm.removeItem(at: transcript)
        try fm.createSymbolicLink(at: transcript, withDestinationURL: sibling)
        doc["title"] = "또 다른 제목"
        do {
            try LocalMarkdown.sync(doc, in: root)
            preconditionFailure("Symbolic link was accepted")
        } catch {
            let untouched = try String(contentsOf: sibling, encoding: .utf8)
            precondition(untouched == external)
        }
        print("Local Markdown checks passed")
    }
}
