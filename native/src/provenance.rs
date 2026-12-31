//! The native boundary rebuilds quick posts from saved content. A preview
//! may be edited, but still requires the same session revision and a native prompt.
use super::*;
use dueting_ai::{local_task_title, partition_tasks};

fn unresolved(notes: &str, rows: &[Value]) -> bool {
    if notes.contains("〔원문 대조 필요〕") {
        return true;
    }
    if !notes.contains("〔근거 ") {
        return false;
    }
    let mut times = std::collections::HashMap::new();
    for stamp in rows
        .iter()
        .filter_map(|row| {
            let start = row["start"].as_f64()?;
            (start >= 0.0 && row["end"].as_f64()? > start)
                .then(|| clock(&Value::from(start.floor()), false))
        })
    {
        *times.entry(stamp).or_insert(0) += 1;
    }
    notes.split("〔근거 ").skip(1).any(|part| {
        part.split_once('〕')
            .is_none_or(|(stamp, _)| times.get(stamp) != Some(&1))
    })
}

pub(crate) fn check_publish(doc: &Value, m: &Value) -> Res<String> {
    let kind = s(m, "source");
    let label = match kind {
        "minutes" => "회의록",
        "final" => "전사문",
        "a" => "전사 원문 A",
        "b" => "전사 원문 B",
        _ => return Err(CHANGED.into()),
    };
    if m["id"] != doc["id"] || m["sourceVersion"] != version(doc) {
        return Err(CHANGED.into());
    }
    let rows = doc["rows"].as_array().ok_or(CHANGED)?;
    if matches!(kind, "a" | "b")
        && !rows
            .iter()
            .any(|r| !(kind == "b" && r["bSkipped"] == true) && !s(r, kind).trim().is_empty())
    {
        return Err("선택한 전사 원문에 게시할 내용이 없습니다.".into());
    }
    let mut warnings = vec![];
    let coverage = coverage(doc, kind);
    if !coverage.is_empty() {
        warnings.push(coverage.as_str());
    }
    if rows
        .iter()
        .any(|row| pending(row) || s(row, "text").trim().is_empty())
    {
        warnings.push("재확인할 구간이 있습니다.");
    }
    if kind == "a" && rows.iter().any(|r| s(r, "a").trim().is_empty()) {
        warnings.push("인식하지 못한 구간이 있습니다.");
    }
    if rows.iter().any(|r| r["speakerOverlap"] == true) {
        warnings.push("동시 발화 구간을 확인하세요.");
    }
    if kind == "minutes" && unresolved(s(doc, "minutes"), rows) {
        warnings.push("원문 대조 필요");
    }
    if kind == "minutes" {
        if clean(s(m, "description")).lines().any(|line| {
            line.trim().split_once(char::is_whitespace).is_some_and(|(prefix, name)| {
                matches!(prefix, "h1." | "h2." | "h3." | "h4." | "h5." | "h6."
                    | "#" | "##" | "###" | "####" | "#####" | "######")
                    && local_task_title(name)
            })
        }) {
            return Err("확인 필요 후속 작업은 게시할 수 없습니다. 미리보기를 확인하세요.".into());
        }
        if !partition_tasks(&clean(s(doc, "minutes"))).1.is_empty() {
            warnings.push("확인 필요 후속 작업은 자동 게시에서 제외됩니다.");
        }
    }
    if kind == "minutes" && doc.get("minutesReview").is_some() {
        warnings.push("회의록에 검토하지 않은 항목이 있습니다.");
    }
    if m["quick"] == true {
        if !warnings.is_empty() || rows.is_empty() || doc["state"] != "done" {
            return Err(
                "일부 내용이 누락됐거나 재확인이 필요합니다. 미리보기에서 확인하세요.".into(),
            );
        }
        let title = s(doc, "title").replace(['\n', '\r'], " ");
        if m["summary"] != format!("[{label}] {title}").trim()
            || s(m, "description") != jira(doc, kind)
        {
            return Err("저장된 문서와 게시할 내용이 다릅니다. 미리보기에서 확인하세요.".into());
        }
    }
    Ok(warnings.join(" · "))
}

