//! In realtime use the delay lines of sends to the main mix and to output paths come from the control thread
//! ([`PartsMaker`]): an edit during playback makes none of them on the audio thread, nor does adding an output path.

use soundcraft_dsp::Plugin;
use soundcraft_model::{Insert, OutputPath, SendSlot};

use super::tests::places;
use super::*;

/// Reports a latency, and passes its input through.
struct Latent {
    inner: Box<dyn Plugin>,
    n: usize,
}

impl Plugin for Latent {
    fn info(&self) -> &'static soundcraft_dsp::PluginInfo {
        self.inner.info()
    }
    fn prepare(&mut self, _: f32, _: usize, _: usize) {}
    fn reset(&mut self) {}
    fn set_param(&mut self, _: &str, _: f32) -> bool {
        false
    }
    fn param(&self, _: &str) -> Option<f32> {
        None
    }
    fn process(&mut self, _: &mut [Vec<f32>], _: usize) {}
    fn latency(&self) -> usize {
        self.n
    }
}

/// An engine in realtime use: the control thread offers the parts of each session, the engine renders a block, and
/// the offers go back.
struct Realtime {
    eng: MixEngine,
    maker: PartsMaker,
    at: i64,
    out: Vec<Vec<f32>>,
    /// The parts the engine handed back after the last block.
    back: Vec<Parts>,
}

impl Realtime {
    fn new(hardware: usize) -> Self {
        let mut eng = MixEngine::new(48_000.0, 512);
        eng.set_external_instances(true);
        if hardware > 0 {
            eng.set_hardware_channels(hardware);
        }
        Realtime { eng, maker: PartsMaker::default(), at: 0, out: vec![vec![0.0; 512]; 2], back: Vec::new() }
    }

    /// One block of `s`. The buffers the engine renders with afterwards that it neither had nor was offered: memory
    /// taken on the audio thread.
    fn block(&mut self, s: &Session) -> Vec<(usize, usize)> {
        let made = self.eng.parts_made_here();
        let taken = self.render(s);
        assert_eq!(self.eng.parts_made_here(), made, "the engine made parts itself");
        taken
    }

    fn render(&mut self, s: &Session) -> Vec<(usize, usize)> {
        let mut known = places(&self.eng);
        if let Some((parts, now)) = self.maker.parts(s, 48_000.0, 512, &[], &[]) {
            known.extend(parts.places());
            assert!(self.eng.offer(parts).is_none());
            self.maker = now;
        }
        self.eng.render(s, self.at, 512, &mut self.out);
        self.at += 512;
        self.back = offers();
        self.eng.take_offered(&mut self.back);
        places(&self.eng).into_iter().filter(|p| p.1 > 0 && !known.contains(p)).collect()
    }

    /// The first blocks, which may still take memory.
    fn warm(&mut self, s: &Session) {
        for _ in 0..8 {
            self.render(s);
        }
        assert_eq!(self.block(s), [], "warmed up");
    }

    fn adopt_latent(&mut self, track: TrackId, slot: usize, n: usize) {
        let plugin = Box::new(Latent { inner: soundcraft_dsp::create("gain").unwrap(), n });
        self.eng.adopt(vec![PreparedInstance { track, slot, id: "clap:test.latent".into(), ch: 2, plugin }]);
    }
}

/// Stereo tracks with delay compensation, a bus and an aux on it.
fn session(tracks: usize) -> (Session, Vec<TrackId>, BusId) {
    let mut s = Session::default();
    s.edit.delay_compensation = true;
    let tracks = (0..tracks).map(|_| s.add_track(TrackKind::Audio, ChannelFormat::Stereo, None)).collect();
    let bus = s.add_bus("fx", ChannelFormat::Stereo);
    let aux = s.add_track(TrackKind::Aux, ChannelFormat::Stereo, None);
    s.track_mut(aux).unwrap().mixer.input = Route::Bus(bus);
    (s, tracks, bus)
}

fn path(name: &str, first_channel: u16) -> OutputPath {
    OutputPath { name: name.into(), first_channel, format: ChannelFormat::Stereo }
}

