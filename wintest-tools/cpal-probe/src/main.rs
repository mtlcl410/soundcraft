//! cpal-probe: drive one output and one input stream with cpal 0.18.2 alone (no SoundCraft
//! code) and record what the driver delivers.
//!
//! * Output: a one-sample pulse at -20 dBFS on every output channel at each output frame index
//!   that is a multiple of 48000 (frames counted as delivered to the output callback), zero
//!   elsewhere.
//! * Input: channel `--in-ch` (0-based) copied into a preallocated buffer, written as a 48 kHz
//!   32-bit float mono WAV after the run.
//! * Per callback, for both streams: callback index, frames (`data.len() / channels`), the
//!   StreamInstant callback and playback/capture timestamps, and a wall-clock time since the
//!   probe started, all into preallocated arrays (no allocation in the callbacks).
//!
//! usage:
//!   cpal-probe --list [--host asio|wasapi|coreaudio]
//!   cpal-probe --host asio|wasapi|coreaudio [--out "<device>"] [--in "<device>"] [--in-ch N]
//!              [--secs 60] [--order in-first|out-first] [--buffer N]
//!              [--wav <path>] [--log <path>]
//!
//! `--out` or `--in` may be left out to run one direction only.

use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig, I24};

const RATE: u32 = 48_000;
const PULSE: f32 = 0.1; // -20 dBFS

// ---------------------------------------------------------------- arguments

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
}

fn usage() -> ! {
    eprintln!(
        "usage:\n  cpal-probe --list [--host asio|wasapi|coreaudio]\n  cpal-probe --host asio|wasapi|coreaudio \
         [--out \"<device>\"] [--in \"<device>\"] [--in-ch N] [--secs 60]\n             \
         [--order in-first|out-first] [--buffer N] [--wav <path>] [--log <path>]"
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
            "-h" | "--help" => usage(),
            _ => {
                eprintln!("unknown argument {k}");
                usage()
            }
        }
    }
    if !a.list && a.host.is_empty() {
        usage();
    }
    if !a.list && a.out.is_none() && a.inp.is_none() {
        eprintln!("give --out and/or --in");
        usage();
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

fn find(host: &cpal::Host, name: &str, output: bool) -> cpal::Device {
    let devs = if output { host.output_devices() } else { host.input_devices() };
    let devs: Vec<_> = devs
        .unwrap_or_else(|e| {
            eprintln!("enumerating devices: {e}");
            std::process::exit(1)
        })
        .collect();
    if let Some(d) = devs.iter().find(|d| dev_name(d) == name) {
        return d.clone();
    }
    eprintln!("{} device \"{name}\" not found; have: {:?}", if output { "output" } else { "input" }, devs.iter().map(dev_name).collect::<Vec<_>>());
    std::process::exit(1);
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

// ---------------------------------------------------------------- main

fn main() {
    let a = parse_args();
    let host = pick_host(&a.host);
    if a.list {
        list(&host);
        return;
    }

    let start = Instant::now();
    let errs: Errors = Arc::new(Mutex::new(Vec::with_capacity(64)));
    // Enough entries for 16-frame callbacks over the whole take plus margin.
    let cap = ((a.secs as usize + 5) * RATE as usize) / 16;
    let out_log = Arc::new(Mutex::new(CbLog::new(cap)));
    let in_log = Arc::new(Mutex::new(CbLog::new(cap)));
    let in_buf = Arc::new(Mutex::new(InBuf { samples: Vec::with_capacity((a.secs as usize + 2) * RATE as usize), dropped: 0 }));

    let mut header = String::new();
    let _ = writeln!(header, "# cpal-probe cpal=0.18.2 host={}", host.id().name());
    let _ = writeln!(header, "# order={}", if a.in_first { "in-first" } else { "out-first" });
    let _ = writeln!(header, "# secs={} in_ch={} pulse_dbfs=-20 pulse_period={RATE}", a.secs, a.in_ch);

    // Build the streams in the requested order (SoundCraft builds the input first).
    let mut streams: Vec<(&str, cpal::Stream)> = Vec::new();
    let order: [bool; 2] = if a.in_first { [false, true] } else { [true, false] }; // true = output
    for output in order {
        let (name, devname) = if output { ("out", a.out.as_deref()) } else { ("in", a.inp.as_deref()) };
        let Some(devname) = devname else { continue };
        let d = find(&host, devname, output);
        let sc = choose_config(&d, output);
        let mut cfg = sc.config();
        if let Some(b) = a.buffer {
            cfg.buffer_size = cpal::BufferSize::Fixed(b);
        }
        let line = format!(
            "# {name}.device=\"{devname}\" channels={} rate={} format={:?} buffer_req={:?} buffer_range={:?}",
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
                streams.push((name, s));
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
    }
    let run_start = Instant::now();
    println!("running {} s ...", a.secs);
    std::thread::sleep(Duration::from_secs(a.secs));
    for (_, s) in &streams {
        let _ = s.pause();
    }
    let wall = run_start.elapsed();
    drop(streams);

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
    let _ = writeln!(s, "# errors={}", errs.len());
    for (t, e) in errs.iter() {
        let _ = writeln!(s, "# error @{t}ms {}", e.replace('\n', " "));
    }
    let summary: String = s.lines().filter(|l| !l.contains(".play_wall_ns")).map(|l| format!("{l}\n")).collect();
    print!("{summary}");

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
    if let Err(e) = std::fs::write(&a.log, s) {
        eprintln!("writing {}: {e}", a.log);
    } else {
        println!("log: {}", a.log);
    }
    if a.inp.is_some() {
        match write_wav(&a.wav, &in_buf.samples) {
            Ok(()) => println!("wav: {} ({} frames)", a.wav, in_buf.samples.len()),
            Err(e) => eprintln!("writing {}: {e}", a.wav),
        }
    }
}
