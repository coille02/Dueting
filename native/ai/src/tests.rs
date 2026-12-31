//! The transport is replaced for every test. Never send data to a live API.
use super::*;
use std::cell::{Cell, RefCell};

mod meeting_facts;
mod meeting_regression;
mod followups;

const KEY: &str = "example-only-test";
fn request(job: &str) -> Value {
    json!({"job":job, "key":KEY, "opts":{"baseURL":"https://ai.example.org:8443/api/v1/", "glossary":"비공개 용어집"}})
}
fn row(a: &str, b: &str) -> Value {
    json!({"id":87, "a":a, "b":b, "start":2.0, "end":3.0, "extra":"비공개 메타데이터"})
}
fn response(text: &str) -> Vec<u8> {
    json!({"choices":[{"finish_reason":"stop", "message":{"content":text}}]})
        .to_string()
        .into_bytes()
}
fn votes(picks: &str) -> Vec<u8> {
    let choices: Vec<_> = picks
        .chars()
        .enumerate()
        .map(|(i, pick)| json!({"id":i,"pick":pick}))
        .collect();
    response(&json!({"choices":choices}).to_string())
}
fn submitted(data: Option<Value>) -> Value {
    let payload = data.unwrap();
    assert_eq!(payload["messages"][0]["role"], "system");
    assert_eq!(payload["messages"][1]["role"], "user");
    assert!(!payload.to_string().contains(KEY));
    serde_json::from_str(payload["messages"][1]["content"].as_str().unwrap()).unwrap()
}
fn offline(_: &Session, _: Option<Value>) -> Safe<Vec<u8>> {
    panic!("unexpected API request")
}

#[test]
fn local_comparison_preserves_originals() {
    let rows = [
        row("안녕   하세요.", "안녕 하세요"),
        row("가", "가"),
        row("오픈서치", "OpenSearch"),
        row("", "둘"),
        row("하나", ""),
        row("", ""),
    ];
    let checked = compare(&rows);
    for ((original, result), status) in rows
        .iter()
        .zip(&checked)
        .zip(["match", "match", "check", "single", "single", "empty"])
    {
        assert_eq!(result["status"], status);
        for (k, v) in original.as_object().unwrap() {
            assert_eq!(result[k], *v);
        }
        assert!(original.get("text").is_none());
    }
    assert_eq!(checked[0]["text"], rows[0]["a"]);
    assert_eq!(checked[3]["text"], "둘");
}

#[test]
fn decoration_only_results_never_hide_the_other_transcript() {
    let mut req = request("review");
    req["rows"] = json!([
        {"a":"...", "b":"결정을 보류합니다", "quietCheck":true},
        row("…", "삼십만 원입니다"),
        row("A", "。"),
        row("...", "?!")
    ]);
    let result = dispatch(&req, &|_| {}, &offline).unwrap();
    let rows = result["rows"].as_array().unwrap();
    for (r, (status, text)) in rows.iter().zip([
        ("check", "결정을 보류합니다"),
        ("single", "삼십만 원입니다"),
        ("single", "A"),
        ("empty", ""),
    ]) {
        assert_eq!(r["text"], text);
        assert_eq!(r["status"], status);
    }
    assert_eq!(rows[0]["a"], "...");
}

#[test]
fn a_single_decoder_does_not_trigger_disagreement_or_ai_review() {
    let mut req = request("review");
    let rows = vec![
        json!({"a":"이번 회의에서 논의했습니다.", "b":"", "bSkipped":true}),
        json!({"a":"", "b":"", "bSkipped":true}),
        row("응답 없음", ""),
    ];
    let result = compare(&rows);
    assert_eq!(result[0]["text"], rows[0]["a"]);
    assert_eq!(result[0]["status"], "solo");
    assert_eq!(result[1]["status"], "empty");
    for row in &result[..2] {
        let reason = row["reason"].as_str().unwrap();
        assert!(!reason.contains("Cohere") && !reason.contains("Qwen"));
    }
    assert_eq!(result[2]["status"], "single");
    req["rows"] = json!(result);
    let reviewed = dispatch(&req, &|_| {}, &offline).unwrap();
    assert_eq!(reviewed["rows"], req["rows"]);
}

#[test]
fn risky_differences_stay_local() {
    let pairs = [
        ("화요일 11시", "화요일 17시"),
        ("3.5.0", "3.9.0"),
        ("1Gbps", "1GBps"),
        ("3%", "3"),
        ("-20", "20"),
        ("한 대", "두 대"),
        ("삼십만 원", "이십만 원"),
        ("열한 대", "열두 대"),
        ("한 시간", "한 달"),
        ("마이너스 3도", "3도"),
        ("싫지 않아요", "싫어요"),
        ("제외했습니다", "포함했습니다"),
        ("동의한 게 아닙니다", "동의한 겁니다"),
        ("배포하지 마", "배포해"),
        ("안 돼요", "돼요"),
        ("동의하지 못합니다", "동의합니다"),
        ("관련 없습니다", "관련 있습니다"),
        ("불가능합니다", "가능합니다"),
        ("never run", "run"),
        ("we don't agree", "we agree"),
        ("true", "false"),
        ("MY_APP_API_KEY=secret", "key"),
        ("Bearer xxxxxxx", "yes"),
        ("token=private", "key"),
        (KEY, "secret"),
    ];
    let mut req = request("review");
    let mut rows: Vec<_> = pairs.iter().map(|(a, b)| row(a, b)).collect();
    rows.push(row(&"가".repeat(6000), "나"));
    req["rows"] = rows.into();
    let result = dispatch(&req, &|_| {}, &offline).unwrap();
    for entry in result["rows"].as_array().unwrap() {
        assert_eq!(entry["status"], "check");
        assert_eq!(entry["text"], entry["a"]);
    }
}

#[test]
fn questionable_measurements_and_quiet_spans_require_local_listening() {
    let mut req = request("review");
    req["rows"] = json!([
        {"a":"보관 1,95일", "b":"", "bSkipped":true},
        row("예산 12,30,000원", "예산 12,30,000원"),
        row("0..1%", "0.1%"),
        row("일지 BPS", "1Gbps"),
        {"a":"", "b":"", "quietCheck":true, "bSkipped":true},
        {"a":"", "b":"다른 녹음", "quietCheck":true},
        {"a":"원문", "b":"대안", "quietCheck":true}
    ]);
    let rows = req["rows"].as_array().unwrap();
    assert!(review_context(rows, KEY).is_empty());
    let result = dispatch(&req, &|_| {}, &offline).unwrap();
    for (i, r) in result["rows"].as_array().unwrap().iter().enumerate() {
        assert_eq!(r["status"], "check");
        assert_eq!(&r["text"], if i == 5 { &r["b"] } else { &r["a"] });
        assert!(r["reason"].as_str().unwrap().contains(if i < 4 {
            "자릿수"
        } else {
            "작은 소리"
        }));
    }
    for a in [
        "보관 1,095일",
        "1,350,000원",
        "버전 2.0.0",
        "10 Gbps",
        "0.1%",
        "1, 2, 3",
    ] {
        let value = json!({"a":a, "b":"", "bSkipped":true});
        assert_eq!(compare(&[value])[0]["status"], "solo", "{a}");
    }
}

#[test]
fn equivalent_spoken_measurements_remain_original_and_distinct_from_value_errors() {
    let mut req = request("review");
    req["rows"] = json!([
        row("수수료 영점 일 퍼센트", "수수료 0.1%"),
        row("증설 열다섯 대", "증설 15대"),
        row("일 퍼센트포인트", "1%p"),
        row("0.1%", "일 퍼센트"),
        row("0.1%", "0.1%p"),
        row("1 GB/s", "1 GB"),
        row("오전 9시 점검", "오후 9시 점검"),
        row("1 GB/s, 2 GB/s", "2 GB/s, 1 GB/s"),
        row("1 일 퍼센트", "1 일 퍼센트 추가")
    ]);
    let result = dispatch(&req, &|_| {}, &offline).unwrap();
    for (i, r) in result["rows"].as_array().unwrap().iter().enumerate() {
        assert_eq!(r["text"], r["a"]);
        assert_eq!(r["status"], "check");
        assert_eq!(
            r["reason"].as_str().unwrap().contains("같은 수치"),
            i < 3,
            "{r}"
        );
    }
}

#[test]
fn approvals_and_decisions_do_not_become_ai_votes() {
    let mut req = request("review");
    req["rows"] = json!([
        row("승인", "보류"),
        row("이체 완료", "이체 예정"),
        row("매수", "매도"),
        row("정책 확정", "정책 미확정"),
        row("청구서 결재", "청구서 미결재"),
        row("지급 승인", "지급 미 승인"),
        row("지급 승인", "지급 불승인"),
        row("예산을 승인했습니다", "예산을 승인할 겁니다"),
        row("배포됐습니다", "배포될 것입니다"),
        row("승인", "승인 대기"),
        row("해외 결제 차단", "해외 결제 차단 해제"),
        row("수수료 0.1% 인상", "수수료 0.1% 인하"),
        row("대금 환불", "대금 미환불"),
        row("이체 가능", "이체 불가능"),
        row("입금 확인", "출금 확인"),
        row("본인인증 필수", "본인인증 선택"),
        row("대금 입금", "대금 미입금"),
        row("대금 이체", "대금 미이체"),
        row("송금 처리", "미송금 처리"),
        row("결제 차단", "결제 미차단"),
        row("결제 차단 해제", "결제 차단 미해제"),
        row("안건은 승인됐습니다", "안건은 승인 전입니다"),
        row("입금이 됐습니다", "입금이 됐을 겁니다"),
        row("결재가 났습니다", "결재가 나기 전입니다"),
        row("작업할까요", "작업합니다"),
        row("결제했습니다", "결재했습니다"),
        row("변경을 승인합니다", "변경을 승인합니까?"),
        row("payment approved", "payment pending"),
    ]);
    assert!(review_context(req["rows"].as_array().unwrap(), KEY).is_empty());
    let result = dispatch(&req, &|_| {}, &offline).unwrap();
    for entry in result["rows"].as_array().unwrap() {
        assert_eq!(entry["status"], "check");
        assert_eq!(entry["text"], entry["a"]);
    }
}

