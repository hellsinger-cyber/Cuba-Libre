//! The pipelines of the engine's pipeline objects ([`super::pipelines`] has them by description).
//!
//! The engine draws with an object of its device's; what it described when it created the object was written down then
//! ([`super::device::described`]). An object's address is used again when it is gone, so the description decides: another one at the same address
//! is another pipeline.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use super::ahead::{Drawn, Wanted, may_fade};
use super::compiled::Name;
use super::created;
use super::desc::Pipeline;
use super::fast::Map;
use super::light;
use super::pipelines::{KEPT, Made, Missing, Pipelines};
use super::slow::{self, On};

/// After so many turns what was drawn with in them is written down ([`Drawn::lately`]).
const LATELY: u32 = 120;

/// From this many microseconds on that a draw stood for a pipeline, the next start makes that one before the others.
const STOOD: u64 = 2_000;

/// Puts the pipelines that draws stood for in front of the others, the longest wait first; the rest keep their order. (The next start makes them in that
/// order, and may have no room for all.)
fn prioritize(names: &mut [Name], waits: &Map<Name, u64>) {
    // (Sorting keeps the order of equals.)
    names.sort_by_key(|name| std::cmp::Reverse(waits.get(name).copied().unwrap_or(0)));
}

// Keep only the longest confirmed first-use stalls across reporting periods of
// this run. The ordinary history format is unchanged and no file is opened here.
fn keep_long_waits(names: &mut Vec<Name>, waits: &Map<Name, u64>) -> Vec<(Name, u64)> {
    let mut slow: Vec<_> = waits.iter().filter(|(_, us)| **us >= 50_000).map(|(&n, &us)| (n, us)).collect();
    slow.sort_unstable_by_key(|&(n, us)| (std::cmp::Reverse(us), n));
    slow.truncate(16);
    for &(n, _) in &slow {
        if !names.contains(&n) { names.push(n); }
    }
    prioritize(names, waits);
    slow
}

/// What the engine's object stands for.
pub(crate) struct Program {
    pub(super) hf6_tags: u64,
    of: Pipeline,
    /// The engine's words for it.
    words: Arc<[u8]>,
    /// As drawn as a rule, and the form that leaves out pixels of each four ([`super::engine::quad_pixels`]).
    whole: Arc<Made>,
    quad: OnceLock<Arc<Made>>,
    hair: OnceLock<Arc<Made>>,
    pub(crate) samples: u32,
    pub(crate) sample_mask: u32,
    /// Which of the passes a player can leave out it is of ([`light::part_of`]).
    light: u8,
    /// What of ours follows it while rays find nothing.
    pub(crate) role: Option<super::recorder::estimate::Role>,
}

/// The words the engine described an object with.
pub(crate) type Describe = Box<dyn Fn(usize) -> Option<Arc<[u8]>> + Send + Sync>;

type Known = (Arc<[u8]>, Option<Arc<Program>>);

// R13, inspired by Ememas07 RC3 programs.rs (GPL-3.0-or-later). A recorder
// retains at most 64 descriptions until the end of its segment. Identity must
// include the immutable Arc, since the engine reuses object addresses.
fn object_set(object: usize) -> usize {
    ((object >> 4) ^ (object >> 10) ^ (object >> 17) ^ object) & 7
}

pub(super) struct Recent<T> {
    buckets: [Vec<(usize, Arc<[u8]>, T)>; 8],
    hits: u64,
    enabled: bool,
}

impl<T: Clone> Recent<T> {
    pub(super) fn new() -> Self {
        Self { buckets: Default::default(), hits: 0, enabled: super::dlss_inputs::says("TEQUILA_R13_LOOKUP") }
    }

    fn lookup(&mut self, object: usize, words: &Arc<[u8]>, get: impl FnOnce() -> Option<T>) -> Option<T> {
        if !self.enabled { return get() }
        let set = &mut self.buckets[object_set(object)];
        if let Some(i) = set.iter().position(|v| v.0 == object) {
            if Arc::ptr_eq(&set[i].1, words) {
                self.hits += 1;
                set.swap(0, i);
                return Some(set[0].2.clone());
            }
            set.swap_remove(i);
        }
        let p = get()?;
        if set.len() == 8 { set.pop(); }
        set.insert(0, (object, words.clone(), p.clone()));
        Some(p)
    }

    pub(super) fn clear(&mut self, counts: &Counts) {
        if self.hits != 0 { counts.recent.fetch_add(std::mem::take(&mut self.hits), Relaxed); }
        for set in &mut self.buckets { set.clear(); }
    }
}

