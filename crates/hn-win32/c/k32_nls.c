// From decanter's host/k32_nls.c (MIT, see LICENSE and README.md), cut down to what the game imports.
#include "k32.h"
#include <iconv.h>
#include <string.h>
#include <strings.h>
#include <time.h>
#include <wctype.h>
#include <xlocale.h>
#include <CoreFoundation/CoreFoundation.h>

static locale_t uloc;
static void init_locale(void) {
    uloc = newlocale(LC_ALL_MASK, "en_US.UTF-8", NULL);
    if (!uloc) y0_fatal("no locale for Windows text");
}
static void nls_init(void) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, init_locale);
}

static const uint16_t cp1252_hi[32] = { 0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039, 0x152, 0x8d, 0x17d, 0x8f,
                                        0x90, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0x9d, 0x17e, 0x178 };
static const uint16_t cp437_hi[128] = {
    0xc7, 0xfc, 0xe9, 0xe2, 0xe4, 0xe0, 0xe5, 0xe7, 0xea, 0xeb, 0xe8, 0xef, 0xee, 0xec, 0xc4, 0xc5, 0xc9, 0xe6, 0xc6, 0xf4, 0xf6, 0xf2, 0xfb, 0xf9,
    0xff, 0xd6, 0xdc, 0xa2, 0xa3, 0xa5, 0x20a7, 0x192, 0xe1, 0xed, 0xf3, 0xfa, 0xf1, 0xd1, 0xaa, 0xba, 0xbf, 0x2310, 0xac, 0xbd, 0xbc, 0xa1, 0xab, 0xbb,
    0x2591, 0x2592, 0x2593, 0x2502, 0x2524, 0x2561, 0x2562, 0x2556, 0x2555, 0x2563, 0x2551, 0x2557, 0x255d, 0x255c, 0x255b, 0x2510, 0x2514, 0x2534,
    0x252c, 0x251c, 0x2500, 0x253c, 0x255e, 0x255f, 0x255a, 0x2554, 0x2569, 0x2566, 0x2560, 0x2550, 0x256c, 0x2567, 0x2568, 0x2564, 0x2565, 0x2559,
    0x2558, 0x2552, 0x2553, 0x256b, 0x256a, 0x2518, 0x250c, 0x2588, 0x2584, 0x258c, 0x2590, 0x2580, 0x3b1, 0xdf, 0x393, 0x3c0, 0x3a3, 0x3c3, 0xb5,
    0x3c4, 0x3a6, 0x398, 0x3a9, 0x3b4, 0x221e, 0x3c6, 0x3b5, 0x2229, 0x2261, 0xb1, 0x2265, 0x2264, 0x2320, 0x2321, 0xf7, 0x2248, 0xb0, 0x2219, 0xb7,
    0x221a, 0x207f, 0xb2, 0x25a0, 0xa0 };

typedef struct cpinfo_t {
    uint32_t cp;
    int dbcs;
    uint16_t sb[256];
    uint8_t lead[256];
    uint16_t* mb2w;
    uint16_t* w2mb;
    uint16_t udef;
    struct cpinfo_t* next;
} cpinfo_t;
static cpinfo_t* cps;
static pthread_mutex_t cp_m = PTHREAD_MUTEX_INITIALIZER;

static uint32_t cp_real(uint32_t cp) {
    if (cp == 0 || cp == 3) return 1252;
    if (cp == 1) return 437;
    if (cp == 2) return 10000;
    return cp;
}

static const char* iconv_name(uint32_t cp) {
    static char b[32];
    switch (cp) {
    case 874: return "CP874";
    case 932: return "CP932";
    case 936: return "CP936";
    case 949: return "CP949";
    case 950: return "CP950";
    case 10000: return "MACINTOSH";
    case 20127: return "US-ASCII";
    case 20866: return "KOI8-R";
    case 21866: return "KOI8-U";
    case 51932: return "EUC-JP";
    case 51949: return "EUC-KR";
    case 54936: return "GB18030";
    case 50220: return "ISO-2022-JP";
    }
    if (cp >= 1250 && cp <= 1258) { snprintf(b, sizeof b, "CP%u", cp); return b; }
    if (cp >= 28591 && cp <= 28605) { snprintf(b, sizeof b, "ISO-8859-%u", cp - 28590); return b; }
    if (cp == 437 || cp == 737 || cp == 775 || cp == 850 || cp == 852 || cp == 855 || cp == 857 || cp == 860 || cp == 861 || cp == 862 || cp == 863 ||
        cp == 865 || cp == 866 || cp == 869) { snprintf(b, sizeof b, "CP%u", cp); return b; }
    return NULL;
}

static int ic_conv(iconv_t ic, const uint8_t* in, size_t n, uint16_t* out) {
    char* ip = (char*)in;
    char* op = (char*)out;
    size_t il = n, ol = 8;
    iconv(ic, NULL, NULL, NULL, NULL);
    if (iconv(ic, &ip, &il, &op, &ol) == (size_t)-1 || il) return -1;
    return (int)((8 - ol) / 2);
}

static cpinfo_t* cp_get(uint32_t cp) {
    cp = cp_real(cp);
    if (cp == 65001 || cp == 65000 || cp == 1200 || cp == 1201) return NULL;
    pthread_mutex_lock(&cp_m);
    for (cpinfo_t* c = cps; c; c = c->next) if (c->cp == cp) { pthread_mutex_unlock(&cp_m); return c; }
    const char* nm = iconv_name(cp);
    if (!nm && cp != 1252) { pthread_mutex_unlock(&cp_m); return NULL; }
    cpinfo_t* c = calloc(1, sizeof *c);
    if (!c) { pthread_mutex_unlock(&cp_m); return NULL; }
    c->cp = cp;
    c->udef = cp == 932 ? 0x30fb : 0x3f;
    if (cp == 1252 || cp == 437) {
        for (int i = 0; i < 128; i++) c->sb[i] = (uint16_t)i;
        for (int i = 128; i < 256; i++) c->sb[i] = cp == 437 ? cp437_hi[i - 128] : i < 160 ? cp1252_hi[i - 128] : (uint16_t)i;
    } else {
        iconv_t ic = iconv_open("UTF-16LE", nm);
        if (ic == (iconv_t)-1) { free(c); pthread_mutex_unlock(&cp_m); return NULL; }
        for (int i = 0; i < 256; i++) {
            uint8_t b = (uint8_t)i;
            uint16_t w[4];
            char* ip = (char*)&b;
            char* op = (char*)w;
            size_t il = 1, ol = 8;
            iconv(ic, NULL, NULL, NULL, NULL);
            size_t r = iconv(ic, &ip, &il, &op, &ol);
            if (r != (size_t)-1 && !il && ol < 8) c->sb[i] = w[0];
            else if (r == (size_t)-1 && errno == EINVAL) { c->lead[i] = 1; c->dbcs = 1; c->sb[i] = 0; }
            else c->sb[i] = i < 0x80 ? (uint16_t)i : c->udef;
        }
        if (c->dbcs) {
            c->mb2w = calloc(65536, 2);
            if (!c->mb2w) { iconv_close(ic); free(c); pthread_mutex_unlock(&cp_m); return NULL; }
            for (int l = 0; l < 256; l++) {
                if (!c->lead[l]) continue;
                for (int t = 0; t < 256; t++) {
                    uint8_t p[2] = { (uint8_t)l, (uint8_t)t };
                    uint16_t w[4];
                    if (ic_conv(ic, p, 2, w) == 1) c->mb2w[l << 8 | t] = w[0];
                }
            }
        }
        iconv_close(ic);
    }
    c->w2mb = calloc(65536, 2);
    if (!c->w2mb) { free(c->mb2w); free(c); pthread_mutex_unlock(&cp_m); return NULL; }
    for (int i = 255; i >= 0; i--) if (!c->lead[i] && (c->sb[i] != c->udef || i == 0x3f || (c->udef == 0x3f && i == 0x3f))) {
        if (!c->w2mb[c->sb[i]] || c->sb[i] == i) c->w2mb[c->sb[i]] = (uint16_t)i;
    }
    c->w2mb[0] = 0;
    if (c->dbcs)
        for (int k = 65535; k >= 256; k--) if (c->mb2w[k] && !c->w2mb[c->mb2w[k]]) c->w2mb[c->mb2w[k]] = (uint16_t)k;
    c->next = cps;
    cps = c;
    pthread_mutex_unlock(&cp_m);
    return c;
}

int k32_w_to_acp(uint16_t w, uint8_t* out) {
    cpinfo_t* c = cp_get(1252);
    uint16_t m = c->w2mb[w];
    if (!m && w) return 0;
    *out = (uint8_t)m;
    return 1;
}

static int valid_cp(uint32_t cp) {
    cp = cp_real(cp);
    return cp == 65001 || cp == 65000 || cp_get(cp) != NULL;
}

