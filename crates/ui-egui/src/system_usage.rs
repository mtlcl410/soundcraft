//! Memory and disk figures for Window › System Usage and `ui.system_usage`.

use soundcraft_model::Session;

/// What the session's audio holds in memory and how playback from disk keeps up.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Usage {
    /// The whole process's resident memory in bytes, where the system says.
    pub process_bytes: Option<u64>,
    /// Decoded audio of the session's sources held in memory (sources not played from disk). Audio
    /// that only the undo history still holds, such as a removed file's, counts in `process_bytes`.
    pub audio_bytes: u64,
    /// What the files played from disk hold in memory now: their read-ahead caches and overviews.
    pub disk_cache_bytes: u64,
    /// Sources played from disk.
    pub streamed_files: usize,
    /// Samples the audio thread wanted from disk before they were read (each played as silence).
    pub late_samples: u64,
    /// Failed reads of files played from disk: read-ahead for playback and reads for exports.
    pub failed_reads: u64,
}

/// The figures for `session` now. `misses_before` is what [`soundcraft_mix::registry_misses`]
/// read when the session opened: the late samples are this session's. Takes the streams' cache
/// locks, so call it from the UI thread.
pub fn usage(session: &Session, misses_before: u64) -> Usage {
    usage_with(session, process_memory(), soundcraft_mix::registry_misses().saturating_sub(misses_before))
}

/// [`usage`] with the resident memory and the registry's misses since the session opened given.
/// Two sources of one file share its audio (the loader hands both the same), which is in memory,
/// cached and read once: each audio counts once.
fn usage_with(session: &Session, process_bytes: Option<u64>, registry_misses: u64) -> Usage {
    let mut u = Usage { process_bytes, late_samples: registry_misses, ..Usage::default() };
    let mut seen = std::collections::HashSet::new();
    for id in session.pool.ids() {
        let Some(audio) = session.pool.get(id) else { continue };
        if !seen.insert(std::sync::Arc::as_ptr(audio)) {
            continue;
        }
        match soundcraft_mix::streamed(audio) {
            Some(st) => {
                u.streamed_files += 1;
                u.disk_cache_bytes = u.disk_cache_bytes.saturating_add((st.cached_bytes() + st.overview_bytes()) as u64);
                u.late_samples = u.late_samples.saturating_add(st.misses());
                u.failed_reads = u.failed_reads.saturating_add(st.read_failures()).saturating_add(st.background_failures());
            }
            None => {
                let samples: usize = audio.buffer.channels.iter().map(Vec::capacity).sum();
                u.audio_bytes = u.audio_bytes.saturating_add((samples * size_of::<f32>()) as u64);
            }
        }
    }
    u
}

/// Bytes as mebibytes, for the window.
pub fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
}

/// The process's resident memory (working set) in bytes, as last sampled; `None` where the system
/// does not say, before the first sample and after a failed one. The first call starts a
/// background thread that asks the system at once and then every two seconds, so no call waits
/// for the system (this crate keeps to safe code, so it reads what the system's own tools print
/// rather than calling the system directly). Nobody asking for [`IDLE`] (the window closed, no
/// `ui.system_usage` call) pauses it and clears the figure to "not reported", so a later call
/// never gets one that old; the next call wakes it, and it samples at once.
pub fn process_memory() -> Option<u64> {
    use std::sync::atomic::Ordering;
    static SAMPLER: std::sync::OnceLock<Option<(std::sync::Arc<Demand>, std::thread::Thread)>> = std::sync::OnceLock::new();
    let sampler = SAMPLER.get_or_init(|| {
        let demand = std::sync::Arc::new(Demand::default());
        let d = std::sync::Arc::clone(&demand);
        let handle = std::thread::Builder::new()
            .name("memory usage".into())
            .spawn(move || {
                run_sampler(&d, PERIOD, IDLE, || store_sample(&PROCESS_BYTES, sample_process_memory()), || store_sample(&PROCESS_BYTES, None));
            })
            .ok()?;
        Some((demand, handle.thread().clone()))
    });
    if let Some((demand, thread)) = sampler {
        demand.ask(thread);
    }
    Some(PROCESS_BYTES.load(Ordering::Relaxed)).filter(|b| *b > 0)
}

