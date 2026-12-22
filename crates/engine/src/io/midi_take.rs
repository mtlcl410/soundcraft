//! MIDI played during a record pass, turned into MIDI clips.

use super::{Clip, Engine, Range, Samples, Session, TrackId, TrackKind};
use soundcraft_midi::{CtrlEvent, CtrlKind, Note, Sequence};
use soundcraft_model::{ClipContent, ClipId, MidiInput, Route};
use std::collections::HashMap;

/// A MIDI message played during a record pass, at its timeline position; or, with the status
/// [`MidiTakeEvent::LOST`], the point where the input queues dropped events; or, with
/// [`MidiTakeEvent::WRAP`], the point where loop recording went back to the start of the loop.
/// Entries are in the order they were played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiTakeEvent {
    pub at: Samples,
    /// Index into the take's device names.
    pub device: u8,
    pub status: u8,
    pub data1: u8,
    pub data2: u8,
}

impl MidiTakeEvent {
    /// The `status` of an entry that marks dropped events: events of `device` (of every device
    /// when it is `u8::MAX`) were lost at `at`. Their note-offs may be among them, so the notes
    /// that device held end there.
    pub const LOST: u8 = 0xFF;

    /// The `status` of an entry that says loop recording went round: the entries after it were
    /// played in the next round of the loop. A key held across it sounds to the end of the loop
    /// and on from its start, also when its release is later on the timeline than its press.
    pub const WRAP: u8 = 0xFE;
}

/// How a record pass went over its range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MidiPass {
    /// Once, from its start to its end. Positions only go forward: a release that is stamped
    /// earlier than its key press (the audio callback ran late) ends the note at the press.
    #[default]
    Linear,
    /// Loop recording: over the range again and again. `stopped` is where inside the loop the
    /// pass stopped: the keys still down end there. When that is not known they count as held
    /// to the end of the range. `marked`: the take has a [`MidiTakeEvent::WRAP`] entry at every
    /// round, as the audio engine writes them, and only those say that the loop went round (a
    /// release stamped before its press in one round is a late callback, as in a linear pass).
    /// A take without those entries is not `marked`: there a release earlier on the timeline
    /// than its key press is read as the loop having gone round.
    Loop { stopped: Option<Samples>, marked: bool },
}

/// What a record pass made of the MIDI that was played.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MidiTake {
    /// The clips made, one per track that received something; for [`add_retro_recording`] with
    /// `add`, every clip that received something, new or there before (see `added`).
    pub clips: Vec<ClipId>,
    /// Places within the pass where input was dropped ([`MidiTakeEvent::LOST`]): the take is
    /// incomplete when this is not zero.
    pub gaps: usize,
    /// The notes the take added ([`add_retro_recording`]; zero for a record pass).
    pub notes: usize,
    /// Of `clips`, how many are clips that were there before and had notes added to them
    /// ([`add_retro_recording`] with `add`); the others are new.
    pub added: usize,
}

/// Whether a record pass would record MIDI: a record-enabled MIDI or instrument track exists.
pub fn records_midi(e: &Engine) -> bool {
    e.session().tracks.iter().any(records_midi_on)
}

fn records_midi_on(t: &soundcraft_model::Track) -> bool {
    t.mixer.record_arm && !t.inactive && matches!(t.kind, TrackKind::Instrument | TrackKind::Midi)
}

/// Capture the recording filter once per pass, indexed by the high nibble of a MIDI status.
fn midi_filter(s: &Session) -> [bool; 16] {
    std::array::from_fn(|kind| match kind {
        0x8 | 0x9 => s.edit.flag("midi.filter.notes"),
        0xA => s.edit.flag("midi.filter.poly_aftertouch"),
        0xB => s.edit.flag("midi.filter.cc"),
        0xC => s.edit.flag("midi.filter.program"),
        0xD => s.edit.flag("midi.filter.mono_aftertouch"),
        0xE => s.edit.flag("midi.filter.pitch_bend"),
        _ => true,
    })
}

/// Whether a [`MidiTakeEvent::LOST`] entry for `lost` covers `device`.
fn lost_covers(lost: u8, device: u8) -> bool {
    lost == u8::MAX || lost == device
}

/// What `track` recorded of `events` over `range`, in ticks from the start of the range. A key
/// already down when the range starts sounds from its start, as long as it is held; one still down at its end ends there, and one
/// whose device lost input ends where that happened. Keys are told apart by device, channel and
/// pitch: the same pitch held on two devices gives two notes. A key held while loop recording
/// goes round ([`MidiTakeEvent::WRAP`]) is two notes: to the end of the loop, and from its start;
/// that holds for a key still down when the pass stops too ([`MidiPass::Loop`]). In a pass that
/// did not loop ([`MidiPass::Linear`]) nothing is read as the loop going round.
fn recorded_sequence(
    s: &Session,
    filter: &[bool; 16],
    input: &MidiInput<'_>,
    range: Range,
    pass: MidiPass,
    events: &[MidiTakeEvent],
    devices: &[String],
) -> Sequence {
    let sr = s.sample_rate;
    let base = s.tempo.samples_to_ticks(range.start, sr);
    let tick = |at: Samples| s.tempo.samples_to_ticks(at, sr).saturating_sub(base).max(0);
    let end_tick = tick(range.end).max(1);
    let looped = matches!(pass, MidiPass::Loop { .. });
    // Whether a release earlier on the timeline than its press says that the loop went round.
    let inferred = matches!(pass, MidiPass::Loop { marked: false, .. });
    // The last tick a note can start at and still be played: a key pressed within the last
    // samples of the range may round to the tick of its end, where the clip no longer plays.
    let last_start = end_tick.saturating_sub(1).max(0);
    let mut seq = Sequence::default();
    // The round of the loop being played: it goes up at every `WRAP`.
    let mut round = 0u32;
    // Keys down: (device, channel, pitch) -> (start tick, velocity, round, the sample the key was
    // pressed at, which is before the range only for a key held into it). Whether the loop went
    // round between a press and its release is judged by their samples: two positions a few
    // samples apart may share a tick, and a press in the last samples of the range starts its
    // note a tick earlier so that it plays.
    let mut down: HashMap<(u8, u8, u8), (i64, u8, u32, Samples)> = HashMap::new();
    let close = |seq: &mut Sequence,
                 (_, channel, pitch): (u8, u8, u8),
                 (start, velocity, since, pressed): (i64, u8, u32, Samples),
                 end: i64,
                 release: u8,
                 round: u32,
                 end_at: Samples| {
        let note = |start: i64, end: i64, release: u8| Note {
            pitch,
            velocity,
            release_velocity: release,
            channel,
            start,
            length: end.saturating_sub(start).max(1),
        };
        let rounds = round.saturating_sub(since);
        // A pass in a line never goes round, and neither does a loop pass between two
        // entries of one round when its rounds are marked: a release stamped before its
        // press ends the note at the press (a note is at least a tick long).
        if !looped || (rounds == 0 && (end_at >= pressed || !inferred)) {
            seq.notes.push(note(start, end, release));
            return;
        }
        // The pass went round between the key press and the release (loop recording goes back to
        // the start of the loop): the capture said so, or the release is earlier on the timeline
        // than the press. The note is held to the end of the pass and goes on from its start, as
        // it was played. Held for a whole round or more, it covers the loop: the second note
        // then ends where the first begins, so the two do not overlap.
        seq.notes.push(note(start, end_tick, 64));
        let end = if rounds > 1 || (rounds == 1 && end_at >= pressed) { start } else { end };
        if end > 0 {
            seq.notes.push(note(0, end, release));
        }
    };
    for e in events.iter().take(MAX_MIDI_TAKE_EVENTS) {
        // The mark sits at the end of the loop, which is the end of the range.
        if e.status == MidiTakeEvent::WRAP {
            round = round.saturating_add(1);
            continue;
        }
        // Loss and wrap markers belong to the pass regardless of channel or filter.
        let channel = e.status & 0x0F;
        if e.status != MidiTakeEvent::LOST
            && (filter[usize::from(e.status >> 4)] || !input.accepts(devices.get(usize::from(e.device)).map(String::as_str), channel))
        {
            continue;
        }
        if e.at < range.start {
            // Before the range (the pre-roll, or before the punch-in): a key pressed there and
            // still down when the range starts is recorded from the start of the range, "the
            // start of the note is quantized to the punch-in point" (Reference Guide p.822).
            // An entry there that ends a note pressed in the range is a late callback, as below.
            if round > 0 || held_into_range(e, &mut down, range.start) {
                continue;
            }
        }
        if e.at >= range.end {
            continue;
        }
        let at = tick(e.at);
        if e.status == MidiTakeEvent::LOST {
            let ended: Vec<(u8, u8, u8)> = down.keys().copied().filter(|k| lost_covers(e.device, k.0)).collect();
            for key in ended {
                if let Some(open) = down.remove(&key) {
                    close(&mut seq, key, open, at, 64, round, e.at);
                }
            }
            continue;
        }
        let (d1, d2) = (e.data1 & 0x7F, e.data2 & 0x7F);
        let key = (e.device, channel, d1);
        // Like a note start, a controller in the last samples of the range stays where it plays.
        let ctrl = |kind, value| CtrlEvent { tick: at.min(last_start), channel, kind, value };
        match e.status & 0xF0 {
            0x90 if d2 > 0 => {
                // The same key again without a release: the first note ends here.
                if let Some(open) = down.insert(key, (at.min(last_start), d2, round, e.at.max(range.start))) {
                    close(&mut seq, key, open, at, 64, round, e.at);
                }
            }
            0x80 | 0x90 => {
                if let Some(open) = down.remove(&key) {
                    close(&mut seq, key, open, at, if e.status & 0xF0 == 0x80 { d2 } else { 64 }, round, e.at);
                }
            }
            0xA0 => seq.ctrls.push(ctrl(CtrlKind::PolyPressure(d1), i32::from(d2))),
            0xB0 => seq.ctrls.push(ctrl(CtrlKind::Cc(d1), i32::from(d2))),
            0xC0 => seq.ctrls.push(ctrl(CtrlKind::Program, i32::from(d1))),
            0xD0 => seq.ctrls.push(ctrl(CtrlKind::ChannelPressure, i32::from(d1))),
            0xE0 => seq.ctrls.push(ctrl(CtrlKind::PitchBend, (i32::from(d2) << 7 | i32::from(d1)) - 8192)),
            _ => {}
        }
    }
    // Still down when the pass stopped. A loop pass stops somewhere inside the loop: the keys end
    // there, in the round the stop is in. Otherwise, or when nothing says where it stopped, they
    // are held to the end of the range, in the round that was playing (after a round or more,
    // that is the whole loop).
    // A take cut at the event cap may have lost the marks of its last rounds: the stop position
    // belongs to a round the entries that are left do not reach, and is not used.
    let stop_at = match pass {
        MidiPass::Loop { stopped: Some(at), .. } if events.len() <= MAX_MIDI_TAKE_EVENTS => Some(at.clamp(range.start, range.end)),
        _ => None,
    };
    for (key, open) in down {
        close(&mut seq, key, open, stop_at.map_or(end_tick, tick), 64, round, stop_at.unwrap_or(range.end));
    }
    seq.sort();
    seq
}

