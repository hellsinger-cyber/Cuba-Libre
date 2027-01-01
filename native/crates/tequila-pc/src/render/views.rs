//! Every view the game's programs can ask for, by the number they ask with (`docs/PC_RENDER.md`, "Views").
//!
//! The engine keeps its persistent views in one heap and names a view by its place there; the finished programs index the card's heap
//! with the same number. So slot `n` here is record `n` there, written when the engine writes the record ([`Views::record`], from the one
//! function every creator ends in). Behind the title's slots lie ours: the arena as one raw view, the four views every signature has
//! (tables, shifts, a null, strides), and a ring for the views of one draw ([`Blocks`]).
//!
//! Two heaps hold the same slots: the one programs see and a plain one that runs of views are copied from (reading the seen one is slow).
//!
//! A program gets its views by a table of **words**, one for each entry: the slot's number, for a raw view with its shift, or the short
//! address of constants. The engine's ready tables are runs of its persistent records, so the words of all of those, in their order, are
//! those tables' words already ([`Views::table`]): nothing is copied for them, and a record written anew is right in every table.
//!
//! What the engine puts into a ready table is as a rule a copy of another persistent record, once a frame each. The place in the table has
//! no view of its own then: its words name the other's ([`Views::entry`], [`Places`]). A persistent view itself is always in the slot with its
//! place's number, for programs that find that number in the game's data.
//!
//! A texture of the game's files can take milliseconds to be there: its slot holds nothing until it is. All of them are ours ([`Files`], which
//! tells the slots when something has come, [`Shows`]): those the engine streams, those it loads with a resource, and those it writes itself into
//! memory of its own. A texture the game draws or computes is made when it first does ([`Textures::of`]): its slots hold nothing until then
//! ([`Views::born`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::cvv;
use super::decode::{self, BufferView, Form, Why};
use super::fast::Map;
use super::files::{self, FileTexture, Files, Seen, Shows};
use super::places::Places;
use super::rays::Rays;
use super::records::{self, SHAPES, Says, Shapes, Words};
use super::resources::{self, Hears, Name, What};
use super::samplers::{self, Samplers};
use super::slow::{self, On};
use super::space::{Space, Wants};
use super::textures::{Shape, Tex, Textures, as_desc};
use crate::d3d::err;
use crate::system::pieces;
use crate::title::get;

/// Slots of the title's records (`view_heap_layout.hlsli`: the numbers are built into the programs).
pub(crate) const TITLE: u32 = 606_782;
/// Beside the length of a buffer view: it is one for writing.
const UNORDERED: u32 = 1 << 31;
/// A view of nothing.
pub(crate) const NULL: u32 = 606_782;
/// The first 2 GiB of the title's space as one raw view: the arena, whose pieces are named by their address in the table's word.
pub(crate) const ARENA: u32 = 606_783;
/// t252..t255 of every root signature.
pub(crate) const SYSTEM: u32 = 606_784;
const RING: u32 = SYSTEM + 4;
pub(crate) const SLOTS: u32 = 1_000_000;
/// Views a recorder takes at a time.
pub(crate) const BLOCK: u32 = 256;
/// Bytes the arena's view shows.
pub(crate) const ARENA_BYTES: u64 = 0x7fff_0000;
/// Entries of the shift and stride lists.
const LISTED: u32 = 1 << 21;
/// No card's address has more bits.
const ADDRESS: u32 = 48;
/// Samplers of the title's heap.
pub(crate) const SAMPLERS: u32 = 128;
/// Samplers of ours: programs name them by number too, some with a number of up to eleven bits.
const SAMPLER_SLOTS: u32 = 2048;
/// Frames after which no list reads a view that was written over, or a place that was given back.
pub(super) const FRAMES: u64 = 6;
/// The same for a block of the ring. (The engine lets the card fall two frames behind at most: it has its ready tables twice.)
const RING_FRAMES: usize = 4;
/// Frames in which every persistent slot is looked at once ([`Views::look_through`]).
const ROUND: u32 = 32;
/// How long after a buffer's views the engine has said that it made the buffer.
const ANNOUNCED: Duration = Duration::from_micros(200);
/// The bytes of the persistent records' words at the beginning of the tables' buffer: once plain, once with the shifts of raw views.
pub(crate) const WORDS: u64 = (2 * 4 * TITLE as u64).next_multiple_of(65536);
/// A word with this bit names bytes: the rest is a short address divided by 16.
pub(crate) const BYTES: u32 = 1 << 31;

/// The word that names constants or raw bytes at a short address.
#[inline]
pub(crate) fn short_word(short: u64) -> u32 {
    BYTES | (short / 16) as u32
}

/// The unsigned format with the layout of a 16-bit float or signed one.
fn unsigned_twin(format: u32) -> Option<u32> {
    match format {
        10 | 14 => Some(12),
        34 | 38 => Some(36),
        54 | 59 => Some(57),
        _ => None,
    }
}

/// A buffer of ours the processor writes in place.
pub(crate) struct Mapped {
    pub(crate) resource: ID3D12Resource,
    pub(crate) va: u64,
    pub(crate) cpu: usize,
    pub(crate) bytes: u64,
    /// Its address in the title's space, below [`super::space::SHORT`] (0: it has none).
    pub(crate) short: u64,
}

impl Mapped {
    pub(crate) fn new(device: &ID3D12Device, bytes: u64) -> Result<Mapped, String> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut r: Option<ID3D12Resource> = None;
        let heap = D3D12_HEAP_DESC {
            SizeInBytes: bytes.next_multiple_of(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT.into()),
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
            Alignment: D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT.into(),
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
        };
        // SAFETY: a plain creation, mapped for good.
        unsafe {
            if cvv::by_windows(device) {
                device.CreateCommittedResource(&heap.Properties, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut r)
            } else {
                // (The buffer keeps its heap.)
                device.CreatePlacedResource(&cvv::heap(device, &heap)?, 0, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut r)
            }
            .map_err(err("a mapped buffer"))?;
            let resource = r.ok_or("no buffer")?;
            let mut cpu = std::ptr::null_mut();
            resource.Map(0, None, Some(&mut cpu)).map_err(err("its mapping"))?;
            Ok(Mapped { va: resource.GetGPUVirtualAddress(), cpu: cpu as usize, resource, bytes, short: 0 })
        }
    }

    #[inline]
    pub(crate) fn put(&self, entry: u32, word: u32) {
        debug_assert!(u64::from(entry) * 4 < self.bytes);
        // SAFETY: inside the mapping, which lives as long as we do.
        unsafe { (self.cpu as *mut u32).add(entry as usize).write_volatile(word) }
    }
}

// SAFETY: the resource is free-threaded, the rest numbers.
unsafe impl Send for Mapped {}
// SAFETY: as above.
unsafe impl Sync for Mapped {}

/// A heap by its numbers.
struct Heap {
    heap: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: usize,
}

impl Heap {
    fn new(device: &ID3D12Device, kind: D3D12_DESCRIPTOR_HEAP_TYPE, count: u32, seen: bool) -> Result<Heap, String> {
        let flags = if seen { D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE } else { D3D12_DESCRIPTOR_HEAP_FLAG_NONE };
        // SAFETY: plain creations and queries.
        unsafe {
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: count, Flags: flags, NodeMask: 0 })
                .map_err(err("a descriptor heap"))?;
            let gpu = if seen { heap.GetGPUDescriptorHandleForHeapStart().ptr } else { 0 };
            Ok(Heap { cpu: heap.GetCPUDescriptorHandleForHeapStart().ptr, gpu, step: device.GetDescriptorHandleIncrementSize(kind) as usize, heap })
        }
    }
    #[inline]
    fn at(&self, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.cpu + slot as usize * self.step }
    }
    #[inline]
    fn card(&self, slot: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.gpu + u64::from(slot) * self.step as u64 }
    }
}

// SAFETY: descriptor heaps are free-threaded; writes to one slot at a time are the caller's to order.
unsafe impl Send for Heap {}
// SAFETY: as above.
unsafe impl Sync for Heap {}

/// Blocks of something used round and round, each for some frames.
pub(crate) struct Blocks {
    count: u64,
    next: AtomicU64,
    /// Blocks before this one are free again.
    done: AtomicU64,
    /// Where each of the last frames ended.
    ends: Mutex<VecDeque<u64>>,
    /// Blocks handed out though a list may still read them.
    pub(crate) over: AtomicU64,
    pub(crate) most: AtomicU64,
}

impl Blocks {
    pub(crate) fn new(count: u64) -> Blocks {
        Blocks {
            count,
            next: AtomicU64::new(0),
            done: AtomicU64::new(0),
            ends: Mutex::new(VecDeque::new()),
            over: AtomicU64::new(0),
            most: AtomicU64::new(0),
        }
    }
    pub(crate) fn take(&self) -> u64 {
        let n = self.next.fetch_add(1, Relaxed);
        if n - self.done.load(Relaxed) >= self.count {
            self.over.fetch_add(1, Relaxed);
        }
        n % self.count
    }
    pub(crate) fn frame(&self) {
        let mut ends = self.ends.lock().unwrap_or_else(|e| e.into_inner());
        let next = self.next.load(Relaxed);
        self.most.fetch_max(next - ends.back().copied().unwrap_or(0), Relaxed);
        ends.push_back(next);
        if ends.len() > RING_FRAMES {
            self.done.store(ends.pop_front().unwrap_or(0), Relaxed);
        }
    }
}

/// Copies of constants that lie where the programs cannot name them, each as long as a slot shows it.
struct Copies {
    memory: Mapped,
    /// Places that are free, by size (256 bytes and its doubles), and where nothing was ever put.
    free: [Vec<u64>; 9],
    next: u64,
    /// The copy a slot shows: its size and its place.
    of: HashMap<u32, (usize, u64)>,
    /// Copies no slot shows any more, and since when.
    old: VecDeque<(u64, usize, u64)>,
    /// Some of the frame's: where they are from and a sum of what was there, to see whether the engine still writes there.
    look: Vec<(u64, u32, u64)>,
}

/// Bytes for all of them.
const COPIES: u64 = 32 << 20;
/// Copies of a frame that are looked at again.
const LOOKS: usize = 64;

impl Copies {
    /// A place for `size` bytes that `slot` shows from now on.
    fn place(&mut self, slot: u32, size: u32, frame: u64) -> Option<u64> {
        let class = (size.next_power_of_two().max(256) / 256).trailing_zeros() as usize;
        let at = match self.free.get_mut(class)?.pop() {
            Some(at) => at,
            None if self.next + (256 << class) <= self.memory.bytes => {
                self.next += 256 << class;
                self.next - (256 << class)
            }
            None => return None,
        };
        if let Some((class, at)) = self.of.insert(slot, (class, at)) {
            self.old.push_back((frame, class, at));
        }
        Some(at)
    }

    fn frame(&mut self, now: u64) {
        while self.old.front().is_some_and(|(since, ..)| since + FRAMES <= now) {
            let (_, class, at) = self.old.pop_front().expect("just seen");
            self.free[class].push(at);
        }
    }
}

/// A sum over the title's bytes.
///
/// # Safety
/// They are readable.
unsafe fn sum(address: u64, size: u32) -> u64 {
    // SAFETY: the caller's.
    let bytes = unsafe { std::slice::from_raw_parts(address as *const u8, size as usize) };
    bytes.chunks(8).fold(0xcbf2_9ce4_8422_2325, |sum, c| {
        let mut w = [0; 8];
        w[..c.len()].copy_from_slice(c);
        (sum ^ u64::from_le_bytes(w)).wrapping_mul(0x100_0000_01b3).rotate_left(23)
    })
}

/// What a slot's view shows, alive as long as the slot says so.
#[derive(Clone)]
enum Keep {
    Ours(Arc<Tex>, Own),
    File(FileTexture),
    /// An SRV of a structure. Its memory is retired by Rays, independently of this slot.
    Lamp,
}

// Cuba Libre v1.1.0, adapted from DKSuspect's Suspect 3.1.1 Native patches
// f4a069e3 and 356524d6. See shows_structure in trace_shadow_rays.hlsli.
// Only the GPU shift table gets this tag. It must never enter a CPU buffer offset.
const LIGHT_TLAS: u32 = 0x80;

struct LampSlot {
    slot: u32,
    turn: u32,
    address: u64,
    epoch: Option<u64>,
    since: u64,
    prepared: bool,
    visible: bool,
}

impl LampSlot {
    fn accepts(slot: u32, address: u64) -> bool {
        slot < TITLE && address != 0 && address % super::field::ALIGN == 0
    }

    /// The descriptor must be valid for every list that can see the tag, even after
    /// address reuse. Count from first observation, not the age of the underlying TLAS.
    fn ready(&mut self, epoch: Option<u64>, now: u64) -> bool {
        if self.epoch != epoch {
            self.epoch = epoch;
            self.since = now;
        }
        epoch.is_some() && now.saturating_sub(self.since) >= FRAMES
    }
}

/// What a view of a texture of ours was asked for with ([`Views::own`]): it is asked for once more when that texture goes to rest.
#[derive(Clone, Copy)]
struct Own {
    object: usize,
    words: Option<[u32; 10]>,
    unordered: bool,
}

/// How long work that is done only once waits for a texture whose bytes are on their way ([`Views::bring`]).
const BRING: Duration = Duration::from_millis(50);
/// Tequila v0.8.1: allow the last complete video/depth image to stay a little longer.
/// Keep R6's exact write sequence instead of replacing it with a modulo arrival count.
const BRING_AGAIN: Duration = Duration::from_millis(8);

fn bring_limit(waits: u32, asked: Option<u32>) -> Duration {
    // The slot must already have received a version covering at least sixteen writes.
    // A first upload, a changed slot and one-shot file textures retain their original deadline.
    if asked.is_some() && waits / WRITTEN >= 16 { BRING_AGAIN } else { BRING }
}

/// What a slot waits for ([`Views::waits`]): a texture of the files is on its way to it, and it is worth waiting for (nobody has in vain). Above these
/// two bits: up to which of the title's writes it shows one the title writes itself (`written` of [`Seen::Here`], but for its highest bits).
const COMING: u32 = 1;
const WORTH: u32 = 2;
const WRITTEN: u32 = 4;

/// Whether who came when the title had written `asked` times (`None`: it is no texture the title writes) need not wait at a slot with these bits.
fn has_come(waits: u32, asked: Option<u32>) -> bool {
    // (The difference of two numbers without their highest bits, less than zero in its upper half.)
    waits & COMING == 0 || asked.is_some_and(|n| (waits / WRITTEN * WRITTEN).wrapping_sub(n.wrapping_mul(WRITTEN)) as i32 >= 0)
}

/// A concurrent publication may have covered the requested write since Recorder::bring.
fn needs_hurry(state: u32, asked: Option<u32>) -> bool {
    state & WORTH != 0 && !has_come(state, asked)
}

/// Under Places::making, only the original binding and unchanged wait state may lose WORTH.
/// A first upload on a replacement binding must still get its full opportunity to arrive.
fn expire_wait(waits: &AtomicU32, state: u32, same_binding: bool) -> bool {
    same_binding && state & WORTH != 0 && waits.compare_exchange(state, state & !WORTH, Release, Relaxed).is_ok()
}

/// A slot that shows a texture of the files' kind.
/// A view of a texture of ours nothing was done with yet: the slot shows nothing, in its turn `turn`.
struct Unborn {
    slot: u32,
    turn: u32,
    /// What the view was asked for with ([`Views::own`]).
    shape: [u32; 14],
    words: Option<[u32; 10]>,
    unordered: bool,
}

struct Shown {
    /// Its object, or its address where the view has no object.
    what: u64,
    says: Says,
    turn: u32,
}

#[derive(Default)]
pub(crate) struct Counts {
    /// Slots with a texture that were emptied because their place borrows another's, and those found showing one they did not keep.
    vacated: AtomicU64,
    stale: AtomicU64,
    pub(crate) records: AtomicU64,
    buffers: AtomicU64,
    constants: AtomicU64,
    ours: AtomicU64,
    files: AtomicU64,
    files_shown: AtomicU64,
    /// Views of textures of the files that have no memory yet. (The engine writes them anew when they do.)
    empty: AtomicU64,
    /// Waited for, for work that may be done only once ([`Views::bring`]): came, did not, microseconds in all, the longest.
    brought: AtomicU64,
    without: AtomicU64,
    bringing: AtomicU64,
    bringing_most: AtomicU64,
    avoided_hurry: AtomicU64,
    preserved_wait: AtomicU64,
    wait_probe_us: AtomicU64,
    samplers: AtomicU64,
    /// Records past the title's slots, and the highest number seen.
    beyond: AtomicU64,
    highest: AtomicU64,
    /// Typed views that begin between two texels of the buffer they lie in.
    between: AtomicU64,
    /// Views of one draw, and those of memory nobody had said a buffer lies in.
    transient: AtomicU64,
    loose: AtomicU64,
    /// Views written again because their buffer got other memory ([`Views::moved`]).
    moved: AtomicU64,
    /// Constants without a short address: programs that take them for raw bytes read nothing.
    long: AtomicU64,
    /// Constants that begin between two multiples of 256 bytes.
    off: AtomicU64,
    /// Places of ready tables the engine wrote, and those of them that hold a copy of another place's record.
    entries: AtomicU64,
    same: AtomicU64,
    /// Places that borrowed a view and got their own because the other place was written anew.
    given: AtomicU64,
    /// Textures of ours nobody held any more but a place that was given back, and their bytes.
    ended: AtomicU64,
    ended_bytes: AtomicU64,
    /// Records the emulation wrote because ours have no room for what the title said.
    no_room: AtomicU64,
    /// Constants copied to where programs can name them, their bytes, and of those looked at again the ones that had changed.
    copied: AtomicU64,
    copied_bytes: AtomicU64,
    changed: AtomicU64,
    lamps_seen: AtomicU64,
    lamps_visible: AtomicU64,
    lamps_published: AtomicU64,
}

