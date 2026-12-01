//! `--host asio-direct`: drive one ASIO driver through asio-sys 0.4.0 directly, without cpal's
//! ASIO host, in the plain host sequence:
//!
//! `Asio::new` → `load_driver(name)` (no enumeration of other drivers) → query channels, rate,
//! buffer size, sample types → set 48000 only if needed → ONE `ASIOCreateBuffers` for N inputs +
//! M outputs (`prepare_input_stream(Some(output), …)`) → zero both output halves → one buffer
//! callback → `ASIOStart` once → run → `ASIOStop` → `ASIODisposeBuffers` → `ASIOExit` +
//! unload (`Driver::destroy`), each step logged with its `Result`.
//!
//! What asio-sys 0.4.0 still does on its own (not reachable through its pub API, from its source):
//! * `create_buffers` calls `ASIOOutputReady` once just before `ASIOCreateBuffers` (here in the
//!   Initialized state, never while Running); if that returns ASE_OK, asio-sys calls
//!   `ASIOOutputReady` after every buffer switch, after our callback has filled the outputs.
//! * `asio_message` answers `kAsioSelectorSupported` itself for ResetRequest, EngineVersion,
//!   ResyncRequest, LatenciesChanged and SupportsTimeInfo; every other query and every message
//!   reaches our event callback, which logs it (and declines other selectors).
//!
//! Do not mix this mode with cpal's ASIO host in one process: both would share asio-sys's
//! global callback tables. The `--host asio-direct` path never creates a cpal host.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asio_sys::{AsioBufferInfo, AsioDriverEvent, AsioSampleType, AsioStream, BufferPreference};

use super::{quick_pulses, summarize, with_suffix, write_wav, Args, CbLog, InBuf, PULSE, RATE};

/// The pulse as Int32LSB, full scale 2^31 (the same scale as cpal's f32 → i32 conversion).
const PULSE_I32: i32 = (PULSE as f64 * 2_147_483_648.0) as i32;

type Msgs = Arc<Mutex<Vec<(f64, String)>>>;

/// Everything the buffer callback touches, preallocated before Start.
struct Rt {
    start: Instant,
    bs: usize,
    in_ptrs: Option<[usize; 2]>, // the `--in-ch` channel's two halves
    out_ptrs: Vec<[usize; 2]>,   // every opened output channel's two halves
    pos: u64,                    // output frames written since Start
    in_buf: InBuf,
    out_log: CbLog,
    in_log: CbLog,
    in_lat_ns: u128,
    out_lat_ns: u128,
    // per callback (same index as the logs)
    buf_index: Vec<u8>,
    cb_flag: Vec<u8>,
    sys_ns: Vec<u64>,
    dur_ns: Vec<u32>,
    // pulses written: (pulse number, buffer index, callback number)
    pulses: Vec<(u64, u8, u64)>,
    calls: u64,
    last_index: i32,
    index_repeats: u64,
    bad_index: u64,
}

impl Rt {
    fn on_switch(&mut self, info: &asio_sys::CallbackInfo) {
        let wall = self.start.elapsed().as_nanos() as u64;
        let n = self.calls;
        self.calls += 1;
        let bi = info.buffer_index;
        if bi == self.last_index {
            self.index_repeats += 1;
        }
        self.last_index = bi;
        if !(0..=1).contains(&bi) {
            self.bad_index += 1;
            return;
        }
        let bi = bi as usize;
        let bs = self.bs;

        // Input: the `--in-ch` channel, this half.
        if let Some(p) = self.in_ptrs {
            // SAFETY: ASIOCreateBuffers gave this half `bs` Int32LSB samples; the driver does not
            // write it during this buffer switch.
            let src = unsafe { std::slice::from_raw_parts(p[bi] as *const i32, bs) };
            for &v in src {
                if self.in_buf.samples.len() < self.in_buf.samples.capacity() {
                    self.in_buf.samples.push(v as f32 / 2_147_483_648.0);
                } else {
                    self.in_buf.dropped += 1;
                }
            }
        }

        // Output: zero this half on every opened channel, one pulse at each frame multiple of RATE.
        let next = self.pos.div_ceil(RATE as u64) * RATE as u64;
        let pulse_at = if next < self.pos + bs as u64 { Some((next - self.pos) as usize) } else { None };
        for p in &self.out_ptrs {
            // SAFETY: as above, this half holds `bs` Int32LSB samples and is ours until we return.
            let dst = unsafe { std::slice::from_raw_parts_mut(p[bi] as *mut i32, bs) };
            dst.fill(0);
            if let Some(k) = pulse_at {
                dst[k] = PULSE_I32;
            }
        }
        if pulse_at.is_some() && !self.out_ptrs.is_empty() && self.pulses.len() < self.pulses.capacity() {
            self.pulses.push((next / RATE as u64, bi as u8, n));
        }
        self.pos += bs as u64;

        // Logs. cb_ns = the driver's system time for this half when it gives one, else wall time.
        let sys = info.system_time;
        let cb = if sys != 0 { sys as u128 } else { wall as u128 };
        if !self.out_ptrs.is_empty() {
            self.out_log.push(bs, cb, cb + self.out_lat_ns, wall);
        }
        if self.in_ptrs.is_some() {
            self.in_log.push(bs, cb, cb.saturating_sub(self.in_lat_ns), wall);
        }
        if self.buf_index.len() < self.buf_index.capacity() {
            self.buf_index.push(bi as u8);
            self.cb_flag.push(info.callback_flag as u8);
            self.sys_ns.push(sys);
            let dur = self.start.elapsed().as_nanos() as u64 - wall;
            self.dur_ns.push(dur.min(u32::MAX as u64) as u32);
        }
    }
}

