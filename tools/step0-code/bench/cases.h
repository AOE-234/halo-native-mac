// The case file make_cases.py writes, shared by the Mac and Windows runners.
#pragma once
#include <stdint.h>
typedef struct { char name[32]; uint64_t rva, arg[4], fill, calls, want_memory, want_x0, want_x0_high, insns; float start, unused; } bench_case;  // start: xmm0 begins at it, each next register 1/8 higher
typedef struct { uint64_t magic, cases, image, image_size, text, text_size, buffer, buffer_size, stack, stack_size, sp; } bench_head;
enum { FILLS = 5 };
static const uint64_t RETURN_TO = 0xB000000000ull;

static uint64_t digest(const uint64_t *p, uint64_t bytes) {
    uint64_t h = 0xCBF29CE484222325ull;
    for (uint64_t i = 0; i < bytes / 8; i++) h = (h ^ p[i]) * 0x100000001B3ull;
    return h;
}
static inline void stack_frame(uint64_t sp, uint64_t buffer) {  // return address, home space, arguments 5 to 8
    volatile uint64_t *s = (volatile uint64_t *)sp;
    s[0] = RETURN_TO; s[1] = s[2] = s[3] = s[4] = 0;
    s[5] = buffer + 4 * 0x20000; s[6] = 48; s[7] = buffer + 5 * 0x20000; s[8] = 48;
}
