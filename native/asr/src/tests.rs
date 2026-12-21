use super::*;
use std::{cell::Cell, fs, rc::Rc};
use tempfile::tempdir;

fn fixture(plan: Value) -> (tempfile::TempDir, String) {
    let dir = tempdir().unwrap();
    let wav = dir.path().join("test.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&wav, spec).unwrap();
    for sample in [i16::MIN, 0, 16_384, i16::MAX] {
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
    let data = json!({"root":dir.path(), "wav":wav, "engine":"a", "language":"ko",
        "glossary":"용어", "segments":plan});
    (dir, data.to_string())
}

#[test]
fn koasr_load_receives_mode_and_old_requests_stay_clean() {
    let (_dir, data) = fixture(json!([[0, 1]]));
    for mode in [None, Some("clean"), Some("verbatim")] {
        let mut req: Value = serde_json::from_str(&data).unwrap();
        if let Some(value) = mode {
            req["transcriptMode"] = json!(value);
        }
        let mut output = Vec::new();
        transcribe(req.to_string().as_bytes(), &mut output, |job| {
            assert!(matches!(job.engine, Engine::Koasr));
            let label = match job.transcript_mode {
                KoasrMode::Clean => "clean",
                KoasrMode::Verbatim => "verbatim",
            };
            Ok(Box::new(move |_| Ok(label.into())))
        })
        .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&output).unwrap(),
            json!({"index":0, "text":mode.unwrap_or("clean")})
        );
    }
}

#[test]
fn invalid_transcript_mode_is_rejected_before_loading() {
    let (_dir, data) = fixture(json!([[0, 1]]));
    let mut job: Value = serde_json::from_str(&data).unwrap();
    for mode in [json!("verbatimm"), json!("Clean"), json!(null), json!(true)] {
        job["transcriptMode"] = mode;
        let err = transcribe(job.to_string().as_bytes(), io::sink(), |_| {
            panic!("a malformed mode must not reach the decoder")
        });
        assert_eq!(err, Err(INVALID_REQUEST));
    }
}

#[test]
fn loads_once_streams_in_order_and_skips_digital_silence() {
    let (_dir, data) = fixture(json!([[0, 1], [1, 2], [2, 4]]));
    let mut output = Vec::new();
    let calls = Rc::new(Cell::new(0));
    transcribe(data.as_bytes(), &mut output, |_| {
        let calls = calls.clone();
        Ok(Box::new(move |samples| {
            assert_eq!(samples[0], [-1.0, 0.5][calls.get()]);
            calls.set(calls.get() + 1);
            Ok(" 첫 줄\n둘째 줄 ".into())
        }))
    })
    .unwrap();
    assert_eq!(calls.get(), 2);
    let rows: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        rows,
        vec![
            json!({"index":0,"text":"첫 줄\n둘째 줄"}),
            json!({"index":1,"text":""}),
            json!({"index":2,"text":"첫 줄\n둘째 줄"})
        ]
    );
}

#[test]
fn checks_complete_plan_before_loading() {
    for plan in [
        json!([]),
        json!([[0, 1], [2, 2]]),
        json!([[0, 5]]),
        json!([[3, 1]]),
    ] {
        let (_dir, data) = fixture(plan);
        let mut output = Vec::new();
        assert!(transcribe(data.as_bytes(), &mut output, |_| panic!("unexpected load")).is_err());
        assert!(output.is_empty());
    }
}

#[test]
fn rejects_converted_weights_and_invalid_shard_paths() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("config.json"), r#"{"quantization":{"bits":4}}"#).unwrap();
    fs::write(root.join("model.safetensors"), b"").unwrap();
    assert!(assets::validate(root).is_err());
    fs::write(root.join("config.json"), "{}").unwrap();
    assert!(assets::validate(root).is_ok());
    fs::write(
        root.join("model.safetensors.index.json"),
        r#"{"weight_map":{"k":"../x.safetensors"}}"#,
    )
    .unwrap();
    assert!(assets::validate(root).is_err());
}

#[cfg(unix)]
#[test]
fn generates_temporary_tokenizer_without_changing_source() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("tokenizer_config.json"),
        r#"{"added_tokens_decoder":{"9":{"content":"b"},"2":{"content":"a"}}}"#,
    )
    .unwrap();
    fs::write(root.join("vocab.json"), "{}").unwrap();
    fs::write(root.join("merges.txt"), "#version: 0.2\na b\n").unwrap();
    fs::write(root.join("model.safetensors"), b"").unwrap();
    fs::write(root.join("tokenizer.json"), "stale").unwrap();
    fs::write(root.join("config.json"), "{}").unwrap();
    assert!(assets::stage_qwen(root).is_err());
    fs::remove_file(root.join("model.safetensors")).unwrap();
    for name in [
        "model.safetensors.index.json",
        "model-00001-of-00002.safetensors",
        "model-00002-of-00002.safetensors",
    ] {
        fs::write(root.join(name), b"").unwrap();
    }
    let stage = assets::stage_qwen(root).unwrap();
    let tokenizer: Value =
        serde_json::from_slice(&fs::read(stage.path().join("tokenizer.json")).unwrap()).unwrap();
    assert_eq!(tokenizer["added_tokens"][0]["id"], 2);
    assert_eq!(tokenizer["model"]["merges"], json!(["a b"]));
    assert_eq!(
        fs::read_to_string(root.join("tokenizer.json")).unwrap(),
        "stale"
    );
    assert!(
        stage
            .path()
            .join("model-00001-of-00002.safetensors")
            .is_symlink()
    );
    assert_eq!(assets::qwen_text(" <asr_text> 안녕하세요"), "안녕하세요");
}

#[test]
fn decode_errors_stop_the_job_without_emitting_fake_empty_rows() {
    let (_dir, data) = fixture(json!([[0, 1], [2, 4]]));
    let mut output = Vec::new();
    let result = transcribe(data.as_bytes(), &mut output, |_| {
        Ok(Box::new(|samples| {
            if samples[0] < 0.0 {
                Ok("첫 문장".into())
            } else {
                Err("decode")
            }
        }))
    });
    assert_eq!(result, Err("decode"));
    assert_eq!(
        serde_json::from_slice::<Value>(&output).unwrap(),
        json!({"index":0,"text":"첫 문장"})
    );
}

#[test]
fn short_tails_are_padded_once_without_changing_language_mode() {
    let (_dir, data) = fixture(json!([[2, 4]]));
    let mut data: Value = serde_json::from_str(&data).unwrap();
    data["language"] = json!("auto");
    data["engine"] = json!("b");
    let mut output = Vec::new();
    transcribe(data.to_string().as_bytes(), &mut output, |job| {
        assert!(matches!(job.language, Language::Auto));
        assert!(matches!(job.engine, Engine::Qwen));
        Ok(Box::new(|samples| {
            assert_eq!(samples.len(), 1600);
            assert_eq!(samples[0], 0.5);
            assert!(samples[2..].iter().all(|v| *v == 0.0));
            Ok(String::new())
        }))
    })
    .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&output).unwrap(),
        json!({"index":0,"text":""})
    );
}
