//! Matching alternates: takes recorded over the same range as a clip, from the playlists of the
//! session's tracks (loop passes, repeated passes, copies) and from the take files in the Clip
//! List, which can be swapped into the clip's place or laid out on new playlists or tracks.
//!
//! What matches is set by the Match Criteria, stored with the session:
//! - three checks, each off by default: the same track (Track ID; off = any track of the same
//!   kind, audio or MIDI and instrument), the same track name (the part of a take's name before
//!   its take number, `Vox_03-02` → `Vox`, as recorded takes are named) and the same clip rating;
//! - one choice of where the take must lie: [`Position`]. The default, None, asks only that the
//!   take was recorded over the clip's whole range. There is no tolerance: starts and ends match
//!   to the sample.
//!
//! A clip from a playlist that holds the clip's range is swapped in place, lined up with the clip
//! (the clip keeps its position and length). Any other alternate, and every take file, is placed
//! as it was recorded: a take file as the whole file from its time stamp, the position where its
//! first sample was recorded (for a loop recording, the loop start or the pre-roll start).
//! Files without a time stamp, or not named after a track's takes, never match.
use super::{CommandSpec, always, bad, clip_id};
use crate::{Engine, Result, cmd, edit};
use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipContent, ClipId, Playlist, Session, SourceId, TrackId, TrackKind};
use soundcraft_time::Samples;

/// Session flag: alternates must come from the clip's own track.
pub const TRACK_ID: &str = "matches.track_id";
/// Session flag: alternates must have the clip's track name (the name before the take number).
pub const TRACK_NAME: &str = "matches.track_name";
/// Session flag: alternates must have the clip's rating (a take file counts as unrated).
pub const CLIP_RATING: &str = "matches.clip_rating";
/// Session value: the [`Position`] choice, by its code (absent = None).
pub const POSITION: &str = "matches.position";

/// Where a take must lie, compared with the clip, to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Position {
    /// Wherever it was recorded.
    All,
    /// It starts where the clip starts.
    ClipStart,
    /// It starts and ends where the clip does.
    ClipStartAndEnd,
    /// It lies inside the edit selection (the clip's range when no range is selected).
    WithinSelection,
    /// No extra rule: it was recorded over the clip's whole range.
    #[default]
    None,
}

impl Position {
    /// In the order the Match Criteria dialog lists them.
    pub const EVERY: [Position; 5] = [Position::All, Position::ClipStart, Position::ClipStartAndEnd, Position::WithinSelection, Position::None];

    pub fn id(self) -> &'static str {
        match self {
            Position::All => "all",
            Position::ClipStart => "clip_start",
            Position::ClipStartAndEnd => "clip_start_and_end",
            Position::WithinSelection => "within_selection",
            Position::None => "none",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Position::All => "All",
            Position::ClipStart => "Clip start",
            Position::ClipStartAndEnd => "Clip start and end",
            Position::WithinSelection => "Within selection",
            Position::None => "None",
        }
    }

    pub fn from_id(id: &str) -> Option<Position> {
        Position::EVERY.into_iter().find(|p| p.id() == id)
    }

    fn code(self) -> f64 {
        match self {
            Position::None => 0.0,
            Position::All => 1.0,
            Position::ClipStart => 2.0,
            Position::ClipStartAndEnd => 3.0,
            Position::WithinSelection => 4.0,
        }
    }

    fn from_code(v: f64) -> Position {
        Position::EVERY.into_iter().find(|p| p.code() == v).unwrap_or_default()
    }

    /// Whether a take recorded over `take` (start, end) lies where this choice asks, for a clip
    /// over `clip` and the edit selection `within`.
    fn fits(self, take: (Samples, Samples), clip: (Samples, Samples), within: (Samples, Samples)) -> bool {
        match self {
            Position::All => true,
            Position::ClipStart => take.0 == clip.0,
            Position::ClipStartAndEnd => take == clip,
            Position::WithinSelection => take.0 >= within.0 && take.1 <= within.1,
            Position::None => take.0 <= clip.0 && take.1 >= clip.1,
        }
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "clip.matches", "Matching Alternates", [], None, "{clip} — the clip's matching alternates", always, |e, p| {
            let id = clip_id(p, "clip.matches")?;
            let list = matches(e.session(), id).ok_or_else(|| bad("clip.matches", "no such clip on a track's playlist"))?;
            Ok(json!({"alternates": list.iter().map(Alternate::to_json).collect::<Vec<_>>()}))
        }),
        cmd!(
            "clip.swap_alternate",
            "Swap Alternate",
            [],
            None,
            "{clip, alternate: {clip: id} | {source: id}} — puts a matching alternate in the clip's place",
            always,
            swap
        ),
        cmd!(
            noundo "clip.match_criteria",
            "Match Criteria...",
            [],
            None,
            "{track_id?: bool, track_name?: bool, clip_rating?: bool, position?: all|clip_start|clip_start_and_end|within_selection|none}",
            always,
            criteria
        ),
        cmd!(
            "clip.expand_alternates",
            "Expand Alternates",
            [],
            None,
            "{clip, to: playlists|tracks, name_by?: track|clip|track_and_clip} — copies each matching alternate to a new playlist of the clip's track, or to a new muted track below it",
            always,
            expand
        ),
    ]
}

/// The Match Criteria as the session stores them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Criteria {
    pub track_id: bool,
    pub track_name: bool,
    pub clip_rating: bool,
    pub position: Position,
}

