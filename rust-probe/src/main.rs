//! Standalone macOS probe. One model per process, local assets only.
#![forbid(unsafe_code)]
use cohere_transcribe::{EngineConfig, Language, Precision, TranscribeEngine, TranscriptMode};
use serde_json::{Value, json};
use std::{env, error::Error, fs, os::unix::fs::symlink, path::Path, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn wav(path: &Path) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    if (spec.channels, spec.sample_rate, spec.bits_per_sample) != (1, 16000, 16)
        || spec.sample_format != hound::SampleFormat::Int
        || !(1..=480_000).contains(&reader.duration())
    {
        return Err("30초 이하의 16 kHz 모노 16비트 PCM WAV가 필요합니다.".into());
    }
    let samples = reader
        .samples::<i16>()
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(samples
        .into_iter()
        .map(|s| f32::from(s) / 32768.0)
        .collect())
}

// Official Qwen shards ship vocab + merges, while AsrInference::load wants tokenizer.json.
// Stage local symlinks and the tokenizer in a private temporary folder. Only the fixed
// "language Korean" prefix is encoded by this probe. ByteLevel decodes the transcript.
fn stage_qwen(root: &Path) -> Result<tempfile::TempDir> {
    let stage = tempfile::tempdir()?;
    for entry in fs::read_dir(root)? {
        let file = entry?.path();
        if file.is_file()
            && matches!(
                file.extension().and_then(|s| s.to_str()),
                Some("safetensors" | "json")
            )
        {
            symlink(
                &file,
                stage.path().join(file.file_name().ok_or("모델 경로 오류")?),
            )?;
        }
    }
    if !root.join("tokenizer.json").is_file() {
        let read = |name: &str| -> Result<Value> {
            Ok(serde_json::from_slice(&fs::read(root.join(name))?)?)
        };
        let config = read("tokenizer_config.json")?;
        let mut tokens = Vec::new();
        for (id, tok) in config["added_tokens_decoder"]
            .as_object()
            .ok_or("추가 토큰 누락")?
        {
            let mut t = tok.clone();
            t["id"] = id.parse::<u32>()?.into();
            tokens.push(t);
        }
        tokens.sort_by_key(|t| t["id"].as_u64());
        let lines = fs::read_to_string(root.join("merges.txt"))?;
        let merges: Vec<_> = lines
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with("#version:"))
            .collect();
        let byte = json!({"type":"ByteLevel","add_prefix_space":false,"trim_offsets":false,"use_regex":true});
        let tokenizer = json!({
            "version":"1.0", "added_tokens":tokens, "pre_tokenizer":byte, "decoder":byte,
            "model":{"type":"BPE","vocab":read("vocab.json")?,"merges":merges}
        });
        let mut output = fs::File::create_new(stage.path().join("tokenizer.json"))?;
        serde_json::to_writer(&mut output, &tokenizer)?;
    }
    Ok(stage)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 4 {
        return Err("dueting-probe <cohere|qwen> <MODEL_DIR> <INPUT.wav>".into());
    }
    let root = fs::canonicalize(&args[2])?;
    let samples = wav(Path::new(&args[3]))?;
    let config: Value = serde_json::from_slice(&fs::read(root.join("config.json"))?)?;
    if config.get("quantization").is_some() || config.get("quantization_config").is_some() {
        return Err("원본 모델 폴더를 지정하세요. MLX 양자화 파일은 지원하지 않습니다.".into());
    }
    let start = Instant::now();
    let (loaded, text) = match args[1].to_str() {
        Some("cohere") => {
            let cfg = EngineConfig::default()
                .with_model("full")
                .with_precision(Precision::Q8);
            let mut model = TranscribeEngine::from_local(&root, cfg)?;
            let mut opts = cohere_transcribe::TranscribeOptions::default();
            opts.language = Language::Ko;
            opts.mode = TranscriptMode::Clean;
            opts.timestamps = false;
            let loaded = Instant::now();
            (loaded, model.transcribe_samples_16k(&samples, &opts)?.text)
        }
        Some("qwen") => {
            let stage = stage_qwen(&root)?;
            let device = qwen3_asr::best_device();
            if !device.is_metal() {
                return Err("Qwen Metal 장치를 열 수 없습니다.".into());
            }
            let model = qwen3_asr::AsrInference::load(stage.path(), device)?;
            let opts = qwen3_asr::TranscribeOptions::default().with_language("Korean");
            let loaded = Instant::now();
            (loaded, model.transcribe_samples(&samples, opts)?.text)
        }
        _ => return Err("cohere 또는 qwen을 선택하세요.".into()),
    };
    eprintln!(
        "audio_s={:.3} load_s={:.3} decode_and_cleanup_s={:.3}",
        samples.len() as f64 / 16000.,
        (loaded - start).as_secs_f64(),
        loaded.elapsed().as_secs_f64()
    );
    println!("{}", text.trim());
    Ok(())
}