#[test]
fn refreshed_comparisons_preserve_manual_text_and_discard_old_suggestions() {
    let mut req = request("review");
    req["rows"] = json!([
        {"a":"안건", "b":"안건", "text":"지난 제안", "beforeGlossary":"안건",
            "glossarySuggestion":"다른 제안"},
        {"a":"선택지", "b":"대안", "text":"직접 작성", "status":"manual",
            "glossarySuggestion":"지난 제안", "quietCheck":true}
    ]);
    let rows = compare(req["rows"].as_array().unwrap());
    assert_eq!(rows[0]["text"], "안건");
    assert!(rows[0].get("beforeGlossary").is_none());
    assert_eq!(rows[1]["text"], "직접 작성");
    assert_eq!(rows[1]["status"], "manual");
    assert!(rows.iter().all(|r| r.get("glossarySuggestion").is_none()));
    assert_eq!(
        dispatch(&req, &|_| {}, &offline).unwrap()["rows"],
        json!(rows)
    );
}

#[test]
fn only_eligible_rows_sent_and_reordered_votes_are_grounded() {
    let mut req = request("review");
    req["rows"] = json!([row("사적 회의","사적 회의"),row("서버","써버"),
        {"status":"manual","a":"원문", "b":"기타", "text":"수정","reviewModel":"old"},
        row("3대","4대"),row("Ceph","세프"),row("왼쪽","오른쪽")]);
    let result = dispatch(&req, &|_| {}, &|session, payload| {
        assert_eq!(session.url.as_str(), "https://ai.example.org:8443/api/v1/chat/completions");
        assert_eq!(session.model, "DeepSeek-V4.1-Flash-1214");
        assert_eq!(submitted(payload),json!({"glossary":"비공개 용어집","items":[
            {"id":0,"A":"서버","B":"써버"},{"id":1,"A":"Ceph","B":"세프"},{"id":2,"A":"왼쪽","B":"오른쪽"}]}));
        Ok(response("\x60\x60\x60json\n{\"choices\":[{\"id\":2,\"pick\":\"?\"},{\"id\":0,\"pick\":\"B\"},{\"id\":1,\"pick\":\"A\"}]}\n\x60\x60\x60"))
    }).unwrap();
    let rows = &result["rows"];
    assert_eq!(rows[1]["text"], "써버");
    assert_eq!(rows[1]["reviewModel"], "DeepSeek-V4.1-Flash-1214");
    assert_eq!(rows[2]["text"], "수정");
    assert!(rows[2].get("reviewModel").is_none());
    assert_eq!(rows[4]["status"], "suggested");
    assert_eq!(rows[4]["text"], "Ceph");
    assert_eq!(rows[5]["status"], "check");
}

#[test]
fn failed_review_keeps_the_last_local_correction() {
    let mut req = request("review");
    req["rows"] = json!([{
        "a":"데모페이", "b":"데모패이", "text":"DemoPay",
        "beforeGlossary":"데모페이", "status":"check"
    }]);
    let result = dispatch(&req, &|_| {}, &|_, _| Err("연결 실패")).unwrap();
    assert_eq!(result, json!({"rows":req["rows"],"keptPrevious":true}));
}

#[test]
fn failed_second_batch_rolls_back_only_on_re_review() {
    for prior in [false, true] {
        let mut req = request("review");
        req["rows"] = vec![row("서버", "써버"); 19].into();
        if prior {
            req["rows"][0]["status"] = "suggested".into();
            req["rows"][0]["text"] = "써버".into();
        }
        let events = RefCell::new(Vec::new());
        let calls = Cell::new(0);
        let result = dispatch(&req, &|event| events.borrow_mut().push(event), &|_, _| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Ok(votes("AAAAAA"))
            } else {
                Err("연결 실패")
            }
        })
        .unwrap();
        assert_eq!(calls.get(), 2);
        if prior {
            assert_eq!(result, json!({"rows":req["rows"],"keptPrevious":true}));
        } else {
            assert_eq!(result["rows"][5]["status"], "suggested");
            assert_eq!(result["rows"][6]["status"], "check");
        }
        assert_eq!(events.borrow().last().unwrap()["progress"], 1.0);
        assert!(events.borrow().iter().any(|e| e["type"] == "warning"));
    }
}

#[test]
fn discovery_has_no_meeting_data_and_returns_only_unique_valid_ids() {
    let mut req = request("modelsFetch");
    req["opts"]["modelIDs"] = "".into();
    let result = dispatch(&req, &|_| {}, &|session, payload| {
        assert_eq!(session.url.path(), "/api/v1/models");
        assert!(payload.is_none());
        Ok(
            json!({"data":[{"id":"Model/test"},{"id":KEY},{"id":"Model/test"},null,
            {"id":"bad ID"},{"id":"api_key:private"},{"id":"ModelB"}]})
            .to_string()
            .into_bytes(),
        )
    })
    .unwrap();
    assert_eq!(result, json!({"models":["Model/test","ModelB"]}));
}

#[test]
fn gateway_auth_failures_use_fixed_messages_and_only_match_explicit_codes() {
    let auth = "사내 API 키와 모델 사용 권한을 확인하세요.";
    let rejected = "사내 API 요청이 거절되었습니다. 접속 환경과 모델 설정을 확인하세요.";
    for listing in [true, false] {
        for body in [
            r#"{"code":"API_UNAUTHORIZED","message":"private details"}"#,
            r#"{"error":{"code":"API_UNAUTHORIZED","message":"private details"}}"#,
            r#"{"errorCode":"API_UNAUTHORIZED"}"#,
            r#"{"error_code":"API_UNAUTHORIZED"}"#,
            r#"{"error":"API_UNAUTHORIZED"}"#,
        ] {
            assert_eq!(api::response_body(400, listing, body.as_bytes()), Err(auth));
        }
        for body in [
            r#"{"code":"API_INVALID_REQUEST","message":"API_UNAUTHORIZED"}"#,
            r#"{"code":"API_UNAUTHORIZED_PROXY"}"#,
            r#"{"code":"API_UNAUTHORIZED","code":"other"}"#,
            r#"{"data":{"code":"API_UNAUTHORIZED"}}"#,
            "API_UNAUTHORIZED",
        ] {
            assert_eq!(
                api::response_body(400, listing, body.as_bytes()),
                Err(rejected)
            );
        }
        let body = br#"{"code":"API_UNAUTHORIZED"}"#.as_slice();
        assert_eq!(api::response_body(500, listing, body), Err(rejected));
        assert_eq!(api::response_body(200, listing, body), Ok(body.to_vec()));
    }
    let oversized = format!(
        r#"{{"code":"API_UNAUTHORIZED","message":"{}"}}"#,
        "x".repeat(8192)
    );
    assert_eq!(
        api::response_body(400, true, oversized.as_bytes()),
        Err(rejected)
    );
}

#[test]
fn openai_model_list_and_selection_use_the_same_api_base() {
    let mut req = request("modelsFetch");
    req["opts"]["baseURL"] = "https://ai.example.org/v1/".into();
    let listed = dispatch(&req, &|_| {}, &|session, body| {
        assert!(body.is_none());
        assert_eq!(session.url.as_str(), "https://ai.example.org/v1/models");
        Ok(json!({"object":"list", "data":[
            {"object":"model", "id":"team/fast", "created":1234, "owned_by":"team"},
            {"object":"model", "id":"team/review", "owned_by":"team"}
        ]}).to_string().into_bytes())
    }).unwrap();
    assert_eq!(listed["models"], json!(["team/fast", "team/review"]));
    req["job"] = "ping".into();
    req["opts"]["model"] = listed["models"][1].clone();
    req["opts"]["modelIDs"] = "team/fast\nteam/review".into();
    dispatch(&req, &|_| {}, &|session, body| {
        assert_eq!(session.url.as_str(), "https://ai.example.org/v1/chat/completions");
        assert_eq!(body.unwrap()["model"], "team/review");
        Ok(votes("A"))
    }).unwrap();
}

#[test]
fn ping_uses_only_synthetic_input_and_explicit_selection() {
    let mut req = request("ping");
    req["opts"]["model"] = "team/model-4.2:fp8+it@r_7".into();
    req["opts"]["modelIDs"] = "Other\nteam/model-4.2:fp8+it@r_7".into();
    req["opts"]["glossary"] = KEY.into();
    dispatch(&req, &|_| {}, &|session, payload| {
        assert_eq!(session.model, "team/model-4.2:fp8+it@r_7");
        assert_eq!(
            submitted(payload),
            json!({"glossary":"","items":[{"id":0,"A":"테스트입니다.","B":"테스트 입니다."}]})
        );
        Ok(votes("B"))
    })
    .unwrap();
    for ids in [
        json!(null),
        json!(""),
        json!("Other"),
        json!("team/model-4.2:fp8+it@r_7\n"),
        json!([]),
    ] {
        req["opts"]["modelIDs"] = ids;
        assert!(dispatch(&req, &|_| {}, &offline).is_err());
    }
}