impl Criteria {
    pub fn of(s: &Session) -> Criteria {
        Criteria {
            track_id: s.edit.flags.contains(TRACK_ID),
            track_name: s.edit.flags.contains(TRACK_NAME),
            clip_rating: s.edit.flags.contains(CLIP_RATING),
            position: s.edit.values.get(POSITION).copied().map(Position::from_code).unwrap_or_default(),
        }
    }

    fn to_json(self) -> Value {
        json!({"track_id": self.track_id, "track_name": self.track_name, "clip_rating": self.clip_rating, "position": self.position.id()})
    }
}

/// Where an alternate comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum From {
    /// A clip on another playlist (or another track's playlist).
    Clip { track: TrackId, playlist: String, clip: ClipId },
    /// A whole take file.
    File { source: SourceId },
}

/// One matching alternate of a clip, and what it would give the clip.
#[derive(Debug, Clone, PartialEq)]
pub struct Alternate {
    pub name: String,
    pub from: From,
    pub content: ClipContent,
    /// `None`: in place (the clip keeps its position and length). `Some((start, length))`: the
    /// clip moves to where the alternate was recorded and takes its length.
    pub placed: Option<(Samples, Samples)>,
    /// The clip's own take: listed (first) so the list shows what the clip plays now, but not
    /// swapped in and not expanded.
    pub current: bool,
}

impl Alternate {
    fn to_json(&self) -> Value {
        let mut v = match &self.from {
            From::Clip { track, playlist, clip } => json!({"kind": "clip", "track": track.0, "playlist": playlist, "clip": clip.0}),
            From::File { source } => json!({"kind": "file", "source": source.0}),
        };
        v["name"] = json!(self.name);
        v["current"] = json!(self.current);
        if let ClipContent::Audio { source, offset } = &self.content {
            v["source"] = json!(source.0);
            v["offset"] = json!(offset);
        }
        if let Some((start, length)) = self.placed {
            v["start"] = json!(start);
            v["length"] = json!(length);
        }
        v
    }
}

/// The part of a clip's name before its take number: `Vox_03-02` and `Vox_03` give `Vox`.
pub fn track_name_of(name: &str) -> &str {
    name.rsplit_once('_').filter(|(_, n)| n.starts_with(|c: char| c.is_ascii_digit())).map_or(name, |(base, _)| base)
}

/// Audio, or MIDI and instrument: the kinds whose clips can stand in for each other.
fn same_kind(a: TrackKind, b: TrackKind) -> bool {
    a == b || (a.is_midi() && b.is_midi())
}

/// The track holding `id` on its active playlist, and the clip.
fn clip_on_track(s: &Session, id: ClipId) -> Option<(TrackId, &Clip)> {
    s.find_clip(id)
}

/// The matching alternates of clip `id` (on a track's active playlist), in track and playlist
/// order, then the take files; `None` when there is no such clip.
pub fn matches(s: &Session, id: ClipId) -> Option<Vec<Alternate>> {
    let (tid, clip) = clip_on_track(s, id)?;
    let track = s.track(tid)?;
    let crit = Criteria::of(s);
    let range = (clip.start, clip.end());
    let sel = &s.edit.selection;
    let within = if sel.is_empty() { range } else { (sel.start, sel.end) };
    let name = track_name_of(&clip.name);
    let mut out: Vec<Alternate> = Vec::new();
    let own = own_take_file(s, clip);
    let mut current: Option<Alternate> = None;
    let mut push = |out: &mut Vec<Alternate>, mut alt: Alternate| {
        if own.is_some_and(|o| alt.from == From::File { source: o }) {
            alt.current = true;
            current = Some(alt);
            return;
        }
        let same_as_clip = alt.content == clip.content && alt.placed.is_none_or(|p| p == (clip.start, clip.length));
        if !same_as_clip && !out.iter().any(|a| a.content == alt.content && a.placed == alt.placed) {
            out.push(alt);
        }
    };
    for t in &s.tracks {
        if (crit.track_id && t.id != tid) || !same_kind(t.kind, track.kind) || !t.kind.has_playlist() {
            continue;
        }
        for (i, pl) in t.playlists.iter().enumerate() {
            if t.id == tid && i == t.active_playlist {
                continue;
            }
            for c in &pl.clips {
                if c.is_audio() != clip.is_audio()
                    || !crit.position.fits((c.start, c.end()), range, within)
                    || (crit.track_name && track_name_of(&c.name) != name)
                    || (crit.clip_rating && c.rating != clip.rating)
                {
                    continue;
                }
                let holds = c.start <= clip.start && c.end() >= clip.end();
                let (content, placed) = match &c.content {
                    // Lined up with the clip: the alternate's audio at the clip's start.
                    ClipContent::Audio { source, offset } if holds => {
                        (ClipContent::Audio { source: *source, offset: offset.saturating_add(clip.start - c.start).max(0) }, None)
                    }
                    // MIDI is placed relative to the clip's start, so only a take starting there lines up.
                    other if !c.is_audio() && c.start == clip.start => (other.clone(), None),
                    other => (other.clone(), Some((c.start, c.length))),
                };
                let from = From::Clip { track: t.id, playlist: pl.name.clone(), clip: c.id };
                push(&mut out, Alternate { name: c.name.clone(), from, content, placed, current: false });
            }
        }
    }
    if clip.is_audio() && (!crit.clip_rating || clip.rating == 0) {
        // Take files are named after the track they were recorded on (`<track>_NN`).
        let takes_of = |file: &str| {
            let base = track_name_of(file);
            if crit.track_id { base == track.name } else { s.tracks.iter().any(|t| t.kind == track.kind && t.name == base) }
        };
        for src in &s.sources {
            if src.time_reference == 0 && s.timecode_start != 0 {
                continue;
            }
            if !takes_of(&src.name) || (crit.track_name && track_name_of(&src.name) != name) {
                continue;
            }
            let origin = i64::try_from(src.time_reference).unwrap_or(i64::MAX).saturating_sub(s.timecode_start);
            let frames = i64::try_from(src.frames).unwrap_or(i64::MAX);
            if frames <= 0 || !crit.position.fits((origin, origin.saturating_add(frames)), range, within) {
                continue;
            }
            // The whole file, from where its first sample was recorded.
            let content = ClipContent::Audio { source: src.id, offset: 0 };
            push(
                &mut out,
                Alternate { name: src.name.clone(), from: From::File { source: src.id }, content, placed: Some((origin, frames)), current: false },
            );
        }
    }
    // The clip's own take comes first: its take file when it is one, else the clip itself (a
    // loop pass, an edited or copied clip).
    let current = current.unwrap_or_else(|| Alternate {
        name: clip.name.clone(),
        from: From::Clip { track: tid, playlist: track.playlist().map(|p| p.name.clone()).unwrap_or_default(), clip: clip.id },
        content: clip.content.clone(),
        placed: None,
        current: true,
    });
    out.insert(0, current);
    Some(out)
}

