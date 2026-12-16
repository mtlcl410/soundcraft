//! Audio dropouts during a record pass: counted, said on the status line and in `audio.health`,
//! marked on the timeline when the take is placed, and, when the user asked not to ignore errors,
//! a reason to stop.

use super::SoundApp;
use soundcraft_playback::AudioHealth;
use soundcraft_time::Samples;

pub(crate) use soundcraft_engine::io::STOP_ON_DROPOUT;

/// The most dropout positions one pass keeps (and marks on the timeline); the count goes on.
pub(crate) const MAX_MARKS: usize = 32;

/// Dropouts closer than this (seconds) to the last one kept share its position: a stretch of
/// overload is one place on the timeline, not a mark per screen refresh.
pub(crate) const MARK_GAP_SECONDS: u32 = 1;

/// The most positions the status line names.
const SHOWN: usize = 5;

/// Dropouts counted from the device's running totals.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Dropouts {
    /// The device total last read; `None` before the first reading.
    seen: Option<u64>,
    /// Dropouts in the current (or last) record pass.
    pub(crate) count: u64,
    /// Where they were heard, up to [`MAX_MARKS`].
    pub(crate) at: Vec<Samples>,
}

impl Dropouts {
    /// Start a pass: count from the device's `total` on.
    pub(crate) fn begin(&mut self, total: u64) {
        *self = Dropouts { seen: Some(total), ..Dropouts::default() };
    }

    /// Follow the device's `total` without counting (no pass running). The last pass's count stays.
    pub(crate) fn follow(&mut self, total: u64) {
        self.seen = Some(total);
    }

    /// Read the device's `total` at position `at`: the new dropouts since the last reading. A
    /// total that went back (the health counters were reset) counts on from there. A position
    /// within `gap` samples after the last one kept is not kept again.
    pub(crate) fn observe(&mut self, total: u64, at: Samples, gap: Samples) -> u64 {
        let new = total.saturating_sub(self.seen.unwrap_or(total));
        self.seen = Some(total);
        if new > 0 {
            self.count = self.count.saturating_add(new);
            let near = self.at.last().is_some_and(|last| (at - last).abs() < gap);
            if self.at.len() < MAX_MARKS && !near {
                self.at.push(at);
            }
        }
        new
    }
}

/// The device's dropouts so far: the output's reported underruns or its callbacks that overran
/// their buffer, whichever is more (one overload can be reported both ways), plus the input's
/// reported overruns.
pub(crate) fn device_total(output: AudioHealth, input_xruns: u64) -> u64 {
    output.xruns.max(output.late_callbacks).saturating_add(input_xruns)
}

