//! Controller for opt-in model discovery, review and editable proposals.
use super::*;
use dueting_ai::{DEEPSEEK_1214, DEFAULT_MODELS as MODELS, MAX_MODELS};
use sha2::{Digest, Sha256};

pub(super) fn upgrade_model_lists(saved: &mut Value) {
    if saved.get("modelListVersion").is_some() {
        return;
    }
    fn append(list: Option<&mut Value>) {
        let Some(Value::String(ids)) = list else {
            return;
        };
        if ids.is_empty() || ids.lines().count() >= MAX_MODELS
            || ids.lines().any(|id| id == DEEPSEEK_1214)
        {
            return;
        }
        ids.push('\n');
        ids.push_str(DEEPSEEK_1214);
    }
    if let Some(opts) = saved.get_mut("opts") {
        append(opts.get_mut("modelIDs"));
    }
    if let Some(profiles) = saved.get_mut("profiles").and_then(Value::as_object_mut) {
        for profile in profiles.values_mut() {
            append(profile.get_mut("list"));
        }
    }
}

pub fn defaults() -> Value {
    json!({
        "transcriptMode":"clean", "reviewGlossary":true,
        "language":"ko", "quality":"koasr", "models":"", "caFile":"", "baseURL":"",
        "model":MODELS[0], "modelIDs":MODELS.join("\n"), "minutesFallback":false, "glossary":"",
        "customGlossary":"", "trustedAliases":[], "localGlossary":false, "publicGlossary":true, "shareGlossary":false
    })
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() <= 200
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/+@-".contains(&b))
}

// Environment credentials are never a fallback for a different server.
fn environment_key(url: &str) -> Option<String> {
    if url.is_empty() || validate_url(&std::env::var("DUETING_BASE_URL").ok()?).ok()? != url {
        return None;
    }
    let key = std::env::var("DUETING_API_KEY").ok()?.trim().to_owned();
    (!key.is_empty()).then_some(key)
}

fn account(url: &str) -> String {
    format!("llm:{:x}", Sha256::digest(url))
}

fn draft_event(doc: &Value, result: &Value) -> Value {
    json!({
        "type":"draft", "id":doc["id"], "sourceVersion":documents::version(doc),
        "minutes":result["minutes"], "draftModels":result["draftModels"],
        "minutesReview":{
            "tasks":result["taskCandidates"].as_array().map(Vec::as_slice).unwrap_or_default(),
            "items":result["reviewItems"].as_array().map(Vec::as_slice).unwrap_or_default()
        }
    })
}

impl Controller {
    pub fn key_source(&self) -> String {
        let url = s(&self.opts, "baseURL");
        if environment_key(url).is_some() {
            "환경 변수".into()
        } else if !url.is_empty() && platform::secret(&account(url)).is_some_and(|v| !v.is_empty())
        {
            "키체인".into()
        } else {
            String::new()
        }
    }

    pub(super) fn remember_profile(&mut self) {
        let url = s(&self.opts, "baseURL");
        self.profiles[url] = json!({
            "list":self.opts["modelIDs"], "active":self.opts["model"],
            "minutesFallback":self.opts["minutesFallback"],
            "caFile":self.opts["caFile"], "glossary":self.opts["glossary"]
        });
    }

    pub fn select_profile(&mut self) {
        // Imported terms may only be shared after opting in for this server.
        self.opts["shareGlossary"] = false.into();
        self.opts["allowedHints"] = "".into();
        let saved = &self.profiles[s(&self.opts, "baseURL")];
        let list = saved["list"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| MODELS.join("\n"));
        let requested = saved["active"].as_str().unwrap_or(MODELS[0]);
        let active = if list.lines().any(|id| id == requested) {
            requested
        } else {
            list.lines().next().unwrap_or_default()
        };
        self.opts["model"] = active.into();
        self.opts["modelIDs"] = list.into();
        self.opts["minutesFallback"] = json!(saved["minutesFallback"] == true);
        self.opts["caFile"] = s(saved, "caFile").into();
        self.opts["glossary"] = s(saved, "glossary").into();
    }

