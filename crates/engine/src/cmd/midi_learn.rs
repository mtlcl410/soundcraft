use super::{CommandSpec, always, bad};
use crate::midi_learn::{Binding, PREFIX, Target, bindings, stored};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "midi.learn.bind",
            "Assign MIDI Controller",
            [],
            None,
            "{source: {device, channel 1-16, cc}, target: {track, parameter}, mode?}. parameter: \"volume\", {\"pan\": side 0 or 1}, \"mute\", \"solo\", {\"send_level\": {slot, bus}} or {\"send_pan\": {slot, bus}}. mode: \"absolute\" (default; any control), \"relative_64\" (center-64 encoder; volume, pan and sends only) or \"toggle\" (press and release; mute and solo only)",
            always,
            bind
        ),
        cmd!(
            "midi.learn.remove",
            "Forget MIDI Assignment",
            [],
            None,
            "{track, parameter}, the target of midi.learn.bind: parameter is \"volume\", {\"pan\": side 0 or 1}, \"mute\", \"solo\", {\"send_level\": {slot, bus}} or {\"send_pan\": {slot, bus}}",
            always,
            remove
        ),
    ]
}

fn bind(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = "midi.learn.bind";
    let binding: Binding = serde_json::from_value(p.clone()).map_err(|err| bad(id, err.to_string()))?;
    if !binding.target.available(e.session()) {
        return Err(bad(id, "the mixer control is unavailable"));
    }
    if !binding.mode.supports(binding.target.parameter) {
        return Err(bad(id, "unsupported MIDI controller mode for this target"));
    }
    if !binding.source.valid() {
        return Err(bad(id, "expected a device name of up to 256 bytes without control characters, channel 1–16, and an eligible mixer CC"));
    }
    if bindings(e.session()).any(|old| old.source == binding.source && old.target != binding.target) {
        return Err(bad(id, "this MIDI control is already assigned"));
    }
    if bindings(e.session()).any(|old| old == binding) {
        return Ok(json!(binding));
    }
    let encoded = serde_json::to_string(&binding).map_err(|err| bad(id, err.to_string()))?;
    remove_where(e, |old| old.target == binding.target || old.source == binding.source);
    e.session_mut().edit.flags.insert(format!("{PREFIX}{encoded}"));
    Ok(json!(binding))
}

fn remove(e: &mut Engine, p: &Value) -> Result<Value> {
    let target: Target = serde_json::from_value(p.clone()).map_err(|err| bad("midi.learn.remove", err.to_string()))?;
    Ok(json!({"removed": remove_where(e, |old| old.target == target)}))
}

