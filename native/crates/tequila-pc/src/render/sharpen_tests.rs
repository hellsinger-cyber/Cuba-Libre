//! AMD's two programs on the card: a step gets steeper, a plain picture stays as it is.
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::testgpu::{Gpu, committed};
use super::*;

const SIZE: [u32; 2] = [32, 16];
const PITCH: u32 = 256;

#[test]
fn a_step_gets_steeper_and_a_plain_picture_stays() {
    let Some(gpu) = Gpu::get() else { return };
    // (0.25, 0.5 and 1 as halves; a step in the middle of the upper rows, all the same in the lower ones.)
    let (low, high, one) = (0x3400u16, 0x3800u16, 0x3C00u16);
    let mut all = Vec::new();
    for n in [0, 1, 2, 3, TILE] {
        let constants = constants(if n == 2 || n == 3 { Kind::Cas } else { Kind::Rcas }, 1.0, SIZE, n % 2 == 1);
        let at = made(&gpu, PROGRAMS[n], &constants, |x, y| {
            let v = if y < 8 && x >= 16 { high } else { low };
            [v, v, v, one]
        });
        // (Halves above nought are in the order of their bits; the last of them may differ by the way through [0, 1].)
        assert!(at(15, 4) + 8 < low && at(16, 4) > high + 8, "program {n}: {:#x} {:#x}", at(15, 4), at(16, 4));
        assert!(at(4, 12).abs_diff(low) <= 2 && at(24, 4).abs_diff(high) <= 2, "program {n}: {:#x} {:#x}", at(4, 12), at(24, 4));
        // (Only the picture itself: what lies past its 32 pixels in a row is nobody's.)
        all.push((0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect::<Vec<_>>());
    }
    // RCAS for light makes the same picture whether each pixel reads its neighbours or the group reads them once.
    assert_eq!(all[1], all[4]);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// What a program makes of a picture of halves, `[red, green, blue, alpha]` by the place.
fn made(gpu: &Gpu, code: &[u8], constants: &[u32], picture: impl Fn(u32, u32) -> [u16; 4]) -> impl Fn(u32, u32) -> u16 {
    let places = (0..SIZE[1]).flat_map(|y| (0..PITCH / 8).map(move |x| [x, y]));
    let bytes: Vec<u8> = places.flat_map(|[x, y]| picture(x, y)).flat_map(u16::to_le_bytes).collect();
    let upload = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&upload, 0, &bytes);
    const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let [from, to] = [(); 2].map(|_| texture(&gpu.device, SIZE, FORMAT).unwrap());
    gpu.copy_rows(&from, &upload, FORMAT, SIZE, PITCH, true);
    let mut pass = Pass::new(&gpu.device, code, constants.len() as u32, 1, 1).unwrap();
    let wide = code == PROGRAMS[WIDE] || code == detail_code(DAY) || code == detail_code(RAIN);
    gpu.run(|l| {
        turn(l, &from, Is::Home, Is::Read);
        turn(l, &to, Is::Home, Is::Written);
        pass.run(&gpu.device, l, constants, &[Some((&from, FORMAT))], &[(&to, FORMAT)], groups_for(Kind::Rcas, if wide { WIDE } else { LIGHT }, SIZE));
        turn(l, &from, Is::Read, Is::Home);
        turn(l, &to, Is::Written, Is::Home);
    });
    let back = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&to, &back, FORMAT, SIZE, PITCH, false);
    let got = gpu.read_buffer(&back, 0, bytes.len() as u64);
    move |x, y| {
        let i = (y * PITCH + 8 * x) as usize;
        u16::from_le_bytes([got[i], got[i + 1]])
    }
}

/// 1 as a half.
const ONE: u16 = 0x3C00;

