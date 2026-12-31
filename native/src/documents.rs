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

#[path = "provenance.rs"]
mod provenance;
pub(super) use provenance::check_publish;

const FILES: [(&str, &str); 4] = [
    ("final", "전사문.md"),
    ("a", "원문-A.md"),
    ("b", "원문-B.md"),
    ("minutes", "회의록.md"),
];
const EMPTY: &str = "[인식 결과 없음]";
const STORE: &str = "Markdown 파일을 저장할 수 없습니다. 폴더 권한과 남은 공간을 확인해 주세요.";
pub(super) const CHANGED: &str =
    "회의 기록이 변경됐습니다. 작성한 내용을 보관하고 편집기를 다시 열어 주세요.";

// Hash only source fields. Serializing floating-point seconds a second time
// can change the last decimal, so use the same millisecond precision as SRT.
fn transcript_version(doc: &Value) -> String {
    let mut hash = Sha256::new();
    if doc["transcriptMode"] == "verbatim" {
        hash.update(b"verbatim");
    }
    serde_json::to_writer(
        &mut hash,
        &(
            &doc["id"],
            &doc["state"],
            &doc["quality"],
            &doc["language"],
            &doc["recordingInterrupted"],
        ),
    )
    .unwrap();
    for r in doc["rows"].as_array().into_iter().flatten() {
        serde_json::to_writer(
            &mut hash,
            &(
                &r["id"],
                clock(&r["start"], true),
                clock(&r["end"], true),
                &r["a"],
                &r["b"],
                &r["bSkipped"],
                &r["text"],
                &r["status"],
                &r["speaker"],
                &r["speakerOverlap"],
                &r["glossarySuggestion"],
                &r["beforeGlossary"],
            ),
        )
        .unwrap();
    }
    STANDARD.encode(hash.finalize())
}

pub(super) fn version(doc: &Value) -> String {
    let mut hash = Sha256::new();
    serde_json::to_writer(
        &mut hash,
        &(
            transcript_version(doc),
            &doc["title"],
            &doc["minutes"],
            &doc["minutesSource"],
        ),
    )
    .unwrap();
    if let Some(review) = doc.get("minutesReview") {
        serde_json::to_writer(&mut hash, review).unwrap();
    }
    STANDARD.encode(hash.finalize())
}

pub(super) fn minutes_stale(doc: &Value) -> bool {
    !s(doc, "minutes").is_empty() && s(doc, "minutesSource") != transcript_version(doc)
}

fn review_for_save(message: &Value, row_count: usize) -> Res<Option<&Value>> {
    const INVALID: &str = "검토할 회의록 항목의 형식이나 원문 구간을 확인하세요.";
    static TASK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"^([^|〔〕]+) 〔(?:원문 대조 필요|근거 [0-9]{2,}:[0-5][0-9]:[0-5][0-9])〕 \| ([^|〔〕]+) \| ([^|〔〕]+)$",
        )
        .unwrap()
    });
    fn line(text: &str, limit: usize) -> bool {
        !text.trim().is_empty()
            && text.chars().count() <= limit
            && !text.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
    }

    let Some(review) = message.get("minutesReview") else {
        return Ok(None);
    };
    let tasks = review["tasks"].as_array().ok_or(INVALID)?;
    let items = review["items"].as_array().ok_or(INVALID)?;
    if review.as_object().is_none_or(|obj| obj.len() != 2)
        || tasks.len() > 3200
        || items.len() > 500
        || review.to_string().len() > 1024 * 1024
    {
        return Err(INVALID.into());
    }
    for task in tasks {
        let fields = TASK
            .captures(task.as_str().ok_or(INVALID)?)
            .ok_or(INVALID)?;
        if ["- ", "* ", "+ "]
            .iter()
            .any(|bullet| fields[1].trim_start().starts_with(bullet))
            || !(1..=3).all(|index| line(&fields[index], 1000))
        {
            return Err(INVALID.into());
        }
    }
    for item in items {
        let rows = item["rows"].as_array().ok_or(INVALID)?;
        if item.as_object().is_none_or(|obj| {
            obj.keys()
                .any(|key| !matches!(key.as_str(), "section" | "reason" | "rows" | "text"))
        }) || !line(s(item, "section"), 16)
            || !line(s(item, "reason"), 100)
            || (item.get("text").is_some() && !line(s(item, "text"), 200))
            || rows.len() > 3
            || rows
                .iter()
                .any(|r| r.as_u64().is_none_or(|n| n >= row_count as u64))
        {
            return Err(INVALID.into());
        }
    }
    Ok((!tasks.is_empty() || !items.is_empty()).then_some(review))
}

