// W5 cloud deck and rain (S7 weather, drawn by S9). The deck is a slab whose cover, base and top
// follow a front's profile across the land: `s`, the distance of the front line upwind of a point,
// sets them exactly as crates/engine/src/weather.rs `profile` does (keep the two in step), so the
// line the player sees on the upwind horizon is the one that arrives.
// F.cloud  = (s at the site in km, or 1e4 with no front; unit vector toward the front x, z; a
//             uniform cover set by hand, 0 to 1)
// F.cloud2 = (texture drift x, z in km, so the deck travels with the front; rain at the site mm/h; 0)
// Lengths in km, positions relative to the camera with y the height above the ground.
// Light comes only from the sun and moon (I5): the cloud scatters it, with multiple scattering
// approximated by octaves of shallower extinction and softer phase (Wrenninge 2013).

const float CLOUD_SIGMA = 25.0;   // extinction of a stratiform deck's interior (1/km): visibility ~150 m
const float CLOUD_LO = 0.5;       // slab bounds over every profile (km)
const float CLOUD_HI = 13.0;

float csmooth(float e0, float e1, float x) {
    float t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

bool clouds_on() { return F.cloud.x < 1e3 || F.cloud.w > 0.0; }

// Cover, base and top (km) at distance s from the front line; the hand-set uniform deck merges in.
void front_profile(float s, out float cover, out float base, out float top) {
    float ahead = 0.05 + 0.4 * csmooth(60.0, 12.0, s) + 0.55 * csmooth(12.0, 2.0, s);
    cover = s >= -8.0 ? ahead : 1.0 - 0.75 * csmooth(-8.0, -30.0, s);
    float line = exp(-pow((s - 1.0) / 4.0, 2.0));
    float shelf = exp(-pow((s - 1.5) / 1.5, 2.0));
    base = 4.0 - 1.8 * csmooth(60.0, 5.0, s) + (s < 0.0 ? 0.6 * csmooth(0.0, -15.0, s) : 0.0) - 0.8 * shelf;
    top = base + 0.8 + 8.0 * line + (s < 0.0 ? 1.5 * csmooth(0.0, -10.0, s) : 0.0);
    if (F.cloud.x >= 1e3) { cover = 0.0; base = 2.5; top = 3.5; }
    if (F.cloud.w > cover) { cover = F.cloud.w; base = min(base, 2.5); top = max(top, 3.5); }
}

float front_rain(float s) {
    if (F.cloud.x >= 1e3) return 0.0;
    float tail = (s < 0.0 && s > -15.0) ? 3.0 * (1.0 + s / 15.0) : 0.0;
    return 30.0 * exp(-pow((s + 1.0) / 2.5, 2.0)) + tail;
}

float front_s(vec2 xz) { return F.cloud.x - dot(xz, F.cloud.yz); }

float chash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}
float cnoise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    vec2 u = f * f * (3.0 - 2.0 * f);
    return mix(mix(chash(i), chash(i + vec2(1, 0)), u.x), mix(chash(i + vec2(0, 1)), chash(i + vec2(1, 1)), u.x), u.y);
}
float cfbm(vec2 p, int oct) {
    float a = 0.5, s = 0.0;
    for (int i = 0; i < oct; i++) {
        s += a * cnoise(p);
        p = mat2(1.6, 1.2, -1.2, 1.6) * p;
        a *= 0.5;
    }
    return s;
}

// Extinction (1/km) of the deck at p (km; y = height above the ground).
float cloud_sigma(vec3 p, int oct) {
    float cover, base, top;
    front_profile(front_s(p.xz), cover, base, top);
    if (cover <= 0.0 || p.y < base || p.y > top) return 0.0;
    float hp = (p.y - base) / max(top - base, 1e-3);
    vec2 q = p.xz + F.cloud2.xy;
    // Cells a few km across, their edges broken at a few hundred metres; thicker cloud low down.
    float n = cfbm(q * 0.35, oct);
    float d = csmooth(1.0 - cover, 1.0 - cover + 0.3, n + 0.15 * (1.0 - hp));
    float vert = csmooth(0.0, 0.06, hp) * csmooth(1.0, 0.7 - 0.4 * (1.0 - cover), hp);
    return CLOUD_SIGMA * d * vert;
}

