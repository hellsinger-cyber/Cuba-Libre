# Cuba Libre v4.6.0 Stability HF4 · Texture memory and frame pacing

**Windows x64 · Native D3D12 · Prerelease**

A fast drive on HF3 exposed a problem that the usual VRAM meter can hide. The renderer had 101 MiB of free texture space spread across many gaps. The largest was only 3.8 MiB. HF4 tries to leave more room for the next large upload.

**Fast-Stream loading crash fix (introduced in HF2, retained in HF4).** We fixed a bug that could close a cache file while the GPU was still reading it. DirectStorage now keeps the file open until the GPU finishes. In one HF4 session on the reference RTX 3050, the game loaded with the 8 GiB cache enabled and the read-failure counter stayed at zero.

- **Earlier warning.** On eligible 8 GB NVIDIA cards, the renderer watches for rising memory demand and shrinking headroom. It can prioritize space that is already safe to reuse.
- **Tighter texture placement.** Small uploads can use a smaller gap in a ready heap. The search is bounded and keeps the existing memory budget and texture detail.
- **Fewer repeated graphics commands.** D3D12 can keep identical color and depth targets bound. Clears, draws and necessary state changes still run.

One synthetic upload test used two 32 MiB blocks instead of three. **Real FPS, 1% lows and visual quality still need a matched HF4 gameplay comparison.** HF4 retains the HF3 startup priorities, shader recipe, hardware RT and image settings.

**Players** should download `Cuba-Libre-v4.6.0-hf4-Windows-x64.zip`. Developers can use `Cuba-Libre-v4.6.0-hf4-source.zip`. Compare the SHA-256 hash of your download with `SHA256SUMS.txt`.

> **Keep your previous installation.** Back up both profiles with the game and launchers closed. Extract into a fresh writable folder and run **Cuba Libre.exe**. The launcher should say **Stability HF4**. You need your own compatible game installation. Check the [installation guide](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf4/INSTALL.md) before your first run.

**First launch.** Review the Microsoft Agility SDK and DirectStorage terms, even if Fast-Stream is Off. If you agree, check the box and select **I Agree**. **Decline & Exit** closes the launcher. Acceptance is stored locally for this Windows account. The launcher asks again if the terms change.

## Pipeline preparation and loading

- HF4 retains the HF3 warm-up. It recognizes only exact matches in a compatible cache. Protected entries keep their priority. The queue can draw from the existing optional reserve of up to 768 candidates even if one batch finishes before the next arrives. **Play Now**, time limits and memory safeguards remain active.
- Fast-Stream waits for 32 consecutive world frames before reading or filling the cache. A detected batch failure switches subsequent reads back to the ordinary path for that session. If loading fails, close the game and retry with **Quick Settings → Fast-Stream Cache → Off**.
- Keep your previous cache. A new path, GPU driver or upgrade from v4.1.0 can still require preparation. A clean installation does not automatically inherit earlier profiles or caches.

## What’s new since the v4.1.0 prerelease

- **Fast-Stream Cache** starts **Off** in a clean profile. Choose 8, 16, 32 GiB or Full if you want to test it. A new 8 GiB store requires 48 GiB free on the cache drive, including a 40 GiB reserve. Full is uncapped and estimated at roughly 190 GiB. Enabled modes fill during gameplay after the loading guard clears. There is no separate offline prebuilder. Unsupported configurations, detected mods and memory pressure can keep textures on the ordinary read path.
- **Adaptive Water** uses the Fidelity filter when memory allows. It can release water history buffers after sustained pressure and resume after recovery. Original and Fidelity remain selectable.
- **Texture memory and pipelines** use smaller allocations for eligible urgent uploads, look for reusable gaps under sustained pressure on supported 8 GB NVIDIA cards and prioritize selected slow cached states. Shader or driver changes can still require preparation.
- **Native resolution and timing** separate Upscaler Off with 1:1 TAA on supported outputs from Native / DLAA. The revised frame-limit wait only applies when other pacing systems, including frame generation and Reflex, are inactive.
- **Async compute and CPU work** include grouped descriptor copies, less contention on view lookups and reuse of upload layouts. On the reference CPU, Auto can use six recording workers with five shared compute contexts. It can fall back to the existing pool.
- **Shaders and lighting** include eight default NVIDIA SSA optimization passes and EngineHook fog tuning. **VIPT 0.4.2** adds optional path tracing with Light, Normal, High, Max and split view. Leave it Off for the reference run. It depends on compatible NVIDIA hardware, DLSS or DLAA, active Ray Reconstruction and adequate VRAM. It can be expensive.
- **Input and cameras** preserve the keyboard layout after the weapon wheel, adjust mouse and paired trigger input in scripted scenes and minigames, and delay benchmark camera cleanup.

