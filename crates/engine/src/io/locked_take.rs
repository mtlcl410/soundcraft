//! Where a recorded take goes when it covers a time- or edit-locked clip. Edits leave a locked clip
//! whole and lay a new clip over it ([`crate::edit::place_clip`]); a take laid over one would play
//! together with it, so a take never overlaps a locked clip. A time lock keeps the clip's position:
//! the take replaces what it covers and the clip is cut around it, each piece keeping its lock and
//! position. An edit lock keeps the clip's content: an audio take is only placed that way when the
//! pass allows it ([`OverEditLocked`]); otherwise it is held off the timeline ([`HeldTake`]). A MIDI
//! take is recorded into an edit-locked MIDI clip directly ([`edit::record_midi_take`]), time-locked
//! too or not: the clip keeps its place and locks and its notes over the recorded range give way, so
//! nothing is held or asked. A muted edit-locked MIDI clip is not recorded into: it is left whole and
//! the take is laid over it as a clip of its own, since the muted clip never sounds with it.
use super::{Clip, Engine, Range, Samples, Session, TrackId};
use crate::edit;
use soundcraft_model::{ClipContent, ClipId};

/// What a record pass does with an audio take that would change an edit-locked clip: the
/// `over_edit_locked` of `transport.record`. A MIDI take does not ask: it is recorded into the clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OverEditLocked {
    /// Hold the take off the timeline ([`HeldTake`]): what a pass nobody can be asked about does.
    #[default]
    Keep,
    /// Place it, cutting the edit-locked clip around it; the pieces stay edit-locked.
    Place,
    /// Hold it, and the window asks at the end of the pass whether to place it.
    Ask,
}

impl OverEditLocked {
    /// The choice named `name` (`keep`, `place` or `ask`).
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "keep" => Some(Self::Keep),
            "place" => Some(Self::Place),
            "ask" => Some(Self::Ask),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Place => "place",
            Self::Ask => "ask",
        }
    }
}

/// An audio take that was not placed because it would change an edit-locked clip. Its file is in the
/// session (the Clip List) all the same, and in every version of it Undo and Redo hold, under an id
/// none of them uses ([`keep_held_files`]): no Undo or Redo takes it out of the Clip List, and no later
/// file takes its id. The clip is kept here until the next record pass ends or the session is
/// replaced. Undo or Redo that takes its track away lets it go: a track made afterwards can take the
/// same id.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldTake {
    pub track: TrackId,
    /// The playlist the take was recorded on: its place among the track's playlists, followed when
    /// Delete Unused Playlists moves it, and through Undo and Redo of that (playlists can share a
    /// name, so a name alone does not say which one it is). `None` while that playlist is deleted:
    /// the take is left out until Undo brings it back. A place past the track's last playlist (Undo
    /// of the New or Duplicate Playlist that made it) holds until Redo brings it back. A loop pass
    /// after the first makes a new playlist and shows it; the held pass still goes back to its own.
    pub playlist: Option<usize>,
    /// Each Delete Unused Playlists that moved or deleted the take's playlist while the take was
    /// held, as (its undo step, place before, place after), the latest last: Undo of that step takes
    /// the take back.
    pub deletes: Vec<(u64, Option<usize>, Option<usize>)>,
    /// The steps of `deletes` that Undo took back, the latest last: Redo of that step does it again.
    pub undone: Vec<(u64, Option<usize>, Option<usize>)>,
    /// The name of that playlist then: a check. A take whose place now holds a playlist of another
    /// name goes to the one playlist of its track with that name, or is left out.
    pub playlist_name: String,
    /// Which take of the pass the clip is from: the clips of one take (one per file) are placed
    /// together or not at all.
    pub take: usize,
    pub clip: Clip,
}

/// What placing the takes of a record pass did about locked clips: how many takes cut a locked clip
/// to make room, and the takes it held.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LockedTakes {
    pub cut: usize,
    pub held: Vec<HeldTake>,
}

impl LockedTakes {
    /// Undo or Redo of undo step `step` brought back `after`: let go of the takes whose track `after` does
    /// not have (a track made after that can take the same id, and a take must never land on
    /// another track), and follow each take's playlist through a Delete Unused Playlists made
    /// while it was held.
    ///
    /// Only Delete Unused Playlists takes playlists away from the middle; New, Duplicate and a loop
    /// pass add them at the end. The take follows a Delete Unused Playlists it noted
    /// ([`HeldTake::deletes`]) when Undo or Redo is of that very step. A step made before the take
    /// was held moves nothing it noted, and the take is found again by its playlist's name
    /// ([`destination`]). Any other change keeps the take's place: one past the last playlist holds
    /// until Redo brings it back.
    pub(crate) fn follow_history(&mut self, after: &Session, undo: bool, step: u64) {
        self.held.retain(|h| after.track(h.track).is_some());
        for h in &mut self.held {
            if undo && h.deletes.last().is_some_and(|d| d.0 == step) {
                if let Some(d) = h.deletes.pop() {
                    h.playlist = d.1;
                    h.undone.push(d);
                }
            } else if !undo
                && h.undone.last().is_some_and(|d| d.0 == step)
                && let Some(d) = h.undone.pop()
            {
                h.playlist = d.2;
                h.deletes.push(d);
            }
        }
    }

