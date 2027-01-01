//! Off-screen linear HDR fixtures. No game, swap chain, upscaler or frame generation.
use super::*;

const HALF: u16 = 0x3800;
type Pixel = [u16; 4];

/// Alternate the two dispatches within a single command list. Every pass has
/// its own 64 descriptor sets. Copies, validation and CPU work are outside the timestamps.
fn measure(gpu: &Gpu, [width, height]: [u32; 2], labels: [&str; 2], mut dispatch: impl FnMut(&ID3D12GraphicsCommandList7, usize)) {
    const PAIRS: u32 = 48;
    // SAFETY: four timestamps per pair, resources live through the queue fence.
    unsafe {
        let hz = gpu.queue.GetTimestampFrequency().unwrap() as f64;
        assert!(hz > 0.0);
        let desc = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: PAIRS * 4, NodeMask: 0 };
        let mut heap: Option<ID3D12QueryHeap> = None;
        gpu.device.CreateQueryHeap(&desc, &mut heap).unwrap();
        let heap = heap.unwrap();
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_READBACK, u64::from(desc.Count) * 8, D3D12_RESOURCE_FLAG_NONE);
        gpu.run(|list| {
            for pair in 0..PAIRS {
                for i in [pair % 2, 1 - pair % 2] {
                    let at = pair * 4 + 2 * i;
                    list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at);
                    dispatch(list, i as usize);
                    list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at + 1);
                }
            }
            list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, desc.Count, &buffer, 0);
        });
        let mut ptr = std::ptr::null_mut();
        buffer.Map(0, None, Some(&mut ptr)).unwrap();
        let ticks = std::slice::from_raw_parts(ptr.cast::<u64>(), desc.Count as usize).to_vec();
        buffer.Unmap(0, None);
        for (i, label) in labels.iter().enumerate() {
            let mut times: Vec<_> = ticks.chunks_exact(4).skip(8).map(|p| p[2 * i + 1].checked_sub(p[2 * i]).unwrap()).collect();
            times.sort_unstable();
            assert!(times[0] > 0);
            let median = (times[19] + times[20]) as f64 * 500.0 / hz;
            let p90 = times[35] as f64 * 1000.0 / hz;
            println!("RCAS {width}x{height} {label} median={median:.6} ms p90={p90:.6} ms samples={}", times.len());
        }
    }
}

fn compare(gpu: &Gpu, size: [u32; 2], old: usize, timed: bool, pixel: impl Fn(u32, u32) -> Pixel) -> [Vec<Pixel>; 2] {
    compare_pair(gpu, size, [old, DAY], 0.0, timed, pixel)
}

/// Share input, RCAS strength and layout transitions. Only RAIN uses the fourth constant.
fn compare_pair(
    gpu: &Gpu, size: [u32; 2], programs: [usize; 2], rain: f32, timed: bool, pixel: impl Fn(u32, u32) -> Pixel,
) -> [Vec<Pixel>; 2] {
    compare_programs(gpu, size, programs, rain, timed, false, pixel)
}

/// When `baseline` is set, the left-hand pass uses v1.3.0 bytecode.
/// Use the same dimensions, group count, constants and transitions for both.
fn compare_programs(
    gpu: &Gpu, [width, height]: [u32; 2], programs: [usize; 2], rain: f32, timed: bool,
    baseline: bool, pixel: impl Fn(u32, u32) -> Pixel,
) -> [Vec<Pixel>; 2] {
    compare_revision(gpu, [width, height], programs, rain, timed, baseline, false, pixel)
}

