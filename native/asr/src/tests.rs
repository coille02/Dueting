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
    let stage = assets::stage_qwen(root).unwrap();
    let tokenizer: Value =
        serde_json::from_slice(&fs::read(stage.path().join("tokenizer.json")).unwrap()).unwrap();
    assert_eq!(tokenizer["added_tokens"][0]["id"], 2);
    assert_eq!(tokenizer["model"]["merges"], json!(["a b"]));
    assert_eq!(
        fs::read_to_string(root.join("tokenizer.json")).unwrap(),
        "stale"
    );
    assert!(stage.path().join("model.safetensors").is_symlink());
    assert_eq!(assets::qwen_text(" <asr_text> 안녕하세요"), "안녕하세요");
}

#[test]
fn retries_only_the_first_empty_after_speech_and_reuses_the_new_engine() {
    let owner = Rc::new(());
    let q8_handle = owner.clone();
    let q8 = Box::new(move |samples: &[f32]| {
        let _alive = &q8_handle;
        Ok(if samples[0] == 1.0 { "승인" } else { " " }.into())
    });
    let mut decode = retry_empty_q8(q8, move || {
        assert_eq!(Rc::strong_count(&owner), 1);
        Ok(Box::new(move |samples| {
            Ok(if samples[0] == 3.0 {
                String::new()
            } else {
                format!("복구 {}", samples[0])
            })
        }))
    });
    assert_eq!(decode(&[0.0]).unwrap(), " ");
    assert_eq!(decode(&[1.0]).unwrap(), "승인");
    assert_eq!(decode(&[2.0]).unwrap(), "복구 2");
    assert_eq!(decode(&[3.0]).unwrap(), "");
    assert_eq!(decode(&[4.0]).unwrap(), "복구 4");
}

#[test]
fn reports_reload_failures_and_does_not_mask_engine_errors() {
    let mut fails = retry_empty_q8(Box::new(|_| Err("decode")), || panic!("unexpected retry"));
    assert_eq!(fails(&[1.0]), Err("decode"));
    let mut reload = retry_empty_q8(
        Box::new(|samples| Ok(if samples[0] == 1.0 { "승인" } else { "" }.into())),
        || Err("out of memory"),
    );
    assert_eq!(reload(&[1.0]).unwrap(), "승인");
    assert_eq!(reload(&[0.5]), Err("out of memory"));
}
