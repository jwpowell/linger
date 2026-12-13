// S10, the human eye model: the only stage between physical radiance and the display (I6).
//
// - Thresholds follow Ferwerda et al. (1996, "A model of visual adaptation for realistic image
//   synthesis"): separate threshold-versus-intensity curves for cones (photopic cd/m²) and rods
//   (scotopic cd/m²), scaled so a just-noticeable difference in the world maps to one on the
//   display. Unlike Ferwerda's separate gains, one gain is used and cone and rod vision are
//   blended by local luminance (CIE 191 mesopic range), which keeps lamplight warm at night.
// - Adaptation over time (after Pattanaik et al. 2000, "Time-dependent visual adaptation"): a fast
//   neural level per receptor class, plus photopigment bleaching and regeneration (Rushton: cone
//   tau about 2 min, rod tau about 7 min). Bleaching beyond the steady state for the current light
//   raises thresholds (cones 3 log units per unit bleached, rods 20), which produces the classic
//   dark-adaptation curve: a cone plateau after a few minutes, the rod-cone break near ten, and
//   full rod sensitivity after thirty to forty.
// - Pupil diameter from Moon and Spencer (1944).
// - Scotopic luminance from linear sRGB via XYZ (Larson et al. 1997).
// - Rod vision is colourless and seen slightly blue (Thompson et al. 2002); photon shot noise
//   grows as rod signal falls; veiling glare from bright sources per the CIE 1999 general
//   disability glare equation (age 25).

float log10f(float x) { return log(max(x, 1e-12)) * 0.4342944819; }

// Ferwerda's TVI curves, log10 threshold luminance for log10 adaptation luminance.
float tvi_cone(float la) {
    float l = log10f(la);
    float t = l <= -2.6 ? -0.72 : (l >= 1.9 ? l - 1.255 : pow(0.249 * l + 0.65, 2.7) - 0.72);
    return pow(10.0, t);
}
float tvi_rod(float la) {
    float l = log10f(la);
    float t = l <= -3.94 ? -2.86 : (l >= -1.44 ? l - 0.395 : pow(0.405 * l + 1.6, 2.18) - 2.86);
    return pow(10.0, t);
}

float scotopic(vec3 c) {
    float X = dot(c, vec3(0.4124, 0.3576, 0.1805));
    float Y = dot(c, LUMA);
    float Z = dot(c, vec3(0.0193, 0.1192, 0.9505));
    if (X <= 1e-12) return 0.0;
    return max(Y * (1.33 * (1.0 + (Y + Z) / X) - 1.68), 0.0);
}

float pupil_mm(float la) { return 4.9 - 3.0 * tanh(0.4 * (log10f(la) + 1.0)); }
float pupil_area(float d) { return PI * 0.25 * d * d; }

// Steady-state unbleached pigment for retinal illuminance I (trolands); half-bleach about 10^4.3 td.
const float PIGMENT_HALF_TD = 19953.0;
float pigment_steady(float td) { return 1.0 / (1.0 + td / PIGMENT_HALF_TD); }
const float CONE_ELEV_PER_BLEACH = 3.0;
const float ROD_ELEV_PER_BLEACH = 20.0;

// Equivalent veiling luminance (cd/m²) per lux at the eye, theta in degrees (CIE 146:2002).
float cie_glare(float theta) {
    float t = max(theta, 0.1);
    return 10.0 / (t * t * t) + 5.0 / (t * t) * 1.0256 + 0.0025 * 0.5;
}

vec3 glare_at(vec3 dir) {
    vec3 g = vec3(0);
    for (int i = 0; i < GLARE_SOURCES; i++) {
        vec4 s = eye.glare[2 * i];
        if (s.w <= 0.0) continue;
        float theta = degrees(acos(clamp(dot(dir, s.xyz), -1.0, 1.0)));
        g += eye.glare[2 * i + 1].rgb * s.w * cie_glare(theta);
    }
    return g;
}

vec3 rod_tint() {
    // Chromaticity x = y = 0.25 in luminance-normalised linear sRGB, mixed toward grey.
    return mix(vec3(1.0), vec3(0.7062, 0.9899, 1.9657), F.eye3.x);
}

// Fraction of the rod signal that reaches perception, over the CIE 191 mesopic range (0.005 to
// 5 cd/m²). Rods saturate locally: a surface brighter than the adaptation level (a lamp-lit patch
// in a dark scene) is seen by cones, in colour, while its dark surroundings are seen by rods.
float rod_weight(float y) { return 1.0 - smoothstep(-2.3, 0.7, log10f(max(y, eye.adapted))); }

// Scotopic-to-photopic ratio of daylight white (Larson's formula on D65); dividing rod signals by
// it puts them in photopic-equivalent units, so a white surface reads the same to either system.
const float SP_WHITE = 2.57;

// Visual threshold now, in photopic-equivalent cd/m², for cones and rods, including bleaching.
void thresholds(out float tc, out float tr) {
    tc = tvi_cone(eye.adapted) * pow(10.0, eye.cone_elev);
    tr = tvi_rod(eye.rod_adapted) * pow(10.0, eye.rod_elev) / SP_WHITE;
}

// Physical radiance L (cd/m² per channel) seen in direction dir, to linear display values.
// One gain maps the eye's current threshold to the display's (Ferwerda's threshold matching, with
// the more sensitive system setting the threshold); the image is a blend of cone vision (colour)
// and rod vision (colourless, blue-shifted, noisy), weighted by local luminance and by how much
// the rods are contributing to sensitivity right now (none while still bleached).
vec3 eye_map(vec3 L, vec3 dir, ivec2 px, bool noise) {
    if (F.view.w < 0.5) return aces(L * (1.0 / (1.2 * exp2(F.view.z))) * exp2(F.view.y));
    if (F.eye3.y > 0.5) L += glare_at(dir);
    float white = F.eye2.z;
    float tc, tr;
    thresholds(tc, tr);
    // The adapted world level is shown at middle grey (18% of display white), as a photograph
    // exposes it. Ferwerda's half of white put sunlit ground in the curve's shoulder and flattened
    // its contrast: dark stones read 1.7x darker than pale silt instead of the 3 to 4x that photos of
    // the same ground show (docs/references/desert-wash.md).
    float gain = tvi_cone(white * 0.18) / min(tc, tr);
    float ls = scotopic(L);
    if (noise && F.eye3.z > 0.5) {
        // Photon shot noise in the rod signal.
        float n = ls * pupil_area(eye.pupil_mm) * F.eye2.w;
        uint s = uint(px.x) * 7919u + uint(px.y) * 104729u + F.ints.x * 15485863u;
        float u1 = max(rnd(s), 1e-7), u2 = rnd(s);
        float g = sqrt(-2.0 * log(u1)) * cos(2.0 * PI * u2);
        ls = max(ls * (1.0 + g * inversesqrt(max(n, 1e-3))), 0.0);
    }
    float w = rod_weight(dot(L, LUMA)) * tc / (tc + tr);
    vec3 seen = (1.0 - w) * L + w * (ls / SP_WHITE) * rod_tint();
    return aces(seen * gain / white * exp2(F.view.y));
}
