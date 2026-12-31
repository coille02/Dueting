use super::*;
use std::cell::{Cell, RefCell};

fn draft_request() -> Value {
    json!({"job":"minutesDraft","key":"test-only","opts":{
        "baseURL":"https://mock.invalid/v1","model":"DeepSeek-1","minutesFallback":true,
        "modelIDs":"DeepSeek-1\nDeepSeek-2\nGLM-1\nglm-1\nGLM-Flash\nother"
    }})
}

fn open(req: &Value) -> Session<'_> {
    Session::open(req, &|_, _| panic!("unexpected transport")).unwrap()
}

fn run<T>(task: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(task)
}

#[test]
fn honors_both_retry_after_formats_without_replaying_early() {
    for (header, seconds) in [
        ("37", 37),
        ("Thu, 24 Dec 2026 02:00:59 GMT", 59),
        ("Thursday, 24-Dec-26 02:00:20 GMT", 20),
        ("Thu Dec 24 02:00:20 2026", 20),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(DATE, "Thu, 24 Dec 2026 02:00:00 GMT".parse().unwrap());
        headers.insert(RETRY_AFTER, header.parse().unwrap());
        for status in [429, 503, 408, 504] {
            let Some(Failure::Retry(_, delay)) = Failure::transient(status, &headers) else {
                panic!("unexpected status {status}");
            };
            assert_eq!(delay.as_secs(), seconds);
        }
        for status in [200, 400, 401, 403, 404, 500] {
            assert!(Failure::transient(status, &headers).is_none());
        }
    }
}

#[test]
fn never_shorten_an_excessive_or_ambiguous_retry_after() {
    for hint in ["121", "9999999999999999999999999", "+30", "invalid"] {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, hint.parse().unwrap());
        assert!(matches!(
            Failure::transient(429, &headers),
            Some(Failure::Stop(_))
        ));
    }
}

#[test]
fn retry_only_the_failed_chunk_and_stop_after_one_retry() {
    let sources = RefCell::new(Vec::new());
    let cancel = AtomicBool::new(false);
    let doc = json!({"when":"","attendees":[],"agenda":[],"discussion":["점검"],"decisions":[],"tasks":[]});
    let body = json!({"choices":[{"message":{"content":doc.to_string()}}]})
        .to_string()
        .into_bytes();
    let req = json!({"job":"minutesDraft","key":"test-only","opts":{"baseURL":"https://mock.invalid"},"lines":["가".repeat(11000), "나".repeat(3000)]});
    let error = crate::dispatch(&req, &|_| {}, &|session, payload| {
        let input: serde_json::Value = serde_json::from_str(
            payload.as_ref().unwrap()["messages"][1]["content"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        run(request(
            session,
            payload,
            &|e| {
                if e["type"] == "minutesRetry" && e["waitMs"] != 0 {
                    assert!(e["waitMs"].as_u64().unwrap() >= 5000);
                    assert_eq!(e["reason"], TIMEOUT);
                }
            },
            &cancel,
            |_| async {
                let mut attempts = sources.borrow_mut();
                attempts.push(input["source"].as_str().unwrap().to_owned());
                if attempts.len() == 1 {
                    Ok(body.clone())
                } else {
                    Err(Failure::timeout())
                }
            },
            |_| async {},
        ))
        .map(|(body, _)| body)
    })
    .unwrap_err();
    let parts = sources.into_inner();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0], "가".repeat(11000) + "\n");
    assert_eq!(parts[1], "나".repeat(3000));
    assert_eq!(parts[2], parts[1]);
    assert!(error.contains("2/2") && error.contains(TIMEOUT) && error.contains("기존 내용을 유지"));
}

#[test]
fn cancellation_during_request_or_backoff_prevents_next_send() {
    for in_flight in [true, false] {
        let calls = Cell::new(0);
        let cancel = AtomicBool::new(false);
        let req = draft_request();
        let result = run(request(
            &open(&req),
            Some(json!({"model":"DeepSeek-1"})),
            &|e| {
                if e["type"] == "minutesRetry" {
                    assert_eq!(e["reason"], LIMIT);
                    cancel.store(true, Ordering::Release);
                }
            },
            &cancel,
            |_| async {
                calls.set(calls.get() + 1);
                if in_flight {
                    cancel.store(true, Ordering::Release);
                    std::future::pending::<()>().await;
                }
                Err(Failure::transient(429, &HeaderMap::new()).unwrap())
            },
            tokio::time::sleep,
        ));
        assert_eq!(calls.get(), 1);
        assert_eq!(result, Err(CANCELLED));
    }
}

#[test]
fn permanent_errors_and_non_minutes_requests_are_not_retried() {
    let cancel = AtomicBool::new(false);
    for minutes in [true, false] {
        let mut req = draft_request();
        if !minutes {
            req["job"] = "ping".into();
        }
        let error = run(request(
            &open(&req),
            Some(json!({"model":"DeepSeek-1"})),
            &|e| assert!(minutes && e["type"] == "minutesAttempt" && e["outcome"] == "error"),
            &cancel,
            |_| async {
                Err(if minutes {
                    Failure::Stop("거절")
                } else {
                    Failure::timeout()
                })
            },
            tokio::time::sleep,
        ));
        assert_eq!(error, Err(if minutes { "거절" } else { TIMEOUT }));
    }
}

