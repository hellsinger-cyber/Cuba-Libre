//! How much of a frame the card works, for whoever shows what limits the frames (F2, F9, the menu).
//!
//! NVIDIA's driver would say how busy the card was in the last moments. But a pause in those moments (a picture is taken, something is loaded) makes that
//! far too little: 33 % was said between frames of 25 ms with 24 ms of work in each. And the question goes into the driver's kernel part, whose lock the
//! window's present needs as well. So, as in the classic version, the clock is our own: while somebody asks, each of our lists takes the card's time where
//! it begins and where it ends, on every queue that draws or computes, those of generated pictures too; the time in which any of them ran, for each
//! frame, is held against how long frames usually take ([`super::frames::usual`]): one long pause changes neither. While nobody asks, no list has a
//! clock. ([`super::clock`] tells the kinds of work apart, and is for looking into it.)
//!
//! What other programs draw is not in it. `LARP_CARD_BUSY=driver`: the driver is asked too, once a second, whether anybody sees the figure or not.
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::*};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use super::recorder::Open;
use crate::d3d::err;

/// CPU wall time inside the actual calls. They may overlap GPU work; none
/// measures hardware inactivity. Aggregate only at the normal log interval.
#[derive(Default)]
pub(super) struct Sample(Mutex<(u64, u64)>);

impl Sample {
    const fn new() -> Self { Self(Mutex::new((0, 0))) }

    pub(super) fn add(&self, elapsed: Duration) {
        let mut totals = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        totals.0 += 1;
        totals.1 += elapsed.as_micros() as u64;
    }

    fn take(&self) -> (u64, f64) {
        let (count, us) = std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
        (count, us as f64 / count.max(1) as f64 / 1000.0)
    }
}

pub(super) static PRESENT: Sample = Sample::new();
pub(super) static XELL: Sample = Sample::new();
pub(super) static ALLOCATOR: Sample = Sample::new();

// Measure one XeSS input frame in eleven. Both fence reads are non-blocking
// observations of the SAME window-list signal, not of XeSS's private GPU work.
#[derive(Default)]
pub(super) struct XessSample {
    pub tag: Duration,
    pub before: Duration,
    pub window: Duration,
    pub after: Duration,
    pub start: u64,
    pub end: u64,
}

pub(super) fn sample_xess(frame: u64) -> Option<XessSample> {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    (frame % 11 == 0 && *ENABLED.get_or_init(||
        !std::env::var("TEQUILA_R14_PRESENT").is_ok_and(|v| v.trim() == "0")
    )).then(XessSample::default)
}

#[derive(Default)]
struct XessBatch {
    counts: [u32; 4],
    times: [Duration; 4],
    longest: Duration,
}

static XESS: Mutex<XessBatch> = Mutex::new(XessBatch {
    counts: [0; 4], times: [Duration::ZERO; 4], longest: Duration::ZERO,
});

impl XessSample {
    pub(super) fn record(self, target: u64) -> &'static str {
        XESS.lock().unwrap_or_else(PoisonError::into_inner).add(self, target)
    }
}

impl XessBatch {
    fn add(&mut self, s: XessSample, target: u64) -> &'static str {
        // Device removal (UINT64_MAX) and impossible order are not completions.
        let group = if target == 0 || s.start > s.end || s.end == u64::MAX { 3 }
            else if s.start >= target { 0 }
            else if s.end >= target { 1 }
            else { 2 };
        self.counts[group] += 1;
        for (sum, time) in self.times.iter_mut().zip([s.tag, s.before, s.window, s.after]) {
            *sum += time;
        }
        self.longest = self.longest.max(s.window);
        // Same sampled window-list fence. Never issue an extra query for a hitch.
        ["ready", "crossed", "pending", "invalid"][group]
    }

    fn line(&self) -> String {
        let n = self.counts.iter().sum::<u32>();
        if n == 0 { return String::new() }
        let [ready, crossed, pending, invalid] = self.counts;
        let [tag, pre, window, post] = self.times.map(|d| d.as_secs_f64() * 1000.0 / f64::from(n));
        let peak = self.longest.as_secs_f64() * 1000.0;
        // xe_window_ms includes Present (also logged for ALL frames above);
        // SDK pre/post exclude both this interval and the next frame's XeLL.
        format!(" xe_n={n} xe_tag_ms={tag:.3} xe_pre_ms={pre:.3} xe_window_ms={window:.3} xe_window_max_ms={peak:.3} xe_post_ms={post:.3} xe_fence_ready={ready} xe_fence_crossed={crossed} xe_fence_pending={pending} xe_fence_invalid={invalid}")
    }
}

