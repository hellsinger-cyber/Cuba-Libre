//! Sparse backing for Native's hair strand buffer. Adapted from aa-stdioh,
//! Ememas07/tequila #157 (122fa469, GPL-3.0-or-later). Layout from recompdev #634.
//!
//! The title allocates 45–120 MiB but only seven ranges are active each frame.
//! The address, descriptors, shaders and strand budget stay unchanged. Seed
//! the start, middle and end, then map additional 2 MiB pieces in pairs after
//! the title partitions the buffer and before it records the frame's commands.
//! Space uses its regular GPU upload heaps, mapping queue and frame retirement.
//! Never reuse a tile during the lifetime of the buffer, even after an empty frame.
//!
//! LARP_PC_DYNAMIC_HAIR=0, an unknown layout or an unsafe address all use
//! ordinary whole-buffer allocation.
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::{STATE, State, listening};
use crate::render::buffers::Buffers;
use crate::render::dlss_inputs::says;
use crate::render::files;
use crate::render::space::{GRANULE, STEP, Space};
use crate::system::{memory, pieces};
use crate::title::get;

/// Makes the buffer, and writes down where it is when it has its memory already.
const MAKE: usize = 0x0570_1E00;
const MAKE_BYTES: &[u8] = &[0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x60];
/// Deals it out, once a frame, as the last step of what gets the strands ready.
const DEAL: usize = 0x00C1_E9B0;
const DEAL_BYTES: &[u8] = &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20];
/// The engine's pointer to the buffer, and the parts: where each begins and its bytes, two `u32`s.
const POINTER: usize = 0x07C1_77F0;
const DEALT: usize = 0x07C1_7800;
const PARTS: usize = 7;
/// What else has to be there: who writes the pointer, the first part and the last one.
const CODE: &[(usize, &[u8])] = &[
    (0x0570_1E63, &[0x48, 0x89, 0x05, 0x86, 0x59, 0x51, 0x02]),
    (0x00C1_EAF5, &[0xC7, 0x05, 0x01, 0x8D, 0xFF, 0x06, 0x00, 0x00, 0x00, 0x00]),
    (0x00C1_EBEA, &[0x89, 0x05, 0x44, 0x8C, 0xFF, 0x06]),
];

/// How large it is, by setting (the engine's function at 0xCB_D480).
const SIZES: [u64; 4] = [45 << 20, 60 << 20, 90 << 20, 120 << 20];
/// Raw words of four bytes that programs read and write.
const STRIDE: u16 = 4;
const BIND: u16 = 0x88;
const RAW: u16 = 0x1380;
const FORM: u16 = 0x1F80;

/// At most 60 bits even for the 120 MiB budget.
const PIECE: u64 = 2 << 20;

type Parts = [[u32; 2]; PARTS];

fn count(len: u64) -> u32 {
    len.div_ceil(PIECE) as u32
}

/// Every piece of a buffer, one bit each.
fn all(len: u64) -> u64 {
    u64::MAX >> (64 - count(len))
}

/// The pieces the parts lie in. `None`: one does not end in the buffer.
fn touched(parts: &Parts, len: u64) -> Option<u64> {
    parts.iter().filter(|part| part[1] != 0).try_fold(0, |pieces, &[begins, bytes]| {
        let (begins, end) = (u64::from(begins), u64::from(begins) + u64::from(bytes));
        (end <= len).then(|| (begins / PIECE..=(end - 1) / PIECE).fold(pieces, |pieces, i| pieces | 1 << i))
    })
}

/// They and their neighbours: memory comes by twos, so that it comes less often.
fn by_twos(pieces: u64, len: u64) -> u64 {
    const EVEN: u64 = 0x5555_5555_5555_5555;
    (pieces | (pieces & EVEN) << 1 | (pieces >> 1) & EVEN) & all(len)
}

/// What the street needs, at each of the three places where parts begin: it is there from the start, when nobody minds a long frame.
fn at_first(len: u64) -> u64 {
    let (middle, last) = (len / 2 / PIECE, u64::from(count(len)) - 1);
    (0b1111 | 0b11 << middle | 1 << last | 1 << (last - 1)) & all(len)
}

