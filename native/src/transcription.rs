use super::{json, s, Controller, PathBuf, Res, Value};
use std::{
    fs,
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    path::Path,
    time::Duration,
};

pub(super) fn stamp(doc: &mut Value, opts: &Value) {
    doc["quality"] = opts["quality"].clone();
    doc["language"] = opts["language"].clone();
    if opts["quality"] == "qwen" {
        if let Some(object) = doc.as_object_mut() {
            object.remove("transcriptMode");
        }
    } else {
        doc["transcriptMode"] = if opts["transcriptMode"] == "verbatim" {
            "verbatim".into()
        } else {
            "clean".into()
        };
    }
}

pub(super) fn stats(result: &Value, elapsed: Duration, review_glossary: bool) -> Value {
    let count = |key: &str| {
        result["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row[key] == true)
            .count()
    };
    json!({"elapsedMs":elapsed.as_millis(),"models":result["modelStats"],
        "reviewGlossary":review_glossary,"glossaryMatches":count("glossaryCheck"),
        "coverageChecks":count("coverageCheck"),"quietChecks":count("quietCheck"),"repeatChecks":count("repeatCheck")})
}

// The helper checkpoints every second. After a crash there can be complete PCM
// frames past the last header. Only repair the two lengths of our exact format.
pub(super) fn track_size(path: &Path, recover: bool) -> std::io::Result<u32> {
    let input = fs::OpenOptions::new()
        .read(true)
        .write(recover)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = input.metadata()?;
    let invalid = std::io::ErrorKind::InvalidData;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.len() < 46
        || meta.len() - 8 > u64::from(u32::MAX)
    {
        return Err(invalid.into());
    }
    let mut header = [0u8; 44];
    input.read_exact_at(&mut header, 0)?;
    if &header[..4] != b"RIFF"
        || &header[8..20] != b"WAVEfmt \x10\0\0\0"
        || &header[20..24] != b"\x01\0\x01\0"
        || header[24..28] != 16_000u32.to_le_bytes()
        || header[28..32] != 32_000u32.to_le_bytes()
        || &header[32..40] != b"\x02\0\x10\0data"
    {
        return Err(invalid.into());
    }
    let bytes = (meta.len() - 44) as u32 & !1;
    if header[4..8] != (bytes + 36).to_le_bytes() || header[40..] != bytes.to_le_bytes() {
        if !recover {
            return Err(invalid.into());
        }
        input.write_all_at(&(bytes + 36).to_le_bytes(), 4)?;
        input.write_all_at(&bytes.to_le_bytes(), 40)?;
        input.sync_data()?;
    }
    if meta.len() % 2 != 0 {
        return Err(invalid.into());
    }
    Ok(bytes)
}

const SOURCES: [&str; 2] = ["microphone", "system"];

fn same_audio(left: &Path, right: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let open = |path| {
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
    };
    let mut left = open(left)?;
    let mut right = open(right)?;
    let (a, b) = (left.metadata()?, right.metadata()?);
    if !a.is_file()
        || !b.is_file()
        || a.nlink() != 1
        || b.nlink() != 1
        || a.len() == 0
        || a.len() != b.len()
    {
        return Ok(false);
    }
    let (mut x, mut y) = (vec![0; 65536], vec![0; 65536]);
    loop {
        let n = left.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        right.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

impl Controller {
    pub(super) fn mark_repeated_audio(&self, opts: &Value, rows: &mut [Value]) {
        let compatible = |doc: &Value| {
            doc["state"] == "done"
                && doc["quality"] == opts["quality"]
                && doc["language"] == opts["language"]
                && (opts["quality"] == "qwen"
                    || (doc["transcriptMode"] == "verbatim")
                        == (opts["transcriptMode"] == "verbatim"))
        };
        let compare = |doc: &Value, rows: &mut [Value]| {
            let Some(old) = doc["rows"].as_array() else {
                return;
            };
            let sample = |x: &Value| {
                x.as_f64()
                    .filter(|v| *v >= 0.0)
                    .map(|v| (v * 16000.).round() as u64)
            };
            for (a, b) in old.iter().zip(rows) {
                let same_span = ["start", "end"]
                    .iter()
                    .all(|&k| sample(&a[k]).is_some_and(|x| Some(x) == sample(&b[k])));
                if same_span
                    && ["a", "b"].iter().any(|&k| {
                        !(k == "b" && (a["bSkipped"] == true || b["bSkipped"] == true))
                            && s(a, k).split_whitespace().ne(s(b, k).split_whitespace())
                    })
                {
                    b["repeatCheck"] = true.into();
                }
            }
        };
        if compatible(&self.current) {
            compare(&self.current, rows);
            return;
        }
        if !matches!(s(&self.current, "state"), "ready" | "partial") {
            return;
        }
        let Ok(active) = self.dir() else { return };
        for info in self.history() {
            if info["duration"] != self.current["duration"] || info["state"] != "done" {
                continue;
            }
            let id = s(&info, "id");
            let Ok(prior) = self.load(id) else { continue };
            if !compatible(&prior) {
                continue;
            }
            let Ok(dir) = self.folder(id) else { continue };
            if same_audio(&active.join("audio.wav"), &dir.join("audio.wav")).unwrap_or(false) {
                compare(&prior, rows);
                break;
            }
        }
    }

    fn source_file(&self, track: &str) -> Option<PathBuf> {
        if self.current["separateTracks"] != true || !SOURCES.contains(&track) {
            return None;
        }
        let path = self.dir().ok()?.join(format!("{track}.wav"));
        track_size(&path, false).ok()?;
        Some(path)
    }

    pub(super) fn available_tracks(&self) -> Value {
        json!(SOURCES
            .into_iter()
            .filter(|track| self.source_file(track).is_some())
            .collect::<Vec<_>>())
    }

    pub(super) fn playback_file(&self, m: &Value) -> Res<PathBuf> {
        if m.get("track").is_none() || m["track"] == "mixed" {
            return Ok(self.dir()?.join("audio.wav"));
        }
        if m["id"] != self.current["id"] {
            return Err(super::MISSING.into());
        }
        self.source_file(s(m, "track"))
            .ok_or_else(|| "이 회의에서 재생할 수 없는 음성 트랙입니다.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_review_uses_only_matched_audio_modes_and_raw_segments() {
        let home = tempfile::tempdir().unwrap();
        let mut ctl = Controller::new(
            home.path().into(),
            std::sync::Arc::new(|_| {}),
            std::sync::Arc::new(false.into()),
        )
        .unwrap();
        let opts = json!({"quality":"koasr","language":"ko","transcriptMode":"clean"});
        let original = ctl.begin("회의").unwrap();
        fs::write(&original, b"same audio").unwrap();
        stamp(&mut ctl.current, &opts);
        ctl.current["state"] = "done".into();
        ctl.current["duration"] = json!(40.0);
        ctl.current["rows"] = json!([
            {"start":0,"end":20,"a":"민준이 먼저 확인","text":"직접 수정한 비공개 문장","status":"manual"},
            {"start":20,"end":40,"a":"기존 원문","text":"교정 후","status":"manual"}
        ]);
        ctl.save().unwrap();
        let next = json!([
            {"start":0.0,"end":20.0,"a":"민주가 먼저 확인","b":"","bSkipped":true},
            {"start":20.0,"end":40.0,"a":"기존 원문","b":"","bSkipped":true}
        ]);
        let compare = |ctl: &Controller, opts: &Value| {
            let mut rows = next.as_array().unwrap().clone();
            ctl.mark_repeated_audio(opts, &mut rows);
            dueting_ai::compare(&rows)
        };
        assert_eq!(compare(&ctl, &opts)[0]["status"], "check");
        let duplicate = ctl.begin("새 파일").unwrap();
        ctl.current["state"] = "ready".into();
        ctl.current["duration"] = json!(40.0);
        fs::write(&duplicate, b"more audio").unwrap();
        assert_eq!(compare(&ctl, &opts)[0]["status"], "solo");
        fs::copy(&original, &duplicate).unwrap();
        let rows = compare(&ctl, &opts);
        assert_eq!(rows[0]["status"], "check");
        assert_eq!(rows[1]["status"], "solo");
        assert!(!json!(rows).to_string().contains("비공개"));
        assert_eq!(rows[0]["text"], "민주가 먼저 확인");
        for (key, value) in [
            ("quality", "qwen"),
            ("language", "en"),
            ("transcriptMode", "verbatim"),
        ] {
            let mut changed = opts.clone();
            changed[key] = value.into();
            assert_eq!(compare(&ctl, &changed)[0]["status"], "solo");
        }
        ctl.current["state"] = "partial".into();
        ctl.current["rows"] = next.clone();
        assert_eq!(compare(&ctl, &opts)[0]["status"], "check");
        let mut shifted = next.as_array().unwrap().clone();
        shifted[0]["start"] = json!(0.2);
        ctl.mark_repeated_audio(&opts, &mut shifted);
        assert!(shifted[0].get("repeatCheck").is_none());
    }

    #[test]
    fn style_and_statistics_preserve_original_run() {
        let mut doc = json!({"id":"one","rows":[]});
        stamp(&mut doc, &json!({"quality":"koasr","language":"ko"}));
        let clean = super::super::documents::version(&doc);
        assert_eq!(doc["transcriptMode"], "clean");
        doc.as_object_mut().unwrap().remove("transcriptMode");
        assert_eq!(clean, super::super::documents::version(&doc));
        stamp(
            &mut doc,
            &json!({"quality":"koasr","language":"ko","transcriptMode":"verbatim"}),
        );
        assert_ne!(clean, super::super::documents::version(&doc));
        stamp(
            &mut doc,
            &json!({"quality":"qwen","language":"ko","transcriptMode":"verbatim"}),
        );
        assert!(doc.get("transcriptMode").is_none());
        let run = json!({"rows":[{"a":"결제","glossaryCheck":true},{"a":"","coverageCheck":true}],"modelStats":[{"missing":1}]});
        let summary = stats(&run, Duration::from_millis(230), true);
        assert_eq!(summary["models"][0]["missing"], 1);
        assert_eq!(summary["elapsedMs"], 230);
        assert_eq!(summary["glossaryMatches"], 1);
        assert_eq!(summary["coverageChecks"], 1);
        assert_eq!(
            dueting_ai::compare(run["rows"].as_array().unwrap())[0]["glossaryCheck"],
            true
        );
    }
}