typedef struct { uint16_t base; uint16_t accent; } decomp_t;
static _Atomic(decomp_t) dtab[65536];
static decomp_t decomp(uint16_t ch) {
    if (ch < 0xc0) return (decomp_t){ ch, 0 };
    decomp_t d = dtab[ch];
    if (d.base) return d;
    d.base = ch;
    d.accent = 0;
    if (ch >= 0xd800 && ch < 0xe000) { dtab[ch] = d; return d; }
    UniChar u = ch;
    CFMutableStringRef s = CFStringCreateMutable(NULL, 0);
    if (!s) return d;
    CFStringAppendCharacters(s, &u, 1);
    CFStringNormalize(s, kCFStringNormalizationFormD);
    CFIndex n = CFStringGetLength(s);
    if (n >= 2) {
        UniChar b[8];
        CFStringGetCharacters(s, CFRangeMake(0, n < 8 ? n : 8), b);
        d.base = b[0];
        uint16_t acc = 0;
        for (CFIndex i = 1; i < n && i < 8; i++) acc = (uint16_t)(acc * 31 + b[i]);
        d.accent = acc ? acc : 1;
    }
    CFRelease(s);
    dtab[ch] = d;
    return d;
}

// macOS is asked once for each letter. Halo 4 changes long buffers, mostly what lies behind the end of the text, and asking
// every time took 8% of the turn on Haven with four players (work/reports/64).
static uint16_t upper_of[65536], lower_of[65536];
static uint16_t ask_upper(uint16_t c) {
    if (c < 0x80) return c >= 'a' && c <= 'z' ? c - 32 : c;
    if (c == 0xdf || c == 0x131 || c == 0x130 || c == 0x17f) return c;
    if (c == 0xff) return 0x178;
    if (c >= 0xe0 && c <= 0xfe && c != 0xf7) return c - 32;
    wint_t r = towupper_l(c, uloc);
    return r < 0x10000 ? (uint16_t)r : c;
}
static uint16_t ask_lower(uint16_t c) {
    if (c < 0x80) return c >= 'A' && c <= 'Z' ? c + 32 : c;
    if (c == 0x130 || c == 0x131) return c;
    if (c >= 0xc0 && c <= 0xde && c != 0xd7) return c + 32;
    wint_t r = towlower_l(c, uloc);
    return r < 0x10000 ? (uint16_t)r : c;
}
static void ask_all(void) {
    nls_init();
    for (int c = 0; c < 65536; c++) {
        upper_of[c] = ask_upper((uint16_t)c);
        lower_of[c] = ask_lower((uint16_t)c);
    }
}
static pthread_once_t asked = PTHREAD_ONCE_INIT;
static uint16_t wupper(uint16_t c) { pthread_once(&asked, ask_all); return upper_of[c]; }
static uint16_t wlower(uint16_t c) { pthread_once(&asked, ask_all); return lower_of[c]; }

static uint16_t ctype1(uint16_t c) {
    nls_init();
    uint16_t t = 0;
    if (c >= 0xd800 && c < 0xe000) return 0;
    int alpha = c < 0x80 ? ((c | 32) >= 'a' && (c | 32) <= 'z') : iswalpha_l(c, uloc);
    if (c < 0x80 ? (c >= 'A' && c <= 'Z') : iswupper_l(c, uloc)) t |= 0x001;
    if (c < 0x80 ? (c >= 'a' && c <= 'z') : iswlower_l(c, uloc)) t |= 0x002;
    if (c >= '0' && c <= '9') t |= 0x004;
    if (c < 0x80 ? (c == ' ' || (c >= 9 && c <= 13)) : iswspace_l(c, uloc)) t |= 0x008;
    if (c < 0x80 ? (c > 32 && c < 127 && !alpha && !(c >= '0' && c <= '9')) : iswpunct_l(c, uloc)) t |= 0x010;
    if (c < 32 || (c >= 127 && c < 160)) t |= 0x020;
    if (c == ' ' || c == '\t' || c == 0xa0 || c == 0x3000) t |= 0x040;
    if ((c >= '0' && c <= '9') || ((c | 32) >= 'a' && (c | 32) <= 'f')) t |= 0x080;
    if (alpha) t |= 0x100;
    if (t || iswprint_l(c, uloc)) t |= 0x200;
    return t;
}

typedef struct { uint32_t pri; uint16_t sec, ter; uint8_t ignored, pos; } skey;
static int sort_key(const uint16_t* s, int n, uint32_t flags, skey* out, int cap) {
    int k = 0;
    int word = !(flags & 0x1000);
    for (int i = 0; i < n && k < cap - 2; i++) {
        uint16_t c = s[i];
        skey e = { 0, 0, 0, 0, (uint8_t)(i < 255 ? i : 255) };
        uint16_t t = ctype1(c);
        if (!(t & 0x200) || (t & 0x020)) continue;
        if (c >= 0x300 && c < 0x370) { if (k && !(flags & 2)) out[k - 1].sec = (uint16_t)(out[k - 1].sec * 31 + c); continue; }
        if (word && (c == '-' || c == '\'' || c == 0xad || c == 0x2010 || c == 0x2011)) {
            if (flags & 4) continue;
            e.ignored = 1;
            e.pri = c;
            out[k++] = e;
            continue;
        }
        if ((flags & 4) && (t & 0x018) && !(t & 0x100)) continue;
        if (t & 0x100) {
            decomp_t d = decomp(c);
            uint16_t b = wlower(d.base);
            int up = (t & 1) || (b != d.base && wlower(d.base) != d.base && !(t & 2));
            if (c == 0xdf || c == 0x1e9e) {
                skey a = { 0x3000 + 's', 0, (uint16_t)(c == 0x1e9e), 0, e.pos };
                out[k++] = a;
                out[k++] = a;
                continue;
            }
            if (c == 0xe6 || c == 0xc6 || c == 0x153 || c == 0x152) {
                skey a = { 0x3000 + 'a', 0, (uint16_t)(c == 0xc6 || c == 0x152), 0, e.pos };
                skey z = { 0x3000 + (c == 0xe6 || c == 0xc6 ? 'e' : 'e'), 0, a.ter, 0, e.pos };
                if (c == 0x153 || c == 0x152) a.pri = 0x3000 + 'o';
                out[k++] = a;
                out[k++] = z;
                continue;
            }
            e.pri = b < 0x80 ? 0x3000u + b : 0x10000u + b;
            e.sec = d.accent;
            e.ter = (uint16_t)up;
        } else if (t & 0x004) e.pri = 0x2000u + c;
        else if (c >= 0x3040) e.pri = 0x10000u + c;
        else e.pri = 0x1000u + c;
        out[k++] = e;
    }
    return k;
}

static uint16_t* a2w(uint32_t cp, const char* s, int n, int* outn) {
    cpinfo_t* c = cp_get(cp);
    if (n < 0) n = (int)strlen(s);
    uint16_t* w = malloc(((size_t)n + 1) * 2);
    if (!w) { *outn = 0; SETERR(8); return NULL; }
    int o = 0;
    for (int i = 0; i < n; i++) {
        uint8_t ch = (uint8_t)s[i];
        if (c && c->lead[ch] && i + 1 < n) { w[o++] = c->mb2w[ch << 8 | (uint8_t)s[i + 1]] ? c->mb2w[ch << 8 | (uint8_t)s[i + 1]] : c->udef; i++; }
        else w[o++] = c ? c->sb[ch] : ch;
    }
    w[o] = 0;
    *outn = o;
    return w;
}

static int utf8_decode(const uint8_t* s, int n, uint16_t* out, int strict, int* bad) {
    int o = 0;
    *bad = 0;
    for (int i = 0; i < n;) {
        uint8_t b = s[i];
        if (b < 0x80) { if (out) out[o] = b; o++; i++; continue; }
        int need = 0;
        uint32_t cp = 0, lo = 0x80, hi = 0xbf;
        if (b >= 0xc2 && b <= 0xdf) { need = 1; cp = b & 31; }
        else if (b >= 0xe0 && b <= 0xef) { need = 2; cp = b & 15; if (b == 0xe0) lo = 0xa0; if (b == 0xed) hi = 0x9f; }
        else if (b >= 0xf0 && b <= 0xf4) { need = 3; cp = b & 7; if (b == 0xf0) lo = 0x90; if (b == 0xf4) hi = 0x8f; }
        else { *bad = 1; if (strict) return -1; if (out) out[o] = 0xfffd; o++; i++; continue; }
        int k = 1;
        for (; k <= need && i + k < n; k++) {
            uint8_t t = s[i + k];
            uint32_t l = k == 1 ? lo : 0x80, h = k == 1 ? hi : 0xbf;
            if (t < l || t > h) break;
            cp = cp << 6 | (t & 63);
        }
        if (k <= need) { *bad = 1; if (strict) return -1; if (out) out[o] = 0xfffd; o++; i += k; continue; }
        i += need + 1;
        if (cp >= 0x10000) {
            cp -= 0x10000;
            if (out) { out[o] = (uint16_t)(0xd800 + (cp >> 10)); out[o + 1] = (uint16_t)(0xdc00 + (cp & 0x3ff)); }
            o += 2;
        } else { if (out) out[o] = (uint16_t)cp; o++; }
    }
    return o;
}

