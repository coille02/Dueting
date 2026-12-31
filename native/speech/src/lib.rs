//! Local transcription for Dueting. Only the explicit prepare job may
//! fetch public model files. Inference runs offline in a short-lived process.
mod assets;
mod catalog;
mod segments;
mod selection;
mod sidecar;

use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

struct Asset {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

enum Decoder {
    Koasr,
    Qwen,
}

struct Model {
    decoder: Decoder,
    name: &'static str,
    label: &'static str,
    owner: &'static str,
    revision: &'static str,
    files: &'static [Asset],
}

enum Plan {
    Fast([Model; 1]),
    Balanced([Model; 2]),
    Both([Model; 2]),
}

impl Plan {
    fn parse(quality: &str) -> Option<Self> {
        use catalog::*;
        match quality {
            "qwen" => Some(Self::Fast([QWEN])),
            "koasr" => Some(Self::Fast([KOASR])),
            "koasr_balanced" => Some(Self::Balanced([KOASR, QWEN])),
            "koasr_high" => Some(Self::Both([KOASR, QWEN])),
            _ => None,
        }
    }

    fn models(&self) -> &[Model] {
        match self {
            Self::Fast(models) => models,
            Self::Balanced(models) | Self::Both(models) => models,
        }
    }

    fn ready(&self, root: &Path, cancel: &AtomicBool) -> [bool; 2] {
        let models = self.models();
        [
            models[0].ready(root, cancel),
            models.get(1).is_some_and(|m| m.ready(root, cancel)),
        ]
    }
}

pub fn is_quality(value: &str) -> bool {
    Plan::parse(value).is_some()
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("작업을 취소했습니다.".into())
    } else {
        Ok(())
    }
}

fn progress(emit: &dyn Fn(Value), stage: &str, fraction: f64) {
    emit(json!({"type":"progress","stage":stage,"progress":fraction}));
}

fn warning(emit: &dyn Fn(Value), message: &str) {
    emit(json!({"type":"warning","message":message}));
}

/// Run status, prepare or transcribe off the UI thread.
/// The executable is supplied by the host, never by the JSON request.
pub fn run(
    req: &Value,
    sidecar: &Path,
    cancel: &AtomicBool,
    emit: &dyn Fn(Value),
) -> Result<Value, String> {
    run_with_review(req, sidecar, cancel, emit, &|_| false)
}

/// Apply the host's local terminology rules to the first reading in balanced
/// mode. Only the chosen audio spans cross the process boundary.
pub fn run_with_review(
    req: &Value,
    sidecar: &Path,
    cancel: &AtomicBool,
    emit: &dyn Fn(Value),
    review_term: &dyn Fn(&str) -> bool,
) -> Result<Value, String> {
    check_cancel(cancel)?;
    let opts = &req["opts"];
    let root = match opts["models"].as_str() {
        Some(s) if !s.is_empty() => PathBuf::from(s),
        _ => PathBuf::from(std::env::var_os("HOME").ok_or("모델 폴더를 선택하세요.")?)
            .join("Library/Application Support/Dueting/Models"),
    };
    if !root.is_absolute() {
        return Err("모델 폴더를 선택하세요.".into());
    }
    let plan = Plan::parse(opts["quality"].as_str().unwrap_or("koasr"))
        .ok_or("전사 모드를 확인하세요.")?;
    match req["job"].as_str() {
        Some("status") => (),
        Some("prepare") => assets::prepare(&root, plan.models(), cancel, emit)?,
        Some("transcribe") => {
            return transcribe(req, &root, &plan, sidecar, cancel, emit, review_term)
        }
        _ => return Err("요청한 작업을 찾을 수 없습니다.".into()),
    }
    let [a, b] = plan.ready(&root, cancel);
    check_cancel(cancel)?;
    Ok(json!({"ready":{"a":a,"b":b}}))
}

