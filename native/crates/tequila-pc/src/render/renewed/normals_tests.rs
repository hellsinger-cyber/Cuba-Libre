// GPU fixture adapted from aa-stdioh, Tequila PR #154, GPL-3.0-or-later.
use super::*;
use windows::Win32::Graphics::Direct3D12::*;
use crate::render::{pack::tests::real, pipelines::tests::compiled, rays, testgpu::{Gpu,committed}};
use std::sync::Arc;

#[test]
fn hf6_normals_contract() {
    assert!(proof_off(None) && proof_off(Some(" 0 ")));
    assert!(!proof_off(Some("1")) && !proof_off(Some("08e50a381bf0a55d+381ef16494cc782d")));
    assert!(READ.is_sorted_by_key(|r| r.0));
    for (hash, old, new) in READ {
        assert!(compatible(old,new), "{hash:016x}");
        assert_ne!(&old[4..20], &new[4..20]);
        assert!(!compatible(&[],new));
        assert!(reader(hash ^ 1).is_none());
        assert_eq!(reader(hash),Some(new));
    }
}

#[test]
#[ignore = "requires the local unmodified HF5 RT pack and a D3D12 hardware device"]
fn hf6_real_readers() {
    let gpu = Gpu::get().expect("GPU required");
    let mut p = Pack::open(&real()).unwrap();
    assert!(matching(&p));
    p.hf6_normals = true;
    for (hash, _, new) in READ {
        let c = p.program(hash, Stage::Compute).unwrap().code;
        assert_eq!(&*c,new);
        assert!(p.alternate(hash,Stage::Compute,&c).is_none());
    }
    let pipes = Pipelines::new(&gpu.device, Arc::new(p), 2).unwrap();
    assert!(preflight(&pipes));
    assert_eq!(pipes.stats().failed,0);
    assert_eq!(pipes.stats().made,6);
    println!("HF6 GPU accepted all six RT readers");
}

#[test]
#[ignore = "explicit title override disallows the compact side copy"]
fn hf6_real_refuse() {
    let p = Pack::open(&real()).unwrap();
    assert!(!matching(&p));
}

