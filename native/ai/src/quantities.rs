use regex::Regex;
use std::{collections::HashSet, ops::Range, sync::LazyLock};

const ONES: [&str; 9] = ["한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉"];
const TENS: [&str; 9] = ["열", "스물", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔"];

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    let tens = TENS.join("|");
    let ones = ONES.join("|");
    Regex::new(&format!(
        r"(?P<sign>마이너스\s*|플러스\s*|영하\s*|[+−-][ \t]*)?(?:(?P<digits>\d+(?:[.,:/~-]\d+)*)|(?:\b|(?P<joined>오전|오후))(?:(?:(?P<tens>{tens})\s*)?(?P<ones>{ones})|(?P<whole>{tens}|스무)))"
    ))
    .unwrap()
});

static UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*(?:(?P<counter>시간|달러|달|살|개월|주일|퍼센트|기가|메가|테라|사람|가지|",
        r"시|분|초|일|주|월|년|대|개|명|건|원|번|회|배|장|쪽|층|점|곳|차|도|만|억)",
        r"|(?P<symbol>[%‰℃°]|[A-Za-z]+(?:/s)?))"
    ))
    .unwrap()
});

fn counter(rest: &str) -> &str {
    let Some(caps) = UNIT.captures(rest) else {
        return "";
    };
    if let Some(symbol) = caps.name("symbol") {
        let name = symbol.as_str();
        if symbol.start() == 0 || matches!(
            name,
            "%" | "‰" | "℃" | "°" | "ms" | "s" | "min" | "h" | "Hz" | "kHz" | "MHz" | "GHz"
                | "B" | "KB" | "MB" | "GB" | "TB" | "KiB" | "MiB" | "GiB" | "TiB"
                | "Mbps" | "Gbps" | "MB/s" | "GB/s" | "IOPS" | "cm" | "m" | "km" | "kg" | "W" | "kW"
        ) {
            return name;
        }
        return "";
    }
    let unit = caps.name("counter").unwrap();
    let suffix = &rest[unit.end()..];
    let compounds: &[&str] = match unit.as_str() {
        "시간" => &["시간 반"],
        "시" => &["시 반"],
        "만" => &["만원", "만달러"],
        "억" => &["억원", "억달러"],
        "기가" => &["기가바이트", "기가비트"],
        "메가" => &["메가바이트", "메가비트"],
        "테라" => &["테라바이트", "테라비트"],
        _ => &[],
    };
    for &compound in compounds {
        let tail = compound[unit.as_str().len()..].trim_start();
        if suffix.trim_start().strip_prefix(tail).is_some_and(valid_ending) {
            return compound;
        }
    }
    if valid_ending(suffix) {
        unit.as_str()
    } else {
        ""
    }
}

fn valid_ending(text: &str) -> bool {
    !text.starts_with(|c| ('가'..='힣').contains(&c))
        || [
            "이", "가", "은", "는", "을", "를", "의", "에", "로", "으로", "간", "씩", "만",
            "도", "과", "와", "까지", "부터", "동안", "내", "정도", "당", "쯤", "가량", "뿐",
            "보다", "밖에", "대", "입니다", "인", "일", "였", "예요", "짜리", "마다", "후",
            "전", "용", "랑", "하고", "라",
        ]
        .iter()
        .any(|p| text.starts_with(*p))
}

struct Quantity<'a> {
    value: String,
    unit: &'a str,
    span: Range<usize>,
}

fn quantities(text: &str) -> Vec<Quantity<'_>> {
    let mut groups: Vec<Quantity<'_>> = Vec::new();
    for caps in NUMBER.captures_iter(text) {
        let token = caps.get(0).unwrap();
        let rest = &text[token.end()..];
        let unit = match counter(rest) {
            "사람" => "명",
            "달" => "개월",
            unit => unit,
        };
        let sign = caps.name("sign").map_or("", |s| s.as_str().trim());
        let magnitude = if let Some(digits) = caps.name("digits") {
            digits.as_str().to_owned()
        } else {
            let homonym = match (token.as_str(), unit) {
                ("한", "일") => true,
                ("한", "시") => rest.trim_start().starts_with("시대"),
                ("한", "도") | ("세", "대") | ("세", "월") | ("열", "차") => {
                    rest.starts_with(unit)
                }
                _ => false,
            };
            if unit.is_empty() || homonym {
                continue;
            }
            let tens = caps.name("tens").or_else(|| caps.name("whole"));
            let t = tens.map_or(0, |m| match m.as_str() {
                "스무" => 2,
                s => TENS.iter().position(|&word| word == s).unwrap() + 1,
            });
            let u = caps.name("ones").map_or(0, |m| {
                ONES.iter().position(|&word| word == m.as_str()).unwrap() + 1
            });
            (10 * t + u).to_string()
        };

        let mut span = token.range();
        let mut value = format!("{sign}{magnitude}");
        if matches!(unit, "시" | "시 반") || magnitude.contains(':') {
            let number_start = caps.name("joined").map_or(span.start, |m| m.end());
            let prefix = text[..number_start].trim_end();
            if let Some(period) = ["오전", "오후"].into_iter().find(|p| prefix.ends_with(*p)) {
                span.start = prefix.len() - period.len();
                value.insert_str(0, period);
            }
        }
        if matches!(unit, "년" | "월" | "일" | "시" | "시 반" | "분" | "초") {
            for part in unit.split_whitespace() {
                span.end = text.len() - text[span.end..].trim_start().len() + part.len();
            }
            if let Some(previous) = groups.last_mut() {
                let consecutive = matches!(
                    (previous.unit, unit),
                    ("년", "월") | ("월", "일") | ("시", "분") | ("분", "초")
                );
                if consecutive && text[previous.span.end..span.start].trim().is_empty() {
                    previous.value.push_str(previous.unit);
                    previous.value.push_str(&value);
                    previous.unit = unit;
                    previous.span.end = span.end;
                    continue;
                }
            }
        }
        groups.push(Quantity { value, unit, span });
    }
    groups
}

