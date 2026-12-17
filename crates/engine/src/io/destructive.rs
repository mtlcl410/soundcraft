//! Destructive recording: a take written into the audio files already under it, in place.
//!
//! [`overwrite_source`] writes part of a recorded take into an existing uncompressed WAV file
//! without changing its length, format or other chunks. [`record_destructive`] places a whole
//! record pass that way: where an audio clip lies under the record range and its file can be
//! written, the take replaces that part of the file (every clip that plays it now plays the new
//! audio; past the clip's end the file and the clip grow) and no undo step is added; where no
//! clip lies under the range a new file and clip are recorded, with no undo step either. Where a
//! clip under the range can't be written, that track's take is a normal take instead, in one
//! undo step.

use super::record::{Recording, decode_take};
use super::{
    Arc, AudioBuffer, Clip, Engine, EngineError, FileFormat, OsStr, Path, PathBuf, Range, Result, Samples, Source, SourceAudio, SourceId, TrackId,
    add_source, canonical_path, extend_file_at, file_len, overwrite_file_at, read_file_at, remove_file, stored_path,
};
use craft_audio::pcm_export::{PcmContainer, SampleFormat, encode};

/// What [`record_destructive`] did with a record pass.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DestructiveTake {
    /// Clips whose audio file now holds the take where they lie under the record range.
    pub written: usize,
    /// New clips where no clip lay under the range: part of the pass, with no undo step.
    pub added: Vec<soundcraft_model::ClipId>,
    /// Clips of the takes placed as normal takes (one undo step, "Record"): over clips whose file
    /// could not be written, and everywhere else on the same track the take was not written in
    /// place.
    pub placed: Vec<soundcraft_model::ClipId>,
    /// How many tracks' takes were placed as normal takes.
    pub normal_takes: usize,
    /// Why parts of the range were placed as new clips instead, or not recorded at all.
    pub problems: Vec<String>,
}

/// Where the sample data of an uncompressed WAV file lies, and how it is stored.
#[derive(Debug, Clone, Copy, PartialEq)]
struct WavLayout {
    data_off: u64,
    frames: u64,
    channels: usize,
    rate: u32,
    format: SampleFormat,
    /// Bytes after the audio data chunk (and its pad byte): chunks kept after it.
    tail: u64,
    /// Whether the file can grow in place: a RIFF (not RF64) file whose audio data is a whole
    /// number of frames, with at most [`MAX_TAIL`] bytes of chunks after it (moved past the
    /// longer audio data).
    growable: bool,
}

/// The most bytes of chunks after the audio data a file may have to grow in place.
const MAX_TAIL: u64 = 16 << 20;

impl WavLayout {
    fn frame_bytes(&self) -> u64 {
        self.channels as u64 * self.format.bytes() as u64
    }
}

fn le16(b: &[u8], o: usize) -> u16 {
    b.get(o..o + 2).and_then(|s| s.try_into().ok()).map_or(0, u16::from_le_bytes)
}

fn le32(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).and_then(|s| s.try_into().ok()).map_or(0, u32::from_le_bytes)
}

fn le64(b: &[u8], o: usize) -> u64 {
    b.get(o..o + 8).and_then(|s| s.try_into().ok()).map_or(0, u64::from_le_bytes)
}

/// The layout of the WAV (RIFF or RF64) file at `path`, read from its chunk headers. Only 16, 24
/// and 32-bit integer and 32-bit float sample data can be written in place.
fn wav_layout(path: &Path) -> Result<WavLayout> {
    let bad = |why: &str| EngineError::Io(format!("{}: {why}", path.display()));
    let len = file_len(path)?;
    let head = read_file_at(path, 0, 12)?;
    if head.len() < 12 || !matches!(&head[0..4], b"RIFF" | b"RF64") || &head[8..12] != b"WAVE" {
        return Err(bad("not a WAV file"));
    }
    let rf64 = &head[0..4] == b"RF64";
    let (mut fmt, mut data, mut ds64) = (None, None, None);
    let mut data_end = len;
    let mut pos: u64 = 12;
    for _ in 0..1 << 16 {
        let Some(body) = pos.checked_add(8).filter(|b| *b <= len) else { break };
        let hdr = read_file_at(path, pos, 8)?;
        let (id, mut clen) = (hdr.get(0..4).unwrap_or_default(), u64::from(le32(&hdr, 4)));
        let rest = len - body;
        if id == b"data" {
            if clen == 0xFFFF_FFFF {
                clen = ds64.unwrap_or(rest);
            }
            clen = clen.min(rest);
            data = Some((body, clen));
            data_end = (body + clen + (clen & 1)).min(len);
        } else if clen > rest {
            break;
        } else if id == b"fmt " && clen >= 16 {
            let b = read_file_at(path, body, 40.min(clen as usize))?;
            let mut tag = le16(&b, 0);
            if tag == 0xFFFE && b.len() >= 26 {
                tag = le16(&b, 24);
            }
            fmt = Some((tag, le16(&b, 2), le32(&b, 4), le16(&b, 14)));
        } else if id == b"ds64" && clen >= 16 {
            ds64 = Some(le64(&read_file_at(path, body + 8, 8)?, 0));
        }
        pos = body.saturating_add(clen).saturating_add(clen & 1);
    }
    let (tag, channels, rate, bits) = fmt.ok_or_else(|| bad("no format chunk"))?;
    let (data_off, data_len) = data.ok_or_else(|| bad("no audio data"))?;
    let format = match (tag, bits) {
        (1, 16) => SampleFormat::Int16,
        (1, 24) => SampleFormat::Int24,
        (1, 32) => SampleFormat::Int32,
        (3, 32) => SampleFormat::Float32,
        _ => return Err(bad("only 16, 24 or 32-bit integer and 32-bit float audio can be written in place")),
    };
    if channels == 0 || rate == 0 {
        return Err(bad("no channels or no sample rate"));
    }
    let tail = len - data_end;
    let mut layout = WavLayout { data_off, frames: 0, channels: usize::from(channels), rate, format, tail, growable: false };
    layout.frames = data_len / layout.frame_bytes();
    layout.growable = !rf64 && data_len % layout.frame_bytes() == 0 && tail <= MAX_TAIL;
    Ok(layout)
}

/// One stored sample as a float, as the decoder reads it.
fn sample(b: &[u8], format: SampleFormat) -> f32 {
    match (format, b) {
        (SampleFormat::Int16, &[a, b]) => f32::from(i16::from_le_bytes([a, b])) / 32_768.0,
        (SampleFormat::Int24, &[a, b, c]) => (i32::from_le_bytes([0, a, b, c]) >> 8) as f32 / 8_388_608.0,
        (SampleFormat::Int32, &[a, b, c, d]) => i32::from_le_bytes([a, b, c, d]) as f32 / 2_147_483_648.0,
        (SampleFormat::Float32, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]),
        _ => 0.0,
    }
}

/// `n` frames of the file from frame `at`, one vector per channel.
fn read_frames(path: &Path, l: &WavLayout, at: u64, n: usize) -> Result<Vec<Vec<f32>>> {
    let bytes = read_file_at(path, l.data_off + at * l.frame_bytes(), n * l.frame_bytes() as usize)?;
    let width = l.format.bytes();
    let mut out = vec![Vec::with_capacity(n); l.channels];
    for (i, b) in bytes.chunks_exact(width).enumerate() {
        out[i % l.channels].push(sample(b, l.format));
    }
    for ch in &mut out {
        ch.resize(n, 0.0);
    }
    Ok(out)
}

/// Write `frames` (one vector per channel, all as long) into the file from frame `at`.
fn write_frames(path: &Path, l: &WavLayout, at: u64, frames: &[Vec<f32>]) -> Result<()> {
    let n = frames.first().map_or(0, Vec::len);
    if frames.len() != l.channels || at.saturating_add(n as u64) > l.frames {
        return Err(EngineError::Io(format!("{}: the take does not fit the file", path.display())));
    }
    let interleaved: Vec<f32> = (0..n).flat_map(|i| frames.iter().map(move |ch| ch[i])).collect();
    let mut bytes = Vec::new();
    encode(PcmContainer::Wav, &interleaved, l.format, &mut bytes);
    overwrite_file_at(path, l.data_off + at * l.frame_bytes(), &bytes)
}

