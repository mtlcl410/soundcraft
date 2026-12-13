//! Outside Shuffle, trimming a clip's edge over its neighbour shortens the neighbour.

use serde_json::json;
use soundcraft_engine::Engine;
use soundcraft_model::{Clip, ClipId, Source, SourceId, TrackId};

/// Clips A 0..4000, B 4000..6000 and C 6000..10000 on one track, each playing a 20000-frame file at
/// its own timeline position, so any trim stays inside the file.
fn abc(mode: &str) -> (Engine, TrackId, [ClipId; 3]) {
    let mut e = Engine::default();
    let t = TrackId(e.execute("track.new", &json!({"count": 1})).unwrap()["tracks"][0].as_u64().unwrap());
    let s = e.session_mut();
    s.sources.push(Source {
        id: SourceId(9),
        name: "src".into(),
        path: "src.wav".into(),
        channels: 1,
        frames: 20_000,
        sample_rate: 48_000,
        format: soundcraft_model::FileFormat::Wav,
        media_identity: None,
        original_media_identity: None,
        reference: Default::default(),
        time_reference: 0,
        unsaved: false,
    });
    let ids = [s.new_clip_id(), s.new_clip_id(), s.new_clip_id()];
    s.track_mut(t).and_then(|t| t.playlist_mut()).unwrap().clips = vec![
        Clip::audio(ids[0], "a", SourceId(9), 0, 0, 4000),
        Clip::audio(ids[1], "b", SourceId(9), 4000, 4000, 2000),
        Clip::audio(ids[2], "c", SourceId(9), 6000, 6000, 4000),
    ];
    e.execute("edit.mode", &json!({"mode": mode})).unwrap();
    (e, t, ids)
}

fn clip(e: &Engine, id: ClipId) -> Option<Clip> {
    e.session().find_clip(id).map(|(_, c)| c.clone())
}

/// No two clips on the track overlap.
fn no_overlap(e: &Engine, t: TrackId) {
    let clips = e.session().track(t).unwrap().clips();
    for w in clips.windows(2) {
        assert!(w[0].end() <= w[1].start, "{:?} overlaps {:?}", w[0].range(), w[1].range());
    }
}

/// Where a clip plays its file: the file sample heard at each timeline sample stays the same.
fn file_at(c: &Clip, at: i64) -> i64 {
    c.source_offset() + (at - c.start)
}

#[test]
fn a_slip_trim_over_the_next_clip_shortens_it() {
    let (mut e, t, [_, b, c]) = abc("slip");
    let old_c = clip(&e, c).unwrap();
    e.execute("edit.trim_clip", &json!({"clip": b.0, "end": 8000})).unwrap();
    let (b2, c2) = (clip(&e, b).unwrap(), clip(&e, c).unwrap());
    assert!(b2.end() > old_c.start, "B's end went past C's old start");
    assert_eq!(c2.start, b2.end(), "C now starts where B ends");
    assert_eq!(c2.end(), old_c.end(), "C keeps its end");
    assert_eq!(file_at(&c2, c2.start), file_at(&old_c, c2.start), "C keeps its audio in place");
    no_overlap(&e, t);
    // One undo step puts both back.
    e.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(clip(&e, c), Some(old_c));
    assert_eq!(clip(&e, b).unwrap().end(), 6000);
}

#[test]
fn a_slip_trim_over_the_previous_clip_shortens_it() {
    let (mut e, t, [a, b, _]) = abc("slip");
    let old_a = clip(&e, a).unwrap();
    e.execute("edit.trim_clip", &json!({"clip": b.0, "start": 2000})).unwrap();
    let (a2, b2) = (clip(&e, a).unwrap(), clip(&e, b).unwrap());
    assert!(b2.start < old_a.end(), "B's start went past A's old end");
    assert_eq!(a2.end(), b2.start, "A now ends where B starts");
    assert_eq!(a2.start, old_a.start);
    no_overlap(&e, t);
}

#[test]
fn a_slip_trim_that_covers_a_clip_whole_removes_it() {
    let (mut e, t, [_, b, c]) = abc("grid");
    e.execute("edit.trim_clip", &json!({"clip": b.0, "end": 12_000})).unwrap();
    assert!(clip(&e, b).unwrap().end() >= 10_000);
    assert_eq!(clip(&e, c), None, "C was under B's new extent and is gone");
    no_overlap(&e, t);
}

#[test]
fn a_locked_neighbour_still_stops_a_slip_trim() {
    for lock in ["time", "edit"] {
        let (mut e, _, [_, b, c]) = abc("slip");
        let cl = e.session_mut().find_clip_mut(c).unwrap();
        if lock == "time" {
            cl.time_locked = true;
        } else {
            cl.edit_locked = true;
        }
        let old_c = clip(&e, c).unwrap();
        e.execute("edit.trim_clip", &json!({"clip": b.0, "end": 8000})).unwrap();
        assert!(clip(&e, b).unwrap().end() <= old_c.start, "{lock}-locked C stops B's end");
        assert_eq!(clip(&e, c), Some(old_c), "{lock}-locked C is untouched");
    }
}

/// In Shuffle, trimming B's end shorter moves C left by the same amount.
#[test]
fn a_shuffle_trim_moves_the_next_clip_by_the_change() {
    let (mut e, _, [_, b, c]) = abc("shuffle");
    let old_c = clip(&e, c).unwrap();
    e.execute("edit.trim_clip", &json!({"clip": b.0, "end": 5000})).unwrap();
    let b2 = clip(&e, b).unwrap();
    assert_eq!(clip(&e, c).unwrap().start, old_c.start - (6000 - b2.end()));
}
