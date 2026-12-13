// Shared bindings and lighting for every compute pass. Units: radiance and luminance in cd/m²
// (per linear-sRGB channel, normalised so luminance = Y), illuminance in lux. Positions are
// relative to the camera (P3).
#extension GL_EXT_ray_query : require

layout(set = 0, binding = 0) uniform accelerationStructureEXT tlas;
layout(set = 0, binding = 1, rgba32f) uniform image2D img_radiance;
layout(set = 0, binding = 2, r32f) uniform image2D img_depth;
layout(set = 0, binding = 3, rgba16f) uniform image2D img_normal;
layout(set = 0, binding = 4, rgba8) uniform image2D img_ldr;

struct Vertex { vec4 pos; vec4 nrm; };
layout(std430, set = 0, binding = 5) readonly buffer Vertices { Vertex vertices[]; };
layout(std430, set = 0, binding = 6) readonly buffer Indices { uint indices[]; };
// x: first vertex, y: first index, z: material, w: flags
layout(std430, set = 0, binding = 7) readonly buffer Instances { uvec4 instances[]; };
// rgb: albedo (linear), a: roughness. The normal image's w holds max(albedo) (-1 for sky).
layout(std430, set = 0, binding = 8) readonly buffer Materials { vec4 materials[]; };

layout(std140, set = 0, binding = 9) uniform Frame {
    vec4 cam_right;   // xyz right, w tan(fov_y / 2)
    vec4 cam_up;      // xyz up, w aspect
    vec4 cam_fwd;
    vec4 res;         // w, h, 1/w, 1/h
    vec4 sun_dir;     // xyz toward the sun, w illuminance above the atmosphere (lux)
    vec4 sun_color;   // rgb luminance-normalised, w angular radius (rad)
    vec4 moon_dir;    // xyz toward the moon, w illuminance above the atmosphere for its phase (lux)
    vec4 moon_color;  // rgb luminance-normalised, w angular radius (rad)
    uvec4 ints;       // frame index, tick, light count, sky samples per pixel
    vec4 eye;         // dt (s), neural tau brightening (s), neural tau darkening (s), 1 to settle the eye now
    vec4 view;        // view mode, exposure bias (EV), manual EV100, auto (1/0)
    vec4 prev_right;  // previous frame's camera basis, for motion vectors
    vec4 prev_up;
    vec4 prev_fwd;
    vec4 cam_delta;   // xyz: camera position now minus last frame (m)
    vec4 reference;   // xy: sub-pixel jitter, z: sample index (after a build: its sample count), w: 1 while accumulating
    vec4 atmo;        // camera altitude (km), airglow zenith luminance (cd/m²), moon geometric albedo, 1 to drop temporal history
    vec4 star_x;      // rows of the local-to-celestial rotation, for the stars
    vec4 star_y;
    vec4 star_z;
    vec4 stars_info;  // x: starlight on a horizontal surface above the air (lux), y: pixel angle (rad), z: brightest star (lux)
    vec4 eye2;        // cone pigment regeneration tau (s), rod tau (s), display white (cd/m²), photons per scotopic troland per pixel
    vec4 eye3;        // rod tint strength (0 grey, 1 full blue shift), glare on (1/0), low-light noise on (1/0), 0
    vec4 cam_world;   // camera position in the site frame (m), for world-anchored noise
    vec4 wind;        // toward x, toward z, near-ground sand concentration (kg/m³), time (s)
    vec4 sand;        // grain speed (m/s), saltation scale height (m)
} F;

