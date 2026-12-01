//! cpal-probe: drive one output and one input stream with cpal 0.18.2 alone (no SoundCraft
//! code) and record what the driver delivers.
//!
//! * Output: a one-sample pulse at -20 dBFS on every opened output channel at each output frame
//!   index that is a multiple of 48000 (frames counted as delivered to the output callback), zero
//!   elsewhere.
//! * Input: channel `--in-ch` (0-based) copied into a preallocated buffer, written as a 48 kHz
//!   32-bit float mono WAV after the run.
//! * Per callback, for both streams: callback index, frames (`data.len() / channels`), the
//!   StreamInstant callback and playback/capture timestamps, and a wall-clock time since the
//!   take started, all into preallocated arrays (no allocation in the callbacks).
//! * Every enumeration, build, play, pause and drop step is logged with a timestamp (`# ev` lines);
//!   on the ASIO host each step also names the asio-sys calls cpal 0.18.2 / asio-sys 0.4.0 make
//!   there, as read from their source (the calls themselves are not observable from outside).
//!
//! usage:
//!   cpal-probe --list [--host asio|wasapi|coreaudio]
//!   cpal-probe --host asio|wasapi|coreaudio [--out "<device>"] [--in "<device>"] [--in-ch N]
//!              [--secs 60] [--order in-first|out-first] [--buffer N]
//!              [--wav <path>] [--log <path>]
//!              [--in-chans N] [--out-chans N] [--out-only]
//!              [--teardown legacy|drop|pause-then-drop]
//!              [--reopen K] [--reopen-secs 8] [--enum all|lazy]
//!   cpal-probe --host asio-direct [--list] --out "<driver>" --in "<driver>" [--in-ch N]
//!              [--in-chans N] [--out-chans N] [--secs 60] [--buffer N] [--reopen K]
//!              [--reopen-secs 8] [--wav <path>] [--log <path>]      (Windows only)
//!
//! `--out` or `--in` may be left out to run one direction only.
//!
//! * `--host asio-direct` (Windows): no cpal host at all; asio-sys 0.4.0 directly, loading only
//!   the named driver, one ASIOCreateBuffers for inputs + outputs, one ASIOStart, and an explicit,
//!   logged ASIOStop / ASIODisposeBuffers / ASIOExit. See `asio_direct.rs`. `--order`,
//!   `--teardown` and `--enum` do not apply there.
//!
//! * `--in-chans N` / `--out-chans N`: open only the first N channels of that direction (default:
//!   all the device reports). On ASIO, cpal creates ASIO buffers for channels 0..N only.
//! * `--out-only`: ignore `--in` (output pulses only, for TotalMix meters or listening).
//! * `--teardown`: `legacy` (default, the behaviour before these options): pause every stream in
//!   creation order, then drop them in creation order. `drop`: no pause, drop in reverse creation
//!   order. `pause-then-drop`: pause every stream, then drop in reverse creation order.
//! * `--reopen K`: after the first take, in the same process, open both streams again K times
//!   (same config, fresh enumeration, same teardown) and record `--reopen-secs` each, written to
//!   `<wav stem>-reopen<i>.wav` and `<log stem>-reopen<i>.log`.
//! * `--enum`: `all` (default, as before): enumerate every device of the direction for each
//!   stream (on ASIO this loads and initialises every installed ASIO driver in turn). `lazy`:
//!   one enumeration per take that stops at the named device, reused for in and out when both
//!   name the same device.

use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig, I24};

#[cfg(windows)]
mod asio_direct;

const RATE: u32 = 48_000;
const PULSE: f32 = 0.1; // -20 dBFS

// ---------------------------------------------------------------- arguments

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Teardown {
    /// Pause all in creation order, drop all in creation order (the original behaviour).
    Legacy,
    /// No pause; drop in reverse creation order.
    Drop,
    /// Pause all in creation order, then drop in reverse creation order.
    PauseThenDrop,
}

impl Teardown {
    fn name(self) -> &'static str {
        match self {
            Teardown::Legacy => "legacy",
            Teardown::Drop => "drop",
            Teardown::PauseThenDrop => "pause-then-drop",
        }
    }
}

