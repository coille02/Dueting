//! Offline meeting transcription sidecar. One invocation owns one model and WAV.
//! Stdout is exclusively the JSONL protocol consumed by dueting-speech.
#![forbid(unsafe_code)]

use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    process::ExitCode,
};

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod apple;
#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
mod assets;
#[cfg(all(unix, any(test, all(target_os = "macos", target_arch = "aarch64"))))]
mod koasr;

type Result<T> = std::result::Result<T, &'static str>;
type Decoder = Box<dyn FnMut(&[f32]) -> Result<String>>;
const SAMPLE_RATE: u32 = 16_000;
const INVALID_REQUEST: &str = "전사 요청 형식을 확인해 주세요.";
const WAV_ERROR: &str = "16 kHz 모노 16비트 PCM WAV를 읽을 수 없습니다.";
const OUTPUT_ERROR: &str = "전사 결과를 앱에 전달하지 못했습니다.";

#[derive(Deserialize, Clone, Copy)]
enum Engine {
    #[serde(rename = "a")]
    Koasr,
    #[serde(rename = "b")]
    Qwen,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Language {
    Auto,
    Ko,
    En,
}

#[derive(Deserialize, Clone, Copy, Default)]
#[serde(rename_all = "lowercase")]
enum KoasrMode {
    #[default]
    Clean,
    Verbatim,
}

#[derive(Deserialize)]
struct Job {
    engine: Engine,
    root: PathBuf,
    wav: PathBuf,
    language: Language,
    #[serde(default, rename = "transcriptMode")]
    transcript_mode: KoasrMode,
    segments: Vec<[u32; 2]>,
}

fn send(out: &mut impl Write, event: Value) -> Result<()> {
    writeln!(out, "{event}")
        .and_then(|()| out.flush())
        .map_err(|_| OUTPUT_ERROR)
}

fn transcribe(
    input: impl BufRead,
    mut out: impl Write,
    load: impl FnOnce(&Job) -> Result<Decoder>,
) -> Result<()> {
    let mut line = String::new();
    input
        .take(4 * 1024 * 1024)
        .read_line(&mut line)
        .map_err(|_| INVALID_REQUEST)?;
    let job: Job = serde_json::from_str(&line).map_err(|_| INVALID_REQUEST)?;
    if !job.wav.is_absolute() || !job.root.is_absolute() || job.segments.is_empty() {
        return Err(INVALID_REQUEST);
    }
    let mut reader = hound::WavReader::open(&job.wav).map_err(|_| WAV_ERROR)?;
    let spec = reader.spec();
    if (spec.channels, spec.sample_rate, spec.bits_per_sample) != (1, SAMPLE_RATE, 16)
        || spec.sample_format != hound::SampleFormat::Int
    {
        return Err(WAV_ERROR);
    }
    // Check the entire plan before loading weights or emitting partial results.
    for &[start, end] in &job.segments {
        if start >= end || end > reader.duration() || end - start > 30 * SAMPLE_RATE {
            return Err("전사 구간이 파일 범위를 벗어났거나 30초를 초과합니다.");
        }
    }
    let mut decode = load(&job)?;
    let mut samples = Vec::new();
    for (index, [start, end]) in job.segments.into_iter().enumerate() {
        reader.seek(start).map_err(|_| WAV_ERROR)?;
        samples.clear();
        let count = (end - start) as usize;
        for sample in reader.samples::<i16>().take(count) {
            samples.push(f32::from(sample.map_err(|_| WAV_ERROR)?) / 32768.0);
        }
        if samples.len() != count {
            return Err(WAV_ERROR);
        }
        let text = if samples.iter().all(|sample| *sample == 0.0) {
            String::new()
        } else {
            // Very short tails need enough samples for the first FFT window.
            if samples.len() < 1600 {
                samples.resize(1600, 0.0);
            }
            decode(&samples)?
        };
        send(&mut out, json!({"index":index, "text":text.trim()}))?;
    }
    Ok(())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use apple::load;

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn load(job: &Job) -> Result<Decoder> {
    let _ = (job.engine, job.language, job.transcript_mode);
    Err("이 전사 엔진은 Apple Silicon Mac에서만 실행할 수 있습니다.")
}

fn main() -> ExitCode {
    // Backend errors/panics may include local paths, model details or meeting text.
    std::panic::set_hook(Box::new(|_| {}));
    // Older binaries silently ignore new fields. A comparison needs both prompts.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--koasr-modes")
    {
        println!("clean verbatim");
        return ExitCode::SUCCESS;
    }
    let result =
        std::panic::catch_unwind(|| transcribe(io::stdin().lock(), io::stdout().lock(), load))
            .unwrap_or(Err(
                "전사 중 오류가 발생했습니다. 모델 파일과 여유 메모리를 확인해 주세요.",
            ));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = send(&mut io::stdout().lock(), json!({"error":error}));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