fn transcribe(
    req: &Value,
    root: &Path,
    plan: &Plan,
    sidecar: &Path,
    cancel: &AtomicBool,
    emit: &dyn Fn(Value),
    review_term: &dyn Fn(&str) -> bool,
) -> Result<Value, String> {
    let opts = &req["opts"];
    let mode = match opts.get("transcriptMode") {
        None => "clean",
        Some(value) => match value.as_str() {
            Some(mode @ ("clean" | "verbatim")) => mode,
            _ => return Err("KoASR 전사 방식을 확인하세요.".into()),
        },
    };
    let ready = plan.ready(root, cancel);
    check_cancel(cancel)?;
    if ready == [false, false] {
        return Err("설정에서 모델을 준비하거나 오프라인 모델 폴더를 선택하세요.".into());
    }
    let language = opts["language"].as_str().unwrap_or("ko");
    if !matches!(language, "ko" | "en" | "auto") {
        return Err("전사 언어를 확인하세요.".into());
    }
    let wav = Path::new(req["wav"].as_str().unwrap_or_default());
    if !wav.is_absolute() || !wav.is_file() {
        return Err("녹음 파일을 다시 확인하세요.".into());
    }
    progress(emit, "오디오의 무음 구간 분석 중", 0.0);
    let spans = segments::intervals(wav, cancel)?;
    let mut rows: Vec<_> = spans
        .iter()
        .enumerate()
        .map(|(id, span)| {
            let [lo, hi] = span.samples;
            json!({
                "id":id,"start":lo as f64 / segments::RATE as f64,
                "end":hi as f64 / segments::RATE as f64,"a":"","b":""
            })
        })
        .collect();
    let models = plan.models();
    let mut model_stats = Vec::with_capacity(models.len());
    let mut reasons = std::collections::BTreeMap::<&'static str, usize>::new();
    let mut completed = 0;
    let mut received = false;
    let mut succeeded = false;
    for (slot, model) in models.iter().enumerate() {
        check_cancel(cancel)?;
        let key = ["a", "b"][slot];
        // The sidecar numbers only the submitted spans, starting at zero.
        // Missing A results (including a failed run) are always eligible for B.
        let indices: Vec<_> = (0..rows.len())
            .filter(|&i| slot == 0 || rows[i]["bSkipped"] != true)
            .collect();
        let n = indices.len();
        let label = model.label;
        // Skipped spans never count as omissions. A decoder that fails to
        // produce an answer is distinct from an intentional skip.
        model_stats.push(json!({
            "slot": key, "label": label,
            "status": if n == 0 { "skipped" } else { "unavailable" },
            "selected": n, "attempted": 0, "actual": 0, "missing": n, "skipped": rows.len() - n,
            "elapsedMs": null, "peakRssBytes": null,
        }));
        if slot == 1 && matches!(plan, Plan::Balanced(_)) {
            let fallback = n - reasons.values().sum::<usize>();
            if fallback > 0 {
                reasons.insert("fallback", fallback);
            }
            model_stats[slot]["selectionReasons"] = json!(reasons);
        }
        if n == 0 {
            continue;
        }
        if !ready[slot] {
            warning(emit, &format!("{label} 모델이 준비되지 않아 다른 모델의 결과만 제공합니다."));
            continue;
        }
        let started = Instant::now();
        let stats = &mut model_stats[slot];
        let fraction = |done: usize| (slot as f64 + done as f64 / n as f64) / models.len() as f64;
        // The KoASR adapter rewrites tensor names on a temporary copy. Check the
        // original even for offline installs, once per run and never on status.
        if model.name == catalog::KOASR.name {
            progress(emit, &format!("{label} 원본 가중치 확인 중"), fraction(0));
            if !model.weights_verified(root, cancel) {
                check_cancel(cancel)?;
                let message = format!("{label} 원본 가중치의 SHA-256이 일치하지 않습니다. 설정에서 모델 검사 및 복구를 누르거나 오프라인 모델을 교체해 주세요.");
                // Reject damaged weights without running the decoder. A
                // healthy second model may still cover the entire timeline.
                if !received && (slot != 0 || !ready[1]) {
                    return Err(message);
                }
                stats["status"] = "failed".into();
                stats["elapsedMs"] = json!(started.elapsed().as_millis());
                warning(emit, &message);
                continue;
            }
        }
        progress(emit, &format!("{label} 불러오는 중"), fraction(0));
        let selected: Vec<_> = indices.iter().map(|&i| spans[i].samples).collect();
        let engine = match model.decoder {
            Decoder::Koasr => "a",
            Decoder::Qwen => "b",
        };
        // The host handles vocabulary after inference. Do not pass user
        // dictionaries or AI review hints to either local decoder.
        let mut input = json!({
            "engine":engine,"root":root.join(model.name),"wav":wav,"language":language,
            "segments":selected
        });
        if matches!(model.decoder, Decoder::Koasr) {
            input["transcriptMode"] = mode.into();
        }
        let mut attempted = 0usize;
        let mut actual = 0;
        let mut pending = false;
        let result = sidecar::infer(sidecar, input, n, cancel, |i, text| {
            let spoken = text.chars().any(char::is_alphanumeric);
            attempted += 1;
            actual += usize::from(spoken);
            received |= spoken;
            let row = indices[i];
            rows[row][key] = Value::String(text.to_owned());
            // Keep the cue even when B supplies a reading. A single or
            // disagreeing decoder cannot confirm whether this was speech.
            if !spoken && (slot == 0 || rows[row]["a"] == "") && spans[row].sustained_signal {
                rows[row]["quietCheck"] = true.into();
            }
            let [start, end] = spans[row].samples;
            if (slot == 0 || rows[row]["a"] == "") && selection::sparse(text, end - start) {
                rows[row]["coverageCheck"] = true.into();
            }
            if slot == 0 {
                match plan {
                    Plan::Fast(_) => rows[row]["bSkipped"] = true.into(),
                    Plan::Both(_) => {}
                    Plan::Balanced(_) => {
                        let glossary = review_term(text);
                        if glossary {
                            rows[row]["glossaryCheck"] = true.into();
                        }
                        let reason = selection::reason(text, end - start).or(glossary.then_some("glossary"));
                        if let Some(reason) = reason {
                            *reasons.entry(reason).or_default() += 1;
                        } else {
                            rows[row]["bSkipped"] = true.into();
                        }
                    }
                }
            }
            let done = i + 1;
            completed = completed.max(row + 1);
            progress(
                emit,
                &format!("{label} 전사 중 · {done}/{n}"),
                // The last row may still be followed by a protocol or exit error.
                fraction(done).min(0.99),
            );
            pending = !(done == 1 || done % 5 == 0 || done == n);
            if !pending {
                emit(json!({"type":"partial","rows":&rows[..completed]}));
            }
        });
        stats["elapsedMs"] = json!(started.elapsed().as_millis());
        stats["attempted"] = attempted.into();
        stats["actual"] = actual.into();
        stats["missing"] = (n - actual).into();
        // A failed or cancelled decoder may stop between scheduled checkpoints.
        if pending {
            emit(json!({"type":"partial","rows":&rows[..completed]}));
        }
        check_cancel(cancel)?;
        match result {
            Ok(peak) => {
                succeeded = true;
                stats["status"] = "ok".into();
                stats["peakRssBytes"] = json!(peak);
            }
            Err(message) => {
                stats["status"] = "failed".into();
                warning(emit, &format!("{label} 전사 오류. {message}"));
            }
        }
    }
    if !succeeded || completed < rows.len() {
        return Err("전사 엔진이 작업을 정상적으로 마치지 못했습니다. 모델과 메모리를 확인하세요.".into());
    }
    if !received {
        return Err("전사된 내용이 없습니다. 모델 설치 상태와 원본 소리를 확인하세요.".into());
    }
    progress(emit, "로컬 전사 완료", 1.0);
    Ok(json!({"rows":rows, "modelStats":model_stats}))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{cell::RefCell, fs};

    // Tiny exact fixtures exercise offline verification and the full
    // two-process protocol without a GPU, a network or any model weights.
    fn fixture(name: &'static str) -> Model {
        Model {
            decoder: if name == "A" { Decoder::Koasr } else { Decoder::Qwen },
            name,
            label: name,
            owner: "test",
            revision: "test",
            files: &[
                Asset {
                    name: "config.json",
                    bytes: 2,
                    sha256: "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
                },
                Asset {
                    name: "model.safetensors",
                    bytes: 3,
                    sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
                },
            ],
        }
    }

    fn install(dir: &Path, model: &Model) {
        let path = dir.join(model.name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("config.json"), "{}").unwrap();
        fs::write(path.join("model.safetensors"), "abc").unwrap();
    }

    #[test]
    fn paired_inference_keeps_timestamps_and_only_forwards_speech_fields() {
        let root = tempfile::tempdir().unwrap();
        let plan = Plan::Both([fixture("A"), fixture("B")]);
        let cancel = AtomicBool::new(false);
        for model in plan.models() {
            install(root.path(), model);
        }
        assets::prepare(root.path(), plan.models(), &cancel, &|_| {}).unwrap();
        let wav = segments::audio(2, |_| 8);
        let child = sidecar::script(
            r#"
test "$HF_HUB_OFFLINE" = "1" || exit 1
case "$line" in
    *secret*) exit 2 ;;
    *'"engine":"a"'*) answer='회의' ;;
    *'"engine":"b"'*) answer='회의록' ;;
    *) exit 3 ;;
