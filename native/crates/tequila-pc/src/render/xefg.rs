//! Intel's frame generation (XeSS FG, `libxess_fg.dll` and `libxell.dll` beside the upscaler's library): one picture between two of the engine's on
//! any card with shader model 6.4, up to three on Intel's own.
//!
//! It is a swap chain. Intel's stands in for the window's own ([`super::screen`]), makes the pictures at each present and shows them at even steps by
//! itself, so none of [`super::generate::Pace`] is at work with it. It takes the frame's depth and movements, which are kept as for DLSS
//! ([`super::generate::copied`]), and what the window shows without the interface; the interface it finds by comparing that with the window's buffer.
//! Its latency library (XeLL) has to be at work beside it, and Reflex is not then: two that hold frames back would be in each other's way.
//!
//! From LarpSandwich Native's `render/xess.rs`, which comes from Tequila's `crates/larp-gpu/src/xefg.rs`, a port of MrEikka's jaxe (GPL-3.0). When
//! the latency library waits, and the time a frame took, are Tequila's.
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{DXGI_SWAP_CHAIN_DESC1, IDXGIFactory5, IDXGISwapChain3, IDXGISwapChain4};
use windows::core::{GUID, Interface};

use super::generate::{EyePlane, Inputs, View, single};

type Handle = *mut c_void;
type Say = unsafe extern "C" fn(*const c_char, u32, *mut c_void);

// As `xefg_swapchain.h`, `xefg_swapchain_d3d12.h` and `xell.h` of the XeSS SDK have them.
const DEPTH_INVERTED: u32 = 1;
const PICTURE: u32 = 0;
const DEPTH: u32 = 1;
const MOTION: u32 = 2;
const UNTIL_NEXT_PRESENT: u32 = 0;
const ONLY_NOW: u32 = 1;

// Intel XeSS-FG resource validity. Only the private, HUD-free SDR target
// belongs exclusively to this chain. Engine depth/motion have separate writers.
fn validity(what: u32, retained: bool) -> u32 {
    if retained && what == PICTURE { UNTIL_NEXT_PRESENT } else { ONLY_NOW }
}

fn retain_picture(allowed: bool, paired: bool, many: u32, size: [u32; 2], render: [u32; 2], uq: bool) -> bool {
    // Only the output-sized HUD-free texture is private to this swap chain.
    // Motion and depth stay at render resolution with immediate copies.
    let verified = matches!((size, render),
        ([1920, 1080], [1920, 1080]) | ([2560, 1440], [1968, 1104]))
        || (uq && more_verified_sizes(size, render) && preset_retention())
        || (uq && size == [1920, 1080] && render == [1472, 832])
        || (uq && size == [1920, 1080] && render == [1360, 768] && quality_plus_retention());
    allowed && paired && many == 1 && verified
}

// Same private SDR output and Present lifetime across these tested presets.
// The motion/depth buffers and the HUD keep their original lifetimes.
fn more_verified_sizes(size: [u32; 2], render: [u32; 2]) -> bool {
    match size {
        [1920, 1080] => matches!(render, [1280, 720] | [1120, 624] | [960, 544] | [640, 368]),
        [2560, 1440] => matches!(render, [2560, 1440] | [1712, 960] | [1488, 832] | [1280, 720] | [848, 480]),
        _ => false,
    }
}

fn preset_retention() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| super::dlss_inputs::says("CUBA_V39_XESS"))
}

// Quality+ uses the same exclusive 1080p output as Ultra Quality. Keep
// depth and motion immediate, and preserve the existing failure latch.
fn quality_plus_retention() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| super::dlss_inputs::says("CUBA_V36_XESS"))
}

static RETAIN_FAILED: AtomicBool = AtomicBool::new(false);
const INTERFACE_IS_THE_DIFFERENCE: u32 = 4;
const WARNINGS: u32 = 2;
const TICK_BEGINS: u32 = 0;
const TICK_ENDS: u32 = 1;
const LISTS_BEGIN: u32 = 2;
const LISTS_END: u32 = 3;
const PRESENT_BEGINS: u32 = 4;
const PRESENT_ENDS: u32 = 5;

#[repr(C)]
struct Start {
    chain: *mut c_void,
    flags: u32,
    most: u32,
    nodes: [u32; 2],
    buffers: *mut c_void,
    buffers_at: u64,
    textures: *mut c_void,
    textures_at: u64,
    pipelines: *mut c_void,
    interface: u32,
}

#[repr(C)]
struct Tagged {
    what: u32,
    valid: u32,
    base: [u32; 2],
    size: [u32; 2],
    resource: *mut c_void,
    state: i32,
}

#[repr(C)]
struct Constants {
    view: [[f32; 4]; 4],
    projection: [[f32; 4]; 4],
    jitter: [f32; 2],
    motion_scale: [f32; 2],
    reset: u32,
    took: f32,
}

