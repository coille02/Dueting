//! Local evidence for AI minutes. Neither the model nor its output provides a timestamp.
use crate::{
    quantities::{compare_measurements, mentions_subject, subject_word, Measurements, Quantities},
    Safe,
};
use regex::Regex;
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};

pub(super) const CHECK: &str = "〔원문 대조 필요〕";

pub(super) static ACTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:[미불]\s*)?(?:재시작|재기동|재시동|재배포|재실행|재설치|제작|재작|롤백|복구|복원|중지|종료|삭제|재개|",
        r"재승인|승인|결재|결제|체결|합의|결정|의결|채택|배포|입금|출금|지급|송금|환불|이체|완료|반영|",
        r"매수|매도|차단|해제|허용|실행|확정|집행|등록|증설|변경)|인상|인하|동결|거부|거절|반려|부결|가결|",
        r"취소|중단|금지|보류|유보|연기|철회|번복|폐기|반대|정정|불가|불허|실패|성공|필수|선택",
    ))
    .unwrap()
});
static MODIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"않|없|아니|아닌|아님|아닙|못|말아|말자|지\s*(?:마|맙|말)|\b안(?:\s|했|됩|돼|하)|",
        r"예정|제안|미정|검토|요청|대기|계획|전입니다|전이|전$|기\s*전|",
        r"가능성|필요|여부|해야|[할될을]\s*(?:것|겁니다|거예요)|할까요|할지|합니까|[?？]",
    ))
    .unwrap()
});

static CONDITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:^|[.。!！,，\n])\s*(?:단|다만)(?:\s|[,，])|",
        r"(?:(?:하|되|으|다|라|나|오|보|가|주|지|리|이|려)면|경우|때(?:에만|만|에는)?|[아어여해돼]야|야만|",
        r"조건부(?:로)?|조건으로|전제로|한해(?:서)?|예를\s*들(?:어|면)|가령|예시로|만약|(?:통과|완료|성공|실패|충족|확인)\s*시)",
        r"(?:요|에만|에는|에)?(?:\s|[,，.。]|$)"
    ))
    .unwrap()
});
static WITHDRAWAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:(?:방금|앞서|앞선|이전|이|그|해당|아까)\s*)*(?:(?:승인|결정|약속|작업|요청|합의|결정한\s*내용)(?:\s*건)?)?(?:은|는|을|를|이|가)?\s*",
        r"(?:철회|취소|번복)(?:하고\s*보류)?(?:하기로\s*(?:(?:결정|합의)\s*)?)?",
        r"(?:(?:하였|되었|했|됐)(?:습니다|다|음|어요)|합니다|됩니다|입니다|하겠습니다|한다|함|할게요)?$"
    ))
    .unwrap()
});

fn ends_in_condition(text: &str) -> bool {
    let text = text.trim_end();
    CONDITION
        .find_iter(text)
        .last()
        .is_some_and(|m| m.end() == text.len())
}

pub(super) fn clauses(text: &str) -> impl Iterator<Item = &str> {
    // Keep thousands separators and decimal points inside the same quote.
    let mut start = 0;
    text.match_indices([',', '，', '.', ';', '\n', '|', '。', '!', '！', '?', '？'])
        .chain(std::iter::once((text.len(), "")))
        .filter_map(move |(end, separator)| {
            if matches!(separator, "," | ".")
                && text[..end].ends_with(|c: char| c.is_ascii_digit())
                && text[end + 1..].starts_with(|c: char| c.is_ascii_digit())
            {
                return None;
            }
            let comma = matches!(separator, "," | "，");
            if (comma || separator == "\n") && ends_in_condition(&text[start..end]) {
                return None;
            }
            let next = text[end + separator.len()..].trim_start();
            // Keep a trailing qualification with the statement it limits, even across rows.
            if ["단", "다만"].iter().any(|word| {
                next.strip_prefix(word).is_some_and(|rest| {
                    rest.starts_with([',', '，']) || rest.starts_with(char::is_whitespace)
                })
            }) || (comma
                && matches!(
                    text[start..end].split_whitespace().next_back(),
                    Some("단" | "다만")
                ))
            {
                return None;
            }
            if comma
                && ends_in_condition(
                    next.split([',', '，', '.', '。', '\n', '!', '?'])
                        .next()
                        .unwrap_or_default(),
                )
            {
                return None;
            }
            let stop = if matches!(separator, "?" | "？") {
                end + separator.len()
            } else {
                end
            };
            let clause = text[start..stop].trim();
            start = end + separator.len();
            Some(clause)
        })
}

fn status(clause: &str) -> &str {
    clause
        .rsplit_once("검토 후")
        .map_or(clause, |(_, tail)| tail)
}

