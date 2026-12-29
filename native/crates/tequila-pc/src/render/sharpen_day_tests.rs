//! Off-screen linear HDR fixtures. No game, swap chain, upscaler or frame generation.
use super::*;

const HALF: u16 = 0x3800;
type Pixel = [u16; 4];

/// Alternate the two dispatches within a single command list. Every pass has
/// its own 64 descriptor sets. Copies, validation and CPU work are outside the timestamps.
fn measure(gpu: &Gpu, [width, height]: [u32; 2], mut dispatch: impl FnMut(&ID3D12GraphicsCommandList7, usize)) {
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
        for (i, label) in ["v1.1", "v1.2"].iter().enumerate() {
            let mut times: Vec<_> = ticks.chunks_exact(4).skip(8).map(|p| p[2 * i + 1].checked_sub(p[2 * i]).unwrap()).collect();
            times.sort_unstable();
            assert!(times[0] > 0);
            let median = (times[19] + times[20]) as f64 * 500.0 / hz;
            let p90 = times[35] as f64 * 1000.0 / hz;
            println!("RCAS {width}x{height} {label} median={median:.6} ms p90={p90:.6} ms samples={}", times.len());
        }
    }
}

/// The same input texture, constants and layout transitions for each version.
fn compare(gpu: &Gpu, size @ [width, height]: [u32; 2], old: usize, timed: bool, pixel: impl Fn(u32, u32) -> Pixel) -> [Vec<Pixel>; 2] {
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
    let constants = constants(Kind::Rcas, 0.2, size, true);
    let programs = [old, DAY];
    let mut passes = programs.map(|n| Pass::new(&gpu.device, PROGRAMS[n], 4, 1, 1).unwrap());
    let mut dispatch = |list: &ID3D12GraphicsCommandList7, i: usize| {
        turn(list, &from, Is::Home, Is::Read);
        turn(list, &to[i], Is::Home, Is::Written);
        passes[i].run(&gpu.device, list, &constants, &[Some((&from, format))], &[(&to[i], format)], groups_for(Kind::Rcas, programs[i], size));
        turn(list, &to[i], Is::Written, Is::Home);
        turn(list, &from, Is::Read, Is::Home);
    };
    if timed {
        measure(gpu, size, dispatch);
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