struct Evs {
    start: Instant,
    lines: String,
}

impl Evs {
    fn ev(&mut self, msg: &str) {
        let t = self.start.elapsed().as_secs_f64() * 1e3;
        println!("[{t:10.3} ms] {msg}");
        let _ = writeln!(self.lines, "# ev t_ms={t:.3} {msg}");
    }
    /// Run one ASIO step, log its Result and duration, and return the Result.
    fn step<T: std::fmt::Debug, E: std::fmt::Debug>(&mut self, what: &str, f: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        let t0 = Instant::now();
        let r = f();
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        self.ev(&format!("{what}: {r:?} ({ms:.1} ms)"));
        r
    }
}

fn type_name(t: &AsioSampleType) -> String {
    format!("{t:?}")
}

/// Run every take (`--reopen K`: K more takes in this process, each a full load → teardown).
/// Returns false if a take failed.
pub fn run(a: &Args, proc_start: Instant) -> bool {
    if a.list {
        let asio = asio_sys::Asio::new();
        println!("ASIO drivers in the registry (names only; none is loaded):");
        for n in asio.driver_names() {
            println!("  \"{n}\"");
        }
        return true;
    }
    if !run_take(a, proc_start, 0, a.secs, &a.wav, &a.log) {
        return false;
    }
    for i in 1..=a.reopen {
        let suffix = format!("-reopen{i}");
        if !run_take(a, proc_start, i, a.reopen_secs, &with_suffix(&a.wav, &suffix), &with_suffix(&a.log, &suffix)) {
            return false;
        }
    }
    true
}

/// Everything the setup gives back to the take.
struct Setup {
    cb_id: Option<asio_sys::BufferCallbackId>,
    rt: Arc<Mutex<Rt>>,
}

