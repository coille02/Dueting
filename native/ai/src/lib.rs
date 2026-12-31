//! Local comparison and opt-in AI jobs. No persistence, playback or publishing.
#![forbid(unsafe_code)]

mod api;
mod grounding;
mod minutes;
mod quantities;
mod retry;
mod review;
mod strict;

use api::Session;
use serde_json::{json, Value};
use std::{cell::RefCell, sync::atomic::AtomicBool};

pub use api::{draft_alternates, DEEPSEEK_1214, DEFAULT_MODELS, MAX_MODELS};
pub use minutes::{local_task_title, partition_tasks, revision_text};
pub use review::{compare, needs_listening, review_context};

// Errors use fixed messages and local chunk indices. Provider replies, URLs,
// headers and underlying transport errors can contain credentials or transcripts.
type Safe<T> = Result<T, &'static str>;
type Emit<'a> = dyn Fn(Value) + 'a;
type Transport<'a> = dyn Fn(&Session, Option<Value>) -> Safe<Vec<u8>> + 'a;

/// Run on a blocking worker. Only "review" may transmit ASR disagreements.
/// "minutesDraft" and "minutesRevise" transmit the explicitly selected text.
pub fn run(request: &Value, emit: &Emit, cancel: &AtomicBool) -> Result<Value, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "사내 모델 요청을 준비하지 못했습니다.")?;
    let used = RefCell::new(Vec::<String>::new());
    let mut result = dispatch(request, emit, &|session, payload| {
        let (bytes, model) = runtime.block_on(retry::request(
            session,
            payload,
            emit,
            cancel,
            |data| api::https(session, data),
            tokio::time::sleep,
        ))?;
        if !session.alternates.is_empty() {
            let mut models = used.borrow_mut();
            if !models.iter().any(|id| id == model) {
                models.push(model.to_owned());
            }
        }
        Ok(bytes)
    })?;
    let models = used.into_inner();
    if !models.is_empty() {
        result["draftModels"] = json!(models);
    }
    Ok(result)
}

fn dispatch(request: &Value, emit: &Emit, send: &Transport) -> Result<Value, String> {
    match request["job"].as_str() {
        Some("modelsFetch") => Session::open(request, send)?.models(),
        Some("ping") => {
            let session = Session::open(request, send)?;
            review::ping(&session)?;
            Ok(json!({}))
        }
        Some("review") => review::run(request, emit, send),
        Some("minutesDraft" | "minutesRevise") => return minutes::run(request, emit, send),
        _ => Err("요청한 작업을 찾을 수 없습니다."),
    }
    .map_err(str::to_owned)
}

fn progress(emit: &Emit, label: &str, i: usize, n: usize) {
    emit(
        json!({"type":"progress", "stage":format!("{label} {}/{n}", i+1), "progress": i as f64 / n as f64}),
    );
}

#[cfg(test)]
mod tests;