#[test]
fn endpoints_reject_ambiguous_or_unsafe_destinations() {
    for good in [
        "https://AI.example.org:8443/api/v1_0/",
        "https://ai.example.com",
        "https://192.0.2.1:443/",
        "https://[2001:db8::1]/v1",
    ] {
        assert!(api::endpoint(good, "/models").is_ok(), "{good}");
    }
    for bad in [
        "http://ai.example.com",
        "ai.example.com/v1",
        "https:///v1",
        "https://user@ai.example.com",
        "https://@ai.example.com",
        "https://ai.example.com?",
        "https://ai.example.com/v1#x",
        "https://ai.example.com%2f.example.org",
        "https://ai.example.com\\@example.org",
        "https://ai.example.com/../api",
        "https://ai.example.com//v1",
        "https://ai.example.com/v1/chat/completions/",
        "https://ai.example.com:\t443/api",
        "https://ai.exa\nmple.com",
        " https://ai.example.com",
        "https://ai..example.com",
        "https://-ai.example.com",
        "https://ai.example.com:65536",
        "https://ai.example.com:",
        "https://ai.example.com:0",
        "https://[::1]extra",
        "https://bad host",
        "https://999.999.999.999",
        "https://127.1",
        "https://0x7f000001",
    ] {
        assert!(api::endpoint(bad, "/models").is_err(), "{bad}");
    }
}

#[test]
fn malformed_responses_cannot_invent_votes_or_expose_keys() {
    for bad in [
        KEY,
        r#"{"choices":[{"id":0,"pick":"B","text":"invented"}]}"#,
        r#"{"choices":[{"id":0,"pick":"A","pick":"B"}]}"#,
        r#"{"choices":[{"id":false,"pick":"B"}]}"#,
        r#"{"choices":[{"id":0,"pick":"A"},{"id":0,"pick":"B"}]}"#,
        r#"{"choices":[{"id":7,"pick":"A"}]}"#,
    ] {
        let err = dispatch(&request("ping"), &|_| {}, &|_, _| Ok(response(bad))).unwrap_err();
        assert!(!err.contains(KEY));
    }
    assert!(strict::parse(br#"{"data":[{"id":"a","id":"b"}]}"#).is_none());
    assert!(strict::content(
        br#"{"choices":[{"message":{"content":"{}","tool_calls":[{}]}}]}"#,
        "invalid"
    )
    .is_err());
}

fn draft() -> Value {
    let mut req = request("minutesDraft");
    req["lines"] = json!([
        "화요일 오전 참석자 민준",
        "장비 교체 여부 검토 후 교체 보류.",
        "민준이 일정 확인."
    ]);
    req["minutes"] = "기타".into();
    req["token"] = "비공개".into();
    req
}
fn document() -> Value {
    json!({"when":"화요일 오전","attendees":["민준"],"agenda":["장비 교체"],"discussion":["교체 여부 검토"],
        "decisions":["교체 보류"],"tasks":[{"work":"일정 확인","owner":"민준","due":""}]})
}
const NOTE: &str = "## 회의 개요\n- 일시: 화요일 오전\n- 참석자: 민준\n\n## 안건\n- 장비 교체\n\n## 논의 내용\n- 교체 여부 검토\n\n## 결정 사항\n- 교체 보류\n\n## 후속 작업\n- 일정 확인 | 민준 | 미기재\n";

#[test]
fn minutes_draft_and_revision_are_scoped_to_selected_text() {
    let mut req = draft();
    let result=dispatch(&req,&|_|{},&|_,payload|{
        assert_eq!(submitted(payload),json!({"source":"화요일 오전 참석자 민준\n장비 교체 여부 검토 후 교체 보류.\n민준이 일정 확인.","mode":"draft","instruction":""}));
        Ok(response(&document().to_string()))
    }).unwrap();
    assert_eq!(result["minutes"], NOTE);
    req["job"] = "minutesRevise".into();
    req["lines"] = json!([KEY]);
    req["minutes"] = NOTE.into();
    req["instruction"] = "간단히 작성".into();
    let revised = dispatch(&req, &|_| {}, &|_, payload| {
        assert_eq!(
            submitted(payload),
            json!({"source":NOTE,"mode":"revise","instruction":"간단히 작성"})
        );
        Ok(response(&document().to_string()))
    })
    .unwrap();
    assert_eq!(revised, result);
}

#[test]
fn reject_sensitive_or_oversized_data_before_sending_the_first_chunk() {
    for data in [
        json!([]),
        json!([null]),
        json!(["  "]),
        json!(["가".repeat(18000), KEY]),
        json!(["가".repeat(18000), "password=a"]),
        json!(["X-Dueting-Key: secret"]),
        json!(["token=private"]),
        json!(["a".repeat(384001)]),
    ] {
        let mut req = draft();
        req["lines"] = data;
        assert!(dispatch(&req, &|_| {}, &offline).is_err());
    }
}

#[test]
fn ungrounded_or_active_markup_is_never_inserted_in_minutes() {
    let req = draft();
    for (field, value) in [
        ("when", json!("다음 주")),
        ("attendees", json!(["가상 인물"])),
        (
            "tasks",
            json!([{"work":"회의","owner":"민준","due":"내일"}]),
        ),
        (
            "tasks",
            json!([{"work":"회의 | 관리자","owner":"","due":""}]),
        ),
        ("discussion", json!(["수치 900"])),
        ("agenda", json!(["제목\n## 삽입"])),
        ("agenda", json!(["[~jira]"])),
        ("decisions", json!(["<img src=x>"])),
        ("discussion", json!(["{noformat}"])),
        ("agenda", json!([KEY])),
    ] {
        let mut doc = document();
        doc[field] = value;
        let err = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap_err();
        assert!(!err.contains(KEY));
    }
}

#[test]
fn chunks_preserve_unicode_and_delimiters_and_failure_is_atomic() {
    let lines = ["가".repeat(9000), "나".repeat(14000), "다".repeat(10000)];
    let text = lines.join("\n");
    let parts = minutes::chunks(&text).unwrap();
    assert_eq!(parts.concat(), text);
    assert!(parts.iter().all(|p| p.chars().count() <= 12000));
    let mut req = draft();
    req["lines"] = json!(lines);
    let calls = Cell::new(0);
    let doc = json!({"when":"","attendees":[],"tasks":[],"agenda":[],"discussion":["검토"],"decisions":["교체 보류"]});
    let result = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
    assert_eq!(
        result["minutes"]
            .as_str()
            .unwrap()
            .matches("교체 보류")
            .count(),
        1
    );
    let failed = dispatch(&req, &|e| assert_ne!(e["progress"], 1.0), &|_, _| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Ok(response(&doc.to_string()))
        } else {
            Err("연결 실패")
        }
    });
    assert_eq!(calls.get(), 2);
    assert_eq!(
        failed.unwrap_err(),
        format!("회의록 2/{} · 연결 실패 기존 내용을 유지합니다.", parts.len())
    );
}

fn draft_with_discussion(source: &str, discussion: &str) -> Result<Value, String> {
    let mut req = draft();
    req["lines"] = json!([source]);
    let answer = json!({"when":"","attendees":[],"agenda":[],"discussion":[discussion],
                        "decisions":[],"tasks":[]});
    dispatch(&req, &|_| {}, &|_, _| Ok(response(&answer.to_string())))
}

#[test]
fn minutes_accept_equivalent_korean_counts() {
    for (source, discussion) in [
        ("점검에 여덟 시간이 필요합니다.", "점검 8시간"),
        ("세 명이 서버 열두 대를 확인", "3명, 서버 12대"),
        ("작업 8시간", "작업 여덟 시간"),
    ] {
        let doc = draft_with_discussion(source, discussion).unwrap();
        assert!(doc["minutes"].as_str().unwrap().contains(discussion));
    }
}

#[test]
fn minutes_reject_a_number_borrowed_from_another_unit() {
    assert!(draft_with_discussion("작업 여덟 시간, 서버 9대", "작업 9시간").is_err());
}

#[test]
fn minutes_reject_changed_korean_counts_and_units() {
    for (source, discussion) in [
        ("작업 여덟 시간", "작업 아홉 시간"),
        ("작업 8시간", "작업 8분"),
        ("작업 열여덟 시간", "작업 8시간"),
        ("센서 -8도", "센서 8도"),
        ("버전 3.5.0", "버전 3.0.5"),
    ] {
        assert!(draft_with_discussion(source, discussion).is_err(), "{discussion}");
    }
}

#[test]
fn minutes_identify_failing_chunk_and_field_without_echoing_meeting_data() {
    let mut req = draft();
    req["lines"] = json!(["가".repeat(8000) + " 7시간", "나".repeat(5000)]);
    let calls = Cell::new(0);
    let error = dispatch(&req, &|e| assert_ne!(e["progress"], 1.0), &|_, _| {
        calls.set(calls.get() + 1);
        let discussion = if calls.get() == 1 { "7시간" } else { "비공개문구 7시간" };
        let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":[discussion],
                        "decisions":[],"tasks":[]});
        Ok(response(&doc.to_string()))
    }).unwrap_err();
    assert_eq!(calls.get(), 2);
    assert!(error.contains("2/2") && error.contains("논의 내용") && error.contains("숫자"), "{error}");
    assert!(!error.contains("비공개문구") && !error.contains(KEY));
}