/// The take file that is `clip`'s own take: the file the clip plays, when the file holds only
/// that take. It is known by the file itself, not by where the clip lies, so a take placed later
/// than its file's first sample (a file that starts before its clip) or moved since is still its
/// own. A loop recording's file holds every pass, its clips playing different parts lined up at
/// the same place, so it is no single clip's own take.
fn own_take_file(s: &Session, clip: &Clip) -> Option<SourceId> {
    let ClipContent::Audio { source, offset } = clip.content else { return None };
    let at = clip.start.saturating_sub(offset);
    let one_take = s.tracks.iter().flat_map(|t| &t.playlists).flat_map(|p| &p.clips).all(|c| match c.content {
        ClipContent::Audio { source: other, offset } if other == source => c.start.saturating_sub(offset) == at,
        _ => true,
    });
    one_take.then_some(source)
}

/// The alternate a command's `alternate` param names, among the clip's matches.
fn chosen(cmd: &str, s: &Session, id: ClipId, p: &Value) -> Result<Alternate> {
    let list = matches(s, id).ok_or_else(|| bad(cmd, "no such clip on a track's playlist"))?;
    let want = p.get("alternate").ok_or_else(|| bad(cmd, "`alternate` required: {clip: id} or {source: id}"))?;
    let by_clip = want.get("clip").and_then(Value::as_u64).map(ClipId);
    let by_source = want.get("source").and_then(Value::as_u64).map(SourceId);
    list.into_iter()
        .find(|a| match &a.from {
            From::Clip { clip, .. } => Some(*clip) == by_clip,
            From::File { source } => by_clip.is_none() && Some(*source) == by_source,
        })
        .ok_or_else(|| bad(cmd, "that is not a matching alternate of the clip"))
}

/// `clip` holding the alternate's content and name, moved where the alternate was recorded when
/// it is not swapped in place.
fn apply(clip: &mut Clip, alt: &Alternate) {
    clip.name.clone_from(&alt.name);
    clip.content = alt.content.clone();
    if let Some((start, length)) = alt.placed {
        clip.start = start;
        clip.length = length;
        clip.sync_point = 0;
        clip.gain_env.clear();
        clip.clamp_fades();
    }
}

fn swap(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = clip_id(p, "clip.swap_alternate")?;
    let alt = chosen("clip.swap_alternate", e.session(), id, p)?;
    if alt.current {
        // What the clip plays already: nothing changes, and there is no undo step.
        return Ok(json!({"clip": id.0, "name": alt.name}));
    }
    let s = e.session_mut();
    let (tid, mut clip) = clip_on_track(s, id).map(|(t, c)| (t, c.clone())).ok_or_else(|| bad("clip.swap_alternate", "no such clip"))?;
    if clip.edit_locked {
        return Err(bad("clip.swap_alternate", "the clip is edit-locked"));
    }
    if clip.time_locked && alt.placed.is_some_and(|(start, _)| start != clip.start) {
        return Err(bad("clip.swap_alternate", "the clip is time-locked and that alternate starts elsewhere"));
    }
    apply(&mut clip, &alt);
    if alt.placed.is_none() {
        // In place: the clip keeps its position, length, fades and gain; only what it plays changes.
        if let Some(c) = s.find_clip_mut(id) {
            *c = clip;
        }
    } else {
        // Where it was recorded, over whatever else the playlist holds there.
        if let Some(pl) = s.track_mut(tid).and_then(|t| t.playlist_mut()) {
            pl.clips.retain(|c| c.id != id);
        }
        edit::place_clip(s, tid, clip);
    }
    Ok(json!({"clip": id.0, "name": alt.name}))
}