/// One pixel of light 2, 4 or 16 among some of 0.5 or 1: brighter afterwards, but not twice as bright.
#[test]
fn a_bright_pixel_does_not_become_a_white_dot() {
    let Some(gpu) = Gpu::get() else { return };
    for (n, kind) in [(1, Kind::Rcas), (3, Kind::Cas)] {
        for strength in [0.2, 0.5, 1.0] {
            let constants = constants(kind, strength, SIZE, true);
            for around in [0x3800, ONE] {
                // (Twice as much is one more in a half's exponent.)
                let bright = [0x4000u16, 0x4400, 0x4C00];
                let at = made(&gpu, PROGRAMS[n], &constants, |x, y| {
                    let v = if y == 8 && x % 8 == 4 { bright[(x as usize / 8) % 3] } else { around };
                    [v, v, v, ONE]
                });
                for (i, was) in bright.into_iter().enumerate() {
                    let is = at(8 * i as u32 + 4, 8);
                    assert!(is > was && is < was + 0x400, "{kind:?} at {strength}: {was:#x} became {is:#x}");
                }
            }
        }
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// Even a much brighter diagonal cannot raise the bound of the five colour taps.
#[test]
fn hdr_cas_keeps_diagonal_light_out_of_the_highlight_limit() {
    let Some(gpu) = Gpu::get() else { return };
    let constants = constants(Kind::Cas, 1.0, SIZE, true);
    let at = made(&gpu, PROGRAMS[3], &constants, |x, y| {
        let v = match (x, y) {
            (8, 8) => ONE,
            (7, 7) => 0x4c00, // 16
            _ => 0x3400, // 0.25
        };
        [v, v, v, ONE]
    });
    assert!(at(8, 8) > ONE && at(8, 8) <= 0x3eab, "HDR CAS peak {:#x}", at(8, 8));
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// Compile the Native source and the Classic reference with Windows' HLSL compiler.
fn compiled(hdr: bool, cas: bool, tile: bool, native: bool) -> Vec<u8> {
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::core::s;
    let file = include_str!("../../../../../crates/larp-gpu/src/sharpen.rs").replace("\r\n", "\n");
    let body = file.split_once("const SHADER_BODY: &str = r#\"").unwrap().1.split_once("\"#;").unwrap().0;
    let body = if native { include_str!("../../shaders/sharpen.hlsl") } else { body };
    let text = format!("#define SHARPEN_HDR {}\n#define SHARPEN_CAS {}\n#define SHARPEN_RCAS_TILE {}\n{body}", u8::from(hdr), u8::from(cas), u8::from(tile));
    let mut code = None;
    // SAFETY: the text lives through the call, and what it makes is ours.
    unsafe {
        D3DCompile(text.as_ptr().cast(), text.len(), s!("larp"), None, None, s!("main"), s!("cs_5_1"), 0, 0, &mut code, None).unwrap();
        let code = code.unwrap();
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize()).to_vec()
    }
}

/// The reference is already rounded to FP16. Only highlights over the five-tap
/// limit may differ, and all three channels must be scaled by the same factor.
fn check_hdr_cas(input: &[u8], native: &[u16], classic: &[u16], [w, h]: [u32; 2]) {
    // The test generates only nonnegative, finite halves.
    let half = |v: u16| {
        let (e, m) = (i32::from(v >> 10), f32::from(v & 1023));
        if e == 0 { m * 2f32.powi(-24) } else { (1024.0 + m) * 2f32.powi(e - 25) }
    };
    let peak = |x, y| {
        let first = (8 * (y * w + x)) as usize;
        let rgb = &input[first..first + 6];
        rgb.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).max().unwrap()
    };
    for (i, (now, was)) in native.chunks_exact(4).zip(classic.chunks_exact(4)).enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let cross = [
            peak(x, y), peak(x.saturating_sub(1), y), peak((x + 1).min(w - 1), y),
            peak(x, y.saturating_sub(1)), peak(x, (y + 1).min(h - 1)),
        ];
        let limit = half(*cross.iter().max().unwrap()) * (5.0 / 3.0);
        let before = half(*was[..3].iter().max().unwrap());
        if before <= limit {
            assert_eq!(now, was, "unaffected CAS pixel at {x},{y}");
            continue;
        }
        assert_eq!(now[3], was[3]);
        for c in 0..3 {
            let expected = half(was[c]) * (limit / before);
            // Rounding of both FP16 samples and the reference peak.
            let tolerance = expected * 0.0015 + 2f32.powi(-24);
            assert!((half(now[c]) - expected).abs() <= tolerance, "CAS at {x},{y} channel {c}: {now:?} from {was:?}");
        }
    }
}

