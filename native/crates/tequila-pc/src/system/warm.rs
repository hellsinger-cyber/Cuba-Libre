//! Streams that were unpacked a short time ago, once more: turning the camera often asks for the same ones again (docs/PC_SYSTEM.md, "Files"). The
//! rules are those of Tequila's `crates/larp-hle/src/modules/dstorage/inflate_cache.rs`, which has them from VODKA v0.7.7 (GPL-3.0-or-later):
//! sixteen parts, each with its own lock; what was asked for a second time is let go one round later than what was not; and all of it goes when the PC
//! has no memory for a read. Cuba Libre 3.4 can give a small, repeatedly read subset one further round in the top automatic tier.
//! `CUBA_V34_WARM=0` keeps the previous replacement order. `LARP_INFLATE_CACHE_MB`: how much there is of it (0: none; not said: by the PC's memory).
//! v3.9 selectively admits repeated file streams up to 8 MiB inside the top automatic tier (Tequila #570).
//! CUBA_V39_WARM=0 restores the 4 MiB cutoff. Manual budgets and in-memory sources keep that cutoff.
use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use super::store::Key as Asked;

const PARTS: usize = 16;
const ENTRIES: usize = 4096;
/// Larger ones are not kept, and smaller ones are quicker unpacked than looked for.
const MOST: usize = 4 << 20;
const LARGE: usize = 8 << 20;
const LEAST: usize = 4096;

/// Which one it is: the place in a file, or the packed bytes themselves by their sum, for others may lie there the next time; and its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Key {
    File(Asked),
    Memory([u8; 32], u32),
}

impl Key {
    pub(super) fn of_memory(packed: &[u8], bytes: u32) -> Key {
        Key::Memory(*blake3::hash(packed).as_bytes(), bytes)
    }
}

/// Cold and Once implement the original second-chance clock. Two successful
/// reads within one pass can earn a single extra rotation after the ordinary
/// chance. The entry is still charged to the same part and uses the same slot.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reuse {
    Cold,
    Once,
    Repeated,
    Candidate,
    Extended,
}

#[derive(Default)]
struct Part {
    bytes: usize,
    order: VecDeque<Key>,
    kept: HashMap<Key, (Arc<Vec<u8>>, Reuse)>,
    extended_bytes: usize,
    extended_count: usize,
    // At most one extra-large stream per shard, charged to bytes and kept in the normal clock.
    large: Option<Key>,
    recent_large: VecDeque<Key>,
}

impl Part {
    // A cold traversal does not pay for a cache allocation and a second copy of each large file.
    // Only actual misses enter the recent set. Probing a speculative next read never counts.
    fn repeat_large(&mut self, key: Key) -> bool {
        if self.recent_large.contains(&key) {
            return true;
        }
        if self.recent_large.len() == 32 {
            self.recent_large.pop_front();
        }
        self.recent_large.push_back(key);
        false
    }

    fn retire_large(&mut self) -> Option<Arc<Vec<u8>>> {
        let key = self.large.take()?;
        let (payload, _) = self.kept.remove(&key)?;
        self.bytes -= payload.capacity();
        if let Some(i) = self.order.iter().position(|k| k == &key) {
            self.order.remove(i);
        }
        Some(payload)
    }

    /// Mark only actual deliveries. A scheduler's has() probe, a duplicate
    /// insertion or too small an output must never earn another rotation.
    fn read(&mut self, key: &Key, room: usize) -> Option<(Arc<Vec<u8>>, bool)> {
        let (bytes, state) = self.kept.get_mut(key)?;
        if room < bytes.len() {
            return Some((bytes.clone(), false));
        }
        let reused = *state == Reuse::Extended;
        if reused {
            self.extended_bytes -= bytes.capacity();
            self.extended_count -= 1;
        }
        *state = match *state {
            Reuse::Once | Reuse::Repeated => Reuse::Repeated,
            _ => Reuse::Once,
        };
        Some((bytes.clone(), reused))
    }

