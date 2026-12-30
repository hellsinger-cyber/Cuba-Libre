//! Structures from the engine's records to what rays hit in them: built, brought up to date, made smaller, traced, and the corners of what was
//! hit looked up.
use super::super::super::rays::{ALLOW_COMPACTION, ALLOW_UPDATE, Inputs, TOP};
use super::super::super::records;
use super::*;

const TRACES: u64 = 0x7ace;
/// A ray for each of eight places along x, two apart. For each: how far away it hit and what (a hundred numbers of instances, geometries and
/// triangles), and the hit triangle's corners as they are kept in the pool.
const RAYS: &str = "
    RaytracingAccelerationStructure scene : register(t248, space1);
    RWByteAddressBuffer places : register(u248, space1);
    RWByteAddressBuffer pool : register(u254, space1);
    RWByteAddressBuffer o : register(u4, space1);
    [numthreads(8, 1, 1)] void main(uint n : SV_DispatchThreadID) {
        RayDesc ray;
        ray.Origin = float3(2 * n + 0.25, 0.25, -10);
        ray.Direction = float3(0, 0, 1);
        ray.TMin = 0;
        ray.TMax = 1000;
        RayQuery<RAY_FLAG_FORCE_OPAQUE> q;
        q.TraceRayInline(scene, 0, 0xff, ray);
        q.Proceed();
        uint2 hit = 0;
        float3 corner[3] = { float3(0, 0, 0), float3(0, 0, 0), float3(0, 0, 0) };
        uint all = 0;
        if (q.CommittedStatus() == COMMITTED_TRIANGLE_HIT) {
            uint g = q.CommittedGeometryIndex(), t = q.CommittedPrimitiveIndex();
            hit = uint2(asuint(q.CommittedRayT()), q.CommittedInstanceID() * 10000 + g * 100 + t);
            uint at = places.Load(4 * q.CommittedInstanceIndex());
            if (at == 0xffffffff) all = 0xffffffff;
            else {
                uint count = pool.Load(at), first = pool.Load(at + 4 + 4 * g);
                all = pool.Load(at + 4 + 4 * count);
                for (uint c = 0; c < 3; ++c) corner[c] = asfloat(pool.Load3(at + 4 * (count + 2) + 36 * (first + t) + 12 * c));
            }
        }
        o.Store2(48 * n, hit);
        o.Store(48 * n + 8, all);
        for (uint c = 0; c < 3; ++c) o.Store3(48 * n + 12 + 12 * c, asuint(corner[c]));
    }";

#[derive(Debug, PartialEq, Clone, Copy)]
struct Hit {
    far: f32,
    what: u32,
    all: u32,
    corners: [[f32; 3]; 3],
}
const MISS: Hit = Hit { far: 0.0, what: 0, all: 0, corners: [[0.0; 3]; 3] };

/// Where the test has its things, behind [`HIGH`].
const INSTANCES: u64 = HIGH + 0x4000;
const SIZES: u64 = RESULTS + 0x4000;

struct Scene {
    d: Desk,
    program: usize,
}

impl Scene {
    fn new() -> Option<Scene> {
        let code = compiled("cs_6_6", RAYS)?;
        let data = Data {
            stage: COMPUTE,
            roots: [vec![], vec![248], vec![ROOT_UAV, 248, 254]],
            raw_srvs: vec![[248, u32::from(TABLE_A), 1, 1]],
            ..Data::default()
        };
        let object = Object { programs: vec![(5, TRACES)], parts: vec![] };
        let mut d = Desk::new("rays", &[(TRACES, 3, 0, data.written(), code)], &[object])?;
        let table = d.layout(2, &[(3, 1)], &[], &[]);
        let program = d.m.take(0x130);
        put(program + 0x108, [0xffu8, 0xff, TABLE_A, 0xff]);
        put(program + 0xe8 + 16, table);
        put(program + 0x10e, [CONSTANTS, 1]);
        put(program + 0x112, [ROOT_UAV, 1]);
        put(program + 0x120, 1usize);
        d.set(at::PROGRAM, program);
        let (_, _, _, unordered) = Pipe::Compute.values();
        d.set(unordered, RESULTS);
        Some(Scene { d, program })
    }

    /// A geometry of triangles in the engine's own words.
    fn geometry(&self, formats: [u32; 2], counts: [u32; 2], transform: u64, numbers_at: u64, corners_at: u64, stride: u64) -> [u64; 7] {
        let both = |a: [u32; 2]| u64::from(a[0]) | u64::from(a[1]) << 32;
        [1 << 32, transform, both(formats), both(counts), numbers_at, corners_at, stride]
    }

    /// The engine's record of a structure, and memory for it as the engine takes it.
    fn record(&mut self, flags: u32, geometries: &[[u64; 7]], size_to: usize) -> (usize, u64) {
        let list = self.d.m.take(56 * geometries.len());
        geometries.iter().enumerate().for_each(|(i, g)| put(list + 56 * i, *g));
        self.record_of(Inputs::new(1, flags, geometries.len() as u32, list as u64), size_to)
    }