    fn model_settings(&mut self, m: &Value) -> Res<()> {
        let value = s(m, "value");
        let mut ids: Vec<_> = s(&self.opts, "modelIDs")
            .lines()
            .map(str::to_owned)
            .collect();
        let registered = ids.iter().any(|id| id == value);
        match s(m, "action") {
            "opt" if s(m, "key") == "baseURL" => {
                let url = validate_url(value.trim())?;
                if url.to_ascii_lowercase().contains("/chat/completions") {
                    return Err("기본 URL을 입력하세요. /chat/completions는 앱이 붙입니다.".into());
                }
                if url != s(&self.opts, "baseURL") {
                    self.remember_profile();
                    self.opts["baseURL"] = url.into();
                    self.select_profile();
                }
            }
            "opt" if s(m, "key") == "model" => {
                if !registered {
                    return Err("등록된 사내 모델을 선택하세요.".into());
                }
                self.opts["model"] = value.into();
            }
            "opt" if s(m, "key") == "minutesFallback" && m["value"].is_boolean() => {
                self.opts["minutesFallback"] = m["value"].clone();
            }
            "modelAdd" => {
                if !valid_id(value) || registered || ids.len() >= MAX_MODELS {
                    return Err("추가할 모델 ID와 중복 여부를 확인하세요.".into());
                }
                ids.push(value.to_owned());
                self.opts["model"] = value.into();
                self.opts["modelIDs"] = ids.join("\n").into();
            }
            "modelRemove" => {
                ids.retain(|id| id != value);
                if self.opts["model"] == value {
                    self.opts["model"] = ids.first().cloned().unwrap_or_default().into();
                }
                self.opts["modelIDs"] = ids.join("\n").into();
            }
            "modelReset" => {
                if !platform::confirm(
                    &format!("초기 모델 {}개로 복원할까요?", MODELS.len()),
                    "이 서버의 사용자 지정 목록이 교체됩니다.",
                ) {
                    return Ok(());
                }
                self.opts["model"] = MODELS[0].into();
                self.opts["modelIDs"] = MODELS.join("\n").into();
            }
            _ => return Err("모델 설정을 확인하세요.".into()),
        }
        self.remember_profile();
        self.save_settings()
    }