/// See the module.
pub(crate) struct Views {
    device: ID3D12Device,
    seen: Heap,
    plain: Heap,
    samplers: Heap,
    /// Formats the card reads buffers in, and those shaders write them in: a bit for each. (A view in another takes the card down.)
    texels: [u128; 2],
    shifts: Mapped,
    pub(super) rt_lights: bool,
    lamps: Mutex<Vec<LampSlot>>,
    strides: Mapped,
    /// The draws' tables (t252), the persistent records' words first.
    pub(crate) tables: Arc<Mapped>,
    /// The shift of each slot in dwords, for the processor.
    shift_of: Box<[AtomicU8]>,
    /// The word that stands for the slot's constants by a short address (0: there is none).
    short_of: Box<[AtomicU32]>,
    /// The card's address of the first byte of a slot's buffer view or constants (0: it shows none).
    /// (In the bits above the address, for constants, their bytes less one.)
    va_of: Box<[AtomicU64]>,
    /// How many bytes a slot's buffer view shows (0: it shows none; constants do not count), and the number of the texture of ours it shows (0: none).
    /// For [`super::overlap`].
    len_of: Box<[AtomicU32]>,
    texture_of: Box<[AtomicU32]>,
    /// The texture whose view stands in a persistent slot, by its interface's address (0: none), whether the slot keeps it or not.
    stands_in: Box<[AtomicUsize]>,
    /// Places that borrow another's slot, whose own shows a texture yet, and since which frame.
    vacant: Mutex<VecDeque<(u64, u32)>>,
    /// The words tables have for a persistent place, as they were written last: plain, and packed above.
    told: Box<[AtomicU64]>,
    places: Places,
    shapes: Shapes,
    described: Samplers,
    /// The record of each sampler the card was told of, and what was added to them.
    sampled: Mutex<((u32, u32), HashMap<u32, samplers::Record>)>,
    /// The slots that show textures of the files' kind. Such a texture is ours as soon as something is copied into it.
    shows: ShardMap<Shown>,
    /// Views of textures of ours nothing was done with so far, by the object: their slots show nothing.
    unborn: Mutex<Map<usize, Vec<Unborn>>>,
    /// Counts each slot's writes: what a thread brings for an older one is let go.
    turns: Box<[AtomicU32]>,
    /// The handle each slot shows, or showed last, a texture of the files of.
    whose: Box<[AtomicU64]>,
    /// Which slots wait for a texture of the files ([`COMING`]). Whoever writes one has [`Places::making`] of the slot.
    waits: Box<[AtomicU32]>,
    keeps: ShardMap<Keep>,
    /// What was written over, until no list reads it.
    old: Mutex<VecDeque<(u64, Keep)>>,
    frame: AtomicU64,
    /// [`Views::let_go_of`].
    went: AtomicU64,
    pub(crate) blocks: Blocks,
    copies: Mutex<Copies>,
    /// The card's address of their memory, and the short one.
    copies_at: (u64, u64),
    pub(crate) space: Arc<Space>,
    pub(crate) textures: Arc<Textures>,
    /// Who has the textures of the game's files.
    pub(crate) files: Arc<Files>,
    /// Buffer views of memory nothing stood behind when they were written: the slot, its turn, and what the record says.
    bare: Mutex<Vec<(Instant, u32, u32, Says)>>,
    any_bare: AtomicBool,
    /// Views of the title's own memory where that may be another soon ([`Space::may_go`]): the bytes, the slot, its turn, and what the record says.
    loose: Mutex<Vec<([u64; 2], u32, u32, Says)>>,
    pub(crate) counts: Counts,
    nulls: Mutex<HashMap<String, u64>>,
}

const SHARDS: usize = 64;

// Cuba Libre 4.6, adapted from Sebastiannnnnnnnnnnnnnnn's Tequila views
// optimization (Ememas07/tequila #110, d0396d1eb909, GPL-3.0-or-later).
// Only engine-owned integer slots use the fast map. Keep 64 shards and
// the existing writer/eviction lock ordering, including the v2.1 bit sweep.
#[repr(align(64))]
struct Pad<T>(T);

/// Keep independent shard locks off shared cache lines and use `fast::Map`
/// for `u32` slot keys (`CUBA_V46_VIEWS=0` restores packed `HashMap`).
enum ShardMap<V> {
    Fast(Box<[Pad<Mutex<Map<u32, V>>>]>),
    Legacy(Box<[Mutex<HashMap<u32, V>>]>),
}

enum ShardGuard<'a, V> {
    Fast(MutexGuard<'a, Map<u32, V>>),
    Legacy(MutexGuard<'a, HashMap<u32, V>>),
}

impl<V> ShardMap<V> {
    fn new(fast: bool) -> Self {
        if fast {
            Self::Fast((0..SHARDS).map(|_| Pad(Mutex::new(Map::default()))).collect())
        } else {
            Self::Legacy((0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect())
        }
    }

    #[inline]
    fn lock(&self, slot: u32) -> ShardGuard<'_, V> {
        self.lock_shard(slot as usize % SHARDS)
    }

    #[inline]
    fn lock_shard(&self, index: usize) -> ShardGuard<'_, V> {
        match self {
            Self::Fast(all) => ShardGuard::Fast(all[index].0.lock().unwrap_or_else(|e| e.into_inner())),
            Self::Legacy(all) => ShardGuard::Legacy(all[index].lock().unwrap_or_else(|e| e.into_inner())),
        }
    }

    #[cfg(test)]
    fn shard_ptr(&self, index: usize) -> usize {
        match self {
            Self::Fast(all) => std::ptr::from_ref(&all[index].0).addr(),
            Self::Legacy(all) => std::ptr::from_ref(&all[index]).addr(),
        }
    }
}

impl<V> ShardGuard<'_, V> {
    #[inline]
    fn get(&self, slot: &u32) -> Option<&V> {
        match self {
            Self::Fast(m) => m.get(slot),
            Self::Legacy(m) => m.get(slot),
        }
    }

    #[inline]
    fn contains_key(&self, slot: &u32) -> bool {
        match self {
            Self::Fast(m) => m.contains_key(slot),
            Self::Legacy(m) => m.contains_key(slot),
        }
    }

    #[inline]
    fn insert(&mut self, slot: u32, value: V) -> Option<V> {
        match self {
            Self::Fast(m) => m.insert(slot, value),
            Self::Legacy(m) => m.insert(slot, value),
        }
    }

    #[inline]
    fn remove(&mut self, slot: &u32) -> Option<V> {
        match self {
            Self::Fast(m) => m.remove(slot),
            Self::Legacy(m) => m.remove(slot),
        }
    }

    #[inline]
    fn retain(&mut self, f: impl FnMut(&u32, &mut V) -> bool) {
        match self {
            Self::Fast(m) => m.retain(f),
            Self::Legacy(m) => m.retain(f),
        }
    }

    #[inline]
    fn iter(&self) -> std::collections::hash_map::Iter<'_, u32, V> {
        match self {
            Self::Fast(m) => m.iter(),
            Self::Legacy(m) => m.iter(),
        }
    }
}

// Cuba Libre 2.1, adapted from Tequila #392. One bit per slot in this
// frame's sweep. No allocator or shared scratch in the normal case.
const SWEEP_SIZE: usize = TITLE.div_ceil(ROUND) as usize;
const SWEEP_WORDS: usize = SWEEP_SIZE.div_ceil(SHARDS).div_ceil(64);
type SweepBits = [u64; SWEEP_WORDS];

fn occupied_by_shard(first: usize, slots: &[AtomicUsize]) -> [SweepBits; SHARDS] {
    debug_assert!(slots.len() <= SWEEP_SIZE);
    let mut groups = [[0; SWEEP_WORDS]; SHARDS];
    for (offset, place) in slots.iter().enumerate() {
        if place.load(Acquire) != 0 {
            let row = offset / SHARDS;
            groups[(first + offset) % SHARDS][row / 64] |= 1u64 << (row % 64);
        }
    }
    groups
}

// A sweep can start in the middle of a shard cycle. Each row represents
// SHARDS slots counted from first, so a shard occurs at most once per row.
fn occupied_slots(first: usize, shard: usize, bits: SweepBits) -> impl Iterator<Item = u32> {
    let base = first + (shard + SHARDS - first % SHARDS) % SHARDS;
    bits.into_iter().enumerate().flat_map(move |(word, mut mask)| {
        std::iter::from_fn(move || {
            if mask == 0 { return None }
            let bit = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            Some((base + (word * 64 + bit) * SHARDS) as u32)
        })
    })
}

// A new, fragmented draw table used to need one CopyDescriptorsSimple
// call per contiguous source range. Keep the same ranges and their order.
// Bound temporary storage and leave one- and two-range copies alone.
const DRAW_COPY_LIMIT: usize = 16;

fn draw_ranges(from: &[u32], starts: &mut [u32; DRAW_COPY_LIMIT], sizes: &mut [u32; DRAW_COPY_LIMIT]) -> usize {
    if !(3..=DRAW_COPY_LIMIT).contains(&from.len()) { return 0 }
    let mut n = 0;
    for &slot in from {
        if n > 0 && slot == starts[n - 1] + sizes[n - 1] {
            sizes[n - 1] += 1;
        } else {
            starts[n] = slot;
            sizes[n] = 1;
            n += 1;
        }
    }
    n
}

impl Views {
    /// `tables`: the buffer the draws' tables are written to (t252), longer than [`WORDS`].
    pub(crate) fn new(
        device: &ID3D12Device,
        space: Arc<Space>,
        textures: Arc<Textures>,
        tables: Arc<Mapped>,
        files: Arc<Files>,
    ) -> Result<Arc<Views>, String> {
        let requested = std::env::var("CUBA_LIBRE_V11_RT_LIGHTS").is_ok_and(|v| v.trim() == "1");
        let rt_lights = requested && super::rays::of_nvidia(device) && super::card::rays_of(device) >= D3D12_RAYTRACING_TIER_1_1.0 && super::light::rays();
        if requested && !rt_lights {
            tracing::warn!("Cuba Libre v1.1: local RT light views unavailable (require NVIDIA, DXR 1.1 and active RT), using standard views");
        } else {
            tracing::info!("Cuba Libre v1.1: local RT light views enabled={rt_lights}, original quality limits retained");
        }
        let fast_views = super::dlss_inputs::says("CUBA_V46_VIEWS") && super::dlss_inputs::says("LARP_PC_VIEWS_SHARD_OPT");
        tracing::info!("Cuba Libre 4.6 v46_views={} shards={SHARDS}", u8::from(fast_views));
        let copies = space.near_constant_backup(COPIES)?;
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let v = Arc::new(Views {
            device: device.clone(),
            seen: Heap::new(device, kind, SLOTS, true)?,
            plain: Heap::new(device, kind, SLOTS, false)?,
            samplers: Heap::new(device, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, SAMPLER_SLOTS, true)?,
            texels: texels(device),
            shifts: Mapped::new(device, u64::from(LISTED) * 4)?,
            rt_lights,
            lamps: Mutex::default(),
            strides: Mapped::new(device, u64::from(LISTED) * 4)?,
            tables,
            shift_of: (0..SLOTS).map(|_| AtomicU8::new(0)).collect(),
            short_of: (0..SLOTS).map(|_| AtomicU32::new(0)).collect(),
            va_of: (0..SLOTS).map(|_| AtomicU64::new(0)).collect(),
            len_of: (0..SLOTS).map(|_| AtomicU32::new(0)).collect(),
            texture_of: (0..SLOTS).map(|_| AtomicU32::new(0)).collect(),
            stands_in: (0..TITLE).map(|_| AtomicUsize::new(0)).collect(),
            vacant: Mutex::default(),
            told: (0..TITLE).map(|_| AtomicU64::new(0)).collect(),
            places: Places::new(TITLE),
            shapes: Shapes::new(SHAPES),
            described: Samplers::new(),
            sampled: Mutex::new((samplers::goes_by(), HashMap::new())),
            shows: ShardMap::new(fast_views),
            unborn: Mutex::default(),
            turns: (0..TITLE).map(|_| AtomicU32::new(0)).collect(),
            whose: (0..TITLE).map(|_| AtomicU64::new(0)).collect(),
            waits: (0..TITLE).map(|_| AtomicU32::new(0)).collect(),
            keeps: ShardMap::new(fast_views),
            old: Mutex::new(VecDeque::new()),
            frame: AtomicU64::new(0),
            went: AtomicU64::new(0),
            blocks: Blocks::new(u64::from((SLOTS - 1 - RING) / BLOCK)),
            copies_at: (copies.va, copies.short),
            copies: Mutex::new(Copies {
                memory: copies,
                free: Default::default(),
                next: 0,
                of: HashMap::new(),
                old: VecDeque::new(),
                look: Vec::new(),
            }),
            space,
            textures,
            files,
            bare: Mutex::new(Vec::new()),
            any_bare: AtomicBool::new(false),
            loose: Mutex::new(Vec::new()),
            counts: Counts::default(),
            nulls: Mutex::new(HashMap::new()),
        });
        let me: Weak<Self> = Arc::downgrade(&v);
        v.files.shown_by(me);
        for slot in 0..SLOTS {
            v.null(slot, 4);
        }
        for s in 0..SAMPLER_SLOTS {
            v.sampler(s, &as_desc::<D3D12_SAMPLER_DESC, 13>(&[0x15, 1, 1, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0x7f7f_ffff]));
        }
        let (window, at) = v.space.place_of_any(0).ok_or("the space has no first window")?;
        debug_assert_eq!(at, 0);
        v.raw(ARENA, window, 0, (ARENA_BYTES / 4) as u32);
        for (n, m) in [(0, &*v.tables), (1, &v.shifts), (3, &v.strides)] {
            v.raw(SYSTEM + n, &m.resource, 0, (m.bytes / 4) as u32);
        }
        v.says(ARENA, 0, 0, 0, 1);
        Ok(v)
    }

    /// The whole texture of the files that the title has a handle of, for a list that is recorded now.
    pub(crate) fn whole_file(&self, handle: u64) -> Option<FileTexture> {
        let t = self.files.now(handle, None, BRING)?;
        self.past(Keep::File(t.clone()));
        Some(t)
    }

    /// The same of a texture the title fills itself, by its memory. `known`: only one that was asked for before.
    pub(crate) fn whole_in_memory(&self, address: u64, shape: &[u32; 14], known: bool) -> Option<FileTexture> {
        self.whole_file(if known { self.files.known(address, shape) } else { self.files.plain(address, shape) }?)
    }

    /// Keeps something until no list reads it.
    fn past(&self, k: Keep) {
        self.old.lock().unwrap_or_else(|e| e.into_inner()).push_back((self.frame.load(Relaxed), k));
    }

    /// The heaps every list of ours sets.
    pub(crate) fn heaps(&self) -> [Option<ID3D12DescriptorHeap>; 2] {
        [Some(self.seen.heap.clone()), Some(self.samplers.heap.clone())]
    }
    #[inline]
    pub(crate) fn card(&self, slot: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        self.seen.card(slot)
    }
    #[inline]
    pub(crate) fn sampler_card(&self, slot: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        self.samplers.card(slot)
    }
    /// A slot of the ring's block.
    #[inline]
    pub(crate) fn ring_slot(block: u64, n: u32) -> u32 {
        RING + block as u32 * BLOCK + n
    }

    /// Builds the descriptor words for a null unordered-access view of the requested dimension.
    fn null_uav_words(dimension: u32) -> [u32; 10] {
        let mut w = [0u32; 10];
        (w[0], w[1]) = (28, dimension);
        match dimension {
            decode::BUFFER => (w[0], w[4], w[8]) = (39, 1, 1),
            3 | 5 | 8 => w[4] = 1,
            2 | 4 => {}
            _ => w[1] = 4,
        }
        w
    }

