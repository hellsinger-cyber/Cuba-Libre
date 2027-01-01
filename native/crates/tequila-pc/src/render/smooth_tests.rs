//! Private water filter after Darner 7eff0099, on the card, and the camera the one for water goes by.
use std::sync::Arc;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::passes::{Is, turn};
use super::super::testgpu::{Gpu, committed};
use super::super::textures::{Tex, Textures};
use super::water::{Camera, VIEW, Water};
use super::*;

/// One test at a time has what the filters keep.
pub(in crate::render) static ONE: Mutex<()> = Mutex::new(());

const PITCH: u32 = 1024;

#[test]
fn v44_water_original_is_unfiltered_and_legacy_switches_remain_supported() {
    use WaterMode::*;
    assert_eq!(choose_water(None, false, true), Original);
    assert_eq!(choose_water(None, true, false), Legacy);
    assert_eq!(choose_water(None, true, true), Fidelity);
    assert_eq!(choose_water(Some("bad"), true, false), Legacy);
    assert_eq!(choose_water(Some("original"), true, true), Original);
    assert_eq!(choose_water(Some("adaptive"), true, false), Adaptive);
    assert_eq!(choose_water(Some("fidelity"), true, false), Fidelity);
    assert_eq!(route(false, false, false), 1);
    assert_eq!(route(true, true, false), 2);
    assert_eq!(route(true, false, true), 3);
}

#[test]
fn v44_water_history_ignores_short_dips_and_requires_stable_headroom() {
    let clear = Some(384 << 20);
    let mut state = 0;
    for _ in 1..8 {
        state = next_adaptive(state, true, Some(40 << 20));
        assert!(state < TIGHT_FRAMES);
    }
    assert_eq!(next_adaptive(state, false, clear), 0);
    state = next_adaptive(state, true, None);
    assert_eq!(state, TIGHT_FRAMES);
    for _ in 0..15 {
        state = next_adaptive(state, true, Some(0));
        assert_eq!(state, TIGHT_FRAMES);
    }
    for _ in 1..6 {
        state = next_adaptive(state, false, clear);
        assert!(state >= TIGHT_FRAMES);
    }
    assert_eq!(next_adaptive(state, false, Some((384 << 20) - 1)), TIGHT_FRAMES);
    assert_eq!(next_adaptive(state, false, None), TIGHT_FRAMES);
    assert_eq!(next_adaptive(state, true, clear), TIGHT_FRAMES);
    assert_eq!(next_adaptive(state, false, clear), 0);
}

#[test]
fn v391_water_only_holds_repeated_tight_frames_with_little_margin() {
    let edge = Some(280 << 20);
    let mut s = 0;
    for _ in 0..15 { s = next_recovery(s, true, edge); assert_eq!(s, 1); }
    for i in 2..=9 { s = next_recovery(s, false, edge); assert_eq!(s, i); }
    assert_eq!(next_recovery(s, false, edge), 0);
    s = next_recovery(s, true, edge);
    assert_eq!(s, 10);
    for expected in [11,12,13,0] {
        s = next_recovery(s, false, edge);
        assert_eq!(s, expected);
    }
    assert_eq!(next_recovery(12, true, None), 10);
    assert_eq!(next_recovery(10, false, None), 0);
    assert_eq!(next_recovery(10, false, Some(384 << 20)), 0);
    assert_eq!(next_recovery(0, true, Some(600 << 20)), 1);
    assert_eq!(next_recovery(0, false, edge), 0);
}

#[test]
fn v24_water_recovers_on_second_clear_frame() {
    let last = AtomicU64::new(u64::MAX);
    assert!(!water_pressure(&last, 0, false));
    for frame in [11, 13, 15] {
        assert!(water_pressure(&last, frame, true));
        assert!(water_pressure(&last, frame, false));
        assert!(water_pressure(&last, frame + 1, false));
        assert!(water_pressure(&last, frame + 1, false));
    }
    assert!(!water_pressure(&last, 17, false));
    assert!(water_pressure(&last, 18, true));
    assert!(!water_pressure(&last, 40, false));
    assert!(!water_pressure(&last, 0, false));
}

fn made(all: &Textures, object: usize, [width, height]: [u32; 2], format: u32) -> Arc<Tex> {
    all.of(object, &[3, 0, 0, 0, width, 0, height, 1 | 1 << 16, format, 1, 0, 0, 5, 0]).unwrap()
}

fn fill(gpu: &Gpu, tex: &Tex, texel: impl Fn(u32, u32) -> u32) {
    let [width, height] = size(tex);
    let mut rows = vec![0u8; (PITCH * height) as usize];
    for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
        let at = (y * PITCH + 4 * x) as usize;
        rows[at..at + 4].copy_from_slice(&texel(x, y).to_le_bytes());
    }
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), [width, height], PITCH, true);
}

