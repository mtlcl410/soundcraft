//! Modifier clicks on the track headers' Solo, Mute and Record Enable buttons.

use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;
use soundcraft_model::TrackKind;
use soundcraft_ui_egui::{Services, SoundApp};

const ALT: Modifiers = Modifiers { alt: true, ..Modifiers::NONE };
const SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::NONE };
const CMD: Modifiers = Modifiers { mac_cmd: cfg!(target_os = "macos"), ctrl: !cfg!(target_os = "macos"), command: true, ..Modifiers::NONE };

fn step(h: &mut Harness<'_, SoundApp>) {
    let mut raw = std::mem::take(h.input_mut());
    let ctx = h.ctx.clone();
    h.state_mut().raw_input_hook(&ctx, &mut raw);
    *h.input_mut() = raw;
    h.step();
}

/// Click the button whose accessible name is `label`, holding `modifiers`.
fn click(h: &mut Harness<'_, SoundApp>, label: &str, modifiers: Modifiers) {
    let pos = h.get_by_label(label).rect().center();
    h.state_mut().synthetic.extend([
        Event::ModifiersChanged(modifiers),
        Event::PointerMoved(pos),
        Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers },
        Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers },
        Event::ModifiersChanged(Modifiers::NONE),
    ]);
    for _ in 0..6 {
        step(h);
    }
}

fn harness(xor: bool) -> Harness<'static, SoundApp> {
    let mut app = SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default());
    app.run("track.height", json!({"tracks": ["Kick", "Snare", "Bass"], "height": "medium"})).unwrap();
    app.run("options.solo_mode", json!({"mode": "sip", "xor": xor})).unwrap();
    let mut h =
        Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut SoundApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    for _ in 0..6 {
        step(&mut h);
    }
    h
}

/// Names of the tracks whose `pick` is on, master left out.
fn on(h: &Harness<'_, SoundApp>, pick: fn(&soundcraft_model::Track) -> bool) -> Vec<String> {
    h.state().engine.session().tracks.iter().filter(|t| t.kind != TrackKind::Master && pick(t)).map(|t| t.name.clone()).collect()
}

fn soloed(h: &Harness<'_, SoundApp>) -> Vec<String> {
    on(h, |t| t.mixer.solo)
}

fn muted(h: &Harness<'_, SoundApp>) -> Vec<String> {
    on(h, |t| t.mixer.mute)
}

fn every_track(h: &Harness<'_, SoundApp>) -> Vec<String> {
    on(h, |_| true)
}

#[test]
fn alt_click_on_a_lit_solo_clears_every_solo() {
    let mut h = harness(false);
    click(&mut h, "Solo for Kick", Modifiers::NONE);
    click(&mut h, "Solo for Snare", Modifiers::NONE);
    assert_eq!(soloed(&h), ["Kick", "Snare"]);
    click(&mut h, "Solo for Kick", ALT);
    assert!(soloed(&h).is_empty(), "{:?}", soloed(&h));
    click(&mut h, "Solo for Bass", ALT);
    assert_eq!(soloed(&h), every_track(&h));
}

#[test]
fn shift_click_adds_a_solo_in_x_or_mode() {
    let mut h = harness(true);
    click(&mut h, "Solo for Kick", Modifiers::NONE);
    click(&mut h, "Solo for Snare", Modifiers::NONE);
    assert_eq!(soloed(&h), ["Snare"], "X-OR mode cancels the previous solo");
    click(&mut h, "Solo for Bass", SHIFT);
    assert_eq!(soloed(&h), ["Snare", "Bass"]);
    click(&mut h, "Solo for Snare", SHIFT);
    assert_eq!(soloed(&h), ["Bass"]);
}

/// Whether the button named `label` says it is Solo Safe to assistive technology.
fn says_solo_safe(h: &Harness<'_, SoundApp>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().description().is_some_and(|d| d.contains("Solo Safe"))
}

