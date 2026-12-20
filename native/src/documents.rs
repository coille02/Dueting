//! Local exports. Only the title, chosen transcript, raw transcripts and
//! editable notes belong in the four automatically generated Markdown files.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
};

const FILES: [(&str, &str); 4] = [
    ("final", "전사문.md"),
    ("a", "원문-A.md"),
    ("b", "원문-B.md"),
    ("minutes", "회의록.md"),
];
const EMPTY: &str = "[인식 결과 없음]";
const STORE: &str = "Markdown 파일을 저장할 수 없습니다. 폴더 권한과 남은 공간을 확인해 주세요.";

fn clock(value: &Value, subtitle: bool) -> String {
    let seconds = value
        .as_f64()
        .filter(|v| (0.0..9e12).contains(v))
        .unwrap_or_default();
    let ms = (seconds * 1000.0).round() as u64;
    let mut time = format!(
        "{:02}:{:02}:{:02}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1_000 % 60
    );
    if subtitle {
        time.push_str(&format!(",{:03}", ms % 1000));
    }
    time
}

fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}'], "\n")
        .replace('\t', " ")
        .chars()
        .filter(|&c| {
            c == '\n'
                || (!c.is_control()
                    && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

// Mirror ui/documents.js. Escape Markdown punctuation and list markers in
// transcript data, while leaving Markdown authored in the notes editor intact.
fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (line_no, line) in text.split('\n').enumerate() {
        if line_no != 0 {
            out.push('\n');
        }
        let body = line.trim_start();
        let indent = line.len() - body.len();
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        let suffix = &body[digits..];
        let list = digits > 0
            && suffix.starts_with(['.', ')'])
            && suffix[1..].starts_with(char::is_whitespace);
        for (i, c) in line.char_indices() {
            if matches!(c, '\\' | '\u{60}' | '*' | '_' | '<' | '[' | '~' | '|')
                || (i == indent && matches!(c, '#' | '>' | '+' | '-'))
                || (list && i == indent + digits)
            {
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

fn markdown(doc: &Value, kind: &str) -> Option<String> {
    let title = clean(s(doc, "title"))
        .split('\n')
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let title = if title.is_empty() {
        "회의 기록".to_owned()
    } else {
        literal(&title)
    };
    if kind == "minutes" {
        let body = doc["minutes"].as_str()?;
        if clean(body).is_empty() {
            return None;
        }
        let tail = if body.ends_with('\n') { "" } else { "\n" };
        return Some(format!("# 회의록 · {title}\n\n{body}{tail}"));
    }
    let rows = doc["rows"].as_array().filter(|r| !r.is_empty())?;
    let selected = kind == "final";
    let field = if selected { "text" } else { kind };
    let mut text = format!("# {title}");
    if !selected {
        text.push_str(&format!(" · 전사 원문 {}", kind.to_ascii_uppercase()));
    }
    let mut has_text = false;
    for row in rows {
        if kind == "b" && row["bSkipped"] == true {
            continue;
        }
        let body = clean(s(row, field));
        let time = clock(&row["start"], false);
        let flag = if selected && !matches!(s(row, "status"), "match" | "manual" | "solo") {
            " · 재확인"
        } else {
            ""
        };
        let corrected = if selected && row["beforeGlossary"].is_string() {
            " · 용어 교정"
        } else {
            ""
        };
        text.push_str(&format!("\n\n**{time}{flag}{corrected}**  \n"));
        if body.is_empty() {
            text.push_str(EMPTY);
        } else {
            has_text = true;
            text.push_str(&literal(&body));
        }
    }
    text.push('\n');
    (selected || has_text).then_some(text)
}

pub fn export(doc: &Value, format: &str) -> Res<String> {
    match format {
        "json" => {
            let mut sorted = doc.clone();
            sorted.sort_all_objects();
            return serde_json::to_string_pretty(&sorted)
                .map_err(|_| "JSON을 만들 수 없습니다.".into());
        }
        "md" => return Ok(markdown(doc, "final").unwrap_or_default()),
        "srt" | "txt" => {}
        _ => return Err("지원하지 않는 내보내기 형식입니다.".into()),
    }
    let mut blocks = vec![];
    for row in doc["rows"].as_array().into_iter().flatten() {
        let text = s(row, "text").trim();
        let body = if text.is_empty() { EMPTY } else { text };
        if format == "srt" {
            let start = clock(&row["start"], true);
            let end = clock(&row["end"], true);
            let n = blocks.len() + 1;
            let single = body.replace("\r\n", " ").replace(
                [
                    '\r', '\n', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
                ],
                " ",
            );
            blocks.push(format!("{n}\n{start} --> {end}\n{single}"));
        } else {
            blocks.push(body.to_owned());
        }
    }
    Ok(blocks.join(if format == "txt" { "\n" } else { "\n\n" }) + "\n")
}

fn is_regular(path: &Path) -> Res<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(STORE.into()),
    }
}

fn read_file(path: &Path) -> Res<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| STORE.into())
}

fn fingerprint(file: &Path) -> Res<String> {
    let mut hash = Sha256::new();
    io::copy(&mut read_file(file)?, &mut hash).map_err(|_| STORE)?;
    Ok(STANDARD.encode(hash.finalize()))
}

fn archive(file: &Path, reason: &str) -> PathBuf {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    file.with_file_name(format!("{stem}-{reason}-{}.md", uuid::Uuid::new_v4()))
}

pub fn sync(doc: &Value, session_dir: &Path) -> Res<()> {
    if !fs::symlink_metadata(session_dir).is_ok_and(|m| m.is_dir()) {
        return Err(STORE.into());
    }
    let folder = session_dir.join("Markdown");
    match fs::DirBuilder::new().mode(0o700).create(&folder) {
        Ok(()) => {}
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists
                && fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) => {}
        _ => return Err(STORE.into()),
    }
    let manifest = folder.join(".dueting-hashes.json");
    let saved: BTreeMap<String, String> = if is_regular(&manifest)? {
        let file = read_file(&manifest)?;
        serde_json::from_reader(file.take(4096)).unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    let mut next = saved.clone();
    for (kind, name) in FILES {
        let file = folder.join(name);
        let present = is_regular(&file)?;
        let prior = saved.get(name);
        let Some(text) = markdown(doc, kind) else {
            if present && prior.is_some() && Some(&fingerprint(&file)?) == prior {
                fs::rename(&file, archive(&file, "이전")).map_err(|_| STORE)?;
            }
            next.remove(name);
            continue;
        };
        let digest = STANDARD.encode(Sha256::digest(text.as_bytes()));
        // Editing unrelated fields must never replace a user's external edits.
        if present && prior == Some(&digest) {
            continue;
        }
        if present {
            let current = fingerprint(&file)?;
            if current == digest {
                next.insert(name.to_owned(), digest);
                continue;
            }
            if prior != Some(&current) {
                let mut src = read_file(&file)?;
                let mut backup = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(archive(&file, "외부편집"))
                    .map_err(|_| STORE)?;
                io::copy(&mut src, &mut backup).map_err(|_| STORE)?;
                backup.sync_all().map_err(|_| STORE)?;
            }
        }
        atomic(&file, text.as_bytes())?;
        next.insert(name.to_owned(), digest);
    }
    if next != saved {
        atomic(&manifest, &serde_json::to_vec(&next).map_err(|_| STORE)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Value {
        json!({"title": "운영 회의", "rows":[
            {"start":1.25, "end":4.2, "a":"원문 하나", "b":"", "text":"수정 문장", "status":"manual"},
            {"start":3599.9999, "end":3600.55, "a":"", "b":"일정", "text":"예정", "status":"suggested"}
        ]})
    }

    #[test]
    fn txt_md_srt_and_json_use_session_timestamps_and_text() {
        let doc = session();
        assert_eq!(
            export(&doc, "md").unwrap(),
            "# 운영 회의\n\n**00:00:01**  \n수정 문장\n\n**01:00:00 · 재확인**  \n예정\n"
        );
        assert_eq!(export(&doc, "txt").unwrap(), "수정 문장\n예정\n");
        assert_eq!(export(&doc, "srt").unwrap(), "1\n00:00:01,250 --> 00:00:04,200\n수정 문장\n\n2\n01:00:00,000 --> 01:00:00,550\n예정\n");
        let roundtrip: Value = serde_json::from_str(&export(&doc, "json").unwrap()).unwrap();
        assert_eq!(roundtrip, doc);
        assert!(export(&doc, "invalid").is_err());
    }

    #[test]
    fn optional_comparison_preserves_real_missing_segments_only() {
        let mut doc = session();
        doc["rows"][0]["status"] = json!("solo");
        doc["rows"][0]["bSkipped"] = json!(true);
        let selected = markdown(&doc, "final").unwrap();
        assert!(!selected.contains("00:00:01 · 재확인"));
        let b = markdown(&doc, "b").unwrap();
        assert!(!b.contains("00:00:01"));
        assert!(b.contains("01:00:00"));
        doc["rows"][1]["b"] = json!("");
        assert!(markdown(&doc, "b").is_none());
    }

    #[test]
    fn only_notes_keep_intentional_markdown() {
        let doc = json!({"title":"[회의](url)\r\n\u{202e}제목","rows":[
            {"text":"# 헤더\n1. 번호\n - 목록\u{2028}<html>\n*강조*","status":"match"}
        ],"minutes":"## 안건\n- 확인\n\t- 상세\n"});
        assert_eq!(export(&doc, "md").unwrap(), "# \\[회의](url) 제목\n\n**00:00:00**  \n\\# 헤더\n1\\. 번호\n \\- 목록\n\\<html>\n\\*강조\\*\n");
        assert_eq!(
            markdown(&doc, "minutes").unwrap(),
            "# 회의록 · \\[회의](url) 제목\n\n## 안건\n- 확인\n\t- 상세\n"
        );
    }

    #[test]
    fn raw_snapshots_stay_separate_and_stale_versions_are_archived() {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = session();
        let folder = dir.path().join("Markdown");
        sync(&doc, dir.path()).unwrap();
        let a = fs::read_to_string(folder.join("원문-A.md")).unwrap();
        let b = fs::read_to_string(folder.join("원문-B.md")).unwrap();
        assert!(a.contains("원문 하나") && !a.contains("일정") && !a.contains("수정 문장"));
        assert!(b.contains("일정") && !b.contains("원문 하나") && !b.contains("재확인"));
        assert!(!folder.join("회의록.md").exists());
        doc["rows"][1]["b"] = json!("");
        sync(&doc, dir.path()).unwrap();
        assert!(!folder.join("원문-B.md").exists());
        assert!(fs::read_dir(&folder).unwrap().any(|item| item
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("-이전-")));
    }

    #[test]
    fn external_edits_are_preserved_once_and_symlinks_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = session();
        let folder = dir.path().join("Markdown");
        let file = folder.join("전사문.md");
        sync(&doc, dir.path()).unwrap();
        fs::write(&file, "외부 변경").unwrap();
        doc["minutes"] = json!("## 안건\n- 확인");
        sync(&doc, dir.path()).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "외부 변경");
        doc["title"] = json!("새 회의");
        sync(&doc, dir.path()).unwrap();
        sync(&doc, dir.path()).unwrap();
        let backups = fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|path| path.to_string_lossy().contains("-외부편집-"))
            .collect::<Vec<_>>();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), "외부 변경");
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&backups[0], &file).unwrap();
        assert!(sync(&doc, dir.path()).is_err());
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), "외부 변경");
    }
}
