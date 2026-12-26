//! Window › Video (the picture at the playhead, sized to the movie's aspect, optional timecode
//! burn-in) and Window › Video Universe (the whole Video track as a strip; click to locate).

use crate::SoundApp;
use crate::theme::{mono, regular};
use crate::video_track::{MovieKey, movie_secs, online, picture_at};
use egui::{Align2, Color32, Rect, Sense, pos2, vec2};
use serde_json::json;
use soundcraft_model::{ClipContent, TrackKind};
use soundcraft_time::TimeFormat;

pub fn show(app: &mut SoundApp, ctx: &egui::Context) {
    if app.ui.show_video {
        video(app, ctx);
    }
    if app.ui.show_video_universe {
        universe(app, ctx);
    }
}

fn video_status_text(app: &SoundApp, pic: Option<&(MovieKey, Result<String, String>, f64, f64)>) -> String {
    match pic {
        Some((_, Err(why), ..)) => why.clone(),
        Some((k, ..)) => match app.video.info(*k) {
            Some(Ok(i)) => format!("{}x{}  {:.3} fps  {}", i.width, i.height, i.frame_rate, i.codec_detail),
            Some(Err(e)) => e.clone(),
            None => "opening…".into(),
        },
        None => String::new(),
    }
}

/// Draws the picture or the message over it, the message inside `area` (see [`message_area`]).
/// Returns the message, if there is one, and whether all of it fits there.
fn draw_video_surface(
    app: &SoundApp,
    painter: &egui::Painter,
    img: Rect,
    area: Rect,
    pic: Option<&(MovieKey, Result<String, String>, f64, f64)>,
    on: bool,
) -> Option<(String, bool)> {
    let msg = if !on {
        Some(crate::localization::text("Video Track Offline").to_string())
    } else {
        match pic {
            None => None,
            Some((_, Err(why), ..)) => Some(crate::localization::text(why).to_string()),
            Some((k, ..)) => match (app.video.current(*k), app.video.current_error(*k)) {
                (Some(tex), _) => {
                    painter.image(tex.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    None
                }
                (None, Some(e)) => Some(crate::localization::text(e).to_string()),
                (None, None) => match app.video.info(*k) {
                    Some(Err(e)) => Some(crate::localization::text(e).to_string()),
                    _ => None,
                },
            },
        }
    };
    let m = msg?;
    let text = message_galley(painter, m.clone(), img);
    let fits = message_fits(&text, area);
    let at = message_pos(text.size(), img, area);
    painter.with_clip_rect(area.intersect(painter.clip_rect())).galley(at, text, Color32::from_gray(170));
    Some((m, fits))
}

/// The part of the picture a message may use: all of it, or what is above the burn-in's box.
fn message_area(img: Rect, burn_in: Option<Rect>) -> Rect {
    let bottom = burn_in.map_or(img.max.y, |b| b.min.y.clamp(img.min.y, img.max.y));
    Rect::from_min_max(img.min, pos2(img.max.x, bottom))
}

/// Whether a laid-out message lies inside the area it may use.
fn message_fits(text: &egui::Galley, area: Rect) -> bool {
    text.size().x <= area.width() && text.size().y <= area.height()
}

/// Where a message goes: centred on the picture, moved up as far as it takes to stay in `area`.
/// One too tall for the area starts at its top, so its beginning shows.
fn message_pos(size: egui::Vec2, img: Rect, area: Rect) -> egui::Pos2 {
    let top = (img.center().y - size.y / 2.0).min(area.max.y - size.y).max(area.min.y);
    pos2(img.center().x - size.x / 2.0, top)
}

/// Gives the painted message to assistive technology as a widget over the picture area `r`. One
/// that does not fit also takes keyboard focus, and shows in full in a tooltip on hover or focus.
fn expose_message(ui: &egui::Ui, r: Rect, message: String, fits: bool) {
    let sense = if fits { Sense::hover() } else { Sense::focusable_noninteractive() };
    // Not the area's own widget: allocating that one for hover only would drop its focus each pass.
    let picture = ui.interact(r, ui.scope_id().with("video_message"), sense);
    picture.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &message));
    if fits {
        return;
    }
    if picture.has_focus() {
        egui::Tooltip::for_widget(&picture).show(|ui| ui.label(message));
    } else {
        picture.on_hover_ui(|ui| {
            ui.label(message);
        });
    }
}

/// The timecode burned into the foot of the picture: its text, where that goes and the box behind it.
fn timecode_burn_in(painter: &egui::Painter, timecode: String, img: Rect) -> (std::sync::Arc<egui::Galley>, egui::Pos2, Rect) {
    let size = (img.height() / 12.0).clamp(10.0, 36.0);
    let galley = painter.layout_no_wrap(timecode, mono(size), Color32::WHITE);
    let at = pos2(img.center().x - galley.size().x / 2.0, img.max.y - galley.size().y - size * 0.6);
    let backing = Rect::from_min_size(at, galley.size()).expand2(vec2(6.0, 2.0));
    (galley, at, backing)
}