/// With v20, compare the detail program with its predecessor or Quality's
/// original PEAKS pass. Both read exactly the same prebuilt FP16 surface.
fn compare_revision(
    gpu: &Gpu, [width, height]: [u32; 2], programs: [usize; 2], rain: f32, timed: bool,
    baseline: bool, v20: bool, pixel: impl Fn(u32, u32) -> Pixel,
) -> [Vec<Pixel>; 2] {
    let size = [width, height];
    let format = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let pitch = (width * 8).next_multiple_of(256);
    let len = (pitch * height) as usize;
    let mut image = vec![0u8; len];
    for y in 0..height {
        for x in 0..width {
            let at = (pitch * y + x * 8) as usize;
            for (dst, src) in image[at..at + 8].chunks_exact_mut(2).zip(pixel(x, y)) {
                dst.copy_from_slice(&src.to_le_bytes());
            }
        }
    }
    let data = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, len as u64, D3D12_RESOURCE_FLAG_NONE);
    let from = texture(&gpu.device, size, format).unwrap();
    let to = [(); 2].map(|_| texture(&gpu.device, size, format).unwrap());
    gpu.write_buffer(&data, 0, &image);
    gpu.copy_rows(&from, &data, format, size, pitch, true);
    let params = programs.map(|n| {
        let FilterWords::Compact(mut c) = constants(Kind::Rcas, 0.2, size, true) else { panic!("RCAS uses four constants") };
        if n == RAIN { c[3] = rain.to_bits(); }
        c
    });
    let mut code = programs.map(|n| PROGRAMS[n]);
    if v20 {
        assert!(!baseline && (programs[0] == programs[1] || programs[0] == PEAKS));
        code[1] = detail_code(programs[1]);
    }
    if baseline {
        code[0] = match programs[0] {
            DAY => include_bytes!("../../shaders/rcas_hdr_day12.dxbc"),
            RAIN => include_bytes!("../../shaders/rcas_hdr_rain13.dxbc"),
            _ => panic!("missing baseline"),
        };
    }
    let mut passes = code.map(|bytes| Pass::new(&gpu.device, bytes, 4, 1, 1).unwrap());
    let mut dispatch = |list: &ID3D12GraphicsCommandList7, i: usize| {
        turn(list, &from, Is::Home, Is::Read);
        turn(list, &to[i], Is::Home, Is::Written);
        passes[i].run(&gpu.device, list, &params[i], &[Some((&from, format))], &[(&to[i], format)], groups_for(Kind::Rcas, programs[i], size));
        turn(list, &to[i], Is::Written, Is::Home);
        turn(list, &from, Is::Read, Is::Home);
    };
    if timed {
        let labels = match (baseline, programs[1]) {
            (_, RAIN) if v20 && programs[0] == PEAKS => ["v30-quality", "v31-quality-wet"],
            (_, DAY) if v20 && programs[0] == PEAKS => ["v30-quality", "v31-quality-dry"],
            (_, RAIN) if v20 => ["v19-wet", "v20-wet"],
            (_, DAY) if v20 => ["v19-dry", "v20-dry"],
            (true, RAIN) => ["rain13", "rain14"],
            (true, DAY) => ["dry13", "dry14"],
            (_, RAIN) => ["day14", "rain14"],
            _ => ["wide", "day14"],
        };
        measure(gpu, size, labels, dispatch);
    } else {
        gpu.run(|list| {
            dispatch(list, 0);
            dispatch(list, 1);
        });
    }
    let result = to.map(|dst| {
        gpu.copy_rows(&dst, &data, format, size, pitch, false);
        let got = gpu.read_buffer(&data, 0, len as u64);
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let at = (pitch * y + x * 8) as usize;
                let rgba: Pixel = std::array::from_fn(|i| u16::from_le_bytes([got[at + 2 * i], got[at + 2 * i + 1]]));
                assert_eq!(got[at + 6..at + 8], image[at + 6..at + 8], "alpha at {x},{y}");
                assert!(rgba[..3].iter().all(|v| (*v & 0x7fff) < 0x7c00), "nonfinite at {x},{y}");
                pixels.push(rgba);
            }
        }
        pixels
    });
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{complaints:?}");
    result
}

#[test]
fn v12_shadow_corners_retain_straight_edges() {
    let gpu = Gpu::get().expect("D3D12 for shadow edges");
    let [old, day] = compare(&gpu, [35, 17], WIDE, false, |x, y| {
        let v = match (x, y) {
            (3..=4, 3..=4) => HALF,                          // 2x2 shadow
            (12..=15, 0..=7) => HALF,                        // straight edge on a tile boundary
            (0..=10, 8..=16) if x < y - 8 => HALF,          // diagonal staircase
            (24, 5) => 0x4800,                               // isolated highlight
            _ => ONE,
        };
        [v, v, v, ONE]
    });
    for (x, y) in [(3, 3), (3, 4), (4, 3), (4, 4), (4, 13)] {
        let (a, b) = (old[y * 35 + x][0], day[y * 35 + x][0]);
        // Each half between 0.25 and 0.5 differs by 1/4096 in linear light.
        assert!((0x3400..HALF).contains(&a) && b > a && b <= HALF, "shadow {x},{y}: {a:#x} -> {b:#x}");
        let ratio = f32::from(HALF - b) / f32::from(HALF - a);
        println!("HDR half shadow {x},{y} s=0.2 WIDE={a:#x} DAY={b:#x} overshoot ratio={ratio:.4}");
    }
    for (x, y) in [(15, 4), (16, 4), (24, 5), (23, 5), (28, 12)] {
        let i = 35 * y + x;
        assert!(old[i][0].abs_diff(day[i][0]) <= 1, "detail at {x},{y}");
    }
    assert!(day[4 * 35 + 15][0] < HALF && day[4 * 35 + 16][0] > ONE);
}