pub(crate) struct Programs {
    pub(crate) pipelines: Pipelines,
    describe: Describe,
    by_object: [RwLock<Map<usize, Known>>; 8],
    /// Compute programs in another form than the engine's own, by hash and form ([`super::raw`], [`super::raw_shadows`]).
    seconds: Map<(u64, u8), (Pipeline, Arc<Made>)>,
    /// Draws wait this long for a pipeline that is not made yet; then they are left out.
    wait: Duration,
    /// The list of what is drawn with, for the next start.
    drawn: Option<Drawn>,
    /// The longest a draw stood for each, since the last such list ([`prioritize`]).
    stood: Mutex<Map<Name, u64>>,
    pub(crate) counts: Counts,
    failed: Mutex<Vec<String>>,
}

#[derive(Default)]
pub(crate) struct Counts {
    objects: AtomicU64,
    recent: AtomicU64,
    /// Objects nobody described, or whose description says something new.
    unknown: AtomicU64,
    /// Draws and dispatches left out because their pipeline was not there yet, and because there never will be one.
    pub(crate) late: AtomicU64,
    pub(crate) without: AtomicU64,
    waited_us: AtomicU64,
    /// Threads whose draw waits now.
    standing: AtomicU64,
}

impl Program {
    /// Its programs' hashes: compute, vertex, pixel.
    pub(super) fn hashes(&self) -> [Option<u64>; 3] {
        [self.of.compute, self.of.vertex, self.of.pixel]
    }

    /// Its mesh program's hash.
    pub(super) fn mesh(&self) -> Option<u64> {
        self.of.mesh
    }

    /// Whether that is its pipeline as it is drawn as a rule.
    pub(super) fn is_usual(&self, made: &Made) -> bool {
        std::ptr::eq(&*self.whole, made)
    }

    /// Its programs' hashes, for people.
    pub(crate) fn names(&self) -> String {
        let of = &self.of;
        let mut names: Vec<String> = Vec::new();
        for (stage, hash) in [("cs", of.compute), ("ms", of.mesh), ("vs", of.vertex), ("ps", of.pixel)] {
            names.extend(hash.map(|h| format!("{stage}={h:016x}")));
        }
        names.join(" ")
    }
}

impl Programs {
    pub(crate) fn new(pipelines: Pipelines, describe: Describe, wait: Duration) -> Programs {
        Programs {
            pipelines,
            describe,
            by_object: Default::default(),
            seconds: Map::default(),
            wait,
            drawn: None,
            stood: Mutex::default(),
            counts: Counts::default(),
            failed: Mutex::default(),
        }
    }

    /// Writes down from now on what is drawn with.
    pub(crate) fn noted_in(self, drawn: Option<Drawn>) -> Programs {
        Programs { drawn, ..self }
    }

    /// Has these compute programs in these forms besides, by hash and form: they are made from here on.
    pub(crate) fn with_seconds(mut self, all: &[(u64, u8)]) -> Programs {
        self.seconds = all
            .iter()
            .map(|&(hash, form)| {
                let of = Pipeline::compute(hash, form);
                let made = self.pipelines.prepare(&of, false);
                ((hash, form), (of, made))
            })
            .collect();
        self
    }

    /// The pipeline of one of those, if it is there now. (Nobody waits for it: there is the usual form.)
    pub(super) fn second(&self, hash: u64, form: u8) -> Option<&Arc<Made>> {
        let (of, made) = self.seconds.get(&(hash, form))?;
        if self.pipelines.want(made) {
            return Some(made);
        }
        match made.failed() {
            Some(why) => self.say(why),
            // (It may have gone because nobody wanted it for long.)
            None => drop(self.pipelines.get(of, false)),
        }
        None
    }

    /// The pipeline of a draw with the title's own programs where the usual ones are ours, if it is there now ([`super::recorder::prove`]).
    pub(super) fn titles(&self, p: &Program) -> Option<Arc<Made>> {
        let made = self.pipelines.get(&Pipeline { form: super::pack::TITLES, ..p.of.clone() }, false);
        if let Some(why) = made.failed() {
            self.say(why);
        }
        self.pipelines.want(&made).then_some(made)
    }

