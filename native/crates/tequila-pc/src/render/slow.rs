//! What held a long frame up (`docs/PC_RENDER.md`, "Long frames").
//!
//! A player feels the few long frames, not the many usual ones. Whatever of ours may hold one up notes how long it did, each kind in a sum of its own
//! ([`On`]). When the window shows a frame that took much longer than those before it, the log says how much of each kind there was since the last.
//! Together that can be more than the frame took, for many threads work on one; and what the engine itself was slow with is not in it: a long frame
//! with next to nothing noted is the engine's (or Windows').
use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What can hold a frame up.
#[derive(Clone, Copy)]
pub(crate) enum On {
    /// A draw waits for its graphics program.
    Programs,
    /// Work the engine does only once waits for a texture of the files.
    Textures,
    /// A texture of the files gets its memory on the card.
    Making,
    /// Memory is shown to the card.
    Mapping,
    /// Heaps that had not been made ahead. (Part of [`On::Mapping`].)
    Heaps,
    /// The engine's buffers are followed.
    Buffers,
    /// A context gets a page for the frame's data.
    Pages,
    /// Lists go to the card.
    Lists,
    /// A thread of the engine's sleeps until the card is so far.
    Card,
    /// The picture goes to the window.
    Screen,
    /// The engine gets memory from Windows, or gives it back.
    Memory,
    /// The driver takes its time with a draw or a dispatch (known only while its calls are timed).
    Driver,
    /// The driver compiles a pipeline that is not on disk. (A draw that waits for it is in [`On::Programs`] too.)
    Compiled,
    /// A pipeline from disk whose thread stood still most of the time: at the lock of Windows' file ([`super::driver`]).
    Stood,
    /// The renderer's many lines for the log are put together.
    Report,
    /// A texture of the engine's own (what it draws into, mostly) is made when it is first used.
    Targets,
    /// The engine's next picture waits until the thread that shows generated ones has let go of the window.
    Window,
}

/// How many kinds there are.
pub(crate) const KINDS: usize = 17;

const NAMES: [&str; KINDS] = [
    "waiting for graphics programs",
    "waiting for textures",
    "making textures",
    "mapping memory",
    "making memory for that",
    "buffers",
    "pages",
    "handing lists over",
    "asleep until the card was so far",
    "handing the picture over",
    "memory from Windows",
    "long calls of the driver",
    "compiling programs",
    "programs from disk that stood still",
    "lines for the log",
    "making the engine's textures",
    "waiting for the window",
];
/// How many of the longest are told of at a time.
const TOLD: usize = 4;
/// Less than this of anything is not worth a word.
const LITTLE: Duration = Duration::from_micros(300);

/// How long (nanoseconds), and how often, of each kind since the start.
static SPENT: [[AtomicU64; 2]; NAMES.len()] = [const { [const { AtomicU64::new(0) }; 2] }; NAMES.len()];

/// The longest of each kind (nanoseconds) since the last frame.
static LONGEST: [AtomicU64; NAMES.len()] = [const { AtomicU64::new(0) }; NAMES.len()];
/// Since when and until when those of each kind lasted that took [`HELD`] or more, since the last frame: several one after the other hold a frame up
/// together, several side by side do not.
static WHEN: [Mutex<Vec<(Instant, Instant)>>; NAMES.len()] = [const { Mutex::new(Vec::new()) }; NAMES.len()];
/// So many of a kind are remembered in a frame.
const REMEMBERED: usize = 256;
/// A frame of the world that takes longer than this has a line of its own.
const FELT: Duration = Duration::from_millis(50);

/// A frame may have been held up for so long.
pub(crate) fn spent(on: On, time: Duration) {
    LONGEST[on as usize].fetch_max(time.as_nanos() as u64, Relaxed);
    let [all, times] = &SPENT[on as usize];
    all.fetch_add(time.as_nanos() as u64, Relaxed);
    times.fetch_add(1, Relaxed);
    if time >= HELD {
        let now = Instant::now();
        let mut when = WHEN[on as usize].lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(began) = now.checked_sub(time).filter(|_| when.len() < REMEMBERED) {
            when.push((began, now));
        }
    }
}

/// For how long at least one of these lasted.
fn covered(when: &mut [(Instant, Instant)]) -> Duration {
    when.sort_unstable();
    let (mut all, mut until) = (Duration::ZERO, None::<Instant>);
    for &mut (from, to) in when {
        let from = until.map_or(from, |u| u.max(from));
        all += to.saturating_duration_since(from);
        until = Some(until.map_or(to, |u| u.max(to)));
    }
    all
}

