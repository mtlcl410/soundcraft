use super::{MeterDisplay, OutputTrouble, Player, SoundApp, Trouble};

impl SoundApp {
    /// Whether the meters are live: while playing, and while monitored inputs are heard (input-monitored
    /// tracks, and armed ones with Options > Monitor Input on Record-Enabled Tracks).
    pub(crate) fn meters_live(&self) -> bool {
        let s = self.engine.session();
        let armed_heard = soundcraft_mix::monitors_armed_input(s);
        self.engine.transport.playing
            || (self.recorder.is_some() && s.tracks.iter().any(|t| t.mixer.input_monitor || (t.mixer.record_arm && armed_heard)))
            || (self.midi_connected() && self.engine.session().tracks.iter().any(|t| t.kind.is_midi() && soundcraft_mix::midi_thru(t)))
    }

    /// Reopens the audio devices with `cfg` (Setup › Playback Engine › Apply), keeping the
    /// transport position, and keeps it as `ui.audio`. Plugin instances and their editors are
    /// recreated with the new player. Refused while recording, which would lose the take; `ui.audio`
    /// then stays the configuration of the open device.
    pub fn apply_audio_config(&mut self, cfg: soundcraft_playback::AudioConfig) -> Result<(), String> {
        if self.engine.transport.recording {
            return Err(crate::localization::text("stop recording before changing the audio device").into());
        }
        // The take still taking in its tail needs the input it records from.
        self.settle_take_tail();
        self.ui.audio = cfg;
        let at = self.position();
        if let Some(p) = &self.player {
            p.stop();
            // The old player's plugin instances go away with it; their editor windows must be
            // closed here, on the main thread, or they would stay on screen orphaned.
            p.close_editors();
        }
        self.reopen_audio();
        if let Some(p) = &self.player {
            p.locate(at);
        }
        Ok(())
    }

    /// Open the audio devices of `audio` for `session`. Where the audio system calls a device's
    /// callbacks in the order its streams opened (ASIO, Core Audio) and the input is the output's
    /// device, the input opens first, as Pro Tools' Playback Engine opens both: the output callback
    /// then mixes the input of the same device cycle, and input monitoring adds no device buffer of
    /// its own. Elsewhere, on two devices, or without an input, the player opens alone and the
    /// input opens on the next record or monitor. See [`Player::with_input`].
    pub fn open_audio_devices(
        session: std::sync::Arc<soundcraft_model::Session>,
        audio: &soundcraft_playback::AudioConfig,
    ) -> (Player, Option<soundcraft_playback::record::Recorder>) {
        Player::with_input(session, audio)
    }

    /// Close the open audio devices and open those of `ui.audio`, input first (see
    /// [`Self::open_audio_devices`]).
    fn reopen_audio(&mut self) {
        // The old streams close before the new ones open, so the new input is the first stream
        // the driver calls back.
        self.player = None;
        self.recorder = None;
        self.recorder_failed = false;
        let (player, input) = Self::open_audio_devices(self.engine.session_arc(), &self.ui.audio);
        self.attach_midi(&player);
        let opened = input.is_some();
        self.recorder = input;
        self.player = Some(player);
        if opened {
            self.input_back();
        }
    }

    /// An input opened: a "Cannot record" for want of one that the status line still shows is no
    /// longer true (Windows 11, RME native ASIO: back at 48 kHz from a rate the input had not
    /// opened at, the input recorded but the status line kept "Cannot record: no audio input
    /// device"). Anything shown since stays.
    fn input_back(&mut self) {
        if self.input_problem.take().is_some_and(|shown| shown == self.ui.status) {
            self.ui.status.clear();
        }
    }

    /// Adopt an input opened with the output at startup (see [`Self::open_audio_devices`]).
    pub fn set_audio_input(&mut self, input: Option<soundcraft_playback::record::Recorder>) {
        self.recorder = input;
    }

