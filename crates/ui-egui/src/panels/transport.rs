use super::{Align2, Rect, Sense, SoundApp, Tokens, Ui, json, mono, pos2, vec2};
use soundcraft_model::Session;
use soundcraft_time::{Samples, TimeFormat, format_length};

pub(super) fn transport_window(app: &mut SoundApp, ctx: &egui::Context) {
    let mut open = app.ui.show_transport;
    if !open {
        return;
    }
    let t = Tokens::current();
    let shown = egui::Window::new(crate::localization::text("Transport"))
        .id(egui::Id::unique("Transport"))
        .open(&mut open)
        .resizable(false)
        .default_pos(pos2(400.0, 500.0))
        .show(ctx, |ui| {
            let flags = app.engine.session().edit.flags.clone();
            let expanded = flags.contains("view.transport.expanded");
            ui.horizontal(|ui| {
                for (icon, cmd) in [
                    ("rtz", "transport.rtz"),
                    ("rewind", "transport.rewind"),
                    ("stop", "transport.stop"),
                    ("play", "transport.play"),
                    ("ffwd", "transport.fast_forward"),
                    ("end", "transport.go_to_end"),
                    ("record", "transport.record"),
                ] {
                    let resp = crate::widgets::icon_button(
                        ui,
                        vec2(34.0, 26.0),
                        icon,
                        (cmd == "transport.play" && app.is_playing()) || (cmd == "transport.record" && app.engine.transport.recording),
                        cmd,
                    );
                    if cmd == "transport.record"
                        && let Some(why) = app.record_hint()
                    {
                        egui::Tooltip::for_widget(&resp).show(|ui| ui.label(why));
                    }
                    if resp.clicked() {
                        let _ = app.run(cmd, json!({}));
                    }
                }
                if flags.contains("view.transport.output_meters") {
                    let (r, _) = ui.allocate_exact_size(vec2(22.0, 26.0), Sense::hover());
                    let m = app.main_meter;
                    crate::widgets::meter(ui, Rect::from_min_size(r.min, vec2(10.0, 26.0)), m.level[0], m.hold[0], m.clip);
                    crate::widgets::meter(ui, Rect::from_min_size(pos2(r.min.x + 12.0, r.min.y), vec2(10.0, 26.0)), m.level[1], m.hold[1], m.clip);
                    let name = crate::localization::text("Main output");
                    if crate::widgets::clip_light(ui, r, ui.scope_id().with("transport_clip_light"), m.clip, name) {
                        let _ = app.run("track.clear_clip_indicators", json!({}));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let menu = ui.button("\u{2261}").on_hover_text(crate::localization::text("Transport window options"));
                    let menu = crate::widgets::named_text_field(menu, crate::localization::text("Transport window options"));
                    egui::Popup::menu(&menu).show(|ui| window_menu(app, ui));
                    let hint = if cfg!(target_os = "macos") {
                        "Show or hide the expanded view. Command-click: MIDI controls. Control-click: counters. Option-click: counters and MIDI controls."
                    } else {
                        "Show or hide the expanded view. Ctrl-click: MIDI controls. Alt-click: counters and MIDI controls."
                    };
                    let plus = ui.button(if expanded { "\u{2212}" } else { "+" }).on_hover_text(crate::localization::text(hint));
                    let plus = crate::widgets::named_text_field(plus, crate::localization::text("Expand/Collapse"));
                    if plus.clicked() {
                        let m = ui.input(|i| i.modifiers);
                        expand_click(app, m);
                    }
                });
            });
            let s = app.engine.session_arc();
            let fmt = |x: i64| s.format_position(x, s.edit.main_counter);
            let counters = flags.contains("view.transport.counters") || expanded || flags.is_empty();
            if counters {
                ui.label(egui::RichText::new(fmt(app.position())).font(mono(20.0)).color(t.counter_text));
            }
            // The sub counter shows when the counters and the expanded view are both on.
            if counters && expanded {
                sub_counter(app, ui);
            }
            if expanded {
                egui::Grid::new("tx_exp").num_columns(4).show(ui, |ui| {
                    ui.label(crate::localization::text("Start"));
                    selection_field(app, ui, SelectionField::Start);
                    ui.label(crate::localization::text("Pre-roll"));
                    roll_field(app, ui, Roll::Pre);
                    ui.end_row();
                    ui.label(crate::localization::text("End"));
                    selection_field(app, ui, SelectionField::End);
                    ui.label(crate::localization::text("Post-roll"));
                    roll_field(app, ui, Roll::Post);
                    ui.end_row();
                    ui.label(crate::localization::text("Length"));
                    selection_field(app, ui, SelectionField::Length);
                    fade_in_toggle(app, ui);
                    fade_in_field(app, ui);
                    ui.end_row();
                });
            }
            if flags.contains("view.transport.midi_controls") || expanded {
                let (click, countoff, merge, loop_rec, prepost) = {
                    let e = &app.engine.session().edit;
                    (e.click, e.countoff, e.midi_merge, e.loop_record, e.pre_post_roll)
                };
                ui.horizontal(|ui| {
                    for (label, on, cmd) in [
                        ("Click", click, "options.click"),
                        ("Count Off", countoff, "options.countoff"),
                        ("MIDI Merge", merge, "options.midi_merge"),
                        ("Loop Rec", loop_rec, "options.loop_record"),
                        ("Pre/Post", prepost, "options.pre_post_roll"),
                    ] {
                        // Count Off shows how many bars it counts.
                        let text = if cmd == "options.countoff" {
                            crate::localized_format!("Count Off {bars}", bars = app.engine.session().edit.countoff_bars)
                        } else {
                            crate::localization::text(label).to_string()
                        };
                        if ui.selectable_label(on, text).clicked() {
                            let _ = app.run(cmd, json!({}));
                        }
                    }
                });
                let tick = app.engine.session().tempo.samples_to_ticks(app.position(), app.engine.session().sample_rate);
                let bpm = app.engine.session().tempo.tempo_at_tick(tick);
                let m = app.engine.session().tempo.meter_at_tick(tick);
                ui.label(
                    egui::RichText::new(crate::localized_format!("♩ = {bpm:.2}   {n}/{d}", bpm = bpm, n = m.numerator, d = m.denominator))
                        .font(mono(12.0))
                        .color(t.counter_text),
                );
            }
        });
    // Right-click in the window opens the same menu as its options button.
    // (The window itself only senses drags, so the right-click is read from the pointer: one that
    // lands in the window, with no other window above it there.)
    if let Some(r) = shown {
        let at = ctx.input(|i| i.pointer.secondary_clicked().then(|| i.pointer.interact_pos()).flatten());
        let right = at.is_some_and(|p| r.response.rect.contains(p) && ctx.layer_id_at(p) == Some(r.response.layer_id));
        egui::Popup::menu(&r.response)
            .id(egui::Id::unique("transport_window_context_menu"))
            .open_memory(right.then_some(egui::SetOpenCommand::Bool(true)))
            .at_pointer_fixed()
            .show(|ui| window_menu(app, ui));
    }
    app.ui.show_transport = open;
}

