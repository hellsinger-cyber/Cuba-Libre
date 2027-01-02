# Cuba Libre changes

## v4.6.0 HF6

**2 January 2027 · Windows x64 Native prerelease** · [Test notes](docs/cuba-libre/hf6-validation.md) · [Credits](ATTRIBUTION.md)

- Reduce the extra per-triangle data that compatible reflection programs need from 36 to 8 bytes. Keep full ray tracing geometry. Require a matching set of six readers and a compatible ray tracing path.
- Back the active sections of the hair strand buffer on demand and retain the original allocation when the layout is unknown.
- Retire eligible stale pause-menu surfaces during memory pressure. Account for recently retired mip levels for a short time and check adjacent free space before growing texture heaps.
- Reset XeSS 2× timing after interruptions and add GPU command-list diagnostics.
- Retain the mod guard for Fast-Stream. VISE and third-party mods are not bundled. The Microsoft runtime acceptance step and the HF2 Fast-Stream loading fix remain in place.

## v4.6.0 HF5

- Reduce redundant recording and descriptor work when resource identity is known. Prioritize eight measured pipeline states within the existing warmup budget.
- Add controller feedback checks and bounded input diagnostics. The standard HF6 package includes the Fast-Stream mod guard from the separate HF5 Mods Edition.

## v4.6.0 Stability HF4

**2 January 2027 · Windows x64 Native prerelease** · [Test notes](docs/cuba-libre/hf4-validation.md) · [Credits](ATTRIBUTION.md)

