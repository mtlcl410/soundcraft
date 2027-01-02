//! Where a recorded take goes when it covers a time- or edit-locked clip. Edits leave a locked clip
//! whole and lay a new clip over it ([`crate::edit::place_clip`]); a take laid over one would play
//! together with it, so a take never overlaps a locked clip. A time lock keeps the clip's position:
//! the take replaces what it covers and the clip is cut around it, each piece keeping its lock and
//! position. An edit lock keeps the clip's content: an audio take is only placed that way when the
//! pass allows it ([`OverEditLocked`]); otherwise it is held off the timeline ([`HeldTake`]). A MIDI
//! take is recorded into an edit-locked MIDI clip directly ([`edit::record_midi_take`]), time-locked
//! too or not: the clip keeps its place and locks and its notes over the recorded range give way, so
//! nothing is held or asked. A muted one does not play and is left whole.
use super::{Arc, Clip, Engine, Range, Samples, Session, Source, SourceAudio, TrackId};
use crate::edit;
use soundcraft_model::{ClipContent, ClipId, Playlist, SourceId, Track};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What a record pass does with an audio take that would change an edit-locked clip: the
/// `over_edit_locked` of `transport.record`. A MIDI take does not ask: it is recorded into the clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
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
/// session (the Clip List) all the same; the clip is kept here until it is placed, the next record
/// pass ends or the session is replaced. From then on its file stays in the Clip List through Undo,
/// Redo and a canceled gesture ([`LockedTakes::keep_files`]), after it is no longer held too, until the session is replaced.
/// Clip List › Clear of a take no longer held ends that, and Undo of the Clear restores it.
/// Undo or Redo that takes its track away while it is held lets it and its file go: a track made
/// afterwards can take the same id.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldTake {
    pub track: TrackId,
    /// The playlist the take was recorded on: its place among the track's playlists, followed
    /// when Delete Unused Playlists moves it, and through Undo and Redo of that (playlists can
    /// share a name, so a name does not say which one it is). `None` while that playlist is
    /// deleted or an Undo has taken it away: the take is left out. A loop recording's new
    /// playlists are added after it; the held take still goes to its own.
    pub playlist: Option<usize>,
    /// Where the take's playlist was before each Delete Unused Playlists that moved or deleted it
    /// while the take was held, the latest last: Undo of that step takes the take back there.
    pub before_deletes: Vec<Option<usize>>,
    /// The name of that playlist then: a check only. A take whose place now holds a playlist of
    /// another name is left out rather than placed there.
    pub playlist_name: String,
    /// Which take of the pass the clip is from: the clips of one take (one per file) are placed
    /// together or not at all.
    pub take: usize,
    pub clip: Clip,
    /// The clip's file, for an audio take, in full (a path the session names inside its folder is
    /// taken there): which file the clip's source id names. Save names it anew (inside the session
    /// folder, or a copy in another one for Save As), and the take follows ([`LockedTakes::follow_save`]).
    /// Undo and Redo can bring back another file under that id, and then the take's file is kept under
    /// a new one ([`LockedTakes::keep_files`]).
    pub file: Option<String>,
    history: History,
}

/// What a held take remembers of the session's history. Takes that differ only in it are the same
/// take, so it takes no part in comparing them.
#[derive(Clone, Default)]
struct History {
    /// [`HeldTake::playlist`] and [`HeldTake::before_deletes`] before each Undo made while the
    /// take is held, the latest last: Redo of that step puts them back.
    undone: Vec<(Option<usize>, Vec<Option<usize>>)>,
    /// The audio the take's file has had in the session: which recording it is, whatever Save
    /// names the file (Save As opens a new stream for a take that plays from its file).
    audios: Vec<Arc<SourceAudio>>,
    /// The step of Clip List › Clear that Undo took back while the take was looked after again:
    /// Redo of that step clears it once more ([`LockedTakes::redo_clear`]).
    cleared_by: Option<u64>,
    /// A take still held whose file Clip List › Clear took out of the session: Undo and Redo don't put it back
    /// ([`LockedTakes::keep_files`]) until Undo of the Clear brings it back ([`LockedTakes::restore_cleared`]).
    cleared: bool,
    /// A held loop take and its numbered takes share this mark ([`LockedTakes::keep_loop_takes`]): the numbered
    /// takes go when Undo or Redo lets the held take go.
    group: Option<usize>,
}