// Optical depth of the deck from p along l (unit), up through the slab (at most 60 km of path).
float cloud_tau(vec3 p, vec3 l, int steps, int oct) {
    if (!clouds_on()) return 0.0;
    if (l.y <= 0.0 && p.y > CLOUD_HI) return 0.0;
    float t0 = l.y > 0.0 ? max((CLOUD_LO - p.y) / l.y, 0.0) : 0.0;
    float t1 = l.y > 1e-3 ? min((CLOUD_HI - p.y) / l.y, 60.0) : 60.0;
    if (t1 <= t0) return 0.0;
    float dt = (t1 - t0) / float(steps), tau = 0.0;
    for (int i = 0; i < steps; i++) tau += cloud_sigma(p + l * (t0 + (float(i) + 0.5) * dt), oct) * dt;
    return tau;
}

// Fraction of a light from direction l that reaches the ground point p (m, camera-relative)
// through the deck: its shadow.
float cloud_shadow(vec3 p_m, vec3 l) {
    if (!clouds_on() || l.y <= 0.0) return 1.0;
    vec3 p = vec3(p_m.x * 1e-3, max(p_m.y * 1e-3, 0.0), p_m.z * 1e-3);
    return exp(-cloud_tau(p, l, 10, 3));
}

// Henyey-Greenstein phase.
float phase_hg(float c, float g) {
    float g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * c, 1e-6), 1.5));
}

// Light the deck scatters toward -d at p from a light of illuminance E (above the air) from l.
// pc: the point relative to the camera (km, y above the site); p, rs: the same point from the
// planet's centre, for the air's transmittance.
vec3 cloud_inscatter(vec3 pc, vec3 p, float rs, vec3 d, vec3 l, vec3 E) {
    if (dot(E, E) <= 0.0) return vec3(0);
    float tau = cloud_tau(pc, l, 6, 2);
    float c = dot(d, l);
    // Octaves of multiple scattering: each a little less, less forward, and less extinguished.
    float s = 0.0, a = 1.0, b = 1.0, g = 1.0;
    for (int k = 0; k < 4; k++) {
        float ph = mix(phase_hg(c, -0.25 * g), phase_hg(c, 0.8 * g), 0.7);
        s += a * ph * exp(-b * tau);
        a *= 0.5; b *= 0.4; g *= 0.5;
    }
    // Deep in a thick deck the octaves die out, but light still diffuses down through it: the
    // two-stream diffuse transmission 1 / (1 + 0.75 (1 - g) tau) with g = 0.85 for cloud drops
    // (Bohren 1987), scattered evenly. It only matters past the first few optical depths.
    s += (1.0 - exp(-0.1 * tau)) / (1.0 + 0.1125 * tau) / (4.0 * PI);
    return E * transmittance(rs, dot(p / rs, l)) * s;
}

// Rain under the deck: extinction (1/km) from the rain rate, about 0.3/km at 10 mm/h and 0.6 at
// 30 (visibility in rain, Atlas 1953's fit k = 0.25 R^0.63 for the visible).
float rain_sigma(vec3 p) {
    if (F.cloud.x >= 1e3 && F.cloud2.z <= 0.0) return 0.0;
    float s = front_s(p.xz);
    float cover, base, top;
    front_profile(s, cover, base, top);
    float r = max(front_rain(s), F.cloud.x >= 1e3 ? F.cloud2.z : 0.0);
    if (r <= 0.05 || p.y > base) return 0.0;
    // Shafts: rain falls from the thicker cells.
    float n = cfbm((p.xz + F.cloud2.xy) * 0.35, 2);
    return 0.25 * pow(r, 0.63) * csmooth(0.3, 0.7, n + 0.2);
}

