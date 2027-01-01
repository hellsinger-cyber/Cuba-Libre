//! Console builder workspace, based on aa-stdioh's Ememas07/tequila #153
//! (c7548a7a). Both Native build entry points in hooks_rays.rs ignore the
//! console notes pointer. The graphics and async lists own their DXR scratch
//! separately. This changes neither that memory nor BLAS/TLAS lifetimes.

use std::sync::OnceLock;

use super::State;
use crate::render::{buffers::Buffers, dlss_inputs::says, files, space::Space};
use crate::title::get;

// For the verified 1.0.2.1 image used by hooks::install. A queued creation
// has already stored the buffer object at this slot. Earlier creations keep
// their ordinary backing even if their descriptors are identical.
const BUILDER_NOTES: usize = 0x842_07B0;
const SMALL: u64 = 40 << 20;
const LARGE: u64 = 64 << 20;

fn expected(model: &str, len: u64) -> bool {
    matches!((model, len), ("Xbox Series S", SMALL) | ("Xbox Series X", LARGE))
}

/// # Safety
/// The object has just been created and its descriptor is alive for the call.
unsafe fn candidate(object: usize) -> Option<(u64, u64)> {
    // Same fields and stride mask as buffers::Seen::at. Require the primary
    // address, a UAV-only binding and the exact device-only memory flags.
    // SAFETY: the live descriptor supplied by the caller.
    unsafe {
        let stride = get::<u16>(object + 0xc) & 0x0fff;
        if stride != 4 {
            return None;
        }
        let len = u64::from(get::<u32>(object + 8)) * 4;
        if !matches!(len, SMALL | LARGE) || get::<u16>(object + 0xe) != 0x80 || get::<u16>(object + 0x10) != 0x1381 {
            return None;
        }
        Some((get::<u64>(object + 0x18), len))
    }
}

fn unused(space: &Space, buffers: &Buffers, object: usize, slot: Option<u64>, address: u64, len: u64) -> bool {
    if slot != Some(object as u64) || !space.unused_console_range(address, len) {
        return false;
    }
    // As in Buffers::created, retire only this object's previous incarnation.
    // Reclamation still follows the normal held-count and frame retirement path.
    buffers.released(object);
    true
}

/// # Safety
/// As for candidate. Called only after both Native builders are installed.
pub(super) unsafe fn omit_console_copy(s: &State, object: usize) -> bool {
    // SAFETY: the newly created object from the caller.
    let Some((address, len)) = (unsafe { candidate(object) }) else { return false };
    static ENABLED: OnceLock<bool> = OnceLock::new();
    let enabled = *ENABLED.get_or_init(|| says("LARP_PC_RAY_SCRATCH"));
    let model = crate::system::model();
    let slot = s.base.checked_add(BUILDER_NOTES).and_then(|at| files::word(at as u64));
    let owned = slot == Some(object as u64);
    let dxr = s.r.rays.on();
    let omit = enabled && dxr && expected(model, len) && unused(&s.r.space, &s.buffers, object, slot, address, len);
    tracing::info!(
        "PC renderer: v41_console_scratch_mib={} omit_copy={omit} enabled={enabled} dxr={dxr} model={model:?} exact_owner={owned}",
        len >> 20
    );
    omit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{space::{GRANULE, SPAN}, testgpu::Gpu};
    use std::sync::{Arc, atomic::Ordering::Relaxed};

    fn descriptor(len: u64) -> [u64; 9] {
        let mut words = [0; 9];
        words[1] = len / 4 | 4 << 32 | 0x80 << 48;
        words[2] = 0x1381;
        words[3] = 0x18_57be_0000;
        words
    }

    #[test]
    fn v41_workspace_requires_exact_shape_and_console() {
        // SAFETY: the complete descriptor belongs to this test.
        let read = |o: &[u64; 9]| unsafe { candidate(o.as_ptr() as usize) };
        for (model, len) in [("Xbox Series S", SMALL), ("Xbox Series X", LARGE)] {
            let o = descriptor(len);
            assert_eq!(read(&o), Some((o[3], len)));
            assert!(expected(model, len));
            assert!(!expected(model, SMALL + LARGE - len));
            assert!(!expected("", len));
            for (index, change) in [(1, 1), (1, 1 << 32), (1, 8 << 48), (2, 2)] {
                let mut other = o;
                other[index] ^= change;
                assert_eq!(read(&other), None);
            }
        }
    }

    #[test]
    fn v41_workspace_preserves_views_and_rejects_partial_overlap() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let buffers = Buffers::new(space.clone(), Box::new(|_| {}), Box::new(|_, _| {}));
        let o = descriptor(SMALL);
        let (object, address) = (o.as_ptr() as usize, o[3]);
        let slot = Some(object as u64);
        let try_at = |at, owner| unused(&space, &buffers, object, owner, at, SMALL);
        assert!(!try_at(address, None) && !try_at(address, Some(object as u64 + 8)));
        assert!(!try_at(0, slot) && !try_at(SPAN - SMALL + 1, slot) && !try_at(u64::MAX, slot));
        assert!(try_at(address, slot));
        assert_ne!(space.va(address), 0);
        assert_eq!(space.counts.backed.load(Relaxed), 0);

        // The last granule alone overlaps. A separate owner keeps its memory
        // and a later write still creates backing for an unallocated page.
        let last = address + SMALL - GRANULE;
        space.hold(last, GRANULE).expect("independent owner");
        assert!(!try_at(address, slot) && space.backed(last, GRANULE));
        assert!(try_at(address - GRANULE, slot));
        let bytes = [1u8, 2, 3, 4];
        // SAFETY: the four source bytes remain alive throughout this write.
        unsafe { space.write(address, bytes.as_ptr(), 4) }.expect("a later write");
        assert!(space.backed(address, 4) && !try_at(address, slot));
        space.let_go(last, GRANULE);
    }
}
