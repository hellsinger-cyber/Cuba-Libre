# Cuba Libre local test build

## v1.8.0 1440p Stability

Built from v1.6.0. The v1.7.0 cache probe is excluded. No driver cache migration or manual cache cleaning is required.

- The DXR geometry pass can reuse a second matching result within a batch. It verifies all source addresses, constants, counts and work dimensions before reuse. No geometry is omitted.
- Keep the 1.6.0 Daylight and Rain Fidelity shaders. A larger shared tile produced identical test pixels but cost more GPU time on the RTX 3050.
- Adaptive texture placement reuses the existing small-card pressure signal at 85% of the current budget. The allocator checks up to sixteen additional gaps across eight nearby heaps. Existing eviction thresholds, mip selection and copy fences remain in force.
- Four cached graphics states observed in the v1.7.0 drive receive priority after the existing 92. A masked and unmasked draw are checked independently against the cache. The warmup limit stays at 6,144.
- Keep hardware RT, DLSS Ultra Quality, Native / DLAA, rain, water, shadows and frame generation settings. In-game performance awaits a comparable drive.

## Repeatable checks

Use the same route, camera and weather after warmup. Compare rendered FPS, 1% lows, GPU graphics time, frames over 100 ms and VRAM headroom. Check the pipeline wait counter independently. Generated FPS includes interpolated images.
