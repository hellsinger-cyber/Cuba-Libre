//! What the engine, the storage queue and the slots see of the files' textures, with the card's own bytes read back.

use std::sync::atomic::AtomicBool;

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use super::super::files_tiles::tests::{described, painted};
use super::super::testgpu::Gpu;
use super::*;

#[test]
fn v40_texture_probe_rejects_stale_handles_and_reused_slots() {
    let mut books = Books {
        mips: StreamMips::default(), all: Vec::new(), free: VecDeque::new(), plain: BTreeMap::new(), store: Store::default(), leaving: Leaving::default(),
    };
    let make = || {
        let mut r = Record::new([0; 14], None, Kind::Whole);
        r.slots.insert(109, (5, None));
        r
    };
    let old = books.insert(make()).unwrap();
    assert!(books.at_turn(old, 109, 5).is_some());
    assert!(books.at_turn(old, 109, 6).is_none());
    assert!(books.at_turn(old, 110, 5).is_none());
    assert!(books.at_turn(0, 109, 5).is_none());
    drop(books.remove(old, 1).unwrap());
    let new = books.insert(make()).unwrap();
    assert_eq!(handles::parts(old).unwrap().0, handles::parts(new).unwrap().0);
    assert_ne!(old, new);
    assert!(books.at_turn(old, 109, 5).is_none());
    assert!(books.at_turn(new, 109, 5).is_some());
}

#[test]
fn v30_tail_shares_only_a_published_equal_cost_resource_and_keeps_the_requested_view() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    let file = File::new(described(3, 16, 16, 1, 5, 98), 30);
    let parent = file.range(Kind::Whole, 0, Some(93));
    let tail = file.range(Kind::Whole, 1, Some(93));
    let name = Name { path: 7, index: 93, first: 0 };
    // Prime the device's ordinary footprint cache, including on adapters
    // whose minimum placement is 64 KiB instead of 4 KiB.
    let probe = Tex::new(&f.card, &file.key, &file.layout, 1);
    assert!(probe.there().is_some());
    let budget = probe.bytes();
    drop(probe);
    let original = f.hand_out(&parent);
    b.read(original, 0, &file.tiled, true);
    f.issued(original);
    let miss = |range: Range| {
        let h = f.hand_out(&range);
        assert!(f.wants_reads(h));
        f.release(h);
    };
    miss(tail); // Pending upload cannot supply another range.
    f.settle();
    let source = b.texture(original).unwrap();
    assert!(source.bytes() <= budget);
    miss(Range { shifted: true, ..tail });
    miss(Range { cpu_read: true, ..tail });
    miss(Range { kind: Kind::InPlace, ..tail });
    miss(Range { content: Some(Content { path: 8, index: 93 }), ..tail });
    miss(file.range(Kind::Whole, 1, Some(94)));
    let mut other = tail;
    other.desc[8] = 99;
    miss(other);
    let cancelled = f.hand_out(&tail);
    assert_eq!(f.wants_reads(cancelled), !f.share_tails);
    f.release(cancelled);
    assert_eq!(f.books().store.named[&name].users, 1);
    let h = f.hand_out(&tail);
    assert_eq!(f.wants_reads(h), !f.share_tails);
    if f.wants_reads(h) {
        b.read(h, 0, &file.tiled, true);
    }
    f.issued(h);
    f.release(original);
    f.books().store.trim(0, None);
    f.settle();
    let result = b.texture(h).unwrap();
    assert_eq!(Arc::ptr_eq(&source, &result), f.share_tails);
    for level in 1..5 {
        let got = f.card.read(&result, &file.layout, level).unwrap();
        assert_eq!(got, file.pieces[&(level, 0)]);
    }
    let mut limited = view_from(0);
    limited[5] = 3;
    let Seen::Here { what: Some(srv), .. } = f.view(h, 11, 1, Some(&limited)) else { panic!("no SRV") };
    assert_eq!((srv.words[4] + result.base, srv.words[5]), (1, 2));
    let default = f.now(h, None, Duration::ZERO).unwrap();
    assert_eq!(default.words[4] + result.base, 1);
    let later = f.now(h, Some(&view_from(2)), Duration::ZERO).unwrap();
    assert_eq!(later.words[4] + result.base, 2);
    f.moved(&result);
    assert_eq!(b.said(), [(11, 1, Some((1 - result.base, 2)), false)]);
    f.release(h);
    if f.share_tails {
        assert_eq!(f.books().store.named[&name].users, 0);
        miss(tail); // No revival of an idle parent.
    }
    f.books().store.trim(0, None);
    assert_eq!(f.counts.tail_shared.load(Relaxed), if f.share_tails { 2 } else { 0 });
    assert_eq!(f.counts.tail_published.load(Relaxed), u64::from(f.share_tails));
    println!("{}", f.line());
    b.quiet();
}

#[test]
fn r21_racing_complete_reads_share_only_the_upload_and_publish_in_order() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    let file = File::new(described(3, 512, 256, 1, 10, 98), 13);
    let range = file.range(Kind::Whole, 2, Some(99));
    let bytes = &file.tiled[..file.layout.bytes_from(2) as usize];
    let (a, z, failed) = (f.hand_out(&range), f.hand_out(&range), f.hand_out(&range));
    let mut cpu = file.range(Kind::Whole, 2, Some(99));
    cpu.cpu_read = true;
    let plain = f.hand_out(&cpu);
    assert!(f.wants_reads(a) && f.wants_reads(z) && f.wants_reads(plain));
    let at = f.read_into(a, 0, bytes.len() as u64) as usize;
    f.issued(a);
    b.read(z, 0, bytes, true);
    f.issued(z);
    f.settle();
    let first = b.texture(z).unwrap();
    assert!(b.texture(a).is_none());
    b.land(at, bytes, true);
    assert!(b.texture(a).is_none());
    assert_eq!(f.books().get(a).unwrap().flying, 1);
    b.read(failed, 0, bytes, false);
    f.issued(failed);
    b.read(plain, 0, bytes, true);
    f.issued(plain);
    f.settle();
    b.holds(a, &file, 2);
    b.holds(z, &file, 2);
    assert!(b.texture(failed).is_none());
    assert!(!Arc::ptr_eq(&first, &b.texture(plain).unwrap()));
    assert_eq!(Arc::ptr_eq(&first, &b.texture(a).unwrap()), f.share_uploads);
    assert_eq!(f.books().store.late_shared, u64::from(f.share_uploads));
    let name = Name { path: 7, index: 99, first: 2 };
    assert_eq!(f.books().store.named[&name].users, 1 + u32::from(f.share_uploads));
    for h in [a, z, plain, failed] { f.release(h); }
    (0..FRAMES).for_each(|_| f.frame());
    assert_eq!(f.books().store.named[&name].users, 0);
    f.settle();
    b.quiet();
}

