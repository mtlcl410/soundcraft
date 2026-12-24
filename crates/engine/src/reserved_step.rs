//! The "Record" undo step a take still in its punch tail holds from Stop on.
//!
//! After Stop a punch takes in input for a moment more (its tail) before the take is placed. Edits
//! made meanwhile, many of them straight on the engine (a drag, a fader, a panel), would otherwise
//! come before the take in the undo history. So the step is reserved at Stop: it sits where the
//! take happened, every later edit stacks above it, and nothing waits or holds the user's input.
//! When the take is placed, the reserved step becomes its "Record" step: undoing it removes the
//! whole take, and the snapshots of the edits above it get the take as well, so undoing one of
//! those leaves the take where it is.

use std::sync::Arc;

use soundcraft_model::{Session, Track};

use crate::{Engine, HistoryEntry};

impl Engine {
    /// Reserve the "Record" step of a take that is placed later ([`Self::fill_record_step`]). A
    /// gesture or automation pass going on carries on in a step of its own above it.
    pub fn reserve_record_step(&mut self) {
        // A copy of its own, so this step is told from the snapshot of the first edit above it,
        // which starts from the same document.
        let doc = Arc::new((*self.doc).clone());
        let options = crate::undo_options::Options::of(&self.doc.edit);
        self.undo.push(HistoryEntry {
            label: "Record".to_string(),
            doc: Arc::clone(&doc),
            before: options.clone(),
            after: options,
            gens: Arc::clone(&self.state_gens),
            height_boundaries: Vec::new(),
        });
        let excess = self.undo.len().saturating_sub(self.history_limit);
        self.undo.drain(..excess);
        self.redo.clear();
        self.merge_start = None;
        self.merge_key = None;
        self.reserved_record = Some(doc);
    }

    /// Whether a "Record" step is reserved and not filled yet.
    pub fn record_step_reserved(&self) -> bool {
        self.reserved_record.is_some()
    }

    /// Whether the newest undo step is the reserved one: Undo waits until the take fills it.
    pub(crate) fn reserved_on_top(&self) -> bool {
        self.reserved_record.as_ref().is_some_and(|doc| self.undo.last().is_some_and(|h| Arc::ptr_eq(&h.doc, doc)))
    }

    /// The number of undo steps, for [`Self::fill_record_step`].
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// The take was placed on the document `before` (the one in place when it was), pushing its
    /// own "Record" step from undo depth `depth` on if it placed anything. With a step reserved,
    /// that step moves down to the reserved place: the steps pushed on top go, and every snapshot
    /// above the reserved one gets what the take placed. A take that placed nothing gives its
    /// reserved step back.
    pub fn fill_record_step(&mut self, before: &Arc<Session>, depth: usize) {
        let Some(reserved) = self.reserved_record.take() else { return };
        let Some(at) = self.undo.iter().rposition(|h| Arc::ptr_eq(&h.doc, &reserved)) else {
            // Pushed out at the history limit: the take keeps the step it pushed on top.
            return;
        };
        // The steps the placement pushed on top.
        self.undo.truncate(depth.max(at + 1));
        self.merge_start = None;
        self.merge_key = None;
        if **before == *self.doc {
            self.undo.remove(at);
            return;
        }
        let placed = Arc::clone(&self.doc);
        for h in self.undo.iter_mut().skip(at + 1).chain(self.redo.iter_mut()) {
            h.doc = Arc::new(with_take(&h.doc, before, &placed));
        }
    }
}