pub(crate) struct Quantities<'a> {
    source: &'a str,
    values: HashSet<(String, &'a str)>,
    spans: Vec<Range<usize>>,
}

impl<'a> Quantities<'a> {
    pub(crate) fn new(source: &'a str) -> Self {
        let mut values = HashSet::new();
        let mut spans = Vec::new();
        for q in quantities(source) {
            let without_period = q
                .value
                .strip_prefix("오전")
                .or_else(|| q.value.strip_prefix("오후"));
            if let Some(short_time) = without_period {
                values.insert((short_time.to_owned(), q.unit));
            }
            values.insert((q.value, q.unit));
            spans.push(q.span);
        }
        Self {
            source,
            values,
            spans,
        }
    }

    pub(crate) fn supports(&self, text: &str) -> bool {
        quantities(text)
            .into_iter()
            .all(|q| self.values.contains(&(q.value, q.unit)))
    }

    fn boundary(&self, offset: usize) -> bool {
        let next = self.spans.partition_point(|span| span.end <= offset);
        self.spans.get(next).is_none_or(|span| offset <= span.start)
    }

    pub(crate) fn contains_literal(&self, text: &str) -> bool {
        self.source
            .match_indices(text)
            .any(|(start, _)| self.boundary(start) && self.boundary(start + text.len()))
    }

