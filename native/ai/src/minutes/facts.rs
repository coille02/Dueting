use super::*;

static DECISION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:승인|철회|보류|확정|의결|합의|반려|결정|부결|가결|거절|취소|기각|유보|채택)(?:하기로\s*)?(?:했습니다|합니다|되었습니다|됐습니다|하였습니다|입니다)$").unwrap()
});
pub(crate) static COMMITMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:기로\s*(?:했습니다|하였습니다|합의했습니다|결정했습니다|했어요)|하겠습니다|할게요|맡겠습니다|(?:보고|공유|안내|전달|발송|제출)\s*(?:해\s*)?드리겠습니다|보내겠습니다|넘기겠습니다)$").unwrap()
});
static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:해\s*주세요|해\s*주시기\s*바랍니다|부탁드립니다|요청드립니다|요청합니다)$")
        .unwrap()
});
static UNCERTAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"지난\s*(?:회의|번|주|달)|이전\s*회의|과거|어제|작년|예시|가정|가령|만약|않|없|못했|취소|",
        r"지\s*말|보류|철회|연기|미정|불확실|(?:^|\s)안\s|아닙|고\s*(?:했|합니다|들었)|라고|[?？]"
    ))
    .unwrap()
});
static TEAM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([가-힣A-Za-z0-9]{1,20}(?:팀|파트|센터|본부))(?:이|가|은|는|에서)(?:\s|$)")
        .unwrap()
});
static DUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:^|\s)((?:(?:(?:다음|이번)\s*(?:주|달)|차주|금주|내주)(?:\s*[월화수목금토일]요일)?|",
        r"오늘|내일|모레|금일|[월화수목금토일]요일|(?:(?:[0-9]{4}년\s*)?(?:0?[1-9]|1[0-2])월\s*)?(?:0?[1-9]|[12][0-9]|3[01])일)",
        r"(?:\s*(?:오전|오후)?\s*(?:[01]?[0-9]|2[0-3])시(?:\s*[0-5]?[0-9]분)?)?)(?:까지|에)?(?:\s|$)"
    ))
    .unwrap()
});

pub(super) fn plain_quote(value: &str) -> &str {
    value
        .split('〔')
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches(['.', '。'])
}

fn eligible(clause: &str) -> bool {
    !grounding::tentative(clause) && !UNCERTAIN.is_match(clause)
}

fn dated(clause: &str) -> Option<&str> {
    static RANGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"부터|이후|이전|(?:요일|일|주|달)(?:과|와|이나|이나마|또는|마다|까지만|보다는)|(?:^|\s)(?:또는|혹은|아니면|전후|중에?)\s").unwrap()
    });
    static EVENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:열리|있을|예정|실시할|진행할|개최|있던|논의한|받은|작성한|시작한|시작되|예정된|발생한|준비한)").unwrap()
    });
    let m = DUE.captures(clause)?;
    let date = m.get(1)?;
    if DUE.is_match(&clause[date.end()..])
        || RANGE.is_match(clause)
        || EVENT.is_match(&clause[m.get(0)?.end()..])
    {
        return None;
    }
    Some(date.as_str())
}

fn named_actor(actor: &str) -> bool {
    const UNSPECIFIED: &[&str] = &[
        "나",
        "내",
        "제",
        "저",
        "우리",
        "저희",
        "제가",
        "누구",
        "누군가",
        "본인",
        "담당자",
        "담당",
        "미정",
        "모두",
        "직접",
        "오늘",
        "내일",
        "각자",
        "기한",
        "일정",
    ];
    !actor.is_empty() && actor.chars().count() <= 32 && !UNSPECIFIED.contains(&actor)
}

fn owner_in(clause: &str) -> Option<&str> {
    TEAM.captures(clause)?.get(1).map(|m| m.as_str())
}

