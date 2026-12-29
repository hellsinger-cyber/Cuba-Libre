# Build Cuba Libre v1.1.0 on Windows

For the ready-to-run Windows package, follow [INSTALL.md](INSTALL.md). These steps are for developers rebuilding from the v1.1.0 source.

## Tools

Use 64-bit Windows, Visual Studio C++ Build Tools with the MSVC x64 toolchain, Windows SDK with `rc.exe` and `dxc.exe`, rustup, and Node.js 22.12 or newer with npm. Install Rust 1.98.1 and the `x86_64-pc-windows-msvc` target listed in `rust-toolchain.toml`. Use a short local path. Keep line endings intact, especially under `shaders` and the shader crates. Use a clean checkout, since npm ci replaces its local dependency directory.

## Build from the repository root

Open a Developer PowerShell for Visual Studio. Choose a **new output directory outside this repository**. The build downloads Rust and npm dependencies as needed. The runtime helper requests Microsoft Direct3D 12 Agility, Intel XeSS and SDL3 from their respective publishers. It checks the hashes in the scripts and the release manifest. No game installation, account, profile, access token or previous Cuba Libre installation is required.

```powershell
powershell.exe -NoProfile -File .\scripts\Build-Windows.ps1 -OutputDirectory C:\Builds\CubaLibre-110
```

With a full local npm and Cargo dependency cache and the matching runtime files, the offline equivalent is

```powershell
powershell.exe -NoProfile -File .\scripts\Build-Windows.ps1 -OutputDirectory C:\Builds\CubaLibre-110-offline -RuntimeSource C:\Runtimes\CubaLibre -Offline
```

`-RuntimeSource` must contain the relative filenames and SHA-256 values in `packaging/runtimes.json`. A clean release's `Play` directory is a valid source. The build reads only the listed files. Use `-Jobs 2` to limit parallel compilation. If your SDK is installed elsewhere, set `DXC` to the full path of its x64 compiler.

## What the script does

1. Compiles the TypeScript frontend and uses its local assets.
2. Builds the Native library and bootstrap, then the x86-64-v3 host with `native-pack`. The host embeds the matching Native files, the Agility core and a pipeline descriptor list. The compressed input in `packaging` contains program identifiers and state descriptions. It is independent of the player's hardware and contains no compiled driver cache.
3. Runs targeted launcher tests in temporary directories, then builds the Tauri launcher. Each invocation generates a shared build ID for its binaries. Do not mix builds.
4. Runs `scripts/package-windows.cjs`. Its manifests restrict the package to the selected runtime, replacement shader and notice files. It validates embedded content and emits `FILES.sha256`. The final folder is `Cuba-Libre-v1.1.0` under the requested output location. The public entry point is `Cuba Libre.exe`.

The script does not launch a game, create a release on GitHub, sign an application or upload anything. Builds use the locked dependencies in all three Rust workspaces and the launcher npm lockfile. A different build ID, SDK or toolchain can produce different binary hashes.

## Project map

- `launcher/src` and `launcher/src-tauri` implement the UI, runtime verification and portable profile setup.
- `launcher/brand` contains the wordmark and coastal artwork generators. Generated images are checked in. Regeneration is optional and uses Playwright with Chromium.
- `apps/larp`, `crates` and `native` contain the compatibility host and rendering code. Internal names such as `tequila.exe` are part of the existing runtime contract.
- `packaging/shaders.json` lists the 486 files included in this release. Retired and experimental raw variants are not shipped in the Windows ZIP.
- Historical documentation under `docs` and `native/docs` describes upstream versions. Follow this file for the Cuba Libre build.
