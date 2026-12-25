//! What the audio thread needs when a session's structure changes during playback (a track or a built-in plugin added,
//! another route), made ahead on the control thread.
//!
//! [`MixEngine::sync`] can make all of it itself, and offline it does. In realtime use that would take memory from the
//! system on the audio thread, and give it back there, which can wait for another thread. So the host keeps a
//! [`PartsMaker`] next to the engine and asks it for the [`Parts`] of each session it sends. The engine takes what it
//! needs out of them ([`MixEngine::offer`]) and puts what it no longer needs in, and the host drops them on its own
//! thread ([`MixEngine::take_offered`]).
//!
//! Parts are only an offer: what doesn't fit, or isn't there, `sync` makes as before.

use super::instances::{INSTRUMENT_SLOT, PreparedInstance, create_instance_for, is_third_party, made_outside};
use super::routing::{processing_order, structure_fingerprint};
use super::send_automation::SignalAge;
use super::strip::{BusBuf, DelayLine, PluginSlot, SlotRoom, Strip, room_for, strip_channels};
use super::{MAX_CHANNELS, MixEngine, StripMeter, main_channels};
use soundcraft_model::{Bus, BusId, Insert, Route, SendSlot, Session, TrackId};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The longest wait of a route or send to an output path in the engine's last block (the slowest aux return and the
/// master faders' inserts), shared with the control thread, which makes the lines for such waits ahead from it.
#[derive(Debug, Clone, Default)]
pub(crate) struct PathWait(Arc<AtomicUsize>);

