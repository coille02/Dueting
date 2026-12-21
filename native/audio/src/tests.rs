use super::*;
use hound::{WavSpec, WavWriter};
use std::{f32::consts::TAU, fs};

#[test]
fn idle_audio_is_send_and_rejects_invalid_actions() {
    fn assert_send<T: Send>() {}
    assert_send::<Audio>();
    let mut audio = Audio::new(Arc::new(|_| panic!("unexpected event")));
    assert!(!audio.is_recording());
    assert!(audio.pause().is_err());
    assert!(audio.finish().is_err());
    assert!(audio.record(Path::new("relative.wav")).is_err());
    audio.stop();
}

#[test]
fn playback_ranges_include_only_the_selected_samples() {
    assert_eq!(clip(RATE, -1.0, Some(4.0)).unwrap(), (0, RATE));
    assert_eq!(clip(RATE, 0.125, Some(0.5)).unwrap(), (2000, 8000));
    assert_eq!(clip(RATE, 0.75, None).unwrap(), (12000, RATE));
    assert!(clip(RATE, 0.8, Some(0.5)).is_err());
    assert!(clip(RATE, 1.0, None).is_err());
    assert!(clip(RATE, f64::NAN, None).is_err());
    assert!(clip(RATE, 0.0, Some(f64::INFINITY)).is_err());
}

#[test]
fn resampling_trims_filter_delay_and_drains_to_exact_length() {
    for (source, dest) in [(48000, RATE), (44100, RATE), (RATE, RATE), (RATE, 44100)] {
        for n in [4_usize, 1001, 16000, 45001] {
            let mut converter = Convert::new(source, dest).unwrap();
            let mut length = 0;
            for _ in 0..n {
                length += converter.push(0.5).unwrap().len();
            }
            loop {
                let output = converter.drain().unwrap();
                if output.is_empty() {
                    break;
                }
                length += output.len();
            }
            assert_eq!(
                length,
                (n as f64 * dest as f64 / source as f64).round() as usize
            );
        }
    }
}

#[test]
fn stereo_input_is_downmixed_and_filtered_without_aliasing() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("테스트 1.wav");
    let output = folder.path().join("audio.wav");
    let stereo = WavSpec {
        sample_rate: 48000,
        channels: 2,
        ..wav::SPEC
    };
    let mut writer = WavWriter::create(&source, stereo).unwrap();
    for i in 0..48000 {
        let hz = if i < 24000 { 500.0 } else { 12000.0 };
        let signal = (TAU * hz * i as f32 / 48000.0).sin() * 30000.0;
        writer.write_sample(signal as i16).unwrap();
        writer.write_sample(0i16).unwrap();
    }
    writer.finalize().unwrap();
    import(&source, &output).unwrap();
    let reader = wav::open(&output).unwrap();
    assert_eq!(reader.duration(), RATE);
    let data = info(&output).unwrap();
    assert_eq!(data["duration"], 1.0);
    let peaks = data["peaks"].as_array().unwrap();
    assert_eq!(peaks.len(), 240);
    assert!(peaks[5..115]
        .iter()
        .all(|v| (0.44..0.48).contains(&v.as_f64().unwrap())));
    assert!(peaks[125..235].iter().all(|v| v.as_f64().unwrap() < 0.005));
}

#[test]
fn wav_is_lossless_and_preserves_full_negative_peak() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("source.wav");
    let dest = folder.path().join("normalized.wav");
    let mut writer = WavWriter::create(&source, wav::SPEC).unwrap();
    let input = [i16::MIN, -1, 0, 1, i16::MAX];
    for sample in input {
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
    import(&source, &dest).unwrap();
    assert_eq!(info(&dest).unwrap()["peaks"][0], 1.0);
    let data = wav::open(&dest)
        .unwrap()
        .into_samples::<i16>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(data, input);
}

#[test]
fn failed_import_leaves_source_and_existing_target_alone() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("private-name.m4a");
    let dest = folder.path().join("audio.wav");
    fs::write(&source, b"invalid").unwrap();
    let error = import(&source, &dest).unwrap_err();
    assert!(!error.contains("private-name"));
    assert!(!dest.exists());
    assert!(import(&source, &source).is_err());
    fs::write(&dest, b"keep").unwrap();
    assert!(import(&source, &dest).is_err());
    assert_eq!(fs::read(&dest).unwrap(), b"keep");
    assert_eq!(fs::read(&source).unwrap(), b"invalid");
}

#[test]
fn recorder_checkpoint_and_final_tail_are_readable() {
    let folder = tempfile::tempdir().unwrap();
    let dest = folder.path().join("audio.wav");
    let mut sink = Sink::new(fs::File::create(&dest).unwrap(), 44100).unwrap();
    for _ in 0..44100 {
        sink.push(0.25).unwrap();
    }
    sink.flush().unwrap();
    assert!(wav::open(&dest).unwrap().duration() > 15000);
    for _ in 0..4410 {
        sink.push(0.5).unwrap();
    }
    sink.finish().unwrap();
    assert_eq!(wav::open(&dest).unwrap().duration(), 17600);
}

