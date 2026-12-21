//! Jira and n8n settings stay separate from AI, audio and session exports.
use super::*;
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path, time::Duration};
use tempfile::NamedTempFile;

const TARGET_FIELDS: [&str; 5] = [
    "baseURL",
    "project",
    "issueType",
    "n8nURL",
    "jiraCredentialId",
];
const CHANGED: &str = "연결 설정이 바뀌었습니다. 전송 대상과 인증 정보를 다시 확인하세요.";
const ADDRESS: &str = "서버의 HTTPS 기본 주소를 입력하세요. API 경로나 인증 정보는 제외하세요.";

pub fn defaults() -> Value {
    json!({"mode":"off","quick":"0","baseURL":"","project":"","issueType":"","n8nURL":"",
           "jiraCredentialId":"","caFile":"","route":"","workflowId":""})
}

fn enabled(settings: &Value) -> bool {
    matches!(s(settings, "mode"), "direct" | "n8n")
}

fn target(settings: &Value) -> String {
    let mut name = format!(
        "{}  ·  {}  ·  {}",
        s(settings, "baseURL"),
        s(settings, "project"),
        s(settings, "issueType")
    );
    if settings["mode"] == "n8n" {
        name.push_str("\n경유 서버  ");
        name.push_str(s(settings, "n8nURL"));
    }
    name
}

fn address(value: &str) -> Res<String> {
    let raw = value.trim();
    let url = validate_url(raw)?;
    let parsed = url::Url::parse(&url).map_err(|_| ADDRESS)?;
    let path = format!("{}/", parsed.path().to_ascii_lowercase());
    if url.is_empty()
        || url.len() > 2048
        || !raw.starts_with("https://")
        || raw.contains(['?', '#', '@', '%', '\\'])
        || raw.split('/').any(|c| matches!(c, "." | ".."))
        || parsed.port() == Some(0)
        || parsed.path().contains("//")
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._~-".contains(&b))
        || ["/rest/api/", "/api/v1/", "/webhook/", "/webhook-test/"]
            .iter()
            .any(|p| path.contains(p))
    {
        return Err(ADDRESS.into());
    }
    Ok(url)
}

fn configured(old: &Value, form: &Value) -> Res<Value> {
    let mut next = old.clone();
    let mode = s(form, "mode");
    if !matches!(mode, "off" | "direct" | "n8n") {
        return Err("Jira 연결 방식을 확인하세요.".into());
    }
    next["mode"] = json!(mode);
    next["quick"] = json!("0");
    if mode == "off" {
        return Ok(next);
    }
    next["baseURL"] = json!(address(s(form, "baseURL"))?);
    let project = s(form, "project").trim();
    let kind = s(form, "issueType").trim();
    if project.len() > 255
        || !project
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic())
        || !project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || kind.is_empty()
        || kind.chars().count() > 255
        || kind.starts_with('=')
        || kind
            .chars()
            .any(|c| c.is_control() || (c.is_whitespace() && c != ' '))
    {
        return Err("프로젝트 키와 이슈 유형 이름 또는 숫자 ID를 확인하세요.".into());
    }
    next["project"] = json!(project.to_ascii_uppercase());
    next["issueType"] = json!(kind);
    if mode == "n8n" {
        next["n8nURL"] = json!(address(s(form, "n8nURL"))?);
        let id = s(form, "jiraCredentialId").trim();
        if id.len() > 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("n8n의 Jira 인증 정보 ID를 확인하세요.".into());
        }
        next["jiraCredentialId"] = json!(id);
    }
    if next["baseURL"] != old["baseURL"] || next["n8nURL"] != old["n8nURL"] {
        next["caFile"] = json!("");
    }
    Ok(next)
}

fn pat(settings: &Value) -> String {
    format!("jira:{:x}", Sha256::digest(s(settings, "baseURL")))
}

fn webhook(settings: &Value, route: &str) -> String {
    let url = format!("{}/webhook/{route}", s(settings, "n8nURL"));
    format!("webhook:{:x}", Sha256::digest(url))
}

fn secret_input(message: &Value, limit: usize) -> Res<&str> {
    let secret = s(message, "secret");
    if !(1..=limit).contains(&secret.len()) || !secret.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("공백 없이 인증 값만 입력하세요.".into());
    }
    Ok(secret)
}

