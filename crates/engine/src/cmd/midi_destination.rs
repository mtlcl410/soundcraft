//! Route a MIDI track's clips to a shared instrument.
use super::{CommandSpec, always, bad, track_param};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_model::{MidiDestination, TrackKind};

const ID: &str = "track.midi_destination";

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "track.midi_destination",
        "MIDI Destination",
        [],
        None,
        "{track?, to: instrument track id|name, channel: 1..16} or {track?, to: null} to disconnect",
        always,
        set
    )]
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    let source = track_param(e, ID, p, "track")?
        .or_else(|| e.session().edit.selected_tracks.first().copied())
        .ok_or_else(|| bad(ID, "select a MIDI track or supply its id"))?;
    let track = e.session().track(source).ok_or_else(|| bad(ID, "no source track"))?;
    if track.kind != TrackKind::Midi {
        return Err(bad(ID, "only a MIDI track can use this destination"));
    }
    let destination = if p.get("to").is_some_and(Value::is_null) {
        None
    } else {
        let target = track_param(e, ID, p, "to")?.ok_or_else(|| bad(ID, "supply a destination track or null"))?;
        if !e.session().track(target).is_some_and(|t| t.kind == TrackKind::Instrument && !t.inactive && t.instrument.is_some()) {
            return Err(bad(ID, "the destination must have an instrument"));
        }
        let channel = p
            .get("channel")
            .and_then(Value::as_u64)
            .filter(|ch| (1..=16).contains(ch))
            .ok_or_else(|| bad(ID, "MIDI channel must be an integer from 1 to 16"))?;
        let route = MidiDestination { track: target, channel: channel as u8 };
        if track.midi_destination != Some(route)
            && e.session().tracks.iter().any(|other| other.kind == TrackKind::Midi && other.id != source && other.midi_destination == Some(route))
        {
            return Err(bad(ID, "the destination channel is already assigned to another MIDI track"));
        }
        Some(route)
    };
    if track.midi_destination != destination
        && let Some(t) = e.session_mut().track_mut(source)
    {
        t.midi_destination = destination;
    }
    Ok(json!({ "track": source, "midi_destination": destination }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use soundcraft_model::{ChannelFormat, Insert, Session};

    #[test]
    fn midi_destination_is_saved_and_removed_with_target() {
        let mut session = Session::default();
        let source = session.add_track(TrackKind::Midi, ChannelFormat::Mono, Some("Bass MIDI"));
        let target = session.add_track(TrackKind::Instrument, ChannelFormat::Stereo, Some("Shared"));
        session.track_mut(target).unwrap().instrument = Some(Insert::new("subtractive_synth"));
        let mut engine = Engine::new(session);
        assert!(engine.execute(ID, &json!({"track": source, "to": target, "channel": 17})).is_err());
        assert!(engine.execute(ID, &json!({"track": source, "to": source, "channel": 2})).is_err());
        engine.execute(ID, &json!({"track": source, "to": "Shared", "channel": 2})).unwrap();
        let other = engine.session_mut().add_track(TrackKind::Midi, ChannelFormat::Mono, Some("Other MIDI"));
        assert!(engine.execute(ID, &json!({"track": other, "to": target, "channel": 2})).is_err());
        let saved = Session::from_json(&engine.session().to_json().unwrap()).unwrap();
        assert_eq!(saved.track(source).unwrap().midi_destination, Some(MidiDestination { track: target, channel: 2 }));
        engine.execute("track.delete", &json!({"tracks": [target]})).unwrap();
        assert_eq!(engine.session().track(source).unwrap().midi_destination, None);
    }

    /// Peaks of the shared instrument's own part (from 0 s) and of the part routed to it (from 1 s).
    fn peaks(change: impl FnOnce(&mut Engine, soundcraft_model::TrackId)) -> (f32, f32) {
        peaks_of(true, change)
    }

    /// [`peaks`], with or without a part of the instrument's own.
    fn peaks_of(own: bool, change: impl FnOnce(&mut Engine, soundcraft_model::TrackId)) -> (f32, f32) {
        let mut s = Session::default();
        let source = s.add_track(TrackKind::Midi, ChannelFormat::Mono, Some("Bass"));
        let target = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, Some("Shared"));
        s.track_mut(target).unwrap().instrument = Some(Insert::new("subtractive_synth"));
        let parts: &[(soundcraft_model::TrackId, i64)] = if own { &[(target, 0), (source, 48_000)] } else { &[(source, 48_000)] };
        for &(t, at) in parts {
            let note = soundcraft_midi::Note { pitch: 60, velocity: 100, release_velocity: 64, channel: 0, start: 0, length: 960 };
            let sequence = soundcraft_midi::Sequence { notes: vec![note], ..Default::default() };
            let id = s.new_clip_id();
            s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(soundcraft_model::Clip::midi(id, "part", at, 24_000, sequence));
        }
        let mut e = Engine::new(s);
        e.execute(ID, &json!({"track": source, "to": target, "channel": 2})).unwrap();
        change(&mut e, target);
        let out = soundcraft_mix::render_range(e.session(), soundcraft_time::Range::new(0, 72_000), 512);
        let peak = |at: usize| out[0][at..at + 12_000].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        (peak(0), peak(48_000))
    }

    #[test]
    fn commit_keeps_the_routed_part() {
        let after = peaks(|e, shared| {
            e.execute("track.commit", &json!({"tracks": [shared]})).unwrap();
        });
        assert!(after.0 > 0.01 && after.1 > 0.01, "{after:?}");
    }

    /// An instrument played only by the MIDI tracks routed to it commits over their length.
    #[test]
    fn an_instrument_with_only_routed_parts_is_committed() {
        let mut made = Value::Null;
        let after = peaks_of(false, |e, shared| {
            made = e.execute("track.commit", &json!({"tracks": [shared]})).unwrap();
        });
        assert_eq!(made["tracks"].as_array().map(Vec::len), Some(1), "{made}");
        assert!(after.0 < 1e-6 && after.1 > 0.01, "{after:?}");
    }

    /// Commit prints what the instrument plays now: a hidden routed part is in it, a muted one is
    /// not, and a solo elsewhere changes nothing.
    #[test]
    fn commit_follows_the_routed_parts_mute_not_their_view_or_solo() {
        let commit = |change: fn(&mut soundcraft_model::Track)| {
            peaks(|e, shared| {
                let bass = e.session().tracks.iter().find(|t| t.kind == TrackKind::Midi).unwrap().id;
                change(e.session_mut().track_mut(bass).unwrap());
                let other = e.session_mut().add_track(TrackKind::Audio, ChannelFormat::Stereo, Some("Other"));
                e.session_mut().track_mut(other).unwrap().mixer.solo = true;
                e.execute("track.commit", &json!({"tracks": [shared]})).unwrap();
                e.session_mut().track_mut(other).unwrap().mixer.solo = false;
                e.session_mut().track_mut(bass).unwrap().mixer.mute = false;
            })
        };
        let hidden = commit(|t| t.hidden = true);
        assert!(hidden.0 > 0.01 && hidden.1 > 0.01, "hidden: {hidden:?}");
        let muted = commit(|t| t.mixer.mute = true);
        assert!(muted.0 > 0.01 && muted.1 < 1e-6, "muted: {muted:?}");
    }

    #[test]
    fn a_solo_safe_instrument_keeps_the_routed_part() {
        let soloed = peaks(|e, shared| {
            let s = e.session_mut();
            let other = s.add_track(TrackKind::Audio, ChannelFormat::Stereo, Some("Other"));
            s.track_mut(other).unwrap().mixer.solo = true;
            s.track_mut(shared).unwrap().mixer.solo_safe = true;
        });
        assert!(soloed.0 > 0.01 && soloed.1 > 0.01, "{soloed:?}");
    }

    /// Solo Safe on the instrument keeps its parts out of another track's solo, not out of a
    /// solo among its own parts: soloing one routed part still silences the others.
    #[test]
    fn a_solo_among_the_routed_parts_still_silences_the_others() {
        let soloed = peaks(|e, shared| {
            let drums = e.session_mut().add_track(TrackKind::Midi, ChannelFormat::Mono, Some("Drums"));
            e.execute(ID, &json!({"track": drums, "to": shared, "channel": 3})).unwrap();
            let s = e.session_mut();
            s.track_mut(drums).unwrap().mixer.solo = true;
            s.track_mut(shared).unwrap().mixer.solo_safe = true;
        });
        assert!(soloed.0 > 0.01 && soloed.1 < 1e-4, "the instrument's own part plays, Bass is silent: {soloed:?}");
    }

    /// A session with an instrument and MIDI tracks routed to it on `channels`.
    fn routed(channels: &[u8]) -> (Engine, soundcraft_model::TrackId, Vec<soundcraft_model::TrackId>) {
        let mut s = Session::default();
        let target = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, Some("Shared"));
        s.track_mut(target).unwrap().instrument = Some(Insert::new("subtractive_synth"));
        let sources: Vec<_> = channels.iter().map(|c| s.add_track(TrackKind::Midi, ChannelFormat::Mono, Some(&format!("Part {c}")))).collect();
        let mut e = Engine::new(s);
        for (t, c) in sources.iter().zip(channels) {
            e.execute(ID, &json!({"track": t, "to": target, "channel": c})).unwrap();
        }
        (e, target, sources)
    }

    fn destination(e: &Engine, t: &Value) -> Option<MidiDestination> {
        let id = soundcraft_model::TrackId(t.as_u64().unwrap());
        e.session().track(id).unwrap().midi_destination
    }

    /// A copy of a routed MIDI track plays the same instrument on the next free channel: two
    /// tracks never share one.
    #[test]
    fn a_duplicated_routed_track_takes_the_next_free_channel() {
        let (mut e, target, sources) = routed(&[2, 3, 16]);
        let made = e.execute("track.duplicate", &json!({"tracks": [sources[0], sources[2]]})).unwrap();
        let copies = made["tracks"].as_array().unwrap();
        assert_eq!(destination(&e, &copies[0]), Some(MidiDestination { track: target, channel: 4 }));
        assert_eq!(destination(&e, &copies[1]), Some(MidiDestination { track: target, channel: 1 }), "after 16 comes 1");
        assert_eq!(made["unrouted"], json!([]));
    }

    /// With every channel taken the copy has no destination, and the result says so.
    #[test]
    fn a_duplicated_routed_track_with_no_free_channel_has_no_destination() {
        let all: Vec<u8> = (1..=16).collect();
        let (mut e, _, sources) = routed(&all);
        let made = e.execute("track.duplicate", &json!({"tracks": [sources[5]]})).unwrap();
        let copy = &made["tracks"][0];
        assert_eq!(destination(&e, copy), None);
        assert_eq!(made["unrouted"], json!([copy]));
    }
}
