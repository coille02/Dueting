//! Local speaker suggestions are ephemeral. Only labels confirmed in the editor
//! enter the session, meeting notes and exports.
use super::{documents, json, s, Controller, Res, Value};
use std::{
    collections::HashMap,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

const INVALID: &str = "화자 이름과 구간을 확인하세요. 이름은 40자 이내로 입력하세요.";
const CHANGED: &str = "전사문이 변경됐습니다. 화자 구분을 다시 여세요.";
const RTTM: &str = "한 녹음의 SPEAKER 구간이 있는 UTF-8 RTTM 파일을 선택하세요. 최대 1MB입니다.";
const AUDIO: &str = "이 기록의 오디오와 전사 구간을 확인하세요.";
const INSUFFICIENT: &str =
    "구분할 수 있는 목소리가 부족합니다. 인원 수를 줄이거나 직접 지정하세요.";

impl Controller {
    pub(super) fn speaker_action(&mut self, m: &Value) -> Res<()> {
        let version = documents::version(&self.current);
        if !self.has_rows()
            || s(m, "id").is_empty()
            || m["id"] != self.current["id"]
            || self.current["demo"] == true
            || m["sourceVersion"] != version
        {
            return Err(CHANGED.into());
        }
        let rows = self.current["rows"].as_array().ok_or(CHANGED)?;
        if m["action"] == "suggestSpeakers" {
            let candidates = if let Some(text) = m.get("rttm") {
                rttm(rows, text.as_str().ok_or(RTTM)?)?
            } else {
                let count = m["count"]
                    .as_u64()
                    .filter(|n| (2..=6).contains(n))
                    .ok_or(INSUFFICIENT)?;
                analyze(
                    &self.dir()?.join("audio.wav"),
                    rows,
                    count as usize,
                    &self.cancel,
                )?
            };
            self.send(
                json!({"type":"speakerSuggestions","id":m["id"],"sourceVersion":version,
                "candidates":candidates}),
            );
            return Ok(());
        }
        let labels = m["labels"]
            .as_array()
            .filter(|v| v.len() == rows.len())
            .ok_or(INVALID)?;
        for (row, item) in rows.iter().zip(labels) {
            let name = item["speaker"].as_str().ok_or(INVALID)?;
            if row["id"] != item["id"]
                || !item["overlap"].is_boolean()
                || name.chars().count() > 40
                || name.chars().any(char::is_control)
            {
                return Err(INVALID.into());
            }
        }
        let mut next = self.current.clone();
        for (row, item) in next["rows"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(labels)
        {
            let fields = row.as_object_mut().ok_or(INVALID)?;
            fields.remove("speaker");
            fields.remove("speakerOverlap");
            let name = s(item, "speaker").trim();
            if !name.is_empty() {
                fields.insert("speaker".into(), json!(name));
            }
            if item["overlap"] == true {
                fields.insert("speakerOverlap".into(), json!(true));
            }
        }
        self.save_transcript(next)?;
        self.notice("화자 표시를 저장했습니다.");
        Ok(())
    }
}

fn times(row: &Value) -> Res<(f64, f64)> {
    let start = row["start"].as_f64().ok_or(AUDIO)?;
    let end = row["end"].as_f64().ok_or(AUDIO)?;
    if start < 0.0 || end <= start {
        return Err(AUDIO.into());
    }
    Ok((start, end))
}

// Walk start/end events once. A speaker change within an ASR row is different
// from simultaneous speech. Neither receives an automatic assignment.
fn rttm(rows: &[Value], text: &str) -> Res<Vec<Value>> {
    if text.len() > 1_048_576 {
        return Err(RTTM.into());
    }
    let mut events = Vec::new();
    let mut file = None;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty() || line.starts_with(";;") {
            continue;
        }
        let f: Vec<_> = line.split_whitespace().take(8).collect();
        if f.len() != 8
            || f[0] != "SPEAKER"
            || f[7] == "<NA>"
            || f[7].chars().count() > 80
            || file.replace(f[1]).is_some_and(|prev| prev != f[1])
        {
            return Err(RTTM.into());
        }
        let start: f64 = f[3].parse().map_err(|_| RTTM)?;
        let len: f64 = f[4].parse().map_err(|_| RTTM)?;
        if start < 0.0 || len <= 0.0 || !(start + len).is_finite() {
            return Err(RTTM.into());
        }
        events.push((start, 1, f[7]));
        events.push((start + len, -1, f[7]));
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut result = Vec::with_capacity(rows.len());
    let mut active = HashMap::new();
    let mut events = events.into_iter().peekable();
    let mut last = 0.0;
    let mut has_speech = false;
    for row in rows {
        let (start, end) = times(row)?;
        if start < last {
            return Err(AUDIO.into());
        }
        last = end;
        let mut cursor = start;
        let mut sole = None;
        let (mut mixed, mut overlap, mut covered) = (false, false, 0.0);
        while cursor < end {
            while let Some((_, delta, label)) = events.next_if(|e| e.0 <= cursor) {
                let n = active.entry(label).or_insert(0);
                *n += delta;
                if *n == 0 {
                    active.remove(label);
                }
            }
            let next = events.peek().map_or(end, |e| e.0.min(end));
            if active.len() > 1 {
                overlap = true;
            }
            if let Some(&label) = active.keys().next() {
                mixed |= sole.replace(label).is_some_and(|prior| prior != label);
                covered += next - cursor;
                has_speech = true;
            }
            cursor = next;
        }
        let group = sole.filter(|_| !overlap && !mixed && covered >= (end - start) * 0.5);
        result.push(json!({"group":group,"overlap":overlap,"mixed":mixed||overlap}));
    }
    if !has_speech {
        return Err(RTTM.into());
    }
    Ok(result)
}

// Only periodic frames contribute. Use a 40 ms window sampled at 4 kHz after
// averaging, then compare pitch and two short-lag spectral shape cues.
type Voice = [f32; 3];
fn voice(samples: &[i16; 640]) -> Option<Voice> {
    let mut x = [0.0f32; 160];
    let mean = samples.iter().map(|v| *v as f32).sum::<f32>() / 640.0;
    for (point, chunk) in x.iter_mut().zip(samples.as_chunks::<4>().0) {
        *point = chunk.iter().map(|v| *v as f32).sum::<f32>() / 4.0 - mean;
    }
    if x.iter().map(|v| v * v).sum::<f32>() < 160.0 * 100.0 * 100.0 {
        return None;
    }
    let corr = |lag: usize| {
        let (mut xy, mut xx, mut yy) = (0., 0., 0.);
        for (&a, &b) in x.iter().zip(&x[lag..]) {
            xy += a * b;
            xx += a * a;
            yy += b * b;
        }
        xy / (xx * yy).sqrt().max(1.0)
    };
    let mut best = (0., 0);
    for lag in 10..=57 {
        let score = corr(lag) - lag as f32 * 0.002;
        if score > best.0 {
            best = (score, lag);
        }
    }
    (best.0 > 0.56).then(|| {
        [
            (4000.0 / best.1 as f32).ln(),
            corr(1) * 0.35,
            corr(3) * 0.25,
        ]
    })
}

fn median(points: &[Voice]) -> Voice {
    std::array::from_fn(|i| {
        let mut values: Vec<_> = points.iter().map(|p| p[i]).collect();
        values.sort_by(f32::total_cmp);
        values[values.len() / 2]
    })
}
fn distance(a: &Voice, b: &Voice) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>()
}

fn analyze(path: &Path, rows: &[Value], count: usize, cancel: &AtomicBool) -> Res<Vec<Value>> {
    let mut wav = hound::WavReader::open(path).map_err(|_| AUDIO)?;
    let spec = wav.spec();
    if (
        spec.channels,
        spec.sample_rate,
        spec.bits_per_sample,
        spec.sample_format,
    ) != (1, 16000, 16, hound::SampleFormat::Int)
    {
        return Err(AUDIO.into());
    }
    let mut features = Vec::with_capacity(rows.len());
    for row in rows {
        if cancel.load(Ordering::Relaxed) {
            return Err("화자 분석을 취소했습니다.".into());
        }
        let (start, end) = times(row)?;
        let first = (start * 16000.0).round() as u32;
        let last = (end * 16000.0).round() as u32;
        if last > wav.duration() + 1 || last.saturating_sub(first) > 16000 * 60 {
            return Err(AUDIO.into());
        }
        let mut frames = Vec::new();
        for index in (first..last.saturating_sub(640)).step_by(3200) {
            wav.seek(index).map_err(|_| AUDIO)?;
            let mut window = [0_i16; 640];
            for (slot, v) in window.iter_mut().zip(wav.samples::<i16>()) {
                *slot = v.map_err(|_| AUDIO)?;
            }
            if let Some(v) = voice(&window) {
                frames.push(v);
            }
        }
        features.push((frames.len() >= 3).then(|| median(&frames)));
    }

    let voices: Vec<_> = features.iter().flatten().copied().collect();
    if voices.len() < count {
        return Err(INSUFFICIENT.into());
    }
    let mut centers = vec![voices[0]];
    let nearest = |p: &Voice, cs: &[Voice]| {
        cs.iter()
            .enumerate()
            .map(|(i, c)| (i, distance(p, c)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
    };
    while centers.len() < count {
        let (next, d) = voices
            .iter()
            .map(|v| (v, nearest(v, &centers).1))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        if d < 0.0225 {
            return Err(INSUFFICIENT.into());
        }
        centers.push(*next);
    }
    for _ in 0..10 {
        let mut groups = vec![Vec::new(); count];
        for v in &voices {
            groups[nearest(v, &centers).0].push(*v);
        }
        for (c, g) in centers.iter_mut().zip(&groups) {
            if g.is_empty() {
                return Err(INSUFFICIENT.into());
            }
            *c = median(g);
        }
    }
    let mut result = Vec::with_capacity(rows.len());
    for feature in features {
        let group = feature.and_then(|v| {
            let (idx, d) = nearest(&v, &centers);
            let clear = centers.iter().enumerate().all(|(i, c)| {
                i == idx || (distance(c, &centers[idx]) >= 0.0225 && d * 2. < distance(c, &v))
            });
            clear.then(|| format!("화자 {}", idx + 1))
        });
        result.push(json!({"group":group}));
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: usize) -> Vec<Value> {
        (0..n)
            .map(|i| json!({"id":i,"start":i,"end":i+1,"a":"원문","text":"배포 보류"}))
            .collect()
    }

    #[test]
    fn rttm_separates_overlap_from_sequential_speakers_and_weak_coverage() {
        let text = "SPEAKER rec 1 0.0 1.5 <NA> <NA> A <NA> <NA>\n\
                    SPEAKER rec 1 1.4 1.2 <NA> <NA> B <NA> <NA>\n\
                    SPEAKER rec 1 2.6 1.5 <NA> <NA> A <NA> <NA>";
        let result = rttm(&rows(5), text).unwrap();
        assert_eq!(result[0]["group"], "A");
        assert_eq!(result[1]["overlap"], true);
        assert!(result[1]["group"].is_null());
        assert!(result[2]["overlap"] != true && result[2]["group"].is_null());
        assert_eq!(result[3]["group"], "A");
        assert!(result[4]["group"].is_null());
        for bad in [
            "",
            "SPEAKER x 1 0 NaN <NA> <NA> A",
            "SPEAKER x 1 -1 2 <NA> <NA> A",
            "SPEAKER x 1 0 1 <NA> <NA> A\nSPEAKER y 1 0 1 <NA> <NA> B",
        ] {
            assert!(rttm(&rows(2), bad).is_err());
        }
    }

    #[test]
    fn local_suggestion_separates_distinct_pitches_without_guessing_silence() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("audio.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(&file, spec).unwrap();
        for hz in [120.0, 225.0, 122.0, 220.0, 0.0] {
            for i in 0..16000 {
                wav.write_sample(
                    (9000.0 * (std::f64::consts::TAU * hz * i as f64 / 16000.0).sin()) as i16,
                )
                .unwrap();
            }
        }
        wav.finalize().unwrap();
        let cancel = AtomicBool::new(false);
        let result = analyze(&file, &rows(5), 2, &cancel).unwrap();
        assert_eq!(result[0]["group"], result[2]["group"]);
        assert_eq!(result[1]["group"], result[3]["group"]);
        assert_ne!(result[0]["group"], result[1]["group"]);
        assert!(result[0]["group"].is_string() && result[1]["group"].is_string());
        assert!(result[4]["group"].is_null());
        assert!(analyze(&file, &rows(5), 6, &cancel).is_err());
        assert!(analyze(&file, &rows(5), 2, &AtomicBool::new(true)).is_err());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn proposals_are_transient_and_only_a_valid_current_batch_can_change_labels() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Controller::new(
            dir.path().into(),
            std::sync::Arc::new(|_| {}),
            std::sync::Arc::new(false.into()),
        )
        .unwrap();
        app.begin("테스트").unwrap();
        app.current["rows"] = json!(rows(2));
        app.save().unwrap();
        let version = documents::version(&app.current);
        let id = app.current["id"].clone();
        let input = json!({"action":"suggestSpeakers","id":id,"sourceVersion":version,
            "rttm":"SPEAKER rec 1 0 2 <NA> <NA> S1 <NA> <NA>"});
        app.dispatch(&input).unwrap();
        assert!(app.current["rows"][0].get("speaker").is_none());
        let mut msg = json!({"action":"saveSpeakers","id":id,"sourceVersion":version,
            "labels":[{"id":0,"speaker":"김 담당","overlap":false},{"id":1,"speaker":"","overlap":true}]});
        for key in ["id", "sourceVersion"] {
            let mut stale = msg.clone();
            stale[key] = json!("old");
            assert!(app.dispatch(&stale).is_err());
        }
        for bad in [json!("김\n담당"), json!("가".repeat(41)), json!(false)] {
            let mut req = msg.clone();
            req["labels"][1]["speaker"] = bad;
            assert!(app.dispatch(&req).is_err());
            assert_eq!(app.current["rows"], json!(rows(2)));
        }
        app.dispatch(&msg).unwrap();
        let saved = app.load(id.as_str().unwrap()).unwrap();
        assert_eq!(saved["rows"][0]["speaker"], "김 담당");
        assert_eq!(saved["rows"][1]["speakerOverlap"], true);
        assert!(saved["rows"][1].get("speaker").is_none());
        assert_eq!(saved["rows"][0]["text"], "배포 보류");
        assert!(app.dispatch(&msg).is_err());
        msg["sourceVersion"] = json!(documents::version(&app.current));
        msg["labels"][0]["speaker"] = json!("");
        app.dispatch(&msg).unwrap();
        assert!(app.current["rows"][0].get("speaker").is_none());
    }
}