/// Write `frames` (one vector per channel, all as long) into the file from frame `at`, lengthening
/// the file (and its audio data chunk) when they reach past its end; chunks after the audio data
/// are moved past the new end, unchanged. The file must be [`WavLayout::growable`] for that;
/// returns its new layout.
fn write_frames_growing(path: &Path, l: &WavLayout, at: u64, frames: &[Vec<f32>]) -> Result<WavLayout> {
    let n = frames.first().map_or(0, Vec::len) as u64;
    let end = at.saturating_add(n);
    if end <= l.frames {
        write_frames(path, l, at, frames)?;
        return Ok(*l);
    }
    let too_long = l.data_off.saturating_add(end.saturating_mul(l.frame_bytes())).saturating_add(1).saturating_add(l.tail) > u64::from(u32::MAX);
    if frames.len() != l.channels || at > l.frames || !l.growable || too_long {
        return Err(EngineError::Io(format!("{}: the file can't be lengthened in place", path.display())));
    }
    let old_len = l.frames * l.frame_bytes();
    let tail = if l.tail > 0 { read_file_at(path, l.data_off + old_len + (old_len & 1), l.tail as usize)? } else { Vec::new() };
    let interleaved: Vec<f32> = (0..n as usize).flat_map(|i| frames.iter().map(move |ch| ch[i])).collect();
    let mut bytes = Vec::new();
    encode(PcmContainer::Wav, &interleaved, l.format, &mut bytes);
    let data_len = end * l.frame_bytes();
    if data_len % 2 == 1 {
        bytes.push(0);
    }
    bytes.extend_from_slice(&tail);
    extend_file_at(path, l.data_off + at * l.frame_bytes(), &bytes)?;
    let total = l.data_off + data_len + (data_len & 1) + l.tail;
    overwrite_file_at(path, 4, &u32::try_from(total - 8).unwrap_or(u32::MAX).to_le_bytes())?;
    overwrite_file_at(path, l.data_off - 4, &u32::try_from(data_len).unwrap_or(u32::MAX).to_le_bytes())?;
    Ok(WavLayout { frames: end, ..*l })
}

/// Blend `new` into `old` over its first and last `xf` frames with a linear crossfade: the first
/// frame is still mostly the old audio, the last ones fade back to it. `xf` is at most half of
/// `new`, so the two fades never overlap.
fn crossfade_edges(new: &mut [Vec<f32>], head: &[Vec<f32>], tail: &[Vec<f32>], xf: usize) {
    for ((ch, h), t) in new.iter_mut().zip(head).zip(tail) {
        let n = ch.len();
        for i in 0..xf.min(n / 2) {
            let w = (i + 1) as f32 / (xf + 1) as f32;
            ch[i] = h[i] * (1.0 - w) + ch[i] * w;
            let j = n - 1 - i;
            let k = t.len().saturating_sub(1 + i);
            ch[j] = t.get(k).copied().unwrap_or(0.0) * (1.0 - w) + ch[j] * w;
        }
    }
}

/// Write the frames `take_range` of the take file at `take_path` into the existing WAV file at
/// `path`, from its frame `at_frame`, in place: the file keeps its length, sample format and
/// other chunks. The take is read at the file's sample rate (converted when it was recorded at
/// another), and must have the file's channel count. With `crossfade_frames` above 0 the take
/// fades in from the old audio over its first that many frames and back out over its last ones
/// (linear; at most half the written length each). Only 16, 24 and 32-bit integer and 32-bit
/// float WAV files can be written. What would reach past the end of the take or of the file is
/// left out; returns how many frames were written.
pub fn overwrite_source(path: &Path, at_frame: u64, take_path: &Path, take_range: Range, crossfade_frames: u64) -> Result<u64> {
    let layout = wav_layout(path)?;
    let (take, _) = decode_take(take_path, layout.rate)?;
    if usize::from(take.num_channels()) != layout.channels {
        return Err(EngineError::Io(format!("{}: the take has {} channel(s), the file {}", path.display(), take.num_channels(), layout.channels)));
    }
    if at_frame >= layout.frames {
        return Err(EngineError::Io(format!("{}: frame {at_frame} is past the end of the file", path.display())));
    }
    let from = usize::try_from(take_range.start.max(0)).unwrap_or(usize::MAX).min(take.frames());
    let to = usize::try_from(take_range.end.max(0)).unwrap_or(usize::MAX).min(take.frames());
    let n = to.saturating_sub(from).min(usize::try_from(layout.frames - at_frame).unwrap_or(usize::MAX));
    if n == 0 {
        return Ok(0);
    }
    let mut frames: Vec<Vec<f32>> = take.channels.iter().map(|ch| ch[from..from + n].to_vec()).collect();
    let xf = usize::try_from(crossfade_frames).unwrap_or(usize::MAX).min(n / 2);
    if xf > 0 {
        let head = read_frames(path, &layout, at_frame, xf)?;
        let tail = read_frames(path, &layout, at_frame + (n - xf) as u64, xf)?;
        crossfade_edges(&mut frames, &head, &tail, xf);
    }
    write_frames(path, &layout, at_frame, &frames)?;
    Ok(n as u64)
}

/// The WAV file a destructive write of one source goes into, and its layout.
struct Target(PathBuf, WavLayout);

/// Why the file of source `src` can't take a destructive write, or where the write goes. The file
/// must be an uncompressed WAV at the session's sample rate with `channels` channels, inside the
/// session's folder or one of `take_dirs` (where this pass recorded): a file kept elsewhere may
/// belong to other projects and is never changed. Audio not saved in a file yet (imported, or
/// converted, and not saved since) has no file of the session to write into.
fn target(e: &Engine, src: SourceId, channels: usize, take_dirs: &[PathBuf]) -> std::result::Result<Target, String> {
    let s = e.session();
    let (Some(source), Some(audio)) = (s.source(src), s.pool.get(src)) else { return Err("its audio is not loaded".into()) };
    if usize::from(audio.buffer.num_channels()) != channels {
        return Err("its file has another channel count than the track".into());
    }
    if source.unsaved {
        return Err("its audio is not saved in the session's folder yet".into());
    }
    let session_dir = e.path.as_deref().and_then(|p| Path::new(p).parent()).map(Path::to_path_buf);
    let path = match &e.path {
        Some(p) => stored_path(&source.path, Path::new(p))?,
        None => PathBuf::from(&source.path),
    };
    let file = canonical_path(&path).map_err(|_| "its file was not found".to_string())?;
    let inside = session_dir.iter().chain(take_dirs).filter_map(|d| canonical_path(d).ok()).any(|d| file.starts_with(d));
    if !inside {
        return Err("its file is kept outside the session's folder".into());
    }
    let layout = wav_layout(&file).map_err(|_| "its file is not an uncompressed WAV file".to_string())?;
    if layout.rate != s.sample_rate.hz() {
        return Err("its file is at another sample rate than the session".into());
    }
    if layout.channels != channels {
        return Err("its file has another channel count than the track".into());
    }
    if layout.frames != audio.frames() as u64 {
        return Err("its file no longer matches the audio the session plays".into());
    }
    Ok(Target(file, layout))
}

/// One file of a take: its audio at the session's rate and the span of the take it holds.
struct Part {
    path: PathBuf,
    audio: AudioBuffer,
    resampled: bool,
    span: Range,
}

/// `n` frames of the take from its frame `from`, one vector per channel (silence past its end).
fn take_frames(parts: &[Part], channels: usize, from: Samples, n: usize) -> Vec<Vec<f32>> {
    let mut out = vec![vec![0.0; n]; channels];
    let want = Range::new(from, from.saturating_add(n as Samples));
    for part in parts {
        let Some(piece) = want.intersect(&part.span) else { continue };
        for (ch, dst) in out.iter_mut().enumerate() {
            let Some(src) = part.audio.channels.get(ch) else { continue };
            let (a, b) = ((piece.start - part.span.start) as usize, (piece.end - part.span.start) as usize);
            let at = (piece.start - from) as usize;
            if let (Some(s), Some(d)) = (src.get(a..b), dst.get_mut(at..at + (b - a))) {
                d.copy_from_slice(s);
            }
        }
    }
    out
}

/// Write `frames` into source `src` from its frame `from`: into its file first, then into its
/// decoded audio, in the session and its whole history. With `grow` set, frames reaching past the
/// end of the source lengthen it (its file and its audio); otherwise, or when the file can't grow
/// in place, only what fits is written. Returns how many frames were written.
fn write_source_at(e: &mut Engine, src: SourceId, target: &Target, from: usize, mut frames: Vec<Vec<f32>>, grow: bool) -> Result<usize> {
    let Some(audio) = e.session().pool.get(src).cloned() else { return Ok(0) };
    let Target(path, layout) = target;
    let room = if grow && layout.growable { usize::MAX } else { audio.frames().saturating_sub(from) };
    let n = frames.first().map_or(0, Vec::len).min(room);
    if from > audio.frames() {
        return Ok(0);
    }
    for ch in &mut frames {
        ch.truncate(n);
    }
    if n == 0 {
        return Ok(0);
    }
    write_frames_growing(path, layout, from as u64, &frames)?;
    let mut buf = audio.buffer.clone();
    for (dst, new) in buf.channels.iter_mut().zip(&frames) {
        if dst.len() < from + n {
            dst.resize(from + n, 0.0);
        }
        dst[from..from + n].copy_from_slice(new);
    }
    e.replace_source_audio(src, Arc::new(SourceAudio::new(buf)));
    Ok(n)
}

