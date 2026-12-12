// G4 blowing sand: a thin saltation layer over the ground when the wind passes the threshold
// friction velocity (wind.rs). Concentration falls off with height (scale about 5 cm), is broken
// into streamers stretched along the wind and carried downwind at grain speed. Grains scatter the
// light that reaches the ground (sun with its shadow, and sky), forward-peaked like sand (HG g 0.6).
// F.wind = (toward x, toward z, near-ground mass concentration kg/m³, time s);
// F.sand = (grain speed m/s, layer scale height m, 0, 0).

const float SAND_SCALE_EXT = 5.66;      // 1/m per kg/m³ for 0.2 mm quartz grains (3 c / (2 rho d))
const vec3 SAND_ALBEDO = vec3(0.62, 0.52, 0.40);
const float SAND_G = 0.6;

float hg(float c, float g) {
    float g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * c, 1e-4), 1.5));
}

float sand_hash(vec3 p) {
    p = fract(p * 0.3183099 + vec3(0.71, 0.113, 0.419));
    p *= 17.0;
    return fract(p.x * p.y * p.z * (p.x + p.y + p.z));
}
float sand_noise(vec3 x) {
    vec3 i = floor(x), f = fract(x);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(mix(sand_hash(i), sand_hash(i + vec3(1, 0, 0)), f.x), mix(sand_hash(i + vec3(0, 1, 0)), sand_hash(i + vec3(1, 1, 0)), f.x), f.y),
               mix(mix(sand_hash(i + vec3(0, 0, 1)), sand_hash(i + vec3(1, 0, 1)), f.x), mix(sand_hash(i + vec3(0, 1, 1)), sand_hash(i + vec3(1, 1, 1)), f.x), f.y), f.z);
}

// Concentration (kg/m³) at a camera-relative point `p` that is `h` metres above the ground.
float sand_conc(vec3 p, float h) {
    vec2 w = F.wind.xy;
    vec2 xz = p.xz + F.cam_world.xz - w * F.sand.x * F.wind.w;
    float along = dot(xz, w), across = dot(xz, vec2(-w.y, w.x));
    float s = sand_noise(vec3(along / 3.0, across / 0.35, F.wind.w * 0.8)) * 0.65
            + sand_noise(vec3(along / 9.0, across / 1.5, F.wind.w * 0.3)) * 0.35;
    float streak = smoothstep(0.35, 0.8, s);
    return F.wind.z * streak * 2.0 * exp(-h / F.sand.y);
}

// Attenuate surface radiance seen along `dir` at distance `t` (surface normal n, lit by sun
// illuminance es and sky illuminance ek) and add the light the grains scatter toward the eye.
vec3 through_sand(vec3 L, vec3 dir, float t, vec3 n, vec3 es, vec3 ek) {
    if (F.wind.z <= 0.0) return L;
    float c = max(-dot(dir, n), 0.02);
    float top = 6.0 * F.sand.y;
    float seg = min(top / c, t);
    const int N = 8;
    float tau = 0.0;
    vec3 p_hit = dir * t;
    float dt = seg / float(N);
    for (int i = 0; i < N; i++) {
        float tt = t - (float(i) + 0.5) * dt;
        vec3 p = dir * tt;
        float h = dot(p - p_hit, n);
        tau += sand_conc(p, max(h, 0.0)) * SAND_SCALE_EXT * dt;
    }
    float T = exp(-tau);
    vec3 S = SAND_ALBEDO * (es * hg(dot(dir, F.sun_dir.xyz), SAND_G) + ek / (4.0 * PI));
    return L * T + S * (1.0 - T);
}