/// `doc`, a snapshot of an edit made while the take was in its tail, with what placing the take
/// changed from `before` to `after`: the clips (and the playlists a loop take adds) on the tracks
/// it went to, its sources, and the ids it took. A track the edit took away gets nothing; on a
/// track the edit also changed, the take's clips are put in clip by clip, and a clip both changed
/// stays as the edit left it.
pub(crate) fn with_take(doc: &Session, before: &Session, after: &Session) -> Session {
    let mut out = doc.clone();
    for placed in &after.tracks {
        let Some(was) = before.track(placed.id) else { continue };
        if was.playlists == placed.playlists && was.active_playlist == placed.active_playlist {
            continue;
        }
        let Some(track) = out.track_mut(placed.id) else { continue };
        if track.playlists == was.playlists && track.active_playlist == was.active_playlist {
            track.playlists.clone_from(&placed.playlists);
            track.active_playlist = placed.active_playlist;
        } else {
            merge_clips(track, was, placed);
        }
    }
    for source in &after.sources {
        if before.sources.iter().all(|s| s.id != source.id) && out.sources.iter().all(|s| s.id != source.id) {
            out.sources.push(source.clone());
            if let Some(audio) = after.pool.media(source.id) {
                out.pool.insert(source.id, audio.clone());
            }
        }
    }
    for (k, v) in &after.auto_names {
        if !before.auto_names.contains_key(k) {
            out.auto_names.entry(*k).or_insert_with(|| v.clone());
        }
    }
    for (k, v) in &after.midi_originals {
        if !before.midi_originals.contains_key(k) {
            out.midi_originals.entry(*k).or_insert_with(|| v.clone());
        }
    }
    out.next_id = out.next_id.max(after.next_id);
    out
}