/// The parts of `range` that `covered` (sorted or not) leaves free.
fn gaps(range: Range, mut covered: Vec<Range>) -> Vec<Range> {
    covered.sort_by_key(|r| r.start);
    let mut out = Vec::new();
    let mut at = range.start;
    for c in covered {
        if c.start > at {
            out.push(Range::new(at, c.start.min(range.end)));
        }
        at = at.max(c.end);
    }
    if at < range.end {
        out.push(Range::new(at, range.end));
    }
    out.retain(|r| !r.is_empty());
    out
}

/// A new clip of a destructive pass: where it goes, and whether it is part of a normal take (a
/// track where a clip could not be written: undoable) or lies over nothing (part of the pass, not
/// undoable).
struct NewPiece {
    track: TrackId,
    range: Range,
    normal: bool,
}

/// `ranges` sorted, with the ones that touch or overlap joined.
fn joined(mut ranges: Vec<Range>) -> Vec<Range> {
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range> = Vec::new();
    for r in ranges.into_iter().filter(|r| !r.is_empty()) {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// Place a record pass destructively, as [`super::place_recording`] places a normal one: within
/// the punch range when the plan has one, with hard cuts at its edges. On each track, every audio
/// clip of the playlist shown that lies under the record range has that part of its file
/// overwritten with the take, in place; where the range goes on past the clip's end (up to the
/// next clip), the same file is lengthened and the same clip extended. Every clip that plays the
/// file plays the new audio. Where no clip lies under the range, a new file and clip are recorded
/// as in a normal take. None of this makes an undo step, and it reaches every Undo and Redo step
/// too, so no step takes it back out. Where a clip's file can't be written (kept outside the
/// session's folder, not saved there yet, compressed, at another rate or channel count, or
/// played with a speed change), the file is left alone and the track's take is a normal take:
/// over that clip, past its end and wherever else on the track it was not written in place, it is
/// placed as in a normal recording, joined where it is continuous, and all of it is one "Record"
/// undo step. A take file nothing is placed from is removed.
pub fn record_destructive(e: &mut Engine, plan: &Recording, takes: Vec<(TrackId, PathBuf)>) -> DestructiveTake {
    let hz = e.session().sample_rate.hz();
    // Where the take's first sample belongs on the timeline: its placement offset before the
    // record start (after it when negative).
    let origin = plan.start.saturating_sub(plan.placement_offset);
    let mut tracks: Vec<(TrackId, Vec<PathBuf>)> = Vec::new();
    for (tid, path) in takes {
        match tracks.iter_mut().find(|(t, _)| *t == tid) {
            Some((_, files)) => files.push(path),
            None => tracks.push((tid, vec![path])),
        }
    }
    let mut out = DestructiveTake::default();
    let mut rest: Vec<(Vec<Part>, Vec<NewPiece>)> = Vec::new();
    let mut extended: Vec<(TrackId, soundcraft_model::ClipId, Samples, Samples)> = Vec::new();
    for (tid, paths) in tracks {
        let mut parts = Vec::new();
        let mut len: Samples = 0;
        for path in &paths {
            match decode_take(path, hz) {
                Ok((audio, resampled)) => {
                    let n = Samples::try_from(audio.frames()).unwrap_or(0);
                    parts.push(Part { path: path.clone(), audio, resampled, span: Range::new(len, len.saturating_add(n)) });
                    len = len.saturating_add(n);
                }
                Err(err) => {
                    out.problems.push(err.to_string());
                    break;
                }
            }
        }
        let recorded = Range::new(origin, origin.saturating_add(len));
        // A take that began before the record start was heard is cut at the start, as a normal
        // take is (see `kept_spans`).
        let crop = plan.punch.or_else(|| (plan.placement_offset > 0).then(|| Range::new(plan.start, Samples::MAX)));
        let range = match crop {
            Some(p) => recorded.intersect(&p),
            None => Some(recorded).filter(|r| !r.is_empty()),
        };
        let Some((range, channels, under)) = range.and_then(|range| {
            let t = e.session().track(tid)?;
            let starts: Vec<Samples> = t.clips().iter().map(|c| c.start).collect();
            let under: Vec<_> = t
                .clips()
                .iter()
                .filter_map(|c| {
                    let piece = c.range().intersect(&range)?;
                    // Past the clip's end, the clip grows up to the next clip or the range's end.
                    let next = starts.iter().copied().filter(|s| *s >= c.range().end).min().unwrap_or(Samples::MAX);
                    let end = if c.range().end < range.end { range.end.min(next) } else { piece.end };
                    Some((c.id, c.name.clone(), c.source()?, c.source_offset(), c.start, c.range().end, Range::new(piece.start, end), c.stretch))
                })
                .collect();
            Some((range, t.channels(), under))
        }) else {
            remove_parts(&paths);
            continue;
        };
        let take_dirs: Vec<PathBuf> = paths.iter().filter_map(|p| p.parent().map(Path::to_path_buf)).collect();
        let (mut covered, mut refused) = (Vec::new(), Vec::new());
        for (cid, name, src, offset, clip_start, clip_end, piece, stretch) in under {
            let t = if stretch == 1.0 { target(e, src, channels, &take_dirs) } else { Err("it plays with a speed change".into()) };
            let t = match t {
                Ok(t) => t,
                Err(why) => {
                    out.problems.push(format!("{name} wasn't overwritten: {why}"));
                    refused.push(Range::new(piece.start, piece.end.min(clip_end)));
                    continue;
                }
            };
            let n = usize::try_from(piece.len()).unwrap_or(0);
            let frames = take_frames(&parts, channels, piece.start - origin, n);
            let from = usize::try_from(offset.saturating_add(piece.start - clip_start).max(0)).unwrap_or(0);
            match write_source_at(e, src, &t, from, frames, piece.end > clip_end) {
                Ok(written) if written > 0 => {
                    let end = piece.start.saturating_add(written as Samples);
                    covered.push(Range::new(piece.start, end));
                    if end > clip_end {
                        extended.push((tid, cid, clip_start, end - clip_start));
                    } else if piece.end > clip_end {
                        out.problems.push(format!("{name}: its file can't be lengthened in place; the rest of the take was placed as a new clip"));
                    }
                    out.written += 1;
                }
                Ok(_) => {}
                Err(err) => {
                    out.problems.push(format!("{name} wasn't overwritten: {err}"));
                    refused.push(Range::new(piece.start, piece.end.min(clip_end)));
                }
            }
        }
        // A clip that could not be written makes the track's take a normal take: what is not
        // written in place goes into the undo step, past the clip's end and over nothing too.
        let normal = !refused.is_empty();
        let free = gaps(range, covered);
        let pieces: Vec<NewPiece> = if normal {
            out.normal_takes += 1;
            joined(free.into_iter().chain(refused).collect()).into_iter().map(|r| NewPiece { track: tid, range: r, normal: true }).collect()
        } else {
            free.into_iter().map(|r| NewPiece { track: tid, range: r, normal: false }).collect()
        };
        if pieces.is_empty() {
            remove_parts(&paths);
        } else {
            rest.push((parts, pieces));
        }
    }

    // Clips extended past their end, and new clips where nothing lay under the range: part of the
    // pass, so in the session and in every Undo and Redo step, with no undo step of their own.
    e.reserve_ids_past_history();
    let mut added: Vec<(Source, Arc<SourceAudio>, Vec<(TrackId, Clip)>)> = Vec::new();
    let mut later: Vec<(Part, Option<SourceId>, Vec<(TrackId, Range)>)> = Vec::new();
    for (parts, pieces) in rest {
        for part in parts {
            let (mut free, mut over) = (Vec::new(), Vec::new());
            for p in &pieces {
                if let Some(r) = Range::new(p.range.start - origin, p.range.end - origin).intersect(&part.span) {
                    if p.normal { over.push((p.track, r)) } else { free.push((p.track, r)) }
                }
            }
            if free.is_empty() && over.is_empty() {
                remove_parts(std::slice::from_ref(&part.path));
                continue;
            }
            let mut src = None;
            if !free.is_empty() {
                let (id, clips) = place_part(e.session_mut(), &part, origin, &free);
                let s = e.session();
                let (Some(source), Some(audio)) = (s.source(id).cloned(), s.pool.get(id).cloned()) else { continue };
                out.added.extend(clips.iter().map(|(_, c)| c.id));
                added.push((source, audio, clips));
                src = Some(id);
            }
            if !over.is_empty() {
                later.push((part, src, over));
            }
        }
    }
    for (tid, cid, _, length) in &extended {
        if let Some(c) = e.session_mut().track_mut(*tid).and_then(|t| t.playlist_mut()).and_then(|pl| pl.clips.iter_mut().find(|c| c.id == *cid)) {
            c.length = *length;
        }
    }
    if !added.is_empty() || !extended.is_empty() {
        e.apply_to_history(|doc| {
            for (tid, cid, start, length) in &extended {
                let Some(clip) = doc.track(*tid).and_then(|t| t.clips().iter().find(|c| c.id == *cid && c.start == *start)).cloned() else {
                    continue;
                };
                crate::edit::place_clip(doc, *tid, Clip { length: (*length).max(clip.length), ..clip });
            }
            for (source, audio, clips) in &added {
                if doc.source(source.id).is_none() {
                    doc.sources.push(source.clone());
                    doc.pool.insert(source.id, Arc::clone(audio));
                }
                for (tid, clip) in clips {
                    if doc.track(*tid).is_some() {
                        crate::edit::place_clip(doc, *tid, clip.clone());
                    }
                }
            }
        });
    }

    // On tracks where a clip could not be written, the take is a normal take: one undo step.
    let before = e.session_arc();
    for (part, src, over) in later {
        let s = e.session_mut();
        let ids = match src {
            Some(src) => over.iter().map(|(tid, r)| place_piece(s, &part, src, origin, *tid, *r)).collect(),
            None => place_part(s, &part, origin, &over).1.into_iter().map(|(_, c)| c.id).collect::<Vec<_>>(),
        };
        out.placed.extend(ids);
    }
    if !out.placed.is_empty() {
        e.push_undo("Record", before);
    }
    out
}

/// Add take file `part` as a source of `s` and a clip of it for each `(track, range of the take)`.
fn place_part(s: &mut soundcraft_model::Session, part: &Part, start: Samples, pieces: &[(TrackId, Range)]) -> (SourceId, Vec<(TrackId, Clip)>) {
    let name = part.path.file_stem().and_then(OsStr::to_str).unwrap_or("Take").to_string();
    let src = add_source(s, &name, part.audio.clone(), Some(&part.path.to_string_lossy()), FileFormat::Wav);
    if let Some(x) = s.sources.last_mut() {
        x.unsaved = part.resampled;
    }
    let mut clips = Vec::new();
    for (tid, r) in pieces {
        let cid = place_piece(s, part, src, start, *tid, *r);
        if let Some(c) = s.track(*tid).and_then(|t| t.clips().iter().find(|c| c.id == cid)) {
            clips.push((*tid, c.clone()));
        }
    }
    (src, clips)
}

/// Place the frames `r` of take file `part` (source `src`) on track `tid`, the take starting at
/// `start` on the timeline.
fn place_piece(s: &mut soundcraft_model::Session, part: &Part, src: SourceId, start: Samples, tid: TrackId, r: Range) -> soundcraft_model::ClipId {
    let name = part.path.file_stem().and_then(OsStr::to_str).unwrap_or("Take").to_string();
    let cid = s.new_clip_id();
    let clip = Clip::audio(cid, name.as_str(), src, r.start - part.span.start, start + r.start, r.len());
    crate::edit::place_clip(s, tid, clip);
    cid
}

/// The file a track punches into with DestructivePunch: the audio clip of its shown playlist that
/// starts at the session start and plays its file from the file's start, at least `min_len` long.
/// Returns that clip's source and the clip's span, or why the track has none.
pub fn destructive_punch_file(s: &soundcraft_model::Session, track: TrackId, min_len: Samples) -> std::result::Result<(SourceId, Range), String> {
    let Some(t) = s.track(track) else { return Err("the track is gone".into()) };
    let clip = t.clips().iter().find(|c| c.start == 0 && c.source().is_some());
    let Some((clip, src)) = clip.and_then(|c| Some((c, c.source()?))) else {
        return Err(format!("{} has no continuous clip from the session start", t.name));
    };
    if clip.source_offset() != 0 || clip.stretch != 1.0 {
        return Err(format!("{}: its first clip does not play its file from the start", t.name));
    }
    if clip.length < min_len {
        return Err(format!("{}: its clip from the session start is shorter than the DestructivePunch File Length", t.name));
    }
    Ok((src, clip.range()))
}

/// DestructivePunch: write each track's punches of a pass ([`Recording::track_punches`]) from its
/// take into its DestructivePunch file ([`destructive_punch_file`]) in place, each punch blended
/// in and out of the old audio with a linear crossfade of `crossfade` samples at its edges. No
/// clip, file or undo step is added, and the take files are removed afterwards. A punch stops at
/// the end of the file (the file is never lengthened; nothing is reported); a track without a
/// usable file is left out and reported.
pub fn record_destructive_punches(
    e: &mut Engine,
    plan: &Recording,
    takes: Vec<(TrackId, PathBuf)>,
    min_len: Samples,
    crossfade: Samples,
) -> DestructiveTake {
    let hz = e.session().sample_rate.hz();
    let mut tracks: Vec<(TrackId, Vec<PathBuf>)> = Vec::new();
    for (tid, path) in takes {
        match tracks.iter_mut().find(|(t, _)| *t == tid) {
            Some((_, files)) => files.push(path),
            None => tracks.push((tid, vec![path])),
        }
    }
    let mut out = DestructiveTake::default();
    for (tid, paths) in tracks {
        let punches: Vec<Range> = plan.track_punches.iter().find(|(t, _)| *t == tid).map(|(_, r)| r.clone()).unwrap_or_default();
        if punches.is_empty() {
            remove_parts(&paths);
            continue;
        }
        let mut parts = Vec::new();
        let mut len: Samples = 0;
        for path in &paths {
            match decode_take(path, hz) {
                Ok((audio, resampled)) => {
                    let n = Samples::try_from(audio.frames()).unwrap_or(0);
                    parts.push(Part { path: path.clone(), audio, resampled, span: Range::new(len, len.saturating_add(n)) });
                    len = len.saturating_add(n);
                }
                Err(err) => {
                    out.problems.push(err.to_string());
                    break;
                }
            }
        }
        let channels = e.session().track(tid).map_or(0, |t| t.channels());
        let file = destructive_punch_file(e.session(), tid, min_len).and_then(|(src, span)| {
            Ok((src, span, target(e, src, channels, &[]).map_err(|why| format!("its DestructivePunch file can't be written: {why}"))?))
        });
        let (src, span, dest) = match file {
            Ok(f) => f,
            Err(why) => {
                out.problems.push(format!("not recorded: {why}"));
                remove_parts(&paths);
                continue;
            }
        };
        // The take's first sample belongs its placement offset before the record start (after it
        // when negative).
        let origin = plan.start.saturating_sub(plan.placement_offset);
        let recorded = Range::new(origin, origin.saturating_add(len));
        for punch in punches {
            let Some(piece) = punch.intersect(&recorded).and_then(|p| p.intersect(&span)).filter(|p| !p.is_empty()) else { continue };
            let n = usize::try_from(piece.len()).unwrap_or(0);
            let mut frames = take_frames(&parts, channels, piece.start - origin, n);
            let from = usize::try_from(piece.start - span.start).unwrap_or(0);
            let xf = usize::try_from(crossfade.max(0)).unwrap_or(0).min(n / 2);
            if xf > 0
                && let Some(old) = e.session().pool.get(src)
            {
                let cut = |at: usize| -> Vec<Vec<f32>> {
                    old.buffer.channels.iter().map(|ch| ch.get(at..at + xf).map(<[f32]>::to_vec).unwrap_or_default()).collect()
                };
                let (head, tail) = (cut(from), cut(from + n - xf));
                crossfade_edges(&mut frames, &head, &tail, xf);
            }
            match write_source_at(e, src, &dest, from, frames, false) {
                Ok(written) if written > 0 => out.written += 1,
                Ok(_) => {}
                Err(err) => out.problems.push(format!("a punch was not written: {err}")),
            }
        }
        remove_parts(&paths);
    }
    out
}

/// Remove take files nothing was placed from; one that can't be removed is only logged.
fn remove_parts(paths: &[PathBuf]) {
    for path in paths {
        if let Err(err) = remove_file(path) {
            log::warn!("destructive record: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("soundcraft-destructive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Audio Files")).unwrap();
        d
    }

    /// A mono 48 kHz WAV of `frames` frames at `value`, in `format`.
    fn write_wav(path: &Path, frames: usize, value: f32, format: SampleFormat) {
        let bytes = craft_audio::pcm_export::write_wav(&vec![value; frames], 1, 48_000, format).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn read(path: &Path) -> Vec<f32> {
        let (_, buf) = craft_audio::decode(&std::fs::read(path).unwrap(), None).unwrap();
        buf.channels[0].clone()
    }

    #[test]
    fn a_take_overwrites_the_file_in_place_and_keeps_its_length_and_format() {
        let d = dir("overwrite");
        let (file, take) = (d.join("Audio Files/Base.wav"), d.join("Audio Files/Take.wav"));
        for format in [SampleFormat::Int16, SampleFormat::Int24, SampleFormat::Float32] {
            write_wav(&file, 1_000, 0.0, format);
            write_wav(&take, 500, 0.5, SampleFormat::Float32);
            let size = std::fs::metadata(&file).unwrap().len();
            assert_eq!(overwrite_source(&file, 300, &take, Range::new(100, 300), 0).unwrap(), 200);
            let after = read(&file);
            assert_eq!(after.len(), 1_000, "{format:?}");
            assert_eq!(std::fs::metadata(&file).unwrap().len(), size, "{format:?}: the file keeps its size");
            assert!(after[300..500].iter().all(|s| (s - 0.5).abs() < 1e-3), "{format:?}: the take is in the range");
            assert!(after[..300].iter().chain(&after[500..]).all(|s| *s == 0.0), "{format:?}: nothing around it changed");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_crossfade_blends_the_edges_and_never_reaches_past_the_file() {
        let d = dir("crossfade");
        let (file, take) = (d.join("Audio Files/Base.wav"), d.join("Audio Files/Take.wav"));
        write_wav(&file, 1_000, 0.0, SampleFormat::Float32);
        write_wav(&take, 2_000, 1.0, SampleFormat::Float32);
        // Past the file's end: only what fits is written.
        assert_eq!(overwrite_source(&file, 800, &take, Range::new(0, 2_000), 50).unwrap(), 200);
        let after = read(&file);
        assert_eq!(after.len(), 1_000);
        assert!(after[800] > 0.0 && after[800] < 0.1, "the first frame is still mostly the old audio: {}", after[800]);
        assert!(after[800..850].windows(2).all(|w| w[1] > w[0]), "it fades in");
        assert!(after[850..950].iter().all(|s| *s == 1.0), "the take in full between the fades");
        assert!(after[950..1_000].windows(2).all(|w| w[1] < w[0]), "and fades back out");
        assert!(after[..800].iter().all(|s| *s == 0.0));
        // A take with another channel count, or a start past the end, is refused.
        std::fs::write(&take, craft_audio::pcm_export::write_wav(&[0.5; 20], 2, 48_000, SampleFormat::Float32).unwrap()).unwrap();
        assert!(overwrite_source(&file, 0, &take, Range::new(0, 10), 0).is_err());
        assert!(overwrite_source(&file, 1_000, &take, Range::new(0, 10), 0).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    fn armed_track(e: &mut Engine) -> TrackId {
        let id = e.execute("track.new", &json!({"name": "Vox", "format": "mono"})).unwrap()["tracks"][0].as_u64().unwrap();
        TrackId(id)
    }

    #[test]
    fn a_destructive_pass_rewrites_the_file_under_it_and_adds_no_clip_file_or_undo_step() {
        let d = dir("pass");
        let session = d.join("Song.scraft");
        let (base, take) = (d.join("Audio Files/Base.wav"), d.join("Audio Files/Vox_02.wav"));
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        write_wav(&base, 2_000, 0.0, SampleFormat::Int24);
        super::super::add_recording(&mut e, 1_000, vec![(vox, base.clone())], None);
        e.execute("session.save_as", &json!({"path": session.to_string_lossy()})).unwrap();
        // Another track plays the same file.
        let other = TrackId(e.execute("track.new", &json!({"name": "Copy", "format": "mono"})).unwrap()["tracks"][0].as_u64().unwrap());
        let shared = e.session().track(vox).unwrap().clips()[0].source().unwrap();
        let copy = Clip::audio(e.session_mut().new_clip_id(), "Copy", shared, 0, 10_000, 2_000);
        crate::edit::place_clip(e.session_mut(), other, copy);
        e.execute("session.save", &json!({})).unwrap();
        let (clips, sources, undo) = (e.session().track(vox).unwrap().clips().len(), e.session().sources.len(), e.undo_history().len());

        write_wav(&take, 600, 0.5, SampleFormat::Float32);
        let plan = Recording {
            start: 1_400,
            pass: None,
            punch: Some(Range::new(1_500, 1_800)),
            rate: 48_000,
            takes: Vec::new(),
            punches: None,
            track_punches: Vec::new(),
            placement_offset: 0,
        };
        let done = record_destructive(&mut e, &plan, vec![(vox, take.clone())]);
        assert_eq!((done.written, done.placed.len()), (1, 0), "{:?}", done.problems);
        let s = e.session();
        assert_eq!((s.track(vox).unwrap().clips().len(), s.sources.len(), e.undo_history().len()), (clips, sources, undo));
        assert!(!take.exists(), "the take file is gone");
        let on_disk = read(&base);
        assert!(on_disk[500..800].iter().all(|v| (v - 0.5).abs() < 1e-3), "the punch range of the file holds the take");
        assert!(on_disk[..500].iter().chain(&on_disk[800..]).all(|v| *v == 0.0), "the rest of the file is as it was");
        let src = s.track(vox).unwrap().clips()[0].source().unwrap();
        let audio = &s.pool.get(src).unwrap().buffer.channels[0];
        assert!((audio[600] - 0.5).abs() < 1e-3 && audio[400] == 0.0, "the session plays the new audio");
        assert_eq!(s.track(other).unwrap().clips()[0].source(), Some(src), "the other clip plays the same, changed file: no copy");
        assert!((audio[499] - 0.0).abs() < 1e-6 && (audio[500] - 0.5).abs() < 1e-3, "a hard cut at the punch-in, no crossfade");
        assert!(!e.is_dirty(), "the file is already written: nothing is left to save");
        // Undo goes back past the pass's clip edits only: the overwritten audio stays.
        e.execute("edit.undo", &json!({})).unwrap();
        e.execute("edit.redo", &json!({})).unwrap();
        let audio = &e.session().pool.get(src).unwrap().buffer.channels[0];
        assert!((audio[600] - 0.5).abs() < 1e-3, "no history step brings the old audio back");
        let _ = std::fs::remove_dir_all(d);
    }

    /// DestructivePunch: each punch of a track goes into the track's file from the session start,
    /// blended in and out over the crossfade; nothing is added (clip, file, undo step), and a track
    /// without such a file is left out with the reason.
    #[test]
    fn destructive_punches_go_into_the_tracks_file_with_crossfades() {
        let d = dir("dpunch");
        let (base, take) = (d.join("Audio Files/Base.wav"), d.join("Audio Files/Vox_02.wav"));
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        write_wav(&base, 4_000, 0.0, SampleFormat::Float32);
        super::super::add_recording(&mut e, 0, vec![(vox, base.clone())], None);
        e.execute("session.save_as", &json!({"path": d.join("Song.scraft").to_string_lossy()})).unwrap();
        assert!(destructive_punch_file(e.session(), vox, 5_000).is_err(), "shorter than the file length");
        assert!(destructive_punch_file(e.session(), vox, 4_000).is_ok());
        let (clips, sources, undo) = (e.session().track(vox).unwrap().clips().len(), e.session().sources.len(), e.undo_history().len());

        write_wav(&take, 3_000, 1.0, SampleFormat::Float32);
        let punches = vec![Range::new(1_000, 1_400), Range::new(2_000, 2_600)];
        let plan = Recording {
            start: 500,
            pass: None,
            punch: None,
            rate: 48_000,
            takes: Vec::new(),
            punches: Some(Vec::new()),
            track_punches: vec![(vox, punches.clone())],
            placement_offset: 0,
        };
        let done = record_destructive_punches(&mut e, &plan, vec![(vox, take.clone())], 4_000, 40);
        assert_eq!(done.written, punches.len(), "{:?}", done.problems);
        let s = e.session();
        assert_eq!((s.track(vox).unwrap().clips().len(), s.sources.len(), e.undo_history().len()), (clips, sources, undo));
        assert!(!take.exists(), "the pass file is gone");
        let on_disk = read(&base);
        for p in &punches {
            let (a, b) = (p.start as usize, p.end as usize);
            assert!(on_disk[a + 40..b - 40].iter().all(|v| *v == 1.0), "the punch holds the take between its fades");
            assert!(on_disk[a] > 0.0 && on_disk[a] < 0.1, "it fades in from the old audio");
            assert!(on_disk[a..a + 40].windows(2).all(|w| w[1] > w[0]) && on_disk[b - 40..b].windows(2).all(|w| w[1] < w[0]));
        }
        assert!(on_disk[..1_000].iter().chain(&on_disk[1_400..2_000]).chain(&on_disk[2_600..]).all(|v| *v == 0.0), "nothing else changed");

        // A punch held past the end of the file: recording stops at the end, silently; the file
        // keeps its length.
        write_wav(&take, 4_400, 0.5, SampleFormat::Float32);
        let past = Recording { start: 0, track_punches: vec![(vox, vec![Range::new(3_800, 4_400)])], ..plan.clone() };
        let done = record_destructive_punches(&mut e, &past, vec![(vox, take.clone())], 4_000, 40);
        assert_eq!((done.written, done.problems.len()), (1, 0), "{:?}", done.problems);
        let on_disk = read(&base);
        assert_eq!(on_disk.len(), 4_000, "not lengthened");
        assert!(on_disk[3_850..3_960].iter().all(|v| *v == 0.5), "the punch up to the end");

        // A track whose only clip starts later has no file to punch into.
        let other = e.execute("track.new", &json!({"name": "Gtr", "format": "mono"})).unwrap()["tracks"][0].as_u64().map(TrackId).unwrap();
        let late = d.join("Audio Files/Late.wav");
        write_wav(&late, 4_000, 0.0, SampleFormat::Float32);
        super::super::add_recording(&mut e, 100, vec![(other, late)], None);
        write_wav(&take, 3_000, 1.0, SampleFormat::Float32);
        let plan = Recording { track_punches: vec![(other, punches)], ..plan };
        let done = record_destructive_punches(&mut e, &plan, vec![(other, take.clone())], 1_000, 40);
        assert_eq!(done.written, 0);
        assert!(!done.problems.is_empty(), "the reason is given");
        let _ = std::fs::remove_dir_all(d);
    }

    /// DestructivePunch writes each punch from the take as moved by its placement offset.
    #[test]
    fn destructive_punches_follow_the_placement_offset() {
        let d = dir("dpunch-shift");
        let (base, take) = (d.join("Audio Files/Base.wav"), d.join("Audio Files/Vox_02.wav"));
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        write_wav(&base, 4_000, 0.0, SampleFormat::Float32);
        super::super::add_recording(&mut e, 0, vec![(vox, base.clone())], None);
        e.execute("session.save_as", &json!({"path": d.join("Song.scraft").to_string_lossy()})).unwrap();
        // The take's first 100 samples precede the record start; its sample 600 (value 1.0
        // from there on) belongs at 1_000.
        let audio: Vec<f32> = (0..3_000).map(|i| if i < 600 { 0.5 } else { 1.0 }).collect();
        std::fs::write(&take, craft_audio::pcm_export::write_wav(&audio, 1, 48_000, SampleFormat::Float32).unwrap()).unwrap();
        let plan = Recording {
            start: 500,
            pass: None,
            punch: None,
            placement_offset: 100,
            rate: 48_000,
            takes: Vec::new(),
            punches: Some(Vec::new()),
            track_punches: vec![(vox, vec![Range::new(900, 1_100)])],
        };
        let done = record_destructive_punches(&mut e, &plan, vec![(vox, take)], 4_000, 0);
        assert_eq!(done.written, 1, "{:?}", done.problems);
        let on_disk = read(&base);
        assert!(on_disk[900..1_000].iter().all(|v| *v == 0.5) && on_disk[1_000..1_100].iter().all(|v| *v == 1.0));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn where_nothing_can_be_overwritten_the_take_is_placed_as_a_normal_take() {
        let d = dir("fallback");
        let take = d.join("Audio Files/Vox_01.wav");
        let outside = dir("fallback-outside").join("Audio Files/Elsewhere.wav");
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        e.execute("session.save_as", &json!({"path": d.join("Song.scraft").to_string_lossy()})).unwrap();
        // A clip whose file is kept outside the session's folder from 0 to 500; nothing after.
        write_wav(&outside, 500, 0.0, SampleFormat::Int16);
        super::super::add_recording(&mut e, 0, vec![(vox, outside.clone())], None);
        let undo = e.undo_history().len();
        write_wav(&take, 1_000, 0.5, SampleFormat::Float32);
        let plan = Recording {
            start: 0,
            pass: None,
            punch: None,
            rate: 48_000,
            takes: Vec::new(),
            punches: None,
            track_punches: Vec::new(),
            placement_offset: 0,
        };
        let kept = e.session().track(vox).unwrap().clips().to_vec();
        let done = record_destructive(&mut e, &plan, vec![(vox, take.clone())]);
        assert_eq!((done.written, done.added.len(), done.normal_takes), (0, 0, 1), "{:?}", done.problems);
        assert_eq!(done.placed.len(), 1, "the whole take is one normal clip, over the kept clip and past it");
        assert_eq!(done.problems.len(), 1, "the clip that was kept is named: {:?}", done.problems);
        assert!(read(&outside).iter().all(|v| *v == 0.0), "a file outside the session's folder is never changed");
        assert!(take.exists(), "the take file is kept: a clip plays it");
        let clip = e.session().track(vox).unwrap().clips().iter().find(|c| c.id == done.placed[0]).cloned().unwrap();
        assert_eq!((clip.start, clip.length), (0, 1_000));
        assert_eq!(e.undo_history().len(), undo + 1, "the whole take is one undo step");
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(e.session().track(vox).unwrap().clips(), &kept[..], "one Undo takes all of it back out");
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_destructive_pass_over_nothing_records_a_new_file_and_clip_with_no_undo_step() {
        let d = dir("empty");
        let take = d.join("Audio Files/Vox_01.wav");
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        e.execute("session.save_as", &json!({"path": d.join("Song.scraft").to_string_lossy()})).unwrap();
        e.execute("track.new", &json!({"name": "Other", "format": "mono"})).unwrap();
        let undo = e.undo_history().len();
        write_wav(&take, 1_000, 0.5, SampleFormat::Float32);
        let plan = Recording {
            start: 2_000,
            pass: None,
            punch: None,
            rate: 48_000,
            takes: Vec::new(),
            punches: None,
            track_punches: Vec::new(),
            placement_offset: 0,
        };
        let done = record_destructive(&mut e, &plan, vec![(vox, take.clone())]);
        assert_eq!((done.written, done.added.len(), done.placed.len()), (0, 1, 0), "{:?}", done.problems);
        assert_eq!(e.undo_history().len(), undo, "no undo step");
        assert!(take.exists(), "the new clip plays the take file");
        let clip = e.session().track(vox).unwrap().clips()[0].clone();
        assert_eq!((clip.start, clip.length), (2_000, 1_000));
        assert!(e.is_dirty(), "the new clip still has to be saved");
        // Undoing an earlier step does not take the recording back out.
        e.execute("edit.undo", &json!({})).unwrap();
        let s = e.session();
        assert_eq!(s.track(vox).unwrap().clips().iter().map(|c| c.id).collect::<Vec<_>>(), vec![clip.id]);
        assert!(s.pool.get(clip.source().unwrap()).is_some(), "with its audio");
        e.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(e.session().track(vox).unwrap().clips().len(), 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_destructive_pass_is_placed_by_its_placement_offset() {
        let d = dir("shift");
        let take = d.join("Audio Files/Vox_01.wav");
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        e.execute("session.save_as", &json!({"path": d.join("Song.scraft").to_string_lossy()})).unwrap();
        write_wav(&take, 1_000, 0.5, SampleFormat::Float32);
        // The take's sample 100 was heard at the record start: what came before it is cut.
        let plan = Recording {
            start: 2_000,
            pass: None,
            punch: None,
            placement_offset: 100,
            rate: 48_000,
            takes: Vec::new(),
            track_punches: Vec::new(),
            punches: None,
        };
        let done = record_destructive(&mut e, &plan, vec![(vox, take.clone())]);
        assert_eq!((done.written, done.added.len()), (0, 1), "{:?}", done.problems);
        let clip = e.session().track(vox).unwrap().clips()[0].clone();
        assert_eq!((clip.start, clip.length, clip.source_offset()), (2_000, 900, 100));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_destructive_pass_past_the_clip_end_lengthens_the_same_file_and_clip() {
        let d = dir("past-end");
        let session = d.join("Song.scraft");
        let (base, take) = (d.join("Audio Files/Base.wav"), d.join("Audio Files/Vox_02.wav"));
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        write_wav(&base, 1_001, 0.0, SampleFormat::Int24);
        super::super::add_recording(&mut e, 1_000, vec![(vox, base.clone())], None);
        e.execute("session.save_as", &json!({"path": session.to_string_lossy()})).unwrap();
        let (sources, undo) = (e.session().sources.len(), e.undo_history().len());
        // From frame 600 of the clip to 900 frames past its end.
        write_wav(&take, 1_300, 0.5, SampleFormat::Float32);
        let plan = Recording {
            start: 1_600,
            pass: None,
            punch: None,
            rate: 48_000,
            takes: Vec::new(),
            punches: None,
            track_punches: Vec::new(),
            placement_offset: 0,
        };
        let done = record_destructive(&mut e, &plan, vec![(vox, take.clone())]);
        assert_eq!((done.written, done.added.len(), done.placed.len()), (1, 0, 0), "{:?}", done.problems);
        let s = e.session();
        let clips = s.track(vox).unwrap().clips();
        assert_eq!(clips.len(), 1, "no new clip");
        assert_eq!((clips[0].start, clips[0].length), (1_000, 1_900), "the clip reaches the end of the pass");
        assert_eq!((s.sources.len(), e.undo_history().len()), (sources, undo), "no new file, no undo step");
        assert!(!take.exists());
        let on_disk = read(&base);
        assert_eq!(on_disk.len(), 1_900, "the same file is longer");
        assert!(on_disk[..600].iter().all(|v| *v == 0.0) && on_disk[600..].iter().all(|v| (v - 0.5).abs() < 1e-3));
        let src = clips[0].source().unwrap();
        assert_eq!((s.source(src).unwrap().frames, s.pool.get(src).unwrap().frames()), (1_900, 1_900));
        // Undo of an earlier step keeps the longer clip.
        e.execute("edit.undo", &json!({})).unwrap();
        let len = e.session().track(vox).unwrap().clips().first().map(|c| c.length);
        assert!(len.is_none() || len == Some(1_900), "{len:?}");
        let _ = std::fs::remove_dir_all(d);
    }

    /// The chunk ids of the WAV file at `path`, in order.
    fn chunks(path: &Path) -> Vec<String> {
        let b = std::fs::read(path).unwrap();
        let (mut out, mut pos) = (Vec::new(), 12);
        while pos + 8 <= b.len() {
            let len = u32::from_le_bytes(b[pos + 4..pos + 8].try_into().unwrap()) as usize;
            out.push(String::from_utf8_lossy(&b[pos..pos + 4]).into_owned());
            pos += 8 + len + (len & 1);
        }
        out
    }

    /// A session in `d` with `F.wav` (1 000 silent 24-bit frames, kept in the temporary folder
    /// `outside`) imported onto a new track at 0 and saved; with `undo_past_save`, a step taken
    /// before the save is undone after it. Returns the track, the source and its saved file.
    fn imported_and_saved(e: &mut Engine, d: &Path, outside: &Path, undo_past_save: bool) -> (TrackId, SourceId, PathBuf) {
        write_wav(&outside.join("F.wav"), 1_000, 0.0, SampleFormat::Int24);
        let vox = armed_track(e);
        e.execute("file.import_audio", &json!({"path": outside.join("F.wav").to_string_lossy(), "track": vox.0, "at": 0})).unwrap();
        e.execute("track.new", &json!({"name": "Other", "format": "mono"})).unwrap();
        e.execute("session.save_as", &json!({"path": d.join("Song.scraft").to_string_lossy()})).unwrap();
        if undo_past_save {
            e.execute("edit.undo", &json!({})).unwrap();
        }
        let src = e.session().track(vox).unwrap().clips()[0].source().unwrap();
        let file = d.join(&e.session().source(src).unwrap().path);
        (vox, src, file)
    }

    /// Record 0.5 destructively on `vox` from 700 to 1 300, past the end (1 000) of its clip.
    fn past_the_end(e: &mut Engine, d: &Path, vox: TrackId) -> DestructiveTake {
        let take = d.join("Audio Files/Vox_09.wav");
        write_wav(&take, 600, 0.5, SampleFormat::Float32);
        let plan = Recording {
            start: 700,
            pass: None,
            punch: Some(Range::new(700, 1_300)),
            placement_offset: 0,
            rate: 48_000,
            takes: Vec::new(),
            punches: None,
            track_punches: Vec::new(),
        };
        record_destructive(e, &plan, vec![(vox, take)])
    }

    /// The same pass with no punch range, its take placed by a placement offset of 100: the take
    /// file holds 100 frames at 0.25 heard before the record start (700), then 600 at 0.5.
    fn past_the_end_placed(e: &mut Engine, d: &Path, vox: TrackId) -> DestructiveTake {
        let take = d.join("Audio Files/Vox_10.wav");
        let samples: Vec<f32> = std::iter::repeat_n(0.25, 100).chain(std::iter::repeat_n(0.5, 600)).collect();
        std::fs::write(&take, craft_audio::pcm_export::write_wav(&samples, 1, 48_000, SampleFormat::Float32).unwrap()).unwrap();
        let plan = Recording {
            start: 700,
            pass: None,
            punch: None,
            placement_offset: 100,
            rate: 48_000,
            takes: Vec::new(),
            punches: None,
            track_punches: Vec::new(),
        };
        record_destructive(e, &plan, vec![(vox, take)])
    }

    fn audio_files(d: &Path) -> usize {
        std::fs::read_dir(d.join("Audio Files")).unwrap().count()
    }

    /// The file and the clip grew in place to 1 300 frames, and the next save keeps that file.
    fn assert_lengthened_in_place(e: &mut Engine, d: &Path, vox: TrackId, src: SourceId, file: &Path, done: &DestructiveTake) {
        assert_eq!((done.written, done.added.len(), done.placed.len()), (1, 0, 0), "{:?}", done.problems);
        assert!(done.problems.is_empty(), "{:?}", done.problems);
        let on_disk = read(file);
        assert_eq!(on_disk.len(), 1_300, "the saved file itself is longer");
        assert!(on_disk[..700].iter().all(|v| *v == 0.0) && on_disk[700..].iter().all(|v| (v - 0.5).abs() < 1e-6));
        let clip = e.session().track(vox).unwrap().clips()[0].clone();
        assert_eq!((clip.start, clip.length, clip.source()), (0, 1_300, Some(src)));
        let path = e.session().source(src).unwrap().path.clone();
        let files = audio_files(d);
        e.execute("session.save", &json!({})).unwrap();
        assert_eq!(e.session().source(src).unwrap().path, path, "the source still names the same file");
        assert_eq!(audio_files(d), files, "the save writes no new file");
        assert_eq!(read(file).len(), 1_300);
    }

    #[test]
    fn a_float_file_written_by_save_is_lengthened_in_place() {
        let (d, outside) = (dir("saved-float"), dir("saved-float-outside"));
        let mut e = Engine::default();
        let (vox, src, file) = imported_and_saved(&mut e, &d, &outside, false);
        assert_eq!(chunks(&file).last().map(String::as_str), Some("data"));
        assert_eq!(wav_layout(&file).unwrap().format, SampleFormat::Float32, "Save writes 32-bit float");
        let done = past_the_end(&mut e, &d, vox);
        assert_lengthened_in_place(&mut e, &d, vox, src, &file, &done);
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn an_undo_past_the_save_of_an_imported_file_keeps_writing_the_saved_file() {
        let (d, outside) = (dir("imported-undo"), dir("imported-undo-outside"));
        let mut e = Engine::default();
        let (vox, src, file) = imported_and_saved(&mut e, &d, &outside, true);
        let s = e.session().source(src).unwrap();
        assert!(!s.unsaved && s.path.starts_with("Audio Files/"), "the step undone to names the saved file: {s:?}");
        let done = past_the_end(&mut e, &d, vox);
        assert_lengthened_in_place(&mut e, &d, vox, src, &file, &done);
        assert_eq!(read(&outside.join("F.wav")).len(), 1_000, "the imported file is never changed");
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn a_file_with_a_chunk_after_its_audio_is_lengthened_in_place_and_keeps_the_chunk() {
        let (d, outside) = (dir("chunk-after"), dir("chunk-after-outside"));
        let mut e = Engine::default();
        let (vox, src, file) = imported_and_saved(&mut e, &d, &outside, false);
        // A LIST chunk after the audio data, of odd length (so padded).
        let list = b"LIST\x05\0\0\0INFOx\0";
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.extend_from_slice(list);
        let riff = u32::try_from(bytes.len() - 8).unwrap();
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        std::fs::write(&file, &bytes).unwrap();
        let done = past_the_end(&mut e, &d, vox);
        assert_lengthened_in_place(&mut e, &d, vox, src, &file, &done);
        let ids = chunks(&file);
        assert_eq!(ids[ids.len() - 2..], ["data".to_string(), "LIST".to_string()]);
        let after = std::fs::read(&file).unwrap();
        assert!(after.ends_with(list), "the chunk is moved past the longer audio, unchanged");
        assert_eq!(u32::from_le_bytes(after[4..8].try_into().unwrap()) as usize, after.len() - 8, "the RIFF size counts it");
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn audio_not_saved_in_a_file_yet_is_not_written_in_place() {
        let (d, outside) = (dir("unsaved"), dir("unsaved-outside"));
        write_wav(&outside.join("F.wav"), 1_000, 0.0, SampleFormat::Int24);
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        e.execute("file.import_audio", &json!({"path": outside.join("F.wav").to_string_lossy(), "track": vox.0, "at": 0})).unwrap();
        assert_fallback_is_one_undo_step(&mut e, &d, vox, "not saved");
        assert!(read(&outside.join("F.wav")).iter().all(|v| *v == 0.0), "the imported file is never changed");
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }

    /// A pass from 700 to 1 300 over the clip at 0 on `vox`, whose file can't be written (`why`):
    /// the whole take, over the clip and past its end, is one normal clip in one undo step, and
    /// one Undo takes all of it back out.
    fn assert_fallback_is_one_undo_step(e: &mut Engine, d: &Path, vox: TrackId, why: &str) {
        let (kept, undo) = (e.session().track(vox).unwrap().clips().to_vec(), e.undo_history().len());
        assert_eq!(kept.len(), 1);
        assert!(kept[0].end() > 700 && kept[0].end() < 1_300, "{kept:?}");
        let done = past_the_end(e, d, vox);
        assert_eq!(
            (done.written, done.added.len(), done.normal_takes),
            (0, 0, 1),
            "{why}: no part of the take is left out of the undo step: {done:?}"
        );
        assert_eq!(done.placed.len(), 1, "{why}: {done:?}");
        assert!(
            done.problems.len() == 1 && done.problems[0].starts_with(&format!("{} wasn't overwritten: ", kept[0].name)),
            "{why}: {:?}",
            done.problems
        );
        assert!(done.problems[0].contains(why), "{why}: {:?}", done.problems);
        let clips = e.session().track(vox).unwrap().clips().to_vec();
        let take = clips.iter().find(|c| c.id == done.placed[0]).unwrap();
        assert_eq!((take.start, take.length), (700, 600), "{why}: one clip, over the kept clip and past its end");
        assert_eq!(e.undo_history().len(), undo + 1, "{why}: one undo step");
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(e.session().track(vox).unwrap().clips(), &kept[..], "{why}: one Undo takes all of the take back out");
    }

    /// A session saved in `d` with a clip at 0 on a new track, from the file `name` that `write`
    /// makes in its audio folder.
    fn saved_with_clip(e: &mut Engine, d: &Path, name: &str, write: impl FnOnce(&Path)) -> TrackId {
        let vox = armed_track(e);
        e.execute("session.save_as", &json!({"path": d.join("Song.scraft").to_string_lossy()})).unwrap();
        let file = d.join("Audio Files").join(name);
        write(&file);
        super::super::add_recording(e, 0, vec![(vox, file)], None);
        e.execute("session.save", &json!({})).unwrap();
        vox
    }

    #[test]
    fn every_fallback_puts_the_whole_take_in_one_undo_step() {
        let encode = |path: &Path, rate: u32, frames: usize, format: craft_audio::EncodeFormat| {
            let buf = AudioBuffer { sample_rate: rate, channels: vec![vec![0.0; frames]] };
            std::fs::write(path, craft_audio::encode(&buf, &craft_audio::EncodeOptions::new(format)).unwrap()).unwrap();
        };
        // A compressed file.
        let d = dir("fallback-flac");
        let mut e = Engine::default();
        let vox = saved_with_clip(&mut e, &d, "F.flac", |p| encode(p, 48_000, 1_000, craft_audio::EncodeFormat::Flac));
        assert_fallback_is_one_undo_step(&mut e, &d, vox, "not an uncompressed WAV");
        let _ = std::fs::remove_dir_all(d);
        // A saved file at another sample rate (changed on disk since).
        let d = dir("fallback-rate");
        let mut e = Engine::default();
        let vox = saved_with_clip(&mut e, &d, "F.wav", |p| write_wav(p, 1_000, 0.0, SampleFormat::Int24));
        let src = e.session().track(vox).unwrap().clips()[0].source().unwrap();
        encode(&d.join(&e.session().source(src).unwrap().path), 44_100, 1_000, craft_audio::EncodeFormat::Wav);
        assert_fallback_is_one_undo_step(&mut e, &d, vox, "another sample rate");
        let _ = std::fs::remove_dir_all(d);
        // A file kept outside the session's folder.
        let (d, outside) = (dir("fallback-out"), dir("fallback-out-elsewhere"));
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        e.execute("session.save_as", &json!({"path": d.join("Song.scraft").to_string_lossy()})).unwrap();
        write_wav(&outside.join("F.wav"), 1_000, 0.0, SampleFormat::Int24);
        super::super::add_recording(&mut e, 0, vec![(vox, outside.join("F.wav"))], None);
        assert_fallback_is_one_undo_step(&mut e, &d, vox, "outside the session's folder");
        assert!(read(&outside.join("F.wav")).iter().all(|v| *v == 0.0));
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn a_placed_pass_lengthens_the_file_in_place_from_the_record_start() {
        let (d, outside) = (dir("placed-in-place"), dir("placed-in-place-outside"));
        let mut e = Engine::default();
        let (vox, src, file) = imported_and_saved(&mut e, &d, &outside, false);
        let undo = e.undo_history().len();
        let done = past_the_end_placed(&mut e, &d, vox);
        // What was heard before the record start is cut, as in a normal take.
        assert_lengthened_in_place(&mut e, &d, vox, src, &file, &done);
        assert_eq!(e.undo_history().len(), undo, "lengthened in place: no undo step");
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn a_placed_pass_that_falls_back_is_one_normal_take_from_the_record_start() {
        let (d, outside) = (dir("placed-fallback"), dir("placed-fallback-outside"));
        write_wav(&outside.join("F.wav"), 1_000, 0.0, SampleFormat::Int24);
        let mut e = Engine::default();
        let vox = armed_track(&mut e);
        e.execute("file.import_audio", &json!({"path": outside.join("F.wav").to_string_lossy(), "track": vox.0, "at": 0})).unwrap();
        let (kept, undo) = (e.session().track(vox).unwrap().clips().to_vec(), e.undo_history().len());
        let done = past_the_end_placed(&mut e, &d, vox);
        assert_eq!((done.written, done.added.len(), done.normal_takes, done.placed.len()), (0, 0, 1, 1), "{done:?}");
        let clips = e.session().track(vox).unwrap().clips().to_vec();
        let take = clips.iter().find(|c| c.id == done.placed[0]).unwrap();
        assert_eq!((take.start, take.length, take.source_offset()), (700, 600, 100), "one clip from the record start");
        assert_eq!(e.undo_history().len(), undo + 1, "one undo step");
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(e.session().track(vox).unwrap().clips(), &kept[..], "one Undo takes all of the take back out");
        assert!(read(&outside.join("F.wav")).iter().all(|v| *v == 0.0), "the imported file is never changed");
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn a_destructive_pass_past_the_end_of_a_writable_clip_adds_no_undo_step() {
        let (d, outside) = (dir("writable-undo"), dir("writable-undo-outside"));
        let mut e = Engine::default();
        let (vox, _, _) = imported_and_saved(&mut e, &d, &outside, false);
        let undo = e.undo_history().len();
        let done = past_the_end(&mut e, &d, vox);
        assert_eq!((done.written, done.normal_takes, done.placed.len(), done.added.len()), (1, 0, 0, 0), "{done:?}");
        assert_eq!(e.undo_history().len(), undo, "lengthened in place: no undo step");
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn free_parts_of_a_range_are_what_the_written_pieces_leave() {
        let r = Range::new(0, 100);
        assert_eq!(gaps(r, vec![]), vec![r]);
        assert_eq!(gaps(r, vec![Range::new(60, 80), Range::new(10, 30)]), vec![Range::new(0, 10), Range::new(30, 60), Range::new(80, 100)]);
        assert!(gaps(r, vec![Range::new(-5, 50), Range::new(40, 120)]).is_empty());
    }
}