## Keep your saves

Each installation has its own profile. In the new launcher, open **PC Setup → Native Save Manager**. Select the old Cuba Libre, Tequila or VODKA source or use **Choose folder**. Check the folder, story slots and last save date. **Confirm import replaces the destination story saves as a group.** The source is left in place. If the preview is empty or wrong, cancel. [Missing saves and backups](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf4/INSTALL.md#find-a-missing-save-first)

## Test setup and limits

My reference system is an **RTX 3050 desktop 8 GB, Intel Core i5-10400F, 32 GB RAM, Windows 11 and 1440p G-SYNC**. I use Series S, DLSS Quality at 2560×1440 output (1712×960 internal), hardware RT, XeSS 2×, Smooth lighting and Adaptive water. Other systems may perform differently.

The technical checks covered 91 selected launcher tests and 51 Native and GPU test groups. The driver accepted 187 distinct archived pipeline states. The 748 checked shader files matched HF3. No personal profiles, shader caches, game files, keys or optional NVIDIA downloads are bundled.

## How to help test

For a useful report, repeat a matching scene after preparation. Keep Fast-Stream, VIPT, RT and frame generation unchanged. Include the build, GPU, driver, real FPS, 1% lows, frame times, VRAM and any missing effects. List generated FPS separately. Remove private paths before sharing logs.

Cuba Libre is an independent Tequila fork. Credit to the Tequila and RC2 contributors, EngineHook, noasden for VIPT, Darner, VODKA, PengVIn and the other contributors listed in the [credits](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf4/ATTRIBUTION.md). This release integrates selected upstream changes. The broader experimental script and physics set is excluded.

[Changelog](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf4/CHANGELOG.md) · [Test details](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf4/docs/cuba-libre/hf4-validation.md) · [Build guide](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf4/BUILD.md)

## Verify HF4

1. **Baseline.** Choose Fast-Stream Off and VIPT Off. Match the same route through traffic on both builds and compare the drive before, during and after a chase. Keep DLSS Quality, hardware RT and XeSS 2× unchanged. Verify the selected worker mode in the Native log. Let preparation finish. Note time to play, waits above 100 ms and whether the same stall recurs on a second drive.
2. **Texture reuse.** Enable 8 GiB Fast-Stream with adequate free space. Repeat the same drive to populate and reuse the store. Record cache hits, misses, failures and frame times separately for each run. Check for late textures, repeated stalls or new pop-in.
3. **Lighting.** Test VIPT separately on an eligible system. Start with Light and enable split view. A request or `VIPT: ready` only shows setup progress. Look for `VIPT: the light is ours` and check for subsequent fallback lines. Compare reflections, local shadows and moving characters on both sides. If Ray Reconstruction or memory requirements keep VIPT inactive, record that outcome.
4. **Input and stability.** Try a non-default controller layout. Check Shift, Ctrl, Space and R immediately after closing the weapon wheel. Check mouse aim and trigger actions in a scripted scene, normal movement afterwards and the return from a benchmark camera.
