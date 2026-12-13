//! The expanded Transport window: the sub counter with its own format menu, the editable Start,
//! End and Length fields, and the transport fade-in button and length field.

use egui::Key;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;
use soundcraft_ui_egui::{Services, SoundApp};

const SEC: i64 = 48_000;

/// The app with one track, a selection from 4 s to 6 s, the main counter in Min:Secs and the
/// Transport window open, expanded when `expanded`.
fn harness(expanded: bool) -> Harness<'static, SoundApp> {
    let mut engine = soundcraft_engine::Engine::default();
    engine.execute("track.new", &json!({})).unwrap();
    engine.execute("view.main_counter", &json!({"format": "min_secs"})).unwrap();
    engine.execute("view.transport_counters", &json!({"value": true})).unwrap();
    engine.execute("view.transport_expanded", &json!({"value": expanded})).unwrap();
    engine.execute("edit.select", &json!({"start": 4 * SEC, "end": 6 * SEC})).unwrap();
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

fn field_text(h: &Harness<'_, SoundApp>, label: &str) -> String {
    h.get_by_role_and_label(Role::TextInput, label).value().unwrap_or_default()
}

fn enter(h: &mut Harness<'_, SoundApp>, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, label).type_text(text);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn selection(h: &Harness<'_, SoundApp>) -> (i64, i64) {
    let sel = h.state().engine.session().edit.selection;
    (sel.start, sel.end)
}

#[test]
fn the_sub_counter_shows_only_in_the_expanded_view_in_its_own_format() {
    let h = harness(false);
    assert!(h.query_by_role_and_label(Role::Button, "Sub Counter").is_none(), "collapsed: main counter only");
    let mut h = harness(true);
    // The Edit toolbar has its own "Sub" readout; the Transport window's is the labelled button.
    assert!(h.query_by_role_and_label(Role::Button, "Sub Counter").is_some());
    h.state_mut().run("view.sub_counter", json!({"format": "bars_beats"})).unwrap();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Sub Counter").click();
    h.run_steps(2);
    // Its format menu lists the time formats with the current one selected.
    h.get_by_label("Samples").click();
    h.run_steps(3);
    assert_eq!(h.state().engine.session().edit.sub_counter, Some(soundcraft_time::TimeFormat::Samples));
    assert_eq!(h.state().engine.session().edit.main_counter, soundcraft_time::TimeFormat::MinSecs, "the main counter keeps its format");
}

#[test]
fn start_end_and_length_show_the_selection_and_set_it_when_typed() {
    let mut h = harness(true);
    assert_eq!(field_text(&h, "Start"), "0:04.000");
    assert_eq!(field_text(&h, "End"), "0:06.000");
    assert_eq!(field_text(&h, "Length"), "0:02.000");
    enter(&mut h, "Start", "0:03");
    assert_eq!(selection(&h), (3 * SEC, 6 * SEC), "Start moves the start, the end stays");
    enter(&mut h, "Length", "0:01.5");
    assert_eq!(selection(&h), (3 * SEC, 4 * SEC + SEC / 2), "Length moves the end");
    enter(&mut h, "End", "0:08");
    assert_eq!(selection(&h), (3 * SEC, 8 * SEC));
    assert_eq!(field_text(&h, "Length"), "0:05.000");
    enter(&mut h, "Start", "0:09");
    assert_eq!(selection(&h), (9 * SEC, 9 * SEC), "a start past the end moves the end to it, without a dialog");
    enter(&mut h, "End", "0:10");
    enter(&mut h, "Start", "0:07");
    enter(&mut h, "End", "0:05");
    assert_eq!(selection(&h), (5 * SEC, 5 * SEC), "an end before the start moves the start to it, without a dialog");
    enter(&mut h, "End", "0:09");
    enter(&mut h, "Start", "0:09");
    enter(&mut h, "End", "not a time");
    assert_eq!(selection(&h), (9 * SEC, 9 * SEC), "text that is no position changes nothing");
}

