//! The card's side of the files' textures (`docs/PC_RENDER.md`, "The files' textures"): memory for them, the textures ([`Tex`]), room in which the
//! processor lays their rows out ([`Card::lay`]), and the queue that copies those ([`Worker`]).
//!
//! Nobody writes to such a texture once it can be seen. So it lies in the layout COMMON for good: the copying queue writes it there and every
//! program reads it there, without a barrier. Its memory is a stretch of a heap, in steps of 4 KiB for small textures and of 64 KiB for all
//! others. A stretch is looked for from the first heap on, so that the last ones run empty and can go. When much of the heaps is free and none is
//! empty, the textures of the emptiest move into the others ([`Card::choose`]): a texture is the same one wherever it lies ([`Tex`], [`Made`]).

use std::collections::{BTreeMap, VecDeque};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

use larp_formats::texture::Layout;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory4};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::core::Interface;

use super::card;
use super::decode::{self, family, members, pc_format, typeless};
use super::fast::Map;
use super::files_tiles::{self as tiles, Key, Read, Rows};
use super::gdeflate_loader::{self as gdeflate, Came, Loader, Supply};
use super::limit;
use super::slow::{self, On};
use super::space::buffer_desc;
use crate::d3d::err;

/// Steps in which memory is dealt out: to textures whose finest level is small, and to all others.
const STEP: [u64; 2] = [4 << 10, 64 << 10];
/// Bytes of a heap for either. (A larger texture gets one of its own size.)
const HEAP: [u64; 2] = [4 << 20, 32 << 20];
// v4.2, inspired by LarpCity 1.4.3's optional pressure pool. A short
// synchronous heap still belongs to the regular 64 KiB alignment class.
// One at a time, never created in advance or used to lower texture detail.
const PRESSURE_HEAP: u64 = 8 << 20;
// Cuba Libre v1.1.0, inspired by Darner 529881de and 738fa445 (TrustNo1).
// Only real upload misses can grow the pool. At most one residency request is
// outstanding, and no speculative heap is ever allocated.
#[derive(Default)]
struct Growth {
    last: u64,
    // Keep an extra reference until the residency fence signals, including
    // when placement fails, a copy is cancelled or emergency cleanup runs.
    pending: Option<ID3D12Heap>,
    pressure_attempt: Option<Instant>,
    pressure_created: Option<Instant>,
    pressure_regrew: Option<Instant>,
    regular_upload: Option<Instant>,
}

// Only called after a genuine local upload miss. The existing growth gate
// serializes the final search, this decision and insertion of the new heap.
fn v42_candidate(kind: usize, request: Allocation, bytes: u64, margin: i64, hint: super::governor::Hint) -> bool {
    kind == 1 && request == Allocation::Upload && (1..=PRESSURE_HEAP).contains(&bytes)
        && margin < URGENT + HEAP[1] as i64 && hint.pressure && hint.mid_trim
}

fn v42_available(last: Option<Instant>, now: Instant, group: &[Option<Heap>]) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= KEPT)
        && !group.iter().flatten().any(|h| h.bytes == PRESSURE_HEAP)
}

// v4.2.1: short local heaps were often followed by a full one in the same
// upload burst. Consider the normal fallback first only after observing that
// pattern, and only while regular heaps are still filling in under a second.
// Both the existing WDDM recovery margin and the per-allocation DXGI estimate
// must leave room. No speculative reserve, migration, or extra driver query.
fn v43_regular(growth: &Growth, now: Instant, margin: i64, tight: bool, hint: super::governor::Hint) -> bool {
    !tight && margin >= (256 << 20) + HEAP[1] as i64
        && hint.pressure && hint.mid_trim && hint.retire_early && hint.rebound_window
        && growth.pressure_regrew.is_some_and(|t| now.saturating_duration_since(t) < 6 * KEPT)
        && growth.regular_upload.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(1))
}


// Short-lived reduction of optional copies when we just recreated a heap
// of this class. Neither requested uploads nor migrations use this gate.
// Return to the unmodified schedule immediately on pressure or stale data.
fn v22_rebound_guard(recent: bool, headroom: i64, list_active: bool, steady: bool, free: u64, all: u64, heap: u64) -> bool {
    recent && list_active && steady && headroom >= (384 << 20)
        && free < (all / 8 + heap).min(all / 5)
}

fn v23_growth_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::dlss_inputs::says("CUBA_V23_GROWTH"))
}

fn hf6_refit() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::dlss_inputs::says("CUBA_HF6_REFIT"))
}

// v4.1: only voluntary packing is allowed to give up on a fragmented
// destination. This uses the worker's existing DXGI estimate and a fresh
// WDDM sample. An upload or a budget-driven migration always takes priority.
fn v41_local_moves(steady: bool, urgent: bool, margin: i64) -> bool {
    steady && !urgent && (URGENT..=(1280 << 20)).contains(&margin)
}

fn guard_copies() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::dlss_inputs::unless_off(std::env::var("CUBA_V22_REBOUND").ok().as_deref()))
}

fn has_margin(sample: Option<(u64, u64)>, remaining: i64, size: u64, tight: bool) -> bool {
    !tight && sample.is_some_and(|(room, used)| {
        let needed = (URGENT as u64).saturating_add(size);
        room.saturating_sub(used) >= needed && remaining.max(0) as u64 >= needed
    })
}

/// A heap with nothing in it stays so long.
const KEPT: Duration = Duration::from_secs(5);
/// Textures that move at a time, and their bytes; the same when the card is short of memory.
const MOVES: [(usize, u64); 2] = [(48, 8 << 20), (256, 48 << 20)];
// Private R21, adapted from recompdev/tequila a541fb9cc632 and fd2b384e49ec.
// Only optional relocations share a budget. Keep uploads, hurry and the copy fence independent.
const FRAME_MOVES: [(usize, u64); 2] = [(48, 8 << 20), (64, 16 << 20)];
const REBOUND: Duration = Duration::from_secs(5);
const CALM: Duration = Duration::from_secs(10);
const URGENT: i64 = 512 << 20;
const RELEASE_STEP: u64 = 64 << 20;
const EARLY_RETIRE: usize = 64;
/// A heap that is not empty after so long is used again, and left alone for a while.
const STUBBORN: Duration = Duration::from_secs(3);
const REST: Duration = Duration::from_secs(20);
/// The card is short of memory when Windows lets us have less than so much more.
const SHORT: u64 = 768 << 20;
/// Textures beside the card come back when there is room for them and so much more.
const COMFORT: i64 = 512 << 20;
/// Rows are laid out in buffers of so many bytes, of which there are so many while the card is busy with some.
const CHUNK: u64 = 16 << 20;
const CHUNKS: usize = 16;
/// Buffers for rows that nobody has used for a while go, but for these.
const CHUNKS_KEPT: usize = 2;
/// More than those stay for so long after they were last wanted. (While one plays something is always loaded: a pause would never come.)
const CHUNK_RESTS: Duration = Duration::from_secs(30);
/// Bytes of rows the card gets in one go.
const AT_ONCE: u64 = 64 << 20;
/// Bytes of rows the card gets in one frame for textures that are shown already and become finer: what Classic lets go (`PACE_BUDGET_MB` in
/// `larp_gpu::mips`). However many of them the engine asks for in a frame (`max_tex_upgrades_per_frame`), they do not all come in one.
const FINER_A_FRAME: u64 = 48 << 20;
/// When none begins for so long, as while the game loads, the next frame is taken to have begun.
const FRAME_MOST: Duration = Duration::from_millis(250);
/// Where the card wants a level's rows to begin.
const PLACEMENT: u64 = D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT as u64;
const PITCH: u32 = D3D12_TEXTURE_DATA_PITCH_ALIGNMENT;

// Cuba Libre v4.6. Cache the upload geometry only. No source pixels, mip offsets,
// mapped pointers, queue state or GPU handles outlive a read. Each worker keeps at
// most eight plans of sixteen levels each. Collisions just replace one plan.
const PLAN_LEVELS: usize = 16;
const PLAN_SLOTS: usize = 8;
thread_local! {
    static ROW_PLANS: std::cell::RefCell<[RowPlan; PLAN_SLOTS]> = std::cell::RefCell::new(Default::default());
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RowKey {
    desc: larp_formats::texture::Desc,
    format: DXGI_FORMAT,
    first: u32,
    count: u32,
}

impl RowKey {
    fn new(read: &Read<'_>, pieces: &[(u32, u32)], format: DXGI_FORMAT) -> Option<Self> {
        let l = read.image;
        let first = pieces.first()?.0;
        if read.shift != 0 || l.thick || l.slices != 1 || l.desc.depth != 1
            || l.desc.dimension != larp_formats::texture::Dimension::Tex2d || pieces.len() > PLAN_LEVELS
            || first.checked_add(pieces.len() as u32)? > l.desc.mips
            || !pieces.iter().enumerate().all(|(i, &p)| p == (first + i as u32, 0))
        {
            return None;
        }
        Some(Self { desc: l.desc, format, first, count: pieces.len() as u32 })
    }

    fn slot(&self) -> usize {
        let shape = self.desc.width.trailing_zeros() ^ self.desc.height.trailing_zeros().rotate_left(1);
        (shape ^ self.first ^ self.count ^ self.format.0 as u32) as usize % PLAN_SLOTS
    }
}

#[derive(Default)]
struct RowPlan {
    key: Option<RowKey>,
    rows: Vec<(u64, Rows)>,
    bytes: u64,
}

impl RowPlan {
    fn prepare(&mut self, key: RowKey, layout: &Layout) -> bool {
        // Desc includes the block size, element bytes and mip count. Check
        // actual element dimensions too, including odd or clipped levels.
        let first = key.first as usize;
        if self.key == Some(key) && self.rows.iter().enumerate().all(|(i, (_, r))| {
            let m = &layout.mips[first + i];
            r.row == m.width * key.desc.element_bytes && r.rows == m.height && r.depth == m.depth.max(1)
        }) {
            return true;
        }
        self.key = None;
        self.bytes = 0;
        self.rows.clear();
        self.rows.reserve_exact(PLAN_LEVELS);
        for level in key.first..key.first + key.count {
            self.rows.push(next_rows(layout, level, &mut self.bytes));
        }
        self.key = Some(key);
        false
    }
}

fn next_rows(layout: &Layout, level: u32, bytes: &mut u64) -> (u64, Rows) {
    let r = Rows::of(layout, level, PITCH);
    let at = bytes.next_multiple_of(PLACEMENT);
    *bytes = at + r.bytes();
    (at, r)
}

/// How long the worker sleeps when there is nothing to do, and how often it tidies up.
const NAP: Duration = Duration::from_millis(100);
const TIDY: Duration = Duration::from_millis(250);

// One optional tidy pass per size, at most once in three periods. A real
// upload just regrew that size after compaction. During the next burst, let
// the uploader use a partially occupied source before copying it elsewhere.
// Always compact cheap sources and large pools of stranded free space.
fn v28_defer(now: Instant, grew: Option<Instant>, last: Option<Instant>, used: u64, heap: u64, free: u64, all: u64) -> bool {
    defer_window(TIDY * 3, now, grew, last, used, heap, free, all)
}

fn defer_window(window: Duration, now: Instant, grew: Option<Instant>, last: Option<Instant>, used: u64, heap: u64, free: u64, all: u64) -> bool {
    grew.is_some_and(|t| now.saturating_duration_since(t) < window)
        && last.is_none_or(|t| now.saturating_duration_since(t) >= window)
        && used >= heap / 4 && free <= (all / 8).max(3 * heap)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// Reuse only the device's answer to the allocation query. Each texture still
// gets a fresh placement and resource. Compare the entire descriptor on hits,
// even the fields that are constant in Tex::new. No driver call under a lock.
const SIZE_LIMIT: usize = 2048;
type SizeKey = (i32, u64, u32, u16, u16, i32, bool);

#[derive(Default)]
struct Sizes {
    entries: RwLock<Map<SizeKey, (D3D12_RESOURCE_DESC1, usize, u64)>>,
    hits: AtomicU64,
}

impl Sizes {
    fn query(
        &self,
        d: D3D12_RESOURCE_DESC1,
        try_small: bool,
        ask: impl Fn(&D3D12_RESOURCE_DESC1) -> D3D12_RESOURCE_ALLOCATION_INFO,
    ) -> (usize, u64, D3D12_RESOURCE_DESC1) {
        let key = (d.Dimension.0, d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format.0, try_small);
        if let Ok(entries) = self.entries.try_read()
            && let Some(&(original, kind, bytes)) = entries.get(&key)
            && original == d
        {
            self.hits.fetch_add(1, Relaxed);
            return (kind, bytes, D3D12_RESOURCE_DESC1 { Alignment: if kind == 0 { STEP[0] } else { 0 }, ..d });
        }

        let small = D3D12_RESOURCE_DESC1 { Alignment: STEP[0], ..d };
        let regular = D3D12_RESOURCE_DESC1 { Alignment: 0, ..d };
        let (kind, bytes, desc) = match try_small.then(|| ask(&small)) {
            Some(info) if info.Alignment == STEP[0] && info.SizeInBytes < HEAP[0] => (0, info.SizeInBytes, small),
            _ => (1, ask(&regular).SizeInBytes, regular),
        };
        if bytes != u64::MAX
            && bytes != 0
            && let Ok(mut entries) = self.entries.try_write()
            && entries.len() < SIZE_LIMIT
        {
            entries.insert(key, (d, kind, bytes));
        }
        (kind, bytes, desc)
    }
}

/// What nobody has of a heap, in stretches that do not touch.
#[derive(Default)]
struct Stretches {
    free: BTreeMap<u64, u64>,
    longest: u64,
}

impl Stretches {
    fn of(bytes: u64) -> Stretches {
        Stretches { free: BTreeMap::from([(0, bytes)]), longest: bytes }
    }

    /// The shortest one that is long enough, or its beginning.
    fn take(&mut self, bytes: u64) -> Option<u64> {
        if self.longest < bytes {
            return None;
        }
        let (&at, &len) = self.free.iter().filter(|(_, len)| **len >= bytes).min_by_key(|(at, len)| (**len, **at))?;
        self.free.remove(&at);
        if len > bytes {
            self.free.insert(at + bytes, len - bytes);
        }
        if len == self.longest {
            self.longest = self.free.values().copied().max().unwrap_or(0);
        }
        Some(at)
    }

    fn give(&mut self, at: u64, bytes: u64) {
        let (mut at, mut len) = (at, bytes);
        if let Some((&before, &its)) = self.free.range(..at).next_back()
            && before + its == at
        {
            self.free.remove(&before);
            (at, len) = (before, its + len);
        }
        if let Some(its) = self.free.remove(&(at + len)) {
            len += its;
        }
        self.free.insert(at, len);
        self.longest = self.longest.max(len);
    }
}

/// Whether a heap of `heap` bytes is to become empty for want of room: one on the card (`Some(false)`), or one beside it, for there is room again
/// (`Some(true)`). `left`: see [`Card::left`].
fn turns(wanted: bool, left: i64, heap: u64) -> Option<bool> {
    if left == i64::MAX {
        None
    } else if left >= COMFORT + heap as i64 {
        Some(true)
    } else {
        (wanted && left < 0).then_some(false)
    }
}

#[derive(Default)]
struct Heaps {
    all: [Vec<Option<Heap>>; 2],
    compacted: [Option<Instant>; 2],
    rebounded: [Option<Instant>; 2],
    // A real upload regrew this class twice in one REBOUND interval.
    repeated: [bool; 2],
    deferred: [Option<Instant>; 2],
    idle_released: [Option<Instant>; 2],
}

impl std::ops::Deref for Heaps {
    type Target = [Vec<Option<Heap>>; 2];
    fn deref(&self) -> &Self::Target { &self.all }
}

impl std::ops::DerefMut for Heaps {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.all }
}

impl Heaps {
    fn grew(&mut self, kind: usize, now: Instant) -> bool {
        let back = self.compacted[kind].take().is_some_and(|t| now.saturating_duration_since(t) < REBOUND);
        if back {
            self.repeated[kind] = self.rebounded[kind].is_some_and(|t| now.saturating_duration_since(t) < REBOUND);
            self.rebounded[kind] = Some(now);
        }
        back
    }

    fn calm(&self, kind: usize, now: Instant) -> bool {
        self.rebounded[kind].is_some_and(|t| now.saturating_duration_since(t) < CALM)
    }
}

struct Heap {
    heap: ID3D12Heap,
    ready: u64,
    // Reclaimed from a closing heap or retained during moderate pressure.
    // Exclusively for real uploads, never a compaction destination.
    spare: bool,
    bytes: u64,
    used: u64,
    stretches: Stretches,
    /// What lies in it, by where it begins.
    of: BTreeMap<u64, Weak<Tex>>,
    /// Nobody has anything of it since then.
    empty: Option<Instant>,
    /// It is to become empty, since then: nothing new goes into it.
    closing: Option<Instant>,
    /// Local OnlyFree compaction, before the worker starts the first copy.
    pending: bool,
    /// That came to nothing, then.
    rests: Option<Instant>,
    /// It is ordinary memory, which the card reads over the bus ([`limit`]).
    beside: bool,
}

/// Tequila v0.8.1 OnlyFree, adapted to the Private DXGI pressure signal.
/// System-memory migrations must retain their normal placement and allocation policy.
#[derive(Clone, Copy)]
enum Relocate {
    Normal,
    OnlyFree { heap: usize, at: u64 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Allocation {
    Upload,
    Move,
    OnlyFree,
}

fn v31_refit() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::dlss_inputs::says("CUBA_V31_REFIT"))
}

fn v36_small_refit() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::dlss_inputs::says("CUBA_V36_SMALL_REFIT"))
}

fn v31_defer(kind: usize, short: bool, persistent: bool, used: u64, free: u64, all: u64) -> bool {
    kind == 1 && short && persistent && free < all / 8 && used >= HEAP[1] / 3
}

fn v31_cool() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::dlss_inputs::says("CUBA_V31_COOL"))
}

fn pack_holes() -> bool {
    static PACK: OnceLock<bool> = OnceLock::new();
    *PACK.get_or_init(|| super::dlss_inputs::says("TEQUILA_R14_HEAPS"))
}

fn preflight_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| super::dlss_inputs::says("TEQUILA_R20_PREFLIGHT"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hole {
    First,
    Exact,
    Tighter,
    InnerExact,
    PressureFit,
    HiddenExact,
    DemotedExact,
}

// A large window can hide an exact fit in the same heap. Charge the full
// candidate before inspecting it, so all extra checks together are bounded.
fn hidden_exact(spans: &Stretches, bytes: u64, left: &mut usize) -> bool {
    let count = spans.free.len();
    if count < 2 || count > *left { return false; }
    *left -= count;
    spans.free.values().any(|&size| size == bytes)
}

// The previous packing tiers start at 256 KiB. Smaller uploads can split
// the only large span, forcing a new heap for the very next texture. Try
// only an exact, already resident hole in the next eight heap slots. The
// caller holds the ordinary heap lock through Stretches::take.
fn v43_tiny_fit(group: &[Option<Heap>], first: usize, bytes: u64, completed: u64) -> Option<usize> {
    let start = &group.get(first)?.as_ref()?.stretches;
    if start.longest < bytes + (1 << 20) || start.free.len() > 8
        || start.free.values().any(|&n| n >= bytes && n < bytes + (1 << 20))
    {
        return None;
    }
    let mut budget = 16;
    for (i, slot) in group.iter().enumerate().skip(first + 1).take(8) {
        let Some(h) = slot else { continue };
        if h.beside || h.closing.is_some() || h.pending || h.spare || h.used == 0
            || (h.bytes != HEAP[1] && h.bytes != PRESSURE_HEAP)
            || h.ready > completed || h.ready == u64::MAX || h.stretches.longest < bytes { continue; }
        if h.stretches.longest == bytes || hidden_exact(&h.stretches, bytes, &mut budget) {
            return Some(i);
        }
    }
    None
}

// On sustained demotion, give a small upload one last chance to avoid
// breaking a large span. The v4.3 exact fit always takes precedence. Only
// accept up to two 64 KiB steps of slack in an already occupied local heap.
// Check at most 24 cached maxima and 16 inner lengths under the same lock
// as take(). Neither a residency query nor any new retention is needed.
fn v45_tiny_fit(group: &[Option<Heap>], first: usize, bytes: u64, completed: u64, c: &Counts) -> Option<usize> {
    let start = &group.get(first)?.as_ref()?.stretches;
    if start.longest < bytes + (1 << 20) || start.free.len() > 8
        || start.free.values().any(|&n| n >= bytes && n < bytes + (1 << 20))
    {
        return None;
    }
    c.v45_probes.fetch_add(1, Relaxed);
    let mut left = 16;
    let mut best = bytes + 2 * STEP[1];
    let mut choice = None;
    for (i, slot) in group.iter().enumerate().skip(first + 1).take(24) {
        let Some(h) = slot else { continue };
        if h.beside || h.closing.is_some() || h.pending || h.spare || h.used < h.bytes / 4
            || (h.bytes != HEAP[1] && h.bytes != PRESSURE_HEAP)
            || h.ready > completed || h.ready == u64::MAX || h.stretches.longest < bytes { continue; }
        let spans = &h.stretches;
        // take() uses the shortest adequate gap, so the maximum alone
        // suffices when it fits. Skip expensive, fragmented alternatives.
        let mut fit = spans.longest;
        if fit > best && spans.free.len() > 1 && spans.free.len() <= left {
            left -= spans.free.len();
            for &n in spans.free.values() {
                if n >= bytes { fit = fit.min(n); }
            }
        }
        if fit == bytes { return Some(i); }
        if fit <= best {
            choice = Some(i);
            best = fit - 1;
        }
    }
    choice
}

// HF4: an upload burst can consume the last continuous stretch just before
// a multi-MiB texture arrives. Only improve a remaining first-fit choice.
// The original placement and the alternative are inspected under the same
// heap lock as take(). Neither a queue poll nor a new allocation is needed.
fn hf4_fit(group: &[Option<Heap>], first: usize, bytes: u64, completed: u64, c: &Counts) -> Option<usize> {
    let source = group.get(first)?.as_ref()?;
    let spans = &source.stretches;
    const MIN_GAIN: u64 = 1 << 20;
    // take() consumes the shortest fitting gap, not necessarily longest.
    if source.bytes != HEAP[1] || source.beside || source.pending || source.closing.is_some()
        || source.spare || spans.longest < bytes + MIN_GAIN || spans.free.len() > 16 {
        return None;
    }
    let old = spans.free.values().copied().filter(|&n| n >= bytes).min()?;
    if old < bytes + MIN_GAIN { return None; }
    c.hf4_probes.fetch_add(1, Relaxed);
    // Only fill a gap at least 1 MiB smaller than the original, with at
    // most 1 MiB left over. A later heap is eligible only if already busy.
    let mut limit = (old - MIN_GAIN).min(bytes + MIN_GAIN);
    let mut choice = None;
    let mut left = 24;
    for (n, slot) in group.iter().enumerate().skip(first + 1).take(48) {
        let Some(h) = slot else { continue };
        if h.beside || h.closing.is_some() || h.pending || h.spare || h.empty.is_some()
            || h.used < h.bytes / 2 || (h.bytes != HEAP[1] && h.bytes != PRESSURE_HEAP)
            || h.ready > completed || h.ready == u64::MAX || h.stretches.longest < bytes {
            continue;
        }
        let mut fit = h.stretches.longest;
        let gaps = &h.stretches.free;
        if fit > limit && gaps.len() > 1 && gaps.len() <= left {
            left -= gaps.len();
            for &len in gaps.values() {
                if len >= bytes { fit = fit.min(len); }
            }
        }
        if fit <= limit {
            if fit == bytes { return Some(n); }
            choice = Some(n);
            limit = fit - 1;
        }
    }
    choice
}

#[cfg(test)]
fn open_heap(heaps: &[Option<Heap>], beside: bool, bytes: u64, pack: bool, upload: bool, adaptive: bool) -> Option<(usize, Hole)> {
    find_heap(heaps, beside, bytes, pack, upload, adaptive, false, None)
}

/// The longest span alone can hide a perfect fit beside a larger gap.
/// Inspect at most sixteen additional spans across the same eight slots,
/// only for Adaptive local uploads. No allocation, DXGI call or copy.
/// Compaction still follows the exact placement rule simulated by Preview.
fn find_heap(
    heaps: &[Option<Heap>], beside: bool, bytes: u64, pack: bool, upload: bool, adaptive: bool,
    pressure: bool, gaps: Option<(&Counts, u64, bool)>,
) -> Option<(usize, Hole)> {
    let first = heaps.iter().position(|h| h.as_ref().is_some_and(|h| {
        h.beside == beside && h.closing.is_none() && (!h.spare || upload) && h.stretches.longest >= bytes
    }))?;
    let mut choice = (first, Hole::First);
    if !pack || beside {
        return Some(choice);
    }
    let holes = &heaps[first].as_ref()?.stretches;
    // Stretches::take already uses the smallest adequate span in the chosen
    // heap. A neighbour must improve on that span, not just its maximum.
    if holes.longest == bytes || holes.free.len() > 8 {
        return Some(choice);
    }
    let mut best = holes.longest;
    for &len in holes.free.values() {
        if len == bytes { return Some(choice); }
        if len > bytes { best = best.min(len); }
    }
    let mut inspect = 16;
    for (n, h) in heaps.iter().enumerate().skip(first + 1).take(8) {
        let Some(h) = h else { continue };
        if h.beside || h.closing.is_some() || h.used == 0 || h.spare { continue; }
        let span = h.stretches.longest;
        if span == bytes { return Some((n, Hole::Exact)); }
        if adaptive && upload && span > bytes {
            let gaps = &h.stretches.free;
            let mut fit = span;
            if gaps.len() > 1 && gaps.len() <= inspect {
                inspect -= gaps.len();
                for &len in gaps.values() {
                    if len == bytes { return Some((n, Hole::InnerExact)); }
                    if len > bytes { fit = fit.min(len); }
                }
            }
            if fit < best {
                best = fit;
                choice = (n, Hole::Tighter);
            }
        }
    }
    // With a fresh packing signal protect the next large upload. A normal
    // local heap has 32 MiB. Look no further than another sixteen slots,
    // normally using just their cached largest spans. Only leave the current heap
    // for a provably better fit. Avoid fragmenting a cold or closing heap.
    if pressure && upload && adaptive && best >= bytes + (1 << 20) && heaps.len() > first + 9 {
        let current = &heaps[choice.0].as_ref()?.stretches.free;
        if current.len() > 16 { return Some(choice); }
        // The ordinary scan can run out of its inner-span budget.
        // Verify the exact span take() would consume in this heap.
        best = current.values().copied().filter(|&n| n >= bytes).min()?;
        if best < bytes + (1 << 20) { return Some(choice); }
        let limit = best - (1 << 20);
        // Under sustained demotion inspect at most 16 more span lengths
        // inside these same slots. The normal best-fit placement still owns
        // the allocation. No fence poll or copy, no change to migration.
        let mut extra = 16;
        if let Some((counts, _, _)) = gaps { counts.v40_gap_probes.fetch_add(1, Relaxed); }
        for (n, h) in heaps.iter().enumerate().skip(first + 9).take(16) {
            let Some(h) = h else { continue };
            if h.beside || h.closing.is_some() || h.pending || h.used == 0 || h.spare || h.bytes != HEAP[1] { continue; }
            let span = h.stretches.longest;
            if span >= bytes && span <= limit && span < best {
                choice = (n, Hole::PressureFit);
                best = span;
                if span == bytes { break; }
            } else if span > limit && best >= bytes + (1 << 20) && h.used >= HEAP[1] / 4
                && let Some((_, completed, _)) = gaps
                && h.ready != u64::MAX && h.ready <= completed
                && hidden_exact(&h.stretches, bytes, &mut extra)
            {
                return Some((n, Hole::HiddenExact));
            }
        }
        // Preserve the first large span only if all previous tiers chose it.
        // Look at most 16 slots further for an exact, completed local fit.
        // At most eight inner lengths total. No new fences or heap retention.
        if choice.0 == first && heaps.len() > first + 25
            && let Some((counts, completed, true)) = gaps
        {
            counts.v45_gap_probes.fetch_add(1, Relaxed);
            let mut left = 8;
            for (n, h) in heaps.iter().enumerate().skip(first + 25).take(16) {
                let Some(h) = h else { continue };
                if h.beside || h.closing.is_some() || h.pending || h.spare || h.used < h.bytes / 4
                    || (h.bytes != HEAP[1] && h.bytes != PRESSURE_HEAP)
                    || h.ready > completed || h.ready == u64::MAX || h.stretches.longest < bytes
                { continue; }
                if h.stretches.longest == bytes || hidden_exact(&h.stretches, bytes, &mut left) {
                    return Some((n, Hole::DemotedExact));
                }
            }
        }
    }
    Some(choice)
}

// R20, after Tequila #275 and VODKA Continued #634. Under the existing heap
// lock, preview at most three sources per kind per tidy (250 ms). Plain stack
// data only. No driver calls, texture locks, upgrades of Weak, or tree clones.
const CHECK_HEAPS: usize = 256;
const CHECK_SPANS: usize = 512;
const CHECK_SOURCES: usize = 3;
const CHECK_WORK: usize = 16_384;

struct Preview {
    holes: [u64; CHECK_SPANS],
    ends: [usize; CHECK_HEAPS + 1],
    busy: [bool; CHECK_HEAPS],
}

impl Preview {
    fn new() -> Self {
        Self { holes: [0; CHECK_SPANS], ends: [0; CHECK_HEAPS + 1], busy: [false; CHECK_HEAPS] }
    }

    // Keep original heap indices, including gaps: open_heap looks ahead eight slots.
    fn append(&mut self, i: usize, step: u64, open: Option<(&Stretches, bool)>) -> Option<()> {
        let mut end = self.ends[i];
        if let Some((holes, busy)) = open {
            if holes.free.len() > CHECK_SPANS - end { return None; }
            self.busy[i] = busy;
            for (&at, &len) in &holes.free {
                if at % step != 0 || len % step != 0 { return None; }
                self.holes[end] = len;
                end += 1;
            }
        }
        self.ends[i + 1] = end;
        Some(())
    }

    // Mirror open_heap + Stretches::take. Every span starts on a STEP boundary.
    // Taking an aligned prefix preserves that invariant and the order of holes.
    fn place(&mut self, heaps: usize, bytes: u64, pack: bool) -> bool {
        for i in 0..heaps {
            let range = self.ends[i]..self.ends[i + 1];
            let Some(mut slot) = range.clone().filter(|&j| self.holes[j] >= bytes).min_by_key(|&j| self.holes[j]) else { continue };
            let mut dest = i;
            if pack && self.holes[slot] != bytes && self.holes[range].iter().filter(|&&v| v != 0).count() <= 8 {
                for other in i + 1..heaps.min(i + 9) {
                    if !self.busy[other] { continue; }
                    let r = self.ends[other]..self.ends[other + 1];
                    if self.holes[r.clone()].iter().copied().max() == Some(bytes) {
                        slot = r.into_iter().find(|&j| self.holes[j] == bytes).unwrap();
                        dest = other;
                        break;
                    }
                }
            }
            self.holes[slot] -= bytes;
            self.busy[dest] = true;
            return true;
        }
        false
    }
}

/// None means the preview is too expensive or inconclusive. Keep R19's
/// OnlyFree path, including its rollback for uploads that race the worker.
fn preflight(heaps: &[Option<Heap>], source: usize, step: u64, pack: bool) -> Option<bool> {
    let h = heaps.get(source)?.as_ref()?;
    if heaps.len() > CHECK_HEAPS || h.of.len() > 128 { return None; }
    let mut p = Preview::new();
    for (i, dst) in heaps.iter().enumerate() {
        let open = dst.as_ref().filter(|d| i != source && !d.beside && !d.spare && d.closing.is_none());
        p.append(i, step, open.map(|d| (&d.stretches, d.used != 0)))?;
    }
    if (heaps.len() + p.ends[heaps.len()]) * h.of.len() > CHECK_WORK { return None; }

    // BTreeMap order is also the order in which the copy worker receives them.
    // Occupied ranges end at the next allocation, free span, or heap boundary.
    let mut starts = h.of.keys().copied().peekable();
    let mut total = 0;
    while let Some(at) = starts.next() {
        let next = starts.peek().copied().unwrap_or(h.bytes);
        let end = h.stretches.free.range(at..).next().map_or(next, |(&free, _)| next.min(free));
        let bytes = end.checked_sub(at)?;
        if bytes == 0 || at % step != 0 || bytes % step != 0 { return None; }
        total += bytes;
        if !p.place(heaps.len(), bytes, pack) { return Some(false); }
    }
    (total == h.used).then_some(true)
}

/// A stretch of a heap: of which kind and number, where, and how long.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    kind: usize,
    ready: u64,
    heap: usize,
    at: u64,
    bytes: u64,
}

impl Place {
    // Only the two immediately adjoining free stretches of this heap.
    fn with_holes(self, stretches: &Stretches) -> (u64, u64) {
        let holes = &stretches.free;
        let before = holes.range(..self.at).next_back().filter(|(at, n)| **at + **n == self.at).map_or(0, |(_, n)| *n);
        let after = holes.get(&(self.at + self.bytes)).copied().unwrap_or(0);
        (self.at - before, self.at + self.bytes + after)
    }
}

// A candidate spans one dropped placement plus only its already-free
// neighbours. The endpoints overlap when two placements share a free hole.
// No resource pointers or ownership escape the two existing locks.
#[derive(Clone, Copy, Default)]
struct RetiredSpan { heap: usize, begin: u64, end: u64, index: usize }

fn v32_run(spans: &mut [RetiredSpan], need: u64) -> Option<(usize, usize)> {
    spans.sort_unstable_by_key(|s| (s.heap, s.begin));
    let mut best = None;
    for (i, start) in spans.iter().enumerate() {
        let mut end = start.end;
        for (j, next) in spans.iter().enumerate().skip(i + 1).take(3) {
            if next.heap != start.heap || next.begin > end { break; }
            end = end.max(next.end);
            let width = end - start.begin;
            if width >= need {
                // Prefer fewer releases, then the narrowest sufficient span.
                let score = (j - i + 1, width, i);
                if best.is_none_or(|old| score < old) { best = Some(score); }
                break;
            }
        }
    }
    best.map(|(count, _, first)| (first, count))
}

/// Where a texture lies. Its memory goes back when the last who holds this lets go: whoever shows the resource, or has it in a list, does.
pub(super) struct Made {
    card: Arc<Card>,
    pub(super) resource: ID3D12Resource,
    place: Place,
}

impl Drop for Made {
    fn drop(&mut self) {
        // (Letting go of many takes a while: the worker does, the resource first.)
        lock(&self.card.graves).push((self.resource.clone(), self.place));
    }
}

// An idle mip just detached by Store::trim can still have outstanding
// views or lists. Keep only a weak observation for the next trim pass.
// The placement stays charged and follows the original retirement path.
pub(super) struct PendingMip {
    held: Weak<Made>,
    place: Place,
    since: Instant,
}

enum Stand {
    New,
    There(Arc<Made>),
    /// The card would not.
    Failed,
}