/// The Transport window's options menu (its button and a right-click in the window): the View ›
/// Transport items with their state, each running its command. Placeholders stay disabled, as in
/// the View menu.
fn window_menu(app: &mut SoundApp, ui: &mut Ui) {
    use soundcraft_engine::catalog;
    let flags = app.engine.session().edit.flags.clone();
    for path in catalog::catalog().into_iter().filter(|p| p.starts_with("View > Transport > ")) {
        let Some(cmd) = catalog::implemented_by(path, &[]) else { continue };
        let label = path.rsplit(" > ").next().unwrap_or(path);
        let mut on = flags.contains(&cmd.replacen("view.transport_", "view.transport.", 1));
        let placeholder = catalog::is_placeholder(path);
        let resp = ui.add_enabled(!placeholder, egui::Checkbox::new(&mut on, crate::localization::text(label)));
        if placeholder {
            resp.on_disabled_hover_text(crate::localization::text("Not available yet."));
        } else if resp.changed() {
            let _ = app.run(&cmd, json!({"value": on}));
            ui.close();
        }
    }
}

/// The Expand/Collapse button: a click shows or hides the expanded view; Command-click (Ctrl-click
/// off macOS) the MIDI controls; Control-click on macOS the counters; Option-click (Alt-click)
/// the counters and MIDI controls together (both shown unless both are already).
fn expand_click(app: &mut SoundApp, m: egui::Modifiers) {
    let flags = app.engine.session().edit.flags.clone();
    let on = |flag: &str| flags.contains(flag);
    let (counters, midi) = ("view.transport.counters", "view.transport.midi_controls");
    if m.alt {
        let show = !(on(counters) && on(midi));
        let _ = app.run("view.transport_counters", json!({"value": show}));
        let _ = app.run("view.transport_midi_controls", json!({"value": show}));
    } else if m.command {
        let _ = app.run("view.transport_midi_controls", json!({"value": !on(midi)}));
    } else if m.ctrl {
        let _ = app.run("view.transport_counters", json!({"value": !on(counters)}));
    } else {
        let _ = app.run("view.transport_expanded", json!({"value": !on("view.transport.expanded")}));
    }
}

