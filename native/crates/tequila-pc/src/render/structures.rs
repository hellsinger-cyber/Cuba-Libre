//! The recorder's part of [`super::super::rays`]: structures are built, brought up to date, made smaller, and bound.
use super::super::rays::{self, ALLOW_COMPACTION, ALLOW_UPDATE, Built, Geometry, Inputs, NOWHERE, PACKED_HEAD, Program as Step, SMALL_HEAD, TOP, scratch};
use super::super::records;
use super::*;

/// Threads of a group of our programs, and what one thread of the unpacking of triangles does.
const THREADS: u32 = 64;
const TRIANGLES_A_THREAD: u32 = 2;

/// Memory of the card's for what lies between the engine's data and a structure: unpacked triangles and corners, the builder's own notes, and
/// the sizes structures can be made smaller to. What one build wrote there is of no use to the next.
pub(super) struct Bench {
    buffer: ID3D12Resource,
    va: u64,
    bytes: u64,
    used: u64,
    ticket: scratch::Ticket,
    splits: scratch::SplitHistory,
}

/// A structure the engine wants built.
struct Job {
    of: Inputs,
    to: u64,
    /// It is there already and its corners moved.
    again: bool,
    /// The engine's buffer that takes the size it can be made smaller to (0: none).
    size_to: usize,
    of_file: bool,
    record: usize,
}

/// One of our programs, with what it reads and writes.
struct Run {
    step: Step,
    words: Vec<u32>,
    from: [u64; 2],
    to: u64,
    /// The second thing it writes, if it does.
    beside: u64,
    groups: u32,
}

/// Bytes of the engine's that a build reads as they are: from which title address, to where on the bench, how many.
struct Taken {
    from: u64,
    to: u64,
    len: u64,
}

/// Builds that can run beside each other, and what has to run before them.
#[derive(Default)]
struct Batch {
    /// Its builds may run apart ([`Recorder::goes_apart`]): all they read is on the bench.
    apart: bool,
    small_first: bool,
    taken: Vec<Taken>,
    unpacking: Vec<Run>,
    last_unpack: [Option<(usize, u64)>; 2],
    // R14: a bounded second chance for A/B/A. Zero size means empty. No
    // allocation, no references across batches and no additional GPU storage.
    extended: bool,
    older: [[(usize, u64); 8]; 2],
    nonadjacent: u64,
    nonadjacent_bytes: u64,
    // R15: only producers displaced from the address hints above. Each entry
    // is an index and a byte count. Zero bytes denotes an empty slot.
    keep_displaced: bool,
    // v1.8: a second way for collisions. Only immutable unpacking indices
    // survive here, never a GPU address or a reference to another batch.
    spare: bool,
    // v2.5 adds a bounded victim slot. The third index is looked up only after
    // both previous candidates miss. All three are local to this batch.
    displaced: [[[(u32, u32); 3]; 32]; 2],
    third: bool,
    third_unpacks: u64,
    third_bytes: u64,
    recovered: u64,
    recovered_bytes: u64,
    spare_unpacks: u64,
    spare_bytes: u64,
    corner_prefixes: bool,
    prefix_unpacks: u64,
    prefix_bytes: u64,
    shared_unpacks: u64,
    shared_bytes: u64,
    /// What reads the same as the builds.
    beside: Vec<Run>,
    builds: Vec<Build>,
}

fn extended_unpacks() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let automatic = cfg!(test) || super::super::card::get().is_some_and(|c| c.vendor == super::super::driver_profile::NVIDIA);
        let on = std::env::var("TEQUILA_R14_DXR_REUSE").map_or(automatic, |s| matches!(s.trim(), "1" | "on" | "true" | "yes"));
        tracing::info!("Private R21: nonadjacent DXR geometry reuse within a batch = {on} (TEQUILA_R14_DXR_REUSE)");
        on
    })
}

fn keep_displaced() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = extended_unpacks() && std::env::var("TEQUILA_R15_DXR_REUSE").map_or(true, |s| matches!(s.trim(), "1" | "on" | "true" | "yes"));
        tracing::info!("Private R21: displaced DXR geometry reuse within a batch = {on} (TEQUILA_R15_DXR_REUSE)");
        on
    })
}

fn corner_prefixes() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| keep_displaced() && super::super::dlss_inputs::says("TEQUILA_R17_DXR_PREFIX"))
}

fn spare_unpacks() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = keep_displaced() && super::super::dlss_inputs::says("CUBA_V18_DXR_REUSE");
        tracing::info!("Cuba Libre 1.8: second DXR geometry slot within a batch = {on} (CUBA_V18_DXR_REUSE)");
        on
    })
}

fn third_unpack_slot() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| spare_unpacks() && std::env::var("CUBA_V25_DXR_REUSE").map_or(true, |s| s.trim() != "0"))
}

impl Batch {
    fn take_finished(&mut self) -> Self {
        let next = Self {
            apart: self.apart, extended: self.extended, keep_displaced: self.keep_displaced,
            spare: self.spare, third: self.third, corner_prefixes: self.corner_prefixes, ..Default::default()
        };
        std::mem::replace(self, next)
    }

    fn bucket(from: u64) -> usize {
        // A hint only: never let a collision decide equality.
        (from.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 61) as usize
    }

    fn displaced_bucket(from: u64, words: &[u32]) -> usize {
        // Different counts or offsets at the same aligned address collide in
        // the first table. Mix those in here. Both tables require full equality.
        let key = (from >> 4) ^ (u64::from(words[0]) << 32) ^ (u64::from(words[1]) << 28) ^ u64::from(words[3]);
        (key.wrapping_mul(0xd6e8_feb8_6659_fd93) >> 59) as usize
    }

    fn remember(&mut self, slot: usize, index: usize, bytes: u64) {
        if let Some((old, size)) = self.last_unpack[slot].replace((index, bytes))
            && self.extended
        {
            let key = Self::bucket(self.unpacking[old].from[0]);
            let (i, len) = self.older[slot][key];
            if self.keep_displaced && len != 0 && i != old
                && let (Ok(n), Ok(bytes)) = (u32::try_from(i), u32::try_from(len))
            {
                let p = &self.unpacking[i];
                let ways = &mut self.displaced[slot][Self::displaced_bucket(p.from[0], &p.words)];
                if self.spare {
                    if self.third { ways[2] = ways[1]; }
                    ways[1] = ways[0];
                }
                ways[0] = (n, bytes);
            }
            self.older[slot][key] = (old, size);
        }
    }

