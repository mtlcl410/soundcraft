//! TEST BUILD ONLY (wintest/1963-diag): a per-pass diagnostic of an exclusive stream, on when
//! `SC_WASAPI_DIAG=1`. The stream thread writes one [`Record`] per pass into a log allocated
//! before the stream starts ([`DiagLog`]: fixed slots of atomics, append-only, no allocation and
//! no lock on the stream thread); a separate printer thread reads the new records and logs them.
//! Every pass for the first [`DENSE_S`] seconds, then one pass per second, plus every wait that
//! timed out.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Every pass is recorded for this long after the first one.
pub const DENSE_S: u64 = 2;
/// The slots a log holds; recording stops when they are full (the dense part at 32 frames and
/// 48 kHz is 3000 passes).
pub const CAPACITY: usize = 16_384;
const FIELDS: usize = 10;

/// The environment variable that turns the diagnostic on.
pub const ENV: &str = "SC_WASAPI_DIAG";

/// Whether the diagnostic is on (`SC_WASAPI_DIAG=1`).
pub fn enabled() -> bool {
    std::env::var(ENV).is_ok_and(|v| v.trim() == "1")
}

/// How a pass's wait for the device event ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    Signaled,
    Timeout,
    Other(u32),
}

impl Wait {
    fn code(self) -> u64 {
        match self {
            Wait::Signaled => 0,
            Wait::Timeout => 1,
            Wait::Other(c) => 2 + u64::from(c),
        }
    }

    fn from_code(c: u64) -> Wait {
        match c {
            0 => Wait::Signaled,
            1 => Wait::Timeout,
            c => Wait::Other(u32::try_from(c - 2).unwrap_or(u32::MAX)),
        }
    }
}

/// One pass of the stream thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    /// The pass number (every wake, timeouts included).
    pub pass: u64,
    /// QPC when the wait returned, 100 ns.
    pub t_100ns: u64,
    pub wait: Wait,
    /// Waits that timed out so far.
    pub timeouts: u64,
    /// `GetCurrentPadding` after the pass (`None`: the call failed).
    pub padding: Option<u32>,
    /// `IAudioClock::GetPosition`: the position in the clock's units, and its QPC (100 ns).
    /// `None`: the call failed.
    pub position: Option<(u64, u64)>,
    /// Frames written (render) or read (capture) so far.
    pub frames: u64,
    /// Passes skipped for a `GetBuffer` with no packet so far.
    pub skipped: u64,
}

impl Record {
    fn to_fields(self) -> [u64; FIELDS] {
        let (pos, qpc) = self.position.unwrap_or((u64::MAX, u64::MAX));
        [
            self.pass,
            self.t_100ns,
            self.wait.code(),
            self.timeouts,
            self.padding.map_or(u64::MAX, u64::from),
            pos,
            qpc,
            self.frames,
            self.skipped,
            u64::from(self.position.is_some()),
        ]
    }

    fn from_fields(f: [u64; FIELDS]) -> Record {
        Record {
            pass: f[0],
            t_100ns: f[1],
            wait: Wait::from_code(f[2]),
            timeouts: f[3],
            padding: (f[4] != u64::MAX).then(|| u32::try_from(f[4]).unwrap_or(u32::MAX)),
            position: (f[9] == 1).then_some((f[5], f[6])),
            frames: f[7],
            skipped: f[8],
        }
    }
}

/// An append-only log of records, allocated up front. One writer (the stream thread), one reader.
pub struct DiagLog {
    slots: Box<[[AtomicU64; FIELDS]]>,
    len: AtomicUsize,
    /// Records the writer dropped because the log was full.
    dropped: AtomicU64,
}

impl Default for DiagLog {
    fn default() -> Self {
        DiagLog::with_capacity(CAPACITY)
    }
}

impl DiagLog {
    pub fn with_capacity(n: usize) -> DiagLog {
        DiagLog { slots: (0..n).map(|_| std::array::from_fn(|_| AtomicU64::new(0))).collect(), len: AtomicUsize::new(0), dropped: AtomicU64::new(0) }
    }