/// What a program sees of every triangle: its place (or none) and the direction its corners give, worked out as the six do.
const LOOKS: &str = concat!(
    "#define RT_NONE 4294967295u
    RWByteAddressBuffer rt_pool : register(u254, space1);
    RWByteAddressBuffer o : register(u0);
    cbuffer C : register(b0) { uint copy; };
    ",
    include_str!("../../../shaders/programs/kept_normals.hlsli"),
    "
    float3 unit(float3 v) { return v * rsqrt(dot(v, v)); }
    [RootSignature(\"RootConstants(num32BitConstants = 1, b0), UAV(u254, space = 1), UAV(u0)\")]
    [numthreads(64, 1, 1)] void main(uint n : SV_DispatchThreadID) {
        uint at = kept_triangle(copy, n / 512, n % 512);
        float3 d = 0;
        if (at != RT_NONE) {
            float3 a = kept_corner(at, 0);
            d = unit(cross(unit(kept_corner(at, 1) - a), unit(kept_corner(at, 2) - a)));
        }
        o.Store4(16 * n, uint4(at != RT_NONE, asuint(d)));
    }"
);

/// Two geometries, turned and moved, are kept in both forms; a program must see the same triangles facing the same way.
#[test]
fn hf6_directions_match_corners() {
    let gpu = Gpu::get().expect("HF6 needs D3D12 for comparison");
    let looks = compiled("cs_6_6", LOOKS).expect("DXC required for HF6 probe");
    let mut seed = 0x1234_5678u32;
    let mut random = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
    };
    // Triangles from a few millimetres to metres, some flat along an axis, metres away from the middle; numbers of 16 bits.
    const ALL: [u32; 2] = [301, 512];
    let count: u32 = ALL.iter().sum();
    let mut corners = Vec::new();
    for t in 0..count {
        let size = [0.004, 0.1, 3.0][t as usize % 3];
        let middle = [random() * 20.0, random() * 20.0, random() * 20.0];
        for _ in 0..3 {
            let mut p = middle.map(|m| m + size * random());
            if t % 7 < 3 {
                p[t as usize % 7] = middle[t as usize % 7];
            }
            corners.push(p);
        }
    }
    let numbers: Vec<u16> = (0..3 * count as u16).collect();
    let source: Vec<u8> = corners.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
    let (split, numbers) = (source.len() as u64, numbers.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>());
    let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, split + numbers.len().next_multiple_of(4) as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&from, 0, &[&source[..], &numbers, &[0; 2][..numbers.len() % 4]].concat());
    let (sin, cos) = 0.7f32.sin_cos();
    let rows = [[cos, -sin, 0.0, 5.0, sin, cos, 0.0, -3.0, 0.0, 0.0, 1.0, 2.0], [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 9.0, 0.0, 1.0, 0.0, 0.0]];

    const PLACE: u32 = 256;
    let seen = [include_bytes!("../../../shaders/rays_positions.dxil").as_slice(), WRITES].map(|writes| {
        let pool = rays::own_buffer(&gpu.device, 1 << 16).unwrap();
        let out = rays::own_buffer(&gpu.device, 1 << 16).unwrap();
        gpu.write_buffer(&pool, 0, &[0xcd; 1 << 16]);
        // SAFETY: each program has its root signature; what it reads and writes lives until it has run.
        unsafe {
            let [(a, writes), (b, looks)] = [writes, &looks].map(|code| {
                let signature: ID3D12RootSignature = gpu.device.CreateRootSignature(0, code).unwrap();
                let program = {
                    let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                        pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                        ..Default::default()
                    };
                    let found = gpu.device.CreateComputePipelineState::<ID3D12PipelineState>(&desc);
                    std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
                    found.unwrap()
                };
                (signature, program)
            });
            gpu.run(|list| {
                list.SetComputeRootSignature(&a);
                list.SetPipelineState(&writes);
                let mut first = 0;
                for (g, here) in ALL.into_iter().enumerate() {
                    let mut words = [0u32; 24];
                    words[..12].copy_from_slice(&rows[g].map(f32::to_bits));
                    words[12..].copy_from_slice(&[here, first, g as u32, 2, 6, 12, 0, 3 * count, 2, 6 * first, PLACE, count]);
                    list.SetComputeRoot32BitConstants(0, 24, words.as_ptr().cast(), 0);
                    list.SetComputeRootShaderResourceView(1, from.GetGPUVirtualAddress());
                    list.SetComputeRootShaderResourceView(2, from.GetGPUVirtualAddress() + split);
                    list.SetComputeRootUnorderedAccessView(3, pool.GetGPUVirtualAddress());
                    list.SetComputeRootUnorderedAccessView(4, out.GetGPUVirtualAddress());
                    list.Dispatch(here.div_ceil(64), 1, 1);
                    first += here;
                }
            });
            gpu.run(|list| {
                list.SetComputeRootSignature(&b);
                list.SetPipelineState(&looks);
                list.SetComputeRoot32BitConstants(0, 1, (&PLACE as *const u32).cast(), 0);
                list.SetComputeRootUnorderedAccessView(1, pool.GetGPUVirtualAddress());
                list.SetComputeRootUnorderedAccessView(2, out.GetGPUVirtualAddress());
                // (A third geometry, which there is not.)
                list.Dispatch(3 * 512 / 64, 1, 1);
            });
        }
        let kept = gpu.read_buffer(&pool, 0, 1 << 16);
        // Nothing behind the last triangle is touched.
        let each = if kept[PLACE as usize + 3] & 0x80 != 0 { 8 } else { 36 };
        assert_eq!(each, if writes == WRITES {8} else {36});
        let end = PLACE as usize + 4 * 4 + each * count as usize;
        assert!(kept[end..].iter().all(|&b| b == 0xcd) && kept[..PLACE as usize].iter().all(|&b| b == 0xcd), "{each} bytes a triangle");
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
        gpu.read_buffer(&out, 0, 16 * 3 * 512).chunks_exact(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect::<Vec<_>>()
    });
    let mut most = 0f32;
    for n in 0..3 * 512usize {
        let [a, b] = [0, 1].map(|form: usize| &seen[form][4 * n..4 * n + 4]);
        let there = ALL.get(n / 512).is_some_and(|&here| n % 512 < here as usize);
        assert_eq!([a[0], b[0]], [u32::from(there); 2], "triangle {n}");
        if there {
            let apart = (1..4).map(|i| (f32::from_bits(a[i]) - f32::from_bits(b[i])).powi(2)).sum::<f32>().sqrt();
            assert!(apart.is_finite(), "triangle {n}");
            most = most.max(apart);
        }
    }
    println!("HF6 GPU compared 813 triangles, directions at most {most:e} apart");
    assert!(most < 2e-6, "{most:e}");
}
