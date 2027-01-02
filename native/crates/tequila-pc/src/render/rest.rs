//! Textures of the engine's pool whose turn is long over (`docs/PC_RENDER.md`, "Textures at rest").
//!
//! The engine lays 640 or so of its targets over one another: those that are never needed at the same time lie on the same pages, 1.7 GB of
//! textures on 270 MB. Here each has memory of its own, from the first time something is done with it. So what a map, a scope or one effect took
//! stayed for good, and after some minutes the card held half a gigabyte of pictures nobody would look at again.
//!
//! The engine says which pages lie behind which texture ([`memory::pool_pages`]). When something else on one of them was written after a texture was
//! last used, what the texture held is gone on the console: the engine has to fill it before it reads it again. Such a one can go here too, and is made
//! anew when it is used. It only does while the card's memory is short, after some seconds. One that had to come back stays from then on: a map or a scope
//! takes four pictures as large as the screen, and to make them again each time it opened took up to 0.4 seconds of a frame. Only when the memory
//! is nearly used up it goes once more, behind those that never came back, and later each time.
//!
//! After Tequila's `crates/larp-gpu/src/coldtargets.rs` (GPL-3.0-or-later), which puts them away instead.
use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::{card, sizes};
use crate::system::memory;

/// They are looked at this often, and no more often than after so many frames. (More than a list lives for: what two looks lie between is in order.)
const EVERY: Duration = Duration::from_millis(250);
const FRAMES: u32 = 12;
/// Looks after which one that is not used may go: five seconds. Twice as many each time it came back, up to so often.
const REST: u32 = 20;
const DOUBLED: u32 = 5;
/// So many go at one look at the most, and so many bytes: letting go of memory takes its time as well.
const MOST: usize = 24;
const MOST_BYTES: u64 = 128 << 20;

// HF2: at 15 fps, eight scans already span at least 6.4 s. Only consider
// first-use pool targets whose complete set of pages has newer writers.
// A single extra candidate fits inside the existing scan and byte limits.
const HF2_IDLE: u32 = 8;
const HF2_MAX: u64 = 32 << 20;

fn hf2_pressure(hint: super::governor::Hint) -> bool {
    hint.demoted_pressure && hint.mid_trim && hint.urgent && !hint.recovering
}

// HF6, inspired by Darner #1482. Count ended engine frames, never presents
// or generated frames. Negative streaks are the pause menu, positive streaks
// are world frames. Ambiguous frames reset the clock in either direction.
const WORLD_GRACE: i32 = 120;
static STREAK: AtomicI32 = AtomicI32::new(0);

fn ui_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::dlss_inputs::says("CUBA_HF6_UI"))
}

fn advance(streak: i32, paused: Option<bool>, map: bool, draws: u64) -> i32 {
    match paused {
        Some(true) if !map => streak.min(0).saturating_sub(1),
        Some(false) if !map && draws >= super::frames::WORLD => streak.max(0).saturating_add(1),
        _ => 0,
    }
}

pub(super) fn frame(draws: u64) {
    if ui_enabled() && on() && map_policy() && card::small_vram() && super::frames::world_drawn() {
        let next = advance(STREAK.load(Relaxed), tequila_input::render_paused(), tequila_input::map_updating(), draws);
        STREAK.store(next, Relaxed);
    }
}

#[derive(Clone, Copy, Default)]
enum Ui {
    #[default]
    None,
    Menu((u32, u32)),
    Returned { after: u32 },
}

fn ui_phase(streak: i32, elapsed: u32, after: u32, output: impl FnOnce() -> Option<(u32, u32)>) -> Ui {
    if streak >= WORLD_GRACE { return Ui::Returned { after }; }
    // Exclude the opening interval, which can include gameplay writes.
    if streak < 0 && streak.unsigned_abs() > elapsed
        && let Some(size) = output().filter(|&(w, h)| w != 0 && h != 0)
    {
        return Ui::Menu(size);
    }
    Ui::None
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("LARP_PC_RENDER_TEXTURES_REST").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")))
}

/// Where a texture lies in the pool, and in which look's time it was used and written last.
#[derive(Default)]
pub(super) struct Turns {
    pages: Vec<u32>,
    used: AtomicU32,
    written: AtomicU32,
    // Recorded only by the pool scan. No work on the per-draw lookup path.
    menu_write: AtomicU32,
    pub(super) color_size: Option<(u32, u32)>,
    pause_write: AtomicU32,
}