#[test]
fn r21_late_upload_never_replaces_a_placed_texture_with_an_unplaced_one() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 512, 256, 1, 10, 98), 14);
    let name = Name { path: 7, index: 8, first: 2 };
    let pending = Tex::new(&b.port.card, &file.key, &file.layout, 2);
    let placed = Tex::new(&b.port.card, &file.key, &file.layout, 2);
    let mut store = Store::default();
    assert!(placed.there().is_some());
    assert!(matches!(store.enter(name, file.key, &pending, false), Entered::New));
    assert!(matches!(store.enter(name, file.key, &placed, true), Entered::Private));
    assert_eq!(store.late_unplaced, 1);
    assert_eq!(pending.bytes(), 0);
    assert!(pending.there().is_some());
    let other = described(3, 256, 256, 1, 9, 98);
    assert!(matches!(store.enter(name, other, &placed, true), Entered::Private));
    assert!(matches!(store.enter(name, file.key, &placed, false), Entered::Private));
    assert_eq!(store.named[&name].users, 1);
    store.leave(name, &pending);
    assert_eq!(store.kept_bytes, pending.bytes());
    let Entered::Shared(shared) = store.enter(name, file.key, &placed, true) else { panic!("no late hit") };
    assert!(Arc::ptr_eq(&shared, &pending));
    assert!(store.kept.is_empty());
    assert_eq!(store.kept_bytes, 0);
    assert_eq!(store.named[&name].users, 1);
    b.quiet();
}

#[test]
fn r21_read_scratch_matches_the_old_sum_and_exposes_nothing_on_failure() {
    let source: Vec<u8> = (0..4099).map(|i| (i * 43) as u8).collect();
    let mut copy = vec![255; 1024];
    let mut old = Vec::new();
    for n in [1, 31, 32, 33, 4099, 127, 2, 4097] {
        let address = source.as_ptr() as u64;
        assert!(read_scratch(&mut copy, address, n, true));
        assert!(read_scratch(&mut old, address, n, false));
        assert_eq!(&copy[..], &source[..n]);
        assert_eq!(sum(&copy), sum(&old));
        assert!(!read_scratch(&mut copy, 0, n, true));
        assert!(copy.is_empty());
    }
    assert!(read_scratch(&mut copy, 0, 0, true));
    assert!(copy.is_empty());
    assert!(!read_scratch(&mut copy, 0, usize::MAX, true));
    assert!(copy.is_empty());
}

#[test]
fn r20_mip_recovery_requires_explicit_opt_in_and_current_queue_evidence() {
    assert_eq!(mip_mode(None), MipMode::ReleaseOutsideLock);
    assert_eq!(mip_mode(Some("1")), MipMode::ReleaseOutsideLock);
    assert_eq!(mip_mode(Some("0")), MipMode::Original);
    assert_eq!(mip_mode(Some("off")), MipMode::Original);
    assert_eq!(mip_mode(Some("6")), MipMode::Recover);
    assert!(fresh_demand(1, 121));
    assert!(!fresh_demand(1, 122));
    assert!(!fresh_demand(0, 0));
    assert!(!fresh_demand(2, 1));
    assert!(recovering(5, 5, 1024, true, 1));
    assert!(!recovering(4, 5, 1024, true, 0));
    assert!(!recovering(5, 4, 1024, true, 0));
    assert!(!recovering(5, 5, 8 << 20, true, 0));
    assert!(!recovering(5, 5, 1024, false, 0));
    assert!(!recovering(5, 5, 1024, true, 2));
}

#[test]
fn r20_idle_release_detaches_the_reference_without_retiring_active_textures() {
    let Some(b) = Bench::new() else { return };
    let key = described(3, 512, 256, 1, 10, 98);
    let file = File::new(key, 1);
    let f = &b.port;
    let h = f.hand_out(&file.range(Kind::Whole, 2, Some(11)));
    b.read(h, 0, &file.tiled[..file.layout.bytes_from(2) as usize], true);
    f.issued(h);
    f.settle();
    let tex = b.texture(h).unwrap();
    let mut retired = Vec::new();
    assert_eq!(f.books().store.trim(0, Some(&mut retired)), 0);
    assert!(retired.is_empty());
    f.release(h);
    (0..FRAMES).for_each(|_| f.frame());
    {
        let mut books = f.books();
        assert_eq!(books.store.trim(0, Some(&mut retired)), 1);
        assert_eq!(books.store.kept_bytes, 0);
        assert!(books.store.kept.is_empty());
        assert_eq!(books.store.trim(0, Some(&mut retired)), 0);
    }
    assert_eq!(retired.len(), 1);
    assert!(Arc::ptr_eq(&tex, &retired[0]));
    retired.clear();
    drop(tex);
    f.settle();
    b.quiet();
}

#[test]
fn r19_mip_first_reuse_is_not_a_downgrade_and_only_mip_zero_is_full_recovery() {
    let mut m = StreamMips::default();
    m.published(None, 3, true);
    m.published(None, 0, false);
    assert_eq!((m.first_top, m.first_lower, m.coarser, m.finer), (1, 1, 0, 0));
    m.published(Some(0), 4, false);
    m.published(Some(4), 4, false);
    m.published(Some(4), 1, true);
    assert_eq!((m.coarser, m.same, m.finer, m.back_to_top), (1, 1, 1, 0));
    m.published(Some(1), 0, true);
    assert_eq!((m.finer, m.back_to_top, m.reused, m.reused_lower), (2, 1, 3, 2));
}

#[test]
fn v33_short_mip_partition_uses_both_the_descriptor_and_latest_target() {
    let d = MipDetail::default();
    let idle = MipDemand { target: 3, open: false, flying: false };
    d.short(idle, 0, 3, 10); // all available levels, exactly those the title chose
    d.short(idle, 0, 2, 10); // still has a finer mip during a downgrade
    d.short(MipDemand { target: 10, ..idle }, 0, 4, 10);
    for (open, flying) in [(false, false), (true, false), (false, true), (true, true)] {
        let demand = MipDemand { open, flying, ..idle };
        d.short(demand, 0, 4, 10); // descriptor gap four, effective gap one
        d.short(demand, 4, 5, 10); // descriptor wants less than the streaming target
        d.short(demand, 0, 5, 10);
    }
    let line = d.to_string();
    assert!(line.starts_with("v33_mip_chosen=1 v33_mip_finer_ready=1 v33_mip_invalid_target=1"));
    for state in ["idle", "open", "flying", "both"] {
        assert!(line.contains(&format!(" v33_mip_gap1_{state}=2")));
        assert!(line.contains(&format!(" v33_mip_gap2plus_{state}=1")));
    }
}