/// The runs of bits: where each begins and how many they are.
fn runs(mut pieces: u64) -> impl Iterator<Item = (u64, u64)> {
    std::iter::from_fn(move || {
        let from = (pieces != 0).then(|| pieces.trailing_zeros())?;
        let n = (pieces >> from).trailing_ones();
        pieces &= !((u64::MAX >> (64 - n)) << from);
        Some((from.into(), n.into()))
    })
}

/// The buffer as it is now.
struct Hair {
    object: usize,
    address: u64,
    len: u64,
    /// The pieces with memory, and how it was asked for: that is how it is let go.
    held: u64,
    holds: Vec<(u64, u64)>,
    /// The processor has memory at these addresses too: a piece begins with its bytes, as the whole buffer would.
    beside: bool,
    /// Something was not as it always is: all of it gets memory.
    whole: bool,
    failed: bool,
}

impl Hair {
    fn new(object: usize, address: u64, len: u64, beside: bool) -> Hair {
        Hair { object, address, len, held: 0, holds: Vec::new(), beside, whole: false, failed: false }
    }

    /// Memory behind these pieces as well.
    fn hold(&mut self, space: &Space, pieces: u64) -> Result<(), String> {
        for (from, n) in runs(pieces & !self.held) {
            let (at, bytes) = (self.address + from * PIECE, (n * PIECE).min(self.len - from * PIECE));
            // HF6 already uses GPU_UPLOAD with its normal driver fallback.
            // reserve_hair prevents any CPU view from claiming a missing tile.
            space.hold(at, bytes)?;
            if self.beside {
                // SAFETY: first_bytes verified permanent CPU memory for the
                // entire range. The title has yet to record use of this piece.
                if let Err(why) = unsafe { space.write(at, at as *const u8, bytes) } {
                    space.let_go(at, bytes);
                    return Err(why);
                }
            }
            self.holds.push((at, bytes));
            self.held |= (u64::MAX >> (64 - n)) << from;
        }
        Ok(())
    }

    fn let_go(&mut self, space: &Space) {
        space.release_hair(self.address, self.len);
        self.holds.drain(..).for_each(|(at, bytes)| space.let_go(at, bytes));
        self.held = 0;
    }

    /// Called only after the engine has finished partitioning the frame.
    fn dealt(&mut self, space: &Space, parts: &Parts) {
        if self.held == all(self.len) {
            return;
        }
        let wanted = match touched(parts, self.len) {
            Some(pieces) if !self.whole => pieces,
            _ => {
                if !self.whole {
                    tracing::warn!("PC renderer: hair: invalid strand ranges {parts:x?}, backing the whole buffer");
                    self.whole = true;
                }
                all(self.len)
            }
        };
        if wanted & !self.held == 0 {
            return;
        }
        if let Err(why) = self.hold(space, by_twos(wanted, self.len)) {
            // Keep every successful hold. Retry missing pieces only, including
            // this frame, without dropping or overwriting existing strand data.
            if !self.failed {
                tracing::warn!(why, "PC renderer: hair: allocation failed, requesting full backing");
            }
            self.whole = true;
            if let Err(why) = self.hold(space, all(self.len)) {
                if !self.failed {
                    tracing::error!(why, "PC renderer: hair: {} of {} MiB available, retrying next frame", self.mib(), self.len >> 20);
                }
                self.failed = true;
                return;
            }
        }
        self.failed = false;
        tracing::info!("PC renderer: hair: {} of {} MiB backed, {} MiB nonlocal", self.mib(), self.len >> 20, self.beside_card(space));
    }

    fn beside_card(&self, space: &Space) -> u64 {
        self.holds.iter().map(|&(at, bytes)| space.beside_card(at, bytes)).sum::<u64>() >> 20
    }

    fn mib(&self) -> u64 {
        self.holds.iter().map(|(_, bytes)| bytes).sum::<u64>() >> 20
    }
}

static HAIR: Mutex<Option<Hair>> = Mutex::new(None);
// Buffer creation and release are hot paths. Avoid locking for unrelated objects.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static O_MAKE: AtomicUsize = AtomicUsize::new(0);
static O_DEAL: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// The engine makes the buffer, on this thread.
    static MAKING: Cell<bool> = const { Cell::new(false) };
}

fn hair() -> MutexGuard<'static, Option<Hair>> {
    HAIR.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Its bytes, if everything about the object is as it always is.