    pub(crate) fn contains_deadline(&self, text: &str) -> bool {
        // Only the space inside 한 번 can vary. Keep offsets in the original source.
        static ONCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b한 ?번").unwrap());
        let mut pattern = String::new();
        let mut end = 0;
        for m in ONCE.find_iter(text).filter(|m| valid_ending(&text[m.end()..])) {
            pattern.push_str(&regex::escape(&text[end..m.start()]));
            pattern.push_str(r"\b한 ?번");
            end = m.end();
        }
        if end == 0 {
            return self.contains_literal(text);
        }
        pattern.push_str(&regex::escape(&text[end..]));
        let Ok(phrase) = Regex::new(&pattern) else {
            return false;
        };
        for m in phrase.find_iter(self.source) {
            // A final 번 must not match the prefix of 번호 or 번역.
            if end == text.len() && !valid_ending(&self.source[m.end()..]) {
                continue;
            }
            if self.boundary(m.start()) && self.boundary(m.end()) {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_bounded_and_keep_counters() {
        let input = Quantities::new("열여덟 시간과 스물세 명, 스무 대");
        assert!(input.supports("18시간 23명 20대"));
        assert!(!input.supports("8시간"));
        assert!(!input.supports("23대"));
        assert!(!input.supports("18"));
        assert!(!Quantities::new("한 시간").supports("한 달"));
        assert!(Quantities::new("").supports("한 대책과 세부 준비를 완료한 시간"));
        assert!(Quantities::new("세 명입니다. 한 시간마다").supports("3명, 1시간"));
        assert!(!Quantities::new("세 명").supports("두 명입니다."));
    }

    #[test]
    fn counters_handle_particles_without_reading_common_nouns_as_counts() {
        let input = Quantities::new("한도와 세대, 세월, 열차");
        assert!(input.supports("한도 조정"));
        for claim in ["1도", "3대", "3월", "10차"] {
            assert!(!input.supports(claim));
        }
        assert!(Quantities::new("여덟 시간보다").supports("8시간"));
        assert!(!Quantities::new("8시간").supports("여덟 분밖에"));
        assert!(!Quantities::new("2만원대").supports("2억원대"));
        assert!(Quantities::new("한 시간 반복").supports("1시간"));
        assert!(Quantities::new("두 시간반").supports("2시간 반"));
    }

    #[test]
    fn work_and_era_are_not_dates_or_times() {
        for text in ["한 일을 확인", "한 일이 없다", "한 일은 기록", "한 시대의 변화"] {
            assert!(Quantities::new("").supports(text), "{text}");
            let source = Quantities::new(text);
            assert!(!source.supports("1일") && !source.supports("1시"), "{text}");
        }
        for text in ["1일", "한 시", "한 시간", "한 주", "한 번", "한 사람"] {
            assert!(!Quantities::new("").supports(text), "{text}");
        }
    }

    #[test]
    fn person_and_month_counters_are_interchangeable_only_in_summaries() {
        for (source, claim) in [("한 사람", "1명"), ("두 개월", "2달")] {
            assert!(Quantities::new(source).supports(claim));
            assert!(Quantities::new(claim).supports(source));
            assert!(!Quantities::new(source).contains_literal(claim));
        }
        let source = Quantities::new("한 사람, 두 개월, 한 번, 세 건, 두 시간");
        for claim in ["두 명", "한 달", "2달러", "1회", "3개", "120분"] {
            assert!(!source.supports(claim), "{claim}");
        }
    }

    #[test]
    fn deadline_spacing_is_limited_to_once_and_keeps_original_time_boundaries() {
        let source = Quantities::new("다음에 한번 오전 9시 30분까지 확인");
        assert!(source.contains_deadline("다음에 한 번 오전 9시 30분"));
        assert!(!source.contains_literal("다음에 한 번"));
        assert!(!source.contains_deadline("다음에 한 번 오전 9시"));
        assert!(!source.contains_deadline("다음에 두 번"));
        assert!(Quantities::new("다음에 한 번만").contains_deadline("다음에 한번만"));
        assert!(!Quantities::new("다음에 한\n번").contains_deadline("다음에 한번"));
        assert!(!Quantities::new("다음에 한 번 1 2일").contains_deadline("다음에 한번 12일"));
        assert!(!Quantities::new("한 번역가").contains_deadline("한번역가"));
    }

    #[test]
    fn signs_and_compound_units_survive_spacing_changes() {
        let input = Quantities::new("센서 - 여덟 도, 운영비 2만 원, 데이터 두 기가바이트");
        assert!(input.supports("-8도, 2만원, 2기가 바이트"));
        assert!(Quantities::new("- 8도").supports("-여덟 도"));
        assert!(Quantities::new("3억 달러").supports("3억달러"));
        for claim in ["8도", "2만 달러", "2억원", "두 메가바이트", "2기가비트"] {
            assert!(!input.supports(claim), "{claim}");
        }
    }

    #[test]
    fn conversational_endings_keep_the_count_and_unit() {
        let input = Quantities::new("서버 세 대랑 개발자 두 명하고 목표 5000 IOPS입니다.");
        assert!(input.supports("3대라서 2명, 5000IOPS"));
        assert!(!input.supports("네 대라서"));
        assert!(!input.supports("5000 Mbps"));
    }

    #[test]
    fn an_english_word_after_a_date_or_version_is_not_a_unit() {
        let input = Quantities::new("2026-12-19 AWS 점검, OpenSearch 3.5.0 적용");
        assert!(input.supports("2026-12-19"));
        assert!(input.supports("3.5.0 OpenSearch 적용"));
        assert!(!Quantities::new("1 GB/s").supports("1 GB"));
    }

    #[test]
    fn numeric_tokens_keep_their_sign_precision_and_separators() {
        let input = Quantities::new("2026-12-19 10:30, 1.5GB, -8도, 20%");
        assert!(input.supports("2026-12-19 10:30에 1.5 GB, -8도, 20%"));
        for claim in ["19일", "30:10", "1.5Gb", "5GB", "8도", "20명"] {
            assert!(!input.supports(claim), "{claim}");
        }
    }

    #[test]
    fn dates_and_times_require_whole_expressions() {
        let source = Quantities::new("2026년 3월 31일과 4월 15일, 오전 여덟 시, 오후 2시 반");
        for claim in ["2026년3월31일", "4월 15일", "오전 8시", "오후 두 시 반"] {
            assert!(source.supports(claim), "{claim}");
        }
        for claim in ["2026년 4월 15일", "4월 31일", "오후 8시", "오전 8시간", "오후 2시"] {
            assert!(!source.supports(claim), "{claim}");
        }
        assert!(!Quantities::new("오전 10:30").supports("오후 10:30"));
    }

    #[test]
    fn exact_deadlines_cannot_borrow_a_standalone_hour_from_elsewhere() {
        let source = Quantities::new("화요일 오전 9시 30분까지, 목요일 오전 9시, 금요일 오전 9시반");
        assert!(source.contains_literal("화요일 오전 9시 30분"));
        assert!(!source.contains_literal("화요일 오전 9시"));
        assert!(!source.contains_literal("금요일 오전 9시"));
        assert!(source.contains_literal("목요일 오전 9시"));
        assert!(source.contains_literal("오전 9시"));
    }
}