/// A texture of the files' on the card, with the levels from one on.
pub(super) struct Tex {
    me: Weak<Tex>,
    card: Arc<Card>,
    desc: D3D12_RESOURCE_DESC1,
    casts: Vec<DXGI_FORMAT>,
    /// Bytes of its finest level.
    finest: u64,
    /// The file's level that is its first one, the first of the file's that is filled, and how many it has.
    pub(super) base: u32,
    pub(super) held: u32,
    pub(super) levels: u32,
    made: Mutex<Stand>,
    stream_pending: AtomicBool,
    stream_failed: AtomicBool,
    /// Handles that have shown it. (Some do not any more.)
    pub(super) by: Mutex<Vec<u64>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TailMiss { Failed, Layout, Busy, NotPlaced, UnknownSize, WouldPinMore }

impl Tex {
    /// For the levels of `key` from `first` on. The card is asked for it when somebody needs it.
    pub(super) fn new(card: &Arc<Card>, key: &Key, layout: &Layout, first: u32) -> Arc<Tex> {
        let l = &layout.desc;
        let held = first.min(l.mips - 1);
        let top = |n: u32| (n >> held).max(1);
        // (Some cards want whole blocks in the first level.)
        let broken = l.block > 1 && (!top(l.width).is_multiple_of(l.block) || !top(l.height).is_multiple_of(l.block));
        let base = if broken && !card.broken_blocks { 0 } else { held };
        let format = pc_format(key[8]);
        let casts = if typeless(format) { Vec::new() } else { members(format).filter(|&m| m != format).map(|m| DXGI_FORMAT(m as i32)).collect() };
        let depth = if tiles::volume(layout) { (l.depth >> base).max(1) } else { l.depth.max(1) };
        let desc = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION(key[0] as i32),
            Width: u64::from((l.width >> base).max(1)),
            Height: (l.height >> base).max(1),
            DepthOrArraySize: depth as u16,
            MipLevels: (l.mips - base) as u16,
            Format: DXGI_FORMAT(format as i32),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            ..Default::default()
        };
        let finest = Rows::of(layout, base, 1).bytes();
        Arc::new_cyclic(|me| Tex {
            me: me.clone(),
            card: card.clone(),
            desc,
            casts,
            finest,
            base,
            held,
            levels: l.mips - base,
            made: Mutex::new(Stand::New),
            stream_pending: AtomicBool::new(false),
            stream_failed: AtomicBool::new(false),
            by: Mutex::default(),
        })
    }

    /// Where it lies now; it is made if it was not. `None`: the card would not.
    pub(super) fn there(&self) -> Option<Arc<Made>> {
        if self.stream_pending.load(Relaxed) { return None; }
        let made = self.for_copy()?;
        // Files::publish normally runs only after the upload fence. This
        // additional check also covers failed recording and readbacks.
        self.card.resident(made.place.ready).then_some(made)
    }

    pub(super) fn upload_failed(&self) -> bool { self.stream_failed.load(Relaxed) }
    fn fail_upload(&self) { self.stream_failed.store(true, Relaxed); }

    /// Recording a copy can overlap residency. Only the files' queue may
    /// access this resource before its residency fence has completed.
    fn for_copy(&self) -> Option<Arc<Made>> {
        if self.upload_failed() { return None; }
        let mut made = lock(&self.made);
        if let Stand::New = *made {
            *made = self.make(Allocation::Upload).map_or(Stand::Failed, Stand::There);
        }
        if let Stand::There(m) = &*made { Some(m.clone()) } else { None }
    }

    /// Bytes of its memory (0 while it has none).
    pub(super) fn bytes(&self) -> u64 {
        if let Stand::There(m) = &*lock(&self.made) { m.place.bytes } else { 0 }
    }

    pub(super) fn retiring(self: &Arc<Self>, since: Instant) -> Option<PendingMip> {
        // The retiring vector is the sole remaining Tex owner. Shared
        // names, pending uploads and unplaced tails get no credit.
        if Arc::strong_count(self) != 1 || self.stream_pending.load(Relaxed) || self.upload_failed() { return None; }
        let made = self.made.try_lock().ok()?;
        let Stand::There(m) = &*made else { return None };
        (Arc::strong_count(m) > 1).then(|| PendingMip { held: Arc::downgrade(m), place: m.place, since })
    }

    /// A published 2D resource can also back its exact one-level-shorter SRV.
    /// Never pin a larger allocation than a separate upload would use, even
    /// after the original handle goes away. No allocation, GPU wait or driver
    /// query under the books lock. An unknown size takes the normal path.
    pub(super) fn tail_footprint(&self, wanted: &Tex) -> Result<u64, TailMiss> {
        // Failed jobs can still be signalled. Never use them as a source.
        if self.card.counts.failed.load(Relaxed) != 0 { return Err(TailMiss::Failed); }
        let d = wanted.desc;
        if self.held.checked_add(1) != Some(wanted.held) || d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || d.DepthOrArraySize != 1 || !Arc::ptr_eq(&self.card, &wanted.card)
            || self.desc.Dimension != d.Dimension || self.desc.DepthOrArraySize != 1 || self.desc.Format != d.Format
        {
            return Err(TailMiss::Layout);
        }
        // Some block-compressed dimensions force the resource to begin at
        // mip 0 for BOTH requests. Equal physical descriptors imply equal
        // allocation cost. The logical first mip still belongs to the view.
        let identical = self.base == wanted.base && self.levels == wanted.levels && self.desc == d;
        if !identical && (self.base != self.held || wanted.base != wanted.held
            || self.levels != wanted.levels + 1 || (self.desc.Width >> 1).max(1) != d.Width
            || (self.desc.Height >> 1).max(1) != d.Height)
        {
            return Err(TailMiss::Layout);
        }
        let bytes = match &*self.made.try_lock().map_err(|_| TailMiss::Busy)? {
            Stand::There(m) => m.place.bytes,
            _ => return Err(TailMiss::NotPlaced),
        };
        if identical || bytes == STEP[0] { return Ok(bytes); }
        let key = (d.Dimension.0, d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format.0, wanted.finest <= STEP[1]);
        let entries = self.card.sizes.entries.try_read().map_err(|_| TailMiss::Busy)?;
        let &(original, _, size) = entries.get(&key).ok_or(TailMiss::UnknownSize)?;
        if original != d { return Err(TailMiss::Layout); }
        if bytes > size { return Err(TailMiss::WouldPinMore); }
        Ok(bytes)
    }

    fn make(&self, request: Allocation) -> Option<Arc<Made>> {
        let began = Instant::now();
        let made = self.placed(request).map_err(|why| self.card.failed(&format!("a texture of a file's: {why}"))).ok().flatten();
        let c = &self.card.counts;
        c.making.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Making, began.elapsed());
        if let Some(m) = &made {
            c.made.fetch_add(1, Relaxed);
            c.alive.fetch_add(1, Relaxed);
            c.alive_bytes.fetch_add(m.place.bytes, Relaxed);
        }
        made.map(Arc::new)
    }

    fn placed(&self, request: Allocation) -> Result<Option<Made>, String> {
        let device = &self.card.device;
        let (kind, bytes, desc) = self.card.sizes.query(self.desc, self.finest <= STEP[1], |desc| {
            // SAFETY: one live description for the duration of the query.
            unsafe { device.GetResourceAllocationInfo2(0, 1, desc, None) }
        });
        if bytes == u64::MAX {
            return Err(format!("{:?}: no texture of a card's", self.desc));
        }
        let Some((heap, place)) = self.card.take(kind, bytes, &self.me, request)? else { return Ok(None) };
        let mut made: Option<ID3D12Resource> = None;
        let casts = (!self.casts.is_empty()).then_some(&self.casts[..]);
        // SAFETY: a stretch of a heap of ours that nobody else has; the description and the list live for the call.
        let created = unsafe { device.CreatePlacedResource2(&heap, place.at, &desc, D3D12_BARRIER_LAYOUT_COMMON, None, casts, &mut made) };
        match (created, made) {
            (Ok(()), Some(resource)) => Ok(Some(Made { card: self.card.clone(), resource, place })),
            (created, _) => {
                self.card.give(place);
                Err(format!("{:?}: {created:?}", self.desc))
            }
        }
    }

    /// The number the card has for a level (the file's) of a slice.
    fn part(&self, level: u32, slice: u32) -> Option<u32> {
        let own = level.checked_sub(self.base).filter(|&l| l < self.levels)?;
        let slices = if self.desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(self.desc.DepthOrArraySize) };
        (slice < slices).then_some(own + slice * self.levels)
    }

    /// A view's words (`None`: of all there is) with the levels as this texture has them. `None`: the card has no such view of it.
    pub(super) fn view(&self, words: Option<&[u32; 10]>) -> Option<[u32; 10]> {
        self.view_from(words, self.held)
    }

    pub(super) fn view_from(&self, words: Option<&[u32; 10]>, first_available: u32) -> Option<[u32; 10]> {
        let (dimension, depth) = (self.desc.Dimension, u32::from(self.desc.DepthOrArraySize));
        let volume = dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        let own = self.desc.Format.0 as u32;
        let mut w = words.copied().unwrap_or_else(|| {
            let mut w = [0u32; 10];
            (w[2], w[5]) = (D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, u32::MAX);
            w[1] = match dimension {
                D3D12_RESOURCE_DIMENSION_TEXTURE1D => 2,
                D3D12_RESOURCE_DIMENSION_TEXTURE3D => 8,
                _ => 4,
            };
            if depth > 1 && !volume {
                (w[1], w[7]) = (w[1] + 1, depth);
            }
            w
        });
        // (A view with other dimensions than the texture's takes the card down.)
        let clamp = match (dimension, w[1]) {
            (D3D12_RESOURCE_DIMENSION_TEXTURE1D, 2) | (D3D12_RESOURCE_DIMENSION_TEXTURE3D, 8) => 6,
            (D3D12_RESOURCE_DIMENSION_TEXTURE1D, 3) => 8,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 4) => 7,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 5) => 9,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 9) if depth >= 6 => 6,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 10) if depth >= 6 => 8,
            _ => return None,
        };
        let asked = match pc_format(w[0]) {
            0 => own,
            f => f,
        };
        w[0] = (!typeless(asked) && family(asked) == family(own)).then_some(asked)?;
        let (first, count) = (w[4], w[5]);
        let begin = first.max(self.held).max(first_available).saturating_sub(self.base).min(self.levels - 1);
        if count != u32::MAX {
            w[5] = first.saturating_add(count).saturating_sub(self.base).saturating_sub(begin).clamp(1, self.levels - begin);
        }
        w[4] = begin;
        w[clamp] = (f32::from_bits(w[clamp]) - self.base as f32).max(0.0).to_bits();
        decode::part(&w, false, self.levels, depth, volume)?;
        Some(w)
    }
}

/// A buffer rows are laid out in: ordinary memory the card can read.
struct Chunk {
    resource: ID3D12Resource,
    cpu: usize,
    bytes: u64,
    /// When rows were begun in it last.
    taken: Mutex<Instant>,
}

#[derive(Default)]
struct Room {
    /// (Whoever has rows in one holds it: one only this list holds is free.)
    all: Vec<Arc<Chunk>>,
    /// The one rows are laid out in just now, and how much of it is taken.
    now: Option<(Arc<Chunk>, u64)>,
    used: Option<Instant>,
}

/// Rows for some levels and slices of a texture, kept until the card has copied them.
pub(super) struct Upload {
    source: UploadSource,
    parts: Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
    bytes: u64,
}

enum UploadSource {
    Rows(Arc<Chunk>),
    Disk(Box<Mutex<Option<Supply>>>),
}

impl Upload {
    pub(super) fn from_cache(to: &Tex, layout: &Layout, levels: std::ops::Range<u32>, mut supply: Supply) -> Option<Self> {
        let parts: Option<Vec<_>> = levels.map(|level| Some((level, to.part(level, 0)?, Rows::of(layout, level, PITCH)))).collect();
        let bytes = supply.takes(parts?.into_iter())?;
        to.stream_pending.store(true, Relaxed);
        Some(Self { source: UploadSource::Disk(Box::new(Mutex::new(Some(supply)))), parts: Vec::new(), bytes })
    }
}

/// A texture to be filled, for a handle that shows it when it is.
pub(super) struct Job {
    pub(super) handle: u64,
    pub(super) into: Arc<Tex>,
    pub(super) uploads: Vec<Upload>,
    /// Levels it has in common with an older one: that, and the parts (its, ours).
    pub(super) kept: Option<(Arc<Tex>, Vec<(u32, u32)>)>,
    /// It goes before all that do not say so, in a list of its own. (Not for a handle that has others as well: those keep their order.)
    pub(super) ahead: bool,
    /// When its first bytes were there.
    pub(super) since: Instant,
}

struct Event(HANDLE);
// SAFETY: an event's handle, which any thread may use.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Event, String> {
        // SAFETY: a plain creation.
        unsafe { CreateEventW(None, false, false, None) }.map(Event).map_err(err("an event"))
    }
}

// Smaller placed allocation per old -> new mip copy job, summed per submitted
// flight until the worker retires it. Shared sources may count in several jobs.
// This measures pending copy pairs, not unique resident VRAM or post-fence views.
#[derive(Default)]
struct PendingPairs {
    live: AtomicU64,
    peak: AtomicU64,
    total: AtomicU64,
    completed: AtomicU64,
}

impl PendingPairs {
    fn submitted(&self, bytes: u64) {
        if bytes != 0 {
            let now = self.live.fetch_add(bytes, Relaxed) + bytes;
            self.peak.fetch_max(now, Relaxed);
            self.total.fetch_add(bytes, Relaxed);
        }
    }

    fn retired(&self, bytes: u64) {
        if bytes != 0 {
            self.live.fetch_sub(bytes, Relaxed);
            self.completed.fetch_add(bytes, Relaxed);
        }
    }
}

#[derive(Default)]
pub(super) struct Counts {
    pairs: PendingPairs,
    made: AtomicU64,
    /// Microseconds.
    making: AtomicU64,
    failed: AtomicU32,
    alive: AtomicU64,
    alive_bytes: AtomicU64,
    lists: AtomicU64,
    uploaded: AtomicU64,
    parts: AtomicU64,
    parts_kept: AtomicU64,
    /// Times somebody had to wait for room to lay rows out in.
    waits: AtomicU64,
    read_back: AtomicU64,
    /// Textures that moved, their bytes, and heaps that were to become empty: did, did not.
    moved: AtomicU64,
    moved_bytes: AtomicU64,
    emptied: AtomicU64,
    stubborn: AtomicU64,
    reopened: AtomicU64,
    exact_holes: AtomicU64,
    exact_bytes: AtomicU64,
    preflight_fit: AtomicU64,
    preflight_reject: AtomicU64,
    preflight_fallback: AtomicU64,
    preflight_alternate: AtomicU64,
    move_limited: AtomicU64,
    move_urgent: AtomicU64,
    rebounds: AtomicU64,
    calm_skips: AtomicU64,
    v22_rebound_skips: AtomicU64,
    v28_deferred: AtomicU64,
    v28_candidate_bytes: AtomicU64,
    v29_batches: AtomicU64,
    v29_partial: AtomicU64,
    v29_retired_bytes: AtomicU64,
    v44_partial: AtomicU64,
    v44_promoted: AtomicU64,
    v44_promoted_bytes: AtomicU64,
    v44_postponed_bytes: AtomicU64,
    v30_batches: AtomicU64,
    v30_partial: AtomicU64,
    v30_retired_bytes: AtomicU64,
    v31_scouts: AtomicU64,
    v31_returns: AtomicU64,
    v31_refits: AtomicU64,
    v31_fit_bytes: AtomicU64,
    v31_cooldowns: AtomicU64,
    v32_probes: AtomicU64,
    v32_slots: AtomicU64,
    v32_fits: AtomicU64,
    v32_fit_bytes: AtomicU64,
    v32_relief: AtomicU64,
    v32_relief_bytes: AtomicU64,
    v32_tex_sync: AtomicU64,
    v32_tex_async: AtomicU64,
    v32_tex_denied: AtomicU64,
    v32_tex_wait: AtomicU64,
    v32_other: AtomicU64,
    v32_regrown: AtomicU64,
    v41_checked: AtomicU64,
    v41_rejected: AtomicU64,
    v41_only_free: AtomicU64,
    v41_move_sync_calls: AtomicU64,
    v41_move_sync_us: AtomicU64,
    v41_move_max_us: AtomicU64,
    v42_candidates: AtomicU64,
    v42_created: AtomicU64,
    v42_failed: AtomicU64,
    v42_hits: AtomicU64,
    v42_payload: AtomicU64,
    v42_regrew: AtomicU64,
    v43_tiny_probes: AtomicU64,
    v43_tiny_fits: AtomicU64,
    v43_tiny_bytes: AtomicU64,
    v43_short_skips: AtomicU64,
    v43_small_retry: AtomicU64,
    v45_gap_probes: AtomicU64,
    v45_gap_fits: AtomicU64,
    v45_probes: AtomicU64,
    v45_fits: AtomicU64,
    v45_bytes: AtomicU64,
    hf4_probes: AtomicU64,
    hf4_fits: AtomicU64,
    hf4_burst_fits: AtomicU64,
    hf4_bytes: AtomicU64,
    v46_row_hits: AtomicU64,
    v46_row_misses: AtomicU64,
    v46_row_fallbacks: AtomicU64,
    v39_heap_defers: AtomicU64,
    v39_heap_sync_calls: AtomicU64,
    v39_heap_sync_us: AtomicU64,
    v39_heap_sync_max_us: AtomicU64,
    v391_extra_scans: AtomicU64,
    v391_extra_returns: AtomicU64,
    v391_extra_fits: AtomicU64,
    hf6_refits: AtomicU64,
    hf6_refit_bytes: AtomicU64,
    v40_gap_probes: AtomicU64,
    v40_gap_hits: AtomicU64,
    v40_gap_bytes: AtomicU64,
    v23_packed: AtomicU64,
    v23_reopened: AtomicU64,
    v23_only_free: AtomicU64,
    queue_busy: AtomicU64,
    heap_calls: AtomicU64,
    heap_us: AtomicU64,
    heap_max_us: AtomicU64,
    async_heaps: AtomicU64,
    async_fallbacks: AtomicU64,
    spare_saves: AtomicU64,
    spare_hits: AtomicU64,
    idle_releases: AtomicU64,
    idle_release_bytes: AtomicU64,
    recycled_heaps: AtomicU64,
    recycled_capacity: AtomicU64,
    early_retired_bytes: AtomicU64,
    pressure_fits: AtomicU64,
    v34_fits: AtomicU64,
    v34_upload_bytes: AtomicU64,
    v36_scouts: AtomicU64,
    v36_returns: AtomicU64,
    v36_refits: AtomicU64,
    v36_fit_bytes: AtomicU64,
    pressure_upload_bytes: AtomicU64,
    async_busy: AtomicU64,
    async_margin: AtomicU64,
    tighter_uploads: AtomicU64,
    pending_reused: AtomicU64,
    early_packs: AtomicU64,
    inner_exact: AtomicU64,
    small_packs: AtomicU64,
}

/// See the module.
static THE_FILES: OnceLock<Weak<Card>> = OnceLock::new();

/// The files' heaps with nothing in them go back to the card at once: memory was refused to somebody.
pub(super) fn empties() {
    if let Some(card) = THE_FILES.get().and_then(Weak::upgrade) {
        card.empties();
    }
}

// Prefer a missing occupancy sample to queuing behind an upload.
pub(super) fn trace(line: &mut String) {
    use std::fmt::Write;
    let Some(card) = THE_FILES.get().and_then(Weak::upgrade) else { return };
    let c = &card.counts;
    let n = |a: &AtomicU64| a.load(Relaxed);
    let _ = write!(line, " tex_kib={} sum_uploaded_kib={} sum_moved_kib={} sum_heap_calls={} sum_fit={} sum_waits={} sum_rebounds={} sum_recycled={} sum_queue_busy={}",
        n(&c.alive_bytes) >> 10, n(&c.uploaded) >> 10, n(&c.moved_bytes) >> 10, n(&c.heap_calls),
        n(&c.pressure_fits), n(&c.waits), n(&c.rebounds), n(&c.recycled_heaps), n(&c.queue_busy));
    // Move is a subset of v39 sync, including mandatory migrations. These
    // are measured driver calls, not estimates of GPU time or savings.
    let _ = write!(line, " v41_local_moves={} sum_v41_candidates={} sum_v41_no_fit={} sum_v41_only_free={} sum_v41_move_sync_calls={} sum_v41_move_sync_us={} v41_move_max_us={}",
        u8::from(card.local_moves), n(&c.v41_checked), n(&c.v41_rejected), n(&c.v41_only_free),
        n(&c.v41_move_sync_calls), n(&c.v41_move_sync_us), n(&c.v41_move_max_us));
    // Payload is cumulative placed upload traffic, never a VRAM saving.
    let _ = write!(line, " v42_pressure={} sum_v42_candidates={} sum_v42_created={} sum_v42_failed={} sum_v42_hits={} sum_v42_payload_kib={} sum_v42_regrew={}",
        u8::from(card.pressure_pool), n(&c.v42_candidates), n(&c.v42_created), n(&c.v42_failed),
        n(&c.v42_hits), n(&c.v42_payload) >> 10, n(&c.v42_regrew));
    let _ = write!(line, " v43_reuse={} sum_v43_tiny_probes={} sum_v43_tiny_fits={} sum_v43_tiny_kib={} sum_v43_short_skips={} sum_v43_small_retry={}",
        u8::from(card.v43_reuse), n(&c.v43_tiny_probes), n(&c.v43_tiny_fits), n(&c.v43_tiny_bytes) >> 10,
        n(&c.v43_short_skips), n(&c.v43_small_retry));
    let _ = write!(line, " sum_v45_gap_probes={} sum_v45_gap_fits={}", n(&c.v45_gap_probes), n(&c.v45_gap_fits));
    // Payload placed elsewhere, not estimated savings.
    let _ = write!(line, " v45_heaps={} sum_v45_heap_probes={} sum_v45_heap_fits={} sum_v45_heap_kib={}",
        u8::from(card.v45_heaps), n(&c.v45_probes), n(&c.v45_fits), n(&c.v45_bytes) >> 10);
    let _ = write!(line, " v46_rows={} sum_v46_row_hits={} sum_v46_row_misses={} sum_v46_row_fallbacks={}",
        u8::from(card.v46_rows), n(&c.v46_row_hits), n(&c.v46_row_misses), n(&c.v46_row_fallbacks));
    // Copy-pair payload only. A retired copy need not free a resource.
    let _ = write!(line, " v40_tex_pair_wait_bytes={} sum_v40_tex_pair_out_bytes={}",
        n(&c.pairs.live), n(&c.pairs.completed));
    // Candidate size counts reconsidered sources, not bytes saved.
    let _ = write!(line, " sum_v28_deferred={} sum_v28_candidate_kib={}",
        n(&c.v28_deferred), n(&c.v28_candidate_bytes) >> 10);
    // Capacity returned to the allocator before recording, not freed VRAM.
    let _ = write!(line, " sum_v29_batches={} sum_v29_partial={} sum_v29_retired_kib={}",
        n(&c.v29_batches), n(&c.v29_partial), n(&c.v29_retired_bytes) >> 10);
    // Both sides belong to the same retirement quota. These totals describe
    // order, not measured VRAM savings or additional resource destruction.
    let _ = write!(line, " sum_v44_partial={} sum_v44_promoted={} sum_v44_promoted_kib={} sum_v44_postponed_kib={}",
        n(&c.v44_partial), n(&c.v44_promoted), n(&c.v44_promoted_bytes) >> 10, n(&c.v44_postponed_bytes) >> 10);
    let _ = write!(line, " sum_v30_batches={} sum_v30_partial={} sum_v30_retired_kib={}",
        n(&c.v30_batches), n(&c.v30_partial), n(&c.v30_retired_bytes) >> 10);
    let _ = write!(line, " sum_v31_scouts={} sum_v31_returns={} sum_v31_refits={} sum_v31_fit_kib={} sum_v31_cooldowns={}",
        n(&c.v31_scouts), n(&c.v31_returns), n(&c.v31_refits), n(&c.v31_fit_bytes) >> 10, n(&c.v31_cooldowns));
    let _ = write!(line, " sum_v32_probes={} sum_v32_slots={} sum_v32_fits={} sum_v32_fit_kib={}",
        n(&c.v32_probes), n(&c.v32_slots), n(&c.v32_fits), n(&c.v32_fit_bytes) >> 10);
    // These are tighter placements and their payload, never inferred savings.
    let _ = write!(line, " sum_v34_fits={} sum_v34_upload_kib={}",
        n(&c.v34_fits), n(&c.v34_upload_bytes) >> 10);
    // A hit is an upload served on retry, not a measured reduction in residency.
    let _ = write!(line, " sum_v36_scouts={} sum_v36_returns={} sum_v36_refits={} sum_v36_fit_kib={}",
        n(&c.v36_scouts), n(&c.v36_returns), n(&c.v36_refits), n(&c.v36_fit_bytes) >> 10);
    // Successful allocations by class. These do not identify OS page-ins.
    let _ = write!(line, " sum_v32_tex_sync_kib={} sum_v32_tex_async_kib={} sum_v32_tex_denied={} sum_v32_tex_wait={} sum_v32_other_kib={} sum_v32_regrown_kib={} sum_v32_relief={} sum_v32_relief_kib={}",
        n(&c.v32_tex_sync) >> 10, n(&c.v32_tex_async) >> 10, n(&c.v32_tex_denied), n(&c.v32_tex_wait),
        n(&c.v32_other) >> 10, n(&c.v32_regrown) >> 10, n(&c.v32_relief), n(&c.v32_relief_bytes) >> 10);
    // Cumulative wall time in successful local synchronous heap requests,
    // including any retry. The upload worker can overlap the render thread.
    let _ = write!(line, " sum_v391_extra_scans={} sum_v391_extra_returns={} sum_v391_extra_fits={}",
        n(&c.v391_extra_scans), n(&c.v391_extra_returns), n(&c.v391_extra_fits));
    let _ = write!(line, " sum_hf6_refits={} sum_hf6_refit_bytes={}", n(&c.hf6_refits), n(&c.hf6_refit_bytes));
    let _ = write!(line, " v39_heaps={} sum_v39_heap_defers={} sum_v39_heap_sync_calls={} sum_v39_heap_sync_us={} v39_heap_sync_max_us={}",
        u8::from(card.repeat_guard), n(&c.v39_heap_defers), n(&c.v39_heap_sync_calls), n(&c.v39_heap_sync_us), n(&c.v39_heap_sync_max_us));
    // The bytes are placed uploads, not inferred VRAM savings.
    let _ = write!(line, " v40_gaps={} sum_v40_gap_probes={} sum_v40_gap_hits={} sum_v40_gap_kib={}",
        u8::from(card.gap_guard), n(&c.v40_gap_probes), n(&c.v40_gap_hits), n(&c.v40_gap_bytes) >> 10);
    // Successful alternate placements and payload only, not inferred savings.
    let _ = write!(line, " hf4_heaps={} sum_hf4_heap_probes={} sum_hf4_heap_fits={} sum_hf4_heap_burst_fits={} sum_hf4_heap_kib={}",
        u8::from(card.hf4_heaps), n(&c.hf4_probes), n(&c.hf4_fits), n(&c.hf4_burst_fits), n(&c.hf4_bytes) >> 10);
    let Ok(heaps) = card.heaps.try_lock() else { return };
    let (mut local, mut other, mut free, mut span, mut pending) = (0u64,0u64,0u64,0u64,0u64);
    for h in heaps.iter().flatten().flatten() {
        if h.beside { other += h.bytes; continue; }
        local += h.bytes;
        if h.pending { pending += h.bytes; }
        if h.closing.is_none() && !h.pending {
            free += h.bytes.saturating_sub(h.used);
            span = span.max(h.stretches.longest);
        }
    }
    drop(heaps);
    let _ = write!(line, " local_heap_kib={} other_heap_kib={} open_free_kib={} span_kib={} pending_kib={}",
        local >> 10, other >> 10, free >> 10, span >> 10, pending >> 10);
}

pub(super) struct Card {
    device: ID3D12Device10,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    /// The fence's last value. (Held while a list is sent: the values go up in the lists' order.)
    sent: Mutex<u64>,
    /// Textures in blocks may begin with a level that ends within one.
    broken_blocks: bool,
    sizes: Sizes,
    heaps: Mutex<Heaps>,
    growth: Mutex<Growth>,
    residency: Option<ID3D12Fence>,
    completed: AtomicU64,
    reuse_heaps: bool,
    recycle_heaps: OnceLock<bool>,
    pace_moves: bool,
    repeat_guard: bool,
    gap_guard: bool,
    local_moves: bool,
    pressure_pool: bool,
    v43_reuse: bool,
    v45_heaps: bool,
    hf4_heaps: bool,
    v46_rows: bool,
    gdeflate: OnceLock<Arc<Loader>>,
    move_wait: AtomicBool,
    headroom: AtomicI64,
    began: Instant,
    last_frame: AtomicU64,
    graves: Mutex<Vec<(ID3D12Resource, Place)>>,
    /// Textures that are to lie elsewhere.
    moves: Mutex<VecDeque<(Weak<Tex>, Relocate)>>,
    /// Windows lets us have little more than we have.
    short: AtomicBool,
    /// What is left until textures go beside the card ([`limit::left`]), less what was made since that was looked at.
    left: AtomicI64,
    room: Mutex<Room>,
    jobs: Mutex<VecDeque<Job>>,
    /// How many frames began.
    frames: AtomicU64,
    /// Handles somebody waits for ([`Card::hurry`]).
    hurried: Mutex<Vec<u64>>,
    /// Set when there is something to do; set when the card has come so far.
    woken: [Event; 2],
    adapter: Option<IDXGIAdapter3>,
    failures: Mutex<Vec<String>>,
    pub(super) counts: Counts,
}

impl Drop for Card {
    fn drop(&mut self) {
        let growth = self.growth.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        if growth.pending.is_some() && let Some(fence) = &self.residency {
            // SAFETY: pending holds the heap, and the fence is owned by this card.
            let _ = unsafe { fence.SetEventOnCompletion(growth.last, HANDLE::default()) };
        }
        let sent = *lock(&self.sent);
        if sent > 0 {
            // SAFETY: our fence; without an event the call returns when it has come so far.
            let _ = unsafe { self.fence.SetEventOnCompletion(sent, HANDLE::default()) };
        }
    }
}

