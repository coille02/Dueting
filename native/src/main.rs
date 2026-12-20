use dueting_audio::{Audio, Emit};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use uuid::Uuid;
#[cfg(target_os = "macos")]
mod desktop;
mod documents;
mod glossary;
mod terminology;
mod jira;
mod llm;
#[cfg(any(test, target_os = "macos"))]
mod update;
#[cfg(target_os = "macos")]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "headless.rs"]
mod platform;
type Res<T> = Result<T, String>;
const IO: &str = "파일을 저장하지 못했습니다. 폴더 접근 권한과 남은 용량을 확인하세요.";
const MISSING: &str = "기록을 찾을 수 없습니다.";
fn s<'a>(obj: &'a Value, key: &str) -> &'a str {
    obj[key].as_str().unwrap_or_default()
}
fn validate_url(value: &str) -> Res<String> {
    let raw = value.trim();
    let error = "인증 정보, 쿼리, /chat/completions를 제외한 HTTPS 기본 주소를 입력하세요.";
    if raw.is_empty() {
        return Ok(String::new());
    }
    let parsed = url::Url::parse(raw).map_err(|_| error)?;
    if !raw.starts_with("https://")
        || raw.starts_with("https:///")
        || raw.len() > 2048
        || !parsed.has_host()
        || raw.contains(['@', '%', '?', '#', '\\'])
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.split('/').any(|x| matches!(x, "." | ".."))
        || raw.to_ascii_lowercase().contains("/chat/completions")
    {
        return Err(error.into());
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}
fn atomic(path: &Path, data: &[u8]) -> Res<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or(IO)?).map_err(|_| IO)?;
    tmp.write_all(data)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| IO)?;
    tmp.persist(path).map_err(|_| IO)?;
    Ok(())
}
fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}
fn merge_fields(mut defaults: Value, src: &Value) -> Value {
    for (k, v) in defaults.as_object_mut().unwrap() {
        if (src[k].is_string() && v.is_string()) || (src[k].is_boolean() && v.is_boolean()) {
            *v = src[k].clone()
        }
    }
    defaults
}
struct Controller {
    home: PathBuf,
    current: Value,
    opts: Value,
    profiles: Value,
    jira: Value,
    ready: Value,
    audio: Audio,
    emit: Emit,
    cancel: Arc<AtomicBool>,
}
impl Controller {
    fn new(home: PathBuf, emit: Emit, cancel: Arc<AtomicBool>) -> Res<Self> {
        fs::create_dir_all(home.join("Sessions")).map_err(|_| IO)?;
        let file = home.join("settings.json");
        let mut saved = if file.exists() {
            read(&file).ok_or("설정 파일을 읽을 수 없습니다.")?
        } else {
            json!({})
        };
        llm::upgrade_model_lists(&mut saved);
        let mut ctl = Self {
            home,
            current: json!({}),
            opts: merge_fields(llm::defaults(), &saved["opts"]),
            profiles: if saved["profiles"].is_object() {
                saved["profiles"].clone()
            } else {
                json!({})
            },
            jira: merge_fields(jira::defaults(), &saved["jira"]),
            ready: json!({}),
            audio: Audio::new(emit.clone()),
            emit,
            cancel,
        };
        if !dueting_speech::is_quality(s(&ctl.opts, "quality")) {
            ctl.opts["quality"] = llm::defaults()["quality"].clone();
        }
        if let Some(url) = std::env::var("DUETING_BASE_URL")
            .ok()
            .and_then(|v| validate_url(&v).ok())
        {
            if !url.is_empty() && ctl.opts["baseURL"] != url {
                ctl.opts["baseURL"] = json!(url);
                ctl.select_profile()
            }
        }
        Ok(ctl)
    }
    fn send(&self, v: Value) {
        (self.emit)(v)
    }
    fn notice(&self, msg: &str) {
        self.send(json!({"type":"notice","message":msg}))
    }
    fn prefs(&self) {
        self.send(json!({"type":"prefs","opts":self.opts,"ready":self.ready,"keySource":self.key_source(),"jira":self.jira_display()}))
    }
    fn save_settings(&self) -> Res<()> {
        atomic(
            &self.home.join("settings.json"),
            json!({"opts":self.opts,"profiles":self.profiles,"modelListVersion":1,"jira":self.jira})
                .to_string()
                .as_bytes(),
        )
    }
    fn folder(&self, id: &str) -> Res<PathBuf> {
        let uuid = Uuid::parse_str(id).map_err(|_| MISSING)?;
        if uuid.to_string() != id {
            return Err(MISSING.into());
        }
        let dir = self.home.join("Sessions").join(id);
        if dir.is_symlink() {
            return Err(MISSING.into());
        }
        Ok(dir)
    }
    fn dir(&self) -> Res<PathBuf> {
        self.folder(s(&self.current, "id"))
    }
    fn load(&self, id: &str) -> Res<Value> {
        let doc = read(&self.folder(id)?.join("session.json")).ok_or(MISSING)?;
        if doc["id"] != id || !doc["rows"].is_array() {
            return Err(MISSING.into());
        }
        Ok(doc)
    }
    fn state(&self) {
        let mut history = vec![];
        if let Ok(entries) = fs::read_dir(self.home.join("Sessions")) {
            for entry in entries.flatten() {
                if let Ok(doc) = self.load(&entry.file_name().to_string_lossy()) {
                    history.push(json!({"id":doc["id"],"title":doc["title"],"created":doc["created"],"duration":doc["duration"],"state":doc["state"]}));
                }
            }
        }
        history.sort_by(|a, b| {
            b["created"]
                .as_f64()
                .partial_cmp(&a["created"].as_f64())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        self.send(
            json!({"type":"state","session":self.current,"history":history,"posted":self.posted()}),
        );
    }
    fn save(&self) -> Res<()> {
        let dir = self.dir()?;
        atomic(
            &dir.join("session.json"),
            self.current.to_string().as_bytes(),
        )?;
        if self.has_rows() {
            documents::sync(&self.current, &dir)?
        }
        Ok(())
    }
    fn has_rows(&self) -> bool {
        self.current["rows"]
            .as_array()
            .is_some_and(|r| !r.is_empty())
    }
    fn begin(&mut self, title: &str) -> Res<PathBuf> {
        self.audio.stop();
        let id = Uuid::new_v4().to_string();
        let path = self.folder(&id)?;
        fs::create_dir(&path).map_err(|_| IO)?;
        self.current = json!({"id":id,"title":title,"created":chrono::Utc::now().timestamp_millis() as f64/1000.0,
     "duration":0,"state":"raw","rows":[],"peaks":[]});
        Ok(path.join("audio.wav"))
    }
    fn ready_audio(&mut self) -> Res<()> {
        let meta = dueting_audio::info(&self.dir()?.join("audio.wav"))?;
        self.current["duration"] = meta["duration"].clone();
        self.current["peaks"] = meta["peaks"].clone();
        self.current["state"] = json!("ready");
        self.save()
    }
    fn import(&mut self, path: &Path) -> Res<()> {
        let title = path.file_stem().unwrap_or_default().to_string_lossy();
        let old = self.current.clone();
        let target = self.begin(&title)?;
        if let Err(e) = dueting_audio::import(path, &target) {
            let _ = fs::remove_dir(target.parent().unwrap());
            self.current = old;
            return Err(e);
        }
        self.ready_audio()
    }
    fn speech(&mut self, job: &str) -> Res<()> {
        let transcribing = job == "transcribe";
        if transcribing
            && self.has_rows()
            && !platform::confirm(
                "새로 전사할까요?",
                "현재 확정한 문장과 추천이 새 전사 결과로 교체됩니다. 회의록은 유지됩니다.",
            )
        {
            return Ok(());
        }
        // Keep the private dictionary and AI settings out of the ASR request.
        let mut opts = json!({"quality": self.opts["quality"], "language": self.opts["language"],
            "models": self.opts["models"]});
        if s(&opts, "models").is_empty() {
            opts["models"] = json!(self.home.join("Models"))
        }
        let mut req = json!({"job":job,"opts":opts});
        if transcribing {
            self.audio.stop();
            req["wav"] = json!(self.dir()?.join("audio.wav"))
        }
        let sidecar = std::env::current_exe()
            .map_err(|_| MISSING)?
            .with_file_name("dueting-asr");
        let checkpoint = !self.has_rows();
        let cancel = self.cancel.clone();
        let result = dueting_speech::run(&req, &sidecar, &cancel, &|e| {
            if e["type"] == "partial" {
                if checkpoint {
                    if let Some(rows) = e["rows"].as_array() {
                        let mut d = self.current.clone();
                        d["rows"] = json!(dueting_ai::compare(rows));
                        d["state"] = json!("partial");
                        d["glossaryApplied"] = false.into();
                        d["quality"] = opts["quality"].clone();
                        d["language"] = opts["language"].clone();
                        if self
                            .dir()
                            .and_then(|dir| {
                                atomic(&dir.join("session.json"), d.to_string().as_bytes())
                            })
                            .is_ok()
                        {
                            self.send(json!({"type":"count","total":rows.len()}))
                        }
                    }
                }
            } else {
                self.send(e)
            }
        });
        let result = match result {
            Ok(v) => v,
            Err(e) => {
                if transcribing && checkpoint {
                    if let Ok(d) = self.load(s(&self.current, "id")) {
                        self.current = d;
                        if self.has_rows() && self.opts["localGlossary"] == true {
                            terminology::apply(&mut self.current, &self.opts, true);
                        }
                        self.save()?;
                    }
                }
                return Err(e);
            }
        };
        if transcribing {
            let rows = result["rows"].as_array().ok_or("전사 결과가 없습니다.")?;
            self.current["rows"] = json!(dueting_ai::compare(rows));
            terminology::apply(&mut self.current, &self.opts, self.opts["localGlossary"] == true);
            self.current["state"] = json!("done");
            self.current["quality"] = opts["quality"].clone();
            self.current["language"] = opts["language"].clone();
            self.current.as_object_mut().unwrap().remove("reviewModel");
            self.save()?
        } else {
            self.ready = result["ready"].clone();
            self.prefs();
            if job == "prepare" {
                self.notice("선택한 전사 모드에 필요한 모델을 준비했습니다.")
            }
        }
        Ok(())
    }
    fn dispatch(&mut self, m: &Value) -> Res<()> {
        let action = s(m, "action");
        if self.audio.is_recording() && !matches!(action, "finish" | "pause" | "boot") {
            return Ok(());
        }
        let job = match action {
            "pick" | "retry" | "finish" => "import",
            "publish" if self.jira["mode"] == "n8n" => "n8nCreate",
            "publish" => "jiraCreate",
            "jiraCheck" if self.jira["mode"] == "n8n" => "n8nCheck",
            "boot" => "status",
            "status" | "transcribe" | "prepare" | "review" | "modelsFetch" | "ping"
            | "minutesDraft" | "minutesRevise" | "n8nSetup" | "jiraCheck" => action,
            _ => "",
        };
        if !job.is_empty() {
            self.cancel.store(false, Ordering::Release);
            self.send(json!({"type":"busy","job":job}));
        }
        let result = self.execute(m);
        if matches!(action, "pick" | "finish" | "retry" | "transcribe") {
            self.state()
        }
        if !job.is_empty() {
            self.send(json!({"type":"busy","job":""}))
        }
        result
    }
    fn execute(&mut self, m: &Value) -> Res<()> {
        let action = s(m, "action");
        let value = s(m, "value");
        match action {
            "boot" => {
                self.state();
                self.prefs();
                self.speech("status")?
            }
            "new" => {
                self.audio.stop();
                self.current = json!({});
                self.state()
            }
            "load" => {
                self.audio.stop();
                self.current = self.load(value)?;
                self.state()
            }
            "record" => {
                let wav = self.begin(
                    &chrono::Local::now()
                        .format("%-m월 %-d일 %H시 %M분 녹음")
                        .to_string(),
                )?;
                self.save()?;
                self.send(json!({"type":"pending"}));
                if let Err(e) = self.audio.record(&wav) {
                    self.send(json!({"type":"recordError","message":e}));
                    self.recover_recording()
                }
            }
            "finish" => {
                let result = self.audio.finish();
                self.send(json!({"type":"recorded"}));
                if let Err(e) = result {
                    self.recover_recording();
                    return Err(e);
                }
                self.ready_audio()?
            }
            "pause" => self.audio.pause()?,
            "retry" => self.ready_audio()?,
            "pick" => {
                if let Some(path) = platform::media() {
                    self.import(&path)?
                }
            }
            "stop" => self.audio.stop(),
            "play" => self.audio.play(
                &self.dir()?.join("audio.wav"),
                m["start"].as_f64().unwrap_or_default(),
                m["end"].as_f64(),
            )?,
            "status" | "prepare" | "transcribe" => self.speech(action)?,
            "saveGlossary" => self.save_glossary(m)?,
            "applyGlossary" | "undoGlossary" => self.update_glossary(m)?,
            "opt" if !matches!(s(m, "key"), "model" | "baseURL") => {
                let key = s(m, "key");
                match key {
                    "quality" if dueting_speech::is_quality(value) => (),
                    "language" if matches!(value, "ko" | "en" | "auto") => (),
                    "glossary" if value.encode_utf16().count() <= 2000 => (),
                    "glossary" => return Err("AI 대조용 용어는 2,000자까지 저장할 수 있습니다.".into()),
                    _ => return Err("설정값을 확인하세요.".into()),
                }
                self.opts[key] = json!(value.chars().take(2000).collect::<String>());
                self.save_settings()?;
                if key == "quality" {
                    self.speech("status")?
                } else {
                    self.prefs()
                }
            }
            "chooseCA" | "clearCA" | "chooseModels" | "defaultModels" => {
                let path = match action {
                    "chooseCA" => platform::choose_ca(),
                    "chooseModels" => platform::models(),
                    _ => Some(String::new()),
                };
                if let Some(path) = path {
                    let models = action.ends_with("Models");
                    self.opts[if models { "models" } else { "caFile" }] = json!(path);
                    self.save_settings()?;
                    if models {
                        self.speech("status")?
                    } else {
                        self.prefs()
                    }
                }
            }
            "opt" | "modelAdd" | "modelRemove" | "modelReset" | "modelsFetch" | "key"
            | "forget" | "ping" | "review" | "minutesDraft" | "minutesRevise" => {
                self.ai_action(m)?
            }
            "jiraSettings" | "jiraCA" | "jiraClearCA" | "jiraToken" | "jiraForget"
            | "jiraCheck" | "n8nSetup" | "n8nForget" | "publish" | "openIssue" => {
                self.jira_action(m)?
            }
            "rename" => {
                if !value.trim().is_empty() && self.dir().is_ok() {
                    self.current["title"] =
                        json!(value.trim().chars().take(150).collect::<String>());
                    self.save()?;
                    self.state()
                }
            }
            "edit" => {
                let row = self.current["rows"]
                    .as_array_mut()
                    .and_then(|rows| rows.iter_mut().find(|r| r["id"] == m["id"]))
                    .ok_or(MISSING)?;
                row["text"] = json!(value.chars().take(10000).collect::<String>());
                row["status"] = json!("manual");
                row["reason"] = json!("원문을 보존하고 직접 확정한 문장입니다.");
                if let Some(obj) = row.as_object_mut() {
                    obj.remove("reviewModel");
                    obj.remove("beforeGlossary");
                }
                let event = json!({"type":"saved","row":row});
                self.save()?;
                self.send(event)
            }
            "saveMinutes" | "openMarkdown" | "wikiCopy" => {
                if !self.has_rows() || m["id"] != self.current["id"] {
                    return Err(MISSING.into());
                }
                match action {
                    "saveMinutes" => {
                        if value.trim().is_empty() || value.len() > 1024 * 1024 {
                            return Err("회의록은 1MB 이하로 작성하세요.".into());
                        }
                        self.current["minutes"] = json!(value);
                        self.save()?;
                        self.send(json!({"type":"minutesSaved","id":m["id"],"minutes":value}));
                    }
                    "wikiCopy" => {
                        platform::copy(value)?;
                        self.notice("Jira 마크업을 복사했습니다.")
                    }
                    _ => {
                        self.save()?;
                        platform::open(&self.dir()?.join("Markdown").to_string_lossy())?
                    }
                }
            }
            "export" if self.has_rows() && matches!(value, "txt" | "md" | "srt" | "json") => {
                let name = format!(
                    "{}.{}",
                    s(&self.current, "title").replace(['/', ':'], "-"),
                    value
                );
                if let Some(path) = platform::export(&name, value) {
                    atomic(&path, documents::export(&self.current, value)?.as_bytes())?;
                    self.notice("전사문을 내보냈습니다.")
                }
            }
            "copy" if self.has_rows() => {
                platform::copy(&documents::export(&self.current, "txt")?)?;
                self.notice("전사문을 복사했습니다.")
            }
            "reveal" => platform::open(
                &self
                    .dir()
                    .unwrap_or_else(|_| self.home.join("Sessions"))
                    .to_string_lossy(),
            )?,
            "trash" => {
                if platform::confirm(
                    "이 기록을 휴지통으로 옮길까요?",
                    "앱에 보관된 음원과 전사문, 회의록을 함께 옮깁니다. 가져온 원본은 유지합니다.",
                ) {
                    self.audio.stop();
                    platform::remove(&self.dir()?)?;
                    self.current = json!({});
                    self.state()
                }
            }
            _ => return Err("현재 사용할 수 없는 기능입니다.".into()),
        }
        Ok(())
    }
    fn recover_recording(&mut self) {
        if self.current["state"] == "raw" && !self.audio.is_recording() {
            if let Ok(dir) = self.dir() {
                if dir.join("audio.wav").is_file() {
                    let _ = self.ready_audio();
                } else {
                    let _ = fs::remove_file(dir.join("session.json"));
                    let _ = fs::remove_dir(&dir);
                    self.current = json!({});
                }
            }
            self.state()
        }
    }
}

fn self_test() -> Res<()> {
    let home = tempfile::tempdir().map_err(|_| IO)?;
    let mut app = Controller::new(
        home.path().to_owned(),
        Arc::new(|_| {}),
        Arc::new(false.into()),
    )?;
    let wav = home.path().join("fixture.wav");
    let mut w = hound::WavWriter::create(
        &wav,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .map_err(|_| IO)?;
    for i in 0..16000 {
        w.write_sample(((i as f32 * 0.1).sin() * 8000.) as i16)
            .map_err(|_| IO)?
    }
    w.finalize().map_err(|_| IO)?;
    app.import(&wav)?;
    if app.current["duration"].as_f64().unwrap_or(0.) < 0.99 {
        return Err("오디오 길이 오류".into());
    }
    let rows = dueting_ai::compare(&[
        json!({"id":0,"start":0.0,"end":1.0,"a":"회의를 시작합니다.","b":"회의를 시작합니다."}),
    ]);
    app.current["rows"] = json!(rows);
    app.dispatch(&json!({"action":"edit","id":0,"value":"회의를 시작합니다."}))?;
    let id = app.current["id"].clone();
    app.dispatch(&json!({"action":"saveMinutes","id":id,"value":"## 안건\n테스트"}))?;
    let md = app.dir()?.join("Markdown");
    for name in ["전사문.md", "원문-A.md", "원문-B.md", "회의록.md"] {
        if !md.join(name).is_file() {
            return Err(format!("파일 생성 실패 {name}"));
        }
    }
    let doc = app.load(id.as_str().unwrap())?;
    if doc["rows"][0]["status"] != "manual" || doc["minutes"] != "## 안건\n테스트" {
        return Err(MISSING.into());
    }
    app.current["quality"] = json!("fast");
    app.current["rows"] = json!(dueting_ai::compare(&[
        json!({"id":0,"start":0.0,"end":1.0,"a":"회의를 시작합니다.","b":"","bSkipped":true}),
    ]));
    app.save()?;
    let solo = app.load(id.as_str().unwrap())?;
    if solo["rows"][0]["status"] != "solo" || solo["rows"][0]["text"] != "회의를 시작합니다."
        || md.join("원문-B.md").exists() || !md.join("원문-A.md").is_file()
    {
        return Err("단독 전사 결과를 확인할 수 없습니다.".into());
    }
    // Exercise the real command, persistence, snapshots and undo in the signed DMG.
    app.dispatch(&json!({"action":"saveGlossary","custom":"DemoPay\t데모페이\t결제","enabled":true,
                        "usePublic":true,"share":false}))?;
    let original = "데모페이에서 쿠버네티스 배포를 보류합니다.";
    app.current["rows"] = json!(dueting_ai::compare(&[
        json!({"id":0,"start":0.0,"end":1.0,"a":original,"b":"","bSkipped":true}),
    ]));
    app.dispatch(&json!({"action":"applyGlossary","id":id}))?;
    let corrected = app.load(id.as_str().unwrap())?;
    if corrected["rows"][0]["text"] != "DemoPay에서 Kubernetes 배포를 보류합니다."
        || corrected["rows"][0]["a"] != original
        || !fs::read_to_string(md.join("원문-A.md")).map_err(|_| IO)?.contains(original)
        || !fs::read_to_string(md.join("전사문.md")).map_err(|_| IO)?.contains("DemoPay")
    {
        return Err("용어 교정과 원문 보존 검증에 실패했습니다.".into());
    }
    app.dispatch(&json!({"action":"undoGlossary","id":id}))?;
    if app.current["rows"][0]["text"] != original {
        return Err("교정 되돌리기 오류".into());
    }
    println!("PASS: local glossary, original Markdown and undo");
    println!("PASS: single-model transcript, saved session and Markdown");
    println!("PASS: WAV import, local comparison, edit, Markdown and session reload");
    Ok(())
}
fn main() {
    // Make all session data private even on machines with a permissive shell umask.
    unsafe {
        libc::umask(0o077);
    }
    if std::env::args().nth(1).as_deref() == Some("--self-test") {
        if let Err(msg) = self_test() {
            eprintln!("{msg}");
            std::process::exit(1)
        }
        return;
    }
    #[cfg(target_os = "macos")]
    desktop::run();
    #[cfg(not(target_os = "macos"))]
    eprintln!("Dueting requires an Apple Silicon Mac.");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_local_roundtrip() {
        self_test().unwrap()
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn transcription_mode_survives_restart_and_respects_existing_choices() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || {
            Controller::new(tmp.path().to_owned(), Arc::new(|_| {}), Arc::new(false.into())).unwrap()
        };
        let mut app = open();
        assert_eq!(app.opts["quality"], "balanced");
        for mode in [
            "fast", "qwen", "koasr", "koasr_dual", "balanced", "light", "standard", "high",
        ] {
            app.dispatch(&json!({"action":"opt", "key":"quality", "value":mode})).unwrap();
            app = open();
            assert_eq!(app.opts["quality"], mode);
        }
        assert!(app.dispatch(&json!({"action":"opt", "key":"quality", "value":"bad"})).is_err());
        assert_eq!(open().opts["quality"], "high");
    }

    #[test]
    fn server_validation() {
        for url in [
            "http://example.com",
            "https://u:p@example.com",
            "https://example.com?key=x",
            "https://example.com/chat/completions",
            "https://example.com/../test",
        ] {
            assert!(validate_url(url).is_err())
        }
        assert_eq!(
            validate_url("https://example.com/api/").unwrap(),
            "https://example.com/api"
        );
    }
    #[test]
    fn settings_isolation() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = Controller::new(
            tmp.path().to_owned(),
            Arc::new(|_| {}),
            Arc::new(false.into()),
        )
        .unwrap();
        assert!(app.folder("../x").is_err());
        app.dispatch(&json!({"action":"modelAdd","value":"added","secret":"never-save"}))
            .unwrap();
        app.dispatch(&json!({"action":"opt","key":"baseURL","value":"https://example.invalid"}))
            .unwrap();
        assert!(!s(&app.opts, "modelIDs").contains("added"));
        let saved = fs::read_to_string(tmp.path().join("settings.json")).unwrap();
        assert!(!saved.contains("never-save"));
        assert_eq!(app.jira["mode"], "off");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn deepseek_upgrade_preserves_profiles_and_respects_later_removal() {
        let id = "DeepSeek-V4.1-Flash-1214";
        let tmp = tempfile::tempdir().unwrap();
        let full = (0..500).map(|i| format!("custom-{i}")).collect::<Vec<_>>().join("\n");
        let saved = json!({
            "opts": {"baseURL":"https://a.invalid","model":"vendor/b","modelIDs":"local\nvendor/b"},
            "profiles": {
                "https://a.invalid": {"list":"local\nvendor/b","active":"vendor/b"},
                "https://b.invalid": {"list":"other","active":"other"},
                "https://c.invalid": {"list":id,"active":id},
                "https://empty.invalid": {"list":"","active":""},
                "https://full.invalid": {"list":full,"active":"custom-499"}
            }
        });
        fs::write(tmp.path().join("settings.json"), saved.to_string()).unwrap();
        let open = || {
            Controller::new(tmp.path().to_owned(), Arc::new(|_| {}), Arc::new(false.into())).unwrap()
        };
        let switch = |app: &mut Controller, url: &str| {
            app.dispatch(&json!({"action":"opt","key":"baseURL","value":url})).unwrap();
        };
        let mut app = open();
        switch(&mut app, "https://a.invalid");
        assert_eq!(app.opts["modelIDs"], format!("local\nvendor/b\n{id}"));
        assert_eq!(app.opts["model"], "vendor/b");
        app.dispatch(&json!({"action":"modelRemove","value":id})).unwrap();
        drop(app);

        let mut app = open();
        let other = format!("other\n{id}");
        for (url, list, selected) in [
            ("https://a.invalid", "local\nvendor/b", "vendor/b"),
            ("https://b.invalid", other.as_str(), "other"),
            ("https://c.invalid", id, id),
            ("https://empty.invalid", "", ""),
            ("https://full.invalid", full.as_str(), "custom-499"),
        ] {
            switch(&mut app, url);
            assert_eq!(s(&app.opts, "modelIDs"), list, "{url}");
            assert_eq!(s(&app.opts, "model"), selected, "{url}");
        }
    }
}