#[test]
fn v12_clamped_edges_and_finite_hdr() {
    let gpu = Gpu::get().expect("D3D12 for HDR boundaries");
    let sample = |x: u32, y: u32| {
        let v = [0x3400, HALF, ONE, 0x4200, 0x7bff, 0xfc00, 0x7e00][((x + 3 * y) % 7) as usize];
        [v, HALF, ONE, 0x3000 + (y * 35 + x) as u16]
    };
    let [_, crop] = compare(&gpu, [35, 17], WIDE, false, sample);
    let [_, padded] = compare(&gpu, [48, 24], WIDE, false, |x, y| sample(x.clamp(1, 35) - 1, y.clamp(1, 17) - 1));
    for y in 0..17 {
        for x in 0..35 {
            assert_eq!(crop[35 * y + x], padded[48 * (y + 1) + x + 1], "clamped edge at {x},{y}");
        }
    }
}

#[test]
#[ignore = "off-screen GPU timing on a quiet adapter"]
fn v12_gpu_cost() {
    let gpu = Gpu::get().expect("D3D12 for RCAS timing");
    for (size, old) in [([1920, 1080], WIDE), ([2560, 1440], PEAKS_TILE)] {
        let [a, b] = compare(&gpu, size, old, true, |x, y| {
            let v = match (x % 97, y % 67) {
                (7, 7) => 0x4800,
                (a, b) if a / 2 + b / 2 < 27 => HALF,
                (a, _) if a < 61 => ONE,
                _ => 0x3400 + ((x * 53 + y * 7) % 0x1000) as u16,
            };
            [v, v, v, ONE]
        });
        let corner = 35 * size[0] as usize + 19;
        assert_ne!(a[corner], b[corner], "the shadow corner must differ at {size:?}");
    }
}

// Neutral droplets in linear HDR, with straight edges, a thin dark line,
// bright streaks and a point reflection at the same brightness as the dry test.
const DROPS: [(u32, u32, u16); 2] = [(7, 7, 0x3400), (16, 8, 0x3666)]; // 0.25 and ~0.4

fn wet_detail(x: u32, y: u32) -> Pixel {
    let v = match (x, y) {
        (4, 3) => 0,                                // black
        (7, 7) => DROPS[0].2,
        (16, 8) => DROPS[1].2,                     // group boundary
        (7, 12) => 0x4800,                         // isolated glint
        (4..=18, 15) | (11, 1..=10) => 0x3400,   // one-pixel dark lines
        (24, 1..=15) | (20..=29, 13) => 0x4400,  // thin bright streaks
        (31..=34, _) => ONE,                      // straight step
        _ => HALF,
    };
    [v, v, v, 0x3000 + (y * 35 + x) as u16]
}

#[test]
fn v13_rain_speckles_preserve_thin_details() {
    let gpu = Gpu::get().expect("D3D12 for wet HDR detail");
    let [day, dry] = compare_pair(&gpu, [35, 17], [DAY, RAIN], 0.0, false, wet_detail);
    let [_, damp] = compare_pair(&gpu, [35, 17], [DAY, RAIN], 0.5, false, wet_detail);
    let [_, wet] = compare_pair(&gpu, [35, 17], [DAY, RAIN], 1.0, false, wet_detail);
    for i in 0..day.len() {
        let speck = DROPS.iter().any(|&(x, y, _)| i == (35 * y + x) as usize);
        for c in 0..3 {
            assert!(day[i][c].abs_diff(dry[i][c]) <= 1, "dry at {i} channel {c}");
            if !speck {
                assert!(day[i][c].abs_diff(damp[i][c]) <= 1, "damp detail at {i} channel {c}");
                assert!(day[i][c].abs_diff(wet[i][c]) <= 1, "wet detail at {i} channel {c}");
            }
        }
    }
    assert!(wet[3 * 35 + 4][..3].iter().all(|v| (*v & 0x7fff) == 0));
    let mut lifted = false;
    for (x, y, src) in DROPS {
        let i = (y * 35 + x) as usize;
        let (a, b, c) = (day[i][0], damp[i][0], wet[i][0]);
        // All positive half values from 0.25 to 0.5 are spaced by 1/4096.
        let limit = src + (HALF - src) / 3;
        assert!(a <= b + 1 && b <= c + 1 && c <= limit, "rain response at {x},{y}: {a:#x}, {b:#x}, {c:#x}");
        lifted |= a < b && b < c;
        println!("HDR drop {x},{y} input={src:#x} DAY={a:#x} RAIN(0.5)={b:#x} RAIN(1)={c:#x}");
    }
    assert!(lifted, "at least one speckle must respond gradually to rain strength");
}

