# Cuba Libre · v4.6.0 Stability HF4

**Texture memory & frame pacing** &nbsp;·&nbsp; Windows x64 &nbsp;·&nbsp; Native D3D12 &nbsp;·&nbsp; Prerelease

[Download for Windows](https://github.com/hellsinger-cyber/Cuba-Libre/releases/tag/v4.6.0-hf4) &nbsp;·&nbsp; [Install](INSTALL.md) &nbsp;·&nbsp; [Transfer saves](INSTALL.md#saves-and-updates) &nbsp;·&nbsp; [Release notes](RELEASE-NOTES.md) &nbsp;·&nbsp; [Build from source](BUILD.md)

Cuba Libre is an independent Tequila fork for your own compatible copy of *Grand Theft Auto VI*. It runs on Windows x64 using the Native D3D12 renderer. You supply the game files.

![Cuba Libre v4.6.0 HF4. VRAM management for busy streets.](docs/cuba-libre/major-update.png)

> [!IMPORTANT]
> **I tune this fork on a desktop RTX 3050 with 8 GB VRAM, an i5-10400F and 32 GB RAM.** I use Windows 11 and a 2560×1440 G-SYNC monitor. The technical tests below ran on this PC. Other PCs, especially laptops, may behave differently. I can’t promise a particular frame rate or stability on your hardware.

## What changed in HF4

In a busy chase on HF3, the GPU needed another 623 MiB in about three seconds. At one point the texture heaps had 101 MiB free, yet the largest gap was just 3.8 MiB. A large upload could still require another allocation.

| What HF4 does | What stays the same |
| --- | --- |
| Watches for a sustained rise in demand while free space shrinks on eligible 8 GB NVIDIA cards. | The Windows memory budget, texture detail and existing safety limits. |
| Places eligible uploads up to 4 MiB in smaller, ready gaps when that preserves a larger block. | Live textures stay in place. The normal allocation path remains available. |
| Skips duplicate D3D12 calls when the same color or depth targets are still bound. | Required transitions, clears and draws still run. |

One controlled upload sequence needed two 32 MiB blocks instead of three. **We haven’t measured a gameplay FPS or 1% low improvement in HF4 yet.** See the [test details](docs/cuba-libre/hf4-validation.md) for what the result means.

**Fast-Stream loading crash.** HF4 keeps the HF2 fix that holds cache files open until the GPU finishes reading them. One HF4 session with the 8 GiB cache loaded successfully and logged zero Fast-Stream read errors.

**Let the first preparation finish.** HF4 retains HF3’s pipeline warm-up. Compatible shader and pipeline data can be reused. A new folder, driver change or upgrade from v4.1.0 can require preparation. Keep your old installation and caches.

## What changed since v4.1.0

| Feature | What you can try |
| --- | --- |
| **Fast-Stream Cache** | Revisit the same route. DirectStorage 1.4 can decompress cached textures on the GPU. **Off by default**. When enabled, it waits for the world to load. The 8, 16 and 32 GiB options use SSD space. Full mode can grow much larger. |
| **Adaptive Water** | Keep the Fidelity water filter while memory allows. During sustained pressure the renderer releases its history after GPU work completes, then restores it when there is room. |
| **Native resolution** | Choose **Upscaler Off** for 1:1 temporal AA on supported resolutions. **Native / DLAA** is a separate choice. Explicit scale overrides can change the result. |
| **Streaming and pipelines** | Small uploads can reuse gaps in texture memory. Compatible, previously slow pipeline states can move forward in the existing preparation queue. |
| **Async compute and shaders** | Eligible CPUs can share recording contexts. The NVIDIA shader compiler path has eight SSA optimization passes and the renderer includes EngineHook fog tuning. |
| **VIPT 0.4.2** | Try **Light** through **Max** or use split view. Path tracing starts **Off**. It requires compatible NVIDIA hardware, DLSS or DLAA, active Ray Reconstruction and enough VRAM. |
| **Controls** | The weapon wheel preserves the keyboard layout. Scripted camera input, paired triggers and benchmark camera cleanup also changed. |

Read the [version-by-version changes](CHANGELOG.md) for v4.2.0 through HF4, including the conditions for the frame limiter, memory safeguards and worker selection.

## First launch and saves

1. **Back up your current Profile folder.** Keep your previous installation. Download `Cuba-Libre-v4.6.0-hf4-Windows-x64.zip` and extract the whole archive into a new writable folder on an SSD.
2. Open **Cuba Libre.exe**. Review the [Microsoft runtime terms](INSTALL.md#microsoft-runtime-terms). If you agree, check the box and select **I Agree**. Look for **Stability HF4** and choose your existing game installation. Keep both D3D12 folders as supplied. Install optional DLSS components in **Runtimes** if needed.
3. Before starting a new game, open **PC Setup → Native Save Manager**. Select the old Cuba Libre, Tequila or VODKA profile, or use **Choose folder**. Check the source, slots and date before you confirm. **Import replaces the destination story saves as a group.** Each installation keeps its own progress.
4. Let shader preparation finish. Existing compatible entries can be reused. A new install path, GPU driver or shader recipe can require more work. Keep your older caches intact.

[Find a missing save](INSTALL.md#find-a-missing-save-first) · [Restore a backup](INSTALL.md#restore-from-this-profile) · [Troubleshooting](INSTALL.md#troubleshooting)

## Graphics settings

| Reference setting | Value |
| --- | --- |
| Console profile and output | Series S · 2560×1440 |
| Upscaler | DLSS Quality · 1712×960 internal |
| Frame generation | XeSS 2× |
| Lighting | Hardware RT · Smooth · Adaptive water |
| Texture cache | Optional Fast-Stream 8 GiB · at least 48 GiB free for a new store |
| Workers | Auto · async compute enabled |
| Path tracing | VIPT Off for the reference run |

The table shows my reference setup. A fresh profile selects workers automatically and starts with **Fast-Stream Off** and **VIPT Off**. The game files, my profile, personal saves, shader cache and recorded sessions are excluded.

## How to compare the update

Start with the same save, route, settings and weather. Complete preparation, repeat a high-speed chase through traffic and compare the drive before, during and after the slowdown. Separate the first drive from repeat drives. Keep Fast-Stream and VIPT fixed throughout the comparison.

For a separate texture test, try Fast-Stream **Off** and repeat twice with **8 GiB**. On the second pass check whether `sum_v46_stream_hits` increases. The message `v46_stream=ready` only confirms that the store opened.

If you report a stutter, include the GPU and VRAM, CPU, RAM, driver, resolution, upscaler, frame generator, route, **real FPS**, 1% lows and timing of the drop. Report generated frames separately. Remove personal paths and account information before sharing logs.

## What changed from Tequila

This comparison uses [Tequila 0.7.2 at commit 207a096c](https://github.com/recompdev/tequila/tree/207a096cdfc867c6cf7e9d3525ffe75e02b3a330), the original branch point. Later upstream versions may offer some of these features. Tequila provides the underlying Native renderer, hardware RT, upscaling and frame generation.

| Area | Tequila at the branch point | Cuba Libre 4.6.0 HF4 |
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

[Full credits and component references](ATTRIBUTION.md)

## Earlier gameplay

The [five branded clips from v3.7.0 and earlier](https://github.com/hellsinger-cyber/Cuba-Libre/releases/tag/v3.7.0) show previous builds. The 60 fps export rate is a video setting. The clips predate HF4.

## Reference PC

RTX 3050 desktop 8 GB · Core i5-10400F (6 cores / 12 threads) · 32 GB RAM · Windows 11 · 1440p G-SYNC

## Credits and source

Cuba Libre builds on Tequila Private R21. Tequila Engine Optimizations retains its original credit. Thanks to the upstream teams and everyone testing on other systems. This independent project is unaffiliated with Rockstar Games, Take-Two Interactive, Microsoft and the upstream maintainers.

[Matching source archive](https://github.com/hellsinger-cyber/Cuba-Libre/releases/download/v4.6.0-hf4/Cuba-Libre-v4.6.0-hf4-source.zip) · [GPL-3.0-or-later](LICENSE) · [Credits](ATTRIBUTION.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)
