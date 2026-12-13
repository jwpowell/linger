// G2 surface water as the eye sees it (water.rs simulates it; the grid comes in binding 27).
// A pixel whose ray meets the ground under standing or running water is shaded as a water surface
// over a turbid layer over the bed: Fresnel reflection of what the surface faces (sky, sun glint,
// banks), and light through the water from the bed, dimmed and veiled by suspended silt. Ground
// the water has soaked darkens: water in the pores traps light (wet sand reflects about half as
// much, Lekner and Dorf 1988). Light comes only from registered sources (I5): every term here is
// sun, sky, moon or lamp light arriving by reflection or scattering.

const float WATER_F0 = 0.02;          // normal-incidence reflectance of water (n = 1.33)
// Runoff off a desert fan carries silt: a few g/L of suspended sediment gives a beam attenuation
// of tens per metre (visibility of centimetres). Single-scattering albedo of silt in water is high;
// its colour is the silt's.
const float WATER_SIGMA = 25.0;       // 1/m
const vec3 WATER_SILT = vec3(0.42, 0.34, 0.25);
const float WATER_SHOW_M = 2e-4;      // thinner films only wet the grains

// Cell lookup for camera-relative p: (index, fractional position); false outside the window.
bool water_cell(vec3 p, out ivec2 c, out vec2 f) {
    float cell = water_head[0].z;
    int n = int(water_head[0].w);
    if (n <= 0) return false;
    vec2 g = (p.xz - water_head[0].xy) / cell - 0.5;
    c = ivec2(floor(g));
    f = g - vec2(c);
    return c.x >= 0 && c.y >= 0 && c.x < n - 1 && c.y < n - 1;
}

vec2 water_at(ivec2 c) {
    int n = int(water_head[0].w);
    return water_cells[c.y * n + c.x];
}

// Water at camera-relative p: x = depth of water over the point p itself (the level, blended
// between the wet cell centres around it, minus p's height: a stone taller than the film stays
// dry), y = surface wetness. The grid stores the level where wet and -1e6 where dry.
vec2 water_sample(vec3 p) {
    ivec2 c;
    vec2 f;
    if (!water_cell(p, c, f)) return vec2(0);
    vec2 v[4] = vec2[4](water_at(c), water_at(c + ivec2(1, 0)), water_at(c + ivec2(0, 1)), water_at(c + ivec2(1, 1)));
    float w[4] = float[4]((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    float lw = 0.0, l = 0.0, wet = 0.0;
    for (int k = 0; k < 4; k++) {
        wet += w[k] * v[k].y;
        if (v[k].x > -1e5) {
            l += w[k] * v[k].x;
            lw += w[k];
        }
    }
    // Under half covered by wet cells: the water's edge has passed.
    if (lw < 0.5) return vec2(0, wet);
    float level = l / lw - water_head[1].z;
    return vec2(max(level - p.y, 0.0), wet);
}

// Water level (camera-relative height) at p, or -1e6 where dry.
float water_level(vec3 p) {
    vec2 s = water_sample(p);
    return s.x > 0.0 ? p.y + s.x : -1e6;
}

// Surface normal of the water at p from the level's gradient, with raindrop rings when it rains.
vec3 water_normal(vec3 p) {
    float cell = water_head[0].z;
    float c0 = water_level(p);
    float lx0 = water_level(p - vec3(cell, 0, 0)), lx1 = water_level(p + vec3(cell, 0, 0));
    float lz0 = water_level(p - vec3(0, 0, cell)), lz1 = water_level(p + vec3(0, 0, cell));
    // At the edge, a dry neighbour counts as level with this point.
    lx0 = lx0 < -1e5 ? c0 : lx0; lx1 = lx1 < -1e5 ? c0 : lx1;
    lz0 = lz0 < -1e5 ? c0 : lz0; lz1 = lz1 < -1e5 ? c0 : lz1;
    vec3 n = normalize(vec3(-(lx1 - lx0) / (2.0 * cell), 1.0, -(lz1 - lz0) / (2.0 * cell)));
    float rain = water_head[1].x;
    if (rain > 0.0) {
        // Drops land at random points on a 6 cm lattice, each cell once per period set by the
        // rain rate; a ring spreads at about 0.25 m/s and fades over half a second.
        vec2 wv = (p.xz - water_head[0].xy) / 0.06;
        vec2 slope = vec2(0);
        for (int j = -1; j <= 1; j++)
            for (int i = -1; i <= 1; i++) {
                vec2 cell2 = floor(wv) + vec2(i, j);
                float h = sand_hash(vec3(cell2, 7.0));
                float period = 3.0 / max(rain / 10.0, 0.05);
                float age = mod(water_head[1].y + h * period, period);
                if (age > 0.5) continue;
                vec2 centre = cell2 + vec2(sand_hash(vec3(cell2, 3.0)), sand_hash(vec3(cell2, 5.0)));
                vec2 dv = (wv - centre) * 0.06;
                float r = length(dv);
                float front = 0.25 * age;
                float x = (r - front) / 0.004;
                float amp = 0.004 * (1.0 - age / 0.5) * exp(-x * x);
                slope += amp * -2.0 * x / 0.004 * (dv / max(r, 1e-4));
            }
        n = normalize(n + vec3(-slope.x, 0.0, -slope.y));
    }
    return n;
}

// Albedo of a wet surface (Lekner and Dorf 1988, in the form of Twomey et al. 1986): water in
// the pores and a film over the grains trap light by total internal reflection. Darker grains lose
// a larger share, so wet ground is darker and more saturated, as it looks.
vec3 wet_albedo(vec3 a) {
    const float n2 = 1.77; // (1.33)²
    return a / (n2 * (1.0 - a) + a);
}

// Radiance reflected by the water surface toward the eye: what the mirror direction meets (a lit
// bank, shaded by its direct light) or the sky, plus the sun and moon discs where unoccluded.
vec3 water_reflection(vec3 o, vec3 r) {
    float t;
    vec3 n2, a2;
    if (r.y < 0.0) r.y = -r.y; // a grazing ray turned down by a ripple still faces the sky
    if (trace_surface(o, r, 1e-3, 1e4, t, n2, a2)) return a2 / PI * direct_illuminance(o + r * t, n2);
    vec3 L = sky_radiance(r);
    if (visible(o, r, 1e5)) L += discs_radiance(r);
    return L;
}
