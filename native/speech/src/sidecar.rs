//! One local process at a time. Only speech inputs cross this pipe.
//! Never forward raw errors, paths or stderr from model runtimes.
use super::check_cancel;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{atomic::AtomicBool, mpsc},
    task::Poll,
    thread,
    time::{Duration, Instant},
};

const START: &str = "전사 엔진을 실행할 수 없습니다. 앱 설치 상태를 확인하세요.";
const ERROR: &str = "로컬 전사 엔진이 중단되었습니다. 모델 파일과 사용 가능한 메모리를 확인하세요.";
const TIMEOUT: &str = "전사 엔진이 응답하지 않습니다.";
const POLL: Duration = Duration::from_millis(75);
const LIMIT: u64 = 64 * 1024;

struct Process {
    child: Child,
    reaped: bool,
}

impl Process {
    // wait4 records this PID's high-water mark, including model load. Sampling
    // after a response can miss spikes or the entire short-lived process.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn try_finish(&mut self) -> Result<Poll<Option<u64>>, String> {
        use std::{io, mem::MaybeUninit, os::unix::process::ExitStatusExt, process::ExitStatus};
        let mut usage = MaybeUninit::<libc::rusage>::uninit();
        let mut status = 0;
        let pid = self.child.id() as libc::pid_t;
        // SAFETY: We own the child, and both output pointers are valid
        // until wait4 returns. Only a positive return writes the usage.
        let done = unsafe { libc::wait4(pid, &mut status, libc::WNOHANG, usage.as_mut_ptr()) };
        if done < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                return Ok(Poll::Pending);
            }
            self.reaped = error.raw_os_error() == Some(libc::ECHILD);
            return Err(ERROR.into());
        }
        if done == 0 {
            return Ok(Poll::Pending);
        }
        self.reaped = true;
        if !ExitStatus::from_raw(status).success() {
            return Err(ERROR.into());
        }
        // SAFETY: wait4 returned our PID and filled the resource usage.
        let peak = unsafe { (*usage.as_ptr()).ru_maxrss };
        let unit = if cfg!(target_os = "linux") { 1024 } else { 1 };
        let bytes = u64::try_from(peak)
            .ok()
            .filter(|v| *v > 0)
            .and_then(|v| v.checked_mul(unit));
        Ok(Poll::Ready(bytes))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn try_finish(&mut self) -> Result<Poll<Option<u64>>, String> {
        match self.child.try_wait().map_err(|_| ERROR)? {
            None => Ok(Poll::Pending),
            Some(status) if status.success() => Ok(Poll::Ready(None)),
            Some(_) => Err(ERROR.into()),
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

pub(super) fn infer(
    executable: &Path,
    message: Value,
    count: usize,
    cancel: &AtomicBool,
    mut segment: impl FnMut(usize, &str),
) -> Result<Option<u64>, String> {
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
    let mut process = Process {
        child: command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| START)?,
        reaped: false,
    };
    let mut input = process.child.stdin.take().ok_or(START)?;
    let output = process.child.stdout.take().ok_or(START)?;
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
            for _ in 0..count {
                let mut line = String::new();
                if reader.by_ref().take(LIMIT).read_line(&mut line).is_err()
                    || !line.ends_with('\n')
                {
                    return;
                }
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    return;
                };
                if tx.send(Some(value)).is_err() {
                    return;
                }
            }
            // Only an explicit EOF after the last row is success. A read
            // error or even one trailing byte must fail the protocol.
            if matches!(reader.fill_buf(), Ok([])) {
                let _ = tx.send(None);
            }
        })
        .map_err(|_| START)?;

    let mut next = 0;
    let mut eof = false;
    let mut last = Instant::now();
    loop {
        check_cancel(cancel)?;
        let limit = if next == count { 10 } else { 900 };
        if last.elapsed() > Duration::from_secs(limit) {
            return Err(TIMEOUT.into());
        }
        match rx.recv_timeout(POLL) {
            Ok(Some(value)) => {
                if value.as_object().map(|fields| fields.len()) != Some(2)
                    || value.get("error").is_some()
                    || next == count
                    || value["index"].as_u64() != Some(next as u64)
                {
                    return Err(ERROR.into());
                }
                let text = value["text"].as_str().ok_or(ERROR)?.trim();
                segment(next, text);
                next += 1;
                last = Instant::now();
            }
            Ok(None) => eof = true,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if !eof || next != count {
                    return Err(ERROR.into());
                }
                if let Poll::Ready(peak_bytes) = process.try_finish()? {
                    return Ok(peak_bytes);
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
            r#"{"index":0,"text":"private","path":"secret"}"#,
            r#"{"index":0,"status":"unsupported"}"#,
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
    fn rejects_trailing_output_after_all_expected_rows() {
        for tail in [
            r#"echo 'not JSON'"#,
            r#"printf '{"index":2'"#,
            r#"printf '\377\n'"#,
            r#"echo '{"index":2,"text":"extra"}'"#,
        ] {
            let child = script(&format!(
                r#"echo '{{"index":0,"text":"first"}}'
echo '{{"index":1,"text":"second"}}'
{tail}"#
            ));
            let mut seen = Vec::new();
            let result = infer(&child, Value::Null, 2, &AtomicBool::new(false), |_, text| {
                seen.push(text.to_owned())
            });
            assert_eq!(seen, ["first", "second"]);
            assert_eq!(result.unwrap_err(), ERROR);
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
        let result = infer(
            &child,
            Value::Null,
            2,
            &cancel,
            |_, text| {
                let dir = std::path::PathBuf::from(text);
                assert!(dir.join("weights").is_file());
                staged = Some(dir);
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            },
        );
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
            assert!(infer(
                &script,
                Value::Null,
                1,
                &cancel,
                |_, _| panic!()
            )
            .is_err());
        });
        assert!(now.elapsed() < Duration::from_secs(3));
    }
}