struct Args {
    list: bool,
    host: String,
    out: Option<String>,
    inp: Option<String>,
    in_ch: usize,
    secs: u64,
    in_first: bool,
    buffer: Option<u32>,
    wav: String,
    log: String,
    in_chans: Option<u16>,
    out_chans: Option<u16>,
    out_only: bool,
    teardown: Teardown,
    reopen: u32,
    reopen_secs: u64,
    enum_lazy: bool,
}

fn usage() -> ! {
    eprintln!(
        "usage:\n  cpal-probe --list [--host asio|wasapi|coreaudio]\n  cpal-probe --host asio|wasapi|coreaudio \
         [--out \"<device>\"] [--in \"<device>\"] [--in-ch N] [--secs 60]\n             \
         [--order in-first|out-first] [--buffer N] [--wav <path>] [--log <path>]\n             \
         [--in-chans N] [--out-chans N] [--out-only] [--teardown legacy|drop|pause-then-drop]\n             \
         [--reopen K] [--reopen-secs 8] [--enum all|lazy]\n  cpal-probe --host asio-direct (Windows) \
         [--list] --out \"<driver>\" --in \"<driver>\" [--in-ch N] [--in-chans N] [--out-chans N]\n             \
         [--secs 60] [--buffer N] [--reopen K] [--reopen-secs 8] [--wav <path>] [--log <path>]"
    );
    std::process::exit(2);
}

fn parse_args() -> Args {
    let mut a = Args {
        list: false,
        host: String::new(),
        out: None,
        inp: None,
        in_ch: 0,
        secs: 60,
        in_first: true,
        buffer: None,
        wav: "probe.wav".into(),
        log: "probe.log".into(),
        in_chans: None,
        out_chans: None,
        out_only: false,
        teardown: Teardown::Legacy,
        reopen: 0,
        reopen_secs: 8,
        enum_lazy: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().unwrap_or_else(|| usage());
        match k.as_str() {
            "--list" => a.list = true,
            "--host" => a.host = v(),
            "--out" => a.out = Some(v()),
            "--in" => a.inp = Some(v()),
            "--in-ch" => a.in_ch = v().parse().unwrap_or_else(|_| usage()),
            "--secs" => a.secs = v().parse().unwrap_or_else(|_| usage()),
            "--order" => {
                a.in_first = match v().as_str() {
                    "in-first" => true,
                    "out-first" => false,
                    _ => usage(),
                }
            }
            "--buffer" => a.buffer = Some(v().parse().unwrap_or_else(|_| usage())),
            "--wav" => a.wav = v(),
            "--log" => a.log = v(),
            "--in-chans" => a.in_chans = Some(v().parse().ok().filter(|&n| n > 0).unwrap_or_else(|| usage())),
            "--out-chans" => a.out_chans = Some(v().parse().ok().filter(|&n| n > 0).unwrap_or_else(|| usage())),
            "--out-only" => a.out_only = true,
            "--teardown" => {
                a.teardown = match v().as_str() {
                    "legacy" => Teardown::Legacy,
                    "drop" => Teardown::Drop,
                    "pause-then-drop" => Teardown::PauseThenDrop,
                    _ => usage(),
                }
            }
            "--reopen" => a.reopen = v().parse().unwrap_or_else(|_| usage()),
            "--reopen-secs" => a.reopen_secs = v().parse().unwrap_or_else(|_| usage()),
            "--enum" => {
                a.enum_lazy = match v().as_str() {
                    "all" => false,
                    "lazy" => true,
                    _ => usage(),
                }
            }
            "-h" | "--help" => usage(),
            _ => {
                eprintln!("unknown argument {k}");
                usage()
            }
        }
    }
    if a.out_only {
        if a.out.is_none() {
            eprintln!("--out-only needs --out");
            usage();
        }
        a.inp = None;
    }
    if !a.list && a.host.is_empty() {
        usage();
    }
    if a.host == "asio-direct" && a.list {
        return a;
    }
    if !a.list && a.out.is_none() && a.inp.is_none() {
        eprintln!("give --out and/or --in");
        usage();
    }
    if let Some(n) = a.in_chans {
        if a.inp.is_some() && a.in_ch >= n as usize {
            eprintln!("--in-ch {} must be < --in-chans {n} (In 5 = --in-ch 4 needs --in-chans >= 5)", a.in_ch);
            usage();
        }
    }
    a
}

// ---------------------------------------------------------------- devices