#[test]
fn the_fade_in_button_and_length_field_set_the_transport_fade_in() {
    let mut h = harness(true);
    assert_eq!(field_text(&h, "Fade-in length"), "0.000 s");
    assert_eq!(soundcraft_mix::transport_fade_in(h.state().engine.session()), 0, "off by default: playback unchanged");
    enter(&mut h, "Fade-in length", "0.25");
    assert_eq!(field_text(&h, "Fade-in length"), "0.250 s");
    assert_eq!(soundcraft_mix::transport_fade_in(h.state().engine.session()), 0, "the length alone does not switch it on");
    h.get_by_label("Fade-in").click();
    h.run_steps(3);
    assert_eq!(soundcraft_mix::transport_fade_in(h.state().engine.session()), SEC / 4);
    enter(&mut h, "Fade-in length", "5");
    assert_eq!(soundcraft_mix::transport_fade_in(h.state().engine.session()), SEC / 4, "longer than 4 s is refused");
    h.get_by_label("Fade-in").click();
    h.run_steps(3);
    assert_eq!(soundcraft_mix::transport_fade_in(h.state().engine.session()), 0);
}

fn flag(h: &Harness<'_, SoundApp>, f: &str) -> bool {
    h.state().engine.session().edit.flags.contains(f)
}

#[test]
fn the_window_menu_and_a_right_click_show_and_set_the_transport_views() {
    let mut h = harness(false);
    h.get_by_label("Transport window options").click();
    h.run_steps(3);
    // The View › Transport items, with their state.
    for label in ["Counters", "MIDI Controls", "Synchronization", "Output Meters", "Expanded"] {
        assert!(h.query_by_role_and_label(Role::CheckBox, label).is_some(), "{label}");
    }
    h.get_by_role_and_label(Role::CheckBox, "Output Meters").click();
    h.run_steps(3);
    assert!(flag(&h, "view.transport.output_meters"));
    assert!(h.query_by_role_and_label(Role::CheckBox, "MIDI Controls").is_none(), "the menu closed with the choice");
    // Right-click in the window, on its background left of the Expand/Collapse button, opens the same menu.
    let plus = h.get_by_label("Expand/Collapse").rect();
    let pos = egui::pos2(plus.min.x - 12.0, plus.center().y);
    let s = &mut h.state_mut().synthetic;
    s.push(egui::Event::PointerMoved(pos));
    s.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE });
    s.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE });
    // Synthetic pointer events reach egui through the app's raw input hook.
    for _ in 0..6 {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    h.get_by_role_and_label(Role::CheckBox, "MIDI Controls").click();
    h.run_steps(3);
    assert!(flag(&h, "view.transport.midi_controls"));
}

#[test]
fn the_expand_button_and_its_modifier_clicks_toggle_the_views() {
    let mut h = harness(false);
    h.get_by_label("Expand/Collapse").click();
    h.run_steps(3);
    assert!(flag(&h, "view.transport.expanded"));
    h.get_by_label("Expand/Collapse").click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(3);
    assert!(flag(&h, "view.transport.midi_controls"), "Command-click (Ctrl off macOS): MIDI controls");
    // Counters (on in this window) and MIDI controls both shown: Alt-click hides both, then shows both.
    h.get_by_label("Expand/Collapse").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(3);
    assert!(!flag(&h, "view.transport.counters") && !flag(&h, "view.transport.midi_controls"), "Alt-click hides both");
    h.get_by_label("Expand/Collapse").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(3);
    assert!(flag(&h, "view.transport.counters") && flag(&h, "view.transport.midi_controls"), "and shows both");
    assert!(flag(&h, "view.transport.expanded"), "modifier clicks leave Expanded alone");
}

#[test]
fn the_count_off_button_shows_its_bar_count() {
    let mut h = harness(true);
    h.state_mut().run("view.transport_midi_controls", json!({"value": true})).unwrap();
    h.run_steps(3);
    let bars = h.state().engine.session().edit.countoff_bars;
    assert!(h.query_by_label(&format!("Count Off {bars}")).is_some());
}
