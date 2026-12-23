use super::*;

fn generate(lines: &[&str], fields: Value) -> Value {
    let mut req = request("minutesDraft");
    req["holdTasks"] = true.into();
    req["lines"] = json!(lines);
    req["sourceRows"] = Value::Array(
        lines
            .iter()
            .enumerate()
            .map(|(i, line)| json!({"text":line,"start":i*10,"pending":false}))
            .collect(),
    );
    let mut data = json!({"when":"","attendees":[],"agenda":["운영 회의"],
        "discussion":[],"decisions":[],"tasks":[]});
    for (key, value) in fields.as_object().unwrap() {
        data[key] = value.clone();
    }
    dispatch(&req, &|_| {}, &|_, _| Ok(response(&data.to_string()))).unwrap()
}

fn deferred(lines: &[&str], field: &str, claim: &str) {
    let out = generate(lines, json!({(field):[claim]}));
    assert!(!out["minutes"].as_str().unwrap().contains(claim), "{out}");
    assert_eq!(out["reviewItems"][0]["text"], claim, "{out}");
}

#[test]
fn an_earlier_approval_does_not_survive_in_agenda_or_discussion() {
    let lines = ["운영 회의", "배포 승인합니다.", "배포 보류합니다."];
    for field in ["agenda", "discussion"] {
        let out = generate(
            &lines,
            json!({(field):["운영 회의","배포 승인합니다.","배포 보류합니다."]}),
        );
        let body = out["minutes"].as_str().unwrap();
        assert!(
            body.contains("배포 보류합니다.") && !body.contains("배포 승인합니다."),
            "{out}"
        );
        assert_eq!(out["reviewItems"][0]["text"], "배포 승인합니다.");
    }
}

#[test]
fn discussing_a_change_is_not_an_agreement() {
    let claim = "서버 교체를 만장일치로 합의했습니다.";
    let lines = ["운영 회의", "서버 교체 여부는 다음에 논의하죠."];
    deferred(&lines, "discussion", claim);
    let out = generate(&["운영 회의", claim], json!({"discussion":[claim]}));
    assert!(out["minutes"].as_str().unwrap().contains(claim), "{out}");
    assert!(out.get("reviewItems").is_none());
}

#[test]
fn approvals_preserve_prerequisites_and_withdrawals() {
    for field in ["decisions", "discussion"] {
        deferred(
            &["운영 회의", "보안팀 동의가 있어야 배포 승인합니다."],
            field,
            "배포 승인합니다.",
        );
        deferred(
            &[
                "운영 회의",
                "신규 배포를 승인했습니다.",
                "승인 건은 철회합니다.",
            ],
            field,
            "신규 배포를 승인했습니다.",
        );
    }
}

#[test]
fn changing_label_order_does_not_change_the_subject() {
    for (first, second, wrong, right) in [
        (
            "서버 비용은 20만원입니다.",
            "네트워크 비용은 30만원입니다.",
            "서버, 비용은 30만원입니다.",
            "서버, 비용은 20만원입니다.",
        ),
        (
            "서버 비용은 20만원입니다.",
            "네트워크 비용은 30만원입니다.",
            "서버,비용은 30만원입니다.",
            "서버,비용은 20만원입니다.",
        ),
        (
            "서버 교체는 보류했습니다.",
            "모니터 교체는 승인했습니다.",
            "승인 대상은 서버 교체입니다.",
            "승인 대상은 모니터 교체입니다.",
        ),
    ] {
        let out = generate(
            &["운영 회의", first, second],
            json!({"discussion":[wrong,right]}),
        );
        let body = out["minutes"].as_str().unwrap();
        assert!(body.contains(right) && !body.contains(wrong), "{out}");
        assert_eq!(out["reviewItems"][0]["text"], wrong, "{out}");
    }
}

#[test]
fn current_meeting_needs_positive_attendance_and_time_evidence() {
    let fields = json!({"when":"금요일","attendees":["민준"]});
    for (who, when) in [
        ("민준은 오늘 불참입니다.", "다음 회의는 금요일입니다."),
        (
            "지난 회의 참석자는 민준입니다.",
            "다음 회의 일시는 금요일입니다.",
        ),
        ("오늘 참석자는 김민준입니다.", "금요일까지 공유합니다."),
        ("불참자: 민준", "금요일까지 공유합니다."),
    ] {
        let out = generate(&["운영 회의", who, when], fields.clone());
        assert!(
            out["minutes"]
                .as_str()
                .unwrap()
                .contains("- 일시: 미기재\n- 참석자: 미기재"),
            "{out}"
        );
        assert_eq!(out["reviewItems"].as_array().unwrap().len(), 2);
    }
    let out = generate(
        &[
            "운영 회의",
            "오늘 참석자는 민준입니다.",
            "회의 일시는 금요일입니다.",
        ],
        fields,
    );
    assert!(
        out["minutes"]
            .as_str()
            .unwrap()
            .contains("- 일시: 금요일\n- 참석자: 민준"),
        "{out}"
    );
    assert!(out.get("reviewItems").is_none());
    let out = generate(
        &[
            "운영 회의",
            "회의 일시: 2026.12.23 오전 10시",
            "참석자: 민준, 수진",
        ],
        json!({"when":"2026.12.23 오전 10시","attendees":["민준","수진"]}),
    );
    assert!(
        out["minutes"]
            .as_str()
            .unwrap()
            .contains("- 일시: 2026.12.23 오전 10시\n- 참석자: 민준, 수진"),
        "{out}"
    );
    assert!(out.get("reviewItems").is_none());
}

#[test]
fn actor_in_a_relative_clause_is_not_the_sender() {
    let work = "자료를 전달하기로 했습니다.";
    let fields = json!({"tasks":[{"work":work,"owner":"민준","due":""}]});
    let out = generate(
        &["수진이 민준이 받을 자료를 전달하기로 했습니다."],
        fields.clone(),
    );
    assert_eq!(
        out["taskCandidates"],
        json!([format!("{work} 〔원문 대조 필요〕 | 미기재 | 미기재")])
    );
    let out = generate(&["민준이 수진에게 자료를 전달하기로 했습니다."], fields);
    assert_eq!(
        out["taskCandidates"],
        json!([format!("{work} 〔근거 00:00:00〕 | 민준 | 미기재")])
    );
}
