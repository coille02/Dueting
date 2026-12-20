//! One local process at a time. Only speech inputs cross this pipe.
//! Never forward raw errors, paths or stderr from model runtimes.
use super::check_cancel;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant},
};

const START: &str = "전사 엔진을 실행할 수 없습니다. 앱 설치 상태를 확인하세요.";
const ERROR: &str = "로컬 전사 엔진이 중단되었습니다. 모델 파일과 사용 가능한 메모리를 확인하세요.";
const TIMEOUT: &str = "전사 엔진이 응답하지 않습니다.";
const POLL: Duration = Duration::from_millis(75);
const LIMIT: u64 = 64 * 1024;

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) fn infer(
    executable: &Path,
    message: Value,
    count: usize,
    cancel: &AtomicBool,
    mut segment: impl FnMut(usize, &str),
) -> Result<(), String> {
    check_cancel(cancel)?;
    if !executable.is_absolute() {
        return Err(START.into());
    }
    // The parent reclaims staged model files even if the child is killed
    // mid-load and cannot run its own temporary-directory destructors.
    let staging = tempfile::tempdir().map_err(|_| "전사 임시 폴더를 만들 수 없습니다.")?;
    let mut command = Command::new(executable);
    command
        .env_clear()
        .env("TMPDIR", staging.path())
        .env("HF_HUB_OFFLINE", "1")
        .env("TOKENIZERS_PARALLELISM", "false");
    if let Some(home) = std::env::var_os("HOME") {
        command.env("HOME", home);
    }
    let mut process = Process(
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| START)?,
    );
    let mut input = process.0.stdin.take().ok_or(START)?;
    let output = process.0.stdout.take().ok_or(START)?;
    let (tx, rx) = mpsc::sync_channel(4);
    // Do blocking pipe I/O off the supervisor thread so cancellation
    // also works during model loading and when the child stalls.
    thread::Builder::new()
        .spawn(move || {
            if writeln!(input, "{message}").is_err() {
                return;
            }
            drop(input);
            let mut reader = BufReader::new(output);
            loop {
                let mut line = String::new();
                if reader.by_ref().take(LIMIT).read_line(&mut line).is_err()
                    || !line.ends_with('\n')
                {
                    return;
                }
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    return;
                };
                if tx.send(value).is_err() {
                    return;
                }
            }
        })
        .map_err(|_| START)?;

    let mut next = 0;
    let mut last = Instant::now();
    loop {
        check_cancel(cancel)?;
        let limit = if next == count { 10 } else { 900 };
        if last.elapsed() > Duration::from_secs(limit) {
            return Err(TIMEOUT.into());
        }
        match rx.recv_timeout(POLL) {
            Ok(value) => {
                if value.get("error").is_some()
                    || next == count
                    || value["index"].as_u64() != Some(next as u64)
                {
                    return Err(ERROR.into());
                }
                let text = value["text"].as_str().ok_or(ERROR)?;
                segment(next, text.trim());
                next += 1;
                last = Instant::now();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if next != count {
                    return Err(ERROR.into());
                }
                if let Some(status) = process.0.try_wait().map_err(|_| ERROR)? {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(ERROR.into())
                    };
                }
                thread::sleep(POLL);
            }
        }
    }
}

#[cfg(all(test, unix))]
pub(super) fn script(source: &str) -> tempfile::TempPath {
    use std::os::unix::fs::PermissionsExt;
    let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    std::fs::write(&path, format!("#!/bin/sh\nread -r line\n{source}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn rejects_out_of_order_partial_or_private_errors() {
        for payload in [
            r#"{"index":1,"text":"B"}"#,
            r#"{"error":"secret"}"#,
            "not JSON",
            "",
        ] {
            let child = script(&format!("echo '{payload}'"));
            let err = infer(
                &child,
                Value::Null,
                1,
                &AtomicBool::new(false),
                |_, _| panic!(),
            )
            .unwrap_err();
            assert_eq!(err, ERROR);
        }
    }

    #[test]
    fn cancellation_reclaims_the_child_staging_directory() {
        let child = script(
            r#"
echo model > "$TMPDIR/weights" || exit 2
printf '{"index":0,"text":"%s"}\n' "$TMPDIR"
exec /bin/sleep 30"#,
        );
        let cancel = AtomicBool::new(false);
        let mut staged = None;
        let result = infer(&child, Value::Null, 2, &cancel, |_, text| {
            let dir = std::path::PathBuf::from(text);
            assert!(dir.join("weights").is_file());
            staged = Some(dir);
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        assert!(result.is_err());
        assert!(!staged.unwrap().exists());
    }

    #[test]
    fn cancellation_kills_blocked_child() {
        use std::sync::atomic::Ordering;
        let script = script("exec /bin/sleep 30");
        let now = Instant::now();
        let cancel = AtomicBool::new(false);
        thread::scope(|s| {
            s.spawn(|| {
                thread::sleep(Duration::from_millis(150));
                cancel.store(true, Ordering::SeqCst);
            });
            assert!(infer(&script, Value::Null, 1, &cancel, |_, _| panic!()).is_err());
        });
        assert!(now.elapsed() < Duration::from_secs(3));
    }
}
