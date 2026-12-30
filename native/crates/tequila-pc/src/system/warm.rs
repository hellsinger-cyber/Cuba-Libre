//! Streams that were unpacked a short time ago, once more: turning the camera often asks for the same ones again (docs/PC_SYSTEM.md, "Files"). The
//! rules are those of Tequila's `crates/larp-hle/src/modules/dstorage/inflate_cache.rs`, which has them from VODKA v0.7.7 (GPL-3.0-or-later):
//! sixteen parts, each with its own lock; what was asked for a second time is let go one round later than what was not; and all of it goes when the PC
//! has no memory for a read. `LARP_INFLATE_CACHE_MB`: how much there is of it (0: none; not said: by the PC's memory).
use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use super::store::Key as Asked;

const PARTS: usize = 16;
const ENTRIES: usize = 4096;
/// Larger ones are not kept, and smaller ones are quicker unpacked than looked for.
const MOST: usize = 4 << 20;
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

#[derive(Default)]
struct Part {
    bytes: usize,
    order: VecDeque<Key>,
    /// What there is, and whether it was asked for since it was looked at last.
    kept: HashMap<Key, (Arc<Vec<u8>>, bool)>,
}

impl Part {
    fn get(&mut self, key: &Key) -> Option<Arc<Vec<u8>>> {
        let (bytes, again) = self.kept.get_mut(key)?;
        *again = true;
        Some(bytes.clone())
    }

    /// Those that have to go for it, for the caller to free without the lock.
    fn put(&mut self, key: Key, bytes: Arc<Vec<u8>>, most: usize) -> Vec<Arc<Vec<u8>>> {
        let (mut gone, n) = (Vec::new(), bytes.len());
        let Entry::Vacant(place) = self.kept.entry(key) else { return gone };
        place.insert((bytes, false));
        while self.bytes + n > most || self.order.len() >= ENTRIES {
            let Some(old) = self.order.pop_front() else { break };
            let Entry::Occupied(mut entry) = self.kept.entry(old) else { continue };
            if std::mem::take(&mut entry.get_mut().1) {
                self.order.push_back(old);
                continue;
            }
            let (old, _) = entry.remove();
            self.bytes -= old.len();
            gone.push(old);
        }
        self.order.push_back(key);
        self.bytes += n;
        gone
    }
}

pub(super) struct Warm {
    parts: [Mutex<Part>; PARTS],
    /// Base limit per part. Expansion never changes which streams are eligible.
    most: usize,
    adaptive: Option<Adaptive>,
    hits: AtomicU64,
    misses: AtomicU64,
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

/// CPU-only cache. The existing 256 MiB tier can temporarily double its limit.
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

struct Adaptive {
    start: Instant,
    next_ms: AtomicU64,
    expanded: AtomicBool,
    /// Last available headroom and number of contractions.
    state: Mutex<(Room, u64)>,
}

impl Adaptive {
    fn new(room: Room) -> Self {
        Self {
            start: Instant::now(),
            next_ms: AtomicU64::new(1000),
            expanded: AtomicBool::new(expand(Some(room), false)),
            state: Mutex::new((room, 0)),
        }
    }

    /// Only read workers inserting newly unpacked streams sample Windows. Hits never poll.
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
        let before = self.expanded.load(Relaxed);
        let after = expand(room, before);
        state.0 = room.unwrap_or_default();
        state.1 += u64::from(before && !after);
        self.expanded.store(after, Relaxed);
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
        let enabled = !std::env::var("CUBA_V28_WARM").ok().is_some_and(|v| {
            ["0", "off", "false", "no"].iter().any(|off| v.trim().eq_ignore_ascii_case(off))
        });
        let warm = Warm::configured(said, enabled, memory());
        let mib = (warm.limit() * PARTS) >> 20;
        tracing::info!("files: {mib} MiB for streams unpacked a short time ago, v28_warm_auto={}", u8::from(warm.adaptive.is_some()));
        warm
    }