    /// The caller drops retired allocations outside the lock. No separate
    /// queue or history. At most one extra requeue per insertion, capped
    /// both by charged bytes and by entry count. No protection during drain.
    fn insert(&mut self, key: Key, bytes: Arc<Vec<u8>>, most: usize, allowance: usize) -> (Vec<Arc<Vec<u8>>>, bool) {
        let (mut gone, n) = (Vec::new(), bytes.capacity());
        if bytes.is_empty() || n > most {
            return (gone, false);
        }
        let Entry::Vacant(place) = self.kept.entry(key) else { return (gone, false) };
        place.insert((bytes, Reuse::Cold));
        let mut granted = false;
        while self.bytes + n > most || self.order.len() >= ENTRIES {
            let Some(old) = self.order.pop_front() else { break };
            let Entry::Occupied(mut entry) = self.kept.entry(old) else { continue };
            let (payload, state) = entry.get_mut();
            let cost = payload.capacity();
            match *state {
                Reuse::Once | Reuse::Repeated => {
                    *state = if *state == Reuse::Repeated && cost <= allowance && cost <= MOST { Reuse::Candidate } else { Reuse::Cold };
                    self.order.push_back(old);
                    continue;
                }
                Reuse::Candidate if !granted && self.extended_count < ENTRIES / 8 && self.extended_bytes + cost <= allowance => {
                    *state = Reuse::Extended;
                    self.extended_bytes += cost;
                    self.extended_count += 1;
                    granted = true;
                    self.order.push_back(old);
                    continue;
                }
                Reuse::Extended => {
                    self.extended_bytes -= cost;
                    self.extended_count -= 1;
                }
                Reuse::Cold | Reuse::Candidate => {}
            }
            if self.large == Some(old) {
                self.large = None;
            }
            let (old, _) = entry.remove();
            self.bytes -= cost;
            gone.push(old);
        }
        self.order.push_back(key);
        self.bytes += n;
        (gone, granted)
    }

    #[cfg(test)]
    fn put(&mut self, key: Key, bytes: Arc<Vec<u8>>, most: usize) -> Vec<Arc<Vec<u8>>> {
        self.insert(key, bytes, most, 0).0
    }

    #[cfg(test)]
    fn get(&mut self, key: &Key) -> Option<Arc<Vec<u8>>> {
        self.read(key, usize::MAX).map(|(bytes, _)| bytes)
    }
}

pub(super) struct Warm {
    parts: [Mutex<Part>; PARTS],
    /// Base limit per part, before automatic expansion.
    most: usize,
    adaptive: Option<Adaptive>,
    hits: AtomicU64,
    misses: AtomicU64,
    hit_bytes: AtomicU64,
    retain: bool,
    grants: AtomicU64,
    reused: AtomicU64,
    reused_bytes: AtomicU64,
    large_enabled: bool,
    large_misses: AtomicU64,
    large_repeats: AtomicU64,
    large_puts: AtomicU64,
    large_hits: AtomicU64,
    large_hit_bytes: AtomicU64,
}

fn lock(part: &Mutex<Part>) -> std::sync::MutexGuard<'_, Part> {
    part.lock().unwrap_or_else(|e| e.into_inner())
}

/// MiB by how many GiB of memory the PC has.
fn mib(gib: Option<u64>) -> usize {
    match gib {
        Some(48..) => 768,
        Some(24..) => 256,
        Some(15..) => 192,
        _ => 0,
    }
}

/// CPU-only cache. The existing 256 MiB tier can temporarily double or triple its limit.
/// No extra bytes are preallocated. Explicit limits always win.
#[derive(Clone, Copy, Default)]
struct Room {
    gib: u64,
    physical_mib: u64,
    commit_mib: u64,
}

fn memory() -> Option<Room> {
    let mut all = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: a place of the right size.
    (unsafe { GlobalMemoryStatusEx(&mut all) } != 0).then_some(Room {
        gib: all.ullTotalPhys >> 30,
        physical_mib: all.ullAvailPhys >> 20,
        commit_mib: all.ullAvailPageFile >> 20,
    })
}

fn expand(room: Option<Room>, expanded: bool) -> bool {
    let threshold = if expanded { 5 * 1024 } else { 8 * 1024 };
    room.is_some_and(|r| r.physical_mib.min(r.commit_mib) >= threshold)
}

/// Keep the v2.8 lower tiers. With 30+ GiB installed, lend up to another 256 MiB
/// to the same cache, only while both physical memory and commit have room.
fn multiplier(room: Option<Room>, before: u8, third: bool) -> u8 {
    if !expand(room, before >= 2) {
        return 1;
    }
    let threshold = if before == 3 { 6 * 1024 } else { 9 * 1024 };
    if third && room.is_some_and(|r| r.gib >= 30 && r.physical_mib.min(r.commit_mib) >= threshold) { 3 } else { 2 }
}

struct Adaptive {
    start: Instant,
    next_ms: AtomicU64,
    third: bool,
    factor: AtomicU8,
    /// Last available headroom and number of contractions.
    state: Mutex<(Room, u64)>,
}

impl Adaptive {
    fn new(room: Room, third: bool) -> Self {
        Self {
            start: Instant::now(),
            next_ms: AtomicU64::new(1000),
            third,
            factor: AtomicU8::new(multiplier(Some(room), 1, third)),
            state: Mutex::new((room, 0)),
        }
    }