#[derive(Default)]
pub(super) struct Tasks {
    // A model may send both a clipped quote and the full sentence for one promise.
    entries: Vec<Task>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Placement {
    Candidate,
    Local,
    Verified,
}

struct Task {
    origin: Option<(usize, usize)>,
    work: String,
    owner: String,
    due: String,
    placement: Placement,
    substantive: bool,
}

fn same_deadline(a: &str, b: &str) -> bool {
    let normalize = |s: &str| {
        s.strip_suffix("까지")
            .or_else(|| s.strip_suffix('에'))
            .unwrap_or(s)
            .split_whitespace()
            .collect::<String>()
    };
    normalize(a) == normalize(b)
}

fn locally_supported(clause: &str) -> bool {
    owner_in(clause).is_some()
        || dated(clause).is_some()
        || clause.ends_with("겠습니다")
        || clause.ends_with("할게요")
}

fn adjacent(rows: &[Value], left: usize) -> bool {
    let (Some(a), Some(b)) = (rows.get(left), rows.get(left + 1)) else {
        return false;
    };
    let (Some(start), Some(next)) = (a["start"].as_f64(), b["start"].as_f64()) else {
        return false;
    };
    (0.0..360_000.0).contains(&start)
        && next < 360_000.0
        && next > start
        && next - start <= 30.0
        && b["speakerChanged"] != true
        && [a, b].iter().all(|row| {
            row["pending"] == false && row["speakerOverlap"] != true && !meaning_risk(row)
        })
}

fn only_date(text: &str) -> Option<&str> {
    dated(text).filter(|_| DUE.find(text).is_some_and(|m| m.as_str() == text))
}

impl Task {
    fn check_deadline(&mut self, date: &str, clause: &str) -> Option<()> {
        if !self.due.is_empty() && !same_deadline(&self.due, date) {
            self.due.clear();
            return None;
        }
        if !DUE.is_match(clause) {
            self.due = date.to_owned();
        }
        Some(())
    }

    fn complete_from_neighbours(
        &mut self,
        rows: &[Value],
        i: usize,
        clause: &str,
        key: &str,
    ) -> Option<Vec<Citation>> {
        let mut extra = Vec::new();
        let text = rows[i]["text"].as_str()?.trim();
        if text.starts_with(clause) && i > 0 && adjacent(rows, i - 1) {
            let prefix = rows[i - 1]["text"].as_str()?.trim();
            let team = TEAM.captures(prefix);
            let rest = team
                .as_ref()
                .map_or(prefix, |cap| prefix[cap[0].len()..].trim());
            let deadline = only_date(rest);
            if (rest.is_empty() || deadline.is_some())
                && eligible(prefix)
                && legal_clause(prefix, key)
                && grounding::standalone(rows, i - 1, prefix)
            {
                if let Some(actor) = team {
                    if !self.owner.is_empty()
                        || !grounding::identifies_owner(
                            &format!("{prefix} {clause}"),
                            &actor[1],
                            clause,
                        )
                    {
                        return None;
                    }
                    self.owner = actor[1].to_owned();
                }
                if let Some(date) = deadline {
                    self.check_deadline(date, clause)?;
                }
                extra.push(Citation::At(rows[i - 1]["start"].as_f64()? as u64));
            }
        }
        // An immediate correction can invalidate a field without providing a
        // replacement we can safely extract. Keep that work for manual review.
        static FIELD: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
                r"^(?:(?:정정|수정)합니다[.。,，!\s]*)?(?:이 작업의\s+)?",
                r"(기한|마감일?|담당자?|담당팀)(?:은|는|이|가|을|를|[:：])\s*"
            ))
            .unwrap()
        });
        let rest = text
            .split_once(clause)?
            .1
            .trim_start_matches(['.', '。', ',', '，'])
            .trim();
        let next_row = rest.is_empty() && adjacent(rows, i);
        let tail = if next_row {
            rows[i + 1]["text"].as_str()?.trim()
        } else {
            rest
        }
        .trim_end_matches(['.', '。']);
        if let Some(label) = FIELD.captures(tail) {
            let value = tail[label[0].len()..].strip_suffix("입니다");
            if label[1].starts_with("담당") {
                if !self.owner.is_empty() && value == Some(self.owner.as_str()) {
                    return Some(extra);
                }
                self.owner.clear();
                return None;
            }
            let date = value.and_then(only_date);
            if !next_row && date.is_some_and(|d| same_deadline(d, &self.due)) {
                return Some(extra);
            }
            if let Some(date) = date.filter(|_| {
                next_row && grounding::standalone(rows, i + 1, tail) && legal_clause(tail, key)
            }) {
                self.check_deadline(date, clause)?;
                extra.push(Citation::At(rows[i + 1]["start"].as_f64()? as u64));
            } else {
                self.due.clear();
                return None;
            }
        }
        Some(extra)
    }

    fn render(&self) -> String {
        format!(
            "{} | {} | {}",
            self.work,
            or_unknown(&self.owner),
            or_unknown(&self.due)
        )
    }
}

