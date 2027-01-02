# HF4 validation · Texture memory and D3D12 bindings

**Status** · Component tests complete. Matched HF4 gameplay measurements are pending.

In one HF4 session, the game loaded with the 8 GiB Fast-Stream cache enabled and the read-failure counter stayed at zero. HF4 retains the HF2 fix that keeps cache files open until GPU reads finish. That session alone cannot establish a crash rate or a performance gain.

The reference desktop has an RTX 3050 8 GB, Intel Core i5-10400F and 32 GB RAM. The display is a 1440p G-SYNC monitor running under Windows 11. The reference profile uses Series S, DLSS Quality (1712×960 to 2560×1440), XeSS frame generation 2×, hardware RT, Smooth lighting, Adaptive water, Adaptive texture memory, sharpening 0.3, Fast-Stream 8 GiB and VIPT Off. New installations start with Fast-Stream and VIPT Off.

## What prompted this change

During one **HF3** drive, requested local memory climbed by 623 MiB in 3.03 seconds. The renderer made 23 synchronous texture heap requests totaling 516 MiB. The calls took 471 ms in aggregate across that interval. No single pause of that length was measured. The local heap total grew by 476 MiB. At the end of the interval, free gaps totaled 101 MiB but the largest was 3.81 MiB. The pipeline wait counter was flat.

| HF3 sample | Duration | Real FPS | 1% low | p99 frame time | Frames over 100 ms | Draws per frame |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Before the surge | 32.01 s | 17.40 | 13.56 | 72.4 ms | 0 / 557 | 3,773 |
| Heavy traffic and effects | 155.52 s | 10.28 | 6.64 | 141.6 ms | 925 / 1,598 | 6,260 |
| Recovery | 28.72 s | 18.94 | 11.26 | 80.2 ms | 1 / 544 | 2,459 |

These are separate windows from one earlier session. The logs do not mark the exact start or end of the chase. Counts and durations were checked against individual frame times. Real FPS excludes generated frames. The 1% low is the reciprocal of the mean duration of the slowest 1% of real frames, rounding the frame count up.

Windows reported a peak of 448 MiB displaced from local memory in both the heavy and recovery windows. The draw count also changed significantly. VRAM pressure alone cannot explain the entire slowdown.

## What HF4 demonstrated outside gameplay

| Check | Result | Limit |
| --- | --- | --- |
| Synthetic D3D12 allocation sequence | A small upload followed by a large upload required two 32 MiB blocks with the new search and three without it. | The difference applies to this sequence only. Total VRAM savings depend on actual requests. |
| D3D12 command recording | Skipped one repeated depth binding and one repeated color binding with six targets. Both clears and the required transition remained. | The test checks command behavior. Pixel quality still needs a visual comparison. |
| Memory controller | 25 standalone cases passed. A separate simulation interpolated seven one-second HF3 samples. The placement signal arrived 720–920 ms earlier for gradual growth. Isolated jumps gave no lead. | The true sequence between logged samples is unknown. The signal is permission to search for a gap. It does not measure saved frame time. |
| Shader and pipeline compatibility | All 748 checked shader files matched HF3. The NVIDIA shader recipe matched. The driver accepted 187 distinct archived states, including the ten prioritized in HF3. | One of the ten still took about 974 ms to create in isolation. Keep startup preparation enabled. |
| Fast-Stream | Integrity checks passed for 229,029 existing entries. DirectStorage read 96 test files in two batches. | A clean profile starts empty. No hit rate or loading improvement is implied. |
| First launch | Five runtime terms tests covered command access, receipts, version changes and file validation. Eight additional interface checks used the compiled UI in Edge with a simulated launcher connection, including acceptance, decline, close and failure paths. | The interface checks used a simulated response. No individual accepted the terms during testing. |
| Regression suite | 91 selected launcher tests passed. 51 Native and GPU groups passed, including 661 successful test executions across the selected configurations and repeats. | This suite includes 1080p, 1440p and Native cases. It does not establish a gameplay FPS target. |

## How to compare builds

1. Preserve the older installation and back up both profiles. Match the save, driver, location, time, weather and camera. Keep the same render settings, RT, Fast-Stream and frame generation in each run.
2. Finish preparation. Repeat the same busy drive on both builds. Keep first visits separate from warm repeats. Record the route before the chase, the heavy section and the following minute.
3. Compare real FPS, 1% lows, p99 frame times, frames over 100 ms per minute, GPU time, draw count, memory displacement and the time to recover. Report generated frames separately.
4. Look closely at moving shadows, texture sharpness, vehicle paint and missing geometry. Include any regressions. Redact personal paths and account details before sharing an excerpt.

For isolated controls and the names of the new counters, see [HF4 diagnostics](../../BUILD.md#hf4-diagnostics).