/// How long since the start, of each kind (nanoseconds, all threads together).
pub(super) fn sums() -> [u64; KINDS] {
    SPENT.each_ref().map(|[all, _]| all.load(Relaxed))
}

/// Whether the calls into the driver are timed.
static TIMED: AtomicBool = AtomicBool::new(false);
/// A call of the driver's that takes this long is one to tell of. (Usually it is a microsecond.)
const HELD: Duration = Duration::from_millis(1);
/// So many are told of one by one.
const MOST: u64 = 500;

/// From now on the calls into the driver are timed.
pub(super) fn time_calls() {
    TIMED.store(true, Relaxed);
}

/// A call into the driver begins: when, if anybody wants to know.
#[inline]
pub(super) fn begins() -> Option<Instant> {
    TIMED.load(Relaxed).then(Instant::now)
}

/// It is over. `says`: what it was, if it took long.
#[inline]
pub(super) fn is_over(began: Option<Instant>, says: impl FnOnce() -> String) {
    let Some(took) = began.map(|b| b.elapsed()).filter(|&t| t >= HELD) else { return };
    spent(On::Driver, took);
    if SPENT[On::Driver as usize][1].load(Relaxed) <= MOST {
        tracing::info!("PC renderer: the driver took {:.1} ms {}", ms(took), says());
    }
}

/// Since when some thread hands lists over, or sleeps until the card is so far: a word for each of them, nought where nobody does. (Milliseconds since
/// the first one.)
static HOLDS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];