- Show the [Microsoft runtime terms](INSTALL.md#microsoft-runtime-terms) before the launcher opens. Remember acceptance locally per Windows account and ask again when the terms change.
- Retain the HF2 fix for a Fast-Stream loading crash. Cache files stay open until the GPU finishes reading them.
- Detect rapid growth in local memory demand on eligible 8 GB NVIDIA cards. Use fresh Windows samples to prioritize texture space that is already safe to reclaim.
- Check nearby texture heaps for smaller gaps during rapid growth or sustained displacement. Keep the existing memory budget, GPU completion checks and texture detail.
- Skip redundant D3D12 output bindings for identical depth and color views. Retain clears, draws and required state transitions.
- Add separate diagnostic counters and A/B switches. Keep HF3’s shader recipe, startup priorities, cache formats and graphics settings. A matched gameplay comparison is still pending.

## v4.6.0 Stability HF3

**1 January 2027 · Windows x64 Native prerelease** · [Test notes](docs/cuba-libre/hf3-validation.md) · [Credits](ATTRIBUTION.md)

- Prioritize ten specific pipeline variants that caused waits during an HF2 drive. Keep the existing protected priorities. Recover missing history only when both the exact draw state and the current cache entry match.
- Keep the 6,144-entry startup budget and up to 768 additional eligible entries. A gap between batches can trigger a refill. Time, memory, cancellation and **Play Now** still take precedence.
- Report prior ranks, catalog matches, submitted work and stop reasons. Keep HF2 rendering, shader identity and cache formats. Startup can take longer. The effect on gameplay 1% lows still needs a controlled comparison.

## v4.6.0 Stability HF2

- Start new profiles with Fast-Stream **Off**. When enabled, wait for 32 consecutive qualifying world frames, hold cache file references until GPU completion and fall back to ordinary reads on detected batch failures.
- Bound in-flight mip requests on smaller cards. Under sustained Windows memory demotion and urgent pressure, consider one extra superseded render target per scan for deferred release. Recheck its lifetime before release.
- Add dropdown indicators for Fast-Stream and VIPT and expose the waiting and fallback state.

## v4.6.0 Stability HF1

**Modified by the Cuba Libre project on 1 January 2027.** This was an intermediate development build. HF2 changed the default Fast-Stream setting to Off.

This Native hotfix keeps the v4.6.0 SSA optimizations, fog tuning and reference profile. See [what to test](docs/cuba-libre/hf4-validation.md) and [source credits](ATTRIBUTION.md).

- Added the DirectStorage 1.4 Fast-Stream texture cache with an initial 8 GiB request, disk and mod checks, and fallback to ordinary reads. Full mode fills during gameplay.
- Added optional VIPT 0.4.2 path tracing with a split comparison and DXGI budget checks. The default is Off.
- Removed shared poll counter updates for the default unlimited worker schedule. The launcher distinguishes requested async compute from the observed worker mode.
- Preserved keyboard layouts after the weapon wheel and adjusted mouse and trigger routing in scripted scenes.
- Delayed cleanup of the benchmark camera and guarded against a change of owner or an active handle.

The broad high-FPS script and physics changes remain outside HF1. No gameplay or FPS benefit is claimed.

## v4.6.0 Stability

Separate Native test build based on v4.5.0. The reference profile remains 1440p DLSS Quality with hardware RT and XeSS 2×.

- Auto requests six recording workers sharing five async compute contexts on an eligible i5-10400F. The fallback keeps five workers. Existing manual choices remain available.
- Added batched descriptor copies for asynchronous compute dispatches and cache-line separation for the locks guarding view tables.
- Added per-worker reuse of 2D texture upload layouts. Only geometry and placement are cached. Every read uses the current texture bytes.
- Updated the SSA shader compiler passes with an NVIDIA default of eight and enabled the EngineHook fog adjustment by default. The separate shader recipe requires first-run preparation. Leave previous caches intact.

See [release notes](RELEASE-NOTES.md) for the comparison procedure and [credits](ATTRIBUTION.md) for source details. No gameplay performance result is available yet.

## v4.5.0 Stability

Standalone Native test build based on v4.4.0. The desktop reference uses an RTX 3050 8 GB, an i5-10400F and 32 GB RAM. 

- **VRAM pressure.** On eligible 8 GB NVIDIA cards, three fresh Windows samples with at least 128 MiB of displaced memory enable an extra search for an exact local fit. If earlier searches would split a large gap, the allocator checks up to 16 more slots. Stale data cancels eligibility. A sustained recovery to 64 MiB or less clears the signal. No additional reservation, shader changes or forced eviction.
- **Small texture uploads.** During that pressure window the allocator can place a 64–192 KiB upload in an existing gap with up to 128 KiB left over. The previous exact-fit path takes priority. The bounded search only uses ready local heaps and keeps the normal ownership and release checks.
- **Command recording.** Dispatches on the graphics queue can batch CPU descriptor copies and reuse bounded CPU scratch capacity. Existing draw controls still apply. The asynchronous compute queue keeps its previous path. Two groups of 1712×960 mesh commands now have separate time counters from existing GPU samples. These counters overlap the parent timing.

The first comparison uses Series S, 2560×1440, DLSS Quality, hardware RT, Smooth lighting, Adaptive water and XeSS 2×. Keep the same route, weather and camera. Compare real FPS, the slowest 1% of frames and time above 100 ms separately from generated output. No gameplay gain has been measured in this build. The launcher can revalidate compatible caches on first start.

For isolated tests, set `CUBA_V45_DRAW=0` to restore the prior dispatch path. Set `CUBA_V45_HEAPS=0` to disable the small-upload extension. Set `CUBA_V45_WDDM=0` to disable the pressure signal and both extra searches. Restart the launcher after changing the environment.

## v4.4.0 Stability

Local Native test build based on v4.3.0. The reference setup is Series S, hardware ray tracing, 2560×1440 DLSS Quality (1712×960 internal), Smooth and XeSS 2×. 

- **Adaptive water** uses the existing Fidelity shader. After eight consecutive frames under pressure it detaches the history buffers. Release waits for the relevant GPU work to finish. Six consecutive clear frames with at least 384 MiB of headroom allow recovery. Original now uses the engine alone. Fidelity retains the previous pressure limits.
- **Texture memory** on eligible 8 GB cards can bring larger, already discarded local allocations forward within the existing release batch when memory is tight. The batch limit, quality levels, ray tracing and texture detail stay unchanged. Set `CUBA_V44_VRAM=0` for the previous ordering.
- **Pipeline reuse** checks fifteen previously slow variants against local history and the current driver cache. They follow the earlier protected entries. This keeps them near the front as history changes. The build does not increase the preparation budget. Use `CUBA_V44_PSO=0` for the v4.3.0 ordering.

There are no shader changes. Play can still validate caches for the new path. No gameplay speedup or quality comparison has been established on this version.

## v4.3.0 Stability

Local test build based on v4.2.1. The reference profile uses Series S, hardware ray tracing, DLSS Quality at 2560×1440 (1712×960 internal) and XeSS frame generation 2×. The goal is to sustain 16–18 rendered frames per second on the desktop RTX 3050. A matched gameplay test is still needed.

- **Draw setup** looks for a matching read-only descriptor range inside an existing table before writing another one. The scope is bounded to avoid an open-ended search on busy frames. Compare with `CUBA_V43_DRAW=0`.
- **Texture memory** uses exact small gaps when Windows has repeatedly moved data out of local memory. After an observed allocation burst, it can avoid an intermediate 8 MiB block while both memory checks allow a regular block. The existing budget, quality and urgent upload rules still apply. Compare with `CUBA_V43_REUSE=0`.
- **Pipeline warmup** moves up to seven known slow cache hits forward within the existing queue. It preserves the earlier priorities and checks the draw state, quad mask and local disk entry. Compare with `CUBA_V43_PSO=0`.

Set one optional switch at a time before launch. The GPU driver can validate or prepare entries for the new path. Keep the existing cache. 

## v4.2.1 Hotfix

This is a local Native test build for the RTX 3050 desktop, i5-10400F and 32 GB RAM. The reference configuration starts at 1440p with Series S, DLSS Quality, hardware RT and XeSS 2×. The installations keep independent saves.

- **Upscaler Off** requests 1:1 temporal antialiasing on supported outputs. This can increase GPU time. DLSS Quality still targets 1712×960 for 1440p. Native / DLAA remains a separate choice. Explicit scale overrides take priority. For a comparison, use `LARP_PC_TRUE_NATIVE_OFF=0` on a fresh start.
- **Frame pacing** can move part of an existing frame limit wait ahead of input. It requires six recent positive waits and leaves a safety margin. At most 6 ms can move per tick. The original timing remains in use with frame generation, active Reflex or display pacing. Check `v421_preinput_ticks` and `v421_preinput_us` in the log. Use `LARP_PC_PREINPUT_PACE=0` to opt out.
- **Cache protection** keeps the driver cache enabled when Windows has only a header or cannot confirm the matching cache. A separate local record can reuse a completed disk inspection. It distinguishes full preparation from the play subset. A new path, GPU, driver, runtime, changed pack or incomplete inventory can still trigger checks. Do not copy preparation markers manually.

No shader changes. Frame times and visual quality still require a gameplay comparison.

## v4.2.0 · Texture memory and cached draws

This local test build uses the 8 GB RTX 3050 desktop, i5-10400F and 32 GB RAM as its reference. The starting profile is Series S at 2560×1440 with DLSS Quality, hardware ray tracing and XeSS frame generation 2×. Real FPS and frame pacing still need a gameplay comparison with v4.1.0.

- Under sustained WDDM pressure, a required texture upload of at most 8 MiB can use one 8 MiB block when the usual 32 MiB background allocation has too little headroom. The allocator tries at most once in five seconds and keeps all previous fence checks and the ordinary fallback. The next upload can still require 32 MiB. Compare `sum_v42_created`, `sum_v42_hits` and `sum_v42_regrew` with the synchronous allocation times. Set `CUBA_V42_PRESSURE=0` for the previous behavior.
- Two draws in the previous 1440p run waited 24 and 21 ms for disk restoration. The startup queue can move these exact device-specific recipes forward after protected entries if present in compatible history. The queue budget is unchanged. Check `v42_ranks` and `v42_selected`. Set `CUBA_V42_PSO=0` to restore the previous order.
- The usual 16× anisotropic filter stays active. The optional `CUBA_V42_FILTER=1` experiment keeps ordinary non-tiled and border trilinear samplers at their original filtering while preserving anisotropy on tiled surfaces and samplers that request it. Inspect decals and distant signs at an angle. An explicit `LARP_ANISO_ALL` takes precedence. Candidate counters count registration attempts, including duplicates, at powers of two.

Change one switch at a time and restart the launcher. Keep the two installations separate. This version uses the existing shader and pipeline formats. The launcher can still validate or fill missing data.

## v4.1.0 · Exposure and texture memory

> [!IMPORTANT]
> **Optimized specifically for my desktop**
>
> I tune Cuba Libre on an **NVIDIA GeForce RTX 3050 desktop (8 GB VRAM), Intel Core i5-10400F (6 cores / 12 threads), 32 GB RAM, Windows 11 and a 2560×1440 G-SYNC monitor**. My reference profile uses Series S, 1440p DLSS Quality, hardware ray tracing and XeSS frame generation 2×.
>
> I cannot guarantee the same performance, stability or image quality on another system. Drivers, laptop power limits and available memory all matter.

The development build targets the RTX 3050 8 GB, i5-10400F and 32 GB RAM. Start with Series S, 2560×1440, DLSS Quality, hardware RT and XeSS frame generation 2×. Frame generation is independent of the DLSS exposure adjustment. Gameplay results on this system are pending.

- Automatic DLSS Super Resolution uses an exposure scale of 0.25, following [Tequila #615](https://github.com/recompdev/tequila/pull/615). Engine exposure, Native DLAA and Ray Reconstruction retain 1.0. Look for `v41_dlss_exposure` after a successful evaluation. To compare the scale alone set `LARP_DLSS_EXPOSURE_SCALE=1`.
- After checking the owner, model, descriptor, DXR state and the entire memory range, the renderer can leave the console builder's unused workspace without physical backing. This adapts [Ememas07 #153](https://github.com/Ememas07/tequila/pull/153). The 40 MiB Series S descriptor is a potential saving. The actual change in residency depends on the driver. Look for `v41_console_scratch_mib=40 omit_copy=true`. The real D3D12 graphics and compute workspaces remain intact. Set `LARP_PC_RAY_SCRATCH=0` to restore ordinary allocation.
- On supported NVIDIA cards during active rendering with fresh WDDM data, voluntary texture moves can use existing gaps only when the estimated margin is 512–1,280 MiB and the earlier pressure guard is inactive. Required migrations and new uploads keep priority. `sum_v41_move_sync_us` counts synchronous texture heap creation time for moves, including required migrations. It is part of the existing sync total. Set `CUBA_V41_LOCAL_MOVES=0` to compare with the previous policy.

Use one switch per comparison and restart the launcher. Keep v4.0.0 separate. Let the launcher verify copied shader and pipeline data. No shader code or cache format changed.

## v4.0.0 · Previous stability changes

This build targets 2560×1440 with DLSS Quality, XeSS frame generation 2× and hardware RT on the 8 GB RTX 3050. The allocator and timeout changes also apply at other settings when their conditions are met. The test target was 15–16 real FPS.

- During sustained WDDM demotion, ordinary local texture uploads may check up to 16 extra free ranges for an exact match. Existing GPU completion checks and quality limits remain in force. Set `CUBA_V40_GAPS=0` to disable this search for a comparison.
- A texture that arrived between the first check and the urgent request can avoid a redundant wake-up. A timeout uses a single nonblocking lookup and preserves a replacement descriptor. Set `CUBA_V40_BRING=0` to disable the early recheck. The timeout protection remains active.
- Session logs distinguish pending texture copies, render targets, buffer heaps and DXR scratch from completed work. Their byte counts describe renderer queues and can overlap. Use WDDM measurements for residency. The periodic report now includes snapshot and logging time.
- The launcher explains DLSS frame generation 2× on RTX 20/30 hardware. The compact FPS panel uses the observed ratio when it has usable samples. A selected multiplier alone cannot produce a measured rate.
- **PC Setup → Native Save Manager** supports local save import and restore after confirmation. Play snapshots changed saves before a normal launch. It retains ten verified automatic copies plus independent backups from an import or restore. Modified copies are preserved.
- Shader code, ray tracing settings, texture detail and pipeline formats are unchanged. Keep both versions separate and let the launcher validate the copied cache on first use.

## v3.9.1 · Launcher and water stability

This patch keeps the v3.9.0 installation, graphics settings, saves and caches in place. The first launch can check the pipeline inventory after the Native library changes.

* The launcher shows the chosen CPU profile, worker count and async compute request. Standby means that a saved choice needs different settings to take effect.
* The existing MFG preference is used only when starting with DLSS frame generation or Auto and a multiplier. XeSS, FSR and disabled frame generation leave the module unloaded. Restart the game to change this startup choice. DLSS upscaling works separately.
* Repeated memory pressure can delay the return of the water filter by up to two extra clear frames when the available budget is still small. The filter still stops immediately under pressure. No shader or RT quality settings change.
* After a local upload misses the existing cache during sustained demotion, the renderer can check up to 128 older, fully released texture placements for one compatible slot. The original residency and lifetime checks remain in effect. The counters report additional attempts, returned slots, successful retries and held water passes.

To compare one feature at a time, set either `CUBA_V391_WATER=0` or `CUBA_V391_REFIT=0` for one run and restart. Both are enabled by default. Gameplay results for this patch are pending.

## v3.9.0 Stability · Native

The independent desktop profile starts at 2560×1440 with DLSS Quality (1712×960 internally), XeSS frame generation 2×, hardware ray tracing, Series S, Smooth and RCAS 0.30. The target is 15–16 rendered frames per second on an RTX 3050 8 GB, i5-10400F and 32 GB RAM. Gameplay results are pending. The previous 1440p run used DLSS frame generation 3×, so it cannot isolate the effect of this version.

* Repeated heap growth after compaction can defer one optional move in the affected size class. This requires sustained WDDM demotion, active frames and at least 256 MiB of headroom. Urgent uploads, cleanup and the existing safety checks remain in effect.
* Repeated file streams over 4 MiB and up to 8 MiB may enter the highest adaptive tier. The cache keeps at most one such stream per shard within its existing 768 MiB budget. This is a selective adaptation of the idea in [Tequila #570](https://github.com/recompdev/tequila/pull/570). The worker queue now reports its peak urgent wait separately.
* A previously delayed draw moves up the existing warmup list only if the exact state and local adapter cache match. A secondary table recovers immutable material uploads displaced in the same frame. Length and every word must match.
* XeSS 2× may keep the exclusive HUD-free SDR image until Present across the standard 1080p and 1440p presets, including Native DLAA. Quality+ is specific to Series S at 1080p with DLSS. At 1440p it falls back to Quality. Depth and motion still use immediate copies. Existing error recovery remains enabled.
* This build keeps the v3.8.0 shaders and the pipeline format. Keep any existing cache. A launcher check on first use can still take time.

For isolated comparisons, set one of `CUBA_V39_HEAPS`, `CUBA_V39_WARM`, `CUBA_V39_PSO`, `CUBA_V39_TABLES` or `CUBA_V39_XESS` to `0` for one run and restart. Each disables only its corresponding experiment.

## v3.8.0 Stability · Native

The desktop test uses Series S, 1920×1080 DLSS Quality+ (1360×768 internally), XeSS FG 2× and hardware RT on an RTX 3050 8 GB. The independent test profile starts at RCAS 0.30. The optional 0.35 step increased contrast in an HDR edge test and slightly brightened a point highlight. The water, lighting, paint, hair, shadow and texture options carry over from v3.7.0. Other hardware may behave differently.

* Long frames now report separate CPU timings for the DXGI Present call, XeLL Sleep, refresh waits and remaining presentation work. The FPS limiter, flip fence and existing XeSS fence samples provide context. These intervals can overlap. An asynchronous presentation has no synchronous breakdown.
* Eligible graphics tables of 4–64 words classify descriptor slots with two bit masks. This preserves copy priority, resource lifetimes, geometry and draw order. Set `CUBA_V38_DRAW=0` before launching to compare with the earlier lookups. The sampled 1360×768 six-target GPU runs now show which mix of direct and indirect commands was issued. Each sample covers a whole run.
* Choose 0.35 or 0.3 under **Settings → Upscaling & Frame Gen → Upscaler Sharpening**. The setting persists when changing presets. The renderer passes the selected value to the existing filter and records the actual amount in the log. It uses inline storage for the filter constants.

The shader binaries and pipeline identifiers are unchanged. Keep your cache. A new path, a changed driver or missing entries can require a preparation check. Gameplay performance and visual stability still need a matched comparison.

## v3.7.0 Stability · Native

> [!IMPORTANT]
> **Optimized specifically for my desktop**
>
> I tuned Cuba Libre on an **NVIDIA GeForce RTX 3050 desktop (8 GB VRAM), Intel Core i5-10400F (6 cores / 12 threads), 32 GB RAM and Windows 11**. My reference profile uses 1080p DLSS Quality+, XeSS 2× and hardware ray tracing.
>
> These specifications describe my development PC. I cannot guarantee the same frame rate, stability or image quality on another PC. Laptop power limits, GPU drivers and available memory can change the results.

The local desktop profile keeps Series S, 1920×1080, DLSS Quality+ (1360×768), XeSS 2×, hardware RT and RCAS 0.3. All visual options carry over from v3.6.0.

* The renderer skips a stencil reference update when only the unused upper bits changed. The first state of a fresh command list is always emitted. `v37_stencil_saved` counts newly avoided calls.
* One cached graphics pipeline associated with a long mission stall receives an earlier slot after existing priority entries. The exact draw, topology variant and cache entry must match. The existing warm-up budget is unchanged.
* The existing GPU timestamp samples now distinguish direct and indirect work for six colour targets at 1360×768. The `v37_plus_` fields cover whole sampled runs and cannot identify the cost of a single shader. The settings log records changes to shadow levels separately. RT and raster shadow modes stay as configured.

The three independent environment switches `CUBA_V37_STENCIL=0`, `CUBA_V37_PSO=0` and `CUBA_V37_MIX=0` disable stencil reuse, mission prioritization and the new GPU breakdown respectively. Use one at a time for diagnosis. No shader, cache format, pipeline key or frame generation mode changed. Real FPS and visual results require a gameplay comparison.

## v3.6.0 Stability · Native

The desktop test starts at 1920×1080 with Series S, DLSS Quality+, XeSS frame generation 2×, hardware ray tracing and RCAS 0.3. Quality+ draws at 1360×768. Standard Quality draws at 1280×720. The additional 13.3% input pixels may cost GPU time. Select Quality in the launcher and set Upscaler Sharpening to Auto (0.2) for the earlier image settings.

* Quality+ uses the existing daylight and rain filters. Other output sizes or upscalers fall back to Quality. Native DLAA remains selectable.
* In paired SDR presentations with XeSS 2×, the renderer can keep the exclusive HUD-free image valid through Present. Depth and motion still use immediate copies. Disable this extension with `CUBA_V36_XESS=0`.
* On a small texture allocation miss during confirmed WDDM demotion the renderer checks recently released slots once before growing the heap. Set `CUBA_V36_SMALL_REFIT=0` to skip this check. Uploaded bytes are not a measure of VRAM saved.
* Get a clean baseline before enabling mods. The Mods tab manages the Play/mods folder and load order. When a plugin loads, Native may leave out CPU scheduling optimizations for compatibility. Compare frame times after each change.

Gameplay performance and visual quality still require a test drive.

## v3.5.0 Stability · Native only

The desktop test profile uses Series S, 2560×1440, DLSS Ultra Quality, XeSS frame generation 2× and hardware ray tracing. The separate laptop edition starts at 1920×1080 with the same rendering profile and automatic memory and worker budgets. Either resolution can be changed. The launcher still uses Play/tequila.exe as its Native host. It cannot run the Classic renderer.

* Pipeline preparation keeps the existing protected set. It can prioritize six previously delayed draws and warm additional cached states only with sufficient free RAM, commit headroom, GPU budget and time. The 16 GB laptop skips the extra batch.
* Long frames report overlapping waits separately from time with no identified cause. Displayed frame counts with frame generation are distinct from rendered FPS.
* A guarded correction helps keep ray-traced objects in reflections near a distance threshold. The launcher also offers **Finer hair (test)** and **Steady indirect light (test)**. Both start off. Try one at a time and restart. The hair variant is generated separately from the player's files. The light shader requires a known source and bindings. The original pack stays in place.
* This build has no measured gameplay speedup. Test a repeatable route at the same time of day and compare frame times and image quality.

## v2.9.0 Stability

The private profile continues from a separate copy of v2.8.0. It uses Series S, 2560×1440, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting. Native DLAA remains available. Saves and cache updates stay in the version you play.

* Two exact cached pipeline states that stalled during the previous drives join the 137 protected states in the existing warm-up budget. The driver and cache must accept the requested variants. This can move work to startup.
* After three consecutive fresh WDDM readings with at least 32 MiB of local-memory demotion, the texture uploader can recycle a bounded part of a backlog or pick up later releases before the next batch. Only slots whose last references have gone qualify. The two batches share a limit of 64. The renderer keeps upload priorities, fence rules and texture quality intact.
* Graphics lists with six colour targets and depth can reuse an identical prefix or suffix of a recent read-only descriptor table. Every requested slot is checked after the usual waits, lookups and offset calculations. The temporary index resets for every list. The existing GPU samples at 1712×960 now identify draw types and the presence of a recurring mesh and pixel program pair. The two breakdowns cover the same intervals.

The changes keep shader contents, pipeline keys and cache formats unchanged. For isolated comparisons set `CUBA_LIBRE_V29_PSO`, `CUBA_V29_PRESSURE`, `CUBA_V29_DRAW` or `CUBA_V29_MIX` to `0` individually before launch. The last switch controls only the extra attribution. Compare matching routes, including an interior exit after a map visit. Real frame rates, stutters and visual results still require gameplay measurements.

## v2.8.0 Stability

This private build starts with Series S, 2560×1440, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting. Native DLAA remains selectable. The local profile starts from an independent copy of v2.7.0. Saves do not sync between versions.

* On this 32 GB system, the unpacked stream cache can grow from 256 to 512 MiB when both available physical memory and commit headroom reach 8 GiB. If either drops below 5 GiB, new inserts gradually drain oversized partitions. Emergency release remains immediate. Explicit cache limits take precedence.
* After repeated WDDM demotion and rapid regrowth of a texture heap, a bounded delay can prevent an optional move from competing with fresh uploads. Demanded uploads, emergency reclamation, mip selection and GPU fences remain unchanged.
* The graphics recorder retains small CPU arrays for unused layout slots after invalidating their contents. It avoids a second target walk only when the exact views and resource state have already been verified. New counters group existing GPU samples by colour target shape and draw density.

Set one of `CUBA_V28_WARM`, `CUBA_V28_PRESSURE` or `CUBA_V28_DRAW` to `0` before launch to disable that change for comparison. No shader or pipeline format changed. In-game throughput and recovery after leaving an interior need a controlled comparison with v2.7.0.

## v2.7.0 Recovery

The private copy uses Series S, 2560×1440, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting. Native DLAA remains selectable. The copy has its own profile, save files and compatible cache from v2.6.0.

* On a small graphics card under pressure, the renderer can retire a temporary target last used just after leaving the map. A write during the visit, an idle interval and a later write to overlapping pool memory must all be observed. The final check covers texture identity and both access stamps. Retirement follows the normal GPU lifetime rules.
* Two recent WDDM readings can extend the search for a suitable gap for local texture uploads. The search inspects at most 16 more slots. Required uploads, mip levels and the existing VRAM budget are unchanged.
* A graphics command list may skip a redundant colour target bind only when the ordered views, depth, resource state and descriptor lifetime still match. Draws, ray tracing and shaders are preserved.

The normal session log records roughly one additional line per second. It separates rendered frames from reported generated images. It also tracks map transitions, draw counts, aggregate CPU timings, upload activity, texture retirement and recent residency samples. Concurrent worker timings can overlap. The original GPU timestamp reports and BLAS observations continue at their existing cadence. Gameplay and logging overhead still need measurement.

For an isolated comparison, set one of `CUBA_V27_MAP`, `CUBA_V27_PRESSURE`, `CUBA_V27_COLOUR` or `CUBA_V27_TRACE` to `0` before launch. The last switch disables the additional timeline. The original v2.6.0 installation remains available.

## v2.6.0 Scene Stability

The separate local profile starts with **2560×1440, Series S, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting**. Native DLAA remains selectable. The private installation uses an independent copy of the v2.5.0 profile and compatible caches.

* The renderer batches short, fragmented descriptor copies and reuses matching scissor calculations. It keeps draw order, geometry, shaders and ray tracing intact.
* On supported NVIDIA cards under memory pressure, an upload can reuse a closed, empty local texture heap after the safety checks pass. The worker can release a small batch of retired resources before accepting uploads.
* Two fresh WDDM readings can reduce the allowance for unused textures in steps. Continued demotion can trigger one bounded cleanup between regular passes. The original emergency limits still apply. The renderer keeps requested mip levels and waits for recovery before allowing optional growth again.

For comparisons, set `CUBA_V26_DRAW_SETUP`, `CUBA_V26_HEAPS` or `CUBA_V26_PRESSURE` to `0` individually before launch. The GPU timing sample groups colour, depth and mixed work. It does not identify gameplay events. Compare rendered frame times, 1% lows, demotion duration and pipeline waits on the same route as v2.5.0. Gameplay results are pending.

### Measuring repeated ray tracing builds

The v2.6.0 test profile leaves the Series S structure budget unchanged. Each existing renderer report includes a `v26_blas` block for the preceding interval. It records full bottom-level builds separately from updates, the high-water mark of engine-managed pieces and zero returns from the engine allocator. A fast match requires release followed by a new eligible build from the same source description and matching tracked write stamps within one to eight rendered frames. Weak matches, changed stamps and same-frame copies are separate. A match does not establish why a structure was released. Set `CUBA_V26_BLAS=0` before launch to disable observation. There are no additional GPU readbacks or per-frame log files.

## v2.5.0 Quality Stability

The separate local profile uses **2560×1440, Series S, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting**. Native DLAA remains selectable. The profile, saves and compatible cache are independent copies from v2.4.0. Only the copy switches back from Balanced to Quality.

* On supported NVIDIA cards with a small memory budget, the renderer uses fresh WDDM samples to detect sustained pressure. It can return idle, empty texture heaps in small steps and retains the existing fallback rules for urgent pressure. Live texture quality is unchanged.
* The existing warm-up budget now prioritizes 16 more cached pipeline variants that caused waits in the two reference sessions. A matching local entry is required. The launcher retains the previous bundled pipeline list alongside the newer local list and still validates the cache.
* A third lookup slot can reuse an exact geometry unpack within the same batch. Ray tracing builds and draws are preserved. Sampled GPU intervals now identify more of the draw work involved. A mixed interval can cover several draws and cannot establish the cost of a single shader.

No shaders changed. Gameplay performance is unmeasured. Use the same route and settings as v2.4.0 and compare rendered frame times, 1% lows, memory pressure and pipeline waits separately from frame generation.

## v2.4.0 Frame Stability

The local test profile uses **2560×1440, Series S, DLSS Quality, XeSS Frame Generation 2×, hardware ray tracing and Smooth lighting**. Native DLAA remains selectable. The private installation has its own profile, save data and compatible cache copied from v2.3.0. Progress in each installation is independent.

* Sixteen additional pipeline variants seen in slow draws get priority after the previous 105 within the existing warm-up limit. Each must match a local cache entry.
* A small sample of mixed graphics command lists records four timing intervals using the existing completion fence. These intervals include setup work. They cannot isolate the cost of one shader.
* When the idle texture allowance reaches zero, the renderer also releases remaining unclaimed entries. It records pending texture copies separately from OS-reported memory usage. Under pressure the extra water filter pauses and resumes on the second clear frame.

For the first comparison, keep the same settings throughout the drive. Compare rendered frame times, 1% lows and late-session slowdowns separately from the displayed frame rate. A gameplay comparison is still pending.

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

## v1.9.0 Automotive Fidelity

Based on v1.8.0. **Car paint reflections** in Quick Settings changes the order in which eligible dry vehicle pixels request a ray over eight rendered frames. The aim is to reduce visible clusters and flicker in reflected light. The renderer keeps the original acceptance probability, roughness, normals, coat selection and material colour. It adds no render pass, texture or history buffer.

The change applies to the matching NVIDIA Native material program. Wet layers, submerged surfaces, other material classes and the alternative Max RT programs keep their previous paths. Switch the option off and restart the game to restore v1.8.0 sampling without changing hardware RT, DLSS or frame generation. A different installation path may still require driver preparation.

A synthetic D3D12 test checked the material program on an RTX 3050. Visible quality and real frame rate still need an in-game comparison. Slow pans in opposite directions are especially useful because regular camera movement can interact with the sample pattern.

## v1.8.0 1440p Stability

Built from v1.6.0. The v1.7.0 cache probe is excluded. No driver cache migration or manual cache cleaning is required.

- The DXR geometry pass can reuse a second matching result within a batch. It verifies all source addresses, constants, counts and work dimensions before reuse. No geometry is omitted.
- Keep the 1.6.0 Daylight and Rain Fidelity shaders. A larger shared tile produced identical test pixels but cost more GPU time on the RTX 3050.
- Adaptive texture placement reuses the existing small-card pressure signal at 85% of the current budget. The allocator checks up to sixteen additional gaps across eight nearby heaps. Existing eviction thresholds, mip selection and copy fences remain in force.
- Four cached graphics states observed in the v1.7.0 drive receive priority after the existing 92. A masked and unmasked draw are checked independently against the cache. The warmup limit stays at 6,144.
- Keep hardware RT, DLSS Ultra Quality, Native / DLAA, rain, water, shadows and frame generation settings. In-game performance awaits a comparable drive.

## v1.6.0 1440p Performance

- Share invariant calculations across all 35 Fidelity water taps. Preserve the v1.5.0 program as the first fallback and compare lighting and history bytes in off-screen D3D12 tests.
- With Adaptive texture memory, check up to eight nearby heaps for a tighter fit under pressure. When headroom drops below 512 MiB, eligible uploads can reuse space before local compaction starts. Keep pending migrations and active copies protected.
- Give four complete graphics pipeline keys from the v1.5.0 1440p drive priority after the previous 88. Retain the warmup limit, disk format and driver validation.
- Preserve the existing RT, DLAA, Ultra Quality, lighting, rain and frame generation options. The reference gameplay results in the README belong to v1.5.0.

## v1.5.0 Water & Reflection Fidelity

- Reduce the influence of distant reflection samples along edges and across ripples. Keep the existing ray count, search area, material roughness, history textures and memory safeguards.
- Use the actual contribution of previous water samples to decide how much of a reflection to keep. A matching neighbour with zero contribution can no longer preserve a stale reflection.
- Use the same Fidelity program during warmup and at draw time. Fall back to the v1.4.0 program if the driver rejects the new one. Keep the Original switch, RT, Native / DLAA and frame generation options.
- Add off-screen comparisons for fine reflections, partial shoreline tiles, moving surfaces and GPU time at two Ultra Quality input sizes.

## v1.4.0 Weather & Image Clarity

- Fade the additional rain intensity between 40% and 70% of a transition to a dry preset. The game controls the remaining rain, ground moisture and puddles.
- Detect pale and dark clusters in the existing five-sample HDR filter. Keep strong highlights and straight markings outside the cluster correction.
- Limit added contrast on small local peaks and valleys in Daylight edges. Keep hardware RT, Native / DLAA, frame generation and the original DLSS mask selection.
- Record why a reactive or transparency guide was omitted from DLSS during a shower. Add direct comparisons with v1.3.0 on a D3D12 test image.

## v1.3.0 Rain Fidelity

- Add a Native launch switch for controlled comparisons with v1.2.0. Use a smooth, bounded lift only on paired free-roam rain channels controlled by the active rain fix.
- Reduce dark single-pixel and cluster outliers during showers inside the existing five-tap HDR Daylight pass. Retain the old program for dry runs, unsupported paths or shader creation failure.
- Keep DLSS mask semantics, Native / DLAA, RT limits, texture quality, the shader catalogue and pipeline validation unchanged.
- Add off-screen GPU tests and diagnostics for the rain blend, DLSS inputs and actual shader selection. Gameplay results depend on the scene and hardware.

## v1.2.0 Visual Fidelity

- Reduce added sharpening on stair-step corners in the existing HDR RCAS pass, using the five samples already loaded by each thread. Keep the prior 1080p and 1440p paths available for comparison and automatic fallback.
- Add an optional middle-distance soft sun shadow experiment. Preserve the near and far caps and explicit player overrides.
- Log the selected sharpening program when its output size changes. Keep Native / DLAA, RT limits, shader pack identity and the pipeline warm-up quota.
- Add an off-screen A/B GPU cost test, HDR pixel comparisons, launcher migration checks and an audit of every supported full pipeline inventory.

## v1.1.0

- Added bounded, budget-aware texture residency and reuse, with an Original switch for comparisons.
- Added an opt-in local-light ray tracing correction for eligible NVIDIA DXR 1.1 devices. The previous path remains the default.
- Preserved the first 87 pipeline priorities and added one exact draw state within the existing warm-up quota.
- Kept the VRAM and shared-memory readings independent. Memory accounting reports sustained differences and distinguishes missing measurements from zero.
- Isolated launcher webview storage for this version. No change to shader content, cache admission rules, Native / DLAA or lighting presets.

## v1.0.0

- First public package layout with a top-level Cuba Libre.exe and a portable per-installation profile.
- Automatic default controls and fresh settings. No inherited game paths or automated play mode.
- Native renderer and lighting controls carried forward from Tequila Private R21, including Smooth and High, water filtering and Native/DLAA for Series S.
- Cuba Libre intro, UI and F9/F10 identity. The About screen preserves upstream credits.
- Direct3D 12 Agility, SDL3 and XeSS packaged together. Other runtime installations are opt-in. The launcher does not use upstream application updates.
- No performance change relative to R21 is claimed.

The previous Tequila release history follows for reference. Its instructions apply to upstream builds only.

# Changelog — Tequila

## v0.7.2 (2026-12-26) — Trophies, fixes for the native version, mods and Series S

**Your shaders are kept** when you come from 0.7.1: only the one for fog is made again.

### Trophies
- **The game's 54 trophies, on your PC.** A new **Trophies** page in the launcher shows the ones you have and how far you are with the others. Those worth 50 G or more have a golden cup and a sound of their own.
- **A notice in the game** when you unlock one, in the colours of your theme with a soft sound.
- **Make it yours:** **Customize** on that page has three sizes, six places on the screen, and how loud it is.
- **Classic and native** share the same list. What your save already has is taken over at the first start, without a row of notices.
- **On by default;** **Record trophies** on that page turns it off. It stays on your PC and has no link to an Xbox account.

### Fixed in both versions
- **Fog and clouds:** one of our programs wrote its light into the wrong textures (found by Stervakim in #91, by Ememas07 in #95).

### Fixed in the native version
- **It starts with ray tracing off** (#55, #59, by Ememas07 in #96). It closed there with 0x80000003.
- **Series S: pitch-black shadows** (#55, by ssobii2 in #57, with pictures before and after). In that mode a program of the game wrote past the end of its list and wiped the settings of the light probes behind it. This may help with the white glare too, but that is not confirmed.
- **Textures that were already gone** no longer stay in use by the graphics card, which could show wrong textures or end the game (by spidercraft in #60).
- **Roads, walls and floors seen at a flat angle are sharp:** 16x anisotropic filtering on every surface texture (from Darner). `LARP_ANISO_ALL=0` goes back.
- **Stains and markings** no longer lose whole squares of 8 by 8 pixels (from Darner).
- **Moving objects no longer go missing from ray traced reflections** in crowded places, on cards with 10 GB or more (from LMB).
- **HDR:** no more white dots with sharpening (from Darner).
- **Sound no longer drops out at high frame rates,** and saving works at any frame rate (from LMB).
- **Phone camera:** its picture is no longer too bright. The dark edges when aiming and driving fast follow your setting (from LMB).
- **Loading screens and the main menu stop at 60 FPS,** so the graphics card no longer runs at full load there. The pause menu, the map and the game are not capped. `LARP_LOADING_FPS=0` turns it off.
- **Frame Generation** starts once the picture is steady after a loading screen, and its panels are drawn right in borderless.
- **Windows 10, and Windows 11 before 24H2:** the native version can start there with Resizable BAR on and Windows' Developer Mode on. The message says what is missing (#61, by Ememas07 in #67).
- **RTX 20 and other cards Windows says no for:** NVIDIA's driver is asked for the memory too, without a setting (by Ememas07 in #67).
- **PCs without Resizable BAR stay on the classic version,** which is much faster there. `LARP_PC_RENDER_SHARED=1` starts the native one anyway, at 7 to 15 FPS (by Ememas07 in #67).
- **PCs with two graphics cards:** the card that was checked is the one that is used.
- **Cards under 10 GB:** Max Ray Tracing stays off where Ray Reconstruction would have to step aside for lack of memory. F10 shows if it is really on (by Ememas07 in #73).

### Mods
- **New Mods page:** drop a `.zip`, a folder, a `.dll` or an `.asi` on it, or use **Add files…** and **Add folder…**. It asks before it replaces a file, says when a mod cannot load and why, and **Remove** keeps the mod in `mods\removed`.
- **Mods made for the classic version, and VISE, load in the native one too** (by Ememas07 in #66).
- **MFG Unlocker's dynamic mode** works in the native version, also with a DLSS preset of your choice (by Ememas07 in #74).

### Controllers
- **First-person shortcut** for controllers, off by default, in F10 of the native version: Square/X with D-Pad Down, L3 with R3, or a Steam grip (from LMB).
- **Xbox controllers:** vibration follows the game's slider and no longer stays on (by Ememas07 in #66).
- **PlayStation button pictures** corrected (by Ememas07 in #35).
- **A button that is stuck when the controller connects** is ignored until it is let go (from Darner).

### New options in the native version (F10, all off or neutral by default)
- **Sharper textures**, **Color temperature**, and the strength of the dark screen edges without a restart (from Darner).
- **NR Passes** and **NR Color Tone** for DLSS 5 neural rendering (from Darner).

### Launcher
- **Lists (resolution, aspect ratio, DLSS and the others) open in the look of the launcher,** no longer as a grey Windows list.
- **Prepare Shaders works for the native version** (by Ememas07 in #52): prepare everything before you play.
- **Import from Previous TEQUILA**, in PC Setup: brings your saves, settings, keys, mods and compatible shaders from another folder. It only copies, and backs up what is there first.
- **NVIDIA shader cache:** the button works on Windows accounts that are not administrators.
- **Keybinds** opens even when `bindings.ini` has lines Tequila does not know, and keeps them (#54, by Ememas07 in #75 and timorjay in #70).
- **All 14 translations** have the new texts.

### Not tested
- Tested on one PC (RTX 4080 SUPER, Windows 11). Windows 10, AMD cards, cards without ray tracing, PCs without Resizable BAR and PCs with two graphics cards were not tested by us.

## v0.7.1 (2026-12-26) — Native PC version: the update brings all its files

**Your shaders are kept:** nothing is rebuilt when you come from 0.6.0 or 0.7.0.

### Fixed
- **Native version: the automatic exposure waits for its measurement to be reset**, as the classic version already did. This may help with the white glare some players get in Series S mode, but that is not confirmed.
- **The native version's files now come with the update.** The updater of 0.6.0 left the `native` folder out, and the launcher then said **Files missing**. `tequila.exe` now carries every file the native version needs, its Direct3D 12 component included, and puts them in place when you turn it on.
- **The native version showed "v0.6.0"** in the performance overlay and in the F1 menu. It was only the label.
- **Native version: the Ray Reconstruction preset (D, E, F) is now saved** and used again at the next start. The PS5 Pro and Series S/X presets put it back to Auto.
- **DualSense: the phone and menu sounds play on your main output again** (#44, by SPIN0ZAi). They went to the controller's speaker by default. **DualSense Speaker** in Settings → Keybinds sends them there again; it is off once for everybody.

### Launcher
- **Keyboard and mouse**, in Settings → Keybinds: turn it off to play with a controller only. From the next start the game ignores both, and the cursor stays free for other apps.
- **Aspect ratio**, in Settings → Graphics (after VODKA): 16:9, 16:10, 21:9, 32:9, 3:2 or 4:3. It sets Resolution to the largest size of that shape that fits your screen. With **Window mode** on Windowed you get an ultrawide window on a 16:9 screen.
- **14 more resolutions**, 1920x800, 2560x1080, 3840x1600 and 5120x1440 among them, grouped by shape in the list.
- **Hide Pipeline Banner** (#4), in Settings → Graphics: hides the "Compiling pipelines" bar. The pipelines are still made in the background.
- **When the native version does not start, the launcher says why** next to "playing the classic one", instead of leaving the reason in `tequila.log`.
- **PC Setup** no longer reports files as missing when Tequila makes them itself at the first start.

## v0.7.0 (2026-12-26) — Native PC version (experimental), faster textures, new launcher

**Your shaders are kept:** nothing is rebuilt when you come from 0.6.0. The classic version stays the default.

Figures below were measured on one PC (RTX 4080 SUPER, Core i5-14600KF, 32 GB, 3440×1440) with VIrage. The gain depends on your PC and on the place.

### Experimental: Native PC renderer (off by default)
- **A native Windows version of the game, made on your PC from your own copy.** Turn it on with **Experimental: Native PC renderer**, in Play or in Settings → Game & Paths. If it cannot start, the classic version starts instead and says why.
- **More FPS in the city:** 42.1 FPS against 30.0 for the classic version over about 35 minutes of laps (26 of 26 laps each), P99 frame time 28.8 ms against 39.8 ms, and no hitch over 100 ms in either.
- **The first start prepares it once.** It can take half an hour or more. The progress is shown in the Play tab, with **Play now** as soon as the game can start and **Cancel**. Tequila comes with a list of 83,596 pipelines, so they are built before you play instead of during the game.
- **Works with** DLSS, Ray Reconstruction, Frame Generation 2× (and 3×/4× on RTX 40 with `MFGUnlocker.dll`), 4K HDR, ultrawide, screen effect switches and `.asi` mods.
- **Same saves, settings, keys and mods** as the classic version. Options that have no effect there are dimmed and explained.

### New
- **FPS caps above 60 without Frame Generation** (by CubanLegend, after VODKA): 80, 100, 120, 144 and 240 in the launcher and in F10. The game itself used to stop at 60. How far it goes depends on your PC and on the scene: in the city the processor or the graphics card is often the limit before the cap is.
- **Shader progress** (by Katkat95): the first start shows how many pipelines are made each second and about how long is left.
- **Frame Gen Camera** setting: Real (default) or Projection, to try if generated frames look wrong on your PC.

### Smoother
- **Textures arrive faster (#19):** more loading threads on hybrid Intel processors, more texture upgrades per frame when video memory is free (20, 10 or 5), and a limit of 48 MB per frame so that they do not cause hitches.
- **Uploads are sent ahead of the frame on NVIDIA.** `LARP_PRELUDE_UPLOADS=0` goes back to the old way.
- **Behind menus and black screens,** the graphics card is kept awake by a thread that adapts, instead of fixed waits.
- **Frame Generation 3× and 4× on RTX 40** are paced like 2×.
- **DLSS neural rendering** waits longer before it tries again after a slowdown (from VODKA 0.9.2).

### Fixed
- **Mods** (by Ememas07) load once the game is mapped and ready, instead of before it.
- **Ultrawide pause map** (by moistman7): the icons on the map keep their right shape instead of being stretched sideways.
- **Ray Reconstruction** gets the right camera direction.
- **Launcher** (by Katkat95): the top bar no longer overlaps in narrow windows, number fields are wide enough for their numbers, and the French update texts are complete.

### Launcher
- **Redesigned** in its four themes (Vice, Obsidian, Paper and Ink), with a cleaner Play page and Settings.
- **3D chrome intro** of about 3 seconds. Click or press a key to skip it; About plays it again.
- **Nothing runs behind the game:** animations, timers and checks stop while you play.
- **Clearer help:** shows whether `MFGUnlocker.dll` is there for 3×/4× on RTX 40, and explains crashes in `nvgpucomp64.dll`.
- **All 14 translations** have the new texts.

### Known limitations / not tested
- Wheels can still flicker in generated frames (#3).
- The input lag of Frame Generation 4× was not measured on screen.
- Reports on 8 GB cards (#38, #39) and on PCs with two graphics cards (#37) are still open.
- We did not test this build on RTX 50 or low-memory cards. AMD and Intel cards are not supported.
- The native version can use more or less video memory than the classic one, depending on the PC.
- In French, the title "Ready to play" stays in English.

### Credits
Thanks to **VIrage-bench**, **TrustNo1** (Darner), **skuza** / **skuzadev** (VODKA up to 0.9.2), **larp-more-better** (LMB up to 0.8.1), **CoinTosser** (Hustler), **MochaMishu** (LarpSandwich Native), **WaterFB** (PadLights), **Ememas07**, **CubanLegend**, **Katkat95**, and **moistman7**. See [ATTRIBUTION.md](ATTRIBUTION.md).

## v0.6.0 (2026-12-23) — Max Ray Tracing, smoother play, less input lag, DualSense

**Your shaders are rebuilt once:** the shader translator changed. The first start takes longer, later starts are fast again.

**If you use a preset, press it again once:** Series X and PS5 Pro have changed.

Most of what is below was measured or tried on one PC (RTX 4080 SUPER, Intel i5-14600KF, 32 GB). If something is not better for you, send a Support Bundle from the launcher.

### New
- **Max Ray Tracing, sharper reflections (Beer RR by larp-more-better):** DLSS Ray Reconstruction gets the raw reflection rays instead of reflections the game has already blurred. Water, wet roads, glass and car paint keep more detail, and car windows and paint crawl with less noise while the camera turns. It needs DLSS with Ray Reconstruction and takes effect at the next start. In the launcher: Settings → Graphics. In game: F10. Off by default; the PS5 Pro preset turns it on for cards with 12 GB or more. It uses more video memory than Ray Reconstruction alone, so watch the memory line in F9 on a card with 8 GB.
- **PS5 Pro preset:** Max Ray Tracing is on in it for cards with 12 GB or more. And it changes graphics options only now: frame generation, the FPS limit, Reflex, the view, draw distance, crowds and traffic, screen effects, sharpening and the overlay stay as you set them.
- **DualSense haptics (by Ememas07)** over USB and Bluetooth, with the strength and the engine feel of the PS5 version. The **controller's speaker** plays phone calls, the police radio and interface sounds, with or without the cable. With headphones in the controller they stay on your normal sound output. Each has its own volume.
- **Light bar and controller lights (by Ememas07):** the light bar no longer turns off or stays on one colour after switching windows, and DualSense and Xbox / other controllers have separate settings. RGB lights of other controllers such as GameSir work too (PadLights by WaterFB). Your own can be added in `PadLights.ini`.
- **Photo Mode pictures** are saved to `Pictures\Grand Theft Auto VI`, with HDR on too.
- **Discord Rich Presence:** friends see that you are playing and what you are doing. It is on by default: Settings → Game & Paths → Discord Rich Presence turns it off.
- **Portuguese (Portugal)** in the launcher, beside Portuguese (Brazil).

### Smoother
- **Fewer stutters:** upscaler features, ray tracing passes and texture heaps are made ahead of time instead of in the middle of play, and F10 no longer holds the picture while it is painted.
- **Far fewer stutters after the pause menu and after black screens:** the graphics card fell asleep there and took a quarter of a second to wake up. It now stays awake, for up to three minutes. In our test five to six slow frames after every return are gone, about one is left.
- **Less input lag with Frame Generation 2x** where the graphics card is the limit: the game no longer works ahead of it. In our test the delay went from about 65 to 53 ms.
- **Textures and objects are read in the order the game needs them.** The ones it waits for no longer stand behind ones it can do without.
- **Less work for the graphics card:** 50 new and about 100 revised hand-written shaders for lighting, sun shadows, fog, clouds and ray tracing.
- **Less video memory:** heaps that are no longer needed are given back, small textures and buffers share heaps, and old render targets go before a quality change makes the new ones. Trimming on 12 GB cards no longer has gaps.
- **Intel P+E processors:** the launcher's "Intel P+E cores" profile records on eight threads instead of five. In a busy city scene this gave 36 instead of 31 fps on an i5-14600KF.
- **RTX 20 and 30 cards:** DLSS uses model K by default instead of M, which costs these cards 14 to 24% of their FPS in press tests, and more memory. M can still be chosen in the launcher (DLSS Render Preset).
- **PCs short of memory:** the game no longer stops for a moment to give memory back.
- **Faster loading:** the game's code is prepared on several threads and the waits while a save loads are shorter.

### Fixed — picture
- **Draw distance really moves objects.** Until now the setting changed the grass and nothing else, because the game put its own distance back. Above 100% things far away keep their detail for longer and cost more processor time, below 100% a slow processor gets some FPS back.
- **Tree quality above Medium no longer makes trees vanish.** Trees far away keep their leaves for longer instead. It takes effect at the next start.
- **Series S mode, much less noise:** textures no longer show stripes and dots that change with every frame. The console sharpens its textures by hand, far too much for DLSS, FSR and XeSS, so that is left out with them.
- **Shadows:** no more shimmering edge of the sun's shadow (most visible behind moving cars), and no more dark, flickering blocks in the shadows of lamps.
- **People in the PS5 Pro and Series X presets:** skin and clothes were one step less sharp than on the console.
- **Interface smeared in generated frames:** DLSS Frame Generation is now told where the interface is (not yet in HDR at 4K).
- **Black dots:** a broken pixel in the picture given to DLSS is filled from the pixels around it. FSR and XeSS now get the same cleaned picture.
- **Layers of dirt or paint** that showed through where they are painted over.
- **HDR that Windows or the screen refuses:** the game now draws for SDR instead of showing wrong colours, and F10 says why.

### Fixed — freezes and crashes
- **The game standing still for good** when it leaves one of its own locks taken: the lock is given back, and the log says which one it was.
- **"Precompiling shaders" that never ends:** the game goes on when a graphics driver stands still for too long there. It never happened on our PC, so tell us if you still see it.
- **Crash when a script reads something that no longer exists,** reported with older saves: the game goes on instead. Tell us if you still see it.
- **Crashes during missions** when the game looks for something that is not there, and when the processor is overloaded.
- **Streaming when Windows is short of memory:** a failed read is tried again instead of being given up.
- **Weather stuck after a mission or a script.**
- **After a crash of the graphics driver** the next start writes down what the card was doing, for the Support Bundle.

### Fixed — F9 panel and alerts
- **No more false alarms:** "VRAM FULL", "LOW MEMORY" and "CPU BOUND" now show only when they are true and last.
- **F11 dismisses an alert everywhere:** the bar at the top and the red block in F9 both go, for the rest of the session.

### Fixed — controls, saves and launcher
- Quick presses on a controller are kept when a frame is slow, and PlayStation controllers are read while rumble is being sent.
- Mouse wheel notches no longer run together, and turning the wheel back works at once.
- Changing one key in F10 no longer moves others, and a bad line in `bindings.ini` no longer turns the keyboard and mouse off.
- The mouse comes back at full rate after an overlay such as NVIDIA's (Alt+Z) is closed.
- Saving no longer fails while a virus scanner or a sync client looks at the new files, or while DLSS 5 is on.
- A launcher setting this version does not know no longer blocks Save and Play.
- The launcher's window buttons are inside the window in every language (in French and German, among others, the close button was cut off), and the window no longer stands still while settings are being saved.

### Known issues
- Changing the DLSS mode in F10 can hold the game for one to three seconds.
- Memory use still grows in long sessions. On a card with 8 GB the frame rate can stay lower once the memory was full, until the next start.
- Frame Generation 4x still has more input lag than 2x.
- A few new launcher options are in English in some languages.

### Credits
Thanks to **Ememas07** for the DualSense, light, photo and Discord work, to **larp-more-better** for Beer RR and the DualSense audio code, to **WaterFB** for PadLights, and to **skuza** and **skuzadev** (VODKA) for fixes adapted from v0.9.0 and v0.9.1. See [ATTRIBUTION.md](ATTRIBUTION.md).

## v0.5.2 (2026-12-21) — Less grain and flicker, fewer freezes

**No shader rebuild:** the shader translator is the same as in 0.5.1, so your shader cache is kept. Only the two local shadow shaders below are rebuilt, in a fraction of a second.

### Fixed
- **Grainy shadows on and around characters:** the local shadow denoisers summed nine samples without averaging them, so the packed shadow value overflowed. Shadows from street lamps, car lights and other local lights are clean again.
- **Lighting, car and texture flicker with Frame Generation or when VRAM is full:** stale cached descriptors are no longer reused mid-draw, constant buffers are never read past their end, swapped textures are no longer sampled from their old copy, and views still in use are kept when VRAM pressure rises suddenly (notably on 8 GB cards). The lighting split (`LARP_P11_SPLIT`) is now opt-in.
- **Phone selfie preview stayed black:** texture readbacks now keep the bytes they do not copy and honor the destination position and the source mip size.
- **Streaming freezes and RAM growth in long sessions:** the cache of texture shapes is bounded and frees evicted entries outside its lock, and large DirectStorage decompressions are accounted for and retried after freeing optional cache copies when RAM runs short.
- **Missing or broken ground when VRAM runs out:** shared texture memory keeps each tile at its place across holes and repeated pages.
- **Wrong VRAM figures in the F9 overlay:** shared memory spill, retained pipelines, overlay buffers, descriptor and query heaps, and the DLSS, Ray Reconstruction and Frame Warp scratch memory are now counted. Cold texture trimming also keeps running when Windows lowers the VRAM budget.

## v0.5.1 (2026-12-20) — Update fix, fewer gunfight stutters, rebalanced console presets, sharper cars

**No shader rebuild:** the shaders and the shader translator are the same as in 0.5.0, so your shader cache is kept.

### Fixed
- **Stutters in gunfights and busy streets:** the per-frame GPU heap pass now runs on several CPU threads, repeated copies are skipped and streaming work is spread more evenly (by recompdev). In our gunfight test the worst frames went from about 280 ms to 45-55 ms, with less VRAM used.
- **Black photos from the in-game phone:** the photo was read back with the wrong row layout. Photos you take and send now show the picture.
- **PS5 Pro preset turned HDR off:** it now keeps your HDR, HDR calibration, gamma and display mode as they are.
- **"Unsupported shader pack entry" when updating from 0.4.3:** the 0.4.3 updater refused the new `shader-replace/raw/` folder, so the whole update. The raw Ray Reconstruction shadow programs are now built into `tequila.exe`, and the updater skips a shader folder it does not know instead of failing.
- **Series S, Series X and PS5 Pro presets rebalanced:** switching console now adjusts the graphics to match (your previous `settings.ini` is backed up; ↺ restores it).
- **Blurry or blocky car liveries and faces up close:** profiles started on Series S, whose texture pool is 3977 MiB instead of 6236. PCs with a 12 GB or larger card now start on Series X, and older profiles on Series S move to Series X once on such cards. 8-10 GB cards keep Series S.
- **Freezes on PCs short of RAM:** the driver shader cache is trimmed once when RAM runs short again, not every 30 s (each trim made the next pipeline compilations reload it).

## v0.5.0 (2026-12-20) — Smoother, lighter on the CPU, cleaner launcher, launcher in 14 languages

Built on v0.4.3, with VODKA v0.8.0/v0.8.1 and larp-more-better v0.7.0 work adapted in. Not every fix below has been confirmed in game yet: if one is still there for you, send a screenshot and a Support Bundle from the launcher.

**Your shaders and pipelines will be rebuilt once:** the shader translator and the shader cache identity changed.

### Fixed — smoothness and streaming
- **Stutters (frame hitches), worst while the world streams in:** deferred command-list translation ("thin") is now off by default. In a warm-cache A/B it removed every `thin_wait` hitch (29.8 to 11.9 hitches per minute) with the same average FPS. `LARP_DEFER_LISTS=1` turns it back on.
- **Distant building lights loading late in a plane or a fast car:** background streaming reads at normal I/O priority and night pipelines are kept in memory. `LARP_DSTORAGE_LOW_IO_PRIO=1` and `LARP_COLD_PSO_EVICT=1` bring the old behaviour back.
- **Road textures loading late when driving fast:** urgent DirectStorage requests go first and redundant streaming work is skipped during bursts.
- **Textures stuck half-loaded:** a streamed texture whose read failed or finished partly is read again and repaired, and in-flight streaming slots are no longer reused before DirectStorage is done with them.
- **FPS drop when aiming with a scope or binoculars:** CPU fence waits no longer settle every frame in flight.
- **Low physical RAM:** the driver shader cache is trimmed again every 30 s while RAM pressure lasts.

### Fixed — visuals
- **Black squares / blotches in the sky and with DLSS below Native:** the ray-tile sort shaders now wait for the whole group before their wave scan (larp-more-better v0.7.0). `LARP_F1_FAST_SCAN=0` restores the v0.4.3 behaviour.
- **Flickering object textures on RTX 50 cards:** constants read at a computed offset are no longer promoted to root constants, which had no bounds check. `LARP_PROMOTED_CBV_BOUNDS=0` turns the guard off.
- **Moving light on trees and grass at night:** distant street lamps are sampled as cube arrays again, and the GI probe spacing no longer stays stuck at the Ultra value after switching to High. A Global Illumination change in F10 now applies at the next start.
- **Reflections, sampler sharpness and the RT fallback:** filtering and sharpness fixes, and lamp and decal shader rules corrected.
- **Ray tracing shaders** no longer read hit data of a ray that hit nothing (VODKA v0.8.0), and terrain texture indices are clamped.
- **GPU barrier ordering:** some merged barriers could drop a wait the game asked for (possible flicker or corruption); they no longer do.
- **Weather stuck on one cycle:** the weather fix (larp-more-better v0.7.0) is now on by default. `LARP_WEATHER_FIX=0` or the launcher toggle turns it off.

### Fixed — stability and frame generation
- **Crash or 30 s hang while working out at the gym:** the dynamic descriptor heap no longer fragments, and DLSS Frame Generation never presents without its depth and motion inputs.
- **XeSS Frame Generation:** starts on NVIDIA and AMD, falls back to FSR FG when Intel's proxy fails, presents without tearing (`LARP_XESS_ALLOW_TEARING=1` restores tearing), and now gets correct XeLL frame markers and frame times, so it paces like DLSS FG.
- **Opening the phone paused DLSS 5** for 300 frames on 16 GB cards.
- **Overlay and mod windows** (Discord, Steam, etc.) are no longer taken for the game window (VODKA v0.8.0).
- **Ultrawide:** the patch is applied before any hook runs, so it no longer races with image loading.
- **GPU crashes** now write one DRED report to the log, so Support Bundles explain them.
- **Map:** keyboard navigation works again.

### Improved — CPU and performance
- **Intel CPUs (and any CPU without SSE4a):** an instruction the game runs every frame (`insertq`) raised thousands of exceptions a second; it is now patched to native code where it first runs (VODKA v0.8.0 / larp-more-better v0.7.0). `LARP_PATCH_INSERTQ=0` turns it off.
- **Thread placement:** spin loops calibrated for Intel 12th gen and later, Intel and Ryzen placement tuned, and on Ryzen with two CCDs (e.g. 9950X3D) frame threads stay on the V-Cache CCD.
- **Reflex** pacing adapts to CPU load (`LARP_REFLEX_CPU_SLEEP=always/never` overrides it).
- **Fewer CPU stalls:** the global table lock is now per block (VODKA v0.8.0), native command lists close on the recording worker, and idle join and audio work is skipped.
- **Audio:** tiled reverb, parallel audio, faster SILK and XMA decoding, faster BC7 (VODKA v0.8.0 / larp-more-better v0.7.0).
- **GPU:** about thirty replacement shaders tuned one by one, translator optimisations, cheaper DLSS input cleaning (one pass instead of two).

### Improved — VRAM
- **8 GB and 12 GB cards and long sessions:** VODKA v0.8.0/v0.8.1 memory changes, smaller ray tracing slabs on cards under 10 GB, idle Ray Reconstruction guides and frame generation copies released, idle texture memory and unused pipelines released (`LARP_VRAM_TRIM=0` turns it off).
- **Launcher:** Auto ultrawide estimates VRAM at the native resolution, and F9 shows fractional VRAM.

### New look
- **Cleaner launcher and overlay:** new panels in the launcher and in game, with a new frame-time graph in F9.
- **F9 and F10 redesigned:** a quieter, minimal F9, pipeline bar and alerts; F10 in the same style, now usable with the mouse, plus an F9 opacity setting.
- **Cleaner type and no outlines:** Unbounded display type for headings, tabs and big numbers; outlines and rims removed everywhere.
- **New launcher background art.**

### Launcher
- **Share settings:** Export saves your graphics settings and launch options to one file, Import loads a friend's. Resolution, HDR calibration, folders and owned content stay on each PC, and your current settings are backed up first (Restore Previous brings the graphics back).
- **PS5 Pro preset** now sits beside Series S / Series X on the Play page, lights up while it is applied, and has a one-click restore.
- **Languages:** a Language option in Appearance with 14 languages plus Auto (system language). In-game F9/F10 stays in English for now.
- **Updates:** the version check survives GitHub rate limits, and downloads are verified.
- **Portable mode** (`tequila-portable.txt` beside the launcher, VODKA portable markers recognised too), safer DLL loading, hardened PS5 Pro preset.
- **Shader cache:** profiles imported from VODKA no longer write Tequila's shaders into VODKA's own cache folder, and the cache identity follows the effective settings (VODKA v0.8.1).

### Controllers
- **DualSense:** speaker peak limiter and live controller lighting.

### Opt-in, off by default
- Raw sun and lamp shadows for Ray Reconstruction (`LARP_RAW_SHADOWS=1`) and the RR guide decode fix (`LARP_RR_GUIDE_DECODE=1`), adapted from NEAT v0.2.0; submit-ahead worker (`LARP_SUBMIT_AHEAD=1`), RenoDX HDR hook (`LARP_RENODX=1`), offline achievements.

### Known issues
- Some tiled cloud / sky rectangles can still appear: the same issue is open upstream in VODKA.
- ASI mods turn off the job-system CPU hooks (as in 0.4.3), so a little more CPU use with mods.

### Credits
Thanks to **Devcloud**, **saintsrfb**, **Dark**, **Wr250r**, **exotxmarzog** & **Aces** for testing the 0.5.0 builds, to **skuza** (VODKA) for fixes adapted from VODKA v0.8.0/v0.8.1, to **larp-more-better** for its v0.7.0 fixes, to **NEAT** (clemthohere) for the Ray Reconstruction raw shadows, to **sov87** for the weather fix, and to every contributor in [ATTRIBUTION.md](ATTRIBUTION.md).

## v0.4.3 (2026-12-19) — T-pose fix, DLSS 5 back, black squares fix

0.4.2 said the NPC A-pose was fixed and it was not fully. This fix was tested in game by players before release.

**Updating from 0.4.2, 0.4.1 or 0.4.0: your shaders and pipelines do NOT need to be rebuilt.**

### Fixed
- **T-pose / A-pose characters:** heap prerecording (`LARP_HEAP_AHEAD`) is now off by default. It recorded descriptor refreshes ahead of the frame, so a skeleton the game wrote afterwards was shown one frame late, in its bind pose. This also fixes the split-second A-pose when putting on a hat or glasses. `LARP_HEAP_AHEAD=1` turns it back on.
- **DLSS 5 (neural rendering) paused itself:** with DLSS Frame Generation and the MFG Unlocker both active, the openNR route paused DLSS 5 on RTX 40 cards, so it never ran. It now keeps running. Set `LARP_NR_DIRECT_LEGACY=0` to get the old pause back if your card misbehaves with that combination.
- **DLSS 5 turned off every other launch:** closing the game normally ended the process without clearing the DLSS 5 session marker, so the next launch thought the game had crashed and disabled DLSS 5 for that run ("Previous NR session was interrupted"). A normal close now clears it.
- **Black squares with DLSS below Native, and in the sky:** DLSS now reads cleaned copies of the colour and motion-vector inputs. Invalid values (NaN / infinity) there were kept in DLSS's history and grew into black blotches. Not confirmed in game yet: if you still see them, send a screenshot and a Support Bundle. `LARP_DLSS_SANITIZE=0` turns the cleaning off.
- **ASI mods stopped working since 0.4.0:** the job-system CPU hooks added in 0.4.0 (from larp-more-better) clash with most ASI mods. When mods are loaded from `mods\`, they are now turned off, so the mods work again; players without mods keep them. Expect a little more CPU use with mods. `LARP_MODS_KEEP_JOB_HOOKS=1` keeps them on.

### Improved
- **Support Bundle:** it now describes the last game session instead of the last 300 lines of the log, which often covered only a menu. It lists the session's key lines (version, GPU, settings and setting changes, how the game ended), every warning and error once with its count, then the last 300 lines without the periodic counters. It is still anonymized.
- **Launcher picks the right engine:** extracting a new release into a new folder and starting its launcher kept running the `tequila.exe` of the old folder. When the engine beside the launcher is from the same release and the saved one is not, the launcher now switches to it.
- **CPU Profile Auto on large Intel P+E CPUs (24+ threads, e.g. Core Ultra 9 275HX, i9-13900K):** Auto now picks 8 Subrender Workers with Async Compute Off, as for AMD X3D. A tester gained 3-4 base FPS with it. Smaller Intel hybrids keep 5 workers with Async Compute On. Custom settings are not touched.

### Credits
- Thanks to **Yol**, **Mj** and **Toxik** for testing the T-pose fix in game before release, and to **Devcloud** for tracking down the ASI mod clash.

## v0.4.2 (2026-12-19) — NPC flicker fix, calmer CPU after an update

**Updating from 0.4.1 or 0.4.0: your shaders and pipelines do NOT need to be rebuilt.** The first start after updating takes a little longer on the loading screen while Tequila re-indexes the pipelines already on disk. That happens once.

### Fixed
- **NPC flicker and see-through A-pose characters:** 0.4.1 stopped building most quad-mask pipeline variants at startup (about 560 instead of about 13,700). Those variants draw the game's dithered fades, such as people spawning in. Without them, a fading-in NPC, still in its bind pose and meant to be almost invisible, was drawn fully opaque for a frame, and DLSS / frame generation smeared it into a ghost. Startup builds them again as in 0.4.0. A fade that is nearly invisible is also no longer drawn whole while its variant is still being made: it draws no pixel, and its animated vertices are still computed.
- **CPU at 100% during the first session after an update:** 0.4.1 lifted the in-play pipeline compile cap whenever the backlog was large, which also happened in the open world. The cap is now lifted only on menus and loading screens, and two workers compile in the open world as in 0.4.0.

## v0.4.1 (2026-12-19) — ragdoll A-pose fix, lighter pipeline loading, two experimental launcher tools

**Updating from 0.4.0: your shaders and pipelines do NOT need to be rebuilt.** Existing caches stay valid and nothing is recompiled. The first start after updating takes a little longer on the loading screen (a few minutes) while Tequila re-indexes the pipelines already on disk. That is expected and happens once; later starts are as fast as before.

### Fixed
- **One-frame A-pose on ragdolls and skinned characters:** the sharded global-table lock (on by default in 0.4.0) could let a table rewrite land while a draw was reading it, so a draw bound an empty entry for one frame and the body snapped to its bind pose. Rewrites are fully serialized again; sharding is opt-in with `LARP_LOCK_SHARD=1`.
- **Heavy CPU/RAM use while pipelines load:** the in-play compile cap is lifted while the backlog is large (2048 or more), startup quad variants are only built when prewarm asks for them or they were drawn before, and the driver cache is trimmed as soon as physical RAM pressure starts.
- **Quad prewarm** now defaults on only from 40 GiB of RAM (existing configs are reviewed once).
- **DualSense speaker** is off unless `LARP_DS_SPEAKER=1`.

### Launcher & overlay
- **DLSS:** the default Super Resolution preset is labelled `Default (M)`.
- **F9 / F10 overlays restyled:** cleaner cards, one accent colour for metrics, a smaller compact F9 view (FPS, GPU, VRAM, 1 % low; a warning line only under memory pressure) with the other stats and the VRAM pool breakdown in the Full view.
- **CPU Profile (experimental):** Auto / AMD X3D / Intel P+E cores / Safe / Custom. A profile sets Subrender Workers and Async Compute at launch (X3D: 8 workers, async off; Intel P+E and Safe: 5 workers, async on). Auto detects hybrid cores and X3D parts and says what it found. Custom, the default, keeps your manual values. Values are still being tuned with tester feedback.
- **Copy Support Bundle (experimental):** a button in the Console tab copies an anonymized report (version and build id, CPU, GPU, VRAM, RAM, OS, launcher settings, `LARP_*` values, last 300 lines of the launcher log) and saves it to `logs\support-bundle.txt`. Your user folder and user name become `<USER>`, personal paths are cut down to file names, and tokens, passwords and webhook URLs are removed.
- `tequila-portable.txt` next to the launcher marks a portable install.

### Credits
- The CPU Profile and Support Bundle ideas come from a friend of the project. Thank you!

## v0.4.0 (2026-12-18) — visuals, smoothness, multi-GPU/8–12 GB VRAM & redesigned launcher

### Launcher & in-game overlay
- **Redesigned desktop launcher (`1280×720` centered 16:9):** unified dark interface with custom artwork backdrop, sliding segmented controls, uppercase display headings, Fluxer + Buy Me a Coffee links, and a skippable 2-second signature intro on startup.
- **New Tequila F9 performance HUD & pipeline progress card:** off-present glassmorphism F9 telemetry overlay and matching top pipeline compilation card.
- **F10 settings menu polish:** fixed 4K FPS drop and 2 Hz synchronous redraws while the menu is open, and paused DLSS Frame Generation while the F10 menu is visible to prevent UI smearing under FG 2×/3×.

### Visual & shadow fixes
- **Removed breakable-glass vanishing artifacts:** retired an unverified breakable-glass replacement shader that caused car windows and taillights to disappear at certain angles.
- **Transparency & reflections under DLSS SR/RR:** combined the title transparency mask into DLSS SR/RR to eliminate perforated glass flicker, and wired live pre-DLSS `mip_bias` sampler rewriting for sharper textures.
- **Artifacts, sky & TAA fixes:** resolved translucent rectangle artifacts on horizon/edges, ported native ray-tile sorting fixes to eliminate black sky squares even without shader replacements, fixed TAA2 full-tile flicker voting, and wired pre-UI hudless output for FSR Frame Generation.
- **Shadow & visual safety defaults:** added built-in clamps against broken `[untested]` toggles (screen-space shadow clipping, VRS 2×2 coarse shading artifacts, flickering tree tessellation, unclamped volumetric raymarch under DLSS, and RT shadow/foliage bounds) and cleaned up the **PS5 Pro preset** (including automatic medium texture streaming under 14 GiB VRAM).

### Performance, smoothness & multi-CPU threading
- **Restored Tequila 0.2 smoothness defaults:** hybrid P/E-core thread scheduling (`HybridAuto`), spin-then-yield lock contention handling, tuned thin command-list workers, and `LARP_SUBMIT_AHEAD` opt-in.
- **Smarter CPU scaling:** automatically expands recording workers to 8 on 16+ logical thread CPUs (with synchronized async-compute safety) while keeping 5 workers on 6-core CPUs, unified DirectStorage/mip pool sizing, and LP-E core exclusion.
- **Lower CPU overhead:** lock-free 64 KiB radix page table for shadow buffer lookups, fast-path skip in `card_before` when no card work is pending, one-shot post-warmup NVIDIA DXCache trim, and measured NVIDIA Wave32 native-f16 shader pairs.
- **Frame pacing & VSync:** fixed double frame-capping under Reflex, unified FSR FG / XeFG frame-cap handling, wired unfocused window FPS limiting, and added whole-refresh VSync support.

### VRAM (8–12 GB) & multi-GPU support
- **8–12 GB VRAM stability:** restored `100%` default draw distance (still configurable), stopped crediting texheap holes as free VRAM below 15 GiB, added bounded single-retry OOM commit give-back, refusal parking, tighter 8–10 GB streaming and bind-pool caps, copy-slab parity, and `< 9.5 GiB` Ray Reconstruction deferral under FG/recovery.
- **AMD & Intel Arc gating:** properly gated NVIDIA-only and Wave32 shader replacements, tune tables, and parallel BLAS/background-work paths by GPU vendor, added native AMD `LARP_ALIAS_TILED=1` opt-in, and added a `LARP_SHADER_REPLACE=0` kill switch.

### Stability & crash protection
- **Stability guards:** added freed child-entity null-vtable crash guard, record-set capacity truncation guard, always-on RT Ultra safety guards, and WDDM paging-stall watchdog lease.
- **Barrier & submission safety:** flushed pending enhanced barriers before indirect clamp and DLSS mask dispatches, kept experimental barrier/heap fast paths opt-in, and reset unsubmitted FSR-FG overlay upload flags cleanly.

### Credits
- Built on upstream **VODKA** (`skuza-oss/vodka`, GPL-3.0-or-later) with selected fixes and guards adapted from **larp-more-better (LMB)** and community contributors. See [ATTRIBUTION.md](ATTRIBUTION.md) for details.

## v0.3.0 (2026-12-16) — smoother frame times, lower memory, DLSS FG cap fix

Full list of changes: `RELEASE_NOTES_FULL.md` (shipped next to this file in the release notes folder).

### Fixed
- **DLSS Frame Generation capped at 60 fps:** the Reflex frame limit (taken from the flip clock) applied to the *output* rate, so FG ×4 showed 60 fps from 15 rendered fps and ×3 from 20. The limit now stands down while DLSS FG is active, a limit given under FG is re-applied when FG turns off, and Reflex marker-based pacing is not used under FG (`crates/larp-gpu/src/reflex.rs`, `crates/larp-gpu/src/streamline.rs`).
- Foliage derivatives, split-lighting mirrors, water init, shadow atlas, Wave32 and several shader fixes; blue artifacts from pool heaps; RTV/DSV drop guard; dispatch size clamp (65535).

### Changed defaults
- **`LARP_KEEP_GRAPHICS_PIPELINES=drawn`** replaces `all` from v0.3.0-pre: pipelines are kept for the whole run once drawn; the others are released after compiling. `all` and `base` still work and keep extras only while RAM (`LARP_KEEP_MIN_FREE_MB`) and VRAM have room.
- Tiled pool heaps no longer keep a minimum reserve (`9948c3a`).
- Submission fast paths on: `SUBMIT_AHEAD`, `HEAP_DIRECT`, `OBJECT_DIRECT`, `TWIN_SCOPED`, `IA_DEDUP`.
- Idle trims: Card heaps after 12 s, two spare Upload heaps, compaction at 65 % with a 256 MiB cap (512 MiB kept above 10 GiB).
- CPU detile is the default; `SUBRENDER_WORKERS=auto`; quad variant waits are bounded (4 ms).

### Performance and memory (five work waves, W1–W5)
- Submission, streaming, memory, pacing and DirectStorage work; see the full notes for each change.
- `prepare-shaders` about 92–114 s instead of about 612 s, with a shader cache keyed on vendor, device and driver.
- DualSense: 16–32 ms less input lag, 250 Hz polling.
- Launcher: DLSS 5 NR, Reflex 2 Frame Warp, mip bias modes, prepare mode, `LARP_DATA_DIR`, About section with credits; the version shows 0.3.0.

### Measured
One machine: RTX 4080 16 GB, i9-12900K, native 4K, hardware RT, 150 % draw distance, no upscaler, no frame generation. Before = engine sync point `2c8612f`, after = `9948c3a`.
- Drive route: stutters 220 → 109; frame-time jitter 17.21 → 14.66 ms; **worst frame 55 → 98.9 ms (worse)**.
- Gunfight route: median 34.4 → 37.1 fps; 1 % lows 23.5 → 26.5; p95 jitter 13.97 → 5.64 ms; stutters 185 → 103; **0.1 % lows 19.5 → 17.6 (worse)**.
- Steady route: median 37.95 → 38.8 fps; VRAM 12,434 → 11,949 MiB; **1 % lows 33.4 → 30.3, 0.1 % lows 24.1 → 20.0, stutters 11 → 23 (worse)**.
- 0 crashes over 4 runs.

### Not measured
8–10 GB cards, ultrawide with DLSS/FG, DLSS 5 NR, Frame Warp, a physical DualSense and the interior flicker fixes were covered by unit tests only. The FG cap fix was checked in game on one machine.

## v0.3.0-pre (pre-0.3.0, 2026-12-15) — 150% draw distance, pipelines kept in RAM, recovered 0.2 fixes

**Pre-release.** Some issues are expected on this build; the next patches are already in progress. Details: `docs/TEQUILA_v0.3.0_REPORT.md`.
Many fixes first shipped in Tequila 0.2 have since been adopted by VODKA upstream; this version brings them back in through the upstream engine work, alongside Tequila's own changes.
No A/B comparison against Tequila 0.2.0 has been run on this exact build yet.

### New Tequila defaults
All of these were opt-in switches before; they are now on unless you turn them off.
- **Draw distance 150%** (`draw_scale`): the launcher and the engine default to 150%; `100%` is the title's own distance.
- **Compiled pipelines kept in RAM** (`LARP_KEEP_GRAPHICS_PIPELINES=all`), behind a free-RAM guard: retention pauses below **4 GiB** free (`LARP_KEEP_MIN_FREE_MB`, minimum 2048). `LARP_KEEP_GRAPHICS_PIPELINES=0` turns it off (recommended on 16 GB).
- **Quad shader variants waited for** instead of drawing the fallback (`LARP_QUAD_VARIANT_WAIT=0` restores the fallback).
- **Texture address cache** (`LARP_TEXTURE_AT_CACHE=0` turns it off).
- **Indirect headroom 1** (`LARP_INDIRECT_HEADROOM`, `0..=3`): twice the engine's indirect budget per list.
- **Thin-list quantum 1** (`LARP_THIN_QUANTUM`, `1..=64`) (`a6e2c8c`).
- No longer read by the engine (remove them from your scripts): `LARP_KEEP_WORLD_LOAD`, `LARP_KEEP_DRAWN_PIPELINES`, `LARP_PIPELINE_WAIT_MS`, `LARP_RR_KEEP_SR`.

### New in Tequila
- **Rain fix:** card-side padded SRV/CBV copies are synchronized with enhanced barriers (`e0555b4`, `688db7c`).
- **Mods manager:** `tequila-mods` CLI and a **Mods** tab in the launcher (`docs/mods.md`).
- **Mip streaming policy** (`7066fae`..`3bc5e11`).
- **Frame Warp** (experimental, adapted from tomk134's patch, `7006092`): **off by default**, `frame_warp = on` enables it, warp capped at 1.9°. It needs NVIDIA's `nvngx_latewarp.dll`, which Tequila does **not** ship (`docs/frame-warp.md`).
- `LARP_HEAP_DIRECT` is opt-in (off) (`66b6286`).
- Launcher: experimental engine options (`279de66`), sunset overlay palette (`f389f15`).
- Pipeline manifest: runtime-only variables no longer invalidate the cache (`d325618`).
- Diagnostics (opt-in): `LARP_CULL_TRACE`, `LARP_QUAD_PREWARM`.

### From upstream VODKA (including fixes that started in Tequila 0.2)
- Promoted resource bindings, ray tracing lifetime fixes, VRAM and memory work and the compute-list barrier fix (`4087c3d`).
  - Promoted tables (`LARP_PROMOTE_TABLE_SRVS`, `LARP_PROMOTE_SAMPLERS`, `LARP_PROMOTE_TABLE_UAVS`) are **on by default again, as upstream** (`0` turns each off). Tequila had turned them off (`c0f7983`); on our test machine that cost frame rate and 1% lows.
- `d351f25`:
  - the RTX 40 dark 16×16 tile fix (sun shaders on unpromoted bindings);
  - promoted-binding cache fixes;
  - on-demand translator priority;
  - faster BCPack and detile streaming;
  - audio and `shader-replace/` hardening.
  - Its per-core worker default caps Tequila's `auto` (8 on 16+ threads, 6 on 6-core CPUs).

### Kept from Tequila
- Frame pacing and workers.
- Sun tiles on by default and VODKA #1850 hair shadows.
- RT parallel builds and batch copies.
- DirectStorage prefetch, mip heap index, automatic mip cache.
- G-buffer preload and frame timing.
- The launcher, now with promoted-shader sidecars in `shader-replace/`.

### From the Tequila 0.2.0 waves branch (nerofrizzy, GPL-3.0, authors kept)
- **On:**
  - `LARP_LIST_TYPE_GUARD` (async compute 0x887A0001);
  - `LARP_POOL_PACK` / `LARP_UHD_PACK` (multi-order alias packing, R11G11B10 kept apart);
  - `LARP_OBJECT_DEDUP`;
  - `LARP_COMPACT_TABLES`;
  - `LARP_LEGACY_MUL_FAST`.
- **Off:** `LARP_FENCE_PATHS`, `LARP_PASS_METADATA`.

## v0.3.0 release candidate (2026-12-14, not published) — Whiskey selections, better 1% lows

Everything below is included in the v0.3.0-pre above, except where later upstream work replaced it.

Full engineering record, measurements and what was left out: `docs/TEQUILA_v0.3.0_REPORT.md`.

### Upstream
- **Upstream VODKA** engine changes merged into Tequila (`43b8031`), keeping Tequila's own fixes.
- More **upstream VODKA** engine changes merged (`e8b9775`): particle visibility, shader preparation, stability, Radeon fixes and the replay tools. Tequila's frame pacing, RT batch copies and indexed mip heap lookup are kept. Upstream's adoption of the Whiskey sun-tile fix replaces ours, **kept on by default** (upstream ships it opt-in).
- **VODKA PR #1850** (unmerged upstream): the shadow-mask sampling body stays wave-local on Wave32 for the three hair/shadow-mask passes (`6cd1ff5`, `LARP_LOCAL_WAVE_BODY=0` to disable).

### Selected from Whiskey (credits and original commit IDs kept)
- **16×16 squares in sunlight fixed:** sun tile pack overflow (Whiskey f0df676, `6acd1c6`, `LARP_SUN_TILE_PACK=0` to disable).
- **`LARP_SUBRENDER_WORKERS=auto`** now works end to end (launcher `8248f61`, engine `0c1b084`): 5 workers while the title's async compute runs, all 8 when it is off.
- **Updater journal** (Whiskey cbdcd0f, `d0347ef`): an interrupted update is rolled back on the next start.
- **Worker count:** profiles carried over from 0.2.0 (which saved 8 workers by default) move to Auto once when async compute is on, because 8 workers silently turned the game's async compute off (`cc06618`). Every launch with that combination is now flagged in the log.
- **Device-loss reports** (Whiskey f676dde, `80eeecd`): the launcher keeps the DXGI removal code and no longer guesses "out of VRAM" on 0xC0000409.
- **`LARP_PRELOAD_GBUFFER`** (Whiskey Cove, `009b5d4`), **opt-in**: preloads pipelines measured stalling first draws on camera cuts. On a fresh-cache traversal Tequila had no in-world first-draw stall to remove, so it stays off.
- Not taken: the Whiskey 0.1.1 translator/ABI block (63 default-on switches) — no significant gain on our machine and a worse tail.

### Correctness audit (BuildWatch)
- **Async compute barriers:** barriers on the game's async compute queue used the wrong layout numbers (inherited from upstream): resources could be handed over in the wrong state, or with access the layout forbids. Fixed against the SDK values, with a test (`bc0a224`).
- Release builds report incomplete frames: dropped draws (including two paths that were not counted), RT instances without a structure, waits a present passed unmet (`fdd591d`). All zero in the benchmark runs.
- The Frame Generation readout no longer estimates generated frames after a re-arm; only frames actually presented count.

### Settings
- **Hair:** the white translucent shell on hair comes from RT sun shadows at `medium` and above. Recommended `rt_directional_shadows=low` (with `rt_local_shadows=low`, `local_shadow_quality=high`).

### Measured on the release candidate (not re-measured on this pre-release) (RTX 4080 SUPER, i5-14600KF, 3440×1440, DLSS Q + RR + FG, RT sun `medium`, aligned ABBA, 2 runs each)
| Build | Mean FPS | p99 | 1% low |
|---|---:|---:|---:|
| VODKA (upstream) | 33.3 | 42.5 ms | 24.1 |
| **Tequila 0.3.0** | **33.6** | **35.3 ms** | **28.4** |
| Whiskey-based reference | 34.4 | 42.5 ms | 23.6 |

Means are within run-to-run spread; the gain is in the tail (smoother frame pacing).

### Tools
- `LARP_FRAME_TIMES=<file>` writes every present interval (`827511d`).

### Known issues
- Title assertion `0x80000003` at `+0x31f50` during startup and a DLSS-G crash at exit: also present on upstream VODKA.
- `rt_local_shadows` above `low` still shows 8×8 blocks around local lights (investigation paused).

---

## v0.2.0 (2026-12-12) — Maxed-Out Visuals, Grain-Free RT & Zero-Stutter Engine Overhaul

### Upstream Sync & Core Foundation
- Synced with the latest **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** & `larp` engine improvements (which also integrated 15 of Tequila `v0.1.0`'s original patches upstream):
  - **GPU BC detiling**, **direct VRAM writes**, **warm manifest** fast restarts, and **DXIL shedding** (`v0.6.0`).
  - **Zoom / ADS stutter elimination** (`dstorage/inflate_cache.rs`, separated `MIP_VERSIONS` / `mips_changed` in `descriptor/stage.rs`, async residency `residency.rs`, `ownedslab::shadow_buffer`, `d3d12ma`, upload arena & heap growth tuning) (`v0.6.1`–`v0.6.2`).
  - **Usable startup menu during pipeline compilation** (`#756`/`#781`) and **16 px DLSS render-target alignment fix** eliminating reflection striping (`#807`) (`v0.6.3`).
  - Retired broken volumetric shader `6697dff15287e544.compute.dxil`, faster `prepare-shaders` (`#690`), live KBM binding reload, and `dstorage`/`texevents` hardening.

### Exclusive Tequila `v0.2.0` Visual Fidelity & Ray Tracing Fixes (Maxed-Out Visuals)
- **Eliminated 8 px grainy local RT shadow columns (`larp#3958`):** Fixed DXC `-O3` ballot sinking in all 4 local-shadow compute replacement shaders (`002e93a6cc2aa355`, `0e64f14fae060d04`, `96ccb14ef981fd85`, `dbdbf36298727135.compute.hlsl`), freshly compiled via DXC into `shader-replace/`.
- **Eliminated 16x16 NVIDIA Wave32 RT shadow blocks (`vodka#468`):** Added `WaveWide` compiler pass in `larp-shader` (`by_hash/whole.rs`, `idle_lds_reads.rs`) for `2620618869072a85` and `eb9a057a81d18c42`.
- **Vectorized RT shadow ray traversal (`larp#3765`):** Vectorized `Load2/Load3/Load4`, hoisted `records`/`palette` shifts, and added `RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES` in `shaders/replace/trace_shadow_rays.hlsli`.
- **Fixed double `mip_bias` & startup texture sharpness (`vodka#672`):** Removed duplicate `mip_bias` application in `sampler.rs`, added `stable` mode, and wired `mip_bias.rs` to read `dlss::render_ratio()` from the very first sampler at boot.

### Exclusive Tequila `v0.2.0` Stutter Elimination, CPU & Memory Optimizations
- **Zero-Hitch Cutscene & Fade Transitions (`rr.rs`, `dlss.rs`):**
  - Restored configurable **`LARP_RR_FRESH_FRAMES`** with a safe default of **`30`** (`1..=600`) so black-screen fades do not force spurious `RR -> SR -> RR` switches.
  - Fixed `prewarm_sr()` in `dlss.rs` to prewarm the DLSS SR feature on the **first** Ray Reconstruction feature creation (instead of only `dispatch == 1`), removing first-fallback transition hitches.
- **CPU Submission & RT Scheduling (`vodka#669`, `vodka#693`, `vodka#641`, `vodka#678`, `vodka#695`):**
  - Zero-copy `O(N log N)` overlap tracking in `heapfeed.rs` and `outside_ranges` in `shadow.rs`.
  - Consolidated `Host::list_wait` to wait only on the highest compute fence; early relay stop + submission buffer reuse (`host.rs`).
  - Enabled **`LARP_THIN_LARGEST_FIRST=1`** (largest-first command-list scheduling) and **`LARP_RT_BATCH_COPIES=1`** (small RT mesh copy batching) by default (opt-out with `=0`), plus lazy RT compaction on compatible refits.
  - Target skipping & resolved G-buffer probe retirement (`dlss.rs`, `draw.rs`, `rr/gbuffer.rs`).
- **Pipeline Workers, Replay & Memory Safety (`vodka#698`, `vodka#670`, `vodka#672`):**
  - Added `StoredShader` (`pipeline.rs`, `pipeline/created.rs`) for faster shared-shader replay.
  - Split worker condvars into `Work::Any / Requested / Parked` with atomic `set_worker_phase` (`pipeline/make.rs`).
  - Added **`LARP_KEEP_MIN_FREE_MB=2560`** with `+512 MiB` hysteresis so brief startup memory dips do not permanently disable RAM PSO retention (`94,442` PSOs kept, `0` in-game stalls).
  - Enabled **`LARP_MIP_HEAP_INDEX=1`** and **`LARP_DSTORAGE_PREFETCH=1`** (`dstorage/prefetch.rs`) by default (opt-out with `=0`), and tuned `inflate_cache.rs` default budget to **256 MiB** on 24–47 GB RAM systems (overridable via `LARP_INFLATE_CACHE_MB`).
  - Absolute frame deadlines in `frame.rs` (`LARP_SMOOTH_FRAME_PACING` & `LARP_RT_PARALLEL` kept strictly opt-in OFF).
- **Build & Verification:** Compiled in **Fat LTO `x86-64-v3` (AVX2, `codegen-units=1`)**; **`738 / 738` unit tests passing, 0 warnings**.

### Custom launcher (`tequila-launcher.exe v0.2.0`)
- Preserved the custom Bento glassmorphism UI, 3D chrome logo, isolated `app.tequila.launcher` profile, and 1-click GitHub auto-updater (`recompdev/tequila`).
- Added **`VRAM Mip Cache` (`keptMipsMb` / `LARP_KEPT_MIPS_MB`)** field in Settings and synced `settings.rs` with `v0.6.3`'s `ini_only()` schema handling (`frame_warp`).

---

## v0.1.0 (2026-12-11) — Initial Community Optimization Release (based on VODKA `v0.5.4`)

### Performance & Frametime Regularity
- **Hybrid CPU `<=12T` awareness (`effective_frame_threads()`):** Fixed MMCSS priority inversion, title priority cap (`+1`), `sendprep` splitting (`parts=2, min_weight=512`), and `shadow` worker scaling on Intel hybrid CPUs.
- **Automatic E-Core Offload (`LARP_BG_ECORES=1`):** Moved `dstorage` decompression workers and in-world pipeline compile workers onto E-cores.
- **Translator Priority & Anti-EcoQoS (`list/thin.rs`):** Boosted `larp-list-*` threads to `THREAD_PRIORITY_ABOVE_NORMAL` and cleared Windows 11 EcoQoS throttling.
- **Bounded `heapfeed::writers_done()` Spin-Yield:** Eliminated multi-hundred-millisecond priority-inversion freezes under Windows scheduling.
- **Cutscene Ray Reconstruction & Pipeline Retention Controls:** Added `LARP_RR_KEEP_SR=1`, `LARP_RR_FRESH_FRAMES=30`, `LARP_KEEP_GRAPHICS_PIPELINES=base`, `LARP_PIPELINE_BANNER=startup`, `LARP_IN_WORLD_PIPELINE_WORKERS`, and `LARP_HITCH_MS`.
- **Cherry-Picked Visual & FG Fixes from `v0.5.5`:** Red/orange smoke fix (`#222`), RR moire fix (`#242`), and two-frame DLSS-G re-arm (`#227`).
