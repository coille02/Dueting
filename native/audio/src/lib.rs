//! Local-only Dueting audio. Device streams stay on their owning workers.
//! Core Audio callbacks only transfer samples through a fixed-size ring and
//! update atomics. Files, filters and UI events stay off the real-time thread.
mod wav;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rtrb::RingBuffer;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};
pub use wav::{import, import_with_tracks, info};
use wav::{Convert, Sink, RATE};

pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;
const MIC: &str = "녹음할 수 없습니다. 마이크 연결과 시스템 설정의 마이크 권한을 확인해 주세요.";
const OUTPUT: &str = "음성을 재생할 수 없습니다. 오디오 출력 장치를 확인해 주세요.";
const RANGE: &str = "재생할 구간을 다시 선택해 주세요.";
const BUSY: &str = "녹음을 마친 뒤 다시 시도해 주세요.";
const IDLE: &str = "진행 중인 녹음이 없습니다.";
const CANCEL: &str = "녹음을 시작하기 전에 취소했습니다.";
const INTERRUPTED: &str = "오디오 작업이 중단되었습니다.";
const LOW_DISK: &str = "녹음할 저장 공간이 부족합니다. 여유 공간을 확보하고 다시 녹음하세요.";
const RESERVE: u64 = 64 * 1024 * 1024;

fn budget(bytes: u64) -> u64 {
    // Leave room to finish the WAV, save the session and mark any interruption.
    bytes.saturating_sub(RESERVE) / (u64::from(RATE) * 2)
}

/// Approximate remaining mono WAV time on this volume, excluding the reserve.
#[cfg(unix)]
pub fn recording_seconds(folder: &Path) -> Option<u64> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
    let path = CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut stats = MaybeUninit::uninit();
    // SAFETY: path is NUL terminated and statvfs fills the struct on success.
    let stats = unsafe {
        if libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) != 0 {
            return None;
        }
        stats.assume_init()
    };
    let available = u128::from(stats.f_bavail) * u128::from(stats.f_frsize);
    Some(budget(available.try_into().ok()?))
}

#[cfg(not(unix))]
pub fn recording_seconds(_: &Path) -> Option<u64> {
    None
}

#[derive(Default)]
struct Silence {
    frames: u64,
}

impl Silence {
    fn update(&mut self, energy: f64, count: u64, rate: u32, paused: bool) -> bool {
        let limit = u64::from(rate) * 30;
        let before = self.frames;
        // Average power below -60 dBFS can indicate a muted input.
        if paused || (count > 0 && energy >= count as f64 * 1e-6) {
            self.frames = 0;
        } else {
            self.frames += count;
        }
        before < limit && self.frames >= limit
    }
}

fn recording_gap(previous: SystemTime, now: SystemTime, paused: bool) -> bool {
    // The monotonic timer can stop while a Mac sleeps.
    !paused
        && now
            .duration_since(previous)
            .is_ok_and(|d| d > Duration::from_secs(5))
}

#[derive(Default)]
struct Control {
    stopping: AtomicBool,
    paused: AtomicBool,
    failed: AtomicBool,
    overflow: AtomicBool,
    done: AtomicBool,
}

struct Worker {
    control: Arc<Control>,
    thread: JoinHandle<Result<(), String>>,
}

impl Worker {
    fn spawn(
        emit: Emit,
        error_event: &'static str,
        run: impl FnOnce(&Emit, &Arc<Control>) -> Result<(), String> + Send + 'static,
    ) -> Result<Self, String> {
        let control = Arc::new(Control::default());
        let state = control.clone();
        let thread = thread::Builder::new()
            .name(format!("audio-{error_event}"))
            .spawn(move || {
                let result = run(&emit, &state);
                state.done.store(true, Relaxed);
                if let Err(ref message) = result {
                    if !state.stopping.load(Relaxed) {
                        emit(json!({"type": error_event, "message": message}));
                    }
                }
                result
            })
            .map_err(|_| INTERRUPTED)?;
        Ok(Self { control, thread })
    }

    fn stop(self) -> Result<(), String> {
        self.control.stopping.store(true, Relaxed);
        self.thread.join().map_err(|_| INTERRUPTED)?
    }
}

pub struct Audio {
    emit: Emit,
    recording: Option<Worker>,
    playback: Option<Worker>,
}

