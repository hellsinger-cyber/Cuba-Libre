# Cuba Libre v4.6.0 HF6 · Stability

Windows x64 Native prerelease · 2 January 2027 · [Install](INSTALL.md) · [Test notes](docs/cuba-libre/hf6-validation.md) · [Changelog](CHANGELOG.md)

HF6 targets frame-time spikes on an 8 GB GPU. The reference PC has a desktop GeForce RTX 3050, an Intel Core i5-10400F and 32 GB of RAM. This build retains hardware RT, Native / DLAA, the selected texture detail, water, lighting, reflections and shadow controls. Results on other hardware are unverified.

## Changes since the public HF4 build

- **Ray tracing.** Compatible NVIDIA hardware RT paths can use an 8-byte copy of the triangle normal where reflections previously needed 36 bytes of extra side data. BLAS and TLAS geometry remain intact. HF6 checks all six original reflection programs, the replacement layouts and the driver before using the compact path. An incompatible set keeps the existing representation. Select VIPT before starting. If the compact path is active, switching to VIPT requires a restart.
- **Hair.** The renderer backs active sections of the strand buffer in small increments. Unknown layouts retain the original allocation. Existing hair and shadow shaders remain in place.
- **Map and pause menu.** After 120 consecutive world frames under the relevant conditions, the renderer can queue stale, fully overwritten menu color surfaces for retirement under pressure. The existing GPU completion checks still apply.
- **Texture streaming.** A bounded allowance accounts for mip allocations still retiring. The allocator can fit new work into retired slots and adjacent gaps during sustained memory displacement. Live resources stay protected.
- **XeSS 2×.** Timing resets at menu transitions, errors and long interruptions. A generated frame can be skipped while the renderer recovers. Frame generation remains separate from the upscaler.
- **HF5 carryover.** Reuse identical graphics descriptor tables where safe, reduce redundant CPU recording, and prioritize up to eight additional cached pipeline candidates within the warm-up budget. Discard old grip vibration requests after a focus change or controller replacement.
- **Diagnostics.** New GPU command-list counters identify lists containing known hair, lighting, blending and reflection work. A mixed list counts once. These values include other work on the same list and can overlap.

## First Light · 1080p gameplay

One recorded opening sequence on the reference PC measured **23.20 real FPS**, **23.11 additional FPS** from XeSS and **14.09 FPS at the 1% low**. It included gameplay and cutscenes with hardware RT, DLSS Quality and XeSS 2×. The 60 fps export rate describes the video file. It does not measure rendered frames.

Two 1440p sessions averaged 15.79 and 18.02 real FPS. The second showed severe stalls. Frame pacing at 1440p remains an open issue. See [measurements and limitations](docs/cuba-libre/hf6-validation.md) before comparing versions or hardware.

## Install and keep your progress

1. Keep your previous folder and back up its entire **Profile** before upgrading. Extract the Windows ZIP into its own writable SSD folder. You need your own compatible game files.
2. Launch **Cuba Libre.exe**. Review the [Microsoft runtime terms](INSTALL.md#microsoft-runtime-terms) for the Agility SDK and DirectStorage. The launcher stores acceptance for the Windows user.
3. Before starting a new story, use **PC Setup → Native Save Manager**. Verify the source profile, dates and slots. **Import replaces the destination story saves as a group.** [Save transfer and recovery](INSTALL.md#saves-and-updates)
4. Let preparation complete. Keep compatible caches. HF6 may prepare the six new reflection pipelines. A different GPU, driver, folder or configuration can require more work.

## Fast-Stream and mods

The HF2 loading crash fix remains in place. It keeps Fast-Stream cache files open while the GPU reads them. This addresses one known failure path. The clean HF6 release includes the mod guard and ships without VISE or third-party mods. If a modified or unreadable installation makes cached reads unsafe, ordinary reads can take over. Compatibility with individual mods is unverified. Fresh profiles start with Fast-Stream and VIPT off.

## Files

- `Cuba-Libre-v4.6.0-hf6-source.zip` contains the source tree and documentation.
- `Cuba-Libre-v4.6.0-hf6-Windows-x64.zip` is the Windows package name if a binary is offered.
- Use `SHA256SUMS.txt` to verify the available archives.

[Build instructions](BUILD.md) · [Credits and upstream work](ATTRIBUTION.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)