impl Card {
    pub(super) fn new(device: &ID3D12Device) -> Result<Arc<Card>, String> {
        // SAFETY: plain creations and queries.
        unsafe {
            let desc = D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() };
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&desc).map_err(err("the files' queue"))?;
            let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS8::default();
            let asked = device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS8, (&raw mut o).cast(), size_of_val(&o) as u32);
            let adapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|f| f.EnumAdapterByLuid(device.GetAdapterLuid())).ok();
            let card = Arc::new(Card {
                queue,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err("the files' fence"))?,
                sent: Mutex::new(0),
                broken_blocks: asked.is_ok() && o.UnalignedBlockTexturesSupported.as_bool(),
                heaps: Mutex::default(),
                growth: Mutex::default(),
                residency: if super::dlss_inputs::says("CUBA_LIBRE_V11_ASYNC_HEAPS") {
                    device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()
                } else { None },
                completed: AtomicU64::new(0),
                reuse_heaps: super::dlss_inputs::says("CUBA_LIBRE_V11_REUSE_HEAPS"),
                recycle_heaps: OnceLock::new(),
                pace_moves: super::dlss_inputs::says("TEQUILA_R21_PACE"),
                repeat_guard: super::dlss_inputs::says("CUBA_V39_HEAPS"),
                gap_guard: super::dlss_inputs::says("CUBA_V40_GAPS"),
                local_moves: super::dlss_inputs::says("CUBA_V41_LOCAL_MOVES"),
                pressure_pool: super::dlss_inputs::says("CUBA_V42_PRESSURE"),
                v43_reuse: super::dlss_inputs::says("CUBA_V43_REUSE"),
                v45_heaps: super::dlss_inputs::says("CUBA_V45_HEAPS"),
                hf4_heaps: super::dlss_inputs::says("CUBA_HF4_HEAPS"),
                v46_rows: super::dlss_inputs::says("CUBA_V46_ROWS"),
                gdeflate: OnceLock::new(),
                move_wait: AtomicBool::new(false),
                headroom: AtomicI64::new(0),
                began: Instant::now(),
                last_frame: AtomicU64::new(0),
                sizes: Sizes::default(),
                graves: Mutex::default(),
                moves: Mutex::default(),
                short: AtomicBool::new(false),
                left: AtomicI64::new(i64::MAX),
                room: Mutex::default(),
                jobs: Mutex::default(),
                frames: AtomicU64::new(0),
                hurried: Mutex::default(),
                woken: [Event::new()?, Event::new()?],
                adapter,
                failures: Mutex::default(),
                counts: Counts::default(),
                device: device.cast().map_err(err("the device is no ID3D12Device10"))?,
            });
            if let Some(loader) = gdeflate::open(device) { let _ = card.gdeflate.set(loader); }
            let _ = THE_FILES.set(Arc::downgrade(&card));
            Ok(card)
        }
    }

    pub(super) fn gdeflate(&self) -> Option<&Arc<Loader>> { self.gdeflate.get() }

    #[cfg(test)]
    pub(super) fn set_gdeflate(&self, loader: Arc<Loader>) {
        assert!(self.gdeflate.set(loader).is_ok());
    }

    /// Counts what the card would not do, and says the first few.
    fn failed(&self, why: &str) {
        self.counts.failed.fetch_add(1, Relaxed);
        let mut all = lock(&self.failures);
        if all.len() < 12 && !all.iter().any(|w| w == why) {
            tracing::warn!(why, "PC renderer: a file's texture");
            all.push(why.to_owned());
        }
    }

    fn recycling(&self) -> bool {
        self.reuse_heaps && *self.recycle_heaps.get_or_init(|| {
            card::small_vram() && card::get().is_some_and(|c| c.vendor == super::driver_profile::NVIDIA)
                && super::dlss_inputs::says("CUBA_V26_HEAPS")
        })
    }

    // On a miss, one *already dead* resource can be enough to avoid growing
    // a texture heap. The normal worker only returns a bounded batch before
    // recording and cleans the rest after it has issued all pending lists.
    // Inspect at most 128 recently released slots. Never look at a live Tex
    // or a flight, wait on a fence, or call a driver under both locks.
    fn reclaimable(&self, heaps: &Heaps, kind: usize, bytes: u64, cluster: bool) -> Option<Vec<(ID3D12Resource, Place)>> {
        let mut graves = self.graves.try_lock().ok()?;
        let completed = self.completed.load(Relaxed);
        let mut pick = None;
        let mut best = u64::MAX;
        let mut spans = [RetiredSpan::default(); 128];
        let mut count = 0;
        let limit = if kind == 0 { EARLY_RETIRE } else { spans.len() };
        for (i, (_, p)) in graves.iter().enumerate().rev().take(limit) {
            if p.kind != kind { continue; }
            let Some(Some(h)) = heaps[kind].get(p.heap) else { continue };
            if h.beside || h.spare || h.pending || h.closing.is_some() || h.ready > completed
                || h.ready == u64::MAX || h.bytes != HEAP[kind] || !h.of.contains_key(&p.at) { continue; }
            if p.ready != h.ready { continue; }
            let (begin, end) = p.with_holes(&h.stretches);
            let span = end - begin;
            if cluster && pick.is_none() && span < bytes {
                spans[count] = RetiredSpan { heap: p.heap, begin, end, index: i };
                count += 1;
            }
            if span >= bytes && span < best {
                pick = Some(i);
                best = span;
                if span == bytes { break; }
            }
        }
        if let Some(i) = pick { return Some(vec![graves.swap_remove(i)]); }
        if count < 2 { return None; }
        self.counts.v32_probes.fetch_add(1, Relaxed);
        let (first, n) = v32_run(&mut spans[..count], bytes)?;
        let chosen = &mut spans[first..first + n];
        // Highest original indices first so swap_remove cannot move an
        // unprocessed slot. Worker::retire runs after releasing both locks.
        chosen.sort_unstable_by_key(|s| std::cmp::Reverse(s.index));
        let mut dead = Vec::with_capacity(n);
        for s in chosen { dead.push(graves.swap_remove(s.index)); }
        Some(dead)
    }

    // Only on a confirmed local allocation miss after the normal refit and
    // cluster search. Look a little further for ONE already detached slot.
    // HF6 may also use that slot's free neighbors under sustained demotion.
    // No extra releases, waits, allocation attempts or driver calls.
    fn older_fit(&self, heaps: &Heaps, bytes: u64, adjacent: bool) -> Option<Vec<(ID3D12Resource, Place)>> {
        let mut graves = self.graves.try_lock().ok()?;
        let n = graves.len().checked_sub(128)?;
        if n == 0 { return None; }
        self.counts.v391_extra_scans.fetch_add(1, Relaxed);
        let done = self.completed.load(Relaxed);
        let mut pick = None;
        let mut best = u64::MAX;
        for i in (n.saturating_sub(128)..n).rev() {
            let p = graves[i].1;
            if p.kind != 1 || (!adjacent && p.bytes < bytes) || p.bytes >= best || p.ready == u64::MAX || p.ready > done { continue; }
            let Some(Some(h)) = heaps[1].get(p.heap) else { continue; };
            if h.ready != p.ready || h.beside || h.spare || h.pending || h.closing.is_some()
                || h.bytes != HEAP[1] || !h.of.contains_key(&p.at) { continue; }
            let span = if p.bytes < bytes {
                if p.bytes + 2 * h.stretches.longest < bytes { continue; }
                let (begin, end) = p.with_holes(&h.stretches);
                end - begin
            } else { p.bytes };
            if span < bytes || span >= best { continue; }
            pick = Some(i);
            best = span;
            if best == bytes { break; }
        }
        let i = pick?;
        self.counts.v391_extra_returns.fetch_add(1, Relaxed);
        Some(vec![graves.swap_remove(i)])
    }

    /// A stretch of a heap of this kind for a texture, and the heap.
    fn take(&self, kind: usize, bytes: u64, of: &Weak<Tex>, request: Allocation) -> Result<Option<(ID3D12Heap, Place)>, String> {
        // Only local uploads large enough to break up a 32 MiB heap need
        // the cached signal. No DXGI or driver calls on this worker.
        let hint = if self.reuse_heaps && request == Allocation::Upload && kind == 1
            && bytes >= (256 << 10) && v23_growth_enabled() {
            super::governor::hint()
        } else { Default::default() };
        self.take_signalled(kind, bytes, of, request, pack_holes(), card::upload_tier(), hint)
    }

    // Existing R14/R16 tests inject the original short flag in isolation.
    #[cfg(test)]
    fn take_with_policy(&self, kind: usize, bytes: u64, of: &Weak<Tex>, request: Allocation, enabled: bool) -> Result<Option<(ID3D12Heap, Place)>, String> {
        self.take_at_tier(kind, bytes, of, request, enabled, 0)
    }

    #[cfg(test)]
    fn take_at_tier(&self, kind: usize, bytes: u64, of: &Weak<Tex>, request: Allocation, enabled: bool, tier: usize) -> Result<Option<(ID3D12Heap, Place)>, String> {
        self.take_guarded(kind, bytes, of, request, enabled, tier, false, false)
    }

    #[cfg(test)]
    fn take_guarded(&self, kind: usize, bytes: u64, of: &Weak<Tex>, request: Allocation, enabled: bool, tier: usize, guard: bool, pressure: bool) -> Result<Option<(ID3D12Heap, Place)>, String> {
        self.take_signalled(kind, bytes, of, request, enabled, tier, super::governor::Hint {
            guard_growth: guard, pack_local: pressure, ..Default::default()
        })
    }

    fn take_signalled(&self, kind: usize, bytes: u64, of: &Weak<Tex>, request: Allocation, enabled: bool, tier: usize, hint: super::governor::Hint) -> Result<Option<(ID3D12Heap, Place)>, String> {
        self.take_with_late_hint(kind, bytes, of, request, enabled, tier, hint, super::governor::hint)
    }

    fn take_with_late_hint(&self, kind: usize, bytes: u64, of: &Weak<Tex>, request: Allocation, enabled: bool, tier: usize,
        hint: super::governor::Hint, late_hint: impl Fn() -> super::governor::Hint,
    ) -> Result<Option<(ID3D12Heap, Place)>, String> {
        let (guard, pressure, cluster) = (hint.guard_growth, hint.pack_local, hint.cluster);
        let bytes = bytes.max(1).next_multiple_of(STEP[kind]);
        let size = HEAP[kind].max(bytes);
        // Use the existing pressure flag. Include 1 MiB uploads on the 32 MiB
        // heaps in the adaptive search, leaving small suballocations alone.
        let adaptive = self.reuse_heaps && request == Allocation::Upload && bytes >= HEAP[kind] / 32;
        // Extend only local hole selection to 512–960 KiB on 32 MiB heaps.
        // Leave urgent compaction cancellation and system memory unchanged.
        let small = self.reuse_heaps && kind == 1 && request == Allocation::Upload
            && (HEAP[1] / 64..HEAP[1] / 32).contains(&bytes);
        let short = self.short.load(Relaxed);
        // Consult the cached, nonblocking governor only on the small-upload
        // path. Do not feed this signal to compaction or retirement.
        let tiny_hint = if (self.v43_reuse || self.hf4_heaps) && self.reuse_heaps && enabled && kind == 1
            && bytes < (256 << 10) && request == Allocation::Upload && (short || tier >= 2)
            && v23_growth_enabled() { late_hint() } else { Default::default() };
        let tiny = self.v43_reuse && tiny_hint.pack_local && tiny_hint.mid_trim && tiny_hint.retire_early;
        // Reuse the same cached WDDM sample. Before the first demotion,
        // react to rapid growth. After it, require both sustained pressure
        // and a fresh pair of samples confirming the cluster.
        let signal = if bytes < (256 << 10) { tiny_hint } else { hint };
        let hf4 = self.hf4_heaps && self.reuse_heaps && enabled && kind == 1
            && request == Allocation::Upload && bytes <= (4 << 20)
            && (signal.hf4_burst || (signal.demoted_pressure && signal.cluster && signal.pack_local));
        // A bounded best-fit search can preserve a large contiguous gap
        // for the next upload. Never change the placement of a relocation.
        let medium = guard && enabled && ((256 << 10)..(512 << 10)).contains(&bytes);
        let pack = enabled && request != Allocation::Move
            && (request == Allocation::OnlyFree || bytes >= HEAP[kind] / 16 || adaptive) && short;
        // On small cards the existing DXGI upload tier reaches 2 at 85%
        // and cools down over subsequent frames. Pack during this lead-in
        // without advancing migrations, eviction, or the urgent path.
        let early = enabled && (adaptive || small) && !short && tier >= 2;
        let mut gate = None;
        let mut returned = 0usize;
        let mut checked_retired = false;
        let mut deeper = false;
        let mut hf6_retry = false;
        let (heaps, full) = loop {
            let mut heaps = lock(&self.heaps);
            // (What is free on the card costs nothing more. What is beside it is for when no more is to be had there.)
            let full = request != Allocation::OnlyFree && limit::beside() && self.left.load(Relaxed) < size as i64;
            let local = pressure && guard && enabled && !full && kind == 1 && request == Allocation::Upload
                && (adaptive || small || medium);
            // Use the same bounded second pass before confirmed pressure. The
            // normal search must already be active. Never extend relocations,
            // system memory, full heaps or requests over half a regular heap.
            let prefit = hint.prefit && early && !full && !local && kind == 1
                && adaptive && bytes <= HEAP[1] / 2;
            let search = pack || local || (!full && (medium || early || (enabled && small && short)));
            let inspect = (adaptive || small || medium) && !full;
            // Only ordinary local texture uploads after three fresh WDDM
            // demotion samples. Never redirect moves or full-budget fallbacks.
            let gaps = (local && self.reuse_heaps && self.gap_guard && hint.retire_early && hint.mid_trim && bytes <= HEAP[1] / 2)
                .then(|| (&self.counts, self.completed.load(Relaxed), hint.demoted_pressure));
            for beside in [false, true].into_iter().take(1 + usize::from(full)) {
                let found = find_heap(&heaps[kind], beside, bytes, search, request == Allocation::Upload, inspect, local || prefit, gaps);
                let exact = if tiny && !full && !beside && let Some((first, _)) = found {
                    self.counts.v43_tiny_probes.fetch_add(1, Relaxed);
                    v43_tiny_fit(&heaps[kind], first, bytes, self.completed.load(Relaxed))
                } else { None };
                let alternate = if tiny && !full && !beside && exact.is_none() && self.v45_heaps
                    && tiny_hint.demoted_pressure && let Some((first, _)) = found
                {
                    v45_tiny_fit(&heaps[kind], first, bytes, self.completed.load(Relaxed), &self.counts)
                } else { None };
                let burst_fit = if hf4 && !full && !beside && exact.is_none() && alternate.is_none()
                    && let Some((first, Hole::First)) = found
                {
                    hf4_fit(&heaps[kind], first, bytes, self.completed.load(Relaxed), &self.counts)
                } else { None };
                if let Some((n, packed)) = found.map(|(first, how)| (exact.or(alternate).or(burst_fit).unwrap_or(first), how))
                    && let Some(h) = &mut heaps[kind][n]
                    && let Some(at) = h.stretches.take(bytes)
                {
                    if exact.is_some() {
                        self.counts.v43_tiny_fits.fetch_add(1, Relaxed);
                        self.counts.v43_tiny_bytes.fetch_add(bytes, Relaxed);
                    } else if alternate.is_some() {
                        self.counts.v45_fits.fetch_add(1, Relaxed);
                        self.counts.v45_bytes.fetch_add(bytes, Relaxed);
                    } else if burst_fit.is_some() {
                        self.counts.hf4_fits.fetch_add(1, Relaxed);
                        self.counts.hf4_bytes.fetch_add(bytes, Relaxed);
                        if signal.hf4_burst { self.counts.hf4_burst_fits.fetch_add(1, Relaxed); }
                    }
                    if h.spare {
                        h.spare = false;
                        self.counts.spare_hits.fetch_add(1, Relaxed);
                    }
                    h.empty = None;
                    h.used += bytes;
                    h.of.insert(at, of.clone());
                    if kind == 1 && h.bytes == PRESSURE_HEAP && request == Allocation::Upload {
                        self.counts.v42_hits.fetch_add(1, Relaxed);
                        self.counts.v42_payload.fetch_add(bytes, Relaxed);
                    }
                    if deeper && !beside {
                        self.counts.v391_extra_fits.fetch_add(1, Relaxed);
                    }
                    if hf6_retry && !beside {
                        self.counts.hf6_refits.fetch_add(1, Relaxed);
                        self.counts.hf6_refit_bytes.fetch_add(bytes, Relaxed);
                    }
                    if kind == 0 && returned == 1 {
                        self.counts.v36_refits.fetch_add(1, Relaxed);
                        self.counts.v36_fit_bytes.fetch_add(bytes, Relaxed);
                    } else if returned > 1 {
                        self.counts.v32_fits.fetch_add(1, Relaxed);
                        self.counts.v32_fit_bytes.fetch_add(bytes, Relaxed);
                    } else if returned == 1 {
                        // This counts successful retries, not guaranteed VRAM savings.
                        self.counts.v31_refits.fetch_add(1, Relaxed);
                        self.counts.v31_fit_bytes.fetch_add(bytes, Relaxed);
                    }
                    if medium && packed != Hole::First {
                        self.counts.v23_packed.fetch_add(1, Relaxed);
                    }
                    if small && packed != Hole::First {
                        self.counts.small_packs.fetch_add(1, Relaxed);
                    }
                    if early && packed != Hole::First {
                        self.counts.early_packs.fetch_add(1, Relaxed);
                    }
                    if packed == Hole::DemotedExact {
                        self.counts.v45_gap_fits.fetch_add(1, Relaxed);
                    } else if packed == Hole::HiddenExact {
                        self.counts.v40_gap_hits.fetch_add(1, Relaxed);
                        self.counts.v40_gap_bytes.fetch_add(bytes, Relaxed);
                    } else if packed == Hole::PressureFit && prefit {
                        self.counts.v34_fits.fetch_add(1, Relaxed);
                        self.counts.v34_upload_bytes.fetch_add(bytes, Relaxed);
                    } else if packed == Hole::PressureFit {
                        self.counts.pressure_fits.fetch_add(1, Relaxed);
                        self.counts.pressure_upload_bytes.fetch_add(bytes, Relaxed);
                    } else if packed == Hole::InnerExact {
                        self.counts.inner_exact.fetch_add(1, Relaxed);
                    } else if packed == Hole::Tighter {
                        self.counts.tighter_uploads.fetch_add(1, Relaxed);
                    } else if packed == Hole::Exact {
                        self.counts.exact_holes.fetch_add(1, Relaxed);
                        self.counts.exact_bytes.fetch_add(bytes, Relaxed);
                    }
                    return Ok(Some((h.heap.clone(), Place { kind, heap: n, at, bytes, ready: h.ready })));
                }
            }
            // Fragmented holes can look large enough in aggregate. Never allocate another
            // heap to compact one under pressure. A miss is not a D3D12 failure.
            if request == Allocation::OnlyFree {
                return Ok(None);
            }
            // If the average allocation exceeds the longest hole, compaction
            // cannot finish. Under urgent pressure also let an adaptive upload
            // use the empty part of an unstarted local compaction rather than
            // grow a new heap to replace the one about to be retired. A worker
            // clears pending under this lock before starting the first copy.
            // Migrations, system heaps and moves already started are excluded.
            if request == Allocation::Upload && !full && (self.short.load(Relaxed) || guard) {
                let urgent = adaptive && self.headroom.load(Relaxed) < URGENT;
                // Miss in every open heap: a real upload gets first choice
                // over a queued, unstarted OnlyFree compaction. Once the worker
                // has touched its source it clears pending under the same lock.
                let prefer_upload = guard && (adaptive || small || medium);
                let open = heaps[kind].iter().flatten().filter(|h| !h.beside && !h.spare && h.closing.is_none());
                let longest = open.map(|h| h.stretches.longest).max().unwrap_or(0);
                for (n, h) in heaps[kind].iter_mut().enumerate() {
                    if let Some(h) = h
                        && h.pending && h.closing.is_some() && !h.beside && h.bytes == HEAP[kind]
                        && h.used != 0 && h.empty.is_none() && !h.spare
                        && (urgent || prefer_upload || h.used > longest.saturating_mul(h.of.len() as u64))
                        && let Some(at) = h.stretches.take(bytes)
                    {
                        // Same cooldown as an OnlyFree miss. The queued source check sees
                        // the cancellation under this lock, before issuing any new work.
                        if prefer_upload && !urgent && h.used <= longest.saturating_mul(h.of.len() as u64) {
                            self.counts.v23_reopened.fetch_add(1, Relaxed);
                        }
                        if urgent && h.used <= longest.saturating_mul(h.of.len() as u64) {
                            self.counts.pending_reused.fetch_add(1, Relaxed);
                        }
                        (h.closing, h.pending, h.rests) = (None, false, Some(Instant::now()));
                        h.used += bytes;
                        h.of.insert(at, of.clone());
                        self.counts.reopened.fetch_add(1, Relaxed);
                        return Ok(Some((h.heap.clone(), Place { kind, heap: n, at, bytes, ready: h.ready })));
                    }
                }
                // Last chance before growth. A completed compaction can leave a
                // fully retired heap closed until tidy runs. Reuse it only on
                // real demand, without holding back any heap from cleanup.
                if size == HEAP[kind] && self.recycling() {
                    for (n, h) in heaps[kind].iter_mut().enumerate() {
                        if let Some(h) = h
                            && h.closing.is_some() && !h.pending && !h.beside && !h.spare
                            && h.empty.is_some() && h.used == 0 && h.of.is_empty()
                            && h.bytes == size && h.stretches.longest == size && self.resident(h.ready)
                            && let Some(at) = h.stretches.take(bytes)
                        {
                            (h.closing, h.empty, h.rests) = (None, None, Some(Instant::now()));
                            h.used = bytes;
                            h.of.insert(at, of.clone());
                            self.counts.recycled_heaps.fetch_add(1, Relaxed);
                            self.counts.recycled_capacity.fetch_add(size, Relaxed);
                            return Ok(Some((h.heap.clone(), Place { kind, heap: n, at, bytes, ready: h.ready })));
                        }
                    }
                }
            }
            // No fit in any existing heap, including the usual cancellation
            // and recycling paths. One retry at most, always through take's
            // normal first-fit, ownership and residency checks.
            // Small-alignment uploads bypass the large-heap signal above.
            // Consult the cached, nonblocking sampler only after a genuine
            // miss. mid_trim requires two fresh WDDM demotions >= 32 MiB.
            // One attempt per request even if the growth lock is contested.
            let small_retry = kind == 0 && !full && request == Allocation::Upload && enabled
                && bytes <= HEAP[0] && !checked_retired && self.recycling() && v23_growth_enabled()
                && v31_refit() && v36_small_refit() && {
                    checked_retired = true;
                    late_hint().mid_trim
                };
            // A sub-256 KiB local upload previously skipped the refit path
            // even after running out of holes in every heap. Try one already
            // detached slot only under confirmed pressure, on a real miss.
            let tiny_retry = tiny && !full && tiny_hint.demoted_pressure && !tiny_hint.recovering && hf6_refit();
            if small_retry || ((local || tiny_retry) && bytes <= HEAP[1] && !checked_retired && self.recycling() && v31_refit()) {
                checked_retired = true;
                let scouts = if small_retry { &self.counts.v36_scouts } else { &self.counts.v31_scouts };
                scouts.fetch_add(1, Relaxed);
                let dead = self.reclaimable(&heaps, kind, bytes, cluster && !small_retry).or_else(|| {
                    static MORE: OnceLock<bool> = OnceLock::new();
                    if !local || small_retry || !hint.mid_trim || !hint.retire_early
                        || !*MORE.get_or_init(|| super::dlss_inputs::says("CUBA_V391_REFIT")) { return None; }
                    let adjacent = hint.demoted_pressure && !hint.recovering && hf6_refit();
                    let one = self.older_fit(&heaps, bytes, adjacent)?;
                    hf6_retry = one[0].1.bytes < bytes;
                    deeper = true;
                    Some(one)
                });
                if let Some(dead) = dead {
                    drop(heaps);
                    drop(gate.take());
                    hf6_retry |= tiny_retry;
                    returned = dead.len();
                    Worker::retire(self, dead);
                    if small_retry {
                        self.counts.v36_returns.fetch_add(1, Relaxed);
                    } else if returned > 1 {
                        self.counts.v32_slots.fetch_add(returned as u64, Relaxed);
                    } else {
                        self.counts.v31_returns.fetch_add(1, Relaxed);
                    }
                    continue;
                }
            }
            if self.residency.is_none() || gate.is_some() { break (heaps, full); }
            // Serialize growth, not suballocations. Never wait for this gate under
            // the heap lock. Recheck all holes and the pressure policy on entry.
            drop(heaps);
            gate = Some(lock(&self.growth));
        };
        let started = Instant::now();
        let mut locked = if gate.is_some() { drop(heaps); None } else { Some(heaps) };
        let make = |capacity: u64, properties: D3D12_HEAP_PROPERTIES, extra: D3D12_HEAP_FLAGS| {
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: capacity,
                Properties: properties,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES | D3D12_HEAP_FLAG_CREATE_NOT_ZEROED | extra,
                ..Default::default()
            };
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: a plain creation.
            unsafe { self.device.CreateHeap(&desc, &mut heap) }.map(|()| heap)
        };
        let ordinary = (full && limit::ordinary_has(size)).then(|| make(size, limit::ordinary(), D3D12_HEAP_FLAG_NONE).ok().flatten()).flatten();
        let beside = ordinary.is_some();
        let mut size = size;
        let mut ready = 0;
        let heap = match ordinary {
            Some(heap) => heap,
            None => {
                let local = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                let mut background = None;
                if let Some(growth) = gate.as_deref_mut()
                    && request == Allocation::Upload && !full && size == HEAP[kind]
                {
                    self.reap(growth);
                    if growth.pending.is_some() {
                        self.counts.async_busy.fetch_add(1, Relaxed);
                    } else if !self.safe_room(size) {
                        self.counts.async_margin.fetch_add(1, Relaxed);
                        // Keep the 512 MiB async guard intact. This is the
                        // synchronous fallback, only after two recent WDDM
                        // demotions. No heap lock is held during CreateHeap.
                        let candidate = self.pressure_pool && self.reuse_heaps && kind == 1 && bytes <= PRESSURE_HEAP;
                        if let Some(pressure) = candidate.then(&late_hint)
                            && v42_candidate(kind, request, bytes, self.headroom.load(Relaxed), pressure)
                        {
                            self.counts.v42_candidates.fetch_add(1, Relaxed);
                            let now = Instant::now();
                            let available = v42_available(growth.pressure_attempt, now, &lock(&self.heaps)[kind]);
                            if available && self.v43_reuse && self.pace_moves
                                && v43_regular(growth, now, self.headroom.load(Relaxed), card::tight(), pressure)
                            {
                                // This is the same synchronous local fallback,
                                // never an extra allocation beside a short heap.
                                // A refused full heap still has the small path.
                                if let Ok(Some(heap)) = make(size, local, D3D12_HEAP_FLAG_NONE) {
                                    background = Some((heap, 0));
                                    self.counts.v43_short_skips.fetch_add(1, Relaxed);
                                } else {
                                    self.counts.v43_small_retry.fetch_add(1, Relaxed);
                                }
                            }
                            if available && background.is_none() {
                                growth.pressure_attempt = Some(now);
                                if let Ok(Some(heap)) = make(PRESSURE_HEAP, local, D3D12_HEAP_FLAG_NONE) {
                                    // Resident synchronously, with the same copy
                                    // and retirement rules as a normal fallback.
                                    size = PRESSURE_HEAP;
                                    background = Some((heap, 0));
                                    growth.pressure_created = Some(now);
                                    self.counts.v42_created.fetch_add(1, Relaxed);
                                    self.counts.v42_payload.fetch_add(bytes, Relaxed);
                                } else {
                                    // Preserve the full-sized emergency retry.
                                    self.counts.v42_failed.fetch_add(1, Relaxed);
                                }
                            }
                        }
                    } else {
                        if let Ok(Some(heap)) = make(size, local, D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT) {
                            background = self.enqueue(growth, heap)?;
                        }
                        if background.is_none() { self.counts.async_fallbacks.fetch_add(1, Relaxed); }
                    }
                }
                let heap = match background {
                    Some((heap, token)) => {
                        ready = token;
                        if token != 0 { self.counts.async_heaps.fetch_add(1, Relaxed); }
                        heap
                    }
                    None => card::again(|| make(size, local, D3D12_HEAP_FLAG_NONE), || {
                        let mut rescued;
                        let table = match locked.as_deref_mut() {
                            Some(table) => table,
                            None => {
                                rescued = lock(&self.heaps);
                                &mut *rescued
                            }
                        };
                        table.iter_mut().flatten().filter(|h| h.as_ref().is_some_and(|h| h.empty.is_some())).for_each(|h| *h = None);
                    }).map_err(err("a heap for textures"))?.ok_or("no heap for textures")?,
                };
                self.left.fetch_sub(size as i64, Relaxed);
                if self.pace_moves { self.headroom.fetch_sub(size as i64, Relaxed); }
                heap
            }
        };
        let us = started.elapsed().as_micros() as u64;
        let allocated = if beside { &self.counts.v32_other } else if ready == 0 { &self.counts.v32_tex_sync } else { &self.counts.v32_tex_async };
        allocated.fetch_add(size, Relaxed);
        if !beside && ready == 0 {
            if request == Allocation::Move {
                self.counts.v41_move_sync_calls.fetch_add(1, Relaxed);
                self.counts.v41_move_sync_us.fetch_add(us, Relaxed);
                self.counts.v41_move_max_us.fetch_max(us, Relaxed);
            }
            self.counts.v39_heap_sync_calls.fetch_add(1, Relaxed);
            self.counts.v39_heap_sync_us.fetch_add(us, Relaxed);
            self.counts.v39_heap_sync_max_us.fetch_max(us, Relaxed);
        }
        self.counts.heap_calls.fetch_add(1, Relaxed);
        self.counts.heap_us.fetch_add(us, Relaxed);
        self.counts.heap_max_us.fetch_max(us, Relaxed);
        let mut heaps = locked.unwrap_or_else(|| lock(&self.heaps));
        if !beside && kind == 1 && size == HEAP[1] && request == Allocation::Upload
            && let Some(growth) = gate.as_deref_mut()
        {
            let now = Instant::now();
            growth.regular_upload = Some(now);
            if growth.pressure_created.take().is_some_and(|t| now.saturating_duration_since(t) < KEPT) {
                growth.pressure_regrew = Some(now);
                self.counts.v42_regrew.fetch_add(1, Relaxed);
            }
        }
        if !beside && self.pace_moves && request == Allocation::Upload && size == HEAP[kind] && heaps.grew(kind, Instant::now()) {
            self.counts.rebounds.fetch_add(1, Relaxed);
            self.counts.v32_regrown.fetch_add(size, Relaxed);
        }
        let mut stretches = Stretches::of(size);
        let at = stretches.take(bytes).ok_or("a heap too short")?;
        let of = BTreeMap::from([(at, of.clone())]);
        let new = Some(Heap { heap: heap.clone(), bytes: size, used: bytes, stretches, of, empty: None, closing: None, pending: false, rests: None, beside, ready, spare: false });
        let n = match heaps[kind].iter().position(Option::is_none) {
            Some(n) => {
                heaps[kind][n] = new;
                n
            }
            None => {
                heaps[kind].push(new);
                heaps[kind].len() - 1
            }
        };
        Ok(Some((heap, Place { kind, heap: n, at, bytes, ready })))
    }

    fn empties(&self) {
        // (Whoever has them now may be the one that waits for memory.)
        let Ok(mut heaps) = self.heaps.try_lock() else { return };
        let gone: Vec<_> = heaps.iter_mut().flatten().filter_map(|h| h.take_if(|h| h.empty.is_some())).collect();
        drop(heaps);
        drop(gone);
    }

    fn give(&self, p: Place) {
        let mut heaps = lock(&self.heaps);
        if let Some(Some(h)) = heaps[p.kind].get_mut(p.heap) {
            h.stretches.give(p.at, p.bytes);
            h.of.remove(&p.at);
            h.used -= p.bytes;
            if h.used == 0 {
                h.empty = Some(Instant::now());
            }
        }
    }

    /// Chooses the emptiest heap of either kind to become empty, if much of the heaps is free and the others have room for what is in it. Then all of
    /// its textures are to move.
    fn choose(&self) {
        self.choose_with(preflight_enabled());
    }

    fn choose_with(&self, preflight_on: bool) {
        self.choose_for(preflight_on, super::governor::hint());
    }

    fn choose_for(&self, preflight_on: bool, hint: super::governor::Hint) {
        let short = self.short.load(Relaxed);
        // Keep the normal thresholds, candidate count and mandatory migrations.
        // A maintenance copy cannot cause a new heap allocation in the lead-in.
        let guarded = !short && self.reuse_heaps && v23_growth_enabled() && hint.guard_growth;
        // With a moderate margin the old optional Normal path could create
        // a whole new heap synchronously just to empty another. Reuse the
        // bounded preview and the existing race-safe OnlyFree path. Do not
        // change short/guard thresholds, upload placement or the turns above
        // the optional compaction loop. The hold/retirement policy is intact.
        let local = !short && !guarded && self.local_moves && preflight_on
            && v41_local_moves(hint.steady, hint.urgent, self.headroom.load(Relaxed))
            && self.pacing() && self.recycling() && v23_growth_enabled();
        let only_free = short || guarded || local;
        let check = only_free && preflight_on;
        let pack = short && check && pack_holes();
        let mut moves = Vec::new();
        let paced = self.pacing();
        let mut book = lock(&self.heaps);
        let now = Instant::now();
        let calm = [0, 1].map(|kind| paced && book.calm(kind, now));
        let steady = short && self.pace_moves && guard_copies() && !card::tight()
            && hint.steady;
        let active = steady && moving_window(URGENT, self.last_frame.load(Relaxed), self.began.elapsed().as_millis() as u64 + 1);
        let recent = book.rebounded.map(|t| t.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(2)));
        // This only gates NEW local, optional compactions. No change to
        // emergency cleanup, budget-driven turns, or previously queued work.
        let can_relax = (hint.rebound_window || hint.recovering) && short && self.reuse_heaps && self.pace_moves && !card::tight()
            && self.headroom.load(Relaxed) >= (256 << 20)
            && moving_window(URGENT, self.last_frame.load(Relaxed), self.began.elapsed().as_millis() as u64 + 1);
        let rebound = can_relax && hint.rebound_window;
        let Heaps { all: groups, rebounded, repeated, deferred, .. } = &mut *book;
        for (kind, heaps) in groups.iter_mut().enumerate() {
            let (mut all, mut free, mut closing) = (0, 0, 0);
            for h in heaps.iter_mut().flatten() {
                if h.closing.is_some_and(|c| c.elapsed() >= STUBBORN) {
                    (h.closing, h.pending, h.rests) = (None, false, Some(Instant::now()));
                    self.counts.stubborn.fetch_add(1, Relaxed);
                }
                closing += usize::from(h.closing.is_some());
                if !h.beside && !h.spare {
                    all += h.bytes;
                    if !short || h.closing.is_none() {
                        free += h.bytes - h.used;
                    }
                }
            }
            let rested = |h: &Heap| h.closing.is_none() && h.used > 0 && h.rests.is_none_or(|r| r.elapsed() >= REST);
            if closing == 0
                && let Some(from) = turns(limit::beside(), self.left.load(Relaxed), HEAP[kind])
                && (from || limit::ordinary_has(HEAP[kind]))
                && let Some(h) = heaps.iter_mut().flatten().filter(|h| h.beside == from && rested(h) && h.bytes == HEAP[kind]).min_by_key(|h| h.used)
            {
                h.closing = Some(Instant::now());
                h.pending = false;
                moves.extend(h.of.values().cloned().map(|t| (t, Relocate::Normal)));
                continue;
            }
            if closing >= if short { 3 } else { 1 } || free < (2 * HEAP[kind]).max(all / if short { 16 } else { 8 }) {
                continue;
            }
            // Keep the ordinary free-space requirement for a type that just grew
            // again. Never delay the budget-driven turns above or skip R20 preflight.
            if calm[kind] && (closing != 0 || free < all / 8) {
                self.counts.calm_skips.fetch_add(1, Relaxed);
                continue;
            }
            // No pending or mandatory work is interrupted. When the allocator
            // has just undone a compaction, avoid immediately repeating it.
            if steady && v22_rebound_guard(recent[kind], self.headroom.load(Relaxed), active, steady, free, all, HEAP[kind]) {
                self.counts.v22_rebound_skips.fetch_add(1, Relaxed);
                continue;
            }
            // (Some is lost where the others have it in short stretches.)
            let fits = |h: &Heap| h.used <= h.bytes / 4 * 3 && h.used + h.used / 4 <= free - (h.bytes - h.used);
            let open = heaps.iter().enumerate().filter_map(|(i, h)| h.as_ref().map(|h| (i, h)));
            // A short pressure heap must never trigger a 32 MiB allocation
            // just to compact itself. Only move out into already-free space.
            let eligible = open.filter(|(_, h)| !h.beside && rested(h) && fits(h)
                && (kind != 1 || h.bytes != PRESSURE_HEAP || only_free));
            let chosen = if !check {
                eligible.min_by_key(|(_, h)| h.used).map(|(i, _)| i)
            } else {
                // Stable (bytes, index) order, in the same scan as R19's minimum.
                let mut best = [(u64::MAX, usize::MAX); CHECK_SOURCES];
                for (i, h) in eligible {
                    let mut candidate = (h.used, i);
                    for entry in &mut best {
                        if candidate < *entry { std::mem::swap(&mut candidate, entry); }
                    }
                }
                let mut chosen = None;
                for (rank, (_, i)) in best.into_iter().enumerate() {
                    if i == usize::MAX { break; }
                    if local { self.counts.v41_checked.fetch_add(1, Relaxed); }
                    match preflight(heaps, i, STEP[kind], pack) {
                        Some(false) => {
                            if local { self.counts.v41_rejected.fetch_add(1, Relaxed); }
                            self.counts.preflight_reject.fetch_add(1, Relaxed);
                            continue;
                        }
                        Some(true) => self.counts.preflight_fit.fetch_add(1, Relaxed),
                        None => self.counts.preflight_fallback.fetch_add(1, Relaxed),
                    };
                    if rank != 0 { self.counts.preflight_alternate.fetch_add(1, Relaxed); }
                    chosen = Some(i);
                    break;
                }
                chosen
            };
            if let Some(heap) = chosen && let Some(h) = &mut heaps[heap] {
                // During actual demotion v28 stands down below 256 MiB.
                // Keep one expensive recently undone optional move out of
                // this batch there too, using the SAME cooldown, only for
                // local 32 MiB heaps with modest free space. Mandatory
                // migrations above and nearly empty sources always proceed.
                let cool = !rebound && self.reuse_heaps && self.pace_moves
                    && v31_defer(kind, short, hint.retire_early, h.used, free, all) && v31_cool();
                // After a confirmed fall in demotion, allow one extra tidy
                // cycle to pass on a costly, recently rebuilt local source.
                // Keep the existing cooldown, space and emergency checks.
                let ordinary = (rebound || cool) && h.bytes == HEAP[kind]
                    && v28_defer(now, rebounded[kind], deferred[kind], h.used, h.bytes, free, all);
                let relief = !ordinary && can_relax && hint.recovering && kind == 1 && h.bytes == HEAP[1]
                    && h.used >= h.bytes / 3 && free <= (all / 8).max(3 * h.bytes)
                    && rebounded[kind].is_some_and(|t| now.saturating_duration_since(t) < TIDY * 6)
                    && deferred[kind].is_none_or(|t| now.saturating_duration_since(t) >= TIDY * 6);
                // Use the narrow window between sustained WDDM demotion
                // and the 256 MiB emergency boundary. Only new local
                // compactions are eligible, after migrations and preflight.
                let repeat = !ordinary && !relief && self.repeat_guard && can_relax && hint.retire_early
                    && repeated[kind] && h.bytes == HEAP[kind] && !h.spare && !h.pending
                    && h.stretches.longest >= h.bytes / 16
                    && defer_window(TIDY * 6, now, rebounded[kind], deferred[kind], h.used, h.bytes, free, all);
                if ordinary || relief || repeat {
                    repeated[kind] = false;
                    deferred[kind] = Some(now);
                    if repeat {
                        self.counts.v39_heap_defers.fetch_add(1, Relaxed);
                        continue;
                    }
                    if relief {
                        self.counts.v32_relief.fetch_add(1, Relaxed);
                        self.counts.v32_relief_bytes.fetch_add(h.used, Relaxed);
                        continue;
                    }
                    if cool { self.counts.v31_cooldowns.fetch_add(1, Relaxed); }
                    self.counts.v28_deferred.fetch_add(1, Relaxed);
                    self.counts.v28_candidate_bytes.fetch_add(h.used, Relaxed);
                    continue;
                }
                h.closing = Some(Instant::now());
                h.pending = only_free;
                if local { self.counts.v41_only_free.fetch_add(1, Relaxed); }
                if guarded { self.counts.v23_only_free.fetch_add(1, Relaxed); }
                moves.extend(h.of.iter().map(|(&at, t)| (t.clone(), if only_free { Relocate::OnlyFree { heap, at } } else { Relocate::Normal })));
            }
        }
        drop(book);
        lock(&self.moves).extend(moves);
    }

    fn pacing(&self) -> bool {
        self.pace_moves && !card::tight() && moving_window(
            self.headroom.load(Relaxed), self.last_frame.load(Relaxed), self.began.elapsed().as_millis() as u64 + 1,
        )
    }

    /// The first texture always fits a fresh frame, even when larger than the budget.
    /// Keep a deferred texture at the front. Drop expired weak references without charge.
    fn paced_moves(&self, pace: &mut MovePace) -> Vec<(Arc<Tex>, Relocate)> {
        use std::sync::atomic::Ordering::SeqCst;
        let frame = self.frames.load(SeqCst);
        pace.turn(frame);
        let mut preview = *pace;
        let limit = FRAME_MOVES[usize::from(self.short.load(Relaxed))];
        let mut moves = lock(&self.moves);
        let mut some = Vec::new();
        while let Some((weak, how)) = moves.front() {
            if let Some(t) = weak.upgrade() {
                let bytes = t.bytes();
                if !preview.fits(limit, bytes) {
                    self.counts.move_limited.fetch_add(1, Relaxed);
                    self.move_wait.store(true, SeqCst);
                    // A frame might have begun between reading its number and arming the wake.
                    if self.frames.load(SeqCst) != frame {
                        // SAFETY: our auto-reset event coalesces a concurrent signal.
                        let _ = unsafe { SetEvent(self.woken[0].0) };
                    }
                    break;
                }
                preview.add(bytes);
                some.push((t, *how));
            }
            moves.pop_front();
        }
        some
    }

    /// Some of the textures that are to move.
    fn next_moves(&self) -> Vec<(Arc<Tex>, Relocate)> {
        let (most, mut bytes) = MOVES[usize::from(self.short.load(Relaxed))];
        let mut moves = lock(&self.moves);
        let mut some = Vec::new();
        while some.len() < most
            && bytes > 0
            && let Some((t, how)) = moves.pop_front()
        {
            if let Some(t) = t.upgrade() {
                bytes = bytes.saturating_sub(t.bytes());
                some.push((t, how));
            }
        }
        some
    }

    /// Bytes of the heaps on the card, and how many of them nobody has.
    pub(super) fn memory(&self) -> (u64, u64) {
        self.memory_of(false)
    }

    /// The same of those beside it.
    pub(super) fn memory_beside(&self) -> (u64, u64) {
        self.memory_of(true)
    }

    // Sample spare, nonlocal and retiring bytes under the same lock. Never
    // count a hole twice, and never turn a pending byte into a free span.
    pub(super) fn idle_snapshot(&self, pending: &[PendingMip]) -> (u64, u64, u64) {
        let heaps = lock(&self.heaps);
        let mut spare = 0;
        let mut beside = 0;
        for h in heaps.iter().flatten().flatten() {
            if h.beside { beside += h.bytes; } else { spare += h.bytes - h.used; }
        }
        let mut retiring = 0;
        if !pending.is_empty() && beside == 0 && self.counts.failed.load(Relaxed) == 0 {
            let completed = self.completed.load(Relaxed);
            let now = Instant::now();
            for entry in pending {
                let p = entry.place;
                if now.saturating_duration_since(entry.since) > TIDY * 2 || entry.held.strong_count() == 0
                    || p.ready == u64::MAX || p.ready > completed { continue; }
                let Some(Some(h)) = heaps[p.kind].get(p.heap) else { continue };
                if h.ready == p.ready && !h.beside && !h.spare && !h.pending && h.closing.is_none()
                    && h.of.get(&p.at).is_some_and(|tex| tex.strong_count() == 0)
                {
                    retiring += p.bytes;
                }
            }
        }
        (spare, beside, retiring)
    }

    fn memory_of(&self, beside: bool) -> (u64, u64) {
        let heaps = lock(&self.heaps);
        heaps.iter().flatten().flatten().filter(|h| h.beside == beside).fold((0, 0), |(all, free), h| (all + h.bytes, free + h.bytes - h.used))
    }

    fn resident(&self, ready: u64) -> bool {
        if ready == 0 || self.completed.load(Relaxed) >= ready { return true; }
        let Some(fence) = &self.residency else { return false };
        // SAFETY: this card owns the fence. Device removal is not completion.
        let now = unsafe { fence.GetCompletedValue() };
        if now == u64::MAX { return false; }
        self.completed.fetch_max(now, Relaxed);
        now >= ready
    }

    fn reap(&self, growth: &mut Growth) {
        if growth.pending.is_some() && self.resident(growth.last) { growth.pending = None; }
    }

    fn enqueue(&self, growth: &mut Growth, heap: ID3D12Heap) -> Result<Option<(ID3D12Heap, u64)>, String> {
        let Some(fence) = &self.residency else { return Ok(None) };
        let Ok(page) = heap.cast::<ID3D12Pageable>() else { return Ok(None) };
        let token = growth.last + 1;
        // SAFETY: the sole outstanding request has its own increasing fence.
        // On refusal discard the unbacked heap before trying the original path.
        if unsafe { self.device.EnqueueMakeResident(D3D12_RESIDENCY_FLAG_DENY_OVERBUDGET, &[Some(page)], fence, token) }.is_err() {
            self.counts.v32_tex_denied.fetch_add(1, Relaxed);
            return Ok(None);
        }
        growth.last = token;
        growth.pending = Some(heap.clone());
        if !self.resident(token) {
            self.counts.v32_tex_wait.fetch_add(1, Relaxed);
            // Serialize Wait with execute() before sharing the heap. The COPY queue
            // owns first access. Other queues only see resident resources via there().
            let _guard = lock(&self.sent);
            // SAFETY: fence and heap remain live in Card, even on recording failure.
            if unsafe { self.queue.Wait(fence, token) }.is_err() {
                // A failed GPU wait cannot allow a copy to race residency.
                // SAFETY: null event waits on this thread, only on that error path.
                unsafe { fence.SetEventOnCompletion(token, HANDLE::default()) }.map_err(err("texture residency"))?;
                if !self.resident(token) { return Err("texture heap residency failed".into()); }
            }
        }
        Ok(Some((heap, token)))
    }

    fn sample(&self) -> Option<(u64, u64)> {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: a plain query into our own structure.
        unsafe { self.adapter.as_ref()?.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
        Some((limit::of(info.Budget), info.CurrentUsage))
    }

    fn safe_room(&self, size: u64) -> bool {
        self.pacing() && (!limit::beside() || self.left.load(Relaxed) >= size as i64)
            && has_margin(self.sample(), self.headroom.load(Relaxed), size, card::tight())
    }

    /// What we may have of the card's memory, and what we have.
    pub(super) fn budget(&self) -> Option<(u64, u64)> {
        let Some((room, used)) = self.sample() else {
            self.headroom.store(0, Relaxed);
            return None;
        };
        // A DXGI sample can lag a just-enqueued request. Tighten the local
        // estimates while a heap is in flight, never erase its reservation
        // or charge its bytes twice. Never wait here on an allocating thread.
        let margin = room.saturating_sub(used) as i64;
        let left = limit::left([used, room]);
        let growth = self.growth.try_lock().ok();
        if self.residency.is_some() && growth.as_ref().is_none_or(|g| g.pending.is_some()) {
            self.headroom.fetch_min(margin, Relaxed);
            self.left.fetch_min(left, Relaxed);
        } else {
            self.headroom.store(margin, Relaxed);
            self.left.store(left, Relaxed);
        }
        self.short.store(used + SHORT > room, Relaxed);
        Some((room, used))
    }

    fn chunk(&self, bytes: u64) -> Result<Arc<Chunk>, String> {
        // (Ordinary memory in the processor's caches: rows are laid out in no order the other kinds would like.)
        let props = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        let mut cpu = std::ptr::null_mut();
        // SAFETY: a plain creation, mapped for as long as it lives.
        unsafe {
            let desc = buffer_desc(bytes, D3D12_RESOURCE_FLAG_NONE);
            self.device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made).map_err(err("room for rows"))?;
            let resource = made.ok_or("no room for rows")?;
            resource.Map(0, None, Some(&mut cpu)).map_err(err("its mapping"))?;
            Ok(Arc::new(Chunk { resource, cpu: cpu as usize, bytes, taken: Mutex::new(Instant::now()) }))
        }
    }

    /// Room for rows: a buffer and where in it. `patient`: if there is none, it is waited for until the card has done some of its work. (Not by
    /// whoever has something the worker needs for that.)
    fn room(&self, bytes: u64, patient: bool) -> Result<(Arc<Chunk>, u64), String> {
        if bytes > CHUNK / 2 {
            return Ok((self.chunk(bytes)?, 0));
        }
        let mut waited = false;
        loop {
            {
                let mut room = lock(&self.room);
                room.used = Some(Instant::now());
                if let Some((chunk, taken)) = &mut room.now {
                    let at = taken.next_multiple_of(PLACEMENT);
                    if at + bytes <= chunk.bytes {
                        *taken = at + bytes;
                        return Ok((chunk.clone(), at));
                    }
                }
                room.now = None;
                let free = room.all.iter().find(|c| Arc::strong_count(c) == 1).cloned();
                // (Only for the card, and only while it has something to do.)
                let next = match free {
                    Some(c) => Some(c),
                    None if room.all.len() < CHUNKS || !patient || !self.busy() => {
                        let c = self.chunk(CHUNK)?;
                        room.all.push(c.clone());
                        Some(c)
                    }
                    None => None,
                };
                if let Some(c) = next {
                    *lock(&c.taken) = Instant::now();
                    room.now = Some((c.clone(), bytes));
                    return Ok((c, 0));
                }
            }
            if !waited {
                self.counts.waits.fetch_add(1, Relaxed);
                waited = true;
            }
            std::thread::sleep(Duration::from_micros(300));
        }
    }

    /// Whether the card, or the worker, has something of ours to do.
    fn busy(&self) -> bool {
        // SAFETY: a plain query.
        !lock(&self.jobs).is_empty() || unsafe { self.fence.GetCompletedValue() } < *lock(&self.sent)
    }

    /// Lays pieces (level, slice) of a read out for `to`. Also which of them could be.
    pub(super) fn lay(&self, to: &Tex, read: &Read<'_>, pieces: &[(u32, u32)]) -> Option<(Upload, Vec<(u32, u32)>)> {
        if self.v46_rows && let Some(key) = RowKey::new(read, pieces, to.desc.Format)
            && let Ok(Some(outcome)) = ROW_PLANS.try_with(|plans| {
                // A reentrant call or TLS teardown must be able to use the normal path.
                let mut slots = plans.try_borrow_mut().ok()?;
                let plan = &mut slots[key.slot()];
                let hit = plan.prepare(key, read.image);
                let counter = if hit { &self.counts.v46_row_hits } else { &self.counts.v46_row_misses };
                counter.fetch_add(1, Relaxed);
                Some(self.lay_rows(to, read, pieces, &plan.rows, plan.bytes, true))
            })
        {
            // A failed allocation is still a completed attempt. Never try it twice.
            return outcome;
        }
        if self.v46_rows {
            self.counts.v46_row_fallbacks.fetch_add(1, Relaxed);
        }
        let mut bytes = 0u64;
        let rows: Vec<_> = pieces.iter().map(|&(level, _)| next_rows(read.image, level - read.shift, &mut bytes)).collect();
        self.lay_rows(to, read, pieces, &rows, bytes, false)
    }

    fn lay_rows(&self, to: &Tex, read: &Read<'_>, pieces: &[(u32, u32)], rows: &[(u64, Rows)], bytes: u64, planned: bool)
        -> Option<(Upload, Vec<(u32, u32)>)>
    {
        let (chunk, at) = self.room(bytes, true).map_err(|why| self.failed(&why)).ok()?;
        // SAFETY: a stretch of a mapped buffer that is this call's alone.
        let memory = unsafe { std::slice::from_raw_parts_mut((chunk.cpu + at as usize) as *mut u8, bytes as usize) };
        let mut status = [false; PLAN_LEVELS];
        let fallback;
        let laid = if planned {
            let active = &mut status[..pieces.len()];
            read.lay_into(pieces, rows, memory, active);
            &*active
        } else {
            fallback = read.lay(pieces, rows, memory);
            &fallback[..]
        };
        let (mut parts, mut done) = (Vec::with_capacity(pieces.len()), Vec::with_capacity(pieces.len()));
        for ((&(level, slice), (from, r)), &ok) in pieces.iter().zip(rows).zip(laid) {
            if ok && let Some(part) = to.part(level, slice) {
                parts.push((part, r.footprint(to.desc.Format, at + from)));
                done.push((level, slice));
            }
        }
        Some((Upload { source: UploadSource::Rows(chunk), parts, bytes }, done))
    }

    /// Rows of nothing, for pieces whose bytes never came.
    pub(super) fn blank(&self, to: &Tex, layout: &Layout, pieces: &[(u32, u32)]) -> Option<Upload> {
        let most = pieces.iter().map(|&(level, _)| Rows::of(layout, level, PITCH).bytes()).max()?;
        let (chunk, at) = self.room(most, false).map_err(|why| self.failed(&why)).ok()?;
        // SAFETY: as in `lay`.
        unsafe { std::ptr::write_bytes((chunk.cpu + at as usize) as *mut u8, 0, most as usize) };
        let part = |&(level, slice): &(u32, u32)| Some((to.part(level, slice)?, Rows::of(layout, level, PITCH).footprint(to.desc.Format, at)));
        Some(Upload { source: UploadSource::Rows(chunk), parts: pieces.iter().filter_map(part).collect(), bytes: most })
    }

    /// The parts of two textures of one file that hold the same level of the same slice.
    pub(super) fn common(old: &Tex, new: &Tex, level: u32, slice: u32) -> Option<(u32, u32)> {
        (level >= old.held).then(|| Some((old.part(level, slice)?, new.part(level, slice)?))).flatten()
    }

    /// Asks for a texture to be filled. Those of one handle are done in the order they were asked for.
    pub(super) fn send(&self, job: Job) {
        lock(&self.jobs).push_back(job);
        // SAFETY: our event.
        let _ = unsafe { SetEvent(self.woken[0].0) };
    }

    /// Jobs for one list, those `pace` lets go.
    fn next(&self, pace: &mut Pace) -> Vec<Job> {
        let mut jobs = lock(&self.jobs);
        if jobs.is_empty() {
            return Vec::new();
        }
        // After three urgent lists the existing FIFO byte budget gets a turn.
        if pace.priority_batches < 3 && jobs.iter().any(|j| j.ahead) {
            pace.priority_batches += 1;
            let (go, wait) = jobs.drain(..).partition::<Vec<_>, _>(|j| j.ahead);
            jobs.extend(wait);
            return go;
        }
        pace.priority_batches = 0;
        pace.turn(self.frames.load(Relaxed), Instant::now());
        pace.hurried.clone_from(&lock(&self.hurried));
        let goes = pace.picks(jobs.iter().map(|j| (j.handle, j.kept.is_some(), j.uploads.iter().map(|u| u.bytes).sum::<u64>())));
        let (go, wait): (Vec<_>, Vec<_>) = jobs.drain(..).zip(goes).partition(|(_, goes)| *goes);
        jobs.extend(wait.into_iter().map(|(j, _)| j));
        go.into_iter().map(|(j, _)| j).collect()
    }

    /// A frame begins: it has bytes for finer levels again, and whatever waits for them goes.
    pub(super) fn begins(&self) {
        use std::sync::atomic::Ordering::SeqCst;
        let wake = if self.pace_moves {
            self.last_frame.store(self.began.elapsed().as_millis() as u64 + 1, Relaxed);
            self.frames.fetch_add(1, SeqCst);
            self.move_wait.swap(false, SeqCst) || wake_for_jobs(&self.jobs, &self.counts.queue_busy)
        } else {
            self.frames.fetch_add(1, Relaxed);
            !lock(&self.jobs).is_empty()
        };
        if wake {
            // SAFETY: our event.
            let _ = unsafe { SetEvent(self.woken[0].0) };
        }
    }

    /// Somebody waits for what a handle is to show: until what this gives back goes, nothing of the handle's is held for a later frame, which may begin
    /// only once the wait is over.
    pub(super) fn hurry(&self, handle: u64) -> Hurry<'_> {
        lock(&self.hurried).push(handle);
        // SAFETY: our event.
        let _ = unsafe { SetEvent(self.woken[0].0) };
        Hurry(self, handle)
    }

    /// Sends a closed list, and says which value the fence has when it is done.
    fn execute(&self, list: &ID3D12GraphicsCommandList7) -> Result<u64, String> {
        let list: ID3D12CommandList = list.cast().map_err(err("a list"))?;
        let mut sent = lock(&self.sent);
        if let Some(loader) = self.gdeflate() && let Some((fence, value)) = loader.close() {
            // SAFETY: the loader keeps the fence live. The copy fence comes
            // after every request covered by this signal, even on DS failure.
            if fence.is_none_or(|fence| unsafe { self.queue.Wait(fence, value) }.is_err()) {
                loader.wait(value);
            }
        }
        // SAFETY: a closed list of our own; whoever sends it keeps what it names until the fence has come so far.
        unsafe {
            self.queue.ExecuteCommandLists(&[Some(list)]);
            self.queue.Signal(&self.fence, *sent + 1).map_err(err("the files' signal"))?;
        }
        *sent += 1;
        self.counts.lists.fetch_add(1, Relaxed);
        Ok(*sent)
    }

    fn list(&self) -> Result<(ID3D12CommandAllocator, ID3D12GraphicsCommandList7), String> {
        // SAFETY: plain creations.
        unsafe {
            let a: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY).map_err(err("the files' allocator"))?;
            let l: ID3D12GraphicsCommandList7 = self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &a, None).map_err(err("the files' list"))?;
            Ok((a, l))
        }
    }

    /// The rows of a level (the file's) as the card has them, slice after slice without gaps. Waits for the card.
    pub(super) fn read(&self, from: &Tex, layout: &Layout, level: u32) -> Option<Vec<u8>> {
        let read = || -> Result<Vec<u8>, String> {
            let made = from.there().ok_or("no texture")?;
            let texture = &made.resource;
            let r = Rows::of(layout, level, PITCH);
            let step = r.bytes().next_multiple_of(PLACEMENT);
            let slices = tiles::slices(layout);
            let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
            let desc = buffer_desc(step * u64::from(slices), D3D12_RESOURCE_FLAG_NONE);
            let mut to: Option<ID3D12Resource> = None;
            // SAFETY: a buffer with room for every slice's rows, read when the list that fills it has run.
            unsafe {
                self.device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut to).map_err(err("a buffer to read"))?;
                let to = to.ok_or("no buffer to read")?;
                let (_allocator, list) = self.list()?;
                for slice in 0..slices {
                    let part = from.part(level, slice).ok_or("a level it does not have")?;
                    let rows = r.footprint(from.desc.Format, step * u64::from(slice));
                    list.CopyTextureRegion(&of_rows(&to, rows), 0, 0, 0, &of_part(texture, part), None);
                }
                list.Close().map_err(err("a list that reads"))?;
                let value = self.execute(&list)?;
                self.fence.SetEventOnCompletion(value, HANDLE::default()).map_err(err("the wait for a read"))?;
                let mut p = std::ptr::null_mut();
                to.Map(0, None, Some(&mut p)).map_err(err("the mapping of a read"))?;
                let mut all = Vec::with_capacity((u64::from(r.row) * u64::from(r.rows * r.depth * slices)) as usize);
                for slice in 0..slices as usize {
                    for row in 0..(r.rows * r.depth) as usize {
                        all.extend_from_slice(std::slice::from_raw_parts(p.cast::<u8>().add(slice * step as usize + row * r.pitch as usize), r.row as usize));
                    }
                }
                self.counts.read_back.fetch_add(1, Relaxed);
                Ok(all)
            }
        };
        read().map_err(|why| self.failed(&format!("read back: {why}"))).ok()
    }

    pub(super) fn line(&self) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let (all, free) = self.memory();
        let (beside, _) = self.memory_beside();
        let (heaps, small) = {
            let h = lock(&self.heaps);
            (h[1].iter().flatten().count(), h[0].iter().flatten().count())
        };
        let room = lock(&self.room).all.len();
        let storage = self.gdeflate().map_or_else(String::new, |loader| format!("; {}", loader.line()));
        format!(
            "{} textures there with {} MiB in {heaps} heaps and {small} small ones ({} MiB, {} free); {} made in {:.0} ms ({} failed); {} lists copied {} MiB in {} parts and {} \
             from older textures; {room} buffers for rows, {} waits for room; {} read back; {} moved with {} MiB, {} heaps emptied so, {} not; {} MiB of heaps beside the card; {} allocation queries reused; R14 heaps reopened={} r14_exact_holes={} r14_exact_mib={}; \
             r20_preflight={} r20_fit={} r20_reject={} r20_fallback={} r20_alternate={}; \
             r21_pace={} move_limited={} move_urgent={} rebounds={} calm_skips={} queue_busy={}; \
             v11_async_heaps={} heap_calls={} heap_us={} heap_max_us={} heap_async={} heap_fallback={} v11_reuse_heaps={} heap_saved={} heap_hits={}; v16_tighter_uploads={} v16_pending_reused={}; v18_early_packs={} v18_inner_exact={} v21_small_packs={} v22_rebound_skips={}; v23_packed={} v23_reopened={} v23_only_free={}; \
             v24_pair_pending_bytes={} v24_pair_peak_bytes={} v24_pair_total_bytes={}; v25_idle_heaps={} v25_idle_bytes={}; \
             v26_heaps={} v26_recycled_heaps={} v26_recycled_capacity_bytes={} v26_early_retired_bytes={} v26_async_busy={} v26_async_margin={}; v27_pressure_fits={} v27_pressure_upload_bytes={}; v28_deferred={} v28_candidate_bytes={}; v29_batches={} v29_partial={} v29_retired_bytes={}; \
             v30_batches={} v30_partial={} v30_retired_bytes={} v31_scouts={} v31_returns={} v31_refits={} v31_fit_bytes={} v31_cooldowns={} v34_fits={} v34_upload_bytes={}{storage}",
            n(&c.alive),
            n(&c.alive_bytes) >> 20,
            all >> 20,
            free >> 20,
            n(&c.made),
            n(&c.making) as f64 / 1000.0,
            c.failed.load(Relaxed),
            n(&c.lists),
            n(&c.uploaded) >> 20,
            n(&c.parts),
            n(&c.parts_kept),
            n(&c.waits),
            n(&c.read_back),
            n(&c.moved),
            n(&c.moved_bytes) >> 20,
            n(&c.emptied),
            n(&c.stubborn),
            beside >> 20,
            n(&self.sizes.hits),
            n(&c.reopened),
            n(&c.exact_holes),
            n(&c.exact_bytes) >> 20,
            u8::from(preflight_enabled()), n(&c.preflight_fit), n(&c.preflight_reject), n(&c.preflight_fallback), n(&c.preflight_alternate),
            u8::from(self.pace_moves), n(&c.move_limited), n(&c.move_urgent), n(&c.rebounds), n(&c.calm_skips), n(&c.queue_busy),
            u8::from(self.residency.is_some()), n(&c.heap_calls), n(&c.heap_us), n(&c.heap_max_us), n(&c.async_heaps), n(&c.async_fallbacks),
            u8::from(self.reuse_heaps), n(&c.spare_saves), n(&c.spare_hits),
            n(&c.tighter_uploads), n(&c.pending_reused), n(&c.early_packs), n(&c.inner_exact), n(&c.small_packs), n(&c.v22_rebound_skips),
            n(&c.v23_packed), n(&c.v23_reopened), n(&c.v23_only_free),
            n(&c.pairs.live), n(&c.pairs.peak), n(&c.pairs.total),
            n(&c.idle_releases), n(&c.idle_release_bytes),
            u8::from(self.recycling()), n(&c.recycled_heaps), n(&c.recycled_capacity),
            n(&c.early_retired_bytes), n(&c.async_busy), n(&c.async_margin),
            n(&c.pressure_fits), n(&c.pressure_upload_bytes),
            n(&c.v28_deferred), n(&c.v28_candidate_bytes),
            n(&c.v29_batches), n(&c.v29_partial), n(&c.v29_retired_bytes),
            n(&c.v30_batches), n(&c.v30_partial), n(&c.v30_retired_bytes),
            n(&c.v31_scouts), n(&c.v31_returns), n(&c.v31_refits), n(&c.v31_fit_bytes), n(&c.v31_cooldowns),
            n(&c.v34_fits), n(&c.v34_upload_bytes),
        )
    }
}