// Host call durations only. Reflex sleep may overlap rendering and is also
// included in the existing tick report. Never add these to GPU durations.
#[derive(Clone, Copy)]
pub(super) enum SlCall { Sleep, Marker, Constants, Tag, State }

static SL: [Sample; 5] = [const { Sample::new() }; 5];

pub(super) fn sl_timing() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| super::dlss_inputs::says("TEQUILA_R15_TIMING"))
}

#[inline]
pub(super) fn sl_measure<T>(phase: SlCall, call: impl FnOnce() -> T) -> T {
    if !sl_timing() { return call() }
    let at = Instant::now();
    let result = call();
    SL[phase as usize].add(at.elapsed());
    result
}

fn sl_line(calls: &[Sample; 5]) -> String {
    use std::fmt::Write;
    let mut line = String::new();
    for (name, sample) in ["sleep", "marker", "constants", "tag", "state"].into_iter().zip(calls) {
        let (n, ms) = sample.take();
        if n > 0 { let _ = write!(line, " sl_{name}_n={n} sl_{name}_ms={ms:.3}"); }
    }
    line
}

pub(super) fn timing_line() -> Option<String> {
    let (p, pm) = PRESENT.take();
    let (x, xm) = XELL.take();
    let (a, am) = ALLOCATOR.take();
    let shared = shared_pairs();
    let xe = std::mem::take(&mut *XESS.lock().unwrap_or_else(PoisonError::into_inner)).line();
    let sl = sl_line(&SL);
    (p + x + a + shared > 0 || !xe.is_empty() || !sl.is_empty()).then(|| format!(
        "Private R21 CPU timings: present_n={p} present_ms={pm:.3} xell_n={x} xell_ms={xm:.3} allocator_wait_n={a} allocator_wait_ms={am:.3} shared_queries={shared}{xe}{sl}"
    ))
}

/// Lists that have a clock, by their number: the engine's, then the window's.
const LISTS: usize = 2048;
const WINDOWS: usize = 64;
const ALL: usize = LISTS + WINDOWS;
/// So long after the last question there still is one (it comes about twice a second).
const ASKED: Duration = Duration::from_secs(3);
/// An answer is about so many frames at least: the lists of the last ones are not through yet when they are counted.
const FRAMES: u32 = 30;
/// So long after the last work known all before it is known, in milliseconds. (Lists of several queues run beside each other, and the window's are heard
/// of when they are used again.)
const KNOWN: f64 = 250.0;

/// Where a list is with its clock.
const NONE: u8 = 0;
const BEGUN: u8 = 1;
const ENDED: u8 = 2;
const SHARED: u8 = 3;
static SHARED_PAIRS: AtomicU64 = AtomicU64::new(0);

pub(super) fn shared_pairs() -> u64 {
    SHARED_PAIRS.swap(0, Relaxed)
}

struct Work {
    heap: ID3D12QueryHeap,
    answers: ID3D12Resource,
    /// The answers, for the processor.
    seen: usize,
    lists: [AtomicU8; ALL],
    sums: Mutex<Sums>,
    /// Queues that only compute have the same clock.
    one_clock: bool,
}

// SAFETY: D3D12 objects are free-threaded; a list's places are its own.
unsafe impl Send for Work {}
// SAFETY: as above.
unsafe impl Sync for Work {}

/// Of the frames since the last answer.
#[derive(Default)]
struct Sums {
    /// Ticks of a millisecond.
    rate: f64,
    frames: u32,
    busy: u64,
    /// From when to when lists ran that are not counted yet, the first to begin first; and when the last of all was through.
    ran: BinaryHeap<Reverse<(u64, u64)>>,
    newest: u64,
    /// Up to where the card's work is counted (nought: none is yet).
    last: u64,
    answer: Option<f32>,
}

impl Sums {
    /// The card worked from one tick to the other. (Told in any order; what overlaps counts once.)
    fn worked(&mut self, from: u64, to: u64) {
        if from < to {
            self.ran.push(Reverse((from, to)));
            self.newest = self.newest.max(to);
        }
    }

    /// A frame is over.
    fn frame(&mut self) {
        let known = self.newest.saturating_sub((KNOWN * self.rate) as u64);
        while let Some(&Reverse((from, to))) = self.ran.peek().filter(|ran| ran.0.1 <= known) {
            self.ran.pop();
            self.busy += to.saturating_sub(from.max(self.last));
            self.last = self.last.max(to);
        }
        self.frames += u32::from(self.last > 0);
    }