    /// Sample at most once per second on insert or on actual large file requests.
    fn poll(&self) {
        let now = self.start.elapsed().as_millis() as u64;
        if now < self.next_ms.load(Relaxed) {
            return;
        }
        let Ok(mut state) = self.state.try_lock() else { return };
        if now >= self.next_ms.load(Relaxed) {
            self.update(&mut state, memory(), now + 1000);
        }
    }

    fn update(&self, state: &mut (Room, u64), room: Option<Room>, next: u64) {
        let before = self.factor.load(Relaxed);
        let after = multiplier(room, before, self.third);
        state.0 = room.unwrap_or_default();
        state.1 += u64::from(after < before);
        self.factor.store(after, Relaxed);
        self.next_ms.store(next, Relaxed);
    }

    fn emergency(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.update(&mut state, None, self.start.elapsed().as_millis() as u64 + 15_000);
    }
}

impl Warm {
    /// As the player says, else by the PC's memory.
    pub(super) fn asked() -> Warm {
        let said = std::env::var("LARP_INFLATE_CACHE_MB").ok().and_then(|v| v.trim().parse::<usize>().ok());
        let enabled = |name: &str| !std::env::var(name).ok().is_some_and(|v| {
            ["0", "off", "false", "no"].iter().any(|off| v.trim().eq_ignore_ascii_case(off))
        });
        let mut warm = Warm::configured(said, enabled("CUBA_V28_WARM"), enabled("LARP_CUBA_V33_WARM"), memory());
        warm.retain &= enabled("CUBA_V34_WARM");
        warm.large_enabled &= enabled("CUBA_V39_WARM");
        let mib = (warm.limit() * PARTS) >> 20;
        tracing::info!("files: {mib} MiB for streams unpacked a short time ago, v28_warm_auto={}", u8::from(warm.adaptive.is_some()));
        warm
    }

    fn configured(said: Option<usize>, enabled: bool, third: bool, room: Option<Room>) -> Warm {
        let base = said.unwrap_or_else(|| mib(room.map(|r| r.gib))).min(2048);
        let mut warm = Warm::new(base << 20);
        if enabled && said.is_none() && base == 256 {
            warm.adaptive = room.map(|r| Adaptive::new(r, third));
            warm.retain = third && room.is_some_and(|r| r.gib >= 30);
            warm.large_enabled = warm.retain;
        }
        warm
    }

    fn limit(&self) -> usize {
        self.most * self.adaptive.as_ref().map_or(1, |a| usize::from(a.factor.load(Relaxed)))
    }

    fn new(bytes: usize) -> Warm {
        Warm {
            parts: Default::default(),
            most: bytes / PARTS,
            adaptive: None,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            hit_bytes: AtomicU64::new(0),
            retain: false,
            grants: AtomicU64::new(0),
            reused: AtomicU64::new(0),
            reused_bytes: AtomicU64::new(0),
            large_enabled: false,
            large_misses: AtomicU64::new(0),
            large_repeats: AtomicU64::new(0),
            large_puts: AtomicU64::new(0),
            large_hits: AtomicU64::new(0),
            large_hit_bytes: AtomicU64::new(0),
        }
    }

    /// Whether one so large is kept.
    pub(super) fn takes(&self, bytes: usize) -> bool {
        (LEAST..=MOST.min(self.most)).contains(&bytes)
    }

    fn large_active(&self, target: usize) -> bool {
        self.large_enabled && target > self.most * 2
    }

    pub(super) fn takes_file(&self, bytes: usize) -> bool {
        self.takes(bytes) || (bytes > MOST && bytes <= LARGE && self.large_active(self.limit()))
    }

    // Poll before eligibility and lookup, so a run of only large files can
    // both leave and re-enter the top tier. Never poll on scheduler probes.
    pub(super) fn poll_file(&self, bytes: usize) {
        if self.large_enabled && bytes > MOST && bytes <= LARGE && let Some(a) = &self.adaptive {
            a.poll();
        }
    }

    /// Called only on a real miss before allocating a temporary buffer.
    pub(super) fn admit(&self, key: Key, bytes: usize) -> bool {
        if bytes <= MOST {
            return true;
        }
        if !self.takes_file(bytes) {
            return false;
        }
        self.large_misses.fetch_add(1, Relaxed);
        if !lock(self.part(&key)).repeat_large(key) {
            return false;
        }
        self.large_repeats.fetch_add(1, Relaxed);
        true
    }

    fn part(&self, key: &Key) -> &Mutex<Part> {
        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(key, &mut hasher);
        &self.parts[(std::hash::Hasher::finish(&hasher) >> 60) as usize]
    }

