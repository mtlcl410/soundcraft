//! DIAGNOSTIC ONLY (#405 WARP cost measurement, never for a PR). With `SOUNDCRAFT_DIAG_FRAMES` set, logs once
//! the renderer settings and every 5 s `DIAG_WARP` lines: texture uploads, geometry, the egui pass (layout) time,
//! eframe's frame CPU time (the frame minus acquire/submit/present), and the process CPU time per drawn frame.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use egui::epaint::{ImageDelta, Primitive};

fn on() -> bool {
    std::env::var_os("SOUNDCRAFT_DIAG_FRAMES").is_some()
}

/// Logs the renderer settings and installs the per-pass hook.
pub fn install(cc: &eframe::CreationContext<'_>, options: &DiagOptions) {
    if !on() {
        return;
    }
    if let Some(rs) = cc.wgpu_render_state.as_ref() {
        log::info!(
            "DIAG_WARP startup: adapter={:?} target_format={:?} msaa(multisampling)={} depth_buffer={} stencil_buffer={} \
             present_mode={:?} max_frame_latency={:?} max_texture_dim={}",
            rs.adapter.get_info(),
            rs.target_format,
            options.multisampling,
            options.depth_buffer,
            options.stencil_buffer,
            options.present_mode,
            options.frame_latency,
            rs.device.limits().max_texture_dimension_2d,
        );
    } else {
        log::info!("DIAG_WARP startup: no wgpu render state");
    }
    cc.egui_ctx.add_plugin(Hook::default());
}

/// `SOUNDCRAFT_DIAG_BLANK=1`: the frame shows one label instead of SoundCraft's interface (the renderer's own cost).
pub fn blank() -> bool {
    std::env::var("SOUNDCRAFT_DIAG_BLANK").as_deref() == Ok("1")
}

/// A/B switches for the renderer settings: `SOUNDCRAFT_DIAG_PRESENT=fifo|immediate|mailbox|autonovsync`,
/// `SOUNDCRAFT_DIAG_LATENCY=<n>` (desired maximum frame latency), `SOUNDCRAFT_DIAG_WINDOW=<w>x<h>` (inner size in
/// points; also lifts the minimum size), `SOUNDCRAFT_DIAG_MSAA=<n>`.
pub fn apply_overrides(o: &mut eframe::NativeOptions) {
    use eframe::wgpu::PresentMode;
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if let Some(v) = var("SOUNDCRAFT_DIAG_PRESENT") {
        o.wgpu_options.surface.present_mode = match v.to_ascii_lowercase().as_str() {
            "fifo" => PresentMode::Fifo,
            "immediate" => PresentMode::Immediate,
            "mailbox" => PresentMode::Mailbox,
            "autonovsync" => PresentMode::AutoNoVsync,
            _ => PresentMode::AutoVsync,
        };
    }
    if let Some(n) = var("SOUNDCRAFT_DIAG_LATENCY").and_then(|v| v.parse().ok()) {
        o.wgpu_options.surface.desired_maximum_frame_latency = Some(n);
    }
    if let Some(n) = var("SOUNDCRAFT_DIAG_MSAA").and_then(|v| v.parse().ok()) {
        o.multisampling = n;
    }
    if let Some((w, h)) = var("SOUNDCRAFT_DIAG_WINDOW").and_then(|v| {
        let (w, h) = v.split_once('x')?;
        Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
    }) {
        o.viewport = o.viewport.clone().with_inner_size([w, h]).with_min_inner_size([200.0, 150.0]).with_maximized(false);
    }
    if on() {
        log::info!(
            "DIAG_WARP overrides: present={:?} latency={:?} msaa={} window={:?} blank={}",
            o.wgpu_options.surface.present_mode,
            o.wgpu_options.surface.desired_maximum_frame_latency,
            o.multisampling,
            o.viewport.inner_size,
            blank()
        );
    }
}

/// What main.rs passed to eframe, copied for the startup line.
pub struct DiagOptions {
    pub multisampling: u16,
    pub depth_buffer: u8,
    pub stencil_buffer: u8,
    pub present_mode: eframe::wgpu::PresentMode,
    pub frame_latency: Option<u32>,
}

impl DiagOptions {
    pub fn of(o: &eframe::NativeOptions) -> Self {
        Self {
            multisampling: o.multisampling,
            depth_buffer: o.depth_buffer,
            stencil_buffer: o.stencil_buffer,
            present_mode: o.wgpu_options.surface.present_mode,
            frame_latency: o.wgpu_options.surface.desired_maximum_frame_latency,
        }
    }
}

