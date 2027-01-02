//! The card's time of our lists, by what they do (`LARP_PC_RENDER_TIMES`: 1 by programs of dispatches and by targets of draws, 2 by programs of
//! draws too). LARP_CARD_TIMES alone records only the endpoints of active lists. `LARP_PC_RENDER_TIMES_NAMED=<n>`: so many kinds are named.
//! CUBA_V24_MIX_TIMES=1 samples up to three extra boundaries in selected compact lists, using the same resolve and retirement.
//!
//! A list takes a timestamp of the card's wherever the kind of its work changes, and one at its end. When the card is through with it
//! ([`super::submit`] knows), the time between two of them is added to what the work was. Nothing waits for a timestamp. Work of two kinds that
//! overlaps on the card counts for the later one, and a queue's time holds whatever the other queue's work took from it.
//!
//! With work on more than one queue the report also says how long each of them worked and how long two did at once ([`aggregate`]), and with
//! `LARP_PC_RENDER_TIMELINE=<folder>` the last lists before each report are written there, one a line: the queue, when it began and ended, and what
//! was in it. (As before, comparing different queues assumes a common GPU time base.)
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

use super::recorder::{Open, Work};
use super::submit::CARDS;
use crate::d3d::err;

/// Timestamps of a list at most: what comes behind the last but one counts for the kind before. (With 64, long lists of dispatches gave their second half
/// to one program, and the structures for rays had no line.)
const MARKS: usize = 512;
/// Lists that have some, by their number.
const LISTS: usize = 2048;
/// Lists a timeline has: some ten frames.
const LINED: usize = 1700;
/// Kinds a report names, on the graphics queue and on the compute queue.
const NAMED: [usize; 2] = [36, 14];

/// The end of a list: what goes back to its layout between lists.
pub(crate) const HOME: u64 = 1;
pub(crate) const COPIES: u64 = 2;
pub(crate) const CLEARS: u64 = 3;
pub(crate) const ASIDE: u64 = 4;
pub(crate) const STRUCTURES: u64 = 5;
pub(crate) const ROWS: u64 = 6;
/// Of the structures for rays: what is unpacked and looked up for them, and those of instances.
pub(crate) const UNPACKING: u64 = 7;
pub(crate) const TOPS: u64 = 8;
/// What keeps the card awake ([`super::cardawake`]).
const AWAKE: u64 = 9;

// R18 compact clock. Keep a mask in the one existing mark, including when
// the overlay took the first timestamp. List names are serial numbers only.
pub(super) const DRAW: u64 = 1 << 4;
pub(super) const DISPATCH: u64 = 1 << 5;
const TRANSFER: u64 = 1 << 6;
const STRUCTURE_WORK: u64 = 1 << 7;
const TRACES: u64 = 1 << 8;
// HF6. These bits label whole lists. Reuse existing endpoint times.
// Several passes may share a list, so report mixed work separately.
const HF6_HAIR: u64 = 1 << 9;
const HF6_LIGHT: u64 = 1 << 10;
const HF6_BLEND: u64 = 1 << 11;
const HF6_RAYS: u64 = 1 << 12;
const HF6_LABELS: [&str; 5] = ["hair","light","blend","reflections","mixed"];

pub(super) fn hf6_tags(p: &super::desc::Pipeline) -> u64 {
    let mut bits = match p.compute {
        Some(0x0a5e_cfee_6b79_e13b) => HF6_HAIR,
        Some(0x6bb4_93a3_9685_ddcc | 0x34fb_51b8_a031_2e82 | 0xa1b2_0bc4_7e3c_9597 |
             0xe8c9_6235_8d86_2e3f | 0x1782_9ac7_1aab_4e8d | 0xafee_a48b_bb99_13ad) => HF6_LIGHT,
        Some(h) if super::renewed::normals::reader(h).is_some() => HF6_RAYS,
        _ => 0,
    };
    if p.vertex == Some(super::pack::STRANDS) || p.pixel == Some(super::pack::HAIR_BLUR) { bits |= HF6_HAIR; }
    if p.graphics.as_ref().is_some_and(|g| g.blend.RenderTarget[0].BlendEnable.as_bool()) { bits |= HF6_BLEND; }
    bits
}

fn hf6_bucket(mark: u64) -> Option<usize> {
    match mark & (HF6_HAIR | HF6_LIGHT | HF6_BLEND | HF6_RAYS) {
        0 => None, HF6_HAIR => Some(0), HF6_LIGHT => Some(1), HF6_BLEND => Some(2), HF6_RAYS => Some(3), _ => Some(4),
    }
}
const DISPATCH_TAGGED: u64 = 1 << 15;

#[inline]
fn compact_bit(kind: u64) -> u64 {
    match kind {
        DRAW | DISPATCH | ASIDE => kind,
        COPIES | ROWS | CLEARS => TRANSFER,
        STRUCTURES | TOPS | UNPACKING => STRUCTURE_WORK,
        _ => 0, // Overlay start, HOME or no recognised work.
    }
}

// Exclusive whole-list groups. Copies and clears can accompany other work.
// TRACES means a dependency on structures, not time spent tracing rays.
const GFX_GROUPS: [&str; 9] = [
    "other", "transfer", "draw", "dispatch", "draw_dispatch", "dxr_structure", "dxr_structure_mix", "dxr_dependency", "aside",
];
const SHADERS: u64 = DRAW | DISPATCH;

#[inline]
fn gfx_group(mask: u64) -> usize {
    match mask {
        m if m & ASIDE != 0 => 8,
        m if m & STRUCTURE_WORK != 0 => 5 + usize::from(m & SHADERS != 0),
        m if m & TRACES != 0 => 7,
        m if m & SHADERS == SHADERS => 4,
        m if m & DISPATCH != 0 => 3,
        m if m & DRAW != 0 => 2,
        m if m & TRANSFER != 0 => 1,
        _ => 0,
    }
}

// A compact marker has 48 unused high bits. A suffix of the first known
// compute program identifies a list for comparison. It is not a cache key
// and is never used to change rendering or attribute the time to one shader.
#[inline]
fn dispatch_tag(mark: &mut u64, hash: Option<u64>) {
    if *mark & DISPATCH_TAGGED == 0 && let Some(h) = hash {
        *mark |= (h << 16) | DISPATCH_TAGGED;
    }
}

// Only the mixed group which got expensive in the v2.3 traces. The first
// dispatch is known before the rest of the list. Recheck the *final* mask
// at retirement, including the transfer flag. Spread ~1/32 over the serial
// numbers rather than periodically picking the same list within each frame.
const FOCUS_CS: u64 = 0x291b_38ea_9ce1;
const FOCUS_STRIDE: usize = 5; // original two endpoints plus at most three splits

#[inline]
fn focus_sample(mask: u64, serial: u64) -> bool {
    mask >> 16 == FOCUS_CS && mask & (TRANSFER | STRUCTURE_WORK | ASIDE) == 0
        && serial.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 59 == 0
}

// marks[0] always remains the full list mask. After the first known
// dispatch, measure the contiguous dispatch run, the following draw run,
// then all remaining work together. HOME ends either run. These boundaries
// include setup and barriers, and never identify the cost of one shader.
#[inline]
fn focus_boundary(marks: &[u64], kind: u64) -> bool {
    match (marks, kind) {
        ([_, DISPATCH], DRAW | HOME) => true,
        ([_, _, draw], DISPATCH | HOME) => draw & 0xff == DRAW,
        _ => false,
    }
}

// Reuse the two sampled phase words only *after* entering the draw run.
// The first word of the list stays untouched. The dispatch word now holds
// the first geometry suffix and a saturating count of draw markers. The draw
// word keeps DRAW in the low byte, with stage flags and the first pixel suffix.
// A change of program pair marks the whole run mixed. No GPU queries added.
const IDENTIFIED: u64 = 1 << 8;
const HAS_MESH: u64 = 1 << 9;
const HAS_VERTEX: u64 = 1 << 10;
const HAS_PIXEL: u64 = 1 << 11;
const CHANGED: u64 = 1 << 12;
const COLOUR_RUN: u64 = 1 << 13;
const DEPTH_RUN: u64 = 1 << 14;
const OTHER_RUN: u64 = 1 << 15;
const TARGET_CLASSES: u64 = COLOUR_RUN | DEPTH_RUN | OTHER_RUN;

#[inline]
pub(super) fn focus_draw(marks: &mut [u64], mesh: Option<u64>, vertex: Option<u64>, pixel: Option<u64>) {
    let [_, geometry, draw] = marks else { return };
    if *draw & 0xff != DRAW { return }
    let stage = if mesh.is_some() { HAS_MESH } else if vertex.is_some() { HAS_VERTEX } else { 0 };
    let g = mesh.or(vertex).unwrap_or(0) << 16;
    let d = DRAW | IDENTIFIED | stage | (if pixel.is_some() { HAS_PIXEL } else { 0 }) | (pixel.unwrap_or(0) << 16);
    if *draw & IDENTIFIED == 0 {
        *geometry = g | 1;
        *draw = d;
    } else {
        if *geometry & !0xffff != g || *draw & !(CHANGED | TARGET_CLASSES) != d { *draw |= CHANGED; }
        if *geometry & 0xffff != 0xffff { *geometry += 1; }
    }
}

// Record target classes on existing sampled runs. A mix is attributed to
// neither colour nor depth, since there is no query at each target change.
#[inline]
pub(super) fn focus_targets(marks: &mut [u64], colour: bool, depth: bool) {
    let [_, _, draw] = marks else { return };
    if *draw & IDENTIFIED != 0 {
        *draw |= if colour { COLOUR_RUN } else if depth { DEPTH_RUN } else { OTHER_RUN };
    }
}

#[derive(Default, Clone, Copy)]
struct DrawRun {
    pair: (u64, u64),
    samples: u64,
    markers: u64,
    changed: u64,
    ticks: u64,
    peak: u64,
}

#[derive(Default)]
struct DrawRuns {
    groups: [DrawRun; 32],
    target_totals: [(u64, u64); 3],
    colour_markers: u64,
    used: usize,
    overflow: u64,
    overflow_ticks: u64,
}

impl DrawRuns {
    fn record(&mut self, geometry: u64, draw: u64, ticks: u64) {
        let pair = (geometry >> 16, draw & !(CHANGED | TARGET_CLASSES));
        let kind = match draw & TARGET_CLASSES { COLOUR_RUN => 0, DEPTH_RUN => 1, _ => 2 };
        self.target_totals[kind].0 += 1;
        self.target_totals[kind].1 += ticks;
        if kind == 0 {
            self.colour_markers += geometry & 0xffff;
        }
        let i = self.groups[..self.used].iter().position(|g| g.pair == pair).unwrap_or(self.used);
        let Some(g) = self.groups.get_mut(i) else {
            self.overflow += 1;
            self.overflow_ticks += ticks;
            return;
        };
        if i == self.used {
            self.used += 1;
            g.pair = pair;
        }
        g.samples += 1;
        g.markers += geometry & 0xffff;
        g.changed += u64::from(draw & CHANGED != 0);
        g.ticks += ticks;
        g.peak = g.peak.max(ticks);
    }

    // Rank by time of whole sampled runs. The pair is a label, not a
    // shader timing: suffixes may collide and a run can contain other draws.
    fn report(&mut self, line: &mut String, rate: f64) {
        if self.used == 0 { return }
        let groups = &mut self.groups[..self.used];
        groups.sort_unstable_by_key(|g| (std::cmp::Reverse(g.ticks), g.pair));
        let _ = write!(line, " v25_draw_groups={} v25_draw_overflow_n={} v25_draw_overflow_ms={:.4}", self.used, self.overflow, self.overflow_ticks as f64 / rate);
        for (i, g) in groups.iter().take(3).enumerate() {
            let r = i + 1;
            let (geometry, draw) = g.pair;
            let stage = if draw & HAS_MESH != 0 { "ms" } else if draw & HAS_VERTEX != 0 { "vs" } else { "na" };
            let _ = write!(line, " v25_d{r}_first={stage}{geometry:012x}_");
            if draw & HAS_PIXEL != 0 { let _ = write!(line, "ps{:012x}", draw >> 16); } else { line.push_str("na"); }
            let _ = write!(line, " v25_d{r}_n={} v25_d{r}_marks={} v25_d{r}_mixed_n={} v25_d{r}_avg_ms={:.4} v25_d{r}_peak_ms={:.4}",
                g.samples, g.markers, g.changed, g.ticks as f64 / rate / g.samples as f64, g.peak as f64 / rate);
        }
        for (name, (n, ticks)) in ["colour", "depth", "other"].into_iter().zip(self.target_totals) {
            let _ = write!(line, " v26_{name}_n={n} v26_{name}_total_ms={:.4}", ticks as f64 / rate);
        }
        let _ = write!(line, " v27_colour_markers={}", self.colour_markers);
    }
}

// v2.8: a sample covers an entire draw run. Group colour-only samples by the
// *shape* of the first bound colour resource (including mip), attachment
// count and depth presence. This is not a view identity or a shader timing.
// A run whose shape changes gets a separate bin. No D3D queries or derefs
// of engine descriptors are involved.
const VARIABLE_SHAPE: u64 = u64::MAX;

#[inline]
fn colour_shape(width: u64, height: u32, mip: u32, format: u32, colours: u32, depth: bool) -> u64 {
    if width == 0 || height == 0 || mip >= 32 || format > 0xffff || !(1..=8).contains(&colours) { return 0 }
    let w = (width >> mip).max(1);
    let h = u64::from((height >> mip).max(1));
    if w > 0xffff || h > 0xffff { return 0 }
    w << 48 | h << 32 | u64::from(format) << 16 | u64::from(colours) << 8 | u64::from(depth)
}

// LISTS has the same exclusive ownership as the timestamps. The first draw
// always overwrites the slot, even after an abandoned list. Submission
// hands off the number to land(), which reads it before give_back().
#[inline]
fn note_shape(slot: &AtomicU64, first: bool, key: u64) {
    if first {
        slot.store(key, Relaxed);
    } else {
        let old = slot.load(Relaxed);
        if old != key && old != VARIABLE_SHAPE { slot.store(VARIABLE_SHAPE, Relaxed); }
    }
}

#[derive(Default, Clone, Copy)]
struct ColourCost {
    key: u64,
    n: u64,
    markers: u64,
    ticks: u64,
    peak: u64,
}

impl ColourCost {
    fn add(&mut self, markers: u64, ticks: u64) {
        self.n += 1;
        self.markers += markers;
        self.ticks += ticks;
        self.peak = self.peak.max(ticks);
    }
}

#[derive(Default)]
struct ColourCosts {
    groups: [ColourCost; 16],
    used: usize,
    overflow: ColourCost,
    density: [ColourCost; 3],
}