    /// How much of a frame the card works, in percent, if one usually takes `usual`.
    fn share(&mut self, usual: Duration) -> Option<f32> {
        if self.frames >= FRAMES && self.rate > 0.0 && !usual.is_zero() {
            let each = self.busy as f64 / self.rate / f64::from(self.frames);
            self.answer = Some((each / (usual.as_secs_f64() * 1000.0) * 100.0).min(100.0) as f32);
            (self.frames, self.busy) = (0, 0);
        }
        self.answer
    }

    fn forget(&mut self) {
        *self = Sums { rate: self.rate, ..Sums::default() };
    }
}

impl Work {
    fn new(device: &ID3D12Device) -> Result<Work, String> {
        let count = (2 * ALL) as u32;
        let of = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: count, NodeMask: 0 };
        let there = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let desc = super::space::buffer_desc(u64::from(count) * 8, D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: plain creations; the descriptions live for the calls. The buffer stays mapped as long as it lives.
        unsafe {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).map_err(err("a queue to ask"))?;
            let rate = queue.GetTimestampFrequency().map_err(err("the card's clock"))? as f64 / 1000.0;
            let one_clock = one_clock(device, &queue, rate).unwrap_or(false);
            let (mut heap, mut answers): (Option<ID3D12QueryHeap>, Option<ID3D12Resource>) = (None, None);
            device.CreateQueryHeap(&of, &mut heap).map_err(err("timestamps"))?;
            device
                .CreateCommittedResource(&there, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut answers)
                .map_err(err("room for timestamps"))?;
            let (heap, answers) = (heap.ok_or("no timestamps")?, answers.ok_or("no room for timestamps")?);
            let mut seen = std::ptr::null_mut();
            answers.Map(0, None, Some(&mut seen)).map_err(err("timestamps for the processor"))?;
            Ok(Work { heap, answers, seen: seen as usize, lists: [const { AtomicU8::new(NONE) }; ALL], sums: Mutex::new(Sums { rate, ..Sums::default() }), one_clock })
        }
    }

    fn sums(&self) -> MutexGuard<'_, Sums> {
        self.sums.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn begins(&self, list: &ID3D12GraphicsCommandList7, number: usize, asked: bool) {
        let Some(is) = self.lists.get(number) else { return };
        is.store(if asked { BEGUN } else { NONE }, Relaxed);
        if asked {
            // SAFETY: a list that is open; a place of its own in the heap.
            unsafe { list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * number as u32) };
        }
    }

    fn ends(&self, list: &ID3D12GraphicsCommandList7, number: usize) {
        let Some(is) = self.lists.get(number).filter(|is| is.load(Relaxed) == BEGUN) else { return };
        let first = 2 * number as u32;
        // SAFETY: as above; the answers have a place for each.
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first + 1);
            list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first, 2, &self.answers, u64::from(first) * 8);
        }
        is.store(ENDED, Release);
    }

    fn begin_engine(&self, open: &mut Open, active: bool, clock: Option<&super::clock::Clock>) {
        if active && open.number < LISTS && clock.is_some_and(|c| c.begin_shared(open)) {
            // The compact clock owns the heap and resolve. ends() must not resolve
            // this slot in the independent heap, even if the overlay closes now.
            self.lists[open.number].store(SHARED, Release);
        } else {
            self.begins(&open.list, open.number, active);
        }
    }

    fn landed(&self, number: usize) {
        // Only window_begins retires these lists. Even slots are direct
        // lists. Never mix a compute timestamp into the graphics comparison.
        self.retire(number, None, number >= LISTS && number % 2 == 0);
    }

    fn finished(&self, number: usize, span: Option<(u64, u64)>) {
        self.retire(number, span, false);
    }

    fn retire(&self, number: usize, span: Option<(u64, u64)>, window: bool) {
        let Some(slot) = self.lists.get(number) else { return };
        let state = slot.swap(NONE, AcqRel);
        if state == SHARED {
            if let Some((from, to)) = span {
                self.sums().worked(from, to);
                SHARED_PAIRS.fetch_add(1, Relaxed);
            }
        } else if state == ENDED {
            // SAFETY: the answers of this list, which the card has written: the list is through, and is not used again before this call is.
            let [from, to] = unsafe { ((self.seen + 16 * number) as *const [u64; 2]).read_volatile() };
            self.sums().worked(from, to);
            // Reuse a pair already resolved by the window, after its fence.
            // No new query, readback or wait. Do not hold the work mutex here.
            if window && to > from && sl_timing() && let Some(clock) = super::clock::running() {
                clock.window_span([from, to]);
            }
        }
    }
}

