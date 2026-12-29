![Cuba Libre cover art — a turquoise coupe on the seafront at sunset](docs/cuba-libre/cover.png)

# Cuba Libre v1.6.0 1440p Performance

**Windows x64 · Native D3D12 · Independent Tequila fork**

Cuba Libre is an independent Windows fork of Tequila for *Grand Theft Auto VI*. It brings the graphics controls developed through Tequila Private R21 to a portable launcher. The current focus is **1440p on an 8 GB graphics card**, with hardware ray tracing, readable detail at a distance and steadier frame times.

**[Install on Windows](INSTALL.md)** · [v1.5.0 reference results](#1440p-field-notes) · [Compare with Tequila](#what-changed-from-tequila) · [Build from source](BUILD.md) · [Credits](ATTRIBUTION.md)

## New in 1.6.0

This local build targets three costs seen in the [v1.5.0 drives](#1440p-field-notes). It keeps the same render sizes, RT settings and frame generation choices.

- **Water reflections.** Fidelity reuses calculations across its 35 samples. It keeps the same sample positions, ray count and history buffers. If the driver rejects the new program, the renderer tries the v1.5.0 program and then the v1.4.0 program.
- **Texture memory.** Adaptive can fill smaller gaps first when local memory runs low. During urgent pressure it can reuse space reserved for an optional move that has yet to start. Existing copy and budget safeguards stay active.
- **Pipeline startup.** Four cached draw states with measured waits now have priority within the same 6,144 slots. The driver still validates each state. Recent local history may already cover some of them.

For the comparison, set **Water reflections → Fidelity** in both versions. **Original** selects the older R5 filter. See [the shoreline test](INSTALL.md#water-reflections) and [texture memory controls](INSTALL.md#memory-and-local-light-controls).

## Coming from v1.0.0

| Version | What changed | What to try |
| --- | --- | --- |
| 1.1.0 | Budget-aware texture reuse, a pipeline warmup priority change and an optional correction for local RT lights. | [Texture memory and RT light fix](INSTALL.md#memory-and-local-light-controls) |
| 1.2.0 · Visual Fidelity | Control sharpening around small details and tune medium-distance sun shadows. | [Daylight edges and Sun shadow distance](INSTALL.md#comparing-the-daylight-controls) |
| 1.3.0 · Rain Fidelity | Improve rain visibility and limit dark pixel clusters in showers. | [Rain Fidelity](INSTALL.md#rain-fidelity) |
| 1.4.0 · Weather & Image Clarity | Fade the extra rain as skies clear and reduce bright and dark speckles while preserving road markings. | [Compare a wet road and a dry one](INSTALL.md#rain-fidelity) |
| 1.6.0 · 1440p Performance | Refine the detail and motion of reflections on rippling water. | [Water reflections](INSTALL.md#water-reflections) |

The experimental sun shadow and local RT light controls default to off. The game controls wet surfaces and drying. Fine spray and edges near moving tyres may still show pixelation.

## First launch

The local test installation has its own profile. The steps below describe a clean package built from source.

1. For a packaged release, use **Cuba-Libre-v1.6.0-windows-x64.zip**. [Verify its SHA-256](INSTALL.md#1-download-and-extract) and extract the whole archive into a new writable folder on an SSD.
2. Open **Cuba Libre.exe** and click **Choose Folder**. Select your own complete, legally obtained game installation.
3. Check **PC Setup** and **Runtimes**, then click **Play**. Allow the initial local preparation to finish. It can take half an hour or more.

**D3D12, SDL3 and XeSS are included.** Keep both D3D12 folders as supplied. You can install optional DLSS components from **Runtimes**. The Windows ZIP is unsigned. It includes no game files, personal profile or driver cache.

| First run | Play tab |
| :---: | :---: |
| [![Game folder selection](docs/cuba-libre/setup.png)](docs/cuba-libre/setup.png) | [![Play tab showing the Series S profile and graphics controls](docs/cuba-libre/home.png)](docs/cuba-libre/home.png) |

*Launcher previews use example data. Select an image to see it full size or [view the opening screen](docs/cuba-libre/intro.png). The cover is an illustration.*

## What changed from Tequila

The comparison uses [Tequila 0.7.2 at commit 207a096c](https://github.com/recompdev/tequila/tree/207a096cdfc867c6cf7e9d3525ffe75e02b3a330), where the private branch began. Later upstream versions may differ. Native D3D12, hardware ray tracing, upscaling and frame generation come from upstream.

| Area | Tequila at the branch point | Cuba Libre v1.6.0 |
| --- | --- | --- |
| Series S and DLAA | The renderer supported specific sizes. The launcher hid Native / DLAA and switched saved selections to Quality. | Exposes the existing 1:1 path on RTX with DLSS and one of [seven supported resolutions](INSTALL.md#3-choose-graphics-settings). |
| Light & shadows | Individual lighting and sharpening controls. | Adds **Original**, **Smooth** and **High** to Quick Settings. Daylight edges protects midtone corners at both supported Ultra Quality sizes. High also raises eligible automatic lighting and shadow settings. |
| Rain Fidelity | Weather and particle rendering | Fades extra rain on clearing and limits pale and dark speckles during supported showers. |
| Water reflections | Upstream reflection processing. | **Original** keeps the R5 water filter. **Fidelity** rejects off-screen samples, preserves fine ripples and weights history by the actual contribution of each sample. |
| Texture streaming and pipelines | Existing memory budgets and pipeline preparation. | Reuses local space under pressure, combines compatible uploads and prioritizes selected cached draws within the existing warm-up limit. |
| Diagnostics | Main launcher log and performance overlay. | Regular Native runs get separate session folders with frame data and settings snapshots. The F9 overlay distinguishes rendered FPS from displayed FPS. |
| Installation | Tequila launcher, profiles and upstream updates. | A separate `Profile` per installation, manual import, Cuba Libre intro and F9/F10 panels. Updates are manual. |

![Quick Settings with Series S, 1080p, DLSS Ultra Quality, XeSS 2×, Fidelity water and Smooth lighting](docs/cuba-libre/quick-settings.png)

**Native PC** selects the engine. **Native / DLAA** renders at the selected resolution. **Ultra Quality** renders fewer pixels and reconstructs the output. Daylight edges targets 1472×832 → 1920×1080 and 1968×1104 → 2560×1440. Native / DLAA keeps its previous image processing. High may use more GPU time and memory.

## Reference PC

These are the development machine and test settings. For installation requirements, see [Before you start](INSTALL.md#before-you-start).

| Component | Development system |
| --- | --- |
| Graphics | NVIDIA GeForce RTX 3050 desktop · 8 GB VRAM |
| Processor | Intel Core i5-10400F · 6 cores / 12 threads |
| Memory and OS | 32 GB RAM · Windows 11 x64 |
| Display | 2560×1440 · G-SYNC |

### 1440p field notes

**These results are from v1.5.0.** Gameplay results for v1.6.0 are pending.

The development target is **2560×1440 output with hardware RT**. Both sessions used the Series S profile, DLSS Ultra Quality (1968×1104 internally, model K), Smooth lighting, Daylight edges, Fidelity water, RT light fix and the experimental sun shadow distance setting. Native / DLAA remains a separate 1:1 option.

| Frame generation | Sample time | Rendered FPS | 1% low | FPS incl. generated frames¹ |
| --- | ---: | ---: | ---: | ---: |
| XeSS 2× | 7 min 18 s | 15.97 | 9.40 | ~32.7 |
| DLSS 3× via MFG Unlocker | 3 min 21 s | 14.25 | 12.49 | ~43.5 |

In play, the tester preferred the 1440p image over 1080p. Birds in flight were easier to pick out, distant details looked clearer, and thin lines appeared cleaner. The sessions did not isolate the effect of resolution, lighting or a particular filter.

The 3× session produced more output frames and occasional visible ghosting in motion. The XeSS run had the higher rendered frame rate. **These are two different daytime drives on one PC.** They cover different scenes and durations. A controlled comparison would require the same route, lighting and weather. Neither run measures input latency.

¹ Output FPS averages the renderer’s five-second estimates. The monitor was not measured independently. The 3× run used a separate experimental MFG Unlocker. The driver reported a 1× limit on this RTX 3050. Streamline reported three output frames per eligible rendered frame during steady playback. The add-on is outside the distribution.

<details>
<summary>How the figures were calculated and where frames slowed down</summary>

We kept five-second intervals with frame generation reported in both the current and preceding interval. This removes initial loading and most menu transitions. Short transitions and long frames within those intervals remain in the data. Rendered FPS uses the frame count divided by the summed frame times. The 1% low uses the reciprocal of the mean duration of the slowest 1% of rendered frames, rounded up to a whole number of frames.

| Session | Rendered frames | Sample duration | P99 frame time | Longest frame |
| --- | ---: | ---: | ---: | ---: |
| XeSS 2× | 6,992 | 437.92 s | 84.79 ms | 760.84 ms |
| DLSS 3× | 2,870 | 201.37 s | 78.29 ms | 100.61 ms |

During the XeSS drive, seven consecutive samples exceeded the reported local VRAM budget. The water filter temporarily stepped aside and resumed when memory pressure eased. In a separate event, the renderer waited about 0.75 seconds for a cached graphics pipeline. The driver accepted all 6,316 requested cached pipelines in that session. A valid cache entry can still take time to activate.

Repeat these measurements on the same route after warmup. Compare the rendered frame rate, the longest frames and the time spent over the local memory budget.

</details>

### Compare on your PC

Start with frame generation off. Repeat the same route at the same time of day and in the same weather. Check **F9** for rendered FPS, 1% lows, frame time and VRAM. Then repeat with XeSS 2×. Generated frames can raise displayed FPS without making the game render more frames. Use **F10** for in-game settings. Keep the same graphics settings throughout each run.

## Profiles and updates

Each installation creates its own `Profile` for saves, settings, bindings, logs and caches. Back it up with the game and launcher closed. [Import saves manually](INSTALL.md#saves-and-updates) if you want to continue existing progress. Session logs may contain local paths. Keep them private.

The package contains replacement shaders and pipeline descriptions. Your PC still prepares local files for its driver and hardware. Keep `Play` next to `Cuba Libre.exe`. Internal filenames such as `Play\tequila.exe` remain for compatibility.

## Credits and source

Thanks to **recompdev**, **Xmarc**, the **VODKA** team, **Darner** and the [upstream contributors](ATTRIBUTION.md). Tequila Engine Optimizations retains its original credit. Cuba Libre is independent of Rockstar Games, Take-Two Interactive, Microsoft and the upstream maintainers.

The corresponding source package uses the name `Cuba-Libre-v1.6.0-source.zip`. See the [build guide](BUILD.md), [changelog](CHANGELOG.md), [GPL-3.0-or-later license](LICENSE) and [third-party notices](THIRD-PARTY-NOTICES.md).
