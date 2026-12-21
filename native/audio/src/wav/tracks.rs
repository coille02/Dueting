use super::*;
use std::{
    io::{Read, Seek, SeekFrom},
    ops::Range,
};
use symphonia::core::formats::FormatReader;

pub(super) const UNSUPPORTED: &str = "오디오 트랙을 동기화할 수 없습니다. 모든 화자의 소리를 한 트랙으로 합쳐 WAV로 내보낸 후 다시 가져오세요.";

// Symphonia gives MP4 packet times before movie edits. A delayed participant
// can have the same first timestamp as the host. Check edits before mixing.
pub(super) fn check_edits(source: &Path, audio_count: usize) -> Result<(), String> {
    let mut file = File::open(source).map_err(|_| READ)?;
    let mut head = [0; 8];
    file.read_exact(&mut head).map_err(|_| READ)?;
    if !matches!(&head[4..8], b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free")
        && !source.extension().is_some_and(|ext| {
            ["mov", "mp4", "m4a"]
                .iter()
                .any(|x| ext.eq_ignore_ascii_case(x))
        })
    {
        return Ok(());
    }
    let size = file.metadata().map_err(|_| READ)?.len();
    let movie = boxes(&mut file, 0..size, b"moov")?
        .pop()
        .ok_or(UNSUPPORTED)?;
    let mut edits = Vec::new();
    for track in boxes(&mut file, movie, b"trak")? {
        let media = boxes(&mut file, track.clone(), b"mdia")?
            .pop()
            .ok_or(UNSUPPORTED)?;
        let handler = boxes(&mut file, media, b"hdlr")?.pop().ok_or(UNSUPPORTED)?;
        if &read::<12>(&mut file, &handler)?[8..] != b"soun" {
            continue;
        }
        if audio_count > 1 {
            let edit = boxes(&mut file, track, b"edts")?.pop();
            let bytes = match edit {
                None => vec![],
                Some(range) => {
                    let list = boxes(&mut file, range, b"elst")?.pop().ok_or(UNSUPPORTED)?;
                    let header = read::<8>(&mut file, &list)?;
                    if header[4..] != 1_u32.to_be_bytes() {
                        return Err(UNSUPPORTED.into());
                    }
                    match header[0] {
                        0 => read::<20>(&mut file, &list)?.to_vec(),
                        1 => read::<28>(&mut file, &list)?.to_vec(),
                        _ => return Err(UNSUPPORTED.into()),
                    }
                }
            };
            edits.push(bytes);
        } else {
            edits.push(vec![]);
        }
    }
    if edits.len() != audio_count || edits.windows(2).any(|pair| pair[0] != pair[1]) {
        return Err(UNSUPPORTED.into());
    }
    Ok(())
}

fn read<const N: usize>(f: &mut File, range: &Range<u64>) -> Result<[u8; N], String> {
    if range.end.saturating_sub(range.start) < N as u64 {
        return Err(UNSUPPORTED.into());
    }
    let mut bytes = [0; N];
    f.seek(SeekFrom::Start(range.start))
        .and_then(|_| f.read_exact(&mut bytes))
        .map_err(|_| UNSUPPORTED)?;
    Ok(bytes)
}

// Only walk immediate box headers. Never buffer media payloads.
fn boxes(f: &mut File, mut range: Range<u64>, tag: &[u8; 4]) -> Result<Vec<Range<u64>>, String> {
    let mut found = vec![];
    for _ in 0..4096 {
        if range.is_empty() {
            return Ok(found);
        }
        let header = read::<8>(f, &range)?;
        let (width, size) = match u32::from_be_bytes(header[..4].try_into().unwrap()) {
            0 => (8, range.end - range.start),
            1 => (
                16,
                u64::from_be_bytes(read::<8>(f, &(range.start + 8..range.end))?),
            ),
            n => (8, u64::from(n)),
        };
        if size < width || size > range.end - range.start {
            return Err(UNSUPPORTED.into());
        }
        if &header[4..] == tag {
            found.push(range.start + width..range.start + size);
            if tag == b"moov" {
                return Ok(found);
            }
            if found.len() > 128 {
                return Err(UNSUPPORTED.into());
            }
        }
        range.start += size;
    }
    Err(UNSUPPORTED.into())
}

pub(super) fn mix(format: &mut dyn FormatReader, output: File, ids: &[u32]) -> Result<(), String> {
    if ids.len() > 8 {
        return Err(UNSUPPORTED.into());
    }
    let mut tracks = format.tracks().iter().filter(|t| ids.contains(&t.id));
    let first = &tracks.next().ok_or(UNSUPPORTED)?.codec_params;
    let rate = first.sample_rate.ok_or(UNSUPPORTED)?;
    let base = first.time_base.ok_or(UNSUPPORTED)?;
    if base.denom == 0
        || base.numer == 0
        || tracks.any(|t| {
            t.codec_params.sample_rate != Some(rate) || t.codec_params.time_base != Some(base)
        })
    {
        return Err(UNSUPPORTED.into());
    }
    let mut decoders = format
        .tracks()
        .iter()
        .filter(|t| ids.contains(&t.id))
        .map(|t| {
            symphonia::default::get_codecs()
                .make(&t.codec_params, &Default::default())
                .map_err(|_| UNSUPPORTED)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut writer = Sink::new(output, rate)?;
    let mut power = MixPower::default();
    let mut sum = Vec::new();
    let mut seen = 0u16;
    let mut timestamp = 0;
    let mut frames = 0u128;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(UNSUPPORTED.into()),
        };
        let Some(index) = ids.iter().position(|id| *id == packet.track_id()) else {
            continue;
        };
        if seen == 0 {
            timestamp = packet.ts;
            let pos = u128::from(timestamp) * u128::from(base.numer) * u128::from(rate)
                / u128::from(base.denom);
            // Some containers round packet positions to whole milliseconds.
            if pos.abs_diff(frames) > u128::from(rate) / 500 {
                return Err(UNSUPPORTED.into());
            }
        }
        if timestamp != packet.ts || seen & (1 << index) != 0 {
            return Err(UNSUPPORTED.into());
        }
        let data = decoders[index].decode(&packet).map_err(|_| UNSUPPORTED)?;
        let spec = *data.spec();
        let channels = spec.channels.count();
        if channels == 0
            || spec.rate != rate
            || data.capacity().saturating_mul(channels) > 1_048_576
        {
            return Err(UNSUPPORTED.into());
        }
        let mut samples = SampleBuffer::<f32>::new(data.capacity() as u64, spec);
        samples.copy_interleaved_ref(data);
        let mono = samples.samples().chunks_exact(channels);
        if seen == 0 {
            sum.resize(mono.len(), 0.0);
        }
        if mono.len() != sum.len() {
            return Err(UNSUPPORTED.into());
        }
        for (sample, parts) in sum.iter_mut().zip(mono) {
            *sample += power.channels(parts);
        }
        seen |= 1 << index;
        if seen.count_ones() as usize == ids.len() {
            frames += sum.len() as u128;
            for sample in sum.drain(..) {
                power.write(&mut writer, sample / ids.len() as f32)?;
            }
            seen = 0;
        }
    }
    if seen != 0 {
        return Err(UNSUPPORTED.into());
    }
    power.check(ids.len())?;
    writer.finish()
}