#[repr(C)]
#[derive(Default)]
struct Presented {
    pictures: u32,
    result: i32,
    on: u32,
}

#[repr(C)]
#[derive(Default)]
struct Limits {
    descriptors: u32,
    buffers: u64,
    textures: u64,
    constants: u64,
    most: u32,
}

#[repr(C)]
struct Sleep {
    least: u32,
    on: u32,
}

const _: () = assert!(size_of::<Start>() == 72 && size_of::<Tagged>() == 40 && size_of::<Constants>() == 152 && size_of::<Limits>() == 40);

struct Api {
    version: String,
    create: unsafe extern "C" fn(*mut c_void, *mut Handle) -> i32,
    says: unsafe extern "C" fn(Handle, u32, Say, *mut c_void) -> i32,
    latency: unsafe extern "C" fn(Handle, Handle) -> i32,
    start: unsafe extern "C" fn(Handle, HWND, *const DXGI_SWAP_CHAIN_DESC1, *const c_void, *mut c_void, *mut c_void, *const Start) -> i32,
    chain: unsafe extern "C" fn(Handle, *const GUID, *mut *mut c_void) -> i32,
    limits: unsafe extern "C" fn(Handle, *mut Limits) -> i32,
    many: unsafe extern "C" fn(Handle, u32) -> i32,
    enable: unsafe extern "C" fn(Handle, u32) -> i32,
    tag: unsafe extern "C" fn(Handle, *mut c_void, u32, *const Tagged) -> i32,
    constants: unsafe extern "C" fn(Handle, u32, *const Constants) -> i32,
    number: unsafe extern "C" fn(Handle, u32) -> i32,
    presented: unsafe extern "C" fn(Handle, *mut Presented) -> i32,
    destroy: unsafe extern "C" fn(Handle) -> i32,
    xell_create: unsafe extern "C" fn(*mut c_void, *mut Handle) -> i32,
    xell_mode: unsafe extern "C" fn(Handle, *const Sleep) -> i32,
    xell_sleep: unsafe extern "C" fn(Handle, u32) -> i32,
    xell_mark: unsafe extern "C" fn(Handle, u32, u32) -> i32,
    xell_destroy: unsafe extern "C" fn(Handle) -> i32,
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();
static FAILED: AtomicBool = AtomicBool::new(false);
/// How many pictures between two the card gets from it: one, until it says otherwise.
static MOST: AtomicU32 = AtomicU32::new(1);

fn api() -> Result<&'static Api, String> {
    let found = API.get_or_init(|| {
        let api = load();
        match &api {
            Ok(api) => tracing::info!("XeSS frame generation: version {} is here", api.version),
            Err(why) => tracing::info!("XeSS frame generation: not here: {why}"),
        }
        api
    });
    found.as_ref().map_err(Clone::clone)
}

/// How many pictures between two it can make here now; none: it is not here, or it failed.
pub(super) fn most() -> u32 {
    if FAILED.load(Relaxed) || api().is_err() { 0 } else { MOST.load(Relaxed) }
}

/// Why the player cannot have it; `None`: they can.
pub(super) fn why_not() -> Option<String> {
    if FAILED.load(Relaxed) {
        return Some("XeSS frame generation failed in this run; the log says how".into());
    }
    api().err()
}

pub(super) fn fails(why: &str) {
    if !FAILED.swap(true, Relaxed) {
        tracing::error!("XeSS frame generation: {why}; it is off for this run");
    }
}

/// (A warning is above nought.)
fn went(code: i32, what: &str) -> Result<(), String> {
    if code >= 0 { Ok(()) } else { Err(format!("{what} ({code})")) }
}

// Private R21, adapted from Ememas07/tequila ef01cace (GPL-3.0-or-later).
// The same opt-out controls the Intel-only refresh hint in screen.rs.
pub(super) fn check_present() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = super::dlss_inputs::says("TEQUILA_R20_XEFG");
        tracing::info!("Private R21: XeFG present validation and refresh hint = {on} (TEQUILA_R20_XEFG)");
        on
    })
}

// A paused or untagged frame can still see the previous status. Never
// count it or charge a second failure after frame() already disabled FG.
fn verified_pictures(on: bool, number: i32, presented: bool, code: i32, said: &Presented) -> Result<u32, String> {
    if !on {
        return Ok(0);
    }
    went(number, "it refuses the present ID")?;
    if !presented {
        return Err("the swap chain did not present the frame".into());
    }
    went(code, "XeFG present status query failed")?;
    went(said.result, "it generates nothing")?;
    Ok(said.pictures.saturating_sub(1))
}

const LATENCY: &str = "libxell.dll";
const GENERATION: &str = "libxess_fg.dll";

