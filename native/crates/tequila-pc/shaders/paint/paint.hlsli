    // Dry vehicle paint (material 29), base lobe only. Keep the first phase
    // and screen-space IGN gradient. Visit each eighth once. A non-linear
    // order avoids a constant offset that can track a steady camera pan.
    // Other surfaces keep the original frame-dependent IGN translation.
    uint n = frameIdx5504 & 7u;
    uint phase = (0x46137520u >> (n * 4u)) & 7u; // 0, 2, 5, 7, 3, 1, 6, 4
    float baseIgn = eval_ign(pCenter, select(paint, 4.0f, (float)(n + 4u)));
    float ign = select(paint, frac(mad((float)phase, 0.125f, baseIgn)), baseIgn);