#[test]
fn only_confirmed_drafts_use_the_registered_models_on_the_same_server() {
    let mut req = draft_request();
    let primary = open(&req);
    assert_eq!(primary.alternates, ["GLM-1", "GLM-Flash", "DeepSeek-2"]);
    assert_eq!(primary.model, "DeepSeek-1");
    assert_eq!(
        primary.url.as_str(),
        "https://mock.invalid/v1/chat/completions"
    );
    for job in ["minutesRevise", "review", "ping", "modelsFetch"] {
        req["job"] = job.into();
        assert!(open(&req).alternates.is_empty());
    }
    req["job"] = "minutesDraft".into();
    req["opts"]["minutesFallback"] = false.into();
    assert!(open(&req).alternates.is_empty());
    req["opts"]["minutesFallback"] = true.into();
    req["opts"]["modelIDs"] = "DeepSeek-1\nTeam/embedding\nOCR-v2\nTeam/GLM".into();
    assert_eq!(open(&req).alternates, ["Team/GLM"]);
    req["opts"]["modelIDs"] = "DeepSeek-1\ntest-only".into();
    assert!(Session::open(&req, &|_, _| unreachable!()).is_err());
    req["opts"]["modelIDs"] = "GLM-1".into();
    assert!(Session::open(&req, &|_, _| unreachable!()).is_err());
}

#[test]
fn a_switch_sends_only_the_failed_part_and_keeps_the_selected_model() {
    let mut req = draft_request();
    req["lines"] = json!(["가".repeat(11000), "나".repeat(11000), "다".repeat(3000)]);
    let seen = RefCell::new(Vec::new());
    let events = RefCell::new(Vec::new());
    let body = json!({"choices":[{"message":{"content":json!({"when":"","attendees":[],
        "agenda":[],"discussion":["점검"],"decisions":[],"tasks":[]}).to_string()}}]})
    .to_string()
    .into_bytes();
    crate::dispatch(&req, &|_| {}, &|session, payload| {
        assert_eq!(session.model, "DeepSeek-1");
        let (data, _) = run(request(
            session,
            payload,
            &|event| events.borrow_mut().push(event),
            &AtomicBool::new(false),
            |data| async {
                let data = data.unwrap();
                let source: Value =
                    serde_json::from_str(data["messages"][1]["content"].as_str().unwrap()).unwrap();
                let model = data["model"].as_str().unwrap();
                let part = source["source"].as_str().unwrap().chars().next().unwrap();
                seen.borrow_mut().push((model.to_owned(), part));
                if part == '나' && model == "DeepSeek-1" {
                    Err(Failure::timeout())
                } else {
                    Ok(body.clone())
                }
            },
            |_| async {},
        ))?;
        Ok(data)
    })
    .unwrap();
    let attempts = seen.borrow();
    assert_eq!(
        attempts
            .iter()
            .map(|(m, c)| (m.as_str(), *c))
            .collect::<Vec<_>>(),
        [
            ("DeepSeek-1", '가'),
            ("DeepSeek-1", '나'),
            ("DeepSeek-1", '나'),
            ("GLM-1", '나'),
            ("DeepSeek-1", '다')
        ]
    );
    let events = events.borrow();
    let retries: Vec<_> = events.iter().filter(|e| e["type"] == "minutesRetry").collect();
    assert_eq!(retries[2]["switching"], true);
    assert_eq!(retries[2]["model"], "GLM-1");
    let trace: Vec<_> = events.iter().filter(|e| e["type"] == "minutesAttempt").collect();
    assert_eq!(trace.len(), 5);
    for (i, event) in trace.iter().enumerate() {
        assert_eq!(event["attempt"], [1, 1, 2, 3, 1][i]);
        assert_eq!(event["model"], attempts[i].0);
        assert_eq!(event["outcome"], ["ok","timeout","timeout","ok","ok"][i]);
        assert!(event["elapsedMs"].is_u64());
        assert_eq!(event.as_object().unwrap().len(), 5);
        assert!(!event.to_string().contains("test-only"));
    }
    assert_eq!(req["opts"]["model"], "DeepSeek-1");
}

#[test]
fn exhausted_capacity_honors_backoff_and_permanent_errors_never_switch() {
    let req = draft_request();
    let primary = open(&req);
    for (status, calls) in [(503, 5), (429, 2), (400, 1), (401, 1), (403, 1)] {
        let seen = RefCell::new(Vec::new());
        let waits = RefCell::new(Vec::new());
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "16".parse().unwrap());
        let outcome = run(request(
            &primary,
            Some(json!({"model":primary.model})),
            &|_| {},
            &AtomicBool::new(false),
            |data| async {
                seen.borrow_mut()
                    .push(data.unwrap()["model"].as_str().unwrap().to_owned());
                Err(Failure::transient(status, &headers).unwrap_or(Failure::Stop("거절")))
            },
            |wait| {
                waits.borrow_mut().push(wait.as_millis());
                std::future::ready(())
            },
        ));
        assert!(outcome.is_err());
        assert_eq!(
            &*seen.borrow(),
            &[
                "DeepSeek-1",
                "DeepSeek-1",
                "GLM-1",
                "GLM-Flash",
                "DeepSeek-2"
            ][..calls]
        );
        assert_eq!(waits.borrow().len(), calls - 1);
        for (&ms, min) in waits.borrow().iter().zip([16000, 16000, 20000, 40000]) {
            assert!((min..=min + 5000).contains(&ms));
        }
    }
}

#[test]
fn cancellation_before_the_first_switch_prevents_fallback() {
    let req = draft_request();
    let primary = open(&req);
    let cancel = AtomicBool::new(false);
    let calls = Cell::new(0);
    let result = run(request(
        &primary,
        Some(json!({"model":primary.model})),
        &|event| {
            if event["switching"] == true {
                cancel.store(true, Ordering::Release)
            }
        },
        &cancel,
        |_| async {
            calls.set(calls.get() + 1);
            Err(Failure::timeout())
        },
        |_| async {},
    ));
    assert_eq!(result, Err(CANCELLED));
    assert_eq!(calls.get(), 2);
}
