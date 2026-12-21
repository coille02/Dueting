//! Use a shared 20 ms energy envelope so A and B see identical audio.
//! Keep only the envelope in memory, even for multi-hour meetings.
use super::check_cancel;
use hound::{SampleFormat, WavReader};
use std::{path::Path, sync::atomic::AtomicBool};

pub(super) const RATE: usize = 16_000;
const BLOCK: usize = RATE / 50;
const INVALID: &str = "오디오를 분석할 수 없습니다. 파일을 다시 확인하세요.";
const EMPTY: &str = "소리가 너무 작거나 무음입니다. 입력 장치와 녹음 레벨을 확인하세요.";

#[derive(Debug)]
pub(super) struct Span {
    pub samples: [usize; 2],
    pub sustained_signal: bool,
}

pub(super) fn intervals(wav: &Path, cancel: &AtomicBool) -> Result<Vec<Span>, String> {
    let mut reader = WavReader::open(wav).map_err(|_| INVALID)?;
    let spec = reader.spec();
    if (
        spec.sample_format,
        spec.channels,
        spec.bits_per_sample,
        spec.sample_rate,
    ) != (SampleFormat::Int, 1, 16, RATE as u32)
    {
        return Err("16 kHz 모노 PCM 16비트 WAV 파일이 필요합니다.".into());
    }

    let expected = reader.duration() as usize;
    let mut energy = Vec::new();
    let mut samples = reader.samples::<i16>();
    for start in (0..expected).step_by(BLOCK) {
        check_cancel(cancel)?;
        let mut sum = 0_i64;
        for _ in 0..BLOCK.min(expected - start) {
            let value = i64::from(samples.next().ok_or(INVALID)?.map_err(|_| INVALID)?);
            sum += value * value;
        }
        energy.push(sum as f64 / BLOCK as f64);
    }
    if expected == 0 {
        return Err(INVALID.into());
    }

    let mut spans = vec![];
    let mut push_span = |start: usize, end: usize| {
        // 120 ms above roughly -54 dBFS can merit listening to an empty
        // result. This is a review cue, never evidence of speech or a
        // reason to trim audio. Reuse the VAD envelope without reading PCM again.
        let sustained_signal = energy[start..end]
            .windows(6)
            .any(|window| window.iter().all(|&e| e >= 64.0 * 64.0));
        spans.push(Span {
            samples: [start * BLOCK, expected.min(end * BLOCK)],
            sustained_signal,
        });
    };
    // Trim only very quiet gaps (> 1.5 s), with 240 ms of context on
    // either side. Ignore isolated mic clicks (< 3 frames).
    let mut active = energy
        .iter()
        .enumerate()
        .filter_map(|(i, &e)| (e >= 6.0 * 6.0).then_some(i))
        .peekable();
    while let Some(first) = active.next() {
        check_cancel(cancel)?;
        let mut last = first;
        while let Some(next) = active.next_if(|&i| i - last <= 75) {
            last = next;
        }
        if last - first < 2 {
            continue;
        }
        let mut left = first.saturating_sub(12);
        let right = energy.len().min(last + 13);
        while right - left > 27 * 50 {
            // Search for a quiet 160 ms window near 19 s, leaving a
            // minimum of 5 s to avoid tiny trailing fragments.
            let score = |cut: usize| {
                let avg = energy[cut - 4..cut + 4].iter().sum::<f64>() / 8.0;
                10.0 * (1.0 + avg).log10() + 0.01 * cut.abs_diff(left + 19 * 50) as f64
            };
            let cut = (left + 12 * 50..=(left + 26 * 50).min(right - 5 * 50))
                .min_by(|&x, &y| score(x).total_cmp(&score(y)))
                .ok_or(INVALID)?;
            push_span(left, cut);
            left = cut;
        }
        push_span(left, right);
    }
    if spans.is_empty() {
        return Err(EMPTY.into());
    }
    Ok(spans)
}

#[cfg(test)]
pub(super) fn audio(seconds: usize, sample: impl Fn(usize) -> i16) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut wav = hound::WavWriter::create(
        file.path(),
        hound::WavSpec {
            channels: 1,
            sample_rate: RATE as u32,
            sample_format: SampleFormat::Int,
            bits_per_sample: 16,
        },
    )
    .unwrap();
    for i in 0..seconds * RATE {
        wav.write_sample(sample(i)).unwrap();
    }
    wav.finalize().unwrap();
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bounds(file: &tempfile::NamedTempFile) -> Vec<[usize; 2]> {
        intervals(file.path(), &AtomicBool::new(false))
            .unwrap()
            .iter()
            .map(|span| span.samples)
            .collect()
    }

    #[test]
    fn a_sustained_quiet_signal_is_a_review_cue_but_not_an_isolated_peak() {
        for (frames, expected) in [(1, false), (5, false), (6, true)] {
            let file = audio(1, |i| if i < frames * BLOCK { 116 } else { 12 });
            let spans = intervals(file.path(), &AtomicBool::new(false)).unwrap();
            assert_eq!(spans.len(), 1);
            assert_eq!(spans[0].samples, [0, RATE]);
            assert_eq!(spans[0].sustained_signal, expected);
        }
    }

    #[test]
    fn continuous_speech_has_no_missing_samples_and_cuts_at_pause() {
        let file = audio(71, |i| {
            if (16 * RATE..17 * RATE).contains(&i) {
                0
            } else {
                80
            }
        });
        let spans = bounds(&file);
        assert_eq!(spans[0][0], 0);
        assert!((16 * RATE..17 * RATE).contains(&spans[0][1]));
        assert_eq!(spans.last().unwrap()[1], 71 * RATE);
        assert!(spans.windows(2).all(|pair| pair[0][1] == pair[1][0]));
        assert!(spans
            .iter()
            .all(|&[lo, hi]| (5 * RATE..=27 * RATE).contains(&(hi - lo))));
    }
    #[test]
    fn trims_long_silence_but_preserves_context_and_quiet_audio() {
        let file = audio(8, |i| if matches!(i / RATE, 1 | 6) { 6 } else { 0 });
        assert_eq!(
            bounds(&file),
            [
                [RATE - 12 * BLOCK, 2 * RATE + 12 * BLOCK],
                [6 * RATE - 12 * BLOCK, 7 * RATE + 12 * BLOCK]
            ]
        );
    }
    #[test]
    fn rejects_silence_clicks_and_truncated_wav() {
        let cancel = AtomicBool::new(false);
        for file in [
            audio(1, |_| 0),
            audio(1, |i| if i == 8 { i16::MIN } else { 0 }),
        ] {
            assert_eq!(intervals(file.path(), &cancel).unwrap_err(), EMPTY);
        }
        let file = audio(1, |_| 2000);
        file.as_file().set_len(2000).unwrap();
        assert_eq!(intervals(file.path(), &cancel).unwrap_err(), INVALID);
    }
}