#[test]
fn v13_rain_clamped_edges_and_hdr() {
    let gpu = Gpu::get().expect("D3D12 for rain boundaries");
    let sample = |x: u32, y: u32| match (x, y) {
        (0, 0) | (34, 16) | (16, 0) | (0, 8) | (34, 9) | (17, 16) => [0x3400, 0x3400, 0x3400, 0x3500],
        (12, 12) => [0x7c00, 0x7e00, 0x7bff, HALF],
        _ => wet_detail(x, y),
    };
    let [_, crop] = compare_pair(&gpu, [35, 17], [DAY, RAIN], 1.0, false, sample);
    let [_, padded] = compare_pair(&gpu, [48, 24], [DAY, RAIN], 1.0, false, |x, y| sample(x.clamp(1, 35) - 1, y.clamp(1, 17) - 1));
    for y in 0..17 {
        for x in 0..35 {
            assert_eq!(crop[35 * y + x], padded[48 * (y + 1) + x + 1], "rain edge at {x},{y}");
        }
    }
}

#[test]
#[ignore = "off-screen GPU timing on a quiet adapter"]
fn v13_gpu_cost() {
    let gpu = Gpu::get().expect("D3D12 for wet RCAS timing");
    for size in [[1920, 1080], [2560, 1440]] {
        let [a, b] = compare_pair(&gpu, size, [DAY, RAIN], 1.0, true, |x, y| {
            let v = match (x % 97, y % 67) {
                (a, b) if a < 48 && b < 48 && a % 8 == 4 && b % 8 == 4 => DROPS[((a / 8) % 2) as usize].2,
                (0..=47, 0..=47) => HALF,
                (51, 2..=48) => 0x4800,
                (a, b) if a / 2 + b / 2 < 48 => ONE,
                _ => 0x3400 + ((x * 53 + y * 7) % 0x1000) as u16,
            };
            [v, v, v, ONE]
        });
        let i = 4 * size[0] as usize + 4;
        assert!(b[i][0] > a[i][0] || b[i + 8][0] > a[i + 8][0], "no wet response at {size:?}");
    }
}

#[test]
fn v13_wet_road_small_clusters_keep_markings_and_glints() {
    let gpu = Gpu::get().expect("D3D12 for wet road clusters");
    // A group on the 16 x 8 tile seam and one inside a tile. Also a strong
    // contrast object, pale road markings, a glint and a soft linear ramp.
    let sample = |x: u32, y: u32| {
        let v = match (x, y) {
            (15..=16, 7..=8) | (4..=5, 3..=4) => 0x3666,
            (8..=9, 3..=4) => 0x2000,
            (21, 0..=16) | (29, 4) => 0x4800,
            (23..=34, 10..=16) => 0x3400 + 32 * (x - 23) as u16,
            _ => HALF,
        };
        [v, v, v, ONE]
    };
    let [base, wet] = compare_pair(&gpu, [35, 17], [DAY, RAIN], 1.0, false, sample);
    let mut count = 0;
    for y in 1..16 {
        for x in 1..34 {
            let i = (y * 35 + x) as usize;
            let (before, after) = (base[i][0], wet[i][0]);
            if sample(x, y)[0] == 0x3666 {
                count += 1;
                assert!(after > before && after > 0x3666 && after < 0x36d0, "wet cluster {x} {y}: {before:#x}->{after:#x}");
            } else if x < 22 || y < 9 || (x >= 25 && y >= 11) {
                assert!(before.abs_diff(after) <= 1, "detail at {x},{y}");
            }
        }
    }
    assert_eq!(count, 8);
    println!("HDR wet cluster across tile edge input=0x3666 DAY={:#x} RAIN={:#x}", base[7*35+15][0], wet[7*35+15][0]);
}

