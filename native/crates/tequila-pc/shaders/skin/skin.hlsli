                // Cuba Libre 2.0. Only material 19 reaches this profile lookup.
                // Separate the transmitted profile's channels slightly around
                // its own linear luminance. Reserve room at both ends, keeping
                // black, neutral, fully saturated and invalid profiles alone.
                // The original light, exposure, thickness and direct terms remain.
                float loSkin = min(transTint.r, min(transTint.g, transTint.b));
                float hiSkin = max(transTint.r, max(transTint.g, transTint.b));
                float gainSkin = clamp(min(loSkin, 1.0f - hiSkin), 0.0f, 0.0625f);
                float ySkin = dot(transTint, float3(0.2126f, 0.7152f, 0.0722f));
                transTint = mad(gainSkin, transTint - ySkin, transTint);