impl ColourCosts {
    fn record(&mut self, key: u64, markers: u64, ticks: u64) {
        let density = match markers { 0..=127 => 0, 128..=511 => 1, _ => 2 };
        self.density[density].add(markers, ticks);
        let i = self.groups[..self.used].iter().position(|g| g.key == key).unwrap_or(self.used);
        if let Some(g) = self.groups.get_mut(i) {
            if i == self.used {
                self.used += 1;
                g.key = key;
            }
            g.add(markers, ticks);
        } else {
            self.overflow.add(markers, ticks);
        }
    }

    // Only the detached per-report snapshot is sorted. Times are sums over
    // completed samples. Normalising by markers is useful across different
    // draw densities but does not estimate the cost of an individual draw.
    fn report(&mut self, line: &mut String, rate: f64) {
        if self.used == 0 { return }
        let _ = write!(line, " v28_c_groups={} v28_c_overflow_n={} v28_c_overflow_ms={:.4}",
            self.used, self.overflow.n, self.overflow.ticks as f64 / rate);
        let groups = &mut self.groups[..self.used];
        groups.sort_unstable_by_key(|g| (std::cmp::Reverse(g.ticks), g.key));
        for (i, g) in groups.iter().take(3).enumerate() {
            let r = i + 1;
            let _ = write!(line, " v28_c{r}_key=");
            match g.key {
                0 => line.push_str("unknown"),
                VARIABLE_SHAPE => line.push_str("mixed"),
                k => { let _ = write!(line, "{}x{}_fmt{}_rt{}_d{}",
                    k >> 48, k >> 32 & 0xffff, k >> 16 & 0xffff, k >> 8 & 0xff, k & 1); }
            }
            let ms = g.ticks as f64 / rate;
            let _ = write!(line, " v28_c{r}_n={} v28_c{r}_marks={} v28_c{r}_total_ms={ms:.4} v28_c{r}_peak_ms={:.4} v28_c{r}_us_per_mark={:.3}",
                g.n, g.markers, g.peak as f64 / rate, ms * 1000.0 / g.markers.max(1) as f64);
        }
        for (name, g) in ["small", "mid", "large"].into_iter().zip(self.density) {
            let _ = write!(line, " v28_{name}_n={} v28_{name}_marks={} v28_{name}_ms={:.4}", g.n, g.markers, g.ticks as f64 / rate);
        }
    }
}

// v2.9. Only one class was consistently expensive in the two 1440p Quality
// drives. The first mesh/pixel suffixes below often *started* a mixed run.
// Compare runs with/without this pair anywhere; suffixes are diagnostic
// labels only, and the time of a mixed run is never assigned to one draw.
const SIX_SHAPE: u64 = (1712 << 48) | (960 << 32) | (28 << 16) | (6 << 8) | 1;
// HF5: bin by actual render targets, not the output resolution or FG mode.
const SIX_Q1080: u64 = (1280 << 48) | (720 << 32) | (28 << 16) | (6 << 8) | 1;
// v3.7: the same six-colour layout at 1080p Quality+. Keep this
// resolution separate even if settings change during a reporting window.
const SIX_PLUS: u64 = (1360 << 48) | (768 << 32) | (28 << 16) | (6 << 8) | 1;

#[inline]
fn track_six(key: u64, plus: bool) -> bool {
    matches!(key, SIX_SHAPE | SIX_Q1080) || (plus && key == SIX_PLUS)
}

const SIX_MESH: u64 = 0x1f5b_96f4_ca93;
const SIX_PIXEL: u64 = 0x4028_d4a1_faef;
const SUFFIX_MASK: u64 = 0xffff_ffff_ffff;

// v3.0: mark_draw precedes validation of state, bindings and indirect
// arguments. Track actual mesh commands separately, only after recording
// them. The argument address is a label, never a pointer we read. Reuse
// does not imply identical contents or that either command is redundant.
#[derive(Default)]
pub(super) struct MeshIssued {
    counts: AtomicU64,
    groups: AtomicU64,
    last: AtomicU64,
    // Recorded vertex/index commands, including indirect. Unlike a marker,
    // this is counted only after state, arguments and recording succeeded.
    raster: AtomicU64,
}

impl MeshIssued {
    fn reset(&self) {
        self.counts.store(0, Relaxed);
        self.groups.store(0, Relaxed);
        self.raster.store(0, Relaxed);
        // The first indirect command always overwrites last.
    }

    // Same ownership as SixSlot. At most one command for each marker,
    // fewer than 65535 markers per eligible run. Four 16-bit lanes.
    #[inline]
    pub(super) fn note(&self, work: Work) {
        let mut counts = self.counts.load(Relaxed);
        match work {
            Work::Groups { count } => {
                counts += 1 << 16;
                let groups = self.groups.load(Relaxed) + u64::from(count.min(super::parts::PART));
                self.groups.store(groups, Relaxed);
            }
            Work::Indirect { kind: 3, address } => {
                if counts & 0xffff != 0 {
                    let prev = self.last.load(Relaxed);
                    if prev == address {
                        counts += 1 << 32;
                    } else if prev.abs_diff(address) < 65536 {
                        counts += 1 << 48;
                    }
                }
                self.last.store(address, Relaxed);
                counts += 1;
            }
            Work::Vertices { .. } | Work::Indices { .. } | Work::Indirect { kind: 0 | 1, .. } => {
                self.raster.store(self.raster.load(Relaxed) + 1, Relaxed);
                return;
            }
            _ => return,
        }
        self.counts.store(counts, Relaxed);
    }
}

// v3.8: only at retirement, after validating all the recorded mesh commands.
// The time belongs to the entire run. Never prorate ticks using the number of
// commands: the number of indirect groups is decided on the GPU.
#[derive(Default)]
struct MeshShare {
    cost: ColourCost, // markers = issued indirect mesh commands
    direct: u64,
    groups: u64, // direct groups only
}

impl MeshShare {
    #[inline]
    fn bucket(dm: u64, im: u64) -> usize {
        match (dm, im) {
            (_, 0) => 0,
            (0, _) => 1,
            _ if dm >= 2 * im => 2,
            _ if im >= 2 * dm => 3,
            _ => 4,
        }
    }
}

// v4.3: partition the runs omitted by the mesh-only reports. These times
// describe whole, already-timed draw runs, never an individual raster
// command or a contribution to add to v29. One owner up to GPU retirement.
#[derive(Default)]
struct ExcludedRun {
    cost: ColourCost,
    dm: u64,
    im: u64,
    raster: u64,
}

// Each bin owns a complete, already timed run, including any setup and
// barriers. No new GPU queries. Split pure indirect runs at 64 and 128
// commands (the previous slow samples averaged 70-110), and mixed runs
// at 256. Direct groups are known. Indirect group counts are GPU data.
#[derive(Default)]
struct MeshRuns {
    bins: [ColourCost; 6],
    // v3.2: second partition of the same completed runs, by issue route
    // and share of the SIX_MESH/SIX_PIXEL pair among all markers. Times
    // cover the whole run, including barriers, never a shader in isolation.
    by_pair: [[ColourCost; 4]; 3],
    by_share: [MeshShare; 5],
    excluded: u64,
    exclusions: [ExcludedRun; 3],
    direct: u64,
    groups: u64,
    adjacent: u64,
    same: u64,
    near: u64,
}

impl MeshRuns {
    #[inline]
    fn bin(dm: u64, im: u64) -> usize {
        match (dm, im) {
            (_, 0) => 0,
            (0, 1..=63) => 1,
            (0, 64..=127) => 2,
            (0, _) => 3,
            (_, 1..=255) => 4,
            _ => 5,
        }
    }

    fn record(&mut self, issued: &MeshIssued, n: u64, dm: u64, im: u64, pair: u64, ticks: u64) {
        let counts = issued.counts.load(Relaxed);
        if dm + im != n || counts & 0xffff != im || (counts >> 16) & 0xffff != dm {
            // Contains non-mesh work or a draw failed after the marker.
            self.excluded += 1;
            let (actual_dm, actual_im) = ((counts >> 16) & 0xffff, counts & 0xffff);
            let raster = issued.raster.load(Relaxed);
            let complete = dm == actual_dm && im == actual_im && dm + im + raster == n;
            let index = if !complete { 2 } else { usize::from(dm + im != 0) };
            let run = &mut self.exclusions[index];
            run.cost.add(n, ticks);
            run.dm += actual_dm;
            run.im += actual_im;
            run.raster += raster;
            return;
        }
        self.direct += dm;
        let groups = issued.groups.load(Relaxed);
        self.groups += groups;
        let part = &mut self.by_share[MeshShare::bucket(dm, im)];
        part.cost.add(im, ticks);
        part.direct += dm;
        part.groups += groups;
        self.adjacent += im.saturating_sub(1);
        self.same += (counts >> 32) & 0xffff;
        self.near += counts >> 48;
        let bin = Self::bin(dm, im);
        // "im" counts recorded ExecuteIndirect commands, not mesh groups.
        self.bins[bin].add(im, ticks);
        let route = if im == 0 { 0 } else if dm == 0 { 1 } else { 2 };
        let share = if pair == 0 { 0 } else if pair == n { 3 } else if pair * 2 < n { 1 } else { 2 };
        self.by_pair[route][share].add(n, ticks);
    }

    fn report_share(&self, line: &mut String, rate: f64, prefix: &str) {
        for (name, part) in ["direct", "indirect", "mix_d", "mix_i", "mix_bal"].into_iter().zip(&self.by_share) {
            let b = &part.cost;
            if b.n == 0 { continue }
            let _ = write!(line, " {prefix}_{name}_n={} {prefix}_{name}_dm={} {prefix}_{name}_im={} {prefix}_{name}_groups={} {prefix}_{name}_ms={:.4} {prefix}_{name}_peak_ms={:.4}",
                b.n, part.direct, b.markers, part.groups, b.ticks as f64 / rate, b.peak as f64 / rate);
        }
    }

    fn report_exclusions(&self, line: &mut String, rate: f64, resolution: &str) {
        for (name, row) in ["raster", "mesh_raster", "incomplete"].into_iter().zip(&self.exclusions) {
            let b = &row.cost;
            if b.n == 0 { continue }
            let _ = write!(line, " v43_{resolution}_{name}_n={} v43_{resolution}_{name}_marks={} v43_{resolution}_{name}_dm={} v43_{resolution}_{name}_im={} v43_{resolution}_{name}_vi={} v43_{resolution}_{name}_ms={:.4} v43_{resolution}_{name}_peak_ms={:.4}",
                b.n, b.markers, row.dm, row.im, row.raster, b.ticks as f64 / rate, b.peak as f64 / rate);
        }
    }

    fn report(&self, line: &mut String, rate: f64) {
        let _ = write!(line, " v30_excluded={} v30_dm={} v30_direct_groups={} v30_arg_pairs={} v30_arg_same={} v30_arg_near={}",
            self.excluded, self.direct, self.groups, self.adjacent, self.same, self.near);
        for (name, b) in ["direct", "i1", "i64", "i128", "mix1", "mix256"].into_iter().zip(&self.bins) {
            if b.n == 0 { continue }
            let _ = write!(line, " v30_{name}_n={} v30_{name}_im={} v30_{name}_ms={:.4} v30_{name}_peak_ms={:.4}",
                b.n, b.markers, b.ticks as f64 / rate, b.peak as f64 / rate);
        }
        for (route, row) in ["direct", "indirect", "both"].into_iter().zip(&self.by_pair) {
            for (share, b) in ["none", "lt50", "ge50", "all"].into_iter().zip(row) {
                if b.n == 0 { continue }
                let _ = write!(line, " v32_{route}_{share}_n={} v32_{route}_{share}_marks={} v32_{route}_{share}_ms={:.4} v32_{route}_{share}_peak_ms={:.4}",
                    b.n, b.markers, b.ticks as f64 / rate, b.peak as f64 / rate);
            }
        }
    }
}

// Same single owner and fence as note_shape. Three counters per word
// (vertices, indices, mesh) plus pair matches and adjacent repeated pixels.
// The 16-bit marker count already saturates. Drop saturated runs rather
// than letting a count carry into another lane. No reads of indirect data.
#[derive(Default)]
struct SixSlot {
    direct: AtomicU64,
    indirect: AtomicU64,
    previous: AtomicU64,
    issued: MeshIssued,
}

impl SixSlot {
    #[inline]
    fn note(&self, n: u64, work: &Work, mesh: Option<u64>, pixel: Option<u64>) {
        if n == 0 || n >= 0xffff { return }
        if n == 1 { self.issued.reset(); }
        let (mut d, mut i) = if n == 1 { (0, 0) } else { (self.direct.load(Relaxed), self.indirect.load(Relaxed)) };
        match work {
            Work::Vertices { .. } => d += 1,
            Work::Indices { .. } => d += 1 << 16,
            Work::Groups { .. } => d += 1 << 32,
            Work::Indirect { kind: 0, .. } => i += 1,
            Work::Indirect { kind: 1, .. } => i += 1 << 16,
            Work::Indirect { kind: 3, .. } => i += 1 << 32,
            Work::Indirect { .. } => {} // inconsistent totals disqualify the run
        }
        let ps = pixel.unwrap_or(0);
        if ps & SUFFIX_MASK == SIX_PIXEL && mesh.is_some_and(|h| h & SUFFIX_MASK == SIX_MESH) { d += 1 << 48; }
        if n > 1 && ps != 0 && self.previous.load(Relaxed) == ps { i += 1 << 48; }
        self.previous.store(ps, Relaxed);
        self.direct.store(d, Relaxed);
        self.indirect.store(i, Relaxed);
    }
}

#[derive(Default)]
struct SixRuns {
    markers: [u64; 6],
    pair: u64,
    repeated: u64,
    rejected: u64,
    // These are two independent partitions of the SAME sampled time.
    route: [ColourCost; 3],
    tagged: [ColourCost; 2],
    issued: MeshRuns,
}

impl SixRuns {
    fn record(&mut self, slot: &SixSlot, n: u64, ticks: u64) {
        let d = slot.direct.load(Relaxed);
        let i = slot.indirect.load(Relaxed);
        let parts = [d & 0xffff, (d >> 16) & 0xffff, (d >> 32) & 0xffff,
                     i & 0xffff, (i >> 16) & 0xffff, (i >> 32) & 0xffff];
        let direct = parts[0] + parts[1] + parts[2];
        let indirect = parts[3] + parts[4] + parts[5];
        let (pair, repeated) = (d >> 48, i >> 48);
        if n == 0 || n >= 0xffff || direct + indirect != n || pair > n || repeated >= n {
            self.rejected += 1;
            return;
        }
        for (total, count) in self.markers.iter_mut().zip(parts) { *total += count; }
        self.pair += pair;
        self.repeated += repeated;
        let route = if indirect == 0 { 0 } else if direct == 0 { 1 } else { 2 };
        self.route[route].add(n, ticks);
        self.tagged[usize::from(pair != 0)].add(n, ticks);
        self.issued.record(&slot.issued, n, parts[2], parts[5], pair, ticks);
    }