#[test]
fn a_send_to_the_main_mix_added_to_tracks_during_playback_takes_no_memory_there() {
    let (mut s, tracks, _) = session(3);
    let mut rt = Realtime::new(0);
    rt.warm(&s);
    for &t in &tracks {
        s.track_mut(t).unwrap().mixer.sends[0] = Some(SendSlot::new(Route::Main));
    }
    assert_eq!(rt.block(&s), []);
    for &t in &tracks {
        assert!(rt.eng.strips[&t].send_extra[0].has_room(2));
    }
}

#[test]
fn a_send_moved_from_a_bus_to_an_output_path_takes_no_memory_there() {
    let (mut s, tracks, bus) = session(1);
    s.outputs.push(path("Phones", 2));
    s.track_mut(tracks[0]).unwrap().mixer.sends[0] = Some(SendSlot::new(Route::Bus(bus)));
    let mut rt = Realtime::new(4);
    rt.warm(&s);
    s.track_mut(tracks[0]).unwrap().mixer.sends[0].as_mut().unwrap().target = Route::Hardware("Phones".into());
    assert_eq!(rt.block(&s), []);
}

/// A send's line goes back to the control thread with the send, and an undo brings one from there again.
#[test]
fn a_main_send_removed_and_put_back_hands_its_line_over_both_ways() {
    let (mut s, tracks, _) = session(1);
    s.track_mut(tracks[0]).unwrap().mixer.sends[3] = Some(SendSlot::new(Route::Main));
    let mut rt = Realtime::new(0);
    rt.warm(&s);
    let saved = s.track_mut(tracks[0]).unwrap().mixer.sends[3].take();
    assert_eq!(rt.block(&s), []);
    assert!(rt.eng.strips[&tracks[0]].send_extra[3].bufs.is_empty());
    assert_eq!(rt.back.iter().map(Parts::lines_back).sum::<usize>(), 1, "the line went back to the control thread");
    s.track_mut(tracks[0]).unwrap().mixer.sends[3] = saved;
    assert_eq!(rt.block(&s), []);
    assert!(rt.eng.strips[&tracks[0]].send_extra[3].has_room(2));
}

/// A send that moves to another slot takes its line from the control thread there too.
#[test]
fn a_main_send_moved_to_another_slot_takes_no_memory_there() {
    let (mut s, tracks, _) = session(1);
    s.track_mut(tracks[0]).unwrap().mixer.sends[0] = Some(SendSlot::new(Route::Main));
    let mut rt = Realtime::new(0);
    rt.warm(&s);
    let sends = &mut s.track_mut(tracks[0]).unwrap().mixer.sends;
    sends.swap(0, 1);
    assert_eq!(rt.block(&s), []);
    assert!(rt.eng.strips[&tracks[0]].send_extra[1].has_room(2));
}

#[test]
fn named_output_paths_created_during_playback_take_no_memory_there() {
    let (mut s, tracks, _) = session(2);
    let mut rt = Realtime::new(16);
    rt.warm(&s);
    for i in 0..6u16 {
        s.outputs.push(path(&format!("P{i}"), 2 * i));
        assert_eq!(rt.block(&s), [], "path {i} alone");
        s.track_mut(tracks[0]).unwrap().mixer.output = Route::Hardware(format!("P{i}"));
        assert_eq!(rt.block(&s), [], "path {i} played");
    }
}

