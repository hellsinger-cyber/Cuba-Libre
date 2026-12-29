# Cuba Libre local test build

## v1.9.0 Automotive Fidelity

Based on v1.8.0. **Car paint reflections** in Quick Settings changes the order in which eligible dry vehicle pixels request a ray over eight rendered frames. The aim is to reduce visible clusters and flicker in reflected light. The renderer keeps the original acceptance probability, roughness, normals, coat selection and material colour. It adds no render pass, texture or history buffer.

The change applies to the matching NVIDIA Native material program. Wet layers, submerged surfaces, other material classes and the alternative Max RT programs keep their previous paths. Switch the option off and restart the game to restore v1.8.0 sampling without changing hardware RT, DLSS or frame generation. A different installation path may still require driver preparation.

A synthetic D3D12 test checked the material program on an RTX 3050. Visible quality and real frame rate still need an in-game comparison. Slow pans in opposite directions are especially useful because regular camera movement can interact with the sample pattern.