impl Turns {
    pub(super) fn of(pages: Vec<u32>) -> Turns {
        Turns { pages, ..Default::default() }
    }

    pub(super) fn pages(&self) -> &[u32] {
        &self.pages
    }

    /// (Every thread that records looks textures up all the time: the number is only written when it is another.)
    #[inline]
    fn note(at: &AtomicU32, now: u32) {
        if at.load(Relaxed) != now {
            at.store(now, Relaxed);
        }
    }

    #[inline]
    pub(super) fn used(&self, now: u32) {
        Self::note(&self.used, now);
    }

    #[inline]
    pub(super) fn written(&self, now: u32) {
        Self::note(&self.used, now);
        Self::note(&self.written, now);
    }
}

/// How often an object's texture came back after it had gone, and whether it is gone now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Came {
    back: u32,
    away: bool,
}

/// How much there is left of the card's memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Left {
    Enough,
    /// What nobody will want again goes.
    Short,
    /// What came back before goes too.
    Little,
}

impl Left {
    pub(super) fn now() -> Left {
        if card::tight() {
            Left::Little
        } else if card::short() {
            Left::Short
        } else {
            Left::Enough
        }
    }
}

/// Looks one has to rest for that came back so often.
fn first_rest(small: bool, left: Left) -> u32 {
    // At 15 fps each look already takes at least 0.8 seconds. Keep the
    // normal cadence and grace for anything that has ever been recreated.
    if small && left != Left::Enough { 12 } else { REST }
}

fn needed(back: u32) -> u32 {
    REST << back.min(DOUBLED)
}

// The menu can run at 30 FPS while the world runs at 15. Do not let a
// short map visit age the whole working set out of the texture pool.
// This is a deferral of existing allocations only, never a reservation.
const MAP_HOLD: Duration = Duration::from_secs(20);
const MAP_LIMIT: u64 = 320 << 20;
const MAP_RESERVE: u64 = 320 << 20;
const MAP_RECOVERY: u32 = 16;
const MAP_IDLE: u32 = 3;
// In the v2.6.0 trace, the input layer left the map 2–3.4 s before
// gameplay resumed. At 30 Hz a scan spans at least 12 frames. Follow the
// handoff briefly, only for targets witnessed in this very visit.
const MAP_HANDOFF: u32 = 8;

fn map_handoff() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("CUBA_V27_MAP").is_ok_and(|v| v.trim() == "0"))
}

fn map_policy() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("CUBA_LIBRE_V211_MAP").is_ok_and(|v| v.trim() == "0"))
}

#[derive(Default, Clone, Copy)]
struct Visit {
    open: u32,
    close: u32,
    since: Option<Instant>,
}

impl Visit {
    fn step(&mut self, now: u32, active: bool, at: Instant) {
        if active && (self.open == 0 || self.close != 0) {
            *self = Self { open: now, close: 0, since: Some(at) };
        } else if !active && self.open != 0 {
            if self.close == 0 {
                self.close = now;
            } else if now.saturating_sub(self.close) > MAP_RECOVERY {
                *self = Self::default();
            }
        }
    }

    fn protect(self, now: u32, at: Instant, free: u64, left: Left) -> bool {
        left == Left::Short && free >= MAP_RESERVE && self.open != 0
            && (self.close == 0 || now == self.close)
            && self.since.is_some_and(|start| at.saturating_duration_since(start) < MAP_HOLD)
    }

    fn recent(self, used: u32) -> bool {
        used != 0 && used <= self.open && self.open - used <= 8
    }

    // Only consider a target written during the visit, unused since the
    // transition, with a different writer in a later world interval.
    // Both boundary scans can contain a mix of menu and world draws.
    fn reclaim(self, now: u32, used: u32, written: u32) -> bool {
        self.close != 0 && now.saturating_sub(self.close) <= MAP_RECOVERY
            && written > self.open && written <= used && used < self.close
            && now.saturating_sub(used) >= MAP_IDLE
    }

    fn handoff(self, now: u32, used: u32, written: u32, witnessed: u32) -> bool {
        self.open != 0 && self.close > self.open && now.saturating_sub(self.close) <= MAP_RECOVERY
            && witnessed > self.open && witnessed < self.close && witnessed <= written && written <= used
            && used >= self.close && used - self.close <= MAP_HANDOFF
            && now.saturating_sub(used) >= MAP_IDLE
    }
}

