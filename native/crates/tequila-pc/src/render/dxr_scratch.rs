//! Counters for the recorder-owned committed DXR work buffers. These are
//! resource widths, not a measure of DXGI residency or AS result storage.
//! No shared GPU addresses, cross-list leases or changes to queue ordering.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

const MIB: u64 = 1 << 20;
pub(crate) const SMALL: u64 = 16 * MIB;
const NORMAL: u64 = 32 * MIB;

/// An opt-out brings back the old allocation policy, with the same counters.
pub(crate) fn enabled() -> bool {
    static POLICY: OnceLock<bool> = OnceLock::new();
    *POLICY.get_or_init(|| {
        let eligible = super::super::card::small_vram()
            && super::super::card::get().is_some_and(|c| c.vendor == super::super::driver_profile::NVIDIA);
        let on = eligible && !std::env::var("CUBA_V22_DXR_SCRATCH")
            .is_ok_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
        tracing::info!("Cuba Libre 2.2: adaptive private DXR bench = {on} (CUBA_V22_DXR_SCRATCH)");
        on
    })
}

/// The small class is only for first use with a small inline batch. Never
/// shrink a live recorder. Mandatory growth always follows the legacy path.
pub(crate) fn capacity(first_small_batch: bool, required: u64) -> u64 {
    if first_small_batch && required <= SMALL / 4 {
        SMALL
    } else {
        required.next_power_of_two().max(NORMAL)
    }
}

/// A capacity split that would have fitted the old class is a hint that this
/// recorder is busy. Offer one upgrade after two such splits, never under
/// pressure. If it fails the existing buffer still fits the individual job.
#[derive(Default)]
pub(crate) struct SplitHistory {
    extra: u8,
    attempted: bool,
}

impl SplitHistory {
    pub(crate) fn consider(&mut self, capacity: u64, used: u64, next: u64, short: bool, stats: &Stats) -> bool {
        if capacity != SMALL || next > SMALL || used + next <= capacity || used + next > NORMAL {
            return false;
        }
        stats.extra_splits.fetch_add(1, Relaxed);
        self.extra = self.extra.saturating_add(1);
        if self.extra < 2 || short || self.attempted {
            return false;
        }
        self.attempted = true;
        true
    }
}

#[derive(Default)]
struct Totals {
    recorders: [u64; 2],
    bytes: [u64; 2],
    retired: u64,
    peak: u64,
    allocations: u64,
}

impl Totals {
    fn live(&self) -> u64 {
        self.bytes[0] + self.bytes[1] + self.retired
    }
}

#[derive(Default)]
pub(crate) struct Stats {
    totals: Mutex<Totals>,
    request: AtomicU64,
    notes: AtomicU64,
    used: AtomicU64,
    extra_splits: AtomicU64,
    // Mirror just the deferred tickets for the lock-free one-second trace.
    retired_wait: AtomicU64,
    retired_out: AtomicU64,
}

/// This ticket follows the buffer into the existing deferred release list.
/// Allocation and destruction are rare. Normal builds need no lock.
pub(crate) struct Ticket {
    stats: Arc<Stats>,
    queue: usize,
    bytes: u64,
    retired: bool,
}

impl Ticket {
    pub(crate) fn retire(mut self) -> Self {
        {
            let mut t = self.stats.lock();
            t.recorders[self.queue] -= 1;
            t.bytes[self.queue] -= self.bytes;
            t.retired += self.bytes;
            self.stats.retired_wait.store(t.retired, Relaxed);
        }
        self.retired = true;
        self
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut t = self.stats.lock();
        if self.retired {
            t.retired -= self.bytes;
            self.stats.retired_wait.store(t.retired, Relaxed);
            self.stats.retired_out.fetch_add(self.bytes, Relaxed);
        } else {
            t.recorders[self.queue] -= 1;
            t.bytes[self.queue] -= self.bytes;
        }
    }
}

impl Stats {
    pub(crate) fn trace_retirement(&self, line: &mut String) {
        use std::fmt::Write;
        let _ = write!(line, " v40_scratch_wait_bytes={} sum_v40_scratch_out_bytes={}",
            self.retired_wait.load(Relaxed), self.retired_out.load(Relaxed));
    }

    fn lock(&self) -> MutexGuard<'_, Totals> {
        self.totals.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn allocated(self: &Arc<Self>, compute: bool, bytes: u64) -> Ticket {
        let q = usize::from(compute);
        let mut t = self.lock();
        t.recorders[q] += 1;
        t.bytes[q] += bytes;
        t.allocations += 1;
        t.peak = t.peak.max(t.live());
        Ticket { stats: self.clone(), queue: q, bytes, retired: false }
    }

