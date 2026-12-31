//! A deterministic second-pass policy. The decoder returns text, not confidence scores.
use super::segments::RATE;

const LONG_SPAN: usize = 12 * RATE;

// A language change can leave fluent but incomplete text from both models.
// Below 13 letters per 4 s in a long span, request playback, never a score.
pub(super) fn sparse(text: &str, samples: usize) -> bool {
    if samples < 5 * RATE {
        return false;
    }
    let letters = text.chars().filter(|c| c.is_alphanumeric()).count();
    letters > 0 && if samples >= LONG_SPAN {
        letters * RATE * 4 < samples * 13
    } else {
        letters * RATE < samples
    }
}

pub(super) fn reason(text: &str, samples: usize) -> Option<&'static str> {
    if !text.chars().any(char::is_alphanumeric) {
        return Some("noSpeech");
    }
    if sparse(text, samples) || text.contains('�') {
        return Some("sparse");
    }
    let mut compact: String = text.split_whitespace().collect();
    compact.make_ascii_lowercase();
    let has = |cues: &[&str]| cues.iter().any(|s| compact.contains(s));
    if has(&[
        "참석", "불참", "담당자", "코치", "플랫폼실", "플랫폼팀", "인프라팀",
        "승인", "거절", "반려", "보류", "취소", "철회", "불가", "금지", "허용", "차단",
        "삭제", "폐기", "중단", "중지", "복원", "종료하겠", "종료하기로",
        "제외합", "제외하", "미룹", "미루겠", "정정합", "롤백", "재배포", "재시작", "재기동",
        "재시동", "재실행", "재설치", "가결", "확정", "미완료", "미적용", "않았", "않습", "아닙", "아니었",
        "지않", "지못", "안했", "안합", "안됩", "안돼", "지마세요", "할수없", "부결", "미배포", "불일치",
    ]) || (has(&["제작", "재작"]) && has(&[
        "서비스", "서버", "노드", "프로세스", "데몬", "인스턴스", "파드", "클러스터",
        "업그레이드", "업데이트", "배포", "패치", "점검",
    ])) || (has(&["차주", "다음주", "이번주", "내주"]) && has(&["테스트", "발급", "전달", "배포", "보고"]))
        || (has(&["서비스", "서버", "노드", "배포", "패치", "업그레이드", "인스턴스", "파드",
                 "데몬", "프로세스", "클러스터", "db", "데이터베이스"])
            && has(&["완료", "복구", "종료", "기동", "가동", "예정"]))
    {
        return Some("action");
    }
    if text.contains(['%', '℃', '°']) || has(&[
        "대당", "건당", "개당", "단가", "퍼센트", "프로포인트", "베이시스포인트",
        "기가비트", "테라바이트", "기가바이트", "메가바이트",
    ]) {
        return Some("number");
    }
    let presentation = has(&["그림", "화면", "슬라이드", "페이지", "설명", "기본구조", "대시보드", "예제"]);
    let overview = (samples >= LONG_SPAN
        || (presentation && samples >= 5 * RATE && compact.chars().count() >= 18))
        && !has(&[
            "?", "？", "견적", "기한", "담당", "납부", "수수료", "계약", "까지", "변경", "요청",
            "결정", "배포", "발급", "조치", "비용", "마감", "금액", "약속", "예정", "전달",
            "차주", "내주", "이번주", "다음주", "보고하", "테스트", "검토", "증설", "장애", "복구",
        ]);
    let mut term = has(&[
        "케이와이씨", "에이엠엘", "에프디에스", "알비에이씨", "에이피아이",
        "오픈써치", "그로파너", "오픈search", "open서치",
    ]) || (has(&["피지", "피쥐"]) && has(&["가맹점", "정산", "매입", "대행"]))
        || (has(&["세프", "쎄프"]) && has(&["스토리지", "클러스터", "디스크", "오브젝트", "오에스디", "osd"]))
        || (has(&["카프카", "kafka"]) && has(&[
            "컨슈머", "프로듀서", "브로커", "파티션", "토픽", "consumer", "producer", "broker", "partition", "topic",
        ]))
        || (!overview && has(&["grafana", "kubernetes", "opensearch", "openstack", "prometheus"]))
        || ["오픈서치", "오픈스택", "그라파나", "쿠버네티스", "프로메테우스"]
            .iter().any(|name| compact.contains(name) && !(overview && text.contains(name)));
    let mut words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).peekable();
    let mut previous = "";
    let mut repeats = 0;
    while let Some(word) = words.next() {
        let next = words.peek().copied().unwrap_or_default();
        repeats = if word == previous { repeats + 1 } else { 1 };
        if repeats >= 3 {
            return Some("repeat");
        }
        if (word.len() >= 2 && word.chars().all(|c| c.is_ascii_alphabetic())
            && next.starts_with(['팀', '실', '님']))
            || (word == "수" && next.starts_with("없"))
        {
            return Some("action");
        }
        if (word.chars().any(char::is_numeric) && !(overview && page_ref(previous, word)))
            || matches!(word, "ms" | "kg" | "km" | "kW")
            || word.rsplit_once("bps").is_some_and(|(_, s)| counter_ending(s))
            || (spoken_count(previous, word, next)
                && !(overview && aside(word, next, words.clone().nth(1).unwrap_or_default())))
        {
            return Some("number");
        }
        term |= (word.chars().filter(char::is_ascii_uppercase).count() >= 2 || technical_pronunciation(word))
            && !(overview && familiar_term(word));
        previous = word;
    }
    term.then_some("term")
}

