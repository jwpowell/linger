// S9 atmosphere and sky emitters (W5 sky part). A physically based atmosphere after Hillaire
// (2020, "A Scalable and Production Ready Sky and Atmosphere Rendering Technique"): Rayleigh, Mie
// and ozone, with a transmittance LUT, a multiple-scattering LUT and a per-frame sky-view LUT.
// Lights are the sun and the moon at their top-of-atmosphere illuminance (lux, luminance-normalised
// colour), plus airglow and the stars. Radiance comes out in cd/m² per linear-sRGB channel (I6).
// Lengths in this file are kilometres. The camera sits at the site's elevation above the ground sphere.

const float R_GROUND = 6371.0;
const float R_TOP = 6471.0;
const vec3 RAY_S = vec3(5.802, 13.558, 33.1) * 1e-3;  // Rayleigh scattering at sea level (1/km)
const float RAY_H = 8.0;
// Desert aerosol, not Hillaire's near-clean default (AOD 0.005). A 500 nm optical depth of 0.08
// over a 1.2 km scale height sits in the measured 0.03-0.12 monthly range for the Sonoran desert
// (AERONET, Tombstone AZ); single-scattering albedo 0.9 for dust. Decision 0013.
const float MIE_S = 0.060;
const float MIE_E = 0.0667;
const float MIE_H = 1.2;
const float MIE_G = 0.8;
const vec3 OZONE_A = vec3(0.650, 1.881, 0.085) * 1e-3;
const float GROUND_ALBEDO = 0.3;
const float AIRGLOW_H = 90.0;

const ivec2 TR_SIZE = ivec2(256, 64);
const ivec2 MS_SIZE = ivec2(32, 32);
const ivec2 SV_SIZE = ivec2(256, 128);

float cam_r() { return R_GROUND + F.atmo.x; }

struct Medium { vec3 ray; float mie; vec3 ext; };

Medium medium(float r) {
    float h = max(r - R_GROUND, 0.0);
    float dr = exp(-h / RAY_H), dm = exp(-h / MIE_H);
    float doz = max(0.0, 1.0 - abs(h - 25.0) / 15.0);
    Medium m;
    m.ray = RAY_S * dr;
    m.mie = MIE_S * dm;
    m.ext = RAY_S * dr + vec3(MIE_E * dm) + OZONE_A * doz;
    return m;
}

// Distance from radius r along a ray with cosine mu (to the local vertical) to the sphere of
// radius R: the far root when inside it. Negative when there is no hit ahead.
float to_sphere_far(float r, float mu, float R) {
    float disc = r * r * (mu * mu - 1.0) + R * R;
    return disc < 0.0 ? -1.0 : -r * mu + sqrt(disc);
}
// Distance to the ground along the ray, or -1 when the ray misses it.
float to_ground(float r, float mu) {
    float disc = r * r * (mu * mu - 1.0) + R_GROUND * R_GROUND;
    if (disc < 0.0 || mu > 0.0) return -1.0;
    float t = -r * mu - sqrt(disc);
    return t >= 0.0 ? t : -1.0;
}

float phase_rayleigh(float c) { return 3.0 / (16.0 * PI) * (1.0 + c * c); }
float phase_mie(float c) {
    float g = MIE_G, g2 = g * g;
    return 3.0 / (8.0 * PI) * (1.0 - g2) * (1.0 + c * c) / ((2.0 + g2) * pow(max(1.0 + g2 - 2.0 * g * c, 1e-6), 1.5));
}

// Transmittance LUT parameterisation (Bruneton 2017).
vec2 tr_uv(float r, float mu) {
    float H = sqrt(R_TOP * R_TOP - R_GROUND * R_GROUND);
    float rho = sqrt(max(r * r - R_GROUND * R_GROUND, 0.0));
    float d = max(to_sphere_far(r, mu, R_TOP), 0.0);
    float dmin = R_TOP - r, dmax = rho + H;
    return vec2((d - dmin) / max(dmax - dmin, 1e-6), rho / H);
}
void tr_rmu(vec2 uv, out float r, out float mu) {
    float H = sqrt(R_TOP * R_TOP - R_GROUND * R_GROUND);
    float rho = H * uv.y;
    r = sqrt(rho * rho + R_GROUND * R_GROUND);
    float dmin = R_TOP - r, dmax = rho + H;
    float d = dmin + uv.x * (dmax - dmin);
    mu = d < 1e-6 ? 1.0 : clamp((H * H - rho * rho - d * d) / (2.0 * r * d), -1.0, 1.0);
}

