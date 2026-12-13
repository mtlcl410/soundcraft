use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;
use soundcraft_ui_egui::{Services, SoundApp, menus};

/// Opens Setup › MIDI › MIDI Input Filter… from the menu in a test harness.
fn filter_dialog(app: SoundApp) -> Harness<'static, SoundApp> {
    let mut app = app;
    menus::invoke_menu(&mut app, "setup.midi_input_filter", "Setup > MIDI > MIDI Input Filter...");
    assert_eq!(app.dialogs.open_name(), Some("midi_input_filter"), "the menu item opens the dialog");
    let mut h =
        Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut SoundApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h
}

fn stored(h: &mut Harness<'_, SoundApp>) -> serde_json::Value {
    h.state_mut().run("setup.midi_input_filter", json!({})).unwrap()
}

#[test]
fn the_dialog_sets_the_mode_kinds_and_a_controller_row_on_ok() {
    let mut h = filter_dialog(SoundApp::new(soundcraft_engine::Engine::default(), None, Services::default()));
    h.get_by_label("Only").click();
    h.run_steps(2);
    h.get_by_label("Notes").click();
    h.get_by_label("Controller row 1").click();
    h.run_steps(2);
    assert_eq!(stored(&mut h)["mode"], "all", "nothing is stored before OK");
    h.get_by_label("OK").click();
    h.run_steps(2);
    assert_eq!(h.state().dialogs.open_name(), None);
    let r = stored(&mut h);
    assert_eq!((r["mode"].clone(), r["kinds"].clone(), r["controllers"][0].clone()), (json!("only"), json!(["notes"]), json!(0)));
}

#[test]
fn the_dialog_opens_with_the_stored_filter_and_cancel_keeps_it() {
    let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, Services::default());
    app.run("setup.midi_input_filter", json!({"mode": "except", "kinds": ["pitch_bend"], "controllers": [null, 64]})).unwrap();
    let mut h = filter_dialog(app);
    // The stored choices are shown: All Except, Pitch Bend, and the second row.
    let pitch = h.get_by_label("Pitch Bend").accesskit_node().toggled();
    assert_eq!(pitch, Some(egui::accesskit::Toggled::True));
    h.get_by_label("Pitch Bend").click();
    h.get_by_label("All").click();
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    let r = stored(&mut h);
    assert_eq!((r["mode"].clone(), r["kinds"].clone(), r["controllers"][1].clone()), (json!("except"), json!(["pitch_bend"]), json!(64)));
}
