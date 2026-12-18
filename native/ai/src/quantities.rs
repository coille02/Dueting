use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

const ONES: [&str; 9] = ["한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉"];
const TENS: [&str; 9] = ["열", "스물", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔"];

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    let tens = TENS.join("|");
    let ones = ONES.join("|");
    Regex::new(&format!(
        r"(?P<sign>마이너스\s*|플러스\s*|영하\s*|[+−-])?(?:(?P<digits>\d+(?:[.,:/~-]\d+)*)|\b(?:(?:(?P<tens>{tens})\s*)?(?P<ones>{ones})|(?P<whole>{tens}|스무)))"
    ))
    .unwrap()
});

static UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*(?:(?P<counter>시간|달|살|개월|주일|퍼센트|기가|메가|테라|만원|억원|사람|가지|",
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
                | "Mbps" | "Gbps" | "MB/s" | "GB/s" | "cm" | "m" | "km" | "kg" | "W" | "kW"
        ) {
            return name;
        }
        return "";
    }
    let unit = caps.name("counter").unwrap();
    let suffix = &rest[unit.end()..];
    if suffix
        .trim_start()
        .strip_prefix('반')
        .is_some_and(valid_ending)
    {
        match unit.as_str() {
            "시간" => return "시간 반",
            "시" => return "시 반",
            _ => (),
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
            "전", "용",
        ]
        .iter()
        .any(|p| text.starts_with(*p))
}

fn quantities(text: &str) -> impl Iterator<Item = (String, &str)> {
    NUMBER.captures_iter(text).filter_map(move |caps| {
        let token = caps.get(0)?;
        let rest = &text[token.end()..];
        let unit = counter(rest);
        let sign = caps.name("sign").map_or("", |s| s.as_str().trim());
        let magnitude = if let Some(digits) = caps.name("digits") {
            digits.as_str().to_owned()
        } else {
            let homonym = rest.starts_with(unit)
                && matches!(
                    (token.as_str(), unit),
                    ("한", "도") | ("세", "대") | ("세", "월") | ("열", "차")
                );
            if unit.is_empty() || homonym {
                return None;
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
        Some((format!("{sign}{magnitude}"), unit))
    })
}

pub(crate) struct Quantities<'a>(HashSet<(String, &'a str)>);

impl<'a> Quantities<'a> {
    pub(crate) fn new(source: &'a str) -> Self {
        Self(quantities(source).collect())
    }

    pub(crate) fn supports(&self, text: &str) -> bool {
        quantities(text).all(|item| self.0.contains(&item))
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
}