fn actions(clause: &str) -> Vec<String> {
    let mut words: Vec<_> = ACTION
        .find_iter(clause)
        .map(|m| m.as_str().split_whitespace().collect::<String>())
        .collect();
    if !words.is_empty() {
        words.extend(
            MODIFIER
                .find_iter(status(clause))
                .map(|m| m.as_str().split_whitespace().collect::<String>()),
        );
    }
    words
}

#[derive(Clone, Copy)]
pub(super) enum MeetingDetail {
    Time,
    Attendee,
}

#[derive(Default)]
pub(super) struct Attendance<'a> {
    pub present: Vec<&'a str>,
    pub absent: Vec<&'a str>,
}

static UNCONFIRMED_ROSTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"미확정|미확인|미정|예정|여부|인가요|입니까|일까요|맞나요|[?？]").unwrap()
});

fn attendance_name(name: &str) -> bool {
    !matches!(
        name,
        "없음" | "미기재" | "없습니다" | "모두" | "전원" | "아무도"
    )
}

pub(super) fn attendance(source: &str) -> Attendance<'_> {
    static SEPARATOR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*[,，·]\s*|[과와]\s+|\s+및\s+").unwrap());
    static ROSTER: LazyLock<Regex> = LazyLock::new(|| {
        let names = format!(
            r"[가-힣A-Za-z]+(?:(?:{})[가-힣A-Za-z]+)*",
            SEPARATOR.as_str()
        );
        let listed = format!(
            r"(?:참석자|참여자)(?:는|은)?\s*(?:[:：]?\s*(?<listed>{names})(?:이고|이며|입니다|입니다만)|[:：]\s*(?<present>{names}))"
        );
        let joined = format!(
            r"(?<joined>{names})(?:은|는|이|가)\s*참석(?:했고|했으며|하셨고|했습니다|하셨습니다)"
        );
        let absent = format!(
            r"(?<absent>{names})(?:은|는|이|가|께서)\s*(?:불참(?:했습니다|하셨습니다|하였습니다|입니다)|참석하지\s*(?:못했습니다|않았습니다))"
        );
        let away = format!(
            r"불참자(?:는|은)?\s*(?:[:：]?\s*(?<missing>{names})입니다|[:：]\s*(?<away>{names}))"
        );
        Regex::new(&format!(
            r"^(?:(?:오늘|이번|금일)\s*)?(?:회의\s*)?(?:(?:{listed}|{joined})\s*[,，]?\s*)?(?:{absent}|{away})?$"
        )).unwrap()
    });
    let mut roster = Attendance::default();
    for sentence in source.split(['\n', '.', '。', '!', '！', ';']) {
        if (!sentence.contains("참석")
            && !sentence.contains("불참")
            && !sentence.contains("참여자"))
            || UNCONFIRMED_ROSTER.is_match(sentence)
        {
            continue;
        }
        let Some(m) = ROSTER.captures(sentence.trim()) else {
            continue;
        };
        let names = |labels: [&str; 3]| {
            labels
                .into_iter()
                .find_map(|label| m.name(label))
                .into_iter()
                .flat_map(|list| SEPARATOR.split(list.as_str()))
                .filter(|name| attendance_name(name))
        };
        roster
            .present
            .extend(names(["listed", "joined", "present"]));
        roster.absent.extend(names(["absent", "missing", "away"]));
    }
    roster
}

pub(super) struct Evidence<'a> {
    pub numbers: Quantities<'a>,
    meanings: HashMap<Vec<String>, Vec<&'a str>>,
    attendance: Attendance<'a>,
}

impl<'a> Evidence<'a> {
    pub fn new(source: &'a str) -> Self {
        let mut meanings = HashMap::<Vec<String>, Vec<&str>>::new();
        for clause in clauses(source) {
            if WITHDRAWAL.is_match(clause) {
                meanings.retain(|cues, _| {
                    !cues.iter().any(|c| matches!(c.as_str(), "승인" | "재승인"))
                });
            }
            if let Some(subject) = hold_subject(clause) {
                for (cues, sources) in &mut meanings {
                    if cues
                        .iter()
                        .any(|cue| matches!(cue.as_str(), "승인" | "재승인"))
                    {
                        sources.retain(|s| !same_subject(s, subject));
                    }
                }
            }
            let cues = actions(clause);
            if cues.is_empty() {
                continue;
            }
            // Adjacent transactions without punctuation can be summarized separately.
            // Their own amounts and periods still have to match in Quantities.
            if cues.len() > 1
                && cues.iter().all(|c| {
                    matches!(
                        c.as_str(),
                        "입금" | "출금" | "지급" | "송금" | "환불" | "이체" | "매수" | "매도"
                    )
                })
            {
                for cue in &cues {
                    meanings.entry(vec![cue.clone()]).or_default().push(clause);
                }
            }
            meanings.entry(cues).or_default().push(clause);
        }
        Self {
            numbers: Quantities::new(source),
            meanings,
            attendance: attendance(source),
        }
    }