fn pick_host(name: &str) -> cpal::Host {
    if name.is_empty() {
        return cpal::default_host();
    }
    let want = name.to_lowercase();
    for id in cpal::available_hosts() {
        if id.name().to_lowercase().replace(' ', "") == want.replace(' ', "") {
            return cpal::host_from_id(id).unwrap_or_else(|e| {
                eprintln!("host {name}: {e}");
                std::process::exit(1)
            });
        }
    }
    let names: Vec<_> = cpal::available_hosts().iter().map(|h| h.name()).collect();
    eprintln!("host {name} not available; available: {names:?}");
    std::process::exit(1);
}

fn dev_name(d: &cpal::Device) -> String {
    d.description().map(|x| x.name().to_owned()).unwrap_or_else(|_| "<unnamed>".into())
}

fn list(host: &cpal::Host) {
    println!("host: {}", host.id().name());
    for (label, devs) in [("output", host.output_devices()), ("input", host.input_devices())] {
        println!("{label} devices:");
        match devs {
            Ok(ds) => {
                for d in ds {
                    println!("  \"{}\"", dev_name(&d));
                    let def = if label == "output" { d.default_output_config() } else { d.default_input_config() };
                    match def {
                        Ok(c) => println!(
                            "      default: {} ch, {} Hz, {:?}, buffer {:?}",
                            c.channels(),
                            c.sample_rate(),
                            c.sample_format(),
                            c.buffer_size()
                        ),
                        Err(e) => println!("      default: error {e}"),
                    }
                }
            }
            Err(e) => println!("  error {e}"),
        }
    }
}

/// Timestamped step log for one take: printed as it happens, and kept as `# ev` lines.
struct Events {
    start: Instant,
    asio: bool,
    lines: String,
}

impl Events {
    fn ev(&mut self, msg: &str) {
        let t = self.start.elapsed().as_secs_f64() * 1e3;
        println!("[{t:10.3} ms] {msg}");
        let _ = writeln!(self.lines, "# ev t_ms={t:.3} {msg}");
    }
    /// What asio-sys does for this step, per the cpal 0.18.2 / asio-sys 0.4.0 source (ASIO only).
    fn asio(&mut self, msg: &str) {
        if self.asio {
            self.ev(&format!("  asio-sys (from source): {msg}"));
        }
    }
}

/// Enumerate `output` or `input` devices and return the one named `name`.
/// `lazy`: stop at the match (drivers listed after it are never loaded).
fn find(host: &cpal::Host, name: &str, output: bool, lazy: bool, evs: &mut Events) -> cpal::Device {
    let dir = if output { "output" } else { "input" };
    evs.ev(&format!("enumerate {dir} devices ({}) for \"{name}\"", if lazy { "lazy" } else { "all" }));
    let devs = if output { host.output_devices() } else { host.input_devices() };
    let devs = devs.unwrap_or_else(|e| {
        eprintln!("enumerating devices: {e}");
        std::process::exit(1)
    });
    let mut seen = Vec::new();
    let mut hit = None;
    for d in devs {
        let n = dev_name(&d);
        evs.ev(&format!("  enumerated \"{n}\""));
        seen.push(n.clone());
        if hit.is_none() && n == name {
            hit = Some(d);
            if lazy {
                break;
            }
        }
    }
    evs.asio(
        "per driver yielded: load_asio_driver + ASIOInit (or the already loaded handle, no ASIOInit), \
         ASIOGetChannels, ASIOGetSampleRate, ASIOGetBufferSize, ASIOGetChannelInfo(in ch0, out ch0), \
         ASIOCanSampleRate per common rate; the previous driver gets ASIOExit + remove_current_driver \
         before the next loads, the last one when the iterator is dropped (unless a stream holds it). \
         A driver other than the loaded one ends the enumeration (DriverAlreadyExists).",
    );
    evs.ev(&format!("enumeration done ({} yielded)", seen.len()));
    match hit {
        Some(d) => d,
        None => {
            eprintln!("{dir} device \"{name}\" not found; have: {seen:?}");
            std::process::exit(1);
        }
    }
}

