//! Only prepare() can access the network. Load the official safetensors and
//! support files by immutable commit without repository code or Hub tokens.
use crate::{check_cancel, progress, Asset, Model};
use reqwest::{blocking::Client, redirect::Policy, Url};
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
const NETWORK: &str =
    "모델 저장소 연결을 확인하고 잠시 후 다시 시도하거나 오프라인 모델 폴더를 선택하세요.";
const MIRROR_ERROR: &str = "모델 저장소 설정을 확인하세요. 인증 정보가 없는 HTTPS 주소가 필요합니다.";
const OFFLINE: &str = "오프라인 전용 설정입니다. 검증된 모델 파일을 복사한 뒤 다시 확인하세요.";
const DAMAGED: &str = "모델 파일의 크기 또는 SHA-256 검증에 실패했습니다.";
const RETRIES: usize = 2;

#[derive(Debug, PartialEq)]
enum DownloadError {
    Transient,
    Fatal(String),
}

fn response<R>(status: u16, body: R) -> Result<R, DownloadError> {
    match status {
        200 => Ok(body),
        408 | 429 | 500 | 502 | 503 | 504 => Err(DownloadError::Transient),
        _ => Err(DownloadError::Fatal(NETWORK.into())),
    }
}

fn model_source(setting: Option<&str>) -> Result<Url, &'static str> {
    let raw = setting.unwrap_or("https://huggingface.co").trim_end_matches('/');
    if raw == "offline" {
        return Err(OFFLINE);
    }
    let base = Url::parse(&format!("{raw}/")).map_err(|_| MIRROR_ERROR)?;
    if base.scheme() != "https" || !base.username().is_empty() || base.password().is_some()
        || base.query().is_some() || base.fragment().is_some() || !raw.starts_with("https://")
        || raw.contains(['\\', '\r', '\n', '\t'])
    {
        return Err(MIRROR_ERROR);
    }
    Ok(base)
}

fn internal_redirect(source: &Url, target: &Url) -> bool {
    source.origin() == target.origin() && target.username().is_empty() && target.password().is_none()
}