    /// Open the input device once (for recording and input monitoring) and feed the player. When a
    /// shared ASIO capture fails and takes the output down with it, reopen the output so it is
    /// not left without buffers. As with any reopen of the device (Apply, Reconnect audio
    /// device), the transport stops there; the status line says so and how to try the input again.
    pub(super) fn ensure_input(&mut self) {
        if self.recorder.is_some() || self.recorder_failed {
            return;
        }
        let Some(player) = &self.player else { return };
        match player.open_input(&self.ui.audio) {
            Ok(r) => {
                player.set_input(std::sync::Arc::clone(&r.monitor));
                self.recorder = Some(r);
                self.input_back();
            }
            Err(e) => self.input_failed(&e),
        }
    }

    /// The input could not open: it is not tried again until Reconnect audio device. When the
    /// failed shared ASIO capture took the output down with it (`rebuild_output`), the transport
    /// stops and the output reopens at the same position, with the MIDI inputs handed over.
    fn input_failed(&mut self, e: &soundcraft_playback::record::InputOpenError) {
        self.input_failed_with(e, |app| Player::with_generations(app.engine.session_arc(), app.engine.state_generations(), &app.ui.audio));
    }

    /// [`SoundApp::input_failed`], reopening the output with `open`. When that reopen fails too
    /// (the player falls back to the silent clock), the status line says so.
    fn input_failed_with(&mut self, e: &soundcraft_playback::record::InputOpenError, open: impl FnOnce(&Self) -> Player) {
        let was_playing = self.is_playing();
        let mut output_lost = false;
        if e.rebuild_output {
            let at = self.position();
            self.capture_plugin_states();
            if was_playing {
                self.stop_play();
            }
            if let Some(player) = self.player.take() {
                player.close_editors();
                // The old ASIO callback must be dropped before reopening the device.
            }
            let restored = open(self);
            output_lost = restored.silent;
            self.attach_midi(&restored);
            restored.locate(at);
            self.player = Some(restored);
        }
        self.recorder_failed = true;
        self.ui.status = input_failure_status(&e.message, e.rebuild_output, output_lost, was_playing);
    }

    /// Stop the transport, keeping a take in progress, when the audio output fails.
    pub(super) fn watch_output(&mut self) {
        let Some(p) = &self.player else { return };
        let Some(trouble) = p.trouble() else { return };
        let name = p.device_name.clone();
        let (cause, then) = match trouble {
            OutputTrouble::Bug => (
                crate::localization::text("the audio engine hit an internal error (see the log)").to_string(),
                crate::localization::text("Use Reconnect audio device in Setup › Playback Engine, or restart SoundCraft."),
            ),
            OutputTrouble::Gone => (
                format!("“{}” {}", name, crate::localization::text("is unavailable")),
                crate::localization::text("Check the audio device, then use Reconnect audio device in Setup › Playback Engine."),
            ),
            OutputTrouble::Stalled => (
                format!("“{}” {}", name, crate::localization::text("stopped asking for audio")),
                crate::localization::text("Use Reconnect audio device in Setup › Playback Engine."),
            ),
        };
        let (recording, playing) = (self.engine.transport.recording, self.engine.transport.playing);
        if recording || playing {
            self.stop_play();
        }
        self.ui.status = if recording {
            crate::localized_format!("Recording stopped: {cause} The take is kept up to there. {then}", cause = cause, then = then)
        } else if playing {
            crate::localized_format!("Playback stopped: {cause} {then}", cause = cause, then = then)
        } else {
            crate::localized_format!("Audio output: {cause} {then}", cause = cause, then = then)
        };
    }

    /// Stop recording, keeping the take, when the input device or the disk fails, and say as soon
    /// as a slow disk loses input.
    pub(super) fn watch_input(&mut self) {
        let recording = self.engine.transport.recording;
        let Some(r) = &mut self.recorder else { return };
        while let Some(trim) = r.monitor.take_trim() {
            log_monitor_trim(trim);
        }
        let Some(trouble) = r.trouble() else {
            let lost = r.lost_ms();
            if recording && lost > self.lost_shown {
                self.lost_shown = lost;
                self.ui.status = crate::localized_format!("The disk is too slow: this take has lost {lost} ms of input so far.", lost = lost);
            }
            return;
        };
        if recording {
            self.stop_play();
        }
        let (what, then) = match trouble {
            Trouble::Device(what) => {
                // The input is gone: the take keeps what it took in, with no wait for the rest.
                self.end_take_tail();
                self.recorder = None;
                self.recorder_failed = true;
                (what, crate::localization::text("Reconnect it, then use Reconnect audio device in Setup › Playback Engine."))
            }
            Trouble::Disk(what) => (what, crate::localization::text("Check the disk, then record again.")),
        };
        self.ui.status = if recording {
            crate::localized_format!("Recording stopped: {what} The take is kept up to there. {then}", what = what, then = then)
        } else {
            crate::localized_format!("Audio input: {what} {then}", what = what, then = then)
        };
    }

