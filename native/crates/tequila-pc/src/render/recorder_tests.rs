//! The recorder with a context a test makes up: the engine's memory by its offsets, stand-ins for its functions, small programs of the
//! finished programs' kind, and the card to say what came of it.
use std::collections::HashMap;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use super::super::bindings::tests::{COMPUTE, Data, PIXEL, TABLE, VERTEX};
use super::super::decode::{BufferView, Form};
use super::super::files::Files;
use super::super::pack::tests::pack;
use super::super::pipelines::Pipelines;
use super::super::pipelines::tests::compiled;
use super::super::records::Says;
use super::super::resources::tests as api;
use super::super::testgpu::Gpu;
use super::super::textures::{DEPTH, TARGET, UNORDERED};
use super::*;

const CONTEXT: usize = 0x4_8000;
/// Where the tests' buffers lie in the title's space.
const HIGH: u64 = 0x5_0000_0000;
const RESULTS: u64 = 0x6_0000_0000;
const ARENA: u64 = 0x2ff3_0000;
/// The root parameters of the made-up signatures: two tables, the constants, root views.
const TABLE_A: u8 = 0;
const TABLE_B: u8 = 1;
const CONSTANTS: u8 = 2;
const ROOT_SRV: u8 = 3;
const ROOT_UAV: u8 = 4;
/// Sources of words, as the binding data numbers them.
const FROM_CONSTANTS: u32 = 0;
const MASK: u32 = 6 + 0x109;
const SHIFTS: u32 = 6 + 0x10b;

#[test]
fn r18_lazy_raw_preserves_cell_size_and_eager_exceptions() {
    assert_eq!(std::mem::size_of::<Cell>(), 40);
    assert!(Cell::defer_raw(true, HIGH, 256));
    assert!(!Cell::defer_raw(false, HIGH, 256));
    assert!(!Cell::defer_raw(true, ARENA, 256));
    assert!(!Cell::defer_raw(true, HIGH + 4, 256));
    assert!(!Cell::defer_raw(true, HIGH, 0));
    assert!(Cell::defer_raw(true, HIGH, u64::from(u32::MAX)));
    assert!(!Cell::defer_raw(true, HIGH, u64::from(u32::MAX) + 1));
    assert!(!Cell::defer_raw(true, super::super::space::SPAN - 16, 32));
}

#[test]
fn v28_draw_slots_invalidate_all_references_and_bound_retained_capacity() {
    for (cells, words, retained) in [(0, 0, false), (8, 3, true), (64, 8, true), (65, 1, false), (1, 9, false)] {
        let mut t = Table {
            layout: 75, ready: 44, dirty: false, stamp: 1 << 40, run: 13,
            cells: vec![Cell { record: 3, ..EMPTY }; cells], words: vec![(true, 22, 33); words],
        };
        let old = (t.cells.capacity(), t.words.capacity());
        assert_eq!(t.clear_draw_slot(), retained);
        assert!(t.cells.is_empty() && t.words.is_empty());
        assert_eq!((t.layout, t.ready, t.stamp, t.run, t.dirty), (0, 0, 0, NONE, true));
        assert_eq!((t.cells.capacity(), t.words.capacity()), if retained { old } else { (0, 0) });
        assert!(!t.clear_draw_slot());
        t.cells.resize(4, EMPTY);
        assert!(t.cells.iter().all(|c| c.record == 0 && !c.pending_raw));
    }
    let mut t = Table::default();
    assert!(!t.clear_draw_slot());
    assert_eq!(t.run, NONE);
    assert!(t.dirty);
}

#[test]
fn v26_scissor_reuse_matches_full_calculation_and_resets_per_list() {
    let mut fixed = Fixed::default();
    let (mut last_view, mut last_rect) = (None, None);
    let raw = [-1, -3, 500, 300];
    let view = [10.5f32, 15.0, 320.0, 256.0, 0.0, 1.0].map(f32::to_bits);
    let mut smaller = view;
    smaller[2] = 220.0f32.to_bits();
    for (pass, vp, on, hit) in [
        (raw, view, true, false), (raw, view, true, true),
        (raw, smaller, true, false), (raw, smaller, true, true),
        ([0, 0, 800, 600], smaller, true, false), ([12, 14, 30, 42], smaller, true, false),
        (raw, view, false, false), (raw, view, false, false),
    ] {
        let [x, y, w, h, ..] = vp.map(f32::from_bits);
        let rect = engine::scissor(pass, [x, y, w, h]);
        assert_eq!(fixed.clip(pass, vp, on), (last_view != Some(vp), (last_rect != Some(rect)).then_some(rect), hit));
        last_view = Some(vp);
        last_rect = Some(rect);
    }
    fixed = Fixed::default();
    assert_eq!(fixed.clip(raw, view, true), (true, last_rect, false));
}

#[test]
fn r18_lazy_raw_queries_only_once_even_after_a_slot_was_bound() {
    let address = HIGH + 0x1_fff0;
    let mut c = Cell { record: 42, slot: NONE, short_or_raw: address, pending_raw: true, va: 0x1000, len: 96, ..EMPTY };
    // A slot-only entry can be used again by a different program in the same table.
    c.slot = 9;
    assert_eq!(c.short(), 0);
    assert!(c.pending_raw);
    let word = c.resolve_raw(|a, n| {
        assert_eq!((a, n), (address, 96));
        Some(0x2001_fff0)
    });
    assert_eq!(word, short_word(0x2001_fff0));
    assert_eq!(c.resolve_raw(|_, _| panic!("duplicate alias query")), word);
    assert_eq!((c.slot, c.record, c.va, c.size, c.len), (9, 42, 0x1000, 0, 96));
}

#[test]
fn r18_lazy_raw_failure_keeps_the_descriptor_fallback() {
    let mut c = Cell { slot: NONE, short_or_raw: HIGH, pending_raw: true, len: 512, ..EMPTY };
    assert_eq!(c.resolve_raw(|_, _| None), 0);
    assert_eq!(c.slot, NONE);
    c.slot = 17;
    assert_eq!(c.resolve_raw(|_, _| panic!("retried a failed mapping")), 0);
    assert_eq!(c.slot, 17);
    let word = short_word(ARENA);
    let mut constant = Cell { short_or_raw: word.into(), size: 256, ..EMPTY };
    assert_eq!(constant.resolve_raw(|_, _| panic!("constant requested a raw alias")), word);
}

/// Runs each list as soon as it is sent, and waits for it.
#[derive(Default)]
struct Ran {
    /// The engine's list each ran in front of.
    tokens: Vec<usize>,
    wasted: usize,
    refuse_next: bool,
    /// Done once before the next list that runs beside the others.
    meanwhile: Option<Box<dyn FnOnce() + Send>>,
}

struct AtOnce {
    gpu: Arc<Gpu>,
    ran: Arc<Mutex<Ran>>,
    open: Mutex<HashMap<usize, (ID3D12CommandAllocator, Instant)>>,
    next: AtomicUsize,
}

impl Lists for AtOnce {
    fn open(&self, compute: bool) -> Result<Open, String> {
        if std::mem::take(&mut self.ran.lock().unwrap().refuse_next) {
            return Err("no list this time".into());
        }
        let kind = if compute { D3D12_COMMAND_LIST_TYPE_COMPUTE } else { D3D12_COMMAND_LIST_TYPE_DIRECT };
        // SAFETY: plain creations.
        unsafe {
            let a: ID3D12CommandAllocator = self.gpu.device.CreateCommandAllocator(kind).unwrap();
            let list: ID3D12GraphicsCommandList = self.gpu.device.CreateCommandList(0, kind, &a, None).unwrap();
            let number = self.next.fetch_add(1, Relaxed);
            self.open.lock().unwrap().insert(number, (a, Instant::now()));
            Ok(Open { list: list.cast().unwrap(), number, name: 0, marks: Vec::new(), crumbs: Vec::new(), behind: 0, leads: None, traces: false, touch: None, holds: Vec::new() })
        }
    }
    fn send(&self, open: Open, token: usize) {
        listing::ran(open.name, 0);
        self.gpu.execute(&open.list);
        // (Only now is the card through with it: whoever asks [`Self::through`] lets go of what the list works with.)
        self.open.lock().unwrap().remove(&open.number);
        self.ran.lock().unwrap().tokens.push(token);
    }
    fn beside(&self) -> bool {
        true
    }
    fn send_beside(&self, open: Open, _: usize) {
        let meanwhile = self.ran.lock().unwrap().meanwhile.take();
        meanwhile.into_iter().for_each(|f| f());
        self.gpu.execute_beside(&open.list);
        self.open.lock().unwrap().remove(&open.number);
    }
    fn send_late(&self, open: Open, _: usize) {
        self.gpu.execute_beside(&open.list);
        self.open.lock().unwrap().remove(&open.number);
    }
    fn waste(&self, open: Open) {
        self.open.lock().unwrap().remove(&open.number);
        self.ran.lock().unwrap().wasted += 1;
    }
    fn still(&self, f: &mut dyn FnMut()) -> Result<(), [usize; 2]> {
        let open = self.open.lock().unwrap();
        if open.is_empty() { Ok(f()) } else { Err([open.len(), 0]) }
    }
    fn through(&self, when: Instant) -> bool {
        self.open.lock().unwrap().values().all(|(_, since)| *since > when)
    }
}

// The engine's functions.

static TOKENS: AtomicUsize = AtomicUsize::new(0x1000);

extern "system" fn take(b: usize) {
    // SAFETY: the block of a context of these tests.
    unsafe {
        assert_eq!(get::<usize>(b + block::LIST), 0, "a list is open already");
        ((b + block::LIST) as *mut usize).write(TOKENS.fetch_add(0x10, Relaxed));
        ((b - engine::GRAPHICS_BLOCK + at::PENDING) as *mut u64).write(0xff_ffff_ffff);
    }
}
/// What a slot says of its bytes until the engine has brought them to the card.
const LATE_BYTES: u16 = 48;
extern "system" fn resolve(_: usize, _: usize, object: usize, bytes: usize) -> usize {
    assert_eq!(bytes, LATE_BYTES as usize, "the size the slot had");
    object
}
/// The pipeline's record is what the layout says (its last field here).
extern "system" fn look_up(key: *const u8, _: u8) -> usize {
    // SAFETY: the key begins with the layout, one of these tests'.
    unsafe { get::<usize>(key.cast::<usize>().read() + 0x80) }
}
/// Rows of 256 bytes, the levels 4096 bytes apart.
extern "system" fn location(out: *mut [u64; 6], _: *const [u16; 3], mip: u32, _: u32, _: u32, object: usize) {
    // SAFETY: a texture object of these tests, and room for the answer.
    unsafe {
        let (width, height) = (u32::from(get::<u16>(object + 0x38)) >> mip, u32::from(get::<u16>(object + 0x3a)) >> mip);
        out.write([1, 1, 4096 * u64::from(mip), 28 | u64::from(width) << 32, u64::from(height) | 1 << 32, 256]);
    }
}
extern "system" fn address_of(object: usize) -> u64 {
    // SAFETY: a buffer object of these tests.
    unsafe { get::<u64>(object + 0x38) }
}
/// The three queries of the test lie the other way round.
extern "system" fn query(_: usize, i: u32, _: usize) -> u32 {
    2 - i
}
extern "system" fn query_ended(_: usize, room: usize, i: u32) {
    // SAFETY: the room of the arena segment in a test's context.
    unsafe { ((room) as *mut u32).write(i + 100) };
}

/// Memory of the engine's that a test puts things into, and that lives as long as the test.
struct Memory(Vec<Box<[u64]>>);

impl Memory {
    fn take(&mut self, bytes: usize) -> usize {
        self.0.push(vec![0; bytes.div_ceil(8)].into());
        self.0.last().unwrap().as_ptr() as usize
    }
    fn of<T: Copy>(&mut self, value: T) -> usize {
        let at = self.take(size_of::<T>());
        put(at, value);
        at
    }
}

fn put<T>(at: usize, value: T) {
    // SAFETY: places in memory the tests made for it.
    unsafe { (at as *mut T).write_unaligned(value) }
}

/// Everything a test needs.
struct Desk {
    gpu: Arc<Gpu>,
    r: Arc<Renderer>,
    ran: Arc<Mutex<Ran>>,
    m: Memory,
    ctx: usize,
    /// The arena's memory for the processor.
    arena: usize,
    /// The engine's persistent records.
    records: usize,
    rec: Recorder,
}

/// An API object of the engine's: the programs and the parts of its description.
struct Object {
    programs: Vec<(u8, u64)>,
    parts: Vec<(i32, Vec<u8>)>,
}

fn description(o: &Object) -> Arc<[u8]> {
    let mut d = vec![o.programs.len() as u8];
    for (stage, hash) in &o.programs {
        d.push(*stage);
        d.extend(hash.to_le_bytes());
    }
    d.push(1);
    for (kind, bytes) in &o.parts {
        d.extend(kind.to_le_bytes());
        d.extend((bytes.len() as u32).to_le_bytes());
        d.extend(bytes);
    }
    d.into()
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|w| w.to_le_bytes()).collect()
}

impl Desk {
    fn new(name: &str, programs: &[(u64, u8, u8, Vec<u8>, Vec<u8>)], objects: &[Object]) -> Option<Desk> {
        let gpu = Arc::new(Gpu::get()?);
        let mut m = Memory(Vec::new());
        // (As large as the engine's: what lies in it is told from what is made for a draw by its address.)
        let records = m.take(32 * TITLE as usize);
        let nulls = m.take(8 * 8);
        // (A state with depth bounds is the second of two.)
        let states = [m.take(0x48), m.take(0x48)];
        put(states[1] + 0x44, 1u32);
        let states = m.of(states);
        let engine = Engine {
            take,
            take_async: take,
            resolve: [resolve; 4],
            pipeline: look_up,
            views: m.of(records as u64),
            views_delta: m.of(0x7000_0000_0000u64),
            nulls: [nulls, nulls + 24, nulls + 56],
            depth_states: states,
            quad_indices: m.of(0usize),
            fan_indices: 0,
            trackers: m.of(0usize),
            location,
            address_of,
            query_begins: query,
            query_ends: query,
            query_ended,
            time_ended: query_ended,
        };
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let arena = space.arena(ARENA, (1 << 20) + (64 << 10), 1 << 20, 1 << 20).expect("the arena");
        for address in [HIGH, RESULTS] {
            space.hold(address, 1 << 16).expect("memory");
        }
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(space.near(WORDS + 16 * PIECE).expect("the tables' buffer"));
        let files = Files::new(&gpu.device).expect("the books");
        let views = Views::new(&gpu.device, space.clone(), textures.clone(), tables, files).expect("views");
        let descriptions: Vec<Arc<[u8]>> = objects.iter().map(description).collect();
        let pack = Arc::new(pack(name, programs));
        let seconds: Vec<_> = pack.seconds().filter(|s| s.1 == super::super::desc::Stage::Compute).map(|(hash, _, form)| (hash, form)).collect();
        let programs = Programs::new(
            Pipelines::new(&gpu.device, pack, 2).expect("pipelines"),
            // (The objects are numbers from one.)
            Box::new(move |o| descriptions.get(o.checked_sub(1)?).cloned()),
            Duration::from_secs(20),
        )
        .with_seconds(&seconds);
        let ran = Arc::new(Mutex::new(Ran::default()));
        let lists = AtOnce { gpu: gpu.clone(), ran: ran.clone(), open: Mutex::default(), next: AtomicUsize::new(0) };
        let r = Arc::new(Renderer::new(&gpu.device, engine, space, textures, views, programs, Arc::new(lists)).expect("the renderer"));
        let ctx = m.take(CONTEXT);
        put(ctx + at::STATUS, m.take(4));
        put(ctx + at::QUAD_MASK, u64::MAX);
        let rec = Recorder::new(r.clone(), ctx, false, Arc::default()).expect("the recorder");
        Some(Desk { gpu, r, ran, m, ctx, arena, records, rec })
    }