fn clock() -> u64 {
    static FIRST: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    FIRST.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// One of them, until this goes. (There are never so many at once; one too many is not noted.)
pub(super) struct Held(Option<usize>);

impl Held {
    pub(super) fn now() -> Held {
        let now = clock();
        Held(HOLDS.iter().position(|place| place.load(Relaxed) == 0 && place.compare_exchange(0, now, Relaxed, Relaxed).is_ok()))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(place) = self.0 {
            HOLDS[place].store(0, Relaxed);
        }
    }
}

/// How long the card has held up the one that waits longest. (`LARP_PC_PAGING_HOLD=0`: nobody asks, and [`Paging`] does nothing.)
pub(super) fn card_holds() -> Duration {
    static OFF: OnceLock<bool> = OnceLock::new();
    if *OFF.get_or_init(|| std::env::var("LARP_PC_PAGING_HOLD").is_ok_and(|v| matches!(v.trim(), "0" | "off"))) {
        return Duration::ZERO;
    }
    let since = HOLDS.iter().map(|place| place.load(Relaxed)).filter(|&since| since != 0).min();
    Duration::from_millis(since.map_or(0, |since| clock().saturating_sub(since)))
}

/// Where the card's memory is not enough, Windows moves some of it out and in, and that can take longer than the 30 seconds after which the engine
/// ends itself. As long as it is the card a frame waits for, the engine is told that it gets on, but not for more than two minutes. (From Tequila's
/// `crates/larp-gpu/src/stall.rs`, GPL-3.0-or-later, which has it from larp-more-better v0.6.3.)
pub(super) struct Paging {
    /// The frame it is at, and since when.
    at: (u64, Instant),
    said: bool,
}

impl Paging {
    const AFTER: Duration = Duration::from_secs(2);
    /// From then on memory of the card nobody has goes back.
    const ROOM: Duration = Duration::from_secs(5);
    const MOST: Duration = Duration::from_secs(120);

    pub(super) fn new(now: Instant) -> Paging {
        Paging { at: (0, now), said: false }
    }

    fn goes_on(&mut self, frame: u64, now: Instant) -> bool {
        let new = frame != self.at.0;
        if new {
            (self.at, self.said) = ((frame, now), false);
        }
        new
    }

    /// Whether the engine is to be told so. `holds`: [`card_holds`].
    pub(super) fn gets_on(&mut self, frame: u64, now: Instant, holds: Duration) -> bool {
        if self.goes_on(frame, now) || frame == 0 || holds < Self::AFTER || now.saturating_duration_since(self.at.1) >= Self::MOST {
            return false;
        }
        if !std::mem::replace(&mut self.said, true) {
            tracing::warn!("PC renderer: the card has held frame {frame} up for {:.0} s; the engine is told to wait for it, two minutes at the most", holds.as_secs_f64());
        }
        true
    }

    /// Whether memory of the card goes back now: once for each time it holds a frame up for so long.
    pub(super) fn room(&mut self, frame: u64, holds: Duration) -> bool {
        self.goes_on(frame, Instant::now());
        frame != 0 && holds >= Self::ROOM && !std::mem::replace(&mut self.said, true)
    }
}

type Sums = [[u64; 2]; NAMES.len()];

/// A frame that took long.
struct Long {
    number: u64,
    took: Duration,
    /// When it was over, by the clock the log goes by.
    over: SystemTime,
    of: Sums,
}

/// The long frames of some seconds.
#[derive(Default)]
pub(super) struct Slow {
    before: Sums,
    previous_waits: [u64; 2],
    longest: Vec<Long>,
    hitch: HitchRate,
}

// Cuba Libre 3.5. Use the same completed host spans as the older long-frame
// report. On::Screen finishes AFTER frames::shown(), can include generated
// pictures and isn't Present. Use only the synchronous present path itself.
const WAIT_NAMES: [&str; 5] = ["gpu_fence", "present_path", "texture", "pipeline", "window"];
const COMPLETED: [&str; KINDS] = [
    "pipeline", "texture", "texture_make", "mapping", "heap", "buffers", "pages", "submit",
    "gpu_fence", "screen_scope", "memory", "driver", "compile", "disk_stood", "report", "targets", "window",
];

#[derive(Default)]
struct HitchRate {
    last: Option<(Instant, Duration)>,
    skipped: u64,
}

impl HitchRate {
    fn admit(&mut self, now: Instant, took: Duration) -> Option<u64> {
        // A much worse spike can break through the ordinary cooldown once it
        // has lasted at least 100 ms. The original reports remain unfiltered.
        if self.last.is_some_and(|(last, prior)| {
            let gap = now.saturating_duration_since(last);
            gap < Duration::from_millis(500) && (gap < Duration::from_millis(100) || took < prior.saturating_mul(2))
        }) {
            self.skipped = self.skipped.saturating_add(1);
            return None;
        }
        self.last = Some((now, took));
        Some(std::mem::take(&mut self.skipped))
    }
}

type Interval = (Instant, Instant);

#[derive(Default)]
struct Evidence {
    solo: [Duration; WAIT_NAMES.len()],
    shared: Duration,
    untracked: Duration,
}

impl Evidence {
    // covered() already sorted the bounded per-kind lists. Sweep their
    // endpoints on the stack, clipping to this exact real-frame interval.
    // No ordering of workers or dependency between coincident waits is assumed.
    fn measure(start: Instant, end: Instant, mut spans: [&[Interval]; WAIT_NAMES.len()]) -> Self {
        let mut result = Self::default();
        let mut until = [start; WAIT_NAMES.len()];
        let mut cursor = start;
        while cursor < end {
            let mut next = end;
            let mut active = 0;
            let mut only = 0;
            for (i, pending) in spans.iter_mut().enumerate() {
                while let Some((&(from, to), rest)) = pending.split_first() {
                    if from > cursor {
                        next = next.min(from);
                        break;
                    }
                    until[i] = until[i].max(to);
                    *pending = rest;
                }
                if until[i] > cursor {
                    active += 1;
                    only = i;
                    next = next.min(until[i]);
                }
            }
            let part = next - cursor;
            match active {
                0 => result.untracked += part,
                1 => result.solo[only] += part,
                _ => result.shared += part,
            }
            cursor = next;
        }
        result
    }

    fn signal(&self, excess: Duration, limited: bool) -> &'static str {
        // A visible host wait is evidence, never proof of a GPU bottleneck.
        // Require a material lead over both other waits and ambiguous overlap.
        let mut lead = Duration::ZERO;
        let mut second = self.shared;
        let mut name = "unknown";
        for (&time, label) in self.solo.iter().zip(WAIT_NAMES) {
            if time > lead {
                second = second.max(lead);
                lead = time;
                name = label;
            } else {
                second = second.max(time);
            }
        }
        if limited || lead < HELD || lead < excess / 2 || lead <= second.saturating_add(second / 4) {
            "unknown"
        } else {
            name
        }
    }
}

// CPU waits finishing between two real frame boundaries. The pacing thread
// can work ahead of the presenter, so these are context only. A flip fence
// also contributes to On::Card and is never added twice to the partition.
static LIMITER_US: AtomicU64 = AtomicU64::new(0);
static FLIP_FENCE_US: AtomicU64 = AtomicU64::new(0);

pub(super) fn limiter_done(took: Duration) {
    LIMITER_US.fetch_add(took.as_micros() as u64, Relaxed);
}

pub(super) fn flip_fence_done(took: Duration) {
    FLIP_FENCE_US.fetch_add(took.as_micros() as u64, Relaxed);
    spent(On::Card, took);
}

