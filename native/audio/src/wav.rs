//! Bounded-memory file decoding and rate conversion. All clips (including mic
//! recordings) share one format, so playback and ASR use identical timestamps.
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use rubato::{FftFixedInOut, Resampler};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{BufReader, BufWriter, ErrorKind},
    path::Path,
};
use symphonia::core::{
    audio::SampleBuffer, codecs::CODEC_TYPE_NULL, errors::Error, formats::FormatOptions,
    io::MediaSourceStream, probe::Hint,
};
mod tracks;

pub(crate) const RATE: u32 = 16_000;
pub(crate) const SPEC: WavSpec = WavSpec {
    channels: 1,
    sample_rate: RATE,
    bits_per_sample: 16,
    sample_format: SampleFormat::Int,
};
pub(crate) const READ: &str = "음성 파일을 읽을 수 없습니다. 파일 위치와 형식을 확인해 주세요.";
pub(crate) const WRITE: &str =
    "음성 파일을 저장할 수 없습니다. 폴더 권한과 남은 공간을 확인해 주세요.";
const CONVERT: &str = "이 음성 형식을 변환할 수 없습니다. WAV, M4A 또는 MP3 파일을 사용해 주세요.";
const EMPTY: &str = "파일에 음성이 없습니다. 녹음 길이를 확인해 주세요.";
const PEAKS: usize = 240;

pub(crate) fn open(wav: &Path) -> Result<WavReader<BufReader<File>>, String> {
    let reader = WavReader::open(wav).map_err(|_| READ)?;
    if reader.spec() != SPEC || reader.duration() == 0 {
        return Err(READ.into());
    }
    Ok(reader)
}

pub fn info(wav: &Path) -> Result<Value, String> {
    let mut reader = open(wav)?;
    let length = reader.duration() as usize;
    let mut peaks = vec![0_f32; PEAKS];
    for (n, v) in reader.samples::<i16>().enumerate() {
        let i = n * PEAKS / length;
        let amplitude = v.map_err(|_| READ)?.unsigned_abs() as f32 / 32768.0;
        peaks[i] = peaks[i].max(amplitude);
    }
    Ok(json!({"duration": length as f64 / RATE as f64, "peaks": peaks}))
}

/// The FFT filter needs a lookahead. Discard its initial delay and drain the
/// tail once, at EOF. Never round individual packets (long meetings drift).
pub(crate) struct Convert {
    input_rate: u32,
    output_rate: u32,
    total: u64,
    written: u64,
    filter: Option<Box<FftFixedInOut<f32>>>,
    delay: usize,
    block: usize,
    pending: Vec<f32>,
    output: Vec<f32>,
}

impl Convert {
    pub(crate) fn new(input_rate: u32, output_rate: u32) -> Result<Self, String> {
        if ![input_rate, output_rate]
            .iter()
            .all(|v| (4_000..=384_000).contains(v))
        {
            return Err(CONVERT.into());
        }
        let filter = if input_rate == output_rate {
            None
        } else {
            Some(Box::new(
                FftFixedInOut::new(input_rate as usize, output_rate as usize, 1024, 1)
                    .map_err(|_| CONVERT)?,
            ))
        };
        let (block, out, delay) = filter
            .as_ref()
            .map(|f| {
                (
                    f.input_frames_next(),
                    f.output_frames_next(),
                    f.output_delay(),
                )
            })
            .unwrap_or((1024, 1024, 0));
        Ok(Self {
            input_rate,
            output_rate,
            total: 0,
            written: 0,
            filter,
            delay,
            block,
            pending: Vec::with_capacity(block),
            output: vec![0.0; out],
        })
    }

    pub(crate) fn max_output(&self) -> usize {
        self.output.len()
    }

    pub(crate) fn push(&mut self, sample: f32) -> Result<&[f32], String> {
        self.pending.push(sample);
        self.total += 1;
        if self.pending.len() == self.block {
            self.process()
        } else {
            Ok(&[])
        }
    }

    pub(crate) fn drain(&mut self) -> Result<&[f32], String> {
        if self.written == self.expected() {
            return Ok(&[]);
        }
        self.pending.resize(self.block, 0.0);
        self.process()
    }

