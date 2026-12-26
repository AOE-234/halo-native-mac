// The game's checkerboards in the stencil plane, all in one draw (`stamps.rs`).
#include <metal_stdlib>
using namespace metal;

struct Stamp {
    /// Squares of 2^`shift` pixels.
    uint shift;
    /// 0: every second row of squares. Otherwise a checkerboard.
    uint checkers;
    /// The bits that are written, and what goes there.
    uint bits;
    uint value;
};
struct Stamps {
    /// What the plane was cleared to.
    uint start;
    uint count;
    Stamp all[8];
};

vertex float4 stamps_vertex(uint n [[vertex_id]]) {
    return float4(n == 1 ? 3 : -1, n == 2 ? 3 : -1, 0, 1);
}

struct Out {
    uint stencil [[stencil]];
};

fragment Out stamps_pixel(float4 at [[position]], constant Stamps &s [[buffer(0)]]) {
    uint2 pixel = uint2(at.xy);
    uint v = s.start;
    for (uint i = 0; i < s.count; i++) {
        constant Stamp &t = s.all[i];
        uint2 odd = pixel >> t.shift & 1;
        bool hit = t.checkers ? odd.x != odd.y : odd.y != 0;
        v = hit ? (v & ~t.bits) | (t.value & t.bits) : v;
    }
    return {v};
}
