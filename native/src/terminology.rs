//! Local vocabulary settings and reversible corrections to the selected text.
//! ASR candidates, manual edits and previously saved minutes are never rewritten.
use super::{glossary, json, s, Controller, Res, Value, MISSING};
use std::collections::HashSet;

fn dictionary(opts: &Value) -> glossary::Glossary {
    glossary::Glossary::new(s(opts, "customGlossary"), opts["publicGlossary"] == true)
}

// Do not match a manual segment or a row withheld from AI review. Explicit
// build-8 hints have priority and are never cut in the middle of a term.
pub(super) fn review_hints(opts: &Value, rows: &[Value], key: &str) -> (String, usize) {
    let mut hints = s(opts, "glossary").trim().to_owned();
    if opts["shareGlossary"] != true || s(opts, "baseURL").is_empty() {
        return (hints, 0);
    }
    let context = dueting_ai::review_context(rows, key);
    let mut seen: HashSet<String> = hints.split([',', '\n'])
        .map(|x| x.trim().to_lowercase()).collect();
    let mut used = hints.encode_utf16().count();
    let mut count = 0;
    for term in dictionary(opts).relevant(&context).lines() {
        let n = term.encode_utf16().count() + usize::from(!hints.is_empty());
        if used + n > 2000 || !seen.insert(term.to_lowercase()) {
            continue;
        }
        if !hints.is_empty() {
            hints.push('\n');
        }
        hints.push_str(term);
        used += n;
        count += 1;
    }
    (hints, count)
}

fn correct_row(row: &mut Value, dict: &glossary::Glossary) -> bool {
    let original = s(row, "text");
    let result = dict.correct(original);
    if result == original {
        return false;
    }
    row["beforeGlossary"] = row["text"].clone();
    row["text"] = result.into();
    true
}

// A review may take place long after the dictionary was changed. Keep the
// saved display text if the AI chose the same raw candidate, including rows
// it never saw. Only explicit reapplication should refresh those corrections.
pub(super) fn merge_review(doc: &mut Value, opts: &Value, mut reviewed: Value) {
    let enabled = doc["glossaryApplied"] == true && opts["localGlossary"] == true;
    let dict = enabled.then(|| dictionary(opts));
    if let (Some(old), Some(new)) = (doc["rows"].as_array(), reviewed.as_array_mut()) {
        for (prior, row) in old.iter().zip(new) {
            if row["status"] == "manual" || !row["text"].is_string() {
                continue;
            }
            let original = prior.get("beforeGlossary").filter(|v| v.is_string())
                .unwrap_or(&prior["text"]);
            if row["id"] == prior["id"] && row["text"] == *original {
                if prior["beforeGlossary"].is_string() {
                    row["beforeGlossary"] = original.clone();
                    row["text"] = prior["text"].clone();
                }
            } else if let Some(glossary) = &dict {
                correct_row(row, glossary);
            }
        }
    }
    doc["rows"] = reviewed;
}

// Applying twice must not turn an earlier replacement into a second one.
pub(super) fn apply(doc: &mut Value, opts: &Value, enable: bool) -> usize {
    let dict = enable.then(|| dictionary(opts));
    let mut changed = 0;
    if let Some(rows) = doc["rows"].as_array_mut() {
        for row in rows {
            if row["status"] == "manual" || !row["text"].is_string() {
                continue;
            }
            if let Some(old) = row.as_object_mut().and_then(|o| o.remove("beforeGlossary")) {
                if old.is_string() {
                    row["text"] = old;
                }
            }
            if let Some(glossary) = &dict {
                changed += usize::from(correct_row(row, glossary));
            }
        }
    }
    doc["glossaryApplied"] = enable.into();
    changed
}

impl Controller {
    pub(super) fn save_glossary(&mut self, message: &Value) -> Res<()> {
        let invalid = "용어집 설정을 다시 확인하세요.";
        let custom = message["custom"].as_str().ok_or(invalid)?;
        let enabled = message["enabled"].as_bool().ok_or(invalid)?;
        let builtin = message["usePublic"].as_bool().ok_or(invalid)?;
        let share = message["share"].as_bool().ok_or(invalid)?;
        let url = s(&self.opts, "baseURL");
        if share && (url.is_empty() || s(message, "destination") != url) {
            return Err("사내 AI 주소를 확인한 후 용어 공유 여부를 다시 선택하세요.".into());
        }
        glossary::validate(custom)?;
        let old = self.opts.clone();
        self.opts["customGlossary"] = custom.into();
        self.opts["localGlossary"] = enabled.into();
        self.opts["publicGlossary"] = builtin.into();
        self.opts["shareGlossary"] = share.into();
        if let Err(err) = self.save_settings() {
            self.opts = old;
            return Err(err);
        }
        self.prefs();
        self.send(json!({"type":"glossarySaved"}));
        Ok(())
    }