    /// A slot that shows nothing, for programs that read it as a view of this kind, or write to it. The kind has to be right: what a
    /// program finds in a view of another is not said in Direct3D.
    fn nothing(&self, slot: u32, unordered: bool, dimension: u32) {
        if !unordered {
            return self.null(slot, dimension.clamp(1, 10));
        }
        self.says(slot, 0, 0, 0, 0);
        let w = Self::null_uav_words(dimension);
        for h in [&self.plain, &self.seen] {
            // SAFETY: a view of nothing in our own heap.
            unsafe { self.device.CreateUnorderedAccessView(None, None, Some(&as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&w)), h.at(slot)) };
        }
    }

    /// A slot of ours that shows nothing.
    pub(crate) fn null(&self, slot: u32, dimension: u32) {
        self.says(slot, 0, 0, 0, 0);
        let mut w = [0u32; 10];
        (w[0], w[1], w[2]) = (28, dimension, D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING);
        match dimension {
            decode::BUFFER => (w[0], w[8]) = (39, 1),
            3 | 5 => (w[5], w[7]) = (1, 1),
            7 => w[5] = 1,
            10 => (w[5], w[7]) = (1, 1),
            _ => w[5] = 1,
        }
        for h in [&self.plain, &self.seen] {
            // SAFETY: a view of nothing in our own heap.
            unsafe { self.device.CreateShaderResourceView(None, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&w)), h.at(slot)) };
        }
    }

    fn raw(&self, slot: u32, buffer: &ID3D12Resource, first: u64, dwords: u32) {
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV { FirstElement: first, NumElements: dwords, StructureByteStride: 0, Flags: D3D12_BUFFER_SRV_FLAG_RAW },
            },
        };
        for h in [&self.plain, &self.seen] {
            // SAFETY: a view of a live buffer in our own heap.
            unsafe { self.device.CreateShaderResourceView(buffer, Some(&desc), h.at(slot)) };
        }
    }

    /// What programs and the recorder are told of the slot beside its view: the card's address of its bytes, the word with their short
    /// address, and its entries in the shift and stride lists.
    fn says(&self, slot: u32, va: u64, short: u32, shift: u32, stride: u32) {
        self.says_all(slot, va, 0, short, shift, stride);
    }

    /// The same of constants, so many bytes of them.
    fn says_all(&self, slot: u32, va: u64, size: u32, short: u32, shift: u32, stride: u32) {
        self.shifts.put(slot, shift);
        self.strides.put(slot, stride);
        let at = slot as usize;
        debug_assert!(va >> ADDRESS == 0);
        if let Some(stands) = self.stands_in.get(at) {
            stands.store(0, Release);
        }
        self.va_of[at].store(va | u64::from(size.clamp(1, 0x1_0000) - 1) << ADDRESS, Relaxed);
        self.len_of[at].store(0, Relaxed);
        self.short_of[at].store(short, Relaxed);
        self.shift_of[at].store((shift / 4) as u8, Release);
        if slot < TITLE {
            self.tell(slot);
        }
    }

    /// Writes the words with which tables name the view of persistent place `place`. (Whoever does so has [`Places::making`] of it.)
    fn tell(&self, place: u32) {
        let of = self.of(place);
        let (plain, packed) = (self.word(of, false), self.word(of, true));
        let both = u64::from(plain) | u64::from(packed) << 32;
        if self.told[place as usize].swap(both, Relaxed) != both {
            self.tables.put(place, plain);
            self.tables.put(place + TITLE, packed);
        }
    }

    /// The slot with the view of persistent place `place`: its own, or that of the record it holds a copy of.
    #[inline]
    pub(crate) fn of(&self, place: u32) -> u32 {
        self.places.of(place)
    }

    /// Slot `slot` has been written: whoever borrows it has the same words for it.
    fn tell_borrowers(&self, slot: u32) {
        for place in self.places.borrowers(slot) {
            let _making = self.places.making(place);
            self.tell(place);
        }
    }

    /// How many dwords behind a multiple of 16 bytes the bytes of a slot's raw view begin.
    #[inline]
    pub(super) fn shifts_at(&self) -> u64 {
        self.shifts.va
    }

    #[inline]
    pub(crate) fn shift(&self, slot: u32) -> u32 {
        u32::from(self.shift_of[slot as usize].load(Acquire))
    }

    /// The word that names the slot itself; `packed`: the program takes a raw view's shift from it.
    #[inline]
    pub(crate) fn slot_word(&self, slot: u32, packed: bool) -> u32 {
        if packed { slot | u32::from(self.shift_of[slot as usize].load(Acquire)) << 28 } else { slot }
    }
    /// The word a table has for the slot: a short address where its constants have one.
    #[inline]
    pub(crate) fn word(&self, slot: u32, packed: bool) -> u32 {
        match self.short_of[slot as usize].load(Relaxed) {
            0 => self.slot_word(slot, packed),
            short => short,
        }
    }
    /// Whether the slot's constants are named by a short address in tables.
    #[inline]
    pub(crate) fn is_short(&self, slot: u32) -> bool {
        self.short_of[slot as usize].load(Relaxed) != 0
    }
    /// The card's address of the first byte the title's view shows (0: it is no view of bytes).
    #[inline]
    pub(crate) fn va(&self, slot: u32) -> u64 {
        self.bytes(slot).0
    }
    /// The same, and how many bytes there are, if they are constants (else 0).
    #[inline]
    pub(crate) fn bytes(&self, slot: u32) -> (u64, u32) {
        let word = self.va_of[slot as usize].load(Relaxed);
        let size = (word >> ADDRESS) as u32;
        (word & ((1 << ADDRESS) - 1), if size == 0 { 0 } else { size + 1 })
    }
    /// The number of the texture of ours the slot shows (0: none).
    #[inline]
    pub(super) fn texture_in(&self, slot: u32) -> u32 {
        self.texture_of[slot as usize].load(Relaxed)
    }
    /// The bytes of the slot's buffer view: the card's address and how many (0: it is none, or shows constants); and whether it is one for writing.
    #[inline]
    pub(super) fn bytes_in(&self, slot: u32) -> (u64, u64, bool) {
        let len = self.len_of[slot as usize].load(Relaxed);
        (self.va(slot), u64::from(len & !UNORDERED), len & UNORDERED != 0)
    }
    /// Shows a copy of the texture `tex` in a slot of the ring the way the engine's record shows the texture: the view's words. `None`: that is not to
    /// be had.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(super) unsafe fn copy_shown(&self, slot: u32, record: u64, tex: &Tex, copy: &ID3D12Resource) -> Option<[u32; 10]> {
        // SAFETY: the caller's.
        let words = match unsafe { self.read(record) }? {
            Says::Shader { desc, .. } => desc,
            Says::Placed { unordered: false, desc, .. } => Some(desc[..10].try_into().expect("ten")),
            _ => return None,
        };
        let (words, _) = tex.view(words.as_ref(), false)?;
        self.turn(slot, None);
        self.texture(slot, copy, Some(&words), false);
        Some(words)
    }
    /// Where the card finds a slot's view, to be written until the lists that use it are sent.
    pub(super) fn place(&self, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        self.seen.at(slot)
    }
    /// Where the words of a ready table of the engine's that begins at a persistent record lie in the tables' buffer, in bytes.
    #[inline]
    pub(crate) fn table(first: u32, packed: bool) -> u64 {
        4 * (u64::from(first) + if packed { u64::from(TITLE) } else { 0 })
    }

    /// Writes a buffer view into a slot of either region. `false`: the card has no such view, the slot holds none.
    pub(crate) fn buffer(&self, slot: u32, v: &BufferView) -> bool {
        let Some((mut window, mut at)) = self.space.place_of_any(v.address) else {
            self.why_of("a buffer outside the title's space", || format!("slot {slot}: {v:?}"));
            self.nothing(slot, v.unordered, decode::BUFFER);
            return false;
        };
        let (format, element, raw) = match v.form {
            Form::Raw => (DXGI_FORMAT_R32_TYPELESS, 4, true),
            Form::Typed { format, texel } => (DXGI_FORMAT(format as i32), u64::from(texel), false),
        };
        let mut room = self.space.room(v.address);
        if element == 12
            && at % 12 != 0
            && let Some(other) = self.space.on_twelve(v.address, 12 * u64::from(v.count))
        {
            (window, at, room) = other;
        }
        if at % element != 0 {
            self.counts.between.fetch_add(1, Relaxed);
            self.why(&format!("a view of format {} that begins {} bytes behind a texel of its window", format.0, at % element));
            self.nothing(slot, v.unordered, decode::BUFFER);
            return false;
        }
        if !raw && self.texels[usize::from(v.unordered)] >> format.0 & 1 == 0 {
            self.why_of("a buffer in a format the card does not have for them", || format!("slot {slot}: {v:?}"));
            self.nothing(slot, v.unordered, decode::BUFFER);
            return false;
        }
        let count = u64::from(v.count).min(room / element) as u32;
        for h in [&self.plain, &self.seen] {
            // SAFETY: a view inside a live window, in our own heap.
            unsafe {
                if v.unordered {
                    let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                        Format: format,
                        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                            Buffer: D3D12_BUFFER_UAV {
                                FirstElement: at / element,
                                NumElements: count,
                                Flags: if raw { D3D12_BUFFER_UAV_FLAG_RAW } else { D3D12_BUFFER_UAV_FLAG_NONE },
                                ..Default::default()
                            },
                        },
                    };
                    self.device.CreateUnorderedAccessView(window, None, Some(&desc), h.at(slot));
                } else {
                    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                        Format: format,
                        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                            Buffer: D3D12_BUFFER_SRV {
                                FirstElement: at / element,
                                NumElements: count,
                                StructureByteStride: 0,
                                Flags: if raw { D3D12_BUFFER_SRV_FLAG_RAW } else { D3D12_BUFFER_SRV_FLAG_NONE },
                            },
                        },
                    };
                    self.device.CreateShaderResourceView(window, Some(&desc), h.at(slot));
                }
            }
        }
        self.says(slot, self.space.va(v.address) + u64::from(v.shift), 0, v.shift, v.stride);
        // (Not what the view shows past its end: that is nobody's, or its neighbour's.)
        let len = v.own_bytes().min(u64::from(count) * element).min(u64::from(!UNORDERED)) as u32;
        self.len_of[slot as usize].store(len | if v.unordered { UNORDERED } else { 0 }, Relaxed);
        true
    }

    fn constants(&self, slot: u32, address: u64, size: u32, says: &Says, last: bool) {
        let (mut va, mut short) = (0, 0);
        let mut desc = D3D12_CONSTANT_BUFFER_VIEW_DESC::default();
        // (The engine empties records of its pools with constants of nothing.)
        if address == 0 || size == 0 {
        } else if address % 16 == 0 && self.space.place_of_any(address).is_some() {
            self.stands(slot, address, u64::from(size), says, last);
            va = self.space.va(address);
            short = self.space.short(address, u64::from(size)).map_or(0, short_word);
            if short == 0 && self.space.backed(address, u64::from(size)) {
                match self.copy_constants(slot, address, size) {
                    Some(at) => (va, short) = (self.copies_at.0 + at, short_word(self.copies_at.1 + at)),
                    None => {
                        self.counts.long.fetch_add(1, Relaxed);
                        self.why("constants the programs cannot name");
                    }
                }
            }
            // A card of a PC takes constants from multiples of 256 bytes only. For those between them (in the game's files they begin on 16) the
            // recorder makes copies, where a program wants more than their short address.
            if va % 256 == 0 {
                desc = D3D12_CONSTANT_BUFFER_VIEW_DESC { BufferLocation: va, SizeInBytes: size.min(65536).next_multiple_of(256) };
            } else {
                self.counts.off.fetch_add(1, Relaxed);
            }
        } else {
            self.why_of("constants where none can be", || format!("slot {slot}: {size} bytes at {address:#x}"));
        }
        for h in [&self.plain, &self.seen] {
            // SAFETY: a view inside a live window (or of nothing), in our own heap.
            unsafe { self.device.CreateConstantBufferView(Some(&desc), h.at(slot)) };
        }
        self.says_all(slot, va, size, short, 0, 0);
    }

    /// Copies constants out of the title's own memory, for as long as `slot` shows them: where the copy lies.
    fn copy_constants(&self, slot: u32, address: u64, size: u32) -> Option<u64> {
        let size = size.min(65536);
        let mut c = self.copies.lock().unwrap_or_else(|e| e.into_inner());
        let at = c.place(slot, size, self.frame.load(Relaxed))?;
        // SAFETY: a place of its own for this many bytes; the title's bytes are there, as their record says.
        unsafe {
            if !self.space.read(address, (c.memory.cpu + at as usize) as *mut u8, u64::from(size)) {
                return None;
            }
            if c.look.len() < LOOKS && self.space.pointer(address) == Some(address as *mut u8) {
                c.look.push((address, size, sum(address, size)));
            }
        }
        self.counts.copied.fetch_add(1, Relaxed);
        self.counts.copied_bytes.fetch_add(u64::from(size), Relaxed);
        Some(at)
    }

    /// Shows constants of ours in a slot of the ring.
    pub(crate) fn copied(&self, slot: u32, va: u64, size: u32) {
        let desc = D3D12_CONSTANT_BUFFER_VIEW_DESC { BufferLocation: va, SizeInBytes: size.min(65536).next_multiple_of(256) };
        self.len_of[slot as usize].store(0, Relaxed);
        self.texture_of[slot as usize].store(0, Relaxed);
        // SAFETY: a view of a buffer of ours that stays, in our own heap.
        unsafe { self.device.CreateConstantBufferView(Some(&desc), self.seen.at(slot)) };
    }

    /// Sees to it that memory stands behind bytes a slot shows: the title's own where nobody says that a buffer lies there.
    fn stands(&self, slot: u32, address: u64, len: u64, says: &Says, last: bool) {
        let ring = Self::of_ring(slot);
        if last && !ring && !self.space.backed(address, len) && pieces::around(address as usize).is_none() {
            // Not streamed memory: whoever puts a buffer there says so, if late, and the view shows its place already. (To be shown now, the page would
            // have to be opened by its address, while others write into it. See [`pieces`].)
            self.why_of("a view of streamed memory nobody has said anything about yet", || format!("slot {slot}: {len} bytes at {address:#x}"));
            return;
        }
        if !self.space.backed(address, len) && (ring || last) {
            // (What a draw names has no buffer, or nobody will say so any more.)
            let wants = if ring { Wants::Always("a draw's view") } else { Wants::Perhaps };
            if let Err(why) = self.space.show(address, len, wants) {
                self.why(&format!("memory that cannot be shown: {}", why.split(" at ").next().unwrap_or(&why)));
                return;
            }
        }
        if self.space.backed(address, len) {
            if !ring && self.space.may_go(address) {
                /// When there are so many, those that were written over since go.
                const MANY: usize = 1024;
                let mut loose = self.loose.lock().unwrap_or_else(|e| e.into_inner());
                if loose.len() >= MANY && loose.len().is_power_of_two() {
                    loose.retain(|(_, slot, turn, _)| self.turns[*slot as usize].load(Relaxed) == *turn);
                }
                loose.push(([address, len], slot, self.turns[slot as usize].load(Relaxed), says.clone()));
            }
        } else if !ring && !last {
            // (The engine writes a buffer's views before it says that it made it.)
            let turn = self.turns[slot as usize].load(Relaxed);
            self.bare.lock().unwrap_or_else(|e| e.into_inner()).push((Instant::now(), slot, turn, says.clone()));
            self.any_bare.store(true, Relaxed);
        }
    }

    fn texture(&self, slot: u32, resource: &ID3D12Resource, words: Option<&[u32; 10]>, unordered: bool) {
        for h in [&self.plain, &self.seen] {
            // SAFETY: a view of a live texture (the slot keeps it), in our own heap.
            unsafe {
                if unordered {
                    let d = words.map(as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>);
                    self.device.CreateUnorderedAccessView(resource, None, d.as_ref().map(std::ptr::from_ref), h.at(slot));
                } else {
                    let d = words.map(as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>);
                    self.device.CreateShaderResourceView(resource, d.as_ref().map(std::ptr::from_ref), h.at(slot));
                }
            }
        }
        self.says(slot, 0, 0, 0, 0);
        if let Some(stands) = self.stands_in.get(slot as usize) {
            stands.store(resource.as_raw() as usize, Release);
        }
    }

    /// Writes the title's sampler into its slot.
    fn sampler(&self, slot: u32, desc: &D3D12_SAMPLER_DESC) {
        if slot < SAMPLER_SLOTS {
            // SAFETY: a sampler in our own heap.
            unsafe { self.device.CreateSampler(desc, self.samplers.at(slot)) };
        }
    }

    /// Tells the card of all of them again where what is added to their level has changed: another upscaler, another part of the output that is drawn.
    /// (A frame on its way may see either. From Tequila's `sampler.rs`, GPL-3.0-or-later.)
    fn samplers_anew(&self) {
        let now = samplers::goes_by();
        let mut sampled = self.sampled.lock().unwrap_or_else(|e| e.into_inner());
        if std::mem::replace(&mut sampled.0, now) == now {
            return;
        }
        for (&slot, record) in &sampled.1 {
            if let Some(desc) = self.described.read(record) {
                self.sampler(slot, &desc);
            }
        }
        tracing::info!("PC renderer: {} samplers go by what is drawn now", sampled.1.len());
    }

    /// The slot shows something else from now on: what it showed goes when no list reads it. Its turn.
    fn turn(&self, slot: u32, keep: Option<Keep>) -> u32 {
        let of = if let Some(Keep::Ours(t, _)) = &keep { t.id } else { 0 };
        if let Some(texture) = self.texture_of.get(slot as usize) {
            texture.store(of, Relaxed);
        }
        // (A draw's view is gone before any texture it can show.)
        if Self::of_ring(slot) {
            return 0;
        }
        let mut shard = self.keeps.lock(slot);
        let turn = self.turns.get(slot as usize).map_or(0, |t| t.fetch_add(1, Relaxed) + 1);
        if let Some(w) = self.waits.get(slot as usize) {
            w.store(0, Release);
        }
        let before = match keep {
            Some(k) => shard.insert(slot, k),
            None => shard.remove(&slot),
        };
        drop(shard);
        if let Some(k) = before {
            if matches!(k, Keep::Lamp) {
                self.shifts.put(slot, 0);
            } else {
                self.past(k);
            }
        }
        turn
    }

    /// What the record at `record` says; `None`: nothing (one that was never written).
    ///
    /// # Safety
    /// `record` is a view record of the engine's, readable for 32 bytes, that nobody writes meanwhile.
    pub(crate) unsafe fn read(&self, record: u64) -> Option<Says> {
        // SAFETY: the caller's.
        records::read(&self.shapes, &unsafe { get::<Words>(record as usize) })
    }

    /// The address and size of the constants the record at `record` is of, if it is of constants.
    ///
    /// # Safety
    /// As [`Self::read`].
    #[inline]
    pub(crate) unsafe fn constants_at(record: u64) -> Option<(u64, u32)> {
        // SAFETY: the caller's.
        records::constants_of(&unsafe { get::<Words>(record as usize) })
    }

    /// The engine put a record into one of its ready tables: at `record`, which is its persistent place `place`.
    ///
    /// # Safety
    /// As [`Self::read`].
    pub(crate) unsafe fn entry(&self, place: u32, record: u64) {
        self.counts.entries.fetch_add(1, Relaxed);
        // SAFETY: the caller's.
        let w = unsafe { get::<Words>(record as usize) };
        if place < TITLE
            && let Some(lender) = records::origin(&w)
        {
            let making = self.places.making(place);
            if let Some(anew) = self.places.borrow(place, lender, records::sum(&w)) {
                self.counts.same.fetch_add(1, Relaxed);
                if anew {
                    self.tell(place);
                    drop(making);
                    // (Its own slot shows nothing any more: neither to those that borrowed that.)
                    // SAFETY: the caller's.
                    unsafe { self.give_views(place, 0, record) };
                    let _making = self.places.making(place);
                    // (Its lender may have been written meanwhile, and the place have a view of its own again: that stays, and what it shows.)
                    if self.of(place) != place {
                        if self.keeps.lock(place).contains_key(&place) {
                            // Programs find the slot by its number too. So it keeps its texture until it is emptied, when no list reads it ([`Self::vacate`]).
                            // (It may stand there from an earlier time it borrowed: lists have read it since.)
                            let mut vacant = self.vacant.lock().unwrap_or_else(|e| e.into_inner());
                            vacant.retain(|&(_, other)| other != place);
                            vacant.push_back((self.frame.load(Relaxed), place));
                        } else {
                            self.turn(place, None);
                        }
                    }
                }
                return;
            }
        }
        // SAFETY: the caller's.
        unsafe { self.record(place, record) };
    }

    /// The own slots of places that have borrowed another's for [`FRAMES`] show nothing from now on, and their textures go.
    fn vacate(&self, now: u64) {
        let mut done = Vec::new();
        {
            let mut vacant = self.vacant.lock().unwrap_or_else(|e| e.into_inner());
            while vacant.front().is_some_and(|(since, _)| since + FRAMES <= now) {
                done.extend(vacant.pop_front().map(|(_, place)| place));
            }
        }
        for place in done {
            let _making = self.places.making(place);
            if self.of(place) != place {
                self.turn(place, None);
                self.null(place, 4);
                self.counts.vacated.fetch_add(1, Relaxed);
            }
        }
    }

    // The RT light slot is not a texture owner. Rays retires its TLAS,
    // and publishing the view leaves stands_in at zero.
    #[inline]
    fn stale_in(&self, slot: u32, shard: &ShardGuard<'_, Keep>) -> bool {
        let stood = self.stands_in[slot as usize].load(Acquire);
        if stood == 0 { return false }
        let is = |r: &ID3D12Resource| r.as_raw() as usize == stood;
        !match shard.get(&slot) {
            Some(Keep::Ours(t, _)) => is(&t.resource) || (0..2).filter_map(|plane| t.twin(plane)).any(is),
            Some(Keep::File(t)) => is(t.resource()),
            Some(Keep::Lamp) | None => false,
        }
    }

    fn is_stale(&self, slot: u32) -> bool {
        if self.stands_in[slot as usize].load(Acquire) == 0 { return false }
        let shard = self.keeps.lock(slot);
        self.stale_in(slot, &shard)
    }

    fn evict_if_stale(&self, slot: u32) {
        // Writers take the place first. Recheck under that same guard
        // in case a descriptor was replaced since the sweep observed it.
        let _making = self.places.making(slot);
        if self.is_stale(slot) {
            if self.counts.stale.fetch_add(1, Relaxed) < 32 {
                tracing::warn!("PC renderer: slot {slot} (of {}) showed a texture that it did not keep: {:?}", self.of(slot), self.shown(slot));
            }
            self.turn(slot, None);
            self.null(slot, 4);
        }
    }

    /// Check every persistent slot once per ROUND frames. Showing a texture
    /// after its lifetime ends can cause device removal.
    fn look_through(&self, now: u64) {
        static BATCHED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let grouped = *BATCHED.get_or_init(|| super::dlss_inputs::says("CUBA_LIBRE_V21_VIEWS_SWEEP"));
        self.look_through_with(now, grouped);
    }

    fn look_through_with(&self, now: u64, grouped: bool) {
        let first = (now % u64::from(ROUND)) as usize * SWEEP_SIZE;
        let end = (first + SWEEP_SIZE).min(TITLE as usize);
        if first >= end { return }
        if !grouped {
            for slot in first as u32..end as u32 {
                if self.is_stale(slot) {
                    self.evict_if_stale(slot);
                }
            }
            return;
        }
        let groups = occupied_by_shard(first, &self.stands_in[first..end]);
        let mut stale = Vec::new();
        for (index, &bits) in groups.iter().enumerate() {
            if bits == [0; SWEEP_WORDS] { continue }
            let shard = self.keeps.lock_shard(index);
            for slot in occupied_slots(first, index, bits) {
                if self.stale_in(slot, &shard) {
                    stale.push(slot);
                }
            }
        }
        // Never hold a shard while acquiring the place. Keep eviction and
        // warning order the same as the per-slot path.
        stale.sort_unstable();
        for slot in stale {
            self.evict_if_stale(slot);
        }
    }

    /// The engine wrote its persistent record `place`, at `record`.
    ///
    /// # Safety
    /// As [`Self::read`].
    pub(crate) unsafe fn record(&self, place: u32, record: u64) {
        self.counts.records.fetch_add(1, Relaxed);
        self.counts.highest.fetch_max(u64::from(place), Relaxed);
        if place >= TITLE {
            self.counts.beyond.fetch_add(1, Relaxed);
            return;
        }
        // SAFETY: the caller's.
        unsafe {
            self.give_views(place, records::sum(&get::<Words>(record as usize)), record);
            self.own_view(place, record);
        }
    }

    /// The own view of `place`, at `record`, is made from words with this sum from now on: places that hold others and borrowed it get their own.
    ///
    /// # Safety
    /// As [`Self::read`], for every record of the heap.
    unsafe fn give_views(&self, place: u32, sum: u64, record: u64) {
        for borrower in self.places.written(place, sum) {
            self.counts.given.fetch_add(1, Relaxed);
            // SAFETY: the caller's. (If the engine writes it just now, it says so afterwards, and the view is made again.)
            unsafe { self.own_view(borrower, record - 32 * u64::from(place) + 32 * u64::from(borrower)) };
        }
    }

    /// The engine gave back `place`, with its record at `record`, and no list reads it any more: what it showed is kept alive for it no longer.
    ///
    /// # Safety
    /// As [`Self::read`], for every record of the heap.
    pub(crate) unsafe fn given_back(&self, place: u32, record: u64) {
        // (Most show buffers, or a file's texture that is gone already.)
        match self.keeps.lock(place).get(&place) {
            None => return,
            Some(Keep::Ours(t, _)) if Arc::strong_count(t) == 1 => {
                self.counts.ended.fetch_add(1, Relaxed);
                self.counts.ended_bytes.fetch_add(t.bytes, Relaxed);
            }
            Some(_) => {}
        }
        // (A ready table with a copy of the record goes on showing what that says.)
        // SAFETY: the caller's.
        unsafe { self.give_views(place, 0, record) };
        let _making = self.places.making(place);
        self.turn(place, None);
        self.null(place, 4);
    }

    /// These textures of ours (by their numbers) go now: what still shows one, a place whose record speaks of an object that is gone, shows nothing.
    /// (No list is begun that the card is not through with, and none begins until this returns.)
    pub(crate) fn let_go_of(&self, these: &HashSet<u32>) {
        // Copies of views that were made for a draw may show them too.
        self.went.fetch_add(1, Relaxed);
        let is = |k: &Keep| matches!(k, Keep::Ours(t, _) if these.contains(&t.id));
        let shard = |slot: u32| self.keeps.lock(slot);
        // One destination for the whole sweep. Release each shard before
        // taking a place, then recheck its current owner under the place lock.
        let slots: Vec<u32> = if matches!(&self.keeps, ShardMap::Fast(_)) {
            let mut found = Vec::new();
            for index in 0..SHARDS {
                let locked = self.keeps.lock_shard(index);
                found.extend(locked.iter().filter(|(_, k)| is(k)).map(|(&slot, _)| slot));
            }
            found
        } else {
            (0..SHARDS as u32).flat_map(|n| shard(n).iter().filter(|(_, k)| is(k)).map(|(&slot, _)| slot).collect::<Vec<_>>()).collect()
        };
        for slot in slots {
            let _making = self.places.making(slot);
            // (Somebody may have written another view there meanwhile.)
            if shard(slot).get(&slot).is_some_and(is) {
                self.turn(slot, None);
                self.null(slot, 4);
            }
        }
        let gone: VecDeque<_> = {
            let mut old = self.old.lock().unwrap_or_else(|e| e.into_inner());
            let (gone, others) = old.drain(..).partition(|(_, k)| is(k));
            *old = others;
            gone
        };
        // (Released outside the lock.)
        drop(gone);
    }

    /// These textures of ours (by their numbers) were taken from their objects because they rest ([`super::rest`]): what shows one shows nothing, and
    /// waits for the next as for a first one ([`Self::born`]). (Lists on their way may show it still: it is kept for those as any other.)
    pub(crate) fn rest(&self, these: &HashSet<u32>) {
        // Copies of views that were made for a draw may show them too.
        self.went.fetch_add(1, Relaxed);
        for (slot, of) in (0..TITLE).zip(&self.texture_of) {
            if !these.contains(&of.load(Relaxed)) {
                continue;
            }
            {
                let _making = self.places.making(slot);
                // (Somebody may have written another view there meanwhile.)
                let own = match self.keeps.lock(slot).get(&slot) {
                    Some(Keep::Ours(t, own)) if these.contains(&t.id) => *own,
                    _ => continue,
                };
                match resources::what(own.object) {
                    Some(What::Texture { desc, .. }) => self.own(slot, own.object, &desc, own.words.as_ref(), own.unordered),
                    // (The object is on its way out: its places are emptied by whoever has them.)
                    _ => continue,
                }
            }
            self.tell_borrowers(slot);
        }
    }

    /// Writes the view the record of `place` speaks of, at `record`, into the place's own slot.
    ///
    /// # Safety
    /// As [`Self::read`].
    unsafe fn own_view(&self, place: u32, record: u64) {
        {
            let _making = self.places.making(place);
            self.places.own(place);
            // SAFETY: the caller's.
            match unsafe { self.read(record) } {
                Some(r) => self.describe(place, &r),
                None => {
                    self.turn(place, None);
                    self.null(place, 4);
                }
            }
        }
        self.tell_borrowers(place);
    }

    fn lamp(&self, slot: u32, low: u32, high: u32) {
        let address = u64::from(low) | u64::from(high) << 32;
        let accept = LampSlot::accepts(slot, address);
        let turn = self.turn(slot, accept.then_some(Keep::Lamp));
        self.null(slot, 4);
        if accept {
            self.counts.lamps_seen.fetch_add(1, Relaxed);
            self.lamps.lock().unwrap_or_else(|e| e.into_inner()).push(LampSlot {
                slot, turn, address, epoch: None, since: 0, prepared: false, visible: false,
            });
        }
    }

    /// Publish only after a full retirement interval. If the TLAS disappears, untag
    /// immediately but leave the descriptor intact for lists that already read its tag.
    pub(super) fn light_frame(&self, rays: &Rays) {
        if !self.rt_lights {
            return;
        }
        let now = self.frame.load(Relaxed);
        // Writers lock the place before the list, so take the list out before locking places.
        let mut lamps = std::mem::take(&mut *self.lamps.lock().unwrap_or_else(|e| e.into_inner()));
        let mut visible = 0;
        lamps.retain_mut(|lamp| {
            let slot = lamp.slot;
            let _making = self.places.making(slot);
            if self.turns[slot as usize].load(Relaxed) != lamp.turn {
                return false;
            }
            if self.of(slot) != slot {
                self.shifts.put(slot, 0);
                return false;
            }
            let epoch = rays.light_scene(lamp.address);
            if epoch.is_some() && !lamp.prepared {
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_UNKNOWN,
                    ViewDimension: D3D12_SRV_DIMENSION_RAYTRACING_ACCELERATION_STRUCTURE,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        RaytracingAccelerationStructure: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_SRV { Location: lamp.address },
                    },
                };
                for heap in [&self.plain, &self.seen] {
                    // SAFETY: a live top-level structure in our DXR memory and a slot we still own.
                    unsafe { self.device.CreateShaderResourceView(None, Some(&desc), heap.at(slot)) };
                }
                lamp.prepared = true;
            }
            let ready = lamp.ready(epoch, now);
            if ready != lamp.visible {
                self.shifts.put(slot, if ready { LIGHT_TLAS } else { 0 });
                lamp.visible = ready;
                if ready {
                    self.counts.lamps_published.fetch_add(1, Relaxed);
                }
            }
            visible += u64::from(ready);
            true
        });
        self.counts.lamps_visible.store(visible, Relaxed);
        let mut queued = self.lamps.lock().unwrap_or_else(|e| e.into_inner());
        lamps.append(&mut queued);
        *queued = lamps;
    }

    /// Writes what `r` describes into the slot (a file texture later).
    pub(crate) fn describe(&self, slot: u32, r: &Says) {
        self.describe_with(slot, r, false);
    }

    fn describe_with(&self, slot: u32, r: &Says, last: bool) {
        match r {
            Says::Shader { desc: Some(d), .. } if self.rt_lights && d[1] == records::STRUCTURE => self.lamp(slot, d[4], d[5]),
            Says::Placed { unordered: false, desc: d, .. } if self.rt_lights && d[1] == records::STRUCTURE => self.lamp(slot, d[4], d[5]),
            Says::Constant { address, size } => {
                self.counts.constants.fetch_add(1, Relaxed);
                self.turn(slot, None);
                self.constants(slot, self.space.title_address(*address), *size, r, last);
            }
            Says::Shader { resource, desc } | Says::Unordered { resource, desc } => {
                let unordered = matches!(r, Says::Unordered { .. });
                match resource.what() {
                    Some(What::Buffer { address, bytes }) => {
                        self.turn(slot, None);
                        // (No description: the whole buffer, raw.)
                        let words = desc.unwrap_or_else(|| whole_buffer(bytes, unordered));
                        self.described_buffer(slot, &words, unordered, address, r, last);
                    }
                    Some(What::Texture { desc: shape, .. }) if Shape::of(&shape).drawn() || unordered => {
                        self.own(slot, resource.object, &shape, desc.as_ref(), unordered);
                    }
                    Some(What::Texture { desc: shape, address }) => {
                        // (Said first: whoever makes the texture ours looks for it after that.)
                        self.note(slot, resource.object as u64, r);
                        if self.textures.get(resource.object).is_some() {
                            self.own(slot, resource.object, &shape, desc.as_ref(), false);
                        } else if files::is_handle(address) {
                            self.streamed(slot, address, desc.as_ref());
                        } else {
                            self.in_memory(slot, address, &shape, desc.as_ref());
                        }
                    }
                    None => {
                        self.turn(slot, None);
                        // (Without an object it is one of the engine's views of nothing.)
                        if resource.object != 0 {
                            self.why_of("a view of an object that is gone", || format!("slot {slot}: {:#x} as {desc:?}", resource.object));
                        }
                        self.nothing(slot, unordered, desc.map_or(4, |d| d[1]));
                    }
                }
            }
            Says::Placed { unordered, resource, desc } => {
                let address = self.space.title_address(u64::from(desc[10]) | u64::from(desc[11]) << 32);
                let words: [u32; 10] = desc[..10].try_into().expect("ten");
                if resource[0] == D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32 {
                    self.turn(slot, None);
                    self.described_buffer(slot, &words, *unordered, address, r, last);
                } else if let Some(object) = self.textures.target_at(address)
                    && let Some(What::Texture { desc: shape, .. }) = resources::what(object)
                {
                    self.own(slot, object, &shape, Some(&words), *unordered);
                } else if *unordered {
                    self.turn(slot, None);
                    self.why("a texture shaders write in memory without an object");
                    self.nothing(slot, true, words[1]);
                } else if address == 0 {
                    self.turn(slot, None);
                    self.counts.empty.fetch_add(1, Relaxed);
                    self.null(slot, words[1].clamp(2, 10));
                } else {
                    self.note(slot, address, r);
                    match self.textures.copied_at(address).map(|o| (o, resources::what(o))) {
                        Some((object, Some(What::Texture { desc: shape, .. }))) => self.own(slot, object, &shape, Some(&words), false),
                        _ if files::is_handle(address) => self.streamed(slot, address, Some(&words)),
                        _ => self.in_memory(slot, address, resource, Some(&words)),
                    }
                }
            }
        }
    }

    /// The slot's next turn shows `what`, a texture of the files' kind.
    fn note(&self, slot: u32, what: u64, says: &Says) {
        if !Self::of_ring(slot) {
            let turn = self.turns[slot as usize].load(Relaxed) + 1;
            let shown = Shown { what, says: says.clone(), turn };
            self.shows.lock(slot).insert(slot, shown);
        }
    }

    /// A texture of the files' kind is ours from now on: the slots that show it are written anew. How many there were.
    pub(crate) fn became_ours(&self, object: usize, address: u64) -> usize {
        let mut n = 0;
        for index in 0..SHARDS {
            let slots: Vec<(u32, u32, Says)> = {
                let mut shard = self.shows.lock_shard(index);
                // (Slots that show something else by now are forgotten on the way.)
                shard.retain(|&slot, s| s.turn.wrapping_sub(self.turns[slot as usize].load(Relaxed)) < 1 << 31);
                shard
                    .iter()
                    .filter(|(_, s)| s.what != 0 && (s.what == object as u64 || s.what == address))
                    .map(|(&slot, s)| (slot, s.turn, s.says.clone()))
                    .collect()
            };
            for (slot, turn, r) in &slots {
                {
                    let _making = self.places.making(*slot);
                    // (The engine may have written another view into it since: that one stays.)
                    if !self.there(*slot, *turn) {
                        continue;
                    }
                    self.describe(*slot, r);
                    n += 1;
                }
                self.tell_borrowers(*slot);
            }
        }
        n
    }

    /// Something is done with the texture of an object for the first time: the slots that were to show it do from now on.
    pub(crate) fn born(&self, object: usize) {
        let Some(all) = self.unborn().remove(&object) else { return };
        for v in all {
            {
                let _making = self.places.making(v.slot);
                if self.turns[v.slot as usize].load(Relaxed) != v.turn {
                    continue;
                }
                self.own(v.slot, object, &v.shape, v.words.as_ref(), v.unordered);
            }
            self.tell_borrowers(v.slot);
        }
    }

    fn unborn(&self) -> MutexGuard<'_, Map<usize, Vec<Unborn>>> {
        self.unborn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The engine wrote a view for one draw at `record`: into `slot` of the ring. `false`: the slot shows nothing.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn transient(&self, slot: u32, record: u64) -> bool {
        self.counts.transient.fetch_add(1, Relaxed);
        // SAFETY: the caller's.
        match unsafe { self.read(record) } {
            Some(r) => {
                self.describe(slot, &r);
                true
            }
            None => {
                self.null(slot, 4);
                false
            }
        }
    }

    /// The bytes a view made for one draw shows, if it is one of raw bytes for shaders to read: their address and number.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn raw_bytes(&self, record: u64) -> Option<(u64, u64)> {
        // SAFETY: the caller's.
        let w = unsafe { get::<Words>(record as usize) };
        static FILTER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *FILTER.get_or_init(|| super::dlss_inputs::says("TEQUILA_R13_PREFILTER")) && !records::may_be_raw_shader(&w) {
            return None;
        }
        let (words, memory) = match records::read(&self.shapes, &w)? {
            Says::Shader { resource, desc } => match resource.what()? {
                What::Buffer { address, bytes } => (desc.unwrap_or_else(|| whole_buffer(bytes, false)), address),
                What::Texture { .. } => return None,
            },
            Says::Placed { unordered: false, resource, desc } if resource[0] == D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32 => {
                (desc[..10].try_into().expect("ten"), u64::from(desc[10]) | u64::from(desc[11]) << 32)
            }
            _ => return None,
        };
        let v = decode::buffer(&words, false, self.space.title_address(memory)).ok()?;
        (v.form == Form::Raw).then(|| (v.address + u64::from(v.shift), v.bytes() - u64::from(v.shift)))
    }

    /// The bytes a view shows, whatever its kind and format: their address and number. None of a texture.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn bytes_shown(&self, record: u64) -> Option<(u64, u64)> {
        // SAFETY: the caller's.
        unsafe { self.bytes_and_shift(record) }.map(|(address, bytes, _)| (address, bytes))
    }

    /// The same from the first byte of the title's own view on: the card's may begin up to twelve bytes before it.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn own_bytes_shown(&self, record: u64) -> Option<(u64, u64)> {
        // SAFETY: the caller's.
        unsafe { self.bytes_and_shift(record) }.map(|(address, bytes, shift)| (address + shift, bytes - shift))
    }

    unsafe fn bytes_and_shift(&self, record: u64) -> Option<(u64, u64, u64)> {
        // SAFETY: the caller's.
        let (words, memory, unordered) = match unsafe { self.read(record) }? {
            Says::Constant { address, size } => return Some((self.space.title_address(address), size.into(), 0)),
            Says::Shader { resource, desc } => (desc, resource, false),
            Says::Unordered { resource, desc } => (desc, resource, true),
            Says::Placed { unordered, resource, desc } if resource[0] == D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32 => {
                let memory = self.space.title_address(u64::from(desc[10]) | u64::from(desc[11]) << 32);
                let v = decode::buffer(&desc[..10].try_into().expect("ten"), unordered, memory).ok()?;
                return Some((v.address, v.own_bytes(), v.shift.into()));
            }
            _ => return None,
        };
        let What::Buffer { address, bytes } = memory.what()? else { return None };
        let v = decode::buffer(&words.unwrap_or_else(|| whole_buffer(bytes, unordered)), unordered, self.space.title_address(address)).ok()?;
        Some((v.address, v.own_bytes(), v.shift.into()))
    }

    /// The texture a slot's view really shows, for people. (A slot of the ring does not say.)
    pub(crate) fn shown(&self, slot: u32) -> Option<String> {
        if Self::of_ring(slot) {
            return None;
        }
        let shard = self.keeps.lock(slot);
        shard.get(&slot).map(|k| match k {
            Keep::Ours(t, _) => format!("tex{}", t.id),
            Keep::File(t) => super::listing::file(t),
            Keep::Lamp => "RT light view".to_owned(),
        })
    }

    /// The texture itself, the words of its view, and which one of ours it is. (Nothing of a slot of the ring.)
    pub(super) fn texture_shown(&self, slot: u32) -> Option<(ID3D12Resource, [u32; 10], Option<Arc<Tex>>)> {
        if Self::of_ring(slot) {
            return None;
        }
        let shard = self.keeps.lock(slot);
        match shard.get(&slot)? {
            Keep::Ours(t, _) => Some((t.resource.clone(), t.view(None, false)?.0, Some(t.clone()))),
            Keep::File(t) => Some((t.resource().clone(), t.words, None)),
            Keep::Lamp => None,
        }
    }

    /// The view at `record` as a program that moves 16-bit halves of it is shown it: a buffer view in a 16-bit float or signed format in
    /// the unsigned one of the same layout, in `slot` of the ring. `false`: it is no such view, its own slot serves.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn twin(&self, slot: u32, record: u64) -> bool {
        // SAFETY: the caller's.
        let Some(mut r) = (unsafe { self.read(record) }) else { return false };
        let words = match &mut r {
            Says::Shader { desc: Some(d), .. } | Says::Unordered { desc: Some(d), .. } => &mut d[..],
            Says::Placed { desc, .. } => &mut desc[..],
            _ => return false,
        };
        let Some(unsigned) = unsigned_twin(words[0]).filter(|_| words[1] == decode::BUFFER) else { return false };
        words[0] = unsigned;
        self.describe(slot, &r);
        true
    }

    /// Whether the slot is one of the ring's.
    #[inline]
    fn of_ring(slot: u32) -> bool {
        slot >= TITLE
    }

    /// Changes whenever textures went from under the views.
    pub(crate) fn went(&self) -> u64 {
        self.went.load(Relaxed)
    }

    /// The number of the frame.
    pub(crate) fn now(&self) -> u64 {
        self.frame.load(Relaxed)
    }

    /// Buffer views whose memory nobody has said anything about since they were written show the title's own memory from now on.
    pub(crate) fn settle(&self) {
        if !self.any_bare.swap(false, Relaxed) {
            return;
        }
        let bare = {
            let mut bare = self.bare.lock().unwrap_or_else(|e| e.into_inner());
            // (The buffer of the newest ones may be about to be announced.)
            let (old, new): (Vec<_>, Vec<_>) = bare.drain(..).partition(|b| b.0.elapsed() >= ANNOUNCED);
            if !new.is_empty() {
                self.any_bare.store(true, Relaxed);
            }
            *bare = new;
            old
        };
        for (_, slot, turn, says) in bare {
            {
                let _making = self.places.making(slot);
                if self.turns[slot as usize].load(Relaxed) != turn {
                    continue;
                }
                self.counts.loose.fetch_add(1, Relaxed);
                self.describe_with(slot, &says, true);
            }
            self.tell_borrowers(slot);
        }
    }

    /// A buffer has got memory of the card's where the title's own was shown ([`Space::hold`]): its views, which were written before the engine said
    /// that it made it, are written again.
    pub(crate) fn moved(&self, address: u64, len: u64) {
        let of: Vec<_> = {
            let mut loose = self.loose.lock().unwrap_or_else(|e| e.into_inner());
            loose.extract_if(.., |([at, bytes], ..)| *at < address + len && address < *at + (*bytes).max(1)).collect()
        };
        for (_, slot, turn, says) in of {
            {
                let _making = self.places.making(slot);
                if self.turns[slot as usize].load(Relaxed) != turn {
                    continue;
                }
                self.counts.moved.fetch_add(1, Relaxed);
                self.describe_with(slot, &says, false);
            }
            self.tell_borrowers(slot);
        }
    }

    fn described_buffer(&self, slot: u32, words: &[u32; 10], unordered: bool, memory: u64, says: &Says, last: bool) {
        self.counts.buffers.fetch_add(1, Relaxed);
        match decode::buffer(words, unordered, memory) {
            Ok(v) => {
                self.stands(slot, v.address, v.own_bytes(), says, last);
                self.buffer(slot, &v);
            }
            Err(why) => {
                if why != Why::Empty {
                    self.why(&format!("a buffer view: {why:?}, format {}", words[0]));
                }
                self.nothing(slot, unordered, decode::BUFFER);
            }
        }
    }

    /// A view of a texture the game draws into.
    pub(super) fn own(&self, slot: u32, object: usize, shape: &[u32; 14], words: Option<&[u32; 10]>, unordered: bool) {
        self.counts.ours.fetch_add(1, Relaxed);
        // (What shaders write of a depth texture is another one, which is made when they first do.)
        let there = || self.textures.fitting(object, shape).filter(|t| !(unordered && t.lacks_twin()));
        let mut tex = there();
        if tex.is_none() {
            let nothing = || self.nothing(slot, unordered, words.map_or(4, |w| w[1].clamp(2, 10)));
            if !Self::of_ring(slot) {
                let turn = self.turn(slot, None);
                nothing();
                let mut unborn = self.unborn();
                // (Whoever makes it now puts it into the books first and looks here after that.)
                tex = there();
                if tex.is_none() {
                    let its = unborn.entry(object).or_default();
                    if its.len() > 64 {
                        its.retain(|v| self.turns[v.slot as usize].load(Relaxed) == v.turn);
                    }
                    its.push(Unborn { slot, turn, shape: *shape, words: words.copied(), unordered });
                    return;
                }
            } else if unordered {
                // (The draw this view is for writes it.)
                tex = self.textures.of(object, shape);
                tex.iter().for_each(|t| self.textures.twinned(object, t));
            } else {
                return nothing();
            }
        }
        let asked = words.copied();
        match tex.as_ref().and_then(|t| t.view(words, unordered)) {
            Some((words, part)) => {
                let tex = tex.expect("it has a view");
                self.turn(slot, Some(Keep::Ours(tex.clone(), Own { object, words: asked, unordered })));
                self.texture(slot, tex.viewed(unordered, part.plane), Some(&words), unordered);
            }
            None => {
                self.turn(slot, None);
                self.why(&format!(
                    "a view the texture does not have: unordered {unordered}, words {:?} of {:?}",
                    words.map(|w| &w[..6]),
                    tex.map(|t| (t.title, t.format))
                ));
                self.nothing(slot, unordered, words.map_or(4, |w| w[1].clamp(2, 10)));
            }
        }
    }

    /// A view of a texture the title streams or loads, by its handle: what there is of it now, and what comes. (Whoever writes a persistent slot has
    /// [`Places::making`] of it, and whoever brings a texture waits for that.)
    fn streamed(&self, slot: u32, handle: u64, words: Option<&[u32; 10]>) {
        self.counts.files.fetch_add(1, Relaxed);
        let no_view = || self.why_of("a view the file's texture does not have", || format!("slot {slot}: {words:?} of {handle:#x}"));
        if Self::of_ring(slot) {
            match self.files.now(handle, words, BRING) {
                Some(t) => {
                    self.texture(slot, t.resource(), Some(&t.words), false);
                    self.past(Keep::File(t));
                }
                None => {
                    no_view();
                    self.null(slot, words.map_or(4, |w| w[1].clamp(2, 10)));
                }
            }
            return;
        }
        let turn = self.turns[slot as usize].fetch_add(1, Relaxed) + 1;
        // (Another texture's writes are others.)
        self.waits[slot as usize].fetch_and(COMING | WORTH, Release);
        self.whose[slot as usize].store(handle, Release);
        let now = self.files.view(handle, slot, turn, words);
        if matches!(now, Seen::Here { what: None, .. }) {
            no_view();
        }
        self.see(slot, now);
    }

    /// The slot shows what there is of its texture just now, or waits for it.
    fn see(&self, slot: u32, now: Seen) {
        match now {
            Seen::Here { what, coming, written } => self.show(slot, what, coming, written),
            // (Until then it shows what it did: as a rule the same texture with fewer levels.)
            Seen::Coming => self.waits_for(slot, true, 0),
            Seen::Nothing => self.show(slot, None, false, 0),
        }
    }

    /// Something came to the slot, with what the title wrote until then: whether it waits for more.
    fn waits_for(&self, slot: u32, coming: bool, written: u32) {
        self.waits[slot as usize].store(written.wrapping_mul(WRITTEN) | if coming { COMING | WORTH } else { 0 }, Release);
    }

    /// A view of a texture the title fills itself, in memory of its own.
    fn in_memory(&self, slot: u32, address: u64, shape: &[u32; 14], words: Option<&[u32; 10]>) {
        match self.files.plain(address, shape) {
            Some(handle) => self.streamed(slot, handle, words),
            None => {
                self.turn(slot, None);
                self.why_of("a texture in the title's memory that nobody can lay out", || format!("slot {slot}: {address:#x}, {shape:x?}"));
                self.null(slot, words.map_or(4, |w| w[1].clamp(2, 10)));
            }
        }
    }

    /// A slot shows this texture of the files from now on (`None`: nothing). `coming`: one it waits for is on its way.
    fn show(&self, slot: u32, what: Option<FileTexture>, coming: bool, written: u32) {
        match &what {
            Some(t) => self.texture(slot, t.resource(), Some(&t.words), false),
            None => self.null(slot, 4),
        }
        let before = {
            let mut shard = self.keeps.lock(slot);
            match what {
                Some(t) => shard.insert(slot, Keep::File(t)),
                None => shard.remove(&slot),
            }
        };
        self.waits_for(slot, coming, written);
        if let Some(k) = before {
            self.past(k);
        }
    }

    /// Whether the slot waits for a texture of the files that is worth waiting for ([`Self::bring`]).
    #[inline]
    pub(crate) fn is_coming(&self, slot: u32) -> bool {
        self.waits.get(slot as usize).is_some_and(|w| w.load(Acquire) & WORTH != 0)
    }

    /// The view in `slot` is about to be read by work the engine may do only once: it copies a tile of a map out of a texture it has just loaded, and
    /// lets go of that one. (On the console the bytes are there by then; here they go to the card first.) So a texture whose bytes are on their way
    /// is waited for, up to [`BRING`] and by one alone; one that is not there at all is not.
    pub(crate) fn bring(&self, slot: u32) {
        static RECHECK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let recheck = *RECHECK.get_or_init(|| super::dlss_inputs::says("CUBA_V40_BRING"));
        let began = Instant::now();
        let c = &self.counts;
        let waits = &self.waits[slot as usize];
        let turn = self.turns[slot as usize].load(Acquire);
        let whose = self.whose[slot as usize].load(Acquire);
        let current = || self.there(slot, turn) && self.whose[slot as usize].load(Acquire) == whose;
        // A write count from one binding never proves another binding ready.
        let asked = self.files.asked(whose);
        let state = waits.load(Acquire);
        let asked = if current() { asked } else { None };
        if recheck && !needs_hurry(state, asked) {
            c.avoided_hurry.fetch_add(1, Relaxed);
            return;
        }
        // Keep the original first-load deadline and urgent queue priority for all outstanding work.
        let hurried = self.files.hurry(whose);
        let limit = bring_limit(state, asked);
        let came = self.files.wait(limit, || {
            let now = waits.load(Acquire);
            has_come(now, if asked.is_some() && current() { asked } else { None })
        });
        drop(hurried);
        let took = began.elapsed().as_micros() as u64;
        let n = if came { &c.brought } else { &c.without }.fetch_add(1, Relaxed);
        c.bringing.fetch_add(took, Relaxed);
        c.bringing_most.fetch_max(took, Relaxed);
        slow::spent(On::Textures, began.elapsed());
        if !came {
            // Neither the wait nor the diagnostic lookup may hold a descriptor writer lock.
            // If another writer owns the slot, preserve its wait instead of blocking this frame.
            let expired = self.places.try_making(slot).is_some_and(|_making| expire_wait(waits, state, current()));
            if !expired {
                c.preserved_wait.fetch_add(1, Relaxed);
            }
            if n < 12 {
                let at = Instant::now();
                let note = if current() { self.files.said_of(whose, slot, turn) } else { "slot changed".into() };
                let lookup_us = at.elapsed().as_micros() as u64;
                c.wait_probe_us.fetch_add(lookup_us, Relaxed);
                tracing::info!("PC renderer: slot {slot} ({state:#x}) was waited for in vain: turn {turn} v40_lookup_us={lookup_us} wait_us={took} expired={expired} {note}");
            }
        }
    }

    /// The engine wrote sampler `slot`.
    ///
    /// # Safety
    /// `record` is a sampler record of the engine's heap, readable for 16 bytes.
    pub(crate) unsafe fn sampler_record(&self, slot: u32, record: u64) {
        self.counts.samplers.fetch_add(1, Relaxed);
        // SAFETY: the caller's.
        let record = unsafe { get::<samplers::Record>(record as usize) };
        let mut sampled = self.sampled.lock().unwrap_or_else(|e| e.into_inner());
        match self.described.read(&record) {
            Some(desc) if slot < SAMPLERS => {
                self.sampler(slot, &desc);
                sampled.1.insert(slot, record);
            }
            _ => self.why("a sampler record that is none"),
        }
    }

    /// Copies views into a row of the ring that programs see.
    #[inline]
    pub(crate) fn copy(&self, to: u32, from: u32, count: u32) {
        // SAFETY: slots of our own heaps, the source the plain one.
        unsafe { self.device.CopyDescriptorsSimple(count, self.seen.at(to), self.plain.at(from), D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) };
    }

    /// Returns the number of calls saved, or zero when the caller must
    /// perform the ordinary simple copies. Called only on a fresh ring range.
    pub(super) fn copy_draw_batch(&self, to: u32, from: &[u32]) -> usize {
        if !(3..=DRAW_COPY_LIMIT).contains(&from.len()) { return 0 }
        let (mut starts, mut sizes) = ([0; DRAW_COPY_LIMIT], [0; DRAW_COPY_LIMIT]);
        let n = draw_ranges(from, &mut starts, &mut sizes);
        if n < 3 { return 0 }
        let mut sources = [D3D12_CPU_DESCRIPTOR_HANDLE::default(); DRAW_COPY_LIMIT];
        for (src, &first) in sources[..n].iter_mut().zip(&starts) { *src = self.plain.at(first); }
        let count = from.len() as u32;
        // SAFETY: same CBV/SRV/UAV type, distinct heaps, only CPU-readable
        // descriptors as sources. The n runs cover exactly count entries.
        // The API consumes all handle and size arrays during this call.
        unsafe {
            self.device.CopyDescriptors(1, &self.seen.at(to), Some(&count), n as u32,
                sources.as_ptr(), Some(sizes.as_ptr()), D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        }
        n - 1
    }

    pub(crate) fn frame(&self) {
        let now = self.frame.fetch_add(1, Relaxed) + 1;
        self.samplers_anew();
        self.places.frame();
        self.vacate(now);
        self.look_through(now);
        self.blocks.frame();
        {
            let mut c = self.copies.lock().unwrap_or_else(|e| e.into_inner());
            c.frame(now);
            // SAFETY: bytes that were there when they were copied in this frame; the title keeps its frames' heaps for good.
            let changed = c.look.drain(..).filter(|&(address, size, was)| unsafe { sum(address, size) } != was).count();
            self.counts.changed.fetch_add(changed as u64, Relaxed);
        }
        let mut done = Vec::new();
        {
            let mut old = self.old.lock().unwrap_or_else(|e| e.into_inner());
            while old.front().is_some_and(|(since, _)| since + FRAMES <= now) {
                done.extend(old.pop_front());
            }
        }
        // (Released outside the lock: the last holder of a texture frees it.)
        drop(done);
        self.files.frame();
    }

    /// Counts why something shows nothing, and says the first few whole.
    fn why_of(&self, why: &'static str, what: impl FnOnce() -> String) {
        let first = self.nulls.lock().unwrap_or_else(|e| e.into_inner()).get(why).is_none_or(|n| *n < 4);
        if first {
            tracing::info!(what = what(), why, "PC renderer: a view that shows nothing (counted from here on)");
        }
        self.why(why);
    }

    /// Counts why something shows nothing.
    pub(crate) fn why(&self, why: &str) {
        let mut n = self.nulls.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = n.get_mut(why) {
            *c += 1;
        } else if n.len() < 200 {
            n.insert(why.to_owned(), 1);
        }
    }

    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let mut n: Vec<(String, u64)> = self.nulls.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(k, v)| (k.clone(), *v)).collect();
        n.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
        n.truncate(12);
        let (unborn, its, written) = self.unborn().values().fold((0, 0, 0), |(n, all, uav), v| (n + 1, all + v.len(), uav + usize::from(v.iter().any(|v| v.unordered))));
        format!(
            "views: {} own slots of borrowers emptied, {} slots found with a texture they did not keep; {} textures ({} MiB) ended with a place that was given back; {unborn} textures nothing was done with yet have {its} ({written} have some for shaders to write); {} records written (highest number {}, {} past the title's slots; {} by the emulation, for want of room; {} kinds of placed textures), {} places of ready tables ({} of them another record's, {} given views of their own when that one changed): {} of buffers, {} of constants ({} off 256 bytes; {} copied, {} KiB, {} of some looked at again had changed), {} of our textures, {} of file textures without memory, {} of others ({} shown; {} waited for by the work that reads them, {} of them in vain, {:.1} ms in all, the longest {:.1}), {} samplers, {} for one draw, {} of memory without a buffer, {} constants without a short address; ring: at most {} of {} blocks in a frame, {} too many; showing nothing: {n:?}; v11 RT light views: seen={} published={} visible={}; v40_avoided_hurry={} v40_preserved_wait={} v40_wait_probe_us={}",
            c.vacated.load(Relaxed),
            c.stale.load(Relaxed),
            c.ended.load(Relaxed),
            c.ended_bytes.load(Relaxed) >> 20,
            c.records.load(Relaxed),
            c.highest.load(Relaxed),
            c.beyond.load(Relaxed),
            c.no_room.load(Relaxed),
            self.shapes.len(),
            c.entries.load(Relaxed),
            c.same.load(Relaxed),
            c.given.load(Relaxed),
            c.buffers.load(Relaxed),
            c.constants.load(Relaxed),
            c.off.load(Relaxed),
            c.copied.load(Relaxed),
            c.copied_bytes.load(Relaxed) >> 10,
            c.changed.load(Relaxed),
            c.ours.load(Relaxed),
            c.empty.load(Relaxed),
            c.files.load(Relaxed),
            c.files_shown.load(Relaxed),
            c.brought.load(Relaxed) + c.without.load(Relaxed),
            c.without.load(Relaxed),
            c.bringing.load(Relaxed) as f64 / 1000.0,
            c.bringing_most.load(Relaxed) as f64 / 1000.0,
            c.samplers.load(Relaxed),
            c.transient.load(Relaxed),
            c.loose.load(Relaxed),
            c.long.load(Relaxed),
            self.blocks.most.load(Relaxed),
            self.blocks.count,
            self.blocks.over.load(Relaxed),
            c.lamps_seen.load(Relaxed),
            c.lamps_published.load(Relaxed),
            c.lamps_visible.load(Relaxed),
            c.avoided_hurry.load(Relaxed),
            c.preserved_wait.load(Relaxed),
            c.wait_probe_us.load(Relaxed),
        )
    }
}