    /// Reopen the audio devices, keeping a take in progress.
    pub fn reconnect_audio(&mut self) {
        if self.is_playing() || self.engine.transport.recording {
            self.stop_play();
        }
        self.settle_take_tail();
        if let Some(p) = &self.player {
            // Its plugin editors go with it; closed here, on the main thread (see `apply_audio_config`).
            p.close_editors();
        }
        self.reopen_audio();
    }
}

/// Log a trim of the monitor input (see `InputRing::settle`). The one when the output starts
/// reading is expected where the input opens first (it runs while the output opens), so it is
/// information; one while monitoring ran means the input got ahead of the output.
fn log_monitor_trim(trim: soundcraft_playback::record::MonitorTrim) {
    let ms = |frames: usize| if trim.rate == 0 { 0.0 } else { frames as f64 * 1000.0 / f64::from(trim.rate) };
    let (n, t) = (trim.frames, trim.kept);
    if trim.running {
        log::warn!("monitor input was {n} frames behind ({:.1} ms); dropped to keep monitoring latency at {t} frames ({:.1} ms)", ms(n), ms(t));
    } else {
        log::info!(
            "monitor input was {n} frames behind when the output started ({:.1} ms); dropped to keep monitoring latency at {t} frames ({:.1} ms)",
            ms(n),
            ms(t)
        );
    }
}

/// How long the meters keep the last readings while no audio block arrives. Longer than the
/// longest device buffer (8192 frames at 44.1 kHz, 186 ms) plus the slowest meter poll (50 ms), so
/// a large buffer never reads as silence between its callbacks; once it has passed, the device has
/// stopped calling back (switched off, unplugged, stalled) and the meters fall to silence.
pub(super) const METER_STALE_SECS: f64 = 0.5;

/// After a meter take that `fresh`ly brought new blocks or not, at `now` (uptime, seconds): note
/// when the last block came in `last_block`, and clear `snap`'s readings once none has come for
/// [`METER_STALE_SECS`]. Otherwise the last block's levels would be fed to the meters every frame
/// and never fall.
pub(super) fn age_meters(snap: &mut soundcraft_playback::MeterSnapshot, fresh: bool, now: f64, last_block: &mut f64) {
    if fresh {
        *last_block = now;
    } else if now - *last_block >= METER_STALE_SECS {
        snap.clear_levels();
    }
}

/// Fold one reading into a strip's meter. `peak` is the stereo pair (a mono strip repeats its one
/// channel), `peaks` every channel of the strip: channels from the third on read from `peaks`.
pub(super) fn feed_meter(d: &mut MeterDisplay, peak: [f32; 2], peaks: &[f32], gr: f32, dt: f32) {
    // Instant attack, ~26 dB/s release, 2 s peak hold.
    let fall = 10f32.powf(-26.0 * dt / 20.0);
    // Each channel times its own hold, so activity on one channel cannot keep another's hold up.
    let channels = d.level.iter_mut().zip(&mut d.hold).zip(&mut d.hold_age).enumerate();
    for (c, ((lvl, hold), age)) in channels {
        let v = if c < 2 { peak.get(c) } else { peaks.get(c) }.copied().filter(|v| v.is_finite()).unwrap_or(0.0);
        let nv = if v >= *lvl { v } else { (*lvl * fall).max(v) };
        *lvl = if nv < 1e-5 { 0.0 } else { nv };
        if v >= *hold {
            *hold = v;
            *age = 0.0;
        }
        *age += dt;
        if *age > 2.0 {
            *hold = *lvl;
        }
        if v >= 1.0 {
            d.clip = true;
        }
    }
    d.gr = if gr > d.gr { gr } else { d.gr * fall };
}

