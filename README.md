![Cuba Libre cover art — a turquoise coupe on the seafront at sunset](docs/cuba-libre/cover.png)

# Cuba Libre v1.5.0 Water & Reflection Fidelity

**Windows x64 · Native D3D12 · Independent Tequila fork**

Cuba Libre brings the graphics controls developed through Tequila Private R21 to a portable Windows launcher for *Grand Theft Auto VI*. The focus is getting a clear picture and consistent frame times on an 8 GB graphics card. You can compare lighting, reflections and resolution on the same PC while keeping an existing Tequila installation separate.

**[Install on Windows](INSTALL.md)** · [Compare with Tequila](#what-changed-from-tequila) · [Reference PC](#reference-pc) · [Build from source](BUILD.md) · [Credits](ATTRIBUTION.md)

## New in 1.5.0

**Water reflections → Fidelity** updates the existing water filter. It favours nearby reflection samples and gives previous frames less influence when the wave direction changes. The same ray budget and memory limits apply. The test target is more visible detail in reflections of posts, trees and buildings while the water still moves naturally.

[Compare the same shoreline](INSTALL.md#water-reflections) with a v1.4.0 Fidelity installation. The **Original** switch retains the earlier R5 filter. A separate install gives you the exact v1.4.0 reference.

## Weather and image clarity from 1.4.0

**Rain Fidelity** fades its extra particle intensity as a shower clears. It keeps the original rainfall, puddles and drying time under game control. The wet filter now handles pale clusters as well as dark ones. In dry and wet scenes, **Daylight edges** reduces excess sharpening on fine isolated details. Both adjustments reuse the five existing HDR samples at supported DLSS Ultra Quality settings.

The filter uses contrast and has no access to a road or tyre mask. Small corners in other textures can respond too. It cannot recover missing particles. [Compare the same intersection twice](INSTALL.md#rain-fidelity). Switching off Rain Fidelity keeps the dry detail setting. Compare against a separate v1.3.0 installation to test that version's exact response.

## Daylight controls from 1.2.0

**Daylight edges** reduces the extra contrast from sharpening at stair-step corners. Smooth and High can use it with DLSS Ultra Quality at 1080p and 1440p. It reuses the current HDR RCAS pass and its five pixel samples. You can compare the previous image by turning it off and restarting.

**Sun shadow distance (test)** changes the soft shadow search in the two middle distance bands. It stays off by default because a smaller radius may expose harder edges. [Compare one control at a time](INSTALL.md#comparing-the-daylight-controls) with a parked car in direct sunlight.

## Other graphics controls

- **Texture memory** defaults to **Adaptive**. The renderer can bring one texture heap at a time into local memory in the background. It checks the current budget and falls back to the original path when headroom runs low.
- **RT light fix** is an optional experiment for local shadows on compatible NVIDIA hardware. It defaults to **Off**. It leaves the existing ray tracing and lighting presets in place.
- An additional draw state can move up the pipeline warm-up list within the existing limit. The performance overlay reports local and shared memory independently when only one reading is available.

Compare the same route with one option changed per run. A shorter wait for an individual draw does not guarantee a higher average frame rate.

## First launch

1. For a packaged release, use **Cuba-Libre-v1.5.0-windows-x64.zip**. [Verify its SHA-256](INSTALL.md#1-download-and-extract) and extract the whole archive into a new writable folder on an SSD.
2. Open **Cuba Libre.exe** and click **Choose Folder**. Select your own complete, legally obtained game installation.
3. Check **PC Setup** and **Runtimes**, then click **Play**. Allow the initial local preparation to finish. It can take half an hour or more.

**D3D12, SDL3 and XeSS are included.** Keep both D3D12 folders as supplied. You can install optional DLSS components from **Runtimes**. The Windows ZIP is unsigned. It includes no game files, personal profile or driver cache.

| First run | Play tab |
| :---: | :---: |
| [![Game folder selection](docs/cuba-libre/setup.png)](docs/cuba-libre/setup.png) | [![Play tab showing the Series S profile and graphics controls](docs/cuba-libre/home.png)](docs/cuba-libre/home.png) |

*Launcher previews use example data. Select an image to see it full size or [view the opening screen](docs/cuba-libre/intro.png). The cover is an illustration.*

## What changed from Tequila

The comparison uses [Tequila 0.7.2 at commit 207a096c](https://github.com/recompdev/tequila/tree/207a096cdfc867c6cf7e9d3525ffe75e02b3a330), where the private branch began. Later upstream versions may differ. Native D3D12, hardware ray tracing, upscaling and frame generation come from upstream.

| Area | Tequila at the branch point | Cuba Libre v1.5.0 |
| --- | --- | --- |
| Series S and DLAA | The renderer supported specific sizes. The launcher hid Native / DLAA and switched saved selections to Quality. | Exposes the existing 1:1 path on RTX with DLSS and one of [seven supported resolutions](INSTALL.md#3-choose-graphics-settings). |
| Light & shadows | Individual lighting and sharpening controls. | Adds **Original**, **Smooth** and **High** to Quick Settings. Daylight edges protects midtone corners at both supported Ultra Quality sizes. High also raises eligible automatic lighting and shadow settings. |
| Rain Fidelity | Weather and particle rendering | Fades extra rain on clearing and limits pale and dark speckles during supported showers. |
| Water reflections | Upstream reflection processing. | **Original** keeps the R5 water filter. **Fidelity** rejects off-screen samples, preserves fine ripples and weights history by the actual contribution of each sample. |
| Texture streaming and pipelines | Existing memory budgets and pipeline preparation. | R21 spaces out optional texture moves, combines compatible uploads and prioritizes selected draw states within the existing warm-up limit. |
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

The primary test setup uses **Series S, hardware RT, 1920×1080 output, DLSS Ultra Quality and XeSS Frame Generation 2×**. Additional comparisons cover 1080p Native / DLAA and 1440p Ultra Quality. DLSS 4× experiments used an optional third-party setup. The Windows archive does not include that add-on.

### Compare on your PC

Start with frame generation off. Repeat the same route at the same time of day and in the same weather. Check **F9** for rendered FPS, 1% lows, frame time and VRAM. Then repeat with XeSS 2×. Generated frames can raise displayed FPS without making the game render more frames. Use **F10** for in-game settings. This release has no verified performance advantage over R21.

## Profiles and updates

Each installation creates its own `Profile` for saves, settings, bindings, logs and caches. Back it up with the game and launcher closed. [Import saves manually](INSTALL.md#saves-and-updates) if you want to continue existing progress. Session logs may contain local paths. Keep them private.

The package contains replacement shaders and pipeline descriptions. Your PC still prepares local files for its driver and hardware. Keep `Play` next to `Cuba Libre.exe`. Internal filenames such as `Play\tequila.exe` remain for compatibility.

## Credits and source

Thanks to **recompdev**, **Xmarc**, the **VODKA** team, **Darner** and the [upstream contributors](ATTRIBUTION.md). Tequila Engine Optimizations retains its original credit. Cuba Libre is independent of Rockstar Games, Take-Two Interactive, Microsoft and the upstream maintainers.

The corresponding source package uses the name `Cuba-Libre-v1.5.0-source.zip`. See the [build guide](BUILD.md), [changelog](CHANGELOG.md), [GPL-3.0-or-later license](LICENSE) and [third-party notices](THIRD-PARTY-NOTICES.md).