/// An aux output and a send to a path on channels of its own wait for the master inserts, as the main mix does.
#[test]
fn an_aux_and_a_send_on_a_path_take_no_memory_there() {
    let (mut s, _, bus) = session(1);
    s.outputs.push(path("Main", 0));
    s.outputs.push(path("Alt", 2));
    let master = s.add_track(TrackKind::Master, ChannelFormat::Stereo, None);
    s.track_mut(master).unwrap().mixer.inserts[0] = Some(Insert::new("clap:test.latent"));
    let aux = s.add_track(TrackKind::Aux, ChannelFormat::Stereo, None);
    s.track_mut(aux).unwrap().mixer.input = Route::Bus(bus);
    let mut rt = Realtime::new(4);
    rt.adopt_latent(master, 0, 300);
    rt.warm(&s);
    s.track_mut(aux).unwrap().mixer.output = Route::Hardware("Alt".into());
    assert_eq!(rt.block(&s), [], "aux output");
    s.track_mut(aux).unwrap().mixer.sends[0] = Some(SendSlot::new(Route::Hardware("Alt".into())));
    assert_eq!(rt.block(&s), [], "aux send");
    assert!(rt.eng.strips[&aux].send_extra[0].len > 0, "the send waits for the master inserts");
}

/// Another session whose tracks have the ids of the engine's own: their strips stay, their sends' lines come from the
/// control thread.
#[test]
fn a_session_loaded_over_one_with_the_same_track_ids_takes_no_memory_there() {
    let (s, _, _) = session(1);
    let mut rt = Realtime::new(4);
    rt.warm(&s);
    let (mut next, tracks, bus) = session(4);
    next.outputs.push(path("Main", 0));
    next.outputs.push(path("Phones", 2));
    for &t in &tracks {
        let m = &mut next.track_mut(t).unwrap().mixer;
        m.sends[0] = Some(SendSlot::new(Route::Hardware("Phones".into())));
        m.sends[1] = Some(SendSlot::new(Route::Main));
        m.sends[2] = Some(SendSlot::new(Route::Bus(bus)));
        m.output = Route::Hardware("Phones".into());
    }
    assert!(rt.eng.strips.contains_key(&tracks[0]), "a track id the engine has");
    assert_eq!(rt.block(&next), []);
}

/// A send to a bus has no line: neither the first blocks of one added during playback nor a sync make it one.
#[test]
fn a_send_to_a_bus_added_during_playback_takes_no_memory_there() {
    let (mut s, tracks, bus) = session(3);
    let mut rt = Realtime::new(0);
    rt.warm(&s);
    for &t in &tracks {
        s.track_mut(t).unwrap().mixer.sends[0] = Some(SendSlot::new(Route::Bus(bus)));
    }
    for _ in 0..3 {
        assert_eq!(rt.block(&s), []);
    }
    assert!(rt.eng.strips[&tracks[0]].send_extra[0].bufs.is_empty());
}

/// A master latency past the room every line has: a track output and a send moved to a path during playback take
/// their lines, with room for that wait, from the control thread; a send to the main mix, which waits no master
/// latency, keeps the room it has.
#[test]
fn a_path_route_and_send_with_a_long_master_latency_take_no_memory_there() {
    let (mut s, tracks, _) = session(3);
    s.outputs.push(path("Main", 0));
    s.outputs.push(path("Phones", 2));
    let master = s.add_track(TrackKind::Master, ChannelFormat::Stereo, None);
    s.track_mut(master).unwrap().mixer.inserts[0] = Some(Insert::new("clap:test.latent"));
    let mut rt = Realtime::new(4);
    rt.adopt_latent(master, 0, 5000);
    rt.warm(&s);
    s.track_mut(tracks[0]).unwrap().mixer.output = Route::Hardware("Phones".into());
    assert_eq!(rt.block(&s), [], "a route to the path");
    assert_eq!(rt.eng.strips[&tracks[0]].out_extra.len, 5000, "the route waits for the master inserts");
    s.track_mut(tracks[1]).unwrap().mixer.sends[0] = Some(SendSlot::new(Route::Hardware("Phones".into())));
    assert_eq!(rt.block(&s), [], "a send to the path");
    assert_eq!(rt.eng.strips[&tracks[1]].send_extra[0].len, 5000, "the send waits for the master inserts");
    s.track_mut(tracks[2]).unwrap().mixer.sends[0] = Some(SendSlot::new(Route::Main));
    assert_eq!(rt.block(&s), [], "a send to the main mix");
    for _ in 0..3 {
        assert_eq!(rt.block(&s), [], "later blocks");
    }
}