// Preserve the escaping used by ui/documents.js for generated Jira markup.
// A formatting mismatch requires the regular preview and confirmation flow.
fn wiki_line(text: &str) -> String {
    let mut out = String::new();
    let start = text.len() - text.trim_start().len();
    let mut chars = text.char_indices().peekable();
    let mut prev = None;
    while let Some((at, ch)) = chars.next() {
        let next = chars.peek().map(|(_, c)| *c);
        let head = ch == '.'
            && at == start + 2
            && text.get(start..at).is_some_and(|prefix| {
                matches!(
                    prefix.to_ascii_lowercase().as_str(),
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "bq"
                )
            });
        if head
            || "\\{}[]!|*^~#<>".contains(ch)
            || ("_+-".contains(ch)
                && !(prev.is_some_and(char::is_alphanumeric)
                    && next.is_some_and(char::is_alphanumeric)))
            || (ch == '?' && next == Some('?'))
        {
            out.push('\\');
        }
        out.push(ch);
        prev = Some(ch);
    }
    out
}

fn jira(doc: &Value, kind: &str) -> String {
    let title = clean(s(doc, "title"))
        .split('\n')
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let title = if title.is_empty() {
        "회의 기록"
    } else {
        &title
    };
    if kind == "minutes" {
        return notes(title, s(doc, "minutes"));
    }
    let (field, suffix) = match kind {
        "a" => ("a", " · 전사 원문 A"),
        "b" => ("b", " · 전사 원문 B"),
        _ => ("text", ""),
    };
    let mut result = format!("h1. {}{suffix}\n", wiki_line(title));
    for row in doc["rows"].as_array().into_iter().flatten() {
        let mut tag = clock(&row["start"], false);
        let label = speaker(row);
        if kind == "final" && !label.is_empty() {
            tag.push_str(&format!(" · {}", wiki_line(&label)));
        }
        let text = clean(s(row, field))
            .split('\n')
            .map(wiki_line)
            .collect::<Vec<_>>()
            .join("\n");
        result.push_str(&format!("\n*{tag}*\n{text}\n"));
    }
    result
}

fn bullet(line: &str) -> Option<&str> {
    let body = line.trim_start().strip_prefix("- ")?;
    Some(body.trim_start_matches(' '))
}

fn task(line: &str) -> String {
    let text = bullet(line.trim()).unwrap_or(line.trim());
    let mut fields = vec![];
    let mut start = 0;
    for (i, _) in text.match_indices('|') {
        if !text[..i].ends_with('\\') {
            fields.push(&text[start..i]);
            start = i + 1;
        }
    }
    fields.push(&text[start..]);
    if fields.len() > 3 {
        fields = vec![text]
    }
    fields.resize(3, "");
    let cells = fields
        .iter()
        .map(|v| {
            if v.trim().is_empty() {
                "미기재".into()
            } else {
                wiki_line(&v.trim().replace("\\|", "|"))
            }
        })
        .collect::<Vec<String>>();
    format!("|{}|", cells.join("|"))
}

