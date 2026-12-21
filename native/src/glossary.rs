//! Local display correction and selection of canonical spellings for optional AI review.
//! Aliases and domain labels stay on this Mac. No inference prompts or session text
//! are stored in the index.
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound::{Included, Unbounded};
use std::sync::LazyLock;

// Also consumed by the import preview. The backend rechecks all approvals,
// including after a restart or edits to settings made outside the app.
static POLICY: LazyLock<HashMap<String, Vec<String>>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("glossary/policy.json")).expect("bundled glossary policy")
});

fn valid_part(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    let compact = key(s);
    s.encode_utf16().count() <= 100
        && !s.starts_with(['=', '+', '-', '@'])
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
        && !s.contains([',', '"', '<', '>', ';', '@', '=', '|'])
        && !["://", "www.", "password:", "token:", "secret:", "key:",
            "비밀번호:", "암호:", "github_pat_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "-----begin"]
            .iter()
            .any(|marker| compact.contains(*marker))
        && !lower.contains("bearer ")
        && !lower.split_whitespace().any(|w| {
            ((w.starts_with("sk-") || w.starts_with("akia")) && w.len() >= 12)
                || w.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| part.len() >= 38)
        })
        && s.chars().filter(char::is_ascii_digit).count() < 9
}

pub(super) fn validate(custom: &str) -> Result<(), String> {
    if custom.encode_utf16().count() > 500_000 {
        return Err("용어집은 500,000자 이내로 입력하세요.".into());
    }
    let mut count = 0;
    for (i, row) in custom.lines().enumerate() {
        if row.chars().any(|c| c.is_control() && c != '\t') {
            return Err(format!("용어집 {}행에 제어 문자가 있습니다.", i + 1));
        }
        if row.trim().is_empty() {
            continue;
        }
        count += 1;
        if count > 5000 {
            return Err("한 번에 등록할 수 있는 용어는 5,000개입니다.".into());
        }
        let mut parts = row.split('\t').map(str::trim);
        let term = parts.next().unwrap_or_default();
        let aliases = parts.next().unwrap_or_default();
        let domain = parts.next().unwrap_or_default();
        if term.is_empty()
            || !valid_part(term)
            || !valid_part(domain)
            || parts.next().is_some()
            || aliases.split('|').count() > 20
            || aliases.split('|').any(|a| {
                !valid_part(a.trim()) || (!aliases.is_empty() && a.trim().is_empty())
            })
        {
            return Err(format!("용어집 {}행의 표기·발음·분야 형식과 민감 정보를 확인하세요.", i + 1));
        }
    }
    Ok(())
}

fn key(s: &str) -> String {
    s.split_whitespace().collect::<String>().to_ascii_lowercase()
}

// Check the whole suffix. "씨아이" must never consume the start of "씨아이디".
fn boundary(tail: &str, term: Option<&str>) -> bool {
    let suffix = tail
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    // 사 means a provider in PG사. Never accept arbitrary compound words.
    let suffix = if term == Some("PG") {
        suffix.strip_prefix('사').unwrap_or(suffix)
    } else {
        suffix
    };
    matches!(
        suffix,
        "" | "은" | "는" | "이" | "가" | "을" | "를" | "의" | "에" | "에서" | "에는"
            | "에서도" | "에서는" | "으로" | "로" | "로는" | "으로는" | "만" | "만큼"
            | "도" | "하고" | "와" | "과" | "나" | "이나" | "랑" | "이랑" | "까지" | "부터"
            | "보다" | "인" | "인데" | "인가요" | "입니다" | "이에요" | "예요" | "라고" | "이라는"
            | "만으로" | "만으로는" | "만으로도" | "로만" | "으로만" | "만을" | "만의"
            | "별" | "별로" | "별로는" | "별로도" | "별로만" | "부터는" | "까지는"
            | "에서만" | "에서부터" | "마다" | "마다의"
    )
}

// Match the outside of the entire candidate, including multi-word aliases.
// Keep hostnames and hyphenated identifiers intact but allow a final period.
fn identifier_edge(mut chars: impl Iterator<Item = char>) -> bool {
    let joiner = |c: &char| matches!(c, '-' | '.' | ':' | '+' | '_');
    chars.next().as_ref().is_some_and(joiner)
        && chars.find(|c| !joiner(c)).is_some_and(char::is_alphanumeric)
}

