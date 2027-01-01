//! Observe BLAS turnover without retaining geometry or reading GPU data.
//! The existing taken lock orders address lifetimes. No diagnostic value is
//! used to pick a build, allocation, barrier, shader or pipeline.
use super::{ALLOW_UPDATE, Geometry, SMALL_HEAD, Sum};
use std::hash::Hasher;

const SLOTS: usize = 8192;
const HORIZON: u64 = 120;

#[derive(Clone, Copy, Default, Debug)]
pub(in crate::render) struct Key {
    id: u64,
    version: u64,
    record: usize,
}

#[derive(Clone, Copy)]
pub(in crate::render) enum Event {
    Skip,
    Full,
    Static(Key, bool),
}

// CPU description and source pages only. A matching stamp is evidence,
// not proof of identical vertex data. Never print raw addresses.
// Bound extra page probes even on very large or unusual meshes.
pub(in crate::render) fn identify(
    record: usize, file: bool, flags: u32, geoms: &[Geometry],
    mut stamp: impl FnMut(u64, u64) -> Option<u64>,
) -> Event {
    if flags & ALLOW_UPDATE != 0 || geoms.is_empty() || geoms.len() > 32 {
        return Event::Full;
    }
    let mut id = Sum::default();
    id.write_u32(flags);
    id.write_u8(u8::from(file));
    id.write_usize(geoms.len());
    let mut version = Sum::default();
    let mut reliable = true;
    let mut pages = 64u64;
    for g in geoms {
        if !g.of_triangles() || g.transform() != 0 || g.counts().1 == 0 { return Event::Full; }
        for word in g.0 { id.write_u64(word); }
        let [indices, corners] = g.bytes();
        let head = if g.small() { SMALL_HEAD } else { 0 };
        let Some(start) = g.corners_at().checked_sub(head) else { return Event::Full };
        if corners == 0 { return Event::Full; }
        for (addr, len) in [(g.numbers_at(), indices), (start, corners + head)] {
            if len == 0 || !reliable { continue; }
            let count = ((addr & 65535) + len).div_ceil(65536);
            if count > pages {
                reliable = false;
                continue;
            }
            pages -= count;
            if let Some(value) = stamp(addr, len) {
                version.write_u64(value);
            } else {
                reliable = false;
            }
        }
    }
    Event::Static(Key { id: id.finish().max(1), version: if reliable { version.finish().max(1) } else { 0 }, record }, file)
}

#[derive(Default, Clone, Copy)]
struct Release {
    key: Key,
    frame: u64,
    piece: bool,
}

#[derive(Default, Debug)]
pub(super) struct Window {
    full: u64,
    eligible: u64,
    stamped: u64,
    same: u64,
    fast: u64,
    next: u64,
    file: u64,
    piece: u64,
    record: u64,
    late: u64,
    weak: u64,
    changed: u64,
    peak: u64,
    hot_frames: u64,
    piece_peak: u64,
    denied: u64,
    denied_bytes: u64,
    collisions: u64,
    replaced: u64,
    returns: u64,
}

impl Window {
    pub(super) fn line(&self, frame: u64) -> String {
        format!(" v26_blas=1 v26_blas_frame={frame} v26_blas_full={} v26_blas_eligible={} v26_blas_stamped={} v26_blas_same={} \
            v26_blas_fast={} v26_blas_next={} v26_blas_file={} v26_blas_piece={} v26_blas_late={} v26_blas_weak={} \
            v26_blas_changed={} v26_blas_peak={} v26_blas_hot_frames={} v26_blas_piece_peak_bytes={} v26_blas_denied={} \
            v26_blas_denied_bytes={} v26_blas_collisions={} v26_blas_record={} v26_blas_replaced={} v26_blas_returns={}",
            self.full, self.eligible, self.stamped, self.same, self.fast, self.next, self.file, self.piece, self.late, self.weak,
            self.changed, self.peak, self.hot_frames, self.piece_peak, self.denied, self.denied_bytes, self.collisions,
            self.record, self.replaced, self.returns)
    }
}

pub(super) struct Probe {
    slots: Box<[Release]>,
    live: u64,
    last: u64,
    hits: u64,
    window: Window,
}

impl Probe {
    pub(super) fn new() -> Self {
        Self { slots: vec![Release::default(); SLOTS].into_boxed_slice(), live: 0, last: 0, hits: 0, window: Window::default() }
    }

    pub(super) fn denied(&mut self, bytes: u64) {
        self.window.denied += 1;
        self.window.denied_bytes = self.window.denied_bytes.saturating_add(bytes);
    }

    pub(super) fn add_piece(&mut self, bytes: u64) {
        self.live = self.live.saturating_add(bytes);
        self.window.piece_peak = self.window.piece_peak.max(self.live);
    }