    pub fn has_actions(&self) -> bool {
        !self.meanings.is_empty()
    }

    pub fn meeting_detail(&self, text: &str, detail: MeetingDetail) -> bool {
        if let MeetingDetail::Attendee = detail {
            if !attendance_name(text)
                || UNCONFIRMED_ROSTER.is_match(text)
                || self.attendance.absent.contains(&text)
            {
                return false;
            }
            if self.attendance.present.contains(&text) {
                return true;
            }
        }
        static OTHER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?:다음|차기|지난|이전|향후|내일|추후|예정|불참|미참석|결석|취소|미정|아닙|아니|아님|아닌|제외|않|못|[?？])").unwrap()
        });
        static TIME: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?:일시|회의\s*(?:시간|날짜|일자)?)(?:는|은|이|가)?\s*[:：]?\s*$").unwrap()
        });
        static ROSTER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?:참석자|참여자)(?:는|은|이|가)?\s*[:：]?\s*(?:[\p{L}\d]+\s*[,，·]\s*)*$")
                .unwrap()
        });
        static PRESENT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^(?:\s*(?:님|씨))?(?:은|는|이|가|께서)?\s*(?:오늘\s*)?참석(?:했습니다|하셨습니다|합니다|하였습니다|$)").unwrap()
        });
        static NAME_END: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^(?:$|[\s,，·]|입니다|이에요|예요|님|씨)").unwrap());
        let breaks = ['\n', '.', '。', '!', '！', ';'];
        self.numbers.literal_contexts(text).any(|(head, tail)| {
            let before = head.rsplit(breaks).next().unwrap_or_default();
            let after = tail.split(breaks).next().unwrap_or_default();
            if OTHER.is_match(before) || OTHER.is_match(after) || OTHER.is_match(text) {
                return false;
            }
            match detail {
                MeetingDetail::Time => {
                    TIME.is_match(before)
                        || after.trim_start().starts_with("참석자")
                        || after.trim_start().starts_with("시작")
                }
                MeetingDetail::Attendee => {
                    !UNCONFIRMED_ROSTER.is_match(before)
                        && !UNCONFIRMED_ROSTER.is_match(after)
                        && ((ROSTER.is_match(before) && NAME_END.is_match(after))
                            || (!before.ends_with(char::is_alphanumeric)
                                && PRESENT.is_match(after)))
                }
            }
        })
    }

    pub fn supports_topic(&self, text: &str) -> bool {
        static TOPIC: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^(.+)\s+(실행|반영)(?:\s*(?:가능성|여부|가능 여부|방안))?(?:\s*(?:논의|검토))?[.。]?$").unwrap()
        });
        let Some(parts) = TOPIC.captures(text) else {
            return false;
        };
        let subject = parts[1].trim_end_matches(['을', '를', '의', '이', '가', '은', '는']);
        if subject.chars().count() < 2
            || ACTION.is_match(subject)
            || MODIFIER.is_match(subject)
            || Quantities::has_values(text)
        {
            return false;
        }
        self.meanings
            .values()
            .flatten()
            .any(|clause| clause.contains(subject) && clause.contains(&parts[2]))
    }

    pub fn supports_actions(&self, text: &str) -> bool {
        let single = clauses(text).filter(|c| ACTION.is_match(c)).take(2).count() == 1;
        clauses(text).all(|clause| {
            let Some(action) = ACTION.find_iter(clause).last() else {
                return true;
            };
            let Some(matches) = self.meanings.get(&actions(clause)) else {
                return false;
            };
            let label = text
                .split_once(clause)
                .and_then(|(head, _)| head.trim_end().strip_suffix([',', '，']))
                .and_then(|head| clauses(head).last())
                .filter(|head| !ACTION.is_match(head))
                .unwrap_or_default();
            static TARGET: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"^\s*(?:(?:대상|사항|안건)(?:은|는|이|가)?\s*[:：]?|[:：])\s*").unwrap()
            });
            let suffix = &clause[action.end()..];
            let target = TARGET.find(suffix).map_or("", |m| &suffix[m.end()..]);
            let subjects: Vec<_> = label
                .split_whitespace()
                .chain(clause[..action.start()].split_whitespace())
                .chain(target.split_whitespace())
                .map(subject_word)
                .filter(|word| !word.is_empty() && !Quantities::has_values(word))
                .collect();
            // A matching transaction, name and amount must occur together.
            // A comma cannot disconnect "입금, 1만원" from its one transaction.
            let local_amount = Quantities::has_values(clause);
            let claim = if single && !local_amount {
                text
            } else {
                clause
            };
            let measured = local_amount || (claim != clause && Quantities::has_values(claim));
            matches.iter().any(|source| {
                (!CONDITION.is_match(source) || *source == clause)
                    && subjects
                        .iter()
                        .all(|subject| mentions_subject(source, subject))
                    && (!measured || Quantities::new(source).supports(claim))
            })
        })
    }
}

