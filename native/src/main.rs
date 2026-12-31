use dueting_audio::{Audio, Emit};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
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
mod comparison;
mod documents;
mod transcription;
mod governance;
mod history;
mod privacy;
mod speakers;
#[cfg(any(test, target_os = "macos"))]
mod system_audio;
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
    session_digest: std::cell::Cell<Option<[u8; 32]>>,
    retry_version: Option<String>,
    opts: Value,
    profiles: Value,
    jira: Value,
    ready: Value,
    audio: Audio,
    #[cfg(target_os = "macos")]
    system: Option<system_audio::Recorder>,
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
            session_digest: std::cell::Cell::new(None),
            retry_version: None,
            opts: merge_fields(llm::defaults(), &saved["opts"]),
            profiles: if saved["profiles"].is_object() {
                saved["profiles"].clone()
            } else {
                json!({})
            },
            jira: merge_fields(jira::defaults(), &saved["jira"]),
            ready: json!({}),
            audio: Audio::new(emit.clone()),
            #[cfg(target_os = "macos")]
            system: None,
            emit,
            cancel,
        };
        // Pre-11 profiles retain the dictionary. Each pronunciation must be
        // approved explicitly before it can alter a transcript automatically.
        ctl.opts["trustedAliases"] = glossary::restored_pairs(
            s(&ctl.opts, "customGlossary"),
            &saved["opts"]["trustedAliases"],
            ctl.opts["publicGlossary"] == true,
        );
        if !dueting_speech::is_quality(s(&ctl.opts, "quality")) {
            ctl.opts["quality"] = json!(match s(&ctl.opts, "quality") {
                "balanced" => "koasr_balanced",
                "koasr_dual" | "high" | "standard" | "light" => "koasr_high",
                _ => "koasr",
            });
        }
        if !matches!(s(&ctl.opts, "transcriptMode"), "clean" | "verbatim") {
            ctl.opts["transcriptMode"] = "clean".into();
        }
        if let Some(url) = std::env::var("DUETING_BASE_URL")
            .ok()
            .and_then(|v| validate_url(&v).ok())
        {
            if !url.is_empty() && ctl.opts["baseURL"] != url {
                ctl.remember_profile();
                ctl.opts["baseURL"] = json!(url);
                ctl.select_profile()
            }
        }
        governance::initialize(&mut ctl.opts, &saved["opts"])?;
        if ctl.opts["shareGlossary"] == true && saved["opts"]["allowedHints"].is_string() {
            ctl.opts["allowedHints"] = saved["opts"]["allowedHints"].clone();
        } else {
            ctl.opts["shareGlossary"] = false.into();
            ctl.opts["allowedHints"] = "".into();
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
        self.send(json!({"type":"prefs","speakerSupport":true,"opts":self.opts,"ready":self.ready,"keySource":self.key_source(),"jira":self.jira_display()}))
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
        let dir = self.sessions_dir()?.join(id);
        if dir.is_symlink() {
            return Err(MISSING.into());
        }
        Ok(dir)
    }
    fn dir(&self) -> Res<PathBuf> {
        self.folder(s(&self.current, "id"))
    }
    fn session_file(&self, id: &str) -> Res<fs::File> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.folder(id)?.join("session.json"))
            .map_err(|_| MISSING)?;
        if !file.metadata().is_ok_and(|m| m.is_file() && m.nlink() == 1) {
            return Err(MISSING.into());
        }
        Ok(file)
    }
    fn session_hash(mut file: &fs::File) -> Res<[u8; 32]> {
        let mut digest = Sha256::new();
        std::io::copy(&mut file, &mut digest).map_err(|_| MISSING)?;
        Ok(digest.finalize().into())
    }
    fn parse_session(id: &str, file: fs::File) -> Res<Value> {
        let doc: Value = serde_json::from_reader(std::io::BufReader::new(file)).map_err(|_| MISSING)?;
        if doc["id"] != id || !doc["rows"].is_array() {
            return Err(MISSING.into());
        }
        Ok(doc)
    }
    fn load(&self, id: &str) -> Res<Value> {
        Self::parse_session(id, self.session_file(id)?)
    }
    fn input_device(&self) {
        self.send(json!({"type":"inputDevice","name":dueting_audio::default_input_name()}))
    }
    fn history(&self) -> Vec<Value> {
        let mut history = vec![];
        if let Some(entries) = self.sessions_dir().ok().and_then(|dir| fs::read_dir(dir).ok()) {
            for entry in entries.flatten() {
                if let Ok(doc) = self.load(&entry.file_name().to_string_lossy()) {
                    history.push(json!({"id":doc["id"],"title":doc["title"],"created":doc["created"],"duration":doc["duration"],"state":doc["state"],"recordingInterrupted":doc["recordingInterrupted"],
                        "hasAudio": self.folder(s(&doc,"id")).is_ok_and(|p|p.join("audio.wav").is_file()),
                        "hasText":doc["rows"].as_array().is_some_and(|r| !r.is_empty()),"hasMinutes":!s(&doc,"minutes").is_empty()}));
                }
            }
        }
        history.sort_by(|a, b| {
            b["created"]
                .as_f64()
                .partial_cmp(&a["created"].as_f64())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        history
    }
    fn state(&self) {
        self.send(
            json!({"type":"state","session":self.current,"tracks":self.available_tracks(),"history":self.history(),"posted":self.posted(),
                "sourceVersion":documents::version(&self.current),"minutesStale":documents::minutes_stale(&self.current)}),
        );
    }
    fn check_session(&self) -> Res<()> {
        if let Some(expected) = self.session_digest.get() {
            let file = self.session_file(s(&self.current, "id"))?;
            if Self::session_hash(&file)? != expected {
                return Err(documents::CHANGED.into());
            }
        } else if self.dir()?.join("session.json").try_exists().map_err(|_| IO)? {
            return Err(documents::CHANGED.into());
        }
        Ok(())
    }
    fn write_session(&self, doc: &Value) -> Res<()> {
        let bytes = doc.to_string();
        self.check_session()?;
        atomic(&self.dir()?.join("session.json"), bytes.as_bytes())?;
        self.session_digest.set(Some(Sha256::digest(bytes).into()));
        Ok(())
    }
    fn commit_session(&mut self, next: Value) -> Res<()> {
        self.write_session(&next)?;
        self.current = next;
        Ok(())
    }
    fn save_transcript(&mut self, next: Value) -> Res<()> {
        self.commit_session(next)?;
        self.state();
        documents::sync(&self.current, &self.dir()?)
    }
    fn save(&self) -> Res<()> {
        self.write_session(&self.current)?;
        if self.has_rows() {
            documents::sync(&self.current, &self.dir()?)?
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
        self.session_digest.set(None);
        self.current = json!({"id":id,"title":title,"created":chrono::Utc::now().timestamp_millis() as f64/1000.0,
     "duration":0,"state":"raw","rows":[],"peaks":[]});
        Ok(path.join("audio.wav"))
    }
    fn ready_audio(&mut self) -> Res<()> {
        let wav = self.dir()?.join("audio.wav");
        #[cfg(any(test, target_os="macos"))]
        if self.current["recordingInterrupted"] == true {
            if self.current["separateTracks"] == true {
                if system_audio::recover_tracks(&wav).is_err() {
                    self.notice("분리 녹음이 일부만 저장됐습니다. 녹음 폴더에서 각 파일을 확인하세요.");
                }
            } else if self.current["systemAudio"] == true && transcription::track_size(&wav, true).is_err() {
                self.notice("녹음 파일의 마지막 구간을 복구하지 못했습니다.");
            }
        }
        let meta = dueting_audio::info(&wav)?;
        self.current["duration"] = meta["duration"].clone();
        self.current["peaks"] = meta["peaks"].clone();
        self.current["state"] = json!("ready");
        self.save()
    }
    fn import(&mut self, path: &Path) -> Res<()> {
        let title = path.file_stem().unwrap_or_default().to_string_lossy();
        let old = self.current.clone();
        let digest = self.session_digest.get();
        let target = self.begin(&title)?;
        if let Err(e) = dueting_audio::import_with_tracks(path, &target, |tracks| {
            platform::confirm("오디오 트랙을 합칠까요?", &format!("오디오 트랙이 {tracks}개입니다. 참석자 음성을 빠뜨리지 않도록 같은 시간대의 소리를 합칩니다. 배경음과 다른 언어 트랙이 함께 들어갈 수 있습니다."))
        }) {
            let _ = fs::remove_dir(target.parent().unwrap());
            self.current = old;
            self.session_digest.set(digest);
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
                "직접 확정한 문장이나 화자가 있으면 기존 전사문을 Markdown 폴더에 따로 보관합니다. 화면의 전사 구간은 새 결과로 교체되고 회의록은 유지됩니다.",
            )
        {
            return Ok(());
        }
        // Keep the private dictionary and AI settings out of the ASR request.
        let mut opts = json!({"quality":self.opts["quality"], "language":self.opts["language"],
            "transcriptMode":self.opts["transcriptMode"], "models":self.opts["models"]});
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
        let started = std::time::Instant::now();
        let terms = if transcribing && opts["quality"] == "koasr_balanced" && self.opts["reviewGlossary"] == true {
            terminology::review_dictionary(&self.opts)
        } else {
            None
        };
        let result = dueting_speech::run_with_review(&req, &sidecar, &cancel, &|e| {
            if e["type"] == "partial" {
                if checkpoint {
                    if let Some(rows) = e["rows"].as_array() {
                        let mut d = self.current.clone();
                        d["rows"] = json!(dueting_ai::compare(rows));
                        d["state"] = json!("partial");
                        d["asrStats"] = Value::Null;
                        d["glossaryApplied"] = false.into();
                        transcription::stamp(&mut d, &opts);
                        if self.write_session(&d).is_ok() {
                            self.send(json!({"type":"count","total":rows.len()}))
                        }
                    }
                }
            } else {
                self.send(e)
            }
        }, &|text| terms.as_ref().is_some_and(|dict| dict.needs_review(text)));
        let mut result = match result {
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
            let rows = result["rows"].as_array_mut().ok_or("전사 결과가 없습니다.")?;
            self.check_session()?;
            if self.has_rows() {
                documents::before_retranscription(&self.current, &self.dir()?, rows)?;
            }
            self.mark_repeated_audio(&opts, rows);
            self.current["rows"] = json!(dueting_ai::compare(rows));
            self.current["asrStats"] = transcription::stats(&result, started.elapsed(), terms.is_some());
            terminology::apply(&mut self.current, &self.opts, self.opts["localGlossary"] == true);
            self.current["state"] = json!("done");
            transcription::stamp(&mut self.current, &opts);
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
    fn is_recording(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.system.as_ref().is_some_and(|r| r.active()) { return true; }
        self.audio.is_recording()
    }
    fn start_capture(&mut self, wav: &Path, system: bool) -> Res<()> {
        if system {
            #[cfg(target_os = "macos")]
            {
                self.system = Some(system_audio::Recorder::start(wav, self.emit.clone(), self.current["separateTracks"] == true)?);
                return Ok(());
            }
            #[cfg(not(target_os = "macos"))]
            return Err("시스템 오디오는 macOS에서만 지원합니다.".into());
        }
        self.audio.record(wav)
    }
    fn finish_capture(&mut self) -> Res<()> {
        #[cfg(target_os = "macos")]
        if let Some(recorder) = self.system.take() { return recorder.finish(); }
        self.audio.finish()
    }
    fn pause_capture(&mut self) -> Res<()> {
        #[cfg(target_os = "macos")]
        if let Some(recorder) = &mut self.system { return recorder.pause(); }
        self.audio.pause()
    }
    fn dispatch(&mut self, m: &Value) -> Res<()> {
        let action = s(m, "action");
        if self.is_recording() && !matches!(action, "finish" | "pause" | "boot") {
            return Ok(());
        }
        let job = match action {
            "pick" | "retry" | "finish" => "import",
            "publish" if self.jira["mode"] == "n8n" => "n8nCreate",
            "publish" => "jiraCreate",
            "jiraCheck" if self.jira["mode"] == "n8n" => "n8nCheck",
            "boot" => "status",
            "status" | "transcribe" | "prepare" | "review" | "modelsFetch" | "ping"
            | "minutesDraft" | "minutesRevise" | "suggestSpeakers" | "n8nSetup" | "jiraCheck" | "compareStyles" => action,
            _ => "",
        };
        if !job.is_empty() {
            self.cancel.store(false, Ordering::Release);
            self.send(json!({"type":"busy","job":job}));
        }
        let result = match self.execute(m) {
            Err(message) if matches!(action, "minutesDraft" | "minutesRevise") => {
                self.send(json!({"type":"minutesError","id":m["id"],"message":message}));
                Ok(())
            }
            result => result,
        };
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
        if action != "saveMinutes" {
            self.retry_version = None;
        }
        governance::check(action, &self.opts, &self.jira)?;
        match action {
            "saveGovernance" => self.save_governance(m)?,
            "compareStyles" => self.compare_styles(m)?,
            "suggestSpeakers" | "saveSpeakers" => self.speaker_action(m)?,
            "maskText" => {
                if value.len() > 1024 * 1024 { return Err("1MB 이하의 본문을 선택하세요.".into()); }
                self.send(json!({"type":"masked","nonce":m["nonce"],"text":privacy::redact(value)}));
            }
            "inputDevice" => self.input_device(),
            "boot" => {
                self.state();
                self.input_device();
                self.prefs();
                self.speech("status")?
            }
            "new" => {
                self.audio.stop();
                self.current = json!({});
                self.input_device();
                self.state()
            }
            "load" => {
                self.audio.stop();
                use std::io::Seek;
                let mut file = self.session_file(value)?;
                let digest = Self::session_hash(&file)?;
                file.rewind().map_err(|_| MISSING)?;
                self.current = Self::parse_session(value, file)?;
                self.session_digest.set(Some(digest));
                self.state()
            }
            "record" => {
                let wav = self.begin(
                    &chrono::Local::now()
                        .format("%-m월 %-d일 %H시 %M분 녹음")
                        .to_string(),
                )?;
                let system = m["systemAudio"] == true;
                self.current["systemAudio"] = json!(system);
                self.current["separateTracks"] = json!(system && m["separateTracks"] == true);
                self.save()?;
                self.send(json!({"type":"pending","systemAudio":system,"separateTracks":self.current["separateTracks"]}));
                if let Err(e) = self.start_capture(&wav, system) {
                    self.send(json!({"type":"recordError","message":e}));
                    self.recover_recording()
                }
            }
            "finish" => {
                let result = self.finish_capture();
                self.send(json!({"type":"recorded"}));
                if let Err(e) = result {
                    self.recover_recording();
                    return Err(e);
                }
                self.ready_audio()?
            }
            "pause" => self.pause_capture()?,
            "retry" if self.current["state"] == "raw" => {
                self.current["recordingInterrupted"] = json!(true);
                self.ready_audio()?;
            }
            "pick" => {
                if let Some(path) = platform::media() {
                    self.import(&path)?
                }
            }
            "stop" => self.audio.stop(),
            "play" => self.audio.play(
                &self.playback_file(m)?,
                m["start"].as_f64().unwrap_or_default(),
                m["end"].as_f64(),
            )?,
            "transcribe" if !self.current["id"].is_string() || self.current["id"] != m["id"] => return Err(MISSING.into()),
            "status" | "prepare" | "transcribe" => self.speech(action)?,
            "saveGlossary" => self.save_glossary(m)?,
            "applyGlossary" | "undoGlossary" => self.update_glossary(m)?,
            "opt" if !matches!(s(m, "key"), "model" | "baseURL" | "minutesFallback") => {
                let key = s(m, "key");
                match key {
                    "quality" if dueting_speech::is_quality(value) => (),
                    "language" if matches!(value, "ko" | "en" | "auto") => (),
                    "transcriptMode" if matches!(value, "clean" | "verbatim") => (),
                    "reviewGlossary" if m["value"].is_boolean() => (),
                    "glossary" if value.encode_utf16().count() <= 2000 => (),
                    "glossary" => return Err("AI 대조용 용어는 2,000자까지 저장할 수 있습니다.".into()),
                    _ => return Err("설정값을 확인하세요.".into()),
                }
                let old = std::mem::replace(&mut self.opts[key], m["value"].clone());
                if let Err(err) = self.save_settings() {
                    self.opts[key] = old;
                    self.prefs();
                    return Err(err);
                }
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
            "edit" if m["sessionId"] != self.current["id"] => {
                return Err("다른 회의로 전환되어 변경을 저장하지 않았습니다.".into());
            }
            "edit" => {
                if value.trim().is_empty() || value.chars().count() > 10_000 {
                    return Err("확정할 문장을 1자 이상 10,000자 이내로 작성하세요.".into());
                }
                let mut next = self.current.clone();
                let row = next["rows"]
                    .as_array_mut()
                    .and_then(|rows| rows.iter_mut().find(|r| r["id"] == m["id"]))
                    .ok_or(MISSING)?;
                row["text"] = json!(value);
                row["status"] = json!("manual");
                row["reason"] = json!("원문을 보존하고 직접 확정한 문장입니다.");
                if let Some(obj) = row.as_object_mut() {
                    obj.remove("reviewModel");
                    obj.remove("beforeGlossary");
                    obj.remove("glossarySuggestion");
                }
                let mut event = json!({"type":"saved","sessionId":m["sessionId"],"row":row});
                self.commit_session(next)?;
                event["sourceVersion"] = json!(documents::version(&self.current));
                event["minutesStale"] = json!(documents::minutes_stale(&self.current));
                self.send(event);
                documents::sync(&self.current, &self.dir()?)?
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
                        let mut next = self.current.clone();
                        if self.retry_version.as_deref() == Some(s(m, "sourceVersion")) {
                            let mut retry = m.clone();
                            retry["sourceVersion"] = documents::version(&next).into();
                            documents::set_minutes(&mut next, &retry)?;
                        } else {
                            documents::set_minutes(&mut next, m)?;
                        }
                        self.commit_session(next)?;
                        let mut event = json!({"type":"minutesSaved","id":m["id"],"minutes":value,
                            "sourceVersion":documents::version(&self.current),"minutesStale":documents::minutes_stale(&self.current)});
                        if let Some(stats) = self.current.get("minutesStats") {
                            event["minutesStats"] = stats.clone();
                        }
                        if let Some(review) = self.current.get("minutesReview") {
                            event["minutesReview"] = review.clone();
                        }
                        self.retry_version = None;
                        if self.dir().and_then(|dir| documents::sync(&self.current, &dir)).is_err() {
                            let error = "회의 기록에 저장했지만 Markdown 파일을 쓰지 못했습니다. 폴더 권한과 남은 용량을 확인한 후 다시 저장하세요.";
                            self.retry_version = Some(s(m, "sourceVersion").to_owned());
                            event["markdownError"] = error.into();
                            self.send(event);
                            return Err(error.into());
                        }
                        self.send(event);
                    }
                    "wikiCopy" => {
                        platform::copy(value)?;
                        self.notice("Jira 마크업을 복사했습니다.")
                    }
                    _ => {
                        let path = self.dir()?.join("Markdown");
                        if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                            return Err(MISSING.into());
                        }
                        platform::open(&path.to_string_lossy())?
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
            "revealStorage" => platform::open(self.sessions_dir()?.to_str().ok_or(MISSING)?)?,
            action if history::handles(action) => {
                self.record_action(m, platform::confirm, platform::remove, platform::reveal)?
            }
            _ => return Err("현재 사용할 수 없는 기능입니다.".into()),
        }
        Ok(())
    }
    fn recover_recording(&mut self) {
        if self.current["state"] == "raw" && !self.is_recording() {
            #[cfg(target_os = "macos")]
            { self.system = None; }
            if let Ok(dir) = self.dir() {
                if dir.join("audio.wav").is_file() || (self.current["separateTracks"] == true
                    && (dir.join("microphone.wav").is_file() || dir.join("system.wav").is_file())) {
                    self.current["recordingInterrupted"] = json!(true);
                    if self.ready_audio().is_err() {
                        if self.save().is_err() {
                            self.notice("녹음 상태를 저장하지 못했습니다. 디스크 여유 공간을 확인하세요.");
                        } else {
                            self.notice("녹음이 중단되어 재생 가능한 구간을 확인하지 못했습니다.");
                        }
                    }
                } else if self.check_session().is_ok() {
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
    app.opts["quality"] = json!("koasr_balanced");
    app.save_settings()?;
    let settings = home.path().join("settings.json");
    let before_import = fs::read(&settings).map_err(|_| IO)?;
    app.import(&wav)?;
    if app.opts["quality"] != "koasr_balanced" || fs::read(&settings).map_err(|_| IO)? != before_import {
        return Err("파일을 가져오는 동안 기본 전사 설정이 변경됐습니다.".into());
    }
    if app.current["duration"].as_f64().unwrap_or(0.) < 0.99 {
        return Err("오디오 길이 오류".into());
    }
    let rows = dueting_ai::compare(&[
        json!({"id":0,"start":0.0,"end":1.0,"a":"회의를 시작합니다.","b":"회의를 시작합니다."}),
    ]);
    app.current["rows"] = json!(rows);
    let id = app.current["id"].clone();
    app.dispatch(&json!({"action":"edit","sessionId":id,"id":0,"value":"회의를 시작합니다."}))?;
    app.dispatch(&json!({"action":"saveMinutes","id":id,"sourceVersion":documents::version(&app.current),"value":"## 안건\n테스트"}))?;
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
                        "usePublic":true,"share":false,"trustedAliases":["DemoPay\t데모페이"]}))?;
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
    // A new pronunciation is local until explicitly accepted, even with
    // local correction enabled. Reopen before accepting to test persistence.
    app.dispatch(&json!({"action":"saveGlossary","custom":"DemoPay\t데모페이\t결제",
                        "enabled":true,"usePublic":false,"share":false}))?;
    app.dispatch(&json!({"action":"applyGlossary","id":id}))?;
    let pending = app.load(id.as_str().unwrap())?;
    let proposed = "DemoPay에서 쿠버네티스 배포를 보류합니다.";
    if pending["rows"][0]["text"] != original
        || pending["rows"][0]["glossarySuggestion"] != proposed
        || documents::export(&pending,"json")?.contains("DemoPay")
        || documents::export(&pending,"md")?.contains("DemoPay")
    {
        return Err("용어 제안과 확정 전사문 분리 검증에 실패했습니다.".into());
    }
    app.dispatch(&json!({"action":"edit","sessionId":id,"id":0,"value":proposed}))?;
    app.dispatch(&json!({"action":"undoGlossary","id":id}))?;
    let accepted = app.load(id.as_str().unwrap())?;
    if accepted["rows"][0]["text"] != proposed
        || accepted["rows"][0]["a"] != original
        || accepted["rows"][0]["status"] != "manual"
        || accepted["rows"][0].get("glossarySuggestion").is_some()
    {
        return Err("직접 확정한 제안을 보존하지 못했습니다.".into());
    }
    println!("PASS: local proposal, private export and manual confirmation");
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
    fn interrupted_recordings_keep_their_warning_even_without_playable_frames() {
        let dir = tempfile::tempdir().unwrap();
        let open = || Controller::new(dir.path().into(), Arc::new(|_| {}), Arc::new(false.into())).unwrap();
        let mut app = open();
        for seconds in [1, 0] {
            let path = app.begin("녹음").unwrap();
            let id = s(&app.current, "id").to_owned();
            app.save().unwrap();
            let spec = hound::WavSpec { channels: 1, sample_rate: 16000, bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int };
            let mut wav = hound::WavWriter::create(path, spec).unwrap();
            for _ in 0..seconds * 16000 { wav.write_sample(10i16).unwrap(); }
            wav.finalize().unwrap();
            app.recover_recording();
            let restored = open().load(&id).unwrap();
            assert_eq!(restored["recordingInterrupted"], true);
            assert_eq!(restored["state"], if seconds == 0 { "raw" } else { "ready" });
            assert_eq!(restored["duration"].as_f64(), Some(seconds as f64));
        }
    }

    #[test]
    fn interrupted_mixed_capture_recovers_frames_before_the_first_checkpoint() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = Controller::new(tmp.path().into(), Arc::new(|_| {}), Arc::new(false.into())).unwrap();
        let path = app.begin("중단").unwrap();
        app.current["systemAudio"] = true.into();
        app.save().unwrap();
        let spec = hound::WavSpec { channels: 1, sample_rate: 16000, bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int };
        hound::WavWriter::create(&path, spec).unwrap().finalize().unwrap();
        fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(&[1; 16000]).unwrap();
        app.recover_recording();
        assert_eq!(app.current["recordingInterrupted"],true);
        assert_eq!(app.current["duration"],0.5);
    }

    #[test]
    fn reject_queued_transcription_after_switching_meetings() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = Controller::new(tmp.path().into(), Arc::new(|_| {}), Arc::new(false.into())).unwrap();
        app.begin("앞 회의").unwrap();
        let command = json!({"action":"transcribe","id":app.current["id"]});
        app.begin("다음 회의").unwrap();
        assert_eq!(app.dispatch(&command).unwrap_err(),MISSING);
    }

    #[test]
    fn koasr_settings_survive_reopening_and_ignore_bad_saved_values() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || Controller::new(tmp.path().into(), Arc::new(|_| {}), Arc::new(false.into())).unwrap();
        let mut app = open();
        assert_eq!(app.opts["transcriptMode"], "clean");
        assert_eq!(app.opts["reviewGlossary"], true);
        let set = |key: &str, value: Value| json!({"action":"opt","key":key,"value":value});
        app.dispatch(&set("transcriptMode",json!("verbatim"))).unwrap();
        app.dispatch(&set("reviewGlossary",json!(false))).unwrap();
        assert!(app.dispatch(&set("reviewGlossary",json!("false"))).is_err());
        assert!(app.dispatch(&set("transcriptMode",json!("other"))).is_err());
        let restored = open();
        assert_eq!(restored.opts["transcriptMode"], "verbatim");
        assert_eq!(restored.opts["reviewGlossary"], false);
        assert_eq!(restored.opts["localGlossary"], false);
        app.opts["transcriptMode"] = json!("old");
        app.save_settings().unwrap();
        assert_eq!(open().opts["transcriptMode"], "clean");
    }

    #[test]
    fn playback_is_limited_to_tracks_present_in_the_selected_meeting() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = Controller::new(tmp.path().into(), Arc::new(|_| {}), Arc::new(false.into())).unwrap();
        let path = app.begin("온라인 회의").unwrap();
        let m = json!({"track":"microphone","id":app.current["id"]});
        assert_eq!(app.playback_file(&json!({})).unwrap(), path);
        let mic = path.with_file_name("microphone.wav");
        fs::write(&mic, [0u8;64]).unwrap();
        assert!(app.playback_file(&m).is_err());
        app.current["separateTracks"] = true.into();
        assert!(app.playback_file(&m).is_err());
        let spec = hound::WavSpec { channels:1,sample_rate:16000,bits_per_sample:16,sample_format:hound::SampleFormat::Int };
        let mut wav = hound::WavWriter::create(&mic,spec).unwrap();
        wav.write_sample(42i16).unwrap();
        wav.finalize().unwrap();
        assert_eq!(app.playback_file(&m).unwrap(),mic);
        let system = path.with_file_name("system.wav");
        std::os::unix::fs::symlink(&mic, &system).unwrap();
        assert!(app.playback_file(&json!({"id":app.current["id"],"track":"system"})).is_err());
        assert!(app.playback_file(&json!({"id":"stale","track":"microphone"})).is_err());
        assert!(app.playback_file(&json!({"id":app.current["id"],"track":"../other"})).is_err());
        assert_eq!(app.available_tracks(),json!(["microphone"]));
    }

    #[test]
    fn full_local_roundtrip() {
        self_test().unwrap()
    }

    #[test]
    fn blocked_minutes_actions_report_to_the_requesting_editor_only() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let emit: Emit = Arc::new(move |event| tx.send(event).unwrap());
        let mut app = Controller::new(dir.path().into(), emit, Arc::new(false.into())).unwrap();
        app.current = json!({"id":"other","minutes":"직접 편집"});
        app.opts["allowedOrigins"] = "https://allowed.invalid".into();
        app.opts["baseURL"] = "https://blocked.invalid".into();
        for action in ["minutesDraft", "minutesRevise"] {
            app.dispatch(&json!({"action":action,"id":"original","value":"비공개"}))
                .unwrap();
            let events = rx.try_iter().collect::<Vec<_>>();
            assert_eq!(events.len(), 3);
            assert_eq!(events[0], json!({"type":"busy","job":action}));
            assert_eq!(events[1]["type"], "minutesError");
            assert_eq!(events[1]["id"], "original");
            assert!(s(&events[1], "message").contains("허용 목록"));
            assert!(!events[1].to_string().contains("비공개"));
            assert_eq!(events[2], json!({"type":"busy","job":""}));
            assert_eq!(app.current["minutes"], "직접 편집");
        }
        assert!(app
            .dispatch(&json!({"action":"review","id":"other"}))
            .is_err());
    }

    fn meeting_session(home: &Path, emit: Emit) -> Controller {
        let mut app = Controller::new(home.into(), emit, Arc::new(false.into())).unwrap();
        app.begin("운영 회의").unwrap();
        app.current["state"] = "done".into();
        app.current["rows"] = json!([{"id":0,"text":"자료 전달","status":"manual","start":0,"end":5}]);
        app.save().unwrap();
        app
    }

    #[test]
    fn restored_session_survives_transcript_and_speaker_edits() {
        let home = tempfile::tempdir().unwrap();
        let mut app = meeting_session(home.path(), Arc::new(|_| {}));
        let id = app.current["id"].clone();
        let version = documents::version(&app.current);
        let mut restored = app.current.clone();
        restored["minutes"] = "복원한 회의록".into();
        restored["minutesReview"] = json!({"tasks":["자료 전달 〔근거 00:00:00〕 | 미기재 | 미기재"],"items":[]});
        let path = app.dir().unwrap().join("session.json");
        atomic(&path, restored.to_string().as_bytes()).unwrap();
        for action in [
            #[cfg(not(target_os = "macos"))]
            json!({"action":"openMarkdown","id":id}),
            json!({"action":"edit","sessionId":id,"id":0,"value":"자료 전달 완료"}),
            json!({"action":"saveSpeakers","id":id,"sourceVersion":version,"labels":[{"id":0,"speaker":"수진","overlap":false}]}),
            json!({"action":"undoGlossary","id":id}),
        ] {
            assert!(app.dispatch(&action).is_err(), "{action}");
            assert_eq!(read(&path).unwrap()["minutes"], restored["minutes"]);
            assert_eq!(read(&path).unwrap()["minutesReview"], restored["minutesReview"]);
            assert_eq!(app.current["rows"], restored["rows"]);
        }
        app.dispatch(&json!({"action":"load","value":id})).unwrap();
        app.dispatch(&json!({"action":"edit","sessionId":id,"id":0,"value":"확정"})).unwrap();
        let after = read(&path).unwrap();
        assert_eq!(after["rows"][0]["text"], "확정");
        assert_eq!(after["minutesReview"], restored["minutesReview"]);
    }

    #[test]
    fn markdown_retry_keeps_edits_and_rejects_unrelated_revisions() {
        for retry in ["event", "queued", "reopened", "restored"] {
            let home = tempfile::tempdir().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let mut app = meeting_session(home.path(), Arc::new(move |e| tx.send(e).unwrap()));
            let dir = app.dir().unwrap();
            let md = dir.join("Markdown/회의록.md");
            fs::create_dir(&md).unwrap();
            let id = app.current["id"].clone();
            let mut msg = json!({"action":"saveMinutes","id":id,"sourceVersion":documents::version(&app.current),
                "value":"첫 저장","minutesReview":{"tasks":["자료 전달 〔근거 00:00:00〕 | 미기재 | 미기재"],"items":[]}});
            let original = msg.clone();
            assert!(app.dispatch(&msg).is_err());
            let saved = app.load(id.as_str().unwrap()).unwrap();
            assert_eq!(saved["minutes"], msg["value"]);
            assert_eq!(saved["minutesReview"], msg["minutesReview"]);
            let event = rx.try_iter().find(|e| e["type"] == "minutesSaved").unwrap();
            assert!(!s(&event, "markdownError").is_empty());
            assert_eq!(event["sourceVersion"], documents::version(&saved));
            fs::remove_dir(&md).unwrap();
            msg["value"] = "추가 편집".into();
            match retry {
                "event" => msg["sourceVersion"] = event["sourceVersion"].clone(),
                "reopened" => {
                    app.dispatch(&json!({"action":"new"})).unwrap();
                    app.dispatch(&json!({"action":"load","value":id})).unwrap();
                    assert_eq!(app.dispatch(&msg).unwrap_err(), documents::CHANGED);
                    continue;
                }
                "restored" => {
                    let mut other = saved;
                    other["minutes"] = "복원본".into();
                    atomic(&dir.join("session.json"), other.to_string().as_bytes()).unwrap();
                    assert_eq!(app.dispatch(&msg).unwrap_err(), documents::CHANGED);
                    assert_eq!(app.load(id.as_str().unwrap()).unwrap()["minutes"], "복원본");
                    continue;
                }
                _ => {}
            }
            app.dispatch(&msg).unwrap();
            let event = rx.try_iter().find(|e| e["type"] == "minutesSaved").unwrap();
            assert!(event.get("markdownError").is_none());
            assert!(fs::read_to_string(md).unwrap().contains("추가 편집"));
            assert_eq!(app.dispatch(&original).unwrap_err(), documents::CHANGED);
        }
    }

    #[test]
    fn minutes_review_survives_reopen_and_stays_out_of_exports() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let emit: Emit = Arc::new(move |event| tx.send(event).unwrap());
        let mut app = Controller::new(dir.path().into(), emit, Arc::new(false.into())).unwrap();
        app.begin("주간 회의").unwrap();
        app.current["state"] = "done".into();
        app.current["rows"] = json!([{"id":8,"text":"논의","status":"manual","start":0,"end":2}]);
        app.save().unwrap();

        let id = app.current["id"].clone();
        let review = json!({
            "tasks":["비공개 점검 〔근거 00:00:00〕 | 개발팀 | 금요일",
                     "비공개 보고 〔원문 대조 필요〕 | 미기재 | 미기재"],
            "items":[{"section":"결정 사항","reason":"확인 필요","rows":[0],"text":"비공개 제안"},
                     {"section":"논의 내용","reason":"근거 없음","rows":[]}]
        });
        let notes = "## 논의 내용\n- 직접 편집";
        let save = json!({"action":"saveMinutes","id":id,"sourceVersion":documents::version(&app.current),
            "value":notes,"minutesReview":review});
        app.dispatch(&save).unwrap();
        let saved = rx.try_iter().find(|e| e["type"] == "minutesSaved").unwrap();
        assert_eq!(saved["minutesReview"], review);
        app.dispatch(&json!({"action":"new"})).unwrap();
        app.dispatch(&json!({"action":"load","value":id})).unwrap();
        let reopened = rx.try_iter().find(|e| e["session"]["id"] == id).unwrap();
        assert_eq!(reopened["session"]["minutesReview"], review);
        assert_eq!(reopened["session"]["minutes"], notes);
        assert_eq!(reopened["sourceVersion"], saved["sourceVersion"]);
        assert_eq!(reopened["minutesStale"], false);
        let md = app.dir().unwrap().join("Markdown/회의록.md");
        assert_eq!(
            fs::read_to_string(&md).unwrap(),
            format!("# 회의록 · 주간 회의\n\n{notes}\n")
        );
        assert!(!documents::export(&app.current, "json")
            .unwrap()
            .contains("minutesReview"));

        let clear = json!({"action":"saveMinutes","id":id,"value":notes,"sourceVersion":saved["sourceVersion"]});
        app.dispatch(&clear).unwrap();
        let event = rx.try_iter().find(|e| e["type"] == "minutesSaved").unwrap();
        assert!(event.get("minutesReview").is_none());
        assert_ne!(event["sourceVersion"], saved["sourceVersion"]);
        assert!(app.dispatch(&clear).is_err());
        assert!(app
            .load(id.as_str().unwrap())
            .unwrap()
            .get("minutesReview")
            .is_none());

        let mut external = app.current.clone();
        external["minutes"] = "다른 창에서 편집".into();
        atomic(
            &app.dir().unwrap().join("session.json"),
            external.to_string().as_bytes(),
        )
        .unwrap();
        let mut late = save;
        late["sourceVersion"] = event["sourceVersion"].clone();
        assert_eq!(app.dispatch(&late).unwrap_err(), documents::CHANGED);
        assert_eq!(
            app.load(id.as_str().unwrap()).unwrap()["minutes"],
            external["minutes"]
        );
    }

    #[test]
    fn edits_are_bound_to_the_displayed_meeting_and_saved_in_full() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Controller::new(
            dir.path().to_owned(),
            Arc::new(|_| {}),
            Arc::new(false.into()),
        ).unwrap();
        app.begin("첫 회의").unwrap();
        let first = app.current["id"].clone();
        app.begin("둘째 회의").unwrap();
        let id = app.current["id"].as_str().unwrap().to_owned();
        app.current["rows"] = json!([{"id":0,"a":"원문","text":"직접 확정한 내용","status":"manual"}]);
        app.save().unwrap();
        for action in ["edit", "rename"] {
            assert!(app.dispatch(&json!({"action":action,"sessionId":first,"id":0,"value":"다른 회의"})).is_err());
        }
        assert!(app.dispatch(&json!({"action":"edit","id":0,"value":"누락"})).is_err());
        assert_eq!(app.current["title"], "둘째 회의");
        assert_eq!(app.load(&id).unwrap()["rows"][0]["text"], "직접 확정한 내용");
        let full = format!("{}승인은 보류합니다.", "가".repeat(9990));
        app.dispatch(&json!({"action":"edit","sessionId":id,"id":0,"value":full})).unwrap();
        let over = format!("x{full}");
        assert!(app.dispatch(&json!({"action":"edit","sessionId":id,"id":0,"value":over})).is_err());
        assert_eq!(app.current["rows"][0]["text"], full);
        let saved = app.load(&id).unwrap();
        assert_eq!(saved["rows"][0]["text"], full);
        assert_eq!(saved["rows"][0]["a"], "원문");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn transcription_mode_survives_restart_and_respects_existing_choices() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || {
            Controller::new(tmp.path().to_owned(), Arc::new(|_| {}), Arc::new(false.into())).unwrap()
        };
        let mut app = open();
        assert_eq!(app.opts["quality"], "koasr");
        for mode in ["qwen", "koasr", "koasr_balanced", "koasr_high"] {
            app.dispatch(&json!({"action":"opt", "key":"quality", "value":mode})).unwrap();
            app = open();
            assert_eq!(app.opts["quality"], mode);
        }
        assert!(app.dispatch(&json!({"action":"opt", "key":"quality", "value":"bad"})).is_err());
        assert_eq!(open().opts["quality"], "koasr_high");
        for (old, new) in [("fast", "koasr"), ("balanced", "koasr_balanced"), ("high","koasr_high"),
            ("light","koasr_high"), ("standard","koasr_high"), ("koasr_dual","koasr_high")] {
            assert!(app.dispatch(&json!({"action":"opt","key":"quality","value":old})).is_err());
            app.opts["quality"] = json!(old);
            app.save_settings().unwrap();
            assert_eq!(open().opts["quality"], new);
        }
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
