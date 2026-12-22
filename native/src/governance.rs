//! Local connection and storage preferences. Review intervals never trigger moves.
use super::*;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;

const INVALID: &str = "연결 및 보관 설정을 확인하세요.";
const ORIGINS: &str = "허용 서버는 경로 없이 HTTPS 주소를 한 줄에 하나씩 입력하세요.";
const REPOSITORY: &str = "업데이트 저장소 주소를 확인하세요.";
pub(super) const DEFAULT_REPO: &str = "https://github.com/coille02/Dueting";
const PINNED: Option<&str> = option_env!("DUETING_UPDATE_REPOSITORY");

// Keep the descriptor open until shutdown. Another app copy must not start
// housekeeping with stale preferences while an editor is active.
#[cfg(any(target_os = "macos", test))]
pub(super) fn lock_profile(home: &Path) -> Res<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::create_dir_all(home).map_err(|_| IO)?;
    let guard = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(home.join(".dueting.lock"))
        .map_err(|_| IO)?;
    guard.try_lock().map_err(|err| match err {
        fs::TryLockError::WouldBlock => {
            "이 기록 폴더를 사용하는 Dueting이 이미 열려 있습니다. 실행 중인 앱을 먼저 종료하세요."
        }
        fs::TryLockError::Error(_) => IO,
    })?;
    Ok(guard)
}

fn origins(list: &str) -> Res<String> {
    if list.len() > 8192 {
        return Err(ORIGINS.into());
    }
    let mut result = Vec::new();
    for line in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let line = line.strip_suffix('/').unwrap_or(line);
        let url = Url::parse(line).map_err(|_| ORIGINS)?;
        let origin = url.origin().ascii_serialization();
        if url.scheme() != "https" || !line.eq_ignore_ascii_case(&origin) || line.contains('*') {
            return Err(ORIGINS.into());
        }
        if !result.contains(&origin) {
            result.push(origin);
        }
    }
    Ok(result.join("\n"))
}

