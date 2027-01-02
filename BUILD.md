# Build Cuba Libre v4.6.0 HF6 on Windows

For the ready-to-run Windows package, follow [INSTALL.md](INSTALL.md). These steps are for developers rebuilding from the v4.6.0 source.

## Tools

Use 64-bit Windows, Visual Studio C++ Build Tools with the MSVC x64 toolchain, Windows SDK with `rc.exe` and `dxc.exe`, rustup, and Node.js 22.12 or newer with npm. Install Rust 1.98.1 and the `x86_64-pc-windows-msvc` target listed in `rust-toolchain.toml`. Use a short local path. Keep line endings intact, especially under `shaders` and the shader crates. Use a clean checkout, since npm ci replaces its local dependency directory.

## Build from the repository root

Open a Developer PowerShell for Visual Studio. Choose a **new output directory outside this repository**. The build downloads Rust and npm dependencies as needed. The runtime helper requests Microsoft Direct3D 12 Agility, Intel XeSS and SDL3 from their respective publishers. It checks the hashes in the scripts and the release manifest. No game installation, account, profile, access token or previous Cuba Libre installation is required.

```powershell
powershell.exe -NoProfile -File .\scripts\Build-Windows.ps1 -OutputDirectory C:\Builds\CubaLibre-460
```

With a full local npm and Cargo dependency cache and the matching runtime files, the offline equivalent is

```powershell
powershell.exe -NoProfile -File .\scripts\Build-Windows.ps1 -OutputDirectory C:\Builds\CubaLibre-460-offline -RuntimeSource C:\Runtimes\CubaLibre -Offline
```

`-RuntimeSource` must contain the relative filenames and SHA-256 values in `packaging/runtimes.json`. A clean release's `Play` directory is a valid source. The build reads only the listed files. Use `-Jobs 2` to limit parallel compilation. If your SDK is installed elsewhere, set `DXC` to the full path of its x64 compiler.

## What the script does

1. Compiles the TypeScript frontend and uses its local assets.
2. Builds the Native library and bootstrap, then the x86-64-v3 host with `native-pack`. The host embeds the matching Native files, the Agility core and a pipeline descriptor list. The compressed input in `packaging` contains program identifiers and state descriptions. It is independent of the player's hardware and contains no compiled driver cache.
3. Runs targeted launcher tests in temporary directories, then builds the Tauri launcher. Each invocation generates a shared build ID for its binaries. Do not mix builds.
4. Runs `scripts/package-windows.cjs`. Its manifests restrict the package to the selected runtime, replacement shader and notice files. It validates embedded content and emits `FILES.sha256`. The final folder is `Cuba-Libre-v4.6.0` under the requested output location. The public entry point is `Cuba Libre.exe`.

The script does not launch a game, create a release on GitHub, sign an application or upload anything. Builds use the locked dependencies in all three Rust workspaces and the launcher npm lockfile. A different build ID, SDK or toolchain can produce different binary hashes.

## HF6 packaging

The Windows release includes the x64 DirectStorage 1.4 runtime. The default source build downloads only Agility, XeSS and SDL3. To include Fast-Stream when building from source, supply a clean runtime folder with `-RuntimeSource`. The unmodified `Play` directory from this release is suitable. The packaging script checks the additional files against `packaging/directstorage.json` and includes them in `FILES.sha256`. If the DirectStorage folder is missing, the renderer can use ordinary reads.