fn valid_key(key: &str, project: &str) -> bool {
    !project.is_empty()
        && key
            .strip_prefix(project)
            .and_then(|s| s.strip_prefix('-'))
            .is_some_and(|number| {
                (1..=19).contains(&number.len())
                    && !number.starts_with('0')
                    && number.bytes().all(|b| b.is_ascii_digit())
            })
}

fn recent(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(2))
}

fn write_receipt(dir: &Path, url: &str, key: &str, m: &Value) -> std::io::Result<()> {
    let mut tmp = NamedTempFile::new_in(dir)?;
    let digest = |field| format!("{:x}", Sha256::digest(s(m, field).as_bytes()));
    let receipt = json!({
        "url":url, "key":key, "postedAt":chrono::Utc::now().to_rfc3339(),
        "source":m["source"], "sourceVersion":m["sourceVersion"],
        "summarySha256":digest("summary"), "descriptionSha256":digest("description"),
    });
    tmp.write_all(receipt.to_string().as_bytes())?;
    tmp.as_file().sync_all()?;
    let current = dir.join(".jira.json");
    if current.try_exists()? {
        fs::hard_link(&current, dir.join(format!(".jira-{}.json", Uuid::new_v4())))?;
    }
    tmp.persist(current)?;
    fs::remove_file(dir.join(".jira-pending"))
}

impl Controller {
    pub fn jira_display(&self) -> Value {
        let mut result = defaults();
        if let Some(fields) = result.as_object_mut() {
            fields.remove("route");
            for (key, field) in fields {
                if let Some(value) = self.jira.get(key).and_then(Value::as_str) {
                    *field = json!(value);
                }
            }
        }
        let route = s(&self.jira, "route");
        result["target"] = json!(target(&self.jira));
        result["hasToken"] = json!(
            !s(&self.jira, "baseURL").is_empty()
                && platform::secret(&pat(&self.jira)).is_some_and(|v| !v.is_empty())
        );
        result["hasHook"] = json!(
            !route.is_empty()
                && platform::secret(&webhook(&self.jira, route)).is_some_and(|v| !v.is_empty())
        );
        result
    }

