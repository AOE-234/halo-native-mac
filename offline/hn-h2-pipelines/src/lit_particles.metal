// Halo 2's lit smoke, steps 2 and 3 (crates/hn-shaders/src/lit_particles.rs). Compiled offline only.
// Our own code for what the hull shader 956c098a and the domain shaders 82c5f4ab and 7055c800 compute.
// Constant buffers, textures and samplers arrive as they do for the converted shaders: tables at 29 and 30.
//
// Both kernels go by a thread's place in the whole grid alone, so whoever starts them chooses the threadgroup. A GPU of
// Apple's runs 32 threads in step and never fills up with a second group: groups of 8 leave it three quarters empty, and
// 75 needs three rounds of 32. Full ones: `dispatchThreads(8 x copies)` in groups of 8 x 4, and
// `dispatchThreads(75 * patches)` in groups of 64.
#include <metal_stdlib>
using namespace metal;

constant uint SHAPE = 8;

#ifdef CAPTURE
// Step 1, compiled once for each of the game's two vertex shaders, whose converted code is linked in (lit.rs).
struct Table { constant uint4 *constants; };
extern "C" void game_vertex(constant uint *vertices, uint base, uint number, device uint *out, uint copy, uint first,
    constant Table *tables);
kernel void CAPTURE(constant uint &first [[buffer(0)]], constant uint *vertices [[buffer(16)]],
    device uint *out [[buffer(20)]], constant Table *tables [[buffer(29)]],
    uint2 at [[thread_position_in_grid]]) {
    game_vertex(vertices, 0, at.x, out + 7 * 4 * SHAPE * at.y, first + at.y, first, tables);
}
#else
constant uint POINTS = 75, CORNERS = 363;
struct Vertex { float4 color, uv, more, extinction, scatter, light, world; };
// `flags`: WIDE, the numbers have 32 bits. COUNTS, the four words before `parts` are the arguments of an indirect draw:
// the first starts as 0 and becomes the corners of the most finely cut triangle, so that no draw needs all 363.
struct Args { uint per_copy, projects, flags; };
constant uint WIDE = 1, COUNTS = 2;
// Slots 0 and 1 of the domain shader.
struct Constants { constant float4 *view, *lights; };
struct Resources {
    texture2d<uint> mask; ulong mask_more;
    texture2d<float> shadows; ulong shadows_more;
    sampler smp, smp_plain; ulong bias;
};

float3 brightness(constant float4 *l, float3 at) {
    float3 to = l[0].xyz - at * l[0].w;
    float square = dot(to, to), near = square * l[0].w;
    float fade = saturate(1 - near * near * l[4].x);
    float cone = saturate(dot(-(to * rsqrt(square)), l[2].xyz) * l[2].w + l[1].w);
    return l[1].xyz * (cone * cone * (fade * fade / (near + 1)));
}

// 1 if light number `n` reaches the corner `at`. Without a map that holds the corner, the last one tried decides with
// the numbers that follow it, as in the original.
float reaches(constant float4 *c, uint n, int maps, float3 at, texture2d<float> shadows, sampler smp) {
    float4 p = float4(at, 1);
    float3 q = 0;
    int k = 0;
    for (; k < maps; k++) {
        constant float4 *row = c + 8 + 24 * n + 4 * k;
        float w = dot(p, row[3]);
        q = float3(dot(p, row[0]), dot(p, row[1]), dot(p, row[2])) / w;
        float2 fit = c[200 + 6 * n + k].xy;
        if (all(fit.x < q.xy) && all(q.xy < fit.y) && 0 < q.z && q.z < 0.99999f) break;
    }
    float4 place = c[296 + 6 * n + k];
    return q.z >= shadows.sample(smp, q.xy * place.xy + place.zw, level(0)).x ? 1 : 0;
}