struct Light { vec4 pos_radius; vec4 intensity; }; // intensity in candela per channel
layout(std430, set = 0, binding = 10) readonly buffer Lights { Light lights[]; };
// S10 eye state, carried from frame to frame (shaders/eye.glsl). Glare sources: 0 sun, 1 moon, 2.. lamps;
// glare[2i] = (direction from the eye, illuminance at the eye in lux, 0 if hidden), glare[2i+1] = colour.
const int GLARE_SOURCES = 10;
layout(std430, set = 0, binding = 11) buffer Eye {
    float adapted;     // cone (photopic) neural adaptation level, cd/m²
    float scene_avg;   // photopic log-average of the view plus veiling glare, cd/m²
    float rod_adapted; // rod (scotopic) neural adaptation level, scotopic cd/m²
    float scene_avg_s;
    uint skymax;       // brightest sky-view radiance this frame (float bits), for the darkness audit
    float cone_p;      // unbleached cone pigment fraction
    float rod_p;       // unbleached rod pigment (rhodopsin) fraction
    float pupil_mm;
    float cone_elev;   // log10 threshold elevation from bleaching beyond the steady state
    float rod_elev;
    float veil;        // veiling glare luminance at the centre of view, cd/m²
    float pad0;
    vec4 glare[2 * GLARE_SOURCES];
    vec4 white;        // daylight illuminant on a level surface, luminance 1 (rgb); w unused
} eye;
layout(std430, set = 0, binding = 12) buffer Probe { vec4 head[3]; vec4 points[64]; vec4 normals[64]; vec4 results[64]; } probe;
layout(std430, set = 0, binding = 13) buffer Capture { uint cap[]; };
// T3 measurement kernels: histogram bins, then one partial vector per 8x8 workgroup.
layout(std430, set = 0, binding = 14) buffer KOut { uint kbins[4096]; vec4 kpartial[]; };
layout(set = 0, binding = 15, rgba32f) uniform image2D img_history;   // last frame's radiance (only during kernel runs)
layout(set = 0, binding = 16, rgba16f) uniform image2D img_motion;    // xy: pixels moved since last frame, z: 1 if valid
layout(set = 0, binding = 17, rgba32f) uniform image2D img_reference; // accumulated supersampled radiance
layout(set = 0, binding = 18, rgba32f) uniform image2D img_kernel;    // free output image for kernels
// Atmosphere LUTs (shaders/sky.glsl) and the save's stars, bucketed by cube cell in the celestial frame.
layout(set = 0, binding = 19, rgba32f) uniform image2D img_transmittance;
layout(set = 0, binding = 20, rgba32f) uniform image2D img_multiscatter;
layout(set = 0, binding = 21, rgba32f) uniform image2D img_skyview;
struct Star { vec4 dir_lux; vec4 color; };
layout(std430, set = 0, binding = 22) readonly buffer Stars { Star stars[]; };
// 6*16*16 + 1 offsets into this same array, then the star indices of each cell.
layout(std430, set = 0, binding = 23) readonly buffer StarCells { uint star_cells[]; };
// Temporal accumulation (R2): radiance and sample count, and the geometry it was gathered on
// (normal, view distance), in two pairs swapped each frame by the frame index's parity.
layout(set = 0, binding = 24, rgba32f) uniform image2D img_accum[2];
layout(set = 0, binding = 25, rgba32f) uniform image2D img_geo[2];

layout(push_constant) uniform PC { uvec4 a; uvec4 b; } pc;

const float PI = 3.14159265358979;
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

uint pcg(inout uint s) {
    s = s * 747796405u + 2891336453u;
    uint w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}
float rnd(inout uint s) { return float(pcg(s) >> 8) * (1.0 / 16777216.0); }

#include "sky.glsl"
#include "sand.glsl"

bool visible(vec3 o, vec3 d, float tmax) {
    rayQueryEXT q;
    rayQueryInitializeEXT(q, tlas, gl_RayFlagsTerminateOnFirstHitEXT | gl_RayFlagsOpaqueEXT, 0xff, o, 1e-3, d, tmax);
    while (rayQueryProceedEXT(q)) {}
    return rayQueryGetIntersectionTypeEXT(q, true) == gl_RayQueryCommittedIntersectionNoneEXT;
}

vec3 cosine_dir(vec3 n, inout uint s) {
    float u = rnd(s), v = rnd(s);
    float r = sqrt(u), phi = 2.0 * PI * v;
    vec3 t = normalize(abs(n.y) < 0.99 ? cross(n, vec3(0, 1, 0)) : cross(n, vec3(1, 0, 0)));
    vec3 b = cross(n, t);
    return normalize(t * (r * cos(phi)) + b * (r * sin(phi)) + n * sqrt(max(0.0, 1.0 - u)));
}