#[cfg(test)]
mod tests {
    use super::{MeterDisplay, feed_meter};

    #[test]
    fn surround_channels_get_levels_holds_and_clip_like_the_stereo_pair() {
        let mut d = MeterDisplay::default();
        // A 5.1 strip: L R C LFE Ls Rs; the surround right channel clips.
        let peaks = [0.5, 0.4, 0.3, 0.2, 0.1, 1.0];
        feed_meter(&mut d, [0.5, 0.4], &peaks, 0.0, 0.05);
        assert_eq!(d.level.get(..6), Some(&peaks[..]));
        assert_eq!(d.hold.get(..6), Some(&peaks[..]));
        assert!(d.clip, "a clip on any channel lights the clip light");
        assert!(d.level.get(6..).is_some_and(|rest| rest.iter().all(|v| *v == 0.0)));
        // Silence: every channel falls back smoothly, and its peak hold stays up for now.
        feed_meter(&mut d, [0.0, 0.0], &[], 0.0, 0.05);
        let c = d.level.get(2).copied().unwrap_or_default();
        assert!(c > 0.0 && c < 0.3, "C falls, not drops: {c}");
        assert_eq!(d.hold.get(2).copied(), Some(0.3));
    }

    #[test]
    fn peak_holds_expire_after_two_seconds_of_silence_on_a_strip_with_unused_channels() {
        let mut d = MeterDisplay::default();
        // A stereo strip: every channel past the pair is unused and reads 0.
        feed_meter(&mut d, [0.5, 0.4], &[0.5, 0.4], 0.0, 0.05);
        for _ in 0..50 {
            feed_meter(&mut d, [0.0, 0.0], &[], 0.0, 0.05);
        }
        let l = d.hold.first().copied().unwrap_or_default();
        assert!(l < 0.5, "the L hold drops back to the falling level: {l}");
        assert_eq!(d.hold, d.level);
    }

    #[test]
    fn a_busy_channel_does_not_keep_a_silent_channels_peak_hold_up() {
        let mut d = MeterDisplay::default();
        // A 5.1 strip: L peaks once, then only C carries a steady signal.
        feed_meter(&mut d, [0.5, 0.0], &[0.5, 0.0, 0.3], 0.0, 0.05);
        for _ in 0..50 {
            feed_meter(&mut d, [0.0, 0.0], &[0.0, 0.0, 0.3], 0.0, 0.05);
        }
        let l = d.hold.first().copied().unwrap_or_default();
        assert!(l < 0.5, "the L hold expires while C plays on: {l}");
        assert_eq!(d.hold.get(2).copied(), Some(0.3));
    }

    #[test]
    fn a_meter_moving_only_past_the_stereo_pair_still_needs_repaints() {
        let mut d = MeterDisplay::default();
        assert!(!d.is_moving());
        // A 5.1 strip with signal on C only.
        feed_meter(&mut d, [0.0, 0.0], &[0.0, 0.0, 0.3], 0.0, 0.05);
        assert!(d.is_moving());
        // Its level has fallen away but the C hold is still up.
        d.level = Default::default();
        assert!(d.is_moving(), "the hold has yet to expire");
        d.hold = Default::default();
        assert!(!d.is_moving());
    }

    #[test]
    fn a_misbehaving_plugin_cannot_stick_a_meter() {
        let mut d = MeterDisplay::default();
        // Non-finite readings on the stereo pair and past it read as silence, not as a clip.
        feed_meter(&mut d, [f32::NAN, f32::INFINITY], &[f32::NAN, f32::INFINITY, f32::NAN, f32::NEG_INFINITY], 0.0, 0.05);
        assert!(d.level.iter().chain(&d.hold).all(|v| *v == 0.0) && !d.clip, "{d:?}");
        // And the next good reading shows on every channel.
        feed_meter(&mut d, [0.5, 0.4], &[0.5, 0.4, 0.3, 0.2], 0.0, 0.05);
        assert_eq!(d.level.get(..4), Some(&[0.5, 0.4, 0.3, 0.2][..]));
        assert_eq!(d.hold.get(..4), Some(&[0.5, 0.4, 0.3, 0.2][..]));
    }
}