/// Compare with Classic on noise, slopes and hard edges, dark and bright.
#[test]
fn the_picture_is_the_classic_versions() {
    let Some(gpu) = Gpu::get() else { return };
    let (size, pitch) = ([256u32, 128], 256 * 8);
    let format = DXGI_FORMAT_R16G16B16A16_FLOAT;
    for (n, kind, hdr) in [(0, Kind::Rcas, false), (1, Kind::Rcas, true), (TILE, Kind::Rcas, true), (2, Kind::Cas, false), (3, Kind::Cas, true)] {
        let mut state = 0x9E37_79B9u32;
        let mut bytes = Vec::new();
        for y in 0..size[1] {
            for x in 0..size[0] {
                for channel in 0..4u32 {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    // Halves above nought by their bits: up to 1, and for light up to 8.
                    let (most, noise) = (if hdr { 0x4800 } else { 0x3C00 }, state >> 16);
                    let half = match (channel, y / 32) {
                        (3, _) => 0x3C00,
                        (_, 0) => noise % most,
                        (_, 1) => most * x / size[0],
                        (_, 2) => if (x / 5 + y / 3 + channel) % 2 == 0 { most } else { 0x2000 },
                        _ => most * (x + y) / 512 + noise % 64,
                    };
                    bytes.extend_from_slice(&(half as u16).to_le_bytes());
                }
            }
        }
        let upload = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        gpu.write_buffer(&upload, 0, &bytes);
        let [from, to] = [(); 2].map(|_| texture(&gpu.device, size, format).unwrap());
        gpu.copy_rows(&from, &upload, format, size, pitch, true);
        let [classic, native] = [false, true].map(|ours| compiled(hdr, kind == Kind::Cas, n == TILE, ours));
        for strength in [0.2, 0.5, 1.0] {
            let made = [PROGRAMS[n], &classic, &native].map(|program| {
                let mut pass = Pass::new(&gpu.device, program, 4, 1, 1).unwrap();
                gpu.run(|l| {
                    turn(l, &from, Is::Home, Is::Read);
                    turn(l, &to, Is::Home, Is::Written);
                    pass.run(&gpu.device, l, &constants(kind, strength, size, hdr), &[Some((&from, format))], &[(&to, format)], size.map(|s| s.div_ceil(8)));
                    turn(l, &from, Is::Read, Is::Home);
                    turn(l, &to, Is::Written, Is::Home);
                });
                let back = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
                gpu.copy_rows(&to, &back, format, size, pitch, false);
                gpu.read_buffer(&back, 0, bytes.len() as u64).chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>()
            });
            assert!(made[0] == made[2], "the embedded shader and Native source disagree for {kind:?} hdr={hdr} strength={strength}");
            let apart = made[0].iter().zip(&made[1]).map(|(a, b)| a.abs_diff(*b));
            let (most, many) = (apart.clone().max().unwrap(), apart.filter(|&d| d != 0).count());
            let changed = made[0].iter().zip(bytes.chunks_exact(2)).filter(|(a, b)| a.to_le_bytes() != **b).count();
            println!("{kind:?} program {n} hdr={hdr} strength={strength}: {many} of {} numbers differ, by {most} steps of a half at the most; {changed} were changed by it", made[0].len());
            assert!(changed > made[0].len() / 4, "it does something");
            if kind == Kind::Cas && hdr {
                check_hdr_cas(&bytes, &made[0], &made[1], size);
            } else {
                assert_eq!(many, 0, "{kind:?} hdr={hdr} strength={strength}: up to {most} steps");
            }
        }
    }
}

