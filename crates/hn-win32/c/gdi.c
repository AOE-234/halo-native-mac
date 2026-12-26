// From decanter's host/gdi.c (MIT, see LICENSE and README.md), cut down to what the game imports.
#include "k32.h"
#include <CoreText/CoreText.h>
#include <CoreGraphics/CoreGraphics.h>
#include <string.h>
#include <strings.h>
#include <math.h>
#include <limits.h>
#pragma clang diagnostic ignored "-Wdeprecated-declarations"

// user32's GetSystemMetrics (user32.rs).
int hn_w32_system_metric(int index);

enum { G_FREE, G_PEN = 1, G_BRUSH = 2, G_DC = 3, G_PAL = 5, G_FONT = 6, G_BITMAP = 7, G_REGION = 8, G_MEMDC = 10 };
#define CLR_INVALID 0xffffffffu

typedef struct font_real {
    CTFontRef ct;
    int ppem, ascent, descent, ext_lead, ave, maxw, weight, upem, fixed, family;
    const uint8_t* hdmx;
    CFDataRef hdmx_data;
    int hdmx_rec, hdmx_size, hdmx_ppem;
} font_real;

typedef struct gobj {
    int type, stock, deleted, refs;
    uint32_t color, style, hatch;
    int width;
    int w, h, bpp, stride, topdown, dib, mono;
    uint8_t* bits;
    uint32_t masks[3];
    uint32_t pal[256];
    int npal;
    uint16_t lf[46];
    font_real* fr;
    int32_t rgn[4], rrx, rry;
    struct dcstate {
        uint32_t bitmap, brush, pen, font, pal;
        uint32_t text, bk, dc_brush, dc_pen;
        int bkmode, align, stretch, rop2, mapmode;
        int32_t px, py, vx, vy, wx, wy;
    } s, saved[16];
    int nsaved;
    uint64_t hwnd;
    int is_screen, released;
} gobj;

static gobj* objs[16384];
static pthread_mutex_t g_lk = PTHREAD_MUTEX_INITIALIZER;
static uint32_t stock_h[20];

static uint32_t handle_of(int idx, int type) { return (uint32_t)idx | ((uint32_t)(type & 0x1f) << 16) | 0x01000000u; }
static gobj* G(uint64_t h) {
    if (!h || (h >> 32)) return NULL;
    uint32_t i = (uint32_t)h & 0xffff;
    if (i >= 16384 || ((uint32_t)h & 0xff000000u) != 0x01000000u) return NULL;
    gobj* o = objs[i];
    if (!o || o->type == G_FREE || (((uint32_t)h >> 16) & 0x1f) != (uint32_t)(o->type == G_MEMDC ? G_MEMDC : o->type)) {
        return NULL;
    }
    return o;
}
static uint32_t gnew(int type, gobj** out) {
    pthread_mutex_lock(&g_lk);
    for (int i = 1; i < 16384; i++) {
        if (!objs[i]) {
            gobj* o = calloc(1, sizeof *o);
            if (!o) break;
            o->type = type;
            objs[i] = o;
            pthread_mutex_unlock(&g_lk);
            if (out) *out = o;
            return handle_of(i, type);
        }
    }
    pthread_mutex_unlock(&g_lk);
    return 0;
}
static void gfree(uint64_t h) {
    uint32_t i = (uint32_t)h & 0xffff;
    pthread_mutex_lock(&g_lk);
    gobj* o = objs[i];
    objs[i] = NULL;
    pthread_mutex_unlock(&g_lk);
    if (!o) return;
    if (o->type == G_BITMAP) hn_guest_free(o->bits);
    if (o->fr) { if (o->fr->ct) CFRelease(o->fr->ct); if (o->fr->hdmx_data) CFRelease(o->fr->hdmx_data); free(o->fr); }
    free(o);
}