/// Whether a track needs the audio input opened: an audio track (or an aux) that is
/// record-enabled or input-monitored. A MIDI or instrument track listens to MIDI devices, so
/// arming one does not open an audio device or complain that there is none.
pub(super) fn wants_audio_input(s: &soundcraft_model::Session) -> bool {
    s.tracks.iter().any(|t| !t.kind.is_midi() && (t.mixer.input_monitor || t.mixer.record_arm))
}

/// The status line when the input cannot open. The input is not tried again until Reconnect
/// audio device (or a new device choice). When a shared ASIO capture took the output down
/// (`output_reopened`), the output was reopened and the transport stopped: say so, and how to try
/// the input again. When that reopen failed too (`output_lost`: the silent clock runs, so nothing
/// is heard), say that as well; Reconnect audio device tries both again.
fn input_failure_status(message: &str, output_reopened: bool, output_lost: bool, was_playing: bool) -> String {
    if !output_reopened {
        return crate::localized_format!("No audio input: {e}", e = message);
    }
    let then = crate::localization::text("Use Reconnect audio device in Setup › Playback Engine.");
    let cause = if output_lost {
        crate::localized_format!("{cause} The audio output could not be reopened either.", cause = message)
    } else {
        message.to_string()
    };
    if was_playing {
        crate::localized_format!("Playback stopped: {cause} {then}", cause = cause, then = then)
    } else {
        crate::localized_format!("Audio input: {what} {then}", what = cause, then = then)
    }
}

#[cfg(test)]
mod audio_input_tests {
    use super::{input_failure_status, wants_audio_input};

    /// A shared ASIO capture that fails reopens the output and stops the transport; the input is
    /// tried again only on Reconnect audio device, so the status says both.
    #[test]
    fn a_failed_shared_capture_says_playback_stopped_and_how_to_retry() {
        let reconnect = "Use Reconnect audio device in Setup › Playback Engine.";
        let playing = input_failure_status("duplex build refused", true, false, true);
        assert!(playing.starts_with("Playback stopped: duplex build refused"), "{playing}");
        assert!(playing.ends_with(reconnect), "{playing}");
        let stopped = input_failure_status("duplex build refused", true, false, false);
        assert!(stopped.starts_with("Audio input: duplex build refused"), "{stopped}");
        assert!(stopped.ends_with(reconnect), "{stopped}");
        assert_eq!(input_failure_status("no audio input device", false, false, true), "No audio input: no audio input device");
    }
    use soundcraft_model::{ChannelFormat, Session, TrackKind};

    /// Measured on Windows 11 (RME native ASIO): back at 48 kHz from a rate the input had not
    /// opened at, the input recorded but the status line still said "Cannot record: no audio input
    /// device". An input that opens clears it; a newer status stays.
    #[test]
    fn an_input_that_opens_clears_the_cannot_record_it_caused() {
        let mut app = crate::SoundApp::new(soundcraft_engine::Engine::default(), None, crate::services::Services::default());
        let s = app.engine.session_mut();
        let id = s.add_track(TrackKind::Audio, ChannelFormat::Mono, None);
        s.track_mut(id).unwrap().mixer.record_arm = true;
        app.start_recording();
        assert_eq!(app.ui.status, "Cannot record: no audio input device");
        app.input_back();
        assert_eq!(app.ui.status, "", "the input is there now");
        app.input_back();
        app.start_recording();
        app.ui.status = "Saved".into();
        app.input_back();
        assert_eq!(app.ui.status, "Saved", "a newer status stays");
    }