    fn previous(&mut self, slot: usize, step: Step, from: u64, words: &[u32; 5], bytes: u64, groups: u32) -> Option<u64> {
        let last = self.last_unpack[slot]?;
        let matching = |(index, size): (usize, u64)| {
            if size != bytes || size == 0 { return None; }
            let p = &self.unpacking[index];
            (p.step == step && p.from == [from; 2] && p.groups == groups && p.words == *words).then_some(p.to)
        };
        if let Some(to) = matching(last) {
            self.shared_unpacks += 1;
            self.shared_bytes += bytes;
            return Some(to);
        }
        if !self.extended { return None; }
        let key = Self::bucket(from);
        let older = self.older[slot][key];
        if let Some(to) = matching(older) {
            // Remove before promotion. Otherwise remember can demote this
            // same producer into a slot needed by an unrelated geometry.
            if self.spare {
                self.older[slot][key] = (0, 0);
            }
            self.remember(slot, older.0, bytes);
            self.nonadjacent += 1;
            self.nonadjacent_bytes += bytes;
            return Some(to);
        }
        if !self.keep_displaced { return None; }
        let ways = &mut self.displaced[slot][Self::displaced_bucket(from, words)];
        let [(first, a), (second, b), (third, c)] = *ways;
        // Full producer equality is mandatory even on a double hash hit.
        // Remove the hit first: remember may need this same bucket again.
        let (index, to) = if let Some(to) = matching((first as usize, u64::from(a))) {
            if self.spare {
                *ways = [ways[1], ways[2], (0, 0)];
            }
            self.recovered += 1;
            self.recovered_bytes += bytes;
            (first, to)
        } else if self.spare && let Some(to) = matching((second as usize, u64::from(b))) {
            ways[1] = ways[2];
            ways[2] = (0, 0);
            self.spare_unpacks += 1;
            self.spare_bytes += bytes;
            (second, to)
        } else if self.third && self.spare && c != 0 {
            let to = matching((third as usize, u64::from(c)))?;
            ways[2] = (0, 0);
            self.third_unpacks += 1;
            self.third_bytes += bytes;
            (third, to)
        } else {
            return None;
        };
        self.remember(slot, index as usize, bytes);
        Some(to)
    }

    // rays.hlsl::corners uses count only for the id.x >= count guard. Thread
    // i always decodes the same point to byte 12*i. After an exact miss a
    // shorter view can read a longer producer's prefix, never the reverse.
    // No dispatch is resized, and each BLAS and Positions keeps its own count.
    fn corner_prefix(&mut self, from: u64, words: &[u32; 5], bytes: u64, groups: u32) -> Option<u64> {
        let last = self.last_unpack[1]?;
        let [count, offset, end, stride, _] = *words;
        if count == 0 || from == 0 || stride < 8 || groups != count.div_ceil(THREADS) || bytes < 12 * u64::from(count) {
            return None;
        }
        for (index, size) in [last, self.older[1][Self::bucket(from)]] {
            if size < bytes { continue; }
            let p = &self.unpacking[index];
            if p.step != Step::Corners || p.from != [from; 2] || p.beside != 0
                || p.words.len() != 5 || p.words[1..] != words[1..]
            {
                continue;
            }
            let old = p.words[0];
            if old <= count || p.groups != old.div_ceil(THREADS) || p.groups > 65535 || size < 12 * u64::from(old)
                || u64::from(offset) + SMALL_HEAD + u64::from(old - 1) * u64::from(stride) + 8 > u64::from(end)
            {
                continue;
            }
            self.prefix_unpacks += 1;
            self.prefix_bytes += bytes;
            return Some(p.to);
        }
        None
    }
}

#[test]
fn r17_corner_prefix_requires_complete_matching_inputs_in_one_batch() {
    let source = 0x8100;
    let words = [3, 4, 1024, 8, 0];
    let mut batch = Batch { extended: true, ..Default::default() };
    for (i, from) in [source, source + 1024].into_iter().enumerate() {
        batch.remember(1, i, 1024);
        batch.unpacking.push(Run {
            step: Step::Corners, words: vec![66, 4, 1024, 8, 0], from: [from; 2], to: (i as u64 + 1) * 1024, beside: 0, groups: 2,
        });
    }
    // The older producer has another thread group. All its first three
    // points were produced, but changing even one input rules out sharing.
    assert_eq!(batch.corner_prefix(source, &words, 256, 1), Some(1024));
    for i in 1..5 {
        let mut other = words;
        other[i] += 1;
        assert_eq!(batch.corner_prefix(source, &other, 256, 1), None);
    }
    assert_eq!(batch.corner_prefix(source + 16, &words, 256, 1), None);
    assert_eq!(batch.corner_prefix(source, &words, 256, 2), None);
    // Both would round to 1024 bytes. Padding cannot provide another point.
    assert_eq!(batch.corner_prefix(source, &[67, 4, 1024, 8, 0], 1024, 2), None);
    batch.unpacking[0].groups = 1;
    assert_eq!(batch.corner_prefix(source, &words, 256, 1), None);
    batch.unpacking[0].groups = 2;
    batch.unpacking[0].step = Step::Triangles;
    assert_eq!(batch.corner_prefix(source, &words, 256, 1), None);
    assert_eq!((batch.prefix_unpacks, batch.prefix_bytes), (1, 256));
    assert_eq!(Batch::default().corner_prefix(source, &words, 256, 1), None);
}

#[test]
fn r14_unpack_hits_require_all_inputs_and_stay_inside_the_batch() {
    let words = [12, 4, 1024, 30, 0];
    let a = 0x8100;
    let b = (a + 16..).step_by(16).find(|&x| Batch::bucket(x) == Batch::bucket(a)).unwrap();
    for extended in [false, true] {
        let mut batch = Batch { extended, ..Default::default() };
        for (from, to) in [(a, 256), (b, 512)] {
            batch.remember(0, batch.unpacking.len(), 256);
            batch.unpacking.push(Run { step: Step::Triangles, words: words.to_vec(), from: [from; 2], to, beside: 0, groups: 1 });
        }
        let step = Step::Triangles;
        // Even a collision with the same constants and dispatch size cannot
        // return B for A. Neither the title address nor its bytes are a stamp.
        for i in 0..5 {
            let mut other = words;
            other[i] += 1;
            assert_eq!(batch.previous(0, step, a, &other, 256, 1), None);
        }
        assert_eq!(batch.previous(0, Step::Corners, a, &words, 256, 1), None);
        assert_eq!(batch.previous(0, step, a, &words, 512, 1), None);
        assert_eq!(batch.previous(0, step, a, &words, 256, 2), None);
        assert_eq!(batch.previous(0, step, b, &words, 256, 1), Some(512));
        assert_eq!(batch.previous(0, step, a, &words, 256, 1), extended.then_some(256));
        assert_eq!(batch.previous(0, step, b, &words, 256, 1), Some(512));
        assert_eq!(batch.nonadjacent, if extended { 2 } else { 0 });
        let mut next = Batch { extended, ..Default::default() };
        assert_eq!(next.previous(0, step, a, &words, 256, 1), None);
    }
}

