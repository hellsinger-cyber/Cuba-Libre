// SPDX-License-Identifier: GPL-3.0-or-later
//! Exercise file-handle churn without opening a game, profile, or player cache.

use super::{Region, direct, test_direct_open};
use crate::render::testgpu::{Gpu, committed};
use std::{fs, path::PathBuf, time::SystemTime};
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};

const COUNT: usize = 96;
const WIDTH: u32 = 64;
const HEIGHT: u32 = 32;
const PITCH: u32 = WIDTH * 4;
const RAW: u32 = PITCH * HEIGHT;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        for i in 0..COUNT {
            let _ = fs::remove_file(self.0.join(format!("segment-{i}.data")));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn destination(device: &ID3D12Device) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(WIDTH),
        Height: HEIGHT,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        ..Default::default()
    };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: the device owns a plain 2D texture in COMMON for one DS write.
    unsafe {
        device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut resource,
        )
    }
    .expect("create texture");
    resource.expect("texture")
}

#[test]
#[ignore = "needs DirectStorage 1.4 (LARP_PC_DSTORAGE_DIR) and a GPU"]
fn hf2_dstorage_many_segments_before_close() {
    let gpu = Gpu::get().expect("a D3D12 device");
    let codec = direct::codec().expect("GDeflate codec");
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let folder = std::env::temp_dir().join(format!("cuba-hf2-ds-{}-{stamp}", std::process::id()));
    fs::create_dir(&folder).expect("new isolated test directory");
    let scratch = Scratch(folder);
    let mut inputs = Vec::new();
    for i in 0..COUNT {
        // Distinct content makes a successful read of the wrong file observable.
        let pixels: Vec<u8> = (0..RAW).map(|p| ((p ^ (p >> 5)) + i as u32) as u8).collect();
        let payload = codec.pack(&pixels);
        assert!(!payload.is_empty());
        let path = scratch.0.join(format!("segment-{i}.data"));
        fs::write(&path, &payload).expect("write synthetic segment");
        let region = Region { file: 0, offset: 0, stored: payload.len() as u32, raw: RAW };
        inputs.push((path, region, pixels));
    }
    let textures: Vec<_> = (0..2 * COUNT).map(|_| destination(&gpu.device)).collect();
    let wire = test_direct_open(&gpu.device).expect("DirectStorage queue");
    // Each batch exceeds the old 64-file LRU before its first Submit.
    // No CPU wait separates the two batches. All destinations are distinct
    // and stay alive until after both their GPU writes and the readbacks.
    for batch in 0..2 {
        for i in 0..COUNT {
            let (path, region, _) = &inputs[i];
            wire.request(path, *region, &textures[batch * COUNT + i], 0).expect("enqueue segment");
        }
        wire.close(batch as u32, batch as u64 + 1);
    }
    wire.wait(2);
    assert_eq!(wire.reached(), 2, "both batches must finish on a live device");
    for batch in 0..2 {
        let hr = wire.status(batch);
        assert_eq!(hr, 0, "DirectStorage batch {batch} failed with {hr:#010x}");
    }
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_READBACK, u64::from(RAW), D3D12_RESOURCE_FLAG_NONE);
    for (i, texture) in textures.iter().enumerate() {
        gpu.copy_rows(texture, &buffer, DXGI_FORMAT_R8G8B8A8_UNORM, [WIDTH, HEIGHT], PITCH, false);
        // SAFETY: copy_rows has waited for this copy. The mapped range is
        // exactly RAW bytes because each RGBA row is already 256 bytes.
        let mismatch = unsafe {
            let mut mapped = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut mapped)).expect("map readback");
            let bytes = std::slice::from_raw_parts(mapped.cast::<u8>(), RAW as usize);
            let mismatch = bytes.iter().zip(&inputs[i % COUNT].2).position(|(a, b)| a != b);
            buffer.Unmap(0, None);
            mismatch
        };
        assert_eq!(mismatch, None, "GPU data mismatch in texture {i}");
    }
    println!("HF2 DirectStorage: {COUNT} files, 2 batches, {} verified bytes", textures.len() * RAW as usize);
}