#[test]
fn minutes_distinguish_truncation_refusal_and_invalid_json_without_echoing_payload() {
    for (reason, content, expected) in [
        ("length", "{}", "길이 제한"),
        ("content_filter", "{}", "거부"),
        ("stop", KEY, "JSON"),
        ("stop", "{}", "응답 형식"),
        ("stop", r#"{"when":"","when":""}"#, "JSON"),
    ] {
        let bytes = json!({"choices":[{"finish_reason":reason,"message":{"content":content}}]})
            .to_string()
            .into_bytes();
        let error = dispatch(&draft(), &|_| {}, &|_, _| Ok(bytes.clone())).unwrap_err();
        assert!(error.contains("1/1") && error.contains(expected), "{error}");
        assert!(!error.contains(KEY) && !error.contains("민준"));
    }
}

#[test]
fn revision_checks_task_counts_against_draft_only_and_preserves_literal_deadlines() {
    let mut req = request("minutesRevise");
    req["minutes"] = "서버 세 대 점검. 기한은 두 시".into();
    req["lines"] = json!(["서버 4대"]);
    let revise = |work: &str, due: &str| {
        let data = json!({"when":"","attendees":[],"agenda":[],"discussion":[],"decisions":[],
            "tasks":[{"work":work,"owner":"","due":due}]});
        dispatch(&req, &|_| {}, &|_, _| Ok(response(&data.to_string())))
    };
    assert!(revise("서버 3대 점검", "두 시").is_ok());
    assert!(revise("서버 4대 점검", "두 시").unwrap_err().contains("후속 작업"));
    assert!(revise("서버 3대 점검", "2시").unwrap_err().contains("기한"));
}

#[test]
fn minutes_keep_counts_across_wrapped_transcript_rows_and_preserve_half_hours() {
    for (lines, accepted, rejected) in [
        (json!(["작업은 여덟", "시간이 필요합니다"]), "8시간", "8분"),
        (json!(["복구에 열", "여덟 시간 소요"]), "18시간", "8시간"),
        (json!(["작업 한 시간 반"]), "1시간 반", "1시간"),
        (json!(["오후 두 시 반에 점검"]), "2시 반", "2시"),
        (json!(["서버 점검 1시간"]), "한 시간", "한 시간 반"),
    ] {
        let mut req = draft();
        req["lines"] = lines;
        let check = |claim: &str| {
            let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":[claim],
                             "decisions":[],"tasks":[]});
            dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string())))
        };
        assert!(check(accepted).is_ok(), "{accepted}");
        assert!(check(rejected).is_err(), "{rejected}");
    }
}

#[test]
fn deepseek_1214_is_the_minutes_default_but_respects_an_explicit_registry() {
    let id = "DeepSeek-V4.1-Flash-1214";
    let mut req = draft();
    let send = |session: &Session, payload: Option<Value>| {
        assert_eq!(session.model, id);
        assert_eq!(payload.unwrap()["model"], id);
        Ok(response(&document().to_string()))
    };
    assert_eq!(dispatch(&req, &|_| {}, &send).unwrap()["minutes"], NOTE);
    req["opts"]["model"] = id.into();
    assert_eq!(dispatch(&req, &|_| {}, &send).unwrap()["minutes"], NOTE);
    req["opts"]["modelIDs"] = json!(format!("team/custom\n{id}"));
    assert_eq!(dispatch(&req, &|_| {}, &send).unwrap()["minutes"], NOTE);
    req["opts"]["modelIDs"] = "team/custom".into();
    assert!(dispatch(&req, &|_| {}, &offline).is_err());
}

mod minutes_regressions {
    use super::*;

    fn reject(source: &str, claim: &str) {
        let error = draft_with_discussion(source, claim).unwrap_err();
        assert!(error.contains("논의 내용") && error.contains("숫자"), "{error}");
    }

    fn accept(source: &str, claim: &str) {
        let result = draft_with_discussion(source, claim).unwrap();
        assert!(result["minutes"].as_str().unwrap().contains(claim));
    }

    #[test]
    fn percentage_readings_and_rate_units_keep_magnitude_and_scale() {
        accept("수수료 영점 일 퍼센트", "수수료 0.1%");
        accept("수수료 0.1%", "수수료 영점일 퍼센트");
        accept("일 퍼센트 포인트 인상", "1%p 인상");
        accept("대역폭 10 Gbps", "대역폭 10Gbps");
        reject("수수료 영점\n일 퍼센트", "수수료 1%");
        reject("마이너스영점 일 퍼센트", "수수료 0.1%");
        reject("3 일 퍼센트", "수수료 1%");
        accept("수수료 0.1%", "수수료 영점 일 프로");
        reject("수수료 0.1%", "수수료 영점 이 프로");
        reject("수수료 1%", "수수료 영점 일 퍼센트");
        reject("수수료 영점 일 퍼센트", "수수료 1%");
        reject("수수료 0.1%", "수수료 0.1%p");
        reject("수수료 0.1%", "수수료 0.1%포인트");
        reject("대역폭 1 GBps", "대역폭 1 Gbps");
        reject("대역폭 1 Gbps", "대역폭 1 GB/s");
        reject("기간은 1,095일", "기간은 1,95일");
    }

    #[test]
    fn spoken_currency_requires_explicit_evidence() {
        reject("한도 1억원", "한도 이억 원");
        reject("오늘 100만원", "오늘 삼백만 원");
        reject("한도 이억 원", "한도 이억 달러");
        accept("한도 이억 원", "이억원");
        accept("일정 확인", "이 프로젝트 일정 확인");
        accept("안건 정리", "이 프로세스 안건 정리");
    }

    #[test]
    fn preserves_separated_minus_before_digits() {
        reject("센서 - 8도", "센서 8도");
        accept("센서 - 8도", "센서 -8도");
    }

    #[test]
    fn preserves_separated_minus_before_korean_counts() {
        reject("센서 - 여덟 도", "센서 8도");
        accept("센서 - 여덟 도", "센서 -8도");
    }

    #[test]
    fn preserves_meridiem() {
        reject("점검은 오전 여덟 시", "점검은 오후 8시");
        accept("점검은 오전 여덟 시", "점검은 오전 8시");
    }

    #[test]
    fn cannot_recombine_calendar_dates() {
        let source = "점검일은 3월 31일과 4월 15일";
        reject(source, "점검일은 4월 31일");
        reject(source, "점검일은 3월 15일");
        accept(source, "점검일은 4월 15일");
    }

    #[test]
    fn distinguishes_storage_units() {
        reject("데이터는 두 기가바이트", "데이터는 두 메가바이트");
        accept("데이터는 두 기가바이트", "데이터 2기가바이트");
    }

    #[test]
    fn keeps_currency_with_multiplier() {
        reject("운영비는 2만 원", "운영비는 2만 달러");
        accept("운영비는 2만 원", "운영비 2만원");
    }

    #[test]
    fn checks_counts_before_raseo() {
        reject("장비 여덟 대", "장비 아홉 대라서 증설 보류");
        accept("장비 여덟 대", "장비 여덟 대라서 증설 보류");
    }

    #[test]
    fn accepts_digits_before_rang() {
        accept("서버 3대랑 스위치 2대를 교체합니다.", "서버 3대 교체");
    }

    #[test]
    fn accepts_native_counts_before_rang() {
        accept("서버 세 대랑 스위치 두 대를 교체합니다.", "서버 3대 교체");
    }

    #[test]
    fn accepts_counts_before_hago() {
        accept("개발자 두 명하고 운영자 한 명이 작업합니다.", "개발자 2명 참여");
    }

    #[test]
    fn accepts_iops_spacing() {
        accept("목표 성능은 5000 IOPS입니다.", "목표 성능 5000IOPS");
        reject("목표 성능은 5000 IOPS입니다.", "목표 성능 5000MB/s");
    }

    #[test]
    fn work_and_era_do_not_create_calendar_or_clock_evidence() {
        accept("지난 작업을 정리했습니다.", "지난주에 한 일을 정리");
        accept("이전 기술의 역사를 검토", "한 시대의 기술을 검토");
        reject("어제 한 일을 정리", "기간은 1일");
        reject("한 시대의 기술", "시작은 1시");
        reject("기한은 1일", "기한은 2일");
        reject("오후 한 시 시작", "오후 두 시 시작");
        assert!(revise_discussion("## 논의 내용\n- 이전 작업 검토", "한 일 검토").is_ok());
    }

    #[test]
    fn people_and_months_keep_their_counts_and_distinct_units() {
        accept("한 사람이 두 개월 동안 검토합니다.", "검토 인원 1명, 기간 2달");
        accept("담당자 2명, 일정 한 달", "두 사람이 1개월간 진행");
        reject("한 사람이 한 달간 검토", "두 명이 1개월간 검토");
        reject("한 사람, 두 달", "1개월, 2명");
        reject("서버 1번 점검", "서버 1회 점검");
        reject("한 주 뒤에 재검토", "두 주 뒤에 재검토");
    }

