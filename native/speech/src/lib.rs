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
};

struct Asset {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

enum Decoder {
    Cohere,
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
            "fast" => Some(Self::Fast([FULL])),
            "qwen" => Some(Self::Fast([LARGE])),
            "koasr" => Some(Self::Fast([KOASR])),
            "koasr_dual" => Some(Self::Both([FULL, KOASR])),
            "balanced" => Some(Self::Balanced([FULL, LARGE])),
            "high" => Some(Self::Both([FULL, LARGE])),
            // Preserve the original model choices of existing installations.
            "light" => Some(Self::Both([NANO, SMALL])),
            "standard" => Some(Self::Both([FULL, SMALL])),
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

    fn skip_second(&self, text: &str, samples: usize) -> bool {
        match self {
            Self::Fast(_) => true,
            Self::Balanced(_) => !selection::needs_review(text, samples),
            Self::Both(_) => false,
        }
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
    let plan = Plan::parse(opts["quality"].as_str().unwrap_or("high"))
        .ok_or("전사 모드를 확인하세요.")?;
    match req["job"].as_str() {
        Some("status") => (),
        Some("prepare") => assets::prepare(&root, plan.models(), cancel, emit)?,
        Some("transcribe") => return transcribe(req, &root, &plan, sidecar, cancel, emit),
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
) -> Result<Value, String> {
    let opts = &req["opts"];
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
        .map(|(id, &[lo, hi])| {
            json!({
                "id":id,"start":lo as f64 / segments::RATE as f64,
                "end":hi as f64 / segments::RATE as f64,"a":"","b":""
            })
        })
        .collect();
    let models = plan.models();
    let mut completed = 0;
    let mut received = false;
    for (slot, model) in models.iter().enumerate() {
        check_cancel(cancel)?;
        let key = ["a", "b"][slot];
        // The sidecar numbers only the submitted spans, starting at zero.
        // Missing A results (including a failed run) are always eligible for B.
        let indices: Vec<_> = (0..rows.len())
            .filter(|&i| slot == 0 || rows[i]["bSkipped"] != true)
            .collect();
        let n = indices.len();
        if n == 0 {
            continue;
        }
        let label = model.label;
        if !ready[slot] {
            warning(emit, &format!("{label} 모델이 준비되지 않아 다른 모델의 결과만 제공합니다."));
            continue;
        }
        let fraction = |done: usize| (slot as f64 + done as f64 / n as f64) / models.len() as f64;
        // The KoASR adapter rewrites tensor names on a temporary copy. Check the
        // original even for offline installs, once per run and never on status.
        if model.name == catalog::KOASR.name {
            progress(emit, &format!("{label} 원본 가중치 확인 중"), fraction(0));
            if !model.weights_verified(root, cancel) {
                check_cancel(cancel)?;
                let message = format!("{label} 원본 가중치의 SHA-256이 일치하지 않습니다. 설정에서 모델 검사 및 복구를 누르거나 오프라인 모델을 교체해 주세요.");
                if !received {
                    return Err(message);
                }
                warning(emit, &message);
                continue;
            }
        }
        progress(emit, &format!("{label} 불러오는 중"), fraction(0));
        let selected: Vec<_> = indices.iter().map(|&i| spans[i]).collect();
        let engine = match model.decoder {
            Decoder::Cohere => "a",
            Decoder::Qwen => "b",
        };
        let input = json!({
            "engine":engine,"root":root.join(model.name),"wav":wav,"language":language,
            "glossary":opts["glossary"].as_str().unwrap_or_default(),"segments":selected
        });
        let mut pending = false;
        let result = sidecar::infer(sidecar, input, n, cancel, |i, text| {
            received |= !text.is_empty();
            let row = indices[i];
            rows[row][key] = Value::String(text.to_owned());
            if slot == 0 && plan.skip_second(text, spans[row][1] - spans[row][0]) {
                rows[row]["bSkipped"] = Value::Bool(true);
            }
            let done = i + 1;
            completed = completed.max(row + 1);
            progress(
                emit,
                &format!("{label} 전사 중 · {done}/{n}"),
                fraction(done),
            );
            pending = !(done == 1 || done % 5 == 0 || done == n);
            if !pending {
                emit(json!({"type":"partial","rows":&rows[..completed]}));
            }
        });
        // A failed or cancelled decoder may stop between scheduled checkpoints.
        if pending {
            emit(json!({"type":"partial","rows":&rows[..completed]}));
        }
        check_cancel(cancel)?;
        if let Err(message) = result {
            warning(emit, &format!("{label} 전사 오류. {message}"));
        }
    }
    if completed < rows.len() {
        return Err("전사 엔진이 모든 구간을 처리하지 못했습니다. 모델과 메모리를 확인하세요.".into());
    }
    if !received {
        return Err("전사된 내용이 없습니다. 모델 설치 상태와 원본 소리를 확인하세요.".into());
    }
    progress(emit, "로컬 전사 완료", 1.0);
    Ok(json!({"rows":rows}))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{cell::RefCell, fs};

    // Tiny exact fixtures exercise offline verification and the full
    // two-process protocol without a GPU, a network or any model weights.
    fn fixture(name: &'static str) -> Model {
        Model {
            decoder: if name == "A" { Decoder::Cohere } else { Decoder::Qwen },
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
            "opts":{"language":"ko","model":"secret","baseURL":"secret"}});
        let events = RefCell::new(Vec::new());
        let emit = |v| events.borrow_mut().push(v);
        let result = transcribe(&request, root.path(), &plan, &child, &cancel, &emit).unwrap();
        assert_eq!(
            result,
            json!({"rows":[{"id":0,"start":0.0,"end":2.0,"a":"회의","b":"회의록"}]})
        );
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
        let result = transcribe(&request, root.path(), &plan, &child, &cancel, &emit).unwrap();
        assert_eq!(result["rows"][0]["a"], "");
        assert_eq!(result["rows"][0]["b"], "회의록");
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
    *'"engine":"b"'*'/Qwen3-ASR-1.7B"'*) echo '{"index":0,"text":"Jenkins 배포"}' ;;
    *) exit 9 ;;
esac"#,
        );
        let result = transcribe(&json!({"wav":wav.path()}), root.path(), &plan, &child, &cancel, &|_| {}).unwrap();
        assert_eq!(result["rows"], json!([{
            "id":0, "start":0.0, "end":2.0, "a":"Jenkins 배포", "b":"", "bSkipped":true
        }]));
    }

    #[test]
    fn koasr_runs_alone_or_as_a_distinct_full_second_pass() {
        let root = tempfile::tempdir().unwrap();
        let mut single = Plan::parse("koasr").unwrap();
        let mut dual = Plan::parse("koasr_dual").unwrap();
        let Plan::Fast([nano]) = &mut single else { panic!("expected KoASR alone") };
        let Plan::Both([full, second]) = &mut dual else { panic!("expected both models") };
        for model in [nano, full, second] {
            model.files = fixture("A").files;
            install(root.path(), model);
        }
        let cancel = AtomicBool::new(false);
        let wav = segments::audio(2, |_| 8);
        let request = json!({"wav":wav.path()});
        let child = sidecar::script(
            r#"
case "$line" in
    *'"engine":"a"'*'/cohere-transcribe-2.0"'*) echo '{"index":0,"text":"승인 보류"}' ;;
    *'"engine":"a"'*'/koasr-nano-450m"'*) echo '{"index":0,"text":"승인은 보류"}' ;;
    *) exit 9 ;;