    pub fn posted(&self) -> String {
        if !enabled(&self.jira) {
            return String::new();
        }
        let receipt = self
            .dir()
            .ok()
            .and_then(|dir| fs::read(dir.join(".jira.json")).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        if let Some(item) = receipt {
            let key = s(&item, "key");
            if item["url"] == self.jira["baseURL"] && valid_key(key, s(&self.jira, "project")) {
                return key.to_owned();
            }
        }
        String::new()
    }

    fn save_jira(&mut self, next: Value) -> Res<()> {
        let old = std::mem::replace(&mut self.jira, next);
        if let Err(error) = self.save_settings() {
            self.jira = old;
            return Err(error);
        }
        self.prefs();
        Ok(())
    }

    fn configure_jira(&mut self, form: &Value, unlink: bool) -> Res<()> {
        let mut next = if unlink {
            self.jira.clone()
        } else {
            configured(&self.jira, form)?
        };
        let changed = TARGET_FIELDS.iter().any(|k| next[*k] != self.jira[*k]);
        if !unlink && enabled(&next) && form["quick"] == "1" {
            let already =
                self.jira["quick"] == "1" && !changed && self.jira["mode"] == next["mode"];
            if !already && !platform::confirm("바로 등록 버튼을 사용할까요?", &format!(
                "{}\n\n문서에서 ‘바로 등록’을 누르면 별도 미리보기와 확인 없이 선택한 내용으로 이슈를 만듭니다. 녹음과 AI 작업만으로는 등록되지 않습니다.", target(&next))) {
                self.prefs();
                return Ok(());
            }
            next["quick"] = json!("1");
        }
        let route = s(&self.jira, "route");
        let remove = (changed || unlink) && !route.is_empty();
        let account = webhook(&self.jira, route);
        if remove {
            if !platform::confirm("현재 워크플로우 연결을 해제할까요?", &format!(
                "이 Mac의 웹훅 키를 삭제합니다. n8n 워크플로우와 인증 정보는 남으므로 n8n에서 직접 정리하세요.\n\n{}",target(&self.jira))) {
                return Ok(());
            }
            next["route"] = json!("");
            next["workflowId"] = json!("");
        }
        self.save_jira(next)?;
        self.send(json!({"type":"jiraConfigured","posted":self.posted()}));
        if remove {
            platform::store(&account, "")?;
        }
        self.notice(if unlink {
            "n8n 연결을 해제했습니다."
        } else if enabled(&self.jira) {
            "Jira 설정을 이 Mac에 저장했습니다."
        } else {
            "Jira 전송을 껐습니다."
        });
        Ok(())
    }

    fn jira_request(&self, job: &str) -> Value {
        let mut request = json!({"job":job});
        for k in ["baseURL", "project", "issueType", "caFile"] {
            request[k] = json!(s(&self.jira, k));
        }
        if self.jira["mode"] == "n8n" {
            request["n8nURL"] = self.jira["n8nURL"].clone();
        }
        request
    }

    fn jira_token(&self) -> Res<String> {
        platform::secret(&pat(&self.jira))
            .filter(|v| !v.is_empty())
            .ok_or_else(|| "Jira 토큰을 등록하세요.".into())
    }

    fn setup_relay(&mut self, m: &Value) -> Res<()> {
        let id = s(&self.jira, "jiraCredentialId");
        if self.jira["mode"] != "n8n"
            || !s(&self.jira, "route").is_empty()
            || !s(&self.jira, "workflowId").is_empty()
            || m["destination"] != target(&self.jira)
            || m["jiraCredentialId"] != id
        {
            return Err(CHANGED.into());
        }
        let mut request = self.jira_request("n8nSetup");
        if id.is_empty() {
            request["token"] = json!(self.jira_token()?);
        } else {
            request["jiraCredentialId"] = json!(id);
        }
        request["apiKey"] = json!(secret_input(m, 16384)?);
        let route = format!("dueting-{}", uuid::Uuid::new_v4().simple());
        // Independent random UUIDs supply over 256 random bits after version and variant bits.
        let mut random = Sha256::new();
        for _ in 0..3 {
            random.update(uuid::Uuid::new_v4().as_bytes());
        }
        let hook_key = format!("{:x}", random.finalize());
        let account = webhook(&self.jira, &route);
        platform::store(&account, &hook_key)?;
        request["hookKey"] = json!(hook_key);
        request["route"] = json!(route);
        let result = match dueting_publish::run(&request) {
            Ok(value) => value,
            Err(error) => {
                let _ = platform::store(&account, "");
                return Err(error);
            }
        };
        let workflow = s(&result, "workflowId");
        self.jira["route"] = json!(route);
        self.jira["workflowId"] = json!(workflow);
        let saved = self.save_settings();
        self.prefs();
        if saved.is_err() {
            return Err(format!("워크플로우 {workflow} 생성 완료. 이 Mac에 설정을 저장하지 못했습니다. 재생성 전에 n8n을 확인하세요."));
        }
        if result["activated"] == true {
            self.notice("워크플로우를 생성했습니다. 연결 확인을 실행하세요.");
            Ok(())
        } else {
            Err(format!("워크플로우 {workflow}의 활성화를 확인하지 못했습니다. n8n에서 게시 후 연결을 확인하세요."))
        }
    }

    fn post_jira(&self, m: &Value, check: bool) -> Res<()> {
        if !enabled(&self.jira) {
            return Err("설정에서 Jira 연동을 켜세요.".into());
        }
        let relay = self.jira["mode"] == "n8n";
        let job = match (relay, check) {
            (true, true) => "n8nCheck",
            (true, false) => "n8nCreate",
            (false, true) => "jiraCheck",
            (false, false) => "jiraCreate",
        };
        let destination = target(&self.jira);
        let warning = if check {
            String::new()
        } else {
            let warning = documents::check_publish(&self.current, m)?;
            let saved = self.load(s(m, "id"))?;
            if documents::version(&saved) != m["sourceVersion"] {
                return Err(documents::CHANGED.into());
            }
            privacy::check_outbound(&format!("{}\n{}", s(m, "summary"), s(m, "description")))?;
            warning
        };
        let mut request = self.jira_request(job);
        if relay {
            let route = s(&self.jira, "route");
            if route.is_empty() {
                return Err("먼저 n8n 워크플로우를 설정하세요.".into());
            }
            let key =
                platform::secret(&webhook(&self.jira, route)).ok_or("n8n 웹훅 키를 확인하세요.")?;
            request["route"] = json!(route);
            request["hookKey"] = json!(key);
        } else {
            request["token"] = json!(self.jira_token()?);
        }
        if check {
            if platform::confirm(
                "프로젝트와 유형을 조회할까요?",
                &format!("{destination}\n\n회의 내용은 보내지 않고 이슈도 만들지 않습니다."),
            ) {
                let result = dueting_publish::run(&request)?;
                self.notice(&format!(
                    "프로젝트 {} · {} 유형을 확인했습니다.",
                    s(&result, "project"),
                    s(&result, "issueType")
                ));
            }
            return Ok(());
        }
        let title = s(m, "summary");
        let body = s(m, "description");
        if s(m, "id").is_empty()
            || m["id"] != self.current["id"]
            || self.current["demo"] == true
            || !self.current["rows"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
            || m["target"] != destination
            || title.trim().is_empty()
            || title.encode_utf16().count() > 255
            || title.chars().any(char::is_control)
            || body.trim().is_empty()
            || body.len() > 1024 * 1024
        {
            return Err("기록, 전송 대상, 제목과 본문을 확인하고 미리보기를 다시 여세요. 본문은 1MB까지 등록할 수 있습니다.".into());
        }
        let dir = self.dir()?;
        let pending = dir.join(".jira-pending");
        let receipt = dir.join(".jira.json");
        if recent(&pending) || recent(&receipt) {
            return Ok(());
        }
        let previous = self.posted();
        let unresolved = pending
            .try_exists()
            .map_err(|_| "이전 등록 상태를 확인하지 못했습니다.")?;
        let quick =
            m["quick"] == true && self.jira["quick"] == "1" && previous.is_empty() && !unresolved;
        if !quick {
            let question = if unresolved {
                "이전 등록 결과가 불확실합니다. 중복 여부를 확인하셨나요?".into()
            } else if previous.is_empty() {
                "Jira에 새 이슈를 등록할까요?".into()
            } else {
                format!("{previous} 이슈가 있습니다. 하나 더 만들까요?")
            };
            if !platform::confirm(&question, &format!("{destination}\n\n{title}\nJira 마크업 {}자\n{warning}\n제목과 본문을 프로젝트에 게시합니다. 열람 범위와 민감한 내용을 확인하세요.",body.chars().count())) {
                return Ok(());
            }
        }
        request["summary"] = json!(title);
        request["description"] = json!(body);
        // Persist uncertainty before any network write. A failed request never clears this marker.
        let disk_error = "등록 상태를 저장할 수 없습니다. 디스크를 확인하세요.";
        let marker = NamedTempFile::new_in(&dir).map_err(|_| disk_error)?;
        if unresolved {
            marker.persist(&pending)
        } else {
            marker.persist_noclobber(&pending)
        }
        .map_err(|_| disk_error)?;
        let response = dueting_publish::run(&request)?;
        let key = s(&response, "key");
        let saved = write_receipt(&dir, s(&self.jira, "baseURL"), key, m);
        self.send(json!({"type":"published","key":key}));
        saved.map_err(|_| format!("{key} 등록 완료. 로컬 등록 상태를 저장하지 못했습니다. 다시 보내기 전에 Jira에서 확인하세요."))
    }

    pub fn jira_action(&mut self, m: &Value) -> Res<()> {
        let action = s(m, "action");
        match action {
            "jiraSettings" => self.configure_jira(&m["settings"], false),
            "jiraCA" | "jiraClearCA" => {
                let path = if action == "jiraCA" {
                    let Some(path) = platform::choose_ca() else {
                        return Ok(());
                    };
                    path
                } else {
                    String::new()
                };
                let mut next = self.jira.clone();
                next["caFile"] = json!(path);
                self.save_jira(next)
            }
            "jiraToken" | "jiraForget" => {
                let base = s(&self.jira, "baseURL");
                if !enabled(&self.jira) || base.is_empty() {
                    return Err(CHANGED.into());
                }
                if action == "jiraToken" {
                    if m["destination"] != base {
                        return Err(CHANGED.into());
                    }
                    platform::store(&pat(&self.jira), secret_input(m, 4096)?)?;
                    self.notice("Jira 토큰을 키체인에 저장했습니다.");
                } else if platform::confirm(
                    "이 Mac에서 Jira 토큰을 삭제할까요?",
                    &format!("n8n에 저장한 인증 정보에는 영향이 없습니다.\n{base}"),
                ) {
                    platform::store(&pat(&self.jira), "")?;
                }
                self.prefs();
                Ok(())
            }
            "n8nSetup" => self.setup_relay(m),
            "n8nForget" => self.configure_jira(&Value::Null, true),
            "jiraCheck" | "publish" => self.post_jira(m, action == "jiraCheck"),
            "openIssue" => {
                let key = self.posted();
                if !key.is_empty() {
                    let base = address(s(&self.jira, "baseURL"))?;
                    platform::open(&format!("{base}/browse/{key}"))?;
                }
                Ok(())
            }
            _ => Err("지원하지 않는 Jira 작업입니다.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay() -> Value {
        json!({"mode":"n8n", "quick":"1", "baseURL":"https://jira.example.test/team/",
            "project":"ops", "issueType":"작업", "n8nURL":"https://relay.example.test/",
            "jiraCredentialId":"existing-1","apiKey":"not-a-setting","route":"untrusted"})
    }

    #[test]
    fn settings_are_allowlisted_and_quick_post_requires_confirmation() {
        let values = configured(&defaults(), &relay()).unwrap();
        assert_eq!(target(&values), "https://jira.example.test/team  ·  OPS  ·  작업\n경유 서버  https://relay.example.test");
        assert_eq!(values["quick"], "0");
        assert_eq!(values["route"], "");
        assert!(values.get("apiKey").is_none());
        let mut old = values.clone();
        old["caFile"] = json!("/previous/server.pem");
        let mut form = relay();
        form["n8nURL"] = json!("https://other.example.test");
        let next = configured(&old, &form).unwrap();
        assert_eq!(next["caFile"], "");
        assert_ne!(webhook(&next, "same"), webhook(&old, "same"));
        assert_eq!(pat(&next), pat(&old));
    }

    #[test]
    fn reject_api_paths_or_expressions_as_settings() {
        for (field, invalid) in [
            ("baseURL", "https://jira.example.test/rest/api/2"),
            ("n8nURL", "https://relay.example.test/webhook/other"),
            ("n8nURL", "https://relay.example.test/api/v1"),
            ("project", "OPS/abc"),
            ("issueType", " =1+1"),
            ("jiraCredentialId", "../id"),
        ] {
            let mut form = relay();
            form[field] = json!(invalid);
            assert!(configured(&defaults(), &form).is_err());
        }
    }

    #[test]
    fn receipt_replaces_pending_marker_and_only_trusts_matching_issue_keys() {
        let temp = tempfile::tempdir().unwrap();
        let pending = temp.path().join(".jira-pending");
        fs::write(&pending, b"").unwrap();
        let message = json!({"summary":"비공개 제목","description":"게시 본문","source":"minutes","sourceVersion":"r2"});
        write_receipt(temp.path(), "https://jira.example.test", "OPS-8", &message).unwrap();
        let receipt = temp.path().join(".jira.json");
        assert!(!pending.exists());
        assert!(recent(&receipt));
        let item: Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
        assert_eq!(item["url"], "https://jira.example.test");
        assert_eq!(item["key"], "OPS-8");
        assert_eq!(item["sourceVersion"], "r2");
        assert_eq!(
            item["descriptionSha256"],
            format!("{:x}", Sha256::digest("게시 본문".as_bytes()))
        );
        assert!(!item.to_string().contains("비공개") && !item.to_string().contains("게시 본문"));
        fs::write(&pending, b"").unwrap();
        write_receipt(temp.path(), "https://jira.example.test", "OPS-9", &message).unwrap();
        let archive = fs::read_dir(temp.path())
            .unwrap()
            .flatten()
            .find(|f| f.file_name().to_string_lossy().starts_with(".jira-"))
            .unwrap();
        assert_eq!(read(&archive.path()).unwrap(), item);
        assert_eq!(read(&receipt).unwrap()["key"], "OPS-9");
        assert!(valid_key(s(&item, "key"), "OPS"));
        for key in [
            "OTHER-1",
            "OPS-0",
            "OPS-1/../",
            "OPS-001",
            "OPS-12345678901234567890",
        ] {
            assert!(!valid_key(key, "OPS"));
        }
    }
}