To assemble the runtime input yourself, start with the files listed in `packaging/runtimes.json`. Obtain [Microsoft.Direct3D.DirectStorage 1.4.0](https://www.nuget.org/packages/Microsoft.Direct3D.DirectStorage/1.4.0) from Microsoft. Under the runtime input, create `native/DirectStorage/` and place the two DLLs from the package’s `native/bin/x64/` there with `LICENSE.txt`, `LICENSE-CODE.txt`, `NOTICES.txt` and `distributable_files.txt` from the package root. Review the [Microsoft notices](ATTRIBUTION.md#microsoft-directstorage) before redistribution.

| File | Expected SHA-256 |
| --- | --- |
| `dstorage.dll` | `7f8d110fff4aaba15ba50135daf0584faa098942dc24f5853abfc66bd617e19d` |
| `dstoragecore.dll` | `7a5d3c9b5dee9ac9ac10af6761f5bb46b498f57c45b87bfa50aaf95210490cd8` |

The renderer checks both libraries in `render/gdeflate_mod_guard.rs`. An incomplete or different runtime leaves normal texture reads available. The [space requirements](INSTALL.md#fast-stream-cache) apply at launch.

`native/crates/tequila-pc/build_vipt.rs` builds the [VIPT shader sources](native/crates/tequila-pc/shaders/vipt/README.md) at compile time. Supply a working x64 DXC and its matching DXIL library. Check build warnings because a successful Native compilation can still lack VIPT programs. The v4.6.0 shader preparation settings for SSA and fog remain in place.

## HF6 rendering checks

`native/crates/tequila-pc/build_hf6.rs` compiles the original and alternate reflection programs with the Windows SDK shader compiler. The renderer compares the six original bytecodes against the local pack before it can enable the compact side buffer. An incompatible pack keeps the original layout. Changing compiler versions can affect this match.

Use the [HF6 validation notes](docs/cuba-libre/hf6-validation.md) as a starting point. For an isolated comparison, set only one environment variable for a single launch and remove it before the next baseline. These switches do not alter the user's saved settings.

| Variable | Effect when set to zero |
|---|---|
| `CUBA_HF6_RT` | Keep the 36-byte reflection side data. Hardware ray tracing remains available. Check `hf6_triangle_bytes` and `hf6_readers_ok`. |
| `LARP_PC_DYNAMIC_HAIR` | Use the original allocation for hair strand backing. |
| `CUBA_HF6_UI` | Skip the additional pause-menu surface retirement checks. |
| `CUBA_HF6_MIPS` | Disable the short allowance for retiring mip levels. |
| `CUBA_HF6_REFIT` | Disable the additional search next to retired texture slots. |
| `CUBA_HF6_XESS` | Use the previous XeSS timing behavior after interruptions. |

The `hf6_list_*` measurements cover graphics command lists and can include unrelated work. Do not sum overlapping durations as independent shader costs. Compare real frame times separately from interpolated output.

## v4.6.0 diagnostics

Run `cargo test --release --locked -p tequila-pc --lib -- v46_ --test-threads=1` from the `native` workspace for focused checks. Tests that require D3D12 need a compatible device. The v4.6.0 SSA and fog recipe has its own preparation path. Keep previous caches in place and let the launcher validate compatible entries. Measure gameplay only after preparation finishes.

For a controlled comparison, keep workers on Auto and async compute enabled. Set one environment variable at a time before starting the launcher. Restart the launcher after each change and remove the variable to restore its default.

| Control | Effect |
| --- | --- |
| `CUBA_V46_ASYNC=0` | Disable shared contexts. Auto keeps the five-worker path on the reference i5-10400F. |
| `CUBA_V46_ASYNC_COPY=0` | Disable descriptor batching on the asynchronous compute queue. |
| `CUBA_V46_VIEWS=0` | Restore the previous view maps and lock layout. |
| `CUBA_V46_ROWS=0` | Calculate texture upload layouts separately for every read. |
| `LARP_PC_JOBS_OPT2=0` | Always count polling workers. HF3 skips the shared counter only for the implicit unlimited 30 µs schedule. Manual and mixed schedules retain the counter. |

The Native log reports `v46_views`, `v46_rows`, `v46_async_copy_batches` and `v46_async_copy_calls_saved`. The cumulative `sum_v46_row_hits`, `sum_v46_row_misses` and `sum_v46_row_fallbacks` count upload layout decisions. A hit still reads and converts the current pixels. These counters do not measure disk cache hits or FPS.

### HF4 diagnostics

The default path uses existing hardware and residency checks. For an isolated A/B test, set just one of these variables to `0` in the launch environment and restart the launcher. Remove the variable before the next test. No settings file edits are needed.

| Optional variable | Scope | Counters to compare |
| --- | --- | --- |
| `CUBA_HF4_BURST=0` | Disable the early growth signal. Leave prior pressure thresholds intact. | `hf4_burst`, `hf4_samples`, `hf4_starts`, `hf4_before_demotion` |
| `CUBA_HF4_HEAPS=0` | Disable the additional search for smaller gaps in local texture heaps. | `sum_hf4_heap_probes`, `sum_hf4_heap_fits`, `sum_hf4_heap_burst_fits`, `sum_hf4_heap_kib` |
| `CUBA_HF4_OM=0` | Disable HF4 output binding reuse. | `hf4_depth_saved`, `hf4_colour_rebind_saved`, `hf4_six_saved` |

The Windows memory sampler needs fresh data. On supported NVIDIA cards reporting at least 7 GiB and less than 9 GiB, it looks for two demand increases of at least 8 MiB each within 500 ms, with a net rise of at least 64 MiB, a corresponding loss of at least 64 MiB of headroom and less than 768 MiB left. A lower budget by itself cannot trigger that signal. For eligible local uploads up to 4 MiB, the allocator checks up to 48 subsequent positions for a tighter gap. This extra CPU work can pay off when a larger upload follows. Existing placement and completion checks still apply.

Use differences of cumulative `sum_` fields. The KiB field counts bytes placed in tighter gaps. It cannot be used to calculate memory saved. The six-target count is a subset of the color rebind count. Compare the results with [HF4 validation](docs/cuba-libre/hf4-validation.md).

### HF3 runtime checks

- **Pipeline selection.** Read `hf3_enabled`, `hf3_selected`, `hf3_catalog`, `hf3_outside` and `hf3_ranks` together. A target with a prior rank of zero was absent from recent history. Catalog recovery requires an exact draw and a compatible on-disk entry. A selected item can still miss the startup deadline.
- **Optional work.** Check `hf3_refill`, `v35_queued`, `v35_unsent` and `v35_stop` in the startup log. The last three names retain their earlier prefix. Offered work may still be pending. For a controlled test, set `CUBA_HF3_PSO=0` or `CUBA_HF3_REFILL=0` separately for one launch. Leave both unset for the standard path. [Reference checks](docs/cuba-libre/hf3-validation.md)
- **Loading.** Fast-Stream starts Off in a new profile. With the optional store enabled, the renderer uses ordinary reads until 32 consecutive qualifying world frames. Check `hf2_bypass` after a failed batch. `hf2_rest_queued_bytes` measures proposed memory releases. Use residency measurements to assess the actual effect.

- **Workers.** Check `v46_workers`, `v46_lending`, `v46_async_contexts` and `v46_force_sync` before interpreting the count. `v46_skip_poll_counter` reports the polling decision. A shared context pool can be ready before there is work on the compute queue.
- **Fast-Stream.** When enabled, the launcher selects the GDeflate store under `fast-stream-14/cuba-v46-gdeflate`. Check `v46_stream=ready`, `v46_stream=fallback` and `v46_stream_disk_writable`. Compare changes in `sum_v46_stream_hits`, `sum_v46_stream_misses` and `sum_v46_stream_failures` over matching drives.
- **VIPT.** The launcher supplies `CUBA_VIPT` (`off`, `light`, `normal`, `high`, `max`) and `CUBA_VIPT_SPLIT` (`0` or `1`) to Native. Set them in Quick Settings. `render/vipt.rs` checks hardware RT, DLSS or DLAA, active Ray Reconstruction, the shadow path and the live DXGI budget. `render/vipt/world.rs` allows for the path buffer and a reserve, with a larger margin on small cards.

From `native`, these test filters cover the changes to worker polling, camera cleanup and input. The first command checks the CPU work and camera lifetime independently of the GPU tests.

```powershell
cargo test --release --locked -p tequila-pc --lib -- engine::jobs::tests:: scene::camera::tests:: --test-threads=1
cargo test --release --locked -p tequila-input --lib -- native_actions::tests:: scripted_scene a_scene_takes the_shooting_range literal_triggers cinematic_camera_active --test-threads=1
```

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