// The deck seen along d (unit, from the camera), per pixel (W5): its radiance as it reaches the
// eye and its transmittance T, so the clear sky behind adds `T * lut_sv_clear`. The sky-view LUT
// is too coarse for cloud edges, so the sky pixels march the slab themselves; jit (0 to 1) offsets
// the samples each frame and the history averages them. The air in front of the deck dims it and
// adds its own glow, taken from the clear sky in proportion to the air's optical depth.
vec3 cloud_view(vec3 d, float jit, vec3 sky_clear, out float T) {
    T = 1.0;
    if (!clouds_on() || d.y <= 0.0) return vec3(0);
    float r = cam_r();
    vec3 o = vec3(0.0, r, 0.0);
    float t0 = CLOUD_LO / max(d.y, 1e-3);
    float t1 = min(CLOUD_HI / max(d.y, 1e-3), 80.0);
    if (t1 <= t0) return vec3(0);
    const int N = 40;
    float dt = (t1 - t0) / float(N);
    vec3 es = F.sun_dir.w > 0.0 ? sun_toa() : vec3(0);
    vec3 em = F.moon_dir.w > 0.0 ? moon_toa() : vec3(0);
    bool moon = max(em.r, max(em.g, em.b)) > 1e-4 * max(es.r, max(es.g, es.b));
    vec3 L = vec3(0);
    float thit = t1;
    for (int i = 0; i < N; i++) {
        float t = t0 + (float(i) + jit) * dt;
        vec3 p = o + d * t;
        float rs = length(p);
        vec3 pc = vec3(p.x, rs - r, p.z);
        float sc = cloud_sigma(pc, 6);
        if (sc <= 1e-3) continue;
        vec3 E = cloud_inscatter(pc, p, rs, d, F.sun_dir.xyz, es);
        if (moon) E += cloud_inscatter(pc, p, rs, d, F.moon_dir.xyz, em);
        float st = exp(-sc * dt);
        L += T * E * (1.0 - st);
        if (T > 0.5 && T * st <= 0.5) thit = t;
        T *= st;
        if (T < 1e-3) { T = 0.0; break; }
    }
    // The air between the eye and the deck: its transmittance from the LUT, its glow a share of
    // the clear sky's in this direction.
    vec3 ph = o + d * thit;
    float rh = length(ph);
    vec3 tf = transmittance(r, d.y), th = transmittance(rh, dot(ph / rh, d));
    vec3 ta = clamp(tf / max(th, vec3(1e-6)), 0.0, 1.0);
    vec3 glow = sky_clear * clamp((1.0 - ta) / max(1.0 - tf, vec3(1e-4)), 0.0, 1.0);
    // That air lies in the deck's shadow: only what diffuses through the cloud lights it.
    vec3 pm = o + d * (0.5 * thit);
    float rm = length(pm);
    float tl = cloud_tau(vec3(pm.x, rm - r, pm.z), F.sun_dir.xyz, 6, 2);
    glow *= exp(-tl) + (1.0 - exp(-0.1 * tl)) / (1.0 + 0.1125 * tl);
    return ta * L + (1.0 - T) * glow;
}

// Radiance of the rain haze: drops scatter the light that reaches them from the whole sky under
// the deck, so the haze takes the mean of the sky (with the deck) over the upper hemisphere,
// cosine weighted, not the sky behind it. Sampling the horizon behind each pixel drew the deck's
// gaps into the haze as blue streaks (PG2 note).
vec3 rain_haze_radiance() {
    vec3 s = vec3(0);
    float wsum = 0.0;
    for (int j = 0; j < 3; j++) {
        float el = radians(8.0 + 27.0 * float(j));
        for (int i = 0; i < 8; i++) {
            float az = 2.0 * PI * (float(i) + 0.5 * float(j)) / 8.0;
            vec3 d = vec3(cos(el) * cos(az), sin(el), cos(el) * sin(az));
            float w = sin(el) * cos(el);
            s += w * lut_sv(sv_uv(d)).rgb;
            wsum += w;
        }
    }
    return s / wsum;
}
