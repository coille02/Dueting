//! A deterministic second-pass policy. The decoder returns text, not confidence scores.
use super::segments::RATE;

pub(super) fn needs_review(text: &str, samples: usize) -> bool {
    let letters = text.chars().filter(|c| c.is_alphanumeric()).count();
    if letters == 0
        || (samples >= 5 * RATE && letters * RATE < samples)
        || text.contains(['%', '℃', '°', '�'])
        || text.chars().any(char::is_numeric)
    {
        return true;
    }

    let mut words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).peekable();
    let mut previous = "";
    let mut repeats = 0;
    while let Some(word) = words.next() {
        repeats = if word == previous { repeats + 1 } else { 1 };
        previous = word;
        if repeats >= 3
            || word.chars().filter(char::is_ascii_uppercase).count() >= 2
            || matches!(word, "ms" | "kg" | "km" | "kW" | "퍼센트" | "기가바이트" | "테라바이트")
            || spoken_count(word, words.peek().copied().unwrap_or_default())
        {
            return true;
        }
    }
    false
}

// Handle both spoken and joined forms such as “세 대”, “열두명” and “오전여덟시”.
fn spoken_count(word: &str, next: &str) -> bool {
    let word = word.strip_prefix("오전").or_else(|| word.strip_prefix("오후")).unwrap_or(word);
    let tens = ["열", "스물", "스무", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔"];
    let ones = ["한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉"];
    let tail = tens.iter().find_map(|n| word.strip_prefix(*n)).unwrap_or(word);
    let tail = ones.iter().find_map(|n| tail.strip_prefix(*n)).unwrap_or(tail);
    if tail == word || word.starts_with("한도") || word.starts_with("세대") {
        return false;
    }
    let unit = if tail.is_empty() { next } else { tail };
    if unit.starts_with("시대") || (word.starts_with('한') && unit.starts_with('일')) {
        return false;
    }
    [
        "시", "분", "초", "주", "달", "개월", "년", "명", "사람", "대", "건", "개", "번", "회",
        "원", "도", "배", "퍼센트", "기가", "메가", "테라",
    ]
    .iter()
    .any(|u| unit.starts_with(*u))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_only_explicit_signals() {
        for text in [
            "", "...", "복구에 15분 소요", "DB를 확인", "작업 세 대", "담당자 열두명",
            "오전여덟시에 재개", "한 시간 뒤", "서버 응답 ms 단위", "네 네 네", "온도 ℃",
        ] {
            assert!(needs_review(text, 2 * RATE), "{text}");
        }
        for text in [
            "오늘 한 일 공유", "한 시대의 끝", "한도를 확인합니다", "세대별 분석",
            "이견이 없으면 진행하겠습니다.", "Thank you for your help.",
        ] {
            assert!(!needs_review(text, 2 * RATE), "{text}");
        }
        assert!(needs_review("네", 5 * RATE));
        assert!(!needs_review("네", 2 * RATE));
    }
}