    fn expected(&self) -> u64 {
        (self.total * self.output_rate as u64 + self.input_rate as u64 / 2) / self.input_rate as u64
    }

    fn process(&mut self) -> Result<&[f32], String> {
        if let Some(filter) = self.filter.as_mut() {
            filter
                .process_into_buffer(&[&self.pending], &mut [&mut self.output], None)
                .map_err(|_| CONVERT)?;
        } else {
            self.output.copy_from_slice(&self.pending);
        }
        self.pending.clear();
        let offset = std::mem::take(&mut self.delay);
        let count = (self.output.len() - offset).min((self.expected() - self.written) as usize);
        self.written += count as u64;
        Ok(&self.output[offset..offset + count])
    }
}

type Writer = WavWriter<BufWriter<File>>;

pub(crate) struct Sink {
    converter: Convert,
    wav: Writer,
}

fn write_samples(wav: &mut Writer, samples: &[f32]) -> Result<(), String> {
    // Keep both the data length and RIFF size representable in a 32-bit header.
    if wav.len() as u64 + samples.len() as u64 > (u32::MAX as u64 - 64) / 2 {
        return Err("WAV 파일의 최대 길이를 초과했습니다.".into());
    }
    for sample in samples {
        wav.write_sample((sample * 32768.0).round() as i16)
            .map_err(|_| WRITE)?;
    }
    Ok(())
}

impl Sink {
    pub(crate) fn new(file: File, rate: u32) -> Result<Self, String> {
        Ok(Self {
            converter: Convert::new(rate, RATE)?,
            wav: WavWriter::new(BufWriter::new(file), SPEC).map_err(|_| WRITE)?,
        })
    }

    pub(crate) fn push(&mut self, sample: f32) -> Result<(), String> {
        let samples = self.converter.push(sample)?;
        if !samples.is_empty() {
            write_samples(&mut self.wav, samples)?;
        }
        Ok(())
    }

    pub(crate) fn flush(&mut self) -> Result<(), String> {
        self.wav.flush().map_err(|_| WRITE.into())
    }

    pub(crate) fn finish(mut self) -> Result<(), String> {
        loop {
            let samples = self.converter.drain()?;
            if samples.is_empty() {
                break;
            }
            write_samples(&mut self.wav, samples)?;
        }
        if self.wav.len() == 0 {
            return Err(EMPTY.into());
        }
        self.wav.finalize().map_err(|_| WRITE.into())
    }
}

#[derive(Default)]
struct MixPower {
    input: f64,
    output: f64,
    frames: u64,
}

impl MixPower {
    fn channels(&mut self, frame: &[f32]) -> f32 {
        self.input += frame.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / frame.len() as f64;
        frame.iter().sum::<f32>() / frame.len() as f32
    }

    fn write(&mut self, sink: &mut Sink, sample: f32) -> Result<(), String> {
        self.output += f64::from(sample).powi(2);
        self.frames += 1;
        sink.push(sample)
    }

    fn check(&self, tracks: usize) -> Result<(), String> {
        // Reject near-total cancellation (30 dB) only for audible input.
        let input = self.input / tracks as f64;
        if input > self.frames as f64 * 1e-6 && self.output < 0.001 * input {
            return Err("오디오 신호가 서로 상쇄되어 음성이 사라집니다. 원본의 채널 위상을 확인하고 소리가 들리는 WAV로 내보내세요.".into());
        }
        Ok(())
    }
}