fn of_part(texture: &ID3D12Resource, part: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    location(texture, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: part })
}
fn of_rows(buffer: &ID3D12Resource, rows: D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> D3D12_TEXTURE_COPY_LOCATION {
    location(buffer, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows })
}
fn location(resource: &ID3D12Resource, kind: D3D12_TEXTURE_COPY_TYPE, what: D3D12_TEXTURE_COPY_LOCATION_0) -> D3D12_TEXTURE_COPY_LOCATION {
    // SAFETY: the interface's own pointer, borrowed for a call during which the caller's lives.
    let borrowed = unsafe { std::mem::transmute::<usize, ManuallyDrop<Option<ID3D12Resource>>>(resource.as_raw() as usize) };
    D3D12_TEXTURE_COPY_LOCATION { pResource: borrowed, Type: kind, Anonymous: what }
}

/// What the card is through with.
pub(super) enum Done {
    Filled(Job),
    /// The texture lies elsewhere now: whoever shows it shows that.
    Moved(Arc<Tex>),
}

/// A list on its way: the fence's value when it is done, what it does, what it was recorded with, and all it names.
struct Flight {
    value: u64,
    pair_bytes: u64,
    jobs: Vec<Job>,
    moves: Vec<(Arc<Tex>, Arc<Made>)>,
    recorded: Recorded,
    _held: Vec<Arc<Made>>,
}

type Recorded = (ID3D12CommandAllocator, ID3D12GraphicsCommandList7);

/// Records the copies of some jobs; `held`: what lists that name it need to live.
fn fill(card: &Card, list: &ID3D12GraphicsCommandList7, jobs: &[Job], held: &mut Vec<Arc<Made>>) -> u64 {
    let c = &card.counts;
    let mut pair_bytes = 0;
    for job in jobs {
        let Some(into) = job.into.for_copy() else { continue };
        // SAFETY: the list names textures and buffers the jobs and `held` hold, which are kept until it has run.
        unsafe {
            if let Some((old, parts)) = &job.kept
                && let Some(old) = old.for_copy()
            {
                // (The older one may have been filled a moment ago, in this list.)
                let b = [D3D12_GLOBAL_BARRIER {
                    SyncBefore: D3D12_BARRIER_SYNC_COPY,
                    SyncAfter: D3D12_BARRIER_SYNC_COPY,
                    AccessBefore: D3D12_BARRIER_ACCESS_COPY_DEST,
                    AccessAfter: D3D12_BARRIER_ACCESS_COPY_SOURCE,
                }];
                list.Barrier(&[D3D12_BARRIER_GROUP {
                    Type: D3D12_BARRIER_TYPE_GLOBAL,
                    NumBarriers: 1,
                    Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: b.as_ptr() },
                }]);
                for &(from, to) in parts {
                    list.CopyTextureRegion(&of_part(&into.resource, to), 0, 0, 0, &of_part(&old.resource, from), None);
                }
                c.parts_kept.fetch_add(parts.len() as u64, Relaxed);
                if !parts.is_empty() && !Arc::ptr_eq(&old, &into) {
                    pair_bytes += old.place.bytes.min(into.place.bytes);
                }
                held.push(old);
            }
            for u in &job.uploads {
                if let UploadSource::Disk(supply) = &u.source {
                    // EnqueueMakeResident orders the COPY queue only. DirectStorage
                    // must not write an unready heap. On a pending token, defer to
                    // the validated CPU repair path after the copy fence instead.
                    if let Some(loader) = card.gdeflate() && card.resident(into.place.ready) {
                        loader.send(&into.resource, supply);
                    }
                    c.uploaded.fetch_add(u.bytes, Relaxed);
                    continue;
                }
                let UploadSource::Rows(chunk) = &u.source else { unreachable!() };
                for (part, rows) in &u.parts {
                    list.CopyTextureRegion(&of_part(&into.resource, *part), 0, 0, 0, &of_rows(&chunk.resource, *rows), None);
                }
                c.parts.fetch_add(u.parts.len() as u64, Relaxed);
                c.uploaded.fetch_add(u.bytes, Relaxed);
            }
        }
        held.push(into);
    }
    pair_bytes
}

/// See [`Card::hurry`].
pub(super) struct Hurry<'a>(&'a Card, u64);

impl Drop for Hurry<'_> {
    fn drop(&mut self) {
        let mut all = lock(&self.0.hurried);
        if let Some(at) = all.iter().position(|&h| h == self.1) {
            all.swap_remove(at);
        }
    }
}

/// How many of a frame's bytes for finer levels are spent ([`FINER_A_FRAME`]).
#[derive(Default)]
struct Pace {
    priority_batches: u8,
    frame: u64,
    since: Option<Instant>,
    spent: u64,
    /// Handles nothing is held of ([`Card::hurry`]).
    hurried: Vec<u64>,
}

impl Pace {
    /// Everything may be spent again once another frame began, or none did for a while.
    fn turn(&mut self, frame: u64, now: Instant) {
        if self.frame != frame || self.since.is_none_or(|t| now.duration_since(t) >= FRAME_MOST) {
            (self.frame, self.since, self.spent) = (frame, Some(now), 0);
        }
    }

    /// Which of the waiting jobs go in one list; of each its handle, whether it makes a texture finer that is shown already, and its bytes. One that
    /// shows a texture for the first time always goes. Of the finer ones as many go as the frame has bytes for, and one at least; the others wait, and
    /// with them what was asked for later for the same handles. What somebody waits for is not held ([`Card::hurry`]).
    fn picks(&mut self, jobs: impl Iterator<Item = (u64, bool, u64)>) -> Vec<bool> {
        // Only pace upgrades. First use, urgent requests and per-handle
        // ordering keep their existing priority, including under pressure.
        let limit = FINER_A_FRAME.min([48, 36, 24, 16, 8][card::upload_tier()] << 20);
        self.picks_with_limit(jobs, limit)
    }

    fn picks_with_limit(&mut self, jobs: impl Iterator<Item = (u64, bool, u64)>, limit: u64) -> Vec<bool> {
        let (mut waiting, mut list) = (Vec::new(), 0);
        jobs.map(|(handle, finer, bytes)| {
            if list >= AT_ONCE || waiting.contains(&handle) {
                return false;
            }
            if finer && bytes > 0 && self.spent > 0 && self.spent + bytes > limit && !self.hurried.contains(&handle) {
                waiting.push(handle);
                return false;
            }
            self.spent += if finer { bytes } else { 0 };
            list += bytes;
            true
        })
        .collect()
    }
}

fn moving_window(headroom: i64, last_frame: u64, now: u64) -> bool {
    headroom >= URGENT && last_frame != 0 && now.saturating_sub(last_frame) < FRAME_MOST.as_millis() as u64
}

// The worker may be selecting uploads inside the mutex. A redundant signal is
// harmless, and is preferable to making the frame wait for the queue.
fn wake_for_jobs(jobs: &Mutex<VecDeque<Job>>, busy: &AtomicU64) -> bool {
    match jobs.try_lock() {
        Ok(jobs) => !jobs.is_empty(),
        Err(_) => {
            busy.fetch_add(1, Relaxed);
            true
        }
    }
}

#[derive(Default, Clone, Copy)]
struct MovePace {
    frame: u64,
    count: usize,
    bytes: u64,
}

impl MovePace {
    fn turn(&mut self, frame: u64) {
        if self.frame != frame { *self = Self { frame, ..Self::default() }; }
    }

    fn fits(&self, (count, bytes): (usize, u64), next: u64) -> bool {
        self.count < count && (self.count == 0 || self.bytes.saturating_add(next) <= bytes)
    }

    fn add(&mut self, bytes: u64) {
        self.count += 1;
        self.bytes += bytes;
    }
}

/// The thread that sends textures to the card and says when they are there.
#[derive(Default)]
pub(super) struct Worker {
    pace: Pace,
    move_pace: MovePace,
    flights: VecDeque<Flight>,
    mended: Vec<(u64, Arc<Tex>)>,
    idle: Vec<Recorded>,
    tidied: Option<Instant>,
}

impl Worker {
    // Made::drop enqueues only fully unreferenced slots. Never inspect a flight,
    // change the order of publication or wait on a fence to recycle a slot.
    fn retire(card: &Card, graves: Vec<(ID3D12Resource, Place)>) -> u64 {
        let mut bytes = 0;
        for (resource, place) in graves {
            drop(resource);
            card.give(place);
            bytes += place.bytes;
            card.counts.alive.fetch_sub(1, Relaxed);
            card.counts.alive_bytes.fetch_sub(place.bytes, Relaxed);
        }
        bytes
    }