fn candidate_text(text: &str) -> String {
    static SPACE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([0-9])\s+(대|개|건|명|회|원|만원|억원|[kKmMgGtT]?[bB]|%)").unwrap()
    });
    static NEXT_WEEK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b다음\s*주(?:(까지|부터)|에|는|로)?\b").unwrap());
    static LATIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9][A-Za-z]+|[A-Z]+").unwrap());
    let text = text.replace('−', "-");
    let text = SPACE.replace_all(&text, "$1$2");
    let text = NEXT_WEEK.replace_all(&text, "차주$1");
    // Technical names ignore case, but 1 Gb and 1 GB are different quantities.
    LATIN
        .replace_all(&text, |m: &regex::Captures<'_>| {
            if m[0].as_bytes()[0].is_ascii_digit() {
                m[0].to_owned()
            } else {
                m[0].to_ascii_lowercase()
            }
        })
        .into_owned()
}

fn evidence_words(text: &str) -> Vec<&str> {
    static STEM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(.{2,}?)(?:에서는|에게는|으로는|에서|에게|으로|했습니다|하였습니다|",
            r"하겠습니다|드리겠습니다|드릴게요|할게요|하자고|하는|해보고|했고|합니다|하기로|",
            r"해야|하지|됩니다|됐습니다|되었습니다|입니다|은|는|이|가|을|를|에|의|와|과)$"
        ))
        .unwrap()
    });
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[+-]?[0-9]+(?:[.,][0-9]+)*[\p{L}\p{N}%]*|[\p{L}\p{N}]+").unwrap()
    });
    WORD.find_iter(text)
        .map(|token| {
            let word = token.as_str();
            if matches!(word, "따로" | "별도로") {
                return "별도";
            }
            STEM.captures(word)
                .map_or(word, |m| m.get(1).unwrap().as_str())
        })
        .collect()
}

pub(super) fn candidates(rows: &[Value], item: &str) -> Vec<usize> {
    const COMMON: &[&str] = &[
        "관련", "대한", "위한", "논의", "검토", "내용", "사항", "필요", "여부", "확인", "진행",
        "회의", "요청", "협의", "예정", "계획", "작업", "결과", "대상", "다음",
    ];
    let query = item.to_ascii_lowercase();
    let normalized = candidate_text(item);
    let phrase = evidence_words(&normalized);
    let terms: std::collections::HashSet<_> = phrase
        .iter()
        .copied()
        .filter(|term| (term.is_ascii() || term.chars().nth(1).is_some()) && !COMMON.contains(term))
        .collect();
    if !terms
        .iter()
        .any(|t| t.chars().nth(1).is_some() && t.chars().any(char::is_alphabetic))
    {
        return Vec::new();
    }
    let mut matches = Vec::new();
    let mut strongest = 0;
    for (i, row) in rows.iter().enumerate() {
        let Some(text) = row["text"].as_str() else {
            continue;
        };
        let normalized = candidate_text(text);
        if !terms
            .iter()
            .all(|term| *term == "별도" || normalized.contains(term))
        {
            continue;
        }
        let words = evidence_words(&normalized);
        let rank = if words.windows(phrase.len()).any(|span| span == phrase) {
            if text.to_ascii_lowercase().contains(&query) {
                3
            } else {
                2
            }
        } else if terms.len() >= 2 && terms.iter().all(|term| words.contains(term)) {
            1
        } else {
            continue;
        };
        if rank > strongest {
            strongest = rank;
            matches.clear();
        }
        if rank == strongest && matches.len() < 3 {
            matches.push(i);
        }
        if strongest == 3 && matches.len() == 3 {
            break;
        }
    }
    matches
}

#[cfg(test)]
mod candidate_tests {
    use super::candidates;
    use serde_json::{json, Value};

    fn find(lines: &[&str], item: &str) -> Vec<usize> {
        let rows: Vec<Value> = lines.iter().map(|line| json!({"text": line})).collect();
        candidates(&rows, item)
    }

    #[test]
    fn a_weak_word_substring_or_repeated_term_is_not_a_source() {
        let lines = [
            "결제 시스템도 검토했습니다.",
            "비용 검토 필요",
            "블로그 보관",
            "공지 사항 확인",
            "로그 보관 비용",
        ];
        for item in [
            "검토",
            "검토 필요",
            "결제 검증",
            "비용 비용 협의",
            "로그 보관 기간",
            "백업 비용 검토",
            "로그 보관 기간 협의",
        ] {
            assert_eq!(find(&lines, item), Vec::<usize>::new(), "{item}");
        }
        assert_eq!(find(&lines, "로그 보관"), vec![4]);
    }

