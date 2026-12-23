use super::*;
use std::cell::{Cell, RefCell};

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
        let input: serde_json::Value =
            serde_json::from_str(payload.unwrap()["messages"][1]["content"].as_str().unwrap())
                .unwrap();
        run(request(
            session.minutes,
            &|e| {
                if e["waitMs"] != 0 {
                    assert!(e["waitMs"].as_u64().unwrap() >= 5000);
                    assert_eq!(e["reason"], TIMEOUT);
                }
            },
            &cancel,
            || async {
                let mut attempts = sources.borrow_mut();
                attempts.push(input["source"].as_str().unwrap().to_owned());
                if attempts.len() == 1 {
                    Ok(body.clone())
                } else {
                    Err(Failure::timeout())
                }
            },
        ))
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
        let result = run(request(
            true,
            &|e| {
                assert_eq!(e["reason"], LIMIT);
                cancel.store(true, Ordering::Release);
            },
            &cancel,
            || async {
                calls.set(calls.get() + 1);
                if in_flight {
                    cancel.store(true, Ordering::Release);
                    std::future::pending::<()>().await;
                }
                Err(Failure::transient(429, &HeaderMap::new()).unwrap())
            },
        ));
        assert_eq!(calls.get(), 1);
        assert_eq!(result, Err(CANCELLED));
    }
}

#[test]
fn permanent_errors_and_non_minutes_requests_are_not_retried() {
    let cancel = AtomicBool::new(false);
    for minutes in [true, false] {
        let error = run(request(
            minutes,
            &|_| panic!("unexpected retry"),
            &cancel,
            || async {
                Err(if minutes {
                    Failure::Stop("거절")
                } else {
                    Failure::timeout()
                })
            },
        ));
        assert_eq!(error, Err(if minutes { "거절" } else { TIMEOUT }));
    }
}
