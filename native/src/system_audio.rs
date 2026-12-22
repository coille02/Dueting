// The helper owns a new mixed WAV and, only when requested, both aligned source tracks.
use super::{transcription::track_size, *};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const STOPPED: &str = "Mac 소리 녹음이 중단됐습니다. 마이크와 화면 및 시스템 오디오 녹음 권한, 입력 장치를 확인하세요.";
const INCOMPLETE: &str =
    "분리 녹음 파일을 모두 확인할 수 없거나 길이가 다릅니다. 녹음 폴더를 확인하세요.";

fn remaining(seconds: Option<u64>, separate: bool) -> Option<u64> {
    seconds.map(|n| if separate { n / 3 } else { n })
}

fn sources(path: &Path) -> [PathBuf; 2] {
    [
        path.with_file_name("system.wav"),
        path.with_file_name("microphone.wav"),
    ]
}

fn validate_tracks(wav: &Path, recover: bool) -> Res<()> {
    // Process every track even when one is missing. Never truncate a longer tail.
    let mixed = track_size(wav, recover).ok();
    let split = sources(wav).map(|path| track_size(&path, recover).ok());
    if mixed.is_none() || split != [mixed, mixed] {
        return Err(INCOMPLETE.into());
    }
    Ok(())
}

pub(super) fn recover_tracks(wav: &Path) -> Res<()> {
    validate_tracks(wav, true)
}

pub(super) struct Recorder {
    separate_path: Option<PathBuf>,
    child: Child,
    reader: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
}

impl Recorder {
    #[cfg(target_os = "macos")]
    pub fn start(path: &Path, emit: Emit, separate: bool) -> Res<Self> {
        let exe = std::env::current_exe()
            .map_err(|_| STOPPED)?
            .with_file_name("dueting-audio");
        Self::launch(&exe, path, emit, separate)
    }