    fn report(&self, line: &mut String, rate: f64) {
        let n = self.route.iter().map(|g| g.n).sum::<u64>();
        if n == 0 && self.rejected == 0 { return }
        let [dv, di, dm, iv, ii, im] = self.markers;
        let _ = write!(line, " v29_six_n={n} v29_six_rejected={} v29_six_dv={dv} v29_six_di={di} v29_six_dm={dm} v29_six_iv={iv} v29_six_ii={ii} v29_six_im={im} v29_six_pair_marks={} v29_six_ps_repeat={}",
            self.rejected, self.pair, self.repeated);
        for (name, g) in ["direct", "indirect", "both", "absent", "present"].into_iter().zip(self.route.iter().chain(&self.tagged)) {
            let _ = write!(line, " v29_{name}_n={} v29_{name}_marks={} v29_{name}_ms={:.4}", g.n, g.markers, g.ticks as f64 / rate);
        }
        self.issued.report(line, rate);
    }
}

// Cumulative at GPU retirement, independent of the 300-frame reports.
// Delta adjacent trace snapshots for a near-second view. Lists can overlap
// and retire later than Present. Draw and colour are nested 1/32 samples.
#[derive(Clone, Copy, Default)]
struct FocusTotals {
    lists: u64,
    ticks: u64,
    samples: u64,
    draws: u64,
    draw_ticks: u64,
    colours: u64,
    colour_ticks: u64,
    colour_marks: u64,
    // v4.4.0: the two dominant mesh bins at 1712x960. Cumulative
    // (runs, commands, ticks), subsets of colour, never additive to it.
    // Compare their deltas with residency between adjacent trace samples.
    q1440_mesh: [(u64, u64, u64); 2],
    q1080_mesh: [(u64, u64, u64); 2],
}

impl FocusTotals {
    fn note_mesh(rows: &mut [(u64, u64, u64); 2], slot: &SixSlot, n: u64, ticks: u64) {
        if n == 0 || n >= 0xffff { return }
        let counts = slot.issued.counts.load(Relaxed);
        let (dm, im) = ((counts >> 16) & 0xffff, counts & 0xffff);
        // All markers must be mesh commands that actually reached the
        // command list. Exclude raster work, incomplete and saturated runs.
        if dm + im != n || slot.issued.raster.load(Relaxed) != 0
            || (slot.direct.load(Relaxed) >> 32) & 0xffff != dm
            || (slot.indirect.load(Relaxed) >> 32) & 0xffff != im
        { return }
        let i = match MeshRuns::bin(dm, im) {
            2 => 0,
            5 => 1,
            _ => return,
        };
        let row = &mut rows[i];
        row.0 += 1;
        row.1 += n;
        row.2 += ticks;
    }

    fn trace(&self, line: &mut String, rate: f64) {
        let us = |ticks: u64| (ticks as f64 * 1000.0 / rate) as u64;
        let _ = write!(line, " v32_lists_n={} v32_lists_us={} v32_sample_n={} v32_draw_n={} v32_draw_us={} v32_colour_n={} v32_colour_us={} v32_colour_marks={}",
            self.lists, us(self.ticks), self.samples, self.draws, us(self.draw_ticks), self.colours, us(self.colour_ticks), self.colour_marks);
        for (name, (runs, commands, ticks)) in ["i64", "mix256"].into_iter().zip(self.q1440_mesh) {
            let _ = write!(line, " v45_q1440_{name}_n={runs} v45_q1440_{name}_cmd={commands} v45_q1440_{name}_us={}", us(ticks));
        }
        for (name, (runs, commands, ticks)) in ["i64", "mix256"].into_iter().zip(self.q1080_mesh) {
            let _ = write!(line, " hf5_q1080_{name}_n={runs} hf5_q1080_{name}_cmd={commands} hf5_q1080_{name}_us={}", us(ticks));
        }
    }
}

#[derive(Default)]
struct FocusTimes {
    totals: FocusTotals,
    lists: u64,
    samples: u64,
    invalid: u64,
    ticks: [u64; 4],
    draws: DrawRuns,
    colours: ColourCosts,
    six: SixRuns,
    q1080: SixRuns,
    plus: SixRuns,
}

impl FocusTimes {
    #[cfg(test)]
    fn record(&mut self, marks: &[u64], at: &[u64], shape: u64) {
        self.record_sample(marks, at, shape, None);
    }

    // Called only for mixed graphics lists, after the normal completion fence.
    fn record_sample(&mut self, marks: &[u64], at: &[u64], shape: u64, six: Option<&SixSlot>) {
        if marks[0] >> 16 != FOCUS_CS || marks[0] & TRANSFER != 0 { return }
        self.lists += 1;
        if at.windows(2).any(|p| p[1] < p[0]) {
            self.invalid += 1;
            return;
        }
        self.totals.lists += 1;
        self.totals.ticks += at[marks.len()] - at[0];
        if marks.len() == 1 { return }
        self.totals.samples += 1;
        self.samples += 1;
        self.ticks[0] += at[1] - at[0];
        self.ticks[1] += at[2] - at[1];
        let tail = if marks.get(2).is_some_and(|d| d & 0xff == DRAW) { 3 } else { 2 };
        if tail == 3 {
            self.totals.draws += 1;
            self.totals.draw_ticks += at[3] - at[2];
        }
        if tail == 3 && marks[2] & IDENTIFIED != 0 {
            self.draws.record(marks[1], marks[2], at[3] - at[2]);
            if marks[2] & TARGET_CLASSES == COLOUR_RUN {
                self.totals.colours += 1;
                self.totals.colour_ticks += at[3] - at[2];
                self.totals.colour_marks += marks[1] & 0xffff;
                self.colours.record(shape, marks[1] & 0xffff, at[3] - at[2]);
                if let Some(slot) = six {
                    match shape {
                        SIX_SHAPE | SIX_Q1080 => {
                            let (n, ticks) = (marks[1] & 0xffff, at[3] - at[2]);
                            let (runs, rows) = if shape == SIX_SHAPE {
                                (&mut self.six, &mut self.totals.q1440_mesh)
                            } else {
                                (&mut self.q1080, &mut self.totals.q1080_mesh)
                            };
                            runs.record(slot, n, ticks);
                            FocusTotals::note_mesh(rows, slot, n, ticks);
                        }
                        SIX_PLUS => self.plus.record(slot, marks[1] & 0xffff, at[3] - at[2]),
                        _ => {}
                    }
                }
            }
        }
        self.ticks[2] += at[tail] - at[2];
        self.ticks[3] += at[marks.len()] - at[tail];
    }

    fn report(&mut self, line: &mut String, rate: f64) {
        let _ = write!(line, " v24_cs48={FOCUS_CS:012x} v24_lists={} v24_samples={} v24_invalid={}", self.lists, self.samples, self.invalid);
        if self.samples == 0 { return }
        // Per sampled list, unlike the per-frame totals in mixed_top*_ms.
        for (name, ticks) in ["pre", "dispatch", "draw", "tail"].into_iter().zip(self.ticks) {
            let _ = write!(line, " v24_{name}_avg_ms={:.4}", ticks as f64 / rate / self.samples as f64);
        }
        self.draws.report(line, rate);
        self.colours.report(line, rate);
        self.six.report(line, rate);
        self.six.issued.report_share(line, rate, "v39_q1440");
        self.six.issued.report_exclusions(line, rate, "q1440");
        let mut detail = String::new();
        self.q1080.report(&mut detail, rate);
        if !detail.is_empty() {
            line.push_str(&detail.replace(" v", " hf5_q1080_v"));
            self.q1080.issued.report_share(line, rate, "hf5_q1080");
            self.q1080.issued.report_exclusions(line, rate, "q1080");
        }
        // Reuse the existing 1/32 sample and its timestamps. Namespace even
        // the nested mesh / indirect split to keep legacy counters unambiguous.
        let mut plus = String::new();
        self.plus.report(&mut plus, rate);
        if !plus.is_empty() {
            line.push_str(&plus.replace(" v", " v37_plus_v"));
            self.plus.issued.report_share(line, rate, "v38_plus");
            self.plus.issued.report_exclusions(line, rate, "plus");
        }
    }
}

// Per-report groups of whole mixed graphics lists. A 48-bit suffix can
// collide and several different workloads can start with the same dispatch.
// Transfer marks include clears. Neither part of the key attributes shader time.
#[derive(Clone, Copy, Default)]
struct MixedGroup {
    key: u64,
    ticks: u64,
    count: u64,
    peak: u64,
}

#[derive(Default)]
struct MixedLists {
    // Keep retirement allocation-free for these statistics. Count any further
    // keys separately to avoid mixing them into reported groups.
    groups: [MixedGroup; 32],
    used: usize,
    untagged: MixedGroup,
    overflow: MixedGroup,
}

impl MixedLists {
    fn record(&mut self, mark: u64, ticks: u64) {
        let group = if mark & DISPATCH_TAGGED == 0 {
            &mut self.untagged
        } else {
            let key = mark & ((u64::MAX << 16) | TRANSFER);
            if let Some(i) = self.groups[..self.used].iter().position(|g| g.key == key) {
                &mut self.groups[i]
            } else if self.used < self.groups.len() {
                let g = &mut self.groups[self.used];
                self.used += 1;
                g.key = key;
                g
            } else {
                &mut self.overflow
            }
        };
        group.ticks += ticks;
        group.count += 1;
        group.peak = group.peak.max(ticks);
    }

    // Sort only the detached snapshot. As for gfx_list_*_ms, time is the
    // sum of whole lists per report frame. Peak is a single list in ms.
    fn report(&mut self, line: &mut String, rate: f64, frames: f64) {
        let ms = |ticks: u64| ticks as f64 / rate / frames;
        let groups = &mut self.groups[..self.used];
        groups.sort_unstable_by_key(|g| (std::cmp::Reverse(g.ticks), g.key));
        let _ = write!(line, " mixed_groups={} mixed_untagged_n={} mixed_untagged_ms={:.3} mixed_overflow_n={} mixed_overflow_ms={:.3}",
            groups.len(), self.untagged.count, ms(self.untagged.ticks), self.overflow.count, ms(self.overflow.ticks));
        for (i, g) in groups.iter().take(3).enumerate() {
            let rank = i + 1;
            let _ = write!(line, " mixed_top{rank}_first_cs48={:012x} mixed_top{rank}_transfer={} mixed_top{rank}_n={} mixed_top{rank}_ms={:.3} mixed_top{rank}_peak_ms={:.3}",
                g.key >> 16, u8::from(g.key & TRANSFER != 0), g.count, ms(g.ticks), g.peak as f64 / rate);
        }
    }
}

pub(crate) struct Clock {
    stride: usize,
    heap: ID3D12QueryHeap,
    answers: ID3D12Resource,
    /// The answers, for the processor.
    seen: usize,
    /// Ticks of a millisecond.
    rate: f64,
    sums: Mutex<Sums>,
    /// Per list shape hints, only for the compact 1/32 sample (16 KiB).
    colours: Vec<AtomicU64>,
    /// Per-list counters for the existing sample only (48 KiB max).
    six: Vec<SixSlot>,
    six_plus: bool,
    names: Mutex<HashMap<u64, String>>,
    /// For timelines: the names of lists that are closed, by their numbers.
    called: Mutex<HashMap<usize, u64>>,
    /// Where timelines go, how many there are, and the lists of the next one.
    lined: Option<(PathBuf, Mutex<(u32, VecDeque<Lined>)>)>,
}

/// Since the last report.
#[derive(Default)]
struct Sums {
    frames: u64,
    /// Raw (ticks, list count) per graphics group, not the queue's union.
    gfx_lists: [(u64, u64); GFX_GROUPS.len()],
    hf6_lists: [(u64, u64); HF6_LABELS.len()],
    // Longest mixed graphics list in this report, using existing endpoints.
    mixed_peak: Option<(u64, u64)>,
    mixed: MixedLists,
    focus: FocusTimes,
    /// Ticks and stretches of a kind, by queue.
    kinds: HashMap<(usize, u64), (u64, u64)>,
    /// Lists beyond [`LISTS`].
    without: u64,
    /// When each list ran, and on which of the card's queues.
    spans: Vec<Span>,
    /// ... and what keeps the card awake, on a queue of its own.
    counts: Vec<[u64; 2]>,
    // Existing direct-window timestamps, collected only when available.
    windows: Vec<[u64; 2]>,
}

impl Sums {
    fn take_report(&mut self) -> Self {
        let report = std::mem::take(self);
        self.focus.totals = report.focus.totals;
        report
    }
}

/// From when until when, and which queue.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    from: u64,
    to: u64,
    queue: usize,
}

/// A list of the timeline: its queue, its name (as in the notes of [`super::labels`]), where each kind of work began, and its end.
struct Lined {
    queue: usize,
    name: u64,
    kinds: Vec<u64>,
    at: Vec<u64>,
}

/// Command lists on different queues can retire out of order (upstream #189).
/// Use one chronological sweep at report time. A new interval can only add
/// overlap where it extends its group's union AND the other group is active.
/// No extra GPU timestamps, per-list map, or pair of intermediate vectors.
fn aggregate(spans: &mut [Span]) -> ([Queue; 2], [u64; CARDS], u64) {
    spans.sort_unstable_by_key(|s| s.from);
    let mut groups = [Queue::default(); 2];
    let mut busy = [0; CARDS];
    let mut until = [0; CARDS];
    let mut both = 0;
    for &Span { from, to, queue } in spans.iter() {
        let group = usize::from(queue != 0);
        let other_end = groups[1 - group].last;
        let q = &mut groups[group];
        q.lists += 1;
        if to <= from {
            continue;
        }
        let start = from.max(q.last);
        if to > start {
            if q.busy == 0 {
                q.first = from;
            }
            q.busy += to - start;
            both += to.min(other_end).saturating_sub(start);
            q.last = to;
        }
        busy[queue] += to.saturating_sub(from.max(until[queue]));
        until[queue] = until[queue].max(to);
    }
    (groups, busy, both)
}

