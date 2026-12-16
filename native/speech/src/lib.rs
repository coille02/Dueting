//! Local dual transcription for Dueting. Only the explicit prepare job may
//! fetch public model files. Inference runs offline in a short-lived process.
mod assets;
mod catalog;
mod segments;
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

struct Model {
    name: &'static str,
    label: &'static str,
    owner: &'static str,
    revision: &'static str,
    files: &'static [Asset],
}

fn models(quality: &str) -> [Model; 2] {
    use catalog::*;
    match quality {
        "light" => [NANO, SMALL],
        "high" => [FULL, LARGE],
        _ => [FULL, SMALL],
    }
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
    let pair = models(opts["quality"].as_str().unwrap_or("standard"));
    match req["job"].as_str() {
        Some("status") => (),
        Some("prepare") => assets::prepare(&root, &pair, cancel, emit)?,
        Some("transcribe") => return transcribe(req, &root, &pair, sidecar, cancel, emit),
        _ => return Err("요청한 작업을 찾을 수 없습니다.".into()),
    }
    let [a, b] = pair.each_ref().map(|model| model.ready(&root, cancel));
    check_cancel(cancel)?;
    Ok(json!({"ready":{"a":a,"b":b}}))
}

fn transcribe(
    req: &Value,
    root: &Path,
    pair: &[Model; 2],
    sidecar: &Path,
    cancel: &AtomicBool,
    emit: &dyn Fn(Value),
) -> Result<Value, String> {
    let opts = &req["opts"];
    let ready = pair.each_ref().map(|model| model.ready(root, cancel));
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
    let n = rows.len();
    let mut completed = 0;
    let mut received = false;
    for (slot, key) in ["a", "b"].iter().copied().enumerate() {
        check_cancel(cancel)?;
        let model = &pair[slot];
        let label = model.label;
        if !ready[slot] {
            warning(
                emit,
                &format!("{label} 모델이 준비되지 않아 전사 한 건만 제공합니다."),
            );
            continue;
        }
        progress(emit, &format!("{label} 불러오는 중"), slot as f64 / 2.0);
        let input = json!({
            "engine":key,"root":root.join(model.name),"wav":wav,"language":language,
            "glossary":opts["glossary"].as_str().unwrap_or_default(),"segments":spans
        });
        let result = sidecar::infer(sidecar, input, n, cancel, |i, text| {
            received |= !text.is_empty();
            rows[i][key] = Value::String(text.to_owned());
            let done = i + 1;
            completed = completed.max(done);
            progress(
                emit,
                &format!("{label} 전사 중 · {done}/{n}"),
                (slot as f64 + done as f64 / n as f64) / 2.0,
            );
            if done == 1 || done % 5 == 0 || done == n {
                emit(json!({"type":"partial","rows":&rows[..completed]}));
            }
        });
        check_cancel(cancel)?;
        if let Err(message) = result {
            warning(emit, &format!("{label} 전사 오류. {message}"));
        }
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
        let models = [fixture("A"), fixture("B")];
        let cancel = AtomicBool::new(false);
        for model in &models {
            install(root.path(), model);
        }
        assets::prepare(root.path(), &models, &cancel, &|_| {}).unwrap();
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
        let result = transcribe(&request, root.path(), &models, &child, &cancel, &emit).unwrap();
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
        let result = transcribe(&request, root.path(), &models, &child, &cancel, &emit).unwrap();
        assert_eq!(result["rows"][0]["a"], "");
        assert_eq!(result["rows"][0]["b"], "회의록");
        assert!(events.borrow().iter().any(|v| v["type"] == "warning"));
    }

    #[test]
    fn profiles_and_offline_status() {
        let temp = tempfile::tempdir().unwrap();
        for (profile, total) in [
            ("light", 2_796_166_238),
            ("standard", 6_178_842_392),
            ("high", 9_001_337_022),
        ] {
            let pair = models(profile);
            assert_eq!(
                pair.iter()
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
    }
}