    fn launch(exe: &Path, path: &Path, emit: Emit, separate: bool) -> Res<Self> {
        let dir = path.parent().ok_or(IO)?.to_path_buf();
        if path.exists()
            || (separate && sources(path).iter().any(|p| p.exists()))
            || remaining(dueting_audio::recording_seconds(&dir), separate) == Some(0)
        {
            return Err(IO.into());
        }
        let mut child = Command::new(exe)
            .arg(path)
            .args(separate.then_some("--separate"))
            .env_remove("DUETING_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| STOPPED)?;
        let stdout = child.stdout.take().ok_or(STOPPED)?;
        let running = Arc::new(AtomicBool::new(true));
        let stopping = Arc::new(AtomicBool::new(false));
        let (active, requested) = (running.clone(), stopping.clone());
        let reader = thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(mut event) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                match s(&event, "type") {
                    "recording" => {
                        event["diskSeconds"] =
                            json!(remaining(dueting_audio::recording_seconds(&dir), separate));
                        event["separateTracks"] = json!(separate);
                        event["systemAudio"] = json!(true);
                    }
                    "warning" => (),
                    _ => continue,
                }
                emit(event);
            }
            active.store(false, Ordering::Release);
            if !requested.load(Ordering::Acquire) {
                emit(json!({"type":"recordError","message":STOPPED}));
            }
        });
        Ok(Self {
            separate_path: separate.then(|| path.to_path_buf()),
            child,
            reader: Some(reader),
            running,
            stopping,
        })
    }

    pub fn active(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
    fn command(&mut self, text: &[u8]) -> Res<()> {
        self.child
            .stdin
            .as_mut()
            .ok_or(STOPPED)?
            .write_all(text)
            .map_err(|_| STOPPED.into())
    }
    pub fn pause(&mut self) -> Res<()> {
        self.command(b"pause\n")
    }
    pub fn finish(mut self) -> Res<()> {
        self.stopping.store(true, Ordering::Release);
        self.command(b"finish\n")?;
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if let Some(status) = self.child.try_wait().map_err(|_| STOPPED)? {
                if status.success() {
                    if let Some(path) = &self.separate_path {
                        validate_tracks(path, false)?;
                    }
                    return Ok(());
                }
                break;
            }
            thread::sleep(Duration::from_millis(40));
        }
        Err(STOPPED.into())
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(thread) = self.reader.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, sync::mpsc};
    #[test]
    fn sidecar_protocol_distinguishes_clean_finish_from_interruption() {
        let root = tempfile::tempdir().unwrap();
        let script = root.path().join("capture");
        fs::write(
            &script,
            r#"#!/bin/sh
[ "$#" = 1 ] || exit 3
echo '{"type":"recording","seconds":1,"level":0.5,"micLevel":0.0,"systemLevel":0.8,"inputDevice":"USB Mic"}'
read -r cmd
[ "$cmd" = pause ] || exit 4
read -r cmd
[ "$cmd" = finish ] || exit 5
"#,
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let (tx, rx) = mpsc::channel();
        let emit: Emit = Arc::new(move |event| {
            let _ = tx.send(event);
        });
        let wav = root.path().join("audio.wav");
        let mut helper = Recorder::launch(&script, &wav, emit.clone(), false).unwrap();
        let event = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(event["systemAudio"], true);
        assert_eq!(event["separateTracks"], false);
        assert_eq!(event["inputDevice"], "USB Mic");
        assert!(event["diskSeconds"].is_u64());
        assert_eq!(event["micLevel"], 0.0);
        assert_eq!(event["systemLevel"], 0.8);
        assert!(helper.active());
        helper.pause().unwrap();
        helper.finish().unwrap();
        assert!(rx.try_recv().is_err());
        fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        let helper = Recorder::launch(&script, &wav, emit, false).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap()["type"],
            "recordError"
        );
        assert!(!helper.active());
    }

    fn write_track(path: &Path, frames: usize) {
        let mut wave = hound::WavWriter::create(
            path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 16_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..frames {
            wave.write_sample(i as i16).unwrap();
        }
        wave.finalize().unwrap();
    }

    #[test]
    fn separate_recording_requires_consent_and_checks_all_three_files() {
        assert_eq!(remaining(Some(302), true), Some(100));
        assert_eq!(remaining(Some(302), false), Some(302));
        assert_eq!(remaining(None, true), None);
        let root = tempfile::tempdir().unwrap();
        let wav = root.path().join("audio.wav");
        let script = root.path().join("capture");
        fs::write(
            &script,
            r#"#!/bin/sh
[ "$#" = 2 ] && [ "$2" = "--separate" ] || exit 3
echo '{"type":"recording","seconds":1,"level":0.5}'
read -r cmd
[ "$cmd" = finish ] || exit 5
"#,
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let (tx, rx) = mpsc::channel();
        let emit: Emit = Arc::new(move |event| {
            let _ = tx.send(event);
        });
        let helper = Recorder::launch(&script, &wav, emit.clone(), true).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap()["separateTracks"],
            true
        );
        assert_eq!(helper.finish().unwrap_err(), INCOMPLETE);
        let helper = Recorder::launch(&script, &wav, emit.clone(), true).unwrap();
        write_track(&wav, 4);
        for path in sources(&wav) {
            write_track(&path, 4);
        }
        helper.finish().unwrap();
        fs::remove_file(&wav).unwrap();
        assert!(Recorder::launch(&script, &wav, emit, true).is_err());
    }

    #[test]
    fn recovery_repairs_uncheckpointed_frames_and_preserves_unmatched_audio() {
        let root = tempfile::tempdir().unwrap();
        let wav = root.path().join("audio.wav");
        let [system, mic] = sources(&wav);
        for path in [&wav, &system, &mic] {
            write_track(path, 0);
            fs::OpenOptions::new()
                .append(true)
                .open(path)
                .unwrap()
                .write_all(&[1, 0, 2, 0, 3, 0])
                .unwrap();
        }
        assert!(validate_tracks(&wav, false).is_err());
        recover_tracks(&wav).unwrap();
        validate_tracks(&wav, false).unwrap();
        for path in [&wav, &system, &mic] {
            let input = hound::WavReader::open(path).unwrap();
            assert_eq!(
                input
                    .into_samples::<i16>()
                    .map(Result::unwrap)
                    .collect::<Vec<_>>(),
                [1, 2, 3]
            );
        }
        fs::OpenOptions::new()
            .append(true)
            .open(&mic)
            .unwrap()
            .write_all(&[4, 0])
            .unwrap();
        assert!(recover_tracks(&wav).is_err());
        assert_eq!(hound::WavReader::open(&mic).unwrap().duration(), 4);
        let unexpected = [0u8; 48];
        fs::write(&system, unexpected).unwrap();
        assert!(recover_tracks(&wav).is_err());
        assert_eq!(fs::read(&system).unwrap(), unexpected);
        fs::remove_file(&system).unwrap();
        std::os::unix::fs::symlink(&wav, &system).unwrap();
        assert!(recover_tracks(&wav).is_err());
    }
}