#[test]
fn r15_displaced_unpacks_require_exact_inputs_even_when_both_hashes_collide() {
    let a = 0x8100;
    let words = [12, 4, 1024, 30, 0];
    let bucket = |x| (Batch::bucket(x), Batch::displaced_bucket(x, &words));
    let other = (a + 16..).step_by(16).find(|&x| bucket(x) == bucket(a)).unwrap();
    for keep_displaced in [false, true] {
        let mut batch = Batch { extended: true, keep_displaced, ..Default::default() };
        let step = Step::Triangles;
        // A,B,C all collide in the R14 table. Only A was displaced.
        for (i, count) in [12, 13, 14].into_iter().enumerate() {
            let mut input = words;
            input[0] = count;
            batch.remember(0, i, 256);
            batch.unpacking.push(Run { step, words: input.to_vec(), from: [a; 2], to: (i as u64 + 1) * 256, beside: 0, groups: 1 });
        }
        assert_eq!(batch.previous(0, step, other, &words, 256, 1), None);
        for i in [1, 2, 3, 4] {
            let mut changed = words;
            changed[i] += 1;
            assert_eq!(batch.previous(0, step, a, &changed, 256, 1), None);
        }
        assert_eq!(batch.previous(0, Step::Corners, a, &words, 256, 1), None);
        assert_eq!(batch.previous(0, step, a, &words, 512, 1), None);
        assert_eq!(batch.previous(0, step, a, &words, 256, 2), None);
        assert_eq!(batch.previous(0, step, a, &words, 256, 1), keep_displaced.then_some(256));
        assert_eq!(batch.recovered, u64::from(keep_displaced));
        if keep_displaced {
            assert_eq!(batch.previous(0, step, a, &words, 256, 1), Some(256));
            assert_eq!((batch.shared_unpacks, batch.recovered_bytes), (1, 256));
        }
    }
}

#[cfg(test)]
mod v18_tests {
    use super::*;

    // Five 16-byte aligned, distinct sources with identical R14 and R15 hashes.
    const SOURCES: [u64; 5] = [0x8100, 0xab10, 0xaf90, 0xb260, 0xb6e0];
    const WORDS: [u32; 5] = [12, 4, 1024, 30, 0];

    fn fill(batch: &mut Batch, n: usize) {
        for (i, &from) in SOURCES[..n].iter().enumerate() {
            assert_eq!(Batch::bucket(from), Batch::bucket(SOURCES[0]));
            assert_eq!(Batch::displaced_bucket(from, &WORDS), Batch::displaced_bucket(SOURCES[0], &WORDS));
            batch.remember(0, i, 256);
            batch.unpacking.push(Run {
                step: Step::Triangles, words: WORDS.to_vec(), from: [from; 2], to: (i as u64 + 1) * 256, beside: 0, groups: 1,
            });
        }
    }

    fn lookup(batch: &mut Batch, i: usize) -> Option<u64> {
        batch.previous(0, Step::Triangles, SOURCES[i], &WORDS, 256, 1)
    }

    #[test]
    fn v25_reuses_only_exact_geometry_after_a_double_collision() {
        for third in [false, true] {
            let mut batch = Batch { extended: true, keep_displaced: true, spare: true, third, ..Default::default() };
            fill(&mut batch, 5);
            let from = SOURCES[0];
            for i in 0..5 {
                let mut changed = WORDS;
                changed[i] ^= 1;
                assert_eq!(batch.previous(0, Step::Triangles, from, &changed, 256, 1), None);
            }
            assert_eq!(batch.previous(0, Step::Corners, from, &WORDS, 256, 1), None);
            assert_eq!(batch.previous(0, Step::Triangles, from, &WORDS, 512, 1), None);
            assert_eq!(batch.previous(0, Step::Triangles, from, &WORDS, 256, 2), None);
            batch.unpacking[0].from[1] += 16;
            assert_eq!(lookup(&mut batch, 0), None);
            batch.unpacking[0].from[1] = from;
            assert_eq!(lookup(&mut batch, 0), third.then_some(256));
            assert_eq!((batch.third_unpacks, batch.third_bytes), if third { (1, 256) } else { (0, 0) });
            if third {
                for i in [3, 2, 4, 1, 0, 1, 4, 2, 0, 3] {
                    assert_eq!(lookup(&mut batch, i), Some((i as u64 + 1) * 256));
                }
            }
            let done = batch.take_finished();
            assert_eq!(done.unpacking.len(), 5);
            assert_eq!((batch.third_unpacks, batch.third_bytes), (0, 0));
            assert_eq!(batch.third, third);
            fill(&mut batch, 1);
            for i in 1..5 { assert_eq!(lookup(&mut batch, i), None); }
        }
    }

    #[test]
    fn v18_dxr_collision_promotions_leave_both_other_producers_intact() {
        let mut batch = Batch { extended: true, keep_displaced: true, spare: true, ..Default::default() };
        fill(&mut batch, 4);
        // D most recent, C older, B and A displaced. Promoting C must not evict A.
        assert_eq!(lookup(&mut batch, 2), Some(768));
        assert_eq!(lookup(&mut batch, 0), Some(256));
        assert_eq!(lookup(&mut batch, 3), Some(1024));
        assert_eq!(lookup(&mut batch, 1), Some(512));
        assert_eq!(lookup(&mut batch, 1), Some(512));
        assert_eq!((batch.nonadjacent, batch.shared_unpacks), (1, 1));
        assert_eq!((batch.recovered, batch.recovered_bytes), (1, 256));
        assert_eq!((batch.spare_unpacks, batch.spare_bytes), (2, 512));
        let done = batch.take_finished();
        assert_eq!(done.unpacking.len(), 4);
        assert!(batch.extended && batch.keep_displaced && batch.spare);
        assert_eq!((batch.spare_unpacks, batch.spare_bytes), (0, 0));
        fill(&mut batch, 1);
        assert_eq!(lookup(&mut batch, 1), None);
        assert_eq!(lookup(&mut batch, 2), None);
        assert_eq!(lookup(&mut batch, 3), None);
    }

    #[test]
    fn v18_dxr_spare_is_bounded_and_requires_an_exact_match() {
        for spare in [false, true] {
            let mut batch = Batch { extended: true, keep_displaced: true, spare, ..Default::default() };
            fill(&mut batch, 5);
            let from = SOURCES[1];
            assert_eq!(lookup(&mut batch, 0), None, "A has fallen out of both ways");
            for i in 0..5 {
                let mut other = WORDS;
                other[i] += 1;
                assert_eq!(batch.previous(0, Step::Triangles, from, &other, 256, 1), None);
            }
            assert_eq!(batch.previous(0, Step::Corners, from, &WORDS, 256, 1), None);
            assert_eq!(batch.previous(0, Step::Triangles, from, &WORDS, 512, 1), None);
            assert_eq!(batch.previous(0, Step::Triangles, from, &WORDS, 256, 2), None);
            batch.unpacking[1].from[1] += 16;
            assert_eq!(lookup(&mut batch, 1), None);
            batch.unpacking[1].from[1] = from;
            assert_eq!(lookup(&mut batch, 1), spare.then_some(512));
            assert_eq!((batch.spare_unpacks, batch.spare_bytes), (u64::from(spare), 256 * u64::from(spare)));
        }
    }
}

pub(super) struct Build {
    to: u64,
    of: Inputs,
    again: bool,
    /// Instances, where they are on the card.
    instances: u64,
    geometries: Vec<D3D12_RAYTRACING_GEOMETRY_DESC>,
    notes: u64,
    /// Where on the bench its smaller size goes, and the engine's buffer for that.
    size: Option<(u64, usize)>,
}