fn valid_stats(stats: &Value) -> bool {
    let Some(attempts) = stats["attempts"].as_array() else { return false };
    if !(1..=160).contains(&attempts.len()) || !stats["revision"].is_boolean()
        || !stats["elapsedMs"].is_u64() || stats.as_object().is_none_or(|v| v.len() != 3)
    {
        return false;
    }
    let mut next = 1;
    let mut chunks = 0;
    for row in attempts {
        if row["attempt"] != next || next > 5 || !row["elapsedMs"].is_u64()
            || row.as_object().is_none_or(|v| v.len() != 4)
            || !llm::valid_id(s(row, "model"))
        {
            return false;
        }
        match s(row,"outcome") {
            "ok" => { chunks += 1; next = 1; }
            "limit" | "timeout" | "busy" => next += 1,
            _ => return false,
        }
    }
    chunks <= 32 && next == 1
}

pub(super) fn set_minutes(doc: &mut Value, message: &Value) -> Res<()> {
    if message["id"] != doc["id"] || message["sourceVersion"] != version(doc) {
        return Err(CHANGED.into());
    }
    let review = review_for_save(message, doc["rows"].as_array().map_or(0, Vec::len))?;
    if minutes_stale(doc) && !platform::confirm(
        "현재 전사문과 회의록을 대조했나요?",
        "전사문이 변경됐거나 이전 버전의 회의록입니다. 결정 사항과 수치, 담당자를 확인한 경우에만 현재 전사문에 연결해 저장하세요.",
    ) {
        return Err("회의록을 저장하지 않았습니다. 현재 전사문을 확인해 주세요.".into());
    }
    if let Some(stats) = message.get("minutesStats") {
        if !valid_stats(stats) {
            return Err("초안 실행 기록을 확인하세요.".into());
        }
        doc["minutesStats"] = stats.clone();
    } else if let Some(obj) = doc.as_object_mut() {
        obj.remove("minutesStats");
    }
    doc["minutesSource"] = transcript_version(doc).into();
    doc["minutes"] = message["value"].clone();
    if let Some(review) = review {
        doc["minutesReview"] = review.clone();
    } else if let Some(obj) = doc.as_object_mut() {
        obj.remove("minutesReview");
    }
    Ok(())
}

