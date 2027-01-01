//! Capture and playback positions in the shared ASIO callback sequence.
//!
//! CPAL's ASIO backend calls the streams on one driver in the order they were added, each with the
//! same hardware cycle: an input added after the output runs after it, and one opened first with
//! the output (`Recorder::open_first`) before it. Counting the cycle avoids rounding short buffers
//! to the driver's millisecond callback timestamps; endpoint timestamps still supply its latencies.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct OutputClock {
    pub(crate) cycle: AtomicU64,
    pub(crate) first_play: Stamp,
}

impl OutputClock {
    /// The output callback's count of the cycle it is called for: it counts each cycle as it comes.
    pub(crate) fn tick(&self) -> u64 {
        self.cycle.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
    }

    /// The cycle an input callback on the same driver is called for. An input that `runs_first`
    /// (opened before the output) is called before the output in each cycle, so the output has not
    /// counted that cycle yet: it is the one after the count. An input opened after the output
    /// reads the output's count of the same cycle.
    pub(crate) fn input_cycle(&self, runs_first: bool) -> u64 {
        self.cycle.load(Ordering::Relaxed).wrapping_add(u64::from(runs_first))
    }
}

#[derive(Default)]
pub(crate) struct Stamp {
    cycle: AtomicU64,
    latency_ns: AtomicU64,
    frames: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) cycle: u64,
    pub(crate) latency_ns: u64,
    pub(crate) frames: u64,
}

impl Stamp {
    pub(crate) fn clear(&self) {
        self.cycle.store(0, Ordering::Release);
    }

    pub(crate) fn write(&self, cycle: u64, latency: Duration, frames: usize) {
        self.latency_ns.store(latency.as_nanos() as u64, Ordering::Relaxed);
        self.frames.store(frames as u64, Ordering::Relaxed);
        self.cycle.store(cycle, Ordering::Release);
    }

    pub(crate) fn read(&self) -> Option<Block> {
        let cycle = self.cycle.load(Ordering::Acquire);
        (cycle != 0).then(|| Block { cycle, latency_ns: self.latency_ns.load(Ordering::Relaxed), frames: self.frames.load(Ordering::Relaxed) })
    }
}

/// Number of samples by which a raw take's first sample predates the audible play origin.
pub(crate) fn placement_offset(input: Block, output: Block, rate: u32) -> Option<i64> {
    if input.frames == 0 || input.frames != output.frames || rate == 0 {
        return None;
    }
    let phase = (i128::from(output.cycle) - i128::from(input.cycle)) * i128::from(input.frames);
    let latency_ns = i128::from(input.latency_ns) + i128::from(output.latency_ns);
    let latency = (latency_ns * i128::from(rate) + 500_000_000) / 1_000_000_000;
    let offset = i64::try_from(phase + latency).ok()?;
    // Reject discontinuous or stale pairs instead of shifting a take an implausible amount.
    (offset.unsigned_abs() <= u64::from(rate) / 2).then_some(offset)
}

#[cfg(test)]
mod tests {
    use super::{Block, OutputClock, placement_offset};
    use std::time::Duration;

    /// One driver as cpal's ASIO host calls it: each cycle, the streams in the order they were
    /// added. The take is armed before cycle `armed` and playback starts in cycle `play`; the
    /// input stamps its first block, the output the first block it plays.
    fn offset_of_a_take(input_runs_first: bool, armed: u64, play: u64) -> (u64, u64, Option<i64>) {
        let clock = OutputClock::default();
        let first_block = super::Stamp::default();
        let (frames, input_latency, output_latency) = (256, Duration::from_micros(6_333), Duration::from_micros(15_167));
        let input = |cycle_of_driver: u64| {
            if cycle_of_driver >= armed && first_block.read().is_none() {
                first_block.write(clock.input_cycle(input_runs_first), input_latency, frames);
            }
        };
        let output = |cycle_of_driver: u64| {
            let cycle = clock.tick();
            assert_eq!(cycle, cycle_of_driver, "the output counts each cycle");
            if cycle_of_driver >= play && clock.first_play.read().is_none() {
                clock.first_play.write(cycle, output_latency, frames);
            }
        };
        for cycle_of_driver in 1..=play + 2 {
            if input_runs_first {
                input(cycle_of_driver);
                output(cycle_of_driver);
            } else {
                output(cycle_of_driver);
                input(cycle_of_driver);
            }
        }
        let (input, output) = (first_block.read().unwrap(), clock.first_play.read().unwrap());
        (input.cycle, output.cycle, placement_offset(input, output, 48_000))
    }

    /// An input opened first with the output is called before it in each cycle and reads the count
    /// of the cycle before: it stamps its first block one cycle later, with the cycle the output
    /// counts for it. A take from it is placed as one from an input opened after the output.
    #[test]
    fn an_input_called_before_the_output_stamps_the_cycle_it_is_called_for() {
        for (armed, play) in [(5, 7), (5, 5), (1, 3), (40, 41)] {
            let after = offset_of_a_take(false, armed, play);
            let first = offset_of_a_take(true, armed, play);
            assert_eq!(first, after, "armed in cycle {armed}, played from cycle {play}");
            assert_eq!(first.0, armed, "the input's first block is of the cycle it was captured in");
            assert_eq!(first.2, Some(((play - armed) * 256) as i64 + 1032), "cycles apart plus 6.333 + 15.167 ms at 48 kHz");
        }
        // Without the later stamp, the count the input reads is one cycle short: a take would
        // be placed one buffer early.
        let clock = OutputClock::default();
        clock.tick();
        assert_eq!((clock.input_cycle(false), clock.input_cycle(true)), (1, 2));
    }

    #[test]
    fn uses_the_signed_callback_difference_and_driver_latency() {
        let input = Block { cycle: 3103, latency_ns: 6_333_333, frames: 256 };
        let output = Block { cycle: 3104, latency_ns: 15_166_667, frames: 256 };
        assert_eq!(placement_offset(input, output, 48_000), Some(1288));
        assert_eq!(placement_offset(Block { cycle: 3104, ..input }, output, 48_000), Some(1032));
        assert_eq!(placement_offset(Block { cycle: 3105, ..input }, output, 48_000), Some(776));
        assert_eq!(placement_offset(input, Block { frames: 512, ..output }, 48_000), None);
        assert_eq!(placement_offset(input, Block { cycle: 4000, ..output }, 48_000), None);
    }
}
