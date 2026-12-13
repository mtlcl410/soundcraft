use super::{Align2, Rect, Sense, SoundApp, Tokens, json, mono, pos2, vec2};

pub(super) fn transport_window(app: &mut SoundApp, ctx: &egui::Context) {
    let mut open = app.ui.show_transport;
    if !open {
        return;
    }
    let t = Tokens::current();
    egui::Window::new(crate::localization::text("Transport"))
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
            });
            let s = app.engine.session();
            let fmt = |x: i64| s.format_position(x, s.edit.main_counter);
            if flags.contains("view.transport.counters") || expanded || flags.is_empty() {
                ui.label(egui::RichText::new(fmt(app.position())).font(mono(20.0)).color(t.counter_text));
            }
            if expanded {
                let e = s.edit.clone();
                egui::Grid::new("tx_exp").num_columns(4).show(ui, |ui| {
                    ui.label(crate::localization::text("Start"));
                    ui.label(egui::RichText::new(fmt(e.selection.start)).font(mono(11.0)));
                    ui.label(crate::localization::text("Pre-roll"));
                    ui.label(
                        egui::RichText::new(crate::localized_format!("{seconds:.2} s", seconds = s.sample_rate.seconds(e.pre_roll))).font(mono(11.0)),
                    );
                    ui.end_row();
                    ui.label(crate::localization::text("End"));
                    ui.label(egui::RichText::new(fmt(e.selection.end)).font(mono(11.0)));
                    ui.label(crate::localization::text("Post-roll"));
                    ui.label(
                        egui::RichText::new(crate::localized_format!("{seconds:.2} s", seconds = s.sample_rate.seconds(e.post_roll)))
                            .font(mono(11.0)),
                    );
                    ui.end_row();
                });
            }
            if flags.contains("view.transport.midi_controls") || expanded {
                let (click, countoff, merge, loop_rec, prepost, conductor) = {
                    let s = app.engine.session();
                    let e = &s.edit;
                    (e.click, e.countoff, e.midi_merge, e.loop_record, e.pre_post_roll, soundcraft_mix::conductor(s))
                };
                ui.horizontal(|ui| {
                    for (label, on, cmd) in [
                        ("Click", click, "options.click"),
                        ("Count Off", countoff, "options.countoff"),
                        ("MIDI Merge", merge, "options.midi_merge"),
                        ("Loop Rec", loop_rec, "options.loop_record"),
                        ("Pre/Post", prepost, "options.pre_post_roll"),
                    ] {
                        if ui.selectable_label(on, crate::localization::text(label)).clicked() {
                            let _ = app.run(cmd, json!({}));
                        }
                    }
                    // Lit: playback follows the tempo map. Unlit: the manual tempo.
                    let resp = ui.selectable_label(conductor, crate::localization::text("Conductor")).on_hover_text(crate::localization::text(
                        "Lit: playback follows the tempo ruler. Unlit: Manual Tempo, set in the tempo field",
                    ));
                    if resp.clicked() {
                        let _ = app.run("options.conductor", json!({}));
                    }
                });
                let (bpm, m) = {
                    let s = app.engine.session();
                    let tick = s.tempo.samples_to_ticks(app.position(), s.sample_rate);
                    (crate::toolbar::shown_tempo(s, tick), s.tempo.meter_at_tick(tick))
                };
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("♩ =").font(mono(12.0)).color(t.counter_text));
                    let mut value = bpm;
                    let command = ui.input(|i| i.modifiers.command);
                    let resp = ui.add(crate::toolbar::tempo_drag(&mut value, command).custom_formatter(|v, _| format!("{v:.2}")));
                    let resp = crate::widgets::named_text_field(resp, crate::localization::text("Tempo (BPM)"));
                    if resp.changed() {
                        crate::toolbar::set_shown_tempo(app, value);
                    }
                    if resp.drag_stopped() || resp.lost_focus() {
                        app.engine.end_merge();
                    }
                    resp.on_hover_text(crate::localization::text("Drag to change the tempo (Shift: fine steps), or click to type it"));
                    ui.label(egui::RichText::new(format!("{}/{}", m.numerator, m.denominator)).font(mono(12.0)).color(t.counter_text));
                });
            }
        });
    app.ui.show_transport = open;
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