    fn set<T>(&self, at: usize, value: T) {
        put(self.ctx + at, value);
    }
    /// The engine's setters say what changed.
    fn raise(&self, bits: u64) {
        // SAFETY: a place in the context.
        put(self.ctx + at::PENDING, unsafe { get::<u64>(self.ctx + at::PENDING) } | bits);
    }

    /// A table's layout: (slot of the context, entry) of shader views, of unordered ones, of constants.
    fn layout(&mut self, size: u16, shader: &[(u32, u32)], unordered: &[(u32, u32)], constants: &[(u32, u32)]) -> usize {
        let l = self.m.take(0x18 + 4 * 32);
        put(l + 8, size);
        put(l + 0xb, shader.len() as u8);
        put(l + 0xd, unordered.len() as u8);
        put(l + 0xf, constants.len() as u8);
        for (i, (slot, entry)) in shader.iter().chain(unordered).chain(constants).enumerate() {
            put(l + 0x18 + 4 * i, slot | entry << 16);
        }
        l
    }

    /// Binds the record of a persistent view, or of constants, to a slot of the context.
    fn bind(&mut self, kind: usize, slot: usize, record: usize) {
        let (place, field) = [(at::SHADER, engine::VIEW_RECORD), (at::UNORDERED, engine::VIEW_RECORD), (at::CONSTANT, engine::CONSTANT_RECORD)][kind];
        let object = self.m.take(0x40);
        put(object + field, record);
        self.set(place + 8 * slot, object);
        // (Every other one is bytes that still have to go to the card.)
        if let Some(sizes) = [Some(at::SHADER_LAZY), None, Some(at::CONSTANT_LAZY)][kind].filter(|_| slot % 2 == 1) {
            self.set(sizes + 2 * slot, LATE_BYTES);
        }
    }

    fn record(&self, slot: u32) -> usize {
        self.records + 32 * slot as usize
    }

    /// Constants of one draw: a record as the device writes it for the engine.
    fn constants(&mut self, slot: usize, address: u64, size: u32) {
        let record = self.m.of(constant_record(address, size));
        // SAFETY: just made.
        assert_eq!(unsafe { Views::constants_at(record as u64) }, Some((address, size)));
        self.bind(2, slot, record);
    }

    fn arena_words(&self, at: usize, w: &[u32]) {
        w.iter().enumerate().for_each(|(i, w)| put(self.arena + at + 4 * i, *w));
    }

    fn write(&self, address: u64, w: &[u32]) {
        // SAFETY: the tests' own words.
        unsafe { self.r.space.write(address, w.as_ptr().cast(), 4 * w.len() as u64) }.expect("written");
    }