fn download_client() -> Result<(Client, Url), String> {
    // An internal build must not fall back to public downloads after a configuration error.
    let setting = match option_env!("DUETING_MODEL_MIRROR") {
        Some(value) => Some(value.to_owned()),
        None => std::env::var_os("DUETING_MODEL_MIRROR")
            .map(|v| v.into_string().map_err(|_| MIRROR_ERROR)).transpose()?,
    };
    let base = model_source(setting.as_deref())?;
    let mut client = Client::builder().https_only(true).connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(45));
    if setting.is_some() {
        client = client.redirect(Policy::custom(|attempt| {
            if attempt.previous().len() <= 3 && attempt.previous().first()
                .is_some_and(|from| internal_redirect(from, attempt.url()))
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }));
    }
    Ok((client.build().map_err(|_| NETWORK)?, base))
}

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

    // Every attempt starts with a new file and digest. Keep previously verified
    // files, and never retry validation, cancellation or local disk errors.
    fn download<R: Read>(
        &self,
        path: &Path,
        cancel: &AtomicBool,
        mut open: impl FnMut() -> Result<R, DownloadError>,
        mut report: impl FnMut(u64),
        retry: impl Fn(usize),
    ) -> Result<(), String> {
        let parent = path.parent().ok_or(DISK)?;
        for attempt in 0..=RETRIES {
            check_cancel(cancel)?;
            if attempt > 0 {
                retry(attempt);
                // Interruptible 1 s, 2 s backoff.
                for _ in 0..(20 * attempt) {
                    check_cancel(cancel)?;
                    std::thread::sleep(Duration::from_millis(50));
                }
                check_cancel(cancel)?;
            }
            if parent.is_symlink() {
                return Err(DISK.into());
            }
            let mut tmp = NamedTempFile::new_in(parent).map_err(|_| DISK)?;
            let mut body = match open() {
                Ok(body) => body,
                Err(DownloadError::Transient) => continue,
                Err(DownloadError::Fatal(reason)) => return Err(reason),
            };
            check_cancel(cancel)?;
            match self.transfer(&mut body, &mut tmp, cancel, &mut report) {
                Ok(()) => (),
                Err(DownloadError::Transient) => continue,
                Err(DownloadError::Fatal(reason)) => return Err(reason),
            }
            check_cancel(cancel)?;
            tmp.as_file().sync_all().map_err(|_| DISK)?;
            check_cancel(cancel)?;
            tmp.persist(path).map_err(|_| DISK)?;
            return Ok(());
        }
        check_cancel(cancel)?;
        Err(NETWORK.into())
    }

    fn transfer(
        &self,
        source: &mut impl Read,
        mut out: impl Write,
        cancel: &AtomicBool,
        mut report: impl FnMut(u64),
    ) -> Result<(), DownloadError> {
        let mut buffer = vec![0; CHUNK];
        let mut hash = Sha256::new();
        let mut bytes = 0;
        loop {
            check_cancel(cancel).map_err(DownloadError::Fatal)?;
            let n = source
                .read(&mut buffer)
                .map_err(|_| DownloadError::Transient)?;
            if n == 0 {
                break;
            }
            bytes += n as u64;
            if bytes > self.bytes {
                return Err(DownloadError::Fatal(DAMAGED.into()));
            }
            hash.update(&buffer[..n]);
            out.write_all(&buffer[..n])
                .map_err(|_| DownloadError::Fatal(DISK.into()))?;
            report(bytes);
        }
        if bytes != self.bytes || format!("{:x}", hash.finalize()) != self.sha256 {
            return Err(DownloadError::Fatal(DAMAGED.into()));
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
        let mut source = None;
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
                let (client, base) = match source.as_ref() {
                    Some(pair) => pair,
                    None => source.insert(download_client()?),
                };
                let parent = path.parent().ok_or(DISK)?;
                if folder.is_symlink() || parent.is_symlink() {
                    return Err(DISK.into());
                }
                fs::create_dir_all(parent).map_err(|_| DISK)?;
                let url = format!(
                    "{base}{}/{}/resolve/{}/{}",
                    self.owner, self.name, self.revision, asset.name
                );
                asset.download(
                    &path,
                    cancel,
                    || {
                        let body = client.get(&url).send().map_err(|e| {
                            if e.is_timeout() || e.is_connect() {
                                DownloadError::Transient
                            } else {
                                DownloadError::Fatal(NETWORK.into())
                            }
                        })?;
                        response(body.status().as_u16(), body)
                    },
                    |bytes| {
                        let pct = (done + bytes) * 100 / total;
                        if last != Some(pct) {
                            last = Some(pct);
                            progress(
                                emit,
                                &format!("{} 다운로드 중 · {pct}%", self.label),
                                (slot as f64 + pct as f64 / 100.0) / count as f64,
                            );
                        }
                    },
                    |attempt| {
                        progress(
                            emit,
                            &format!("{} 연결 재시도 중 · {attempt}/{RETRIES}", self.label),
                            (slot as f64 + done as f64 / total as f64) / count as f64,
                        );
                    },
                )?;
            }
            done += asset.bytes;
        }
        check_cancel(cancel)?;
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
    const FILE: Asset = Asset {
        name: "example",
        bytes: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };

    #[test]
    fn mirrors_have_an_explicit_origin_and_no_public_fallback() {
        assert_eq!(model_source(None).unwrap().as_str(), "https://huggingface.co/");
        assert_eq!(model_source(Some("offline")), Err(OFFLINE));
        for invalid in ["", "https://", "http://model.test", "https://u:p@model.test",
            "https://model.test/foo?api_key=private", "https://model.test/#anchor"] {
            assert_eq!(model_source(Some(invalid)), Err(MIRROR_ERROR));
        }
        let base = model_source(Some("https://models.test:8443/weights/")).unwrap();
        assert_eq!(base.as_str(), "https://models.test:8443/weights/");
        assert!(internal_redirect(&base, &base.join("files/part").unwrap()));
        for url in ["https://models.test", "https://public.test", "http://models.test:8443",
            "https://u:p@models.test:8443"] {
            assert!(!internal_redirect(&base, &Url::parse(url).unwrap()));
        }
    }

    #[test]
    fn download_retries_503_then_persists_only_verified_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE.name);
        let mut codes = [503, 200].into_iter();
        FILE.download(
            &path,
            &AtomicBool::new(false),
            || response(codes.next().unwrap(), &b"abc"[..]),
            |_| {},
            |attempt| assert_eq!(attempt, 1),
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"abc");
        for (status, msg) in [(404, NETWORK), (200, DAMAGED)] {
            assert_eq!(
                FILE.download(
                    &path,
                    &AtomicBool::new(false),
                    || response(status, &b"bad"[..]),
                    |_| {},
                    |_| panic!("unexpected retry")
                )
                .unwrap_err(),
                msg
            );
            assert_eq!(fs::read(&path).unwrap(), b"abc");
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn cancellation_during_backoff_stops_the_next_request() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE.name);
        let flag = AtomicBool::new(false);
        let mut attempts = 0;
        let result = FILE.download(
            &path,
            &flag,
            || {
                attempts += 1;
                response(503, io::empty())
            },
            |_| {},
            |_| flag.store(true, std::sync::atomic::Ordering::Relaxed),
        );
        assert_eq!(result, check_cancel(&flag));
        assert_eq!(attempts, 1);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn retries_bounded_and_partial_files_removed() {
        struct Broken(bool);
        impl Read for Broken {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.0 {
                    Err(io::ErrorKind::TimedOut.into())
                } else {
                    self.0 = true;
                    out[0] = b'a';
                    Ok(1)
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE.name);
        let mut attempts = 0;
        let result = FILE.download(
            &path,
            &AtomicBool::new(false),
            || {
                attempts += 1;
                response(200, Broken(false))
            },
            |_| {},
            |_| assert!(!path.exists()),
        );
        assert_eq!(result.unwrap_err(), NETWORK);
        assert_eq!(attempts, RETRIES + 1);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn transfer_checks_truncation_overrun_hash_and_cancel() {
        let file = FILE;
        let mut output = Vec::new();
        let flag = AtomicBool::new(false);
        file.transfer(&mut &b"abc"[..], &mut output, &flag, |_| {})
            .unwrap();
        assert_eq!(&output, b"abc");
        for s in ["", "ab", "abcd", "def"] {
            assert_eq!(
                file.transfer(&mut s.as_bytes(), io::sink(), &flag, |_| {})
                    .unwrap_err(),
                DownloadError::Fatal(DAMAGED.into())
            );
        }
        assert!(file
            .transfer(&mut &b"abc"[..], io::sink(), &AtomicBool::new(true), |_| {})
            .is_err());
    }
}
