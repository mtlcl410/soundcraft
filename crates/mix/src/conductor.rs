//! The Conductor (tempo ruler enable). On, the default, the session follows its tempo map. Off,
//! the session runs at one manual tempo: the tempo map's changes are set aside (saved with the
//! session) and the live map holds only the manual tempo, with the meters kept. Everything that
//! reads the session's tempo then follows the manual tempo: playback, the click, MIDI recording
//! and bounces, and the Bars|Beats ruler, grid and counters. Turning the Conductor on puts the
//! set-aside changes back. Audio stays at its sample positions; MIDI is musical, so tick-based
//! clips keep their bar positions and every MIDI clip keeps its length in ticks (it lengthens or
//! shrinks with the tempo and no note is cut).

use soundcraft_model::{ClipContent, Session};
use soundcraft_time::{SampleRate, Samples, TempoMap};

/// Session flag (`edit.flags`): the Conductor is off, so the session runs at the manual tempo.
pub const MANUAL_TEMPO_FLAG: &str = "transport.manual_tempo";
/// Session value (`edit.values`): the manual tempo in quarter notes per minute.
pub const MANUAL_TEMPO_BPM: &str = "transport.manual_tempo_bpm";
/// Prefix of the session values (`edit.values`) holding the tempo map's changes while the
/// Conductor is off: `<prefix><tick>` = bpm.
pub const SET_ASIDE_TEMPO_PREFIX: &str = "transport.conductor_tempo.";
/// Slowest and fastest manual tempo, the same range the tempo map accepts.
pub const MANUAL_TEMPO_RANGE: std::ops::RangeInclusive<f64> = 5.0..=1000.0;

/// The manual tempo as stored, or the tempo at the session start when none was set.
pub fn manual_tempo_bpm(s: &Session) -> f64 {
    s.edit.values.get(MANUAL_TEMPO_BPM).copied().filter(|b| MANUAL_TEMPO_RANGE.contains(b)).unwrap_or_else(|| s.tempo.tempo_at_tick(0))
}

/// True when the Conductor is on: the session follows its tempo map.
pub fn conductor(s: &Session) -> bool {
    !s.edit.flags.contains(MANUAL_TEMPO_FLAG)
}

/// The tempo map's changes as they are while the Conductor is off (set aside), in tick order.
pub fn set_aside_tempos(s: &Session) -> Vec<(i64, f64)> {
    let mut out: Vec<(i64, f64)> =
        s.edit.values.iter().filter_map(|(k, v)| Some((k.strip_prefix(SET_ASIDE_TEMPO_PREFIX)?.parse::<i64>().ok()?, *v))).collect();
    out.sort_by_key(|(t, _)| *t);
    out
}

/// Switches the Conductor. Off: the tempo map's changes are set aside and the session runs at the
/// manual tempo (which starts at the tempo the map has at the session start). On: the set-aside
/// changes come back. Clips are re-placed as the module docs say. Does nothing when the Conductor
/// is already in that state.
pub fn set_conductor(s: &mut Session, on: bool) {
    if on == conductor(s) {
        return;
    }
    let old = s.tempo.clone();
    if on {
        let set_aside = set_aside_tempos(s);
        s.edit.values.retain(|k, _| !k.starts_with(SET_ASIDE_TEMPO_PREFIX));
        for (tick, bpm) in set_aside {
            let _ = s.tempo.set_tempo(tick, bpm);
        }
        s.edit.flags.remove(MANUAL_TEMPO_FLAG);
    } else {
        let bpm = manual_tempo_bpm(s);
        s.edit.values.retain(|k, _| !k.starts_with(SET_ASIDE_TEMPO_PREFIX));
        for t in old.tempos() {
            s.edit.values.insert(format!("{SET_ASIDE_TEMPO_PREFIX}{}", t.tick), t.bpm);
        }
        flatten(&mut s.tempo, bpm);
        s.edit.values.insert(MANUAL_TEMPO_BPM.into(), bpm);
        s.edit.flags.insert(MANUAL_TEMPO_FLAG.into());
    }
    let new = s.tempo.clone();
    retime_clips(s, &old, &new);
}

/// Sets the manual tempo (within [`MANUAL_TEMPO_RANGE`]; other values are ignored). With the
/// Conductor off the session runs at it at once and clips are re-placed; on, it is kept for the
/// next time the Conductor is off.
pub fn set_manual_tempo(s: &mut Session, bpm: f64) {
    if !MANUAL_TEMPO_RANGE.contains(&bpm) {
        return;
    }
    s.edit.values.insert(MANUAL_TEMPO_BPM.into(), bpm);
    if conductor(s) {
        return;
    }
    let old = s.tempo.clone();
    flatten(&mut s.tempo, bpm);
    let new = s.tempo.clone();
    retime_clips(s, &old, &new);
}

/// The live map with every tempo change taken out and `bpm` from the start; meters stay.
fn flatten(map: &mut TempoMap, bpm: f64) {
    let later: Vec<i64> = map.tempos().iter().map(|t| t.tick).filter(|t| *t > 0).collect();
    for tick in later {
        map.remove_tempo(tick);
    }
    let _ = map.set_tempo(0, bpm);
}

/// The sample position of a fractional tick, keeping the fraction so switching back and forth
/// does not move anything.
fn samples_at_tick(map: &TempoMap, ticks: f64, sr: SampleRate) -> Samples {
    let whole = ticks.floor();
    let a = map.tick_to_samples(whole as i64, sr);
    let b = map.tick_to_samples(whole as i64 + 1, sr);
    a.saturating_add(((ticks - whole) * (b - a) as f64).round() as Samples)
}

/// Re-places clips after the map changed from `from` to `to`: on tick-based tracks every clip
/// keeps its musical start; every MIDI clip keeps its length in ticks, so no note is cut.
fn retime_clips(s: &mut Session, from: &TempoMap, to: &TempoMap) {
    let sr = s.sample_rate;
    for tr in s.tracks.iter_mut().filter(|t| t.kind.has_playlist()) {
        let ticks = tr.ticks_timebase;
        for pl in &mut tr.playlists {
            for c in &mut pl.clips {
                let midi = matches!(c.content, ClipContent::Midi { .. });
                let (start_t, end_t) = (from.samples_to_ticks_f(c.start, sr), from.samples_to_ticks_f(c.start.saturating_add(c.length), sr));
                if ticks {
                    c.start = samples_at_tick(to, start_t, sr).max(0);
                }
                if midi {
                    let base = to.samples_to_ticks_f(c.start, sr);
                    c.length = samples_at_tick(to, base + (end_t - start_t), sr).saturating_sub(c.start).max(1);
                }
            }
            pl.sort();
        }
    }
}
