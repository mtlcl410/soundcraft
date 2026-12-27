//! An input that went away, waited for on its own and reopened once it is back (the output's
//! wait is `SoundApp::watch_device_return`), and the system default followed where the stream
//! open on it is not told when the default moves (`DefaultWatch`).

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use super::SoundApp;
use super::audio::{AUTO_REOPEN_GAP, BACK_WHEN_BACK, DEVICE_POLL, StoppedDevice, input_status, output_status, retry_delay};
use crate::DeviceSide as Side;

/// Readings in a row that must name another default device before it is followed: a default that
/// is switching can be named for a moment.
const STEADY: u32 = 2;

/// An input that went away (see `SoundApp::input_lost`), or was closed to follow a moved system
/// default: what it is waited for as, when to look for it next, the lookup running now, and the
/// reopens that did not open it (the backoff, [`retry_delay`]).
pub(crate) struct InputWait {
    /// The input that went away, or the default it follows now.
    pub(super) name: String,
    next: web_time::Instant,
    tries: u32,
    pub(super) probe: Option<std::thread::JoinHandle<bool>>,
    /// It was working and closed to follow the system default, rather than lost.
    followed: bool,
}

impl InputWait {
    /// Look for it at once, the backoff started afresh (Reconnect).
    pub(super) fn retry_now(&mut self, now: web_time::Instant) {
        self.next = now;
        self.tries = 0;
    }

    /// What the status line says while it is waited for.
    fn status(&self, input: Option<&str>) -> String {
        let what = format!("“{}” {}", input.unwrap_or(&self.name), crate::localization::text("is unavailable"));
        input_status(false, &what, crate::localization::text(BACK_WHEN_BACK))
    }
}

/// Reads the names of the system default output and input of an audio system (first argument,
/// `None` for the default one; see [`soundcraft_playback::devices::default_names`]).
pub(crate) type DefaultNames = Arc<dyn Fn(Option<&str>) -> (Option<String>, Option<String>) + Send + Sync>;

/// What a [`DefaultWatch`] watches: the audio system, and the output and input open on the
/// system default, by their names (`None`: not watched).
type Watched = (Option<String>, Option<String>, Option<String>);

/// Follows the system default where the stream opened on it does not: one pinned to the device
/// that was the default when it opened (see `soundcraft_playback::devices::pins_the_default`). A
/// background thread reads the names of the current defaults, never the device lists, and the app
/// reopens on a default that moved to another device.
pub(crate) struct DefaultWatch {
    /// What the background thread reads for, `None` while nothing is watched.
    watched: Option<Watched>,
    /// The readings; dropping it ends the thread at its next reading.
    readings: Option<Receiver<(Option<String>, Option<String>)>>,
    /// Readings in a row that named another default output and input than the one open.
    moved: (u32, u32),
    /// The default output and input the last reading named.
    now: (Option<String>, Option<String>),
    names: DefaultNames,
    every: std::time::Duration,
}

impl Default for DefaultWatch {
    fn default() -> Self {
        Self::with_names(Arc::new(soundcraft_playback::devices::default_names), DEVICE_POLL)
    }
}

impl DefaultWatch {
    /// Reads the default devices' names with `names` every `every`.
    pub(crate) fn with_names(names: DefaultNames, every: std::time::Duration) -> Self {
        DefaultWatch { watched: None, readings: None, moved: (0, 0), now: (None, None), names, every }
    }

    /// Stop reading the defaults.
    pub(super) fn stop(&mut self) {
        self.watched = None;
        self.readings = None;
        self.moved = (0, 0);
        self.now = (None, None);
    }