impl History {
    fn has(&self, audio: &Arc<SourceAudio>) -> bool {
        self.audios.iter().any(|a| Arc::ptr_eq(a, audio))
    }

    fn add(&mut self, audio: Option<&Arc<SourceAudio>>) {
        if let Some(audio) = audio.filter(|a| !self.has(a)) {
            self.audios.push(Arc::clone(audio));
        }
    }
}

impl PartialEq for History {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("History").field("undone", &self.undone).field("audios", &self.audios.len()).finish()
    }
}

/// What placing the takes of a record pass did about locked clips: how many takes cut a locked clip
/// to make room, and the takes it held.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LockedTakes {
    pub cut: usize,
    pub held: Vec<HeldTake>,
    /// Held takes recovered after a crash of which only the rest is held, while a part placed before
    /// the crash (by Stop, or since) is still on the timeline: it can't be taken back as Stop placed it
    /// (it was changed, moved to another playlist, placed over other clips, placed since, or the plan
    /// is from before it named the clips), so it stays there.
    pub split: usize,
    /// Takes held before that no longer are (a later pass ended, or they were placed): only their
    /// files are still looked after.
    earlier: Vec<HeldTake>,
    /// Takes of `earlier` whose file Clip List › Clear took out of the session: Undo of the Clear
    /// brings them back ([`Self::restore_cleared`]).
    cleared: Vec<HeldTake>,
    /// The marks given so far to held loop takes and their numbered takes.
    groups: usize,
}

impl LockedTakes {
    /// A record pass ended in `s`: its takes replace the held ones. The files of those still in
    /// `s` stay in the Clip List through Undo and Redo.
    pub fn next_pass(&mut self, s: &Session) {
        let in_session = |h: &HeldTake| h.clip.source().zip(h.file.as_deref()).is_some_and(|(id, file)| names_file(s, id, file));
        // A take whose file a Clear took out waits, as an earlier take's does, for Undo of the Clear.
        let (cleared, held): (Vec<HeldTake>, Vec<HeldTake>) = std::mem::take(&mut self.held).into_iter().partition(|h| h.history.cleared);
        self.earlier.extend(held.into_iter().filter(in_session));
        self.cleared.extend(cleared.into_iter().map(|mut h| {
            h.history.cleared = false;
            h
        }));
        self.cut = 0;
        self.split = 0;
    }

    /// A pass in `s` held the loop take at `held`: `sources`, the numbered takes and recorder files of its track, are in the Clip List
    /// though no undo step of the pass may know them (it made none when it placed nothing, and Undo of its step
    /// keeps the held take). Their files are looked after like that of the take held, and go when it is let go.
    pub(crate) fn keep_loop_takes(&mut self, s: &Session, held: usize, sources: &[SourceId]) {
        let known = self.sources();
        let sources: Vec<&Source> = sources.iter().filter(|id| !known.contains(id)).filter_map(|id| s.source(*id)).collect();
        let Some(take) = self.held.get_mut(held).filter(|_| !sources.is_empty()) else { return };
        let group = *take.history.group.get_or_insert_with(|| {
            self.groups += 1;
            self.groups
        });
        let take = take.clone();
        for src in sources {
            let len = i64::try_from(src.frames).unwrap_or(i64::MAX);
            self.earlier.push(HeldTake {
                clip: Clip::audio(ClipId(0), src.name.as_str(), src.id, 0, 0, len),
                file: Some(file_at(s, &src.path).to_string_lossy().into_owned()),
                history: History { audios: s.pool.get(src.id).cloned().into_iter().collect(), group: Some(group), ..History::default() },
                ..take.clone()
            });
        }
    }

