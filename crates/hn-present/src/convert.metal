#include <metal_stdlib>
using namespace metal;

// The game's finished picture, dot for dot, into the screen's order of colours. Alpha becomes 1: what the game leaves
// there means nothing, and in the composited mode macOS would let black shine through.
vertex float4 hn_present_vs(uint id [[vertex_id]]) {
    return float4(id == 1 ? 3.0 : -1.0, id == 2 ? 3.0 : -1.0, 0.0, 1.0);
}

// `half` is enough: it holds every one of an 8-bit channel's 256 values closer than a hundredth of a step.
fragment half4 hn_present_fs(float4 at [[position]], texture2d<half, access::read> picture [[texture(0)]]) {
    return half4(picture.read(uint2(at.xy)).rgb, 1.0h);
}
