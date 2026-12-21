//! Local evidence for AI minutes. Neither the model nor its output provides a timestamp.
use crate::{
    quantities::{compare_measurements, Measurements, Quantities},
    Safe,
};
use regex::Regex;
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};

pub(super) const CHECK: &str = "〔원문 대조 필요〕";

static ACTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:[미불]\s*)?(?:승인|결재|결제|체결|배포|입금|출금|지급|송금|환불|이체|완료|반영|",
        r"매수|매도|차단|해제|허용|실행|확정|집행|등록|증설|변경)|인상|인하|동결|거부|거절|반려|부결|가결|",
        r"취소|중단|금지|보류|유보|연기|철회|폐기|반대|정정|불가|불허|실패|성공|필수|선택",
    ))
    .unwrap()
});
static MODIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"않|없|아니|아닌|아님|아닙|못|말아|말자|지\s*(?:마|맙|말)|\b안(?:\s|했|됩|돼|하)|",
        r"예정|제안|미정|검토|요청|대기|계획|전입니다|전이|전$|기\s*전|",
        r"필요|여부|해야|[할될을]\s*(?:것|겁니다|거예요)|할까요|할지|합니까|[?？]",
    ))
    .unwrap()
});

fn clauses(text: &str) -> impl Iterator<Item = &str> {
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

pub(super) struct Evidence<'a> {
    pub numbers: Quantities<'a>,
    meanings: HashMap<Vec<String>, Vec<&'a str>>,
}

impl<'a> Evidence<'a> {
    pub fn new(source: &'a str) -> Self {
        let mut meanings = HashMap::<_, Vec<_>>::new();
        for clause in clauses(source) {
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
        }
    }

    pub fn has_actions(&self) -> bool {
        !self.meanings.is_empty()
    }

    pub fn supports_actions(&self, text: &str) -> bool {
        let single = clauses(text).filter(|c| ACTION.is_match(c)).take(2).count() == 1;
        clauses(text).all(|clause| {
            let Some(action) = ACTION.find(clause) else {
                return true;
            };
            let Some(matches) = self.meanings.get(&actions(clause)) else {
                return false;
            };
            // "청구서 미결재, 예산 결재" does not substantiate "청구서 결재".
            let subject = clause[..action.start()]
                .split_whitespace()
                .next_back()
                .unwrap_or_default()
                .trim_end_matches(['을', '를', '의', '이', '가', '은', '는']);
            let named = subject.chars().count() >= 2 && self.numbers.contains_literal(subject);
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
                (!named || source.contains(subject))
                    && (!measured || Quantities::new(source).supports(claim))
            })
        })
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

fn topic_changed(topic: &str, later: &str) -> bool {
    if !ACTION.is_match(later) && !MODIFIER.is_match(later) && !later.contains("미루") {
        return false;
    }
    // 배포 and 입금 are also subjects. Removing every action would leave
    // no topic at all in short phrases such as "배포 승인".
    let common = topic.split(|c: char| !c.is_alphanumeric()).any(|word| {
        let word = word.trim_end_matches(['을', '를', '의', '이', '가', '은', '는']);
        if matches!(
            word,
            "승인" | "확정" | "보류" | "취소" | "거절" | "완료" | "수수료" | "금액"
        ) {
            return false;
        }
        word.chars().count() >= 2 && later.contains(word)
    });
    let reversal = [
        "그건",
        "방금",
        "앞선",
        "이전 결정",
        "정정합니다",
        "최종적으로",
        "하지만",
    ]
    .iter()
    .any(|p| later.trim_start().starts_with(p));
    (common || reversal)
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
    if quote.is_empty() || (owner.is_empty() && due.is_empty() && MODIFIER.is_match(quote)) {
        return Citation::Unverified;
    }
    let mut matching = rows.iter().enumerate().filter(|(_, row)| {
        let text = row["text"].as_str().unwrap_or_default();
        if !text.contains(quote) {
            return false;
        }
        clauses(text).any(|clause| {
            if !clause.contains(quote)
                || actions(clause) != actions(quote)
                || MODIFIER.is_match(status(clause)) != MODIFIER.is_match(status(quote))
            {
                return false;
            }
            let amounts = Quantities::new(clause);
            amounts.contains_literal(quote)
                && (due.is_empty() || amounts.contains_deadline(due))
                && (owner.is_empty()
                    || clause
                        .match_indices(owner)
                        .any(|(i, _)| !clause[..i].ends_with(char::is_alphanumeric)))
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
