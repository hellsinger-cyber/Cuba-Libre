![Illustration of the Cuba Libre garage by the bay at night](docs/cuba-libre/garage.png)

# Install Cuba Libre v4.6.0 Stability HF6 on Windows

[Back to Cuba Libre](README.md) · [Graphics settings](#3-choose-graphics-settings) · [Fast-Stream Cache](#fast-stream-cache) · [VIPT](#vipt-042) · [Saves and updates](#saves-and-updates) · [Troubleshooting](#troubleshooting)

## Before you start

- Use 64-bit Windows 11, an x86-64-v3 capable CPU with AVX2, an NVIDIA RTX GPU with hardware ray tracing and a current graphics driver. This build targets NVIDIA. Other GPUs are unverified.
- Use an SSD with room for the archive, generated Native files and a growing cache. Check the memory and storage report in **PC Setup**. PC Setup warns below 20 GB free on the cache drive. Keep the game on local storage.
- The launcher uses [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). If the launcher reports missing Visual C++ libraries, install the [Microsoft Visual C++ x64 Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe).
- You need the complete, compatible game installation you are entitled to use. The project does not provide the game, keys, saves or a prepared executable.

## 1. Extract the Windows release

When the Windows build is available, download **Cuba-Libre-v4.6.0-hf6-Windows-x64.zip** from the [release assets](https://github.com/hellsinger-cyber/Cuba-Libre/releases/tag/v4.6.0-hf6). The source ZIP is for developers. Compare the download's SHA-256 with the corresponding line in **SHA256SUMS.txt**. In PowerShell from the download folder, run

```powershell
Get-FileHash -LiteralPath '.\Cuba-Libre-v4.6.0-hf6-Windows-x64.zip' -Algorithm SHA256
```

Extract the entire archive into a new writable directory on an SSD. Keep the old folder and [back up your saves](#saves-and-updates). Start with **Cuba Libre.exe**. Running the helper programs in `Play` directly is unsupported and falls outside the launcher's terms flow. The archive contains no user profile.

### Microsoft runtime terms

Before the main screen opens, review the Microsoft terms for the bundled Direct3D 12 Agility SDK and DirectStorage runtimes. They apply to those components only. The Windows ZIP includes DirectStorage even when Fast-Stream is **Off**.

- If you agree, tick the empty checkbox and select **I Agree**. To leave without accepting, select **Decline & Exit** or close the window.
- The launcher records your acceptance locally for this Windows account in `%LOCALAPPDATA%\Cuba Libre\RuntimeTerms`, outside the portable `Profile`. It does not send your acceptance over the network. Updated terms require fresh acceptance.
- The full texts are in `Play\D3D12\LICENSE.txt` and `Play\native\DirectStorage\LICENSE.txt`. A missing or invalid required text blocks startup. Verify the ZIP and extract it again to a fresh folder.

Before redistributing the Windows package, review and comply with the distribution requirements in both licenses.

### HF6 upgrade notes

- This is the standard build. It does not include VISE, scripts or plugins. If the Native renderer detects a VISE host or cannot check the host location safely, Fast-Stream falls back to ordinary reads. Use an unmodified folder for the first run.
- Keep the existing shader and pipeline caches intact. A compatible pack can reuse the existing cache and prepare up to six additional reflection pipelines. A fresh portable installation starts with a separate profile.
- Choose VIPT before starting. If the renderer is already using compact reflection data, enabling VIPT requires a restart. Hardware ray tracing can run with VIPT off.
- After a long interruption, XeSS 2× may skip an interpolated picture when resuming. Measure real FPS separately from generated frames. See the [HF6 validation notes](docs/cuba-libre/hf6-validation.md).

### Check the installation

Look for **v4.6.0 · HF6 · Stability** in the launcher. The app version remains 4.6.0.

**First launch** checks compatible shader and pipeline caches. Upgrading from an older release can require substantial preparation. Let it finish. Leave old caches intact. A new installation does not automatically inherit another folder's cache or story progress.

**Auto workers** can request six recording workers with five shared compute contexts on an eligible i5-10400F. The fallback keeps the original pool. The settings below describe the developer's reference setup.

```text
Cuba-Libre-v4.6.0-hf6/
  Cuba Libre.exe            Open this application
  INSTALL.md
  Play/
    tequila.exe             Native host and preparation tool
    D3D12/                  Microsoft Agility runtime
    native/                 Native runtime and its D3D12 copy
      DirectStorage/        DirectStorage 1.4 runtime and Microsoft notices
    xess/                   Intel XeSS runtime
    SDL3.dll
```

**Do I need to copy D3D12 from the game?** No. The package already includes the matching Microsoft Direct3D 12 Agility SDK 1.620.2 runtime. Keep both D3D12 folders as supplied. Never replace Windows system DLLs. You may create a shortcut to **Cuba Libre.exe** while leaving it in place.

## 2. Choose the game

1. The launcher creates a local `Profile` with default controls on first use. It does not import another install.
2. Click **Choose Folder**. Select the folder that directly contains `game_scarlett_master.exe` and its accompanying game files. Select the enclosing folder. The second check identifies the included runtime.
3. Run **PC Setup** and resolve any missing files. In **Runtimes**, use **Recheck** for Microsoft Agility, SDL3 and Intel XeSS. Fast-Stream checks DirectStorage separately before use.
4. Click **Play**. The first start builds local files and prepares pipelines for this PC. This can take half an hour or more. Leave the progress window open. The separate **Prepare Shaders** button requests a fuller preparation and is optional.

![Choose Folder on the first launch, shown with example data](docs/cuba-libre/setup.png)

### Pipeline preparation

Give the first launch time to finish. HF6 moves matching slow pipelines earlier and can submit another batch when the queue drains. **Play Now** still works, but the game may have to finish more work during play. A change of installation path, driver or shader recipe can trigger preparation. Keep your previous cache intact. HF6 uses the same shader recipe and cache formats as HF3. A clean install has its own profile. It does not automatically copy caches or saves from another folder.

## 3. Choose graphics settings

For a baseline, start with the detected console profile and frame generation off. Change one option at a time. Use F9 to compare real FPS and frame time on the same route. Choose XeSS 2× if desired. F10 opens the quick menu.

**DLSS** is an optional download. Open **Runtimes** and install the relevant NVIDIA component for the feature you select. Ray Reconstruction and frame generation may require additional components and compatible hardware. An uninstalled optional package is normal. Third-party add-ons, including MFG-Unlocker, are outside the base installation.

The Native engine stays enabled. On Series S, select a specific supported resolution such as 1920×1080, choose DLSS and then **Native / DLAA (Experimental)** when available. DLSS Ultra Quality uses a lower internal resolution. Change **Light & shadows** or **Water reflections** with the game closed, then restart it.

With Native PC, an RTX card and DLSS selected, Series S offers DLAA at 1280×720, 1280×800, 1664×936, 1680×1050, 1920×1080, 1920×1200 and 2560×1440. Choose a specific size instead of Auto.

My HF6 reference profile uses **Series S**, **2560×1440**, hardware RT, DLSS **Quality** (1712×960), **Smooth**, **Adaptive** water, **XeSS 2×** and **0.3** sharpening. To test native temporal AA, stop the game and select Upscaler Off. Restart if Ray Reconstruction keeps DLSS active. For an even comparison use the same scene, lighting and weather. Keep DLSS Quality and XeSS 2× for the first drive.

The screenshots in this guide illustrate existing controls. The HF6 launcher also includes the two options below.

### Fast-Stream Cache

With the game closed, open **Quick Settings → Fast-Stream Cache**. New profiles start with **Off**. Keep it off for your first drive. To try the optional texture cache, choose **8 GiB** when you have enough free SSD space. This uses disk space, separate from your graphics card’s VRAM. Changing the selection takes effect on the next launch. You can keep the shader, pipeline and existing unpacked texture caches in place.

| Selection | Free space for a new cache |
| --- | ---: |
| 8 GiB | 48 GiB |
| 16 GiB | 56 GiB |
| 32 GiB | 72 GiB |
| Full | 230 GiB |

When resuming, existing Fast-Stream data segments count toward the selected size. The launcher reserves 40 GiB of free space. The bounded modes recycle space. **Full** grows as you play, with an estimated size of 190 GiB and no fixed size cap. HF6 has no offline prebuilder. Limited space can suspend writes.

The cache uses the **fast-stream-14** folder under the configured cache directory. It needs both Microsoft DirectStorage 1.4.0 x64 libraries and supported GPU decompression. Detected mods, an uncertain mod state, or an unavailable runtime can send requests back to normal reads. Check the [runtime notes](ATTRIBUTION.md#microsoft-directstorage) before replacing any files.

During loading, **waiting for world** is expected. The renderer waits for 32 consecutive qualifying world frames before reading or filling the store. If loading fails, close the game, choose **Off** and retry. Leave the existing cache in place.

To verify reuse, drive the same route twice. The first drive can populate the cache. Check the Native log for `v46_stream=ready` and a rising `sum_v46_stream_hits` on the second drive. A ready store can still have zero hits. See [diagnostics](BUILD.md#v460-diagnostics).

### VIPT 0.4.2

**Quick Settings → VIPT 0.4.2 (test)** starts **Off**. Leave it off for the RTX 3050 reference run with XeSS 2×. To test path tracing separately, enable hardware RT, use NVIDIA DLSS or DLAA and confirm that Ray Reconstruction is running. Start with **Light**. The other options are **Normal**, **High** and **Max**. They can require more GPU time.

**VIPT split view** appears after you choose a profile. When VIPT is active, compare the ordinary lighting on the left with VIPT on the right. HF6 leaves your Ray Reconstruction preference alone. If the driver, lighting path or current video memory budget cannot support VIPT, the engine can keep its usual lighting. Check the [log instructions](docs/cuba-libre/hf6-validation.md) before judging the result.

### Water reflections

Start with **Water reflections → Adaptive** in Quick Settings. Select a mode before launching. Adaptive runs the same filter as Fidelity and can release its buffers under sustained VRAM pressure. Until they return, the engine keeps rendering the original reflections. **Fidelity** retains the v4.3.0 pressure policy. **Original** disables the extra filter, including its history buffers. These settings are independent of Rain Fidelity and car paint.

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

**Daylight edges** defaults to on. It needs the NVIDIA HDR RCAS path and matching input dimensions for DLSS Quality, 1080p Quality+ or Ultra Quality. Native / DLAA, Ray Reconstruction, other scaling modes and Original retain their previous sharpening path. The launcher shows Standby for known incompatible selections. Look for `Daylight edges active` in the session's Native log to confirm actual use. Turning off both controls restores the 1.1.0 behavior at the same lighting preset. Neither control forces higher RT settings.

### Memory and local light controls

- **Texture memory → Adaptive** permits one asynchronous allocation at a time with at least 512 MiB of headroom after the allocation. Up to 36 MiB of extra empty heaps may be available for uploads until the original five-second expiry. HF6 can detect a sudden rise in demand on eligible 8 GB NVIDIA cards. Under pressure, Adaptive can place small uploads into tighter gaps in ready texture heaps. This can leave larger gaps available for the next upload. It does not raise the Windows memory budget. **Original** disables these Adaptive changes. Use it for comparison if you see texture pop-in, stutters or memory pressure.
- **RT light fix (experimental)** defaults to **Off**. With NVIDIA hardware, DXR 1.1 and active RT, it lets eligible shadow passes use stable local light structures. It does not enable Max RT. Try **On** on the same night route. Check moving headlights, contact shadows, flicker and frame time. It may have no visible effect if the scene never uses this path.

### Car paint reflections

The switch is below **Light & shadows** on the Play page. It defaults to on. Use hardware RT with the standard Native NVIDIA material program. Leave Max RT at its current setting. The new sampling only applies to the standard program. Wet surfaces can legitimately look different from dry ones.

1. With recording software closed, return to a dry parked vehicle in stable lighting. Hold the camera still before panning slowly left and right. Check the door, handles, trim, reflection edges and fine changes in brightness.
2. Quit the game, change **Car paint reflections** only, then repeat. Keep the same camera height, route, start point and settings. Compare real FPS and frame times after warmup.
3. To evaluate recording overhead, repeat one condition separately with recording enabled. Keep the other settings unchanged.

A new path can require automatic pipeline preparation. Keep the cache intact. The launcher's switch writes only the local profile and applies on next launch.

## Saves and updates

**Keep the old installation.** Close the game and both launchers. Copy each existing `Profile` folder to a separate safe location. If space is limited, copy the entire `7952987A` folder from each profile at a minimum, including the folders beside `saves`. Extract v4.6.0 HF6 separately. Choosing the same game folder does not transfer your progress.

### Find a missing save first

1. Check the old shortcut's **Properties → Target** to identify the installation you actually played. In that installation, check `Profile\data\7952987A\saves`. If you used a customized installation, look at `paths.dataDir` in its `launcher-config.json` and check `7952987A\saves` under that directory.
2. In File Explorer, open `%APPDATA%` and `%LOCALAPPDATA%`. Look under the Tequila, VODKA and other fork folders you used. Search your drives for `7952987A` and `SARC*`. Story slots can be folders with multiple files. A single slot file may be incomplete.
3. Check beside `saves` for `saves-backup-*` and `saves-auto-*`. Some earlier imports created a `backup-before-*` folder by the old profile. Copy candidates with their original folder structure intact. Use the date of the last known successful save to narrow them down.
4. If you cannot find a copy, check the Recycle Bin and any Windows File History or external backups you had enabled. Avoid starting a new game in the old profile. The manager can only restore data that still exists. Please keep saves, account IDs and personal paths out of public issues.

### Import into a new installation

1. Open **Cuba Libre.exe** from the new folder. Go to **PC Setup → Native Save Manager** with the game stopped. Check **Current profile** before proceeding.
2. Under **Import**, pick the correct source or use **Choose folder** to select a copy of the old `saves` folder. For a `saves-backup-*` or `saves-auto-*` directory from another installation containing the actual slot data, copy that folder elsewhere and rename only the **copy** to `saves`. For a `backup-before-*` profile copy, select its `data\7952987A\saves` subfolder. Never rename an entire profile backup to `saves`.
3. Check the **Selected folder** marker when browsing manually. Click **Import saves** and compare the source path, story slot count, size and date. **Cancel** if the preview is wrong or expected story slots are missing, including a count of zero. A folder with files can still be the wrong folder. A different detected installation may also appear in the list.
4. **Confirm import** replaces the target's entire set of story saves. Existing target saves are backed up first. The source and your graphics settings stay in place. Start the new version and verify your mission progress before retiring any older copy.

![Example confirmation with the source, slot count and replacement warning](docs/cuba-libre/save-manager.png)

### Restore from this profile

Open **PC Setup → Native Save Manager → Backups**, choose a dated copy, then **Restore → Confirm restore**. The launcher backs up the current saves before replacement. Use **Open saves** to inspect the active folder.

Normal **Play** creates a local backup of changed, nonempty saves **before the game starts**. It normally retains the latest ten automatic snapshots separately from import and restore backups. Automatic snapshots are checked again on restore. This does not capture unsaved play, recover a deleted file from an earlier version or protect against losing the entire installation. Keep an independent backup.

## Troubleshooting

| Symptom | Action |
| --- | --- |
| Missing Play directory or engine | Extract the whole archive again into a new folder. Start the top-level executable. |
| Play or Prepare Shaders is unavailable | Check that the selected folder contains all game data and that the installation location is writable. |
| D3D12 error or missing DLL | Open **Runtimes**, recheck Agility and use **Install** or **Repair** if offered. If the launcher cannot open, re-extract and check the Microsoft prerequisites. |
| Long first launch | Watch the preparation progress and free disk space. Switching drivers or directories can trigger new preparation. |
| Game fails after a settings change | Return to your last working option. Check **Console** for the first error. |

For a bug report, include the release version, GPU, driver, resolution, upscaler, frame generation and a short reproduction. Redact personal paths and account names. Never attach your game files, profile, saves, keys or full cache.
