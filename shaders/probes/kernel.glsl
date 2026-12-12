// Shared scaffolding for T3 measurement kernels (shaders/probes/*.comp). A kernel runs once per
// frame over the whole image in 8x8 workgroups. Every invocation, inside the image or not, must
// reach kreduce(a, b): the two vectors are summed over the group and written as the group's
// partials, which the game sums over the image and over the run's frames. kbin() adds to a
// 4095-bin histogram; bin 4095 is free for a kernel's own use (for example atomicMax of float bits).
// Parameters arrive as eight floats in the push constants (kparam).
#include "common.glsl"
layout(local_size_x = 8, local_size_y = 8) in;

shared vec4 kred_a[64];
shared vec4 kred_b[64];

float kparam(uint i) { return uintBitsToFloat(i < 4u ? pc.a[i] : pc.b[i - 4u]); }
bool kinside(ivec2 p) { return p.x >= 0 && p.y >= 0 && p.x < int(F.res.x) && p.y < int(F.res.y); }
void kbin(float v, float per_bin_inv) { atomicAdd(kbins[uint(clamp(v * per_bin_inv, 0.0, 4094.0))], 1u); }

void kreduce(vec4 a, vec4 b) {
    uint i = gl_LocalInvocationIndex;
    kred_a[i] = a;
    kred_b[i] = b;
    barrier();
    for (uint s = 32u; s > 0u; s >>= 1u) {
        if (i < s) {
            kred_a[i] += kred_a[i + s];
            kred_b[i] += kred_b[i + s];
        }
        barrier();
    }
    if (i == 0u) {
        uint g = gl_WorkGroupID.y * gl_NumWorkGroups.x + gl_WorkGroupID.x;
        kpartial[g * 2u] = kred_a[0];
        kpartial[g * 2u + 1u] = kred_b[0];
    }
}

// Bilinear fetch of last frame's radiance at a fractional pixel position.
vec3 history_at(vec2 pos) {
    vec2 f = pos - 0.5;
    ivec2 i = ivec2(floor(f));
    vec2 t = f - vec2(i);
    ivec2 hi = ivec2(F.res.xy) - 1;
    vec3 a = imageLoad(img_history, clamp(i, ivec2(0), hi)).rgb;
    vec3 b = imageLoad(img_history, clamp(i + ivec2(1, 0), ivec2(0), hi)).rgb;
    vec3 c = imageLoad(img_history, clamp(i + ivec2(0, 1), ivec2(0), hi)).rgb;
    vec3 d = imageLoad(img_history, clamp(i + ivec2(1, 1), ivec2(0), hi)).rgb;
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}
