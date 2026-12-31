use super::*;

const LOCAL: &str = "## 후속 작업 (확인 필요)";
const PUBLISH: &str = "## 후속 작업\n";

fn draft(rows: Value, fields: Value) -> Value {
    let mut req = request("minutesDraft");
    req["holdTasks"] = true.into();
    req["lines"] = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["text"].clone())
        .collect();
    req["sourceRows"] = rows;
    let mut data = json!({"when":"","attendees":[],"agenda":["운영 회의"],
        "discussion":[],"decisions":[],"tasks":[]});
    for (key, value) in fields.as_object().unwrap() {
        data[key] = value.clone();
    }
    dispatch(&req, &|_| {}, &|_, _| Ok(response(&data.to_string()))).unwrap()
}

fn transcript(lines: &[&str]) -> Value {
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| json!({"text":line,"start":670 + i*6,"pending":false}))
        .collect()
}

#[test]
fn handoff_and_testing_have_distinct_actors_and_dates() {
    let handoff = "발급팀이 인증서 발급 후 운영팀에 전달하겠습니다.";
    let test = "운영팀이 차주까지 연동 테스트를 진행하기로 했습니다.";
    let rows = transcript(&[handoff, test]);
    for reply in [
        json!({}),
        json!({"discussion":[handoff,test],"tasks":[
            {"work":"운영팀에 전달하겠습니다.","owner":"발급팀","due":""},
            {"work":"연동 테스트를 진행하기로 했습니다.","owner":"운영팀","due":"차주까지"}
        ]}),
    ] {
        let out = draft(rows.clone(), reply);
        let text = out["minutes"].as_str().unwrap();
        let (local, published) = text.split_once(PUBLISH).unwrap();
        assert!(
            local.contains(LOCAL)
                && local.contains("전달하겠습니다 〔근거 00:11:10〕 | 발급팀 | 미기재"),
            "{out}"
        );
        assert!(
            published
                .contains("연동 테스트를 진행하기로 했습니다 〔근거 00:11:16〕 | 운영팀 | 차주"),
            "{out}"
        );
        assert_eq!(text.matches("전달하겠습니다").count(), 1, "{out}");
        assert_eq!(text.matches("테스트").count(), 1, "{out}");
        assert_eq!(out["taskCandidates"], json!([]), "{out}");
        assert!(out.get("reviewItems").is_none(), "{out}");
    }
}

#[test]
fn unassigned_report_is_local_only_and_survives_revision() {
    let work = "진행 상황은 별도로 보고드리겠습니다.";
    let rows = json!([{"text":"운영 회의", "start":0,"pending":false},
        {"text":work,"start":3289,"pending":false}]);
    let prior = draft(rows.clone(), json!({"discussion":[work]}));
    let mut req = request("minutesRevise");
    req["holdTasks"] = true.into();
    req["sourceRows"] = rows;
    req["minutes"] = prior["minutes"].clone();
    let reply = json!({"when":"","attendees":[],"agenda":["운영 회의"],
        "discussion":[],"decisions":[],"tasks":[]});
    let revise = |data: &Value| {
        dispatch(&req, &|_| {}, &|_, payload| {
            assert!(!submitted(payload).to_string().contains("보고드리겠습니다"));
            Ok(response(&data.to_string()))
        })
        .unwrap()
    };
    let mut duplicate = reply.clone();
    duplicate["tasks"] = json!([{"work":work,"owner":"운영팀","due":"금요일"}]);
    duplicate["discussion"] = json!([work]);
    for out in [prior, revise(&reply), revise(&duplicate)] {
        let text = out["minutes"].as_str().unwrap();
        assert!(
            text.contains(LOCAL)
                && text.contains("보고드리겠습니다 〔근거 00:54:49〕 | 미기재 | 미기재"),
            "{out}"
        );
        assert_eq!(text.matches("보고드리겠습니다").count(), 1, "{out}");
        assert!(text.ends_with(PUBLISH), "{out}");
        assert_eq!(out["taskCandidates"], json!([]), "{out}");
    }
}

#[test]
fn split_commitment_keeps_evidence_and_never_auto_publishes() {
    let work = "최종 보고서를 공유하겠습니다.";
    for fields in [
        json!({}),
        json!({"tasks":[{"work":work,"owner":"운영팀","due":"차주"}]}),
    ] {
        let out = draft(transcript(&["운영팀이 차주까지", work]), fields);
        let text = out["minutes"].as_str().unwrap();
        assert!(text.contains(LOCAL) && text.ends_with(PUBLISH), "{out}");
        assert!(
            text.contains("〔근거 00:11:10〕") && text.contains("〔근거 00:11:16〕"),
            "{out}"
        );
        assert!(text.contains(" | 운영팀 | 차주"), "{out}");
        assert_eq!(out["taskCandidates"], json!([]), "{out}");
    }
}

#[test]
fn only_adjacent_unambiguous_transcript_evidence_can_add_fields() {
    for (index, key, value) in [
        (0, "pending", json!(true)),
        (0, "meaningCheck", json!(true)),
        (1, "speakerChanged", json!(true)),
        (0, "speakerOverlap", json!(true)),
        (1, "start", json!(900)),
        (0, "text", json!("지난 회의에서 운영팀이 차주까지")),
        (0, "text", json!("운영팀이 차주까지 공유하기로 했습니다.")),
        (0, "text", json!("운영팀에게 차주까지")),
    ] {
        let mut rows = transcript(&["운영팀이 차주까지", "검증 결과를 전달하겠습니다."]);
        rows[index][key] = value;
        let out = draft(rows, json!({}));
        let text = out["minutes"].as_str().unwrap();
        assert!(
            !text.lines().any(|line| line.contains("전달하겠습니다")
                && (line.contains(" | 운영팀") || line.contains(" | 차주"))),
            "{out}"
        );
    }
}

