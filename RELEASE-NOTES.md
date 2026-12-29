# Cuba Libre v1.5.0 Water & Reflection Fidelity

Cuba Libre is an independent Windows x64 fork of Tequila with a portable Native D3D12 launcher. This local test build focuses on fine reflection detail during camera and wave motion.

## Planned package layout

- **Cuba-Libre-v1.5.0-windows-x64.zip** contains the playable runtime and the English installation guide.
- **Cuba-Libre-v1.5.0-source.zip** contains the corresponding source, lockfiles, packaging manifests and Windows build script.
- **SHA256SUMS.txt** contains the SHA-256 values for both archives.

Extract the complete Windows ZIP into its own writable folder, launch **Cuba Libre.exe** and choose your game folder. Agility D3D12, SDL3 and XeSS are included. No files need to be copied from your game's D3D12 directory. DLSS and other optional runtimes are selected separately.

## v1.5.0 Water & Reflection Fidelity

- Reduce the influence of distant reflection samples along edges and across ripples. Keep the existing ray count, search area, material roughness, history textures and memory safeguards.
- Use the actual contribution of previous water samples to decide how much of a reflection to keep. A matching neighbour with zero contribution can no longer preserve a stale reflection.
- Use the same Fidelity program during warmup and at draw time. Fall back to the v1.4.0 program if the driver rejects the new one. Keep the Original switch, RT, Native / DLAA and frame generation options.
- Add off-screen comparisons for fine reflections, partial shoreline tiles, moving surfaces and GPU time at two Ultra Quality input sizes.

## v1.4.0 Weather & Image Clarity

- Fade the additional rain intensity between 40% and 70% of a transition to a dry preset. The game controls the remaining rain, ground moisture and puddles.
- Detect pale and dark clusters in the existing five-sample HDR filter. Keep strong highlights and straight markings outside the cluster correction.
- Limit added contrast on small local peaks and valleys in Daylight edges. Keep hardware RT, Native / DLAA, frame generation and the original DLSS mask selection.
- Record why a reactive or transparency guide was omitted from DLSS during a shower. Add direct comparisons with v1.3.0 on a D3D12 test image.

## v1.3.0 Rain Fidelity

- Add a Native launch switch for controlled comparisons with v1.2.0. Use a smooth, bounded lift only on paired free-roam rain channels controlled by the active rain fix.
- Reduce dark single-pixel and cluster outliers during showers inside the existing five-tap HDR Daylight pass. Retain the old program for dry runs, unsupported paths or shader creation failure.
- Keep DLSS mask semantics, Native / DLAA, RT limits, texture quality, the shader catalogue and pipeline validation unchanged.
- Add off-screen GPU tests and diagnostics for the rain blend, DLSS inputs and actual shader selection. Gameplay results depend on the scene and hardware.

## Daylight options from 1.2.0

Daylight edges reduces excess sharpening at stair-step corners at 1080p and 1440p DLSS Ultra Quality. Sun shadow distance is a separate, optional comparison for mid-distance shadows. [Compare them independently](INSTALL.md#comparing-the-daylight-controls). Neither setting requires a new full-screen buffer. Game performance and visible changes depend on the scene.

## Included

- Original, Smooth and High lighting options, plus Fidelity water reflections.
- Native/DLAA selection on Series S at supported resolutions.
- A fresh local profile and manual import for existing saves.
- Independent intro, launcher and in-game overlays with upstream credits preserved.

## Before playing

Use a compatible NVIDIA RTX system and your own complete game installation. Initial shader and pipeline preparation can take a while. Existing installations are left in place. Back up your saves before using import. The ZIP contains no player profile, game installation, personal saves or driver cache.

The Windows package is unsigned. The Native engine is experimental. This release makes no FPS or stability guarantees. See INSTALL.md and THIRD-PARTY-NOTICES.md for details.