    fn record_of(&mut self, of: Inputs, size_to: usize) -> (usize, u64) {
        let record = self.d.m.take(0x40);
        put(record + 0x20, size_to);
        put(record + 0x28, of);
        // SAFETY: what was just written.
        let sizes = unsafe { self.d.r.rays.sizes_of(record + 0x28) };
        put(record, sizes);
        (record, self.d.r.rays.take(sizes[0]).expect("memory for a structure"))
    }

    /// A buffer of the engine's that takes a size.
    fn size_object(&mut self, at: u64) -> usize {
        let object = self.d.m.take(0x40);
        put(object + 0x38, at);
        object
    }

    /// Instances (an identity moved along x, its number, its structure) and a structure of them, bound to the program.
    fn top(&mut self, instances: &[(f32, u32, u64)]) {
        for (i, &(x, number, of)) in instances.iter().enumerate() {
            let rows = [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits);
            let mut words = rows.to_vec();
            words.extend([number | 0xff << 24, 0, of as u32, (of >> 32) as u32]);
            self.d.write(INSTANCES + 64 * i as u64, &words);
        }
        let (record, to) = self.record_of(Inputs::new(TOP, 8, instances.len() as u32, INSTANCES), 0);
        // SAFETY: records of the test's.
        unsafe { self.d.rec.build(&[record], &[to], &[]) };
        self.show(to);
    }

    /// The view of a structure, bound to the program.
    fn show(&mut self, at: u64) {
        let mut desc = [0u32; 10];
        (desc[1], desc[4], desc[5]) = (11, at as u32, (at >> 32) as u32);
        let words = records::of_object(false, Name::default(), Some(&desc), records::NOWHERE).expect("a view of a structure");
        assert_eq!(records::structure_of(&words), Some(at));
        let record = self.d.m.of(words);
        self.d.bind(0, 3, record);
        self.d.raise(engine::DISPATCH_MASK);
    }

    fn hits(&mut self) -> Vec<Hit> {
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { self.d.rec.dispatch([1, 1, 1], None) };
        let float = |w: &u32| f32::from_bits(*w);
        let hit = |w: &[u32]| Hit { far: float(&w[0]), what: w[1], all: w[2], corners: std::array::from_fn(|c| std::array::from_fn(|i| float(&w[3 + 3 * c + i]))) };
        self.d.results(96).chunks(12).map(hit).collect()
    }
}

/// A triangle over the first ray's place, `x` to the right, `z` away, with its corners in this order.
fn corners(x: f32, z: f32) -> [[f32; 3]; 3] {
    [[x, 0.0, z], [x + 1.0, 0.0, z], [x, 1.0, z]]
}
fn hit(what: u32, z: f32, all: u32, x: f32) -> Hit {
    Hit { far: z + 10.0, what, all, corners: corners(x, z) }
}

/// Builds that end with their list run beside the ones that follow. By then the card may have other corners where they were, and the instances may
/// be others: they are of what was there when the engine asked for them.
#[test]
fn builds_beside_the_graphics_queue_are_of_what_was_there() {
    let Some(mut s) = Scene::new() else { return };
    let floats = |c: [[f32; 3]; 3]| c.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>();
    let counts = |s: &Scene| {
        let c = &s.d.r.rays.counts;
        [&c.apart, &c.in_line, &c.copied].map(|c| c.load(Relaxed))
    };
    let (plain, numbers) = (HIGH + 0x100, HIGH + 0x400);
    s.d.write(plain, &floats(corners(0.0, 5.0)));
    s.d.write(numbers, &[1 << 16, 2]);
    let one = s.geometry([57, 6], [3, 3], 0, numbers, plain, 12);
    let size = s.size_object(SIZES);
    let (a, a_at) = s.record(ALLOW_UPDATE | ALLOW_COMPACTION | 4, &[one], size);
    let space = s.d.r.clone();
    let spoils = move |words: Vec<u32>, at: u64| -> Option<Box<dyn FnOnce() + Send>> {
        let r = space.clone();
        // SAFETY: the test's own words, in memory it holds.
        Some(Box::new(move || unsafe { r.space.write(at, words.as_ptr().cast(), 4 * words.len() as u64) }.expect("written")))
    };

    // Of geometry: the corners are elsewhere before the builds run.
    s.d.ran.lock().unwrap().meanwhile = spoils(floats(corners(2.0, 9.0)), plain);
    // SAFETY: records of the test's.
    unsafe { s.d.rec.build(&[a], &[a_at], &[0]) };
    s.d.rec.end();
    assert!(s.d.ran.lock().unwrap().meanwhile.is_none(), "the builds ran in the list itself");
    // (Three numbers of two bytes, and three corners.)
    assert_eq!(counts(&s), [1, 0, 6 + 36]);
    // Of instances, in another list; and one that is used in the list it is asked for in is built there.
    let away: Vec<u32> = [1.0f32, 0.0, 0.0, 6.0].map(f32::to_bits).to_vec();
    s.d.ran.lock().unwrap().meanwhile = spoils(away, INSTANCES);
    s.top(&[(0.0, 1, a_at)]);
    s.d.rec.end();
    assert_eq!(counts(&s)[..2], [2, 0]);
    let of = |got: Vec<Hit>| [(got[0].far, got[0].what), (got[1].far, got[1].what)];
    assert_eq!(of(s.hits()), [(15.0, 10000), (0.0, 0)]);
    assert!(s.d.memory(SIZES, 1)[0] > 0x40, "its smaller size");
    // What lies there by now, built where it is used.
    // SAFETY: as above.
    unsafe { s.d.rec.build(&[a], &[a_at], &[1]) };
    s.top(&[(0.0, 2, a_at)]);
    assert_eq!(of(s.hits()), [(0.0, 0), (19.0, 20000)]);
    assert_eq!(counts(&s)[..2], [2, 1]);
    // Without a list to run beside the others they stay in their own.
    // SAFETY: as above.
    unsafe { s.d.rec.build(&[a], &[a_at], &[1]) };
    s.d.ran.lock().unwrap().refuse_next = true;
    s.d.rec.end();
    assert_eq!(counts(&s)[..2], [2, 2]);
    s.d.r.whys.lock().unwrap().clear();
    s.d.rec.segment();
    s.d.quiet();
}

