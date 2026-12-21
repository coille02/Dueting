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
        "coverageChecks":count("coverageCheck"),"quietChecks":count("quietCheck")})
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

impl Controller {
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
