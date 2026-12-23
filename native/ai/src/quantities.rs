use regex::Regex;
use std::{collections::HashMap, ops::Range, sync::LazyLock};

const ONES: [&str; 9] = ["한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉"];
const TENS: [&str; 9] = ["열", "스물", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔"];

const AMBIGUOUS: &str = "ambiguous";
const PERCENT: &str = r"(?:퍼센트|프로|%)(?:\s*(?:포\s*인\s*트|[pP](?-u:\b)))?";
const SINO: &str = r"[영공일이삼사오육칠팔구십백천만억조]+";
const BLOCK: &str = r"(?:[0-9]+(?:[.,][0-9]+)*\s*[십백천]*|[영공일이삼사오육칠팔구십백천]+)";
const CURRENCY: &str = r"원|달러|엔|유로|위안|불|(?:USD|EUR|KRW|JPY|CNY)(?-u:\b)";

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        concat!(
            r"(?P<sign>(?:마이너스|플러스|영하|[+−-])\s*)?",
            r"(?P<prefix>[$€₩¥£]\s*)?",
            r"(?:(?P<spoken>(?:{sino}|[0-9]+)\s*점(?:\s*[영공일이삼사오육칠팔구0-9])+",
            r"|[0-9]+\.(?P<prior_fraction>[0-9]+)?\s+[0-9](?:\s*[0-9])*",
            // Only descending scale groups can span rows.
            r"|(?:{block}\s*|\b)(?:조(?:\s*{block}\s*억)?(?:\s*{block}\s*만)?|억(?:\s*{block}\s*만)?|만)",
            r"(?:\s*{block})?|(?:[0-9]+(?:[.,][0-9]+)*\s*|\b|{sino})[십백천]+(?:\s*{sino})?|{sino})",
            r"\s*(?:(?P<percent>{percent})|(?P<currency>{currency})|(?P<data>(?:기가|메가|테라)(?:비트|바이트)))",
            r"|(?P<digits>\d+(?:[.,:/~-]\d+)*)",
            r"|(?:\b|(?P<joined>오전|오후))(?:(?:(?P<tens>{tens})\s*)?(?P<ones>{ones})|(?P<whole>{tens}|스무)))"
        ),
        sino = SINO, block = BLOCK, currency = CURRENCY, percent = PERCENT, tens = TENS.join("|"), ones = ONES.join("|")
    ))
    .unwrap()
});

static UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(concat!(
        r"^\s*(?:(?P<percent>{percent})|(?P<counter>시간|{currency}|달|살|개월|주일|기가|메가|테라|사람|가지|",
        r"시|분|초|일|주|월|년|대|개|명|건|번|회|배|장|쪽|층|점|곳|차|도|[십백천만억조]+)",
        r"|(?P<symbol>[‰℃°]|[A-Za-z]+(?:\s*/\s*[A-Za-z]+)?))"
    ), percent = PERCENT, currency = CURRENCY))
    .unwrap()
});

fn counter(rest: &str) -> &str {
    let Some(caps) = UNIT.captures(rest) else {
        return "";
    };
    if let Some(percent) = caps.name("percent") {
        if percent.as_str() == "프로" && !valid_ending(&rest[percent.end()..]) {
            return "";
        }
        return percent.as_str();
    }
    if let Some(symbol) = caps.name("symbol") {
        let name = symbol.as_str();
        if name.contains('/') {
            for unit in ["KB/s", "MB/s", "GB/s", "TB/s", "Mb/s", "Gb/s", "MiB/s", "GiB/s"] {
                if name.chars().filter(|c| !c.is_whitespace()).eq(unit.chars()) {
                    return unit;
                }
            }
            return name;
        }
        if symbol.start() == 0 || matches!(
            name,
            "‰" | "℃" | "°" | "ms" | "s" | "min" | "h" | "Hz" | "kHz" | "MHz" | "GHz"
                | "B" | "KB" | "MB" | "GB" | "TB" | "KiB" | "MiB" | "GiB" | "TiB"
                | "bps" | "Kbps" | "kbps" | "Mbps" | "Gbps" | "Tbps" | "MBps" | "GBps"
                | "IOPS" | "cm" | "m" | "km" | "kg" | "W" | "kW"
        ) {
            return name;
        }
        return "";
    }
    let unit = caps.name("counter").unwrap();
    let suffix = &rest[unit.end()..];
    if unit.as_str().chars().all(|c| "십백천만억조".contains(c))
        && suffix.starts_with(|c: char| c.is_ascii_digit())
    {
        return AMBIGUOUS;
    }
    let compounds: &[&str] = match unit.as_str() {
        "시간" => &["시간 반"],
        "시" => &["시 반"],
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
            "전", "용", "랑", "하고", "라", "죠", "네요",
        ]
        .iter()
        .any(|p| text.starts_with(*p))
}

