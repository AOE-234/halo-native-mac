// From decanter's host/ole.c (MIT, see LICENSE and README.md), cut down to what the game imports.
#include <pthread.h>
#include "k32.h"
#include <errno.h>
#include <string.h>

static __thread int com_count, com_model;
static void co_init(y0_ctx* c, uint32_t flags) {
    int model = (flags & 2) ? 2 : 1;
    if (com_count && com_model != model) { RET(c, 0x80010106u); return; }
    com_model = model;
    RET(c, com_count++ ? 1 : 0);
}
static void h_CoInitializeEx(y0_ctx* c) { co_init(c, (uint32_t)c->rdx); }
static void h_CoUninitialize(y0_ctx* c) { if (com_count) com_count--; }
static void h_CoTaskMemAlloc(y0_ctx* c) { RET(c, hn_guest_alloc(c->rcx, 0)); }
static void h_CoTaskMemFree(y0_ctx* c) { hn_guest_free((void*)c->rcx); }
uint32_t hn_w32_sound_devices(y0_ctx* c, uint64_t iid, uint64_t* out); // sound_devices.rs
static void h_CoCreateInstance(y0_ctx* c) {
    const uint8_t* g = (const uint8_t*)c->rcx;
    uint64_t* out = (uint64_t*)ARG(c, 4);
    if (!out) { RET(c, 0x80004003u); return; }
    if (!g) { RET(c, 0x80070057u); return; }
    *out = 0;
    if (!com_count) { RET(c, 0x800401f0u); return; }
    // MMDeviceEnumerator, bcde0395-e52f-467c-8e3d-c4579291692e.
    static const uint8_t sound_devices[16] = { 0x95, 0x03, 0xde, 0xbc, 0x2f, 0xe5, 0x7c, 0x46, 0x8e, 0x3d, 0xc4, 0x57, 0x92, 0x91, 0x69, 0x2e };
    if (!memcmp(g, sound_devices, 16)) { RET(c, hn_w32_sound_devices(c, c->r9, out)); return; }
    // The sound devices above are the only class there is. For any other, "not registered" would be a made-up answer.
    y0_fatal("unfinished function ole32.dll!CoCreateInstance for class {%08x-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x}", *(const uint32_t*)g,
             *(const uint16_t*)(g + 4), *(const uint16_t*)(g + 6), g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]);
}

static void h_CoCreateGuid(y0_ctx* c) {
    uint8_t* g = (uint8_t*)c->rcx;
    if (!g) { RET(c, 0x80070057u); return; }
    arc4random_buf(g, 16);
    g[7] = (uint8_t)((g[7] & 0x0f) | 0x40);
    g[8] = (uint8_t)((g[8] & 0x3f) | 0x80);
    RET(c, 0);
}
static int hexv(uint16_t ch) { return ch >= '0' && ch <= '9' ? ch - '0' : ch >= 'a' && ch <= 'f' ? ch - 'a' + 10 : ch >= 'A' && ch <= 'F' ? ch - 'A' + 10 : -1; }
static int parse_guid(const uint16_t* s, uint8_t* g) {
    if (!s || s[0] != '{' || k32_wlen(s) != 38 || s[37] != '}') return 0;
    static const int pos[16] = { 1, 3, 5, 7, 10, 12, 15, 17, 20, 22, 25, 27, 29, 31, 33, 35 };
    if (s[9] != '-' || s[14] != '-' || s[19] != '-' || s[24] != '-') return 0;
    uint8_t b[16];
    for (int i = 0; i < 16; i++) {
        int a = hexv(s[pos[i]]), z = hexv(s[pos[i] + 1]);
        if (a < 0 || z < 0) return 0;
        b[i] = (uint8_t)(a << 4 | z);
    }
    uint32_t d1 = (uint32_t)b[0] << 24 | (uint32_t)b[1] << 16 | (uint32_t)b[2] << 8 | b[3];
    uint16_t d2 = (uint16_t)(b[4] << 8 | b[5]), d3 = (uint16_t)(b[6] << 8 | b[7]);
    memcpy(g, &d1, 4);
    memcpy(g + 4, &d2, 2);
    memcpy(g + 6, &d3, 2);
    memcpy(g + 8, b + 8, 8);
    return 1;
}
static void h_CLSIDFromString(y0_ctx* c) {
    if (!c->rdx) { RET(c, 0x80070057u); return; }
    if (!c->rcx) { memset((void*)c->rdx, 0, 16); RET(c, 0); return; }
    RET(c, parse_guid((const uint16_t*)c->rcx, (uint8_t*)c->rdx) ? 0 : 0x800401f3u);
}

static void release_iface(y0_ctx* c, uint64_t p) {
    if (!p) return;
    uint64_t fn = (*(uint64_t**)p)[2];
    uint64_t a[1] = { p };
    y0_guest_call(c, fn, 1, a);
}
static void h_PropVariantClear(y0_ctx* c) {
    uint8_t* v = (uint8_t*)c->rcx;
    if (!v) { RET(c, 0); return; }
    uint16_t vt = *(uint16_t*)v;
    uint64_t val = *(uint64_t*)(v + 8);
    if ((vt == 31 || vt == 30 || vt == 72) && val) hn_guest_free((void*)val);
    else if (vt == 8 && val) hn_guest_free((uint8_t*)val - 4);
    else if ((vt == 9 || vt == 13) && val) release_iface(c, val);
    memset(v, 0, 24);
    RET(c, 0);
}

// What the program offers the game. HN_EXPORT is in host.h.
HN_EXPORT(CoInitializeEx)
HN_EXPORT(CoUninitialize)
HN_EXPORT(CoTaskMemAlloc)
HN_EXPORT(CoTaskMemFree)
HN_EXPORT(CoCreateInstance)
HN_EXPORT(CoCreateGuid)
HN_EXPORT(CLSIDFromString)
HN_EXPORT(PropVariantClear)