    #[test]
    fn keep_identifiers_and_prefer_the_literal_utterance() {
        let lines = [
            "A 지점의 서버를 2 대 증설합니다.",
            "B 지점의 서버를 3 대 증설합니다.",
        ];
        assert!(find(&lines, "A 지점 서버 증설 3 대").is_empty());
        assert_eq!(find(&lines, "B 지점 서버 증설 3 대"), vec![1]);
        let replies = ["계약은 철회하지 않습니다.", "계약은 철회했습니다."];
        assert_eq!(find(&replies, "계약은 철회했습니다."), vec![1]);
    }

    #[test]
    fn inflected_summaries_preserve_the_subject_count_and_unit() {
        let lines = [
            "전달팀에서 다음 주에 인증서 발급을 테스트하겠습니다.",
            "북부 서버 56대 증설을 재검토하자고 제안했습니다.",
            "북부 서버 55대를 증설하는 방안을 재검토하자고 제안했습니다.",
            "남부 서버 55대를 증설하는 방안을 재검토하자고 제안했습니다.",
            "진행 상황은 따로 보고드리겠습니다.",
            "북부 서버 0.55대 증설을 재검토하자고 제안했습니다.",
        ];
        assert_eq!(find(&lines, "차주 인증서 발급 테스트"), vec![0]);
        assert_eq!(find(&lines, "북부 서버 55 대 증설 재검토 제안"), vec![2]);
        assert_eq!(find(&lines, "진행 상황 별도 보고"), vec![4]);
        for wrong in [
            "북부 서버 150대 증설",
            "북부 서버 55건 증설",
            "북부 서버 55대 철회",
        ] {
            assert!(find(&lines, wrong).is_empty(), "{wrong}");
        }
    }

    #[test]
    fn evidence_preserves_bit_byte_sign_and_deadline_direction() {
        let lines = [
            "파일 전송 한도 1 Gb",
            "서버 사용률 변화 −5%",
            "차주부터 인증서를 발급하겠습니다.",
        ];
        for (summary, index) in [
            ("파일 전송 한도 1Gb", 0),
            ("서버 사용률 변화 -5 %", 1),
            ("다음 주부터 인증서 발급", 2),
        ] {
            assert_eq!(find(&lines, summary), vec![index], "{summary}");
        }
        for wrong in [
            "파일 전송 한도 1GB",
            "서버 사용률 변화 5 %",
            "서버 사용률 변화 +5%",
            "다음주까지 인증서 발급",
        ] {
            assert!(find(&lines, wrong).is_empty(), "{wrong}");
        }
        assert_eq!(
            find(&["파일 전송 한도 1 GB"], "파일 전송 한도 1GB"),
            vec![0]
        );
        assert_eq!(
            find(&["다음 주까지 인증서 발급"], "차주까지 인증서 발급"),
            vec![0]
        );
        assert!(find(&["다음 주까지 인증서 발급"], "차주부터 인증서 발급").is_empty());
    }

    #[test]
    fn strongest_matching_phrase_displaces_weaker_candidates() {
        let lines = [
            "클러스터 작업",
            "증설이 필요합니다.",
            "증설 대상은 클러스터입니다.",
            "클러스터의 증설을 검토했습니다.",
        ];
        assert_eq!(find(&lines, "클러스터 증설"), vec![3]);
        assert_eq!(find(&lines[..3], "클러스터 증설 검토"), vec![2]);
        assert_eq!(find(&["QA팀에서 진행"], "qa팀"), vec![0]);
        assert_eq!(find(&["민준이 참석했습니다."], "민준"), vec![0]);
        assert!(find(&["김민준이 참석했습니다."], "민준").is_empty());
        assert_eq!(find(&["일정 확인"; 4], "일정 확인"), vec![0, 1, 2]);
    }
}

pub(super) enum Citation {
    At(u64),
    Unverified,
    Superseded,
}

impl Citation {
    pub fn annotate(&self, text: &str) -> String {
        match self {
            Self::At(t) => format!(
                "{text} 〔근거 {:02}:{:02}:{:02}〕",
                t / 3600,
                t / 60 % 60,
                t % 60
            ),
            _ => format!("{text} {CHECK}"),
        }
    }
}

static TENTATIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"[?？]|제안|미정|예정|철회|번복|유동적|불확실|가능성|잠정|추정|권고|희망|검토 중|",
        r"어떨|어떻|건데|같습|같아|같다|듯|고\s*싶|면\s*좋|[할될을]\s*수\s*있|",
        r"(?:까|가요|나요|다면|라면|하자|보자|합시다|하죠|하세요|어때요|지요|거예요)[.。]?$|",
        r"(?:미|불)\s*(?:승인|확정|결정)"
    ))
    .unwrap()
});

