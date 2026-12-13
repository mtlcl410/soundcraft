//! The Transport window's Conductor button switches the session between the tempo map and the
//! manual tempo; while it is off the tempo fields show and set the manual tempo, the Bars|Beats
//! positions follow it and the tempo map is locked.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;
use soundcraft_ui_egui::{Services, SoundApp};

fn harness() -> Harness<'static, SoundApp> {
    let mut engine = soundcraft_engine::Engine::default();
    engine.execute("track.new", &json!({})).unwrap();
    engine.execute("view.transport_midi_controls", &json!({"value": true})).unwrap();
    let mut app = SoundApp::new(engine, None, Services::default());
    app.ui.show_transport = true;
    let mut h =
        Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut SoundApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(4);
    h
}

fn tempo_texts(h: &Harness<'_, SoundApp>) -> Vec<String> {
    h.query_all_by_label("Tempo (BPM)").map(|n| n.value().unwrap_or_default()).collect()
}

#[test]
fn the_conductor_button_switches_to_the_manual_tempo_and_the_fields_follow() {
    let mut h = harness();
    assert!(soundcraft_mix::conductor(h.state().engine.session()), "on by default");
    h.get_by_label("Conductor").click();
    h.run_steps(3);
    assert!(!soundcraft_mix::conductor(h.state().engine.session()));
    h.state_mut().run("options.manual_tempo", json!({"bpm": 90.0})).unwrap();
    h.run_steps(3);
    let shown = tempo_texts(&h);
    assert!(shown.len() >= 2, "the toolbar's and the Transport window's tempo fields: {shown:?}");
    assert!(shown.iter().all(|t| t.starts_with("90")), "both show the manual tempo: {shown:?}");
    // The Bars|Beats ruler, grid and counters read the session's live map, which now holds the
    // manual tempo: one bar of 4/4 at 120 bpm (96000 samples) is three beats at 90.
    let bars =
        |h: &Harness<'_, SoundApp>| h.state().engine.session().format_position(96_000, soundcraft_time::TimeFormat::BarsBeats).replace(' ', "");
    assert!(bars(&h).starts_with("1|4"), "{}", bars(&h));
    // Typing in a tempo field sets the manual tempo; the tempo map is not edited.
    h.state_mut().run("options.manual_tempo", json!({"bpm": 60.0})).unwrap();
    h.run_steps(3);
    assert!(bars(&h).starts_with("1|3"), "{}", bars(&h));
    assert!(h.state_mut().run("event.tempo", json!({"bpm": 100.0, "at": 48_000})).is_err(), "the tempo map is locked");
    h.get_by_label("Conductor").click();
    h.run_steps(3);
    assert!(tempo_texts(&h).iter().all(|t| t.starts_with("120")), "on again: the tempo map");
    assert!(bars(&h).starts_with("2|1"), "{}", bars(&h));
}
