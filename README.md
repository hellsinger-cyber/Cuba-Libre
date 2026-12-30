![Cuba Libre cover art — a turquoise coupe on the seafront at sunset](docs/cuba-libre/cover.png)

# Cuba Libre v2.9.0 Stability

**Windows x64 · Native D3D12 · Independent Tequila fork**

Cuba Libre is an independent Windows fork of Tequila for *Grand Theft Auto VI*. It brings the graphics controls developed through Tequila Private R21 to a portable launcher. The current focus is **1080p and 1440p on an 8 GB graphics card**, with hardware ray tracing, readable detail at a distance and steadier frame times.

**[Install on Windows](INSTALL.md)** · [Reference drives](#1440p-field-notes) · [Compare with Tequila](#what-changed-from-tequila) · [Build from source](BUILD.md) · [Credits](ATTRIBUTION.md)

## v2.9.0 Stability

The private profile continues from a separate copy of v2.8.0. It uses Series S, 2560×1440, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting. Native DLAA remains available. Saves and cache updates stay in the version you play.

* Two exact cached pipeline states that stalled during the previous drives join the 137 protected states in the existing warm-up budget. The driver and cache must accept the requested variants. This can move work to startup.
* After three consecutive fresh WDDM readings with at least 32 MiB of local-memory demotion, the texture uploader can recycle a bounded part of a backlog or pick up later releases before the next batch. Only slots whose last references have gone qualify. The two batches share a limit of 64. The renderer keeps upload priorities, fence rules and texture quality intact.
* Graphics lists with six colour targets and depth can reuse an identical prefix or suffix of a recent read-only descriptor table. Every requested slot is checked after the usual waits, lookups and offset calculations. The temporary index resets for every list. The existing GPU samples at 1712×960 now identify draw types and the presence of a recurring mesh and pixel program pair. The two breakdowns cover the same intervals.

The changes keep shader contents, pipeline keys and cache formats unchanged. For isolated comparisons set `CUBA_LIBRE_V29_PSO`, `CUBA_V29_PRESSURE`, `CUBA_V29_DRAW` or `CUBA_V29_MIX` to `0` individually before launch. The last switch controls only the extra attribution. Compare matching routes, including an interior exit after a map visit. Real frame rates, stutters and visual results still require gameplay measurements.

## v2.8.0 Stability

This private build starts with Series S, 2560×1440, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting. Native DLAA remains selectable. The local profile starts from an independent copy of v2.7.0. Saves do not sync between versions.

* On this 32 GB system, the unpacked stream cache can grow from 256 to 512 MiB when both available physical memory and commit headroom reach 8 GiB. If either drops below 5 GiB, new inserts gradually drain oversized partitions. Emergency release remains immediate. Explicit cache limits take precedence.
* After repeated WDDM demotion and rapid regrowth of a texture heap, a bounded delay can prevent an optional move from competing with fresh uploads. Demanded uploads, emergency reclamation, mip selection and GPU fences remain unchanged.
* The graphics recorder retains small CPU arrays for unused layout slots after invalidating their contents. It avoids a second target walk only when the exact views and resource state have already been verified. New counters group existing GPU samples by colour target shape and draw density.

Set one of `CUBA_V28_WARM`, `CUBA_V28_PRESSURE` or `CUBA_V28_DRAW` to `0` before launch to disable that change for comparison. No shader or pipeline format changed. In-game throughput and recovery after leaving an interior need a controlled comparison with v2.7.0.

## v2.7.0 Recovery

The private copy uses Series S, 2560×1440, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting. Native DLAA remains selectable. The copy has its own profile, save files and compatible cache from v2.6.0.

* On a small graphics card under pressure, the renderer can retire a temporary target last used just after leaving the map. A write during the visit, an idle interval and a later write to overlapping pool memory must all be observed. The final check covers texture identity and both access stamps. Retirement follows the normal GPU lifetime rules.
* Two recent WDDM readings can extend the search for a suitable gap for local texture uploads. The search inspects at most 16 more slots. Required uploads, mip levels and the existing VRAM budget are unchanged.
* A graphics command list may skip a redundant colour target bind only when the ordered views, depth, resource state and descriptor lifetime still match. Draws, ray tracing and shaders are preserved.

The normal session log records roughly one additional line per second. It separates rendered frames from reported generated images. It also tracks map transitions, draw counts, aggregate CPU timings, upload activity, texture retirement and recent residency samples. Concurrent worker timings can overlap. The original GPU timestamp reports and BLAS observations continue at their existing cadence. Gameplay and logging overhead still need measurement.

For an isolated comparison, set one of `CUBA_V27_MAP`, `CUBA_V27_PRESSURE`, `CUBA_V27_COLOUR` or `CUBA_V27_TRACE` to `0` before launch. The last switch disables the additional timeline. The original v2.6.0 installation remains available.

## v2.6.0 Scene Stability

The separate local profile starts with **2560×1440, Series S, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting**. Native DLAA remains selectable. The private installation uses an independent copy of the v2.5.0 profile and compatible caches.

* The renderer batches short, fragmented descriptor copies and reuses matching scissor calculations. It keeps draw order, geometry, shaders and ray tracing intact.
* On supported NVIDIA cards under memory pressure, an upload can reuse a closed, empty local texture heap after the safety checks pass. The worker can release a small batch of retired resources before accepting uploads.
* Two fresh WDDM readings can reduce the allowance for unused textures in steps. Continued demotion can trigger one bounded cleanup between regular passes. The original emergency limits still apply. The renderer keeps requested mip levels and waits for recovery before allowing optional growth again.

For comparisons, set `CUBA_V26_DRAW_SETUP`, `CUBA_V26_HEAPS` or `CUBA_V26_PRESSURE` to `0` individually before launch. The GPU timing sample groups colour, depth and mixed work. It does not identify gameplay events. Compare rendered frame times, 1% lows, demotion duration and pipeline waits on the same route as v2.5.0. Gameplay results are pending.

### Measuring repeated ray tracing builds

The v2.6.0 test profile leaves the Series S structure budget unchanged. Each existing renderer report includes a `v26_blas` block for the preceding interval. It records full bottom-level builds separately from updates, the high-water mark of engine-managed pieces and zero returns from the engine allocator. A fast match requires release followed by a new eligible build from the same source description and matching tracked write stamps within one to eight rendered frames. Weak matches, changed stamps and same-frame copies are separate. A match does not establish why a structure was released. Set `CUBA_V26_BLAS=0` before launch to disable observation. There are no additional GPU readbacks or per-frame log files.

## v2.5.0 Quality Stability

The separate local profile uses **2560×1440, Series S, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting**. Native DLAA remains selectable. The profile, saves and compatible cache are independent copies from v2.4.0. Only the copy switches back from Balanced to Quality.

* On supported NVIDIA cards with a small memory budget, the renderer uses fresh WDDM samples to detect sustained pressure. It can return idle, empty texture heaps in small steps and retains the existing fallback rules for urgent pressure. Live texture quality is unchanged.
* The existing warm-up budget now prioritizes 16 more cached pipeline variants that caused waits in the two reference sessions. A matching local entry is required. The launcher retains the previous bundled pipeline list alongside the newer local list and still validates the cache.
* A third lookup slot can reuse an exact geometry unpack within the same batch. Ray tracing builds and draws are preserved. Sampled GPU intervals now identify more of the draw work involved. A mixed interval can cover several draws and cannot establish the cost of a single shader.

No shaders changed. Gameplay performance is unmeasured. Use the same route and settings as v2.4.0 and compare rendered frame times, 1% lows, memory pressure and pipeline waits separately from frame generation.

## v2.4.0 Frame Stability

The local test profile uses **2560×1440, Series S, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting**. Native DLAA remains selectable. The private installation has its own profile, save data and compatible cache copied from v2.3.0. Progress in each installation is independent.

* Sixteen additional pipeline variants seen in slow draws get priority after the previous 105 within the existing warm-up limit. Each must match a local cache entry.
* A small sample of mixed graphics command lists records four timing intervals using the existing completion fence. These intervals include setup work. They cannot isolate the cost of one shader.
* When the idle texture allowance reaches zero, the renderer also releases remaining unclaimed entries. It records pending texture copies separately from OS-reported memory usage. Under pressure the extra water filter pauses and resumes on the second clear frame.

For the first comparison, keep the same settings throughout the drive. Compare rendered frame times, 1% lows and late-session slowdowns separately from the displayed frame rate. A gameplay comparison is still pending.

## v2.1.0 Ultra Quality Performance

This local build keeps the v2.0.0 shaders and visual settings. It targets 1920×1080 and 2560×1440 DLSS Ultra Quality with hardware ray tracing and either XeSS 2× or DLSS 3× frame generation. Native DLAA remains selectable.

* Three additional cached pipeline variants have priority within the same 6,144-entry warm-up limit. Compatibility checks still apply to every entry.
* Under memory pressure, 32 MiB texture heaps can fill smaller gaps with 512–960 KiB uploads. The VRAM estimate takes the actual internal render size into account. It does not allocate memory or reduce texture detail.
* When DLSS uses an intermediate sharpening texture, it groups independent D3D12 transitions before and after the pass. The dependency between the DLSS write and the sharpening read is unchanged.
* The recorder reuses temporary CPU storage between barrier batches. Each descriptor sweep checks occupied slots together by shard, then rechecks stale candidates before clearing them. A worker that returns from a timed wait restores its awake state if no producer claimed it.
* The process priority, wake ordering and allocator purge delay are unchanged. No new in-game performance result is available yet.

Set `CUBA_LIBRE_V21_PSO=0` to compare with the previous warm-up list or `CUBA_LIBRE_V21_VIEWS_SWEEP=0` for the previous per-slot scan. Use the separate v2.0.0 installation for the complete baseline.

## v2.0.0 Character & Motion Fidelity

This local test build uses v1.9.0 as its baseline. It keeps the paint, rain, water, RT, DLAA and frame generation options. The targets are 1920×1080 and 2560×1440 with DLSS Ultra Quality, Smooth or High lighting, Daylight edges and the standard RCAS sharpener.

* **Road detail.** Fine isolated light and dark specks receive less added contrast. The filter uses the same five samples as before.
* **Wheel contact.** The filter detects shallower steps in shadow edges in a wider range of dark tones. A straight continuous line still has a quiet axis. This spatial filter has no object IDs.
* **Motion.** Smaller changes in fine details can receive less extra sharpening as they move across the pixel grid. The filter has no frame history. It cannot repair all interpolation artifacts.
* **Characters.** The existing indirect light pass adjusts transmission through material 19 with a valid skin profile. This includes NPCs that use the same material. Neutral profiles stay neutral. The detail filter protects straight seams. There is no separate clothing identification or global colour adjustment.
* **Pipeline priority.** Six draw variants from a completed mission join the protected group of 96. They must pass the usual compatibility checks. The local warm-up limit stays at 6,144.
* **Camera changes.** XeSS and Streamline reset history when the new view lies entirely behind the previous camera. Streamline can avoid one redundant HUD-free copy while real frames continue after a gap. The last warm-up step stays intact.

For comparison, set one environment variable to 0 before opening the launcher. `CUBA_V20_DETAIL` selects the previous edge filter, `CUBA_V20_SKIN` restores the previous transmission profile and `CUBA_LIBRE_V20_PSO` restores the earlier priority list. Close both the game and launcher between runs. The separate v1.9.0 installation is the complete reference.

The new installation checks its path, driver and cache inventory. A new shader requires a different pipeline key. No in-game FPS result has been established for this build.

## v1.9.0 Automotive Fidelity

Based on v1.8.0. **Car paint reflections** in Quick Settings changes the order in which eligible dry vehicle pixels request a ray over eight rendered frames. The aim is to reduce visible clusters and flicker in reflected light. The renderer keeps the original acceptance probability, roughness, normals, coat selection and material colour. It adds no render pass, texture or history buffer.

The change applies to the matching NVIDIA Native material program. Wet layers, submerged surfaces, other material classes and the alternative Max RT programs keep their previous paths. Switch the option off and restart the game to restore v1.8.0 sampling without changing hardware RT, DLSS or frame generation. A different installation path may still require driver preparation.

A synthetic D3D12 test checked the material program on an RTX 3050. Visible quality and real frame rate still need an in-game comparison. Slow pans in opposite directions are especially useful because regular camera movement can interact with the sample pattern.

## Earlier versions

| Version | What changed | What to try |
| --- | --- | --- |
| 1.1.0 | Budget-aware texture reuse, a pipeline warmup priority change and an optional correction for local RT lights. | [Texture memory and RT light fix](INSTALL.md#memory-and-local-light-controls) |
| 1.2.0 · Visual Fidelity | Control sharpening around small details and tune medium-distance sun shadows. | [Daylight edges and Sun shadow distance](INSTALL.md#comparing-the-daylight-controls) |
| 1.3.0 · Rain Fidelity | Improve rain visibility and limit dark pixel clusters in showers. | [Rain Fidelity](INSTALL.md#rain-fidelity) |
| 1.4.0 · Weather & Image Clarity | Fade the extra rain as skies clear and reduce bright and dark speckles while preserving road markings. | [Compare a wet road and a dry one](INSTALL.md#rain-fidelity) |
| 1.5.0 and 1.6.0 | Improve reflection detail and reuse work across the 35 water samples. | [Water reflections](INSTALL.md#water-reflections) |
| 1.8.0 · 1440p Stability | Reuses exact DXR geometry, fills small gaps in texture heaps and prioritizes selected pipelines. | [Texture memory](INSTALL.md#memory-and-local-light-controls) |

The experimental sun shadow and local RT light controls default to off. The game controls wet surfaces and drying. Fine spray and edges near moving tyres may still show pixelation.

## First launch

The local test installation has its own profile. The steps below describe a clean package built from source.

1. For a clean build, open the fresh output folder on an SSD. See [the Windows guide](INSTALL.md).
2. Open **Cuba Libre.exe** and click **Choose Folder**. Select your own complete, legally obtained game installation.
3. Check **PC Setup** and **Runtimes**, then click **Play**. Allow the initial local preparation to finish. It can take half an hour or more.

**D3D12, SDL3 and XeSS are included.** Keep both D3D12 folders as supplied. You can install optional DLSS components from **Runtimes**. A clean package excludes the game, profile and driver cache. The existing private installation contains personal data and is for local use only.

| First run | Play tab |
| :---: | :---: |
| [![Game folder selection](docs/cuba-libre/setup.png)](docs/cuba-libre/setup.png) | [![Play tab showing the Series S profile and graphics controls](docs/cuba-libre/home.png)](docs/cuba-libre/home.png) |

*Launcher previews use example data. Select an image to see it full size or [view the opening screen](docs/cuba-libre/intro.png). The cover is an illustration.*

## What changed from Tequila

The comparison uses [Tequila 0.7.2 at commit 207a096c](https://github.com/recompdev/tequila/tree/207a096cdfc867c6cf7e9d3525ffe75e02b3a330), where the private branch began. Later upstream versions may differ. Native D3D12, hardware ray tracing, upscaling and frame generation come from upstream.

| Area | Tequila at the branch point | Cuba Libre v2.0.0 |
| --- | --- | --- |
| Series S and DLAA | The renderer supported specific sizes. The launcher hid Native / DLAA and switched saved selections to Quality. | Exposes the existing 1:1 path on RTX with DLSS and one of [seven supported resolutions](INSTALL.md#3-choose-graphics-settings). |
| Light & shadows | Individual lighting and sharpening controls. | Adds **Original**, **Smooth** and **High** to Quick Settings. Daylight edges protects midtone corners at both supported Ultra Quality sizes. High also raises eligible automatic lighting and shadow settings. |
| Rain Fidelity | Weather and particle rendering | Fades extra rain on clearing and limits pale and dark speckles during supported showers. |
| Water reflections | Upstream reflection processing. | **Original** keeps the R5 water filter. **Fidelity** rejects off-screen samples, preserves fine ripples and weights history by the actual contribution of each sample. |
| Dry vehicle paint | Material shader controls the per-frame ray selection. | Optional eight-phase sampling on supported NVIDIA programs. |
| Texture streaming and pipelines | Existing memory budgets and pipeline preparation. | Reuses local space under pressure, combines compatible uploads and prioritizes selected cached draws within the existing warm-up limit. |
| Diagnostics | Main launcher log and performance overlay. | Regular Native runs get separate session folders with frame data and settings snapshots. The F9 overlay distinguishes rendered FPS from displayed FPS. |
| Installation | Tequila launcher, profiles and upstream updates. | A separate `Profile` per installation, manual import, Cuba Libre intro and F9/F10 panels. Updates are manual. |

![Quick Settings with Series S, 1440p, DLSS Ultra Quality, XeSS 2×, Fidelity water and Smooth lighting](docs/cuba-libre/quick-settings.png)

**Native PC** selects the engine. **Native / DLAA** renders at the selected resolution. **Ultra Quality** renders fewer pixels and reconstructs the output. Daylight edges targets 1472×832 → 1920×1080 and 1968×1104 → 2560×1440. Native / DLAA keeps its 1:1 resolution. The paint setting is independent of upscaling. High may use more GPU time and memory.

## Reference PC

These are the development machine and test settings. For installation requirements, see [Before you start](INSTALL.md#before-you-start).

| Component | Development system |
| --- | --- |
| Graphics | NVIDIA GeForce RTX 3050 desktop · 8 GB VRAM |
| Processor | Intel Core i5-10400F · 6 cores / 12 threads |
| Memory and OS | 32 GB RAM · Windows 11 x64 |
| Display | 2560×1440 · G-SYNC |

### 1440p field notes

These two completed sessions used Series S, 2560×1440 output, DLSS Ultra Quality at 1968×1104, hardware RT, Smooth lighting and XeSS 2×. They differ in length and scene. These historical measurements cannot establish the effect of v2.0.0.

| Build | Sample | Rendered FPS | 1% low | Estimated output FPS | P99 | Longest frame |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1.6.0 | 422.49 s | 16.65 | 9.42 | 34.1 | 97.8 ms | 176.1 ms |
| 1.7.0 | 151.26 s | 13.64 | 5.23 | 27.1 | 137.4 ms | 808.6 ms |

We kept intervals reporting frame generation in two consecutive samples. The result includes every long frame in the selected intervals. Rendered FPS divides the frame count by total frame time. The 1% low uses the reciprocal of the mean duration of the slowest 1% of frames. The output column averages the renderer's estimates.

### Compare on your PC

Start with frame generation off. Repeat the same route at the same time of day and in the same weather. Check **F9** for rendered FPS, 1% lows, frame time and VRAM. Then repeat with XeSS 2×. Generated frames can raise displayed FPS without making the game render more frames. Use **F10** for in-game settings. Keep the same graphics settings throughout each run.

## Profiles and updates

Each installation creates its own `Profile` for saves, settings, bindings, logs and caches. Back it up with the game and launcher closed. [Import saves manually](INSTALL.md#saves-and-updates) if you want to continue existing progress. Session logs may contain local paths. Keep them private.

The package contains replacement shaders and pipeline descriptions. Your PC still prepares local files for its driver and hardware. Keep `Play` next to `Cuba Libre.exe`. Internal filenames such as `Play\tequila.exe` remain for compatibility.

## Credits and source

Thanks to **recompdev**, **Xmarc**, the **VODKA** team, **Darner** and the [upstream contributors](ATTRIBUTION.md). Tequila Engine Optimizations retains its original credit. Cuba Libre is independent of Rockstar Games, Take-Two Interactive, Microsoft and the upstream maintainers.

The corresponding source package uses the name `Cuba-Libre-v2.0.0-source.zip`. See the [build guide](BUILD.md), [changelog](CHANGELOG.md), [GPL-3.0-or-later license](LICENSE) and [third-party notices](THIRD-PARTY-NOTICES.md).