/// The take's clips on `track`, which an edit changed too: clips the take added go in, and clips
/// it cut or removed change as it changed them where the edit left them as they were. A playlist
/// the take added is added.
fn merge_clips(track: &mut Track, was: &Track, placed: &Track) {
    for (i, p1) in placed.playlists.iter().enumerate() {
        let Some(p0) = was.playlists.get(i) else {
            if track.playlists.len() == i {
                track.playlists.push(p1.clone());
            }
            continue;
        };
        let Some(p) = track.playlists.get_mut(i) else { continue };
        for c0 in &p0.clips {
            let now = p1.clip(c0.id);
            if now == Some(c0) {
                continue;
            }
            if let Some(at) = p.clips.iter().position(|c| c == c0) {
                match now {
                    Some(c1) => p.clips[at] = c1.clone(),
                    None => {
                        p.clips.remove(at);
                    }
                }
            }
        }
        for c1 in &p1.clips {
            if p0.clip(c1.id).is_none() && p.clip(c1.id).is_none() {
                p.clips.push(c1.clone());
            }
        }
        p.sort();
    }
    if placed.active_playlist != was.active_playlist && track.active_playlist == was.active_playlist && placed.active_playlist < track.playlists.len()
    {
        track.active_playlist = placed.active_playlist;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use soundcraft_model::{Clip, ClipId, SourceId, TrackId};

    fn engine_with_track() -> (Engine, TrackId) {
        let mut e = Engine::default();
        let t = e.execute("track.new", &json!({"count": 1, "format": "mono"})).unwrap()["tracks"][0].as_u64().unwrap();
        (e, TrackId(t))
    }

    fn clip(id: u64, start: i64, len: i64) -> Clip {
        Clip::audio(ClipId(id), "c", SourceId(0), 0, start, len)
    }

    fn spans(e: &Engine, t: TrackId) -> Vec<(i64, i64)> {
        e.session().track(t).map_or(Vec::new(), |t| t.clips().iter().map(|c| (c.start, c.length)).collect())
    }

    /// Place a "take" as the recorder does: one "Record" step pushed on top.
    fn place_take(e: &mut Engine, t: TrackId, at: i64) -> (Arc<Session>, usize) {
        let (before, depth) = (e.session_arc(), e.undo_depth());
        let s = e.session_mut();
        let id = s.new_clip_id();
        crate::edit::place_clip(s, t, Clip::audio(id, "take", SourceId(0), 0, at, 1_000));
        e.push_undo("Record", Arc::clone(&before));
        (before, depth)
    }

    /// An edit made while the take was in its tail stacks above the reserved step: undoing it
    /// leaves the take, and the next Undo removes the take, as they happened.
    #[test]
    fn an_edit_in_the_tail_undoes_before_the_take_and_keeps_it() {
        let (mut e, t) = engine_with_track();
        e.reserve_record_step();
        e.execute("mix.volume", &json!({"track": t.0, "db": -6.0})).unwrap();
        let (before, depth) = place_take(&mut e, t, 48_000);
        e.fill_record_step(&before, depth);
        assert_eq!(e.undo_history().iter().rev().take(2).cloned().collect::<Vec<_>>()[1], "Record");
        let volume = |e: &Engine| e.session().track(t).unwrap().mixer.volume_db;
        assert!(e.undo());
        assert_eq!((volume(&e), spans(&e, t)), (0.0, vec![(48_000, 1_000)]), "the edit goes, the take stays");
        assert!(e.undo());
        assert_eq!((volume(&e), spans(&e, t)), (0.0, vec![]), "then the take goes");
        assert!(e.redo() && e.redo());
        assert_eq!((volume(&e), spans(&e, t)), (-6.0, vec![(48_000, 1_000)]));
    }

    /// A command that would take a track away, sent straight to the engine while the step is
    /// reserved, waits for the take; one that leaves the tracks goes on.
    #[test]
    fn a_track_is_not_taken_away_under_a_reserved_step() {
        let (mut e, t) = engine_with_track();
        e.reserve_record_step();
        assert!(e.execute("track.delete", &json!({"tracks": [t.0]})).is_err());
        assert!(e.session().track(t).is_some());
        assert!(e.execute("mix.volume", &json!({"track": t.0, "db": -3.0})).is_ok());
        let (before, depth) = place_take(&mut e, t, 0);
        e.fill_record_step(&before, depth);
        assert!(e.execute("track.delete", &json!({"tracks": [t.0]})).is_ok(), "once the take is placed");
    }

    /// Undo straight on the engine while the step is still reserved does nothing: the take has
    /// not filled it.
    #[test]
    fn undo_waits_for_the_reserved_step() {
        let (mut e, t) = engine_with_track();
        e.reserve_record_step();
        assert!(!e.undo());
        let (before, depth) = place_take(&mut e, t, 0);
        e.fill_record_step(&before, depth);
        assert!(e.undo());
        assert!(spans(&e, t).is_empty());
    }

    /// A take that places nothing gives its reserved step back; one placed with no edit in its
    /// tail leaves one "Record" step.
    #[test]
    fn the_reserved_step_is_given_back_or_filled_once() {
        let (mut e, t) = engine_with_track();
        let steps = e.undo_history().len();
        e.reserve_record_step();
        let (before, depth) = (e.session_arc(), e.undo_depth());
        e.fill_record_step(&before, depth);
        assert_eq!(e.undo_history().len(), steps, "nothing placed: no step");
        e.reserve_record_step();
        let (before, depth) = place_take(&mut e, t, 0);
        e.fill_record_step(&before, depth);
        assert_eq!(e.undo_history().len(), steps + 1);
        assert_eq!(e.undo_label(), Some("Record"));
    }

    /// On a track an edit in the tail changed too, the take's clips go in clip by clip: a clip
    /// the take cut and the edit moved stays as the edit left it.
    #[test]
    fn the_take_merges_into_a_track_the_tail_edit_changed() {
        let (mut e, t) = engine_with_track();
        crate::edit::place_clip(e.session_mut(), t, clip(900, 0, 2_000));
        let before = (*e.session_arc()).clone();
        let mut after = before.clone();
        {
            let p = &mut after.track_mut(t).unwrap().playlists[0];
            p.clips[0].length = 500;
            p.clips.push(clip(901, 500, 1_000));
            p.sort();
        }
        let mut edited = before.clone();
        {
            let p = &mut edited.track_mut(t).unwrap().playlists[0];
            p.clips[0].start = 5_000;
            p.clips.push(clip(902, 9_000, 100));
            p.sort();
        }
        after.next_id = 902;
        let merged = with_take(&edited, &before, &after);
        let got: Vec<_> = merged.track(t).unwrap().playlists[0].clips.iter().map(|c| (c.id.0, c.start, c.length)).collect();
        assert_eq!(got, [(901, 500, 1_000), (900, 5_000, 2_000), (902, 9_000, 100)]);
        assert!(merged.next_id >= 902);
    }
}
