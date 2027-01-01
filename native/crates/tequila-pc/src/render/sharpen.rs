//! The picture DLSS made, sharpened: with AMD's RCAS or CAS or NVIDIA's Image Scaling (NIS), small programs: Tequila's own
//! (`shaders/sharpen.hlsl`) and NVIDIA's (`nis.hlsl`). DLSS has no
//! sharpening any more. It writes into a texture of ours then, and the program from that into the engine's. From Darner (GPL-3.0-or-later).
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::*};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use super::passes::{Pass, plain, texture};
#[cfg(test)]
use super::passes::{Is, turn};
use super::textures::Tex;

/// How strong if nothing is said.
const USUAL: f32 = 0.2;
static STRENGTH: AtomicU32 = AtomicU32::new(USUAL.to_bits());
static KIND: AtomicU32 = AtomicU32::new(Kind::Rcas as u32);

/// By their numbers in the settings, and in [`PROGRAMS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Rcas,
    Cas,
    Nis,
}

impl Kind {
    fn now() -> Kind {
        match KIND.load(Relaxed) {
            1 => Kind::Cas,
            2 => Kind::Nis,
            _ => Kind::Rcas,
        }
    }
}

/// How strong, 0 (not at all) to 1; none: as usual.
pub(crate) fn ask(strength: Option<f64>) {
    STRENGTH.store((strength.map_or(USUAL, |s| s as f32)).clamp(0.0, 1.0).to_bits(), Relaxed);
}

/// With which: 0 RCAS, 1 CAS, 2 NIS.
pub(crate) fn ask_kind(kind: u32) {
    KIND.store(kind, Relaxed);
}

pub(super) fn strength() -> f32 {
    f32::from_bits(STRENGTH.load(Relaxed))
}

/// RCAS, CAS, NIS; then the tiled and highlight-protected variants of linear RCAS.
const PROGRAMS: [&[u8]; 13] = [
    include_bytes!("../../shaders/rcas.dxbc"),
    include_bytes!("../../shaders/rcas_hdr.dxbc"),
    include_bytes!("../../shaders/cas.dxbc"),
    include_bytes!("../../shaders/cas_hdr.dxbc"),
    include_bytes!("../../shaders/nis.dxil"),
    include_bytes!("../../shaders/nis_hdr.dxil"),
    include_bytes!("../../shaders/rcas_hdr_tile.dxbc"),
    include_bytes!("../../shaders/rcas_hdr_peaks.dxbc"),
    // fxc /WX /T cs_5_1 /E main /D SHARPEN_HDR=1 /D SHARPEN_CAS=0 /D SHARPEN_RCAS_TILE=1 /D TEQUILA_R5_PEAKS=1 /Fo rcas_hdr_peaks_tile.dxbc sharpen.hlsl
    include_bytes!("../../shaders/rcas_hdr_peaks_tile.dxbc"),
    // Same command as above with /D TEQUILA_R16_LIGHT=1 /Fo rcas_hdr_light16.dxbc
    include_bytes!("../../shaders/rcas_hdr_light16.dxbc"),
    // Same as LIGHT with /D TEQUILA_R17_WIDE=1 /Fo rcas_hdr_light17.dxbc
    include_bytes!("../../shaders/rcas_hdr_light17.dxbc"),
    // As WIDE with /D CUBA_DAYLIGHT_EDGES=1 /D CUBA_CLARITY=1 /Fo rcas_hdr_day14.dxbc
    include_bytes!("../../shaders/rcas_hdr_day14.dxbc"),
    // Same command as DAY with /D CUBA_RAIN_FIDELITY=1 /Fo rcas_hdr_rain14.dxbc
    include_bytes!("../../shaders/rcas_hdr_rain14.dxbc"),
];

/// RCAS for light that reads each pixel once for a group of 8 by 8 and shares it: the same picture. Off as in Tequila (`LARP_SHARPEN_RCAS_TILE=1`).
const TILE: usize = 6;

fn which(kind: Kind, hdr: bool, tile: bool) -> usize {
    if tile && hdr && kind == Kind::Rcas { TILE } else { 2 * kind as usize + usize::from(hdr) }
}

const PEAKS: usize = 7;
const PEAKS_TILE: usize = 8;
const LIGHT: usize = 9;
const WIDE: usize = 10;
const DAY: usize = 11;
const RAIN: usize = 12;

