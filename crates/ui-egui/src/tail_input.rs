//! Input held back while a punch is still in its tail.
//!
//! After Stop a punch's take is placed only once its input has come in (`SoundApp::take_tail`).
//! A click, key, wheel turn or screen-reader action in that time could start an edit that goes to
//! the engine without a command (a drag, a panel's control, a fader in the Mix window) and land
//! before the take. Such events are held, in every window, and handed to egui in their order once
//! the take is placed. Nothing waits on the UI thread, so a press and its release still arrive
//! close together: a click stays a click, and a held button doesn't turn into a drag.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// Shared between the app, which says when a tail is pending, and every viewport's raw input
/// (eframe's viewport hook, and the app's own `raw_input_hook` where there is none).
#[derive(Default)]
pub struct TailInputHold {
    holding: AtomicBool,
    held: Mutex<Vec<(egui::ViewportId, egui::Event)>>,
}

/// Whether `event` can start or end an edit: a key press, text, a mouse button, a wheel turn, a
/// clipboard or zoom gesture, or a screen-reader action. Pointer moves and focus changes pass.
pub(crate) fn acts(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key { .. }
            | egui::Event::Text(_)
            | egui::Event::Copy
            | egui::Event::Cut
            | egui::Event::Paste(_)
            | egui::Event::PointerButton { .. }
            | egui::Event::MouseWheel { .. }
            | egui::Event::Zoom(_)
            | egui::Event::AccessKitActionRequest(_)
    )
}

impl TailInputHold {
    /// Hold (`true`) or hand back (`false`) what acts, from the next raw input on.
    pub fn set_holding(&self, holding: bool) {
        self.holding.store(holding, Ordering::Relaxed);
    }

    /// The viewports that have held input to hand back.
    pub fn waiting(&self) -> Vec<egui::ViewportId> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ids: Vec<_> = held.iter().map(|(id, _)| *id).collect();
        ids.dedup();
        ids
    }

    /// Before egui reads `raw`: while holding, what acts is taken out of it; otherwise what was
    /// held for its viewport goes back in front of its own events. A viewport that still has held
    /// input keeps holding until it is handed back, so the order stays.
    pub fn filter(&self, raw: &mut egui::RawInput) {
        let id = raw.viewport_id;
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if self.holding.load(Ordering::Relaxed) {
            let (keep, hold): (Vec<_>, Vec<_>) = std::mem::take(&mut raw.events).into_iter().partition(|e| !acts(e));
            raw.events = keep;
            held.extend(hold.into_iter().map(|e| (id, e)));
            return;
        }
        if held.iter().any(|(v, _)| *v == id) {
            let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut *held).into_iter().partition(|(v, _)| *v == id);
            *held = others;
            let mut events: Vec<_> = mine.into_iter().map(|(_, e)| e).collect();
            events.append(&mut raw.events);
            raw.events = events;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: egui::pos2(20.0, 20.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    /// A frame of the window `id` with `events`, at `time`, filtered as the hook filters it;
    /// whether the button at 10..30 was clicked.
    fn frame(ctx: &egui::Context, hold: &TailInputHold, id: egui::ViewportId, time: f64, events: Vec<egui::Event>) -> bool {
        let mut raw = egui::RawInput {
            viewport_id: id,
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0))),
            events,
            ..Default::default()
        };
        hold.filter(&mut raw);
        let mut clicked = false;
        ctx.run_ui(raw, |ui| {
            clicked = ui.put(egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(30.0, 30.0)), egui::Button::new("x")).clicked();
        })
        .textures_delta
        .clear();
        clicked
    }

    /// A click right after Stop, while a punch's tail with the largest record offset (over 2 s)
    /// is pending, still clicks the button once the take is placed: the press and the release are
    /// handed to egui together, not 2 s apart.
    #[test]
    fn a_click_during_the_longest_tail_still_clicks() {
        let ctx = egui::Context::default();
        let hold = TailInputHold::default();
        let root = egui::ViewportId::ROOT;
        frame(&ctx, &hold, root, 0.0, vec![egui::Event::PointerMoved(egui::pos2(20.0, 20.0))]);
        hold.set_holding(true);
        assert!(!frame(&ctx, &hold, root, 0.1, vec![button(true)]));
        assert!(!frame(&ctx, &hold, root, 0.2, vec![button(false)]));
        // The tail goes on for over 2 s.
        assert!(!frame(&ctx, &hold, root, 2.2, vec![]));
        hold.set_holding(false);
        assert_eq!(hold.waiting(), [root]);
        assert!(frame(&ctx, &hold, root, 2.3, vec![]), "the click is handed back whole");
        assert!(hold.waiting().is_empty());
        // What the hold avoids: waiting out the tail on the press made it a press of over 2 s,
        // longer than a click may last, and the button did not fire.
        let held_press = TailInputHold::default();
        assert!(!frame(&ctx, &held_press, root, 3.0, vec![button(true)]));
        assert!(!frame(&ctx, &held_press, root, 5.1, vec![button(false)]), "a 2 s press is no click");
    }

    /// Each window holds its own input and gets it back in its own frame, in order; pointer moves
    /// pass at once; without a tail nothing is held.
    #[test]
    fn every_window_holds_its_own_input_in_order() {
        let hold = TailInputHold::default();
        let (root, mix) = (egui::ViewportId::ROOT, egui::ViewportId::from_hash_of("mix"));
        let raw = |id, events| egui::RawInput { viewport_id: id, events, ..Default::default() };
        let mut r = raw(root, vec![button(true)]);
        hold.filter(&mut r);
        assert_eq!(r.events.len(), 1, "no tail: nothing is held");
        hold.set_holding(true);
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        };
        let moved = egui::Event::PointerMoved(egui::pos2(1.0, 1.0));
        let mut m = raw(mix, vec![button(true), moved.clone(), wheel.clone()]);
        hold.filter(&mut m);
        assert_eq!(m.events, [moved], "the move passes");
        hold.set_holding(false);
        let mut r = raw(root, vec![]);
        hold.filter(&mut r);
        assert!(r.events.is_empty(), "the Mix window's input stays its own");
        let mut m = raw(mix, vec![button(false)]);
        hold.filter(&mut m);
        assert_eq!(m.events, [button(true), wheel, button(false)]);
    }
}