/// Whether a queue that only computes tells the same time as `queue`, whose clock has `rate` ticks a millisecond.
///
/// # Safety
/// A live device and a queue of it.
unsafe fn one_clock(device: &ID3D12Device, queue: &ID3D12CommandQueue, rate: f64) -> windows::core::Result<bool> {
    let mut a_second = 0;
    // SAFETY: the caller's; plain questions with places for the answers.
    unsafe {
        let other: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COMPUTE, ..Default::default() })?;
        if windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut a_second) == 0 {
            return Ok(false);
        }
        let (mut card, mut here) = ([0u64; 2], [0u64; 2]);
        for (i, queue) in [queue, &other].into_iter().enumerate() {
            queue.GetClockCalibration(&mut card[i], &mut here[i])?;
        }
        let passed = here[1].wrapping_sub(here[0]) as i64 as f64 / a_second as f64 * 1000.0;
        let told = card[1].wrapping_sub(card[0]) as i64 as f64 / rate;
        Ok(other.GetTimestampFrequency()? == queue.GetTimestampFrequency()? && (told - passed).abs() < 1.0)
    }
}

static WORK: OnceLock<Option<Work>> = OnceLock::new();
/// Milliseconds of [`time`] until which there is a question.
static UNTIL: AtomicU64 = AtomicU64::new(0);

fn time() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn asked() -> bool {
    let until = UNTIL.load(Relaxed);
    until > 0 && time() < until
}

fn there() -> Option<&'static Work> {
    WORK.get()?.as_ref()
}

/// Only lists for which the recorder also calls Clock::close can share.
#[inline]
pub(super) fn engine_begins(open: &mut Open) {
    if let Some(work) = there() {
        static SHARE: OnceLock<bool> = OnceLock::new();
        let clock = if *SHARE.get_or_init(|| super::dlss_inputs::says("TEQUILA_R9_SHARE_CLOCK")) { super::clock::running() } else { None };
        work.begin_engine(open, asked(), clock);
    }
}

/// A list was opened.
#[inline]
pub(super) fn begins(open: &Open) {
    if let Some(work) = there() {
        work.begins(&open.list, open.number, asked());
    }
}

/// It is closed next.
#[inline]
pub(super) fn ends(open: &Open) {
    if let Some(work) = there() {
        work.ends(&open.list, open.number);
    }
}

/// The card is through with list `number`, which draws (0) or only computes.
#[inline]
pub(super) fn landed(kind: usize, number: usize, span: Option<(u64, u64)>) {
    if let Some(work) = there().filter(|work| kind == 0 || work.one_clock) {
        work.finished(number, span);
    }
}

/// The window's list `number`, which was just begun: the card is through with it as it was before. `computes`: it does nothing else.
pub(super) fn window_begins(list: &ID3D12GraphicsCommandList7, number: usize, computes: bool) {
    if let Some(work) = there().filter(|work| number < WINDOWS && (!computes || work.one_clock)) {
        work.landed(LISTS + number);
        work.begins(list, LISTS + number, asked());
    }
}

/// It is closed next.
pub(super) fn window_ends(list: &ID3D12GraphicsCommandList7, number: usize) {
    if let Some(work) = there().filter(|_| number < WINDOWS) {
        work.ends(list, LISTS + number);
    }
}

pub(super) fn frame() {
    if let Some(work) = there() {
        let mut sums = work.sums();
        if asked() { sums.frame() } else { sums.forget() }
    }
}

/// How much of a frame the card works, in percent. Nothing in the first second somebody asks.
pub(super) fn share() -> Option<f32> {
    let device = &super::card::get()?.device;
    UNTIL.store(time() + ASKED.as_millis() as u64, Relaxed);
    let work = WORK.get_or_init(|| Work::new(device).inspect_err(|why| tracing::warn!("PC renderer: the card's work is not timed: {why}")).ok()).as_ref()?;
    work.sums().share(super::frames::usual())
}

/// Whether NVIDIA's driver is asked as well, all the time.
pub(super) fn by_driver() -> bool {
    static DRIVER: OnceLock<bool> = OnceLock::new();
    *DRIVER.get_or_init(|| std::env::var("LARP_CARD_BUSY").is_ok_and(|v| v.trim() == "driver"))
}

