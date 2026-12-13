//! Setup › MIDI › MIDI Studio opens the system's MIDI studio setup, where MIDI devices are named,
//! as Pro Tools does on macOS (Reference Guide p.196: "In Pro Tools, choose Setup > MIDI > MIDI
//! Studio" launches Audio MIDI Setup). Where the system has none, SoundCraft's own MIDI Studio
//! window opens: the devices by their system names, each with its switch.
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;
use soundcraft_playback::midi::MidiInputs;
use soundcraft_ui_egui::{Services, SoundApp, menus};
use std::cell::Cell;
use std::rc::Rc;

const PATH: &str = "Setup > MIDI > MIDI Studio...";

/// The app with two stand-in MIDI devices, and the system's MIDI setup when `opens` is set: it
/// counts how often it is opened.
fn harness(opens: Option<Rc<Cell<u32>>>) -> Harness<'static, SoundApp> {
    let services = Services {
        open_midi_studio: opens.map(|count| {
            Box::new(move || {
                count.set(count.get() + 1);
                Ok("Audio MIDI Setup".to_string())
            }) as soundcraft_ui_egui::OpenMidiStudioFn
        }),
        ..Default::default()
    };
    let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, services);
    app.midi_inputs = Some(MidiInputs::with_port_names(Vec::new(), vec!["Keys".into(), "Drum Pad".into()]));
    let mut h =
        Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut SoundApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h
}

#[test]
fn the_menu_item_opens_the_system_midi_setup() {
    let opened = Rc::new(Cell::new(0));
    let mut h = harness(Some(opened.clone()));
    menus::invoke_menu(h.state_mut(), "setup.midi_studio", PATH);
    h.run_steps(2);
    assert_eq!(opened.get(), 1, "the menu opened it once");
    assert!(h.state().ui.status.contains("Audio MIDI Setup"), "the status line says what opened: {}", h.state().ui.status);
}

#[test]
fn without_a_system_midi_setup_the_item_opens_the_midi_studio_window() {
    let mut h = harness(None);
    menus::invoke_menu(h.state_mut(), "setup.midi_studio", PATH);
    h.run_steps(3);
    assert!(h.state().ui.show_midi_studio, "the item opens SoundCraft's MIDI Studio");
    assert!(h.state().ui.status.contains("MIDI Studio opened"), "{}", h.state().ui.status);
    // The devices by their system names, each with its switch: switching one off is kept per machine.
    let keys = h.get_by_label("Keys");
    assert_eq!(keys.accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    keys.click();
    h.run_steps(2);
    assert_eq!(h.state().ui.midi_inputs_off, ["Keys"]);
    // A script asking to open it is told what opened.
    h.state_mut().ui.show_midi_studio = false;
    let reply = h.state_mut().run("setup.midi_studio", json!({"open": true})).unwrap();
    assert_eq!(reply["opened"], json!("MIDI Studio"));
    assert!(h.state().ui.show_midi_studio);
}

#[test]
fn a_script_opens_it_only_when_asked_and_reads_the_devices_as_the_system_names_them() {
    let opened = Rc::new(Cell::new(0));
    let mut h = harness(Some(opened.clone()));
    let reply = h.state_mut().run("setup.midi_studio", json!({})).unwrap();
    assert_eq!(opened.get(), 0, "a programmatic call opens nothing by itself");
    assert_eq!(reply["ports"], json!(["Keys", "Drum Pad"]), "{reply}");
    assert_eq!(reply["opened"], json!(null), "{reply}");
    let reply = h.state_mut().run("setup.midi_studio", json!({"open": true})).unwrap();
    assert_eq!(opened.get(), 1);
    assert_eq!(reply["opened"], json!("Audio MIDI Setup"), "{reply}");
}