    /// The output a failed shared ASIO capture took down is reopened where the transport was, with
    /// the transport stopped; a capture that failed on its own leaves the output alone.
    #[test]
    fn a_shared_capture_that_took_the_output_down_reopens_it_where_it_was() {
        use soundcraft_playback::record::InputOpenError;
        let engine = soundcraft_engine::Engine::default();
        let player = soundcraft_playback::Player::new(engine.session_arc());
        let mut app = crate::SoundApp::new(engine, Some(player), crate::Services::default());
        let mark = |app: &mut crate::SoundApp| app.player.as_mut().unwrap().device_name = "the player before".into();
        let name = |app: &crate::SoundApp| app.player.as_ref().unwrap().device_name.clone();
        app.engine.execute("edit.select", &serde_json::json!({"start": 96_000, "end": 96_000})).unwrap();
        mark(&mut app);
        app.input_failed(&InputOpenError { message: "no input".into(), rebuild_output: false });
        assert_eq!(name(&app), "the player before", "an input that failed alone keeps the output");
        app.recorder_failed = false;
        app.input_failed(&InputOpenError { message: "duplex build refused".into(), rebuild_output: true });
        assert_ne!(name(&app), "the player before", "the output is reopened");
        assert_eq!(app.player.as_ref().unwrap().position(), 96_000, "where the transport was");
        assert!(app.recorder_failed, "the input waits for Reconnect audio device");
        // While playing: the transport stops.
        app.recorder_failed = false;
        app.engine.execute("transport.play", &serde_json::json!({})).unwrap();
        app.handle_transport(1.0 / 60.0);
        assert!(app.is_playing());
        mark(&mut app);
        app.input_failed(&InputOpenError { message: "duplex build refused".into(), rebuild_output: true });
        assert_ne!(name(&app), "the player before");
        assert!(!app.is_playing(), "the transport stops");
        assert!(app.ui.status.starts_with("Playback stopped"), "{}", app.ui.status);
        app.player.as_ref().unwrap().stop();
    }

    /// A shared ASIO capture that fails takes the output down, and reopening the output fails
    /// too: the player falls back to the silent clock where the transport was, the transport
    /// stops, the input waits for Reconnect audio device, and the status line names both
    /// failures, while playing and while stopped.
    #[test]
    fn a_failed_shared_capture_whose_output_restore_also_fails_says_both() {
        use soundcraft_playback::record::InputOpenError;
        let refused = InputOpenError { message: "duplex build refused.".into(), rebuild_output: true };
        for playing in [false, true] {
            let engine = soundcraft_engine::Engine::default();
            let player = soundcraft_playback::Player::new(engine.session_arc());
            let mut app = crate::SoundApp::new(engine, Some(player), crate::Services::default());
            app.engine.execute("edit.select", &serde_json::json!({"start": 96_000, "end": 96_000})).unwrap();
            if playing {
                app.engine.execute("transport.play", &serde_json::json!({})).unwrap();
                app.handle_transport(1.0 / 60.0);
                assert!(app.is_playing());
            }
            let at = app.position();
            // The reopen finds no device: what `Player::with_generations` returns then.
            app.input_failed_with(&refused, |app| {
                let mut silent = soundcraft_playback::Player::new(app.engine.session_arc());
                silent.silent = true;
                silent.device_name = "No audio device (silent)".into();
                silent
            });
            let p = app.player.as_ref().expect("a player is kept: the silent clock");
            assert!(p.silent);
            assert_eq!(p.position(), at, "where the transport was");
            assert!(!app.is_playing(), "the transport is stopped");
            assert!(app.recorder_failed, "the input waits for Reconnect audio device");
            let status = &app.ui.status;
            assert!(
                status.starts_with(if playing { "Playback stopped: duplex build refused." } else { "Audio input: duplex build refused." }),
                "{status}"
            );
            assert!(status.contains("The audio output could not be reopened either."), "{status}");
            assert!(status.ends_with("Use Reconnect audio device in Setup › Playback Engine."), "{status}");
        }
        assert_eq!(
            input_failure_status("duplex build refused.", true, true, false),
            "Audio input: duplex build refused. The audio output could not be reopened either. Use Reconnect audio device in Setup › Playback Engine."
        );
    }

