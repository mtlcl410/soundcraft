//! Clicks on a track's Solo and Mute buttons, shared by the Edit window track headers, the Mix
//! window strips and the Output window strips. A plain click toggles the track. Alt (Option on macOS) sets every track to the
//! state the clicked one is switching to, so Alt-clicking a lit Solo clears every solo. Shift-click
//! adds or removes one solo without clearing the others, even in X-OR solo mode. Ctrl-click
//! (Command on macOS) on Solo toggles the track's Solo Safe.
//!
//! The Record Enable and Input Monitoring buttons share the same rule for Alt-click (every audio,
//! MIDI and Instrument track), and Alt-Shift-click on a selected track sets every selected track that
//! has the button. Each modifier click is one command with the track list and the new state.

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

/// The tracks a Record Enable or Input Monitoring modifier click changes: every track with a
/// playlist (audio, MIDI, Instrument), or, with Shift on a selected track, the selected ones.
/// `None` when the click is a plain click on `track`.
fn record_scope(app: &SoundApp, track: TrackId, mods: Modifiers) -> Option<Vec<u64>> {
    if !mods.alt {
        return None;
    }
    let s = app.engine.session();
    if mods.shift {
        if !s.edit.selected_tracks.contains(&track) {
            return None;
        }
        let picked = s.tracks.iter().filter(|t| t.kind.has_playlist() && s.edit.selected_tracks.contains(&t.id));
        return Some(picked.map(|t| t.id.0).collect());
    }
    Some(s.tracks.iter().filter(|t| t.kind.has_playlist()).map(|t| t.id.0).collect())
}

/// A click on `track`'s Record Enable (`input == false`) or Input Monitoring button, with the
/// modifiers held.
pub(crate) fn record_click(app: &mut SoundApp, track: TrackId, mods: Modifiers, input: bool) {
    let cmd = if input { "mix.input_monitor" } else { "mix.record_arm" };
    let _ = match record_scope(app, track, mods) {
        Some(tracks) => {
            let lit = app.engine.session().track(track).is_some_and(|t| if input { t.mixer.input_monitor } else { t.mixer.record_arm });
            app.run(cmd, json!({"tracks": tracks, "value": !lit}))
        }
        None => app.run(cmd, json!({"track": track.0})),
    };
}
