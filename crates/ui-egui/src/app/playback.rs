use super::audio::{age_meters, feed_meter};
use super::plugins::failed_plugin_status;
use super::{Gesture, MainWindow, MeterDisplay, Range, Samples, SoundApp, TrackId, TransportRequest, json};
use crate::TakeTail;

/// Whether another automation-write pass is due: the transport moved at least
/// `step` since `last` in either direction. `last == i64::MIN` marks "never
/// written", so the first pass after (re)start is always due. Saturating
/// arithmetic keeps restarts and loop wraps overflow-free: the previous
/// `(pos - last).abs()` panicked in debug builds on the first playing frame,
/// when `last` is still `i64::MIN`.
pub(crate) fn automation_step_due(pos: Samples, last: Samples, step: Samples) -> bool {
    last == i64::MIN || pos.saturating_sub(last) >= step || last.saturating_sub(pos) >= step
}

/// The status line when Record during playback finds only audio tracks to punch in and no punch
/// mode is on (Normal, Loop or Destructive Record).
const PUNCH_RECORDING_OFF: &str =
    "Punch Recording is off: Record during playback does not punch in audio tracks. Turn on Options › Punch Recording, or record from a selection.";

/// The status line when TrackPunch is the Record mode and no audio track is TrackPunch-enabled:
/// the pass does not start.
const NO_TRACKPUNCH_TRACK: &str = "No tracks are record-enabled for TrackPunch";

/// The status line when Record during playback punches in the MIDI tracks only, because no punch
/// mode is on (Normal, Loop or Destructive Record).
const PUNCH_RECORDING_MIDI_ONLY: &str =
    "Punch Recording is off: only the MIDI tracks punch in. Turn on Options › Punch Recording to punch in audio tracks too.";

/// A record pass with Options › Punch Recording on. The take files record from the start of the
/// pass to Stop; each punch in and out only marks a range of them, and at Stop every punch becomes
/// a clip cut from those files, all in one undo step.
#[derive(Debug, Default)]
pub(crate) struct PunchPass {
    /// The punches made so far, as timeline ranges, in order.
    pub(crate) punches: Vec<Range>,
    /// Where the punch under way started.
    pub(crate) open: Option<Samples>,
    /// The undo history's serial right after this pass last placed clips: a later part of the
    /// pass joins that step while nothing else has changed the history since.
    joined: Option<u64>,
    /// TrackPunch: each recorded track's own punches and the one it has under way. A track
    /// records while the transport is punched in and the track is record-enabled (all tracks here
    /// are TrackPunch-enabled).
    pub(crate) tracks: Option<Vec<TrackPunches>>,
}

/// One track's punches in a TrackPunch pass.
#[derive(Debug, Clone)]
pub(crate) struct TrackPunches {
    pub(crate) track: TrackId,
    pub(crate) punches: Vec<Range>,
    pub(crate) open: Option<Samples>,
}

/// How a track's Record button shows in TrackPunch mode. The tooltip stays the same in every
/// state; the accessible name says which one it is ([`Self::label`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackPunchLook {
    /// Grey: not TrackPunch-enabled, so the track does not record.
    Off,
    /// Steady blue: TrackPunch-enabled only. The track does not record until it is record-enabled
    /// too.
    Enabled,
    /// Blinking red and blue: record-enabled and TrackPunch-enabled; the track records as soon as
    /// the transport records.
    Armed,
    /// Solid red: the track is recording.
    Recording,
}

impl TrackPunchLook {
    /// The state's part of the button's accessible name (source text, to translate).
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Off => "TrackPunch off",
            Self::Enabled => "TrackPunch enabled",
            Self::Armed => "record-enabled and TrackPunch enabled",
            Self::Recording => "recording",
        }
    }
}

/// Whether TrackPunch or DestructivePunch is the Record mode: tracks are punched one by one with
/// their Record buttons.
fn trackpunch_mode(edit: &soundcraft_model::EditState) -> bool {
    edit.record_mode == "trackpunch" || destructive_punch_mode(edit)
}

/// Whether DestructivePunch is the Record mode: the punches are written into each track's file.
fn destructive_punch_mode(edit: &soundcraft_model::EditState) -> bool {
    edit.flag("options.destructive_punch")
}

/// The crossfade a DestructivePunch writes at each edge of a punch, in seconds.
const DESTRUCTIVE_PUNCH_CROSSFADE: f64 = 0.010;

/// Each track's punches of a TrackPunch pass, the one under way closed at `stop` when given (left
/// out otherwise).
fn track_punch_list(tracks: &[TrackPunches], stop: Option<Samples>) -> Vec<(TrackId, Vec<Range>)> {
    tracks
        .iter()
        .map(|t| {
            let open = t.open.zip(stop).map(|(from, to)| Range::new(from, to.max(from)));
            (t.track, t.punches.iter().copied().chain(open).collect())
        })
        .collect()
}

/// How recording ended for a punch pass, kept while a punch's tail is taken in: whether a punch
/// (or another pass) was recording, the punch pass if any, and its punch under way closed where
/// the pass stopped.
pub(crate) struct PassEnd {
    pub(crate) was_recording: bool,
    pub(crate) pass: Option<PunchPass>,
    pub(crate) closed: Option<Range>,
}

impl SoundApp {
    pub fn is_playing(&self) -> bool {
        self.engine.transport.playing
    }