#[test]
fn v38_fine_step_preserves_flat_regions_in_both_daylight_programs() {
    // Use the exact embedded binary selected for Quality+ and the same
    // output group geometry. This is a synthetic HDR edge, not a game scene.
    let gpu = Gpu::get().expect("D3D12 for the Quality+ edge test");
    for (program, wet) in [(DAY, 0.0f32), (RAIN, 0.75f32)] {
        let measure = |amount: f32| {
            let words = [SIZE[0], SIZE[1], amount.to_bits(), wet.to_bits()];
            let read = made(&gpu, detail_code(program), &words, |x, y| {
                let v = if (x, y) == (4, 4) { 0x4400 } else if x < 16 { 0x3400 } else { 0x3800 };
                [v, v, v, ONE]
            });
            for y in 0..SIZE[1] {
                for x in 0..SIZE[0] {
                    assert!(read(x, y) < 0x7c00, "invalid HDR output at {x},{y}");
                }
            }
            assert!(read(4, 12).abs_diff(0x3400) <= 2 && read(24, 4).abs_diff(0x3800) <= 2);
            assert!(read(15, 8) < read(16, 8));
            [read(15, 8), read(16, 8), read(4, 4)]
        };
        let base = measure(0.3);
        let fine = measure(0.35);
        let upper = measure(0.4);
        // Keep 0.30 as the reference profile. The optional intermediate
        // control must stay between the two pre-existing filter responses.
        let peak_delta = fine[2].abs_diff(base[2]);
        println!("v38 HDR RCAS program={program} FP16 edge and highlight bits: 0.30={base:?} 0.35={fine:?} 0.40={upper:?} peak_delta={peak_delta} within_two_steps={}", peak_delta <= 2);
        assert_eq!(measure(0.3), base);
        assert!(base[0] >= fine[0] && fine[0] >= upper[0]);
        assert!(base[1] <= fine[1] && fine[1] <= upper[1]);
        assert!(base[0] != fine[0] || base[1] != fine[1]);
        assert!((base[2].min(upper[2])..=base[2].max(upper[2])).contains(&fine[2]));
        assert!(base[2] >= 0x4400 && upper[2] < 0x4800);
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

#[test]
fn v38_inline_words_preserve_all_three_layouts_and_fine_step() {
    for size in [[1920, 1080], [2560, 1440]] {
        for amount in [0.0, 0.2, 0.3, 0.35, 0.4, 1.0] {
            for hdr in [false, true] {
                for kind in [Kind::Rcas, Kind::Cas] {
                    let words = constants(kind, amount, size, hdr);
                    assert_eq!(&*words, &[size[0], size[1], amount.to_bits(), 0]);
                }
                let nis = constants(Kind::Nis, amount, size, hdr);
                assert_eq!(&*nis, &of_nis(amount, size, hdr));
            }
        }
    }
}

#[test]
fn a_strength_is_what_each_program_takes_for_it() {
    assert_eq!([Kind::Rcas, Kind::Cas].map(|kind| constants(kind, 0.5, SIZE, false).to_vec()), [(); 2].map(|_| vec![32, 16, 0.5f32.to_bits(), 0]));
    assert_eq!([(Kind::Rcas, true, true), (Kind::Rcas, false, true), (Kind::Cas, true, true), (Kind::Rcas, true, false)].map(|(k, h, t)| which(k, h, t)), [TILE, 0, 3, 1]);
    let nis = of_nis(0.5, SIZE, false);
    assert_eq!((f32::from_bits(nis[8]), &nis[18..]), (0.4, &[0, 0, 32, 16, 0, 0, 31, 15, 0, 0][..]));
}

#[test]
fn private_r5_isolated_highlights_keep_their_light_without_extra_edge_blur() {
    let gpu = Gpu::get().expect("D3D12 for Private R5");
    for amount in [0.2, 0.5, 1.0] {
        let c = constants(Kind::Rcas, amount, SIZE, true);
        let sample = |x: u32, y: u32| {
            let v = if (x == 8 && y == 8) || x >= 16 { 0x4400 } else { ONE };
            [v, v, v, ONE]
        };
        let old = made(&gpu, PROGRAMS[1], &c, sample);
        let new = made(&gpu, PROGRAMS[PEAKS], &c, sample);
        println!("RCAS {amount}: peak 0x4400, R4 {:#x}, R5 {:#x}", old(8,8), new(8,8));
        assert!(new(8,8) >= 0x43ff && new(8,8) < old(8,8));
        for x in [2, 14, 15, 16, 17, 26] {
            assert!(new(x,6).abs_diff(old(x,6)) <= 1, "step at {x}");
        }
    }
    assert!(gpu.complaints().is_empty());
}

#[test]
fn private_r12_rcas_uses_actual_dimensions_and_keeps_native_dlaa() {
    let qhd = [2560, 1440];
    assert!(may_tile([1968, 1104], qhd, 2));
    assert!(may_tile([1920, 1080], [1920, 1080], 5));
    assert!(!may_tile(qhd, qhd, 5));
    assert!(!may_tile([1968, 1104], qhd, 5));
    assert!(!may_tile([1968, 1104], [1920, 1080], 2));
    assert!(!may_tile([1712, 960], qhd, 2));
    assert!(!may_tile([1920, 1072], [1920, 1080], 2));
    for normal in 0..=PEAKS {
        assert_eq!(private_program(normal, qhd, true, true, true), if normal == PEAKS { PEAKS_TILE } else { normal });
        assert_eq!(private_program(normal, qhd, false, true, true), normal);
        assert_eq!(private_program(normal, qhd, true, false, true), normal);
        assert_eq!(private_program(normal, qhd, true, true, false), normal);
    }
}

#[test]
fn private_r8_rcas_only_changes_guarded_nvidia_1080p_dlaa() {
    let size = [1920, 1080];
    for normal in 0..=PEAKS {
        assert_eq!(private_program(normal, size, true, true, true), if normal == PEAKS { PEAKS_TILE } else { normal });
        for (output, dlaa, nvidia, enabled) in [
            ([3840, 2160], true, true, true), (size, false, true, true), (size, true, false, true), (size, true, true, false)
        ] {
            assert_eq!(private_program(normal, output, dlaa, nvidia, enabled), normal);
        }
    }
}

/// Compare the embedded R7 and R8 programs, including all four channels and the edges of partial groups.
#[test]
fn private_r8_rcas_matches_r7_and_times_1080p() {
    let gpu = Gpu::get().expect("D3D12 for Private R21");
    let format = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let mut passes = [PEAKS, PEAKS_TILE].map(|n| Pass::new(&gpu.device, PROGRAMS[n], 4, 1, 1).unwrap());
    for size @ [width, height] in [[1u32, 1], [1, 17], [13, 7], [31, 25], [1920, 1080], [2560, 1440]] {
        let pitch = (width * 8).next_multiple_of(256);
        let len = u64::from(pitch * height);
        let data = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, len, D3D12_RESOURCE_FLAG_NONE);
        let [from, old, new] = [(); 3].map(|_| texture(&gpu.device, size, format).unwrap());
        let mut bytes = vec![0u8; len as usize];
        let mut state = 0x9e37_79b9u32;
        for y in 0..height {
            for x in 0..width {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (state >> 16) as u16;
                let pixel = match (x + 5 * y) % 31 {
                    0 => [0x7bff, 0x7c00, 0x7e00, ONE], // maximum, infinity and NaN
                    1 => [0, 0x8001, 0xbc00, 0],
                    2 => [0x4400, 0x4800, 0x5000, ONE],
                    _ => [noise % 0x4900, noise.rotate_left(5) % 0x4900, noise.rotate_left(10) % 0x4900, noise % ONE],
                };
                let i = (y * pitch + 8 * x) as usize;
                for (pair, half) in bytes[i..i + 8].chunks_exact_mut(2).zip(pixel) {
                    pair.copy_from_slice(&half.to_le_bytes());
                }
            }
        }
        gpu.write_buffer(&data, 0, &bytes);
        gpu.copy_rows(&from, &data, format, size, pitch, true);
        let dispatch = |list: &ID3D12GraphicsCommandList7, pass: &mut Pass, to: &ID3D12Resource, c: &[u32]| {
            turn(list, &from, Is::Home, Is::Read);
            turn(list, to, Is::Home, Is::Written);
            pass.run(&gpu.device, list, c, &[Some((&from, format))], &[(to, format)], size.map(|s| s.div_ceil(8)));
            turn(list, to, Is::Written, Is::Home);
            turn(list, &from, Is::Read, Is::Home);
        };
        for strength in [0.2, 0.5, 1.0] {
            let c = constants(Kind::Rcas, strength, size, true);
            let [a, b] = [0, 1].map(|i| {
                let to = [&old, &new][i];
                gpu.run(|list| dispatch(list, &mut passes[i], to, &c));
                gpu.copy_rows(to, &data, format, size, pitch, false);
                gpu.read_buffer(&data, 0, len)
            });
            let first = a.iter().zip(&b).position(|(a, b)| a != b);
            assert!(first.is_none(), "RCAS {size:?} at {strength}, first different byte {first:?}");
            assert!(a != bytes, "the pass must write output");
        }
        if size != [1920, 1080] {
            continue;
        }
        // Alternate AB/BA in one list to avoid CPU timing and queue wake-up costs.
        // 48 dispatches per pass fit its 64 sets of descriptors without wrapping into live ones.
        const PAIRS: u32 = 48;
        let c = constants(Kind::Rcas, 0.2, size, true);
        // SAFETY: four timestamps per pair, both resources live until the list's fence signals.
        unsafe {
            let rate = gpu.queue.GetTimestampFrequency().unwrap() as f64;
            let mut heap: Option<ID3D12QueryHeap> = None;
            let desc = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: PAIRS * 4, NodeMask: 0 };
            gpu.device.CreateQueryHeap(&desc, &mut heap).unwrap();
            let heap = heap.unwrap();
            let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_READBACK, u64::from(desc.Count) * 8, D3D12_RESOURCE_FLAG_NONE);
            gpu.run(|list| {
                for pair in 0..PAIRS {
                    for i in [pair % 2, 1 - pair % 2] {
                        let at = pair * 4 + 2 * i;
                        list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at);
                        dispatch(list, &mut passes[i as usize], [&old, &new][i as usize], &c);
                        list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at + 1);
                    }
                }
                list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, desc.Count, &buffer, 0);
            });
            let mut ptr = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut ptr)).unwrap();
            let ticks = std::slice::from_raw_parts(ptr.cast::<u64>(), desc.Count as usize).to_vec();
            buffer.Unmap(0, None);
            for i in [0, 1] {
                let mut times: Vec<_> = ticks.chunks_exact(4).skip(8).map(|p| p[2 * i + 1] - p[2 * i]).collect();
                times.sort_unstable();
                assert!(times[0] > 0 && rate > 0.0);
                let median = (times[19] + times[20]) as f64 * 500.0 / rate;
                println!("RCAS 1920x1080 R{} median={median:.6} ms, {} GPU samples", 7 + i, times.len());
            }
        }
    }
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{complaints:?}");
}

