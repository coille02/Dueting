//! Compare the saved, unedited KoASR reading against the opposite decoder
//! mode. A comparison never enters the normal transcription checkpoint path.
use super::{documents, json, s, Controller, Res, Value};
use std::{path::PathBuf, time::Instant};

const UNAVAILABLE: &str = "완료된 KoASR 전사와 녹음 파일이 필요합니다.";
const DIFFERENT: &str =
    "저장된 전사와 녹음 구간이 달라 비교할 수 없습니다. 기존 전사문을 유지합니다.";

impl Controller {
    fn comparison_request(&self, m: &Value) -> Res<Value> {
        let doc = &self.current;
        if s(m, "id").is_empty()
            || m["id"] != doc["id"]
            || m["sourceVersion"] != documents::version(doc)
        {
            return Err(documents::CHANGED.into());
        }
        let rows = doc["rows"].as_array().ok_or(UNAVAILABLE)?;
        let language = s(doc, "language");
        if doc["state"] != "done"
            || doc["demo"] == true
            || !matches!(s(doc, "quality"), "koasr" | "koasr_balanced" | "koasr_high")
            || !matches!(language, "ko" | "en" | "auto")
            || !rows
                .iter()
                .any(|row| s(row, "a").chars().any(char::is_alphanumeric))
            || doc["asrStats"]["models"][0]["status"]
                .as_str()
                .is_some_and(|status| status != "ok")
        {
            return Err(UNAVAILABLE.into());
        }
        let mode = match doc.get("transcriptMode") {
            None => "verbatim", // Earlier KoASR releases always used Clean.
            Some(v) if v == "clean" => "verbatim",
            Some(v) if v == "verbatim" => "clean",
            _ => return Err(UNAVAILABLE.into()),
        };
        let wav = self.dir()?.join("audio.wav");
        if !wav.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
            return Err(UNAVAILABLE.into());
        }
        let models = match s(&self.opts, "models") {
            "" => self.home.join("Models"),
            folder => PathBuf::from(folder),
        };
        Ok(json!({"job":"transcribe","wav":wav,"opts":{
            "quality":"koasr","language":language,"transcriptMode":mode,"models":models
        }}))
    }

    pub(super) fn compare_styles(&mut self, m: &Value) -> Res<()> {
        let request = self.comparison_request(m)?;
        let sidecar = std::env::current_exe()
            .map_err(|_| UNAVAILABLE)?
            .with_file_name("dueting-asr");
        self.audio.stop();
        let started = Instant::now();
        let result = dueting_speech::run(&request, &sidecar, &self.cancel, &|event| {
            if event["type"] == "progress" || event["type"] == "warning" {
                self.send(event);
            }
        })?;
        if result["modelStats"][0]["status"] != "ok" {
            return Err("비교용 전사를 완료하지 못했습니다. 기존 전사문을 유지합니다.".into());
        }
        let lines = aligned(&self.current["rows"], &result["rows"])?;
        self.send(json!({"type":"styleComparison", "id":m["id"],"sourceVersion":m["sourceVersion"],
            "mode":request["opts"]["transcriptMode"],"elapsedMs":started.elapsed().as_millis(),"lines":lines}));
        Ok(())
    }
}

