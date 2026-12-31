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
        for withdrawal in ["승인 건은 철회합니다.", "승인을 철회하고 보류합니다."]
        {
            deferred(
                &["운영 회의", "신규 배포를 승인했습니다.", withdrawal],
                field,
                "신규 배포를 승인했습니다.",
            );
        }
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

#[test]
fn mixed_attendance_and_reversed_approval_survive_omissions() {
    let roster = "참석자는 수진과 지호이고 민준은 불참했습니다.";
    let approval = "서버 증설비 300만 원을 승인했습니다.";
    let hold = "방금 서버 증설 승인은 철회하고 보류합니다.";
    let other = "모니터링 비용 20만 원은 승인하기로 최종 합의했습니다.";
    let one = format!("오늘 회의는 2026년 12월 23일입니다. {roster} 다음 회의는 2027년 1월 4일입니다. {approval} {hold} {other} 기술 코치 체계를 유지하면 어떨까요? 수진이 민준에게 검토 자료를 전달하기로 했습니다.");
    for lines in [vec![one.as_str()], vec![roster, approval, hold, other]] {
        for fields in [
            json!({"decisions":[other]}),
            json!({"attendees":["수진","지호"],"decisions":[hold,other]}),
            json!({"attendees":["수진","민준"],"decisions":[approval,other]}),
            json!({"discussion":[hold],"decisions":["서버 증설 승인은 철회하고 보류합니다.",other]}),
        ] {
            let out = generate(&lines, fields);
            let text = out["minutes"].as_str().unwrap();
            assert!(
                text.contains("- 참석자: 수진, 지호\n- 불참자: 민준\n"),
                "{out}"
            );
            let decisions = text.split("## 결정 사항\n").nth(1).unwrap();
            assert!(
                decisions.contains("서버 증설 승인은 철회하고 보류합니다"),
                "{out}"
            );
            assert!(decisions.contains(other), "{out}");
            assert_eq!(text.matches("철회하고 보류합니다").count(), 1, "{out}");
            assert!(!text.contains(approval), "{out}");
        }
    }
}

#[test]
fn neither_uncertain_attendance_nor_a_proposed_hold_is_a_fact() {
    for line in [
        "다음 회의 참석자는 수진과 지호이고 민준은 불참했습니다.",
        "참석자는 수진과 지호이고 민준은 불참하지 않았습니다.",
        "참석자는 수진과 지호이고 민준은 불참했나요?",
        "서버 증설 승인은 철회하고 보류할까요?",
        "검증이 끝나면 서버 증설 승인은 철회하고 보류합니다.",
        "서버 증설 승인은 철회하고 보류합니다. 단, 검증 통과 시에만 가능합니다.",
        "서버 증설 승인은 철회하고 보류하지 않습니다.",
    ] {
        let out = generate(&[line], json!({}));
        let text = out["minutes"].as_str().unwrap();
        assert!(text.contains("- 참석자: 미기재\n\n"), "{line} {out}");
        assert!(text.contains("## 결정 사항\n\n"), "{line} {out}");
    }
}

#[test]
fn a_newer_decision_only_changes_its_own_subject() {
    let budget = "교육비를 승인했습니다.";
    let hold = "방금 서버 증설 승인은 철회하고 보류합니다.";
    let resumed = "서버 증설을 재승인했습니다.";
    for lines in [vec![budget, hold], vec![budget, hold, resumed]] {
        let out = generate(&lines, json!({"decisions":lines}));
        let decisions = out["minutes"]
            .as_str()
            .unwrap()
            .split("## 결정 사항\n")
            .nth(1)
            .unwrap();
        assert!(decisions.contains(budget), "{out}");
        assert_eq!(
            decisions.contains("보류합니다"),
            !lines.contains(&resumed),
            "{out}"
        );
        assert_eq!(
            decisions.contains(resumed),
            lines.contains(&resumed),
            "{out}"
        );
    }
}