fn notes(title: &str, raw: &str) -> String {
    let mut sections = vec!["회의 개요", "안건", "논의 내용", "결정 사항", "후속 작업"];
    let mut values = vec![Vec::<String>::new(); 5];
    let labels = ["일시", "참석자", "불참자"];
    let mut fields = [vec![], vec![], vec![]];
    let mut index = 2;
    let mut preamble = true;
    let (cleaned, _) = partition_tasks(&clean(raw));
    for line in cleaned.split('\n') {
        let trimmed = line.trim();
        if let Some((hashes, name)) = trimmed.split_once(' ') {
            if matches!(hashes, "#" | "##" | "###") {
                preamble = false;
                let name = name.trim();
                index = sections[..5]
                    .iter()
                    .position(|s| *s == name)
                    .unwrap_or_else(|| {
                        sections.push(name);
                        values.push(vec![]);
                        sections.len() - 1
                    });
                continue;
            }
        }
        if preamble || index == 0 {
            let field = bullet(trimmed).unwrap_or(trimmed);
            if let Some((key, value)) = field.split_once([':', '：']) {
                if let Some(i) = labels.iter().position(|k| *k == key.trim_end()) {
                    if !value.trim().is_empty() {
                        fields[i].push(value.trim().to_owned())
                    }
                    continue;
                }
            }
        }
        let item = if index == 4 {
            task(line)
        } else if let Some(body) = bullet(line) {
            format!("* {}", wiki_line(body))
        } else {
            wiki_line(line)
        };
        if index != 4 || !line.trim().is_empty() {
            values[index].push(item)
        }
    }
    if sections.len() == 5
        && fields.iter().all(Vec::is_empty)
        && values.iter().flatten().all(|v| v.trim().is_empty())
    {
        return String::new();
    }
    let mut text = format!(
        "h1. 회의록 · {}\n\nh2. 회의 개요\n||항목||내용||",
        wiki_line(title)
    );
    for (key, items) in labels.into_iter().zip(fields) {
        if key == "불참자" && items.is_empty() {
            continue;
        }
        let value = if items.is_empty() {
            "미기재".to_owned()
        } else {
            wiki_line(&items.join(", "))
        };
        text.push_str(&format!("\n|{key}|{value}|"));
    }
    for (i, (name, lines)) in sections.iter().zip(values).enumerate() {
        let body = lines.join("\n");
        let body = body.trim();
        if i == 0 {
            if !body.is_empty() {
                text.push_str(&format!("\n\n{body}"));
            }
            continue;
        }
        text.push_str(&format!("\n\nh2. {}\n", wiki_line(name)));
        if i == 4 {
            text.push_str("||작업||담당자||기한||\n");
        }
        text.push_str(match (i, body) {
            (4, "") => "|미기재|미기재|미기재|",
            (1..=3, "") => "미기재",
            _ => body,
        });
    }
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_private_heading_keeps_nested_tasks_out_of_previews_and_quick_posts() {
        let work = "## 후속 작업\n- 공개 자료 | 운영팀 | 내일\n";
        for heading in [
            "## 후속 작업 (확인 필요)\n### 담당 미정",
            "##\t후속 작업 (확인 필요)",
            "## 후속 작업 (확인 필요) ##",
            "### 후속 작업 (확인 필요)",
        ] {
            let local = format!("{heading}\n- 내부 자료 | 미기재 | 차주\n");
            let mut doc = json!({"id":"1", "title":"회의", "state":"done",
                "rows":[{"text":"회의", "start":1, "end":2, "status":"match"}],
                "minutes":format!("{local}{work}")});
            doc["minutesSource"] = transcript_version(&doc).into();
            let wiki = jira(&doc, "minutes");
            assert_eq!(wiki, notes("회의", work));
            let mut msg = json!({"id":"1","sourceVersion":version(&doc),"quick":true,
                "source":"minutes","summary":"[회의록] 회의","description":wiki});
            assert!(check_publish(&doc, &msg).is_err());
            msg["quick"] = false.into();
            assert!(check_publish(&doc, &msg).unwrap().contains("후속 작업"));
            msg["description"] = local.into();
            assert!(check_publish(&doc, &msg).is_err());
        }
    }

    #[test]
    fn unconfirmed_work_never_becomes_a_jira_section_or_a_quick_post() {
        let local = "## 후속 작업 (확인 필요)\n- 자료 전달 〔근거 00:11:10〕 | 미기재 | 차주\n";
        let work = "## 후속 작업\n- 복구 안내 〔근거 00:54:49〕 | 운영팀 | 내일\n";
        assert!(notes("회의", local).is_empty());
        let mut doc = json!({"id":"1","title":"회의","state":"done",
            "rows":[{"text":"자료 전달","start":670,"end":674,"status":"match"},
            {"text":"복구 안내","start":3289,"end":3294,"status":"match"}],
            "minutes":format!("{local}{work}")});
        doc["minutesSource"] = transcript_version(&doc).into();
        let wiki = jira(&doc, "minutes");
        assert_eq!(wiki, notes("회의", work));
        assert!(wiki.contains("|복구 안내 〔근거 00:54:49〕|운영팀|내일|"));
        let mut msg = json!({"id":"1","sourceVersion":version(&doc),"quick":true,
            "source":"minutes","summary":"[회의록] 회의","description":wiki});
        assert!(check_publish(&doc, &msg).is_err());
        msg["quick"] = false.into();
        assert!(check_publish(&doc, &msg).unwrap().contains("후속 작업"));
        msg["description"] = "h2. 후속 작업 (확인 필요)\n* 자료 전달".into();
        assert!(check_publish(&doc, &msg).is_err());
    }
}
