//! Puts the renderer together and in the engine's place (`docs/PC_RENDER.md`, "Switches").
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use super::ahead::{Drawn, OFTEN, Wanted, WarmSet, often};
use super::broken::Broken;
use super::card;
use super::compiled::{self, Compiled};
use super::created;
use super::device::{self, Device, Parts};
use super::driver;
use super::engine::Engine;
use super::files::Files;
use super::frames;
use super::handles;
use super::hooks;
use super::met::Met;
use super::objects::Objects;
use super::pace::Pace;
use super::pack::Pack;
use super::pipelines::{Pipelines, kept_here};
use super::slow;
use super::prepare;
use super::programs::Programs;
use super::raw;
use super::raw_shadows;
use super::recorder::Renderer;
use super::sampler_places;
use super::screen::{Asked, Screen};
use super::space::Space;
use super::submit::Submission;
use super::textures::Textures;
use super::views::{Views, Writer};
use crate::panels::building;
use crate::system::window;

/// The buffer of the tables' words: one for every persistent view, twice, and what draws of [`super::space`]'s frames in flight need besides.
const TABLES: u64 = 64 << 20;
/// Threads that make pipelines.
const PIPELINE_THREADS: usize = 8;
/// So many of them on this PC: more help only where a first start has nothing prepared, and all but two sleep otherwise.
fn pipeline_threads() -> usize {
    let processors = std::thread::available_parallelism().map_or(PIPELINE_THREADS, |n| n.get());
    super::pipelines::threads_asked(processors).unwrap_or((processors - processors / 4).max(PIPELINE_THREADS))
}
/// Threads that lay out textures which came whole with their resource.
const LOAD_THREADS: usize = 2;
/// How long a draw waits for its pipeline before it is left out. (Some take the driver five seconds on a processor of their own, and longer beside others.)
const WAIT: Duration = Duration::from_secs(60);
/// A turn of the pipelines ([`Pipelines::turn`]).
const TURN: Duration = Duration::from_secs(1);

/// Where this renderer finds its things.
#[derive(Clone)]
pub struct Places {
    /// The pack with the PC programs ([`super::pack`]). Beside it, with the ending `pipelines`, lies the list of the engine's pipelines.
    pub programs: PathBuf,
    /// The folder for what is kept of pipelines from run to run.
    pub pipelines: PathBuf,
}

/// The folder for what is kept of pipelines (`LARP_PC_RENDER_KEEP=0`: nothing is).
pub(super) fn folder(places: &Places) -> Option<PathBuf> {
    let kept = !std::env::var("LARP_PC_RENDER_KEEP").is_ok_and(|v| v.trim() == "0");
    kept.then(|| places.pipelines.join("pc"))
}

/// The lists of the engine's pipelines: what it was seen to create anywhere, a file beside the pack; what else it created on this PC ([`met`]), also
/// with the renderer before this one. (A few are created only where the game needs them, so no single run knows them all.)
pub(super) fn known(places: &Places) -> Vec<PathBuf> {
    vec![places.programs.with_extension("pipelines"), prepare::own_list(places), places.pipelines.join("created-pipelines.bin")]
}

/// What the driver made of pipelines in earlier runs, and what those drew with. Without a folder, or if somebody else is at its files, the renderer
/// does without: all is compiled at its first use.
pub(super) fn kept(device: &ID3D12Device, queue: &ID3D12CommandQueue, folder: Option<&Path>) -> (Option<Compiled>, Option<Drawn>, Vec<Wanted>) {
    let Some(folder) = folder else { return (None, None, Vec::new()) };
    let say = |why: String| tracing::warn!(why, "PC renderer: pipelines are not kept");
    let compiled = compiled::card(device).and_then(|head| Compiled::open(folder, head));
    let compiled = compiled.and_then(|all| sampler_places::hold(device, queue, folder).map(|()| all)).map_err(say).ok();
    if compiled.is_some() {
        let off = driver::without_its_own(device);
        tracing::info!(off, "PC renderer: compiled pipelines are kept in {}; the driver's own cache", folder.display());
    }
    match Drawn::open(folder) {
        Ok((drawn, before)) => (compiled, Some(drawn), before),
        Err(why) => {
            say(why);
            (compiled, None, Vec::new())
        }
    }
}

/// The pipelines this driver's compiler crashes on, as far as that is known. The log names them.
pub(super) fn broken(device: &ID3D12Device, folder: Option<&Path>) -> Option<Broken> {
    let broken = Broken::open(folder?, &compiled::card(device).ok()?);
    broken.say();
    Some(broken)
}