///
/// # Safety
/// `object` is a buffer object of the engine's, alive for the call.
unsafe fn looks_right(object: usize) -> Option<(u64, u64)> {
    // SAFETY: the caller's.
    unsafe {
        let stride = get::<u16>(object + 0xc) & 0xfff;
        let len = u64::from(get::<u32>(object + 8)) * u64::from(stride);
        // Match Buffers::Seen. Coherent or nested buffers must go through its normal path.
        let flags = get::<u16>(object + 0x10);
        let right = stride == STRIDE && SIZES.contains(&len) && get::<u16>(object + 0xe) == BIND
            && flags & FORM == RAW && flags & 0x2040 == 0 && flags & 3 < 2;
        right.then(|| (get(object + 0x18), len))
    }
}

/// # Safety
/// Called from the creation hook for a live buffer after successful creation.
pub(super) unsafe fn taken(s: &State, object: usize) -> bool {
    if MAKING.get() && object != 0 {
        let mut current = hair();
        // SAFETY: the live object from the caller.
        if unsafe { take(&mut current, object, &s.r.space, &s.buffers, first_bytes) } {
            ACTIVE.store(object, Ordering::Release);
            return true;
        }
    }
    // A previous buffer can be recreated with a different layout in place.
    released(&s.r.space, object);
    false
}

pub(super) fn released(space: &Space, object: usize) {
    if object != 0 && ACTIVE.load(Ordering::Acquire) == object {
        let mut current = hair();
        if let Some(mut old) = current.take_if(|h| h.object == object) {
            ACTIVE.store(0, Ordering::Release);
            old.let_go(space);
        }
    }
}

/// A pool range has no CPU copy. Other ranges are eligible only if all
/// their bytes belong to permanent pieces, including across adjacent pieces.
fn first_bytes(address: u64, len: u64) -> Option<bool> {
    if len == 0 || !Space::holds(address, len) {
        return None;
    }
    let end = address + len;
    if memory::in_pool(address) {
        // Pool pages are 64 KiB. Check the interior too, in case the two
        // endpoints are in different pools with other memory between them.
        let next = (address + 1).next_multiple_of(GRANULE);
        return ((next..end).step_by(GRANULE as usize).all(memory::in_pool) && memory::in_pool(end - 1)).then_some(false);
    }
    let mut at = address;
    while at < end {
        at = pieces::around(at as usize)?.to as u64;
    }
    Some(true)
}

/// # Safety
/// As [`looks_right`]. If `first` returns Some(true), the entire CPU range
/// must stay readable for the lifetime of the buffer.
unsafe fn take(hair: &mut Option<Hair>, object: usize, space: &Space, buffers: &Buffers, first: impl FnOnce(u64, u64) -> Option<bool>) -> bool {
    // SAFETY: the caller's.
    let Some((address, len)) = (unsafe { looks_right(object) }) else { return false };
    // (Made again where it was: it keeps what it has.)
    if hair.as_ref().is_some_and(|h| (h.object, h.address, h.len) == (object, address, len)) {
        return true;
    }
    if !Space::holds(address, len) || address / STEP != (address + len - 1) / STEP {
        tracing::warn!("PC renderer: hair: invalid range or window boundary, using the whole buffer");
        return false;
    }
    let Some(beside) = first(address, len) else {
        tracing::warn!("PC renderer: hair: memory can be released, using the whole buffer");
        return false;
    };
    if let Err(why) = space.reserve_hair(address, len) {
        tracing::warn!(why, "PC renderer: hair: using the whole buffer");
        return false;
    }
    // (Where something lay before, the card may still see its old memory, which is somebody else's by now: there it gets its own at once.)
    let old = (0..u64::from(count(len))).filter(|i| !space.shows_nothing(address + i * PIECE, PIECE.min(len - i * PIECE))).fold(0, |old, i| old | 1 << i);
    let mut new = Hair::new(object, address, len, beside);
    if let Err(why) = new.hold(space, at_first(len) | old) {
        tracing::warn!(why, "PC renderer: hair: no memory in pieces");
        new.let_go(space);
        return false;
    }
    // (What the object was before is over, as when any buffer is made again.)
    buffers.released(object);
    tracing::info!("PC renderer: hair: {} of {} MiB at {address:#x} backed, {} MiB nonlocal", new.mib(), len >> 20, new.beside_card(space));
    if let Some(mut old) = hair.replace(new) {
        old.let_go(space);
    }
    true
}

