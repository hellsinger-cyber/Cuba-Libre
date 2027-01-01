# Build Cuba Libre v4.1.0 Stability on Windows

For the ready-to-run Windows package, follow [INSTALL.md](INSTALL.md). These steps are for developers rebuilding from the v4.1.0 source.

## Tools

Use 64-bit Windows, Visual Studio C++ Build Tools with the MSVC x64 toolchain, Windows SDK with `rc.exe` and `dxc.exe`, rustup, and Node.js 22.12 or newer with npm. Install Rust 1.98.1 and the `x86_64-pc-windows-msvc` target listed in `rust-toolchain.toml`. Use a short local path. Keep line endings intact, especially under `shaders` and the shader crates. Use a clean checkout, since npm ci replaces its local dependency directory.

## Build from the repository root

Open a Developer PowerShell for Visual Studio. Choose a **new output directory outside this repository**. The build downloads Rust and npm dependencies as needed. The runtime helper requests Microsoft Direct3D 12 Agility, Intel XeSS and SDL3 from their respective publishers. It checks the hashes in the scripts and the release manifest. No game installation, account, profile, access token or previous Cuba Libre installation is required.

```powershell
powershell.exe -NoProfile -File .\scripts\Build-Windows.ps1 -OutputDirectory C:\Builds\CubaLibre-410
```

With a full local npm and Cargo dependency cache and the matching runtime files, the offline equivalent is

```powershell
powershell.exe -NoProfile -File .\scripts\Build-Windows.ps1 -OutputDirectory C:\Builds\CubaLibre-410-offline -RuntimeSource C:\Runtimes\CubaLibre -Offline
```

`-RuntimeSource` must contain the relative filenames and SHA-256 values in `packaging/runtimes.json`. A clean release's `Play` directory is a valid source. The build reads only the listed files. Use `-Jobs 2` to limit parallel compilation. If your SDK is installed elsewhere, set `DXC` to the full path of its x64 compiler.

## What the script does

1. Compiles the TypeScript frontend and uses its local assets.
2. Builds the Native library and bootstrap, then the x86-64-v3 host with `native-pack`. The host embeds the matching Native files, the Agility core and a pipeline descriptor list. The compressed input in `packaging` contains program identifiers and state descriptions. It is independent of the player's hardware and contains no compiled driver cache.
3. Runs targeted launcher tests in temporary directories, then builds the Tauri launcher. Each invocation generates a shared build ID for its binaries. Do not mix builds.
4. Runs `scripts/package-windows.cjs`. Its manifests restrict the package to the selected runtime, replacement shader and notice files. It validates embedded content and emits `FILES.sha256`. The final folder is `Cuba-Libre-v4.1.0` under the requested output location. The public entry point is `Cuba Libre.exe`.

The script does not launch a game, create a release on GitHub, sign an application or upload anything. Builds use the locked dependencies in all three Rust workspaces and the launcher npm lockfile. A different build ID, SDK or toolchain can produce different binary hashes.

## Project map

- `launcher/src` and `launcher/src-tauri` implement the UI, runtime verification and portable profile setup.
- `launcher/brand` contains the wordmark and coastal artwork generators. Generated images are checked in. Regeneration is optional and uses Playwright with Chromium.
- `apps/larp`, `crates` and `native` contain the compatibility host and rendering code. Internal names such as `tequila.exe` are part of the existing runtime contract.
- Native uses a locally generated render.pack. Build-time Classic replacements stay out of the Windows archive. The optional indirect-light variant in native/crates/tequila-pc/shaders/programs is built with dxc -T cs_6_6 -E main -HV 2021 -O3 -Qstrip_reflect -Qstrip_debug -Gis -Fo 34fb51b8a0312e82.dxil 34fb51b8a0312e82.compute.hlsl.
- Historical documentation under `docs` and `native/docs` describes upstream versions. Follow this file for the Cuba Libre build.

## Automotive Fidelity

The Native build embeds the checked-in variant under `native/crates/tequila-pc/shaders/paint/`. The shipped shader replacement directory stays unchanged. From the repository root with Windows SDK 10.0.26100.0 DXC available, run `node scripts/build-paint.cjs --check` to verify the original and the variant. Omit `--check` only when intentionally regenerating the embedded DXIL.

The script inserts the dry base-lobe test and the eight phases in the existing material program. The renderer checks the exact source digest and bindings for the ordinary program. It can reuse a previous cache inventory only as a candidate. The new pipeline has its own bytecode key. The in-game log records selection as `dry car paint reflections requested=true, selected=true`. Selection alone does not establish that a specific pixel used a ray.