impl Tasks {
    fn covers(&self, id: (usize, usize)) -> bool {
        self.entries
            .iter()
            .any(|t| t.origin == Some(id) && t.substantive)
    }

    fn add(&mut self, task: Task) {
        let Some(other) = self.entries.iter_mut().find(|t| {
            task.origin.is_some()
                && t.origin == task.origin
                && (plain_quote(&task.work).contains(plain_quote(&t.work))
                    || plain_quote(&t.work).contains(plain_quote(&task.work)))
                && (t.owner == task.owner || t.owner.is_empty() || task.owner.is_empty())
                && (t.due.is_empty() || task.due.is_empty() || same_deadline(&t.due, &task.due))
        }) else {
            self.entries.push(task);
            return;
        };
        if task.placement > other.placement
            || (other.placement == task.placement && task.work.len() > other.work.len())
        {
            other.work = task.work;
        }
        if other.owner.is_empty() {
            other.owner = task.owner;
        }
        if other.due.is_empty() {
            other.due = task.due;
        }
        other.placement = other.placement.max(task.placement);
        other.substantive |= task.substantive;
    }

    pub(super) fn record(
        &mut self,
        rows: &[Value],
        item: &str,
        owner: &str,
        due: &str,
        key: &str,
    ) -> bool {
        let quote = plain_quote(item);
        let mut citation = grounding::cite(rows, item, owner, due);
        if matches!(citation, Citation::Unverified) && !(owner.is_empty() && due.is_empty()) {
            // A bad actor must not discard an independently verified deadline (or vice versa).
            for (who, when) in [(owner, ""), ("", due), ("", "")] {
                let retry = grounding::cite(rows, item, who, when);
                if !matches!(retry, Citation::Unverified) {
                    citation = retry;
                    break;
                }
            }
        }
        if matches!(citation, Citation::Superseded) {
            return false;
        }
        let mut matches = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row["text"]
                    .as_str()
                    .is_some_and(|text| text.contains(quote))
            })
            .flat_map(|(i, row)| {
                grounding::clauses(row["text"].as_str().unwrap_or_default())
                    .enumerate()
                    .filter(move |(_, clause)| clause.contains(quote))
                    .map(move |(n, clause)| ((i, n), row, clause))
            })
            .filter(|(_, row, _)| match citation {
                Citation::At(t) => row["start"].as_f64().is_some_and(|s| s as u64 == t),
                _ => true,
            });
        let found = matches.next().filter(|_| matches.next().is_none());
        let mut task = Task {
            origin: found.map(|f| f.0),
            work: Citation::Unverified.annotate(item),
            owner: String::new(),
            due: String::new(),
            placement: Placement::Candidate,
            substantive: quote.split_whitespace().count() > 1
                || COMMITMENT.is_match(quote)
                || REQUEST.is_match(quote),
        };
        if let Some(((index, _), row, clause)) = found {
            if row["pending"] == false && matches!(citation, Citation::Unverified) {
                let actor = owner_in(clause).unwrap_or("");
                let when = dated(clause).unwrap_or("");
                if !actor.is_empty() || !when.is_empty() {
                    citation = grounding::cite(rows, item, actor, when);
                    if matches!(citation, Citation::Superseded) {
                        return false;
                    }
                }
            }
            if matches!(citation, Citation::At(_)) && row["pending"] == false {
                let actor = if owner.is_empty() {
                    owner_in(clause).unwrap_or("")
                } else {
                    owner
                };
                if named_actor(actor)
                    && !sensitive(actor, key)
                    && grounding::identifies_owner(clause, actor, quote)
                {
                    task.owner = actor.to_owned();
                }
                if let Some(when) = dated(clause) {
                    if due.is_empty() || same_deadline(due, when) {
                        task.due = if due.ends_with("까지") && clause.contains(due) {
                            due
                        } else {
                            when
                        }
                        .to_owned();
                    }
                } else if !due.is_empty()
                    && Quantities::new(clause).contains_deadline(due)
                    && !DUE.is_match(clause)
                    && due.chars().any(|c| c.is_ascii_digit())
                    && due.contains(['월', '일', '시', '분', '-', '/'])
                {
                    task.due = due.to_owned();
                }
                let clear = task.substantive
                    && eligible(clause)
                    && grounding::standalone(rows, index, clause)
                    && grounding::substantive_promise(clause)
                    && COMMITMENT.is_match(clause)
                    && legal_clause(clause, key)
                    && matches!(
                        grounding::cite(rows, clause, &task.owner, &task.due),
                        Citation::At(_)
                    );
                let extra = clear
                    .then(|| task.complete_from_neighbours(rows, index, clause, key))
                    .flatten();
                let verified = (owner.is_empty() || owner == task.owner)
                    && (due.is_empty() || same_deadline(due, &task.due));
                if verified {
                    task.work = citation.annotate(item);
                    if let Some(extra) =
                        extra.filter(|e| !e.is_empty() || locally_supported(clause))
                    {
                        task.placement = if extra.is_empty()
                            && !task.owner.is_empty()
                            && !task.due.is_empty()
                            && dated(clause).is_some()
                        {
                            Placement::Verified
                        } else {
                            Placement::Local
                        };
                        task.work = citation.annotate(clause);
                        for stamp in extra {
                            task.work = stamp.annotate(&task.work);
                        }
                    }
                }
            }
        }
        self.add(task);
        true
    }
}

