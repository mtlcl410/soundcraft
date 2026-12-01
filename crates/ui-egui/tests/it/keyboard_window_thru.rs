//! Integration check (test head #1846 + #1892 only): the MIDI Keyboard window's clicks and
//! computer keys go through the live MIDI input (#1764/#1892) and MIDI Thru (#1846) sends them out
//! on a record-enabled track's external MIDI output, on its output channel, with no glue code.
//! It opens a real virtual MIDI port (CoreMIDI / ALSA) and the default audio device, so it is
//! ignored by default: `cargo test -p soundcraft-ui-egui --test it keyboard_window_thru -- --ignored`.
#![cfg(any(target_os = "macos", target_os = "linux"))]
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;
use soundcraft_ui_egui::{Services, SoundApp};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const SINK: &str = "SC Keyboard Thru Sink";

type AppHarness = Harness<'static, SoundApp>;

fn key(h: &mut AppHarness, key: Key, pressed: bool) {
    h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn pointer(h: &mut AppHarness, at: egui::Pos2, pressed: bool) {
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// The next channel message the sink received within `wait`.
fn next(rx: &Receiver<Vec<u8>>, wait: Duration) -> Option<Vec<u8>> {
    let end = Instant::now() + wait;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(m) if m.first().is_some_and(|s| (0x80..0xF0).contains(s)) => return Some(m),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    None
}

#[test]
#[ignore = "opens a virtual MIDI port and the default audio device"]
fn keyboard_window_clicks_and_computer_keys_reach_an_external_midi_output_through_thru() {
    // The external device: a virtual MIDI destination that records what it is sent.
    let (tx, rx) = channel();
    let input = midir::MidiInput::new("keyboard-window-thru-test").unwrap();
    use midir::os::unix::VirtualInput;
    let _sink = input.create_virtual(SINK, move |_, bytes, _| drop(tx.send(bytes.to_vec())), ()).unwrap();

    let mut engine = soundcraft_engine::Engine::default();
    engine.execute("track.new", &json!({"name": "Synth", "kind": "midi"})).unwrap();
    let player = soundcraft_playback::Player::new(engine.session_arc());
    let mut app = SoundApp::new(engine, Some(player), Services::default());
    app.midi_inputs = None;
    app.ui.show_midi_keyboard = true;
    let mut h: AppHarness =
        Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut SoundApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    // Input All devices (the default), output the sink on channel 3, record-enabled.
    h.state_mut().run("track.midi_output", json!({"tracks": ["Synth"], "output": format!("MIDI:3:{SINK}")})).unwrap();
    h.state_mut().run("mix.record_arm", json!({"tracks": ["Synth"], "value": true})).unwrap();
    // Wait until the output worker has the sink open and takes live input.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        h.run_steps(1);
        let status = h.state().player.as_ref().unwrap().midi_sync_status();
        if status.ports.contains_key(SINK) && status.error.is_none() {
            break;
        }
        assert!(Instant::now() < deadline, "the sink never opened: {:?} ports {:?}", status.error, status.ports.keys().collect::<Vec<_>>());
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(200));
    while rx.try_recv().is_ok() {}
    let wait = Duration::from_secs(2);

    // A click on the lowest white key (C3, MIDI 48): on and off, re-channelled to channel 3.
    let keys = h.get_by_label("MIDI Keyboard keys").rect();
    let c3 = egui::pos2(keys.min.x + keys.width() / 28.0 * 0.5, keys.max.y - 5.0);
    pointer(&mut h, c3, true);
    let on = next(&rx, wait).expect("the click's Note-On reached the external output");
    assert_eq!(on[..2], [0x92, 48], "{on:02X?}");
    assert!(on[2] > 0);
    pointer(&mut h, c3, false);
    assert_eq!(next(&rx, wait).expect("the click's Note-Off").get(..2), Some(&[0x82u8, 48][..]));

    // A computer key (A plays a C), then V raises the velocity of the next one.
    key(&mut h, Key::A, true);
    let a_on = next(&rx, wait).expect("the computer key's Note-On reached the external output");
    assert_eq!((a_on[0], a_on[1] % 12), (0x92, 0), "{a_on:02X?}");
    key(&mut h, Key::A, false);
    let a_off = next(&rx, wait).expect("the computer key's Note-Off");
    assert_eq!(a_off[..2], [0x82, a_on[1]], "{a_off:02X?}");
    key(&mut h, Key::V, true);
    key(&mut h, Key::V, false);
    key(&mut h, Key::A, true);
    let louder = next(&rx, wait).expect("Note-On after V");
    assert!(louder[2] > a_on[2], "V raises the velocity on the external output: {} then {}", a_on[2], louder[2]);
    key(&mut h, Key::A, false);
    assert_eq!(next(&rx, wait).map(|m| m[0]), Some(0x82));

    // Not record-enabled (and not monitored): nothing goes out.
    h.state_mut().run("mix.record_arm", json!({"tracks": ["Synth"], "value": false})).unwrap();
    h.run_steps(3);
    std::thread::sleep(Duration::from_millis(100));
    while rx.try_recv().is_ok() {}
    key(&mut h, Key::A, true);
    key(&mut h, Key::A, false);
    assert_eq!(next(&rx, Duration::from_millis(500)), None, "a track out of record does not thru");
}
