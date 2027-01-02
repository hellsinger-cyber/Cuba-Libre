//! Cuba Libre v2.2.0. Based on Tequila Native v1.0.0's governor and
//! LarpSandwich Native (MochaMishu, GPL-3.0-or-later).
//! WDDM supplements the existing DXGI policy for idle storage and local placement.
//! Observe existing budgets and supply conservative hints, never force a mip or bypass upload limits.
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use super::residency::{self, Local};
use windows::Win32::Graphics::Direct3D12::*;

const MIB: u64 = 1 << 20;
const EVERY: Duration = Duration::from_millis(100);
const FRESH: Duration = Duration::from_millis(350);
const RETRY: Duration = Duration::from_secs(30);
const CALM: Duration = Duration::from_millis(750);
// Observe the existing local budget only. These gates do not reserve bytes.
const CLUSTER_DEMOTED: u64 = 96 * MIB;
const RECOVERY_HIGH: u64 = 256 * MIB;
const RECOVERY_LOW: u64 = 192 * MIB;
const RECOVERY_ROOM: u64 = 256 * MIB;
const RECOVERY_WINDOW: Duration = Duration::from_millis(1500);
// One margin, equal to the existing texture relocation threshold. Never
// subtract this again from the idle mip allowance or the player's cap.
const LOW: u64 = 512 * MIB;
const HIGH: u64 = LOW + 128 * MIB;
// Idle texture storage only. Match the existing DXGI short and packing
// boundaries. Neither value is subtracted from the application's budget.
const IDLE_LOW: u64 = 768 * MIB;
const IDLE_HIGH: u64 = 896 * MIB;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode { Off, Observe, Active }

fn mode(value: Option<&str>, supported: impl FnOnce() -> bool) -> Mode {
    let v = value.unwrap_or("1").trim().to_ascii_lowercase();
    if matches!(v.as_str(), "0" | "false" | "off" | "no") || !supported() {
        Mode::Off
    } else if v == "log" {
        Mode::Observe
    } else {
        Mode::Active
    }
}

fn dedicated(device: &ID3D12Device) -> bool {
    let mut arch = D3D12_FEATURE_DATA_ARCHITECTURE::default();
    // SAFETY: node zero, fixed-size output structure, live device.
    unsafe {
        device.GetNodeCount() == 1
            && device.CheckFeatureSupport(D3D12_FEATURE_ARCHITECTURE, (&raw mut arch).cast(), size_of_val(&arch) as u32).is_ok()
            && !arch.UMA.as_bool()
    }
}

#[derive(Clone, Copy, Debug)]
struct Look {
    at: Instant,
    local: Local,
    free: u64,
    ceiling: u64,
}

impl Look {
    fn new(at: Instant, capacity: u64, [used, budget]: [u64; 2], local: Local) -> Option<Self> {
        if budget == 0 || local.all > capacity || local.demoted > local.requested { return None; }
        let other = local.all.checked_sub(local.resident())?;
        // Reserve room once for outstanding demotions even when DXGI lags.
        let ceiling = budget.min(capacity.checked_sub(other)?);
        let free = ceiling.saturating_sub(used.max(local.requested));
        Some(Self { at, local, free, ceiling })
    }
}

#[derive(Default)]
struct Window {
    valid: u32,
    missing: u32,
    pressure: u32,
    demotions: u32,
    peak: u64,
    peak_us: u128,
    idle_samples: u32,
    idle_starts: u32,
    demoted_pressure_samples: u32,
    demoted_pressure_starts: u32,
    hf4_samples: u32,
    hf4_starts: u32,
    hf4_before_demotion: u32,
}

// Local heap placement only. Three consecutive samples with the equivalent
// of four large texture heaps demoted, even if DXGI reports plenty of room.
// Never charge the demotion twice or infer which resources WDDM displaced.
#[derive(Default)]
struct DemotedPressure {
    count: u8,
    calm_since: Option<Instant>,
}

impl DemotedPressure {
    fn active(&self) -> bool { self.count == 3 }

    fn sample(&mut self, l: Look) {
        if !self.active() {
            self.count = if l.local.demoted >= 128 * MIB { self.count + 1 } else { 0 };
        } else if l.local.demoted > 64 * MIB {
            self.calm_since = None;
        } else if l.at.saturating_duration_since(*self.calm_since.get_or_insert(l.at)) >= CALM {
            *self = Self::default();
        }
    }
}

// Only affect the engine's default speed cutoff. The user can still explicitly
// disable the override or choose unrestricted detail with Sharper textures.
// Neither the scale of a texture nor the number of upgrades per frame changes.
#[derive(Default)]
struct Road {
    since: [Option<Instant>; 2],
    level: u8,
}

impl Road {
    fn sample(&mut self, now: Instant, free: u64, safe: bool) {
        if !safe || free < IDLE_LOW {
            *self = Self::default();
            return;
        }
        let mut next = 0;
        for (i, threshold) in [IDLE_HIGH, IDLE_HIGH + 128 * MIB].into_iter().enumerate() {
            let held = usize::from(self.level) > i;
            if held && free >= threshold - 128 * MIB {
                next = i as u8 + 1;
            } else if free < threshold {
                self.since[i] = None;
            } else if now.saturating_duration_since(*self.since[i].get_or_insert(now)) >= CALM {
                next = i as u8 + 1;
            }
        }
        self.level = next;
    }
}

// HF4: two or more local growth steps within half a second on an 8 GiB
// card. Check the actual drop in room as well as requested bytes. A smaller
// Windows budget alone is not a streaming burst. Only change placement and
// the order of work already eligible for early retirement.
#[derive(Default)]
struct UploadBurst {
    recent: [Option<Look>; 5],
    since_growth: Option<Instant>,
}

impl UploadBurst {
    fn sample(&mut self, l: Look) {
        if l.local.requested == 0 { *self = Self::default(); return; }
        const STEP: u64 = 8 * MIB;
        const RISE: u64 = 64 * MIB;
        let mut later = l;
        let mut rises = 0;
        if l.free < IDLE_LOW {
            for earlier in self.recent.iter().flatten() {
                if l.at.saturating_duration_since(earlier.at) > Duration::from_millis(500) { break; }
                let gain = later.local.requested.saturating_sub(earlier.local.requested);
                if gain >= STEP { rises += 1; }
                // Do not renew a burst on a flat or falling sample.
                if rises >= 2 && l.local.requested.saturating_sub(earlier.local.requested) >= RISE
                    && earlier.free.saturating_sub(l.free) >= RISE {
                    self.since_growth = Some(l.at);
                    break;
                }
                if rises == 0 { break; }
                later = *earlier;
            }
        }
        if l.free >= IDLE_LOW || !self.active(l.at) { self.since_growth = None; }
        self.recent.rotate_right(1);
        self.recent[0] = Some(l);
    }

    fn active(&self, now: Instant) -> bool {
        self.since_growth.is_some_and(|at| now.saturating_duration_since(at) < CALM)
    }
}