// The input is already space-folded, so this covers e.g. "삼천", "삼 천 원",
// "스물다섯 건" and "한 시간" even when a private alias spans several words.
fn quantity(alias: &str) -> bool {
    let mut number = alias;
    for suffix in &POLICY["quantitySuffixes"] {
        if let Some(stem) = number.strip_suffix(suffix.as_str()).filter(|s| !s.is_empty()) {
            number = stem;
            break;
        }
    }
    if number.chars().all(|c| "공영일이삼사오육륙칠팔구십백천만억조경점".contains(c)) {
        return true;
    }
    for tens in ["열", "스물", "스무", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔"] {
        if let Some(rest) = number.strip_prefix(tens) {
            number = rest;
            break;
        }
    }
    matches!(number, "" | "하나" | "한" | "둘" | "두" | "셋" | "세" | "넷" | "네"
        | "다섯" | "여섯" | "일곱" | "여덟" | "아홉" | "한두" | "두세")
}

fn protected_stem(alias: &str, remaining: u8) -> bool {
    if quantity(alias) || POLICY["protectedWords"].iter().any(|w| alias == w) {
        return true;
    }
    remaining > 0 && POLICY["particleEndings"].iter()
        .chain(&POLICY["protectedStemEndings"])
        .filter_map(|end| alias.strip_suffix(end.as_str()))
        .any(|stem| !stem.is_empty() && protected_stem(stem, remaining - 1))
}

fn protected_meaning(alias: &str, custom: bool) -> bool {
    if alias.starts_with('안')
        || POLICY["protectedParts"].iter().any(|part| alias.contains(part))
        || POLICY["protectedDecisionEndings"].iter().any(|end| alias.ends_with(end))
    {
        return true;
    }
    if custom { protected_stem(alias, 4) } else { quantity(alias) }
}

// The built-in dictionary has its own per-alias context rules. User entries
// must additionally pass the common-noun and unit protections, even if trusted.
fn eligible(term: &str, alias: &str, custom: bool) -> bool {
    term.is_ascii()
        && term.chars().any(|c| c.is_ascii_alphabetic())
        && term.chars().all(|c| c.is_ascii_alphanumeric() || " -_+".contains(c))
        && alias.chars().all(|c| matches!(c, '가'..='힣'))
        && (alias.chars().count() >= 2 || (!custom && alias == "밴"))
        && !POLICY["protectedTerms"].iter().any(|t| t.eq_ignore_ascii_case(term))
        && !matches!(alias, "한글" | "야매" | "다우" | "시소" | "포드" | "결쩨" | "비피" | "파드")
        && !protected_meaning(alias, custom)
}

fn can_approve(term: &str, alias: &str) -> bool {
    let alias = key(alias);
    eligible(term, &alias, true)
        && alias.chars().count() >= 3
        && !term.chars().any(|c| c.is_ascii_digit())
        && !POLICY["particleEndings"].iter().any(|end| alias.ends_with(end))
}

fn numeric_neighbor(before: &str) -> bool {
    let Some(word) = before.split_whitespace().next_back() else { return false };
    word.ends_with(char::is_numeric) || quantity(word)
}