fn criteria(e: &mut Engine, p: &Value) -> Result<Value> {
    for key in ["track_id", "track_name", "clip_rating"] {
        if p.get(key).is_some_and(|v| !v.is_boolean() && !v.is_null()) {
            return Err(bad("clip.match_criteria", format!("{key} must be true or false")));
        }
    }
    let position = match p.get("position") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .and_then(Position::from_id)
                .ok_or_else(|| bad("clip.match_criteria", "position must be all, clip_start, clip_start_and_end, within_selection or none"))?,
        ),
    };
    let s = e.session_mut();
    for (key, flag) in [("track_id", TRACK_ID), ("track_name", TRACK_NAME), ("clip_rating", CLIP_RATING)] {
        match p.get(key).and_then(Value::as_bool) {
            Some(true) => {
                s.edit.flags.insert(flag.into());
            }
            Some(false) => {
                s.edit.flags.remove(flag);
            }
            None => {}
        }
    }
    match position {
        Some(Position::None) => {
            s.edit.values.remove(POSITION);
        }
        Some(pos) => {
            s.edit.values.insert(POSITION.into(), pos.code());
        }
        None => {}
    }
    Ok(Criteria::of(s).to_json())
}

fn expand(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = clip_id(p, "clip.expand_alternates")?;
    let to_tracks = match p.get("to").and_then(Value::as_str) {
        Some("playlists") => false,
        Some("tracks") => true,
        _ => return Err(bad("clip.expand_alternates", "`to` must be playlists or tracks")),
    };
    let name_by = match p.get("name_by") {
        None | Some(Value::Null) => "track",
        Some(v) => v
            .as_str()
            .filter(|n| ["track", "clip", "track_and_clip"].contains(n))
            .ok_or_else(|| bad("clip.expand_alternates", "`name_by` must be track, clip or track_and_clip"))?,
    };
    let mut list = matches(e.session(), id).ok_or_else(|| bad("clip.expand_alternates", "no such clip on a track's playlist"))?;
    // The clip's own take stays where it is: only the others are expanded.
    list.retain(|a| !a.current);
    if list.is_empty() {
        return Err(bad("clip.expand_alternates", "the clip has no matching alternates"));
    }
    let s = e.session_mut();
    let Some((tid, clip)) = clip_on_track(s, id).map(|(t, c)| (t, c.clone())) else {
        return Err(bad("clip.expand_alternates", "no such clip"));
    };
    let mut made = Vec::new();
    for (k, alt) in list.iter().enumerate() {
        let mut copy = clip.clone();
        copy.id = s.new_clip_id();
        apply(&mut copy, alt);
        if to_tracks {
            let Some(idx) = s.track_index(tid) else { break };
            let Some(mut nt) = s.tracks.get(idx).cloned() else { break };
            nt.id = TrackId(s.alloc());
            let name = match name_by {
                "clip" => alt.name.clone(),
                "track_and_clip" => format!("{}.{}", nt.name, alt.name),
                _ => format!("{}.{:02}", nt.name, k + 1),
            };
            nt.name = s.unique_track_name(&name);
            // A copy of the track (inserts, sends, input, output, automation) holding only the
            // alternate, muted so it does not play on top of the original.
            nt.playlists = vec![Playlist { name: nt.name.clone(), clips: vec![copy] }];
            nt.active_playlist = 0;
            nt.mixer.mute = true;
            nt.mixer.record_arm = false;
            nt.mixer.solo = false;
            nt.mixer.input_monitor = false;
            made.push(nt.id.0);
            // Each straight below the original, so the last made is the top one: the numbers
            // run down from the highest.
            s.tracks.insert((idx + 1).min(s.tracks.len()), nt);
        } else if let Some(t) = s.track_mut(tid) {
            // The active playlist stays: each alternate goes to a playlist of its own.
            let name = format!("{}.{:02}", t.name, t.playlists.len() + 1);
            t.playlists.push(Playlist { name: name.clone(), clips: vec![copy] });
            made.push(t.playlists.len() as u64 - 1);
        }
    }
    Ok(if to_tracks { json!({"tracks": made}) } else { json!({"playlists": made}) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::add_recording;
    use std::path::{Path, PathBuf};

    fn write_take(path: &Path, frames: usize) {
        let mut bytes = craft_audio::wav_float_header(48_000, 1, frames as u64).unwrap();
        bytes.extend((0..frames).flat_map(|i| (i as f32 / frames as f32 - 0.5).to_le_bytes()));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn armed(e: &mut Engine, name: &str) -> TrackId {
        let id = e.execute("track.new", &json!({"name": name, "format": "mono"})).unwrap()["tracks"][0].as_u64().unwrap();
        TrackId(id)
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("soundcraft-alternates-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn active_clip(e: &Engine, t: TrackId) -> Clip {
        e.session().track(t).unwrap().clips()[0].clone()
    }

    /// The clip's alternates other than its own take.
    fn others(s: &Session, clip: ClipId) -> Vec<Alternate> {
        matches(s, clip).unwrap().into_iter().filter(|a| !a.current).collect()
    }

    fn placed(list: &[Alternate]) -> Vec<(String, Samples, Option<(Samples, Samples)>)> {
        list.iter()
            .map(|a| match &a.content {
                ClipContent::Audio { offset, .. } => (a.name.clone(), *offset, a.placed),
                _ => (a.name.clone(), -1, a.placed),
            })
            .collect()
    }

    /// Three Loop Record passes (one take file, one playlist per pass): the pass on the active
    /// playlist matches the other two passes, lined up with it, and the whole take file, placed
    /// from where it was recorded. Swapping a pass in is in place and one undo step.
    #[test]
    fn loop_passes_are_matching_alternates_and_swap_in_place() {
        let d = dir("loop");
        let path = d.join("Audio Files/Vox_01.wav");
        write_take(&path, 1_050);
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        add_recording(&mut e, 1_000, vec![(vox, path)], Some(400));
        let clip = active_clip(&e, vox);
        assert_eq!((clip.start, clip.length, clip.source_offset()), (1_000, 250, 800), "the last pass is on the active playlist");
        let list = others(e.session(), clip.id);
        assert_eq!(
            placed(&list),
            vec![("Vox_01".into(), 0, None), ("Vox_01".into(), 400, None), ("Vox_01".into(), 0, Some((1_000, 1_050)))],
            "two passes in place, then the whole file"
        );
        assert!(matches!(list[0].from, From::Clip { ref playlist, .. } if playlist == "Vox"));
        assert!(matches!(list[2].from, From::File { .. }));
        let from = match list[1].from {
            From::Clip { clip, .. } => clip,
            From::File { .. } => panic!("a clip"),
        };
        let out = e.execute("clip.match_criteria", &json!({})).unwrap();
        assert_eq!(out, json!({"track_id": false, "track_name": false, "clip_rating": false, "position": "none"}), "defaults");
        e.execute("clip.swap_alternate", &json!({"clip": clip.id.0, "alternate": {"clip": from.0}})).unwrap();
        let now = active_clip(&e, vox);
        assert_eq!((now.id, now.start, now.length, now.source_offset()), (clip.id, 1_000, 250, 400), "in place, the second pass");
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(active_clip(&e, vox).source_offset(), 800, "one undo puts the take back");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Choosing the whole take file places the entire file from where it was recorded (the loop
    /// start), not only its part under the clip; one undo puts the clip back.
    #[test]
    fn the_whole_file_alternate_places_the_entire_file_from_the_loop_start() {
        let d = dir("whole");
        let path = d.join("Audio Files/Vox_01.wav");
        write_take(&path, 1_050);
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        add_recording(&mut e, 1_000, vec![(vox, path)], Some(400));
        let clip = active_clip(&e, vox);
        let source = matches(e.session(), clip.id)
            .unwrap()
            .into_iter()
            .find_map(|a| match a.from {
                From::File { source } => Some(source),
                From::Clip { .. } => None,
            })
            .expect("the whole file is listed");
        e.execute("clip.swap_alternate", &json!({"clip": clip.id.0, "alternate": {"source": source.0}})).unwrap();
        let clips = e.session().track(vox).unwrap().clips().to_vec();
        assert_eq!(clips.len(), 1);
        assert_eq!((clips[0].id, clips[0].start, clips[0].length, clips[0].source_offset()), (clip.id, 1_000, 1_050, 0));
        e.execute("edit.undo", &json!({})).unwrap();
        let back = active_clip(&e, vox);
        assert_eq!((back.start, back.length, back.source_offset()), (1_000, 250, 800));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The position choice: Clip start and end needs both ends to meet to the sample (there is no
    /// tolerance); Clip start only the start; Within selection keeps takes inside the edit
    /// selection; All lists takes wherever they were recorded, placed as recorded.
    #[test]
    fn the_position_choice_narrows_and_widens_the_matches() {
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        let s = e.session_mut();
        let src = SourceId(s.alloc());
        let put = |s: &mut Session, name: &str, start: Samples, length: Samples, new_playlist: bool| {
            // Each take a different part of the file, so none plays what the clip plays.
            let offset = 10 * Samples::from(name.as_bytes()[name.len() - 1] - b'0');
            let id = s.new_clip_id();
            let tr = s.track_mut(vox).unwrap();
            if new_playlist {
                tr.playlists.push(Playlist::new(format!("{}.{:02}", tr.name, tr.playlists.len() + 1)));
            }
            let last = tr.playlists.len() - 1;
            tr.playlists[last].clips.push(Clip::audio(id, name, src, offset, start, length));
            id
        };
        let main = put(s, "Vox_01", 1_000, 1_000, false);
        put(s, "Vox_02", 1_000, 1_000, true); // same range
        put(s, "Vox_03", 1_000, 1_500, true); // same start, longer
        put(s, "Vox_04", 500, 2_000, true); // holds the clip, earlier start
        put(s, "Vox_05", 5_000, 1_000, true); // elsewhere
        s.track_mut(vox).unwrap().active_playlist = 0;
        let names = |e: &Engine| others(e.session(), main).into_iter().map(|a| a.name).collect::<Vec<_>>();
        assert_eq!(names(&e), vec!["Vox_02", "Vox_03", "Vox_04"], "None: recorded over the clip's range");
        e.execute("clip.match_criteria", &json!({"position": "clip_start"})).unwrap();
        assert_eq!(names(&e), vec!["Vox_02", "Vox_03"]);
        e.execute("clip.match_criteria", &json!({"position": "clip_start_and_end"})).unwrap();
        assert_eq!(names(&e), vec!["Vox_02"]);
        e.execute("clip.match_criteria", &json!({"position": "within_selection"})).unwrap();
        assert_eq!(names(&e), vec!["Vox_02"], "no range selected: within the clip's range");
        e.session_mut().edit.selection = soundcraft_time::Range::new(0, 3_000);
        assert_eq!(names(&e), vec!["Vox_02", "Vox_03", "Vox_04"]);
        e.execute("clip.match_criteria", &json!({"position": "all"})).unwrap();
        let list = others(e.session(), main);
        assert_eq!(list.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), vec!["Vox_02", "Vox_03", "Vox_04", "Vox_05"]);
        assert_eq!(list[3].placed, Some((5_000, 1_000)), "a take recorded elsewhere is placed where it was recorded");
        assert!(e.execute("clip.match_criteria", &json!({"position": "nearby"})).is_err());
        assert!(e.execute("clip.match_criteria", &json!({"tolerance_ms": 4.0})).is_ok(), "unknown keys are ignored");
        assert!(!e.session().edit.values.keys().any(|k| k.contains("tolerance")), "there is no tolerance");
        assert!(e.execute("clip.match_criteria", &json!({"track_id": "yes"})).is_err());
    }

    /// Two passes recorded over the same range one after the other: the second replaces the
    /// first on the playlist, and the first take's file is its matching alternate, placed whole
    /// from where it was recorded (its pre-roll start).
    #[test]
    fn an_earlier_take_file_over_the_same_range_is_a_matching_alternate() {
        let d = dir("repeat");
        let (first, second) = (d.join("Audio Files/Vox_01.wav"), d.join("Audio Files/Vox_02.wav"));
        write_take(&first, 1_500);
        write_take(&second, 1_000);
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        // The first pass started 500 samples earlier (a pre-roll), the second at the range.
        add_recording(&mut e, 500, vec![(vox, first)], None);
        add_recording(&mut e, 1_000, vec![(vox, second)], None);
        let clips: Vec<_> = e.session().track(vox).unwrap().clips().iter().map(|c| (c.name.clone(), c.start, c.length)).collect();
        assert_eq!(clips, vec![("Vox_01".into(), 500, 500), ("Vox_02".into(), 1_000, 1_000)]);
        let clip = e.session().track(vox).unwrap().clips()[1].clone();
        let list = others(e.session(), clip.id);
        assert_eq!(placed(&list), vec![("Vox_01".into(), 0, Some((500, 1_500)))]);
        let source = match list[0].from {
            From::File { source } => source,
            From::Clip { .. } => panic!("a file"),
        };
        e.execute("clip.swap_alternate", &json!({"clip": clip.id.0, "alternate": {"source": source.0}})).unwrap();
        let now: Vec<_> =
            e.session().track(vox).unwrap().clips().iter().map(|c| (c.id, c.name.clone(), c.source_offset(), c.start, c.length)).collect();
        assert_eq!(now, vec![(clip.id, "Vox_01".into(), 0, 500, 1_500)], "the whole file, over the first clip's remains");
        e.execute("edit.undo", &json!({})).unwrap();
        // A file not named after the track's takes, or without the range, never matches.
        assert!(e.execute("clip.swap_alternate", &json!({"clip": clip.id.0, "alternate": {"source": 999}})).is_err());
        // The time stamps are saved with the session.
        let back = Session::from_json(&e.session().to_json().unwrap()).unwrap();
        assert_eq!(others(&back, clip.id).len(), 1, "after a save and open");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Alternates come from any track of the same kind unless Track ID is on; Track name keeps
    /// only the clip's track name; Clip rating only the clip's rating (take files count as unrated).
    #[test]
    fn track_id_track_name_and_clip_rating_narrow_the_matches() {
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        let gtr = armed(&mut e, "Gtr");
        let s = e.session_mut();
        let src = s.alloc();
        s.sources.push(soundcraft_model::Source {
            id: SourceId(src),
            name: "Vox_01".into(),
            path: String::new(),
            channels: 1,
            frames: 10_000,
            sample_rate: 48_000,
            format: soundcraft_model::FileFormat::Wav,
            media_identity: None,
            original_media_identity: None,
            reference: Default::default(),
            time_reference: 0,
            unsaved: false,
        });
        let put = |s: &mut Session, t: TrackId, name: &str, offset: Samples, new_playlist: bool, rating: u8| {
            let id = s.new_clip_id();
            let tr = s.track_mut(t).unwrap();
            if new_playlist {
                tr.playlists.push(Playlist::new(format!("{}.{:02}", tr.name, tr.playlists.len() + 1)));
            }
            let last = tr.playlists.len() - 1;
            let mut c = Clip::audio(id, name, SourceId(src), offset, 2_000, 1_000);
            c.rating = rating;
            tr.playlists[last].clips.push(c);
            id
        };
        let main = put(s, vox, "Vox_01", 0, false, 3);
        put(s, vox, "Vox_01", 100, true, 3);
        put(s, vox, "Keys_04", 200, true, 0);
        put(s, gtr, "Gtr_02", 300, false, 3);
        // The active playlists stay the first.
        s.track_mut(vox).unwrap().active_playlist = 0;
        let names = |e: &Engine| others(e.session(), main).into_iter().map(|a| a.name).collect::<Vec<_>>();
        // Defaults: any track of the same kind; the file Vox_01 (stamped at 0) is the whole file.
        assert_eq!(names(&e), vec!["Vox_01", "Keys_04", "Gtr_02", "Vox_01"]);
        e.execute("clip.match_criteria", &json!({"track_id": true})).unwrap();
        assert_eq!(names(&e), vec!["Vox_01", "Keys_04", "Vox_01"]);
        e.execute("clip.match_criteria", &json!({"track_name": true})).unwrap();
        assert_eq!(names(&e), vec!["Vox_01", "Vox_01"]);
        e.execute("clip.match_criteria", &json!({"track_id": false, "track_name": false, "clip_rating": true})).unwrap();
        assert_eq!(names(&e), vec!["Vox_01", "Gtr_02"], "rated 3 like the clip; the file is unrated");
    }

    /// Expand Alternates copies each alternate to a new playlist of the clip's track (the active
    /// playlist stays), or to a new track: each straight below the original, so they read
    /// `<track>.NN` counting down; a copy of the track (inserts, sends, input, output,
    /// automation), muted. Each expand is one undo step.
    #[test]
    fn alternates_expand_to_new_playlists_and_to_new_muted_tracks() {
        let d = dir("expand");
        let path = d.join("Audio Files/Vox_01.wav");
        write_take(&path, 1_050);
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        add_recording(&mut e, 1_000, vec![(vox, path)], Some(400));
        e.session_mut().track_mut(vox).unwrap().automation.push(soundcraft_model::AutomationLane::new(soundcraft_model::AutoParam::Volume));
        let clip = active_clip(&e, vox);
        let before = e.session().track(vox).unwrap().playlists.len();
        let out = e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "playlists"})).unwrap();
        assert_eq!(out, json!({"playlists": [3, 4, 5]}));
        let t = e.session().track(vox).unwrap();
        assert_eq!(t.playlists.len(), before + 3);
        assert_eq!(t.active_playlist, 2, "the active playlist stays");
        let copies: Vec<_> =
            t.playlists[3..].iter().map(|p| (p.name.as_str(), p.clips[0].start, p.clips[0].length, p.clips[0].source_offset())).collect();
        assert_eq!(copies, vec![("Vox.04", 1_000, 250, 0), ("Vox.05", 1_000, 250, 400), ("Vox.06", 1_000, 1_050, 0)]);
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(e.session().track(vox).unwrap().playlists.len(), before);

        let tracks = e.session().tracks.len();
        let out = e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "tracks"})).unwrap();
        assert_eq!(out["tracks"].as_array().unwrap().len(), 3);
        let s = e.session();
        let orig = s.track(vox).unwrap();
        assert_eq!(s.tracks.len(), tracks + 3);
        let at = s.track_index(vox).unwrap();
        let made: Vec<_> = s.tracks[at + 1..at + 4]
            .iter()
            .map(|t| (t.name.as_str(), t.playlists.len(), t.clips()[0].source_offset(), t.clips()[0].length, t.mixer.mute))
            .collect();
        assert_eq!(made, vec![("Vox.03", 1, 0, 1_050, true), ("Vox.02", 1, 400, 250, true), ("Vox.01", 1, 0, 250, true)]);
        for t in &s.tracks[at + 1..at + 4] {
            assert_eq!((&t.mixer.inserts, &t.mixer.sends, &t.automation), (&orig.mixer.inserts, &orig.mixer.sends, &orig.automation));
            assert_eq!((&t.mixer.input, &t.mixer.output), (&orig.mixer.input, &orig.mixer.output));
            assert!(!t.mixer.record_arm);
        }
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(e.session().tracks.len(), tracks, "one undo step removes them all");

        let out = e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "tracks", "name_by": "clip"})).unwrap();
        let named: Vec<_> =
            out["tracks"].as_array().unwrap().iter().map(|t| e.session().track(TrackId(t.as_u64().unwrap())).unwrap().name.clone()).collect();
        assert_eq!(named, vec!["Vox_01", "Vox_01 1", "Vox_01 2"]);
        e.execute("edit.undo", &json!({})).unwrap();
        let out = e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "tracks", "name_by": "track_and_clip"})).unwrap();
        let first = TrackId(out["tracks"][0].as_u64().unwrap());
        assert_eq!(e.session().track(first).unwrap().name, "Vox.Vox_01");
        assert!(e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "lanes"})).is_err());
        assert!(e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "tracks", "name_by": "colour"})).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Three normal passes over one range, each its own take file a little longer than the clip
    /// (the pass runs on past the range end): the clip's own take file is listed first and marked
    /// current, the two earlier files are the alternates. Choosing the current one changes
    /// nothing; expanding makes one playlist or track per other take, never the current one.
    #[test]
    fn the_current_take_is_listed_as_current_and_not_expanded() {
        let d = dir("current");
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        let punch = soundcraft_time::Range::new(1_000, 2_000);
        for n in 1..=3 {
            let path = d.join(format!("Audio Files/Vox_0{n}.wav"));
            write_take(&path, 1_100);
            let plan = crate::io::Recording { start: 1_000, pass: None, punch: Some(punch), placement_offset: 0, rate: 48_000, takes: Vec::new() };
            crate::io::place_recording(&mut e, &plan, vec![(vox, path)]);
        }
        let clip = active_clip(&e, vox);
        assert_eq!((clip.name.as_str(), clip.start, clip.length), ("Vox_03", 1_000, 1_000));
        let list = matches(e.session(), clip.id).unwrap();
        let shown: Vec<_> = list.iter().map(|a| (a.name.as_str(), a.current)).collect();
        assert_eq!(shown, vec![("Vox_03", true), ("Vox_01", false), ("Vox_02", false)], "the clip's own take first, marked");
        let out = e.execute("clip.matches", &json!({"clip": clip.id.0})).unwrap();
        assert_eq!(out["alternates"][0]["current"], json!(true));
        assert_eq!(out["alternates"][1]["current"], json!(false));
        let own = match list[0].from {
            From::File { source } => source,
            From::Clip { .. } => panic!("its own take file"),
        };
        let undo = e.undo_label().map(str::to_owned);
        e.execute("clip.swap_alternate", &json!({"clip": clip.id.0, "alternate": {"source": own.0}})).unwrap();
        assert_eq!(active_clip(&e, vox), clip, "choosing the current take changes nothing");
        assert_eq!(e.undo_label().map(str::to_owned), undo, "and makes no undo step");
        let out = e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "playlists"})).unwrap();
        assert_eq!(out["playlists"].as_array().unwrap().len(), 2);
        e.execute("edit.undo", &json!({})).unwrap();
        let tracks = e.session().tracks.len();
        let out = e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "tracks"})).unwrap();
        assert_eq!(out["tracks"].as_array().unwrap().len(), 2);
        let s = e.session();
        let at = s.track_index(vox).unwrap();
        let made: Vec<_> = s.tracks[at + 1..].iter().map(|t| (t.name.as_str(), t.clips()[0].name.as_str())).collect();
        assert_eq!(made, vec![("Vox.02", "Vox_02"), ("Vox.01", "Vox_01")]);
        assert_eq!(s.tracks.len(), tracks + 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The clip's own take is known by its file, not by where the clip lies: moved off where it
    /// was recorded, the clip still lists its own take file once, as current, and expanding
    /// leaves it out.
    #[test]
    fn a_moved_take_still_lists_its_own_file_once() {
        let d = dir("moved");
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        for n in 1..=2 {
            let path = d.join(format!("Audio Files/Vox_0{n}.wav"));
            write_take(&path, 1_500);
            add_recording(&mut e, 1_000, vec![(vox, path)], None);
        }
        let id = active_clip(&e, vox).id;
        let moved = e.session_mut().find_clip_mut(id).unwrap();
        (moved.start, moved.length) = (1_100, 1_000);
        let list = matches(e.session(), id).unwrap();
        let shown: Vec<_> = list.iter().map(|a| (a.name.as_str(), a.current)).collect();
        assert_eq!(shown, vec![("Vox_02", true), ("Vox_01", false)], "its own file once, as current");
        assert!(matches!(list[0].from, From::File { .. }));
        let out = e.execute("clip.expand_alternates", &json!({"clip": id.0, "to": "playlists"})).unwrap();
        assert_eq!(out["playlists"].as_array().unwrap().len(), 1, "only the other take");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Takes placed with a placement offset (each file starts 64 samples before its clip): the
    /// clip lists its own take once, as current; another pass's file is placed from where its
    /// first sample was recorded, so swapping it in or expanding it keeps the audio where it was
    /// recorded.
    #[test]
    fn takes_with_a_placement_offset_keep_their_alignment() {
        let d = dir("offset");
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        let punch = soundcraft_time::Range::new(1_000, 2_000);
        for n in 1..=3 {
            let path = d.join(format!("Audio Files/Vox_0{n}.wav"));
            write_take(&path, 1_100);
            let plan = crate::io::Recording { start: 1_000, pass: None, punch: Some(punch), placement_offset: 64, rate: 48_000, takes: Vec::new() };
            crate::io::place_recording(&mut e, &plan, vec![(vox, path)]);
        }
        let clip = active_clip(&e, vox);
        assert_eq!((clip.name.as_str(), clip.start, clip.length, clip.source_offset()), ("Vox_03", 1_000, 1_000, 64));
        let list = matches(e.session(), clip.id).unwrap();
        let shown: Vec<_> = list.iter().map(|a| (a.name.as_str(), a.current, a.placed)).collect();
        assert_eq!(
            shown,
            vec![("Vox_03", true, Some((936, 1_100))), ("Vox_01", false, Some((936, 1_100))), ("Vox_02", false, Some((936, 1_100)))],
            "its own take once; every file from its first sample"
        );
        let first = match list[1].from {
            From::File { source } => source,
            From::Clip { .. } => panic!("a file"),
        };
        e.execute("clip.swap_alternate", &json!({"clip": clip.id.0, "alternate": {"source": first.0}})).unwrap();
        let now = active_clip(&e, vox);
        assert_eq!(
            (now.name.as_str(), now.start, now.length, now.source_offset()),
            ("Vox_01", 936, 1_100, 0),
            "the file's audio where it was recorded"
        );
        e.execute("edit.undo", &json!({})).unwrap();
        let out = e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "tracks"})).unwrap();
        let made: Vec<_> = out["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                let c = &e.session().track(TrackId(t.as_u64().unwrap())).unwrap().clips()[0];
                (c.name.clone(), c.start - c.source_offset())
            })
            .collect();
        assert_eq!(made, vec![("Vox_01".into(), 936), ("Vox_02".into(), 936)], "the other two, lined up as recorded");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A loop pass's own pass is listed first and marked current; the other passes and the whole
    /// file (which holds every pass, the current one too) are the alternates, and all of them expand.
    #[test]
    fn the_current_loop_pass_is_listed_as_current_and_the_whole_file_expands() {
        let d = dir("current-loop");
        let path = d.join("Audio Files/Vox_01.wav");
        write_take(&path, 1_050);
        let mut e = Engine::default();
        let vox = armed(&mut e, "Vox");
        add_recording(&mut e, 1_000, vec![(vox, path)], Some(400));
        let clip = active_clip(&e, vox);
        let list = matches(e.session(), clip.id).unwrap();
        let shown: Vec<_> = list.iter().map(|a| (a.current, a.placed, matches!(a.from, From::File { .. }))).collect();
        assert_eq!(shown, vec![(true, None, false), (false, None, false), (false, None, false), (false, Some((1_000, 1_050)), true)]);
        assert!(matches!(list[0].from, From::Clip { clip: c, .. } if c == clip.id));
        let undo = e.undo_label().map(str::to_owned);
        e.execute("clip.swap_alternate", &json!({"clip": clip.id.0, "alternate": {"clip": clip.id.0}})).unwrap();
        assert_eq!((active_clip(&e, vox), e.undo_label().map(str::to_owned)), (clip.clone(), undo));
        let out = e.execute("clip.expand_alternates", &json!({"clip": clip.id.0, "to": "tracks"})).unwrap();
        assert_eq!(out["tracks"].as_array().unwrap().len(), 3, "two passes and the whole file");
        let _ = std::fs::remove_dir_all(&d);
    }
}
