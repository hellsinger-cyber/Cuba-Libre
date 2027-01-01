//! Longer temporal dithering for hair, foliage, object fades and soft shadow edges.
//!
//! Adapted for Cuba Libre Native from freshdyn0's Ememas07/tequila PR #87
//! (8a68509899803328ee3264435da5468449f5d0bb), as shipped in RC1
//! 2e82406ddf1642a493c8ab3963adbd5f05d6d7cb, after LarpSandwich Native.
//! SPDX-License-Identifier: GPL-3.0-or-later
//!
//! Preserve the low three bits used for interleaved draws. Only update the
//! temporal index on the host. This adds no shader variants or GPU pass.
//! The sequence belongs to this renderer, starts afresh on each game start
//! and advances on a new eight-frame cycle, never on a generated picture.

use std::sync::Mutex;

pub(super) const BLOCK: u64 = 0x800;
const AT: usize = 0x5f0;
const SHORT: u32 = 8;
const LONG: u32 = 64;
type Words = [u32; 5];

/// The engine supplies the phase and its coordinates on two different grids.
fn number([n, x, y, col, row]: Words) -> Option<u32> {
    (n < SHORT && x == ((n & 1) | ((n >> 1) & 2)) && y == ((n >> 1) & 1) && col == n % 3 && row == n / 3).then_some(n)
}

#[derive(Default)]
struct Count {
    known: [usize; 8],
    last: u32,
    base: u32,
    writes: u64,
}

impl Count {
    fn next(&mut self, object: usize, n: u32) -> Option<u32> {
        if object == 0 { return None; }
        if !self.known.contains(&object) {
            // A plain zero-filled block also satisfies the signature.
            if n == 0 { return None; }
            *self.known.iter_mut().find(|p| **p == 0)? = object;
        }
        if n < self.last {
            self.base = (self.base + SHORT) % LONG;
        }
        self.last = n;
        Some(self.base + n)
    }
}

pub(super) struct Noise {
    enabled: bool,
    state: Mutex<Count>,
}

impl Noise {
    pub(super) fn new(enabled: bool) -> Self {
        Self { enabled, state: Mutex::default() }
    }

    /// # Safety
    /// The caller holds a writable non-texture lock. For a full write, the
    /// lock starts at the buffer's first byte and covers all `len` bytes.
    #[inline]
    pub(super) unsafe fn apply(&self, from: usize, object: usize, len: u64, range: [u64; 2]) {
        if !self.enabled || len != BLOCK || from == 0 || object == 0 || !matches!(range, [0, 0] | [0, BLOCK]) {
            return;
        }
        // SAFETY: the five words lie inside the full, still-open write lock.
        let at = (from + AT) as *mut u32;
        let words = unsafe { at.cast::<Words>().read_unaligned() };
        let Some(n) = number(words) else { return };
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(long) = state.next(object, n) else { return };
        if long == n { return; }
        // SAFETY: same lock. Never rewrite coordinates or unrelated fields.
        unsafe { at.write_unaligned(long) };
        state.writes += 1;
        let first = state.writes == 1;
        drop(state);
        if first {
            tracing::info!("Cuba Libre 3.1: temporal noise v31_noise_period=64");
        }
    }