/// An address on the card as our programs take one: on 16 bytes, and what is left of it.
fn split(va: u64) -> (u64, u32) {
    (va & !15, (va & 15) as u32)
}

/// Inline builds start with the same rays::barrier in build_here. Only share it
/// when no side dispatch reads the unpacked inputs before that call. Deferred
/// builds keep the producer barrier on the original list.
fn separate_unpack_barrier(apart: bool, side_dispatches: bool) -> bool {
    apart || side_dispatches
}

// Only the immediate, single-group path has flushed the tracker immediately
// before recording our commands. A deferred group may have other work and
// outstanding waits on its list. Keep the existing path there and on splits.
#[inline]
fn share_inline_tail(enabled: bool, apart: bool, queued: bool, carried: bool) -> bool {
    enabled && !apart && !queued && !carried
}

fn inline_tail_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let nvidia = cfg!(test) || super::super::card::get().is_some_and(|c| c.vendor == super::super::driver_profile::NVIDIA);
        let on = nvidia && super::super::dlss_inputs::says("TEQUILA_R19_DXR_TAIL");
        tracing::info!("Private R21: reuse full inline DXR tail barrier = {on} (TEQUILA_R19_DXR_TAIL)");
        on
    })
}

#[test]
fn r19_only_immediate_unsplit_builds_share_the_final_full_wait() {
    for mask in 0..16 {
        let shared = share_inline_tail(mask & 1 != 0, mask & 2 != 0, mask & 4 != 0, mask & 8 != 0);
        assert_eq!(shared, mask == 1, "mask {mask}");
    }
}

#[test]
fn r10_only_inline_builds_without_side_dispatches_share_the_unpack_barrier() {
    assert!(!separate_unpack_barrier(false, false));
    assert!(separate_unpack_barrier(false, true));
    assert!(separate_unpack_barrier(true, false));
    assert!(separate_unpack_barrier(true, true));
}

impl Recorder {
    /// The engine builds structures: for each its record (its sizes, the buffer for its smaller size, what it is made of), where it goes, and
    /// whether it is there already (empty: none of them).
    ///
    /// # Safety
    /// As [`Recorder::begin`]; records of the engine's.
    pub(crate) unsafe fn build(&mut self, records: &[usize], to: &[u64], again: &[u8]) {
        let job = |(i, (&record, &to)): (usize, (&usize, &u64))| {
            let again = again.get(i).is_some_and(|&a| a != 0);
            // SAFETY: the caller's.
            let (of, size_to) = unsafe { (get::<Inputs>(record + 0x28), get::<usize>(record + 0x20)) };
            let small = !again && of.kind != TOP && of.flags & ALLOW_COMPACTION != 0;
            Job { record, of, to, again, size_to: if small { size_to } else { 0 }, of_file: false }
        };
        let jobs: Vec<Job> = records.iter().zip(to).enumerate().map(job).collect();
        // SAFETY: the caller's.
        unsafe { self.structures(&jobs) };
    }

    /// The engine unpacks structures of the game's files: they are built out of the geometry that came with them.
    ///
    /// # Safety
    /// As [`Self::build`].
    pub(crate) unsafe fn unpack(&mut self, to: &[u64], records: &[usize]) {
        let known = records.iter().zip(to).filter(|(record, to)| **record != 0 && **to != 0);
        // SAFETY: the caller's.
        let jobs: Vec<Job> =
            known.map(|(&record, &to)| Job { record, of: unsafe { get(record + 0x28) }, to, again: false, size_to: 0, of_file: true }).collect();
        // SAFETY: the caller's.
        unsafe { self.structures(&jobs) };
    }