The independent GPU fixture is in `scripts/tests/paint-material.cpp`. In an empty scratch directory use the x64 Visual Studio developer environment. Copy the build's `target/shader-replace/f0c91b4d2578f5bf.compute.dxil` as `original.dxil` and the checked-in paint variant as `proposed.dxil`. Compile the fixture with `cl /O2 /EHsc /std:c++17 paint-material.cpp /link d3d12.lib dxgi.lib`. Run `paint-material.exe times.csv` on an idle NVIDIA GPU. It checks a fixed selection probability, a mix of eligible and excluded materials, and eight phases. Timings cover just this compute dispatch with barriers.

## Daylight and Rain Fidelity shaders

The Native build embeds the checked-in DXBC. If you change `native/crates/tequila-pc/shaders/sharpen.hlsl`, rebuild the relevant variants from its directory using the Windows SDK compiler.

```powershell
fxc.exe /WX /T cs_5_1 /E main /D SHARPEN_HDR=1 /D SHARPEN_CAS=0 /D SHARPEN_RCAS_TILE=1 /D TEQUILA_R5_PEAKS=1 /D TEQUILA_R16_LIGHT=1 /D TEQUILA_R17_WIDE=1 /D CUBA_DAYLIGHT_EDGES=1 /D CUBA_CLARITY=1 /Fo rcas_hdr_day14.dxbc sharpen.hlsl
fxc.exe /WX /T cs_5_1 /E main /D SHARPEN_HDR=1 /D SHARPEN_CAS=0 /D SHARPEN_RCAS_TILE=1 /D TEQUILA_R5_PEAKS=1 /D TEQUILA_R16_LIGHT=1 /D TEQUILA_R17_WIDE=1 /D CUBA_DAYLIGHT_EDGES=1 /D CUBA_CLARITY=1 /D CUBA_RAIN_FIDELITY=1 /Fo rcas_hdr_rain14.dxbc sharpen.hlsl
```

Keep the earlier day12 and rain13 binaries as test references. Only day14 and rain14 are selected for these two paths in production.

Run targeted tests in the Native workspace with the same toolchain as the build. The timing test uses an idle D3D12 device and synthetic HDR images. Its timestamps cover the sharpening pass only.

```powershell
cargo test --release --locked -p tequila-pc --lib -- v18_ v16_ v14_ v13_ v12_ engine::rain::tests --test-threads=1
cargo test --release --locked -p tequila-pc --lib -- v14_gpu_cost --ignored --nocapture --test-threads=1
```

## Water reflections

Keep `water_15.dxil` and `water_fidelity.dxil` as the v1.5.0 and v1.4.0 fallback programs. Compile the v1.6.0 program from `native/crates/tequila-pc/shaders` with the Windows SDK compiler.

```powershell
dxc.exe -T cs_6_0 -E main -D PRIVATE_R6=1 -D CUBA_WATER_15=1 -D CUBA_WATER_16=1 -Fo water_16.dxil water_gather.hlsl
```

Run from the Native workspace with the same toolchain. The GPU test alternates both filters in a single command list with independent history pairs. It measures the isolated pass and associated transitions. Actual gameplay performance depends on the scene and hardware.

```powershell
cargo test --release --locked -p tequila-pc --lib -- v16_ v15_water_ water_gathers_its_rays --test-threads=1 --nocapture
cargo test --release --locked -p tequila-pc --lib -- v16_water_timestamps --ignored --test-threads=1 --nocapture
```

## Character & Motion Fidelity

Keep the checked-in shader programs for a normal build. To reproduce the two RCAS programs run `node scripts/build-detail.cjs` with the Windows SDK x64 FXC on PATH. Use `node scripts/build-skin.cjs --check` with DXC 10.0.26100.0 on PATH for the [skin profile](native/crates/tequila-pc/shaders/skin/README.md). The variant selector checks the input bytecode and binding layout. Rebuilding the replacement pack is unnecessary.

The Native tequila-pc unit tests matching `v20_` cover the new routes. On a suitable D3D12 device, the ignored test `v20_detail_gpu_cost` compares the two RCAS revisions with timestamps on dry and rainy synthetic frames. The optional `v20_real_cached_variants` test requires a local play inventory and the matching driver.

## Ultra Quality Performance

From the Native workspace, run the focused CPU and D3D12 tests with `cargo test --release --locked -p tequila-pc --lib -- v21_ engine::futex::tests:: engine::jobs::tests:: --test-threads=1`. The optional ignored test `v21_real_cached_variants` needs a compatible copy of a play cache, the matching driver and Agility runtime. Run `cargo test --release --locked -p larp-gpu --lib -- overlay::advisor::tests::config_` from the main workspace to test the estimator.