/// Whether there can be no clock of our own on this card. (Nobody knows before the first question.)
pub(super) fn has_none() -> bool {
    WORK.get().is_some_and(Option::is_none)
}

/// How busy the card is, by the driver's word and by our own: a pause makes the driver's too little, and what other programs draw ours.
pub(super) fn busier(driver: Option<f32>, own: Option<f32>) -> Option<f32> {
    driver.into_iter().chain(own).reduce(f32::max)
}

#[cfg(test)]
mod tests {
    use super::super::testgpu::{Gpu, committed};

    #[test]
    fn r15_sl_cpu_means_are_separate_and_reset() {
        let sample = [const { Sample::new() }; 5];
        sample[SlCall::Tag as usize].add(Duration::from_micros(420));
        sample[SlCall::Tag as usize].add(Duration::from_micros(280));
        sample[SlCall::Sleep as usize].add(Duration::from_millis(32));
        assert_eq!(sl_line(&sample), " sl_sleep_n=1 sl_sleep_ms=32.000 sl_tag_n=2 sl_tag_ms=0.350");
        assert_eq!(sl_line(&sample), "");
    }

    #[test]
    fn v38_fence_context_reuses_the_original_sample() {
        let mut batch = XessBatch::default();
        for (start, end, target, label) in [
            (7, 8, 7, "ready"), (6, 7, 7, "crossed"), (1, 5, 7, "pending"),
            (3, 5, 0, "invalid"), (4, 3, 7, "invalid"), (7, u64::MAX, 7, "invalid"),
        ] {
            assert_eq!(batch.add(XessSample { start, end, ..Default::default() }, target), label);
        }
        assert_eq!(batch.counts, [1, 1, 1, 3]);
    }

    #[test]
    fn r14_xess_fence_groups_and_disjoint_stages() {
        let mut batch = XessBatch::default();
        assert!(batch.line().is_empty());
        for (start, end) in [(7, 8), (6, 7), (0, 6), (7, u64::MAX), (8, 7)] {
            batch.add(XessSample {
                start, end, tag: Duration::from_micros(450), before: Duration::from_millis(1),
                window: Duration::from_millis(start), after: Duration::from_millis(2),
            }, 7);
        }
        assert_eq!(batch.counts, [1, 1, 1, 2]);
        assert!(batch.line().contains("xe_n=5 xe_tag_ms=0.450 xe_pre_ms=1.000 xe_window_ms=5.600 xe_window_max_ms=8.000 xe_post_ms=2.000"));
        assert!(!std::mem::take(&mut batch).line().is_empty());
        assert!(batch.line().is_empty());
    }
    use super::*;
    use windows::core::Interface;

    /// Frames of 25 ms with 24 ms of work in each, and a pause of 700 ms: the driver's count said 33 % there.
    #[test]
    fn r9_call_means_are_per_interval_and_do_not_mix_sources() {
        let sample = Sample::new();
        sample.add(Duration::from_micros(1500));
        sample.add(Duration::from_micros(2500));
        assert_eq!(sample.take(), (2, 2.0));
        assert_eq!(sample.take(), (0, 0.0));
    }

    #[test]
    fn a_pause_does_not_make_the_card_idle() {
        let mut sums = Sums { rate: 1000.0, ..Sums::default() };
        let usual = Duration::from_micros(25_200);
        let mut now = 1_000_000;
        for frame in 0..FRAMES {
            assert_eq!(sums.share(usual), None);
            // (Two lists, the second begun before the first is over.)
            sums.worked(now, now + 14_000);
            sums.worked(now + 12_000, now + 24_000);
            sums.frame();
            now += if frame == 12 { 700_000 } else { 25_200 };
        }
        // (The first of them were over before any work was known to be all there was.)
        assert_eq!(sums.share(usual), None);
        for _ in 0..FRAMES {
            sums.worked(now, now + 24_000);
            sums.frame();
            now += 25_200;
        }
        let own = sums.share(usual);
        assert!(own.is_some_and(|own| (95.0..96.0).contains(&own)), "{own:?}");
        assert_eq!(busier(Some(33.0), own), own);
        // Until there are enough frames again it stays; a card with little to do says so.
        assert_eq!(sums.share(usual), own);
        for _ in 0..2 {
            sums.share(usual);
            for _ in 0..FRAMES {
                sums.worked(now, now + 6_300);
                sums.frame();
                now += 25_200;
            }
        }
        assert_eq!(sums.share(usual).map(f32::round), Some(25.0));
        assert_eq!((busier(Some(98.0), Some(25.0)), busier(None, Some(25.0)), busier(Some(40.0), None), busier(None, None)), (Some(98.0), Some(25.0), Some(40.0), None));
        sums.forget();
        assert_eq!((sums.share(usual), sums.rate), (None, 1000.0));
    }