fn texels(gpu: &Gpu, tex: &Tex) -> Vec<Vec<u32>> {
    let [width, height] = size(tex);
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * height).into(), D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), [width, height], PITCH, false);
    let rows = gpu.read_buffer(&buffer, 0, (PITCH * height).into());
    let word = |x: u32, y: u32| u32::from_le_bytes(rows[(y * PITCH + 4 * x) as usize..][..4].try_into().unwrap());
    (0..height).map(|y| (0..width).map(|x| word(x, y)).collect()).collect()
}

/// Red of the engine's light in 9, 9, 9 and 5 bits, and grey light in them.
pub(in crate::render) fn red(word: u32) -> f32 {
    (word & 511) as f32 * 2f32.powi((word >> 27) as i32 - 24)
}

fn light(v: f32) -> u32 {
    let e = v.log2().floor() as i32 + 1;
    let m = (v / 2f32.powi(e - 9)).round() as u32;
    m | m << 9 | m << 18 | ((e + 15) as u32) << 27
}

type Axis = [f32; 3];
const HALF: [f32; 2] = [0.8, 0.4];
const NEAR: f32 = 0.1;

/// The axes of a camera that looks down by `down` and to the side by `aside`: across, up, ahead.
pub(in crate::render) fn axes(down: f32, aside: f32) -> [Axis; 3] {
    let ((s, c), (t, d)) = (down.sin_cos(), aside.sin_cos());
    [[d, -t, 0.0], [s * t, s * d, c], [c * t, c * d, -s]]
}

fn dot(a: Axis, b: Axis) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The engine's constants for a camera, with where the one before was. That picture was moved by a part of a point.
pub(in crate::render) fn constants(axes: [Axis; 3], at: Axis, before: ([Axis; 3], Axis)) -> [u8; VIEW] {
    let mut w = [0f32; VIEW / 4];
    for k in 0..3 {
        (w[4 * k], w[4 * k + 1], w[4 * k + 2], w[48 + k]) = (axes[0][k], axes[1][k], -axes[2][k], -at[k]);
    }
    (w[15], w[16], w[21], w[27], w[30], w[51]) = (1.0, 1.0 / HALF[0], 1.0 / HALF[1], -1.0, NEAR, 1.0);
    let ([across, up, ahead], from) = before;
    let moved = [0, 1, 2].map(|k| at[k] - from[k]);
    for k in 0..3 {
        (w[104 + 4 * k], w[105 + 4 * k], w[107 + 4 * k]) = (across[k] / HALF[0] + 0.003 * ahead[k], up[k] / HALF[1] - 0.002 * ahead[k], ahead[k]);
    }
    let depth = dot(moved, ahead);
    (w[116], w[117], w[118], w[119]) = (dot(moved, across) / HALF[0] + 0.003 * depth, dot(moved, up) / HALF[1] - 0.002 * depth, NEAR, depth);
    let mut bytes = [0; VIEW];
    bytes.chunks_exact_mut(4).zip(w).for_each(|(b, w)| b.copy_from_slice(&w.to_le_bytes()));
    bytes
}

#[test]
fn a_place_on_the_water_is_found_in_the_picture_before() {
    let (now, at) = (axes(0.6, 0.05), [10.0, -4.0, 3.0]);
    let (then, from) = (axes(0.58, 0.02), [10.2, -4.3, 3.1]);
    let last = Camera::of(&constants(then, from, (then, from))).unwrap();
    // By the engine's own word, and by what the two cameras say themselves where it speaks of another picture.
    for before in [(then, from), (axes(0.1, 1.0), [0.0; 3])] {
        let camera = Camera::of(&constants(now, at, before)).unwrap();
        let (w, restarted) = camera.words(Some(&last));
        assert!(!restarted);
        assert_eq!(w[..4], [HALF[0], HALF[1], -0.0, NEAR]);
        for (x, y, far) in [(0.0, 0.0, 5.0), (0.7, -0.4, 12.0), (-0.9, 0.8, 80.0)] {
            // Where that is in the world, and where the camera before saw it.
            let place: Axis = std::array::from_fn(|k| at[k] + far * (now[2][k] + x * HALF[0] * now[0][k] + y * HALF[1] * now[1][k]) - from[k]);
            let want = [dot(place, then[0]) / HALF[0], dot(place, then[1]) / HALF[1]].map(|v| v / dot(place, then[2]));
            let there = [x * HALF[0] * far, y * HALF[1] * far, far, 1.0];
            let row = |r: usize| (0..4).map(|k| w[4 * r + k] * there[k]).sum::<f32>();
            let is = [row(1), row(2)].map(|v| v / row(3));
            assert!((0..2).all(|i| (is[i] - want[i]).abs() < 2e-3), "{is:?}, not {want:?}");
        }
        // What is a point's place: along these from the camera, times how far away it is.
        assert!((0..3).all(|k| (w[16 + k] - now[0][k] * HALF[0]).abs() < 1e-6 && (w[20 + k] - now[1][k] * HALF[1]).abs() < 1e-6 && w[24 + k] == now[2][k]));
        assert!(camera.words(None).1);
    }
    // Another scene: nothing of the picture before is of use.
    for (axes, at) in [(axes(0.6, 1.0), at), (now, [40.0, -4.0, 3.0])] {
        assert!(Camera::of(&constants(axes, at, (axes, at))).unwrap().words(Some(&last)).1);
    }
    assert_eq!(Camera::of(&[0; VIEW]), None);
    let mut bent = constants(now, at, (then, from));
    bent[..4].copy_from_slice(&3f32.to_le_bytes());
    assert_eq!(Camera::of(&bent), None);
}