    /// Whether `s` has the file of a take held now or before whose recording `saved`, the session as last saved, does
    /// not have (by its audio: an id Undo past the Save freed can name another file there). `replaced`: the file
    /// saved is another session's since, so it has none of them.
    pub(crate) fn unsaved(&self, s: &Session, saved: &Session, replaced: bool) -> bool {
        self.held.iter().chain(&self.earlier).any(|h| {
            h.clip
                .source()
                .zip(h.file.as_deref())
                .is_some_and(|(id, file)| names_file(s, id, file) && (replaced || same_recording(saved, id, &h.history).is_none()))
        })
    }

    /// The sources of the takes held now or before, whose files [`Self::keep_files`] looks after.
    pub(crate) fn sources(&self) -> Vec<SourceId> {
        self.held.iter().chain(&self.earlier).filter_map(|h| h.clip.source()).collect()
    }

    /// Clip List › Clear took `sources` out of the session: the files of takes no longer held are
    /// ordinary entries again, so Redo of the Clear takes them out. They are kept apart until Undo
    /// of the Clear brings the files back ([`Self::restore_cleared`]). A take still held stays held, and
    /// Undo and Redo leave its file out until Undo of the Clear brings it back.
    pub(crate) fn files_cleared(&mut self, sources: &BTreeSet<SourceId>) {
        for h in self.held.iter_mut().filter(|h| h.clip.source().is_some_and(|id| sources.contains(&id))) {
            h.history.cleared = true;
            h.history.cleared_by = None;
        }
        let (gone, kept): (Vec<HeldTake>, Vec<HeldTake>) =
            std::mem::take(&mut self.earlier).into_iter().partition(|h| h.clip.source().is_some_and(|id| sources.contains(&id)));
        self.earlier = kept;
        for mut h in gone {
            h.history.cleared_by = None;
            self.cleared.push(h);
        }
    }

    /// Undo or Redo of the step `step` (an Undo's; None for a Redo) made `after` the document:
    /// the takes whose files a Clear took out and `after` names again are looked after once more,
    /// so the next Undo keeps their files.
    pub(crate) fn restore_cleared(&mut self, after: &Session, step: Option<u64>) {
        let names = |h: &HeldTake| h.clip.source().zip(h.file.as_deref()).is_some_and(|(id, file)| names_file(after, id, file));
        for h in self.held.iter_mut().filter(|h| h.history.cleared && names(h)) {
            h.history.cleared = false;
            h.history.cleared_by = step;
        }
        let (back, still): (Vec<HeldTake>, Vec<HeldTake>) = std::mem::take(&mut self.cleared).into_iter().partition(names);
        self.cleared = still;
        for mut h in back {
            h.history.cleared_by = step;
            self.earlier.push(h);
        }
    }

    /// Redo of the step `step` is about to make the document: the takes that Undo of that step,
    /// a Clip List › Clear, brought back are cleared again, and their files go with it.
    pub(crate) fn redo_clear(&mut self, step: u64) {
        for h in self.held.iter_mut().filter(|h| h.history.cleared_by == Some(step)) {
            h.history.cleared = true;
            h.history.cleared_by = None;
        }
        let (again, kept): (Vec<HeldTake>, Vec<HeldTake>) =
            std::mem::take(&mut self.earlier).into_iter().partition(|h| h.history.cleared_by == Some(step));
        self.earlier = kept;
        for mut h in again {
            h.history.cleared_by = None;
            self.cleared.push(h);
        }
    }