/// The device's default config if it is at 48 kHz, else the supported range holding 48 kHz with
/// the most channels (the device's native channel count) and the best sample format.
fn choose_config(d: &cpal::Device, output: bool) -> cpal::SupportedStreamConfig {
    let def = if output { d.default_output_config() } else { d.default_input_config() };
    if let Ok(c) = &def {
        if c.sample_rate() == RATE {
            return *c;
        }
    }
    let ranges: Vec<_> = if output {
        d.supported_output_configs().map(|i| i.collect()).unwrap_or_default()
    } else {
        d.supported_input_configs().map(|i| i.collect()).unwrap_or_default()
    };
    let rank = |f: SampleFormat| match f {
        SampleFormat::F32 => 5,
        SampleFormat::I32 => 4,
        SampleFormat::I24 => 3,
        SampleFormat::I16 => 2,
        SampleFormat::F64 => 1,
        _ => 0,
    };
    let best =
        ranges.into_iter().filter(|r| r.contains_rate(RATE) && rank(r.sample_format()) > 0).max_by_key(|r| (r.channels(), rank(r.sample_format())));
    match best {
        Some(r) => r.with_sample_rate(RATE),
        None => {
            eprintln!("{}: no {RATE} Hz config (default: {def:?})", dev_name(d));
            std::process::exit(1)
        }
    }
}

// ---------------------------------------------------------------- logs

/// Per-callback log, preallocated; the audio callback only writes into it.
struct CbLog {
    frames: Vec<u32>,
    cb_ns: Vec<u128>,
    ts_ns: Vec<u128>, // playback (out) or capture (in)
    wall_ns: Vec<u64>,
    calls: u64, // all callbacks, also those past capacity
    total_frames: u64,
}

impl CbLog {
    fn new(cap: usize) -> Self {
        CbLog {
            frames: Vec::with_capacity(cap),
            cb_ns: Vec::with_capacity(cap),
            ts_ns: Vec::with_capacity(cap),
            wall_ns: Vec::with_capacity(cap),
            calls: 0,
            total_frames: 0,
        }
    }
    #[inline]
    fn push(&mut self, frames: usize, cb: u128, ts: u128, wall: u64) {
        self.calls += 1;
        self.total_frames += frames as u64;
        if self.frames.len() < self.frames.capacity() {
            self.frames.push(frames as u32);
            self.cb_ns.push(cb);
            self.ts_ns.push(ts);
            self.wall_ns.push(wall);
        }
    }
}

struct InBuf {
    samples: Vec<f32>,
    dropped: u64, // frames past capacity
}

type Errors = Arc<Mutex<Vec<(u64, String)>>>;

fn err_cb(which: &'static str, start: Instant, errs: Errors) -> impl FnMut(cpal::Error) + Send + 'static {
    move |e| {
        // Rare path; allocation here is acceptable.
        let t = start.elapsed().as_millis() as u64;
        eprintln!("[{which} error @{t} ms] {e}");
        if let Ok(mut v) = errs.lock() {
            v.push((t, format!("{which}: {e}")));
        }
    }
}

// ---------------------------------------------------------------- streams

fn build_out<T>(d: &cpal::Device, cfg: &StreamConfig, log: Arc<Mutex<CbLog>>, start: Instant, errs: Errors) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let ch = cfg.channels as usize;
    let pulse = T::from_sample(PULSE);
    let zero = T::EQUILIBRIUM;
    let mut pos: u64 = 0;
    d.build_output_stream::<T, _, _>(
        *cfg,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let wall = start.elapsed().as_nanos() as u64;
            let frames = data.len() / ch;
            for (f, frame) in data.chunks_exact_mut(ch).enumerate() {
                let v = if (pos + f as u64).is_multiple_of(RATE as u64) { pulse } else { zero };
                for s in frame {
                    *s = v;
                }
            }
            pos += frames as u64;
            let ts = info.timestamp();
            if let Ok(mut l) = log.lock() {
                l.push(frames, ts.callback.as_nanos(), ts.playback.as_nanos(), wall);
            }
        },
        err_cb("out", start, errs),
        None,
    )
}

