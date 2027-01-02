# Cuba Libre · Third-Party & Upstream Attribution

Cuba Libre v4.6.0 HF6 builds on Tequila Private R21 (47fb312b) and the original [Tequila project](https://github.com/recompdev/tequila). The Cuba Libre changes include the portable launcher, identity, per-install profile setup, release packaging and R21 rendering refinements. Tequila Engine Optimizations retains its original attribution. See [third-party notices](THIRD-PARTY-NOTICES.md) for the accompanying libraries and fonts.

Tequila is free and open-source software distributed under the GNU General Public License v3.0 or later ([LICENSE](LICENSE)).
In addition to Tequila's own development (**recompdev**, **Xmarc**), Tequila builds upon and adapts code and fixes from the following upstream open-source projects and community contributors:

## HF6 and HF5 technical references

- **Compact reflection data.** The Native implementation adapts [aa-stdioh’s Tequila #154](https://github.com/Ememas07/tequila/pull/154) and follows the conservative VIPT policy in [#160](https://github.com/Ememas07/tequila/pull/160). The build step, the normals writer and the shared reader include retain the upstream attribution. See `native/crates/tequila-pc/build_hf6.rs`, `shaders/rays_normals.hlsl`, `shaders/programs/kept_normals.hlsli` and `src/render/renewed/normals.rs`.
- **Hair strand backing.** The implementation in `src/render/hair_pieces.rs` adapts [aa-stdioh’s Tequila #157](https://github.com/Ememas07/tequila/pull/157) (`122fa469`, GPL-3.0-or-later). The layout follows [recompdev/tequila #634](https://github.com/recompdev/tequila/pull/634).
- **Memory lifetime.** Darner #1482 informed the handling of stale pause-menu surfaces. LarpCity #1978 informed the bounded accounting for retiring texture mip levels. Cuba Libre uses its own renderer’s lifetime checks and memory budget.
- **Local work.** HF5 narrows redundant recording and binding operations, prioritizes eight measured pipeline states and adds controller diagnostic checks. HF6 also updates texture placement, XeSS 2× recovery and graphics command-list timing. The standard build retains a Fast-Stream guard for VISE hosts and ships without VISE.

## v4.6.0 Stability HF4 technical references

Cuba Libre adapts selected public Native code from [Ememas07/tequila v1.2.0-rc2](https://github.com/Ememas07/tequila/tree/d0396d1eb9095c14f2454ae4d34975c5cf2e4e42) at commit `d0396d1eb9095c14f2454ae4d34975c5cf2e4e42`, under GPL-3.0-or-later. See the [upstream changelog](https://github.com/Ememas07/tequila/blob/d0396d1eb9095c14f2454ae4d34975c5cf2e4e42/CHANGELOG.md) and [upstream attribution](https://github.com/Ememas07/tequila/blob/d0396d1eb9095c14f2454ae4d34975c5cf2e4e42/ATTRIBUTION.md).

- **Nerr 7.1** contributed the shared async compute context design. Cuba Libre applies its own eligibility checks and worker policy in `engine/threads.rs` and `engine/beside.rs`.
- **Sebastiannnnnnnnnnnnnnnn** contributed the sharded view table optimization in [Ememas07/tequila #110](https://github.com/Ememas07/tequila/pull/110). The local `render/views.rs` adaptation retains the existing slot sweep and eviction checks.
- **thefrizzynero** adapted the SSA shader optimization passes and the fog adjustment from the work of **SavageCore** and **EngineHook**.
- **Fast-Stream Cache** draws on the RC2 implementation by **thefrizzynero** and the work of **SavageCore/EngineHook** (`d20f72b`) and **Volteone/EngineHook-Revamped** (`8246067`, v0.1.4), GPL-3.0-or-later. Their work informed the GDeflate codec, DirectStorage queue, disk index, eviction and fallback reads. Additional upstream credits include **Gamerviciado**, **Leila**, **VIctory**, **larp** and the **Darner** contributors. HF3 adapts the cache to local launch options, mod checks, storage limits and runtime verification.
- **[VIPT 0.4.2](https://github.com/noasden/VIPT)** by **noasden** comes through Tequila RC2. The original project states GPL-3.0-only. Tequila [records the authors' permission](https://github.com/Ememas07/tequila/blob/d0396d1eb9095c14f2454ae4d34975c5cf2e4e42/ATTRIBUTION.md#L86) for GPL-3.0-or-later for the code included there. See the [included shader notes](native/crates/tequila-pc/shaders/vipt/README.md), `build_vipt.rs` and `src/render/vipt/` under `native/crates/tequila-pc/`. Cuba Libre adds local budget checks and the `CUBA_VIPT` and `CUBA_VIPT_SPLIT` controls.
- **[kole07139's input fix](https://github.com/Ememas07/tequila/pull/155)** preserves the keyboard layout across the weapon wheel. More RC2 input changes route scripted camera movement and paired triggers in `native/crates/tequila-input/src/`. **[napfkuchen1's test-camera fix](https://github.com/recompdev/tequila/pull/552)** delays destruction of a released scene camera. HF3 checks the current camera owner before release.
- **Tequila Native's worker polling code** informed the `LARP_PC_JOBS_OPT2` change in `engine/jobs.rs`. Cuba Libre limits it to the default polling schedule.

Cuba Libre adds compute-queue descriptor batching and per-worker upload layout reuse in `render/recorder.rs`, `render/files_card.rs` and `render/files_tiles.rs`. Paths beginning with `engine/` or `render/` are relative to `native/crates/tequila-pc/src/`.

The Cuba Libre HF2 and HF3 changes cover the Fast-Stream loading guard and file lifetimes, memory-pressure checks, and the startup selection and refill logic in `render/ahead.rs` and `render/start.rs`. The ten priority states were identified from a local HF2 session. The release includes no personal pipeline history.

### Microsoft DirectStorage

HF4 adds a Cuba Libre memory growth signal, a bounded search for smaller texture gaps and D3D12 output binding reuse in the Native renderer. It extends the existing Windows memory sampler and resource tracking. HF3’s startup priorities remain in place.

The Windows HF6 package uses [Microsoft.Direct3D.DirectStorage 1.4.0](https://www.nuget.org/packages/Microsoft.Direct3D.DirectStorage/1.4.0) for Windows x64. Keep the following files together under `Play/native/DirectStorage/`.

| Files | Source and terms |
| --- | --- |
| `dstorage.dll` and `dstoragecore.dll` | Microsoft DirectStorage runtime. See the Microsoft DirectStorage SDK software license terms in `LICENSE.txt`. |
| `LICENSE-CODE.txt` | Microsoft copyright notice and MIT license for the code it covers. |
| `distributable_files.txt` | File list from the Microsoft package. |
| `NOTICES.txt` | Third-party notices and information from the Microsoft package. |

Review the supplied terms before distribution. The Microsoft runtime retains its own terms. For the separate Microsoft Direct3D 12 Agility SDK and other dependencies, see [third-party notices](THIRD-PARTY-NOTICES.md).

## v4.2.1 technical references

This hotfix draws on the [Tequila RC1 public source](https://github.com/Ememas07/tequila/tree/manual-1.2.0-rc2) at revision 27310bc, published by Ememas07 and the Tequila contributors under GPL-3.0-or-later. The tag contains RC1 code. Cuba Libre uses the following references under native/crates/tequila-pc/src/render.

- true_native.rs and upscaler.rs adapt the temporal resolution correction after EngineHook. The explicit local scale override remains in effect.
- pace.rs and reflex.rs use the EngineHook and Tequila principle of waiting before input, with local safeguards for generated frames, existing clocks and window focus.
- prepare.rs, finished.rs and driver.rs apply independent Windows and disk checks inspired by Tequila's cache persistence work. Existing local cache formats and the distinction between full and focused preparation are preserved.

## v4.2.0 technical references

- LarpCity v1.4.3, revision 64c1b7de, larp/crates/larp-gpu/src/texheap.rs. The small secondary texture heap inspired a separate, rate-limited D3D12 allocation path in Cuba Libre. Its trigger uses Cuba Libre’s WDDM and queue measurements.
- [CNF v2 settings documentation](https://git.gtahub.st/recklessfish/cnf-v2), sections on pipeline preparation and anisotropic filtering. The optional sampler choice and the ordering of two locally observed disk recipes use Cuba Libre’s own implementation. No executable, shader, pipeline, or texture file from either fork is distributed here.

## Rain Fidelity

The paired precipitation adjustment builds on the existing rain fix by Enlil, kGierek and KetcappDev. See the original credits and license references in `native/crates/tequila-pc/src/engine/rain.rs` in the source tree. The wet image variant extends the existing AMD FidelityFX RCAS path and preserves the shader attribution.

## References for the 1.1.0 changes

- TrustNo1’s Darner [texture residency](https://git.gtahub.st/TrustNo1/Darner/commit/529881de4a94c01b522971e79053730cd2843e4e) and [heap reuse](https://git.gtahub.st/TrustNo1/Darner/commit/738fa445bb6b646a024bc0aa9401339d7f14f081) work informed the bounded texture path.
- DKSuspect’s [Suspect v3.1.1](https://github.com/DKSus17/Suspect/releases/tag/v3.1.1), Native patches f4a069e3 and 356524d6, informed the opt-in local light descriptor handling.
- [Tequila PR #271](https://github.com/recompdev/tequila/pull/271) informed the independent memory diagnostics. Cuba Libre retains its existing budget policy.

## Upstream Projects
- **VODKA** (`skuza-oss/vodka`, up to v0.8.1, GPL-3.0-or-later): base runtime, D3D12 translation layer, shader translator, launcher foundation and its translation system, v0.8.0/v0.8.1 memory, CPU and audio work, 8–10 GB VRAM pool and copy-slab fixes, non-blocking logging, and frame-limit defaults.
- **larp-more-better (LMB)** (up to v0.7.0, GPL-3.0-or-later): stability and crash guards (`crashguard`, `recguard`, `rtultra`, WDDM paging-stall watchdog), visual safety clamps, native ray-tile sorting fixes, whole-refresh VSync, lock-free 64 KiB shadow radix page table, the ray-tile sort group wait and the weather fix.
- **larp-more-better (LMB) v0.8.1 "Beer RR"** (GPL-3.0-or-later): opt-in raw reflections for DLSS Ray Reconstruction, the "Max Ray Tracing" option in Tequila (`LARP_RR_RAW_TITLE=beer`), including the translator's raw sibling programs.
- **larp-more-better (LMB) v0.8.1** (GPL-3.0-or-later): DualSense speaker, police radio, Bluetooth haptics and PS5 feel, ported to Tequila by **Ememas07**.
- **larp-more-better (LMB) v0.8.1** (GPL-3.0-or-later): draw distance held every frame, tree quality above the title's own, hair in the sun's shadow tiles, water disturber order, opt-in `LARP_FG_CAMERA=projection` camera mode, `max_tex_upgrades_per_frame` floor on 12+ GiB cards, and dedicated `PresentQueue` default cleanup.
- **VODKA** v0.9.0 (GPL-3.0-or-later): raw mouse wheel, key binding, settings, launcher configuration, DirectStorage retry and task queue fixes.
- **VODKA** v0.9.1 (GPL-3.0-or-later): the order textures and geometry are read in and the protection of the first two readers, lamp shadow tiles (by **hodenbaer**), two mission crash guards, no heap destroyed on a frame's thread when RAM runs low, SDR after a refused HDR10 swap chain, the DLSS model by graphics card and the Ray Reconstruction model kept with older drivers (by **skuzadev**).
- **VODKA** v0.9.2 (GPL-3.0-or-later): DLSS Neural Rendering relapse backoff (`2fd4ae3d47`, by **hombagay**) and runtime-only SDK path entries in the warm pipeline manifest (`d00d4e7b46`, by **hombagay**).
- **VODKA** `3592afcf` (GPL-3.0-or-later): the Aspect ratio choice of the launcher and the longer list of resolutions (by **skuzadev**).
- **Whiskey** (`nerofrizzy`, GPL-3.0-or-later): core v0.4.0 performance, streaming, shader, and submission optimization work, subrender worker expansion, and paired shadow improvements.
- **NEAT** (`clemthohere/NEAT-Xbox-compatibility-layer`, v0.2.0, GPL-3.0-or-later): opt-in raw sun and lamp shadows for Ray Reconstruction and the RR guide decode fix.
- **larp-weather-fix** (`sov87`, GPL-3.0-or-later, via larp-more-better): the weather cycle fix.
- **Beer** (`readmet3xt-lab/Beer-by-Foxhound`), **Darner** (`tyr0nsur/Darner`) and **DarlingLucia** (GPL-3.0-or-later): smaller fixes adapted in earlier releases.

## Libraries & Community Contributions
- **D3D12 Memory Allocator (D3D12MA)** by **AMD** (MIT): GPU memory allocation backend (see `licenses/D3D12MA-LICENSE.txt` and `licenses/D3D12MA-NOTICES.txt`).
- **Unbounded** (The Unbounded Project Authors), SIL Open Font License 1.1: launcher and in-game overlay display type (see `launcher/src/fonts/` and `crates/larp-gpu/src/overlay/fonts/`).
- **VI-Ultrawide** by **outcome**: ultrawide aspect-ratio support (see `licenses/VI-Ultrawide-CREDITS.txt`).
- **VIrage** (`VIrage-bench/VIrage`, GPL-3.0-or-later): headless benchmark harness and flight routes used for Tequila v0.7 performance, streaming, and soak verification.
- **LarpCity** (`gamingwithhomie69/larpcity`), **deebsy**, **SASKOMANDO** & **wh0am-i**: warm pipeline manifest foundation and mod loader support.
- **PadLights** (`WaterFB/PadLights`): light colours of third-party RGB controllers, used with **WaterFB**'s permission and adapted by **Ememas07**.
- **Ememas07**: DualSense light bar and audio port, DualSense speaker over Bluetooth, controller light settings, Photo Mode pictures, Discord Rich Presence, mod loading order.
- **CubanLegend**: FPS caps above 60 without Frame Generation.
- **moistman7**: ultrawide pause map.
- **Katkat95**: shader progress speed and time left, launcher top bar, number fields and French texts.
- **lobomfz** (`VIctory-xmem`): memory utilities.
- **@ddxsuperman**: `LARP_HEAP_DIRECT` direct-heap path.
- **tomk134**: experimental Reflex Frame Warp support.
- **Yol**, **Mj** & **Toxik**: in-game testing of the 0.4.3 T-pose fix.
- **Devcloud**: tracking down the 0.4.3 ASI mod clash.
- **Devcloud**, **saintsrfb**, **Dark**, **Wr250r**, **exotxmarzog** & **Aces**: testing the 0.5.0 builds (stutters, crashes, DLSS 5, Support Bundles).
- **Community testers on Fluxer**: live testing, bug reports, and validation across 6–16 GB+ GPUs.

## The native version (`native/`, `crates/larp-pack`, `crates/larp-archive`)

- **Hustler** by CoinTosser (`git.gtahub.st/skodar/CoinTosser`, GPL-3.0-or-later): the game as a Windows program with its own Direct3D 12 renderer, input, sound and system parts, and the binding planner of its converter.
- **Darner** by TrustNo1 (`git.gtahub.st/TrustNo1/Darner`, v2026.12.23.01, GPL-3.0-or-later): the tools that make the program, the shader pack and the pipeline list from the player's own files, the fallback to the classic version, and most of the settings, DLSS, Ray Reconstruction, neural rendering, frame generation, Reflex, HDR and Frame Warp parts of the native renderer. Imported from the state before `632723e2`; its multiplayer was left out.
- **Tequila v0.7.2** adds to that, all GPL-3.0-or-later: from **Darner** (later commits: anisotropic filtering, writable sRGB views, decal tiles, HDR sharpening, colour temperature, finer textures, neural rendering controls, the list of trophies and when they count, Streamline checks, Radeon and cards without ray tracing, stuck buttons), **Nerr** 7.1 / beef-71 (texture views and panels), **larp-more-better (LMB) v0.9.0** (audio ring, save deadline, phone exposure, vignette, moving objects in ray tracing, loading cap, first-person shortcut, the idea of the Mods page), **ssobii2** (#57), **spidercraft** (#60), **timorjay** (#70), **Stervakim** (#91) and **Ememas07** (#35, #52, #66, #67, #73, #74, #75, #95, #96).
- **LarpSandwich Native** by MochaMishu (`git.gtahub.st/MochaMishu/LarpSandwich_Native`, v0.1.7-beta, GPL-3.0-or-later): the ideas of a list of often drawn pipelines and of keeping the driver's own compile threads on one core, even steps between generated pictures, XeSS frame generation as the native renderer uses it (by way of MrEikka's jaxe), ordinary memory for cards without Resizable BAR, and the form VI-Ultrawide's patches (by outcome) have in `engine/wide.rs`. Each place in the code names it.
- **Prosecco** (`git.gtahub.st/prosseco/Prosecco`, v6.5.0, GPL-3.0-or-later) via [FarelX #161](https://github.com/recompdev/tequila/pull/161) — Native fullest-fit tile allocation, smaller heaps, field gap selection and five-tier upload pacing, adapted to the Private DXGI budget.
- **ardu01** ([#163](https://github.com/recompdev/tequila/pull/163), GPL-3.0-or-later) — roughness and neighbourhood filters for raw reflections, shader and tests.
- Opus 1.5.2 (`native/third-party/opus-1.5.2`, BSD-3-Clause).
- **Tequila PR [#171](https://github.com/recompdev/tequila/pull/171)** (Ememas07, upstream contributors and Darner, GPL-3.0-or-later) — selected pipeline preparation, recovery, D3D12 runtime, texture allocation, transfer and command recording changes, adapted for Private.
- **Ememas07** ([569ddfe](https://github.com/recompdev/tequila/commit/569ddfe3a4e1542f19d30a3531ba1c1d3d225e2a), GPL-3.0-or-later) — upper limit on soft sun shadow filter width, adapted for Private R4.
- **Darner / TrustNo1 and PengVIn (Panzanella)** ([7eff0099](https://git.gtahub.st/TrustNo1/Darner/src/commit/7eff00991daebd878f74a6fe1694925d005a0aa9/native/crates/darner-pc/src/render/smooth/water.rs), GPL-3.0-or-later) — water reflection gather, shader and tests, adapted for Private R4.
- **Sebastiannnnnnnnnnnnnnnn** ([#176](https://github.com/recompdev/tequila/pull/176), [#177](https://github.com/recompdev/tequila/pull/177), GPL-3.0-or-later) — Max RT distance checks during pauses and decommit retries around refused pages.
- **Sebastiannnnnnnnnnnnnnnn** ([#182](https://github.com/recompdev/tequila/pull/182), [#183](https://github.com/recompdev/tequila/pull/183), GPL-3.0-or-later) — empty-text handling and typed null descriptors, adapted to Private R5 lazy depth views.

## v2.1.0 Native performance work

The bounded barrier storage and descriptor sweep draw on [Tequila Native PR #392](https://github.com/recompdev/tequila/pull/392) by MagdalenaBaie, reviewed at 78a0b9b7. The local implementations retain Cuba Libre's descriptor types and resource lifetime checks. The worker state restoration follows the [prior upstream wait logic](https://github.com/recompdev/tequila/blob/dc9231d5cbbde13a357e1c938f038ff3d7272c9a/native/crates/tequila-pc/src/engine/futex.rs#L438-L474). The Tequila license and existing notices continue to apply.

## Cuba Libre v3.1.0

Adapted from [Tequila Native v1.0.1-rc1](https://github.com/Ememas07/tequila/releases/tag/v1.0.1-rc1), GPL-3.0-or-later.

- [freshdyn0, PR 87](https://github.com/Ememas07/tequila/pull/87), after LarpSandwich Native. The temporal index for hair, foliage and soft shadow edges is extended on identified full writes in long_noise.rs.
- [Compute readbacks](https://github.com/Ememas07/tequila/commit/e44208d6), originally 600fda25. Separate counters for compute and graphics queues, including both queue orders in recorder tests.
- [RR surface lifetime](https://github.com/Ememas07/tequila/commit/92369937), adapted from Darner fdfb78aa by trustno1-coder. The retirement guard covers Cuba Libre's map handoff as well.

## Native rendering in v3.5.0

The optional hair translator, distance stability for RT reflections and indirect lighting are adapted from [Tequila v1.1.0](https://github.com/recompdev/tequila/tree/v1.1.0) under GPL-3.0-or-later. The indirect-light shader credits [Beer-XOF](https://git.gtahub.st/Beer-XOF/Beer) and the original contributors in its source. Cuba Libre adds local pack compatibility checks, a separate hair file, controls and tests.

## From v3.7.0 through v4.1.0

- [Tequila #570](https://github.com/recompdev/tequila/pull/570) inspired selective reuse of larger stream reads within the existing RAM budget.
- [Tequila #615](https://github.com/recompdev/tequila/pull/615) informed the automatic DLSS Super Resolution exposure adjustment. Cuba Libre retains a scale of 1.0 for Native DLAA.
- [Ememas07 #153](https://github.com/Ememas07/tequila/pull/153) by aa-stdioh informed the guarded omission of physical backing for an unused console ray builder buffer.
- The Native Save Manager extends the existing save import work credited in `launcher/src-tauri/src/saves.rs` to tequila-smooth, VODKA and larp-more-better. Cuba Libre adds the launcher controls, adjacent installation discovery and verified pre-launch snapshots.