fn legal_clause(clause: &str, key: &str) -> bool {
    clause.chars().count() <= 300 && plain(&json!(clause), key, "원문", false).is_ok()
}

pub(super) fn meaning_risk(row: &Value) -> bool {
    let text = row["text"].as_str().unwrap_or("");
    row["manual"] != true
        && (row["meaningCheck"] == true
            || crate::review::suspect_operations(text)
            || crate::review::suspect_measurement(text))
}

impl Notes {
    pub(super) fn take_verified_tasks(&mut self) -> Vec<String> {
        let mut verified = Vec::new();
        for task in std::mem::take(&mut self.draft_tasks.entries) {
            let line = task.render();
            if task.placement != Placement::Candidate {
                self.fields[3].retain(|v| plain_quote(v) != plain_quote(&task.work));
                if task.placement == Placement::Verified {
                    verified.push(line);
                } else {
                    self.local_tasks.push(line);
                }
            } else {
                self.insert(5, &line);
            }
        }
        verified
    }

    // A revision may keep an existing, revalidated commitment. Never add a
    // task from the transcript that was absent from the user's edited draft.
    pub(super) fn keep_revised_tasks(&mut self, rows: &[Value], key: &str, source: &str) {
        let mut in_tasks = false;
        let mut previous = HashSet::new();
        for line in source.lines().map(str::trim) {
            if line.starts_with("## ") {
                in_tasks = line == "## 후속 작업";
            } else if in_tasks {
                if let Some(text) = line.strip_prefix("- ") {
                    previous.insert(text);
                }
            }
        }
        if previous.is_empty() {
            return;
        }
        self.fields[5].retain(|line| {
            let Some((work, details)) = line.split_once(" | ") else {
                return true;
            };
            let Some((owner, due)) = details.split_once(" | ") else {
                return true;
            };
            if owner == UNKNOWN || due == UNKNOWN {
                return true;
            }
            let mut checked = Tasks::default();
            if checked.record(rows, plain_quote(work), owner, due, key) {
                if let Some(t) = checked.entries.pop().filter(|t| {
                    t.placement == Placement::Verified
                        && previous.contains(revision_text(&t.render()).as_ref())
                }) {
                    self.draft_tasks.add(t);
                    return false;
                }
            }
            true
        });
    }