#[test]
fn v33_streamed_mip_snapshot_follows_requested_issued_and_published_levels() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    let file = File::new(described(3, 1024, 1024, 1, 11, 98), 2);
    let handle = f.hand_out(&file.range(Kind::InPlace, 4, None));
    b.read(handle, 0, &file.tiled[..file.layout.bytes_from(4) as usize], true);
    f.issued(handle);
    assert!(matches!(f.seen(handle, None), Seen::Coming));
    f.settle();
    let check = |coming| {
        assert!(matches!(f.seen(handle, None), Seen::Here { what: Some(_), coming: c, .. } if c == coming));
    };
    check(false);
    f.set_levels(handle, 1);
    check(false);
    let (from, to) = file.levels(1, 4, 0);
    b.read(handle, from, &file.tiled[from as usize..to as usize], true);
    f.issued(handle);
    check(true);
    f.settle();
    assert!(f.now(handle, None, Duration::ZERO).is_some());
    assert!(f.now(handle, Some(&view_from(1)), Duration::ZERO).is_some());
    let counts = &f.counts;
    assert_eq!(counts.view_mips.each_ref().map(|n| n.load(Relaxed)), [0, 1, 1, 3]);
    let line = f.line();
    assert!(line.contains("v33_mip_chosen=2 v33_mip_finer_ready=0 v33_mip_invalid_target=0"));
    assert!(line.contains("v33_mip_gap2plus_idle=0 v33_mip_gap2plus_open=1 v33_mip_gap2plus_flying=1 v33_mip_gap2plus_both=0"));
    b.holds(handle, &file, 1);
    f.release(handle);
    b.quiet();
}

#[test]
fn r19_mip_view_compares_file_levels_even_for_partial_resources() {
    assert_eq!(view_mip_bin(0, 0, 0), 0);
    assert_eq!(view_mip_bin(3, 2, 1), 1); // the view itself asked for mip 3
    assert_eq!(view_mip_bin(1, 2, 0), 2); // resource starts one level too low
    assert_eq!(view_mip_bin(0, 2, 0), 3);
    assert_eq!(view_mip_bin(0, 0, 2), 3); // same result if allocated from zero and filled from 2
}

#[test]
fn released_slots_keep_their_turns_and_frame_fence() {
    let mut leaving = Leaving::default();
    leaving.add(1, std::iter::empty());
    assert!(leaving.batches.is_empty());
    leaving.add(1, [(7, 1)].into_iter());
    leaving.add(1, [(7, 2), (9, 3)].into_iter());
    assert_eq!(leaving.batches.len(), 1);
    leaving.add(2, [(7, 4)].into_iter());
    assert_eq!(leaving.batches.len(), 2);
    assert!(leaving.due(FRAMES).is_none());
    assert_eq!(leaving.due(FRAMES + 1).unwrap().flatten().collect::<Vec<_>>(), [(7, 1), (7, 2), (9, 3)]);
    assert_eq!(leaving.due(FRAMES + 2).unwrap().flatten().collect::<Vec<_>>(), [(7, 4)]);
    assert!(leaving.due(FRAMES + 2).is_none());

    leaving.add(20, (0..Leaving::BATCH as u32).map(|id| (id, 1)));
    leaving.add(20, [(3, 2)].into_iter());
    leaving.add(21, [(3, 3)].into_iter());
    assert_eq!(leaving.batches.len(), 3);
    let all: Vec<_> = leaving.due(21 + FRAMES).unwrap().flatten().collect();
    assert_eq!(all.len(), Leaving::BATCH + 2);
    assert_eq!(&all[Leaving::BATCH..], &[(3, 2), (3, 3)]);
}

/// A name the books give a texture.
pub(in super::super) const NAME: u64 = HANDLE | 5;

/// What slots were told: which, in which turn, the first level and number of levels it shows (`None`: nothing), and whether more is coming.
type Said = (u32, u32, Option<(u32, u32)>, bool);

#[derive(Default)]
struct Slots {
    turns: Mutex<HashMap<u32, u32>>,
    said: Mutex<Vec<Said>>,
    left: Mutex<Vec<(u32, u32)>>,
    awaited: Mutex<Vec<(u32, u32)>>,
}

impl Shows for Slots {
    fn there(&self, slot: u32, turn: u32) -> bool {
        lock(&self.turns).get(&slot).is_none_or(|t| *t == turn)
    }
    fn arrived(&self, slot: u32, turn: u32, now: &dyn Fn() -> Seen) {
        let (what, coming) = match now() {
            Seen::Here { what, coming, .. } => (what, coming),
            Seen::Coming => (None, true),
            Seen::Nothing => (None, false),
        };
        lock(&self.said).push((slot, turn, what.map(|t| (t.words[4], t.words[5])), coming));
    }
    fn left(&self, slot: u32, turn: u32) {
        lock(&self.left).push((slot, turn));
    }
    fn awaited(&self, slot: u32, turn: u32, now: &dyn Fn() -> bool) {
        if now() {
            lock(&self.awaited).push((slot, turn));
        }
    }
}

/// A texture of the files as the engine knows it, and what is really in it.
struct File {
    key: Key,
    layout: Layout,
    tiled: Vec<u8>,
    pieces: BTreeMap<(u32, u32), Vec<u8>>,
}

impl File {
    fn new(key: Key, seed: u32) -> File {
        let layout = tiles::layout(&key).expect("a layout");
        let (tiled, pieces) = painted(&layout, seed);
        File { key, layout, tiled, pieces }
    }
    fn range(&self, kind: Kind, first: u32, content: Option<u32>) -> Range {
        Range {
            kind,
            desc: self.key,
            first,
            cpu_read: false,
            shifted: false,
            content: content.map(|index| Content { path: 7, index }),
        }
    }
    /// The bytes of the levels from `first` up to `end` of a slice: from, to.
    fn levels(&self, first: u32, end: u32, slice: u32) -> (u64, u64) {
        (tiles::place(&self.layout, end - 1, slice).0, tiles::place(&self.layout, first, slice).1)
    }
}

struct Bench {
    gpu: Gpu,
    port: Arc<Files>,
    slots: Arc<Slots>,
}

impl Bench {
    fn new() -> Option<Bench> {
        let gpu = Gpu::get()?;
        let port = Files::new(&gpu.device).expect("the books");
        let slots = Arc::new(Slots::default());
        let weak: Weak<Slots> = Arc::downgrade(&slots);
        port.shown_by(weak);
        Some(Bench { gpu, port, slots })
    }