// The replacement is a constant-only tuning of the existing five-tap
// program. Use the same slot, dispatch, descriptors and weather constant.
// The old shader is still available if the driver declines the new one.
fn detail_code(which: usize) -> &'static [u8] {
    match which {
        DAY => include_bytes!("../../shaders/rcas_hdr_day20.dxbc"),
        RAIN => include_bytes!("../../shaders/rcas_hdr_rain20.dxbc"),
        _ => unreachable!("only the daylight pair"),
    }
}

fn detail_pass(device: &ID3D12Device, which: usize) -> Result<Pass, String> {
    if std::env::var("CUBA_V20_DETAIL").as_deref() != Ok("0") {
        match Pass::new(device, detail_code(which), 4, 1, 1) {
            Ok(pass) => {
                tracing::info!("Cuba Libre 2.0: detail guard ready, rain={}", which == RAIN);
                return Ok(pass);
            }
            Err(why) => tracing::warn!("Cuba Libre 2.0: retaining 1.9 edge filter: {why}"),
        }
    }
    Pass::new(device, PROGRAMS[which], 4, 1, 1)
}

/// Only the known Daylight path uses the 16x8 rain shader. The actual
/// dry Daylight pass stays active without rain. DLAA and RR keep their own routes.
fn wet_program(program: usize, amount: f32, ready: bool) -> (usize, f32) {
    if program == DAY && ready && amount.is_finite() && amount > 0.0 {
        (RAIN, amount.min(1.0))
    } else {
        (program, 0.0)
    }
}

fn groups_for(kind: Kind, program: usize, size: [u32; 2]) -> [u32; 2] {
    if matches!(program, WIDE | DAY | RAIN) {
        [size[0].div_ceil(16), size[1].div_ceil(8)]
    } else {
        size.map(|s| s.div_ceil(block(kind)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Route { Ordinary, Tiled, Light, Day, QualityDay, QualityPlusDay }

fn select_route(render: [u32; 2], output: [u32; 2], quality: i32, light: bool) -> Route {
    if light && render == [1472, 832] && output == [1920, 1080] && quality == 2 {
        Route::Light
    } else if may_tile(render, output, quality) {
        Route::Tiled
    } else {
        Route::Ordinary
    }
}

// Quality, Quality+ and Ultra Quality share DLSS mode 2. Daylight reads
// the upscaled surface so each can reuse the existing dry and wet programs.
// Keep the original route per preset if the driver declines the pair.
fn fidelity_route(render: [u32; 2], output: [u32; 2], quality: i32, light: bool, day: bool, quality_day: bool) -> Route {
    let old = select_route(render, output, quality, light);
    if !day || !light || quality != 2 { return old; }
    match (render, output) {
        ([1280, 720], [1920, 1080]) | ([1712, 960], [2560, 1440]) if quality_day => Route::QualityDay,
        ([1360, 768], [1920, 1080]) if quality_day => Route::QualityPlusDay,
        _ if matches!(old, Route::Light | Route::Tiled) => Route::Day,
        _ => old,
    }
}

fn original_route(route: Route, output: [u32; 2]) -> Route {
    match (route, output) {
        (Route::Day, [1920, 1080]) => Route::Light,
        (Route::Day, [2560, 1440]) => Route::Tiled,
        (Route::Day | Route::QualityDay | Route::QualityPlusDay, _) => Route::Ordinary,
        _ => route,
    }
}

pub(super) fn route(render: [u32; 2], output: [u32; 2], quality: i32) -> Route {
    static LIGHT_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = LIGHT_ON.get_or_init(|| matches!(std::env::var("TEQUILA_R16_LIGHT").as_deref(), Ok("smooth" | "high")));
    static DAY_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let day = DAY_ON.get_or_init(|| super::dlss_inputs::says("CUBA_LIBRE_V12_DAYLIGHT")
        && wide_light(
            std::env::var("TEQUILA_R16_LIGHT").ok().as_deref(),
            super::dlss_inputs::says("TEQUILA_R17_WIDE"),
            super::dlss_inputs::says("TEQUILA_R18_SMOOTH_WIDE"),
        ));
    static QUALITY_DAY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let quality_day = QUALITY_DAY.get_or_init(|| super::dlss_inputs::says("CUBA_V31_QUALITY_DAY"));
    fidelity_route(render, output, quality, *on, *day, *quality_day)
}

// Both profiles run the same light shader. Keep the global opt-out and
// allow independent comparisons with the R17 Smooth path.
fn wide_light(profile: Option<&str>, enabled: bool, smooth: bool) -> bool {
    enabled && (profile == Some("high") || (smooth && profile == Some("smooth")))
}

fn active(kind: Kind, hdr: bool) -> usize {
    static GUARD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let normal = which(kind, hdr, tiled());
    if normal == 1 && *GUARD.get_or_init(|| std::env::var("TEQUILA_R5_PEAKS").as_deref() != Ok("0")) {
        PEAKS
    } else { normal }
}

/// Use actual input dimensions, not the maximum allocation requested by NGX.
pub(super) fn may_tile(render: [u32; 2], output: [u32; 2], quality: i32) -> bool {
    match (output, quality) {
        ([1920, 1080], 5) => render == output,
        ([2560, 1440], 2) => render == [1968, 1104],
        _ => false,
    }
}

fn private_program(normal: usize, size: [u32; 2], tile_candidate: bool, nvidia: bool, enabled: bool) -> usize {
    if normal == PEAKS && matches!(size, [1920, 1080] | [2560, 1440]) && tile_candidate && nvidia && enabled { PEAKS_TILE } else { normal }
}

fn tiled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_SHARPEN_RCAS_TILE").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true")))
}

