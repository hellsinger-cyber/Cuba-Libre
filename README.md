# Cuba Libre &nbsp;·&nbsp; v3.7.0 Stability

**Windows x64 &nbsp; / &nbsp; Native D3D12 &nbsp; / &nbsp; Independent Tequila fork**

> [!IMPORTANT]
> **Optimized specifically for my desktop**
>
> I tuned Cuba Libre on an **NVIDIA GeForce RTX 3050 desktop (8 GB VRAM), Intel Core i5-10400F (6 cores / 12 threads), 32 GB RAM, Windows 11 and a 2560×1440 G-SYNC monitor**. My reference profile uses 1080p DLSS Quality+, XeSS 2× and hardware ray tracing.
>
> These specifications describe my development PC. I cannot guarantee the same frame rate, stability or image quality on another PC. Laptop power limits, GPU drivers and available memory can change the results.

[![Cuba Libre v3.7.0 opening screen with the sunset over the waterfront](docs/cuba-libre/intro.png)](docs/cuba-libre/intro.png)

[Download v3.7.0](https://github.com/hellsinger-cyber/Cuba-Libre/releases/tag/v3.7.0) &nbsp;·&nbsp; [Install on Windows](INSTALL.md) &nbsp;·&nbsp; [Graphics settings](#graphics-settings) &nbsp;·&nbsp; [Changes from Tequila](#what-changed-from-tequila) &nbsp;·&nbsp; [Build from source](BUILD.md) &nbsp;·&nbsp; [Changelog](CHANGELOG.md)

Cuba Libre is a portable Windows launcher and Native renderer for your own compatible copy of *Grand Theft Auto VI*. It brings lighting, shadow, weather and reflection controls together in Quick Settings. Each installation keeps its own saves, settings, logs and driver cache.

## What changed in 3.7.0

A mission exposed two separate issues. One frame spent nearly a second waiting for a pipeline. Later, an entire sequence became harder to render. This release treats them separately.

| Area | Change |
| --- | --- |
| Pipeline preparation | One previously delayed graphics pipeline moves forward when its exact variant is already cached. The warm-up budget stays the same. |
| Draw commands | The renderer skips redundant stencil updates when the value sent to D3D12 stays the same. |
| Diagnostics | At 1080p Quality+, sampled work is split into direct, indirect and mixed draw runs. The log also records changes to the shadow levels applied by the engine. |

**Validation** · The RTX 3050 accepted all four cache entries added in the reference session. The standalone XeSS test covered 1360×768 input and 1920×1080 output. These checks cover compatibility. **Gameplay performance for 3.7.0 is unmeasured.** The version keeps the existing shader programs, RT options and cache format.

## Get started

1. Download `Cuba-Libre-v3.7.0-Windows-x64.zip` from the release assets and extract it to a new writable folder on an SSD. Keep the directory structure intact.
2. Open **Cuba Libre.exe**, choose your own game folder, then run **PC Setup**. D3D12 Agility, SDL3 and XeSS are included. Install optional DLSS components in **Runtimes** if you use DLSS.
3. Choose a profile, press **Play** and let local preparation finish. The first run may take a while. A new path or driver can trigger another cache check.

The archive contains no game files, personal profile, saves or compiled driver cache. For an existing installation, see [Saves and updates](INSTALL.md#saves-and-updates).

| First launch | Ready to play |
| :---: | :---: |
| [![Choosing a game folder](docs/cuba-libre/setup.png)](docs/cuba-libre/setup.png) | [![Play screen showing Series S, Quality+ and XeSS 2×](docs/cuba-libre/home.png)](docs/cuba-libre/home.png) |

*The screenshots show the compiled 3.7.0 launcher interface with example data. Select an image for a full-size view.*

## Graphics settings

The reference profile uses **Series S**, **1920×1080**, **DLSS Quality+**, **XeSS 2×**, **hardware RT**, **Smooth** lighting and **0.3** sharpening. The upscaler and frame generator are independent choices.

| Mode at 1080p | Internal resolution | What to expect |
| --- | ---: | --- |
| DLSS Quality | 1280×720 | Lower input pixel count |
| DLSS Quality+ | 1360×768 | About 13.3% more input pixels than Quality |
| Native / DLAA | 1920×1080 | One-to-one rendering on supported configurations |

Quality+ is specific to 1080p. For 1440p, select a supported mode such as Quality in the launcher. Use **F9** to compare rendered FPS with the estimated output including generated frames. Try the same route with frame generation off before comparing modes.

[![Quick Settings in Cuba Libre 3.7.0, including Smooth lighting, water, car paint, hair and shadow controls](docs/cuba-libre/quick-settings.png)](docs/cuba-libre/quick-settings.png)

## What changed from Tequila

This comparison uses [Tequila 0.7.2 at commit 207a096c](https://github.com/recompdev/tequila/tree/207a096cdfc867c6cf7e9d3525ffe75e02b3a330), the original branch point. Later upstream versions may offer some of these features. Tequila provides the underlying Native renderer, hardware RT, upscaling and frame generation.

| Area | Tequila at the branch point | Cuba Libre 3.7.0 |
| --- | --- | --- |
| Series S | The launcher restricted Native / DLAA. | Offers 1:1 DLAA on supported RTX configurations and adds Quality+ at 1080p. |
| Lighting | Individual quality settings | Original, Smooth and High presets with additional daylight and shadow controls |
| Water, rain and paint | Upstream material and weather effects | Optional water history filtering, rain fade and multi-frame sampling on dry vehicle paint |
| Memory and preparation | Standard residency and pipeline preparation | Adaptive texture reuse, protected cache priorities and per-session diagnostics |
| Installation | Original launcher and profile management | Separate portable profiles, explicit save import, a custom launcher and in-game panels |

## Earlier gameplay

Five branded 1080p60 gameplay recordings from **earlier Cuba Libre builds** are available as separate [release downloads](https://github.com/hellsinger-cyber/Cuba-Libre/releases/tag/v3.7.0). The STABLE recording is from v3.3.0. These videos do not demonstrate v3.7.0 performance; 60 fps is the video export rate, not measured rendered FPS.

## Reference PC

| Component | Development system |
| --- | --- |
| GPU | NVIDIA GeForce RTX 3050 desktop · 8 GB |
| CPU | Intel Core i5-10400F · 6 cores / 12 threads |
| Memory | 32 GB |
| Display | 2560×1440 · G-SYNC |
| OS | Windows 11 x64 |

This is the reference machine for development. Check the [installation requirements](INSTALL.md#before-you-start) for compatibility. Frame times vary with traffic, weather, the scene and the state of the local cache.

## Credits and source

Cuba Libre builds on Tequila Private R21. Thanks to **recompdev**, **Xmarc**, the **VODKA** team, **Darner** and the [upstream contributors](ATTRIBUTION.md). Tequila Engine Optimizations retains its original credit. This fork is independent of Rockstar Games, Take-Two Interactive, Microsoft and the upstream maintainers.

The matching source archive is `Cuba-Libre-v3.7.0-source.zip`. Some internal files keep their upstream names for compatibility. Start the application with **Cuba Libre.exe**.

[GPL-3.0-or-later](LICENSE) &nbsp;·&nbsp; [Third-party notices](THIRD-PARTY-NOTICES.md) &nbsp;·&nbsp; [Build guide](BUILD.md)