kernel void h2_lit_expand(constant Args &args [[buffer(0)]], device const Vertex *corners [[buffer(1)]],
    device const ushort *indices [[buffer(2)]], constant float4 *points [[buffer(3)]],
    device Vertex *out [[buffer(4)]], device uint *parts [[buffer(5)]],
    constant Constants &constants [[buffer(29)]], constant Resources &r [[buffer(30)]],
    uint at_grid [[thread_position_in_grid]]) {
    uint patch = at_grid / POINTS, point = at_grid % POINTS;
    device const Vertex *shape = corners + patch / args.per_copy * SHAPE;
    uint3 number = 3 * (patch % args.per_copy) + uint3(0, 1, 2);
    for (uint i = 0; i < 3; i++)
        number[i] = args.flags & WIDE ? ((device const uint *)indices)[number[i]] : indices[number[i]];
    number = min(number, SHAPE - 1);
    device const Vertex &a = shape[number.x], &b = shape[number.y], &c = shape[number.z];
    // Direct3D's min gives the other number for one that is none.
    float asked = isnan(a.more.x) ? 9 : min(9.f, a.more.x);
    uint n = asked > 0 ? uint(ceil(asked)) : 0;
    if (point == 0) {
        parts[patch] = n;
        // Cut into n parts a side: 1, 6, 13, 24, 37, 54, 73, 96 or 121 triangles.
        if (args.flags & COUNTS)
            atomic_fetch_max_explicit((device atomic_uint *)(parts - 4), 3 * (3 * n * n / 2), memory_order_relaxed);
    }
    float3 at = points[n * POINTS + point].xyz;
    if (n == 0 || all(at == 0)) return;

    #define MIX(f) (a.f * at.x + b.f * at.y + c.f * at.z)
    constant float4 *view = constants.view, *lights = constants.lights;
    float3 world = MIX(world).xyz;
    Vertex v;
    v.color = a.color;
    v.uv = MIX(uv);
    v.more = MIX(more);
    v.extinction = MIX(extinction);
    v.scatter = MIX(scatter);
    float4 clip = float4(world, 1);
    float2 screen = world.xy;
    if (args.projects) {
        float4 p = float4(world - view[1].xyz, 1);
        clip = float4(dot(p, view[2]), dot(p, view[3]), dot(p, view[4]), dot(p, view[5]));
        screen = clip.xy / clip.w;
    }
    v.world = clip;
    v.more.x = clip.w;

    float3 light = 0;
    int2 cell = int2(float2((screen.x + 1) * view[0].x * 0.5f, (1 - (screen.y + 1) * 0.5f) * view[0].y));
    if (all(cell >= 0) && all(cell < int2(r.mask.get_width(), r.mask.get_height()))) {
        uint4 m = r.mask.read(uint2(cell));
        for (uint left = m.z << 24 | m.y << 16 | m.x << 8 | m.w; left; left &= left - 1)
            light += brightness(lights + 385 + 5 * ctz(left), world);
    }
    float3 block = floor(world * 5), inside = (world - block * 0.2f) * 5;
    int shadowed = int(lights[344].x);
    for (int i = 0; i < shadowed; i++) {
        int maps = int(lights[i].x);
        float2 deep;
        for (uint z = 0; z < 2; z++) {
            float2 row;
            for (uint y = 0; y < 2; y++) {
                float2 one;
                for (uint x = 0; x < 2; x++)
                    one[x] = reaches(lights, i, maps, (block + float3(x, y, z)) * 0.2f, r.shadows, r.smp);
                row[y] = mix(one.x, one.y, inside.x);
            }
            deep[z] = mix(row.x, row.y, inside.y);
        }
        light += brightness(lights + 345 + 5 * i, world) * mix(deep.x, deep.y, inside.z);
    }
    v.light = float4(light + a.light.xyz, 0);
    out[patch * POINTS + point] = v;
}

struct Drawn {
    float4 at [[position]];
    float4 color [[user(reg1_0)]], uv [[user(reg2_0)]], more [[user(reg3_0)]], extinction [[user(reg4_0)]],
        scatter [[user(reg5_0)]], light [[user(reg6_0)]];
};
vertex Drawn h2_lit_draw(device const Vertex *points [[buffer(0)]], device const uint *parts [[buffer(1)]],
    device const ushort *corners [[buffer(2)]], uint corner [[vertex_id]], uint patch [[instance_id]]) {
    uint point = corners[parts[patch] * CORNERS + corner];
    // Past the last triangle: all three corners in one place outside the picture.
    if (point >= POINTS) return {float4(2, 2, 2, 1), 0, 0, 0, 0, 0, 0};
    device const Vertex &v = points[patch * POINTS + point];
    return {v.world, v.color, v.uv, v.more, v.extinction, v.scatter, v.light};
}
#endif