/// The Transport window's sub counter: the play position in the sub counter's own format (the
/// Edit toolbar's default, Samples, when none is set). Clicking it opens the format menu.
fn sub_counter(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let (txt, format) = {
        let s = app.engine.session();
        let format = s.edit.sub_counter.unwrap_or(TimeFormat::Samples);
        (s.format_position(app.position(), format), format)
    };
    let resp = ui
        .add(egui::Button::new(egui::RichText::new(format!("{txt} \u{25be}")).font(mono(12.0)).color(t.counter_text)).frame(false))
        .on_hover_text(crate::localization::text(format.label()));
    let resp = crate::widgets::named_text_field(resp, crate::localization::text("Sub Counter"));
    crate::toolbar::format_menu(app, &resp, format, "view.sub_counter");
}

/// Which part of the edit selection a Transport field shows and sets.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectionField {
    Start,
    End,
    Length,
}

impl SelectionField {
    fn label(self) -> &'static str {
        match self {
            SelectionField::Start => "Start",
            SelectionField::End => "End",
            SelectionField::Length => "Length",
        }
    }

    fn text(self, s: &Session) -> String {
        let sel = s.edit.selection;
        let f = s.edit.main_counter;
        match self {
            SelectionField::Start => s.format_position(sel.start, f),
            SelectionField::End => s.format_position(sel.end, f),
            SelectionField::Length => format_length(sel.start, sel.len(), f, s.sample_rate, &s.tempo, s.frame_rate),
        }
    }

    /// The selection (start, end) after `text` is entered in `format`, or `None` when the text
    /// is no position (or length) in that format. A start typed past the end moves the end to it,
    /// and an end typed before the start moves the start to it, so the selection becomes a point.
    fn entered(self, s: &Session, text: &str, format: TimeFormat) -> Option<(Samples, Samples)> {
        let sel = s.edit.selection;
        match self {
            SelectionField::Start => s.parse_position(text, format).ok().map(|a| a.max(0)).map(|a| (a, sel.end.max(a))),
            SelectionField::End => s.parse_position(text, format).ok().map(|b| b.max(0)).map(|b| (sel.start.min(b), b)),
            SelectionField::Length => {
                crate::dialogs::typed_length(s, text, format, sel.start, false).map(|l| (sel.start, sel.start.saturating_add(l)))
            }
        }
    }
}

/// An entry field in the Transport window: shows `shown`, selects all of it when clicked, and
/// hands the typed text, and the main counter format the entry began in, to `enter` on Enter or
/// when the field is left with the text changed. Escape puts the old value back.
fn entry_field(app: &mut SoundApp, ui: &mut Ui, id: egui::Id, name: &str, shown: String, enter: impl FnOnce(&mut SoundApp, &str, TimeFormat)) {
    let draft = id.with("draft");
    let format = app.engine.session().edit.main_counter;
    let entry: RollDraft = ui.ctx().memory(|m| m.data.get_temp(draft)).unwrap_or_else(|| RollDraft { text: shown.clone(), format, shown });
    let mut text = entry.text.clone();
    let mut out = egui::TextEdit::singleline(&mut text).id(id).font(mono(11.0)).desired_width(96.0).show(ui);
    let resp = crate::widgets::named_text_field(out.response.response.clone(), name);
    if resp.gained_focus() {
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
        out.state.cursor.set_char_range(Some(all));
        out.state.store(ui.ctx(), id);
    }
    if resp.lost_focus() {
        ui.ctx().memory_mut(|m| m.data.remove::<RollDraft>(draft));
        let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if !escaped && text.trim() != entry.shown {
            enter(app, text.trim(), entry.format);
        }
    } else if ui.memory(|m| m.has_focus(id)) {
        ui.ctx().memory_mut(|m| m.data.insert_temp(draft, RollDraft { text, ..entry }));
    } else {
        ui.ctx().memory_mut(|m| m.data.remove::<RollDraft>(draft));
    }
}