    /// Watch the system default of audio system `system` while the output and the input named
    /// (`None`: not open on a pinned default) are open on it. Returns the default output and input
    /// that replaced them, once another device was named the default in [`STEADY`] readings in a
    /// row.
    fn moved(&mut self, system: Option<String>, output: Option<String>, input: Option<String>) -> (Option<String>, Option<String>) {
        if output.is_none() && input.is_none() {
            self.stop();
            return (None, None);
        }
        let watched = (system, output, input);
        if self.watched.as_ref() != Some(&watched) {
            self.stop();
            let (tx, rx) = channel();
            let (names, every, system) = (Arc::clone(&self.names), self.every, watched.0.clone());
            let reader = std::thread::Builder::new().name("audio default watch".into()).spawn(move || {
                while tx.send(names(system.as_deref())).is_ok() {
                    std::thread::sleep(every);
                }
            });
            match reader {
                Ok(_) => self.readings = Some(rx),
                Err(e) => log::warn!("cannot watch the system default audio device: {e}"),
            }
            self.watched = Some(watched);
        }
        let (Some(readings), Some((_, output, input))) = (&self.readings, &self.watched) else { return (None, None) };
        for (out, inp) in readings.try_iter() {
            self.moved.0 = if moved_from(output, &out) { self.moved.0 + 1 } else { 0 };
            self.moved.1 = if moved_from(input, &inp) { self.moved.1 + 1 } else { 0 };
            self.now = (out, inp);
        }
        (self.now.0.clone().filter(|_| self.moved.0 >= STEADY), self.now.1.clone().filter(|_| self.moved.1 >= STEADY))
    }
}

/// Whether the system default is another device (`default`) than the one open on it (`open`).
fn moved_from(open: &Option<String>, default: &Option<String>) -> bool {
    open.is_some() && default.is_some() && open != default
}

impl SoundApp {
    /// The input `name` went away (its stream said so; see `Recorder::gone`): the take keeps what
    /// it took in, the input closes, the choice stays, and the input is looked for every
    /// [`DEVICE_POLL`] and reopened once it is listed (`watch_input_return`), whatever the output
    /// does. A device chosen by name is waited for by that name and no other input opens in its
    /// place; with the system default chosen, any default input ends the wait. An input lost again
    /// within [`AUTO_REOPEN_GAP`] of the reopen that brought it back keeps the backoff it reached.
    pub(super) fn input_lost(&mut self, name: String) {
        // Waited for by the name chosen, which is what ends the wait (`input_opened`).
        let name = self.ui.audio.input.clone().unwrap_or(name);
        let now = self.clock_now();
        let tries = self
            .input_back_at
            .take()
            .filter(|(back, at, _)| *back == name && now.saturating_duration_since(*at) < AUTO_REOPEN_GAP)
            .map_or(0, |(_, _, tries)| tries + 1);
        log::info!("audio input “{name}” is not there: SoundCraft keeps it chosen and looks for it to reopen it (in {:?})", retry_delay(tries));
        self.end_take_tail();
        self.recorder = None;
        self.recorder_failed = true;
        self.input_wait = Some(InputWait { name, next: now + retry_delay(tries), tries, probe: None, followed: false });
    }

    /// While an input is waited for (`input_lost`, `watch_default`), look for it on a thread of
    /// its own when due (a lookup lists the audio system's devices) and open it once it is listed
    /// and the transport is stopped. An input that does not open (or a device chosen by name that
    /// opens as another) is tried again later, each time a little later ([`retry_delay`]): the
    /// wait ends only when an input opens (`input_opened`), the user chooses devices (Apply), or
    /// the audio system goes. While the output is waited for, its reopen comes first: it opens the
    /// input too where the two are one device.
    pub(super) fn watch_input_return(&mut self) {
        let busy = self.engine.transport.recording || self.is_playing();
        let output_ready = self.awaiting.is_none() && self.reopen_pending.is_none() && self.player.as_ref().is_some_and(|p| !p.silent);
        let now = self.clock_now();
        let Some(wait) = &mut self.input_wait else { return };
        if let Some(probe) = wait.probe.take_if(|p| p.is_finished()) {
            let listed = probe.join().unwrap_or(false);
            if listed && !busy && output_ready {
                self.reopen_input();
                return;
            }
            wait.next = now + retry_delay(wait.tries);
        }
        if busy || !output_ready {
            return;
        }
        // The output's problem left the status line (its device opened again), or a notice did:
        // the input still waited for is said again.
        let shown = self.device_problem.as_ref().is_some_and(|(shown, side)| *side == Side::Output || *shown == self.ui.status);
        if !shown && self.ui.status.is_empty() && !wait.followed {
            let status = wait.status(self.ui.audio.input.as_deref());
            self.show_device_problem(status, Side::Input);
        }
        let Some(wait) = &mut self.input_wait else { return };
        if wait.probe.is_some() || now < wait.next {
            return;
        }
        // On ASIO the input is the open driver's: a lookup would list the drivers under it.
        if self.ui.audio.system.as_deref() == Some("ASIO") {
            self.reopen_input();
            return;
        }
        let Some(wait) = &mut self.input_wait else { return };
        let (cfg, listed) = (self.ui.audio.clone(), self.input_listed);
        wait.probe = std::thread::Builder::new().name("audio input probe".into()).spawn(move || listed(&cfg)).ok();
    }