    /// The engine makes structures smaller: from where, to where.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(crate) unsafe fn make_small(&mut self, from: &[u64], to: &[u64]) {
        // SAFETY: the caller's, all the way down.
        unsafe {
            if from.is_empty() || !self.shared().rays.on() || !self.begin() {
                return;
            }
            self.barriers();
            self.traces();
            let r = self.shared();
            let list = self.list();
            self.mark(clock::STRUCTURES, || "structures for rays".into());
            self.tracker.memory();
            self.tracker.emit(&list);
            for (&from, &to) in from.iter().zip(to) {
                let (Some((_, Some(source))), Some((room, _))) = (r.rays.at(from), r.rays.at(to)) else {
                    r.why("a structure to be made smaller that was never built, or has no memory of ours");
                    continue;
                };
                if source.flags & ALLOW_COMPACTION == 0 || source.small {
                    r.why("a structure to be made smaller that was not built for it");
                    self.structures(&[Job { record: 0, of: Inputs::of_nothing(), to, again: false, size_to: 0, of_file: false }]);
                    continue;
                }
                debug_assert!(room != 0);
                list.CopyRaytracingAccelerationStructure(to, from, D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_COMPACT);
                r.rays.made_small(from, to);
                r.rays.counts.made_small.fetch_add(1, Relaxed);
            }
            rays::barrier(&list);
            self.tracker.memory();
            self.worked = true;
        }
    }

    /// The structure an entry of a table names. One that was never built is one with nothing in it.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(super) unsafe fn structure_of(&mut self, n: usize, i: usize, entry: u32) -> u64 {
        // SAFETY: the caller's.
        unsafe { self.traces() };
        let r = self.shared();
        // SAFETY: the caller's.
        match unsafe { self.structure_named(n, i, entry) } {
            Some(at) if r.rays.at(at).is_some_and(|(_, built)| built.is_some()) => at,
            // (Nothing is shown there, or nobody built it. While a world loads the engine's programs name structures it has memory for and has never
            // had built: there is nothing in them.)
            other => {
                if let Some(at) = other
                    && r.rays.on()
                {
                    if r.rays.at(at).is_some() {
                        r.rays.counts.early.fetch_add(1, Relaxed);
                    } else {
                        r.why_of("a structure for rays where none has memory", || format!("{at:#x}"));
                    }
                }
                r.rays.nothing
            }
        }
    }

    /// The address in the record there, whether something is built at it or not.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(super) unsafe fn structure_named(&mut self, n: usize, i: usize, entry: u32) -> Option<u64> {
        // SAFETY: the caller's; a record of ours has eight words.
        let at = unsafe {
            let record = self.cell(n, i, entry).record;
            if record == 0 { None } else { records::structure_of(&get::<records::Words>(record as usize)) }
        };
        at.filter(|&at| at != 0)
    }

    unsafe fn structures(&mut self, jobs: &[Job]) {
        // SAFETY: the caller's, all the way down.
        unsafe {
            if jobs.is_empty() || !self.shared().rays.on() || !self.begin() {
                return;
            }
            self.barriers();
            if self.apart.is_empty() {
                // (From the start of the bench: builds of an earlier list that work there have to be through.)
                self.traces();
                if let Some(b) = &mut self.bench {
                    b.used = 0;
                }
            }
            let r = self.shared();
            let apart = self.goes_apart();
            let mut batch = Batch {
                small_first: self.bench.is_none() && !apart && jobs.len() <= 4 && scratch::enabled(),
                apart, extended: extended_unpacks(), keep_displaced: keep_displaced(),
                spare: spare_unpacks(), third: third_unpack_slot(), corner_prefixes: corner_prefixes(), ..Default::default()
            };
            for job in jobs {
                if let Err(why) = self.prepare(&mut batch, job) {
                    r.why(&why);
                    // Rays may come to it nevertheless: then there is nothing in it.
                    if let Some((room, None)) = r.rays.at(job.to)
                        && room >= r.rays.least
                        && job.of.count != 0
                    {
                        // With dynamic lamp views a failed TLAS must never turn into a geometry BLAS.
                        // prepare() still validates the required room for the empty structure.
                        let mut of = Inputs::of_nothing();
                        if r.views.rt_lights && job.of.kind == TOP {
                            of.kind = TOP;
                        }
                        let _ = self.prepare(&mut batch, &Job { record: 0, of, to: job.to, again: false, size_to: 0, of_file: false });
                    }
                }
            }
            self.finish(&mut batch);
            if listing::rays() {
                for job in jobs.iter().filter(|j| j.of.kind == TOP) {
                    let mut instances = vec![0u8; 64 * job.of.count as usize];
                    if r.space.read(r.space.title_address(job.of.at), instances.as_mut_ptr(), instances.len() as u64) {
                        listing::lay(format!("-top-{:x}.bin", job.to), instances);
                    }
                }
            }
            if listing::on() {
                let pipe = if self.compute_queue { Pipe::Async } else { Pipe::Compute };
                let what: Vec<String> = jobs.iter().map(|j| format!("{:#x}{} of {}", j.to, if j.again { " again" } else { "" }, j.of.count)).collect();
                self.write_down(pipe, &format!("structures {}", what.join(", ")), None, None, None);
            }
        }
    }

    /// Keeps all that rays can hit for files beside the frame's list, if it is wanted ([`listing::rays`]).
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(crate) unsafe fn keep_rays(&mut self) {
        // SAFETY: the caller's; buffers that live as long as the renderer.
        unsafe {
            if !listing::rays() || !self.begin() {
                return;
            }
            self.barriers();
            self.traces();
            let (list, r) = (self.list(), self.shared());
            self.tracker.memory();
            self.tracker.emit(&list);
            for (end, buffer, bytes) in r.rays.all() {
                listing::keep(&list, &r.device, end.into(), buffer, 0, bytes);
            }
            listing::lay("-structures.txt".into(), r.rays.text().into_bytes());
            listing::lay("-past.txt".into(), r.rays.past().into_bytes());
            self.tracker.memory();
            self.worked = true;
        }
    }

    /// The card's address of bytes of the engine's (0: they are nowhere).
    fn on_card(&mut self, address: u64, len: u64) -> u64 {
        let space = &self.shared().space;
        let address = space.title_address(address);
        self.reach("a ray structure's input", address, len);
        self.reads_at(address, len);
        space.va(address)
    }

    /// Room on the bench, which was seen to have it.
    fn bench(&mut self, bytes: u64) -> u64 {
        let b = self.bench.as_mut().expect("a bench");
        let at = b.used;
        b.used = (at + bytes).next_multiple_of(256);
        debug_assert!(b.used <= b.bytes);
        b.va + at
    }

    /// Unpacked buffers are read-only to the builders and to the side dispatches.
    /// Every producer reads title data and writes a disjoint, monotonically
    /// allocated bench range. Nothing writes that range again in this batch.
    /// make_room may flush it, so only look up producers after make_room.
    fn unpack_geometry(&mut self, batch: &mut Batch, step: Step, from: u64, words: [u32; 5], bytes: u64, groups: u32) -> u64 {
        let slot = match step {
            Step::Triangles => 0,
            Step::Corners => 1,
            _ => unreachable!("only geometry is shared"),
        };
        if let Some(to) = batch.previous(slot, step, from, &words, bytes, groups) {
            return to;
        }
        if step == Step::Corners && batch.corner_prefixes
            && let Some(to) = batch.corner_prefix(from, &words, bytes, groups)
        {
            return to;
        }
        let to = self.bench(bytes);
        batch.remember(slot, batch.unpacking.len(), bytes);
        batch.unpacking.push(Run { step, words: words.to_vec(), from: [from; 2], to, beside: 0, groups });
        to
    }

    /// Adds a job to those that can run beside each other. What is in the way of it runs first.
    unsafe fn prepare(&mut self, batch: &mut Batch, job: &Job) -> Result<(), String> {
        let r = self.shared();
        let all = &r.rays;
        let (room, before) = all.at(job.to).ok_or("a structure without memory of ours")?;
        let top = job.of.kind == TOP;
        // SAFETY: the caller's: geometry the engine has described.
        let geometries = unsafe { job.of.geometries() };
        let sum = job.of.sum(&geometries);
        let again = job.again && before.is_some_and(|b| b.sum == sum && b.flags & ALLOW_UPDATE != 0 && all.may_be_updated(top, b.flags, job.of.wanted()));
        // (Asked now: what the engine was told once may have been for fewer instances.)
        let sizes = all.sizes(&job.of, &geometries);
        if !again && sizes[0] > room {
            return Err("a structure that takes more than its memory".into());
        }
        let notes = sizes[if again { 2 } else { 1 }].max(256).next_multiple_of(256);

        // Where everything is, before anything is written down of it.
        let instances = if top { self.on_card(job.of.at, 64 * u64::from(job.of.count)) } else { 0 };
        if top && job.of.count != 0 && instances == 0 {
            return Err("a structure whose instances are nowhere".into());
        }
        let mut places = Vec::with_capacity(geometries.len());
        for g in &geometries {
            let [numbers, corners] = g.bytes();
            let numbers_at = if g.counts().0 != 0 { self.on_card(g.numbers_at(), numbers) } else { 0 };
            // (What says how to read small corners lies in front of them.)
            let head = if g.small() { SMALL_HEAD } else { 0 };
            let corners_at = match if corners != 0 { self.on_card(g.corners_at() - head, head + corners) } else { 0 } {
                0 => 0,
                at => at + head,
            };
            if numbers != 0 && g.counts().0 != 0 && numbers_at == 0 || corners != 0 && corners_at == 0 {
                return Err("a structure whose triangles are nowhere".into());
            }
            places.push([numbers_at, corners_at]);
        }

        if top && crash::on() {
            // SAFETY: the caller's.
            unsafe { self.look_at(job) };
        }
        let descriptions = if top { 64 * u64::from(job.of.count) } else { 0 };
        // (What the builder would read where the engine has it is taken from there first: a build that runs apart may still read when the card
        // writes the next corners there.)
        let apart = batch.apart;
        let taken = |g: &Geometry, i: usize| if apart && g.unpacked()[i] == 0 { g.bytes()[i].next_multiple_of(256) } else { 0 };
        let taken_bytes: u64 = geometries.iter().map(|g| taken(g, 0) + taken(g, 1)).sum();
        let needs = notes + 512 + descriptions + taken_bytes + geometries.iter().map(|g| g.unpacked().iter().sum::<u64>()).sum::<u64>();
        all.scratch.requested(needs, notes);
        // SAFETY: the caller's.
        unsafe { self.make_room(batch, needs, job.to) }?;
        let mut build = Build { to: job.to, of: job.of, again, instances, geometries: Vec::with_capacity(geometries.len()), notes: 0, size: None };
        let triangles: u32 = geometries.iter().map(Geometry::triangles).sum();
        let kept = if top { 4 * u64::from(job.of.count) } else { 4 * (geometries.len() as u64 + 2) + all.triangle_bytes * u64::from(triangles) };
        let is = Built { flags: job.of.wanted(), sum, small: again && before.is_some_and(|b| b.small) };
        let event = if !all.observe_blas || top || again {
            rays::blas::Event::Skip
        } else if job.again || job.record == 0 {
            rays::blas::Event::Full
        } else {
            rays::blas::identify(job.record, job.of_file, is.flags, &geometries, |a, n| {
                r.space.stamp(r.space.title_address(a), n)
            })
        };
        let place = all.built_observed(job.to, is, kept, top, event);

        let mut first = 0;
        for (i, (g, &[mut numbers_at, mut corners_at])) in geometries.iter().zip(&places).enumerate() {
            let [numbers, corners] = g.unpacked();
            if numbers != 0 {
                let (from, at) = split(numbers_at);
                let end = self.end_of(g.numbers_at(), at);
                let words = [g.triangles(), at, end, g.counts().1, u32::from(g.turned())];
                numbers_at = self.unpack_geometry(batch, Step::Triangles, from, words, numbers, g.triangles().div_ceil(THREADS * TRIANGLES_A_THREAD));
            } else {
                if g.turned() {
                    r.why("a geometry whose triangles are turned and not packed");
                }
                if numbers_at != 0 && taken(g, 0) != 0 {
                    numbers_at = self.take(batch, g.numbers_at(), g.bytes()[0]);
                }
            }
            if corners != 0 {
                let (from, at) = split(corners_at - SMALL_HEAD);
                let end = self.end_of(g.corners_at() - SMALL_HEAD, at);
                let words = [g.counts().1, at, end, g.stride() as u32, 0];
                corners_at = self.unpack_geometry(batch, Step::Corners, from, words, corners, g.counts().1.div_ceil(THREADS));
            } else if corners_at != 0 && taken(g, 1) != 0 {
                corners_at = self.take(batch, g.corners_at(), g.bytes()[1]);
            }
            // (Rows of four floats, in the record itself.)
            let rows = match g.transform() {
                0 => [1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                // SAFETY: the caller's.
                at => unsafe { get(at as usize) },
            };
            let moved = if g.transform() == 0 {
                0
            } else {
                let (at, to) = self.room(48, 16);
                // SAFETY: room for them.
                unsafe { to.cast::<[f32; 12]>().write_unaligned(rows) };
                r.views.tables.va + at
            };
            build.geometries.push(g.for_card([moved, numbers_at, corners_at]));
            if place != NOWHERE {
                let ((from, at), (others, numbers_from)) = (split(corners_at), split(numbers_at));
                let here = if g.counts().1 == 0 { 0 } else { g.triangles() };
                let mut words: Vec<u32> = rows.iter().map(|f| f.to_bits()).collect();
                words.extend([here, first, i as u32, geometries.len() as u32]);
                words.extend([g.corners_format(), if g.small() { 12 } else { g.stride() as u32 }, at, g.counts().1]);
                words.extend([g.number_bytes(), numbers_from, place, triangles]);
                let of_nothing = r.nothing.va;
                let from = [if from == 0 { of_nothing } else { from }, if others == 0 { of_nothing } else { others }];
                batch.beside.push(Run { step: Step::Positions, words, from, to: all.pool(), beside: 0, groups: here.div_ceil(THREADS).max(1) });
            }
            first += g.triangles();
        }
        if top && job.of.count != 0 {
            let (table, [low, high, entries]) = all.places();
            let (from, at) = split(instances);
            let words = vec![job.of.count, at, place, low, high, entries];
            let beside = self.bench(descriptions);
            build.instances = beside;
            batch.unpacking.push(Run { step: Step::Instances, words, from: [from, table], to: all.pool(), beside, groups: job.of.count.div_ceil(THREADS) });
        }
        build.notes = self.bench(notes);
        if job.size_to != 0 {
            build.size = Some((self.bench(8), job.size_to));
        }
        if let Some(b) = &self.bench {
            all.scratch.used(b.used);
        }
        batch.builds.push(build);

        let c = &all.counts;
        if top {
            c.of_instances.fetch_add(1, Relaxed);
            c.instances.fetch_add(job.of.count.into(), Relaxed);
        } else {
            if again { &c.updated } else { &c.built }.fetch_add(1, Relaxed);
            c.anew.fetch_add(u64::from(job.again && !again), Relaxed);
            c.of_files.fetch_add(u64::from(job.of_file), Relaxed);
            c.triangles.fetch_add(triangles.into(), Relaxed);
        }
        Ok(())
    }

    /// What the instances of a structure name that the builder must not see ([`crash`]): read from the card's memory, slowly.
    unsafe fn look_at(&self, job: &Job) {
        let r = self.shared();
        for i in 0..job.of.count {
            let mut d = [0u32; 16];
            // SAFETY: our own words; memory that was seen to be there.
            if !unsafe { r.space.read(r.space.title_address(job.of.at + 64 * u64::from(i)), d.as_mut_ptr().cast(), 64) } {
                r.why("instances that cannot be read");
                return;
            }
            let at = u64::from(d[14]) | u64::from(d[15]) << 32;
            let bad = match r.rays.at(at) {
                Some((_, Some(built))) if built.flags & !0x3f == 0 => None,
                Some((_, Some(_))) => Some("an instance of a structure with odd flags"),
                Some((_, None)) => Some("an instance of a structure nobody built"),
                None if at == 0 => Some("an instance of no structure"),
                None if r.rays.holds(at) => Some("an instance of a structure that was given back or never taken"),
                None => Some("an instance of a structure that is not ours"),
            };
            if let Some(why) = bad {
                r.why_of(why, || format!("{i} of {} for {:#x}: {d:x?}", job.of.count, job.to));
            }
            if d[..12].iter().any(|f| f & 0x7f80_0000 == 0x7f80_0000) {
                r.why_of("an instance that lies nowhere", || format!("{i} of {} for {:#x}: {d:x?}", job.of.count, job.to));
            }
        }
    }

    /// How far a program of ours may read from an address of the engine's on, counted from the 16 bytes it lies in (`at` behind them).
    fn end_of(&self, address: u64, at: u32) -> u32 {
        let space = &self.shared().space;
        (space.room(space.title_address(address)) + u64::from(at)).min(0xffff_fff0) as u32 & !3
    }

    /// Sees to it that the bench has room for a build. (`to`: what is built there twice is built one after the other.)
    unsafe fn make_room(&mut self, batch: &mut Batch, bytes: u64, to: u64) -> Result<(), String> {
        let small_first = batch.small_first && self.bench.is_none();
        let full = self.bench.as_ref().is_none_or(|b| b.used + bytes > b.bytes);
        let same_target = || batch.builds.iter().chain(self.apart.iter().flatten()).any(|b| b.to == to);
        // Only a capacity split that would not happen with the old floor
        // counts. Do not introduce any sharing between recorders or queues.
        let upgrade = full && self.bench.as_ref().is_some_and(|b| b.bytes == scratch::SMALL)
            && !same_target() && self.bench.as_mut().is_some_and(|b| {
                b.splits.consider(b.bytes, b.used, bytes, super::super::card::short() || super::super::governor::hint().pressure, &self.r.rays.scratch)
            });
        if full || same_target() {
            // SAFETY: the caller's.
            unsafe {
                self.finish(batch);
                self.build_here(false);
            }
        }
        if upgrade || self.bench.as_ref().is_none_or(|b| bytes > b.bytes) {
            let r = self.shared();
            let bytes = scratch::capacity(small_first, bytes);
            let buffer = match rays::own_buffer(&r.device, bytes) {
                Ok(buffer) => buffer,
                Err(why) if upgrade => {
                    // The preceding flush freed the existing range for this job.
                    tracing::warn!("Cuba Libre 2.2: retaining private DXR bench after optional growth failed: {why}");
                    return Ok(());
                }
                Err(why) => return Err(why),
            };
            // SAFETY: a plain query.
            let va = unsafe { buffer.GetGPUVirtualAddress() };
            let ticket = r.rays.scratch.allocated(self.compute_queue, bytes);
            let next = Bench { buffer, va, bytes, used: 0, ticket, splits: Default::default() };
            if let Some(old) = self.bench.replace(next) {
                r.rays.no_longer(old.buffer, old.ticket);
            }
        }
        Ok(())
    }

    /// Whether what is built now can run on another queue, beside the lists that follow this one.
    fn goes_apart(&self) -> bool {
        // (A frame that is written down has everything in its lists.)
        // Parallel builds preserve inputs with a temporary copy. Prefer the
        // inline path if the card is tight on memory, or during world loading.
        !self.compute_queue && beside_on() && !listing::on() && self.shared().lists.beside()
            && (cfg!(test) || (super::super::frames::world_drawn() && !super::super::card::tight()))
    }

    /// Bytes at a title address, taken to the bench. Where they are then.
    fn take(&mut self, batch: &mut Batch, from: u64, len: u64) -> u64 {
        let to = self.bench(len);
        batch.taken.push(Taken { from, to, len });
        to
    }

    /// What comes next in the list reads or changes structures: those that are being built are waited for ([`Open::traces`]), and those that
    /// wait for the list's end are built now.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(super) unsafe fn traces(&mut self) {
        if let Some(open) = &mut self.open {
            open.traces = true;
        }
        if !self.apart.is_empty() {
            // SAFETY: the caller's.
            unsafe { self.build_here(false) };
        }
    }

    /// Records the builds that wait into the open list. (They change nothing that is set for draws or dispatches.)
    unsafe fn build_here(&mut self, share_tail: bool) {
        let groups = std::mem::take(&mut self.apart);
        if !groups.is_empty() && self.open.is_some() {
            debug_assert!(!share_tail || groups.len() == 1);
            rays::barrier(&self.list());
            // SAFETY: the caller's.
            unsafe { self.builds(&groups) };
            // group() always ends in rays::barrier, after the last build OR
            // the last compacted-size copy. It includes the very same global
            // ALL/COMMON -> ALL/COMMON wait as tracker.memory(), plus the
            // structure-specific barrier. Never clear a pending engine wait.
            if share_tail {
                self.tally.dxr_tail_reused += 1;
            } else {
                self.tracker.memory();
                self.tally.dxr_tail_kept += 1;
            }
            self.shared().rays.counts.in_line.fetch_add(1, Relaxed);
        }
        if let Some(b) = &mut self.bench {
            b.used = 0;
        }
    }

    /// The builds that wait, in a list by itself for the queue beside the graphics queue. It runs behind the list that was just sent, which
    /// put everything they read on the bench; whoever reads or changes structures waits for it.
    ///
    /// # Safety
    /// As [`Recorder::begin`]; no list is open.
    pub(super) unsafe fn build_apart(&mut self, mut open: Open) {
        let groups = std::mem::take(&mut self.apart);
        let r = self.shared();
        open.name = listing::number();
        work::begins(&open);
        self.open = Some(open);
        // (What the builds before these wrote.)
        rays::barrier(&self.list());
        // SAFETY: the caller's.
        unsafe { self.builds(&groups) };
        let Some(mut open) = self.open.take() else { return };
        if let Some(clock) = clock::running() {
            clock.close(&mut open);
        }
        work::ends(&open);
        // SAFETY: a list of ours, recorded on this thread.
        if let Err(e) = unsafe { open.list.Close() } {
            r.why(&format!("a list of builds that does not close: {e}"));
            r.lists.waste(open);
            return;
        }
        crash::sent(&mut open);
        r.rays.counts.apart.fetch_add(1, Relaxed);
        r.lists.send_beside(open, self.token);
    }

    /// Records everything of a batch but its builds. Those wait for the list's end, or come right behind it.
    unsafe fn finish(&mut self, batch: &mut Batch) {
        let batch = batch.take_finished();
        if batch.builds.is_empty() {
            return;
        }
        let r = self.shared();
        let list = self.list();
        if !batch.unpacking.is_empty() || !batch.beside.is_empty() || !batch.taken.is_empty() {
            self.mark(clock::UNPACKING, || "structures for rays: unpacking".into());
        }
        self.tracker.memory();
        self.tracker.emit(&list);
        // SAFETY: the caller's list; buffers that live as long as it runs; programs of ours, whose root signature has these parameters.
        unsafe {
            let run = |runs: &[Run]| {
                let mut last = None;
                for step in runs {
                    if last != Some(step.step) {
                        last = Some(step.step);
                        list.SetPipelineState(r.rays.program(step.step));
                    }
                    list.SetComputeRoot32BitConstants(0, step.words.len() as u32, step.words.as_ptr().cast(), 0);
                    list.SetComputeRootShaderResourceView(1, step.from[0]);
                    list.SetComputeRootShaderResourceView(2, step.from[1]);
                    list.SetComputeRootUnorderedAccessView(3, step.to);
                    list.SetComputeRootUnorderedAccessView(4, if step.beside != 0 { step.beside } else { step.to });
                    list.Dispatch(step.groups, 1, 1);
                }
            };
            if !batch.unpacking.is_empty() || !batch.beside.is_empty() {
                list.SetComputeRootSignature(&r.rays.signature);
                self.state = 0;
                self.sets[1] = Set::default();
            }
            if let Some(bench) = &self.bench {
                for t in &batch.taken {
                    r.rays.counts.copied.fetch_add(t.len, Relaxed);
                    let (mut from, mut to, mut len) = (r.space.title_address(t.from), t.to - bench.va, t.len);
                    while len != 0 {
                        let Some((buffer, at)) = r.space.place(from) else {
                            r.why("corners that are nowhere by now");
                            break;
                        };
                        let run = r.space.run(from, len);
                        list.CopyBufferRegion(&bench.buffer, to, buffer, at, run);
                        (from, to, len) = (from + run, to + run, len - run);
                    }
                }
            }
            run(&batch.unpacking);
            if !batch.unpacking.is_empty() || !batch.taken.is_empty() {
                if separate_unpack_barrier(batch.apart, !batch.beside.is_empty()) {
                    rays::barrier(&list);
                } else {
                    self.tally.shared_dxr_barriers += 1;
                }
                if batch.shared_unpacks != 0 {
                    r.rays.counts.shared_unpacks.fetch_add(batch.shared_unpacks, Relaxed);
                    r.rays.counts.shared_bytes.fetch_add(batch.shared_bytes, Relaxed);
                }
                if batch.nonadjacent != 0 {
                    r.rays.counts.nonadjacent.fetch_add(batch.nonadjacent, Relaxed);
                    r.rays.counts.nonadjacent_bytes.fetch_add(batch.nonadjacent_bytes, Relaxed);
                }
                if batch.recovered != 0 {
                    r.rays.counts.recovered.fetch_add(batch.recovered, Relaxed);
                    r.rays.counts.recovered_bytes.fetch_add(batch.recovered_bytes, Relaxed);
                }
                if batch.spare_unpacks != 0 {
                    r.rays.counts.spare_unpacks.fetch_add(batch.spare_unpacks, Relaxed);
                    r.rays.counts.spare_bytes.fetch_add(batch.spare_bytes, Relaxed);
                }
                if batch.third_unpacks != 0 {
                    r.rays.counts.third_unpacks.fetch_add(batch.third_unpacks, Relaxed);
                    r.rays.counts.third_bytes.fetch_add(batch.third_bytes, Relaxed);
                }
                if batch.prefix_unpacks != 0 {
                    r.rays.counts.prefix_unpacks.fetch_add(batch.prefix_unpacks, Relaxed);
                    r.rays.counts.prefix_bytes.fetch_add(batch.prefix_bytes, Relaxed);
                }
                r.rays.counts.unpacked.fetch_add(batch.unpacking.iter().filter(|r| r.step != Step::Instances).count() as u64, Relaxed);
            }
            run(&batch.beside);
            // Darner 667a533 (GPL-3.0-or-later). Finish the side dispatches even when
            // the following builds are deferred to another list.
            if r.rays.at_once().is_some() && !batch.beside.is_empty() {
                rays::barrier(&list);
            }
        }
        // The tracker was flushed above. No tracker command can consume this
        // pending wait before an immediate build_here, whose leading and final
        // barriers both remain in the GPU list. Keep it when work can escape.
        let share_tail = share_inline_tail(inline_tail_enabled(), batch.apart, !self.apart.is_empty(), self.tracker.carried());
        if !share_tail {
            self.tracker.memory();
        }
        self.worked = true;
        self.apart.push(batch.builds);
        if !batch.apart {
            // SAFETY: the caller's.
            unsafe { self.build_here(share_tail) };
        }
    }

    /// Records builds, each group behind the one before it.
    unsafe fn builds(&mut self, groups: &[Vec<Build>]) {
        let list = self.list();
        for group in groups {
            // SAFETY: the caller's.
            unsafe { self.group(&list, group) };
        }
    }

    unsafe fn group(&mut self, list: &ID3D12GraphicsCommandList7, builds: &[Build]) {
        let r = self.shared();
        // SAFETY: the caller's list; buffers that live as long as it runs.
        unsafe {
            let at_once = r.rays.at_once();
            for (i, b) in builds.iter().enumerate() {
                if at_once.is_some_and(|most| i != 0 && i % most == 0) {
                    rays::barrier(list);
                }
                if b.of.kind == TOP {
                    self.mark(clock::TOPS, || "structures for rays: of instances".into());
                } else {
                    self.mark(clock::STRUCTURES, || "structures for rays".into());
                }
                self.crumb(|| format!("build {:#x} kind {} of {} flags {:#x}{}", b.to, b.of.kind, b.of.count, b.of.wanted(), if b.again { " again" } else { "" }));
                let flags = if b.again { r.rays.again(b.of.wanted()) } else { b.of.wanted() };
                let count = if b.of.kind == TOP { b.of.count } else { b.geometries.len() as u32 };
                let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                    DestAccelerationStructureData: b.to,
                    Inputs: rays::inputs(b.of.kind, flags, count, b.instances, &b.geometries),
                    SourceAccelerationStructureData: if b.again { b.to } else { 0 },
                    ScratchAccelerationStructureData: b.notes,
                };
                let size = b.size.map(|(at, _)| D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC {
                    DestBuffer: at,
                    InfoType: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_COMPACTED_SIZE,
                });
                list.BuildRaytracingAccelerationStructure(&desc, size.as_ref().map(std::slice::from_ref));
            }
            rays::barrier(list);
            // The engine's processor reads the sizes some frames from now. Until then they say nothing.
            let mut copied = false;
            for (at, object) in builds.iter().filter_map(|b| b.size) {
                let address = r.space.title_address(self.arguments_in(object, 0));
                self.reach("a ray structure's size", address, 8);
                self.answers_at(address, 8);
                if let Some(p) = r.space.pointer(address) {
                    p.cast::<u64>().write_unaligned(0);
                }
                let (Some((buffer, to)), Some(bench)) = (r.space.place(address), &self.bench) else {
                    r.why("a structure's smaller size has nowhere to go");
                    continue;
                };
                list.CopyBufferRegion(buffer, to, &bench.buffer, at - bench.va, 8);
                copied = true;
            }
            if copied {
                rays::barrier(list);
            }
        }
    }
}

