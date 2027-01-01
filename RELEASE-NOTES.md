# Cuba Libre v4.6.0 Stability HF3 · Major update

**Windows x64 · Native D3D12 · Prerelease**

HF2 sometimes paused for over a second during a drive. Even with the data on disk, the driver still needed time to create a usable graphics pipeline. HF3 moves ten matching variants earlier in startup and keeps the preparation queue moving between batches. The trade-off is potentially longer preparation. HF3 keeps the HF2 shader recipe, RT and graphics settings.

**Players** should download `Cuba-Libre-v4.6.0-hf3-Windows-x64.zip`. Developers can use `Cuba-Libre-v4.6.0-hf3-source.zip`. Compare the SHA-256 hash of your download with `SHA256SUMS.txt`.

> **Keep your previous installation.** Back up both profiles with the game and launchers closed. Extract into a fresh writable folder and run **Cuba Libre.exe**. The launcher should say **Stability HF3**. You need your own compatible game installation. Check the [installation guide](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf3/INSTALL.md) before your first run.

## Pipeline preparation and loading

- HF3 recognizes only exact matches in a compatible cache. Protected entries keep their priority. The queue can draw from the existing optional reserve of up to 768 candidates even if one batch finishes before the next arrives. **Play Now**, time limits and memory safeguards remain active.
- HF2 keeps DirectStorage file references alive until GPU completion. It delays texture cache work until the world is active and uses normal reads after a detected batch failure. If loading fails, close the game and retry with **Quick Settings → Fast-Stream Cache → Off**.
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

Each installation has its own profile. In the new launcher, open **PC Setup → Native Save Manager**. Select the old Cuba Libre, Tequila or VODKA source or use **Choose folder**. Check the folder, story slots and last save date. **Confirm import replaces the destination story saves as a group.** The source is left in place. If the preview is empty or wrong, cancel. [Missing saves and backups](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf3/INSTALL.md#find-a-missing-save-first)

## Test setup and limits

My reference system is an **RTX 3050 desktop 8 GB, Intel Core i5-10400F, 32 GB RAM, Windows 11 and 1440p G-SYNC**. I use Series S, DLSS Quality at 2560×1440 output (1712×960 internal), hardware RT, XeSS 2×, Smooth lighting and Adaptive water. Other systems may perform differently.

The RTX 3050 accepted all 187 sampled pipeline variants in isolated checks, including the ten targeted here. Three simulated histories placed those ten at positions 178–187. A repeat run with the newest history may already have them. **There is no controlled HF3 gameplay result for real FPS or 1% lows yet.** No personal profiles, shader caches, game files, keys or optional NVIDIA downloads are bundled.

## How to help test

For a useful report, repeat a matching scene after preparation. Keep Fast-Stream, VIPT, RT and frame generation unchanged. Include the build, GPU, driver, real FPS, 1% lows, frame times, VRAM and any missing effects. List generated FPS separately. Remove private paths before sharing logs.

Cuba Libre is an independent Tequila fork. Credit to the Tequila and RC2 contributors, EngineHook, noasden for VIPT, Darner, VODKA, PengVIn and the other contributors listed in the [credits](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf3/ATTRIBUTION.md). This release integrates selected upstream changes. The broader experimental script and physics set is excluded.

[Changelog](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf3/CHANGELOG.md) · [Test details](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf3/docs/cuba-libre/hf3-validation.md) · [Build guide](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.6.0-hf3/BUILD.md)

## Verify HF3

1. **Baseline.** Choose Fast-Stream Off and VIPT Off. Keep DLSS Quality, hardware RT and XeSS 2× unchanged. Verify the selected worker mode in the Native log. Let preparation finish. Note time to play, waits above 100 ms and whether the same stall recurs on a second drive.
2. **Texture reuse.** Enable 8 GiB Fast-Stream with adequate free space. Repeat the same drive to populate and reuse the store. Record cache hits, misses, failures and frame times separately for each run. Check for late textures, repeated stalls or new pop-in.
3. **Lighting.** Test VIPT separately on an eligible system. Start with Light and enable split view. A request or `VIPT: ready` only shows setup progress. Look for `VIPT: the light is ours` and check for subsequent fallback lines. Compare reflections, local shadows and moving characters on both sides. If Ray Reconstruction or memory requirements keep VIPT inactive, record that outcome.
4. **Input and stability.** Try a non-default controller layout. Check Shift, Ctrl, Space and R immediately after closing the weapon wheel. Check mouse aim and trigger actions in a scripted scene, normal movement afterwards and the return from a benchmark camera.
