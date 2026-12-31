# Cuba Libre v3.1.0 · Stability

Private Windows x64 playtest of an independent Tequila Native fork.

**New:** bounded texture-memory reuse, reduced repeated optional relocation under sustained pressure, exact-layout compressed mip sharing, improved Daylight/Rain filters at DLSS Quality (1080p/1440p), and selected community RC1 noise, copy ordering and RR surface lifetime corrections. Earlier fidelity options stay available. NVIDIA mesh packing remains off.

**Verified on RTX 3050 8 GB / i5-10400F / 32 GB:** 65 targeted renderer test groups passed, 147/147 selected cache pipelines accepted, isolated allocation scenario 64 → 32 MiB, 1440p dry HDR filter median 0.375 → 0.273 ms. These are technical measurements, not gameplay FPS gains. v3.1.0 gameplay testing is pending. See the [validation notes](docs/cuba-libre/v3.1.0-validation.md).

**Downloads:** Windows runtime ZIP, corresponding source ZIP, SHA256SUMS.txt. Extract to a new folder. Your own complete, legally obtained compatible game installation is required. No game files, personal profiles, saves or driver caches are included. The package is unsigned; initial Native preparation may be required. Read INSTALL.md and verify SHA-256 before running.

**Playtest target:** Series S, 1440p DLSS Quality, XeSS 2×, hardware RT, Smooth. Compare the same route before and after leaving an interior, with six minutes of busy traffic and warmed caches. Report real FPS, 1% lows, sustained dips and image-quality regressions.

Credits and licensing: see ATTRIBUTION.md, THIRD-PARTY-NOTICES.md and LICENSE. Experimental, no guarantees.
