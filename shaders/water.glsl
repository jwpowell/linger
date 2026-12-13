// G2 surface water as the eye sees it (water.rs simulates it; the grid comes in binding 27).
// A pixel whose ray meets the ground under standing or running water is shaded as a water surface
// over a turbid layer over the bed: Fresnel reflection of what the surface faces (sky, sun glint,
// banks), and light through the water from the bed, dimmed and veiled by suspended silt. Ground
// the water has soaked darkens: water in the pores traps light (wet sand reflects about half as
// much, Lekner and Dorf 1988). Light comes only from registered sources (I5): every term here is
// sun, sky, moon or lamp light arriving by reflection or scattering.

const float WATER_F0 = 0.02;          // normal-incidence reflectance of water (n = 1.33)
// The water's turbidity comes from the silt the simulation carries (water_sigma). Single-scattering
// albedo of silt in water is high; its colour is the silt's.
// Reflectance of deep, very turbid water (irradiance reflectance at a few g/L of suspended silt:
// it saturates near 0.15 in the red and falls toward the blue, where water and the silt's iron
// oxides absorb; Doxaran et al. 2002 for turbid estuaries). Muddy runoff is darker than the dry
// ground it came from, and browner.
const vec3 WATER_SILT = vec3(0.16, 0.11, 0.07);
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

// A cell: x = water level (or -1e6 where dry), y = wetness, z = silt (volume concentration).
vec3 water_cell_data(ivec2 c) {
    int n = int(water_head[0].w);
    vec4 v = water_cells[c.y * n + c.x];
    vec2 ws = unpackHalf2x16(floatBitsToUint(v.y));
    return vec3(v.x, ws.x, ws.y);
}

vec2 water_at(ivec2 c) {
    return water_cell_data(c).xy;
}

vec2 water_velocity_at(ivec2 c) {
    int n = int(water_head[0].w);
    return unpackHalf2x16(floatBitsToUint(water_cells[c.y * n + c.x].z));
}

// Silt concentration and flow velocity (x east, y north = +z) at p, blended between cell centres.
void water_flow(vec3 p, out float silt, out vec2 vel) {
    silt = 0.0;
    vel = vec2(0);
    ivec2 c;
    vec2 f;
    if (!water_cell(p, c, f)) return;
    float w[4] = float[4]((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    ivec2 o[4] = ivec2[4](ivec2(0), ivec2(1, 0), ivec2(0, 1), ivec2(1, 1));
    for (int k = 0; k < 4; k++) {
        silt += w[k] * water_cell_data(c + o[k]).z;
        vel += w[k] * water_velocity_at(c + o[k]);
    }
}

// Beam attenuation of the water (1/m) for a silt volume concentration: pure water's own (about
// 0.1/m in the visible) plus the silt's, about 0.3/m per mg/L of suspended fine sediment
// (beam attenuation against total suspended solids in turbid rivers; grains at 2650 kg/m³).
float water_sigma(float silt) {
    return 0.1 + 0.3 * silt * 2.65e6;
}

// Water at camera-relative p: x = depth of water over the point p itself (the level, blended
// between the wet cell centres around it, minus p's height: a stone taller than the film stays
// dry), y = surface wetness. The grid stores the level where wet and -1e6 where dry.
vec2 water_sample(vec3 p) {
    ivec2 c;
    vec2 f;
    // Outside the window the ground wets by the rain history alone (water::open_wetness).
    if (!water_cell(p, c, f)) return vec2(0, water_head[1].w);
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

// Water level (camera-relative height) over p's position, or -1e6 where dry. It does not depend
// on p's height: the surface normal samples it at the surface itself, where a test against the
// height would fall either side of the level by rounding and tear the gradient apart.
float water_level(vec3 p) {
    ivec2 c;
    vec2 f;
    if (!water_cell(p, c, f)) return -1e6;
    vec2 v[4] = vec2[4](water_at(c), water_at(c + ivec2(1, 0)), water_at(c + ivec2(0, 1)), water_at(c + ivec2(1, 1)));
    float w[4] = float[4]((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    float lw = 0.0, l = 0.0;
    for (int k = 0; k < 4; k++) {
        if (v[k].x > -1e5) {
            l += w[k] * v[k].x;
            lw += w[k];
        }
    }
    return lw > 0.0 ? l / lw - water_head[1].z : -1e6;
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
    // Flowing water roughens: wavelets a few centimetres long ride the current and change as
    // they go, their slopes growing with the speed (sheet flow over sand at 0.2 to 0.5 m/s shows
    // a wrinkled, glinting surface; still water stays a mirror).
    float silt;
    vec2 vel;
    water_flow(p, silt, vel);
    float sp = length(vel);
    if (sp > 0.01) {
        float t = water_head[1].y;
        vec2 q = (p.xz - water_head[0].xy - vel * t) / 0.035;
        float tq = t * (1.0 + 4.0 * sp);
        const float e = 0.25;
        float h0 = sand_noise(vec3(q, tq));
        float hx = sand_noise(vec3(q + vec2(e, 0), tq)), hz = sand_noise(vec3(q + vec2(0, e), tq));
        float amp = clamp(0.6 * sp, 0.0, 0.3);
        n = normalize(n + vec3(-(hx - h0) / e, 0.0, -(hz - h0) / e) * amp);
    }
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