/// `at` (samples at `rate`) as minutes:seconds.milliseconds, for the status line.
pub(crate) fn clock(at: Samples, rate: u32) -> String {
    let ms = i128::from(at.max(0)) * 1000 / i128::from(rate.max(1));
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

impl SoundApp {
    fn dropout_total(&self) -> Option<u64> {
        let player = self.player.as_ref().filter(|p| !p.silent)?;
        Some(device_total(player.health(), self.recorder.as_ref().map_or(0, soundcraft_playback::record::Recorder::xruns)))
    }

    /// Start counting the dropouts of a record pass.
    pub(super) fn begin_dropouts(&mut self) {
        let total = self.dropout_total().unwrap_or(0);
        self.dropouts.begin(total);
    }

    /// Each frame: count new dropouts while recording and say so; with "Ignore errors during
    /// playback/record" off, stop playback or recording at the first one.
    pub(super) fn watch_dropouts(&mut self) {
        let Some(total) = self.dropout_total() else { return };
        let recording = self.engine.transport.recording;
        let stop = self.engine.session().edit.flag(STOP_ON_DROPOUT);
        if !recording && !(stop && self.is_playing()) {
            self.dropouts.follow(total);
            return;
        }
        let at = self.position();
        let before = self.dropouts.clone();
        let gap = Samples::from(self.engine.session().sample_rate.hz() * MARK_GAP_SECONDS);
        let new = self.dropouts.observe(total, at, gap);
        if new == 0 {
            return;
        }
        if !recording {
            // Playback only: not a take's dropout.
            self.dropouts = before;
            self.dropouts.follow(total);
        }
        let rate = self.engine.session().sample_rate.hz();
        let when = clock(at, rate);
        if stop {
            let placed = self.stop_play();
            let then =
                crate::localization::text("Use a larger buffer size, or turn on Ignore errors during playback/record in Setup › Playback Engine.");
            // `None`: a punch's tail still takes in, and the take is placed after it.
            self.ui.status = if recording && placed != Some(0) {
                crate::localized_format!(
                    "Recording stopped: the audio dropped out at {when}. The take is kept up to there. {then}",
                    when = when,
                    then = then
                )
            } else if recording {
                // The input brought nothing before the stop: there is no take to keep.
                crate::localized_format!(
                    "Recording stopped: the audio dropped out at {when}, before any input was recorded. {then}",
                    when = when,
                    then = then
                )
            } else {
                crate::localized_format!("Playback stopped: the audio dropped out at {when}. {then}", when = when, then = then)
            };
        } else {
            let count = self.dropouts.count;
            self.ui.status =
                crate::localized_format!("Audio dropout while recording at {when} ({count} in this take so far).", when = when, count = count);
        }
    }

    /// What the status line adds after a take with dropouts.
    pub(super) fn dropout_note(&self) -> Option<String> {
        let d = &self.dropouts;
        (d.count > 0).then(|| {
            let rate = self.engine.session().sample_rate.hz();
            let mut at = d.at.iter().take(SHOWN).map(|a| clock(*a, rate)).collect::<Vec<_>>().join(", ");
            if d.at.len() > SHOWN {
                at = crate::localized_format!("{at} and {more} more places", at = at, more = d.at.len() - SHOWN);
            }
            crate::localized_format!("{count} audio dropout(s) during the take, at {at}; marked on the timeline", count = d.count, at = at)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_counts_only_its_own_dropouts_and_where_they_were() {
        let mut d = Dropouts::default();
        d.follow(5);
        d.begin(5);
        assert_eq!(d.observe(5, 100, 1), 0);
        assert_eq!(d.observe(7, 48_000, 1), 2);
        assert_eq!(d.observe(7, 50_000, 1), 0);
        assert_eq!(d.observe(8, 96_000, 1), 1);
        assert_eq!((d.count, d.at.clone()), (3, vec![48_000, 96_000]));
        // The health counters reset meanwhile: counted on from there, nothing lost or invented.
        assert_eq!(d.observe(0, 100_000, 1), 0);
        assert_eq!(d.observe(1, 120_000, 1), 1);
        assert_eq!(d.count, 4);
        // After the pass the count stays for the report while the totals are followed.
        d.follow(9);
        assert_eq!(d.count, 4);
        d.begin(9);
        assert_eq!((d.count, d.at.len()), (0, 0));
    }

    #[test]
    fn positions_are_kept_up_to_the_limit_and_the_count_goes_on() {
        let mut d = Dropouts::default();
        d.begin(0);
        for n in 1..=40u64 {
            d.observe(n, n as Samples, 1);
        }
        assert_eq!((d.count, d.at.len()), (40, MAX_MARKS));
    }

    #[test]
    fn a_stretch_of_overload_is_one_place_on_the_timeline() {
        let mut d = Dropouts::default();
        d.begin(0);
        for (n, at) in [0, 800, 1_600, 47_000, 48_100, 60_000, 200_000].into_iter().enumerate() {
            d.observe(n as u64 + 1, at, 48_000);
        }
        assert_eq!((d.count, d.at.clone()), (7, vec![0, 48_100, 200_000]));
    }

    #[test]
    fn one_overload_reported_both_ways_is_one_dropout() {
        let h = |xruns, late_callbacks| AudioHealth { callbacks: 100, xruns, late_callbacks, worst_load: 1.2 };
        assert_eq!(device_total(h(1, 1), 0), 1);
        assert_eq!(device_total(h(0, 2), 0), 2);
        assert_eq!(device_total(h(3, 1), 2), 5);
    }

    #[test]
    fn the_clock_reads_minutes_seconds_and_milliseconds() {
        assert_eq!(clock(0, 48_000), "0:00.000");
        assert_eq!(clock(48_000 * 75 + 24, 48_000), "1:15.000");
        assert_eq!(clock(48_000 * 12 + 16_656, 48_000), "0:12.347");
        assert_eq!(clock(-5, 48_000), "0:00.000");
    }
}