    // Under sustained pressure, a burst of tiny drops can fill the whole
    // early batch while detached large placements wait behind it. Exchange
    // at most 1/8 of that batch, within the same heap class. Never touch
    // live resources or flights. The rest still drains at the end of turn.
    fn prioritize_retired(card: &Card, q: &mut [(ID3D12Resource, Place)], remaining: usize) {
        let quota = (q.len() - remaining).min(EARLY_RETIRE) / 8;
        if remaining == 0 || quota == 0 { return; }
        card.counts.v44_partial.fetch_add(1, Relaxed);
        // The refit path can own heaps first. Never wait here or perform a
        // driver call under these locks. An unavailable snapshot is a no-op.
        let Ok(heaps) = card.heaps.try_lock() else { return };
        let completed = card.completed.load(Relaxed);
        let open = |p: Place| p.kind == 1 && p.ready != u64::MAX && p.ready <= completed
            && heaps[1].get(p.heap).and_then(Option::as_ref).is_some_and(|h| {
                !h.beside && !h.spare && !h.pending && h.closing.is_none()
                    && h.bytes == HEAP[1] && h.ready == p.ready && h.of.contains_key(&p.at)
            });
        let (older, batch) = q.split_at_mut(remaining);
        let mut next = batch.iter_mut().filter(|(_, p)| p.bytes <= (256 << 10) && open(*p));
        let (mut count, mut large, mut small) = (0usize, 0u64, 0u64);
        for item in older.iter_mut().rev().take(EARLY_RETIRE * 2) {
            if item.1.bytes < (1 << 20) || large + item.1.bytes > HEAP[1] || !open(item.1) { continue; }
            let Some(replaced) = next.next() else { break };
            large += item.1.bytes;
            small += replaced.1.bytes;
            std::mem::swap(item, replaced);
            count += 1;
            if count == quota { break; }
        }
        if count > 0 {
            card.counts.v44_promoted.fetch_add(count as u64, Relaxed);
            card.counts.v44_promoted_bytes.fetch_add(large, Relaxed);
            card.counts.v44_postponed_bytes.fetch_add(small, Relaxed);
        }
    }

    fn recycle_before(card: &Card, first: bool, left: usize, relief: impl FnOnce() -> super::governor::Hint) -> usize {
        if left == 0 || !card.recycling() { return 0; }
        let Ok(mut q) = card.graves.try_lock() else { return 0 };
        if q.is_empty() { return 0; }
        // Preserve the v2.6 first-batch path. In v3.0 a confirmed low-margin
        // pair can open the same path as v2.9 before sustained demotion. One
        // shared cap across both lists. No wait or drop under this lock.
        let original = first && card.short.load(Relaxed) && q.len() <= EARLY_RETIRE;
        let hint = if original { Default::default() } else { relief() };
        if !original && !hint.retire_early && !hint.retire_lead { return 0; }
        let remaining = q.len().saturating_sub(left.min(EARLY_RETIRE));
        if hint.priority_retire { Self::prioritize_retired(card, &mut q, remaining); }
        let graves = if remaining == 0 { std::mem::take(&mut *q) } else { q.split_off(remaining) };
        drop(q);
        let count = graves.len();
        let bytes = Self::retire(card, graves);
        card.counts.early_retired_bytes.fetch_add(bytes, Relaxed);
        if hint.retire_early {
            card.counts.v29_batches.fetch_add(1, Relaxed);
            card.counts.v29_retired_bytes.fetch_add(bytes, Relaxed);
            if remaining != 0 { card.counts.v29_partial.fetch_add(1, Relaxed); }
        } else if hint.retire_lead {
            card.counts.v30_batches.fetch_add(1, Relaxed);
            card.counts.v30_retired_bytes.fetch_add(bytes, Relaxed);
            if remaining != 0 { card.counts.v30_partial.fetch_add(1, Relaxed); }
        }
        count
    }

    fn recycle(card: &Card) {
        let graves = std::mem::take(&mut *lock(&card.graves));
        Self::retire(card, graves);
    }

    /// Sends what is to be sent, and gives `done` every job the card is through with, in their order. Whether it tidied up.
    pub(super) fn turn(&mut self, card: &Card, done: &mut dyn FnMut(Done)) -> bool {
        if let Ok(mut growth) = card.growth.try_lock() { card.reap(&mut growth); }
        let mut first = true;
        let mut early_left = EARLY_RETIRE;
        loop {
            let jobs = card.next(&mut self.pace);
            if jobs.is_empty() {
                break;
            }
            if early_left != 0 {
                let retired = Self::recycle_before(card, first, early_left, super::governor::hint);
                early_left = if first { early_left - retired } else { 0 };
                first = false;
            }
            // (What cannot be sent is over as well: its handle must not wait for it.)
            let mut held = Vec::new();
            let mut pair_bytes = 0;
            match self.record(card, |list| pair_bytes = fill(card, list, &jobs, &mut held)) {
                Ok((value, recorded)) => {
                    card.counts.pairs.submitted(pair_bytes);
                    self.flights.push_back(Flight { value, pair_bytes, jobs, moves: Vec::new(), recorded, _held: held });
                }
                Err(why) => {
                    card.failed(&why);
                    if let Some(loader) = card.gdeflate() {
                        loader.drain();
                        for job in &jobs {
                            if !job.uploads.is_empty() || job.kept.is_some() { job.into.fail_upload(); }
                            job.into.stream_pending.store(false, Relaxed);
                        }
                    }
                    self.land(card, u64::MAX, done);
                    jobs.into_iter().for_each(|j| done(Done::Filled(j)));
                }
            }
        }
        if self.flights.len() < 2 {
            self.moves(card);
        }
        // SAFETY: a plain query. (A card that is gone says it is through with everything.)
        let reached = unsafe { card.fence.GetCompletedValue() };
        self.land(card, reached, done);
        Self::recycle(card);
        let tidy = self.tidied.is_none_or(|t| t.elapsed() >= TIDY);
        if tidy {
            self.tidied = Some(Instant::now());
            Self::tidy(card);
        }
        tidy
    }

    /// Whether the card has nothing to do for us.
    #[cfg(test)]
    pub(super) fn idle(&self, card: &Card) -> bool {
        self.flights.is_empty() && lock(&card.jobs).is_empty() && lock(&card.moves).is_empty()
    }

    /// Sends some textures to other places.
    fn moves(&mut self, card: &Card) {
        let paced = card.pacing();
        let some = if paced { card.paced_moves(&mut self.move_pace) } else { card.next_moves() };
        if !some.is_empty() && card.pace_moves && !paced && (card.headroom.load(Relaxed) < URGENT || card::tight()) {
            card.counts.move_urgent.fetch_add(1, Relaxed);
        }
        if some.is_empty() {
            return;
        }
        // (Copies of whole textures nobody writes. What was in their places before is of no interest.)
        let (mut moves, mut held) = (Vec::with_capacity(some.len()), Vec::with_capacity(some.len()));
        for (t, how) in some {
            if t.stream_pending.load(Relaxed) {
                lock(&card.moves).push_back((Arc::downgrade(&t), how));
                continue;
            }
            let Some(old) = t.there() else { continue };
            let p = old.place;
            if let Relocate::OnlyFree { heap, at } = how {
                // A previous miss may have reopened this heap, or a stale view may still hold a previous location.
                if (p.heap, p.at) != (heap, at) {
                    continue;
                }
                let mut heaps = lock(&card.heaps);
                let Some(h) = heaps[p.kind][p.heap].as_mut().filter(|h| h.closing.is_some()) else { continue };
                h.pending = false;
            }
            let only_free = matches!(how, Relocate::OnlyFree { .. });
            if let Some(new) = t.make(if only_free { Allocation::OnlyFree } else { Allocation::Move }) {
                if paced { self.move_pace.add(p.bytes); }
                held.push(old);
                moves.push((t, new));
            } else if only_free && let Some(h) = &mut lock(&card.heaps)[p.kind][p.heap] {
                // Keep the original texture. Its heap can immediately serve incoming uploads.
                h.closing = None;
                h.rests = Some(Instant::now());
                card.counts.stubborn.fetch_add(1, Relaxed);
            }
        }
        if moves.is_empty() {
            return;
        }
        // SAFETY: two textures of one description each; both are held until the list has run.
        let copies = |list: &ID3D12GraphicsCommandList7| held.iter().zip(&moves).for_each(|(old, (_, new))| unsafe { list.CopyResource(&new.resource, &old.resource) });
        match self.record(card, copies) {
            Ok((value, recorded)) => self.flights.push_back(Flight { value, pair_bytes: 0, jobs: Vec::new(), moves, recorded, _held: held }),
            Err(why) => card.failed(&why),
        }
    }

    /// Everything until the fence's value `reached` is done.
    fn land(&mut self, card: &Card, reached: u64, done: &mut dyn FnMut(Done)) {
        while let Some(f) = self.flights.front() {
            if f.value > reached {
                break;
            }
            if reached == u64::MAX {
                // SAFETY: our fence; without an event the call returns when it has come so far.
                let _ = unsafe { card.fence.SetEventOnCompletion(f.value, HANDLE::default()) };
            }
            let f = self.flights.pop_front().expect("just seen");
            card.counts.pairs.retired(f.pair_bytes);
            if card.gdeflate().is_some() {
                for job in &f.jobs { self.proven(card, job, f.value); }
                self.mended.retain(|(until, _)| *until > f.value);
            }
            f.jobs.into_iter().for_each(|j| done(Done::Filled(j)));
            for (t, new) in f.moves {
                card.counts.moved.fetch_add(1, Relaxed);
                card.counts.moved_bytes.fetch_add(new.place.bytes, Relaxed);
                *lock(&t.made) = Stand::There(new);
                done(Done::Moved(t));
            }
            self.idle.push(f.recorded);
        }
    }

    /// Before anybody hears that a texture is filled: whether what DirectStorage was to bring is there. If not, the processor unpacks it, and this
    /// thread waits for the copy. Whoever took levels from such a texture in a list up to then takes them again. `value`: the list's.
    fn proven(&mut self, card: &Card, job: &Job, value: u64) {
        let Some(loader) = card.gdeflate.get() else { return };
        let supply = job.uploads.iter().find_map(|u| match &u.source {
            UploadSource::Disk(s) => lock(s).take(),
            UploadSource::Rows(_) => None,
        });
        if supply.is_some() {
            job.into.stream_pending.store(false, Relaxed);
        }
        let failed = supply.filter(|_| !job.into.upload_failed()).filter(|s| !matches!(loader.settled(s), Came::Ready));
        let stale = job.kept.as_ref().is_some_and(|(old, parts)| {
            !parts.is_empty() && (old.upload_failed() || self.mended.iter().any(|(until, t)| value <= *until && Arc::ptr_eq(t, old)))
        });
        if failed.is_none() && !stale {
            return;
        }
        if let Err(why) = self.mend(card, job, failed.as_ref()) {
            card.failed(&format!("of the cache on the disk: {why}"));
            job.into.fail_upload();
        }
        let until = *lock(&card.sent);
        self.mended.push((until, job.into.clone()));
    }