esac
case "$line" in
    *'"segments":[[0,32000]]'*) echo '{"index":0,"text":"'"$answer"'"}' ;;
    *) exit 4 ;;
esac"#,
        );
        let request = json!({"wav":wav.path(),"key":"secret",
            "opts":{"language":"ko","model":"secret","baseURL":"secret",
                "glossary":"secret","customGlossary":"secret"}});
        let events = RefCell::new(Vec::new());
        let emit = |v| events.borrow_mut().push(v);
        let result = transcribe(&request, root.path(), &plan, &child, &cancel, &emit, &|_| false).unwrap();
        assert_eq!(
            result["rows"],
            json!([{"id":0,"start":0.0,"end":2.0,"a":"회의","b":"회의록"}])
        );
        for (i, slot) in ["a", "b"].iter().enumerate() {
            let stats = &result["modelStats"][i];
            assert_eq!(stats["slot"], *slot);
            assert_eq!(stats["status"], "ok");
            assert_eq!(stats["selected"], 1);
            assert_eq!(stats["attempted"], 1);
            assert_eq!(stats["actual"], 1);
            assert_eq!(stats["missing"], 0);
            assert_eq!(stats["skipped"], 0);
            assert!(stats["elapsedMs"].is_number());
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            assert!(stats["peakRssBytes"].as_u64().is_some_and(|v| v > 0));
        }
        assert_eq!(
            events
                .borrow()
                .iter()
                .filter(|v| v["type"] == "partial")
                .count(),
            2
        );
        // One damaged config leaves the other transcript available.
        fs::write(root.path().join("A/config.json"), "[]").unwrap();
        let result = transcribe(&request, root.path(), &plan, &child, &cancel, &emit, &|_| false).unwrap();
        assert_eq!(result["rows"][0]["a"], "");
        assert_eq!(result["rows"][0]["b"], "회의록");
        let stats = &result["modelStats"][0];
        assert_eq!(stats["status"], "unavailable");
        assert_eq!(stats["selected"], 1);
        assert_eq!(stats["attempted"], 0);
        assert_eq!(stats["missing"], 1);
        assert!(stats["elapsedMs"].is_null());
        assert!(stats["peakRssBytes"].is_null());
        assert!(events.borrow().iter().any(|v| v["type"] == "warning"));
    }

    #[test]
    fn qwen_alone_uses_the_qwen_decoder_and_saves_the_first_transcript() {
        let root = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let mut plan = Plan::parse("qwen").unwrap();
        let Plan::Fast([model]) = &mut plan else { panic!("expected one model") };
        model.files = fixture("B").files;
        install(root.path(), model);
        assert_eq!(plan.ready(root.path(), &cancel), [true, false]);
        let wav = segments::audio(2, |_| 8);
        let child = sidecar::script(
            r#"
case "$line" in
    *transcriptMode*) exit 10 ;;
    *'"engine":"b"'*'/Qwen3-ASR-1.7B"'*) echo '{"index":0,"text":"Jenkins 배포"}' ;;
    *) exit 9 ;;