#[test]
fn r18_wide_smooth_keeps_the_high_path_and_respects_both_controls() {
    for profile in [None, Some("r15"), Some("other")] {
        assert!(!wide_light(profile, true, true));
    }
    for enabled in [false, true] {
        for smooth in [false, true] {
            assert_eq!(wide_light(Some("high"), enabled, smooth), enabled);
            assert_eq!(wide_light(Some("smooth"), enabled, smooth), enabled && smooth);
        }
    }
}

#[test]
fn v12_daylight_only_for_supported_ultra_quality_and_preserves_old_routes() {
    for (input, output, old) in [([1472, 832], [1920, 1080], Route::Light), ([1968, 1104], [2560, 1440], Route::Tiled)] {
        assert_eq!(fidelity_route(input, output, 2, true, true, false), Route::Day);
        assert_eq!(fidelity_route(input, output, 2, true, false, false), old);
        assert_eq!(original_route(Route::Day, output), old);
        assert_eq!(fidelity_route(input, output, 2, false, true, false), select_route(input, output, 2, false));
        assert_eq!(fidelity_route(output, output, 5, true, true, false), select_route(output, output, 5, true));
        assert_eq!(fidelity_route([input[0] - 8, input[1]], output, 2, true, true, false), Route::Ordinary);
        assert_eq!(fidelity_route(input, output, 1, true, true, false), Route::Ordinary);
    }
    assert_eq!(groups_for(Kind::Rcas, DAY, [2560, 1440]), [160, 180]);
    assert_eq!(groups_for(Kind::Rcas, DAY, [1920, 1080]), [120, 135]);
}

