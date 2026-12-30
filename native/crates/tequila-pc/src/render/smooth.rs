//! Private R11 water-only denoising after the complete water resolve.
//! Adapted from Darner 7eff0099 and PengVIn (GPL-3.0-or-later).
use std::sync::{Mutex, MutexGuard, OnceLock, atomic::{AtomicU8, AtomicU64, Ordering::Relaxed}};
use super::{card, engine::Pipe, raw_shadows, recorder::Recorder, textures::Tex};

mod water;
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

/// Called by pc-ahead after publishing its queue. Existing draw-time gates
/// remain in charge of actually applying the filter and allocating history.
pub(super) fn warm_water(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device) {
    if !super::dlss_inputs::says("TEQUILA_R21_WATER") {
        tracing::info!("Private R21: water program stays on demand (TEQUILA_R21_WATER=0)");
        return;
    }
    if std::env::var("TEQUILA_R4_WATER").as_deref() != Ok("0") && !card::tight() {
        water::warm_fidelity(device);
    }
}

impl Recorder {
    /// # Safety
    /// Called only from dispatch after the last group of the engine's resolve.
    pub(super) unsafe fn private_water(&mut self, pipe: Pipe) {
        if !self.hashes()[0].is_some_and(water::after) { return; }
        static ENABLED: OnceLock<bool> = OnceLock::new();
        static LAST: AtomicU8 = AtomicU8::new(0);
        static LAST_TIGHT: AtomicU64 = AtomicU64::new(u64::MAX);
        static WARNED: AtomicU8 = AtomicU8::new(0);
        let enabled = *ENABLED.get_or_init(|| std::env::var("TEQUILA_R4_WATER").as_deref() != Ok("0"));
        let now = self.shared().space.frames();
        let state = route(enabled, raw_shadows::rr_active(now), water_pressure(&LAST_TIGHT, now, card::tight()));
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