/// How often the sampling thread asks the system while someone reads the figure.
const PERIOD: std::time::Duration = std::time::Duration::from_secs(2);
/// How long the sampling thread goes on without anyone asking before it pauses.
const IDLE: std::time::Duration = std::time::Duration::from_secs(6);

/// When the figure was last asked for, for the sampling thread.
struct Demand {
    start: web_time::Instant,
    /// Milliseconds from `start` to the last ask.
    last: std::sync::atomic::AtomicU64,
    /// The sampling thread is paused (or about to park): the next ask wakes it.
    paused: std::sync::atomic::AtomicBool,
}

impl Default for Demand {
    fn default() -> Self {
        Self { start: web_time::Instant::now(), last: std::sync::atomic::AtomicU64::new(0), paused: std::sync::atomic::AtomicBool::new(false) }
    }
}

impl Demand {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Someone reads the figure: wake the sampling thread if it paused. An ask while it runs
    /// does not wake it, so it keeps to its period however often the figure is read (each UI
    /// frame while the window is open).
    fn ask(&self, sampler: &std::thread::Thread) {
        use std::sync::atomic::Ordering::SeqCst;
        self.last.store(self.now_ms(), SeqCst);
        if self.paused.swap(false, SeqCst) {
            sampler.unpark();
        }
    }

    /// Whether nobody asked for `idle` or longer.
    fn idle(&self, idle: std::time::Duration) -> bool {
        let since = self.now_ms().saturating_sub(self.last.load(std::sync::atomic::Ordering::SeqCst));
        u128::from(since) >= idle.as_millis()
    }
}

/// The sampling thread's loop: `sample` every `period` while someone asks; once nobody did for
/// `idle`, `pause` and park until [`Demand::ask`] unparks it. The pause is marked before the idle
/// check is made again: an ask before that mark is seen by the check, an ask after it unparks
/// (the token makes the park return at once).
fn run_sampler(demand: &Demand, period: std::time::Duration, idle: std::time::Duration, mut sample: impl FnMut(), mut pause: impl FnMut()) {
    use std::sync::atomic::Ordering::SeqCst;
    loop {
        if demand.idle(idle) {
            demand.paused.store(true, SeqCst);
            if demand.idle(idle) {
                pause();
                while demand.paused.load(SeqCst) {
                    std::thread::park();
                }
            } else {
                demand.paused.store(false, SeqCst);
            }
            continue;
        }
        sample();
        // A stray unpark (from the pause check above) does not shorten the period.
        let until = web_time::Instant::now() + period;
        loop {
            let left = until.saturating_duration_since(web_time::Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::park_timeout(left);
        }
    }
}

/// The last sampled resident memory in bytes; 0 means not reported.
static PROCESS_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Keeps `sample` as the figure; a failed sample (`None`) clears it to "not reported".
fn store_sample(bytes: &std::sync::atomic::AtomicU64, sample: Option<u64>) {
    bytes.store(sample.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
}

/// Linux: `VmRSS` in `/proc/self/status` (kB).
#[cfg(any(target_os = "linux", target_os = "android"))]
fn sample_process_memory() -> Option<u64> {
    parse_vm_rss(&std::fs::read_to_string("/proc/self/status").ok()?)
}

/// macOS and the BSDs: `ps -o rss=` for this process (KiB).
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn sample_process_memory() -> Option<u64> {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok().map(|kib| kib * 1024)
}

/// Windows: the "Mem Usage" column of `tasklist` for this process (K), without a console window.
#[cfg(windows)]
fn sample_process_memory() -> Option<u64> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {}", std::process::id()), "/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    parse_tasklist_kib(&String::from_utf8_lossy(&out.stdout)).map(|kib| kib * 1024)
}

#[cfg(not(any(unix, windows)))]
fn sample_process_memory() -> Option<u64> {
    None
}

/// `VmRSS:   123456 kB` from a `/proc/<pid>/status` text, in bytes.
#[cfg_attr(not(any(target_os = "linux", target_os = "android", test)), allow(dead_code))]
fn parse_vm_rss(status: &str) -> Option<u64> {
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb * 1024)
}