fn run_take(a: &Args, proc_start: Instant, take: u32, secs: u64, wav: &str, log: &str) -> bool {
    let start = Instant::now();
    let mut evs = Evs { start, lines: String::new() };
    let name = match (&a.out, &a.inp) {
        (Some(o), Some(i)) if o != i => {
            eprintln!("asio-direct: --out and --in must name the same ASIO driver (\"{o}\" vs \"{i}\")");
            return false;
        }
        (Some(o), _) => o.clone(),
        (None, Some(i)) => i.clone(),
        (None, None) => unreachable!("parse_args requires --out or --in"),
    };
    let mut header = String::new();
    let _ = writeln!(header, "# cpal-probe mode=asio-direct asio-sys=0.4.0 driver=\"{name}\"");
    let _ = writeln!(header, "# order=n/a (one ASIOCreateBuffers for inputs + outputs, one ASIOStart)");
    let _ = writeln!(header, "# secs={secs} in_ch={} pulse_dbfs=-20 pulse_period={RATE}", a.in_ch);
    let _ = writeln!(
        header,
        "# take={take} (0 = first open in this process) process_t_ms={:.1} teardown=explicit(stop,dispose,exit) enum=none in_chans_req={:?} out_chans_req={:?} out_only={}",
        proc_start.elapsed().as_secs_f64() * 1e3,
        a.in_chans,
        a.out_chans,
        a.out_only
    );
    println!("==== asio-direct take {take} ({secs} s)");
    let msgs: Msgs = Arc::new(Mutex::new(Vec::with_capacity(256)));
    let mut errors: Vec<String> = Vec::new();

    evs.ev("Asio::new() (no driver enumeration)");
    let asio = asio_sys::Asio::new();
    let driver = match evs.step(&format!("load_driver(\"{name}\") = load_asio_driver + ASIOInit + ASIOGetSampleRate"), || asio.load_driver(&name)) {
        Ok(d) => d,
        Err(e) => {
            errors.push(format!("load_driver: {e}"));
            finish(a, secs, wav, log, header, &mut evs, None, &msgs, &errors, Duration::ZERO);
            return false;
        }
    };

    // Driver messages (reset/resync requests, latency changes, overloads, rate changes, ...).
    let m2 = msgs.clone();
    let ev_id = driver.add_event_callback(move |e: AsioDriverEvent| {
        // Rare path, not the buffer switch: allocation is fine here.
        let t = start.elapsed().as_secs_f64() * 1e3;
        let s = match e {
            AsioDriverEvent::Message { selector, value } => format!("message {selector:?} value={value}"),
            AsioDriverEvent::SampleRateChanged(r) => format!("sampleRateDidChange {r}"),
        };
        eprintln!("[asio @{t:.1} ms] {s}");
        if let Ok(mut v) = m2.lock() {
            v.push((t, s));
        }
        false // decline every selector asio-sys does not answer itself
    });
    evs.ev("add_event_callback (logs every driver message; declines selectors asio-sys does not answer itself)");

    let mut wall = Duration::ZERO;
    let setup = setup_and_run(a, &driver, &mut header, &mut evs, &mut errors, secs, start, &mut wall);

    // ---- teardown: explicit, each Result logged, nothing swallowed
    evs.ev("teardown");
    if let Err(e) = evs.step("driver.stop() = ASIOStop (asio-sys skips the call if not Running)", || driver.stop()) {
        errors.push(format!("stop: {e}"));
    }
    if let Some(id) = setup.as_ref().and_then(|s| s.cb_id) {
        driver.remove_callback(id);
        evs.ev("remove_callback (buffer callback)");
    }
    if let Err(e) = evs.step("driver.dispose_buffers() = ASIODisposeBuffers (calls ASIOStop first if still Running; skipped if no buffers)", || {
        driver.dispose_buffers()
    }) {
        errors.push(format!("dispose_buffers: {e}"));
    }
    driver.remove_event_callback(ev_id);
    evs.ev("remove_event_callback");
    match evs.step("driver.destroy() = ASIOExit + remove_current_driver (Ok(true): done; Ok(false): another handle exists, nothing done)", || {
        driver.destroy()
    }) {
        Ok(true) => {}
        Ok(false) => errors.push("destroy: Ok(false), another Driver handle still exists: no ASIOExit".into()),
        Err(e) => errors.push(format!("destroy: {e} (asio-sys then retries the teardown in Drop and ignores its result)")),
    }
    drop(asio);
    evs.ev("Asio dropped; take done");

    let ok = setup.is_some() && errors.is_empty();
    let rt = setup.map(|s| s.rt);
    finish(a, secs, wav, log, header, &mut evs, rt, &msgs, &errors, wall);
    ok
}