/// eframe's `cpu_usage` of the previous frame, from `App::ui`.
pub fn frame_cpu(cpu_usage: Option<f32>) {
    if !on() {
        return;
    }
    if let Some(s) = cpu_usage {
        let mut g = ST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let st = g.get_or_insert_with(Stats::new);
        st.frame_cpu_n += 1;
        st.frame_cpu_sum += f64::from(s);
        st.frame_cpu_max = st.frame_cpu_max.max(f64::from(s));
    }
}

struct Stats {
    start: Instant,
    cpu_start: Option<Duration>,
    passes: u32,
    run_sum: f64,
    run_max: f64,
    tex_sets: u32,
    tex_full: u32,
    tex_partial: u32,
    tex_bytes: u64,
    tex_largest: (usize, usize, bool),
    tex_frees: u32,
    frames_with_upload: u32,
    shapes_max: usize,
    tess_n: u32,
    tess_sum: f64,
    prims_max: usize,
    callbacks_max: usize,
    verts_max: usize,
    idx_max: usize,
    verts_sum: u64,
    idx_sum: u64,
    last_tess: Option<Instant>,
    area_max: f64,
    clipped_max: f64,
    max_coord: f32,
    frame_cpu_n: u32,
    frame_cpu_sum: f64,
    frame_cpu_max: f64,
    surface: Option<(f32, f32, f32)>,
}

impl Stats {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            cpu_start: process_cpu(),
            passes: 0,
            run_sum: 0.0,
            run_max: 0.0,
            tex_sets: 0,
            tex_full: 0,
            tex_partial: 0,
            tex_bytes: 0,
            tex_largest: (0, 0, false),
            tex_frees: 0,
            frames_with_upload: 0,
            shapes_max: 0,
            tess_n: 0,
            tess_sum: 0.0,
            prims_max: 0,
            callbacks_max: 0,
            verts_max: 0,
            idx_max: 0,
            verts_sum: 0,
            idx_sum: 0,
            last_tess: None,
            area_max: 0.0,
            clipped_max: 0.0,
            max_coord: 0.0,
            frame_cpu_n: 0,
            frame_cpu_sum: 0.0,
            frame_cpu_max: 0.0,
            surface: None,
        }
    }
}

static ST: Mutex<Option<Stats>> = Mutex::new(None);

#[derive(Default)]
struct Hook {
    run_start: Option<Instant>,
}