esac"#,
        );
        let infer = |plan: &Plan, emit: &dyn Fn(Value)| {
            transcribe(&request, root.path(), plan, &child, &cancel, emit)
        };
        let result = infer(&single, &|_| {}).unwrap();
        assert_eq!(result["rows"][0]["a"], "승인은 보류");
        assert_eq!(result["rows"][0]["b"], "");
        assert_eq!(result["rows"][0]["bSkipped"], true);
        let result = infer(&dual, &|_| {}).unwrap();
        assert_eq!(result["rows"][0]["a"], "승인 보류");
        assert_eq!(result["rows"][0]["b"], "승인은 보류");
        assert!(result["rows"][0].get("bSkipped").is_none());

        // Status is cheap, but a damaged same-size offline copy must never be loaded.
        fs::write(root.path().join("koasr-nano-450m/model.safetensors"), "xyz").unwrap();
        assert_eq!(single.ready(root.path(), &cancel), [true, false]);
        assert!(infer(&single, &|_| {}).unwrap_err().contains("SHA-256"));
        let events = RefCell::new(Vec::new());
        let result = infer(&dual, &|v| events.borrow_mut().push(v)).unwrap();
        assert_eq!(result["rows"][0]["a"], "승인 보류");
        assert_eq!(result["rows"][0]["b"], "");
        assert!(events.borrow().iter().any(|e| e["type"] == "warning"));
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
            }).unwrap();
            let row = &result["rows"][0];
            assert_eq!(row["a"], text);
            assert_eq!(row["b"], "");
            assert_eq!(row["bSkipped"], true);
            let events = events.borrow();
            assert!(events.iter().all(|e| e["type"] != "warning"));
            assert!(events.iter().any(|e| e["type"] == "partial" && e["rows"][0]["bSkipped"] == true));
            assert_eq!(events.last().unwrap()["progress"], 1.0);
        }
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
            })
            .unwrap();
            let rows = result["rows"].as_array().unwrap();
            assert_eq!(rows.len(), 4);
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
        });
        assert!(result.is_err());
        let events = events.borrow();
        let checkpoint = events.iter().rev().find(|e| e["type"] == "partial").unwrap();
        assert_eq!(checkpoint["rows"].as_array().unwrap().len(), 2);
        assert_eq!(checkpoint["rows"][1]["a"], "둘째 구간");
        assert!(events.iter().all(|e| e["progress"] != 1.0));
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
            }).unwrap();
            assert_eq!(result["rows"][0][working], "대기 3분");
            assert!(result["rows"][0].get("bSkipped").is_none());
            assert!(events.borrow().iter().any(|e| e["type"] == "warning"));
        }
    }

    #[test]
    fn profiles_and_offline_status() {
        let temp = tempfile::tempdir().unwrap();
        for (profile, total) in [
            ("light", 2_796_166_238),
            ("standard", 6_178_842_392),
            ("fast", 4_298_282_992),
            ("qwen", 4_703_054_030),
            ("koasr", 942_443_090),
            ("koasr_dual", 5_240_726_082),
            ("balanced", 9_001_337_022),
            ("high", 9_001_337_022),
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