struct Quantity<'a> {
    value: String,
    unit: &'a str,
    span: Range<usize>,
}

// Only interpret unambiguous digit readings such as "영점 일 퍼센트".
// Leave multiplicative and non-canonical forms literal instead of guessing.
fn spoken_percent(raw: &str) -> String {
    let digits = "영일이삼사오육칠팔구";
    let whole = raw.split('점').next().unwrap().trim();
    if whole.chars().count() != 1 || !digits.contains(whole) {
        return raw.split_whitespace().collect();
    }
    raw.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '점' => '.',
            '공' => '0',
            _ => digits
                .chars()
                .position(|v| v == c)
                .and_then(|n| char::from_digit(n as u32, 10))
                .unwrap_or(c),
        })
        .collect()
}

fn quantities(text: &str) -> Vec<Quantity<'_>> {
    let mut groups: Vec<Quantity<'_>> = Vec::new();
    for caps in NUMBER.captures_iter(text) {
        let token = caps.get(0).unwrap();
        // "0. 25%" continues an unfinished decimal. "1.5 2%" may be two
        // separate values, so only the original wording is evidence.
        if caps.name("prior_fraction").is_some() {
            groups.push(Quantity {
                value: token.as_str().to_owned(),
                unit: AMBIGUOUS,
                span: token.range(),
            });
            continue;
        }
        let rest = &text[token.end()..];
        let spoken_unit = caps.name("percent")
            .or_else(|| caps.name("currency"))
            .or_else(|| caps.name("data"));
        let unit = spoken_unit.map_or_else(|| counter(rest), |m| m.as_str());
        if (unit == "프로" || caps.name("currency").is_some())
            && caps.name("spoken").is_some_and(|s| s.as_str().chars().count() == 1)
        {
            let before = &text[..token.start()];
            if (before.ends_with(char::is_alphabetic) && !before.ends_with(['은', '는', '을', '를']))
                || matches!(token.as_str(), "사원" | "이유로")
                || (!valid_ending(rest) && !rest.starts_with(['다', '면', '나', '든']))
                || (unit == "불" && rest.starts_with('가'))
                || (unit == "원" && rest.starts_with('인')
                    && !rest.starts_with("인 것") && !rest.starts_with("인 경우"))
            {
                continue;
            }
        }
        let unit = match unit {
            "%" | "퍼센트" | "프로" => "%",
            u if u.starts_with("퍼센트") || u.starts_with("프로") || u.starts_with('%') => {
                "%p"
            }
            "사람" => "명",
            "달" => "개월",
            unit => unit,
        };
        let sign = caps.name("sign").map_or("", |s| s.as_str().trim());
        let prefix = caps.name("prefix").map_or("", |s| s.as_str().trim());
        let magnitude = if let Some(digits) = caps.name("digits") {
            digits.as_str().to_owned()
        } else if let Some(spoken) = caps.name("spoken") {
            if caps.name("percent").is_none() || spoken.as_str().contains('.') {
                // Require a source reading, never infer a currency multiplier.
                spoken.as_str().split_whitespace().collect()
            } else {
                spoken_percent(spoken.as_str())
            }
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
        let mut value = format!("{sign}{prefix}{magnitude}");
        if matches!(unit, "시" | "시 반") || magnitude.contains(':') {
            let number_start = caps.name("joined").map_or(span.start, |m| m.end());
            let prefix = text[..number_start].trim_end();
            if let Some(period) = ["오전", "오후"].into_iter().find(|p| prefix.ends_with(*p)) {
                span.start = prefix.len() - period.len();
                value.insert_str(0, period);
            }
        }
        // Include the unit when comparing percentage spellings and checking
        // literal evidence. Do not allow "0.1" alone to stand for "0.1%".
        if (matches!(unit, "%" | "%p") || unit.contains('/')) && spoken_unit.is_none() {
            if let Some(m) = UNIT.find(rest) {
                span.end += m.end();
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
                if consecutive && text.get(previous.span.end..span.start)
                    .is_some_and(|gap| gap.trim().is_empty())
                {
                    previous.value.push_str(previous.unit);
                    previous.value.push_str(&value);
                    previous.unit = unit;
                    previous.span.end = span.end;
                    continue;
                }
            }
        }
        // In "3 일 퍼센트" the syllable 일 might be a day or the start
        // of a percentage. Only an exact copy can support such a claim.
        if let Some(previous) = groups.last_mut() {
            if span.start < previous.span.end {
                previous.span.end = span.end.max(previous.span.end);
                previous.value = text[previous.span.clone()].to_owned();
                previous.unit = AMBIGUOUS;
                continue;
            }
        }
        groups.push(Quantity { value, unit, span });
    }
    groups
}