esac"#,
        );
        let result = transcribe(&json!({"wav":wav.path(), "opts":{"transcriptMode":"verbatim"}}), root.path(), &plan, &child, &cancel, &|_| {}, &|_| false).unwrap();
        assert_eq!(result["modelStats"].as_array().unwrap().len(), 1);
        assert_eq!(result["modelStats"][0]["slot"], "a");
        assert_eq!(result["modelStats"][0]["label"], "Qwen3-ASR 1.7B");
        assert_eq!(result["rows"], json!([{
            "id":0, "start":0.0, "end":2.0, "a":"Jenkins 배포", "b":"", "bSkipped":true
        }]));
    }

    #[test]
    fn koasr_runs_alone_or_as_the_first_of_two_readings() {
        let root = tempfile::tempdir().unwrap();
        let mut single = Plan::parse("koasr").unwrap();
        let mut dual = Plan::parse("koasr_high").unwrap();
        let Plan::Fast([nano]) = &mut single else { panic!("expected KoASR alone") };
        let Plan::Both([first, second]) = &mut dual else { panic!("expected both models") };
        for model in [nano, first, second] {
            model.files = fixture("A").files;
            install(root.path(), model);
        }
        let cancel = AtomicBool::new(false);
        let wav = segments::audio(2, |_| 8);
        let request = json!({"wav":wav.path()});
        let child = sidecar::script(
            r#"
case "$line" in
    *'"engine":"b"'*'/Qwen3-ASR-1.7B"'*) echo '{"index":0,"text":"승인 보류"}' ;;
    *'"engine":"a"'*'/koasr-nano-450m"'*'"transcriptMode":"clean"'*) echo '{"index":0,"text":"승인은 보류"}' ;;
    *) exit 9 ;;
esac"#,
        );
        let infer = |plan: &Plan, emit: &dyn Fn(Value)| {
            transcribe(&request, root.path(), plan, &child, &cancel, emit, &|_| false)
        };
        let result = infer(&single, &|_| {}).unwrap();
        assert_eq!(result["rows"][0]["a"], "승인은 보류");
        assert_eq!(result["rows"][0]["b"], "");
        assert_eq!(result["rows"][0]["bSkipped"], true);
        let result = infer(&dual, &|_| {}).unwrap();
        assert_eq!(result["rows"][0]["a"], "승인은 보류");
        assert_eq!(result["rows"][0]["b"], "승인 보류");
        assert!(result["rows"][0].get("bSkipped").is_none());

        // Status is cheap, but a damaged same-size offline copy must never be loaded.
        fs::write(root.path().join("koasr-nano-450m/model.safetensors"), "xyz").unwrap();
        assert_eq!(single.ready(root.path(), &cancel), [true, false]);
        assert!(infer(&single, &|_| {}).unwrap_err().contains("SHA-256"));
        let events = RefCell::new(Vec::new());
        let result = infer(&dual, &|v| events.borrow_mut().push(v)).unwrap();
        assert_eq!(result["rows"][0]["a"], "");
        assert_eq!(result["rows"][0]["b"], "승인 보류");
        assert!(events.borrow().iter().any(|e| e["type"] == "warning"));
        assert_eq!(result["modelStats"][0]["status"], "failed");
        assert_eq!(result["modelStats"][0]["attempted"], 0);
        assert!(result["modelStats"][0]["peakRssBytes"].is_null());
    }

    #[test]
    fn koasr_primary_selects_segments_and_preserves_empty_speech_cues() {
        let root = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        // Four spans. Only the first has sustained energy above the review floor.
        let wav = segments::audio(10, |i| match i / segments::RATE {
            0 => 116,
            3 | 6 | 9 => 8,
            _ => 0,
        });
        let child = sidecar::script(r#"
case "$line" in
    *'"engine":"a"'*'/koasr-nano-450m"'*)
        echo '{"index":0,"text":""}'
        echo '{"index":1,"text":"회의 시작합니다"}'
        echo '{"index":2,"text":"그로파너를 봅니다"}'
        echo '{"index":3,"text":""}' ;;
    *'"engine":"b"'*'/Qwen3-ASR-1.7B"'*'"segments":[[0,19840],[92160,115840],[140160,160000]]'*)
        echo '{"index":0,"text":"들리시나요"}'
        echo '{"index":1,"text":"Grafana를 봅니다"}'
        echo '{"index":2,"text":""}' ;;
    *'"engine":"b"'*'/Qwen3-ASR-1.7B"'*'"segments":[[0,19840],[44160,67840],[92160,115840],[140160,160000]]'*)
        echo '{"index":0,"text":"들리시나요"}'
        echo '{"index":1,"text":"회의 시작합니다"}'
        echo '{"index":2,"text":"Grafana를 봅니다"}'
        echo '{"index":3,"text":""}' ;;
    *) exit 9 ;;