    /// The storage queue's part of a read: the bytes from `offset` on come in pieces, the last ones first, and one of them twice.
    fn read(&self, handle: u64, offset: u64, bytes: &[u8], ok: bool) {
        let at = self.port.read_into(handle, offset, bytes.len() as u64) as usize;
        self.land(at, bytes, ok);
    }

    fn land(&self, at: usize, bytes: &[u8], ok: bool) {
        let step = (bytes.len() / 5).max(1);
        let mut cuts: Vec<(usize, usize)> = (0..bytes.len()).step_by(step).map(|a| (a, (a + step).min(bytes.len()))).collect();
        cuts.reverse();
        let (from, to) = cuts[0];
        cuts.insert(1, (from.saturating_sub(step / 2), to));
        for (n, (from, to)) in cuts.into_iter().enumerate() {
            let Landing::Texture(memory, begins) = self.port.landing(at + from, to - from) else { panic!("the bytes at {from} have no place") };
            assert_eq!(begins, from);
            // SAFETY: memory of the read, whose request this is.
            unsafe { std::ptr::copy_nonoverlapping(bytes[from..].as_ptr(), (at + from) as *mut u8, to - from) };
            self.port.bytes_landed(&memory, begins, to - from, ok || n != 2);
        }
    }

    fn texture(&self, handle: u64) -> Option<Arc<Tex>> {
        self.port.books().get(handle)?.shown.clone()
    }

    /// The handle shows the file's levels from `first` on, every byte of them.
    fn holds(&self, handle: u64, file: &File, first: u32) {
        let tex = self.texture(handle).expect("a texture");
        assert_eq!(tex.held, first);
        for level in first..file.layout.desc.mips {
            let want: Vec<u8> = (0..tiles::slices(&file.layout)).flat_map(|s| file.pieces[&(level, s)].clone()).collect();
            assert!(self.port.card.read(&tex, &file.layout, level).expect("read back") == want, "level {level}");
        }
    }

    /// What slots were told since the last time, by slot.
    fn said(&self) -> Vec<Said> {
        let mut said = std::mem::take(&mut *lock(&self.slots.said));
        said.sort_unstable();
        said
    }

    fn quiet(&self) {
        assert_eq!(self.gpu.complaints(), Vec::<String>::new());
    }
}

/// The words of a view of all levels from `first` on.
fn view_from(first: u32) -> [u32; 10] {
    [0, 4, 0x1688, 0, first, u32::MAX, 0, 0, 0, 0]
}

#[test]
fn a_texture_is_shown_when_its_last_byte_is_there() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 512, 256, 1, 10, 98), 1);
    let (p, f) = (&b.port, &b.port);
    let handle = p.hand_out(&file.range(Kind::Whole, 2, None));
    assert!(is_handle(handle) && p.wants_reads(handle) && !p.reads_pending(handle));
    // Its view is written before anything is there.
    assert!(matches!(f.view(handle, 40, 3, Some(&view_from(2))), Seen::Nothing));
    let bytes = &file.tiled[..file.layout.bytes_from(2) as usize];
    let at = p.read_into(handle, 0, bytes.len() as u64) as usize;
    p.issued(handle);
    assert!(p.reads_pending(handle));
    // Requests elsewhere are none of ours, and one past the end goes nowhere.
    assert!(matches!(p.landing(at - 4096, 16), Landing::There) && matches!(p.landing(at + bytes.len() - 8, 16), Landing::Across));
    b.land(at, bytes, true);
    assert!(!p.reads_pending(handle) && matches!(p.landing(at, 16), Landing::There));
    assert!(matches!(f.view(handle, 41, 1, None), Seen::Coming));
    f.settle();
    // (The texture's first level is the file's third.)
    assert_eq!(b.said(), [(40, 3, Some((0, u32::MAX)), false), (41, 1, Some((0, u32::MAX)), false)]);
    b.holds(handle, &file, 2);
    let Seen::Here { what: Some(now), coming: false, .. } = f.view(handle, 42, 1, Some(&[0, 4, 0x1688, 0, 3, 2, 0, 0, 0, 0])) else { panic!("it is there") };
    assert_eq!([0, 4, 5].map(|n| now.words[n]), [98, 1, 2]);
    println!("{}", f.line());
    b.quiet();
}

/// The engine asks for finer levels of a texture that lies in one place, and for fewer. What the card has already is not read again.
#[test]
fn a_texture_gets_finer_and_coarser_in_its_place() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 1024, 1024, 1, 11, 98), 2);
    let (p, f) = (&b.port, &b.port);
    let handle = p.hand_out(&file.range(Kind::InPlace, 4, Some(1)));
    b.read(handle, 0, &file.tiled[..file.layout.bytes_from(4) as usize], true);
    p.issued(handle);
    f.settle();
    b.holds(handle, &file, 4);
    // A view that asks for the finest has the finest there is.
    assert!(matches!(f.view(handle, 9, 1, Some(&view_from(1))), Seen::Here { what: Some(_), coming: false, .. }));

    let (from, to) = file.levels(1, 4, 0);
    p.set_levels(handle, 1);
    assert!(p.wants_reads(handle));
    b.read(handle, from, &file.tiled[from as usize..to as usize], true);
    b.holds(handle, &file, 4);
    p.issued(handle);
    assert!(matches!(f.view(handle, 9, 1, Some(&view_from(1))), Seen::Here { what: Some(_), coming: true, .. }));
    f.settle();
    b.holds(handle, &file, 1);
    let fine = b.texture(handle).expect("a texture");
    assert_eq!(b.said(), [(9, 1, Some((0, u32::MAX)), false)]);

    p.set_levels(handle, 5);
    p.issued(handle);
    f.settle();
    b.holds(handle, &file, 5);
    // The same levels again are on the card still, even for another handle.
    p.set_levels(handle, 1);
    assert!(!p.wants_reads(handle));
    p.not_read(to - from);
    p.issued(handle);
    f.settle();
    assert!(Arc::ptr_eq(&fine, &b.texture(handle).expect("a texture")));
    let other = p.hand_out(&file.range(Kind::Whole, 1, Some(1)));
    assert!(!p.wants_reads(other));
    p.issued(other);
    f.settle();
    assert!(Arc::ptr_eq(&fine, &b.texture(other).expect("a texture")));
    b.holds(other, &file, 1);
    let m = f.books().mips;
    assert_eq!((m.first_lower, m.coarser, m.same, m.finer, m.reused_lower), (2, 1, 0, 2, 2));
    assert!(f.counts.view_mips[3].load(Relaxed) > 0);

    // Given up, both: its last frames over, the slot is told, and the memory is free as soon as nobody keeps the texture for later.
    p.release(handle);
    p.release(other);
    assert!(matches!(f.view(handle, 9, 2, None), Seen::Nothing));
    (0..FRAMES).for_each(|_| f.frame());
    assert_eq!(*lock(&b.slots.left), [(9, 1)]);
    drop(fine);
    let kept = f.books().store.kept_bytes;
    assert!(kept > 0);
    assert!(f.books().store.trim(0, None) > 0);
    f.settle();
    let (all, free) = f.card.memory();
    assert_eq!(all, free);
    println!("{}", f.line());
    b.quiet();
}