fn familiar_term(word: &str) -> bool {
    ["DB", "API", "HTTP", "HTTPS", "UI", "URL", "SQL", "JSON", "PDF", "OpenSearch", "OpenStack",
        "CPU", "GPU", "DNS", "IDC", "OS", "IP", "TCP", "UDP", "SSD", "HDD", "OSD",
        "오픈서치", "오픈스택", "그라파나", "쿠버네티스", "프로메테우스"]
        .iter()
        .any(|term| word.strip_prefix(*term)
            .is_some_and(|s| counter_ending(s) || matches!(s, "와" | "과" | "에서의" | "에도")))
}

fn page_ref(previous: &str, word: &str) -> bool {
    let suffix = word.trim_start_matches(|c: char| c.is_ascii_digit());
    if !(1..=3).contains(&(word.len() - suffix.len())) {
        return false;
    }
    ["페이지", "쪽", "번째"].iter().any(|s| suffix.strip_prefix(*s)
        .is_some_and(|tail| counter_ending(tail) || matches!(tail, "에도" | "에서부터")))
        || (matches!(previous, "그림" | "슬라이드" | "페이지" | "도표")
            && matches!(suffix, "에서" | "에" | "의" | "에도" | "번" | "번의"))
}

fn aside(word: &str, next: &str, after: &str) -> bool {
    let look = |s: &str| s.starts_with("보겠") || s.starts_with("살펴보")
        || s.starts_with("설명드") || s.starts_with("말씀드") || s.starts_with("보도록");
    (word == "한" && next == "번" && look(after))
        || (word == "한번" && look(next))
        || next == "번째" || word.ends_with("번째")
        || (word == "한" && ["개발", "도메인", "개념", "시스템", "명령", "주제"]
            .iter().any(|prefix| next.starts_with(prefix)))
}

// Match the initial consonants of long, distinctive technical names.
// Ignore vowels, final consonants and trailing particles, but never infer
// an English spelling from this cue. Short ambiguous names need context.
fn technical_pronunciation(word: &str) -> bool {
    const INITIALS: [char; 19] = [
        'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ',
        'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ',
    ];
    if word.len() < 4 * '가'.len_utf8() || word.starts_with("그러") {
        return false;
    }
    let initials: String = word
        .chars()
        .take(6)
        .take_while(|c| ('가'..='힣').contains(c))
        .map(|c| INITIALS[(c as usize - '가' as usize) / (21 * 28)])
        .collect();
    [
        "ㅋㅂㄴㅌ", "ㅋㅂㄴㅅ", // Kubernetes
        "ㅍㄹㅁㅌㅇㅅ", "ㅍㄹㅁㅅㅇㅅ", "ㅍㄹㅁㅅㅇㅇ", // Prometheus
        "ㄱㄹㅍㄴ", "ㄱㄹㅎㄴ", // Grafana
        "ㅇㅍㅅㅊ", "ㅇㅍㅆㅊ", "ㅇㅍㅅㅋ", "ㅇㅍㅅㅌ", // OpenSearch / OpenStack
        "ㅇㄹㅅㅌ", "ㅇㄱㄹㅅ", // Elastic / Ingress
    ]
    .iter()
    .any(|term| initials.starts_with(*term))
}

