#include <metal_stdlib>
using namespace metal;

// Every frame differs from its neighbours in three ways: a sliding bar, the frame number in
// decimal, and the same number as 32 black/white blocks that a program can read back.
vertex float4 vs(uint id [[vertex_id]]) {
    return float4(id == 1 ? 3.0 : -1.0, id == 2 ? 3.0 : -1.0, 0.0, 1.0);
}

constant ushort DIGITS[10] = {0x7B6F, 0x2C97, 0x73E7, 0x73CF, 0x5BC9, 0x79CF, 0x79EF, 0x7249, 0x7BEF, 0x7BCF};

fragment float4 fs(float4 pos [[position]], constant uint &frame [[buffer(0)]]) {
    uint2 p = uint2(pos.xy);
    // 32 blocks of 64 x 64 at the top left, lowest bit first.
    if (p.y < 64 && p.x < 32 * 64) {
        return float4(float3((frame >> (p.x / 64)) & 1u), 1.0);
    }
    // Eight decimal digits, 3 x 5 cells of 24 pixels.
    if (p.y >= 128 && p.y < 128 + 5 * 24 && p.x < 8 * 96) {
        uint cell = (p.x % 96) / 24;
        uint row = (p.y - 128) / 24;
        uint value = frame;
        for (uint i = p.x / 96; i < 7; ++i) value /= 10;
        bool on = cell < 3 && ((DIGITS[value % 10] >> (14 - (row * 3 + cell))) & 1u);
        return float4(float3(on ? 0.9 : 0.05), 1.0);
    }
    // One of 120 cells lit along the bottom: a slow-motion camera can see a skipped refresh here.
    if (p.y >= 2160 - 64) {
        return float4(float3(p.x / 32 == frame % 120 ? 0.9 : 0.05), 1.0);
    }
    uint x = (p.x + 3840 - (frame * 16) % 3840) % 3840;
    float bar = x < 96 ? 0.8 : 0.0;
    float grid = ((p.x + frame * 4) / 120 + p.y / 120) & 1u ? 0.16 : 0.10;
    return float4(max(bar, grid), max(bar * 0.8, grid), max(bar * 0.3, grid * 1.4), 1.0);
}