    #[test]
    fn only_audio_tracks_ask_for_the_audio_input() {
        let mut s = Session::default();
        let synth = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, None);
        let midi = s.add_track(TrackKind::Midi, ChannelFormat::Stereo, None);
        let vox = s.add_track(TrackKind::Audio, ChannelFormat::Mono, None);
        assert!(!wants_audio_input(&s));
        s.track_mut(synth).unwrap().mixer.record_arm = true;
        s.track_mut(midi).unwrap().mixer.input_monitor = true;
        assert!(!wants_audio_input(&s), "armed and monitored MIDI tracks listen to MIDI devices");
        s.track_mut(vox).unwrap().mixer.input_monitor = true;
        assert!(wants_audio_input(&s));
        s.track_mut(vox).unwrap().mixer.input_monitor = false;
        s.track_mut(vox).unwrap().mixer.record_arm = true;
        assert!(wants_audio_input(&s));
    }
}

#[cfg(test)]
mod meter_tests {
    use super::{METER_STALE_SECS, MeterDisplay, age_meters, feed_meter};
    use soundcraft_mix::StripMeter;
    use soundcraft_model::TrackId;
    use soundcraft_playback::MeterSnapshot;

    /// Runs the UI's meter loop for `secs` at 60 frames a second, polling at 20 Hz as the Edit
    /// window does; `blocks(prev, now)` says whether a block (with `peak`) arrived since the
    /// previous poll.
    fn run(secs: f64, peak: [f32; 2], blocks: impl Fn(f64, f64) -> bool) -> (MeterDisplay, f32) {
        let t = TrackId(1);
        let mut snap = MeterSnapshot::default();
        let mut d = MeterDisplay::default();
        let (mut last_block, mut last_poll, mut lowest) = (f64::NEG_INFINITY, f64::NEG_INFINITY, f32::INFINITY);
        let dt = 1.0 / 60.0;
        let mut now = 0.0;
        while now < secs {
            if now - last_poll >= 1.0 / 20.0 {
                let fresh = blocks(last_poll.max(-1e-9), now);
                if fresh {
                    let m = snap.tracks.entry(t).or_insert_with(StripMeter::default);
                    m.peak = peak;
                    m.peaks = peak.to_vec();
                }
                age_meters(&mut snap, fresh, now, &mut last_block);
                last_poll = now;
            }
            let (peak, peaks) = snap.tracks.get(&t).map_or(([0.0; 2], Vec::new()), |m| (m.peak, m.peaks.clone()));
            feed_meter(&mut d, peak, &peaks, 0.0, dt as f32);
            if now > 0.0 {
                lowest = lowest.min(d.level[0]);
            }
            now += dt;
        }
        (d, lowest)
    }

    #[test]
    fn meters_fall_to_silence_when_the_device_stops_calling_back() {
        // Blocks come for a second, then the device is switched off: no callback ever again.
        let (d, _) = run(6.0, [0.4; 2], |_, now| now < 1.0);
        assert!(d.level.iter().chain(&d.hold).all(|v| *v == 0.0), "the meter still reads {d:?}");
    }

    /// A silent channel does not keep the other channel's peak hold up: 0.0 meets a hold of 0.0
    /// every frame, which must not restart the other channel's hold time.
    #[test]
    fn a_silent_channel_does_not_keep_the_other_channels_peak_hold() {
        let (d, _) = run(6.0, [0.4, 0.0], |_, now| now < 1.0);
        assert!(d.level.iter().chain(&d.hold).all(|v| *v == 0.0), "the meter still reads {d:?}");
    }

    #[test]
    fn a_large_device_buffer_keeps_the_meters_up_between_callbacks() {
        // 8192 frames at 44.1 kHz: one block every 186 ms, several polls without one.
        let period = 8192.0 / 44_100.0;
        assert!(period + 1.0 / 20.0 < METER_STALE_SECS);
        let (d, lowest) = run(3.0, [0.4; 2], |prev, now| (now / period).floor() > (prev / period).floor());
        assert!(lowest >= 0.4 && d.level[0] >= 0.4, "the meter dropped to {lowest} between callbacks");
    }
}