/// The Transport window's Start, End or Length field: typing sets the edit selection, in the main
/// counter's format. Text that is no position (or length) changes nothing and says so.
fn selection_field(app: &mut SoundApp, ui: &mut Ui, field: SelectionField) {
    let shown = field.text(app.engine.session());
    let id = egui::Id::unique(("transport_selection_field", field.label()));
    entry_field(app, ui, id, crate::localization::text(field.label()), shown, |app, text, format| {
        match field.entered(app.engine.session(), text, format) {
            Some((start, end)) => {
                let _ = app.run("edit.select", json!({"start": start, "end": end}));
            }
            None => {
                app.ui.status = crate::localized_format!(
                    "“{text}” is not a position in {format}",
                    text = text,
                    format = crate::localization::text(format.label())
                );
            }
        }
    });
}

/// The Transport window's Fade-in button: lit while the transport fade-in is on.
fn fade_in_toggle(app: &mut SoundApp, ui: &mut Ui) {
    let on = app.engine.session().edit.flags.contains(soundcraft_mix::TRANSPORT_FADE_IN_FLAG);
    let resp = ui
        .selectable_label(on, crate::localization::text("Fade-in"))
        .on_hover_text(crate::localization::text("Fades clip playback in from silence when the transport starts; recorded input is not faded"));
    if resp.clicked() {
        let _ = app.run("options.transport_fade_in", json!({"value": !on}));
    }
}

/// The Transport window's fade-in length, in seconds from 0 to 4.
fn fade_in_field(app: &mut SoundApp, ui: &mut Ui) {
    let shown = crate::localized_format!("{seconds:.3} s", seconds = soundcraft_mix::transport_fade_in_seconds(app.engine.session()));
    let id = egui::Id::unique("transport_fade_in_field");
    entry_field(app, ui, id, crate::localization::text("Fade-in length"), shown, |app, text, _| {
        let seconds = text.trim_end_matches('s').trim().replace(',', ".").parse::<f64>().ok();
        match seconds.filter(|v| v.is_finite() && (0.0..=soundcraft_mix::TRANSPORT_FADE_IN_MAX_SECONDS).contains(v)) {
            Some(seconds) => {
                let _ = app.run("options.transport_fade_in", json!({"seconds": seconds}));
            }
            None => {
                app.ui.status = crate::localized_format!("“{text}” is not a fade-in length from 0 to 4 seconds", text = text);
            }
        }
    });
}

/// Which length a Transport roll field sets.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Roll {
    Pre,
    Post,
}

impl Roll {
    fn label(self) -> &'static str {
        match self {
            Roll::Pre => "Pre-roll",
            Roll::Post => "Post-roll",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Roll::Pre => "options.pre_roll",
            Roll::Post => "options.post_roll",
        }
    }

    fn field_id(self) -> egui::Id {
        egui::Id::unique(("transport_roll_field", self.label()))
    }

    /// The length, and where it is measured from: back from the selection start for pre-roll,
    /// forward from the selection end for post-roll.
    fn length_and_anchor(self, s: &Session) -> (Samples, Samples) {
        match self {
            Roll::Pre => (s.edit.pre_roll, s.edit.selection.start),
            Roll::Post => (s.edit.post_roll, s.edit.selection.end),
        }
    }
}

/// A roll length as the Transport window shows it: a duration in the main counter format, like
/// the selection Length (Pro Tools shows "Pre-roll enabled for 2 beats" in Bars|Beats). A pre-roll
/// reaching back past zero is measured from zero, as `typed_length` reads it.
fn roll_text(s: &Session, roll: Roll) -> String {
    let (len, anchor) = roll.length_and_anchor(s);
    let start = if roll == Roll::Pre { anchor.saturating_sub(len).max(0) } else { anchor };
    format_length(start, len, s.edit.main_counter, s.sample_rate, &s.tempo, s.frame_rate)
}

