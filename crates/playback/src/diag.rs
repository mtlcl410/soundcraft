//! TEST-ONLY diagnostic (scratch branch, never a PR): histograms of the device callback sizes and
//! of the frame counts each mix render is called with. On only with `SOUNDCRAFT_DIAG_BLOCKS=1`
//! (read once, off the audio thread, when an output opens). Fixed-size atomic counters: nothing
//! allocates or locks on the audio thread.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Sizes 0..=MAX counted exactly; larger ones land in the last bucket.
const MAX: usize = 8192;
static ON: AtomicBool = AtomicBool::new(false);
/// Frames per cpal output callback (the device buffer as delivered).
static CALLBACK: [AtomicU64; MAX + 1] = [const { AtomicU64::new(0) }; MAX + 1];
/// Frames per `AudioState::fill` call (one cpal callback may be cut into 8192-frame chunks).
static FILL: [AtomicU64; MAX + 1] = [const { AtomicU64::new(0) }; MAX + 1];
/// Frames each `MixEngine::render` call was asked for.
static RENDER: [AtomicU64; MAX + 1] = [const { AtomicU64::new(0) }; MAX + 1];
/// Mix renders per `fill` call.
static RENDERS_PER_FILL: [AtomicU64; 65] = [const { AtomicU64::new(0) }; 65];

/// Read the env var (off the audio thread).
pub fn init() {
    ON.store(std::env::var_os("SOUNDCRAFT_DIAG_BLOCKS").is_some_and(|v| v == "1"), Ordering::Relaxed);
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

fn bump(h: &[AtomicU64], n: usize) {
    if on() {
        h[n.min(h.len() - 1)].fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn callback(n: usize) {
    bump(&CALLBACK, n);
}
pub(crate) fn fill(n: usize) {
    bump(&FILL, n);
}
pub(crate) fn render(n: usize) {
    bump(&RENDER, n);
}
pub(crate) fn renders_per_fill(n: usize) {
    bump(&RENDERS_PER_FILL, n);
}

fn read(h: &[AtomicU64], reset: bool) -> Vec<(usize, u64)> {
    h.iter()
        .enumerate()
        .map(|(i, a)| (i, if reset { a.swap(0, Ordering::Relaxed) } else { a.load(Ordering::Relaxed) }))
        .filter(|(_, c)| *c > 0)
        .collect()
}

/// The histograms as (size, count) lists with only the non-empty sizes: callback, fill, render,
/// renders per fill. `reset` zeroes them.
pub type Histograms = [Vec<(usize, u64)>; 4];
pub fn histograms(reset: bool) -> Option<Histograms> {
    on().then(|| [read(&CALLBACK, reset), read(&FILL, reset), read(&RENDER, reset), read(&RENDERS_PER_FILL, reset)])
}