impl PathWait {
    pub(crate) fn set(&self, wait: usize) {
        self.0.store(wait, Ordering::Relaxed);
    }
    fn get(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
    fn same(&self, other: &PathWait) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// What [`MixEngine::ensure_synced`] tells one session structure from another by.
pub(crate) type StructureKey = (usize, usize, usize);

pub(crate) fn structure_key(s: &Session) -> StructureKey {
    (structure_fingerprint(s), s.tracks.len(), s.busses.len())
}

/// The most offers an engine keeps until it synchronizes. It refuses one more, and makes those parts itself.
pub const MAX_OFFERS: usize = 16;

/// An empty vector with the room [`MixEngine::take_offered`] swaps in.
pub fn offers() -> Vec<Parts> {
    Vec::with_capacity(MAX_OFFERS)
}

/// Parts for one session, and room for what they replace.
pub struct Parts {
    key: StructureKey,
    order: Vec<usize>,
    /// The new tracks' strips and meters, without plugins.
    strips: Vec<(TrackId, Strip, StripMeter)>,
    busses: Vec<(BusId, BusBuf)>,
    /// New built-in plugins.
    slots: Vec<(TrackId, usize, PluginSlot)>,
    /// Room for the slots of the plugins the host makes ([`PreparedInstance`]).
    rooms: Vec<(TrackId, usize, SlotRoom)>,
    /// Delay lines for the send slots of the tracks the engine has that a send to the main mix or an output path now
    /// needs: (track, slot, line).
    lines: Vec<(TrackId, usize, DelayLine)>,
    /// Output delay lines with room for the path wait, for the tracks the engine has whose output now waits longer
    /// than their line has room for: (track, line).
    outs: Vec<(TrackId, DelayLine)>,
    /// The maker's [`PathWait`], which the engine takes on.
    wait: PathWait,
    larger: Option<Larger>,
    old_strips: Vec<Strip>,
    old_meters: Vec<StripMeter>,
    old_busses: Vec<BusBuf>,
    old_rooms: Vec<SlotRoom>,
    old_names: Vec<String>,
    old_lines: Vec<DelayLine>,
}

/// Larger versions of the engine's own tables, empty. After the swap: the ones they replaced.
struct Larger {
    strips: HashMap<TrackId, Strip>,
    meters: HashMap<TrackId, StripMeter>,
    busses: HashMap<BusId, BusBuf>,
    adopt: HashMap<(TrackId, usize), PreparedInstance>,
    work: Vec<(usize, Strip)>,
    solo_muted: Vec<bool>,
    aux_fed: Vec<BusId>,
}

/// Moves `map` into `larger` and swaps the two. Frees nothing, and allocates nothing when `larger` has the room.
pub fn swap_larger_map<K: Eq + std::hash::Hash, V>(map: &mut HashMap<K, V>, larger: &mut HashMap<K, V>) {
    if larger.is_empty() && larger.capacity() > map.capacity() {
        larger.extend(map.drain());
        std::mem::swap(map, larger);
    }
}

fn swap_larger_vec<T>(v: &mut Vec<T>, larger: &mut Vec<T>) {
    if larger.is_empty() && larger.capacity() > v.capacity() {
        larger.append(v);
        std::mem::swap(v, larger);
    }
}

/// Keeps `x` for the control thread to drop when one of the offers has room for it.
fn keep<T>(offers: &mut [Parts], x: T, list: impl Fn(&mut Parts) -> &mut Vec<T>) {
    if let Some(old) = offers.iter_mut().map(list).find(|v| v.len() < v.capacity()) {
        old.push(x);
    }
}

/// The offers an engine holds until its next `sync`, the latest last.
#[derive(Default)]
pub(crate) struct Offered {
    offers: Vec<Parts>,
    /// How many parts the engine had to make itself.
    pub(crate) made_here: usize,
}

impl Parts {
    /// The strip made ahead for track `t`.
    #[cfg(test)]
    pub(crate) fn strip(&self, t: TrackId) -> Option<&Strip> {
        self.strips.iter().find(|(track, ..)| *track == t).map(|(_, strip, _)| strip)
    }

    /// How many send lines the engine handed back in these parts.
    #[cfg(test)]
    pub(crate) fn lines_back(&self) -> usize {
        self.old_lines.len()
    }

    /// The [`crate::strip::place`] of the buffers these parts bring.
    #[cfg(test)]
    pub(crate) fn places(&self) -> Vec<(usize, usize)> {
        use crate::strip::place;
        let mut out: Vec<_> = self.strips.iter().flat_map(|(_, strip, meter)| strip.places().into_iter().chain([place(&meter.peaks)])).collect();
        out.push(place(&self.order));
        out.extend(self.busses.iter().flat_map(|(_, b)| b.buf.iter().map(place)));
        for line in self.lines.iter().map(|(_, _, line)| line).chain(self.outs.iter().map(|(_, line)| line)) {
            out.push(place(&line.bufs));
            out.extend(line.bufs.iter().map(place));
        }
        if let Some(l) = &self.larger {
            out.extend([place(&l.work), place(&l.aux_fed)]);
        }
        out
    }
}

impl Offered {
    fn take<T>(&mut self, list: impl Fn(&mut Parts) -> &mut Vec<T>, fits: impl Fn(&T) -> bool) -> Option<T> {
        self.offers.iter_mut().rev().find_map(|p| {
            let v = list(p);
            v.iter().position(&fits).map(|i| v.swap_remove(i))
        })
    }

    pub(crate) fn made_here(&mut self) {
        self.made_here = self.made_here.wrapping_add(1);
    }

    pub(crate) fn slot(&mut self, t: TrackId, idx: usize, id: &str, ch: usize) -> Option<PluginSlot> {
        self.take(|p| &mut p.slots, |(track, i, slot)| (*track, *i, slot.ch) == (t, idx, ch) && slot.id == id).map(|(_, _, slot)| slot)
    }

    pub(crate) fn room(&mut self, t: TrackId, idx: usize, id: &str) -> Option<SlotRoom> {
        self.take(|p| &mut p.rooms, |(track, i, room)| (*track, *i) == (t, idx) && room.id == id).map(|(_, _, room)| room)
    }

    pub(crate) fn strip(&mut self, t: TrackId) -> Option<(Strip, StripMeter)> {
        self.take(|p| &mut p.strips, |(track, ..)| *track == t).map(|(_, strip, meter)| (strip, meter))
    }

    pub(crate) fn line(&mut self, t: TrackId, slot: usize, ch: usize) -> Option<DelayLine> {
        self.take(|p| &mut p.lines, |(track, i, line)| (*track, *i) == (t, slot) && line.bufs.len() == ch).map(|(_, _, line)| line)
    }

    pub(crate) fn out_line(&mut self, t: TrackId, ch: usize) -> Option<DelayLine> {
        self.take(|p| &mut p.outs, |(track, line)| *track == t && line.bufs.len() == ch).map(|(_, line)| line)
    }

    pub(crate) fn bus(&mut self, id: BusId) -> Option<BusBuf> {
        self.take(|p| &mut p.busses, |(bus, _)| *bus == id).map(|(_, buf)| buf)
    }

    /// Swaps in the processing order worked out for `key`. False when there is none.
    pub(crate) fn order(&mut self, key: StructureKey, order: &mut Vec<usize>) -> bool {
        let Some(p) = self.offers.iter_mut().rev().find(|p| p.key == key) else { return false };
        std::mem::swap(&mut p.order, order);
        // It holds the order it replaced now.
        p.key = (usize::MAX, usize::MAX, usize::MAX);
        true
    }

    /// Room for [`MAX_OFFERS`], once.
    pub(crate) fn reserve(&mut self) {
        self.offers.reserve(MAX_OFFERS);
    }

    pub(crate) fn hand_back_room(&mut self, room: SlotRoom) {
        keep(&mut self.offers, room, |p| &mut p.old_rooms);
    }

    pub(crate) fn hand_back_name(&mut self, name: String) {
        keep(&mut self.offers, name, |p| &mut p.old_names);
    }

    pub(crate) fn hand_back_strip(&mut self, strip: Strip) {
        keep(&mut self.offers, strip, |p| &mut p.old_strips);
    }

    pub(crate) fn hand_back_meter(&mut self, meter: StripMeter) {
        keep(&mut self.offers, meter, |p| &mut p.old_meters);
    }

    pub(crate) fn hand_back_bus(&mut self, bus: BusBuf) {
        keep(&mut self.offers, bus, |p| &mut p.old_busses);
    }

    /// A send's delay line, unless it has no room to give back.
    pub(crate) fn hand_back_line(&mut self, line: DelayLine) {
        if !line.bufs.is_empty() {
            keep(&mut self.offers, line, |p| &mut p.old_lines);
        }
    }
}

impl MixEngine {
    /// Parts for the session the next render plays. Gives them back when the engine holds [`MAX_OFFERS`] already.
    /// Allocates and frees nothing.
    pub fn offer(&mut self, mut parts: Parts) -> Option<Parts> {
        if self.offered.offers.len() >= self.offered.offers.capacity() {
            return Some(parts);
        }
        // The engine reports its path wait where the control thread reads it; the one it had goes back.
        if !self.path_wait.same(&parts.wait) {
            std::mem::swap(&mut self.path_wait, &mut parts.wait);
        }
        if let Some(l) = &mut parts.larger {
            swap_larger_map(&mut self.strips, &mut l.strips);
            swap_larger_map(&mut self.meters, &mut l.meters);
            swap_larger_map(&mut self.busses, &mut l.busses);
            swap_larger_map(&mut self.adopt, &mut l.adopt);
            swap_larger_vec(&mut self.work, &mut l.work);
            swap_larger_vec(&mut self.solo_muted, &mut l.solo_muted);
            swap_larger_vec(&mut self.aux_fed, &mut l.aux_fed);
        }
        self.offered.offers.push(parts);
        None
    }

    /// Swaps the offers held, with everything they replaced, for the empty `room` ([`offers`]): call it after a sync,
    /// and drop them off the audio thread.
    pub fn take_offered(&mut self, room: &mut Vec<Parts>) {
        if room.is_empty() {
            std::mem::swap(&mut self.offered.offers, room);
        }
    }

    /// How many strips, plugins, buses and processing orders this engine made itself since it was made, because no offer
    /// had them. In realtime use each is memory taken on the audio thread.
    pub fn parts_made_here(&self) -> usize {
        self.offered.made_here
    }
}

/// The control thread's side: what the engine holds once it has synchronized to the last session sent.
#[derive(Debug, Clone, Default)]
pub struct PartsMaker {
    sample_rate: f32,
    key: StructureKey,
    tracks: HashMap<TrackId, usize>,
    slots: HashMap<(TrackId, usize), (String, usize)>,
    busses: HashMap<BusId, usize>,
    /// The send slots whose delay line the engine has, with its channels and the length of its rings.
    lines: HashMap<(TrackId, usize), (usize, usize)>,
    /// The length of the rings of the output delay line of each strip the engine has.
    outs: HashMap<TrackId, usize>,
    /// What the engine last reported of its path wait.
    wait: PathWait,
    room: Room,
}

/// How many of each the engine's tables have room for.
#[derive(Debug, Clone, Copy, Default)]
struct Room {
    tracks: usize,
    busses: usize,
    slots: usize,
}

impl Room {
    /// Room to replace `had` with when it is short of what is needed. Twice that: a table that is more than half full
    /// may grow when entries come and go.
    fn larger(had: usize, need: usize) -> usize {
        if need.saturating_mul(2) > had { need.saturating_mul(4).max(64) } else { had }
    }
}

impl PartsMaker {
    /// The channels of the track's strip.
    pub fn channels(&self, track: TrackId) -> usize {
        self.tracks.get(&track).copied().unwrap_or_default()
    }

    /// How many plugins the engine holds.
    pub fn plugins(&self) -> usize {
        self.slots.len()
    }

    /// The engine may not have taken the last parts' larger tables: the next ones bring them again.
    pub fn forget_room(&mut self) {
        self.room = Room::default();
    }

    /// What an engine at `sample_rate` and blocks of `max_block` needs to go on to `s`, with the plugins the host made
    /// for it, and this maker once `s` was sent. `None` when the structure stays the same, there are no such plugins,
    /// and none is to be taken out of service ([`MixEngine::unload`]).
    pub fn parts(
        &self,
        s: &Session,
        sample_rate: f32,
        max_block: usize,
        hosted: &[PreparedInstance],
        unload: &[(TrackId, usize)],
    ) -> Option<(Parts, PartsMaker)> {
        let key = structure_key(s);
        let same_engine = self.sample_rate.to_bits() == sample_rate.to_bits();
        if same_engine && key == self.key && hosted.is_empty() && unload.is_empty() {
            return None;
        }
        let fresh = PartsMaker::default();
        let had = if same_engine { self } else { &fresh };
        let mut now = PartsMaker { sample_rate, key, room: had.room, wait: self.wait.clone(), ..Default::default() };
        let (mut strips, mut slots, mut lines, mut outs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        // A route or send to a path may wait this long ([`MixEngine::route_wait`]): its line gets the room for it here,
        // not on the audio thread. A wait that grows during playback grows the lines there, as any latency past
        // the room every line has.
        let wait = self.wait.get();
        let room = room_for(wait);
        let main_ch = main_channels(s);
        let lfe = super::lfe_lowpass_hz(s) > 0.0;
        for t in &s.tracks {
            let ch = strip_channels(t, main_ch);
            now.tracks.insert(t.id, ch);
            if !had.tracks.contains_key(&t.id) {
                let mut strip = Strip::new();
                strip.make_room(ch, max_block);
                strip.out_extra.reserve_for(ch, wait);
                strip.plugins.resize_with(t.mixer.inserts.len(), || None);
                if lfe && !t.inactive {
                    strip.lfe.prepare(t.mixer.sends.len(), max_block);
                }
                // The lines of its sends that wait for the slowest path to the main mix or an output path.
                strip.send_extra.resize_with(t.mixer.sends.len(), DelayLine::default);
                for (line, send) in strip.send_extra.iter_mut().zip(&t.mixer.sends) {
                    if waits(send.as_ref()) {
                        line.reserve_for(ch, wait);
                    }
                }
                strips.push((t.id, strip, StripMeter { peaks: vec![0.0; ch], ..Default::default() }));
                now.outs.insert(t.id, room);
            } else {
                // A track the engine has whose output waits longer than its line has room for (or whose channels
                // changed): a line with the room.
                let known = had.outs.get(&t.id).copied().filter(|_| had.tracks.get(&t.id) == Some(&ch)).unwrap_or(0);
                if output_waits(&t.mixer.output) && known < room {
                    let mut line = DelayLine::default();
                    line.reserve_for(ch, wait);
                    outs.push((t.id, line));
                    now.outs.insert(t.id, room);
                } else {
                    now.outs.insert(t.id, known);
                }
            }
            for i in (0..t.mixer.sends.len()).filter(|&i| waits(t.mixer.sends.get(i).and_then(Option::as_ref))) {
                // A track the engine has, whose send got a line's target, whose channels changed, or whose line is
                // short of the path wait.
                let kept = had.lines.get(&(t.id, i)).filter(|(c, r)| *c == ch && *r >= room);
                if let Some(&kept) = kept.filter(|_| had.tracks.contains_key(&t.id)) {
                    now.lines.insert((t.id, i), kept);
                } else {
                    now.lines.insert((t.id, i), (ch, room));
                    if had.tracks.contains_key(&t.id) {
                        let mut line = DelayLine::default();
                        line.reserve_for(ch, wait);
                        lines.push((t.id, i, line));
                    }
                }
            }
            let inserts = t.mixer.inserts.iter().enumerate().filter_map(|(i, x)| Some((i, x.as_ref()?, ch)));
            for (idx, ins, ch) in inserts.chain(t.instrument.as_ref().map(|x| (INSTRUMENT_SLOT, x, ch.max(2)))) {
                let had_it = had.slots.get(&(t.id, idx)).is_some_and(|(id, c)| *id == ins.plugin && *c == ch);
                if !had_it
                    && built_in(idx, ins)
                    && let Some(made) = create_instance_for(&ins.plugin, None, sample_rate, max_block, ch, false)
                {
                    slots.push((t.id, idx, PluginSlot::new(ins.plugin.clone(), ch, made.plugin)));
                }
                now.slots.insert((t.id, idx), (ins.plugin.clone(), ch));
            }
        }
        for b in &s.busses {
            now.busses.insert(b.id, bus_channels(b));
        }
        let busses = s.busses.iter().filter(|b| had.busses.get(&b.id) != Some(&bus_channels(b))).map(|b| (b.id, new_bus(b, max_block))).collect();
        // Every slot can go in one change.
        let going = had.slots.len().saturating_add(now.slots.len());
        now.room = Room {
            tracks: Room::larger(had.room.tracks, now.tracks.len()),
            busses: Room::larger(had.room.busses, now.busses.len().saturating_add(had.busses.len())),
            slots: Room::larger(had.room.slots, now.slots.len()),
        };
        let larger = Larger::new(had.room, now.room);
        let parts = Parts {
            key,
            order: processing_order(s),
            strips,
            busses,
            slots,
            rooms: hosted.iter().map(|p| (p.track, p.slot, SlotRoom::new(p.id.clone(), p.plugin.as_ref()))).collect(),
            // Each line the engine has can go, or be replaced.
            old_lines: Vec::with_capacity(had.lines.len().saturating_add(had.outs.len()).saturating_add(lines.len()).saturating_add(outs.len())),
            lines,
            outs,
            wait: self.wait.clone(),
            larger,
            old_strips: Vec::with_capacity(had.tracks.len()),
            old_meters: Vec::with_capacity(had.tracks.len()),
            old_busses: Vec::with_capacity(had.busses.len()),
            old_rooms: Vec::with_capacity(going),
            // One goes when its slot is taken over or out of service, one when it is placed.
            old_names: Vec::with_capacity(hosted.len().saturating_add(unload.len())),
        };
        Some((parts, now))
    }
}

/// Whether a send has a delay line of its own: one to the main mix or an output path, which waits as a track output there does.
pub(crate) fn waits(send: Option<&SendSlot>) -> bool {
    send.is_some_and(|x| matches!(x.target, Route::Main | Route::Hardware(_)))
}

/// Whether a track output waits for delay compensation ([`MixEngine::route_wait`]), so its line may need room past
/// what every line has.
fn output_waits(route: &Route) -> bool {
    matches!(route, Route::Main | Route::Bus(_) | Route::Hardware(_))
}

/// Whether `sync` makes this insert's plugin itself in realtime use.
fn built_in(idx: usize, ins: &Insert) -> bool {
    !is_third_party(&ins.plugin) && (idx == INSTRUMENT_SLOT || !made_outside(ins))
}

pub(crate) fn bus_channels(b: &Bus) -> usize {
    b.format.channels().clamp(1, MAX_CHANNELS)
}

pub(crate) fn new_bus(b: &Bus, max_block: usize) -> BusBuf {
    BusBuf { fmt: b.format, buf: vec![vec![0.0; max_block]; bus_channels(b)], age: SignalAge::Empty }
}

impl Larger {
    /// The tables whose room grows from `had` to `room`; the others stay without any.
    fn new(had: Room, room: Room) -> Option<Self> {
        let grown = |had: usize, room: usize| if room > had { room } else { 0 };
        let (tracks, busses, slots) = (grown(had.tracks, room.tracks), grown(had.busses, room.busses), grown(had.slots, room.slots));
        (tracks > 0 || busses > 0 || slots > 0).then(|| Larger {
            strips: HashMap::with_capacity(tracks),
            meters: HashMap::with_capacity(tracks),
            busses: HashMap::with_capacity(busses),
            adopt: HashMap::with_capacity(slots),
            work: Vec::with_capacity(tracks),
            solo_muted: Vec::with_capacity(tracks),
            aux_fed: Vec::with_capacity(busses),
        })
    }
}