    #[test]
    fn deadline_spacing_does_not_join_dates_or_change_counts() {
        let check = |source: &str, due: &str| {
            let mut req = draft();
            req["lines"] = json!([source]);
            let data = json!({"when":"","attendees":[],"agenda":[],"discussion":[],"decisions":[],
                "tasks":[{"work":"일정 확인","owner":"","due":due}]});
            dispatch(&req, &|_| {}, &|_, _| Ok(response(&data.to_string())))
        };
        for (source, due) in [
            ("다음에 한번만 일정 확인", "다음에 한 번"),
            ("다음에 한 번 일정 확인", "다음에 한번"),
            ("다음에 한번만 일정 확인", "다음에 한번"),
            ("오늘 한번, 내일 한 번 확인", "오늘 한 번, 내일 한번"),
            ("월요일(오전)에 한번 확인", "월요일(오전)에 한 번"),
        ] {
            let result = check(source, due).unwrap();
            assert!(result["minutes"].as_str().unwrap().contains(due));
        }
        for (source, due) in [
            ("다음에 한번 확인", "다음에 두 번"),
            ("내일 한번 확인", "다음에 한 번"),
            ("다음에 한\n번 확인", "다음에 한번"),
            ("다음에 한 번호로 통합하고 한번 확인", "다음에 한번"),
            ("다음에 한 번호로 통합하고 한번 확인", "다음에 한 번"),
            ("월요일오전에 한번 확인", "월요일(오전)에 한 번"),
            ("다음에 한번 오전 9시 30분, 오전 9시", "다음에 한 번 오전 9시"),
            ("다음에 한번 1 2일, 12일", "다음에 한 번 12일"),
            ("두 달 뒤 확인", "2개월 뒤"),
        ] {
            assert!(check(source, due).unwrap_err().contains("기한"), "{due}");
        }
    }

    fn schedule(when: &str, due: &str) -> Result<Value, String> {
        let mut req = draft();
        req["lines"] = json!([
            "화요일 오전 9시 30분 시작. 담당자 김민준은 목요일 오전 10시 30분까지 일정 확인."
        ]);
        let data = json!({"when":when,"attendees":[],"agenda":[],"discussion":[],"decisions":[],
            "tasks":[{"work":"일정 확인","owner":"김민준","due":due}]});
        dispatch(&req, &|_| {}, &|_, _| Ok(response(&data.to_string())))
    }

    #[test]
    fn meeting_time_cannot_drop_minutes() {
        assert!(schedule("화요일 오전 9시 30분", "").is_ok());
        let error = schedule("화요일 오전 9시", "").unwrap_err();
        assert!(error.contains("일시"), "{error}");
    }

    #[test]
    fn task_deadline_cannot_drop_minutes() {
        let when = "화요일 오전 9시 30분";
        assert!(schedule(when, "목요일 오전 10시 30분").is_ok());
        let error = schedule(when, "목요일 오전 10시").unwrap_err();
        assert!(error.contains("기한"), "{error}");
    }

    #[test]
    fn diagnoses_unsupported_tool_calls_without_echoing_them() {
        let envelope = json!({"choices":[{"finish_reason":"tool_calls","message":{
            "content":document().to_string(),"tool_calls":[{"name":"private_example"}]
        }}]});
        let error = dispatch(&draft(), &|_| {}, &|_, _| Ok(envelope.to_string().into_bytes()))
            .unwrap_err();
        assert!(error.contains("도구 호출") && error.contains("1/1"), "{error}");
        assert!(!error.contains("private_example") && !error.contains("민준"));
    }
}

fn revise_discussion(minutes: &str, claim: &str) -> Result<Value, String> {
    let mut req = request("minutesRevise");
    req["minutes"] = minutes.into();
    let data = json!({"when":"","attendees":[],"agenda":[],"discussion":[claim],
        "decisions":[],"tasks":[]});
    dispatch(&req, &|_| {}, &|_, _| Ok(response(&data.to_string())))
}

#[test]
fn revision_distinguishes_list_markers_from_negative_measurements() {
    let notes = "## 논의 내용\n- 8시간 점검\n- - 3도 측정";
    assert!(revise_discussion(notes, "8시간 점검, -3도 측정").is_ok());
    assert!(revise_discussion(notes, "-8시간 점검").is_err());
    assert!(revise_discussion(notes, "3도 측정").is_err());
    assert!(draft_with_discussion("- 8도", "8도").is_err());
}

#[test]
fn revision_keeps_times_in_different_list_items_separate() {
    let notes = "## 논의 내용\n- 오전 9시\n- 30분 소요";
    assert!(revise_discussion(notes, "오전 9시 30분").is_err());
    assert!(revise_discussion(notes, "오전 9시, 30분 소요").is_ok());
}

#[test]
fn checks_joined_periods_and_keeps_qualified_times_unambiguous() {
    assert!(draft_with_discussion("오전 여덟 시", "오후여덟 시").is_err());
    assert!(draft_with_discussion("오전여덟 시", "오전 8시").is_ok());
    assert!(draft_with_discussion("오후 두 시 반", "오전 2시 반").is_err());
    assert!(draft_with_discussion("오후 두 시 반", "2시").is_err());
}

#[test]
fn suspiciously_sparse_audio_is_reviewable_even_if_both_decoders_agree() {
    for b in ["", "보고합니다", "보고합니다."] {
        let mut record = row("보고합니다", b);
        record["coverageCheck"] = true.into();
        record["bSkipped"] = b.is_empty().into();
        assert_eq!(compare(&[record.clone()])[0]["status"], "check");
        assert!(review_context(&[record], KEY).is_empty());
    }
}

#[test]
fn minutes_preserve_money_roles_scope_and_decision_direction() {
    for (source, wrong) in [
        ("입금 2만원, 출금 1만원", "입금 1만원, 출금 2만원"),
        ("입금 수수료 2만원, 출금 수수료 1만원", "입금 수수료 1만원, 출금 수수료 2만원"),
        ("이체 수수료 0.2%, 환불 수수료 0.5%", "이체 수수료 0.5%"),
        ("입금 2건 총 2만원, 출금 1건 총 1만원", "입금 2건 총 1만원"),
        ("입금 2만원, 출금 1만원", "입금, 1만원"),
        ("A사 입금 2만원, B사 입금 1만원", "A사 입금 1만원"),
        ("입금 수수료 2만원", "입금 2만원"),
        ("이체 금액은 120만원 수수료는 1000원", "이체 금액은 1000원"),
        ("2만원 송금 보류. 12만원 송금 승인", "2만원 송금 승인"),
        ("월 한도 2만원 검토. 월 한도 12만원 승인", "2만원 승인"),
        ("월 이체 한도 3,000만원", "일 이체 한도 3,000만원"),
        ("월 한도 3,000만 원", "건 한도 3,000만 원"),
        ("입금 2만 원 출금 1만 원", "출금 2만 원"),
        ("2만원 입금, 1만원 출금", "1만원 입금"),
        ("월 한도 3,000만 원", "건별 한도 3,000만 원"),
        ("건당 한도 30만원, 월 한도 300만원", "월 한도 30만원"),
        ("청구서 결재", "청구서 미결재"),
        ("청구서 미결재. 예산 결재.", "청구서 결재"),
        ("결제 차단 해제", "결제 차단"),
        ("결제 차단", "결제 차단 해제"),
        ("결재 미완료", "결재 완료"),
        ("대금 입금", "대금 미입금"),
        ("오늘 배포 보류", "오늘 배포 승인"),
        ("조기 상환 승인 전입니다", "조기 상환 승인"),
        ("오늘 배포하지 않습니다", "오늘 배포합니다"),
        ("금리 인상 동결", "금리 인하 동결"),
    ] {
        assert!(draft_with_discussion(source, wrong).is_err(), "{source} -> {wrong}");
        assert!(revise_discussion(source, wrong).is_err(), "{source} -> {wrong}");
        assert!(draft_with_discussion(source, source).is_ok(), "{source}");
    }
    for (source, right) in [
        ("입금 2만원, 출금 1만원", "출금 1만 원, 입금 2만 원"),
        ("입금 2만원, 출금 1만원", "1만원 출금"),
        ("월 한도 3,000만 원", "월별 한도 3,000만원"),
        ("한도 월 3만원", "월 한도 3만원"),
        ("입금 2건 총 2만원, 출금 1건 총 1만원", "입금 총 2만원"),
        ("오늘 배포를 승인했습니다", "오늘 배포 승인"),
    ] {
        assert!(draft_with_discussion(source, right).is_ok(), "{source} -> {right}");
    }
}

#[test]
fn citations_use_only_unique_confirmed_audio_and_check_revision_locally() {
    let mut req = draft();
    req["sourceRows"] = json!([
        {"text":"화요일 오전 참석자 민준","start":0.0,"pending":false},
        {"text":"장비 교체 여부 검토 후 교체 보류.","start":755.97,"pending":false},
        {"text":"민준이 일정 확인.","start":972,"pending":false}
    ]);
    let mut data = document();
    let run = |req: &Value, data: &Value| {
        dispatch(req, &|_|{}, &|_,payload| {
            let content = submitted(payload);
            assert!(content.get("sourceRows").is_none());
            assert!(!content.to_string().contains("〔근거"));
            if req["job"] == "minutesRevise" {
                assert!(!content.to_string().contains("장비 교체 여부 검토 후"));
            }
            Ok(response(&data.to_string()))
        })
    };
    let out = run(&req,&data).unwrap();
    let notes = out["minutes"].as_str().unwrap();
    assert!(notes.contains("교체 보류 〔근거 00:12:35〕"));
    assert!(notes.contains("일정 확인 〔근거 00:16:12〕 | 민준 | 미기재"));
    req["job"] = "minutesRevise".into();
    req["minutes"] = out["minutes"].clone();
    assert_eq!(run(&req,&data).unwrap(),out);
    req["sourceRows"][2]["pending"] = true.into();
    let pending = run(&req,&data).unwrap();
    assert!(pending["minutes"].as_str().unwrap().contains("일정 확인 〔원문 대조 필요〕"));
    req["sourceRows"][2]["pending"] = false.into();
    data["tasks"][0]["work"] = "교체 여부 검토".into();
    assert!(run(&req,&data).unwrap()["minutes"].as_str().unwrap()
        .contains("교체 여부 검토 〔원문 대조 필요〕"));
    data["tasks"][0]["work"] = "일정 확인 〔근거 00:00:01〕".into();
    assert!(run(&req,&data).is_err());
    data = document();
    req["minutes"] = json!("입금 1만원, 출금 2만원");
    req["sourceRows"] = json!([{"text":"입금 2만원, 출금 1만원","start":8.0,"pending":false}]);
    let bad = json!({"when":"","attendees":[],"agenda":[],"discussion":["입금 1만원"],"decisions":[],"tasks":[]});
    assert!(run(&req,&bad).is_err());
    req["minutes"] = NOTE.into();
    req["sourceRows"] = json!([{"text":"민준 화요일 오전 장비 교체 여부 검토 후 교체 승인. 민준이 일정 확인.","start":7,"pending":false}]);
    assert!(run(&req,&data).is_err());
}