fn decode(
    source: &Path,
    output: File,
    allow_mix: impl FnOnce(usize) -> bool,
) -> Result<(), String> {
    let input = File::open(source).map_err(|_| READ)?;
    let mut hint = Hint::new();
    if let Some(ext) = source.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let options = FormatOptions {
        enable_gapless: true,
        ..Default::default()
    };
    let stream = MediaSourceStream::new(Box::new(input), Default::default());
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &options, &Default::default())
        .map_err(|_| CONVERT)?
        .format;
    let ids: Vec<_> = format
        .tracks()
        .iter()
        .filter(|t| t.codec_params.sample_rate.is_some() || t.codec_params.codec != CODEC_TYPE_NULL)
        .map(|t| t.id)
        .collect();
    if format.tracks().len() > 1 {
        tracks::check_edits(source, ids.len())?;
    }
    if ids.len() > 1 {
        if !allow_mix(ids.len()) {
            return Err("여러 오디오 트랙을 합치지 않고 가져오기를 취소했습니다.".into());
        }
        // Do not fall back to a converter that may silently select a single track.
        return tracks::mix(&mut *format, output, &ids).map_err(|e| {
            if e == CONVERT {
                tracks::UNSUPPORTED.into()
            } else {
                e
            }
        });
    }
    let id = *ids.first().ok_or(CONVERT)?;
    let track = format.tracks().iter().find(|t| t.id == id).ok_or(CONVERT)?;
    // Symphonia also signals a truncated payload with UnexpectedEof. PCM
    // containers give an exact frame count, unlike compressed streams.
    let expected = track
        .codec_params
        .n_frames
        .filter(|_| track.codec_params.frames_per_block == Some(1));
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &Default::default())
        .map_err(|_| CONVERT)?;
    let mut sink: Option<Sink> = None;
    let mut output = Some(output);
    let mut power = MixPower::default();
    loop {
        let packet = match format.next_packet() {
            Ok(p) if p.track_id() == id => p,
            Ok(_) => continue,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(CONVERT.into()),
        };
        let data = decoder.decode(&packet).map_err(|_| CONVERT)?;
        let spec = *data.spec();
        let channels = spec.channels.count();
        if channels == 0 {
            return Err(CONVERT.into());
        }
        if let Some(file) = output.take() {
            sink = Some(Sink::new(file, spec.rate)?);
        }
        let writer = sink.as_mut().ok_or(CONVERT)?;
        if writer.converter.input_rate != spec.rate {
            return Err(CONVERT.into());
        }
        let mut buf = SampleBuffer::<f32>::new(data.capacity() as u64, spec);
        buf.copy_interleaved_ref(data);
        for frame in buf.samples().chunks_exact(channels) {
            let sample = power.channels(frame);
            power.write(writer, sample)?;
        }
    }
    if expected.is_some_and(|frames| frames > power.frames) {
        return Err("음성 파일이 불완전합니다. 원본을 다시 복사한 후 가져오세요.".into());
    }
    power.check(1)?;
    sink.ok_or(EMPTY)?.finish()
}

/// Some Apple voice memo codecs are only available through Core Audio.
#[cfg(target_os = "macos")]
fn apple_decode(source: &Path, folder: &Path, output: File) -> Result<(), String> {
    let tmp = tempfile::tempdir_in(folder).map_err(|_| WRITE)?;
    let pcm = tmp.path().join("decoded.wav");
    let status = std::process::Command::new("/usr/bin/afconvert")
        .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1", "-q", "127"])
        .arg(source.canonicalize().map_err(|_| READ)?)
        .arg(&pcm)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|_| CONVERT)?;
    if !status.success() {
        return Err(CONVERT.into());
    }
    decode(&pcm, output, |_| false)
}

/// Stage beside the destination for atomic publication. Never truncate the
/// original recording, even if both paths refer to the same file.
pub fn import(source: &Path, wav: &Path) -> Result<(), String> {
    import_with_tracks(source, wav, |_| true)
}

pub fn import_with_tracks(
    source: &Path,
    wav: &Path,
    allow_mix: impl FnOnce(usize) -> bool,
) -> Result<(), String> {
    if !source.is_file() {
        return Err(READ.into());
    }
    if wav.exists() {
        return Err(WRITE.into());
    }
    let folder = wav.parent().ok_or(WRITE)?;
    std::fs::create_dir_all(folder).map_err(|_| WRITE)?;
    let stage = tempfile::NamedTempFile::new_in(folder).map_err(|_| WRITE)?;
    let result = decode(source, stage.reopen().map_err(|_| WRITE)?, allow_mix);
    #[cfg(target_os = "macos")]
    let result = match result {
        Err(e) if e == CONVERT => {
            stage.as_file().set_len(0).map_err(|_| WRITE)?;
            apple_decode(source, folder, stage.reopen().map_err(|_| WRITE)?)
        }
        other => other,
    };
    result?;
    stage.persist_noclobber(wav).map_err(|_| WRITE)?;
    Ok(())
}