/// What keeps the card awake and the lists: for how long each queue had some at the same time, how many lists began while a count ran, and how long the
/// count went on behind such a beginning at the most.
fn against(counts: &mut [[u64; 2]], spans: &[Span]) -> ([u64; CARDS], usize, u64) {
    // At the transition out of a loading screen there can be hundreds of
    // keepalives and tens of thousands of lists in one report. aggregate()
    // already ordered the lists by start. Sort only the local snapshot of
    // counts, normally in order from one queue. No new GPU queries or copies.
    counts.sort_unstable_by_key(|c| c[0]);
    let (mut at_once, mut began, mut longest) = ([0; CARDS], 0, 0);
    let (mut first, mut previous) = (0, 0);
    for s in spans {
        if s.from < previous { first = 0; }
        previous = s.from;
        // Only discard an expired prefix: two overlapping counts still
        // contribute separately, even if they finish in reverse order.
        while first < counts.len() && counts[first][1] <= s.from {
            first += 1;
        }
        for &[from, to] in &counts[first..] {
            // Even a zero-length or reversed list used to report its start.
            if from >= s.to && from > s.from { break }
            at_once[s.queue] += s.to.min(to).saturating_sub(s.from.max(from));
            if (from..to).contains(&s.from) {
                began += 1;
                longest = longest.max(to - s.from);
            }
        }
    }
    (at_once, began, longest)
}

#[derive(Default, Debug, PartialEq)]
struct Gaps {
    times: u64,
    ticks: u64,
    longest: u64,
    near_16: u64,
    covered: u64,
}

/// Engine spans are ordered by aggregate. Intersect their disjoint gaps with the
/// union of the measured window lists. A list can cross several engine spans.
/// Neither the driver nor work internal to Streamline is timed by these queries.
fn gaps(spans: &[Span], least: u64, windows: &mut [[u64; 2]]) -> Gaps {
    let mut result = Gaps::default();
    let mut live = spans.iter().filter(|s| s.to > s.from);
    let Some(first) = live.next() else { return result };
    let mut until = first.to;
    let ms = least.max(1);
    let mut i = 0;
    windows.sort_unstable_by_key(|w| w[0]);
    for s in live {
        let gap = s.from.saturating_sub(until);
        if gap >= ms {
            result.times += 1;
            result.ticks += gap;
            result.longest = result.longest.max(gap);
            result.near_16 += u64::from((ms.saturating_mul(14)..=ms.saturating_mul(18)).contains(&gap));
            let mut covered_until = until;
            while let Some(&[from, to]) = windows.get(i) {
                if from >= s.from { break }
                result.covered += s.from.min(to).saturating_sub(covered_until.max(from));
                if to >= s.from { break }
                covered_until = covered_until.max(to);
                i += 1;
            }
        }
        until = until.max(s.to);
    }
    result
}

#[cfg(test)]
fn idle(spans: &[Span], least: u64) -> (u64, u64) {
    let g = gaps(spans, least, &mut []);
    (g.times, g.ticks)
}

#[derive(Default, Clone, Copy)]
struct Queue {
    first: u64,
    last: u64,
    busy: u64,
    lists: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Clock {
    #[inline]
    pub(crate) fn detailed(&self) -> bool {
        self.stride == MARKS
    }

    pub(super) fn new(device: &ID3D12Device, detailed: bool) -> Result<Clock, String> {
        Self::create(device, detailed, std::env::var("CUBA_V24_MIX_TIMES").is_ok_and(|v| v.trim() == "1"))
    }

    fn create(device: &ID3D12Device, detailed: bool, focus: bool) -> Result<Clock, String> {
        let lined = lined();
        let stride = if detailed || lined.is_some() { MARKS } else if focus { FOCUS_STRIDE } else { 2 };
        let count = (stride * LISTS) as u32;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let desc = super::space::buffer_desc(u64::from(count) * 8, D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: plain creations; the descriptions live for the calls. The buffer stays mapped as long as it lives.
        unsafe {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).map_err(err("a queue to ask"))?;
            let rate = queue.GetTimestampFrequency().map_err(err("the card's clock"))? as f64 / 1000.0;
            let mut marks: Option<ID3D12QueryHeap> = None;
            let of = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: count, NodeMask: 0 };
            device.CreateQueryHeap(&of, &mut marks).map_err(err("timestamps"))?;
            let mut answers: Option<ID3D12Resource> = None;
            device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut answers)
                .map_err(err("room for timestamps"))?;
            let (heap, answers) = (marks.ok_or("no timestamps")?, answers.ok_or("no room for timestamps")?);
            let mut seen = std::ptr::null_mut();
            answers.Map(0, None, Some(&mut seen)).map_err(err("timestamps for the processor"))?;
            let slots = if stride == FOCUS_STRIDE { LISTS } else { 0 };
            let colours = (0..slots).map(|_| AtomicU64::new(0)).collect();
            let six = if slots != 0 && super::dlss_inputs::says("CUBA_V29_MIX") {
                (0..slots).map(|_| SixSlot::default()).collect()
            } else { Vec::new() };
            let six_plus = slots != 0 && super::dlss_inputs::says("CUBA_V37_MIX");
            Ok(Clock { stride, heap, answers, seen: seen as usize, rate, colours, six, six_plus, sums: Mutex::default(), names: Mutex::default(), called: Mutex::default(), lined })
        }
    }

    /// What is recorded from here on is work of this kind; `name` says what that is, the first time.
    pub(crate) fn mark(&self, open: &mut Open, kind: u64, name: impl FnOnce() -> String) {
        if open.number >= LISTS {
            return;
        }
        let kind = if self.detailed() {
            if open.marks.len() >= self.stride - 1 || open.marks.last() == Some(&kind) {
                return;
            }
            kind
        } else {
            let bit = compact_bit(kind);
            if let Some(mask) = open.marks.first_mut() {
                *mask |= bit;
                if open.marks.len() > 1 && focus_boundary(&open.marks, kind) {
                    self.stamp(open, kind);
                }
                return;
            }
            bit
        };
        self.stamp(open, kind);
        if self.detailed() {
            lock(&self.names).entry(kind).or_insert_with(name);
        }
    }

    #[inline]
    fn stamp(&self, open: &mut Open, kind: u64) {
        debug_assert!(open.number < LISTS && open.marks.len() + 1 < self.stride);
        // SAFETY: a list that is open; a place of its own in the heap.
        unsafe { open.list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, (open.number * self.stride + open.marks.len()) as u32) };
        open.marks.push(kind);
    }

    #[inline]
    pub(super) fn compact_dispatch(&self, open: &mut Open, program: Option<u64>) {
        self.mark(open, DISPATCH, String::new);
        if !self.detailed() && let Some(first) = open.marks.first_mut() && *first & DISPATCH_TAGGED == 0 {
            dispatch_tag(first, program);
            if self.stride == FOCUS_STRIDE && focus_sample(*first, open.name) {
                self.stamp(open, DISPATCH);
            }
        }
    }

    #[inline]
    pub(super) fn focus_colour(
        &self, open: &Open, count: u32, depth: bool, bound: Option<&super::layouts::Bound>,
        work: &Work, mesh: Option<u64>, pixel: Option<u64>,
    ) -> Option<&MeshIssued> {
        let [_, geometry, draw] = open.marks.as_slice() else { return None };
        if *draw & TARGET_CLASSES != COLOUR_RUN { return None }
        let slot = self.colours.get(open.number)?;
        let key = bound.map_or(0, |b| {
            let t = &b.tex;
            colour_shape(t.title.width, t.title.height, b.range.mips[0], t.format, count, depth)
        });
        note_shape(slot, geometry & 0xffff == 1, key);
        // If a non-target draw came first, this slot was never reset.
        // Once the shape changes, the entire run is ineligible.
        if track_six(key, self.six_plus) && let Some(sample) = self.six.get(open.number)
            && slot.load(Relaxed) == key
        {
            sample.note(geometry & 0xffff, work, mesh, pixel);
            return (geometry & 0xffff < 0xffff).then_some(&sample.issued);
        }
        None
    }

    /// For an overlay sample, put the compact clock's first timestamp exactly
    /// where the independent overlay query used to be. Detailed timelines keep
    /// their per-operation markers and use the old independent pair instead.
    pub(super) fn begin_shared(&self, open: &mut Open) -> bool {
        if self.detailed() || open.number >= LISTS || !open.marks.is_empty() {
            return false;
        }
        self.mark(open, 0, String::new);
        !open.marks.is_empty()
    }

    /// The list is closed next.
    pub(crate) fn close(&self, open: &mut Open) {
        if open.marks.is_empty() {
            return;
        }
        if !self.detailed() && open.traces {
            open.marks[0] |= TRACES;
        }
        if self.lined.is_some() {
            lock(&self.called).insert(open.number, open.name);
        }
        let first = (open.number * self.stride) as u32;
        let count = open.marks.len() as u32;
        // SAFETY: as above; the answers have a place for each.
        unsafe {
            open.list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first + count);
            open.list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first, count + 1, &self.answers, u64::from(first) * 8);
        }
    }

    /// The card is through with list `number`, which ran on its queue `which` behind those that were told of before.
    pub(crate) fn landed(&self, which: usize, number: usize, marks: &[u64]) -> Option<(u64, u64)> {
        let queue = usize::from(which != 0);
        let mut s = lock(&self.sums);
        if number >= LISTS || marks.is_empty() {
            s.without += 1;
            return None;
        }
        // SAFETY: the answers of this list, which the card has written: its list is through, and is not used again before this call is.
        let at = unsafe { std::slice::from_raw_parts((self.seen as *const u64).add(number * self.stride), marks.len() + 1) };
        if self.detailed() {
            for (i, &kind) in marks.iter().enumerate() {
                let k = s.kinds.entry((queue, kind)).or_default();
                k.0 += at[i + 1].saturating_sub(at[i]);
                k.1 += 1;
            }
        }
        let (from, to) = (at[0], at[marks.len()]);
        if which == 0 && !self.detailed() {
            let i = gfx_group(marks[0]);
            let elapsed = to.saturating_sub(from);
            if let Some(bucket) = hf6_bucket(marks[0]) {
                let entry = &mut s.hf6_lists[bucket];
                entry.0 += elapsed;
                entry.1 += 1;
            }
            if i == 4 {
                s.mixed.record(marks[0], elapsed);
                if self.stride == FOCUS_STRIDE {
                    let shape = if marks.len() >= 3 { self.colours[number].load(Relaxed) } else { 0 };
                    // An opted-out shape has no fresh marker data in this slot.
                    let six = self.six.get(number).filter(|_| track_six(shape, self.six_plus));
                    s.focus.record_sample(marks, at, shape, six);
                }
                if s.mixed_peak.is_none_or(|(peak, _)| elapsed > peak) {
                    s.mixed_peak = Some((elapsed, marks[0]));
                }
            }
            let group = &mut s.gfx_lists[i];
            group.0 += elapsed;
            group.1 += 1;
        }
        s.spans.push(Span { from, to, queue: which });
        if let Some((_, lists)) = &self.lined {
            let lists = &mut lock(lists).1;
            if lists.len() == LINED {
                lists.pop_front();
            }
            let name = lock(&self.called).remove(&number).unwrap_or(0);
            lists.push_back(Lined { queue: which, name, kinds: marks.to_vec(), at: at.to_vec() });
        }
        Some((from, to))
    }

    pub(super) fn window_span(&self, span: [u64; 2]) {
        lock(&self.sums).windows.push(span);
    }

    /// What keeps the card awake ran from then until then.
    pub(crate) fn counted(&self, ran: [u64; 2]) {
        lock(&self.sums).counts.push(ran);
        if let Some((_, lists)) = &self.lined {
            lock(&self.names).entry(AWAKE).or_insert_with(|| "keeps the card awake".into());
            let lists = &mut lock(lists).1;
            if lists.len() == LINED {
                lists.pop_front();
            }
            lists.push_back(Lined { queue: CARDS, name: 0, kinds: vec![AWAKE], at: ran.to_vec() });
        }
    }

    pub(crate) fn frame(&self) {
        lock(&self.sums).frames += 1;
    }

    // Never make presentation wait for command retirement. A missing
    // snapshot is safe because these totals do not reset between traces.
    pub(super) fn trace(&self, line: &mut String) {
        if self.stride != FOCUS_STRIDE { return }
        let totals = match self.sums.try_lock() {
            Ok(s) => s.focus.totals,
            Err(_) => { line.push_str(" v32_clock_unavailable=1"); return }
        };
        totals.trace(line, self.rate);
    }

    /// The last lists, for a file: a line each, by their beginnings. Times in microseconds from the first one's.
    fn timeline(&self) -> String {
        let Some((_, lists)) = &self.lined else { return String::new() };
        let mut all: Vec<Lined> = lock(lists).1.drain(..).collect();
        all.sort_by_key(|l| l.at[0]);
        let first = all.first().map_or(0, |l| l.at[0]);
        let us = |t: u64| t.saturating_sub(first) as f64 * 1000.0 / self.rate;
        let names = lock(&self.names);
        let mut text = String::new();
        for l in &all {
            let end = l.at[l.kinds.len()];
            text.push_str(&format!("{} {:.1} {:.1} {:.1} #{}", l.queue, us(l.at[0]), us(end), us(end) - us(l.at[0]), l.name));
            for (i, kind) in l.kinds.iter().enumerate() {
                text.push_str(&format!(" | {:.1} {}", us(l.at[i + 1]) - us(l.at[i]), names.get(kind).map_or("?", |n| n.as_str())));
            }
            text.push('\n');
        }
        text
    }

    /// The time since the last report, per frame.
    pub(crate) fn line(&self) -> String {
        if let Some((folder, lists)) = &self.lined {
            let n = {
                let n = &mut lock(lists).0;
                *n += 1;
                *n
            };
            if let Err(e) = std::fs::write(folder.join(format!("timeline-{n}.txt")), self.timeline()) {
                tracing::warn!("PC renderer: no timeline in {}: {e}", folder.display());
            }
        }
        let mut s = lock(&self.sums).take_report();
        let names = lock(&self.names);
        let frames = s.frames.max(1) as f64;
        let ms = |ticks: u64| ticks as f64 / self.rate / frames;
        let mut text = format!("the card's time per frame over {} frames ({} lists had no clock):", s.frames, s.without);
        let (groups, busy, both) = aggregate(&mut s.spans);
        for (n, q) in groups.iter().enumerate() {
            if !self.detailed() {
                text.push_str(&format!(
                    " the {} queue worked {:.2} ms of {:.2} in {:.0} lists;",
                    ["graphics", "compute"][n], ms(q.busy), ms(q.last - q.first), q.lists as f64 / frames,
                ));
                continue;
            }
            let mut kinds: Vec<(u64, u64, u64)> = s.kinds.iter().filter(|((of, _), _)| *of == n).map(|((_, k), (t, c))| (*t, *c, *k)).collect();
            kinds.sort_by_key(|k| std::cmp::Reverse(k.0));
            let shown = kinds.len().min(named(n));
            text.push_str(&format!(
                " the {} queue worked {:.2} ms of {:.2} in {:.0} lists, {:.2} ms of it in {} kinds more than these:",
                ["graphics", "compute"][n],
                ms(q.busy),
                ms(q.last - q.first),
                q.lists as f64 / frames,
                ms(kinds[shown..].iter().map(|k| k.0).sum()),
                kinds.len() - shown,
            ));
            for (ticks, count, kind) in &kinds[..shown] {
                let name = names.get(kind).map_or("?", |n| n.as_str());
                text.push_str(&format!(" | {:.3} ms ({:.1}x) {name}", ms(*ticks), *count as f64 / frames));
            }
            text.push(';');
        }
        let Gaps { times, ticks, covered, longest, near_16 } = gaps(&s.spans, self.rate as u64, &mut s.windows);
        text.push_str(&format!(" gaps between timed engine lists {times} times for 1 ms or longer, {:.1} ms in all;", ticks as f64 / self.rate));
        if super::work::sl_timing() {
            // Gap components in ms per report frame. With no retired window
            // timestamps their contribution is unknown, not zero.
            text.push_str(&format!(" gap_max_ms={:.3} gap_14_18_n={near_16} win_n={}", longest as f64 / self.rate, s.windows.len()));
            if !s.windows.is_empty() {
                text.push_str(&format!(" gap_win_ms={:.3} gap_other_ms={:.3}", ms(covered), ms(ticks - covered)));
            }
            text.push(';');
        }
        if !s.counts.is_empty() {
            let all = |t: u64| t as f64 / self.rate;
            let took = |c: &[u64; 2]| c[1].saturating_sub(c[0]);
            let (at_once, began, longest) = against(&mut s.counts, &s.spans);
            text.push_str(&format!(
                " kept awake by {} counts, {:.1} ms in all and {:.2} the longest, beside lists of each queue for {} ms, {began} lists began while one ran, which \
                 went on for {:.2} ms at the most;",
                s.counts.len(),
                all(s.counts.iter().map(took).sum()),
                all(s.counts.iter().map(took).max().unwrap_or(0)),
                at_once.map(|t| format!("{:.2}", all(t))).join("+"),
                all(longest),
            ));
        }
        if busy[1..].iter().any(|&b| b != 0) {
            let each: Vec<String> = busy.iter().map(|&b| format!("{:.2}", ms(b))).collect();
            text.push_str(&format!(" by queue {} ms, {:.2} ms of the graphics queue's beside another;", each.join("+"), ms(both)));
        }
        if !self.detailed() {
            // Same frame divisor as queue time. Overlapping lists can make
            // the sum larger than the queue's busy time. Counts are totals.
            if let Some((ticks, tag)) = s.mixed_peak {
                let _ = write!(text, " mixed_peak_ms={:.3}", ticks as f64 / self.rate);
                if tag & DISPATCH_TAGGED != 0 {
                    let _ = write!(text, " mixed_first_cs48={:012x}", tag >> 16);
                }
            }
            for (name, (ticks, n)) in GFX_GROUPS.into_iter().zip(s.gfx_lists) {
                let _ = write!(text, " gfx_list_{name}_ms={:.3} gfx_list_{name}_n={n}", ms(ticks));
            }
            for (name, (ticks, n)) in HF6_LABELS.into_iter().zip(s.hf6_lists) {
                let _ = write!(text, " hf6_list_{name}_ms={:.3} hf6_list_{name}_n={n}", ms(ticks));
            }
            if s.mixed_peak.is_some() {
                s.mixed.report(&mut text, self.rate, frames);
            }
            if self.stride == FOCUS_STRIDE { s.focus.report(&mut text, self.rate); }
        }
        text
    }
}