pub(super) fn repository_url(raw: &str) -> Res<Url> {
    let raw = raw.trim_end_matches('/');
    let url = Url::parse(raw).map_err(|_| REPOSITORY)?;
    let path = url.path();
    let (owner, repo) = path
        .strip_prefix('/')
        .and_then(|p| p.split_once('/'))
        .ok_or(REPOSITORY)?;
    if url.scheme() != "https"
        || raw.len() > 2048
        || raw.contains('*')
        || raw != format!("{}{path}", url.origin().ascii_serialization())
        || [owner, repo].iter().any(|p| {
            p.is_empty()
                || !p
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
    {
        return Err(REPOSITORY.into());
    }
    Ok(url)
}

pub(super) fn check(action: &str, opts: &Value, jira: &Value) -> Res<()> {
    if action == "prepare" && opts["blockDownloads"] == true {
        return Err("모델 다운로드가 차단되어 있습니다. 설치된 모델 폴더를 선택하세요.".into());
    }
    let allowed = s(opts, "allowedOrigins");
    if allowed.is_empty() {
        return Ok(());
    }
    let verify = |base: &str| -> Res<()> {
        let error = "연결하려는 서버가 허용 목록에 없습니다. 설정에서 주소와 포트를 확인하세요.";
        let url = Url::parse(base).map_err(|_| error)?;
        let origin = url.origin().ascii_serialization();
        if !url.username().is_empty()
            || url.password().is_some()
            || !allowed.lines().any(|entry| entry == origin)
        {
            return Err(error.into());
        }
        Ok(())
    };
    match action {
        "key" | "modelsFetch" | "ping" | "review" | "minutesDraft" | "minutesRevise" => {
            verify(s(opts, "baseURL"))
        }
        "jiraToken" | "openIssue" => verify(s(jira, "baseURL")),
        "n8nSetup" | "jiraCheck" | "publish" => {
            verify(s(jira, "baseURL"))?;
            if action == "n8nSetup" || jira["mode"] == "n8n" {
                verify(s(jira, "n8nURL"))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn mirror_policy(opts: &mut Value, source: Option<&str>) {
    let offline = source.is_some_and(|value| value.trim_end_matches('/') == "offline");
    opts["mirrorActive"] = (source.is_some() && !offline).into();
    opts["modelDownloadsPinned"] = offline.into();
    if offline {
        opts["blockDownloads"] = true.into();
    }
}

fn apply(opts: &mut Value, fields: &Value) -> Res<()> {
    let mut days = json!({});
    for key in ["audio", "transcript", "minutes"] {
        let n = fields["retentionDays"][key]
            .as_u64()
            .filter(|&n| n <= 36500)
            .ok_or(INVALID)?;
        days[key] = n.into();
    }
    let requested = fields["updateRepository"].as_str().ok_or(INVALID)?;
    let repo = repository_url(PINNED.unwrap_or(requested))?;
    opts["allowedOrigins"] = origins(fields["allowedOrigins"].as_str().ok_or(INVALID)?)?.into();
    opts["blockDownloads"] = fields["blockDownloads"].as_bool().ok_or(INVALID)?.into();
    opts["blockUpdates"] = fields["blockUpdates"].as_bool().ok_or(INVALID)?.into();
    opts["retentionDays"] = days;
    opts["updateRepository"] = repo.as_str().into();
    opts["repositoryPinned"] = PINNED.is_some().into();
    let runtime = std::env::var("DUETING_MODEL_MIRROR").ok();
    mirror_policy(
        opts,
        option_env!("DUETING_MODEL_MIRROR").or(runtime.as_deref()),
    );
    Ok(())
}

// This checksum detects incomplete or stale settings. It is not a credential.
fn set_storage(opts: &mut Value, input: &Value) -> Res<()> {
    use sha2::{Digest, Sha256};
    let days = input["autoTrashDays"]
        .as_u64()
        .filter(|&x| x <= 36500)
        .ok_or(INVALID)?;
    let keep = input["autoTrashExempt"].as_array().ok_or(INVALID)?;
    for entry in keep {
        let id = entry.as_str().ok_or(INVALID)?;
        if !Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
            return Err(INVALID.into());
        }
    }
    opts["autoTrashDays"] = days.into();
    opts["autoTrashExempt"] = keep.clone().into();
    opts["autoTrashApproval"] =
        format!("{:x}", Sha256::digest(json!([days, keep]).to_string())).into();
    Ok(())
}

fn generated_markdown(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".md") else {
        return name == ".dueting-hashes.json";
    };
    ["회의록", "전사문", "원문-A", "원문-B"].iter().any(|base| {
        stem == *base
            || stem.strip_prefix(base).is_some_and(|rest| {
                ["-이전-", "-외부편집-", "-재전사전-"].iter().any(|prefix| {
                    rest.strip_prefix(prefix)
                        .is_some_and(|id| Uuid::parse_str(id).is_ok())
                })
            })
    })
}

// Ignore any unknown contents or links. A last-minute edit to a note or an
// additional recording counts as activity even if the session JSON is old.
fn dormant(dir: &Path, cutoff: SystemTime, markdown: bool) -> Option<()> {
    use std::os::unix::fs::MetadataExt;
    let old = |m: &fs::Metadata| {
        let edited = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let changed = u64::try_from(m.ctime()).ok()?;
        let before = cutoff.duration_since(UNIX_EPOCH).ok()?;
        (edited.as_secs() >= 946684800 && edited < before && changed < before.as_secs())
            .then_some(())
    };
    let root = fs::symlink_metadata(dir).ok()?;
    if !root.is_dir() {
        return None;
    }
    old(&root)?;
    for entry in fs::read_dir(dir).ok()? {
        let path = entry.ok()?.path();
        let name = path.file_name()?.to_str()?;
        let meta = fs::symlink_metadata(&path).ok()?;
        if !markdown && name == "Markdown" {
            dormant(&path, cutoff, true)?;
            continue;
        }
        let known = if markdown {
            generated_markdown(name)
        } else {
            matches!(
                name,
                "session.json" | "audio.wav" | "microphone.wav" | "system.wav" | ".jira.json"
            ) || name
                .strip_prefix(".jira-")
                .and_then(|s| s.strip_suffix(".json"))
                .is_some_and(|s| Uuid::parse_str(s).is_ok())
        };
        if !meta.is_file() || (!known && name != ".DS_Store") {
            return None;
        }
        old(&meta)?;
    }
    Some(())
}

fn eligible(dir: &Path, id: &str, cutoff: SystemTime) -> Option<()> {
    dormant(dir, cutoff, false)?;
    let doc = read(&dir.join("session.json"))?;
    let rows = doc["rows"].as_array()?;
    let created = doc["created"].as_f64()?;
    let duration = doc["duration"].as_f64()?;
    if doc["id"] != id
        || !doc["title"].is_string()
        || !matches!(
            (s(&doc, "state"), rows.is_empty()),
            ("ready", true) | ("done", false)
        )
        || doc.get("recordingInterrupted").is_some_and(|v| v != false)
        || doc.get("separateTracks").is_some_and(|v| !v.is_boolean())
        || !(946684800.0..cutoff.duration_since(UNIX_EPOCH).ok()?.as_secs_f64()).contains(&created)
        || duration <= 0.0
    {
        return None;
    }
    for row in rows {
        let lo = row["start"].as_f64()?;
        let hi = row["end"].as_f64()?;
        if !row["text"].is_string() || lo < 0.0 || hi <= lo || hi > duration + 0.001 {
            return None;
        }
    }
    // Validate the header and length without decoding a multi-hour waveform.
    let separate = doc["separateTracks"] == true;
    for name in ["audio.wav", "microphone.wav", "system.wav"] {
        let path = dir.join(name);
        if name != "audio.wav" && !separate {
            if path.try_exists().ok()? {
                return None;
            }
            continue;
        }
        let data_bytes = transcription::track_size(&path, false).ok()?;
        if (f64::from(data_bytes) / 32000.0 - duration).abs() > 0.00001 {
            return None;
        }
    }
    Some(())
}

impl Controller {
    fn sweep(
        &self,
        policy: &Value,
        now: SystemTime,
        mut visit: impl FnMut(&Path) -> Res<()>,
    ) -> (usize, usize) {
        let Some(days) = policy["autoTrashDays"]
            .as_u64()
            .filter(|n| (1..=36500).contains(n))
        else {
            return (0, 0);
        };
        let Some(cutoff) = now.checked_sub(Duration::from_secs(days * 86400)) else {
            return (0, 0);
        };
        let Some(exempt) = policy["autoTrashExempt"].as_array() else {
            return (0, 0);
        };
        let Ok(root) = self.sessions_dir() else {
            return (0, 1);
        };
        let Ok(entries) = fs::read_dir(root) else {
            return (0, 1);
        };
        let keep: std::collections::HashSet<_> = exempt.iter().filter_map(Value::as_str).collect();
        let mut counts = (0, 0);
        for entry in entries.flatten() {
            let Ok(id) = entry.file_name().into_string() else {
                continue;
            };
            if keep.contains(id.as_str()) {
                continue;
            }
            let Ok(dir) = self.folder(&id) else {
                continue;
            };
            if eligible(&dir, &id, cutoff).is_some() {
                if visit(&dir).is_ok() {
                    counts.0 += 1
                } else {
                    counts.1 += 1
                }
            }
        }
        counts
    }

    #[cfg(any(target_os = "macos", test))]
    pub(super) fn apply_startup_retention(&mut self) {
        if self.current.get("id").is_some()
            || self.opts["autoTrashDays"] == 0
            || !fs::symlink_metadata(self.home.join("settings.json")).is_ok_and(|m| m.is_file())
        {
            return;
        }
        let (moved, failed) = self.sweep(&self.opts, SystemTime::now(), platform::remove);
        self.opts["autoTrashReport"] =
            format!("이번 시작 시 휴지통 이동 {moved}건 · 실패 {failed}건").into();
    }
}

pub(super) fn initialize(opts: &mut Value, saved: &Value) -> Res<()> {
    let mut policy = json!({
        "allowedOrigins":"", "blockDownloads":false, "blockUpdates":false,
        "updateRepository":DEFAULT_REPO,
        "retentionDays":{"audio":0,"transcript":0,"minutes":0}
    });
    for (key, value) in policy.as_object_mut().unwrap() {
        if let Some(setting) = saved.get(key) {
            *value = setting.clone();
        }
    }
    apply(opts, &policy)?;
    if set_storage(opts, saved).is_err() || opts["autoTrashApproval"] != saved["autoTrashApproval"]
    {
        set_storage(opts, &json!({"autoTrashDays":0,"autoTrashExempt":[]}))?;
    }
    #[cfg(all(target_os = "macos", not(test)))]
    update::configure(opts);
    Ok(())
}

impl Controller {
    pub(super) fn save_governance(&mut self, message: &Value) -> Res<()> {
        let mut next = self.opts.clone();
        apply(&mut next, message)?;
        if message.get("autoTrashDays").is_some() || message.get("autoTrashExempt").is_some() {
            set_storage(&mut next, message)?;
        }
        if next["updateRepository"] != self.opts["updateRepository"] && !platform::confirm(
            "업데이트 저장소를 바꿀까요?",
            &format!("{}\n\n이 저장소가 제공하는 설치 파일과 검사값을 사용합니다. 신뢰하는 저장소인지 확인하세요.", s(&next, "updateRepository"))
        ) {
            self.prefs();
            return Ok(());
        }
        if next["autoTrashDays"] != 0 && next["autoTrashApproval"] != self.opts["autoTrashApproval"]
        {
            let (count, failed) = self.sweep(&next, SystemTime::now(), |_| Ok(()));
            if failed != 0 {
                return Err("기록 목록에 접근할 수 없어 자동 이동을 설정하지 않았습니다.".into());
            }
            if !platform::confirm("오래된 회의를 자동으로 휴지통에 옮길까요?",
                &format!("마지막 변경 후 {}일이 지난 회의 중 현재 대상은 {count}건입니다. 다음 앱 시작부터 매번 다시 확인해 원본 녹음, 분리 트랙, 전사문, 회의록과 Markdown 파일이 든 회의 폴더 전체를 Mac 휴지통으로 옮깁니다. 예외로 지정한 회의와 가져온 외부 원본은 유지됩니다.", next["autoTrashDays"])) {
                self.prefs();
                return Ok(());
            }
        }
        let previous = std::mem::replace(&mut self.opts, next);
        if let Err(err) = self.save_settings() {
            self.opts = previous;
            return Err(err);
        }
        #[cfg(all(target_os = "macos", not(test)))]
        update::configure(&self.opts);
        self.prefs();
        self.notice("연결 및 보관 설정을 저장했습니다.");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_desktop_writer_per_profile_and_automatic_unlock() {
        let tmp = tempfile::tempdir().unwrap();
        let active = lock_profile(tmp.path()).unwrap();
        assert!(lock_profile(tmp.path()).is_err());
        assert!(lock_profile(&tmp.path().join("other")).is_ok());
        drop(active);
        assert!(lock_profile(tmp.path()).is_ok());
    }

    #[test]
    fn offline_policy_overrides_download_settings_without_blocking_local_transcription() {
        for (source, pinned, active) in [
            (Some("offline"), true, false),
            (Some("offline/"), true, false),
            (Some("https://mirror.example/speech"), false, true),
            (None, false, false),
        ] {
            let mut opts = json!({"blockDownloads":false});
            mirror_policy(&mut opts, source);
            assert_eq!(opts["modelDownloadsPinned"], pinned);
            assert_eq!(opts["mirrorActive"], active);
            assert_eq!(check("prepare", &opts, &Value::Null).is_err(), pinned);
            assert!(check("transcribe", &opts, &Value::Null).is_ok());
        }
    }

    #[test]
    fn exact_origins_include_ports_and_both_relay_endpoints() {
        let list = origins("https://API.example/\nhttps://api.example\nhttps://jira.example:8443")
            .unwrap();
        assert_eq!(list, "https://api.example\nhttps://jira.example:8443");
        let mut opts =
            json!({"allowedOrigins":list,"baseURL":"https://api.example/v1","blockDownloads":true});
        let mut jira = json!({"mode":"n8n","baseURL":"https://jira.example:8443/team","n8nURL":"https://outside.example"});
        for action in [
            "key",
            "review",
            "minutesDraft",
            "minutesRevise",
            "modelsFetch",
            "ping",
        ] {
            assert!(check(action, &opts, &jira).is_ok());
            for other in [
                "https://api.example.evil",
                "https://api.example:9443",
                "http://api.example",
                "https://name@api.example",
            ] {
                opts["baseURL"] = other.into();
                assert!(check(action, &opts, &jira).is_err());
            }
            opts["baseURL"] = "https://api.example/v1".into();
        }
        assert!(check("openIssue", &opts, &jira).is_ok());
        for action in ["n8nSetup", "publish", "jiraCheck"] {
            assert!(check(action, &opts, &jira).is_err());
        }
        jira["n8nURL"] = "https://api.example/relay".into();
        assert!(check("publish", &opts, &jira).is_ok());
        jira["baseURL"] = "https://jira.example".into();
        assert!(check("publish", &opts, &jira).is_err());
        assert!(check("prepare", &opts, &jira).is_err());
        assert!(check("transcribe", &opts, &jira).is_ok());
        for invalid in [
            "https://*.example",
            "https://a.example/a",
            "http://a.example",
            "https://user@a.example",
            "https://a.example#secret",
        ] {
            assert!(origins(invalid).is_err());
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn settings_survive_restart_without_deleting_expired_recordings() {
        let temp = tempfile::tempdir().unwrap();
        let open = || {
            Controller::new(
                temp.path().to_owned(),
                Arc::new(|_| {}),
                Arc::new(false.into()),
            )
            .unwrap()
        };
        let mut ctl = open();
        assert_eq!(
            ctl.opts["retentionDays"],
            json!({"audio":0,"transcript":0,"minutes":0})
        );
        let path = ctl.begin("녹음").unwrap();
        fs::write(&path, "local").unwrap();
        ctl.current["created"] = 1.into();
        ctl.save().unwrap();
        let mut msg = json!({"action":"saveGovernance","allowedOrigins":"https://one.example","blockDownloads":true,
            "blockUpdates":true,"updateRepository":ctl.opts["updateRepository"],"retentionDays":{"audio":1,"transcript":36500,"minutes":0}});
        ctl.dispatch(&msg).unwrap();
        let mut ctl = open();
        assert_eq!(ctl.opts["retentionDays"], msg["retentionDays"]);
        assert_eq!(ctl.opts["blockUpdates"], true);
        assert!(ctl
            .dispatch(&json!({"action":"prepare"}))
            .unwrap_err()
            .contains("차단"));
        assert_eq!(fs::read_to_string(path).unwrap(), "local");
        msg["retentionDays"]["audio"] = 36501.into();
        assert!(ctl.dispatch(&msg).is_err());
        msg["retentionDays"]["audio"] = 30.into();
        msg["allowedOrigins"] = "https://bad.example/token".into();
        assert!(ctl.dispatch(&msg).is_err());
        assert_eq!(open().opts["allowedOrigins"], "https://one.example");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn startup_retention_never_arms_from_unconfirmed_or_invalid_settings() {
        let temp = tempfile::tempdir().unwrap();
        let open = || {
            Controller::new(
                temp.path().to_owned(),
                Arc::new(|_| {}),
                Arc::new(false.into()),
            )
            .unwrap()
        };
        let mut ctl = open();
        assert_eq!(ctl.opts["autoTrashDays"], 0);
        let mut request = ctl.opts.clone();
        request["action"] = "saveGovernance".into();
        request["autoTrashDays"] = 90.into();
        // The Linux test harness declines native confirmations.
        ctl.dispatch(&request).unwrap();
        assert_eq!(open().opts["autoTrashDays"], 0);
        for invalid in [json!(-1), json!(36501), json!(0.3), json!("12")] {
            request["autoTrashDays"] = invalid;
            assert!(ctl.dispatch(&request).is_err());
        }
        request["autoTrashDays"] = 0.into();
        request["autoTrashExempt"] = json!(["../not-a-session"]);
        assert!(ctl.dispatch(&request).is_err());
        let protected = Uuid::new_v4().to_string();
        request["autoTrashExempt"] = json!([protected]);
        ctl.dispatch(&request).unwrap();
        assert_eq!(open().opts["autoTrashExempt"], json!([protected]));
        request["autoTrashDays"] = 30.into();
        set_storage(&mut ctl.opts, &request).unwrap();
        ctl.save_settings().unwrap();
        assert_eq!(open().opts["autoTrashDays"], 30);
        // Editing an approved interval outside the confirmation flow disarms it.
        ctl.opts["autoTrashDays"] = 1.into();
        fs::write(
            temp.path().join("settings.json"),
            json!({"opts":ctl.opts}).to_string(),
        )
        .unwrap();
        assert_eq!(open().opts["autoTrashDays"], 0);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn only_complete_inactive_unprotected_session_folders_are_eligible() {
        use std::{os::unix::fs::symlink, time::Duration};
        let temp = tempfile::tempdir().unwrap();
        let mut ctl = Controller::new(
            temp.path().to_owned(),
            Arc::new(|_| {}),
            Arc::new(false.into()),
        )
        .unwrap();
        let mut fixture = |kind: &str| {
            let path = ctl.begin(kind).unwrap();
            let mut wav = hound::WavWriter::create(
                &path,
                hound::WavSpec {
                    channels: 1,
                    sample_rate: 16000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for _ in 0..1600 {
                wav.write_sample(300_i16).unwrap();
            }
            wav.finalize().unwrap();
            ctl.ready_audio().unwrap();
            let dir = ctl.dir().unwrap();
            match kind {
                "raw" | "partial" => ctl.current["state"] = kind.into(),
                "interrupted" => ctl.current["recordingInterrupted"] = true.into(),
                "posting" => fs::write(dir.join(".jira-pending"), "").unwrap(),
                "invalid-time" => ctl.current["created"] = (-1).into(),
                "too-new" => {
                    ctl.current["created"] = (chrono::Utc::now().timestamp() + 100 * 86400).into()
                }
                "bad-audio" => fs::write(path, "short").unwrap(),
                "invalid-riff" => {
                    let mut raw = fs::read(&path).unwrap();
                    raw[4..8].fill(0);
                    fs::write(path, raw).unwrap();
                }
                "split" | "missing-track" | "short-track" => {
                    ctl.current["separateTracks"] = true.into();
                    fs::copy(&path, dir.join("microphone.wav")).unwrap();
                    if kind == "split" {
                        fs::copy(&path, dir.join("system.wav")).unwrap();
                    }
                    if kind == "short-track" {
                        fs::write(dir.join("system.wav"), "short").unwrap();
                    }
                }
                "extra" => fs::write(dir.join("other.txt"), "keep me").unwrap(),
                "nested-link" | "recent" | "done" | "other-note" => {
                    ctl.current["state"] = "done".into();
                    ctl.current["rows"] = json!([{"id":0,"text":"확인","a":"확인","b":"","status":"solo","start":0.0,"end":0.1}]);
                }
                _ => {}
            }
            ctl.save().unwrap();
            match kind {
                "bad-json" => fs::write(dir.join("session.json"), "{").unwrap(),
                "other-note" => fs::write(dir.join("Markdown/회의록 개인.md"), "keep").unwrap(),
                "nested-link" => symlink(&dir, dir.join("Markdown/복사본.md")).unwrap(),
                "recent" => fs::File::options()
                    .write(true)
                    .open(dir.join("Markdown/전사문.md"))
                    .unwrap()
                    .set_modified(SystemTime::now() + Duration::from_secs(28 * 86400))
                    .unwrap(),
                "symlink" => symlink(temp.path(), dir.join("system.wav")).unwrap(),
                _ => {}
            }
            dir
        };
        let ready = fixture("ready");
        let done = fixture("done");
        let split = fixture("split");
        let exempt = fixture("exempt");
        for kind in [
            "raw",
            "partial",
            "interrupted",
            "posting",
            "invalid-time",
            "too-new",
            "missing-track",
            "short-track",
            "bad-json",
            "bad-audio",
            "invalid-riff",
            "extra",
            "other-note",
            "nested-link",
            "recent",
            "symlink",
        ] {
            fixture(kind);
        }
        let sessions = temp.path().join("Sessions");
        symlink(&ready, sessions.join(Uuid::new_v4().to_string())).unwrap();
        ctl.current = json!({});
        let now = SystemTime::now();
        let later = now + Duration::from_secs(31 * 86400);
        let mut policy = ctl.opts.clone();
        policy["autoTrashExempt"] = json!([exempt.file_name().unwrap().to_str().unwrap()]);
        ctl.sweep(&policy, later, |_| panic!("must be disabled"));
        policy["autoTrashDays"] = 30.into();
        ctl.sweep(&policy, now, |_| panic!("too soon"));
        let mut paths = vec![];
        let counts = ctl.sweep(&policy, later, |path| {
            paths.push(path.to_owned());
            if path == ready {
                Ok(())
            } else {
                Err("missing permission".to_owned())
            }
        });
        assert_eq!(counts, (1, 2));
        assert!(paths.contains(&ready) && paths.contains(&done) && paths.contains(&split));
        assert!(ready.exists() && done.exists() && exempt.exists());
        ctl.opts = policy;
        ctl.apply_startup_retention();
        assert!(ready.exists());
        let moved = temp.path().join("other");
        fs::rename(&sessions, &moved).unwrap();
        symlink(moved, sessions).unwrap();
        assert_eq!(ctl.sweep(&ctl.opts, later, |_| panic!("linked root")), (0, 1));
    }
}
