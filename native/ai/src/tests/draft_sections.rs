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

fn checked_draft(lines: &[&str], fields: Value) -> Value {
    let mut req = transcript(lines);
    req["holdTasks"] = true.into();
    let mut doc = empty();
    doc["agenda"] = json!(["운영 회의"]);
    for (field, value) in fields.as_object().unwrap() {
        doc[field] = value.clone();
    }
    dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap()
}

#[test]
fn verified_commitments_and_final_decisions_survive_silent_omission() {
    let lines = [
        "운영 회의",
        "백업 정책을 최종 확정했습니다.",
        "인프라팀이 다음 주까지 복구 훈련을 진행하기로 했습니다.",
    ];
    let out = checked_draft(&lines, json!({}));
    let body = out["minutes"].as_str().unwrap();
    assert!(
        body.contains("## 결정 사항\n- 백업 정책을 최종 확정했습니다 〔근거 00:00:10〕"),
        "{out}"
    );
    assert!(
        body.contains("복구 훈련을 진행하기로 했습니다 〔근거 00:00:20〕 | 인프라팀 | 다음 주"),
        "{out}"
    );
    assert!(
        out["taskCandidates"].as_array().unwrap().is_empty() && out.get("reviewItems").is_none(),
        "{out}"
    );
}

#[test]
fn independently_checked_details_survive_and_clipped_work_is_deduplicated() {
    let line = "인프라팀이 다음 주에 복구 훈련을 진행하기로 했습니다.";
    let work = "복구 훈련을 진행하기로 했습니다.";
    let task = |owner: &str, due: &str| json!({"work":work,"owner":owner,"due":due});
    let run = |tasks: Value| checked_draft(&["운영 회의", line], json!({"tasks":tasks}));
    let out = run(json!([task("인프라팀",""),{"work":line,"owner":"","due":"다음 주"}]));
    let body = out["minutes"].as_str().unwrap();
    assert!(
        body.contains("〔근거 00:00:10〕 | 인프라팀 | 다음 주")
            && body.matches("복구 훈련").count() == 1,
        "{out}"
    );
    assert!(
        out["taskCandidates"].as_array().unwrap().is_empty(),
        "{out}"
    );
    for (owner, due, kept) in [
        ("인프라팀", "금요일", " | 인프라팀 | 미기재"),
        ("지원팀", "다음 주", " | 미기재 | 다음 주"),
    ] {
        let out = run(json!([task(owner, due)]));
        assert!(
            out["taskCandidates"][0]
                .as_str()
                .is_some_and(|s| s.ends_with(kept)),
            "{out}"
        );
        assert!(out.get("reviewItems").is_none(), "{out}");
    }
}