fn build_in<T>(
    d: &cpal::Device,
    cfg: &StreamConfig,
    in_ch: usize,
    log: Arc<Mutex<CbLog>>,
    buf: Arc<Mutex<InBuf>>,
    start: Instant,
    errs: Errors,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = cfg.channels as usize;
    d.build_input_stream::<T, _, _>(
        *cfg,
        move |data: &[T], info: &cpal::InputCallbackInfo| {
            let wall = start.elapsed().as_nanos() as u64;
            let frames = data.len() / ch;
            if let Ok(mut b) = buf.lock() {
                for frame in data.chunks_exact(ch) {
                    if b.samples.len() < b.samples.capacity() {
                        b.samples.push(frame[in_ch].to_sample::<f32>());
                    } else {
                        b.dropped += 1;
                    }
                }
            }
            let ts = info.timestamp();
            if let Ok(mut l) = log.lock() {
                l.push(frames, ts.callback.as_nanos(), ts.capture.as_nanos(), wall);
            }
        },
        err_cb("in", start, errs),
        None,
    )
}

macro_rules! by_format {
    ($fmt:expr, $f:ident, $($arg:expr),*) => {
        match $fmt {
            SampleFormat::F32 => $f::<f32>($($arg),*),
            SampleFormat::F64 => $f::<f64>($($arg),*),
            SampleFormat::I32 => $f::<i32>($($arg),*),
            SampleFormat::I24 => $f::<I24>($($arg),*),
            SampleFormat::I16 => $f::<i16>($($arg),*),
            other => {
                eprintln!("sample format {other:?} not handled");
                std::process::exit(1)
            }
        }
    };
}

// ---------------------------------------------------------------- output files

fn write_wav(path: &str, samples: &[f32]) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let data_len = (samples.len() * 4) as u32;
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_len).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&3u16.to_le_bytes())?; // IEEE float
    f.write_all(&1u16.to_le_bytes())?; // mono
    f.write_all(&RATE.to_le_bytes())?;
    f.write_all(&(RATE * 4).to_le_bytes())?;
    f.write_all(&4u16.to_le_bytes())?;
    f.write_all(&32u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    for s in samples {
        f.write_all(&s.to_le_bytes())?;
    }
    f.flush()
}

fn summarize(out: &mut String, name: &str, l: &CbLog) {
    let _ = writeln!(out, "# {name}.callbacks={}", l.calls);
    let _ = writeln!(out, "# {name}.callbacks_logged={}", l.frames.len());
    let _ = writeln!(out, "# {name}.total_frames={}", l.total_frames);
    if l.frames.is_empty() {
        return;
    }
    let min = l.frames.iter().min().unwrap();
    let max = l.frames.iter().max().unwrap();
    let mut counts = std::collections::BTreeMap::new();
    for &f in &l.frames {
        *counts.entry(f).or_insert(0u64) += 1;
    }
    let (mode, mode_n) = counts.iter().max_by_key(|(_, n)| **n).map(|(f, n)| (*f, *n)).unwrap();
    let _ = writeln!(out, "# {name}.frames_per_cb min={min} max={max} mode={mode} (x{mode_n})");
    let hist: Vec<String> = counts.iter().map(|(f, n)| format!("{f}:{n}")).collect();
    let _ = writeln!(out, "# {name}.frames_per_cb_hist={}", hist.join(" "));
    // Frames per wall second between the first and last logged callback (the last callback's
    // frames excluded so the span and the count match).
    let first = l.wall_ns[0];
    let last = *l.wall_ns.last().unwrap();
    let n = l.frames.len();
    if n > 1 && last > first {
        let frames: u64 = l.frames[..n - 1].iter().map(|&f| f as u64).sum();
        let span = (last - first) as f64 / 1e9;
        let _ = writeln!(
            out,
            "# {name}.frames_per_wall_s={:.2} (ratio to {RATE}: {:.4}) over {:.3} s",
            frames as f64 / span,
            frames as f64 / span / RATE as f64,
            span
        );
    }
    let cb_span = l.cb_ns.last().unwrap().saturating_sub(l.cb_ns[0]);
    if n > 1 && cb_span > 0 {
        let frames: u64 = l.frames[..n - 1].iter().map(|&f| f as u64).sum();
        let _ = writeln!(out, "# {name}.frames_per_streaminstant_s={:.2}", frames as f64 / (cb_span as f64 / 1e9));
    }
    let _ = writeln!(out, "# {name}.first_cb_wall_ns={first}");
}