/// Follow the keys pressed and released before a record range starts, in `down` (as the take
/// builder keeps them: start tick, velocity, round, the sample the key was pressed at, which for
/// these keys alone is before `start`). A key still down when the range starts goes on from its
/// first tick; one released before it, or whose device lost input, leaves nothing. Returns
/// false when `e` is left to the range: a lost-input entry (for the keys pressed in the range),
/// or an entry for a key pressed in the range, stamped early by a late audio callback.
fn held_into_range(e: &MidiTakeEvent, down: &mut HashMap<(u8, u8, u8), (i64, u8, u32, Samples)>, start: Samples) -> bool {
    if e.status == MidiTakeEvent::LOST {
        down.retain(|k, open| open.3 >= start || !lost_covers(e.device, k.0));
        return false;
    }
    let channel = e.status & 0x0F;
    let key = (e.device, channel, e.data1 & 0x7F);
    let note = matches!(e.status & 0xF0, 0x80 | 0x90);
    if note && down.get(&key).is_some_and(|open| open.3 >= start) {
        return false;
    }
    match e.status & 0xF0 {
        0x90 if e.data2 & 0x7F > 0 => {
            down.insert(key, (0, e.data2 & 0x7F, 0, e.at));
        }
        0x80 | 0x90 => {
            down.remove(&key);
        }
        _ => {}
    }
    true
}

/// Most events of one MIDI record pass that are kept.
pub const MAX_MIDI_TAKE_EVENTS: usize = 1 << 20;

/// Turn the MIDI played during a record pass that went once over `range` into a clip on every
/// MIDI and instrument track that is record-enabled now, each taking the events of its MIDI input
/// (device and channel). `devices` names the devices by [`MidiTakeEvent::device`]. A track that
/// received nothing gets no clip. One undo step ("Record"); with `same_pass` the clips join the
/// step the audio takes of this pass already made. The result says where input was dropped
/// during the pass.
pub fn add_midi_recording(e: &mut Engine, range: Range, events: &[MidiTakeEvent], devices: &[String], same_pass: bool) -> MidiTake {
    let inputs = midi_record_inputs(e);
    add_midi_recording_from(e, range, MidiPass::Linear, events, devices, &inputs, same_pass)
}

/// Input and message kinds selected for a track at the start of a MIDI record pass.
#[derive(Clone, Debug)]
pub struct MidiRecordInput {
    track: TrackId,
    route: Route,
    filter: [bool; 16],
}

/// The MIDI Input Filter in effect, as a capture keeps it from when it starts
/// ([`midi_record_filter`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiRecordFilter([bool; 16]);

/// The MIDI Input Filter in effect now: what a capture that starts now keeps out.
pub fn midi_record_filter(e: &Engine) -> MidiRecordFilter {
    MidiRecordFilter(midi_filter(e.session()))
}

impl MidiRecordInput {
    /// `track`'s MIDI input as it is now, keeping out what `filter` (kept from when the capture
    /// started) does. `None` for a track that is not there.
    pub fn of_track(e: &Engine, track: TrackId, filter: MidiRecordFilter) -> Option<Self> {
        e.session().track(track).map(|t| Self { track, route: t.mixer.input.clone(), filter: filter.0 })
    }

    /// The track that takes this input.
    pub fn track(&self) -> TrackId {
        self.track
    }
}

/// The MIDI inputs of the record-enabled MIDI and instrument tracks, to keep from the start of a
/// record pass and hand to [`add_midi_recording_from`] at its end.
///
/// Rust callers that stored or unpacked `(TrackId, Route)` pairs should keep the returned
/// `Vec<MidiRecordInput>` intact and pass it by slice. The pairs alone cannot recover the filter
/// in effect at pass start. The `setup.midi_input_filter` command still accepts `filter` and `allow`.
pub fn midi_record_inputs(e: &Engine) -> Vec<MidiRecordInput> {
    let filter = midi_filter(e.session());
    e.session().tracks.iter().filter(|t| records_midi_on(t)).map(|t| MidiRecordInput { track: t.id, route: t.mixer.input.clone(), filter }).collect()
}

/// [`add_midi_recording`] for the tracks that were in record when the pass started, with the MIDI
/// inputs they had then (`inputs`, from [`midi_record_inputs`]), and for a pass that went over
/// `range` as `pass` says. What a pass records is settled when it starts: a track listed takes
/// the events of that input for the whole pass, so changing the filter, device or channel while recording
/// does not throw away what it already recorded, and neither does taking it out of record. A
/// track that is not listed gets nothing, also when it was record-enabled during the pass: it
/// would get what was played before that, and the caller that waits for the end of the take
/// decides whether to wait by this same list.
pub fn add_midi_recording_from(
    e: &mut Engine,
    range: Range,
    pass: MidiPass,
    events: &[MidiTakeEvent],
    devices: &[String],
    inputs: &[MidiRecordInput],
    same_pass: bool,
) -> MidiTake {
    add_midi_take(e, range, range.end, pass, events, devices, inputs, same_pass)
}

/// What each track of `inputs` took of `events` over `range` (read up to `read_to`, see
/// [`add_midi_take`]), for the tracks that took anything, and the places input was dropped.
#[allow(clippy::type_complexity)]
fn take_sequences(
    s: &Session,
    range: Range,
    read_to: Samples,
    pass: MidiPass,
    events: &[MidiTakeEvent],
    devices: &[String],
    inputs: &[MidiRecordInput],
) -> (usize, Vec<(TrackId, String, Sequence)>) {
    let read = Range::new(range.start, read_to.max(range.end));
    let gaps =
        events.iter().take(MAX_MIDI_TAKE_EVENTS).filter(|ev| ev.status == MidiTakeEvent::LOST && ev.at >= range.start && ev.at < range.end).count()
            + usize::from(events.len() > MAX_MIDI_TAKE_EVENTS);
    let takes = s
        .tracks
        .iter()
        .filter_map(|t| {
            let input = inputs.iter().find(|i| i.track == t.id)?;
            Some((t.id, t.name.clone(), recorded_sequence(s, &input.filter, &MidiInput::of(&input.route), read, pass, events, devices)))
        })
        .filter(|(_, _, seq)| !seq.notes.is_empty() || !seq.ctrls.is_empty())
        .collect();
    (gaps, takes)
}

/// [`add_midi_recording_from`], with the notes read up to `read_to` (not before the end of
/// `range`): a key let go after the end of the clip is a note that runs past it, held as long as
/// it was. The clips span `range`.
#[allow(clippy::too_many_arguments)]
fn add_midi_take(
    e: &mut Engine,
    range: Range,
    read_to: Samples,
    pass: MidiPass,
    events: &[MidiTakeEvent],
    devices: &[String],
    inputs: &[MidiRecordInput],
    same_pass: bool,
) -> MidiTake {
    let before = e.session_arc();
    let mut out = MidiTake::default();
    if range.len() <= 0 {
        return out;
    }
    let (gaps, takes) = take_sequences(e.session(), range, read_to, pass, events, devices, inputs);
    out.gaps = gaps;
    for (tid, name, seq) in takes {
        let s = e.session_mut();
        let cid = s.new_clip_id();
        crate::edit::place_clip(s, tid, Clip::midi(cid, name, range.start, range.len(), seq));
        out.clips.push(cid);
    }
    if !out.clips.is_empty() && !same_pass {
        e.push_undo("Record", before);
    }
    out
}