    /// Makes what was drawn with in earlier runs, the first of `before` first, and leaves room for what is new. (Behind what a draw waits for.)
    /// `there`: so many were asked for this way already. Returned: how many are now.
    pub(crate) fn ahead(&self, before: &[Wanted], there: usize) -> usize {
        let room = (self.pipelines.most() * 3 / 4).saturating_sub(there);
        before.iter().take(room).for_each(|(of, quad)| drop(self.pipelines.prepare(of, *quad)));
        there + before.len().min(room)
    }

    /// The engine has just created what no list knows ([`super::met`]): made now, not when a draw stands still for it.
    pub(crate) fn soon(&self, of: &Pipeline) {
        drop(self.pipelines.prepare(of, false));
        if self.pipelines.most() > KEPT && may_fade(of) {
            drop(self.pipelines.prepare(of, true));
        }
        let named = [("compute", of.compute), ("mesh", of.mesh), ("vertex", of.vertex), ("pixel", of.pixel)];
        let named: Vec<_> = named.iter().filter_map(|(stage, hash)| hash.map(|h| format!("{stage} {h:016x}"))).collect();
        tracing::info!("PC renderer: a pipeline no list has is made as soon as it was created: {}", named.join(" with "));
    }

    /// Compiles those of `all` that are not kept on disk yet, on as many threads as there are, and returns when they are there: how many that were. The
    /// engine wants its compute programs one after the other while it enters the world, and stands still for each: with nothing prepared before play
    /// that took minutes, three seconds for each large one, on one thread.
    pub(crate) fn at_once(&self, all: &[Pipeline]) -> usize {
        let missing = |of: &&Pipeline| self.pipelines.missing(of, false).is_ok_and(|(m, _)| !matches!(m, Missing::Nothing | Missing::Never));
        let mut some: Vec<&Pipeline> = all.iter().filter(missing).collect();
        if some.is_empty() {
            return 0;
        }
        // (The largest first, or the last of them would keep everybody waiting for one thread.)
        some.sort_by_cached_key(|of| std::cmp::Reverse(self.pipelines.work(of)));
        self.pipelines.hurry(true);
        let made: Vec<_> = some.iter().map(|of| self.pipelines.prepare(of, false)).collect();
        made.iter().for_each(|m| _ = m.wait(Duration::from_secs(600)));
        self.pipelines.hurry(false);
        made.len()
    }

    /// Has the driver compile what is in this PC's own list ([`super::met`]) and not kept yet: some pipelines more after each run. How many that were.
    pub(crate) fn keep(&self, all: &[Pipeline]) -> usize {
        all.iter().filter(|of| self.pipelines.keep(of, false) == Ok(true)).count()
    }

    /// A turn of the pipelines is over ([`Pipelines::turn`]). Now and then it is written down what was drawn with lately.
    ///
    /// # Safety
    /// As there.
    pub(crate) unsafe fn turn(&self, through: &dyn Fn(Instant) -> bool) {
        // SAFETY: the caller's.
        let now = unsafe { self.pipelines.turn(through) };
        if now.is_multiple_of(LATELY)
            && let Some(d) = &self.drawn
        {
            let mut names = self.pipelines.wanted_since(now - LATELY);
            let stood = std::mem::take(&mut *self.stood.lock().unwrap_or_else(|e| e.into_inner()));
            if !stood.is_empty() {
                let slow = keep_long_waits(&mut names, &stood);
                if !slow.is_empty() {
                    let mut next = self.stood.lock().unwrap_or_else(|e| e.into_inner());
                    for (name, us) in slow {
                        let longest = next.entry(name).or_default();
                        *longest = (*longest).max(us);
                    }
                }
            }
            d.lately(&names);
        }
    }

    fn note(&self, of: &Pipeline, quad: bool, words: &[u8]) {
        if let Some(d) = &self.drawn {
            d.note(of, quad, words);
        }
    }

    /// What an API object of the engine's draws with. `None`: nobody knows it.
    #[cfg(test)]
    pub(crate) fn of(&self, object: usize) -> Option<Arc<Program>> {
        self.described(object, (self.describe)(object)?)
    }

    pub(super) fn recent(&self, object: usize, recent: &mut Recent<Arc<Program>>) -> Option<Arc<Program>> {
        let words = (self.describe)(object)?;
        recent.lookup(object, &words, || self.described(object, words.clone()))
    }