fn aligned<'a>(saved: &Value, other: &'a Value) -> Res<Vec<&'a str>> {
    let rows = saved.as_array().ok_or(DIFFERENT)?;
    let second = other
        .as_array()
        .filter(|v| !v.is_empty() && v.len() == rows.len())
        .ok_or(DIFFERENT)?;
    let mut lines = Vec::with_capacity(rows.len());
    for (a, b) in rows.iter().zip(second) {
        // JSON round trips can move a floating-point time by one ULP.
        // Compare the original 16 kHz sample positions, not whole seconds.
        if a["id"] != b["id"] || !a["a"].is_string() {
            return Err(DIFFERENT.into());
        }
        for key in ["start", "end"] {
            let old = a[key].as_f64().ok_or(DIFFERENT)?;
            let new = b[key].as_f64().ok_or(DIFFERENT)?;
            if (old * 16_000.).round() != (new * 16_000.).round() {
                return Err(DIFFERENT.into());
            }
        }
        lines.push(b["a"].as_str().ok_or(DIFFERENT)?);
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn comparison_uses_original_language_and_wav_without_touching_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app =
            Controller::new(tmp.path().into(), Arc::new(|_| {}), Arc::new(false.into())).unwrap();
        let wav = app.begin("시험").unwrap();
        std::fs::write(&wav, b"test").unwrap();
        app.current["state"] = "done".into();
        app.current["quality"] = "koasr_balanced".into();
        app.current["language"] = "auto".into();
        app.current["rows"] = json!([{"id":0,"a":"원문","b":"다른 모델","text":"수정","status":"manual","start":0,"end":5}]);
        app.current["minutes"] = "초안".into();
        app.opts["quality"] = "qwen".into();
        app.opts["language"] = "en".into();
        app.opts["customGlossary"] = "사내 용어".into();
        app.save().unwrap();
        let session = app.dir().unwrap().join("session.json");
        let before = std::fs::read(&session).unwrap();
        let original = app.current.clone();
        let message = |d: &Value| json!({"id":d["id"], "sourceVersion":documents::version(d)});
        let m = message(&app.current);
        let req = app.comparison_request(&m).unwrap();
        assert_eq!(
            req,
            json!({"job":"transcribe","wav":wav,"opts":{
            "quality":"koasr","language":"auto","transcriptMode":"verbatim","models":tmp.path().join("Models")}})
        );
        // No installed weights here. Failure may report progress but may not save partial results.
        assert!(app.compare_styles(&m).is_err());
        app.cancel.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(app.compare_styles(&m).unwrap_err(), "작업을 취소했습니다.");
        assert_eq!(app.current, original);
        assert_eq!(std::fs::read(&session).unwrap(), before);
        app.current["transcriptMode"] = "verbatim".into();
        app.opts["models"] = json!(tmp.path());
        let req = app.comparison_request(&message(&app.current)).unwrap();
        assert_eq!(req["opts"]["transcriptMode"], "clean");
        assert_eq!(req["opts"]["models"], json!(tmp.path()));
        assert!(app
            .comparison_request(&json!({"id":original["id"],"sourceVersion":"old"}))
            .is_err());
        assert!(app
            .comparison_request(
                &json!({"id":"other","sourceVersion":documents::version(&app.current)})
            )
            .is_err());
        for (key, value) in [
            ("state", "partial"),
            ("quality", "qwen"),
            ("quality", "koasr_dual"),
            ("language", "unknown"),
            ("transcriptMode", "unknown"),
        ] {
            app.current = original.clone();
            app.current[key] = value.into();
            assert!(app.comparison_request(&message(&app.current)).is_err());
        }
        app.current = original.clone();
        app.current["rows"][0]["a"] = "".into();
        assert!(app.comparison_request(&message(&app.current)).is_err());
        app.current = original.clone();
        app.current["asrStats"] = json!({"models":[{"status":"failed"}]});
        assert!(app.comparison_request(&message(&app.current)).is_err());
        app.current = original;
        std::fs::remove_file(wav).unwrap();
        assert!(app.comparison_request(&m).is_err());
    }

    #[test]
    fn comparison_rejects_changed_order_count_or_one_sample_shift() {
        let rows = json!([{"id":0,"start":0,"end":2.26,"a":"원문"},{"id":1,"start":2.26,"end":4,"a":"끝"}]);
        let mut next = rows.clone();
        next[0]["a"] = "어 원문".into();
        next[1]["a"] = "".into();
        next[1]["start"] = json!(2.2600000000000002);
        assert_eq!(aligned(&rows, &next).unwrap(), ["어 원문", ""]);
        next[0]["end"] = json!(2.26 + 1. / 16_000.);
        assert!(aligned(&rows, &next).is_err());
        assert!(aligned(&rows, &json!([rows[1], rows[0]])).is_err());
        assert!(aligned(&rows, &json!([rows[0]])).is_err());
    }
}