    pub(super) fn release(&mut self, key: Key, now: u64, piece: bool, bytes: u64, replaced: bool) {
        if piece { self.live = self.live.saturating_sub(bytes); }
        if key.id == 0 { return; }
        self.window.returns += 1;
        self.window.replaced += u64::from(replaced);
        let slot = &mut self.slots[key.id as usize % SLOTS];
        if slot.key.id != 0 && slot.key.id != key.id && now.saturating_sub(slot.frame) <= HORIZON {
            self.window.collisions += 1;
        }
        *slot = Release { key, frame: now, piece };
    }

    pub(super) fn build(&mut self, event: Event, now: u64, piece: bool) -> Key {
        let w = &mut self.window;
        if matches!(event, Event::Skip) { return Key::default(); }
        w.full += 1;
        let Event::Static(key, file) = event else { return Key::default() };
        w.eligible += 1;
        w.stamped += u64::from(key.version != 0);
        let slot = &mut self.slots[key.id as usize % SLOTS];
        if slot.key.id != key.id { return key; }
        // Each recorded release can be matched at most once.
        let old = std::mem::take(slot);
        let Some(age) = now.checked_sub(old.frame) else { return key };
        if age > HORIZON { return key; }
        if key.version == 0 || old.key.version == 0 {
            w.weak += u64::from((1..=8).contains(&age));
        } else if key.version != old.key.version {
            w.changed += 1;
        } else if age == 0 {
            w.same += 1;
        } else if age <= 8 {
            w.fast += 1;
            w.next += u64::from(age == 1);
            w.file += u64::from(file);
            w.piece += u64::from(piece && old.piece);
            w.record += u64::from(key.record != 0 && old.key.record == key.record);
            if self.last != now { self.last = now; self.hits = 0; }
            self.hits += 1;
            w.peak = w.peak.max(self.hits);
            w.hot_frames += u64::from(self.hits == 8);
        } else {
            w.late += 1;
        }
        key
    }

    pub(super) fn report(&mut self) -> Window {
        let old = std::mem::take(&mut self.window);
        self.window.piece_peak = self.live;
        self.hits = 0;
        old
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(id: u64, version: u64) -> Event {
        Event::Static(Key { id, version, record: 71 }, false)
    }

    #[test]
    fn v26_blas_only_strong_matches_after_a_release_count_once() {
        let mut p = Probe::new();
        for (id, age, version) in [(1,0,9), (2,1,9), (3,8,9), (4,9,9), (5,120,9), (6,121,9), (7,2,0), (8,2,8)] {
            let key = p.build(event(id,9), 1,true);
            p.release(key, 2, true, 0,false);
            p.build(event(id,version), 2+age,true);
            p.build(event(id,version), 2+age,true);
        }
        let w = p.report();
        assert_eq!((w.same,w.next,w.fast,w.late,w.weak,w.changed), (1,1,2,2,1,1));
        assert_eq!((w.piece,w.record,w.file), (2,2,0));
        assert_eq!(p.report().fast, 0);
    }

    #[test]
    fn v26_blas_windows_keep_releases_track_pressure_and_bound_collisions() {
        let mut p = Probe::new();
        p.add_piece(1200);
        for id in 1..=10 {
            let k = p.build(event(id,1), 0,true);
            p.release(k, 0,true,100,false);
        }
        let other = p.build(event(1+SLOTS as u64,1), 0,false);
        p.release(other, 0,false,0,true);
        p.denied(4096);
        let w = p.report();
        assert_eq!((w.piece_peak,w.denied_bytes,w.denied,w.replaced,w.collisions), (1200,4096,1,1,1));
        for id in 1..=10 { p.build(event(id,1), 1,true); }
        let w = p.report();
        assert_eq!((w.piece_peak,w.peak,w.hot_frames,w.fast), (200,9,1,9));
        assert_eq!(p.report().denied, 0);
    }

    #[test]
    fn v26_blas_sources_include_locations_and_write_stamps_not_sizes_alone() {
        let g = Geometry([0,0,0,3<<32,0,0x10000,12]);
        let make = |g, version| identify(1,false,0,&[g],|_,_| version);
        let mut p = Probe::new();
        let k = p.build(make(g,Some(3)),1,false);
        assert!(k.id != 0 && k.version != 0);
        p.release(k,1,false,0,false);
        let mut moved = g;
        moved.0[5] += 65536;
        p.build(make(moved,Some(3)),2,false);
        p.build(make(g,Some(4)),2,false);
        p.build(identify(1,false,ALLOW_UPDATE,&[g],|_,_| panic!()),3,false);
        p.build(Event::Skip,3,false);
        p.build(make(g,None),3,false);
        let w = p.report();
        assert_eq!((w.full,w.eligible,w.stamped,w.fast,w.changed), (5,4,3,0,1));
    }
}