#[test]
fn pending_or_removed_facts_are_not_restored_from_audio() {
    let line =
        "참석자는 수진과 지호이고 민준은 불참했습니다. 방금 서버 증설 승인은 철회하고 보류합니다.";
    let mut req = request("minutesDraft");
    let unrelated = "수진에게 회의록을 전달하세요.";
    req["lines"] = json!([line, unrelated]);
    req["sourceRows"] = json!([{"text":line,"start":7,"pending":true},{"text":unrelated,"start":10,"pending":false}]);
    let run = |req: &Value, names: &[&str]| {
        let data = json!({"when":"","attendees":names,"agenda":["운영 회의"],
            "discussion":[],"decisions":[],"tasks":[]});
        dispatch(req, &|_| {}, &|_, _| Ok(response(&data.to_string()))).unwrap()["minutes"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let pending = run(&req, &["수진"]);
    assert!(
        pending.contains("- 참석자: 미기재\n\n") && !pending.contains("보류"),
        "{pending}"
    );
    req["sourceRows"][0]["pending"] = false.into();
    req["job"] = "minutesRevise".into();
    req["minutes"] = "## 안건\n- 운영 회의".into();
    let revised = run(&req, &[]);
    assert!(
        revised.contains("- 참석자: 미기재\n\n") && !revised.contains("보류"),
        "{revised}"
    );
    req["minutes"] = "## 회의 개요\n- 불참자: 민준\n## 안건\n- 운영 회의".into();
    let kept = run(&req, &[]);
    assert!(kept.contains("- 불참자: 민준\n"), "{kept}");
}

#[test]
fn attendance_corrections_override_model_and_recovery() {
    let first = "수진은 참석했고 민준은 불참했습니다.";
    let correction = "정정합니다. 수진은 참석하지 못했습니다.";
    let together = format!("{first} {correction}");
    for lines in [vec![first, correction], vec![together.as_str()]] {
        for fields in [json!({}), json!({"attendees":["수진"]})] {
            let out = generate(&lines, fields);
            let text = out["minutes"].as_str().unwrap();
            assert!(text.contains("- 참석자: 미기재\n- 불참자: 민준\n"), "{out}");
        }
    }
}

#[test]
fn spoken_and_written_rosters_keep_present_and_absent_names_separate() {
    for line in [
        "참석자는 수진과 지호이고, 불참자는 민준입니다.",
        "참석자: 수진, 지호. 불참자: 민준.",
    ] {
        for fields in [json!({}), json!({"attendees":["수진","지호"]})] {
            let out = generate(&[line], fields);
            let text = out["minutes"].as_str().unwrap();
            assert!(
                text.contains("- 참석자: 수진, 지호\n- 불참자: 민준\n"),
                "{out}"
            );
            assert!(out.get("reviewItems").is_none(), "{out}");
        }
    }
}

#[test]
fn unknown_or_unconfirmed_rosters_do_not_supply_names() {
    for (line, name) in [
        ("참석자는 미확정입니다.", "미확정"),
        ("참석자: 없습니다. 불참자: 없습니다.", "없습니다"),
        ("참석자: 수진, 지호?", "수진"),
        ("참석자: 수진, 지호인가요", "수진"),
        ("참석자: 수진, 지호 미확정.", "수진"),
        ("다음 회의 참석자: 수진, 지호.", "수진"),
        ("참석자: 수진, 지호 예정입니다.", "수진"),
    ] {
        for fields in [json!({}), json!({"attendees":[name]})] {
            let out = generate(&[line], fields);
            assert!(
                out["minutes"]
                    .as_str()
                    .unwrap()
                    .contains("- 참석자: 미기재\n\n"),
                "{line} {out}"
            );
        }
    }
}

#[test]
fn final_holds_keep_their_scope_and_qualifiers() {
    let old = "서버 증설을 승인했습니다.";
    let hold = "서버 증설 승인은 철회하고 보류합니다.";
    let out = generate(
        &[old, &format!("최종적으로 {hold}")],
        json!({"decisions":[old]}),
    );
    let body = out["minutes"].as_str().unwrap();
    assert!(
        !body.contains(old) && body.contains("보류합니다 〔근거 00:00:10〕"),
        "{out}"
    );
    let other = "부산 지점 서버 증설을 승인했습니다.";
    let out = generate(
        &[&format!("서울 지점 {hold}"), other],
        json!({"decisions":[other]}),
    );
    let body = out["minutes"].as_str().unwrap();
    assert!(body.contains("서울 지점") && body.contains(other), "{out}");
    for qualifier in ["예를 들어", "보안 테스트 실패 시", "가령"] {
        for fields in [json!({}), json!({"decisions":[hold]})] {
            let out = generate(&[&format!("{qualifier}, {hold}")], fields);
            assert!(
                out["minutes"]
                    .as_str()
                    .unwrap()
                    .contains("## 결정 사항\n\n"),
                "{out}"
            );
        }
    }
}

#[test]
fn task_coverage_requires_the_right_utterance_and_actor() {
    let first = "민준이 검토 자료를 전달하기로 했습니다.";
    let second = "수진이 검토 자료를 전달하기로 했습니다.";
    let task =
        json!({"tasks":[{"work":"검토 자료를 전달하기로 했습니다.","owner":"민준","due":""}]});
    for lines in [vec![first, second], vec![&format!("{first} {second}")]] {
        let out = generate(&lines, task.clone());
        assert_eq!(
            out["reviewItems"][0]["rows"],
            json!([lines.len() - 1]),
            "{out}"
        );
    }
    let out = generate(&[first], json!({"discussion":["검토 자료"]}));
    assert_eq!(out["reviewItems"][0]["section"], "누락 확인", "{out}");
    let out = generate(
        &["참석자는 미확정입니다.", "예산안을 부결했습니다."],
        json!({}),
    );
    assert_eq!(out["reviewItems"][0]["rows"], json!([1]), "{out}");
}

#[test]
fn completed_operation_cannot_change_in_the_summary() {
    for (source, wrong) in [
        ("검색 서버 재시작 완료", "검색 서버 제작 완료"),
        ("수집 서버를 재시작했습니다", "수집 서버를 제작했습니다"),
        ("작업 데몬 재기동 예정", "작업 데몬 재기동했습니다"),
        ("서버 점검 후 재기동했습니다", "서버 점검 후 재배포했습니다"),
        ("수집기 재시작 예정", "수집기 재시작 완료"),
        ("장비 롤백을 보류했습니다", "장비 롤백을 완료했습니다"),
    ] {
        deferred(&["운영 회의", source], "discussion", wrong);
        let valid = generate(&["운영 회의", source], json!({"discussion":[source]}));
        assert!(
            valid["minutes"].as_str().unwrap().contains(source),
            "{valid}"
        );
    }
}

#[test]
fn edited_private_sections_are_preserved_and_excluded_from_revision() {
    let mut req = request("minutesRevise");
    req["holdTasks"] = true.into();
    req["sourceRows"] = json!([{"text":"운영 회의","start":0,"pending":false}]);
    let data = json!({"when":"","attendees":[],"agenda":["운영 회의"],
        "discussion":[],"decisions":[],"tasks":[]});
    for heading in [
        "##\t후속 작업 (확인 필요)",
        "  ### 후속 작업 (확인 필요) ###",
        "# 후속 작업 (확인 필요)",
    ] {
        let local = format!("{heading}\n#### 운영팀\n  - 내부 자료 | 미기재 | 차주\n\t상세 메모\n");
        let prior = format!("## 안건\n- 운영 회의\n{local}# 공개\n- 공개 자료\n");
        let expected = "## 안건\n- 운영 회의\n# 공개\n- 공개 자료\n";
        assert_eq!(revision_text(&prior), expected);
        req["minutes"] = prior.into();
        let out = dispatch(&req, &|_| {}, &|_, payload| {
            assert_eq!(submitted(payload)["source"], expected);
            Ok(response(&data.to_string()))
        })
        .unwrap();
        let minutes = out["minutes"].as_str().unwrap();
        assert!(minutes.contains(&local), "{minutes}");
        let public = revision_text(minutes);
        assert!(!public.contains("내부 자료") && public.contains("## 후속 작업\n"));
    }
}

#[test]
fn previous_attendance_does_not_override_uncertainty_or_mark_current_attendance() {
    let prior = "지난 회의에는 지원팀이 참석했습니다.";
    let out = generate(&["운영 회의", prior], json!({}));
    let text = out["minutes"].as_str().unwrap();
    assert!(
        text.contains("- 참석자: 미기재")
            && text.contains("지원팀이 참석했습니다 〔근거 00:00:10〕"),
        "{out}"
    );
    for turns in [
        vec![prior, "정정합니다. 지원팀은 불참했습니다."],
        vec![prior, prior],
        vec!["지난 회의에는", "지원팀이 참석했습니다."],
        vec!["지난 회의에는 지원팀이 참석했을 수도 있습니다."],
        vec!["지난 회의에는 지원팀이 참석했습니다?"],
    ] {
        let out = generate(&turns, json!({"attendees":["지원팀"]}));
        assert!(
            !out["minutes"].as_str().unwrap().contains("지원팀"),
            "{out}"
        );
    }
}
