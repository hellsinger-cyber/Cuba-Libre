# Cuba Libre v1.6.0 · 1440p Performance

Local test build based on v1.5.0. This build targets GPU time in the Fidelity water filter, texture allocation peaks and long waits for a small group of cached graphics pipelines. The comparison uses the [v1.5.0 reference drives](README.md#1440p-field-notes). The effect on gameplay remains to be measured.

## Compare the two installations

1. Keep each installation in its own folder. The prepared local profile is already populated. Use **Play** and wait for any automatic warmup to finish.
2. Select Series S, hardware RT, 2560×1440, DLSS Ultra Quality, Smooth lighting, Fidelity water and Adaptive texture memory. Keep the daylight, shadow and light controls identical throughout both drives.
3. Drive the same route from the same save with XeSS 2× and then, if available, DLSS 3×. Restart between runs. Keep weather, traffic and camera movement as similar as possible. Include a shoreline and a busy junction. Compare rendered FPS, 1% lows, frame times and VRAM. Check for texture pop-in, reflection trails and hitching.
4. Save the logs from each completed drive. Generated frame estimates and rendered FPS are separate measures. The experimental 3× setup on the development RTX 3050 relies on a local third-party extension. Occasional ghosting was visible on v1.5.0.

Native / DLAA remains available for supported resolutions. It renders a different workload from Ultra Quality. Compare it separately.
