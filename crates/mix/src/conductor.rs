//! The Conductor (tempo ruler enable). On, the default, playback follows the session's tempo map.
//! Off, playback plays at one manual tempo: MIDI, the click and the plug-ins' transport use a map
//! with that tempo throughout and the session's meters. The tempo map itself is kept unchanged.

use soundcraft_model::Session;

/// Session flag (`edit.flags`): the Conductor is off, so playback uses the manual tempo.
pub const MANUAL_TEMPO_FLAG: &str = "transport.manual_tempo";
/// Session value (`edit.values`): the manual tempo in quarter notes per minute.
pub const MANUAL_TEMPO_BPM: &str = "transport.manual_tempo_bpm";
/// Slowest and fastest manual tempo, the same range the tempo map accepts.
pub const MANUAL_TEMPO_RANGE: std::ops::RangeInclusive<f64> = 5.0..=1000.0;

/// The manual tempo as stored, or the tempo at the session start when none was set.
pub fn manual_tempo_bpm(s: &Session) -> f64 {
    s.edit.values.get(MANUAL_TEMPO_BPM).copied().filter(|b| MANUAL_TEMPO_RANGE.contains(b)).unwrap_or_else(|| s.tempo.tempo_at_tick(0))
}

/// True when the Conductor is on: playback follows the tempo map.
pub fn conductor(s: &Session) -> bool {
    !s.edit.flags.contains(MANUAL_TEMPO_FLAG)
}

/// The session as playback hears it with the Conductor off: the same session with every tempo
/// change taken out and the manual tempo from the start. `None` when the Conductor is on, so
/// playback uses the session as it is.
pub fn conducted(s: &Session) -> Option<Session> {
    if conductor(s) {
        return None;
    }
    let mut out = s.clone();
    let later: Vec<i64> = out.tempo.tempos().iter().map(|t| t.tick).filter(|t| *t > 0).collect();
    for tick in later {
        out.tempo.remove_tempo(tick);
    }
    out.tempo.set_tempo(0, manual_tempo_bpm(s)).ok()?;
    Some(out)
}
