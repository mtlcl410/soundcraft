//! MIDI input devices: opening them, following hotplug, and turning what is played during a
//! record pass into MIDI clips.

use super::{Range, Samples, SoundApp, json};
use soundcraft_engine::io::{MidiPass, MidiRecordFilter, MidiRecordInput, MidiTakeEvent};
use soundcraft_playback::midi::{MidiInputs, RetroMidi};

/// What was played on the MIDI inputs outside record passes, for Event › Retrospective Record.
///
/// It holds the last playback only: what was played from one Play to its Stop, with where that
/// playback started and stopped. Nothing is kept while the transport stands still. A new Play
/// starts the buffer over, whether or not anything is played in it, and so does a move while
/// playing (Locate, or playing on from elsewhere): what was played before it, and a key held
/// across it, are let go. At most [`soundcraft_engine::io::MAX_RETRO_EVENTS`] events, the oldest
/// leaving first (counted as lost). A record pass empties it, and so do a new document and
/// Retrospective Record once it made a clip from it after Stop; made while playing, the buffer
/// starts over from the playhead, so the next one holds what is played after it. Punching out
/// while the transport plays on starts it over from there.
///
/// When the audio engine fills it ([`Self::filled_by_engine`]), the engine marks where it applied
/// the Play (or move) and the Stop, and where the loop went round. What arrives before the mark of
/// the Play that began the buffer was played before it (the engine takes in what was played since
/// its last callback before it reads a Stop and a new Play): it is let go, also after a new
/// document. What was played up to the Stop is ahead of that mark, and Retrospective Record waits
/// for it ([`SoundApp::await_retro_stop`]). The marks of the rounds stay among the events: round a
/// loop, a key held over the loop end is one note, as long as it was held, that runs past the end
/// of the clip ([`unroll`]).
#[derive(Debug, Default)]
pub(crate) struct RetroBuffer {
    events: std::collections::VecDeque<RetroMidi>,
    /// The last playback: where it started, and where it stopped (`None` while it runs).
    pass: Option<(Samples, Option<Samples>)>,
    /// The loop the playback goes round, if any.
    looped: Option<Range>,
    /// Events that did not reach the buffer (the audio thread's queue was full) or left it at the cap.
    lost: u64,
    /// The audio engine fills the buffer for this playback and marks its Stop and the rounds of
    /// its loop.
    engine: bool,
    /// The number of the Play or move ([`soundcraft_playback::Player::play`],
    /// [`soundcraft_playback::Player::locate`]) whose mark has not come in yet: until it does,
    /// what comes in was played before this playback.
    awaiting: Option<u64>,
    /// The audio engine's mark of the Stop of this playback came in: nothing of it follows.
    stop_seen: bool,
    /// The MIDI Input Filter in effect when the playback (or what the buffer holds of it) started:
    /// it keeps out of the clip what a record pass started then would keep out
    /// ([`SoundApp::begin_retro`]). Without it, the one in effect at Retrospective Record.
    filter: Option<MidiRecordFilter>,
    /// Marks of the loop going round among `events`: they are not messages, and do not count
    /// towards the cap or as lost.
    wraps: usize,
    /// The buffer started over after a Retrospective Record while the playback ran: the next one
    /// adds to what is on the tracks and clears nothing, and (outside a loop) what this buffer
    /// holds of before the restart point goes at that point.
    restarted: bool,
}

impl RetroBuffer {
    /// A playback starts at `from` (round `looped`, if any), or the running one moved there:
    /// what came before is let go.
    pub(crate) fn begin(&mut self, from: Samples, looped: Option<Range>) {
        self.clear();
        self.pass = Some((from, None));
        self.looped = looped;
    }

    /// Retrospective Record made a clip while the playback runs: the buffer starts over at `at`,
    /// still filled by the audio engine as before, round the same loop, keeping out what `filter`
    /// (in effect now) does. The next one adds to what is on the tracks and clears nothing.
    fn restart(&mut self, at: Samples, filter: MidiRecordFilter) {
        let (engine, looped) = (self.engine, self.looped);
        self.begin(at, looped);
        self.engine = engine;
        self.filter = Some(filter);
        self.restarted = true;
    }

    /// Let the oldest events go past [`soundcraft_engine::io::MAX_RETRO_EVENTS`], counted as lost.
    fn trim(&mut self) {
        while self.events.len().saturating_sub(self.wraps) > soundcraft_engine::io::MAX_RETRO_EVENTS {
            match self.events.pop_front() {
                Some(e) if e.is_wrap() => self.wraps = self.wraps.saturating_sub(1),
                Some(_) => self.lost = self.lost.saturating_add(1),
                None => break,
            }
        }
    }

    /// The audio engine fills the buffer for the playback just begun, and marks where it applied
    /// its Stop; and, when `play` is the number of the Play or move that began it, where it
    /// applied that.
    pub(crate) fn filled_by_engine(&mut self, play: Option<u64>) {
        self.engine = true;
        self.awaiting = play;
    }

    /// The playback stopped, and the audio engine has not yet marked that it applied the Stop:
    /// what was played just before it may still be on the way.
    fn stop_owed(&self) -> bool {
        self.engine && !self.stop_seen && matches!(self.pass, Some((_, Some(_))))
    }

    /// What was played, read in a line: round a loop, a key held over the loop end is released
    /// as long after its press as it was held ([`unroll`]).
    fn played(&self) -> Vec<RetroMidi> {
        let events: Vec<RetroMidi> = self.events.iter().copied().collect();
        match self.looped {
            Some(l) => unroll(&events, l, self.engine),
            None => events.into_iter().filter(|e| !e.is_wrap()).collect(),
        }
    }

    /// The playback stopped at `at`.
    pub(crate) fn end(&mut self, at: Samples) {
        if let Some((_, stop)) = &mut self.pass {
            stop.get_or_insert(at);
        }
    }