    #[inline]
    fn raise(counter: &AtomicU64, value: u64) {
        if value > counter.load(Relaxed) {
            counter.fetch_max(value, Relaxed);
        }
    }

    #[inline]
    pub(crate) fn requested(&self, request: u64, notes: u64) {
        Self::raise(&self.request, request);
        Self::raise(&self.notes, notes);
    }

    #[inline]
    pub(crate) fn used(&self, used: u64) {
        Self::raise(&self.used, used);
    }

    pub(crate) fn line(&self) -> String {
        let t = self.lock();
        format!(
            "v22_scratch_live_mib={} peak_mib={} retired_mib={} gfx_recorders={} compute_recorders={} gfx_mib={} compute_mib={} allocs={} job_max_bytes={} notes_max_bytes={} bench_used_max_bytes={} compact_splits={}",
            t.live() / MIB, t.peak / MIB, t.retired / MIB, t.recorders[0], t.recorders[1],
            t.bytes[0] / MIB, t.bytes[1] / MIB, t.allocations, self.request.load(Relaxed),
            self.notes.load(Relaxed), self.used.load(Relaxed), self.extra_splits.load(Relaxed)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v22_scratch_small_first_use_and_full_growth() {
        assert_eq!(capacity(false, 256), NORMAL);
        assert_eq!(capacity(true, 4 * MIB), SMALL);
        assert_eq!(capacity(true, 4 * MIB + 1), NORMAL);
        assert_eq!(capacity(false, SMALL + 256), NORMAL);
        for small in [false, true] {
            for n in [1, 257, 16 * MIB, 17 * MIB, 32 * MIB, 32 * MIB + 1, 85 * MIB] {
                assert!(capacity(small, n) >= n);
            }
            assert_eq!(capacity(small, NORMAL + 1), 64 * MIB);
        }
    }

    #[test]
    fn v22_scratch_pressure_postpones_optional_upgrade_and_failure_cannot_loop() {
        let mut h = SplitHistory::default();
        let stats = Stats::default();
        assert!(!h.consider(NORMAL, NORMAL, MIB, false, &stats));
        assert!(!h.consider(SMALL, SMALL - MIB, MIB, false, &stats));
        assert!(!h.consider(SMALL, MIB, SMALL + 1, false, &stats));
        assert!(!h.consider(SMALL, SMALL, MIB, false, &stats));
        assert!(!h.consider(SMALL, SMALL, MIB, true, &stats));
        assert!(h.consider(SMALL, SMALL, MIB, false, &stats));
        assert!(!h.consider(SMALL, SMALL, MIB, false, &stats));
        assert_eq!(stats.extra_splits.load(Relaxed), 4);
    }

    #[test]
    fn v22_scratch_old_generation_counts_until_retirement() {
        let stats = Arc::new(Stats::default());
        let first = stats.allocated(false, SMALL);
        let second = stats.allocated(true, NORMAL);
        let larger = stats.allocated(false, NORMAL);
        let old = first.retire();
        {
            let t = stats.lock();
            assert_eq!(t.recorders, [1, 1]);
            assert_eq!(t.bytes, [NORMAL, NORMAL]);
            assert_eq!(t.retired, SMALL);
            assert_eq!(stats.retired_wait.load(Relaxed), SMALL);
            assert_eq!(stats.retired_out.load(Relaxed), 0);
            assert_eq!(t.live(), 80 * MIB);
        }
        drop(old);
        assert_eq!(stats.lock().live(), 64 * MIB);
        drop((larger, second));
        assert_eq!(stats.retired_wait.load(Relaxed), 0);
        assert_eq!(stats.retired_out.load(Relaxed), SMALL);
        let t = stats.lock();
        assert_eq!(t.live(), 0);
        assert_eq!(t.peak, 80 * MIB);
        assert_eq!(t.recorders, [0, 0]);
        assert_eq!(t.allocations, 3);
    }

    #[test]
    fn v22_scratch_distinguishes_dxr_notes_from_total_requested_and_high_water() {
        let stats = Stats::default();
        stats.requested(2048, 1024);
        stats.requested(4096, 768);
        stats.used(5120);
        stats.used(256);
        assert_eq!(stats.request.load(Relaxed), 4096);
        assert_eq!(stats.notes.load(Relaxed), 1024);
        assert_eq!(stats.used.load(Relaxed), 5120);
    }
}
