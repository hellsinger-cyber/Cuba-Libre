# HF3 · What the tests show

[Overview](../../README.md) · [Installation](../../INSTALL.md) · [Diagnostics](../../BUILD.md#hf3-runtime-checks)

## Where the stalls came from

During one HF2 drive, two frames took **1,009 ms and 1,225 ms**. Their longest individual graphics pipeline waits were 932 ms and 1,175 ms. The driver already had cached data for those pipelines. It still had to create the live D3D12 objects. HF3 tries to move that work to startup.

HF2 also ended preparation after submitting 64 of 768 optional candidates. The queue briefly ran dry between batches and 704 candidates went unsubmitted. HF3 accounts for eligible work still waiting to be offered. It retains the normal 6,144-entry limit, up to 768 extra candidates in batches of at most 32, and the time and memory checks. **Play Now** can interrupt preparation.

## What was measured outside the game

The reference PC has an RTX 3050 desktop 8 GB, Intel Core i5-10400F, 32 GB RAM and Windows 11. The reference profile uses Series S, 2560×1440 output, DLSS Quality at 1712×960 input, hardware RT and XeSS 2×. The separate texture test used an existing 8 GiB Fast-Stream store. A new profile starts with Fast-Stream and VIPT off.

The driver accepted **187 distinct sampled pipeline states**, including the ten priority variants. The experiments used three in-memory lists with the same cache on disk. Each list placed the ten at positions 178–187, preserved the 177 earlier priorities and yielded 6,912 distinct candidates including the optional reserve.

| Selection experiment | From history | Recovered from catalog | Duplicates |
| --- | ---: | ---: | ---: |
| Before the HF2 drive | 6 | 4 | 0 |
| After the drive | 10 | 0 | 0 |
| Ten targets filtered out in memory | 0 | 10 | 0 |

In the first list the six known variants ranked between 6,251 and 6,435. In the second list all ten already fit within the ordinary cutoff. This matters when comparing repeat drives. History alone can improve the second run. Different GPUs, drivers, settings and routes may yield fewer matches or none. New or incompatible pipelines can still cause stalls.

Two isolated object creation calls took about 1.18 s and 1.01 s. Startup can create objects in parallel. These timings cannot be added up to predict loading time or time saved in gameplay.

## Other checks

- 86 selected launcher tests passed. The Native and GPU suite covered 47 groups and 558 successful test executions including repeats.
- The HF2 and HF3 shader recipes matched. Existing compatible entries remained readable. There is no need to purge caches.
- All 216,877 checked entries in the existing Fast-Stream store passed the integrity check. This says nothing about the hit rate on a new installation.

## How to compare builds

Match the save, location, weather, camera and route. Keep the driver, lighting, RT, Fast-Stream, VIPT, upscaler and frame generation fixed. Run the same route at least twice per build, separating startup, map use and the first pass from repeat drives. Keep a note of time to play, missing materials or effects, and changes to shadows or reflections.

Compare real FPS, 1% lows, p95 and p99 frame times, frames over 100 ms per minute, individual pipeline waits and memory pressure. Report generated frames separately. A controlled gameplay result for HF3 remains open. The technical tests establish compatibility and ordering only.