// Compare ordered values here. Minutes allow a subset of source values,
// whereas transcript alternatives must not drop or reorder measurements.
pub(crate) enum Measurements {
    Different,
    FormatOnly,
    Other,
}

pub(crate) fn compare_measurements(a: &str, b: &str) -> Measurements {
    let (left, right) = (qualified(a), qualified(b));
    if left.len() != right.len() {
        return Measurements::Different;
    }
    let (mut ai, mut bi) = (0, 0);
    let mut same_context = !left.is_empty();
    for ((x, cx), (y, cy)) in left.iter().zip(&right) {
        if cx.qualifiers != cy.qualifiers
            || x.unit == AMBIGUOUS
            || x.value != y.value
            || x.unit != y.unit
        {
            return Measurements::Different;
        }
        let (Some(ax), Some(by)) = (a.get(ai..x.span.start), b.get(bi..y.span.start)) else {
            return Measurements::Different;
        };
        same_context &= ax.trim() == by.trim();
        ai = x.span.end;
        bi = y.span.end;
    }
    if same_context && a[ai..].trim() == b[bi..].trim() {
        Measurements::FormatOnly
    } else {
        Measurements::Other
    }
}

// A claim may omit qualifiers but cannot transfer a value between transactions
// or from a monthly limit to a per-payment limit.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Qualifiers<'a> {
    action: Option<&'a str>,
    period: Option<&'static str>,
    fee: bool,
}

impl Qualifiers<'_> {
    fn covers(&self, claim: &Qualifiers<'_>) -> bool {
        (claim.action.is_none() || self.action == claim.action)
            && (claim.period.is_none() || self.period == claim.period)
            && (self.fee == claim.fee || (!claim.fee && claim.action.is_none()))
    }
}

fn qualifiers(text: &str) -> Qualifiers<'_> {
    static ACTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("입금|출금|이체|송금|환불|지급|매입|매출|매수|매도|결제|취소").unwrap()
    });
    static PERIOD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"건당|건별|매건|회당|건\s*한도|매월|월별|월간|이달|이번\s*달|매일|일별|일일|매년|연간|",
            r"[월일연]\s*(?:이체|입금|출금|송금|결제)?\s*한도|한도(?:는|가)?\s*[월일연]\s*$",
        )).unwrap()
    });
    let action = ACTION.find_iter(text).last().map(|m| m.as_str());
    let period = PERIOD.find_iter(text).last().map(|m| match m.as_str() {
        p if p.contains('건') || p == "회당" => "건",
        p if p.contains(['월', '달']) => "월",
        p if p.contains('일') => "일",
        _ => "연",
    });
    Qualifiers { action, period, fee: text.contains("수수료") }
}

#[derive(Clone, Copy)]
struct Context<'a> {
    qualifiers: Qualifiers<'a>,
    subject: &'a str,
}

fn qualified(text: &str) -> Vec<(Quantity<'_>, Context<'_>)> {
    static MONEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("^(?:{CURRENCY})$")).unwrap());
    let groups = quantities(text);
    let mut result: Vec<Context<'_>> = Vec::with_capacity(groups.len());
    let mut postfix = false;
    let mut left = 0;
    let breaks = [',', '，', '.', ';', '\n', '|', '。', '!', '?'];
    for (i, q) in groups.iter().enumerate() {
        let previous = &text[left..q.span.start];
        let before = previous
            .trim_end()
            .trim_end_matches([',', '，'])
            .rsplit(breaks)
            .next()
            .unwrap_or_default();
        let right = groups.get(i + 1).map_or(text.len(), |n| n.span.start);
        let mut end = q.span.end;
        if !q.unit.is_empty() && !text[q.span.clone()].ends_with(q.unit) {
            let rest = text[end..right].trim_start();
            if rest.starts_with(q.unit) {
                end = right - rest.len() + q.unit.len();
            }
        }
        let after = text[end..right]
            .split(breaks)
            .next()
            .unwrap_or_default();
        let mut prefix = qualifiers(before);
        let suffix = qualifiers(after);
        if i == 0 || previous.contains(breaks) {
            postfix = prefix == Qualifiers::default() && suffix != Qualifiers::default();
        } else if !postfix && prefix.action.is_none() {
            // The amount in "입금 2건 총 2만원" belongs to the same transaction.
            prefix.action = result[i - 1].qualifiers.action;
            prefix.period = prefix.period.or(result[i - 1].qualifiers.period);
        }
        let subject = if MONEY.is_match(q.unit) || q.value.contains(['$', '€', '₩', '¥', '£'])
        {
            if before.trim().is_empty() {
                after
            } else if matches!(subject_word(before.trim()), "비용" | "금액") {
                previous
                    .rsplit(['.', ';', '\n', '|', '。', '!', '?'])
                    .next()
                    .unwrap_or_default()
            } else {
                before
            }
        } else {
            ""
        };
        result.push(Context {
            qualifiers: if postfix { suffix } else { prefix },
            subject,
        });
        left = end;
    }
    groups.into_iter().zip(result).collect()
}