// Illuminance on a surface at p with normal n, split by source. Only registered sources light
// the world (I5): sun, sky (scattered sun and moon light, airglow, stars), lamps and the moon.
// No ambient term. The sun and moon are dimmed by the air between them and the camera.
void illuminance(vec3 p, vec3 n, inout uint s, uint sky_samples, out vec3 e_sun, out vec3 e_sky, out vec3 e_lamp, out vec3 e_moon) {
    vec3 o = p + n * 2e-3;
    float r = cam_r();
    e_sun = vec3(0);
    float ndl = dot(n, F.sun_dir.xyz);
    if (ndl > 0.0 && F.sun_dir.w > 0.0 && visible(o, F.sun_dir.xyz, 1e5))
        e_sun = sun_toa() * transmittance(r, F.sun_dir.y) * ndl;
    e_moon = vec3(0);
    float ndm = dot(n, F.moon_dir.xyz);
    if (ndm > 0.0 && F.moon_dir.w > 0.0 && visible(o, F.moon_dir.xyz, 1e5))
        e_moon = moon_toa() * transmittance(r, F.moon_dir.y) * ndm;
    e_sky = vec3(0);
    for (uint i = 0u; i < sky_samples; i++) {
        vec3 d = cosine_dir(n, s);
        if (visible(o, d, 1e4)) e_sky += sky_radiance(d);
    }
    if (sky_samples > 0u) e_sky *= PI / float(sky_samples);
    // Starlight is too sparse to sample; it arrives like a uniform sky, scaled by how much of the
    // upper hemisphere the surface faces. Occlusion is ignored: it is under a ten-thousandth of a lux.
    e_sky += vec3(F.stars_info.x * 0.5 * (1.0 + n.y)) * transmittance(r, 0.5);
    e_lamp = vec3(0);
    for (uint i = 0u; i < F.ints.z; i++) {
        vec3 to = lights[i].pos_radius.xyz - p;
        float d2 = dot(to, to);
        vec3 l = to * inversesqrt(d2);
        float c = dot(n, l);
        if (c > 0.0 && visible(o, l, sqrt(d2) - lights[i].pos_radius.w))
            e_lamp += lights[i].intensity.rgb * c / d2;
    }
}

// Closest surface along a ray: distance, shading normal (facing the ray) and albedo.
// A ground vertex's albedo: its own (near-field clasts, packed in pos.w, see nearfield.rs) or its
// material's.
vec3 vertex_albedo(Vertex v) {
    if (v.pos.w < 0.0) {
        uint q = uint(-v.pos.w - 1.0);
        vec3 c = vec3(float(q & 255u), float((q >> 8) & 255u), float((q >> 16) & 255u)) / 255.0;
        return c * c;
    }
    return materials[uint(v.nrm.w)].rgb;
}

// Set by trace_surface for a near-field tile hit: the interpolated signed distance to a clast
// outline (m, negative inside a stone). 1e9 for any other surface.
float g_edge = 1e9;

bool trace_surface(vec3 o, vec3 d, float tmin, float tmax, out float t, out vec3 n, out vec3 albedo) {
    g_edge = 1e9;
    rayQueryEXT q;
    rayQueryInitializeEXT(q, tlas, gl_RayFlagsOpaqueEXT, 0xff, o, tmin, d, tmax);
    while (rayQueryProceedEXT(q)) {}
    t = 0.0;
    n = vec3(0, 1, 0);
    albedo = vec3(0);
    if (rayQueryGetIntersectionTypeEXT(q, true) != gl_RayQueryCommittedIntersectionTriangleEXT) return false;
    t = rayQueryGetIntersectionTEXT(q, true);
    uvec4 inst = instances[rayQueryGetIntersectionInstanceCustomIndexEXT(q, true)];
    uint prim = uint(rayQueryGetIntersectionPrimitiveIndexEXT(q, true));
    vec2 bc = rayQueryGetIntersectionBarycentricsEXT(q, true);
    mat4x3 o2w = rayQueryGetIntersectionObjectToWorldEXT(q, true);
    uint i0 = indices[inst.y + prim * 3u], i1 = indices[inst.y + prim * 3u + 1u], i2 = indices[inst.y + prim * 3u + 2u];
    vec3 w = vec3(1.0 - bc.x - bc.y, bc.x, bc.y);
    vec3 no = vertices[inst.x + i0].nrm.xyz * w.x + vertices[inst.x + i1].nrm.xyz * w.y + vertices[inst.x + i2].nrm.xyz * w.z;
    n = normalize(mat3(o2w) * no);
    if (dot(n, d) > 0.0) n = -n;
    albedo = materials[inst.z].rgb;
    if ((inst.w & 1u) != 0u) {
        // Per-vertex material (the dressed ground): blend the three corners' albedos.
        Vertex v0 = vertices[inst.x + i0], v1 = vertices[inst.x + i1], v2 = vertices[inst.x + i2];
        vec3 a0 = vertex_albedo(v0), a1 = vertex_albedo(v1), a2 = vertex_albedo(v2);
        albedo = a0 * w.x + a1 * w.y + a2 * w.z;
        if ((inst.w & 2u) != 0u) {
            // Near-field tile: where a clast outline crosses the triangle, the interpolated edge
            // distance decides the side, and that side takes the colour of its own corners only.
            vec3 e = vec3(v0.nrm.w, v1.nrm.w, v2.nrm.w);
            g_edge = dot(e, w);
            bvec3 in_c = lessThan(e, vec3(0.0));
            if (any(in_c) && !all(in_c)) {
                vec3 k = dot(e, w) < 0.0 ? vec3(in_c) * w : vec3(not(in_c)) * w;
                k = max(k, vec3(1e-6)) * (dot(e, w) < 0.0 ? vec3(in_c) : vec3(not(in_c)));
                albedo = (a0 * k.x + a1 * k.y + a2 * k.z) / max(k.x + k.y + k.z, 1e-6);
            }
        }
    }
    return true;
}

