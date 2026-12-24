//! Record Ready: from stop, the Record button arms the transport (it flashes) and nothing rolls;
//! Play or Space then starts the pass, and Record again or Stop disarms. F12 and Cmd+Space
//! (Ctrl+Space) still record at once.
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;
use soundcraft_playback::midi::MidiInputs;
use soundcraft_ui_egui::{Services, SoundApp};

const RATE: i64 = 48_000;

/// The app with a connected (simulated) MIDI device, the Transport window open, and an instrument
/// track record-enabled: a pass on it needs no audio device.
fn armed() -> Harness<'static, SoundApp> {
    armed_on(egui::os::OperatingSystem::Nix)
}

/// [`armed`], with egui reporting `os` (the web build asks the browser's at runtime).
fn armed_on(os: egui::os::OperatingSystem) -> Harness<'static, SoundApp> {
    let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, Services::default());
    app.midi_inputs = Some(MidiInputs::with_port_names(Vec::new(), vec!["Keys".to_string()]));
    app.ui.show_transport = true;
    let mut h = Harness::builder()
        .with_context_setup(soundcraft_ui_egui::framework::install_headless)
        .with_os(os)
        .with_size(vec2(1600.0, 1000.0))
        .build_ui_state(
            |ui, app: &mut SoundApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    let synth = h.state_mut().run("track.new", json!({"name": "Synth", "kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap();
    h.state_mut().run("mix.record_arm", json!({"tracks": [synth], "value": true})).unwrap();
    h.run_steps(3);
    h
}

fn key(h: &mut Harness<'_, SoundApp>, key: Key, modifiers: Modifiers) {
    h.event(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
    h.run_steps(1);
    h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
    h.run_steps(2);
}

fn click(h: &mut Harness<'_, SoundApp>, label: &str) {
    // The Play buttons are named "Play" (the toolbar's and the Transport window's); the first will do.
    match label {
        "transport.play" => h.query_all_by_label("Play").next().expect("a Play button").click(),
        _ => h.get_by_label(label).click(),
    }
    h.run_steps(3);
}

/// (record ready, playing, recording) as the app and `transport.status` report them.
fn state(h: &mut Harness<'_, SoundApp>) -> (bool, bool, bool) {
    let status = h.state_mut().run("transport.status", json!({})).unwrap();
    let ready = status["record_ready"].as_bool().unwrap_or(false);
    (ready, h.state().is_playing(), h.state().engine.transport.recording)
}

#[test]
fn record_from_stop_arms_without_rolling_and_play_starts_the_pass() {
    let mut h = armed();
    h.state_mut().run("transport.locate", json!({"at": RATE})).unwrap();
    h.run_steps(2);
    click(&mut h, "transport.record_ready");
    assert_eq!(state(&mut h), (true, false, false), "armed, nothing rolls");
    let before = h.state().position();
    h.run_steps(10);
    assert_eq!(h.state().position(), before, "the counter does not run in Record Ready");
    assert!(h.state().ui.status.contains("Record Ready"), "{}", h.state().ui.status);
    click(&mut h, "transport.play");
    assert_eq!(state(&mut h), (false, true, true), "Play starts the record pass: {}", h.state().ui.status);
    let at = h.state().position();
    assert!((RATE..RATE + RATE / 2).contains(&at), "the pass starts at the insertion point: {at}");
}

#[test]
fn space_starts_the_pass_and_record_again_or_stop_disarms_without_recording() {
    let mut h = armed();
    click(&mut h, "transport.record_ready");
    key(&mut h, Key::Space, Modifiers::NONE);
    assert_eq!(state(&mut h), (false, true, true), "Space starts it like Play");
    key(&mut h, Key::Space, Modifiers::NONE);
    assert_eq!(state(&mut h), (false, false, false));
    let clips = h.state().engine.session().tracks[0].clips().len();
    let undo = h.state().engine.undo_label().map(str::to_owned);
    for leave in ["transport.record_ready", "transport.stop"] {
        click(&mut h, "transport.record_ready");
        assert!(state(&mut h).0);
        click(&mut h, leave);
        assert_eq!(state(&mut h), (false, false, false), "{leave} leaves Record Ready");
        assert!(h.state().ui.status.starts_with("Record Ready off: "), "{leave} says why: {}", h.state().ui.status);
    }
    assert_eq!(h.state().engine.session().tracks[0].clips().len(), clips, "nothing recorded");
    assert_eq!(h.state().engine.undo_label().map(str::to_owned), undo, "no undo step");
}

#[test]
fn f12_and_command_space_still_record_at_once_also_from_record_ready() {
    for (k, m) in [(Key::F12, Modifiers::NONE), (Key::Space, Modifiers::COMMAND)] {
        let mut h = armed();
        key(&mut h, k, m);
        assert_eq!(state(&mut h), (false, true, true), "{k:?} {m:?} from stop: {}", h.state().ui.status);
        click(&mut h, "transport.stop");
        click(&mut h, "transport.record_ready");
        key(&mut h, k, m);
        assert_eq!(state(&mut h), (false, true, true), "{k:?} {m:?} from Record Ready");
    }
}

#[test]
fn record_while_playing_still_punches_in() {
    let mut h = armed();
    click(&mut h, "transport.play");
    click(&mut h, "transport.record_ready");
    assert_eq!(state(&mut h), (false, true, true), "punched in on the fly");
}

#[test]
fn play_from_record_ready_honours_the_punch_range_and_pre_roll() {
    let mut h = armed();
    let app = h.state_mut();
    app.run("edit.select", json!({"start": 2 * RATE, "end": 3 * RATE})).unwrap();
    app.run("options.pre_post_roll", json!({"value": true})).unwrap();
    app.run("options.pre_roll", json!({"length": RATE / 2})).unwrap();
    h.run_steps(2);
    click(&mut h, "transport.record_ready");
    click(&mut h, "transport.play");
    assert_eq!(state(&mut h), (false, true, true));
    let at = h.state().position();
    assert!((3 * RATE / 2..2 * RATE).contains(&at), "the pass starts with the pre-roll, before the punch: {at}");
}

#[test]
fn record_with_nothing_record_enabled_shows_the_hint_and_does_not_arm() {
    let mut h = armed();
    h.state_mut().run("mix.record_arm", json!({"value": false})).unwrap();
    h.run_steps(2);
    click(&mut h, "transport.record_ready");
    assert_eq!(state(&mut h), (false, false, false));
    assert!(h.state().ui.status.contains("R button"), "#329's hint: {}", h.state().ui.status);
}

#[test]
fn play_in_record_ready_that_cannot_record_says_why_and_leaves_it_stopped() {
    let mut h = armed();
    click(&mut h, "transport.record_ready");
    // The MIDI device goes away while armed: the pass decided at Play time cannot start.
    h.state_mut().midi_inputs.as_mut().unwrap().set_port_names(Vec::new());
    h.state_mut().midi_inputs.as_mut().unwrap().rescan();
    h.run_steps(2);
    click(&mut h, "transport.play");
    assert_eq!(state(&mut h), (false, false, false), "no silent play without recording");
    assert!(h.state().ui.status.contains("Cannot record"), "{}", h.state().ui.status);
}

#[test]
fn a_scripted_play_from_a_position_in_record_ready_records_from_there() {
    let mut h = armed();
    click(&mut h, "transport.record_ready");
    h.state_mut().run("transport.play", json!({"from": 4 * RATE})).unwrap();
    h.run_steps(2);
    assert_eq!(state(&mut h), (false, true, true));
    assert!(h.state().position() >= 4 * RATE, "{}", h.state().position());
}

#[test]
fn the_record_buttons_say_record_ready_to_assistive_technology_while_they_flash() {
    // The record-now chord is the one of the system it runs on, as the shortcuts read it (a web
    // build in a Mac browser takes Cmd+Space).
    for (os, tip) in [
        (egui::os::OperatingSystem::Mac, "Record Ready (record at once: F12 or Cmd+Space)"),
        (egui::os::OperatingSystem::Windows, "Record Ready (record at once: F12 or Ctrl+Space)"),
    ] {
        let mut h = armed_on(os);
        let selected = |h: &Harness<'_, SoundApp>| {
            [tip, "transport.record_ready"].map(|label| h.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True))
        };
        assert_eq!(selected(&h), [false, false], "{os:?}");
        click(&mut h, "transport.record_ready");
        // The fill goes on and off; the state the buttons report does not.
        for _ in 0..6 {
            h.step();
            assert_eq!(selected(&h), [true, true], "{os:?}: Record Ready, on every frame");
        }
        click(&mut h, "transport.stop");
        assert_eq!(selected(&h), [false, false], "{os:?}");
    }
}

/// Play Edit with `h`'s selection, by the command or Alt+[.
fn play_edit(h: &mut Harness<'_, SoundApp>, start: &str) {
    if start == "key" {
        key(h, Key::OpenBracket, Modifiers::ALT);
    } else {
        h.state_mut().run("transport.play_selection", json!({})).unwrap();
        h.run_steps(2);
    }
}

/// Run frames until the transport stops by itself, for at most about two seconds (the simulated
/// transport moves with real time).
fn run_until_stopped(h: &mut Harness<'_, SoundApp>) {
    for _ in 0..400 {
        if !h.state().is_playing() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
}

#[test]
fn play_edit_in_record_ready_turns_it_off_and_plays_the_selection_without_recording() {
    // A short selection, so the simulated transport reaches its end soon.
    const END: i64 = 2 * RATE + RATE / 20;
    for start in ["command", "key"] {
        let mut h = armed();
        h.state_mut().run("edit.select", json!({"start": 2 * RATE, "end": END})).unwrap();
        h.run_steps(2);
        let undo = h.state().engine.undo_label().map(str::to_owned);
        click(&mut h, "transport.record_ready");
        play_edit(&mut h, start);
        assert_eq!(state(&mut h), (false, true, false), "{start}: Record Ready goes and the selection only plays");
        let at = h.state().position();
        assert!((2 * RATE..END).contains(&at), "{start}: it plays from the selection start: {at}");
        let status = h.state().ui.status.clone();
        assert!(status.starts_with("Record Ready off: ") && status.contains("Play Edit"), "{start}: {status}");
        run_until_stopped(&mut h);
        assert_eq!(state(&mut h), (false, false, false), "{start}: it stops by itself at the selection end");
        let app = h.state();
        let sel = app.engine.session().edit.selection;
        assert_eq!((sel.start, sel.end), (2 * RATE, END), "{start}: the selection is kept");
        assert_eq!(app.position(), 2 * RATE, "{start}: back at the selection start");
        assert!(app.engine.session().tracks[0].mixer.record_arm, "{start}: the track stays record-enabled");
        assert!(app.engine.session().tracks[0].clips().is_empty(), "{start}: nothing recorded");
        assert_eq!(app.engine.undo_label().map(str::to_owned), undo, "{start}: no undo step");
    }
}

#[test]
fn half_speed_in_record_ready_keeps_it_and_says_half_speed_recording_is_not_available() {
    for start in ["command", "key"] {
        let mut h = armed();
        click(&mut h, "transport.record_ready");
        if start == "key" {
            key(&mut h, Key::Space, Modifiers::SHIFT);
        } else {
            let refused = h.state_mut().run("transport.half_speed", json!({}));
            assert!(refused.as_ref().is_err_and(|e| e.contains("half-speed recording is not available")), "scripts see the refusal: {refused:?}");
            h.run_steps(2);
        }
        assert_eq!(state(&mut h), (true, false, false), "{start}: nothing plays or records, Record Ready stays");
        let status = h.state().ui.status.clone();
        assert!(status.contains("half-speed recording is not available") && status.contains("Record again or Stop cancels"), "{start}: {status}");
        click(&mut h, "transport.play");
        assert_eq!(state(&mut h), (false, true, true), "{start}: Play still records");
        assert!(!h.state().ui.status.contains("half-speed"), "{start}: the message goes with Record Ready: {}", h.state().ui.status);
    }
}

#[test]
fn play_edit_in_record_ready_plays_on_from_an_insertion_point_without_recording() {
    let mut h = armed();
    h.state_mut().run("transport.locate", json!({"at": RATE})).unwrap();
    h.run_steps(2);
    click(&mut h, "transport.record_ready");
    play_edit(&mut h, "command");
    h.run_steps(20);
    assert_eq!(state(&mut h), (false, true, false), "it plays on past the insertion point, recording nothing");
    assert!(h.state().position() > RATE, "{}", h.state().position());
    click(&mut h, "transport.stop");
    let app = h.state();
    assert_eq!(app.position(), RATE, "Stop returns to the insertion point");
    assert!(app.engine.session().tracks[0].mixer.record_arm && app.engine.session().tracks[0].clips().is_empty());
}

/// Armed or not, Play Edit starts at the same place with pre-roll or Loop Playback on: in Record
/// Ready it is the same Play Edit, with Record Ready turned off.
#[test]
fn play_edit_in_record_ready_plays_as_it_does_unarmed_with_pre_roll_or_loop_playback() {
    for option in ["options.pre_post_roll", "options.loop_playback"] {
        let mut starts = Vec::new();
        for arm in [false, true] {
            let mut h = armed();
            let app = h.state_mut();
            app.run("edit.select", json!({"start": 2 * RATE, "end": 3 * RATE})).unwrap();
            app.run("options.pre_roll", json!({"length": RATE / 2})).unwrap();
            app.run(option, json!({"value": true})).unwrap();
            h.run_steps(2);
            if arm {
                click(&mut h, "transport.record_ready");
            }
            play_edit(&mut h, "command");
            assert_eq!(state(&mut h), (false, true, false), "{option}, armed {arm}");
            starts.push(h.state().position() / (RATE / 4));
        }
        assert_eq!(starts[0], starts[1], "{option}: armed Play Edit starts where unarmed Play Edit does");
    }
}
