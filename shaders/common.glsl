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
    vec4 cloud;       // W5 front: s at the site (km, 1e4 none), unit vector toward the front x, z, hand-set cover
    vec4 cloud2;      // deck drift x, z (km), rain at the site (mm/h), wind speed at 2 m (m/s)
    vec4 planet;      // M2 planet view: 1 when on, the longest ray (m), ray offset per metre of distance,
                      // a level-0 tile's cell size (m)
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
// On-screen text (dev HUD): info = (cols, rows, scale, on), then characters, four to a word.
layout(std430, set = 0, binding = 26) readonly buffer Hud { uvec4 hud_info; uint hud_text[]; };

// Surface water near the player (G2, water.rs): a grid of cells, each (depth m, surface wetness 0-1).
// head[0] = south-west corner relative to the camera (x, z), cell size, cells per side;
// head[1] = rain (mm/h), time (s).
layout(std430, set = 0, binding = 27) readonly buffer Water { vec4 water_head[2]; vec4 water_cells[]; };
// Sky light on level ground for every height of the sun, per lux above the air (shaders/sky_irradiance.comp).
layout(set = 0, binding = 28, rgba32f) uniform image2D img_skyirr;

layout(push_constant) uniform PC { uvec4 a; uvec4 b; } pc;

const float PI = 3.14159265358979;
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

uint pcg(inout uint s) {
    s = s * 747796405u + 2891336453u;
    uint w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}
float rnd(inout uint s) { return float(pcg(s) >> 8) * (1.0 / 16777216.0); }
float max3(vec3 v) { return max(v.x, max(v.y, v.z)); }

// The planet view (M2): the whole planet is in the scene, the camera may be in space, and the
// frame is the local one at the player (x east, y up, z south). Rays reach across the planet, and
// a ray leaving a surface starts far enough off it for single precision at that distance.
bool planet_view() { return F.planet.x > 0.5; }
float ray_far() { return F.planet.y; }
// The cell size of the planet tile the last trace_surface hit (m), 0 for anything else. A tile's
// mesh has nothing smaller than its cells, and where two tiles of different detail overlap they
// differ by a fraction of a cell: a ray leaving a tile starts half a cell off it, clear of both.
float g_hit_cell = 0.0;
// The ground's elevation where the last trace_surface hit a planet tile (m, the tile's own samples).
float g_hit_elev = 0.0;
float ray_eps(vec3 p) { return max(max(2e-3, length(p) * F.planet.z), 0.5 * g_hit_cell); }

#include "sky.glsl"
#include "clouds.glsl"
#include "sand.glsl"

// Detail-level cross-fade (R3): where a near-field tile is in its level's fade band, the next
// coarser tile is in the scene too. The finer one has instance mask 0x01, the coarser 0x02, every
// other instance 0xff. Each pixel picks one of them for all its rays (render.comp sets this):
// 0xFD sees the finer, 0xFE the coarser. Accumulation over frames blends them smoothly.
uint g_mask = 0xFDu;
// Flags of the last surface trace_surface hit (instance table w).
uint g_hit_flags = 0u;

// Weight of the finer tile at camera-relative point p, for a hit whose instance flags are f:
// bit 2 marks a tile in its fade band, bits 8-15 its arrival ramp, bits 16-27 its level's radius
// in 1/16 m, bits 28-31 the band width in metres (renderer.rs).
float tile_fade(uint f, vec3 p) {
    float ramp = float((f >> 8) & 255u) / 255.0;
    // Bit 3: a planet tile, which fades over time only (globe.rs).
    if ((f & 8u) != 0u) return ramp;
    float radius = float((f >> 16) & 4095u) / 16.0;
    float band = float(f >> 28);
    return ramp * clamp((radius - length(p.xz)) / max(band, 1e-3), 0.0, 1.0);
}