    /// Undo or Redo replaced `before` with `after`: let go of the takes whose track it takes away
    /// (a track made after that can take the same id, and a take must never land on another
    /// track), and follow each take's playlist to its place in `after`.
    ///
    /// Playlists are only added at the end (New, Duplicate, a loop recording's new playlists) or
    /// deleted while not shown (Delete Unused Playlists), so the number of a track's playlists says
    /// what the step did: Undo that brings back more of them takes back a Delete Unused Playlists,
    /// and the take goes back to where it was before that step (a take deleted with its playlist
    /// comes back with it); for a Delete Unused Playlists made before the take was held, the take's
    /// playlist is found among those brought back ([`place_among`]). Any other Undo keeps the places of the playlists
    /// still there, and a take whose playlist it takes away has none. Redo of a step undone while
    /// the take is held puts the take back exactly where it was before that Undo. Redo of a step
    /// undone before the take was held does a Delete Unused Playlists again when it leaves fewer
    /// playlists.
    pub(crate) fn follow_history(&mut self, before: &Session, after: &Session, undo: bool) {
        // A track a command deleted before this step is not one the step takes away. A loop take's numbered takes go
        // with it.
        let (kept, gone): (Vec<HeldTake>, Vec<HeldTake>) =
            std::mem::take(&mut self.held).into_iter().partition(|h| after.track(h.track).is_some() || before.track(h.track).is_none());
        self.held = kept;
        let gone: Vec<usize> = gone.iter().filter_map(|h| h.history.group).collect();
        self.earlier.retain(|h| h.history.group.is_none_or(|g| !gone.contains(&g)));
        self.cleared.retain(|h| h.history.group.is_none_or(|g| !gone.contains(&g)));
        for h in &mut self.held {
            let (Some(b), Some(a)) = (before.track(h.track), after.track(h.track)) else { continue };
            let (was, now) = (b.playlists.len(), a.playlists.len());
            if undo {
                h.history.undone.push((h.playlist, h.before_deletes.clone()));
                if now > was {
                    h.playlist = match h.before_deletes.pop() {
                        Some(at) => at,
                        None => h.playlist.and_then(|at| place_among(b, at, a)),
                    };
                } else {
                    h.playlist = h.playlist.filter(|at| *at < now);
                }
            } else if let Some((playlist, before_deletes)) = h.history.undone.pop() {
                h.playlist = playlist;
                h.before_deletes = before_deletes;
            } else if now < was {
                h.before_deletes.push(h.playlist);
                h.playlist = h.playlist.and_then(|at| place_among(b, at, a));
            } else {
                h.playlist = h.playlist.filter(|at| *at < now);
            }
        }
    }

    /// Delete Unused Playlists deletes the playlists at `gone` of `track`: the takes held on the
    /// ones kept follow them to their new places, those held on a deleted one are left out until
    /// Undo brings their playlist back.
    pub(crate) fn playlists_deleted(&mut self, track: TrackId, gone: &[usize]) {
        for h in self.held.iter_mut().filter(|h| h.track == track) {
            h.deleted_unused(gone);
        }
    }