    pub fn ai_action(&mut self, m: &Value) -> Res<()> {
        let job = s(m, "action");
        if matches!(job, "opt" | "modelAdd" | "modelRemove" | "modelReset") {
            let previous = (self.opts.clone(), self.profiles.clone());
            let result = self.model_settings(m);
            if result.is_err() {
                (self.opts, self.profiles) = previous;
            }
            self.prefs();
            return result;
        }
        let url = s(&self.opts, "baseURL");
        if url.is_empty() {
            return Err("설정에서 HTTPS 기본 URL을 입력하세요.".into());
        }
        let account = account(url);
        match job {
            "key" => {
                let key = s(m, "secret");
                if s(m, "destination") != url
                    || key.is_empty()
                    || key.len() > 4096
                    || !key.bytes().all(|b| b.is_ascii_graphic())
                {
                    return Err("등록할 서버 주소와 API 키를 확인하세요.".into());
                }
                platform::store(&account, key)?;
                self.prefs();
                self.notice("키체인에 저장했습니다.");
                return Ok(());
            }
            "forget" => {
                if platform::confirm(
                    "키체인에서 사내 API 키를 삭제할까요?",
                    &format!("{url}\n환경 변수에는 영향을 주지 않습니다."),
                ) {
                    platform::store(&account, "")?;
                    self.prefs();
                }
                return Ok(());
            }
            _ => (),
        }

        let model = s(&self.opts, "model");
        let ids = s(&self.opts, "modelIDs");
        if job != "modelsFetch" && (!valid_id(model) || !ids.lines().any(|id| id == model)) {
            return Err("설정에서 사내 모델을 추가하세요.".into());
        }
        let mut request = json!({"job":job,"opts":{
            "baseURL":url,"caFile":s(&self.opts,"caFile"),"modelIDs":ids,"model":model,
            "minutesFallback":job == "minutesDraft" && self.opts["minutesFallback"] == true
        }});
        let rows = self.current["rows"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let (title, body) = match job {
            "modelsFetch" => (
                "모델 목록을 조회할까요?",
                format!(
                    "GET {url}/models\n\n등록된 키로 모델 목록만 조회합니다. 녹음과 전사문, 검색어는 보내지 않습니다."
                ),
            ),
            "ping" => (
                "연결을 테스트할까요?",
                format!("다음 주소에 API 키와 테스트 문장만 보냅니다.\n\n{url}\n{model}"),
            ),
            "review" => {
                if rows.is_empty() || s(m, "id").is_empty() || s(m, "id") != s(&self.current, "id") {
                    return Err("대조할 전사문을 선택하세요.".into());
                }
                request["rows"] = json!(rows);
                let (hints, count) = terminology::review_hints(&self.opts, rows, "");
                let length = hints.encode_utf16().count();
                crate::privacy::check_outbound(&hints)?;
                crate::privacy::check_outbound(&dueting_ai::review_context(rows, ""))?;
                request["opts"]["glossary"] = hints.into();
                ("사내 모델에 대조를 요청할까요?", format!("대조할 두 원문과 AI용 용어 {length}자를 보냅니다. 로컬에서 자동 선택한 표기 {count}개가 포함됩니다. 녹음 파일과 로컬 용어집 전체는 전송하지 않습니다.\n\n{url}\n{model}"))
            }
            "minutesDraft" | "minutesRevise" => {
                if rows.is_empty() || s(m, "id").is_empty() || s(m, "id") != s(&self.current, "id")
                {
                    return Err("회의록을 작성할 녹음을 다시 선택하세요.".into());
                }
                if m.get("sourceVersion").is_some() && m["sourceVersion"] != documents::version(&self.current) {
                    return Err("전사문이 변경됐습니다. 편집기를 다시 열어 주세요.".into());
                }
                crate::privacy::check_outbound(s(m, "instruction"))?;
                request["holdTasks"] = true.into();
                request["instruction"] = s(m, "instruction").into();
                // Local-only evidence. Never include original A/B, speaker identities or
                // audio metadata in the model input, even when revising older notes.
                request["sourceRows"] = Value::Array(rows.iter().enumerate().map(|(i, r)| json!({
                    "text":s(r, "text"), "start":r["start"],
                    "pending":documents::pending(r) || r["speakerOverlap"] == true,
                    "speakerChanged":i > 0 && !s(r,"speaker").is_empty() && !s(&rows[i-1],"speaker").is_empty()
                        && r["speaker"] != rows[i-1]["speaker"],
                    "speakerOverlap":r["speakerOverlap"] == true,
                    "manual": r["status"] == "manual", "meaningCheck": dueting_ai::needs_listening(r),
                })).collect());
                let (title, source) = if job == "minutesDraft" {
                    let lines: Vec<_> = rows.iter().map(|r| s(r, "text")).collect();
                    crate::privacy::check_outbound(&lines.join(" "))?;
                    request["lines"] = json!(lines);
                    ("회의록 초안을 작성할까요?", "로컬 교정과 직접 편집을 반영한 전사문(동작·수치 충돌 등으로 전사 확인이 필요한 구간은 제외)")
                } else {
                    crate::privacy::check_outbound(s(m, "value"))?;
                    request["minutes"] = s(m, "value").into();
                    ("사내 AI로 회의록을 수정할까요?", "현재 작성 중인 회의록(확인 필요 후속 작업 제외)")
                };
                let alternates = dueting_ai::draft_alternates(&request["opts"]);
                let fallback = if alternates.is_empty() {
                    String::new()
                } else {
                    format!("\n계속 지연되면 같은 서버에서 아래 순서로 한 번씩 시도합니다. 재시도 중 호출 한도에 도달하면 중단합니다.\n{}", alternates.join(" → "))
                };
                let tasks = if job == "minutesDraft" {
                    "약속이 명확해도 담당자나 기한을 더 확인해야 하면 본문에 따로 표시하고 Jira에서 제외합니다. "
                } else {
                    ""
                };
                (title, format!("{source} 및 수정 요청을 보냅니다.\n{url}\n선택 모델 · {model}\n\n시간 초과나 서버 혼잡 시 실패한 구간만 같은 모델로 한 번 더 요청할 수 있습니다.{fallback}\n\n{tasks}원문 대조 후 편집기와 검토 목록을 교체합니다. 직전 내용은 편집기에서 복원할 수 있습니다. 저장과 Jira 등록은 별도입니다."))
            }
            _ => return Err("요청한 작업을 찾을 수 없습니다.".into()),
        };
        if !platform::confirm(title, &body) {
            if matches!(job, "minutesDraft" | "minutesRevise") {
                self.send(json!({"type":"minutesCancelled","id":m["id"]}));
            }
            return Ok(());
        }
        let confirmed = std::time::Instant::now();
        let key = environment_key(url)
            .or_else(|| platform::secret(&account))
            .filter(|v| !v.is_empty())
            .ok_or("설정에서 사내 API 키를 등록하세요.")?;
        if job == "review" && self.opts["shareGlossary"] == true {
            // The credential may exclude additional rows. Never send a wider
            // selection than the one the user just confirmed.
            let (hints, _) = terminology::review_hints(&self.opts, rows, &key);
            if request["opts"]["glossary"] != hints {
                return Err("인증 정보가 의심되는 구간이 있어 자동 용어 공유를 중단했습니다.".into());
            }
        }
        request["key"] = key.into();
        let attempts = std::cell::RefCell::new(Vec::new());
        let result = dueting_ai::run(&request, &|mut event| {
            if event["type"] == "minutesAttempt" {
                event.as_object_mut().unwrap().remove("type");
                attempts.borrow_mut().push(event);
            } else {
                self.send(event);
            }
        }, &self.cancel);
        if matches!(job, "minutesDraft" | "minutesRevise") {
            self.send(json!({"type":"minutesRun", "id":m["id"], "readyAt":chrono::Utc::now().timestamp_millis(),
                "stats":{"elapsedMs":confirmed.elapsed().as_millis(),"attempts":attempts.into_inner(),
                         "revision":job=="minutesRevise"}}));
        }
        let result = result?;
        if matches!(job, "minutesDraft" | "minutesRevise") && self.cancel.load(Ordering::Acquire) {
            return Err("요청을 중단했습니다. 기존 내용을 유지합니다.".into());
        }
        match job {
            "modelsFetch" => self.send(json!({"type":"modelList","ids":result["models"]})),
            "ping" => self.notice("선택한 사내 모델의 연결과 응답 형식을 확인했습니다."),
            "minutesDraft" | "minutesRevise" => self.send(draft_event(&self.current, &result)),
            "review" if result["keptPrevious"] != true => {
                let mut next = self.current.clone();
                terminology::merge_review(&mut next, &self.opts, result["rows"].clone());
                if result["rows"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|r| r["status"] == "suggested"))
                {
                    next["reviewModel"] = model.into();
                } else {
                    if let Some(obj) = next.as_object_mut() {
                        obj.remove("reviewModel");
                    }
                    self.notice("새 추천이 없습니다. 확인이 필요한 구간은 직접 들어 보세요.");
                }
                self.save_transcript(next)?;
            }
            _ => (),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_event_keeps_review_candidates_local_and_separate() {
        let doc = json!({"id":"m","rows":[{"text":"요청"}]});
        let result = json!({"minutes":"## 논의 내용\n- 점검\n\n## 후속 작업\n",
            "draftModels":["primary","alternate"],
            "taskCandidates":["검토 | 미기재 | 미기재"],
            "reviewItems":[{"section":"안건","reason":"확인 필요","rows":[0]}]});
        let event = draft_event(&doc, &result);
        assert_eq!(event["minutes"], result["minutes"]);
        assert_eq!(event["draftModels"], result["draftModels"]);
        assert_eq!(event["sourceVersion"], documents::version(&doc));
        assert_eq!(event["minutesReview"]["tasks"], result["taskCandidates"]);
        assert_eq!(event["minutesReview"]["items"], result["reviewItems"]);
        assert_eq!(draft_event(&doc, &json!({"minutes":"점검"}))["minutesReview"],
            json!({"tasks":[],"items":[]}));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn minutes_cancel_and_stale_request_do_not_change_the_editor_source() {
        let tmp = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = Controller::new(
            tmp.path().to_owned(), Arc::new(move |event| tx.send(event).unwrap()),
            Arc::new(false.into()),
        ).unwrap();
        app.opts["baseURL"] = "https://a.invalid".into();
        app.current = json!({"id":"m","rows":[{"text":"점검 예정"}],"minutes":"직접 편집"});
        let before = app.current.clone();
        let mut request = json!({"action":"minutesDraft", "id":"m", "sourceVersion":documents::version(&before)});
        app.ai_action(&request).unwrap();
        assert!(rx.try_iter().any(|e| e["type"]=="minutesCancelled" && e["id"]=="m"));
        request["sourceVersion"] = "old".into();
        assert!(app.ai_action(&request).unwrap_err().contains("변경"));
        assert_eq!(app.current, before);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_new_server_uses_the_default_without_replacing_other_server_choices() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = Controller::new(
            tmp.path().to_owned(),
            Arc::new(|_| {}),
            Arc::new(false.into()),
        )
        .unwrap();
        let select = |app: &mut Controller, key: &str, value: &str| {
            app.dispatch(&json!({"action":"opt", "key":key, "value":value})).unwrap();
        };
        select(&mut app, "baseURL", "https://a.invalid");
        assert_eq!(app.opts["minutesFallback"], false);
        assert!(app.dispatch(&json!({"action":"opt","key":"minutesFallback","value":"true"})).is_err());
        app.dispatch(&json!({"action":"opt","key":"minutesFallback","value":true})).unwrap();
        select(&mut app, "model", "GLM-5.3-Flash-NVFP4");
        select(&mut app, "glossary", "전용 서비스명");
        app.opts["allowedHints"] = "내부 용어".into();
        select(&mut app, "baseURL", "https://b.invalid");
        assert_eq!(app.opts["allowedHints"], "");
        assert_eq!(app.opts["minutesFallback"], false);
        assert_eq!(app.opts["glossary"], "");
        select(&mut app, "glossary", "다른 서비스명");
        assert_eq!(app.opts["model"], DEEPSEEK_1214);
        select(&mut app, "baseURL", "https://a.invalid");
        assert_eq!(app.opts["model"], "GLM-5.3-Flash-NVFP4");
        assert_eq!(app.opts["minutesFallback"], true);
        assert_eq!(app.opts["glossary"], "전용 서비스명");
        select(&mut app, "baseURL", "https://b.invalid");
        assert_eq!(app.opts["glossary"], "다른 서비스명");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn outbound_privacy_checks_cover_only_selected_material_before_confirmation() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = Controller::new(tmp.path().to_owned(), Arc::new(|_| {}), Arc::new(false.into())).unwrap();
        app.opts["baseURL"] = "https://a.invalid".into();
        app.current = json!({"id":"m","rows":[{"text":"연락 010-0000-0000","a":"확인 요청","b":"확인했음"}]});
        for req in [
            json!({"action":"minutesDraft","id":"m"}),
            json!({"action":"minutesRevise","id":"m","value":"계좌번호 123-45-67890"}),
            json!({"action":"minutesRevise","id":"m","value":"점검","instruction":"고객 ID 12345678"}),
        ] {
            assert!(app.ai_action(&req).unwrap_err().contains("개인정보"));
        }
        app.ai_action(&json!({"action":"minutesRevise","id":"m","value":"점검"})).unwrap();
        app.opts["glossary"] = "카드 0000 0000 0000 0000".into();
        assert!(app.ai_action(&json!({"action":"review","id":"m"})).unwrap_err().contains("개인정보"));
    }

    #[test]
    fn defaults_and_user_model_ids_follow_the_api_format() {
        let mut opts = defaults();
        assert!(dueting_ai::draft_alternates(&opts).is_empty());
        opts["minutesFallback"] = true.into();
        assert_eq!(dueting_ai::draft_alternates(&opts), [
            "GLM-5.3-NVFP4", "GLM-5.3-Flash-NVFP4", "DeepSeek-V4.1-Flash-NVFP4",
        ]);
        assert_eq!(s(&opts, "modelIDs").lines().count(), 4);
        assert_eq!(opts["model"], "DeepSeek-V4.1-Flash-1214");
        assert_eq!(s(&opts, "modelIDs").lines().next(), Some(DEEPSEEK_1214));
        assert!(MODELS.iter().all(|id| valid_id(id)));
        assert!(valid_id("team/Model-v4.2:fp8+it@r_7"));
        for bad in ["", "-bad", "M\nN", "bad id", "가", &"a".repeat(201)] {
            assert!(!valid_id(bad));
        }
    }
}