esac"#);
        for profile in ["koasr", "koasr_balanced", "koasr_high"] {
            let mut plan = Plan::parse(profile).unwrap();
            let models: &mut [Model] = match &mut plan {
                Plan::Fast(m) => m,
                Plan::Both(m) | Plan::Balanced(m) => m,
            };
            for model in models {
                model.files = fixture("A").files;
                install(root.path(), model);
            }
            let result = transcribe(
                &json!({"wav":wav.path()}), root.path(), &plan, &child, &cancel,
                &|e| assert_ne!(e["type"], "warning"), &|_| false,
            ).unwrap();
            let rows = &result["rows"];
            assert_eq!(rows[0]["a"], "");
            assert_eq!(rows[0]["quietCheck"], true);
            assert_eq!(rows[0]["b"], if profile == "koasr" { "" } else { "들리시나요" });
            assert_eq!(rows[1]["bSkipped"] == true, profile != "koasr_high");
            assert_eq!(rows[1]["b"], if profile == "koasr_high" { "회의 시작합니다" } else { "" });
            assert_eq!(rows[2]["a"], "그로파너를 봅니다");
            assert_eq!(rows[2]["b"], if profile == "koasr" { "" } else { "Grafana를 봅니다" });
            assert_eq!(rows[3]["a"], "");
            assert_eq!(rows[3]["b"], "");
            assert!(rows[3].get("quietCheck").is_none());
        }
    }

    #[test]
    fn punctuation_keeps_both_readings_and_the_missing_speech_cue() {
        let root = tempfile::tempdir().unwrap();
        let plan = Plan::Balanced([fixture("A"), fixture("B")]);
        for model in plan.models() {
            install(root.path(), model);
        }
        let wav = segments::audio(2, |_| 116);
        let child = sidecar::script(r#"
case "$line" in
    *'"engine":"a"'*) echo '{"index":0,"text":"..."}' ;;
    *'"engine":"b"'*) echo '{"index":0,"text":"결정을 보류합니다"}' ;;
esac"#);
        let result = transcribe(
            &json!({"wav":wav.path()}), root.path(), &plan, &child, &AtomicBool::new(false),
            &|e| assert_ne!(e["type"], "warning"), &|_| false,
        ).unwrap();
        let row = &result["rows"][0];
        assert_eq!(row["a"], "...");
        assert_eq!(row["b"], "결정을 보류합니다");
        assert_eq!(row["quietCheck"], true);
    }

    #[test]
    fn damaged_koasr_is_never_loaded_but_qwen_can_complete_the_job() {
        let root = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let mut plan = Plan::parse("koasr_balanced").unwrap();
        let Plan::Balanced(models) = &mut plan else { panic!("expected two models") };
        for model in models {
            model.files = fixture("A").files;
            install(root.path(), model);
        }
        fs::write(root.path().join("koasr-nano-450m/model.safetensors"), "bad").unwrap();
        let wav = segments::audio(2, |_| 116);
        let child = sidecar::script(r#"
case "$line" in
    *'"engine":"b"'*) echo '{"index":0,"text":"대체 전사"}' ;;
    *) exit 9 ;;
esac"#);
        let events = RefCell::new(Vec::new());
        let result = transcribe(
            &json!({"wav":wav.path()}), root.path(), &plan, &child, &cancel,
            &|e| events.borrow_mut().push(e), &|_| false,
        ).unwrap();
        let row = &result["rows"][0];
        assert_eq!(row["a"], "");
        assert_eq!(row["b"], "대체 전사");
        assert_eq!(result["modelStats"][1]["selectionReasons"], json!({"fallback":1}));
        assert!(row.get("bSkipped").is_none());
        assert!(row.get("quietCheck").is_none());
        let events = events.borrow();
        let mut warnings = events.iter().filter(|e| e["type"] == "warning");
        assert!(warnings.next().unwrap()["message"].as_str().unwrap().contains("SHA-256"));
        assert!(warnings.next().is_none());
    }

    #[test]
    fn fast_and_unflagged_balanced_skip_the_second_process() {
        let root = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let wav = segments::audio(2, |_| 8);
        let request = json!({"wav":wav.path()});
        let fast = Plan::Fast([fixture("A")]);
        let balanced = Plan::Balanced([fixture("A"), fixture("B")]);
        for model in balanced.models() {
            install(root.path(), model);
        }
        assert_eq!(fast.ready(root.path(), &cancel), [true, false]);
        assets::prepare(root.path(), fast.models(), &cancel, &|_| {}).unwrap();
        for (plan, text) in [(&fast, "대기 3분"), (&balanced, "준비됐습니다")] {
            let child = sidecar::script(&format!(r#"
case "$line" in
    *'"engine":"a"'*) echo '{{"index":0,"text":"{text}"}}' ;;
    *) exit 9 ;;
esac"#));
            let events = RefCell::new(Vec::new());
            let result = transcribe(&request, root.path(), plan, &child, &cancel, &|v| {
                events.borrow_mut().push(v);
            }, &|_| false).unwrap();
            let row = &result["rows"][0];
            assert_eq!(row["a"], text);
            assert_eq!(row["b"], "");
            assert_eq!(row["bSkipped"], true);
            if matches!(plan, Plan::Balanced(_)) {
                let stats = &result["modelStats"][1];
                assert_eq!(stats["status"], "skipped");
                assert_eq!(stats["skipped"], 1);
                assert_eq!(stats["selected"], 0);
                assert_eq!(stats["missing"], 0);
                assert!(stats["elapsedMs"].is_null());
                assert!(stats["peakRssBytes"].is_null());
            }
            let events = events.borrow();
            assert!(events.iter().all(|e| e["type"] != "warning"));
            assert!(events.iter().any(|e| e["type"] == "partial" && e["rows"][0]["bSkipped"] == true));
            assert_eq!(events.last().unwrap()["progress"], 1.0);
        }
    }

    #[test]
    fn balanced_glossary_feedback_is_local_and_only_rechecks_matching_audio() {
        let root = tempfile::tempdir().unwrap();
        let plan = Plan::Balanced([fixture("A"), fixture("B")]);
        for model in plan.models() {
            install(root.path(), model);
        }
        let wav = segments::audio(4, |i| if i / segments::RATE % 3 == 0 { 8 } else { 0 });
        let cancel = AtomicBool::new(false);
        let child = sidecar::script(
            r#"
case "$line" in
    *private*|*glossary*|*프로젝트*) exit 9 ;;
    *'"engine":"a"'*'"transcriptMode":"verbatim"'*)
        /bin/sleep 0.05
        echo '{"index":0,"text":"준비됐습니다"}'
        echo '{"index":1,"text":"우리 프로젝트 점검"}' ;;
    *transcriptMode*) exit 10 ;;
    *'"engine":"b"'*'"segments":[[44160,64000]]'*)
        echo '{"index":0,"text":"우리 프로젝트 확인"}' ;;
    *) exit 11 ;;