// SAFETY: D3D12 objects are free-threaded; a list's place among the answers is its own.
unsafe impl Send for Clock {}
// SAFETY: as above.
unsafe impl Sync for Clock {}

static CLOCK: OnceLock<Option<Clock>> = OnceLock::new();

/// 0: no clock is wanted. (`LARP_CARD_TIMES=1` is Tequila's name for the first report.)
pub(crate) fn wanted() -> u32 {
    static WANTED: OnceLock<u32> = OnceLock::new();
    let says = |name| std::env::var(name).ok();
    let any = |v: String| u32::from(!matches!(v.trim(), "" | "0"));
    *WANTED.get_or_init(|| says("LARP_PC_RENDER_TIMES").and_then(|v| v.trim().parse().ok()).or_else(|| says("LARP_CARD_TIMES").map(any)).unwrap_or(0))
}

/// `LARP_PC_RENDER_TIMELINE=<folder>`: see the module.
fn lined() -> Option<(PathBuf, Mutex<(u32, VecDeque<Lined>)>)> {
    let folder = PathBuf::from(std::env::var_os("LARP_PC_RENDER_TIMELINE").filter(|f| !f.is_empty())?);
    if let Err(e) = std::fs::create_dir_all(&folder) {
        tracing::warn!("PC renderer: no timelines in {}: {e}", folder.display());
        return None;
    }
    Some((folder, Mutex::default()))
}

/// Kinds a report names of a queue.
fn named(queue: usize) -> usize {
    static ALL: OnceLock<Option<usize>> = OnceLock::new();
    ALL.get_or_init(|| std::env::var("LARP_PC_RENDER_TIMES_NAMED").ok()?.trim().parse().ok()).unwrap_or(NAMED[queue])
}

/// Starts the clock, if one is wanted.
pub(crate) fn start(device: &ID3D12Device) {
    CLOCK.get_or_init(|| {
        if wanted() == 0 {
            return None;
        }
        let detailed = std::env::var("LARP_PC_RENDER_TIMES").is_ok_and(|v| v.trim().parse::<u32>().is_ok_and(|n| n > 0));
        Clock::new(device, detailed).inspect(|clock| {
            tracing::info!(timestamps_per_list = clock.stride, "Tequila Private R21: GPU clock");
        }).inspect_err(|why| tracing::warn!(why, "PC renderer: no clock of the card's")).ok()
    });
}

/// The clock, if it runs.
#[inline]
pub(crate) fn running() -> Option<&'static Clock> {
    CLOCK.get()?.as_ref()
}

#[cfg(test)]
mod tests {
    #[test]
    fn hf6_list_labels_preserve_group_serial_and_dispatch_hash() {
        use super::*;
        let mask = DRAW | DISPATCH | DISPATCH_TAGGED | (FOCUS_CS << 16);
        assert_eq!(hf6_bucket(mask),None);
        for (i,key) in [HF6_HAIR,HF6_LIGHT,HF6_BLEND,HF6_RAYS,HF6_HAIR|HF6_LIGHT].into_iter().enumerate() {
            assert_eq!(hf6_bucket(mask | key),Some(i));
            assert_eq!(gfx_group(mask | key),gfx_group(mask));
            assert_eq!((mask | key)>>16,FOCUS_CS);
        }
        assert_eq!(hf6_tags(&super::super::desc::Pipeline::compute(0x6d7f_e774_5ab9_c6d8,0)),HF6_RAYS);
    }
    use super::super::testgpu::Gpu;
    use super::*;
    use windows::core::Interface;

    /// Work of two queues at once counts for each of them, and once as work beside the other; a queue's own lists that overlap count once.
    #[test]
    fn work_beside_other_work_is_told_from_work_alone() {
        let span = |queue, from, to| Span { from, to, queue };
        let mut spans = vec![span(0, 100, 200), span(0, 190, 300), span(1, 150, 160), span(2, 155, 220), span(0, 400, 500), span(1, 290, 420), span(3, 600, 700)];
        let (_, busy, both) = aggregate(&mut spans);
        assert_eq!((busy, both), ([300, 140, 65, 100, 0, 0, 0, 0], 70 + 10 + 20));
        let (_, busy, both) = aggregate(&mut []);
        assert_eq!((busy, both), ([0; CARDS], 0));
    }

    #[test]
    fn r15_window_intersects_only_eligible_gaps_once() {
        let span = |from, to| Span { queue: 0, from, to };
        let spans = [span(0, 20), span(8, 15), span(50, 60), span(220, 230), span(235, 250)];
        // [20,50) contributes 25. [60,220) contributes 40+20. Ignore the final 5.
        let mut windows = [[200, 300], [45, 80], [25, 50], [30, 40], [45, 80], [70, 100], [18, 12]];
        assert_eq!(gaps(&spans, 10, &mut windows), Gaps { times: 2, ticks: 190, longest: 160, near_16: 1, covered: 85 });
        assert_eq!(gaps(&spans, 10, &mut [[0, u64::MAX]]).covered, 190);
        assert_eq!(gaps(&[], 10, &mut windows), Gaps::default());
    }

    #[test]
    fn r10_reversed_disjoint_and_boundary_lists_keep_the_full_window() {
        let span = |from, to| Span { queue: 0, from, to };
        let mut spans = [span(40, 50), span(10, 20), span(4, 0), span(5, 5), span(20, 23)];
        let ([g, c], _, both) = aggregate(&mut spans);
        assert_eq!((g.first, g.last, g.busy, g.lists), (10, 50, 23, 5));
        assert_eq!((c.busy, both, idle(&spans, 1)), (0, 0, (1, 17)));
        let ([g, _], _, _) = aggregate(&mut [span(u64::MAX - 2, u64::MAX), span(0, u64::MAX - 1)]);
        assert_eq!(g.busy, u64::MAX);
    }

    #[test]
    fn r10_chronological_union_matches_discrete_gpu_ticks() {
        let all: Vec<_> = (0..3).flat_map(|queue| (0..4).flat_map(move |from|
            (0..4).map(move |to| Span { queue, from, to }))).collect();
        for &a in &all {
            for &b in &all {
                for &c in &all {
                    let mut spans = [a, b, c];
                    let (q, busy, both) = aggregate(&mut spans);
                    let masks = [0, 1, 2].map(|i| (0..3).fold(0u32, |mask, t|
                        mask | (u32::from(spans.iter().any(|s| s.queue == i && s.from <= t && t < s.to)) << t)));
                    let n = |m: u32| u64::from(m.count_ones());
                    let other = masks[1] | masks[2];
                    assert_eq!((q[0].busy, q[1].busy, both), (n(masks[0]), n(other), n(masks[0] & other)));
                    assert_eq!(busy[..3], masks.map(n));
                    assert_eq!(q[0].lists + q[1].lists, 3);
                }
            }
        }
    }

    #[test]
    fn r16_keepalive_sweep_matches_every_pair() {
        // Original report as oracle, including overlapping counts, equal
        // endpoints, empty/reversed spans, all queues and unordered arrivals.
        let reference = |counts: &[[u64; 2]], spans: &[Span]| {
            let (mut at_once, mut began, mut longest) = ([0; CARDS], 0, 0);
            for &[from, to] in counts {
                for s in spans {
                    at_once[s.queue] += s.to.min(to).saturating_sub(s.from.max(from));
                    if (from..to).contains(&s.from) {
                        began += 1;
                        longest = longest.max(to - s.from);
                    }
                }
            }
            (at_once, began, longest)
        };
        let mut spans: Vec<_> = (0..10).rev().flat_map(|from| (0..10).map(move |to|
            Span { from, to, queue: (from + to) as usize % CARDS })).collect();
        spans.push(Span { from: u64::MAX - 2, to: u64::MAX, queue: 0 });
        for _ in 0..2 {
            for a in 0..10 {
                for b in 0..10 {
                    let mut counts = [[3, 5], [a, b], [6, 8], [2, 9], [3, 5], [u64::MAX - 1, u64::MAX]];
                    let expected = reference(&counts, &spans);
                    assert_eq!(against(&mut counts, &spans), expected);
                }
            }
            spans.sort_unstable_by_key(|s| s.from);
        }
        assert_eq!(against(&mut [], &spans), ([0; CARDS], 0, 0));
        assert_eq!(against(&mut [[0, 2]], &[]), ([0; CARDS], 0, 0));
    }

    #[test]
    fn r16_keepalive_loading_transition_at_report_scale() {
        // Synthetic shape of a 300-frame loading transition. Only the last
        // 74 counts touch a list. No wall-clock threshold in a unit test.
        let mut counts: Vec<_> = (0..867).map(|i| [4 * i, 4 * i + 2]).collect();
        let spans: Vec<_> = (793..793 + 32_700).map(|i| Span {
            from: 4 * i + 1, to: 4 * i + 3, queue: 0,
        }).collect();
        let mut overlap = [0; CARDS];
        overlap[0] = 74;
        assert_eq!(against(&mut counts, &spans), (overlap, 74, 1));
    }

    #[test]
    fn a_list_that_begins_while_the_card_is_kept_awake_is_seen() {
        let span = |queue, from, to| Span { from, to, queue };
        let spans = [span(0, 100, 200), span(0, 260, 400), span(2, 190, 300), span(1, 500, 600)];
        // (The first count ran beside the end of one list and over the beginning of another.)
        assert_eq!(against(&mut [[180, 250], [420, 440]], &spans), ([20, 0, 60, 0, 0, 0, 0, 0], 1, 60));
        assert_eq!(against(&mut [[590, 700]], &spans), ([0, 10, 0, 0, 0, 0, 0, 0], 0, 0));
    }

    #[test]
    fn the_card_waits_only_where_no_queue_works() {
        let span = |queue, from, to| Span { from, to, queue };
        // (Another queue fills the first gap; the next is 50 long; the last one is too short to count.)
        let mut spans = [span(0, 1000, 1100), span(0, 1200, 1300), span(1, 1050, 1250), span(2, 1350, 1400), span(0, 1409, 1500)];
        // Exercise the same order as Clock::line, starting with unsorted retirements.
        let (groups, _, overlap) = aggregate(&mut spans);
        assert_eq!((groups[0].busy, groups[1].busy, overlap), (291, 250, 100));
        assert_eq!(idle(&spans, 10), (1, 50));
        assert_eq!(idle(&spans, 9), (2, 59));
        assert_eq!(idle(&[], 9), (0, 0));
    }

    #[test]
    fn v22_mixed_whole_list_cost_is_ranked_by_sum_not_peak() {
        let mut mixed = MixedLists::default();
        let mark = |hash| {
            let mut m = DRAW | DISPATCH;
            dispatch_tag(&mut m, Some(hash));
            m
        };
        mixed.record(mark(0), 15);
        mixed.record(mark(7), 12);
        mixed.record(mark(7) | TRANSFER, 19);
        mixed.record(mark(7), 10);
        mixed.record(DRAW | DISPATCH, 100);
        mixed.record(mark(4), 3);
        let mut line = String::new();
        mixed.report(&mut line, 10.0, 2.0);
        assert!(line.contains("mixed_groups=4 mixed_untagged_n=1 mixed_untagged_ms=5.000"));
        assert!(line.contains("mixed_top1_first_cs48=000000000007 mixed_top1_transfer=0 mixed_top1_n=2 mixed_top1_ms=1.100 mixed_top1_peak_ms=1.200"));
        assert!(line.contains("mixed_top2_first_cs48=000000000007 mixed_top2_transfer=1 mixed_top2_n=1 mixed_top2_ms=0.950"));
        assert!(line.contains("mixed_top3_first_cs48=000000000000"));
        assert!(!line.contains("mixed_top4"));
    }