fn safe_context(term: &str, alias: &str, context: &str, after: &str) -> bool {
    let has = |list: &str| list.split('|').any(|word| context.contains(word));
    match alias {
        "피지" | "피쥐" => {
            // The provider suffix is stronger evidence than nearby card mentions.
            // Do not strip spaces here: "피지 사진" is not "피지사".
            if term == "PG" && after.starts_with('사') {
                return true;
            }
            if alias == "피지" {
                let tail = key(after);
                if ["에서쓴", "에서카드", "에서사용", "에서해외", "에서결제", "에가", "로가",
                    "로떠", "사진", "달러", "현지", "섬", "호텔", "항공"]
                    .iter().any(|prefix| tail.starts_with(prefix))
                    || has("여행|피부|분비|모공|공화국|남태평양|출국|입국|관광|숙박|환전|현지통화")
                {
                    return false;
                }
            }
            has("결제|가맹|정산|카드|승인|매입|대행|수수료|세프|ceph|osd|오에스디|스토리지")
        }
        "프로메테우스" | "프로메시어스" | "타노스" | "알로이" | "앨로이" =>
            !has("공연|영화|연극|피규어|장난감|인형|예매|신화|장갑|휠|합금|자전거")
            && has(concat!(
                "모니터링|지표|메트릭|매트릭|로그|트레이스|쿼리|수집|경보|알림|대시보드|",
                "그라파나|로키|사이드카|스크레이프|장기보관|오브젝트스토리지|리모트라이트|",
                "얼럿|블록|쿠버네티스|네임스페이스|파드|클러스터|배포|아르고시디|아르고씨디|",
                "promql|grafana|loki|metric|scrape|alert|k8s|oom|오오엠"
            )),
        // A clue for one mention must not rename other traffic in the same row.
        "트래픽" if term.eq_ignore_ascii_case("Traefik") => {
            let tail = key(after);
            ["인그레스컨트롤러", "헬름차트", "미들웨어"]
                .iter().any(|prefix| tail.starts_with(prefix))
        }
        "씨아이" | "시아이" => has("본인|중복|식별|인증|연계|마스킹|디아이|배포|빌드|젠킨스|jenkins|파이프라인|테스트"),
        "디아이" => has("본인|인증|식별|가입|마스킹|연계|씨아이|시아이"),
        "디알" | "디아르" => has("복구|훈련|재해|센터|전환|상장|종목|예탁|매매|주식|증권"),
        "씨디" | "시디" => has("배포|젠킨스|빌드|파이프라인|릴리스"),
        "볼트" => !has("전원|나사|전압|배터리|너트") && has("권한|시크릿|토큰|암호|인증서"),
        "밴" => !has("차량|이동|공항") && has("결제|카드|승인|매입|가맹|정산"),
        "사스" | "싸스" => !has("바이러스|감염|확진|유행") && has("클라우드|도입|망분리|업무망|구독"),
        "로키" => has("로그|그라파나|알로이|쿼리|수집기|grafana"),
        "세프" | "쎄프" => has("스토리지|풀|디스크|블록|osd|오에스디|클러스터|게이트웨이"),
        "피알" => has("코드|머지|병합|풀리퀘|깃|github|브랜치|리뷰"),
        "래그" => has("검색|벡터|문서|임베딩|llm"),
        "야물" | "야멀" => has("파일|배포|설정|쿠버|작성"),
        _ => true,
    }
}

// None marks a collision, including an alias used as another term's canonical spelling.
#[derive(Default)]
pub(super) struct Glossary {
    forms: BTreeMap<String, Option<String>>,
    bundled: HashSet<String>,
    approved: HashSet<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Match {
    Canonical,
    Auto,
    Suggest,
    ReviewOnly,
}

// A policy change can invalidate part of a saved list. Keep the remaining
// approvals in their original order. New submissions still fail as a unit.
pub(super) fn restored_pairs(custom: &str, pairs: &Value, use_public: bool) -> Value {
    let Some(saved) = pairs.as_array().filter(|a| !a.is_empty() && a.len() <= MAX_PAIRS) else {
        return Value::Array(vec![]);
    };
    let mut allowed = Glossary::with_trust(custom, use_public, pairs).approved;
    Value::Array(saved.iter().filter_map(Value::as_str)
        .filter(|s| allowed.remove(*s)).map(Value::from).collect())
}

// 5,000 terms × up to 20 pronunciations per term.
const MAX_PAIRS: usize = 100_000;

pub(super) fn trusted_pairs(custom: &str, pairs: &Value, use_public: bool) -> Result<Value, String> {
    if pairs.is_null() {
        return Ok(Value::Array(vec![]));
    }
    let invalid = "자동 교정할 발음과 용어 목록을 다시 확인하세요.";
    let selected = pairs.as_array().filter(|list| list.len() <= MAX_PAIRS).ok_or(invalid)?;
    if selected.is_empty() {
        return Ok(Value::Array(vec![]));
    }
    let index = Glossary::with_trust(custom, use_public, pairs);
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for pair in selected {
        let pair = pair.as_str().ok_or(invalid)?;
        if !index.approved.contains(pair) {
            return Err(invalid.into());
        }
        if seen.insert(pair) {
            result.push(Value::String(pair.to_owned()));
        }
    }
    Ok(Value::Array(result))
}

impl Glossary {
    #[cfg(test)]
    fn new(custom: &str, use_public: bool) -> Self {
        Self::with_trust(custom, use_public, &Value::Null)
    }

