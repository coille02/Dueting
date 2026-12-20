//! The pinned KoASR Nano checkpoint uses Hugging Face tensor names. The
//! Metal reader expects the original Cohere names and reads by byte offset.
use super::Result;
use serde_json::{Map, Value};
use std::{
    fs::{self, File, Permissions},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
};
use tempfile::TempDir;

const WEIGHTS: &str = "model.safetensors";
const MODEL_BYTES: u64 = 938_983_204;
const HEADER_BYTES: usize = 114_816;
const INVALID: &str = "KoASR Nano 모델 파일을 확인하거나 다시 설치하세요.";
const STAGING: &str = "KoASR Nano 임시 파일을 준비할 수 없습니다. 디스크 공간을 확인하세요.";

// dueting-speech verifies the original snapshot hashes before starting this process.
// Only transform its single-file layout. Ordinary Cohere models load directly.
pub(super) fn stage(root: &Path, config: &Value) -> Result<Option<TempDir>> {
    let src = root.join(WEIGHTS);
    if !src
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() == MODEL_BYTES)
    {
        return Ok(None);
    }
    if config["model_type"] != "cohere_asr_v2" || config["encoder_config"]["hidden_size"] != 768 {
        return Err(INVALID);
    }

    let dir = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|_| STAGING)?;
    fs::create_dir(dir.path().join("alignment_tokenizer")).map_err(|_| STAGING)?;
    for name in [
        "config.json",
        "processor_config.json",
        "tokenizer.json",
        "alignment_tokenizer/tokenizer.json",
    ] {
        fs::copy(root.join(name), dir.path().join(name)).map_err(|_| STAGING)?;
    }

    // A private copy can use APFS clone-on-write. Never patch the installed
    // checkpoint or a hard link, even for read-only offline model folders.
    let dst = dir.path().join(WEIGHTS);
    if fs::copy(src.canonicalize().map_err(|_| INVALID)?, &dst).map_err(|_| STAGING)? != MODEL_BYTES
    {
        return Err(INVALID);
    }
    fs::set_permissions(&dst, Permissions::from_mode(0o600)).map_err(|_| STAGING)?;
    let mut file = File::options()
        .read(true)
        .write(true)
        .open(dst)
        .map_err(|_| STAGING)?;
    adapt_header(&mut file)?;
    Ok(Some(dir))
}

fn adapt_header(file: &mut File) -> Result<()> {
    let mut size = [0; 8];
    file.read_exact(&mut size).map_err(|_| INVALID)?;
    if u64::from_le_bytes(size) != HEADER_BYTES as u64 {
        return Err(INVALID);
    }
    let mut bytes = vec![0; HEADER_BYTES];
    file.read_exact(&mut bytes).map_err(|_| INVALID)?;
    let original: Map<String, Value> = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let mut mapped = Map::new();
    let mut renamed = 0;
    for (mut name, tensor) in original {
        if name.starts_with("model.encoder.") || name.starts_with("model.transf_decoder.") {
            name.drain(.."model.".len());
            renamed += 1;
        }
        if mapped.insert(name, tensor).is_some() {
            return Err(INVALID);
        }
    }
    // 904 decoder/encoder keys, 33 aux_ctc keys and one metadata entry.
    if renamed != 904 || mapped.len() != 938 {
        return Err(INVALID);
    }
    let mut updated = serde_json::to_vec(&mapped).map_err(|_| INVALID)?;
    if updated.len() > HEADER_BYTES {
        return Err(INVALID);
    }
    // Keep the original header length and the exact offset of every tensor.
    updated.resize(HEADER_BYTES, b' ');
    file.seek(SeekFrom::Start(8))
        .and_then(|_| file.write_all(&updated))
        .map_err(|_| STAGING)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn checkpoint(collision: bool) -> File {
        let mut header = json!({"__metadata__":{"format":"pt"}});
        for (prefix, count) in [
            ("model.encoder", 829),
            ("model.transf_decoder", 75),
            ("aux_ctc", 33),
        ] {
            for index in 0..count {
                header[format!("{prefix}.{index}")] = json!({"data_offsets":[index,index+1]});
            }
        }
        if collision {
            header["encoder.0"] = json!({});
            header.as_object_mut().unwrap().remove("aux_ctc.0");
        }
        let mut bytes = serde_json::to_vec(&header).unwrap();
        assert!(bytes.len() < HEADER_BYTES);
        bytes.resize(HEADER_BYTES, b' ');
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(&(HEADER_BYTES as u64).to_le_bytes()).unwrap();
        f.write_all(&bytes).unwrap();
        f.write_all(b"unchanged payload").unwrap();
        f.rewind().unwrap();
        f
    }

    #[test]
    fn remaps_only_model_keys_and_preserves_offsets() {
        let mut f = checkpoint(false);
        adapt_header(&mut f).unwrap();
        f.rewind().unwrap();
        let mut bytes = vec![];
        f.read_to_end(&mut bytes).unwrap();
        assert_eq!(&bytes[..8], &(HEADER_BYTES as u64).to_le_bytes());
        assert_eq!(&bytes[8 + HEADER_BYTES..], b"unchanged payload");
        let h: Value = serde_json::from_slice(&bytes[8..8 + HEADER_BYTES]).unwrap();
        assert_eq!(h["__metadata__"]["format"], "pt");
        assert_eq!(h["encoder.828"]["data_offsets"], json!([828, 829]));
        assert_eq!(h["transf_decoder.74"]["data_offsets"], json!([74, 75]));
        assert_eq!(h["aux_ctc.0"]["data_offsets"], json!([0, 1]));
        assert!(h.get("model.encoder.828").is_none());
    }

    #[test]
    fn rejects_collisions_and_unbounded_lengths_and_skips_other_models() {
        assert!(adapt_header(&mut checkpoint(true)).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(WEIGHTS);
        fs::write(&path, u64::MAX.to_le_bytes()).unwrap();
        assert!(adapt_header(&mut File::open(path).unwrap()).is_err());
        assert!(
            stage(dir.path(), &json!({"encoder_config":{"hidden_size":768}}))
                .unwrap()
                .is_none()
        );
    }
}
