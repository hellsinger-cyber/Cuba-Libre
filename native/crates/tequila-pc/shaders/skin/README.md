# Cuba Libre 2.0 skin profile

The NVIDIA Native path can apply a small adjustment to the indirect light transmitted by skin. The change is in the existing translucency gather, before lighting, exposure and temporal reconstruction. It has no dependence on the output resolution or the frame generator.

## Selection

The original 940c2635dc1312f4 compute pass selects a dedicated profile lookup only for G-buffer material 19. That lookup also requires a valid positive profile. Only this branch has changed. See lines 371 and 616–631 of [the original shader](../../../../../shaders/replace/940c2635dc1312f4.compute.hlsl) and the [guide decoding](../guides.hlsl) for the material convention. Materials 21 and 22 use eye-specific paths in the material shader, so they are excluded.

The same lookup can apply to playable characters and NPCs using that material. The renderer does not identify individual people. Ordinary fabrics, hair, eyes, car paint, vegetation and the global color correction are outside this change. Visibility depends on material usage and the amount and color of light coming through the surface.

The shader changes the separation of the three transmission coefficients around their own linear luminance by at most 6.25%. It preserves neutral values, uses a common gain for all channels, and fades to zero as any coefficient approaches black or full scale. The displayed pixel can still change in brightness after multiplication by the incoming light. Check red or strongly backlit faces as well as shaded faces in a repeatable scene.

## Reproduction and fallback

With the matching Windows SDK DXC on PATH or in DXC, run `node scripts/build-skin.cjs --check` from the source root. This checks both the compiled output and a numerical reference model for 35,937 RGB triples. The model tests coefficient bounds, neutral and boundary values, and luminance before multiplying by light. It is not a GPU benchmark.

The build tested with SDK 10.0.26100.0 retained the 8×4×1 group layout. DXC disassembly showed the same count of texture and buffer call sites, and the same number of conditional branches. It adds arithmetic inside the existing profile path. Measure actual impact in game.

Only the original form 0 with matching bytecode and binding hashes is eligible. A different replacement or unrecognized pack retains its original path. Set `CUBA_V20_SKIN=0` before starting the launcher to compare the original. The dry paint choice remains independent. The v1.9 pipeline inventory remains eligible for validation, with the changed shader receiving a separate pipeline cache key.