    #[test]
    fn v22_mixed_overflow_keeps_existing_tags_and_resets_each_report() {
        let mut sums = Sums::default();
        let slots = sums.mixed.groups.len();
        for n in 0..=slots {
            let mut m = DRAW | DISPATCH;
            dispatch_tag(&mut m, Some(n as u64));
            sums.mixed.record(m, n as u64 + 1);
        }
        let mut last = DRAW | DISPATCH;
        dispatch_tag(&mut last, Some(slots as u64 - 1));
        sums.mixed.record(last, 5);
        let mut report = std::mem::take(&mut sums);
        assert_eq!((sums.mixed.used, sums.mixed.overflow.count), (0, 0));
        let mut line = String::new();
        report.mixed.report(&mut line, 1.0, 1.0);
        assert_eq!(report.mixed.used, slots);
        assert_eq!((report.mixed.overflow.count, report.mixed.overflow.ticks), (1, slots as u64 + 1));
        assert_eq!((report.mixed.groups[0].count, report.mixed.groups[0].ticks), (2, slots as u64 + 5));
    }

    #[test]
    fn v24_focus_limits_stamps_and_preserves_the_list_key() {
        let mut mask = DRAW | DISPATCH;
        dispatch_tag(&mut mask, Some(0xcafe_291b_38ea_9ce1));
        assert!(focus_sample(mask, 0));
        assert!(!focus_sample(mask | TRANSFER, 0));
        assert!(!focus_sample(mask ^ (1 << 16), 0));
        let chosen = (0..32768).filter(|&n| focus_sample(mask, n)).count();
        assert!((1020..=1028).contains(&chosen));
        for tail in [DISPATCH, HOME] {
            let mut marks = vec![mask, DISPATCH];
            for kind in [DISPATCH, DRAW, DRAW, tail, DRAW, DISPATCH, HOME] {
                if focus_boundary(&marks, kind) { marks.push(kind); }
            }
            assert_eq!(marks, [mask, DISPATCH, DRAW, tail]);
            assert_eq!(marks.len() + 1, FOCUS_STRIDE);
            assert_eq!(gfx_group(marks[0]), 4);
            assert_eq!(marks[0] >> 16, FOCUS_CS);
        }
    }

    #[test]
    fn v24_focus_counts_only_completed_samples_and_averages_per_list() {
        let mut m = DRAW | DISPATCH;
        dispatch_tag(&mut m, Some(FOCUS_CS));
        let mut s = Sums::default();
        s.focus.record(&[m], &[1, 200], 0); // unsampled
        s.focus.record(&[m | TRANSFER, DISPATCH], &[0, 9, 18], 0); // late transfer
        s.focus.record(&[m, DISPATCH], &[10, 20, 19], 0); // reversed
        s.focus.record(&[m, DISPATCH, DRAW, DISPATCH], &[10, 14, 22, 38, 40], 0);
        s.focus.record(&[m, DISPATCH, HOME], &[20, 22, 26, 30], 0);
        let mut snapshot = std::mem::take(&mut s);
        assert_eq!(snapshot.focus.ticks, [6, 12, 16, 6]);
        let mut line = String::new();
        snapshot.focus.report(&mut line, 2.0);
        assert!(line.contains("v24_lists=4 v24_samples=2 v24_invalid=1"));
        assert!(line.contains("v24_pre_avg_ms=1.5000 v24_dispatch_avg_ms=3.0000 v24_draw_avg_ms=4.0000 v24_tail_avg_ms=1.5000"));
        line.clear();
        s.focus.report(&mut line, 2.0);
        assert!(line.contains("v24_lists=0 v24_samples=0") && !line.contains("_avg_ms"));
    }

    #[test]
    fn v25_focus_draw_labels_preserve_boundaries_and_reject_late_transfers() {
        let mut m = DRAW | DISPATCH;
        dispatch_tag(&mut m, Some(FOCUS_CS));
        let mut marks = [m, DISPATCH, DRAW];
        for _ in 0..17 {
            focus_draw(&mut marks, Some(0xcafe_0123_4567_89ab), None, Some(0xface_dead_beef_f00d));
        }
        assert_eq!(marks[0], m);
        assert_eq!(marks[1] & 0xffff, 17);
        assert_eq!(marks[2] & CHANGED, 0);
        assert!(!focus_boundary(&marks, DRAW));
        assert!(focus_boundary(&marks, DISPATCH) && focus_boundary(&marks, HOME));
        let mut f = FocusTimes::default();
        f.record(&marks, &[1, 2, 4, 12], 0);
        focus_draw(&mut marks, None, Some(1), None);
        let mut ended = [m, marks[1], marks[2], DISPATCH];
        assert!(!focus_boundary(&ended, DRAW));
        focus_draw(&mut ended, None, None, Some(2));
        assert_eq!(&ended[..3], &marks);
        f.record(&ended, &[1, 2, 4, 16, 20], 0);
        ended[0] |= TRANSFER;
        f.record(&ended, &[1, 2, 4, 80, 90], 0);
        assert_eq!(f.ticks, [2, 4, 20, 4]);
        let mut line = String::new();
        f.report(&mut line, 2.0);
        assert!(line.contains("v24_draw_avg_ms=5.0000"));
        assert!(line.contains("v25_d1_first=ms0123456789ab_psdeadbeeff00d v25_d1_n=2 v25_d1_marks=35 v25_d1_mixed_n=1 v25_d1_avg_ms=5.0000 v25_d1_peak_ms=6.0000"));
    }

    #[test]
    fn v32_focus_totals_survive_reports_and_only_count_valid_retired_lists() {
        let m = DRAW | DISPATCH | DISPATCH_TAGGED | (FOCUS_CS << 16);
        let d = DRAW | IDENTIFIED | COLOUR_RUN;
        let mut s = Sums::default();
        s.focus.record(&[m], &[1, 200], 0);
        s.focus.record(&[m | TRANSFER, 2, d], &[10, 11, 12, 14], SIX_SHAPE);
        s.focus.record(&[m ^ (1 << 16), 2, d], &[10, 11, 12, 14], SIX_SHAPE);
        s.focus.record(&[m, 4, d], &[10, 21, 20, 40], SIX_SHAPE);
        s.focus.record(&[m, 4, d, HOME], &[10, 14, 22, 38, 40], SIX_SHAPE);
        let snapshot = s.take_report();
        assert_eq!((snapshot.focus.samples, snapshot.focus.invalid), (1, 1));
        assert_eq!((s.focus.samples, s.focus.invalid), (0, 0));
        s.focus.record(&[m, DISPATCH, HOME], &[20, 22, 26, 30], 0);
        s.focus.record(&[m, 5, DRAW | IDENTIFIED | DEPTH_RUN], &[20, 22, 26, 30], 0);
        let mut line = String::new();
        s.focus.totals.trace(&mut line, 2.0);
        assert!(line.contains("v32_lists_n=4 v32_lists_us=124500 v32_sample_n=3 v32_draw_n=2 v32_draw_us=10000"));
        assert!(line.contains("v32_colour_n=1 v32_colour_us=8000 v32_colour_marks=4"));
        assert_eq!(s.take_report().focus.samples, 2);
        assert_eq!(s.focus.totals.lists, 4);
    }

    #[test]
    fn hf5_quality_uses_separate_completed_runs_and_same_timestamps() {
        assert_eq!(SIX_Q1080, colour_shape(1280, 720, 0, 28, 6, true));
        assert!(track_six(SIX_Q1080, false));
        assert!(!track_six(colour_shape(1280, 720, 0, 28, 6, false), true));
        let mut sums = Sums::default();
        for (key, issued) in [(SIX_Q1080, 64), (SIX_Q1080, 63), (SIX_SHAPE, 64), (SIX_PLUS, 64)] {
            let slot = SixSlot::default();
            for i in 1..=64 {
                let cmd = Work::Indirect { kind: 3, address: i * 12 };
                slot.note(i, &cmd, None, None);
                if i <= issued { slot.issued.note(cmd); }
            }
            sums.focus.record_sample(&[DRAW | DISPATCH | DISPATCH_TAGGED | (FOCUS_CS << 16), 64, DRAW | IDENTIFIED | COLOUR_RUN],
                &[0, 1, 2, 22], key, Some(&slot));
        }
        let mut report = sums.take_report();
        let mut line = String::new();
        report.focus.report(&mut line, 2.0);
        assert!(line.contains("v43_q1080_incomplete_n=1"));
        assert_eq!(report.focus.q1080.issued.bins[2].ticks, 20);
        let totals = sums.focus.totals;
        assert_eq!(totals.q1440_mesh[0], (1, 64, 20));
        assert_eq!(totals.q1080_mesh[0], (1, 64, 20));
        totals.trace(&mut line, 2.0);
        assert!(line.contains("hf5_q1080_i64_n=1 hf5_q1080_i64_cmd=64 hf5_q1080_i64_us=10000"));
    }

    #[test]
    fn v45_mesh_trace_counts_only_completed_q1440_runs_across_reports() {
        let mut sums = Sums::default();
        let slot = SixSlot::default();
        let mask = DRAW | DISPATCH | DISPATCH_TAGGED | (FOCUS_CS << 16);
        let tag = DRAW | IDENTIFIED | COLOUR_RUN;
        let run = |s: &mut Sums, shape: u64, dm: u64, im: u64, complete: bool, ticks: u64| {
            let n = dm + im;
            for i in 1..=n {
                let command = if i <= dm { Work::Groups { count: 5 } } else { Work::Indirect { kind: 3, address: i * 12 } };
                slot.note(i, &command, None, None);
                if complete || i < n { slot.issued.note(command); }
            }
            s.focus.record_sample(&[mask, n, tag], &[0, 1, 2, 2 + ticks], shape, Some(&slot));
        };
        run(&mut sums, SIX_SHAPE, 0, 63, true, 1);
        run(&mut sums, SIX_SHAPE, 0, 64, true, 10);
        run(&mut sums, SIX_SHAPE, 0, 127, true, 12);
        run(&mut sums, SIX_SHAPE, 0, 128, true, 1);
        run(&mut sums, SIX_SHAPE, 0, 90, false, 1);
        run(&mut sums, SIX_PLUS, 0, 80, true, 1);
        assert_eq!(sums.take_report().focus.six.issued.bins[2].ticks, 22);
        run(&mut sums, SIX_SHAPE, 1, 255, true, 1);
        run(&mut sums, SIX_SHAPE, 1, 256, true, 30);
        run(&mut sums, SIX_SHAPE, 2, 300, false, 1);
        assert_eq!(sums.focus.totals.q1440_mesh, [(2, 191, 22), (1, 257, 30)]);
        let mut line = String::new();
        sums.focus.totals.trace(&mut line, 2.0);
        assert!(line.contains("v45_q1440_i64_n=2 v45_q1440_i64_cmd=191 v45_q1440_i64_us=11000"));
        assert!(line.contains("v45_q1440_mix256_n=1 v45_q1440_mix256_cmd=257 v45_q1440_mix256_us=15000"));
    }

    #[test]
    fn v43_exclusions_partition_sampled_runs_without_timing_one_draw() {
        let mut f = FocusTimes::default();
        let slot = SixSlot::default();
        let mask = DRAW | DISPATCH | DISPATCH_TAGGED | (FOCUS_CS << 16);
        let tag = DRAW | IDENTIFIED | COLOUR_RUN;
        let mesh = Work::Indirect { kind: 3, address: 24 };
        let raster = Work::Indices { count: 6, instances: 2, first: 0, base: 0 };
        let direct = Work::Groups { count: 5 };
        let indirect = Work::Indirect { kind: 0, address: 36 };
        let mut record = |shape: u64, work: &[Work], issued: usize, ticks: u64| {
            for (i, &command) in work.iter().enumerate() {
                slot.note(i as u64 + 1, &command, None, None);
                if i < issued { slot.issued.note(command); }
            }
            let marks = [mask, work.len() as u64, tag];
            f.record_sample(&marks, &[0, 1, 2, 2 + ticks], shape, Some(&slot));
        };
        record(SIX_SHAPE, &[mesh, direct, raster, indirect], 4, 42);
        record(SIX_SHAPE, &[raster, indirect], 2, 18);
        record(SIX_SHAPE, &[mesh, raster], 1, 12);
        record(SIX_SHAPE, &[mesh], 0, 8);
        record(SIX_SHAPE, &[mesh], 1, 10);
        record(SIX_PLUS, &[raster], 1, 4);
        let s = &f.six.issued;
        assert_eq!(s.excluded, 4);
        assert_eq!(s.exclusions.each_ref().map(|b| b.cost.ticks), [18, 42, 20]);
        assert_eq!(s.exclusions.iter().map(|b| b.cost.n).sum::<u64>(), s.excluded);
        assert_eq!(s.exclusions.iter().map(|b| b.cost.ticks).sum::<u64>() + s.bins.iter().map(|b| b.ticks).sum::<u64>(),
                   f.six.route.iter().map(|b| b.ticks).sum::<u64>());
        let mut line = String::new();
        f.report(&mut line, 2.0);
        assert!(line.contains("v43_q1440_mesh_raster_n=1 v43_q1440_mesh_raster_marks=4 v43_q1440_mesh_raster_dm=1 v43_q1440_mesh_raster_im=1 v43_q1440_mesh_raster_vi=2 v43_q1440_mesh_raster_ms=21.0000"));
        assert!(line.contains("v43_q1440_incomplete_n=2 v43_q1440_incomplete_marks=3"));
        assert!(line.contains("v43_plus_raster_n=1"));
        assert!(!line.contains("v43_plus_incomplete"));
    }