#[test]
fn reads_that_fail_leave_what_was_there() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 512, 512, 1, 10, 71), 3);
    let (p, f) = (&b.port, &b.port);
    let handle = p.hand_out(&file.range(Kind::InPlace, 3, None));
    b.read(handle, 0, &file.tiled[..file.layout.bytes_from(3) as usize], false);
    p.issued(handle);
    f.settle();
    assert!(b.texture(handle).is_none() && !p.reads_pending(handle));
    // The levels in front of those that never came are worth nothing by themselves ...
    let (from, to) = file.levels(2, 3, 0);
    p.set_levels(handle, 2);
    b.read(handle, from, &file.tiled[from as usize..to as usize], true);
    p.issued(handle);
    f.settle();
    assert!(b.texture(handle).is_none());
    // ... but a read of everything brings those too.
    p.set_levels(handle, 0);
    b.read(handle, 0, &file.tiled, true);
    p.issued(handle);
    f.settle();
    b.holds(handle, &file, 0);
    // And if one fails now, the picture stays.
    p.set_levels(handle, 2);
    p.issued(handle);
    p.set_levels(handle, 1);
    let (from, to) = file.levels(1, 2, 0);
    b.read(handle, from, &file.tiled[from as usize..to as usize], false);
    p.issued(handle);
    f.settle();
    b.holds(handle, &file, 2);
    let m = f.books().mips;
    assert_eq!((m.first_top, m.first_lower, m.coarser, m.finer), (1, 0, 1, 0));
    b.quiet();
}

/// Slices are read one by one; some cubes are described as smaller ones when they have fewer levels; a volume's slices share their tiles.
#[test]
fn arrays_cubes_and_volumes_come_as_the_engine_reads_them() {
    let Some(b) = Bench::new() else { return };
    let (p, f) = (&b.port, &b.port);
    let array = File::new(described(3, 512, 512, 3, 10, 98), 4);
    let handle = p.hand_out(&array.range(Kind::InPlace, 3, None));
    let all = |first: u32, end: u32| {
        for slice in [2, 0, 1] {
            let (from, to) = array.levels(first, end, slice);
            b.read(handle, from, &array.tiled[from as usize..to as usize], true);
        }
    };
    all(3, 10);
    p.issued(handle);
    p.set_levels(handle, 1);
    all(1, 3);
    p.issued(handle);
    f.settle();
    b.holds(handle, &array, 1);

    let cube = File::new(described(3, 256, 256, 6, 9, 95), 5);
    let smaller = {
        let mut k = cube.key;
        (k[4], k[6], k[7]) = (64, 64, 6 | 7 << 16);
        File::new(k, 6)
    };
    let range = Range { shifted: true, ..cube.range(Kind::Whole, 2, None) };
    let handle = p.hand_out(&range);
    b.read(handle, 0, &smaller.tiled, true);
    p.issued(handle);
    f.settle();
    let tex = b.texture(handle).expect("a cube");
    for level in 0..7 {
        let want: Vec<u8> = (0..6).flat_map(|s| smaller.pieces[&(level, s)].clone()).collect();
        assert!(f.card.read(&tex, &cube.layout, level + 2).expect("read back") == want, "level {level} of the cube");
    }
    let Seen::Here { what: Some(t), .. } = f.view(handle, 5, 1, Some(&[0, 9, 0x1688, 0, 2, 7, 0, 0, 0, 0])) else { panic!("a cube's view") };
    assert_eq!([1, 4, 5].map(|n| t.words[n]), [9, 0, 7]);

    let volume = File::new(described(4, 64, 64, 32, 7, 28), 7);
    let handle = p.hand_out(&volume.range(Kind::Whole, 0, None));
    b.read(handle, 0, &volume.tiled, true);
    p.issued(handle);
    f.settle();
    b.holds(handle, &volume, 0);
    println!("{}", f.line());
    b.quiet();
}

/// Textures that come whole with their resource: the title's memory is free at once, its functions that look into the bytes are answered, and the
/// texture lives as long as something of the title's names it.
#[test]
fn a_loaded_texture_lives_as_long_as_something_names_it() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 256, 256, 1, 9, 99), 8);
    let (p, f) = (&b.port, &b.port);
    let load = || {
        let bytes = file.tiled.clone();
        let handle = p.hand_out_loaded(&Loaded { desc: file.key, memory: bytes.as_ptr() as usize, size: bytes.len() as u64, row_prefix_len: 4096 });
        drop(bytes);
        handle
    };
    let handle = load();
    assert!(p.is_loaded(handle) && matches!(f.view(handle, 70, 1, None), Seen::Coming));
    assert_eq!(p.memory_start(handle, 4096).as_deref(), Ok(&file.tiled[..4096]));
    f.settle();
    b.holds(handle, &file, 0);
    assert_eq!(b.said().len(), 1);
    let image = p.level_image(handle, 2).expect("an image");
    assert_eq!((image.width, image.height, image.row_bytes, image.rows), (64, 64, 256, 16));
    assert!(image.bytes[..] == file.pieces[&(2, 0)][..]);

    p.field_names(handle, true);
    let mut asked = file.key;
    asked[11] = 0;
    assert!(matches!(f.object_asked(handle, &asked), Asked::Given), "how it lies in memory may be left out");
    asked[8] = 98;
    assert!(matches!(f.object_asked(handle, &asked), Asked::Refused));
    assert!(p.level_image(handle, 2).is_none(), "the title may have written into its object");
    p.field_names(handle, false);
    assert!(p.is_loaded(handle));
    f.object_gone(handle);
    assert!(!p.is_loaded(handle) && f.now(handle, None, Duration::ZERO).is_none());
    // One that ends before the card has it comes to nothing, and nobody is told of it.
    let handle = load();
    assert!(matches!(f.view(handle, 71, 1, None), Seen::Coming));
    p.field_names(handle, false);
    f.settle();
    assert!(b.said().is_empty());
    assert_eq!(f.counts.stale.load(Relaxed), 0);
    println!("{}", f.line());
    b.quiet();
}