#[test]
fn recording_budget_keeps_space_for_metadata() {
    assert_eq!(budget(0), 0);
    assert_eq!(budget(RESERVE + 31_999), 0);
    assert_eq!(budget(RESERVE + 32_000), 1);
    assert_eq!(budget(RESERVE + 32_000 * 60), 60);
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    assert!(recording_seconds(dir.path()).is_some());
    assert_eq!(recording_seconds(&dir.path().join("missing")), None);
}

#[test]
fn silence_warning_is_once_per_quiet_period_and_pause_resets_it() {
    let mut meter = Silence::default();
    let n = RATE as u64;
    assert!(!meter.update(0.0, 29 * n, RATE, false));
    assert!(meter.update(0.0, n, RATE, false));
    assert!(!meter.update(0.0, n, RATE, false));
    assert_eq!(meter.frames, 31 * n);
    assert!(!meter.update(10.0, n, RATE, false));
    assert_eq!(meter.frames, 0);
    assert!(!meter.update(0.0, 29 * n, RATE, false));
    assert!(!meter.update(0.0, 0, RATE, true));
    assert!(!meter.update(0.0, n, RATE, false));
    assert!(meter.update(0.0, 29 * n, RATE, false));
}

#[test]
fn sleep_gap_stops_capture_except_while_paused() {
    let a = SystemTime::now();
    let b = a + Duration::from_secs(6);
    assert!(recording_gap(a, b, false));
    assert!(!recording_gap(a, b, true));
    assert!(!recording_gap(b, a, false));
    assert!(!recording_gap(a, a + Duration::from_millis(50), false));
}

#[test]
#[ignore = "requires local ffmpeg with AAC encoder"]
fn imports_both_audio_tracks_or_rejects_unaligned_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let path = |name: &str| tmp.path().join(name);
    let make = |name: &str, delay: &str, order: [&str; 2]| {
        assert!(std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=mono:d=3",
                "-itsoffset",
                delay,
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=800:sample_rate=48000:duration=3",
                "-map",
                order[0],
                "-map",
                order[1],
                "-c:a",
                "aac"
            ])
            .arg(path(name))
            .status()
            .unwrap()
            .success());
    };
    make("a.mp4", "0", ["0:a", "1:a"]);
    make("b.mp4", "0", ["1:a", "0:a"]);
    make("offset.mp4", "1.0", ["0:a", "1:a"]);
    let mixed = |name: &str| {
        let dest = path(&format!("{name}.wav"));
        import_with_tracks(&path(name), &dest, |count| {
            assert_eq!(count, 2);
            true
        })
        .unwrap();
        let reader = wav::open(&dest).unwrap();
        assert!((reader.duration() as f64 / RATE as f64 - 3.0).abs() < 0.05);
        let data = reader
            .into_samples::<i16>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(data.iter().any(|v| v.unsigned_abs() > 1000));
        data
    };
    assert_eq!(mixed("a.mp4"), mixed("b.mp4"));
    let dest = path("out.wav");
    assert!(import_with_tracks(&path("a.mp4"), &dest, |_| false).is_err());
    assert!(!dest.exists());
    assert!(import_with_tracks(&path("offset.mp4"), &dest, |_| true).is_err());
    assert!(!dest.exists());
    assert!(std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=800:sample_rate=48000:duration=3",
            "-filter_complex",
            "[0:a]asplit=2[x][y];[y]volume=-1[z]",
            "-map",
            "[x]",
            "-map",
            "[z]",
            "-c:a",
            "aac"
        ])
        .arg(path("cancel.mp4"))
        .status()
        .unwrap()
        .success());
    assert!(import_with_tracks(&path("cancel.mp4"), &dest, |_| true)
        .unwrap_err()
        .contains("상쇄"));
    assert!(!dest.exists());
}

#[test]
fn anti_phase_stereo_does_not_import_as_silence() {
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("stereo.wav");
    let dest = folder.path().join("mono.wav");
    let mut writer = WavWriter::create(
        &original,
        WavSpec {
            channels: 2,
            ..wav::SPEC
        },
    )
    .unwrap();
    for i in 0..RATE {
        let sample = ((TAU * 800.0 * i as f32 / RATE as f32).sin() * 20000.0) as i16;
        writer.write_sample(sample).unwrap();
        writer.write_sample(-sample).unwrap();
    }
    writer.finalize().unwrap();
    assert!(import(&original, &dest).unwrap_err().contains("상쇄"));
    assert!(!dest.exists());
}

#[test]
fn partial_pcm_file_is_never_published_as_a_complete_import() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("short.wav");
    let dest = dir.path().join("normalized.wav");
    let mut writer = WavWriter::create(&original, wav::SPEC).unwrap();
    for _ in 0..RATE {
        writer.write_sample(999i16).unwrap();
    }
    writer.finalize().unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&original)
        .unwrap()
        .set_len(16_044)
        .unwrap();
    assert!(import(&original, &dest).unwrap_err().contains("불완전"));
    assert!(!dest.exists());
    assert_eq!(fs::metadata(&original).unwrap().len(), 16_044);
}