static uint32_t rgb_to_word(uint32_t c) { return ((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff); }
static uint32_t word_to_rgb(uint32_t w) { return ((w >> 16) & 0xff) | (w & 0xff00) | ((w & 0xff) << 16); }

static uint32_t mk_brush(uint32_t style, uint32_t color, uint32_t hatch) {
    gobj* o;
    uint32_t h = gnew(G_BRUSH, &o);
    if (!h) return 0;
    o->style = style;
    o->color = color & 0xffffff;
    o->hatch = hatch;
    return h;
}
// Non-stock brush constructor, also exercised by the handle lifetime test.
uint32_t hn_w32_new_brush(uint32_t color) { return mk_brush(0, color, 0); }
static uint32_t mk_pen(uint32_t style, int width, uint32_t color) {
    gobj* o;
    uint32_t h = gnew(G_PEN, &o);
    if (!h) return 0;
    o->style = style;
    o->width = width;
    o->color = color & 0xffffff;
    return h;
}
static uint32_t mk_bitmap(int w, int h, int bpp, int dib, int topdown) {
    gobj* o;
    if (w <= 0 || h <= 0 || bpp <= 0 || w > (INT_MAX - 31) / bpp) return 0;
    uint32_t hb = gnew(G_BITMAP, &o);
    if (!hb) return 0;
    o->w = w;
    o->h = h;
    o->bpp = bpp;
    o->dib = dib;
    o->topdown = dib ? topdown : 1;
    o->mono = bpp == 1;
    o->stride = dib ? ((w * bpp + 31) / 32) * 4 : ((w * bpp + 15) / 16) * 2;
    o->bits = hn_guest_alloc((uint64_t)o->stride * (uint64_t)(h ? h : 1), 1);
    if (!o->bits) { gfree(hb); return 0; }
    if (o->mono) { o->pal[0] = 0; o->pal[1] = 0xffffff; o->npal = 2; }
    return hb;
}
static uint32_t mk_font(const uint16_t* lf) {
    gobj* o;
    uint32_t h = gnew(G_FONT, &o);
    if (!h) return 0;
    memcpy(o->lf, lf, 92);
    return h;
}
static void set_face(uint16_t* lf, const char* face) {
    uint16_t* f = lf + 14;
    memset(f, 0, 64);
    for (int i = 0; face[i] && i < 31; i++) f[i] = (uint8_t)face[i];
}
static void init_stock(void) {
    static const uint32_t colors[5] = { 0xffffff, 0xc0c0c0, 0x808080, 0x404040, 0 };
    for (int i = 0; i < 5; i++) stock_h[i] = hn_w32_new_brush(colors[i]);
    stock_h[5] = mk_brush(1, 0, 0);
    stock_h[6] = mk_pen(0, 0, 0xffffff);
    stock_h[7] = mk_pen(0, 0, 0);
    stock_h[8] = mk_pen(5, 0, 0);
    struct { int idx, height, weight, pitch; const char* face; } fonts[] = {
        { 10, 12, 400, 1, "Terminal" }, { 11, 12, 400, 1, "Courier" }, { 12, 12, 400, 2, "MS Sans Serif" }, { 13, 16, 700, 2, "System" },
        { 14, 16, 700, 2, "System" }, { 16, 16, 700, 1, "Fixedsys" }, { 17, -11, 400, 0, "MS Shell Dlg" },
    };
    for (size_t i = 0; i < sizeof fonts / sizeof fonts[0]; i++) {
        uint16_t lf[46] = { 0 };
        *(int32_t*)lf = fonts[i].height;
        *(int32_t*)(lf + 8) = fonts[i].weight;
        ((uint8_t*)lf)[27] = (uint8_t)fonts[i].pitch;
        set_face(lf, fonts[i].face);
        stock_h[fonts[i].idx] = mk_font(lf);
    }
    stock_h[15] = gnew(G_PAL, NULL);
    stock_h[18] = hn_w32_new_brush(0xffffff);
    stock_h[19] = mk_pen(0, 0, 0);
    stock_h[9] = mk_bitmap(1, 1, 1, 0, 1);
    for (int i = 0; i < 20; i++) { gobj* o = G(stock_h[i]); if (!o) y0_fatal("cannot create stock GDI objects"); o->stock = 1; }
}
static pthread_once_t stock_once = PTHREAD_ONCE_INIT;
static void S(void) { pthread_once(&stock_once, init_stock); }

static void dc_defaults(gobj* d) {
    d->s.bitmap = stock_h[9];
    d->s.brush = stock_h[0];
    d->s.pen = stock_h[7];
    d->s.font = stock_h[13];
    d->s.pal = stock_h[15];
    d->s.text = 0;
    d->s.bk = 0xffffff;
    d->s.bkmode = 2;
    d->s.stretch = 1;
    d->s.rop2 = 13;
    d->s.mapmode = 1;
    d->s.dc_brush = 0xffffff;
    d->s.dc_pen = 0;
}
static gobj* DC(uint64_t h) { gobj* o = G(h); return o && (o->type == G_DC || o->type == G_MEMDC) ? o : NULL; }
static gobj* sel_bitmap(gobj* d) { return d && d->type == G_MEMDC ? G(d->s.bitmap) : NULL; }

static uint8_t* row(gobj* b, int y) { return b->bits + (size_t)(b->topdown ? y : b->h - 1 - y) * (size_t)b->stride; }
static uint32_t get_word(gobj* b, int x, int y) {
    uint8_t* r = row(b, y);
    switch (b->bpp) {
    case 32: return ((uint32_t*)r)[x];
    case 24: return r[x * 3] | (uint32_t)r[x * 3 + 1] << 8 | (uint32_t)r[x * 3 + 2] << 16;
    case 16: {
        uint16_t v = ((uint16_t*)r)[x];
        uint32_t rr = (v >> 10) & 31, gg = (v >> 5) & 31, bb = v & 31;
        return ((rr << 3 | rr >> 2) << 16) | ((gg << 3 | gg >> 2) << 8) | (bb << 3 | bb >> 2);
    }
    case 8: return rgb_to_word(b->pal[r[x]]);
    case 4: return rgb_to_word(b->pal[(r[x / 2] >> ((x & 1) ? 0 : 4)) & 15]);
    case 1: return rgb_to_word(b->pal[(r[x / 8] >> (7 - (x & 7))) & 1]);
    }
    return 0;
}
static int nearest_index(gobj* b, uint32_t word) {
    uint32_t c = word_to_rgb(word);
    int best = 0;
    long bd = 1L << 30;
    for (int i = 0; i < b->npal; i++) {
        long dr = (long)(b->pal[i] & 0xff) - (long)(c & 0xff), dg = (long)((b->pal[i] >> 8) & 0xff) - (long)((c >> 8) & 0xff), db = (long)((b->pal[i] >> 16) & 0xff) - (long)((c >> 16) & 0xff);
        long dd = dr * dr + dg * dg + db * db;
        if (dd < bd) { bd = dd; best = i; }
    }
    return best;
}
static void put_word(gobj* b, int x, int y, uint32_t w) {
    uint8_t* r = row(b, y);
    switch (b->bpp) {
    case 32: ((uint32_t*)r)[x] = w; break;
    case 24: r[x * 3] = (uint8_t)w; r[x * 3 + 1] = (uint8_t)(w >> 8); r[x * 3 + 2] = (uint8_t)(w >> 16); break;
    case 16: ((uint16_t*)r)[x] = (uint16_t)((((w >> 19) & 31) << 10) | (((w >> 11) & 31) << 5) | ((w >> 3) & 31)); break;
    case 8: r[x] = (uint8_t)nearest_index(b, w); break;
    case 4: { int i = nearest_index(b, w); r[x / 2] = (uint8_t)((x & 1) ? (r[x / 2] & 0xf0) | i : (r[x / 2] & 0x0f) | i << 4); break; }
    case 1: {
        uint32_t c = word_to_rgb(w);
        int bit = b->mono ? (c == b->pal[1]) || ((c & 0xff) + ((c >> 8) & 0xff) + ((c >> 16) & 0xff) > 382 && c != b->pal[0]) : nearest_index(b, w);
        if (bit) r[x / 8] |= (uint8_t)(0x80 >> (x & 7)); else r[x / 8] &= (uint8_t)~(0x80 >> (x & 7));
        break;
    }
    }
}

static uint32_t rop3(uint32_t idx, uint32_t p, uint32_t s, uint32_t d) {
    uint32_t r = 0;
    for (int k = 0; k < 8; k++) {
        if (!((idx >> k) & 1)) continue;
        r |= ((k & 4) ? p : ~p) & ((k & 2) ? s : ~s) & ((k & 1) ? d : ~d);
    }
    return r;
}
static uint32_t brush_word(gobj* d) {
    gobj* br = G(d->s.brush);
    if (!br) return 0;
    if (d->s.brush == stock_h[18]) return rgb_to_word(d->s.dc_brush);
    return rgb_to_word(br->color);
}

static void fill_area(gobj* bm, int x0, int y0, int x1, int y1, uint32_t word) {
    if (x0 < 0) x0 = 0;
    if (y0 < 0) y0 = 0;
    if (x1 > bm->w) x1 = bm->w;
    if (y1 > bm->h) y1 = bm->h;
    for (int y = y0; y < y1; y++) for (int x = x0; x < x1; x++) put_word(bm, x, y, word);
}
static int32_t ox(gobj* d) { return d->s.vx - d->s.wx; }
static int32_t oy(gobj* d) { return d->s.vy - d->s.wy; }

static int is_selected(uint32_t h) {
    for (int i = 1; i < 16384; i++) {
        gobj* o = objs[i];
        if (o && (o->type == G_MEMDC || o->type == G_DC) && (o->s.bitmap == h || o->s.brush == h || o->s.pen == h || o->s.font == h)) return 1;
    }
    return 0;
}
static void h_DeleteObject(y0_ctx* c) {
    S();
    gobj* o = G(c->rcx);
    if (!o || o->deleted || o->type == G_DC || o->type == G_MEMDC) { RET(c, 0); return; }
    if (o->stock) { RET(c, 1); return; }
    pthread_mutex_lock(&g_lk);
    int sel = is_selected((uint32_t)c->rcx);
    pthread_mutex_unlock(&g_lk);
    if (sel) { o->deleted = 2; RET(c, 1); return; }
    gfree(c->rcx);
    RET(c, 1);
}
static void maybe_free_deselected(uint32_t h) {
    gobj* o = G(h);
    if (!o || o->deleted != 2) return;
    pthread_mutex_lock(&g_lk);
    int sel = is_selected(h);
    pthread_mutex_unlock(&g_lk);
    if (!sel) gfree(h);
}

static int fill_logfont_a(const uint16_t* w, uint8_t* a) {
    memcpy(a, w, 28);
    for (int i = 0; i < 32; i++) a[28 + i] = (uint8_t)w[14 + i];
    return 60;
}
static void h_GetObjectW(y0_ctx* c) {
    if ((int)c->rdx <= 0 && c->r8) { RET(c, 0); return; }
    S();
    gobj* o = G(c->rcx);
    int cb = (int)c->rdx;
    uint8_t* out = (uint8_t*)c->r8;
    if (!o) { RET(c, 0); return; }
    uint8_t tmp[128] = { 0 };
    int n = 0;
    switch (o->type) {
    case G_BRUSH: n = 16; *(uint32_t*)tmp = o->style; *(uint32_t*)(tmp + 4) = o->color; *(uint64_t*)(tmp + 8) = o->hatch; break;
    case G_PEN: n = 16; *(uint32_t*)tmp = o->style; *(int32_t*)(tmp + 4) = o->width; *(uint32_t*)(tmp + 12) = o->color; break;
    case G_FONT: n = 92; memcpy(tmp, o->lf, 92); break;
    case G_PAL: n = 2; *(uint16_t*)tmp = 20; break;
    case G_BITMAP:
        *(int32_t*)(tmp + 4) = o->w; *(int32_t*)(tmp + 8) = o->h; *(int32_t*)(tmp + 12) = o->stride;
        *(uint16_t*)(tmp + 16) = 1; *(uint16_t*)(tmp + 18) = (uint16_t)o->bpp;
        *(uint64_t*)(tmp + 24) = o->dib ? (uint64_t)o->bits : 0;
        n = 32;
        if (o->dib && cb >= 104) {
            uint8_t* bi = tmp + 32;
            *(uint32_t*)bi = 40; *(int32_t*)(bi + 4) = o->w; *(int32_t*)(bi + 8) = o->h;
            *(uint16_t*)(bi + 12) = 1; *(uint16_t*)(bi + 14) = (uint16_t)o->bpp;
            *(uint32_t*)(bi + 16) = o->masks[0] ? 3 : 0;
            *(uint32_t*)(bi + 20) = (uint32_t)(o->stride * o->h);
            memcpy(tmp + 72, o->masks, 12);
            n = 104;
        }
        break;
    case G_REGION: n = 0; break;
    }
    if (!out) { RET(c, n); return; }
    if (o->type == G_BITMAP) { if (cb < 32) { RET(c, 0); return; } if (cb < n) n = 32; }
    memcpy(out, tmp, (size_t)(cb < n ? cb : n));
    RET(c, n);
}
static void h_GetObjectA(y0_ctx* c) {
    if ((int)c->rdx <= 0 && c->r8) { RET(c, 0); return; }
    gobj* o = G(c->rcx);
    if (o && o->type == G_FONT) {
        uint8_t a[60];
        fill_logfont_a(o->lf, a);
        if (c->r8) memcpy((void*)c->r8, a, (size_t)((int)c->rdx < 60 ? (int)c->rdx : 60));
        RET(c, 60);
        return;
    }
    h_GetObjectW(c);
}

static uint32_t new_dc(int type, uint64_t hwnd, int screen) {
    S();
    gobj* d;
    uint32_t h = gnew(type, &d);
    if (!h) return 0;
    dc_defaults(d);
    d->hwnd = hwnd;
    d->is_screen = screen;
    return h;
}
static void h_CreateCompatibleDC(y0_ctx* c) { RET(c, new_dc(G_MEMDC, 0, 0)); }
static void release_selection(gobj* d) {
    uint32_t sel[4] = { d->s.bitmap, d->s.brush, d->s.pen, d->s.font };
    d->s.bitmap = d->s.brush = d->s.pen = d->s.font = 0;
    for (int i = 0; i < 4; i++) maybe_free_deselected(sel[i]);
}
static void h_DeleteDC(y0_ctx* c) {
    gobj* d = DC(c->rcx);
    if (!d) { SETERR(6); RET(c, 0); return; }
    release_selection(d);
    gfree(c->rcx);
    RET(c, 1);
}
static void h_GetWindowDC(y0_ctx* c) { RET(c, new_dc(G_DC, c->rcx, c->rcx == 0)); }
static void h_ReleaseDC(y0_ctx* c) {
    gobj* d = DC(c->rdx);
    if (!d || d->type != G_DC) { RET(c, 0); return; }
    release_selection(d);
    gfree(c->rdx);
    RET(c, 1);
}

static void h_SelectObject(y0_ctx* c) {
    S();
    gobj* d = DC(c->rcx);
    gobj* o = G(c->rdx);
    if (!d || !o) { SETERR(87); RET(c, 0); return; }
    uint32_t* slot = o->type == G_BITMAP ? &d->s.bitmap : o->type == G_BRUSH ? &d->s.brush : o->type == G_PEN ? &d->s.pen : o->type == G_FONT ? &d->s.font : NULL;
    if (o->type == G_REGION) { RET(c, 2); return; }
    if (!slot || (o->type == G_BITMAP && d->type != G_MEMDC)) { RET(c, 0); return; }
    if (o->type == G_BITMAP && o->deleted) { RET(c, 0); return; }
    uint32_t old = *slot;
    *slot = (uint32_t)c->rdx;
    if (old != *slot) maybe_free_deselected(old);
    RET(c, old);
}

#define DCSET(field, invalid) do { gobj* d = DC(c->rcx); if (!d) { RET(c, invalid); return; } uint64_t old = (uint64_t)(uint32_t)d->s.field; d->s.field = (__typeof__(d->s.field))c->rdx; RET(c, old); } while (0)
static void h_SetTextColor(y0_ctx* c) { DCSET(text, CLR_INVALID); }
static void h_SetBkMode(y0_ctx* c) { if ((uint32_t)c->rdx < 1 || (uint32_t)c->rdx > 2) { RET(c, 0); return; } DCSET(bkmode, 0); }

static int blit(gobj* dd, int dx, int dy, int dw, int dh, gobj* sd, int sx, int sy, int sw, int sh, uint32_t rop) {
    gobj* db = sel_bitmap(dd);
    if (!db) return 1;
    uint32_t idx = (rop >> 16) & 0xff;
    int uses_src = ((idx >> 2) ^ idx) & 0x33;
    gobj* sb = NULL;
    if (uses_src) {
        if (!sd) return 0;
        sb = sel_bitmap(sd);
        if (!sb) return 1;
        sx += ox(sd);
        sy += oy(sd);
    }
    dx += ox(dd);
    dy += oy(dd);
    uint32_t p = brush_word(dd);
    int same = sb && sb->bpp == db->bpp;
    int flipx = (dw < 0) != (sw < 0), flipy = (dh < 0) != (sh < 0);
    int adw = abs(dw), adh = abs(dh), asw = abs(sw), ash = abs(sh);
    if (dw < 0) dx += dw;
    if (dh < 0) dy += dh;
    if (sw < 0) sx += sw;
    if (sh < 0) sy += sh;
    for (int y = 0; y < adh; y++) {
        int ty = dy + y;
        if (ty < 0 || ty >= db->h) continue;
        int ry = flipy ? adh - 1 - y : y;
        int syy = sy + (int)((int64_t)ry * ash / (adh ? adh : 1));
        for (int x = 0; x < adw; x++) {
            int tx = dx + x;
            if (tx < 0 || tx >= db->w) continue;
            uint32_t s = 0;
            if (sb) {
                int rx = flipx ? adw - 1 - x : x;
                int sxx = sx + (int)((int64_t)rx * asw / (adw ? adw : 1));
                if (sxx < 0 || syy < 0 || sxx >= sb->w || syy >= sb->h) continue;
                s = get_word(sb, sxx, syy);
                if (!same && db->bpp == 32) s &= 0xffffff;
            }
            uint32_t d = get_word(db, tx, ty);
            put_word(db, tx, ty, idx == 0xcc ? s : rop3(idx, p, s, d));
        }
    }
    return 1;
}
static void h_BitBlt(y0_ctx* c) {
    gobj* d = DC(c->rcx);
    if (!d) { RET(c, 0); return; }
    int w = (int)c->r9, h = (int)ARG(c, 4);
    RET(c, blit(d, (int)c->rdx, (int)c->r8, w, h, DC(ARG(c, 5)), (int)ARG(c, 6), (int)ARG(c, 7), w, h, (uint32_t)ARG(c, 8)));
}

typedef struct { int w, h, bpp, topdown, comp; uint32_t masks[3]; const uint32_t* colors; int ncolors; } dibinfo;
static int parse_bmi(const uint8_t* bmi, dibinfo* di) {
    if (!bmi) return 0;
    uint32_t size = *(const uint32_t*)bmi;
    if (size != 12 && size < 40) return 0;
    if (size == 12) {
        di->w = *(const uint16_t*)(bmi + 4);
        di->h = *(const int16_t*)(bmi + 6);
        di->bpp = *(const uint16_t*)(bmi + 10);
        di->comp = 0;
    } else {
        di->w = *(const int32_t*)(bmi + 4);
        di->h = *(const int32_t*)(bmi + 8);
        di->bpp = *(const uint16_t*)(bmi + 14);
        di->comp = (int)*(const uint32_t*)(bmi + 16);
    }
    if (di->h == INT_MIN || (di->comp == 3 && di->bpp <= 8)) return 0;
    di->topdown = di->h < 0;
    if (di->h < 0) di->h = -di->h;
    memset(di->masks, 0, sizeof di->masks);
    di->colors = (const uint32_t*)(bmi + size);
    di->ncolors = 0;
    if (di->comp == 3 && size == 40) { memcpy(di->masks, bmi + 40, 12); di->colors = NULL; }
    else if (di->comp == 3 && size >= 52) memcpy(di->masks, bmi + 40, 12);
    if (di->bpp <= 8) {
        uint32_t used = size >= 40 ? *(const uint32_t*)(bmi + 32) : 0;
        di->ncolors = used ? (int)used : 1 << di->bpp;
    }
    return di->w > 0 && (di->bpp == 1 || di->bpp == 4 || di->bpp == 8 || di->bpp == 16 || di->bpp == 24 || di->bpp == 32);
}
static void dib_put(const dibinfo* di, uint8_t* bits, int x, int y, uint32_t w) {
    int stride = ((di->w * di->bpp + 31) / 32) * 4;
    uint8_t* r = bits + (size_t)(di->topdown ? y : di->h - 1 - y) * (size_t)stride;
    switch (di->bpp) {
    case 32: ((uint32_t*)r)[x] = w; break;
    case 24: r[x * 3] = (uint8_t)w; r[x * 3 + 1] = (uint8_t)(w >> 8); r[x * 3 + 2] = (uint8_t)(w >> 16); break;
    case 16: ((uint16_t*)r)[x] = (uint16_t)((((w >> 19) & 31) << 10) | (((w >> 11) & 31) << 5) | ((w >> 3) & 31)); break;
    case 8: r[x] = (uint8_t)((((w >> 16) & 0xff) * 30 + ((w >> 8) & 0xff) * 59 + (w & 0xff) * 11) / 100); break;
    case 1: if (((w >> 16) & 0xff) + ((w >> 8) & 0xff) + (w & 0xff) > 382) r[x / 8] |= (uint8_t)(0x80 >> (x & 7)); else r[x / 8] &= (uint8_t)~(0x80 >> (x & 7)); break;
    }
}
static void h_CreateDIBSection(y0_ctx* c) {
    S();
    dibinfo di;
    const uint8_t* bmi = (const uint8_t*)c->rdx;
    uint64_t* pbits = (uint64_t*)c->r9;
    if (pbits) *pbits = 0;
    if (!parse_bmi(bmi, &di) || !di.h) { SETERR(87); RET(c, 0); return; }
    uint32_t h = mk_bitmap(di.w, di.h, di.bpp, 1, di.topdown);
    if (!h) { SETERR(8); RET(c, 0); return; }
    gobj* o = G(h);
    if (di.comp == 3) memcpy(o->masks, di.masks, 12);
    else if (di.bpp == 32) { o->masks[0] = 0; }
    if (di.bpp <= 8 && di.colors) {
        o->npal = di.ncolors > 256 ? 256 : di.ncolors;
        for (int i = 0; i < o->npal; i++) o->pal[i] = word_to_rgb(di.colors[i] & 0xffffff);
        o->mono = 0;
    }
    if (pbits) *pbits = (uint64_t)o->bits;
    RET(c, h);
}
static void h_CreateCompatibleBitmap(y0_ctx* c) {
    S();
    gobj* d = DC(c->rcx);
    int w = (int)c->rdx, h = (int)c->r8;
    if (!d) { RET(c, 0); return; }
    if (w <= 0 || h <= 0) { RET(c, stock_h[9]); return; }
    gobj* sel = sel_bitmap(d);
    int bpp = d->type == G_MEMDC && sel ? (sel->bpp == 1 ? 1 : 32) : 32;
    RET(c, mk_bitmap(w, h, bpp, 0, 1));
}

static void h_GetDIBits(y0_ctx* c) {
    gobj* d = DC(c->rcx);
    gobj* b = G(c->rdx);
    uint32_t start = (uint32_t)c->r8, lines = (uint32_t)c->r9;
    uint8_t* bits = (uint8_t*)ARG(c, 4);
    uint8_t* bmi = (uint8_t*)ARG(c, 5);
    if (!d || !b || b->type != G_BITMAP || !bmi) { RET(c, 0); return; }
    if (!bits) {
        uint32_t size = *(uint32_t*)bmi;
        if (size < 40 && size != 12) { RET(c, 0); return; }
        int bpp = *(uint16_t*)(bmi + 14);
        if (!bpp) {
            *(int32_t*)(bmi + 4) = b->w;
            *(int32_t*)(bmi + 8) = b->h;
            *(uint16_t*)(bmi + 12) = 1;
            *(uint16_t*)(bmi + 14) = (uint16_t)b->bpp;
            *(uint32_t*)(bmi + 16) = b->bpp == 32 || b->bpp == 16 ? 3 : 0;
            *(uint32_t*)(bmi + 20) = (uint32_t)(((b->w * b->bpp + 31) / 32) * 4 * b->h);
            if (b->bpp == 32) { uint32_t m[3] = { 0xff0000, 0xff00, 0xff }; memcpy(bmi + 40, m, 12); }
            if (b->bpp == 16) { uint32_t m[3] = { 0x7c00, 0x3e0, 0x1f }; memcpy(bmi + 40, m, 12); }
            RET(c, 1);
            return;
        }
        RET(c, b->h);
        return;
    }
    dibinfo di;
    if (!parse_bmi(bmi, &di)) { RET(c, 0); return; }
    if (di.bpp <= 8 && b->npal) {
        uint32_t* col = (uint32_t*)(bmi + *(uint32_t*)bmi);
        for (int i = 0; i < (1 << di.bpp) && i < 256; i++) col[i] = i < b->npal ? rgb_to_word(b->pal[i]) : 0;
        di.colors = col;
    }
    uint32_t n = 0;
    dibinfo buf = di;
    buf.h = (int)lines;
    for (uint32_t sc = start; sc < start + lines && sc < (uint32_t)b->h; sc++, n++) {
        int ly = di.topdown ? (int)sc : b->h - 1 - (int)sc;
        int yb = di.topdown ? (int)(sc - start) : (int)lines - 1 - (int)(sc - start);
        for (int x = 0; x < di.w && x < b->w; x++) dib_put(&buf, bits, x, yb, get_word(b, x, ly) & (di.bpp == 32 ? 0xffffffffu : 0xffffff));
    }
    RET(c, n);
}

static CFDataRef table(CTFontRef f, uint32_t tag) { return CTFontCopyTable(f, tag, kCTFontTableOptionNoOptions); }
static int be16(const uint8_t* p) { return (int16_t)(p[0] << 8 | p[1]); }
static unsigned ube16(const uint8_t* p) { return (unsigned)(p[0] << 8 | p[1]); }
static uint32_t be32(const uint8_t* p) { return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3]; }