#[derive(Default, Clone, Copy)]
pub(super) struct SwapTiming {
    pub dxgi_us: u64,
    pub vblank_us: u64,
    pub interval: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Presentation {
    pub began: Instant,
    pub took: u64,
    pub swap: SwapTiming,
    pub xell_us: u64,
    pub fence: &'static str,
    pub xe_proxy: bool,
    pub extra: u32,
}

// Three nested, disjoint call durations plus the rest of the synchronous
// host path. None means a separate presenter, never infer a zero-cost call.
fn split_present(present: Option<Presentation>) -> [u64; 4] {
    let Some(p) = present else { return [0; 4] };
    let rest = p.took.saturating_sub(p.swap.dxgi_us).saturating_sub(p.xell_us).saturating_sub(p.swap.vblank_us);
    [p.swap.dxgi_us, p.xell_us, p.swap.vblank_us, rest]
}

pub(super) struct Hitch {
    real: u64,
    took: Duration,
    usual: Duration,
    longest: (&'static str, Duration),
    host: Option<Presentation>,
    completed_us: [u64; 2],
    waits: Evidence,
    limited: bool,
    skipped: u64,
}

impl Hitch {
    // Print outside the rate lock. Only solo + shared + untracked partition
    // frame_us. Completed worker maxima and host_us are separate context.
    pub(super) fn report(self) {
        let [gpu, present, texture, pipeline, window] = self.waits.solo.map(|d| d.as_micros());
        let excess = self.took.saturating_sub(self.usual);
        let [dxgi, xell, vblank, rest] = split_present(self.host);
        let [limiter, flip] = self.completed_us;
        tracing::info!(
            "Cuba Libre 3.5 v35_hitch=1 real={} frame_us={} usual_us={} instant_real_fps={:.2} excess_us={} \
             longest_completed={} longest_completed_us={} wait_signal={} gpu_fence_solo_us={gpu} present_solo_us={present} \
             texture_solo_us={texture} pipeline_solo_us={pipeline} window_solo_us={window} shared_us={} untracked_us={} \
             present_known={} present_path_us={} spans_limited={} skipped={} \
             v38_present=1 dxgi_us={dxgi} xell_us={xell} vblank_us={vblank} present_misc_us={rest} \
             limiter_done_us={limiter} flip_fence_done_us={flip} xe_fence={} sync_interval={} fg_extra={} xe_proxy={}",
            self.real, self.took.as_micros(), self.usual.as_micros(), 1.0 / self.took.as_secs_f64(), excess.as_micros(),
            self.longest.0, self.longest.1.as_micros(), self.waits.signal(excess, self.limited),
            self.waits.shared.as_micros(), self.waits.untracked.as_micros(), u8::from(self.host.is_some()),
            self.host.map_or(0, |p| p.took), u8::from(self.limited), self.skipped,
            self.host.map_or("none", |p| p.fence), self.host.map_or(0, |p| p.swap.interval),
            self.host.map_or(0, |p| p.extra), u8::from(self.host.is_some_and(|p| p.xe_proxy))
        );
    }
}

/// From when on a frame is one a player feels, when one usually takes `usual`.
pub(super) fn late(usual: Duration) -> Duration {
    (usual * 3 / 2).max(usual + Duration::from_millis(6))
}

/// Whether one that took so long is (nobody knows, if nobody knows what is usual: nought).
fn is_long(took: Duration, usual: Duration) -> bool {
    !usual.is_zero() && took > late(usual)
}

/// From how long on a long frame is told of at once: `LARP_HITCH_MS`, 0 for never.
fn told_from(asked: Option<&str>) -> Option<Duration> {
    match asked.and_then(|v| v.trim().parse().ok()) {
        Some(0) => None,
        Some(ms) => Some(Duration::from_millis(ms)),
        None => Some(FELT),
    }
}

impl Slow {
    #[cfg(test)]
    fn frame(&mut self, number: u64, took: Duration, usual: Duration) -> Option<String> {
        self.frame_at(number, took, usual, Instant::now(), None, false).0
    }