pub(super) fn hold_subject(text: &str) -> Option<&str> {
    static REVERSED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:(?:방금|앞선|앞서|이전|아까|최종적으로|최종|결국)\s+)*([가-힣A-Za-z0-9][가-힣A-Za-z0-9 ]*?)\s+",
            r"승인(?:은|을|을\s*일단|\s*건은)?\s*(?:철회|취소)(?:하고|하여|했으며|해서)\s*",
            r"(?:(?:최종적으로|일단)\s*)?보류(?:합니다|했습니다|하였습니다|하기로\s*(?:결정|합의)했습니다)$",
        )).unwrap()
    });
    let m = REVERSED.captures(text.trim_end_matches(['.', '。']))?;
    let subject = m.get(1)?.as_str();
    (!CONDITION.is_match(text)
        && !MODIFIER.is_match(text)
        && !TENTATIVE.is_match(subject)
        && !matches!(
            subject,
            "방금"
                | "앞선"
                | "앞서"
                | "이전"
                | "아까"
                | "그"
                | "해당"
                | "최종적으로"
                | "최종"
                | "결국"
        )
        && !["지난", "다음", "예를", "가령", "만약"]
            .iter()
            .any(|word| subject.starts_with(word)))
    .then_some(subject)
}

fn same_subject(text: &str, subject: &str) -> bool {
    subject
        .split_whitespace()
        .all(|term| mentions_subject(text, term) || mentions_subject(text, &format!("{term}비")))
}

pub(super) fn reversed_holds(source: &str) -> impl Iterator<Item = &str> {
    clauses(source).filter(|s| hold_subject(s).is_some())
}

pub(super) fn tentative(text: &str) -> bool {
    CONDITION.is_match(text) || (TENTATIVE.is_match(status(text)) && hold_subject(text).is_none())
}

fn confirmed(text: &str) -> bool {
    static DECISION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?:승인|보류|결정|합의|의결|채택|확정|가결|부결|거절|기각|반려|유보|연기|중단|금지|허용|폐기|기로)\s*",
            r"(?:(?:하였|되었|했|됐)(?:습니다|다|음|어요)|합니다|됩니다|이다|입니다|한다|함|임|됨)?$"
        )).unwrap()
    });
    let text = status(text);
    !MODIFIER.is_match(text) && !tentative(text) && DECISION.is_match(text)
}

pub(super) fn historical_note(clause: &str) -> bool {
    static HISTORICAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"지난\s*(?:회의|번|[주달해월]|분기|[0-9]+[년월일])|이전\s*회의|작년|재작년|어제|그제|과거|당시|그때|예전에|예시|예를\s*들|가령|가정하|라고\s*했|다고\s*했").unwrap()
    });
    HISTORICAL.is_match(clause)
}

pub(super) fn substantive_promise(clause: &str) -> bool {
    static VAGUE_SHARE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:(?:그|이|저|요|그거|이거|그것|이것|그건|이건|부분|내용|건|거|것|제가|저희|한번|한|번|따로|별도로|나중에|다시|좀)(?:은|는|을|를)?\s*)*",
            r"공유(?:하겠습니다|할게요|드리겠습니다|해\s*주세요|하기로\s*했습니다|\s*부탁드립니다)$"
        )).unwrap()
    });
    static COURTESY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:^|\s)(?:(?:인사|양해|참고|감사|잘)(?:를|을)?\s*부탁드립니다|수고해\s*주세요)$",
        )
        .unwrap()
    });
    static FACILITATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:(?:그럼|이제|먼저|우선|제가|오늘|다음으로)\s+)*",
            r"(?:회의(?:를|는)?\s*(?:(?:시작|진행|마무리|종료)하겠습니다|마치겠습니다)|",
            r"설명드리겠습니다|다음\s*안건으로\s*넘어가겠습니다)$"
        ))
        .unwrap()
    });
    clause.split_whitespace().count() >= 2
        && !VAGUE_SHARE.is_match(clause)
        && !COURTESY.is_match(clause)
        && !FACILITATION.is_match(clause)
}

fn follows_past_prefix(rows: &[Value], index: usize, clause: &str) -> bool {
    // ASR can end a row after a time phrase, before the reported agreement.
    // Only carry the unfinished prefix into the first clause of the next row.
    static PAST_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:회의(?:에|에서)(?:는|도)?|지난번에?|지난\s*[주달](?:에|에는)?|어제|당시|그때|예전에)$").unwrap()
    });
    if index > 0
        && rows[index]["speakerChanged"] != true
        && rows[index]["text"]
            .as_str()
            .is_some_and(|s| s.trim_start().starts_with(clause))
    {
        let prior = rows[index - 1]["text"]
            .as_str()
            .unwrap_or("")
            .trim_end()
            .trim_end_matches([',', '，'])
            .trim_end()
            .rsplit(['.', '。', '?', '？', '!', '！', ';'])
            .next()
            .unwrap_or("");
        if historical_note(prior) && PAST_PREFIX.is_match(prior) {
            return true;
        }
    }
    false
}