#[test]
fn v36_quality_plus_daylight_uses_the_same_guarded_output_path() {
    let (render, output) = ([1360, 768], [1920, 1080]);
    let route = fidelity_route(render, output, 2, true, true, true);
    assert_eq!(route, Route::QualityPlusDay);
    assert_eq!(original_route(route, output), Route::Ordinary);
    assert_eq!(fidelity_route(render, output, 2, false, true, true), Route::Ordinary);
    assert_eq!(fidelity_route(render, output, 2, true, false, true), Route::Ordinary);
    assert_eq!(fidelity_route(render, output, 2, true, true, false), Route::Ordinary);
    assert_eq!(fidelity_route(render, output, 1, true, true, true), Route::Ordinary);
    assert_eq!(fidelity_route(render, [2560, 1440], 2, true, true, true), Route::Ordinary);
    assert_eq!(fidelity_route([1360, 752], output, 2, true, true, true), Route::Ordinary);
}

#[test]
fn v31_quality_daylight_preserves_opt_out_fallback_and_other_modes() {
    for (input, output, ultra) in [
        ([1280, 720], [1920, 1080], [1472, 832]),
        ([1712, 960], [2560, 1440], [1968, 1104]),
    ] {
        for enabled in [false, true] {
            for light in [false, true] {
                for day in [false, true] {
                    let route = fidelity_route(input, output, 2, light, day, enabled);
                    let wanted = if light && day && enabled { Route::QualityDay } else { Route::Ordinary };
                    assert_eq!(route, wanted);
                    assert_eq!(original_route(route, output), Route::Ordinary);
                }
            }
            assert_eq!(fidelity_route(ultra, output, 2, true, true, enabled), Route::Day);
            assert_eq!(fidelity_route(output, output, 5, true, true, enabled), select_route(output, output, 5, true));
        }
        for mode in [0, 1, 3, 4, 5] {
            assert_eq!(fidelity_route(input, output, mode, true, true, true), Route::Ordinary);
        }
        for irregular in [[input[0] - 8, input[1]], [input[0], input[1] - 8]] {
            assert_eq!(fidelity_route(irregular, output, 2, true, true, true), Route::Ordinary);
        }
    }
    assert_eq!(fidelity_route([1280, 720], [2560, 1440], 2, true, true, true), Route::Ordinary);
    assert_eq!(fidelity_route([1712, 960], [1920, 1080], 2, true, true, true), Route::Ordinary);
}

