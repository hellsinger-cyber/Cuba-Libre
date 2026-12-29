# Cuba Libre v1.5.0 · Water & Reflection Fidelity

**Windows x64 · Native D3D12 · Independent Tequila fork**

This update brings the changes from v1.1.0 through v1.5.0 together for players coming from v1.0.0. It focuses on how reflections behave when a camera pans across water, with additional controls for daylight shadows, rain and texture memory.

## What to look for

- **Water reflections.** Watch a narrow post or the edge of a building reflected in moving water. Fidelity gives nearby samples more weight. A neighbouring sample with no actual contribution can no longer keep an old reflection visible. Ray count and history buffer sizes stay the same.
- **Daylight and shadows.** Daylight edges limits extra sharpening around small, stepped details. Sun shadow distance is an optional test for shadows at medium distances. The local RT light fix is also opt-in.
- **Rain.** Rain Fidelity lifts selected rain effects and fades the adjustment as the weather clears. The game controls puddles and drying. Fine spray and edges near moving tyres can still show pixelation.
- **Memory and pipelines.** Adaptive texture memory reuses space within the current graphics budget. Selected pipelines get priority during warmup. Memory safeguards stay enabled.

Series S keeps Native / DLAA at supported output sizes, along with Smooth and High lighting. To compare the new water filter with v1.4.0, use **Fidelity** in both versions. **Original** selects the older R5 filter.

## 1440p observations

Two daytime sessions on a desktop RTX 3050 8 GB and i5-10400F used DLSS Ultra Quality, Series S and hardware RT. The game rendered at 1968×1104 and reconstructed a 2560×1440 image.

| Mode | Rendered FPS | 1% low | Estimated FPS including generated frames |
| --- | ---: | ---: | ---: |
| XeSS 2× | 15.97 | 9.40 | ~32.7 |
| DLSS 3× with external MFG Unlocker | 14.25 | 12.49 | ~43.5 |

The tester preferred 1440p for clearer birds in flight, distant detail and cleaner lines. The scenes and durations differed. These observations cannot establish a performance gain. The 3× setup is experimental on this GPU and showed occasional ghosting. The driver reported a 1× limit. The unlocker is not bundled. The XeSS session included a brief VRAM overrun and a separate wait for a cached pipeline. See the README for test details and limitations.

## Install alongside an older version

1. Download `Cuba-Libre-v1.5.0-windows-x64.zip` and `SHA256SUMS.txt`. Verify the archive and extract it to a new writable folder. Keep your previous installation and back up your saves.
2. Open **Cuba Libre.exe** at the top level and select your own compatible game installation. Keep both included D3D12 folders in place. SDL3 and XeSS are included. Optional DLSS components are managed separately in **Runtimes**.
3. Check **PC Setup**, then choose **Play**. First-launch preparation can take time. Follow **INSTALL.md** for save import and troubleshooting. Each installation has its own profile.

The Windows package is unsigned. It contains no game installation, player profile, saves or driver cache. The corresponding source is in `Cuba-Libre-v1.5.0-source.zip`. Upstream credits, component notices and licences are included.