    fn mend(&mut self, card: &Card, job: &Job, supply: Option<&Supply>) -> Result<(), String> {
        let into = job.into.there().ok_or("there is no texture")?;
        let old = match job.kept.as_ref().filter(|(_, parts)| !parts.is_empty()) {
            Some((old, parts)) => Some((old.there().ok_or("the one before it failed")?, parts)),
            None => None,
        };
        let mut all = Vec::new();
        if let (Some(loader), Some(supply)) = (card.gdeflate.get(), supply) {
            for (p, raw) in loader.unpacked(supply)? {
                let (chunk, at) = card.room(p.rows.bytes(), false)?;
                // SAFETY: a stretch of a mapped buffer that is this call's alone, and no shorter than the rows.
                unsafe { std::ptr::copy_nonoverlapping(raw.as_ptr(), (chunk.cpu + at as usize) as *mut u8, raw.len().min(p.rows.bytes() as usize)) };
                all.push((p.part, p.rows.footprint(job.into.desc.Format, at), chunk));
            }
        }
        // SAFETY: the textures and buffers are held until the list has run, which is waited for.
        let copies = |list: &ID3D12GraphicsCommandList7| unsafe {
            if let Some((old, parts)) = &old {
                for &(from, to) in *parts {
                    list.CopyTextureRegion(&of_part(&into.resource, to), 0, 0, 0, &of_part(&old.resource, from), None);
                }
            }
            for (part, rows, chunk) in &all {
                list.CopyTextureRegion(&of_part(&into.resource, *part), 0, 0, 0, &of_rows(&chunk.resource, *rows), None);
            }
        };
        let (value, recorded) = self.record(card, copies)?;
        // SAFETY: our fence; without an event the call returns when it has come so far.
        if unsafe { card.fence.SetEventOnCompletion(value, HANDLE::default()) }.is_err() {
            // SAFETY: retain all repair buffers if event registration failed.
            while unsafe { card.fence.GetCompletedValue() } < value {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.idle.push(recorded);
        Ok(())
    }


    fn record(&mut self, card: &Card, what: impl FnOnce(&ID3D12GraphicsCommandList7)) -> Result<(u64, Recorded), String> {
        // SAFETY: a list of our own whose last run is over.
        unsafe {
            let (allocator, list) = match self.idle.pop() {
                Some((a, l)) => {
                    a.Reset().map_err(err("the files' allocator again"))?;
                    l.Reset(&a, None).map_err(err("the files' list again"))?;
                    (a, l)
                }
                None => card.list()?,
            };
            what(&list);
            list.Close().map_err(err("the files' list"))?;
            Ok((card.execute(&list)?, (allocator, list)))
        }
    }

    /// Gives back what nobody has used for a while.
    fn tidy(card: &Card) {
        let hint = super::governor::hint();
        Self::tidy_policy(card, card.reuse_heaps && !hint.pressure && card.safe_room(0), hint);
    }

    #[cfg(test)]
    fn tidy_with(card: &Card, protect: bool) {
        Self::tidy_policy(card, protect, Default::default());
    }

    fn tidy_policy(card: &Card, protect: bool, hint: super::governor::Hint) {
        let mut gone = Vec::new();
        let short = card.short.load(Relaxed) || hint.urgent;
        // Limit normal worker-side destruction only. A refusal always goes
        // through empties() or again(), which release all empty heaps immediately.
        let mut left = if short && card.pacing() { RELEASE_STEP } else { u64::MAX };
        let mut heaps = lock(&card.heaps);
        // At most one extra cold heap per size per normal retention period.
        // Do not accelerate any size recently reallocated after compaction.
        let now = Instant::now();
        let cooling = [0, 1].map(|kind| hint.idle_guard && heaps.calm(kind, now));
        let Heaps { all, compacted, idle_released, .. } = &mut *heaps;
        for (kind, group) in all.iter_mut().enumerate() {
            // At most one extra local empty heap of each normal size (36 MiB
            // combined), only until its original five-second idle deadline.
            let mut saved = group.iter().flatten().any(|h| h.spare);
            for slot in group.iter_mut() {
                let Some(h) = slot.as_mut() else { continue };
                let Some(since) = h.empty else { continue };
                let expired = since.elapsed() >= KEPT;
                let keep = !short && h.closing.is_none() && !h.spare && !expired;
                let save = !keep && protect && !expired && !h.beside && h.bytes == HEAP[kind]
                    && (h.spare || !saved) && card.resident(h.ready);
                let early = hint.idle_guard && (keep || save) && left != 0 && !cooling[kind]
                    && idle_released[kind].is_none_or(|t| now.saturating_duration_since(t) >= KEPT)
                    && now.saturating_duration_since(since) >= TIDY * 2
                    && !h.beside && h.bytes == HEAP[kind] && h.closing.is_none() && !h.pending
                    && h.used == 0 && h.of.is_empty() && (save || card.resident(h.ready));
                if (keep || save) && !early {
                    if save && !h.spare {
                        card.counts.spare_saves.fetch_add(1, Relaxed);
                        if h.closing.is_some() { card.counts.emptied.fetch_add(1, Relaxed); }
                        (h.spare, h.closing, h.pending) = (true, None, false);
                        saved = true;
                    }
                    continue;
                }
                if left == 0 && !h.spare { continue; }
                if let Some(h) = slot.take() {
                    if early {
                        idle_released[kind] = Some(now);
                        card.counts.idle_releases.fetch_add(1, Relaxed);
                        card.counts.idle_release_bytes.fetch_add(h.bytes, Relaxed);
                    }
                    if h.closing.is_some() {
                        card.counts.emptied.fetch_add(1, Relaxed);
                        if card.pace_moves && !h.beside && h.bytes == HEAP[kind] {
                            compacted[kind] = Some(Instant::now());
                        }
                    }
                    left = left.saturating_sub(h.bytes);
                    gone.push(h);
                }
            }
        }
        drop(heaps);
        card.choose();
        let chunks = {
            let mut room = lock(&card.room);
            if room.used.is_some_and(|u| u.elapsed() >= KEPT) {
                room.now = None;
            }
            // (Rows go into the first that is free, so it is the last ones that rest.)
            let mut spare = room.all.len().saturating_sub(CHUNKS_KEPT);
            let mut gone = Vec::new();
            for n in (0..room.all.len()).rev() {
                let c = &room.all[n];
                if spare > 0 && Arc::strong_count(c) == 1 && lock(&c.taken).elapsed() >= CHUNK_RESTS {
                    gone.push(room.all.remove(n));
                    spare -= 1;
                }
            }
            gone
        };
        // (Outside the locks: it takes a while.)
        drop((gone, chunks));
    }

    /// Sleeps until there is something to do.
    pub(super) fn wait(&self, card: &Card) {
        if let Some(f) = self.flights.front() {
            // SAFETY: our fence and event.
            let _ = unsafe { card.fence.SetEventOnCompletion(f.value, card.woken[1].0) };
        }
        // SAFETY: our events.
        unsafe { WaitForMultipleObjects(&[card.woken[0].0, card.woken[1].0], false, NAP.as_millis() as u32) };
    }
}

#[cfg(test)]
mod tests {
    use super::super::files_tiles::tests::{described, painted};
    use super::super::testgpu::Gpu;
    use super::*;

    #[test]
    fn v46_rows_reuse_geometry_but_read_every_new_pixel() {
        let l = tiles::layout(&described(3, 512, 256, 1, 10, 98)).unwrap();
        let mut plan = RowPlan::default();
        let mut previous = Vec::new();
        for seed in [11, 12] {
            let (tiled, _) = painted(&l, seed);
            let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
            let (pieces, partial) = read.pieces((0, l.desc.mips));
            assert!(!partial);
            let key = RowKey::new(&read, &pieces, DXGI_FORMAT_BC7_UNORM).unwrap();
            assert_eq!(plan.prepare(key, &l), seed == 12);
            let mut size = 0u64;
            let rows: Vec<_> = pieces.iter().map(|&(level, _)| {
                let r = Rows::of(&l, level, PITCH);
                let from = size.next_multiple_of(PLACEMENT);
                size = from + r.bytes();
                (from, r)
            }).collect();
            assert_eq!(plan.rows, rows);
            assert_eq!(plan.bytes, size);
            let mut expected = vec![0x4a; size as usize];
            let mut actual = expected.clone();
            let ok = read.lay(&pieces, &rows, &mut expected);
            let mut status = [false; PLAN_LEVELS];
            read.lay_into(&pieces, &plan.rows, &mut actual, &mut status[..pieces.len()]);
            assert!(ok.iter().all(|&b| b));
            assert_eq!(&status[..pieces.len()], &ok[..]);
            assert!(actual == expected && actual != previous);
            // A short destination must still fail, including after a plan hit.
            read.lay_into(&pieces, &plan.rows, &mut [], &mut status[..pieces.len()]);
            assert!(status[..pieces.len()].iter().all(|&b| !b));
            previous = actual;
        }
    }

    #[test]
    fn v46_rows_check_format_level_dimensions_and_slice() {
        let mut l = tiles::layout(&described(3, 512, 256, 1, 10, 98)).unwrap();
        let read = Read { bytes: &[], offset: 0, image: &l, shift: 0 };
        let fmt = DXGI_FORMAT_BC7_UNORM;
        let mut plan = RowPlan::default();
        let key = RowKey::new(&read, &[(0, 0), (1, 0)], fmt).unwrap();
        assert!(!plan.prepare(key, &l));
        assert!(plan.prepare(key, &l));
        assert!(!plan.prepare(RowKey { format: DXGI_FORMAT_BC7_UNORM_SRGB, ..key }, &l));
        assert!(!plan.prepare(key, &l));
        assert!(!plan.prepare(RowKey::new(&read, &[(1, 0), (2, 0)], fmt).unwrap(), &l));
        assert!(!plan.prepare(RowKey::new(&read, &[(1, 0)], fmt).unwrap(), &l));
        assert!(RowKey::new(&read, &[], fmt).is_none());
        assert!(RowKey::new(&read, &[(1, 0), (3, 0)], fmt).is_none());
        assert!(RowKey::new(&read, &[(0, 1)], fmt).is_none());
        assert!(RowKey::new(&Read { shift: 1, ..read }, &[(1, 0)], fmt).is_none());
        for k in [described(3, 256, 256, 3, 9, 71), described(4, 64, 64, 32, 7, 28)] {
            let other = tiles::layout(&k).unwrap();
            assert!(RowKey::new(&Read { image: &other, ..read }, &[(0, 0)], fmt).is_none());
        }
        // Even a clipped level with the same descriptor must get new footprints.
        assert!(!plan.prepare(key, &l));
        l.mips[1].height -= 1;
        assert!(!plan.prepare(key, &l));
        assert_eq!(plan.rows[1].1, Rows::of(&l, 1, PITCH));
    }

    #[test]
    fn v24_copy_pairs_follow_submitted_flights() {
        let pairs = PendingPairs::default();
        pairs.submitted(4096);
        pairs.submitted(8192);
        pairs.retired(4096);
        pairs.submitted(0);
        pairs.retired(0);
        assert_eq!(pairs.live.load(Relaxed), 8192);
        assert_eq!(pairs.completed.load(Relaxed), 4096);
        pairs.retired(8192);
        pairs.submitted(4096);
        pairs.retired(4096);
        assert_eq!(pairs.live.load(Relaxed), 0);
        assert_eq!(pairs.peak.load(Relaxed), 12288);
        assert_eq!(pairs.total.load(Relaxed), 16384);
        assert_eq!(pairs.completed.load(Relaxed), 16384);
    }

    // Exercise both Texture memory settings without changing the environment
    // of another test. Card::new only registers a Weak for emergency cleanup.
    fn v16_card(device: &ID3D12Device, adaptive: bool) -> Arc<Card> {
        let mut card = Arc::into_inner(Card::new(device).unwrap()).unwrap();
        card.reuse_heaps = adaptive;
        Arc::new(card)
    }


    #[test]
    fn v31_mip_reasons_and_block_aligned_views() {
        let Some(gpu) = Gpu::get() else { return };
        let mut inner = Arc::into_inner(Card::new(&gpu.device).unwrap()).unwrap();
        inner.broken_blocks = false;
        let card = Arc::new(inner);
        let bc = described(3, 16, 16, 1, 5, 98);
        let layout = tiles::layout(&bc).unwrap();
        let base = Tex::new(&card, &bc, &layout, 0);
        let previous = Tex::new(&card, &bc, &layout, 3);
        let wanted = Tex::new(&card, &bc, &layout, 4);
        assert_eq!((previous.base, wanted.base), (0, 0));
        assert_eq!(base.tail_footprint(&wanted), Err(TailMiss::Layout));
        assert_eq!(previous.tail_footprint(&wanted), Err(TailMiss::NotPlaced));
        assert!(previous.there().is_some());
        assert_eq!(previous.tail_footprint(&wanted), Ok(previous.bytes()));
        let held = lock(&previous.made);
        assert_eq!(previous.tail_footprint(&wanted), Err(TailMiss::Busy));
        drop(held);
        let large = described(3, 512, 512, 1, 5, 28);
        let ll = tiles::layout(&large).unwrap();
        let full = Tex::new(&card, &large, &ll, 0);
        let half = Tex::new(&card, &large, &ll, 1);
        assert!(full.there().is_some());
        assert_eq!(full.tail_footprint(&half), Err(TailMiss::UnknownSize));
        assert!(half.there().is_some());
        assert_eq!(full.tail_footprint(&half), Err(TailMiss::WouldPinMore));
        card.counts.failed.store(1, Relaxed);
        assert_eq!(previous.tail_footprint(&wanted), Err(TailMiss::Failed));
        drop((base, previous, wanted, full, half));
        Worker::recycle(&card);
        card.empties();
    }

    #[test]
    fn v31_pressure_avoids_only_expensive_repeated_copies() {
        let n = HEAP[1];
        assert!(v31_defer(1, true, true, n / 2, 2 * n, 24 * n));
        assert!(!v31_defer(1, true, false, n / 2, 2 * n, 24 * n));
        assert!(!v31_defer(1, false, true, n / 2, 2 * n, 24 * n));
        assert!(!v31_defer(0, true, true, n / 2, 2 * n, 24 * n));
        assert!(!v31_defer(1, true, true, n / 4, 2 * n, 24 * n));
        assert!(!v31_defer(1, true, true, n / 2, 3 * n, 24 * n));
    }

    #[test]
    fn v32_run_respects_holes_heap_boundaries_and_retirement_cap() {
        let span = |heap, begin, end| RetiredSpan { heap, begin, end, index: 0 };
        // A shared free hole must be counted exactly once.
        let pair = [span(1, 6, 12), span(1, 0, 9)];
        assert_eq!(v32_run(&mut pair.clone(), 12), Some((0, 2)));
        assert_eq!(v32_run(&mut pair.clone(), 13), None);
        assert_eq!(v32_run(&mut [span(0, 0, 2), span(1, 2, 4)], 4), None);
        assert_eq!(v32_run(&mut [span(1, 0, 2), span(1, 3, 5)], 4), None);
        let mut row = [0, 1, 2, 3, 4].map(|i| span(0, i, i + 1));
        assert_eq!(v32_run(&mut row, 5), None);
        assert_eq!(v32_run(&mut row, 4), Some((0, 4)));
        assert_eq!(v32_run(&mut [span(1, 0, 2), span(1, 2, 4), span(1, 4, 6),
            span(2, 0, 3), span(2, 3, 6)], 6), Some((3, 2)));
    }

    #[test]
    fn v32_cluster_keeps_live_and_pending_placements_and_reuses_only_dropped_neighbours() {
        let Some(gpu) = Gpu::get() else { panic!("v32 cluster requires a D3D12 test device") };
        for active in [false, true] {
            let card = v16_card(&gpu.device, true);
            card.recycle_heaps.set(true).unwrap();
            let key = described(3, 1024, 1024, 1, 1, 28);
            let layout = tiles::layout(&key).unwrap();
            let texture = || Tex::new(&card, &key, &layout, 0).there().unwrap();
            let a = texture();
            let b = texture();
            let live = texture();
            let p = a.place;
            assert_eq!(p.at + p.bytes, b.place.at);
            assert_eq!(live.place.heap, p.heap);
            let take = |n, how| card.take_signalled(1, n, &Weak::new(), how, true, 2, super::super::governor::Hint {
                guard_growth: true, pack_local: true, cluster: active, ..Default::default()
            }).unwrap().map(|(_, p)| p);
            let fill = take(HEAP[1] - live.place.at - live.place.bytes, Allocation::Upload).unwrap();
            let need = p.bytes + b.place.bytes;
            let in_list = b.clone();
            drop(b);
            drop(a);
            assert!(card.reclaimable(&lock(&card.heaps), 1, need, true).is_none());
            drop(in_list);
            assert!(take(need, Allocation::OnlyFree).is_none());
            {
                let mut heaps = lock(&card.heaps);
                let held = lock(&card.graves);
                assert_eq!(held.len(), 2);
                assert!(card.reclaimable(&heaps, 1, need, true).is_none());
                drop(held);
                heaps[1][p.heap].as_mut().unwrap().pending = true;
                assert!(card.reclaimable(&heaps, 1, need, true).is_none());
                heaps[1][p.heap].as_mut().unwrap().pending = false;
                let ready = heaps[1][p.heap].as_ref().unwrap().ready;
                heaps[1][p.heap].as_mut().unwrap().ready = u64::MAX;
                assert!(card.reclaimable(&heaps, 1, need, true).is_none());
                heaps[1][p.heap].as_mut().unwrap().ready = ready;
                assert!(card.reclaimable(&heaps, 1, need + 1, true).is_none());
            }
            let placed = take(need, Allocation::Upload).unwrap();
            let used = active && v31_refit();
            assert_eq!(placed.heap == p.heap, used);
            if used { assert_eq!(placed.at, p.at); assert!(placed.at + need <= live.place.at); }
            assert_eq!(card.counts.v32_fits.load(Relaxed), u64::from(used));
            assert_eq!(card.counts.v32_slots.load(Relaxed), 2 * u64::from(used));
            assert_eq!(card.counts.heap_calls.load(Relaxed), if used { 1 } else { 2 });
            println!("v32 cluster={active} reused={used} allocation_mib={}", card.memory().0 >> 20);
            card.give(fill);
            card.give(placed);
            drop(live);
            Worker::recycle(&card);
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v36_small_refit_requires_a_miss_demotion_and_final_release() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        for (demoted, how) in [(false, Allocation::Upload), (true, Allocation::Move), (true, Allocation::Upload)] {
            let card = v16_card(&gpu.device, true);
            card.recycle_heaps.set(true).unwrap();
            let key = described(3, 64, 64, 1, 1, 28);
            let layout = tiles::layout(&key).unwrap();
            let original = Tex::new(&card, &key, &layout, 0).there().unwrap();
            let p = original.place;
            assert_eq!(p.kind, 0, "test requires small-alignment placement");
            let probes = std::cell::Cell::new(0u32);
            let take = |n, request| card.take_with_late_hint(0, n, &Weak::new(), request, true, 2, Default::default(), || {
                probes.set(probes.get() + 1);
                super::super::governor::Hint { mid_trim: demoted, ..Default::default() }
            }).unwrap().map(|(_, p)| p);
            let live = take(HEAP[0] - p.bytes, Allocation::Upload).unwrap();
            assert_eq!(live.heap, p.heap);
            assert_eq!(probes.get(), 0);
            let held = original.clone();
            drop(original);
            assert!(card.reclaimable(&lock(&card.heaps), 0, p.bytes, false).is_none());
            drop(held);
            assert!(take(p.bytes, Allocation::OnlyFree).is_none());
            assert_eq!(probes.get(), 0);
            {
                let mut heaps = lock(&card.heaps);
                let busy = lock(&card.graves);
                assert_eq!(busy.len(), 1);
                assert!(card.reclaimable(&heaps, 0, p.bytes, false).is_none());
                drop(busy);
                heaps[0][p.heap].as_mut().unwrap().pending = true;
                assert!(card.reclaimable(&heaps, 0, p.bytes, false).is_none());
                heaps[0][p.heap].as_mut().unwrap().pending = false;
                heaps[0][p.heap].as_mut().unwrap().ready = u64::MAX;
                assert!(card.reclaimable(&heaps, 0, p.bytes, false).is_none());
                heaps[0][p.heap].as_mut().unwrap().ready = p.ready;
                assert!(card.reclaimable(&heaps, 0, p.bytes + 1, false).is_none());
            }
            let placed = take(p.bytes, how).unwrap();
            let check = how == Allocation::Upload && v23_growth_enabled() && v31_refit() && v36_small_refit();
            let hit = check && demoted;
            assert_eq!(probes.get(), u32::from(check));
            assert_eq!(placed == p, hit);
            assert_ne!((placed.heap, placed.at), (live.heap, live.at));
            assert_eq!(card.counts.v36_scouts.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.v36_returns.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.v36_refits.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.v36_fit_bytes.load(Relaxed), u64::from(hit) * p.bytes);
            assert_eq!(card.counts.v31_refits.load(Relaxed), 0);
            assert_eq!(card.counts.heap_calls.load(Relaxed), if hit { 1 } else { 2 });
            println!("v36 demoted={demoted} checked={check} reused={hit} heap_mib={}", card.memory().0 >> 20);
            card.give(live);
            card.give(placed);
            Worker::recycle(&card);
            card.empties();
            assert_eq!(card.counts.alive.load(Relaxed), 0);
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn hf6_mip_observation_never_frees_a_live_placement_or_pins_it() {
        let Some(gpu) = Gpu::get() else { return };
        let card = v16_card(&gpu.device, true);
        let key = described(3, 1024, 1024, 1, 1, 28);
        let tex = Tex::new(&card, &key, &tiles::layout(&key).unwrap(), 0);
        assert!(tex.retiring(Instant::now()).is_none());
        let held = tex.there().unwrap();
        let shared = tex.clone();
        assert!(tex.retiring(Instant::now()).is_none());
        drop(shared);
        let mut pending = [tex.retiring(Instant::now()).unwrap()];
        assert_eq!(card.idle_snapshot(&pending).2, 0);
        let bytes = tex.bytes();
        drop(tex);
        let (spare, beside, credit) = card.idle_snapshot(&pending);
        assert_eq!((beside, credit), (0, bytes));
        assert_eq!(card.memory().1, spare);
        assert!(lock(&card.graves).is_empty());
        pending[0].since = Instant::now() - TIDY * 3;
        assert_eq!(card.idle_snapshot(&pending).2, 0);
        pending[0].since = Instant::now();
        drop(held);
        assert_eq!(card.idle_snapshot(&pending).2, 0);
        assert_eq!(card.memory().1, spare);
        Worker::recycle(&card);
        assert_eq!(card.idle_snapshot(&pending), (spare + bytes, 0, 0));
        card.empties();
    }

    #[test]
    fn hf6_refit_only_includes_free_direct_neighbors() {
        let mut stretches = Stretches::of(32);
        assert_eq!(stretches.take(32), Some(0));
        let p = Place { kind: 1, heap: 0, ready: 0, at: 8, bytes: 4 };
        stretches.give(0, 3);
        stretches.give(5, 3);
        stretches.give(13, 10);
        assert_eq!(p.with_holes(&stretches), (5, 12));
        stretches.give(12, 1);
        assert_eq!(p.with_holes(&stretches), (5, 23));
    }

    #[test]
    fn hf6_tiny_upload_returns_one_dead_slot_before_growing_a_heap() {
        let Some(gpu) = Gpu::get() else { return };
        for demoted in [false, true] {
            let mut inner = Arc::into_inner(v16_card(&gpu.device, true)).unwrap();
            inner.residency = None;
            inner.v43_reuse = true;
            let card = Arc::new(inner);
            card.recycle_heaps.set(true).unwrap();
            let key = described(3, 1024, 1024, 1, 1, 28);
            let held = Tex::new(&card, &key, &tiles::layout(&key).unwrap(), 0).there().unwrap();
            let p = held.place;
            assert_eq!(p.kind, 1);
            let live = card.take_guarded(1, HEAP[1] - p.bytes, &Weak::new(), Allocation::Upload,
                true, 2, false, false).unwrap().unwrap().1;
            assert!(card.reclaimable(&lock(&card.heaps), 1, STEP[1], false).is_none());
            drop(held);
            let hint = super::super::governor::Hint { guard_growth: true, pack_local: true, mid_trim: true,
                retire_early: true, demoted_pressure: demoted, ..Default::default() };
            let tiny = card.take_with_late_hint(1, STEP[1], &Weak::new(), Allocation::Upload, true,
                2, Default::default(), || hint).unwrap().unwrap().1;
            let reused = demoted && hf6_refit() && v23_growth_enabled() && v31_refit();
            assert_eq!(tiny.heap == p.heap, reused);
            assert_ne!((tiny.heap, tiny.at), (live.heap, live.at));
            assert_eq!(card.counts.heap_calls.load(Relaxed), if reused { 1 } else { 2 });
            assert_eq!(card.counts.hf6_refits.load(Relaxed), u64::from(reused));
            card.give(tiny);
            card.give(live);
            Worker::recycle(&card);
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v391_reuses_an_older_dead_slot_only_under_confirmed_pressure() {
        let gpu = Gpu::get().expect("D3D12 test device");
        for pressure in [false, true] {
            let card = v16_card(&gpu.device, true);
            card.recycle_heaps.set(true).unwrap();
            let key = described(3, 1024, 1024, 1, 1, 28);
            let layout = tiles::layout(&key).unwrap();
            let first = Tex::new(&card, &key, &layout, 0).there().unwrap();
            let p = first.place;
            assert_eq!(p.kind, 1);
            let live = card.take_guarded(1, HEAP[1] - p.bytes, &Weak::new(), Allocation::Upload, true, 2, false, false).unwrap().unwrap().1;
            let tiny = described(3, 64, 64, 1, 1, 28);
            let small = tiles::layout(&tiny).unwrap();
            let tail: Vec<_> = (0..128).map(|_| Tex::new(&card, &tiny, &small, 0).there().unwrap()).collect();
            assert!(tail.iter().all(|t| t.place.bytes < p.bytes));
            drop(first);
            drop(tail);
            assert_eq!(lock(&card.graves).len(), 129);
            {
                let mut heaps = lock(&card.heaps);
                let held = lock(&card.graves);
                assert!(card.older_fit(&heaps, p.bytes, false).is_none());
                drop(held);
                assert!(card.reclaimable(&heaps, 1, p.bytes, false).is_none());
                heaps[1][p.heap].as_mut().unwrap().pending = true;
                assert!(card.older_fit(&heaps, p.bytes, false).is_none());
                heaps[1][p.heap].as_mut().unwrap().pending = false;
                assert!(card.older_fit(&heaps, p.bytes+1, false).is_none());
            }
            let hint = super::super::governor::Hint { guard_growth: true, pack_local: true,
                retire_early: pressure, mid_trim: true, ..Default::default() };
            let placed = card.take_signalled(1, p.bytes, &Weak::new(), Allocation::Upload, true, 3, hint).unwrap().unwrap().1;
            let reused = pressure && v31_refit() && super::super::dlss_inputs::says("CUBA_V391_REFIT");
            assert_eq!(placed == p, reused);
            assert_ne!(placed, live);
            assert_eq!(card.counts.v391_extra_fits.load(Relaxed), u64::from(reused));
            assert_eq!(card.counts.v391_extra_returns.load(Relaxed), u64::from(reused));
            assert_eq!(lock(&card.graves).len(), 129 - usize::from(reused));
            println!("v391: repeated pressure={pressure} reused={reused} allocated_mib={}", card.memory().0 >> 20);
            card.give(live);
            card.give(placed);
            Worker::recycle(&card);
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v31_pressure_refit_rechecks_after_final_release_and_only_on_upload() {
        let Some(gpu) = Gpu::get() else { return };
        for pressure in [false, true] {
            let card = v16_card(&gpu.device, true);
            card.recycle_heaps.set(true).unwrap();
            let key = described(3, 1024, 1024, 1, 1, 28);
            let layout = tiles::layout(&key).unwrap();
            let parent = Tex::new(&card, &key, &layout, 0).there().unwrap();
            let p = parent.place;
            assert_eq!(p.kind, 1);
            let take = |n, how| card.take_guarded(1, n, &Weak::new(), how, true, 2, pressure, pressure).unwrap().map(|(_, p)| p);
            // Both fragments are too small on their own. Retiring p joins them.
            let gap = take(1 << 20, Allocation::Upload).unwrap();
            let live = take(HEAP[1] - p.bytes - gap.bytes, Allocation::Upload).unwrap();
            assert_eq!(live.heap, p.heap);
            card.give(gap);
            let need = p.bytes + gap.bytes;
            let in_list = parent.clone();
            drop(parent);
            assert!(card.reclaimable(&lock(&card.heaps), 1, need, false).is_none());
            drop(in_list);
            assert!(take(need, Allocation::OnlyFree).is_none());
            assert_eq!(lock(&card.graves).len(), 1);
            {
                let mut heaps = lock(&card.heaps);
                let held = lock(&card.graves);
                assert!(card.reclaimable(&heaps, 1, need, false).is_none());
                drop(held);
                heaps[1][p.heap].as_mut().unwrap().pending = true;
                assert!(card.reclaimable(&heaps, 1, need, false).is_none());
                heaps[1][p.heap].as_mut().unwrap().pending = false;
                assert!(card.reclaimable(&heaps, 1, need + 1, false).is_none());
            }
            let placed = take(need, Allocation::Upload).unwrap();
            let used = pressure && v31_refit();
            assert_eq!(placed.heap == p.heap, used);
            assert_ne!((placed.heap, placed.at), (live.heap, live.at));
            assert_eq!(card.counts.v31_refits.load(Relaxed), u64::from(used));
            assert_eq!(card.counts.heap_calls.load(Relaxed), if used { 1 } else { 2 });
            println!("v31 slot retry pressure={pressure} reused={used} heap_mib={}", card.memory().0 >> 20);
            card.give(live);
            card.give(placed);
            Worker::recycle(&card);
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v43_burst_needs_recent_regrowth_and_both_margins() {
        let fresh = super::super::governor::Hint {
            pressure: true, mid_trim: true, retire_early: true, rebound_window: true, ..Default::default()
        };
        let room = (256 << 20) + HEAP[1] as i64;
        let now = Instant::now();
        let mut growth = Growth::default();
        assert!(!v43_regular(&growth, now, room, false, fresh));
        growth.regular_upload = Some(now);
        assert!(!v43_regular(&growth, now, room, false, fresh));
        growth.pressure_regrew = Some(now);
        assert!(v43_regular(&growth, now, room, false, fresh));
        assert!(!v43_regular(&growth, now, room - 1, false, fresh));
        assert!(!v43_regular(&growth, now, room, true, fresh));
        assert!(!v43_regular(&growth, now, room, false, Default::default()));
        for (rebound_window, retire_early) in [(true, false), (false, true)] {
            assert!(!v43_regular(&growth, now, room, false, super::super::governor::Hint {
                rebound_window, retire_early, ..fresh
            }));
        }
        assert!(!v43_regular(&growth, now + Duration::from_secs(1), room, false, fresh));
        growth.regular_upload = Some(now + 6 * KEPT);
        assert!(!v43_regular(&growth, now + 6 * KEPT, room, false, fresh));
    }

    #[test]
    fn v43_pressure_burst_reuses_one_regular_heap_when_room_allows() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |on, margin, rebound_window| {
            let mut inner = Arc::into_inner(v16_card(&gpu.device, true)).unwrap();
            inner.v43_reuse = on;
            inner.pressure_pool = true;
            inner.pace_moves = true;
            // SAFETY: this test owns the device reference and test-only fence.
            inner.residency = Some(unsafe { inner.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap() });
            let card = Arc::new(inner);
            card.headroom.store(margin, Relaxed);
            let fresh = super::super::governor::Hint {
                pressure: true, mid_trim: true, retire_early: true, rebound_window, ..Default::default()
            };
            {
                let mut growth = lock(&card.growth);
                let now = Instant::now();
                growth.regular_upload = Some(now);
                growth.pressure_regrew = Some(now);
            }
            let take = |n| card.take_with_late_hint(1, n, &Weak::new(), Allocation::Upload, true, 2,
                fresh, || fresh).unwrap().unwrap().1;
            let regular = on && margin >= (288 << 20) && rebound_window && !card::tight();
            let a = take(4 << 20);
            let b = take(24 << 20);
            let total = if regular { HEAP[1] } else { PRESSURE_HEAP + HEAP[1] };
            assert_eq!(a.heap == b.heap, regular);
            // memory() reports allocated and free bytes, with 4 + 24 MiB live in both cases.
            assert_eq!(card.memory(), (total, total - (28 << 20)));
            assert_eq!(card.headroom.load(Relaxed), margin - total as i64);
            assert_eq!(card.counts.v43_short_skips.load(Relaxed), u64::from(regular));
            assert_eq!(card.counts.v42_created.load(Relaxed), u64::from(!regular));
            assert_eq!(card.counts.async_heaps.load(Relaxed), 0);
            assert_eq!((a.ready, b.ready), (0, 0));
            card.give(a);
            card.give(b);
            card.empties();
            assert_eq!(card.memory(), (0, 0));
            total
        };
        let old = run(false, 320 << 20, true);
        let new = run(true, 320 << 20, true);
        assert_eq!(run(true, 256 << 20, true), old);
        assert_eq!(run(true, 320 << 20, false), old);
        println!("v43 burst fixture: baseline_mib={} reuse_mib={}", old >> 20, new >> 20);
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v46_hf4_burst_preserves_large_upload_without_growth() {
        let gpu = Gpu::get().expect("HF4 texture placement requires D3D12");
        let run = |enabled, burst, sustained, bytes, gap, index: usize, request| {
            let mut inner = Arc::into_inner(v16_card(&gpu.device, true)).unwrap();
            inner.residency = None;
            inner.hf4_heaps = enabled;
            inner.v43_reuse = true;
            inner.v45_heaps = true;
            let card = Arc::new(inner);
            let fresh = super::super::governor::Hint {
                hf4_burst: burst, demoted_pressure: sustained, guard_growth: true,
                pack_local: sustained, cluster: sustained, mid_trim: sustained,
                retire_early: sustained, ..Default::default()
            };
            let take = |n, how| card.take_with_late_hint(1, n, &Weak::new(), how, true, 2,
                fresh, || fresh).unwrap().unwrap().1;
            let large = take(16 << 20, Allocation::Upload);
            let live = take(16 << 20, Allocation::Upload);
            let mut busy = take(HEAP[1] - gap, Allocation::Upload);
            assert_eq!(busy.heap, 1);
            {
                let mut heaps = lock(&card.heaps);
                let slots = &mut heaps[1];
                slots.resize_with(index + 1, || None);
                slots.swap(1, index);
                busy.heap = index;
            }
            card.give(large);
            let small = take(bytes, request);
            let next = take(large.bytes, Allocation::Upload);
            let hit = enabled && (burst || sustained) && index <= 48 && request == Allocation::Upload
                && (bytes >= (256 << 10) || v23_growth_enabled());
            assert_eq!(small.heap == busy.heap, hit);
            assert_eq!(next == large, hit);
            assert_eq!(card.counts.hf4_fits.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.hf4_bytes.load(Relaxed), u64::from(hit) * bytes);
            assert_eq!(card.counts.hf4_burst_fits.load(Relaxed), u64::from(hit && burst));
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            let calls = card.counts.v39_heap_sync_calls.load(Relaxed);
            assert_eq!(calls, if hit { 2 } else { 3 });
            let peak = card.memory().0;
            assert_eq!(peak, calls * HEAP[1]);
            for p in [small, next, live, busy] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
            (peak >> 20, calls)
        };
        let baseline = run(false, true, false, 2 << 20, 2560 << 10, 41, Allocation::Upload);
        let packed = run(true, true, false, 2 << 20, 2560 << 10, 41, Allocation::Upload);
        run(true, false, false, 2 << 20, 2560 << 10, 41, Allocation::Upload);
        run(true, false, true, 2 << 20, 2560 << 10, 48, Allocation::Upload);
        run(true, true, false, 2 << 20, 2560 << 10, 49, Allocation::Upload);
        run(true, true, false, 128 << 10, 512 << 10, 1, Allocation::Upload);
        run(true, true, false, 128 << 10, 512 << 10, 1, Allocation::OnlyFree);
        run(true, true, false, 128 << 10, 512 << 10, 1, Allocation::Move);
        println!("HF4 synthetic heap fixture (MiB, sync calls) baseline={baseline:?} packed={packed:?}");
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v46_hf4_fit_checks_actual_span_and_residency() {
        let gpu = Gpu::get().expect("HF4 texture placement requires D3D12");
        let mut inner = Arc::into_inner(v16_card(&gpu.device, true)).unwrap();
        inner.residency = None;
        let card = Arc::new(inner);
        let take = |n| card.take(1, n, &Weak::new(), Allocation::Upload).unwrap().unwrap().1;
        let large = take(12 << 20);
        let a = take(20 << 20);
        let gap = take(1 << 20);
        let b = take(27 << 20);
        // Keep the first heap full until the second one is created.
        card.give(large);
        card.give(gap);
        {
            let mut heaps = lock(&card.heaps);
            let group = &mut heaps[1];
            let find = |g: &[Option<Heap>], done| hf4_fit(g, 0, 512 << 10, done, &card.counts);
            fn slot(g: &mut [Option<Heap>]) -> &mut Heap { g[1].as_mut().unwrap() }
            assert_eq!(find(group, 0), Some(1));
            slot(group).ready = 7;
            assert_eq!(find(group, 6), None);
            assert_eq!(find(group, 7), Some(1));
            slot(group).ready = u64::MAX;
            assert_eq!(find(group, u64::MAX), None);
            slot(group).ready = 0;
            slot(group).pending = true;
            assert_eq!(find(group, 0), None);
            slot(group).pending = false;
            slot(group).closing = Some(Instant::now());
            assert_eq!(find(group, 0), None);
            slot(group).closing = None;
            slot(group).spare = true;
            assert_eq!(find(group, 0), None);
            slot(group).spare = false;
            slot(group).beside = true;
            assert_eq!(find(group, 0), None);
            slot(group).beside = false;
            group.swap(0, 1);
            // The first heap now has a 1 MiB gap before a larger tail.
            // A 512 KiB request cannot preserve another MiB there.
            let prior = card.counts.hf4_probes.load(Relaxed);
            assert_eq!(find(group, 0), None);
            assert_eq!(card.counts.hf4_probes.load(Relaxed), prior);
            group.swap(0, 1);
        }
        for p in [a, b] { card.give(p); }
        card.empties();
        assert_eq!(card.memory(), (0, 0));
    }

    #[test]
    fn v45_demoted_exact_keeps_the_first_large_span_and_never_extends_moves() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |index: usize, active: bool, mode: Allocation| {
            let mut inner = Arc::into_inner(v16_card(&gpu.device, true)).unwrap();
            inner.gap_guard = true;
            inner.residency = None;
            let card = Arc::new(inner);
            let take = |mib: u64, how| card.take_signalled(1, mib << 20, &Weak::new(), how, true, 2,
                super::super::governor::Hint { guard_growth: true, pack_local: true, mid_trim: true,
                    retire_early: true, demoted_pressure: active, ..Default::default() }).unwrap().unwrap().1;
            let large = take(8, Allocation::Upload);
            let a = take(24, Allocation::Upload);
            let mut b = take(28, Allocation::Upload);
            {
                let mut heaps = lock(&card.heaps);
                let slots = &mut heaps[1];
                assert_eq!(b.heap, 1);
                let other = slots[1].take();
                slots.resize_with(index, || None);
                slots.push(other);
                b.heap = index;
            }
            card.give(large);
            let placed = take(4, mode);
            let next = take(8, Allocation::Upload);
            let hit = active && index <= 40 && mode == Allocation::Upload;
            assert_eq!(placed.heap == b.heap, hit);
            assert_eq!(next == large, hit);
            assert_eq!(card.counts.v45_gap_fits.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            let peak = card.memory().0;
            assert_eq!(peak, if hit { 2 * HEAP[1] } else { 3 * HEAP[1] });
            for p in [placed, next, a, b] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
            peak >> 20
        };
        let original = run(25, false, Allocation::Upload);
        let packed = run(25, true, Allocation::Upload);
        run(40, true, Allocation::Upload);
        run(41, true, Allocation::Upload);
        run(25, true, Allocation::Move);
        run(25, true, Allocation::OnlyFree);
        println!("v45 exact fit fixture baseline_mib={original} packed_mib={packed}");
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v45_near_fit_preserves_a_large_upload_only_on_sustained_demotion() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |enabled, demoted_pressure, how, gap: u64| {
            let mut inner = Arc::into_inner(v16_card(&gpu.device, true)).unwrap();
            inner.v43_reuse = true;
            inner.v45_heaps = enabled;
            inner.residency = None;
            let card = Arc::new(inner);
            let fresh = super::super::governor::Hint {
                pack_local: true, mid_trim: true, retire_early: true, demoted_pressure, ..Default::default()
            };
            let take = |n, mode| card.take_with_late_hint(1, n, &Weak::new(), mode, true, 2,
                Default::default(), || fresh).unwrap().unwrap().1;
            let large = take(16 << 20, Allocation::Upload);
            let a = take(16 << 20, Allocation::Upload);
            let b = take(HEAP[1] - gap, Allocation::Upload);
            card.give(large);
            let small = take(128 << 10, how);
            let next = take(large.bytes, Allocation::Upload);
            let eligible = how == Allocation::Upload && v23_growth_enabled();
            let exact = eligible && gap == small.bytes;
            let fit = eligible && !exact && enabled && demoted_pressure && gap <= small.bytes + 2 * STEP[1];
            assert_eq!(small.heap == b.heap, exact || fit);
            assert_eq!(next == large, exact || fit);
            assert_eq!(card.counts.v43_tiny_fits.load(Relaxed), u64::from(exact));
            assert_eq!(card.counts.v45_fits.load(Relaxed), u64::from(fit));
            assert_eq!(card.counts.v45_bytes.load(Relaxed), u64::from(fit) * small.bytes);
            assert_eq!(card.counts.v39_heap_sync_calls.load(Relaxed), if exact || fit { 2 } else { 3 });
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            for p in [small, next, a, b] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        };
        run(false, true, Allocation::Upload, 192 << 10);
        run(true, false, Allocation::Upload, 192 << 10);
        run(true, true, Allocation::Upload, 192 << 10);
        run(true, true, Allocation::Upload, 256 << 10);
        run(true, true, Allocation::Upload, 320 << 10);
        run(true, true, Allocation::Upload, 128 << 10);
        run(true, true, Allocation::Move, 192 << 10);
        run(true, true, Allocation::OnlyFree, 192 << 10);
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v45_fit_requires_a_ready_open_local_heap_within_the_scan_limit() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let mut inner = Arc::into_inner(v16_card(&gpu.device, true)).unwrap();
        inner.residency = None;
        let card = Arc::new(inner);
        let take = |n| card.take(1, n, &Weak::new(), Allocation::Upload).unwrap().unwrap().1;
        let large = take(16 << 20);
        let a = take(16 << 20);
        let small = take(128 << 10);
        let b = take((20 << 20) - small.bytes);
        card.give(large);
        card.give(small);
        {
            let mut heaps = lock(&card.heaps);
            let group = &mut heaps[1];
            let other = group[1].take();
            group.resize_with(24, || None);
            group.push(other);
            let find = |g: &[Option<Heap>], done| v45_tiny_fit(g, 0, small.bytes, done, &card.counts);
            fn slot(g: &mut [Option<Heap>]) -> &mut Heap { g[24].as_mut().unwrap() }
            let ready = slot(group).ready;
            slot(group).ready = 7;
            assert_eq!(find(group, 6), None);
            assert_eq!(find(group, 7), Some(24));
            slot(group).ready = u64::MAX;
            assert_eq!(find(group, u64::MAX), None);
            slot(group).ready = ready;
            slot(group).pending = true;
            assert_eq!(find(group, ready), None);
            slot(group).pending = false;
            slot(group).closing = Some(Instant::now());
            assert_eq!(find(group, ready), None);
            slot(group).closing = None;
            slot(group).spare = true;
            assert_eq!(find(group, ready), None);
            slot(group).spare = false;
            slot(group).beside = true;
            assert_eq!(find(group, ready), None);
            slot(group).beside = false;
            group.push(None);
            group.swap(24, 25);
            assert_eq!(find(group, ready), None);
            group.swap(1, 25);
        }
        for p in [a, b] { card.give(p); }
        card.empties();
        assert_eq!(card.memory(), (0, 0));
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v43_tiny_upload_keeps_large_span_without_moves() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |on, sustained, mode: Allocation, index: usize| {
            let mut inner = Arc::into_inner(v16_card(&gpu.device, true)).unwrap();
            inner.v43_reuse = on;
            inner.residency = None;
            let card = Arc::new(inner);
            let fresh = super::super::governor::Hint {
                pack_local: true, mid_trim: true, retire_early: sustained, ..Default::default()
            };
            let take = |bytes, how| card.take_with_late_hint(1, bytes, &Weak::new(), how, true, 2,
                Default::default(), || fresh).unwrap().unwrap().1;
            let large = take(16 << 20, Allocation::Upload);
            let a = take(16 << 20, Allocation::Upload);
            let mut small = take(128 << 10, Allocation::Upload);
            let mut b = take((20 << 20) - small.bytes, Allocation::Upload);
            {
                let mut heaps = lock(&card.heaps);
                let slots = &mut heaps[1];
                let other = slots[1].take().unwrap();
                slots.resize_with(index, || None);
                slots.push(Some(other));
                small.heap = index;
                b.heap = index;
            }
            card.give(large);
            card.give(small);
            // The second heap hides its exact 128 KiB hole beside a 12 MiB span.
            {
                let mut heaps = lock(&card.heaps);
                let slots = &mut heaps[1];
                let find = |group: &[Option<Heap>], done| v43_tiny_fit(group, 0, small.bytes, done);
                slots[index].as_mut().unwrap().ready = 7;
                assert_eq!(find(slots, 6), None);
                assert_eq!(find(slots, 7), (index <= 8).then_some(index));
                slots[index].as_mut().unwrap().ready = u64::MAX;
                assert_eq!(find(slots, u64::MAX), None);
                slots[index].as_mut().unwrap().ready = small.ready;
                slots[index].as_mut().unwrap().pending = true;
                assert_eq!(find(slots, small.ready), None);
                slots[index].as_mut().unwrap().pending = false;
                slots[index].as_mut().unwrap().closing = Some(Instant::now());
                assert_eq!(find(slots, small.ready), None);
                slots[index].as_mut().unwrap().closing = None;
            }
            let placed = take(small.bytes, mode);
            let next = take(large.bytes, Allocation::Upload);
            let hit = on && sustained && index <= 8 && mode == Allocation::Upload && v23_growth_enabled();
            assert_eq!(placed == small, hit);
            assert_eq!(next == large, hit);
            assert_eq!(card.counts.v43_tiny_fits.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.v43_tiny_bytes.load(Relaxed), u64::from(hit) * small.bytes);
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            let peak = card.memory().0;
            assert_eq!(peak, if hit { 2 * HEAP[1] } else { 3 * HEAP[1] });
            for p in [placed, next, a, b] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
            peak
        };
        let old = run(false, true, Allocation::Upload, 1);
        let new = run(true, true, Allocation::Upload, 1);
        run(true, true, Allocation::Upload, 8);
        run(true, true, Allocation::Upload, 9);
        run(true, false, Allocation::Upload, 1);
        run(true, true, Allocation::Move, 1);
        run(true, true, Allocation::OnlyFree, 1);
        println!("v43 tiny uploads: baseline_mib={} reuse_mib={}", old >> 20, new >> 20);
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v42_pressure_gate_and_cooldown() {
        let fresh = super::super::governor::Hint { pressure: true, mid_trim: true, ..Default::default() };
        let test = |kind, request, size, room, hint| v42_candidate(kind, request, size, room, hint);
        assert!(test(1, Allocation::Upload, PRESSURE_HEAP, URGENT, fresh));
        assert!(!test(1, Allocation::Upload, PRESSURE_HEAP + 1, URGENT, fresh));
        assert!(!test(1, Allocation::Upload, 0, URGENT, fresh));
        assert!(!test(0, Allocation::Upload, STEP[0], URGENT, fresh));
        assert!(!test(1, Allocation::OnlyFree, STEP[1], URGENT, fresh));
        assert!(!test(1, Allocation::Move, STEP[1], URGENT, fresh));
        assert!(!test(1, Allocation::Upload, STEP[1], URGENT + HEAP[1] as i64, fresh));
        assert!(!test(1, Allocation::Upload, STEP[1], 0, Default::default()));
        for (pressure, mid_trim) in [(true, false), (false, true)] {
            assert!(!test(1, Allocation::Upload, STEP[1], 0,
                super::super::governor::Hint { pressure, mid_trim, ..fresh }));
        }
        let t = Instant::now();
        assert!(v42_available(None, t, &[]));
        assert!(!v42_available(Some(t), t + KEPT - Duration::from_millis(1), &[]));
        assert!(v42_available(Some(t), t + KEPT, &[]));
    }

    #[test]
    fn v42_pressure_real_heap_reuses_then_falls_back() {
        let gpu = Gpu::get().expect("v42 needs D3D12");
        for (on, adaptive, async_on, expected) in [(true, true, true, true), (false, true, true, false),
            (true, false, true, false), (true, true, false, false)]
        {
            let mut inner = Arc::into_inner(Card::new(&gpu.device).unwrap()).unwrap();
            inner.reuse_heaps = adaptive;
            inner.pressure_pool = on;
            inner.pace_moves = true;
            // SAFETY: private test fence. A margin miss must not enqueue anything.
            inner.residency = async_on.then(|| unsafe { inner.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap() });
            let card = Arc::new(inner);
            card.headroom.store(URGENT / 2, Relaxed);
            let fresh = super::super::governor::Hint { pressure: true, mid_trim: true, ..Default::default() };
            let take = |n, request| card.take_with_late_hint(1, n, &Weak::new(), request, true, 2, fresh, || fresh).unwrap();
            assert!(take(STEP[1], Allocation::OnlyFree).is_none());
            assert_eq!(card.memory(), (0, 0));
            let first = if expected { PRESSURE_HEAP } else { HEAP[1] };
            let (heap, a) = take(PRESSURE_HEAP / 2, Allocation::Upload).unwrap();
            // SAFETY: a plain query of our own heap.
            assert_eq!(unsafe { heap.GetDesc() }.SizeInBytes, first);
            assert_eq!((a.at, a.ready), (0, 0));
            assert_eq!(card.headroom.load(Relaxed), URGENT / 2 - first as i64);
            let b = take(first - a.bytes, Allocation::Upload).unwrap().1;
            assert_eq!((b.heap, b.at, b.ready), (a.heap, a.bytes, 0));
            assert_eq!(card.memory(), (first, 0));
            let n = u64::from(expected);
            assert_eq!(card.counts.v42_created.load(Relaxed), n);
            assert_eq!(card.counts.v42_hits.load(Relaxed), n);
            assert_eq!(card.counts.v42_payload.load(Relaxed), n * PRESSURE_HEAP);
            // Even after the cooldown, an occupied short block precludes a second.
            lock(&card.growth).pressure_attempt = None;
            let c = take(STEP[1], Allocation::Upload).unwrap().1;
            assert_ne!(a.heap, c.heap);
            assert_eq!(card.memory().0, first + HEAP[1]);
            assert_eq!(card.counts.v32_tex_sync.load(Relaxed), first + HEAP[1]);
            assert_eq!(card.counts.async_heaps.load(Relaxed), 0);
            assert_eq!(card.counts.v42_created.load(Relaxed), n);
            assert!(lock(&card.growth).pending.is_none());
            card.give(a);
            card.give(b);
            card.give(c);
            drop(heap);
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v41_window_requires_a_fresh_signal_and_margin() {
        for (steady, urgent, room, expected) in [
            (true, false, 512, true), (true, false, 989, true), (true, false, 1280, true),
            (false, false, 989, false), (true, true, 989, false),
            (true, false, 511, false), (true, false, 1281, false),
        ] {
            assert_eq!(v41_local_moves(steady, urgent, room << 20), expected);
        }
    }

    #[test]
    fn v41_fragmented_compaction_and_control() {
        let gpu = Gpu::get().expect("v41 needs D3D12");
        // Like R20: 16 holes, none large enough to hold the source.
        for kind in [0, 1] {
            for (enabled, steady, frame, guarded) in [
                (true, true, true, true), (false, true, true, false),
                (true, false, true, false), (true, true, false, false),
            ] {
                let mut inner = Arc::into_inner(Card::new(&gpu.device).unwrap()).unwrap();
                inner.local_moves = enabled;
                inner.reuse_heaps = true;
                inner.pace_moves = true;
                inner.recycle_heaps.set(true).unwrap();
                let card = Arc::new(inner);
                let piece = HEAP[kind] / 8;
                let allocate = |bytes, how| card.take(kind, bytes, &Weak::new(), how).unwrap().unwrap().1;
                let places = [(); 32].map(|_| allocate(piece, Allocation::Upload));
                let source = allocate(2 * piece, Allocation::Upload);
                for p in places.into_iter().step_by(2) { card.give(p); }
                for h in lock(&card.heaps)[kind][..4].iter_mut().flatten() { h.rests = Some(Instant::now()); }
                card.headroom.store(989 << 20, Relaxed);
                if frame { card.begins(); }
                let hint = super::super::governor::Hint { steady, ..Default::default() };
                card.choose_for(true, hint);
                assert_eq!(card.counts.v41_rejected.load(Relaxed), u64::from(guarded));
                assert_eq!(lock(&card.moves).is_empty(), guarded);
                assert_eq!(card.memory().0, HEAP[kind] * 5);
                if guarded {
                    // A real upload still gets a place in the untouched source.
                    let free = allocate(piece * 2, Allocation::Upload);
                    assert_eq!(free.heap, source.heap);
                    card.give(free);
                    lock(&card.heaps)[kind][0].as_mut().unwrap().rests = None;
                    card.choose_for(true, hint);
                    let queued = lock(&card.moves);
                    assert!(!queued.is_empty() && queued.iter().all(|(_, how)| matches!(how, Relocate::OnlyFree { .. })));
                    assert_eq!(card.counts.v41_only_free.load(Relaxed), 1);
                } else {
                    assert!(matches!(lock(&card.moves).front(), Some((_, Relocate::Normal))));
                    let dest = allocate(piece * 2, Allocation::Move);
                    assert_eq!(card.counts.v41_move_sync_calls.load(Relaxed), 1);
                    assert_eq!(card.memory().0, HEAP[kind] * 6);
                    card.give(dest);
                }
                println!("v41 fragmented class={} MiB guarded={guarded} allocated={} MiB", HEAP[kind] >> 20, card.memory().0 >> 20);
                card.give(source);
                for p in places.into_iter().skip(1).step_by(2) { card.give(p); }
                card.empties();
                assert_eq!(card.memory(), (0, 0));
            }
        }
    }

    #[test]
    fn v39_heap_repeats_are_per_class_and_expire() {
        let t = Instant::now();
        let mut book = Heaps::default();
        for kind in 0..2 {
            book.compacted[kind] = Some(t);
            assert!(book.grew(kind, t));
            assert!(!book.repeated[kind]);
            assert!(!book.grew(kind, t + TIDY));
            book.compacted[kind] = Some(t + TIDY);
            assert!(book.grew(kind, t + TIDY));
            assert!(book.repeated[kind]);
            let n = HEAP[kind];
            let delay = |now, last, used, free| defer_window(TIDY * 6, now, book.rebounded[kind], last, used, n, free, 16 * n);
            assert!(delay(t + TIDY * 5, None, n / 4, 2 * n));
            assert!(!delay(t + TIDY * 5, Some(t), n / 4, 2 * n));
            assert!(!delay(t + TIDY * 5, None, n / 4 - 1, 2 * n));
            assert!(!delay(t + TIDY * 5, None, n / 4, 3 * n + 1));
            assert!(!delay(t + TIDY * 7, None, n / 4, 2 * n));
            book.compacted[kind] = Some(t + REBOUND);
            assert!(book.grew(kind, t + TIDY + REBOUND));
            assert!(!book.repeated[kind]);
        }
    }

    #[test]
    fn v39_heap_repeat_defers_only_one_live_optional_candidate() {
        let Some(gpu) = Gpu::get() else { panic!("v39 repeat guard requires a D3D12 test device") };
        // One second is beyond the original 750 ms guard. Leave emergency
        // pressure, the first rebound and a missing WDDM confirmation alone.
        for (enabled, repeated, confirmed, margin, expect) in [
            (true, true, true, 300, true), (false, true, true, 300, false),
            (true, false, true, 300, false), (true, true, false, 300, false),
            (true, true, true, 255, false),
        ] {
            let mut inner = Arc::into_inner(Card::new(&gpu.device).unwrap()).unwrap();
            inner.reuse_heaps = true;
            inner.pace_moves = true;
            inner.repeat_guard = enabled;
            let card = Arc::new(inner);
            let take = || card.take_guarded(0, HEAP[0] / 2, &Weak::new(), Allocation::Upload, true, 0, false, false).unwrap().unwrap().1;
            let places = [(); 8].map(|_| take());
            for p in places.into_iter().step_by(2) { card.give(p); }
            card.short.store(true, Relaxed);
            card.headroom.store(margin << 20, Relaxed);
            let hint = super::super::governor::Hint { retire_early: confirmed, rebound_window: true, ..Default::default() };
            {
                let mut heaps = lock(&card.heaps);
                heaps.rebounded[0] = Some(Instant::now() - TIDY * 4);
                heaps.repeated[0] = repeated;
            }
            card.begins();
            card.choose_for(true, hint);
            assert_eq!(lock(&card.moves).is_empty(), expect);
            assert_eq!(card.counts.v39_heap_defers.load(Relaxed), u64::from(expect));
            if expect {
                let p = take();
                assert_eq!(p, places[0]);
                card.give(p);
                card.choose_for(true, hint);
                assert!(!lock(&card.moves).is_empty());
                assert_eq!(card.counts.v39_heap_defers.load(Relaxed), 1);
            }
            assert_eq!(card.counts.heap_calls.load(Relaxed), 4);
            assert_eq!(card.counts.v39_heap_sync_calls.load(Relaxed), 4);
            assert_eq!(card.counts.v39_heap_sync_us.load(Relaxed), card.counts.heap_us.load(Relaxed));
            assert_eq!(card.counts.v39_heap_sync_max_us.load(Relaxed), card.counts.heap_max_us.load(Relaxed));
            for p in places.into_iter().skip(1).step_by(2) { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v28_defer_requires_costly_recent_regrowth_and_a_cooldown() {
        let t = Instant::now();
        for heap in HEAP {
            let cost = heap / 4;
            let check = |now, grew, last, used, free| v28_defer(now, grew, last, used, heap, free, 16 * heap);
            assert!(check(t, Some(t), None, cost, 2 * heap));
            assert!(!check(t, None, None, cost, 2 * heap));
            assert!(!check(t, Some(t), None, cost - 1, 2 * heap));
            assert!(!check(t, Some(t), None, cost, 3 * heap + 1));
            assert!(!check(t + TIDY * 3, Some(t), None, cost, 2 * heap));
            assert!(!check(t + TIDY, Some(t), Some(t), cost, 2 * heap));
            assert!(!check(t + TIDY * 2, Some(t + TIDY), Some(t), cost, 2 * heap));
            assert!(check(t + TIDY * 3, Some(t + TIDY), Some(t), cost, 2 * heap));
        }
    }

    #[test]
    fn v32_relief_preserves_turns_and_never_starves_a_second_tidy() {
        let Some(gpu) = Gpu::get() else { panic!("v32 recovery requires a D3D12 test device") };
        // A 1-second-old regrowth is outside the previous 750 ms guard.
        for (recovering, margin, age, expect) in [(true, 300, 1000, true), (true, 255, 1000, false),
            (false, 300, 1000, false), (true, 300, 1650, false)] {
            let mut inner = Arc::into_inner(Card::new(&gpu.device).unwrap()).unwrap();
            inner.reuse_heaps = true;
            inner.pace_moves = true;
            let card = Arc::new(inner);
            let take = || card.take_guarded(1, HEAP[1] / 2, &Weak::new(), Allocation::Upload, true, 0, false, false).unwrap().unwrap().1;
            let places = [(); 8].map(|_| take());
            for p in places.into_iter().step_by(2) { card.give(p); }
            card.short.store(true, Relaxed);
            card.headroom.store(margin << 20, Relaxed);
            let hint = super::super::governor::Hint { recovering, rebound_window: true, ..Default::default() };
            lock(&card.heaps).rebounded[1] = Some(Instant::now() - Duration::from_millis(age));
            card.begins();
            card.choose_for(true, hint);
            assert_eq!(lock(&card.moves).is_empty(), expect);
            assert_eq!(card.counts.v32_relief.load(Relaxed), u64::from(expect));
            if expect {
                let p = take();
                assert_eq!(p, places[0]);
                card.give(p);
                card.choose_for(true, hint);
                assert!(!lock(&card.moves).is_empty());
                assert_eq!(card.counts.v32_relief.load(Relaxed), 1);
            }
            assert_eq!(card.counts.heap_calls.load(Relaxed), 4);
            for p in places.into_iter().skip(1).step_by(2) { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v28_rebound_only_postpones_one_optional_pass_and_leaves_uploads_open() {
        let Some(gpu) = Gpu::get() else { return };
        for (guard, margin, expect) in [(false, 300, false), (true, 255, false), (true, 300, true)] {
            let mut inner = Arc::into_inner(Card::new(&gpu.device).unwrap()).unwrap();
            inner.reuse_heaps = true;
            inner.pace_moves = true;
            let card = Arc::new(inner);
            let take = || card.take_guarded(0, HEAP[0] / 2, &Weak::new(), Allocation::Upload, true, 0, false, false)
                .unwrap().unwrap().1;
            let places = [(); 8].map(|_| take());
            for p in places.into_iter().step_by(2) { card.give(p); }
            card.short.store(true, Relaxed);
            card.headroom.store(margin << 20, Relaxed);
            let before = card.memory();
            let hint = super::super::governor::Hint { rebound_window: guard, ..Default::default() };
            lock(&card.heaps).rebounded[0] = Some(Instant::now());
            card.begins();
            card.choose_for(true, hint);
            assert_eq!(lock(&card.moves).is_empty(), expect);
            assert_eq!(card.counts.v28_deferred.load(Relaxed), u64::from(expect));
            assert_eq!(card.counts.v28_candidate_bytes.load(Relaxed), if expect { HEAP[0] / 2 } else { 0 });
            if expect {
                let p = take();
                assert_eq!(p, places[0]);
                card.give(p);
                card.choose_for(true, hint);
                assert!(!lock(&card.moves).is_empty());
                assert_eq!(card.counts.v28_deferred.load(Relaxed), 1);
            }
            assert_eq!(card.memory(), before);
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            for p in places.into_iter().skip(1).step_by(2) { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v34_local_fit_preserves_a_large_slot_only_in_the_early_upload_window() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        for (signal, tier, pending, hit) in [(true, 2, false, true), (true, 1, false, false),
            (false, 2, false, false), (true, 2, true, false)] {
            let card = v16_card(&gpu.device, true);
            let take = |n: u64| card.take_signalled(1, n << 20, &Weak::new(), Allocation::Upload,
                true, tier, super::super::governor::Hint { prefit: signal, ..Default::default() }).unwrap().unwrap().1;
            let large = take(16);
            let a = take(16);
            let mut small = take(8);
            let mut b = take(24);
            {
                let mut heaps = lock(&card.heaps);
                let slots = &mut heaps[1];
                let mut other = slots[1].take().unwrap();
                other.pending = pending;
                slots.resize_with(9, || None);
                slots.push(Some(other));
                small.heap = 9;
                b.heap = 9;
            }
            card.give(large);
            card.give(small);
            let placed = take(8);
            let next = take(16);
            assert_eq!(placed == small, hit);
            assert_eq!(next == large, hit);
            assert_eq!(card.counts.pressure_fits.load(Relaxed), 0);
            assert_eq!(card.counts.v34_fits.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.v34_upload_bytes.load(Relaxed), u64::from(hit) * (8 << 20));
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            assert_eq!(card.memory().0, if hit { 2 * HEAP[1] } else { 3 * HEAP[1] });
            lock(&card.heaps)[1][9].as_mut().unwrap().pending = false;
            for p in [placed, next, a, b] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v40_hidden_fit_checks_at_most_sixteen_span_lengths() {
        let spans = Stretches { free: BTreeMap::from([(0, 3), (6, 8)]), longest: 8 };
        let mut left = 16;
        for _ in 0..7 { assert!(!hidden_exact(&spans, 4, &mut left)); }
        assert_eq!(left, 2);
        assert!(hidden_exact(&spans, 3, &mut left));
        assert_eq!(left, 0);
        assert!(!hidden_exact(&spans, 3, &mut left));
    }

    #[test]
    fn v40_hidden_fit_preserves_a_large_slot_only_on_sustained_demotion() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |index: usize, active: bool, sustained: bool, mode: Allocation| {
            let mut inner = Arc::into_inner(v16_card(&gpu.device, true)).unwrap();
            inner.gap_guard &= active;
            let card = Arc::new(inner);
            let take = |mib: u64, how| card.take_signalled(1, mib << 20, &Weak::new(), how, true, 2,
                super::super::governor::Hint { guard_growth: true, pack_local: true, mid_trim: true,
                    retire_early: sustained, ..Default::default() }).unwrap().unwrap().1;
            // Two real heaps. The first has an 8 MiB hole. The second has a
            // 4 MiB hole masked by a 12 MiB gap, beyond the first eight slots.
            let large = take(8, Allocation::Upload);
            let a = take(24, Allocation::Upload);
            let mut small = take(4, Allocation::Upload);
            let mut b = take(16, Allocation::Upload);
            {
                let mut heaps = lock(&card.heaps);
                let slots = &mut heaps[1];
                assert_eq!((large.heap, small.heap, b.heap), (0, 1, 1));
                let other = slots[1].take().unwrap();
                slots.resize_with(index, || None);
                slots.push(Some(other));
                small.heap = index;
                b.heap = index;
            }
            card.give(large);
            card.give(small);
            {
                let mut heaps = lock(&card.heaps);
                let group = &mut heaps[1];
                let test = Counts::default();
                let pick = |group: &[Option<Heap>], done| {
                    find_heap(group, false, 4 << 20, true, true, true, true, Some((&test, done, false))).unwrap().0
                };
                let original = group[index].as_ref().unwrap().ready;
                group[index].as_mut().unwrap().ready = 7;
                assert_eq!(pick(group, 6), 0);
                assert_eq!(pick(group, 7), if index <= 24 { index } else { 0 });
                group[index].as_mut().unwrap().ready = u64::MAX;
                assert_eq!(pick(group, u64::MAX), 0);
                group[index].as_mut().unwrap().ready = original;
                group[index].as_mut().unwrap().pending = true;
                assert_eq!(pick(group, original), 0);
                group[index].as_mut().unwrap().pending = false;
                group[index].as_mut().unwrap().closing = Some(Instant::now());
                assert_eq!(pick(group, original), 0);
                group[index].as_mut().unwrap().closing = None;
            }
            let placed = take(4, mode);
            let wide = take(12, Allocation::Upload);
            let next = take(8, Allocation::Upload);
            let hit = card.gap_guard && sustained && index <= 24 && mode == Allocation::Upload;
            assert_eq!(placed == small, hit);
            assert_eq!(next == large, hit);
            assert_eq!(card.counts.v40_gap_hits.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.v40_gap_bytes.load(Relaxed), u64::from(hit) * (4 << 20));
            assert_eq!(card.counts.v40_gap_probes.load(Relaxed), u64::from(card.gap_guard && sustained && mode == Allocation::Upload));
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            let peak = card.memory().0;
            assert_eq!(peak, if hit { 2 * HEAP[1] } else { 3 * HEAP[1] });
            for p in [placed, wide, next, a, b] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
            peak >> 20
        };
        let base = run(9, false, true, Allocation::Upload);
        let packed = run(9, true, true, Allocation::Upload);
        run(24, true, true, Allocation::Upload);
        run(25, true, true, Allocation::Upload);
        run(9, true, false, Allocation::Upload);
        run(9, true, true, Allocation::Move);
        run(9, true, true, Allocation::OnlyFree);
        println!("v40 hidden fit fixture: baseline_mib={base} packed_mib={packed}");
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v27_pressure_packing_keeps_room_for_large_uploads_and_bounds_work() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |index: usize, pressure: bool, how: Allocation, closing: bool| {
            let card = v16_card(&gpu.device, true);
            let take = |n: u64, mode| card.take_guarded(1, n << 20, &Weak::new(), mode, true, 2, true, pressure)
                .unwrap().unwrap().1;
            let large = take(16, Allocation::Upload);
            let a = take(16, Allocation::Upload);
            let mut small = take(8, Allocation::Upload);
            let mut b = take(24, Allocation::Upload);
            // Sparse heap slots from prior releases. Only two actual heaps.
            {
                let mut heaps = lock(&card.heaps);
                let slots = &mut heaps[1];
                assert_eq!((small.heap, b.heap), (1, 1));
                let mut other = slots[1].take().unwrap();
                if closing { other.closing = Some(Instant::now()); }
                slots.resize_with(index, || None);
                slots.push(Some(other));
                small.heap = index;
                b.heap = index;
            }
            card.give(large);
            card.give(small);
            let placed = take(8, how);
            let next = take(16, Allocation::Upload);
            let hit = pressure && !closing && index <= 24 && how == Allocation::Upload;
            assert_eq!(placed == small, hit);
            assert_eq!(next == large, hit);
            assert_eq!(card.counts.pressure_fits.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.pressure_upload_bytes.load(Relaxed), u64::from(hit) * (8 << 20));
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            let peak = card.memory().0;
            assert_eq!(peak, if hit { 2 * HEAP[1] } else { 3 * HEAP[1] });
            for p in [placed, next, a, b] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
            peak
        };
        let original = run(9, false, Allocation::Upload, false);
        let packed = run(9, true, Allocation::Upload, false);
        run(24, true, Allocation::Upload, false);
        run(25, true, Allocation::Upload, false);
        run(9, true, Allocation::Upload, true);
        run(9, true, Allocation::OnlyFree, false);
        run(9, true, Allocation::Move, false);
        println!("v27 sparse texture fixture original={original} packed={packed} bytes");
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v21_small_texture_uploads_keep_contiguous_room_under_pressure() {
        check_fragmented_uploads(false);
    }

    #[test]
    fn v23_medium_uploads_fill_holes_without_affecting_compaction() {
        check_fragmented_uploads(true);
    }

    fn check_fragmented_uploads(guard: bool) {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |reuse, enabled, short, tier, purpose, kib: u64| {
            let card = v16_card(&gpu.device, reuse);
            let take = |n: u64, how| card.take_guarded(1, n << 10, &Weak::new(), how, enabled, tier, guard && reuse && how == Allocation::Upload, false).unwrap().unwrap().1;
            // [16 MiB free, 16 MiB live], [tiny free, live, 20 MiB free].
            let large = take(16384, Allocation::Upload);
            let live = take(16384, Allocation::Upload);
            let tiny = take(kib, Allocation::Upload);
            let mid = take(12288 - kib, Allocation::Upload);
            let wide = take(20480, Allocation::Upload);
            for p in [large, tiny, wide] { card.give(p); }
            card.short.store(short, Relaxed);
            let small = take(kib, purpose);
            let next = take(20480, Allocation::Upload);
            let last = take(16384, Allocation::Upload);
            let hit = reuse && enabled && purpose == Allocation::Upload && if kib >= 512 { short || tier >= 2 } else { guard && kib >= 256 };
            assert_eq!(small == tiny, hit);
            assert_eq!(next, wide);
            assert_eq!(last == large, hit);
            assert_eq!(card.counts.small_packs.load(Relaxed), u64::from(hit && kib >= 512));
            assert_eq!(card.counts.v23_packed.load(Relaxed), u64::from(hit && kib < 512));
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            let peak = card.memory().0;
            assert_eq!(peak, if hit { 2 * HEAP[1] } else { 3 * HEAP[1] });
            for p in [small, next, last, live, mid] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
            peak
        };
        let baseline = run(true, true, false, 1, Allocation::Upload, 512);
        let packed = run(true, true, false, 2, Allocation::Upload, 512);
        run(true, true, true, 0, Allocation::Upload, 960);
        let medium = run(true, true, true, 4, Allocation::Upload, 448);
        if guard {
            for kib in [192,256,320,384] { run(true, true, false, 2, Allocation::Upload, kib); }
            run(true, true, true, 4, Allocation::OnlyFree, 448);
            run(true, true, true, 4, Allocation::Move, 448);
            run(false, true, true, 4, Allocation::Upload, 448);
            println!("v23 448 KiB fixture guard={guard} peak={medium} bytes");
        }
        run(false, true, true, 4, Allocation::Upload, 512);
        run(true, false, true, 4, Allocation::Upload, 512);
        run(true, true, true, 4, Allocation::Move, 512);
        run(true, true, true, 4, Allocation::OnlyFree, 512);
        println!("v21 synthetic fragmented heaps baseline={baseline} packed={packed} bytes");
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v18_early_packing_uses_hidden_holes_without_growing_or_copying() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |adaptive, enabled, short, tier, purpose| {
            let card = v16_card(&gpu.device, adaptive);
            let take = |n: u64, how| card.take_at_tier(1, n << 20, &Weak::new(), how, enabled, tier).unwrap().unwrap().1;
            // [16 free][16 live] and [8 free][4 live][20 free].
            // Comparing only the two longest gaps misses the 8 MiB hole.
            let large = take(16, Allocation::Upload);
            let b = take(16, Allocation::Upload);
            let inner = take(8, Allocation::Upload);
            let d = take(4, Allocation::Upload);
            let largest = take(20, Allocation::Upload);
            for p in [large, inner, largest] { card.give(p); }
            card.short.store(short, Relaxed);
            let small = take(8, purpose);
            let big = take(20, Allocation::Upload);
            let last = take(16, Allocation::Upload);
            let hit = adaptive && enabled && (short || tier >= 2) && purpose == Allocation::Upload;
            assert_eq!(small == inner, hit);
            assert_eq!(last == large, hit);
            assert_eq!(big, largest);
            assert_eq!(card.counts.early_packs.load(Relaxed), u64::from(hit && !short));
            assert_eq!(card.counts.inner_exact.load(Relaxed), u64::from(hit));
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            let peak = card.memory().0;
            assert_eq!(peak, if hit { 2 * HEAP[1] } else { 3 * HEAP[1] });
            for p in [small, big, last, b, d] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
            peak
        };
        let before = run(true, true, false, 1, Allocation::Upload);
        let early = run(true, true, false, 2, Allocation::Upload);
        println!("v18 synthetic texture heap peak before={before} early={early} bytes");
        run(true, true, true, 4, Allocation::Upload);
        run(false, true, true, 4, Allocation::Upload);
        run(true, false, false, 2, Allocation::Upload);
        run(true, true, false, 2, Allocation::Move);
        run(true, true, true, 4, Allocation::OnlyFree);
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v18_hidden_fit_search_is_bounded_and_excludes_closing_heaps() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        for gaps in [16, 17] {
            let card = v16_card(&gpu.device, true);
            let take = |n: u64| card.take_at_tier(0, n << 10, &Weak::new(), Allocation::Upload, true, 0).unwrap().unwrap().1;
            let first = take(512);
            let rest = take(3584);
            // One final large gap follows the alternating 128/64 KiB spans.
            let (free, occupied): (Vec<_>, Vec<_>) = (1..gaps).map(|_| (take(128), take(64))).unzip();
            card.give(first);
            for p in free { card.give(p); }
            {
                let mut heaps = lock(&card.heaps);
                let group = &mut heaps[0];
                assert_eq!(group[1].as_ref().unwrap().stretches.free.len(), gaps);
                let find = |group: &[Option<Heap>]| open_heap(group, false, 128 << 10, true, true, true);
                assert_eq!(find(group), Some(if gaps == 16 { (1, Hole::InnerExact) } else { (0, Hole::First) }));
                group[1].as_mut().unwrap().closing = Some(Instant::now());
                assert_eq!(find(group), Some((0, Hole::First)));
            }
            card.give(rest);
            for p in occupied { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v16_tighter_upload_leaves_a_large_span_for_the_next_texture() {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |adaptive, short, purpose| {
            let card = v16_card(&gpu.device, adaptive);
            let take = |n, how| card.take_with_policy(1, n, &Weak::new(), how, true).unwrap().unwrap().1;
            // Keep a 16 MiB hole in the first heap and a 10 MiB hole in
            // the next. Neither is an exact fit for the 8 MiB request.
            let large = take(16 << 20, Allocation::Upload);
            let b = take(16 << 20, Allocation::Upload);
            let medium = take(10 << 20, Allocation::Upload);
            let d = take(22 << 20, Allocation::Upload);
            card.give(large);
            card.give(medium);
            card.short.store(short, Relaxed);
            let small = take(8 << 20, purpose);
            let next = take(16 << 20, Allocation::Upload);
            let tight = adaptive && short && purpose == Allocation::Upload;
            assert_eq!(small.heap == medium.heap, tight);
            assert_eq!(next == large, tight);
            assert_eq!(card.counts.tighter_uploads.load(Relaxed), u64::from(tight));
            assert_eq!(card.counts.exact_holes.load(Relaxed), 0);
            let peak = card.memory().0;
            for p in [small, next, b, d] { card.give(p); }
            card.empties();
            assert_eq!(card.memory(), (0, 0));
            peak
        };
        let original = run(false, true, Allocation::Upload);
        let adaptive = run(true, true, Allocation::Upload);
        println!("v16 synthetic texture heap peak original={original} adaptive={adaptive} bytes");
        assert_eq!((original, adaptive), (3 * HEAP[1], 2 * HEAP[1]));
        assert_eq!(run(true, false, Allocation::Upload), original);
        assert_eq!(run(true, true, Allocation::OnlyFree), original);
        assert_eq!(run(true, true, Allocation::Move), original);
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v16_pending_upload_reuse_respects_copy_start_pressure_and_original() {
        check_pending_upload(false);
    }

    #[test]
    fn v23_growth_guard_reuses_only_an_unstarted_optional_source() {
        check_pending_upload(true);
    }

    fn check_pending_upload(guard: bool) {
        let gpu = Gpu::get().expect("texture heap test requires D3D12");
        let run = |adaptive, pending, margin| {
            let card = v16_card(&gpu.device, adaptive);
            let take = |n| card.take_with_policy(1, n, &Weak::new(), Allocation::Upload, true).unwrap().unwrap().1;
            let a = take(24 << 20);
            let b = take(8 << 20);
            let key = described(3, 2048, 1024, 1, 1, 28);
            let tex = Tex::new(&card, &key, &tiles::layout(&key).unwrap(), 0);
            let old = tex.there().unwrap();
            let p = old.place;
            assert_eq!((p.heap, p.bytes), (1, 8 << 20));
            card.give(b);
            // The move is feasible, but an incoming 16 MiB texture would
            // otherwise require a whole new heap before that move finishes.
            {
                let mut heaps = lock(&card.heaps);
                let h = heaps[1][p.heap].as_mut().unwrap();
                h.closing = Some(Instant::now());
                h.pending = pending;
            }
            lock(&card.moves).push_back((Arc::downgrade(&tex), Relocate::OnlyFree { heap: p.heap, at: p.at }));
            card.short.store(margin < SHORT as i64, Relaxed);
            card.headroom.store(margin, Relaxed);
            let upload = card.take_guarded(1, 16 << 20, &Weak::new(), Allocation::Upload, true, 2, guard && adaptive, false).unwrap().unwrap().1;
            let reused = adaptive && pending && (margin < URGENT || guard);
            assert_eq!(card.counts.v23_reopened.load(Relaxed), u64::from(reused && margin >= URGENT));
            assert_eq!(upload.heap == p.heap, reused);
            assert_eq!(card.counts.pending_reused.load(Relaxed), u64::from(reused && margin < URGENT));
            assert_eq!(card.memory().0, if reused { 2 * HEAP[1] } else { 3 * HEAP[1] });
            if reused {
                assert!(upload.at >= p.at + p.bytes);
                let mut worker = Worker::default();
                worker.moves(&card);
                assert!(worker.flights.is_empty() && lock(&card.moves).is_empty());
                assert!(Arc::ptr_eq(&old, &tex.there().unwrap()));
            }
            card.give(a);
            card.give(upload);
        };
        run(true, true, URGENT - 1);
        run(true, false, URGENT - 1);
        run(true, true, URGENT);
        run(false, true, URGENT - 1);
        run(true, true, 810 << 20);
        run(true, false, 810 << 20);
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn v11_growth_needs_fresh_and_cached_margin_after_the_allocation() {
        let n = HEAP[1];
        let need = URGENT as u64 + n;
        let enough = Some((need + 10, 10));
        assert!(has_margin(enough, need as i64, n, false));
        assert!(!has_margin(enough, need as i64 - 1, n, false));
        assert!(!has_margin(Some((need + 9, 10)), need as i64, n, false));
        assert!(!has_margin(None, i64::MAX, n, false));
        assert!(!has_margin(enough, i64::MAX, n, true));
        assert!(!has_margin(Some((100, 200)), i64::MAX, 0, false));
        assert!(!has_margin(enough, -1, 0, false));
    }

    #[test]
    fn v26_reuse_a_retired_heap_only_for_a_real_upload_under_pressure() {
        let Some(gpu) = Gpu::get() else { return };
        for (enabled, short, pending, resident, expected) in [
            (true, true, false, true, true),
            (false, true, false, true, false),
            (true, false, false, true, false),
            (true, true, true, true, false),
            (true, true, false, false, false),
        ] {
            let card = v16_card(&gpu.device, true);
            card.recycle_heaps.set(enabled).unwrap();
            card.short.store(short, Relaxed);
            let take = |how| card.take_with_policy(0, HEAP[0], &Weak::new(), how, true).unwrap().map(|(_, p)| p);
            let p = take(Allocation::Upload).unwrap();
            card.give(p);
            {
                let mut heaps = lock(&card.heaps);
                let h = heaps[0][p.heap].as_mut().unwrap();
                h.closing = Some(Instant::now());
                h.pending = pending;
                if !resident { h.ready = u64::MAX; }
            }
            assert!(take(Allocation::OnlyFree).is_none());
            let next = take(Allocation::Upload).unwrap();
            assert_eq!(next.heap == p.heap, expected);
            assert_eq!(card.counts.heap_calls.load(Relaxed), if expected { 1 } else { 2 });
            assert_eq!(card.counts.recycled_capacity.load(Relaxed), if expected { HEAP[0] } else { 0 });
            card.give(next);
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v30_lead_reuses_a_dead_slot_without_touching_live_or_overrunning_the_turn() {
        let Some(gpu) = Gpu::get() else { return };
        let card = v16_card(&gpu.device, true);
        card.recycle_heaps.set(true).unwrap();
        card.short.store(false, Relaxed);
        let key = described(3, 64, 64, 1, 1, 28);
        let layout = tiles::layout(&key).unwrap();
        let texture = || Tex::new(&card, &key, &layout, 0).there().unwrap();
        let lead = || super::super::governor::Hint { retire_lead: true, ..Default::default() };
        let held = texture();
        let earlier = texture();
        let latest = texture();
        let slot = latest.place;
        drop(earlier);
        drop(latest);
        let queued = lock(&card.graves);
        assert_eq!(Worker::recycle_before(&card, false, 1, lead), 0);
        drop(queued);
        assert_eq!(Worker::recycle_before(&card, false, 1, Default::default), 0);
        assert_eq!(Worker::recycle_before(&card, false, 1, lead), 1);
        assert_eq!(Worker::recycle_before(&card, false, 0, lead), 0);
        assert_eq!(lock(&card.graves).len(), 1);
        let replacement = texture();
        assert_eq!(replacement.place, slot);
        assert_ne!(replacement.place, held.place);
        assert_eq!(card.counts.v30_batches.load(Relaxed), 1);
        assert_eq!(card.counts.v30_partial.load(Relaxed), 1);
        assert_eq!(card.counts.v30_retired_bytes.load(Relaxed), slot.bytes);
        assert_eq!(card.counts.v29_batches.load(Relaxed), 0);
        drop((held, replacement));
        Worker::recycle(&card);
        assert_eq!(card.counts.alive.load(Relaxed), 0);
        card.empties();
        assert_eq!(card.memory(), (0, 0));
    }

    #[test]
    fn v44_priority_reuses_a_large_dead_slot_without_extra_retirements() {
        let gpu = Gpu::get().expect("v44 priority requires a D3D12 test device");
        for enabled in [false, true] {
            let card = v16_card(&gpu.device, true);
            card.recycle_heaps.set(true).unwrap();
            let texture = |side| {
                let key = described(3, side, side, 1, 1, 28);
                let layout = tiles::layout(&key).unwrap();
                Tex::new(&card, &key, &layout, 0).there().unwrap()
            };
            let large = texture(1024);
            let slot = large.place;
            let mut live = Vec::new();
            let mut small = Vec::new();
            for i in 0..EARLY_RETIRE {
                if i % 8 == 0 { live.push(texture(256)); }
                small.push(texture(256));
            }
            let unit = small[0].place;
            assert_eq!(unit.kind, 1);
            assert_eq!(unit.heap, slot.heap);
            assert!(unit.bytes <= (256 << 10) && slot.bytes > 8 * unit.bytes);
            let take = || card.take_with_policy(1, slot.bytes, &Weak::new(), Allocation::OnlyFree, true)
                .unwrap().map(|(_, p)| p);
            let rest = card.memory().1;
            let fill = card.take_with_policy(1, rest, &Weak::new(), Allocation::OnlyFree, true).unwrap().unwrap().1;
            let in_list = large.clone();
            drop(large);
            assert!(lock(&card.graves).is_empty());
            drop(in_list);
            drop(small);
            assert!(take().is_none());
            {
                let mut q = lock(&card.graves);
                assert_eq!(q.len(), EARLY_RETIRE + 1);
                let mut heaps = lock(&card.heaps);
                Worker::prioritize_retired(&card, &mut q, 1);
                assert_eq!(q[0].1, slot);
                let h = heaps[1][slot.heap].as_mut().unwrap();
                h.pending = true;
                drop(heaps);
                Worker::prioritize_retired(&card, &mut q, 1);
                assert_eq!(q[0].1, slot);
                lock(&card.heaps)[1][slot.heap].as_mut().unwrap().pending = false;
                q[0].1.ready = u64::MAX;
                Worker::prioritize_retired(&card, &mut q, 1);
                assert_eq!(q[0].1.ready, u64::MAX);
                q[0].1 = slot;
            }
            let hint = || super::super::governor::Hint { retire_early: true, priority_retire: enabled, ..Default::default() };
            assert_eq!(Worker::recycle_before(&card, true, EARLY_RETIRE, hint), EARLY_RETIRE);
            assert_eq!(lock(&card.graves).len(), 1);
            assert_eq!(card.counts.v44_promoted.load(Relaxed), u64::from(enabled));
            assert_eq!(card.counts.v44_promoted_bytes.load(Relaxed), slot.bytes * u64::from(enabled));
            assert_eq!(card.counts.v44_postponed_bytes.load(Relaxed), unit.bytes * u64::from(enabled));
            let reuse = take();
            assert_eq!(reuse, enabled.then_some(slot));
            if let Some(p) = reuse { card.give(p); }
            card.give(fill);
            drop(live);
            Worker::recycle(&card);
            assert_eq!(card.counts.alive.load(Relaxed), 0);
            card.empties();
            assert_eq!(card.memory(), (0, 0));
        }
    }

    #[test]
    fn v29_early_retire_bounds_bursts_and_preserves_live_slots() {
        let active = || super::super::governor::Hint { retire_early: true, ..Default::default() };
        let Some(gpu) = Gpu::get() else { return };
        let card = v16_card(&gpu.device, true);
        card.recycle_heaps.set(true).unwrap();
        card.short.store(true, Relaxed);
        let key = described(3, 64, 64, 1, 1, 28);
        let layout = tiles::layout(&key).unwrap();
        let texture = || Tex::new(&card, &key, &layout, 0).there().unwrap();
        let held = texture();
        let size = held.place.bytes;
        for _ in 0..EARLY_RETIRE + 3 { drop(texture()); }
        let queued = lock(&card.graves);
        assert_eq!(queued.len(), EARLY_RETIRE + 3);
        assert_eq!(Worker::recycle_before(&card, true, EARLY_RETIRE, active), 0);
        drop(queued);
        assert_eq!(Worker::recycle_before(&card, true, EARLY_RETIRE, Default::default), 0);
        assert_eq!(Worker::recycle_before(&card, true, EARLY_RETIRE, active), EARLY_RETIRE);
        assert_eq!(Worker::recycle_before(&card, false, 0, active), 0);
        assert_eq!(lock(&card.graves).len(), 3);
        assert_eq!(card.counts.alive_bytes.load(Relaxed), 4 * size);
        assert_eq!(card.counts.v29_partial.load(Relaxed), 1);
        assert_eq!(card.counts.v29_retired_bytes.load(Relaxed), EARLY_RETIRE as u64 * size);
        Worker::recycle(&card);
        assert_eq!(card.counts.alive_bytes.load(Relaxed), size);
        drop(texture());
        let ordinary = Worker::recycle_before(&card, true, EARLY_RETIRE, || panic!("original path"));
        assert_eq!(ordinary, 1);
        card.short.store(false, Relaxed);
        drop(texture());
        assert_eq!(Worker::recycle_before(&card, false, EARLY_RETIRE - ordinary, Default::default), 0);
        assert_eq!(Worker::recycle_before(&card, false, EARLY_RETIRE - ordinary, active), 1);
        assert_eq!(card.counts.v29_batches.load(Relaxed), 2);
        assert_eq!(card.counts.v29_retired_bytes.load(Relaxed), (EARLY_RETIRE as u64 + 1) * size);
        drop(held);
        Worker::recycle(&card);
        assert_eq!(card.counts.alive_bytes.load(Relaxed), 0);
        assert_eq!(card.counts.alive.load(Relaxed), 0);
        card.empties();
        assert_eq!(card.memory(), (0, 0));
    }

    #[test]
    fn v26_recycle_waits_for_last_reference_and_leaves_normal_cleanup_intact() {
        let Some(gpu) = Gpu::get() else { return };
        let card = v16_card(&gpu.device, true);
        card.recycle_heaps.set(true).unwrap();
        let key = described(3, 64, 64, 1, 1, 28);
        let tex = Tex::new(&card, &key, &tiles::layout(&key).unwrap(), 0);
        let held = tex.there().unwrap();
        let bytes = held.place.bytes;
        drop(tex);
        card.short.store(true, Relaxed);
        Worker::recycle_before(&card, true, EARLY_RETIRE, Default::default);
        assert_eq!(card.counts.alive_bytes.load(Relaxed), bytes);
        drop(held);
        card.short.store(false, Relaxed);
        Worker::recycle_before(&card, true, EARLY_RETIRE, Default::default);
        assert_eq!(card.counts.alive_bytes.load(Relaxed), bytes);
        card.short.store(true, Relaxed);
        Worker::recycle_before(&card, true, EARLY_RETIRE, Default::default);
        Worker::recycle(&card);
        assert_eq!(card.counts.early_retired_bytes.load(Relaxed), bytes);
        assert_eq!(card.counts.alive_bytes.load(Relaxed), 0);
        assert_eq!(card.counts.alive.load(Relaxed), 0);
        card.empties();
        assert_eq!(card.memory(), (0, 0));
    }

    #[test]
    fn v25_idle_heap_guard_leaves_live_and_recently_reused_heaps_alone() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).unwrap();
        let take = || card.take(0, HEAP[0], &Weak::new(), Allocation::Upload).unwrap().unwrap().1;
        let (live, first, second) = (take(), take(), take());
        card.give(first);
        card.give(second);
        let hint = super::super::governor::Hint { idle_guard: true, ..Default::default() };
        let age = || {
            let mut heaps = lock(&card.heaps);
            for h in heaps[0].iter_mut().flatten().filter(|h| h.used == 0) {
                h.empty = Some(Instant::now() - Duration::from_secs(1));
            }
        };
        card.short.store(false, Relaxed);
        age();
        Worker::tidy_with(&card, false);
        assert_eq!(card.memory(), (3*HEAP[0], 2*HEAP[0]));
        lock(&card.heaps).rebounded[0] = Some(Instant::now());
        Worker::tidy_policy(&card, false, hint);
        assert_eq!(card.memory(), (3*HEAP[0], 2*HEAP[0]));
        lock(&card.heaps).rebounded[0] = None;
        Worker::tidy_policy(&card, false, hint);
        Worker::tidy_policy(&card, false, hint);
        assert_eq!(card.memory(), (2*HEAP[0], HEAP[0]));
        assert_eq!(card.counts.idle_releases.load(Relaxed), 1);
        assert_eq!(card.counts.idle_release_bytes.load(Relaxed), HEAP[0]);
        card.give(live);
        card.empties();
        assert_eq!(card.memory(), (0, 0));
    }

    #[test]
    fn v11_spare_is_bounded_upload_only_and_released_in_an_emergency() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).unwrap();
        let take = |how| card.take(0, HEAP[0], &Weak::new(), how).unwrap().map(|(_, p)| p);
        let a = take(Allocation::Upload).unwrap();
        let b = take(Allocation::Upload).unwrap();
        card.give(a);
        card.give(b);
        card.short.store(true, Relaxed);
        Worker::tidy_with(&card, true);
        Worker::tidy_with(&card, true);
        assert_eq!(card.memory(), (HEAP[0], HEAP[0]));
        assert_eq!(card.counts.spare_saves.load(Relaxed), 1);
        assert!(take(Allocation::OnlyFree).is_none());
        let again = take(Allocation::Upload).unwrap();
        assert_eq!(card.counts.spare_hits.load(Relaxed), 1);
        assert_eq!(card.counts.heap_calls.load(Relaxed), 2);
        card.give(again);
        Worker::tidy_with(&card, true);
        Worker::tidy_with(&card, false);
        assert_eq!(card.memory(), (0, 0));
        card.give(take(Allocation::Upload).unwrap());
        Worker::tidy_with(&card, true);
        card.empties();
        assert_eq!(card.memory(), (0, 0));
    }

    #[test]
    fn v11_copy_queue_completes_after_texture_residency_or_sync_fallback() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).unwrap();
        let key = described(3, 64, 64, 1, 1, 28);
        let tex = Tex::new(&card, &key, &tiles::layout(&key).unwrap(), 0);
        let _ = card.budget();
        card.begins();
        let made = tex.for_copy().unwrap();
        // SAFETY: this test is the only sender on this private copy queue.
        unsafe {
            card.queue.Signal(&card.fence, 1).unwrap();
            card.fence.SetEventOnCompletion(1, HANDLE::default()).unwrap();
        }
        assert!(card.resident(made.place.ready));
        assert!(Arc::ptr_eq(&made, &tex.there().unwrap()));
        let mut growth = lock(&card.growth);
        card.reap(&mut growth);
        assert!(growth.pending.is_none());
        assert_eq!(card.counts.heap_calls.load(Relaxed), 1);
        assert_eq!(card.counts.async_heaps.load(Relaxed), u64::from(made.place.ready != 0));
        println!("v1.1.0 texture residency token={} fallback={} (0 token means synchronous)", made.place.ready, card.counts.async_fallbacks.load(Relaxed));
    }

    #[test]
    fn r21_moves_share_the_budget_and_a_large_first_texture_cannot_block_the_queue() {
        let mut p = MovePace::default();
        p.turn(100);
        assert!(p.fits(FRAME_MOVES[0], HEAP[1]));
        p.add(HEAP[1]);
        p.turn(100);
        assert!(!p.fits(FRAME_MOVES[1], 1));
        p.turn(101);
        for _ in 0..48 { assert!(p.fits(FRAME_MOVES[0], 4096)); p.add(4096); }
        assert!(!p.fits(FRAME_MOVES[0], 1));
        assert!(p.fits(FRAME_MOVES[1], 1));
        p.turn(102);
        p.add(8 << 20);
        assert!(!p.fits(FRAME_MOVES[0], 1));
        assert!(p.fits(FRAME_MOVES[1], 8 << 20));
        p.add(8 << 20);
        assert!(!p.fits(FRAME_MOVES[1], 1));
    }

    #[test]
    fn r21_loading_a_stalled_frame_or_urgent_pressure_keeps_the_old_route() {
        assert!(!moving_window(URGENT * 2, 0, 0));
        assert!(!moving_window(URGENT - 1, 100, 100));
        assert!(moving_window(URGENT, 100, 349));
        assert!(!moving_window(URGENT, 100, 350));
    }

    #[test]
    fn v22_rebounds_only_defer_optional_work_for_healthy_active_frames() {
        let room = 384 << 20;
        let guard = |recent, left, active, healthy, free| {
            v22_rebound_guard(recent, left, active, healthy, free, 1024 << 20, 32 << 20)
        };
        assert!(guard(true, room, true, true, 120 << 20));
        assert!(guard(true, room, true, true, 159 << 20));
        assert!(!guard(true, room, true, true, 160 << 20));
        assert!(!guard(false, room, true, true, 120 << 20));
        assert!(!guard(true, room-1, true, true, 120 << 20));
        assert!(!guard(true, room, false, true, 120 << 20));
        assert!(!guard(true, room, true, false, 120 << 20));
        assert!(!v22_rebound_guard(true, room, true, true, 24 << 20, 96 << 20, 32 << 20));
    }

    #[test]
    fn r21_rebound_counts_once_per_kind_and_cools_down() {
        let now = Instant::now();
        let mut h = Heaps::default();
        h.compacted = [Some(now); 2];
        assert!(h.grew(0, now));
        assert!(!h.grew(0, now) && !h.grew(1, now + REBOUND));
        assert!(h.calm(0, now) && !h.calm(1, now) && !h.calm(0, now + CALM));
    }

    #[test]
    fn r21_pending_moves_keep_fifo_across_budget_wakes_and_skip_dead_references() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).unwrap();
        let key = described(3, 64, 64, 1, 1, 28);
        let layout = tiles::layout(&key).unwrap();
        let all: Vec<_> = (0..51).map(|_| Tex::new(&card, &key, &layout, 0)).collect();
        assert!(all.iter().all(|t| t.there().is_some()));
        let mut pace = MovePace::default();
        card.begins();
        lock(&card.moves).push_back((Weak::new(), Relocate::Normal));
        lock(&card.moves).extend(all.iter().map(|t| (Arc::downgrade(t), Relocate::Normal)));
        let first = card.paced_moves(&mut pace);
        assert_eq!(first.len(), 48);
        for ((t, _), source) in first.iter().zip(&all) {
            assert!(Arc::ptr_eq(t, source));
            pace.add(t.bytes());
        }
        assert!(card.paced_moves(&mut pace).is_empty());
        assert_eq!(lock(&card.moves).len(), 3);
        assert!(card.move_wait.load(Relaxed));
        card.begins();
        if card.pace_moves { assert!(!card.move_wait.load(Relaxed)); }
        let last = card.paced_moves(&mut pace);
        assert_eq!(last.len(), 3);
        assert!(last.iter().zip(&all[48..]).all(|((t, _), source)| Arc::ptr_eq(t, source)));
        assert!(lock(&card.moves).is_empty());
    }

    #[test]
    fn r21_start_signals_a_busy_upload_queue_without_taking_its_lock() {
        let jobs = Mutex::new(VecDeque::new());
        let busy = AtomicU64::new(0);
        let held = lock(&jobs);
        assert!(wake_for_jobs(&jobs, &busy));
        drop(held);
        assert!(!wake_for_jobs(&jobs, &busy));
        assert_eq!(busy.load(Relaxed), 1);
    }

    #[test]
    fn r20_only_contiguous_aligned_holes_count_and_are_consumed_once() {
        for step in STEP {
            let mut p = Preview::new();
            let mut holes = Stretches::of(0);
            holes.free = BTreeMap::from([(0, 3 * step), (4 * step, 2 * step)]);
            p.append(0, step, Some((&holes, true))).unwrap();
            assert!(!p.place(1, 4 * step, true));
            assert!(p.place(1, 2 * step, true));
            assert!(p.place(1, 3 * step, true));
            assert!(!p.place(1, step, true));
            assert_eq!(holes.free[&0], 3 * step);
            holes.free = BTreeMap::from([(1, step)]);
            assert!(p.append(1, step, Some((&holes, true))).is_none());
            holes.free = BTreeMap::from([(0, step + 1)]);
            assert!(p.append(1, step, Some((&holes, true))).is_none());
        }
    }

    #[test]
    fn r20_preview_matches_r14_exact_holes_and_bounded_lookahead() {
        for (pack, neighbour, busy) in [(true, 8, true), (true, 9, true), (false, 1, true), (true, 1, false)] {
            let mut p = Preview::new();
            let step = STEP[1];
            p.append(0, step, Some((&Stretches::of(2 * step), true))).unwrap();
            for i in 1..neighbour { p.append(i, step, None).unwrap(); }
            p.append(neighbour, step, Some((&Stretches::of(step), busy))).unwrap();
            assert!(p.place(neighbour + 1, step, pack));
            assert_eq!(p.place(neighbour + 1, 2 * step, pack), pack && busy && neighbour <= 8);
        }
    }

    #[test]
    fn r20_excessive_fragmentation_is_inconclusive() {
        let mut p = Preview::new();
        let step = STEP[0];
        let mut holes = Stretches::of(0);
        holes.free = (0..=CHECK_SPANS).map(|i| (i as u64 * 2 * step, step)).collect();
        assert_eq!(p.append(0, step, Some((&holes, true))), None);
    }

    #[test]
    fn r20_fragmented_destinations_skip_the_emptiest_and_allow_a_feasible_alternative() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).unwrap();
        let piece = HEAP[0] / 8;
        let reserve = |bytes| card.take(0, bytes, &Weak::new(), Allocation::Upload).unwrap().unwrap().1;
        let places = [(); 32].map(|_| reserve(piece));
        let source = reserve(2 * piece);
        for p in places.into_iter().step_by(2) { card.give(p); }
        card.short.store(true, Relaxed);
        let before = card.memory();
        {
            let mut heaps = lock(&card.heaps);
            // These four heaps can receive, but are cooling down as sources.
            for h in heaps[0][..4].iter_mut().flatten() { h.rests = Some(Instant::now()); }
        }
        card.choose_with(true);
        assert!(lock(&card.moves).is_empty());
        assert_eq!(card.counts.preflight_reject.load(Relaxed), 1);
        lock(&card.heaps)[0][0].as_mut().unwrap().rests = None;
        card.choose_with(true);
        let heaps = lock(&card.heaps);
        assert!(heaps[0][source.heap].as_ref().unwrap().closing.is_none());
        assert!(heaps[0][0].as_ref().unwrap().pending);
        drop(heaps);
        assert_eq!(card.counts.preflight_fit.load(Relaxed), 1);
        assert_eq!(card.counts.preflight_alternate.load(Relaxed), 1);
        assert_eq!(card.memory(), before);
    }

    #[test]
    fn allocation_answers_match_the_device_descriptor_and_alignment_policy() {
        let sizes = Sizes::default();
        let d = D3D12_RESOURCE_DESC1 { Width: 32, Height: 32, ..Default::default() };
        let small = |desc: &D3D12_RESOURCE_DESC1| {
            assert_eq!(desc.Alignment, STEP[0]);
            D3D12_RESOURCE_ALLOCATION_INFO { SizeInBytes: 8192, Alignment: STEP[0] }
        };
        let first = sizes.query(d, true, small);
        assert_eq!((first.0, first.1, first.2.Alignment), (0, 8192, STEP[0]));
        assert_eq!(sizes.query(d, true, |_| panic!("duplicate query")), first);

        let regular = |desc: &D3D12_RESOURCE_DESC1| {
            assert_eq!(desc.Alignment, 0);
            D3D12_RESOURCE_ALLOCATION_INFO { SizeInBytes: STEP[1], Alignment: STEP[1] }
        };
        assert_eq!(sizes.query(d, false, regular), (1, STEP[1], d));
        let other = D3D12_RESOURCE_DESC1 { Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, ..d };
        assert_eq!(
            sizes.query(other, true, |desc| {
                if desc.Alignment == STEP[0] { D3D12_RESOURCE_ALLOCATION_INFO { SizeInBytes: u64::MAX, Alignment: STEP[1] } } else { regular(desc) }
            }),
            (1, STEP[1], other)
        );
        assert_eq!(sizes.query(other, true, |_| panic!("duplicate fallback")), (1, STEP[1], other));
        assert_eq!(sizes.hits.load(Relaxed), 2);
    }

    #[test]
    fn allocation_failures_and_busy_cache_do_not_block_or_poison_later_queries() {
        let sizes = Sizes::default();
        let d = D3D12_RESOURCE_DESC1::default();
        let answer = |bytes| D3D12_RESOURCE_ALLOCATION_INFO { SizeInBytes: bytes, Alignment: STEP[1] };
        assert_eq!(sizes.query(d, false, |_| answer(u64::MAX)).1, u64::MAX);
        let write = sizes.entries.write().unwrap();
        assert!(write.is_empty());
        assert_eq!(sizes.query(d, false, |_| answer(STEP[1])).1, STEP[1]);
        drop(write);
        for width in 0..=SIZE_LIMIT {
            sizes.query(D3D12_RESOURCE_DESC1 { Width: width as u64, ..d }, false, |_| answer(STEP[1]));
        }
        assert_eq!(sizes.entries.read().unwrap().len(), SIZE_LIMIT);
        assert_eq!(sizes.hits.load(Relaxed), 0);
    }

    #[test]
    fn r14_exact_holes_preserve_a_contiguous_upload_under_pressure() {
        let gpu = Gpu::get().expect("R14 heap test requires D3D12");
        let run = |enabled: bool, pressure: bool, request: Allocation| {
            let card = Card::new(&gpu.device).unwrap();
            let piece = HEAP[1] / 4;
            let reserve = |bytes, purpose| card.take_with_policy(1, bytes, &Weak::new(), purpose, enabled).unwrap().unwrap().1;
            // Two occupied local heaps, with one 16 MiB and one 8 MiB hole.
            let large = reserve(2 * piece, Allocation::Upload);
            let b = reserve(2 * piece, Allocation::Upload);
            let exact = reserve(piece, Allocation::Upload);
            let d = reserve(3 * piece, Allocation::Upload);
            card.give(large);
            card.give(exact);
            assert_eq!(card.memory(), (2 * HEAP[1], 3 * piece));
            card.short.store(pressure, Relaxed);
            let small = reserve(piece, request);
            let next = reserve(2 * piece, Allocation::Upload);
            let peak = card.memory().0;
            let packed = enabled && pressure && request != Allocation::Move;
            assert_eq!(small == exact, packed);
            assert_eq!(next == large, packed);
            assert_eq!(card.counts.exact_holes.load(Relaxed), u64::from(packed));
            assert_eq!(card.counts.exact_bytes.load(Relaxed), u64::from(packed) * piece);
            assert_eq!(card.counts.moved.load(Relaxed), 0);
            for p in [small, next, b, d] {
                assert!(lock(&card.heaps)[p.kind][p.heap].as_ref().unwrap().of.contains_key(&p.at));
                card.give(p);
            }
            card.short.store(true, Relaxed);
            Worker::tidy(&card);
            assert_eq!(card.memory(), (0, 0));
            peak
        };
        let baseline = run(false, true, Allocation::Upload);
        let packed = run(true, true, Allocation::Upload);
        println!("R14 synthetic file heap peak: first_fit={baseline} exact_fit={packed} bytes");
        assert_eq!((baseline, packed), (3 * HEAP[1], 2 * HEAP[1]));
        assert_eq!(run(true, true, Allocation::OnlyFree), packed);
        assert_eq!(run(true, false, Allocation::Upload), baseline);
        assert_eq!(run(true, true, Allocation::Move), baseline);
    }

    #[test]
    fn r14_exact_holes_respect_closing_and_system_memory() {
        let gpu = Gpu::get().expect("R14 heap test requires D3D12");
        let card = Card::new(&gpu.device).unwrap();
        let part = HEAP[0] / 4;
        let reserve = |bytes| card.take(0, bytes, &Weak::new(), Allocation::Upload).unwrap().unwrap().1;
        let first = reserve(2 * part);
        let second = reserve(3 * part);
        {
            let mut heaps = lock(&card.heaps);
            let small = &mut heaps[0];
            assert_eq!(open_heap(small, false, part, true, true, false), Some((1, Hole::Exact)));
            small[1].as_mut().unwrap().closing = Some(Instant::now());
            assert_eq!(open_heap(small, false, part, true, true, false), Some((0, Hole::First)));
            small[1].as_mut().unwrap().closing = None;
            small[1].as_mut().unwrap().beside = true;
            assert_eq!(open_heap(small, false, part, true, true, false), Some((0, Hole::First)));
            assert_eq!(open_heap(small, true, part, true, true, false), Some((1, Hole::First)));
            small[1].as_mut().unwrap().beside = false;
        }
        card.give(first);
        card.give(second);
        card.short.store(true, Relaxed);
        Worker::tidy(&card);
        assert_eq!(card.memory(), (0, 0));
    }

    // Tequila v0.8.1 regression test, with Private's original 2-heap fragmentation threshold.
    #[test]
    fn private_failed_compaction_keeps_the_texture_and_reopens_the_source() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).unwrap();
        let reserve = || card.take(1, HEAP[1] / 8, &Weak::new(), Allocation::Upload).unwrap().unwrap().1;
        let places = [(); 32].map(|_| reserve());
        let key = described(3, 2048, 1024, 1, 1, 28);
        let tex = Tex::new(&card, &key, &tiles::layout(&key).unwrap(), 0);
        let old = tex.there().unwrap();
        // 64 MiB free in sixteen separate 4 MiB holes. No hole can hold the 8 MiB image.
        places.into_iter().step_by(2).for_each(|p| card.give(p));
        card.short.store(true, Relaxed);
        let before = card.memory();
        card.choose_with(false); // Exercise the post-selection failure path independently of R20.
        assert_eq!(lock(&card.moves).len(), 1);
        let mut worker = Worker::default();
        worker.moves(&card);
        assert!(worker.flights.is_empty());
        assert!(Arc::ptr_eq(&old, &tex.there().unwrap()));
        assert_eq!(card.counts.failed.load(Relaxed), 0);
        assert_eq!(card.counts.stubborn.load(Relaxed), 1);
        assert_eq!(card.memory(), before);
        let (_, place) = card.take(1, old.place.bytes, &Weak::new(), Allocation::Upload).unwrap().unwrap();
        assert_eq!(place.heap, old.place.heap);
        assert_eq!(card.memory().0, 5 * HEAP[1]);
    }

    #[test]
    fn private_r11_heap_peak_and_flight_guards() {
        let gpu = Gpu::get().expect("R12 heap test requires D3D12");
        let run = |pressure: bool, start_copy: bool| {
            let card = Card::new(&gpu.device).unwrap();
            let mut worker = Worker::default();
            let piece = HEAP[1] / 8;
            let reserve = || card.take(1, piece, &Weak::new(), Allocation::Upload).unwrap().unwrap().1;
            let places = [(); 32].map(|_| reserve());
            let key = described(3, 2048, 1024, 1, 1, 28);
            let texture = || Tex::new(&card, &key, &tiles::layout(&key).unwrap(), 0);
            let original = texture();
            let old = original.there().unwrap();
            assert_eq!(old.place.bytes, 2 * piece);
            places.iter().step_by(2).for_each(|p| card.give(*p));
            // A single large enough hole permits a real copy. The other cases have only
            // 4 MiB holes, so the 8 MiB source cannot possibly be moved into one of them.
            if start_copy { card.give(places[1]); }
            card.short.store(true, Relaxed);
            card.choose_with(start_copy); // Keep the R12 fallback cases and preflight the real copy.
            assert_eq!(lock(&card.moves).len(), 1);
            assert_eq!(card.memory().0, 5 * HEAP[1]);
            if start_copy {
                worker.moves(&card);
                assert_eq!(worker.flights.len(), 1);
            }
            // Without pressure this follows R10's original allocation path.
            card.short.store(pressure, Relaxed);
            let upload = texture();
            let new = upload.there().unwrap();
            let peak = card.memory().0;
            let reused = pressure && !start_copy;
            assert_eq!(card.counts.reopened.load(Relaxed), u64::from(reused));
            assert_eq!(new.place.heap == old.place.heap, reused);
            if reused {
                assert!(new.place.at >= old.place.at + old.place.bytes);
                worker.moves(&card);
                assert!(worker.flights.is_empty() && lock(&card.moves).is_empty());
                assert!(Arc::ptr_eq(&old, &original.there().unwrap()));
                assert_eq!(card.counts.stubborn.load(Relaxed), 0);
                assert!(lock(&card.heaps)[1][old.place.heap].as_ref().unwrap().rests.is_some());
            }
            if start_copy {
                assert!(lock(&card.heaps)[1][old.place.heap].as_ref().unwrap().closing.is_some());
                worker.land(&card, u64::MAX, &mut |_| {});
                assert!(!Arc::ptr_eq(&old, &original.there().unwrap()));
                assert_eq!(card.counts.moved.load(Relaxed), 1);
            }
            // Even a reopened heap is freed once its last reference is gone.
            drop((old, original, new, upload));
            for (i, &p) in places.iter().enumerate() {
                if i % 2 == 1 && !(start_copy && i == 1) { card.give(p); }
            }
            card.short.store(true, Relaxed);
            worker.turn(&card, &mut |_| {});
            Worker::tidy(&card);
            assert_eq!(card.memory(), (0, 0));
            assert_eq!(card.counts.failed.load(Relaxed), 0);
            peak
        };
        let baseline = run(false, false);
        let reused = run(true, false);
        let copying = run(true, true);
        println!("R12 synthetic local file heaps: baseline={baseline} reused={reused} copy_started={copying} bytes");
        assert_eq!((baseline, reused, copying), (6 * HEAP[1], 5 * HEAP[1], 6 * HEAP[1]));
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    #[test]
    fn private_compaction_uses_only_open_local_holes() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).unwrap();
        let of = Weak::new();
        let size = HEAP[0] / 4;
        let take = |bytes, only_free| card.take(0, bytes, &of, if only_free { Allocation::OnlyFree } else { Allocation::Upload }).unwrap().map(|(_, p)| p);
        assert!(take(size, true).is_none());
        let places = [(); 4].map(|_| take(size, false).unwrap());
        card.give(places[0]);
        card.give(places[2]);
        assert!(take(2 * size, true).is_none());
        assert_eq!(card.memory(), (4 * size, 2 * size));
        assert_eq!(take(size, true), Some(places[0]));
        lock(&card.heaps)[0][0].as_mut().unwrap().closing = Some(Instant::now());
        assert!(take(size, true).is_none());
        assert_eq!(card.memory().0, HEAP[0]);
    }

    #[test]
    fn stretches_are_dealt_out_the_shortest_first_and_join_again() {
        let mut s = Stretches::of(100);
        assert_eq!((s.take(30), s.take(10), s.take(40), s.take(30)), (Some(0), Some(30), Some(40), None));
        s.give(0, 30);
        s.give(40, 40);
        // 0..30, 40..100: the shortest that is long enough.
        assert_eq!((s.longest, s.take(25), s.take(5)), (60, Some(0), Some(25)));
        s.give(30, 10);
        assert_eq!((s.longest, s.free.clone()), (70, BTreeMap::from([(30, 70)])));
        s.give(25, 5);
        s.give(0, 25);
        assert_eq!((s.longest, s.free.clone()), (100, BTreeMap::from([(0, 100)])));
        assert_eq!(s.take(100), Some(0));
        assert_eq!((s.longest, s.take(1)), (0, None));
    }

    /// The first levels of twenty 4096² textures in BC7: what the engine may ask for in one frame with its cap at 20.
    #[test]
    fn twenty_first_levels_leave_within_each_frames_bytes() {
        let (now, mut pace, mut sent) = (Instant::now(), Pace::default(), Vec::new());
        let mut waiting: Vec<(u64, bool, u64)> = (0..20).map(|n| (n, true, 16 << 20)).collect();
        while !waiting.is_empty() {
            pace.turn(sent.len() as u64 + 1, now);
            let goes = pace.picks(waiting.iter().copied());
            sent.push(goes.iter().filter(|&&g| g).count() * 16);
            let mut goes = goes.into_iter();
            waiting.retain(|_| goes.next() == Some(false));
            // (A second list in the same frame brings none of them.)
            assert!(!pace.picks(waiting.iter().copied()).contains(&true));
        }
        assert_eq!(sent, [48, 48, 48, 48, 48, 48, 32]);
    }

    #[test]
    fn private_pacing_preserves_first_use_and_hurried_jobs() {
        let mut pace = Pace { hurried: vec![4], ..Pace::default() };
        let jobs = [(1, true, 12 << 20), (2, true, 1 << 20), (3, false, 8 << 20), (4, true, 4 << 20), (2, false, 1 << 20)];
        assert_eq!(pace.picks_with_limit(jobs.into_iter(), 8 << 20), [true, false, true, true, false]);
    }

    #[test]
    fn what_shows_a_texture_first_does_not_wait_and_each_handle_keeps_its_order() {
        let mut pace = Pace::default();
        pace.turn(1, Instant::now());
        let jobs = [(1, true, 48 << 20), (3, true, 1 << 20), (4, false, 8 << 20), (3, false, 1 << 20), (5, true, 0)];
        assert_eq!(pace.picks(jobs.into_iter()), [true, false, true, false, true]);
    }

    #[test]
    fn a_frame_or_a_while_without_one_brings_new_bytes() {
        let (now, mut pace) = (Instant::now(), Pace::default());
        let mut goes = |frame, at| {
            pace.turn(frame, at);
            pace.picks([(1, true, FINER_A_FRAME)].into_iter()) == [true]
        };
        assert!(goes(1, now) && !goes(1, now + FRAME_MOST / 2));
        assert!(goes(2, now + FRAME_MOST / 2) && !goes(2, now + FRAME_MOST));
        assert!(goes(2, now + FRAME_MOST / 2 + FRAME_MOST));
    }

    #[test]
    fn what_somebody_waits_for_is_not_held() {
        let mut pace = Pace { spent: FINER_A_FRAME, hurried: vec![2], ..Pace::default() };
        let jobs = [(1, true, 16 << 20), (2, true, 16 << 20), (2, true, 1 << 20), (3, true, 1 << 20)];
        assert_eq!(pace.picks(jobs.into_iter()), [false, true, true, false]);
    }

    #[test]
    fn a_level_larger_than_a_frames_bytes_goes_first_or_waits() {
        let (now, mut pace) = (Instant::now(), Pace::default());
        pace.turn(1, now);
        assert_eq!(pace.picks([(1, true, 1 << 20), (2, true, 85 << 20)].into_iter()), [true, false]);
        pace.turn(2, now);
        assert_eq!(pace.picks([(2, true, 85 << 20), (3, true, 1 << 20)].into_iter()), [true, false]);
    }

    fn settle(card: &Card, worker: &mut Worker) -> Vec<u64> {
        let mut done = Vec::new();
        loop {
            worker.turn(card, &mut |d| {
                if let Done::Filled(j) = d {
                    done.push(j.handle);
                }
            });
            if worker.idle(card) {
                return done;
            }
            worker.wait(card);
        }
    }

    /// Textures of the kinds there are in the files: filled by the copying queue in the layout they stay in, with levels of an older one, read back
    /// byte for byte, and their memory dealt out again; and the debug layer has nothing to say.
    #[test]
    fn textures_are_filled_and_read_back_as_they_were_painted() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        for (n, k) in [
            described(3, 512, 256, 1, 10, 98),
            described(3, 256, 256, 3, 9, 71),
            described(3, 60, 36, 1, 1, 28),
            described(3, 128, 128, 6, 8, 95),
            described(4, 64, 64, 32, 7, 28),
            described(3, 2048, 2048, 1, 12, 98),
        ]
        .into_iter()
        .enumerate()
        {
            let l = tiles::layout(&k).expect("a layout");
            let (tiled, painted) = painted(&l, 77 + n as u32);
            let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
            // The levels from 2 on by themselves (of what has as many), then all, for which those are taken over.
            let first = if l.desc.mips > 4 && !tiles::volume(&l) { 2 } else { 0 };
            let old = Tex::new(&card, &k, &l, first);
            let (upload, done) = card.lay(&old, &read, &read.pieces((first, l.desc.mips)).0).expect("room");
            assert_eq!(done.len() as u32, (l.desc.mips - first) * tiles::slices(&l));
            let now = Instant::now();
            card.send(Job { handle: 1, into: old.clone(), uploads: vec![upload], kept: None, ahead: false, since: now });
            let new = Tex::new(&card, &k, &l, 0);
            let kept: Vec<(u32, u32)> = (first..l.desc.mips).flat_map(|m| (0..tiles::slices(&l)).map(move |s| (m, s))).filter_map(|(m, s)| Card::common(&old, &new, m, s)).collect();
            let uploads = if first > 0 { vec![card.lay(&new, &read, &read.pieces((0, first)).0).expect("room").0] } else { Vec::new() };
            card.send(Job { handle: 2, into: new.clone(), uploads, kept: Some((old.clone(), kept)), ahead: false, since: now });
            let before = card.counts.pairs.total.load(Relaxed);
            assert_eq!(settle(&card, &mut worker), [1, 2]);
            assert_eq!(card.counts.pairs.live.load(Relaxed), 0);
            assert_eq!(card.counts.pairs.total.load(Relaxed) - before, old.bytes().min(new.bytes()));
            for level in 0..l.desc.mips {
                let want: Vec<u8> = (0..tiles::slices(&l)).flat_map(|s| painted[&(level, s)].clone()).collect();
                assert_eq!(card.read(&new, &l, level).expect("read"), want, "level {level} of {k:?}");
                assert_eq!(card.read(&old, &l, level), (level >= first).then_some(want), "level {level} of the older one");
            }
            // Views, with the file's levels.
            let mut view = [0u32; 10];
            (view[1], view[2], view[4], view[5]) = (if tiles::volume(&l) { 8 } else { 4 }, 0x1688, 1, l.desc.mips - 1);
            if l.desc.mips > 1 {
                let w = old.view(Some(&view)).expect("a view");
                assert_eq!((w[0], w[4], w[5]), (k[8], 1u32.max(first) - first, l.desc.mips - first.max(1)));
            }
            assert!(new.view(None).is_some());
            view[1] = if tiles::volume(&l) { 4 } else { 8 };
            assert!(new.view(Some(&view)).is_none(), "other dimensions");
            view[1] = 9;
            assert_eq!(new.view(Some(&view)).is_some(), l.slices == 6 && !tiles::volume(&l), "a cube");
        }
        println!("{}", card.line());
        let (all, _) = card.memory();
        settle(&card, &mut worker);
        assert_eq!(card.memory(), (all, all), "all of it is free again");
        // (Four of the older ones were asked for the two levels they do not have.)
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 4 * 2), "{:?}", lock(&card.failures));
        println!("{:?}", card.budget());
    }

    /// With no room left on the card textures go beside it, and come back when there is room; they are the same everywhere.
    #[test]
    fn what_the_card_has_no_room_for_lies_beside_it() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        let k = described(3, 1024, 1024, 1, 11, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 5);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let mut textures = Vec::new();
        let mut fill = |worker: &mut Worker, n: u64| {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: n, into: t.clone(), uploads: vec![upload], kept: None, ahead: false, since: Instant::now() });
            settle(&card, worker);
            textures.push(t);
        };
        limit::set_beside(true);
        card.left.store(i64::MAX, Relaxed);
        fill(&mut worker, 0);
        assert_eq!((card.memory().0, card.memory_beside().0), (HEAP[1], 0));
        // (What is free of a heap on the card is taken first.)
        card.left.store(0, Relaxed);
        (1..40).for_each(|n| fill(&mut worker, n));
        assert_eq!(card.memory().0, HEAP[1]);
        assert!(card.memory_beside().0 >= HEAP[1], "{}", card.line());
        // More than the card is to have: what is left there goes as well.
        card.left.store(-1, Relaxed);
        let mut until = |so: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !so() && began.elapsed() < Duration::from_secs(5) {
                worker.turn(&card, &mut |_| ());
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(so(), "{}", card.line());
        };
        until(&|| card.memory().0 == 0);
        for t in &textures {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        // Room again.
        card.left.store(1 << 40, Relaxed);
        until(&|| card.memory_beside().0 == 0);
        limit::set_beside(false);
        for t in &textures {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// Many textures, most of which go again: those that are left move together, are the same as before, and the memory goes back.
    #[test]
    fn what_is_left_in_many_heaps_moves_into_few() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        let kinds = [described(3, 1024, 1024, 1, 11, 98), described(3, 128, 128, 1, 8, 28)];
        let mut all = Vec::new();
        for n in 0..960u32 {
            let k = kinds[usize::from(n >= 160)];
            let l = tiles::layout(&k).expect("a layout");
            let t = Tex::new(&card, &k, &l, 0);
            // (A few are looked into later.)
            let shown = n % 40 == 7;
            let mut painted_ = BTreeMap::new();
            let mut uploads = Vec::new();
            if shown {
                let (tiled, pieces) = painted(&l, n);
                let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
                uploads.push(card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0);
                painted_ = pieces;
            }
            card.send(Job { handle: u64::from(n), into: t.clone(), uploads, kept: None, ahead: false, since: Instant::now() });
            all.push((t, l, painted_));
        }
        settle(&card, &mut worker);
        let (before, _) = card.memory();
        let was: Vec<Arc<Made>> = all.iter().filter(|(.., p)| !p.is_empty()).filter_map(|(t, ..)| t.there()).collect();
        // One of eight stays, among them those that are looked into.
        let mut n = 0;
        all.retain(|(.., p)| {
            n += 1;
            n % 8 == 0 || !p.is_empty()
        });
        let began = Instant::now();
        let mut moved = 0;
        while began.elapsed() < Duration::from_secs(8) {
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
            // (What was shown is held for some frames in the game.)
            let (all, free) = card.memory();
            if was.is_empty() && all < before / 3 && free < all / 2 {
                break;
            }
            if began.elapsed() > Duration::from_secs(1) && !was.is_empty() {
                break;
            }
        }
        drop(was);
        while began.elapsed() < Duration::from_secs(8) && card.memory().0 >= before / 3 {
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
        }
        println!("{} -> {} MiB, {moved} moved: {}", before >> 20, card.memory().0 >> 20, card.line());
        assert!(moved > 20 && card.memory().0 < before / 3, "{}", card.line());
        settle(&card, &mut worker);
        for (t, l, pieces) in all.iter().filter(|(.., p)| !p.is_empty()) {
            for level in 0..l.desc.mips {
                assert!(card.read(t, l, level).expect("read") == pieces[&(level, 0)], "level {level}");
            }
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// Of an sRGB texture and one without a kind of numbers, views of every kind its bits are read as.
    /// While one plays something is always on its way, so what a rush of loading took has to go without a pause.
    #[test]
    fn private_gpu_priority_is_bounded() {
        let gpu = Gpu::get().expect("Tequila Private needs D3D12 feature level 12.1");
        let card = Card::new(&gpu.device).expect("card");
        let k = described(3, 128, 128, 1, 8, 28);
        let l = tiles::layout(&k).expect("layout");
        let mut pace = Pace::default();
        for handle in 0..=4 {
            card.send(Job { handle, into: Tex::new(&card, &k, &l, 0), uploads: Vec::new(), kept: None, ahead: handle != 0, since: Instant::now() });
            if handle > 0 {
                let jobs = card.next(&mut pace);
                let actual: Vec<_> = jobs.iter().map(|j| j.handle).collect();
                if handle < 4 { assert_eq!(actual, [handle]); } else { assert_eq!(actual, [0,4]); }
            }
        }
    }

    #[test]
    fn buffers_of_a_rush_go_back_while_others_are_in_use() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("the card");
        let count = || lock(&card.room).all.len();
        let one = || card.room(CHUNK / 2, false).expect("room").0;
        let rush: Vec<_> = (0..12).map(|_| one()).collect();
        assert_eq!(count(), 6);
        // The rush is over: they stay for a while, in case there is another.
        drop(rush);
        Worker::tidy(&card);
        assert_eq!(count(), 6);
        let long_ago = || lock(&card.room).all.iter().for_each(|c| *lock(&c.taken) -= CHUNK_RESTS);
        long_ago();
        // Something goes on being loaded, and somebody holds one of the last.
        let held = lock(&card.room).all[4].clone();
        let busy = [one(), one(), one()];
        Worker::tidy(&card);
        assert!(count() == 3 && lock(&card.room).all.iter().any(|c| Arc::ptr_eq(c, &held)));
        drop((held, busy));
        long_ago();
        Worker::tidy(&card);
        assert_eq!(count(), CHUNKS_KEPT);
    }

    #[test]
    fn a_texture_shows_as_any_of_its_family() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        for (format, views, not) in [(99, vec![98, 99, 0], 71), (70, vec![71, 72], 0), (29, vec![28, 29, 30], 24)] {
            let k = described(3, 64, 64, 1, 7, format);
            let t = Tex::new(&card, &k, &tiles::layout(&k).expect("a layout"), 1);
            let made = t.there().expect("a texture");
            let heap: ID3D12DescriptorHeap = {
                let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, ..Default::default() };
                // SAFETY: a plain creation.
                unsafe { gpu.device.CreateDescriptorHeap(&desc) }.expect("a heap")
            };
            let view = |f: u32| t.view(Some(&[f, 4, 0x1688, 0, 0, 7, 0, 0, 0, 0]));
            for f in views {
                let w = view(f).unwrap_or_else(|| panic!("{format} as {f}"));
                assert_eq!((w[4], w[5]), (0, 6));
                let desc = super::super::textures::as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&w);
                // SAFETY: a view of a live texture in a heap of ours.
                unsafe { gpu.device.CreateShaderResourceView(&made.resource, Some(&desc), heap.GetCPUDescriptorHandleForHeapStart()) };
            }
            assert!(view(not).is_none(), "{format} as {not}");
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }
}