    /// Ends the recorder's list (it runs at once) and reads what programs wrote.
    fn results(&mut self, count: usize) -> Vec<u32> {
        self.rec.end();
        let (buffer, at) = self.r.space.place(RESULTS).expect("the results' memory");
        let bytes = self.gpu.read_buffer(buffer, at, 4 * count as u64);
        bytes.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    /// (What the recorder counted in a list that is still open is not in it before [`Recorder::tell`].)
    fn count(&self, of: impl Fn(&Counts) -> &AtomicU64) -> u64 {
        of(&self.r.counts).load(Relaxed)
    }

    fn quiet(&self) {
        let mut said = self.gpu.complaints();
        // (A remark on speed: the engine says what it clears a texture to when it does.)
        said.retain(|s| !s.contains("did not pass any clear value"));
        assert!(said.is_empty(), "{}", said.join(" | "));
        assert!(self.r.whys.lock().unwrap().is_empty(), "{}", self.r.line());
    }
}

/// As the engine's device writes it ([`super::super::records`]).
fn constant_record(address: u64, size: u32) -> [u32; 8] {
    super::super::records::constants(address, size, super::super::records::NOWHERE)
}

/// How the finished programs find what a word names (`native_compute.hlsli`).
const FINDS: &str = "
    ByteAddressBuffer t_tables : register(t252, space1);
    ByteAddressBuffer t_shifts : register(t253, space1);
    uint table_at(uint word) { return (word >> 5) << 2; }
    uint entry(uint word, uint n) { return t_tables.Load(table_at(word) + 4 * n); }
    uint plain_raw(uint word, uint at) {
        bool arena = int(word) < 0;
        ByteAddressBuffer b = ResourceDescriptorHeap[arena ? 606783 : word];
        return b.Load((arena ? word << 4 : t_shifts.Load(4 * word)) + at);
    }
    uint packed_raw(uint word, uint at) {
        bool arena = int(word) < 0;
        ByteAddressBuffer b = ResourceDescriptorHeap[arena ? 606783 : word & 0xfffffff];
        return b.Load((arena ? word << 4 : (word >> 28) * 4) + at);
    }
    struct Rows { uint4 row[16]; };
";

const READS: &str = "
    cbuffer W : register(b0) { uint4 w[2]; };
    ByteAddressBuffer taken : register(t128, space1);
    cbuffer Taken : register(b128, space1) { uint4 taken_rows[1]; };
    Buffer<float4> alone : register(t0, space2);
    Buffer<float4> first : register(t1, space2);
    Buffer<float4> second : register(t2, space2);
    ByteAddressBuffer raw_alone : register(t3, space2);
    Buffer<float4> third : register(t4, space2);
    ByteAddressBuffer raw_among : register(t5, space2);
    ByteAddressBuffer theirs : register(t3, space1);
    RWByteAddressBuffer o : register(u4, space1);
    [numthreads(1, 1, 1)] void main() {
        o.Store(0, w[0].x);
        o.Store(4, raw(entry(w[0].y, 0), 4));
        o.Store(8, raw(entry(w[0].y, 1), 8));
        ConstantBuffer<Rows> c = ResourceDescriptorHeap[entry(w[0].y, 5)];
        o.Store(12, c.row[1].y);
        o.Store(16, raw(entry(w[0].z, 0), 0));
        o.Store(20, raw(entry(w[0].z, 1), 4));
        ConstantBuffer<Rows> d = ResourceDescriptorHeap[entry(w[0].z, 2)];
        o.Store(24, d.row[0].z);
        o.Store(28, taken.Load((w[1].x & 3) * 4));
        o.Store(32, taken_rows[0].w);
        o.Store(36, asuint(alone[1].x));
        o.Store(40, asuint(first[0].y));
        o.Store(44, asuint(second[0].z));
        o.Store(48, theirs.Load(4));
        o.Store(52, raw(entry(w[0].y, 6), 0));
        o.Store(56, w[1].y);
        // (Views in tables have their shifts from the top of the word down.)
        o.Store(60, raw_alone.Load((w[1].x >> 2 * (15 - 3) & 3) * 4 + 4));
        o.Store(64, raw_among.Load((w[1].x >> 2 * (15 - 5) & 3) * 4 + 4));
        o.Store(68, asuint(third[1].x));
    }";

/// Persistent views of the tests: bytes with their shift, numbers, constants.
fn persistent(d: &Desk) {
    let bytes = |address, shift| BufferView { unordered: false, form: Form::Raw, address, count: 64, shift, stride: 1 };
    let numbers = |address| BufferView { unordered: false, form: Form::Typed { format: 2, texel: 16 }, address, count: 8, shift: 0, stride: 0 };
    assert!(d.r.views.buffer(7, &bytes(HIGH + 0x100, 4)));
    assert!(d.r.views.buffer(8, &bytes(HIGH + 0x200, 8)));
    assert!(d.r.views.buffer(9, &numbers(HIGH + 0x300)));
    assert!(d.r.views.buffer(10, &numbers(HIGH + 0x400)));
    for (slot, at) in [(20, 0x1000), (22, 0x1100)] {
        d.r.views.describe(slot, &Says::Constant { address: HIGH + at, size: 256 });
        assert!(d.r.views.is_short(slot), "constants of the card's memory have a short address");
    }
    assert!(d.r.views.buffer(21, &bytes(HIGH + 0x500, 12)));
}

/// Every way a program gets at something, in a dispatch between draws; then what a change costs. Both kinds of programs: those that find
/// a raw view's shift in a list, and those that find it in the table's word.
#[test]
fn a_dispatch_reads_everything_the_engine_bound() {
    for (flags, raw) in [(0, "plain_raw"), (1, "packed_raw")] {
        let Some(code) = compiled("cs_6_6", &format!("#define raw {raw}\n{FINDS}{READS}")) else { return };
        if !reads(raw, flags, code) {
            return;
        }
    }
}

#[test]
fn a_program_without_the_group_word_cannot_be_told_to_pair() {
    let Some(code) = compiled("cs_6_6", "[numthreads(8, 8, 1)] void main() {}") else { return };
    let hash = 0x2dc3_64df_5d32_78b8;
    let object = Object { programs: vec![(5, hash)], parts: vec![] };
    let Some(d) = Desk::new("no-group-word", &[(hash, 3, 0, Data::of(COMPUTE).written(), code)], &[object]) else { return };
    let program = d.r.programs.of(1).unwrap();
    let made = d.r.programs.ready(&program, false).unwrap();
    assert!(!parts::told(&made.plan));
    assert!(!made.paired);
}

/// A list of rays or tiles with more groups than the card runs in a row: every group runs once, and numbers nobody meant run nothing.
#[test]
fn a_long_dispatch_runs_in_parts() {
    const COUNTS: &str = "
        cbuffer W : register(b0) { uint first; };
        RWByteAddressBuffer o : register(u4, space1);
        [numthreads(1, 1, 1)] void main(uint3 g : SV_GroupID) {
            uint n = g.x + first;
            o.InterlockedAdd(0, 1);
            o.InterlockedAdd(4, n);
            o.InterlockedMax(8, n);
        }";
    let Some(code) = compiled("cs_6_6", COUNTS) else { return };
    let data = Data { stage: COMPUTE, words: vec![[0, 0, 6 + 0x104, 0]], roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::default() };
    // Give the test program the hash of a list whose length goes by its contents (parts::BY_CONTENT).
    let hash = 0x559d_9f01_84e1_5fe3;
    let object = Object { programs: vec![(5, hash)], parts: vec![] };
    let Some(mut d) = Desk::new("parts", &[(hash, 3, 0, data.written(), code)], &[object]) else { return };
    let program = d.m.take(0x130);
    put(program + 0x108, [0xffu8; 4]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    d.set(Pipe::Compute.values().3, RESULTS);
    let sum = |n: u32| (0..n).fold(0u32, u32::wrapping_add);
    for (n, in_parts) in [(5u32, 0), (65_535, 0), (65_536, 1), (259_200, 1)] {
        d.write(RESULTS, &[0; 3]);
        d.write(HIGH + 0x40, &[n, 1, 1]);
        let before = d.count(|c| &c.in_parts);
        unsafe { d.rec.dispatch([n, 1, 1], None) };
        assert_eq!(d.results(3), [n, sum(n), n - 1], "{n} groups");
        d.rec.tell();
        assert_eq!(d.count(|c| &c.in_parts), before + in_parts);
        // (Nobody knows how many this program has: it always goes in parts.)
        d.write(RESULTS, &[0; 3]);
        unsafe { d.rec.dispatch([0; 3], Some(HIGH + 0x40)) };
        assert_eq!(d.results(3), [n, sum(n), n - 1], "{n} groups by the card's numbers");
        assert_eq!(d.count(|c| &c.in_parts), before + in_parts + 1, "the indirect numbers must go through the cutter");
    }
    for never in [[u32::MAX; 3], [0, 1, 1], [70_000, 70_000, 1], [2_000_000, 1, 1]] {
        d.write(RESULTS, &[0; 3]);
        d.write(HIGH + 0x40, &never);
        unsafe { d.rec.dispatch([0; 3], Some(HIGH + 0x40)) };
        let most = if never[0] == 2_000_000 { 65_535 } else { 0 };
        assert_eq!(d.results(1), [most], "{never:?}");
    }
    d.quiet();
}

#[test]
fn v46_async_copy_preserves_bound_descriptors_and_results() {
    // The existing direct-list fixture exercises both CPU copy routes on
    // identical GPU inputs. A six-entry bundle includes duplicates and gaps.
    let Some(code) = compiled("cs_6_6", &format!("#define raw plain_raw\n{FINDS}{READS}")) else {
        eprintln!("v46 descriptor GPU check skipped: DXC unavailable");
        return;
    };
    if !check_reads("v46_simple", 0, code.clone(), Some(false)) {
        eprintln!("v46 descriptor GPU check skipped: test device unavailable");
        return;
    }
    assert!(check_reads("v46_batch", 0, code, Some(true)));
}

fn reads(name: &str, flags: u32, code: Vec<u8>) -> bool {
    check_reads(name, flags, code, None)
}

fn check_reads(name: &str, flags: u32, code: Vec<u8>, async_copy: Option<bool>) -> bool {
    let data = Data {
        stage: COMPUTE,
        // (Number, title's parameter, source, dword.)
        words: vec![
            [0, u32::from(CONSTANTS), FROM_CONSTANTS, 2],
            [1, u32::from(TABLE_A), TABLE, 0],
            [2, u32::from(TABLE_B), TABLE, 0],
            [4, 0, SHIFTS, 0],
            [5, u32::from(CONSTANTS), FROM_CONSTANTS, 0],
        ],
        roots: [vec![128], vec![ROOT_SRV, 252, 253, 128], vec![ROOT_UAV]],
        slot_views: vec![[u32::from(TABLE_A), 5], [u32::from(TABLE_B), 2]],
        cbvs: vec![[128, u32::from(TABLE_A), 4]],
        raw_srvs: vec![[128, u32::from(TABLE_A), 3, 0]],
        srvs: [(2, 10), (2, 10), (7, 10), (1, 11), (2, 10), (3, 11)].iter().zip(0..).map(|(&(entry, shape), n)| [n, u32::from(TABLE_A), entry, shape]).collect(),
        bundle: if async_copy.is_some() { 6 } else { 2 },
        flags,
        ..Data::default()
    };
    let object = Object { programs: vec![(5, 0xc0de)], parts: vec![] };
    let Some(mut d) = Desk::new(name, &[(0xc0de, 3, 0, data.written(), code)], &[object]) else { return false };
    if let Some(batched) = async_copy {
        // Leave the actual command list and queue untouched. Isolate
        // descriptor-copy policy from every other recorder optimization.
        d.rec.draw_setup = false;
        d.rec.dispatch_setup = false;
        d.rec.async_copy = batched;
    }
    persistent(&d);
    let sources = |d: &Desk| [7, 8, 9, 10].map(|s| (d.r.views.va(s), d.r.views.word(s, false), d.r.views.word(s, true)));
    let before_copy = async_copy.map(|_| sources(&d));
    let floats = |f: [f32; 8]| f.map(f32::to_bits);
    d.write(HIGH + 0x100, &[0, 70, 71, 72, 73]);
    d.write(HIGH + 0x200, &[0, 0, 80, 81, 82]);
    d.write(HIGH + 0x300, &floats([0.0, 0.5, 0.0, 0.0, 9.25, 0.0, 0.0, 0.0]));
    d.write(HIGH + 0x400, &floats([0.0, 0.0, 10.5, 0.0, 0.0, 0.0, 0.0, 0.0]));
    d.write(HIGH + 0x500, &[0, 0, 0, 210, 211]);
    d.write(HIGH + 0x1000, &[200, 201]);
    d.write(HIGH + 0x1100, &[220, 221, 222]);
    // The first table is put together for the draw, the second is a run of persistent records from number 20 on.
    let a = d.layout(8, &[(3, 1), (4, 3), (5, 2), (6, 7)], &[], &[(1, 0), (2, 4), (9, 5), (11, 6)]);
    let b = d.layout(3, &[(3, 0), (3, 1), (3, 2)], &[], &[]);
    let program = d.m.take(0x130);
    [0xffu8, 0xff, TABLE_A, TABLE_B].iter().enumerate().for_each(|(i, s)| put(program + 0x108 + i, *s));
    put(program + 0xe8 + 16, a);
    put(program + 0xe8 + 24, b);
    put(program + 0x10e, [CONSTANTS, 4]);
    put(program + 0x110, [ROOT_SRV, 1]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    [(3, 7), (4, 8), (5, 9), (6, 10)].iter().for_each(|&(slot, record)| d.bind(0, slot, d.record(record)));
    d.arena_words(0x40, &[11, 12, 13, 14]);
    d.arena_words(0x100, &[0, 0, 0, 42]);
    d.arena_words(0x200, &[0, 0, 0, 0, 0, 52]);
    d.constants(1, ARENA + 0x40, 16);
    // (The engine's own code names the arena by the processor's address in places.)
    d.constants(2, d.arena as u64 + 0x100, 16);
    d.constants(9, ARENA + 0x200, 64);
    let (ready, constants, shader, unordered) = Pipe::Compute.values();
    d.set(ready + 24, d.record(20) as u64 + 0x7000_0000_0000);
    d.set(constants, [1u32, 2, 1234, 4]);
    d.set(shader, HIGH + 0x204);
    d.set(unordered, RESULTS);

    // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    // (Nothing is bound to the slot of entry 6, and the engine has no null for it here: zero.)
    let mut want = [1234, 12, 72, 52, 200, 211, 222, 80, 42, 9.25f32.to_bits(), 0.5f32.to_bits(), 10.5f32.to_bits(), 80, 0, 1, 71, 81, 9.25f32.to_bits()];
    assert_eq!(d.results(want.len()), want);
    assert_eq!((d.ran.lock().unwrap().tokens.len(), d.count(|c| &c.lists), d.count(|c| &c.dispatches)), (1, 1, 1));

    if let Some(enabled) = async_copy {
        d.rec.tell();
        assert_eq!(before_copy, Some(sources(&d)));
        assert_eq!(d.count(|c| &c.async_copy_batches), u64::from(enabled));
        // Source slots 9,9,10,7,9,8 require five ordered simple copies.
        assert_eq!(d.count(|c| &c.async_copy_saved), if enabled { 4 } else { 0 });
        assert_eq!(d.count(|c| &c.dispatch_copy_batches), 0);
        d.quiet();
        return true;
    }

    // The same again: nothing is put together anew but what a new list has to have.
    unsafe {
        d.rec.dispatch([1, 1, 1], None);
        d.rec.tell();
        let before = [&d.r.counts.tables, &d.r.counts.table_words, &d.r.counts.runs].map(|c| c.load(Relaxed));
        d.rec.dispatch([1, 1, 1], None);
        d.rec.tell();
        assert_eq!([&d.r.counts.tables, &d.r.counts.table_words, &d.r.counts.runs].map(|c| c.load(Relaxed)), before);
        // Other constants for the next one: the table is another, and only it. (It writes where the others did, in the same list: the engine
        // says so between them, else the card may run them side by side and any of them can be the last to write.)
        d.rec.tracker.memory();
        d.arena_words(0x300, &[0, 99]);
        d.constants(1, ARENA + 0x300, 16);
        d.raise(engine::table_bits(2));
        d.set(constants + 8, 77u32);
        d.rec.dispatch([1, 1, 1], None);
        d.rec.tell();
        assert_eq!(d.count(|c| &c.tables), before[0] + 1);
    }
    (want[0], want[1]) = (77, 99);
    assert_eq!(d.results(want.len()), want);

    // A wait the engine puts into its list ends ours: what comes is another, of the same list of its.
    unsafe {
        d.rec.end();
        d.set(constants + 8, 78u32);
        d.rec.dispatch([1, 1, 1], None);
        want[0] = 78;
        assert_eq!(d.results(want.len()), want);
        let tokens = d.ran.lock().unwrap().tokens.clone();
        assert!(tokens.len() > 2 && tokens.iter().all(|t| *t == tokens[0]), "{tokens:x?}");
        // A split of its list too: the next one goes on from it, and what a split leaves behind has a list to end in.
        let count = tokens.len();
        let went = |d: &Desk| d.ran.lock().unwrap().tokens.len();
        d.rec.split();
        assert_eq!(went(&d), count, "nothing was open");
        // Leave a depth plane on its twin. The otherwise empty continuation must copy it back.
        let (_, depth, _) = d.texture(53, DEPTH | UNORDERED, 1, false, 0);
        d.rec.first_use(depth, [0xffff; 3], true);
        d.set(constants + 8, 80u32);
        d.rec.dispatch([1, 1, 1], None);
        d.rec.split();
        assert_eq!(went(&d), count + 1);
        d.rec.split();
        d.rec.end();
        let ended = count + 1 + usize::from(lean());
        assert_eq!(went(&d), ended, "everything goes home");
        d.rec.end();
        assert_eq!(went(&d), ended);
        d.rec.segment();
        want[0] = 80;
        assert_eq!(d.results(want.len()), want);
        d.set(constants + 8, 78u32);
        d.rec.dispatch([1, 1, 1], None);
        want[0] = 78;
        assert_eq!(d.results(want.len()), want);
    }

    // The number of groups by an address of the card's: none is a dispatch of nothing.
    d.write(HIGH + 0x2000, &[0, 1, 1, 1, 1, 1]);
    let looks = crate::render::sheet::Programs::new(&d.gpu.device).unwrap();
    listing::begin(&d.gpu.device, &looks).unwrap();
    unsafe {
        d.set(constants + 8, 79u32);
        d.rec.dispatch([0; 3], Some(HIGH + 0x2000));
        assert_eq!(d.results(want.len()), want);
        d.rec.dispatch([0; 3], Some(HIGH + 0x200c));
        want[0] = 79;
        assert_eq!(d.results(want.len()), want);
    }
    // (And both are in the list of the frame, with the numbers the card used.)
    let list = listing::end().unwrap().text().unwrap();
    let mut lines: Vec<&str> = list.lines().collect();
    // (First the lists in the order they ran in: each dispatch had one to itself.)
    let ran = lines.remove(0).strip_prefix("RAN ").unwrap();
    assert_eq!(lines.len(), 2, "{list}");
    assert_eq!(ran, lines.iter().map(|l| l.split('.').next().unwrap()).collect::<Vec<_>>().join(" "));
    let bytes = d.r.bytes_at(HIGH + 0x2000, 24);
    assert!(bytes.starts_with("     0: 00000000 00000001 00000001 00000001 | 0.000000e0 1.4") && bytes.lines().count() == 2, "{bytes}");
    for (line, end) in lines.iter().zip([format!("dispatch at {:#x}", HIGH + 0x2000), format!("dispatch at {:#x}", HIGH + 0x200c)]) {
        assert!(line.contains(" cs=") && line.contains(&end), "{line}");
    }
    assert!(lines[0].ends_with(" ARGS [0, 1, 1]") && lines[1].ends_with(" ARGS [1, 1, 1]"), "{list}");
    println!("{list}");
    // Constants that begin between two multiples of 256, as in the game's files: read by their address, and from one copy both as a root
    // view and through a slot, for as long as nobody writes them.
    let between = HIGH + 0x1250;
    d.write(between, &[600, 601, 602, 603, 604, 605]);
    d.r.views.describe(23, &Says::Constant { address: between, size: 64 });
    put(d.record(23), constant_record(between, 64));
    [1, 2, 9].iter().for_each(|&slot| d.bind(2, slot, d.record(23)));
    d.raise(engine::table_bits(2));
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    (want[1], want[8], want[3]) = (601, 603, 605);
    assert_eq!(d.results(want.len()), want);
    assert_eq!((d.r.kept.numbers(), d.count(|c| &c.beside)), ((1, 0, 0), 0));
    // (`results` ran the list: the next one asks again.)
    for (n, first) in [600u32, 610].into_iter().enumerate() {
        d.write(between, &[first, first + 1, first + 2, first + 3, first + 4, first + 5]);
        d.raise(engine::table_bits(2));
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        (want[1], want[8], want[3]) = (first + 1, first + 3, first + 5);
        assert_eq!(d.results(want.len()), want);
        assert_eq!((d.r.kept.numbers(), d.count(|c| &c.beside)), ((1, n as u64 + 1, 0), 0));
    }
    // Constants in the title's own memory, which has no short address: a draw's own (one copy for the list), and those a record keeps.
    let own = d.m.take(3 << 16).next_multiple_of(1 << 16);
    put(own + 0x50, [700u32, 701, 702, 703, 704, 705]);
    put(own + 0x150, [800u32, 801, 802, 803, 804, 805]);
    [1, 2, 9].iter().for_each(|&slot| d.constants(slot, own as u64 + 0x50, 64));
    d.raise(engine::table_bits(2));
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    (want[1], want[8], want[3]) = (701, 703, 705);
    assert_eq!(d.results(want.len()), want);
    assert_eq!((d.count(|c| &c.beside), d.count(|c| &c.beside_bytes)), (1, 64));
    put(d.record(24), constant_record(own as u64 + 0x150, 64));
    d.r.views.describe(24, &Says::Constant { address: own as u64 + 0x150, size: 64 });
    // (Copied with the record: what the engine does there afterwards belongs to another.)
    put(own + 0x150, [0u32; 6]);
    [1, 2, 9].iter().for_each(|&slot| d.bind(2, slot, d.record(24)));
    d.raise(engine::table_bits(2));
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    (want[1], want[8], want[3]) = (801, 803, 805);
    assert_eq!(d.results(want.len()), want);
    assert_eq!((d.count(|c| &c.beside), d.r.kept.numbers().0), (1, 1));
    // The engine's own record for no constants, copied into a slot: nought, and nothing is said about it.
    let none = [u32::from_le_bytes(*b"vVIE"), 0x17ae, 1, 0, 0, 0, 0, 0];
    let engines = d.m.of(none);
    put(d.r.engine.nulls[2], engines);
    put(d.record(25), none);
    unsafe { d.r.views.record(25, d.record(25) as u64) };
    [1, 2, 9].iter().for_each(|&slot| d.bind(2, slot, d.record(25)));
    d.raise(engine::table_bits(2));
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    (want[1], want[8], want[3]) = (0, 0, 0);
    assert_eq!(d.results(want.len()), want);
    d.rec.segment();
    d.r.frame();
    d.quiet();
    true
}

const PLACES: &str = "
    cbuffer W : register(b0) { uint4 w[1]; };
    struct I { float2 at : POSITION; float4 colour : COLOR; };
    struct O { float4 at : SV_Position; float4 colour : TEXCOORD0; };
    O main(I i) { O o; o.at = float4(i.at, asfloat(w[0].x), 1); o.colour = i.colour; return o; }";
const COLOURS: &str = "
    cbuffer W : register(b0) { uint4 w[1]; };
    float4 main(float4 at : SV_Position, float4 colour : TEXCOORD0) : SV_Target {
        #ifdef QUAD
        if ((w[0].y >> ((uint(at.x) & 1) | (uint(at.y) & 1) << 1) & 1) == 0) discard;
        #endif
        return colour + float4(asfloat(plain_raw(entry(w[0].x, 0), 0)), 0, 0, 0); }";
/// Shows the depth it is tested against.
const SHOWS_DEPTH: &str = "
    Texture2D<float> depth : register(t0, space2);
    float4 main(float4 at : SV_Position, float4 colour : TEXCOORD0) : SV_Target { return float4(depth[uint2(at.xy)].xxx, 1); }";
const READS_PICTURE: &str = "
    Texture2D<float4> picture : register(t0, space2);
    RWByteAddressBuffer o : register(u4, space1);
    [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) {
        uint4 c = uint4(picture[p] * 255 + 0.5);
        o.Store(4 * (p.y * 8 + p.x), c.x | c.y << 8 | c.z << 16 | c.w << 24); }";
const WRITES_PICTURE: &str = "
    RWTexture2D<unorm float4> picture : register(u0, space2);
    [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) { picture[p] = float4(p.x / 255.0, p.y / 255.0, 0, 1); }";

const RED: u32 = 0xff00_00ff;
const GREEN: u32 = 0xff00_ff00;
const BLUE: u32 = 0xffff_0000;
const MAGENTA: u32 = 0xffff_00ff;

/// A pipeline of the test: the console's topology, the pixel program, whether depth is written (else tested: at least as near as what is
/// there), whether it has bounds.
fn drawing(topology: u32, pixel: u64, writes: bool) -> Object {
    let mut inputs = words(&[2]);
    for (name, rest) in [(&b"POSITION\0"[..], [0, 16, 0, 0, 0, 0]), (b"COLOR\0", [0, 2, 1, 0, 0, 0])] {
        inputs.extend(words(&[name.len() as u32]));
        inputs.extend(name);
        inputs.extend(words(&rest));
    }
    Object {
        programs: vec![(0, 0x51), (1, pixel)],
        parts: vec![
            (10, words(&[3, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0])),
            (12, inputs),
            (14, words(&[topology])),
            (15, words(&[28, 0, 0, 0, 0, 0, 0, 0, 1])),
            (16, words(&[40])),
            (21, words(&[1, u32::from(writes), if writes { 8 } else { 7 }, 0, 0xffff, 1, 1, 1, 8, 1, 1, 1, 8, 1, 0])),
        ],
    }
}

/// Draws of every kind into one picture, read by a dispatch after a barrier of the engine's.
#[test]
fn draws_of_every_kind_make_the_picture_they_should() {
    let quad = format!("#define QUAD\n{FINDS}{COLOURS}");
    let sources = [("vs_6_0", PLACES), ("ps_6_6", &format!("{FINDS}{COLOURS}")), ("ps_6_6", &quad), ("ps_6_0", SHOWS_DEPTH), ("cs_6_0", READS_PICTURE), ("cs_6_0", WRITES_PICTURE)];
    let code: Vec<_> = sources.iter().map_while(|(profile, source)| compiled(profile, source)).collect();
    let Ok([places, colours, masked, shows, picture, writes]) = <[Vec<u8>; 6]>::try_from(code) else { return };
    let table = [0, u32::from(TABLE_A), TABLE, 0];
    let system = [vec![], vec![252, 253], vec![]];
    let a = u32::from(TABLE_A);
    let programs = [
        (0x51, 1, 0, Data { words: vec![[0, u32::from(CONSTANTS), FROM_CONSTANTS, 1]], ..Data::of(VERTEX) }.written(), places),
        (0x52, 2, 0, Data { words: vec![table], roots: system.clone(), ..Data::of(PIXEL) }.written(), colours),
        (0x52, 0, 0, Data { words: vec![table, [1, 0, MASK, 0]], roots: system, ..Data::of(PIXEL) }.written(), masked),
        (0x53, 2, 0, Data { srvs: vec![[0, a, 1, 2]], ..Data::of(PIXEL) }.written(), shows),
        (0x54, 3, 0, Data { srvs: vec![[0, a, 0, 2]], roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::of(COMPUTE) }.written(), picture),
        (0x55, 3, 0, Data { uavs: vec![[0, a, 1, 2]], ..Data::of(COMPUTE) }.written(), writes),
    ];
    let objects = [
        drawing(19, 0x52, true),
        drawing(32, 0x52, true),
        drawing(3, 0x52, true),
        drawing(3, 0x53, false),
        Object { programs: vec![(5, 0x54)], parts: vec![] },
        Object { programs: vec![(5, 0x55)], parts: vec![] },
    ];
    let Some(mut d) = Desk::new("draws", &programs, &objects) else { return };
    // The engine's records of pipelines: made (its sign), and the API's object.
    let pipelines: Vec<usize> = (1..=4usize)
        .map(|object| {
            let p = d.m.take(0x40);
            put(p + 0x1d, 0x80u8);
            put(p + 0x38, object);
            p
        })
        .collect();
    // Both kinds of programs have one table: constants, a texture or two.
    let of_draws = d.layout(2, &[(4, 1)], &[], &[(1, 0)]);
    let of_dispatches = d.layout(2, &[(6, 0)], &[(2, 1)], &[]);
    let layout = d.m.take(0x90);
    put(layout + 0x30, of_draws);
    put(layout + 0x50, [TABLE_A, 0xff, 0xff, 0xff]);
    put(layout + 0x56, [CONSTANTS, 2]);
    // (Looked up, the pipeline is the one for triangles.)
    put(layout + 0x80, pipelines[2]);
    d.set(at::LAYOUT, layout);
    let compute = [5usize, 6].map(|object| {
        let p = d.m.take(0x130);
        put(p + 0xe8, of_dispatches);
        put(p + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
        put(p + 0x112, [ROOT_UAV, 1]);
        put(p + 0x120, object);
        p
    });
    d.set(Pipe::Compute.values().3, RESULTS);

    // The pictures: what the draws go to, their depth, and one a dispatch writes.
    let shape = |format, flags| [3, 0, 0, 0, 8, 0, 8, 1 | 1 << 16, format, 1, 0, 0, flags, 0u32];
    let [colour, depth, other] = [(28, TARGET), (40, DEPTH), (28, UNORDERED)].map(|(format, flags)| api::plain(shape(format, flags), 0));
    let onto = d.onto(0, colour, false, None);
    let deep = d.onto(0, depth, true, None);
    // Tested only: bit 0 of the third word.
    let tested = d.onto(0, depth, true, Some([40, 3, 1, 0, 0, 0]));
    d.r.views.own(30, colour, &shape(28, TARGET), None, false);
    d.r.views.own(31, depth, &shape(40, DEPTH), Some(&[41, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0]), false);
    d.r.views.own(32, other, &shape(28, UNORDERED), Some(&[28, 4, 0, 0, 0, 0, 0, 0, 0, 0]), true);
    d.r.views.own(33, other, &shape(28, UNORDERED), None, false);
    d.set(at::TARGETS, onto);
    d.set(at::TARGET_COUNT, 1u32);
    d.set(at::DEPTH, deep);
    d.set(at::VIEWPORT, [0f32, 0.0, 8.0, 8.0, 0.0, 1.0]);

    // Vertices: three corners of all of it, four of its left half, a triangle over all of it.
    let places: [[f32; 2]; 10] =
        [[-1.0, 1.0], [-1.0, -1.0], [1.0, 1.0], [-1.0, 1.0], [0.0, 1.0], [0.0, -1.0], [-1.0, -1.0], [-1.0, 1.0], [3.0, 1.0], [-1.0, -3.0]];
    let colours = |n| [f32::from(n < 3), f32::from((3..7).contains(&n)), f32::from(n >= 7), 1.0];
    d.write(HIGH, &places.concat().iter().map(|f| f.to_bits()).collect::<Vec<_>>());
    d.write(HIGH + 0x100, &(0..10).flat_map(colours).map(f32::to_bits).collect::<Vec<_>>());
    d.write(HIGH + 0x400, &[1 << 16, 2, 2 | 3 << 16]);
    d.write(HIGH + 0x500, &[8 << 16 | 7, 9]);
    let buffer = |d: &mut Desk, address: u64, count: u32, stride: u16| {
        let o = d.m.take(0x40);
        put(o + 0x38, address);
        put(o + 8, count);
        // (Some engine buffers have more in the bits above.)
        put(o + 0xc, stride | 0x3000);
        o
    };
    let (of_places, of_colours) = (buffer(&mut d, HIGH, 10, 8), buffer(&mut d, HIGH + 0x80, 288, 1));
    // A place with nothing in it: the engine moves the rest up. The colours begin 128 bytes into their buffer.
    d.set(at::VERTEX, [of_places, 0, of_colours]);
    d.set(at::VERTEX_COUNT, 3u32);
    d.set(at::VERTEX_PLACE, [8u64, 0, 0x80 << 32 | 16]);
    let quads = buffer(&mut d, HIGH + 0x400, 6, 2);
    put(d.r.engine.quad_indices, quads);
    let own = buffer(&mut d, HIGH + 0x500, 3, 2);
    d.set(at::INDEX, own);
    d.arena_words(0x40, &[0f32.to_bits()]);
    d.arena_words(0x80, &[1f32.to_bits()]);
    d.constants(1, ARENA + 0x40, 16);
    d.bind(0, 4, d.record(31));
    let constants = Pipe::Graphics.values().1;
    let rows = |d: &Desk, from: i32, to: i32| d.set(at::SCISSOR, [0, from, 8, to - from]);

    // SAFETY: the context is as the engine leaves it before each draw, and this is its thread.
    unsafe {
        d.set(constants, [0u32, 0.6f32.to_bits()]);
        // All of it red, by three corners; wider than the viewport, as passes leave it that want no scissor.
        d.set(at::SCISSOR, [0i32, 0, 16384, 16384]);
        d.set(at::PIPELINE, pipelines[0]);
        d.set(at::TOPOLOGY, engine::RECTANGLES);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 });
        // The left half green, by four.
        d.set(at::PIPELINE, pipelines[1]);
        d.set(at::TOPOLOGY, engine::QUADS);
        d.rec.draw(Work::Vertices { count: 4, instances: 1, first: 3 });
        // Two rows blue, by indices, with the pipeline looked up.
        d.set(at::PIPELINE, 0usize);
        d.set(at::TOPOLOGY, 4u8);
        d.raise(engine::PIPELINE);
        rows(&d, 0, 2);
        d.rec.draw(Work::Indices { count: 3, instances: 1, first: 0, base: 0 });
        // Two rows with other constants, by arguments of the card's.
        d.write(HIGH + 0x600, &[3, 1, 7, 0]);
        d.constants(1, ARENA + 0x80, 16);
        d.raise(engine::table_bits(0));
        rows(&d, 6, 8);
        d.rec.draw(Work::Indirect { kind: 0, address: HIGH + 0x600 });
        // In two more only the second pixel of each four.
        d.set(at::QUAD_MASK, 0xffff_0000u64);
        rows(&d, 4, 6);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
        // None of them: nothing to draw.
        d.set(at::QUAD_MASK, 0u64);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
        assert_eq!(d.count(|c| &c.masked), 1);
        d.set(at::QUAD_MASK, u64::MAX);
        // The depth there is out of these bounds: nothing.
        d.set(at::DEPTH_STATE, 1u16);
        d.set(at::DEPTH_BOUNDS, [0.75f32, 1.0]);
        rows(&d, 0, 8);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
        d.set(at::DEPTH_STATE, 0u16);
        // The depth on the picture where it is tested against: in the two last columns. (This one and the next are written down.)
        let looks = crate::render::sheet::Programs::new(&d.gpu.device).unwrap();
        listing::begin(&d.gpu.device, &looks).unwrap();
        d.set(at::DEPTH, tested);
        d.set(at::PIPELINE, pipelines[3]);
        d.raise(engine::PIPELINE | engine::TARGETS);
        d.set(at::SCISSOR, [6i32, 0, 2, 8]);
        d.set(constants, [0u32, 0.75f32.to_bits()]);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
        // Farther than what is there: nothing.
        d.set(at::SCISSOR, [0i32, 0, 8, 8]);
        d.set(constants, [0u32, 0.25f32.to_bits()]);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
    }
    d.rec.tell();
    assert_eq!((d.count(|c| &c.draws), d.count(|c| &c.left_out)), (8, 1), "{}", d.r.line());
    let mut want = [[0u32; 8]; 8];
    for (y, row) in want.iter_mut().enumerate() {
        for (x, p) in row.iter_mut().enumerate() {
            *p = match (x, y) {
                // (0.6 of 255.)
                (6.., _) => 0xff99_9999,
                (_, 0..2) => BLUE,
                (_, 6..) => MAGENTA,
                (_, 4..6) if x & 1 == 1 && y & 1 == 0 => MAGENTA,
                (0..4, _) => GREEN,
                _ => RED,
            };
        }
    }

    // A dispatch reads the picture: the engine says so first, by a record among its barriers.
    let barrier = |d: &mut Desk, object: usize, from: u32, to: u32| {
        let record = d.m.take(64);
        put(record + 0x10, [from, to]);
        put(record + 0x18, object);
        put(record + 0x20, [u32::MAX, 0, 0, 0, 0, 0]);
        let b = engine::GRAPHICS_BLOCK;
        d.set(b + block::GROUPS, [1u32, 1]);
        d.set(b + block::GROUPS + 8, record);
        d.set(b + block::GROUP_COUNT, 1u32);
    };
    let picture = |d: &mut Desk, slot: u32| {
        d.set(at::PROGRAM, compute[0]);
        d.bind(0, 6, d.record(slot));
        d.raise(engine::table_bits(0));
        // SAFETY: as above.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        let all = d.results(64);
        <[[u32; 8]; 8]>::try_from(all.chunks(8).map(|r| r.try_into().unwrap()).collect::<Vec<_>>()).unwrap()
    };
    barrier(&mut d, colour, 2, 6);
    let got = picture(&mut d, 30);
    assert_eq!(got, want, "{got:08x?}");
    // The list's end is written down too: what became of the draws, and what is in the textures behind them.
    let listing = listing::end().unwrap();
    // SAFETY: as above.
    assert!(unsafe { d.rec.aside(&[], |list| listing.resolve(list, &d.gpu.device)) });
    assert_eq!(d.results(1).len(), 1);
    let line = d.r.textures.of(0xb000, &[2, 0, 0, 0, 64, 0, 1, 1 | 1 << 16, 10, 1, 0, 0, UNORDERED, 0]).expect("a texture of one dimension");
    let views: ID3D12DescriptorHeap = unsafe {
        let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, ..Default::default() };
        d.gpu.device.CreateDescriptorHeap(&desc).unwrap()
    };
    let at = unsafe { views.GetCPUDescriptorHandleForHeapStart() };
    assert!(crate::render::sheet::look_at(&d.gpu.device, &line, at).is_none(), "no picture of it");
    let list = listing.text().unwrap();
    println!("{list}");
    let counts: Vec<&str> = list.lines().filter_map(|l| l.split(" COUNTS ").nth(1)).collect();
    assert_eq!(counts, ["vertices 3 groups 0 triangles 1 clipped 1 pixels 16", "vertices 3 groups 0 triangles 1 clipped 1 pixels 0"], "{list}");
    let left = |object: usize| {
        let name = format!(" LEFT tex{}: ", d.r.textures.get(object).unwrap().id);
        list.lines().find_map(|l| l.split(&name).nth(1)).unwrap_or_else(|| panic!("{name}: {list}"))
    };
    assert!(left(colour).starts_with("least [0.0, 0.0, 0.0] greatest [1.0, 1.0, 1.0] mean "), "{list}");
    // First stand the lists in the order they ran in, those of the frame alone: here it is one.
    let ran = list.lines().next().and_then(|l| l.strip_prefix("RAN ")).unwrap();
    assert!(list.lines().skip(1).all(|l| l.starts_with(&format!("{ran}.")) || l.starts_with(&format!("{ran} LEFT "))), "{list}");

    // Another list: the target is one again without a word of the engine's, and what a dispatch wrote is read by the next.
    unsafe {
        d.set(at::DEPTH, deep);
        d.set(at::PIPELINE, pipelines[0]);
        d.set(at::TOPOLOGY, engine::RECTANGLES);
        d.raise(engine::PIPELINE | engine::TARGETS);
        d.set(at::SCISSOR, [0i32, 0, 8, 1]);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 });
        want[0] = [RED; 8];
        barrier(&mut d, colour, 2, 6);
        assert_eq!(picture(&mut d, 30), want);

