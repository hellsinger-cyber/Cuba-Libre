# Cuba Libre v1.0.0

A portable Windows launcher and experimental Native D3D12 runtime for players who already have a compatible local copy of Grand Theft Auto VI. Cuba Libre is an independent fork of Tequila. The project is unaffiliated with Rockstar Games, Take-Two Interactive, Microsoft or the upstream developers.

[Install on Windows](INSTALL.md) · [What's new](CHANGELOG.md) · [Credits](ATTRIBUTION.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)

![Cuba Libre showing its first-run game folder selector](docs/cuba-libre/setup.png)

## Start here

1. Open **Releases → v1.0.0** and download **Cuba-Libre-v1.0.0-windows-x64.zip**. Choose this asset to play. The source archives are for developers.
2. Extract **everything** into a new writable directory on an SSD. Keep `Cuba Libre.exe` and the `Play` directory together. Leave your existing game and other launchers in their own directories.
3. Open **Cuba Libre.exe**. Select **Choose Folder** and point it to your complete game folder. You need your own legally obtained game files.
4. Check **PC Setup** and **Runtimes**, then click **Play**. Allow the initial local preparation to finish. You can skip the intro with a click or Escape.

**D3D12 is included.** Leave `Play\D3D12` in place. You do not need to copy DLLs from the game, download a shader cache or compile the launcher. See [the installation guide](INSTALL.md) for requirements, optional DLSS components and troubleshooting.

## What's in this fork

| Control | What it does |
| --- | --- |
| Light & shadows | Original, Smooth or High. Smooth limits sharpening around dark edges and bright highlights on the supported 1080p DLSS Ultra Quality path. High also raises eligible automatic lighting and shadow settings. |
| Water reflections | Choose Original or Fidelity for filtered reflections. |
| Series S and Series X | Includes Native/DLAA selection on Series S where supported. Native rendering resolution and the Native PC engine are distinct choices. |
| Frame generation | XeSS is bundled. DLSS and other optional components have individual runtime controls. Availability depends on hardware and drivers. |
| F9 and F10 | View performance and open the in-game settings panel. Distinguish rendered FPS from displayed FPS with generated frames. |

![Launcher example with optional DLSS settings](docs/cuba-libre/home.png)

*Interface previews use example data. They are not benchmarks or recommended settings for every PC.*

## Local data and updates

Each extracted copy keeps its own `Profile` for saves, settings, bindings, logs and caches. Nothing is imported on first launch. Back up your profile before trying a new release. Keep it private. The application does not update itself from the upstream project.

The archive contains the runtime, replacement shaders and a list of pipeline descriptions. It includes no game executable, installed game data, personal profile, user-generated shader cache or GPU driver cache. First-run results vary with hardware, drivers and game version.

## Development and credits

Developers can use [BUILD.md](BUILD.md) from the matching **Cuba-Libre-v1.0.0-source.zip** or the source checkout. The UI, overlays and portable setup are based on Tequila Private R21. The core retains technical names such as `tequila.exe` for compatibility. Thanks to recompdev, Xmarc, the VODKA team and the [upstream contributors](ATTRIBUTION.md).

Cuba Libre source is distributed under [GPL-3.0-or-later](LICENSE). Third-party libraries, fonts and redistributable runtime files retain their own [notices and terms](THIRD-PARTY-NOTICES.md). Review them before use or redistribution.