    /// Why the last Record press did nothing, for a few seconds and while it still holds.
    pub(crate) fn record_hint(&self) -> Option<&'static str> {
        let (at, why) = self.record_hint?;
        let fresh = self.last_frame.unwrap_or_default() - at < 4.0;
        (fresh && !self.engine.session().tracks.iter().any(|t| t.mixer.record_arm)).then_some(why)
    }

    /// Current transport position (playhead while playing, else the edit insertion).
    pub fn position(&self) -> Samples {
        if self.engine.transport.playing { self.engine.transport.position } else { self.engine.session().edit.selection.start }
    }

    fn start_play(&mut self, from: Samples, end: Option<Samples>, looped: Option<Range>) {
        if self.refuse_unready_destructive_punch() {
            return;
        }
        // The new pass's playback would be taken for the stopped punch's.
        self.settle_take_tail();
        if let Some(p) = &self.player {
            p.update_session(self.engine.session_arc());
            // One round for both places: a second call would replace the first one's cues.
            match looped {
                Some(l) => soundcraft_mix::cue_streams(self.engine.session(), &[from, l.start]),
                None => soundcraft_mix::cue_streams(self.engine.session(), &[from]),
            }
            p.play(from, end, looped);
        } else {
            self.sim = Some((from, end, looped));
        }
        // The loop as the audio engine takes it: a range too short to loop is played once.
        self.play_loop = looped.filter(|l| soundcraft_playback::loops(*l));
        self.engine.transport.playing = true;
        self.engine.transport.position = from;
        self.last_write_at = i64::MIN;
        // A fresh start resumes the playhead follow: clear a manual hold and
        // re-sync the follow tracker so the current view is not mistaken for
        // an outside move on the first frame.
        self.edit_layout.follow_hold = false;
        self.edit_layout.last_scroll = self.engine.session().edit.zoom.scroll;
        self.edit_layout.last_follow_to = None;
        self.begin_punch_pass(from);
    }

    /// Starts a punch pass when playback starts from `from` with Options › Punch Recording on: the
    /// record-enabled audio tracks record from here on in the background, so a punch made later
    /// cuts its clip from this pass's file. Without an input to record from, the first punch arms
    /// it instead. A loop played round has no single timeline position per sample of the file,
    /// so it is not recorded in the background.
    ///
    /// In TrackPunch the TrackPunch-enabled audio tracks record in the background instead, whether
    /// record-enabled or not, so any of them can be punched in on its own later in the pass.
    fn begin_punch_pass(&mut self, from: Samples) {
        let edit = &self.engine.session().edit;
        let (quickpunch, trackpunch) = (edit.quickpunch, trackpunch_mode(edit));
        if !(quickpunch || trackpunch)
            || self.engine.transport.recording
            || self.take_plan.is_some()
            || self.punch_pass.is_some()
            || self.play_loop.is_some()
        {
            return;
        }
        self.punch_pass = Some(PunchPass { tracks: trackpunch.then(Vec::new), ..PunchPass::default() });
        self.engine.transport.punch_pass = true;
        let audio = if trackpunch {
            !self.trackpunch_takers().is_empty()
        } else {
            self.engine.session().tracks.iter().any(|t| t.mixer.record_arm && !t.inactive && !t.kind.is_midi())
        };
        if !audio {
            return;
        }
        self.ensure_input();
        if let Ok(takes) = self.arm_recorder() {
            self.lost_shown = 0;
            self.record_start = from;
            self.punch = None;
            // The take's first sample is captured now: the output stamps the pass here too, so
            // the two moments that place the take come from the same callbacks. A stamp taken
            // at a punch, seconds later, would carry that callback's timing error into every clip.
            if let Some(p) = &self.player {
                p.begin_record_pass();
            }
            self.plan_recording(takes, None);
        }
    }

    /// The ranges of `track`'s file in a punch pass that will be placed, as far as it went: its
    /// punches and the one under way (to the end of the punch range, if any). `None` outside a
    /// punch pass.
    pub(crate) fn live_punches(&self, track: TrackId) -> Option<Vec<Range>> {
        let pass = self.punch_pass.as_ref()?;
        let (punches, open) = match &pass.tracks {
            Some(tracks) => tracks.iter().find(|t| t.track == track).map_or((&[][..], None), |t| (t.punches.as_slice(), t.open)),
            None => (pass.punches.as_slice(), pass.open),
        };
        let open = open.map(|from| Range::new(from, Samples::MAX));
        let limit = |r: Range| match self.punch {
            Some(p) => p.intersect(&r),
            None => Some(r),
        };
        Some(punches.iter().copied().chain(open).filter_map(limit).collect())
    }

    /// The Record button clicks in TrackPunch mode. A right click (or Control-click on a Mac)
    /// toggles `track`'s TrackPunch enable (turning it off clears record enable too); with
    /// Option/Alt it toggles every audio track, with Option/Alt and Shift the selected tracks. A
    /// left click goes to [`Self::trackpunch_record_click`]. Returns whether `resp` was taken.
    pub(crate) fn trackpunch_gesture(&mut self, track: TrackId, resp: &egui::Response) -> bool {
        if !trackpunch_mode(&self.engine.session().edit) {
            return false;
        }
        let m = resp.ctx.input(|i| i.modifiers);
        let mac = resp.ctx.os() == egui::os::OperatingSystem::Mac;
        if !(resp.secondary_clicked() || (resp.clicked() && mac && m.ctrl && !m.command)) {
            if resp.clicked() {
                self.trackpunch_record_click(track);
            }
            return resp.clicked();
        }
        let params = if m.alt && m.shift {
            json!({})
        } else if m.alt {
            let s = self.engine.session();
            json!({"tracks": s.tracks.iter().filter(|t| t.kind == soundcraft_model::TrackKind::Audio).map(|t| t.id.0).collect::<Vec<_>>()})
        } else {
            json!({"tracks": [track.0]})
        };
        if let Err(err) = self.run("mix.trackpunch", params) {
            self.ui.status = err.to_string();
        }
        true
    }

    /// DestructivePunch: why the enabled tracks can't punch into their files, if one of them has
    /// no usable file (a clip from the session start, at least the DestructivePunch File Length
    /// long, in an uncompressed file it may write).
    fn destructive_punch_unready(&self) -> Option<String> {
        if !destructive_punch_mode(&self.engine.session().edit) {
            return None;
        }
        let min_len = self.engine.destructive_punch_len();
        let why = self
            .trackpunch_takers()
            .into_iter()
            .find_map(|t| soundcraft_engine::io::destructive_punch_file(self.engine.session(), t, min_len).err())?;
        Some(crate::localized_format!("DestructivePunch can't play: {why}. Prepare DPE Tracks, then play again.", why = why))
    }

    /// DestructivePunch with an enabled track that has no usable file: playback (and so
    /// recording) does not start, and a dialog offers Cancel or Prepare DPE Tracks (after which
    /// the user plays again). Returns whether it refused.
    fn refuse_unready_destructive_punch(&mut self) -> bool {
        let Some(why) = self.destructive_punch_unready() else { return false };
        self.ui.status = why.clone();
        self.dialogs.open = Some(crate::dialogs::Dialog::PrepareDpe { message: why });
        true
    }

    /// How `track`'s Record button shows: `None` outside TrackPunch and DestructivePunch.
    pub(crate) fn trackpunch_look(&self, track: TrackId) -> Option<TrackPunchLook> {
        if !trackpunch_mode(&self.engine.session().edit) {
            return None;
        }
        if !self.engine.trackpunch.contains(&track) {
            return Some(TrackPunchLook::Off);
        }
        let open = self.punch_pass.as_ref().and_then(|p| p.tracks.as_ref()).is_some_and(|ts| ts.iter().any(|t| t.track == track && t.open.is_some()));
        let armed = self.engine.session().track(track).is_some_and(|t| t.mixer.record_arm);
        Some(if open && self.engine.transport.recording {
            TrackPunchLook::Recording
        } else if armed {
            TrackPunchLook::Armed
        } else {
            TrackPunchLook::Enabled
        })
    }

    /// A left click on `track`'s Record button in TrackPunch mode: from grey it sets both enables
    /// (blinking), from blue it record-enables the track (blinking), from blinking or recording it
    /// turns record enable off and keeps TrackPunch (blue). During a pass that punches the track
    /// in and out; a track not enabled for TrackPunch ignores the click then.
    pub(crate) fn trackpunch_record_click(&mut self, track: TrackId) {
        if self.record_click_ignored(track) {
            return;
        }
        let armed = self.engine.session().track(track).is_some_and(|t| t.mixer.record_arm);
        let result = match self.trackpunch_look(track) {
            Some(TrackPunchLook::Armed | TrackPunchLook::Recording) => self.run("mix.record_arm", json!({"track": track.0, "value": false})),
            Some(TrackPunchLook::Enabled) => self.run("mix.record_arm", json!({"track": track.0, "value": true})),
            _ => self
                .run("mix.trackpunch", json!({"tracks": [track.0], "value": true}))
                .and_then(|_| if armed { Ok(json!({})) } else { self.run("mix.record_arm", json!({"track": track.0, "value": true})) }),
        };
        if let Err(err) = result {
            self.ui.status = err.to_string();
        }
    }

    /// Whether a click on `track`'s Record button does nothing: during a TrackPunch pass, a track
    /// not enabled for TrackPunch is not punched in, and its record enable stays as it is.
    pub(crate) fn record_click_ignored(&self, track: TrackId) -> bool {
        self.punch_pass.as_ref().is_some_and(|p| p.tracks.is_some()) && !self.engine.trackpunch.contains(&track)
    }

    /// The active audio tracks enabled for TrackPunch: the ones a TrackPunch pass records.
    fn trackpunch_takers(&self) -> Vec<TrackId> {
        let s = self.engine.session();
        self.engine
            .trackpunch
            .iter()
            .copied()
            .filter(|t| s.track(*t).is_some_and(|tr| !tr.inactive && tr.kind == soundcraft_model::TrackKind::Audio))
            .collect()
    }

    /// TrackPunch: opens or closes each recorded track's punch at the playhead as its state
    /// changes. A track records while the transport is punched in and the track is
    /// record-enabled, so a Record button click during the pass punches that track alone.
    pub(crate) fn follow_track_punches(&mut self) {
        let Some(pass) = &self.punch_pass else { return };
        if pass.tracks.is_none() {
            return;
        }
        let takes: Vec<TrackId> = self.take_plan.as_ref().map(|p| p.takes.iter().map(|t| t.track).collect()).unwrap_or_default();
        let at = self.engine.transport.position;
        let recording = self.engine.transport.recording;
        // DestructivePunch: a track's recording stops at the end of its file; playback goes on.
        let s = self.engine.session();
        let file_end = |t: TrackId| {
            destructive_punch_mode(&s.edit).then(|| soundcraft_engine::io::destructive_punch_file(s, t, 0).ok().map(|(_, span)| span.end)).flatten()
        };
        let armed: Vec<(TrackId, bool, Option<Samples>)> = takes
            .iter()
            .map(|t| {
                let end = file_end(*t);
                let on = recording && s.track(*t).is_some_and(|tr| tr.mixer.record_arm) && end.is_none_or(|e| at < e);
                (*t, on, end)
            })
            .collect();
        let Some(tracks) = self.punch_pass.as_mut().and_then(|p| p.tracks.as_mut()) else { return };
        let mut changed = false;
        for (track, on, end) in armed {
            if !tracks.iter().any(|t| t.track == track) {
                tracks.push(TrackPunches { track, punches: Vec::new(), open: None });
            }
            let Some(entry) = tracks.iter_mut().find(|t| t.track == track) else { continue };
            match (on, entry.open) {
                (true, None) => entry.open = Some(at),
                (false, Some(from)) => {
                    let to = end.map_or(at, |e| at.min(e));
                    entry.punches.push(Range::new(from, to.max(from)));
                    entry.open = None;
                    changed = true;
                }
                _ => {}
            }
        }
        if changed {
            let closed = track_punch_list(tracks, None);
            if let Some(plan) = &mut self.take_plan {
                plan.track_punches = closed;
                plan.punches = Some(Vec::new());
            }
            if let Some(root) = self.autosave_dir.clone() {
                self.queue_autosave(root);
            }
        }
    }

    /// Whether a part of the punch pass placed now joins the undo step the pass made already.
    fn joins_punch_pass(&self) -> bool {
        self.punch_pass.as_ref().and_then(|p| p.joined).is_some_and(|serial| serial == self.engine.history_serial())
    }

    /// Notes that the punch pass placed clips: what it places next joins this step.
    fn punch_pass_placed(&mut self, placed: bool) {
        let serial = self.engine.history_serial();
        if let Some(p) = self.punch_pass.as_mut().filter(|_| placed) {
            p.joined = Some(serial);
        }
    }

    pub(crate) fn stop_play(&mut self) {
        if let Some(p) = &self.player {
            // Half-speed is a separate command. Stop must not leave that rate for the next Play.
            // Stop first: a callback that renders at the speed put back has the Stop to read, and
            // publishes no stamp at that speed for the pass that is still playing.
            p.stop();
            p.set_speed(1.0);
        }
        if self.engine.transport.recording || self.punch_pass.is_some() {
            self.finish_recording();
        }
        self.sim = None;
        self.play_loop = None;
        self.engine.transport.playing = false;
        self.engine.transport.recording = false;
        let stop_at = self.engine.transport.position;
        // Snapshot the session flags first: `session_mut` below needs a
        // mutable borrow, so no session borrow may span it.
        let (follow_insertion, after_playback) = {
            let s = self.engine.session();
            (s.edit.insertion_follows_playback, s.edit.scrolling == "after_playback")
        };
        if follow_insertion {
            let pos = self.engine.transport.position;
            self.engine.session_mut().edit.selection = Range::point(pos);
        }
        if after_playback {
            // After Playback never scrolls while playing, so bring the stopped
            // position into view now (only if it is off-screen); every other
            // mode keeps its view.
            let at = stop_at.max(0);
            let (scroll, spp) = {
                let z = &self.engine.session().edit.zoom;
                (z.scroll, z.samples_per_px.max(0.01))
            };
            let width = f64::from(self.edit_layout.timeline[2] - self.edit_layout.timeline[0]).max(0.0);
            let end = scroll.saturating_add((width * spp) as Samples);
            if at < scroll || at >= end {
                let _ = self.engine.execute("view.scroll", &json!({ "to": at }));
            }
        }
        self.edit_layout.follow_hold = false;
    }

    pub(super) fn start_recording(&mut self) {
        // The input cannot arm the next takes while it still takes in the last punch's tail.
        self.settle_take_tail();
        // TrackPunch records the TrackPunch-enabled tracks in the background, record-enabled or
        // not: a track records while it has both enables, so one with TrackPunch only can be
        // punched in later with its own Record button.
        let trackpunch = trackpunch_mode(&self.engine.session().edit);
        let takers = if trackpunch { self.trackpunch_takers() } else { Vec::new() };
        // With no TrackPunch-enabled track the pass does not start (unless MIDI tracks are ready
        // to record). With only TrackPunch-enabled tracks that are not record-enabled it rolls in
        // record and none of them records until it is record-enabled.
        let midi_ready = soundcraft_engine::io::records_midi(&self.engine) && self.midi_connected();
        if trackpunch && takers.is_empty() && !midi_ready && !self.engine.session().tracks.is_empty() {
            let why = crate::localization::text(NO_TRACKPUNCH_TRACK);
            self.ui.status = why.into();
            self.record_hint = Some((self.last_frame.unwrap_or_default(), why));
            return;
        }
        let armed = self.engine.session().tracks.iter().any(|t| t.mixer.record_arm) || !takers.is_empty();
        if !armed {
            let why = if self.engine.session().tracks.is_empty() {
                crate::localization::text("Nothing to record on yet: add a track with Track › New…, then click its R button.")
            } else {
                crate::localization::text("No track is record-enabled: click the R button on the track to record.")
            };
            self.ui.status = why.into();
            self.record_hint = Some((self.last_frame.unwrap_or_default(), why));
            return;
        }
        // A pass records audio, MIDI or both: it needs one of them ready. The audio input is
        // only opened for audio tracks. An inactive track keeps its record button but takes no
        // part (`plan_takes` leaves it out too), so it must not make the pass an audio one.
        let armed_audio = self.engine.session().tracks.iter().any(|t| t.mixer.record_arm && !t.inactive && !t.kind.is_midi());
        let audio_tracks = if trackpunch { !takers.is_empty() } else { armed_audio };
        let midi_tracks = soundcraft_engine::io::records_midi(&self.engine);
        if self.refuse_unready_destructive_punch() {
            return;
        }
        // Audio punches in on the fly only in the punch modes, QuickPunch (Options › Punch
        // Recording), TrackPunch and DestructivePunch: in Normal, Loop and Destructive Record an
        // audio punch is a record range set before recording, while MIDI punches in during
        // playback in any mode.
        let punch_mode = soundcraft_engine::cmd::punches_audio_on_the_fly(&self.engine.session().edit);
        let skipped_audio = audio_tracks && self.is_playing() && !punch_mode;
        if skipped_audio && !midi_ready {
            self.ui.status = crate::localization::text(PUNCH_RECORDING_OFF).into();
            return;
        }
        let audio_tracks = audio_tracks && !skipped_audio;
        // A punch pass whose files already record: a punch only marks where it starts.
        if self.is_playing() && self.punch_pass.is_some() && self.take_plan.is_some() {
            self.punch_in();
            return;
        }
        if midi_tracks && self.midi_pass_pending() {
            self.ui.status = crate::localization::text(
                "Cannot record: the audio engine has not finished the previous record pass yet (is the audio device running?)",
            )
            .into();
            return;
        }
        if audio_tracks {
            self.ensure_input();
        }
        let takes = if audio_tracks {
            // An audio track is record-enabled: its audio has to be recordable. A pass that would
            // quietly record only the MIDI tracks is refused, with the reason.
            match self.arm_recorder() {
                Ok(takes) => takes,
                Err(err) => {
                    self.ui.status = crate::localized_format!("Cannot record: {err}", err = err);
                    // For want of an input: said until one opens (`input_back`).
                    if self.recorder.is_none() {
                        self.input_problem = Some(self.ui.status.clone());
                    }
                    return;
                }
            }
        } else if midi_ready {
            // MIDI alone makes a pass.
            Vec::new()
        } else {
            self.ui.status =
                crate::localization::text("Cannot record: no MIDI input device is connected (Setup > Playback Engine lists them)").into();
            return;
        };
        self.lost_shown = 0;
        self.begin_midi_take();
        if let Some(p) = &self.player {
            // A pass whose audio tracks were not punched in records MIDI only: the armed audio
            // tracks keep playing their clips instead of switching to their input.
            if skipped_audio { p.set_recording_midi_only() } else { p.set_recording(true) }
        }
        let already_playing = self.is_playing();
        self.engine.transport.recording = true;
        // The mode is taken as the pass starts: switching modes during it changes nothing.
        self.destructive_pass = audio_tracks && soundcraft_engine::cmd::record_mode_name(&self.engine.session().edit) == "destructive";
        self.record_heard_lag = 0;
        if already_playing {
            // Punch in on the fly at the current playhead. In a punch pass, the files record on
            // from here to Stop, and later punches mark ranges of them. The player hears it one
            // output latency later: MIDI played from the press on is heard from that much before it.
            self.record_start = self.position();
            let rate = self.engine.session().sample_rate.hz();
            self.record_heard_lag = self.player.as_ref().map_or(0, |p| p.heard_lag(rate));
            self.punch = None;
            if let Some(p) = &mut self.punch_pass {
                p.open = Some(self.record_start);
            }
            self.plan_recording(takes, None);
            if skipped_audio {
                self.ui.status = crate::localization::text(PUNCH_RECORDING_MIDI_ONLY).into();
            }
            return;
        }
        let e = self.engine.session().edit.clone();
        let sel = e.selection;
        // Loop recording needs a selection the transport will loop: one too short for that is
        // recorded as a punch, like any other selection.
        if e.loop_record && !sel.is_empty() && soundcraft_playback::loops(sel) {
            self.record_start = sel.start;
            self.punch = None;
            self.start_play(sel.start, None, Some(sel));
            self.plan_recording(takes, Some(sel.len()));
        } else {
            // Record into the selection when there is one (punch), with pre/post-roll if enabled;
            // the take is trimmed back to the punch range afterwards.
            let (pre, post) = if e.pre_post_roll { (e.pre_roll, e.post_roll) } else { (0, 0) };
            let from = (sel.start - pre).max(0);
            self.record_start = from;
            self.punch = (!sel.is_empty()).then_some(sel);
            // With Punch Recording on, a pass started in record is a punch pass punched in from
            // its start (the punch range, when there is one, still bounds what is kept).
            if e.quickpunch || trackpunch {
                let open = Some(if sel.is_empty() { from } else { sel.start });
                self.punch_pass = Some(PunchPass { open, tracks: trackpunch.then(Vec::new), ..PunchPass::default() });
                self.engine.transport.punch_pass = true;
            }
            let end = (!sel.is_empty()).then_some(sel.end + post);
            self.start_play(from, end, None);
            self.plan_recording(takes, None);
        }
    }

    /// Remember where the armed `takes` go (split into passes of `pass` when loop recording) and
    /// autosave that plan with the session. Its placement offset is the record offset alone until
    /// the take ends and the device timing is known, so a take recovered after a crash is placed
    /// by the record offset too.
    fn plan_recording(&mut self, takes: Vec<soundcraft_engine::io::Take>, pass: Option<Samples>) {
        let rate = self.recorder.as_ref().map_or(0, |r| r.sample_rate);
        let punches = self.punch_pass.as_ref().map(|p| p.punches.clone());
        let placement_offset = Samples::default().saturating_sub(self.ui.record_offset);
        self.take_plan = Some(soundcraft_engine::io::Recording {
            start: self.record_start,
            pass,
            punch: self.punch,
            placement_offset,
            rate,
            takes,
            punches,
            track_punches: Vec::new(),
        });
        if let Some(root) = self.autosave_dir.clone() {
            self.queue_autosave(root);
        }
    }

    /// Arm the input for the record-enabled tracks; a session never saved records into its
    /// autosave folder. Returns the takes it records.
    fn arm_recorder(&mut self) -> Result<Vec<soundcraft_engine::io::Take>, String> {
        let name = soundcraft_engine::io::sanitize_name(&self.engine.session().name);
        // Without a settings folder the takes go under the temporary folder, in a folder of this
        // run's own that nobody else could have made first.
        let unsaved_dir = match &self.autosave_dir {
            Some(d) => d.join(name),
            // A saved session records beside its file: `plan_takes` never uses this folder.
            None if self.engine.path.is_some() => std::path::PathBuf::new(),
            None => self.fallback_take_dir()?,
        };
        let Some(r) = &mut self.recorder else { return Err(crate::localization::text("no audio input device").into()) };
        let trackpunch = trackpunch_mode(&self.engine.session().edit).then(|| self.engine.trackpunch.clone());
        let plan = match &trackpunch {
            Some(tracks) => soundcraft_engine::io::plan_takes_for(&self.engine, &unsaved_dir, r.channels, |t| tracks.contains(&t.id)),
            None => soundcraft_engine::io::plan_takes(&self.engine, &unsaved_dir, r.channels),
        };
        if plan.is_empty() {
            let why = if trackpunch_mode(&self.engine.session().edit) {
                "no audio track is enabled for TrackPunch"
            } else {
                "no audio track is record-enabled"
            };
            return Err(crate::localization::text(why).into());
        }
        // The takes are unsaved work: on Unix the folder they go into is owner-only, like the
        // autosaves, before the recorder makes anything in it (other systems get the folder's
        // inherited access: no ACLs are set, so the temporary folder's own per-user access applies).
        if self.engine.path.is_none() {
            for dir in plan.iter().filter_map(|(_, _, path)| path.parent()) {
                soundcraft_engine::autosave::create_folder(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
        }
        let takes = plan
            .iter()
            .map(|(track, inputs, path)| soundcraft_engine::io::Take { track: *track, path: path.clone(), channels: inputs.len() })
            .collect();
        // Each take file holds no more than the session can read back; a longer take goes on in the next.
        let files = soundcraft_playback::record::TakeFiles {
            samples: soundcraft_engine::io::take_file_samples(r.sample_rate, self.engine.session().sample_rate.hz()),
            part: soundcraft_engine::io::take_part,
        };
        r.arm(plan, files)?;
        Ok(takes)
    }

    /// The folder for the takes of a session never saved when there is no autosave folder, made on
    /// first use: exclusively and under a name nobody can guess, so another account cannot have
    /// made it first, with open permissions or as a link.
    fn fallback_take_dir(&mut self) -> Result<std::path::PathBuf, String> {
        if let Some(dir) = &self.fallback_take_dir {
            return Ok(dir.clone());
        }
        let dir = soundcraft_engine::autosave::create_unique_folder(&std::env::temp_dir(), "SoundCraft")
            .map_err(|e| format!("temporary take folder: {e}"))?;
        self.fallback_take_dir = Some(dir.clone());
        Ok(dir)
    }

    /// Punches in on a punch pass whose files already record: the tracks switch to their input
    /// and the punch starts here. Nothing is armed again.
    fn punch_in(&mut self) {
        self.begin_midi_take();
        // The pass keeps the stamp it took as it began (`begin_punch_pass`).
        if let Some(p) = &self.player {
            p.punch_in();
        }
        self.engine.transport.recording = true;
        let at = self.position();
        if let Some(p) = &mut self.punch_pass {
            p.open = Some(at);
        }
        self.follow_track_punches();
    }

    /// Punches out of a punch pass while it plays on: the punch under way ends here and its MIDI
    /// is placed (joining the pass's undo step); the audio files record on until Stop, which
    /// places a clip for every punch.
    fn punch_out(&mut self) {
        self.engine.transport.recording = false;
        let midi_pass = self.end_midi_pass();
        if let Some(p) = &self.player {
            match midi_pass {
                Some(pass) => p.end_recording(pass),
                None => p.set_recording(false),
            }
        }
        self.follow_track_punches();
        let midi_confirmed = self.await_midi_capture(midi_pass);
        let engine_at = self.player.as_ref().map(|p| p.position());
        let at = super::midi::pass_stop(engine_at, self.engine.transport.position);
        let Some(from) = self.punch_pass.as_mut().and_then(|p| p.open.take()) else { return };
        let punch = Range::new(from, at.max(from));
        if let Some(p) = &mut self.punch_pass {
            p.punches.push(punch);
        }
        // (TrackPunch keeps each track's own punches in the plan: `follow_track_punches`.)
        let punches = self.punch_pass.as_ref().filter(|p| p.tracks.is_none()).map(|p| p.punches.clone());
        if let Some(plan) = self.take_plan.as_mut().filter(|_| punches.is_some()) {
            plan.punches = punches;
            if let Some(root) = self.autosave_dir.clone() {
                self.queue_autosave(root);
            }
        }
        let midi_confirmed = midi_confirmed || self.midi_pass_stopped_at(midi_pass).is_some();
        let limit = self.punch.and_then(|p| p.intersect(&punch)).unwrap_or(punch);
        let (midi_range, midi_kind) = super::midi::midi_take_span(None, Some(limit), from, at, self.midi_pass_stopped_at(midi_pass));
        let joins = self.joins_punch_pass();
        let (midi_clips, midi_problem) = self.finish_midi_take(midi_range, joins, midi_confirmed, midi_kind);
        self.punch_pass_placed(midi_clips > 0);
        let n = self.punch_pass.as_ref().map_or(0, |p| p.punches.len());
        self.ui.status = crate::localized_format!("Punched out: {n} punch(es) in this pass, placed at Stop", n = n);
        if let Some(p) = midi_problem {
            self.ui.status = format!("{} ({p})", self.ui.status);
        }
    }

    /// Session samples the take's first sample precedes `start` by: from when the input captured
    /// it to when the output played the sample at `start`, both as the devices report them, less
    /// `record_offset`. Without both moments (no device), without both reported latencies, or
    /// with an implausible difference of a second or more, only `record_offset` applies. The
    /// output's latency is the one the stamp of `start` included: one the stream reported only
    /// after it does not time it, and one lost since (the output went away during the take) does
    /// not stop it timing the take. When
    /// `start` was heard is the moment latched as the record pass began, which neither a PlayFrom
    /// while recording (a new pass from another position) nor a Locate moves. In `looped`
    /// playback the sample at `start` is heard once a round: the round the take began in counts.
    /// Only when nothing was latched (no output stamp yet) is it projected from the latest output,
    /// in a loop to the round nearest the capture, which is right while the take's offset is
    /// under half a round.
    fn placement_offset(&self, start: Samples, looped: Option<Range>, record_offset: Samples) -> Samples {
        let rate = self.engine.session().sample_rate.as_f64();
        let captured = self.recorder.as_ref().and_then(|r| r.first_capture());
        let player = self.player.as_ref();
        let looped = looped.filter(|l| (l.start..=l.end).contains(&start));
        let (heard, output) = player.and_then(|p| p.take_start_heard(start, rate, looped, captured)).unzip();
        let output = output.flatten();
        let round_trip = device_round_trip(output, self.recorder.as_ref().and_then(|r| r.input_latency()));
        // Without both latencies the capture moment lacks the input's share, and the punch-out
        // waits for no round trip (see `punch_tail`): the take is placed without the devices. So
        // is it with a round trip of a second or more, which the punch-out does not wait for.
        let measured = match heard.zip(captured).filter(|_| round_trip.is_some()) {
            Some((heard, captured)) => {
                let offset = soundcraft_playback::latency::placement_offset(heard, captured, rate, round_trip);
                if offset.unsigned_abs() as f64 >= rate {
                    log::warn!("recording placed without the device timing: {offset} samples between capture and playback");
                    0
                } else {
                    offset
                }
            }
            None => {
                log::info!(
                    "recording placed without device timing (heard {}, captured {}, latencies {})",
                    heard.is_some(),
                    captured.is_some(),
                    round_trip.is_some()
                );
                0
            }
        };
        measured.saturating_sub(record_offset)
    }

    /// Ends recording: the input keeps taking in through a punch's tail (`poll_take_tail`), then
    /// `complete_take` clears the punch state and places the recorded takes (from the recorder or
    /// the take plan when the recorder is already gone). A punch pass ends here too: the punch
    /// under way closes at the stop, and each punch of the pass becomes a clip.
    fn finish_recording(&mut self) {
        let was_recording = std::mem::replace(&mut self.engine.transport.recording, false);
        let mut pass = self.punch_pass.take();
        self.engine.transport.punch_pass = false;
        if !was_recording && self.take_plan.is_none() {
            // A punch pass with nothing recording in the background, stopped between punches:
            // whatever its punches recorded is placed already.
            return;
        }
        // Stopped between two punches: no MIDI pass is under way, so there is no MIDI to place.
        let midi_pass = if was_recording { self.end_midi_pass() } else { None };
        if let Some(p) = &self.player {
            match midi_pass {
                Some(pass) => p.end_recording(pass),
                None => p.set_recording(false),
            }
        }
        // The punch under way ends here, where the pass stopped: the playhead may move on while a
        // punch's tail is taken in below.
        let engine_at = self.player.as_ref().map(|p| p.position());
        let at = super::midi::pass_stop(engine_at, self.engine.transport.position);
        let closed = pass.as_mut().and_then(|p| p.open.take()).map(|from| Range::new(from, at.max(from)));
        // TrackPunch: so does each track's punch under way.
        for t in pass.as_mut().and_then(|p| p.tracks.as_mut()).into_iter().flatten() {
            if let Some(from) = t.open.take() {
                t.punches.push(Range::new(from, at.max(from)));
            }
        }
        let end = PassEnd { was_recording, pass, closed };
        // A punch stops where the output stopped rendering, but what it played up to the punch-out
        // reaches the input a round trip later. The take is placed by that round trip, and a
        // negative record offset places it earlier still, so keep taking in until then: the take
        // still covers the whole punch, and the extra input is trimmed off with the punch range.
        // A punch pass's punches end where it stopped or punched out, likewise. A MIDI-only pass
        // records no audio take: nothing to wait for.
        if (self.punch.is_some() || end.pass.is_some())
            && self.take_plan.as_ref().is_some_and(|p| !p.takes.is_empty())
            && let Some(wait) = punch_tail(
                self.player.as_ref().and_then(|p| p.output_latency()),
                self.recorder.as_ref().and_then(|r| r.input_latency()),
                self.ui.record_offset,
                self.engine.session().sample_rate.as_f64(),
            )
        {
            // Waiting here would hold the frame: the round trip, and with the record offset at its
            // limit 96 000 samples more (2 s at 48 kHz).
            // The take is finished on a later frame instead (`poll_take_tail`), unchanged.
            let until = self.clock_now().checked_add(wait).unwrap_or_else(|| self.clock_now());
            self.take_tail = Some(TakeTail { until, midi_pass, play_loop: self.play_loop, record_offset: self.ui.record_offset, end });
            return;
        }
        self.complete_take(midi_pass, self.play_loop, self.ui.record_offset, end);
    }

    /// Finish a punch whose tail is over; `Some` (time left) while it is still taking in.
    pub(crate) fn poll_take_tail(&mut self) -> Option<std::time::Duration> {
        let until = self.take_tail.as_ref()?.until;
        let left = until.saturating_duration_since(self.clock_now());
        if !left.is_zero() {
            return Some(left);
        }
        self.end_take_tail();
        None
    }

    /// Finish a punch still in its tail now, waiting out what is left of it: before anything that
    /// starts a pass, replaces the devices or the session, or needs the take in it.
    pub(crate) fn settle_take_tail(&mut self) {
        let Some(left) = self.poll_take_tail() else { return };
        std::thread::sleep(left);
        self.end_take_tail();
    }

    /// Finish a punch still in its tail now, without waiting: when its input is gone, waiting
    /// would hold the frame and give the take nothing more.
    pub(crate) fn end_take_tail(&mut self) {
        if let Some(t) = self.take_tail.take() {
            self.complete_take(t.midi_pass, t.play_loop, t.record_offset, t.end);
        }
    }

    /// The rest of `finish_recording`, once the input has taken in all the punch needs; the take
    /// is placed by `record_offset`, the one in effect at the punch-out, and a punch pass as `end`
    /// left it.
    fn complete_take(&mut self, midi_pass: Option<u64>, play_loop: Option<Range>, record_offset: Samples, end: PassEnd) {
        // The audio input stops taking in first: waiting for the MIDI below would otherwise add
        // what the input hears meanwhile to the audio takes. No input device is open when the
        // pass was MIDI only.
        // The audio thread writes down what was played up to the stop; the clips wait for that.
        let plan = self.take_plan.take();
        self.punch = None;
        self.autosaved_rev = 0;
        // The recorder can already be gone (tests run headless): the plan still names the takes,
        // so place what it holds; with neither, there is nothing to place.
        let (takes, problem) = match (&mut self.recorder, &plan) {
            (Some(r), _) => r.finish(),
            (None, Some(plan)) => (plan.takes.iter().map(|t| (t.track, t.path.clone())).collect(), None),
            (None, None) => (Vec::new(), None),
        };
        let midi_confirmed = self.await_midi_capture(midi_pass);
        // Where the pass ended: the audio engine's own position is the freshest.
        let engine_at = self.player.as_ref().map(|p| p.position());
        let stopped_at = super::midi::pass_stop(engine_at, self.engine.transport.position);
        let tracks = takes.len().max(1);
        let mut plan = plan.unwrap_or_else(|| soundcraft_engine::io::Recording {
            start: self.record_start,
            pass: None,
            punch: self.punch,
            placement_offset: 0,
            rate: 0,
            takes: Vec::new(),
            punches: None,
            track_punches: Vec::new(),
        });
        // The punch under way ended at the stop (`finish_recording` closed it); the MIDI of the
        // pass covers that punch only. Outside a punch pass, a punch on the fly is heard one
        // output latency after the press: its MIDI counts from that much before.
        let PassEnd { was_recording, mut pass, closed } = end;
        let midi_start = self.record_start.saturating_sub(std::mem::take(&mut self.record_heard_lag)).max(0);
        let midi_from = closed.map_or(midi_start, |c| c.start);
        if let Some(p) = &mut pass {
            if let Some(c) = closed {
                p.punches.push(c);
            }
            plan.punches = Some(p.punches.clone());
            if let Some(tracks) = &p.tracks {
                plan.punches = Some(Vec::new());
                plan.track_punches = track_punch_list(tracks, Some(stopped_at));
            }
        }
        let joins = pass.as_ref().and_then(|p| p.joined).is_some_and(|serial| serial == self.engine.history_serial());
        // A punch on the fly during loop playback starts mid-loop; a loop recording starts at the
        // pass start, which is stamped exactly.
        let looped = if plan.pass.is_none() { play_loop } else { None };
        plan.placement_offset = self.placement_offset(plan.start, looped, record_offset);
        let dp_pass = pass.as_ref().is_some_and(|p| p.tracks.is_some()) && destructive_punch_mode(&self.engine.session().edit);
        let mut dp_written = None;
        // Destructive Record writes the take into the files under it, and records new files and
        // clips where there is nothing under it; on a track where a clip's file can't be written,
        // the take is placed as a normal take, in one undo step.
        let (ids, destructive) = if dp_pass {
            // DestructivePunch writes each punch into its track's file: nothing to place or undo.
            let min_len = self.engine.destructive_punch_len();
            let xf = self.engine.session().sample_rate.samples(DESTRUCTIVE_PUNCH_CROSSFADE);
            let done = soundcraft_engine::io::record_destructive_punches(&mut self.engine, &plan, takes, min_len, xf);
            dp_written = Some(done.written);
            (Vec::new(), Some(done))
        } else if std::mem::take(&mut self.destructive_pass) {
            let done = soundcraft_engine::io::record_destructive(&mut self.engine, &plan, takes);
            (done.added.iter().chain(&done.placed).copied().collect::<Vec<_>>(), Some(done))
        } else {
            (soundcraft_engine::io::place_recording_in_pass(&mut self.engine, &plan, takes, joins), None)
        };
        let punches = plan.punches.as_ref().map(|p| p.len() + plan.track_punches.iter().map(|(_, r)| r.len()).sum::<usize>());
        // The audio engine may have confirmed the pass while the audio takes were finished: the
        // stop position and what the user is told go by one answer.
        let midi_confirmed = midi_confirmed || self.midi_pass_stopped_at(midi_pass).is_some();
        // MIDI goes where the audio of the pass goes: the loop, the punch range, or all of it. A
        // pass punched in while a loop was playing went on round that loop.
        let midi_loop = match plan.pass {
            Some(len) => Some(Range::new(plan.start, plan.start.saturating_add(len))),
            None => play_loop,
        };
        let midi_punch = match (closed, plan.punch) {
            (Some(closed), Some(limit)) => limit.intersect(&closed).or(Some(limit)),
            (Some(closed), None) => Some(closed),
            (None, limit) => limit,
        };
        // A loop pass stopped somewhere inside the loop: where, the audio engine said with its
        // confirmation, in step with the rounds it wrote into the take. Its position now may be
        // a round further on; without the confirmation there is no position to trust, and the
        // keys still down are held to the end of the loop (the take is reported as incomplete).
        let (midi_clips, midi_problem) = if was_recording {
            let (midi_range, midi_kind) =
                super::midi::midi_take_span(midi_loop, midi_punch, midi_from, stopped_at, self.midi_pass_stopped_at(midi_pass));
            self.finish_midi_take(midi_range, joins || !ids.is_empty(), midi_confirmed, midi_kind)
        } else {
            (0, None)
        };
        // A punch pass played through without a punch: nothing to say, nothing is left behind.
        let unpunched = punches == Some(0) && midi_clips == 0;
        self.ui.status = if unpunched {
            std::mem::take(&mut self.ui.status)
        } else if plan.pass.is_some() && midi_clips == 0 {
            crate::localized_format!("Loop-recorded {} take(s)", ids.len() / tracks)
        } else if ids.is_empty() && midi_clips == 0 {
            crate::localization::text("Nothing was recorded: the record-enabled tracks received no input").to_string()
        } else {
            crate::localized_format!("Recorded {} clip(s)", ids.len() + midi_clips)
        };
        if let Some(n) = dp_written.filter(|n| *n > 0) {
            self.ui.status = crate::localized_format!("DestructivePunch wrote {n} punch(es) into the tracks' files: it can't be undone", n = n);
        }
        if let Some(done) = destructive {
            if let Some(status) = destructive_status(&done, midi_clips).filter(|_| dp_written.is_none()) {
                self.ui.status = status;
            }
            if let Some(first) = done.problems.first() {
                self.ui.status = format!("{} ({first})", self.ui.status);
            }
            for p in done.problems {
                log::warn!("destructive record: {p}");
                self.engine.message(p);
            }
        }
        // A take that lost MIDI input, or whose end was not confirmed, is not reported as complete.
        if let Some(p) = midi_problem {
            self.ui.status = format!("{} ({p})", self.ui.status);
        }
        if let Some(p) = problem {
            log::warn!("recording: {p}");
            self.ui.status = format!("{} ({p})", self.ui.status);
        }
    }

    /// While playing, record volume automation from fader positions for tracks in Write mode, and
    /// for Touch/Latch tracks whose fader is (or, for Latch, was) being moved. Send levels follow the
    /// same rules, per send, from its slot or its floating send window. Each point replaces the
    /// automation since the previous one, and Stop writes a last point. A pass and whatever is
    /// dragged during it, its fader included, are one undo step.
    pub(crate) fn write_automation(&mut self) {
        use soundcraft_model::AutomationMode as M;
        const PASS: &str = "automation_pass";
        let playing = self.is_playing();
        let may_write =
            playing && self.engine.session().tracks.iter().any(|t| matches!(t.mixer.automation_mode, M::Write | M::Touch | M::Latch | M::TouchLatch));
        self.engine.hold_merge(may_write.then_some(PASS));
        if !playing && self.touched.is_empty() && self.touched_sends.is_empty() {
            self.last_write_at = i64::MIN;
            return;
        }
        let pos = self.engine.transport.position;
        let step = self.engine.session().sample_rate.samples(0.02);
        if playing && !automation_step_due(pos, self.last_write_at, step) {
            return;
        }
        let from = std::mem::replace(&mut self.last_write_at, if playing { pos } else { i64::MIN });
        // The gesture state cached from the known UI phase, never hidden-tick stale input.
        let dragging = self.pointer_down;
        let fader_track = match &self.gesture {
            Some(Gesture::Fader { track, .. }) => Some(*track),
            _ => None,
        };
        let send_fader = match &self.gesture {
            Some(Gesture::SendFader { track, slot }) => Some((*track, *slot)),
            _ => None,
        };
        let writes: Vec<(TrackId, f32)> = self
            .engine
            .session()
            .tracks
            .iter()
            .filter_map(|t| {
                let m = t.mixer.automation_mode;
                let touched_now = dragging && fader_track == Some(t.id);
                let write = match m {
                    M::Write => true,
                    M::Touch => touched_now,
                    M::Latch | M::TouchLatch => touched_now || self.touched.contains(&t.id),
                    _ => false,
                };
                write.then_some((t.id, t.mixer.volume_db))
            })
            .collect();
        let send_writes: Vec<(TrackId, usize, f32)> = self
            .engine
            .session()
            .tracks
            .iter()
            .flat_map(|t| {
                let m = t.mixer.automation_mode;
                t.mixer.sends.iter().enumerate().filter_map(move |(slot, s)| s.as_ref().map(|s| (t.id, m, slot, s.level_db)))
            })
            .filter(|&(t, m, slot, _)| {
                let touched_now = dragging && send_fader == Some((t, slot));
                match m {
                    M::Write => true,
                    M::Touch => touched_now,
                    M::Latch | M::TouchLatch => touched_now || self.touched_sends.contains(&(t, slot)),
                    _ => false,
                }
            })
            .map(|(t, _, slot, db)| (t, slot, db))
            .collect();
        let points: Vec<(TrackId, String, f32)> = writes
            .iter()
            .map(|&(t, v)| (t, "volume".to_string(), v))
            .chain(send_writes.iter().map(|&(t, slot, v)| (t, format!("send_{}_level", (b'a' + slot as u8) as char), v)))
            .collect();
        for &(t, _) in &writes {
            self.touched.insert(t);
        }
        for &(t, slot, _) in &send_writes {
            self.touched_sends.insert((t, slot));
        }
        for (t, param, v) in points {
            let mut point = serde_json::json!({"track": t.0, "param": param, "at": pos, "value": v});
            if from != i64::MIN {
                point["from"] = from.into();
            }
            let _ = self.engine.execute_merged("automation.set_point", &point, PASS);
        }
        if !playing {
            self.touched.clear();
            self.touched_sends.clear();
            self.engine.end_merge();
        }
    }

    /// Play from the selection, honouring loop playback and selection end.
    pub fn play_from_selection(&mut self) {
        let s = self.engine.session();
        let sel = s.edit.selection;
        let preroll = if s.edit.pre_post_roll { s.edit.pre_roll } else { 0 };
        let postroll = if s.edit.pre_post_roll { s.edit.post_roll } else { 0 };
        if s.edit.loop_playback && !sel.is_empty() {
            self.start_play(sel.start, None, Some(sel));
        } else if !sel.is_empty() {
            self.start_play((sel.start - preroll).max(0), Some(sel.end + postroll), None);
        } else {
            self.start_play((sel.start - preroll).max(0), None, None);
        }
    }

    /// Play on from `at` (from where playback is, or a start when stopped).
    fn play_from_request(&mut self, at: Samples) {
        let new_pass = self.is_playing() && self.punch_pass.is_some();
        if new_pass {
            self.finish_recording();
        }
        if self.is_playing() {
            // A punch still in its tail takes in what was played up to its punch-out until the
            // tail ends: after the jump the input would hear `at` instead and put it into the end
            // of the punch. Finish it first, as a new pass does (`start_play`).
            self.settle_take_tail();
            // Playing on from `at` drops the end and loop of the earlier selection.
            if let Some(p) = &self.player {
                soundcraft_mix::cue_streams(self.engine.session(), &[at]);
                p.play(at, None, None);
            }
            if let Some(sim) = &mut self.sim {
                *sim = (at, None, None);
            }
            self.play_loop = None;
            self.last_write_at = i64::MIN;
            self.engine.transport.position = at;
            if new_pass {
                self.begin_punch_pass(at);
            }
        } else {
            self.start_play(at, None, None);
        }
    }

    /// The Record button: punch in or out while playing, stop when recording without playing,
    /// otherwise start recording.
    fn record_request(&mut self) {
        if self.engine.transport.recording {
            // Punching out ends the take; while playing, the transport keeps
            // running, like QuickPunch. `finish_recording` places the take (once a
            // punch's tail is in) without touching playback.
            if self.is_playing() {
                // In a punch pass the files record on: only the punch ends.
                if self.punch_pass.is_some() { self.punch_out() } else { self.finish_recording() }
            } else {
                self.stop_play();
            }
        } else {
            self.start_recording();
        }
    }

    /// Move the playhead to `at`, while playing too.
    fn locate_request(&mut self, at: Samples) {
        // A punch pass maps its files onto the timeline from where it started: a
        // locate while it plays ends it (placing its punches) and starts the next.
        let new_pass = self.is_playing() && self.punch_pass.is_some();
        if new_pass {
            self.finish_recording();
        }
        if self.is_playing() {
            // As for PlayFrom: a punch in its tail is finished before the jump.
            self.settle_take_tail();
            if let Some(p) = &self.player {
                // One round for both places, so the loop start keeps the destination's cue.
                match self.play_loop.filter(|looped| looped.start != at) {
                    Some(looped) => soundcraft_mix::cue_streams(self.engine.session(), &[at, looped.start]),
                    None => soundcraft_mix::cue_streams(self.engine.session(), &[at]),
                }
                p.locate(at);
            }
            if let Some(sim) = &mut self.sim {
                sim.0 = at;
            }
            self.last_write_at = i64::MIN;
        }
        self.engine.transport.position = at;
        if new_pass {
            self.begin_punch_pass(at);
        }
    }

    /// A `ResetSession` request: the replaced document's take, capture, gesture and meter state go
    /// with it, and the player stops where the new document's transport stands.
    fn reset_session_transport(&mut self) {
        // Nothing of the old document's take is placed in the new one.
        self.take_plan = None;
        // The take belongs to the document it was recorded in, which is gone: the
        // commands that replace it finish the take first (`ask_to_save`).
        self.take_tail = None;
        if let Some(p) = &self.player {
            p.stop();
            p.set_recording(false);
            p.set_speed(1.0);
            p.locate(self.engine.transport.position);
        }
        self.sim = None;
        // The old capture belongs to the replaced document, never to the new one. The
        // input stream stays open: reopened now it would open after the output and,
        // where callbacks run in open order, monitor a device cycle late (see
        // `open_audio_devices`).
        match &mut self.recorder {
            Some(r) => drop(r.finish()),
            None => self.recorder_failed = false,
        }
        self.punch = None;
        self.punch_pass = None;
        self.engine.transport.punch_pass = false;
        self.gesture = None;
        self.touched.clear();
        self.touched_sends.clear();
        self.last_write_at = i64::MIN;
        self.edit_layout.follow_hold = false;
        self.meters.clear();
        self.main_meter = MeterDisplay::default();
    }

    /// Apply engine transport requests to the player and recorder, read back the position and refresh meters. A reset
    /// request also clears per-document capture, edit-gesture and meter state.
    pub(crate) fn handle_transport(&mut self, dt: f32) {
        let reqs: Vec<TransportRequest> = std::mem::take(&mut self.engine.transport_requests);
        for r in reqs {
            match r {
                TransportRequest::ResetSession => self.reset_session_transport(),
                TransportRequest::Play => {
                    if !self.is_playing() {
                        self.play_from_selection();
                    }
                }
                TransportRequest::PlayFrom(at) => self.play_from_request(at),
                TransportRequest::Stop | TransportRequest::Pause => self.stop_play(),
                TransportRequest::TogglePlay => {
                    if self.is_playing() {
                        self.stop_play();
                    } else {
                        self.play_from_selection();
                    }
                }
                TransportRequest::Record => self.record_request(),
                TransportRequest::Locate(at) => self.locate_request(at),
                TransportRequest::PlaySelection => {
                    // A range plays once and stops at its end; an insertion point plays on from
                    // there, as Play does.
                    let sel = self.engine.session().edit.selection;
                    let end = (!sel.is_empty()).then_some(sel.end);
                    self.start_play(sel.start, end, None);
                }
                TransportRequest::HalfSpeed => {
                    if let Some(p) = &self.player {
                        p.set_speed(0.5);
                    }
                    self.play_from_selection();
                }
                TransportRequest::Scrub(at) => self.engine.transport.position = at,
                TransportRequest::AllNotesOff => {}
            }
        }
        // TrackPunch: a Record button clicked during the pass punches its track at the playhead.
        self.follow_track_punches();
        // Read back the position.
        if let Some(p) = &self.player {
            let playing = p.is_playing();
            let ended = self.engine.transport.playing && !playing;
            if ended {
                p.set_speed(1.0);
            }
            if self.engine.transport.playing {
                self.engine.transport.position = p.position();
            }
            let now = self.uptime;
            let meter_interval = if self.ui.window == MainWindow::Mix { 1.0 / 60.0 } else { 1.0 / 20.0 };
            if now - self.last_meter_poll >= meter_interval {
                let fresh = p.take_meters(&mut self.meter_snapshot);
                age_meters(&mut self.meter_snapshot, fresh, now, &mut self.last_meter_block);
                self.last_meter_poll = now;
            }
            let snap = &self.meter_snapshot;
            for (id, m) in &snap.tracks {
                let d = self.meters.entry(*id).or_default();
                feed_meter(d, m.peak, &m.peaks, m.gain_reduction_db, dt);
                if m.plugin_failures.count != d.plugin_failures {
                    d.plugin_failures = m.plugin_failures.count;
                    if let Some(msg) = failed_plugin_status(self.engine.session(), *id, m.plugin_failures.last) {
                        self.ui.status = msg;
                    }
                }
            }
            feed_meter(&mut self.main_meter, snap.main.peak, &snap.main.peaks, 0.0, dt);
            if ended {
                self.stop_play();
            }
        } else if let Some((pos, end, looped)) = &mut self.sim {
            let sr = self.engine.session().sample_rate.as_f64();
            *pos += (f64::from(dt) * sr) as i64;
            if let Some(l) = looped
                && *pos >= l.end
            {
                *pos = l.start;
            }
            let stop = end.is_some_and(|e| *pos >= e);
            self.engine.transport.position = *pos;
            if stop {
                self.stop_play();
            }
        }
        if !self.meters_live() {
            for d in self.meters.values_mut() {
                feed_meter(d, [0.0, 0.0], &[], 0.0, dt);
            }
            feed_meter(&mut self.main_meter, [0.0, 0.0], &[], 0.0, dt);
        }
    }
}

/// The devices' round trip, output plus input latency, when both are reported and it is under a
/// second: the punch-out waits for it (`punch_tail`) and placement uses it (`placement_offset`).
/// A longer one is not sized into a tail, so it does not place the take either.
fn device_round_trip(output: Option<std::time::Duration>, input: Option<std::time::Duration>) -> Option<std::time::Duration> {
    output.zip(input).map(|(o, i)| o + i).filter(|rt| *rt < std::time::Duration::from_secs(1))
}

/// How long the input keeps recording after a punch-out: the devices' reported round trip, the
/// time the last punched sample takes from the output back to the input, and a negative
/// `record_offset` (session samples at `rate`), which places the take earlier by as much again.
/// The round trip counts only with both latencies (the take is otherwise placed without them) and
/// under a second, as placement takes it. `None` when there is nothing to wait for.
fn punch_tail(
    output: Option<std::time::Duration>,
    input: Option<std::time::Duration>,
    record_offset: Samples,
    rate: f64,
) -> Option<std::time::Duration> {
    let round_trip = device_round_trip(output, input).unwrap_or_default();
    let earlier = std::time::Duration::try_from_secs_f64(record_offset.min(0).unsigned_abs() as f64 / rate.max(1.0)).unwrap_or_default();
    Some(round_trip + earlier).filter(|wait| !wait.is_zero())
}

/// The status line of a Destructive Record pass with `midi_clips` MIDI clips, when it says more
/// than how many clips were recorded. A take that fell back to a normal take leads: it is what
/// the pass did over the clips the user meant to record over.
fn destructive_status(done: &soundcraft_engine::io::DestructiveTake, midi_clips: usize) -> Option<String> {
    let new_clips = |status: String| {
        if done.added.is_empty() {
            status
        } else {
            crate::localized_format!(
                "{status}; {count} new clip(s) where there was nothing to record over",
                status = status,
                count = done.added.len()
            )
        }
    };
    if done.normal_takes > 0 {
        let mut status = crate::localized_format!("Recorded {count} take(s) as new clips in one undo step", count = done.normal_takes);
        if done.written > 0 {
            status = crate::localized_format!(
                "{status}; {count} clip(s) recorded over in place: Destructive Record can't be undone",
                status = status,
                count = done.written
            );
        }
        Some(new_clips(status))
    } else if done.written > 0 {
        Some(new_clips(crate::localized_format!(
            "Recorded over {count} clip(s) in place: Destructive Record can't be undone",
            count = done.written + midi_clips
        )))
    } else if !done.added.is_empty() {
        Some(crate::localized_format!(
            "Recorded {count} new clip(s) where there was nothing to record over: Destructive Record can't be undone",
            count = done.added.len() + midi_clips
        ))
    } else {
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_punch_keeps_recording_for_the_reported_round_trip() {
        use std::time::Duration;
        let ms = Duration::from_millis;
        // An RME UFX on Core Audio at 256 frames: 321 samples out, 302 in, at 48 kHz.
        let (out, inp) = (Some(ms(6) + Duration::from_micros(687)), Some(ms(6) + Duration::from_micros(292)));
        assert_eq!(punch_tail(out, inp, 0, 48_000.0), Some(ms(12) + Duration::from_micros(979)));
        assert_eq!(punch_tail(None, Some(ms(6)), 0, 48_000.0), None);
        assert_eq!(punch_tail(Some(ms(6)), None, 0, 48_000.0), None);
        assert_eq!(punch_tail(Some(ms(600)), Some(ms(600)), 0, 48_000.0), None);
        // A record offset of -4800 places the take 100 ms earlier: the input records that much longer.
        assert_eq!(punch_tail(out, inp, -4_800, 48_000.0), Some(ms(112) + Duration::from_micros(979)));
        assert_eq!(punch_tail(None, None, -4_800, 48_000.0), Some(ms(100)));
        // A positive one places it later; the round trip still covers the punch.
        assert_eq!(punch_tail(out, inp, 4_800, 48_000.0), Some(ms(12) + Duration::from_micros(979)));
        assert_eq!(punch_tail(None, None, 4_800, 48_000.0), None);
    }

    /// A punch recording with one take; nothing is open, so only the record offset times it.
    fn app_punching(record_offset: Samples) -> SoundApp {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.ui.record_offset = record_offset;
        app.engine.transport.playing = true;
        app.engine.transport.recording = true;
        app.punch = Some(Range::new(48_000, 96_000));
        let take = soundcraft_engine::io::Take { track: TrackId(1), path: std::path::PathBuf::from("take.wav"), channels: 1 };
        let placement_offset = -record_offset;
        app.take_plan = Some(soundcraft_engine::io::Recording {
            start: 0,
            pass: None,
            punch: app.punch,
            placement_offset,
            rate: 48_000,
            takes: vec![take],
            punches: None,
            track_punches: Vec::new(),
        });
        app
    }

    #[test]
    fn a_punch_out_waits_for_its_tail_without_blocking_the_frame() {
        // The longest wait there is: a record offset of -96000 keeps the input open 2 s at 48 kHz.
        let mut app = app_punching(-96_000);
        app.advance_test_clock(std::time::Duration::ZERO);
        let began = std::time::Instant::now();
        app.stop_play();
        assert!(began.elapsed() < std::time::Duration::from_millis(500), "Stop returned after {:?}", began.elapsed());
        assert!(!app.engine.transport.recording && !app.is_playing());
        // The take is finished on the first frame after its tail, as it was after the wait.
        assert!(app.take_plan.is_some(), "the take waits for its tail");
        app.advance_test_clock(std::time::Duration::from_millis(1_999));
        assert_eq!(app.poll_take_tail(), Some(std::time::Duration::from_millis(1)));
        assert!(app.take_plan.is_some(), "not before the tail is over");
        app.advance_test_clock(std::time::Duration::from_millis(1));
        assert_eq!(app.poll_take_tail(), None);
        assert!(app.take_plan.is_none() && app.take_tail.is_none(), "finished once the tail is over");
    }

    /// A Stop among a frame's transport requests starts the punch's tail after that frame polled
    /// for one: the frame still asks to be followed when the tail ends, not at the idle tick a
    /// second later, which a hidden or idle window would wait for.
    #[test]
    fn a_tail_started_by_a_queued_stop_asks_for_its_frame() {
        let ctx = egui::Context::default();
        let frame = |app: &mut SoundApp| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.logic(&ui.ctx().clone()));
            output.textures_delta.clear();
            output.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay)
        };
        // 480 samples: 10 ms at 48 kHz.
        let mut app = app_punching(-480);
        // The first frames of a new context ask for more at once; then only the idle tick is due.
        for _ in 0..3 {
            frame(&mut app);
        }
        app.engine.transport_requests.push(TransportRequest::Stop);
        let delay = frame(&mut app);
        assert!(app.take_tail.is_some(), "the Stop started the tail");
        assert!(delay.is_some_and(|d| d <= std::time::Duration::from_millis(10)), "next frame after {delay:?}");
    }

    /// An input that went away during the tail gives the take nothing more: the take is finished
    /// at once, without holding the frame for the rest of the tail (up to 2 s).
    #[test]
    fn a_tail_whose_input_is_gone_is_finished_without_waiting() {
        let mut app = app_punching(-96_000);
        app.stop_play();
        assert!(app.take_tail.is_some());
        let began = std::time::Instant::now();
        app.end_take_tail();
        assert!(began.elapsed() < std::time::Duration::from_millis(500), "took {:?}", began.elapsed());
        assert!(app.take_tail.is_none() && app.take_plan.is_none());
    }

    #[test]
    fn a_new_pass_finishes_the_take_still_in_its_tail_first() {
        // 480 samples: 10 ms at 48 kHz.
        let mut app = app_punching(-480);
        app.stop_play();
        assert!(app.take_tail.is_some());
        // Play waits out the rest of the tail and finishes the take before it starts.
        app.start_play(0, None, None);
        assert!(app.take_tail.is_none() && app.take_plan.is_none());
    }

    /// A punch out while playing leaves the transport running; after a jump to another position
    /// during its tail (PlayFrom, Locate) the input would take in the new position's audio for the
    /// end of the punch. The take is finished first.
    #[test]
    fn a_jump_while_playing_finishes_the_take_still_in_its_tail_first() {
        for jump in [TransportRequest::PlayFrom(24_000), TransportRequest::Locate(24_000)] {
            let mut app = app_punching(-480);
            app.finish_recording();
            assert!(app.take_tail.is_some() && app.is_playing(), "punched out, still playing");
            app.engine.transport_requests.push(jump.clone());
            app.handle_transport(1.0 / 60.0);
            assert!(app.take_tail.is_none() && app.take_plan.is_none(), "{jump:?}: the take was finished before the jump");
        }
    }

    #[test]
    fn a_take_in_its_tail_is_finished_before_the_session_is_closed() {
        let mut app = app_punching(-480);
        app.stop_play();
        crate::dialogs::ask_to_save(&mut app, "session.close", &json!({}));
        assert!(app.take_tail.is_none() && app.take_plan.is_none());
    }

    /// Save and Save As while a punch is in its tail save the punch: the take is placed first.
    #[test]
    fn a_save_during_a_punch_tail_places_the_take_first() {
        let mut app = app_punching(-480);
        app.stop_play();
        assert!(app.take_tail.is_some());
        let dir = std::env::temp_dir().join(format!("soundcraft-save-in-tail-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("Tail.scsession");
        let _ = app.run("session.save_as", json!({"path": path.to_string_lossy()}));
        assert!(app.take_tail.is_none() && app.take_plan.is_none(), "finished before the save");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A document replaced through the command path (the control channel calls `run` with no
    /// dialog) finishes the punch in its tail first, in the document it was recorded in.
    #[test]
    fn a_session_replaced_by_command_during_a_punch_tail_finishes_the_take_first() {
        for id in ["session.new", "session.close"] {
            let mut app = app_punching(-480);
            app.stop_play();
            assert!(app.take_tail.is_some());
            let _ = app.run(id, json!({}));
            assert!(app.take_tail.is_none() && app.take_plan.is_none(), "{id}: finished before the replacement");
            app.handle_transport(1.0 / 60.0);
            assert!(app.take_plan.is_none(), "{id}: no plan left for the new document");
        }
    }

    /// The punch-out waits for no round trip of a second or more, so placement does not use one
    /// either: both go by `device_round_trip`.
    #[test]
    fn a_round_trip_the_tail_does_not_wait_for_does_not_place_the_take() {
        let ms = std::time::Duration::from_millis;
        assert_eq!(device_round_trip(Some(ms(600)), Some(ms(500))), None);
        assert_eq!(punch_tail(Some(ms(600)), Some(ms(500)), 0, 48_000.0), None);
        assert_eq!(device_round_trip(Some(ms(6)), Some(ms(5))), Some(ms(11)));
        assert_eq!(device_round_trip(None, Some(ms(5))), None);
    }

    #[test]
    fn without_device_timing_only_the_record_offset_places_a_take() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        assert_eq!(app.placement_offset(48_000, None, app.ui.record_offset), 0);
        // A positive record offset places takes later: their first sample follows the start.
        app.ui.record_offset = 100;
        assert_eq!(app.placement_offset(48_000, None, app.ui.record_offset), -100);
        app.ui.record_offset = -64;
        assert_eq!(app.placement_offset(48_000, None, app.ui.record_offset), 64);
    }

    #[test]
    fn the_autosaved_take_plan_carries_the_record_offset() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.ui.record_offset = -128;
        app.plan_recording(Vec::new(), None);
        // Recovery after a crash places the take by the plan as autosaved: as the take would be
        // placed on finishing without device timing.
        let saved = app.take_plan.as_ref().map(|p| p.placement_offset);
        assert_eq!(saved, Some(128));
        assert_eq!(saved, Some(app.placement_offset(app.record_start, None, app.ui.record_offset)));
    }

    #[test]
    fn the_fallback_take_folder_is_made_once_under_the_temporary_folder() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        let a = app.fallback_take_dir().unwrap();
        assert_eq!(a.parent(), Some(std::env::temp_dir().as_path()));
        assert!(a.is_dir());
        assert_eq!(app.fallback_take_dir().unwrap(), a, "the same folder for the rest of the run");
        let _ = std::fs::remove_dir_all(&a);
    }

    /// Punching out (Record pressed again mid-take) ends the take and leaves the transport
    /// running, like QuickPunch: the punch clears, the take is placed inside the punch range,
    /// and playback continues from where it was.
    #[test]
    fn punching_out_while_playing_keeps_the_transport_running() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
        let track = app.engine.session().tracks[0].id;
        // A take already recorded over the punch range, so the punch-out has something to place.
        let take = std::env::temp_dir().join(format!("soundcraft-punch-out-take-{}.wav", std::process::id()));
        let opts = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav);
        std::fs::write(
            &take,
            craft_audio::encode(&craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.0; 96_000]] }, &opts).unwrap(),
        )
        .unwrap();
        app.record_start = 0;
        app.punch = Some(Range { start: 48_000, end: 96_000 });
        app.take_plan = Some(soundcraft_engine::io::Recording {
            start: 0,
            pass: None,
            punch: app.punch,
            placement_offset: 0,
            rate: 48_000,
            takes: vec![soundcraft_engine::io::Take { track, path: take.clone(), channels: 1 }],
            punches: None,
            track_punches: Vec::new(),
        });
        // Punch out two seconds in: the playhead must keep its place, not restart from the top.
        app.start_play(96_000, None, None);
        app.engine.transport.recording = true;
        app.engine.transport_requests.push(TransportRequest::Record);
        app.handle_transport(1.0 / 60.0);
        assert!(!app.engine.transport.recording, "the take ends");
        assert!(app.punch.is_none(), "the punch clears");
        assert!(app.is_playing(), "playback continues after the punch-out");
        assert!(app.engine.transport.position >= 96_000, "the playhead keeps its place instead of restarting");
        let clips = app.engine.session().track(track).unwrap().clips().to_vec();
        assert_eq!(clips.len(), 1, "the take is placed");
        assert_eq!(clips[0].start, 48_000, "the take is trimmed to the punch");
        assert_eq!(clips[0].end(), 96_000, "the take covers the punch");
        let _ = std::fs::remove_file(&take);
    }

    /// The tail is sized by the record offset at the punch-out, and the take is placed by that
    /// one: a more negative offset set during the tail would place the take earlier than the input
    /// it took in covers, and clip the end of the punch.
    #[test]
    fn a_record_offset_changed_during_the_tail_does_not_move_the_take() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
        let track = app.engine.session().tracks[0].id;
        let take = std::env::temp_dir().join(format!("soundcraft-tail-offset-take-{}.wav", std::process::id()));
        let opts = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav);
        std::fs::write(
            &take,
            craft_audio::encode(&craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.0; 96_480]] }, &opts).unwrap(),
        )
        .unwrap();
        // -480 samples: a 10 ms tail, and the take placed 480 samples earlier.
        app.ui.record_offset = -480;
        app.record_start = 0;
        app.punch = Some(Range { start: 48_000, end: 96_000 });
        app.take_plan = Some(soundcraft_engine::io::Recording {
            start: 0,
            pass: None,
            punch: app.punch,
            placement_offset: 480,
            rate: 48_000,
            takes: vec![soundcraft_engine::io::Take { track, path: take.clone(), channels: 1 }],
            punches: None,
            track_punches: Vec::new(),
        });
        app.advance_test_clock(std::time::Duration::ZERO);
        app.start_play(0, None, None);
        app.engine.transport.recording = true;
        app.stop_play();
        assert!(app.take_tail.is_some(), "the punch takes in its tail");
        app.ui.record_offset = -24_000;
        app.advance_test_clock(std::time::Duration::from_millis(10));
        assert_eq!(app.poll_take_tail(), None);
        let clips = app.engine.session().track(track).unwrap().clips().to_vec();
        assert_eq!(clips.len(), 1, "the take is placed");
        assert_eq!((clips[0].start, clips[0].end()), (48_000, 96_000), "the take covers the whole punch");
        let _ = std::fs::remove_file(&take);
    }

    /// Destructive Record over a clip whose audio is not saved in the session's folder yet (an
    /// import not saved since) can't write in place: the take, over the clip and past its end, is
    /// a normal take. The status line leads with that and names the clip, instead of reporting the
    /// pass as recorded in place or as recorded over nothing, and one Undo takes all of it out.
    #[test]
    fn a_destructive_pass_that_cannot_write_in_place_says_so() {
        let dir = std::env::temp_dir().join(format!("soundcraft-destructive-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = |path: &std::path::Path, value: f32, frames: usize| {
            let buf = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![value; frames]] };
            std::fs::write(path, craft_audio::encode(&buf, &craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav)).unwrap()).unwrap();
        };
        let (imported, take) = (dir.join("F.wav"), dir.join("Take.wav"));
        wav(&imported, 0.0, 48_000);
        wav(&take, 0.5, 48_000);
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
        let track = app.engine.session().tracks[0].id;
        app.run("file.import_audio", json!({"path": imported.to_string_lossy(), "track": track.0, "at": 0})).unwrap();
        app.run("options.destructive_record", json!({"value": true})).unwrap();
        app.record_start = 24_000;
        app.take_plan = Some(soundcraft_engine::io::Recording {
            start: 24_000,
            pass: None,
            punch: None,
            placement_offset: 0,
            rate: 48_000,
            takes: vec![soundcraft_engine::io::Take { track, path: take.clone(), channels: 1 }],
            punches: None,
            track_punches: Vec::new(),
        });
        app.destructive_pass = true;
        app.start_play(72_000, None, None);
        app.engine.transport.recording = true;
        app.engine.transport_requests.push(TransportRequest::Record);
        app.handle_transport(1.0 / 60.0);
        let status = app.ui.status.clone();
        assert!(status.starts_with("Recorded 1 take(s) as new clips in one undo step"), "{status}");
        assert!(status.contains("F wasn't overwritten: its audio is not saved in the session's folder yet"), "{status}");
        assert!(!status.contains("in place") && !status.contains("nothing to record over"), "{status}");
        let clips = app.engine.session().track(track).unwrap().clips().to_vec();
        assert_eq!(
            clips.iter().map(|c| (c.start, c.length)).collect::<Vec<_>>(),
            vec![(0, 24_000), (24_000, 48_000)],
            "one take clip, over F and past its end"
        );
        app.run("edit.undo", json!({})).unwrap();
        let clips = app.engine.session().track(track).unwrap().clips().to_vec();
        assert_eq!(clips.iter().map(|c| (c.start, c.length)).collect::<Vec<_>>(), vec![(0, 48_000)], "one Undo takes all of the take out");
        let decoded = craft_audio::decode(&std::fs::read(&imported).unwrap(), None).unwrap().1;
        assert!(decoded.channels[0].iter().all(|v| *v == 0.0), "the imported file is never changed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Record press while recording but not playing (a player that died mid-take, say)
    /// still stops everything, from where it was.
    #[test]
    fn a_record_press_while_recording_but_stopped_still_stops() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.start_play(96_000, None, None);
        app.engine.transport.playing = false;
        app.engine.transport.recording = true;
        app.engine.transport_requests.push(TransportRequest::Record);
        app.handle_transport(1.0 / 60.0);
        assert!(!app.engine.transport.recording);
        assert!(!app.is_playing());
        assert_eq!(app.engine.transport.position, 96_000, "the playhead stays where it stopped");
    }

    /// A session playing with one record-enabled track of `kind` (`mono` audio or `midi`), and a
    /// MIDI keyboard connected.
    fn playing_with_armed(kind: &str) -> SoundApp {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        let new = if kind == "midi" { json!({"kind": "midi"}) } else { json!({"count": 1, "format": kind}) };
        app.run("track.new", new).unwrap();
        let track = app.engine.session().tracks[0].id;
        app.run("mix.record_arm", json!({"tracks": [track.0], "value": true})).unwrap();
        app.midi_inputs = Some(soundcraft_playback::midi::MidiInputs::with_port_names(Vec::new(), vec!["Keys".into()]));
        app.start_play(48_000, None, None);
        app
    }

    /// Normal, Loop and Destructive Record: Record during playback does not punch audio in. Audio
    /// punches on the fly only in QuickPunch, TrackPunch and DestructivePunch; in the other modes a
    /// punch is set up as a record range before recording. The status line says how to punch
    /// instead of the press doing nothing silently.
    #[test]
    fn record_while_playing_does_not_punch_audio_in_without_punch_recording() {
        for mode in [None, Some("options.loop_record"), Some("options.destructive_record")] {
            let mut app = playing_with_armed("mono");
            if let Some(id) = mode {
                app.run(id, json!({"value": true})).unwrap();
            }
            app.engine.transport_requests.push(TransportRequest::Record);
            app.handle_transport(1.0 / 60.0);
            assert!(!app.engine.transport.recording, "{mode:?}: no punch-in");
            assert!(app.take_plan.is_none(), "{mode:?}: nothing armed for a take");
            assert!(app.is_playing(), "{mode:?}: playback goes on");
            assert!(app.ui.status.contains("Punch Recording"), "{mode:?}: {}", app.ui.status);
        }
    }

    /// In the punch modes, Options › Punch Recording (QuickPunch), TrackPunch and DestructivePunch,
    /// Record during playback punches in, as before: the press goes on to arm the input (here
    /// there is no input device, so that is what the status line reports, not the Punch Recording
    /// hint).
    #[test]
    fn record_while_playing_punches_audio_in_with_punch_recording() {
        for id in ["options.quickpunch", "options.trackpunch", "options.destructive_punch"] {
            let mut app = playing_with_armed("mono");
            app.run(id, json!({"value": true})).unwrap();
            // TrackPunch records the tracks enabled for it; DestructivePunch punches into the
            // track's file from the session start, here one minute long.
            let track = app.engine.session().tracks[0].id;
            app.run("mix.trackpunch", json!({"tracks": [track.0], "value": true})).unwrap();
            app.engine.destructive_punch_minutes = 1;
            let s = app.engine.session_mut();
            let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.0; 48_000 * 60]] };
            let src = soundcraft_engine::io::add_source(s, "DPE", audio, None, soundcraft_model::FileFormat::Wav);
            let id = s.new_clip_id();
            s.track_mut(track).unwrap().playlist_mut().unwrap().clips.push(soundcraft_model::Clip::audio(id, "DPE", src, 0, 0, 48_000 * 60));
            app.engine.transport_requests.push(TransportRequest::Record);
            app.handle_transport(1.0 / 60.0);
            assert!(!app.ui.status.contains("Punch Recording"), "{id}: {}", app.ui.status);
            assert!(app.ui.status.contains("no audio input device"), "{id}: {}", app.ui.status);
        }
    }

    /// MIDI is punched on the fly in Normal Record mode too: a MIDI track punches in during
    /// playback with Punch Recording off.
    #[test]
    fn record_while_playing_punches_midi_in_without_punch_recording() {
        let mut app = playing_with_armed("midi");
        app.engine.transport_requests.push(TransportRequest::Record);
        app.handle_transport(1.0 / 60.0);
        assert!(app.engine.transport.recording, "{}", app.ui.status);
        assert!(app.is_playing());
        assert_eq!(app.record_start, 48_000, "the punch starts at the playhead");
    }

    /// Audio and MIDI tracks armed, Punch Recording off: the MIDI tracks punch in and the status
    /// line says the audio tracks did not, so the pass is never quietly MIDI-only.
    #[test]
    fn record_while_playing_punches_only_midi_in_and_says_so() {
        let mut app = playing_with_armed("midi");
        app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
        let audio = app.engine.session().tracks[1].id;
        app.run("mix.record_arm", json!({"tracks": [audio.0], "value": true})).unwrap();
        app.engine.transport_requests.push(TransportRequest::Record);
        app.handle_transport(1.0 / 60.0);
        assert!(app.engine.transport.recording);
        assert!(app.take_plan.as_ref().is_some_and(|p| p.takes.is_empty()), "no audio take is armed");
        assert!(app.ui.status.contains("only the MIDI tracks"), "{}", app.ui.status);
    }

    /// A session with one record-enabled mono track, Punch Recording on, playing from 0 with its
    /// take file recording in the background (a written file stands in for the recorder, which a
    /// headless app has none of). Returns the app, the track and the take file.
    fn punch_pass_playing(name: &str) -> (SoundApp, TrackId, std::path::PathBuf) {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
        let track = app.engine.session().tracks[0].id;
        app.run("mix.record_arm", json!({"tracks": [track.0], "value": true})).unwrap();
        app.run("options.quickpunch", json!({"value": true})).unwrap();
        let take = std::env::temp_dir().join(format!("soundcraft-{name}-{}.wav", std::process::id()));
        let opts = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav);
        let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.25; 240_000]] };
        std::fs::write(&take, craft_audio::encode(&audio, &opts).unwrap()).unwrap();
        app.start_play(0, None, None);
        assert!(app.punch_pass.is_some(), "playing with Punch Recording on starts a punch pass");
        app.take_plan = Some(soundcraft_engine::io::Recording {
            start: 0,
            pass: None,
            punch: None,
            placement_offset: 0,
            rate: 48_000,
            takes: vec![soundcraft_engine::io::Take { track, path: take.clone(), channels: 1 }],
            punches: Some(Vec::new()),
            track_punches: Vec::new(),
        });
        (app, track, take)
    }

    /// Presses Record with the playhead at `at`.
    fn record_at(app: &mut SoundApp, at: Samples) {
        app.engine.transport.position = at;
        app.engine.transport_requests.push(TransportRequest::Record);
        app.handle_transport(1.0 / 60.0);
    }

    /// With Punch Recording on, a pass records one file per track from play start to Stop; two
    /// punches during it become two clips cut from that file at the punches (so they can be trimmed
    /// open into what was recorded around them), and one Undo takes both away.
    #[test]
    fn a_punch_pass_places_a_clip_per_punch_from_one_file_and_undoes_in_one_step() {
        let (mut app, track, take) = punch_pass_playing("punch-pass");
        let punches = [Range::new(48_000, 96_000), Range::new(144_000, 192_000)];
        for p in punches {
            record_at(&mut app, p.start);
            assert!(app.engine.transport.recording, "punched in at {}", p.start);
            record_at(&mut app, p.end);
            assert!(!app.engine.transport.recording && app.is_playing(), "punched out at {}, playing on", p.end);
            assert!(app.engine.session().track(track).unwrap().clips().is_empty(), "the punches are placed at Stop");
            assert!(app.engine.blocked_while_recording("session.open"), "the pass's file still records between punches");
        }
        let history = app.engine.undo_history().len();
        app.engine.transport.position = 230_000;
        app.stop_play();
        assert!(!app.engine.transport.punch_pass, "Stop ends the pass");
        let clips = app.engine.session().track(track).unwrap().clips().to_vec();
        assert_eq!(clips.len(), punches.len(), "one clip per punch");
        for (clip, p) in clips.iter().zip(punches) {
            assert_eq!((clip.start, clip.end()), (p.start, p.end), "{}", clip.name);
            assert_eq!(clip.source_offset(), p.start, "{} points into the pass file at its punch", clip.name);
            assert_eq!(clip.source(), clips[0].source(), "one file for the pass");
        }
        assert_eq!(app.engine.undo_history().len(), history + 1, "one undo step for the pass");
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.engine.session().track(track).unwrap().clips().is_empty(), "one Undo removes every punch");
        let _ = std::fs::remove_file(&take);
    }

    /// Every clip of a punch pass points into the pass's file by the same placement offset, at
    /// punches that fall between buffers too: its offset in the file less its start is that offset
    /// (here the record offset alone, no device timing it), whatever the record offset is.
    #[test]
    fn a_punch_pass_places_every_punch_by_the_placement_offset() {
        for record_offset in [0, -664] {
            let (mut app, track, take) = punch_pass_playing(&format!("punch-pass-offset{record_offset}"));
            app.ui.record_offset = record_offset;
            for p in [Range::new(48_123, 96_789), Range::new(120_001, 150_777)] {
                record_at(&mut app, p.start);
                record_at(&mut app, p.end);
            }
            record_at(&mut app, 200_017);
            app.engine.transport.position = 230_000;
            app.stop_play();
            while app.poll_take_tail().is_some() {
                app.advance_test_clock(std::time::Duration::from_millis(100));
            }
            let clips = app.engine.session().track(track).unwrap().clips().to_vec();
            assert_eq!(clips.len(), 3, "{record_offset}");
            for c in &clips {
                assert_eq!(c.source_offset() - c.start, -record_offset, "{} with record offset {record_offset}", c.name);
            }
            let _ = std::fs::remove_file(&take);
        }
    }

    /// Stopping while punched in ends the last punch at the stop; a pass played through without a
    /// punch places nothing and leaves no file behind.
    #[test]
    fn a_punch_pass_ends_its_last_punch_at_stop_and_one_without_punches_leaves_no_file() {
        let (mut app, track, take) = punch_pass_playing("punch-pass-stop");
        record_at(&mut app, 48_000);
        app.engine.transport.position = 120_000;
        app.stop_play();
        let clips = app.engine.session().track(track).unwrap().clips().to_vec();
        assert_eq!(clips.iter().map(|c| (c.start, c.end())).collect::<Vec<_>>(), vec![(48_000, 120_000)]);
        let _ = std::fs::remove_file(&take);

        let (mut app, track, take) = punch_pass_playing("punch-pass-none");
        let status = app.ui.status.clone();
        app.engine.transport.position = 120_000;
        app.stop_play();
        assert!(app.engine.session().track(track).unwrap().clips().is_empty());
        assert!(!take.exists(), "a pass without a punch leaves no file");
        assert_eq!(app.ui.status, status, "playing through says nothing");
    }

    /// TrackPunch: both tracks record-enabled and TrackPunch-enabled record in the background from
    /// play start and both punch in with the transport; a click on one track's Record button then
    /// punches it out alone (record enable off, TrackPunch kept), and another click punches it back
    /// in. A track not enabled for TrackPunch ignores its Record button during the pass. Stop
    /// places each track's own punches in one step, and both enables stay for the next pass.
    #[test]
    fn trackpunch_punches_each_track_with_its_own_record_button() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.run("track.new", json!({"count": 2, "format": "mono"})).unwrap();
        let (a, b) = (app.engine.session().tracks[0].id, app.engine.session().tracks[1].id);
        app.run("options.trackpunch", json!({"value": true})).unwrap();
        app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
        let other = app.engine.session().tracks[2].id;
        app.trackpunch_record_click(a);
        app.trackpunch_record_click(b);
        assert!(!app.record_click_ignored(other), "outside a pass every Record button works");
        let opts = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav);
        let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.25; 240_000]] };
        let files: Vec<_> =
            ["tp-a", "tp-b"].iter().map(|n| std::env::temp_dir().join(format!("soundcraft-{n}-{}.wav", std::process::id()))).collect();
        for f in &files {
            std::fs::write(f, craft_audio::encode(&audio, &opts).unwrap()).unwrap();
        }
        app.start_play(0, None, None);
        assert!(app.punch_pass.as_ref().is_some_and(|p| p.tracks.is_some()), "a TrackPunch pass");
        app.take_plan = Some(soundcraft_engine::io::Recording {
            start: 0,
            pass: None,
            punch: None,
            rate: 48_000,
            takes: [a, b].iter().zip(&files).map(|(t, f)| soundcraft_engine::io::Take { track: *t, path: f.clone(), channels: 1 }).collect(),
            punches: Some(Vec::new()),
            track_punches: Vec::new(),
            placement_offset: 0,
        });
        record_at(&mut app, 24_000);
        assert!(app.engine.transport.recording, "the transport punches in");
        assert_eq!(app.trackpunch_look(a), Some(TrackPunchLook::Recording));
        assert!(app.record_click_ignored(other), "a track not enabled for TrackPunch ignores its Record button");
        app.engine.transport.position = 36_000;
        app.trackpunch_record_click(other);
        app.handle_transport(1.0 / 60.0);
        assert_eq!(app.trackpunch_look(other), Some(TrackPunchLook::Off), "the click did nothing");
        assert!(!app.record_click_ignored(a));
        app.engine.transport.position = 48_000;
        app.trackpunch_record_click(a);
        app.handle_transport(1.0 / 60.0);
        assert_eq!(app.trackpunch_look(a), Some(TrackPunchLook::Enabled), "punched out: TrackPunch stays");
        app.engine.transport.position = 96_000;
        app.trackpunch_record_click(a);
        app.handle_transport(1.0 / 60.0);
        assert_eq!(app.trackpunch_look(a), Some(TrackPunchLook::Recording), "punched back in");
        let history = app.engine.undo_history().len();
        app.engine.transport.position = 144_000;
        app.stop_play();
        let spans =
            |t: TrackId| app.engine.session().track(t).unwrap().clips().iter().map(|c| (c.start, c.end(), c.source_offset())).collect::<Vec<_>>();
        assert_eq!(spans(a), vec![(24_000, 48_000, 24_000), (96_000, 144_000, 96_000)], "A punched out and back in by its own button");
        assert_eq!(spans(b), vec![(24_000, 144_000, 24_000)], "B recorded from the transport punch-in to Stop");
        assert!(spans(other).is_empty());
        assert_eq!(app.engine.undo_history().len(), history + 1, "one undo step for the pass");
        assert_eq!(app.engine.trackpunch, vec![a, b], "the enables stay after Stop");
        assert_eq!(app.trackpunch_look(a), Some(TrackPunchLook::Armed), "it blinks again after Stop");
        for f in &files {
            let _ = std::fs::remove_file(f);
        }
    }

    /// TrackPunch: a track that is TrackPunch-enabled but not record-enabled (steady blue) does not
    /// record when Record+Play runs the transport in record for another track that has both.
    #[test]
    fn trackpunch_enabled_only_track_does_not_record() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.run("track.new", json!({"count": 2, "format": "mono"})).unwrap();
        let (a, b) = (app.engine.session().tracks[0].id, app.engine.session().tracks[1].id);
        app.run("options.trackpunch", json!({"value": true})).unwrap();
        app.trackpunch_record_click(a);
        app.run("mix.trackpunch", json!({"tracks": [b.0]})).unwrap();
        assert_eq!(app.trackpunch_look(b), Some(TrackPunchLook::Enabled));
        let opts = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav);
        let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.25; 240_000]] };
        let files: Vec<_> =
            ["tpb-a", "tpb-b"].iter().map(|n| std::env::temp_dir().join(format!("soundcraft-{n}-{}.wav", std::process::id()))).collect();
        for f in &files {
            std::fs::write(f, craft_audio::encode(&audio, &opts).unwrap()).unwrap();
        }
        app.start_play(0, None, None);
        app.take_plan = Some(soundcraft_engine::io::Recording {
            start: 0,
            pass: None,
            punch: None,
            rate: 48_000,
            takes: [a, b].iter().zip(&files).map(|(t, f)| soundcraft_engine::io::Take { track: *t, path: f.clone(), channels: 1 }).collect(),
            punches: Some(Vec::new()),
            track_punches: Vec::new(),
            placement_offset: 0,
        });
        record_at(&mut app, 0);
        assert!(app.engine.transport.recording, "the transport records");
        assert_eq!(app.trackpunch_look(b), Some(TrackPunchLook::Enabled), "steady blue: not recording");
        app.engine.transport.position = 96_000;
        app.stop_play();
        assert_eq!(app.engine.session().track(a).unwrap().clips().len(), 1, "A records");
        assert!(app.engine.session().track(b).unwrap().clips().is_empty(), "B, TrackPunch-enabled only, records nothing");
        for f in &files {
            let _ = std::fs::remove_file(f);
        }
    }

    /// TrackPunch Record button clicks while stopped. Right click: grey to blue to grey, and from
    /// blinking (both enables) to grey, clearing both. Left click: grey to blinking (one click sets
    /// both), blue to blinking, blinking to blue (record enable off, TrackPunch kept).
    #[test]
    fn trackpunch_record_button_clicks_step_through_its_states() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
        let t = app.engine.session().tracks[0].id;
        assert_eq!(app.trackpunch_look(t), None, "only in TrackPunch mode");
        app.run("options.trackpunch", json!({"value": true})).unwrap();
        let right = |app: &mut SoundApp| app.run("mix.trackpunch", json!({"tracks": [t.0]})).unwrap();
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Off));
        right(&mut app);
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Enabled), "right click: grey to blue");
        right(&mut app);
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Off), "right click: blue to grey");
        app.trackpunch_record_click(t);
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Armed), "left click: grey to blinking");
        app.trackpunch_record_click(t);
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Enabled), "left click: blinking to blue");
        app.trackpunch_record_click(t);
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Armed), "left click: blue to blinking");
        right(&mut app);
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Off), "right click: blinking to grey");
        assert!(!app.engine.session().track(t).unwrap().mixer.record_arm && app.engine.trackpunch.is_empty(), "both cleared");
        let labels = [TrackPunchLook::Off, TrackPunchLook::Enabled, TrackPunchLook::Armed, TrackPunchLook::Recording].map(TrackPunchLook::label);
        assert!(labels.iter().enumerate().all(|(i, l)| !labels[..i].contains(l)), "each state has its own name: {labels:?}");
    }

    /// TrackPunch with only TrackPunch-enabled tracks that are not record-enabled (steady blue):
    /// Record is not refused. From stop it goes on to arm the input (no input device here, so that
    /// is what the status line reports); in a pass the transport rolls in record, the blue track
    /// records nothing, and a left click on it mid-pass punches it in.
    #[test]
    fn trackpunch_enabled_only_tracks_roll_in_record_without_a_take() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
        let t = app.engine.session().tracks[0].id;
        app.run("options.trackpunch", json!({"value": true})).unwrap();
        app.run("mix.trackpunch", json!({"tracks": [t.0]})).unwrap();
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Enabled));
        record_at(&mut app, 0);
        assert_ne!(app.ui.status, NO_TRACKPUNCH_TRACK, "not refused");
        assert!(app.ui.status.contains("no audio input device"), "{}", app.ui.status);

        let file = std::env::temp_dir().join(format!("soundcraft-tp-blue-{}.wav", std::process::id()));
        let opts = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav);
        let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.25; 240_000]] };
        std::fs::write(&file, craft_audio::encode(&audio, &opts).unwrap()).unwrap();
        app.start_play(0, None, None);
        app.take_plan = Some(soundcraft_engine::io::Recording {
            start: 0,
            pass: None,
            punch: None,
            rate: 48_000,
            takes: vec![soundcraft_engine::io::Take { track: t, path: file.clone(), channels: 1 }],
            punches: Some(Vec::new()),
            track_punches: Vec::new(),
            placement_offset: 0,
        });
        record_at(&mut app, 24_000);
        assert!(app.engine.transport.recording && app.is_playing(), "the transport rolls in record: {}", app.ui.status);
        assert_ne!(app.ui.status, NO_TRACKPUNCH_TRACK, "not refused");
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Enabled), "steady blue: no take");
        app.engine.transport.position = 96_000;
        app.trackpunch_record_click(t);
        app.handle_transport(1.0 / 60.0);
        assert_eq!(app.trackpunch_look(t), Some(TrackPunchLook::Recording), "a left click punches the blue track in");
        app.engine.transport.position = 144_000;
        app.stop_play();
        let spans = app.engine.session().track(t).unwrap().clips().iter().map(|c| (c.start, c.end())).collect::<Vec<_>>();
        assert_eq!(spans, vec![(96_000, 144_000)], "only from the click on");
        let _ = std::fs::remove_file(&file);
    }

    /// TrackPunch with no TrackPunch-enabled track (record-enabled tracks or not): Record refuses
    /// and says so, and the transport does not start.
    #[test]
    fn trackpunch_without_an_enabled_track_refuses_to_record() {
        for (armed, punch) in [(false, false), (true, false)] {
            let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
            app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
            let t = app.engine.session().tracks[0].id;
            app.run("options.trackpunch", json!({"value": true})).unwrap();
            app.run("mix.record_arm", json!({"tracks": [t.0], "value": armed})).unwrap();
            app.run("mix.trackpunch", json!({"tracks": [t.0], "value": punch})).unwrap();
            app.engine.transport_requests.push(TransportRequest::Record);
            app.handle_transport(1.0 / 60.0);
            assert!(!app.engine.transport.recording && !app.is_playing(), "armed {armed}, TrackPunch {punch}: nothing starts");
            assert_eq!(app.ui.status, NO_TRACKPUNCH_TRACK, "armed {armed}, TrackPunch {punch}");
        }
    }

    /// DestructivePunch punches into each enabled track's file from the session start: without
    /// one, Play (and Record) is refused with a dialog offering Prepare DPE Tracks; after it,
    /// Play starts. A track's recording stops at the end of its file while playback goes on.
    #[test]
    fn destructive_punch_without_a_file_refuses_play_and_offers_prepare() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.run("track.new", json!({"count": 1, "format": "mono"})).unwrap();
        let t = app.engine.session().tracks[0].id;
        app.run("options.destructive_punch", json!({"value": true})).unwrap();
        app.run("mix.trackpunch", json!({"tracks": [t.0]})).unwrap();
        app.run("mix.record_arm", json!({"tracks": [t.0], "value": true})).unwrap();
        app.engine.destructive_punch_minutes = 1;
        app.start_play(0, None, None);
        assert!(!app.is_playing(), "Play is refused");
        assert_eq!(app.dialogs.open_name(), Some("prepare_dpe"));
        assert!(app.ui.status.contains("Prepare DPE Tracks"), "{}", app.ui.status);
        app.dialogs.open = None;
        app.engine.transport_requests.push(TransportRequest::Record);
        app.handle_transport(1.0 / 60.0);
        assert!(!app.engine.transport.recording && !app.is_playing(), "Record does not start either");
        assert_eq!(app.dialogs.open_name(), Some("prepare_dpe"));
        app.dialogs.open = None;

        // A clip to prepare from, then Prepare DPE Tracks (the dialog's button) and Play again.
        let s = app.engine.session_mut();
        let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.1; 4_800]] };
        let src = soundcraft_engine::io::add_source(s, "Take", audio, None, soundcraft_model::FileFormat::Wav);
        let id = s.new_clip_id();
        s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(soundcraft_model::Clip::audio(id, "Take", src, 0, 0, 4_800));
        app.run("options.prepare_dpe_tracks", json!({})).unwrap();
        app.start_play(0, None, None);
        assert!(app.is_playing() && app.dialogs.open.is_none(), "{}", app.ui.status);

        // Punched in near the end of the one-minute file: the punch stops at its end.
        let len = app.engine.destructive_punch_len();
        app.take_plan = Some(soundcraft_engine::io::Recording {
            start: 0,
            pass: None,
            punch: None,
            rate: 48_000,
            takes: vec![soundcraft_engine::io::Take { track: t, path: std::env::temp_dir().join("soundcraft-dp-unused.wav"), channels: 1 }],
            punches: Some(Vec::new()),
            track_punches: Vec::new(),
            placement_offset: 0,
        });
        app.engine.transport.recording = true;
        app.engine.transport.position = len - 4_800;
        app.follow_track_punches();
        app.engine.transport.position = len + 48_000;
        app.follow_track_punches();
        let punches = app.punch_pass.as_ref().and_then(|p| p.tracks.clone()).unwrap();
        assert_eq!(punches[0].punches, vec![Range::new(len - 4_800, len)], "recording stopped at the end of the file");
        assert!(punches[0].open.is_none() && app.is_playing(), "playback goes on");
    }
}