pub(super) fn subject_word(word: &str) -> &str {
    let stem = word.trim_matches([':', ',', '，']).trim_end_matches("입니다");
    stem.strip_suffix(['을', '를', '의', '이', '가', '은', '는'])
        .unwrap_or(stem)
}

fn subject_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '，'))
}

pub(super) fn mentions_subject(source: &str, word: &str) -> bool {
    subject_words(source)
        .any(|token| token == word || subject_word(token) == word)
}

impl Context<'_> {
    fn covers(&self, claim: &Self) -> bool {
        self.qualifiers.covers(&claim.qualifiers)
            && subject_words(claim.subject).all(|word| {
                let word = subject_word(word);
                matches!(word, "" | "이고" | "이며" | "비용" | "금액")
                    || (claim.qualifiers.period.is_some() && matches!(word, "월" | "일" | "연" | "건"))
                    || claim.qualifiers.action == Some(word)
                    || qualifiers(word).period.is_some()
                    || mentions_subject(self.subject, word)
            })
    }
}

pub(crate) struct Quantities<'a> {
    source: &'a str,
    values: HashMap<(String, &'a str), Vec<Context<'a>>>,
    spans: Vec<Range<usize>>,
}

impl<'a> Quantities<'a> {
    pub(crate) fn new(source: &'a str) -> Self {
        let mut values = HashMap::<_, Vec<_>>::new();
        let mut spans = Vec::new();
        for (q, context) in qualified(source) {
            let without_period = q
                .value
                .strip_prefix("오전")
                .or_else(|| q.value.strip_prefix("오후"));
            if let Some(short_time) = without_period {
                values.entry((short_time.to_owned(), q.unit)).or_default().push(context);
            }
            values.entry((q.value, q.unit)).or_default().push(context);
            spans.push(q.span);
        }
        Self {
            source,
            values,
            spans,
        }
    }

    pub(crate) fn supports(&self, text: &str) -> bool {
        self.first_unsupported(text).is_none()
    }

    pub(super) fn first_unsupported(&self, text: &str) -> Option<usize> {
        qualified(text).into_iter().find_map(|(q, claim)| {
            let supported = self.values.get(&(q.value, q.unit))
                .is_some_and(|entries| entries.iter().any(|entry| entry.covers(&claim)));
            (!supported).then_some(q.span.start)
        })
    }

    pub(crate) fn has_values(text: &str) -> bool {
        !quantities(text).is_empty()
    }

    fn boundary(&self, offset: usize) -> bool {
        let next = self.spans.partition_point(|span| span.end <= offset);
        self.spans.get(next).is_none_or(|span| offset <= span.start)
    }