#[path = "sharpen_day_tests.rs"]
mod daylight;

#[test]
fn r17_only_wide_light_uses_16_by_8_groups() {
    assert_eq!(groups_for(Kind::Rcas, WIDE, [1920, 1080]), [120, 135]);
    assert_eq!(groups_for(Kind::Rcas, WIDE, [1919, 1079]), [120, 135]);
    assert_eq!(groups_for(Kind::Rcas, LIGHT, [1920, 1080]), [240, 135]);
    assert_eq!(groups_for(Kind::Rcas, PEAKS_TILE, [1920, 1080]), [240, 135]);
}

#[test]
fn r16_route_is_exact_and_keeps_dlaa_and_qhd() {
    let hd = [1920, 1080];
    let uq = [1472, 832];
    for light in [false, true] {
        assert_eq!(select_route(uq, hd, 2, light), if light { Route::Light } else { Route::Ordinary });
        assert_eq!(select_route(hd, hd, 5, light), Route::Tiled);
        assert_eq!(select_route([1968, 1104], [2560, 1440], 2, light), Route::Tiled);
        assert_eq!(select_route([1280, 720], hd, 2, light), Route::Ordinary);
        assert_eq!(select_route(uq, hd, 5, light), Route::Ordinary);
        assert_eq!(select_route(uq, [2560, 1440], 2, light), Route::Ordinary);
    }
}