#[derive(Default)]
struct Watch {
    hf4_enabled: bool,
    hf4: UploadBurst,
    road: Road,
    last: Option<Look>,
    next: Option<Instant>,
    calm: Option<Instant>,
    pressure: bool,
    idle_enabled: bool,
    scene_enabled: bool,
    pack_enabled: bool,
    prefit_enabled: bool,
    rebound_enabled: bool,
    retire_enabled: bool,
    lead_enabled: bool,
    priority_enabled: bool,
    demoted_enabled: bool,
    demoted_pressure: DemotedPressure,
    priority_retire: bool,
    cluster_enabled: bool,
    recovery_enabled: bool,
    cluster: bool,
    recovery_armed: bool,
    recovery_start: Option<Instant>,
    retire_lead: bool,
    sustained_demotion: bool,
    confirmed_low: bool,
    confirmed_demotion: bool,
    idle_guard: bool,
    idle_calm: Option<Instant>,
    window: Window,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct Hint {
    pub(super) hf4_burst: bool,
    pub(super) pressure: bool,
    pub(super) idle_guard: bool,
    pub(super) urgent: bool,
    pub(super) steady: bool,
    // Limit optional growth only. No additional reservation or LOD rule.
    pub(super) guard_growth: bool,
    pub(super) scene_cap: Option<u64>,
    pub(super) mid_trim: bool,
    pub(super) pack_local: bool,
    pub(super) prefit: bool,
    pub(super) rebound_window: bool,
    pub(super) retire_early: bool,
    pub(super) retire_lead: bool,
    pub(super) priority_retire: bool,
    pub(super) demoted_pressure: bool,
    pub(super) cluster: bool,
    pub(super) recovering: bool,
}

impl Watch {
    fn forget(&mut self) {
        self.hf4 = UploadBurst::default();
        self.road = Road::default();
        self.demoted_pressure = DemotedPressure::default();
        self.last = None;
        self.cluster = false;
        self.recovery_armed = false;
        self.recovery_start = None;
        self.confirmed_low = false;
        self.confirmed_demotion = false;
        self.retire_lead = false;
        self.priority_retire = false;
        self.sustained_demotion = false;
        self.calm = None;
        self.pressure = false;
        self.idle_guard = false;
        self.idle_calm = None;
    }

    // Two consecutive fresh low readings avoid reacting to one transient
    // allocation. Actual demotion needs no confirmation. No timer is allowed
    // to span a sampling gap, including a long pause or unavailable WDDM.
    fn idle_update(&mut self, l: Look) {
        let last = self.last.filter(|old| l.at.saturating_duration_since(old.at) <= FRESH);
        // Use the existing WDDM sample. Never extrapolate across a gap.
        if self.hf4_enabled {
            if last.is_none() { self.hf4 = UploadBurst::default(); }
            let before = self.hf4.active(l.at);
            self.hf4.sample(l);
            let on = self.hf4.active(l.at);
            self.window.hf4_samples += u32::from(on);
            self.window.hf4_starts += u32::from(on && !before);
            self.window.hf4_before_demotion += u32::from(on && !before && l.local.demoted == 0);
        }
        if self.demoted_enabled {
            if last.is_none() { self.demoted_pressure = DemotedPressure::default(); }
            let was_active = self.demoted_pressure.active();
            self.demoted_pressure.sample(l);
            let active = self.demoted_pressure.active();
            self.window.demoted_pressure_samples += u32::from(active);
            self.window.demoted_pressure_starts += u32::from(active && !was_active);
        }
        self.confirmed_low = self.scene_enabled && l.free < IDLE_HIGH
            && last.is_some_and(|p| p.free < IDLE_HIGH);
        let demoted = self.scene_enabled && l.local.demoted >= 32 * MIB
            && last.is_some_and(|p| p.local.demoted >= 32 * MIB);
        // Three consecutive fresh readings. A gap resets the pair as well.
        self.sustained_demotion = self.retire_enabled && self.confirmed_demotion && demoted;
        self.confirmed_demotion = demoted;
        // Only a pair of the same kind qualifies for the extra refit search.
        // Mixing one low margin and one demotion would react to a single spike.
        self.cluster = self.cluster_enabled && last.is_some_and(|p| {
            (p.local.demoted >= CLUSTER_DEMOTED && l.local.demoted >= CLUSTER_DEMOTED)
                || (p.free < RECOVERY_ROOM && l.free < RECOVERY_ROOM)
        });
        if self.recovery_enabled && self.rebound_enabled {
            if last.is_none() {
                self.recovery_armed = false;
                self.recovery_start = None;
            }
            // Arm even at zero margin. Only the falling edge may start a
            // window, and only with real margin. Consume it once, so a dip
            // back below the margin cannot restart the timer on its own.
            if l.local.demoted >= RECOVERY_HIGH {
                self.recovery_start = None;
                self.recovery_armed = last.is_some_and(|p| p.local.demoted >= RECOVERY_HIGH);
            } else if self.recovery_armed && l.local.demoted <= RECOVERY_LOW {
                self.recovery_armed = false;
                self.recovery_start = (l.free >= RECOVERY_ROOM).then_some(l.at);
            } else if l.free < RECOVERY_ROOM {
                self.recovery_start = None;
            }
        }
        // The interior -> street burst can start while WDDM still reports no
        // demotions. Use the existing pressure recovery boundary as a lead
        // signal for the copy worker only. Require a fresh pair below it and
        // hand back to v2.9 as soon as its normal pressure gate takes over.
        self.retire_lead = self.lead_enabled && !self.sustained_demotion
            && l.free < HIGH && last.is_some_and(|p| p.free < HIGH);
        // Change only the order of the already scheduled v2.9/v3.0 batch.
        // Use the existing combined headroom, not a second reservation.
        self.priority_retire = self.priority_enabled && (self.retire_lead || self.sustained_demotion)
            && last.is_some_and(|p| (l.free < 384 * MIB && p.free < 384 * MIB)
                || (self.sustained_demotion && l.local.demoted >= CLUSTER_DEMOTED && p.local.demoted >= CLUSTER_DEMOTED));
        if last.is_none() {
            self.idle_guard = false;
            self.idle_calm = None;
        }
        if !self.idle_guard {
            if l.local.demoted >= 8 * MIB || (l.free < IDLE_LOW && last.is_some_and(|p| p.free < IDLE_LOW)) {
                self.idle_guard = true;
                self.window.idle_starts += 1;
            }
        } else if l.free < IDLE_HIGH || l.local.demoted != 0 {
            self.idle_calm = None;
        } else if l.at.saturating_duration_since(*self.idle_calm.get_or_insert(l.at)) >= CALM {
            self.idle_guard = false;
            self.idle_calm = None;
        }
        self.window.idle_samples += u32::from(self.idle_guard);
    }

    fn road_level(&self, now: Instant) -> u8 {
        if self.last.is_some_and(|l| now.saturating_duration_since(l.at) <= FRESH) { self.road.level } else { 0 }
    }