        // Nothing was done with the other one so far: it takes no memory, and its views show nothing. A barrier for programs that read it
        // changes nothing of that; when some are to write it, it is there, and in the views that were written before.
        assert!(d.r.textures.get(other).is_none() && d.r.textures.get(colour).is_some());
        assert_eq!(picture(&mut d, 33), [[0; 8]; 8]);
        d.rec.first_use(other, [0xffff; 3], false);
        assert!(d.r.textures.get(other).is_none());
        println!("{}", d.r.views.line());
        d.rec.first_use(other, [0xffff; 3], true);
        assert!(d.r.textures.get(other).is_some_and(|t| t.bytes >= 4 * 64));
        println!("{}\n{}", d.r.views.line(), d.r.textures.line());
        d.set(at::PROGRAM, compute[1]);
        d.bind(1, 2, d.record(32));
        d.raise(engine::table_bits(0));
        d.rec.dispatch([1, 1, 1], None);
        barrier(&mut d, other, 3, 6);
        let got = picture(&mut d, 33);
        assert_eq!(got, std::array::from_fn(|y| std::array::from_fn(|x| 0xff00_0000 | (y as u32) << 8 | x as u32)));
    }
    d.rec.segment();
    d.r.frame();
    d.quiet();
}

/// The engine's objects of textures and buffers.
impl Desk {
    fn texture(&mut self, format: u8, flags: u32, mips: u8, rows: bool, address: u64) -> (usize, usize, [u32; 14]) {
        let shape = [3, 0, 0, 0, 8, 0, 8, 1 | u32::from(mips) << 16, u32::from(format), 1, 0, 0, flags, 0u32];
        let api = if rows { api::buffer(address, 65536) } else { api::plain(shape, address) };
        let o = self.m.take(0x90);
        put(o + 0xe, if rows { 0x100u16 } else { 0 });
        put(o + 0x10, 0x980 | if rows { 1u16 << 3 } else { 0 });
        put(o + 0x12, 1u16);
        put(o + 0x20, api);
        put(o + 0x38, [8u16, 8, 1]);
        put(o + 0x3e, [1u8, format]);
        put(o + 0x42, mips);
        (o, api, shape)
    }
    /// A view of such an object to draw into it, as the engine's device writes it.
    fn onto(&mut self, texture: usize, object: usize, depth: bool, words: Option<[u32; 6]>) -> usize {
        let (record, v) = (self.m.take(128), self.m.take(0x28));
        // SAFETY: the room there is for one.
        unsafe { super::super::targets::write(record as u64, depth, object, words.as_ref()) };
        put(v + 8, texture);
        put(v + 0x20, record);
        v
    }
    fn bytes_object(&mut self, address: u64, count: u32, stride: u16) -> usize {
        let api = api::buffer(address, 65536);
        let o = self.m.take(0x40);
        // (Its bytes begin 16 behind the resource's.)
        put(o + 0x10, 0x40u16);
        put(o + 0x14, 16u32);
        put(o + 8, count);
        put(o + 0xc, stride);
        put(o + 0x20, api);
        put(o + 0x38, address + 16);
        o
    }
    /// One end of a copy: its object (or bytes of the processor's), the two words behind it, its box and subresource.
    fn end(&mut self, kind: i32, object: usize, words: [u64; 2], area: [u32; 6], part: u32) -> usize {
        let e = self.m.take(0x40);
        put(e, kind);
        put(e + 8, object);
        put(e + 0x10, words);
        put(e + 0x20, area);
        put(e + 0x38, part);
        e
    }
    fn copy(&mut self, to: usize, from: usize) {
        // SAFETY: ends as the engine describes them; the context's thread.
        unsafe { self.rec.copy(to, from) };
    }
    fn memory(&mut self, address: u64, count: usize) -> Vec<u32> {
        self.rec.end();
        let (buffer, at) = self.r.space.place(address).expect("memory");
        self.gpu.read_buffer(buffer, at, 4 * count as u64).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }
}