#[test]
fn warnings_target_only_uncovered_substantive_clauses() {
    let task = "계정 목록을 공유해 주세요.";
    let out = checked_draft(
        &[
            "운영 회의",
            task,
            "감사 인사를 부탁드립니다.",
            "수고해 주세요.",
            "서버 55대 도입을 재검토하자고 제안했습니다.",
        ],
        json!({"tasks":[{"work":task,"owner":"","due":""}]}),
    );
    assert_eq!(out["reviewItems"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(out["reviewItems"][0]["rows"], json!([4]), "{out}");
    assert_eq!(out["taskCandidates"].as_array().unwrap().len(), 1, "{out}");
    assert!(!out["minutes"].as_str().unwrap().contains("55대"), "{out}");
}

#[test]
fn auto_insertion_never_promotes_uncertain_retracted_or_quoted_items() {
    for line in [
        "검증이 끝나면 인프라팀이 다음 주에 복구 훈련을 진행하기로 했습니다.",
        "예를 들어, 인프라팀이 내일까지 훈련을 하기로 했습니다.",
        "이번 예산을 확정하지 않기로 했습니다.",
        "지난 회의에서 숙소를 최종 확정했습니다.",
        "승인하면, 예산을 최종 확정했습니다.",
        "담당자 결정은 미확정입니다.",
    ] {
        let out = checked_draft(&["운영 회의", line], json!({}));
        assert!(
            out["minutes"]
                .as_str()
                .unwrap()
                .ends_with("## 결정 사항\n\n## 후속 작업\n"),
            "{out}"
        );
    }
    let out = checked_draft(
        &[
            "운영 회의",
            "백업 정책을 최종 확정했습니다.",
            "방금 백업 정책을 취소합니다.",
        ],
        json!({}),
    );
    assert!(
        !out["minutes"]
            .as_str()
            .unwrap()
            .contains("최종 확정했습니다"),
        "{out}"
    );
}

#[test]
fn risky_utterances_remain_local_and_do_not_reappear_in_summary() {
    let mut req = transcript(&["운영 회의", "관리 서비스 제작 후 배포를 진행합니다."]);
    req["holdTasks"] = true.into();
    req["sourceRows"][1]["meaningCheck"] = true.into();
    let mut doc = empty();
    doc["agenda"] = json!(["운영 회의"]);
    let out = dispatch(&req, &|_| {}, &|_, payload| {
        let submitted = submitted(payload);
        assert!(
            !submitted.to_string().contains("제작")
                && !submitted.to_string().contains("meaningCheck")
        );
        Ok(response(&doc.to_string()))
    })
    .unwrap();
    assert_eq!(out["reviewItems"][0]["rows"], json!([1]), "{out}");
    assert!(!out["minutes"].as_str().unwrap().contains("제작"), "{out}");
}

#[test]
fn both_local_and_model_claims_must_respect_context_and_reversals() {
    let work = "인프라팀이 내일까지 보고서를 공유하기로 했습니다.";
    let decision = "서버 용량을 최종 확정했습니다.";
    let task = json!({"work":work,"owner":"인프라팀","due":"내일"});
    for lines in [
        vec!["운영 회의", "품질 검증을 통과하면", work],
        vec![
            "운영 회의",
            work,
            "다만 보안팀이 허가하는 경우에만 가능합니다.",
        ],
        vec!["운영 회의", work, "그 약속은 취소합니다."],
        vec!["운영 회의", work, "방금 작업은 철회합니다."],
    ] {
        let out = checked_draft(&lines, json!({"tasks":[task]}));
        assert!(
            out["minutes"].as_str().unwrap().ends_with("## 후속 작업\n"),
            "{lines:?} {out}"
        );
    }
    for lines in [
        vec!["운영 회의", decision, "결정은 취소합니다."],
        vec!["운영 회의", decision, "앞서 결정한 내용은 취소입니다."],
        vec!["운영 회의", "지난 주에 서버 용량을 최종 확정했습니다."],
        vec![
            "운영 회의",
            "어제 사전 회의에서 서버 용량을 최종 확정했습니다.",
        ],
        vec!["운영 회의", "작년에 서버 용량을 최종 확정했습니다."],
        vec!["운영 회의", "일정이 맞으면", decision],
    ] {
        for fields in [json!({}), json!({"decisions":[decision]})] {
            let out = checked_draft(&lines, fields);
            assert!(
                out["minutes"]
                    .as_str()
                    .unwrap()
                    .ends_with("## 결정 사항\n\n## 후속 작업\n"),
                "{lines:?} {out}"
            );
        }
    }
}

#[test]
fn facts_only_in_discussion_are_classified_once_and_review_can_be_a_real_task() {
    let work = "인프라팀이 다음 주에 서비스 검토를 맡기로 했습니다.";
    let decision = "서버 용량을 최종 확정했습니다.";
    let lines = ["운영 회의", decision, work];
    for fields in [
        json!({"discussion":[decision,work]}),
        json!({"discussion":[decision,work],"tasks":[{"work":work,"owner":"","due":""}]}),
    ] {
        let out = checked_draft(&lines, fields);
        let body = out["minutes"].as_str().unwrap();
        assert!(
            body.contains("## 결정 사항\n- 서버 용량")
                && body.contains("## 후속 작업\n- 인프라팀")
                && body.contains(" | 인프라팀 | 다음 주"),
            "{out}"
        );
        assert_eq!(body.matches("서버 용량").count(), 1);
        assert_eq!(body.matches("서비스 검토").count(), 1);
        assert!(out.get("reviewItems").is_none(), "{out}");
    }
}

#[test]
fn irrelevant_dates_cannot_become_deadlines_and_a_noun_is_not_a_task() {
    for line in [
        "인프라팀이 내일 열리는 설명회의 자료를 미리 공유하기로 했습니다.",
        "인프라팀이 내일부터 다음 주까지 회의를 하기로 했습니다.",
        "인프라팀이 내일과 모레에 자료를 공유하기로 했습니다.",
    ] {
        let out = checked_draft(
            &["운영 회의", line],
            json!({"tasks":[{"work":line,"owner":"인프라팀","due":""}]}),
        );
        assert!(
            out["minutes"].as_str().unwrap().ends_with("## 후속 작업\n"),
            "{out}"
        );
        assert!(
            !out["taskCandidates"].to_string().contains(" | 내일"),
            "{out}"
        );
    }
    let out = checked_draft(
        &["운영 회의", "서버 보안 점검을 요청드립니다."],
        json!({"tasks":[{"work":"서버","owner":"","due":""}]}),
    );
    assert!(
        out["reviewItems"]
            .as_array()
            .is_some_and(|r| r.iter().any(|v| v["section"] == "누락 확인")),
        "{out}"
    );
}

#[test]
fn excluded_reversals_stay_local_until_the_listener_confirms() {
    let line = "서버 증설 승인은 철회하고 보류합니다.";
    let mut req = transcript(&["운영 회의", line]);
    req["holdTasks"] = true.into();
    req["sourceRows"][1]["meaningCheck"] = true.into();
    let mut doc = empty();
    doc["agenda"] = json!(["운영 회의"]);
    for manual in [false, true] {
        req["sourceRows"][1]["manual"] = manual.into();
        let out = dispatch(&req, &|_| {}, &|_, payload| {
            assert_eq!(submitted(payload).to_string().contains("철회"), manual);
            Ok(response(&doc.to_string()))
        })
        .unwrap();
        assert_eq!(
            out["minutes"].as_str().unwrap().contains("철회"),
            manual,
            "{out}"
        );
        assert_eq!(out.get("reviewItems").is_none(), manual);
    }
}

#[test]
fn a_revised_commitment_stays_inline_but_a_removed_task_is_not_recovered() {
    let work = "인프라팀이 내일까지 자료를 전달하기로 했습니다";
    let lines = ["운영 회의", work];
    let task = json!({"work":work,"owner":"인프라팀","due":"내일"});
    let prior = checked_draft(&lines, json!({"tasks":[task]}));
    let mut req = transcript(&lines);
    req["holdTasks"] = true.into();
    req["job"] = "minutesRevise".into();
    req["minutes"] = prior["minutes"].clone();
    let mut doc = empty();
    doc["agenda"] = json!(["운영 회의"]);
    for keep in [true, false] {
        doc["tasks"] = if keep { json!([task]) } else { json!([]) };
        let out = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
        assert_eq!(
            out["minutes"].as_str().unwrap().contains(work),
            keep,
            "{out}"
        );
        assert_eq!(out["taskCandidates"], json!([]), "{out}");
    }
}

#[test]
fn dates_preserve_year_and_relative_scope_without_promoting_pronouns_or_prohibitions() {
    for (actor, due, action, expected) in [
        (
            "인프라팀이",
            "다음 주에",
            "전달하기로 했습니다",
            " | 인프라팀 | 다음 주",
        ),
        (
            "인프라팀이",
            "2027년 1월 2일까지",
            "전달하기로 했습니다",
            " | 인프라팀 | 2027년 1월 2일까지",
        ),
        ("저는", "내일까지", "전달하기로 했습니다", ""),
        ("인프라팀이", "내일까지", "전달하지 말기로 했습니다", ""),
    ] {
        let work = format!("{actor} {due} 자료를 {action}.");
        let task = json!({"work":work,"owner":actor.trim_end_matches(['이','는']),"due":due});
        let out = checked_draft(&["운영 회의", &work], json!({"tasks":[task]}));
        let body = out["minutes"].as_str().unwrap();
        if expected.is_empty() {
            assert!(body.ends_with("## 후속 작업\n"), "{out}");
        } else {
            assert!(body.contains(expected), "{out}");
        }
    }
}

#[test]
fn two_sections_are_checked_locally_without_another_model_call() {
    let filler = "운영 회의에서 확인한 공통 지침을 다시 안내드립니다. ".repeat(3);
    let mut lines = vec![filler; 230];
    lines[3] = "창고 확장을 최종 승인했습니다.".into();
    lines[200] = "창고 확장 승인은 철회하고 보류합니다.".into();
    lines[210] = "장비 88대 교체를 재검토하자고 제안했습니다.".into();
    lines[229] = "운영팀이 다음 주까지 교육 자료를 공유하기로 했습니다.".into();
    let extra = 23000 - lines.join("\n").chars().count();
    for i in 0..extra {
        lines[4 + i % 185].push('가');
    }
    let mut req = transcript(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    req["holdTasks"] = true.into();
    let calls = Cell::new(0);
    let total = Cell::new(0);
    let out=dispatch(&req,&|_|{},&|_,payload|{
        let input=submitted(payload);
        let part=input["source"].as_str().unwrap();
        calls.set(calls.get()+1);
        total.set(total.get()+part.chars().count());
        let mut doc=empty();
        doc["agenda"]=json!(["운영 회의"]);
        if part.contains("최종 승인") {doc["decisions"]=json!([lines[3]]);}
        if part.contains("교육 자료") {
            doc["tasks"]=json!([{"work":lines[229],"owner":"","due":""},{"work":"교육 자료를 공유하기로 했습니다.","owner":"운영팀","due":"다음 주"}]);
        }
        Ok(response(&doc.to_string()))
    }).unwrap();
    assert_eq!((calls.get(), total.get()), (2, 23000));
    let body = out["minutes"].as_str().unwrap();
    assert!(
        body.contains("철회하고 보류합니다") && !body.contains("최종 승인했습니다"),
        "{out}"
    );
    assert_eq!(body.matches("교육 자료").count(), 1, "{out}");
    assert!(body.contains(" | 운영팀 | 다음 주"), "{out}");
    assert!(
        out["reviewItems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["rows"] == json!([210])),
        "{out}"
    );
}

#[test]
fn background_and_unspecified_sharing_do_not_hide_real_missing_requests() {
    let lines = [
        "운영 회의",
        "그 부분은 따로 공유하겠습니다.",
        "당시 계약 기간을 확정했습니다.",
        "백업 일정을 공유해 주세요. 점검 목록도 전달해 주세요. 백업 일정을 공유해 주세요.",
        "회의를 시작하겠습니다. 먼저 설명드리겠습니다. 다음 안건으로 넘어가겠습니다.",
    ];
    let mut req = transcript(&lines);
    req["holdTasks"] = true.into();
    for (row, start) in [0, 633, 2041, 2110].into_iter().enumerate() {
        req["sourceRows"][row]["start"] = start.into();
    }
    let mut doc = empty();
    doc["agenda"] = json!(["운영 회의"]);
    let out = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
    let items = out["reviewItems"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{out}");
    assert!(items.iter().all(|item| item["rows"] == json!([3])), "{out}");
    assert_eq!(items[0]["text"], "백업 일정을 공유해 주세요");
    assert_eq!(items[1]["text"], "점검 목록도 전달해 주세요");
}

#[test]
fn disputed_operation_gets_just_one_transcript_notice() {
    let line = "백업 서비스 제작 후 배포를 요청합니다.";
    let mut req = transcript(&["운영 회의", line]);
    req["holdTasks"] = true.into();
    req["sourceRows"][1]["start"] = 1262.into();
    req["sourceRows"][1]["meaningCheck"] = true.into();
    let mut doc = empty();
    doc["agenda"] = json!(["운영 회의"]);
    doc["tasks"] = json!([{"work":line,"owner":"","due":""}]);
    let out = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
    let notices = out["reviewItems"].as_array().unwrap();
    assert_eq!(notices.len(), 1, "{out}");
    assert_eq!(notices[0]["section"], "전사 확인");
    assert_eq!(notices[0]["rows"], json!([1]));
    assert!(!out["minutes"].as_str().unwrap().contains("제작"));
}

#[test]
fn duplicate_sections_keep_one_notice_per_distinct_amount() {
    let out = checked_draft(
        &["운영 회의", "서버 비용은 20만원입니다."],
        json!({
            "agenda": ["운영 회의", "서버 비용 30만원"],
            "discussion": ["서버 비용 30만원.", "서버 비용 40만원"]
        }),
    );
    let items = out["reviewItems"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{out}");
    assert_eq!(items[0]["text"], "서버 비용 30만원");
    assert_eq!(items[1]["text"], "서버 비용 40만원");
}

#[test]
fn audit_and_hr_requests_are_not_polite_filler() {
    let out = checked_draft(
        &[
            "운영 회의",
            "감사 자료를 전달해 주세요.",
            "인사팀에 “교육 일정”을 공지해 주세요.",
        ],
        json!({}),
    );
    let items = out["reviewItems"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{out}");
    assert_eq!(items[0]["rows"], json!([1]));
    assert_eq!(items[1]["rows"], json!([2]));
}