typedef struct { int upem, win_asc, win_desc, hhea_asc, hhea_desc, hhea_gap, xavg, xmin, xmax, weight, panose_fixed, family_class, fixed; CFDataRef vdmx, hdmx; } fmetrics;
static void read_metrics(CTFontRef f, fmetrics* m) {
    memset(m, 0, sizeof *m);
    m->upem = (int)CTFontGetUnitsPerEm(f);
    CFDataRef os2 = table(f, 'OS/2'), hhea = table(f, 'hhea'), head = table(f, 'head'), post = table(f, 'post');
    if (os2 && CFDataGetLength(os2) >= 78) {
        const uint8_t* p = CFDataGetBytePtr(os2);
        m->xavg = be16(p + 2);
        m->weight = ube16(p + 4);
        m->family_class = p[30];
        m->win_asc = (int)ube16(p + 74);
        m->win_desc = (int)ube16(p + 76);
    }
    if (hhea && CFDataGetLength(hhea) >= 10) {
        const uint8_t* p = CFDataGetBytePtr(hhea);
        m->hhea_asc = be16(p + 4);
        m->hhea_desc = be16(p + 6);
        m->hhea_gap = be16(p + 8);
    }
    if (head && CFDataGetLength(head) >= 44) {
        const uint8_t* p = CFDataGetBytePtr(head);
        m->xmin = be16(p + 36);
        m->xmax = be16(p + 40);
    }
    if (post && CFDataGetLength(post) >= 16) m->fixed = be32(CFDataGetBytePtr(post) + 12) != 0;
    if (!m->win_asc) { m->win_asc = (int)lround(CTFontGetAscent(f) * m->upem / CTFontGetSize(f)); m->win_desc = (int)lround(CTFontGetDescent(f) * m->upem / CTFontGetSize(f)); }
    m->vdmx = table(f, 'VDMX');
    m->hdmx = table(f, 'hdmx');
    if (os2) CFRelease(os2);
    if (hhea) CFRelease(hhea);
    if (head) CFRelease(head);
    if (post) CFRelease(post);
}
static int vdmx_lookup(CFDataRef v, int ppem, int* asc, int* desc) {
    if (!v || CFDataGetLength(v) < 6) return 0;
    const uint8_t* p = CFDataGetBytePtr(v);
    size_t len = (size_t)CFDataGetLength(v);
    unsigned nrec = ube16(p + 2), nratio = ube16(p + 4);
    if (6 + nratio * 4 + nratio * 2 > len) return 0;
    for (unsigned i = 0; i < nratio; i++) {
        const uint8_t* r = p + 6 + i * 4;
        int match = r[0] == 0 || (r[1] * r[3] >= r[2] * r[3] && r[1] <= r[3] ? 1 : 0) || (r[1] == 1 && r[2] == 1 && r[3] == 1);
        if (!(r[0] == 0 || (r[2] <= 1 && 1 <= r[3]))) match = 0;
        if (!match) continue;
        unsigned off = ube16(p + 6 + nratio * 4 + i * 2);
        if (off + 4 > len || ube16(p + 6 + nratio * 4 + i * 2) == 0) continue;
        const uint8_t* g = p + off;
        unsigned recs = ube16(g);
        int start = g[2], end = g[3];
        if (ppem < start || ppem > end) return 0;
        for (unsigned k = 0; k < recs; k++) {
            const uint8_t* e = g + 4 + k * 6;
            if ((size_t)(e - p) + 6 > len) break;
            if ((int)ube16(e) == ppem) { *asc = be16(e + 2); *desc = -be16(e + 4); return 1; }
        }
        return 0;
    }
    (void)nrec;
    return 0;
}
static void asc_desc(const fmetrics* m, int ppem, int* a, int* d) {
    if (vdmx_lookup(m->vdmx, ppem, a, d)) return;
    *a = (int)floor((double)m->win_asc * ppem / m->upem + 0.5);
    *d = (int)floor((double)m->win_desc * ppem / m->upem + 0.5);
}