/// A message over the picture (offline, unsupported, an error), wrapped to the picture's width so
/// a long reason stays readable in a small window (#1756).
fn message_galley(painter: &egui::Painter, message: String, img: Rect) -> std::sync::Arc<egui::Galley> {
    painter.layout(message, regular(12.0), Color32::from_gray(170), (img.width() - 16.0).max(32.0))
}

fn video(app: &mut SoundApp, ctx: &egui::Context) {
    app.video.poll(ctx);
    let pos = app.position();
    let s = app.engine.session_arc();
    let pic = picture_at(&s, pos);
    let on = online(&s);
    if on && let Some((key, Ok(path), secs, fps)) = &pic {
        app.video.request_frame(ctx, *key, path, *secs, *fps);
    }
    let aspect = pic
        .as_ref()
        .and_then(|(k, ..)| app.video.info(*k).and_then(|i| i.as_ref().ok()).map(|i| i.display_aspect() as f32))
        .or_else(|| first_movie_aspect(&s))
        .unwrap_or(16.0 / 9.0)
        .clamp(0.2, 5.0);
    let mut open = true;
    let mut burn = app.ui.video_burn_in;
    egui::Window::new(crate::localization::text("Video"))
        .id(egui::Id::unique("Video"))
        .open(&mut open)
        .default_size(vec2(480.0, 480.0 / aspect + 28.0))
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                crate::widgets::checkbox(ui, &mut burn, crate::localization::text("Timecode burn-in"));
                let text = video_status_text(app, pic.as_ref());
                ui.label(egui::RichText::new(text).font(regular(10.5)).color(Color32::from_gray(150)));
            });
            let avail = ui.available_rect_before_wrap();
            let (r, _) = ui.allocate_exact_size(avail.size().max(vec2(64.0, 36.0)), Sense::hover());
            let painter = ui.painter_at(r);
            painter.rect_filled(r, 0.0, Color32::BLACK);
            // Fit the picture inside the area, keeping its aspect.
            let (mut w, mut h) = (r.width(), r.width() / aspect);
            if h > r.height() {
                h = r.height();
                w = h * aspect;
            }
            let img = Rect::from_center_size(r.center(), vec2(w, h));
            // Laid out before the message, which has to stay clear of it.
            let burn_in = burn.then(|| timecode_burn_in(&painter, s.format_position(pos, TimeFormat::Timecode), img));
            let area = message_area(img, burn_in.as_ref().map(|(_, _, backing)| *backing));
            // The picture area carries the message whatever the status row holds (it is empty with
            // no clip at the playhead).
            if let Some((message, fits)) = draw_video_surface(app, &painter, img, area, pic.as_ref(), on) {
                expose_message(ui, r, message, fits);
            }
            if let Some((galley, at, backing)) = burn_in {
                painter.rect_filled(backing, 2.0, Color32::from_black_alpha(200));
                painter.galley(at, galley, Color32::WHITE);
            }
        });
    app.ui.video_burn_in = burn;
    if !open {
        app.ui.show_video = false;
    }
}

/// Timeline position of strip coordinate `x` (the strip spans `left`..`left + width` and samples
/// 0..`end`), clamped to the start of the clip being drawn.
fn strip_position(x: f32, left: f32, width: f32, end: i64, clip_start: i64) -> i64 {
    (((x - left) / width * end as f32) as i64).max(clip_start)
}

fn first_movie_aspect(s: &soundcraft_model::Session) -> Option<f32> {
    s.videos.first().map(|v| v.aspect() as f32)
}

/// Most thumbnails one clip draws in the Video Universe strip: 8 pt each, so more than the
/// widest strip holds.
const MAX_UNIVERSE_THUMBS: usize = 1 << 12;

/// Left edges of the thumbnails of a clip starting at `clip_x` (each `tw` wide) that lie in
/// `shown_min..shown_max`. The index and position are worked out in `f64`: an `f32` this far from
/// the origin (a clip starting a billion points left) cannot step by a thumbnail's width.
fn thumb_xs(clip_x: f32, shown_min: f32, shown_max: f32, tw: f32) -> impl Iterator<Item = f32> {
    let (origin, tw) = (f64::from(clip_x), f64::from(tw));
    // Nothing of the clip is in view when the shown span is empty (or inverted).
    let empty = shown_max <= shown_min;
    let first = ((f64::from(shown_min) - origin) / tw).floor().max(0.0);
    let count = if empty { 0 } else { ((f64::from(shown_max) - origin) / tw - first).ceil().max(0.0) as usize };
    (0..count.min(MAX_UNIVERSE_THUMBS)).map(move |i| (origin + (first + i as f64) * tw) as f32)
}

