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
    audio::SampleBuffer, errors::Error, formats::FormatOptions, io::MediaSourceStream, probe::Hint,
};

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

fn decode(source: &Path, output: File) -> Result<(), String> {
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
    let (id, mut decoder) = format
        .tracks()
        .iter()
        .find_map(|t| {
            symphonia::default::get_codecs()
                .make(&t.codec_params, &Default::default())
                .ok()
                .map(|d| (t.id, d))
        })
        .ok_or(CONVERT)?;
    let mut sink: Option<Sink> = None;
    let mut output = Some(output);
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
            writer.push(frame.iter().sum::<f32>() / channels as f32)?;
        }
    }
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
    decode(&pcm, output)
}

/// Stage beside the destination for atomic publication. Never truncate the
/// original recording, even if both paths refer to the same file.
pub fn import(source: &Path, wav: &Path) -> Result<(), String> {
    if !source.is_file() {
        return Err(READ.into());
    }
    if wav.exists() {
        return Err(WRITE.into());
    }
    let folder = wav.parent().ok_or(WRITE)?;
    std::fs::create_dir_all(folder).map_err(|_| WRITE)?;
    let stage = tempfile::NamedTempFile::new_in(folder).map_err(|_| WRITE)?;
    let result = decode(source, stage.reopen().map_err(|_| WRITE)?);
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