    /// Keep the established long-frame line intact. Capture extra evidence
    /// only for reported world hitches, with no additional ordinary-frame lock.
    pub(super) fn frame_at(&mut self, number: u64, took: Duration, usual: Duration, end: Instant,
        present: Option<Presentation>, world: bool) -> (Option<String>, Option<Hitch>) {
        let long = is_long(took, usual);
        let totals = [LIMITER_US.load(Relaxed), FLIP_FENCE_US.load(Relaxed)];
        let previous = std::mem::replace(&mut self.previous_waits, totals);
        let longest = LONGEST.each_ref().map(|n| Duration::from_nanos(n.swap(0, Relaxed)));
        let mut when = WHEN.each_ref().map(|w| {
            let mut spans = w.lock().unwrap_or_else(PoisonError::into_inner);
            // Ordinary frames have no interval analysis. Keep the bounded
            // capacity for workers instead of allocating it again next frame.
            if long { std::mem::take(&mut *spans) } else { spans.clear(); Vec::new() }
        });
        let now = SPENT.each_ref().map(|s| s.each_ref().map(|n| n.load(Relaxed)));
        let mut of = now;
        for (new, old) in of.iter_mut().flatten().zip(self.before.iter().flatten()) {
            *new -= old;
        }
        self.before = now;
        if !long {
            return (None, None);
        }
        let at = self.longest.partition_point(|l| l.took >= took);
        if at < TOLD {
            self.longest.insert(at, Long { number, took, over: SystemTime::now(), of });
            self.longest.truncate(TOLD);
        }
        static TOLD_FROM: OnceLock<Option<Duration>> = OnceLock::new();
        let from = *TOLD_FROM.get_or_init(|| told_from(std::env::var("LARP_HITCH_MS").ok().as_deref()));
        if !from.is_some_and(|from| took > from) { return (None, None); }
        let together = when.each_mut().map(|w| covered(w));
        let line = went_to(number, took, usual, &longest, &together, &of);
        static HITCH: OnceLock<bool> = OnceLock::new();
        if !world || !*HITCH.get_or_init(|| super::dlss_inputs::says("CUBA_V35_HITCH")) {
            return (Some(line), None);
        }
        let Some(skipped) = self.hitch.admit(end, took) else { return (Some(line), None) };
        let host = present.and_then(|p| p.began.checked_add(Duration::from_micros(p.took)).map(|to| (p.began, to)));
        let spans = [
            when[On::Card as usize].as_slice(), host.as_slice(), when[On::Textures as usize].as_slice(),
            when[On::Programs as usize].as_slice(), when[On::Window as usize].as_slice(),
        ];
        let limited = spans.iter().any(|s| s.len() >= REMEMBERED);
        let waits = Evidence::measure(end.checked_sub(took).unwrap_or(end), end, spans);
        let peak = COMPLETED.into_iter().zip(longest).filter(|(_, t)| !t.is_zero())
            .max_by_key(|&(_, t)| t).unwrap_or(("none", Duration::ZERO));
        let completed_us = std::array::from_fn(|i| totals[i].wrapping_sub(previous[i]));
        (Some(line), Some(Hitch { real: number, took, usual, longest: peak, host: present, completed_us, waits, limited, skipped }))
    }

    /// The longest since the last call, one a line.
    pub(super) fn told(&mut self) -> Vec<String> {
        std::mem::take(&mut self.longest).iter().map(Long::to_string).collect()
    }
}

/// Tells of a game that stands still: nothing is a frame then, and so nothing else says a word. `LARP_STALL_S`: after so many seconds (20; 0: never), as in
/// Tequila's `stall.rs`, whose watch this is.
pub(super) struct Stall {
    after: Duration,
    /// The frame it is at, since when, and what the time had gone to by then.
    at: (u64, Instant, Sums),
    said: bool,
}

impl Stall {
    pub(super) fn asked(now: Instant) -> Stall {
        Self::after(std::env::var("LARP_STALL_S").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(20), now)
    }

    fn after(seconds: u64, now: Instant) -> Stall {
        Stall { after: Duration::from_secs(seconds), at: (0, now, Default::default()), said: false }
    }