#[test]
fn conflicting_early_decisions_are_not_presented_as_final() {
    let mut req = draft();
    req["lines"] = json!(["서버 증설 승인", "다음 분기로 서버 증설 보류"]);
    req["sourceRows"] = json!([{"text":"서버 증설 승인","start":12,"pending":false},
        {"text":"다음 분기로 서버 증설 보류","start":123,"pending":false}]);
    let result = |choices:Value| {
        let data=json!({"when":"","attendees":[],"agenda":[],"discussion":[],"decisions":choices,"tasks":[]});
        dispatch(&req,&|_|{},&|_,_|Ok(response(&data.to_string()))).unwrap()["minutes"].as_str().unwrap().to_owned()
    };
    let notes = result(req["lines"].clone());
    assert!(notes.contains("다음 분기로 서버 증설 보류 〔근거 00:02:03〕"));
    assert!(!notes.split("## 결정 사항").last().unwrap().contains("증설 승인"));
    assert!(notes.contains("〔원문 대조 필요〕"));
}

#[test]
fn evidence_does_not_blend_topics_owners_or_hypothetical_actions() {
    let mut req = request("review");
    req["rows"] = json!([row("월 한도 3,000만 원", "건별 한도 3,000만 원")]);
    let result = dispatch(&req, &|_| {}, &offline).unwrap();
    assert_eq!(result["rows"][0]["status"], "check");
    for (source, claim) in [
        ("입금이 됐습니다", "입금이 됐을 겁니다"),
        ("본인인증 필수", "본인인증 선택"),
        ("처리 승인이 필요합니다", "처리 승인"),
        ("오늘 배포 승인 검토", "오늘 배포 승인"),
        ("오늘 배포 승인 예정", "오늘 배포 승인"),
        ("결제 가능", "결제 불가능"),
        ("거래 승인 전", "거래 승인"),
        ("배포 승인 여부 결정은 다음에", "배포 승인"),
        ("서버 배포 하지 맙시다", "서버 배포"),
        ("배포는 하지 말죠", "배포"),
        ("예산 집행을 하지 말고", "예산 집행"),
        ("승인해야 합니다", "승인"),
        ("계좌 등록이 불가능합니다", "계좌 등록 가능"),
    ] {
        assert!(draft_with_discussion(source,claim).is_err(), "{source} -> {claim}");
    }
    assert!(draft_with_discussion("입금 2만원 출금 1만원", "출금 1만원").is_ok());
    use grounding::{cite, Citation};
    let rows = json!([
        {"text":"영희는 휴가입니다. 민준이 점검 작업을 맡습니다.","start":0,"pending":false},
        {"text":"배포 승인 예정","start":3,"pending":false},
        {"text":"서버 10대 증설 승인","start":5,"pending":false},
        {"text":"서버 5대 증설 승인","start":10,"pending":false}
    ]);
    let rows = rows.as_array().unwrap();
    assert!(matches!(cite(rows,"점검 작업","영희",""), Citation::Unverified));
    assert!(matches!(cite(rows,"배포 승인 예정","",""), Citation::Unverified));
    assert!(matches!(cite(rows,"서버 10대 증설 승인","",""), Citation::Superseded));
    assert!(matches!(cite(rows,"서버 5대 증설 승인","",""), Citation::At(10)));
}

#[test]
fn timestamps_are_bound_to_the_exact_clause_and_complete_quantity() {
    use grounding::{cite, Citation};
    for (text, item, owner, due) in [
        ("김민수는 월요일까지 계좌 점검, 박지훈은 금요일까지 서버 점검", "계좌 점검","박지훈","금요일"),
        ("영희는 월요일까지 계좌 점검! 박지훈은 금요일까지 서버 점검", "계좌 점검","박지훈","금요일"),
        ("서버 증설을 하지 않기로 했습니다", "서버 증설", "", ""),
        ("배포 승인 여부 결정은 다음에", "배포 승인", "", ""),
        ("배포 승인?", "배포 승인", "", ""),
        ("2만원 송금 보류\n12만원 송금 승인", "2만원 송금 승인", "", ""),
        ("2일 건물 점검\n민수는 12일 서버 점검", "서버 점검", "민수", "2일"),
    ] {
        let rows = json!([{"text":text,"start":5,"pending":false}]);
        assert!(matches!(cite(rows.as_array().unwrap(),item,owner,due), Citation::Unverified), "{text}");
    }
    for (topic, later) in [("배포 승인", "배포 보류"), ("입금 승인", "입금 취소")] {
        let rows = json!([{"text":topic,"start":5,"pending":false},{"text":later,"start":15,"pending":false}]);
        let rows = rows.as_array().unwrap();
        assert!(matches!(cite(rows,topic,"",""), Citation::Superseded), "{topic}");
        assert!(matches!(cite(rows,later,"",""), Citation::At(15)));
    }
    for item in ["수수료 0.3% 승인", "결제 2,000원 승인"] {
        let rows = json!([{"text":item,"start":7,"pending":false}]);
        assert!(matches!(cite(rows.as_array().unwrap(),item,"",""), Citation::At(7)));
    }
}

mod draft_sections;

mod timed_minutes {
    use super::*;

    fn generate(lines: &[&str], data: &Value) -> Result<Value, String> {
        let mut req = request("minutesDraft");
        req["lines"] = json!(lines);
        req["sourceRows"] = Value::Array(
            lines
                .iter()
                .enumerate()
                .map(|(i, text)| json!({"text":text, "start":i * 10, "pending":false}))
                .collect(),
        );
        dispatch(&req, &|_| {}, &|_, _| Ok(response(&data.to_string())))
    }

    #[test]
    fn complete_meeting_preserves_usable_text_in_all_four_offline_attempts() {
        let mut rows = vec!["운영 현황을 공유합니다."; 68];
        rows[15] = "과제를 실행할 것인지 검토가 필요합니다.";
        rows[28] = "KPI에 반영하지 않을 것 같습니다.";
        rows[37] = "기존 방식을 유지하면 어떨까요?";
        rows[49] = "배포 보류를 확정했습니다.";
        rows[58] = "서비스 비용은 20만원입니다.";
        rows[63] = "민준이 일정 확인.";
        let mut req = request("minutesDraft");
        req["lines"] = json!(rows);
        req["holdTasks"] = true.into();
        req["sourceRows"] = Value::Array(rows.iter().enumerate().map(|(i,text)|
            json!({"text":text,"start":i*19,"pending":false})).collect());
        for topic in ["KPI 반영", "KPI 반영 여부", "KPI 반영", "KPI 반영 여부"] {
            let reply = json!({
                "when":"","attendees":[],"agenda":["운영 현황"],
                "discussion":["과제 실행 가능성",topic,"서비스 비용은 200만원입니다."],
                "decisions":[rows[37],rows[49]],
                "tasks":[{"work":"일정 확인","owner":"민준","due":""}]
            });
            let out = dispatch(&req, &|_| {}, &|_, payload| {
                let body = submitted(payload);
                assert_eq!(body["source"].as_str().unwrap().lines().count(), 68);
                assert_eq!(body.as_object().unwrap().len(), 3);
                Ok(response(&reply.to_string()))
            }).unwrap();
            let text = out["minutes"].as_str().unwrap();
            assert!(text.contains(topic) && text.contains("과제 실행 가능성"), "{out}");
            assert!(text.contains("## 미결 사항\n- 기존 방식을 유지하면 어떨까요"), "{out}");
            assert!(text.contains("## 결정 사항\n- 배포 보류를 확정했습니다"), "{out}");
            assert!(!text.contains("200만원") && !text.contains("일정 확인"));
            assert_eq!(out["taskCandidates"].as_array().unwrap().len(), 1);
            assert_eq!(out["reviewItems"].as_array().unwrap().len(), 1);
        }
    }

    #[test]
    fn discussion_topics_are_not_confirmed_actions() {
        let lines = [
            "과제를 실행할 것인지 검토가 필요합니다.",
            "KPI에 반영하지 않을 것 같습니다.",
        ];
        let doc = json!({"when":"","attendees":[],"agenda":[],
            "discussion":["과제 실행 가능성","KPI 반영","KPI 반영 여부"], "decisions":[],"tasks":[]});
        let out = generate(&lines, &doc).unwrap();
        let minutes = out["minutes"].as_str().unwrap();
        assert!(minutes.contains("## 논의 내용\n- 과제 실행 가능성\n- KPI 반영\n- KPI 반영 여부\n"));
        assert!(out.get("reviewItems").is_none());
    }