    #[test]
    fn v32_pair_share_partitions_complete_mesh_runs_by_route_without_double_counting() {
        let mut sums = SixRuns::default();
        let slot = SixSlot::default();
        for (direct, pair, ticks) in [(4, 0, 10), (0, 1, 12), (1, 2, 14), (3, 3, 16), (0, 4, 18)] {
            for n in 1..=4 {
                let work = if n <= direct { Work::Groups { count: 2 } } else { Work::Indirect { kind: 3, address: n * 12 } };
                slot.note(n, &work, Some(SIX_MESH), (n <= pair).then_some(SIX_PIXEL));
                slot.issued.note(work);
            }
            sums.record(&slot, 4, ticks);
        }
        // A marker without a recorded command cannot enter the new partition.
        slot.note(1, &Work::Groups { count: 2 }, Some(SIX_MESH), Some(SIX_PIXEL));
        sums.record(&slot, 1, 90);
        let by_pair = &sums.issued.by_pair;
        assert_eq!(by_pair[0].map(|b| b.ticks), [10, 0, 0, 0]);
        assert_eq!(by_pair[1].map(|b| b.ticks), [0, 12, 0, 18]);
        assert_eq!(by_pair[2].map(|b| b.ticks), [0, 0, 30, 0]);
        assert_eq!(by_pair.iter().flatten().map(|b| b.ticks).sum::<u64>(),
            sums.issued.bins.iter().map(|b| b.ticks).sum::<u64>());
        let mut line = String::new();
        sums.report(&mut line, 2.0);
        assert!(line.contains("v32_both_ge50_n=2 v32_both_ge50_marks=8 v32_both_ge50_ms=15.0000 v32_both_ge50_peak_ms=8.0000"));
    }

    #[test]
    fn v30_issued_mesh_counts_distinct_near_and_equal_arguments_and_resets() {
        let mut sums = SixRuns::default();
        let slot = SixSlot::default();
        // A direct draw between indirect commands does not break their
        // argument sequence. The first address is valid even when zero.
        let im = |address| Work::Indirect { kind: 3, address };
        let draws = [im(0), Work::Groups { count: u32::MAX }, im(0), im(12), im(65548), im(u64::MAX)];
        for (i, work) in draws.into_iter().enumerate() {
            slot.note(i as u64 + 1, &work, None, None);
            slot.issued.note(work);
        }
        sums.record(&slot, 6, 32);
        let work = im(u64::MAX);
        slot.note(1, &work, None, None);
        slot.issued.note(work);
        sums.record(&slot, 1, 8);
        let s = &sums.issued;
        assert_eq!((s.adjacent, s.same, s.near), (4, 1, 1));
        assert_eq!((s.direct, s.groups), (1, u64::from(super::super::parts::PART)));
        assert_eq!(s.bins.map(|b| b.ticks), [0, 8, 0, 0, 32, 0]);
        let mut line = String::new();
        sums.report(&mut line, 2.0);
        assert!(line.contains("v30_mix1_n=1 v30_mix1_im=5 v30_mix1_ms=16.0000 v30_mix1_peak_ms=16.0000"));
    }

    #[test]
    fn v30_mesh_bins_partition_only_fully_issued_mesh_runs() {
        let mut sums = SixRuns::default();
        let slot = SixSlot::default();
        for (dm, im) in [(1, 0), (0, 63), (0, 64), (0, 127), (0, 128), (2, 255), (1, 256)] {
            for n in 1..=dm + im {
                let work = if n <= dm { Work::Groups { count: 2 } } else { Work::Indirect { kind: 3, address: n * 12 } };
                slot.note(n, &work, None, None);
                slot.issued.note(work);
            }
            sums.record(&slot, dm + im, 10);
        }
        // An early return after marking, then a non-mesh draw.
        slot.note(1, &Work::Indirect { kind: 3, address: 0 }, None, None);
        sums.record(&slot, 1, 22);
        slot.note(1, &Work::Vertices { count: 3, instances: 1, first: 0 }, None, None);
        sums.record(&slot, 1, 24);
        let s = &sums.issued;
        assert_eq!((s.excluded, s.direct, s.groups), (2, 4, 8));
        assert_eq!(s.bins.map(|b| b.ticks), [10, 10, 20, 10, 10, 10]);
        assert_eq!(s.bins.map(|b| b.markers), [0, 63, 191, 128, 255, 256]);
        assert_eq!(s.bins[2].peak, 10);
        assert_eq!(sums.route.iter().map(|g| g.ticks).sum::<u64>(), 116);
    }

    #[test]
    fn v29_six_counts_marker_routes_and_resets_the_slot_on_reuse() {
        assert_eq!(SIX_SHAPE, colour_shape(1712, 960, 0, 28, 6, true));
        let slot = SixSlot::default();
        let mut sums = SixRuns::default();
        let parts = [
            Work::Vertices { count: 3, instances: 1, first: 0 },
            Work::Indices { count: 6, instances: 1, first: 0, base: 0 },
            Work::Groups { count: 1 },
            Work::Indirect { kind: 0, address: 0 },
            Work::Indirect { kind: 1, address: 0 },
            Work::Indirect { kind: 3, address: 0 },
        ];
        for (i, work) in parts.iter().enumerate() {
            let mesh = matches!(i, 2 | 5).then_some(0xfedc_0000_0000_0000 | SIX_MESH);
            let ps = matches!(i, 1 | 2 | 5).then_some(0x1234_0000_0000_0000 | SIX_PIXEL);
            slot.note(i as u64 + 1, work, mesh, ps);
        }
        sums.record(&slot, 6, 12);
        assert_eq!(sums.markers, [1; 6]);
        assert_eq!((sums.pair, sums.repeated), (2, 1));
        slot.note(1, &parts[5], None, Some(0x1234_0000_0000_0000 | SIX_PIXEL));
        sums.record(&slot, 1, 8);
        slot.note(1, &parts[0], None, None);
        sums.record(&slot, 1, 4);
        assert_eq!(sums.markers, [2, 1, 1, 1, 1, 2]);
        assert_eq!((sums.pair, sums.repeated), (2, 1));
        assert_eq!(sums.route.map(|g| g.ticks), [4, 8, 12]);
        assert_eq!(sums.tagged.map(|g| (g.n, g.markers, g.ticks)), [(2, 2, 12), (1, 6, 12)]);
        let mut line = String::new();
        sums.report(&mut line, 2.0);
        assert!(line.contains("v29_six_n=3 v29_six_rejected=0"));
        assert!(line.contains("v29_both_n=1 v29_both_marks=6 v29_both_ms=6.0000"));
        assert!(line.contains("v29_present_n=1 v29_present_marks=6 v29_present_ms=6.0000"));
    }

    #[test]
    fn v38_plus_retired_mesh_shares_count_whole_runs_once_and_exclude_missing_commands() {
        let m = DRAW | DISPATCH | DISPATCH_TAGGED | (FOCUS_CS << 16);
        let d = DRAW | IDENTIFIED | COLOUR_RUN;
        let mut f = FocusTimes::default();
        let slot = SixSlot::default();
        for (dm, im, ticks) in [(2, 0, 3), (0, 2, 5), (4, 2, 7), (2, 4, 11), (2, 3, 13), (1, 3, 17)] {
            for n in 1..=dm + im {
                let work = if n <= dm { Work::Groups { count: 4 } } else { Work::Indirect { kind: 3, address: n * 12 } };
                slot.note(n, &work, None, None);
                slot.issued.note(work);
            }
            f.record_sample(&[m, dm + im, d], &[0, 1, 2, 2 + ticks], SIX_PLUS, Some(&slot));
        }
        let direct = Work::Groups { count: 7 };
        slot.note(1, &direct, None, None);
        f.record_sample(&[m, 1, d], &[0, 1, 2, 72], SIX_PLUS, Some(&slot));
        slot.issued.note(direct);
        f.record_sample(&[m, 1, d], &[0, 1, 2, 92], SIX_SHAPE, Some(&slot));
        let s = &f.plus.issued;
        assert_eq!(s.excluded, 1);
        assert_eq!(s.by_share.each_ref().map(|b| b.cost.ticks), [3, 5, 7, 28, 13]);
        assert_eq!(s.by_share.iter().map(|b| b.cost.ticks).sum::<u64>(), s.bins.iter().map(|b| b.ticks).sum::<u64>());
        let mut line = String::new();
        f.report(&mut line, 2.0);
        assert!(line.contains(" v38_plus_mix_i_n=2 v38_plus_mix_i_dm=3 v38_plus_mix_i_im=7 v38_plus_mix_i_groups=12 v38_plus_mix_i_ms=14.0000 v38_plus_mix_i_peak_ms=8.5000"));
        assert!(line.contains(" v38_plus_direct_n=1 v38_plus_direct_dm=2 v38_plus_direct_im=0 v38_plus_direct_groups=8 v38_plus_direct_ms=1.5000"));
        assert!(!line.contains("v37_plus_v38"));
        assert!(line.contains(" v39_q1440_direct_n=1 v39_q1440_direct_dm=1 v39_q1440_direct_im=0 v39_q1440_direct_groups=7 v39_q1440_direct_ms=45.0000"));
        assert!(!line.contains("v39_q1440_mix"));
    }

    #[test]
    fn v37_quality_plus_keeps_marker_times_separate_from_1440_and_opt_out() {
        let m = DRAW | DISPATCH | DISPATCH_TAGGED | (FOCUS_CS << 16);
        let d = DRAW | IDENTIFIED | COLOUR_RUN;
        let mut f = FocusTimes::default();
        let slot = SixSlot::default();
        assert_eq!(SIX_PLUS, colour_shape(1360, 768, 0, 28, 6, true));
        assert!(track_six(SIX_PLUS, true));
        assert!(!track_six(SIX_PLUS, false));
        assert!(track_six(SIX_SHAPE, false));
        assert!(!track_six(VARIABLE_SHAPE, true));
        assert!(!track_six(colour_shape(1360, 768, 0, 28, 6, false), true));
        slot.note(1, &Work::Groups { count: 4 }, Some(SIX_MESH), Some(SIX_PIXEL));
        f.record_sample(&[m, 1, d], &[1, 3, 5, 15], SIX_PLUS, Some(&slot));
        f.record_sample(&[m, 1, d], &[1, 3, 5, 24], SIX_PLUS, None);
        f.record_sample(&[m, 1, d], &[1, 3, 5, 7], SIX_SHAPE, Some(&slot));
        let mut line = String::new();
        f.report(&mut line, 1.0);
        assert!(line.contains(" v37_plus_v29_direct_n=1 v37_plus_v29_direct_marks=1 v37_plus_v29_direct_ms=10.0000"));
        assert!(line.contains(" v29_direct_n=1 v29_direct_marks=1 v29_direct_ms=2.0000"));
        assert_eq!(f.plus.rejected, 0);
    }

    #[test]
    fn v29_six_only_counts_unambiguous_completed_colour_runs() {
        let m = DRAW | DISPATCH | DISPATCH_TAGGED | (FOCUS_CS << 16);
        let d = DRAW | IDENTIFIED | COLOUR_RUN;
        let mut f = FocusTimes::default();
        let slot = SixSlot::default();
        slot.note(1, &Work::Groups { count: 4 }, Some(SIX_MESH), Some(SIX_PIXEL));
        for key in [0, VARIABLE_SHAPE, colour_shape(1712, 960, 0, 28, 6, false), colour_shape(1712, 960, 0, 28, 3, true)] {
            f.record_sample(&[m, 1, d], &[1, 3, 5, 15], key, Some(&slot));
        }
        f.record_sample(&[m, 1, d], &[1, 3, 5, 15], SIX_SHAPE, None);
        f.record_sample(&[m | TRANSFER, 1, d], &[1, 3, 5, 15], SIX_SHAPE, Some(&slot));
        f.record_sample(&[m, 1, d | DEPTH_RUN], &[1, 3, 5, 15], SIX_SHAPE, Some(&slot));
        f.record_sample(&[m, 1, d], &[1, 3, 5, 4], SIX_SHAPE, Some(&slot));
        assert_eq!(f.six.markers, [0; 6]);
        assert_eq!(f.six.rejected, 0);
        f.record_sample(&[m, 1, d, HOME], &[1, 3, 5, 15, 17], SIX_SHAPE, Some(&slot));
        assert_eq!((f.six.pair, f.six.route[0].ticks, f.draws.colour_markers), (1, 10, 6));
        assert_eq!((f.samples, f.invalid, f.ticks), (7, 1, [14, 14, 70, 2]));
    }

    #[test]
    fn v29_six_refuses_saturated_or_inconsistent_marker_counts() {
        let slot = SixSlot::default();
        let mut sums = SixRuns::default();
        let mesh = Work::Groups { count: 2 };
        slot.note(1, &mesh, None, None);
        slot.note(2, &Work::Indirect { kind: 2, address: 0 }, None, None);
        sums.record(&slot, 2, 9);
        slot.note(0xffff, &mesh, None, None);
        sums.record(&slot, 0xffff, 9);
        sums.record(&slot, 0, 9);
        assert_eq!(sums.rejected, 3);
        assert_eq!(sums.markers, [0; 6]);
        assert_eq!(sums.route.map(|g| g.ticks), [0; 3]);
    }

    #[test]
    fn v28_colour_shapes_account_for_mips_depth_and_slot_reuse() {
        let key = colour_shape(3424, 1920, 1, 28, 4, true);
        assert_eq!(key, colour_shape(1712, 960, 0, 28, 4, true));
        assert_ne!(key, colour_shape(1712, 960, 0, 28, 4, false));
        assert_ne!(key, colour_shape(1712, 960, 0, 28, 1, true));
        assert_ne!(key, colour_shape(1712, 960, 0, 29, 4, true));
        assert_eq!(colour_shape(1712, 960, 32, 28, 4, true), 0);
        let slot = AtomicU64::new(0);
        note_shape(&slot, true, key);
        note_shape(&slot, false, key);
        assert_eq!(slot.load(Relaxed), key);
        note_shape(&slot, false, 0);
        note_shape(&slot, false, key);
        assert_eq!(slot.load(Relaxed), VARIABLE_SHAPE);
        note_shape(&slot, true, key);
        assert_eq!(slot.load(Relaxed), key);
    }

    #[test]
    fn v28_colour_costs_use_only_valid_colour_runs_and_keep_phase_totals() {
        let m = DRAW | DISPATCH | DISPATCH_TAGGED | (FOCUS_CS << 16);
        let d = DRAW | IDENTIFIED | COLOUR_RUN;
        let key = colour_shape(1712, 960, 0, 28, 4, true);
        let mut f = FocusTimes::default();
        for (n, k) in [(127, key), (128, key), (511, 0), (512, VARIABLE_SHAPE)] {
            f.record(&[m, n, d | CHANGED, HOME], &[1, 3, 5, 15, 16], k);
        }
        f.record(&[m, 17, d | DEPTH_RUN, HOME], &[1, 3, 5, 15, 16], key);
        f.record(&[m | TRANSFER, 1, d], &[1, 3, 5, 50], key);
        f.record(&[m, 1, d], &[1, 3, 5, 4], key);
        assert_eq!(f.ticks, [10, 10, 50, 5]);
        assert_eq!((f.samples, f.invalid, f.draws.colour_markers), (5, 1, 1278));
        let mut line = String::new();
        std::mem::take(&mut f).report(&mut line, 2.0);
        assert!(line.contains("v28_c1_key=1712x960_fmt28_rt4_d1 v28_c1_n=2 v28_c1_marks=255 v28_c1_total_ms=10.0000 v28_c1_peak_ms=5.0000 v28_c1_us_per_mark=39.216"));
        assert!(line.contains("v28_c2_key=unknown") && line.contains("v28_c3_key=mixed"));
        assert!(line.contains("v28_small_n=1 v28_small_marks=127 v28_small_ms=5.0000"));
        assert!(line.contains("v28_mid_n=2 v28_mid_marks=639 v28_mid_ms=10.0000"));
        assert!(line.contains("v28_large_n=1 v28_large_marks=512 v28_large_ms=5.0000"));
        assert_eq!(f.colours.used, 0);
    }