    pub(super) fn update_glossary(&mut self, message: &Value) -> Res<()> {
        if !self.has_rows() || message["id"] != self.current["id"] {
            return Err(MISSING.into());
        }
        let enable = s(message,"action") == "applyGlossary";
        if enable && self.opts["localGlossary"] != true {
            return Err("설정에서 로컬 용어 교정을 먼저 켜세요.".into());
        }
        let old = self.current.clone();
        let n = apply(&mut self.current, &self.opts, enable);
        if let Err(err) = self.save() {
            self.current = old;
            // A Markdown failure may follow a successful session.json write.
            let _ = self.save();
            return Err(err);
        }
        self.state();
        if enable {
            self.notice(&format!("로컬 용어 교정 {n}개 구간 · 직접 확정한 문장은 유지했습니다."));
        } else {
            self.notice("용어 교정을 되돌렸습니다. 직접 확정한 문장은 유지했습니다.");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    const CUSTOM: &str = "DemoPay\t데모페이\t가상 결제\nUnusedName\t미사용이름\t기타";

    #[test]
    fn reversible_across_reapplication_preserves_manual_original_and_review_choice() {
        let mut d = json!({"rows":[
            {"status":"manual","a":"수정 전","text":"데모페이"},
            {"status":"suggested","a":"다른 원문","b":"데모페이 승인","text":"데모페이 승인","reviewModel":"mock"}
        ]});
        let opts = json!({"customGlossary": CUSTOM});
        assert_eq!(apply(&mut d,&opts,true),1);
        assert_eq!(d["rows"][0]["text"],"데모페이");
        assert_eq!(d["rows"][1]["text"],"DemoPay 승인");
        assert_eq!(d["rows"][1]["b"],"데모페이 승인");
        assert_eq!(d["rows"][1]["reviewModel"],"mock");
        assert_eq!(apply(&mut d,&opts,true),1);
        apply(&mut d,&opts,false);
        assert_eq!(d["rows"][1]["text"],"데모페이 승인");
        assert!(d["rows"][1].get("beforeGlossary").is_none());
    }

    #[test]
    fn review_does_not_silently_refresh_older_corrections() {
        let saved = json!({"glossaryApplied":true, "rows":[
            {"id":0,"text":"OldPay","beforeGlossary":"데모페이"},
            {"id":1,"text":"데모페이"},
            {"id":2,"text":"OldPay","beforeGlossary":"데모페이"}
        ]});
        let reviewed = json!([
            {"id":0,"text":"데모페이","status":"suggested"},
            {"id":1,"text":"데모페이"},
            {"id":2,"text":"데모페이 처리"}
        ]);
        for enabled in [false, true] {
            let mut doc = saved.clone();
            let opts = json!({"localGlossary":enabled,"customGlossary":CUSTOM});
            merge_review(&mut doc, &opts, reviewed.clone());
            assert_eq!(doc["rows"][0]["text"],"OldPay");
            assert_eq!(doc["rows"][0]["status"],"suggested");
            assert_eq!(doc["rows"][1]["text"],"데모페이");
            assert_eq!(doc["rows"][2]["text"],if enabled {"DemoPay 처리"} else {"데모페이 처리"});
            apply(&mut doc, &opts, false);
            assert_eq!(doc["rows"],reviewed);
        }
    }

    #[test]
    fn send_only_eligible_spellings_and_keep_explicit_hints_first() {
        let mut opts = json!({"glossary":"Acronym","baseURL":"https://ai.invalid","customGlossary":CUSTOM});
        let rows = [
            json!({"a":"데모페이 처리","b":"데모페이 절차"}),
            json!({"a":"미사용이름","b":"다른 이름","status":"manual"}),
            json!({"a":"미사용이름 15건","b":"다른 이름 16건"}),
            json!({"a":"미사용이름","b":"미사용이름"}),
            json!({"a":"미사용이름","b":"","bSkipped":true}),
            json!({"a":"미사용이름","b":"다른 이름 token=example"}),
        ];
        assert_eq!(review_hints(&opts,&rows,""),("Acronym".into(),0));
        opts["shareGlossary"] = true.into();
        assert_eq!(review_hints(&opts,&rows,""),("Acronym\nDemoPay".into(),1));
        opts["glossary"] = "가".repeat(1999).into();
        assert_eq!(review_hints(&opts,&rows,"").1,0);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn restart_invalid_input_and_server_switch() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || Controller::new(tmp.path().to_owned(),Arc::new(|_|{}),Arc::new(false.into())).unwrap();
        let mut app = open();
        let server = |url:&str|json!({"action":"opt","key":"baseURL","value":url});
        app.dispatch(&server("https://a.invalid")).unwrap();
        app.current = json!({"id":"other","rows":[{"a":"데모페이","b":"데모패이"}]});
        for id in ["", "stale"] {
            let request = json!({"action":"review", "id":id});
            assert_eq!(app.ai_action(&request).unwrap_err(), "대조할 전사문을 선택하세요.");
        }
        let mut msg = json!({"action":"saveGlossary","custom":CUSTOM,"enabled":true,
            "usePublic":false,"share":true,"destination":"https://b.invalid"});
        assert!(app.dispatch(&msg).is_err());
        msg["destination"] = "https://a.invalid".into();
        app.dispatch(&msg).unwrap();
        let mut app = open();
        assert_eq!(app.opts["shareGlossary"],true);
        assert_eq!(app.opts["localGlossary"],true);
        assert_eq!(app.opts["publicGlossary"],false);
        msg["custom"] = "https://invalid.example".into();
        assert!(app.dispatch(&msg).is_err());
        assert_eq!(open().opts["customGlossary"],CUSTOM);
        app.dispatch(&server("https://b.invalid")).unwrap();
        assert_eq!(app.opts["shareGlossary"],false);
        assert_eq!(app.opts["customGlossary"],CUSTOM);
    }
}