/// The Transport window's Pre-roll or Post-roll field. Clicking it selects the whole value; the
/// typed length is entered with Enter or by leaving the field, and `/` enters the pre-roll and moves
/// on to the post-roll (Pro Tools Reference Guide, "Setting Pre- and Post-Roll in the Transport
/// Window"); `/` with nothing typed keeps the value and only moves on. Escape puts the old value back. Text that is no length in the main counter format
/// changes nothing and says so in the status line. Typed text is read in the format the field
/// showed when the entry began, even if the main counter changes before it is entered, and text
/// left as it was then enters nothing.
fn roll_field(app: &mut SoundApp, ui: &mut Ui, roll: Roll) {
    let shown = roll_text(app.engine.session(), roll);
    let id = roll.field_id();
    let draft = id.with("draft");
    // `/` in the pre-roll moves on to the post-roll from the next pass, so the typing that the
    // pre-roll field took in this pass (the `/` itself) does not reach the post-roll field too.
    let handoff = Roll::Post.field_id().with("from_pre_roll");
    let pass = ui.ctx().cumulative_pass_nr();
    if roll == Roll::Post && ui.ctx().memory(|m| m.data.get_temp::<u64>(handoff)).is_some_and(|set_in| set_in < pass) {
        ui.ctx().memory_mut(|m| m.data.remove::<u64>(handoff));
        ui.memory_mut(|m| m.request_focus(id));
    }
    let format = app.engine.session().edit.main_counter;
    let entry: RollDraft = ui.ctx().memory(|m| m.data.get_temp(draft)).unwrap_or_else(|| RollDraft { text: shown.clone(), format, shown });
    let mut text = entry.text.clone();
    let mut out = egui::TextEdit::singleline(&mut text).id(id).font(mono(11.0)).desired_width(96.0).show(ui);
    let resp = crate::widgets::named_text_field(out.response.response.clone(), crate::localization::text(roll.label()));
    if resp.gained_focus() {
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
        out.state.cursor.set_char_range(Some(all));
        out.state.store(ui.ctx(), id);
    }
    let slash = text.contains('/');
    text.retain(|c| c != '/');
    let escaped = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
    if slash || (resp.lost_focus() && !escaped) {
        ui.ctx().memory_mut(|m| m.data.remove::<RollDraft>(draft));
        // `/` with nothing typed only moves on, as it moves between counter fields in Pro Tools.
        let nothing_typed = slash && text.trim().is_empty();
        if text.trim() != entry.shown && !nothing_typed {
            enter_roll(app, roll, &text, entry.format);
        }
        if slash {
            resp.surrender_focus();
            if roll == Roll::Pre {
                ui.ctx().memory_mut(|m| m.data.insert_temp(handoff, pass));
            }
        }
    } else if ui.memory(|m| m.has_focus(id)) {
        // Memory's focus, not `resp.has_focus()`, which is also false while the OS window is
        // in the background: switching apps mid-entry keeps the typed text.
        ui.ctx().memory_mut(|m| m.data.insert_temp(draft, RollDraft { text, ..entry }));
    } else {
        ui.ctx().memory_mut(|m| m.data.remove::<RollDraft>(draft));
    }
}

/// A roll field's entry in progress: the text so far, and the main counter format and value the
/// field showed when the entry began.
#[derive(Clone)]
struct RollDraft {
    text: String,
    format: TimeFormat,
    shown: String,
}

/// Sets `roll` to the length typed as `text` in `format`.
fn enter_roll(app: &mut SoundApp, roll: Roll, text: &str, format: TimeFormat) {
    let length = {
        let s = app.engine.session();
        let (_, anchor) = roll.length_and_anchor(s);
        crate::dialogs::typed_length(s, text.trim(), format, anchor, roll == Roll::Pre)
    };
    match length {
        Some(length) => {
            let _ = app.run(roll.command(), json!({"length": length}));
        }
        None => {
            app.ui.status = crate::localized_format!(
                "“{text}” is not a length in {format}",
                text = text.trim(),
                format = crate::localization::text(format.label())
            );
        }
    }
}

pub(super) fn big_counter(app: &mut SoundApp, ctx: &egui::Context) {
    let mut open = app.ui.show_big_counter;
    if !open {
        return;
    }
    egui::Window::new(crate::localization::text("Big Counter"))
        .id(egui::Id::unique("Big Counter"))
        .open(&mut open)
        .default_size(vec2(520.0, 110.0))
        .show(ctx, |ui| {
            let s = app.engine.session();
            let txt = s.format_position(app.position(), s.edit.main_counter);
            let r = ui.available_rect_before_wrap();
            let t = Tokens::current();
            ui.painter().rect_filled(r, 4.0, t.big_counter_bg);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, txt, mono((r.height() * 0.6).clamp(20.0, 120.0)), t.counter_text);
        });
    app.ui.show_big_counter = open;
}