    pub(super) fn with_trust(custom: &str, use_public: bool, pairs: &Value) -> Self {
        let mut index = Self::default();
        if use_public {
            let rows: Vec<Value> =
                serde_json::from_str(include_str!("glossary.json")).expect("bundled glossary");
            for row in &rows {
                let term = row["term"].as_str().expect("bundled term");
                index.insert(term, term);
                for alias in row["aliases"].as_array().expect("bundled aliases") {
                    let alias = alias.as_str().expect("bundled alias");
                    index.insert(term, alias);
                    index.bundled.insert(key(alias));
                }
            }
        }
        let approved: HashSet<_> = pairs.as_array().into_iter().flatten()
            .filter_map(Value::as_str).collect();
        if validate(custom).is_ok() {
            for row in custom.lines().filter(|line| !line.trim().is_empty()) {
                let mut parts = row.split('\t').map(str::trim);
                let term = parts.next().unwrap_or_default();
                index.insert(term, term);
                for alias in parts.next().unwrap_or_default().split('|').map(str::trim) {
                    if alias.is_empty() {
                        continue;
                    }
                    index.insert(term, alias);
                    let pair = format!("{term}\t{alias}");
                    if approved.contains(pair.as_str()) && can_approve(term, alias) {
                        index.approved.insert(pair);
                    }
                }
            }
        }
        // Validate after indexing every term. A later conflicting target must
        // cancel any earlier approval, even when imported under another domain.
        index.approved.retain(|pair| {
            let Some((term, alias)) = pair.split_once('\t') else { return false };
            let normalized = key(alias);
            !index.bundled.contains(&normalized)
                && index.forms.get(&normalized).and_then(Option::as_deref) == Some(term)
        });
        index
    }

    fn insert(&mut self, term: &str, form: &str) {
        self.forms.entry(key(form)).and_modify(|stored| {
            if stored.as_ref().is_some_and(|s| !s.eq_ignore_ascii_case(term)) {
                *stored = None;
            }
        }).or_insert_with(|| Some(term.to_string()));
    }

    // A sorted prefix lookup avoids scanning all 5,000 entries at each character.
    fn longest(&self, text: &str) -> Option<(usize, Option<&str>)> {
        let mut probe = String::new();
        let mut best = None;
        for (pos, ch) in text.char_indices() {
            if matches!(ch, ' ' | '\t') {
                continue;
            }
            if !(ch.is_alphanumeric() || matches!(ch, '-' | '_' | '+' | '·')) {
                break;
            }
            probe.push(ch.to_ascii_lowercase());
            let Some((candidate, target)) = self.forms
                .range::<str, _>((Included(probe.as_str()), Unbounded)).next()
            else {
                break;
            };
            if !candidate.starts_with(&probe) {
                break;
            }
            let end = pos + ch.len_utf8();
            if candidate == &probe && boundary(&text[end..], target.as_deref()) {
                best = Some((end, target.as_deref()));
            }
        }
        best
    }

    fn matches<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (usize, usize, &'a str, Match)> {
        let mut skip = 0;
        let mut code = false;
        let mut previous = ' ';
        text.char_indices().filter_map(move |(i, ch)| {
            let first = !previous.is_alphanumeric() && previous != '_';
            previous = ch;
            if ch == '`' {
                code = !code;
            }
            if code || i < skip || !first || !ch.is_alphanumeric() {
                return None;
            }
            let before = &text[..i];
            let rest = &text[i..];
            let (len, target) = self.longest(rest)?;
            skip = i + len;
            let left = before.rsplit(char::is_whitespace).next().unwrap_or_default();
            let right = rest[len..].split(char::is_whitespace).next().unwrap_or_default();
            if [left, right].iter().any(|s| s.contains(['/', '\\', '@', '=', '#', '`'])) {
                return None;
            }
            let after_particle = right.trim_start_matches(char::is_alphanumeric);
            if identifier_edge(before.chars().rev()) || identifier_edge(after_particle.chars()) {
                return None;
            }
            let term = target?;
            let matched = key(&rest[..len]);
            let mut kind = Match::Canonical;
            if matched != key(term) {
                let custom = !self.bundled.contains(&matched);
                // Korean abbreviations such as 금감원 are useful local cues even
                // though they have no English spelling eligible for substitution.
                if !custom && !term.is_ascii() {
                    return Some((i, skip, term, Match::ReviewOnly));
                }
                let start = before.char_indices().rev().nth(30).map_or(0, |(pos, _)| pos);
                let end = rest[len..].char_indices().nth(30).map_or(text.len(), |(pos, _)| skip + pos);
                // AI review joins multiple candidates with newlines. Another
                // speaker's line must not authorize an ambiguous substitution.
                let left = text[start..i].rsplit(['\n','\r']).next().unwrap_or("");
                let after = text[skip..end].split(['\n','\r']).next().unwrap_or("");
                let context = &text[i - left.len()..skip + after.len()];
                if !eligible(term, &matched, custom)
                    || (custom && numeric_neighbor(left))
                    || !safe_context(term, &matched, &key(context), after)
                {
                    return None;
                }
                // Matching may collapse spaces; automatic approval never does.
                kind = if !custom || self.approved.contains(&format!("{term}\t{}", &rest[..len])) {
                    Match::Auto
                } else {
                    Match::Suggest
                };
            }
            Some((i, skip, term, kind))
        })
    }

