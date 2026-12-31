# Cuba Libre v3.7.0 · Stability

Windows x64 · Native D3D12 · Test build

> [!IMPORTANT]
> **Optimized specifically for my desktop**
>
> I tuned Cuba Libre on an **NVIDIA GeForce RTX 3050 desktop (8 GB VRAM), Intel Core i5-10400F (6 cores / 12 threads), 32 GB RAM and Windows 11**. My reference profile uses 1080p DLSS Quality+, XeSS 2× and hardware ray tracing.
>
> These specifications describe my development PC. I cannot guarantee the same frame rate, stability or image quality on another PC. Laptop power limits, GPU drivers and available memory can change the results.

## What changed

- Earlier preparation for one previously delayed mission pipeline when the exact entry is cached.
- Fewer redundant D3D12 stencil updates when only unused register bits change.
- Separate 1080p Quality+ GPU timings for direct, indirect and mixed draw runs, plus a log of effective shadow levels.

Shader programs, pipeline keys and the warm-up budget are unchanged. Existing hardware RT, Smooth and High lighting, water, rain, paint and Native DLAA options remain available.

## Install

Extract **Cuba-Libre-v3.7.0-Windows-x64.zip** to a new folder. Open **Cuba Libre.exe**, choose your own compatible game folder and check **PC Setup**. Keep the two D3D12 folders as supplied. Install optional DLSS components in **Runtimes** before selecting DLSS. Keep your previous profile and back it up before importing saves.

For the desktop test, select Series S, 1920×1080, DLSS Quality+, XeSS 2×, hardware RT, Smooth lighting and sharpening 0.3. Quality+ renders at 1360×768. First launch can validate or prepare local files for your hardware.

## Validation and limits

The reference RTX 3050 accepted all four recent pipeline entries and a separate sample of 153 cached states. Standalone XeSS presentation tests passed. Actual mission frame times, sustained FPS, visual quality and recovery after heavy action still need gameplay validation.

**Cuba-Libre-v3.7.0-source.zip** contains the matching project source. Use **SHA256SUMS.txt** to check both archives. No game files, personal profile, saves, settings or driver cache are supplied.