static int mb2wc(uint32_t cp, uint32_t flags, const uint8_t* src, int n, uint16_t* dst, int cap) {
    if (!src || n == 0 || cap < 0 || (cap && !dst)) { SETERR(87); return 0; }
    cp = cp_real(cp);
    if (!valid_cp(cp)) { SETERR(87); return 0; }
    if (cp == 65001 && (flags & ~8u)) { SETERR(1004); return 0; }
    int len = n < 0 ? (int)strlen((const char*)src) + 1 : n;
    uint16_t local[512];
    size_t bytes = ((size_t)len + 2) * 4;
    uint16_t* tmp = bytes <= sizeof local ? local : malloc(bytes);
    if (!tmp) { SETERR(8); return 0; }
    int o = 0, bad = 0;
    if (cp == 65001) {
        o = utf8_decode(src, len, tmp, (flags & 8) != 0, &bad);
        if (o < 0) { if (tmp != local) free(tmp); SETERR(1113); return 0; }
    } else if (cp == 65000) {
        iconv_t ic = iconv_open("UTF-16LE", "UTF-7");
        if (ic == (iconv_t)-1) { if (tmp != local) free(tmp); SETERR(1113); return 0; }
        char* ip = (char*)src;
        char* op = (char*)tmp;
        size_t il = (size_t)len, ol = ((size_t)len + 2) * 4;
        iconv(ic, &ip, &il, &op, &ol);
        iconv_close(ic);
        o = (int)((((size_t)len + 2) * 4 - ol) / 2);
    } else {
        cpinfo_t* c = cp_get(cp);
        for (int i = 0; i < len; i++) {
            uint8_t ch = src[i];
            if (c->lead[ch]) {
                if (i + 1 >= len) { if (flags & 8) { if (tmp != local) free(tmp); SETERR(1113); return 0; } tmp[o++] = c->udef; continue; }
                uint16_t w = c->mb2w[ch << 8 | src[i + 1]];
                if (!w) { if (flags & 8) { if (tmp != local) free(tmp); SETERR(1113); return 0; } w = c->udef; }
                tmp[o++] = w;
                i++;
            } else tmp[o++] = c->sb[ch];
        }
    }
    if (!cap) { if (tmp != local) free(tmp); return o; }
    if (o > cap) { memcpy(dst, tmp, (size_t)cap * 2); if (tmp != local) free(tmp); SETERR(122); return 0; }
    memcpy(dst, tmp, (size_t)o * 2);
    if (tmp != local) free(tmp);
    return o;
}

static int wc2mb(uint32_t cp, uint32_t flags, const uint16_t* src, int n, uint8_t* dst, int cap, const char* defc, int* used) {
    if (!src || n == 0 || cap < 0 || (cap && !dst)) { SETERR(87); return 0; }
    cp = cp_real(cp);
    if (!valid_cp(cp)) { SETERR(87); return 0; }
    if (cp == 65001 && (defc || used)) { SETERR(87); return 0; }
    int len = n < 0 ? (int)k32_wlen(src) + 1 : n;
    uint8_t local[512];
    size_t bytes = (size_t)len * 4 + 4;
    uint8_t* tmp = bytes <= sizeof local ? local : malloc(bytes);
    if (!tmp) { SETERR(8); return 0; }
    int o = 0, any = 0;
    if (cp == 65001 || cp == 65000) {
        for (int i = 0; i < len; i++) {
            uint32_t ch = src[i];
            if (ch >= 0xd800 && ch < 0xdc00 && i + 1 < len && src[i + 1] >= 0xdc00 && src[i + 1] < 0xe000) { ch = 0x10000 + ((ch - 0xd800) << 10) + (src[i + 1] - 0xdc00); i++; }
            else if (ch >= 0xd800 && ch < 0xe000) { if (flags & 0x80) { if (tmp != local) free(tmp); SETERR(1113); return 0; } ch = 0xfffd; }
            if (ch < 0x80) tmp[o++] = (uint8_t)ch;
            else if (ch < 0x800) { tmp[o++] = (uint8_t)(0xc0 | ch >> 6); tmp[o++] = (uint8_t)(0x80 | (ch & 63)); }
            else if (ch < 0x10000) { tmp[o++] = (uint8_t)(0xe0 | ch >> 12); tmp[o++] = (uint8_t)(0x80 | ((ch >> 6) & 63)); tmp[o++] = (uint8_t)(0x80 | (ch & 63)); }
            else { tmp[o++] = (uint8_t)(0xf0 | ch >> 18); tmp[o++] = (uint8_t)(0x80 | ((ch >> 12) & 63)); tmp[o++] = (uint8_t)(0x80 | ((ch >> 6) & 63)); tmp[o++] = (uint8_t)(0x80 | (ch & 63)); }
        }
    } else {
        cpinfo_t* c = cp_get(cp);
        uint8_t dch = defc ? (uint8_t)defc[0] : '?';
        for (int i = 0; i < len; i++) {
            uint16_t w = src[i];
            uint16_t m = c->w2mb[w];
            if (!m && w) {
                if (!(flags & 0x400)) {
                    decomp_t d = decomp(w);
                    if (d.base != w && c->w2mb[d.base] && d.base < 0x80) m = c->w2mb[d.base];
                }
                if (!m) { m = dch; any = 1; }
            }
            if (m > 0xff) { tmp[o++] = (uint8_t)(m >> 8); tmp[o++] = (uint8_t)m; }
            else tmp[o++] = (uint8_t)m;
        }
    }
    if (used) *used = any;
    if (!cap) { if (tmp != local) free(tmp); return o; }
    if (o > cap) { memcpy(dst, tmp, (size_t)cap); if (tmp != local) free(tmp); SETERR(122); return 0; }
    memcpy(dst, tmp, (size_t)o);
    if (tmp != local) free(tmp);
    return o;
}

int k32_cp_a2w(uint32_t cp, const char* s, int n, uint16_t* out, int cap) { return mb2wc(cp, 0, (const uint8_t*)s, n, out, cap); }
int k32_cp_w2a(uint32_t cp, const uint16_t* s, int n, char* out, int cap) { return wc2mb(cp, 0, s, n, (uint8_t*)out, cap, NULL, NULL); }
int k32_cp_valid(uint32_t cp) { return valid_cp(cp); }
int k32_cp_lead(uint32_t cp, uint8_t b) { cpinfo_t* ci = cp_get(cp); return ci && ci->lead[b]; }
static void h_MultiByteToWideChar(y0_ctx* c) { RET(c, (uint32_t)mb2wc((uint32_t)c->rcx, (uint32_t)c->rdx, (const uint8_t*)c->r8, (int32_t)c->r9, (uint16_t*)ARG(c, 4), (int32_t)ARG(c, 5))); }
static void h_WideCharToMultiByte(y0_ctx* c) {
    int used = 0;
    int* up = ARG(c, 7) ? &used : NULL;
    int r = wc2mb((uint32_t)c->rcx, (uint32_t)c->rdx, (const uint16_t*)c->r8, (int32_t)c->r9, (uint8_t*)ARG(c, 4), (int32_t)ARG(c, 5), (const char*)ARG(c, 6), up);
    if (ARG(c, 7)) *(uint32_t*)ARG(c, 7) = (uint32_t)used;
    RET(c, (uint32_t)r);
}

static void h_GetACP(y0_ctx* c) { RET(c, 1252); }
static void h_GetOEMCP(y0_ctx* c) { RET(c, 437); }
static void h_IsValidCodePage(y0_ctx* c) { uint32_t cp = (uint32_t)c->rcx; RET(c, cp > 3 && cp != 42 && valid_cp(cp)); }
static void fill_cpinfo(uint32_t cp, uint8_t* o) {
    memset(o, 0, 18);
    cp = cp_real(cp);
    cpinfo_t* ci = cp_get(cp);
    *(uint32_t*)o = cp == 65001 ? 4 : cp == 65000 ? 5 : ci && ci->dbcs ? 2 : 1;
    o[4] = '?';
    if (ci && ci->dbcs) {
        int k = 0;
        for (int i = 0; i < 256 && k < 10; i++)
            if (ci->lead[i]) {
                int j = i;
                while (j + 1 < 256 && ci->lead[j + 1]) j++;
                o[6 + k++] = (uint8_t)i;
                o[6 + k++] = (uint8_t)j;
                i = j;
            }
    }
}
static void h_GetCPInfo(y0_ctx* c) {
    if (!valid_cp((uint32_t)c->rcx) || (uint32_t)c->rcx == 1200) { SETERR(87); RET(c, 0); return; }
    fill_cpinfo((uint32_t)c->rcx, (uint8_t*)c->rdx);
    RET(c, 1);
}