bool visible(vec3 o, vec3 d, float tmax) {
    rayQueryEXT q;
    rayQueryInitializeEXT(q, tlas, gl_RayFlagsTerminateOnFirstHitEXT | gl_RayFlagsOpaqueEXT, g_mask, o, 1e-3, d, tmax);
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
    vec3 o = p + n * ray_eps(p);
    float r = cam_r();
    e_sun = vec3(0);
    float ndl = dot(n, F.sun_dir.xyz);
    if (ndl > 0.0 && F.sun_dir.w > 0.0 && visible(o, F.sun_dir.xyz, ray_far()))
        e_sun = sun_toa() * light_tr(p, F.sun_dir.xyz) * ndl * cloud_shadow(p, F.sun_dir.xyz);
    e_moon = vec3(0);
    float ndm = dot(n, F.moon_dir.xyz);
    if (ndm > 0.0 && F.moon_dir.w > 0.0 && visible(o, F.moon_dir.xyz, ray_far()))
        e_moon = moon_toa() * light_tr(p, F.moon_dir.xyz) * ndm * cloud_shadow(p, F.moon_dir.xyz);
    e_sky = vec3(0);
    for (uint i = 0u; i < sky_samples; i++) {
        vec3 d = cosine_dir(n, s);
        if (visible(o, d, 1e4)) e_sky += sky_over(p, d);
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

// A planet tile (globe.rs) holds a 130 x 130 grid of vertices; rays meet a mesh over every one,
// or every second, fourth or eighth (bits 5 and 6). Where a ray lands, the grid gives the normal
// and the elevation, so the light on the ground and the shoreline keep the tile's whole detail.
const int PLANET_EDGE = 130;
vec4 planet_shade(uvec4 inst, uint prim, vec2 bc) {
    int step_ = 1 << int((inst.w >> 5) & 3u);
    int n = (PLANET_EDGE - 2 + step_) / step_;
    int quad = int(prim >> 1);
    ivec2 q = ivec2(quad % n, quad / n);
    ivec2 c0 = min(q * step_, ivec2(PLANET_EDGE - 1));
    ivec2 c1 = min((q + 1) * step_, ivec2(PLANET_EDGE - 1));
    // Corners (a, c, b) and (b, c, d), as globe.rs indices() lays them.
    vec2 uv = (prim & 1u) == 0u ? vec2(bc.y, bc.x) : vec2(1.0 - bc.x, bc.x + bc.y);
    vec2 g = vec2(c0) + uv * vec2(c1 - c0);
    ivec2 i = clamp(ivec2(floor(g)), ivec2(0), ivec2(PLANET_EDGE - 2));
    vec2 f = clamp(g - vec2(i), 0.0, 1.0);
    uint b = inst.x + uint(i.y * PLANET_EDGE + i.x);
    return mix(mix(vertices[b].nrm, vertices[b + 1u].nrm, f.x),
               mix(vertices[b + uint(PLANET_EDGE)].nrm, vertices[b + uint(PLANET_EDGE) + 1u].nrm, f.x), f.y);
}

// The planet's ground around the walking game's site, by its slope: shrub-covered alluvium on the
// fans, bare rock from about 8 degrees up to full at 22. Colours are read off the reference photos
// (docs/references/desert-wash.md): shrubs and their shadows darken a fan seen from a few km, and
// distant bare slopes read grey. Beside the dressed ground (128 m from the site) the shrubs are
// real, so the fan starts at the pavement's own colour and reaches the distant one by 1 km.
const uint MAT_PAVEMENT = 6u;
vec3 site_albedo(vec3 p, vec3 n) {
    float slope = length(n.xz) / max(n.y, 1e-3);
    float rock = clamp((slope - 0.14) / 0.26, 0.0, 1.0);
    float far = clamp((length(p.xz + F.cam_world.xz) - 128.0) / 900.0, 0.0, 1.0);
    vec3 fan = mix(materials[MAT_PAVEMENT].rgb, vec3(0.13, 0.11, 0.085), far);
    return mix(fan, vec3(0.12, 0.105, 0.095), rock);
}

bool trace_surface(vec3 o, vec3 d, float tmin, float tmax, out float t, out vec3 n, out vec3 albedo) {
    rayQueryEXT q;
    rayQueryInitializeEXT(q, tlas, gl_RayFlagsOpaqueEXT, g_mask, o, tmin, d, tmax);
    while (rayQueryProceedEXT(q)) {}
    t = 0.0;
    n = vec3(0, 1, 0);
    albedo = vec3(0);
    if (rayQueryGetIntersectionTypeEXT(q, true) != gl_RayQueryCommittedIntersectionTriangleEXT) return false;
    t = rayQueryGetIntersectionTEXT(q, true);
    uvec4 inst = instances[rayQueryGetIntersectionInstanceCustomIndexEXT(q, true)];
    g_hit_flags = inst.w;
    // Bits 16 to 20 of a planet tile's flags: its level.
    g_hit_cell = (inst.w & 16u) != 0u ? F.planet.w * exp2(-float((inst.w >> 16) & 31u)) : 0.0;
    uint prim = uint(rayQueryGetIntersectionPrimitiveIndexEXT(q, true));
    vec2 bc = rayQueryGetIntersectionBarycentricsEXT(q, true);
    mat4x3 o2w = rayQueryGetIntersectionObjectToWorldEXT(q, true);
    uint i0 = indices[inst.y + prim * 3u], i1 = indices[inst.y + prim * 3u + 1u], i2 = indices[inst.y + prim * 3u + 2u];
    vec3 w = vec3(1.0 - bc.x - bc.y, bc.x, bc.y);
    if ((inst.w & 16u) != 0u) {
        // Land where the ground is above the sea, the level sea (the next material) where not.
        // A tile's skirt (the triangles after its grid's) is lit as the edge it hangs under.
        int pn = (PLANET_EDGE - 2 + (1 << int((inst.w >> 5) & 3u))) >> int((inst.w >> 5) & 3u);
        vec4 g = prim < uint(2 * pn * pn)
            ? planet_shade(inst, prim, bc)
            : vertices[inst.x + i0].nrm * w.x + vertices[inst.x + i1].nrm * w.y + vertices[inst.x + i2].nrm * w.z;
        n = normalize(mat3(o2w) * g.xyz);
        // The ground has one side. Where the grid's normal faces away from a ray that still met
        // the mesh (a crest, seen edge on), it is turned just far enough to face the ray.
        g_hit_elev = g.w;
        vec3 up_n = n;
        float away = dot(n, d);
        if (away > 0.0) n = normalize(n - d * (away + 1e-3));
        albedo = !planet_view() && g.w >= 0.0 ? site_albedo(o + d * t, up_n) : materials[inst.z + (g.w < 0.0 ? 1u : 0u)].rgb;
        return true;
    }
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
    vec3 o = p + n * ray_eps(p);
    float r = cam_r();
    vec3 e = vec3(F.stars_info.x * 0.5 * (1.0 + n.y)) * transmittance(r, 0.5);
    float ndl = dot(n, F.sun_dir.xyz);
    if (ndl > 0.0 && F.sun_dir.w > 0.0 && visible(o, F.sun_dir.xyz, ray_far()))
        e += sun_toa() * light_tr(p, F.sun_dir.xyz) * ndl * cloud_shadow(p, F.sun_dir.xyz);
    float ndm = dot(n, F.moon_dir.xyz);
    if (ndm > 0.0 && F.moon_dir.w > 0.0 && visible(o, F.moon_dir.xyz, ray_far()))
        e += moon_toa() * light_tr(p, F.moon_dir.xyz) * ndm * cloud_shadow(p, F.moon_dir.xyz);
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
    vec3 o = p + n * ray_eps(p);
    vec3 e = vec3(0);
    for (uint i = 0u; i < samples; i++) {
        vec3 d = cosine_dir(n, s);
        float t;
        vec3 n2, a2;
        if (trace_surface(o, d, 1e-3, 1e4, t, n2, a2)) {
            e += a2 / PI * direct_illuminance(o + d * t, n2);
        } else {
            e += sky_over(p, d);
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


// Filmic display curve (linear display light out) and sRGB encoding, used by the eye model.
vec3 aces(vec3 x) { return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0); }
vec3 srgb(vec3 c) { return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c)); }

#include "water.glsl"
#include "eye.glsl"