/// The largest retrospective take: what Event › Retrospective Record turns into clips at once.
pub const MAX_RETRO_EVENTS: usize = 16_384;

/// Event › Retrospective Record from MIDI played outside a record pass: `events` (timeline
/// positions in the order played, read in a line) become a clip over `range` on each track of
/// `inputs` whose input took any of them (less what the MIDI Input Filter each carries keeps
/// out), as a take of a pass over `range` would, in one undo step. A key let go after the end of
/// `range` (held over the end of a loop, whose release the caller moved on by the rounds it was
/// held over) is one note that runs past the end of the clip, as long as it was held. Only the
/// last [`MAX_RETRO_EVENTS`] events count. A key still down at the end (let go after Stop, which
/// is not seen) is the shortest note. The notes as played are kept for Restore Performance, and
/// Input Quantize applies when it is on.
///
/// With `add`, a second Retrospective Record of the same playback: nothing already on a track is
/// cleared or stretched. A note goes into whatever MIDI clip on its track is where it was played
/// (not a time- or edit-locked one, which is left as it is), else into a new clip over the stretch
/// of the range free of such clips it was played in, laid over a locked clip there as a take
/// recorded over it is.
pub fn add_retro_recording(
    e: &mut Engine,
    range: Range,
    events: &[MidiTakeEvent],
    devices: &[String],
    inputs: &[MidiRecordInput],
    add: bool,
) -> MidiTake {
    let before = e.session_arc();
    let mut out = MidiTake::default();
    if range.len() <= 0 {
        return out;
    }
    // The cap first: the releases added below must not push out what was played.
    let mut events = events[events.len().saturating_sub(MAX_RETRO_EVENTS)..].to_vec();
    release_keys_still_down(&mut events);
    let read_to = events.iter().map(|x| x.at.saturating_add(1)).max().unwrap_or(range.end);
    let (gaps, takes) = take_sequences(e.session(), range, read_to, MidiPass::Linear, &events, devices, inputs);
    out.gaps = gaps;
    for (tid, name, mut seq) in takes {
        let s = e.session_mut();
        let mut performance = crate::cmd::event_more::retro_sequence(s, range, &mut seq);
        out.notes += seq.notes.len();
        if add {
            let (clips, added) = add_to_track(s, tid, &name, range, seq, performance);
            out.added += added;
            for cid in clips {
                if !out.clips.contains(&cid) {
                    out.clips.push(cid);
                }
            }
        } else {
            seq.sort();
            performance.sort();
            let cid = s.new_clip_id();
            crate::edit::place_clip(s, tid, Clip::midi(cid, name, range.start, range.len(), seq));
            s.midi_originals.insert(cid.0, performance);
            out.clips.push(cid);
        }
    }
    if !out.clips.is_empty() {
        e.push_undo("Retrospective Record", before);
    }
    out
}

/// [`add_retro_recording`] with `add` for track `tid`: `seq` and `performance` (ticks from
/// `range.start`, their notes in the same order) go into the clips they were played in, or new
/// clips over the free stretches of `range` they were played in (a locked clip is left as it is
/// and counts as free: a new clip goes over it, as a take recorded over it does). The clips they
/// went into, and how many of them were there before.
fn add_to_track(s: &mut Session, tid: TrackId, name: &str, range: Range, seq: Sequence, performance: Sequence) -> (Vec<ClipId>, usize) {
    let sr = s.sample_rate;
    let tick = |s: &Session, at: Samples| s.tempo.samples_to_ticks(at, sr);
    let base = tick(s, range.start);
    // Where each note and controller goes: an existing clip, or a free stretch of the range.
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum Home {
        Clip(ClipId),
        Free(Samples, Samples),
    }
    // The clips on the track a note may go into: number, span in ticks and in samples, and
    // whether it is a MIDI clip. A time- or edit-locked clip is left as it is, as by a take
    // recorded over it: what was played there goes into a clip of its own laid over it.
    let clips: Vec<(ClipId, i64, i64, Samples, Samples, bool)> = s
        .track(tid)
        .map(|t| {
            t.clips()
                .iter()
                .filter(|c| !crate::edit::locked(c))
                .map(|c| {
                    let end = c.start.saturating_add(c.length);
                    (c.id, tick(s, c.start), tick(s, end), c.start, end, matches!(c.content, ClipContent::Midi { .. }))
                })
                .collect()
        })
        .unwrap_or_default();
    // The stretches of the range no clip covers.
    let mut free: Vec<(Samples, Samples)> = Vec::new();
    let mut at = range.start;
    let mut spans: Vec<(Samples, Samples)> = clips.iter().map(|c| (c.3, c.4)).filter(|(b, e)| *b < range.end && *e > range.start).collect();
    spans.sort_unstable();
    for (b, e) in spans {
        if b > at {
            free.push((at, b.min(range.end)));
        }
        at = at.max(e);
    }
    if at < range.end {
        free.push((at, range.end));
    }
    let home = |s: &Session, rel: i64| -> (Home, i64) {
        let abs = base.saturating_add(rel);
        if let Some(c) = clips.iter().find(|c| c.5 && (c.1..c.2).contains(&abs)) {
            return (Home::Clip(c.0), abs.saturating_sub(c.1));
        }
        if let Some(f) = free.iter().copied().find(|(b, e)| (tick(s, *b)..tick(s, *e)).contains(&abs)) {
            return (Home::Free(f.0, f.1), abs.saturating_sub(tick(s, f.0)));
        }
        // Neither (a range shorter than a tick, or a clip that is not MIDI there): the nearest MIDI
        // clip, inside it, or the first free stretch; never a clip over the whole range.
        let inside = |at: i64, from: i64, to: i64| at.clamp(from, to.saturating_sub(1).max(from)).saturating_sub(from);
        let near = clips.iter().filter(|c| c.5).min_by_key(|c| if abs < c.1 { c.1 - abs } else { abs.saturating_sub(c.2) });
        match (near, free.first()) {
            (Some(c), _) => (Home::Clip(c.0), inside(abs, c.1, c.2)),
            (None, Some(f)) => (Home::Free(f.0, f.1), inside(abs, tick(s, f.0), tick(s, f.1))),
            (None, None) => (Home::Free(range.start, range.end), rel.max(0)),
        }
    };
    // The span in ticks of a home, for a quantized note that would leave it.
    let span = |s: &Session, h: Home| match h {
        Home::Clip(cid) => clips.iter().find(|c| c.0 == cid).map_or(0, |c| c.2.saturating_sub(c.1)),
        Home::Free(b, e) => tick(s, e).saturating_sub(tick(s, b)),
    };
    let mut adds: Vec<(Home, Sequence, Sequence)> = Vec::new();
    let mut put = |h: Home, f: &mut dyn FnMut(&mut Sequence, &mut Sequence)| {
        let i = adds.iter().position(|a| a.0 == h).unwrap_or_else(|| {
            adds.push((h, Sequence::default(), Sequence::default()));
            adds.len() - 1
        });
        if let Some(a) = adds.get_mut(i) {
            f(&mut a.1, &mut a.2);
        }
    };
    for (n, played) in seq.notes.iter().zip(&performance.notes) {
        // By where it was played; quantized, it stays in that clip, else it stays as played.
        let (h, played_at) = home(s, played.start);
        let shift = played_at.saturating_sub(played.start);
        let quantized = n.start.saturating_add(shift);
        let mut note = *n;
        note.start = if (0..span(s, h)).contains(&quantized) { quantized } else { played_at };
        let mut as_played = *played;
        as_played.start = played_at;
        put(h, &mut |q, o| {
            q.notes.push(note);
            o.notes.push(as_played);
        });
    }
    for c in &seq.ctrls {
        let (h, t) = home(s, c.tick);
        let mut c = *c;
        c.tick = t;
        put(h, &mut |q, o| {
            q.ctrls.push(c);
            o.ctrls.push(c);
        });
    }
    let mut out = Vec::new();
    let mut added = 0;
    for (h, mut add, mut played) in adds {
        add.sort();
        played.sort();
        match h {
            Home::Clip(cid) => {
                let Some(ClipContent::Midi { sequence }) = s.find_clip_mut(cid).map(|c| &mut c.content) else { continue };
                added += 1;
                let earlier = sequence.clone();
                sequence.notes.extend(add.notes);
                sequence.ctrls.extend(add.ctrls);
                sequence.sort();
                let original = s.midi_originals.entry(cid.0).or_insert(earlier);
                original.notes.extend(played.notes);
                original.ctrls.extend(played.ctrls);
                original.sort();
                out.push(cid);
            }
            Home::Free(b, e) => {
                let cid = s.new_clip_id();
                crate::edit::place_clip(s, tid, Clip::midi(cid, name.to_string(), b, e.saturating_sub(b).max(1), add));
                s.midi_originals.insert(cid.0, played);
                out.push(cid);
            }
        }
    }
    (out, added)
}