    /// Keep `got`, collected from the audio thread (played while a playback ran).
    fn keep(&mut self, got: &[RetroMidi]) {
        if self.pass.is_none() {
            return;
        }
        for e in got {
            // Before the mark of its Play or move: played before the playback began there.
            if let Some(play) = e.play() {
                if self.awaiting.is_some_and(|a| play >= a) {
                    self.awaiting = None;
                }
                continue;
            }
            if self.awaiting.is_some() {
                continue;
            }
            // Nothing of the playback comes after its Stop.
            if self.stop_seen {
                return;
            }
            if e.is_stop() {
                self.stop_seen = true;
                continue;
            }
            self.events.push_back(*e);
            self.wraps += usize::from(e.is_wrap());
            self.trim();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.events.clear();
        self.pass = None;
        self.looped = None;
        self.lost = 0;
        self.engine = false;
        self.awaiting = None;
        self.stop_seen = false;
        self.filter = None;
        self.wraps = 0;
        self.restarted = false;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

impl SoundApp {
    /// Whether a MIDI input port is open.
    pub(crate) fn midi_connected(&self) -> bool {
        self.midi_inputs.as_ref().is_some_and(|m| m.feed().connected() > 0)
    }

    /// Hand the MIDI inputs to a (new) audio engine.
    pub(crate) fn attach_midi(&self, player: &soundcraft_playback::Player) {
        if let Some(m) = &self.midi_inputs {
            // A pass the old engine never confirmed is not this one's to answer: it starts idle.
            m.feed().forgive_passes();
            player.set_midi(std::sync::Arc::clone(m.feed()));
        }
    }

    /// Whether the audio engine still owes the confirmation of an earlier record pass
    /// ([`Self::await_midi_capture`] gave up on it): a pass that records MIDI waits for it
    /// (`MidiFeed::pass_owed` says why).
    pub(crate) fn midi_pass_pending(&self) -> bool {
        self.midi_inputs.as_ref().is_some_and(|m| m.feed().pass_owed())
    }

    /// A record pass starts: whatever was played before is not part of it.
    pub(crate) fn begin_midi_take(&mut self) {
        // Nor is it kept for Retrospective Record any longer.
        self.collect_retro();
        self.retro.clear();
        if let Some(m) = &self.midi_inputs {
            m.feed().take_recorded(&mut self.midi_take);
            m.feed().take_recorded_lost();
        }
        self.midi_take.clear();
        self.midi_take_lost = 0;
        self.midi_take_inputs = soundcraft_engine::io::midi_record_inputs(&self.engine);
        // From here on what is played belongs to the pass (punching in while playing: also what
        // the audio engine takes in before it hears of the pass).
        if let Some(m) = &self.midi_inputs {
            m.feed().begin_pass();
        }
    }

    /// A record pass is about to be stopped: its number on the MIDI feed, when there is MIDI to
    /// wait for. The audio engine is told to stop recording with it
    /// (`Player::end_recording`) and answers for that pass alone ([`Self::await_midi_capture`]).
    ///
    /// That is decided by what the pass set out to record, not by the devices connected now: a
    /// pass whose last device was unplugged before Stop still has its notes on the way to the
    /// take, and the engine still has to say it is done with it before another pass starts.
    pub(crate) fn end_midi_pass(&self) -> Option<u64> {
        let feed = self.midi_inputs.as_ref()?.feed();
        midi_pass_waits(self.player.is_some(), self.midi_take_inputs.len()).then(|| feed.end_pass())
    }

    /// After the audio engine was told to stop recording: wait until it has written down the MIDI
    /// played up to the stop of `pass`, so that a note pressed just before Stop is in the clip.
    /// That takes one audio callback (milliseconds). An audio device that has stopped calling
    /// back never answers; the wait gives up after a tenth of a second and the take is built
    /// from what is there. False when it gave up: the take may lack its last notes. The answer
    /// to an earlier pass that comes in late does not count for this one.
    pub(crate) fn await_midi_capture(&self, pass: Option<u64>) -> bool {
        let (Some(pass), Some(m)) = (pass, &self.midi_inputs) else { return true };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let start = std::time::Instant::now();
            while !m.feed().captured(pass) && start.elapsed() < std::time::Duration::from_millis(100) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            m.feed().captured(pass)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (pass, m);
            true
        }
    }

    /// Where the playhead the player heard stood when the audio engine confirmed the end of `pass`
    /// ([`Self::await_midi_capture`]): the stop position that goes with the take it wrote.
    /// `None` when it did not confirm, or there was no MIDI to wait for.
    pub(crate) fn midi_pass_stopped_at(&self, pass: Option<u64>) -> Option<Samples> {
        self.midi_inputs.as_ref()?.feed().stopped_at(pass?)
    }

    /// Turn the MIDI played during the pass into clips on the MIDI and instrument tracks that
    /// were record-enabled when it started, and on those only: the same tracks the end of the
    /// pass waited for ([`Self::end_midi_pass`]). `with_audio`: audio takes of this pass already
    /// made its undo step. `confirmed`: the audio engine said it had written down everything
    /// played up to the stop ([`Self::await_midi_capture`]). `pass`: whether it was a loop pass,
    /// and where that stopped inside the loop; keys still down end there. Returns how many
    /// clips, and what to tell the user when the take is not complete.
    pub(crate) fn finish_midi_take(&mut self, range: Range, with_audio: bool, confirmed: bool, pass: MidiPass) -> (usize, Option<String>) {
        let Some(m) = &self.midi_inputs else { return (0, None) };
        let feed = m.feed();
        feed.take_recorded(&mut self.midi_take);
        // Events the audio thread could not hand over (this thread fell behind).
        let uncollected = self.midi_take_lost.saturating_add(u64::from(feed.take_recorded_lost()));
        self.midi_take_lost = 0;
        let events: Vec<MidiTakeEvent> = self
            .midi_take
            .drain(..)
            .map(|e| MidiTakeEvent {
                at: e.at,
                device: e.port,
                status: if e.is_lost() {
                    MidiTakeEvent::LOST
                } else if e.is_wrap() {
                    MidiTakeEvent::WRAP
                } else {
                    e.status
                },
                data1: e.data1,
                data2: e.data2,
            })
            .collect();
        let devices: Vec<String> = (0..soundcraft_mix::MAX_MIDI_PORTS)
            .map(|i| u8::try_from(i).ok().and_then(|i| feed.ports().name(i)).unwrap_or_default().to_string())
            .collect();
        let pass = pass_with_known_stop(pass, uncollected);
        let inputs = std::mem::take(&mut self.midi_take_inputs);
        let take = soundcraft_engine::io::add_midi_recording_from(&mut self.engine, range, pass, &events, &devices, &inputs, with_audio);
        (take.clips.len(), midi_take_problem(take.gaps, uncollected, confirmed))
    }

    /// Open the MIDI inputs once, hand them to the audio engine, and keep following devices that
    /// are plugged in or removed. Collects what is played while recording.
    pub(crate) fn service_midi(&mut self, now: f64) {
        let Some(p) = &self.player else { return };
        match &mut self.midi_inputs {
            None => {
                let m = MidiInputs::open(self.ui.midi_inputs_off.clone());
                p.set_midi(std::sync::Arc::clone(m.feed()));
                self.midi_inputs = Some(m);
                self.midi_scan_at = now;
            }
            Some(m) => {
                if (now - self.midi_scan_at).abs() >= 2.0 {
                    self.midi_scan_at = now;
                    m.rescan();
                }
                if self.engine.transport.recording {
                    m.feed().take_recorded(&mut self.midi_take);
                    self.midi_take_lost = self.midi_take_lost.saturating_add(u64::from(m.feed().take_recorded_lost()));
                    // A take longer than the engine keeps: say so instead of growing without end.
                    let most = soundcraft_engine::io::MAX_MIDI_TAKE_EVENTS;
                    if self.midi_take.len() > most {
                        self.midi_take_lost = self.midi_take_lost.saturating_add((self.midi_take.len() - most) as u64);
                        self.midi_take.truncate(most);
                    }
                }
            }
        }
        // Outside a pass, what is played is kept for Retrospective Record.
        if !self.engine.transport.recording {
            self.collect_retro();
        }
    }

    /// A playback starts at `from` (round `looped`), or the running one moved there: Retrospective
    /// Record starts over, keeping out what the MIDI Input Filter in effect now does.
    pub(crate) fn begin_retro(&mut self, from: Samples, looped: Option<Range>) {
        self.retro.begin(from, looped);
        self.retro.filter = Some(soundcraft_engine::io::midi_record_filter(&self.engine));
    }

    /// Take in what the audio thread kept of MIDI played outside record passes.
    pub(crate) fn collect_retro(&mut self) {
        let Some(m) = &self.midi_inputs else { return };
        let mut got = Vec::new();
        let lost = m.feed().take_retro(&mut got);
        self.retro.keep(&got);
        // Lost while no playback is kept: nothing of this buffer.
        if self.retro.pass.is_some() {
            self.retro.lost = self.retro.lost.saturating_add(u64::from(lost));
        }
    }

    /// Take in what the audio thread kept, and when the playback stopped, wait until the audio
    /// engine has marked that it applied the Stop: a Stop is only sent to it, and what was played
    /// just before reaches the buffer with its next callback (milliseconds). An audio device that
    /// stopped calling back never marks it; the wait gives up after a tenth of a second and the
    /// clip is made of what is there. False when it gave up: the last notes may be missing.
    pub(crate) fn await_retro_stop(&mut self) -> bool {
        self.collect_retro();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let start = std::time::Instant::now();
            while self.retro.stop_owed() && start.elapsed() < std::time::Duration::from_millis(100) {
                std::thread::sleep(std::time::Duration::from_millis(1));
                self.collect_retro();
            }
        }
        !self.retro.stop_owed()
    }

    /// Event › Retrospective Record without notes passed in: a clip from what was played on the
    /// MIDI inputs during the last playback ([`RetroBuffer`]), the notes where they were heard, the
    /// clip from where that playback started to where it stopped. A key still down at Stop gets the
    /// shortest note. Each record-enabled or input-monitored MIDI or instrument track gets what its
    /// input took, as a record pass would give it; when there is none, the `track` passed or the
    /// first selected MIDI or instrument track does. A refusal is also shown on the status line.
    pub(crate) fn retro_record_command(&mut self, p: &serde_json::Value) -> Result<serde_json::Value, String> {
        let r = self.retro_record(p);
        if let Err(why) = &r {
            self.ui.status = crate::localization::text(why).to_string();
        }
        r
    }

    fn retro_record(&mut self, p: &serde_json::Value) -> Result<serde_json::Value, String> {
        use soundcraft_engine::io::MidiTakeEvent;
        // Transport requests made before this command (a Stop sent just before it, read in the
        // same frame) take effect first: otherwise the playback would still seem to run, and the
        // buffer would start over for a playback that is already stopping. They run as the frame
        // would run them, with no script's file roots in force (a Stop may place a take, a Record
        // may write take files).
        if !self.engine.transport_requests.is_empty() {
            soundcraft_engine::file_access::unconfined(|| self.handle_transport(0.0));
        }
        let confirmed = self.await_retro_stop();
        if self.retro.is_empty() {
            let message = "Retrospective Record: nothing was played on a MIDI input during the last playback".to_string();
            let lost = self.retro.lost;
            self.ui.status = if lost > 0 {
                crate::localization::text("Retrospective Record: nothing was kept of the last playback; some of what was played was lost")
            } else {
                crate::localization::text("Retrospective Record: nothing was played on a MIDI input during the last playback")
            }
            .into();
            self.tell_unconfirmed_stop(confirmed);
            return Ok(json!({"recorded": 0, "reason": message, "confirmed": confirmed, "lost": lost}));
        }
        // The MIDI Input Filter as it was when the playback started, as a record pass keeps it.
        let filter = self.retro.filter.unwrap_or_else(|| soundcraft_engine::io::midi_record_filter(&self.engine));
        let e = &self.engine;
        let s = e.session();
        let mut inputs: Vec<MidiRecordInput> = s
            .tracks
            .iter()
            .filter(|t| t.kind.is_midi() && !t.inactive && (t.mixer.record_arm || t.mixer.input_monitor))
            .filter_map(|t| MidiRecordInput::of_track(e, t.id, filter))
            .collect();
        let named = p.get("track").is_some_and(|t| !t.is_null());
        if inputs.is_empty() {
            let target = match p
                .get("track")
                .and_then(|t| t.as_u64().map(soundcraft_model::TrackId).or_else(|| t.as_str().and_then(|n| s.track_by_name(n)).map(|t| t.id)))
            {
                Some(t) => Some(t).filter(|t| s.track(*t).is_some_and(|x| x.kind.is_midi())),
                None if named => None,
                None => s.edit.selected_tracks.iter().copied().find(|t| s.track(*t).is_some_and(|x| x.kind.is_midi())),
            };
            let Some(t) = target else {
                return Err(if named {
                    "`track` is not a MIDI or instrument track".into()
                } else {
                    "record-enable, monitor or select a MIDI or instrument track to put the notes on".into()
                });
            };
            inputs = MidiRecordInput::of_track(e, t, filter).into_iter().collect();
        }
        let played = self.retro.played();
        let looped = self.retro.looped;
        // Started over after a Retrospective Record while playing (not round a loop): what came in
        // after it but was heard just before the restart point goes at that point, so the clip does
        // not reach back into the one made then.
        let floor = match (self.retro.restarted, looped, self.retro.pass) {
            (true, None, Some((from, _))) => from,
            _ => Samples::MIN,
        };
        let events: Vec<MidiTakeEvent> =
            played.iter().map(|e| MidiTakeEvent { at: e.at.max(floor), device: e.port, status: e.status, data1: e.data1, data2: e.data2 }).collect();
        let lo = events.iter().map(|e| e.at).min().unwrap_or(0);
        let hi = events.iter().map(|e| e.at).max().unwrap_or(0);
        // The clip spans the playback: from where it started to where it stopped (still playing:
        // to the playhead). Round a loop, the loop (a key held over its end runs past it).
        let (from, stop) = self.retro.pass.unwrap_or((lo, None));
        let stop = stop.unwrap_or(self.engine.transport.position);
        let (start, end) = match looped {
            Some(l) => (l.start.min(from), l.end),
            None => (from.min(lo), stop.max(hi.saturating_add(1))),
        };
        let range = Range::new(start.max(0), end.max(start.max(0) + 1));
        let devices: Vec<String> = self
            .midi_inputs
            .as_ref()
            .map(|m| {
                (0..soundcraft_mix::MAX_MIDI_PORTS)
                    .map(|i| u8::try_from(i).ok().and_then(|i| m.feed().ports().name(i)).unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default();
        // A key pressed again while held over a loop end gets a release: past the cap, the oldest go.
        let lost = self.retro.lost.saturating_add(played.len().saturating_sub(soundcraft_engine::io::MAX_RETRO_EVENTS) as u64);
        let take = soundcraft_engine::io::add_retro_recording(&mut self.engine, range, &events, &devices, &inputs, self.retro.restarted);
        let notes = take.notes;
        if take.clips.is_empty() {
            self.ui.status = if lost > 0 {
                crate::localization::text("Retrospective Record: the tracks' inputs took none of what was played; some of what was played was lost")
            } else {
                crate::localization::text("Retrospective Record: the tracks' inputs took none of what was played")
            }
            .into();
        } else {
            // Made while playing: what is played from here on is the next one's. A playback the
            // audio engine already marked as ended (the UI has not seen it yet) is over.
            match self.retro.pass {
                Some((_, None)) if !self.retro.stop_seen => {
                    let now = soundcraft_engine::io::midi_record_filter(&self.engine);
                    // Outside a loop the next clip starts where this one ends (past the playhead
                    // when something was heard after it), so it never reaches into this one.
                    let at = if looped.is_some() { stop } else { range.end };
                    self.retro.restart(at, now);
                }
                _ => self.retro.clear(),
            }
            // New clips, and clips that were there and got what was played added to them.
            let (new, added) = (take.clips.len().saturating_sub(take.added), take.added);
            let status = match (new, added) {
                (n, 0) => crate::localized_format!("Retrospective Record: {n} clip(s)", n = n),
                (0, m) => crate::localized_format!("Retrospective Record: added to {m} clip(s)", m = m),
                (n, m) => crate::localized_format!("Retrospective Record: {n} new clip(s), added to {m} clip(s)", n = n, m = m),
            };
            self.ui.status = if lost > 0 { format!("{status}. {}", crate::localization::text("Some of what was played was lost.")) } else { status };
        }
        self.tell_unconfirmed_stop(confirmed);
        Ok(
            json!({"recorded": notes, "clips": take.clips, "tracks": inputs.iter().map(|i| i.track().0).collect::<Vec<_>>(), "lost": lost, "confirmed": confirmed}),
        )
    }

    /// When the audio engine did not mark the Stop in time ([`Self::await_retro_stop`]), the
    /// status line says that the last notes may be missing.
    fn tell_unconfirmed_stop(&mut self, confirmed: bool) {
        if !confirmed {
            log::warn!("Retrospective Record: the audio engine did not confirm the Stop; the last notes may be missing");
            let more = crate::localization::text("the audio engine did not answer at Stop: the last MIDI notes played may be missing");
            self.ui.status = format!("{}; {more}", self.ui.status);
        }
    }

    /// Use or ignore a MIDI input port. Remembered in the UI prefs.
    pub fn set_midi_input_enabled(&mut self, name: &str, on: bool) {
        if let Some(m) = &mut self.midi_inputs {
            m.set_enabled(name, on);
            self.ui.midi_inputs_off = m.disabled().to_vec();
        }
        // The session's own record of the devices in use follows the switch. The engine's command
        // directly: `setup.midi_input_devices` in the app comes back here.
        let _ = self.engine.execute("setup.midi_input_devices", &json!({ if on { "enable" } else { "disable" }: [name] }));
    }

    /// `setup.midi_input_devices` in the app: switches the named devices as the Playback Engine's
    /// switches do (kept in the prefs, so a device switched off stays off when it is plugged in
    /// again), and replies with the session's list and the devices' state. Without MIDI input
    /// (`applied: false`) only the session's list changes, as headless.
    pub(crate) fn midi_input_devices_command(&mut self, p: &serde_json::Value) -> Result<serde_json::Value, String> {
        for (key, on) in [("enable", true), ("disable", false)] {
            let names: Vec<String> = p
                .get(key)
                .and_then(serde_json::Value::as_array)
                .map(|a| a.iter().filter_map(|n| n.as_str()).take(64).map(str::to_string).collect())
                .unwrap_or_default();
            for name in names.iter().filter(|n| !n.trim().is_empty()) {
                self.set_midi_input_enabled(name, on);
            }
        }
        let mut out = self.engine.execute("setup.midi_input_devices", &json!({})).map_err(|e| e.to_string())?;
        out["applied"] = json!(self.midi_inputs.is_some());
        out["ports"] = json!(
            self.midi_inputs.as_ref().map(|m| m
                .ports()
                .iter()
                .map(|p| json!({"name": p.name, "enabled": p.enabled, "open": p.open}))
                .collect::<Vec<_>>())
        );
        Ok(out)
    }
}

/// `played`, round the loop `l`, read in a line: a key held over the loop end is one note, as
/// long as it was held, so its release (or the press of the same key that ends it) goes a loop
/// length later for each round between it and the press; that note runs past the end of the clip.
/// With `marked` rounds, the marks ([`RetroMidi::WRAP`]) say how many rounds lie between. Without
/// them, a key released earlier on the timeline than it was pressed was held over the loop end
/// once. The marks are not in what it returns.
fn unroll(played: &[RetroMidi], l: Range, marked: bool) -> Vec<RetroMidi> {
    let len = l.len().max(1);
    // The rounds gone so far, and the keys down: where each was pressed and in which round.
    let mut round = 0u64;
    let mut down: std::collections::HashMap<(u8, u8, u8), (Samples, u64)> = std::collections::HashMap::new();
    let mut out = Vec::with_capacity(played.len());
    for e in played {
        if e.is_wrap() {
            if marked {
                round = round.saturating_add(u64::from(e.rounds()));
            }
            continue;
        }
        let channel = e.status & 0x0F;
        if matches!(e.status & 0xF0, 0x80 | 0x90) {
            let key = (e.port, channel, e.data1 & 0x7F);
            let press = e.status & 0xF0 == 0x90 && e.data2 & 0x7F != 0;
            if let Some((pressed, since)) = down.remove(&key) {
                let rounds = if marked { round.saturating_sub(since) } else { u64::from(e.at < pressed) };
                if rounds > 0 {
                    let at = e.at.saturating_add(len.saturating_mul(i64::try_from(rounds).unwrap_or(i64::MAX)));
                    if !press {
                        out.push(RetroMidi { at, ..*e });
                        continue;
                    }
                    // Pressed again without a release: the held note ends there, and the new
                    // one starts where it was played.
                    out.push(RetroMidi { at, status: 0x80 | channel, data2: 64, ..*e });
                }
            }
            if press {
                down.insert(key, (e.at, round));
            }
        }
        out.push(*e);
    }
    out
}

/// Whether the end of a record pass waits for the audio engine's answer: there is an engine
/// (without one nothing takes MIDI in), and `tracks` MIDI or instrument tracks were
/// record-enabled when the pass started. How many devices are connected at Stop does not count.
fn midi_pass_waits(engine: bool, tracks: usize) -> bool {
    engine && tracks > 0
}

/// `pass` without the stop position of a loop pass when `uncollected` recorded entries never
/// reached the take. One of them may be the mark of the loop going round: the stop position
/// would then be read in the wrong round, and a key held to the stop would end early. Without
/// it the keys still down are held to the end of the loop.
fn pass_with_known_stop(pass: MidiPass, uncollected: u64) -> MidiPass {
    match pass {
        MidiPass::Loop { marked, .. } if uncollected > 0 => MidiPass::Loop { stopped: None, marked },
        pass => pass,
    }
}

/// Where the MIDI of a record pass goes and how the pass ran over that range. `looped` is the
/// loop the pass recorded over: the loop of loop recording, or the loop that was playing when
/// recording was punched in (the playhead goes on round it, so the take is a loop take though
/// the audio is laid out in a line). `stopped` is where the audio engine said a loop pass
/// stopped. Otherwise the pass ran in a line, over the punch range or from where it started to
/// where it stopped.
pub(crate) fn midi_take_span(
    looped: Option<Range>,
    punch: Option<Range>,
    started: Samples,
    stopped_at: Samples,
    stopped: Option<Samples>,
) -> (Range, MidiPass) {
    match looped {
        Some(l) => (l, MidiPass::Loop { stopped, marked: true }),
        None => (punch.unwrap_or(Range::new(started, stopped_at)), MidiPass::Linear),
    }
}

/// Where a record pass that plays on in a line stopped, from the audio engine's position
/// (`None`: no engine) and the UI's copy of it, which is a frame behind: the later of the two.
/// (A loop pass gets its stop position from the audio engine's confirmation instead:
/// `SoundApp::midi_pass_stopped_at`.)
pub(crate) fn pass_stop(engine: Option<Samples>, ui: Samples) -> Samples {
    engine.map_or(ui, |at| at.max(ui))
}

/// What to tell the user about a MIDI take that is not complete: input was dropped at `gaps`
/// places, `uncollected` recorded events never reached this thread, or the audio engine did not
/// confirm the end of the pass (`confirmed` false). `None` for a complete take.
fn midi_take_problem(gaps: usize, uncollected: u64, confirmed: bool) -> Option<String> {
    let mut problems = Vec::new();
    if gaps > 0 || uncollected > 0 {
        log::warn!("MIDI recording: input was dropped at {gaps} place(s); {uncollected} recorded event(s) were not collected");
        problems.push(crate::localization::text("MIDI input was dropped during the take: it is incomplete, and notes held at that point end there"));
    }
    if !confirmed {
        log::warn!("MIDI recording: the audio engine did not confirm the end of the pass; the last notes may be missing");
        problems.push(crate::localization::text(
            "The audio engine did not answer when the pass ended: the last MIDI notes played may be missing from the take",
        ));
    }
    (!problems.is_empty()).then(|| problems.join("; "))
}

#[cfg(test)]
mod tests {
    use super::{MidiPass, Range, midi_pass_waits, midi_take_problem, midi_take_span, pass_stop, pass_with_known_stop};

    mod retrospective_record {
        use crate::{Services, SoundApp};
        use serde_json::json;
        use soundcraft_model::{ClipContent, TrackId};
        use soundcraft_playback::midi::RetroMidi;

        fn ev(at: i64, status: u8, data1: u8, data2: u8) -> RetroMidi {
            RetroMidi { at, port: 0, status, data1, data2 }
        }

        fn app() -> (SoundApp, TrackId, TrackId) {
            let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, Services::default());
            let keys = TrackId(app.run("track.new", json!({"kind": "instrument", "name": "Keys"})).unwrap()["tracks"][0].as_u64().unwrap());
            let idle = TrackId(app.run("track.new", json!({"kind": "instrument", "name": "Idle"})).unwrap()["tracks"][0].as_u64().unwrap());
            app.run("mix.record_arm", json!({"tracks": [keys.0], "value": true})).unwrap();
            (app, keys, idle)
        }

        /// (start, length, (note start, length) in ticks) of each clip on `t`.
        fn clips(app: &SoundApp, t: TrackId) -> Vec<(i64, i64, Vec<(i64, i64)>)> {
            app.engine
                .session()
                .track(t)
                .unwrap()
                .clips()
                .iter()
                .map(|c| match &c.content {
                    ClipContent::Midi { sequence } => (c.start, c.length, sequence.notes.iter().map(|n| (n.start, n.length)).collect()),
                    _ => (c.start, c.length, vec![]),
                })
                .collect()
        }

        #[test]
        fn the_clip_spans_the_playback_with_the_notes_where_they_were_heard() {
            let (mut app, keys, idle) = app();
            // 120 bpm at 48 kHz: a beat is 24 000 samples, 960 ticks.
            app.retro.begin(96_000, None);
            app.retro.keep(&[ev(120_000, 0x90, 60, 100), ev(132_000, 0x80, 60, 0), ev(144_000, 0x90, 64, 90), ev(150_000, 0x80, 64, 0)]);
            app.retro.end(192_000);
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["recorded"], 2);
            assert_eq!(clips(&app, keys), [(96_000, 96_000, vec![(960, 480), (1920, 240)])], "from play start to Stop");
            assert!(clips(&app, idle).is_empty(), "only the record-enabled track");
            assert_eq!(app.engine.undo_label(), Some("Retrospective Record"));
            app.run("edit.undo", json!({})).unwrap();
            assert!(clips(&app, keys).is_empty(), "one undo step");
        }

        #[test]
        fn a_second_retrospective_record_adds_no_notes() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(36_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert!(app.retro.is_empty(), "used once");
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["recorded"], 0);
            assert_eq!(clips(&app, keys).len(), 1);
        }

        #[test]
        fn only_the_last_playback_is_kept_and_nothing_while_stopped() {
            let (mut app, keys, _) = app();
            // Played while stopped (no playback): nothing is kept.
            app.retro.keep(&[ev(0, 0x90, 62, 100)]);
            assert!(app.retro.is_empty());
            app.retro.begin(0, None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(36_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            // A later playback with nothing played lets the first one go.
            app.retro.begin(96_000, None);
            app.retro.end(144_000);
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["recorded"], 0);
            assert!(clips(&app, keys).is_empty());
        }

        #[test]
        fn quantize_follows_the_session_grid_and_keeps_notes_inside_the_clip() {
            let (mut app, keys, _) = app();
            app.run("event.input_quantize", json!({"enabled": true, "grid": "1/4"})).unwrap();
            // The playback starts between beats (a quarter of a beat in): a note played on the
            // second beat stays on it. One played late at the end would move past the Stop: it
            // stays where it was played.
            app.retro.begin(6_000, None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0), ev(42_000, 0x90, 62, 100), ev(44_000, 0x80, 62, 0)]);
            app.retro.end(45_000);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(6_000, 39_000, vec![(720, 240), (1440, 80)])]);
        }

        #[test]
        fn the_releases_added_at_stop_do_not_push_out_what_was_played() {
            let (mut app, keys, _) = app();
            let max = soundcraft_engine::io::MAX_RETRO_EVENTS;
            let mut played = vec![ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0)];
            played.extend((0..max - 3).map(|i| ev(31_000 + i as i64, 0xB0, 1, 0)));
            played.push(ev(60_000, 0x90, 64, 100));
            app.retro.begin(0, None);
            app.retro.keep(&played);
            app.retro.end(96_000);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys)[0].2, [(960, 240), (2400, 1)]);
        }

        #[test]
        fn a_key_released_before_its_press_round_an_unmarked_loop_is_one_note_held_over_its_end() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, Some(super::super::Range::new(0, 96_000)));
            app.retro.keep(&[ev(84_000, 0x90, 60, 100), ev(12_000, 0x80, 60, 0)]);
            app.retro.end(24_000);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 96_000, vec![(3360, 960)])]);
        }

        #[test]
        fn a_track_passed_is_used_only_when_no_track_takes_the_input() {
            let (mut app, keys, idle) = app();
            app.retro.begin(0, None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            app.run("event.retrospective_record", json!({"track": idle.0})).unwrap();
            assert_eq!(clips(&app, keys).len(), 1, "the record-enabled track");
            assert!(clips(&app, idle).is_empty());
        }

        #[test]
        fn playing_on_from_elsewhere_starts_over_there() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, Some(super::super::Range::new(0, 96_000)));
            app.engine.transport.playing = true;
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0)]);
            app.engine.transport_requests.push(soundcraft_engine::TransportRequest::PlayFrom(192_000));
            app.handle_transport(0.0);
            app.retro.keep(&[ev(200_000, 0x90, 62, 100), ev(206_000, 0x80, 62, 0)]);
            app.engine.transport.position = 240_000;
            app.stop_play();
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(192_000, 48_000, vec![(320, 240)])], "what came before, round the loop, is gone");
        }

        #[test]
        fn events_let_go_at_the_cap_are_reported_as_lost() {
            let (mut app, keys, _) = app();
            let max = soundcraft_engine::io::MAX_RETRO_EVENTS;
            app.retro.begin(0, None);
            app.retro.keep(&(0..max + 2).map(|i| ev(1_000 + i as i64, 0xB0, 1, 0)).collect::<Vec<_>>());
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["lost"], 4, "the four oldest left the buffer");
            assert_eq!(clips(&app, keys)[0].2, [(960, 240)]);
            assert!(app.ui.status.contains("lost"), "{}", app.ui.status);
        }

        #[test]
        fn what_is_played_after_a_punch_out_is_kept() {
            let (mut app, keys, _) = app();
            // Record again while recording and playing: the take ends, the playback goes on.
            app.engine.transport.playing = true;
            app.engine.transport.recording = true;
            app.engine.transport.position = 48_000;
            app.engine.transport_requests.push(soundcraft_engine::TransportRequest::Record);
            app.handle_transport(0.0);
            assert!(app.is_playing() && !app.engine.transport.recording);
            app.retro.keep(&[ev(72_000, 0x90, 60, 100), ev(84_000, 0x80, 60, 0)]);
            app.engine.transport.position = 96_000;
            app.stop_play();
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["recorded"], 1);
            assert_eq!(clips(&app, keys), [(48_000, 48_000, vec![(960, 480)])], "from the punch-out to Stop");
        }

        #[test]
        fn the_clip_ends_at_stop_even_after_a_locate() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.engine.transport.playing = true;
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0)]);
            app.engine.transport.position = 96_000;
            app.stop_play();
            app.engine.transport.position = 192_000;
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys)[0].1, 96_000, "from play start to Stop");
        }

        #[test]
        fn a_new_document_lets_go_of_what_was_played() {
            let (mut app, _, _) = app();
            app.retro.begin(0, None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            app.run("session.new", json!({})).unwrap();
            assert!(app.retro.is_empty());
            assert!(app.retro.pass.is_none());
        }

        #[test]
        fn a_refusal_is_shown_on_the_status_line() {
            let (mut app, keys, _) = app();
            app.run("mix.record_arm", json!({"tracks": [keys.0], "value": false})).unwrap();
            app.run("edit.select", json!({"tracks": []})).unwrap();
            app.retro.begin(0, None);
            app.retro.keep(&[ev(1, 0x90, 60, 100)]);
            let err = app.run("event.retrospective_record", json!({})).unwrap_err();
            assert_eq!(app.ui.status, err);
        }

        #[test]
        fn a_key_released_after_stop_is_the_shortest_note() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x90, 64, 100), ev(36_000, 0x80, 64, 0)]);
            // Key 60 is let go after Stop: the audio thread keeps nothing then.
            app.retro.end(48_000);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 48_000, vec![(960, 1), (1200, 240)])]);
        }

        #[test]
        fn what_was_played_up_to_the_engines_stop_is_in_the_clip() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.retro.filled_by_engine(None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100)]);
            app.retro.end(96_000);
            assert!(app.retro.stop_owed(), "the audio engine has not applied the Stop yet");
            // Its next callback hands on the release played just before Stop, then the mark.
            // Nothing after the mark belongs to this playback.
            let stop = RetroMidi { status: RetroMidi::STOP, ..ev(96_000, 0, 0, 0) };
            app.retro.keep(&[ev(36_000, 0x80, 60, 0), stop, ev(40_000, 0x90, 62, 100)]);
            assert!(!app.retro.stop_owed());
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 96_000, vec![(960, 480)])]);
        }

        #[test]
        fn what_the_engine_took_in_before_it_applied_the_play_is_let_go() {
            let (mut app, keys, _) = app();
            let play = |n: i64| RetroMidi { status: RetroMidi::PLAY, ..ev(n, 0, 0, 0) };
            let stop = RetroMidi { status: RetroMidi::STOP, ..ev(0, 0, 0, 0) };
            // An old playback (of the document before, say) was stopped and Play number 5 sent
            // before the audio engine applied either: it hands on a release played in the old
            // playback, its Stop and the mark of an earlier Play before the mark of this one.
            app.retro.begin(0, None);
            app.retro.filled_by_engine(Some(5));
            app.retro.keep(&[ev(170_000, 0x80, 67, 0), stop, play(4), ev(10, 0x90, 69, 100)]);
            app.retro.keep(&[play(5), ev(24_000, 0x90, 60, 100), ev(36_000, 0x80, 60, 0)]);
            // The mark of a later Play the buffer does not wait for says nothing.
            app.retro.keep(&[play(6), ev(40_000, 0x90, 62, 100), ev(42_000, 0x80, 62, 0)]);
            app.retro.end(48_000);
            app.retro.keep(&[stop]);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 48_000, vec![(960, 480), (1600, 80)])]);
        }

        #[test]
        fn what_the_engine_took_in_before_it_applied_a_move_is_let_go() {
            let (mut app, keys, _) = app();
            let play = |n: i64| RetroMidi { status: RetroMidi::PLAY, ..ev(n, 0, 0, 0) };
            app.retro.begin(0, Some(soundcraft_time::Range::new(0, 96_000)));
            app.retro.filled_by_engine(Some(1));
            app.retro.keep(&[play(1), ev(84_000, 0x90, 60, 100)]);
            // Play on from 192 000 (Play number 2). Key 60, let go after the loop went round, is
            // handed on before the audio engine applies the move: it was played before it.
            app.retro.begin(192_000, None);
            app.retro.filled_by_engine(Some(2));
            app.retro.keep(&[wrap(1), ev(12_000, 0x80, 60, 0), play(2), ev(200_000, 0x90, 64, 100), ev(210_000, 0x80, 64, 0)]);
            app.retro.end(240_000);
            app.retro.keep(&[stop()]);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(192_000, 48_000, vec![(320, 400)])]);
        }

        #[test]
        fn a_stop_the_engine_never_marks_is_waited_for_a_tenth_of_a_second_at_most() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.retro.filled_by_engine(None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(36_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            let start = std::time::Instant::now();
            app.run("event.retrospective_record", json!({})).unwrap();
            assert!(start.elapsed() < std::time::Duration::from_secs(2));
            assert_eq!(clips(&app, keys), [(0, 48_000, vec![(960, 480)])]);
        }

        #[test]
        fn what_was_lost_is_told_also_when_no_clip_is_made() {
            let (mut app, _, _) = app();
            app.retro.begin(0, None);
            // A clock message: no track's input takes it.
            app.retro.keep(&[ev(1, 0xF8, 0, 0)]);
            app.retro.lost = 1;
            app.retro.end(48_000);
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["lost"], 1);
            assert!(app.ui.status.contains("took none") && app.ui.status.contains("lost"), "{}", app.ui.status);
        }

        fn stop() -> RetroMidi {
            RetroMidi { status: RetroMidi::STOP, ..ev(0, 0, 0, 0) }
        }

        /// The mark the audio engine puts ahead of an event heard `rounds` rounds of the loop
        /// after the event before it.
        fn wrap(rounds: u16) -> RetroMidi {
            let [hi, lo] = rounds.to_be_bytes();
            RetroMidi { status: RetroMidi::WRAP, ..ev(96_000, 0, hi, lo) }
        }

        #[test]
        fn a_key_held_over_the_loop_end_is_one_note_running_past_it() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, Some(soundcraft_time::Range::new(0, 96_000)));
            app.retro.filled_by_engine(None);
            // Pressed at 84 000, let go at 12 000 in the next round: held 24 000 samples.
            app.retro.keep(&[ev(84_000, 0x90, 60, 100), wrap(1), ev(12_000, 0x80, 60, 0), ev(24_000, 0x90, 64, 100), ev(30_000, 0x80, 64, 0)]);
            app.retro.end(48_000);
            app.retro.keep(&[stop()]);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 96_000, vec![(960, 240), (3360, 960)])], "the clip is the loop; the note runs past its end");
        }

        #[test]
        fn a_key_held_over_several_rounds_is_one_note_as_long_as_it_was_held() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, Some(soundcraft_time::Range::new(0, 96_000)));
            app.retro.filled_by_engine(None);
            // Key 60 is let go three rounds on, key 62 two rounds on (two marks of one round each).
            app.retro.keep(&[
                ev(84_000, 0x90, 60, 100),
                ev(90_000, 0x90, 62, 100),
                wrap(1),
                wrap(1),
                ev(6_000, 0x80, 62, 0),
                wrap(1),
                ev(12_000, 0x80, 60, 0),
            ]);
            app.retro.end(48_000);
            app.retro.keep(&[stop()]);
            app.run("event.retrospective_record", json!({})).unwrap();
            // 60: 12 000 + 3 × 96 000 − 84 000 = 216 000 samples. 62: 6 000 + 2 × 96 000 − 90 000.
            assert_eq!(clips(&app, keys), [(0, 96_000, vec![(3360, 8640), (3600, 4320)])]);
            // One mark may stand for several rounds.
            app.run("edit.undo", json!({})).unwrap();
            app.retro.begin(0, Some(soundcraft_time::Range::new(0, 96_000)));
            app.retro.filled_by_engine(None);
            app.retro.keep(&[ev(84_000, 0x90, 60, 100), wrap(3), ev(12_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            app.retro.keep(&[stop()]);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 96_000, vec![(3360, 8640)])]);
        }

        #[test]
        fn a_locate_while_playing_starts_over_where_it_lands() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.engine.transport.playing = true;
            // Key 62 is held across the locate.
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0), ev(40_000, 0x90, 62, 100)]);
            app.engine.transport_requests.push(soundcraft_engine::TransportRequest::Locate(288_000));
            app.handle_transport(0.0);
            app.retro.keep(&[ev(290_000, 0x80, 62, 0), ev(312_000, 0x90, 64, 100), ev(318_000, 0x80, 64, 0)]);
            app.engine.transport.position = 384_000;
            app.stop_play();
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(288_000, 96_000, vec![(960, 240)])], "what came before the locate, and the key held across it, are gone");
        }

        #[test]
        fn a_locate_inside_the_loop_starts_over_round_the_same_loop() {
            let (mut app, keys, _) = app();
            let l = soundcraft_time::Range::new(0, 96_000);
            app.retro.begin(0, Some(l));
            app.play_loop = Some(l);
            app.engine.transport.playing = true;
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0)]);
            app.engine.transport_requests.push(soundcraft_engine::TransportRequest::Locate(48_000));
            app.handle_transport(0.0);
            app.retro.keep(&[ev(84_000, 0x90, 64, 100), wrap(1), ev(12_000, 0x80, 64, 0)]);
            app.engine.transport.position = 24_000;
            app.stop_play();
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 96_000, vec![(3360, 960)])]);
        }

        #[test]
        fn a_retrospective_record_while_playing_starts_over_from_the_playhead() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.engine.transport.playing = true;
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(36_000, 0x80, 60, 0)]);
            app.engine.transport.position = 72_000;
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 72_000, vec![(960, 480)])], "up to the playhead");
            // Played on: a second one adds only what was played since.
            app.retro.keep(&[ev(96_000, 0x90, 64, 100), ev(102_000, 0x80, 64, 0)]);
            app.engine.transport.position = 144_000;
            app.stop_play();
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["recorded"], 1);
            assert_eq!(clips(&app, keys), [(0, 72_000, vec![(960, 480)]), (72_000, 72_000, vec![(960, 240)])]);
            // After Stop it is used up.
            assert_eq!(app.run("event.retrospective_record", json!({})).unwrap()["recorded"], 0);
        }

        #[test]
        fn a_play_after_the_playback_ended_by_itself_starts_over() {
            let play = |n: i64| RetroMidi { status: RetroMidi::PLAY, ..ev(n, 0, 0, 0) };
            for request in [soundcraft_engine::TransportRequest::PlayFrom(96_000), soundcraft_engine::TransportRequest::PlaySelection] {
                let (mut app, keys, _) = app();
                app.run("edit.select", json!({"start": 96_000, "end": 192_000})).unwrap();
                app.retro.begin(0, None);
                app.retro.filled_by_engine(Some(1));
                app.engine.transport.playing = true;
                // The playback reached its end and the audio engine marked its Stop before the
                // UI saw that it ended: the UI still has it playing.
                app.retro.keep(&[play(1), ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0), stop()]);
                app.engine.transport_requests.push(request.clone());
                app.handle_transport(0.0);
                app.retro.keep(&[ev(120_000, 0x90, 64, 100), ev(126_000, 0x80, 64, 0)]);
                app.engine.transport.position = 192_000;
                app.stop_play();
                app.run("event.retrospective_record", json!({})).unwrap();
                assert_eq!(clips(&app, keys), [(96_000, 96_000, vec![(960, 240)])], "{request:?}");
            }
        }

        #[test]
        fn a_stop_the_engine_never_marked_is_told() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.retro.filled_by_engine(None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(36_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys).len(), 1, "made of what is there");
            assert_eq!(r["confirmed"], false);
            assert!(app.ui.status.contains("may be missing"), "{}", app.ui.status);
            // A confirmed one says nothing of that.
            app.retro.begin(0, None);
            app.retro.filled_by_engine(None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(36_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            app.retro.keep(&[stop()]);
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["confirmed"], true);
            assert!(!app.ui.status.contains("may be missing"), "{}", app.ui.status);
        }

        /// (pitch, start) of the notes and the controllers' ticks in each clip on `t`.
        fn contents(app: &SoundApp, t: TrackId) -> Vec<(usize, usize)> {
            app.engine
                .session()
                .track(t)
                .unwrap()
                .clips()
                .iter()
                .map(|c| match &c.content {
                    ClipContent::Midi { sequence } => (sequence.notes.len(), sequence.ctrls.len()),
                    _ => (0, 0),
                })
                .collect()
        }

        #[test]
        fn the_midi_input_filter_keeps_out_of_the_clip_what_a_record_pass_would() {
            let (mut app, keys, _) = app();
            app.run("setup.midi_input_filter", json!({"filter": ["cc"]})).unwrap();
            app.retro.begin(0, None);
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(26_000, 0xB0, 1, 64), ev(30_000, 0x80, 60, 0)]);
            app.retro.end(48_000);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(contents(&app, keys), [(1, 0)], "the controller is filtered out");
        }

        #[test]
        fn the_midi_input_filter_in_effect_when_the_playback_started_applies() {
            let (mut app, keys, _) = app();
            // Play (no audio engine here), then switch the filter on during the playback: what a
            // record pass started with the playback would keep is kept.
            app.engine.transport_requests.push(soundcraft_engine::TransportRequest::Play);
            app.handle_transport(0.0);
            app.run("setup.midi_input_filter", json!({"filter": ["cc"]})).unwrap();
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(26_000, 0xB0, 1, 64), ev(30_000, 0x80, 60, 0)]);
            app.engine.transport.position = 48_000;
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(contents(&app, keys), [(1, 1)]);
            // Made while playing, the buffer starts over with the filter in effect now.
            app.retro.keep(&[ev(60_000, 0x90, 62, 100), ev(62_000, 0xB0, 1, 64), ev(66_000, 0x80, 62, 0)]);
            app.engine.transport.position = 96_000;
            app.stop_play();
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(contents(&app, keys), [(1, 1), (1, 0)]);
        }

        #[test]
        fn a_second_retrospective_record_round_a_loop_adds_to_the_first_clip() {
            let (mut app, keys, _) = app();
            let l = soundcraft_time::Range::new(0, 96_000);
            app.retro.begin(0, Some(l));
            app.play_loop = Some(l);
            app.engine.transport.playing = true;
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0)]);
            app.engine.transport.position = 72_000;
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 96_000, vec![(960, 240)])]);
            // Played on round the loop: the second one adds its notes to the same loop.
            app.retro.keep(&[ev(36_000, 0x90, 64, 100), ev(42_000, 0x80, 64, 0)]);
            app.engine.transport.position = 48_000;
            app.stop_play();
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["recorded"], 1, "only the notes it added");
            assert_eq!(clips(&app, keys), [(0, 96_000, vec![(960, 240), (1440, 240)])], "the first one's notes are kept");
            assert_eq!(app.ui.status, "Retrospective Record: added to 1 clip(s)");
            app.run("edit.undo", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 96_000, vec![(960, 240)])], "undo takes back only the second");
        }

        #[test]
        fn a_second_retrospective_record_while_playing_does_not_cut_the_first_clip() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.engine.transport.playing = true;
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(36_000, 0x80, 60, 0)]);
            app.engine.transport.position = 72_000;
            app.run("event.retrospective_record", json!({})).unwrap();
            // Key 64, heard just before the playhead the first clip ends at, came in after it.
            app.retro.keep(&[ev(70_000, 0x90, 64, 100), ev(80_000, 0x80, 64, 0), ev(96_000, 0x90, 62, 100), ev(102_000, 0x80, 62, 0)]);
            app.engine.transport.position = 144_000;
            app.stop_play();
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys), [(0, 72_000, vec![(960, 480)]), (72_000, 72_000, vec![(0, 320), (960, 240)])]);
        }

        #[test]
        fn a_second_retrospective_record_starts_where_the_first_clip_ended() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.engine.transport.playing = true;
            // Let go after the playhead the UI last read: the first clip reaches past it.
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(74_000, 0x80, 60, 0)]);
            app.engine.transport.position = 72_000;
            app.run("event.retrospective_record", json!({})).unwrap();
            app.retro.keep(&[ev(96_000, 0x90, 62, 100), ev(102_000, 0x80, 62, 0)]);
            app.engine.transport.position = 144_000;
            app.stop_play();
            app.run("event.retrospective_record", json!({})).unwrap();
            let got = clips(&app, keys);
            assert_eq!(got[0], (0, 74_001, vec![(960, 2000)]), "the first clip is whole: {got:?}");
            assert_eq!(got[1].0, 74_001);
        }

        #[test]
        fn a_stop_sent_just_before_a_retrospective_record_takes_effect_first() {
            let (mut app, keys, _) = app();
            app.retro.begin(0, None);
            app.engine.transport.playing = true;
            app.retro.keep(&[ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0)]);
            app.engine.transport.position = 72_000;
            // A script sends Stop and Retrospective Record back to back: both are read before the
            // UI applies the Stop.
            app.engine.transport_requests.push(soundcraft_engine::TransportRequest::Stop);
            app.run("event.retrospective_record", json!({})).unwrap();
            assert!(!app.is_playing(), "the Stop was applied first");
            assert_eq!(clips(&app, keys), [(0, 72_000, vec![(960, 240)])]);
            // Something that comes in after (a controller sent at Stop, say) is not a new playback.
            app.retro.keep(&[ev(72_500, 0xB0, 64, 0)]);
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["recorded"], 0, "{r}");
            assert_eq!(clips(&app, keys).len(), 1);
        }

        #[test]
        fn a_retrospective_record_after_the_engine_marked_the_end_does_not_start_over() {
            let (mut app, keys, _) = app();
            let play = |n: i64| RetroMidi { status: RetroMidi::PLAY, ..ev(n, 0, 0, 0) };
            app.retro.begin(0, None);
            app.retro.filled_by_engine(Some(1));
            app.engine.transport.playing = true;
            // The playback reached its end; the UI has not seen it yet.
            app.retro.keep(&[play(1), ev(24_000, 0x90, 60, 100), ev(30_000, 0x80, 60, 0), stop()]);
            app.engine.transport.position = 48_000;
            app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(clips(&app, keys).len(), 1);
            app.stop_play();
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!((r["recorded"].as_u64(), r["confirmed"].as_bool()), (Some(0), Some(true)), "{r}");
        }

        #[test]
        fn marks_of_the_rounds_are_not_counted_as_lost() {
            let (mut app, _, _) = app();
            let max = soundcraft_engine::io::MAX_RETRO_EVENTS;
            app.retro.begin(0, Some(soundcraft_time::Range::new(0, 96_000)));
            app.retro.filled_by_engine(None);
            let mut played: Vec<RetroMidi> = (0..max).map(|i| ev(i as i64, 0xB0, 1, 0)).collect();
            for k in 0..10 {
                played.insert(k * 100, wrap(1));
            }
            app.retro.keep(&played);
            assert_eq!(app.retro.lost, 0);
            assert_eq!(app.retro.events.iter().filter(|e| !e.is_wrap()).count(), max);
        }

        #[test]
        fn without_anything_played_or_a_track_to_take_it_nothing_is_made() {
            let (mut app, keys, _) = app();
            let r = app.run("event.retrospective_record", json!({})).unwrap();
            assert_eq!(r["recorded"], 0);
            assert!(app.ui.status.contains("nothing was played"), "{}", app.ui.status);
            app.run("mix.record_arm", json!({"tracks": [keys.0], "value": false})).unwrap();
            app.run("edit.select", json!({"tracks": []})).unwrap();
            app.retro.begin(0, None);
            app.retro.keep(&[ev(1, 0x90, 60, 100)]);
            assert!(app.run("event.retrospective_record", json!({})).is_err(), "no record-enabled, monitored or selected track");
            // A script that passes notes gets the engine's command, as before.
            let r = app.run("event.retrospective_record", json!({"track": keys.0, "notes": [{"pitch": 60, "start_ticks": 0}]})).unwrap();
            assert_eq!(r["recorded"], 1);
        }
    }

    #[test]
    fn the_stop_of_a_loop_pass_is_not_used_when_entries_of_the_take_went_missing() {
        let pass = MidiPass::Loop { stopped: Some(24_000), marked: true };
        assert_eq!(pass_with_known_stop(pass, 0), pass, "a whole take keeps its stop");
        // One entry never arrived: it may be the mark of a round, so the round of the stop is
        // not known.
        assert_eq!(pass_with_known_stop(pass, 1), MidiPass::Loop { stopped: None, marked: true });
        assert_eq!(pass_with_known_stop(MidiPass::Linear, 3), MidiPass::Linear);
    }

    #[test]
    fn a_pass_punched_in_while_a_loop_plays_is_a_loop_take_over_that_loop() {
        // The loop 0..96 000 plays; Record at 72 000, Stop at 24 000 in the next round. In a
        // line from 72 000 to 24 000 nothing played would be inside the range.
        let l = Range::new(0, 96_000);
        assert_eq!(midi_take_span(Some(l), None, 72_000, 24_000, Some(24_000)), (l, MidiPass::Loop { stopped: Some(24_000), marked: true }));
        // The audio engine did not say where it stopped: still that loop.
        assert_eq!(midi_take_span(Some(l), None, 72_000, 24_000, None), (l, MidiPass::Loop { stopped: None, marked: true }));
        // No loop: the punch range, or from the start of the pass to its stop.
        let punch = Range::new(10, 20);
        assert_eq!(midi_take_span(None, Some(punch), 0, 50, None), (punch, MidiPass::Linear));
        assert_eq!(midi_take_span(None, None, 5, 50, Some(7)), (Range::new(5, 50), MidiPass::Linear));
    }

    #[test]
    fn a_pass_in_a_line_ends_at_the_later_of_the_engines_position_and_the_uis() {
        assert_eq!(pass_stop(Some(1_000), 95_000), 95_000);
        assert_eq!(pass_stop(Some(96_000), 95_000), 96_000);
        assert_eq!(pass_stop(None, 7), 7, "without an engine the UI's is all there is");
    }

    #[test]
    fn a_pass_waits_for_the_engine_whatever_is_connected_when_it_stops() {
        // The last device was unplugged before Stop: the pass still recorded MIDI tracks.
        assert!(midi_pass_waits(true, 1));
        assert!(!midi_pass_waits(true, 0), "no MIDI track was recorded");
        assert!(!midi_pass_waits(false, 2), "no engine takes MIDI in");
    }

    #[test]
    fn a_take_whose_end_was_not_confirmed_is_reported_as_incomplete() {
        assert_eq!(midi_take_problem(0, 0, true), None, "a complete take has nothing to report");
        // The audio engine never answered: no loss was counted, but the last notes may be missing.
        let unconfirmed = midi_take_problem(0, 0, false).unwrap();
        assert!(unconfirmed.contains("did not answer") && unconfirmed.contains("may be missing"), "{unconfirmed}");
        let dropped = midi_take_problem(1, 0, true).unwrap();
        assert!(dropped.contains("was dropped") && !dropped.contains("did not answer"), "{dropped}");
        assert!(midi_take_problem(0, 3, true).is_some());
        let both = midi_take_problem(2, 0, false).unwrap();
        assert!(both.contains("was dropped") && both.contains("did not answer"), "{both}");
    }
}