static const char* map_face(const char* f) {
    static const struct { const char* from; const char* to; } map[] = {
        { "MS Shell Dlg", "Microsoft Sans Serif" }, { "MS Shell Dlg 2", "Tahoma" }, { "MS Sans Serif", "Microsoft Sans Serif" },
        { "System", "Arial" }, { "Fixedsys", "Courier New" }, { "Terminal", "Courier New" }, { "Courier", "Courier New" },
        { "Segoe UI", "Helvetica Neue" }, { "Calibri", "Helvetica Neue" }, { "Consolas", "Menlo" }, { "MS Gothic", "Hiragino Sans" },
        { "MS UI Gothic", "Hiragino Sans" }, { "Meiryo", "Hiragino Sans" }, { "SimSun", "Songti SC" }, { "Malgun Gothic", "Apple SD Gothic Neo" },
    };
    if (!f[0]) return "Arial";
    for (size_t i = 0; i < sizeof map / sizeof map[0]; i++) if (!strcasecmp(f, map[i].from)) return map[i].to;
    return f;
}
static CTFontRef make_ct(const char* face, int bold, int italic, double size) {
    CFStringRef name = CFStringCreateWithCString(NULL, face, kCFStringEncodingUTF8);
    CFMutableDictionaryRef attrs = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFDictionarySetValue(attrs, kCTFontFamilyNameAttribute, name);
    uint32_t traits = (bold ? kCTFontBoldTrait : 0) | (italic ? kCTFontItalicTrait : 0);
    CFNumberRef tn = CFNumberCreate(NULL, kCFNumberSInt32Type, &traits);
    const void* tk[1] = { kCTFontSymbolicTrait };
    const void* tv[1] = { tn };
    CFDictionaryRef td = CFDictionaryCreate(NULL, tk, tv, 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    if (traits) CFDictionarySetValue(attrs, kCTFontTraitsAttribute, td);
    CTFontDescriptorRef desc = CTFontDescriptorCreateWithAttributes(attrs);
    CTFontRef f = CTFontCreateWithFontDescriptor(desc, size, NULL);
    CFStringRef fam = f ? CTFontCopyFamilyName(f) : NULL;
    int ok = fam && CFStringCompare(fam, name, kCFCompareCaseInsensitive) == kCFCompareEqualTo;
    if (fam) CFRelease(fam);
    CFRelease(desc); CFRelease(td); CFRelease(tn); CFRelease(attrs); CFRelease(name);
    if (!ok && f) { CFRelease(f); f = NULL; }
    if (f && traits) {
        CTFontSymbolicTraits got = CTFontGetSymbolicTraits(f);
        if ((traits & kCTFontBoldTrait) && !(got & kCTFontBoldTrait)) {
            CTFontRef b2 = CTFontCreateCopyWithSymbolicTraits(f, size, NULL, kCTFontBoldTrait, kCTFontBoldTrait);
            if (b2) { CFRelease(f); f = b2; }
        }
    }
    return f;
}
static font_real* realize(gobj* fo) {
    if (fo->fr) return fo->fr;
    char face[64];
    int i = 0;
    for (; i < 31 && fo->lf[14 + i]; i++) face[i] = (char)fo->lf[14 + i];
    face[i] = 0;
    int32_t height = *(int32_t*)fo->lf;
    int32_t weight = *(int32_t*)(fo->lf + 8);
    int italic = ((uint8_t*)fo->lf)[20] != 0;
    int bold = weight >= 600;
    const char* mapped = map_face(face);
    CTFontRef base = make_ct(mapped, bold, italic, 64);
    if (!base) base = make_ct("Arial", bold, italic, 64);
    if (!base) base = CTFontCreateWithName(CFSTR("Helvetica"), 64, NULL);
    fmetrics m;
    read_metrics(base, &m);
    int ppem;
    if (height < 0) ppem = -height;
    else {
        int cell = height ? height : 16;
        ppem = 1;
        for (int p = 1; p <= cell * 2; p++) {
            int a, d;
            asc_desc(&m, p, &a, &d);
            if (a + d <= cell) ppem = p; else break;
        }
    }
    font_real* fr = calloc(1, sizeof *fr);
    fr->ct = CTFontCreateCopyWithAttributes(base, ppem, NULL, NULL);
    fr->ppem = ppem;
    asc_desc(&m, ppem, &fr->ascent, &fr->descent);
    int gap = m.hhea_gap - ((m.win_asc + m.win_desc) - (m.hhea_asc - m.hhea_desc));
    fr->ext_lead = gap > 0 ? (int)floor((double)gap * ppem / m.upem + 0.5) : 0;
    fr->ave = (int)floor((double)m.xavg * ppem / m.upem + 0.5);
    fr->maxw = (int)floor((double)(m.xmax - m.xmin) * ppem / m.upem + 0.5);
    fr->weight = weight ? weight : 400;
    fr->upem = m.upem;
    fr->fixed = m.fixed;
    fr->family = m.fixed ? 0x30 : (m.family_class == 1 || m.family_class == 2 || m.family_class == 3 || m.family_class == 4 || m.family_class == 5 || m.family_class == 7) ? 0x10 : 0x20;
    if (m.hdmx && CFDataGetLength(m.hdmx) >= 8) {
        const uint8_t* p = CFDataGetBytePtr(m.hdmx);
        unsigned nrec = ube16(p + 2);
        uint32_t size = be32(p + 4);
        for (unsigned r = 0; r < nrec; r++) {
            const uint8_t* rec = p + 8 + (size_t)r * size;
            if ((CFIndex)(rec - p + size) > CFDataGetLength(m.hdmx)) break;
            if (rec[0] <= ppem && rec[0] > fr->hdmx_ppem) { fr->hdmx = rec + 2; fr->hdmx_size = (int)size - 2; fr->hdmx_ppem = rec[0]; }
        }
        if (fr->hdmx) fr->hdmx_data = (CFDataRef)CFRetain(m.hdmx);
    }
    if (m.vdmx) CFRelease(m.vdmx);
    if (m.hdmx) CFRelease(m.hdmx);
    CFRelease(base);
    fo->fr = fr;
    return fr;
}
static font_real* dc_font(gobj* d) { S(); gobj* f = G(d->s.font); if (!f) f = G(stock_h[13]); return realize(f); }
static int advance(font_real* fr, uint16_t ch) {
    CGGlyph g = 0;
    UniChar u = ch;
    CTFontGetGlyphsForCharacters(fr->ct, &u, &g, 1);
    if (fr->hdmx && g < fr->hdmx_size) return fr->hdmx_ppem == fr->ppem ? fr->hdmx[g] : (int)floor((double)fr->hdmx[g] * fr->ppem / fr->hdmx_ppem + 0.5);
    CGSize adv;
    CTFontGetAdvancesForGlyphs(fr->ct, kCTFontOrientationHorizontal, &g, &adv, 1);
    return (int)floor(adv.width + 0.5);
}
static int text_width(font_real* fr, const uint16_t* s, int n) {
    int w = 0;
    for (int i = 0; i < n; i++) w += advance(fr, s[i]);
    return w;
}

static void h_CreateFontIndirectA(y0_ctx* c) {
    S();
    const uint8_t* a = (const uint8_t*)c->rcx;
    if (!a) { RET(c, 0); return; }
    uint16_t lf[46] = { 0 };
    memcpy(lf, a, 28);
    for (int i = 0; i < 32; i++) lf[14 + i] = a[28 + i];
    RET(c, mk_font(lf));
}
static int to_wide(const void* s, int n, int wide, uint16_t* out, int cap) {
    if (!s || !out || cap <= 0) return 0;
    if (n < 0) { n = 0; if (wide) while (((const uint16_t*)s)[n]) n++; else while (((const uint8_t*)s)[n]) n++; }
    if (n > cap) n = cap;
    for (int i = 0; i < n; i++) out[i] = wide ? ((const uint16_t*)s)[i] : ((const uint8_t*)s)[i];
    return n;
}
static void extent(y0_ctx* c, int wide) {
    gobj* d = DC(c->rcx);
    int32_t* sz = (int32_t*)c->r9;
    if (!d || !sz) { RET(c, 0); return; }
    uint16_t buf[4096];
    int n = to_wide((const void*)c->rdx, (int)c->r8, wide, buf, 4096);
    font_real* fr = dc_font(d);
    sz[0] = text_width(fr, buf, n);
    sz[1] = fr->ascent + fr->descent;
    RET(c, 1);
}
static void h_GetTextExtentPoint32W(y0_ctx* c) { extent(c, 1); }
static void h_GetTextExtentPoint32A(y0_ctx* c) { extent(c, 0); }

static void draw_text(gobj* d, int x, int y, const uint16_t* s, int n, const int32_t* dx, const int32_t* opaque_rect, const int32_t* clip) {
    gobj* b = sel_bitmap(d);
    font_real* fr = dc_font(d);
    int width = 0;
    for (int i = 0; i < n; i++) width += dx ? dx[i] : advance(fr, s[i]);
    int height = fr->ascent + fr->descent;
    int align = d->s.align;
    if ((align & 6) == 2) x -= width;
    else if ((align & 6) == 6) x -= width / 2;
    int top = (align & 24) == 8 ? y - height : (align & 24) == 24 ? y - fr->ascent : y;
    x += ox(d);
    top += oy(d);
    if (!b) return;
    uint32_t bkw = rgb_to_word(d->s.bk);
    if (opaque_rect) fill_area(b, opaque_rect[0] + ox(d), opaque_rect[1] + oy(d), opaque_rect[2] + ox(d), opaque_rect[3] + oy(d), bkw);
    if (d->s.bkmode == 2) fill_area(b, x, top, x + width, top + height, bkw);
    if (!n || width <= 0) return;
    int mw = width + fr->ppem, mh = height + 2;
    uint8_t* mask = calloc((size_t)mw * (size_t)mh, 1);
    if (!mask) return;
    CGColorSpaceRef gray = CGColorSpaceCreateDeviceGray();
    if (!gray) { free(mask); return; }
    CGContextRef ctx = CGBitmapContextCreate(mask, (size_t)mw, (size_t)mh, 8, (size_t)mw, gray, kCGImageAlphaNone);
    if (!ctx) { CGColorSpaceRelease(gray); free(mask); return; }
    CGContextSetGrayFillColor(ctx, 1.0, 1.0);
    CGContextSetShouldAntialias(ctx, true);
    CGGlyph glyphs[1024];
    CGPoint pos[1024];
    int pen = 0, m = n < 1024 ? n : 1024;
    for (int i = 0; i < m; i++) {
        UniChar u = s[i];
        glyphs[i] = 0;
        CTFontGetGlyphsForCharacters(fr->ct, &u, &glyphs[i], 1);
        pos[i] = CGPointMake(pen, mh - 1 - fr->ascent);
        pen += dx ? dx[i] : advance(fr, s[i]);
    }
    CTFontDrawGlyphs(fr->ct, glyphs, pos, (size_t)m, ctx);
    CGContextRelease(ctx);
    CGColorSpaceRelease(gray);
    uint32_t tw = rgb_to_word(d->s.text);
    int cx0 = clip ? clip[0] + ox(d) : INT_MIN, cy0 = clip ? clip[1] + oy(d) : INT_MIN;
    int cx1 = clip ? clip[2] + ox(d) : INT_MAX, cy1 = clip ? clip[3] + oy(d) : INT_MAX;
    for (int yy = 0; yy < mh; yy++) {
        int ty = top + yy - 1;
        if (ty < 0 || ty >= b->h || ty < cy0 || ty >= cy1) continue;
        for (int xx = 0; xx < mw; xx++) {
            int tx = x + xx;
            uint8_t a = mask[(size_t)yy * (size_t)mw + (size_t)xx];
            if (!a || tx < 0 || tx >= b->w || tx < cx0 || tx >= cx1) continue;
            uint32_t dw = get_word(b, tx, ty), o = 0;
            for (int k = 0; k < 24; k += 8) o |= (((tw >> k) & 0xff) * a + ((dw >> k) & 0xff) * (255u - a)) / 255u << k;
            put_word(b, tx, ty, o);
        }
    }
    free(mask);
}
static void drawtext(y0_ctx* c, int wide) {
    gobj* d = DC(c->rcx);
    int32_t* r = (int32_t*)c->r9;
    uint32_t fmt = (uint32_t)ARG(c, 4);
    if (!d || !r) { RET(c, 0); return; }
    uint16_t buf[4096];
    int n = to_wide((const void*)c->rdx, (int)c->r8, wide, buf, 4096);
    font_real* fr = dc_font(d);
    int lh = fr->ascent + fr->descent;
    int starts[512], lens[512], widths[512], lines = 0, maxw = 0;
    int boxw = r[2] - r[0];
    for (int i = 0; i < n && lines < 512;) {
        int j = i, w = 0, last_space = -1, wlast = 0;
        while (j < n && buf[j] != '\n' && !(buf[j] == '\r' && !(fmt & 0x20))) {
            int a = advance(fr, buf[j]);
            if ((fmt & 0x10) && !(fmt & 0x20) && w + a > boxw && j > i) {
                if (last_space > i) { j = last_space; w = wlast; }
                break;
            }
            if (buf[j] == ' ') { last_space = j; wlast = w; }
            w += a;
            j++;
            if (fmt & 0x20) continue;
        }
        if (fmt & 0x20) { j = n; w = text_width(fr, buf + i, n - i); }
        starts[lines] = i;
        lens[lines] = j - i;
        widths[lines] = w;
        if (w > maxw) maxw = w;
        lines++;
        i = j;
        if (i < n && buf[i] == '\r') i++;
        if (i < n && buf[i] == '\n') i++;
        else if (i < n && buf[i] == ' ') i++;
    }
    int total = (lines ? lines : 1) * lh;
    if (fmt & 0x400) {
        r[2] = r[0] + maxw;
        r[3] = r[1] + total;
        RET(c, total);
        return;
    }
    int y = r[1];
    if ((fmt & 0x20) && (fmt & 4)) y = (r[1] + r[3] - lh) / 2;
    else if ((fmt & 0x20) && (fmt & 8)) y = r[3] - lh;
    int saved_align = d->s.align;
    d->s.align = 0;
    for (int l = 0; l < lines; l++) {
        int x = r[0];
        if (fmt & 1) x = (r[0] + r[2] - widths[l]) / 2;
        else if (fmt & 2) x = r[2] - widths[l];
        draw_text(d, x, y + l * lh, buf + starts[l], lens[l], NULL, NULL, (fmt & 0x100) ? NULL : r);
    }
    d->s.align = saved_align;
    RET(c, total);
}
static void h_DrawTextW(y0_ctx* c) { drawtext(c, 1); }
static void h_DrawTextA(y0_ctx* c) { drawtext(c, 0); }

static void h_GetDeviceCaps(y0_ctx* c) {
    gobj* d = DC(c->rcx);
    if (!d) { RET(c, 0); return; }
    int W = hn_w32_system_metric(0), H = hn_w32_system_metric(1);
    switch ((uint32_t)c->rdx) {
    case 0: RET(c, 0x4000); break;
    case 2: RET(c, 1); break;
    case 4: RET(c, (int)lround(W * 25.4 / 96)); break;
    case 6: RET(c, (int)lround(H * 25.4 / 96)); break;
    case 8: case 118: RET(c, W); break;
    case 10: case 117: RET(c, H); break;
    case 12: RET(c, 32); break;
    case 14: RET(c, 1); break;
    case 16: RET(c, -1); break;
    case 18: RET(c, -1); break;
    case 20: RET(c, -1); break;
    case 22: RET(c, -1); break;
    case 24: RET(c, -1); break;
    case 26: RET(c, 0); break;
    case 28: RET(c, 0xff); break;
    case 30: RET(c, 0); break;
    case 32: RET(c, 0); break;
    case 34: RET(c, 0x7fff); break;
    case 36: RET(c, 0xff); break;
    case 38: RET(c, 0x7e99); break;
    case 40: case 42: RET(c, 36); break;
    case 44: RET(c, 51); break;
    case 88: case 90: RET(c, 96); break;
    case 104: RET(c, 0); break;
    case 106: RET(c, 0); break;
    case 108: RET(c, 24); break;
    case 116: RET(c, 60); break;
    case 120: RET(c, 0xff); break;
    default: RET(c, 0); break;
    }
}

int y0_dc_window(uint64_t hdc, uint64_t* hwnd) {
    gobj* d = DC(hdc);
    if (d && hwnd) *hwnd = d->hwnd;
    return d != NULL;
}

// What the program offers the game. HN_EXPORT is in host.h.
HN_EXPORT(DeleteObject)
HN_EXPORT(GetObjectA)
HN_EXPORT(CreateCompatibleDC)
HN_EXPORT(DeleteDC)
HN_EXPORT(SelectObject)
HN_EXPORT(SetTextColor)
HN_EXPORT(SetBkMode)
HN_EXPORT(BitBlt)
HN_EXPORT(CreateDIBSection)
HN_EXPORT(CreateCompatibleBitmap)
HN_EXPORT(GetDIBits)
HN_EXPORT(CreateFontIndirectA)
HN_EXPORT(GetTextExtentPoint32W)
HN_EXPORT(GetTextExtentPoint32A)
HN_EXPORT(GetDeviceCaps)
HN_EXPORT(GetWindowDC)
HN_EXPORT(ReleaseDC)
HN_EXPORT(DrawTextW)
HN_EXPORT(DrawTextA)