fn load() -> Result<Api, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
    // (A folder somebody names may have the upscaler's library alone.)
    let folder = super::xess::folders().find(|folder| [LATENCY, GENERATION].iter().all(|name| folder.join(name).is_file()));
    let folder = folder.ok_or_else(|| format!("{LATENCY} and {GENERATION} are not together in the folder xess beside the program, or in LARP_XESS_PATH"))?;
    let open = |name: &str| {
        let path = folder.join(name);
        let wide: Vec<u16> = path.to_string_lossy().encode_utf16().chain([0]).collect();
        // SAFETY: a path with its end.
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if module.is_null() { Err(format!("{name} does not load")) } else { Ok(module) }
    };
    let (xell, fg) = (open(LATENCY)?, open(GENERATION)?);
    let find = |module, name: &CStr| {
        // SAFETY: a loaded library and a name with its end.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }.map(|f| f as usize).ok_or_else(|| format!("it has no {}", name.to_string_lossy()))
    };
    macro_rules! f {
        ($module:expr, $name:literal) => {
            // SAFETY: the library's function, as its header declares it.
            unsafe { std::mem::transmute::<usize, _>(find($module, $name)?) }
        };
    }
    let version: unsafe extern "C" fn(*mut [u16; 4]) -> i32 = f!(fg, c"xefgSwapChainGetVersion");
    let mut said = [0u16; 4];
    // SAFETY: room for the answer.
    went(unsafe { version(&mut said) }, "it does not say its version")?;
    Ok(Api {
        version: format!("{}.{}.{}", said[0], said[1], said[2]),
        create: f!(fg, c"xefgSwapChainD3D12CreateContext"),
        says: f!(fg, c"xefgSwapChainSetLoggingCallback"),
        latency: f!(fg, c"xefgSwapChainSetLatencyReduction"),
        start: f!(fg, c"xefgSwapChainD3D12InitFromSwapChainDesc"),
        chain: f!(fg, c"xefgSwapChainD3D12GetSwapChainPtr"),
        limits: f!(fg, c"xefgSwapChainGetProperties"),
        many: f!(fg, c"xefgSwapChainSetNumInterpolatedFrames"),
        enable: f!(fg, c"xefgSwapChainSetEnabled"),
        tag: f!(fg, c"xefgSwapChainD3D12TagFrameResource"),
        constants: f!(fg, c"xefgSwapChainTagFrameConstants"),
        number: f!(fg, c"xefgSwapChainSetPresentId"),
        presented: f!(fg, c"xefgSwapChainGetLastPresentStatus"),
        destroy: f!(fg, c"xefgSwapChainDestroy"),
        xell_create: f!(xell, c"xellD3D12CreateContext"),
        xell_mode: f!(xell, c"xellSetSleepMode"),
        xell_sleep: f!(xell, c"xellSleep"),
        xell_mark: f!(xell, c"xellAddMarkerData"),
        xell_destroy: f!(xell, c"xellDestroyContext"),
    })
}

unsafe extern "C" fn says(text: *const c_char, _: u32, _: *mut c_void) {
    static SAID: AtomicU32 = AtomicU32::new(0);
    if !text.is_null() && SAID.fetch_add(1, Relaxed) < 40 {
        // SAFETY: a text with its end, for the call.
        tracing::warn!("XeSS frame generation says: {}", unsafe { CStr::from_ptr(text) }.to_string_lossy().trim());
    }
}

/// Its two contexts. They go when nobody has the swap chain or a buffer of it any more, and the card is through with every present.
struct Contexts {
    api: &'static Api,
    fg: Handle,
    xell: Handle,
}

impl Drop for Contexts {
    fn drop(&mut self) {
        // SAFETY: live contexts, or none; the generator goes before the latency library it knows of.
        unsafe {
            if !self.fg.is_null() {
                let code = (self.api.destroy)(self.fg);
                if code < 0 {
                    // (It still holds the other one, which has to stay then.)
                    return fails(&format!("its context does not go ({code})"));
                }
            }
            if !self.xell.is_null() {
                let code = (self.api.xell_destroy)(self.xell);
                if code < 0 {
                    fails(&format!("the latency library's context does not go ({code})"));
                }
            }
        }
    }
}

/// Do not interpolate a synthetic identity camera into a real one, or
/// vice versa. A run of identity matrices keeps the previous fallback.
fn reset_history(reset: bool, on: bool, previous: Option<EyePlane>, current: Option<&View>) -> bool {
    reset || !on || match (previous, current) {
        (Some(old), Some(next)) => old.behind(next),
        (None, None) => false,
        _ => true,
    }
}

/// What it is given of a frame.
pub(super) struct Frame<'a> {
    pub(super) depth: &'a ID3D12Resource,
    pub(super) motion: &'a ID3D12Resource,
    pub(super) render: [u32; 2],
    pub(super) motion_size: [u32; 2],
    pub(super) motion_scale: [f32; 2],
    pub(super) jitter: [f32; 2],
    /// From the world into the camera's view, and from there into the picture.
    pub(super) camera: [[[f32; 4]; 4]; 2],
    pub(super) reset: bool,
    view: Option<&'a View>,
}