fn v14_pattern(x: u32, y: u32) -> Pixel {
    let v = match (x % 48, y % 24) {
        (15..=16, 7..=8) | (4..=5, 3..=4) => 0x3900, // pale spray, seam and interior
        (20..=21, 7..=8) => 0x3666,                  // dark spray
        (2, 12) => 0x3900,                           // isolated peak
        (7, 12) => 0x3666,                           // isolated valley
        (12, 12) => 0x4800,                          // glint
        (15..=16, 17..=18) => 0x4800,                // headlight
        (27, _) => 0x3900,                           // thin road marking
        (31, _) => 0x3666,                           // cable
        (x, y) if x >= 34 && x - 34 == y => 0x3900, // diagonal rain streak
        (36..=47, 17..=22) => 0x3600 + 64 * (x % 48 - 36) as u16,
        _ => HALF,
    };
    [v, v, v, 0x3000 + (y % 24 * 48 + x % 48) as u16]
}

#[test]
fn v14_bright_plumes_fade_gradually_without_blurring_lines() {
    let gpu = Gpu::get().expect("D3D12 for bright spray");
    let pair = |wet| compare_pair(&gpu, [48, 24], [DAY, RAIN], wet, false, v14_pattern);
    let [base, dry] = pair(0.0);
    let [_, damp] = pair(0.5);
    let [_, wet] = pair(1.0);
    let [prior, _] = compare_programs(&gpu, [48, 24], [RAIN; 2], 1.0, false, true, v14_pattern);
    let mut treated = 0;
    for y in 0usize..24 {
        for x in 0usize..48 {
            let at = y * 48 + x;
            let (a, b, c) = (base[at][0], damp[at][0], wet[at][0]);
            assert!(a.abs_diff(dry[at][0]) <= 1);
            match (x, y) {
                (15..=16, 7..=8) | (4..=5, 3..=4) => {
                    assert!(a > b && b > c && c < 0x3900 && c > HALF, "plume {x},{y} {a:#x}/{b:#x}/{c:#x}");
                    treated += 1;
                }
                (20..=21, 7..=8) | (7, 12) => assert!(a < b && b < c && c < HALF),
                // The two flanks of a thin diagonal are dark corners in the
                // five-tap cross. They already respond to the v1.3 rain gate.
                (33..=47, 0..=14) if x.abs_diff(y + 34) == 1 => {
                    assert!(prior[at][0].abs_diff(c) <= 1, "streak flank {x},{y}");
                }
                (36..=47, 17 | 22) if x == 36 || x == 47 => {
                    assert!(a.abs_diff(c) < 70, "ramp end at {x},{y}");
                }
                _ => assert!(a.abs_diff(c) <= 1, "detail at {x},{y} {a:#x}/{c:#x}"),
            }
        }
    }
    assert_eq!(treated, 8);
    let i = 7 * 48 + 15;
    println!("Plume 0x3900 dry={:#x} half={:#x} wet={:#x}", base[i][0], damp[i][0], wet[i][0]);
}

#[test]
fn v14_clarity_softens_only_the_boost_on_isolated_samples() {
    let gpu = Gpu::get().expect("D3D12 for image clarity");
    for program in [DAY, RAIN] {
        let [old, new] = compare_programs(&gpu, [48, 24], [program; 2], 1.0, false, true, v14_pattern);
        for (x, y) in [(12, 12), (15, 17), (27, 8), (31, 8), (40, 20), (41, 20)] {
            let i = y * 48 + x;
            assert!(old[i][0].abs_diff(new[i][0]) <= 1, "detail {x},{y}");
        }
        let p = 12 * 48 + 2;
        let v = 12 * 48 + 7;
        let b = 7 * 48 + 15;
        println!("program={program} peak={:#x}->{:#x} valley={:#x}->{:#x} plume={:#x}->{:#x}",
            old[p][0], new[p][0], old[v][0], new[v][0], old[b][0], new[b][0]);
        assert!(old[p][0] > new[p][0] && new[p][0] >= 0x3900);
        if program == DAY {
            assert!(old[v][0] < new[v][0] && new[v][0] <= 0x3666);
            assert!(old[b][0].abs_diff(new[b][0]) <= 1);
        } else {
            assert!(new[b][0] < old[b][0] && new[b][0] > HALF);
        }
    }
}

#[test]
#[ignore = "dedicated D3D12 timing, no game"]
fn v14_gpu_cost() {
    let gpu = Gpu::get().expect("D3D12 timestamps");
    for size in [[1920, 1080], [2560, 1440]] {
        for program in [DAY, RAIN] {
            let [old, new] = compare_programs(&gpu, size, [program; 2], 1.0, true, true, v14_pattern);
            let i = if program == RAIN { 7 * size[0] + 15 } else { 12 * size[0] + 2 } as usize;
            assert!(old[i][0] > new[i][0]);
        }
    }
}