fn counter_ending(s: &str) -> bool {
    let particle = ["입니다", "이에요", "예요", "인가요", "였어요"]
        .iter().find_map(|end| s.strip_suffix(*end)).unwrap_or(s);
    matches!(particle, "" | "의" | "에" | "을" | "를" | "이" | "가" | "은" | "는" | "에서"
        | "으로" | "로" | "까지" | "부터" | "씩" | "만")
}

// Handle both spoken and joined forms such as “세 대”, “열두명” and “오전여덟시”.
fn spoken_count(previous: &str, word: &str, next: &str) -> bool {
    let after_period = word.strip_prefix("오전").or_else(|| word.strip_prefix("오후"));
    let word = after_period.unwrap_or(word);
    let tail = word.trim_start_matches(|c| "영공일이삼사오육칠팔구십백천만억조점".contains(c));
    if tail != word {
        let number = &word[..word.len() - tail.len()];
        let unit = if tail.is_empty() { next } else { tail };
        // 일, 이 and 만 can all be digits. Parse the day before consuming its particle.
        let day = |n: &str, s: &str| !n.is_empty() && n.chars().all(|c| "일이삼사오육칠팔구십".contains(c))
            && (n.len() > '이'.len_utf8() || !matches!(s, "이" | "을")) && counter_ending(s);
        // A single syllable joined to a counter also matches everyday
        // words such as 이건, 사건 and 사원. Require stronger evidence.
        let grouped = tail.is_empty() || number.len() > '이'.len_utf8();
        let hour = unit.strip_prefix('시').is_some_and(|suffix| {
            let minutes = if suffix.is_empty() { next } else { suffix };
            let rest = minutes.trim_start_matches(|c| "영공일이삼사오육칠팔구십".contains(c));
            let explicit = grouped || !matches!(number, "공" | "일") || after_period.is_some()
                || matches!(previous, "오전" | "오후") || matches!(suffix, "까지" | "부터");
            (explicit && counter_ending(suffix))
                || minutes.strip_prefix('반').is_some_and(counter_ending)
                || (rest != minutes && rest.strip_prefix('분').is_some_and(counter_ending))
        });
        if ["달러", "개월", "시간", "기가", "메가", "테라"]
            .iter()
            .any(|u| unit.starts_with(*u))
            || unit.strip_prefix("프로").is_some_and(counter_ending)
            || word.rsplit_once('일').is_some_and(|(n, s)| day(n, s))
            || unit.strip_prefix('일').is_some_and(|s| day(number, s))
            || hour
            || (grouped && ["원", "건", "명", "대", "분", "초", "년", "월"]
                .iter().any(|u| unit.strip_prefix(*u).is_some_and(counter_ending)))
        {
            return true;
        }
    }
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
    unit.strip_prefix("프로").is_some_and(counter_ending) || [
        "시", "분", "초", "주", "달", "개월", "년", "명", "사람", "대", "건", "개", "번", "회",
        "원", "도", "배", "퍼센트", "기가", "메가", "테라",
    ]
    .iter()
    .any(|u| unit.starts_with(*u))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn needs_review(text: &str, samples: usize) -> bool {
        reason(text, samples).is_some()
    }

    #[test]
    fn routine_explanations_do_not_request_extra_decoding() {
        for text in [
            "왼쪽은 오픈서치에서 로그를 조회하는 화면이고 오른쪽은 그라파나 대시보드입니다.",
            "다음으로 CPU와 GPU의 기본 구조를 한 번 설명드리겠습니다.",
            "이 그림은 쿠버네티스의 내부 구조와 DNS 조회 과정을 간단하게 표현한 것입니다.",
            "지금 보이는 건 슬라이드 3의 API 연결 화면입니다.",
            "다음은 한 개발자가 한 도메인에서 사용할 수 있는 도구에 대한 설명입니다.",
            "먼저 화면에 나온 예제를 한 번 살펴보도록 하겠습니다.",
        ] {
            assert!(!needs_review(text, 7 * RATE), "{text}");
        }
    }

    #[test]
    fn operations_and_numbers_still_win_in_technical_explanations() {
        let context = "이 화면에는 쿠버네티스의 기본 구성과 API 연결 흐름을 나타내는 그림이 있습니다.";
        for text in [
            "정기 점검 전까지 데몬은 제작해 둔 상태입니다.",
            "선행 작업으로 프로세스를 재작했습니다.",
            "노드는 재기동했고 실제 배포는 아직 하지 않았습니다.",
            "차주에 테스트를 진행하겠습니다.",
            "업그레이드 이후 복구 작업을 하겠습니다.",
            "주문 시스템에 한 대씩 더 붙일 겁니다.",
            "방금 본 화면과 달리 GPU는 열두 개가 필요합니다.",
            "그로파너에서 봤던 내용입니다.",
            "이건 쿠버네티즈의 기본 구성입니다.",
            "스토리지 한 개당 가격입니다.",
            "화면 3페이지에 적힌 운영 비용은 4천만원입니다.",
            "서비스를 한 번 중지한 뒤 다시 가동합니다.",
            "시스템 재시작은 일단 하지 마세요.",
            "차주까지 발급 후 전달하겠습니다.",
            "작업을 확정했습니다.",
            "오픈서치 재설치를 진행합니다.",
            "노드를 삭제하겠습니다.",
            "한 대만 올립니다.",
            "장비를 열두 대 확보합니다.",
            "대당 단가를 확인했습니다.",
        ] {
            assert!(needs_review(&format!("{context} {text}"), 12 * RATE), "{text}");
        }
    }

    #[test]
    fn fluent_overviews_need_more_than_a_slide_number_or_familiar_acronym() {
        for text in [
            "처음 소개드릴 내용은 기존 DB 조회 방식을 나타내는 그림입니다. 전체 흐름을 먼저 보시면 됩니다.",
            "다음으로 넘어갈게요. 슬라이드 4에 간단하게 API 연결과 조회 과정을 그림으로 그려 두었습니다.",
            "화면 오른쪽은 Grafana 대시보드입니다. 왼쪽 축부터 차례대로 이어서 말씀드리겠습니다.",
            "자료 12페이지에 보이는 첫 번째 항목입니다. 오늘 오전에 작성한 내용을 다 같이 한 번 보겠습니다.",
        ] {
            assert!(!needs_review(text, 12 * RATE), "{text}");
        }
        let header = "다 같이 자료 2페이지를 참고해 주세요. 이번 회의에서 공유할 중요한 내용이 몇 가지 더 남아 있습니다.";
        assert!(!needs_review(header, 12 * RATE));
        for risk in [
            "서버를 재시작", "검색 서비스 제작", "백업은 하지 않기로 결정했습니다",
            "다음 주까지 QA 팀에 전달", "6월 이후 제작", "서버 세 대당", "월 3,000만원",
            "수수료 한 번만 납부", "CPU 85%", "대기 4분", "수진은 불참", "그로파너",
            "명단을 6/8에 전달", "버전 3.5", "자료 12건", "14~16개", "기존안 보류",
        ] {
            let text = format!("{header} {risk}");
            assert!(needs_review(&text, 12 * RATE), "{risk}");
        }
    }

    #[test]
    fn quantities_and_units_stay_reviewable_across_word_boundaries() {
        for text in [
            "마감은 이십오 일이 맞습니다", "마감은 이십오일이 맞습니다",
            "이십오 일만 가능합니다", "이십오일만 가능합니다", "이십오일부터입니다",
            "수수료는 두 프로", "수수료 일 프로였어요", "수수료 영점 일 프로포인트 인상",
            "대역폭 일지 bps로 제한", "대역폭 일지bps", "오픈 스택에 배포",
            "오전 열 시까지", "오전 십 시까지", "오전 십시까지",
            "오전 일시", "오후일시", "일시 오분", "공시삼십분", "공시 기준 2건",
        ] {
            assert!(needs_review(text, 2 * RATE), "{text}");
        }
        for text in [
            "만일 비가 오면 일정을 바꿉시다", "만일의 사태에 대비합시다",
            "오일을 교체합니다", "실수 없도록 확인합시다", "두 프로그램을 종료",
            "삼일절 기념", "이 일을 내일 하겠습니다",
            "공시 기준", "공시가 늦어집니다", "공시 분석", "업무 일시 및 장소", "일시 정지",
        ] {
            assert!(!needs_review(text, 2 * RATE), "{text}");
        }
    }

    #[test]
    fn technical_and_decision_cues_include_pronunciation_variants() {
        for text in [
            "큐버네티즈로 운영합니다", "프로매시어스로 봅니다", "그로파너를 봐요",
            "오픈써치", "오픈서치로 변환", "세프 클러스터", "피지 정산 기준",
            "고객 케이 와이 씨", "거래 승인 여부", "배포하지 않았습니다", "접근을 차단",
            "삼십만원을 이체", "십오 분 후", "일 기가로 제한", "영점 일 퍼센트입니다",
            "마감은 이십오일까지", "마감은 이십오일이에요", "기간은 삼십일입니다", "삼십만 원씩 이체",
            "수수료 영점 일 프로", "수수료 영점일프로입니다", "대역폭 일지 bps",
            "오픈 서치로 조회", "그라 파나에서 확인", "Grafana에서 확인", "Kubernetes에서 확인",
            "거래를 중단하지 마세요", "서버를 배포할 수 없습니다",
        ] {
            assert!(needs_review(text, 2 * RATE), "{text}");
        }
        for text in [
            "피지 여행", "세프가 요리합니다", "이번 주 안건입니다",
            "오늘은 구름이 많습니다", "기존 계획 대신 논의합니다",
            "이건 이대로 두겠습니다", "그러하니 원래대로 합시다", "사원 교육을 진행합니다",
            "이 프로젝트 일정 확인", "이 프로그램을 확인", "오늘 일을 마쳤어요",
            "이런 상태라면 다시 확인하자", "그런 하나의 사례", "일일이 설명합니다",
        ] {
            assert!(!needs_review(text, 2 * RATE), "{text}");
        }
    }

    #[test]
    fn operational_changes_still_need_review_during_a_presentation() {
        for text in [
            "이 화면에서 운영 중인 쿠버네티스 클러스터를 삭제하겠습니다.",
            "화면을 확인한 뒤 운영 DB를 삭제하겠습니다.",
            "이 화면의 결제 데몬과 프로세스를 모두 중지하겠습니다.",
            "이 화면에서 운영 중인 쿠버네티스 클러스터를 중지하겠습니다.",
        ] {
            assert_eq!(reason(text, 7 * RATE), Some("action"), "{text}");
        }
    }

    #[test]
    fn rescheduling_and_infrastructure_require_specific_evidence() {
        for text in [
            "아니요 다음 주로 미룹시다", "환불 처리는 다음 영업일로 미룹니다",
            "금감원 보고 대상에서 제외합니다", "롤백하고 재배포하겠습니다",
            "카프카 컨슈머 랙이 늘었습니다", "Kafka 브로커를 확인해 주세요",
            "세프 오에스디를 점검합니다", "쎄프 osd 관련",
        ] {
            assert!(needs_review(text, 4 * RATE), "{text}");
        }
        for text in [
            "카프카의 소설을 읽어 봤어요", "여기 책은 카프카 작품입니다", "세프의 레시피",
            "다음 주에 봅시다", "거래 건은 그대로 진행할게요", "보고 대상 자료입니다",
        ] {
            assert!(!needs_review(text, 4 * RATE), "{text}");
        }
    }

    #[test]
    fn sparse_segments_are_checked_without_treating_length_as_confidence() {
        let fluent = "가".repeat(63);
        assert!(!needs_review(&fluent, 10 * RATE));
        assert!(needs_review(&fluent, 20 * RATE + RATE / 25));
        assert!(!needs_review(&"가".repeat(65), 20 * RATE));
        assert!(needs_review(&"가".repeat(64), 20 * RATE));
        assert!(!needs_review(&"가".repeat(20), 12 * RATE - 1));
        assert!(needs_review(&"가".repeat(20), 12 * RATE));
    }

    #[test]
    fn balanced_rechecks_rosters_roles_and_platform_teams() {
        for text in ["수진과 민준은 참석했습니다", "지호는 불참입니다", "인프라플랫폼실에서 진행", "ax 코치와 논의", "담당자는 예진입니다", "ops 팀에서 맡았어요"] {
            assert!(needs_review(text, 2 * RATE), "{text}");
        }
        for text in ["같이 점심 먹어요", "바로 검토할게요", "플랫폼을 둘러보았습니다"] {
            assert!(!needs_review(text, 2 * RATE), "{text}");
        }
    }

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