/// Milliseconds a frame takes, smoothed: off Intel's cards its swap chain sets the steps by that. (From Tequila's `crates/larp-gpu/src/pacing.rs`,
/// GPL-3.0-or-later.)
#[derive(Default)]
struct Took {
    last: Option<Instant>,
    ms: f32,
}

impl Took {
    const STOP: Duration = Duration::from_millis(250);

    /// HF6: the proxy still presents during menus and after a failed tag. Start
    /// 2x timing from its first valid present, never from that intervening cadence.
    /// Detect a long gap before handing the SDK its constants for the first frame back.
    fn restart_2x(&mut self, now: Instant, continuing: bool) -> bool {
        if continuing && self.last.is_some_and(|last| now.saturating_duration_since(last) < Self::STOP) {
            return false;
        }
        *self = Self::default();
        true
    }

    /// A frame is presented. (After a stop it begins anew; 0: not known.)
    fn one(&mut self, now: Instant) -> f32 {
        /// One long frame counts as so much longer than usual at the most: the steps of the next ones are not to go by it.
        const SPREAD: f32 = 1.25;
        self.ms = match self.last.replace(now).map(|last| now.saturating_duration_since(last)) {
            Some(took) if took < Self::STOP => {
                let took = (took.as_secs_f32() * 1000.0).max(1.0);
                if self.ms == 0.0 { took } else { self.ms + (took.clamp(self.ms / SPREAD, self.ms * SPREAD) - self.ms) / 8.0 }
            }
            _ => 0.0,
        };
        self.ms
    }
}

/// So many failures in a row, and it is over for this run.
const ENOUGH: u32 = 30;

/// Its swap chain's other side.
pub(super) struct Proxy {
    contexts: Contexts,
    many: u32,
    /// The number of the frame that is presented next, and the last the latency library was given to wait for.
    frame: u32,
    slept: Option<u32>,
    on: bool,
    said: bool,
    failures: u32,
    retain: bool,
    retain_uq: bool,
    pending: bool,
    retained_frames: u64,
    restart_2x: bool,
    took: Took,
    previous: Option<EyePlane>,
    /// So many were generated.
    made: u64,
}

// SAFETY: used by one thread at a time, whoever has the screen.
unsafe impl Send for Proxy {}

impl Proxy {
    /// Its swap chain for a window that has none, and this.
    pub(super) fn new(device: &ID3D12Device, queue: &ID3D12CommandQueue, window: HWND, desc: &DXGI_SWAP_CHAIN_DESC1, factory: &IDXGIFactory5, many: u32) -> Result<(IDXGISwapChain3, Proxy), String> {
        let made = Self::making(device, queue, window, desc, factory, many);
        made.inspect_err(|why| fails(why))
    }

    fn making(device: &ID3D12Device, queue: &ID3D12CommandQueue, window: HWND, desc: &DXGI_SWAP_CHAIN_DESC1, factory: &IDXGIFactory5, many: u32) -> Result<(IDXGISwapChain3, Proxy), String> {
        let api = api()?;
        let mut contexts = Contexts { api, fg: null_mut(), xell: null_mut() };
        // SAFETY: live objects, and structures as the headers have them. It generates nothing without the latency library at work.
        unsafe {
            went((api.xell_create)(device.as_raw(), &mut contexts.xell), "the latency library does not take this card")?;
            went((api.xell_mode)(contexts.xell, &Sleep { least: 0, on: 1 }), "the latency library does not go on")?;
            went((api.create)(device.as_raw(), &mut contexts.fg), "it does not take this card")?;
            (api.says)(contexts.fg, WARNINGS, says, null_mut());
            went((api.latency)(contexts.fg, contexts.xell), "it does not take its latency library")?;
            let start = Start {
                chain: null_mut(),
                flags: DEPTH_INVERTED,
                // (As many as the card gets; a number above that is refused.)
                most: u32::MAX,
                nodes: [0; 2],
                buffers: null_mut(),
                buffers_at: 0,
                textures: null_mut(),
                textures_at: 0,
                pipelines: null_mut(),
                interface: INTERFACE_IS_THE_DIFFERENCE,
            };
            went((api.start)(contexts.fg, window, desc, null(), queue.as_raw(), factory.as_raw(), &start), "it does not make the window's buffers")?;
            let mut limits = Limits::default();
            went((api.limits)(contexts.fg, &mut limits), "it does not say what it can do")?;
            let most = limits.most.max(1);
            MOST.store(most, Relaxed);
            let many = many.clamp(1, most);
            went((api.many)(contexts.fg, many), "it does not make so many")?;
            // (Last: whoever has the chain has to be done with it before the contexts go.)
            let mut chain = null_mut();
            went((api.chain)(contexts.fg, &IDXGISwapChain4::IID, &mut chain), "it has no buffers for the window")?;
            if chain.is_null() {
                return Err("it has no buffers for the window".into());
            }
            let chain = IDXGISwapChain4::from_raw(chain).cast::<IDXGISwapChain3>().map_err(crate::d3d::err("its buffers for the window"))?;
            tracing::info!("XeSS frame generation: {} presents, {many} between two frames ({most} at the most on this card)", api.version);
            let retain_uq = !std::env::var("TEQUILA_R17_XESS").is_ok_and(|s| s.trim() == "0");
            let retain = !RETAIN_FAILED.load(Relaxed)
                && !std::env::var("TEQUILA_R10_XESS").is_ok_and(|s| s.trim() == "0");
            let restart_2x = super::dlss_inputs::says("CUBA_HF6_XESS");
            Ok((chain, Proxy { contexts, many, frame: 0, slept: None, on: false, said: false, failures: 0,
                retain, retain_uq, pending: false, retained_frames: 0, restart_2x, took: Took::default(), previous: None, made: 0 }))
        }
    }