impl egui::Plugin for Hook {
    fn debug_name(&self) -> &'static str {
        "diag_warp"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, _input: &mut egui::RawInput) {
        self.run_start = Some(Instant::now());
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let run = self.run_start.take().map_or(0.0, |t| t.elapsed().as_secs_f64());
        let mut g = ST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let st = g.get_or_insert_with(Stats::new);
        st.passes += 1;
        st.run_sum += run;
        st.run_max = st.run_max.max(run);
        let mut uploaded = false;
        for deltas in output.textures_delta.set.values() {
            for d in deltas {
                let ImageDelta { image, pos, .. } = d;
                let [w, h] = image.size();
                let bytes = (w * h * 4) as u64;
                uploaded = true;
                st.tex_sets += 1;
                st.tex_bytes += bytes;
                if pos.is_none() {
                    st.tex_full += 1;
                } else {
                    st.tex_partial += 1;
                }
                if w * h > st.tex_largest.0 * st.tex_largest.1 {
                    st.tex_largest = (w, h, pos.is_none());
                }
            }
        }
        st.frames_with_upload += u32::from(uploaded);
        st.tex_frees += output.textures_delta.free.len() as u32;
        st.shapes_max = st.shapes_max.max(output.shapes.len());
        // One extra tessellation at most every 500 ms, so the diagnostic adds little to the frames it measures.
        if st.last_tess.is_none_or(|t| t.elapsed() >= Duration::from_millis(500)) {
            st.last_tess = Some(Instant::now());
            let t0 = Instant::now();
            let prims = ctx.tessellate(output.shapes.clone(), output.pixels_per_point);
            st.tess_sum += t0.elapsed().as_secs_f64();
            st.tess_n += 1;
            let (mut v, mut i, mut cb) = (0usize, 0usize, 0usize);
            let ppp = output.pixels_per_point;
            let (mut area, mut clipped, mut max_coord) = (0.0f64, 0.0f64, 0.0f32);
            for p in &prims {
                match &p.primitive {
                    Primitive::Mesh(m) => {
                        v += m.vertices.len();
                        i += m.indices.len();
                        // Fragment-work proxy in physical px: the triangles' area, and each triangle's bounding box
                        // cut to the primitive's clip rectangle (an upper bound of what the rasterizer shades).
                        let clip = p.clip_rect;
                        for t in m.indices.as_chunks::<3>().0 {
                            let [a, b, c] = [t[0], t[1], t[2]].map(|k| m.vertices[k as usize].pos);
                            max_coord = max_coord.max(a.x.abs()).max(a.y.abs()).max(b.x.abs()).max(b.y.abs()).max(c.x.abs()).max(c.y.abs());
                            area += f64::from(((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() * 0.5 * ppp * ppp);
                            let bb = egui::Rect::from_points(&[a, b, c]).intersect(clip);
                            if bb.is_positive() {
                                clipped += f64::from(bb.area() * ppp * ppp);
                            }
                        }
                    }
                    Primitive::Callback(_) => cb += 1,
                }
            }
            st.prims_max = st.prims_max.max(prims.len());
            st.callbacks_max = st.callbacks_max.max(cb);
            st.verts_max = st.verts_max.max(v);
            st.idx_max = st.idx_max.max(i);
            st.verts_sum += v as u64;
            st.area_max = st.area_max.max(area);
            st.clipped_max = st.clipped_max.max(clipped);
            st.max_coord = st.max_coord.max(max_coord);
            st.idx_sum += i as u64;
        }
        let surface = ctx.input(|i| i.viewport().inner_rect.map(|r| (r.width(), r.height(), i.pixels_per_point)));
        if surface.is_some() && surface != st.surface {
            st.surface = surface;
            if let Some((w, h, ppp)) = surface {
                log::info!("DIAG_WARP surface: {:.0}x{:.0} points, ppp={ppp}, ~{:.0}x{:.0} physical px", w, h, w * ppp, h * ppp);
            }
        }
        let atlas = ctx.fonts(|f| f.font_image_size());
        let el = st.start.elapsed().as_secs_f64();
        if el >= 5.0 {
            let cpu = match (st.cpu_start, process_cpu()) {
                (Some(a), Some(b)) => b.saturating_sub(a).as_secs_f64(),
                _ => f64::NAN,
            };
            let n = f64::from(st.passes.max(1));
            let tn = f64::from(st.tess_n.max(1));
            let fcn = f64::from(st.frame_cpu_n.max(1));
            log::info!(
                "DIAG_WARP {el:.1}s passes={} | tex: sets={} full={} partial={} bytes={} largest={}x{}{} frames_with_upload={} frees={} \
                 font_atlas={}x{} | geom (sampled {}): shapes_max={} prims_max={} callbacks_max={} verts_avg={:.0} verts_max={} \
                 idx_avg={:.0} idx_max={} tri_area_mpx_max={:.1} tri_bbox_in_clip_mpx_max={:.1} max_abs_coord_pt={:.0} tess_ms_avg={:.2} | run_ms avg={:.2} max={:.2} | eframe_frame_cpu_ms avg={:.2} max={:.2} \
                 | process_cpu_s={:.2} cpu_s_per_pass={:.3}",
                st.passes,
                st.tex_sets,
                st.tex_full,
                st.tex_partial,
                st.tex_bytes,
                st.tex_largest.0,
                st.tex_largest.1,
                if st.tex_largest.2 { "(full)" } else { "(partial)" },
                st.frames_with_upload,
                st.tex_frees,
                atlas[0],
                atlas[1],
                st.tess_n,
                st.shapes_max,
                st.prims_max,
                st.callbacks_max,
                st.verts_sum as f64 / tn,
                st.verts_max,
                st.idx_sum as f64 / tn,
                st.idx_max,
                st.area_max / 1e6,
                st.clipped_max / 1e6,
                st.max_coord,
                st.tess_sum * 1000.0 / tn,
                st.run_sum * 1000.0 / n,
                st.run_max * 1000.0,
                st.frame_cpu_sum * 1000.0 / fcn,
                st.frame_cpu_max * 1000.0,
                cpu,
                cpu / n,
            );
            let surface = st.surface;
            *st = Stats::new();
            st.surface = surface;
        }
    }
}

/// User + kernel CPU time of the whole process.
#[cfg(windows)]
fn process_cpu() -> Option<Duration> {
    let (_, _, k, u) = winsafe::HPROCESS::GetCurrentProcess().GetProcessTimes().ok()?;
    let t = |f: winsafe::FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    Some(Duration::from_nanos((t(k) + t(u)) * 100))
}

/// User + system CPU time of the whole process.
#[cfg(unix)]
fn process_cpu() -> Option<Duration> {
    let u = nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_SELF).ok()?;
    let tv = |t: nix::sys::time::TimeVal| Duration::from_secs(t.tv_sec() as u64) + Duration::from_micros(t.tv_usec() as u64);
    Some(tv(u.user_time()) + tv(u.system_time()))
}

#[cfg(not(any(windows, unix)))]
fn process_cpu() -> Option<Duration> {
    None
}