    /// Open the input waited for, now that it is listed (see `watch_input_return`): it opens as
    /// any input does (`ensure_input`, which ends the wait), or the wait goes on with the backoff.
    fn reopen_input(&mut self) {
        self.recorder = None;
        self.recorder_failed = false;
        self.input_reopening = true;
        self.ensure_input();
        self.input_reopening = false;
        let now = self.clock_now();
        // An input opened: `ensure_input` ended the wait when it is the one waited for.
        if self.recorder.is_some() {
            self.input_wait = None;
            return;
        }
        let Some(wait) = &mut self.input_wait else { return };
        // `ensure_input` opened nothing yet (an idle ASIO output reopening): soon again.
        if !self.recorder_failed {
            wait.next = now + DEVICE_POLL;
            self.recorder_failed = true;
            return;
        }
        wait.tries += 1;
        let delay = retry_delay(wait.tries);
        wait.next = now + delay;
        let status = wait.status(self.ui.audio.input.as_deref());
        log::info!("audio input “{}” is listed but did not open; trying again in {delay:?}", self.ui.audio.input.as_deref().unwrap_or(&wait.name));
        // Said in place of what `ensure_input` said (the input is still waited for), but not over
        // anything else the status line says now.
        let ours = self.device_problem.as_ref().is_some_and(|(shown, side)| *side == Side::Input && *shown == self.ui.status);
        if ours || self.ui.status.is_empty() {
            self.show_device_problem(status, Side::Input);
        }
    }

    /// The input `name` opened: an input waited for is back when it is the one chosen by name, or,
    /// with the system default chosen, whichever default opened (the default may have moved to
    /// another device). Says which device opened, for a moment (`show_recovered`).
    pub(super) fn input_opened(&mut self, name: &str) {
        let default = self.ui.audio.input.is_none();
        let Some(wait) = self.input_wait.take_if(|w| default || w.name == name) else { return };
        log::info!("audio input “{}” waited for: “{name}” opened after {} reopens that did not", wait.name, wait.tries);
        self.input_back_at = Some((name.to_string(), self.clock_now(), wait.tries));
        let status = if wait.followed {
            crate::localized_format!("SoundCraft follows the system default input, now “{name}”.", name = name)
        } else if wait.name == name {
            crate::localized_format!("Audio input “{name}” is back. SoundCraft reopened it.", name = name)
        } else {
            crate::localized_format!("SoundCraft opened the system default input, “{new}”, in place of “{old}”.", new = name, old = wait.name)
        };
        self.show_recovered(status);
    }

    /// The output waited for, by name.
    pub(crate) fn awaiting_output(&self) -> Option<&str> {
        self.awaiting.as_ref().map(|a| a.name.as_str())
    }

