//! Session Setup's timecode rows on the shared setup form (`setup_forms`): Session Start with the
//! received timecode, External Timecode Offset, Freewheel, and how clips move when the start
//! changes. Timecode Rate and Bit Depth are the form's other rows.
use super::Dialog;
use craft_ui::patterns::form_dialogs::{CustomContext, DialogFields, FieldValue, Param, ParamKind};
use serde_json::{Value, json};
use soundcraft_engine::Engine;
use soundcraft_model::BitDepthSetting;
use soundcraft_time::TimeFormat;

/// The field the form keeps the last received timecode in: written each pass from the MIDI Time
/// Code reader (`setup_forms::show`), read by the Session Start rows.
pub(super) const RECEIVED: &str = "received";
/// The field that holds a rate warning of the received code.
pub(super) const WARNING: &str = "received_warning";
const START: &str = "start";
const START_WAS: &str = "start_was";

/// The timecode values of an open Session Setup, and what they were when it opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Timecode {
    pub start: String,
    start_was: String,
    pub external: String,
    external_was: String,
    pub freewheel: String,
    pub freewheel_frames: u8,
    /// `relative` (clips keep their distance from the start) or `timecode`.
    pub keep: String,
}

/// Session Setup for the session `engine` holds.
pub(super) fn open(engine: &Engine) -> Dialog {
    let session = engine.session();
    let start = session.format_position(0, TimeFormat::Timecode);
    let external = super::external_offset_label(session);
    let bit_depth = match session.bit_depth {
        BitDepthSetting::Int16 => "16",
        BitDepthSetting::Int24 => "24",
        BitDepthSetting::Float32 => "32f",
    };
    Dialog::Session {
        frame_rate: session.frame_rate.label().into(),
        bit_depth: bit_depth.into(),
        timecode: Timecode {
            start_was: start.clone(),
            start,
            external_was: external.clone(),
            external,
            freewheel: engine.mtc_freewheel_mode().into(),
            freewheel_frames: engine.mtc_freewheel_frames(),
            keep: "relative".into(),
        },
    }
}

/// The timecode rows, before Timecode Rate and Bit Depth.
pub(super) fn params(t: &Timecode) -> Vec<Param> {
    let text = |s: &str| crate::localization::text(s).to_owned();
    let options = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, l)| ((*k).to_owned(), text(l).into())).collect();
    let freewheel = options(&[("none", "None"), ("frames", "Frames"), ("jam_sync", "Jam Sync")]);
    let keep = options(&[("relative", "Keep clips' distance from the session start"), ("timecode", "Keep clips at their timecode")]);
    vec![
        Param::custom(START, text("Session Start"), start_row)
            .companions([START_WAS, RECEIVED, WARNING])
            .opens_with(FieldValue::Text(t.start.clone())),
        Param::custom("use_received", text("Received timecode"), received_row).companions([START, RECEIVED, WARNING]),
        Param::new("external", text("External Timecode Offset"), ParamKind::text(t.external.clone())),
        Param::new("freewheel", text("Freewheel"), ParamKind::radio(freewheel, Some(t.freewheel.clone()))),
        Param::new("freewheel_frames", text("Freewheel (frames)"), ParamKind::int(Some(4), Some(40), i64::from(t.freewheel_frames)))
            .enabled_when("freewheel", "frames"),
        Param::new("keep", text("When changing the session start"), ParamKind::radio(keep, Some(t.keep.clone())))
            .enabled_when_differs(START, START_WAS),
    ]
}

/// The Session Start field. **=** in it takes the received timecode.
fn start_row(ui: &mut egui::Ui, fields: &mut DialogFields, _: &mut CustomContext) -> egui::Response {
    let mut start = fields.text(START).unwrap_or_default().to_owned();
    let id = ui.make_persistent_id("session_start_field");
    let received = fields.text(RECEIVED).filter(|r| !r.is_empty()).map(str::to_owned);
    let capture = ui.memory(|m| m.has_focus(id))
        && ui.input_mut(|input| {
            let pressed = input.consume_key(egui::Modifiers::NONE, egui::Key::Equals);
            if pressed {
                input.events.retain(|event| !matches!(event, egui::Event::Text(t) if t == "="));
            }
            pressed
        });
    let response =
        crate::widgets::named_text_field(ui.add(egui::TextEdit::singleline(&mut start).id(id)), crate::localization::text("Session Start"));
    if capture && let Some(label) = received {
        start = label;
    }
    fields.set(START, FieldValue::Text(start));
    response
}

/// The last received timecode, any rate warning, and a button that copies it to Session Start.
fn received_row(ui: &mut egui::Ui, fields: &mut DialogFields, _: &mut CustomContext) -> egui::Response {
    let received = fields.text(RECEIVED).filter(|r| !r.is_empty()).map(str::to_owned);
    let warning = fields.text(WARNING).filter(|w| !w.is_empty()).map(str::to_owned);
    ui.horizontal(|ui| {
        ui.monospace(received.as_deref().unwrap_or(crate::localization::text("No timecode received")));
        if let Some(warning) = warning {
            ui.label(warning);
        }
        let button = ui.add_enabled(received.is_some(), egui::Button::new(crate::localization::text("Use received position")));
        if button.clicked()
            && let Some(label) = received
        {
            fields.set(START, FieldValue::Text(label));
        }
        button
    })
    .inner
}

/// The form's fields for the timecode rows.
pub(super) fn fields(t: &Timecode) -> Vec<(&'static str, FieldValue)> {
    vec![
        (START, FieldValue::Text(t.start.clone())),
        (START_WAS, FieldValue::Text(t.start_was.clone())),
        (RECEIVED, FieldValue::Text(String::new())),
        (WARNING, FieldValue::Text(String::new())),
        ("external", FieldValue::Text(t.external.clone())),
        ("freewheel", FieldValue::Text(t.freewheel.clone())),
        ("freewheel_frames", FieldValue::Int(i64::from(t.freewheel_frames))),
        ("keep", FieldValue::Text(t.keep.clone())),
    ]
}

/// Copies the form's edited fields back.
pub(super) fn store(t: &mut Timecode, fields: &DialogFields) {
    for (into, key) in [(&mut t.start, START), (&mut t.external, "external"), (&mut t.freewheel, "freewheel"), (&mut t.keep, "keep")] {
        if let Some(s) = fields.text(key) {
            s.clone_into(into);
        }
    }
    if let Some(n) = fields.int("freewheel_frames").and_then(|n| u8::try_from(n).ok()) {
        t.freewheel_frames = n;
    }
}

/// The parameters of `setup.session` beside the rate and bit depth. The start and the offset go
/// only when they changed: a sub-frame offset cannot be round-tripped through its label.
pub(super) fn action(t: &Timecode, params: &mut Value) {
    params["freewheel"] = json!(t.freewheel);
    params["freewheel_frames"] = json!(t.freewheel_frames);
    if t.start != t.start_was {
        params["start_timecode"] = json!(t.start);
        params["keep"] = json!(t.keep);
    }
    if t.external != t.external_was {
        params["external_offset_timecode"] = json!(t.external);
    }
}