    /// Puts it into `out`, and says how many bytes it has.
    pub(super) fn get(&self, key: &Key, out: &mut [u8]) -> Option<usize> {
        let Some((bytes, reused)) = lock(self.part(key)).read(key, out.len()) else {
            self.misses.fetch_add(1, Relaxed);
            return None;
        };
        out.get_mut(..bytes.len())?.copy_from_slice(&bytes);
        self.hits.fetch_add(1, Relaxed);
        self.hit_bytes.fetch_add(bytes.len() as u64, Relaxed);
        if bytes.capacity() > MOST {
            self.large_hits.fetch_add(1, Relaxed);
            self.large_hit_bytes.fetch_add(bytes.len() as u64, Relaxed);
        }
        // Only the first successful delivery after a granted extra rotation.
        if reused {
            self.reused.fetch_add(1, Relaxed);
            self.reused_bytes.fetch_add(bytes.len() as u64, Relaxed);
        }
        Some(bytes.len())
    }

    /// Whether it is there.
    pub(super) fn has(&self, key: &Key) -> bool {
        lock(self.part(key)).kept.contains_key(key)
    }

    /// Room for one that is to be [`put`][Self::put] there; none: there is no memory for it.
    pub(super) fn room(bytes: usize) -> Option<Vec<u8>> {
        let mut room = Vec::new();
        room.try_reserve_exact(bytes).ok()?;
        room.resize(bytes, 0);
        Some(room)
    }

    pub(super) fn put(&self, key: Key, bytes: Vec<u8>) {
        if self.takes_file(bytes.len()) && bytes.capacity() <= self.most {
            let large = bytes.capacity() > MOST;
            if let Some(adaptive) = &self.adaptive {
                adaptive.poll();
            }
            let bytes = Arc::new(bytes);
            let (gone, granted, retired) = {
                let mut part = lock(self.part(&key));
                // After a contraction drain at least 1 MiB per new insertion in an oversized
                // part. This spreads the release across reads, keeping the second-chance order.
                let target = self.limit();
                let active = self.large_active(target);
                if large && (!active || bytes.capacity() > LARGE || part.kept.contains_key(&key)) {
                    return;
                }
                // On contraction discard this shard's large stream first. Keep
                // the existing incremental drain for smaller entries.
                let retired = if large || !active { part.retire_large() } else { None };
                let most = target.max(part.bytes.saturating_sub(1 << 20));
                let allowance = if self.retain && target > self.most * 2 && part.bytes <= target { target / 8 } else { 0 };
                let (gone, granted) = part.insert(key, bytes, most, allowance);
                if large {
                    part.large = Some(key);
                    self.large_puts.fetch_add(1, Relaxed);
                }
                (gone, granted, retired)
            };
            if granted {
                self.grants.fetch_add(1, Relaxed);
            }
            drop((gone, retired));
        }
    }

    /// The PC is short of memory: all of it goes. (What is being copied just now stays until that is done.)
    pub(super) fn let_go(&self) {
        if let Some(adaptive) = &self.adaptive {
            adaptive.emergency();
        }
        for part in &self.parts {
            let gone = std::mem::take(&mut *lock(part));
            drop(gone);
        }
    }