/// Quick pulse count on the captured channel, same rule as analyse_probe.py: threshold
/// max(0.01, 0.3 x peak), one pulse per quarter period. 0 pulses = the floor-only state.
fn quick_pulses(x: &[f32]) -> (f32, usize) {
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak == 0.0 {
        return (0.0, 0);
    }
    let thr = (0.3 * peak).max(0.01);
    let hold = (RATE / 4) as usize;
    let (mut i, mut n) = (0, 0);
    while i < x.len() {
        if x[i].abs() >= thr {
            n += 1;
            i += hold;
        } else {
            i += 1;
        }
    }
    (peak, n)
}

/// `dir/stem.ext` -> `dir/stem<suffix>.ext`.
fn with_suffix(path: &str, suffix: &str) -> String {
    let p = std::path::Path::new(path);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match p.extension() {
        Some(e) => format!("{stem}{suffix}.{}", e.to_string_lossy()),
        None => format!("{stem}{suffix}"),
    };
    p.with_file_name(name).to_string_lossy().into_owned()
}

/// One take: enumerate, build in the requested order, play, record `secs`, tear down, write the
/// log (and the WAV when there is an input). `take` 0 is the first open of this process.
fn run_take(a: &Args, host: &cpal::Host, proc_start: Instant, take: u32, secs: u64, wav: &str, log: &str) {
    let start = Instant::now();
    let asio = host.id().name() == "ASIO";
    let mut evs = Events { start, asio, lines: String::new() };
    let errs: Errors = Arc::new(Mutex::new(Vec::with_capacity(64)));
    // Enough entries for 16-frame callbacks over the whole take plus margin.
    let cap = ((secs as usize + 5) * RATE as usize) / 16;
    let out_log = Arc::new(Mutex::new(CbLog::new(cap)));
    let in_log = Arc::new(Mutex::new(CbLog::new(cap)));
    let in_buf = Arc::new(Mutex::new(InBuf { samples: Vec::with_capacity((secs as usize + 2) * RATE as usize), dropped: 0 }));

    let mut header = String::new();
    let _ = writeln!(header, "# cpal-probe cpal=0.18.2 host={}", host.id().name());
    let _ = writeln!(header, "# order={}", if a.in_first { "in-first" } else { "out-first" });
    let _ = writeln!(header, "# secs={secs} in_ch={} pulse_dbfs=-20 pulse_period={RATE}", a.in_ch);
    let _ = writeln!(
        header,
        "# take={take} (0 = first open in this process) process_t_ms={:.1} teardown={} enum={} in_chans_req={:?} out_chans_req={:?} out_only={}",
        proc_start.elapsed().as_secs_f64() * 1e3,
        a.teardown.name(),
        if a.enum_lazy { "lazy" } else { "all" },
        a.in_chans,
        a.out_chans,
        a.out_only
    );
    println!("==== take {take} ({secs} s)");

    // Build the streams in the requested order (SoundCraft builds the input first).
    let mut streams: Vec<(&str, cpal::Stream)> = Vec::new();
    let mut created: Vec<(&str, u16)> = Vec::new(); // direction, channels: for the asio-sys notes
    let order: [bool; 2] = if a.in_first { [false, true] } else { [true, false] }; // true = output
    let same_dev = a.enum_lazy && a.out.is_some() && a.out == a.inp;
    let mut shared: Option<cpal::Device> = None;
    for output in order {
        let (name, devname, chans) = if output { ("out", a.out.as_deref(), a.out_chans) } else { ("in", a.inp.as_deref(), a.in_chans) };
        let Some(devname) = devname else { continue };
        let d = match (&shared, same_dev) {
            (Some(d), true) => {
                evs.ev(&format!("reuse the device enumerated for the other direction (\"{devname}\")"));
                d.clone()
            }
            _ => find(host, devname, output, a.enum_lazy, &mut evs),
        };
        if same_dev {
            shared = Some(d.clone());
        }
        let sc = choose_config(&d, output);
        let mut cfg = sc.config();
        let native = cfg.channels;
        if let Some(n) = chans {
            if n > native {
                eprintln!("--{name}-chans {n} exceeds the device's {native} channels");
                std::process::exit(1);
            }
            cfg.channels = n;
        }
        if let Some(b) = a.buffer {
            cfg.buffer_size = cpal::BufferSize::Fixed(b);
        }
        let line = format!(
            "# {name}.device=\"{devname}\" channels={} native_channels={native} rate={} format={:?} buffer_req={:?} buffer_range={:?}",
            cfg.channels,
            cfg.sample_rate,
            sc.sample_format(),
            cfg.buffer_size,
            sc.buffer_size()
        );
        println!("{line}");
        header.push_str(&line);
        header.push('\n');
        if !output && a.in_ch >= cfg.channels as usize {
            eprintln!("--in-ch {} out of range: input has {} channels", a.in_ch, cfg.channels);
            std::process::exit(1);
        }
        let def_rate = if output { d.default_output_config() } else { d.default_input_config() }.map(|c| c.sample_rate()).unwrap_or(0);
        evs.ev(&format!("build {name} stream: {} ch (of {native}), driver rate at enumeration {def_rate} Hz", cfg.channels));
        let rate_note = if def_rate == RATE {
            "ASIOGetSampleRate (already 48000: no ASIOSetSampleRate)".to_string()
        } else {
            format!(
                "ASIOGetSampleRate ({def_rate} at enumeration), ASIOCanSampleRate + ASIOSetSampleRate(48000); if the driver \
                 does not apply it at once: ASIOCreateBuffers(1 out), ASIOStart, ASIOStop, ASIODisposeBuffers, ASIOExit, reload + ASIOInit, ASIOSetSampleRate"
            )
        };
        match created.first() {
            None => evs.asio(&format!(
                "load_driver: load_asio_driver + ASIOInit (no driver loaded), ASIOGetSampleRate; ASIOGetChannelInfo(ch0 type); \
                 {rate_note}; ASIOGetBufferSize, ASIOOutputReady (probe only), ASIOCreateBuffers({} {name}, channels 0..{}), \
                 ASIOGetLatencies, ASIOStart. Callbacks run from here but return early until play().",
                cfg.channels,
                cfg.channels - 1
            )),
            Some(&(other, och)) => evs.asio(&format!(
                "load_driver: same driver, existing handle (no ASIOInit); ASIOGetChannelInfo(ch0 type); {rate_note}; \
                 ASIOGetBufferSize, ASIOOutputReady (probe only), then because the driver is Running: ASIOStop, ASIODisposeBuffers, \
                 ASIOCreateBuffers({och} {other} + {} {name} in one call), ASIOGetLatencies, ASIOStart. \
                 The {other} stream keeps its callback; its buffer pointers are replaced.",
                cfg.channels
            )),
        }
        let t0 = Instant::now();
        let s = if output {
            by_format!(sc.sample_format(), build_out, &d, &cfg, out_log.clone(), start, errs.clone())
        } else {
            by_format!(sc.sample_format(), build_in, &d, &cfg, a.in_ch, in_log.clone(), in_buf.clone(), start, errs.clone())
        };
        match s {
            Ok(s) => {
                let line = format!("# {name}.build_ms={:.1}", t0.elapsed().as_secs_f64() * 1e3);
                println!("{line}");
                header.push_str(&line);
                header.push('\n');
                evs.ev(&format!("built {name} stream"));
                streams.push((name, s));
                created.push((name, cfg.channels));
            }
            Err(e) => {
                eprintln!("building {name} stream: {e}");
                std::process::exit(1);
            }
        }
    }
    for (name, s) in &streams {
        if let Err(e) = s.play() {
            eprintln!("starting {name} stream: {e}");
            std::process::exit(1);
        }
        let line = format!("# {name}.play_wall_ns={}", start.elapsed().as_nanos());
        header.push_str(&line);
        header.push('\n');
        evs.ev(&format!("play {name}"));
        evs.asio("no ASIO call: cpal sets the stream's state flag to Playing (the callback stops returning early)");
    }
    let run_start = Instant::now();
    println!("running {secs} s ...");
    std::thread::sleep(Duration::from_secs(secs));
    let wall = run_start.elapsed();

    // ---- teardown
    evs.ev(&format!("teardown {}", a.teardown.name()));
    if matches!(a.teardown, Teardown::Legacy | Teardown::PauseThenDrop) {
        for (name, s) in &streams {
            let r = s.pause();
            evs.ev(&format!("pause {name}: {}", if r.is_ok() { "ok".to_string() } else { format!("{r:?}") }));
            evs.asio("no ASIO call: cpal sets the state flag to Paused (the callback returns early; the driver keeps running)");
        }
    }
    if a.teardown != Teardown::Legacy {
        streams.reverse();
    }
    let mut left = streams.len();
    for (name, s) in streams.drain(..) {
        left -= 1;
        evs.ev(&format!("drop {name}"));
        let t0 = Instant::now();
        drop(s);
        evs.ev(&format!("dropped {name} ({:.1} ms)", t0.elapsed().as_secs_f64() * 1e3));
        if left > 0 {
            evs.asio(
                "remove buffer callback + driver event callback only; no ASIO call (the other stream still holds the driver, which keeps running)",
            );
        } else {
            evs.asio("remove callbacks; last driver handle gone: ASIOStop, ASIODisposeBuffers, ASIOExit, remove_current_driver");
        }
    }

    // ---- write results
    let out_log = out_log.lock().unwrap();
    let in_log = in_log.lock().unwrap();
    let in_buf = in_buf.lock().unwrap();
    let errs = errs.lock().unwrap();

    let mut s = header;
    let _ = writeln!(s, "# wall_duration_s={:.3}", wall.as_secs_f64());
    summarize(&mut s, "out", &out_log);
    summarize(&mut s, "in", &in_log);
    let _ = writeln!(s, "# in.captured_frames={} in.dropped_frames={}", in_buf.samples.len(), in_buf.dropped);
    if a.inp.is_some() {
        let (peak, n) = quick_pulses(&in_buf.samples);
        let _ = writeln!(s, "# in.quick_check peak={peak:.5} pulses={n} (of ~{secs}){}", if n == 0 { " FLOOR-ONLY (no pulse found)" } else { "" });
    }
    let _ = writeln!(s, "# errors={}", errs.len());
    for (t, e) in errs.iter() {
        let _ = writeln!(s, "# error @{t}ms {}", e.replace('\n', " "));
    }
    let summary: String = s.lines().filter(|l| !l.contains(".play_wall_ns")).map(|l| format!("{l}\n")).collect();
    print!("{summary}");
    s.push_str(&evs.lines);

    let _ = writeln!(s, "[out]");
    let _ = writeln!(s, "idx,frames,cb_ns,pb_ns,wall_ns");
    for i in 0..out_log.frames.len() {
        let _ = writeln!(s, "{i},{},{},{},{}", out_log.frames[i], out_log.cb_ns[i], out_log.ts_ns[i], out_log.wall_ns[i]);
    }
    let _ = writeln!(s, "[in]");
    let _ = writeln!(s, "idx,frames,cb_ns,cap_ns,wall_ns");
    for i in 0..in_log.frames.len() {
        let _ = writeln!(s, "{i},{},{},{},{}", in_log.frames[i], in_log.cb_ns[i], in_log.ts_ns[i], in_log.wall_ns[i]);
    }
    if let Err(e) = std::fs::write(log, s) {
        eprintln!("writing {log}: {e}");
    } else {
        println!("log: {log}");
    }
    if a.inp.is_some() {
        match write_wav(wav, &in_buf.samples) {
            Ok(()) => println!("wav: {wav} ({} frames)", in_buf.samples.len()),
            Err(e) => eprintln!("writing {wav}: {e}"),
        }
    }
}

// ---------------------------------------------------------------- main

fn main() {
    let a = parse_args();
    let proc_start = Instant::now();
    if a.host == "asio-direct" {
        // Never create a cpal host here: cpal's ASIO host and this mode would share asio-sys's
        // global callback tables.
        #[cfg(windows)]
        {
            // Every take has torn the driver down (logged) before this returns.
            if !asio_direct::run(&a, proc_start) {
                std::process::exit(1);
            }
            return;
        }
        #[cfg(not(windows))]
        {
            eprintln!("--host asio-direct is Windows only (ASIO)");
            std::process::exit(2);
        }
    }
    let host = pick_host(&a.host);
    if a.list {
        list(&host);
        return;
    }
    run_take(&a, &host, proc_start, 0, a.secs, &a.wav, &a.log);
    for i in 1..=a.reopen {
        let suffix = format!("-reopen{i}");
        run_take(&a, &host, proc_start, i, a.reopen_secs, &with_suffix(&a.wav, &suffix), &with_suffix(&a.log, &suffix));
    }
}