    pub(super) fn line(&self) -> String {
        let writes = self.state.lock().unwrap_or_else(|e| e.into_inner()).writes;
        format!(" v31_noise_enabled={} v31_noise_writes={writes}", u8::from(self.enabled))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(n: u32) -> Words {
        [n, (n & 1) | ((n >> 1) & 2), (n >> 1) & 1, n % 3, n / 3]
    }

    #[test]
    fn v31_noise_signature_rejects_mismatches_and_unknown_zeros() {
        for (observed, n) in [([5, 3, 0, 2, 1], 5), ([2, 0, 1, 2, 0], 2), ([4, 2, 0, 1, 1], 4), ([7, 3, 1, 1, 2], 7), ([0; 5], 0)] {
            assert_eq!(number(observed), Some(n));
            for i in 0..5 {
                let mut other = observed;
                other[i] ^= 1;
                assert_eq!(number(other), None);
            }
        }
        assert_eq!(number(words(8)), None);
        let mut state = Count::default();
        for object in 1..=8 {
            assert_eq!(state.next(object, 0), None);
            assert_eq!(state.next(object, 1), Some(1));
        }
        assert_eq!(state.next(9, 2), None);
        assert_eq!(state.next(1, 0), Some(8));
        assert_eq!(state.next(1, 0), Some(8));
    }

    #[test]
    fn v31_noise_two_buffers_keep_phase_and_only_touch_the_index() {
        let sequence = Noise::new(true);
        let mut blocks = [[0xaau8; BLOCK as usize + 1]; 2];
        for frame in 1..=136u32 {
            let i = (frame & 1) as usize;
            // Deliberately unaligned. Both complete-write conventions are supported.
            let block = &mut blocks[i][1..];
            let bytes: Vec<u8> = words(frame % SHORT).into_iter().flat_map(u32::to_le_bytes).collect();
            block[AT..AT + 20].copy_from_slice(&bytes);
            let mut expected = block.to_vec();
            expected[AT..AT + 4].copy_from_slice(&(frame % LONG).to_le_bytes());
            let from = block.as_mut_ptr() as usize;
            // SAFETY: initialized private test buffer, handed over twice.
            unsafe {
                sequence.apply(from, 1 + i, BLOCK, [0, if i == 0 { 0 } else { BLOCK }]);
                sequence.apply(from, 1 + i, BLOCK, [0, BLOCK]);
            }
            assert_eq!(block, expected.as_slice());
        }
        assert_eq!(sequence.line(), " v31_noise_enabled=1 v31_noise_writes=113");
    }

    #[test]
    fn v31_noise_opt_out_and_partial_writes_are_untouched() {
        for enabled in [false, true] {
            let sequence = Noise::new(enabled);
            let mut block = [0u32; BLOCK as usize / 4];
            for n in [7, 1] {
                block[AT / 4..AT / 4 + 5].copy_from_slice(&words(n));
                let before = block;
                let from = block.as_mut_ptr() as usize;
                // SAFETY: all non-null pointers span the declared length.
                unsafe {
                    if n == 7 || !enabled {
                        sequence.apply(from, 1, BLOCK, [0, BLOCK]);
                    }
                    sequence.apply(0, 1, BLOCK, [0, BLOCK]);
                    sequence.apply(from, 0, BLOCK, [0, BLOCK]);
                    sequence.apply(from, 1, BLOCK - 4, [0, 0]);
                    for range in [[1, BLOCK], [0, BLOCK - 4], [4, 4], [8, 4], [0, u64::MAX]] {
                        sequence.apply(from, 1, BLOCK, range);
                    }
                }
                assert_eq!(block, before);
            }
            assert!(sequence.line().ends_with("v31_noise_writes=0"));
        }
    }

    /// A place in a drawn pixel, from its middle.
    fn halton(mut i: u32, base: u32) -> f64 {
        let (mut part, mut sum) = (1.0f64, 0.0);
        while i > 0 {
            part /= f64::from(base);
            sum += part * f64::from(i % base);
            i /= base;
        }
        sum - 0.5
    }

    /// The engine's noise in a drawn pixel.
    fn noise(x: f64, y: f64, n: u32) -> f64 {
        let n = 5.588238 * f64::from((n + 9) & 63);
        (52.98292 * (0.06711056 * (x + 0.5 + n) + 0.00583715 * (y + 0.5 + n)).fract()).fract()
    }

    /// How far numbers are from their mean.
    fn spread(all: &[f64]) -> f64 {
        let mean = all.iter().sum::<f64>() / all.len() as f64;
        (all.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / all.len() as f64).sqrt()
    }

    /// An even surface thinned out by the engine's noise, drawn two thirds as large as it is shown, in the 32 places of DLSS: how uneven what stands after 64 pictures is.
    #[test]
    fn v31_noise_reconstruction_reference_reduces_static_dots() {
        let uneven = |count: u32, covered: f64| {
            let shown: Vec<f64> = (0..24 * 24)
                .map(|i| {
                    let at = [f64::from(8 + i % 24) + 0.5, f64::from(8 + i / 24) + 0.5];
                    let (mut sum, mut all) = (0.0, 0.0);
                    for frame in 0..64 {
                        let place = [halton(frame % 32 + 1, 2), halton(frame % 32 + 1, 3)];
                        for d in 0..9 {
                            let p = [0, 1].map(|k| (at[k] / 1.5).floor() + f64::from([d % 3, d / 3][k]) - 1.0);
                            let far: f64 = [0, 1].map(|k| ((p[k] + 0.5 + place[k]) * 1.5 - at[k]).powi(2)).iter().sum();
                            let weight = (-far / (2.0 * 0.47 * 0.47)).exp();
                            sum += weight * f64::from(u8::from(noise(p[0], p[1], frame % count) <= covered));
                            all += weight;
                        }
                    }
                    sum / all
                })
                .collect();
            spread(&shown)
        };
        for covered in [0.15, 0.3, 0.5, 0.7] {
            let (short, long) = (uneven(SHORT, covered), uneven(LONG, covered));
            println!("{covered}: {short:.3} with eight, {long:.3} with 64");
            assert!(long < 0.6 * short, "{covered}: {short} {long}");
        }
    }
}
