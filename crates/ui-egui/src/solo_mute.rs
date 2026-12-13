//! Clicks on a track's Solo and Mute buttons, shared by the Edit window track headers, the Mix
//! window strips and the Output window strips. A plain click toggles the track. Alt (Option on macOS) sets every track to the
//! state the clicked one is switching to, so Alt-clicking a lit Solo clears every solo. Shift-click
//! adds or removes one solo without clearing the others, even in X-OR solo mode. Ctrl-click
//! (Command on macOS) on Solo toggles the track's Solo Safe.
//!
//! The Record Enable button takes the same modifier for Record Safe: Ctrl-click (Command on
//! macOS) toggles it on the track, adding Alt (Option) toggles it on every audio, MIDI and
//! instrument track, and adding Shift too toggles it on the selected tracks.

use egui::{Modifiers, Response, Stroke, Ui, pos2};
use serde_json::json;
use soundcraft_model::{TrackId, TrackKind};

use crate::{SoundApp, theme::Tokens};

/// Marks a Solo button whose track is Solo Safe: a bar under the badge, in the badge's own ink (so
/// it shows lit or unlit, and colour is not the signal), and "Solo Safe" as the button's
/// accessible description. `lit` is whether the button is drawn lit.
pub(crate) fn mark_solo_safe(ui: &Ui, resp: &Response, lit: bool) {
    let t = Tokens::current();
    let r = resp.rect;
    let y = r.center().y + r.height() * 0.32;
    let half = (r.width() * 0.22).max(3.5);
    let ink = if lit { t.text_dark } else { t.text };
    ui.painter().line_segment([pos2(r.center().x - half, y), pos2(r.center().x + half, y)], Stroke::new(1.5, ink));
    let safe = crate::localization::text("Solo Safe");
    resp.ctx.accesskit_node_builder(resp.id, |node| node.set_description(safe));
}

/// Marks a Record Enable button whose track is in Record Safe: the button is dimmed and crossed
/// by a bar (so colour is not the only signal), says "Record Safe" as its accessible description,
/// and its hover text says how to leave Record Safe.
pub(crate) fn mark_record_safe(ui: &Ui, resp: &Response) -> Response {
    let t = Tokens::current();
    let r = resp.rect;
    ui.painter().rect_filled(r, 2.0, t.panel_bg.gamma_multiply(0.6));
    let bar = r.shrink(r.width() * 0.2);
    ui.painter().line_segment([bar.left_bottom(), bar.right_top()], Stroke::new(1.5, t.text_dim));
    let safe = crate::localization::text("Record Safe");
    resp.ctx.accesskit_node_builder(resp.id, |node| node.set_description(safe));
    resp.clone().on_hover_text(leave_record_safe_hint(ui.ctx().os() == egui::os::OperatingSystem::Mac))
}

fn leave_record_safe_hint(mac: bool) -> &'static str {
    if mac {
        crate::localization::text("Record Safe: Command-click to allow recording")
    } else {
        crate::localization::text("Record Safe: Ctrl-click to allow recording")
    }
}

/// The tracks Record Safe applies to when it is set on all tracks: audio, MIDI and instrument.
fn record_safe_tracks(app: &SoundApp) -> Vec<u64> {
    let s = app.engine.session();
    s.tracks.iter().filter(|t| matches!(t.kind, TrackKind::Audio | TrackKind::Midi | TrackKind::Instrument)).map(|t| t.id.0).collect()
}

/// A click on `track`'s Record Enable button, with the modifiers held. `mac` picks the modifier
/// named in the status line.
pub(crate) fn record_click(app: &mut SoundApp, track: TrackId, mods: Modifiers, mac: bool) {
    let safe = soundcraft_engine::cmd::record_safe(app.engine.session(), track);
    if mods.command {
        let tracks = if mods.alt && mods.shift {
            let selected = &app.engine.session().edit.selected_tracks;
            let mut tracks: Vec<u64> = record_safe_tracks(app).into_iter().filter(|t| selected.contains(&TrackId(*t))).collect();
            if !tracks.contains(&track.0) {
                tracks.push(track.0);
            }
            tracks
        } else if mods.alt {
            record_safe_tracks(app)
        } else {
            vec![track.0]
        };
        let _ = app.run("mix.record_safe", json!({"tracks": tracks, "value": !safe}));
    } else if app.run("mix.record_arm", json!({"track": track.0})).is_err() && safe {
        let name = app.engine.session().track(track).map(|t| t.name.clone()).unwrap_or_default();
        app.ui.status = crate::localized_format!("{} is in Record Safe. {}", name, leave_record_safe_hint(mac));
    }
}

/// Every track a Solo or Mute button can change: all but the master. Hidden and inactive tracks are
/// included, so Alt-clicking a lit Solo clears a solo nobody can see, which would otherwise keep every
/// other track silent.
fn all_tracks(app: &SoundApp) -> Vec<u64> {
    app.engine.session().tracks.iter().filter(|t| t.kind != TrackKind::Master).map(|t| t.id.0).collect()
}

/// A click on `track`'s Solo button, with the modifiers held.
pub(crate) fn solo_click(app: &mut SoundApp, track: TrackId, mods: Modifiers) {
    let soloed = app.engine.session().track(track).is_some_and(|t| t.mixer.solo);
    let _ = if mods.alt {
        let tracks = all_tracks(app);
        app.run("mix.solo", json!({"tracks": tracks, "value": !soloed, "exclusive": false}))
    } else if mods.command {
        app.run("mix.solo_safe", json!({"track": track.0}))
    } else if mods.shift {
        app.run("mix.solo", json!({"track": track.0, "exclusive": false}))
    } else {
        app.run("mix.solo", json!({"track": track.0}))
    };
}

/// A click on `track`'s Mute button, with the modifiers held.
pub(crate) fn mute_click(app: &mut SoundApp, track: TrackId, mods: Modifiers) {
    let _ = if mods.alt {
        let muted = app.engine.session().track(track).is_some_and(|t| t.mixer.mute);
        let tracks = all_tracks(app);
        app.run("mix.mute", json!({"tracks": tracks, "value": !muted}))
    } else {
        app.run("mix.mute", json!({"track": track.0}))
    };
}