pub(super) fn past_roster(rows: &[Value], index: usize, text: &str) -> bool {
    if !text.contains("참석") && !text.contains("불참") && !text.contains("참여자") {
        return false;
    }
    follows_past_prefix(rows, index, text.trim())
        || (index > 0 && text.trim_start().starts_with("정정합니다")
            && !text.contains("오늘") && !text.contains("이번 회의")
            && rows[index - 1]["text"].as_str().is_some_and(|line| {
                historical_note(line) && (line.contains("참석") || line.contains("불참"))
            }))
}

pub(super) fn historical_attendee(rows: &[Value], name: &str) -> bool {
    rows.iter().enumerate().any(|(i, row)| {
        row["text"].as_str().is_some_and(|line| {
            line.contains(name) && past_roster(rows, i, line)
        })
    })
}

pub(super) fn standalone(rows: &[Value], index: usize, clause: &str) -> bool {
    if historical_note(clause)
        || follows_past_prefix(rows, index, clause)
        || clause.contains(['“', '”', '‘', '’', '「', '」']) {
        return false;
    }
    let start = index.saturating_sub(1);
    let end = (index + 2).min(rows.len());
    let context = rows[start..end]
        .iter()
        .filter_map(|r| r["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut matches = clauses(&context).filter(|c| c.contains(clause));
    matches.next() == Some(clause) && matches.next().is_none()
}

pub(super) enum Decision {
    Confirmed(String),
    Open(String),
    Unsupported,
}

pub(super) fn decision(rows: &[Value], item: &str) -> Decision {
    let quote = item.trim_end_matches(['.', '。']).trim_end();
    let citation = cite(rows, item, "", "");
    if matches!(citation, Citation::Superseded) {
        if hold_subject(quote).is_some() {
            return Decision::Unsupported;
        }
        return Decision::Open(format!("이후 변경 가능성 · {}", citation.annotate(item)));
    }
    let mut sources = rows
        .iter()
        .filter_map(|r| r["text"].as_str())
        .flat_map(clauses)
        .filter(|c| c.contains(quote));
    if matches!(citation, Citation::At(_))
        && confirmed(quote)
        && rows.iter().enumerate().all(|(i, row)| {
            let text = row["text"].as_str().unwrap_or("");
            !text.contains(quote)
                || clauses(text)
                    .filter(|c| c.contains(quote))
                    .all(|c| confirmed(c) && standalone(rows, i, c))
        })
    {
        return Decision::Confirmed(citation.annotate(item));
    }
    if (tentative(quote) || MODIFIER.is_match(status(quote))) && sources.any(|c| c == quote) {
        return Decision::Open(excerpt(rows, item).annotate(item));
    }
    Decision::Unsupported
}

fn topic_changed(topic: &str, later: &str) -> bool {
    clauses(later).any(|clause| changed_clause(topic, clause))
}

fn changed_clause(topic: &str, later: &str) -> bool {
    if WITHDRAWAL.is_match(later)
        && (confirmed(topic)
            || topic.contains("승인")
            || crate::minutes::COMMITMENT.is_match(topic))
    {
        return true;
    }
    if let Some(subject) = hold_subject(later) {
        return same_subject(topic, subject) && actions(topic) != actions(later);
    }
    if !ACTION.is_match(later) && !MODIFIER.is_match(later) && !later.contains("미루") {
        return false;
    }
    if let Some(subject) = hold_subject(topic) {
        if !same_subject(later, subject)
            && !["그건", "그 결정", "그 안건"]
                .iter()
                .any(|p| later.starts_with(p))
        {
            return false;
        }
    }
    // 배포 and 입금 are also subjects. Removing every action would leave
    // no topic at all in short phrases such as "배포 승인".
    let common = topic.split(|c: char| !c.is_alphanumeric()).any(|word| {
        let word = word.trim_end_matches(['을', '를', '의', '이', '가', '은', '는']);
        if [
            "승인", "확정", "보류", "취소", "거절", "완료", "결정", "합의",
        ]
        .iter()
        .any(|v| word.starts_with(v))
            || matches!(
                word,
                "수수료"
                    | "금액"
                    | "했습니다"
                    | "하였습니다"
                    | "합니다"
                    | "하기로"
                    | "했다"
                    | "한다"
            )
        {
            return false;
        }
        word.chars().count() >= 2 && later.contains(word)
    });
    let reversal = [
        "그건",
        "방금",
        "앞선",
        "이전 결정",
        "그 결정",
        "그 안건",
        "정정합니다",
        "최종적으로",
        "하지만",
    ]
    .iter()
    .any(|p| later.trim_start().starts_with(p));
    (common || (reversal && (ACTION.is_match(topic) || confirmed(topic))))
        && (actions(topic) != actions(later)
            || MODIFIER.is_match(topic) != MODIFIER.is_match(later)
            || matches!(compare_measurements(topic, later), Measurements::Different))
}

pub(super) fn transcript(rows: &[Value]) -> Safe<String> {
    let text = rows
        .iter()
        .map(|r| r["text"].as_str())
        .collect::<Option<Vec<_>>>()
        .ok_or("전사문을 다시 확인하세요.")?
        .join("\n");
    if text.trim().is_empty() || text.chars().count() > 384_000 {
        return Err("검증할 전사문이 비어 있거나 너무 깁니다.");
    }
    Ok(text)
}

// Only a unique, verbatim match in one utterance can be linked. An ambiguous
// owner, deadline or second speaker requires the listener to resolve the row.
pub(super) fn cite(rows: &[Value], item: &str, owner: &str, due: &str) -> Citation {
    let quote = item.trim_end_matches(['.', '。']).trim_end();
    if owner.is_empty() && due.is_empty() && MODIFIER.is_match(status(quote)) {
        return Citation::Unverified;
    }
    locate(rows, quote, owner, due, false)
}

pub(super) fn excerpt(rows: &[Value], item: &str) -> Citation {
    let quote = item.trim_end_matches(['.', '。']).trim_end();
    let whole = MODIFIER.is_match(status(quote)) || tentative(quote);
    match locate(rows, quote, "", "", whole) {
        Citation::Superseded
            if !ACTION.is_match(quote) && !confirmed(quote) && !Quantities::has_values(quote) =>
        {
            Citation::Unverified
        }
        citation => citation,
    }
}

pub(super) fn identifies_owner(clause: &str, owner: &str, work: &str) -> bool {
    static ACTOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^\s*(?:(?:님|씨|(?:사원|주임|대리|과장|차장|부장|팀장|실장|매니저)님?)\s*)?",
            r"(?:이|가|은|는|께서|에서|담당)(?:\s|$)"
        ))
        .unwrap()
    });
    static OTHER_ACTOR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\S+(?:이|가|은|는|께서)(?:\s|$)").unwrap());
    // In “운영팀이 전달받을 인증서를 보내겠습니다” the subject belongs
    // to the relative clause. It gives no evidence about who sends the file.
    static RECIPIENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?:^|\s)(?:(?:(?:전달|공유|제공|발급)\s*)?받(?:을|는|도록|게|아\s*보도록|아\s*볼|아\s*보게)|",
            r"(?:수신|수령)(?:할|하는|하도록|하게))\s.*(?:보내|발송|전달|공유|넘기|송부|제공)"
        )).unwrap()
    });
    let Some((head, _)) = clause.split_once(work) else {
        return false;
    };
    let context = &clause[..head.len() + work.len()];
    context.match_indices(owner).any(|(start, _)| {
        let prefix = &context[..start];
        let suffix = &context[start + owner.len()..];
        let earlier_actor = OTHER_ACTOR.is_match(prefix)
            && !prefix.trim_end().ends_with("도록")
            && !prefix.trim_end().ends_with('게');
        !earlier_actor
            && !prefix.ends_with(char::is_alphanumeric)
            && (ACTOR.find(suffix).is_some_and(|m| {
                let rest = &suffix[m.end()..];
                !OTHER_ACTOR.is_match(rest)
                    && !RECIPIENT.is_match(&clause[start + owner.len() + m.end()..])
            }) || (prefix.trim_end().ends_with("담당자")
                && (suffix.is_empty() || suffix.trim_start().starts_with(work))))
    })
}

