//! A Video window message too long for the picture is reachable without a pointer.

use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use soundcraft_model::{ChannelFormat, Clip, SourceId, TrackKind, VideoSource};
use soundcraft_ui_egui::{Services, SoundApp, video_window};

/// The Video window over a movie that is offline for `why`, the playhead on its clip.
fn harness(why: &str) -> Harness<'static, SoundApp> {
    let mut engine = soundcraft_engine::Engine::default();
    let s = engine.session_mut();
    let track = s.add_track(TrackKind::Video, ChannelFormat::Mono, None);
    let movie = SourceId(s.alloc());
    s.videos.push(VideoSource {
        id: movie,
        name: "m.mov".into(),
        path: "/nonexistent/m.mov".into(),
        width: 64,
        height: 36,
        frame_rate: 24.0,
        duration: 2.0,
        codec: "hevc".into(),
        offline: Some(why.into()),
    });
    let clip = s.new_clip_id();
    soundcraft_engine::edit::place_clip(s, track, Clip::video(clip, "m", movie, 0, 0, 96_000));
    let mut app = SoundApp::new(engine, None, Services::default());
    app.ui.show_video = true;
    app.ui.video_burn_in = true;
    let mut h =
        Harness::builder().with_size(vec2(400.0, 200.0)).build_ui_state(|ui, app: &mut SoundApp| video_window::show(app, &ui.ctx().clone()), app);
    h.run_steps(5);
    h
}

#[test]
fn a_message_too_long_for_the_picture_shows_in_full_on_keyboard_focus() {
    let why = "pictures of this kind are not supported yet; ".repeat(12);
    let mut h = harness(&why);
    // The status row and the picture area; no tooltip yet.
    let before = h.query_all_by_label(&why).count();
    assert_eq!(before, 2);
    h.get_by_label("Timecode burn-in").focus();
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert!(h.query_all_by_label(&why).any(|n| n.accesskit_node().is_focused()), "Tab reaches the picture area");
    assert_eq!(h.query_all_by_label(&why).count(), before + 1, "and its tooltip shows the message");
}