#[test]
fn r16_hdr_shadow_and_lamp_boundaries_keep_detail() {
    let gpu = Gpu::get().expect("D3D12 for R16 filter");
    for amount in [0.2, 0.5, 1.0] {
        let c = constants(Kind::Rcas, amount, SIZE, true);
        let sample = |x: u32, y: u32| {
            let v = match (x, y) {
                (4, 4) => 0x3000,                       // 1/8 in 1/2
                (0..=7, _) => 0x3800,
                (8..=15, _) => 0x2c00,                  // 1/16 at a strong edge
                (16..=23, _) => 0x4800,                 // lamp, 8
                (24..=27, _) => 0x3800,                 // ordinary midtone edge
                _ => ONE,
            };
            [v, v, v, ONE]
        };
        let old = made(&gpu, PROGRAMS[PEAKS], &c, sample);
        let new = made(&gpu, PROGRAMS[LIGHT], &c, sample);
        let wide = made(&gpu, PROGRAMS[WIDE], &c, sample);
        for y in 0..SIZE[1] {
            for x in 0..SIZE[0] {
                assert_eq!(new(x, y), wide(x, y), "light at {x},{y} strength {amount}");
            }
        }
        for (x, y, input) in [(4, 4, 0x3000), (15, 8, 0x2c00), (16, 8, 0x4800)] {
            println!("HDR {amount} x={x} input={input:#x} old={:#x} new={:#x}", old(x, y), new(x, y));
            assert!(new(x, y).abs_diff(input) < old(x, y).abs_diff(input));
            assert!((old(x, y).min(input)..=old(x, y).max(input)).contains(&new(x, y)));
        }
        for x in [0, 5, 10, 20, 26, 27, 28, 31] {
            assert!(new(x, 8).abs_diff(old(x, 8)) <= 1, "flat or midtone at {x}");
        }
    }
    assert!(gpu.complaints().is_empty());
}

#[test]
fn v13_wet_route_respects_rain_and_fallbacks() {
    for old in [1, PEAKS, PEAKS_TILE, LIGHT, WIDE] {
        assert_eq!(wet_program(old, 0.75, true), (old, 0.0));
    }
    for dry in [0.0, -0.5, f32::NAN, f32::INFINITY] {
        assert_eq!(wet_program(DAY, dry, true), (DAY, 0.0));
    }
    assert_eq!(wet_program(DAY, 0.75, false), (DAY, 0.0));
    assert_eq!(wet_program(DAY, 0.75, true), (RAIN, 0.75));
    assert_eq!(wet_program(DAY, 1.1, true), (RAIN, 1.0));
    for size in [[1920, 1080], [2560, 1440], [35, 17]] {
        assert_eq!(groups_for(Kind::Rcas, RAIN, size), groups_for(Kind::Rcas, DAY, size));
    }
}