static uint32_t cmp_flags(uint32_t f) {
    uint32_t r = f & 0x1007;
    if (f & 0x10) r |= 1;
    if (f & 0x10000000) r |= 1;
    if (f & 0x20000) r |= 2;
    return r;
}

static int lcmap(uint32_t flags, const uint16_t* src, int n, uint16_t* dst, int cap) {
    if (!src || !n || cap < 0 || (cap && !dst)) { SETERR(87); return 0; }
    if (n < 0) n = (int)k32_wlen(src) + 1;
    if (flags & 0x400) {
        skey k[512];
        int nk = sort_key(src, n < 500 ? n : 500, cmp_flags(flags), k, 512);
        uint8_t buf[4096];
        int o = 0;
        for (int i = 0; i < nk; i++) if (!k[i].ignored) { buf[o++] = (uint8_t)(k[i].pri >> 8); buf[o++] = (uint8_t)k[i].pri; }
        buf[o++] = 1;
        for (int i = 0; i < nk; i++) if (k[i].sec) { buf[o++] = (uint8_t)(k[i].sec >> 8 | 2); buf[o++] = (uint8_t)k[i].sec; }
        buf[o++] = 1;
        for (int i = 0; i < nk; i++) if (k[i].ter) buf[o++] = 0x12;
        buf[o++] = 1;
        buf[o++] = 1;
        buf[o++] = 0;
        if (!cap) return o;
        if (o > cap) { SETERR(122); return 0; }
        memcpy(dst, buf, (size_t)o);
        return o;
    }
    if (!cap) return n;
    if (n > cap) { SETERR(122); return 0; }
    if ((flags & 0xf00b00) == 0x200) {
        pthread_once(&asked, ask_all);
        for (int i = 0; i < n; i++) dst[i] = upper_of[src[i]];
        return n;
    }
    for (int i = 0; i < n; i++) {
        uint16_t ch = src[i];
        if (flags & 0x100) ch = wlower(ch);
        if (flags & 0x200) ch = wupper(ch);
        if ((flags & 0x800000) && ch >= 0x21 && ch <= 0x7e) ch = (uint16_t)(ch + 0xfee0);
        if ((flags & 0x800000) && ch == 0x20) ch = 0x3000;
        if ((flags & 0x400000) && ch >= 0xff01 && ch <= 0xff5e) ch = (uint16_t)(ch - 0xfee0);
        if ((flags & 0x400000) && ch == 0x3000) ch = 0x20;
        if ((flags & 0x100000) && ch >= 0x30a1 && ch <= 0x30f6) ch = (uint16_t)(ch - 0x60);
        if ((flags & 0x200000) && ch >= 0x3041 && ch <= 0x3096) ch = (uint16_t)(ch + 0x60);
        if (flags & 0x800) ch = (uint16_t)(ch << 8 | ch >> 8);
        dst[i] = ch;
    }
    return n;
}
static void h_LCMapStringW(y0_ctx* c) { RET(c, (uint32_t)lcmap((uint32_t)c->rdx, (const uint16_t*)c->r8, (int32_t)c->r9, (uint16_t*)ARG(c, 4), (int32_t)ARG(c, 5))); }
static void h_LCMapStringEx(y0_ctx* c) { RET(c, (uint32_t)lcmap((uint32_t)c->rdx, (const uint16_t*)c->r8, (int32_t)c->r9, (uint16_t*)ARG(c, 4), (int32_t)ARG(c, 5))); }
static void h_LCMapStringA(y0_ctx* c) {
    int32_t l = (int32_t)c->r9, cap = (int32_t)ARG(c, 5);
    if (!c->r8 || !l || cap < 0 || (cap && !ARG(c, 4))) { SETERR(87); RET(c, 0); return; }
    uint32_t flags = (uint32_t)c->rdx;
    int n;
    uint16_t* w = a2w(0, (const char*)c->r8, l < 0 ? (int)strlen((const char*)c->r8) + 1 : l, &n);
    if (!w) { RET(c, 0); return; }
    uint16_t* o = malloc(((size_t)n + 1) * 2 + 8192);
    if (!o) { free(w); SETERR(8); RET(c, 0); return; }
    int r = lcmap(flags, w, n, o, (flags & 0x400) ? 8192 : n);
    if (flags & 0x400) {
        if (cap && r > cap) { SETERR(122); r = 0; } else if (cap) memcpy((void*)ARG(c, 4), o, (size_t)r);
    } else {
        int used;
        r = wc2mb(0, 0, o, r, (uint8_t*)ARG(c, 4), cap, NULL, &used);
    }
    free(w);
    free(o);
    RET(c, (uint32_t)r);
}

static void string_type(uint32_t type, const uint16_t* s, int n, uint16_t* out) {
    if (n < 0) n = (int)k32_wlen(s) + 1;
    for (int i = 0; i < n; i++) {
        uint16_t ch = s[i];
        if (type == 1) out[i] = ctype1(ch);
        else if (type == 2) {
            uint16_t t = ctype1(ch);
            out[i] = (t & 0x100) ? 1 : (t & 0x004) ? 3 : (t & 0x008) ? 10 : (t & 0x010) ? 11 : 0;
        } else {
            uint16_t t = ctype1(ch), r = 0;
            if (t & 0x100) r |= 0x8000;
            if (ch >= 0x300 && ch < 0x370) r |= 0x0001 | 0x0002;
            if (ch >= 0xff00 && ch <= 0xffef) r |= 0x0080;
            if (ch >= 0x3040 && ch <= 0x309f) r |= 0x0020;
            if (ch >= 0x30a0 && ch <= 0x30ff) r |= 0x0010;
            if (ch >= 0x4e00 && ch <= 0x9fff) r |= 0x0100;
            if (t & 0x200) r |= 0x8000 & r;
            out[i] = r;
        }
    }
}
static void h_GetStringTypeW(y0_ctx* c) { if (!c->rdx || !c->r9) { SETERR(87); RET(c, 0); return; } string_type((uint32_t)c->rcx, (const uint16_t*)c->rdx, (int32_t)c->r8, (uint16_t*)c->r9); RET(c, 1); }
static int string_type_a(uint32_t type, const char* s, int n, uint16_t* out) {
    int wn;
    uint16_t* w = a2w(0, s, n < 0 ? (int)strlen(s) + 1 : n, &wn);
    if (!w) return 0;
    string_type(type, w, wn, out);
    free(w);
    return 1;
}
static void h_GetStringTypeA(y0_ctx* c) { if (!c->r8 || !ARG(c, 4)) { SETERR(87); RET(c, 0); return; } RET(c, string_type_a((uint32_t)c->rdx, (const char*)c->r8, (int32_t)c->r9, (uint16_t*)ARG(c, 4))); }