/// Clears, copies of every kind and queries.
#[test]
fn clears_copies_and_queries_do_what_the_engine_asks() {
    let sources = [("vs_6_0", PLACES.to_owned()), ("ps_6_6", format!("{FINDS}{COLOURS}")), ("cs_6_0", READS_PICTURE.to_owned())];
    let code: Vec<_> = sources.iter().map_while(|(profile, source)| compiled(profile, source)).collect();
    let Ok([places, colours, picture]) = <[Vec<u8>; 3]>::try_from(code) else { return };
    let a = u32::from(TABLE_A);
    let programs = [
        (0x51, 1, 0, Data { words: vec![[0, u32::from(CONSTANTS), FROM_CONSTANTS, 1]], ..Data::of(VERTEX) }.written(), places),
        (0x52, 2, 0, Data { words: vec![[0, a, TABLE, 0]], roots: [vec![], vec![252, 253], vec![]], ..Data::of(PIXEL) }.written(), colours),
        (0x54, 3, 0, Data { srvs: vec![[0, a, 0, 2]], roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::of(COMPUTE) }.written(), picture),
    ];
    // (Tested against the depth, which has a stencil here.)
    let mut tested = drawing(19, 0x52, false);
    tested.parts.iter_mut().filter(|p| p.0 == 16).for_each(|p| p.1 = words(&[20]));
    let objects = [tested, Object { programs: vec![(5, 0x54)], parts: vec![] }];
    let Some(mut d) = Desk::new("copies", &programs, &objects) else { return };
    const FAR: u64 = 0x7_0000_0000;
    d.r.space.hold(FAR, 6 << 20).expect("memory");

    let (colour, colour_api, colour_shape) = d.texture(28, TARGET, 1, false, 0);
    let (depth, depth_api, _) = d.texture(20, DEPTH, 1, false, 0);
    let (other, other_api, other_shape) = d.texture(28, 0, 2, false, 0x9_0000_0000);
    let (rows, ..) = d.texture(28, 0, 2, true, FAR + 65536);
    // The values the engine keeps for clears: the third of its tracker.
    let tracker = d.m.take(0x200);
    put(tracker + 0x80, 2u16);
    put(tracker + 0x84 + 0xc0, [0.2f32, 0.4, 0.6, 1.0]);
    let of_depth = d.m.take(0x200);
    put(of_depth + 0x84, 0.5f32);
    put(of_depth + 0x88, 7u8);
    let trackers = d.m.of([tracker, of_depth]);
    put(d.r.engine.trackers, trackers);
    put(depth + 0x12, 2u16);
    let (onto, deep) = (d.onto(colour, colour_api, false, None), d.onto(depth, depth_api, true, None));
    // (A view through which both planes are only tested.)
    let kept = d.onto(depth, depth_api, true, Some([20, 3, 3, 0, 0, 0]));
    d.set(at::TARGETS, [onto, 0]);
    d.set(at::TARGET_COUNT, 2u32);
    d.set(at::DEPTH, deep);
    // SAFETY: the context's thread, as all below.
    unsafe { d.rec.clear(3, true, true) };
    assert_eq!(d.count(|c| &c.clears), 1);
    // Through that one nothing is cleared: neither the depth nor the stencil the draws below are tested against.
    put(of_depth + 0x84, 1f32);
    put(of_depth + 0x88, 1u8);
    d.set(at::DEPTH, kept);
    d.raise(engine::TARGETS);
    // SAFETY: as above.
    unsafe { d.rec.clear(0, true, true) };
    assert_eq!((d.count(|c| &c.clears), d.count(|c| &c.kept)), (2, 1));
    d.set(at::DEPTH, deep);
    d.raise(engine::TARGETS);

    // The answers of the draws in front of and behind that depth, by a query object of the engine's: its answers' buffer, its heap, its
    // count and kind (how many pixels), its places with three of them in use.
    let q = d.m.take(0x70);
    let answers = api::buffer(FAR, 65536);
    let used = d.m.take(0x38);
    put(used + 0x30, 3u32);
    put(q + 8, 16u32);
    put(q + 0x40, used);
    put(q + 0x58, 0x77usize);
    put(q + 0x60, answers);
    let made = d.m.take(0x40);
    put(made + 0x1d, 0x80u8);
    put(made + 0x38, 1usize);
    let of_draws = d.layout(1, &[], &[], &[(1, 0)]);
    let layout = d.m.take(0x90);
    put(layout + 0x30, of_draws);
    put(layout + 0x50, [TABLE_A, 0xff, 0xff, 0xff]);
    put(layout + 0x56, [CONSTANTS, 2]);
    d.set(at::LAYOUT, layout);
    d.set(at::PIPELINE, made);
    d.set(at::TOPOLOGY, engine::RECTANGLES);
    d.set(at::VIEWPORT, [0f32, 0.0, 8.0, 8.0, 0.0, 1.0]);
    d.set(at::TARGET_COUNT, 1u32);
    d.write(HIGH, &[-1f32, 1.0, -1.0, -1.0, 1.0, 1.0].map(f32::to_bits));
    let corners = d.m.take(0x40);
    put(corners + 0x38, HIGH);
    put(corners + 8, 48u32);
    put(corners + 0xc, 1u16);
    d.set(at::VERTEX, [corners, corners]);
    d.set(at::VERTEX_COUNT, 2u32);
    d.set(at::VERTEX_PLACE, [8u64, 0]);
    d.arena_words(0x40, &[0]);
    d.constants(1, ARENA + 0x40, 16);
    // SAFETY: as above.
    unsafe {
        for (i, z, rows) in [(0, 0.6f32, 8), (1, 0.4, 8), (2, 0.7, 3)] {
            d.set(Pipe::Graphics.values().1, [0u32, z.to_bits()]);
            d.set(at::SCISSOR, [0i32, 0, 8, rows]);
            d.rec.begin_query(q, i);
            d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 });
            d.rec.end_query(q, i);
            assert_eq!(get::<u32>(d.ctx + at::SEGMENT_ROOM), i + 100);
        }
        d.rec.resolve_queries(q);
    }
    assert_eq!(d.memory(FAR, 6), [24, 0, 0, 0, 64, 0], "{}", d.r.line());

    // Rows of the processor's into the target, all of it and a part.
    let first: Vec<u32> = (0..64).map(|i| 0xff00_0000 | i).collect();
    let from = d.end(1, first.as_ptr() as usize, [0, 32], [0; 6], 0);
    let to = d.end(0, colour, [0; 2], [0, 0, 0, 8, 8, 1], 0);
    d.copy(to, from);
    let patch = [0xff00_0001u32, 0xff00_0002, 0xff00_0003, 0xff00_0004];
    let (to, from) = (d.end(0, colour, [0; 2], [6, 2, 0, 8, 4, 1], 0), d.end(1, patch.as_ptr() as usize, [0, 8], [0; 6], 0));
    d.copy(to, from);
    let mut want = first.clone();
    (want[22], want[23], want[30], want[31]) = (patch[0], patch[1], patch[2], patch[3]);

    // One level of it into a texture of the files' kind (ours from then on), and a part of that beside.
    let (to, from) = (d.end(0, other, [0; 2], [0; 6], 0), d.end(0, colour, [0; 2], [0; 6], 0));
    d.copy(to, from);
    let (to, from) = (d.end(0, other, [0; 2], [1, 5, 0, 0, 0, 0], 0), d.end(0, colour, [0; 2], [4, 1, 0, 8, 3, 1], 0));
    d.copy(to, from);
    let mut there = want.clone();
    (0..2).for_each(|y| (0..4).for_each(|x| there[(5 + y) * 8 + 1 + x] = want[(1 + y) * 8 + 4 + x]));
    // Its second level from rows, then all of its levels into rows.
    let small: Vec<u32> = (0..16).map(|i| 0xff77_0000 | i).collect();
    let (to, from) = (d.end(0, other, [0; 2], [0, 0, 0, 4, 4, 1], 1), d.end(1, small.as_ptr() as usize, [0, 16], [0; 6], 0));
    d.copy(to, from);
    let (to, from) = (d.end(0, rows, [0; 2], [0; 6], u32::MAX), d.end(0, other, [0; 2], [0; 6], u32::MAX));
    d.copy(to, from);
    let said = d.memory(FAR + 65536, 2048);
    let read = |from: usize, side: usize| -> Vec<u32> { (0..side).flat_map(|y| said[from + 64 * y..from + 64 * y + side].to_vec()).collect() };
    assert_eq!(read(0, 8), there);
    assert_eq!(read(1024, 4), small);
    // From rows into the target; a program reads it there and in the other one.
    let (to, from) = (d.end(0, colour, [0; 2], [0; 6], 0), d.end(0, rows, [0; 2], [0; 6], 0));
    d.copy(to, from);
    d.r.views.own(40, colour_api, &colour_shape, None, false);
    d.r.views.own(41, other_api, &other_shape, None, false);
    let of_dispatches = d.layout(1, &[(6, 0)], &[], &[]);
    let p = d.m.take(0x130);
    put(p + 0xe8, of_dispatches);
    put(p + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
    put(p + 0x112, [ROOT_UAV, 1]);
    put(p + 0x120, 2usize);
    d.set(at::PROGRAM, p);
    d.set(Pipe::Compute.values().3, RESULTS);
    for slot in [40, 41] {
        d.bind(0, 6, d.record(slot));
        d.raise(engine::table_bits(0));
        // SAFETY: as above.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        assert_eq!(d.results(64), there, "slot {slot}");
    }
    // Between two textures alike, whole.
    let (twin, twin_api, twin_shape) = d.texture(28, TARGET, 1, false, 0);
    let (to, from) = (d.end(0, twin, [0; 2], [0; 6], u32::MAX), d.end(0, colour, [0; 2], [0; 6], u32::MAX));
    d.copy(to, from);
    d.r.views.own(42, twin_api, &twin_shape, None, false);
    d.bind(0, 6, d.record(42));
    d.raise(engine::table_bits(0));
    // SAFETY: as above.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    assert_eq!(d.results(64), there);

    // Bytes: of the processor's, few and many; between buffers, as many as said and as many as both have; one item of the engine's.
    let many: Vec<u32> = (0..5u32 << 18).map(|i| i.wrapping_mul(0x9e37_79b9)).collect();
    let (one, two) = (d.bytes_object(FAR + (1 << 17), 1 << 20, 4), d.bytes_object(HIGH + 0x1000, 8, 4));
    let (to, from) = (d.end(0, one, [0; 2], [0; 6], 0), d.end(1, many.as_ptr() as usize, [many.len() as u64 * 4, 0], [0; 6], 0));
    d.copy(to, from);
    let (to, from) = (d.end(0, one, [4, 0], [0; 6], 0), d.end(1, patch.as_ptr() as usize, [16, 0], [0; 6], 0));
    d.copy(to, from);
    let mut there = many.clone();
    there[1..5].copy_from_slice(&patch);
    assert!(d.memory(FAR + (1 << 17) + 16, many.len()) == there, "many bytes");
    for (words, bytes, count) in [([8u64, 0u64], [16u64, u64::MAX], 6), ([0, 0], [400, 8], 2)] {
        let (to, from) = (d.end(0, two, words, [0; 6], 0), d.end(0, one, bytes, [0; 6], 0));
        d.copy(to, from);
        let (to, from) = (HIGH + 0x1010 + words[0], (bytes[0] / 4) as usize);
        assert_eq!(d.memory(to, count), there[from..from + count]);
    }
    let item = d.m.take(0x58);
    put(item + 0x24, 12u32);
    put(item + 0x30, one);
    put(item + 0x50, RESULTS + 0x100);
    // SAFETY: as above.
    unsafe { d.rec.copy_item(item) };
    assert_eq!(d.memory(RESULTS + 0x100, 3), there[..3]);
    (0..=8).for_each(|_| d.r.frame());
    assert_eq!(d.count(|c| &c.copies), 13, "{}", d.r.line());
    d.rec.segment();
    d.quiet();
}

#[test]
fn readbacks_that_share_memory_keep_the_order_of_split_lists() {
    let Some(mut d) = Desk::new("readback-order", &[], &[]) else { return };
    let place = d.m.take(4096) as u64;
    let [a, b] = [(); 2].map(|()| {
        let (texture, _, mut desc) = d.texture(28, TARGET, 1, false, place);
        desc[11] = 0x100;
        let object = api::plain(desc, place);
        put(texture + 0x20, object);
        let tex = d.r.textures.of(object, &desc).unwrap();
        assert!(tex.in_place.is_some());
        (d.end(0, texture, [0; 2], [0, 0, 0, 8, 8, 1], 0), tex.id)
    });
    let pixels = [0u32; 64];
    let from = d.end(1, pixels.as_ptr() as usize, [0, 32], [0; 6], 0);
    for (first, last) in [(a, b), (b, a)] {
        d.copy(first.0, from);
        d.rec.split();
        d.copy(last.0, from);
        d.rec.end();
        assert_eq!(d.r.textures.written().iter().map(|t| t.id).collect::<Vec<_>>(), [first.1, last.1]);
    }
    d.quiet();
}

#[test]
fn a_readback_survives_failure_to_open_its_list() {
    let Some(mut d) = Desk::new("readback-retry", &[], &[]) else { return };
    let (_, _, mut desc) = d.texture(28, TARGET, 1, false, 0);
    desc[11] = 0x100;
    let object = api::plain(desc, d.m.take(4096) as u64);
    let tex = d.r.textures.of(object, &desc).unwrap();
    assert!(tex.in_place.is_some());
    d.rec.tracker.wrote(&tex);
    d.ran.lock().unwrap().refuse_next = true;
    // SAFETY: the context's thread. No recording can take place.
    unsafe { d.rec.rows_in_place() };
    assert_eq!(d.r.textures.written().iter().map(|t| t.id).collect::<Vec<_>>(), [tex.id]);
}

#[test]
fn a_copy_into_a_texture_at_home_waits_for_its_readers() {
    let Some(mut d) = Desk::new("copy-after-read", &[], &[]) else { return };
    let (texture, object, desc) = d.texture(28, TARGET, 1, false, 0);
    d.r.textures.of(object, &desc).unwrap();
    let pixels = [0u32; 64];
    let from = d.end(1, pixels.as_ptr() as usize, [0, 32], [0; 6], 0);
    let to = d.end(0, texture, [0; 2], [0, 0, 0, 8, 8, 1], 0);
    // SAFETY: the context's thread. Consume any initial wait as for the draw that reads the texture.
    unsafe { assert!(d.rec.begin()) };
    d.rec.tracker.emit_said(&d.rec.list());
    let before = d.rec.tracker.counts.emitted;
    d.rec.inbox.put([Said::Texture {
        sync: [0x10, 0x200], access: [0x80, 0x400], layouts: [6, 8], object, sub: [u32::MAX, 0, 0, 0, 0, 0],
    }]);
    d.copy(to, from);
    assert_eq!(d.rec.tracker.counts.emitted, before + 1, "the copy must wait even without a change of layout");
    d.rec.end();
    d.quiet();
}

