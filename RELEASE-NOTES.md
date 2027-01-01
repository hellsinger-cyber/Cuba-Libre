# Cuba Libre v4.1.0 · Stability

> [!IMPORTANT]
> **Optimized specifically for my desktop**
>
> I tune Cuba Libre on an **NVIDIA GeForce RTX 3050 desktop (8 GB VRAM), Intel Core i5-10400F (6 cores / 12 threads), 32 GB RAM, Windows 11 and a 2560×1440 G-SYNC monitor**. My reference profile uses Series S, 1440p DLSS Quality, hardware ray tracing and XeSS frame generation 2×.
>
> I cannot guarantee the same performance, stability or image quality on another system. Drivers, laptop power limits and available memory all matter.

### Saves come first

Close the game and launchers. Keep the old installation, copy both profiles somewhere safe and extract v4.1.0 separately. Check the old shortcut and `Profile\data\7952987A\saves` if a new profile looks empty. [Find other locations and backups before playing](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.1.0/INSTALL.md#find-a-missing-save-first).

Open **PC Setup → Native Save Manager**. Verify the destination, source path, slot count, size and date. Cancel if you expect progress and see zero story slots. **Import replaces the whole destination story set** after backing up existing saves. For this profile's dated copies use **Backups → Restore**. Normal **Play** keeps up to ten local snapshots of changed, nonempty saves before launch. Keep an independent backup. Recovery requires an existing copy.

### What changed since v3.7.0

| Area | What to look for |
| --- | --- |
| Save Manager | Preview the source, date and story slots. Import or restore with confirmation. Changed saves get a local backup before a normal launch. |
| DLSS | Automatic Super Resolution exposure now uses a lower scale to help preserve fine detail in motion, especially at night. Native DLAA, engine exposure and Ray Reconstruction retain their original scale. |
| Ray tracing | The renderer can skip backing an unused console workspace after checking its owner, layout and memory range. Active DXR buffers keep their existing lifetime. |
| Texture memory | With moderate VRAM headroom the renderer can skip optional texture moves that would require another heap. New uploads and required migrations retain priority. |
| Frame pacing | XeSS can reuse eligible clean frames. Repeated streaming reads can use the existing RAM cache. Session logs separate presentation waits, memory pressure and texture moves. |
| Controls | The launcher shows when a saved setting is on standby and warns when DLSS frame generation may be unavailable. The overlay separates real frames from estimated output. |

**Validation** · The release targets steadier frame times while retaining the existing shader programs, pipeline format and RT settings. Gameplay performance, VRAM savings and image quality in v4.1.0 still need a matched playtest.

### Why this fork

I use a portable profile, Series S DLAA, individual weather and lighting controls, and a real FPS readout to tune an 8 GB desktop. Two isolated texture allocation tests went from 24 to 20 MiB and from 192 to 160 MiB. There is no head-to-head gameplay result against other forks.

Tequila supplies the Native foundation. VODKA and larp-more-better contributed earlier runtime and save handling. Darner and PengVIn informed water reflections, LarpSandwich the memory signals and XeSS, and Ememas07/tequila the guarded RT workspace change. Suspect informed the local light correction and Beer-XOF contributed indirect lighting via Tequila. [See the source paths, authors and local changes](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.1.0/ATTRIBUTION.md#feature-origins).

### Downloads

- **Cuba-Libre-v4.1.0-Windows-x64.zip** — Extract the full archive and open **Cuba Libre.exe**. The Native runtime, both D3D12 folders, SDL3 and XeSS are included. Install optional DLSS components in **Runtimes**.
- **Cuba-Libre-v4.1.0-source.zip** — Matching source, notices and build instructions.
- **SHA256SUMS.txt** — SHA-256 checksums for both archives.

Bring your own compatible game installation. The archives exclude the game, user profiles, saves and compiled driver caches. Keep your old cache intact. A separate install may need local preparation.

[Installation and save recovery](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.1.0/INSTALL.md) · [Earlier gameplay from the v3.7.0 release](https://github.com/hellsinger-cyber/Cuba-Libre/releases/tag/v3.7.0) · [Credits](https://github.com/hellsinger-cyber/Cuba-Libre/blob/v4.1.0/ATTRIBUTION.md)

Thanks to the Tequila, VODKA and Darner contributors, including the authors of [Tequila #615](https://github.com/recompdev/tequila/pull/615) and [Ememas07 #153](https://github.com/Ememas07/tequila/pull/153).