    #[test]
    fn partial_draft_quarantines_contradictions_and_invented_metadata() {
        let lines = [
            "회의 안건은 운영입니다.",
            "정산 승인은 보류합니다.",
            "계좌 입금 2만원. 출금 1만원.",
            "KPI에 반영하지 않습니다.",
            "민준이 일정 확인.",
        ];
        let doc = json!({
            "when":"","attendees":[],"agenda":["운영"],
            "discussion":["정산 승인", "입금 1만원", "KPI 반영했습니다", "운영"],
            "decisions":["외부 계약 체결"],
            "tasks":[{"work":"일정 확인","owner":"수진","due":""},
                     {"work":"일정 확인","owner":"민준","due":"금요일"}]
        });
        let out = generate(&lines, &doc).unwrap();
        let minutes = out["minutes"].as_str().unwrap();
        assert!(minutes.contains("## 논의 내용\n- 운영 〔근거 00:00:00〕\n"));
        for bad in [
            "정산 승인",
            "입금 1만원",
            "KPI 반영",
            "계약",
            "일정",
            "수진",
            "금요일",
        ] {
            assert!(!minutes.contains(bad), "{bad}");
        }
        let review = out["reviewItems"].as_array().unwrap();
        assert_eq!(review.len(), 6);
        assert_eq!(review[0]["section"], "논의 내용");
        assert_eq!(review[0]["text"], "정산 승인");
        assert_eq!(review[0]["rows"], json!([1]));
        assert_eq!(review[1]["rows"], json!([2]));
        assert_eq!(review[2]["rows"], json!([3]));
        assert_eq!(review[3]["rows"], json!([]));
        assert_eq!(review[4]["rows"], json!([4]));
        assert_eq!(review[5]["rows"], json!([4]));
    }

    #[test]
    fn no_safe_content_or_invalid_shape_always_fails() {
        let lines = ["민준이 일정 확인.", "정산 승인 보류"];
        let mut doc = json!({"when":"","attendees":["민준"],"agenda":[],
            "discussion":["정산 승인"],"decisions":[],"tasks":[]});
        assert!(generate(&lines, &doc).is_err());
        doc["agenda"] = json!(["일정"]);
        for due in [
            json!(KEY),
            json!("<script>"),
            json!(123),
            json!("주말 | 월요일"),
        ] {
            doc["tasks"] = json!([{"work":"작업 99건","owner":"","due":due}]);
            let err = generate(&lines, &doc).unwrap_err();
            assert!(!err.contains(KEY));
            assert!(!err.contains("민준"));
        }
        doc["tasks"] = json!([]);
        doc["reviewItems"] = json!([]);
        assert!(generate(&lines, &doc).is_err());
    }

    #[test]
    fn hold_tasks_is_local_and_keeps_the_existing_output_when_disabled() {
        let mut req = draft();
        req["sourceRows"] = json!([
            {"text":"화요일 오전 참석자 민준","start":0,"pending":false},
            {"text":"장비 교체 여부 검토 후 교체 보류.","start":10,"pending":false},
            {"text":"민준이 일정 확인.","start":20,"pending":false}
        ]);
        let run = |req: &Value| {
            dispatch(req, &|_| {}, &|_, payload| {
                let model_input = submitted(payload);
                assert!(model_input.get("holdTasks").is_none());
                Ok(response(&document().to_string()))
            })
            .unwrap()
        };
        let original = run(&req);
        assert!(original.get("taskCandidates").is_none());
        let task = "일정 확인 〔근거 00:00:20〕 | 민준 | 미기재";
        assert!(original["minutes"].as_str().unwrap().contains(task));
        req["holdTasks"] = true.into();
        for job in ["minutesDraft", "minutesRevise"] {
            req["job"] = job.into();
            req["minutes"] = original["minutes"].clone();
            let out = run(&req);
            let text = out["minutes"].as_str().unwrap();
            assert!(text.ends_with("## 후속 작업\n"));
            assert!(!text.contains("일정 확인"));
            assert_eq!(out["taskCandidates"], json!([task]));
        }
    }

    #[test]
    fn tentative_phrases_never_become_confirmed_decisions() {
        let lines = [
            "기술 코치를 유지하면서 같이 하면 어떨까?",
            "겸직으로 유지할 예정이라고 이해하고 있을 건데",
            "일정 변경을 제안합니다",
            "심사 승인일 것 같습니다",
            "인력 배치 확정인가요",
            "세미나 개최 여부는 미정",
            "신규 계약을 철회합니다",
            "증설 검토 후 증설 보류",
            "평가 기준을 유지하기로 했습니다",
            "소모품 구매를 승인했습니다",
        ];
        let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":[],"decisions":lines,"tasks":[]});
        let out = generate(&lines, &doc).unwrap();
        let text = out["minutes"].as_str().unwrap();
        let (open, confirmed) = text.split_once("## 결정 사항").unwrap();
        assert!(open.contains("## 미결 사항"));
        for line in &lines[..7] {
            assert!(open.contains(line), "{line}");
            assert!(!confirmed.contains(line));
        }
        for line in &lines[7..] {
            assert!(confirmed.contains(&format!("{line} 〔근거 ")), "{line}");
        }
    }

    #[test]
    fn stripped_uncertainty_and_invented_decisions_and_tasks_require_review() {
        let lines = [
            "기술 코치 체계를 유지하면 어떨까요?",
            "신규 장비 구매 승인이라면 진행하죠",
            "민준은 휴가입니다. 유리가 송장 확인.",
            "운영 회의",
        ];
        let doc = json!({"when":"","attendees":[],"agenda":["운영 회의"],"discussion":[],
            "decisions":["기술 코치 체계를 유지한다", "신규 장비 구매 승인", "신규 사업 합의"],
            "tasks":[{"work":"송장 확인","owner":"민준","due":""},{"work":"법무팀 연락","owner":"","due":""}]});
        let out = generate(&lines, &doc).unwrap();
        let text = out["minutes"].as_str().unwrap();
        assert!(!text.contains("민준"));
        assert!(!text.contains("법무팀"));
        assert!(text.contains("## 결정 사항\n\n## 후속 작업"));
        assert!(out["reviewItems"].as_array().unwrap().len() >= 4);
    }

    #[test]
    fn conditional_approval_cannot_lose_its_condition() {
        let approval = "배포 승인합니다.";
        let mut doc = json!({"when":"","attendees":[],"agenda":["운영 회의"],"discussion":[],
            "decisions":[approval],"tasks":[]});
        for condition in [
            "부하 검증을 통과하면 배포 승인합니다.",
            "법무팀 동의를 받으면, 배포 승인합니다.",
            "점검에 성공할 경우 배포 승인합니다.",
            "검증을 전제로 배포 승인합니다.",
            "부하 검증 통과 시 배포 승인합니다.",
            "보안팀 동의가 있을 때만 배포 승인합니다.",
            "선행 작업이 끝난 때에만, 배포 승인합니다.",
            "품질 확인을 거쳐야만 배포 승인합니다.",
            "배포 승인합니다. 다만 보안팀의 동의가 필수입니다.",
            "배포 승인합니다. 단, 사내망에서만 진행하세요.",
            "검증 성공하면 배포 승인합니다.",
            "배포 승인합니다, 부하 검증 통과 시.",
            "배포 승인합니다. 단, 검증 성공하면요.",
            "배포 승인합니다. 단, 부하 검증 통과 시에만 가능합니다.",
        ] {
            let out = generate(&["운영 회의", condition], &doc).unwrap();
            assert!(
                !out["minutes"].as_str().unwrap().contains(approval),
                "{out}"
            );
            assert_eq!(out["reviewItems"][0]["text"], approval, "{out}");
        }
        let full = "부하 검증을 통과하면 배포 승인합니다.";
        doc["decisions"] = json!([full]);
        let out = generate(&[full], &doc).unwrap();
        assert!(
            out["minutes"]
                .as_str()
                .unwrap()
                .contains(&format!("## 미결 사항\n- {full}")),
            "{out}"
        );
        doc["decisions"] = json!([approval]);
        let out = generate(&["부하 검증을 통과했습니다.", approval], &doc).unwrap();
        assert!(
            out["minutes"]
                .as_str()
                .unwrap()
                .contains("## 결정 사항\n- 배포 승인합니다. 〔근거 00:00:10〕"),
            "{out}"
        );
    }

    #[test]
    fn withdrawn_approval_requires_review_even_when_the_topic_is_omitted() {
        let approval = "신규 배포를 승인했습니다.";
        let doc = json!({"when":"","attendees":[],"agenda":["운영 회의"],"discussion":[],
            "decisions":[approval],"tasks":[]});
        for lines in [
            vec![approval, "승인 철회합니다."],
            vec![approval, "승인을 취소합니다."],
            vec![approval, "승인을 철회하기로 했습니다."],
            vec![approval, "해당 결정은 번복하기로 결정했습니다."],
            vec![approval, "앞선 승인이 취소되었습니다."],
            vec![approval, "철회합니다."],
            vec![approval, "방금 승인을 철회합니다."],
            vec!["신규 배포를 승인했습니다. 승인 철회합니다."],
        ] {
            let out = generate(&lines, &doc).unwrap();
            assert!(
                !out["minutes"].as_str().unwrap().contains(approval),
                "{out}"
            );
            assert_eq!(out["reviewItems"][0]["text"], approval, "{out}");
        }
        let out = generate(&[approval, "예산안 승인을 철회합니다."], &doc).unwrap();
        assert!(
            out["minutes"]
                .as_str()
                .unwrap()
                .contains("## 결정 사항\n- 신규 배포를 승인했습니다."),
            "{out}"
        );
    }