    /// Delete Unused Playlists, undo step `step`, deleted playlists `gone` of `track` (places as they
    /// were): a take held on one of them is left out until Undo brings it back, and one held on a
    /// later one follows it to its new place.
    pub(crate) fn playlists_deleted(&mut self, track: TrackId, gone: &[usize], step: u64) {
        if gone.is_empty() {
            return;
        }
        for h in self.held.iter_mut().filter(|h| h.track == track) {
            let was = h.playlist;
            h.playlist = was.filter(|at| !gone.contains(at)).map(|at| at - gone.iter().filter(|g| **g < at).count());
            h.deletes.push((step, was, h.playlist));
            h.undone.clear();
        }
    }
}

/// The audio files the takes `held` from index `from` on brought into the session: put them in every
/// version of the session Undo and Redo hold, under the ids they have now, with their audio. A held
/// take makes no undo step, so the versions before it would otherwise not have its file: Undo of an
/// earlier step would take it out of the Clip List, and an import after it could take its id. The
/// ids are past every version's own (see [`reserve_ids`]), and each version's next id is moved past
/// them too.
pub(crate) fn keep_held_files(e: &mut Engine, from: usize) {
    let mut files: Vec<(soundcraft_model::Source, Option<std::sync::Arc<soundcraft_model::SourceAudio>>)> = Vec::new();
    for h in e.locked_takes.held.iter().skip(from) {
        let Some(id) = h.clip.source() else { continue };
        if files.iter().any(|(src, _)| src.id == id) {
            continue;
        }
        let Some(src) = e.session().source(id) else { continue };
        files.push((src.clone(), e.session().pool.get(id).cloned()));
    }
    if files.is_empty() {
        return;
    }
    e.keep_in_history(|s| {
        for (src, audio) in &files {
            if s.source(src.id).is_some() {
                continue;
            }
            s.next_id = s.next_id.max(src.id.0.saturating_add(1));
            s.sources.push(src.clone());
            if let Some(audio) = audio {
                s.pool.insert(src.id, std::sync::Arc::clone(audio));
            }
        }
    });
}

/// Before a record pass places its takes: move the session's next id past every id a version of the
/// session Undo and Redo hold may use (a step undone before the pass can have made a file the pass
/// would otherwise give the same id), so a take held over an edit-locked clip can join those versions
/// under its own id ([`keep_held_files`]).
pub(crate) fn reserve_ids(e: &mut Engine) {
    let past = e.history_next_id();
    if past > e.session().next_id {
        e.session_mut().next_id = past;
    }
}

/// How the takes of a record pass go over locked clips (`over`), and where what that did is noted.
pub(crate) struct TakesOverLocked<'a> {
    pub over: OverEditLocked,
    pub report: &'a mut LockedTakes,
}

#[cfg(test)]
impl<'a> TakesOverLocked<'a> {
    /// The default: hold a take that would change an edit-locked clip.
    pub fn keep(report: &'a mut LockedTakes) -> Self {
        TakesOverLocked { over: OverEditLocked::Keep, report }
    }
}

/// Whether any of `ranges` covers an edit-locked clip on `track`'s playlist in use.
fn covers_edit_locked(s: &Session, track: TrackId, ranges: &[Range]) -> bool {
    s.track(track).is_some_and(|t| t.clips().iter().any(|c| c.edit_locked && ranges.iter().any(|r| c.start < r.end && c.end() > r.start)))
}

/// Place the clips of one take on `track` (one pass of it: its files, one after another), as
/// `locks.over` says for an edit-locked clip they cover. They are placed or held together. A MIDI
/// take is recorded into the edit-locked MIDI clips it covers ([`edit::record_midi_take`]). Returns
/// the ids of the clips placed or recorded into.
pub(crate) fn place_take_clips(s: &mut Session, track: TrackId, clips: Vec<Clip>, locks: &mut TakesOverLocked<'_>) -> Vec<ClipId> {
    if clips.iter().all(|c| matches!(c.content, ClipContent::Midi { .. })) {
        let mut ids = Vec::with_capacity(clips.len());
        for clip in clips {
            let (into, cut) = edit::record_midi_take(s, track, clip);
            ids.extend(into);
            locks.report.cut += cut;
        }
        return ids;
    }
    let ranges: Vec<Range> = clips.iter().map(Clip::range).collect();
    if covers_edit_locked(s, track, &ranges) && locks.over != OverEditLocked::Place {
        let (playlist, playlist_name) =
            s.track(track).map_or((0, String::new()), |t| (t.active_playlist, t.playlist().map_or_else(String::new, |p| p.name.clone())));
        let take = locks.report.held.last().map_or(0, |h| h.take + 1);
        let held = clips.into_iter().map(|clip| HeldTake {
            track,
            playlist: Some(playlist),
            deletes: Vec::new(),
            undone: Vec::new(),
            playlist_name: playlist_name.clone(),
            take,
            clip,
        });
        locks.report.held.extend(held);
        return Vec::new();
    }
    let mut ids = Vec::with_capacity(clips.len());
    for clip in clips {
        ids.push(clip.id);
        if edit::place_take(s, track, clip) {
            locks.report.cut += 1;
        }
    }
    ids
}