/// Root constants are consumed during command recording. Keep the 4- and
/// 28-word layouts inline instead of allocating a Vec for every picture.
enum FilterWords {
    Compact([u32; 4]),
    Nis([u32; 28]),
}

impl std::ops::Deref for FilterWords {
    type Target = [u32];

    fn deref(&self) -> &[u32] {
        match self {
            Self::Compact(words) => words,
            Self::Nis(words) => words,
        }
    }
}

fn constants(kind: Kind, strength: f32, size: [u32; 2], hdr: bool) -> FilterWords {
    match kind {
        Kind::Rcas | Kind::Cas => FilterWords::Compact([size[0], size[1], strength.to_bits(), 0]),
        Kind::Nis => FilterWords::Nis(of_nis(strength, size, hdr)),
    }
}

/// How many pixels a group of a program does, in each direction.
fn block(kind: Kind) -> u32 {
    if kind == Kind::Nis { 32 } else { 8 }
}

/// The constants of NVIDIA's program in its order, as its `NVSharpenUpdateConfig` (`NIS_Config.h`) reckons them for all of a picture; `hdr`: of light.
fn of_nis(strength: f32, size: [u32; 2], hdr: bool) -> [u32; 28] {
    let slider = strength.clamp(0.0, 1.0) - 0.5;
    // (Nought sharpens nothing, and one not too much.)
    let (most, least, limit) = if slider >= 0.0 { (1.25, 1.25, 1.25) } else { (1.75, 1.0, 1.0) };
    let (threshold, contrast, contrast_most, start, end) = if hdr { (32.0 / 1024.0, 1.5, 5.0, 0.3, 0.5) } else { (64.0 / 1024.0, 2.0, 10.0, 0.45, 0.9) };
    let ([low, high], [limit_low, limit_high]): ([f32; 2], [f32; 2]) = if hdr {
        ([(0.4 + slider * least * 1.1f32).max(0.0), 2.2 + slider * most * 1.8], [(0.10 + slider * limit * 0.28f32).max(0.06), 0.6 + slider * limit * 0.6])
    } else {
        ([(0.4 + slider * least * 1.2f32).max(0.0), 1.6 + slider * most * 1.8], [(0.14 + slider * limit * 0.32f32).max(0.1), 0.5 + slider * limit * 0.6])
    };
    let [w, h] = size.map(|n| 1.0 / n as f32);
    #[rustfmt::skip]
    let numbers: [f32; 18] = [
        2.0 * 1127.0 / 1024.0, threshold, contrast, 1.0 / (contrast_most - contrast),
        1.0, 1.0 / 255.0, start, 1.0 / (end - start),
        low, high - low, limit_low, limit_high - limit_low,
        1.0, 1.0, w, h, w, h,
    ];
    let mut all = [0; 28];
    all[..18].copy_from_slice(&numbers.map(f32::to_bits));
    all[20..22].copy_from_slice(&size);
    // (The program writes up to and with this column and row.)
    all[24..26].copy_from_slice(&size.map(|n| n.saturating_sub(1)));
    all
}

/// A texture of ours that takes the picture, and what it was made for.
struct Between {
    texture: ID3D12Resource,
    size: [u32; 2],
    format: i32,
}