    /// The input and output waited for, by name, for `ui.inspect` and `ui.reconnect_audio`: null
    /// when none is.
    pub(crate) fn audio_lost(&self) -> serde_json::Value {
        let output = self.awaiting.as_ref().map(|a| a.name.clone());
        let input = self.input_wait.as_ref().map(|w| w.name.clone());
        if output.is_none() && input.is_none() {
            return serde_json::Value::Null;
        }
        serde_json::json!({"output": output, "input": input})
    }

    /// Follow the system default where the stream open on it is pinned to the device that was the
    /// default then (see [`DefaultWatch`]): with no device chosen by name, once another device is
    /// the default, reopen the output on it, or the input. Nothing is reopened while the transport
    /// runs, so the default is not read then; nor while a device is waited for or a reset reopen
    /// is due, whose reopens open the current default anyway.
    pub(super) fn watch_default(&mut self) {
        let running = self.engine.transport.recording || self.is_playing() || self.take_tail.is_some();
        if running || self.awaiting.is_some() || self.input_wait.is_some() || self.reopen_pending.is_some() {
            self.default_watch.stop();
            return;
        }
        let output = self.player.as_ref().filter(|p| p.pinned_default && !p.silent && self.ui.audio.output.is_none()).map(|p| p.device_name.clone());
        let input = self.recorder.as_ref().filter(|r| r.pinned_default && self.ui.audio.input.is_none()).map(|r| r.device_name.clone());
        let (output, input) = self.default_watch.moved(self.ui.audio.system.clone(), output, input);
        let at = self.clock_now();
        // A default that keeps moving (a headset switching profiles) is followed once per
        // `AUTO_REOPEN_GAP`: each follow reopens every device and plugin.
        let rested = self.followed_at.is_none_or(|t| at.saturating_duration_since(t) >= AUTO_REOPEN_GAP);
        if !rested {
            return;
        }
        if let Some(now) = output {
            self.default_watch.stop();
            self.followed_at = Some(at);
            self.follow_default_output(now);
        } else if let Some(now) = input {
            self.default_watch.stop();
            self.followed_at = Some(at);
            log::info!("the system default audio input is now “{now}”: SoundCraft closes the input open on the old one to open it");
            self.recorder = None;
            self.recorder_failed = true;
            self.input_wait = Some(InputWait { name: now, next: self.clock_now(), tries: 0, probe: None, followed: true });
        }
    }

