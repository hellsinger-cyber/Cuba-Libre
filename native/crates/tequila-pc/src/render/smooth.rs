//! Private R11 water-only denoising after the complete water resolve.
//! Adapted from Darner 7eff0099 and PengVIn (GPL-3.0-or-later).
use std::sync::{Mutex, MutexGuard, OnceLock, atomic::{AtomicU8, AtomicU64, Ordering::Relaxed}};
use super::{card, engine::Pipe, raw_shadows, recorder::Recorder, textures::Tex};

mod water;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WaterMode { Original, Adaptive, Fidelity, Legacy }

fn choose_water(setting: Option<&str>, enabled: bool, fidelity: bool) -> WaterMode {
    match setting {
        Some("original") => WaterMode::Original,
        Some("adaptive") => WaterMode::Adaptive,
        Some("fidelity") => WaterMode::Fidelity,
        _ if !enabled => WaterMode::Original,
        _ if !fidelity => WaterMode::Legacy,
        _ => WaterMode::Fidelity,
    }
}

fn water_mode() -> WaterMode {
    static MODE: OnceLock<WaterMode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = choose_water(
            std::env::var("CUBA_V44_WATER").ok().as_deref(),
            std::env::var("TEQUILA_R4_WATER").as_deref() != Ok("0"),
            std::env::var("TEQUILA_R6_WATER").as_deref() != Ok("0"),
        );
        tracing::info!(?mode, "Cuba Libre 4.4 water mode");
        mode
    })
}

// Keep immediate pressure protection. Detach after eight consecutive tight
// frames. Once detached, avoid reallocation on short rebounds.
const TIGHT_FRAMES: u8 = 8;
const CLEAR_FRAMES: u8 = 6;
static ADAPTIVE: AtomicU8 = AtomicU8::new(0);

fn next_adaptive(old: u8, tight: bool, free: Option<u64>) -> u8 {
    if tight { return old.saturating_add(1).min(TIGHT_FRAMES); }
    if old < TIGHT_FRAMES { return 0; }
    if !free.is_some_and(|n| n >= (384 << 20)) { return TIGHT_FRAMES; }
    if old >= TIGHT_FRAMES + CLEAR_FRAMES - 1 { 0 } else { old + 1 }
}

fn paused() -> bool {
    ADAPTIVE.load(Relaxed) >= TIGHT_FRAMES
}
fn held<T>(lock: &'static Mutex<T>) -> MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

fn size(tex: &Tex) -> [u32; 2] {
    [tex.title.width as u32, tex.title.height]
}

fn route(enabled: bool, rr: bool, tight: bool) -> u8 {
    if !enabled { 1 } else if rr { 2 } else if tight { 3 } else { 0 }
}

// Skip immediately on pressure. A single clear frame between two tight ones
// cannot build useful history. Wait that frame, never count dispatches as frames.
fn water_pressure(last: &AtomicU64, frame: u64, tight: bool) -> bool {
    if tight {
        last.store(frame, Relaxed);
        return true;
    }
    frame.checked_sub(last.load(Relaxed)).is_some_and(|gap| gap <= 1)
}

// Only damp repeated pressure around the existing 256 MiB boundary. Sample
// once per frame in card::look, never per dispatch. No extra DXGI query.
// 0 = settled, 1..=9 = a single event and up to eight clear frames,
// 10..=13 = renewed pressure, then one to three clear frames.
static RECOVERY: AtomicU8 = AtomicU8::new(0);
static HELD_PASSES: AtomicU64 = AtomicU64::new(0);

fn next_recovery(old: u8, tight: bool, free: Option<u64>) -> u8 {
    if tight {
        return if old == 0 || old == 1 { 1 } else { 10 };
    }
    // A missing reading cannot leave recovery latched indefinitely.
    // The existing water_pressure gate still handles the first clear frame.
    if free.is_none_or(|n| n >= (384 << 20)) { return 0; }
    match old {
        1..=8 | 10..=12 => old + 1,
        9 | 13 => 0,
        _ => 0,
    }
}

pub(super) fn water_frame(tight: bool, free: Option<u64>) {
    if water_mode() == WaterMode::Adaptive {
        let old = ADAPTIVE.load(Relaxed);
        let new = next_adaptive(old, tight, free);
        ADAPTIVE.store(new, Relaxed);
        if old >= TIGHT_FRAMES && new == 0 {
            tracing::info!("Cuba Libre 4.4 Adaptive water: budget recovered");
        }
    }
    // Even if no water is currently visible, pending lists can finish.
    water::collect(paused());
    static ENABLE: OnceLock<bool> = OnceLock::new();
    if !*ENABLE.get_or_init(|| super::dlss_inputs::says("CUBA_V391_WATER")) { return; }
    RECOVERY.store(next_recovery(RECOVERY.load(Relaxed), tight, free), Relaxed);
}

pub(super) fn held_water_passes() -> u64 {
    HELD_PASSES.load(Relaxed)
}

/// Called by pc-ahead after publishing its queue. Existing draw-time gates
/// remain in charge of actually applying the filter and allocating history.
pub(super) fn warm_water(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device) {
    if !super::dlss_inputs::says("TEQUILA_R21_WATER") {
        tracing::info!("Private R21: water program stays on demand (TEQUILA_R21_WATER=0)");
        return;
    }
    if water_mode() != WaterMode::Original && !card::tight() {
        water::warm_fidelity(device);
    }
}

impl Recorder {
    /// # Safety
    /// Called only from dispatch after the last group of the engine's resolve.
    pub(super) unsafe fn private_water(&mut self, pipe: Pipe) {
        if !self.hashes()[0].is_some_and(water::after) { return; }
        static LAST: AtomicU8 = AtomicU8::new(0);
        static LAST_TIGHT: AtomicU64 = AtomicU64::new(u64::MAX);
        static WARNED: AtomicU8 = AtomicU8::new(0);
        let enabled = water_mode() != WaterMode::Original;
        let now = self.shared().space.frames();
        let pressure = water_pressure(&LAST_TIGHT, now, card::tight());
        let recovering = RECOVERY.load(Relaxed) >= 10 || paused();
        let state = route(enabled, raw_shadows::rr_active(now), pressure || recovering);
        if state == 3 && !pressure && recovering {
            HELD_PASSES.fetch_add(1, Relaxed);
        }
        if state != 0 {
            if LAST.swap(state, Relaxed) != state {
                water::invalidate();
                let reason = ["", "disabled", "Ray Reconstruction", "low VRAM"][state as usize];
                tracing::info!(reason, "Tequila Private R21: water filter bypass");
            }
            return;
        }
        // SAFETY: this is the last operation on the current dispatch.
        match unsafe { self.gather_water(pipe) } {
            Ok(()) => if LAST.swap(4, Relaxed) != 4 {
                tracing::info!("Tequila Private R21: water reflections filtered");
            },
            Err(why) => {
                if LAST.swap(5, Relaxed) != 5 { water::invalidate(); }
                if WARNED.swap(1, Relaxed) == 0 {
                    tracing::warn!(why, "Tequila Private R21: original water retained");
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "smooth_tests.rs"]
mod tests;