/// Query, create, zero, register, start, run. `None` = failed before the run (errors pushed).
#[allow(clippy::too_many_arguments)]
fn setup_and_run(
    a: &Args,
    driver: &asio_sys::Driver,
    header: &mut String,
    evs: &mut Evs,
    errors: &mut Vec<String>,
    secs: u64,
    start: Instant,
    wall: &mut Duration,
) -> Option<Setup> {
    macro_rules! try_step {
        ($what:expr, $f:expr) => {
            match evs.step($what, || $f) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(format!("{}: {e}", $what));
                    return None;
                }
            }
        };
    }
    let want_in = a.inp.is_some();
    let want_out = a.out.is_some();

    let ch = try_step!("driver.channels() = ASIOGetChannels", driver.channels());
    let rate = try_step!("driver.sample_rate() = ASIOGetSampleRate", driver.sample_rate());
    let range = try_step!("driver.buffersize_range() = ASIOGetBufferSize", driver.buffersize_range());
    let in_type = if want_in { Some(try_step!("driver.input_data_type() = ASIOGetChannelInfo(in 0)", driver.input_data_type())) } else { None };
    let out_type = if want_out { Some(try_step!("driver.output_data_type() = ASIOGetChannelInfo(out 0)", driver.output_data_type())) } else { None };
    let pref = match range.preferred {
        BufferPreference::Only(p) | BufferPreference::Preferred(p) | BufferPreference::Stepped { preferred: p, .. } => p,
    };
    let _ = writeln!(
        header,
        "# asio.driver ins={} outs={} rate_at_load={rate} buffer min={} max={} pref={pref} ({:?}) in_type={} out_type={}",
        ch.ins,
        ch.outs,
        range.min,
        range.max,
        range.preferred,
        in_type.as_ref().map(type_name).unwrap_or_else(|| "-".into()),
        out_type.as_ref().map(type_name).unwrap_or_else(|| "-".into()),
    );

    // Sample types: Int32LSB only.
    for (dir, t) in [("input", &in_type), ("output", &out_type)] {
        if let Some(t) = t {
            if !matches!(t, AsioSampleType::ASIOSTInt32LSB) {
                let m = format!("unsupported {dir} sample type {}: asio-direct handles ASIOSTInt32LSB only", type_name(t));
                eprintln!("{m}");
                evs.ev(&m);
                errors.push(m);
                return None;
            }
        }
    }

    // Channels to open.
    let n_in = if want_in { a.in_chans.map(|n| n as i32).unwrap_or(ch.ins) } else { 0 };
    let n_out = if want_out { a.out_chans.map(|n| n as i32).unwrap_or(ch.outs) } else { 0 };
    if n_in > ch.ins || n_out > ch.outs {
        errors.push(format!("asked {n_in} in / {n_out} out, driver has {} / {}", ch.ins, ch.outs));
        return None;
    }
    if want_in && a.in_ch >= n_in as usize {
        errors.push(format!("--in-ch {} out of range: {n_in} input channels opened", a.in_ch));
        return None;
    }

    // Rate: set 48000 only if the driver is elsewhere.
    if (rate - RATE as f64).abs() >= 1.0 {
        let can = try_step!("driver.can_sample_rate(48000) = ASIOCanSampleRate", driver.can_sample_rate(RATE as f64));
        if !can {
            errors.push(format!("driver cannot run at {RATE} Hz"));
            return None;
        }
        evs.ev("note: if the driver does not apply the rate at once, asio-sys's set_sample_rate runs \
             ASIOCreateBuffers(1 out), ASIOStart, ASIOStop, ASIODisposeBuffers, ASIOExit, reload + ASIOInit, ASIOSetSampleRate");
        try_step!("driver.set_sample_rate(48000) = ASIOSetSampleRate + ASIOGetSampleRate", driver.set_sample_rate(RATE as f64));
        let now = try_step!("driver.sample_rate() after set", driver.sample_rate());
        let _ = writeln!(header, "# asio.rate_set from={rate} to={now}");
    } else {
        evs.ev(&format!("rate already {rate}: no ASIOSetSampleRate"));
    }

    // ONE ASIOCreateBuffers: inputs first, then outputs, in one call.
    let req_bs = a.buffer.map(|b| b as i32);
    let out_stream = (n_out > 0).then(|| AsioStream {
        buffer_infos: (0..n_out).map(|c| AsioBufferInfo { is_input: 0, channel_num: c, buffers: [std::ptr::null_mut(); 2] }).collect(),
        buffer_size: req_bs.unwrap_or(pref as i32),
    });
    evs.ev("asio-sys create_buffers (from source): ASIOGetBufferSize, ASIOOutputReady probe (Initialized state, before \
         ASIOCreateBuffers; if it returns ASE_OK asio-sys calls ASIOOutputReady after every switch), ASIOCreateBuffers");
    let what = format!("ASIOCreateBuffers({n_in} in + {n_out} out in ONE call, buffer {req_bs:?} (None = pref))");
    let t0 = Instant::now();
    let streams = if n_in > 0 {
        try_step!(&what, driver.prepare_input_stream(out_stream, n_in as usize, req_bs))
    } else {
        try_step!(&what, driver.prepare_output_stream(None, n_out as usize, req_bs))
    };
    let _ = writeln!(header, "# asio.create_ms={:.1}", t0.elapsed().as_secs_f64() * 1e3);
    let bs = streams.input.as_ref().or(streams.output.as_ref()).map(|s| s.buffer_size).unwrap_or(0);
    if bs <= 0 {
        errors.push(format!("buffer size {bs} after ASIOCreateBuffers"));
        return None;
    }
    let bs = bs as usize;
    let lat = try_step!("driver.latencies() = ASIOGetLatencies", driver.latencies());
    let _ = writeln!(header, "# asio.buffers in={n_in} out={n_out} buffer_size={bs} latency_in={} latency_out={}", lat.input, lat.output);
    let line = format!("# in.device=\"{}\" channels={n_in} rate={RATE} format=I32(ASIOSTInt32LSB) buffer={bs}", driver.name());
    let _ = writeln!(header, "{line}");
    let line = format!("# out.device=\"{}\" channels={n_out} rate={RATE} format=I32(ASIOSTInt32LSB) buffer={bs}", driver.name());
    let _ = writeln!(header, "{line}");

    let halves = |info: &AsioBufferInfo| -> [usize; 2] {
        let b = info.buffers; // copy out of the packed struct
        [b[0] as usize, b[1] as usize]
    };
    let in_ptrs = streams.input.as_ref().map(|s| halves(&s.buffer_infos[a.in_ch]));
    let out_ptrs: Vec<[usize; 2]> = streams.output.as_ref().map(|s| s.buffer_infos.iter().map(halves).collect()).unwrap_or_default();
    if in_ptrs.is_some_and(|p| p.contains(&0)) || out_ptrs.iter().any(|p| p.contains(&0)) {
        errors.push("ASIOCreateBuffers left a null buffer pointer".into());
        return None;
    }

    // Zero both halves of every output channel before Start.
    for p in &out_ptrs {
        for &h in p {
            // SAFETY: each half holds `bs` Int32LSB samples; the driver is Prepared, not Running.
            unsafe { std::slice::from_raw_parts_mut(h as *mut i32, bs).fill(0) };
        }
    }
    evs.ev(&format!("zeroed both halves of {} output channels ({bs} x i32 each)", out_ptrs.len()));

    // Preallocate for the whole take plus margin.
    let cbs = ((secs as usize + 5) * RATE as usize) / bs + 16;
    let rt = Arc::new(Mutex::new(Rt {
        start,
        bs,
        in_ptrs,
        out_ptrs,
        pos: 0,
        in_buf: InBuf { samples: Vec::with_capacity((secs as usize + 2) * RATE as usize), dropped: 0 },
        out_log: CbLog::new(cbs),
        in_log: CbLog::new(cbs),
        in_lat_ns: lat.input.max(0) as u128 * 1_000_000_000 / RATE as u128,
        out_lat_ns: lat.output.max(0) as u128 * 1_000_000_000 / RATE as u128,
        buf_index: Vec::with_capacity(cbs),
        cb_flag: Vec::with_capacity(cbs),
        sys_ns: Vec::with_capacity(cbs),
        dur_ns: Vec::with_capacity(cbs),
        pulses: Vec::with_capacity(secs as usize + 8),
        calls: 0,
        last_index: -1,
        index_repeats: 0,
        bad_index: 0,
    }));
    let rt2 = rt.clone();
    let cb_id = driver.add_callback(move |info| {
        if let Ok(mut r) = rt2.lock() {
            r.on_switch(info);
        }
    });
    evs.ev("add_callback (one buffer callback: reads in-ch, writes every output channel)");
    let setup = Setup { cb_id: Some(cb_id), rt };

    if let Err(e) = evs.step("driver.start() = ASIOStart", || driver.start()) {
        errors.push(format!("start: {e}"));
        return Some(setup);
    }
    let _ = writeln!(header, "# out.play_wall_ns={}", start.elapsed().as_nanos());
    let run_start = Instant::now();
    println!("running {secs} s ...");
    std::thread::sleep(Duration::from_secs(secs));
    *wall = run_start.elapsed();
    Some(setup)
}