    /// Undo, Redo or a canceled gesture replaced `before` with `after`: the file of a take held now or before
    /// ([`HeldTake`]) that `after` no longer has (the file came in with the pass, which made no
    /// undo step) is put back, with its audio, and `after`'s next id is moved past it, so a held
    /// take stays placeable with its own audio and no later file takes its id. When `after` has
    /// another file under that id (a step on the Redo list, which a pass of held takes leaves,
    /// made it before the pass), the take's file is put back under a new id and the take's clips
    /// follow it. So it is when `after` names the same file under that id with other audio: an
    /// undone take whose file left the folder, so the held take was written under its name. When
    /// `after` has the take's own recording under another name (a step from before a Save), the
    /// take follows that entry instead of getting a second one. The held takes whose track went
    /// are already let go. The file of a take still held that a Clear took out, and Redo of the Clear takes out again
    /// ([`Self::redo_clear`]), is not put back.
    pub(crate) fn keep_files(&mut self, before: &Session, after: &mut Arc<Session>) {
        // (the id in `before`, the id in `after`, the name the take takes over there)
        let mut moved: Vec<(SourceId, SourceId, Option<String>)> = Vec::new();
        for h in self.held.iter_mut().chain(&mut self.earlier) {
            let (Some(id), Some(path)) = (h.clip.source(), h.file.as_deref()) else { continue };
            let held = names_file(before, id, path);
            if names_file(after, id, path) && !(held && other_audio(before, after, id)) {
                continue;
            }
            let Some(src) = before.source(id).filter(|_| held) else { continue };
            let (to, file) = match moved.iter().find(|m| m.0 == id) {
                Some(m) => (m.1, m.2.clone()),
                None => {
                    let (to, file) = match same_recording(after, id, &h.history) {
                        Some(own) => (own.id, Some(file_at(after, &own.path).to_string_lossy().into_owned())),
                        None if h.history.cleared => continue,
                        None => (put_back(before, after, src, path), None),
                    };
                    moved.push((id, to, file.clone()));
                    (to, file)
                }
            };
            if let ClipContent::Audio { source, .. } = &mut h.clip.content {
                *source = to;
            }
            if file.is_some() {
                h.file = file;
            }
            h.history.add(before.pool.get(id));
        }
    }

    /// Save replaced `before` with `after`, which names the files anew: inside the session folder,
    /// or copies in another folder for Save As. A take held now or before whose id named its file
    /// in `before` follows that id to the file `after` names.
    pub(crate) fn follow_save(&mut self, before: &Session, after: &Session) {
        for h in self.held.iter_mut().chain(&mut self.earlier) {
            let (Some(id), Some(file)) = (h.clip.source(), h.file.as_mut()) else { continue };
            if names_file(before, id, file)
                && let Some(src) = after.source(id)
            {
                *file = file_at(after, &src.path).to_string_lossy().into_owned();
                h.history.add(after.pool.get(id));
            }
        }
    }
}

/// The entry of `s` that holds the recording `take` is from, the one under `id` first.
fn same_recording<'a>(s: &'a Session, id: SourceId, take: &History) -> Option<&'a Source> {
    s.source(id).into_iter().chain(&s.sources).find(|src| s.pool.get(src.id).is_some_and(|a| take.has(a)))
}

/// Add `src`, a take's file as `before` has it, to `after` with its audio: under its own id when
/// that is free, else a new one. `path` is the file in full. Returns the id it got.
fn put_back(before: &Session, after: &mut Arc<Session>, src: &Source, path: &str) -> SourceId {
    // `after` may name files from another folder, or from none (a step before the first Save):
    // the file put back is named in full unless it is found the same.
    let file = if is_file(after, &src.path, path) { src.path.clone() } else { path.to_string() };
    let s = Arc::make_mut(after);
    let to = if s.source(src.id).is_none() {
        s.next_id = s.next_id.max(src.id.0.saturating_add(1));
        src.id
    } else {
        SourceId(s.alloc())
    };
    s.sources.push(Source { id: to, path: file, ..src.clone() });
    if let Some(audio) = before.pool.get(src.id) {
        s.pool.insert(to, Arc::clone(audio));
    }
    to
}

/// Where `path`, as `s` names a file, is: a path relative to the session (what Save writes) is
/// inside the session's folder.
fn file_at(s: &Session, path: &str) -> PathBuf {
    match &s.folder {
        Some(dir) if Path::new(path).is_relative() => dir.join(path),
        _ => PathBuf::from(path),
    }
}

/// Whether `path`, as `s` names a file, is `file` (a held take's, [`HeldTake::file`]), however
/// the session names it.
fn is_file(s: &Session, path: &str, file: &str) -> bool {
    path == file || super::same_path(&file_at(s, path), Path::new(file))
}