impl Shows for Views {
    fn there(&self, slot: u32, turn: u32) -> bool {
        self.turns[slot as usize].load(Relaxed) == turn
    }

    fn arrived(&self, slot: u32, turn: u32, now: &dyn Fn() -> Seen) {
        {
            let _making = self.places.making(slot);
            if !self.there(slot, turn) {
                return;
            }
            let now = now();
            if matches!(now, Seen::Here { what: None, .. }) {
                self.why("a view the file's texture does not have, now that it is there");
            }
            self.see(slot, now);
        }
        self.counts.files_shown.fetch_add(1, Relaxed);
        self.tell_borrowers(slot);
    }

    fn left(&self, slot: u32, turn: u32) {
        {
            let _making = self.places.making(slot);
            if !self.there(slot, turn) {
                return;
            }
            self.turn(slot, None);
            self.null(slot, 4);
        }
        self.tell_borrowers(slot);
    }

    fn awaited(&self, slot: u32, turn: u32, now: &dyn Fn() -> bool) {
        let _making = self.places.making(slot);
        if self.there(slot, turn) && now() {
            self.waits[slot as usize].fetch_or(COMING | WORTH, Release);
        }
    }
}

/// What the engine does with its textures is told to the books of ours.
impl Hears for Views {
    fn made(&self, object: usize, address: u64, drawn: bool) {
        if drawn {
            self.textures.make_room();
            self.textures.made_at(address, object);
        }
        if !files::is_handle(address) {
            self.files.memory_written(address);
        }
    }

