# Cuba Libre &nbsp;·&nbsp; v4.1.0 Stability

**Windows x64 &nbsp; / &nbsp; Native D3D12 &nbsp; / &nbsp; Independent Tequila fork**

> [!IMPORTANT]
> **Optimized specifically for my desktop**
>
> I tune Cuba Libre on an **NVIDIA GeForce RTX 3050 desktop (8 GB VRAM), Intel Core i5-10400F (6 cores / 12 threads), 32 GB RAM, Windows 11 and a 2560×1440 G-SYNC monitor**. My reference profile uses Series S, 1440p DLSS Quality, hardware ray tracing and XeSS frame generation 2×.
>
> I cannot guarantee the same performance, stability or image quality on another system. Drivers, laptop power limits and available memory all matter.

[![Cuba Libre v4.1.0 opening screen with the sunset over the waterfront](docs/cuba-libre/intro.png)](docs/cuba-libre/intro.png)

[Download Windows build](https://github.com/hellsinger-cyber/Cuba-Libre/releases) &nbsp;·&nbsp; [Install on Windows](INSTALL.md) &nbsp;·&nbsp; [Find a missing save](INSTALL.md#find-a-missing-save-first) &nbsp;·&nbsp; [Graphics settings](#graphics-settings) &nbsp;·&nbsp; [Changes from Tequila](#what-changed-from-tequila) &nbsp;·&nbsp; [Build from source](BUILD.md) &nbsp;·&nbsp; [Changelog](CHANGELOG.md)

Cuba Libre is a portable Windows launcher and Native renderer for your own compatible copy of *Grand Theft Auto VI*. It brings lighting, shadow, weather and reflection controls together in Quick Settings. Each installation keeps its own saves, settings, logs and driver cache.

## Bringing your progress over

**Missing a save? Stop before starting a new game.** Each installation normally has its own profile. Selecting the same game directory can still open an empty save list.

1. Close the game and launchers. Copy both profiles somewhere safe. Start with the old shortcut's target and look for `Profile\data\7952987A\saves`. For Tequila, VODKA or a custom path, [check the other locations and backups](INSTALL.md#find-a-missing-save-first).
2. In the new launcher open **PC Setup → Native Save Manager**. Check **Current profile**. Choose the correct source or select a **copy** of the old `saves` folder. Check the **Selected folder** marker, then **Import saves**. Verify the path, slot count, size and date. Cancel if the preview shows zero story slots or the wrong save.
3. **Import replaces all destination story slots together.** It backs up existing destination saves first. Keep your independent copy until you have loaded the right mission. For a dated backup in this installation, use **Backups → Restore**.

Normal **Play** backs up changed, nonempty saves before launch. The latest ten automatic snapshots are kept locally, separately from import and restore backups. These copies cannot recover progress that was already lost. [Full transfer and recovery guide](INSTALL.md#saves-and-updates).

[![Native Save Manager showing an example confirmation](docs/cuba-libre/save-manager.png)](docs/cuba-libre/save-manager.png)

## What changed since v3.7.0

| Area | What changed |
| --- | --- |
| Save Manager | Preview the source, date and story slots. Import or restore with confirmation. Changed saves get a local backup before a normal launch. |
| DLSS | Automatic Super Resolution exposure now uses a lower scale to help preserve fine detail in motion, especially at night. Native DLAA, engine exposure and Ray Reconstruction retain their original scale. |
| Ray tracing | The renderer can skip backing an unused console workspace after checking its owner, layout and memory range. Active DXR buffers keep their existing lifetime. |
| Texture memory | With moderate VRAM headroom the renderer can skip optional texture moves that would require another heap. New uploads and required migrations retain priority. |
| Frame pacing | XeSS can reuse eligible clean frames. Repeated streaming reads can use the existing RAM cache. Session logs separate presentation waits, memory pressure and texture moves. |
| Controls | The launcher shows when a saved setting is on standby and warns when DLSS frame generation may be unavailable. The overlay separates real frames from estimated output. |

**Validation** · The release targets steadier frame times while retaining the existing shader programs, pipeline format and RT settings. Gameplay performance, VRAM savings and image quality in v4.1.0 still need a matched playtest.

## Get started

1. Download `Cuba-Libre-v4.1.0-Windows-x64.zip` from the release assets and extract it to a new writable folder on an SSD. Keep the directory structure intact.
2. Open **Cuba Libre.exe**, choose your own game folder, then run **PC Setup**. D3D12 Agility, SDL3 and XeSS are included. Install optional DLSS components in **Runtimes** if you use DLSS.
3. Choose a profile, press **Play** and let local preparation finish. The first run may take a while. A new path or driver can trigger another cache check.

The archive contains no game files, personal profile, saves or compiled driver cache. For an existing installation, see [Saves and updates](INSTALL.md#saves-and-updates).

| First launch | Ready to play |
| :---: | :---: |
| [![Choosing a game folder](docs/cuba-libre/setup.png)](docs/cuba-libre/setup.png) | [![Play screen showing Series S, Quality and XeSS 2×](docs/cuba-libre/home.png)](docs/cuba-libre/home.png) |

*The screenshots show the compiled 4.1.0 launcher interface with example data. Select an image for a full-size view.*

## Graphics settings

Start with **Series S**, **2560×1440**, **DLSS Quality**, **XeSS 2×**, **hardware RT**, **Smooth** lighting and **0.3** sharpening. The upscaler and frame generator are independent choices.

| Output and mode | Internal resolution | What to expect |
| --- | ---: | --- |
| 1440p · DLSS Quality | 1712×960 | Reference profile |
| 1080p · DLSS Quality | 1280×720 | Lower input pixel count |
| 1080p · DLSS Quality+ | 1360×768 | About 13.3% more input pixels than Quality |
| 1080p · Native / DLAA | 1920×1080 | One-to-one rendering on supported configurations |

Quality+ is specific to 1080p. For 1440p, select a supported mode such as Quality in the launcher. Use **F9** to compare rendered FPS with the estimated output including generated frames. Try the same route with frame generation off before comparing modes.

[![Quick Settings in Cuba Libre 4.1.0, including Smooth lighting, water, car paint, hair and shadow controls](docs/cuba-libre/quick-settings.png)](docs/cuba-libre/quick-settings.png)

## What changed from Tequila

This comparison uses [Tequila 0.7.2 at commit 207a096c](https://github.com/recompdev/tequila/tree/207a096cdfc867c6cf7e9d3525ffe75e02b3a330), the original branch point. Later upstream versions may offer some of these features. Tequila provides the underlying Native renderer, hardware RT, upscaling and frame generation.

| Area | Tequila at the branch point | Cuba Libre 4.1.0 |
| --- | --- | --- |
| Series S | The launcher restricted Native / DLAA. | Offers 1:1 DLAA on supported RTX configurations and adds Quality+ at 1080p. |
| Lighting | Individual quality settings | Original, Smooth and High presets with additional daylight and shadow controls |
| Water, rain and paint | Upstream material and weather effects | Optional water history filtering, rain fade and multi-frame sampling on dry vehicle paint |
| Memory and preparation | Standard residency and pipeline preparation | Adaptive texture reuse, protected cache priorities and per-session diagnostics |
| Installation | Original launcher and profile management | Separate portable profiles, explicit save import, a custom launcher and in-game panels |

## Why choose Cuba Libre?

If you switch between forks, separate profiles let you try this build while leaving the old installation intact. You choose which saves to bring over. The trade-off is that each installation can take up extra disk space and may need its own preparation.

On my 8 GB desktop, I want to keep RT, see which frames the GPU actually renders and adjust light, paint or water independently. The 4.1.0 texture change targets unnecessary allocations when existing memory is fragmented. It leaves the chosen quality settings intact.

**What we measured** · In two controlled fragmentation tests, the texture allocator used **20 instead of 24 MiB** and **160 instead of 192 MiB** with the new check enabled. These are isolated allocations in a test. They do not predict total VRAM use or FPS during a drive. There is no matched benchmark ranking current forks.

## Where the features came from

| Project | Contribution to Cuba Libre |
| --- | --- |
| Tequila | Native D3D12 foundation, RT, upscaling and frame generation. Selected later work on descriptors, streaming reads and DLSS exposure. |
| VODKA and larp-more-better | Runtime and save handling inherited through Tequila. Cuba Libre adds its own portable profile workflow, manager and automatic snapshots. |
| Darner and PengVIn | Water reflection sampling. Darner also informed bounded texture memory reuse. |
| LarpSandwich Native | Windows GPU memory tracking and the Native XeSS integration. |
| Ememas07/tequila and contributors | Temporal sampling for hair and foliage, plus the reference for skipping an unused console RT workspace. |
| Suspect and Beer-XOF | Suspect informed the optional local RT light correction. Beer-XOF contributed indirect lighting work via Tequila. |

[Source files, references and contributor credits](ATTRIBUTION.md#feature-origins)

## Earlier gameplay

Five branded 1080p60 gameplay recordings from **earlier Cuba Libre builds** are available as separate [release downloads](https://github.com/hellsinger-cyber/Cuba-Libre/releases/tag/v3.7.0). The STABLE recording is from v3.3.0. The clips predate v4.1.0. Their 60 fps export rate does not measure rendered FPS.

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

The matching source archive is `Cuba-Libre-v4.1.0-source.zip`. Some internal files keep their upstream names for compatibility. Start the application with **Cuba Libre.exe**.

[GPL-3.0-or-later](LICENSE) &nbsp;·&nbsp; [Third-party notices](THIRD-PARTY-NOTICES.md) &nbsp;·&nbsp; [Build guide](BUILD.md)