#[test]
fn texture_changes_between_split_lists_reach_the_next_command() {
    let Some(mut d) = Desk::new("split", &[], &[]) else { return };
    let (_, a, _) = d.texture(28, UNORDERED, 1, false, 0);
    let (_, b, _) = d.texture(28, UNORDERED, 1, false, 0);
    // SAFETY: the context's thread. As in hooks::before, drain the barriers after the split, before the next begin.
    unsafe {
        assert!(d.rec.begin());
        d.rec.first_use(a, [0xffff; 3], true);
        d.rec.copy_bytes(RESULTS, HIGH, 4).unwrap();
        d.rec.split();
        d.rec.inbox.put([
            Said::Texture { sync: [0x80; 2], access: [0x10, 0x80], layouts: [3, 6], object: a, sub: [u32::MAX, 0, 0, 0, 0, 0] },
            Said::First { object: b, range: [0xffff; 3], written: true },
        ]);
        d.rec.barriers();
        assert!(d.rec.begin());
        d.rec.copy_bytes(RESULTS, HIGH, 4).unwrap();
    }
    assert_eq!(d.rec.tracker.counts.textures, if lean() { 2 } else { 1 }, "a goes home if carried, b to written");
    d.rec.end();
    d.quiet();
}

/// Frames of a loading screen go by while another thread fills a list: what that may read stays until the card is through with it.
#[test]
fn what_is_given_back_waits_for_lists_that_are_older() {
    let Some(d) = Desk::new("older", &[], &[]) else { return };
    const FAR: u64 = 0x7_0000_0000;
    const BYTES: u64 = 1 << 16;
    let r = &d.r;
    r.space.hold(FAR, BYTES).expect("memory");
    let open = r.lists.open(false).expect("a list");
    r.space.let_go(FAR, BYTES);
    let before = r.ends.all();
    (0..40).for_each(|_| r.frame());
    assert!(r.space.backed(FAR, BYTES), "memory went while there was a list that may read it");
    assert_eq!(r.ends.all(), before + 40);
    r.lists.waste(open);
    (0..8).for_each(|_| r.frame());
    assert!(!r.space.backed(FAR, BYTES), "it never goes");
    d.quiet();
}

/// The engine copies into a texture that came with a file: what it does not copy into stays. One it only copies out of stays the file's.
#[test]
fn a_texture_of_the_files_keeps_what_is_not_copied_over() {
    use super::super::handles::Loaded;
    let Some(mut d) = Desk::new("taken", &[], &[]) else { return };
    let files = d.r.views.files.clone();
    let port = files.clone();
    const FAR: u64 = 0x7_0000_0000;
    d.r.space.hold(FAR, 1 << 20).expect("memory");
    // (Row by row, as the title's own memory has it: 64 texels of four bytes and what fills a row of 256.)
    let shape = [3, 0, 0, 0, 8, 0, 8, 1 | 1 << 16, 28, 1, 0, 1, 0, 0u32];
    let texels: Vec<u32> = (0..64 * 8).map(|i| if i % 64 < 8 { 0xff00_0000 | i } else { 0 }).collect();
    let handle = port.hand_out_loaded(&Loaded { desc: shape, memory: texels.as_ptr() as usize, size: 4 * texels.len() as u64, row_prefix_len: 64 });
    files.settle();
    // (The engine's object at that name does not say how it lies in memory.)
    let (object, api, _) = d.texture(28, 0, 1, false, handle);
    let mut desc = [0u32; 16];
    (desc[0], desc[1], desc[2], desc[5], desc[10], desc[11]) = (28, 4, 0x1688, 1, handle as u32, (handle >> 32) as u32);
    d.r.views.describe(60, &Says::Placed { unordered: false, resource: shape, desc });
    let before = d.r.views.shown(60).expect("the file's");

    let (rows, ..) = d.texture(28, 0, 1, true, FAR);
    let into_rows = |d: &mut Desk| {
        let (to, from) = (d.end(0, rows, [0; 2], [0; 6], 0), d.end(0, object, [0; 2], [0; 6], 0));
        d.copy(to, from);
        let said = d.memory(FAR, 512);
        (0..8).flat_map(|y| said[64 * y..64 * y + 8].to_vec()).collect::<Vec<u32>>()
    };
    let mut want: Vec<u32> = (0..8).flat_map(|y| texels[64 * y..64 * y + 8].to_vec()).collect();
    assert_eq!(into_rows(&mut d), want);
    assert!(d.r.textures.get(api).is_none() && d.r.views.shown(60) == Some(before));

    let patch = [1u32, 2, 3, 4];
    let (to, from) = (d.end(0, object, [0; 2], [2, 3, 0, 4, 5, 1], 0), d.end(1, patch.as_ptr() as usize, [0, 8], [0; 6], 0));
    d.copy(to, from);
    (want[26], want[27], want[34], want[35]) = (1, 2, 3, 4);
    assert_eq!(into_rows(&mut d), want);
    // (Views of the handle find it by that from now on.)
    assert_eq!((d.r.textures.get(api).is_some(), d.r.textures.copied_at(handle)), (true, Some(api)));
    d.rec.segment();
    d.quiet();
}