impl Audio {
    pub fn new(emit: Emit) -> Self {
        Self {
            emit,
            recording: None,
            playback: None,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording
            .as_ref()
            .is_some_and(|w| !w.control.done.load(Relaxed) && !w.thread.is_finished())
    }

    /// Starts asynchronously, including first-use microphone permission.
    pub fn record(&mut self, target: &Path) -> Result<(), String> {
        if self.is_recording() {
            return Err(BUSY.into());
        }
        if target.exists() || !target.is_absolute() {
            return Err(wav::WRITE.into());
        }
        self.stop();
        if let Some(previous) = self.recording.take() {
            let _ = previous.stop();
        }
        let path = target.to_owned();
        self.recording = Some(Worker::spawn(
            self.emit.clone(),
            "recordError",
            move |emit, ctl| record(&path, emit, ctl),
        )?);
        Ok(())
    }

    pub fn pause(&mut self) -> Result<(), String> {
        if !self.is_recording() {
            return Err(IDLE.into());
        }
        self.recording
            .as_ref()
            .ok_or(IDLE)?
            .control
            .paused
            .fetch_xor(true, Relaxed);
        Ok(())
    }

    /// No outstanding capture callbacks or writers when this returns.
    pub fn finish(&mut self) -> Result<(), String> {
        self.recording.take().ok_or(IDLE)?.stop()
    }

    pub fn play(&mut self, path: &Path, start: f64, end: Option<f64>) -> Result<(), String> {
        if self.is_recording() {
            return Err(BUSY.into());
        }
        self.stop();
        let mut reader = wav::open(path)?;
        let (first, last) = clip(reader.duration(), start, end)?;
        reader.seek(first).map_err(|_| wav::READ)?;
        let samples = reader.into_samples::<i16>().take((last - first) as usize);
        self.playback = Some(Worker::spawn(
            self.emit.clone(),
            "playError",
            move |emit, ctl| playback(samples, first, last, emit, ctl),
        )?);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(playback) = self.playback.take() {
            let _ = playback.stop();
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.stop();
        if let Some(capture) = self.recording.take() {
            let _ = capture.stop();
        }
    }
}

#[cfg(target_os = "macos")]
fn permission(ctl: &Control) -> Result<(), String> {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_av_foundation::{AVAuthorizationStatus as Status, AVCaptureDevice, AVMediaTypeAudio};
    use std::sync::mpsc::{channel, RecvTimeoutError};

    let (tx, rx) = channel();
    // SAFETY: the media type is Apple's microphone constant. AVFoundation
    // copies the block, which owns a thread-safe sender and no UI references.
    unsafe {
        let audio = AVMediaTypeAudio.ok_or(MIC)?;
        match AVCaptureDevice::authorizationStatusForMediaType(audio) {
            Status::Authorized => return Ok(()),
            Status::NotDetermined => {}
            _ => return Err(MIC.into()),
        }
        let response = RcBlock::new(move |allowed: Bool| {
            let _ = tx.send(allowed.as_bool());
        });
        AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &response);
    }
    while !ctl.stopping.load(Relaxed) {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(true) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => continue,
            _ => return Err(MIC.into()),
        }
    }
    Err(CANCEL.into())
}

fn device_name(device: &cpal::Device) -> Option<String> {
    let name = device.description().ok()?.name().trim().to_owned();
    (!name.is_empty()).then_some(name)
}

pub fn default_input_name() -> Option<String> {
    device_name(&cpal::default_host().default_input_device()?)
}

fn active_mic_mode() -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    {
        use objc2_av_foundation::{AVCaptureDevice, AVCaptureMicrophoneMode as Mode};
        // SAFETY: This read-only class property exists from macOS 12. Dueting requires 15.
        match unsafe { AVCaptureDevice::activeMicrophoneMode() } {
            Mode::Standard => Some("standard"),
            Mode::VoiceIsolation => Some("voiceIsolation"),
            Mode::WideSpectrum => Some("wideSpectrum"),
            _ => None,
        }
    }
    #[cfg(not(target_os = "macos"))]
    None
}

