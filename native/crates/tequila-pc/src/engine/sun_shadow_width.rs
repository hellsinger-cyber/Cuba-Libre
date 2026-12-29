//! How wide the engine's soft sun shadows may get (`LARP_SUN_SHADOW_WIDTH`, Private R4 default 75%, 0 keeps the original).
//!
//! From "Soft Shadows: Medium" up the filter of the sun's shadow map looks for what casts the shadow in a circle, and is as wide as it finds that to
//! be far away, but never wider than the circle. The engine lets that circle reach 96, 24, 24 and 8 texels in its four cascades. Gaps narrower than
//! that (blinds, leaves) blur into one another, and the few samples a frame leave noise there that an upscaler paints as brush strokes.
//!
//! The variable is how much of the engine's own limit is left, in percent (1 to 99). Only the radii the shaders are told become smaller. What the
//! engine itself works out from them, its min/max copies of the shadow map and the setting (on which god rays and fog hang) stay as they are.
//! Private R4 uses 75 when unset. Zero restores the original radii.

/// Where the engine's update of the sun's cascades (+0x97db60) puts the four radii among the shaders' numbers (table 1 +0xe0, bytes 96 to 111).
pub(super) const PUT: usize = 0x97_f527;
/// `vmovaps [rsi + 0xf0], xmm0`.
const CODE: [u8; 8] = [0xc5, 0xf8, 0x29, 0x86, 0xf0, 0x00, 0x00, 0x00];
/// The most the engine allows itself, in texels, one for each cascade.
const MOST: [f32; 4] = [96.0, 24.0, 24.0, 8.0];

/// Percent of the engine's own limit; none: its own.
pub(super) fn percent(said: &str) -> Option<f32> {
    let v: f32 = said.trim().trim_end_matches('%').trim_end().parse().ok()?;
    (1.0..100.0).contains(&v).then_some(v)
}

fn limits(percent: f32) -> [f32; 4] {
    MOST.map(|most| most * percent / 100.0)
}

// Optional comparison. The first cascade covers near detail. The last can
// skip the wide blocker search. Only tighten its two middle search caps.
// An explicit launch width always wins, including the original-width override.
fn distance_limits(explicit: Option<&str>, enabled: bool) -> Option<[f32; 4]> {
    if let Some(value) = explicit {
        return percent(value).map(limits);
    }
    let mut caps = limits(75.0);
    if enabled {
        caps[1] = 16.0;
        caps[2] = 14.0;
    }
    Some(caps)
}

/// `vminps xmm0, xmm0, [the limits behind this code]`, the engine's own store, `ret`, the limits.
fn stub(limits: [f32; 4]) -> [u8; 33] {
    let mut s = [0u8; 33];
    s[..8].copy_from_slice(&[0xc5, 0xf8, 0x5d, 0x05, 0x09, 0x00, 0x00, 0x00]);
    s[8..16].copy_from_slice(&CODE);
    s[16] = 0xc3;
    for (to, v) in s[17..].chunks_exact_mut(4).zip(limits) {
        to.copy_from_slice(&v.to_le_bytes());
    }
    s
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) {
    let said = std::env::var("LARP_SUN_SHADOW_WIDTH").ok();
    let distance = said.is_none() && std::env::var("CUBA_LIBRE_V12_DISTANCE_SHADOWS").as_deref() == Ok("1");
    let Some(limits) = distance_limits(said.as_deref(), distance) else {
        tracing::info!("the engine: soft sun shadows use the engine's full radii");
        return;
    };
    // SAFETY: by contract; the bytes are compared, and are one whole instruction that nothing jumps to.
    match unsafe { larp_loader::call_stub(base + PUT, &CODE, &stub(limits)) } {
        Ok(()) => tracing::info!("Cuba Libre 1.2: sun shadow distance tuning={distance}, maximum radii {limits:?} texels"),
        Err(e) => tracing::warn!("the engine: soft sun shadows stay as wide as they are: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v12_distance_changes_only_middle_caps_and_respects_overrides() {
        assert_eq!(distance_limits(None, false), Some(limits(75.0)));
        assert_eq!(distance_limits(None, true), Some([72.0, 16.0, 14.0, 6.0]));
        for opt in ["0", "off", "100", "40", "75", "80.25%"] {
            assert_eq!(distance_limits(Some(opt), true), percent(opt).map(limits));
        }
    }

    #[test]
    fn only_a_share_of_the_engines_limit_counts() {
        assert_eq!(limits(75.0), [72.0, 18.0, 18.0, 6.0]);
        assert_eq!(percent("10"), Some(10.0));
        assert_eq!(percent(" 12.5 % "), Some(12.5));
        for off in ["", "0", "-5", "100", "250", "off", "nan", "inf"] {
            assert_eq!(percent(off), None, "{off:?}");
        }
        assert_eq!(limits(25.0), [24.0, 6.0, 6.0, 2.0]);
    }

    /// Runs the changed code as the engine does: the radii in `xmm0`, its numbers at `rsi`.
    fn put(narrowed: bool, radii: [f32; 4]) -> [f32; 4] {
        #[repr(C, align(16))]
        struct Block([f32; 64]);
        // `push rsi; mov rsi, rcx; vmovups xmm0, [rdx]`, the engine's store, `pop rsi; ret`.
        let mut code = vec![0x56, 0x48, 0x89, 0xce, 0xc5, 0xf8, 0x10, 0x02];
        let at = code.len();
        code.extend_from_slice(&CODE);
        code.extend_from_slice(&[0x5e, 0xc3]);
        let mut block = Block([-1.0; 64]);
        // SAFETY: a page of our own with whole instructions; the block is as large as the store reaches.
        unsafe {
            use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            assert!(!page.is_null());
            page.copy_from_nonoverlapping(code.as_ptr(), code.len());
            if narrowed {
                larp_loader::call_stub(page as usize + at, &CODE, &stub(limits(10.0))).unwrap();
            }
            std::mem::transmute::<*mut u8, extern "system" fn(*mut Block, *const [f32; 4])>(page)(&mut block, &radii);
        }
        assert!(block.0[..60].iter().all(|v| *v == -1.0), "nothing else is written");
        block.0[60..].try_into().unwrap()
    }

    #[test]
    fn the_shaders_are_told_no_more_than_the_limit() {
        assert_eq!(put(false, [96.0, 24.0, 5.0, 8.0]), [96.0, 24.0, 5.0, 8.0]);
        let narrow = limits(10.0);
        assert_eq!(put(true, [96.0, 24.0, 24.0, 8.0]), narrow);
        // What is narrower already stays.
        assert_eq!(put(true, [3.0, 24.0, 1.5, 0.0]), [3.0, narrow[1], 1.5, 0.0]);
    }
}
