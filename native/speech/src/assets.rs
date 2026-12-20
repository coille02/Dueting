//! Only prepare() can access the network. Load the official safetensors and
//! support files by immutable commit without repository code or Hub tokens.
use crate::{check_cancel, progress, Asset, Model};
use reqwest::blocking::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    sync::atomic::AtomicBool,
    time::Duration,
};
use tempfile::NamedTempFile;

const CHUNK: usize = 256 * 1024;
const DISK: &str = "모델 폴더의 쓰기 권한과 남은 저장 공간을 확인하세요.";
const NETWORK: &str = "Hugging Face 연결을 확인하거나 오프라인 모델 폴더를 선택하세요.";
const DAMAGED: &str = "모델 파일의 크기 또는 SHA-256 검증에 실패했습니다.";

impl Asset {
    fn present(&self, path: &Path) -> bool {
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.len() == self.bytes)
    }

    fn verified(&self, path: &Path, cancel: &AtomicBool) -> bool {
        if !self.present(path) {
            return false;
        }
        let Ok(mut file) = File::open(path) else {
            return false;
        };
        self.transfer(&mut file, io::sink(), cancel, |_| {}).is_ok()
    }

    fn transfer(
        &self,
        source: &mut impl Read,
        mut out: impl Write,
        cancel: &AtomicBool,
        mut report: impl FnMut(u64),
    ) -> Result<(), String> {
        let mut buffer = vec![0; CHUNK];
        let mut hash = Sha256::new();
        let mut bytes = 0;
        loop {
            check_cancel(cancel)?;
            let n = source.read(&mut buffer).map_err(|_| NETWORK)?;
            if n == 0 {
                break;
            }
            bytes += n as u64;
            if bytes > self.bytes {
                return Err(DAMAGED.into());
            }
            hash.update(&buffer[..n]);
            out.write_all(&buffer[..n]).map_err(|_| DISK)?;
            report(bytes);
        }
        if bytes != self.bytes || format!("{:x}", hash.finalize()) != self.sha256 {
            return Err(DAMAGED.into());
        }
        Ok(())
    }
}

impl Model {
    pub(super) fn weights_verified(&self, root: &Path, cancel: &AtomicBool) -> bool {
        let folder = root.join(self.name);
        self.files
            .iter()
            .filter(|asset| asset.name.ends_with(".safetensors"))
            .all(|asset| asset.verified(&folder.join(asset.name), cancel))
    }

    pub(super) fn ready(&self, root: &Path, cancel: &AtomicBool) -> bool {
        let folder = root.join(self.name);
        // An unexpected shard index could redirect the runtime away from
        // these files. Verify all small files, including any expected index.
        if folder.join("model.safetensors.index.json").exists()
            == folder.join("model.safetensors").exists()
        {
            return false;
        }
        self.files.iter().all(|asset| {
            let path = folder.join(asset.name);
            if asset.name.ends_with(".safetensors") {
                asset.present(&path)
            } else {
                asset.verified(&path, cancel)
            }
        })
    }

    fn prepare(
        &self,
        root: &Path,
        slot: usize,
        count: usize,
        cancel: &AtomicBool,
        emit: &dyn Fn(Value),
    ) -> Result<(), String> {
        let folder = root.join(self.name);
        let total: u64 = self.files.iter().map(|f| f.bytes).sum();
        let mut done = 0;
        let mut client = None;
        let mut last = None;
        progress(
            emit,
            &format!("{} 파일 확인 중", self.label),
            slot as f64 / count as f64,
        );
        for asset in self.files {
            check_cancel(cancel)?;
            let path = folder.join(asset.name);
            if !asset.verified(&path, cancel) {
                check_cancel(cancel)?;
                let parent = path.parent().ok_or(DISK)?;
                if folder.is_symlink() || parent.is_symlink() {
                    return Err(DISK.into());
                }
                fs::create_dir_all(parent).map_err(|_| DISK)?;
                let mut tmp = NamedTempFile::new_in(parent).map_err(|_| DISK)?;
                let client = match client.as_ref() {
                    Some(c) => c,
                    None => client.insert(
                        Client::builder()
                            .https_only(true)
                            .connect_timeout(Duration::from_secs(15))
                            .timeout(Duration::from_secs(45))
                            .build()
                            .map_err(|_| NETWORK)?,
                    ),
                };
                let url = format!(
                    "https://huggingface.co/{}/{}/resolve/{}/{}",
                    self.owner, self.name, self.revision, asset.name
                );
                let mut response = client
                    .get(url)
                    .send()
                    .and_then(|r| r.error_for_status())
                    .map_err(|_| NETWORK)?;
                asset.transfer(&mut response, &mut tmp, cancel, |bytes| {
                    let pct = (done + bytes) * 100 / total;
                    if last != Some(pct) {
                        last = Some(pct);
                        progress(
                            emit,
                            &format!("{} 다운로드 중 · {pct}%", self.label),
                            (slot as f64 + pct as f64 / 100.0) / count as f64,
                        );
                    }
                })?;
                check_cancel(cancel)?;
                tmp.as_file().sync_all().map_err(|_| DISK)?;
                tmp.persist(path).map_err(|_| DISK)?;
            }
            done += asset.bytes;
        }
        if !self.ready(root, cancel) {
            return Err("모델 폴더에 원본 파일과 다른 가중치가 섞여 있습니다.".into());
        }
        Ok(())
    }
}

pub(super) fn prepare(
    root: &Path,
    models: &[Model],
    cancel: &AtomicBool,
    emit: &dyn Fn(Value),
) -> Result<(), String> {
    let mut failures = vec![];
    for (i, model) in models.iter().enumerate() {
        if let Err(message) = model.prepare(root, i, models.len(), cancel, emit) {
            check_cancel(cancel)?;
            failures.push(format!("{} 준비 실패. {message}", model.label));
        }
    }
    if !failures.is_empty() {
        return Err(failures.join(" "));
    }
    progress(emit, "전사 모델 준비 완료", 1.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_checks_truncation_overrun_hash_and_cancel() {
        let file = Asset {
            name: "example",
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let mut output = Vec::new();
        let flag = AtomicBool::new(false);
        file.transfer(&mut &b"abc"[..], &mut output, &flag, |_| {})
            .unwrap();
        assert_eq!(&output, b"abc");
        for s in ["", "ab", "abcd", "def"] {
            assert_eq!(
                file.transfer(&mut s.as_bytes(), io::sink(), &flag, |_| {})
                    .unwrap_err(),
                DAMAGED
            );
        }
        assert!(file
            .transfer(&mut &b"abc"[..], io::sink(), &AtomicBool::new(true), |_| {})
            .is_err());
    }
}