fn record(target: &Path, emit: &Emit, ctl: &Arc<Control>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    permission(ctl)?;
    if ctl.stopping.load(Relaxed) {
        return Err(CANCEL.into());
    }
    let device = cpal::default_host().default_input_device().ok_or(MIC)?;
    let input_name = device_name(&device);
    let config = device.default_input_config().map_err(|_| MIC)?.config();
    let channels = config.channels as usize;
    let rate = config.sample_rate;
    if channels == 0 {
        return Err(MIC.into());
    }
    let folder = target.parent().ok_or(wav::WRITE)?;
    std::fs::create_dir_all(folder).map_err(|_| wav::WRITE)?;
    let mut disk = recording_seconds(folder);
    if disk == Some(0) {
        return Err(LOW_DISK.into());
    }
    let stage = tempfile::NamedTempFile::new_in(folder).map_err(|_| wav::WRITE)?;
    let mut sink = Sink::new(stage.reopen().map_err(|_| wav::WRITE)?, rate)?;
    let (mut tx, mut rx) = RingBuffer::<f32>::new(rate as usize * 3);
    let capture = ctl.clone();
    let error = ctl.clone();
    let stream = device
        .build_input_stream(
            &config,
            move |data: &[f32], _| {
                if capture.paused.load(Relaxed)
                    || capture.stopping.load(Relaxed)
                    || capture.failed.load(Relaxed)
                {
                    return;
                }
                for frame in data.chunks_exact(channels) {
                    if tx
                        .push(frame.iter().sum::<f32>() / channels as f32)
                        .is_err()
                    {
                        capture.overflow.store(true, Relaxed);
                        capture.failed.store(true, Relaxed);
                        break;
                    }
                }
            },
            move |_| error.failed.store(true, Relaxed),
            None,
        )
        .map_err(|_| MIC)?;
    stream.play().map_err(|_| MIC)?;
    if ctl.stopping.load(Relaxed) {
        return Err(CANCEL.into());
    }

    // Keep the recording recoverable even if the process exits unexpectedly.
    stage.persist_noclobber(target).map_err(|_| wav::WRITE)?;
    let mut stream = Some(stream);
    let mut frames = 0_u64;
    let mut energy = 0_f64;
    let mut count = 0_u64;
    let mut last_event = None;
    let mut flush = Instant::now();
    let mut last_input = Instant::now();
    let mut wall = SystemTime::now();
    let mut previous_pause = false;
    let mut quiet = Silence::default();
    let mut disk_warned = false;
    let mut interrupted = None;
    loop {
        let paused = ctl.paused.load(Relaxed);
        let now = SystemTime::now();
        if recording_gap(wall, now, paused || previous_pause) {
            interrupted =
                Some("녹음 중 5초 넘게 작업이 멈췄습니다. 잠자기 전후의 녹음 분량을 확인하세요.");
        }
        wall = now;
        previous_pause = paused;
        if paused || !rx.is_empty() {
            last_input = Instant::now();
        }
        if last_input.elapsed() > Duration::from_secs(5) {
            interrupted.get_or_insert("마이크에서 5초 넘게 소리가 들어오지 않아 녹음을 중단했습니다. 입력 장치를 확인하세요.");
        }
        if ctl.stopping.load(Relaxed) || ctl.failed.load(Relaxed) || interrupted.is_some() {
            drop(stream.take()); // stop input before the final drain
        }
        while let Ok(sample) = rx.pop() {
            sink.push(sample)?;
            energy += f64::from(sample).powi(2);
            count += 1;
            frames += 1;
        }
        if stream.is_none() {
            break;
        }
        if last_event.is_none_or(|last: Instant| last.elapsed() >= Duration::from_millis(100)) {
            if quiet.update(energy, count, rate, paused) {
                emit(
                    json!({"type":"warning","message":"30초 이상 입력 소리가 매우 작습니다. 마이크 선택과 음소거를 확인하세요."}),
                );
            }
            if !disk_warned && disk.is_some_and(|s| s <= 600) {
                disk_warned = true;
                emit(
                    json!({"type":"warning","message":"녹음 가능한 저장 공간이 약 10분 이하입니다. 녹음을 마치거나 공간을 확보하세요."}),
                );
            }
            let level = if paused || count == 0 || energy <= 0.0 {
                0.0
            } else {
                (1.0 + 10.0 * (energy / count as f64).log10() / 55.0).clamp(0.0, 1.0)
            };
            emit(
                json!({"type": "recording", "paused": paused, "level": level,
                        "inputDevice": input_name, "micLevel": (!paused && count > 0).then_some(level),
                        "micMode": active_mic_mode(),
                        "seconds": frames as f64 / f64::from(rate),
                        "silenceSeconds":quiet.frames / u64::from(rate), "diskSeconds":disk}),
            );
            energy = 0.0;
            count = 0;
            last_event = Some(Instant::now());
        }
        if flush.elapsed() >= Duration::from_secs(1) {
            sink.flush()?;
            disk = recording_seconds(folder);
            if disk == Some(0) {
                interrupted = Some(LOW_DISK);
            } else if disk.is_some_and(|s| s > 600) {
                disk_warned = false;
            }
            flush = Instant::now();
        }
        thread::sleep(Duration::from_millis(10));
    }
    let saved = sink.finish();
    if frames == 0 {
        let _ = std::fs::remove_file(target);
    }
    if let Some(reason) = interrupted {
        return Err(reason.into());
    }
    if ctl.overflow.load(Relaxed) {
        return Err("오디오 처리 지연으로 녹음이 중단됐습니다. 저장된 구간을 확인하세요.".into());
    }
    if ctl.failed.load(Relaxed) {
        return Err(
            "녹음 중 입력 장치 오류가 발생했습니다. 마이크 연결과 저장된 구간을 확인하세요.".into(),
        );
    }
    saved
}