/// Work that reads a texture on its way waits for it, and nobody waits for one that is not.
/// A texture in the title's own memory: it is what lies there when somebody asks for it, and again whenever the title says that it wrote it.
#[test]
fn a_texture_in_the_titles_memory_follows_what_the_title_writes() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    let files: Vec<File> = (0..4).map(|n| File::new(described(3, 300, 200, 1, 9, 28), 70 + n)).collect();
    let mut memory = files[0].tiled.clone();
    let at = memory.as_ptr() as u64;
    let key = files[0].key;
    assert_eq!((f.known(at, &key), f.plain(0, &key)), (None, None));
    let handle = f.plain(at, &key).expect("a handle");
    assert_eq!((f.plain(at, &key), f.known(at, &key)), (Some(handle), Some(handle)), "one for all who ask");
    assert!(matches!(f.view(handle, 5, 1, Some(&view_from(0))), Seen::Coming));
    f.settle();
    b.holds(handle, &files[0], 0);
    assert_eq!(b.said(), [(5, 1, Some((0, u32::MAX)), false)]);
    // Written anew: whoever shows it is told to wait first, and the older one stays whole as long as somebody has it.
    let first = b.texture(handle).expect("the first");
    memory.copy_from_slice(&files[1].tiled);
    b.port.memory_written(at);
    assert_eq!(lock(&b.slots.awaited).drain(..).collect::<Vec<_>>(), [(5, 1)]);
    assert!(matches!(f.view(handle, 6, 1, None), Seen::Here { coming: true, .. }));
    // (And once more before that one is there.)
    memory.copy_from_slice(&files[2].tiled);
    b.port.memory_written(at);
    f.settle();
    b.holds(handle, &files[2], 0);
    let said = b.said();
    assert!(said.contains(&(5, 1, Some((0, u32::MAX)), false)) && said.iter().any(|s| s.0 == 6 && !s.3), "{said:?}");
    assert!(!Arc::ptr_eq(&first, &b.texture(handle).expect("another")));
    // The same bytes again are no new texture, but whoever waits is told.
    let made = b.texture(handle).expect("the last");
    b.port.memory_written(at);
    f.settle();
    assert!(Arc::ptr_eq(&made, &b.texture(handle).expect("the same")) && b.said().iter().all(|s| !s.3 && s.0 >= 5));
    // A write nobody tells of is seen when it was there twice.
    memory.copy_from_slice(&files[3].tiled);
    f.look_over();
    f.settle();
    b.holds(handle, &files[2], 0);
    f.look_over();
    f.settle();
    b.holds(handle, &files[3], 0);
    assert_eq!(f.counts.unsaid.load(Relaxed), 1);
    // Its object goes: what is in the memory then is of no interest until somebody asks again.
    f.memory_left(at);
    memory.copy_from_slice(&files[0].tiled);
    for _ in 0..3 {
        f.look_over();
    }
    f.settle();
    b.holds(handle, &files[3], 0);
    assert_eq!(f.plain(at, &key), Some(handle));
    f.settle();
    b.holds(handle, &files[0], 0);
    // No slot shows it any more: it is forgotten after a while. Memory that cannot be read shows nothing, and nobody waits for it for ever.
    lock(&b.slots.turns).extend([(5, 2), (6, 2)]);
    f.look_over();
    f.frame.fetch_add(ALONE - 1, Relaxed);
    f.look_over();
    assert_eq!(f.known(at, &key), Some(handle));
    f.frame.fetch_add(1, Relaxed);
    f.look_over();
    assert_eq!(f.known(at, &key), None);
    b.said();
    let nowhere = f.plain(0x10000, &key).expect("a handle");
    assert!(matches!(f.view(nowhere, 9, 1, None), Seen::Coming));
    f.settle();
    assert_eq!(b.said(), [(9, 1, None, false)]);
    assert!(f.now(nowhere, None, Duration::from_millis(1)).is_none());
    assert!(b.gpu.complaints().is_empty());
}

/// What each slot heard last: the texture it shows, and whether it waits for another.
#[derive(Default)]
struct Last(Mutex<[(Option<ID3D12Resource>, bool); 6]>, AtomicU64);

impl Last {
    /// Somebody else has the slot for a while, as a thread that writes a view into it does.
    fn held_up(&self) {
        let n = self.1.fetch_add(1, Relaxed).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 52;
        if n < 512 {
            (0..n * 32).for_each(|_| std::hint::spin_loop());
        }
    }
}

impl Shows for Last {
    fn there(&self, _: u32, _: u32) -> bool {
        true
    }
    fn arrived(&self, slot: u32, _: u32, now: &dyn Fn() -> Seen) {
        self.held_up();
        let its = &mut lock(&self.0)[slot as usize];
        match now() {
            Seen::Here { what, coming, .. } => *its = (what.map(|t| t.resource().clone()), coming),
            Seen::Coming => its.1 = true,
            Seen::Nothing => *its = (None, false),
        }
    }
    fn left(&self, _: u32, _: u32) {}
    fn awaited(&self, slot: u32, _: u32, now: &dyn Fn() -> bool) {
        self.held_up();
        let its = &mut lock(&self.0)[slot as usize];
        if now() {
            its.1 = true;
        }
    }
}

/// The title writes a texture again and again while threads bring it. Whenever it pauses, every slot shows what was written last and waits for nothing.
#[test]
fn the_last_word_is_the_last_write() {
    const SLOTS: u32 = 6;
    let Some(gpu) = Gpu::get() else { return };
    let files = Files::new(&gpu.device).expect("the books");
    let last = Arc::new(Last::default());
    let weak: Weak<Last> = Arc::downgrade(&last);
    files.shown_by(weak);
    let port = files.clone();
    let pictures: Vec<File> = (0..2).map(|n| File::new(described(3, 16, 16, 1, 1, 28), 90 + n)).collect();
    let memory = pictures[0].tiled.clone();
    let at = memory.as_ptr() as u64;
    let handle = files.plain(at, &pictures[0].key).expect("a handle");
    for slot in 0..SLOTS {
        files.view(handle, slot, 1, None);
    }
    let stop = AtomicBool::new(false);
    let mut wrong = Vec::new();
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                while !stop.load(Relaxed) {
                    let next = lock(&files.loads.0).pop_front();
                    match next {
                        Some(l) => files.lay(&l),
                        None => std::thread::yield_now(),
                    }
                }
            });
        }
        s.spawn(|| {
            let mut worker = Worker::default();
            while !stop.load(Relaxed) {
                worker.turn(&files.card, &mut |d| files.done(d));
                std::thread::yield_now();
            }
        });
        for n in 0..1500usize {
            for k in 0..1 + n % 4 {
                let new = &pictures[(n + k) % 2].tiled;
                // SAFETY: the test's own memory, which the threads only read through Windows.
                unsafe { std::ptr::copy_nonoverlapping(new.as_ptr(), at as *mut u8, new.len()) };
                port.memory_written(at);
                (0..(n * 7 + k * 13) % 40).for_each(|_| std::hint::spin_loop());
            }
            let right = || {
                let shown = files.books().get(handle).filter(|r| r.flying == 0).and_then(|r| r.shown.clone()).and_then(|t| t.there()).map(|t| t.resource.clone());
                shown.is_some() && lock(&last.0).iter().all(|(what, coming)| !coming && *what == shown)
            };
            let began = Instant::now();
            while !right() && began.elapsed() < Duration::from_millis(500) {
                std::thread::yield_now();
            }
            if !right() {
                wrong.push((n, lock(&last.0).iter().map(|l| l.1).collect::<Vec<_>>()));
                if wrong.len() == 8 {
                    break;
                }
            }
        }
        stop.store(true, Relaxed);
    });
    assert!(wrong.is_empty(), "rounds after which a slot still waited (true) or showed an older one: {wrong:?}");
    assert_eq!(gpu.complaints(), Vec::<String>::new());
}

