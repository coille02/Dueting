use super::*;

fn empty() -> Value {
    json!({"when":"","attendees":[],"agenda":[],"discussion":[],"decisions":[],"tasks":[]})
}

fn transcript(lines: &[&str]) -> Value {
    let mut req = request("minutesDraft");
    req["lines"] = json!(lines);
    req["sourceRows"] = Value::Array(
        lines
            .iter()
            .enumerate()
            .map(|(i, line)| json!({"text":line, "start":i*10,"pending":false}))
            .collect(),
    );
    req
}

#[test]
fn any_valid_section_survives_empty_neighbours_with_a_review_notice() {
    let long = format!("운영 회의 {}", "가".repeat(11990));
    let intro = "반갑습니다. ".repeat(1714);
    for lines in [[long.as_str(), "마칩니다"], [&intro, "운영 회의"]] {
        let req = transcript(&lines);
        let calls = Cell::new(0);
        let result = dispatch(&req, &|_| {}, &|_, payload| {
            calls.set(calls.get() + 1);
            let mut doc = empty();
            if submitted(payload)["source"]
                .as_str()
                .unwrap()
                .contains("운영 회의")
            {
                doc["agenda"] = json!(["운영 회의"]);
            }
            Ok(response(&doc.to_string()))
        })
        .unwrap();
        assert_eq!(calls.get(), 2);
        assert!(result["minutes"].as_str().unwrap().contains("운영 회의"));
        let review = result["reviewItems"].as_array().unwrap();
        assert_eq!(review.len(), 1);
        assert!(review[0]["reason"].as_str().unwrap().contains("1개 구간"));
    }
}

#[test]
fn empty_only_or_malformed_tail_cannot_replace_a_draft() {
    let req = transcript(&[&"가".repeat(11996), "마칩니다"]);
    assert!(dispatch(&req, &|_| {}, &|_, _| Ok(response(&empty().to_string()))).is_err());
    let mut good = empty();
    good["agenda"] = json!(["가"]);
    for bad in [
        json!({}),
        json!({"when":"","attendees":[],"agenda":[],"discussion":[],"decisions":[],"tasks":null}),
    ] {
        assert!(dispatch(&req, &|_| {}, &|_, payload| {
            let doc = if submitted(payload)["source"] == "마칩니다" {
                &bad
            } else {
                &good
            };
            Ok(response(&doc.to_string()))
        })
        .is_err());
    }
}

#[test]
fn one_open_question_even_if_proposed_as_a_decision() {
    let question = "운영 인원을 늘리는 건 어떨까요?";
    let req = transcript(&[question]);
    let mut doc = empty();
    doc["discussion"] = json!([question]);
    doc["decisions"] = json!([question]);
    let out = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
    let text = out["minutes"].as_str().unwrap();
    assert!(text.contains("## 미결 사항\n- 운영 인원을 늘리는 건 어떨까요? 〔근거 00:00:00〕"));
    assert_eq!(text.matches(question).count(), 1);
}

#[test]
fn review_excerpt_preserves_the_disputed_amount_within_the_save_limit() {
    let req = transcript(&["운영 회의", "서버 비용은 20만원입니다."]);
    for (left, right) in [(0, 0), (0, 300), (400, 400), (450, 0)] {
        let text = format!(
            "{} 서버 비용 30만원 {}",
            "가".repeat(left),
            "나".repeat(right)
        );
        let mut doc = empty();
        doc["agenda"] = json!(["운영 회의"]);
        doc["discussion"] = json!([text]);
        let out = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
        let excerpt = out["reviewItems"][0]["text"].as_str().unwrap();
        assert!(excerpt.contains("서버 비용 30만원"));
        assert!(excerpt.chars().count() <= 200);
        assert_eq!(excerpt.starts_with('…'), left > 0);
        assert_eq!(excerpt.ends_with('…'), right > 0);
        assert!(!out["minutes"].as_str().unwrap().contains("30만원"));
    }
}

#[test]
fn a_followup_question_or_progress_report_does_not_retract_the_meeting_topic() {
    for later in [
        "운영 인원을 늘리는 건 어떨까요?",
        "운영 현황을 점검하고 변경 기록을 공유합니다.",
    ] {
        let req = transcript(&["운영 회의", later]);
        let mut doc = empty();
        doc["agenda"] = json!(["운영 회의"]);
        let out = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
        assert!(out["minutes"].as_str().unwrap().contains("운영 회의"));
        assert!(out.get("reviewItems").is_none());
    }
}

#[test]
fn missing_final_decisions_and_promises_link_to_their_own_rows() {
    let lines = [
        "운영 회의",
        "보관 기간 연장을 승인했습니다.",
        "수진이 지호에게 자료를 전달하기로 했습니다.",
        "마칩니다.",
    ];
    let mut doc = empty();
    doc["agenda"] = json!(["운영 회의"]);
    let mut req = transcript(&lines);
    req["holdTasks"] = true.into();
    let run =
        |doc: &Value| dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
    let missing = run(&doc);
    let items = missing["reviewItems"].as_array().expect("누락 발언 검토");
    assert_eq!(items.len(), 2, "{missing}");
    assert_eq!(items[0]["rows"], json!([1]));
    assert_eq!(items[1]["rows"], json!([2]));
    assert!(!missing["minutes"].as_str().unwrap().contains("승인"));
    doc["decisions"] = json!([lines[1]]);
    doc["tasks"] = json!([{"work":"자료를 전달하기로 했습니다.","owner":"수진","due":""}]);
    let full = run(&doc);
    assert!(full.get("reviewItems").is_none(), "{full}");
    assert_eq!(full["taskCandidates"].as_array().unwrap().len(), 1);
}

#[test]
fn one_cited_statement_does_not_hide_a_different_promise_in_the_same_row() {
    let mut req = transcript(&[
        "인프라",
        "결제 예산을 승인했습니다. 지호가 자료를 공유하기로 했습니다.",
    ]);
    req["holdTasks"] = true.into();
    let mut doc = empty();
    doc["decisions"] = json!(["결제 예산을 승인했습니다."]);
    let out = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
    assert_eq!(out["reviewItems"][0]["rows"], json!([1]), "{out}");
    assert!(out["reviewItems"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("후속 작업"));
}

#[test]
fn a_withdrawn_approval_is_not_an_omission_when_final_hold_is_visible() {
    let mut req = transcript(&[
        "운영 회의",
        "서버 증설비 300만 원을 승인했습니다.",
        "방금 서버 증설 승인은 철회하고 보류합니다.",
    ]);
    req["holdTasks"] = true.into();
    let mut doc = empty();
    doc["agenda"] = json!(["운영 회의"]);
    let out = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
    assert!(
        out["minutes"].as_str().unwrap().contains("보류합니다"),
        "{out}"
    );
    assert!(out.get("reviewItems").is_none(), "{out}");
}
