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
    time::{Duration, Instant},
};
pub use wav::{import, info};
use wav::{Convert, Sink, RATE};

pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;
const MIC: &str = "녹음할 수 없습니다. 마이크 연결과 시스템 설정의 마이크 권한을 확인해 주세요.";
const OUTPUT: &str = "음성을 재생할 수 없습니다. 오디오 출력 장치를 확인해 주세요.";
const RANGE: &str = "재생할 구간을 다시 선택해 주세요.";
const BUSY: &str = "녹음을 마친 뒤 다시 시도해 주세요.";
const IDLE: &str = "진행 중인 녹음이 없습니다.";
const CANCEL: &str = "녹음을 시작하기 전에 취소했습니다.";
const INTERRUPTED: &str = "오디오 작업이 중단되었습니다.";

#[derive(Default)]
struct Control {
    stopping: AtomicBool,
    paused: AtomicBool,
    failed: AtomicBool,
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

fn record(target: &Path, emit: &Emit, ctl: &Arc<Control>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    permission(ctl)?;
    if ctl.stopping.load(Relaxed) {
        return Err(CANCEL.into());
    }
    let device = cpal::default_host().default_input_device().ok_or(MIC)?;
    let config = device.default_input_config().map_err(|_| MIC)?.config();
    let channels = config.channels as usize;
    let rate = config.sample_rate;
    if channels == 0 {
        return Err(MIC.into());
    }
    let folder = target.parent().ok_or(wav::WRITE)?;
    std::fs::create_dir_all(folder).map_err(|_| wav::WRITE)?;
    let stage = tempfile::NamedTempFile::new_in(folder).map_err(|_| wav::WRITE)?;
    let mut sink = Sink::new(stage.reopen().map_err(|_| wav::WRITE)?, rate)?;
    let (mut tx, mut rx) = RingBuffer::<f32>::new(rate as usize * 3);
    let capture = ctl.clone();
    let error = ctl.clone();
    let stream = device
        .build_input_stream(
            &config,
            move |data: &[f32], _| {
                if capture.paused.load(Relaxed) || capture.stopping.load(Relaxed) {
                    return;
                }
                for frame in data.chunks_exact(channels) {
                    if tx
                        .push(frame.iter().sum::<f32>() / channels as f32)
                        .is_err()
                    {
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
    loop {
        let paused = ctl.paused.load(Relaxed);
        if paused || !rx.is_empty() {
            last_input = Instant::now();
        }
        if last_input.elapsed() > Duration::from_secs(5) {
            ctl.failed.store(true, Relaxed);
        }
        if ctl.stopping.load(Relaxed) || ctl.failed.load(Relaxed) {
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
            let level = if paused || count == 0 || energy <= 0.0 {
                0.0
            } else {
                (1.0 + 10.0 * (energy / count as f64).log10() / 55.0).clamp(0.0, 1.0)
            };
            emit(
                json!({"type": "recording", "paused": paused, "level": level,
                        "seconds": frames as f64 / f64::from(rate)}),
            );
            energy = 0.0;
            count = 0;
            last_event = Some(Instant::now());
        }
        if flush.elapsed() >= Duration::from_secs(1) {
            sink.flush()?;
            flush = Instant::now();
        }
        thread::sleep(Duration::from_millis(10));
    }
    let saved = sink.finish();
    if frames == 0 {
        let _ = std::fs::remove_file(target);
    }
    if ctl.failed.load(Relaxed) {
        return Err(MIC.into());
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