    pub(super) fn literal_contexts<'b>(
        &'b self,
        text: &'b str,
    ) -> impl Iterator<Item = (&'a str, &'a str)> + 'b {
        self.source.match_indices(text).filter_map(move |(start, _)| {
            let end = start + text.len();
            (self.boundary(start) && self.boundary(end))
                .then(|| (&self.source[..start], &self.source[end..]))
        })
    }

    pub(crate) fn contains_literal(&self, text: &str) -> bool {
        self.literal_contexts(text).next().is_some()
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
    fn common_words_are_not_evidence_for_rates_or_prices() {
        for (text, amount) in [
            ("당사 프로젝트를 보류", "수수료는 4%로 확정"),
            ("우리 회사 프로젝트", "4%"),
            ("당사 프로세스", "4%"),
            ("삼 프로세스", "3%"),
            ("이 프로젝트", "2%"),
            ("기술적인 이유로 연기", "이 유로"),
            ("결제 진행이 불가능", "이 불"),
            ("이 엔진을 선택합니다", "이 엔"),
            ("우리 회사 엔진", "사 엔"),
            ("사원 교육", "사 원"),
            ("이 원인으로 중단", "이 원"),
            ("수수료 이 프로다", "5%"),
            ("수수료 5%", "수수료 이 프로입니다"),
            ("수수료 5%", "수수료는이프로"),
        ] {
            assert!(!Quantities::new(text).supports(amount), "{text} -> {amount}");
        }
        assert!(Quantities::new("이 프로다").supports("2%"));
        assert!(Quantities::new("수수료는이프로").supports("2%"));
        for text in ["이 원칙을 유지", "결제 진행이 불가능합니다", "신입사원 채용", "같은 이유로 연기", "이 엔진"] {
            assert!(Quantities::new("").supports(text), "{text}");
        }
    }

    #[test]
    fn a_complete_decimal_next_to_a_number_does_not_prove_a_new_rate() {
        for (text, merged, tail) in [
            ("1.5 2%", "1.52%", "2%"),
            ("0.2\n5%", "0.25%", "5%"),
        ] {
            let values = Quantities::new(text);
            assert!(values.supports(text));
            for guess in [merged, tail] {
                assert!(!values.supports(guess), "{text} -> {guess}");
                assert!(matches!(compare_measurements(text, guess), Measurements::Different));
            }
        }
    }

    #[test]
    fn speech_boundaries_keep_the_full_rate_and_sign() {
        for (source, good, bad) in [
            ("수익률 -\n영점 일 퍼센트", "-0.1%", "0.1%"),
            ("수수료 영점 이\n오 퍼센트", "0.25%", "5%"),
            ("수수료 0.\n25%", "0.25%", "25%"),
            ("수수료 십 일 퍼센트", "십일 퍼센트", "1%"),
            ("수수료 0.1%", "0.1프로", "0.1프로젝트"),
            ("금리 0.1%포\n인트 인상", "0.1%p", "0.1%"),
            ("수수료 5%", "5 퍼센트", "수수료는 이 퍼센트다"),
            ("수수료 영점 이 오 퍼센트", "0.25%", "0.2%"),
            ("비용이 영점 일 퍼센트", "0.1%", "1%"),
            ("수수료는영점 이 프로", "0.2%", "2%"),
            ("기준금리 0.1퍼센트\n포인트 인상", "0.1%p", "0.1%"),
            ("금리 0.1% p", "0.1퍼센트 포인트", "0.1%"),
            ("대역폭 10 GB / s", "10GB/s", "10 GB"),
        ] {
            let values = Quantities::new(source);
            assert!(values.supports(good), "{source} -> {good}");
            assert!(!values.supports(bad), "{source} -> {bad}");
            assert!(matches!(compare_measurements(source, bad), Measurements::Different));
        }
        assert!(matches!(
            compare_measurements("10 GB / s", "10GB/s"),
            Measurements::FormatOnly
        ));
    }

    #[test]
    fn currency_includes_all_multipliers_but_not_a_separate_number() {
        for (source, good, bad) in [
            ("3억원", "3 억 원", "3만 원"),
            ("한도 이억\n원", "이억 원", "삼억 원"),
            ("한도 이억 오천만 원", "이억오천만원", "삼억 오천만 원"),
            ("금액이 삼천만 원", "삼천만원", "이삼천만원"),
            ("금액만 3억 원", "3억원", "1억원"),
            ("공모규모 5천만원", "5천만 원", "5천억원"),
            ("3천만 원", "3 천만 원", "3백만 원"),
            ("3천만 원", "3천만원", "3천만 달러"),
            ("3천만 원으로는", "3천만원", "3백만 원미만"),
            ("3억 5천만 원", "3억5천만원", "5천만 원"),
            ("3억\n5천만 원", "3억5천만원", "5천만 원"),
            ("이억\n오천만 원", "이억 오천만 원", "오천만 원"),
            ("3천\n만 원", "3천만원", "만 원"),
            ("3\n천만 원", "3천만원", "천만 원"),
            ("3천만 USD", "3천만USD", "3천만 EUR"),
            ("100 USD", "100USD", "100 EUR"),
            ("한도 $100", "$100", "한도 €100"),
            ("단가 5원", "5 원", "단가는 이 원인 것으로 확정"),
            ("신입사원 채용", "신입사원", "사 원"),
            ("1\n2만원", "2만 원", "12만원"),
            ("1억\n2억원", "2억원", "1억2억원"),
        ] {
            let values = Quantities::new(source);
            assert!(values.supports(good), "{source} -> {good}");
            assert!(!values.supports(bad), "{source} -> {bad}");
            assert!(matches!(compare_measurements(source, bad), Measurements::Different));
        }
        assert!(Quantities::new("").supports("이 원인이 중요하다"));
    }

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
