import AppKit
import Foundation
import Security
import UniformTypeIdentifiers

extension Worker {
    var isRemoteWrite: Bool { ["jiraCreate", "n8nCreate", "n8nSetup"].contains(name) }
}

// These settings never enter LLM preferences, meeting exports, or an ASR request.
struct JiraSettings {
    var values = UserDefaults.standard.dictionary(forKey: "publishing") as? [String: String] ?? [:]
    subscript(_ id: String) -> String {
        get { values[id] ?? "" }
        set { values[id] = newValue }
    }
    var enabled: Bool { ["direct", "n8n"].contains(self["mode"]) }
    var relay: Bool { self["mode"] == "n8n" }
    var pat: Credentials { Credentials(self["baseURL"], service: "local.dueting.mac.jira") }
    func hook(_ route: String) -> Credentials {
        Credentials(self["n8nURL"] + "/webhook/" + route, service: "local.dueting.mac.webhook")
    }
    var display: Object {
        var result: Object = values
        result.removeValue(forKey: "route")
        result["target"] = target
        result["hasToken"] = !pat.source.isEmpty
        result["hasHook"] = !self["route"].isEmpty && !hook(self["route"]).source.isEmpty
        return result
    }
    var target: String {
        let via = relay ? "\n경유 서버  " + self["n8nURL"] : ""
        return self["baseURL"] + "  ·  " + self["project"] + "  ·  " + self["issueType"] + via
    }
    func save() { UserDefaults.standard.set(values, forKey: "publishing") }
    static func valid(_ s: String, _ pattern: String) -> Bool {
        s.range(of: "\\A(?:" + pattern + ")\\z", options: .regularExpression) != nil
    }
    static func address(_ url: String) -> Bool {
        guard url.count <= 2048,
              valid(url, #"https://(?:[A-Za-z0-9.\-]+|\[[0-9A-Fa-f:]+\])(?::[0-9]{1,5})?(?:/[a-zA-Z0-9._~-]+)*"#),
              let parts = URLComponents(string: url), let host = parts.host, !host.isEmpty,
              (1...65535).contains(parts.port ?? 443) else { return false }
        let path = parts.path.lowercased() + "/"
        return !["/./", "/../", "/rest/api/", "/api/v1/", "/webhook/", "/webhook-test/"].contains(where: { path.contains($0) })
    }
}

extension DuetingApp {
    private func secret(_ title: String, _ message: String, _ button: String, limit: Int = 4096) -> String? {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        let box = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 345, height: 26))
        alert.accessoryView = box
        alert.addButton(withTitle: button)
        alert.addButton(withTitle: "취소")
        alert.window.initialFirstResponder = box
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        let value = box.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        box.stringValue = ""
        guard value.utf8.count <= limit, JiraSettings.valid(value, "[!-~]+") else {
            notice("공백 없이 인증 값만 입력하세요.", true); return nil
        }
        return value
    }

    private func configureJira(_ m: Object) {
        guard let form = m["settings"] as? [String: String],
              let mode = form["mode"], ["off","direct","n8n"].contains(mode) else { return }
        var next = jira
        next["mode"] = mode
        next["quick"] = "0"
        if next.enabled {
            for field in ["baseURL", "project", "issueType", "n8nURL", "jiraCredentialId"] {
                if !next.relay && ["n8nURL", "jiraCredentialId"].contains(field) { continue }
                var value = (form[field] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                if field.hasSuffix("URL") && value.hasSuffix("/") { value.removeLast() }
                next[field] = value
            }
            guard JiraSettings.address(next["baseURL"]), !next.relay || JiraSettings.address(next["n8nURL"]) else {
                notice("서버의 HTTPS 기본 주소를 입력하세요. API 경로나 인증 정보는 제외하세요.", true); return
            }
            guard JiraSettings.valid(next["project"], "[a-zA-Z][a-zA-Z0-9_]{0,254}"),
                  !next["issueType"].isEmpty, next["issueType"].count <= 255,
                  next["issueType"].rangeOfCharacter(from: .controlCharacters) == nil,
                  !next["issueType"].hasPrefix("=") else {
                notice("프로젝트 키와 이슈 유형 이름 또는 숫자 ID를 확인하세요.", true); return
            }
            next["project"] = next["project"].uppercased()
            if next.relay && !next["jiraCredentialId"].isEmpty &&
                !JiraSettings.valid(next["jiraCredentialId"], "[a-zA-Z0-9_-]{1,64}") {
                notice("n8n의 Jira 인증 정보 ID를 확인하세요.", true); return
            }
            let changed = ["project","baseURL","issueType","n8nURL","jiraCredentialId"].contains { next[$0] != jira[$0] }
            if next["baseURL"] != jira["baseURL"] || next["n8nURL"] != jira["n8nURL"] { next["caFile"] = "" }
            if form["quick"] == "1" {
                guard (jira["quick"] == "1" && !changed && jira["mode"] == mode) ||
                      confirm("바로 등록 버튼을 사용할까요?", next.target + "\n\n문서에서 ‘바로 등록’을 누르면 별도 미리보기와 확인 없이 선택한 내용으로 이슈를 만듭니다. 녹음과 AI 작업만으로는 등록되지 않습니다.", "사용") else {
                    preferences(); return
                }
                next["quick"] = "1"
            }
            if changed && !jira["route"].isEmpty {
                guard unlinkHook() else { return }
                next["route"] = ""; next["workflowId"] = ""
            }
        }
        jira = next
        jira.save()
        preferences()
        send(["type": "jiraConfigured", "posted": postedKey])
        notice(jira.enabled ? "Jira 설정을 이 Mac에 저장했습니다." : "Jira 전송을 껐습니다.")
    }

    private func unlinkHook() -> Bool {
        guard !jira["route"].isEmpty,
              confirm("현재 워크플로우 연결을 해제할까요?", "이 Mac의 웹훅 키를 삭제합니다. n8n 워크플로우와 인증 정보는 남으므로 n8n에서 직접 정리하세요.\n\n" + jira.target, "연결 해제") else { return false }
        guard jira.hook(jira["route"]).remove() else { notice("웹훅 키를 지우지 못했습니다.", true); return false }
        jira["route"] = ""; jira["workflowId"] = ""; jira.save()
        preferences()
        return true
    }

    private func jiraRequest(_ job: String) -> Object {
        var request: Object = ["job": job]
        for k in ["baseURL","project","issueType","caFile"] { request[k] = jira[k] }
        if jira.relay { request["n8nURL"] = jira["n8nURL"] }
        return request
    }

    private func setupRelay() {
        guard jira.relay, jira["route"].isEmpty else { return }
        var request = jiraRequest("n8nSetup")
        let id = jira["jiraCredentialId"]
        let method = id.isEmpty ?
            "등록한 Jira 토큰을 위 n8n 서버로 보내 별도 인증 정보로 저장합니다. 승인된 서버인지 확인하세요." :
            "n8n에 등록된 HTTP Header Auth 인증 정보 " + id + "을 사용합니다."
        if id.isEmpty {
            guard let token = jira.pat.read(), !token.isEmpty else { notice("Jira 토큰을 먼저 등록하세요.", true); return }
            request["token"] = token
        } else { request["jiraCredentialId"] = id }
        guard let key = secret("n8n API 키로 워크플로우 생성", jira.target + "\n\n" + method +
            "\n\n웹훅 인증 정보와 이슈 생성 워크플로우를 만들고 활성화합니다. 회의 내용은 보내지 않습니다. n8n API 키는 이번 설정에만 사용합니다.", "생성 및 활성화", limit: 16384) else { return }
        let route = "dueting-" + UUID().uuidString.lowercased().replacingOccurrences(of: "-", with: "")
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, 32, &bytes) == errSecSuccess else { notice("웹훅 키 생성 실패", true); return }
        let hookKey = bytes.map { String(format: "%02x", $0) }.joined()
        guard jira.hook(route).store(hookKey) else { notice("웹훅 키를 키체인에 보관할 수 없습니다.", true); return }
        pendingRoute = route
        request["apiKey"] = key
        request["route"] = route
        request["hookKey"] = hookKey
        launchJob("n8nSetup", request)
    }

    // Keep a local receipt separate from session.json and all exported documents.
    var postedKey: String {
        guard jira.enabled, let dir = folder,
              let bytes = try? Data(contentsOf: dir.appendingPathComponent(".jira.json")),
              let item = try? JSONDecoder().decode([String: String].self, from: bytes),
              item["url"] == jira["baseURL"], let key = item["key"],
              JiraSettings.valid(key, jira["project"] + "-[1-9][0-9]{0,18}") else { return "" }
        return key
    }
    private func publish(_ m: Object, checking: Bool) {
        guard jira.enabled else { notice("설정에서 Jira 연동을 켜세요.", true); return }
        let name = (jira.relay ? "n8n" : "jira") + (checking ? "Check" : "Create")
        var request = jiraRequest(name)
        if checking {
            guard confirm("프로젝트와 유형을 조회할까요?", jira.target + "\n\n회의 내용은 보내지 않고 이슈도 만들지 않습니다.", "연결 확인") else { return }
        } else {
            guard let id = m["id"] as? String, id == current["id"] as? String, !rows.isEmpty,
                  m["target"] as? String == jira.target,
                  let title = m["summary"] as? String, !title.isEmpty, title.utf16.count <= 255,
                  let body = m["description"] as? String, !body.isEmpty else {
                notice("기록, 전송 대상 또는 제목을 확인하고 미리보기를 다시 여세요.", true); return
            }
            guard Date().timeIntervalSince(lastSubmit) > 2 else { return }
            let duplicate = postedKey
            guard let dir = folder else { return }
            let pending = dir.appendingPathComponent(".jira-pending")
            let unresolved = Locations.files.fileExists(atPath: pending.path)
            let quick = m["quick"] as? Bool == true && jira["quick"] == "1" && duplicate.isEmpty && !unresolved
            if !quick {
                let question = unresolved ? "이전 등록 결과가 불확실합니다. 중복 여부를 확인하셨나요?" : duplicate.isEmpty ? "Jira에 새 이슈를 등록할까요?" : duplicate + " 이슈가 있습니다. 하나 더 만들까요?"
                guard confirm(question, jira.target + "\n\n" + title + "\nJira 마크업 " + String(body.count) + "자\n\n제목과 본문을 프로젝트에 게시합니다. 열람 범위와 민감한 내용을 확인하세요.", "새 이슈 등록") else { return }
            }
            request["summary"] = title
            request["description"] = body
        }
        if jira.relay {
            let route = jira["route"]
            guard !route.isEmpty, let secret = jira.hook(route).read() else { notice("먼저 n8n 워크플로우를 설정하세요.", true); return }
            request["route"] = route
            request["hookKey"] = secret
        } else {
            guard let token = jira.pat.read(), !token.isEmpty else { notice("Jira 토큰을 등록하세요.", true); return }
            request["token"] = token
        }
        if !checking {
            guard let dir = folder else { return }
            do { try Data().write(to: dir.appendingPathComponent(".jira-pending"), options: .atomic) }
            catch { notice("등록 상태를 저장할 수 없습니다. 디스크를 확인하세요.", true); return }
            lastSubmit = Date()
        }
        launchJob(name, request)
    }

    func jiraResult(_ job: String, _ msg: Object) {
        switch job {
        case "n8nSetup":
            guard let route = pendingRoute, let id = msg["workflowId"] as? String else { return }
            pendingRoute = nil
            jira["route"] = route
            jira["workflowId"] = id
            jira.save()
            preferences()
            if msg["activated"] as? Bool == true { notice("워크플로우를 생성했습니다. 연결 확인을 실행하세요.") }
            else { notice("워크플로우 " + id + "의 활성화를 확인하지 못했습니다. n8n에서 게시 후 연결을 확인하세요.", true) }
        case "jiraCheck", "n8nCheck":
            notice("프로젝트 " + jira["project"] + " · " + (msg["issueType"] as? String ?? "") + " 유형을 확인했습니다.")
        default:
            guard let key = msg["key"] as? String, let dir = folder,
                  JiraSettings.valid(key, jira["project"] + "-[1-9][0-9]{0,18}") else { return }
            let item = ["url": jira["baseURL"], "key": key]
            do {
                try JSONEncoder().encode(item).write(to: dir.appendingPathComponent(".jira.json"), options: .atomic)
                try? Locations.files.removeItem(at: dir.appendingPathComponent(".jira-pending"))
            }
            catch { notice(key + " 등록 완료. 로컬에 이슈 번호를 저장하지 못했습니다.", true) }
            send(["type": "published", "key": key])
        }
    }

    private func draftMinutes(_ job: String, _ m: Object) {
        guard !llm.baseURL.isEmpty, let key = llm.read(), !key.isEmpty,
              let model = opts["model"], !model.isEmpty else { notice("사내 LLM 주소, 키와 모델을 먼저 설정하세요.", true); return }
        let draft = job == "minutesDraft"
        let source = draft ? "선택된 전사문 전체" : "현재 작성 중인 회의록"
        guard confirm(draft ? "회의록 초안을 작성할까요?" : "사내 AI로 회의록을 수정할까요?",
                      source + "와 수정 요청을 보냅니다. 결과는 편집기에만 표시됩니다.\n\n" + llm.baseURL + "\n" + model, "텍스트 보내기") else { return }
        var request: Object = ["job":job, "key":key, "opts":modelOptions,
                               "instruction":m["instruction"] as? String ?? ""]
        if draft { request["lines"] = rows.compactMap { $0["text"] as? String } }
        else { request["minutes"] = m["value"] as? String ?? "" }
        launchJob(job, request)
    }

    func documentsAction(_ action: String, _ m: Object) {
        let value = m["value"] as? String ?? ""
        switch action {
        case "jiraSettings": configureJira(m)
        case "jiraCA":
            let p = NSOpenPanel()
            p.allowedContentTypes = [UTType(filenameExtension: "pem") ?? .data]
            p.canChooseDirectories = false
            p.canChooseFiles = true
            if p.runModal() == .OK, let path = p.url?.path { jira["caFile"] = path; jira.save(); preferences() }
        case "jiraClearCA": jira["caFile"] = ""; jira.save(); preferences()
        case "jiraToken":
            guard jira.enabled, let token = secret("Jira 개인 액세스 토큰 저장", "이 주소의 토큰을 macOS 키체인에 저장합니다. Bearer 접두사는 제외하세요.\n\n" + jira["baseURL"], "저장") else { return }
            if jira.pat.store(token) { preferences(); notice("Jira 토큰을 키체인에 저장했습니다.") }
            else { notice("Jira 토큰을 저장하지 못했습니다.", true) }
        case "jiraForget":
            if confirm("이 Mac에서 Jira 토큰을 삭제할까요?", "n8n에 저장한 인증 정보에는 영향이 없습니다.\n" + jira["baseURL"], "삭제") {
                if !jira.pat.remove() { notice("토큰을 지우지 못했습니다.", true) }
                preferences()
            }
        case "n8nSetup": setupRelay()
        case "n8nForget": _ = unlinkHook()
        case "jiraCheck": publish(m, checking: true)
        case "publish": publish(m, checking: false)
        case "openIssue":
            if !postedKey.isEmpty, JiraSettings.address(jira["baseURL"]),
               let url = URL(string: jira["baseURL"] + "/browse/" + postedKey) { NSWorkspace.shared.open(url) }
        default:
            guard !rows.isEmpty, let id = m["id"] as? String, id == current["id"] as? String else { return }
            switch action {
            case "minutesDraft", "minutesRevise": draftMinutes(action, m)
            case "saveMinutes":
                guard !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, value.utf8.count <= 1024 * 1024 else {
                    notice("회의록은 1MB 이하로 작성하세요.", true); return
                }
                current["minutes"] = value
                if persist(markdown: true) { send(["type":"minutesSaved","id":id,"minutes":value]) }
            case "openMarkdown":
                guard let dir = folder, syncMarkdown() else { return }
                NSWorkspace.shared.open(dir.appendingPathComponent("Markdown"))
            case "wikiCopy":
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(value, forType: .string)
                notice("Jira 마크업을 복사했습니다.")
            default: break
            }
        }
    }
}