#[test]
fn whoever_needs_a_texture_on_its_way_waits_for_it() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 1024, 512, 1, 11, 98), 9);
    let (p, f) = (&b.port, &b.port);
    let handle = p.hand_out(&file.range(Kind::Whole, 0, None));
    let began = Instant::now();
    assert!(f.now(handle, None, Duration::from_secs(5)).is_none() && began.elapsed() < Duration::from_secs(1));
    b.read(handle, 0, &file.tiled, true);
    p.issued(handle);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            f.settle();
        });
        assert!(f.now(handle, None, Duration::from_secs(5)).is_some());
    });
    assert!(f.now(handle, None, Duration::ZERO).is_some());
    b.quiet();
}

/// The engine's workers spin while they wait. With more of them than processors, whoever needs a texture is still not kept waiting for their turns.
#[test]
fn who_needs_a_texture_does_not_wait_for_threads_that_spin() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadAffinityMask};
    const ALONE: &str = "TEQUILA_TEST_SPINS";
    if std::env::var_os(ALONE).is_none() {
        // (In a process of its own: the threads go on until it ends, as in the game, and would beside the other tests.)
        let of_this = ["--exact", "render::files::tests::who_needs_a_texture_does_not_wait_for_threads_that_spin", "--test-threads=1", "--nocapture"];
        let ended = std::process::Command::new(std::env::current_exe().unwrap()).args(of_this).env(ALONE, "1").output().unwrap();
        let said = String::from_utf8_lossy(&ended.stdout);
        assert!(ended.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ended.stderr));
        return;
    }
    let Some(b) = Bench::new() else { return };
    // (One processor stands for all of them: the third one, or the first where there are fewer.)
    let one = if std::thread::available_parallelism().map_or(1, |n| n.get()) > 2 { 4 } else { 1 };
    // SAFETY: the calling thread's own.
    let there = move || assert_ne!(unsafe { SetThreadAffinityMask(GetCurrentThread(), one) }, 0);
    let file = File::new(described(3, 256, 256, 1, 9, 98), 70);
    let memory: Vec<Vec<u8>> = (0..8).map(|_| file.tiled.clone()).collect();
    let all: Vec<u64> = memory.iter().map(|m| b.port.plain(m.as_ptr() as u64, &file.key).expect("a handle")).collect();
    let there_all = || all.iter().all(|&handle| b.port.now(handle, None, Duration::from_secs(5)).is_some());
    for loads in [false, true] {
        let f = b.port.clone();
        std::thread::spawn(move || {
            there();
            if loads { f.work_loads() } else { f.work() }
        });
    }
    assert!(there_all());
    let over = AtomicBool::new(false);
    let mut took = Vec::new();
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| {
                there();
                while !over.load(Relaxed) {
                    std::hint::spin_loop();
                }
            });
        }
        for _ in 0..100 {
            memory.iter().for_each(|m| b.port.memory_written(m.as_ptr() as u64));
            let began = Instant::now();
            assert!(there_all());
            took.push(began.elapsed());
            std::thread::sleep(Duration::from_millis(3));
        }
        over.store(true, Relaxed);
    });
    took.sort_unstable();
    println!("half {:?}, 95 of 100 {:?}, the longest {:?}", took[50], took[94], took[99]);
    // (A few may stand behind another test's work.)
    assert!(took[94] < Duration::from_millis(20), "{took:?}");
    b.quiet();
}

#[test]
fn landed_pieces_are_counted_once() {
    let mut l = Landed::default();
    for (from, to, all) in [(10, 20, 10), (30, 40, 20), (15, 32, 30), (0, 10, 40), (0, 40, 40), (50, 60, 50), (40, 50, 60)] {
        l.add(from, to);
        assert_eq!(l.bytes, all, "after {from}..{to}");
    }
    assert_eq!(l.pieces, BTreeMap::from([(0, 60)]));
}

#[test]
fn blocks_of_memory_are_used_again() {
    let all = Arc::new(Blocks::default());
    let at = {
        let b = all.take(5000);
        // SAFETY: as many bytes as were asked for.
        unsafe { std::ptr::write_bytes(b.at as *mut u8, 7, 5000) };
        b.at
    };
    assert_eq!((all.take(8192).at, lock(&all.0).1), (at, 0));
    let other = all.take(1);
    assert_ne!(other.at, at);
    drop(other);
    assert_eq!(lock(&all.0).1, 8192 + 4096);
}