fn universe(app: &mut SoundApp, ctx: &egui::Context) {
    app.video.poll(ctx);
    let s = app.engine.session_arc();
    let pos = app.position();
    let mut open = true;
    let mut locate = None;
    egui::Window::new(crate::localization::text("Video Universe"))
        .id(egui::Id::unique("Video Universe"))
        .open(&mut open)
        .default_size(vec2(640.0, 90.0))
        .resizable(true)
        .show(ctx, |ui| {
            let avail = ui.available_rect_before_wrap();
            let (r, resp) = ui.allocate_exact_size(vec2(avail.width().max(120.0), 64.0), Sense::click_and_drag());
            let painter = ui.painter_at(r);
            painter.rect_filled(r, 0.0, Color32::from_rgb(14, 14, 15));
            let end = s.content_end().max(s.sample_rate.samples(10.0)).max(1);
            let x_at = |at: i64| r.min.x + r.width() * (at as f32 / end as f32);
            let on = online(&s);
            let Some(track) = s.tracks.iter().find(|t| t.kind == TrackKind::Video) else {
                painter.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    crate::localization::text("No Video track — File › Import › Video…"),
                    regular(11.0),
                    Color32::from_gray(150),
                );
                return;
            };
            let ppp = ctx.pixels_per_point();
            for c in track.clips() {
                let ClipContent::Video { source, offset } = c.content else { continue };
                let Some(v) = s.video(source) else { continue };
                let key = MovieKey::new(source, &v.path);
                let cr = Rect::from_min_max(pos2(x_at(c.start), r.min.y + 4.0), pos2(x_at(c.end()).max(x_at(c.start) + 2.0), r.max.y - 4.0));
                painter.rect_filled(cr, 0.0, Color32::from_rgb(30, 30, 34));
                if !on || v.offline.is_some() {
                    continue;
                }
                let tw = (cr.height() * v.aspect() as f32).max(8.0);
                let hpx = ((cr.height() * ppp / 16.0).ceil() * 16.0).clamp(16.0, 256.0) as u32;
                // Only the thumbnails inside the strip, counted rather than stepped: a clip starting
                // far left of it has an edge so large that adding a thumbnail's width wouldn't move it.
                let shown = cr.intersect(r);
                for x in thumb_xs(cr.min.x, shown.min.x, shown.max.x, tw) {
                    let secs = movie_secs(&s, c.start, offset, strip_position(x, r.min.x, r.width(), end, c.start)).max(0.0);
                    if let Some(tex) = app.video.thumb(ctx, key, &v.path, secs, hpx) {
                        let tr = Rect::from_min_size(pos2(x, cr.min.y), vec2(tw, cr.height()));
                        let vis = tr.intersect(cr);
                        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2((vis.width() / tw).clamp(0.0, 1.0), 1.0));
                        painter.image(tex.id(), vis, uv, Color32::WHITE);
                    }
                }
            }
            // The Edit window's visible range and the playhead.
            let spp = s.edit.zoom.samples_per_px.max(1e-6);
            let vs = s.edit.zoom.scroll.max(0);
            let ve = vs.saturating_add((spp * f64::from(ui.ctx().content_rect().width())) as i64);
            let view = Rect::from_min_max(pos2(x_at(vs), r.min.y + 1.0), pos2(x_at(ve).min(r.max.x), r.max.y - 1.0));
            painter.rect_stroke(view, 0.0, egui::Stroke::new(1.0, Color32::from_rgb(230, 200, 80)), egui::StrokeKind::Inside);
            let px = x_at(pos);
            painter.line_segment([pos2(px, r.min.y), pos2(px, r.max.y)], egui::Stroke::new(1.5, Color32::from_rgb(240, 240, 240)));
            if (resp.clicked() || resp.dragged())
                && let Some(p) = resp.interact_pointer_pos()
            {
                locate = Some((((p.x - r.min.x) / r.width()).clamp(0.0, 1.0) * end as f32) as i64);
            }
        });
    if let Some(at) = locate {
        let _ = app.run("transport.locate", json!({"at": at}));
        let _ = app.run("edit.select", json!({"start": at, "end": at}));
    }
    if !open {
        app.ui.show_video_universe = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{message_area, message_fits, message_galley, message_pos, strip_position, thumb_xs, timecode_burn_in};

    /// The unsupported-codec reason, as `craft-video` words it for HEVC, fits a narrow picture.
    #[test]
    fn a_long_message_wraps_to_the_picture_width() {
        let message = "unsupported: hevc pictures are not supported yet (H.264, ProRes and Motion JPEG are)".to_string();
        let img = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(240.0, 135.0));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            let text = message_galley(painter, message.clone(), img);
            assert!(text.size().x <= img.width(), "{} wider than {}", text.size().x, img.width());
            assert!(text.rows.len() > 1, "wrapped onto more than one line");
            assert_eq!(text.text(), message, "nothing is cut");
            assert!(message_fits(&text, img), "fits the 240 x 135 picture");
        });
        out.textures_delta.clear();
    }

    /// A short portrait window leaves a picture narrower than the minimum wrap width: the message
    /// does not fit, which is what makes the window offer it in full outside the picture.
    #[test]
    fn a_message_too_tall_for_a_short_portrait_picture_does_not_fit() {
        let message = "unsupported: hevc pictures are not supported yet (H.264, ProRes and Motion JPEG are)".to_string();
        let img = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(7.2, 36.0));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let text = message_galley(ui.painter(), message.clone(), img);
            assert!(!message_fits(&text, img), "{:?} fits {:?}", text.size(), img.size());
            assert_eq!(text.text(), message, "nothing is cut from the layout");
        });
        out.textures_delta.clear();
    }

    /// With burn-in on, a message stays above the timecode's box, and one with no room there is
    /// reported as not fitting even though the whole picture could hold it.
    #[test]
    fn a_wrapped_message_stays_clear_of_the_timecode() {
        let message = "unsupported: hevc pictures are not supported yet (H.264, ProRes and Motion JPEG are)".to_string();
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            for (width, height, room) in [(160.0, 80.0, false), (160.0, 96.0, true), (240.0, 135.0, true)] {
                let img = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(width, height));
                let (.., backing) = timecode_burn_in(painter, "00:00:00:00".into(), img);
                let area = message_area(img, Some(backing));
                let text = message_galley(painter, message.clone(), img);
                assert!(message_fits(&text, img), "the whole {width} x {height} picture holds it");
                assert_eq!(message_fits(&text, area), room, "{:?} in {area:?}", text.size());
                let at = message_pos(text.size(), img, area);
                assert!(at.y >= img.min.y, "its beginning is in the picture");
                if room {
                    assert!(at.y + text.size().y <= backing.min.y, "{at:?} {:?} runs under {backing:?}", text.size());
                }
            }
        });
        out.textures_delta.clear();
    }

    #[test]
    fn thumbnails_of_a_clip_far_left_of_the_strip_are_evenly_spaced() {
        // 2^30 points left of the strip with 8 pt thumbnails: f32 steps of `first + i` here are 16 apart
        let xs: Vec<f32> = thumb_xs(-1_073_741_824.0, 0.0, 80.0, 8.0).collect();
        assert_eq!(xs.len(), 10);
        assert!(xs.windows(2).all(|w| w[1] - w[0] == 8.0), "{xs:?}");
        assert_eq!(xs[0], 0.0);
        // a clip inside the strip starts at its own edge
        assert_eq!(thumb_xs(10.0, 10.0, 34.0, 8.0).collect::<Vec<_>>(), vec![10.0, 18.0, 26.0]);
        // a clip ending left of the strip (the shown span is empty or inverted) draws none
        assert_eq!(thumb_xs(-10.0, 0.0, -1.0, 8.0).count(), 0);
        assert_eq!(thumb_xs(-10.0, 0.0, 0.0, 8.0).count(), 0);
    }

    // A 1024 px strip over 1_024_000 samples: 1000 samples per point, exact in f32.
    const LEFT: f32 = 100.0;
    const WIDTH: f32 = 1024.0;
    const END: i64 = 1_024_000;

    #[test]
    fn strip_position_is_the_timeline_position_for_clips_after_zero() {
        // A clip at 48_000 has its left edge at x = 148.
        assert_eq!(strip_position(148.0, LEFT, WIDTH, END, 48_000), 48_000);
        assert_eq!(strip_position(248.0, LEFT, WIDTH, END, 48_000), 148_000);
        let s = soundcraft_model::Session::default();
        let at = strip_position(148.0, LEFT, WIDTH, END, 48_000);
        assert_eq!(crate::video_track::movie_secs(&s, 48_000, 0, at), 0.0, "the clip's left edge shows the movie's first picture");
    }

    #[test]
    fn strip_position_is_unchanged_for_clips_at_or_before_zero() {
        assert_eq!(strip_position(100.0, LEFT, WIDTH, END, 0), 0);
        assert_eq!(strip_position(200.0, LEFT, WIDTH, END, 0), 100_000);
        // A clip at -48_000 starts left of the strip; positions before it clamp to its start.
        assert_eq!(strip_position(0.0, LEFT, WIDTH, END, -48_000), -48_000);
        assert_eq!(strip_position(52.0, LEFT, WIDTH, END, -48_000), -48_000);
        assert_eq!(strip_position(200.0, LEFT, WIDTH, END, -48_000), 100_000);
    }
}