extern "system" fn make(a: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: the engine's function as it was, with its own arguments.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(O_MAKE.load(Ordering::Acquire)) };
    let before = MAKING.replace(true);
    let result = original(a, b, c, d);
    MAKING.set(before);
    listening("the hair's buffer", |s| {
        let mut current = hair();
        // SAFETY: a variable of the engine's just written on this thread.
        let now = unsafe { get::<usize>(s.base + POINTER) };
        if let Some(mut old) = current.take_if(|h| h.object != now) {
            ACTIVE.store(0, Ordering::Release);
            old.let_go(&s.r.space);
        }
    });
    result
}

extern "system" fn deal(a: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: as above.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(O_DEAL.load(Ordering::Acquire)) };
    let result = original(a, b, c, d);
    if ACTIVE.load(Ordering::Acquire) == 0 {
        return result;
    }
    listening("the hair's parts", |s| {
        let mut hair = hair();
        // SAFETY: variables of the engine's, just written on this thread.
        let (now, parts) = unsafe { (get::<usize>(s.base + POINTER), get::<Parts>(s.base + DEALT)) };
        if let Some(h) = hair.as_mut().filter(|h| h.object == now) {
            h.dealt(&s.r.space, &parts);
        }
    });
    result
}

/// Optional code can be absent, including in the renderer's partial test image.
/// A checked read lets the ordinary buffer path handle that case.
fn matches_code(base: usize, offset: usize, expected: &[u8]) -> bool {
    let Some(address) = base.checked_add(offset) else { return false };
    let mut bytes = [0; 16];
    let Some(found) = bytes.get_mut(..expected.len()) else { return false };
    files::copied(address as u64, found) && found == expected
}