#define LUT_BILINEAR(NAME, IMG, SIZE) \
    vec4 NAME(vec2 uv) { \
        vec2 p = clamp(uv, 0.0, 1.0) * vec2(SIZE) - 0.5; \
        ivec2 i = ivec2(floor(p)); \
        vec2 t = p - vec2(i); \
        ivec2 hi = SIZE - 1; \
        vec4 a = imageLoad(IMG, clamp(i, ivec2(0), hi)); \
        vec4 b = imageLoad(IMG, clamp(i + ivec2(1, 0), ivec2(0), hi)); \
        vec4 c = imageLoad(IMG, clamp(i + ivec2(0, 1), ivec2(0), hi)); \
        vec4 d = imageLoad(IMG, clamp(i + ivec2(1, 1), ivec2(0), hi)); \
        return mix(mix(a, b, t.x), mix(c, d, t.x), t.y); \
    }
LUT_BILINEAR(lut_tr, img_transmittance, TR_SIZE)
LUT_BILINEAR(lut_ms, img_multiscatter, MS_SIZE)
LUT_BILINEAR(lut_sv, img_skyview, SV_SIZE)
// The clear air alone, without the cloud deck, in the rows below (W5): what shows through gaps.
vec4 lut_sv_clear(vec2 uv) {
    vec2 p = clamp(uv, 0.0, 1.0) * vec2(SV_SIZE) - 0.5;
    ivec2 i = ivec2(floor(p));
    vec2 t = p - vec2(i);
    ivec2 hi = SV_SIZE - 1, o = ivec2(0, SV_SIZE.y);
    vec4 a = imageLoad(img_skyview, o + clamp(i, ivec2(0), hi));
    vec4 b = imageLoad(img_skyview, o + clamp(i + ivec2(1, 0), ivec2(0), hi));
    vec4 c = imageLoad(img_skyview, o + clamp(i + ivec2(0, 1), ivec2(0), hi));
    vec4 d = imageLoad(img_skyview, o + clamp(i + ivec2(1, 1), ivec2(0), hi));
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

// Transmittance from radius r to space along cosine mu; zero if the ground is in the way.
vec3 transmittance(float r, float mu) {
    if (to_ground(r, mu) >= 0.0) return vec3(0.0);
    return lut_tr(tr_uv(r, mu)).rgb;
}

vec3 multiscatter(float r, float mu_s) {
    return lut_ms(vec2(mu_s * 0.5 + 0.5, (r - R_GROUND) / (R_TOP - R_GROUND))).rgb;
}

// Sky-view LUT: azimuth around the local vertical (x east, z south), and latitude above the
// horizon with resolution concentrated near it.
vec2 sv_uv(vec3 d) {
    float lat = asin(clamp(d.y, -1.0, 1.0));
    float v = 0.5 + 0.5 * sign(lat) * sqrt(abs(lat) / (0.5 * PI));
    float u = atan(d.z, d.x) / (2.0 * PI) + 0.5;
    return vec2(u, v);
}
vec3 sv_dir(vec2 uv) {
    float s = uv.y * 2.0 - 1.0;
    float lat = sign(s) * s * s * 0.5 * PI;
    float az = (uv.x - 0.5) * 2.0 * PI;
    return vec3(cos(lat) * cos(az), sin(lat), cos(lat) * sin(az));
}

// The two lights scattered by the air.
vec3 sun_toa() { return F.sun_color.rgb * F.sun_dir.w; }
vec3 moon_toa() { return F.moon_color.rgb * F.moon_dir.w; }

// Airglow, unresolved starlight and zodiacal light: emission in a thin shell 90 km up, brighter
// toward the horizon (van Rhijn), dimmed by the air below it.
vec3 airglow(vec3 d) {
    float r = cam_r();
    if (to_ground(r, d.y) >= 0.0) return vec3(0.0);
    float k = r / (R_GROUND + AIRGLOW_H);
    float van_rhijn = 1.0 / sqrt(max(1.0 - k * k * (1.0 - d.y * d.y), 0.05));
    return vec3(0.92, 1.0, 1.06) * F.atmo.y * van_rhijn * transmittance(r, d.y);
}

// Light from one source scattered toward -d at point p (radius rs): single scattering with its
// phase function plus the multiple-scattering LUT.
vec3 scatter_light(vec3 p, float rs, Medium m, vec3 d, vec3 ldir, vec3 E) {
    float mu = dot(p / rs, ldir);
    float c = dot(d, ldir);
    vec3 single = transmittance(rs, mu) * (m.ray * phase_rayleigh(c) + vec3(m.mie * phase_mie(c)));
    vec3 multi = multiscatter(rs, mu) * (m.ray + vec3(m.mie));
    return E * (single + multi);
}

// Aerial perspective: the air between the camera and a surface t metres away along d. Returns
// the light the air scatters toward the camera and sets thr to the surface's transmittance. The
// same integral as the sky-view LUT, cut at the surface, so distant terrain fades into the sky
// it stands against. A short path takes one step; a long one eight, denser near the camera.
vec3 aerial(vec3 d, float t, out vec3 thr) {
    float len = t * 1e-3;
    vec3 o = vec3(0.0, cam_r(), 0.0);
    vec3 es = F.sun_dir.w > 0.0 ? sun_toa() : vec3(0);
    vec3 em = F.moon_dir.w > 0.0 ? moon_toa() : vec3(0);
    int N = len < 0.05 ? 1 : 8;
    thr = vec3(1.0);
    vec3 L = vec3(0);
    float t0 = 0.0;
    for (int i = 0; i < N; i++) {
        float f = (float(i) + 1.0) / float(N);
        float t1 = len * f * f;
        float dt = t1 - t0;
        vec3 p = o + d * (t0 + 0.5 * dt);
        t0 = t1;
        float rs = length(p);
        Medium m = medium(rs);
        vec3 S = scatter_light(p, rs, m, d, F.sun_dir.xyz, es) + scatter_light(p, rs, m, d, F.moon_dir.xyz, em);
        vec3 st = exp(-m.ext * dt);
        L += thr * (S - S * st) / max(m.ext, vec3(1e-9));
        thr *= st;
    }
    return L;
}

// Radiance of the sky in direction d from the camera: scattered sun and moon light plus airglow.
// Rays that would meet the ground beyond the terrain patch see only the air in front of it, which
// is darker than truth, never brighter (I5).
vec3 sky_radiance(vec3 d) {
    return lut_sv(sv_uv(d)).rgb + airglow(d);
}

// Stars: point sources spread over a small Gaussian so they neither flicker nor alias.
// Buckets are cells of a cube map in the celestial frame (6 x 16 x 16), built on the CPU.
const int STAR_CELLS = 16;
uint star_bucket(vec3 c) {
    vec3 a = abs(c);
    int face;
    float u, v, w;
    if (a.x >= a.y && a.x >= a.z) { face = c.x >= 0.0 ? 0 : 1; w = a.x; u = c.y; v = c.z; }
    else if (a.y >= a.z) { face = c.y >= 0.0 ? 2 : 3; w = a.y; u = c.x; v = c.z; }
    else { face = c.z >= 0.0 ? 4 : 5; w = a.z; u = c.x; v = c.y; }
    int i = clamp(int(floor((u / w + 1.0) * 0.5 * float(STAR_CELLS))), 0, STAR_CELLS - 1);
    int j = clamp(int(floor((v / w + 1.0) * 0.5 * float(STAR_CELLS))), 0, STAR_CELLS - 1);
    return uint((face * STAR_CELLS + j) * STAR_CELLS + i);
}

vec3 stars_radiance(vec3 d, float pixel_angle) {
    vec3 c = vec3(dot(F.star_x.xyz, d), dot(F.star_y.xyz, d), dot(F.star_z.xyz, d));
    // star_x/y/z are the rows of local-to-celestial.
    uint b = star_bucket(c);
    uint s0 = star_cells[b], s1 = star_cells[b + 1u];
    float sigma = 0.7 * pixel_angle;
    float inv2s2 = 1.0 / (2.0 * sigma * sigma);
    vec3 L = vec3(0.0);
    for (uint k = s0; k < s1; k++) {
        Star s = stars[star_cells[k]];
        vec3 dd = c - s.dir_lux.xyz;
        float a2 = dot(dd, dd);
        if (a2 < 25.0 * sigma * sigma) L += s.color.rgb * s.dir_lux.w * exp(-a2 * inv2s2) * inv2s2 / PI;
    }
    return L * transmittance(cam_r(), d.y);
}

// Radiance of the sun's disc (with limb darkening) and the moon's disc (Lambert sphere lit by the
// sun; its albedo scales sunlight) in direction d, before the air in front of them.
vec3 discs_radiance(vec3 d) {
    vec3 L = vec3(0.0);
    float rs = F.sun_color.w;
    float cs = dot(d, F.sun_dir.xyz);
    if (F.sun_dir.w > 0.0 && cs > cos(rs)) {
        float x = clamp(acos(clamp(cs, -1.0, 1.0)) / rs, 0.0, 1.0);
        float mu = sqrt(1.0 - x * x);
        float limb = (1.0 - 0.6 * (1.0 - mu)) / (1.0 - 0.6 / 3.0);
        L += sun_toa() / (PI * rs * rs) * limb;
    }
    float rm = F.moon_color.w;
    vec3 md = F.moon_dir.xyz;
    float cm = dot(d, md);
    if (cm > cos(rm)) {
        // Point on the visible hemisphere of the moon under this ray, as a unit normal.
        vec3 off = (d - md * cm) / rm;           // offset in the disc plane, |off| <= 1
        vec3 n = normalize(off - md * sqrt(max(1.0 - dot(off, off), 0.0)));
        float lit = max(dot(n, F.sun_dir.xyz), 0.0);
        L += sun_toa() * F.atmo.z * 1.5 / PI * lit;
    }
    return L * transmittance(cam_r(), d.y);
}