/// A key pressed and not released later in `events` gets a release where it was pressed: the
/// shortest note.
fn release_keys_still_down(events: &mut Vec<MidiTakeEvent>) {
    let key = |e: &MidiTakeEvent| (e.device, e.status & 0x0F, e.data1 & 0x7F);
    let is_on = |e: &MidiTakeEvent| e.status & 0xF0 == 0x90 && e.data2 & 0x7F != 0;
    let is_note = |e: &MidiTakeEvent| matches!(e.status & 0xF0, 0x80 | 0x90);
    // From the end: whether a later note message of the same key follows (a release, or a
    // press that ends this one).
    let mut later = std::collections::HashSet::new();
    let mut unreleased = Vec::new();
    for (i, e) in events.iter().enumerate().rev() {
        if !is_note(e) {
            continue;
        }
        if is_on(e) && !later.contains(&key(e)) {
            unreleased.push(i);
        }
        later.insert(key(e));
    }
    // `unreleased` runs from the end, so each insertion leaves the earlier indices in place.
    for i in unreleased {
        let on = events[i];
        events.insert(i + 1, MidiTakeEvent { status: 0x80 | (on.status & 0x0F), data2: 0, ..on });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use soundcraft_model::ClipContent;

    fn armed(e: &mut Engine, name: &str, input: &str) -> TrackId {
        let id = e.execute("track.new", &json!({"name": name, "kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap();
        e.execute("track.input", &json!({"tracks": [id], "input": input})).unwrap();
        e.execute("mix.record_arm", &json!({"tracks": [id], "value": true})).unwrap();
        TrackId(id)
    }

    fn midi_take_sequence(
        s: &Session,
        input: &MidiInput<'_>,
        range: Range,
        pass: MidiPass,
        events: &[MidiTakeEvent],
        devices: &[String],
    ) -> Sequence {
        recorded_sequence(s, &midi_filter(s), input, range, pass, events, devices)
    }

    fn ev(at: Samples, device: u8, status: u8, data1: u8, data2: u8) -> MidiTakeEvent {
        MidiTakeEvent { at, device, status, data1, data2 }
    }

    fn sequence(e: &Engine, t: TrackId, range: Range) -> Sequence {
        let clip = e.session().track(t).unwrap().clips().first().unwrap().clone();
        assert_eq!(clip.range(), range);
        let ClipContent::Midi { sequence } = clip.content else { panic!("not a MIDI clip") };
        sequence
    }

    #[test]
    fn midi_played_during_a_pass_becomes_a_clip_on_each_record_enabled_midi_track() {
        let mut e = Engine::default();
        let all = armed(&mut e, "Keys", "none");
        let pad = armed(&mut e, "Pad", "MIDI:10:Pad");
        let idle = armed(&mut e, "Idle", "MIDI:*:Nothing");
        assert_eq!(e.session().busses.len(), 0, "a MIDI input is not a bus name");
        assert!(records_midi(&e));
        let events = [
            ev(40_000, 0, 0x90, 59, 80),  // before the pass, released inside it: from the pass start
            ev(48_000, 0, 0x90, 60, 100), // one beat at 120 bpm, 48 kHz: 24 000 samples = 960 ticks
            ev(50_000, 0, 0x80, 59, 0),
            ev(60_000, 1, 0x99, 36, 127),
            ev(72_000, 0, 0x80, 60, 30),
            ev(72_000, 0, 0xE0, 0, 96),
            ev(84_000, 1, 0x99, 36, 0),
            ev(90_000, 0, 0xB0, 64, 127),
            ev(95_000, 0, 0x90, 67, 90), // still down at the end
            ev(96_000, 0, 0x90, 72, 90), // after the pass
        ];
        let devices = ["Keys".to_string(), "Pad".to_string()];
        let range = Range::new(48_000, 96_000);
        let before = e.session().tracks.iter().map(|t| t.clips().len()).sum::<usize>();
        let take = add_midi_recording(&mut e, range, &events, &devices, false);
        assert_eq!((before, take.clips.len(), take.gaps), (0, 2, 0), "the track whose device was silent gets no clip");
        let keys = sequence(&e, all, range);
        let notes: Vec<(u8, u8, i64, i64, u8)> = keys.notes.iter().map(|n| (n.channel, n.pitch, n.start, n.length, n.release_velocity)).collect();
        assert_eq!(notes, [(0, 59, 0, 80, 0), (0, 60, 0, 960, 30), (9, 36, 480, 960, 64), (0, 67, 1880, 40, 64)]);
        assert_eq!(
            keys.ctrls.iter().map(|c| (c.tick, c.kind, c.value)).collect::<Vec<_>>(),
            [(960, CtrlKind::PitchBend, 4096), (1680, CtrlKind::Cc(64), 127)]
        );
        let pads = sequence(&e, pad, range);
        assert_eq!((pads.notes.len(), pads.notes[0].pitch, pads.ctrls.len()), (1, 36, 0), "only its device and channel");
        assert!(e.session().track(idle).unwrap().clips().is_empty());
        // One undo step for the pass; the input filter keeps kinds out.
        e.run("edit.undo").unwrap();
        assert_eq!(e.session().tracks.iter().map(|t| t.clips().len()).sum::<usize>(), 0);
        e.execute("setup.midi_input_filter", &json!({"filter": ["pitch_bend", "cc"]})).unwrap();
        add_midi_recording(&mut e, range, &events, &devices, false);
        assert!(sequence(&e, all, range).ctrls.is_empty());
        assert!(add_midi_recording(&mut e, Range::new(5, 5), &events, &devices, false).clips.is_empty());
    }

    #[test]
    fn a_retrospective_take_is_one_undo_step_quantized_with_its_performance_kept() {
        let mut e = Engine::default();
        let keys = armed(&mut e, "Keys", "none");
        e.execute("event.input_quantize", &json!({"enabled": true, "grid": "1/4"})).unwrap();
        let events = [ev(49_000, 0, 0x90, 60, 100), ev(60_000, 0, 0x80, 60, 0)];
        let range = Range::new(48_000, 60_001);
        let inputs = midi_record_inputs(&e);
        let take = add_retro_recording(&mut e, range, &events, &["Keys".to_string()], &inputs, false);
        assert_eq!(take.clips.len(), 1);
        assert_eq!(sequence(&e, keys, range).notes[0].start, 0, "quantized to the beat");
        assert_eq!(e.session().midi_originals.get(&take.clips[0].0).map(|s| s.notes[0].start), Some(40), "as played: 1000 samples late");
        assert_eq!(e.undo_label(), Some("Retrospective Record"));
        e.run("edit.undo").unwrap();
        assert!(e.session().track(keys).unwrap().clips().is_empty());
    }

    /// The notes (pitch, absolute tick) of every clip on `t`, with each clip's (start, length).
    fn clip_notes(e: &Engine, t: TrackId) -> Vec<((Samples, Samples), Vec<(u8, i64)>)> {
        let s = e.session();
        s.track(t)
            .unwrap()
            .clips()
            .iter()
            .map(|c| {
                let base = s.tempo.samples_to_ticks(c.start, s.sample_rate);
                let ClipContent::Midi { sequence } = &c.content else { return ((c.start, c.length), vec![]) };
                ((c.start, c.length), sequence.notes.iter().map(|n| (n.pitch, base + n.start)).collect())
            })
            .collect()
    }

    #[test]
    fn a_second_retrospective_take_keeps_the_first_clip_as_trimmed_and_fills_the_free_stretch() {
        let mut e = Engine::default();
        let keys = armed(&mut e, "Keys", "none");
        let inputs = midi_record_inputs(&e);
        let loop_range = Range::new(0, 96_000);
        let first = [ev(12_000, 0, 0x90, 60, 100), ev(18_000, 0, 0x80, 60, 0)];
        let take = add_retro_recording(&mut e, loop_range, &first, &["Keys".to_string()], &inputs, false);
        let a = take.clips[0];
        // Its end trimmed back to 48 000 between the two.
        e.session_mut().find_clip_mut(a).unwrap().length = 48_000;
        let second = [ev(72_000, 0, 0x90, 64, 100), ev(78_000, 0, 0x80, 64, 0)];
        let take = add_retro_recording(&mut e, loop_range, &second, &["Keys".to_string()], &inputs, true);
        assert_eq!(take.clips.len(), 1);
        assert_eq!(
            clip_notes(&e, keys),
            [((0, 48_000), vec![(60, 480)]), ((48_000, 48_000), vec![(64, 2880)])],
            "the first clip stays as it was left; the note after it goes into a clip over the free stretch"
        );
        e.run("edit.undo").unwrap();
        assert_eq!(clip_notes(&e, keys), [((0, 48_000), vec![(60, 480)])]);
    }

    #[test]
    fn a_second_retrospective_take_never_clears_the_pieces_of_the_first_clip() {
        let mut e = Engine::default();
        let keys = armed(&mut e, "Keys", "none");
        let inputs = midi_record_inputs(&e);
        let loop_range = Range::new(0, 96_000);
        let first = [ev(12_000, 0, 0x90, 60, 100), ev(18_000, 0, 0x80, 60, 0), ev(60_000, 0, 0x90, 62, 100), ev(66_000, 0, 0x80, 62, 0)];
        let a = add_retro_recording(&mut e, loop_range, &first, &["Keys".to_string()], &inputs, false).clips[0];
        // Separated at 48 000 into two clips, the second with a new number.
        e.execute("edit.separate", &json!({"tracks": [keys.0], "at": 48_000})).unwrap();
        assert_eq!(e.session().track(keys).unwrap().clips().len(), 2);
        let second = [ev(24_000, 0, 0x90, 64, 100), ev(30_000, 0, 0x80, 64, 0), ev(84_000, 0, 0x90, 65, 100), ev(90_000, 0, 0x80, 65, 0)];
        let _ = a;
        add_retro_recording(&mut e, loop_range, &second, &["Keys".to_string()], &inputs, true);
        assert_eq!(e.session().track(keys).unwrap().clips().len(), 2, "into the two pieces");
        let all: Vec<(u8, i64)> = clip_notes(&e, keys).into_iter().flat_map(|(_, n)| n).collect();
        for (pitch, tick) in [(60, 480), (62, 2400), (64, 960), (65, 3360)] {
            assert!(all.contains(&(pitch, tick)), "{pitch} at {tick} is kept: {all:?}");
        }
        assert!(audible(&e, keys), "every note starts inside its clip");
    }

    /// Whether every note of every clip on `t` starts inside its clip.
    fn audible(e: &Engine, t: TrackId) -> bool {
        let s = e.session();
        s.track(t).unwrap().clips().iter().all(|c| {
            let len = s.tempo.samples_to_ticks(c.start + c.length, s.sample_rate) - s.tempo.samples_to_ticks(c.start, s.sample_rate);
            match &c.content {
                ClipContent::Midi { sequence } => sequence.notes.iter().all(|n| (0..len).contains(&n.start)),
                _ => true,
            }
        })
    }

    #[test]
    fn a_second_retrospective_take_leaves_a_locked_clip_as_it_is() {
        for time_lock in [false, true] {
            let mut e = Engine::default();
            let keys = armed(&mut e, "Keys", "none");
            let inputs = midi_record_inputs(&e);
            let loop_range = Range::new(0, 96_000);
            let first = [ev(12_000, 0, 0x90, 60, 100), ev(18_000, 0, 0x80, 60, 0)];
            let a = add_retro_recording(&mut e, loop_range, &first, &["Keys".to_string()], &inputs, false).clips[0];
            {
                let c = e.session_mut().find_clip_mut(a).unwrap();
                if time_lock {
                    c.time_locked = true;
                } else {
                    c.edit_locked = true;
                }
            }
            let before = e.session().find_clip(a).map(|(_, c)| c.clone()).unwrap();
            let originals = e.session().midi_originals.get(&a.0).cloned();
            let second = [ev(36_000, 0, 0x90, 64, 100), ev(42_000, 0, 0x80, 64, 0)];
            let take = add_retro_recording(&mut e, loop_range, &second, &["Keys".to_string()], &inputs, true);
            let after = e.session().find_clip(a).map(|(_, c)| c.clone()).unwrap();
            assert_eq!(after, before, "the locked clip is not changed (time lock {time_lock})");
            assert_eq!(e.session().midi_originals.get(&a.0).cloned(), originals);
            // As a take recorded over a locked clip: a clip of its own over it, the locked clip kept whole.
            assert_eq!(take.clips.len(), 1);
            assert_ne!(take.clips[0], a);
            assert_eq!(take.added, 0);
            assert!(clip_notes(&e, keys).iter().any(|(_, n)| n.contains(&(64, 1440))), "the note is kept: {:?}", clip_notes(&e, keys));
        }
    }

    #[test]
    fn a_quantized_note_of_a_second_take_stays_in_the_clip_it_was_played_in() {
        let mut e = Engine::default();
        let keys = armed(&mut e, "Keys", "none");
        let inputs = midi_record_inputs(&e);
        let loop_range = Range::new(0, 96_000);
        let first = [ev(12_000, 0, 0x90, 60, 100), ev(18_000, 0, 0x80, 60, 0), ev(60_000, 0, 0x90, 62, 100), ev(66_000, 0, 0x80, 62, 0)];
        add_retro_recording(&mut e, loop_range, &first, &["Keys".to_string()], &inputs, false);
        e.execute("edit.separate", &json!({"tracks": [keys.0], "at": 48_000})).unwrap();
        e.execute("event.input_quantize", &json!({"enabled": true, "grid": "1/4"})).unwrap();
        // Played 1000 samples before the cut: the grid would move it onto the next piece.
        let second = [ev(47_000, 0, 0x90, 64, 100), ev(47_500, 0, 0x80, 64, 0)];
        add_retro_recording(&mut e, loop_range, &second, &["Keys".to_string()], &inputs, true);
        assert!(audible(&e, keys));
        let s = e.session();
        let first_piece = &s.track(keys).unwrap().clips()[0];
        let ClipContent::Midi { sequence } = &first_piece.content else { panic!() };
        assert!(sequence.notes.iter().any(|n| n.pitch == 64), "in the piece it was played in");
        assert!(s.midi_originals.get(&first_piece.id.0).is_some_and(|o| o.notes.iter().any(|n| n.pitch == 64)), "with its notes as played");
    }

    #[test]
    fn a_retrospective_take_keeps_a_note_let_go_past_the_clip_end_whole_and_the_clip_after_it() {
        let mut e = Engine::default();
        let keys = armed(&mut e, "Keys", "none");
        // A clip already after the end of the take's range: left as it is.
        e.execute("event.retrospective_record", &json!({"track": keys.0, "notes": [{"pitch": 72, "start_ticks": 4800}]})).unwrap();
        let range = Range::new(0, 96_000);
        // Key 60 let go 24 000 samples after the clip end; key 62 pressed in the last sample.
        let events = [ev(84_000, 0, 0x90, 60, 100), ev(95_999, 0, 0x90, 62, 100), ev(96_100, 0, 0x80, 62, 0), ev(120_000, 0, 0x80, 60, 0)];
        let inputs = midi_record_inputs(&e);
        let take = add_retro_recording(&mut e, range, &events, &["Keys".to_string()], &inputs, false);
        assert_eq!(take.clips.len(), 1);
        let clip = e.session().find_clip(take.clips[0]).map(|(_, c)| (c.start, c.length)).unwrap();
        assert_eq!(clip, (0, 96_000), "the clip spans the range");
        let notes: Vec<(u8, i64, i64)> = sequence(&e, keys, range).notes.iter().map(|n| (n.pitch, n.start, n.length)).collect();
        assert_eq!(notes, [(60, 3360, 1440), (62, 3839, 4)], "one note as long as it was held");
        assert_eq!(e.session().track(keys).unwrap().clips().len(), 2, "the clip after the range stays");
    }

    #[test]
    fn a_key_held_into_the_punch_in_is_recorded_from_the_punch_in() {
        // Reference Guide p.822: played before the punch-in point, released after it.
        let s = Session::default();
        let range = Range::new(48_000, 144_000);
        let events = [
            ev(24_000, 0, 0x90, 60, 100), // held into the range
            ev(30_000, 0, 0x90, 62, 100), // pressed and released before it: nothing
            ev(36_000, 0, 0x80, 62, 0),
            ev(40_000, 0, 0x90, 64, 90), // another one released before it
            ev(44_000, 0, 0x80, 64, 0),
            ev(72_000, 0, 0x80, 60, 30), // the held key, released one quarter into the range
            ev(96_000, 0, 0x90, 67, 100),
            ev(120_000, 0, 0x80, 67, 0),
        ];
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Linear, &events, &[]));
        assert_eq!(got, [(0, 60, 0, 960, 100, 30), (0, 67, 1920, 960, 100, 0)]);
        // A key still down at the end of the range covers all of it.
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Linear, &events[..1], &[]));
        assert_eq!(got, [(0, 60, 0, 3840, 100, 64)]);
    }

    #[test]
    fn the_same_pitch_on_two_devices_is_two_notes_and_lost_input_ends_only_its_device() {
        let mut e = Engine::default();
        let all = armed(&mut e, "Keys", "none");
        let range = Range::new(0, 96_000);
        let events = [
            ev(0, 0, 0x90, 60, 100),
            ev(12_000, 1, 0x90, 60, 90), // the same pitch and channel from another device
            ev(24_000, 0, 0x80, 60, 0),  // ends the first device's note only
            ev(24_000, 0, 0x90, 64, 100),
            ev(36_000, 0, MidiTakeEvent::LOST, 0, 0), // device 0 lost input: its note-off never comes
            ev(48_000, 1, 0x80, 60, 0),
            ev(60_000, 1, 0x90, 67, 100),
            ev(72_000, u8::MAX, MidiTakeEvent::LOST, 0, 0), // every device
            ev(200_000, 0, MidiTakeEvent::LOST, 0, 0),      // after the pass
        ];
        let take = add_midi_recording(&mut e, range, &events, &["A".to_string(), "B".to_string()], false);
        assert_eq!((take.clips.len(), take.gaps), (1, 2), "the take says it is incomplete");
        let notes: Vec<(u8, i64, i64)> = sequence(&e, all, range).notes.iter().map(|n| (n.pitch, n.start, n.length)).collect();
        assert_eq!(notes, [(60, 0, 960), (60, 480, 1440), (64, 960, 480), (67, 2400, 480)]);
    }
    /// `(channel, pitch, start, length, velocity, release velocity)` of every note.
    fn notes_of(seq: &Sequence) -> Vec<(u8, u8, i64, i64, u8, u8)> {
        seq.notes.iter().map(|n| (n.channel, n.pitch, n.start, n.length, n.velocity, n.release_velocity)).collect()
    }

    #[test]
    fn note_edge_cases_make_the_notes_a_player_would_expect() {
        // 120 bpm at 48 kHz: a quarter note is 24 000 samples and 960 ticks.
        let s = Session::default();
        let range = Range::new(0, 96_000);
        let q = 24_000;
        let cases: [(&str, Vec<MidiTakeEvent>, Vec<(u8, u8, i64, i64, u8, u8)>); 7] = [
            (
                "the same key again without a release: the first note ends where the second starts",
                vec![ev(0, 0, 0x90, 60, 100), ev(q, 0, 0x90, 60, 90), ev(2 * q, 0, 0x80, 60, 0)],
                vec![(0, 60, 0, 960, 100, 64), (0, 60, 960, 960, 90, 0)],
            ),
            ("a note-on with velocity 0 is a release", vec![ev(0, 0, 0x90, 60, 100), ev(q, 0, 0x90, 60, 0)], vec![(0, 60, 0, 960, 100, 64)]),
            ("a note-off keeps its release velocity", vec![ev(0, 0, 0x90, 60, 100), ev(q, 0, 0x80, 60, 30)], vec![(0, 60, 0, 960, 100, 30)]),
            (
                "data bytes above 127 are masked",
                vec![ev(0, 0, 0x91, 0x80 | 60, 0x80 | 100), ev(q, 0, 0x81, 0x80 | 60, 0xFF)],
                vec![(1, 60, 0, 960, 100, 127)],
            ),
            ("a key still down at the end of the pass ends there", vec![ev(q, 0, 0x90, 60, 100)], vec![(0, 60, 960, 2880, 100, 64)]),
            ("a release without a key down is nothing", vec![ev(q, 0, 0x80, 60, 0), ev(q, 0, 0x90, 61, 0)], vec![]),
            (
                "a note on and off at the same sample is one tick long, not empty",
                vec![ev(q, 0, 0x90, 60, 100), ev(q, 0, 0x80, 60, 0)],
                vec![(0, 60, 960, 1, 100, 0)],
            ),
        ];
        for (what, events, want) in cases {
            let seq = midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Linear, &events, &[]);
            assert_eq!(notes_of(&seq), want, "{what}");
            assert!(seq.notes.iter().all(|n| n.length > 0 && n.pitch < 128 && n.velocity < 128 && n.channel < 16), "{what}");
        }
        // Controller data is masked too: a pitch bend of two 0xFF bytes is full up, not more.
        let seq =
            midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Linear, &[ev(0, 0, 0xE0, 0xFF, 0xFF), ev(0, 0, 0xB0, 0x87, 0xFF)], &[]);
        assert_eq!(seq.ctrls.iter().map(|c| (c.kind, c.value)).collect::<Vec<_>>(), [(CtrlKind::PitchBend, 8191), (CtrlKind::Cc(7), 127)]);
    }

    #[test]
    fn a_note_held_across_the_loop_point_is_split_at_it() {
        // A loop of four quarter notes (3840 ticks), recorded over several times: the timeline
        // position goes back to the start, so a release can be earlier than its key press.
        let s = Session::default();
        let (q, range) = (24_000, Range::new(0, 96_000));
        let events = [
            ev(q / 2, 0, 0x90, 64, 100), // within one time round: an ordinary note
            ev(q, 0, 0x80, 64, 0),
            ev(3 * q + q / 2, 0, 0x90, 60, 100), // pressed half a quarter before the loop point…
            ev(q / 2, 0, 0x80, 60, 40),          // …released half a quarter after it
            ev(3 * q, 0, 0x90, 67, 100),         // pressed, then pressed again after the loop point
            ev(q, 0, 0x90, 67, 90),
            ev(2 * q, 0, 0x80, 67, 0),
            ev(3 * q, 1, 0x90, 72, 100), // its device loses input after the loop point
            ev(q, 1, MidiTakeEvent::LOST, 0, 0),
            ev(3 * q, 0, 0x90, 48, 100), // released exactly at the loop start: nothing after it
            ev(0, 0, 0x80, 48, 0),
        ];
        let seq = midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Loop { stopped: None, marked: false }, &events, &[]);
        let mut got = notes_of(&seq);
        got.sort_by_key(|n| (n.1, n.2));
        let want = [
            (0, 48, 2880, 960, 100, 64),
            (0, 60, 0, 480, 100, 40),    // from the loop start to the release
            (0, 60, 3360, 480, 100, 64), // from the key press to the loop point
            (0, 64, 480, 480, 100, 0),
            (0, 67, 0, 960, 100, 64), // the first press, carried over the loop point…
            (0, 67, 960, 960, 90, 0), // …ends where the key is pressed again
            (0, 67, 2880, 960, 100, 64),
            (0, 72, 0, 960, 100, 64),
            (0, 72, 2880, 960, 100, 64),
        ];
        assert_eq!(got, want);
        assert!(seq.notes.iter().all(|n| n.start >= 0 && n.start + n.length <= 3840), "every note is inside the loop");
    }

    #[test]
    fn a_note_held_into_the_next_round_is_split_even_when_its_release_is_later_on_the_timeline() {
        // The same loop. The capture says where it went round; positions alone cannot.
        let s = Session::default();
        let (q, range) = (24_000, Range::new(0, 96_000));
        let wrap = ev(4 * q, u8::MAX, MidiTakeEvent::WRAP, 0, 0);
        let events = [
            ev(q / 2, 0, 0x90, 60, 100), // pressed at half a quarter in the first round…
            ev(q, 0, 0x90, 64, 100),     // (an ordinary note within the first round)
            ev(2 * q, 0, 0x80, 64, 0),
            ev(3 * q, 0, 0x90, 67, 100), // (held over two rounds)
            wrap,
            ev(q, 0, 0x80, 60, 40),      // …released at one quarter in the second
            ev(2 * q, 0, 0x90, 72, 100), // an ordinary note within the second round
            ev(3 * q, 0, 0x80, 72, 0),
            wrap,
            ev(q, 0, 0x80, 67, 0),
            ev(2 * q, 0, 0x90, 48, 100), // still down when the pass ends: to the end of the loop
        ];
        let held = events;
        let seq = midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Loop { stopped: None, marked: true }, &events, &[]);
        let mut got = notes_of(&seq);
        got.sort_by_key(|n| (n.1, n.2));
        let want = [
            (0, 48, 1920, 1920, 100, 64),
            (0, 60, 0, 480, 100, 40),    // from the loop start: up to its own start, so the two
            (0, 60, 480, 3360, 100, 64), // parts cover what was held and do not overlap
            (0, 64, 960, 960, 100, 0),
            (0, 67, 0, 2880, 100, 0), // held for more than a round: the whole loop
            (0, 67, 2880, 960, 100, 64),
            (0, 72, 1920, 960, 100, 0),
        ];
        assert_eq!(got, want);
        assert!(seq.notes.iter().all(|n| n.start >= 0 && n.start + n.length <= 3840), "every note is inside the loop");
        // Keys still down when the pass stops, after the loop went round. One was pressed at half
        // a quarter in the first round, one at three quarters in the second.
        let keys = [ev(q / 2, 0, 0x90, 60, 100), wrap, ev(3 * q, 0, 0x90, 64, 100), wrap];
        let stopped = |at: i64| {
            let mut got =
                notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Loop { stopped: Some(at), marked: true }, &keys, &[]));
            got.sort_by_key(|n| (n.1, n.2));
            got.iter().map(|n| (n.1, n.2, n.3)).collect::<Vec<_>>()
        };
        // Stopped at one quarter in the third round: the first key was held for two rounds and
        // covers the loop; the second went round once and is held from the loop start to the stop.
        assert_eq!(stopped(q), [(60, 0, 480), (60, 480, 3360), (64, 0, 960), (64, 2880, 960)]);
        // Stopped past both presses: both cover the loop, without overlapping themselves.
        assert_eq!(stopped(3 * q + q / 2), [(60, 0, 480), (60, 480, 3360), (64, 0, 2880), (64, 2880, 960)]);
        // Without the stop position a key still down counts as held to the end of the loop.
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Loop { stopped: None, marked: true }, &keys, &[]));
        assert_eq!(got.len(), 4, "{got:?}");
        // In one round a stop ends the key where it is, like the end of the range does.
        let one_round = [ev(q, 0, 0x90, 60, 100)];
        let got =
            notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Loop { stopped: Some(2 * q), marked: true }, &one_round, &[]));
        assert_eq!(got.iter().map(|n| (n.2, n.3)).collect::<Vec<_>>(), [(960, 960)]);
        let events = held;
        // The marks are not gaps: the take is complete.
        let mut e = Engine::default();
        armed(&mut e, "Keys", "none");
        assert_eq!(add_midi_recording(&mut e, range, &events, &[], false).gaps, 0);
    }

    #[test]
    fn a_release_stamped_before_its_press_in_a_pass_that_did_not_loop_is_one_short_note() {
        // The audio callback ran late: the key press was written down at 1 024, and the release,
        // taken by a later callback, at 672. Nothing went round.
        let s = Session::default();
        let range = Range::new(0, 96_000);
        let events = [ev(24_000, 0, 0x90, 60, 100), ev(23_000, 0, 0x80, 60, 40), ev(48_000, 0, 0x90, 64, 100), ev(72_000, 0, 0x80, 64, 0)];
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Linear, &events, &[]));
        assert_eq!(got, [(0, 60, 960, 1, 100, 40), (0, 64, 1920, 960, 100, 0)], "one note at the press, not two around the clip's ends");
        // The same entries from a loop take without marks are a note held across the loop point.
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Loop { stopped: None, marked: false }, &events, &[]));
        assert_eq!(got.iter().filter(|n| n.1 == 60).count(), 2);
        // In a loop take with marks no mark lies between the two: a late callback again.
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Loop { stopped: None, marked: true }, &events, &[]));
        assert_eq!(got, [(0, 60, 960, 1, 100, 40), (0, 64, 1920, 960, 100, 0)]);
        // A key pressed in the last sample of the range starts at the last tick that plays.
        let unmarked = MidiPass::Loop { stopped: None, marked: false };
        // In a take without marks, a key pressed there and released a tick's worth earlier in
        // the next round went round the loop: judged by where it was pressed, not where it starts.
        let round = [ev(95_999, 0, 0x90, 60, 100), ev(95_975, 0, 0x80, 60, 0)];
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, unmarked, &round, &[]));
        assert_eq!(got.iter().map(|n| (n.2, n.3)).collect::<Vec<_>>(), [(0, 3839), (3839, 1)], "the tail and the round after it");
        // Two positions within one tick: a release 22 samples before the press went round too,
        // and a release 22 samples after it is one short note.
        let near = [ev(24_011, 0, 0x90, 60, 100), ev(23_989, 0, 0x80, 60, 0)];
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, unmarked, &near, &[]));
        assert_eq!(got.iter().map(|n| (n.2, n.3)).collect::<Vec<_>>(), [(0, 960), (960, 2880)]);
        let forward = [ev(23_989, 0, 0x90, 60, 100), ev(24_011, 0, 0x80, 60, 0)];
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, unmarked, &forward, &[]));
        assert_eq!(got.iter().map(|n| (n.2, n.3)).collect::<Vec<_>>(), [(960, 1)]);
        // A controller there stays inside the clip too.
        let cc = [ev(95_999, 0, 0xB0, 7, 90)];
        let seq = midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Linear, &cc, &[]);
        assert_eq!(seq.ctrls.iter().map(|c| c.tick).collect::<Vec<_>>(), [3839]);
        let late = [ev(95_999, 0, 0x90, 60, 100)];
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Linear, &late, &[]));
        assert_eq!(got.iter().map(|n| (n.2, n.3)).collect::<Vec<_>>(), [(3839, 1)], "not at the tick of the clip's end");
        // A mark of the loop going round means nothing in a pass that did not loop.
        let marked = [ev(24_000, 0, 0x90, 60, 100), ev(96_000, u8::MAX, MidiTakeEvent::WRAP, 0, 0), ev(48_000, 0, 0x80, 60, 0)];
        let got = notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Linear, &marked, &[]));
        assert_eq!(got.iter().map(|n| (n.2, n.3)).collect::<Vec<_>>(), [(960, 960)]);
        // A punch range: a key pressed in it whose release is stamped before its start is one
        // short note at the press too, and a key pressed and released before it stays out.
        let punch = Range::new(48_000, 144_000);
        let events = [
            ev(30_000, 0, 0x90, 62, 100),
            ev(36_000, 0, 0x80, 62, 0),
            ev(49_000, 0, 0x90, 60, 100),
            ev(47_000, 0, 0x80, 60, 40),
            ev(72_000, 0, 0x90, 64, 100),
            ev(47_400, 0, 0xB0, 64, 127), // a controller stamped there is still left out
            ev(47_500, u8::MAX, MidiTakeEvent::LOST, 0, 0),
        ];
        let seq = midi_take_sequence(&s, &MidiInput::default(), punch, MidiPass::Linear, &events, &[]);
        assert_eq!(notes_of(&seq), [(0, 60, 40, 1, 100, 40), (0, 64, 960, 1, 100, 64)]);
        assert!(seq.ctrls.is_empty());
    }

    #[test]
    fn the_stop_position_of_a_loop_pass_is_not_one_of_the_capped_entries() {
        // Exactly as many entries as a take keeps, the last a key that is still down at the stop.
        let s = Session::default();
        let range = Range::new(0, 96_000);
        let mut events = vec![ev(-1, 0, 0xB0, 1, 0); MAX_MIDI_TAKE_EVENTS - 1];
        events.push(ev(24_000, 0, 0x90, 60, 100));
        let got =
            notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Loop { stopped: Some(48_000), marked: true }, &events, &[]));
        assert_eq!(got.iter().map(|n| (n.2, n.3)).collect::<Vec<_>>(), [(960, 960)], "the key ends at the stop, not at the loop end");
        let mut e = Engine::default();
        armed(&mut e, "Keys", "none");
        let inputs = midi_record_inputs(&e);
        let take = add_midi_recording_from(&mut e, range, MidiPass::Loop { stopped: Some(48_000), marked: true }, &events, &[], &inputs, false);
        assert_eq!((take.clips.len(), take.gaps), (1, 0), "and a full take is not reported as cut");
        // One entry more and the take is cut: the stop may be in a round whose mark was cut off,
        // so the key is held to the end of the loop instead of ending early.
        events.push(ev(96_000, u8::MAX, MidiTakeEvent::WRAP, 0, 0));
        let got =
            notes_of(&midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Loop { stopped: Some(48_000), marked: true }, &events, &[]));
        assert_eq!(got.iter().map(|n| (n.2, n.3)).collect::<Vec<_>>(), [(960, 2880)]);
    }

    #[test]
    fn a_track_taken_out_of_record_during_the_pass_keeps_what_it_recorded() {
        let mut e = Engine::default();
        let t = armed(&mut e, "Keys", "none");
        let range = Range::new(0, 48_000);
        let events = [ev(100, 0, 0x90, 60, 100), ev(200, 0, 0x80, 60, 0)];
        let inputs = midi_record_inputs(&e);
        e.execute("mix.record_arm", &json!({"tracks": [t.0], "value": false})).unwrap();
        let take = add_midi_recording_from(&mut e, range, MidiPass::Linear, &events, &[], &inputs, false);
        assert_eq!(take.clips.len(), 1, "it was record-enabled when the pass started");
        assert_eq!(notes_of(&sequence(&e, t, range)).iter().map(|n| n.1).collect::<Vec<_>>(), [60]);
        // A track that was not record-enabled at the start, and is not now, records nothing.
        e.run("edit.undo").unwrap();
        assert!(add_midi_recording_from(&mut e, range, MidiPass::Linear, &events, &[], &[], false).clips.is_empty());
        // Nor does one that was put in record during the pass: it would get what was played
        // before that, and nobody waited for the end of its take.
        e.execute("mix.record_arm", &json!({"tracks": [t.0], "value": true})).unwrap();
        assert!(add_midi_recording_from(&mut e, range, MidiPass::Linear, &events, &[], &[], false).clips.is_empty());
        assert!(e.session().track(t).unwrap().clips().is_empty());
    }

    #[test]
    fn a_midi_take_keeps_its_starting_filter_until_the_next_pass() {
        let mut e = Engine::default();
        let t = armed(&mut e, "Keys", "none");
        let range = Range::new(12_000, 48_000);
        let events = [
            ev(0, 0, 0x90, 60, 100), // held through the punch
            ev(18_000, 0, 0x80, 60, 0),
            ev(24_000, 0, 0x90, 62, 100),
            ev(36_000, 0, 0x80, 62, 0),
        ];
        let inputs = midi_record_inputs(&e);
        e.execute("setup.midi_input_filter", &json!({"mode": "all_except", "kinds": ["notes"]})).unwrap();
        let first = add_midi_recording_from(&mut e, range, MidiPass::Linear, &events, &[], &inputs, false);
        assert_eq!(first.clips.len(), 1);
        assert_eq!(sequence(&e, t, range).notes.iter().map(|n| (n.pitch, n.start)).collect::<Vec<_>>(), [(60, 0), (62, 480)]);

        e.run("edit.undo").unwrap();
        assert!(e.session().edit.flag("midi.filter.notes"), "undoing Record keeps the new filter");
        let next = midi_record_inputs(&e);
        e.execute("setup.midi_input_filter", &json!({"allow": ["notes"]})).unwrap();
        assert!(add_midi_recording_from(&mut e, range, MidiPass::Linear, &events, &[], &next, false).clips.is_empty());
        assert_eq!(add_midi_recording(&mut e, range, &events, &[], false).clips.len(), 1);
    }

    #[test]
    fn a_track_records_the_input_it_had_when_the_pass_started() {
        let mut e = Engine::default();
        let t = armed(&mut e, "Keys", "MIDI:*:A");
        let other = armed(&mut e, "Other", "MIDI:*:B");
        let devices = ["A".to_string(), "B".to_string()];
        let range = Range::new(0, 48_000);
        let events = [ev(100, 0, 0x90, 60, 100), ev(200, 0, 0x80, 60, 0), ev(300, 1, 0x90, 72, 100), ev(400, 1, 0x80, 72, 0)];
        let inputs = midi_record_inputs(&e);
        assert_eq!(inputs.len(), 2);
        // During the pass the first track is switched to device B.
        e.execute("track.input", &json!({"tracks": [t.0], "input": "MIDI:*:B"})).unwrap();
        let take = add_midi_recording_from(&mut e, range, MidiPass::Linear, &events, &devices, &inputs, false);
        assert_eq!(take.clips.len(), 2);
        assert_eq!(notes_of(&sequence(&e, t, range)).iter().map(|n| n.1).collect::<Vec<_>>(), [60], "what it recorded from A is kept");
        assert_eq!(notes_of(&sequence(&e, other, range)).iter().map(|n| n.1).collect::<Vec<_>>(), [72]);
        // The next pass uses the input as it is when that pass starts.
        e.run("edit.undo").unwrap();
        let inputs = midi_record_inputs(&e);
        add_midi_recording_from(&mut e, range, MidiPass::Linear, &events, &devices, &inputs, false);
        assert_eq!(notes_of(&sequence(&e, t, range)).iter().map(|n| n.1).collect::<Vec<_>>(), [72]);
    }

    #[test]
    fn notes_keep_their_musical_place_at_any_tempo_and_sample_rate() {
        for (hz, bpm) in [(44_100u32, 120.0), (48_000, 90.0), (96_000, 60.0), (192_000, 174.5)] {
            let mut s = Session::new("t", soundcraft_time::SampleRate::new(hz).unwrap());
            s.tempo.set_tempo(0, bpm).unwrap();
            // The pass starts one quarter note in and lasts four.
            let q = (f64::from(hz) * 60.0 / bpm).round() as i64;
            let range = Range::new(q, 5 * q);
            let events = [
                ev(2 * q, 0, 0x90, 60, 100), // held to the end of the pass
                ev(3 * q, 0, 0x90, 64, 100),
                ev(4 * q, 0, 0x80, 64, 0),
            ];
            let seq = midi_take_sequence(&s, &MidiInput::default(), range, MidiPass::Linear, &events, &[]);
            let near = |got: i64, want: i64| (got - want).abs() <= 1;
            let n = notes_of(&seq);
            assert_eq!(n.len(), 2, "{hz} Hz, {bpm} bpm");
            assert!(near(n[0].2, 960) && near(n[0].3, 2880), "{hz} Hz, {bpm} bpm: the held note ends with the pass: {n:?}");
            assert!(near(n[1].2, 1920) && near(n[1].3, 960), "{hz} Hz, {bpm} bpm: {n:?}");
        }
    }

    #[test]
    fn each_input_filter_kind_keeps_its_own_messages_out_of_the_take() {
        let events = [
            ev(100, 0, 0x90, 60, 100),
            ev(200, 0, 0x80, 60, 0),
            ev(300, 0, 0xA0, 60, 50),
            ev(400, 0, 0xB0, 1, 60),
            ev(500, 0, 0xC0, 5, 0),
            ev(600, 0, 0xD0, 70, 0),
            ev(700, 0, 0xE0, 0, 80),
        ];
        let range = Range::new(0, 48_000);
        // What is left of (notes, poly pressure, controllers, programs, channel pressure, bends).
        let kept = |filter: &[&str]| {
            let mut e = Engine::default();
            let t = armed(&mut e, "Keys", "none");
            e.execute("setup.midi_input_filter", &json!({"filter": filter})).unwrap();
            if add_midi_recording(&mut e, range, &events, &[], false).clips.is_empty() {
                return [0; 6];
            }
            let seq = sequence(&e, t, range);
            let ctrls = |f: &dyn Fn(&CtrlKind) -> bool| seq.ctrls.iter().filter(|c| f(&c.kind)).count();
            [
                seq.notes.len(),
                ctrls(&|k| matches!(k, CtrlKind::PolyPressure(_))),
                ctrls(&|k| matches!(k, CtrlKind::Cc(_))),
                ctrls(&|k| matches!(k, CtrlKind::Program)),
                ctrls(&|k| matches!(k, CtrlKind::ChannelPressure)),
                ctrls(&|k| matches!(k, CtrlKind::PitchBend)),
            ]
        };
        assert_eq!(kept(&[]), [1; 6]);
        for (i, kind) in ["notes", "poly_aftertouch", "cc", "program", "mono_aftertouch", "pitch_bend"].into_iter().enumerate() {
            let mut want = [1; 6];
            want[i] = 0;
            assert_eq!(kept(&[kind]), want, "{kind}");
        }
        assert_eq!(kept(&["notes", "poly_aftertouch", "cc", "program", "mono_aftertouch", "pitch_bend"]), [0; 6], "nothing left: no clip");
        assert_eq!(kept(&["sysex", "realtime"]), [1; 6], "kinds that never reach a take change nothing");
    }

    #[test]
    fn midi_clips_join_the_undo_step_of_the_audio_takes_of_the_same_pass() {
        let mut e = Engine::default();
        let t = armed(&mut e, "Keys", "none");
        let range = Range::new(0, 48_000);
        let events = [ev(100, 0, 0x90, 60, 100), ev(200, 0, 0x80, 60, 0)];
        let clips = |e: &Engine| e.session().track(t).unwrap().clips().len();
        // On its own the take is one undo step called Record.
        let before = e.undo_label().map(str::to_string);
        assert_eq!(add_midi_recording(&mut e, range, &events, &[], false).clips.len(), 1);
        assert_eq!(e.undo_label(), Some("Record"));
        e.run("edit.undo").unwrap();
        assert_eq!((clips(&e), e.undo_label().map(str::to_string)), (0, before.clone()));
        // With audio takes of the same pass, it adds no step of its own: theirs covers it.
        assert_eq!(add_midi_recording(&mut e, range, &events, &[], true).clips.len(), 1);
        assert_eq!((clips(&e), e.undo_label().map(str::to_string)), (1, before));
        // A take that makes no clip makes no step either.
        let mut e = Engine::default();
        armed(&mut e, "Keys", "MIDI:*:Nothing");
        let before = e.undo_label().map(str::to_string);
        assert!(add_midi_recording(&mut e, range, &events, &["Keys".to_string()], false).clips.is_empty());
        assert_eq!(e.undo_label().map(str::to_string), before);
    }

    #[test]
    fn a_device_index_without_a_name_reaches_only_tracks_that_take_every_device() {
        let mut e = Engine::default();
        let all = armed(&mut e, "All", "none");
        let keys = armed(&mut e, "Keys", "MIDI:*:Keys");
        let channel = armed(&mut e, "Ch 3", "MIDI:3:*");
        let range = Range::new(0, 48_000);
        // Device 200 is past the name list; `u8::MAX` is a port that never got an index.
        let events = [ev(100, 200, 0x92, 60, 100), ev(200, 200, 0x82, 60, 0), ev(300, u8::MAX, 0x90, 62, 100), ev(400, u8::MAX, 0x80, 62, 0)];
        let take = add_midi_recording(&mut e, range, &events, &["Keys".to_string()], false);
        assert_eq!(take.clips.len(), 2);
        assert_eq!(notes_of(&sequence(&e, all, range)).len(), 2);
        assert_eq!(notes_of(&sequence(&e, channel, range)).iter().map(|n| n.1).collect::<Vec<_>>(), [60], "its channel, any device");
        assert!(e.session().track(keys).unwrap().clips().is_empty(), "not the named device");
    }

    #[test]
    fn events_past_the_limit_are_left_out_and_the_take_is_reported_incomplete() {
        let mut e = Engine::default();
        let t = armed(&mut e, "Keys", "none");
        let range = Range::new(0, 48_000);
        // The limit's worth of events from before the pass, then two notes: one inside the limit…
        let mut events = vec![ev(-1, 0, 0xB0, 1, 0); MAX_MIDI_TAKE_EVENTS - 2];
        events.extend([ev(100, 0, 0x90, 60, 100), ev(200, 0, 0x80, 60, 0)]);
        let take = add_midi_recording(&mut e, range, &events, &[], false);
        assert_eq!((take.clips.len(), take.gaps), (1, 0), "exactly the limit is complete");
        e.run("edit.undo").unwrap();
        // …and one past it.
        events.extend([ev(300, 0, 0x90, 72, 100), ev(400, 0, 0x80, 72, 0)]);
        let take = add_midi_recording(&mut e, range, &events, &[], false);
        assert_eq!((take.clips.len(), take.gaps), (1, 1), "the cut is reported");
        assert_eq!(notes_of(&sequence(&e, t, range)).iter().map(|n| n.1).collect::<Vec<_>>(), [60]);
    }
}