/// Where held take `h` can still go: the place among its track's playlists of the playlist it was
/// recorded on, as followed through Delete Unused Playlists and Undo ([`HeldTake::playlist`]), when
/// the playlist there still has its name; otherwise the one playlist of the track with that name (a
/// step made before the take was held moved it). None when its track or its file is no longer in
/// the session, while its playlist is deleted or past the track's last one, or when no single
/// playlist has that name. The file's id is the take's own in every version of the session
/// ([`keep_held_files`]), so the id names the take's file wherever it is.
fn destination(s: &Session, h: &HeldTake) -> Option<usize> {
    let playlist = h.playlist?;
    let t = s.track(h.track)?;
    let file = h.clip.source().is_none_or(|id| s.source(id).is_some());
    if !file || playlist >= t.playlists.len() {
        return None;
    }
    if t.playlists[playlist].name == h.playlist_name {
        return Some(playlist);
    }
    let mut named = t.playlists.iter().enumerate().filter(|(_, p)| p.name == h.playlist_name).map(|(i, _)| i);
    match (named.next(), named.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

/// The edit-locked clips under held take `h` on the playlist it would go to now.
fn edit_locked_under_take<'a>(s: &'a Session, h: &HeldTake) -> impl Iterator<Item = &'a Clip> {
    let r = h.clip.range();
    let playlist = destination(s, h).and_then(|i| s.track(h.track)?.playlists.get(i));
    playlist.into_iter().flat_map(|p| p.clips.iter()).filter(move |c| c.edit_locked && c.start < r.end && c.end() > r.start)
}

/// The names of the edit-locked clips that placing the held takes would cut now, each once, in the
/// order of the takes: what the window's question and `transport.held_takes` name.
pub fn edit_locked_names_under_held(s: &Session, held: &[HeldTake]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for c in held.iter().flat_map(|h| edit_locked_under_take(s, h)) {
        if !names.contains(&c.name) {
            names.push(c.name.clone());
        }
    }
    names
}

/// The edit-locked clips that placing the held takes would cut now, on the playlists they would go
/// to, each once, as (id, start, end). The window compares what it asked about with this before it
/// places them: Undo or a lock may change the clips under a take while the takes stay held.
pub fn edit_locked_under_held(s: &Session, held: &[HeldTake]) -> Vec<(ClipId, Samples, Samples)> {
    let mut under: Vec<(ClipId, Samples, Samples)> = Vec::new();
    for c in held.iter().flat_map(|h| edit_locked_under_take(s, h)) {
        if !under.iter().any(|u| u.0 == c.id) {
            under.push((c.id, c.start, c.end()));
        }
    }
    under.sort_unstable();
    under
}

/// What [`place_held_takes`] did: the clips placed, how many takes were left out (their track,
/// playlist or file is gone), and how many of the clips placed cut a locked clip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlacedHeldTakes {
    pub clips: Vec<ClipId>,
    pub left_out: usize,
    pub cut: usize,
}

/// Place the takes held by the last record pass, each on the playlist it was recorded on, cutting
/// the edit-locked clips they cover (the pieces stay edit-locked). A take is placed whole: one of
/// whose clips has lost its track, its playlist or its file is left out, all its clips with it.
/// The takes placed are no longer held; those left out stay held, in their order, so one whose
/// playlist Undo brings back can still be placed. When every take is left out, the session is not
/// touched, so the command makes no undo step.
pub fn place_held_takes(e: &mut Engine) -> PlacedHeldTakes {
    let held = std::mem::take(&mut e.locked_takes.held);
    let mut out = PlacedHeldTakes::default();
    let mut placeable = Vec::new();
    let mut left_out = Vec::new();
    for take in held.chunk_by(|a, b| (a.take, a.track) == (b.take, b.track)) {
        match take.iter().map(|h| destination(e.session(), h)).collect::<Option<Vec<usize>>>() {
            Some(playlists) => placeable.push((take, playlists)),
            None => {
                out.left_out += 1;
                left_out.extend_from_slice(take);
            }
        }
    }
    e.locked_takes.held = left_out;
    if placeable.is_empty() {
        return out;
    }
    let s = e.session_mut();
    for (take, playlists) in placeable {
        for (h, playlist) in take.iter().zip(playlists) {
            let mut clip = h.clip.clone();
            clip.id = s.new_clip_id();
            let id = clip.id;
            // Placed on its own playlist, whichever one the track shows now.
            let shown = s.track(h.track).map_or(0, |t| t.active_playlist);
            if let Some(t) = s.track_mut(h.track) {
                t.active_playlist = playlist;
            }
            if edit::place_take(s, h.track, clip) {
                out.cut += 1;
            }
            if let Some(t) = s.track_mut(h.track) {
                t.active_playlist = shown;
            }
            out.clips.push(id);
        }
    }
    e.locked_takes.cut += out.cut;
    out
}
