// The same local rules drive both explicit redaction and the outbound guard.
use super::Res;
use regex::Regex;
use std::sync::LazyLock;

static SENSITIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?ix)",
        r"(?:\\?-){5}BEGIN\x20(?:[A-Z0-9\x20]+\x20)?PRIVATE\x20KEY(?:\\?-){5}(?s:.*?)(?:(?:\\?-){5}END\x20(?:[A-Z0-9\x20]+\x20)?PRIVATE\x20KEY(?:\\?-){5}|\z)",
        r"|(?:[\x22\x27]?authorization[\x22\x27]?\s*[:=]\s*[\x22\x27]?(?:bearer|basic)|bearer)\s+\S+",
        r"|[\x22\x27]?(?:[A-Z0-9_]+_)?(?:api[_-]?key|access[_-]?token|password|token|authorization|x-n8n-api-key|x-dueting-key|비밀번호|인증번호)[\x22\x27]?\s*[:=]\s*",
        r#"(?: "(?:\\.|[^"\\])*" | '(?:\\.|[^'\\])*' | \S+ )"#,
        r"|(?:sk-|ghp_|github_pat_)[a-z0-9_-]{16,}",
        r"|(?:\+82[-.\\\s]*1[016789]|01[016789])[-.\\\s]*[0-9]{3,4}[-.\\\s]*[0-9]{4}",
        r"|[0-9]{6}-[1-8][0-9]{6}",
        r"|주민(?:등록)?(?:\s*번호)?(?:는|은)?\s*[:=]?\s*[0-9]{6}[-\\\s]*[1-8][0-9]{6}",
        r"|(?:계좌|고객|회원|카드)\s*(?:번호|ID|아이디)?(?:는|은|가|이)?\s*[:=]?\s*[0-9](?:[-\\\s]*[0-9]){6,20}",
        r"|[0-9]{2,6}-[0-9]{2,6}-[0-9]{5,8}(?:-[0-9]{1,5})?",
        r"|[0-9]{4}[-\\\s]*[0-9]{4}[-\\\s]*[0-9]{4}[-\\\s]*[0-9]{3,4}",
    )).unwrap()
});

pub(super) fn check_outbound(text: &str) -> Res<()> {
    if SENSITIVE.is_match(text)
        || (text.contains('〔') && SENSITIVE.is_match(&dueting_ai::revision_text(text)))
    {
        Err("개인정보 또는 인증 정보로 보이는 내용이 있습니다. 전송하지 않았습니다. 해당 문장이나 게시 본문에서 민감정보 가리기를 사용하고 다시 확인하세요.".into())
    } else {
        Ok(())
    }
}

pub(super) fn redact(text: &str) -> String {
    let masked = SENSITIVE.replace_all(text, "〈가림〉");
    // Removing a local timestamp can join the two halves of a number.
    if masked.contains('〔') {
        let plain = dueting_ai::revision_text(&masked);
        if SENSITIVE.is_match(&plain) {
            return SENSITIVE.replace_all(&plain, "〈가림〉").into_owned();
        }
    }
    masked.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn block_and_redact_use_the_same_boundaries() {
        for value in [
            "010-0000-0000",
            "+82 10 0000 0000",
            "계좌번호 123-45-67890",
            "카드 0000 0000 0000 0000",
            "고객ID 12345678",
            "Authorization: Bearer example",
            "Authorization: Basic TESTDUMMYHEADER",
            r#""password":"dummy secret""#,
            r#""api_key": "dummy key""#,
            "계좌번호는 1234567890",
            "010-0000-\n0000",
            "010-0000-〔근거 00:01:02〕0000",
            "010-0000\\-〔근거 00:01:02〕0000",
            "010-0000\\-\n0000",
            "주민등록번호 9002022234567",
            r"\-\-\-\-\-BEGIN PRIVATE KEY\-\-\-\-\-
sample
\-\-\-\-\-END PRIVATE KEY\-\-\-\-\-",
            "api_key=test-auth-value",
            "비밀번호: 임시예시",
            "-----BEGIN PRIVATE KEY-----\nexample\n-----END PRIVATE KEY-----",
        ] {
            let input = format!("검토 {value} 보류");
            assert!(check_outbound(&input).is_err(), "{value}");
            assert_eq!(redact(&input), "검토 〈가림〉 보류");
            check_outbound(&redact(&input)).unwrap();
        }
        assert_eq!(redact("보류 〔근거 00:01:02〕"), "보류 〔근거 00:01:02〕");
        for safe in [
            "2026-12-22까지 3천만 원",
            "입금 2만원, 출금 1만원",
            "3.5%p 조정",
            "Basic 요금제",
            "10.20.30.40",
        ] {
            check_outbound(safe).unwrap();
        }
    }
}