/// Whether builds may run beside graphics. Private enables the existing guarded
/// path for NVIDIA with asynchronous compute. An explicit setting wins.
/// The idea and its switch are the classic version's (`crates/larp-gpu/src/t4.rs`).
pub(super) fn beside_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        // (The tests are of builds that run there.)
        let automatic = super::super::card::get().is_some_and(|c| c.vendor == super::super::driver_profile::NVIDIA)
            && super::super::submit::computes_beside();
        let on = cfg!(test) || std::env::var("LARP_T4_P78_BUILDS").map_or(automatic, |s| matches!(s.trim(), "1" | "on" | "true" | "yes"));
        tracing::info!("PC renderer: structures for rays are built {}", if on { "beside the graphics queue" } else { "in the engine's order" });
        on
    })
}

/// (The least a packed buffer is, for a source that says nothing.)
const _: () = assert!(PACKED_HEAD == 12 && NOWHERE == u32::MAX);

#[cfg(test)]
impl Recorder {
    /// Exercise both classes on a real command list without creating a game device.
    pub(super) fn v22_test_reserve(&mut self, request: u64) -> u64 {
        assert!(self.open.is_some() && self.apart.is_empty());
        let mut batch = Batch { small_first: true, ..Default::default() };
        // SAFETY: a live test list and an empty batch with no outstanding builds.
        unsafe { self.make_room(&mut batch, request, 0) }.expect("DXR workspace");
        self.bench.as_ref().unwrap().bytes
    }
}