    fn hint(&self, now: Instant) -> Hint {
        let Some(l) = self.last.filter(|l| now.saturating_duration_since(l.at) <= FRESH) else { return Hint::default() };
        let pack_local = self.pack_enabled && (self.confirmed_low || self.confirmed_demotion);
        let hf4_burst = self.hf4_enabled && self.hf4.active(now);
        let lead = self.retire_lead || (hf4_burst && self.lead_enabled && !self.sustained_demotion);
        Hint {
            hf4_burst,
            pressure: self.pressure,
            idle_guard: self.idle_guard,
            urgent: l.local.demoted >= 32 * MIB || l.free < 256 * MIB,
            steady: l.local.demoted == 0 && l.free >= 384 * MIB,
            // A 128 MiB lead over the existing 768 MiB "short" boundary:
            // a burst of four large texture heaps, not a second budget.
            guard_growth: l.free < IDLE_HIGH || l.local.demoted != 0 || (self.scene_enabled && self.idle_guard),
            scene_cap: self.confirmed_low.then_some(if self.idle_guard { 64 * MIB } else { 128 * MIB }),
            mid_trim: self.confirmed_demotion,
            // Use existing fresh pairs to protect large contiguous spans before
            // the DXGI hard limit. No second reserve or extra driver sample.
            pack_local,
            // Use existing counters only. A placement hint never changes a budget.
            prefit: self.prefit_enabled && !pack_local && !self.pressure && !self.idle_guard
                && l.local.requested > 0 && l.local.demoted == 0
                && (IDLE_HIGH..=1280 * MIB).contains(&l.free),
            cluster: pack_local && (self.cluster || (hf4_burst && self.cluster_enabled)),
            recovering: self.recovery_start.is_some_and(|t| now.saturating_duration_since(t) < RECOVERY_WINDOW),
            // Two fresh demotion samples, with room for prompt reclamation
            // if the budget tightens. This is a gate, never a reservation.
            rebound_window: self.rebound_enabled && self.confirmed_demotion && l.free >= 256 * MIB,
            // Even at zero margin a dead resource can return its exact slot.
            // This never defers reclamation or reserves an extra heap.
            retire_early: self.sustained_demotion,
            retire_lead: lead,
            priority_retire: self.priority_retire || (hf4_burst && self.priority_enabled && lead),
            demoted_pressure: self.demoted_pressure.active(),
        }
    }

    fn update(&mut self, now: Instant, capacity: u64, dxgi: Option<[u64; 2]>, read: impl FnOnce() -> Result<Option<Local>, i32>) {
        let Some(memory) = dxgi.filter(|m| m[1] > 0) else { self.forget(); return };
        if self.next.is_some_and(|t| t > now) { return; }
        self.next = Some(now + EVERY);
        let started = Instant::now();
        let sample = match read() {
            Ok(raw) => raw.and_then(|s| Look::new(now, capacity, memory, s)),
            Err(code) => {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| tracing::info!("Cuba Libre 2.2 WDDM unavailable ({code:#x}), keeping DXGI"));
                self.next = Some(now + RETRY);
                None
            }
        };
        self.window.peak_us = self.window.peak_us.max(started.elapsed().as_micros());
        let Some(l) = sample else {
            self.forget();
            self.window.missing += 1;
            return;
        };
        if self.last.is_none_or(|old| now.saturating_duration_since(old.at) > FRESH) {
            self.calm = None;
            self.road = Road::default();
        }
        if l.free < LOW || l.local.demoted >= 8 * MIB {
            self.pressure = true;
            self.calm = None;
        } else if l.free < HIGH || l.local.demoted != 0 {
            self.calm = None;
        } else if self.pressure && now.saturating_duration_since(*self.calm.get_or_insert(now)) >= CALM {
            self.pressure = false;
            self.calm = None;
        }
        if self.idle_enabled { self.idle_update(l); }
        // Same sampler, with separate hysteresis. No action on other adapters,
        // under existing pressure guards, or for a missing/residual allocation sample.
        self.road.sample(now, l.free, self.idle_enabled && ((7 << 30)..(9 << 30)).contains(&capacity)
            && !self.pressure && !self.idle_guard && l.local.demoted == 0 && l.local.requested > 0);
        self.last = Some(l);
        self.window.valid += 1;
        self.window.pressure += u32::from(self.pressure);
        self.window.demotions += u32::from(l.local.demoted != 0);
        self.window.peak = self.window.peak.max(l.local.demoted);
    }
}

static WATCH: OnceLock<(Mode, Mutex<Watch>)> = OnceLock::new();

// Only the frame thread may sample WDDM. No driver query from a worker
// or a resource allocator, and no wait if the reporting thread is busy.
pub(super) fn frame(dxgi: Option<[u64; 2]>) {
    let Some(c) = super::card::get() else { return };
    let (active, watch) = WATCH.get_or_init(|| {
        let active = mode(std::env::var("CUBA_V22_WDDM").ok().as_deref(), || {
            c.memory > 0 && !crate::panels::f1::base::rig::on_wine() && dedicated(&c.device)
        });
        let idle_enabled = active == Mode::Active && c.vendor == super::driver_profile::NVIDIA
            && super::card::small_vram() && super::dlss_inputs::says("CUBA_V25_IDLE");
        let scene_enabled = idle_enabled && super::dlss_inputs::says("CUBA_V26_PRESSURE");
        let pack_enabled = scene_enabled && super::dlss_inputs::says("CUBA_V27_PRESSURE");
        let prefit_enabled = pack_enabled && ((7 << 30)..(9 << 30)).contains(&c.memory)
            && super::dlss_inputs::says("CUBA_V34_FIT");
        let rebound_enabled = scene_enabled && super::dlss_inputs::says("CUBA_V28_PRESSURE");
        let retire_enabled = scene_enabled && super::dlss_inputs::says("CUBA_V29_PRESSURE");
        let lead_enabled = retire_enabled && super::dlss_inputs::says("CUBA_V30_PRESSURE");
        let priority_enabled = retire_enabled && ((7 << 30)..(9 << 30)).contains(&c.memory)
            && super::dlss_inputs::says("CUBA_V44_VRAM");
        let demoted_enabled = pack_enabled && ((7 << 30)..(9 << 30)).contains(&c.memory)
            && super::dlss_inputs::says("CUBA_V45_WDDM");
        let hf4_enabled = demoted_enabled && super::dlss_inputs::says("CUBA_HF4_BURST");
        let cluster_enabled = pack_enabled && super::dlss_inputs::says("CUBA_V32_CLUSTER");
        let recovery_enabled = rebound_enabled && super::dlss_inputs::says("CUBA_V32_RECOVERY");
        tracing::info!("Cuba Libre 2.2 WDDM {active:?}, idle storage and heap packing, v25_idle={} v26_pressure={} v27_pressure={} v28_pressure={} v29_pressure={} v30_pressure={} v32_cluster_enabled={} v32_recovery_enabled={} v34_fit_enabled={}",
            u8::from(idle_enabled), u8::from(scene_enabled), u8::from(pack_enabled), u8::from(rebound_enabled), u8::from(retire_enabled), u8::from(lead_enabled),
            u8::from(cluster_enabled), u8::from(recovery_enabled), u8::from(prefit_enabled));
        tracing::info!("Cuba Libre 4.4 v44_priority_enabled={}", u8::from(priority_enabled));
        tracing::info!("Cuba Libre 4.5 v45_wddm_enabled={}", u8::from(demoted_enabled));
        tracing::info!("Cuba Libre HF4 hf4_burst_enabled={}", u8::from(hf4_enabled));
        (active, Mutex::new(Watch { hf4_enabled, demoted_enabled, idle_enabled, scene_enabled, pack_enabled, prefit_enabled, rebound_enabled, retire_enabled, lead_enabled, priority_enabled, cluster_enabled, recovery_enabled, ..Watch::default() }))
    });
    if *active != Mode::Off && let Ok(mut w) = watch.try_lock() {
        w.update(Instant::now(), c.memory, dxgi, || residency::read(&c.device));
    }
}

// Only cache, placement and maintenance paths on small discrete NVIDIA cards may act
// on a fresh sample. Missing/invalid samples always retain DXGI behavior.
pub(super) fn hint() -> Hint {
    if let Some((Mode::Active, watch)) = WATCH.get()
        && super::card::small_vram() && super::card::get().is_some_and(|c| c.vendor == super::driver_profile::NVIDIA)
        && let Ok(w) = watch.try_lock()
    {
        w.hint(Instant::now())
    } else {
        Hint::default()
    }
}

