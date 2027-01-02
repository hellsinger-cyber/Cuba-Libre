# HF6 measurements and known limits

[Overview](../../README.md) · [Release notes](../../RELEASE-NOTES.md) · [Install and save transfer](../../INSTALL.md)

Reference PC on 2 January 2027 · GeForce RTX 3050 desktop 8 GB · Core i5-10400F · 32 GB RAM · Windows 11. All three sessions used the Series S profile, hardware RT, DLSS Quality and XeSS 2×. The table covers the selected world intervals, including interruptions to frame generation. These are separate play sessions with different scenes and durations. They do not establish an FPS improvement over a previous build or a controlled resolution comparison.

## Real frames and generated frames

| Session | Measured time | Real frames | Real FPS | Added FPS | 1% low | p99 frame time |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1440p A | 333.17 s | 5,260 | 15.79 | 15.75 | 10.53 | 81.68 ms |
| 1440p B | 331.50 s | 5,974 | 18.02 | 17.75 | 4.76 | 145.19 ms |
| First Light · 1080p gameplay | 1,073.57 s | 24,909 | 23.20 | 23.11 | 14.09 | 61.41 ms |

| Session | Frames >66.67 ms | Frames >100 ms | Longest dip below 15 FPS | Peak WDDM demotion | Pipeline wait | Heap sync |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1440p A | 1,534 | 6 | 15.55 s | 0 MiB | 25.23 ms | 65.65 ms |
| 1440p B | 838 | 164 | 16.43 s | 576 MiB | 4,914.71 ms | 2,145.27 ms |
| First Light · 1080p | 148 | 8 | 3.10 s | 224 MiB | 224.81 ms | 117.44 ms |

The second 1440p run had the higher average and the worst pacing. Of 164 real frames over 100 ms, 130 fell in windows with reported memory displacement. Cumulative waits can overlap with other work. This association cannot establish what caused any individual hitch.

## First Light recording

The 18:24 edit includes opening cinematics and gameplay. The game used DLSS Quality model K, 1280×720 internal to 1920×1080 output, hardware ray tracing, XeSS frame generation at 2×, an 8 GiB Fast-Stream setting and VIPT off. OBS captured a 1440p canvas. The edited video is 1080p60. Its frame rate describes the export. During the measured intervals the engine reported 23.20 real plus 23.11 generated FPS, or 46.31 combined. No separate measurement isolates OBS overhead.

- Windows averaging at least 17 real FPS covered 98.74% of selected time. Windows below 15 FPS accounted for 6.22 seconds. The 1% low missed the 15 FPS target. The worst individual frame took 145.80 ms.
- The six reflection readers came from the pipeline cache in 177 ms in total. Gameplay still involved other pipeline waits. The first 1440p launch had to prepare the six readers.
- Memory displacement appeared around 11:12–11:32. All eight frames over 100 ms occurred outside the windows with reported displacement. A late slowdown around 17:53–18:03 occurred without a measured pipeline wait or demotion.
- The session recorded warnings about constants read past the declared range and a fallback to the original water presentation. Its cumulative counter recorded 68 skipped commands associated with unavailable pipelines, including one before recording began. A skipped command is not an entire lost frame. The visual impact remains unverified.

## Method

The analysis reads only completed sessions. It checks consecutive increases in the real frame counter, excludes map windows and windows with low draw activity for at least half the frames, and matches exact frame durations to interval totals and maxima. This selection can include cinematics. It excludes about 30.43 seconds of the 18:24 clip. Matching start and end settings cannot rule out every temporary in-game change.

Real FPS is the number of real frames divided by the summed duration. Added FPS uses the increase in the generated-frame counter over that same time. The 1% low is the reciprocal of the mean duration of the slowest 1% of real frames, rounding the count up. A dip is a consecutive sequence of complete measurement windows below the threshold. Peak demotion uses recent WDDM samples. It differs from total GPU memory use.

## Checks before play

- 58 selected test groups passed, covering 753 test executions including repeats. Another 91 selected launcher tests and 5 input tests passed.
- The GPU accepted all six reflection programs. The largest direction difference over 813 test triangles was 3.67 × 10⁻⁷ against a tolerance of 2 × 10⁻⁶. An incompatible shader selection disabled the compact path.
- All 748 previous shader files matched the clean HF5 reference. Eighteen sampled cached pipeline states were accepted. The checks do not cover every driver, shader or pipeline.
- The XeSS checks covered 1080p and 1440p at Native and Quality. A successful device test cannot establish gameplay stability.

## How to reproduce a useful comparison

Use the same save, route, time, weather and camera. Keep the hardware RT setting, upscaler, frame generator, Fast-Stream and recording state fixed. Separate a cold first start from subsequent warm runs. Repeat a map visit, an interior exit, busy traffic and a sustained pursuit. Report individual long frames alongside the 1% low and real FPS. Check water, fine hair, reflections, vehicle shadows and distant detail in motion.

For isolated diagnostic runs, set only one switch to 0 at a time, then restart. Remove it to restore the normal behavior.

| Variable | Feature disabled |
| --- | --- |
| `CUBA_HF6_RT` | Compact reflection side data |
| `LARP_PC_DYNAMIC_HAIR` | On-demand hair backing |
| `CUBA_HF6_UI` | Extra menu retirement checks |
| `CUBA_HF6_MIPS` | Bounded allowance for retiring mip allocations |
| `CUBA_HF6_REFIT` | Extra checks for reusable texture slots |
| `CUBA_HF6_XESS` | Timing recovery after long interruptions |
