# Cuba Libre v4.6.0 HF6 · Stability

![Cuba Libre HF6. Windows Native D3D12 prerelease for testing on an 8 GB GPU.](docs/cuba-libre/hf6/first-light.png)

[Releases](https://github.com/hellsinger-cyber/Cuba-Libre/releases) · [Install](INSTALL.md) · [Transfer your saves](INSTALL.md#saves-and-updates) · [What's new](RELEASE-NOTES.md) · [Performance data](docs/cuba-libre/hf6-validation.md) · [Build from source](BUILD.md)

Cuba Libre is an independent Windows x64 fork of Tequila for your own compatible copy of *Grand Theft Auto VI*. It uses the Native D3D12 renderer. You supply the game files.

> [!IMPORTANT]
> **I develop and test on a desktop RTX 3050 8 GB, Intel Core i5-10400F, 32 GB RAM and Windows 11.** I use a 1440p G-SYNC monitor. Hardware detection helps other systems choose a starting profile. I can’t promise the same frame rate or stability on other PCs or laptops.

## What HF6 changes

HF6 focuses on the pauses you can feel after opening the map, leaving an interior or driving through a busy area. It keeps the selected resolution, hardware ray tracing and texture settings. This is the clean edition. It includes mod detection and ships without VISE.

| Area | How it works |
| --- | --- |
| RT reflections | On eligible NVIDIA configurations, a small copy of triangle data uses 8 bytes per triangle instead of 36. All six reflection programs must pass compatibility checks. The full ray tracing geometry stays intact. |
| Hair and menus | Hair buffers acquire memory as needed. Eligible stale menu surfaces can retire after the renderer returns to the world and satisfies reuse checks. |
| Textures | Under sustained memory displacement, the allocator looks for space in retired slots and adjacent gaps. The renderer still waits for the GPU before reusing memory. |
| XeSS 2× | After a menu change or long interruption, the renderer drops stale timing samples. It may skip an interpolated frame while rebuilding history. |
| Carried forward from HF5 | Fewer redundant CPU state changes, up to eight additional cached pipeline candidates for early preparation and a fix for lingering controller vibration after focus or device changes. |

The [release notes](RELEASE-NOTES.md) cover fallbacks, first launch and the earlier Fast-Stream loading crash fix. See [the changelog](CHANGELOG.md) for previous versions.

## First Light · 1080p gameplay

One recorded session covered the opening mission, cutscenes, a pursuit and a boat run. It used the **Series S** profile, **DLSS Quality** from 1280×720 to 1920×1080, hardware RT and **XeSS 2×**. Fast-Stream was set to 8 GiB and VIPT was off.

| Real FPS | Additional FPS from XeSS | Total FPS | Real 1% low | Real frames over 100 ms |
| ---: | ---: | ---: | ---: | ---: |
| 23.20 | 23.11 | 46.31 | 14.09 | 8 of 24,909 |

The 18:24 video was exported at 60 fps. The table covers 1,073.57 seconds of selected play and cinematic intervals. OBS was running. The 1% low fell short of my 15 FPS target. Two separate 1440p runs varied substantially. [See the three sessions, limitations and remaining issues](docs/cuba-libre/hf6-validation.md).

## First launch and saves

1. **Back up your existing Profile folder.** Keep your previous installation. For release tag `v4.6.0-hf6`, the Windows package is `Cuba-Libre-v4.6.0-hf6-Windows-x64.zip` and the matching source archive is `Cuba-Libre-v4.6.0-hf6-source.zip`. Only use a Windows asset if it appears on the project release page. Extract the full package into a new writable folder on an SSD.
2. Open **Cuba Libre.exe**. Review the [Microsoft runtime terms](INSTALL.md#microsoft-runtime-terms). If you agree, check the box and select **I Agree**. Check for **HF6**, choose your existing game installation and keep both supplied D3D12 folders in place. Use **Runtimes** for optional components.
3. Before starting a new game, use **PC Setup → Native Save Manager**. Pick a previous Cuba Libre, Tequila or VODKA profile, or use **Choose folder**. Check the source, slots and dates. **Import replaces the destination story saves as a group.** Each installation keeps its own progress.
4. Let preparation finish. HF6 can reuse compatible caches. A new path, GPU, driver or shader configuration may require additional preparation. Keep the older caches intact.
5. For a first comparison, leave the mods out. Fast-Stream and VIPT start off on clean profiles. Enable the optional 8 GiB SSD cache separately if you want to match this recording. If mod detection cannot verify a safe read, the guard can fall back to ordinary reads.

[Find a missing save](INSTALL.md#find-a-missing-save-first) · [Restore a backup](INSTALL.md#restore-from-this-profile) · [Troubleshooting](INSTALL.md#troubleshooting)

## Reporting a drop

Include your GPU and VRAM, CPU, RAM, driver, output resolution, upscaler, frame generator, route, time of the drop and whether you used OBS. Report real FPS and 1% lows separately from generated frames. Remove account details, paths, saves and personal information before sharing diagnostics.

## What changed from Tequila

This comparison uses [Tequila 0.7.2 at commit 207a096c](https://github.com/recompdev/tequila/tree/207a096cdfc867c6cf7e9d3525ffe75e02b3a330), the original branch point. Later upstream versions may offer some of these features. Tequila provides the underlying Native renderer, hardware RT, upscaling and frame generation.

| Area | Tequila at the branch point | Cuba Libre 4.6.0 HF6 |
| --- | --- | --- |
| Series S | The launcher restricted Native / DLAA. | Offers 1:1 DLAA on supported RTX configurations and adds Quality+ at 1080p. |
| Lighting | Individual quality settings | Original, Smooth and High presets with additional daylight and shadow controls |
| Water, rain and paint | Upstream material and weather effects | Optional water history filtering, rain fade and multi-frame sampling on dry vehicle paint |
| Memory and preparation | Standard residency and pipeline preparation | Adaptive texture reuse, protected cache priorities and per-session diagnostics |
| Installation | Original launcher and profile management | Separate portable profiles, explicit save import, a custom launcher and in-game panels |

## Where the features came from

| Project | Contribution to Cuba Libre |
| --- | --- |
| Tequila | Native D3D12 foundation, RT, upscaling and frame generation. Selected later work on descriptors, streaming reads and DLSS exposure. |
| VODKA and larp-more-better | Runtime and save handling inherited through Tequila. Cuba Libre adds its own portable profile workflow, manager and automatic snapshots. |
| Darner and PengVIn | Water reflection sampling. Darner also informed bounded texture memory reuse. |
| LarpSandwich Native | Windows GPU memory tracking and the Native XeSS integration. |
| Ememas07/tequila and contributors | Temporal sampling for hair and foliage, plus the reference for skipping an unused console RT workspace. |
| Suspect and Beer-XOF | Suspect informed the optional local RT light correction. Beer-XOF contributed indirect lighting work via Tequila. |
| Tequila RC2, EngineHook and contributors | DirectStorage streaming, SSA compiler work, fog tuning and selected input fixes. |
| noasden | VIPT 0.4.2 via the RC2 integration. |

For HF6, [Tequila #154](https://github.com/Ememas07/tequila/pull/154) and [#160](https://github.com/Ememas07/tequila/pull/160) informed the reflection changes. [Tequila #157](https://github.com/Ememas07/tequila/pull/157) informed hair allocation. Darner #1482 and LarpCity #1978 informed the menu and texture retirement policies.

[Full credits and component references](ATTRIBUTION.md)

## Credits and source

Cuba Libre builds on Tequila Private R21. Tequila Engine Optimizations retains its original credit. Thanks to the upstream teams and everyone testing on other systems. This independent project is unaffiliated with Rockstar Games, Take-Two Interactive, Microsoft and the upstream maintainers.

[GPL-3.0-or-later](LICENSE) · [Credits](ATTRIBUTION.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)