    // Stop at the first meaningful match. Common nouns and short ambiguous
    // terms such as 한도 and 전문 should not turn every row into a dual pass.
    pub(super) fn needs_review(&self, text: &str) -> bool {
        self.matches(text).any(|(start, end, term, kind)| {
            if kind != Match::Canonical {
                return true;
            }
            let key = key(term);
            if POLICY["protectedWords"].contains(&key) || quantity(&key) {
                return false;
            }
            let letters = key.chars().filter(|c| c.is_alphabetic()).count();
            letters >= 3
                || matches!(term, "환불" | "롤백" | "송금" | "매입" | "매수" | "매도" | "체결")
                || (letters == 2 && term.bytes().all(|c| c.is_ascii_uppercase())
                    && &text[start..end] == term)
        })
    }

    fn visit<'a>(&'a self, text: &'a str, mut found: impl FnMut(usize, usize, &'a str, Match)) {
        for (start, end, term, kind) in self.matches(text) {
            if kind != Match::ReviewOnly {
                found(start, end, term, kind);
            }
        }
    }

    // Compute both texts from the same immutable input, never by re-matching
    // an earlier replacement. Suggestions include all safe auto corrections.
    pub(super) fn corrections(&self, text: &str) -> (String, Option<String>) {
        let mut out = String::new();
        let mut proposal = None::<String>;
        let mut last = 0;
        self.visit(text, |start, end, term, kind| {
            if kind == Match::Canonical {
                return;
            }
            if kind == Match::Suggest && proposal.is_none() {
                proposal = Some(out.clone());
            }
            if let Some(candidate) = &mut proposal {
                candidate.push_str(&text[last..start]);
                candidate.push_str(term);
            }
            out.push_str(&text[last..start]);
            out.push_str(if kind == Match::Auto { term } else { &text[start..end] });
            last = end;
        });
        out.push_str(&text[last..]);
        if let Some(candidate) = &mut proposal {
            candidate.push_str(&text[last..]);
        }
        (out, proposal)
    }

    #[cfg(test)]
    fn correct(&self, text: &str) -> String {
        self.corrections(text).0
    }

    #[cfg(test)]
    fn relevant(&self, text: &str) -> String {
        self.relevant_if(text, |_| true)
    }

    pub(super) fn contains_term(&self, term: &str) -> bool {
        self.forms.get(&key(term)).and_then(Option::as_deref) == Some(term)
    }

    pub(super) fn relevant_if(&self, text: &str, allowed: impl Fn(&str) -> bool) -> String {
        let mut out = String::new();
        let mut seen = HashSet::new();
        let mut used = 0;
        self.visit(text, |_, _, term, kind| {
            if kind == Match::Suggest || !allowed(term) {
                return;
            }
            let additional = term.encode_utf16().count() + usize::from(!out.is_empty());
            if used + additional <= 2000 && seen.insert(term) {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(term);
                used += additional;
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_are_exact_cannot_cross_collisions_or_override_the_builtin_context() {
        use serde_json::json;
        let custom = "DemoPay\t데모페이|데모패이\t카드\nDemoPay\t데모 페이\t금융";
        let approval = json!(["DemoPay\t데모페이"]);
        let g = Glossary::with_trust(custom, false, &approval);
        let original = "데모페이와 데모패이, 데모 페이";
        assert_eq!(
            g.corrections(original),
            ("DemoPay와 데모패이, 데모 페이".into(), Some("DemoPay와 DemoPay, DemoPay".into())),
        );
        assert!(g.relevant("데모패이, 데모 페이").is_empty());
        assert_eq!(g.relevant("데모페이"), "DemoPay");
        assert_eq!(trusted_pairs(custom, &approval, false).unwrap(), approval);
        for stale in [json!(true), json!([null]), json!(["DemoPay"]), json!(["demopay\t데모페이"]),
            json!(["DemoPay\t없는발음"]), json!(["DemoPay\t데모  페이"])] {
            assert!(trusted_pairs(custom, &stale, false).is_err());
        }
        for conflict in ["Other\t데모 페이", "데모페이"] {
            let custom = format!("{custom}\n{conflict}");
            assert!(trusted_pairs(&custom, &approval, false).is_err());
            let g = Glossary::with_trust(&custom, false, &approval);
            assert_eq!(g.corrections("데모페이"), ("데모페이".into(), None));
            assert!(g.relevant("데모페이").is_empty());
        }
        let duplicated = "PG\t피지";
        assert!(trusted_pairs(duplicated, &json!([duplicated]), true).is_err());
        let g = Glossary::with_trust(duplicated, true, &json!([duplicated]));
        assert_eq!(g.corrections("피지 여행"), ("피지 여행".into(), None));
        assert_eq!(g.corrections("피지사 정산"), ("PG사 정산".into(), None));
    }

    #[test]
    fn ordinary_words_quantities_and_decisions_are_protected_even_if_marked_trusted() {
        use serde_json::json;
        for alias in ["구름", "도구", "테라", "열두 테라", "오백만원", "삼천 건",
            "담당자", "비밀번호", "승인보류", "중단하지않음", "미체결", "안해요",
            "오백 원만", "오백 원씩", "스무 명씩", "삼십 달러로", "세 건씩은", "오백 원까지는",
            "오백 원에만", "삼십 달러라도", "오백 원씩이나", "두 건씩만으로도",
            "담당자가", "관리자도", "개인정보만", "비밀번호로", "담당자에게도", "담당자들",
            "담당자들한테만", "개인정보까지도", "담당자한테", "부결됐습니다", "하지 마", "미배포",
            "불일치", "하지 맙시다", "하지 말기", "하지 말고", "통과시키지 마", "보내지 마요",
            "넘기지 마라", "열지 말죠", "미반영", "미사용", "미실행",
            "두 건당", "오백 원뿐", "담당자께서", "보내지 말 것", "보내지 마십시오"] {
            let pair = format!("DemoName\t{alias}");
            let approval = json!([pair]);
            assert!(trusted_pairs(&pair, &approval, false).is_err(), "{alias}");
            let g = Glossary::with_trust(&pair, false, &approval);
            assert_eq!(g.corrections(alias), (alias.into(), None));
            assert!(g.relevant(alias).is_empty());
        }
        let custom = "DemoUnit\t데모유닛";
        let g = Glossary::with_trust(custom, false, &json!([custom]));
        for text in ["1.8 데모유닛", "삼천 데모유닛", "2데모유닛", "일억 원 10 데모유닛"] {
            assert_eq!(g.corrections(text), (text.into(), None));
            assert!(g.relevant(text).is_empty());
        }
        for pair in ["DemoPay\t데모", "DemoPay\t데모페이에서", "DemoPay2\t데모페이"] {
            assert!(trusted_pairs(pair, &json!([pair]), false).is_err());
            let (term, alias) = pair.split_once('\t').unwrap();
            let g = Glossary::with_trust(pair, false, &json!([pair]));
            assert_eq!(g.corrections(alias), (alias.into(), Some(term.into())));
            assert!(g.relevant(alias).is_empty());
        }
    }

    #[test]
    fn product_names_resembling_protected_endings_keep_their_approvals() {
        for pair in ["Gmarket\t지마켓", "Woowa\t우아한형제들", "Figma\t피그마"] {
            let approval = serde_json::json!([pair]);
            assert_eq!(trusted_pairs(pair, &approval, false).unwrap(), approval);
            let (term, alias) = pair.split_once('\t').unwrap();
            let g = Glossary::with_trust(pair, false, &approval);
            assert_eq!(g.corrections(alias), (term.into(), None));
            assert_eq!(g.relevant(alias), term);
        }
    }

    #[test]
    fn multiword_aliases_inside_identifiers_never_change_or_supply_hints() {
        let pair = "DemoPay\t데모 페이";
        for grants in [serde_json::json!([]), serde_json::json!([pair])] {
            let g = Glossary::with_trust(pair, false, &grants);
            for line in ["데모 페이/설정", "데모 페이@예시.한국", "데모 페이=예시",
                "데모 페이#목차", "데모 페이만\\설정", "/경로/데모 페이",
                "데모 페이만.conf", "데모 페이만.env", "데모 페이별.xlsx", "데모 페이별-설정.yaml"] {
                assert_eq!(g.corrections(line), (line.into(), None));
                assert!(g.relevant(line).is_empty());
            }
        }
        let g = Glossary::with_trust(pair, false, &serde_json::json!([pair]));
        assert_eq!(g.correct("데모 페이만. /경로"), "DemoPay만. /경로");
    }

    #[test]
    fn boundaries_particles_and_original_numeric_units() {
        let g = Glossary::new("", true);
        let text = "쿠버 네티스에서 에프디에스는 600기가바이트, 씨아이디만 실패했어요.";
        let result = "Kubernetes에서 FDS는 600기가바이트, CID만 실패했어요.";
        assert_eq!(g.correct(text), result);
        assert_eq!(g.correct(result), result);
        assert_eq!(g.correct("구쿠버네티스 개발씨아이디 씨아이디오"), "구쿠버네티스 개발씨아이디 씨아이디오");
        assert_eq!(g.correct("승인 3만 원, 25비피, 600GB, 초당 5기가비트"), "승인 3만 원, 25비피, 600GB, 초당 5기가비트");
        assert_eq!(g.correct("아이디씨에서 디엔에스를 확인했어요."), "IDC에서 DNS를 확인했어요.");
    }

    #[test]
    fn ambiguous_words_and_context() {
        let g = Glossary::new("", true);
        for text in [
            "씨아이랑 피지는 내일, 디알은 오후에 보죠.",
            "피지 여행 결제와 볼트 구매 대금",
            "시소, 쏙, 임대차 계약자, 한글 데이터, 야매 작성",
            "보험금 청구 관련 감염병 사스와 공항 밴",
            "전원은 220볼트로 연결, 카드 결제 승인 안 됨",
        ] {
            assert_eq!(g.correct(text), text);
        }
        assert_eq!(g.correct("젠킨스에서 씨아이 빌드"), "Jenkins에서 CI 빌드");
        assert_eq!(g.correct("피지 결제 오류"), "PG 결제 오류");
        assert_eq!(g.correct("세프 풀의 피지 수"), "Ceph 풀의 PG 수");
        assert_eq!(g.correct("복구 훈련 디알"), "복구 훈련 DR");
    }

    #[test]
    fn custom_terms_never_emit_domains_or_alias_lists() {
        let g = Glossary::with_trust(
            "DemoPay\t데모페이|데모 페이\t내부도메인\nUnused", false,
            &serde_json::json!(["DemoPay\t데모 페이"]),
        );
        assert_eq!(g.correct("쿠버네티스 데모 페이만"), "쿠버네티스 DemoPay만");
        assert_eq!(g.relevant("데모페이 DemoPay 데모 페이만"), "DemoPay");
        assert_eq!(g.relevant("무관한 문장"), "");
        assert_eq!(g.relevant("https://example.org/데모페이 \u{0060}데모 페이\u{0060}"), "");
        let conflict = Glossary::new("Other\t에프디에스\nA\t업무망\nB\t업무망", true);
        assert_eq!(conflict.correct("에프디에스 업무망"), "에프디에스 업무망");
        assert_eq!(conflict.relevant("에프디에스 업무망"), "");
    }

    #[test]
    fn protect_sensitive_text_and_denials() {
        let g = Glossary::new("OK\t미승인|미체결|취소|보류|안했어요|삼만원\n승인\t부지급", false);
        let text = "미승인 미체결 취소 보류 안했어요 삼만원 부지급";
        assert_eq!(g.correct(text), text);
        let g = Glossary::new("", true);
        let text = "https://example.org/젠킨스 /opt/젠킨스/bin 젠킨스@local.dev \u{0060}쿠버 네티스\u{0060}";
        assert_eq!(g.correct(text), text);
        assert!(g.relevant(text).is_empty());
    }

    #[test]
    fn private_aliases_do_not_rewrite_amounts_negations_or_status() {
        let g = Glossary::new(
            "OK\t안돼요|못해요|일억|삼천|삼만원|이십오점오|열두건|스물다섯|한시간\nYES\t금지|반려|안했어요|처리못함|미확정|거부|신청취소|중단|아직몰라요",
            false,
        );
        for text in [
            "안 돼요. 못해요. 안했어요. 처리 못함.",
            "일억 원, 삼천 원, 삼만 원, 이십오 점 오 퍼센트.",
            "열두 건 중 스물다섯, 한 시간입니다.",
            "금지 반려 미확정 거부 신청 취소 중단 아직 몰라요.",
        ] {
            assert_eq!(g.correct(text), text);
            assert!(g.relevant(text).is_empty());
        }
        let mixed = Glossary::with_trust("DemoPay\t데모페이", true, &serde_json::json!(["DemoPay\t데모페이"]));
        assert_eq!(
            mixed.correct("데모페이에서 에프디에스는 안 돼요. 삼천 원만 미승인."),
            "DemoPay에서 FDS는 안 돼요. 삼천 원만 미승인."
        );
    }

    #[test]
    fn compounds_and_observability_names_need_the_right_context() {
        let g = Glossary::with_trust("Traefik\t트래픽", true, &serde_json::json!(["Traefik\t트래픽"]));
        for (input, expected) in [
            ("티아이디만으로 조회", "TID만으로 조회"),
            ("티아이디별로 조회", "TID별로 조회"),
            ("피쥐사 한 곳의 정산 지연", "PG사 한 곳의 정산 지연"),
            ("피지사별 카드 승인", "PG사별 카드 승인"),
            ("타노스 쿼리", "Thanos 쿼리"),
            ("배포 후 프로메테우스에서 확인", "배포 후 Prometheus에서 확인"),
            ("알로이 로그 수집", "Alloy 로그 수집"),
            ("오픈서치. 배포 완료", "OpenSearch. 배포 완료"),
            ("피쥐사에 문의", "PG사에 문의"),
            ("지라 티켓에 프로메테우스 경보", "지라 티켓에 Prometheus 경보"),
            ("트래픽 인그레스 컨트롤러로 결제 트래픽을 전환합니다.",
             "Traefik 인그레스 컨트롤러로 결제 트래픽을 전환합니다."),
        ] {
            assert_eq!(g.correct(input), expected);
        }
        for input in [
            "피지에서 쓴 해외 카드 내역은 현지 통화로 표시돼요.",
            "피지에서 카드를 긁었어요.", "피지에 가서 결제했어요.", "피지 사진으로 결제",
            "svc--오픈서치", "오픈서치--prod", "피지 호텔에서 카드 승인", "피지사고 처리 결제",
            "타노스 피규어", "프로메테우스 공연 티켓", "알로이 휠 교체",
            "svc-오픈서치-02", "오픈서치-03.internal", "prod.오픈서치.local",
            "api-오픈서치", "카드 결제 트래픽이 초당 200건 늘었습니다.",
        ] {
            assert_eq!(g.correct(input), input);
        }
        assert!(g.relevant("svc-오픈서치-02").is_empty());
        assert!(!g.relevant("알로이\n로그 수집").contains("Alloy"));
        assert!(!g.relevant("타노스 피규어").contains("Thanos"));
        assert!(!g.relevant("피지에서 쓴 해외 카드").contains("PG"));
    }

    #[test]
    fn second_pass_can_use_suggestions_without_rewriting_or_sharing_them() {
        let g = Glossary::new(
            "DemoPay\t데모페이|데모패이\nOther\t데모패이\nExample\t구름|담당자\n담당자\n서비스\nI",
            true,
        );
        for text in [
            "데모페이로 입금", "데모 페이", "DemoPay", "금감원에서 요청", "금소법",
            "금융위 발표", "전자 금융 감독 규정", "환불 처리", "세프 오에스디 점검",
            "피지사 정산", "젠킨스에서 빌드", "PowerDNS에 적용",
        ] {
            assert!(g.needs_review(text), "{text}");
        }
        for text in [
            "데모패이", "구름", "담당자", "서비스", "I will check", "피지 여행", "알로이 휠",
            "세프가 요리합니다", "한도 확인", "전문 교육", "원장 선생님", "일정 공유", "회의 안건",
            "svc-데모페이", "데모페이.local", "구데모페이", "데모페이복합어", "`DemoPay`",
            "금감원정책과", "https://example.org/DemoPay", "세건 데모페이", "삼천 데모페이",
        ] {
            assert!(!g.needs_review(text), "{text}");
        }
        let text = "금감원에서 데모페이 요청";
        assert!(g.needs_review(text));
        assert_eq!(g.corrections(text), (text.into(), Some("금감원에서 DemoPay 요청".into())));
        assert!(g.relevant(text).is_empty());
    }

    #[test]
    fn validation_and_large_glossary_bound() {
        for bad in [
            "a,b", "bad\t\t\textra", "=bad", "https://example.com", "abc@example.com",
            "API_KEY = sample", "Bearer sample", "bad\u{0000}", "bad\talias||other",
        ] {
            assert!(validate(bad).is_err());
        }
        assert!(validate(&"가".repeat(101)).is_err());
        assert!(validate(&"가\n".repeat(5001)).is_err());
        assert!(validate(&" ".repeat(500_001)).is_err());
        let names: Vec<_> = (0..5000).map(|n| format!("Service{n}")).collect();
        let list = names.join("\n");
        assert!(validate(&list).is_ok());
        let index = Glossary::new(&list, false);
        assert!(index.needs_review("Service4999로 전환"));
        assert!(!index.needs_review("Service5000로 전환"));
        let selected = index.relevant(&names.join(" "));
        assert!(selected.starts_with("Service0\nService1\n"));
        assert!((1980..=2000).contains(&selected.encode_utf16().count()));
        assert!(selected.lines().zip(names.iter()).all(|(a, b)| a == b));
    }
}