typedef struct {
    uint32_t lcid;
    const char *name, *lang, *ctry, *iso1, *iso3, *c2, *c3;
    uint32_t ansi, oem;
    const char *native, *nctry, *dec, *thou, *sdate, *ldate, *tfmt, *cur, *intl;
} locdef;
static const locdef locs[] = {
    { 0x409, "en-US", "English", "United States", "en", "eng", "US", "USA", 1252, 437, "English", "United States", ".", ",", "M/d/yyyy", "dddd, MMMM d, yyyy", "h:mm:ss tt", "$", "USD" },
    { 0x809, "en-GB", "English", "United Kingdom", "en", "eng", "GB", "GBR", 1252, 850, "English", "United Kingdom", ".", ",", "dd/MM/yyyy", "dd MMMM yyyy", "HH:mm:ss", "\xc2\xa3", "GBP" },
    { 0xc09, "en-AU", "English", "Australia", "en", "eng", "AU", "AUS", 1252, 850, "English", "Australia", ".", ",", "d/MM/yyyy", "dddd, d MMMM yyyy", "h:mm:ss tt", "$", "AUD" },
    { 0x1009, "en-CA", "English", "Canada", "en", "eng", "CA", "CAN", 1252, 850, "English", "Canada", ".", ",", "yyyy-MM-dd", "MMMM d, yyyy", "h:mm:ss tt", "$", "CAD" },
    { 0x407, "de-DE", "German", "Germany", "de", "deu", "DE", "DEU", 1252, 850, "Deutsch", "Deutschland", ",", ".", "dd.MM.yyyy", "dddd, d. MMMM yyyy", "HH:mm:ss", "\xe2\x82\xac", "EUR" },
    { 0x40c, "fr-FR", "French", "France", "fr", "fra", "FR", "FRA", 1252, 850, "fran\xc3\xa7" "ais", "France", ",", "\xe2\x80\xaf", "dd/MM/yyyy", "dddd d MMMM yyyy", "HH:mm:ss", "\xe2\x82\xac", "EUR" },
    { 0xc0a, "es-ES", "Spanish", "Spain", "es", "spa", "ES", "ESP", 1252, 850, "espa\xc3\xb1ol", "Espa\xc3\xb1" "a", ",", ".", "dd/MM/yyyy", "dddd, d' de 'MMMM' de 'yyyy", "H:mm:ss", "\xe2\x82\xac", "EUR" },
    { 0x80a, "es-MX", "Spanish", "Mexico", "es", "spa", "MX", "MEX", 1252, 850, "espa\xc3\xb1ol", "M\xc3\xa9xico", ".", ",", "dd/MM/yyyy", "dddd, d' de 'MMMM' de 'yyyy", "hh:mm:ss tt", "$", "MXN" },
    { 0x410, "it-IT", "Italian", "Italy", "it", "ita", "IT", "ITA", 1252, 850, "italiano", "Italia", ",", ".", "dd/MM/yyyy", "dddd d MMMM yyyy", "HH:mm:ss", "\xe2\x82\xac", "EUR" },
    { 0x416, "pt-BR", "Portuguese", "Brazil", "pt", "por", "BR", "BRA", 1252, 850, "portugu\xc3\xaas", "Brasil", ",", ".", "dd/MM/yyyy", "dddd, d' de 'MMMM' de 'yyyy", "HH:mm:ss", "R$", "BRL" },
    { 0x816, "pt-PT", "Portuguese", "Portugal", "pt", "por", "PT", "PRT", 1252, 850, "portugu\xc3\xaas", "Portugal", ",", "\xc2\xa0", "dd/MM/yyyy", "dddd, d' de 'MMMM' de 'yyyy", "HH:mm:ss", "\xe2\x82\xac", "EUR" },
    { 0x413, "nl-NL", "Dutch", "Netherlands", "nl", "nld", "NL", "NLD", 1252, 850, "Nederlands", "Nederland", ",", ".", "d-M-yyyy", "dddd d MMMM yyyy", "HH:mm:ss", "\xe2\x82\xac", "EUR" },
    { 0x419, "ru-RU", "Russian", "Russia", "ru", "rus", "RU", "RUS", 1251, 866, "\xd1\x80\xd1\x83\xd1\x81\xd1\x81\xd0\xba\xd0\xb8\xd0\xb9", "\xd0\xa0\xd0\xbe\xd1\x81\xd1\x81\xd0\xb8\xd1\x8f", ",", "\xc2\xa0", "dd.MM.yyyy", "d MMMM yyyy '\xd0\xb3.'", "H:mm:ss", "\xe2\x82\xbd", "RUB" },
    { 0x415, "pl-PL", "Polish", "Poland", "pl", "pol", "PL", "POL", 1250, 852, "polski", "Polska", ",", "\xc2\xa0", "dd.MM.yyyy", "dddd, d MMMM yyyy", "HH:mm:ss", "z\xc5\x82", "PLN" },
    { 0x405, "cs-CZ", "Czech", "Czechia", "cs", "ces", "CZ", "CZE", 1250, 852, "\xc4\x8d" "e\xc5\xa1tina", "\xc4\x8c" "esko", ",", "\xc2\xa0", "dd.MM.yyyy", "dddd d. MMMM yyyy", "H:mm:ss", "K\xc4\x8d", "CZK" },
    { 0x41f, "tr-TR", "Turkish", "Turkey", "tr", "tur", "TR", "TUR", 1254, 857, "T\xc3\xbcrk\xc3\xa7" "e", "T\xc3\xbcrkiye", ",", ".", "d.MM.yyyy", "d MMMM yyyy dddd", "HH:mm:ss", "\xe2\x82\xba", "TRY" },
    { 0x408, "el-GR", "Greek", "Greece", "el", "ell", "GR", "GRC", 1253, 737, "\xce\x95\xce\xbb\xce\xbb\xce\xb7\xce\xbd\xce\xb9\xce\xba\xce\xac", "\xce\x95\xce\xbb\xce\xbb\xce\xac\xce\xb4\xce\xb1", ",", ".", "d/M/yyyy", "dddd, d MMMM yyyy", "h:mm:ss tt", "\xe2\x82\xac", "EUR" },
    { 0x41d, "sv-SE", "Swedish", "Sweden", "sv", "swe", "SE", "SWE", 1252, 850, "svenska", "Sverige", ",", "\xc2\xa0", "yyyy-MM-dd", "'den 'd MMMM yyyy", "HH:mm:ss", "kr", "SEK" },
    { 0x406, "da-DK", "Danish", "Denmark", "da", "dan", "DK", "DNK", 1252, 850, "dansk", "Danmark", ",", ".", "dd-MM-yyyy", "d. MMMM yyyy", "HH:mm:ss", "kr.", "DKK" },
    { 0x414, "nb-NO", "Norwegian Bokm\xc3\xa5l", "Norway", "nb", "nob", "NO", "NOR", 1252, 850, "norsk bokm\xc3\xa5l", "Norge", ",", "\xc2\xa0", "dd.MM.yyyy", "d. MMMM yyyy", "HH:mm:ss", "kr", "NOK" },
    { 0x40b, "fi-FI", "Finnish", "Finland", "fi", "fin", "FI", "FIN", 1252, 850, "suomi", "Suomi", ",", "\xc2\xa0", "d.M.yyyy", "dddd d. MMMM yyyy", "H:mm:ss", "\xe2\x82\xac", "EUR" },
    { 0x411, "ja-JP", "Japanese", "Japan", "ja", "jpn", "JP", "JPN", 932, 932, "\xe6\x97\xa5\xe6\x9c\xac\xe8\xaa\x9e", "\xe6\x97\xa5\xe6\x9c\xac", ".", ",", "yyyy/MM/dd", "yyyy'\xe5\xb9\xb4'M'\xe6\x9c\x88'd'\xe6\x97\xa5'", "H:mm:ss", "\xc2\xa5", "JPY" },
    { 0x412, "ko-KR", "Korean", "Korea", "ko", "kor", "KR", "KOR", 949, 949, "\xed\x95\x9c\xea\xb5\xad\xec\x96\xb4", "\xeb\x8c\x80\xed\x95\x9c\xeb\xaf\xbc\xea\xb5\xad", ".", ",", "yyyy-MM-dd", "yyyy'\xeb\x85\x84' M'\xec\x9b\x94' d'\xec\x9d\xbc' dddd", "tt h:mm:ss", "\xe2\x82\xa9", "KRW" },
    { 0x804, "zh-CN", "Chinese", "China", "zh", "zho", "CN", "CHN", 936, 936, "\xe4\xb8\xad\xe6\x96\x87", "\xe4\xb8\xad\xe5\x9b\xbd", ".", ",", "yyyy/M/d", "yyyy'\xe5\xb9\xb4'M'\xe6\x9c\x88'd'\xe6\x97\xa5'", "H:mm:ss", "\xc2\xa5", "CNY" },
    { 0x404, "zh-TW", "Chinese", "Taiwan", "zh", "zho", "TW", "TWN", 950, 950, "\xe4\xb8\xad\xe6\x96\x87", "\xe5\x8f\xb0\xe7\x81\xa3", ".", ",", "yyyy/M/d", "yyyy'\xe5\xb9\xb4'M'\xe6\x9c\x88'd'\xe6\x97\xa5'", "tt hh:mm:ss", "$", "TWD" },
    { 0x7f, "", "Invariant Language", "Invariant Country", "iv", "IVL", "IV", "IVC", 1252, 437, "Invariant Language", "Invariant Country", ".", ",", "MM/dd/yyyy", "dddd, dd MMMM yyyy", "HH:mm:ss", "\xc2\xa4", "XDR" },
};
static const char* const days[7] = { "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday" };
static const char* const months[12] = { "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December" };