    fn written(&self, object: usize, address: u64) {
        if self.textures.get(object).is_some() {
            self.why_of("a texture of ours that the title writes itself", || format!("{object:#x}: {:?}", resources::what(object)));
        }
        self.files.memory_written(address);
    }

    fn asked(&self, object: usize) {
        self.textures.asked(object);
    }

    fn gone(&self, object: usize, address: u64, _: bool) {
        self.unborn().remove(&object);
        self.textures.let_go(object, address);
        if files::is_handle(address) {
            self.files.object_gone(address);
        } else {
            self.files.memory_left(address);
        }
    }
}

/// Writes the engine's records of views and samplers for its device ([`super::device`]).
pub(crate) struct Writer {
    views: Arc<Views>,
    /// Where the engine keeps the address of its first persistent record.
    first: usize,
}

impl Writer {
    pub(crate) fn new(views: Arc<Views>, first: usize) -> Writer {
        Writer { views, first }
    }

    /// `record`: the 32 bytes the engine has for the view (0: none).
    fn write(&self, record: u64, words: impl FnOnce(u32) -> Option<Words>) {
        if record == 0 {
            return;
        }
        // SAFETY: a variable of the engine's.
        let first = unsafe { get::<u64>(self.first) };
        let place = record.wrapping_sub(first) / 32;
        let origin = if first != 0 && place < u64::from(TITLE) { place as u32 } else { records::NOWHERE };
        // (There is no room for what it says: then it says nothing, and not what stood there before.)
        let words = words(origin).unwrap_or_else(|| {
            self.views.counts.no_room.fetch_add(1, Relaxed);
            [0; 8]
        });
        // SAFETY: as said above.
        unsafe { (record as *mut Words).write_unaligned(words) };
    }