    fn described(&self, object: usize, words: Arc<[u8]>) -> Option<Arc<Program>> {
        if let Some((w, p)) = self.by_object[object_set(object)].read().unwrap_or_else(|e| e.into_inner()).get(&object)
            && Arc::ptr_eq(w, &words)
        {
            return p.clone();
        }
        let program = match created::pipeline(&words) {
            Ok(of) => {
                let whole = self.pipelines.get(&of, false);
                // What is drawn whole now fades sooner or later: its form for that is there by then, and nobody waits for it. (On a PC with memory enough:
                // there are two states of it then.)
                if self.pipelines.most() > KEPT && may_fade(&of) {
                    let _ = self.pipelines.prepare_priority(&of, true);
                }
                self.note(&of, false, &words);
                let (samples, sample_mask) = of.graphics.as_ref().map_or((1, 1), |g| (g.samples.Count.max(1), g.sample_mask));
                self.counts.objects.fetch_add(1, Relaxed);
                let light = light::part_of(&of);
                Some(Arc::new(Program { hf6_tags: super::clock::hf6_tags(&of), light, role: super::recorder::estimate::role_of(&of), of, words: words.clone(), whole, quad: OnceLock::new(), hair: OnceLock::new(), samples, sample_mask }))
            }
            Err(why) => {
                self.counts.unknown.fetch_add(1, Relaxed);
                self.say(&format!("a pipeline's description: {why}"));
                None
            }
        };
        self.by_object[object_set(object)].write().unwrap_or_else(|e| e.into_inner()).insert(object, (words, program.clone()));
        program
    }