fn remove_where(e: &mut Engine, matches: impl Fn(&Binding) -> bool) -> usize {
    let flags: Vec<_> = stored(e.session()).filter(|(_, binding)| matches(binding)).map(|(flag, _)| flag.clone()).collect();
    for flag in &flags {
        e.session_mut().edit.flags.remove(flag);
    }
    flags.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_learn_send_assignment_follows_the_bus_when_undo_restores_it() {
        let mut e = crate::demo::demo_engine();
        let track = e.session().track_by_name("Kick").unwrap().id;
        for name in ["First bus", "Second bus"] {
            e.execute("mix.new_bus", &json!({"name":name})).unwrap();
        }
        let send = e.execute("mix.send", &json!({"track":track,"slot":0,"bus":"First bus"})).unwrap();
        let binding = json!({"target":{"track":track,"parameter":{"send_pan":{"slot":0,"bus":send["bus"]}}},
            "source":{"device":"Controller","channel":1,"cc":74},"mode":"relative_64"});
        e.execute("midi.learn.bind", &binding).unwrap();
        e.execute("mix.send", &json!({"track":track,"slot":0,"bus":"Second bus"})).unwrap();
        assert_eq!(bindings(e.session()).count(), 0);
        assert!(e.undo());
        assert_eq!(bindings(e.session()).count(), 1);
    }

    /// `mix.send_transfer` takes a moved send's assignments along; the replaced send's go with it, a copy takes none, and
    /// Undo brings back how they were.
    #[test]
    fn a_moved_send_takes_its_midi_assignments_along() {
        use crate::midi_learn::Parameter;
        let mut e = crate::demo::demo_engine();
        let kick = e.session().track_by_name("Kick").unwrap().id;
        let keys = e.session().track_by_name("Keys").unwrap().id;
        for name in ["FX", "Verb"] {
            e.execute("mix.new_bus", &json!({"name":name})).unwrap();
        }
        let fx = e.execute("mix.send", &json!({"track":kick,"slot":0,"bus":"FX"})).unwrap()["bus"].clone();
        let verb = e.execute("mix.send", &json!({"track":keys,"slot":2,"bus":"Verb"})).unwrap()["bus"].clone();
        let bind = |e: &mut Engine, track, parameter: Value, cc: u8| {
            let binding = json!({"target":{"track":track,"parameter":parameter},"source":{"device":"Keys","channel":1,"cc":cc}});
            e.execute("midi.learn.bind", &binding).unwrap();
        };
        bind(&mut e, kick, json!({"send_level":{"slot":0,"bus":fx}}), 71);
        bind(&mut e, kick, json!({"send_pan":{"slot":0,"bus":fx}}), 72);
        bind(&mut e, keys, json!({"send_level":{"slot":2,"bus":verb}}), 73);
        let targets = |e: &Engine| {
            let mut v: Vec<_> = bindings(e.session()).map(|b| (b.source.cc, b.target.track, b.target.parameter)).collect();
            v.sort_by_key(|b| b.0);
            v
        };
        let before = targets(&e);
        let fx_bus = serde_json::from_value(fx).unwrap();
        // A copy onto another track's slot: the original keeps its controls.
        e.execute("mix.send_transfer", &json!({"track":kick,"slot":0,"to_track":keys,"to_slot":1,"copy":true})).unwrap();
        assert_eq!(targets(&e), before, "a copy takes no assignment");
        // A move onto Keys' slot C, whose Verb send it replaces.
        e.execute("mix.send_transfer", &json!({"track":kick,"slot":0,"to_track":keys,"to_slot":2})).unwrap();
        assert_eq!(
            targets(&e),
            vec![(71, keys, Parameter::SendLevel { slot: 2, bus: fx_bus }), (72, keys, Parameter::SendPan { slot: 2, bus: fx_bus })],
            "the moved send's controls go with it, and the replaced send's with that send"
        );
        assert!(e.undo());
        assert_eq!(targets(&e), before);
    }

    #[test]
    fn midi_learn_validates_command_input_and_keeps_noops_out_of_undo() {
        let mut e = crate::demo::demo_engine();
        let track = e.session().track_by_name("Kick").unwrap().id;
        let target = json!({"track":track, "parameter":"volume"});
        let command = |device: &str, channel: u8, cc: u8| json!({"source":{"device":device,"channel":channel,"cc":cc},"target":target});
        let depth = e.undo_history().len();
        for (name, channel, cc) in
            [("Keys", 0, 71), ("Keys", 17, 71), ("Keys", 1, 120), ("Keys", 1, 99), ("Keys", 1, 0), ("", 1, 71), ("Line\nBreak", 1, 71)]
        {
            assert!(e.execute("midi.learn.bind", &command(name, channel, cc)).is_err(), "{name} {channel} {cc}");
        }
        assert!(e.execute("midi.learn.bind", &command(&"k".repeat(257), 1, 71)).is_err());
        assert_eq!(e.execute("midi.learn.remove", &target).unwrap()["removed"], 0);
        assert_eq!(e.undo_history().len(), depth);
        let first = command("Keys", 1, 71);
        for _ in 0..2 {
            e.execute("midi.learn.bind", &first).unwrap();
        }
        assert_eq!(e.undo_history().len(), depth + 1);
        let mut conflict = first;
        conflict["target"]["parameter"] = json!({"pan":0});
        assert!(e.execute("midi.learn.bind", &conflict).is_err());
        e.execute("midi.learn.bind", &command("Keys", 1, 75)).unwrap();
        assert_eq!(bindings(e.session()).count(), 1);
        assert!(e.undo());
        assert_eq!(bindings(e.session()).next().unwrap().source.cc, 71);
        e.session_mut().edit.flags.insert(format!("{PREFIX}broken"));
        e.execute("midi.learn.remove", &target).unwrap();
        assert!(!crate::midi_learn::configured(e.session()));
        assert!(e.session().edit.flags.contains(&format!("{PREFIX}broken")));
    }
}