// Fallback for inactive, unsupported, stale and temporarily unavailable data.
pub(crate) fn road_level() -> u8 {
    if !super::card::short() && let Some((Mode::Active, watch)) = WATCH.get()
        && let Ok(w) = watch.try_lock()
    {
        w.road_level(Instant::now())
    } else {
        0
    }
}

// Snapshot only. Never reset the five-second aggregates, query the driver or
// block on a busy sampler. An absent sample must not read as zero demotion.
pub(super) fn trace(line: &mut String) {
    let Some((_, watch)) = WATCH.get() else { return };
    let Ok(w) = watch.try_lock() else { return };
    let now = Instant::now();
    let Some(l) = w.last.filter(|l| now.saturating_duration_since(l.at) <= FRESH) else { return };
    let hint = w.hint(now);
    drop(w);
    write_trace(line, now, l, hint);
}

// Format only for an emitted recovery line, outside the sampling lock.
fn write_trace(line: &mut String, now: Instant, l: Look, hint: Hint) {
    use std::fmt::Write;
    let _ = write!(line, " age_ms={} requested_kib={} resident_kib={} demoted_kib={} all_kib={} ceiling_kib={} room_kib={} pack={} trim={} urgent={}",
        now.saturating_duration_since(l.at).as_millis(), l.local.requested >> 10, l.local.resident() >> 10,
        l.local.demoted >> 10, l.local.all >> 10, l.ceiling >> 10, l.free >> 10,
        u8::from(hint.pack_local), u8::from(hint.mid_trim), u8::from(hint.urgent));
    let _ = write!(line, " v28_rebound_window={} v29_retire={} v30_lead={}",
        u8::from(hint.rebound_window), u8::from(hint.retire_early), u8::from(hint.retire_lead));
    let _ = write!(line, " v32_cluster={} v32_recovering={}", u8::from(hint.cluster), u8::from(hint.recovering));
    let _ = write!(line, " v34_fit_window={}", u8::from(hint.prefit));
    let _ = write!(line, " v44_priority_retire={}", u8::from(hint.priority_retire));
    let _ = write!(line, " v45_demoted_pressure={}", u8::from(hint.demoted_pressure));
    let _ = write!(line, " hf4_burst={}", u8::from(hint.hf4_burst));
    let _ = write!(line, " v33_speed_gate={}", crate::engine::finer::active_gate());
    // Keep exact byte totals even for counters smaller than a KiB. Priority
    // indicates a WDDM bucket, not which individual resources were evicted.
    let [p0, p1, p2, p3, p4] = l.local.demoted_by_priority;
    let _ = write!(line, " v31_demoted_bytes={} v31_demoted_p0_bytes={p0} v31_demoted_p1_bytes={p1} v31_demoted_p2_bytes={p2} v31_demoted_p3_bytes={p3} v31_demoted_p4_bytes={p4}",
        l.local.demoted);
}