    /// The system default output is now `now`: close the devices and open them on it, as an
    /// automatic reopen does. One that starts no output is waited for and tried again with the
    /// backoff, as after a reset (`not_running_yet`).
    fn follow_default_output(&mut self, now: String) {
        log::info!("the system default audio output is now “{now}”: SoundCraft reopens the devices on it");
        self.reopen_devices(true);
        if self.awaiting.is_some() {
            return;
        }
        match self.player.as_ref().filter(|p| !p.silent).map(|p| p.device_name.clone()) {
            Some(opened) => {
                self.show_recovered(crate::localized_format!("SoundCraft follows the system default output, now “{name}”.", name = opened))
            }
            None => {
                let cause = format!("“{now}” {}", crate::localization::text("is unavailable"));
                let status = output_status(false, false, &cause, crate::localization::text(BACK_WHEN_BACK));
                let mut s = StoppedDevice::new(cause, status);
                s.reopens = 1;
                let since = self.clock_now();
                self.not_running_yet(now, since, s);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use soundcraft_playback::record::{InputOpenError, Recorder};
    use soundcraft_playback::{AudioConfig, Player};
    use std::sync::{Arc, Mutex};

    const MIC: &str = "USB Mic";
    const WEBCAM: &str = "Webcam Mic";

    /// An app whose output runs on "Speakers" and whose input is `input` (`None`: the system
    /// default), open on "USB Mic".
    fn app(input: Option<&str>) -> crate::SoundApp {
        let mut app = crate::SoundApp::new(soundcraft_engine::Engine::default(), None, crate::services::Services::default());
        app.ui.audio.input = input.map(Into::into);
        let mut p = Player::without_device(app.engine.session_arc());
        p.silent = false;
        p.device_name = "Speakers".into();
        app.player = Some(p);
        app.recorder = Some(Recorder::detached(MIC, 48_000, 2));
        app.find_missing = |_| None;
        app
    }

    fn opens_the_mic(_: &Player, _: &AudioConfig) -> Result<Recorder, InputOpenError> {
        Ok(Recorder::detached(MIC, 48_000, 2))
    }

    /// What the system default gives once the default input moved to another device.
    fn opens_the_webcam(_: &Player, _: &AudioConfig) -> Result<Recorder, InputOpenError> {
        Ok(Recorder::detached(WEBCAM, 48_000, 1))
    }

    fn opens_nothing(_: &Player, _: &AudioConfig) -> Result<Recorder, InputOpenError> {
        Err(String::from("no audio input device").into())
    }

    /// The input stream reports that its device went away, and the app reads it.
    fn unplug_input(app: &mut crate::SoundApp) {
        app.recorder.as_ref().unwrap().lose_for_test();
        app.watch_input();
    }

    /// Let the input wait look now and act on what its lookup finds.
    fn look(app: &mut crate::SoundApp) {
        let now = app.clock_now();
        if let Some(w) = &mut app.input_wait {
            w.next = now;
        }
        app.watch_input_return();
        while app.input_wait.as_ref().and_then(|w| w.probe.as_ref()).is_some_and(|p| !p.is_finished()) {
            std::thread::yield_now();
        }
        app.watch_input_return();
    }

    fn lost_input(app: &crate::SoundApp) -> Option<String> {
        app.audio_lost()["input"].as_str().map(str::to_string)
    }

    /// An input on a device of its own that goes away is waited for on its own and reopened once
    /// it is back, with no step for the user; meanwhile nothing opens in its place, even when
    /// something asks for the input on every frame.
    #[test]
    fn an_input_that_goes_away_is_waited_for_and_reopened_once_back() {
        let mut app = app(Some(MIC));
        unplug_input(&mut app);
        assert!(app.recorder.is_none());
        assert_eq!(lost_input(&app).as_deref(), Some(MIC));
        assert!(app.ui.status.contains(MIC) && app.ui.status.contains("when it is back"), "{}", app.ui.status);
        assert!(app.player.as_ref().is_some_and(|p| !p.silent), "the output goes on");
        app.open_input = opens_the_webcam;
        app.ensure_input();
        assert!(app.recorder.is_none(), "no other input opens in its place");
        app.input_listed = |_| false;
        look(&mut app);
        assert!(app.recorder.is_none() && app.input_wait.is_some(), "not listed: still waited for");
        app.input_listed = |_| true;
        app.open_input = opens_the_mic;
        look(&mut app);
        assert_eq!(app.recorder.as_ref().map(|r| r.device_name.as_str()), Some(MIC));
        assert!(app.audio_lost().is_null());
        assert!(app.ui.status.contains("is back"), "{}", app.ui.status);
    }

    /// A reopen that fails does not end the wait: the input is tried again, each time a little
    /// later, until it opens. A device chosen by name that opens as another is such a failure.
    #[test]
    fn an_input_reopen_that_fails_is_tried_again() {
        let mut app = app(Some(MIC));
        unplug_input(&mut app);
        app.input_listed = |_| true;
        for open in [opens_nothing as fn(&Player, &AudioConfig) -> Result<Recorder, InputOpenError>, opens_the_webcam] {
            app.open_input = open;
            let before = app.input_wait.as_ref().map(|w| w.tries).unwrap();
            look(&mut app);
            assert!(app.recorder.is_none());
            assert!(app.input_wait.as_ref().is_some_and(|w| w.tries > before && w.next > app.clock_now()), "tried again later");
            assert_eq!(lost_input(&app).as_deref(), Some(MIC));
        }
        app.open_input = opens_the_mic;
        look(&mut app);
        assert!(app.recorder.is_some() && app.input_wait.is_none());
    }

    /// With the system default chosen, any default input ends the wait,
    /// and the status names the one that opened; a device chosen by name is still waited for
    /// when another opens.
    #[test]
    fn an_input_opened_on_a_moved_default_ends_the_wait_and_is_named() {
        let mut app = app(None);
        unplug_input(&mut app);
        app.input_listed = |_| true;
        app.open_input = opens_the_webcam;
        look(&mut app);
        assert_eq!(app.recorder.as_ref().map(|r| r.device_name.as_str()), Some(WEBCAM));
        assert!(app.audio_lost().is_null());
        assert!(app.ui.status.contains(WEBCAM) && app.ui.status.contains(MIC), "{}", app.ui.status);

        let mut named = self::app(Some(MIC));
        unplug_input(&mut named);
        named.input_listed = |_| true;
        named.open_input = opens_the_webcam;
        look(&mut named);
        assert!(named.recorder.is_none());
        assert_eq!(lost_input(&named).as_deref(), Some(MIC));
    }

    /// An input lost on its own leaves the output alone, also at an automatic reopen (a reset of
    /// the output's device): the output reopens and the input is still waited for on its own.
    #[test]
    fn a_missing_input_does_not_keep_the_output_closed() {
        let mut app = app(Some(MIC));
        app.ui.audio.output = Some("Speakers".into());
        unplug_input(&mut app);
        app.find_missing = |cfg| cfg.input.clone().or(cfg.output.clone().filter(|o| o != "Speakers"));
        app.open_devices = |session, _| {
            let mut p = Player::without_device(session);
            p.silent = false;
            p.device_name = "Speakers".into();
            (p, None)
        };
        app.reopen_devices(true);
        assert!(app.awaiting.is_none(), "the output is not waited for");
        assert!(app.player.as_ref().is_some_and(|p| !p.silent && p.device_name == "Speakers"));
        assert_eq!(lost_input(&app).as_deref(), Some(MIC));
        assert!(app.audio_lost()["output"].is_null());
    }

    /// An input chosen by name that is not there when it opens (Apply, Reconnect, a launch without
    /// it) is not replaced by the default: it is waited for.
    #[test]
    fn a_named_input_missing_at_its_open_is_waited_for_not_replaced() {
        let mut app = app(Some(MIC));
        app.recorder = None;
        app.open_input = opens_the_webcam;
        app.ensure_input();
        assert!(app.recorder.is_none());
        assert_eq!(lost_input(&app).as_deref(), Some(MIC));
        assert!(app.ui.status.contains(MIC), "{}", app.ui.status);
    }

    /// The same at launch, and while the output is waited for: the input is waited for too, so
    /// it reopens once the output runs again rather than staying closed until Reconnect.
    #[test]
    fn a_named_input_missing_at_launch_or_while_the_output_is_away_is_waited_for() {
        let mut app = app(Some(MIC));
        app.recorder = None;
        app.player = None;
        app.ui.audio.output = Some("Interface".into());
        app.open_devices = |session, _| {
            let mut p = Player::without_device(session);
            p.silent = false;
            p.device_name = "Interface".into();
            (p, Some(Recorder::detached("Interface", 48_000, 2)))
        };
        app.open_audio_at_launch();
        assert!(app.recorder.is_none());
        assert_eq!(lost_input(&app).as_deref(), Some(MIC));

        let mut away = self::app(Some(MIC));
        away.recorder = None;
        away.output_trouble(super::super::OutputTrouble::Gone, "Speakers".into(), 48_000);
        // The output's reopen runs and the input asks before its device is listed.
        let mut p = Player::without_device(away.engine.session_arc());
        p.silent = false;
        p.device_name = "Speakers".into();
        away.player = Some(p);
        away.awaiting.as_mut().unwrap().next = away.clock_now();
        away.open_input = opens_the_webcam;
        away.recorder_failed = false;
        away.ensure_input();
        assert!(away.recorder.is_none());
        assert_eq!(lost_input(&away).as_deref(), Some(MIC), "waited for, to open once the output runs");
    }

    /// Choosing another input (Apply) ends the wait for the missing one, and its "reopens it when
    /// it is back" leaves the status line, also while nothing asks for the new input yet (on two
    /// devices it opens only for a track that records or monitors).
    #[test]
    fn choosing_another_input_ends_the_wait_and_its_status() {
        const GONE: &str = "No Such Mic 1234";
        let mut app = app(Some(GONE));
        app.recorder = None;
        app.open_input = opens_the_mic;
        app.ensure_input();
        assert_eq!(lost_input(&app).as_deref(), Some(GONE));
        assert!(app.ui.status.contains(GONE), "{}", app.ui.status);
        app.open_devices = |session, _| {
            let mut p = Player::without_device(session);
            p.silent = false;
            p.device_name = "Speakers".into();
            (p, None)
        };
        let mut cfg = app.ui.audio.clone();
        cfg.input = Some(MIC.into());
        app.apply_audio_config(cfg).unwrap();
        assert!(app.audio_lost().is_null());
        assert!(!app.ui.status.contains(GONE), "{}", app.ui.status);
        app.ensure_input();
        assert_eq!(app.recorder.as_ref().map(|r| r.device_name.as_str()), Some(MIC));
        assert!(!app.ui.status.contains(GONE), "{}", app.ui.status);
    }

    /// Reconnect looks for an input waited for at once, and the wait goes on while it is away.
    #[test]
    fn reconnect_keeps_waiting_for_an_input_still_away() {
        let mut app = app(Some(MIC));
        unplug_input(&mut app);
        app.input_listed = |_| false;
        look(&mut app);
        let _ = app.run("ui.reconnect_audio", serde_json::json!({}));
        assert!(app.input_wait.as_ref().is_some_and(|w| w.tries == 0 && w.next <= app.clock_now()), "looked for again at once");
        let r = app.run("ui.reconnect_audio", serde_json::json!({})).unwrap();
        assert_eq!(r["audio_lost"]["input"], serde_json::json!(MIC));
        app.find_missing = |_| None;
        app.input_listed = |_| true;
        app.open_input = opens_the_mic;
        look(&mut app);
        assert!(app.recorder.is_some());
    }

    /// With the system default chosen, Reconnect on an output waited for
    /// opens the current default, which ends the wait even when the default is another device by
    /// now, and says which one opened.
    #[test]
    fn reconnect_on_a_moved_default_output_ends_the_wait_and_names_it() {
        let mut app = app(None);
        app.output_trouble(super::super::OutputTrouble::Gone, "USB Interface".into(), 48_000);
        assert_eq!(app.audio_lost()["output"], serde_json::json!("USB Interface"));
        app.open_devices = |session, _| {
            let mut p = Player::without_device(session);
            p.silent = false;
            p.device_name = "Speakers".into();
            (p, None)
        };
        let r = app.run("ui.reconnect_audio", serde_json::json!({})).unwrap();
        assert!(r["audio_lost"].is_null(), "{r}");
        assert_eq!(r["device"]["name"], serde_json::json!("Speakers"));
        let status = r["status"].as_str().unwrap();
        assert!(status.contains("Speakers") && status.contains("USB Interface"), "{status}");
    }

    /// With the system default chosen, an output waited for that comes back as another device
    /// (the default moved while it was away) is said to be that device, not "back".
    #[test]
    fn an_output_that_reopens_on_another_default_is_named() {
        let mut app = app(None);
        app.recorder = None;
        app.output_trouble(super::super::OutputTrouble::Gone, "USB Interface".into(), 48_000);
        app.open_devices = |session, _| {
            let mut p = Player::without_device(session);
            p.silent = false;
            p.device_name = "Speakers".into();
            (p, None)
        };
        let now = app.clock_now();
        if let Some(a) = &mut app.awaiting {
            a.next = now;
        }
        app.watch_device_return(false);
        while app.awaiting.as_ref().is_some_and(|a| a.probe.as_ref().is_some_and(|p| !p.is_finished())) {
            std::thread::yield_now();
        }
        app.watch_device_return(false);
        for _ in 0..10 {
            app.advance_test_clock(std::time::Duration::from_millis(100));
            app.player.as_ref().unwrap().callbacks_for_test(10);
            app.watch_device_return(false);
        }
        assert!(app.awaiting.is_none(), "running: back");
        assert!(app.ui.status.contains("Speakers") && app.ui.status.contains("USB Interface"), "{}", app.ui.status);
        assert!(!app.ui.status.contains("is back"), "{}", app.ui.status);
    }

    /// Default names a test sets.
    #[derive(Clone, Default)]
    struct Defaults(Arc<Mutex<(Option<String>, Option<String>)>>);

    impl Defaults {
        fn set(&self, output: Option<&str>, input: Option<&str>) {
            *self.0.lock().unwrap() = (output.map(Into::into), input.map(Into::into));
        }

        fn watch(&self) -> super::DefaultWatch {
            let names = Arc::clone(&self.0);
            super::DefaultWatch::with_names(Arc::new(move |_| names.lock().unwrap().clone()), std::time::Duration::from_millis(1))
        }
    }

    /// Read the defaults until a move is acted on, or give up.
    fn follow(app: &mut crate::SoundApp) {
        for _ in 0..500 {
            app.watch_default();
            if app.input_wait.is_some() || app.default_watch.watched.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn app_on_pinned_default_input(defaults: &Defaults) -> crate::SoundApp {
        let mut app = app(None);
        app.recorder.as_mut().unwrap().pinned_default = true;
        defaults.set(Some("Speakers"), Some(MIC));
        app.default_watch = defaults.watch();
        app
    }

    /// An input open on the system default that does not follow it by itself (Core Audio's
    /// default input) is reopened on the new default once the default moves.
    #[test]
    fn an_input_pinned_to_the_system_default_follows_it() {
        let defaults = Defaults::default();
        let mut app = app_on_pinned_default_input(&defaults);
        app.watch_default();
        assert!(app.input_wait.is_none(), "the default did not move");
        defaults.set(Some("Speakers"), Some(WEBCAM));
        follow(&mut app);
        assert!(app.input_wait.is_some(), "followed");
        app.input_listed = |_| true;
        app.open_input = opens_the_webcam;
        look(&mut app);
        assert_eq!(app.recorder.as_ref().map(|r| r.device_name.as_str()), Some(WEBCAM));
        assert!(app.ui.status.contains(WEBCAM), "{}", app.ui.status);
    }

    /// A working input closed to follow the default that then fails to
    /// open on it is not left closed: it is tried again until it opens.
    #[test]
    fn a_followed_default_input_that_fails_to_open_is_tried_again() {
        let defaults = Defaults::default();
        let mut app = app_on_pinned_default_input(&defaults);
        defaults.set(Some("Speakers"), Some(WEBCAM));
        follow(&mut app);
        app.input_listed = |_| true;
        app.open_input = opens_nothing;
        look(&mut app);
        assert!(app.recorder.is_none());
        assert!(app.input_wait.as_ref().is_some_and(|w| w.tries > 0), "tried again later");
        assert!(lost_input(&app).is_some());
        app.open_input = opens_the_webcam;
        look(&mut app);
        assert!(app.recorder.is_some() && app.input_wait.is_none());
    }

    /// A device chosen by name is the user's: the system default moving does not move it, and
    /// nothing moves while the transport runs.
    #[test]
    fn only_a_default_choice_is_followed_and_only_while_stopped() {
        let defaults = Defaults::default();
        let mut app = app_on_pinned_default_input(&defaults);
        app.ui.audio.input = Some(MIC.into());
        defaults.set(Some("Speakers"), Some(WEBCAM));
        follow(&mut app);
        assert!(app.input_wait.is_none() && app.recorder.is_some(), "chosen by name: kept");
        app.ui.audio.input = None;
        app.engine.transport.playing = true;
        follow(&mut app);
        assert!(app.input_wait.is_none() && app.recorder.is_some(), "not while playing");
    }
}