#[test]
fn unresolved_condition_history_and_retraction_cannot_create_a_followup() {
    let work = "가격표를 다시 보내겠습니다.";
    for lines in [
        vec!["접수가 완료되면", work],
        vec!["지난 회의에서 자료를 전달하기로 했습니다."],
        vec!["자료를 공유하지 않겠습니다."],
        vec!["현재 용량을 늘리는 건 어떨까요?"],
        vec!["지난주 보고서 관련 예시로 말씀드리겠습니다."],
        vec!["검증을 통과하면 보고드리겠습니다."],
        vec![work, "그 작업은 취소합니다."],
        vec![work, "다만 결재가 끝날 때에만 가능합니다."],
    ] {
        let out = draft(transcript(&lines), json!({}));
        let text = out["minutes"].as_str().unwrap();
        assert!(
            !text.contains(LOCAL) && text.ends_with(PUBLISH),
            "{lines:?}: {out}"
        );
    }
}

#[test]
fn followup_fields_can_span_three_turns_but_conflicts_must_stay_out() {
    let work = "테스트 결과를 보고하겠습니다.";
    let rows = transcript(&["운영팀이", work, "기한은 차주입니다."]);
    let out = draft(rows, json!({}));
    let text = out["minutes"].as_str().unwrap();
    assert!(text.contains(LOCAL) && text.ends_with(PUBLISH), "{out}");
    assert_eq!(text.matches("〔근거").count(), 3, "{out}");
    assert!(text.contains(" | 운영팀 | 차주"), "{out}");
    for lines in [
        vec![
            "운영팀이 차주까지",
            "개발팀이 테스트 결과를 보고하겠습니다.",
        ],
        vec!["운영팀이 차주까지", work, "기한은 내일입니다."],
        vec![
            "운영팀이 차주까지 테스트 결과를 보고하겠습니다.",
            "기한은 내일입니다.",
        ],
    ] {
        let out = draft(transcript(&lines), json!({}));
        let text = out["minutes"].as_str().unwrap();
        assert!(
            text.ends_with(PUBLISH) && !text.contains(" | 차주"),
            "{out}"
        );
    }
}

fn published(out: &Value) -> &str {
    out["minutes"]
        .as_str()
        .unwrap()
        .split_once(PUBLISH)
        .unwrap()
        .1
}

#[test]
fn receiving_team_in_a_relative_clause_does_not_own_delivery() {
    for work in [
        "운영팀이 전달받을 인증서를 차주까지 보내겠습니다.",
        "운영팀이 차주까지 받아보도록 인증서를 보내겠습니다.",
    ] {
        let out = draft(transcript(&[work]), json!({}));
        let text = out["minutes"].as_str().unwrap();
        assert!(
            text.contains(LOCAL) && text.contains(" | 미기재 | 차주") && text.ends_with(PUBLISH),
            "{out}"
        );

        let out = draft(
            transcript(&[work]),
            json!({"tasks":[{"work":work,"owner":"운영팀","due":"차주"}]}),
        );
        assert!(
            !out.to_string().contains(" | 운영팀 | ")
                && out["minutes"].as_str().unwrap().ends_with(PUBLISH),
            "{out}"
        );
    }

    let out = draft(
        transcript(&["발급팀이 운영팀에 인증서를 차주까지 보내겠습니다."]),
        json!({}),
    );
    assert!(published(&out).contains(" | 발급팀 | 차주"), "{out}");
}

#[test]
fn unfinished_historical_preamble_qualifies_only_the_next_clause() {
    let work = "운영팀이 차주까지 보고서를 공유하기로 했어요.";
    for fields in [
        json!({}),
        json!({"tasks":[{"work":work,"owner":"운영팀","due":"차주"}]}),
    ] {
        let out = draft(transcript(&["지난 회의에서", work]), fields);
        let text = out["minutes"].as_str().unwrap();
        assert!(!text.contains(LOCAL) && text.ends_with(PUBLISH), "{out}");
    }
    for completed in [
        "지난 회의에서 자료를 받았습니다.",
        "지난 회의에서 자료를 받았습니다",
    ] {
        let out = draft(transcript(&[completed, work]), json!({}));
        assert!(published(&out).contains(" | 운영팀 | 차주"), "{out}");
    }
}

#[test]
fn immediate_correction_withholds_conflicting_task_fields() {
    let work = "운영팀이 차주까지 보고서를 보내겠습니다.";
    for (correction, stale) in [
        ("정정합니다. 기한은 내일입니다.", " | 차주"),
        ("기한은 미정입니다.", " | 차주"),
        ("마감은 금요일로 변경합니다.", " | 차주"),
        ("담당자는 개발팀입니다.", " | 운영팀 | "),
    ] {
        for rows in [
            transcript(&[work, correction]),
            transcript(&[&format!("{work} {correction}")]),
        ] {
            let out = draft(rows, json!({}));
            let text = out["minutes"].as_str().unwrap();
            assert!(
                text.ends_with(PUBLISH) && !out.to_string().contains(stale),
                "{out}"
            );
        }
    }
    for next in ["다른 작업의 기한은 내일입니다.", "담당자는 운영팀입니다."]
    {
        let out = draft(transcript(&[work, next]), json!({}));
        assert!(published(&out).contains(" | 운영팀 | 차주"), "{out}");
    }
}
