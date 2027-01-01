# Third-party notices

Cuba Libre is a community fork of Tequila Private R21, based on the work credited in [ATTRIBUTION.md](ATTRIBUTION.md). The project source uses [GPL-3.0-or-later](LICENSE). Keep this notice and the original credits with the distribution. Individual dependencies have separate terms.

## Windows package

| Component | Files and terms |
| --- | --- |
| [Microsoft Direct3D 12 Agility SDK 1.620.2](https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.620.2) | Microsoft supplies the app-local D3D12Core.dll under the terms reproduced in `Play/D3D12/LICENSE.txt`. Review these before use or redistribution. See also `LICENSE-CODE.txt` and `distributable files.txt` next to it. The Native copy is identical. |
| [Microsoft DirectStorage 1.4.0](https://www.nuget.org/packages/Microsoft.Direct3D.DirectStorage/1.4.0) | The x64 runtime DLLs are supplied under Microsoft’s terms. See `Play/native/DirectStorage/LICENSE.txt`, `LICENSE-CODE.txt`, `NOTICES.txt` and `distributable_files.txt`. |
| [Intel XeSS SDK 3.0.2](https://github.com/intel/xess) | Unmodified Intel libraries and their terms in `Play/xess/LICENSE.txt`. |
| [SDL3 3.4.20](https://github.com/libsdl-org/SDL) | SDL3.dll and the zlib license in `Play/LICENSE.txt`. |
| AMD D3D12 Memory Allocator, NVIDIA Image Scaling, libdeflate, Opus and VI-Ultrawide | Original notices and credits in `Play/licenses`. |
| Tauri and Rust dependencies | Tauri API and dialog notices plus the Rust package inventory and collected license texts in `Play/licenses`. Cargo lockfiles identify the source versions. |

Microsoft, Intel, NVIDIA and the other suppliers do not sponsor or endorse this release. Their runtimes retain their original terms. Additional downloads chosen in the Runtimes tab come from third parties and are not part of this archive.

## Artwork and fonts

The Cuba Libre title, icon and coastal artwork were created for this fork. The source checkout includes the design files under `launcher/brand`. Archivo and Unbounded use the SIL Open Font License 1.1. [Yellowtail](https://github.com/google/fonts/blob/main/apache/yellowtail/METADATA.pb) by Brian J. Bonislawsky DBA Astigmatic (AOETI) uses Apache 2.0. See the accompanying font notices.

## Source and game files

The matching source archive contains the license map in `packaging/notices.json`, the build instructions and the upstream acknowledgments. Replacement HLSL programs include hand-written code and adaptations of translated programs inherited from upstream. See `shaders/replace/README.md` in the source for their provenance. Game names and trademarks belong to their respective owners. This package grants no rights to the game, and users must provide their own compatible installation.
