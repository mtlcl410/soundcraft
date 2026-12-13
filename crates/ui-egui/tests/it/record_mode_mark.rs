//! The Record buttons show which record mode is on.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use soundcraft_ui_egui::{Services, SoundApp};

/// Each mode chosen from its Options command changes what the Transport window's Record button
/// says, and Normal (no mode) says so too; the toolbar's Record button follows.
#[test]
fn the_record_buttons_name_the_record_mode() {
    let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, Services::default());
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
    let descriptions = |h: &Harness<SoundApp>| {
        let mut all: Vec<String> = h
            .query_all_by(|n| n.description().is_some_and(|d| d.starts_with("Record mode")))
            .filter_map(|n| n.accesskit_node().description().map(|d| d.to_string()))
            .collect();
        all.sort();
        all
    };
    let normal = descriptions(&h);
    assert_eq!(normal.len(), 2, "the toolbar's and the Transport window's Record buttons: {normal:?}");
    assert!(normal.iter().all(|d| d.contains("Normal")), "{normal:?}");
    let mut seen = vec![normal[0].clone()];
    for id in ["options.loop_record", "options.quickpunch", "options.destructive_record", "options.trackpunch", "options.destructive_punch"] {
        h.state_mut().run(id, serde_json::json!({"value": true})).unwrap();
        h.run_steps(2);
        let now = descriptions(&h);
        assert_eq!(now.len(), 2, "{id}: {now:?}");
        assert_eq!(now[0], now[1], "{id}: both buttons say the same");
        assert!(!seen.contains(&now[0]), "{id}: a mode of its own: {now:?} after {seen:?}");
        seen.push(now[0].clone());
    }
    h.state_mut().run("options.destructive_punch", serde_json::json!({"value": false})).unwrap();
    h.run_steps(2);
    assert_eq!(descriptions(&h), normal, "back to Normal");
}