    /// How often one was there, and how many bytes there are.
    pub(super) fn line(&self) -> String {
        let mut bytes = 0;
        let mut pending = 0;
        let mut large_bytes = 0;
        for part in &self.parts {
            let part = lock(part);
            bytes += part.bytes;
            pending += part.extended_count;
            if let Some((payload, _)) = part.large.and_then(|key| part.kept.get(&key)) {
                large_bytes += payload.capacity();
            }
        }
        let (room, shrinks) = self.adaptive.as_ref().map_or_else(Default::default, |a| {
            *a.state.lock().unwrap_or_else(|e| e.into_inner())
        });
        format!(
            "{} streams unpacked before ({} MiB of them), v28_warm_auto={} v28_warm_target_mib={} v28_warm_misses={} v28_warm_shrinks={shrinks} v28_warm_phys_mib={} v28_warm_commit_mib={} v33_warm_third={} v33_warm_hit_bytes={} v34_warm_active={} v34_warm_grants={} v34_warm_reused={} v34_warm_reused_bytes={} v34_warm_pending={pending} v39_warm_large_active={} v39_warm_large_mib={} v39_warm_large_misses={} v39_warm_large_repeats={} v39_warm_large_puts={} v39_warm_large_hits={} v39_warm_large_hit_bytes={}",
            self.hits.load(Relaxed), bytes >> 20, u8::from(self.adaptive.is_some()), (self.limit() * PARTS) >> 20,
            self.misses.load(Relaxed), room.physical_mib, room.commit_mib,
            u8::from(self.adaptive.as_ref().is_some_and(|a| a.third)), self.hit_bytes.load(Relaxed),
            u8::from(self.retain && self.limit() > self.most * 2), self.grants.load(Relaxed), self.reused.load(Relaxed),
            self.reused_bytes.load(Relaxed),
            u8::from(self.large_active(self.limit())), large_bytes >> 20, self.large_misses.load(Relaxed),
            self.large_repeats.load(Relaxed), self.large_puts.load(Relaxed), self.large_hits.load(Relaxed),
            self.large_hit_bytes.load(Relaxed),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(i: u32) -> Key {
        Key::of_memory(&i.to_le_bytes(), 5000)
    }

    // A scaled-down top tier: eight equal-capacity blocks in one shard.
    // The first key gets its ordinary chance, then reaches the hand again.
    fn streamed_part(retain: bool, hits: usize) -> (Warm, Vec<Key>) {
        let ample = Room { gib: 31, physical_mib: 12288, commit_mib: 12288 };
        let mut warm = Warm::configured(None, true, true, Some(ample));
        assert!(warm.retain);
        warm.retain &= retain;
        warm.most = 16_384;
        warm.adaptive.as_ref().unwrap().next_ms.store(u64::MAX, Relaxed);
        let shard = warm.part(&key(0));
        let keys: Vec<_> = (0..4096).map(key).filter(|k| std::ptr::eq(warm.part(k), shard)).take(24).collect();
        assert_eq!(keys.len(), 24);
        for &k in &keys[..8] {
            let mut data = vec![7; 6144];
            data.truncate(5000);
            warm.put(k, data);
        }
        let mut out = [0; 5000];
        for _ in 0..hits {
            assert_eq!(warm.get(&keys[0], &mut out), Some(5000));
        }
        assert!(warm.has(&keys[0]));
        warm.put(keys[0], vec![3; 5000]);
        assert_eq!(warm.get(&keys[0], &mut out[..4999]), None);
        for &k in &keys[8..15] {
            warm.put(k, vec![8; 6144]);
        }
        assert_eq!(warm.has(&keys[0]), hits > 0);
        (warm, keys)
    }

    #[test]
    fn v34_warm_only_repeated_hits_earn_one_extra_round() {
        for (on, hits, extra) in [(false, 2, false), (true, 0, false), (true, 1, false), (true, 2, true)] {
            let (warm, keys) = streamed_part(on, hits);
            warm.put(keys[15], vec![8; 6144]);
            assert_eq!(warm.has(&keys[0]), extra);
            assert_eq!(warm.has(&keys[8]), !extra);
            let part = lock(warm.part(&keys[0]));
            assert_eq!((part.bytes, part.order.len(), part.kept.len()), (49152, 8, 8));
            assert_eq!(part.extended_bytes, if extra { 6144 } else { 0 });
            drop(part);
            assert_eq!(warm.grants.load(Relaxed), u64::from(extra));
            for &k in &keys[16..] {
                warm.put(k, vec![8; 6144]);
            }
            assert!(!warm.has(&keys[0]));
            assert_eq!(lock(warm.part(&keys[0])).extended_bytes, 0);
            assert_eq!(warm.reused.load(Relaxed), 0);
        }
    }

    #[test]
    fn v34_warm_counts_only_the_first_delivered_payload_after_protection() {
        let (warm, keys) = streamed_part(true, 2);
        warm.put(keys[15], vec![7; 6144]);
        let mut out = [0; 5000];
        assert_eq!(warm.get(&keys[0], &mut out[..4999]), None);
        assert!(warm.has(&keys[0]));
        assert!(warm.line().contains("v34_warm_reused=0 v34_warm_reused_bytes=0 v34_warm_pending=1"));
        for _ in 0..3 {
            assert_eq!(warm.get(&keys[0], &mut out), Some(5000));
            assert_eq!(out, [7; 5000]);
        }
        assert!(warm.line().contains("v34_warm_active=1 v34_warm_grants=1 v34_warm_reused=1 v34_warm_reused_bytes=5000 v34_warm_pending=0"));
        assert_eq!(lock(warm.part(&keys[0])).extended_bytes, 0);
    }

    #[test]
    fn v34_warm_pressure_and_manual_limits_keep_the_original_budget() {
        let ample = Room { gib: 31, physical_mib: 12288, commit_mib: 12288 };
        assert!(!Warm::configured(Some(768), true, true, Some(ample)).retain);
        assert!(!Warm::configured(None, true, false, Some(ample)).retain);
        assert!(!Warm::configured(None, false, true, Some(ample)).retain);
        let (warm, keys) = streamed_part(true, 2);
        let adaptive = warm.adaptive.as_ref().unwrap();
        adaptive.update(&mut adaptive.state.lock().unwrap(), Some(Room { commit_mib: 6100, ..ample }), u64::MAX);
        warm.put(keys[15], vec![7; 6144]);
        assert!(!warm.has(&keys[0]));
        assert!(lock(warm.part(&keys[0])).bytes <= warm.limit());
        assert!(warm.line().contains("v34_warm_active=0 v34_warm_grants=0"));
        let (other, keys) = streamed_part(true, 2);
        other.put(keys[15], vec![7; 6144]);
        other.let_go();
        assert!(!other.has(&keys[0]));
        assert!(other.line().contains("v34_warm_pending=0"));
    }

    #[test]
    fn v34_warm_protection_is_capped_even_when_every_block_is_hot() {
        let mut part = Part::default();
        for i in 0..16 {
            part.insert(key(i), Arc::new(vec![8; 16]), 256, 32);
            part.get(&key(i));
            part.get(&key(i));
        }
        for i in 16..100 {
            let (_, granted) = part.insert(key(i), Arc::new(vec![8; 16]), 256, 32);
            if i == 16 {
                assert!(granted);
                assert_eq!(part.extended_count, 1);
            }
            if i == 17 {
                assert_eq!(part.extended_count, 2);
            }
            assert!(part.extended_bytes <= 32);
            assert_eq!(part.extended_count * 16, part.extended_bytes);
            assert_eq!(part.bytes, 256);
            assert_eq!((part.order.len(), part.kept.len()), (16, 16));
        }
        assert_eq!(part.extended_count, 0);
    }

    #[test]
    fn v39_warm_only_large_files_in_the_high_automatic_tier() {
        let room = Room { gib: 31, physical_mib: 12288, commit_mib: 12288 };
        let mut warm = Warm::configured(None, true, true, Some(room));
        warm.adaptive.as_ref().unwrap().next_ms.store(u64::MAX, Relaxed);
        assert!(warm.takes(MOST) && !warm.takes(MOST + 1));
        assert!(warm.takes_file(MOST + 1) && warm.takes_file(LARGE) && !warm.takes_file(LARGE + 1));
        assert!(!Warm::configured(Some(768), true, true, Some(room)).takes_file(LARGE));
        assert!(!Warm::configured(None, true, false, Some(room)).takes_file(LARGE));
        assert!(!Warm::configured(None, false, true, Some(room)).takes_file(LARGE));
        assert!(!Warm::configured(None, true, true, Some(Room { commit_mib: 8192, ..room })).takes_file(LARGE));
        warm.large_enabled = false;
        assert!(warm.takes_file(MOST) && !warm.takes_file(MOST + 1));
    }

    #[test]
    fn v39_warm_large_repeat_replacement_and_contraction() {
        let ample = Room { gib: 31, physical_mib: 12288, commit_mib: 12288 };
        let warm = Warm::configured(None, true, true, Some(ample));
        let adaptive = warm.adaptive.as_ref().unwrap();
        adaptive.next_ms.store(u64::MAX, Relaxed);
        let part = warm.part(&key(0));
        let keys: Vec<_> = (0..4096).map(key).filter(|k| std::ptr::eq(warm.part(k), part)).take(4).collect();
        warm.put(keys[0], vec![7; LEAST]);
        for &k in &keys[1..3] {
            assert!(!warm.has(&k));
            assert!(!warm.admit(k, LARGE));
            assert!(warm.admit(k, LARGE));
            warm.put(k, vec![8; LARGE]);
            assert_eq!(lock(part).bytes, LEAST + LARGE);
            assert!(warm.has(&keys[0]));
        }
        assert!(!warm.has(&keys[1]));
        let mut out = vec![0; LARGE];
        assert_eq!(warm.get(&keys[2], &mut out[..LARGE - 1]), None);
        assert_eq!(warm.get(&keys[2], &mut out), Some(LARGE));
        assert!(out.iter().all(|&b| b == 8));
        assert!(warm.line().contains("v39_warm_large_repeats=2 v39_warm_large_puts=2 v39_warm_large_hits=1 v39_warm_large_hit_bytes=8388608"));
        let reader = lock(part).get(&keys[2]).unwrap();
        adaptive.update(&mut adaptive.state.lock().unwrap(), Some(Room { physical_mib: 6000, ..ample }), u64::MAX);
        assert!(!warm.takes_file(LARGE));
        warm.put(keys[3], vec![3; LEAST]);
        assert!(!warm.has(&keys[2]));
        assert_eq!(lock(part).bytes, LEAST * 2);
        assert_eq!(reader[LARGE - 1], 8);
        warm.let_go();
        assert_eq!(lock(part).bytes, 0);
        assert!(lock(part).recent_large.is_empty());
    }

    #[test]
    fn v39_warm_recent_large_history_is_bounded() {
        let mut part = Part::default();
        for n in 0..33 {
            assert!(!part.repeat_large(key(n)));
        }
        assert_eq!(part.recent_large.len(), 32);
        assert!(part.repeat_large(key(32)));
        assert!(!part.repeat_large(key(0)));
    }

    #[test]
    fn v33_warm_third_tier_requires_physical_and_commit_headroom() {
        let ample = Room { gib: 31, physical_mib: 9216, commit_mib: 9216 };
        let warm = Warm::configured(None, true, true, Some(ample));
        let adaptive = warm.adaptive.as_ref().unwrap();
        let limit = || (warm.limit() * PARTS) >> 20;
        let update = |room| {
            let mut state = adaptive.state.lock().unwrap();
            adaptive.update(&mut state, room, u64::MAX);
            limit()
        };
        assert_eq!(limit(), 768);
        assert_eq!(update(Some(Room { physical_mib: 6144, ..ample })), 768);
        assert_eq!(update(Some(Room { commit_mib: 6143, ..ample })), 512);
        assert_eq!(update(Some(Room { physical_mib: 9215, ..ample })), 512);
        assert_eq!(update(Some(Room { commit_mib: 9215, ..ample })), 512);
        assert_eq!(update(Some(ample)), 768);
        assert_eq!(update(Some(Room { physical_mib: 6143, ..ample })), 512);
        assert_eq!(update(Some(Room { physical_mib: 5119, ..ample })), 256);
        assert_eq!(update(Some(Room { physical_mib: 8191, ..ample })), 256);
        assert_eq!(update(Some(Room { physical_mib: 8192, ..ample })), 512);
        assert_eq!(update(Some(ample)), 768);
        assert_eq!(update(None), 256);
        assert_eq!(update(Some(ample)), 768);
        warm.put(key(1), vec![3; 5000]);
        warm.let_go();
        assert!(!warm.has(&key(1)));
        assert_eq!(limit(), 256);
        assert!(adaptive.next_ms.load(Relaxed) >= 15_000);
    }

    #[test]
    fn v33_warm_respects_fallback_and_explicit_limits() {
        let ample = Room { gib: 31, physical_mib: 12288, commit_mib: 12288 };
        let limit = |v, on, third, r| (Warm::configured(v, on, third, Some(r)).limit() * PARTS) >> 20;
        assert_eq!(limit(None, true, false, ample), 512);
        assert_eq!(limit(None, false, true, ample), 256);
        assert_eq!(limit(None, true, true, Room { gib: 29, ..ample }), 512);
        assert_eq!(limit(None, true, true, Room { gib: 30, ..ample }), 768);
        for n in [0, 256, 400, 512, 1024] {
            assert_eq!(limit(Some(n), true, true, ample), n);
        }
    }

    #[test]
    fn v33_warm_charges_capacity_but_copies_only_valid_bytes() {
        let warm = Warm::new(PARTS * 8192);
        let mut bytes = vec![7; 8192];
        bytes.truncate(5000);
        warm.put(key(1), bytes);
        warm.put(key(1), vec![8; 5000]);
        let mut out = vec![0; 8192];
        assert_eq!(warm.get(&key(1), &mut out), Some(5000));
        assert_eq!(out[..5000], [7; 5000]);
        assert_eq!(out[5000..], [0; 3192]);
        assert!(warm.line().contains("v33_warm_hit_bytes=5000"));
        let mut oversized = vec![0; 8193];
        oversized.truncate(5000);
        warm.put(key(2), oversized);
        warm.put(key(3), Vec::new());
        assert!(!warm.has(&key(2)) && !warm.has(&key(3)));
        let mut part = lock(warm.part(&key(1)));
        assert_eq!((part.bytes, part.order.len(), part.kept.len()), (8192, 1, 1));
        let gone = part.put(key(4), Arc::new(vec![1; 5000]), 8192);
        assert_eq!((gone.len(), part.bytes, part.kept.len()), (1, 5000, 1));
    }

    #[test]
    fn v28_warm_headroom_and_explicit_limits() {
        let ample = Room { gib: 31, physical_mib: 8192, commit_mib: 8192 };
        let limit = |v, on, r| (Warm::configured(v, on, true, r).limit() * PARTS) >> 20;
        assert_eq!(limit(None, true, Some(ample)), 512);
        assert_eq!(limit(None, false, Some(ample)), 256);
        assert_eq!(limit(None, true, None), 0);
        assert_eq!(limit(None, true, Some(Room { gib: 15, ..ample })), 192);
        assert_eq!(limit(None, true, Some(Room { gib: 63, ..ample })), 768);
        for n in [0, 256, 400, 4096] {
            let warm = Warm::configured(Some(n), true, true, Some(ample));
            assert!(warm.adaptive.is_none());
            assert_eq!((warm.limit() * PARTS) >> 20, n.min(2048));
        }
        assert!(!expand(Some(Room { physical_mib: 5119, ..ample }), true));
        assert!(!expand(Some(Room { commit_mib: 5119, ..ample }), true));
        let near = Some(Room { commit_mib: 5120, ..ample });
        assert!(!expand(near, false) && expand(near, true));
        assert!(!expand(None, true));
    }

    #[test]
    fn v28_warm_drains_oversized_parts_on_new_inserts() {
        let mut warm = Warm::new(PARTS * (2 << 20));
        let adaptive = Adaptive::new(Room { gib: 31, physical_mib: 9000, commit_mib: 9000 }, true);
        adaptive.next_ms.store(u64::MAX, Relaxed);
        warm.adaptive = Some(adaptive);
        let part = warm.part(&key(0));
        let keys: Vec<_> = (0..4096).map(key).filter(|k| std::ptr::eq(warm.part(k), part)).take(6).collect();
        assert_eq!(keys.len(), 6);
        for &k in &keys[..4] {
            warm.put(k, vec![7; 1 << 20]);
        }
        assert_eq!(lock(part).bytes, 4 << 20);
        warm.adaptive.as_ref().unwrap().emergency();
        warm.put(keys[4], vec![7; 1 << 20]);
        assert_eq!(lock(part).bytes, 3 << 20);
        warm.put(keys[5], vec![7; 1 << 20]);
        assert_eq!(lock(part).bytes, 2 << 20);
        assert!(warm.has(&keys[4]) && warm.has(&keys[5]));
    }

    #[test]
    fn v28_warm_emergency_resets_the_target_and_drops_cached_bytes() {
        let warm = Warm::configured(None, true, true, Some(Room { gib: 31, physical_mib: 9000, commit_mib: 9000 }));
        warm.put(key(23), vec![3; 5000]);
        let reader = lock(warm.part(&key(23))).get(&key(23)).unwrap();
        warm.let_go();
        assert_eq!((warm.limit() * PARTS) >> 20, 256);
        assert_eq!(reader[12], 3);
        assert!(!warm.has(&key(23)));
        assert!(warm.line().contains("v28_warm_shrinks=1"));
        assert!(warm.adaptive.as_ref().unwrap().next_ms.load(Relaxed) >= 15_000);
    }

    #[test]
    fn as_much_as_the_pc_has_room_for() {
        assert_eq!([None, Some(8), Some(15), Some(23), Some(31), Some(47), Some(63)].map(mib), [0, 0, 192, 192, 256, 256, 768]);
        assert!(!Warm::new(0).takes(LEAST), "switched off");
        let warm = Warm::new(PARTS << 20);
        assert!(warm.takes(1 << 20) && !warm.takes((1 << 20) + 1) && !warm.takes(LEAST - 1));
        assert!(!Warm::new(2 << 30).takes(MOST + 1));
    }

    #[test]
    fn what_was_put_there_comes_back_until_it_goes() {
        let warm = Warm::new(PARTS << 20);
        let (bytes, mut out) = (vec![7u8; 5000], vec![0u8; 6000]);
        assert_eq!(warm.get(&key(1), &mut out), None);
        warm.put(key(1), bytes.clone());
        assert_eq!(warm.get(&key(1), &mut out), Some(5000));
        assert!(out[..5000] == bytes[..] && out[5000..] == [0; 1000] && warm.has(&key(1)));
        assert_eq!(warm.get(&key(1), &mut out[..100]), None, "no room for it");
        assert_ne!(Key::of_memory(&[1], 5000), Key::of_memory(&[1], 5001), "another size is another one");
        warm.let_go();
        assert!(!warm.has(&key(1)));
    }

    /// What is asked for again and again outlasts what comes by once.
    #[test]
    fn those_asked_for_twice_stay_longer() {
        let mut part = Part::default();
        let of = |n: usize| -> Arc<Vec<u8>> { Arc::new(vec![0u8; n]) };
        for i in 0..4 {
            assert!(part.put(key(i), of(100), 400).is_empty());
        }
        assert!(part.put(key(3), of(100), 400).is_empty(), "it is there already");
        part.get(&key(0));
        assert_eq!(part.put(key(4), of(100), 400).len(), 1);
        assert!(part.kept.contains_key(&key(0)) && !part.kept.contains_key(&key(1)) && part.bytes == 400);
        // One that takes the room of three.
        assert_eq!(part.put(key(5), of(300), 400).len(), 3);
        assert_eq!((part.bytes, part.order.len(), part.kept.len()), (400, 2, 2));
        // Many small ones: no more than so many.
        let mut part = Part::default();
        (0..ENTRIES as u32 + 10).for_each(|i| drop(part.put(key(i), of(1), 1 << 20)));
        assert_eq!((part.order.len(), part.kept.len(), part.bytes), (ENTRIES, ENTRIES, ENTRIES));
    }
}