esac"#,
        );
        let request = json!({"wav":wav.path(),"opts":{"transcriptMode":"verbatim",
            "customGlossary":"private","glossary":"private"}});
        let result = transcribe(
            &request, root.path(), &plan, &child, &cancel,
            &|event| assert_ne!(event["type"], "warning"),
            &|s| s.contains("프로젝트"),
        ).unwrap();
        let rows = &result["rows"];
        assert_eq!(rows[0]["bSkipped"], true);
        assert!(rows[0].get("glossaryCheck").is_none());
        assert_eq!(rows[1]["glossaryCheck"], true);
        assert_eq!(rows[1]["b"], "우리 프로젝트 확인");
        assert_eq!(result["modelStats"][1]["selectionReasons"], json!({"glossary":1}));
        let stats = &result["modelStats"];
        assert!(stats[0]["elapsedMs"].as_u64().unwrap() >= 40);
        assert_eq!(stats[1]["selected"], 1);
        assert_eq!(stats[1]["actual"], 1);
        assert_eq!(stats[1]["skipped"], 1);
        assert_eq!(stats[1]["missing"], 0);
    }

    #[test]
    fn glossary_does_not_duplicate_primary_selection_reasons() {
        let root = tempfile::tempdir().unwrap();
        let plan = Plan::Balanced([fixture("A"), fixture("B")]);
        for model in plan.models() {
            install(root.path(), model);
        }
        let wav = segments::audio(10, |i| if i / segments::RATE % 3 == 0 { 8 } else { 0 });
        let child = sidecar::script(r#"
case "$line" in
    *'"engine":"a"'*)
        echo '{"index":0,"text":"서버 재시작을 보류합니다"}'
        echo '{"index":1,"text":"그로파너"}'
        echo '{"index":2,"text":"네 네 네"}'
        echo '{"index":3,"text":"우리 프로젝트"}' ;;
    *'"engine":"b"'*)
        for i in 0 1 2 3; do echo '{"index":'"$i"',"text":"대조"}'; done ;;
esac"#);
        let result = transcribe(
            &json!({"wav":wav.path()}), root.path(), &plan, &child,
            &AtomicBool::new(false), &|e| assert_ne!(e["type"], "warning"), &|_| true,
        ).unwrap();
        let b = &result["modelStats"][1];
        assert_eq!(b["attempted"], 4);
        assert_eq!(b["selectionReasons"], json!({"term":1, "glossary":1, "repeat":1, "action":1}));
        assert!(result["rows"].as_array().unwrap().iter().all(|row| row["glossaryCheck"] == true));
    }

    #[test]
    fn invalid_koasr_modes_are_rejected_before_launch() {
        for mode in [json!("legacy"), json!(""), json!(true), Value::Null] {
            let request = json!({"job":"transcribe","opts":{
                "transcriptMode":mode, "quality":"koasr", "models":"/unused"
            }});
            let error = run_with_review(
                &request, Path::new("/unused"), &AtomicBool::new(false),
                &|_| panic!(), &|_| panic!(),
            ).unwrap_err();
            assert!(error.contains("KoASR 전사 방식"));
        }
    }

    #[test]
    fn missing_counts_empty_and_unreturned_segments_but_excludes_skips() {
        let root = tempfile::tempdir().unwrap();
        let plan = Plan::Balanced([fixture("A"), fixture("B")]);
        for model in plan.models() {
            install(root.path(), model);
        }
        let wav = segments::audio(7, |i| if i / segments::RATE % 3 == 0 { 8 } else { 0 });
        let child = sidecar::script(
            r#"
case "$line" in
    *'"engine":"a"'*)
        echo '{"index":0,"text":"준비됐습니다"}'
        echo '{"index":1,"text":"..."}'
        exit 1 ;;
    *'"engine":"b"'*)
        echo '{"index":0,"text":"보류합니다"}'
        echo '{"index":1,"text":""}' ;;