#[test]
fn command_click_on_solo_toggles_solo_safe_only() {
    let mut h = harness(false);
    let safe = |h: &Harness<'_, SoundApp>| on(h, |t| t.mixer.solo_safe);
    click(&mut h, "Solo for Kick", CMD);
    assert_eq!(safe(&h), ["Kick"]);
    assert!(soloed(&h).is_empty());
    assert!(says_solo_safe(&h, "Solo for Kick"), "a Solo Safe track's Solo button says so");
    assert!(!says_solo_safe(&h, "Solo for Snare"));
    click(&mut h, "Solo for Kick", CMD);
    assert!(safe(&h).is_empty());
    assert!(!says_solo_safe(&h, "Solo for Kick"), "the mark goes with Solo Safe");
}

#[test]
fn alt_click_on_mute_sets_every_track_to_match() {
    let mut h = harness(false);
    click(&mut h, "Mute for Snare", ALT);
    assert_eq!(muted(&h), every_track(&h));
    click(&mut h, "Mute for Kick", Modifiers::NONE);
    assert!(!muted(&h).contains(&"Kick".to_string()));
    click(&mut h, "Mute for Snare", ALT);
    assert!(muted(&h).is_empty(), "{:?}", muted(&h));
}

fn record_safe(h: &Harness<'_, SoundApp>) -> Vec<String> {
    let s = h.state().engine.session();
    s.tracks.iter().filter(|t| soundcraft_engine::cmd::record_safe(s, t.id)).map(|t| t.name.clone()).collect()
}

fn says_record_safe(h: &Harness<'_, SoundApp>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().description().is_some_and(|d| d.contains("Record Safe"))
}

/// Ctrl-click (Command on macOS) on a Record Enable button toggles Record Safe, in the Edit and the
/// Mix window alike; a plain click on a safe track then arms nothing and the status line says why.
#[test]
fn command_click_on_record_enable_toggles_record_safe() {
    for mix in [false, true] {
        let mut h = harness(false);
        if mix {
            h.state_mut().ui.window = soundcraft_ui_egui::MainWindow::Mix;
            for _ in 0..6 {
                step(&mut h);
            }
        }
        let armed = |h: &Harness<'_, SoundApp>| on(h, |t| t.mixer.record_arm);
        click(&mut h, "Record enable for Kick", Modifiers::NONE);
        assert_eq!(armed(&h), ["Kick"], "mix window: {mix}");
        click(&mut h, "Record enable for Kick", CMD);
        assert_eq!(record_safe(&h), ["Kick"], "mix window: {mix}");
        assert!(armed(&h).is_empty(), "Record Safe takes the track out of record enable (mix window: {mix})");
        assert!(says_record_safe(&h, "Record enable for Kick"));
        assert!(!says_record_safe(&h, "Record enable for Snare"));
        click(&mut h, "Record enable for Kick", Modifiers::NONE);
        assert!(armed(&h).is_empty(), "a safe track is not armed (mix window: {mix})");
        assert!(h.state().ui.status.contains("Record Safe"), "{}", h.state().ui.status);
        click(&mut h, "Record enable for Kick", CMD);
        assert!(record_safe(&h).is_empty());
        assert!(!says_record_safe(&h, "Record enable for Kick"), "the mark goes with Record Safe");
    }
}

/// Adding Alt (Option) sets Record Safe on every recordable track; adding Shift as well, on the
/// selected tracks only.
#[test]
fn alt_command_click_sets_record_safe_on_all_or_selected_tracks() {
    let alt_cmd = Modifiers { alt: true, ..CMD };
    let alt_shift_cmd = Modifiers { alt: true, shift: true, ..CMD };
    let mut h = harness(false);
    let recordable = on(&h, |t| matches!(t.kind, TrackKind::Audio | TrackKind::Midi | TrackKind::Instrument));
    click(&mut h, "Record enable for Snare", alt_cmd);
    assert_eq!(record_safe(&h), recordable);
    click(&mut h, "Record enable for Snare", alt_cmd);
    assert!(record_safe(&h).is_empty());
    let pick: Vec<soundcraft_model::TrackId> =
        h.state().engine.session().tracks.iter().filter(|t| t.name == "Kick" || t.name == "Bass").map(|t| t.id).collect();
    h.state_mut().engine.session_mut().edit.selected_tracks = pick;
    click(&mut h, "Record enable for Kick", alt_shift_cmd);
    assert_eq!(record_safe(&h), ["Kick", "Bass"]);
}