/// Puts both in place if it is asked for and the code is known. Else the buffer has its memory as ever.
///
/// # Safety
/// The image at `base` is mapped for good, and none of its code runs yet.
pub(super) unsafe fn install(base: usize) {
    if STATE.get().is_none() || !says("LARP_PC_DYNAMIC_HAIR") {
        return;
    }
    // Check both entries and all three data references before changing either entry.
    let other = [(DEAL, DEAL_BYTES), (MAKE, MAKE_BYTES)].into_iter().chain(CODE.iter().copied())
        .find(|&(at, code)| !matches_code(base, at, code));
    if let Some((at, _)) = other {
        tracing::warn!("PC renderer: hair: other code at +{at:#x}, the buffer has memory as a whole");
        return;
    }
    if files::word((base + POINTER) as u64).is_none() || !files::copied((base + DEALT) as u64, &mut [0; size_of::<Parts>()]) {
        tracing::warn!("PC renderer: hair: missing partition table, using the whole buffer");
        return;
    }
    // SAFETY: the caller's; the first bytes are whole instructions without branches or operands relative to them, and are compared there.
    let done = unsafe {
        larp_loader::detour(base + DEAL, DEAL_BYTES, &[], deal as *const () as usize, &O_DEAL)
            .and_then(|()| larp_loader::detour(base + MAKE, MAKE_BYTES, &[], make as *const () as usize, &O_MAKE))
    };
    match done {
        Ok(()) => tracing::info!("PC renderer: hair: its buffer gets memory in pieces"),
        Err(e) => tracing::warn!("PC renderer: hair: the buffer has memory as a whole: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering::Relaxed;

    use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualFree};

    use super::*;
    use crate::render::space::Wants;
    use crate::render::testgpu::Gpu;

    const LEN: u64 = 90 << 20;
    const MIB: u32 = 1 << 20;

    fn parts(some: &[[u32; 2]]) -> Parts {
        let mut parts = Parts::default();
        parts[..some.len()].copy_from_slice(some);
        parts
    }

    /// A buffer object of the engine's.
    fn object(address: u64, len: u64, stride: u16, bind: u16, flags: u16) -> Box<[u64; 9]> {
        let mut o = Box::new([0u64; 9]);
        o[1] = len / u64::from(stride) | u64::from(stride) << 32 | u64::from(bind) << 48;
        o[2] = u64::from(flags);
        o[3] = address;
        o
    }

    fn at(o: &[u64; 9]) -> usize {
        o.as_ptr() as usize
    }

    #[test]
    fn optional_hooks_reject_absent_and_modified_code() {
        assert!(!matches_code(0, 0, MAKE_BYTES));
        assert!(!matches_code(usize::MAX, DEAL, DEAL_BYTES));
        let code = MAKE_BYTES.as_ptr() as usize;
        assert!(matches_code(code, 0, MAKE_BYTES));
        assert!(!matches_code(code, 0, DEAL_BYTES));
    }

    #[test]
    fn parts_at_the_start_in_the_middle_and_at_the_end_name_their_pieces() {
        assert_eq!(touched(&Parts::default(), LEN), Some(0), "nobody has hair");
        // Two frames in a row, as they were seen.
        assert_eq!(touched(&parts(&[[0, 2 * MIB + 1], [88 * MIB - 1, 2 * MIB + 1]]), LEN), Some(0b11 | 0b11 << 43));
        assert_eq!(touched(&parts(&[[88 * MIB, 2 * MIB], [0, 2 * MIB], [45 * MIB, MIB + 1]]), LEN), Some(1 | 0b11 << 22 | 1 << 44));
        assert_eq!(touched(&parts(&[[90 * MIB, 0]]), LEN), Some(0), "an empty part lies nowhere");
        assert_eq!(touched(&parts(&[[89 * MIB, MIB + 1]]), LEN), None);
        assert_eq!(touched(&parts(&[[u32::MAX, u32::MAX]]), LEN), None);
    }

    #[test]
    fn memory_comes_by_twos_and_never_past_the_end() {
        assert_eq!(by_twos(0, LEN), 0);
        assert_eq!(by_twos(0b1, LEN), 0b11);
        assert_eq!(by_twos(0b1000, LEN), 0b1100);
        assert_eq!(by_twos(1 << 44, LEN), 1 << 44, "the last of 45 has no neighbour");
        for len in SIZES {
            assert_eq!(all(len).count_ones(), count(len));
            assert_eq!(by_twos(all(len), len), all(len));
            assert_eq!(at_first(len) & !all(len), 0);
            assert!(at_first(len) & 1 << (count(len) - 1) != 0 && at_first(len).count_ones() <= 8);
        }
    }

    #[test]
    fn runs_are_the_same_bits() {
        assert_eq!(runs(0).count(), 0);
        assert_eq!(runs(0b1011 | 1 << 63).collect::<Vec<_>>(), [(0, 2), (3, 1), (63, 1)]);
        assert_eq!(runs(u64::MAX).collect::<Vec<_>>(), [(0, 64)]);
    }

    #[test]
    fn only_what_looks_as_it_always_does_is_taken_for_it() {
        const AT: u64 = 0x1_6452_0000;
        // SAFETY: objects of the test's.
        let looks = |o: Box<[u64; 9]>| unsafe { looks_right(at(&o)) };
        for len in SIZES {
            assert_eq!(looks(object(AT, len, 4, BIND, 0x1385)), Some((AT, len)));
        }
        for other in [
            object(AT, 89 << 20, 4, BIND, 0x1385),
            object(AT, LEN, 36, BIND, 0x1385),
            object(AT, LEN, 4, 0x80, 0x1385),
            object(AT, LEN, 4, BIND, 0x1505),
            object(AT, LEN, 4, BIND, 0x1386),
            object(AT, LEN, 4, BIND, 0x3385),
            object(AT, LEN, 4, BIND, 0x13c5),
        ] {
            assert_eq!(looks(other), None);
        }
    }

    #[test]
    fn each_budget_covers_the_exact_end_without_rounding_up_the_last_piece() {
        for len in SIZES {
            let last = (len - 1) as u32;
            assert_eq!(touched(&parts(&[[last, 1]]), len), Some(1 << (count(len) - 1)));
            assert_eq!(touched(&parts(&[[last, 2]]), len), None);
            let mut held = at_first(len);
            for offset in (0..len).step_by(PIECE as usize) {
                let wanted = touched(&parts(&[[offset as u32, 1]]), len).unwrap();
                held |= by_twos(wanted, len);
                assert_eq!(held & !all(len), 0);
            }
            assert_eq!(held, all(len));
            let bytes: u64 = runs(held).map(|(from, n)| (n * PIECE).min(len - from * PIECE)).sum();
            assert_eq!(bytes, len);
        }
    }

    #[test]
    fn only_permanent_cpu_pieces_or_pool_ranges_qualify() {
        assert_eq!(first_bytes(0, LEN), None);
        assert_eq!(first_bytes(u64::MAX - 4, LEN), None);
        assert_eq!(first_bytes(STEP, 0), None);
        let cpu = pieces::new(GRANULE as usize, 0).expect("permanent memory") as u64;
        assert_eq!(first_bytes(cpu, GRANULE), Some(true));
        let pool = memory::pool_range(GRANULE as usize * 2) as u64;
        assert_ne!(pool, 0);
        assert_eq!(first_bytes(pool, GRANULE * 2), Some(false));
    }

    #[test]
    fn a_piece_has_memory_from_the_first_part_in_it_until_the_buffer_goes() {
        let Some(gpu) = Gpu::get().filter(|gpu| crate::render::cvv::has(&gpu.device)) else {
            println!("Hair allocation test skipped: no compatible D3D12 upload device");
            return;
        };
        // SAFETY: a reservation of the test's own: an address the processor has no memory at.
        let memory = unsafe { VirtualAlloc(None, 2 * LEN as usize, MEM_RESERVE, PAGE_NOACCESS) };
        assert!(!memory.is_null());
        // (In one window, wherever Windows puts it.)
        let (from, seam) = (memory as u64, (memory as u64).next_multiple_of(STEP));
        let address = if from + LEN <= seam || from == seam { from } else { seam };
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let buffers = Buffers::new(space.clone(), Box::new(|_| {}), Box::new(|_, _| {}));
        let it = object(address, LEN, 4, BIND, 0x1385);
        let backed = || space.counts.backed.load(Relaxed);
        let mib = |n: u64| address + (n << 20);
        let mut hair = None;
        // SAFETY: objects of the test's.
        unsafe {
            let over = object(STEP - (1 << 20), LEN, 4, BIND, 0x1385);
            assert!(!take(&mut hair, at(&over), &space, &buffers, |_, _| Some(false)) && hair.is_none(), "over the end of a window");
            assert!(!take(&mut hair, at(&it), &space, &buffers, first_bytes) && hair.is_none() && backed() == 0);
            assert!(take(&mut hair, at(&it), &space, &buffers, |_, _| Some(false)));
        }
        assert_eq!(backed(), 16 << 20);
        assert!(space.backed(address, 8 << 20) && space.backed(mib(45), 1 << 20) && space.backed(mib(86), 4 << 20));
        assert!(!space.backed(address, LEN) && !space.backed(mib(8), 4));

        // A view of the whole range stays one of this memory: nothing of the processor's is shown instead.
        assert_eq!(space.show(address, LEN, Wants::Always("a test")), Ok(false));

        assert_eq!(space.show(mib(8), GRANULE, Wants::Perhaps), Ok(false), "a hole keeps the buffer's address");
        assert!(!space.unused_console_range(mib(8), GRANULE));
        let base = space.va(address);
        assert_ne!(base, 0);
        let h = hair.as_mut().unwrap();
        h.dealt(&space, &parts(&[[0, MIB], [89 * MIB, MIB]]));
        assert_eq!(backed(), 16 << 20, "it was there");
        h.dealt(&space, &parts(&[[0, 9 * MIB]]));
        assert_eq!(backed(), 20 << 20);
        assert_eq!(space.va(mib(8)), base + (8 << 20));
        h.dealt(&space, &parts(&[]));
        assert!(space.backed(mib(8), 4 << 20) && !h.whole, "and stays");

        // SAFETY: objects of the test's.
        assert!(unsafe { take(&mut hair, at(&it), &space, &buffers, |_, _| Some(false)) } && backed() == 20 << 20, "made again at the same place");

        let h = hair.as_mut().unwrap();
        h.dealt(&space, &parts(&[[89 * MIB, 2 * MIB]]));
        assert!(h.whole && space.backed(address, LEN) && backed() == LEN, "a part outside: all of it");
        h.let_go(&space);
        hair = None;
        space.frame();
        assert!(space.backed(mib(8), 4), "the previous frame may still be reading");
        // Recreate and release before the old retirement expires. The first
        // release must not make the second incarnation's memory reusable early.
        // SAFETY: the same live descriptor and reserved address as above.
        assert!(unsafe { take(&mut hair, at(&it), &space, &buffers, |_, _| Some(false)) });
        (0..3).for_each(|_| space.frame());
        hair.take().unwrap().let_go(&space);
        (0..2).for_each(|_| space.frame());
        assert!(space.backed(mib(8), 4), "the newer release has its own grace period");
        (0..9).for_each(|_| space.frame());
        assert!(!space.backed(address, 4) && !space.backed(mib(89), 4));
        assert!(space.unused_console_range(mib(8), GRANULE));
        // The next one there has its own memory wherever the card may still see that of this one.
        let clean = space.shows_nothing(mib(20), PIECE);
        // SAFETY: as above.
        assert!(unsafe { take(&mut hair, at(&it), &space, &buffers, |_, _| Some(false)) });
        assert!(clean || space.backed(mib(20), 4));
        hair.as_mut().unwrap().let_go(&space);
        drop((hair, buffers, space));
        // SAFETY: the test's own reservation, which nobody uses any more.
        unsafe { VirtualFree(memory, 0, MEM_RELEASE).expect("given back") };
    }

    #[test]
    fn a_piece_begins_with_the_processors_bytes_where_there_are_some() {
        let Some(gpu) = Gpu::get().filter(|gpu| crate::render::cvv::has(&gpu.device)) else {
            println!("Hair GPU readback test skipped: no compatible D3D12 upload device");
            return;
        };
        // SAFETY: memory of the test's own.
        let memory = unsafe { VirtualAlloc(None, 2 * LEN as usize, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        assert!(!memory.is_null());
        let (from, seam) = (memory as u64, (memory as u64).next_multiple_of(STEP));
        let address = if from + LEN <= seam || from == seam { from } else { seam };
        let mib = |n: u64| address + (n << 20);
        for n in [0, 8, 20, 89] {
            // SAFETY: inside the memory above.
            unsafe { (mib(n) as *mut u64).write(0x1234_5678 + n) };
        }
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let buffers = Buffers::new(space.clone(), Box::new(|_| {}), Box::new(|_, _| {}));
        // SAFETY: what the card has there is memory the processor can read.
        let on_card = |n: u64| space.pointer(mib(n)).map(|p| unsafe { p.cast::<u64>().read() });
        let it = object(address, LEN, 4, BIND, 0x1385);
        let mut hair = None;
        // SAFETY: an object of the test's.
        assert!(unsafe { take(&mut hair, at(&it), &space, &buffers, |_, _| Some(true)) });
        assert_eq!([on_card(0), on_card(8), on_card(20), on_card(89)], [Some(0x1234_5678), None, None, Some(0x1234_5678 + 89)]);

        // A view of all of it does not put the processor's memory where there is none of the card's.
        assert_eq!(space.show(address, LEN, Wants::Always("a test")), Ok(false));
        assert_eq!(space.show(mib(8), 8, Wants::Always("a subview")), Ok(false));
        assert!(space.pointer(mib(8)).is_none());

        let h = hair.as_mut().unwrap();
        h.dealt(&space, &parts(&[[0, 9 * MIB]]));
        assert_eq!([on_card(8), on_card(20)], [Some(0x1234_5678 + 8), None]);
        assert!(!h.whole && space.pointer(mib(8)) != Some(mib(8) as *mut u8), "the card's own");
        let (window, at) = space.place(mib(8)).unwrap();
        assert_eq!(gpu.read_buffer(window, at, 8), (0x1234_5678u64 + 8).to_le_bytes());
        gpu.write_buffer(window, at, &42u64.to_le_bytes());
        h.dealt(&space, &parts(&[[8 * MIB, 13 * MIB]]));
        assert_eq!(gpu.read_buffer(window, at, 8), 42u64.to_le_bytes(), "growth must preserve existing GPU writes");
        assert_eq!(on_card(20), Some(0x1234_5678 + 20));
        h.let_go(&space);
        drop((hair, buffers, space));
        // SAFETY: the test's own memory, which nobody uses any more.
        unsafe { VirtualFree(memory, 0, MEM_RELEASE).expect("given back") };
    }
}
