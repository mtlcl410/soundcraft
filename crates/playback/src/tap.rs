//! TEST ONLY diagnostic tap: each output callback's peak and when it was called, plus counters of
//! the callback's silent paths and transport commands, read through `audio.health`.
//! Lock-free and allocation-free on the audio thread.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Entries kept between two reads (at 128-frame buffers and 48 kHz: about 11 s).
const CAPACITY: usize = 4096;

/// The moment `t_ms` counts from: the first use of the tap in this process (the first player).
fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// Milliseconds since [`epoch`].
pub fn now_ms() -> f64 {
    // `Instant::now` panics on wasm32-unknown-unknown, where no callback is timed either.
    if cfg!(target_arch = "wasm32") { 0.0 } else { epoch().elapsed().as_secs_f64() * 1000.0 }
}

/// Counters of the callback's paths, since the player opened (never reset).
#[derive(Default)]
pub(crate) struct Counters {
    pub(crate) silent_stopped: AtomicU64,
    pub(crate) end_reached: AtomicU64,
    pub(crate) cmd_play: AtomicU64,
    pub(crate) cmd_stop: AtomicU64,
    pub(crate) cmd_locate: AtomicU64,
    pub(crate) cmd_session: AtomicU64,
}

impl Counters {
    pub(crate) fn bump(c: &AtomicU64) {
        c.fetch_add(1, Ordering::Relaxed);
    }
}

/// A single-writer ring of (time in 10 µs units since the epoch << 32 | peak f32 bits).
pub(crate) struct Tap {
    slots: Box<[AtomicU64]>,
    /// Entries written so far (the writer's index).
    head: AtomicU64,
    /// Entries read so far (the reader's index).
    tail: AtomicU64,
    pub(crate) counters: Counters,
}

impl Default for Tap {
    fn default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let _ = epoch();
        Tap {
            slots: (0..CAPACITY).map(|_| AtomicU64::new(0)).collect(),
            head: AtomicU64::new(0),
            tail: AtomicU64::new(0),
            counters: Counters::default(),
        }
    }
}

/// What one read of the tap found.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct TapReading {
    /// Milliseconds since the tap epoch, when this read was made.
    pub now_ms: f64,
    /// Entries overwritten before they were read.
    pub dropped: u64,
    /// `(t_ms, peak)`: when an output callback was called and the largest |sample| it output.
    pub out_peaks: Vec<(f64, f32)>,
    pub silent_stopped: u64,
    pub end_reached: u64,
    pub cmd_play: u64,
    pub cmd_stop: u64,
    pub cmd_locate: u64,
    pub cmd_session: u64,
}

impl Tap {
    /// Note one output callback, called at `at`, whose largest |sample| was `peak`. Audio thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn push(&self, at: Instant, peak: f32) {
        let units = (at.saturating_duration_since(epoch()).as_micros() / 10).min(u128::from(u32::MAX)) as u64;
        let h = self.head.load(Ordering::Relaxed);
        if let Some(slot) = self.slots.get((h % CAPACITY as u64) as usize) {
            slot.store(units << 32 | u64::from(peak.to_bits()), Ordering::Relaxed);
        }
        self.head.store(h + 1, Ordering::Release);
    }

    /// The entries since the last read, oldest first, and the counters. UI thread.
    pub(crate) fn read(&self) -> TapReading {
        let now_ms = now_ms();
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Relaxed);
        let from = tail.max(head.saturating_sub(CAPACITY as u64));
        let out_peaks = (from..head)
            .filter_map(|i| self.slots.get((i % CAPACITY as u64) as usize))
            .map(|s| {
                let v = s.load(Ordering::Relaxed);
                ((v >> 32) as f64 / 100.0, f32::from_bits(v as u32))
            })
            .collect();
        self.tail.store(head, Ordering::Relaxed);
        let c = &self.counters;
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        TapReading {
            now_ms,
            dropped: from - tail,
            out_peaks,
            silent_stopped: get(&c.silent_stopped),
            end_reached: get(&c.end_reached),
            cmd_play: get(&c.cmd_play),
            cmd_stop: get(&c.cmd_stop),
            cmd_locate: get(&c.cmd_locate),
            cmd_session: get(&c.cmd_session),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_drains_and_counts_what_was_overwritten() {
        let tap = Tap::default();
        let t = Instant::now();
        tap.push(t, 0.5);
        tap.push(t, 0.25);
        let r = tap.read();
        assert_eq!((r.out_peaks.iter().map(|p| p.1).collect::<Vec<_>>(), r.dropped), (vec![0.5, 0.25], 0));
        assert!(tap.read().out_peaks.is_empty());
        for _ in 0..CAPACITY + 3 {
            tap.push(t, 1.0);
        }
        let r = tap.read();
        assert_eq!((r.out_peaks.len(), r.dropped), (CAPACITY, 3));
    }
}
