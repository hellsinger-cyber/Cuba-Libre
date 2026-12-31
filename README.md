![Cuba Libre cover art — a turquoise coupe on the seafront at sunset](docs/cuba-libre/cover.png)

# Cuba Libre v3.1.0 · Stability

**Independent Tequila fork · Windows x64 · Native D3D12 · Private playtest**

Cuba Libre is built around a practical goal: a clearer, calmer image with hardware ray tracing on affordable NVIDIA hardware, without trading away the details that make the world feel alive. Developed and tested locally on a desktop **RTX 3050 8 GB, Intel Core i5-10400F and 32 GB RAM**, with a focus on 1080p and 1440p.

[Install on Windows](INSTALL.md) · [What's new](#whats-new-in-v310) · [Measured results](#1440p-field-notes) · [Compare with Tequila](#what-changed-from-tequila) · [Build guide](BUILD.md) · [Credits](ATTRIBUTION.md)

## RTX 3050 showcase

| Technical validation, v3.1.0 | Result |
| --- | ---: |
| Renderer test groups | 65 passed |
| Selected cached NVIDIA pipelines | 147/147 accepted |
| Isolated texture allocation scenario | 64 → 32 MiB |
| 1440p dry HDR detail filter (median GPU time) | 0.375 → 0.273 ms (27% lower) |
| 1440p wet HDR detail filter (median GPU time) | 0.375 → 0.284 ms |
| Replacement shaders retained from v3.0.0 | 486 |

These are separate, controlled technical checks on the reference PC, not whole-game FPS or proof of a performance gain over Tequila. The texture trial deliberately constructed a reusable allocation gap, and the filter trial measures one GPU stage. The first independent gameplay test of v3.1.0 is still pending. See [validation notes](docs/cuba-libre/v3.1.0-validation.md).

## What's new in v3.1.0

- **Stability under VRAM pressure:** bounded searches for reusable, released texture space, less repeated optional relocation after pressure, and exact-layout sharing of eligible block-compressed mip tails. Required uploads, mip quality, fences and memory limits remain protected.
- **Daylight and Rain Fidelity at Quality:** the existing guarded detail filters now apply to DLSS Quality at 1080p or 1440p as well as Ultra Quality, with the original path available as a fallback.
- **Finer temporal detail:** the selected community RC1 noise sequence extends from 8 to 64 steps on recognized eligible constant writes, without adding a rendering pass. This is intended to calm fine hair, leaves and soft-shadow transitions; in-game motion comparisons are still needed.
- **Native correctness:** selected compute/graphics copy ordering and Ray Reconstruction surface lifetime fixes from Ememas07's RC1. RR is not forced on. NVIDIA mesh packing was intentionally left off following flicker reports in RC2.
- **Preserved visual controls:** native/DLAA Series S modes, Smooth and High lighting, water and rain filters, car-paint reflection sampling, skin and road detail, local RT light correction and experimental sun-shadow distance.

## Launcher and setup

The portable launcher keeps each installation's profile separate. Settings, logs and saves are local. The release includes the runtime and matching source ZIP with SHA-256 checksums, **not game files or Richard's personal profile, saves, driver cache or credentials**.

| First launch (earlier interface preview) | Play tab (earlier interface preview) |
| :---: | :---: |
| [![Game folder selection](docs/cuba-libre/setup.png)](docs/cuba-libre/setup.png) | [![Play tab showing the Series S profile and graphics controls](docs/cuba-libre/home.png)](docs/cuba-libre/home.png) |

[Opening screen](docs/cuba-libre/intro.png) · [Garage illustration](docs/cuba-libre/garage.png)

1. Verify and extract the Windows archive to a separate writable folder on an SSD.
2. Open **Cuba Libre.exe** and select your own complete, legally obtained compatible game installation.
3. Check **PC Setup** and **Runtimes**, then let initial local Native preparation finish.
4. Start with Series S, 1440p, DLSS Quality, hardware RT and Smooth; compare first without frame generation, then with XeSS 2×. Choose 1080p if needed.

**D3D12, SDL3 and XeSS are included.** DLSS components are optional, installed separately through Runtimes. The Windows ZIP is unsigned. Do not copy personal profiles or caches between PCs. [Full installation guide](INSTALL.md)

## What changed from Tequila

This comparison is against [Tequila v0.7.2 at commit 207a096c](https://github.com/recompdev/tequila/tree/207a096cdfc867c6cf7e9d3525ffe75e02b3a330), where the private branch began; later upstream versions may differ. Native D3D12, RT, upscaling and frame generation originate upstream. No matched current Tequila versus Cuba Libre FPS claim is made.

| Area | Cuba Libre v3.1.0 |
| --- | --- |
| Series S and DLAA | Exposes the existing 1:1 RTX path at seven supported output resolutions. |
| Lighting and shadows | Original, Smooth and High presets; optional local RT light and mid-distance sun-shadow controls. |
| Detail, rain and water | Guarded daylight/rain sharpening; temporal water reflection weighting and fine ripple preservation; dry-car paint sampling; carefully scoped skin detail. |
| VRAM and streaming | Bounded texture reuse, mip-tail sharing and pressure-aware cleanup; optional traffic of texture moves does not block urgent uploads. |
| Diagnostics | F9 separates rendered and generated FPS; session telemetry includes WDDM demotion, draw attribution and pipeline waits. |
| Installation | Original Cuba Libre branding, a separate per-install profile, manual updates, F9/F10 panels. |

## Reference PC

| Component | Development system |
| --- | --- |
| GPU | NVIDIA GeForce RTX 3050 desktop, 8 GB VRAM |
| CPU | Intel Core i5-10400F, 6 cores / 12 threads |
| RAM / OS | 32 GB RAM · Windows 11 x64 |
| Display | 2560×1440 · G-SYNC |
| Target playtest | Series S · 1440p output (1712×960 internal DLSS Quality) · hardware RT · Smooth · XeSS 2× |

### 1440p field notes

The following are **historical** gameplay measurements on the reference PC, not v3.1.0 results. Different routes, settings and durations mean that they are not a controlled comparison.

| Build / mode | Rendered FPS | 1% low (real) | Estimated output FPS |
| --- | ---: | ---: | ---: |
| v1.5.0 · DLSS Ultra Quality, XeSS 2× | 15.97 | 9.40 | ~32.7 |
| v2.9.0 · DLSS Quality, XeSS 2×, 6m 27s drive | 19.02 | 9.24 | ~39.0 |
| v2.9.0 · pre-slowdown part of that drive | 23.1 | 16.4 | ~47.4 |
| v3.0.0 · DLSS Quality, XeSS 2×, 135.85s sample | 15.88 | 8.86 | ~32.6 |

The v2.9.0 pre-slowdown window demonstrates why the project targets sustained real FPS rather than a brief peak. The v3.0.0 run declined from 20.48 real FPS during the first 30 seconds to 10.58 during the last 30 seconds; GPU-memory demotion reached 416 MiB. v3.1.0 targets this issue, but its actual in-game improvement remains to be measured.

Earlier user observations include clearer birds and distant details, calmer car lights, shadows and water. These are development observations, not proof of graphical parity with a console or superiority over every fork. Output FPS values are renderer estimates; the monitor was not independently measured.

### First playtest

Compare the same route, weather, settings and warmed caches. Open the map indoors, select a mission, leave the building, then drive through busy traffic for at least six minutes. Note **real FPS**, 1% lows, estimated output FPS, sustained dips, VRAM and any visual regressions (hair, trees, vehicle edges, soft shadows and water). Do not measure the initial preparation.

## Profiles, updates and compatibility

Each installation creates its own Profile. Back it up with the game and launcher closed. [Import saves manually](INSTALL.md#saves-and-updates) if desired. Compatible existing caches can reduce preparation on the same PC, but driver/path changes may still require checks. A new tester must prepare their own local data. Earlier builds remain available; do not overwrite them. No FPS or stability guarantee.

## Credits and source

Cuba Libre is independent of Rockstar Games, Take-Two Interactive, Microsoft and upstream maintainers. Thanks to recompdev, Xmarc, the VODKA team, Darner, Beddie, Ememas07 and the [upstream contributors](ATTRIBUTION.md). Tequila Engine Optimizations retains its original credit. Source and third-party notices accompany the runtime. [Licence](LICENSE) · [Attribution](ATTRIBUTION.md) · [Third-party notices](THIRD-PARTY-NOTICES.md) · [Development changelog](CHANGELOG.md).