pub(super) struct Pick {
    pub(super) index: usize,
    // Early candidates must still have the exact same last use under
    // the object table write lock. Normal retirements keep their old test.
    early_use: Option<(u32, u32)>,
    pub(super) handoff: bool,
    pub(super) pressure: bool,
    pub(super) paused_ui: bool,
}

impl Pick {
    pub(super) fn early(&self) -> bool {
        self.early_use.is_some()
    }

    pub(super) fn valid(&self, books: &Books, turns: &Turns, left: Left, small: bool) -> bool {
        match self.early_use {
            Some((used, written)) => turns.used.load(Relaxed) == used && turns.written.load(Relaxed) == written,
            None => books.still_for(turns, left, small),
        }
    }
}

/// What the last look found, in bytes: all in the pool that are there, and those of them that could go.
#[derive(Clone, Copy, Default)]
struct Found {
    count: usize,
    bytes: u64,
    resting: u64,
    deferred: u64,
    handoff_blocked: u64,
}

struct Looked {
    at: Instant,
    frames: u32,
    last_scan_frame: u64,
    last_mixed: u32,
    found: Found,
    visit: Visit,
}

pub(super) struct Books {
    /// The number of the look to come.
    now: AtomicU32,
    looked: Mutex<Looked>,
    came: Mutex<HashMap<usize, Came>>,
    /// Where the memory of each object of the pool's begins.
    lies: Mutex<HashMap<usize, u64>>,
    went: [AtomicU64; 2],
    back: [AtomicU64; 2],
}