    /// Queues beside each other: what runs at the same time counts once, in whatever order it is heard of.
    #[test]
    fn queues_beside_each_other_count_once() {
        let usual = Duration::from_millis(25);
        let share = |late: bool| {
            let mut sums = Sums { rate: 1000.0, ..Sums::default() };
            let mut now = 1_000_000;
            let mut kept = Vec::new();
            for _ in 0..3 * FRAMES {
                sums.worked(now, now + 10_000);
                // (A generated picture: half of it beside the engine's work. Told two frames later, if at all late.)
                kept.push((now + 5_000, now + 15_000));
                if !late || kept.len() > 2 {
                    let (from, to) = kept.remove(0);
                    sums.worked(from, to);
                }
                sums.frame();
                now += 25_000;
            }
            sums.share(usual).unwrap()
        };
        assert!([share(false), share(true)].iter().all(|s| (s - 60.0).abs() < 1.5), "{} {}", share(false), share(true));
    }

    #[test]
    fn r9_overlay_shares_only_the_compact_clock_and_consumes_each_result_once() {
        let gpu = Gpu::get().expect("Private R21 requires D3D12 for this test");
        let work = Work::new(&gpu.device).unwrap();
        let compact = super::super::clock::Clock::new(&gpu.device, false).unwrap();
        let detailed = super::super::clock::Clock::new(&gpu.device, true).unwrap();
        let bytes = 8 << 20;
        let [from, to] = [(); 2].map(|()| committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_FLAG_NONE));
        let number = LISTS - 1;
        for (clock, active, expected) in [(Some(&compact), true, SHARED), (Some(&compact), false, NONE),
            (Some(&detailed), true, ENDED), (None, true, ENDED), (Some(&compact), true, SHARED)] {
            let mut marks = Vec::new();
            gpu.run(|list| {
                let mut open = Open { list: list.cast().unwrap(), number, name: 0, marks: Vec::new(), crumbs: Vec::new(), behind: 0, leads: None, traces: false, touch: None, holds: Vec::new() };
                work.begin_engine(&mut open, active, clock);
                if let Some(c) = clock { c.mark(&mut open, 7, String::new); }
                // SAFETY: two independent buffers of this size, used only in this test.
                unsafe { open.list.CopyBufferRegion(&to, 0, &from, 0, bytes) };
                if let Some(c) = clock { c.close(&mut open); }
                work.ends(&open.list, number);
                assert_eq!(work.lists[number].load(Acquire), expected);
                marks = open.marks;
            });
            let span = clock.and_then(|c| c.landed(0, number, &marks));
            work.finished(number, span);
            work.finished(number, span);
            let mut sums = work.sums();
            assert_eq!(sums.ran.len(), usize::from(active));
            if expected == SHARED { assert_eq!(sums.ran.pop().map(|r| r.0), span); }
            sums.forget();
        }
        let errors = gpu.complaints();
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn a_list_is_timed_from_its_beginning_to_its_end() {
        let Some(gpu) = Gpu::get() else { return };
        let work = Work::new(&gpu.device).expect("timestamps");
        let bytes = 32 << 20;
        let [from, to] = [(); 2].map(|()| committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_FLAG_NONE));
        let run = |number, asked| {
            gpu.run(|list| {
                let list: ID3D12GraphicsCommandList7 = list.cast().unwrap();
                work.begins(&list, number, asked);
                // SAFETY: buffers of this size; nobody else uses them.
                unsafe { list.CopyBufferRegion(&to, 0, &from, 0, bytes) };
                work.ends(&list, number);
            });
            work.landed(number);
            work.sums().ran.iter().map(|ran| ran.0.1 - ran.0.0).sum::<u64>()
        };
        assert_eq!((run(5, false), run(ALL, true)), (0, 0));
        let one = run(5, true);
        assert!(one > 0 && run(9, true) > one && run(LISTS, true) > one);
        // (It lands once.)
        let before = work.sums().ran.len();
        work.landed(9);
        assert_eq!((work.sums().ran.len(), before), (3, 3));
        // (Queues that compute tell the same time on every card seen so far; where they do not, their lists are left out.)
        eprintln!("one clock: {}", work.one_clock);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}