    #[test]
    fn v28_colour_overflow_keeps_known_shapes_and_counts_all_densities() {
        let mut groups = ColourCosts::default();
        let limit = groups.groups.len();
        for n in 0..=limit { groups.record(n as u64, 128, 10); }
        groups.record(0, 128, 20);
        assert_eq!((groups.used, groups.overflow.n, groups.overflow.ticks), (limit, 1, 10));
        assert_eq!((groups.groups[0].n, groups.groups[0].ticks), (2, 30));
        assert_eq!(groups.density[1].n, limit as u64 + 2);
    }

    #[test]
    fn v27_colour_markers_only_count_draws_in_colour_samples() {
        let mut draws = DrawRuns::default();
        draws.record(11, DRAW | IDENTIFIED | COLOUR_RUN, 3);
        draws.record(9, DRAW | IDENTIFIED | COLOUR_RUN | CHANGED, 8);
        draws.record(21, DRAW | IDENTIFIED | DEPTH_RUN, 5);
        draws.record(7, DRAW | IDENTIFIED | COLOUR_RUN | DEPTH_RUN, 7);
        let mut line = String::new();
        draws.report(&mut line, 1.0);
        assert!(line.contains(" v27_colour_markers=20"));
        assert_eq!(draws.target_totals[0], (2, 11));
    }

    #[test]
    fn v26_focus_separates_target_classes_and_preserves_groups() {
        let mut draws = DrawRuns::default();
        for (colour, depth, ticks) in [(true, true, 10), (false, true, 20), (false, false, 30)] {
            let mut m = [0, DISPATCH, DRAW];
            for _ in 0..2 {
                focus_draw(&mut m, Some(7), None, None);
                focus_targets(&mut m, colour, depth);
            }
            assert_eq!(m[2] & CHANGED, 0);
            draws.record(m[1], m[2], ticks);
        }
        let mut m = [0, DISPATCH, DRAW];
        focus_draw(&mut m, Some(7), None, None);
        focus_targets(&mut m, true, false);
        focus_targets(&mut m, false, true);
        draws.record(m[1], m[2], 40);
        assert_eq!(draws.used, 1);
        assert_eq!(draws.target_totals, [(1, 10), (1, 20), (2, 70)]);
    }

    #[test]
    fn v25_focus_draw_limits_groups_separates_stages_and_ranks_by_total() {
        let mut m = DRAW | DISPATCH;
        dispatch_tag(&mut m, Some(FOCUS_CS));
        let mut s = FocusTimes::default();
        let mut mesh = [m, DISPATCH, DRAW];
        focus_draw(&mut mesh, Some(0), None, None);
        for _ in 0..2 { s.record(&mesh, &[1, 2, 3, 10], 0); }
        let mut vertex = [m, DISPATCH, DRAW];
        focus_draw(&mut vertex, None, Some(0), Some(0));
        s.record(&vertex, &[1, 2, 3, 13], 0);
        for id in 1..=31 {
            let mut marks = [m, DISPATCH, DRAW];
            focus_draw(&mut marks, None, Some(id), None);
            s.record(&marks, &[1, 2, 3, 4], 0);
        }
        let mut line = String::new();
        std::mem::take(&mut s).report(&mut line, 1.0);
        assert!(line.contains("v25_draw_groups=32 v25_draw_overflow_n=1 v25_draw_overflow_ms=1.0000"));
        assert!(line.contains("v25_d1_first=ms000000000000_na v25_d1_n=2"));
        assert!(line.contains("v25_d2_first=vs000000000000_ps000000000000"));
        assert!(!line.contains("v25_d4_"));
        assert_eq!(s.draws.used, 0);
    }

    #[test]
    fn v24_focus_real_d3d12_compact_markers_share_the_overlay_and_stop_at_five() {
        let gpu = Gpu::get().expect("D3D12 test device");
        let clock = Clock::create(&gpu.device, false, true).unwrap();
        assert_eq!(clock.stride, FOCUS_STRIDE);
        let mut marks = Vec::new();
        gpu.run(|list| {
            let mut open = Open { list: list.cast().unwrap(), number: LISTS - 1, name: 0, marks: Vec::new(), crumbs: Vec::new(), behind: 0, leads: None, traces: false, touch: None, holds: Vec::new() };
            assert!(clock.begin_shared(&mut open));
            clock.compact_dispatch(&mut open, Some(FOCUS_CS));
            for _ in 0..8 {
                clock.mark(&mut open, DRAW, String::new);
                clock.compact_dispatch(&mut open, Some(FOCUS_CS));
            }
            clock.close(&mut open);
            marks = open.marks;
        });
        assert_eq!(marks.len() + 1, FOCUS_STRIDE);
        let (start, end) = clock.landed(0, LISTS - 1, &marks).unwrap();
        assert!(end >= start);
        clock.frame();
        let line = clock.line();
        assert!(line.contains("v24_lists=1 v24_samples=1 v24_invalid=0"), "{line}");
        assert!(line.contains("mixed_top1_first_cs48=291b38ea9ce1"));
        assert!(line.contains("v24_tail_avg_ms="));
        assert!(gpu.complaints().is_empty());
    }

    #[test]
    fn r19_first_dispatch_tag_preserves_list_class_and_never_blends_identifiers() {
        let mut marker = DRAW | DISPATCH;
        dispatch_tag(&mut marker, None);
        assert_eq!(marker, DRAW | DISPATCH);
        dispatch_tag(&mut marker, Some(0x1234_5678_9abc_def0));
        dispatch_tag(&mut marker, Some(!0));
        assert_eq!(marker >> 16, 0x5678_9abc_def0);
        assert_eq!(gfx_group(marker), gfx_group(DRAW | DISPATCH));
        assert_eq!(gfx_group(marker | TRACES), gfx_group(TRACES));
        let mut zero = DISPATCH;
        dispatch_tag(&mut zero, Some(0));
        dispatch_tag(&mut zero, Some(42));
        assert_eq!(zero >> 16, 0);
    }

    #[test]
    fn r19_compact_dispatch_keeps_two_timestamps_and_clears_peak_on_report() {
        let gpu = Gpu::get().expect("D3D12 test device");
        let clock = Clock::new(&gpu.device, false).unwrap();
        let mut marks = Vec::new();
        gpu.run(|list| {
            let mut open = Open { list: list.cast().unwrap(), number: 0, name: 0, marks: Vec::new(), crumbs: Vec::new(), behind: 0, leads: None, traces: false, touch: None, holds: Vec::new() };
            clock.mark(&mut open, DRAW, String::new);
            clock.compact_dispatch(&mut open, Some(0xabcd_1234_1234_5678));
            clock.compact_dispatch(&mut open, Some(9));
            clock.close(&mut open);
            marks = open.marks;
        });
        assert_eq!(marks.len(), 1);
        assert!(clock.landed(0, 0, &marks).is_some());
        clock.frame();
        let line = clock.line();
        assert!(line.contains("mixed_first_cs48=123412345678") && line.contains("gfx_list_draw_dispatch_n=1"));
        assert!(line.contains("mixed_top1_first_cs48=123412345678"));
        let reset = clock.line();
        assert!(!reset.contains("mixed_peak_ms=") && !reset.contains("mixed_groups="));
        assert!(gpu.complaints().is_empty());
    }

    #[test]
    fn r18_whole_graphics_lists_have_one_group_regardless_of_marker_order() {
        let group = |kinds: &[u64], traces: bool| {
            let first = if traces { TRACES } else { 0 };
            let mask = kinds.iter().fold(first, |m, &k| m | compact_bit(k));
            GFX_GROUPS[gfx_group(mask)]
        };
        assert_eq!(group(&[0, HOME], false), "other");
        assert_eq!(group(&[COPIES, CLEARS, ROWS], false), "transfer");
        assert_eq!(group(&[0, CLEARS, DRAW, DRAW, HOME], false), "draw");
        assert_eq!(group(&[DISPATCH, ROWS], false), "dispatch");
        assert_eq!(group(&[DISPATCH, DRAW], false), "draw_dispatch");
        assert_eq!(group(&[DRAW, ROWS, DISPATCH, HOME], false), "draw_dispatch");
        for kind in [UNPACKING, TOPS, STRUCTURES] {
            assert_eq!(group(&[kind, COPIES], true), "dxr_structure");
            assert_eq!(group(&[DRAW, kind, DISPATCH], false), "dxr_structure_mix");
        }
        assert_eq!(group(&[DISPATCH, HOME], true), "dxr_dependency");
        assert_eq!(group(&[0, ASIDE, HOME], false), "aside");
    }

    #[test]
    fn r18_compact_lists_share_endpoints_and_only_graphics_enters_the_report() {
        let gpu = Gpu::get().expect("D3D12 test device");
        let clock = Clock::new(&gpu.device, false).unwrap();
        let mut ticks = 0;
        for (number, which) in [(0, 0), (1, 1)] {
            let mut marks = Vec::new();
            gpu.run(|list| {
                let mut open = Open { list: list.cast().unwrap(), number, name: 0, marks: Vec::new(), crumbs: Vec::new(), behind: 0, leads: None, traces: true, touch: None, holds: Vec::new() };
                assert!(clock.begin_shared(&mut open));
                for kind in [DISPATCH, DISPATCH, HOME] {
                    clock.mark(&mut open, kind, || unreachable!("no compact names"));
                }
                clock.close(&mut open);
                marks = open.marks;
            });
            assert_eq!(marks, [DISPATCH | TRACES]);
            let (start, end) = clock.landed(which, number, &marks).unwrap();
            if which == 0 { ticks = end.saturating_sub(start); }
        }
        assert_eq!(clock.landed(0, LISTS, &[DRAW]), None);
        assert!(lock(&clock.names).is_empty());
        let groups = lock(&clock.sums).gfx_lists;
        assert_eq!(groups[gfx_group(DISPATCH | TRACES)], (ticks, 1));
        assert_eq!(groups.iter().map(|g| g.1).sum::<u64>(), 1);
        clock.frame();
        clock.frame();
        let line = clock.line();
        assert!(line.contains(&format!("gfx_list_dxr_dependency_ms={:.3} gfx_list_dxr_dependency_n=1", ticks as f64 / clock.rate / 2.0)), "{line}");
        assert!(clock.line().contains("gfx_list_dxr_dependency_n=0"));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn private_queue_clock_times_the_last_slot_without_collecting_names() {
        let gpu = Gpu::get().expect("D3D12 test device");
        let clock = Clock::create(&gpu.device, false, false).unwrap();
        assert_eq!(clock.stride, 2);
        let number = LISTS - 1;
        let make = || super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 4096, D3D12_RESOURCE_FLAG_NONE);
        let (from, to) = (make(), make());
        let mut marks = Vec::new();
        gpu.run(|list| {
            let mut open = Open { list: list.cast().unwrap(), number, name: 0, marks: Vec::new(), crumbs: Vec::new(), behind: 0, leads: None, traces: false, touch: None, holds: Vec::new() };
            for i in 0..1024 {
                clock.mark(&mut open, i, || unreachable!("no names on this clock"));
            }
            // SAFETY: two distinct buffers of this size, used only here.
            unsafe { open.list.CopyBufferRegion(&to, 0, &from, 0, 4096) };
            clock.close(&mut open);
            marks = open.marks;
        });
        assert_eq!(marks, [DRAW | DISPATCH | STRUCTURE_WORK | ASIDE | TRANSFER]);
        assert!(clock.landed(0, number, &marks).is_some());
        clock.frame();
        assert_eq!(lock(&clock.sums).spans.len(), 1);
        assert!(lock(&clock.sums).kinds.is_empty());
        let line = clock.line();
        assert!(line.contains("over 1 frames") && line.contains("graphics queue worked") && line.contains("compute queue worked"), "{line}");
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }

    /// Lists with work of two kinds: each has its time, the queue's is no more than from the first list's beginning to the last one's end, and a report
    /// begins anew.
    #[test]
    fn a_list_says_how_long_the_card_took_for_each_kind_of_work() {
        let Some(gpu) = Gpu::get() else { return };
        let clock = Clock::new(&gpu.device, true).expect("a clock");
        let bytes = 32 << 20;
        let made = |n: u8| super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes, [D3D12_RESOURCE_FLAG_NONE; 2][usize::from(n)]);
        let (from, to) = (made(0), made(1));
        for number in [3usize, 7] {
            let mut marks = Vec::new();
            gpu.run(|list| {
                let mut open = Open { list: list.cast().unwrap(), number, name: 0, marks: Vec::new(), crumbs: Vec::new(), behind: 0, leads: None, traces: false, touch: None, holds: Vec::new() };
                clock.mark(&mut open, 11, || "a large copy".into());
                // SAFETY: buffers of this size; nobody else uses them.
                unsafe { open.list.CopyBufferRegion(&to, 0, &from, 0, bytes) };
                clock.mark(&mut open, 11, || unreachable!("it is the same kind"));
                clock.mark(&mut open, 12, || "a small one".into());
                // SAFETY: as above.
                unsafe { open.list.CopyBufferRegion(&to, 0, &from, 0, 256) };
                clock.close(&mut open);
                marks = open.marks;
            });
            assert_eq!(marks, [11, 12]);
            assert!(clock.landed(0, number, &marks).is_some());
        }
        assert_eq!(clock.landed(1, LISTS, &[11]), None);
        (0..2).for_each(|_| clock.frame());
        {
            let s = lock(&clock.sums);
            let (large, small, q) = (s.kinds[&(0, 11)], s.kinds[&(0, 12)], aggregate(&mut s.spans.clone()).0[0]);
            assert_eq!((large.1, small.1, q.lists, s.without), (2, 2, 2, 1));
            assert!(large.0 > small.0, "{large:?} {small:?}");
            assert!(q.busy >= large.0 && q.busy <= q.last - q.first, "{} of {}", q.busy, q.last - q.first);
        }
        let line = clock.line();
        assert!(line.contains("over 2 frames") && line.contains("a large copy") && line.contains("a small one"), "{line}");
        assert!(!line.contains("gfx_list_"));
        assert!(clock.line().contains("over 0 frames") && lock(&clock.sums).kinds.is_empty());
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}