    #[cfg(test)]
    pub(super) fn made(&self) -> u64 {
        self.made
    }

    fn enable(&mut self, on: bool) {
        if self.on != on {
            // SAFETY: a live context.
            unsafe { (self.contexts.api.enable)(self.contexts.fg, on.into()) };
            self.on = on;
        }
    }

    /// The latency library's wait, once for each frame, before anything else is said of it: right behind the present before it, so that what the
    /// engine sends from there on is late rather than old.
    fn sleep(&mut self) -> u64 {
        if self.slept.replace(self.frame) != Some(self.frame) {
            let start = Instant::now();
            // SAFETY: a live context.
            unsafe { (self.contexts.api.xell_sleep)(self.contexts.xell, self.frame) };
            let elapsed = start.elapsed();
            super::work::XELL.add(elapsed);
            self.mark(TICK_BEGINS);
            return elapsed.as_micros() as u64;
        }
        0
    }

    fn mark(&self, what: u32) {
        // SAFETY: a live context.
        unsafe { (self.contexts.api.xell_mark)(self.contexts.xell, self.frame, what) };
    }

    // A failed submission before Present must retire this chain before rewriting bare.
    pub(super) fn pending_picture(&self) -> bool {
        if self.pending {
            RETAIN_FAILED.store(true, Relaxed);
            tracing::warn!("Private R21: incomplete XeSS present, retiring its clean target");
        }
        self.pending
    }

    #[cfg(test)]
    pub(super) fn retained_frames(&self) -> u64 { self.retained_frames }

    /// Records what it needs of the frame that is presented next. Without `of` that one is shown as it is.
    ///
    /// # Safety
    /// An open list of the queue the window's buffers belong to, whose state is anybody's afterwards; the textures lie at home, and live until it has
    /// run. `shown` is what the window shows without the interface, like its buffers in size and format.
    /// With paired=true only this chain may write shown, and only after the matching Present.
    pub(super) unsafe fn frame(&mut self, list: &ID3D12GraphicsCommandList7, shown: &ID3D12Resource, size: [u32; 2], many: u32, of: Option<Frame>, paired: bool, sample: Option<&mut super::work::XessSample>) {
        self.sleep();
        [TICK_ENDS, LISTS_BEGIN].into_iter().for_each(|what| self.mark(what));
        let Some(mut of) = of else { return self.enable(false) };
        let many = many.clamp(1, MOST.load(Relaxed));
        // SAFETY: a live context.
        let changed = many != self.many && unsafe { (self.contexts.api.many)(self.contexts.fg, many) } >= 0;
        if changed {
            self.many = many;
        }
        if self.restart_2x && self.many == 1 {
            // Even an engine reset must run the timing check.
            of.reset |= self.took.restart_2x(Instant::now(), self.on && !changed);
        }
        let retain = retain_picture(self.retain && self.many == many, paired, many, size, of.render, self.retain_uq);
        let started = sample.as_ref().map(|_| Instant::now());
        // SAFETY: the caller's.
        let result = unsafe { self.tag(list, shown, size, &of, retain) };
        if let Some((s, start)) = sample.zip(started) { s.tag = start.elapsed(); }
        match result {
            Ok(()) => {
                self.previous = of.view.map(EyePlane::of);
                self.enable(true);
            }
            Err(why) => {
                if retain { self.fallback(); }
                self.trips(&why);
            }
        }
    }

    fn fallback(&mut self) {
        if self.retain {
            self.retain = false;
            RETAIN_FAILED.store(true, Relaxed);
            tracing::warn!("Private R21: XeSS reverting to immediate resource copies");
        }
    }