    /// Looked at every second or so. `frame`: the engine's (0: it has not begun one); `more`: what else there is to say.
    pub(super) fn look(&mut self, frame: u64, now: Instant, more: impl FnOnce() -> String) -> Option<String> {
        let sums = || SPENT.each_ref().map(|s| s.each_ref().map(|n| n.load(Relaxed)));
        let stood = now.saturating_duration_since(self.at.1);
        if frame != self.at.0 {
            let told = self.said.then(|| format!("the game goes on after {:.0} s without a frame", stood.as_secs_f64()));
            (self.at, self.said) = ((frame, now, sums()), false);
            return told;
        }
        if frame == 0 || self.said || self.after.is_zero() || stood < self.after {
            return None;
        }
        self.said = true;
        let mut line = format!("the game stands still: frame {frame} has lasted {:.0} s; {}; what ended meanwhile:", stood.as_secs_f64(), more());
        let kinds = sums().into_iter().zip(self.at.2).zip(NAMES).map(|(([time, n], [time_before, before]), name)| (time - time_before, n - before, name));
        let mut any = false;
        for (time, n, name) in kinds.filter(|k| k.1 > 0) {
            any = true;
            let _ = write!(line, " {name} {:.0} ms ({n}),", time as f64 / 1e6);
        }
        if any {
            line.pop();
        } else {
            line.push_str(" nothing");
        }
        Some(line)
    }
}

/// What a long frame's time went to: of each kind the longest one, for those side by side do not add up, how many there were, and for how long there was
/// any (`together`), if several came one after the other. What is left when the usual time and the kind that lasted longest are taken away is the
/// engine's own, the card's or Windows'.
fn went_to(number: u64, took: Duration, usual: Duration, longest: &[Duration; NAMES.len()], together: &[Duration; NAMES.len()], of: &Sums) -> String {
    let kinds = longest.iter().zip(together).zip(of).zip(NAMES);
    let mut held: Vec<_> = kinds.map(|(((&time, &all), &[_, n]), name)| (time, n, name, all.max(time))).filter(|h| h.0 >= LITTLE).collect();
    held.sort_by_key(|h| std::cmp::Reverse(h.0));
    let left = took.saturating_sub(usual).saturating_sub(held.iter().map(|h| h.3).max().unwrap_or_default());
    let mut line = format!("long frame {number}: {:.1} ms, usual {:.1}; the longest of each kind:", ms(took), ms(usual));
    for &(time, n, name, all) in &held {
        let _ = write!(line, " {name} {:.1} ms ({n}", ms(time));
        if all > time + HELD {
            let _ = write!(line, ", together {:.1}", ms(all));
        }
        line.push_str("),");
    }
    let _ = write!(line, " unexplained {:.1} ms", ms(left));
    line
}

impl std::fmt::Display for Long {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let day = self.over.duration_since(UNIX_EPOCH).unwrap_or_default().as_micros() % 86_400_000_000;
        let (s, us) = (day / 1_000_000, day % 1_000_000);
        write!(f, "frame {} took {:.1} ms and was over at {:02}:{:02}:{:02}.{us:06}", self.number, ms(self.took), s / 3600, s / 60 % 60, s % 60)?;
        let mut held: Vec<_> = self.of.iter().zip(NAMES).map(|(&[ns, n], name)| (Duration::from_nanos(ns), n, name)).filter(|h| h.0 >= LITTLE).collect();
        held.sort_by_key(|h| std::cmp::Reverse(h.0));
        if held.is_empty() {
            return f.write_str("; nothing of ours held it up");
        }
        let mut all = String::new();
        for (time, n, name) in held {
            let _ = write!(all, ", {name} {:.1} ms ({n})", ms(time));
        }
        write!(f, "; meanwhile, all threads together: {}", &all[2..])
    }
}

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v38_present_path_costs_are_nested_once_and_async_is_unknown() {
        let p = Presentation {
            began: Instant::now(), took: 112_460,
            swap: SwapTiming { dxgi_us: 95_000, vblank_us: 300, interval: 1 },
            xell_us: 12_500, fence: "pending", xe_proxy: true, extra: 1,
        };
        let split = split_present(Some(p));
        assert_eq!(split, [95_000, 12_500, 300, 4_660]);
        assert_eq!(split.into_iter().sum::<u64>(), p.took);
        assert_eq!(split_present(None), [0; 4]);
        assert_eq!(split_present(Some(Presentation { took: 0, ..p }))[3], 0);
    }

    #[test]
    fn v35_hitch_clips_nested_and_parallel_waits_once() {
        let ms = Duration::from_millis;
        let zero = Instant::now();
        let span = |a, b| (zero + ms(a), zero + ms(b));
        let waits = Evidence::measure(zero + ms(10), zero + ms(110), [
            &[span(1, 45), span(12, 20), span(25, 55)], &[span(45, 70)],
            &[span(65, 75)], &[span(67, 68), span(85, 130)], &[span(0, 9), span(120, 130)],
        ]);
        assert_eq!(waits.solo, [35, 10, 5, 25, 0].map(ms));
        assert_eq!((waits.shared, waits.untracked), (ms(15), ms(10)));
        assert_eq!(waits.solo.iter().sum::<Duration>() + waits.shared + waits.untracked, ms(100));
        assert_eq!(waits.signal(ms(55), false), "gpu_fence");
        assert_eq!(waits.signal(ms(55), true), "unknown");
        assert_eq!(waits.signal(ms(90), false), "unknown");
    }