esac"#,
        );
        let result = transcribe(
            &json!({"wav":wav.path()}), root.path(), &plan, &child,
            &AtomicBool::new(false), &|_| {}, &|_| false,
        ).unwrap();
        let a = &result["modelStats"][0];
        let b = &result["modelStats"][1];
        assert_eq!(a["status"], "failed");
        assert_eq!(a["selected"], 3);
        assert_eq!(a["attempted"], 2);
        assert_eq!(a["actual"], 1);
        assert_eq!(a["missing"], 2);
        assert_eq!(b["status"], "ok");
        assert_eq!(b["selected"], 2);
        assert_eq!(b["attempted"], 2);
        assert_eq!(b["selectionReasons"], json!({"noSpeech":1,"fallback":1}));
        assert_eq!(b["actual"], 1);
        assert_eq!(b["missing"], 1);
        assert_eq!(b["skipped"], 1);
        assert_eq!(result["rows"][1]["b"], "보류합니다");
    }

    #[test]
    fn same_audio_uses_eight_six_or_four_decodes_and_keeps_original_timestamps() {
        let root = tempfile::tempdir().unwrap();
        let high = Plan::Both([fixture("A"), fixture("B")]);
        let balanced = Plan::Balanced([fixture("A"), fixture("B")]);
        let fast = Plan::Fast([fixture("A")]);
        for model in high.models() {
            install(root.path(), model);
        }
        let cancel = AtomicBool::new(false);
        let wav = segments::audio(10, |i| if i / segments::RATE % 3 == 0 { 8 } else { 0 });
        let child = sidecar::script(r#"
case "$line" in
    *'"engine":"a"'*'"segments":[[0,19840],[44160,67840],[92160,115840],[140160,160000]]'*)
        echo '{"index":0,"text":"정상입니다"}'
        echo '{"index":1,"text":"대기 3분"}'
        echo '{"index":2,"text":"이상 없습니다"}'
        echo '{"index":3,"text":""}' ;;
    *'"engine":"b"'*'"segments":[[0,19840],[44160,67840],[92160,115840],[140160,160000]]'*)
        echo '{"index":0,"text":"정상입니다"}'
        echo '{"index":1,"text":"대기 5분"}'
        echo '{"index":2,"text":"이상 없습니다"}'
        echo '{"index":3,"text":"종료합니다"}' ;;
    *'"engine":"b"'*'"segments":[[44160,67840],[140160,160000]]'*)
        echo '{"index":0,"text":"대기 5분"}'
        echo '{"index":1,"text":"종료합니다"}' ;;
    *) exit 9 ;;