    fn trips(&mut self, why: &str) {
        if self.pending { self.fallback(); }
        self.enable(false);
        self.failures += 1;
        if self.failures == 1 {
            tracing::warn!("XeSS frame generation: {why}");
        }
        if self.failures >= ENOUGH {
            fails(&format!("{why}, {ENOUGH} times in a row"));
        }
    }

    /// # Safety
    /// As [`Self::frame`].
    unsafe fn tag(&mut self, list: &ID3D12GraphicsCommandList7, shown: &ID3D12Resource, size: [u32; 2], of: &Frame, retain: bool) -> Result<(), String> {
        let (api, fg, frame) = (self.contexts.api, self.contexts.fg, self.frame);
        let constants = Constants {
            view: of.camera[0],
            projection: of.camera[1],
            jitter: of.jitter,
            motion_scale: of.motion_scale,
            reset: reset_history(of.reset, self.on, self.previous, of.view).into(),
            took: self.took.ms,
        };
        // SAFETY: a live context, the caller's list, and textures that are at home.
        unsafe {
            for (what, texture, size) in [(DEPTH, of.depth, of.render), (MOTION, of.motion, of.motion_size), (PICTURE, shown, size)] {
                let one = Tagged { what, valid: validity(what, retain), base: [0; 2], size, resource: texture.as_raw(), state: D3D12_RESOURCE_STATE_COMMON.0 };
                went((api.tag)(fg, list.as_raw(), frame, &one), "it does not take a texture of the frame")?;
                if one.valid == UNTIL_NEXT_PRESENT {
                    self.pending = true;
                    self.retained_frames += 1;
                    if self.retained_frames == 1 {
                        tracing::info!("Private R21: XeSS clean image retained until Present, depth and motion copied, output={size:?} render={:?}", of.render);
                    }
                }
            }
            went((api.constants)(fg, frame, &constants), "it does not take the frame's figures")
        }
    }

    /// Around the present of that frame. `present` is the swap chain's own. With what came of it: how many pictures were generated for it.
    pub(super) fn presenting(
        &mut self, present: impl FnOnce() -> Result<(), String>,
        sample: Option<super::work::XessSample>, target: u64, completed: impl Fn() -> u64,
    ) -> (Result<(), String>, u32, u64, &'static str) {
        let mut sample = sample.filter(|_| self.on);
        let before = sample.as_ref().map(|_| Instant::now());
        self.mark(LISTS_END);
        // SAFETY: a live context.
        let number = unsafe { (self.contexts.api.number)(self.contexts.fg, self.frame) };
        self.mark(PRESENT_BEGINS);
        let window = sample.as_mut().zip(before).map(|(s, at)| {
            s.before = at.elapsed();
            s.start = completed();
            Instant::now()
        });
        let done = present();
        let after = sample.as_mut().zip(window).map(|(s, at)| {
            s.window = at.elapsed();
            s.end = completed();
            Instant::now()
        });
        self.mark(PRESENT_ENDS);
        let mut said = Presented::default();
        // SAFETY: a live context, and room for the answer.
        let code = unsafe { (self.contexts.api.presented)(self.contexts.fg, &mut said) };
        self.frame = self.frame.wrapping_add(1);
        self.took.one(Instant::now());
        let checked = check_present();
        let outcome = if checked {
            verified_pictures(self.on, number, done.is_ok(), code, &said)
        } else if self.on && said.result < 0 {
            Err(format!("it generates nothing ({})", said.result))
        } else {
            Ok(said.pictures.saturating_sub(1))
        };
        let generated = match outcome {
            Err(why) => {
                self.trips(&why);
                if checked { 0 } else { said.pictures.saturating_sub(1) }
            }
            Ok(count) => {
                if count > 0 {
                    self.failures = 0;
                    if !std::mem::replace(&mut self.said, true) {
                        tracing::info!("XeSS frame generation: it generates, {} pictures at a present", said.pictures);
                    }
                }
                count
            }
        };
        // Resource validity ends at a matching Present, independently of
        // whether its subsequent statistics query was successful.
        if self.pending && number >= 0 && done.is_ok() {
            self.pending = false;
        }
        let mut fence = "unobserved";
        if let Some((mut s, at)) = sample.zip(after) {
            s.after = at.elapsed();
            if done.is_ok() && number >= 0 && said.result >= 0 && generated > 0 {
                fence = s.record(target);
            }
        }
        // (The next frame's.)
        let xell_us = self.sleep();
        self.made += u64::from(generated);
        (done, generated, xell_us, fence)
    }
}

