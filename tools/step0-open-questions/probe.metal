#include <metal_stdlib>
using namespace metal;
// SALT makes every run's shaders new, so Metal's own cache cannot answer for the archive.
struct V { float4 p [[position]]; float2 uv; };
vertex V vs(uint i [[vertex_id]]) {
    float2 uv = float2((i << 1) & 2, i & 2);
    return { float4(uv * 2 - 1, 0, 1), uv * SALT };
}
fragment float4 fs(V v [[stage_in]]) {
    float4 c = float4(v.uv, SALT, 1);
    for (int i = 0; i < 24; i++) c = fract(sin(c.yzwx * (12.9898 + i * SALT)) * 43758.5453);
    return c;
}
