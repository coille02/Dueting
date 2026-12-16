import Foundation

extension DuetingApp {
    var modelOptions: [String:String] {
        opts.filter { ["baseURL", "model", "modelIDs", "caFile"].contains($0.key) }
    }
    var activeModels: [String] {
        (opts["modelIDs"] ?? "").split(separator: "\n").map(String.init)
    }
    private var defaultModels: [String] {
        ["DeepSeek-V4.1-Flash-NVFP4", "GLM-5.3-NVFP4", "GLM-5.3-Flash-NVFP4"]
    }
    private var profiles: [String: [String:String]] {
        UserDefaults.standard.dictionary(forKey: "modelProfiles") as? [String: [String:String]] ?? [:]
    }
    func selectProfile() {
        let saved = profiles[llm.baseURL]
        opts["modelIDs"] = saved?["list"] ?? defaultModels.joined(separator: "\n")
        let requested = saved?["active"] ?? opts["model"] ?? ""
        opts["model"] = activeModels.contains(requested) ? requested : (activeModels.first ?? "")
    }
    func rememberProfile() {
        var saved = profiles
        saved[llm.baseURL] = ["list": opts["modelIDs"] ?? "", "active": opts["model"] ?? ""]
        UserDefaults.standard.set(saved, forKey: "modelProfiles")
    }
    func modelAction(_ action: String, _ value: String) {
        var ids = activeModels
        switch action {
        case "modelsFetch":
            guard !llm.baseURL.isEmpty, let key = llm.read(), !key.isEmpty else { notice("서버 주소와 API 키를 먼저 등록하세요.", true); return }
            guard confirm("모델 목록을 조회할까요?", llm.baseURL + "\n\n이 서버의 /models에 인증 요청만 보냅니다. 현재 목록은 유지됩니다.", "조회") else { return }
            launchJob(action, ["job":action, "opts":modelOptions, "key":key])
            return
        case "modelAdd":
            guard ids.count < 500, !ids.contains(value), JiraSettings.valid(value, "[A-Za-z0-9][A-Za-z0-9._:/+@-]{0,199}") else {
                notice("추가할 모델 ID와 중복 여부를 확인하세요.", true); return
            }
            ids.append(value)
            opts["model"] = value
        case "modelRemove":
            guard ids.contains(value) else { return }
            ids.removeAll { $0 == value }
            if opts["model"] == value { opts["model"] = ids.first ?? "" }
        case "modelReset":
            guard confirm("초기 모델 3개로 복원할까요?", "이 서버의 사용자 지정 목록이 교체됩니다.", "복원") else { return }
            ids = defaultModels
            opts["model"] = ids.first
        default: return
        }
        opts["modelIDs"] = ids.joined(separator: "\n")
        rememberProfile()
        optionsChanged(false)
    }
}