#[derive(Default)]
struct All {
    passes: [Option<Pass>; PROGRAMS.len()],
    between: Option<Between>,
    /// Those that lists on their way may still use.
    left: Vec<(Instant, ID3D12Resource)>,
    tile_failed: bool,
    light_failed: bool,
    wide_failed: bool,
    day_failed: bool,
    rain_failed: bool,
    broken: bool,
    said: Option<(usize, [u32; 2], Route, u32)>,
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for All {}

static ALL: Mutex<Option<All>> = Mutex::new(None);

/// Where a picture of `size` for `out` is to be made first, at home; none: it is made in its place, and not sharpened.
pub(super) fn between(device: &ID3D12Device, out: &Tex, size: [u32; 2]) -> Option<ID3D12Resource> {
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    all.left.retain(|(since, _)| since.elapsed() < Duration::from_secs(5));
    let wanted = strength() > 0.0 && !all.broken;
    let format = plain(windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(out.format as i32));
    if all.between.as_ref().is_some_and(|b| !wanted || b.size != size || b.format != format.0) {
        all.left.extend(all.between.take().map(|b| (Instant::now(), b.texture)));
    }
    if wanted && all.between.is_none() {
        match texture(device, size, format) {
            Ok(texture) => all.between = Some(Between { texture, size, format: format.0 }),
            Err(why) => all.fails(&why),
        }
    }
    all.between.as_ref().map(|b| b.texture.clone())
}

impl All {
    /// Both prewarm and recording use the same guarded program. A rejected tile never
    /// disables sharpening or removes R7's highlight protection.
    fn program(&mut self, device: &ID3D12Device, kind: Kind, hdr: bool, size: [u32; 2], route: Route) -> usize {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let enabled = *ENABLED.get_or_init(|| {
            std::env::var_os("LARP_SHARPEN_RCAS_TILE").is_none() && super::dlss_inputs::says("TEQUILA_R8_RCAS_TILE")
        });
        static QHD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let enabled = enabled && (size != [2560, 1440] || *QHD.get_or_init(|| super::dlss_inputs::says("TEQUILA_R12_RCAS")));
        let normal = active(kind, hdr);
        let nvidia = super::is_nvidia();
        if matches!(route, Route::Day | Route::QualityDay | Route::QualityPlusDay) && normal == PEAKS && nvidia && enabled && !self.day_failed
            && matches!(size, [1920, 1080] | [2560, 1440])
        {
            if self.passes[DAY].is_none() {
                match detail_pass(device, DAY) {
                    Ok(pass) => self.passes[DAY] = Some(pass),
                    Err(why) => {
                        self.day_failed = true;
                        tracing::warn!("Cuba Libre 3.1: Daylight unavailable for {route:?}, restoring previous filter: {why}");
                    }
                }
            }
            if self.passes[DAY].is_some() {
                // Warm the sibling PSO alongside the dry path, before the
                // first storm. A driver refusal must not disable Daylight.
                if !self.rain_failed && self.passes[RAIN].is_none() && crate::engine::rain::rain_fidelity() {
                    match detail_pass(device, RAIN) {
                        Ok(pass) => self.passes[RAIN] = Some(pass),
                        Err(why) => {
                            self.rain_failed = true;
                            tracing::warn!("Cuba Libre 1.4: wet PSO unavailable, keeping Daylight edges: {why}");
                        }
                    }
                }
                return DAY;
            }
        }
        let route = original_route(route, size);
        if route == Route::Light && normal == PEAKS && nvidia && enabled && !self.light_failed {
            // The same light/shadow math and precision as LIGHT. Keep the 8x8
            // program for explicit opt-out or a rejected 16x8 PSO.
            static WIDE_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if !self.wide_failed && size == [1920, 1080] && *WIDE_ON.get_or_init(|| {
                wide_light(
                    std::env::var("TEQUILA_R16_LIGHT").ok().as_deref(),
                    super::dlss_inputs::says("TEQUILA_R17_WIDE"),
                    super::dlss_inputs::says("TEQUILA_R18_SMOOTH_WIDE"),
                )
            }) {
                if self.passes[WIDE].is_none() {
                    match Pass::new(device, PROGRAMS[WIDE], 4, 1, 1) {
                        Ok(pass) => self.passes[WIDE] = Some(pass),
                        Err(why) => {
                            self.wide_failed = true;
                            tracing::warn!("Private R21: retaining 8x8 R16 lighting filter: {why}");
                        }
                    }
                }
                if self.passes[WIDE].is_some() { return WIDE; }
            }
            if self.passes[LIGHT].is_none() {
                match Pass::new(device, PROGRAMS[LIGHT], 4, 1, 1) {
                    Ok(pass) => self.passes[LIGHT] = Some(pass),
                    Err(why) => {
                        self.light_failed = true;
                        tracing::warn!("Private R21: falling back to R15 lighting filter: {why}");
                        return normal;
                    }
                }
            }
            return LIGHT;
        }
        let which = private_program(normal, size, route == Route::Tiled, nvidia, enabled && !self.tile_failed);
        if which == PEAKS_TILE && self.passes[which].is_none() {
            match Pass::new(device, PROGRAMS[which], 4, 1, 1) {
                Ok(pass) => self.passes[which] = Some(pass),
                Err(why) => {
                    self.tile_failed = true;
                    tracing::warn!("Private R21: falling back to R7 RCAS with highlight guard: {why}");
                    return PEAKS;
                }
            }
        }
        which
    }