#[test]
fn rays_hit_what_the_engine_described() {
    rays_hit_what_was_described();
}

/// The same with the care AMD's driver wants, which changes nothing of what is hit.
#[test]
fn rays_hit_what_the_engine_described_on_a_card_of_amds() {
    use super::super::super::card::{Radeon, TEST_RADEON};
    let before = TEST_RADEON.replace(Some(Radeon::Rdna2));
    rays_hit_what_was_described();
    TEST_RADEON.set(before);
}

fn rays_hit_what_was_described() {
    let Some(mut s) = Scene::new() else { return };
    // Nothing is shown, and then something nobody built: rays hit nothing.
    assert_eq!(s.hits(), [MISS; 8]);
    let unbuilt = s.d.r.rays.take(4096).expect("memory for a structure");
    s.show(unbuilt);
    assert_eq!((s.hits(), s.d.r.rays.counts.early.load(Relaxed)), (vec![MISS; 8], 1));
    s.d.quiet();
    let floats = |c: &[[f32; 3]]| c.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>();

    // Plain: two triangles in one geometry, and one in another, moved by a transform of the record's (3 to the right and 1 away).
    let (plain, numbers) = (HIGH + 0x100, HIGH + 0x400);
    s.d.write(plain, &floats(&[corners(0.0, 5.0), corners(2.0, 6.0)].concat()));
    s.d.write(numbers, &[1 << 16, 2 | 3 << 16, 4 | 5 << 16]);
    let moved = s.d.m.of([1.0f32, 0.0, 0.0, 4.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
    let first = s.geometry([57, 6], [6, 6], 0, numbers, plain, 12);
    let second = s.geometry([0, 6], [0, 3], moved as u64, 0, plain, 12);
    let flags = ALLOW_UPDATE | ALLOW_COMPACTION | 4;
    let size = s.size_object(SIZES);
    s.d.write(SIZES, &[77, 77]);
    let (a, a_at) = s.record(flags, &[first, second], size);
    // The console's: small corners behind their head (z, y, x in steps), triangles packed in two blocks.
    let small = HIGH + 0x800;
    let head = [1.0f32.to_bits(), 0, (-1f32).to_bits(), 0, 0.5f32.to_bits(), 0.25f32.to_bits(), 1f32.to_bits(), 0];
    let one = |[x, y, z]: [f32; 3]| {
        let n = [((z - 1.0) / 0.5) as u32, (y / 0.25) as u32, (x + 1.0) as u32];
        [n[0] << 8 | n[1] & 0xff, n[2] << 16 | n[1] >> 8]
    };
    s.d.write(small, &head);
    let own: Vec<u32> = [corners(0.0, 3.0), corners(1.0, 4.0)].concat().into_iter().flat_map(one).collect();
    s.d.write(small + 32, &own);
    let packed = HIGH + 0xc04;
    // Two blocks: the numbers of the first begin at 1, those of the second at 4. Triangle 0 from the second, 1 from the first.
    let blocks = [2, 2, 9, 0, 1, 0, 0, 0, 4, 0, 0, 1 << 21 | 1 << 7 | 2 << 14, 1 << 7 | 2 << 14];
    s.d.write(packed, &blocks);
    s.d.write(packed + 52, &[7, 1 | 2 << 16, 3 | 4 << 16, 5]);
    let own = s.geometry([53, 16], [6, 6], 0, packed, small + 32, 8);
    let (b, b_at) = s.record(4, &[own], 0);
    // SAFETY: records of the test's.
    unsafe { s.d.rec.build(&[a, b], &[a_at, b_at], &[0, 0]) };
    s.top(&[(0.0, 1, a_at), (8.0, 2, b_at), (12.0, 3, 0)]);
    let want = [
        hit(10000, 5.0, 3, 0.0),
        hit(10001, 6.0, 3, 2.0),
        // (What is kept is where it lies in its structure: moved by the geometry's transform, not by the instance's.)
        hit(10100, 6.0, 3, 4.0),
        MISS,
        Hit { corners: corners(0.0, 3.0), ..hit(20001, 3.0, 2, 0.0) },
        MISS,
        MISS,
        MISS,
    ];
    // Numbers of the packed ones: block 0 from 1 on: 1, 2, 3 (of 0-based corners 1, 2, 3); block 1 from 4 on.
    let got = s.hits();
    assert_eq!(got[..4], want[..4]);
    assert!(got[4].what / 10000 == 2 && got[4].all == 2, "{:?}", got[4]);
    assert_eq!(got[5..], want[5..]);
    // SAFETY: a program of the test's.
    assert_eq!(unsafe { get::<usize>(s.program + 0x120) }, 1);

    // Its smaller size is where the engine reads it, for the one that can be.
    let size = s.d.memory(SIZES, 2);
    // SAFETY: the record of the test's.
    let whole = unsafe { get::<u64>(a) };
    assert!(size[1] == 0 && size[0] > 0x40 && u64::from(size[0]) <= whole, "{size:?} of {whole}");

    // Moved corners: brought up to date.
    s.d.write(plain, &floats(&corners(0.0, 7.5)));
    // SAFETY: as above.
    unsafe { s.d.rec.build(&[a], &[a_at], &[1]) };
    s.top(&[(0.0, 1, a_at)]);
    let got = s.hits();
    assert_eq!((got[0], got[1], got[2]), (hit(10000, 7.5, 3, 0.0), want[1], hit(10100, 8.5, 3, 4.0)));

    // Made smaller; the first one goes. It can still be brought up to date.
    let small = s.d.r.rays.take(size[0].into()).unwrap();
    // SAFETY: as above.
    unsafe { s.d.rec.make_small(&[a_at], &[small]) };
    s.top(&[(0.0, 4, small)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (hit(40000, 7.5, 3, 0.0), Hit { what: 40001, ..want[1] }));
    assert!(s.d.r.rays.given_back(a_at, ""));
    (0..8).for_each(|_| s.d.r.frame());
    s.d.write(plain, &floats(&corners(0.0, 2.0)));
    // SAFETY: as above.
    unsafe { s.d.rec.build(&[a], &[small], &[1]) };
    s.top(&[(2.0, 5, small)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (MISS, hit(50000, 2.0, 3, 0.0)));
    s.d.rec.tell();
    let line = s.d.r.rays.line();
    assert!(line.contains("2 built (0 of the game's files, 0 in place of an update), 2 brought up to date, 4 of instances (6 instances), 1 made smaller; 2 buffers unpacked"), "{line}");

    // Instances the card's builder must not see (it may never come back from them): of a structure that was given back, of memory nothing was
    // built in, of an address that is not ours or in the middle of ours, and one that lies nowhere. The good one behind them is hit.
    let unbuilt = s.d.r.rays.take(0x1000).unwrap();
    s.top(&[(0.0, 1, a_at), (0.0, 2, unbuilt), (0.0, 3, HIGH), (0.0, 4, small + 8), (f32::NAN, 5, small), (2.0, 6, small)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (MISS, hit(60000, 2.0, 3, 0.0)));
    s.d.rec.segment();
    s.d.quiet();
}

#[test]
fn r10_inline_instance_unpack_hits_the_moving_triangle() {
    let Some(mut s) = Scene::new() else {
        eprintln!("R12 DXR readback skipped: scene unavailable");
        return;
    };
    let plain = HIGH + 0x100;
    let g = s.geometry([0, 6], [0, 3], 0, 0, plain, 12);
    let (a, at) = s.record(ALLOW_UPDATE | 4, &[g], 0);
    for (i, z) in [5.0f32, 7.5, 2.0].into_iter().enumerate() {
        let vertices: Vec<_> = corners(0.0, z).into_iter().flatten().map(f32::to_bits).collect();
        s.d.write(plain, &vertices);
        // The test desk always offers a second queue. Keep its direct list and
        // select inline scheduling for both builds, then trace on that list.
        // SAFETY: this test owns the context and its geometry records.
        assert!(unsafe { s.d.rec.begin() });
        s.d.rec.compute_queue = true;
        // SAFETY: the live triangle record above, with an update after the first build.
        unsafe { s.d.rec.build(&[a], &[at], &[u8::from(i != 0)]) };
        let id = (i + 1) as u32;
        s.top(&[(2.0 * i as f32, id, at)]);
        s.d.rec.compute_queue = false;
        let mut expected = [MISS; 8];
        expected[i] = hit(id * 10000, z, 1, 0.0);
        assert_eq!(s.hits(), expected);
        let counts = &s.d.r.rays.counts;
        assert_eq!(counts.in_line.load(Relaxed), 2 * u64::from(id));
        assert_eq!(counts.apart.load(Relaxed), 0);
    }
    s.d.rec.segment();
    s.d.quiet();
    println!("R12 DXR readback: three inline TLAS builds, 24 rays, instance IDs, distances and corners verified");
}

#[test]
fn r19_inline_tail_preserves_compacted_size_hits_and_later_engine_waits() {
    let mut s = Scene::new().expect("DXR test device and ray query");
    let share = super::super::super::dlss_inputs::says("TEQUILA_R19_DXR_TAIL");
    let plain = HIGH + 0x100;
    let g = s.geometry([0, 6], [0, 3], 0, 0, plain, 12);
    let size_to = s.size_object(SIZES);
    s.d.write(SIZES, &[77, 77]);
    let (a, at) = s.record(ALLOW_COMPACTION | 4, &[g], size_to);
    let vertices: Vec<_> = corners(0.0, 5.0).into_iter().flatten().map(f32::to_bits).collect();
    s.d.write(plain, &vertices);
    // As in the moving-triangle test, open a direct list, then keep the test
    // desk's second queue out of both builds. A size copy follows only the BLAS.
    // SAFETY: this test owns the context and its geometry records.
    assert!(unsafe { s.d.rec.begin() });
    s.d.rec.compute_queue = true;
    // SAFETY: the live triangle and the size buffer above.
    unsafe { s.d.rec.build(&[a], &[at], &[0]) };
    assert_eq!(s.d.rec.tracker.global_wait_pending(), !share);
    s.top(&[(2.0, 4, at)]);
    s.d.rec.compute_queue = false;
    assert_eq!(s.d.rec.tracker.global_wait_pending(), !share);
    let mut expected = [MISS; 8];
    expected[1] = hit(40000, 5.0, 1, 0.0);
    assert_eq!(s.hits(), expected);
    let size = s.d.memory(SIZES, 2);
    // SAFETY: the record belongs to the test.
    let whole = unsafe { get::<u64>(a) };
    assert!(size[1] == 0 && size[0] > 0x40 && u64::from(size[0]) <= whole, "{size:?} of {whole}");
    // A new engine wait after a shared tail must still reach the next dispatch.
    // SAFETY: as above.
    assert!(unsafe { s.d.rec.begin() });
    s.d.rec.compute_queue = true;
    s.top(&[(4.0, 6, at)]);
    s.d.rec.compute_queue = false;
    s.d.rec.tracker.memory();
    assert!(s.d.rec.tracker.global_wait_pending());
    expected[1] = MISS;
    expected[2] = hit(60000, 5.0, 1, 0.0);
    assert_eq!(s.hits(), expected);
    s.d.rec.tell();
    let counts = (s.d.count(|c| &c.dxr_tail_reused), s.d.count(|c| &c.dxr_tail_kept));
    assert_eq!(counts, if share { (3, 0) } else { (0, 3) });
    s.d.rec.segment();
    s.d.quiet();
    println!("R19 DXR inline tail: reused/kept {counts:?}, size and 16 ray hits/misses checked");
}

#[test]
fn r8_shared_dxr_inputs_are_local_to_a_batch() {
    let Some(mut s) = Scene::new() else { return };
    let small = HIGH + 0x800;
    let packed = HIGH + 0xc04;
    // Same compressed positions and indices for two distinct BLAS. The second
    // instance moves independently. Each BLAS still needs its own hit metadata.
    let write = |s: &mut Scene, z: f32| {
        let head = [z.to_bits(), 0, (-1f32).to_bits(), 0, 0.5f32.to_bits(), 0.25f32.to_bits(), 1f32.to_bits(), 0];
        s.d.write(small, &head);
        let one = |[x, y, d]: [f32; 3]| {
            let n = [((d - z) / 0.5) as u32, (y / 0.25) as u32, (x + 1.0) as u32];
            [n[0] << 8 | n[1] & 0xff, n[2] << 16 | n[1] >> 8]
        };
        let data: Vec<u32> = [corners(0.0, z + 2.0), corners(1.0, z + 3.0)].concat().into_iter().flat_map(one).collect();
        s.d.write(small + 32, &data);
    };
    s.d.write(packed, &[2, 2, 9, 0, 1, 0, 0, 0, 4, 0, 0, 1 << 21 | 1 << 7 | 2 << 14, 1 << 7 | 2 << 14]);
    s.d.write(packed + 52, &[7, 1 | 2 << 16, 3 | 4 << 16, 5]);
    let g = s.geometry([53, 16], [6, 6], 0, packed, small + 32, 8);
    let (a, first) = s.record(4, &[g], 0);
    let (b, second) = s.record(4, &[g], 0);
    for (i, z) in [1.0f32, 3.0].into_iter().enumerate() {
        write(&mut s, z);
        // SAFETY: two live test records, separate destinations.
        unsafe { s.d.rec.build(&[a, b], &[first, second], &[0, 0]) };
        s.top(&[(0.0, 1, first), (4.0, 2, second)]);
        let got = s.hits();
        assert_eq!((got[0].what / 10000, got[2].what / 10000), (1, 2));
        assert_eq!((got[0].all, got[2].all), (2, 2));
        assert_eq!(got[0].far, 12.0 + z);
        assert_eq!(got[0].far, got[2].far);
        assert_eq!(got[0].corners, got[2].corners);
        assert_eq!(got[0].corners[0][2], z + 2.0);
        let c = &s.d.r.rays.counts;
        assert_eq!((c.unpacked.load(Relaxed), c.shared_unpacks.load(Relaxed)), (2 * (i as u64 + 1), 2 * (i as u64 + 1)));
    }
    s.d.rec.segment();
    s.d.quiet();
    println!("R8 DXR: two batches, four BLAS, four unpack dispatches issued and four reused, hits verified after changing input");
}

#[test]
fn r14_nonadjacent_dxr_unpacks_keep_independent_hits_and_refresh() {
    let mut s = Scene::new().expect("DXR test device and ray query");
    let enabled = std::env::var("TEQUILA_R14_DXR_REUSE").map_or(true, |v| matches!(v.trim(), "1" | "on" | "true" | "yes"));
    let sources = [(HIGH + 0x800, HIGH + 0xc04), (HIGH + 0x1000, HIGH + 0x1404)];
    let mut geometry = Vec::new();
    for (small, packed) in sources {
        s.d.write(packed, &[2, 2, 9, 0, 1, 0, 0, 0, 4, 0, 0, 1 << 21 | 1 << 7 | 2 << 14, 1 << 7 | 2 << 14]);
        s.d.write(packed + 52, &[7, 1 | 2 << 16, 3 | 4 << 16, 5]);
        geometry.push(s.geometry([53, 16], [6, 6], 0, packed, small + 32, 8));
    }
    let (a, first) = s.record(4, &[geometry[0]], 0);
    let (b, middle) = s.record(4, &[geometry[1]], 0);
    let (c, last) = s.record(4, &[geometry[0]], 0);
    for (i, z) in [3.0f32, 6.0].into_iter().enumerate() {
        // A changes between batches. B is a different buffer with identical
        // dimensions. Each of the three structures has its own hit metadata.
        for ((small, _), depth) in sources.into_iter().zip([z, 9.0]) {
            let unit = 1.0f32.to_bits();
            s.d.write(small, &[0, 0, depth.to_bits(), 2, unit, unit, unit, 0]);
            let data: Vec<u32> = [corners(0.0, 0.0), corners(1.0, 1.0)].concat().into_iter()
                .flat_map(|[x, y, d]| [(x as u32) << 8 | y as u32, (d as u32) << 16]).collect();
            s.d.write(small + 32, &data);
        }
        // SAFETY: the three records and their separate destinations live through the build.
        unsafe { s.d.rec.build(&[a, b, c], &[first, middle, last], &[0, 0, 0]) };
        s.top(&[(0.0, 1, first), (4.0, 2, middle), (8.0, 3, last)]);
        let got = s.hits();
        for (ray, id, depth) in [(0, 1, z), (2, 2, 9.0), (4, 3, z)] {
            assert_eq!(got[ray].what / 10000, id);
            assert_eq!(got[ray].all, 2);
            assert_eq!(got[ray].far, 10.0 + depth);
            assert_eq!(got[ray].corners, corners(0.0, depth));
            assert_eq!(got[ray + 1], MISS);
        }
        let counts = &s.d.r.rays.counts;
        let batches = i as u64 + 1;
        let avoided = if enabled { batches * 2 } else { 0 };
        assert_eq!(counts.unpacked.load(Relaxed), 6 * batches - avoided);
        assert_eq!(counts.nonadjacent.load(Relaxed), avoided);
        assert_eq!(counts.nonadjacent_bytes.load(Relaxed), 256 * avoided);
        assert_eq!(counts.shared_unpacks.load(Relaxed), 0);
    }
    s.d.rec.segment();
    s.d.quiet();
    println!("R14 DXR A/B/A: {}", s.d.r.rays.line());
}

#[test]
fn r17_shorter_corner_view_keeps_its_own_geometry_and_refreshed_hits() {
    let mut s = Scene::new().expect("DXR test device and ray query");
    let on = |key| std::env::var(key).map_or(true, |v| matches!(v.trim(), "1" | "on" | "true" | "yes"));
    let enabled = on("TEQUILA_R14_DXR_REUSE") && on("TEQUILA_R15_DXR_REUSE")
        && super::super::super::dlss_inputs::says("TEQUILA_R17_DXR_PREFIX");
    let small = HIGH + 0x800;
    let records = [66, 3].map(|count| {
        let g = s.geometry([0, 16], [0, count], 0, 0, small + 32, 8);
        s.record(4, &[g], 0)
    });
    let dest = records.map(|(_, at)| at);
    for (i, z) in [3.0f32, 6.0].into_iter().enumerate() {
        let unit = 1.0f32.to_bits();
        s.d.write(small, &[0, 0, z.to_bits(), 2, unit, unit, unit, 0]);
        let data: Vec<u32> = (0..22).flat_map(|t| corners(if t < 2 { (2 * t) as f32 } else { (24 + t) as f32 }, t as f32))
            .flat_map(|[x, y, d]| [(x as u32) << 8 | y as u32, (d as u32) << 16]).collect();
        s.d.write(small + 32, &data);
        // SAFETY: the two records and independent destination BLAS live until completion.
        unsafe { s.d.rec.build(&records.map(|(r, _)| r), &dest, &[0; 2]) };
        s.top(&[(0.0, 1, dest[0]), (4.0, 2, dest[1])]);
        let got = s.hits();
        assert_eq!(got[0], hit(10000, z, 22, 0.0));
        assert_eq!(got[1], hit(10001, z + 1.0, 22, 2.0));
        assert_eq!(got[2], hit(20000, z, 1, 0.0));
        assert_eq!(got[3], MISS, "second triangle must not exist in the shorter view");
        let counts = &s.d.r.rays.counts;
        let batches = i as u64 + 1;
        let saved = if enabled { batches } else { 0 };
        assert_eq!(counts.unpacked.load(Relaxed), 2 * batches - saved);
        assert_eq!((counts.prefix_unpacks.load(Relaxed), counts.prefix_bytes.load(Relaxed)), (saved, 256 * saved));
    }
    s.d.rec.segment();
    s.d.quiet();
    println!("R17 DXR corner prefixes: {}", s.d.r.rays.line());
}

#[test]
fn r15_displaced_dxr_geometry_keeps_separate_hits_and_refreshes() {
    let mut s = Scene::new().expect("DXR test device and ray query");
    let on = |key| std::env::var(key).map_or(true, |v| matches!(v.trim(), "1" | "on" | "true" | "yes"));
    let enabled = on("TEQUILA_R14_DXR_REUSE") && on("TEQUILA_R15_DXR_REUSE");
    // Same aligned source, three different vertex counts, then the first
    // input again. Both R8 and R14 miss the fourth producer.
    let small = HIGH + 0x800;
    let records = [3, 6, 9, 3].map(|count| {
        let g = s.geometry([0, 16], [0, count], 0, 0, small + 32, 8);
        s.record(4, &[g], 0)
    });
    let dest = records.map(|(_, at)| at);
    for (i, z) in [3.0f32, 6.0].into_iter().enumerate() {
        let unit = 1.0f32.to_bits();
        s.d.write(small, &[0, 0, z.to_bits(), 2, unit, unit, unit, 0]);
        let data: Vec<u32> = [corners(0.0, 0.0), corners(24.0, 1.0), corners(30.0, 2.0)].concat().into_iter()
            .flat_map(|[x, y, d]| [(x as u32) << 8 | y as u32, (d as u32) << 16]).collect();
        s.d.write(small + 32, &data);
        // SAFETY: separate destinations and four live records owned by this scene.
        unsafe { s.d.rec.build(&records.map(|(r, _)| r), &dest, &[0; 4]) };
        s.top(&[(0.0, 1, dest[0]), (4.0, 2, dest[1]), (8.0, 3, dest[2]), (12.0, 4, dest[3])]);
        let got = s.hits();
        for (n, all) in [1, 2, 3, 1].into_iter().enumerate() {
            assert_eq!(got[2 * n], hit((n as u32 + 1) * 10000, z, all, 0.0));
            assert_eq!(got[2 * n + 1], MISS);
        }
        let counts = &s.d.r.rays.counts;
        let batches = i as u64 + 1;
        let saved = if enabled { batches } else { 0 };
        assert_eq!((counts.shared_unpacks.load(Relaxed), counts.nonadjacent.load(Relaxed)), (0, 0));
        assert_eq!(counts.unpacked.load(Relaxed), 4 * batches - saved);
        assert_eq!((counts.recovered.load(Relaxed), counts.recovered_bytes.load(Relaxed)), (saved, 256 * saved));
    }
    s.d.rec.segment();
    s.d.quiet();
    println!("R15 DXR A/B/C/A: {}", s.d.r.rays.line());
}

// Construct collisions from actual GPU addresses. All five BLAS are built.
// A, B, C, D share the R14 hint. A and B also share the R15 hint, so
// A/B/C/D/A needs the extra slot to avoid the final unpack.
#[test]
fn v18_dxr_repeated_geometry_keeps_five_hits_across_a_double_collision() {
    let mut s = Scene::new().expect("DXR test device and ray query");
    let mut primary: [Vec<(u64, u64)>; 8] = Default::default();
    for at in (HIGH + 0x5000..HIGH + 0xf000).step_by(64) {
        let va = s.d.r.space.va(s.d.r.space.title_address(at));
        assert_ne!(va, 0);
        assert_eq!(va & 15, 0);
        let bucket = va.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 61;
        let key = (va >> 4) ^ (3u64 << 32) ^ 8;
        primary[bucket as usize].push((at, key.wrapping_mul(0xd6e8_feb8_6659_fd93) >> 59));
    }
    let candidates = primary.iter().max_by_key(|v| v.len()).unwrap();
    let (a, b) = candidates.iter().find_map(|&(a, hint)| candidates.iter()
        .find(|&&(b, h)| a != b && h == hint).map(|&(b, _)| (a, b))).unwrap();
    let mut others = candidates.iter().map(|p| p.0).filter(|&p| p != a && p != b);
    let bases = [a, b, others.next().unwrap(), others.next().unwrap(), a];
    let records = bases.map(|addr| {
        let g = s.geometry([0, 16], [0, 3], 0, 0, addr + 32, 8);
        s.record(4, &[g], 0)
    });
    let dest = records.map(|(_, at)| at);
    let enabled = ["TEQUILA_R14_DXR_REUSE", "TEQUILA_R15_DXR_REUSE", "CUBA_V18_DXR_REUSE"]
        .iter().all(|key| std::env::var(key).map_or(true, |v| matches!(v.trim(), "1" | "yes" | "true" | "on")));
    for (round, depth) in [2.0f32, 12.0].into_iter().enumerate() {
        for (i, &at) in bases[..4].iter().enumerate() {
            let one = 1.0f32.to_bits();
            s.d.write(at, &[0, 0, (depth + i as f32).to_bits(), 2, one, one, one, 0]);
            s.d.write(at + 32, &[0, 0, 1 << 8, 0, 1, 0]);
        }
        // SAFETY: five distinct live destinations, all records owned by this scene.
        unsafe { s.d.rec.build(&records.map(|(r, _)| r), &dest, &[0; 5]) };
        let instances: [_; 5] = std::array::from_fn(|i| (2.0 * i as f32, 1 + i as u32, dest[i]));
        s.top(&instances);
        let hits = s.hits();
        for (i, &dz) in [0.0, 1.0, 2.0, 3.0, 0.0].iter().enumerate() {
            assert_eq!(hits[i], hit((1 + i as u32) * 10000, depth + dz, 1, 0.0));
        }
        assert!(hits[5..].iter().all(|h| h == &MISS));
        let counts = &s.d.r.rays.counts;
        let batches = round as u64 + 1;
        let saved = u64::from(enabled) * batches;
        assert_eq!(counts.spare_unpacks.load(Relaxed), saved);
        assert_eq!(counts.spare_bytes.load(Relaxed), 256 * saved);
        assert_eq!(counts.unpacked.load(Relaxed), 5 * batches - saved);
    }
    s.d.rec.segment();
    s.d.quiet();
    println!("v18 DXR A/B/C/D/A: {}", s.d.r.rays.line());
}

#[test]
fn v22_real_dxr_scratch_growth_keeps_the_first_build_alive() {
    let mut scene = Scene::new().expect("DXR device and ray query");
    let plain = HIGH + 0x100;
    let g = scene.geometry([0, 6], [0, 3], 0, 0, plain, 12);
    let (a, at) = scene.record(ALLOW_UPDATE | 4, &[g], 0);
    let vertices: Vec<_> = corners(0.0, 5.0).into_iter().flatten().map(f32::to_bits).collect();
    scene.d.write(plain, &vertices);
    // SAFETY: dedicated test context, inline builds in a single direct list.
    assert!(unsafe { scene.d.rec.begin() });
    assert_eq!(scene.d.rec.v22_test_reserve(1 << 20), 16 << 20);
    scene.d.rec.compute_queue = true;
    // SAFETY: live geometry and valid addresses owned by the test.
    unsafe { scene.d.rec.build(&[a], &[at], &[0]) };
    // Grow after recording the BLAS, before submitting it or recording the TLAS.
    assert_eq!(scene.d.rec.v22_test_reserve(17 << 20), 32 << 20);
    let stats = scene.d.r.rays.scratch.line();
    assert!(stats.contains("v22_scratch_live_mib=48 peak_mib=48 retired_mib=16"), "{stats}");
    scene.top(&[(2.0, 4, at)]);
    scene.d.rec.compute_queue = false;
    let mut expected = [MISS; 8];
    expected[1] = hit(40000, 5.0, 1, 0.0);
    assert_eq!(scene.hits(), expected);
    scene.d.rec.segment();
    scene.d.quiet();
    println!("DXR scratch GPU readback verified across growth, {stats}");
}