fn locate(rows: &[Value], quote: &str, owner: &str, due: &str, whole: bool) -> Citation {
    if quote.is_empty() {
        return Citation::Unverified;
    }
    let mut matching = rows.iter().enumerate().filter(|(_, row)| {
        let text = row["text"].as_str().unwrap_or_default();
        if !text.contains(quote) {
            return false;
        }
        clauses(text).any(|clause| {
            if !clause.contains(quote)
                || (whole && clause != quote)
                || actions(clause) != actions(quote)
                || MODIFIER.is_match(status(clause)) != MODIFIER.is_match(status(quote))
            {
                return false;
            }
            let amounts = Quantities::new(clause);
            amounts.contains_literal(quote)
                && (due.is_empty() || amounts.contains_deadline(due))
                && (owner.is_empty() || identifies_owner(clause, owner, quote))
        })
    });
    let Some((index, row)) = matching.next() else {
        return Citation::Unverified;
    };
    let Some(start) = row["start"]
        .as_f64()
        .filter(|t| (0.0..360_000.0).contains(t))
    else {
        return Citation::Unverified;
    };
    if matching.next().is_some() || row["pending"] != false {
        return Citation::Unverified;
    }
    let text = row["text"].as_str().unwrap_or_default();
    if let Some((_, tail)) = text.split_once(quote) {
        if tail.contains(quote)
            || topic_changed(quote, tail)
            || rows[index + 1..]
                .iter()
                .any(|r| topic_changed(quote, r["text"].as_str().unwrap_or_default()))
        {
            return Citation::Superseded;
        }
    }
    Citation::At(start as u64)
}
