use super::Result;
use serde_json::{Value, json};
use std::{fs, path::Path};

const INVALID: &str = "원본 모델 구성과 가중치 파일을 확인해 주세요.";
const TOKENIZER: &str = "Qwen 토크나이저 파일을 읽을 수 없습니다. 모델을 다시 설치해 주세요.";
const STAGING: &str = "Qwen 임시 폴더를 만들 수 없습니다. 디스크 공간을 확인해 주세요.";

fn read_json(path: &Path) -> Result<Value> {
    let file = fs::File::open(path).map_err(|_| INVALID)?;
    serde_json::from_reader(std::io::BufReader::new(file)).map_err(|_| INVALID)
}

pub(super) fn validate(root: &Path) -> Result<Value> {
    let config = read_json(&root.join("config.json"))?;
    if !config["quantization"].is_null() || !config["quantization_config"].is_null() {
        return Err("MLX 등으로 변환한 모델 대신 원본 safetensors 모델을 지정하세요.");
    }
    let index = root.join("model.safetensors.index.json");
    if index.is_file() {
        if root.join("model.safetensors").exists() {
            return Err(INVALID);
        }
        let data = read_json(&index)?;
        let weights = data["weight_map"].as_object().ok_or(INVALID)?;
        if weights.is_empty() {
            return Err(INVALID);
        }
        // Both runtimes resolve index entries as filesystem paths.
        let mut shards = std::collections::BTreeSet::new();
        for value in weights.values() {
            let file = value.as_str().ok_or(INVALID)?;
            if !file.ends_with(".safetensors") || file.contains(['/', '\\']) {
                return Err(INVALID);
            }
            if shards.insert(file) && !root.join(file).is_file() {
                return Err(INVALID);
            }
        }
    } else if !root.join("model.safetensors").is_file() {
        return Err(INVALID);
    }
    Ok(config)
}

// Qwen's official snapshots can ship BPE components instead of tokenizer.json.
// The runtime only encodes the fixed language prefix and decodes ByteLevel tokens.
fn build_tokenizer(root: &Path, target: &Path) -> Result<()> {
    let config = read_json(&root.join("tokenizer_config.json")).map_err(|_| TOKENIZER)?;
    let mut tokens = Vec::new();
    for (id, token) in config["added_tokens_decoder"]
        .as_object()
        .ok_or(TOKENIZER)?
    {
        let mut token = token.clone();
        if !token.is_object() {
            return Err(TOKENIZER);
        }
        token["id"] = id.parse::<u32>().map_err(|_| TOKENIZER)?.into();
        tokens.push(token);
    }
    tokens.sort_by_key(|token| token["id"].as_u64());
    let lines = fs::read_to_string(root.join("merges.txt")).map_err(|_| TOKENIZER)?;
    let merges: Vec<_> = lines
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("#version:"))
        .collect();
    let vocab = read_json(&root.join("vocab.json")).map_err(|_| TOKENIZER)?;
    let byte =
        json!({"type":"ByteLevel","add_prefix_space":false,"trim_offsets":false,"use_regex":true});
    let tokenizer = json!({
        "version":"1.0", "added_tokens":tokens, "pre_tokenizer":byte, "decoder":byte,
        "model":{"type":"BPE","vocab":vocab,"merges":merges}
    });
    let mut output = std::io::BufWriter::new(fs::File::create_new(target).map_err(|_| STAGING)?);
    serde_json::to_writer(&mut output, &tokenizer).map_err(|_| STAGING)?;
    std::io::Write::flush(&mut output).map_err(|_| STAGING)
}

#[cfg(unix)]
pub(super) fn stage_qwen(root: &Path) -> Result<tempfile::TempDir> {
    let stage = tempfile::tempdir().map_err(|_| STAGING)?;
    for entry in fs::read_dir(root).map_err(|_| INVALID)? {
        let file = entry.map_err(|_| INVALID)?.path();
        let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if file.is_file()
            && (matches!(name, "config.json" | "model.safetensors.index.json")
                || name.ends_with(".safetensors"))
        {
            std::os::unix::fs::symlink(&file, stage.path().join(name)).map_err(|_| STAGING)?;
        }
    }
    let tokenizer = stage.path().join("tokenizer.json");
    build_tokenizer(root, &tokenizer)?;
    Ok(stage)
}

// In forced language mode the official tokenizer marks this separator as ordinary text.
pub(super) fn qwen_text(text: &str) -> String {
    text.trim()
        .trim_start_matches("<asr_text>")
        .trim()
        .to_owned()
}
