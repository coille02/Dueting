use super::*;

fn local_draft() -> Value {
    let filler = "운영 회의에서 자료의 배경과 검토 순서를 설명합니다. ".repeat(3);
    let mut rows: Vec<_> = (0..226)
        .map(|i| json!({"start":i*16,"text":filler,"pending":false}))
        .collect();
    for (i, start, line) in [
        (12, 193, "지난 회의에는 지원팀이 참석했습니다. 기본 환경을 먼저 구축해 주세요."),
        (34, 559, "금요일에 점검할 예정입니다. 절차를 정리하고 있습니다."),
        (39, 633, "그 부분은 따로 공유하겠습니다."),
        (41, 670, "발급팀이 인증서 발급 후 운영팀에 전달하겠습니다. 운영팀이 차주까지 연동 테스트를 진행하기로 했습니다."),
        (78, 1262, "작업을 확인해 주세요."),
        (127, 2041, "당시 계약 기간을 확정했습니다."),
        (140, 2248, "어제 구성을 완료했습니다. 임시 가동 중이며 백업은 대기 중입니다."),
        (160, 2571, "중간 기록을 확인하고 다음 설명으로 넘어갑니다."),
        (169, 2709, "장비 32대 교체를 재검토하자고 제안했습니다."),
        (202, 3246, "승인 전에는 작업하지 마세요. 다음 달 이후 진행할 예정입니다."),
        (203, 3254, "서버를 제작해 두었습니다."),
        (205, 3289, "진행 상황은 별도로 보고드리겠습니다."),
    ] {
        rows[i] = json!({"start":start,"text":line,"pending":false});
    }
    rows[78]["meaningCheck"] = true.into();
    let mut req = request("minutesDraft");
    req["holdTasks"] = true.into();
    req["lines"] = rows.iter().map(|r| r["text"].clone()).collect();
    req["sourceRows"] = json!(rows);
    let calls = Cell::new(0);
    let out = dispatch(&req, &|_| {}, &|_, payload| {
        calls.set(calls.get() + 1);
        let input = submitted(payload);
        let part = input["source"].as_str().unwrap();
        assert!(!part.contains("제작") && !part.contains("작업을 확인해 주세요"));
        let mut doc = json!({"when":"","attendees":[],"agenda":["운영 회의"],
            "discussion":[],"decisions":[],"tasks":[]});
        if part.contains("기본 환경") {
            doc["discussion"] = json!([
                "기본 환경을 먼저 구축해 주세요.",
                "금요일에 점검할 예정입니다.",
                "절차를 정리하고 있습니다."
            ]);
        }
        if part.contains("중간 기록") {
            doc["discussion"] = json!([
                "어제 구성을 완료했습니다.",
                "임시 가동 중이며 백업은 대기 중입니다.",
                "장비 32대 교체를 재검토하자고 제안했습니다.",
                "승인 전에는 작업하지 마세요.",
                "다음 달 이후 진행할 예정입니다."
            ]);
        }
        Ok(response(&doc.to_string()))
    })
    .unwrap();
    assert_eq!(calls.get(), 2);
    out
}

#[test]
fn fixed_twelve_facts_survive_two_chunks_without_inventing_a_decision() {
    let out = local_draft();
    let text = out["minutes"].as_str().unwrap();
    let (before, publish) = text.split_once("## 후속 작업\n").unwrap();
    let (body, local) = before.split_once("## 후속 작업 (확인 필요)\n").unwrap();
    let warnings = out["reviewItems"].as_array().unwrap();
    let by_row = |index: usize| {
        warnings
            .iter()
            .filter(|w| w["rows"] == json!([index]))
            .count()
    };
    assert!(
        body.contains("- 참석자: 미기재") && body.contains("지난 회의에는 지원팀이 참석했습니다"),
        "{out}"
    );
    assert!(body.contains("기본 환경을 먼저 구축해 주세요"), "{out}");
    assert!(
        body.contains("금요일에 점검할 예정") && body.ends_with("## 결정 사항\n\n"),
        "{out}"
    );
    assert!(body.contains("절차를 정리하고 있습니다"), "{out}");
    assert!(
        local.contains("전달하겠습니다 〔근거 00:11:10〕 | 발급팀 | 미기재"),
        "{out}"
    );
    assert!(
        publish.contains("연동 테스트를 진행하기로 했습니다 〔근거 00:11:10〕 | 운영팀 | 차주"),
        "{out}"
    );
    assert!(body.contains("어제 구성을 완료했습니다"), "{out}");
    assert!(
        body.contains("임시 가동 중이며 백업은 대기 중입니다"),
        "{out}"
    );
    assert!(
        body.contains("32대 교체를 재검토하자고 제안") && !publish.contains("교체"),
        "{out}"
    );
    assert!(
        body.contains("승인 전에는 작업하지 마세요") && body.contains("다음 달 이후 진행할 예정"),
        "{out}"
    );
    assert!(!text.contains("제작") && by_row(203) == 1, "{out}");
    assert!(
        local.contains("보고드리겠습니다 〔근거 00:54:49〕") && !publish.contains("보고"),
        "{out}"
    );
    assert_eq!((by_row(39), by_row(127), by_row(78)), (0, 0, 1), "{out}");
    assert!(
        warnings.len() + out["taskCandidates"].as_array().unwrap().len() <= 10,
        "{out}"
    );
}

#[test]
fn identical_suspicious_operations_never_become_publishable_promises() {
    for line in [
        "운영팀이 차주까지 장애 복구를 위해 서버를 재작하기로 했습니다.",
        "운영팀이 차주까지 장애 복구를 위해 서버를 제작하기로 했습니다.",
    ] {
        let check = crate::review::compare(&[json!({"a":line,"b":line,"start":3246.0})]).remove(0);
        assert_eq!(check["status"], "check", "{check}");
        assert!(crate::review::needs_listening(&check));
        let mut req = request("minutesDraft");
        req["holdTasks"] = true.into();
        req["lines"] = json!(["운영 회의", line]);
        req["sourceRows"] = json!([
            {"text":"운영 회의","start":0,"pending":false},
            {"text":check["text"],"start":3246,"pending":true,"meaningCheck":crate::review::needs_listening(&check)}
        ]);
        let out = dispatch(&req, &|_| {}, &|_, payload| {
            assert!(!submitted(payload)["source"]
                .as_str()
                .unwrap()
                .contains(line));
            Ok(response(
                &json!({"when":"","attendees":[],"agenda":["운영 회의"],
                "discussion":[],"decisions":[],"tasks":[]})
                .to_string(),
            ))
        })
        .unwrap();
        assert!(
            out["minutes"].as_str().unwrap().ends_with("## 후속 작업\n"),
            "{out}"
        );
        assert_eq!(out["reviewItems"][0]["rows"], json!([1]), "{out}");
    }
}