    /// The pipeline to draw with now. `None`: not yet, or never (counted), or the player wants none of it.
    pub(crate) fn ready<'a>(&self, p: &'a Program, quad: bool) -> Option<&'a Arc<Made>> {
        if light::left_out(p.light) {
            return None;
        }
        // Only the two matching stages may change. The stock PSO remains
        // live during compilation, on a driver refusal or after switching away.
        if !quad && p.of.form == 0
            && (p.of.vertex == Some(super::pack::STRANDS) || p.of.pixel == Some(super::pack::HAIR_BLUR))
            && self.pipelines.has_hair_pair() && super::upscaler::who() == super::upscaler::Who::Dlss
        {
            let alternative = || Pipeline { form: super::pack::FINE_HAIR, ..p.of.clone() };
            let fine = p.hair.get_or_init(|| self.pipelines.prepare_priority(&alternative(), false));
            if self.pipelines.want(fine) { return Some(fine); }
            if fine.failed().is_none() {
                drop(self.pipelines.prepare_priority(&alternative(), false));
            }
        }
        let with_mask = || {
            self.note(&p.of, true, &p.words);
            self.pipelines.get(&p.of, true)
        };
        let made = if quad { p.quad.get_or_init(with_mask) } else { &p.whole };
        if self.pipelines.want(made) {
            return Some(made);
        }
        if let Some(why) = made.failed() {
            self.counts.without.fetch_add(1, Relaxed);
            self.say(why);
            return None;
        }
        // (It may only have been asked for ahead of its time, or its state went because nobody wanted it for long: now it is wanted.)
        let _ = self.pipelines.get(&p.of, quad);
        let began = Instant::now();
        self.counts.standing.fetch_add(1, Relaxed);
        let there = !self.wait.is_zero() && made.comes(self.wait);
        self.counts.standing.fetch_sub(1, Relaxed);
        let stood = began.elapsed();
        self.counts.waited_us.fetch_add(stood.as_micros() as u64, Relaxed);
        slow::spent(On::Programs, stood);
        if there
            && stood.as_micros() as u64 >= STOOD
            && self.drawn.is_some()
            && let Ok(mut all) = self.stood.try_lock()
        {
            let longest = all.entry(super::ahead::name_of(&p.of, quad)).or_default();
            *longest = (*longest).max(stood.as_micros() as u64);
        }
        if !there {
            // (Whoever asks only once would else never hear why.)
            made.failed().inspect(|why| self.say(why));
            if let Some(of) = made.stuck() {
                self.say(&format!("{of}: the driver has been compiling it for more than half a minute; what it draws is left out until it is there"));
            }
            self.counts.late.fetch_add(1, Relaxed);
        }
        there.then_some(made)
    }

    fn say(&self, why: &str) {
        let mut f = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        if f.len() < 40 && !f.iter().any(|w| w == why) {
            tracing::warn!(why, "PC renderer: a pipeline that will not draw");
            f.push(why.to_owned());
        }
    }

    pub(crate) fn waiting(&self) -> u64 {
        self.pipelines.stats().waiting
    }

    /// F9 subtracts those being made from the outstanding count to get the queue.
    pub(super) fn pipelines_are(&self) -> [u64; 3] {
        self.pipelines.stats().for_panel()
    }

    /// How draws wait, for the player ([`crate::panels::building`]).
    pub(super) fn waits(&self) -> crate::panels::building::Counts {
        let s = self.pipelines.stats();
        let [standing, waited] = [&self.counts.standing, &self.counts.waited_us].map(|n| n.load(Relaxed));
        crate::panels::building::Counts { standing, waited, compiled: s.made.saturating_sub(s.from_disk), loaded: s.from_disk }
    }

    /// Draws left out until their pipeline was there, and pipelines made.
    pub(super) fn late(&self) -> u64 {
        self.counts.late.load(Relaxed)
    }

    pub(super) fn made(&self) -> u64 {
        self.pipelines.stats().made
    }

    pub(crate) fn line(&self) -> String {
        let (c, s) = (&self.counts, self.pipelines.stats());
        let n = |v: &AtomicU64| v.load(Relaxed);
        format!(
            "pipelines: {} objects of the engine's ({} not understood), {} made in {:.0} ms of threads (longest {:.0} ms), {} of them from disk in {:.0} ms, {} gone again ({} \
             may stay), {} waiting, {} failed; \
             {} draws left out until theirs is there, {} for good; waited {} ms; {} root signatures; {}; {} drawn with so far, in all runs; {} begun ahead and then waited for; {}; R13 recent_programs={}",
            n(&c.objects),
            n(&c.unknown),
            s.made,
            s.milliseconds,
            s.longest_milliseconds,
            s.from_disk,
            s.from_disk_milliseconds,
            s.gone,
            self.pipelines.most(),
            s.waiting,
            s.failed,
            n(&c.late),
            n(&c.without),
            n(&c.waited_us) / 1000,
            s.signatures,
            self.pipelines.kept(),
            self.drawn.as_ref().map_or(0, Drawn::len),
            s.raised,
            super::meshtrim::line(),
            n(&c.recent),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r13_recent_descriptions_reject_reused_handles_and_reset() {
        let mut c = Recent::<usize>::new();
        c.enabled = true;
        let a: Arc<[u8]> = Arc::from([1u8, 2]);
        let b: Arc<[u8]> = Arc::from([1u8, 2]);
        assert_eq!(c.lookup(4, &a, || Some(8)), Some(8));
        assert_eq!(c.lookup(4, &a, || panic!("hit")), Some(8));
        assert_eq!(c.lookup(4, &b, || None), None);
        assert_eq!(c.lookup(4, &a, || Some(5)), Some(5));
        for n in 10..1100 { assert_eq!(c.lookup(n, &a, || Some(n)), Some(n)); }
        assert!(c.buckets.iter().all(|v| v.len() == 8));
        let counts = Counts::default();
        c.clear(&counts);
        assert_eq!(counts.recent.load(Relaxed), 1);
        assert!(c.buckets.iter().all(Vec::is_empty));
        c.enabled = false;
        assert_eq!(c.lookup(4, &a, || Some(3)), Some(3));
        assert_eq!(c.lookup(4, &a, || None), None);
    }

    #[test]
    fn r11_older_stalls_survive_later_quiet_intervals_with_a_limit() {
        let waits = (1..=24).map(|n| (n, n as u64 * 10_000)).collect();
        let mut names = vec![40, 13, 30, 2];
        let keep = keep_long_waits(&mut names, &waits);
        assert_eq!(keep.len(), 16);
        assert_eq!(keep[0], (24, 240_000));
        assert_eq!(keep[15], (9, 90_000));
        assert_eq!(names.len(), 19);
        assert_eq!(&names[16..], &[2, 40, 30]);
        let mut later = vec![100];
        keep_long_waits(&mut later, &keep.into_iter().collect());
        assert_eq!(&later[..16], &names[..16]);
        assert_eq!(later[16], 100);
    }

    #[test]
    fn what_draws_stood_for_goes_first_and_the_rest_keep_their_order() {
        let waits = [(3, 2500), (5, 7200), (6, 8400), (7, 7200)].into_iter().collect();
        let mut names = [1, 2, 3, 4, 5, 7];
        prioritize(&mut names, &waits);
        assert_eq!(names, [5, 7, 3, 1, 2, 4], "the one that is not in the list is not put in");
        prioritize(&mut names, &Map::default());
        assert_eq!(names, [5, 7, 3, 1, 2, 4]);
    }
}