esac"#);
        let request = json!({"wav":wav.path()});
        for (plan, expected_b) in [
            (&high, ["정상입니다", "대기 5분", "이상 없습니다", "종료합니다"]),
            (&balanced, ["", "대기 5분", "", "종료합니다"]),
            (&fast, ["", "", "", ""]),
        ] {
            let events = RefCell::new(Vec::new());
            let result = transcribe(&request, root.path(), plan, &child, &cancel, &|v| {
                events.borrow_mut().push(v);
            }, &|_| false)
            .unwrap();
            let rows = result["rows"].as_array().unwrap();
            assert_eq!(rows.len(), 4);
            if matches!(plan, Plan::Balanced(_)) {
                assert_eq!(result["modelStats"][1]["selectionReasons"], json!({"number":1,"noSpeech":1}));
            } else {
                assert!(result["modelStats"][1]["selectionReasons"].is_null());
            }
            for (i, expected) in expected_b.iter().enumerate() {
                assert_eq!(rows[i]["id"], i);
                assert_eq!(rows[i]["start"], [0.0, 2.76, 5.76, 8.76][i]);
                assert_eq!(rows[i]["end"], [1.24, 4.24, 7.24, 10.0][i]);
                assert_eq!(rows[i]["a"], ["정상입니다", "대기 3분", "이상 없습니다", ""][i]);
                assert_eq!(rows[i]["b"], *expected);
                assert_eq!(rows[i]["bSkipped"] == true, expected.is_empty());
            }
            let events = events.borrow();
            assert!(events.iter().all(|e| e["type"] != "warning"));
            let checkpoint = events.iter().rev().find(|e| e["type"] == "partial").unwrap();
            assert_eq!(checkpoint["rows"], result["rows"]);
            let progress: Vec<_> = events.iter().filter_map(|e| e["progress"].as_f64()).collect();
            assert!(progress.windows(2).all(|p| p[0] <= p[1]));
            assert_eq!(progress.last(), Some(&1.0));
        }
    }

    #[test]
    fn interrupted_fast_pass_preserves_every_returned_segment_without_claiming_success() {
        let root = tempfile::tempdir().unwrap();
        let fast = Plan::Fast([fixture("A")]);
        install(root.path(), &fast.models()[0]);
        let cancel = AtomicBool::new(false);
        let wav = segments::audio(7, |i| if i / segments::RATE % 3 == 0 { 8 } else { 0 });
        let child = sidecar::script(r#"
echo '{"index":0,"text":"첫 구간"}'
echo '{"index":1,"text":"둘째 구간"}'
exit 9"#);
        let events = RefCell::new(Vec::new());
        let request = json!({"wav":wav.path()});
        let result = transcribe(&request, root.path(), &fast, &child, &cancel, &|v| {
            events.borrow_mut().push(v);
        }, &|_| false);
        assert!(result.is_err());
        let events = events.borrow();
        let checkpoint = events.iter().rev().find(|e| e["type"] == "partial").unwrap();
        assert_eq!(checkpoint["rows"].as_array().unwrap().len(), 2);
        assert_eq!(checkpoint["rows"][1]["a"], "둘째 구간");
        assert!(events.iter().all(|e| e["progress"] != 1.0));
    }

    #[test]
    fn a_bad_trailer_keeps_checkpoints_but_requires_a_healthy_decoder_to_finish() {
        let root = tempfile::tempdir().unwrap();
        let fast = Plan::Fast([fixture("A")]);
        let both = Plan::Both([fixture("A"), fixture("B")]);
        for model in both.models() {
            install(root.path(), model);
        }
        let wav = segments::audio(2, |_| 8);
        let request = json!({"wav":wav.path()});
        let child = sidecar::script(r#"
echo '{"index":0,"text":"정산 확인"}'
case "$line" in
    *'"engine":"a"'*) printf '{"error":' ;;
esac"#);
        let events = RefCell::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let infer = |plan: &Plan| {
            transcribe(&request, root.path(), plan, &child, &cancel,
                &|e| events.borrow_mut().push(e), &|_| false)
        };
        assert!(infer(&fast).is_err());
        assert!(events.borrow().iter().any(|e| e["type"] == "partial" && e["rows"][0]["a"] == "정산 확인"));
        assert!(events.borrow().iter().any(|e| e["type"] == "warning"));
        assert!(events.borrow().iter().all(|e| e["progress"] != 1.0));
        let result = infer(&both).unwrap();
        assert_eq!(result["modelStats"][0]["status"], "failed");
        assert_eq!(result["modelStats"][1]["status"], "ok");
        assert_eq!(result["rows"][0]["b"], "정산 확인");
    }

    #[test]
    fn balanced_reports_failed_passes_without_marking_them_as_skips() {
        let root = tempfile::tempdir().unwrap();
        let plan = Plan::Balanced([fixture("A"), fixture("B")]);
        for model in plan.models() {
            install(root.path(), model);
        }
        let cancel = AtomicBool::new(false);
        let wav = segments::audio(2, |_| 8);
        let request = json!({"wav":wav.path()});
        for working in ["a", "b"] {
            let child = sidecar::script(&format!(r#"
case "$line" in
    *'"engine":"{working}"'*) echo '{{"index":0,"text":"대기 3분"}}' ;;
    *) exit 9 ;;
esac"#));
            let events = RefCell::new(Vec::new());
            let result = transcribe(&request, root.path(), &plan, &child, &cancel, &|v| {
                events.borrow_mut().push(v);
            }, &|_| false).unwrap();
            assert_eq!(result["rows"][0][working], "대기 3분");
            assert!(result["rows"][0].get("bSkipped").is_none());
            assert!(events.borrow().iter().any(|e| e["type"] == "warning"));
            let failed = &result["modelStats"][usize::from(working == "a")];
            assert_eq!(failed["status"], "failed");
            assert_eq!(failed["missing"], 1);
            assert_eq!(failed["skipped"], 0);
            assert!(failed["peakRssBytes"].is_null());
        }
    }

    #[test]
    fn current_engine_rejects_retired_profiles() {
        for quality in ["fast", "balanced", "high", "standard", "light", "koasr_dual"] {
            assert!(!is_quality(quality), "{quality}");
        }
    }

    #[test]
    fn sparse_long_output_gets_a_second_reading_and_a_persistent_cue_even_on_agreement() {
        let root = tempfile::tempdir().unwrap();
        let mut plan = Plan::parse("koasr_balanced").unwrap();
        let Plan::Balanced(models) = &mut plan else { panic!("expected pair") };
        for model in models {
            model.files = fixture("A").files;
            install(root.path(), model);
        }
        let wav = segments::audio(20, |_| 116);
        let child = sidecar::script(r#"
case "$line" in
    *'"language":"auto"'*) echo '{"index":0,"text":"회의 내용을 정리하겠습니다"}' ;;
    *) exit 9 ;;
esac"#);
        let result = transcribe(
            &json!({"wav":wav.path(),"opts":{"language":"auto"}}), root.path(),
            &plan, &child, &AtomicBool::new(false), &|e| assert_ne!(e["type"], "warning"), &|_| false,
        ).unwrap();
        let row = &result["rows"][0];
        assert_eq!(row["a"], "회의 내용을 정리하겠습니다");
        assert_eq!(row["a"], row["b"]);
        assert_eq!(row["coverageCheck"], true);
        assert_eq!(result["modelStats"][1]["selectionReasons"], json!({"sparse":1}));
        assert!(row.get("bSkipped").is_none());
    }

    #[test]
    fn profiles_and_offline_status() {
        let temp = tempfile::tempdir().unwrap();
        for (profile, total) in [
            ("qwen", 4_703_054_030),
            ("koasr", 942_443_090),
            ("koasr_balanced", 5_645_497_120),
            ("koasr_high", 5_645_497_120),
        ] {
            assert!(is_quality(profile));
            let plan = Plan::parse(profile).unwrap();
            assert_eq!(
                plan.models().iter()
                    .flat_map(|m| m.files)
                    .map(|a| a.bytes)
                    .sum::<u64>(),
                total
            );
            let req = json!({"job":"status","opts":{"models":temp.path(),"quality":profile}});
            let status = run(
                &req,
                Path::new("missing"),
                &AtomicBool::new(false),
                &|_| panic!(),
            )
            .unwrap();
            assert_eq!(status, json!({"ready":{"a":false,"b":false}}));
        }
        assert!(!is_quality("unknown"));
    }
}