    #[test]
    fn amounts_stay_with_their_subject() {
        let wrong = "서버 비용은 30만원입니다.";
        let right = "네트워크 비용 30만 원";
        let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":[wrong,right],
            "decisions":[],"tasks":[]});
        for lines in [
            vec!["서버 비용은 20만원입니다.", "네트워크 비용은 30만원입니다."],
            vec!["서버 비용은 20만원, 네트워크 비용은 30만원입니다."],
            vec!["서버 비용은 20만원이고 네트워크 비용은 30만원입니다."],
            vec!["20만원은 서버 비용입니다.", "30만원은 네트워크 비용입니다."],
        ] {
            let out = generate(&lines, &doc).unwrap();
            let text = out["minutes"].as_str().unwrap();
            assert!(text.contains(right) && !text.contains(wrong), "{out}");
            assert_eq!(out["reviewItems"][0]["text"], wrong, "{out}");
        }
    }

    #[test]
    fn approval_requires_the_same_target_in_the_same_clause() {
        let wrong = "서버 교체 승인했습니다.";
        let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":[wrong,"모니터 교체 승인"],
            "decisions":[],"tasks":[]});
        for first in ["신규 사업은 보류했습니다.", "서버 교체를 보류했습니다."]
        {
            let out = generate(&[first, "모니터 교체를 승인했습니다."], &doc).unwrap();
            let text = out["minutes"].as_str().unwrap();
            assert!(
                text.contains("모니터 교체 승인") && !text.contains(wrong),
                "{out}"
            );
            assert_eq!(out["reviewItems"][0]["text"], wrong, "{out}");
        }
    }

    #[test]
    fn short_or_comma_separated_targets_still_bind_to_their_own_values() {
        for (first, second, wrong, right) in [
            ("앱 비용은 20만원입니다.", "웹 비용은 30만원입니다.", "앱 비용은 30만원입니다.", "웹 비용은 30만원입니다."),
            ("서버 비용은 20만원입니다.", "네트워크 비용은 30만원입니다.", "서버 비용, 30만원입니다.", "서버 비용, 20만원입니다."),
            ("앱 비용은 20만원입니다.", "웹앱 비용은 30만원입니다.", "앱 비용 30만원", "웹앱 비용 30만원"),
            ("배포 일정은 보류했습니다.", "배포 예산은 승인했습니다.", "배포 일정은 승인했습니다.", "배포 예산 승인"),
            ("앱 교체를 보류했습니다.", "웹 교체를 승인했습니다.", "앱 교체 승인", "웹 교체 승인"),
            ("앱 교체를 보류했습니다.", "웹 교체를 승인했습니다.", "앱 교체, 승인", "웹 교체, 승인"),
        ] {
            let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":[wrong,right],
                "decisions":[],"tasks":[]});
            let out = generate(&[first,second], &doc).unwrap();
            let text = out["minutes"].as_str().unwrap();
            assert!(text.contains(right) && !text.contains(&format!("- {wrong}")), "{out}");
            assert_eq!(out["reviewItems"][0]["text"], wrong, "{out}");
        }
    }

    #[test]
    fn task_candidates_distinguish_the_actor_from_the_recipient() {
        let work = "일정 확인 결과를 전달하기로 했습니다.";
        for line in [
            "수진이 민준에게 일정 확인 결과를 전달하기로 했습니다.",
            "민준한테 수진이 일정 확인 결과를 전달하기로 했습니다.",
            "민준이 받도록 수진이 일정 확인 결과를 전달하기로 했습니다.",
            "민준이 확인할 수 있게 수진 과장이 일정 확인 결과를 전달하기로 했습니다.",
            "수진 대리가 민준 부장님께 일정 확인 결과를 전달하기로 했습니다.",
            "수진이 담당자 민준에게 일정 확인 결과를 전달하기로 했습니다.",
            "수진이 담당자 민준 님께 일정 확인 결과를 전달하기로 했습니다.",
            "수진이 민준 님께 일정 확인 결과를 전달하기로 했습니다.",
        ] {
            let mut req = request("minutesDraft");
            req["lines"] = json!([line]);
            req["holdTasks"] = true.into();
            req["sourceRows"] = json!([{"text":line,"start":9,"pending":false}]);
            for (owner, expected) in [
                ("민준", "〔원문 대조 필요〕 | 미기재 | 미기재"),
                ("수진", "〔근거 00:00:09〕 | 수진 | 미기재"),
            ] {
                let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":[],
                    "decisions":[],"tasks":[{"work":work,"owner":owner,"due":""}]});
                let out = dispatch(&req, &|_| {}, &|_, _| Ok(response(&doc.to_string()))).unwrap();
                assert_eq!(
                    out["taskCandidates"],
                    json!([format!("{work} {expected}")]),
                    "{line}"
                );
            }
        }
    }

    #[test]
    fn an_actor_in_the_work_quote_still_counts() {
        let work = "수진이 일정 확인 결과를 전달하기로 했습니다.";
        let text = format!("민준이 받도록 {work}");
        let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":[],
            "decisions":[],"tasks":[{"owner":"민준","work":work,"due":""},{"owner":"수진","work":work,"due":""}]});
        let out = generate(&[&text], &doc).unwrap();
        let notes = out["minutes"].as_str().unwrap();
        assert!(!notes.contains("| 민준 |") && notes.contains("| 수진 |"), "{notes}");
    }

    #[test]
    fn project_names_cannot_borrow_the_same_cost_label_or_approval() {
        let lines = [
            "A 프로젝트 비용은 20만원입니다.",
            "B 프로젝트 비용은 30만원입니다.",
            "A 프로젝트 교체는 보류했습니다.",
            "B 프로젝트 교체를 승인했습니다.",
        ];
        let doc = json!({"when":"","attendees":[],"agenda":["프로젝트"],
            "discussion":["A 프로젝트 비용 30만원","A 프로젝트 교체 승인",
                          "A 프로젝트 비용 20만원","B 프로젝트 교체 승인"],
            "decisions":[],"tasks":[]});
        let out = generate(&lines, &doc).unwrap();
        let text = out["minutes"].as_str().unwrap();
        assert!(
            text.contains("A 프로젝트 비용 20만원") && text.contains("B 프로젝트 교체 승인"),
            "{out}"
        );
        assert!(
            !text.contains("30만원") && !text.contains("A 프로젝트 교체 승인"),
            "{out}"
        );
        assert_eq!(out["reviewItems"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_chunk_boundary_cannot_hide_a_condition_or_a_withdrawal() {
        for (first, second, claim) in [
            ("검증에 성공하면", "배포 승인합니다.", "배포 승인합니다."),
            (
                "배포 승인합니다.",
                "단, 보안팀 동의가 필수입니다.",
                "배포 승인합니다.",
            ),
            (
                "보안팀 동의가 있을 때만",
                "배포 승인합니다.",
                "배포 승인합니다.",
            ),
            (
                "배포 승인합니다.",
                "승인을 철회하기로 했습니다.",
                "배포 승인합니다.",
            ),
            (
                "배포 승인합니다.",
                "단, 검증에 성공하면요.",
                "배포 승인합니다.",
            ),
            (
                "배포 승인합니다.",
                "방금 승인을 철회합니다.",
                "배포 승인합니다.",
            ),
        ] {
            let mut req = request("minutesDraft");
            let prefix = format!("운영 회의\n\n{first}\n");
            let padding = "가".repeat(12_000 - prefix.chars().count());
            let tail = "가".repeat(200);
            let lines = ["운영 회의", &padding, first, second, &tail];
            req["lines"] = json!(lines);
            req["sourceRows"] = Value::Array(
                lines
                    .iter()
                    .enumerate()
                    .map(|(i, line)| json!({"text":line, "start":i*10, "pending":false}))
                    .collect(),
            );
            let out = dispatch(&req, &|_| {}, &|_, payload| {
                let source = submitted(payload)["source"].as_str().unwrap().to_owned();
                assert_ne!(source.contains(first), source.contains(second));
                let decisions = if source.contains(claim) {
                    vec![claim]
                } else {
                    vec![]
                };
                Ok(response(
                    &json!({"when":"","attendees":[],"agenda":["운영 회의"],
                    "discussion":[],"decisions":decisions,"tasks":[]})
                    .to_string(),
                ))
            })
            .unwrap();
            assert!(!out["minutes"].as_str().unwrap().contains(claim), "{out}");
            assert_eq!(out["reviewItems"][0]["text"], claim, "{out}");
        }
    }

    #[test]
    fn exact_topics_and_open_questions_have_local_evidence() {
        let lines = [
            "과제 실행 가능성",
            "KPI 반영 여부",
            "운영 인원을 늘리는 건 어떨까요?",
        ];
        let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":lines,"decisions":[],"tasks":[]});
        let out = generate(&lines, &doc).unwrap();
        let text = out["minutes"].as_str().unwrap();
        assert!(text.contains(
            "## 논의 내용\n- 과제 실행 가능성 〔근거 00:00:00〕\n- KPI 반영 여부 〔근거 00:00:10〕"
        ));
        assert!(text.contains("## 미결 사항\n- 운영 인원을 늘리는 건 어떨까요? 〔근거 00:00:20〕"));
    }
}