/// Replaces the engine's graphics functions. On an error the title must not be started: it would draw with half of each.
///
/// # Safety
/// `base` is where the build all of this is for is mapped, for good, and none of its code has run. Behind [`super::card`].
pub unsafe fn install(base: usize, places: &Places) -> Result<(), String> {
    let card::Card { device, graphics, .. } = card::get().ok_or("PC renderer: there is no device")?;
    let device = device.clone();
    let folder = folder(places);
    let began = Instant::now();
    let came = prepare::before_play(&device, places);
    let prepared = came == prepare::Came::Whole;
    let checked = Instant::now();
    let (compiled, drawn, before) = kept(&device, graphics, folder.as_deref());
    let opened = Instant::now();
    let open_pack = || Pack::open(&places.programs).map(|p| p.with_others(std::env::var_os("LARP_PC_RENDER_SWAP").map(Into::into)));
    let mut selected = open_pack()?;
    selected.hf6_normals = super::renewed::normals::choose(&selected);
    let mut pack = Arc::new(selected);
    let mapped = Instant::now();
    super::theirs::says(&pack);
    let most = std::env::var("LARP_PC_RENDER_PIPELINES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or_else(kept_here);
    let evicts = std::env::var("LARP_COLD_PSO_EVICT").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"));
    let make = |p, cache| Pipelines::with(&device, p, pipeline_threads(), cache)
        .map(|set| set.at_most(most).drawn_stay(!evicts).without(broken(&device, folder.as_deref())));
    let mut pipelines = make(pack.clone(), compiled)?;
    if pack.hf6_normals && !super::renewed::normals::preflight(&pipelines) {
        // A driver refusal or timeout keeps the whole old family. The old
        // pipeline workers alone own their disk writer until they exit.
        tracing::warn!("HF6 fallback to original RT programs and triangle positions");
        std::thread::Builder::new().name("hf6-retire".into()).spawn(move || drop(pipelines)).map_err(|e| e.to_string())?;
        pack = Arc::new(open_pack()?);
        pipelines = make(pack.clone(), None)?;
    }
    // SAFETY: install only after the final pack is selected.
    unsafe { raw::install(base, &pack, &device) }?;
    let workers = Instant::now();
    let space = Arc::new(Space::new(&device)?);
    let textures = Arc::new(Textures::new(&device)?);
    let tables = Arc::new(space.near(TABLES)?);
    let files = Files::new(&device)?;
    let views = Views::new(&device, space.clone(), textures.clone(), tables, files.clone())?;
    let viewed = Instant::now();
    // A draw waits for its pipeline. What is left out may never come again: the engine fills tables its lighting divides by once, while it
    // starts, and draws into atlases when something appears.
    let wait = if std::env::var("LARP_PC_RENDER_WAIT").is_ok_and(|v| v.trim() == "0") { Duration::ZERO } else { WAIT };
    let programs = Programs::new(pipelines, Box::new(device::described), wait).noted_in(drawn);
    let seconds = if raw::armed() { raw::forms() } else { Vec::new() };
    let programs = programs.with_seconds(&[seconds, raw_shadows::wanted(), super::recorder::prove::asked(&pack)].concat());
    super::clock::start(&device);
    {
        let space = space.clone();
        super::crash::ask(Box::new(move |va| space.what_is(va)));
    }
    let lists = Arc::new(Submission::new(&device, graphics.clone(), space.mapper().clone())?);
    let screen = Arc::new(Screen::new(&device, lists.queue(0).clone(), textures.clone(), Box::new(Asked), |_| window::handle(), crate::panels::over)?);
    // SAFETY: the caller's.
    let engine = unsafe { Engine::at(base) };
    let met = Arc::new(Met::new(pack.clone()));
    let made: &'static Device = Box::leak(Device::new(Parts {
        objects: Objects::new(lists.clone(), screen.clone(), base),
        writer: Writer::new(views.clone(), engine.views),
        files: files.clone(),
        hears: views.clone(),
        met: met.clone(),
        // SAFETY: as above.
        memory: unsafe { crate::system::allocator(base) },
        pace: Pace::new(frames::most, frames::begins),
    }));
    super::libraries::device_is(made.address());
    let r = Arc::new(Renderer::new(&device, engine, space, textures, views.clone(), programs, lists.clone())?);
    let ms = |t: Duration| t.as_millis() as u64;
    tracing::info!(prepared, check_ms = ms(checked - began), cache_ms = ms(opened - checked), pack_ms = ms(mapped - opened),
        pipelines_ms = ms(workers - mapped), memory_views_ms = ms(viewed - workers), device_renderer_ms = ms(viewed.elapsed()),
        "loading: renderer setup on startup thread");
    let thread = |name: String, f: Box<dyn FnOnce() + Send>| {
        std::thread::Builder::new().name(name).spawn(f).map(drop).map_err(|e| format!("PC renderer: a thread: {e}"))
    };
    {
        let f = files.clone();
        thread("pc-files".into(), Box::new(move || f.work()))?;
    }
    for i in 0..LOAD_THREADS {
        let f = files.clone();
        thread(format!("pc-loads-{i}"), Box::new(move || f.work_loads()))?;
    }
    // (The functions in place of its streaming name textures by handles, and write views of them without the device.)
    if !handles::answer(files, Writer::new(views, r.engine.views)) {
        return Err("PC renderer: it is there already".into());
    }
    let descriptions = Arc::new(known(places).into_iter().map(created::List::new).collect::<Vec<_>>());
    if let Some(folder) = folder {
        let (known, r) = (descriptions.clone(), r.clone());
        thread("pc-met".into(), Box::new(move || met.work(&folder, known, &|of| r.programs.soon(of))))?;
    }
    {
        let l = lists.clone();
        thread("pc-landed".into(), Box::new(move || l.work()))?;
        let l = lists.clone();
        thread("pc-lists".into(), Box::new(move || l.make_ready()))?;
    }
    {
        let (r, mapper) = (r.clone(), r.space.mapper().clone());
        thread("pc-memory".into(), Box::new(move || r.space.work()))?;
        thread("pc-mapping".into(), Box::new(move || mapper.work()))?;
    }
    {
        let (r, lists) = (r.clone(), lists.clone());
        let mut tell = std::env::var("LARP_PC_RENDER_LEARN").is_ok_and(|v| v.trim() == "0").then(|| device.clone());
        let turns = move || {
            let (mut driver_last, mut driver_threads) = (None, Default::default());
            let (mut stall, mut paging) = (slow::Stall::asked(Instant::now()), slow::Paging::new(Instant::now()));
            for turn in 0u64.. {
                std::thread::sleep(TURN);
                if turn.is_multiple_of(5) {
                    driver::look(&mut driver_last);
                    driver::aside(&mut driver_threads);
                }
                if let Some(Err(why)) = tell.as_ref().map(driver::learnt_nothing) {
                    tracing::warn!(why, "PC renderer: the driver goes on learning");
                    tell = None;
                }
                let more = || {
                    let [used, room] = card::memory_used().unwrap_or_default().map(|bytes| bytes >> 20);
                    format!("{} pipelines are waited for, the card has {used} of {room} MiB", r.programs.waiting())
                };
                if let Some(line) = stall.look(super::frames::now(), Instant::now(), more) {
                    tracing::warn!("PC renderer: {line}");
                }
                if paging.room(super::frames::now(), slow::card_holds()) {
                    super::files_card::empties();
                    tracing::warn!("PC renderer: the card has taken nothing for some seconds; what of its memory nobody has goes back");
                }
                // SAFETY: a draw has a pipeline in its list, or is through with it, within microseconds; or the title stands still for good.
                unsafe { r.programs.turn(&|when| lists.through(when)) };
                // One completion check per maintenance tick, including after a fallback.
                let cutoff = Instant::now() - super::dlss::GONE;
                if lists.through(cutoff) {
                    super::dlss::sweep(cutoff);
                    super::rr::sweep(cutoff);
                }
            }
        };
        thread("pc-pipelines".into(), Box::new(turns))?;
    }
    {
        let r = r.clone();
        let build = blake3::Hash::from_hex(crate::title::BUILD).ok();
        // SAFETY: the engine's own time of its last frame, eight bytes at an address of eight's multiple, there as long as the program is. It is only
        // ever stored to and compared.
        let beats = build.and_then(|build| larp_loader::watchdog_heartbeat(base, &build)).map(|at| unsafe { &*(at as *const AtomicU64) });
        let turns = move || {
            let mut since = None;
            let mut paging = slow::Paging::new(Instant::now());
            building::turns(&mut || {
                since = beats.and_then(|beats| alive(beats, r.programs.waiting(), since));
                if let Some(beats) = beats
                    && paging.gets_on(super::frames::now(), Instant::now(), slow::card_holds())
                {
                    beats.fetch_add(1, Ordering::Relaxed);
                }
                r.programs.waits()
            })
        };
        thread("pc-alive".into(), Box::new(turns))?;
    }
    let (scheduled, queued) = std::sync::mpsc::channel();
    {
        let (r, own, places) = (r.clone(), prepare::own_list(places), places.clone());
        let ahead = move || {
            let began = Instant::now();
            let compute = if prepared { 0 } else { r.programs.at_once(&prepare::alone(&pack)) };
            tracing::info!(prepared, compute, ms = ms(began.elapsed()), "pc-ahead: compute check and wait");
            if compute > 0 {
                tracing::info!("PC renderer: {compute} compute programs were not compiled before play: they are now, after {:.1} s", began.elapsed().as_secs_f64());
            }
            let mut before = before;
            let room = r.programs.pipelines.most() * 3 / 4;
            let first = super::ahead::prioritize(&mut before, room, include_str!("private_priority.txt"));
            let protect = prepared && !std::env::var("TEQUILA_R11_PSO").is_ok_and(|v| v.trim() == "0");
            let recent = protect && !std::env::var("TEQUILA_R12_PSO").is_ok_and(|v| v.trim() == "0");
            let set = if !recent {
                WarmSet::R11
            } else if std::env::var("TEQUILA_R13_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::R12
            } else if std::env::var("TEQUILA_R14_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::R13
            } else if std::env::var("TEQUILA_R16_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::R14
            } else if std::env::var("TEQUILA_R18_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::R16
            } else if std::env::var("TEQUILA_R19_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::R18
            } else if std::env::var("TEQUILA_R21_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::R19
            } else if std::env::var("CUBA_LIBRE_V11_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::R21
            } else if std::env::var("CUBA_LIBRE_V16_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::Cuba11
            } else if std::env::var("CUBA_LIBRE_V18_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::Cuba16
            } else if std::env::var("CUBA_LIBRE_V20_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::Cuba18
            } else if std::env::var("CUBA_LIBRE_V21_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::Cuba20
            } else if std::env::var("CUBA_LIBRE_V24_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::Cuba21
            } else if std::env::var("CUBA_LIBRE_V25_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::Cuba24
            } else if std::env::var("CUBA_LIBRE_V29_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::Cuba25
            } else if std::env::var("CUBA_V34_PSO").is_ok_and(|v| v.trim() == "0") {
                WarmSet::Cuba29
            } else {
                WarmSet::Cuba34
            };
            let cached = |p: &super::desc::Pipeline, quad| r.programs.pipelines.cached_for_start(p, quad);
            let (protected, recovered) = if protect {
                let all = descriptions.iter().filter_map(|list| list.get().ok()).flatten();
                super::ahead::protect(&mut before, room, all, set, cached)
            } else { (0, 0) };
            let v35_enabled = recent && set == WarmSet::Cuba34 && before.len() >= room
                && !std::env::var("CUBA_V35_PSO").is_ok_and(|v| v.trim() == "0");
            let host = v35_enabled.then(v35_host).flatten();
            let memory = if recent { card::memory_used() } else { None };
            let v35_limit = v35_capacity(v35_enabled, r.programs.pipelines.most(), host, memory);
            let v35_selected = if v35_limit > 0 {
                super::ahead::v35_promote(&mut before[protected..], cached)
            } else { 0 };
            let v37_enabled = recent && set == WarmSet::Cuba34
                && !std::env::var("CUBA_V37_PSO").is_ok_and(|v| v.trim() == "0");
            let v37_prefix = protected + v35_selected;
            let (v37_rank, v37_selected) = if v37_enabled {
                super::ahead::v37_promote(&mut before, v37_prefix, room, cached)
            } else { (0, 0) };
            tracing::info!(v37_enabled, v37_rank, v37_selected, v37_prefix, "Cuba Libre 3.7: cached mission PSO");
            let v39_enabled = recent && set == WarmSet::Cuba34
                && !std::env::var("CUBA_V39_PSO").is_ok_and(|v| v.trim() == "0");
            let v39_prefix = v37_prefix + v37_selected;
            let (v39_rank, v39_selected) = if v39_enabled {
                super::ahead::v39_promote(&mut before, v39_prefix, room, cached)
            } else { (0, 0) };
            tracing::info!(v39_enabled, v39_rank, v39_selected, v39_prefix, "Cuba Libre 3.9: cached 1440p draw");
            let v42_enabled = recent && set == WarmSet::Cuba34
                && !std::env::var("CUBA_V42_PSO").is_ok_and(|v| v.trim() == "0");
            let v42_prefix = v39_prefix + v39_selected;
            let (v42_ranks, v42_selected) = if v42_enabled {
                super::ahead::v42_promote(&mut before, v42_prefix, room, super::ahead::V42_DRAW,
                    |p, q| r.programs.pipelines.cached_id_for_start(p, q))
            } else { ([0, 0], 0) };
            tracing::info!(v42_enabled, ?v42_ranks, v42_selected, v42_prefix, "Cuba Libre 4.2: cached draw restores");
            let selected = &before[..protected];
            let v24_selected = super::ahead::v24_selected(selected);
            let v25_selected = super::ahead::v25_selected(selected);
            let v29_selected = super::ahead::v29_selected(selected);
            let v34_selected = super::ahead::v34_selected(selected);
            tracing::info!(first, protected, recovered, room, recent, ?set, v24_selected, v25_selected, v29_selected, v34_selected, "Cuba Libre 2.1: prioritized cached pipelines");
            let tail = if recent {
                super::ahead::tail_size(before.len(), room, memory)
            } else { 0 };
            // Same quota and deadline. Keep the previous protected work and
            // reserved frequent tail intact, even with a small custom limit.
            let v43_enabled = recent && set == WarmSet::Cuba34
                && !std::env::var("CUBA_V43_PSO").is_ok_and(|v| v.trim() == "0");
            let v43_prefix = v42_prefix + v42_selected;
            let (v43_ranks, v43_selected) = if v43_enabled {
                super::ahead::v43_promote(&mut before, v43_prefix, room - tail, &super::ahead::V43_WAITS,
                    |p, q| r.programs.pipelines.cached_id_for_start(p, q))
            } else { ([0; super::ahead::V43_WAITS.len()], 0) };
            tracing::info!(v43_enabled, ?v43_ranks, v43_selected, v43_prefix, "Cuba Libre 4.3: cached draw restores");
            let v44_enabled = recent && set == WarmSet::Cuba34
                && !std::env::var("CUBA_V44_PSO").is_ok_and(|v| v.trim() == "0");
            let v44_prefix = v43_prefix + v43_selected;
            let (v44_ranks, v44_selected) = if v44_enabled {
                super::ahead::v44_promote(&mut before, v44_prefix, room - tail, &super::ahead::V44_WAITS,
                    |p, q| r.programs.pipelines.cached_id_for_start(p, q))
            } else { ([0; super::ahead::V44_WAITS.len()], 0) };
            let v44_outside = v44_ranks.iter().filter(|&&n| n > room - tail).count();
            tracing::info!(v44_enabled, ?v44_ranks, v44_selected, v44_prefix, v44_outside, "Cuba Libre 4.4: cached draw restores");
            let hf3_enabled = recent && set == WarmSet::Cuba34
                && !std::env::var("CUBA_HF3_PSO").is_ok_and(|v| v.trim() == "0");
            let hf3_prefix = v44_prefix + v44_selected;
            let (hf3_ranks, hf3_selected, hf3_catalog) = if hf3_enabled {
                let all = descriptions.iter().filter_map(|list| list.get().ok()).flatten();
                super::ahead::hf3_restore(&mut before, hf3_prefix, room - tail, all, &super::ahead::HF3_WAITS,
                    |p, q| r.programs.pipelines.cached_id_for_start(p, q))
            } else { ([0; super::ahead::HF3_WAITS.len()], 0, 0) };
            let hf3_outside = hf3_ranks.iter().filter(|&&n| n > room - tail).count();
            tracing::info!(hf3_enabled, hf3_prefix, hf3_selected, hf3_catalog, hf3_outside, ?hf3_ranks,
                "Cuba Libre HF3: cached pipeline priorities");
            let hf5_enabled = recent && set == WarmSet::Cuba34
                && !std::env::var("CUBA_HF5_PSO").is_ok_and(|v| v.trim() == "0");
            let hf5_prefix = hf3_prefix + hf3_selected;
            let (hf5_ranks, hf5_selected, hf5_catalog) = if hf5_enabled {
                let all = descriptions.iter().filter_map(|list| list.get().ok()).flatten();
                super::ahead::hf3_restore(&mut before, hf5_prefix, room - tail, all, &super::ahead::HF5_WAITS,
                    |p, q| r.programs.pipelines.cached_id_for_start(p, q))
            } else { ([0; super::ahead::HF5_WAITS.len()], 0, 0) };
            let hf5_outside = hf5_ranks.iter().filter(|&&n| n > room - tail).count();
            tracing::info!(hf5_enabled, hf5_prefix, hf5_selected, hf5_catalog, hf5_outside, ?hf5_ranks,
                "Cuba Libre HF5: cached pipeline priorities");
            let there = r.programs.ahead(&before[..before.len().min(room - tail)], 0);
            match driver::wake(&device) {
                Ok(took) => tracing::info!("PC renderer: the driver's compiler is awake after {:.0} ms", took.as_secs_f64() * 1000.0),
                Err(why) => tracing::warn!(why, "PC renderer: the driver's compiler was not woken"),
            }
            // What is often drawn with and this PC has not yet: from disk now, not in the middle of a drive.
            let lookup = Instant::now();
            let all = descriptions.iter().filter_map(|list| list.get().ok()).flatten();
            let others = often(OFTEN, all, &before);
            tracing::info!(ms = lookup.elapsed().as_millis() as u64, "pc-ahead: looked up frequent pipelines");
            let mut extension = (Vec::new(), 0);
            let (now, common) = if tail == 0 {
                let now = r.programs.ahead(&others, there);
                (now, now - there)
            } else {
                let (batch, common) = super::ahead::frequent_tail(&before[there..room], &others, set, |p| cached(p, false));
                let now = r.programs.ahead(&batch, there);
                if v35_limit > 0 {
                    extension = super::ahead::v35_extension(&before[there..], &batch, v35_limit, cached);
                }
                (now, common)
            };
            let (extra, v35_misses) = extension;
            tracing::info!(v35_enabled, v35_limit, v35_selected, v35_misses, v35_hits=extra.len(),
                v35_local=before.len(), v35_host_mib=?host.map(|a| a.map(|n| n >> 20)),
                "Cuba Libre 3.5: cached history plan");
            let _ = scheduled.send(extra);
            let local = now - common;
            tracing::info!("PC renderer: {local} pipelines of earlier runs are made ahead, and {common} of {} that are often drawn with", others.len());
            let new = descriptions.iter().find(|l| l.path == own).and_then(|l| l.get().ok()).map_or(0, |all| r.programs.keep(all));
            if new > 0 {
                tracing::info!("PC renderer: {new} pipelines the last runs met are compiled and kept");
            }
            drop(descriptions);
            if prepared { super::smooth::warm_water(&device); }
            if prepare::has_rest(came) {
                prepare::beside_play(&device, &places, &pack, &r.programs.pipelines, before);
            }
        };
        thread("pc-ahead".into(), Box::new(ahead))?;
    }
    if prepared { warm_cached(&r.programs.pipelines, queued); }
    super::looks::start().map_err(|e| format!("PC renderer: a thread: {e}"))?;
    // SAFETY: as above, and no code of the title runs yet.
    unsafe { hooks::install(base, r, lists, screen, made) }.map_err(|e| format!("PC renderer: {e}"))?;
    tracing::info!("PC renderer: it is in the engine's place");
    Ok(())
}

