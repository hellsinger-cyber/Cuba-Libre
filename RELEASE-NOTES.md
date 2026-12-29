# Cuba Libre v1.1.0

Cuba Libre is an independent Windows x64 fork of Tequila with a portable Native D3D12 launcher. This release brings the R21 graphics options, a new opening sequence and matching F9 and F10 panels to a clean installation.

## Planned package layout

- **Cuba-Libre-v1.1.0-windows-x64.zip** contains the playable runtime and the English installation guide.
- **Cuba-Libre-v1.1.0-source.zip** contains the corresponding source, lockfiles, packaging manifests and Windows build script.
- **SHA256SUMS.txt** contains the SHA-256 values for both archives.

Extract the complete Windows ZIP into its own writable folder, launch **Cuba Libre.exe** and choose your game folder. Agility D3D12, SDL3 and XeSS are included. No files need to be copied from your game's D3D12 directory. DLSS and other optional runtimes are selected separately.

## Changes since 1.0.0

Adaptive texture memory is enabled by default. Local RT light correction is experimental and disabled by default. A verified additional draw state has a place within the existing pipeline quota. The overlay retains available readings during partial DXGI query failures. See [the comparison guide](INSTALL.md#comparing-the-two-new-controls) for the controls and a repeatable test. Frame rate and image quality still require gameplay comparisons.

## Included

- Original, Smooth and High lighting options, plus Fidelity water reflections.
- Native/DLAA selection on Series S at supported resolutions.
- A fresh local profile and manual import for existing saves.
- Independent intro, launcher and in-game overlays with upstream credits preserved.

## Before playing

Use a compatible NVIDIA RTX system and your own complete game installation. Initial shader and pipeline preparation can take a while. Existing installations are left in place. Back up your saves before using import. The ZIP contains no player profile, game installation, personal saves or driver cache.

The Windows package is unsigned. The Native engine is experimental. This release makes no FPS or stability guarantees. See INSTALL.md and THIRD-PARTY-NOTICES.md for details.
