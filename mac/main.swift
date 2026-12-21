import AppKit
import WebKit
import Foundation
import UniformTypeIdentifiers
import Darwin

final class DuetingApp: NSObject, NSApplicationDelegate, NSWindowDelegate, WKScriptMessageHandler, WKNavigationDelegate {
    var window: NSWindow!
    var web: WKWebView!
    let audio = AudioController()
    var current: Object = [:]
    var opts: [String: String] = [
        "language": "ko", "quality": "high", "models": "", "caFile": "", "baseURL": "",
        "model": "DeepSeek-V4.1-Flash-NVFP4", "glossary": ""
    ]
    var ready: [String: Bool] = [:]
    var worker: Worker?
    var checkpoint = false
    var quitting = false
    var lastImport: URL?
    var jira = JiraSettings()
    var llm: Credentials { Credentials(opts["baseURL"] ?? "") }
    var pendingRoute: String?
    var lastSubmit = Date.distantPast
    var folder: URL? { Locations.directory(current["id"] as? String ?? "") }
    var rows: [Object] { current["rows"] as? [Object] ?? [] }
    let ui = Locations.resources.appendingPathComponent("ui", isDirectory: true)
    var page: URL { ui.appendingPathComponent("index.html") }

    func applicationDidFinishLaunching(_ notification: Notification) {
        if let saved = UserDefaults.standard.dictionary(forKey: "options") as? [String: String] {
            for (k, v) in saved where opts[k] != nil { opts[k] = v }
        }
        if let url = ProcessInfo.processInfo.environment["DUETING_BASE_URL"], !url.isEmpty { opts["baseURL"] = url }
        selectProfile()
        do {
            try Locations.files.createDirectory(at: Locations.sessions, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        } catch {
            let alert = NSAlert()
            alert.messageText = "사용자 라이브러리에 녹음 폴더를 만들 수 없습니다."
            alert.runModal()
            NSApp.terminate(nil)
            return
        }
        let menu = NSMenu()
        let main = NSMenu()
        main.addItem(withTitle: "Dueting 종료", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let appItem = NSMenuItem()
        appItem.submenu = main
        menu.addItem(appItem)
        let edit = NSMenu(title: "편집")
        for (title, action, key) in [("실행 취소","undo:","z"), ("다시 실행","redo:","Z"),
                                     ("잘라내기","cut:","x"), ("복사","copy:","c"),
                                     ("붙여넣기","paste:","v"), ("전체 선택","selectAll:","a")] {
            edit.addItem(withTitle: title, action: NSSelectorFromString(action), keyEquivalent: key)
        }
        let editItem = NSMenuItem(title: "편집", action: nil, keyEquivalent: "")
        editItem.submenu = edit
        menu.addItem(editItem)
        NSApp.mainMenu = menu
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.userContentController.add(self, name: "native")
        web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = self
        let frame = NSScreen.main?.visibleFrame.size ?? NSSize(width: 1200, height: 800)
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: min(1180, frame.width - 48), height: min(798, frame.height - 66)),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        window.title = "Dueting"
        window.contentMinSize = NSSize(width: 920, height: 575)
        window.contentView = web
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()
        window.setFrameAutosaveName("DuetingMain")
        audio.emit = { [weak self] event in self?.audioEvent(event) }
        web.loadFileURL(page, allowingReadAccessTo: ui)
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        let valid = action.request.url?.standardizedFileURL == page.standardizedFileURL && action.targetFrame?.isMainFrame == true
        decisionHandler(valid ? .allow : .cancel)
    }
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        webView.loadFileURL(page, allowingReadAccessTo: ui)
    }
    func windowShouldClose(_ sender: NSWindow) -> Bool { NSApp.terminate(nil); return false }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if let task = worker, task.isRemoteWrite {
            notice("전송 결과를 확인한 다음 종료하세요. 중복 등록을 방지하기 위해 응답을 기다립니다.", true)
            return .terminateCancel
        }
        if audio.recording || worker != nil {
            if !confirm("진행 중인 작업을 멈추고 종료할까요?", "녹음 중인 소리는 파일로 저장됩니다. 진행 중인 전사는 마지막으로 저장한 구간까지만 남을 수 있습니다.", "종료") {
                return .terminateCancel
            }
            if audio.recording {
                audio.shutdown()
                if let dir = folder, Locations.files.fileExists(atPath: dir.appendingPathComponent("mic.m4a").path) {
                    current["state"] = "raw"
                    persist()
                }
            }
            if let task = worker {
                quitting = true
                task.cancel()
                return .terminateLater
            }
        }
        audio.shutdown()
        return .terminateNow
    }

    func send(_ body: Object) {
        guard let data = try? JSONSerialization.data(withJSONObject: body),
              let text = String(data: data, encoding: .utf8) else { return }
        web.evaluateJavaScript("window.receive(" + text + ")", completionHandler: nil)
    }
    func notice(_ message: String, _ error: Bool = false) {
        send(["type": error ? "warning" : "notice", "message": message])
    }
    func confirm(_ title: String, _ text: String, _ button: String) -> Bool {
        let a = NSAlert()
        a.messageText = title
        a.informativeText = text
        a.addButton(withTitle: button)
        a.addButton(withTitle: "취소")
        return a.runModal() == .alertFirstButtonReturn
    }
    func state() {
        send(["type": "state", "session": current, "history": Locations.recent(), "posted": postedKey])
    }
    func preferences() {
        send(["type": "prefs", "opts": opts, "keySource": llm.source, "ready": ready, "jira": jira.display])
    }
    func optionsChanged(_ check: Bool) {
        UserDefaults.standard.set(opts, forKey: "options")
        if check { ready = [:] }
        preferences()
        if check { run("status") }
    }
    @discardableResult func persist(markdown: Bool = false) -> Bool {
        do { try Locations.save(current) }
        catch { notice("저장에 실패했습니다. 남은 디스크 공간을 확인하고 결과를 내보내세요.", true); return false }
        return !markdown || syncMarkdown()
    }
    @discardableResult func syncMarkdown() -> Bool {
        guard let dir = folder, !rows.isEmpty else { return true }
        do { try LocalMarkdown.sync(current, in: dir); return true }
        catch { notice("기록은 보관했지만 Markdown 파일 갱신에 실패했습니다. 저장 폴더를 확인하세요.", true); return false }
    }
    func begin(_ title: String) -> Bool {
        audio.stopPlaying()
        lastImport = nil
        current = ["id": UUID().uuidString, "title": title, "created": Date().timeIntervalSince1970,
                   "duration": 0, "rows": [Object](), "peaks": [Double](), "state": "raw"]
        guard let dir = folder else { return false }
        do {
            try Locations.files.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            return true
        } catch { current = [:]; notice("녹음 폴더를 만들 수 없습니다.", true); return false }
    }
    func openMedia() {
        let p = NSOpenPanel()
        p.allowedContentTypes = ["mp3","m4a","wav","mp4","mov","aac","flac","ogg","opus","aiff","webm","caf","mkv","wma"].compactMap { UTType(filenameExtension: $0) }
        p.canChooseDirectories = false
        p.prompt = "가져오기"
        guard p.runModal() == .OK, let url = p.url, begin(url.deletingPathExtension().lastPathComponent) else { return }
        lastImport = url
        run("import", source: url)
    }
    func audioEvent(_ event: Object) {
        switch event["type"] as? String {
        case "recorded":
            current["duration"] = event["seconds"]
            persist()
            send(event)
            if let dir = folder { run("import", source: dir.appendingPathComponent("mic.m4a")) }
        case "recordError":
            send(event)
            if let dir = folder, Locations.files.fileExists(atPath: dir.appendingPathComponent("mic.m4a").path) {
                persist()
            } else { current = [:] }
            state()
        default: send(event)
        }
    }
    func selectPath(_ directory: Bool) {
        let p = NSOpenPanel()
        p.canChooseDirectories = directory
        p.canChooseFiles = !directory
        p.prompt = "선택"
        p.message = directory ? "두 모델의 하위 폴더가 들어 있는 상위 폴더를 선택하세요." : "추가 신뢰할 사내 CA 인증서 파일(PEM)을 선택하세요."
        guard p.runModal() == .OK, let url = p.url else { return }
        opts[directory ? "models" : "caFile"] = url.path
        optionsChanged(directory)
    }
    func requestKey() {
        guard !llm.baseURL.isEmpty else { notice("먼저 HTTPS 기본 URL을 입력하세요.", true); return }
        let alert = NSAlert()
        alert.messageText = "사내 API 키 저장"
        alert.informativeText = "다음 주소에서만 사용할 키를 macOS 키체인에 저장합니다. 같은 주소에 등록된 키가 있으면 교체합니다.\n\n\(llm.baseURL)"
        let box = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 345, height: 26))
        box.placeholderString = "API Key"
        alert.accessoryView = box
        alert.addButton(withTitle: "저장")
        alert.addButton(withTitle: "취소")
        alert.window.initialFirstResponder = box
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        let value = box.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        box.stringValue = ""
        guard !value.isEmpty, llm.store(value) else { notice("키를 저장하지 못했습니다. 키체인 접근 권한을 확인하세요.", true); return }
        preferences()
        notice("키체인에 저장했습니다.")
    }

    func run(_ name: String, source: URL? = nil) {
        guard worker == nil, !audio.recording else { return }
        var request: Object = ["job": name, "opts": opts]
        if let source { request["source"] = source.path }
        if name == "import" || name == "transcribe" {
            guard let dir = folder else { return }
            request["wav"] = dir.appendingPathComponent("audio.wav").path
        }
        if name == "transcribe" {
            if !rows.isEmpty && !confirm("전사를 다시 실행할까요?", "성공하면 이전 결과와 직접 수정한 문장을 새 전사문으로 교체합니다. 보관할 내용은 먼저 내보내세요.", "다시 전사") { return }
            checkpoint = rows.isEmpty
        }
        if name == "review" || name == "ping" {
            guard activeModels.contains(opts["model"] ?? "") else { notice("설정에서 사내 모델을 추가하세요.", true); return }
            let destination = llm.baseURL
            guard !destination.isEmpty else { notice("설정에서 HTTPS 기본 URL을 입력하세요.", true); return }
            if name == "ping" && !confirm("연결을 테스트할까요?", "다음 주소에 API 키와 테스트 문장만 보냅니다.\n\n\(destination)", "연결 테스트") { return }
            if name == "review" {
                guard !rows.isEmpty else { return }
                let model = opts["model"] ?? ""
                guard confirm("사내 모델에 대조를 요청할까요?", "직접 확정하지 않은 불일치 구간의 두 후보와 용어집을 \(destination)의 \(model)에 보냅니다. 녹음 파일은 보내지 않습니다. 사내 전송이 허용된 내용인지 확인하세요.", "텍스트 보내기") else { return }
                request["rows"] = rows
            }
            guard let key = llm.read(), !key.isEmpty else {
                notice("설정에서 사내 API 키를 등록하세요.", true); return
            }
            request["key"] = key
        }
        launchJob(name, request)
    }
    func launchJob(_ name: String, _ request: Object) {
        guard worker == nil, !audio.recording else { return }
        audio.stopPlaying()
        let task = Worker(name)
        worker = task
        send(["type": "busy", "job": name])
        do {
            try task.launch(request, event: { [weak self, weak task] msg in
                guard let self, let task, self.worker === task, !task.cancelled else { return }
                self.progress(task, msg)
            }, ended: { [weak self, weak task] in
                guard let self, let task, self.worker === task else { return }
                self.ended(task)
            })
        } catch {
            notice("앱 전용 Python을 시작하지 못했습니다. Install.command를 다시 실행하세요.", true)
            task.finished = true
            ended(task)
        }
    }
    func progress(_ task: Worker, _ msg: Object) {
        switch msg["type"] as? String {
        case "progress", "warning": send(msg)
        case "error": task.finished = true; send(msg)
        case "partial":
            if checkpoint, let partial = msg["rows"] as? [Object] {
                current["rows"] = partial
                current["quality"] = opts["quality"]
                current["language"] = opts["language"]
                current["state"] = "partial"
                persist()
                send(["type": "count", "total": partial.count])
            }
        case "result":
            task.finished = true
            switch task.name {
            case "prepare", "status":
                ready = msg["ready"] as? [String: Bool] ?? [:]
                preferences()
                if task.name == "prepare" { notice("두 모델이 준비되었습니다.") }
            case "minutesDraft", "minutesRevise":
                if let draft = msg["minutes"] as? String {
                    send(["type": "draft", "id": current["id"] as? String ?? "", "minutes": draft])
                }
            case "jiraCheck", "jiraCreate", "n8nCheck", "n8nCreate", "n8nSetup":
                jiraResult(task.name, msg)
            case "modelsFetch": send(["type":"modelList","ids": msg["models"] as? [String] ?? []])
            case "ping": notice("선택한 사내 모델의 연결과 응답 형식을 확인했습니다.")
            case "import":
                lastImport = nil
                current["duration"] = msg["duration"]
                current["peaks"] = msg["peaks"]
                current["state"] = "ready"
                persist()
            case "transcribe", "review":
                if msg["keptPrevious"] as? Bool == true { return }
                current["rows"] = msg["rows"]
                current.removeValue(forKey: "reviewModel")
                if task.name == "transcribe" {
                    current["quality"] = opts["quality"]
                    current["language"] = opts["language"]
                    current["state"] = "done"
                    current.removeValue(forKey: "reviewModel")
                } else if rows.contains(where: { $0["status"] as? String == "suggested" }) {
                    current["reviewModel"] = opts["model"]
                } else { notice("새 추천이 없습니다. 확인이 필요한 구간은 직접 들어 보세요.") }
                persist(markdown: true)
            default: break
            }
        default: break
        }
    }
    func ended(_ task: Worker) {
        worker = nil
        if task.name == "n8nSetup", let route = pendingRoute {
            _ = jira.hook(route).remove()
            pendingRoute = nil
        }
        if task.name == "transcribe", checkpoint, current["state"] as? String == "partial" {
            persist(markdown: true)
        }
        if task.isRemoteWrite && !task.finished {
            notice("응답을 받지 못했습니다. 다시 등록하기 전에 Jira 또는 n8n에서 결과를 확인하세요.", true)
        } else if task.cancelled { notice("작업을 중단했습니다.") }
        else if !task.finished { notice("작업이 중단되었습니다. 여유 메모리와 설치 상태를 확인하세요.", true) }
        if task.name == "import", lastImport != nil {
            // An unsuccessful external import owns no original recording.
            if let dir = folder {
                let tempAudio = dir.appendingPathComponent("audio.wav")
                if Locations.files.fileExists(atPath: tempAudio.path) { try? Locations.files.removeItem(at: tempAudio) }
                if (try? Locations.files.contentsOfDirectory(atPath: dir.path))?.isEmpty == true {
                    try? Locations.files.removeItem(at: dir)
                }
            }
            current = [:]
            lastImport = nil
        }
        if ["import", "transcribe", "review"].contains(task.name) { state() }
        send(["type": "busy", "job": ""])
        if quitting { NSApp.reply(toApplicationShouldTerminate: true); return }
        if task.name == "prepare" { run("status") }
    }

    func exportFile(_ format: String) {
        guard ["txt", "md", "json", "srt"].contains(format), !rows.isEmpty else { return }
        let panel = NSSavePanel()
        let title = current["title"] as? String ?? "회의 기록"
        panel.nameFieldStringValue = title.replacingOccurrences(of: "/", with: "-") + "." + format
        if let type = UTType(filenameExtension: format) { panel.allowedContentTypes = [type] }
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            try DocumentExport.data(current, format).write(to: url, options: .atomic)
            notice("전사문을 내보냈습니다.")
        } catch { notice("파일을 저장하지 못했습니다.", true) }
    }
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame, message.webView === web,
              message.frameInfo.request.url?.standardizedFileURL == page.standardizedFileURL,
              let m = message.body as? Object, let action = m["action"] as? String else { return }
        let value = m["value"] as? String ?? ""
        if action == "boot" {
            state(); preferences()
            if let job = worker?.name { send(["type": "busy", "job": job]) }
            else if !audio.recording { run("status") }
            return
        }
        if action == "cancel" { if worker?.isRemoteWrite == false { worker?.cancel() }; return }
        if worker != nil { return }
        if action == "finish" { audio.stopRecording(); return }
        if action == "pause" { audio.togglePause(); return }
        if audio.recording { return }
        if action == "edit" || action == "rename" {
            guard let session = m["sessionId"] as? String, session == (current["id"] as? String) else {
                notice("다른 회의로 전환되어 변경을 저장하지 않았습니다.", true)
                return
            }
        }
        switch action {
        case "new": audio.stopPlaying(); current = [:]; state()
        case "load":
            if let session = Locations.read(value) { audio.stopPlaying(); current = session; state() }
            else { notice("기록을 불러오지 못했습니다.", true) }
        case "record":
            let f = DateFormatter()
            f.dateFormat = "M월 d일 HH시 mm분"
            if begin(f.string(from: Date()) + " 녹음"), let dir = folder {
                send(["type": "pending"])
                audio.start(to: dir.appendingPathComponent("mic.m4a"))
            }
        case "pick": openMedia()
        case "retry":
            if let dir = folder { run("import", source: dir.appendingPathComponent("mic.m4a")) }
        case "opt":
            guard let key = m["key"] as? String, ["quality","language","glossary","model","baseURL"].contains(key) else { return }
            if key == "baseURL" {
                let s = value.trimmingCharacters(in: .whitespacesAndNewlines)
                if !s.isEmpty {
                    guard s.hasPrefix("https://"), s.count <= 2048, let url = URLComponents(string: s),
                          url.host?.isEmpty == false, url.user == nil, url.password == nil, url.query == nil,
                          url.fragment == nil, !s.contains("%"), !s.contains(" "), !s.contains("@"),
                          !s.lowercased().contains("/chat/completions") else {
                        preferences()
                        notice("기본 URL을 입력하세요. HTTPS 주소만 허용하고 /chat/completions는 앱이 붙입니다.", true)
                        return
                    }
                }
                if s != opts["baseURL"] {
                    rememberProfile()
                    opts[key] = s
                    selectProfile()
                }
            } else if key == "model" {
                guard activeModels.contains(value) else { preferences(); return }
                opts[key] = value
                rememberProfile()
            } else { opts[key] = String(value.prefix(2000)) }
            optionsChanged(key == "quality")
        case "modelAdd", "modelRemove", "modelReset", "modelsFetch": modelAction(action, value)
        case "chooseModels": selectPath(true)
        case "defaultModels": opts["models"] = ""; optionsChanged(true)
        case "chooseCA": selectPath(false)
        case "clearCA": opts["caFile"] = ""; optionsChanged(false)
        case "key": requestKey()
        case "forget":
            if confirm("키체인에서 사내 API 키를 삭제할까요?", "환경 변수에는 영향을 주지 않습니다.", "삭제") {
                if !llm.remove() { notice("키체인에서 키를 지우지 못했습니다.", true) }
                preferences()
            }
        case "prepare", "transcribe", "status", "ping", "review": run(action)
        case "play":
            guard let dir = folder else { return }
            audio.play(dir.appendingPathComponent("audio.wav"), start: m["start"] as? Double ?? 0, end: m["end"] as? Double)
        case "stop": audio.stopPlaying()
        case "rename":
            let title = String(value.trimmingCharacters(in: .whitespacesAndNewlines).prefix(150))
            if !title.isEmpty, folder != nil { current["title"] = title; persist(markdown: true) }
            state()
        case "edit":
            var items = rows
            guard let id = m["id"] as? Int, let i = items.firstIndex(where: { $0["id"] as? Int == id }) else { return }
            guard !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, value.unicodeScalars.count <= 10_000 else {
                notice("확정할 문장을 1자 이상 10,000자 이내로 작성하세요.", true)
                return
            }
            items[i]["text"] = value
            items[i]["status"] = "manual"
            items[i].removeValue(forKey: "reviewModel")
            items[i]["reason"] = "원문을 보존하고 직접 확정한 문장입니다."
            current["rows"] = items
            if persist() { send(["type": "saved", "sessionId": current["id"] as? String ?? "", "row": items[i]]); syncMarkdown() }
        case "minutesDraft", "minutesRevise", "saveMinutes", "openMarkdown", "wikiCopy",
             "jiraSettings", "jiraCA", "jiraClearCA", "jiraToken", "jiraForget", "jiraCheck",
             "n8nSetup", "n8nForget", "publish", "openIssue":
            documentsAction(action, m)
        case "export": exportFile(value)
        case "copy":
            if let data = try? DocumentExport.data(current, "txt"), let s = String(data: data, encoding: .utf8) {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(s, forType: .string)
                notice("전사문을 복사했습니다.")
            }
        case "reveal": NSWorkspace.shared.open(folder ?? Locations.sessions)
        case "trash":
            guard let dir = folder, confirm("이 기록을 휴지통으로 옮길까요?", "앱이 보관하는 녹음과 전사문을 함께 옮깁니다. 가져온 원본 파일은 유지됩니다.", "휴지통으로 이동") else { return }
            audio.stopPlaying()
            do { try Locations.files.trashItem(at: dir, resultingItemURL: nil); current = [:]; state() }
            catch { notice("기록을 휴지통으로 옮기지 못했습니다.", true) }
        default: break
        }
    }
}

_ = Darwin.umask(0o077)
signal(SIGPIPE, SIG_IGN)
let app = NSApplication.shared
let delegate = DuetingApp()
app.setActivationPolicy(.regular)
app.delegate = delegate
app.run()