// Direct illuminance from the sun, moon, lamps and stars only (no sky dome): what lights a surface
// that a bounce ray finds.
vec3 direct_illuminance(vec3 p, vec3 n) {
    vec3 o = p + n * 2e-3;
    float r = cam_r();
    vec3 e = vec3(F.stars_info.x * 0.5 * (1.0 + n.y)) * transmittance(r, 0.5);
    float ndl = dot(n, F.sun_dir.xyz);
    if (ndl > 0.0 && F.sun_dir.w > 0.0 && visible(o, F.sun_dir.xyz, 1e5))
        e += sun_toa() * transmittance(r, F.sun_dir.y) * ndl;
    float ndm = dot(n, F.moon_dir.xyz);
    if (ndm > 0.0 && F.moon_dir.w > 0.0 && visible(o, F.moon_dir.xyz, 1e5))
        e += moon_toa() * transmittance(r, F.moon_dir.y) * ndm;
    for (uint i = 0u; i < F.ints.z; i++) {
        vec3 to = lights[i].pos_radius.xyz - p;
        float d2 = dot(to, to);
        vec3 l = to * inversesqrt(d2);
        float c = dot(n, l);
        if (c > 0.0 && visible(o, l, sqrt(d2) - lights[i].pos_radius.w))
            e += lights[i].intensity.rgb * c / d2;
    }
    return e;
}

// Indirect illuminance at p: the sky dome where a cosine-weighted ray escapes, and where it meets a
// surface, the light that surface reflects (one bounce of sun, moon, lamps and stars; R2). Light
// still comes only from registered sources (I5): this is their light arriving a second way.
vec3 indirect_illuminance(vec3 p, vec3 n, inout uint s, uint samples) {
    vec3 o = p + n * 2e-3;
    vec3 e = vec3(0);
    for (uint i = 0u; i < samples; i++) {
        vec3 d = cosine_dir(n, s);
        float t;
        vec3 n2, a2;
        if (trace_surface(o, d, 1e-3, 1e4, t, n2, a2)) {
            e += a2 / PI * direct_illuminance(o + d * t, n2);
        } else {
            e += sky_radiance(d);
        }
    }
    return samples > 0u ? e * (PI / float(samples)) : e;
}

// Camera ray through a (possibly fractional) pixel position.
vec3 camera_ray(vec2 pixel) {
    vec2 uv = pixel * F.res.zw * 2.0 - 1.0;
    float th = F.cam_right.w;
    return normalize(F.cam_fwd.xyz + uv.x * th * F.cam_up.w * F.cam_right.xyz - uv.y * th * F.cam_up.xyz);
}

float halton(uint i, uint b) {
    float f = 1.0, r = 0.0;
    while (i > 0u) {
        f /= float(b);
        r += f * float(i % b);
        i /= b;
    }
    return r;
}