#define NLOCS (sizeof locs / sizeof *locs)
static const locdef* loc_match(const char* name) {
    char b[64];
    snprintf(b, sizeof b, "%s", name);
    for (char* p = b; *p; p++) if (*p == '_') *p = '-';
    char* at = strchr(b, '@');
    if (at) *at = 0;
    if (!strncasecmp(b, "zh-Hans", 7)) snprintf(b, sizeof b, "zh-CN");
    else if (!strncasecmp(b, "zh-Hant", 7)) snprintf(b, sizeof b, "zh-TW");
    for (size_t i = 0; i + 1 < NLOCS; i++) if (!strcasecmp(locs[i].name, b)) return &locs[i];
    char lang[8] = { 0 };
    size_t n = strcspn(b, "-");
    if (n == 0 || n >= sizeof lang) return NULL;
    memcpy(lang, b, n);
    for (size_t i = 0; i + 1 < NLOCS; i++) if (!strcasecmp(locs[i].iso1, lang)) return &locs[i];
    return NULL;
}
static const locdef* user_locdef, *ui_locdef[8];
static int n_ui;
static pthread_once_t user_once = PTHREAD_ONCE_INIT;
static void user_init(void) {
    char id[64] = "en-US";
    {
        CFLocaleRef cl = CFLocaleCopyCurrent();
        CFStringRef lang = CFLocaleGetValue(cl, kCFLocaleLanguageCode), ctry = CFLocaleGetValue(cl, kCFLocaleCountryCode);
        char l[16] = "en", r[16] = "";
        if (lang) CFStringGetCString(lang, l, sizeof l, kCFStringEncodingUTF8);
        if (ctry) CFStringGetCString(ctry, r, sizeof r, kCFStringEncodingUTF8);
        snprintf(id, sizeof id, "%s%s%s", l, r[0] ? "-" : "", r);
        CFRelease(cl);
    }
    user_locdef = loc_match(id);
    if (!user_locdef) { y0_log("no Windows locale data for %s; using en-US", id); user_locdef = &locs[0]; }
    {
        CFArrayRef pl = CFLocaleCopyPreferredLanguages();
        for (CFIndex i = 0; pl && i < CFArrayGetCount(pl) && n_ui < 8; i++) {
            char b[64];
            if (!CFStringGetCString(CFArrayGetValueAtIndex(pl, i), b, sizeof b, kCFStringEncodingUTF8)) continue;
            const locdef* L = loc_match(b);
            int dup = 0;
            for (int k = 0; k < n_ui; k++) dup |= ui_locdef[k] == L;
            if (L && !dup) ui_locdef[n_ui++] = L;
        }
        if (pl) CFRelease(pl);
    }
    if (!n_ui) ui_locdef[n_ui++] = user_locdef;
}
static const locdef* user_loc(void) { pthread_once(&user_once, user_init); return user_locdef; }
static const locdef* ui_loc(void) { pthread_once(&user_once, user_init); return ui_locdef[0]; }
static __thread uint32_t thread_ui;
static const locdef* loc_by_lcid(uint32_t lcid) {
    if (lcid == 0x400 || lcid == 0x800 || lcid == 0 || lcid == 0xc00 || lcid == 0x1000 || lcid == 0x1400) return user_loc();
    if (lcid == 0x7f) return &locs[NLOCS - 1];
    if (lcid >> 20) return NULL;
    for (size_t i = 0; i < NLOCS; i++) if (locs[i].lcid == (lcid & 0xffff)) return &locs[i];
    return NULL;
}
static const locdef* loc_by_name(const uint16_t* w) {
    if (!w) return user_loc();
    char b[86];
    k32_w2u(w, b, sizeof b);
    if (!b[0]) return &locs[NLOCS - 1];
    if (!strcmp(b, "!x-sys-default-locale")) return user_loc();
    for (size_t i = 0; i < NLOCS; i++) if (!strcasecmp(locs[i].name, b)) return &locs[i];
    for (size_t i = 0; i < NLOCS; i++) if (!strncasecmp(locs[i].name, b, 2) && !b[2]) return &locs[i];
    return NULL;
}
const char* k32_locale_lookup(const char* name, uint32_t* lcid, uint32_t* acp, const char** lang, const char** ctry, const char** dec, const char** thou) {
    const locdef* L = NULL;
    if (!name) L = user_loc();
    else if (strchr(name, '-')) {
        L = loc_match(name);
        size_t n = strspn(name, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ-");
        if (!L && n == strlen(name) && n >= 4 && name[0] != '-' && name[n - 1] != '-') L = &locs[0];
    }
    else {
        for (size_t i = 0; i + 1 < NLOCS && !L; i++) {
            size_t n = strlen(locs[i].lang);
            if (strncasecmp(name, locs[i].lang, n) || (name[n] && name[n] != '_' && name[n] != '.')) continue;
            if (name[n] != '_') { L = &locs[i]; break; }
            const char* cp = name + n + 1;
            for (size_t j = i; j + 1 < NLOCS; j++) {
                size_t m = strlen(locs[j].ctry);
                if (!strcasecmp(locs[j].lang, locs[i].lang) && !strncasecmp(cp, locs[j].ctry, m) && (!cp[m] || cp[m] == '.')) { L = &locs[j]; break; }
            }
            if (!L) return NULL;
        }
        if (!L && (strlen(name) == 2 || (strlen(name) == 5 && name[2] == '_'))) L = loc_match(name);
    }
    if (!L) return NULL;
    if (lcid) *lcid = L->lcid;
    if (acp) *acp = L->ansi;
    if (lang) *lang = L->lang;
    if (ctry) *ctry = L->ctry;
    if (dec) *dec = L->dec;
    if (thou) *thou = L->thou;
    return L->name;
}

static int locale_value(const locdef* L, uint32_t type, char* out, size_t cap) {
    uint32_t t = type & ~0x80000000u & ~0x20000000u & ~0x40000000u;
    const char* s = NULL;
    char tmp[128];
    switch (t) {
    case 0x1: snprintf(tmp, sizeof tmp, "%04x", L->lcid); s = tmp; break;
    case 0x2: case 0x72: case 0x6e: snprintf(tmp, sizeof tmp, "%s (%s)", L->lang, L->ctry); s = tmp; break;
    case 0x3: snprintf(tmp, sizeof tmp, "%.3s", L->iso3); for (char* p = tmp; *p; p++) *p = (char)toupper(*p); s = tmp; break;
    case 0x4: s = L->native; break;
    case 0x5: s = "1"; break;
    case 0x6: case 0x1002: s = L->ctry; break;
    case 0x7: s = L->c3; break;
    case 0x8: s = L->nctry; break;
    case 0x9: snprintf(tmp, sizeof tmp, "%04x", L->lcid & 0x3ff ? L->lcid : 0x409); s = tmp; break;
    case 0xa: s = "1"; break;
    case 0xb: snprintf(tmp, sizeof tmp, "%u", L->oem); s = tmp; break;
    case 0xc: s = ","; break;
    case 0xd: s = strcmp(L->c2, "US") ? "0" : "1"; break;
    case 0xe: case 0x16: s = L->dec; break;
    case 0xf: case 0x17: s = L->thou; break;
    case 0x10: case 0x18: s = "3;0"; break;
    case 0x11: case 0x19: case 0x1a: s = "2"; break;
    case 0x12: s = "1"; break;
    case 0x13: s = "0123456789"; break;
    case 0x14: s = L->cur; break;
    case 0x15: s = L->intl; break;
    case 0x1b: s = "0"; break;
    case 0x1c: s = "0"; break;
    case 0x1d: s = strchr(L->sdate, '/') ? "/" : strchr(L->sdate, '.') ? "." : "-"; break;
    case 0x1e: s = ":"; break;
    case 0x1f: s = L->sdate; break;
    case 0x20: s = L->ldate; break;
    case 0x1003: s = L->tfmt; break;
    case 0x21: case 0x22: s = L->sdate[0] == 'y' ? "2" : L->sdate[0] == 'd' ? "1" : "0"; break;
    case 0x23: s = strchr(L->tfmt, 'H') ? "1" : "0"; break;
    case 0x1005: s = L->tfmt[0] == 't' ? "1" : "0"; break;
    case 0x24: s = "1"; break;
    case 0x25: s = strstr(L->tfmt, "hh") || strstr(L->tfmt, "HH") ? "1" : "0"; break;
    case 0x26: s = strstr(L->sdate, "dd") ? "1" : "0"; break;
    case 0x27: s = strstr(L->sdate, "MM") ? "1" : "0"; break;
    case 0x28: s = "AM"; break;
    case 0x29: s = "PM"; break;
    case 0x50: s = ""; break;
    case 0x51: s = "-"; break;
    case 0x52: s = "3"; break;
    case 0x53: s = "0"; break;
    case 0x54: case 0x56: s = "1"; break;
    case 0x55: case 0x57: s = "0"; break;
    case 0x59: s = L->iso1; break;
    case 0x5a: s = L->c2; break;
    case 0x5c: case 0x6d: s = L->name; if (t == 0x6d) { snprintf(tmp, sizeof tmp, "%.2s", L->name); s = tmp; } break;
    case 0x67: s = L->iso3; break;
    case 0x68: s = L->c3; break;
    case 0x69: s = "NaN"; break;
    case 0x6a: s = "\xe2\x88\x9e"; break;
    case 0x6b: s = "-\xe2\x88\x9e"; break;
    case 0x6c: s = "Latn;"; break;
    case 0x70: s = "0"; break;
    case 0x73: s = "%"; break;
    case 0x74: s = "\xe2\x80\xb0"; break;
    case 0x1001: s = L->lang; break;
    case 0x1004: snprintf(tmp, sizeof tmp, "%u", L->ansi); s = tmp; break;
    case 0x1006: s = "MMMM yyyy"; break;
    case 0x1009: case 0x100b: s = "1"; break;
    case 0x100a: s = strcmp(L->c2, "US") && strcmp(L->c2, "CA") ? "9" : "1"; break;
    case 0x100c: s = strcmp(L->c2, "US") ? "0" : "6"; break;
    case 0x100d: s = "0"; break;
    case 0x100e: s = ""; break;
    case 0x1011: s = "10000"; break;
    case 0x1012: s = "37"; break;
    case 0x1010: s = "1"; break;
    case 0x1014: s = "1"; break;
    }
    if (!s && t >= 0x2a && t <= 0x30) s = days[(t - 0x2a + 1) % 7];
    if (!s && t >= 0x31 && t <= 0x37) { snprintf(tmp, sizeof tmp, "%.3s", days[(t - 0x31 + 1) % 7]); s = tmp; }
    if (!s && t >= 0x60 && t <= 0x66) { snprintf(tmp, sizeof tmp, "%.2s", days[(t - 0x60 + 1) % 7]); s = tmp; }
    if (!s && t >= 0x38 && t <= 0x43) s = months[t - 0x38];
    if (!s && t >= 0x44 && t <= 0x4f) { snprintf(tmp, sizeof tmp, "%.3s", months[t - 0x44]); s = tmp; }
    if (!s) return -1;
    if (type & 0x20000000) {
        uint32_t v = (uint32_t)strtoul(s, NULL, (t == 0x1 || t == 0x9) ? 16 : 10);
        if (cap >= 4) memcpy(out, &v, 4);
        return -2;
    }
    snprintf(out, cap, "%s", s);
    return 0;
}

static int locale_info(const locdef* L, uint32_t type, void* out, int cap, int wide) {
    if (cap < 0 || (cap && !out)) { SETERR(87); return 0; }
    if (!L) { SETERR(87); return 0; }
    char v[256];
    int r = locale_value(L, type, v, sizeof v);
    if (r == -1) { SETERR(1004); return 0; }
    if (r == -2) {
        int need = wide ? 2 : 4;
        if (!cap) return need;
        if (cap < need) { SETERR(122); return 0; }
        memcpy(out, v, 4);
        return need;
    }
    if (wide) {
        uint16_t w[256];
        int n = (int)k32_u2w(v, w, 256) + 1;
        if (!cap) return n;
        if (n > cap) { SETERR(122); return 0; }
        memcpy(out, w, (size_t)n * 2);
        return n;
    }
    uint16_t w[256];
    k32_u2w(v, w, 256);
    char a[512];
    int used;
    int n = wc2mb(L->ansi, 0, w, -1, (uint8_t*)a, sizeof a, NULL, &used);
    if (!cap) return n;
    if (n > cap) { SETERR(122); return 0; }
    memcpy(out, a, (size_t)n);
    return n;
}
static void h_GetLocaleInfoA(y0_ctx* c) { RET(c, (uint32_t)locale_info(loc_by_lcid((uint32_t)c->rcx), (uint32_t)c->rdx, (void*)c->r8, (int32_t)c->r9, 0)); }
static void h_GetLocaleInfoEx(y0_ctx* c) { RET(c, (uint32_t)locale_info(loc_by_name((const uint16_t*)c->rcx), (uint32_t)c->rdx, (void*)c->r8, (int32_t)c->r9, 1)); }
static void h_GetThreadUILanguage(y0_ctx* c) { RET(c, thread_ui ? thread_ui : ui_loc()->lcid & 0xffff); }

static const struct { uint32_t code; const char* msg; } sysmsg[] = {
    { 0, "The operation completed successfully." }, { 1, "Incorrect function." }, { 2, "The system cannot find the file specified." },
    { 3, "The system cannot find the path specified." }, { 4, "The system cannot open the file." }, { 5, "Access is denied." },
    { 6, "The handle is invalid." }, { 8, "Not enough memory resources are available to process this command." }, { 13, "The data is invalid." },
    { 14, "Not enough memory resources are available to complete this operation." }, { 15, "The system cannot find the drive specified." },
    { 18, "There are no more files." }, { 32, "The process cannot access the file because it is being used by another process." },
    { 38, "Reached the end of the file." }, { 50, "The request is not supported." }, { 80, "The file exists." }, { 87, "The parameter is incorrect." },
    { 109, "The pipe has been ended." }, { 112, "There is not enough space on the disk." }, { 122, "The data area passed to a system call is too small." },
    { 123, "The filename, directory name, or volume label syntax is incorrect." }, { 126, "The specified module could not be found." },
    { 127, "The specified procedure could not be found." }, { 145, "The directory is not empty." },
    { 183, "Cannot create a file when that file already exists." }, { 203, "The system could not find the environment option that was entered." },
    { 258, "The wait operation timed out." }, { 259, "No more data is available." }, { 487, "Attempt to access invalid address." },
    { 995, "The I/O operation has been aborted because of either a thread exit or an application request." },
    { 996, "Overlapped I/O event is not in a signaled state." }, { 997, "Overlapped I/O operation is in progress." },
    { 998, "Invalid access to memory location." }, { 1004, "Invalid flags." },
    { 1113, "No mapping for the Unicode character exists in the target multi-byte code page." }, { 1168, "Element not found." },
    { 1460, "This operation returned because the timeout period expired." },
    { 10054, "An existing connection was forcibly closed by the remote host." },
    { 10060, "A connection attempt failed because the connected party did not properly respond after a period of time, or established connection failed because connected host has failed to respond." },
    { 10061, "No connection could be made because the target machine actively refused it." },
};

static int format_message(uint32_t flags, const char* src, uint32_t id, char* out, size_t cap, uint64_t args, int wide) {
    char tmpl[2048];
    if (flags & 0x400) snprintf(tmpl, sizeof tmpl, "%s", src);
    else if (flags & 0x1000) {
        const char* m = NULL;
        for (size_t i = 0; i < sizeof sysmsg / sizeof *sysmsg; i++) if (sysmsg[i].code == id) m = sysmsg[i].msg;
        if (!m) { SETERR(317); return -1; }
        snprintf(tmpl, sizeof tmpl, "%s%%n", m);
    } else { SETERR(317); return -1; }
    int ignore = (flags & 0x200) != 0, arr = (flags & 0x2000) != 0;
    const uint64_t* av = ignore || !args ? NULL : arr ? (const uint64_t*)args : *(const uint64_t**)args;
    size_t o = 0;
    for (const char* p = tmpl; *p && o + 8 < cap;) {
        if (*p != '%') {
            if ((flags & 0xff) == 0xff && (*p == '\r' || *p == '\n')) { p++; continue; }
            out[o++] = *p++;
            continue;
        }
        p++;
        if (!*p) break;
        if (*p == 'n') { out[o++] = '\r'; out[o++] = '\n'; p++; continue; }
        if (*p == '0') break;
        if (*p == 'r') { out[o++] = '\r'; p++; continue; }
        if (*p == 't') { out[o++] = '\t'; p++; continue; }
        if (*p < '1' || *p > '9') { out[o++] = *p++; continue; }
        const char* start = p - 1;
        int n = *p++ - '0';
        if (*p >= '0' && *p <= '9') n = n * 10 + (*p++ - '0');
        char fmt[32] = "s";
        if (*p == '!') {
            const char* e = strchr(p + 1, '!');
            if (!e || (size_t)(e - p - 1) >= sizeof fmt) { SETERR(87); return -1; }
            snprintf(fmt, sizeof fmt, "%.*s", (int)(e - p - 1), p + 1);
            p = e + 1;
        }
        if (ignore || !av) { size_t l = (size_t)(p - start); if (o + l < cap) { memcpy(out + o, start, l); o += l; } continue; }
        size_t fl = strlen(fmt);
        if (!fl) { SETERR(87); return -1; }
        char conv = fmt[--fl];
        fmt[fl] = 0;
        if (!strchr("sScCdiuxXop", conv)) { SETERR(87); return -1; }
        // Strip known Windows modifiers before constructing a host format.
        int ll = fl >= 3 && !strcmp(fmt + fl - 3, "I64");
        int ws = (conv == 's') == wide;
        if (ll) fmt[fl -= 3] = 0;
        else if (fl && strchr("lhw", fmt[fl - 1])) {
            ws = fmt[fl - 1] != 'h';
            fmt[--fl] = 0;
        }
        size_t k = strspn(fmt, "# +-0");
        k += strspn(fmt + k, "0123456789");
        if (fmt[k] == '.') { k++; k += strspn(fmt + k, "0123456789"); }
        if (k != fl) { SETERR(87); return -1; }
        uint64_t v = av[n - 1];
        char piece[1024] = "", cf[40];
        if (conv == 's' || conv == 'S') {
            char sv[1024];
            if (!v) snprintf(sv, sizeof sv, "(null)");
            else if (ws) k32_w2u((const uint16_t*)v, sv, sizeof sv);
            else snprintf(sv, sizeof sv, "%s", (const char*)v);
            snprintf(cf, sizeof cf, "%%%ss", fmt);
            snprintf(piece, sizeof piece, cf, sv);
        } else if (conv == 'c' || conv == 'C') {
            snprintf(cf, sizeof cf, "%%%sc", fmt);
            snprintf(piece, sizeof piece, cf, (int)(uint8_t)v);
        } else {
            if (conv == 'p') { ll = 1; conv = 'X'; }
            snprintf(cf, sizeof cf, "%%%s%s%c", fmt, ll ? "ll" : "", conv);
            if (conv == 'd' || conv == 'i') {
                if (ll) snprintf(piece, sizeof piece, cf, (long long)v);
                else snprintf(piece, sizeof piece, cf, (int)v);
            } else {
                if (ll) snprintf(piece, sizeof piece, cf, (unsigned long long)v);
                else snprintf(piece, sizeof piece, cf, (unsigned)v);
            }
        }
        size_t l = strlen(piece);
        if (o + l >= cap) l = cap - o - 1;
        memcpy(out + o, piece, l);
        o += l;
    }
    out[o] = 0;
    return (int)o;
}
static void fmt_msg(y0_ctx* c, int wide) {
    uint32_t flags = (uint32_t)c->rcx;
    if (!ARG(c, 4) || ((flags & 0x400) && !c->rdx)) { SETERR(87); RET(c, 0); return; }
    char src[2048] = "";
    if ((flags & 0x400) && c->rdx) { if (wide) k32_w2u((const uint16_t*)c->rdx, src, sizeof src); else snprintf(src, sizeof src, "%s", (const char*)c->rdx); }
    char out[8192];
    int n = format_message(flags, src, (uint32_t)c->r8, out, sizeof out, ARG(c, 6), wide);
    if (n < 0) { RET(c, 0); return; }
    uint32_t sz = (uint32_t)ARG(c, 5);
    uint64_t buf = ARG(c, 4);
    if (wide) {
        uint16_t* w = malloc(((size_t)n + 1) * 2 + 2);
        if (!w) { SETERR(8); RET(c, 0); return; }
        size_t wn = k32_u2w(out, w, (size_t)n + 2);
        if (flags & 0x100) {
            size_t need = wn + 1 > sz ? wn + 1 : sz;
            uint16_t* p = k32_alloc(0x100000, need * 2, 0);
            if (!p) { free(w); SETERR(8); RET(c, 0); return; }
            memcpy(p, w, (wn + 1) * 2);
            *(uint64_t*)buf = (uint64_t)p;
        } else {
            if (wn + 1 > sz) { free(w); SETERR(122); RET(c, 0); return; }
            memcpy((void*)buf, w, (wn + 1) * 2);
        }
        free(w);
        RET(c, wn);
        return;
    }
    uint16_t w[8192];
    k32_u2w(out, w, 8192);
    char a[8192];
    int used;
    int an = wc2mb(0, 0, w, -1, (uint8_t*)a, sizeof a, NULL, &used) - 1;
    if (an < 0) { RET(c, 0); return; }
    if (flags & 0x100) {
        size_t need = (size_t)an + 1 > sz ? (size_t)an + 1 : sz;
        char* p = k32_alloc(0x100000, need, 0);
        if (!p) { SETERR(8); RET(c, 0); return; }
        memcpy(p, a, (size_t)an + 1);
        *(uint64_t*)buf = (uint64_t)p;
    } else {
        if ((uint32_t)an + 1 > sz) { SETERR(122); RET(c, 0); return; }
        memcpy((void*)buf, a, (size_t)an + 1);
    }
    RET(c, (uint32_t)an);
}
static void h_FormatMessageA(y0_ctx* c) { fmt_msg(c, 0); }

static int wsprintf_impl(char* out, int wide_out, const void* fmtp, const y0_ctx* c) {
    char fmt[2048];
    if (wide_out) k32_w2u((const uint16_t*)fmtp, fmt, sizeof fmt); else snprintf(fmt, sizeof fmt, "%s", (const char*)fmtp);
    size_t o = 0;
    int ai = 0;
    for (const char* p = fmt; *p && o < 1023;) {
        if (*p != '%') { out[o++] = *p++; continue; }
        const char* st = p++;
        if (*p == '%') { out[o++] = '%'; p++; continue; }
        char spec[32];
        size_t k = 0;
        spec[k++] = '%';
        while ((*p == '-' || *p == '#' || *p == '0') && k < 20) spec[k++] = *p++;
        while (*p >= '0' && *p <= '9' && k < 20) spec[k++] = *p++;
        if (*p == '.') { spec[k++] = *p++; while (*p >= '0' && *p <= '9' && k < 26) spec[k++] = *p++; }
        int l64 = 0, wide = 0, nar = 0;
        if (*p == 'l') { p++; wide = 1; }
        else if (*p == 'h') { p++; nar = 1; }
        else if (!strncmp(p, "I64", 3)) { p += 3; l64 = 1; }
        if (!*p) break;
        char conv = *p++;
        char piece[1024] = "";
        uint64_t v = 0;
        if (strchr("diuxXpcCsS", conv)) {
            if (ai >= 64) break;
            v = ARG(c, ai + 2);
            ai++;
        }
        switch (conv) {
        case 'd': case 'i': if (l64) { spec[k++] = 'l'; spec[k++] = 'l'; } spec[k++] = 'd'; spec[k] = 0; if (l64) snprintf(piece, sizeof piece, spec, (long long)v); else snprintf(piece, sizeof piece, spec, (int)(uint32_t)v); break;
        case 'u': case 'x': case 'X': if (l64) { spec[k++] = 'l'; spec[k++] = 'l'; } spec[k++] = conv; spec[k] = 0; if (l64) snprintf(piece, sizeof piece, spec, (unsigned long long)v); else snprintf(piece, sizeof piece, spec, (unsigned)(uint32_t)v); break;
        case 'p': snprintf(piece, sizeof piece, "%016llX", (unsigned long long)v); break;
        case 'c': case 'C': snprintf(piece, sizeof piece, "%c", (int)(uint8_t)v); break;
        case 's': case 'S': {
            int ws = (conv == 'S') ^ wide_out ^ 0;
            if (wide) ws = 1;
            if (nar) ws = 0;
            char sv[1024];
            if (!v) snprintf(sv, sizeof sv, "(null)");
            else if (ws) k32_w2u((const uint16_t*)v, sv, sizeof sv);
            else snprintf(sv, sizeof sv, "%s", (const char*)v);
            spec[k++] = 's';
            spec[k] = 0;
            snprintf(piece, sizeof piece, spec, sv);
            break;
        }
        default: snprintf(piece, sizeof piece, "%.*s", (int)(p - st), st); break;
        }
        size_t l = strlen(piece);
        if (o + l > 1023) l = 1023 - o;
        memcpy(out + o, piece, l);
        o += l;
    }
    out[o] = 0;
    return (int)o;
}
static void wsprintf_ret(y0_ctx* c, const char* s, int n, int wide) {
    if (wide) { size_t wn = k32_u2w(s, (uint16_t*)c->rcx, 1025); RET(c, wn); return; }
    memcpy((char*)c->rcx, s, (size_t)n + 1);
    RET(c, n);
}
static void h_wsprintfW(y0_ctx* c) {
    if (!c->rcx || !c->rdx) { SETERR(87); RET(c, 0); return; }
    char out[1100];
    int n = wsprintf_impl(out, 1, (const void*)c->rdx, c);
    wsprintf_ret(c, out, n, 1);
}

int k32_a2w(const char* s, int n, uint16_t* out, int cap) { return n ? mb2wc(0, 0, (const uint8_t*)s, n, out, cap) : 0; }
int k32_w2a(const uint16_t* s, int n, char* out, int cap) { return n ? wc2mb(0, 0, s, n, (uint8_t*)out, cap, NULL, NULL) : 0; }

// What the program offers the game. HN_EXPORT is in host.h.
HN_EXPORT(MultiByteToWideChar)
HN_EXPORT(WideCharToMultiByte)
HN_EXPORT(GetACP)
HN_EXPORT(GetOEMCP)
HN_EXPORT(IsValidCodePage)
HN_EXPORT(GetCPInfo)
HN_EXPORT(LCMapStringW)
HN_EXPORT(LCMapStringEx)
HN_EXPORT(LCMapStringA)
HN_EXPORT(GetStringTypeW)
HN_EXPORT(GetStringTypeA)
HN_EXPORT(GetLocaleInfoA)
HN_EXPORT(GetLocaleInfoEx)
HN_EXPORT(GetThreadUILanguage)
HN_EXPORT(FormatMessageA)
HN_EXPORT(wsprintfW)