pub(super) fn coverage(doc: &Value, kind: &str) -> String {
    let mut labels = vec![];
    if doc["recordingInterrupted"] == true {
        labels.push("녹음 중단")
    }
    if doc["state"] == "partial" {
        labels.push("일부 전사")
    }
    if kind == "minutes" && !s(doc, "id").is_empty() && minutes_stale(doc) {
        labels.push("회의록 원문 재확인")
    }
    if kind == "b"
        && doc["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|row| row["bSkipped"] == true || s(row, "b").trim().is_empty())
    {
        labels.push("일부 구간만 수록")
    }
    labels.join(" · ")
}

pub(super) fn pending(row: &Value) -> bool {
    !matches!(s(row, "status"), "match" | "manual" | "solo")
        || (row["status"] != "manual"
            && !s(row, "glossarySuggestion").is_empty()
            && row["glossarySuggestion"] != row["text"])
}

fn speaker(row: &Value) -> String {
    let mut label = clean(s(row, "speaker")).replace('\n', " ");
    if row["speakerOverlap"] == true {
        if !label.is_empty() {
            label.push_str(" · ");
        }
        label.push_str("동시 발화");
    }
    label
}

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
    let mut title = if title.is_empty() {
        "회의 기록".to_owned()
    } else {
        literal(&title)
    };
    let warning = coverage(doc, kind);
    if !warning.is_empty() {
        title.push_str(&format!(" · {warning}"));
    }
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
        let flag = if selected && pending(row) {
            " · 재확인"
        } else {
            ""
        };
        let corrected = if selected && row["beforeGlossary"].is_string() {
            " · 용어 교정"
        } else {
            ""
        };
        text.push_str(&format!("\n\n**{time}{flag}{corrected}"));
        if selected {
            let label = speaker(row);
            if !label.is_empty() {
                text.push_str(&format!(" · {}", literal(&label)));
            }
        }
        text.push_str("**  \n");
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
            if let Some(obj) = sorted.as_object_mut() {
                obj.remove("minutesSource");
                obj.remove("minutesReview");
                obj.remove("minutesStats");
                if minutes_stale(doc) {
                    obj.insert("minutesStale".into(), true.into());
                }
            }
            // A local, unaccepted spelling may contain a private nickname.
            for row in sorted["rows"].as_array_mut().into_iter().flatten() {
                if let Some(obj) = row.as_object_mut() {
                    obj.remove("glossarySuggestion");
                }
            }
            sorted.sort_all_objects();
            return serde_json::to_string_pretty(&sorted)
                .map_err(|_| "JSON을 만들 수 없습니다.".into());
        }
        "md" => return Ok(markdown(doc, "final").unwrap_or_default()),
        "srt" | "txt" => {}
        _ => return Err("지원하지 않는 내보내기 형식입니다.".into()),
    }
    let mut blocks = vec![];
    let warning = coverage(doc, "final");
    for row in doc["rows"].as_array().into_iter().flatten() {
        let text = s(row, "text").trim();
        let mut body = String::new();
        if blocks.is_empty() && !warning.is_empty() {
            body.push_str(&format!("[{warning}] "));
        }
        let label = speaker(row);
        if !label.is_empty() {
            body.push_str(&format!("[{label}] "));
        }
        body.push_str(if text.is_empty() { EMPTY } else { text });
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
            blocks.push(body);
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

pub(super) fn before_retranscription(doc: &Value, dir: &Path, next: &[Value]) -> Res<()> {
    if !next.iter().any(|r| !s(r, "a").trim().is_empty() || !s(r, "b").trim().is_empty()) {
        return Err("새 전사에 인식된 문장이 없어 이전 결과를 유지했습니다.".into());
    }
    let edited = doc["rows"].as_array().is_some_and(|rows| rows.iter().any(|r| {
        r["status"] == "manual" || !s(r, "speaker").is_empty() || r["speakerOverlap"] == true
    }));
    if edited {
        sync(doc, dir)?;
        let path = archive(&dir.join("Markdown/전사문.md"), "재전사전");
        atomic(&path, markdown(doc, "final").ok_or(STORE)?.as_bytes())?;
    }
    Ok(())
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
    fn source_version_guards_notes_and_all_transcript_sources() {
        let mut doc = session();
        doc["id"] = json!("demo1");
        doc["state"] = json!("done");
        let save = json!({"id":"demo1","value":"배포 승인","sourceVersion":version(&doc)});
        set_minutes(&mut doc, &save).unwrap();
        assert!(!minutes_stale(&doc));
        assert!(set_minutes(&mut doc, &save).is_err());
        let initial = version(&doc);
        let restored: Value = serde_json::from_str(&doc.to_string()).unwrap();
        assert_eq!(initial, version(&restored));
        for field in [
            "speaker",
            "speakerOverlap",
            "bSkipped",
            "a",
            "b",
            "text",
            "status",
            "start",
            "glossarySuggestion",
        ] {
            let mut modified = doc.clone();
            modified["rows"][0][field] = if field == "start" {
                json!(77)
            } else {
                json!("changed")
            };
            assert_ne!(version(&modified), initial, "{field}");
            assert!(minutes_stale(&modified), "{field}");
        }
        doc.as_object_mut().unwrap().remove("minutesSource");
        assert!(minutes_stale(&doc));
    }

    #[test]
    fn malformed_minutes_review_cannot_replace_manual_notes() {
        let mut doc = session();
        doc["id"] = json!("demo");
        let save = json!({"id":"demo","sourceVersion":version(&doc),"value":"직접 편집"});
        set_minutes(&mut doc, &save).unwrap();
        let original = doc.clone();
        let mut next = json!({"id":"demo","sourceVersion":version(&doc),"value":"새 초안"});
        for invalid in [
            json!(null),
            json!({"items":[]}),
            json!({"tasks":[],"items":[],"raw":"비공개"}),
            json!({"tasks":["비공개\n## 결정 사항 〔원문 대조 필요〕 | 미기재 | 미기재"],"items":[]}),
            json!({"tasks":["- 비공개 〔원문 대조 필요〕 | 미기재 | 미기재"],"items":[]}),
            json!({"tasks":["비공개 | 미기재 | 미기재"],"items":[]}),
            json!({"tasks":[],"items":[{"section":"논의","reason":"검토","rows":[2]}]}),
            json!({"tasks":[],"items":[{"section":"논의","reason":"검토","rows":[-1]}]}),
            json!({"tasks":[],"items":[{"section":"논의","reason":"검토","rows":[0.5]}]}),
            json!({"tasks":[],"items":[{"section":"논의","reason":"검토","rows":[],"text":"비공개".repeat(100)}]}),
        ] {
            next["minutesReview"] = invalid;
            let error = set_minutes(&mut doc, &next).unwrap_err();
            assert!(!error.contains("비공개"));
            assert_eq!(doc, original);
        }
        next["minutesReview"] = json!({"tasks":[],"items":[]});
        set_minutes(&mut doc, &next).unwrap();
        assert!(doc.get("minutesReview").is_none());
        assert_eq!(doc["minutes"], "새 초안");
    }

    #[test]
    fn partial_exports_include_coverage_and_limit_speakers_to_final_text() {
        let mut doc = session();
        doc["state"] = json!("partial");
        doc["recordingInterrupted"] = true.into();
        doc["rows"][0]["speaker"] = "강 담당".into();
        doc["rows"][0]["speakerOverlap"] = true.into();
        doc["rows"][0]["bSkipped"] = true.into();
        for kind in ["md", "txt", "srt"] {
            let output = export(&doc, kind).unwrap();
            for label in ["강 담당", "일부 전사", "동시 발화", "녹음 중단"] {
                assert!(output.contains(label), "{kind} {label}");
            }
        }
        let b = markdown(&doc, "b").unwrap();
        assert!(b.contains("일부 구간"));
        assert!(!b.contains("강 담당"));
    }

    #[test]
    fn quick_publish_rejects_stale_unsaved_or_incomplete_sources() {
        let mut doc = json!({"id":"doc","state":"done","title":"검토","rows":[
            {"id":1,"text":"보류","a":"승인","b":"보류","status":"manual","start":0,"end":10,"speaker":"윤"}
        ]});
        let minutes =
            "## 결정 사항\n- 보류 〔근거 00:00:00〕\n## 후속 작업\n- 범위 확인 | 운영팀 | 금요일";
        let save = json!({"id":"doc","value":minutes,"sourceVersion":version(&doc)});
        set_minutes(&mut doc, &save).unwrap();
        let body=concat!(
            "h1. 회의록 · 검토\n\nh2. 회의 개요\n||항목||내용||\n|일시|미기재|\n|참석자|미기재|\n\n",
            "h2. 안건\n미기재\n\nh2. 논의 내용\n미기재\n\nh2. 결정 사항\n* 보류 〔근거 00:00:00〕\n\n",
            "h2. 후속 작업\n||작업||담당자||기한||\n|범위 확인|운영팀|금요일|\n");
        let msg = json!({"id":"doc","sourceVersion":version(&doc),"quick":true,"source":"minutes","summary":"[회의록] 검토","description":body});
        assert!(check_publish(&doc, &msg).unwrap().is_empty());
        let mut ambiguous = doc.clone();
        ambiguous["rows"].as_array_mut().unwrap().push(json!(
            {"text":"다른 발언","start":0.5,"end":0.95,"status":"manual"}
        ));
        let mut candidate=msg.clone();
        candidate["quick"]=false.into();
        candidate["sourceVersion"]=version(&ambiguous).into();
        assert!(check_publish(&ambiguous, &candidate).unwrap().contains("원문 대조 필요"));
        for field in ["sourceVersion", "source", "description", "summary", "id"] {
            let mut wrong = msg.clone();
            wrong[field] = "변경".into();
            assert!(check_publish(&doc, &wrong).is_err(), "{field}");
        }
        let mut raw = msg.clone();
        raw["source"] = "final".into();
        raw["summary"] = "[전사문] 검토".into();
        raw["description"] = "h1. 검토\n\n*00:00:00 · 윤*\n보류\n".into();
        assert!(check_publish(&doc, &raw).unwrap().is_empty());
        for review in [
            json!({"tasks":["비공개 〔근거 00:00:00〕 | 담당 | 내일"],"items":[]}),
            json!({"tasks":[],"items":[{"section":"결정 사항","reason":"검토","rows":[0],"text":"비공개"}]}),
        ] {
            let mut pending = doc.clone();
            pending["minutesReview"] = review;
            let mut candidate = msg.clone();
            candidate["sourceVersion"] = version(&pending).into();
            assert!(check_publish(&pending, &candidate).is_err());
            candidate["quick"] = false.into();
            let warning = check_publish(&pending, &candidate).unwrap();
            assert!(!warning.is_empty() && !warning.contains("비공개"));
            let mut transcript = raw.clone();
            transcript["sourceVersion"] = candidate["sourceVersion"].clone();
            assert!(check_publish(&pending, &transcript).unwrap().is_empty());
        }
        for (index, warning) in [
            "회의록",
            "일부 전사",
            "녹음 중단",
            "재확인",
            "일부 구간",
            "원문 대조 필요",
            "원문 대조 필요",
            "동시 발화",
        ]
        .iter()
        .enumerate()
        {
            let mut next = doc.clone();
            let mut candidate = msg.clone();
            match index {
                0 => next["rows"][0]["text"] = "취소".into(),
                1 => next["state"] = "partial".into(),
                2 => next["recordingInterrupted"] = true.into(),
                3 => next["rows"][0]["status"] = "suggested".into(),
                4 => {
                    next["rows"][0]["bSkipped"] = true.into();
                    next["rows"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"text":"확인","b":"확인","status":"match"}));
                    candidate["source"] = "b".into();
                }
                5 => next["minutes"] = "기한 〔원문 대조 필요〕".into(),
                6 => next["minutes"] = "기한 〔근거 99:00:00〕".into(),
                _ => next["rows"][0]["speakerOverlap"] = true.into(),
            };
            candidate["sourceVersion"] = version(&next).into();
            assert!(check_publish(&next, &candidate).is_err());
            candidate["quick"] = false.into();
            assert!(
                check_publish(&next, &candidate).unwrap().contains(warning),
                "{warning}"
            );
        }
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
    fn unaccepted_glossary_proposals_stay_local() {
        let mut doc = session();
        doc["rows"][1]["status"] = json!("solo");
        assert!(!export(&doc, "md").unwrap().contains("재확인"));
        doc["rows"][1]["glossarySuggestion"] = json!("UnapprovedDemo");
        assert!(export(&doc, "md").unwrap().contains("재확인"));
        for kind in ["json", "md", "srt", "txt"] {
            assert!(!export(&doc, kind).unwrap().contains("UnapprovedDemo"));
        }
        assert!(doc["rows"][1]["glossarySuggestion"].is_string());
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
    fn retranscription_keeps_confirmed_words_and_speakers_before_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = session();
        doc["rows"][0]["speaker"] = "담당자".into();
        doc["rows"][0]["status"] = "manual".into();
        doc["rows"][0]["text"] = "확인한 금액".into();
        assert!(before_retranscription(&doc, dir.path(), &[]).is_err());
        assert!(before_retranscription(&doc, dir.path(), &[json!({"a":" ","b":""})]).is_err());
        let next = json!([{"a":"새 결과", "text":"새 결과", "start":0}]);
        before_retranscription(&doc, dir.path(), next.as_array().unwrap()).unwrap();
        doc["rows"] = next;
        sync(&doc, dir.path()).unwrap();
        let old = fs::read_dir(dir.path().join("Markdown")).unwrap().flatten()
            .find(|f| f.file_name().to_string_lossy().contains("-재전사전-")).unwrap();
        let text = fs::read_to_string(old.path()).unwrap();
        assert!(text.contains("담당자") && text.contains("확인한 금액"));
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

#[cfg(test)]
mod run_tests {
    use super::*;

    #[test]
    fn minutes_stats_are_bounded_local_metadata_only() {
        let mut doc = json!({"id":"a","rows":[]});
        let stats = json!({"elapsedMs":15294,"revision":false,"attempts":[
            {"attempt":1,"model":"Primary","elapsedMs":520,"outcome":"timeout"},
            {"attempt":2,"model":"Primary","elapsedMs":155,"outcome":"busy"},
            {"attempt":3,"model":"GLM-2","elapsedMs":600,"outcome":"ok"}]});
        let mut msg = json!({"id":"a","sourceVersion":version(&doc),"value":"기록","minutesStats":stats});
        set_minutes(&mut doc,&msg).unwrap();
        assert_eq!(doc["minutesStats"],stats);
        assert!(!export(&doc,"json").unwrap().contains("GLM-2"));
        assert!(!markdown(&doc,"minutes").unwrap().contains("GLM-2"));
        msg["sourceVersion"]=version(&doc).into();
        for (field,value) in [("text",json!("private")),("model",json!("bad\nid")),
                              ("attempt",json!(4)),("outcome",json!("ok"))] {
            let mut bad=msg.clone();
            bad["minutesStats"]["attempts"][0][field]=value;
            assert!(set_minutes(&mut doc,&bad).is_err(),"{field}");
            assert_eq!(doc["minutesStats"],stats);
        }
        msg.as_object_mut().unwrap().remove("minutesStats");
        set_minutes(&mut doc,&msg).unwrap();
        assert!(doc.get("minutesStats").is_none());
    }
}