impl Default for Books {
    fn default() -> Books {
        Books {
            now: AtomicU32::new(1),
            looked: Mutex::new(Looked { at: Instant::now(), frames: 0, last_scan_frame: 0, last_mixed: 0, found: Found::default(), visit: Visit::default() }),
            came: Mutex::default(),
            lies: Mutex::default(),
            went: Default::default(),
            back: Default::default(),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Books {
    #[inline]
    pub(super) fn now(&self) -> u32 {
        self.now.load(Relaxed)
    }

    /// A frame ended: whether it is time for a look.
    pub(super) fn is_due(&self) -> bool {
        let mut looked = lock(&self.looked);
        looked.frames += 1;
        let due = on() && looked.frames >= FRAMES && looked.at.elapsed() >= EVERY;
        if due {
            (looked.at, looked.frames) = (Instant::now(), 0);
        }
        due
    }

    /// The next frame's end is time for a look (tests).
    #[cfg(test)]
    pub(super) fn hurry(&self) {
        let mut looked = lock(&self.looked);
        looked.frames = FRAMES;
        looked.at -= EVERY;
    }

    /// One look over all textures of the pool (the object, its turns, its bytes): which of them go now, by their place in the row.
    #[cfg(test)]
    pub(super) fn look<'a>(&self, all: impl Iterator<Item = (usize, &'a Turns, u64)>, left: Left) -> Vec<usize> {
        self.look_with(all, left, false)
    }

    #[cfg(test)]
    fn look_with<'a>(&self, all: impl Iterator<Item = (usize, &'a Turns, u64)>, left: Left, small: bool) -> Vec<usize> {
        self.select(all, left, small, Visit::default(), false).into_iter().map(|p| p.index).collect()
    }

    pub(super) fn choose<'a>(&self, all: impl Iterator<Item = (usize, &'a Turns, u64)>, left: Left, small: bool) -> Vec<Pick> {
        if !small || !map_policy() || !super::frames::world_drawn() {
            return self.select(all, left, small, Visit::default(), false);
        }
        let now = self.now();
        let at = Instant::now();
        let active = tequila_input::map_updating();
        // The current frame's pool scan precedes frames::ends. Confirm the
        // phase again so the first frame across a boundary never qualifies.
        let streak = if !active && ui_enabled() {
            let prior = STREAK.load(Relaxed);
            match tequila_input::render_paused() {
                Some(true) if prior < 0 => prior,
                Some(false) if prior > 0 => prior,
                _ => 0,
            }
        } else { 0 };
        let (visit, elapsed, after) = {
            let mut looked = lock(&self.looked);
            looked.visit.step(now, active, at);
            // Some frame ends can postpone maintenance. Include all ended
            // frames in the interval, even when is_due did not run.
            let frame = super::frames::now();
            let elapsed = u32::try_from(frame.saturating_sub(looked.last_scan_frame)).unwrap_or(u32::MAX).max(FRAMES);
            looked.last_scan_frame = frame;
            if streak.max(0) as u32 <= elapsed { looked.last_mixed = now; }
            (looked.visit, elapsed, looked.last_mixed)
        };
        // Keep the map's own visit and handoff rules independent.
        let ui = ui_phase(streak, elapsed, after, crate::settings::output);
        if visit.open == 0 {
            static ENABLED: OnceLock<bool> = OnceLock::new();
            let pressure = left != Left::Enough
                && *ENABLED.get_or_init(|| super::dlss_inputs::says("CUBA_HF2_REST"))
                && hf2_pressure(super::governor::hint());
            return self.scan_with_ui(all, left, small, visit, false, false, pressure, ui);
        }
        let free = if left == Left::Short && (visit.close == 0 || now == visit.close) {
            card::memory_used().map_or(0, |[used, budget]| budget.saturating_sub(used))
        } else {
            0
        };
        let protect = visit.protect(now, at, free, left);
        let picked = self.scan_with_ui(all, left, small, visit, protect, map_handoff(), false, ui);
        if now == visit.open || now == visit.open + 12 || (visit.close != 0 && matches!(now - visit.close, 0 | 4 | 10 | MAP_RECOVERY)) {
            let phase = if visit.close == 0 { "open" } else { "return" };
            let age = now - visit.close.max(visit.open);
            let memory = card::memory().map(card::memory_line).unwrap_or_default();
            let found = lock(&self.looked).found;
            let held = found.deferred >> 20;
            tracing::info!("Cuba Libre 2.1.1 map {phase}+{age}: deferred={held} MiB, pressure={left:?}, {memory}, {} v27_map={} v27_map_no_alias_bytes={}", self.line(), u8::from(map_handoff()), found.handoff_blocked);
        }
        picked
    }

    fn select<'a>(&self, all: impl Iterator<Item = (usize, &'a Turns, u64)>, left: Left, small: bool, visit: Visit, protect: bool) -> Vec<Pick> {
        let track = small && visit.open != 0 && map_handoff();
        self.select_pool(all, left, small, visit, protect, track)
    }

    fn select_pool<'a>(&self, all: impl Iterator<Item = (usize, &'a Turns, u64)>, left: Left, small: bool, visit: Visit, protect: bool, track: bool) -> Vec<Pick> {
        self.scan_pool(all, left, small, visit, protect, track, false)
    }

    fn scan_pool<'a>(&self, all: impl Iterator<Item = (usize, &'a Turns, u64)>, left: Left, small: bool,
        visit: Visit, protect: bool, track: bool, pressure: bool) -> Vec<Pick> {
        self.scan_with_ui(all, left, small, visit, protect, track, pressure, Ui::None)
    }

    fn scan_with_ui<'a>(&self, all: impl Iterator<Item = (usize, &'a Turns, u64)>, left: Left, small: bool,
        visit: Visit, protect: bool, track: bool, pressure: bool, ui: Ui) -> Vec<Pick> {
        let pressure = pressure && small && left != Left::Enough && visit.open == 0 && !protect && !track;
        let mut extra: Option<(u64, usize, u32, u32, bool)> = None;
        let grace = first_rest(small, left);
        let now = self.now.fetch_add(1, Relaxed);
        let all: Vec<_> = all.collect();
        // When each page was written last, by whoever lies there.
        let mut last = vec![0u32; memory::pool_pages_most() + 1];
        for (_, turns, _) in &all {
            let written = turns.written.load(Relaxed);
            if track && visit.close == 0 && written > visit.open && written <= now {
                Turns::note(&turns.menu_write, written);
            }
            if let Ui::Menu(size) = ui
                && turns.color_size == Some(size) && written == now
            {
                Turns::note(&turns.pause_write, written);
            }
            for &page in &turns.pages {
                last[page as usize] = last[page as usize].max(written);
            }
        }
        let came = lock(&self.came);
        let mut found = Found { count: all.len(), ..Default::default() };
        let mut may = Vec::new();
        for (n, (object, turns, bytes)) in all.iter().enumerate() {
            found.bytes += bytes;
            let used = turns.used.load(Relaxed);
            // (Two that were used in the time of one look have no order. So the other one has to come a whole look later.)
            let back = came.get(object).map_or(0, |c| c.back);
            let idle = if back == 0 { grace } else { needed(back) };
            let normal = now.saturating_sub(used) >= idle;
            let written = turns.written.load(Relaxed);
            let can_hurry = !normal && left != Left::Enough && (back == 0 || left == Left::Little);
            let handoff = track && can_hurry && visit.handoff(now, used, written, turns.menu_write.load(Relaxed));
            let early = handoff || (can_hurry && visit.reclaim(now, used, written));
            if !normal && !early {
                // A later writer on only a subset of pages is not enough for
                // this expedited path. Reject future stamps and compare the
                // exact same use/write pair again under the object-table lock.
                // Only a full-size, one-level color target written in a
                // confirmed pause interval and never read or written since.
                // At most one repeat, only at the tighter pressure level.
                let paused_ui = small && !protect && can_hurry && back <= 1
                    && matches!(ui, Ui::Returned { .. }) && written != 0 && written == used
                    && turns.pause_write.load(Relaxed) == written;
                let hf2 = pressure && back == 0 && written != 0 && written <= used
                    && now.saturating_sub(used) >= HF2_IDLE
                    && ((1u64 << 20)..=HF2_MAX).contains(bytes);
                let after = match ui { Ui::Returned { after } if !hf2 => after, _ => 0 };
                if (hf2 || (paused_ui && *bytes <= MOST_BYTES))
                    && !turns.pages.is_empty()
                    && turns.pages.iter().all(|&page| {
                        let stamp = last[page as usize];
                        stamp > used.saturating_add(1) && stamp > after && stamp <= now
                    })
                    && extra.is_none_or(|(size, _, _, _, was_ui)| (hf2, *bytes) > (!was_ui, size))
                {
                    extra = Some((*bytes, n, used, written, !hf2));
                }
                continue;
            }
            let after = if early { visit.close } else { 0 };
            if !turns.pages.iter().any(|&page| {
                let latest = last[page as usize];
                latest > used.saturating_add(1) && latest > after && (!handoff || latest <= now)
            }) {
                if handoff { found.handoff_blocked += bytes; }
                continue;
            }
            found.resting += bytes;
            if protect && back == 0 && visit.recent(used) && *bytes <= MAP_LIMIT - found.deferred {
                found.deferred += bytes;
            } else if left == Left::Little || back == 0 {
                may.push((back, *bytes, n, early.then_some((used, written))));
            }
        }
        drop(came);
        lock(&self.looked).found = found;
        if left == Left::Enough {
            return Vec::new();
        }
        // Those that came back least often first, and of them the largest.
        may.sort_unstable_by_key(|&(back, bytes, n, _)| (back, std::cmp::Reverse(bytes), n));
        let mut sum = 0;
        let fits = |&(_, bytes, _, _): &(u32, u64, usize, Option<(u32, u32)>)| {
            let fits = sum == 0 || sum + bytes <= MOST_BYTES;
            sum += if fits { bytes } else { 0 };
            fits
        };
        let mut picks: Vec<_> = may.into_iter().filter(fits).take(MOST).map(|(_, _, index, early_use)| Pick {
            index, early_use, handoff: track && visit.close != 0 && early_use.is_some_and(|(u, _)| u >= visit.close),
            pressure: false, paused_ui: false,
        }).collect();
        if let Some((bytes, index, used, written, paused_ui)) = extra
            && picks.len() < MOST && bytes <= MOST_BYTES.saturating_sub(sum)
        {
            picks.push(Pick { index, early_use: Some((used, written)), handoff: false, pressure: !paused_ui, paused_ui });
        }
        if track && visit.close != 0 {
            // Selection only. textures::let_rest verifies identity and turns
            // under the write lock and reports actual retirement separately.
            let picked: u64 = picks.iter().filter(|p| p.handoff)
                .map(|p| all[p.index].2).sum();
            if picked != 0 {
                tracing::info!("Cuba Libre 2.7 map handoff v27_map_selected_bytes={picked} v27_map_scan={}", now.saturating_sub(visit.close));
            }
        }
        picks
    }

    /// Whether one that was to go in the last look was not used since. (Asked while nobody can come for it.)
    #[cfg(test)]
    pub(super) fn still(&self, turns: &Turns) -> bool {
        self.still_for(turns, Left::Enough, false)
    }

    pub(super) fn still_for(&self, turns: &Turns, left: Left, small: bool) -> bool {
        self.now().saturating_sub(turns.used.load(Relaxed)) >= first_rest(small, left)
    }

    pub(super) fn went(&self, object: usize, bytes: u64) {
        lock(&self.came).entry(object).or_default().away = true;
        self.went[0].fetch_add(1, Relaxed);
        self.went[1].fetch_add(bytes, Relaxed);
    }

    /// The object at `object` got a texture.
    pub(super) fn made(&self, object: usize, bytes: u64) {
        if let Some(came) = lock(&self.came).get_mut(&object).filter(|c| c.away) {
            *came = Came { back: came.back + 1, away: false };
            self.back[0].fetch_add(1, Relaxed);
            self.back[1].fetch_add(bytes, Relaxed);
        }
    }

    /// The engine made an object for a texture whose memory begins at `address`.
    pub(super) fn made_at(&self, address: u64, object: usize) {
        if memory::in_pool(address) {
            lock(&self.lies).insert(object, address);
        } else {
            lock(&self.lies).remove(&object);
        }
    }

    /// The pages of the pool a texture lies on; none: it lies elsewhere, and has what is in it for good.
    pub(super) fn pages(&self, object: usize, words: &[u32; 14]) -> Vec<u32> {
        let address = lock(&self.lies).get(&object).copied();
        address.zip(sizes::of(words)).map_or(Vec::new(), |(address, size)| memory::pool_pages(address, size.bytes))
    }

    /// There is no object at `object` any more.
    pub(super) fn gone(&self, object: usize) {
        lock(&self.came).remove(&object);
        lock(&self.lies).remove(&object);
    }

    pub(super) fn line(&self) -> String {
        let Found { count, bytes, resting, .. } = lock(&self.looked).found;
        let [went, went_bytes, back, back_bytes] = [&self.went[0], &self.went[1], &self.back[0], &self.back[1]].map(|n| n.load(Relaxed));
        format!(
            "{count} lie over one another in the engine's pool, {} MiB, and {} MiB of those rest; {went} went for want of room, {} MiB, and {back} came back, {} MiB",
            bytes >> 20,
            resting >> 20,
            went_bytes >> 20,
            back_bytes >> 20
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Left::*;

    const MIB: u64 = 1 << 20;

    /// Looks `times` times with these used and written before each: what went at the last one.
    fn looks(books: &Books, all: &[(usize, &Turns, u64)], busy: &[&Turns], times: u32, left: Left) -> Vec<usize> {
        let mut went = Vec::new();
        for _ in 0..times {
            busy.iter().for_each(|t| t.written(books.now()));
            went = books.look(all.iter().copied(), left);
            if !went.is_empty() {
                break;
            }
        }
        went
    }

    include!("rest_map_tests.rs");

    #[test]
    fn hf6_world_grace_counts_only_consecutive_engine_frames() {
        let draws = super::super::frames::WORLD;
        let output = || Some((2560, 1440));
        assert!(matches!(ui_phase(-12, 12, 1, output), Ui::None));
        assert!(matches!(ui_phase(-13, 12, 1, output), Ui::Menu((2560, 1440))));
        assert!(matches!(ui_phase(-13, 12, 1, || None), Ui::None));
        let mut streak = -24;
        for _ in 0..119 { streak = advance(streak, Some(false), false, draws); }
        assert!(matches!(ui_phase(streak, 12, 1, output), Ui::None));
        assert_eq!(advance(streak, Some(false), false, draws - 1), 0);
        assert_eq!(advance(streak, None, false, draws), 0);
        assert_eq!(advance(streak, Some(false), true, draws), 0);
        assert_eq!(advance(streak, Some(true), false, draws), -1);
        let end = advance(streak, Some(false), false, draws);
        assert!(matches!(ui_phase(end, 12, 1, output), Ui::Returned { .. }));
    }

    #[test]
    fn hf6_pause_only_retires_confirmed_full_color_after_complete_world_overwrite() {
        let b = Books::default();
        let [mut ui, mut half, x, y] = [vec![1, 2], vec![1], vec![1], vec![2]].map(Turns::of);
        ui.color_size = Some((2560, 1440));
        half.color_size = Some((1280, 720));
        let all = [(1, &ui, 16*MIB), (2, &half, 4*MIB), (3, &x, MIB), (4, &y, MIB)];
        let scan = |now, left, small, pressure, phase| {
            b.now.store(now, Relaxed);
            b.scan_with_ui(all.iter().copied(), left, small, Visit::default(), false, false, pressure, phase)
        };
        ui.written(10);
        half.written(10);
        assert!(scan(10, Enough, true, false, Ui::Menu((2560, 1440))).is_empty());
        let world = Ui::Returned { after: 12 };
        x.written(15);
        y.written(12);
        assert!(scan(20, Short, true, false, world).is_empty());
        y.written(18);
        assert!(scan(20, Enough, true, false, world).is_empty());
        assert!(scan(20, Little, false, false, world).is_empty());
        assert!(scan(20, Short, true, false, Ui::None).is_empty());
        let picks = scan(20, Short, true, false, world);
        assert_eq!(picks.len(), 1);
        assert!(picks[0].index == 0 && picks[0].paused_ui && picks[0].valid(&b, &ui, Short, true));
        // The HF2 candidate overlaps. Only a single selection is allowed.
        let same = scan(20, Little, true, true, world);
        assert_eq!(same.len(), 1);
        assert!(same[0].pressure && !same[0].paused_ui);
        ui.used(21);
        assert!(!picks[0].valid(&b, &ui, Short, true));
        assert!(scan(21, Little, true, false, world).is_empty());
    }

    #[test]
    fn hf2_rest_requires_persistent_current_demotion() {
        let active = super::super::governor::Hint {
            demoted_pressure: true, mid_trim: true, urgent: true, ..Default::default()
        };
        assert!(hf2_pressure(active));
        for h in [
            Default::default(),
            super::super::governor::Hint { demoted_pressure: false, ..active },
            super::super::governor::Hint { mid_trim: false, ..active },
            super::super::governor::Hint { urgent: false, ..active },
            super::super::governor::Hint { recovering: true, ..active },
        ] { assert!(!hf2_pressure(h)); }
    }

    #[test]
    fn hf2_rest_requires_full_overwrite_and_rechecks_use() {
        let b = Books::default();
        let [a, x, y] = [vec![1, 2], vec![1], vec![2]].map(Turns::of);
        a.written(1);
        x.written(4);
        y.written(2);
        let all = [(1, &a, 8*MIB), (2, &x, MIB), (3, &y, MIB)];
        let scan = |now, left, small, visit, on| {
            b.now.store(now, Relaxed);
            b.scan_pool(all.iter().copied(), left, small, visit, false, false, on)
        };
        let v = Visit::default();
        assert!(scan(9, Short, true, v, true).is_empty());
        y.written(5);
        assert!(scan(8, Short, true, v, true).is_empty());
        assert!(scan(9, Short, true, v, false).is_empty());
        assert!(scan(9, Enough, true, v, true).is_empty());
        assert!(scan(9, Short, false, v, true).is_empty());
        assert!(scan(9, Short, true, Visit { open: 1, ..v }, true).is_empty());
        let picks = scan(9, Short, true, v, true);
        assert_eq!(picks.len(), 1);
        assert_eq!(picks[0].index, 0);
        assert!(picks[0].pressure && !picks[0].handoff && picks[0].valid(&b, &a, Short, true));
        b.went(1, 8*MIB);
        b.made(1, 8*MIB);
        assert!(scan(10, Little, true, v, true).is_empty());
        a.used(b.now());
        assert!(!picks[0].valid(&b, &a, Short, true));
    }

    #[test]
    fn hf2_rest_keeps_existing_batch_priority_and_bounds() {
        let b = Books::default();
        let [a, c, large, writer, old] = [1, 1, 1, 1, 1].map(|p| Turns::of(vec![p]));
        for t in [&a, &c, &large] { t.written(5); }
        writer.written(11);
        old.written(1);
        let mut all = vec![(1, &a, 2*MIB), (2, &c, HF2_MAX), (3, &large, HF2_MAX + 1), (4, &writer, MIB)];
        b.now.store(13, Relaxed);
        let p = b.scan_pool(all.iter().copied(), Short, true, Visit::default(), false, false, true);
        assert_eq!(p.len(), 1);
        assert!(p[0].pressure && p[0].index == 1);
        all.push((5, &old, MOST_BYTES));
        let p = b.scan_pool(all.iter().copied(), Short, true, Visit::default(), false, false, true);
        assert_eq!(p.len(), 1);
        assert!(!p[0].pressure && p[0].index == 4);
    }

    #[test]
    fn private_r5_earlier_retirement_still_requires_a_later_overwrite() {
        let books = Books::default();
        let [a,b,c] = [vec![1],vec![1],vec![2]].map(Turns::of);
        let all = [(1,&a,MIB),(2,&b,MIB),(3,&c,MIB)];
        for t in [&a,&b,&c] { t.written(books.now()); }
        let mut picked = vec![];
        for _ in 0..=first_rest(true, Short) {
            b.written(books.now());
            picked = books.look_with(all.iter().copied(), Short, true);
            if !picked.is_empty() { break; }
        }
        assert_eq!(picked, [0]);
        assert!(books.still_for(&a, Short, true));
        assert!(!books.still(&a));
        a.used(books.now());
        assert!(!books.still_for(&a, Short, true));
        assert_eq!(first_rest(true, Enough), REST);
        assert_eq!(first_rest(false, Little), REST);
    }

    #[test]
    fn only_what_another_one_was_written_over_goes_and_only_while_memory_is_short() {
        let books = Books::default();
        // The second lies on a page of the first, the third on pages of its own, the fourth on a page of the fifth.
        let [first, second, third, fourth, fifth] = [vec![1, 2, 3], vec![3, 4], vec![5, 6], vec![7], vec![7, 8]].map(Turns::of);
        let all = [(1, &first, 8 * MIB), (2, &second, 4 * MIB), (3, &third, 64 * MIB), (4, &fourth, MIB), (5, &fifth, MIB)];
        all.iter().for_each(|a| a.1.written(books.now()));
        // Nobody was written since: all stay, however long.
        assert!(looks(&books, &all, &[], 3 * REST, Little).is_empty());
        // Another goes on being used, and there is room.
        assert!(looks(&books, &all, &[&second], 3 * REST, Enough).is_empty());
        assert_eq!(lock(&books.looked).found.resting, 8 * MIB);
        // And there is none.
        assert_eq!(looks(&books, &all, &[&second], 1, Short), [0]);
        assert!(books.still(&first) && !books.still(&second));
        // It is looked at as a use, too, when it is only read.
        first.used(books.now());
        assert!(!books.still(&first) && looks(&books, &all, &[&second], REST - 1, Little).is_empty());
    }

    #[test]
    fn one_that_comes_back_rests_for_longer_each_time() {
        let books = Books::default();
        let (rare, usual) = (Turns::of(vec![1]), Turns::of(vec![1]));
        let all = [(7, &rare, MIB), (8, &usual, MIB)];
        for back in 0..8 {
            rare.written(books.now());
            assert!(looks(&books, &all, &[&usual], needed(back) - 1, Little).is_empty(), "{back}");
            assert_eq!(looks(&books, &all, &[&usual], 2, Little), [0], "{back}");
            books.went(7, MIB);
            books.made(7, MIB);
            // (Made twice at the same time, or for an object that never went: that is no return.)
            books.made(7, MIB);
            books.made(9, MIB);
        }
        assert_eq!(lock(&books.came)[&7], Came { back: 8, away: false });
        books.gone(7);
        assert!(lock(&books.came).is_empty());
    }

    #[test]
    fn one_that_came_back_stays_until_there_is_little_left() {
        let books = Books::default();
        let [map, once, usual] = [vec![1], vec![1], vec![1]].map(Turns::of);
        let all = [(7, &map, 60 * MIB), (8, &usual, MIB)];
        map.written(books.now());
        assert_eq!(looks(&books, &all, &[&usual], 2 * REST, Short), [0]);
        books.went(7, 60 * MIB);
        // The map opens and closes, again and again, and no memory of its own has to be made.
        books.made(7, 60 * MIB);
        for _ in 0..5 {
            map.written(books.now());
            assert!(looks(&books, &all, &[&usual], 4 * needed(1), Short).is_empty());
        }
        // Nearly nothing is left: it goes too, but behind one that never came back, however small.
        let all = [(7, &map, 60 * MIB), (8, &usual, MIB), (9, &once, MIB)];
        assert_eq!(looks(&books, &all, &[&usual], 1, Little), [2, 0]);
    }

    #[test]
    fn the_largest_go_first_and_not_all_at_once() {
        let books = Books::default();
        let old: Vec<Turns> = (0..60).map(|_| Turns::of(vec![1])).collect();
        let new = Turns::of(vec![1]);
        let bytes = |n: usize| if n == 41 { 200 * MIB } else if n == 7 { 100 * MIB } else { MIB };
        let mut all: Vec<_> = old.iter().enumerate().map(|(n, t)| (n, t, bytes(n))).collect();
        all.push((99, &new, MIB));
        old.iter().for_each(|t| t.written(books.now()));
        // One that is larger than the limit goes alone.
        assert_eq!(looks(&books, &all, &[&new], 2 * REST, Short), [41]);
        all.remove(41);
        let next = looks(&books, &all, &[&new], 1, Short);
        assert_eq!((next[0], next.len()), (7, MOST));
    }
}
