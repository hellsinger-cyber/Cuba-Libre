![Cuba Libre cover art — a turquoise coupe on the seafront at sunset](docs/cuba-libre/cover.png)

# Cuba Libre v1.0.0

**Windows x64 · Native D3D12 · Independent Tequila fork**

Cuba Libre brings the graphics controls developed through Tequila Private R21 to a portable Windows launcher for *Grand Theft Auto VI*. The focus is getting a clear picture and consistent frame times on an 8 GB graphics card. You can compare lighting, reflections and resolution on the same PC while keeping an existing Tequila installation separate.

**[Install on Windows](INSTALL.md)** · [Compare with Tequila](#what-changed-from-tequila) · [Reference PC](#reference-pc) · [Build from source](BUILD.md) · [Credits](ATTRIBUTION.md)

## First launch

1. Download **Cuba-Libre-v1.0.0-windows-x64.zip** from the v1.0.0 release assets. [Verify its SHA-256](INSTALL.md#1-download-and-extract) and extract the whole archive into a new writable folder on an SSD.
2. Open **Cuba Libre.exe** and click **Choose Folder**. Select your own complete, legally obtained game installation.
3. Check **PC Setup** and **Runtimes**, then click **Play**. Allow the initial local preparation to finish. It can take half an hour or more.

**D3D12, SDL3 and XeSS are included.** Keep both D3D12 folders as supplied. You can install optional DLSS components from **Runtimes**. The Windows ZIP is unsigned. It includes no game files, personal profile or driver cache.

| First run | Play tab |
| :---: | :---: |
| [![Game folder selection](docs/cuba-libre/setup.png)](docs/cuba-libre/setup.png) | [![Play tab showing the Series S profile and graphics controls](docs/cuba-libre/home.png)](docs/cuba-libre/home.png) |

*Launcher previews use example data. Select an image to see it full size or [view the opening screen](docs/cuba-libre/intro.png). The cover is an illustration.*

## What changed from Tequila

The comparison uses [Tequila 0.7.2 at commit 207a096c](https://github.com/recompdev/tequila/tree/207a096cdfc867c6cf7e9d3525ffe75e02b3a330), where the private branch began. Later upstream versions may differ. Native D3D12, hardware ray tracing, upscaling and frame generation come from upstream.

| Area | Tequila at the branch point | Cuba Libre v1.0.0 |
| --- | --- | --- |
| Series S and DLAA | The renderer supported specific sizes. The launcher hid Native / DLAA and switched saved selections to Quality. | Exposes the existing 1:1 path on RTX with DLSS and one of [seven supported resolutions](INSTALL.md#3-choose-graphics-settings). |
| Light & shadows | Individual lighting and sharpening controls. | Adds **Original**, **Smooth** and **High** to Quick Settings. Smooth limits sharpening on dark edges and bright highlights in the 1080p Ultra Quality path. High also raises eligible automatic lighting and shadow settings. |
| Water reflections | Upstream reflection processing. | **Original** keeps the R5 water filter. **Fidelity** also rejects samples that fell outside the previous camera view. |
| Texture streaming and pipelines | Existing memory budgets and pipeline preparation. | R21 spaces out optional texture moves, combines compatible uploads and prioritizes selected draw states within the existing warm-up limit. |
| Diagnostics | Main launcher log and performance overlay. | Regular Native runs get separate session folders with frame data and settings snapshots. The F9 overlay distinguishes rendered FPS from displayed FPS. |
| Installation | Tequila launcher, profiles and upstream updates. | A separate `Profile` per installation, manual import, Cuba Libre intro and F9/F10 panels. Updates are manual. |

![Quick Settings with Series S, 1080p, DLSS Ultra Quality, XeSS 2×, Fidelity water and Smooth lighting](docs/cuba-libre/quick-settings.png)

**Native PC** selects the engine. **Native / DLAA** renders at the selected resolution. **Ultra Quality** renders fewer pixels and reconstructs the output. The special Smooth sharpening path targets 1472×832 → 1920×1080. High may use more GPU time and memory.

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

The matching developer archive is `Cuba-Libre-v1.0.0-source.zip`. See the [build guide](BUILD.md), [changelog](CHANGELOG.md), [GPL-3.0-or-later license](LICENSE) and [third-party notices](THIRD-PARTY-NOTICES.md).