    #[test]
    fn v35_hitch_conflicting_or_missing_signals_are_unknown() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        let end = start + ms(100);
        let both = [(start, end)];
        let waits = Evidence::measure(start, end, [&both, &both, &[], &[], &[]]);
        assert_eq!(waits.shared, ms(100));
        assert_eq!(waits.signal(ms(60), false), "unknown");
        let waits = Evidence::measure(start, end, [&[]; 5]);
        assert_eq!(waits.untracked, ms(100));
        assert_eq!(waits.signal(ms(60), false), "unknown");
        for (i, label) in WAIT_NAMES.iter().enumerate() {
            let mut intervals: [&[Interval]; 5] = [&[]; 5];
            intervals[i] = &both;
            assert_eq!(Evidence::measure(start, end, intervals).signal(ms(60), false), *label);
        }
    }

    #[test]
    fn v35_hitch_backoff_counts_suppressed_details_and_allows_larger_spikes() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut rate = HitchRate::default();
        assert_eq!(rate.admit(t, ms(90)), Some(0));
        assert_eq!(rate.admit(t + ms(80), ms(180)), None);
        assert_eq!(rate.admit(t + ms(200), ms(110)), None);
        assert_eq!(rate.admit(t + ms(400), ms(180)), Some(2));
        assert_eq!(rate.admit(t + ms(800), ms(180)), None);
        assert_eq!(rate.admit(t + ms(900), ms(120)), Some(1));
    }

    #[test]
    fn the_player_says_from_when_on_a_frame_is_told_of() {
        assert_eq!([None, Some("80"), Some("0"), Some("x")].map(told_from), [Some(FELT), Some(Duration::from_millis(80)), None, Some(FELT)]);
    }

    #[test]
    fn a_long_call_into_the_driver_is_told_of_once_somebody_asks() {
        let sum = || SPENT[On::Driver as usize].each_ref().map(|n| n.load(Relaxed));
        // How long, and how often.
        let after = |took: Duration| {
            let (before, began) = (sum(), begins());
            std::thread::sleep(took);
            is_over(began, || "for a test".to_owned());
            let now = sum();
            (began.is_some(), [now[0] - before[0], now[1] - before[1]])
        };
        // (Nobody else in here asks for it.)
        assert_eq!(after(2 * HELD), (false, [0, 0]));
        time_calls();
        let (timed, [time, times]) = after(2 * HELD);
        assert!(timed && times >= 1 && time >= 2 * HELD.as_nanos() as u64);
    }

    #[test]
    fn a_card_that_moves_memory_has_two_minutes() {
        let began = Instant::now();
        let at = |s: u64| began + Duration::from_secs(s);
        let s = Duration::from_secs;
        let mut paging = Paging::new(began);
        assert!(!paging.gets_on(0, at(9), s(9)), "before the first frame");
        assert!(!paging.gets_on(1, at(10), s(9)), "a new frame");
        assert!(!paging.gets_on(1, at(11), s(1)) && paging.gets_on(1, at(12), s(2)));
        assert!(paging.gets_on(1, at(129), s(119)) && !paging.gets_on(1, at(130), s(120)));
        assert!(!paging.gets_on(2, at(131), s(0)) && paging.gets_on(2, at(134), s(3)));
        // (The engine stands still for another reason.)
        assert!(!paging.gets_on(2, at(140), s(0)));
        let mut paging = Paging::new(began);
        assert!(!paging.room(1, s(4)) && paging.room(1, s(5)) && !paging.room(1, s(9)) && !paging.room(2, s(1)) && paging.room(2, s(6)));
    }

    #[test]
    fn the_longest_wait_for_the_card_counts() {
        let first = Held::now();
        std::thread::sleep(Duration::from_millis(30));
        let second = Held::now();
        assert!(card_holds() >= Duration::from_millis(25));
        drop(first);
        assert!(card_holds() < Duration::from_millis(25));
        drop(second);
        assert_eq!(card_holds(), Duration::ZERO);
    }

    #[test]
    fn a_game_that_stands_still_is_told_of_once() {
        let began = Instant::now();
        let at = |s: u64| began + Duration::from_secs(s);
        let mut stall = Stall::after(20, began);
        let mut look = |frame, s| stall.look(frame, at(s), || "3 pipelines are waited for".into());
        assert_eq!([look(0, 40), look(1, 41), look(1, 60)], [None, None, None], "a start, or not long enough");
        let line = look(1, 61).unwrap();
        assert!(line.starts_with("the game stands still: frame 1 has lasted 20 s; 3 pipelines are waited for; what ended meanwhile:"), "{line}");
        assert_eq!(look(1, 62), None);
        assert_eq!(look(2, 70).unwrap(), "the game goes on after 29 s without a frame");
        assert_eq!([look(3, 71), look(3, 80)], [None, None]);
        let mut never = Stall::after(0, began);
        assert_eq!([never.look(1, at(1), String::new), never.look(1, at(900), String::new)], [None, None]);
    }

    #[test]
    fn waits_one_after_the_other_count_together_and_those_side_by_side_once() {
        let began = Instant::now();
        let of = |all: &[(u64, u64)]| {
            let mut all: Vec<_> = all.iter().map(|&(from, to)| (began + Duration::from_millis(from), began + Duration::from_millis(to))).collect();
            covered(&mut all).as_millis()
        };
        assert_eq!(of(&[]), 0);
        assert_eq!(of(&[(52, 101), (0, 52)]), 101, "one after the other");
        assert_eq!(of(&[(0, 40), (10, 30), (5, 45)]), 45, "side by side");
        assert_eq!(of(&[(0, 10), (30, 40), (35, 60)]), 40, "with a gap");
        let (mut longest, mut together, mut sums) = ([Duration::ZERO; KINDS], [Duration::ZERO; KINDS], Sums::default());
        let at = On::Programs as usize;
        (longest[at], together[at], sums[at]) = (Duration::from_millis(52), Duration::from_millis(101), [0, 2]);
        let line = went_to(7, Duration::from_millis(130), Duration::from_millis(28), &longest, &together, &sums);
        assert!(line.ends_with("waiting for graphics programs 52.0 ms (2, together 101.0), unexplained 1.0 ms"), "{line}");
    }

    #[test]
    fn a_long_frame_is_told_of_with_what_held_it_up() {
        let ms = Duration::from_millis;
        // (The sums are everybody's: other tests may add to them, so only what is told of the kinds used here is looked at.)
        let mut slow = Slow::default();
        slow.frame(1, ms(500), Duration::ZERO);
        assert!(slow.told().is_empty(), "nobody knows yet what is usual");
        spent(On::Programs, ms(7));
        slow.frame(2, ms(17), ms(16));
        assert!(slow.told().is_empty(), "a usual frame");
        // What was spent in the usual one is not the next one's.
        spent(On::Programs, ms(20));
        spent(On::Programs, ms(5));
        spent(On::Pages, Duration::from_micros(40));
        slow.frame(3, ms(48), ms(16));
        slow.frame(4, ms(70), ms(16));
        // One that is felt has a line at once, with the longest of each kind and not the sum. (Others' tests may add to what is unexplained here.)
        spent(On::Compiled, ms(300));
        spent(On::Compiled, ms(290));
        let line = slow.frame(5, ms(340), ms(16)).expect("a line");
        assert!(line.starts_with("long frame 5: 340.0 ms, usual 16.0; the longest of each kind: compiling programs 300.0 ms (2),"), "{line}");
        assert!(line.ends_with(" unexplained 24.0 ms"), "{line}");
        assert!(slow.frame(6, ms(45), ms(16)).is_none(), "long, but not felt");
        slow.longest.retain(|l| l.number < 5);
        let told = slow.told();
        assert_eq!(told.len(), 2);
        assert!(told[0].starts_with("frame 4 took 70.0 ms and was over at "), "the longest comes first: {}", told[0]);
        assert!(!told[0].contains("graphics programs"), "{}", told[0]);
        assert!(told[1].contains("frame 3 took 48.0 ms") && told[1].contains("waiting for graphics programs 25.0 ms (2)"), "{}", told[1]);
        assert!(!told[1].contains("pages"), "too little for a word: {}", told[1]);
        assert!(slow.told().is_empty());
        // Only the longest few.
        (0..9).for_each(|i| drop(slow.frame(10 + i, ms(40 + i), ms(16))));
        let told = slow.told();
        assert_eq!(told.len(), TOLD);
        assert!(told[0].starts_with("frame 18 ") && told[TOLD - 1].starts_with("frame 15 "));
    }

    #[test]
    fn a_frame_is_long_when_one_feels_it() {
        let ms = Duration::from_millis;
        assert!(!is_long(ms(30), ms(24)) && is_long(ms(40), ms(24)));
        // At many frames a second half as much again is still little.
        assert!(!is_long(ms(10), ms(5)) && is_long(ms(12), ms(5)));
        assert!(!is_long(ms(900), Duration::ZERO));
    }
}