/// The engine's word for a direction, in two numbers of 12 bits.
pub(in crate::render) fn direction(d: Axis) -> u32 {
    let sum = d.iter().map(|v| v.abs()).sum::<f32>();
    let [x, y] = [d[0], d[1]].map(|v| ((v / sum + 1.0) * 0.5 * 4095.0).round() as u32);
    x | y << 12
}

#[test]
fn water_gathers_its_rays_and_its_own_frames() {
    let _one = held(&ONE);
    let gpu = Gpu::get().expect("Private R4 water requires a D3D12 test device");
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [64, 48];
    const RAYS: [u32; 2] = [32, 24];
    let [rays, distances, given] = [(0x100, 42), (0x200, 34), (0x300, 26)].map(|(o, f)| made(&all, o, RAYS, f));
    let [surfaces, before, depth, lit] = [(0x400, 28), (0x500, 28), (0x600, 41), (0x700, 42)].map(|(o, f)| made(&all, o, SIZE, f));
    let exposure = made(&all, 0x800, [1, 1], 41);
    let (sight, at) = (axes(0.6, 0.0), [0.0, 0.0, 2.0]);
    let camera = Camera::of(&constants(sight, at, (sight, at))).unwrap();
    // Flat water at a height of nought, but for the first columns, where there is none.
    let ahead = |x: f32, y: f32| -> Axis { std::array::from_fn(|k| sight[2][k] + x * HALF[0] * sight[0][k] + y * HALF[1] * sight[1][k]) };
    let across = |x: u32, y: u32| [(x as f32 + 0.5) / SIZE[0] as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / SIZE[1] as f32 * 2.0];
    let water = |x: u32| x >= 8;
    let faces = |x: u32, _: u32| if water(x) { 0x1080_0800 } else { 0 };
    fill(&gpu, &surfaces, faces);
    fill(&gpu, &before, faces);
    fill(&gpu, &depth, |x, y| {
        let [a, b] = across(x, y);
        (NEAR * -ahead(a, b)[2] / at[2]).to_bits()
    });
    // (Every ray goes from the second point of its four, a few are none.)
    let none = |x: u32, y: u32| (x + 3 * y) % 11 == 0;
    fill(&gpu, &rays, |x, y| {
        let [a, b] = across(2 * x + 1, 2 * y);
        let [i, j, k] = ahead(a, b);
        if none(x, y) { u32::MAX } else { direction([i, j, -k]) | 1 << 24 }
    });
    fill(&gpu, &distances, |_, _| 0x4900);
    fill(&gpu, &exposure, |_, _| 1f32.to_bits());
    let scales = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&scales, 0, &[2f32.to_le_bytes(), 1f32.to_le_bytes()].concat());
    // SAFETY: a plain question.
    let place = unsafe { scales.GetGPUVirtualAddress() };
    let w = |frame: u64, place: u64| Water {
        rays: &rays,
        distances: &distances,
        light: &given,
        surfaces: &surfaces,
        surfaces_before: &before,
        depth: &depth,
        exposure: &exposure,
        lit: &lit,
        camera,
        weight: 0.1,
        scales: place,
        numbers: [2.0, 1.0],
        frame,
    };
    assert!(w(0, 0).fits().is_ok());
    assert!(Water { rays: &surfaces, ..w(0, 0) }.fits().is_err_and(|why| why.contains("the engine writes [64, 48]")));
    assert!(Water { distances: &given, ..w(0, 0) }.fits().is_err_and(|why| why.contains("formats")));
    assert!(water::after(0x9a33_a94e_2820_9a2f) && !water::after(0x441c_0b39_40dd_fa2d));

    // Grey light of a power of two, as rays have it.
    let grey = |power: u32| (15 + power) << 6 | (15 + power) << 17 | (15 + power) << 27;
    let run = |frame: u64, place: u64| {
        fill(&gpu, &lit, |_, _| 7);
        gpu.run(|list| water::record(&gpu.device, list, &w(frame, place)).unwrap());
        texels(&gpu, &lit)
    };
    // As bright everywhere: it stays so, twice as large by the engine's scales; what is no water is left alone.
    for from in [place, 0] {
        water::forget();
        fill(&gpu, &given, |_, _| grey(1));
        for frame in 0..3 {
            for row in run(frame, from) {
                assert!(row[..8].iter().all(|w| *w == 7) && row[8..].iter().all(|w| (red(*w) - 4.0).abs() < 0.03), "{:?}", row.iter().map(|w| red(*w)).collect::<Vec<_>>());
            }
        }
    }
    // The camera retreats ten units. The centre of the water plane now in view was
    // behind the old camera. It must not inherit any light from that image.
    let from = std::array::from_fn(|i| at[i] + 10.0 * sight[2][i]);
    let behind = Camera::of(&constants(sight, at, (sight, from))).unwrap();
    let previous = Camera::of(&constants(sight, from, (sight, from))).unwrap();
    let (rows, restart) = behind.words(Some(&previous));
    assert!(!restart && rows[15] < -9.9);
    let sample = |fidelity: bool, history: bool, retreat: bool| {
        water::select_for_test(&gpu.device, fidelity);
        if history {
            fill(&gpu, &given, |_, _| grey(3));
            let first = Water { camera: if retreat { previous } else { camera }, ..w(0, place) };
            gpu.run(|list| water::record(&gpu.device, list, &first).unwrap());
        }
        fill(&gpu, &given, |_, _| grey(0));
        fill(&gpu, &lit, |_, _| 7);
        let next = Water { camera: if retreat { behind } else { camera }, ..w(1, place) };
        gpu.run(|list| water::record(&gpu.device, list, &next).unwrap());
        let image = texels(&gpu, &lit);
        assert!(image.iter().all(|row| row[..8].iter().all(|v| *v == 7)));
        red(image[24][32])
    };
    let fresh = sample(true, false, true);
    let old = sample(false, true, true);
    let fixed = sample(true, true, true);
    let same = [sample(false, true, false), sample(true, true, false)];
    println!("R6 water centre: fresh={fresh}, behind R5={old}, behind R6={fixed}, valid={same:?}");
    assert!(old > fresh && fixed == fresh && fresh == 2.0);
    assert!(same[0] > fresh && same[0] == same[1]);
    water::select_for_test(&gpu.device, true);
    // Every ray another light in every frame: how far points are from their mean, as a part of it.
    let hash = |x: u32, y: u32, frame: u64| ((x * 73 + y * 179 + frame as u32 * 283) ^ 0x5bd1).wrapping_mul(0x9e37_79b1) >> 30;
    let grain = |rows: &[Vec<u32>]| {
        let all: Vec<f32> = rows.iter().flat_map(|r| &r[8..]).map(|w| red(*w)).collect();
        let mean = all.iter().sum::<f32>() / all.len() as f32;
        ((all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt() / mean, mean)
    };
    water::forget();
    let mut each = vec![];
    for frame in 0..10 {
        fill(&gpu, &given, |x, y| grey(hash(x, y, frame)));
        each.push(grain(&run(frame, place)));
    }
    let raw: Vec<f32> = (0..RAYS[1]).flat_map(|y| (4..RAYS[0]).map(move |x| 2f32.powi(hash(x, y, 0) as i32))).collect();
    let mean = raw.iter().sum::<f32>() / raw.len() as f32;
    let raw = (raw.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / raw.len() as f32).sqrt() / mean;
    println!("grain: {raw:.3} of the rays, then {:?}", each.iter().map(|g| (g.0 * 1000.0).round() / 1000.0).collect::<Vec<_>>());
    assert!(each[0].0 < 0.75 * raw, "{} of {raw}", each[0].0);
    assert!(each[9].0 < 0.75 * each[0].0, "{each:?}");
    // It is no darker for that than what holds bright rays down makes of it.
    assert!(each[9].1 > 0.7 * 2.0 * mean && each[9].1 < 1.05 * 2.0 * mean, "{} of {}", each[9].1, 2.0 * mean);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}