// Keep the regular three-quarter queue first. Additional restores are only
// for a full local history and leave at least one eighth of PSO slots free.
// Allow for firmware reservations on a 32 GiB PC. Commit is a separate
// constraint, including when Windows has a small or disabled paging file.
fn v35_host() -> Option<[u64; 3]> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: this API fills a caller-owned plain structure of the specified size.
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut m) != 0).then_some([m.ullTotalPhys, m.ullAvailPhys, m.ullAvailPageFile])
    }
}

fn v35_capacity(enabled: bool, most: usize, host: Option<[u64; 3]>, vram: Option<[u64; 2]>) -> usize {
    if enabled && most >= 8192
        && host.is_some_and(|[total, free, commit]| total >= 30 << 30 && free >= 8 << 30 && commit >= 10 << 30)
        && vram.is_some_and(|[used, budget]| budget.saturating_sub(used) >= 768 << 20)
    { 768.min(most / 8) } else { 0 }
}

// Only feed the existing workers near the end of the initial queue. Leave
// time for the last batch, and abandon the unsent tail on the first pressure
// signal. No longer deadline or separate wait after the user picks Play Now.
fn v35_batch(waiting: u64, remaining: Duration, capacity: usize) -> Result<usize, &'static str> {
    if remaining < Duration::from_secs(6) { return Err("deadline margin"); }
    if capacity == 0 { return Err("memory pressure"); }
    if waiting > 128 { return Ok(0); }
    Ok(32.min(capacity))
}