    fn configured(said: Option<usize>, enabled: bool, room: Option<Room>) -> Warm {
        let base = said.unwrap_or_else(|| mib(room.map(|r| r.gib))).min(2048);
        let mut warm = Warm::new(base << 20);
        if enabled && said.is_none() && base == 256 {
            warm.adaptive = room.map(Adaptive::new);
        }
        warm
    }

    fn limit(&self) -> usize {
        if self.adaptive.as_ref().is_some_and(|a| a.expanded.load(Relaxed)) { self.most * 2 } else { self.most }
    }

    fn new(bytes: usize) -> Warm {
        Warm { parts: Default::default(), most: bytes / PARTS, adaptive: None, hits: AtomicU64::new(0), misses: AtomicU64::new(0) }
    }

    /// Whether one so large is kept.
    pub(super) fn takes(&self, bytes: usize) -> bool {
        (LEAST..=MOST.min(self.most)).contains(&bytes)
    }

    fn part(&self, key: &Key) -> &Mutex<Part> {
        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(key, &mut hasher);
        &self.parts[(std::hash::Hasher::finish(&hasher) >> 60) as usize]
    }

    /// Puts it into `out`, and says how many bytes it has.
    pub(super) fn get(&self, key: &Key, out: &mut [u8]) -> Option<usize> {
        let Some(bytes) = lock(self.part(key)).get(key) else {
            self.misses.fetch_add(1, Relaxed);
            return None;
        };
        out.get_mut(..bytes.len())?.copy_from_slice(&bytes);
        self.hits.fetch_add(1, Relaxed);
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
        if self.takes(bytes.len()) {
            if let Some(adaptive) = &self.adaptive {
                adaptive.poll();
            }
            let bytes = Arc::new(bytes);
            let gone = {
                let mut part = lock(self.part(&key));
                // After a contraction drain at least 1 MiB per new insertion in an oversized
                // part. This spreads the release across reads, keeping the second-chance order.
                let most = self.limit().max(part.bytes.saturating_sub(1 << 20));
                part.put(key, bytes, most)
            };
            drop(gone);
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
        let bytes: usize = self.parts.iter().map(|part| lock(part).bytes).sum();
        let (room, shrinks) = self.adaptive.as_ref().map_or_else(Default::default, |a| {
            *a.state.lock().unwrap_or_else(|e| e.into_inner())
        });
        format!(
            "{} streams unpacked before ({} MiB of them), v28_warm_auto={} v28_warm_target_mib={} v28_warm_misses={} v28_warm_shrinks={shrinks} v28_warm_phys_mib={} v28_warm_commit_mib={}",
            self.hits.load(Relaxed), bytes >> 20, u8::from(self.adaptive.is_some()), (self.limit() * PARTS) >> 20,
            self.misses.load(Relaxed), room.physical_mib, room.commit_mib,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(i: u32) -> Key {
        Key::of_memory(&i.to_le_bytes(), 5000)
    }

    #[test]
    fn v28_warm_headroom_and_explicit_limits() {
        let ample = Room { gib: 31, physical_mib: 8192, commit_mib: 8192 };
        let limit = |v, on, r| (Warm::configured(v, on, r).limit() * PARTS) >> 20;
        assert_eq!(limit(None, true, Some(ample)), 512);
        assert_eq!(limit(None, false, Some(ample)), 256);
        assert_eq!(limit(None, true, None), 0);
        assert_eq!(limit(None, true, Some(Room { gib: 15, ..ample })), 192);
        assert_eq!(limit(None, true, Some(Room { gib: 63, ..ample })), 768);
        for n in [0, 256, 400, 4096] {
            let warm = Warm::configured(Some(n), true, Some(ample));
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
        let adaptive = Adaptive::new(Room { gib: 31, physical_mib: 9000, commit_mib: 9000 });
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
        let warm = Warm::configured(None, true, Some(Room { gib: 31, physical_mib: 9000, commit_mib: 9000 }));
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