/// Whether source `id` has other audio in `after` than in `before`: another recording under the same
/// name, not the one held.
fn other_audio(before: &Session, after: &Session, id: SourceId) -> bool {
    match (before.pool.get(id), after.pool.get(id)) {
        (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
        _ => false,
    }
}

/// Whether source `id` of `s` names `file`.
fn names_file(s: &Session, id: SourceId, file: &str) -> bool {
    s.source(id).is_some_and(|src| is_file(s, &src.path, file))
}

impl HeldTake {
    /// Delete Unused Playlists deletes the playlists at `gone`.
    fn deleted_unused(&mut self, gone: &[usize]) {
        self.before_deletes.push(self.playlist);
        self.playlist = self.playlist.filter(|at| !gone.contains(at)).map(|at| at - gone.iter().filter(|g| **g < at).count());
    }
}

/// The place in `to` of the playlist at `at` of `from`, where one of the two has the other's
/// playlists with some deleted. The one shown stays the one shown; the others keep their order,
/// which finds them. None when `to` doesn't have it.
fn place_among(from: &Track, at: usize, to: &Track) -> Option<usize> {
    if at == from.active_playlist {
        return Some(to.active_playlist);
    }
    let mut next = 0;
    for (i, playlist) in from.playlists.iter().enumerate().take(at.saturating_add(1)) {
        let found = to.playlists.iter().skip(next).position(|p| p == playlist).map(|k| k + next);
        if i == at {
            return found;
        }
        next = found.map_or(next, |k| k + 1);
    }
    None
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

/// Whether any of `ranges` covers an edit-locked clip on `track`.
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
    if locks.over != OverEditLocked::Place && covers_edit_locked(s, track, &ranges) {
        let (playlist, playlist_name) =
            s.track(track).map_or((0, String::new()), |t| (t.active_playlist, t.playlist().map_or_else(String::new, |p| p.name.clone())));
        let take = locks.report.held.last().map_or(0, |h| h.take + 1);
        let held = clips.into_iter().map(|clip| held_take(s, track, playlist, &playlist_name, take, clip));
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

/// `clip` held as part of take `take` on `track`, recorded on the playlist at `playlist`, named `playlist_name`.
fn held_take(s: &Session, track: TrackId, playlist: usize, playlist_name: &str, take: usize, clip: Clip) -> HeldTake {
    HeldTake {
        file: clip.source().and_then(|id| s.source(id)).map(|src| file_at(s, &src.path).to_string_lossy().into_owned()),
        track,
        playlist: Some(playlist),
        before_deletes: Vec::new(),
        playlist_name: playlist_name.to_string(),
        take,
        history: History { audios: clip.source().and_then(|id| s.pool.get(id)).cloned().into_iter().collect(), ..History::default() },
        clip,
    }
}

/// The take held at `at` is the rest of a take whose first part, `clips`, Stop placed before the crash: take
/// those clips back off the playlist the take is held for and hold them before it, as one take, the way Stop
/// holds a whole take. Only while each is on that playlist as Stop placed it (compared whole); otherwise
/// nothing changes and `None` is returned. Returns the place of the playlist they were taken from.
pub(crate) fn hold_placed_part(s: &mut Session, report: &mut LockedTakes, at: usize, clips: &[Clip]) -> Option<usize> {
    let rest = report.held.get(at)?;
    let (track, take, name) = (rest.track, rest.take, rest.playlist_name.clone());
    let (playlist, _) = recorded_on(s, rest)?;
    let p = s.track_mut(track).and_then(|t| t.playlists.get_mut(playlist))?;
    if clips.is_empty() || !clips.iter().all(|c| p.clips.contains(c)) {
        return None;
    }
    p.clips.retain(|c| !clips.contains(c));
    let part: Vec<HeldTake> = clips.iter().map(|c| held_take(s, track, playlist, &name, take, c.clone())).collect();
    report.held.splice(at..at, part);
    Some(playlist)
}

/// The playlist held take `h` was recorded on, and its place among its track's playlists, as
/// followed through Delete Unused Playlists and Undo ([`HeldTake::playlist`]). None when its track
/// or that playlist is no longer in the session, or when the playlist at that place no longer has
/// the name it had.
fn recorded_on<'a>(s: &'a Session, h: &HeldTake) -> Option<(usize, &'a Playlist)> {
    let at = h.playlist?;
    let playlist = s.track(h.track)?.playlists.get(at)?;
    (playlist.name == h.playlist_name).then_some((at, playlist))
}

/// Where held take `h` can still go ([`recorded_on`]). None also when its file is no longer in the
/// session (the clip's source id no longer names its file).
fn destination(s: &Session, h: &HeldTake) -> Option<usize> {
    let (at, _) = recorded_on(s, h)?;
    let file = h.clip.source().is_none_or(|id| h.file.as_deref().map_or(s.source(id).is_some(), |path| names_file(s, id, path)));
    file.then_some(at)
}

/// The edit-locked clips of `playlist` that `range` covers.
fn edit_locked_in(playlist: &Playlist, range: Range) -> impl Iterator<Item = &Clip> {
    playlist.clips.iter().filter(move |c| c.edit_locked && c.start < range.end && c.end() > range.start)
}

/// Add to `names` the name of each clip it lacks.
fn add_names<'a>(names: &mut Vec<String>, clips: impl Iterator<Item = &'a Clip>) {
    for c in clips {
        if !names.contains(&c.name) {
            names.push(c.name.clone());
        }
    }
}

/// The names of the edit-locked clips now under any held take, on the playlists they were recorded
/// on, each once: what the window's question names.
pub fn edit_locked_names_under_held(s: &Session, held: &[HeldTake]) -> Vec<String> {
    let mut names = Vec::new();
    for h in held {
        if let Some((_, p)) = recorded_on(s, h) {
            add_names(&mut names, edit_locked_in(p, h.clip.range()));
        }
    }
    names
}

/// The held takes as `transport.held_takes` lists them: each clip's track, start, end, kind and the
/// edit-locked clips placing it would cut now (the names as they are now: a lock or an Undo since the
/// pass changes what placing would cut).
pub fn held_takes_listed(s: &Session, held: &[HeldTake]) -> Vec<serde_json::Value> {
    held.iter()
        .zip(edit_locked_names_per_clip(s, held))
        .map(|(h, locked)| {
            let kind = if h.clip.source().is_some() { "audio" } else { "midi" };
            serde_json::json!({"track": h.track.0, "start": h.clip.start, "end": h.clip.end(), "kind": kind, "edit_locked": locked})
        })
        .collect()
}

/// For each held clip, the names of the edit-locked clips that placing its take would cut now. None
/// for a take that would be left out: it cuts nothing.
pub(crate) fn edit_locked_names_per_clip(s: &Session, held: &[HeldTake]) -> Vec<Vec<String>> {
    let mut out = Vec::with_capacity(held.len());
    for take in held.chunk_by(same_take) {
        let mut names = Vec::new();
        if take.iter().all(|h| destination(s, h).is_some()) {
            for h in take {
                if let Some((_, p)) = recorded_on(s, h) {
                    add_names(&mut names, edit_locked_in(p, h.clip.range()));
                }
            }
        }
        out.extend(take.iter().map(|_| names.clone()));
    }
    out
}

/// Whether two held clips are of one take on one track, placed together or not at all.
fn same_take(a: &HeldTake, b: &HeldTake) -> bool {
    (a.take, a.track) == (b.take, b.track)
}

/// The edit-locked clips that placing the held takes would cut now, on the playlists they would go
/// to, each once, as (id, start, end). The window compares what it asked about with this before it
/// places them: Undo or a lock may change the clips under a take while the takes stay held.
pub fn edit_locked_under_held(s: &Session, held: &[HeldTake]) -> Vec<(ClipId, Samples, Samples)> {
    let mut under: Vec<(ClipId, Samples, Samples)> = Vec::new();
    for h in held {
        let Some(p) = destination(s, h).and_then(|i| s.track(h.track)?.playlists.get(i)) else { continue };
        under.extend(edit_locked_in(p, h.clip.range()).map(|c| (c.id, c.start, c.end())));
    }
    under.sort_unstable();
    under.dedup();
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
/// The takes placed are no longer held; those left out still are. When every take is left out, the
/// session is not touched, so the command makes no undo step.
pub fn place_held_takes(e: &mut Engine) -> PlacedHeldTakes {
    let held = std::mem::take(&mut e.locked_takes.held);
    let mut out = PlacedHeldTakes::default();
    let mut placeable = Vec::new();
    let mut left = Vec::new();
    for take in held.chunk_by(same_take) {
        match take.iter().map(|h| destination(e.session(), h)).collect::<Option<Vec<usize>>>() {
            Some(playlists) => placeable.push((take, playlists)),
            None => {
                out.left_out += 1;
                left.extend_from_slice(take);
            }
        }
    }
    e.locked_takes.held = left;
    if placeable.is_empty() {
        return out;
    }
    for (take, _) in &placeable {
        e.locked_takes.earlier.extend_from_slice(take);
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

/// Takes back what a pass held over edit-locked clips, for a Cancel Take in its post-roll: held takes are in no step
/// of the pass, so [`Engine::discard_take`] doesn't reach them. `files` are the pass's. Its takes are held no longer,
/// and their files leave the document and those Undo and Redo hold. False, changing nothing, when one of them plays by
/// now: placed on a track, as the room tone or in a plugin.
pub fn discard_held_takes(e: &mut Engine, files: &[PathBuf]) -> bool {
    let files: Vec<PathBuf> = files.iter().map(|path| super::record::take_file(path).0).collect();
    let of_pass = |h: &HeldTake| h.file.as_deref().is_some_and(|file| files.iter().any(|f| super::same_path(f, Path::new(file))));
    let locked = &e.locked_takes;
    let own: Vec<(SourceId, String)> = locked
        .held
        .iter()
        .chain(&locked.earlier)
        .chain(&locked.cleared)
        .filter(|h| of_pass(h))
        .filter_map(|h| h.clip.source().zip(h.file.clone()))
        .collect();
    let in_doc = |s: &Session| -> Vec<SourceId> { own.iter().filter(|(id, file)| names_file(s, *id, file)).map(|(id, _)| *id).collect() };
    let plays = |s: &Session| {
        let here = in_doc(s);
        let on_track = |t: &Track| {
            let mut clips = t.playlists.iter().flat_map(|p| &p.clips).filter_map(Clip::source);
            clips.any(|id| here.contains(&id)) || crate::plugin_sources(t).any(|id| here.contains(&id))
        };
        s.room_tone.is_some_and(|tone| here.contains(&tone.source)) || s.tracks.iter().any(on_track)
    };
    if std::iter::once(e.session()).chain(e.kept_docs()).any(plays) {
        return false;
    }
    let history = e.undo.iter_mut().chain(&mut e.redo).map(|h| (&mut h.doc, &mut h.takes));
    for (doc, takes) in history.chain(std::iter::once((&mut e.doc, &mut e.takes))) {
        let gone = in_doc(doc);
        if gone.is_empty() {
            continue;
        }
        let s = Arc::make_mut(doc);
        s.sources.retain(|src| !gone.contains(&src.id));
        for id in &gone {
            s.pool.remove(*id);
        }
        Arc::make_mut(takes).retain(|t| t.source.is_none_or(|id| !gone.contains(&id)));
    }
    e.locked_takes.held.retain(|h| !of_pass(h));
    e.locked_takes.earlier.retain(|h| !of_pass(h));
    e.locked_takes.cleared.retain(|h| !of_pass(h));
    e.revision = e.revision.wrapping_add(1);
    true
}