    fn fails(&mut self, why: &str) {
        self.broken = true;
        tracing::warn!("sharpening: none from now on: {why}");
    }
}

/// Makes the program for pictures of this kind before one needs it.
pub(super) fn ahead(device: &ID3D12Device, hdr: bool, size: [u32; 2], route: Route) {
    if strength() == 0.0 { return; }
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    let kind = Kind::now();
    let which = all.program(device, kind, hdr, size, route);
    if all.passes[which].is_none() {
        // (If it fails, the first picture says so.)
        all.passes[which] = Pass::new(device, PROGRAMS[which], constants(kind, strength(), [1, 1], hdr).len() as u32, 1, 1).ok();
    }
}

/// The caller binds the intermediate for reading and the output for writing,
/// then transitions both home together after the dispatch.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, from: &ID3D12Resource, out: &Tex, size: [u32; 2], hdr: bool, route: Route) {
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    let kind = Kind::now();
    let mut which = all.program(device, kind, hdr, size, route);
    if which == PEAKS && all.passes[which].is_none() {
        all.passes[PEAKS] = Pass::new(device, PROGRAMS[PEAKS], 4, 1, 1).ok();
        if all.passes[PEAKS].is_none() { which = 1; }
    }
    let (which, wet) = wet_program(which, crate::engine::rain::wet_strength(), all.passes[RAIN].is_some());
    let amount = strength();
    let mut constants = constants(kind, amount, size, hdr);
    if which == RAIN {
        let FilterWords::Compact(words) = &mut constants else { unreachable!("rain uses RCAS") };
        words[3] = wet.to_bits();
    }
    if all.passes[which].is_none() {
        match Pass::new(device, PROGRAMS[which], constants.len() as u32, 1, 1) {
            Ok(pass) => all.passes[which] = Some(pass),
            Err(why) => all.fails(&why),
        }
    }
    if let Some(pass) = &mut all.passes[which] {
        let format = plain(windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(out.format as i32));
        pass.run(device, list, &constants, &[Some((from, format))], &[(&out.resource, format)], groups_for(kind, which, size));
        let key = (which, size, route, amount.to_bits());
        if all.said.replace(key) != Some(key) {
            let mode = match route {
                Route::QualityDay => "Quality",
                Route::QualityPlusDay => "Quality+",
                _ => "Ultra Quality",
            };
            if which == RAIN {
                tracing::info!("Cuba Libre 3.1: Rain Fidelity active with Daylight edges, DLSS {mode} {}x{}, wet_strength={wet:.3}", size[0], size[1]);
            }
            if which == DAY {
                tracing::info!("Cuba Libre 3.1: Daylight edges active with Image Clarity, DLSS {mode} {}x{}, HDR RCAS 16x8", size[0], size[1]);
            }
            if which == PEAKS { tracing::info!("Private R21: RCAS isolated highlight guard active"); }
            if which == WIDE { tracing::info!("Private R21: 1080p Ultra Quality HDR shadow and light guard active (16x8)"); }
            if which == LIGHT { tracing::info!("Private R21: 1080p Ultra Quality HDR shadow and light guard active"); }
            if which == PEAKS_TILE {
                let mode = if size == [2560, 1440] { "1440p Ultra Quality" } else { "1080p DLAA" };
                tracing::info!("Private R21: {mode} tiled RCAS with isolated highlight guard active");
            }
            let of = if hdr { "light" } else { "colours" };
            tracing::info!("sharpening: {} at {amount} on a picture of {of}, {}x{}", format!("{kind:?}").to_uppercase(), size[0], size[1]);
        }
    }
}

#[cfg(test)]
#[path = "sharpen_tests.rs"]
mod tests;
