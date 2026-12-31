use crate::{Emit, Safe, Session};
use reqwest::header::{HeaderMap, DATE, RETRY_AFTER};
use serde_json::{json, Value};
use std::time::SystemTime;
use std::{
    future::Future,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::time::{timeout, Instant};

const CANCELLED: &str = "요청을 중단했습니다.";
const TIMEOUT: &str = "사내 모델 응답 시간이 초과되었습니다.";
const LIMIT: &str = "사내 API 호출 한도에 도달했습니다.";
const OVERLOADED: &str = "사내 모델 서버가 혼잡합니다.";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum RetryCause {
    Timeout,
    RateLimit,
    Overloaded,
}

impl RetryCause {
    fn message(self) -> &'static str {
        match self {
            Self::Timeout => TIMEOUT,
            Self::RateLimit => LIMIT,
            Self::Overloaded => OVERLOADED,
        }
    }
}

#[derive(Debug)]
pub(super) enum Failure {
    Stop(&'static str),
    Retry(RetryCause, Duration),
}

impl Failure {
    pub fn timeout() -> Self {
        Self::Retry(RetryCause::Timeout, Duration::ZERO)
    }

    pub fn transient(status: u16, headers: &HeaderMap) -> Option<Self> {
        let reason = match status {
            408 | 504 => RetryCause::Timeout,
            429 => RetryCause::RateLimit,
            503 => RetryCause::Overloaded,
            _ => return None,
        };
        Some(match retry_after(headers) {
            Some(seconds) if seconds <= 120 => Self::Retry(reason, Duration::from_secs(seconds)),
            _ => Self::Stop("서버의 재시도 대기 시간을 확인할 수 없거나 2분을 넘습니다. 나중에 다시 시도하세요."),
        })
    }
}

fn retry_after(headers: &HeaderMap) -> Option<u64> {
    let mut values = headers.get_all(RETRY_AFTER).iter();
    let Some(header) = values.next() else {
        return Some(0);
    };
    if values.next().is_some() {
        return None;
    }
    let value = header.to_str().ok()?.trim();
    if value.bytes().all(|b| b.is_ascii_digit()) {
        return value.parse().ok();
    }
    let deadline = httpdate::parse_http_date(value).ok()?;
    let now = headers
        .get(DATE)
        .and_then(|h| httpdate::parse_http_date(h.to_str().ok()?).ok())
        .unwrap_or_else(SystemTime::now);
    let wait = deadline.duration_since(now).unwrap_or_default();
    Some(wait.as_secs() + u64::from(wait.subsec_nanos() != 0))
}

async fn interruptible<T>(cancel: &AtomicBool, task: impl Future<Output = T>) -> Safe<T> {
    let mut task = std::pin::pin!(task);
    while !cancel.load(Ordering::Acquire) {
        if let Ok(value) = timeout(Duration::from_millis(100), &mut task).await {
            return if cancel.load(Ordering::Acquire) {
                Err(CANCELLED)
            } else {
                Ok(value)
            };
        }
    }
    Err(CANCELLED)
}

pub(super) async fn request<'a, F, D>(
    session: &Session<'a>,
    mut payload: Option<Value>,
    emit: &Emit<'_>,
    cancel: &AtomicBool,
    send: impl Fn(Option<Value>) -> F,
    pause: impl Fn(Duration) -> D,
) -> Safe<(Vec<u8>, &'a str)>
where
    F: Future<Output = Result<Vec<u8>, Failure>>,
    D: Future<Output = ()>,
{
    let mut model = session.model;
    let mut alternates = session.alternates.iter();
    let mut attempt = 1;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(CANCELLED);
        }
        let start = Instant::now();
        let body = if session.minutes {
            payload.clone()
        } else {
            payload.take()
        };
        let result = interruptible(cancel, send(body)).await;
        if session.minutes {
            let outcome = match &result {
                Ok(Ok(_)) => "ok",
                Ok(Err(Failure::Retry(RetryCause::Timeout, _))) => "timeout",
                Ok(Err(Failure::Retry(RetryCause::RateLimit, _))) => "limit",
                Ok(Err(Failure::Retry(RetryCause::Overloaded, _))) => "busy",
                Ok(Err(Failure::Stop(_))) => "error",
                Err(_) => "cancelled",
            };
            emit(json!({"type":"minutesAttempt","attempt":attempt,"model":model,
                        "elapsedMs":start.elapsed().as_millis(),"outcome":outcome}));
        }
        let (cause, delay) = match result? {
            Err(Failure::Retry(cause, delay)) if session.minutes => (cause, delay),
            Err(Failure::Retry(cause, _)) => return Err(cause.message()),
            Err(Failure::Stop(reason)) => return Err(reason),
            Ok(bytes) => return Ok((bytes, model)),
        };
        let reason = cause.message();
        let switching = attempt > 1;
        if switching {
            // A 429 may apply to the whole endpoint. Never switch to evade it.
            if cause == RetryCause::RateLimit {
                return Err(reason);
            }
            model = alternates.next().ok_or(reason)?;
            payload.as_mut().ok_or(reason)?["model"] = model.into();
        }
        let wait = delay.max(Duration::from_secs(5 << (attempt - 1)))
            + Duration::from_millis(fastrand::u64(0..=5000));
        emit(
            json!({"type":"minutesRetry","reason":reason,"waitMs":wait.as_millis(),
            "model":model,"switching":switching}),
        );
        interruptible(cancel, pause(wait)).await?;
        attempt += 1;
        emit(json!({"type":"minutesRetry","waitMs":0,"model":model,"switching":switching}));
    }
}

#[cfg(test)]
mod tests;