/// The last field of a `tasklist /FO CSV /NH` line, `"123,456 K"`, in KiB (any digit grouping).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn parse_tasklist_kib(csv: &str) -> Option<u64> {
    let last = csv.lines().find(|l| !l.trim().is_empty())?.rsplit("\",\"").next()?;
    let digits: String = last.chars().filter(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use soundcraft_model::{SourceAudio, SourceId};
    use std::sync::Arc;

    #[test]
    fn decoded_audio_counts_as_audio_in_memory() {
        let mut s = Session::default();
        assert_eq!(usage(&s, 0).audio_bytes, 0);
        let buffer = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.0; 48_000], vec![0.0; 48_000]] };
        s.pool.insert(SourceId(1), Arc::new(SourceAudio::new(buffer)));
        let u = usage(&s, 0);
        assert!(u.audio_bytes >= 2 * 48_000 * 4, "{u:?}");
        assert_eq!((u.streamed_files, u.disk_cache_bytes, u.failed_reads), (0, 0, 0));
    }

    /// Two sources of one file share its audio: it is in memory once, and counted once.
    #[test]
    fn audio_shared_by_two_sources_counts_once() {
        let mut s = Session::default();
        let buffer = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.0; 48_000]] };
        let audio = Arc::new(SourceAudio::new(buffer));
        s.pool.insert(SourceId(1), Arc::clone(&audio));
        let one = usage(&s, 0).audio_bytes;
        s.pool.insert(SourceId(2), audio);
        assert_eq!(usage(&s, 0).audio_bytes, one);
    }

    /// The late samples the stream registry counted before the session opened are another
    /// session's: they do not show, and the next ones do.
    #[test]
    fn late_samples_count_from_when_the_session_opened() {
        let s = Session::default();
        assert_eq!(usage_with(&s, None, 0).late_samples, 0);
        assert_eq!(usage_with(&s, None, 12).late_samples, 12);
        assert_eq!(usage(&s, u64::MAX).late_samples, 0, "never below none");
    }

    /// The app takes the registry's count as each session opens.
    #[test]
    fn a_new_session_starts_the_late_samples_afresh() {
        let mut app = crate::SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.usage_misses_before = u64::MAX;
        app.run("session.new", serde_json::json!({"name": "Fresh", "sample_rate": 48_000})).unwrap();
        assert!(app.usage_misses_before <= soundcraft_mix::registry_misses());
    }

    /// Read every frame (the window open during playback), the sampler still keeps to its period:
    /// an ask wakes it only from its pause. Paused, it clears the figure.
    #[test]
    fn frequent_asks_keep_the_sampler_to_its_period() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::time::Duration;
        let demand = Arc::new(Demand::default());
        let (count, paused) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (d, c, p) = (Arc::clone(&demand), Arc::clone(&count), Arc::clone(&paused));
        let handle = std::thread::spawn(move || {
            run_sampler(
                &d,
                Duration::from_millis(100),
                Duration::from_millis(300),
                || {
                    c.fetch_add(1, SeqCst);
                },
                || {
                    p.fetch_add(1, SeqCst);
                },
            );
        });
        let sampler = handle.thread().clone();
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(1_000) {
            demand.ask(&sampler);
            std::thread::sleep(Duration::from_millis(1));
        }
        let n = count.load(SeqCst);
        assert!((2..=14).contains(&n), "about one sample per 100 ms over 1 s, not one per ask: {n}");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while paused.load(SeqCst) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(paused.load(SeqCst), 1, "nobody asks any more: it pauses, once");
    }

    /// The sampler samples while it is asked, pauses once nobody asked for the idle time, and
    /// samples again at once on the next ask.
    #[test]
    fn the_sampler_pauses_when_nobody_asks() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::time::Duration;
        let demand = Arc::new(Demand::default());
        let count = Arc::new(AtomicUsize::new(0));
        let (d, c) = (Arc::clone(&demand), Arc::clone(&count));
        let handle = std::thread::spawn(move || {
            run_sampler(
                &d,
                Duration::from_millis(10),
                Duration::from_millis(300),
                || {
                    c.fetch_add(1, SeqCst);
                },
                || {},
            );
        });
        let sampler = handle.thread().clone();
        demand.ask(&sampler);
        std::thread::sleep(Duration::from_millis(1_000));
        let paused = count.load(SeqCst);
        assert!(paused >= 1, "it sampled while asked: {paused}");
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(count.load(SeqCst), paused, "nobody asked: no more samples");
        demand.ask(&sampler);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while count.load(SeqCst) == paused && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(count.load(SeqCst) > paused, "the next ask wakes it");
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    #[test]
    fn the_process_memory_is_read() {
        let bytes = sample_process_memory().expect("the system reports this process's memory");
        assert!(bytes > 1_048_576, "at least a mebibyte: {bytes}");
        // The first call only starts the sampling thread; its first sample follows at once.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while process_memory().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(process_memory().is_some_and(|b| b > 1_048_576));
    }

    #[test]
    fn a_failed_sample_clears_the_last_figure() {
        let bytes = std::sync::atomic::AtomicU64::new(0);
        store_sample(&bytes, Some(4_096));
        assert_eq!(bytes.load(std::sync::atomic::Ordering::Relaxed), 4_096);
        store_sample(&bytes, None);
        assert_eq!(bytes.load(std::sync::atomic::Ordering::Relaxed), 0, "not reported, not the old figure");
    }

    #[test]
    fn the_system_tools_output_is_read() {
        assert_eq!(parse_vm_rss("Name:\tsoundcraft\nVmRSS:\t  204800 kB\nVmSwap:\t0 kB\n"), Some(204_800 * 1024));
        assert_eq!(parse_tasklist_kib("\"soundcraft.exe\",\"4242\",\"Console\",\"1\",\"312,448 K\"\r\n"), Some(312_448));
        assert_eq!(parse_tasklist_kib("\"soundcraft.exe\",\"4242\",\"Console\",\"1\",\"312.448 K\""), Some(312_448));
        assert_eq!(parse_tasklist_kib("INFO: No tasks are running which match the specified criteria."), None);
    }

    /// A file played from disk counts in the disk figures, not as decoded audio.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_file_played_from_disk_counts_as_disk_cache() {
        let dir = std::env::temp_dir().join(format!("soundcraft-usage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("long.wav");
        let frames = 4 * soundcraft_mix::STREAM_BLOCK;
        let mut bytes = craft_audio::wav_float_header(48_000, 1, frames as u64).unwrap();
        bytes.extend((0..frames).flat_map(|i| ((i % 100) as f32 / 100.0).to_le_bytes()));
        std::fs::write(&path, bytes).unwrap();
        let mut s = Session::default();
        let audio = soundcraft_mix::open_streamed(&path, 48_000, 0).unwrap().expect("streamed");
        s.pool.insert(SourceId(1), audio);
        let u = usage(&s, 0);
        assert_eq!(u.streamed_files, 1);
        assert_eq!(u.audio_bytes, 0, "nothing decoded in memory: {u:?}");
        assert!(u.disk_cache_bytes > 0, "its overview at least: {u:?}");
        // A second source of the same file plays the same stream: nothing more is counted.
        s.pool.insert(SourceId(2), Arc::clone(s.pool.get(SourceId(1)).unwrap()));
        let shared = usage(&s, 0);
        assert_eq!((shared.streamed_files, shared.disk_cache_bytes), (1, u.disk_cache_bytes), "{shared:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