pub(super) fn report() {
    let Some((mode, watch)) = WATCH.get() else { return };
    if *mode == Mode::Off { return; }
    let Ok(mut w) = watch.try_lock() else { return };
    let window = std::mem::take(&mut w.window);
    let sample = w.last.filter(|l| l.at.elapsed() <= FRESH);
    drop(w);
    let current = sample.map_or_else(|| "stale".to_owned(), |l| {
        format!("requested_mib={} resident_mib={} demoted_kib={} global_mib={} ceiling_mib={} room_mib={}",
            l.local.requested >> 20, l.local.resident() >> 20, l.local.demoted >> 10,
            l.local.all >> 20, l.ceiling >> 20, l.free >> 20)
    });
    tracing::info!("Cuba Libre 2.2 WDDM {mode:?} {current} samples={} missing={} pressure={} demoted_samples={} peak_demoted_kib={} probe_max_us={} v25_idle_samples={} v25_idle_starts={} v45_demoted_pressure_samples={} v45_demoted_pressure_starts={} hf4_samples={} hf4_starts={} hf4_before_demotion={}",
        window.valid, window.missing, window.pressure, window.demotions, window.peak >> 10, window.peak_us, window.idle_samples, window.idle_starts,
        window.demoted_pressure_samples, window.demoted_pressure_starts,
        window.hf4_samples, window.hf4_starts, window.hf4_before_demotion);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn local(r: u64, d: u64, a: u64) -> Local {
        Local { requested: r*MIB, demoted: d*MIB, demoted_by_priority: [0, 0, d*MIB, 0, 0], all: a*MIB }
    }


    fn hf4_push(w: &mut Watch, start: Instant, ms: u64, requested: u64, budget: u64, demoted: u64) -> Hint {
        let now = start + Duration::from_millis(ms);
        w.update(now, 8192*MIB, Some([requested*MIB, budget*MIB]), ||
            Ok(Some(local(requested, demoted, requested - demoted + 180))));
        w.hint(now)
    }

    fn hf4_watch() -> Watch {
        Watch { hf4_enabled: true, lead_enabled: true, priority_enabled: true, demoted_enabled: true,
            retire_enabled: true, ..v32_watch() }
    }

    #[test]
    fn v46_hf4_burst_leads_demotion_with_existing_budget() {
        let t = Instant::now();
        let mut on = hf4_watch();
        let mut off = Watch { hf4_enabled: false, ..hf4_watch() };
        // Synthetic 8-GiB ramp. Two growth steps, a gap between them,
        // followed by confirmed demotion and then recovery.
        for (ms, size, demoted, expected) in [(0, 6448, 0, false), (100, 6480, 0, false),
            (200, 6480, 0, false), (300, 6512, 0, true), (400, 6656, 0, true),
            (500, 6880, 64, true), (600, 7008, 192, true), (700, 7010, 256, true),
            (800, 7010, 128, true), (900, 6100, 0, false)] {
            let a = hf4_push(&mut on, t, ms, size, 6944, demoted);
            let b = hf4_push(&mut off, t, ms, size, 6944, demoted);
            assert_eq!(a.hf4_burst, expected, "at {ms}");
            assert_eq!(b.hf4_burst, false);
            assert_eq!(on.last.unwrap().free, off.last.unwrap().free);
            assert_eq!(a, Hint { hf4_burst: expected, cluster: a.cluster, priority_retire: a.priority_retire,
                retire_lead: a.retire_lead, ..b });
            if ms == 300 {
                assert!(a.priority_retire && a.cluster && !a.urgent && !a.mid_trim);
                assert!(!b.priority_retire && !b.cluster);
                let mut line = String::new();
                write_trace(&mut line, t + Duration::from_millis(ms), on.last.unwrap(), a);
                assert!(line.contains(" hf4_burst=1"));
            }
            // The early retirement gate takes three samples >=32 MiB,
            // while sustained heap pressure takes three >=128 MiB.
            if ms == 700 { assert!(a.retire_early && !a.retire_lead && !a.demoted_pressure); }
            if ms == 800 { assert!(a.retire_early && !a.retire_lead && a.demoted_pressure); }
        }
        assert_eq!((on.window.hf4_starts, on.window.hf4_before_demotion, on.window.hf4_samples), (1, 1, 6));
    }

    #[test]
    fn v46_hf4_growth_ignores_single_steps_budget_changes_and_stale_samples() {
        let t = Instant::now();
        for seq in [
            [(0, 6400, 6900), (100, 6400, 6700), (200, 6400, 6500)],
            [(0, 6400, 6900), (100, 6530, 6900), (200, 6530, 6900)],
            [(0, 6400, 6900), (100, 6432, 6932), (200, 6464, 6964)],
            [(0, 6400, 6900), (100, 6432, 6900), (500, 6512, 6900)],
            [(0, 6100, 7100), (100, 6164, 7100), (200, 6230, 7100)],
        ] {
            let mut w = hf4_watch();
            for (ms, requested, budget) in seq {
                assert!(!hf4_push(&mut w, t, ms, requested, budget, 0).hf4_burst);
            }
        }
        let mut w = hf4_watch();
        for i in 0..=2 { hf4_push(&mut w, t, i*100, 6400 + i*32, 6900, 0); }
        assert!(!w.hint(t + Duration::from_millis(551)).hf4_burst);
        for i in 3..=10 {
            assert_eq!(hf4_push(&mut w, t, i*100, 6464, 6900, 0).hf4_burst, i < 10);
        }
        for i in 1..=2 { hf4_push(&mut w, t, 1000+i*100, 6464+i*32, 6900, 0); }
        assert_eq!(w.window.hf4_starts, 2);
        w.update(t + Duration::from_millis(1300), 8192*MIB, None, || panic!("invalid budget"));
        assert!(!hf4_push(&mut w, t, 1400, 6650, 6900, 0).hf4_burst);
    }

    #[test]
    fn v33_road_needs_stable_room_and_exits_before_pressure() {
        let start = Instant::now();
        let mut w = v32_watch();
        let mut sample = |i: u64, free, demoted| {
            let ms = i * 100;
            v32_sample(&mut w, start, ms, free, demoted);
            w.road_level(start + Duration::from_millis(ms))
        };
        for i in 0..8 { assert_eq!(sample(i, 896, 0), 0); }
        assert_eq!(sample(8, 896, 0), 1);
        assert_eq!(sample(9, 768, 0), 1);
        for i in 10..18 { assert_eq!(sample(i, 1024, 0), 1); }
        assert_eq!(sample(18, 1024, 0), 2);
        assert_eq!(sample(19, 896, 0), 2);
        assert_eq!(sample(20, 895, 0), 1);
        assert_eq!(sample(21, 767, 0), 0);
        for i in 22..=30 { sample(i, 1100, 0); }
        assert_eq!(sample(31, 1100, 0), 2);
        assert_eq!(sample(32, 1100, 1), 0);
        assert_eq!(sample(33, 1100, 0), 0);
    }

    #[test]
    fn v33_road_never_inherits_a_stale_sample_or_missing_budget() {
        let start = Instant::now();
        let mut w = v32_watch();
        for i in 0..=8 { v32_sample(&mut w, start, i * 100, 1024, 0); }
        assert_eq!(w.road_level(start + Duration::from_millis(800)), 2);
        assert_eq!(w.road_level(start + Duration::from_millis(1151)), 0);
        v32_sample(&mut w, start, 1200, 1024, 0);
        assert_eq!(w.road_level(start + Duration::from_millis(1200)), 0);
        for i in 13..=20 { v32_sample(&mut w, start, i * 100, 1024, 0); }
        assert_eq!(w.road_level(start + Duration::from_secs(2)), 2);
        w.update(start + Duration::from_millis(2100), 8192*MIB, None, || panic!("missing budget"));
        assert_eq!(w.road_level(start + Duration::from_millis(2100)), 0);
        for (capacity, enabled) in [(6144, true), (10240, true), (8192, false)] {
            let mut other = Watch { idle_enabled: enabled, ..Watch::default() };
            for i in 0..=10 {
                other.update(start + Duration::from_millis(i*100), capacity*MIB, Some([3000*MIB, 5200*MIB]),
                    || Ok(Some(local(3000, 0, 3200))));
            }
            assert_eq!(other.road_level(start + Duration::from_secs(1)), 0);
        }
    }

    fn v32_watch() -> Watch {
        Watch { idle_enabled: true, scene_enabled: true, pack_enabled: true, rebound_enabled: true,
            cluster_enabled: true, recovery_enabled: true, ..Watch::default() }
    }

    fn v32_sample(w: &mut Watch, start: Instant, ms: u64, room: u64, demoted: u64) -> Hint {
        let at = start + Duration::from_millis(ms);
        w.update(at, 8192*MIB, Some([6000*MIB, (6000 + room)*MIB]), || Ok(Some(local(6000, demoted, 6500))));
        w.hint(at)
    }

    #[test]
    fn v45_demoted_pressure_tracks_persistent_displacement_without_a_second_budget() {
        let start = Instant::now();
        for room in [0, 360, 1024] {
            let mut off = v32_watch();
            let mut on = Watch { demoted_enabled: true, ..v32_watch() };
            for (ms, demoted, active) in [
                (0, 416, false), (100, 128, false), (200, 127, false),
                (300, 128, false), (400, 160, false), (500, 416, true),
                (600, 96, true), (700, 64, true), (1000, 0, true),
                (1100, 65, true), (1200, 64, true), (1500, 32, true),
                (1800, 0, true), (1950, 0, false),
            ] {
                let prior = v32_sample(&mut off, start, ms, room, demoted);
                let next = v32_sample(&mut on, start, ms, room, demoted);
                assert!(!prior.demoted_pressure);
                assert_eq!(next, Hint { demoted_pressure: active, ..prior }, "at {ms} ms, room {room}");
                assert_eq!(on.last.unwrap().free, off.last.unwrap().free);
                if ms == 500 {
                    let mut line = String::new();
                    let l = on.last.unwrap();
                    write_trace(&mut line, l.at, l, next);
                    assert!(line.contains(" v45_demoted_pressure=1"));
                }
            }
            assert_eq!(on.window.demoted_pressure_samples, 8);
            assert_eq!(on.window.demoted_pressure_starts, 1);
            assert_eq!(off.window.demoted_pressure_samples, 0);
        }
    }

    #[test]
    fn v45_demoted_pressure_forgets_gaps_missing_budgets_and_failed_samples() {
        let start = Instant::now();
        for kind in 0..3 {
            let mut w = Watch { demoted_enabled: true, ..v32_watch() };
            assert!(!v32_sample(&mut w, start, 0, 1000, 160).demoted_pressure);
            assert!(!v32_sample(&mut w, start, 100, 1000, 160).demoted_pressure);
            // Reading a hint repeatedly is not an additional sample.
            assert!(!v32_sample(&mut w, start, 180, 1000, 160).demoted_pressure);
            assert!(v32_sample(&mut w, start, 200, 1000, 160).demoted_pressure);
            let at = start + EVERY * 3;
            let restart = match kind {
                0 => 600,
                1 => { w.update(at, 8192*MIB, None, || panic!("no budget")); 400 }
                _ => { w.update(at, 8192*MIB, Some([6000*MIB, 7000*MIB]), || Ok(None)); 400 }
            };
            assert_eq!(w.hint(start + Duration::from_millis(restart)), Hint::default());
            for offset in [0, 100, 200] {
                assert_eq!(v32_sample(&mut w, start, restart + offset, 1000, 160).demoted_pressure,
                    offset == 200);
            }
            assert_eq!(w.window.demoted_pressure_starts, 2);
        }
    }

    #[test]
    fn v44_priority_requires_a_fresh_pair_and_existing_retirement() {
        let start = Instant::now();
        let mut baseline = Watch { retire_enabled: true, lead_enabled: true, ..v32_watch() };
        let mut next = Watch { priority_enabled: true, retire_enabled: true, lead_enabled: true, ..v32_watch() };
        for (ms, room, demoted, allow) in [
            (0, 384, 0, false), (100, 383, 0, false), (200, 200, 0, true),
            (300, 384, 0, false), (400, 800, 128, false), (500, 800, 96, false),
            (600, 800, 96, true), (700, 800, 95, false), (800, 0, 0, false),
            (900, 0, 0, true), (1400, 0, 0, false),
        ] {
            let old = v32_sample(&mut baseline, start, ms, room, demoted);
            let got = v32_sample(&mut next, start, ms, room, demoted);
            assert_eq!(got, Hint { priority_retire: allow, ..old }, "at {ms} ms");
            assert!(!old.priority_retire);
            assert!(!next.hint(start + Duration::from_millis(ms) + FRESH + EVERY).priority_retire);
        }
        let mut no_batch = Watch { priority_enabled: true, ..v32_watch() };
        for ms in [0, 100, 200] { assert!(!v32_sample(&mut no_batch, start, ms, 0, 512).priority_retire); }
    }

    #[test]
    fn v34_fit_requires_fresh_local_room_and_never_changes_budgets() {
        let start = Instant::now();
        for (room, demoted, allow) in [(895, 0, false), (896, 0, true), (1100, 0, true),
            (1280, 0, true), (1281, 0, false), (1100, 1, false)] {
            let mut w = Watch { prefit_enabled: true, ..v32_watch() };
            let old = v32_sample(&mut v32_watch(), start, 0, room, demoted);
            assert!(!old.prefit);
            let got = v32_sample(&mut w, start, 0, room, demoted);
            assert_eq!(got, Hint { prefit: allow, ..old });
            assert!(!w.hint(start + FRESH + EVERY).prefit);
            w.pressure = true;
            assert!(!w.hint(start).prefit);
            w.pressure = false;
            w.idle_guard = true;
            assert!(!w.hint(start).prefit);
        }
    }

    #[test]
    fn v32_cluster_needs_a_matching_fresh_pair_and_existing_packing() {
        let start = Instant::now();
        let mut current = v32_watch();
        let mut prior = Watch { cluster_enabled: false, recovery_enabled: false, ..v32_watch() };
        for (ms, room, demoted, cluster) in [
            (0, 256, 96, false), (100, 255, 95, false), (200, 255, 0, true),
            (300, 256, 0, false), (400, 512, 96, false), (500, 512, 96, true),
            (900, 512, 96, false), (1000, 512, 128, true),
        ] {
            let got = v32_sample(&mut current, start, ms, room, demoted);
            let old = v32_sample(&mut prior, start, ms, room, demoted);
            assert_eq!(got, Hint { cluster, ..old });
            assert!(!old.cluster);
        }
        let mut off = Watch { pack_enabled: false, ..v32_watch() };
        v32_sample(&mut off, start, 0, 32, 96);
        assert!(!v32_sample(&mut off, start, 100, 32, 96).cluster);
    }

    #[test]
    fn v32_recovery_is_a_bounded_falling_edge_with_room() {
        let start = Instant::now();
        let mut current = v32_watch();
        let mut off = Watch { recovery_enabled: false, ..v32_watch() };
        for (ms, room, demoted, recovering) in [
            (0, 0, 256, false), (100, 400, 128, false), // one spike
            (200, 0, 256, false), (300, 32, 352, false),
            (400, 300, 193, false), (500, 256, 192, true),
            (800, 400, 0, true), (1100, 400, 0, true), (1400, 400, 0, true),
            (1700, 400, 0, true), (1900, 400, 0, true), (2000, 400, 0, false),
            (2100, 400, 128, false), (2200, 0, 256, false), (2300, 0, 256, false),
            (2400, 256, 128, true), (2500, 255, 64, false), (2600, 512, 0, false),
            (2700, 256, 256, false), (2800, 256, 256, false), (2900, 512, 0, true),
            (3000, 512, 256, false), (3100, 512, 128, false),
            (3200, 0, 256, false), (3300, 0, 256, false),
            (3400, 255, 128, false), (3500, 512, 128, false),
        ] {
            let got = v32_sample(&mut current, start, ms, room, demoted);
            let old = v32_sample(&mut off, start, ms, room, demoted);
            assert_eq!(got, Hint { recovering, ..old }, "at {ms} ms");
            assert!(!old.recovering);
            if ms == 500 {
                let mut line = String::new();
                let l = current.last.unwrap();
                write_trace(&mut line, l.at, l, got);
                assert!(line.contains(" v32_cluster=1 v32_recovering=1"));
            }
        }
    }

    #[test]
    fn v32_stale_missing_and_disabled_samples_cannot_carry_recovery() {
        let start = Instant::now();
        for (gap, missing, rebound) in [(true, false, true), (false, true, true), (false, false, false)] {
            let mut w = Watch { rebound_enabled: rebound, ..v32_watch() };
            v32_sample(&mut w, start, 0, 300, 256);
            v32_sample(&mut w, start, 100, 300, 256);
            if missing { w.update(start + EVERY * 2, 8192*MIB, None, || panic!("no budget")); }
            assert!(!v32_sample(&mut w, start, if gap { 500 } else { 300 }, 300, 128).recovering);
        }
        let mut w = v32_watch();
        v32_sample(&mut w, start, 0, 300, 256);
        v32_sample(&mut w, start, 100, 300, 256);
        assert!(v32_sample(&mut w, start, 200, 300, 128).recovering);
        assert_eq!(w.hint(start + EVERY * 6), Hint::default());
        let next = v32_sample(&mut w, start, 600, 300, 128);
        assert!(!next.cluster && !next.recovering);
        assert!(v32_sample(&mut w, start, 700, 300, 128).cluster);
        w.update(start + EVERY * 8, 8192*MIB, Some([6000*MIB, 6500*MIB]), || Ok(None));
        assert_eq!(w.hint(start + EVERY * 8), Hint::default());
        assert!(!v32_sample(&mut w, start, 900, 300, 128).cluster);
    }

    #[test]
    fn v31_priority_trace_preserves_bytes_and_sum() {
        let start = Instant::now();
        for buckets in [[0; 5], [1, 1023, 0, 2048, 63], [0, 0, 416*MIB, 0, 0]] {
            let demoted = buckets.iter().sum::<u64>();
            let sample = Local { demoted, demoted_by_priority: buckets, ..local(6600, 0, 7000) };
            let look = Look::new(start, 8192*MIB, [6600*MIB, 6900*MIB], sample).unwrap();
            let mut line = String::new();
            write_trace(&mut line, start, look, Hint::default());
            let get = |key: &str| line.split_whitespace().find_map(|s| {
                let (k, v) = s.split_once('=')?;
                (k == key).then(|| v.parse::<u64>().unwrap())
            }).unwrap();
            let logged: [u64; 5] = std::array::from_fn(|i| get(&format!("v31_demoted_p{i}_bytes")));
            assert_eq!(logged, buckets);
            assert_eq!(get("v31_demoted_bytes"), logged.iter().sum::<u64>());
            assert_eq!(get("demoted_kib"), demoted >> 10);
        }
    }

    #[test]
    fn v30_lead_only_recycles_on_fresh_low_pairs_and_hands_back_to_v29() {
        let start = Instant::now();
        let watch = |lead_enabled| Watch { idle_enabled: true, scene_enabled: true,
            pack_enabled: true, rebound_enabled: true, retire_enabled: true, lead_enabled, ..Watch::default() };
        let (mut current, mut prior) = (watch(true), watch(false));
        for (ms, room, demoted, allow) in [
            (0, 640, 0, false), (100, 614, 0, false), (200, 571, 0, true),
            (300, 640, 0, false), (400, 515, 0, false), (800, 515, 0, false),
            (900, 380, 192, true), (1000, 320, 192, true), (1100, 300, 192, false),
            (1200, 650, 0, false), (1300, 500, 0, false), (1400, 510, 0, true),
        ] {
            let at = start + Duration::from_millis(ms);
            for w in [&mut current, &mut prior] {
                w.update(at, 8192*MIB, Some([6000*MIB, (6000 + room)*MIB]), || Ok(Some(local(6000, demoted, 6500))));
            }
            assert_eq!(current.hint(at), Hint { retire_lead: allow, ..prior.hint(at) });
            assert!(!prior.hint(at).retire_lead);
            assert_eq!(current.hint(at).retire_early, ms == 1100);
            assert!(!current.hint(at + FRESH + EVERY).retire_lead);
        }
        let at = start + Duration::from_millis(1500);
        current.update(at, 8192*MIB, None, || panic!("no budget"));
        assert_eq!(current.hint(at), Hint::default());
        current.update(at + EVERY, 8192*MIB, Some([6000*MIB, 6500*MIB]), || Ok(Some(local(6000, 0, 6500))));
        assert!(!current.hint(at + EVERY).retire_lead);
    }

    #[test]
    fn v29_early_retire_needs_three_fresh_demotions_including_at_zero_room() {
        let start = Instant::now();
        let mut current = Watch { idle_enabled: true, scene_enabled: true, rebound_enabled: true,
            retire_enabled: true, ..Watch::default() };
        let mut prior = Watch { idle_enabled: true, scene_enabled: true, rebound_enabled: true, ..Watch::default() };
        for (ms, demoted, allow) in [
            (0, 256, false), (100, 64, false), (200, 32, true), (300, 31, false),
            (400, 128, false), (500, 128, false), (900, 128, false), (1000, 128, false),
            (1100, 128, true), (1200, 0, false),
        ] {
            let at = start + Duration::from_millis(ms);
            for w in [&mut current, &mut prior] {
                w.update(at, 8192*MIB, Some([6000*MIB, 6000*MIB]), || Ok(Some(local(6000, demoted, 6500))));
            }
            assert_eq!(current.hint(at), Hint { retire_early: allow, ..prior.hint(at) });
            assert!(!prior.hint(at).retire_early);
            assert!(!current.hint(at).rebound_window);
            assert!(!current.hint(at + FRESH + EVERY).retire_early);
        }
        let at = start + Duration::from_millis(1300);
        for n in 0..3 {
            current.update(at + EVERY*n, 8192*MIB, Some([6000*MIB, 6800*MIB]), || Ok(Some(local(6000, 64, 6500))));
        }
        assert!(current.hint(at + EVERY*2).retire_early);
        current.update(at + EVERY*3, 8192*MIB, None, || panic!("no budget"));
        assert_eq!(current.hint(at + EVERY*3), Hint::default());
    }

    #[test]
    fn v28_rebound_window_needs_fresh_demotion_and_stops_at_critical_pressure() {
        let start = Instant::now();
        let mut current = Watch { idle_enabled: true, scene_enabled: true, pack_enabled: true, rebound_enabled: true, ..Watch::default() };
        let mut prior = Watch { idle_enabled: true, scene_enabled: true, pack_enabled: true, ..Watch::default() };
        for (ms, room, demoted, allow) in [
            (0, 400, 192, false), (100, 400, 192, true), (200, 255, 320, false),
            (300, 256, 224, true), (400, 400, 0, false), (500, 300, 32, false),
            (600, 300, 32, true), (1000, 300, 192, false), (1100, 300, 192, true),
        ] {
            let at = start + Duration::from_millis(ms);
            for w in [&mut current, &mut prior] {
                w.update(at, 8192*MIB, Some([6000*MIB, (6000 + room)*MIB]), || Ok(Some(local(6000, demoted, 6500))));
            }
            assert_eq!(current.hint(at), Hint { rebound_window: allow, ..prior.hint(at) });
            assert!(!prior.hint(at).rebound_window);
        }
        let later = start + Duration::from_millis(1500);
        assert_eq!(current.hint(later), Hint::default());
        current.update(later, 8192*MIB, None, || panic!("missing budget"));
        assert!(!current.hint(later).rebound_window);
    }

    #[test]
    fn v27_packing_needs_a_fresh_pair_and_never_tightens_upload_limits() {
        let start = Instant::now();
        let mut baseline = Watch { idle_enabled: true, scene_enabled: true, ..Watch::default() };
        let mut current = Watch { idle_enabled: true, scene_enabled: true, pack_enabled: true, ..Watch::default() };
        for (ms, room, demoted, pack) in [
            (0, 800, 0, false), (100, 800, 0, true), (200, 896, 0, false),
            (300, 970, 32, false), (400, 970, 32, true), (800, 660, 192, false),
            (900, 512, 384, true), (1000, 960, 0, false),
        ] {
            let at = start + Duration::from_millis(ms);
            for w in [&mut baseline, &mut current] {
                w.update(at, 8192*MIB, Some([6000*MIB, (6000 + room)*MIB]), || Ok(Some(local(6000, demoted, 6500))));
            }
            assert_eq!(current.hint(at), Hint { pack_local: pack, ..baseline.hint(at) });
            assert!(!baseline.hint(at).pack_local);
        }
        assert_eq!(current.hint(start + Duration::from_millis(1400)), Hint::default());
    }

    #[test]
    fn v26_scene_requires_two_samples_and_recovers_without_an_extra_reserve() {
        let start = Instant::now();
        let mut w = Watch { idle_enabled: true, scene_enabled: true, ..Watch::default() };
        let mut read = |ms, room: u64, demoted| {
            let at = start + Duration::from_millis(ms);
            w.update(at, 8192*MIB, Some([6000*MIB, (6000 + room)*MIB]), || Ok(Some(local(6000, demoted, 6500))));
            w.hint(at)
        };
        assert_eq!(read(0, 800, 0).scene_cap, None);
        assert_eq!(read(100, 800, 0).scene_cap, Some(128*MIB));
        assert_eq!(read(200, 720, 0).scene_cap, Some(128*MIB));
        assert_eq!(read(300, 720, 0).scene_cap, Some(64*MIB));
        let first = read(400, 720, 32);
        assert!(first.urgent && !first.mid_trim);
        assert!(read(500, 720, 32).mid_trim);
        let gap = read(900, 720, 36);
        assert!(!gap.mid_trim && gap.scene_cap.is_none());
        let recovering = read(1000, 900, 0);
        assert!(recovering.guard_growth && !recovering.mid_trim && recovering.scene_cap.is_none());
        assert!(read(1250, 900, 0).guard_growth);
        assert!(read(1500, 900, 0).guard_growth);
        assert!(!read(1750, 900, 0).guard_growth);
        assert!(!read(1850, 700, 32).mid_trim);
        assert!(read(1950, 700, 32).mid_trim);
        let later = start + Duration::from_millis(2400);
        assert_eq!(w.hint(later), Hint::default());
        w.update(later, 8192*MIB, None, || panic!("no budget"));
        assert!(!w.confirmed_low && !w.confirmed_demotion);
    }

    #[test]
    fn v25_idle_guard_requires_confirmation_and_sustained_recovery() {
        let t = Instant::now();
        let mut w = Watch { idle_enabled: true, ..Watch::default() };
        let mut prior = Watch::default();
        let mut step = |ms, room: u64, demoted| {
            let at = t + Duration::from_millis(ms);
            let sample = || Ok(Some(local(6000, demoted, 6500)));
            let dxgi = Some([6000*MIB, (6000 + room)*MIB]);
            w.update(at, 8192*MIB, dxgi, sample);
            prior.update(at, 8192*MIB, dxgi, sample);
            let h = w.hint(at);
            assert_eq!(Hint { idle_guard: false, ..h }, prior.hint(at));
            h.idle_guard
        };
        assert!(!step(0, 786, 0));
        assert!(!step(100, 720, 0));
        assert!(!step(200, 768, 0));
        assert!(!step(300, 720, 0));
        assert!(step(400, 534, 0));
        assert!(step(500, 896, 0));
        assert!(step(750, 895, 0));
        assert!(step(1000, 896, 0));
        assert!(step(1250, 896, 0));
        assert!(step(1500, 896, 0));
        assert!(!step(1750, 896, 0));
        assert!(step(1850, 1000, 32));
        assert_eq!(w.window.idle_starts, 2);
        assert_eq!(w.window.idle_samples, 7);
        assert_eq!(prior.window.idle_samples, 0);
    }

    #[test]
    fn v25_idle_guard_forgets_gaps_and_invalid_readings() {
        let t = Instant::now();
        let mut w = Watch { idle_enabled: true, ..Watch::default() };
        let free = Some([6000*MIB, 6650*MIB]);
        let sample = || Ok(Some(local(6000, 0, 6500)));
        w.update(t, 8192*MIB, free, sample);
        let end = t + FRESH + EVERY;
        w.update(end, 8192*MIB, free, sample);
        assert!(!w.hint(end).idle_guard);
        w.update(end + EVERY, 8192*MIB, free, sample);
        assert!(w.hint(end + EVERY).idle_guard);
        assert_eq!(w.hint(end + FRESH + EVERY*2), Hint::default());
        w.update(end + EVERY*2, 8192*MIB, free, || Ok(None));
        assert_eq!(w.hint(end + EVERY*2), Hint::default());
        w.update(end + EVERY*3, 8192*MIB, free, sample);
        assert!(!w.hint(end + EVERY*3).idle_guard);
    }

    #[test]
    fn v23_guard_needs_a_fresh_sample_and_never_raises_the_eviction_threshold() {
        let t = Instant::now();
        for (free, demoted, guard) in [(896,0,false), (895,0,true), (900,1,true), (700,0,true), (300,32,true)] {
            let mut w = Watch::default();
            w.update(t, 8192*MIB, Some([6000*MIB,(6000+free)*MIB]), || Ok(Some(local(6000,demoted,6100))));
            assert_eq!(w.hint(t).guard_growth, guard);
            assert_eq!(w.hint(t).urgent, demoted >= 32);
            assert_eq!(w.hint(t).pressure, free < 512 || demoted >= 8);
            assert_eq!(w.hint(t+FRESH+Duration::from_millis(1)), Hint::default());
        }
    }

    #[test]
    fn v22_wddm_modes_keep_the_dxgi_path() {
        for setting in ["0","false"," NO ","Off"] {
            assert_eq!(mode(Some(setting), || panic!("disabled")), Mode::Off);
        }
        assert_eq!(mode(None, || false), Mode::Off);
        assert_eq!(mode(Some("LOG"), || true), Mode::Observe);
        assert_eq!(mode(None, || true), Mode::Active);
    }

    #[test]
    fn v22_wddm_does_not_count_demotions_or_reserves_twice() {
        let t = Instant::now();
        let mem = [6500*MIB, 7100*MIB];
        let first = Look::new(t, 8041*MIB, mem, local(6700, 0, 7841)).unwrap();
        let later = Look::new(t, 8041*MIB, mem, local(6700, 200, 7641)).unwrap();
        assert_eq!(first.free, 200*MIB);
        assert_eq!(first.free, later.free);
        assert_eq!(later.ceiling, 6900*MIB);
        let capped = Look::new(t, 8041*MIB, [6840*MIB, 6850*MIB], later.local).unwrap();
        assert_eq!(capped.free, 10*MIB);
        assert_eq!(Look::new(t, 8041*MIB, [7000*MIB, 6650*MIB], later.local).unwrap().free, 0);
        for bad in [local(6020,0,5000),local(3000,3500,4000),local(6000,0,8500)] {
            assert!(Look::new(t, 8041*MIB, mem, bad).is_none());
        }
    }

    #[test]
    fn v22_wddm_only_fresh_valid_samples_can_act() {
        let t = Instant::now();
        let mut w = Watch::default();
        let good = Some([6000*MIB, 7100*MIB]);
        w.update(t, 8041*MIB, good, || Ok(Some(local(6000,32,6500))));
        assert_eq!(w.hint(t), Hint { hf4_burst: false, pressure: true, urgent: true, steady: false, guard_growth: true, idle_guard: false, scene_cap: None, mid_trim: false, pack_local: false, prefit: false, rebound_window: false, retire_early: false, retire_lead: false, priority_retire: false, demoted_pressure: false, cluster: false, recovering: false });
        assert_eq!(w.hint(t + FRESH + EVERY), Hint::default());
        w.update(t + EVERY/2, 8041*MIB, good, || panic!("early"));
        w.update(t + EVERY, 8041*MIB, good, || Ok(None));
        assert_eq!(w.hint(t + EVERY), Hint::default());
        w.update(t + EVERY*2, 8041*MIB, good, || Err(-1));
        w.update(t + EVERY*3, 8041*MIB, good, || panic!("retry too soon"));
        let retry = t + EVERY*2 + RETRY;
        w.update(retry, 8041*MIB, good, || Ok(Some(local(6000,0,6500))));
        assert!(w.hint(retry).steady);
        w.update(retry + EVERY, 8041*MIB, None, || panic!("missing DXGI"));
        assert_eq!(w.hint(retry + EVERY), Hint::default());
        assert_eq!((w.window.valid, w.window.missing, w.window.demotions, w.window.peak), (2,2,1,32*MIB));
    }

    #[test]
    fn v22_wddm_uses_hysteresis_without_relaxing_emergencies() {
        let t = Instant::now();
        let mut w = Watch::default();
        let mut step = |ms, room: u64, demoted| {
            let at = t + Duration::from_millis(ms);
            w.update(at, 8041*MIB, Some([6000*MIB, (6000 + room)*MIB]), || Ok(Some(local(6000,demoted,6500))));
            w.hint(at)
        };
        assert!(!step(0,512,0).pressure);
        assert!(step(100,511,0).pressure);
        assert!(step(200,850,0).pressure);
        assert!(step(300,639,0).pressure);
        assert!(step(400,640,0).pressure);
        assert!(step(2000,850,0).pressure); // no evidence over a pause
        assert!(step(2250,850,0).pressure);
        assert!(step(2500,850,0).pressure);
        assert!(!step(2750,850,0).pressure);
        assert!(step(2850,850,8).pressure);
        assert!(!step(2950,850,1).steady);
        assert!(step(3050,200,0).urgent);
    }
}