    pub(super) fn constants(&self, record: u64, address: u64, size: u32) {
        self.write(record, |origin| Some(records::constants(address, size, origin)));
    }

    /// A view of the object at `resource` (0: of nothing).
    pub(super) fn of_object(&self, record: u64, unordered: bool, resource: usize, desc: Option<&[u32; 10]>) {
        self.write(record, |origin| records::of_object(unordered, Name::of(resource), desc, origin));
    }

    /// A view of memory without an object: `resource` describes what lies there, its address stands behind the ten words of `desc`.
    pub(super) fn placed(&self, record: u64, unordered: bool, resource: &[u32; 14], desc: &[u32; 16]) {
        self.write(record, |origin| records::placed(&self.views.shapes, unordered, resource, desc, origin));
    }

    /// A sampler, for which the engine has 16 bytes.
    pub(super) fn sampler(&self, record: u64, desc: &[u32; 27]) {
        if record == 0 {
            return;
        }
        let words = self.views.described.record(desc).unwrap_or_else(|| {
            self.views.why("a sampler for which there is no room");
            [0; 4]
        });
        // SAFETY: the engine's place for it.
        unsafe { (record as *mut samplers::Record).write_unaligned(words) };
    }

    pub(super) fn copied(&self, to: u64, from: u64, count: u32) {
        // SAFETY: records of the engine's, as many as it says; what lies in its persistent heap is told as if it had been written there.
        unsafe {
            std::ptr::copy(from as *const Words, to as *mut Words, count as usize);
            let first = get::<u64>(self.first);
            for record in (0..u64::from(count)).map(|i| to + 32 * i) {
                let place = record.wrapping_sub(first) / 32;
                if first != 0 && place < u64::from(TITLE) {
                    self.views.entry(place as u32, record);
                }
            }
        }
    }
}

/// See [`Views::texels`].
fn texels(device: &ID3D12Device) -> [u128; 2] {
    let read = D3D12_FORMAT_SUPPORT1_BUFFER;
    let mut can = [0; 2];
    for format in 1..128 {
        let mut s = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: DXGI_FORMAT(format), ..Default::default() };
        let size = size_of_val(&s) as u32;
        // SAFETY: a plain question, with room for the answer. (It is refused for numbers that are no formats.)
        if unsafe { device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut s).cast(), size) }.is_ok() {
            for (can, needs) in can.iter_mut().zip([read, read | D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW]) {
                *can |= u128::from(s.Support1.0 & needs.0 == needs.0) << format;
            }
        }
    }
    can
}

