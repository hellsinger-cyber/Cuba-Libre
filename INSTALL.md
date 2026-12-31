![Illustration of the Cuba Libre garage by the bay at night](docs/cuba-libre/garage.png)

# Install Cuba Libre v3.7.0 Stability on Windows

> [!IMPORTANT]
> **Optimized specifically for my desktop**
>
> I tuned Cuba Libre on an **NVIDIA GeForce RTX 3050 desktop (8 GB VRAM), Intel Core i5-10400F (6 cores / 12 threads), 32 GB RAM and Windows 11**. My reference profile uses 1080p DLSS Quality+, XeSS 2× and hardware ray tracing.
>
> These specifications describe my development PC. I cannot guarantee the same frame rate, stability or image quality on another PC. Laptop power limits, GPU drivers and available memory can change the results.

[Back to Cuba Libre](README.md) · [Graphics settings](#3-choose-graphics-settings) · [Saves and updates](#saves-and-updates) · [Troubleshooting](#troubleshooting)

## Before you start

- Use 64-bit Windows 11, an x86-64-v3 capable CPU with AVX2, an NVIDIA RTX GPU with hardware ray tracing and a current graphics driver. This build targets NVIDIA. Other GPUs are unverified.
- Use an SSD with room for the archive, generated Native files and a growing cache. Check the memory and storage report in **PC Setup**. PC Setup warns below 20 GB free on the cache drive. Keep the game on local storage.
- The launcher uses [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). If the launcher reports missing Visual C++ libraries, install the [Microsoft Visual C++ x64 Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe).
- You need the complete, compatible game installation you are entitled to use. The project does not provide the game, keys, saves or a prepared executable.

## 1. Extract the Windows release

Download **Cuba-Libre-v3.7.0-Windows-x64.zip** from the release assets. Extract the entire archive to a new writable directory such as C:\Games\Cuba-Libre-v3.7.0. If you have an earlier version, leave it in place and back up your profile before importing any saves. The matching source archive is for developers.

```text
Cuba-Libre-v3.7.0/
  Cuba Libre.exe            Open this application
  INSTALL.md
  Play/
    tequila.exe             Native host and preparation tool
    D3D12/                  Microsoft Agility runtime
    native/                 Native runtime and its D3D12 copy
    xess/                   Intel XeSS runtime
    SDL3.dll
```

**Do I need to copy D3D12 from the game?** No. The package already includes the matching Microsoft Direct3D 12 Agility SDK 1.620.2 runtime. Keep both D3D12 folders as supplied. Never replace Windows system DLLs. You may create a shortcut to **Cuba Libre.exe** while leaving it in place.

## 2. Choose the game

1. Open **Cuba Libre.exe**. The first launch creates a local `Profile` with default controls. It does not import another install.
2. Click **Choose Folder**. Select the folder that directly contains `game_scarlett_master.exe` and its accompanying game files. Select the enclosing folder. The second check identifies the included runtime.
3. Run **PC Setup** and resolve any missing files. In **Runtimes**, the three bundled components are Microsoft Agility, SDL3 and Intel XeSS. Use **Recheck** if needed.
4. Click **Play**. The first start builds local files and prepares pipelines for this PC. This can take half an hour or more. Leave the progress window open. The separate **Prepare Shaders** button requests a fuller preparation and is optional.

![Choose Folder on the first launch, shown with example data](docs/cuba-libre/setup.png)

## 3. Choose graphics settings

For a baseline, start with the detected console profile and frame generation off. Change one option at a time. Use F9 to compare real FPS and frame time on the same route. Choose XeSS 2× if desired. F10 opens the quick menu.

**DLSS** is an optional download. Open **Runtimes** and install the relevant NVIDIA component for the feature you select. Ray Reconstruction and frame generation may require additional components and compatible hardware. An uninstalled optional package is normal. Third-party add-ons, including MFG-Unlocker, are outside the base installation.

The Native engine stays enabled. On Series S, select a specific supported resolution such as 1920×1080, choose DLSS and then **Native / DLAA (Experimental)** when available. DLSS Ultra Quality uses a lower internal resolution. Change **Light & shadows** or **Water reflections** with the game closed, then restart it.

With Native PC, an RTX card and DLSS selected, Series S offers DLAA at 1280×720, 1280×800, 1664×936, 1680×1050, 1920×1080, 1920×1200 and 2560×1440. Choose a specific size instead of Auto.

The v3.7.0 desktop comparison uses **Series S**, **1920×1080**, hardware RT, DLSS **Quality+**, **Smooth** lighting, **Fidelity** water, **XeSS 2×** and **0.3** sharpening. Choose **Quality+** under DLSS after setting the output resolution. This mode reconstructs 1080p from 1360×768. At 1440p, choose Quality or another supported mode. [Compare the modes](README.md#graphics-settings).

![Example graphics controls with Smooth lighting, Fidelity reflections and XeSS 2×](docs/cuba-libre/quick-settings.png)

*Example settings from the launcher. Availability varies with the hardware and installed runtimes.*

### Water reflections

Use **Water reflections → Fidelity** in Quick Settings. Close the game before changing this switch. **Original** selects the earlier R5 filter. For a comparison with v1.5.0, use Fidelity in both installations with the same resolution, lighting and frame generation settings.

Choose a canal with reflections of narrow poles, a retaining wall and trees. Pause the camera, pan slowly, then drive past the water. Compare the definition of edges, the visibility of ripples, and any trailing or flickering near the bank. Watch for bright grain when the sun is low. A rippled surface should still distort the reflection.

The new filter runs only on compatible water passes. The log records the selected mode and water dimensions. Look for `water reflections filtered` and check for a fallback warning. The engine can bypass filtering under VRAM pressure or when Ray Reconstruction is active. The new water filter never forces RT, disables frame generation or changes the upscaler.

### Rain Fidelity

Leave **Rain Fidelity** on for your first run. For both parts of the experiment, use the Native renderer, Rain Fix, Smooth or High, Daylight edges on, DLSS Ultra Quality at 1920×1080 or 2560×1440, and a nonzero RCAS strength. Only the falling rain adjustment can apply with Native / DLAA. RT, frame generation and the separate water filter keep their own settings.

1. In a free-roam shower, watch a bright vehicle pull away from a stop on dark asphalt. Compare the spray behind the tyres with a parked car. Look at thin rain streaks against a dark background, road markings and small reflections. Stay for at least a minute as the sky clears. Residual spray can persist while the road is wet.
2. Close the game, change **Rain Fidelity** to **Off** in Quick Settings and repeat with the same save, camera, time and weather. Keep DLSS and frame generation unchanged. Look at fine details away from the road too. The new dry filter remains enabled while Daylight edges is on.
3. For a separate frame generation check, repeat with frame generation off and the same upscaler. Compare real FPS and frame times over the same route after warm-up.

In the Native log, `original_intensity` and `intensity` describe the paired precipitation input and output at a logged transition. During a blend to a dry preset, `extra_rain` reaches zero at 70% progress even if rain continues. `wet_strength` is an image filter weight. `Rain Fidelity active with Daylight edges` confirms use of the wet shader. `wet DLSS inputs` reports the state of each DLSS guide and whether a mask was bound. Empty and unresolved guides are logged separately. None of these messages measure visible rain density.

The filter returns to the dry path after a shower even if puddles remain. When a mission, cutscene or an external override controls the weather, the enhancement steps aside. The game can still render rain in these scenes.

### Comparing the daylight controls

For this comparison turn Rain Fidelity off. Change one option in **Play → Quick Settings** with the game closed, then launch it again.

1. Choose **Smooth** or **High**, DLSS Ultra Quality, 1920×1080 or 2560×1440, and RCAS with a nonzero strength. Keep the same time of day and weather. Look at a parked car in the sun, then move the camera slowly. Compare **Daylight edges** on and off while **Sun shadow distance (test)** stays off.
2. With Daylight edges on, compare **Sun shadow distance (test)** separately. Check the shadows of cars, fences and roadside trees at medium distance. Keep it off if edges look harder or shadows change abruptly. This changes only the maximum search width of the two middle cascades where soft shadows are active. An explicit width override wins.

**Daylight edges** defaults to on. It needs the NVIDIA HDR RCAS path and the expected Ultra Quality input dimensions. Native / DLAA, Ray Reconstruction, other scaling modes and Original retain their previous sharpening path. The launcher shows Standby for known incompatible selections. Look for `Daylight edges active` in the session's Native log to confirm actual use. Turning off both controls restores the 1.1.0 behavior at the same lighting preset. Neither control forces higher RT settings.

### Memory and local light controls

- **Texture memory → Adaptive** permits one asynchronous allocation at a time with at least 512 MiB of headroom after the allocation. Up to 36 MiB of extra empty heaps may be available for uploads until the original five-second expiry. Under pressure, Adaptive can also place uploads in smaller gaps and reuse space before an optional move begins. **Original** disables these Adaptive changes. Use it for comparison if you see texture pop-in, stutters or memory pressure.
- **RT light fix (experimental)** defaults to **Off**. With NVIDIA hardware, DXR 1.1 and active RT, it lets eligible shadow passes use stable local light structures. It does not enable Max RT. Try **On** on the same night route. Check moving headlights, contact shadows, flicker and frame time. It may have no visible effect if the scene never uses this path.

### Car paint reflections

The switch is below **Light & shadows** on the Play page. It defaults to on. Use hardware RT with the standard Native NVIDIA material program. Leave Max RT at its current setting. The new sampling only applies to the standard program. Wet surfaces can legitimately look different from dry ones.

1. With recording software closed, return to a dry parked vehicle in stable lighting. Hold the camera still before panning slowly left and right. Check the door, handles, trim, reflection edges and fine changes in brightness.
2. Quit the game, change **Car paint reflections** only, then repeat. Keep the same camera height, route, start point and settings. Compare real FPS and frame times after warmup.
3. To evaluate recording overhead, repeat one condition separately with recording enabled. Keep the other settings unchanged.

A new path can require automatic pipeline preparation. Keep the cache intact. The launcher's switch writes only the local profile and applies on next launch.

## Saves and updates

Close the game and launcher before backing up `Profile`. Saves live under `Profile\data\7952987A\saves`. Selecting the same game folder does not transfer saves. To bring over progress from Tequila, use **PC Setup → Import from Previous TEQUILA → Pick TEQUILA folder**. Check the source, select only **Game Saves** and choose **Import Selected from TEQUILA**. Back up both profiles first. The separate LarpCity **Import saves** action starts immediately. To update, extract the newer version separately and keep the previous version until your progress is verified.

## Troubleshooting

| Symptom | Action |
| --- | --- |
| Missing Play directory or engine | Extract the whole archive again into a new folder. Start the top-level executable. |
| Play or Prepare Shaders is unavailable | Check that the selected folder contains all game data and that the installation location is writable. |
| D3D12 error or missing DLL | Open **Runtimes**, recheck Agility and use **Install** or **Repair** if offered. If the launcher cannot open, re-extract and check the Microsoft prerequisites. |
| Long first launch | Watch the preparation progress and free disk space. Switching drivers or directories can trigger new preparation. |
| Game fails after a settings change | Return to your last working option. Check **Console** for the first error. |

For a bug report, include the release version, GPU, driver, resolution, upscaler, frame generation and a short reproduction. Redact personal paths and account names. Never attach your game files, profile, saves, keys or full cache.