/// What the card writes into a texture that the title lays out in plain rows is in the title's memory when the list has run, where its processor
/// reads it; so is a level of any texture for an item of the engine's.
#[test]
fn the_titles_processor_finds_what_the_card_wrote() {
    use windows::Win32::System::Memory::*;
    let Some(mut d) = Desk::new("in place", &[], &[]) else { return };
    // SAFETY: memory of our own, given back below.
    let own = unsafe { VirtualAlloc(None, 4 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
    assert_ne!(own, 0);
    // Eight rows of eight texels, so many bytes apart.
    let rows = |at: u64, pitch: u64| -> Vec<u32> {
        // SAFETY: inside that memory.
        (0..64).map(|i| unsafe { ((at + i / 8 * pitch + i % 8 * 4) as *const u32).read_volatile() }).collect()
    };
    let place = own + (1 << 20);
    let (plain, _, mut shape) = d.texture(28, TARGET, 1, false, place);
    shape[11] = 0x100;
    let api = api::plain(shape, place);
    put(plain + 0x20, api);
    let (other, ..) = d.texture(28, TARGET, 2, false, 0x9_0000_0000);
    let copied = |d: &Desk| d.r.textures.counts.rows.load(Relaxed);
    // The frame's end, on the context's thread.
    let frame = |d: &mut Desk| {
        // SAFETY: as above.
        unsafe { d.rec.rows_in_place() };
        d.rec.end();
    };
    // A buffer of the card's lay there and is gone, but its memory is not yet.
    assert_eq!(d.r.space.hold(place, 64), Ok(false), "nothing was shown there before");
    d.r.space.let_go(place, 64);
    // Cleared.
    let tracker = d.m.take(0x200);
    put(tracker + 0x84, [0f32, 1.0, 0.0, 1.0]);
    let trackers = d.m.of([tracker]);
    put(d.r.engine.trackers, trackers);
    let onto = d.onto(plain, api, false, None);
    d.set(at::TARGETS, [onto, 0]);
    d.set(at::TARGET_COUNT, 1u32);
    // SAFETY: the context's thread, as all below.
    unsafe { d.rec.clear(1, false, false) };
    d.rec.end();
    assert_eq!(copied(&d), 0, "it goes there at the frame's end");
    let ran = d.ran.lock().unwrap().tokens.len();
    frame(&mut d);
    assert_eq!(copied(&d), 0, "the card has memory of its own there");
    assert_eq!(d.ran.lock().unwrap().tokens.len(), ran, "a deferred readback alone must not submit an empty list");
    // (Nobody writes the texture again: it goes there as soon as it can.)
    for _ in 0..8 {
        d.r.space.frame();
        frame(&mut d);
    }
    assert_eq!((rows(place, 256), copied(&d)), (vec![0xff00_ff00; 64], 1), "{}", d.r.line());
    // Copied into.
    let first: Vec<u32> = (0..64).map(|i| 0xff00_0000 | i).collect();
    let (to, from) = (d.end(0, plain, [0; 2], [0, 0, 0, 8, 8, 1], 0), d.end(1, first.as_ptr() as usize, [0, 32], [0; 6], 0));
    // (Twice in two lists: once is enough for both.)
    d.copy(to, from);
    d.rec.end();
    d.copy(to, from);
    frame(&mut d);
    assert_eq!((rows(place, 256), copied(&d)), (first.clone(), 2));
    // Only read: nothing is carried.
    let (to, from) = (d.end(0, other, [0; 2], [0; 6], 0), d.end(0, plain, [0; 2], [0; 6], 0));
    d.copy(to, from);
    frame(&mut d);
    assert_eq!(copied(&d), 2);
    // An item over a texture in tiles: its second level, four by four, in rows of 512 bytes. (What it had before stays the title's.)
    let small: Vec<u32> = (0..16).map(|i| 0xff77_0000 | i).collect();
    let (to, from) = (d.end(0, other, [0; 2], [0, 0, 0, 4, 4, 1], 1), d.end(1, small.as_ptr() as usize, [0, 16], [0; 6], 0));
    d.copy(to, from);
    let (item, block) = (d.m.take(0x60), own + (2 << 20) + 16);
    put(item + 0x18, block.next_multiple_of(512));
    put(item + 0x24, 2048u32);
    put(item + 0x30, other);
    put(item + 0x40, [1u32, 0]);
    put(item + 0x50, block);
    put(item + 0x58, 512u32);
    // SAFETY: as above.
    unsafe { d.rec.copy_item(item) };
    d.rec.end();
    let read = rows(block.next_multiple_of(512), 512);
    assert_eq!((0..4).flat_map(|y| read[8 * y..8 * y + 4].to_vec()).collect::<Vec<_>>(), small);
    assert_eq!(copied(&d), 3);
    // One nothing was drawn into so far leaves what is there.
    let (never, ..) = d.texture(28, TARGET, 1, false, 0x9_1000_0000);
    put(item + 0x30, never);
    put(item + 0x40, [0u32, 0]);
    // SAFETY: as above.
    unsafe { d.rec.copy_item(item) };
    d.rec.end();
    assert_eq!((rows(block.next_multiple_of(512), 512), copied(&d)), (read, 3));
    // A buffer of the card's in the same 64 KiB as those rows lies in the title's memory, for as long as the engine has the texture.
    let beside = place + (12 << 10);
    assert_eq!(d.r.space.hold(beside, 64), Ok(false));
    d.r.space.let_go(beside, 64);
    d.r.textures.let_go(api, place);
    assert_eq!(d.r.space.hold(beside, 64), Ok(true));
    d.rec.segment();
    d.quiet();
    drop(d);
    // SAFETY: our own allocation, which nothing uses any more.
    unsafe { VirtualFree(own as *mut _, 0, MEM_RELEASE) }.expect("freed");
}

/// What the card writes into plain rows goes to the title's memory only if somebody can have its address: a texture nobody asked for is left out
/// after its first copies, and the frame's end has nothing to do for it. Who asks then finds it behind the next frame's end, on whatever queue it was written.
#[test]
fn rows_whose_address_nobody_has_stay_with_the_card() {
    use super::super::resources::{Hears, Of, Way, make, nobody_has};
    use windows::Win32::System::Memory::*;
    /// (As many as `textures.rs` makes for one that nobody asks for.)
    const UNASKED: u32 = 64;
    let Some(mut d) = Desk::new("unasked", &[], &[]) else { return };
    // SAFETY: memory of our own, given back below.
    let own = unsafe { VirtualAlloc(None, 4 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
    assert_ne!(own, 0);
    let hears: Arc<dyn Hears> = d.r.views.clone();
    // A texture at `place` in memory that the engine took itself; its first texel as the processor finds it.
    let new = |d: &mut Desk, place: u64| {
        let (texture, _, mut desc) = d.texture(28, UNORDERED, 1, false, place);
        desc[11] = 0x100;
        let object = make(Of { desc, heap: [1, 0, 0, 1, 1], flags: 0, address: place, _memory: None }, Some(&hears));
        nobody_has(object);
        put(texture + 0x20, object);
        (texture, object)
    };
    // SAFETY: inside that memory.
    let found = |place: u64| unsafe { (place as *const u32).read_volatile() };
    let ask = |object: usize| -> u64 {
        // SAFETY: an object of ours; its method for the address.
        unsafe {
            let address: extern "system" fn(usize) -> u64 = std::mem::transmute(get::<usize>(get::<usize>(object) + 0x58));
            address(object)
        }
    };
    let release = |object: usize| {
        // SAFETY: as above; nobody else has it.
        unsafe {
            let release: extern "system" fn(usize) -> u32 = std::mem::transmute(get::<usize>(get::<usize>(object) + 0x10));
            assert_eq!(release(object), 0);
        }
    };
    // One list that writes `n` everywhere, on the graphics queue or as one for the compute queue is closed.
    let write = |d: &mut Desk, texture: usize, n: u32, compute: bool| {
        let texels = [n; 64];
        let (to, from) = (d.end(0, texture, [0; 2], [0, 0, 0, 8, 8, 1], 0), d.end(1, texels.as_ptr() as usize, [0, 32], [0; 6], 0));
        d.copy(to, from);
        d.rec.compute_queue = compute;
        d.rec.end();
        d.rec.compute_queue = false;
    };
    // The frame's end; whether a list was needed for it.
    let frame = |d: &mut Desk| {
        let before = d.ran.lock().unwrap().tokens.len();
        // SAFETY: the context's thread.
        unsafe { d.rec.rows_in_place() };
        d.rec.end();
        d.r.space.frame();
        d.ran.lock().unwrap().tokens.len() != before
    };
    let counts = |d: &Desk| [&d.r.textures.counts.rows, &d.r.textures.counts.rows_left, &d.r.textures.counts.left_bytes].map(|n| n.load(Relaxed) as u32);

    for (i, compute) in [false, true].into_iter().enumerate() {
        let place = own + ((1 + i as u64) << 16);
        let (texture, object) = new(&mut d, place);
        let [rows, left, bytes] = counts(&d);
        let went = d.r.shelf.went.load(Relaxed);
        // (What lies between two rows is not the texture's.)
        let between = [place + 64, place + 3 * 256 - 4];
        between.iter().for_each(|&at| put(at as usize, 0x5a5a_5a5au32));
        // (Whoever looks soon finds it, though he did not ask.)
        for n in 1..=UNASKED {
            write(&mut d, texture, n, compute);
            assert_eq!((frame(&mut d), found(place)), (!compute, n));
        }
        assert_eq!(counts(&d), [rows + UNASKED, left, bytes]);
        assert_eq!(between.map(found), [0x5a5a_5a5a; 2]);
        let behind_a_word = if compute { u64::from(UNASKED) } else { 0 };
        assert_eq!((d.r.shelf.went.load(Relaxed) - went, d.r.shelf.used()), (behind_a_word, 0));
        for n in 1..=3 {
            write(&mut d, texture, 100 + n, compute);
            assert!(!frame(&mut d), "nothing to copy, and a list for it");
            assert_eq!((found(place), counts(&d)), (UNASKED, [rows + UNASKED, left + n, bytes + n * (7 * 256 + 256)]));
        }
        // Now somebody asks. Nobody writes it again.
        assert_eq!(ask(object), place);
        assert_eq!(found(place), UNASKED);
        if compute {
            // (What the other queue wrote is looked for one frame later.)
            assert!(!frame(&mut d));
        }
        assert!(frame(&mut d));
        assert_eq!((found(place), counts(&d)[0]), (103, rows + UNASKED + 1));
        assert_eq!((ask(object), frame(&mut d), frame(&mut d)), (place, false, false), "once is enough");
        // From now on as any other.
        write(&mut d, texture, 200, compute);
        assert_eq!((frame(&mut d), found(place)), (!compute, 200));
        assert_eq!(counts(&d)[..2], [rows + UNASKED + 2, left + 3]);
        release(object);
    }

    // Asked for while a list of the compute queue is about to write it again: that one brings it, and nothing older comes behind.
    let place = own + (3 << 16);
    let (texture, object) = new(&mut d, place);
    for n in 0..=UNASKED {
        write(&mut d, texture, n, true);
        d.r.space.frame();
    }
    assert_eq!(found(place), UNASKED - 1);
    ask(object);
    write(&mut d, texture, 300, true);
    let rows = counts(&d)[0];
    assert_eq!((found(place), frame(&mut d), frame(&mut d), frame(&mut d), counts(&d)[0]), (300, false, false, false, rows));
    release(object);

    // Written twice in a frame, on the compute queues: what the first list wrote may still be on its way behind that one's word. The second takes
    // its own there itself, and later it goes there once more, should the other have come last after all.
    let place = own + (5 << 16);
    let (texture, object) = new(&mut d, place);
    let went = |d: &Desk| [&d.r.shelf.went, &d.r.shelf.twice].map(|n| n.load(Relaxed));
    let [behind, twice] = went(&d);
    write(&mut d, texture, 1, true);
    assert_eq!((found(place), went(&d)), (1, [behind + 1, twice]));
    write(&mut d, texture, 2, true);
    assert_eq!((found(place), went(&d)), (2, [behind + 1, twice + 1]));
    put(place as usize, 1u32);
    assert_eq!(([(); 3].map(|()| frame(&mut d)), found(place)), ([false, true, false], 2));
    // (From then on it always goes with its list, and nothing has to be put right.)
    for n in 3..6 {
        write(&mut d, texture, n, true);
        write(&mut d, texture, 10 * n, true);
        assert_eq!((found(place), went(&d), frame(&mut d)), (10 * n, [behind + 1, twice + 1], false));
    }
    release(object);

    // RC1 e44208d6. Exercise both queue orders and emulate an early graphics readback.
    for (i, first_compute) in [false, true].into_iter().enumerate() {
        let place = own + ((7 + i as u64) << 16);
        let (texture, object) = new(&mut d, place);
        for n in 0..=UNASKED {
            write(&mut d, texture, n, false);
            frame(&mut d);
        }
        assert_eq!(found(place), UNASKED - 1);
        write(&mut d, texture, 500, first_compute);
        write(&mut d, texture, 501, !first_compute);
        ask(object);
        assert!(frame(&mut d));
        put(place as usize, 500u32);
        assert!(frame(&mut d));
        assert_eq!(found(place), 501);
        assert!(!frame(&mut d));
        release(object);
    }
    println!("v31 compute readbacks verified both orders");

    // Asked for before anything was drawn into it: the texture made later knows.
    let place = own + (4 << 16);
    let (texture, object) = new(&mut d, place);
    ask(object);
    for n in 0..=UNASKED {
        write(&mut d, texture, n, false);
        frame(&mut d);
    }
    assert_eq!((found(place), Name::of(object).asked().unwrap().0), (UNASKED, Way::Address));
    release(object);

    // Given up between the question and the copy: its memory may be somebody else's.
    for compute in [false, true] {
        let place = own + (if compute { 6 } else { 5 } << 16);
        let (texture, object) = new(&mut d, place);
        for n in 0..=UNASKED {
            write(&mut d, texture, n, compute);
            frame(&mut d);
        }
        ask(object);
        release(object);
        assert_eq!((frame(&mut d), frame(&mut d), frame(&mut d), found(place)), (false, false, false, UNASKED - 1));
    }
    println!("{}", d.r.textures.line());
    d.rec.segment();
    d.quiet();
    drop((d, hears));
    // SAFETY: our own allocation, which nothing uses any more.
    unsafe { VirtualFree(own as *mut _, 0, MEM_RELEASE) }.expect("freed");
}

#[path = "device_tests.rs"]
mod device;

#[path = "hooks_tests.rs"]
mod hooks;

#[path = "sheet_tests.rs"]
mod sheet;

#[path = "structures_tests.rs"]
mod structures;

#[path = "estimate_tests.rs"]
mod estimate;

#[path = "prove_tests.rs"]
mod prove;

#[path = "keep_draws_tests.rs"]
mod keep_draws;

/// The cases of Tequila's own test (`crates/larp-gpu/src/draw.rs`).
#[test]
fn constants_are_copied_longer_where_a_program_reads_past_them() {
    assert_eq!([padded(256, 260), padded(16, 16), padded(16, 256), padded(32, 0x1_0000)], [512, 0, 256, 0x1_0000]);
    assert_eq!([padded(260, 260), padded(32, 0x1_0010), padded(0, 100), padded(300, 0)], [0; 4]);
}

/// Only the sums of the exposure wait for the dispatch that empties their histogram, neither that one nor the ones around them.
#[test]
fn the_sums_of_the_exposure_wait_for_their_empty_histogram() {
    assert!(sums_exposure(Some(0x214c_ae4f_6e1e_f745)));
    for other in [None, Some(0), Some(0xd511_f57a_b09c_0a90), Some(0x5e43_6c09_d90e_d218)] {
        assert!(!sums_exposure(other));
    }
    let said = Wait::of(Wait::SUMS.sync, Wait::SUMS.access);
    assert_eq!(said, Some(Wait::SUMS), "Direct3D takes it as it is");
}

#[test]
fn v46_hf4_depth_binding_requires_stable_slots_and_a_live_depth_view() {
    let a = ColourBinding { count: 0, handles: [0; 8], depth: Some(31) };
    assert!(a.depth_repeats(Some(a), true));
    assert!(!a.depth_repeats(Some(a), false));
    assert!(!a.depth_repeats(None, true));
    assert!(!a.depth_repeats(Some(ColourBinding { depth: Some(32), ..a }), true));
    let empty = ColourBinding { depth: None, ..a };
    assert!(!empty.depth_repeats(Some(empty), true));
    let colour = ColourBinding { count: 1, ..a };
    assert!(!colour.depth_repeats(Some(colour), true));
}

#[test]
fn v46_hf4_om_keeps_clear_and_six_target_transitions_on_the_device() {
    let Some(mut d) = Desk::new("hf4-om", &[], &[]) else { return };
    let (depth, obj, _) = d.texture(40, DEPTH, 1, false, 0);
    let deep = d.onto(depth, obj, true, None);
    let tested = d.onto(depth, obj, true, Some([40, 3, 1, 0, 0, 0]));
    let tracker = d.m.take(0x200);
    put(tracker + 0x84, 0.5f32);
    let trackers = d.m.of([tracker]);
    put(d.r.engine.trackers, trackers);
    let colours: [usize; 6] = std::array::from_fn(|_| {
        let (tex, obj, _) = d.texture(28, TARGET, 1, false, 0);
        d.onto(tex, obj, false, None)
    });
    let enabled = d.rec.colour_reuse && d.rec.hf4_om;
    d.set(at::DEPTH, deep);
    d.set(at::TARGET_COUNT, 0u32);
    // SAFETY: this test owns the context, descriptors and list. Simulate
    // target dirty flags even when the descriptor contents have not changed.
    unsafe {
        d.rec.clear(0, true, false);
        d.rec.targets_of = None;
        d.rec.clear(0, true, false);
        assert_eq!(d.count(|c| &c.clears), 2);
        assert_eq!(d.rec.tally.hf4_depth_saved, u64::from(enabled));
        let list = d.rec.list();
        d.set(at::DEPTH, tested);
        d.rec.bind_targets(&list).unwrap();
        d.rec.tracker.emit_said(&list);
        assert_eq!(d.rec.tally.hf4_depth_saved, u64::from(enabled));
        d.set(at::TARGETS, colours);
        d.set(at::TARGET_COUNT, 6u32);
        d.rec.bind_targets(&list).unwrap();
        d.rec.tracker.emit_said(&list);
        let b = &d.rec.bound[0];
        d.rec.tracker.state(&b.tex, b.range, false, true);
        d.rec.tracker.emit_said(&list);
        assert!(!d.rec.tracker.settled_on(&d.rec.bound));
        let before = d.rec.tracker.counts.textures;
        d.rec.targets_of = None;
        d.rec.bind_targets(&list).unwrap();
        d.rec.tracker.emit_said(&list);
        assert!(d.rec.tracker.settled_on(&d.rec.bound));
        assert_eq!(d.rec.tracker.counts.textures, before + 1);
        assert_eq!(d.rec.tally.hf4_rebind_saved, u64::from(enabled));
        assert_eq!(d.rec.tally.hf4_six_saved, u64::from(enabled));
        d.rec.end();
        assert!(d.rec.begin());
        assert!(d.rec.fixed.colour.is_none());
        assert!(d.rec.targets_of.is_none());
        d.rec.end();
    }
    println!("HF4 OM enabled={enabled} depth_saved={} six_saved={} clears=2", d.count(|c| &c.hf4_depth_saved), d.count(|c| &c.hf4_six_saved));
    d.quiet();
}

#[test]
fn hf5_direct_bits_match_reference_across_draw_dispatch_and_callback() {
    let Some(mut d) = Desk::new("hf5-direct-bits", &[], &[]) else { return };
    extern "system" fn refresh(ctx: usize, _: u64, _: usize) {
        put(ctx + at::PENDING, engine::SHARED | 0x8000_0000u64);
    }
    // Both paths start with identical synthetic, exclusively owned contexts.
    unsafe {
        assert!(d.rec.begin());
        let mut outcomes = Vec::new();
        for enabled in [false, true] {
            d.rec.hf5_record = enabled;
            let mut rows = Vec::new();
            for callback in [0usize, refresh as *const () as usize] {
                put(d.ctx + at::CALLBACK, callback);
                for pipe in [Pipe::Graphics, Pipe::Compute, Pipe::Async] {
                    for pending in [0u64, 1, engine::SHARED, engine::DRAW_MASK, engine::DISPATCH_MASK, u64::MAX] {
                        for held in [0u64, 3, engine::CALL_BACK] {
                            put(d.ctx + at::PENDING, pending);
                            put(d.ctx + at::DRAW_BITS, held);
                            put(d.ctx + at::DISPATCH_BITS, held | 8);
                            let result = d.rec.raised(pipe);
                            rows.push((result, get::<u64>(d.ctx + at::PENDING),
                                get::<u64>(d.ctx + at::DRAW_BITS), get::<u64>(d.ctx + at::DISPATCH_BITS)));
                        }
                    }
                }
            }
            outcomes.push(rows);
        }
        assert_eq!(outcomes[0], outcomes[1]);
        assert!(d.rec.tally.hf5_bits_fast > 0);
        println!("HF5 direct contexts verified={} fast={}", outcomes[0].len(), d.rec.tally.hf5_bits_fast);
        put(d.ctx + at::CALLBACK, 0usize);
        d.rec.end();
    }
    d.quiet();
}

#[test]
fn hf5_exact_alias_requires_valid_bound_immutable_srv_and_same_generation() {
    use super::super::plan::TableView;
    let Some(mut d) = Desk::new("hf5-exact", &[], &[]) else { return };
    persistent(&d);
    let mut roots = Roots::default();
    roots.tables[0] = (d.layout(3, &[], &[], &[]), TABLE_A);
    let make = |entries: &[u32]| Run {
        param: 0,
        count: entries.len() as u32,
        views: entries.iter().enumerate().map(|(i, &entry)| (i as u32, TableView {
            shift_index: i as u8, slot: TABLE_A, entry, shape: 11,
        })).collect(),
    };
    let pair = make(&[0, 1]);
    let triple = make(&[0, 1, 2]);
    // SAFETY: persistent table of the test device. Target keys are compared only.
    unsafe {
        assert!(d.rec.begin());
        d.rec.targets_of = Some(([1; 9], 6));
        let t = &mut d.rec.tables[0][0];
        t.run = NONE;
        t.stamp = 1;
        t.cells = [7, 21, 8].map(|slot| Cell { slot, ..EMPTY }).to_vec();
        let original = d.rec.run(0, &roots, &pair, &[], false);
        let larger = d.rec.run(0, &roots, &triple, &[], false).0;
        assert_ne!(original.0, larger);
        let enabled = d.rec.hf5_record && d.rec.slice_reuse && d.rec.refine_slices && d.rec.open.as_ref().unwrap().touch.is_none();
        let current = d.r.views.card(larger).ptr;
        d.rec.sets[0].update(0, current);
        d.rec.tables[0][0].stamp += 1;
        let selected = d.rec.run(0, &roots, &pair, &[], false);
        assert_eq!(selected, (if enabled { larger } else { original.0 }, original.1));
        assert_eq!(d.rec.sets[0].update(0, d.r.views.card(selected.0).ptr), !enabled);
        for check in 0..5 {
            d.rec.tables[0][0].stamp += 1;
            d.rec.sets[0].update(0, current);
            let old = d.rec.went;
            if check == 0 { d.rec.sets[0].anew(0); }
            if check == 1 { d.rec.went = old.wrapping_add(1); }
            if check == 2 { d.rec.targets_of = None; }
            if check == 4 { d.rec.draw_slices.clear(); }
            assert_eq!(d.rec.run(0, &roots, &pair, &[], check == 3), original);
            d.rec.went = old;
            d.rec.targets_of = Some(([1; 9], 6));
        }
        assert_eq!(d.rec.tally.hf5_exact_saved, u64::from(enabled));
        println!("HF5 alias enabled={enabled} saved={}", d.rec.tally.hf5_exact_saved);
        d.rec.targets_of = None;
        d.rec.end();
    }
    d.quiet();
}

#[test]
fn v29_graphics_srv_slices_keep_raw_shifts_in_the_device_ring() {
    use super::super::plan::TableView;
    let Some(mut d) = Desk::new("v29-srv-slices", &[], &[]) else { return };
    persistent(&d);
    let mut roots = Roots::default();
    roots.tables[0] = (d.layout(3, &[], &[], &[]), TABLE_A);
    let make = |entries: &[u32]| Run {
        param: 0,
        count: entries.len() as u32,
        views: entries.iter().enumerate().map(|(i, &entry)| (i as u32, TableView {
            shift_index: i as u8, slot: TABLE_A, entry, shape: 11,
        })).collect(),
    };
    let runs = [make(&[0, 1, 2]), make(&[0, 1]), make(&[1, 2]), make(&[0, 2]), make(&[2, 0])];
    // SAFETY: this test owns the context and every persistent raw view.
    // The target keys are used only for the shape check, never dereferenced.
    unsafe { assert!(d.rec.begin()) };
    d.rec.targets_of = Some(([1; 9], 6));
    let t = &mut d.rec.tables[0][0];
    t.run = NONE;
    t.stamp = 1;
    t.cells = [7, 21, 8].map(|slot| Cell { slot, ..EMPTY }).to_vec();
    let shifts = [7, 21, 8].map(|slot| d.r.views.shift(slot));
    let enabled = d.rec.slice_reuse && d.rec.open.as_ref().unwrap().touch.is_none();
    let mut results = Vec::new();
    for run in &runs {
        // SAFETY: all requested entries refer to the table above.
        results.push(unsafe { d.rec.run(0, &roots, run, &[], false) });
    }
    assert_eq!(results[1].1, shifts[0] | shifts[1] << 2);
    assert_eq!(results[2].1, shifts[1] | shifts[2] << 2);
    assert_eq!(results[3].1, shifts[0] | shifts[2] << 2);
    let first = results[0].0;
    assert_eq!(results[1].0 == first, enabled);
    assert_eq!(results[2].0 == first + 1, enabled);
    // The pair 7,8 is already contiguous in the source heap. Reversing
    // it forces a real miss that must occupy its own two ring slots.
    assert_eq!(results[3].0, 7);
    assert_eq!(d.rec.tally.runs_in_place, 1);
    assert_eq!(results[4].1, shifts[2] | shifts[0] << 2);
    assert_eq!(results[4].0, first + if enabled { 3 } else { 7 });
    assert_eq!(d.rec.tally.draw_slice_hits, if enabled { 2 } else { 0 });
    assert_eq!(d.rec.tally.draw_slice_slots, if enabled { 4 } else { 0 });
    assert_eq!(d.rec.tally.runs, if enabled { 2 } else { 4 });
    println!("v29 device SRV slices enabled={enabled} copies={} slots_saved={}", d.rec.tally.runs, d.rec.tally.draw_slice_slots);
    d.rec.targets_of = None;
    d.rec.end();
    d.quiet();
}

#[test]
fn v23_wide_graphics_material_uploads_match_across_draws_and_dispatches() {
    // Same sequence for both caches. Every returned address must refer to
    // the same frame and full material, including the last word.
    fn replay(slots: usize) -> usize {
        let mut hints = [0; 16];
        let mut cache = vec![WideUpload::default(); slots];
        let mut uploaded = Vec::new();
        for frame in 1..=4 {
            for _ in 0..6 {
                for n in 0..160u32 {
                    let mut words = [42; 48];
                    words[47] = n;
                    match UploadHints::find(&mut hints, &cache, frame, &words) {
                        Ok(offset) => assert_eq!(uploaded[offset as usize], (frame, words)),
                        Err(index) => {
                            cache[index].remember(frame, uploaded.len() as u64, &words);
                            uploaded.push((frame, words));
                        }
                    }
                }
            }
        }
        uploaded.len()
    }
    assert_eq!(wide_capacity(true), WIDE_BUCKETS);
    let old = replay(WIDE_BUCKETS);
    let new = replay(GRAPHICS_WIDE_BUCKETS);
    println!("v23 synthetic 3840 material tables: old_writes={old} new_writes={new}");
    assert!(new >= 4 * 160 && new < old);
}

#[test]
fn short_and_wide_hints_remain_independent_for_aliasing_lengths() {
    let mut hints = UploadHints::default();
    let mut short = vec![Upload::default(); UPLOAD_BUCKETS];
    let mut wide = vec![WideUpload::default(); WIDE_BUCKETS];
    let a = [17; 6];
    let b = [23; 22];
    let i = UploadHints::find(&mut hints.tables, &short, 1, &a).unwrap_err();
    short[i].remember(1, 16, &a);
    let j = UploadHints::find(&mut hints.wide, &wide, 1, &b).unwrap_err();
    wide[j].remember(1, 48, &b);
    assert_eq!((hints.tables[6], hints.wide[6]), (i as u8, j as u8));
    assert_eq!(UploadHints::find(&mut hints.tables, &short, 1, &a), Ok(16));
    assert_eq!(UploadHints::find(&mut hints.wide, &wide, 1, &b), Ok(48));
    assert!(UploadHints::find(&mut hints.wide, &wide, 2, &b).is_err());
}

#[test]
fn upload_hints_match_full_lookup_under_eviction_and_length_aliases() {
    fn replay<const N: usize>(size: usize) {
        let mut hints = [0; 16];
        let mut cache = vec![SavedWords::<N>::default(); size];
        for frame in 0..3 {
            for i in 0..3400usize {
                let len = 1 + (i / 3 * 17) % N;
                let mut words = [42; N];
                words[len / 2] = ((i / 3) % 97) as u32;
                let words = &words[..len];
                let reference = SavedWords::lookup(&cache, frame, words);
                let found = UploadHints::find(&mut hints, &cache, frame, words);
                assert_eq!(found, reference);
                if let Err(index) = found {
                    cache[index].remember(frame, (i as u64 + 1) * 256, words);
                }
            }
        }
    }
    replay::<SHORT_TABLE>(UPLOAD_BUCKETS);
    replay::<WIDE_TABLE>(WIDE_BUCKETS);
    replay::<WIDE_TABLE>(GRAPHICS_WIDE_BUCKETS);
    replay::<64>(2);
}

#[test]
fn table_uploads_require_all_words_and_the_same_frame_even_on_collision() {
    let mut entry = Upload::default();
    for len in 1..=SHORT_TABLE {
        let mut words = vec![0; len];
        entry.remember(3, 0x100, &words);
        assert!(entry.matches(3, &words));
        assert!(!entry.matches(4, &words));
        assert!(!entry.matches(3, &words[1..]));
        for i in 0..len {
            words[i] = 0x8000_0000;
            assert!(!entry.matches(3, &words));
            words[i] = 0;
        }
    }
    let mut seen = [None; UPLOAD_BUCKETS];
    for n in 0..=UPLOAD_BUCKETS as u32 {
        let key = [1, n, 3];
        let b = Upload::bucket(&key);
        if let Some(old) = seen[b].replace(key) {
            entry.remember(7, 0x200, &old);
            assert!(!entry.matches(7, &key));
            entry.remember(7, 0x300, &key);
            assert!(!entry.matches(7, &old));
            assert!(entry.matches(7, &key));
            return;
        }
    }
    unreachable!("more keys than buckets");
}

#[test]
fn v39_repeated_wide_upload_requires_same_frame_length_and_all_words() {
    let a = [23; WIDE_TABLE];
    let mut b = a;
    b[WIDE_TABLE - 1] = 45;
    let mut old = WideUpload::default();
    let mut extra = vec![WideUpload::default(); V39_EXTRA];
    old.remember(12, 144, &a);
    assert_eq!(displaced(&mut [], 0, &old, 12, &b), None);
    assert_eq!(displaced(&mut extra, 5, &old, 12, &b), None);
    old.remember(12, 288, &b);
    assert_eq!(displaced(&mut extra, 5, &old, 12, &a), Some(144));
    assert_eq!(displaced(&mut extra, 5, &old, 12, &a[..WIDE_TABLE - 1]), None);
    assert_eq!(displaced(&mut extra, 5 + V39_EXTRA, &old, 12, &a), None);
    assert_eq!(displaced(&mut extra, 5, &old, 13, &b), None);
    old.remember(13, 432, &a);
    assert_eq!(displaced(&mut extra, 5, &old, 13, &b), None);
    assert!(extra_tables(true).is_empty());
}

#[test]
fn wide_material_tables_compare_every_word_before_reusing_an_offset() {
    // One bucket forces all lengths, changed words and frames to collide.
    let mut cache = [WideUpload::default()];
    for len in SHORT_TABLE + 1..=WIDE_TABLE {
        let mut words = vec![42; len];
        assert_eq!(WideUpload::lookup(&cache, 3, &words), Err(0));
        cache[0].remember(3, 0x300, &words);
        assert_eq!(WideUpload::lookup(&cache, 3, &words), Ok(0x300));
        assert_eq!(WideUpload::lookup(&cache, 4, &words), Err(0));
        for i in 0..len {
            words[i] ^= 1;
            assert_eq!(WideUpload::lookup(&cache, 3, &words), Err(0));
            words[i] ^= 1;
        }
    }
}

#[test]
fn spilled_constants_require_matching_frame_size_and_all_64_words() {
    let mut spill = Spill::default();
    let mut words = [7; 64];
    spill.remember(0, 0x100, &words);
    assert!(spill.matches(0, &words));
    assert!(!spill.matches(1, &words));
    assert!(!spill.matches(0, &words[..63]));
    for i in 0..64 {
        words[i] ^= 0x8000_0000;
        assert!(!spill.matches(0, &words));
        words[i] ^= 0x8000_0000;
    }
}

#[test]
fn root_updates_replay_every_changed_span() {
    let at = WordsAt::Constants { param: 1 };
    for count in [4usize, 16, 64] {
        let mut set = Set::default();
        let mut words = vec![0u32; count];
        let mut card = words.clone();
        assert_eq!(set.change(at, &words), 0..count);
        for first in 0..count {
            for last in first..count {
                words[first] ^= 0x8000_0000;
                words[last] ^= 1;
                let change = set.change(at, &words);
                assert_eq!(change, first..last + 1);
                card[change.clone()].copy_from_slice(&words[change]);
                assert_eq!(card, words);
                assert!(set.change(at, &words).is_empty());
            }
        }
    }
}

#[test]
fn spilled_words_are_reused_only_for_an_identical_bound_block() {
    let mut set = Set::default();
    let view = WordsAt::View { param: 0 };
    let inline = WordsAt::Constants { param: 1 };
    let mut words = [0; 64];
    assert_eq!(set.change(view, &words), 0..64);
    assert_eq!(set.change(inline, &words[..4]), 0..4);
    assert!(set.change(view, &words).is_empty());
    words[2] = PART;
    assert_eq!(set.change(view, &words), 0..64);
    assert_eq!(set.change(inline, &words[..4]), 2..3);
    assert_eq!(set.change(view, &words[..32]), 0..32);
    assert!(set.change(view, &words[..32]).is_empty());
    set.anew(17);
    assert_eq!(set.change(view, &words[..32]), 0..32);
    assert_eq!(set.change(inline, &words[..4]), 0..4);
    assert_eq!(Set::default().change(view, &words[..32]), 0..32);
}

#[test]
fn repeated_dispatch_reuses_a_spilled_block_without_overwriting_it() {
    let Some(code) = compiled(
        "cs_6_6",
        "
        cbuffer W : register(b0) { uint4 values[16]; };
        RWByteAddressBuffer o : register(u4, space1);
        [numthreads(1, 1, 1)] void main() { o.InterlockedAdd(0, values[15].w); }",
    ) else {
        return;
    };
    // The last of 64 words plus a UAV forces b0 into a constant buffer view.
    let data = Data {
        stage: COMPUTE,
        words: vec![[63, u32::from(CONSTANTS), FROM_CONSTANTS, 0]],
        roots: [vec![], vec![], vec![ROOT_UAV]],
        ..Data::default()
    };
    let hash = 0xc0df;
    let object = Object { programs: vec![(5, hash)], parts: vec![] };
    let Some(mut d) = Desk::new("spilled", &[(hash, 3, 0, data.written(), code)], &[object]) else { return };
    let program = d.m.take(0x130);
    put(program + 0x108, [0xffu8; 4]);
    put(program + 0x10e, [CONSTANTS, 1]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    d.set(Pipe::Compute.values().3, RESULTS);
    d.write(RESULTS, &[0]);
    d.set(Pipe::Compute.values().1, 7u32);
    // SAFETY: the test context owns the program and the output buffer throughout.
    unsafe {
        d.rec.dispatch([1; 3], None);
        let first = d.rec.piece;
        d.rec.tracker.memory();
        d.rec.dispatch([1; 3], None);
        assert_eq!(d.rec.piece, first);
        d.rec.tracker.memory();
        d.set(Pipe::Compute.values().1, 11u32);
        d.rec.dispatch([1; 3], None);
        assert_ne!(d.rec.piece, first);
        let second = d.rec.piece;
        d.rec.tracker.memory();
        d.set(Pipe::Compute.values().1, 7u32);
        d.rec.dispatch([1; 3], None);
        assert_eq!(d.rec.piece, second);
    }
    assert_eq!(d.results(1), [7 + 7 + 11 + 7]);
    assert_eq!(d.count(|c| &c.spills_reused), 1);
    d.quiet();
}

#[test]
fn rebuilding_a_table_with_the_same_words_reuses_its_upload() {
    let source = "
        cbuffer W : register(b0) { uint table_word; };
        RWByteAddressBuffer o : register(u4, space1);
        [numthreads(1, 1, 1)] void main() { o.InterlockedAdd(0, plain_raw(entry(table_word, 0), 0)); }";
    let Some(code) = compiled("cs_6_6", &format!("{FINDS}{source}")) else { return };
    let data = Data { words: vec![[0, u32::from(TABLE_A), TABLE, 0]], roots: [vec![], vec![252, 253], vec![ROOT_UAV]], ..Data::of(COMPUTE) };
    let hash = 0xc0e0;
    let object = Object { programs: vec![(5, hash)], parts: vec![] };
    let Some(mut d) = Desk::new("table-reuse", &[(hash, 3, 0, data.written(), code)], &[object]) else { return };
    let program = d.m.take(0x130);
    put(program + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    d.set(Pipe::Compute.values().3, RESULTS);
    d.write(RESULTS, &[0]);
    d.arena_words(0x100, &[7]);
    d.arena_words(0x200, &[11]);
    // Rebuild identical tables on both sides of each cache boundary, then
    // change the first entry. Oversized tables must still upload every time.
    let sizes = [1u16, SHORT_TABLE as u16, SHORT_TABLE as u16 + 1, WIDE_TABLE as u16, WIDE_TABLE as u16 + 1];
    let mut uploaded = 0u64;
    let mut reused = 0u64;
    for size in sizes {
        put(program + 0xe8, d.layout(size, &[], &[], &[(1, 0)]));
        for offset in [0x100, 0x100, 0x200] {
            d.constants(1, ARENA + offset, 16);
            d.raise(engine::table_bits(0));
            // SAFETY: the test context owns the program, arena and output throughout.
            unsafe { d.rec.dispatch([1; 3], None) };
            d.rec.tracker.memory();
        }
        if usize::from(size) <= WIDE_TABLE {
            uploaded += 2 * u64::from(size);
            reused += u64::from(size);
        } else {
            uploaded += 3 * u64::from(size);
        }
    }
    assert_eq!(d.results(1), [(7 + 7 + 11) * sizes.len() as u32]);
    d.rec.tell();
    assert_eq!(d.count(|c| &c.table_words), uploaded);
    assert_eq!(d.count(|c| &c.tables_reused), 4);
    assert_eq!(d.count(|c| &c.words_reused), reused);
    d.quiet();
}

#[test]
fn root_bindings_invalidate_on_signature_and_list_changes() {
    let mut set = Set::default();
    for signature in [1, 2, 1, 0, 0, 3] {
        set.anew(signature);
        assert_eq!(set.lengths, [0; 2]);
        assert!(!set.system);
        for i in 0..64 {
            assert!(set.update(i, u64::MAX));
            assert!(!set.update(i, u64::MAX));
            assert!(set.update(i, 0));
        }
        for i in (0..64).rev() {
            assert!(!set.update(i, 0));
        }
        set.system = true;
        set.lengths = [5, 6];
    }
}

#[test]
fn uploads_hold_two_collisions_and_never_reuse_an_old_frame() {
    fn check<const N: usize>(size: usize) {
        let mut cache = vec![SavedWords::<N>::default(); size];
        let colliding = (0..100_000u32).map(|k| [k; N]).filter(|w| SavedWords::<N>::bucket(w) % size == 0).take(3).collect::<Vec<_>>();
        assert_eq!(colliding.len(), 3);
        for i in 0..2 {
            let at = SavedWords::lookup(&cache, 7, &colliding[i]).unwrap_err();
            cache[at].remember(7, 0x100 * (1 + i as u64), &colliding[i]);
        }
        for i in 0..32 {
            assert_eq!(SavedWords::lookup(&cache, 7, &colliding[i % 2]), Ok(0x100 * (1 + i as u64 % 2)));
        }
        assert!(SavedWords::lookup(&cache, 7, &colliding[2]).is_err());
        for v in &colliding {
            assert!(SavedWords::lookup(&cache, 8, v).is_err());
        }
    }
    check::<SHORT_TABLE>(UPLOAD_BUCKETS);
    check::<64>(SPILL_BUCKETS);
    check::<WIDE_TABLE>(WIDE_BUCKETS);
}