// Disk readiness and live D3D12 PSOs are different. Wait only for this process's
// initial queue, before game code runs. No new cache key or second compile list.
fn warm_exit(left: u64, elapsed: Duration, stalled: Duration, limit: Duration) -> Option<&'static str> {
    if left == 0 { Some("ready") }
    else if elapsed >= limit { Some("deadline") }
    else if stalled >= Duration::from_secs(15) { Some("no progress") }
    else { None }
}

// An idle worker queue can still have a disk-validated tail waiting to be
// submitted. Count that tail only for the exit decision, never as active work.
fn hf3_left(waiting: u64, unsent: usize, refill: bool) -> u64 {
    if refill { waiting.saturating_add(unsent as u64) } else { waiting }
}

fn hf3_wait() -> bool {
    use crate::panels::waiting::{self, Wish};
    match waiting::wish() {
        Wish::Wait => true,
        Wish::GoOn => false,
        Wish::End => { waiting::over(); crate::system::gone(0); }
    }
}

fn warm_cached(pipelines: &Pipelines, queued: std::sync::mpsc::Receiver<Vec<Wanted>>) {
    use crate::panels::waiting;
    use std::sync::mpsc::RecvTimeoutError;
    let limit = std::env::var("TEQUILA_R5_WARM_SECONDS").ok()
        .and_then(|v| v.parse::<u64>().ok()).unwrap_or(120).min(180);
    if !hf3_wait() || limit == 0 { return; }
    let hf3_refill = !std::env::var("CUBA_HF3_REFILL").is_ok_and(|v| v.trim() == "0");
    let started = Instant::now();
    let publish = Duration::from_secs(limit.min(4));
    let extra = loop {
        let remaining = publish.saturating_sub(started.elapsed());
        match queued.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(extra) => break extra,
            Err(RecvTimeoutError::Timeout) if started.elapsed() < publish => {
                if !hf3_wait() { return; }
            }
            Err(_) => {
                if hf3_wait() {
                    tracing::warn!("Private R21: cache queue not published in time, continuing asynchronously");
                }
                return;
            }
        }
    };
    let first = pipelines.stats();
    if !hf3_wait() || hf3_left(first.waiting, extra.len(), hf3_refill) == 0 { return; }
    let total = first.made + first.failed + first.waiting;
    if !waiting::warming() { return; }
    pipelines.hurry(true);
    let mut previous = first.made + first.failed;
    let mut v35_queued = 0;
    let mut v35_stop = None;
    let planned = total + extra.len() as u64;
    let mut changed = Instant::now();
    let mut logged = Instant::now();
    tracing::info!(total, left=first.waiting, limit, "Private R21: restoring cached pipelines");
    let reason = loop {
        let s = pipelines.stats();
        let finished = s.made + s.failed;
        if finished > previous { changed = Instant::now(); previous = finished; }
        if !hf3_wait() { break "play now"; }
        let left = hf3_left(s.waiting, extra.len() - v35_queued, hf3_refill && v35_stop.is_none());
        if let Some(reason) = warm_exit(left, started.elapsed(), changed.elapsed(), Duration::from_secs(limit)) {
            break reason;
        }
        if v35_stop.is_none() && v35_queued < extra.len() && s.waiting <= 128 {
            let capacity = v35_capacity(true, pipelines.most(), v35_host(), card::memory_used());
            if !hf3_wait() { break "play now"; }
            let remaining = Duration::from_secs(limit).saturating_sub(started.elapsed());
            match v35_batch(s.waiting, remaining, capacity) {
                Ok(count) => {
                    let end = (v35_queued + count).min(extra.len());
                    for (p, quad) in &extra[v35_queued..end] {
                        drop(pipelines.prepare(p, *quad));
                    }
                    v35_queued = end;
                }
                Err(reason) => {
                    v35_stop = Some(reason);
                    if s.waiting == 0 { break reason; }
                }
            }
        }
        let fraction = finished as f32 / planned as f32;
        waiting::at(fraction.min(0.99), None);
        if logged.elapsed() >= Duration::from_secs(10) {
            tracing::info!(left=s.waiting, restored=s.from_disk, "Private R21: cache warmup progress");
            logged = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    pipelines.hurry(false);
    let end = pipelines.stats();
    tracing::info!(v35_queued, v35_unsent=extra.len() - v35_queued, ?v35_stop, hf3_refill, "Cuba Libre 3.5: cached history queue");
    tracing::info!(reason, left=end.waiting, restored=end.from_disk, failed=end.failed,
        ms=started.elapsed().as_millis() as u64, "Private R21: cache warmup ended");
    waiting::begins();
}

#[cfg(test)]
#[test]
fn private_r5_warmup_is_bounded_and_can_finish_early() {
    let sec = Duration::from_secs;
    assert_eq!(warm_exit(6144, sec(2), sec(2), sec(120)), None);
    assert_eq!(warm_exit(0, sec(12), sec(0), sec(120)), Some("ready"));
    assert_eq!(warm_exit(1, sec(90), sec(15), sec(120)), Some("no progress"));
    assert_eq!(warm_exit(3, sec(120), sec(1), sec(120)), Some("deadline"));
}

#[test]
fn hf3_empty_queue_refills_the_bounded_cached_tail() {
    let sec = Duration::from_secs;
    let mut unsent = 768;
    for _ in 0..24 {
        // The workers can finish an entire batch between polls.
        assert_eq!(warm_exit(hf3_left(0, unsent, true), sec(3), sec(0), sec(120)), None);
        let batch = v35_batch(0, sec(117), 768).unwrap();
        assert_eq!(batch, 32);
        unsent -= batch;
    }
    assert_eq!(unsent, 0);
    assert_eq!(warm_exit(hf3_left(0, unsent, true), sec(4), sec(0), sec(120)), Some("ready"));
    assert_eq!(hf3_left(12, 0, true), 12);
}

#[test]
fn hf3_refill_respects_deadline_stalls_memory_and_opt_out() {
    let sec = Duration::from_secs;
    let left = hf3_left(0, 704, true);
    assert_eq!(warm_exit(left, sec(120), sec(0), sec(120)), Some("deadline"));
    assert_eq!(warm_exit(left, sec(29), sec(15), sec(120)), Some("no progress"));
    assert_eq!(v35_batch(0, sec(5), 768), Err("deadline margin"));
    assert_eq!(v35_batch(0, sec(30), 0), Err("memory pressure"));
    assert_eq!(hf3_left(0, 704, false), 0);
    assert_eq!(hf3_left(19, 704, false), 19);
}

/// The engine ends itself when none of its frames got anywhere for 30 seconds. A draw waits for its pipeline, and where a world is entered for the
/// first time on a PC that has none of them yet, one frame waits for hundreds, half a minute and more. So the engine is told that it gets on for as long
/// as pipelines are being made; when none is, a frame that stands still ends it as before, unless it is the card that holds it up
/// ([`slow::Paging`]). Returns since when they are made without a pause.
fn alive(beats: &AtomicU64, waiting: u64, since: Option<Instant>) -> Option<Instant> {
    if waiting == 0 {
        if let Some(began) = since.filter(|s| s.elapsed() >= Duration::from_secs(10)) {
            tracing::info!("PC renderer: pipelines were being made for {:.0} s without a pause; they are there now", began.elapsed().as_secs_f64());
        }
        return None;
    }
    beats.fetch_add(1, Ordering::Relaxed);
    since.or_else(|| Some(Instant::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v35_capacity_needs_ram_commit_and_vram() {
        let host = Some([30 << 30, 8 << 30, 10 << 30]);
        let gpu = Some([4 << 30, (4 << 30) + (768 << 20)]);
        let cap = v35_capacity(true, 8192, host, gpu);
        assert_eq!(cap, 768);
        assert!(6144 + cap >= 6793 + 4 + 8);
        assert!(6144 + cap <= 8192 - 1024);
        assert_eq!(v35_capacity(false, 8192, host, gpu), 0);
        assert_eq!(v35_capacity(true, 4096, host, gpu), 0);
        assert_eq!(v35_capacity(true, 8192, None, gpu), 0);
        assert_eq!(v35_capacity(true, 8192, host, None), 0);
        assert_eq!(v35_capacity(true, 8192, host, Some([5, 4])), 0);
        for low in [[16 << 30, 12 << 30, 12 << 30], [32 << 30, 7 << 30, 12 << 30], [32 << 30, 12 << 30, 9 << 30]] {
            assert_eq!(v35_capacity(true, 8192, Some(low), gpu), 0);
        }
    }

    #[test]
    fn v35_batches_stop_before_deadline_or_under_pressure() {
        let sec = Duration::from_secs;
        assert_eq!(v35_batch(129, sec(30), 768), Ok(0));
        assert_eq!(v35_batch(128, sec(6), 768), Ok(32));
        assert_eq!(v35_batch(1, sec(30), 0), Err("memory pressure"));
        assert_eq!(v35_batch(1, sec(5), 768), Err("deadline margin"));
    }

    #[test]
    fn the_engine_is_told_that_it_gets_on_only_while_pipelines_are_made() {
        let beats = AtomicU64::new(7);
        assert_eq!((alive(&beats, 0, None), beats.load(Ordering::Relaxed)), (None, 7));
        let since = alive(&beats, 3, None);
        assert_eq!((since.is_some(), beats.load(Ordering::Relaxed)), (true, 8));
        assert_eq!((alive(&beats, 1, since), beats.load(Ordering::Relaxed)), (since, 9));
        assert_eq!((alive(&beats, 0, since), beats.load(Ordering::Relaxed)), (None, 9));
    }
}