fn clip(length: u32, start: f64, end: Option<f64>) -> Result<(u32, u32), String> {
    if !start.is_finite() || end.is_some_and(|e| !e.is_finite()) {
        return Err(RANGE.into());
    }
    let sample = |s: f64| ((s.max(0.0) * f64::from(RATE)).round() as u32).min(length);
    let first = sample(start);
    let last = end.map(sample).unwrap_or(length);
    if first >= last {
        return Err(RANGE.into());
    }
    Ok((first, last))
}

fn playback(
    mut samples: impl Iterator<Item = hound::Result<i16>>,
    first: u32,
    last: u32,
    emit: &Emit,
    ctl: &Arc<Control>,
) -> Result<(), String> {
    let device = cpal::default_host().default_output_device().ok_or(OUTPUT)?;
    let config = device.default_output_config().map_err(|_| OUTPUT)?.config();
    let channels = config.channels as usize;
    let rate = config.sample_rate;
    if channels == 0 {
        return Err(OUTPUT.into());
    }
    let mut converter = Convert::new(RATE, rate)?;
    let (mut tx, mut rx) = RingBuffer::<f32>::new(rate as usize + converter.max_output());
    let played = Arc::new(AtomicU64::new(0));
    let counter = played.clone();
    // Core Audio starts rendering as soon as the stream is constructed.
    // Prefill the ring before consuming it, including on slower devices.
    let ready = Arc::new(AtomicBool::new(false));
    let active = ready.clone();
    let drain_us = Arc::new(AtomicU64::new(0));
    let tail = drain_us.clone();
    let error = ctl.clone();
    let stream = device
        .build_output_stream(
            &config,
            move |data: &mut [f32], info| {
                if !active.load(Relaxed) {
                    data.fill(0.0);
                    return;
                }
                let mut count = 0;
                for frame in data.chunks_exact_mut(channels) {
                    if let Ok(sample) = rx.pop() {
                        count += 1;
                        frame.fill(sample.clamp(-1.0, 1.0));
                    } else {
                        frame.fill(0.0);
                    }
                }
                if count > 0 {
                    let stamp = info.timestamp();
                    let latency = stamp
                        .playback
                        .duration_since(&stamp.callback)
                        .unwrap_or(Duration::from_millis(50));
                    tail.store(
                        latency.as_micros() as u64 + count * 1_000_000 / u64::from(rate),
                        Relaxed,
                    );
                    counter.fetch_add(count, std::sync::atomic::Ordering::Release);
                }
            },
            move |_| error.failed.store(true, Relaxed),
            None,
        )
        .map_err(|_| OUTPUT)?;

    let from = f64::from(first) / f64::from(RATE);
    let to = f64::from(last) / f64::from(RATE);
    let mut eof = false;
    let mut sent = 0_u64;
    let mut last_count = 0;
    let mut last_played = Instant::now();
    let mut last_event = None;
    loop {
        if ctl.failed.load(Relaxed) {
            return Err(OUTPUT.into());
        }
        while !eof && tx.slots() >= converter.max_output() && !ctl.stopping.load(Relaxed) {
            let block = match samples.next() {
                Some(Ok(v)) => converter.push(f32::from(v) / 32768.0)?,
                Some(Err(_)) => return Err(wav::READ.into()),
                None => {
                    let tail = converter.drain()?;
                    eof = tail.is_empty();
                    tail
                }
            };
            for &v in block {
                tx.push(v).map_err(|_| OUTPUT)?;
            }
            sent += block.len() as u64;
        }
        let position = played.load(std::sync::atomic::Ordering::Acquire);
        let seconds = (from + position as f64 / f64::from(rate)).min(to);
        if ctl.stopping.load(Relaxed) {
            emit(json!({"type": "playback", "playing": false, "seconds": seconds}));
            return Ok(());
        }
        if last_event.is_none() {
            ready.store(true, Relaxed);
            stream.play().map_err(|_| OUTPUT)?;
        }
        if position != last_count {
            last_played = Instant::now();
            last_count = position;
        }
        if eof && position == sent {
            // Let the last Core Audio render buffer reach the device.
            if last_played.elapsed() >= Duration::from_micros(drain_us.load(Relaxed)) {
                emit(json!({"type": "playback", "playing": false, "seconds": to}));
                return Ok(());
            }
        } else if last_played.elapsed() > Duration::from_secs(5) {
            return Err(OUTPUT.into());
        }
        if last_event.is_none_or(|last: Instant| last.elapsed() >= Duration::from_millis(50)) {
            emit(json!({"type": "playback", "playing": true, "seconds": seconds}));
            last_event = Some(Instant::now());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests;