    /// Append `r` (the writer only). No allocation, no lock.
    pub fn push(&self, r: &Record) {
        let i = self.len.load(Ordering::Relaxed);
        let Some(slot) = self.slots.get(i) else {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        for (cell, v) in slot.iter().zip(r.to_fields()) {
            cell.store(v, Ordering::Relaxed);
        }
        self.len.store(i + 1, Ordering::Release);
    }

    /// The records from `from` on that the writer has published, and the next index to read.
    pub fn read_from(&self, from: usize) -> (Vec<Record>, usize) {
        let n = self.len.load(Ordering::Acquire);
        let out = self
            .slots
            .get(from.min(n)..n)
            .unwrap_or_default()
            .iter()
            .map(|s| Record::from_fields(std::array::from_fn(|k| s[k].load(Ordering::Relaxed))))
            .collect();
        (out, n.max(from))
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Which passes the stream thread records: every pass for the first [`DENSE_S`] s after `t0`, then
/// the first pass of each new second, and every pass whose wait did not signal.
#[derive(Debug, Default)]
pub struct Sampler {
    t0: Option<u64>,
    last_second: u64,
}

impl Sampler {
    pub fn wants(&mut self, t_100ns: u64, wait: Wait) -> bool {
        let t0 = *self.t0.get_or_insert(t_100ns);
        let second = t_100ns.saturating_sub(t0) / 10_000_000;
        if wait != Wait::Signaled || second < DENSE_S {
            self.last_second = second;
            return true;
        }
        if second > self.last_second {
            self.last_second = second;
            return true;
        }
        false
    }
}

/// Formats records as lines, with the device position in frames and the deltas since the
/// previous record.
#[derive(Debug)]
pub struct Printer {
    pub label: String,
    pub rate: u32,
    /// `IAudioClock::GetFrequency` (position units per second); 0 when unknown.
    pub clock_hz: u64,
    t0: Option<u64>,
    prev: Option<Record>,
}

impl Printer {
    pub fn new(label: String, rate: u32, clock_hz: u64) -> Printer {
        Printer { label, rate, clock_hz, t0: None, prev: None }
    }

    /// The clock position as frames at the stream's rate.
    pub fn position_frames(&self, pos: u64) -> Option<u64> {
        (self.clock_hz > 0).then(|| u64::try_from(u128::from(pos) * u128::from(self.rate) / u128::from(self.clock_hz)).unwrap_or(u64::MAX))
    }

    pub fn line(&mut self, r: &Record) -> String {
        let t0 = *self.t0.get_or_insert(r.t_100ns);
        let ms = |t: u64| t.wrapping_sub(t0) as i64 as f64 / 10_000.0;
        let wait = match r.wait {
            Wait::Signaled => "ok".to_string(),
            Wait::Timeout => "TIMEOUT".to_string(),
            Wait::Other(c) => format!("0x{c:08X}"),
        };
        let pad = r.padding.map_or_else(|| "ERR".to_string(), |p| p.to_string());
        let pos = match r.position {
            Some((p, q)) => {
                let frames = self.position_frames(p).map_or_else(|| "?".to_string(), |f| f.to_string());
                format!("pos={p} ({frames} fr) posqpc={:+.3}ms", ms(q))
            }
            None => "pos=ERR".to_string(),
        };
        let delta = match (self.prev, r.position) {
            (Some(prev), Some((p, _))) => {
                let dpos = prev.position.and_then(|(pp, _)| Some(self.position_frames(p)? as i64 - self.position_frames(pp)? as i64));
                let dt = r.t_100ns.saturating_sub(prev.t_100ns) as f64 / 10_000.0;
                format!(
                    " | d_frames={} d_pos={} dt={dt:.3}ms",
                    r.frames as i64 - prev.frames as i64,
                    dpos.map_or_else(|| "?".to_string(), |d| d.to_string())
                )
            }
            _ => String::new(),
        };
        self.prev = Some(*r);
        format!(
            "wasapi diag {}: pass={} t={:+.3}ms wait={wait} timeouts={} padding={pad} frames={} {pos} skipped={}{delta}",
            self.label,
            r.pass,
            ms(r.t_100ns),
            r.timeouts,
            r.frames,
            r.skipped
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(pass: u64, t: u64) -> Record {
        Record {
            pass,
            t_100ns: t,
            wait: Wait::Signaled,
            timeouts: 0,
            padding: Some(144),
            position: Some((pass * 1152, t)),
            frames: pass * 144,
            skipped: 0,
        }
    }

    #[test]
    fn records_round_trip_and_stop_at_capacity() {
        let log = DiagLog::with_capacity(3);
        let mut odd = rec(1, 10);
        (odd.padding, odd.position, odd.wait) = (None, None, Wait::Other(0x80));
        log.push(&odd);
        log.push(&rec(2, 20));
        let (got, next) = log.read_from(0);
        assert_eq!(got, [odd, rec(2, 20)]);
        assert_eq!(next, 2);
        log.push(&rec(3, 30));
        log.push(&rec(4, 40));
        let (got, next) = log.read_from(next);
        assert_eq!(got, [rec(3, 30)]);
        assert_eq!((next, log.dropped()), (3, 1));
    }

    #[test]
    fn dense_for_two_seconds_then_once_a_second() {
        let mut s = Sampler::default();
        let step = 30_000; // 3 ms
        let kept = (0..2000u64).filter(|i| s.wants(i * step, Wait::Signaled)).count();
        // 2 s dense = 667 passes, then seconds 2, 3, 4, 5.
        assert_eq!(kept, 667 + 4);
        assert!(s.wants(2000 * step + 1, Wait::Timeout), "a timeout is always kept");
    }

    #[test]
    fn the_printer_turns_positions_into_frames() {
        // A clock in bytes per second (8 bytes per frame at 48 kHz).
        let mut p = Printer::new("render “x”".into(), 48_000, 384_000);
        let _ = p.line(&rec(0, 0));
        let l = p.line(&rec(1, 30_000));
        assert!(l.contains("pos=1152 (144 fr)"), "{l}");
        assert!(l.contains("d_frames=144 d_pos=144 dt=3.000ms"), "{l}");
    }
}