    pub(super) fn cross_check(&mut self, rows: &[Value], key: &str, source: &str) {
        // The scan is local even for drafts split into many model calls.
        static PRIOR_ATTENDANCE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^(?:지난(?:번)?|이전|직전)\s*회의(?:에|에는|에서|에서는)?\s+([가-힣A-Za-z0-9]{2,24})(?:이|가|은|는|께서)\s+참석(?:했습니다|하셨습니다|하였습니다)$").unwrap()
        });
        let mut warnings = HashSet::new();
        let whole: HashSet<_> = grounding::clauses(source).collect();
        for (i, row) in rows.iter().enumerate() {
            if meaning_risk(row) {
                continue;
            }
            for (n, clause) in
                grounding::clauses(row["text"].as_str().unwrap_or_default()).enumerate()
            {
                if self.review.len() + usize::from(self.empty_parts > 0) >= MAX_REVIEW {
                    return;
                }
                if !whole.contains(clause) || self.draft_tasks.covers((i, n)) {
                    continue;
                }
                if let Some(captures) = PRIOR_ATTENDANCE.captures(clause) {
                    let actor = &captures[1];
                    let conflicting = rows.iter().skip(i).filter_map(|r| r["text"].as_str())
                        .flat_map(grounding::clauses).any(|line| line != clause &&
                            ((line.contains(actor) && (line.contains("참석") || line.contains("불참")))
                             || line.starts_with("정정합니다")));
                    if !conflicting && row["pending"] == false && legal_clause(clause, key)
                        && !self.fields[3].iter().any(|s| plain_quote(s).contains(clause))
                        && source.matches(clause).count() == 1
                    {
                        if let Some(time) = row["start"].as_f64().filter(|t| (0.0..360_000.0).contains(t)) {
                            self.insert(3, &Citation::At(time as u64).annotate(clause));
                        }
                    }
                    continue;
                }
                if grounding::historical_note(clause) {
                    continue;
                }
                let decision = DECISION.is_match(clause) && !grounding::tentative(clause);
                let promise = (COMMITMENT.is_match(clause) || REQUEST.is_match(clause))
                    && eligible(clause)
                    && grounding::substantive_promise(clause);
                let proposal = (clause.contains("재검토") || clause.contains("제안"))
                    && Quantities::has_values(clause);
                if !(decision || promise || proposal) || !legal_clause(clause, key) {
                    continue;
                }
                let covered = self.fields[4].iter().any(|v| {
                    clause.contains(plain_quote(v))
                        && row["start"].as_f64().is_some_and(|t| {
                            v.ends_with(Citation::At(t as u64).annotate("").trim())
                        })
                }) || self.review.iter().any(|v| {
                    v["text"].as_str().is_some_and(|t| plain_quote(t) == clause)
                        && v["rows"]
                            .as_array()
                            .is_some_and(|ids| ids.iter().any(|k| k == i))
                });
                if covered {
                    continue;
                }
                if decision && matches!(grounding::excerpt(rows, clause), Citation::Superseded) {
                    continue;
                }
                if row["pending"] == false && eligible(clause) {
                    if decision
                        && ["최종", "확정", "의결", "합의"]
                            .iter()
                            .any(|s| clause.contains(s))
                    {
                        let original = self.fields[3]
                            .iter()
                            .find(|v| plain_quote(v) == clause)
                            .map(|v| v.split('〔').next().unwrap().trim())
                            .unwrap_or(clause);
                        if let Decision::Confirmed(fact) = grounding::decision(rows, original) {
                            self.fields[3].retain(|v| plain_quote(v) != clause);
                            self.insert(4, &fact);
                            continue;
                        }
                    }
                    if promise
                        && COMMITMENT.is_match(clause)
                        && locally_supported(clause)
                        && self.draft_tasks.record(rows, clause, "", "", key)
                    {
                        continue;
                    }
                }
                if self.fields[OPEN]
                    .iter()
                    .chain(&self.fields[3])
                    .any(|v| plain_quote(v) == clause)
                {
                    continue;
                }
                let reason = if decision {
                    "결정 사항에 빠진 내용이 있는지 원음을 확인하세요."
                } else if proposal {
                    "수치가 포함된 제안이 빠졌는지 원음을 확인하세요."
                } else {
                    "후속 작업에 빠진 요청이나 약속이 있는지 원음을 확인하세요."
                };
                if warnings.insert((i, reason, clause)) {
                    self.review
                        .push(json!({"section":"누락 확인","reason":reason,"rows":[i],
                                "text":review_excerpt(clause, &Quantities::new(clause))}));
                }
            }
        }
    }
}
