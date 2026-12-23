use crate::{Emit, Safe};
use reqwest::header::{HeaderMap, DATE, RETRY_AFTER};
use serde_json::json;
use std::time::SystemTime;
use std::{
    future::Future,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::time::{sleep, timeout, Instant};

const CANCELLED: &str = "요청을 중단했습니다.";
const TIMEOUT: &str = "사내 모델 응답 시간이 초과되었습니다.";
const LIMIT: &str = "사내 API 호출 한도에 도달했습니다.";
const OVERLOADED: &str = "사내 모델 서버가 혼잡합니다.";

#[derive(Debug)]
pub(super) enum Failure {
    Stop(&'static str),
    Retry(&'static str, Duration),
}

impl Failure {
    pub fn timeout() -> Self {
        Self::Retry(TIMEOUT, Duration::ZERO)
    }

    pub fn transient(status: u16, headers: &HeaderMap) -> Option<Self> {
        let reason = match status {
            408 | 504 => TIMEOUT,
            429 => LIMIT,
            503 => OVERLOADED,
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
    Some(deadline.duration_since(now).unwrap_or_default().as_secs())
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

pub(super) async fn request<F: Future<Output = Result<Vec<u8>, Failure>>>(
    minutes: bool,
    emit: &Emit<'_>,
    cancel: &AtomicBool,
    send: impl Fn() -> F,
) -> Safe<Vec<u8>> {
    let mut attempt = 1;
    loop {
        let start = Instant::now();
        let result = interruptible(cancel, send()).await?;
        if minutes {
            eprintln!(
                "minutes attempt={attempt} elapsed_ms={} ok={}",
                start.elapsed().as_millis(),
                result.is_ok()
            );
        }
        match result {
            Err(Failure::Retry(reason, delay)) if minutes && attempt == 1 => {
                let wait = delay.max(Duration::from_secs(5))
                    + Duration::from_millis(fastrand::u64(0..=5000));
                emit(json!({"type":"minutesRetry","reason":reason,"waitMs":wait.as_millis()}));
                interruptible(cancel, sleep(wait)).await?;
                attempt += 1;
                emit(json!({"type":"minutesRetry","waitMs":0}));
            }
            Err(Failure::Stop(reason) | Failure::Retry(reason, _)) => return Err(reason),
            Ok(bytes) => return Ok(bytes),
        }
    }
}

#[cfg(test)]
mod tests;