/// A whole buffer as raw bytes, in a view's words.
fn whole_buffer(bytes: u64, unordered: bool) -> [u32; 10] {
    let mut w = [0u32; 10];
    (w[0], w[1], w[8]) = (39, decode::BUFFER, 1);
    w[if unordered { 4 } else { 6 }] = (bytes / 4).min(u64::from(u32::MAX)) as u32;
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::testgpu::Gpu;

    #[test]
    fn v46_shard_map_pads_cache_lines_and_matches_legacy() {
        let fast = ShardMap::<u64>::new(true);
        let legacy = ShardMap::<u64>::new(false);
        for i in 0..SHARDS {
            let addr = fast.shard_ptr(i);
            assert_eq!(addr % 64, 0, "shard {i} not 64-byte aligned: {addr:#x}");
            if i + 1 < SHARDS {
                assert!(fast.shard_ptr(i + 1).abs_diff(addr) >= 64, "shards {i} and {} share a cache line", i + 1);
            }
        }
        for m in [&fast, &legacy] {
            for slot in 0..256u32 {
                let mut g = m.lock(slot);
                assert!(!g.contains_key(&slot));
                assert_eq!(g.insert(slot, u64::from(slot) * 3), None);
                assert!(g.contains_key(&slot));
                assert_eq!(g.get(&slot).copied(), Some(u64::from(slot) * 3));
            }
            for s in 0..SHARDS {
                let mut g = m.lock_shard(s);
                g.retain(|&slot, _| slot % 2 == 0);
            }
            let mut got: Vec<(u32, u64)> = Vec::new();
            for s in 0..SHARDS {
                let g = m.lock_shard(s);
                got.extend(g.iter().map(|(&k, &v)| (k, v)));
            }
            got.sort_unstable();
            let expected: Vec<(u32, u64)> = (0..256u32).filter(|s| s % 2 == 0).map(|s| (s, u64::from(s) * 3)).collect();
            assert_eq!(got, expected);
            for slot in 0..256u32 {
                let removed = m.lock(slot).remove(&slot);
                let want = (slot % 2 == 0).then_some(u64::from(slot) * 3);
                assert_eq!(removed, want);
            }
        }
    }

    #[test]
    fn v46_shard_map_concurrent_updates_preserve_all_slots() {
        for fast in [true, false] {
            let map = ShardMap::<u64>::new(fast);
            std::thread::scope(|scope| {
                for tid in 0..8u32 {
                    let map = &map;
                    scope.spawn(move || {
                        let base = tid * 1024;
                        for i in 0..1024u32 {
                            let slot = base + i;
                            let mut g = map.lock(slot);
                            assert_eq!(g.insert(slot, 0), None);
                            assert_eq!(g.insert(slot, u64::from(slot) + 1), Some(0));
                            assert_eq!(g.get(&slot).copied(), Some(u64::from(slot) + 1));
                            if i % 4 == 0 {
                                assert_eq!(g.remove(&slot), Some(u64::from(slot) + 1));
                            }
                        }
                    });
                }
            });
            let mut remaining = 0usize;
            for s in 0..SHARDS {
                let g = map.lock_shard(s);
                for (&slot, &val) in g.iter() {
                    assert_eq!(val, u64::from(slot) + 1);
                    assert_ne!(slot % 4, 0);
                    remaining += 1;
                }
            }
            assert_eq!(remaining, 8 * 768);
        }
    }

    #[test]
    fn v21_sweep_covers_every_slot_once_including_partial_last_round() {
        let slots: Vec<_> = (0..TITLE).map(|_| AtomicUsize::new(1)).collect();
        let mut seen = vec![false; TITLE as usize];
        for first in (0..slots.len()).step_by(SWEEP_SIZE) {
            let end = (first + SWEEP_SIZE).min(slots.len());
            let groups = occupied_by_shard(first, &slots[first..end]);
            for (shard, &bits) in groups.iter().enumerate() {
                for slot in occupied_slots(first, shard, bits) {
                    let i = slot as usize;
                    assert!((first..end).contains(&i));
                    assert_eq!(i % SHARDS, shard);
                    assert!(!std::mem::replace(&mut seen[i], true));
                }
            }
        }
        assert!(seen.into_iter().all(|x| x));
        let sparse = [AtomicUsize::new(0), AtomicUsize::new(1), AtomicUsize::new(0)];
        let masks = occupied_by_shard(SHARDS - 1, &sparse);
        assert!(occupied_slots(SHARDS - 1, 0, masks[0]).eq([SHARDS as u32]));
        assert!(masks[1..].iter().all(|&m| m == [0; SWEEP_WORDS]));
    }

    #[test]
    fn v21_sweep_matches_fallback_for_twins_lamps_and_replaced_slots() {
        let Some(gpu) = Gpu::get() else { return };
        let run = |grouped| {
            let space = Arc::new(Space::new(&gpu.device).expect("space"));
            let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
            let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
            let v = Views::new(&gpu.device, space, textures, tables, Files::new(&gpu.device).expect("files")).expect("views");
            let color = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 28, 1, 0, 0, 1, 0];
            let depth = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 20, 1, 0, 0, 6, 0];
            let _live = v.textures.of(0x9100, &color).expect("color");
            let tex = v.textures.of(0x9101, &depth).expect("depth");
            v.textures.twinned(0x9101, &tex);
            v.own(17, 0x9101, &depth, None, true);
            assert_eq!(v.stands_in[17].load(Acquire), tex.twin(0).expect("depth twin").as_raw() as usize);
            v.lamp(19, super::super::field::ALIGN as u32, 0);
            let lamp_turn = v.turns[19].load(Relaxed);
            let last = TITLE - 1;
            for slot in [18, 18 + SHARDS as u32, 20, last] {
                v.own(slot, 0x9100, &color, None, false);
                v.turn(slot, None);
                assert!(v.is_stale(slot));
            }
            // Replace one candidate before the guarded recheck.
            v.own(20, 0x9100, &color, None, false);
            v.evict_if_stale(20);
            v.own(42, 0x9100, &color, None, false);
            v.stands_in[42].store(1, Release);
            v.look_through_with(0, grouped);
            assert_eq!(v.counts.stale.load(Relaxed), 3);
            assert!(v.is_stale(last));
            assert!(matches!(v.keeps.lock(19).get(&19), Some(Keep::Lamp)));
            assert_eq!(v.turns[19].load(Relaxed), lamp_turn);
            v.look_through_with(u64::from(ROUND - 1), grouped);
            let present = [17, 18, 18 + SHARDS, 20, 42, last as usize].map(|i| v.stands_in[i].load(Acquire) != 0);
            (v.counts.stale.load(Relaxed), present)
        };
        let reference = run(false);
        assert_eq!(reference, (4, [true, false, false, true, false, false]));
        assert_eq!(run(true), reference);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    const NOTHING: Says = Says::Constant { address: 0, size: 0 };

    #[test]
    fn v11_lamp_slots_exclude_draw_ring_null_and_unaligned_addresses() {
        let address = super::super::field::ALIGN;
        assert!(LampSlot::accepts(TITLE - 1, address));
        assert!(!LampSlot::accepts(TITLE, address));
        assert!(!LampSlot::accepts(1, 0));
        assert!(!LampSlot::accepts(1, address + 1));
    }

    #[test]
    fn v11_lamp_views_wait_after_first_build_loss_and_address_reuse() {
        let mut lamp = LampSlot { slot: 1, turn: 1, address: 256, epoch: None, since: 0, prepared: true, visible: false };
        assert!(!lamp.ready(None, 100));
        for frame in 101..101 + FRAMES {
            assert!(!lamp.ready(Some(7), frame));
        }
        assert!(lamp.ready(Some(7), 101 + FRAMES));
        assert!(!lamp.ready(Some(8), 102 + FRAMES));
        assert!(lamp.ready(Some(8), 102 + 2 * FRAMES));
        assert!(!lamp.ready(None, 103 + 2 * FRAMES));
        assert!(!lamp.ready(Some(8), 104 + 2 * FRAMES));
        assert!(lamp.ready(Some(8), 104 + 3 * FRAMES));
    }

    #[test]
    fn v26_draw_ranges_keep_duplicates_gaps_and_source_order() {
        let (mut starts, mut sizes) = ([0; DRAW_COPY_LIMIT], [0; DRAW_COPY_LIMIT]);
        assert_eq!(draw_ranges(&[], &mut starts, &mut sizes), 0);
        assert_eq!(draw_ranges(&[1, 4], &mut starts, &mut sizes), 0);
        assert_eq!(draw_ranges(&[1; DRAW_COPY_LIMIT + 1], &mut starts, &mut sizes), 0);
        assert_eq!(draw_ranges(&[1, 2, 3], &mut starts, &mut sizes), 1);
        assert_eq!(draw_ranges(&[1, 2, 9], &mut starts, &mut sizes), 2);
        for length in 3..=DRAW_COPY_LIMIT {
            let slots = [NULL, NULL, 7, 8, 9, 2, 8, 9, 11, 12, 4, 7, 8, 9, 7, 0];
            let from = &slots[..length];
            let n = draw_ranges(from, &mut starts, &mut sizes);
            assert_eq!(n, 1 + from.windows(2).filter(|pair| pair[1] != pair[0] + 1).count());
            let actual: Vec<_> = (0..n).flat_map(|i| starts[i]..starts[i] + sizes[i]).collect();
            assert_eq!(actual, from);
        }
        assert_eq!(draw_ranges(&[NULL; DRAW_COPY_LIMIT], &mut starts, &mut sizes), DRAW_COPY_LIMIT);
    }

    #[test]
    fn blocks_go_round_and_say_when_they_are_too_few() {
        let b = Blocks::new(4);
        assert_eq!((b.take(), b.take(), b.take(), b.take()), (0, 1, 2, 3));
        assert_eq!(b.over.load(Relaxed), 0);
        assert_eq!((b.take(), b.over.load(Relaxed)), (0, 1));
        // A frame's blocks are free again when the frames after it have passed.
        (0..RING_FRAMES).for_each(|_| b.frame());
        assert_eq!((b.take(), b.over.load(Relaxed), b.most.load(Relaxed)), (1, 2, 5));
        b.frame();
        assert_eq!((b.take(), b.over.load(Relaxed)), (2, 2));
    }

    /// The heaps, the views every signature has, and buffer views of every kind, with the debug layer's agreement.
    #[test]
    fn the_heap_holds_views_the_card_accepts() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let began = Instant::now();
        let v = Views::new(&gpu.device, space.clone(), textures, tables.clone(), Files::new(&gpu.device).expect("the books")).expect("views");
        println!("the heaps stand after {:?}", began.elapsed());
        let address = (9u64 << 30) + 0x1_2340;
        space.hold(address, 65536).expect("held");
        for (slot, words, unordered) in [
            (3, [0, 1, 0x1688, 0, 3, 0, 10, 20, 0, 0], false),
            (4, [39, 1, 1, 0, 100, 0, 0, 0, 1, 0], true),
            (5, [10, 1, 0x1688, 0, 2, 0, 100, 0, 0, 0], false),
            (6, [42, 1, 2, 0, 100, 0, 0, 0, 0, 0], true),
            (7, whole_buffer(65536, false), false),
        ] {
            v.described_buffer(slot, &words, unordered, address, &NOTHING, false);
        }
        v.constants(8, address & !255, 300, &NOTHING, false);
        v.constants(9, address + 4, 300, &NOTHING, false);
        v.described_buffer(10, &[71, 1, 0, 0, 0, 0, 5, 0, 0, 0], false, address, &NOTHING, false);
        assert_eq!((v.word(3, true), v.word(3, false), v.word(5, true)), (3 | 3 << 28, 3, 5));
        assert_eq!((v.va(3), v.va(9), v.va(10)), (space.va(address) + 3 * 20, 0, 0));
        // Constants up high are named by an address the short form has room for, and can still be named by their slot.
        let short = space.short(address & !255, 300).expect("a short address");
        assert!(v.is_short(8) && !v.is_short(9) && !v.is_short(3));
        assert_eq!((v.word(8, false), v.word(8, true), v.slot_word(8, true), v.va(8)), (short_word(short), short_word(short), 8, space.va(address & !255)));
        // The words of a ready table that begins at record 3, as programs read them.
        for packed in [false, true] {
            let read = gpu.read_buffer(&tables.resource, Views::table(3, packed), 6 * 4);
            let words: Vec<u32> = read.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
            assert_eq!(words, (3..9).map(|n| v.word(n, packed)).collect::<Vec<_>>());
        }
        v.copy(Views::ring_slot(2, 7), 3, 5);
        assert_eq!(v.copy_draw_batch(Views::ring_slot(2, 13), &[3, 4, 5]), 0);
        assert_eq!(v.copy_draw_batch(Views::ring_slot(2, 13), &[3, 4, 7]), 0);
        assert_eq!(v.copy_draw_batch(Views::ring_slot(2, 13), &[3, 4, 7, 5, 6, 3]), 3);
        v.sampler(127, &as_desc::<D3D12_SAMPLER_DESC, 13>(&[0x55, 1, 2, 3, 0, 16, 1, 0, 0, 0, 0, 0, 0x4480_0000]));
        gpu.run(|l| {
            // SAFETY: heaps of ours on a list of ours.
            unsafe { l.SetDescriptorHeaps(&v.heaps()) };
        });
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
        println!("{}", v.line());
    }

    /// The engine keeps copies of a view's record for longer than what it is a view of, and the object's place has another one by then: a buffer in
    /// place of a depth texture's stencil took the card down, a buffer in place of a buffer would be shown as it.
    #[test]
    fn a_record_shows_nothing_of_what_came_after_its_object() {
        use crate::render::resources::tests::{another_at, buffer, plain};
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures.clone(), tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let memory = 9u64 << 30;
        space.hold(memory, 65536).expect("held");
        let depth = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 20, 1, 0, 0, 2, 0];
        let (stencil, texels) = ([22, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0], [41, 1, 0x1688, 0, 0, 0, 16, 0, 0, 0]);
        for (object, words) in [(plain(depth, 0x5000_0000), stencil), (buffer(memory, 4096), texels)] {
            let record = records::of_object(false, Name::of(object), Some(&words), 60).expect("room");
            let at = record.as_ptr() as u64;
            textures.of(object, &depth).expect("a texture").depth();
            // SAFETY: a record of the test's.
            unsafe { v.record(60, at) };
            let shown = (v.shown(60).is_some(), v.va(60));
            assert_eq!(shown, if words == stencil { (true, 0) } else { (false, space.va(memory)) });
            textures.let_go(object, 0x5000_0000);
            assert_eq!(crate::render::objects::tests::call!(object, 0x10), 0);
            // Gone, and then with a buffer in its place.
            for next in [false, true] {
                if next {
                    another_at(object, memory, 4096);
                    assert!(resources::what(object).is_some());
                }
                // SAFETY: as above.
                unsafe {
                    v.record(60, at);
                    assert_eq!((v.shown(60), v.va(60), v.raw_bytes(at), v.bytes_shown(at)), (None, 0, None, None));
                }
            }
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
        // SAFETY: a plain question.
        unsafe { gpu.device.GetDeviceRemovedReason() }.expect("the card is there");
    }

    /// Two of the engine's pool lie on one page and are used by turns. The one whose turn is long over goes while memory is short: its places show
    /// nothing, lists on their way keep it, and when it is used again the same places show the new one.
    #[test]
    fn a_picture_at_rest_goes_and_its_places_show_the_next_one() {
        use crate::render::resources::tests::plain;
        use crate::system::memory;
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space, textures.clone(), tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let of = Arc::downgrade(&v);
        textures.on_birth(Box::new(move |object| of.upgrade().expect("the views").born(object)));
        let of = Arc::downgrade(&v);
        textures.on_rest(Box::new(move |these| of.upgrade().expect("the views").rest(these)));
        // A depth texture shaders write as well, and a target; the third lies in the pool alone, the fourth not at all.
        let depth = [3, 0, 0, 0, 256, 0, 256, 1 | 1 << 16, 20, 1, 0, 0, 6, 0];
        let target = [3, 0, 0, 0, 256, 0, 256, 1 | 1 << 16, 28, 1, 0, 0, 1, 0];
        let pool = memory::pool_range(16 << 20) as u64;
        let at = |n: u64| pool + n * (4 << 20);
        for (n, first) in [(0, 100), (1, 100), (2, 300)] {
            (0..64).for_each(|page| memory::lay_pool_page(at(n) + page * 65536, first + page));
        }
        let objects = [plain(depth, at(0)), plain(target, at(1)), plain(target, at(2)), plain(target, 0x5000_0000)];
        objects.iter().zip([at(0), at(1), at(2), 0x5000_0000]).for_each(|(&object, address)| textures.made_at(address, object));
        let [first, second, alone, elsewhere] = objects;
        let texels = [21, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0];
        v.own(101, first, &depth, Some(&texels), false);
        v.own(102, first, &depth, None, true);
        assert!(v.shown(101).is_none(), "nothing was done with it yet");
        let was = textures.of(first, &depth).expect("a texture");
        [(second, target), (alone, target), (elsewhere, target)].iter().for_each(|(o, shape)| drop(textures.of(*o, shape).expect("a texture")));
        for (slot, object) in [(103, second), (104, alone), (105, elsewhere)] {
            v.own(slot, object, &target, None, false);
        }
        assert_eq!([101, 103, 104, 105].map(|slot| v.shown(slot).is_some()), [true; 4], "{}", v.line());
        // Shaders have written nothing so far, so there is nothing they could: a depth texture costs no more than itself.
        assert!(v.shown(102).is_none() && was.lacks_twin());
        let bytes = textures.bytes_there();
        textures.twinned(first, &was);
        assert!(v.shown(102).is_some() && !was.lacks_twin() && textures.bytes_there() > bytes);
        let id = was.id;
        let was = {
            let held = was;
            Arc::downgrade(&held)
        };
        // The second goes on being used. (By the clock it would take five seconds.)
        let look = |short: bool| {
            for _ in 0..200 {
                drop(textures.of(second, &target));
                textures.rest.hurry();
                textures.let_rest(if short { super::super::rest::Left::Short } else { super::super::rest::Left::Enough });
            }
        };
        look(false);
        assert_eq!(textures.all().len(), 4, "there is room: {}", textures.line());
        look(true);
        assert_eq!(textures.all().len(), 3, "{}", textures.line());
        assert!(textures.all().iter().all(|(o, _)| *o != first));
        assert_eq!([101, 102, 103, 104, 105].map(|slot| v.shown(slot).is_some()), [false, false, true, true, true]);
        // What the card may still read is there for some frames, and then it is not.
        assert!(was.strong_count() > 0);
        (0..=2 * FRAMES).for_each(|_| {
            textures.frame();
            v.frame();
        });
        assert_eq!(was.strong_count(), 0, "its memory went back");
        // Used again.
        let next = textures.of(first, &depth).expect("a texture");
        assert!(next.id != id && v.shown(101) == Some(format!("tex{}", next.id)), "{:?}", v.shown(101));
        assert!(v.shown(102).is_none());
        textures.twinned(first, &next);
        assert_eq!(v.shown(102), v.shown(101));
        assert!(textures.line().contains("1 went for want of room") && textures.line().contains("1 came back"), "{}", textures.line());
        assert_eq!(gpu.complaints(), Vec::<String>::new());
        // SAFETY: a plain question.
        unsafe { gpu.device.GetDeviceRemovedReason() }.expect("the card is there");
    }

    /// The engine gives up all its pictures and makes others in one frame: the old ones go first, though places still show them and frames would
    /// have to pass, if the card is through with the lists that may use them.
    #[test]
    fn what_was_given_up_makes_room_for_what_is_made() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space, textures.clone(), tables, Files::new(&gpu.device).expect("the books")).expect("views");
        // Whether the lists are through, and how many were to go each time that was asked.
        let asked = Arc::new(Mutex::new((false, Vec::new())));
        let (of, who) = (Arc::downgrade(&v), asked.clone());
        textures.on_want_of_room(Box::new(move |these| {
            let mut asked = who.lock().unwrap();
            asked.1.push(these.len());
            if !asked.0 {
                return Err([0, 1]);
            }
            of.upgrade().expect("the views").let_go_of(these);
            Ok(())
        }));
        let times = || asked.lock().unwrap().1.clone();
        // The engine makes an object for another one.
        let another = || v.made(0xf000, 0x5000_0000, true);
        let shape = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 28, 1, 0, 0, 1, 0];
        let make = |object: usize| Arc::downgrade(&textures.of(object, &shape).expect("a texture"));
        let there = |all: &[&std::sync::Weak<Tex>]| all.iter().map(|t| t.strong_count() > 0).collect::<Vec<_>>();
        let (first, second, had, stays) = (make(0x7000), make(0x8000), make(0xa000), make(0x9000));
        // One is shown in two places, one in a place that showed the other before, and one goes on being used.
        for (slot, object) in [(101, 0x7000), (102, 0x7000), (103, 0x7000), (103, 0x8000), (104, 0x9000)] {
            v.own(slot, object, &shape, None, false);
        }
        textures.let_go(0x7000, 0);
        textures.let_go(0x8000, 0);
        // It is not much, so frames may pass.
        another();
        assert_eq!((times(), there(&[&first, &second])), (vec![], vec![true; 2]));
        // It is, but the card is not through: they stay, and in this frame nobody waits again.
        textures.enough.store(1, Relaxed);
        another();
        another();
        assert_eq!((times(), there(&[&first, &second])), (vec![2], vec![true; 2]));
        assert!(v.shown(101).is_some());
        // In the next one it is, and one more was given up, which somebody else has: the others are gone before anything is made, what showed them
        // shows nothing, and copies of views from before are none any more.
        textures.frame();
        let has = had.upgrade();
        textures.let_go(0xa000, 0);
        asked.lock().unwrap().0 = true;
        let went = v.went();
        another();
        assert_eq!((times(), there(&[&first, &second, &had, &stays])), (vec![2, 3], vec![false, false, true, true]));
        assert_eq!([101, 102, 103, 104].map(|slot| v.shown(slot).is_some()), [false, false, false, true]);
        assert_ne!(v.went(), went);
        // That one waits for its frames, whether it is had until then or not.
        assert_eq!(textures.waiting.load(Relaxed), 0);
        drop(has);
        another();
        assert_eq!((times().len(), there(&[&had]), textures.given_up() > 0), (2, vec![true], true));
        (0..=FRAMES).for_each(|_| textures.frame());
        assert_eq!((times().len(), textures.waiting.load(Relaxed), there(&[&had]), textures.given_up()), (2, 0, vec![false], 0));
        // By frames alone it goes as before.
        textures.enough.store(u64::MAX, Relaxed);
        textures.let_go(0x9000, 0);
        (0..=FRAMES).for_each(|_| textures.frame());
        assert_eq!((there(&[&stays]), textures.waiting.load(Relaxed)), (vec![true], 0));
        v.turn(104, None);
        (0..=FRAMES).for_each(|_| v.frame());
        assert_eq!(there(&[&stays]), [false]);
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// What is said to be a format for buffers is one, and what is none is refused before the card hears of it.
    #[test]
    fn a_buffer_is_shown_in_the_formats_there_are_for_it() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let address = (9u64 << 30) + 0x1_0000;
        space.hold(address, 65536).expect("held");
        let shown = |format: u32, unordered: bool| {
            let mut words = [0; 10];
            (words[0], words[1], words[if unordered { 4 } else { 6 }]) = (format, 1, 16);
            v.described_buffer(70, &words, unordered, address, &NOTHING, false);
            v.va(70) != 0
        };
        // Plain numbers and decimals, as the game's programs read and write them; a depth, a stencil, a compressed one.
        for format in [2, 6, 10, 16, 24, 26, 28, 34, 36, 41, 42, 54, 56, 57, 61, 62] {
            assert!(shown(format, false) && (format == 6 || shown(format, true)), "{format}");
        }
        for format in [19, 20, 21, 22, 40, 44, 45, 46, 47, 55, 71] {
            assert!(!shown(format, false) && !shown(format, true), "{format}");
        }
        (0..128).for_each(|format| _ = (shown(format, false), shown(format, true)));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
        // SAFETY: a plain question.
        unsafe { gpu.device.GetDeviceRemovedReason() }.expect("the card is there");
    }

    /// A slot whose texture the engine streams shows what there is of it, then what comes, and nothing when the engine has given it up. The card
    /// reads the texels through the slot.
    #[test]
    fn a_slot_shows_what_its_handle_has() {
        use crate::render::files_tiles::{self as tiles, tests as painted};
        use crate::render::files::Landing;
        use crate::render::handles::{Kind, Range};
        const READS: &str = "Texture2D<float4> of : register(t0); RWByteAddressBuffer o : register(u0);
            [RootSignature(\"DescriptorTable(SRV(t0)), UAV(u0)\")] [numthreads(4, 1, 1)] void main(uint i : SV_DispatchThreadID) {
                uint4 c = uint4(of.Load(int3(i, 3, 0)) * 255.0 + 0.5); o.Store(4 * i, c.x | c.y << 8 | c.z << 16 | c.w << 24); }";
        let (Some(gpu), Some(code)) = (Gpu::get(), crate::render::pipelines::tests::compiled("cs_6_6", READS)) else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let files = Files::new(&gpu.device).expect("the books");
        let v = Views::new(&gpu.device, space.clone(), textures, tables, files.clone()).expect("views");
        let port = files.clone();
        let key = painted::described(3, 256, 256, 1, 9, 28);
        let layout = tiles::layout(&key).expect("a layout");
        let (tiled, pieces) = painted::painted(&layout, 3);
        let brought = |first: u32| {
            let size = layout.bytes_from(first);
            let of = Range { kind: Kind::Whole, desc: key, first, cpu_read: false, shifted: false, content: None };
            let handle = port.hand_out(&of);
            let at = port.read_into(handle, 0, size) as usize;
            // SAFETY: memory of the read.
            unsafe { std::ptr::copy_nonoverlapping(tiled.as_ptr(), at as *mut u8, size as usize) };
            let Landing::Texture(memory, 0) = port.landing(at, size as usize) else { panic!("no place") };
            port.bytes_landed(&memory, 0, size as usize, true);
            port.issued(handle);
            handle
        };
        let record = |handle: u64, first: u32| {
            let mut desc = [0; 16];
            (desc[0], desc[1], desc[2], desc[4], desc[5]) = (28, 4, 0x1688, first, u32::MAX);
            (desc[10], desc[11]) = (handle as u32, (handle >> 32) as u32);
            Says::Placed { unordered: false, resource: key, desc }
        };
        let out = 20u64 << 30;
        space.hold(out, 4096).expect("held");
        let signature: ID3D12RootSignature = unsafe { gpu.device.CreateRootSignature(0, &code) }.expect("a signature");
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        // SAFETY: a program of ours with its own signature.
        let state: ID3D12PipelineState = unsafe { gpu.device.CreateComputePipelineState(&desc) }.expect("a pipeline");
        // The fourth row of the first level a slot shows.
        let reads = |slot: u32| -> Vec<u8> {
            // SAFETY: heaps, views and memory that live until the list has run.
            gpu.run(|l| unsafe {
                l.SetDescriptorHeaps(&v.heaps());
                l.SetComputeRootSignature(&signature);
                l.SetPipelineState(&state);
                l.SetComputeRootDescriptorTable(0, v.card(slot));
                l.SetComputeRootUnorderedAccessView(1, space.va(out));
                l.Dispatch(1, 1, 1);
            });
            let (buffer, at) = space.place(out).expect("memory");
            gpu.read_buffer(buffer, at, 16)
        };
        let row = |level: u32| pieces[&(level, 0)][3 * 4 * (256 >> level) as usize..][..16].to_vec();
        let counts = || [&v.counts.brought, &v.counts.without].map(|c| c.load(Relaxed));

        // On its way: whoever needs it waits.
        let coarse = brought(3);
        v.describe(50, &record(coarse, 3));
        assert!(v.is_coming(50));
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(5));
                files.settle();
            });
            v.bring(50);
        });
        assert_eq!((v.is_coming(50), counts(), reads(50)), (false, [1, 0], row(3)));
        // A finer one is on its way: until it is there the slot shows what it did.
        let fine = brought(0);
        v.describe(50, &record(fine, 0));
        assert_eq!((v.is_coming(50), reads(50)), (true, row(3)));
        files.settle();
        assert_eq!((v.is_coming(50), reads(50)), (false, row(0)));
        // It is there: seen at once, by a draw's own view as well, from the level each asks for.
        v.describe(51, &record(fine, 2));
        v.describe(Views::ring_slot(0, 0), &record(fine, 1));
        assert_eq!((v.is_coming(51), reads(51), reads(Views::ring_slot(0, 0))), (false, row(2), row(1)));
        // One that is not there, nor on its way, and one without memory.
        port.release(coarse);
        v.describe(52, &record(coarse, 3));
        v.describe(53, &record(0, 0));
        assert_eq!((v.is_coming(52), v.is_coming(53), reads(52), reads(53)), (false, false, vec![0; 16], vec![0; 16]));
        // Given up: the frames that may still read it have it.
        port.release(fine);
        (0..FRAMES - 1).for_each(|_| v.frame());
        assert_eq!(reads(50), row(0));
        v.frame();
        assert_eq!((v.shown(50), reads(50), counts()), (None, vec![0; 16], [1, 0]));
        // One the title writes itself, and faster than it is brought: whoever needs it waits for what was written before he came, and no longer.
        let at = tiled.as_ptr() as u64;
        v.describe(54, &record(at, 0));
        assert!(v.is_coming(54));
        files.settle();
        assert_eq!((v.is_coming(54), reads(54)), (false, row(0)));
        files.memory_written(at);
        files.memory_written(at);
        assert!(v.is_coming(54));
        std::thread::scope(|s| {
            let waits = s.spawn(|| v.bring(54));
            std::thread::sleep(Duration::from_millis(2));
            // (Its memory is read after the write he waits for: the first that comes is enough, though there is another write by then.)
            files.once();
            files.memory_written(at);
            waits.join().expect("he goes on");
        });
        assert_eq!((v.is_coming(54), counts()), (true, [2, 0]));
        files.settle();
        assert_eq!((v.is_coming(54), reads(54)), (false, row(0)));
        // It becomes ours while the engine writes another view into a slot that shows it: the engine's stays.
        let other = brought(2);
        files.settle();
        v.describe(55, &record(at, 0));
        let ours = std::thread::scope(|s| {
            let making = v.places.making(55);
            let ours = s.spawn(|| v.became_ours(0, at));
            std::thread::sleep(Duration::from_millis(50));
            v.describe(55, &record(other, 2));
            drop(making);
            ours.join().expect("he goes on")
        });
        assert_eq!((ours, reads(55)), (1, row(2)), "the other slot that showed it, and not this one");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn v40_texture_recheck_keeps_first_and_urgent_uploads() {
        let first = COMING | WORTH;
        assert!(needs_hurry(first, None));
        assert!(needs_hurry(first, Some(1)));
        assert!(needs_hurry(16 * WRITTEN | first, Some(17)));
        assert!(!needs_hurry(17 * WRITTEN | first, Some(17)));
        assert!(!needs_hurry(COMING, None)); // already timed out
        assert!(!needs_hurry(0, None));
        assert!(needs_hurry(17 * WRITTEN | first, None)); // no write count from a different owner
    }

    #[test]
    fn v40_texture_timeout_cannot_clear_a_replacement_or_late_publication() {
        let first = COMING | WORTH;
        let waits = AtomicU32::new(first);
        assert!(!expire_wait(&waits, first, false));
        assert_eq!(waits.load(Relaxed), first);
        let later = 17 * WRITTEN | first;
        waits.store(later, Release);
        assert!(!expire_wait(&waits, first, true));
        assert_eq!(waits.load(Relaxed), later);
        assert!(expire_wait(&waits, later, true));
        assert_eq!(waits.load(Relaxed), later & !WORTH);
        assert!(!expire_wait(&waits, later, true));
    }

    #[test]
    fn short_wait_only_for_rewritten_textures_already_shown() {
        let shows = |n: u32| n * WRITTEN | COMING | WORTH;
        assert_eq!(bring_limit(shows(0), Some(120)), BRING);
        assert_eq!(bring_limit(shows(15), Some(16)), BRING);
        assert_eq!(bring_limit(shows(16), None), BRING);
        assert_eq!(bring_limit(shows(16), Some(17)), Duration::from_millis(8));
        assert_eq!(bring_limit(shows(120), Some(122)), BRING_AGAIN);
        assert!(!has_come(shows(16), Some(17)));
        assert!(has_come(shows(17), Some(17)));
    }

    #[test]
    fn who_waits_for_a_write_goes_by_what_the_slot_shows() {
        let shows = |written: u32| written.wrapping_mul(WRITTEN) | COMING | WORTH;
        assert!(has_come(WORTH, None) && !has_come(shows(9), None), "of all others he waits for the last");
        assert_eq!([4, 5, 6].map(|n| has_come(shows(n), Some(5))), [false, true, true]);
        // (After very many writes the numbers begin anew.)
        assert_eq!([u32::MAX, 0, 1].map(|n| has_come(shows(n), Some(0))), [false, true, true]);
        assert!(has_come(shows(1 << 30), Some(1 << 30)));
    }

    /// Corners' positions begin on any four bytes of the game's buffers. A program reads two of them through each view.
    #[test]
    fn three_floats_are_read_wherever_they_begin() {
        const READS: &str = "Buffer<float3> of : register(t0); RWByteAddressBuffer o : register(u0);
            [RootSignature(\"DescriptorTable(SRV(t0)), UAV(u0)\")] [numthreads(1, 1, 1)] void main() { o.Store3(0, asuint(of[0])); o.Store3(12, asuint(of[1])); }";
        let (Some(gpu), Some(code)) = (Gpu::get(), crate::render::pipelines::tests::compiled("cs_6_6", READS)) else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let out = (20u64 << 30) + 0x4000;
        space.hold(out, 4096).expect("held");
        let base = (160u64 << 30) + 0x55_0010;
        space.hold(base, 4096).expect("held");
        let all: Vec<f32> = (0..64).map(|n| n as f32 + 0.5).collect();
        // SAFETY: our own numbers.
        unsafe { space.write(base, all.as_ptr().cast(), 256) }.expect("written");
        let begins = [0u32, 1, 2, 3, 7, 20];
        for (slot, first) in (30..).zip(begins) {
            let view = BufferView { unordered: false, form: Form::Typed { format: 6, texel: 12 }, address: base + 4 * u64::from(first), count: 2, shift: 0, stride: 12 };
            assert!(v.buffer(slot, &view), "a view of floats from number {first} on");
        }
        // SAFETY: a program of ours with its own signature; heaps, views and memory that live until the list has run.
        unsafe {
            let signature: ID3D12RootSignature = gpu.device.CreateRootSignature(0, &code).expect("a signature");
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let state: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).expect("a pipeline");
            gpu.run(|l| {
                l.SetDescriptorHeaps(&v.heaps());
                l.SetComputeRootSignature(&signature);
                l.SetPipelineState(&state);
                for (n, slot) in (0..begins.len() as u32).map(|n| (n, 30 + n)) {
                    l.SetComputeRootDescriptorTable(0, v.card(slot));
                    l.SetComputeRootUnorderedAccessView(1, space.va(out) + 32 * u64::from(n));
                    l.Dispatch(1, 1, 1);
                }
            });
        }
        let (buffer, at) = space.place(out).expect("memory");
        for (n, first) in begins.into_iter().enumerate() {
            let read: Vec<f32> = gpu.read_buffer(buffer, at + 32 * n as u64, 24).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            assert_eq!(read, all[first as usize..][..6], "from number {first} on");
        }
        assert_eq!((v.counts.between.load(Relaxed), gpu.complaints()), (0, Vec::new()));
    }

    /// The engine writes a buffer's views before it says that it made it. When it takes its time they show the title's memory until then.
    #[test]
    fn a_view_follows_its_buffer_to_the_cards_memory() {
        use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        let Some(gpu) = Gpu::get() else { return };
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let piece = pieces::new(16 << 20, 0).expect("a piece") as u64;
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables.clone(), Files::new(&gpu.device).expect("the books")).expect("views");
        let memory = vec![0u64; 4 * TITLE as usize];
        let heap = memory.as_ptr() as u64;
        let device = Writer::new(v.clone(), (&raw const heap) as usize);
        let at = |slot: u32| heap + 32 * u64::from(slot);
        let write = |slot: u32, address: u64| {
            let mut desc = [0u32; 16];
            (desc[0], desc[1], desc[2], desc[4], desc[6], desc[8]) = (39, 1, 0x1688, 0, 16, 1);
            (desc[10], desc[11]) = (address as u32, (address >> 32) as u32);
            device.placed(at(slot), false, &[1; 14], &desc);
            // SAFETY: a record in memory of this test's.
            unsafe { v.record(slot, at(slot)) };
        };
        let words = |slot: u32| gpu.read_buffer(&tables.resource, Views::table(slot, true), 4);
        // Two buffers in different 64 KiB, and somebody has a copy of the first one's record.
        let (a, b) = (piece + 5 * 65536 + 256, piece + 9 * 65536 + 4);
        write(100, a);
        write(101, b);
        // SAFETY: as above.
        unsafe {
            std::ptr::copy_nonoverlapping(at(100) as *const Words, at(5000) as *mut Words, 1);
            v.entry(5000, at(5000));
        }
        assert_eq!(v.of(5000), 100);
        std::thread::sleep(2 * ANNOUNCED);
        v.settle();
        let shown = [a, b].map(|a| space.va(a));
        assert_eq!((space.may_go(a), space.may_go(b), [100, 101].map(|s| v.va(s))), (true, true, shown));
        // The first is announced: its view shows the card's memory now. Nothing happens to the other's, which has another view by then.
        assert_eq!(space.hold(a, 1024), Ok(true));
        v.moved(a, 1024);
        assert_eq!((v.va(100), v.va(100) != shown[0], v.of(5000)), (space.va(a), true, 100));
        assert!(words(5000) == words(100));
        // (Not either where the title's memory was shown before, to somebody who had an address alone. The view is written, and then comes the buffer.)
        let c = piece + 20 * 65536;
        assert_eq!(space.show(c + 512, 8, Wants::Always("a test")), Ok(true));
        write(102, c);
        let before = space.va(c);
        assert_eq!((v.va(102), space.hold(c, 4096)), (before, Ok(true)));
        v.moved(c, 4096);
        assert!(v.va(102) != before && v.va(102) == space.va(c));
        write(101, a + 16);
        assert_eq!(space.hold(b, 1024), Ok(true));
        v.moved(b, 1024);
        v.moved(a, 1024);
        assert_eq!((v.va(101), v.counts.moved.load(Relaxed), v.loose.lock().unwrap().len()), (space.va(a + 16), 2, 0));
        // Streamed memory is never shown for such a view. It names the buffer's place on the card from the beginning, however late that is announced.
        // SAFETY: a plain reservation of this test's.
        let streamed = unsafe { VirtualAlloc(None, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64 + 3 * 65536;
        write(103, streamed);
        std::thread::sleep(2 * ANNOUNCED);
        v.settle();
        assert_eq!((space.is_shown(streamed), space.opened_by_address(), space.hold(streamed, 1024)), (false, 0, Ok(false)));
        assert_eq!(v.va(103), space.va(streamed));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// The engine's persistent heap as its device and its tables' writers leave it: a copy of a record needs no view, unless its original
    /// is another by now.
    #[test]
    fn a_ready_tables_place_names_the_view_it_has_a_copy_of() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables.clone(), Files::new(&gpu.device).expect("the books")).expect("views");
        let memory = vec![0u64; 4 * TITLE as usize];
        let heap = memory.as_ptr() as u64;
        let device = Writer::new(v.clone(), (&raw const heap) as usize);
        let at = |slot: u32| heap + 32 * u64::from(slot);
        let address = 9u64 << 30;
        space.hold(address, 65536).expect("held");
        let buffer = |slot: u32, first: u32| {
            let mut desc = [0u32; 16];
            (desc[0], desc[1], desc[2], desc[4], desc[6], desc[8]) = (39, 1, 0x1688, first, 16, 1);
            (desc[10], desc[11]) = (address as u32, (address >> 32) as u32);
            device.placed(at(slot), false, &[1; 14], &desc);
        };
        let words = |slot: u32| {
            let read = |packed| gpu.read_buffer(&tables.resource, Views::table(slot, packed), 4);
            [false, true].map(|packed| u32::from_le_bytes(read(packed).try_into().unwrap()))
        };
        // SAFETY: records in memory of this test's.
        unsafe {
            buffer(100, 5);
            v.record(100, at(100));
            let copy = |from: u32, to: u32| std::ptr::copy_nonoverlapping(at(from) as *const Words, at(to) as *mut Words, 1);
            copy(100, 5000);
            for n in 1..3 {
                v.entry(5000, at(5000));
                assert_eq!((v.of(5000), v.of(100), v.counts.same.load(Relaxed)), (100, 100, n));
                assert_eq!((words(5000), words(100)), ([100, 100 | 1 << 28], [100, 100 | 1 << 28]));
            }
            assert_eq!(v.counts.buffers.load(Relaxed), 1, "one view for all of them");
            // The original is another view now: the copy goes on showing what it showed, in its own slot, and nobody has to say so.
            buffer(100, 6);
            v.record(100, at(100));
            assert_eq!((v.of(5000), v.va(5000), v.va(100)), (5000, space.va(address + 20), space.va(address + 24)));
            assert_eq!((words(5000), words(100)), ([5000, 5000 | 1 << 28], [100, 100 | 2 << 28]));
            assert_eq!(v.counts.given.load(Relaxed), 1);
            // Copied again, by the device this time, it is the new one: of its own for a while, then the original's.
            device.copied(at(5000), at(100), 1);
            assert_eq!((v.of(5000), v.va(5000)), (5000, space.va(address + 24)));
            (0..200).for_each(|_| v.frame());
            v.entry(5000, at(5000));
            assert_eq!((v.of(5000), words(5000)), (100, [100, 100 | 2 << 28]));
            // A place the engine writes one view after the other into, to copy each away, and tells nobody of.
            for (n, to) in (7..).zip(5010..5014) {
                buffer(101, n);
                copy(101, to);
                v.entry(to, at(to));
            }
            assert_eq!((5010..5014).map(|to| (v.of(to), v.va(to))).collect::<Vec<_>>(), (0..4).map(|n| (5010 + n, space.va(address + 28 + 4 * u64::from(n)))).collect::<Vec<_>>());
            assert_eq!(v.va(101), 0, "it was never spoken of");
            // What the engine makes right in the table.
            device.constants(at(5001), address + 256, 256);
            v.entry(5001, at(5001));
            let short = short_word(space.short(address + 256, 256).expect("a short address"));
            assert_eq!((v.of(5001), v.va(5001), words(5001)), (5001, space.va(address + 256), [short; 2]));
            // A place that held a copy, written as a view of its own.
            buffer(5000, 8);
            v.record(5000, at(5000));
            assert_eq!((v.of(5000), words(5000)), (5000, [5000; 2]));
            // An original that is given back, once no list reads it: it keeps nothing alive, and the copy shows what it did.
            let shape = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 28, 1, 0, 0, 1, 0];
            let object = 0x7000usize;
            let texture = v.textures.of(object, &shape).expect("a texture");
            let holders = || Arc::strong_count(&texture);
            let before = holders();
            buffer(102, 20);
            v.record(102, at(102));
            copy(102, 5020);
            v.entry(5020, at(5020));
            assert_eq!(v.of(5020), 102);
            v.own(102, object, &shape, None, false);
            assert_eq!(holders(), before + 1);
            v.given_back(102, at(102));
            assert_eq!((v.of(5020), v.va(5020), v.va(102)), (5020, space.va(address + 80), 0));
            (0..FRAMES).for_each(|_| v.frame());
            assert_eq!((holders(), v.counts.ended.load(Relaxed)), (before, 0));
            // A place with a texture of its own begins to borrow: programs may find its slot by the number, so it shows the texture and keeps it until
            // no list reads it, and nothing after that. (It showed a texture nobody kept, and the card read memory that was gone.)
            buffer(5030, 30);
            v.record(5030, at(5030));
            v.own(5030, object, &shape, None, false);
            copy(103, 5030);
            buffer(103, 21);
            v.record(103, at(103));
            (0..200).for_each(|_| v.frame());
            copy(103, 5030);
            v.entry(5030, at(5030));
            assert!(!v.is_stale(5030), "its slot shows a texture that nobody keeps");
            assert_eq!((v.of(5030), holders()), (103, before + 1));
            (0..=2 * FRAMES).for_each(|_| v.frame());
            assert_eq!((holders(), v.stands_in[5030].load(Relaxed), v.counts.vacated.load(Relaxed)), (before, 0, 1));
            // Were one to lose its texture any other way, it is found.
            v.own(5031, object, &shape, None, false);
            assert!(!v.is_stale(5031));
            v.turn(5031, None);
            assert!(v.is_stale(5031));
            (0..ROUND).for_each(|_| v.frame());
            assert_eq!((v.is_stale(5031), v.counts.stale.load(Relaxed), v.stands_in[5031].load(Relaxed)), (false, 1, 0));
            // (One that shows a buffer is left as it is.)
            v.given_back(100, at(100));
            assert_eq!(v.va(100), space.va(address + 24));
            // One made for a draw, somewhere else, copied into a table: it has no original.
            let mine = [0u64; 4];
            device.constants(mine.as_ptr() as u64, address + 512, 48);
            assert_eq!(Views::constants_at(mine.as_ptr() as u64), Some((address + 512, 48)));
            device.copied(at(5002), mine.as_ptr() as u64, 1);
            assert_eq!((v.of(5002), v.va(5002)), (5002, space.va(address + 512)));
        }
        let c = &v.counts;
        assert_eq!((c.entries.load(Relaxed), c.same.load(Relaxed), c.no_room.load(Relaxed)), (12, 5, 0));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    #[test]
    fn null_uav_words_match_requested_dimension() {
        let buf = Views::null_uav_words(decode::BUFFER);
        assert_eq!((buf[0], buf[1], buf[4], buf[8]), (39, decode::BUFFER, 1, 1));
        let buf_desc = as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&buf);
        assert_eq!(buf_desc.Format, DXGI_FORMAT_R32_TYPELESS);
        assert_eq!(buf_desc.ViewDimension, D3D12_UAV_DIMENSION_BUFFER);

        let tex2d = Views::null_uav_words(4);
        assert_eq!((tex2d[0], tex2d[1], tex2d[4]), (28, 4, 0));
        let tex2d_desc = as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&tex2d);
        assert_eq!(tex2d_desc.Format, DXGI_FORMAT_R8G8B8A8_UNORM);
        assert_eq!(tex2d_desc.ViewDimension, D3D12_UAV_DIMENSION_TEXTURE2D);

        let tex3d = Views::null_uav_words(8);
        assert_eq!((tex3d[0], tex3d[1], tex3d[4]), (28, 8, 1));
        let tex3d_desc = as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&tex3d);
        assert_eq!(tex3d_desc.ViewDimension, D3D12_UAV_DIMENSION_TEXTURE3D);

        let unknown = Views::null_uav_words(99);
        assert_eq!((unknown[0], unknown[1]), (28, 4));
    }
}