impl<'a> Frame<'a> {
    /// Of what was kept, if it is of the kind the swap chain is made for.
    pub(super) fn of(kept: &'a Inputs) -> Option<Frame<'a>> {
        const SAME: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let said = &kept.said;
        let fits = said.inverted && !said.vectors_jittered && said.vectors_size == said.render;
        static SAID: AtomicBool = AtomicBool::new(false);
        if !fits && !SAID.swap(true, Relaxed) {
            tracing::warn!("XeSS frame generation: the depth or the movements are of another kind than its swap chain was made for: such frames are shown as they are");
        }
        fits.then(|| Frame {
            depth: &kept.copies.depth,
            motion: &kept.copies.vectors,
            render: said.render,
            motion_size: said.vectors_size,
            motion_scale: said.vectors_scale,
            jitter: said.jitter,
            camera: kept.view.as_ref().map_or([SAME; 2], |v| [single(&v.from_world), single(&v.to_clip)]),
            reset: said.reset,
            view: kept.view.as_ref(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v20_xess_keeps_engine_resets_and_handles_camera_transitions() {
        let v = super::super::generate::tests::view_at(0.0);
        let old = Some(EyePlane::of(&v));
        let next = super::super::generate::tests::view_at(120.0);
        assert!(reset_history(true, true, old, Some(&next)));
        assert!(reset_history(false, false, old, Some(&next)));
        assert!(!reset_history(false, true, old, Some(&next)));
        assert!(reset_history(false, true, old, None));
        assert!(reset_history(false, true, None, Some(&next)));
        assert!(!reset_history(false, true, None, None));
        let mut cut = v;
        for i in [0, 2] {
            cut.to_world[i] = cut.to_world[i].map(|x| -x);
        }
        assert!(reset_history(false, true, old, Some(&cut)));
        assert!(!reset_history(false, true, Some(EyePlane::of(&cut)), Some(&cut)));
    }

    #[test]
    fn r10_only_the_private_clean_image_can_be_held_until_present() {
        let hd = [1920, 1080];
        let kinds = [PICTURE, MOTION, DEPTH, 99];
        assert_eq!(kinds.map(|kind| validity(kind, true)), [0, 1, 1, 1]);
        assert_eq!(kinds.map(|kind| validity(kind, false)), [1; 4]);
        assert!(retain_picture(true, true, 1, hd, hd, false));
        let (qhd, ultra) = ([2560, 1440], [1968, 1104]);
        assert!(retain_picture(true, true, 1, qhd, ultra, false));
        assert!(!retain_picture(false, true, 1, qhd, ultra, false));
        assert!(!retain_picture(true, false, 1, qhd, ultra, false));
        assert!(!retain_picture(true, true, 2, qhd, ultra, false));
        assert!(!retain_picture(true, true, 1, qhd, [1968, 1080], false));
        assert!(!retain_picture(true, true, 1, hd, ultra, false));
        for (enabled, pair, many, size, render) in [
            (false, true, 1, hd, hd), (true, false, 1, hd, hd), (true, true, 2, hd, hd),
            (true, true, 1, [2560, 1440], [2560, 1440]), (true, true, 1, hd, [1280, 720]),
        ] {
            assert!(!retain_picture(enabled, pair, many, size, render, false));
        }
    }

    #[test]
    fn v39_quality_1440_requires_the_exclusive_sdr_pair_and_single_intermediate() {
        let (output, quality) = ([2560, 1440], [1712, 960]);
        assert_eq!(retain_picture(true, true, 1, output, quality, true), preset_retention());
        assert!(!retain_picture(true, true, 1, output, quality, false));
        assert!(!retain_picture(false, true, 1, output, quality, true));
        assert!(!retain_picture(true, false, 1, output, quality, true));
        assert!(!retain_picture(true, true, 2, output, quality, true));
        assert!(!retain_picture(true, true, 1, output, [1712, 968], true));
        assert!(!retain_picture(true, true, 1, [1920, 1080], quality, true));
        assert_eq!([DEPTH, MOTION].map(|kind| validity(kind, true)), [ONLY_NOW; 2]);
    }

    #[test]
    fn v39_all_extra_preset_pairs_keep_guards_and_no_neighbouring_sizes() {
        for (size, render) in [
            ([1920, 1080], [1280, 720]),
            ([1920, 1080], [1120, 624]),
            ([1920, 1080], [960, 544]),
            ([1920, 1080], [640, 368]),
            ([2560, 1440], [2560, 1440]),
            ([2560, 1440], [1712, 960]),
            ([2560, 1440], [1488, 832]),
            ([2560, 1440], [1280, 720]),
            ([2560, 1440], [848, 480]),
        ] {
            assert!(more_verified_sizes(size, render));
            assert_eq!(retain_picture(true, true, 1, size, render, true), preset_retention());
            assert!(!retain_picture(false, true, 1, size, render, true));
            assert!(!retain_picture(true, false, 1, size, render, true));
            assert!(!retain_picture(true, true, 2, size, render, true));
            assert!(!retain_picture(true, true, 1, size, render, false));
            assert!(!retain_picture(true, true, 1, size, [render[0] + 8, render[1]], true));
        }
    }

    #[test]
    fn v36_quality_plus_only_retains_the_paired_sdr_picture() {
        let hd = [1920, 1080];
        let plus = [1360, 768];
        assert_eq!(retain_picture(true, true, 1, hd, plus, true), quality_plus_retention());
        assert!(!retain_picture(false, true, 1, hd, plus, true));
        assert!(!retain_picture(true, false, 1, hd, plus, true));
        assert!(!retain_picture(true, true, 2, hd, plus, true));
        assert!(!retain_picture(true, true, 1, hd, plus, false));
        assert_eq!(retain_picture(true, true, 1, hd, [1280, 720], true), preset_retention());
        assert!(!retain_picture(true, true, 1, hd, [1280, 736], true));
        assert_eq!(validity(DEPTH, true), ONLY_NOW);
        assert_eq!(validity(MOTION, true), ONLY_NOW);
    }

    #[test]
    fn r17_retain_only_exclusive_sdr_xess_2x_at_verified_1080p_uq() {
        let (hd, uq) = ([1920, 1080], [1472, 832]);
        assert!(retain_picture(true, true, 1, hd, uq, true));
        assert!(!retain_picture(true, true, 1, hd, uq, false));
        assert!(!retain_picture(false, true, 1, hd, uq, true));
        assert!(!retain_picture(true, false, 1, hd, uq, true));
        assert!(!retain_picture(true, true, 2, hd, uq, true));
        assert!(!retain_picture(true, true, 1, hd, [1472, 824], true));
        assert!(!retain_picture(true, true, 1, [2560, 1440], uq, true));
        assert!(retain_picture(true, true, 1, hd, hd, true));
        assert!(retain_picture(true, true, 1, [2560, 1440], [1968, 1104], true));
    }

    #[test]
    fn r20_xefg_accepts_warnings_and_rejects_stale_counts_on_each_error() {
        let mut said = Presented { pictures: 2, result: 0, on: 1 };
        assert_eq!(verified_pictures(true, 0, true, 0, &said), Ok(1));
        assert_eq!(verified_pictures(true, 1, true, 2, &said), Ok(1));
        assert!(verified_pictures(true, -1, true, 0, &said).is_err());
        assert!(verified_pictures(true, 0, false, 0, &said).is_err());
        assert!(verified_pictures(true, 0, true, -5, &said).is_err());
        assert_eq!(verified_pictures(false, 0, true, 0, &said), Ok(0));
        said.result = -19;
        assert!(verified_pictures(true, 0, true, 0, &said).is_err());
        assert_eq!(verified_pictures(false, -1, false, -5, &said), Ok(0));
        said.result = 1;
        for pictures in 0..=4 {
            said.pictures = pictures;
            assert_eq!(verified_pictures(true, 0, true, 0, &said), Ok(pictures.saturating_sub(1)));
        }
    }

    #[test]
    fn a_warning_is_no_failure() {
        assert!(went(2, "").is_ok() && went(0, "").is_ok() && went(-19, "x") == Err("x (-19)".into()));
    }

    #[test]
    fn hf6_xess_2x_discards_menu_timing_on_resume() {
        let (mut took, start) = (Took::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        // The proxy continues to present, even while FG has no inputs.
        took.one(start);
        took.one(at(5));
        assert!((took.ms - 5.0).abs() < 0.01);
        assert!(took.restart_2x(at(9), false));
        assert_eq!(took.ms, 0.0);
        assert_eq!(took.one(at(10)), 0.0);
        assert!(!took.restart_2x(at(25), true));
        assert!((took.one(at(26)) - 16.0).abs() < 0.01);
    }

    #[test]
    fn hf6_xess_2x_cuts_a_stop_before_tagging_and_keeps_short_hitches_smoothed() {
        let (mut took, start) = (Took::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        took.one(start);
        took.one(at(16));
        assert!(!took.restart_2x(at(63), true));
        assert!((took.one(at(64)) - 16.5).abs() < 0.01);
        assert!(!took.restart_2x(at(313), true));
        assert!(took.restart_2x(at(314), true));
        assert_eq!(took.ms, 0.0);
        assert_eq!(took.one(at(315)), 0.0);
        assert!(!took.restart_2x(at(326), true));
        assert!((took.one(at(327)) - 12.0).abs() < 0.01);
    }

    #[test]
    fn a_long_frame_does_not_jolt_what_frames_take_and_a_stop_begins_anew() {
        let (mut took, mut now) = (Took::default(), Instant::now());
        let mut after = |ms| {
            now += Duration::from_millis(ms);
            took.one(now)
        };
        assert_eq!(after(0), 0.0);
        assert!((after(16) - 16.0).abs() < 0.01 && (after(16) - 16.0).abs() < 0.01);
        // (It counts as a quarter longer than usual at the most.)
        assert!((after(48) - 16.5).abs() < 0.01);
        assert_eq!(after(3000), 0.0);
        assert!((after(10) - 10.0).abs() < 0.01);
    }
}