// This frame's sub-pixel sample offset (R2): Roberts' R2 sequence, which never repeats, so the
// history averages over ever more positions (a 16-frame Halton cycle left thin shadows and stems
// with a fixed coverage error). The reference uses its own Halton points.
vec2 frame_jitter() {
    if (F.reference.w > 0.5) return F.reference.xy;
    float k = float(F.ints.x % 65536u);
    return fract(0.5 + k * vec2(0.7548776662466927, 0.5698402909980532)) - 0.5;
}

// Where a camera-relative point (or a direction, when dir_only) was on screen last frame.
vec2 previous_pixel(vec3 p, bool dir_only) {
    vec3 q = dir_only ? p : p + F.cam_delta.xyz;
    float z = dot(q, F.prev_fwd.xyz);
    float th = F.cam_right.w;
    vec2 uv = vec2(dot(q, F.prev_right.xyz) / (z * th * F.cam_up.w), -dot(q, F.prev_up.xyz) / (z * th));
    return (uv * 0.5 + 0.5) * F.res.xy;
}

float max3(vec3 v) { return max(v.x, max(v.y, v.z)); }

// Filmic display curve (linear display light out) and sRGB encoding, used by the eye model.
vec3 aces(vec3 x) { return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0); }
vec3 srgb(vec3 c) { return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c)); }

#include "eye.glsl"

// Surface detail below the near-field vertex grid (5 mm): sand grains and granules between the
// stones, pits and crystals on stone faces, at 6 down to 0.75 mm. It is the same relief the micro
// function would give at finer spacing, carried as a normal and albedo perturbation where a
// triangle can't hold it (decision 0014). World-anchored and deterministic. Each octave fades out
// as it nears the pixel footprint, so it never aliases into shimmer.
float detail_hash(ivec2 c, uint k) {
    uint h = uint(c.x) * 0x8da6b343u ^ uint(c.y) * 0xd8163841u ^ k * 0xcb1ab31fu;
    h ^= h >> 16; h *= 0x7feb352du; h ^= h >> 15; h *= 0x846ca68bu; h ^= h >> 16;
    return float(h) * (1.0 / 4294967296.0);
}
// Value noise in [-0.5, 0.5] and its gradient, smooth (quintic) between lattice points.
vec3 detail_noise(vec2 p, uint k) {
    ivec2 i = ivec2(floor(p));
    vec2 f = p - floor(p);
    vec2 u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    vec2 du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    float a = detail_hash(i, k), b = detail_hash(i + ivec2(1, 0), k);
    float c = detail_hash(i + ivec2(0, 1), k), d = detail_hash(i + ivec2(1, 1), k);
    float v = a + (b - a) * u.x + (c - a) * u.y + (a - b - c + d) * u.x * u.y;
    vec2 g = du * vec2(b - a + (a - b - c + d) * u.y, c - a + (a - b - c + d) * u.x);
    return vec3(v - 0.5, g);
}
void surface_detail(vec3 pw, float footprint, inout vec3 n, inout vec3 albedo) {
    if (g_edge > 1e8) return;
    bool stone = g_edge < 0.0;
    // Slope of the relief: sand grains are rounder and steeper than weathered stone faces.
    float slope = stone ? 0.35 : 0.6;
    vec2 grad = vec2(0.0);
    float tone = 0.0, wsum = 0.0;
    float lambda = 0.006;
    for (uint o = 0u; o < 4u; o++) {
        float fade = clamp(lambda / (4.0 * footprint) - 1.0, 0.0, 1.0);
        if (fade > 0.0) {
            vec3 nz = detail_noise(pw.xz / lambda, o + (stone ? 16u : 0u));
            // Height amplitude lambda * slope: the gradient is then about slope, whatever the scale.
            grad += fade * slope * nz.yz;
            // Grain-to-grain colour: each grain its own lightness.
            float cell = detail_hash(ivec2(floor(pw.xz / lambda)), o + 32u) - 0.5;
            tone += fade * cell;
            wsum += fade;
        }
        lambda *= 0.5;
    }
    n = normalize(n - vec3(grad.x, 0.0, grad.y));
    albedo *= 1.0 + (stone ? 0.3 : 0.5) * tone / max(1.0, wsum * 0.5);
}
