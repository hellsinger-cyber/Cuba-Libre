# Cuba Libre local test build

## v2.1.0 Ultra Quality Performance

This local build keeps the v2.0.0 shaders and visual settings. It targets 1920×1080 and 2560×1440 DLSS Ultra Quality with hardware ray tracing and either XeSS 2× or DLSS 3× frame generation. Native DLAA remains selectable.

* Three additional cached pipeline variants have priority within the same 6,144-entry warm-up limit. Compatibility checks still apply to every entry.
* Under memory pressure, 32 MiB texture heaps can fill smaller gaps with 512–960 KiB uploads. The VRAM estimate takes the actual internal render size into account. It does not allocate memory or reduce texture detail.
* When DLSS uses an intermediate sharpening texture, it groups independent D3D12 transitions before and after the pass. The dependency between the DLSS write and the sharpening read is unchanged.
* The recorder reuses temporary CPU storage between barrier batches. Each descriptor sweep checks occupied slots together by shard, then rechecks stale candidates before clearing them. A worker that returns from a timed wait restores its awake state if no producer claimed it.
* The process priority, wake ordering and allocator purge delay are unchanged. No new in-game performance result is available yet.

Set `CUBA_LIBRE_V21_PSO=0` to compare with the previous warm-up list or `CUBA_LIBRE_V21_VIEWS_SWEEP=0` for the previous per-slot scan. Use the separate v2.0.0 installation for the complete baseline.

## v2.0.0 Character & Motion Fidelity

This local test build uses v1.9.0 as its baseline. It keeps the paint, rain, water, RT, DLAA and frame generation options. The targets are 1920×1080 and 2560×1440 with DLSS Ultra Quality, Smooth or High lighting, Daylight edges and the standard RCAS sharpener.

* **Road detail.** Fine isolated light and dark specks receive less added contrast. The filter uses the same five samples as before.
* **Wheel contact.** The filter detects shallower steps in shadow edges in a wider range of dark tones. A straight continuous line still has a quiet axis. This spatial filter has no object IDs.
* **Motion.** Smaller changes in fine details can receive less extra sharpening as they move across the pixel grid. The filter has no frame history. It cannot repair all interpolation artifacts.
* **Characters.** The existing indirect light pass adjusts transmission through material 19 with a valid skin profile. This includes NPCs that use the same material. Neutral profiles stay neutral. The detail filter protects straight seams. There is no separate clothing identification or global colour adjustment.
* **Pipeline priority.** Six draw variants from a completed mission join the protected group of 96. They must pass the usual compatibility checks. The local warm-up limit stays at 6,144.
* **Camera changes.** XeSS and Streamline reset history when the new view lies entirely behind the previous camera. Streamline can avoid one redundant HUD-free copy while real frames continue after a gap. The last warm-up step stays intact.

For comparison, set one environment variable to 0 before opening the launcher. `CUBA_V20_DETAIL` selects the previous edge filter, `CUBA_V20_SKIN` restores the previous transmission profile and `CUBA_LIBRE_V20_PSO` restores the earlier priority list. Close both the game and launcher between runs. The separate v1.9.0 installation is the complete reference.

The new installation checks its path, driver and cache inventory. A new shader requires a different pipeline key. No in-game FPS result has been established for this build.