#[allow(clippy::too_many_arguments)]
fn finish(
    a: &Args,
    secs: u64,
    wav: &str,
    log: &str,
    header: String,
    evs: &mut Evs,
    rt: Option<Arc<Mutex<Rt>>>,
    msgs: &Msgs,
    errors: &[String],
    wall: Duration,
) {
    let mut s = header;
    let _ = writeln!(s, "# wall_duration_s={:.3}", wall.as_secs_f64());
    let guard = rt.as_ref().map(|rt| rt.lock().unwrap());
    let r: Option<&Rt> = guard.as_deref();
    if let Some(r) = r {
        summarize(&mut s, "out", &r.out_log);
        summarize(&mut s, "in", &r.in_log);
        let _ = writeln!(s, "# in.captured_frames={} in.dropped_frames={}", r.in_buf.samples.len(), r.in_buf.dropped);
        if a.inp.is_some() {
            let (peak, n) = quick_pulses(&r.in_buf.samples);
            let _ =
                writeln!(s, "# in.quick_check peak={peak:.5} pulses={n} (of ~{secs}){}", if n == 0 { " FLOOR-ONLY (no pulse found)" } else { "" });
        }
        // Buffer index sequence: first entries, repeats (same index twice in a row), bad values.
        let head: String = r.buf_index.iter().take(32).map(|b| char::from(b'0' + b)).collect();
        let _ = writeln!(s, "# asio.switches={} index_repeats={} bad_index={} first_indices={head}", r.calls, r.index_repeats, r.bad_index);
        if !r.dur_ns.is_empty() {
            let mut d = r.dur_ns.clone();
            d.sort_unstable();
            let p = |q: f64| d[((d.len() - 1) as f64 * q) as usize] as f64 / 1e3;
            let _ = writeln!(s, "# asio.cb_dur_us p50={:.1} p99={:.1} max={:.1}", p(0.5), p(0.99), p(1.0));
        }
        let zeros = r.sys_ns.iter().filter(|&&t| t == 0).count();
        let _ = writeln!(s, "# asio.system_time_zero={zeros} (cb_ns falls back to wall time for those)");
        let halves: String = r.pulses.iter().map(|p| char::from(b'0' + p.1)).collect();
        let _ = writeln!(s, "# asio.pulses_written={} pulse_halves={halves}", r.pulses.len());
    }
    let msgs = msgs.lock().unwrap();
    let _ = writeln!(s, "# asio.messages={}", msgs.len());
    for (t, m) in msgs.iter() {
        let _ = writeln!(s, "# asio.msg @{t:.1}ms {m}");
    }
    let _ = writeln!(s, "# errors={}", errors.len());
    for e in errors {
        let _ = writeln!(s, "# error {}", e.replace('\n', " "));
    }
    let summary: String = s.lines().filter(|l| !l.contains(".play_wall_ns")).map(|l| format!("{l}\n")).collect();
    print!("{summary}");
    s.push_str(&evs.lines);

    if let Some(r) = r {
        let _ = writeln!(s, "[out]");
        let _ = writeln!(s, "idx,frames,cb_ns,pb_ns,wall_ns");
        let l = &r.out_log;
        for i in 0..l.frames.len() {
            let _ = writeln!(s, "{i},{},{},{},{}", l.frames[i], l.cb_ns[i], l.ts_ns[i], l.wall_ns[i]);
        }
        let _ = writeln!(s, "[in]");
        let _ = writeln!(s, "idx,frames,cb_ns,cap_ns,wall_ns");
        let l = &r.in_log;
        for i in 0..l.frames.len() {
            let _ = writeln!(s, "{i},{},{},{},{}", l.frames[i], l.cb_ns[i], l.ts_ns[i], l.wall_ns[i]);
        }
        let _ = writeln!(s, "[asio]");
        let _ = writeln!(s, "idx,buffer_index,callback_flag,sys_ns,dur_ns");
        for i in 0..r.buf_index.len() {
            let _ = writeln!(s, "{i},{},{},{},{}", r.buf_index[i], r.cb_flag[i], r.sys_ns[i], r.dur_ns[i]);
        }
        let _ = writeln!(s, "[pulses]");
        let _ = writeln!(s, "pulse,buffer_index,switch");
        for (k, b, n) in &r.pulses {
            let _ = writeln!(s, "{k},{b},{n}");
        }
    }
    if let Err(e) = std::fs::write(log, s) {
        eprintln!("writing {log}: {e}");
    } else {
        println!("log: {log}");
    }
    if a.inp.is_some() {
        if let Some(r) = r {
            match write_wav(wav, &r.in_buf.samples) {
                Ok(()) => println!("wav: {wav} ({} frames)", r.in_buf.samples.len()),
                Err(e) => eprintln!("writing {wav}: {e}"),
            }
        }
    }
}