#[test]
fn kept_textures_are_capped_by_vram_tier_pressure_and_override() {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    // User's 16 GB RTX 4080 SUPER case: previously allowed 3,913 MiB kept; now capped at 768 MiB.
    assert_eq!(kept_most(Some((14_808 * MIB, 13_512 * MIB)), 73 * MIB, 3_612 * MIB, 0, None), 768 * MIB);
    // 8 GB card caps at 256 MiB.
    assert_eq!(kept_most(Some((7_200 * MIB, 4_000 * MIB)), 0, 500 * MIB, 0, None), 256 * MIB);
    // 24 GB card caps at 1,536 MiB when plenty of room exists.
    assert_eq!(kept_most(Some((22_000 * MIB, 10_000 * MIB)), 0, 2_000 * MIB, 0, None), 1_536 * MIB);
    // Tight VRAM pressure lowers the limit below the cap, down to 0 when over budget - reserve.
    assert_eq!(kept_most(Some((14_000 * MIB, 14_000 * MIB)), 0, 2_500 * MIB, 0, None), 500 * MIB);
    assert_eq!(kept_most(Some((14_000 * MIB, 14_000 * MIB)), 0, 1_500 * MIB, 0, None), 0);
    // Shared/beside spill reduces room below the cap.
    assert_eq!(kept_most(Some((14_808 * MIB, 13_512 * MIB)), 73 * MIB, 3_612 * MIB, 2_500 * MIB, None), 433 * MIB);
    // Manual LARP_KEPT_MIPS_MB overrides the tier cap while still respecting room.
    assert_eq!(kept_most(Some((14_808 * MIB, 13_512 * MIB)), 73 * MIB, 3_612 * MIB, 0, Some("0")), 0);
    assert_eq!(kept_most(Some((14_808 * MIB, 13_512 * MIB)), 73 * MIB, 3_612 * MIB, 0, Some("512")), 512 * MIB);
    assert_eq!(kept_most(Some((14_808 * MIB, 13_512 * MIB)), 73 * MIB, 3_612 * MIB, 0, Some("2048")), 2_048 * MIB);
    assert_eq!(kept_most(Some((14_808 * MIB, 14_500 * MIB)), 0, 1_000 * MIB, 0, Some("2048")), 0);
    // Unknown DXGI budget falls back to UNTOLD and honors manual override.
    assert_eq!(kept_most(None, 0, 0, 0, None), GIB);
    assert_eq!(kept_most(None, 0, 0, 0, Some("512")), 512 * MIB);
}

/// Work that reads a texture the title writes goes on as soon as it shows what was written before the work came: not with what was read earlier, and
/// not only with the next one but one.
#[test]
fn whoever_needs_what_the_title_wrote_waits_for_that_write() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    let files: Vec<File> = (0..3).map(|n| File::new(described(3, 128, 72, 1, 7, 41), 70 + n)).collect();
    let mut memory = files[0].tiled.clone();
    let at = memory.as_ptr() as u64;
    let handle = f.plain(at, &files[0].key).expect("a handle");
    f.settle();
    let goes_on = AtomicBool::new(false);
    let waits = || {
        goes_on.store(false, Relaxed);
        let shown = f.now(handle, None, Duration::from_secs(5)).is_some();
        goes_on.store(true, Relaxed);
        shown
    };
    let read = || {
        let next = lock(&f.loads.0).pop_front().expect("its memory is to be read");
        f.lay(&next);
    };
    // Written twice before anybody has read it: one trip has both, and there is no second one.
    memory.copy_from_slice(&files[1].tiled);
    f.memory_written(at);
    f.memory_written(at);
    read();
    f.carry();
    assert!(lock(&f.loads.0).is_empty() && waits());
    b.holds(handle, &files[1], 0);
    // Written once more after it was read: the one on its way is too old for who comes now.
    f.memory_written(at);
    memory.copy_from_slice(&files[2].tiled);
    f.memory_written(at);
    read();
    memory.copy_from_slice(&files[0].tiled);
    f.memory_written(at);
    std::thread::scope(|s| {
        let who = s.spawn(waits);
        std::thread::sleep(Duration::from_millis(20));
        f.carry();
        std::thread::sleep(Duration::from_millis(20));
        b.holds(handle, &files[2], 0);
        assert!(!goes_on.load(Relaxed), "that is what was there before he came");
        read();
        // (Nobody waits for what is written after he came.)
        f.memory_written(at);
        f.carry();
        assert!(who.join().expect("he goes on"));
    });
    b.holds(handle, &files[0], 0);
    assert_eq!(f.books().get(handle).expect("it").flying, 1);
    f.settle();
    b.quiet();
}

/// However much the game loads: what it writes itself, work may be waiting for.
#[test]
fn what_the_title_writes_goes_before_what_it_loads() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    let (large, small) = (File::new(described(3, 256, 256, 1, 9, 98), 1), File::new(described(3, 128, 72, 1, 7, 41), 2));
    let load = || f.hand_out_loaded(&Loaded { desc: large.key, memory: large.tiled.as_ptr() as usize, size: large.tiled.len() as u64, row_prefix_len: 64 });
    let loaded: Vec<u64> = (0..4).map(|_| load()).collect();
    let memory = [small.tiled.clone(), small.tiled.clone()];
    let its: Vec<u64> = memory.iter().map(|m| f.plain(m.as_ptr() as u64, &small.key).expect("a handle")).collect();
    let all: Vec<u64> = lock(&f.loads.0).iter().map(|l| l.handle).collect();
    assert_eq!(all, [&its[..], &loaded[..]].concat());
    for (slot, &handle) in (0..).zip(loaded.iter().chain(&its)) {
        assert!(matches!(f.view(handle, slot, 1, None), Seen::Coming));
    }
    // The same on the way to the card, though the others are laid out already.
    lock(&f.loads.0).rotate_left(2);
    while let Some(l) = { lock(&f.loads.0).pop_front() } {
        f.lay(&l);
    }
    f.carry();
    let order: Vec<u32> = lock(&b.slots.said).iter().map(|s| s.0).collect();
    assert_eq!(order, [4, 5, 0, 1, 2, 3]);
    b.quiet();
}

#[test]
fn r15_mips_reuse_is_bounded_and_follows_local_headroom() {
    const M: u64 = 1 << 20;
    let limit = |free: u64, idle: u64, beside: u64, allow: bool| {
        let budget = Some((6900 * M, (6900 - free) * M));
        let base = kept_most(budget, 0, idle * M, beside, None);
        adaptive_idle_limit(base, budget, idle * M, beside, allow) / M
    };
    assert_eq!(limit(1500, 256, 0, true), 384);
    assert_eq!(limit(1200, 256, 0, true), 304);
    assert_eq!(limit(1152, 304, 0, true), 304);
    assert_eq!(limit(1100, 304, 0, true), 256);
    assert_eq!(limit(751, 384, 0, true), 111);
    assert_eq!(limit(500, 384, 0, true), 0);
    assert_eq!(limit(1500, 384, M, true), 256);
    assert_eq!(limit(1500, 384, 0, false), 256);
}

#[test]
fn r15_mips_unknown_or_different_tiers_and_overrides_keep_the_old_limit() {
    let m = 1u64 << 20;
    for budget in [None, Some((5000*m, 2000*m)), Some((11000*m, 3000*m)), Some((24000*m, 13000*m)), Some((6900*m, 7300*m))] {
        let base = kept_most(budget, 0, 256*m, 0, None);
        assert_eq!(adaptive_idle_limit(base, budget, 256*m, 0, true), base);
    }
    for manual in ["0","256","1024"] {
        let budget = Some((6900*m, 4700*m));
        let base = kept_most(budget, 0, 256*m, 0, Some(manual));
        assert_eq!(adaptive_idle_limit(base, budget, 256*m, 0, false), base);
    }
}