#[test]
fn private_r4_rr_and_low_memory_skip_extra_filtering() {
    assert_eq!(route(true, false, false), 0);
    assert_eq!(route(false, false, false), 1);
    assert_eq!(route(true, true, false), 2);
    assert_eq!(route(true, false, true), 3);
}

/// Off-screen timing only. Use with --exact and one test thread. No swap chain or game data.
#[test]
#[ignore = "manual GPU timing at DLSS Ultra Quality render size"]
fn private_r6_water_timestamps() {
    water_case([1968, 1104], WaterScene::Legacy, true);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaterScene { Legacy, Dry, Mixed, Wet }

#[test]
fn private_r10_water_pixels() {
    // Both dimensions of the smaller case end partway through an 8x8 group.
    for dimensions in [[74, 54], [1920, 1080]] {
        for scene in [WaterScene::Dry, WaterScene::Mixed, WaterScene::Wet] {
            water_case(dimensions, scene, false);
        }
    }
}

#[test]
#[ignore = "manual GPU timing at native 1080p"]
fn private_r10_water_timestamps() {
    for scene in [WaterScene::Dry, WaterScene::Mixed, WaterScene::Wet] {
        water_case([1920, 1080], scene, true);
    }
}

fn water_case(dimensions: [u32; 2], scene: WaterScene, timed: bool) {
    water_comparison(dimensions, scene, timed, WaterTest::Original);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WaterTest { Original, Fidelity, Detail, History, SharedRays, AdaptiveQuality }

// One scene in a fresh process. The first draw goes through the normal
// Adaptive shader selection. The reference explicitly binds v4.3's WATER_16.
#[test]
#[ignore = "isolated D3D12 fixture with CUBA_V44_WATER=adaptive"]
fn v44_water_active_quality_preserves_fidelity() {
    assert_eq!(water_mode(), WaterMode::Adaptive);
    assert!(!paused());
    let scene = match std::env::var("CUBA_TEST_V44_WATER_SCENE").as_deref() {
        Ok("dry") => WaterScene::Dry,
        Ok("wet") => WaterScene::Wet,
        Ok("mixed") => WaterScene::Mixed,
        _ => panic!("Select a single dry, wet or mixed scene"),
    };
    water_comparison([1712, 960], scene, false, WaterTest::AdaptiveQuality);
}

fn grey_ray(power: u32) -> u32 {
    (15 + power) << 6 | (15 + power) << 17 | (15 + power) << 27
}

#[test]
fn v15_water_history_ignores_matching_zero_share_taps() {
    water_comparison([64, 48], WaterScene::Wet, false, WaterTest::History);
}

#[test]
fn v15_water_reflected_edges_and_ripples() {
    water_comparison([64, 48], WaterScene::Wet, false, WaterTest::Detail);
}

#[test]
fn v15_water_preserves_dry_pixels_and_clears_stale_history() {
    for size in [[74, 54], [1472, 832]] {
        for scene in [WaterScene::Dry, WaterScene::Mixed, WaterScene::Wet] {
            water_comparison(size, scene, false, WaterTest::Fidelity);
        }
    }
}

#[test]
#[ignore = "dedicated D3D12 timings at both DLSS Ultra Quality input sizes"]
fn v15_water_timestamps() {
    for size in [[1472, 832], [1968, 1104]] {
        for scene in [WaterScene::Dry, WaterScene::Mixed, WaterScene::Wet] {
            water_comparison(size, scene, true, WaterTest::Fidelity);
        }
    }
}

#[test]
fn v16_water_matches_fidelity_light_and_history() {
    // Includes partial groups, a moving shoreline and all four ray origins.
    for size in [[74, 54], [1472, 832], [1968, 1104]] {
        for scene in [WaterScene::Dry, WaterScene::Mixed, WaterScene::Wet] {
            water_comparison(size, scene, false, WaterTest::SharedRays);
        }
    }
}

#[test]
#[ignore = "paired D3D12 timings for v1.5 and v1.6 on both Ultra Quality input sizes"]
fn v16_water_timestamps() {
    for size in [[1472, 832], [1968, 1104]] {
        for scene in [WaterScene::Dry, WaterScene::Mixed, WaterScene::Wet] {
            water_comparison(size, scene, true, WaterTest::SharedRays);
        }
    }
}

fn water_comparison(dimensions: [u32; 2], scene: WaterScene, timed: bool, check: WaterTest) {
    let _one = held(&ONE);
    let gpu = Gpu::get().expect("water timing needs a D3D12 device");
    let all = Textures::new(&gpu.device).unwrap();
    let half = dimensions.map(|n| n / 2);
    let [rays, distances, given] = [(0x100, 42), (0x200, 34), (0x300, 26)].map(|(o, f)| made(&all, o, half, f));
    let [surfaces, before, depth, lit] = [(0x400, 28), (0x500, 28), (0x600, 41), (0x700, 42)].map(|(o, f)| made(&all, o, dimensions, f));
    let exposure = made(&all, 0x800, [1, 1], 41);
    let (sight, at) = (axes(0.6, 0.0), [0.0, 0.0, 2.0]);
    let camera = Camera::of(&constants(sight, at, (sight, at))).unwrap();
    let fill_full = |tex: &Tex, pixel: &dyn Fn(u32, u32) -> u32| {
        let [w, h] = size(tex);
        let pitch = (w * 4).next_multiple_of(256);
        let mut rows = vec![0u8; (pitch * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = (pitch*y + 4*x) as usize;
                rows[i..i+4].copy_from_slice(&pixel(x,y).to_le_bytes());
            }
        }
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        gpu.write_buffer(&buffer, 0, &rows);
        gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), [w,h], pitch, true);
    };
    let [width, height] = dimensions;
    let v16 = matches!(check, WaterTest::SharedRays | WaterTest::AdaptiveQuality);
    let faces = |x: u32, y: u32| match scene {
        WaterScene::Dry => 0,
        // A sloping shore, a single wet point at the outer edge and fully dry groups.
        WaterScene::Mixed if x + y / 3 < width / 2 && !(x == 0 && y == height - 1) => 0,
        _ if v16 && scene == WaterScene::Mixed => {
            let slope = 0.035 * ((x + y) as f32 * 0.55).sin();
            direction([slope, 0.0, (1.0 - slope*slope).sqrt()]) | (16 << 24)
        }
        _ => 0x1080_0800,
    };
    for tex in [&surfaces, &before] { fill_full(tex, &faces); }
    let dir = |x: u32, y: u32| -> Axis {
        let a = ((x as f32 + 0.5) * 2.0 / width as f32 - 1.0) * HALF[0];
        let b = (1.0 - (y as f32 + 0.5) * 2.0 / height as f32) * HALF[1];
        std::array::from_fn(|k| sight[2][k] + a * sight[0][k] + b * sight[1][k])
    };
    let no_depth = |x: u32, y: u32| scene == WaterScene::Mixed && x >= width - 10 && y < 8;
    fill_full(&depth, &|x,y| if no_depth(x,y) { 0 } else { (NEAR * -dir(x,y)[2] / at[2]).to_bits() });
    fill_full(&rays, &|x,y| {
        let spot = if v16 { (x + 3*y) & 3 } else { 1 };
        let [i,j,k] = dir(2*x + (spot & 1), 2*y + (spot >> 1));
        direction([i,j,-k]) | (spot << 24)
    });
    fill_full(&distances, &|_,_| 0x4900);
    fill_full(&given, &|x,y| {
        // A wet area with black rays must leave the engine's light intact.
        if scene == WaterScene::Mixed && x >= half[0] - 12 && y >= half[1] - 10 { return 0; }
        let v = 15 + ((x*73 + y*179) % 4);
        (v << 6) | (v << 17) | (v << 27)
    });
    fill_full(&exposure, &|_,_| 1f32.to_bits());
    let record = |frame, list: &ID3D12GraphicsCommandList7| {
        let image = Water { rays: &rays, distances: &distances, light: &given, surfaces: &surfaces,
            surfaces_before: &before, depth: &depth, exposure: &exposure, lit: &lit, camera,
            weight: 0.1, scales: 0, numbers: [2.0, 1.0], frame };
        water::record(&gpu.device, list, &image).unwrap();
    };
    // Identical ray inputs for each member of a pair. Always select after
    // the previous GPU submission has completed, resetting its history.
    if check == WaterTest::History {
        let run = |newer, previous: Option<u32>| {
            water::select_v15_for_test(&gpu.device, newer);
            if let Some(centre) = previous {
                // Both centred differences are zero. With the stationary
                // camera, followed() samples exactly (32,24). Its three
                // neighbours all match the new normal but have zero share.
                fill_full(&surfaces, &|x,y| if (x,y) == (32,24) { centre } else { 0x1080_0800 });
                fill_full(&given, &|_,_| grey_ray(3));
                gpu.run(|list| record(0, list));
                fill_full(&before, &|x,y| if (x,y) == (32,24) { centre } else { 0x1080_0800 });
            }
            fill_full(&surfaces, &|_,_| 0x1080_0800);
            fill_full(&given, &|_,_| grey_ray(0));
            fill_full(&lit, &|_,_| 7);
            gpu.run(|list| record(1, list));
            red(texels(&gpu, &lit)[24][32])
        };
        // Leave enough correct first-frame rays around this surface to
        // distinguish stale light even after the R9G9B9E5 quantization.
        let turned = direction([0.08, 0.0, 0.9968]) | (16 << 24);
        let [old, new] = [false, true].map(|newer| {
            let fresh = run(newer, None);
            let stable = run(newer, Some(0x1080_0800));
            let mismatch = run(newer, Some(turned));
            println!("WATER_V15_HISTORY newer={newer} fresh={fresh} matching={stable} mismatch={mismatch}");
            assert!(fresh > 0.0 && stable > fresh, "valid history was lost");
            (mismatch - fresh).abs()
        });
        assert!(new < old, "zero-share taps retained old light: {old} -> {new}");
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
        water::forget();
        return;
    }
    if check == WaterTest::Detail {
        // Pole one ray wide, then a vertical boundary from dark to bright.
        // Leave the upper surface flat, alternate gentle slopes below it.
        let normal = |x: u32, y: u32| -> Axis {
            let a = if y < 24 { 0.0 } else { 0.035 * ((x + y) as f32 * 0.55).sin() };
            [a, 0.0, (1.0 - a*a).sqrt()]
        };
        for tex in [&surfaces, &before] {
            fill_full(tex, &|x,y| direction(normal(x,y)) | (16 << 24));
        }
        fill_full(&rays, &|x,y| {
            let p = (2*x + 1, 2*y);
            let d = dir(p.0, p.1);
            let n = normal(p.0, p.1);
            direction(std::array::from_fn(|i| d[i] - 2.0 * dot(d,n) * n[i])) | (1 << 24)
        });
        fill_full(&given, &|x,_| grey_ray(if x == 8 || x >= 16 { 3 } else { 0 }));
        let [old, new] = [false, true].map(|newer| {
            water::select_v15_for_test(&gpu.device, newer);
            fill_full(&lit, &|_,_| 7);
            gpu.run(|list| record(0, list));
            let pixels = texels(&gpu, &lit);
            assert!(pixels.iter().flatten().all(|&p| p != 7 && red(p) > 0.0 && red(p).is_finite()));
            let mut measures = Vec::new();
            for (region, rows) in [("flat", 4usize..20), ("ripple", 28usize..44)] {
                let average = |x: usize| rows.clone().map(|y| red(pixels[y][x])).sum::<f32>() / rows.len() as f32;
                let edge = average(33) - average(31);
                let pole = average(17) - 0.5 * (average(15) + average(19));
                println!("WATER_V15_DETAIL newer={newer} region={region} edge={edge:.6} pole={pole:.6}");
                assert!(edge > 0.0 && pole > 0.0, "missing or reversed detail");
                measures.push((edge, pole));
            }
            measures
        });
        for (i, (a, b)) in old.iter().zip(&new).enumerate() {
            println!("WATER_V15_DELTA region={i} edge={:.6} pole={:.6}", b.0-a.0, b.1-a.1);
        }
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
        water::forget();
        return;
    }
    if !timed {
        // Copy only actual pixels, not uninitialised alignment padding.
        let read = |resource: &ID3D12Resource, format, bytes: u32| {
            let pitch = (width * bytes).next_multiple_of(256);
            let len = u64::from(pitch * height);
            let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, len, D3D12_RESOURCE_FLAG_NONE);
            gpu.copy_rows(resource, &buffer, format, dimensions, pitch, false);
            let mut rows = gpu.read_buffer(&buffer, 0, len);
            let used = (width * bytes) as usize;
            for y in 1..height as usize {
                let at = y * pitch as usize;
                rows.copy_within(at..at + used, y * used);
            }
            rows.truncate(used * height as usize);
            rows
        };
        let sample = |tiles: bool| {
            if check == WaterTest::AdaptiveQuality && !tiles {
                // In this process there is no previous manually selected program.
                water::forget();
            } else if v16 {
                water::select_v16_for_test(&gpu.device, tiles);
            } else if check == WaterTest::Fidelity {
                water::select_v15_for_test(&gpu.device, tiles);
            } else {
                water::select_tiles_for_test(&gpu.device, tiles);
            }
            // Seed *both* history buffers before changing the shoreline. An omitted clear
            // on a newly dry tile would leave a bright value in the next history.
            for tex in [&surfaces, &before] { fill_full(tex, &|_, _| 0x1080_0800); }
            for frame in 0..2 { gpu.run(|list| record(frame, list)); }
            fill_full(&surfaces, &faces);
            fill_full(&lit, &|_, _| 7);
            gpu.run(|list| record(2, list));
            let light = read(&lit.resource, DXGI_FORMAT_R32_UINT, 4);
            let history = read(&water::history_for_test(), DXGI_FORMAT_R16G16B16A16_FLOAT, 8);
            (light, history)
        };
        let (old, old_history) = sample(false);
        let (new, new_history) = sample(true);
        let first = |a: &[u8], b: &[u8]| a.iter().zip(b).position(|(a, b)| a != b);
        if v16 || check == WaterTest::Original {
            assert_eq!(first(&old, &new), None, "{scene:?} {dimensions:?} light byte");
            assert_eq!(first(&old_history, &new_history), None, "{scene:?} {dimensions:?} history byte");
        } else {
            // Light and confidence can change, coverage may not. Cleared
            // history must stay empty and all written FP16 values finite.
            for (prev, next) in old.chunks_exact(4).zip(new.chunks_exact(4)) {
                assert_eq!(prev == 7u32.to_le_bytes(), next == 7u32.to_le_bytes());
            }
            for (prev, next) in old_history.chunks_exact(8).zip(new_history.chunks_exact(8)) {
                assert_eq!(prev == [0; 8], next == [0; 8]);
                assert!(next.chunks_exact(2).all(|p| u16::from_le_bytes([p[0],p[1]]) & 0x7c00 != 0x7c00));
            }
        }
        let mut changed = 0usize;
        for (i, pixel) in new.chunks_exact(4).enumerate() {
            let (x, y) = (i as u32 % width, i as u32 / width);
            let black = scene == WaterScene::Mixed && x >= width - 8 && y >= height - 8;
            if faces(x, y) == 0 || no_depth(x, y) || black {
                assert_eq!(pixel, 7u32.to_le_bytes(), "{scene:?} light at {x},{y}");
                assert_eq!(&new_history[8*i..8*i+8], &[0; 8], "{scene:?} stale history at {x},{y}");
            }
            changed += usize::from(pixel != 7u32.to_le_bytes());
        }
        assert_eq!(changed > 0, scene != WaterScene::Dry);
        if v16 {
            println!("WATER_V16_EXACT scene={scene:?} width={width} height={height} lit={changed} light_bytes={} history_bytes={}", new.len(), new_history.len());
        } else if check == WaterTest::Original {
            println!("WATER_R10 {scene:?} {dimensions:?} light and history identical, {changed} lit");
        } else {
            println!("WATER_V15_COVERAGE scene={scene:?} width={width} height={height} lit={changed}");
        }
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
        water::forget();
        return;
    }
    if v16 || check == WaterTest::Fidelity {
        water::select_v15_for_test(&gpu.device, v16);
        let mut other = water::Alternate::new(&gpu.device, v16);
        let label = if v16 { "WATER_V16" } else { "WATER_V15" };
        // SAFETY: four timestamps per pair and the fence inside gpu.run
        // completes both histories before either buffer can be released.
        unsafe {
            const PAIRS: u32 = 12;
            const COUNT: u32 = 4 * PAIRS;
            let rate = gpu.queue.GetTimestampFrequency().unwrap() as f64;
            let mut heap: Option<ID3D12QueryHeap> = None;
            gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: COUNT, NodeMask: 0,
            }, &mut heap).unwrap();
            let heap = heap.unwrap();
            let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_READBACK, u64::from(COUNT)*8, D3D12_RESOURCE_FLAG_NONE);
            for round in 0..6u32 {
                gpu.run(|list| {
                    for i in 0..PAIRS {
                        for newer in [i % 2 == 1, i % 2 == 0] {
                            if newer { other.exchange(); }
                            let at = 4*i + 2*u32::from(newer);
                            list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at);
                            record(u64::from(round*PAIRS+i), list);
                            list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at+1);
                            if newer { other.exchange(); }
                        }
                    }
                    list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, COUNT, &buffer, 0);
                });
                let mut ptr = std::ptr::null_mut();
                buffer.Map(0, None, Some(&mut ptr)).unwrap();
                let times = std::slice::from_raw_parts(ptr.cast::<u64>(), COUNT as usize).to_vec();
                buffer.Unmap(0, None);
                for pair in times.chunks_exact(4).skip(4) {
                    for newer in [false, true] {
                        let j = 2*usize::from(newer);
                        let ms = pair[j+1].checked_sub(pair[j]).unwrap() as f64 * 1000.0/rate;
                        assert!(ms.is_finite() && ms > 0.0);
                        println!("{label} width={width} height={height} round={round} scene={scene:?} newer={newer} ms={ms:.6}");
                    }
                }
            }
        }
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
        water::forget();
        return;
    }
    // SAFETY: two timestamps, 16 bytes of readback and a completed queue fence before every CPU access.
    unsafe {
        let rate = gpu.queue.GetTimestampFrequency().unwrap() as f64;
        let mut heap: Option<ID3D12QueryHeap> = None;
        gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC {
            Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0,
        }, &mut heap).unwrap();
        let heap = heap.unwrap();
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_READBACK, 16, D3D12_RESOURCE_FLAG_NONE);
        for round in 0..6 {
            for newer in [round % 2 == 1, round % 2 == 0] {
                if scene == WaterScene::Legacy {
                    water::select_for_test(&gpu.device, newer);
                } else {
                    water::select_tiles_for_test(&gpu.device, newer);
                }
                for i in 0..12 {
                    gpu.run(|list| {
                        list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                        record(i, list);
                        list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                        list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &buffer, 0);
                    });
                    if i < 4 { continue; }
                    let mut ptr = std::ptr::null_mut();
                    buffer.Map(0, None, Some(&mut ptr)).unwrap();
                    let a = ptr.cast::<u64>().read();
                    let b = ptr.cast::<u64>().add(1).read();
                    buffer.Unmap(0, None);
                    assert!(b > a && rate > 0.0);
                    let ms = (b-a) as f64 * 1000.0/rate;
                    if scene == WaterScene::Legacy {
                        println!("WATER_GPU round={round} fidelity={newer} ms={ms:.6}");
                    } else {
                        println!("WATER_R10 round={round} scene={scene:?} tiles={newer} ms={ms:.6}");
                    }
                }
            }
        }
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    water::forget();
}