#[test]
fn v20_programs_are_distinct_from_the_fallback() {
    for program in [DAY, RAIN] {
        assert_ne!(detail_code(program), PROGRAMS[program]);
        assert_eq!(&detail_code(program)[..4], b"DXBC");
    }
    assert_ne!(detail_code(DAY), detail_code(RAIN));
}

fn road20(x: u32, y: u32) -> Pixel {
    let v = match (x % 48, y % 24) {
        (15..=16, 7..=8) | (4..=5, 3..=4) => 0x3666, // contact corner on and off a tile seam
        (22, 7) => 0x3740, // small negative excursion on asphalt
        (25, 7) => 0x3850, // and its positive counterpart
        (1..=12, 14..=22) if x % 48 < y % 24 - 13 => 0x3666, // shallow stair edge
        (32, _) => 0x3900, // continuous thin marking
        (36, _) => 0x3666, // cable
        (40, 4) => 0x4800, // hard glint
        (41..=47, 10..=18) => 0x3600 + 56 * (x % 48 - 41) as u16,
        _ => HALF,
    };
    if y % 24 > 13 && (18..=29).contains(&(x % 48)) {
        // Coloured seam over denim. Both sides are constant on the Y axis.
        return if x % 48 == 23 { [0x3600, 0x3700, 0x3900, ONE] }
               else { [0x3500, 0x3600, HALF, ONE] };
    }
    [v, v, v, 0x3000 + (y % 24 * 48 + x % 48) as u16]
}

#[test]
fn v20_contact_road_and_seam() {
    let gpu = Gpu::get().expect("D3D12 for detail guard");
    for (p, wet) in [(DAY, 0.), (RAIN, 0.), (RAIN, 0.5), (RAIN, 1.)] {
        let [a, b] = compare_revision(&gpu, [48, 24], [p; 2], wet, false, false, true, road20);
        for (x,y) in [(4,3),(15,7),(16,8),(22,7),(25,7),(4,18)] {
            let at = y * 48 + x;
            let src = road20(x as u32,y as u32)[0];
            let (old,new) = (a[at][0],b[at][0]);
            println!("v20 p={p} wet={wet} x={x} y={y} src={src:#x} old={old:#x} new={new:#x}");
            if wet == 0. {
                assert!(old.abs_diff(src) > new.abs_diff(src), "extra contrast at {x},{y}");
                assert!((old.min(src)..=old.max(src)).contains(&new), "no blur at {x},{y}");
            } else {
                // In rain the existing explicit smoothing can cross the centre.
                assert!(old.min(HALF).saturating_sub(1) <= new && new <= old.max(HALF)+1);
            }
        }
        for (x,y) in [(0,0),(32,6),(36,7),(40,4),(43,14),(44,14),(23,19),(24,19),(20,21)] {
            let at = y * 48 + x;
            for c in 0..4 {
                assert!(a[at][c].abs_diff(b[at][c]) <= 1, "seam / marking / glint at {x},{y}, channel {c}");
            }
        }
        assert_eq!(b[3*48+4][0],b[7*48+15][0]);
    }
}

#[test]
#[ignore = "dedicated D3D12 timing, no game"]
fn v20_detail_gpu_cost() {
    let gpu = Gpu::get().expect("D3D12 timestamps");
    for size in [[1920,1080], [2560,1440]] {
        for p in [DAY,RAIN] {
            let [old, new] = compare_revision(&gpu, size, [p; 2], 0.5, true, false, true, road20);
            let at = (size[0] * 7 + 25) as usize;
            assert!(new[at][0] < old[at][0]);
        }
    }
}

#[test]
#[ignore = "dedicated D3D12 timing, no game"]
fn v31_quality_gpu_cost() {
    let gpu = Gpu::get().expect("D3D12 timestamps");
    for size in [[1920, 1080], [2560, 1440]] {
        for p in [DAY, RAIN] {
            let [old, new] = compare_revision(&gpu, size, [PEAKS, p], 0.5, true, false, true, road20);
            assert!(old != new, "detail filter should affect the road fixture");
            // Compare equivalent contact corners on and off a group boundary.
            assert_eq!(new[(size[0] * 3 + 4) as usize][0], new[(size[0] * 7 + 15) as usize][0]);
        }
    }
}
