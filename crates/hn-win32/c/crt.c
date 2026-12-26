// From decanter's host/crt.c (MIT, see LICENSE and README.md), cut down to what the game imports.
#include "k32.h"
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <float.h>
#include <limits.h>
#include <stdarg.h>
#include <string.h>
#include <strings.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#include <wctype.h>

typedef uint16_t wch;
#define RETD(c, v) do { (c)->xmm[0].g[0] = (double)(v); } while (0)

static __thread int t_errno;
static int win_errno(int e) {
    switch (e) {
    case EAGAIN: return 11;
    case EDEADLK: return 36;
    case ENAMETOOLONG: return 38;
    case ENOLCK: return 39;
    case ENOSYS: return 40;
    case ENOTEMPTY: return 41;
    case EILSEQ: return 42;
    default: return e <= 34 ? e : 5;
    }
}
static void seterr(int host) { t_errno = win_errno(host); }
static void h__errno(y0_ctx* c) { RET(c, &t_errno); }
void hn_w32_set_errno(int e) { t_errno = e; } // for the functions of this library that are Rust
static const char* const errstr[] = { "No error", "Operation not permitted", "No such file or directory", "No such process",
    "Interrupted function call", "Input/output error", "No such device or address", "Arg list too long", "Exec format error",
    "Bad file descriptor", "No child processes", "Resource temporarily unavailable", "Not enough space", "Permission denied",
    "Bad address", "Unknown error", "Resource device", "File exists", "Improper link", "No such device", "Not a directory",
    "Is a directory", "Invalid argument", "Too many open files in system", "Too many open files",
    "Inappropriate I/O control operation", "Unknown error", "File too large", "No space left on device", "Invalid seek",
    "Read-only file system", "Too many links", "Broken pipe", "Domain error", "Result too large", "Unknown error",
    "Resource deadlock avoided", "Unknown error", "Filename too long", "No locks available", "Function not implemented",
    "Directory not empty", "Illegal byte sequence" };
static const char* err_text(int e) { return e >= 0 && e < (int)(sizeof errstr / sizeof *errstr) ? errstr[e] : "Unknown error"; }
static void h_strerror(y0_ctx* c) { RET(c, err_text((int)c->rcx)); }
static void h_strerror_s(y0_ctx* c) {
    if (!c->rcx || !c->rdx) { RET(c, 22); return; }
    snprintf((char*)c->rcx, (size_t)c->rdx, "%s", err_text((int)c->r8));
    RET(c, 0);
}

static int argc_v;
static char** argv_v;
static wch** wargv_v;
static char* acmdln;
static wch* wcmdln;
static void build_argv(void) {
    if (argv_v) return;
    const char* s = k32_cmdline();
    acmdln = strdup(s);
    int n = (int)strlen(s) + 1;
    wcmdln = calloc((size_t)n, 2);
    k32_a2w(s, -1, wcmdln, n);
    argv_v = calloc((size_t)n + 1, sizeof *argv_v);
    char* buf = malloc((size_t)n + 1);
    char* o = buf;
    const char* p = s;
    for (;;) {
        while (*p == ' ' || *p == '\t') p++;
        if (!*p) break;
        argv_v[argc_v++] = o;
        int q = 0;
        if (argc_v == 1) {
            if (*p == '"') { p++; while (*p && *p != '"') *o++ = *p++; if (*p) p++; }
            else while (*p && *p != ' ' && *p != '\t') *o++ = *p++;
            *o++ = 0;
            continue;
        }
        while (*p && (q || (*p != ' ' && *p != '\t'))) {
            int bs = 0;
            while (*p == '\\') { bs++; p++; }
            if (*p == '"') {
                for (int i = 0; i < bs / 2; i++) *o++ = '\\';
                if (bs & 1) *o++ = *p++;
                else if (q && p[1] == '"') { *o++ = '"'; p += 2; }
                else { q = !q; p++; }
            } else for (int i = 0; i < bs; i++) *o++ = '\\';
            if (*p && *p != '"' && (q || (*p != ' ' && *p != '\t'))) *o++ = *p++;
        }
        *o++ = 0;
    }
    wargv_v = calloc((size_t)argc_v + 1, sizeof *wargv_v);
    for (int i = 0; i < argc_v; i++) {
        int l = (int)strlen(argv_v[i]) + 1;
        wargv_v[i] = calloc((size_t)l, 2);
        k32_a2w(argv_v[i], -1, wargv_v[i], l);
    }
}
static char** environ_v;
static wch** wenviron_v;
static pthread_mutex_t envlk = PTHREAD_MUTEX_INITIALIZER;
static void build_env(void) {
    if (environ_v) return;
    char* b = k32_env_strings();
    int n = 0;
    for (char* p = b; *p; p += strlen(p) + 1) n++;
    environ_v = calloc((size_t)n + 1, sizeof *environ_v);
    wenviron_v = calloc((size_t)n + 1, sizeof *wenviron_v);
    int i = 0;
    for (char* p = b; *p; p += strlen(p) + 1, i++) {
        environ_v[i] = strdup(p);
        int l = (int)strlen(p) + 1;
        wenviron_v[i] = calloc((size_t)l, 2);
        k32_a2w(p, -1, wenviron_v[i], l);
    }
    free(b);
}
static int env_find(const char* name, size_t l) {
    for (int i = 0; environ_v[i]; i++) if (!strncasecmp(environ_v[i], name, l) && environ_v[i][l] == '=') return i;
    return -1;
}
static const char* env_get(const char* name) {
    pthread_mutex_lock(&envlk);
    build_env();
    int i = env_find(name, strlen(name));
    const char* r = i >= 0 ? strchr(environ_v[i], '=') + 1 : NULL;
    pthread_mutex_unlock(&envlk);
    return r;
}

static void w2n(const wch* w, char* out, int cap) { if (!w) { out[0] = 0; return; } int r = k32_w2a(w, -1, out, cap); if (r <= 0) out[cap - 1] = 0; }
static void h__configure_narrow_argv(y0_ctx* c) { build_argv(); RET(c, 0); }
static void h__initialize_narrow_environment(y0_ctx* c) { pthread_mutex_lock(&envlk); build_env(); pthread_mutex_unlock(&envlk); RET(c, 0); }

static void h_getenv(y0_ctx* c) { RET(c, c->rcx ? env_get((const char*)c->rcx) : NULL); }

typedef struct { uint64_t* first; uint64_t* last; uint64_t* end; } onexit_table;
static onexit_table exe_table;
static pthread_mutex_t exitlk = PTHREAD_MUTEX_INITIALIZER;
static int table_add(onexit_table* t, uint64_t fn) {
    pthread_mutex_lock(&exitlk);
    if (t->last == t->end) {
        size_t n = (size_t)(t->last - t->first), cap = n ? n * 2 : 32;
        uint64_t* p = hn_guest_realloc(t->first, cap * 8, 0);
        if (!p) { pthread_mutex_unlock(&exitlk); return -1; }
        t->first = p; t->last = p + n; t->end = p + cap;
    }
    *t->last++ = fn;
    pthread_mutex_unlock(&exitlk);
    return 0;
}
static void table_run(y0_ctx* c, onexit_table* t) {
    for (;;) {
        pthread_mutex_lock(&exitlk);
        if (!t->first || t->last == t->first) { pthread_mutex_unlock(&exitlk); break; }
        uint64_t fn = *--t->last;
        pthread_mutex_unlock(&exitlk);
        if (fn) y0_guest_call(c, fn, 0, NULL);
    }
}
static void h__initialize_onexit_table(y0_ctx* c) { onexit_table* t = (onexit_table*)c->rcx; if (t) memset(t, 0, sizeof *t); RET(c, 0); }
static void h__register_onexit_function(y0_ctx* c) { onexit_table* t = (onexit_table*)c->rcx; RET(c, t ? table_add(t, c->rdx) : -1); }
static void h__execute_onexit_table(y0_ctx* c) { onexit_table* t = (onexit_table*)c->rcx; if (t) table_run(c, t); RET(c, 0); }
static void h__crt_atexit(y0_ctx* c) { RET(c, table_add(&exe_table, c->rcx)); }
static onexit_table quick_table;
static void h__crt_at_quick_exit(y0_ctx* c) { RET(c, table_add(&quick_table, c->rcx)); }
static void flush_all(void);
static _Noreturn void finish(int code) { flush_all(); fflush(NULL); _exit(code); }
static void h_exit(y0_ctx* c) { int code = (int)c->rcx; table_run(c, &exe_table); finish(code); }
static void h__exit(y0_ctx* c) { finish((int)c->rcx); }
static void h__cexit(y0_ctx* c) { table_run(c, &exe_table); flush_all(); }
static uint64_t sig_handlers[23];
static void h_abort(y0_ctx* c) {
    uint64_t h = sig_handlers[22];
    if (h > 1) { sig_handlers[22] = 0; uint64_t a[1] = { 22 }; y0_guest_call(c, h, 1, a); }
    flush_all();
    hn_w32_stop(74, "the game called abort()");
}
static void h_terminate(y0_ctx* c) { flush_all(); hn_w32_stop(73, "the game called std::terminate()"); }
static void h__invalid_parameter_noinfo(y0_ctx* c) { flush_all(); y0_fatal("the game passed an invalid parameter to a C runtime function"); }
static void h__invalid_parameter_noinfo_noreturn(y0_ctx* c) { h__invalid_parameter_noinfo(c); }
static void h__initterm(y0_ctx* c) {
    for (uint64_t* p = (uint64_t*)c->rcx; p < (uint64_t*)c->rdx; p++) if (*p) y0_guest_call(c, *p, 0, NULL);
}
static void h__initterm_e(y0_ctx* c) {
    for (uint64_t* p = (uint64_t*)c->rcx; p < (uint64_t*)c->rdx; p++)
        if (*p) { uint32_t r = (uint32_t)y0_guest_call(c, *p, 0, NULL); if (r) { RET(c, r); return; } }
    RET(c, 0);
}
static uint64_t purecall_handler, new_handler;
static int fmode_v;
static void h__callnewh(y0_ctx* c) { RET(c, new_handler ? (uint32_t)y0_guest_call(c, new_handler, 1, (uint64_t[]){ c->rcx }) : 0); }
static void h__set_purecall_handler(y0_ctx* c) { uint64_t o = purecall_handler; purecall_handler = c->rcx; RET(c, o); }
static void h__purecall(y0_ctx* c) {
    if (purecall_handler) y0_guest_call(c, purecall_handler, 0, NULL);
    flush_all();
    y0_fatal("the game called a pure virtual function");
}
static void h__seh_filter_dll(y0_ctx* c) { RET(c, 0); }
static pthread_mutex_t sig_m = PTHREAD_MUTEX_INITIALIZER;
static int sig_index(int s) { return s == 2 || s == 4 || s == 8 || s == 11 || s == 15 || s == 21 || s == 22 ? s : s == 6 ? 22 : -1; }
static void h_raise(y0_ctx* c) {
    int s = sig_index((int)c->rcx);
    if (s < 0) { t_errno = 22; RET(c, (uint32_t)-1); return; }
    pthread_mutex_lock(&sig_m);
    uint64_t h = sig_handlers[s];
    if (h > 1) sig_handlers[s] = 0;
    pthread_mutex_unlock(&sig_m);
    if (h == 1) { RET(c, 0); return; }
    if (h == 0) {
        char what[64];
        snprintf(what, sizeof what, "the game raised signal %d and handles none", s);
        flush_all();
        hn_w32_stop(74, what);
    }
    uint64_t a[2] = { (uint64_t)(uint32_t)c->rcx, 0x8c };
    y0_guest_call(c, h, s == 8 ? 2 : 1, a);
    RET(c, 0);
}
// From host/rt.c. Leaves FPCR.AH alone.
static void y0_set_mxcsr(y0_ctx* c) {
    uint64_t fpcr;
    __asm__ volatile("mrs %0, fpcr" : "=r"(fpcr));
    static const uint64_t rmode[4] = { 0, 2, 1, 3 };
    fpcr &= ~((3ull << 22) | (1ull << 24));
    fpcr |= rmode[(c->mxcsr >> 13) & 3] << 22;
    if (c->mxcsr & 0x8040) fpcr |= 1ull << 24;
    __asm__ volatile("msr fpcr, %0" : : "r"(fpcr));
}
static uint32_t cw_from_mxcsr(uint32_t m) {
    uint32_t cw = 0;
    if (m & 0x80) cw |= 0x10;
    if (m & 0x100) cw |= 0x80000;
    if (m & 0x200) cw |= 0x8;
    if (m & 0x400) cw |= 0x4;
    if (m & 0x800) cw |= 0x2;
    if (m & 0x1000) cw |= 0x1;
    cw |= ((m >> 13) & 3) == 1 ? 0x100 : ((m >> 13) & 3) == 2 ? 0x200 : ((m >> 13) & 3) == 3 ? 0x300 : 0;
    int ftz = (m & 0x8000) != 0, daz = (m & 0x40) != 0;
    cw |= ftz && daz ? 0x01000000 : daz ? 0x02000000 : ftz ? 0x03000000 : 0;
    return cw;
}
static uint32_t mxcsr_from_cw(uint32_t m, uint32_t cw, uint32_t mask) {
    if (mask & 0x8001f) {
        static const uint32_t em[6][2] = { { 0x10, 0x80 }, { 0x80000, 0x100 }, { 0x8, 0x200 }, { 0x4, 0x400 }, { 0x2, 0x800 }, { 0x1, 0x1000 } };
        for (int i = 0; i < 6; i++) if (mask & em[i][0]) m = (cw & em[i][0]) ? m | em[i][1] : m & ~em[i][1];
    }
    if (mask & 0x300) {
        uint32_t rc = cw & 0x300;
        m = (m & ~0x6000u) | (rc == 0x100 ? 0x2000u : rc == 0x200 ? 0x4000u : rc == 0x300 ? 0x6000u : 0);
    }
    if (mask & 0x03000000) {
        uint32_t dn = cw & 0x03000000;
        m &= ~0x8040u;
        m |= dn == 0x01000000 ? 0x8040u : dn == 0x02000000 ? 0x40u : dn == 0x03000000 ? 0x8000u : 0;
    }
    return m;
}
static void fp_apply(y0_ctx* c, uint32_t m) {
    if ((m & 0x1f80) != 0x1f80) {
        static int warned;
        if (!warned++) y0_log("floating point traps were unmasked; an Apple chip only records them");
    }
    c->mxcsr = m;
    y0_set_mxcsr(c);
    uint16_t* fcw = (uint16_t*)(c->x87 + 72);
    *fcw = (uint16_t)((((*fcw ^ 0x27f) & ~0xc00) | (((m >> 13) & 3) << 10)) ^ 0x27f);
    if (y0_tls_ctx && y0_tls_ctx != c) { y0_tls_ctx->mxcsr = m; *(uint16_t*)(y0_tls_ctx->x87 + 72) = *fcw; }
}
static uint32_t fp_control(y0_ctx* c, uint32_t cw, uint32_t mask) {
    mask &= 0x8001f | 0x300 | 0x03000000;
    if (mask) fp_apply(c, mxcsr_from_cw(c->mxcsr, cw, mask));
    return cw_from_mxcsr(c->mxcsr);
}
static void h__control87(y0_ctx* c) { RET(c, fp_control(c, (uint32_t)c->rcx, (uint32_t)c->rdx)); }
static void h__controlfp_s(y0_ctx* c) {
    uint32_t mask = (uint32_t)c->r8;
    if (mask & ~(0x8001fu | 0x300 | 0x03000000 | 0x40000 | 0x30000)) {
        if (c->rcx) *(uint32_t*)c->rcx = cw_from_mxcsr(c->mxcsr);
        t_errno = 22;
        RET(c, 22);
        return;
    }
    uint32_t v = fp_control(c, (uint32_t)c->rdx, mask);
    if (c->rcx) *(uint32_t*)c->rcx = v;
    RET(c, 0);
}
static uint32_t fp_status(void) {
    uint64_t fpsr;
    __asm__ volatile("mrs %0, fpsr" : "=r"(fpsr));
    uint32_t s = 0;
    if (fpsr & 1) s |= 0x10;
    if (fpsr & 2) s |= 0x8;
    if (fpsr & 4) s |= 0x4;
    if (fpsr & 8) s |= 0x2;
    if (fpsr & 16) s |= 0x1;
    if (fpsr & 128) s |= 0x80000;
    return s;
}
static void fp_clear(uint32_t which) {
    uint64_t fpsr;
    __asm__ volatile("mrs %0, fpsr" : "=r"(fpsr));
    if (which & 0x10) fpsr &= ~1ull;
    if (which & 0x8) fpsr &= ~2ull;
    if (which & 0x4) fpsr &= ~4ull;
    if (which & 0x2) fpsr &= ~8ull;
    if (which & 0x1) fpsr &= ~16ull;
    if (which & 0x80000) fpsr &= ~128ull;
    __asm__ volatile("msr fpsr, %0" : : "r"(fpsr));
}
static void h__clearfp(y0_ctx* c) { uint32_t s = fp_status(); fp_clear(0x8001f); RET(c, s); }
static void h__fpreset(y0_ctx* c) { fp_clear(0x8001f); fp_apply(c, 0x1f80); }

typedef struct cfile { FILE* f; int text, std, eof, err, ungot; uint8_t pad[20]; } cfile;
_Static_assert(sizeof(cfile) == 48, "msvcrt FILE stride");
static cfile stdf[3];
static pthread_once_t std_once = PTHREAD_ONCE_INIT;
static cfile* open_files[512];
static pthread_mutex_t filelk = PTHREAD_MUTEX_INITIALIZER;
static void std_init(void) {
    stdf[0] = (cfile){ stdin, 0, 1, 0, 0, -1, { 0 } };
    stdf[1] = (cfile){ stdout, 0, 1, 0, 0, -1, { 0 } };
    stdf[2] = (cfile){ stderr, 0, 1, 0, 0, -1, { 0 } };
}
// Null, with errno set, for no stream or a closed standard one.
static cfile* CF(uint64_t p) {
    pthread_once(&std_once, std_init);
    cfile* f = (cfile*)p;
    if (f && f->f) return f;
    t_errno = 22;
    return NULL;
}
static void h___acrt_iob_func(y0_ctx* c) { pthread_once(&std_once, std_init); RET(c, (uint32_t)c->rcx < 3 ? &stdf[c->rcx] : NULL); }
static void track(cfile* f, int add) {
    pthread_mutex_lock(&filelk);
    for (int i = 0; i < 512; i++) {
        if (add && !open_files[i]) { open_files[i] = f; break; }
        if (!add && open_files[i] == f) { open_files[i] = NULL; break; }
    }
    pthread_mutex_unlock(&filelk);
}
static void flush_all(void) {
    pthread_mutex_lock(&filelk);
    for (int i = 0; i < 512; i++) if (open_files[i]) fflush(open_files[i]->f);
    pthread_mutex_unlock(&filelk);
    fflush(stdout);
    fflush(stderr);
}
static cfile* cf_new(FILE* f) {
    cfile* cf = calloc(1, sizeof *cf);
    if (!cf) y0_fatal("no memory for a FILE");
    cf->f = f;
    cf->ungot = -1;
    track(cf, 1);
    return cf;
}
static cfile* cf_open(const char* path, const char* mode) {
    if (!mode || !path) { t_errno = 22; return NULL; }
    char hp[1024], m[8];
    int mi = 0, text = !(fmode_v & 0x8000), plus = 0, x = 0;
    char kind = 0;
    for (const char* p = mode; *p && *p != ','; p++) {
        if (*p == 'r' || *p == 'w' || *p == 'a') { if (kind) { t_errno = 22; return NULL; } kind = *p; }
        else if (*p == '+') plus = 1;
        else if (*p == 'b') text = 0;
        else if (*p == 't') text = 1;
        else if (*p == 'x') x = 1;
    }
    if (!kind || !path || !*path) { t_errno = 22; return NULL; }
    m[mi++] = kind;
    if (plus) m[mi++] = '+';
    if (x && kind == 'w') m[mi++] = 'x';
    m[mi] = 0;
    if (!k32_to_host(path, hp)) { t_errno = 2; return NULL; }
    struct stat st;
    if (!HN_WITHOUT_TURN(stat(hp, &st)) && S_ISDIR(st.st_mode)) { t_errno = 13; return NULL; }
    if ((kind != 'r' || plus) && !k32_may_write(hp)) { t_errno = 13; return NULL; }
    FILE* f = HN_WITHOUT_TURN(fopen(hp, m));
    if (!f) { seterr(errno); return NULL; }
    cfile* cf = cf_new(f);
    cf->text = text;
    return cf;
}
static void h_fopen(y0_ctx* c) { RET(c, cf_open((const char*)c->rcx, (const char*)c->rdx)); }
static void h_fopen_s(y0_ctx* c) {
    if (!c->rcx) { RET(c, 22); return; }
    cfile* f = cf_open((const char*)c->rdx, (const char*)c->r8);
    *(uint64_t*)c->rcx = (uint64_t)f;
    RET(c, f ? 0 : t_errno);
}
static int cf_close(cfile* f) {
    if (!f) return -1;
    int r = HN_WITHOUT_TURN(fclose(f->f));
    if (f->std) { f->f = NULL; return r ? -1 : 0; }
    track(f, 0);
    free(f);
    return r ? -1 : 0;
}
static void h_fclose(y0_ctx* c) { RET(c, (uint32_t)cf_close(CF(c->rcx))); }
static int cf_getc(cfile* f) {
    if (f->ungot >= 0) { int u = f->ungot; f->ungot = -1; return u; }
    if (f->eof) return EOF;
    int ch = getc(f->f);
    if (ch == EOF) { if (ferror(f->f)) f->err = 1; else f->eof = 1; return EOF; }
    if (f->text) {
        if (ch == 0x1a) { f->eof = 1; ungetc(ch, f->f); return EOF; }
        if (ch == '\r') {
            int d = getc(f->f);
            if (d == '\n') return '\n';
            if (d != EOF) ungetc(d, f->f);
        }
    }
    return ch;
}
static int cf_putc(cfile* f, int ch) {
    if (f->text && ch == '\n' && putc('\r', f->f) == EOF) { f->err = 1; return EOF; }
    if (putc(ch, f->f) == EOF) { f->err = 1; return EOF; }
    return ch & 0xff;
}
static size_t cf_write(cfile* f, const uint8_t* p, size_t n) {
    if (!f->text) { size_t w = HN_WITHOUT_TURN(fwrite(p, 1, n, f->f)); if (w < n) f->err = 1; return w; }
    for (size_t i = 0; i < n; i++) if (cf_putc(f, p[i]) == EOF) return i;
    return n;
}
static void h_fgets(y0_ctx* c) {
    char* b = (char*)c->rcx;
    int n = (int)c->rdx;
    cfile* f = CF(c->r8);
    if (!f || !b || n <= 0) { t_errno = 22; RET(c, 0); return; }
    int i = 0;
    while (i < n - 1) {
        int ch = cf_getc(f);
        if (ch == EOF) break;
        b[i++] = (char)ch;
        if (ch == '\n') break;
    }
    if (!i) { RET(c, 0); return; }
    b[i] = 0;
    RET(c, b);
}
static void h_fread(y0_ctx* c) {
    uint8_t* b = (uint8_t*)c->rcx;
    size_t sz = c->rdx, n = c->r8, total, got = 0;
    cfile* f = CF(c->r9);
    if (!f || !sz || !n) { RET(c, 0); return; }
    if (!c->rcx || __builtin_mul_overflow(sz, n, &total)) { t_errno = 22; RET(c, 0); return; }
    if (f->ungot >= 0 && total) { b[got++] = (uint8_t)f->ungot; f->ungot = -1; }
    if (!f->text) {
        if (!f->eof) got += HN_WITHOUT_TURN(fread(b + got, 1, total - got, f->f));
        if (got < total) { if (ferror(f->f)) f->err = 1; else f->eof = 1; }
    } else
        while (got < total) { int ch = cf_getc(f); if (ch == EOF) break; b[got++] = (uint8_t)ch; }
    RET(c, got / sz);
}
static void h_fwrite(y0_ctx* c) {
    size_t sz = c->rdx, n = c->r8, total;
    cfile* f = CF(c->r9);
    if (!f || !sz || !n) { RET(c, 0); return; }
    if (!c->rcx || __builtin_mul_overflow(sz, n, &total)) { t_errno = 22; RET(c, 0); return; }
    RET(c, cf_write(f, (const uint8_t*)c->rcx, total) / sz);
}
static int cf_seek(cfile* f, int64_t off, int whence) {
    if (!f || whence < 0 || whence > 2) { t_errno = 22; return -1; }
    if (f->ungot >= 0 && whence == SEEK_CUR) off--;
    f->ungot = -1;
    if (fseeko(f->f, off, whence)) { seterr(errno); return -1; }
    f->eof = 0;
    return 0;
}
static int64_t cf_tell(cfile* f) {
    if (!f) return -1;
    int64_t p = ftello(f->f);
    if (p < 0) { seterr(errno); return -1; }
    return f->ungot >= 0 && p > 0 ? p - 1 : p;
}
static void h_fseek(y0_ctx* c) { RET(c, (uint32_t)cf_seek(CF(c->rcx), (int32_t)c->rdx, (int)c->r8)); }
static void h_ftell(y0_ctx* c) { int64_t p = cf_tell(CF(c->rcx)); RET(c, (uint32_t)(int32_t)(p > INT32_MAX ? -1 : p)); }
static void h_fflush(y0_ctx* c) {
    if (!c->rcx) { flush_all(); RET(c, 0); return; }
    cfile* f = CF(c->rcx);
    RET(c, !f || HN_WITHOUT_TURN(fflush(f->f)) ? (uint32_t)EOF : 0);
}

typedef struct {
    int wide;
    uint8_t* nb;
    wch* wb;
    size_t cap, len;
    cfile* f;
} sink;
static void put_unit(sink* s, uint32_t u) {
    if (s->f) {
        if (s->wide && u >= 0x80) {
            wch w[2] = { (wch)u, 0 };
            char b[8];
            int n = k32_w2a(w, 1, b, sizeof b);
            for (int i = 0; i < n; i++) cf_putc(s->f, (uint8_t)b[i]);
        } else cf_putc(s->f, (int)u);
    } else if (s->len < s->cap) {
        if (s->wide) s->wb[s->len] = (wch)u;
        else s->nb[s->len] = (uint8_t)u;
    }
    s->len++;
}
static void put_rep(sink* s, uint32_t u, int n) {
    // Count truncated padding in constant time, even with INT_MIN width.
    while (n > 0 && (s->f || s->len < s->cap)) { put_unit(s, u); n--; }
    if (n > 0) s->len += (size_t)n;
}
static int append_digit(int v, int digit) {
    return v > (INT_MAX - digit) / 10 ? INT_MAX : v * 10 + digit;
}
static void put_narrow(sink* s, const char* p, size_t n) {
    if (!s->wide) { for (size_t i = 0; i < n; i++) put_unit(s, (uint8_t)p[i]); return; }
    for (size_t i = 0; i < n;) {
        uint8_t ch = (uint8_t)p[i];
        if (ch < 0x80) { put_unit(s, ch); i++; continue; }
        wch w[2];
        int r = k32_a2w(p + i, 1, w, 2);
        put_unit(s, r > 0 ? w[0] : '?');
        i++;
    }
}
static size_t units_of_narrow(const char* p, size_t n, int wide) { (void)wide; return n; }
static void put_wide(sink* s, const wch* p, size_t n) {
    if (s->wide || s->f) { for (size_t i = 0; i < n; i++) put_unit(s, p[i]); return; }
    for (size_t i = 0; i < n; i++) {
        if (p[i] < 0x80) { put_unit(s, p[i]); continue; }
        char b[8];
        int r = k32_w2a(p + i, 1, b, sizeof b);
        for (int k = 0; k < r; k++) put_unit(s, (uint8_t)b[k]);
    }
}
static size_t wlen(const wch* w) { size_t n = 0; while (w[n]) n++; return n; }
static size_t wnlen(const wch* w, size_t m) { size_t n = 0; while (n < m && w[n]) n++; return n; }

typedef struct { const uint8_t* p; int wide; } fmtsrc;
static uint32_t fat(fmtsrc* f, size_t i) { return f->wide ? ((const wch*)f->p)[i] : f->p[i]; }

static char crt_dec;
static void fmt_float(char* out, size_t cap, char conv, int flags_minus, int plus, int space, int alt, int zero, int width, int prec, double v, int three) {
    if (isnan(v) || isinf(v)) {
        uint64_t bits;
        memcpy(&bits, &v, 8);
        const char* body;
        int neg = signbit(v) != 0;
        if (isinf(v)) body = "inf";
        else if (neg && (bits & 0xfffffffffffffull) == 0x8000000000000ull) { body = "nan(ind)"; }
        else if (!(bits & 0x8000000000000ull)) body = "nan(snan)";
        else body = "nan";
        char t[32];
        snprintf(t, sizeof t, "%s%s", neg ? "-" : plus ? "+" : space ? " " : "", body);
        if (conv >= 'A' && conv <= 'Z') for (char* q = t; *q; q++) *q = (char)toupper(*q);
        snprintf(out, cap, flags_minus ? "%-*s" : "%*s", width, t);
        return;
    }
    char spec[32];
    int k = 0;
    spec[k++] = '%';
    if (flags_minus) spec[k++] = '-';
    if (plus) spec[k++] = '+';
    if (space) spec[k++] = ' ';
    if (alt) spec[k++] = '#';
    if (zero) spec[k++] = '0';
    spec[k++] = '*';
    spec[k++] = '.';
    spec[k++] = '*';
    spec[k++] = conv;
    spec[k] = 0;
    if (prec < 0) prec = (conv == 'a' || conv == 'A') ? 13 : 6;
    snprintf(out, cap, spec, width, prec, v);
    if (crt_dec != '.') { char* d = strchr(out, '.'); if (d) *d = crt_dec; }
    if (three && (conv == 'e' || conv == 'E' || conv == 'g' || conv == 'G')) {
        char* e = strpbrk(out, "eE");
        if (e && strlen(out) + 1 < cap && (e[1] == '+' || e[1] == '-') && isdigit((uint8_t)e[2]) && isdigit((uint8_t)e[3]) && !isdigit((uint8_t)e[4])) {
            memmove(e + 3, e + 2, strlen(e + 2) + 1);
            e[2] = '0';
            size_t l = strlen(out);
            if (width > 0 && (int)l > width) {
                char* sp = out;
                if (*sp == ' ') memmove(out, out + 1, l);
                else if (zero && !flags_minus) {
                    char* d = out;
                    while (*d && !isdigit((uint8_t)*d)) d++;
                    if (*d == '0' && isdigit((uint8_t)d[1])) memmove(d, d + 1, strlen(d));
                }
            }
        }
    }
}

static int64_t vformat(sink* s, uint64_t opts, fmtsrc* f, uint64_t* ap) {
    int wide = f->wide;
    uint64_t* base = ap;
    for (size_t i = 0;;) {
        uint32_t ch = fat(f, i);
        if (!ch) break;
        if (ch != '%') { put_unit(s, ch); i++; continue; }
        i++;
        {
            size_t j = i;
            unsigned pos = 0;
            while (fat(f, j) >= '0' && fat(f, j) <= '9') pos = pos * 10 + (fat(f, j++) - '0');
            if (pos && fat(f, j) == '$') { ap = base + pos - 1; i = j + 1; }
        }
        int minus = 0, plus = 0, space = 0, alt = 0, zero = 0, width = 0, prec = -1;
        for (;; i++) {
            uint32_t q = fat(f, i);
            if (q == '-') minus = 1;
            else if (q == '+') plus = 1;
            else if (q == ' ') space = 1;
            else if (q == '#') alt = 1;
            else if (q == '0') zero = 1;
            else break;
        }
        if (fat(f, i) == '*') { width = (int)(int32_t)*ap++; if (width < 0) { minus = 1; width = width == INT_MIN ? INT_MAX : -width; } i++; }
        else while (fat(f, i) >= '0' && fat(f, i) <= '9') width = append_digit(width, (int)(fat(f, i++) - '0'));
        if (fat(f, i) == '.') {
            i++;
            prec = 0;
            if (fat(f, i) == '*') { prec = (int)(int32_t)*ap++; i++; if (prec < 0) prec = -1; }
            else while (fat(f, i) >= '0' && fat(f, i) <= '9') prec = append_digit(prec, (int)(fat(f, i++) - '0'));
        }
        int size = 0, wchar_arg = -1;
        for (;;) {
            uint32_t q = fat(f, i);
            if (q == 'h') { i++; if (fat(f, i) == 'h') { i++; size = 1; } else { size = 2; wchar_arg = 0; } }
            else if (q == 'l') { i++; if (fat(f, i) == 'l') { i++; size = 8; } else { size = 4; wchar_arg = 1; } }
            else if (q == 'w') { i++; wchar_arg = 1; }
            else if (q == 'L') { i++; size = 8; }
            else if (q == 'I') {
                if (fat(f, i + 1) == '6' && fat(f, i + 2) == '4') { i += 3; size = 8; }
                else if (fat(f, i + 1) == '3' && fat(f, i + 2) == '2') { i += 3; size = 4; }
                else { i++; size = 8; }
            } else if (q == 'z' || q == 't' || q == 'j') { i++; size = 8; }
            else if (q == 'T') { i++; wchar_arg = wide; }
            else break;
        }
        uint32_t conv = fat(f, i);
        if (!conv) break;
        i++;
        char num[512];
        const char* body = NULL;
        size_t blen = 0;
        int is_num = 0, zeros = 0;
        char prefix[4] = "";
        switch (conv) {
        case '%': put_unit(s, '%'); continue;
        case 'c': case 'C': {
            int w = conv == 'C' ? !wide : (wchar_arg >= 0 ? wchar_arg : wide);
            uint64_t v = *ap++;
            if (!minus) put_rep(s, ' ', width - 1);
            if (w) { wch u = (wch)v; put_wide(s, &u, 1); }
            else { char b = (char)v; put_narrow(s, &b, 1); }
            if (minus) put_rep(s, ' ', width - 1);
            continue;
        }
        case 's': case 'S': case 'Z': {
            int w;
            if (conv == 'S') w = wchar_arg >= 0 ? wchar_arg : !wide;
            else w = wchar_arg >= 0 ? wchar_arg : (wide && (opts & 4));
            if (conv == 's' && wide && wchar_arg < 0 && !(opts & 4)) w = 0;
            uint64_t v = *ap++;
            if (conv == 'Z') { if (v) { uint16_t len = *(uint16_t*)v; uint64_t buf = *(uint64_t*)(v + 8); size_t n = w ? len / 2 : len;
                    if (prec >= 0 && (size_t)prec < n) n = (size_t)prec;
                    if (!minus) put_rep(s, ' ', width - (int)n);
                    if (w) put_wide(s, (const wch*)buf, n); else put_narrow(s, (const char*)buf, n);
                    if (minus) put_rep(s, ' ', width - (int)n); }
                continue; }
            if (w) {
                static const wch nullw[] = { '(', 'n', 'u', 'l', 'l', ')', 0 };
                const wch* p = v ? (const wch*)v : nullw;
                size_t n = prec >= 0 ? wnlen(p, (size_t)prec) : wlen(p);
                if (!minus) put_rep(s, ' ', width - (int)n);
                put_wide(s, p, n);
                if (minus) put_rep(s, ' ', width - (int)n);
            } else {
                const char* p = v ? (const char*)v : "(null)";
                size_t n = prec >= 0 ? strnlen(p, (size_t)prec) : strlen(p);
                int units = (int)units_of_narrow(p, n, s->wide);
                if (!minus) put_rep(s, ' ', width - units);
                put_narrow(s, p, n);
                if (minus) put_rep(s, ' ', width - units);
            }
            continue;
        }
        case 'n': ap++; continue;
        case 'p': {
            uint64_t v = *ap++;
            snprintf(num, sizeof num, "%016llX", (unsigned long long)v);
            body = num;
            blen = strlen(num);
            zero = 0;
            break;
        }
        case 'd': case 'i': case 'u': case 'o': case 'x': case 'X': case 'b': {
            uint64_t raw = *ap++;
            int sgn = conv == 'd' || conv == 'i';
            uint64_t mag;
            int neg = 0;
            if (sgn) {
                int64_t v = size == 8 ? (int64_t)raw : size == 2 ? (int16_t)raw : size == 1 ? (int8_t)raw : (int32_t)raw;
                neg = v < 0;
                mag = neg ? 0 - (uint64_t)v : (uint64_t)v;
            } else mag = size == 8 ? raw : size == 2 ? (uint16_t)raw : size == 1 ? (uint8_t)raw : (uint32_t)raw;
            int base = conv == 'b' ? 2 : conv == 'o' ? 8 : (conv == 'x' || conv == 'X') ? 16 : 10;
            const char* dig = conv == 'X' ? "0123456789ABCDEF" : "0123456789abcdef";
            char t[80];
            int n = 0;
            while (mag) { t[n++] = dig[mag % (uint64_t)base]; mag /= (uint64_t)base; }
            if (prec < 0 && !n) t[n++] = '0';
            zeros = prec > n ? prec - n : 0;
            if (alt && base == 8 && !zeros && (!n || t[n - 1] != '0')) zeros = 1;
            for (int k = 0; k < n; k++) num[k] = t[n - 1 - k];
            num[n] = 0;
            body = num;
            blen = (size_t)n;
            if (neg) strcpy(prefix, "-");
            else if (sgn && plus) strcpy(prefix, "+");
            else if (sgn && space) strcpy(prefix, " ");
            if (alt && base == 16 && raw && blen && strcmp(num, "0")) strcpy(prefix, conv == 'X' ? "0X" : "0x");
            if (prec >= 0) zero = 0;
            is_num = 1;
            break;
        }
        case 'e': case 'E': case 'f': case 'F': case 'g': case 'G': case 'a': case 'A': {
            uint64_t raw = *ap++;
            double v;
            memcpy(&v, &raw, 8);
            fmt_float(num, sizeof num, (char)conv, minus, plus, space, alt, zero, width, prec, v, (opts & 16) != 0);
            put_narrow(s, num, strlen(num));
            continue;
        }
        default:
            put_unit(s, '%');
            put_unit(s, conv);
            continue;
        }
        int pl = (int)strlen(prefix);
        int pad = width > zeros ? width - zeros - pl - (int)blen : 0;
        if (!minus && !(zero && is_num)) put_rep(s, ' ', pad);
        put_narrow(s, prefix, (size_t)pl);
        if (!minus && zero && is_num) put_rep(s, '0', pad);
        put_rep(s, '0', zeros);
        put_narrow(s, body, blen);
        if (minus) put_rep(s, ' ', pad);
    }
    return (int64_t)s->len;
}

static int64_t sprintf_common(uint64_t opts, void* buf, size_t count, const void* fmt, uint64_t* ap, int wide) {
    if (!fmt) { t_errno = 22; return -1; }
    sink s = { wide, buf, buf, buf ? count : 0, 0, NULL };
    fmtsrc f = { fmt, wide };
    int64_t n = vformat(&s, opts, &f, ap);
    if (!buf) return n;
    if (opts & 2) {
        if (count) { size_t at = (size_t)n < count ? (size_t)n : count - 1; if (wide) ((wch*)buf)[at] = 0; else ((char*)buf)[at] = 0; }
        return n;
    }
    if ((size_t)n < count) { if (wide) ((wch*)buf)[n] = 0; else ((char*)buf)[n] = 0; return n; }
    if ((size_t)n == count && (opts & 1)) return n;
    if (!(opts & 1) && count) { if (wide) ((wch*)buf)[count - 1] = 0; else ((char*)buf)[count - 1] = 0; }
    return -1;
}
static void h___stdio_common_vsprintf(y0_ctx* c) { RET(c, (uint32_t)(int32_t)sprintf_common(c->rcx, (void*)c->rdx, (size_t)c->r8, (const void*)c->r9, (uint64_t*)ARG(c, 5), 0)); }
static void h___stdio_common_vswprintf(y0_ctx* c) { RET(c, (uint32_t)(int32_t)sprintf_common(c->rcx, (void*)c->rdx, (size_t)c->r8, (const void*)c->r9, (uint64_t*)ARG(c, 5), 1)); }
static void sprintf_s_common(y0_ctx* c, int wide) {
    void* buf = (void*)c->rdx;
    size_t count = (size_t)c->r8;
    if (!buf || !count || !c->r9) { t_errno = 22; RET(c, -1); return; }
    int64_t need = sprintf_common(c->rcx | 2, buf, count, (const void*)c->r9, (uint64_t*)ARG(c, 5), wide);
    if ((size_t)need >= count) { if (wide) *(wch*)buf = 0; else *(char*)buf = 0; t_errno = 34; RET(c, -1); return; }
    RET(c, (uint32_t)need);
}
static void h___stdio_common_vsprintf_s(y0_ctx* c) { sprintf_s_common(c, 0); }
static void h___stdio_common_vswprintf_s(y0_ctx* c) { sprintf_s_common(c, 1); }
static void snprintf_s_common(y0_ctx* c, int wide) {
    void* buf = (void*)c->rdx;
    size_t count = (size_t)c->r8, maxc = (size_t)c->r9;
    const void* fmt = (const void*)ARG(c, 4);
    uint64_t* ap = (uint64_t*)ARG(c, 6);
    if (!buf || !count || !fmt) { t_errno = 22; RET(c, -1); return; }
    size_t lim = maxc == (size_t)-1 ? count - 1 : (maxc < count - 1 ? maxc : count - 1);
    int64_t need = sprintf_common(c->rcx | 2, buf, lim + 1, fmt, ap, wide);
    if ((size_t)need > lim && maxc != (size_t)-1 && maxc >= count) { if (wide) *(wch*)buf = 0; else *(char*)buf = 0; t_errno = 34; RET(c, -1); return; }
    RET(c, (size_t)need > lim ? (uint32_t)-1 : (uint32_t)need);
}
static void h___stdio_common_vsnwprintf_s(y0_ctx* c) { snprintf_s_common(c, 1); }
static void fprintf_common(y0_ctx* c, int wide, int ap_idx) {
    cfile* f = CF(c->rdx);
    if (!f || !c->r8) { t_errno = 22; RET(c, (uint32_t)-1); return; }
    sink s = { wide, NULL, NULL, 0, 0, f };
    fmtsrc fs = { (const uint8_t*)c->r8, wide };
    RET(c, (uint32_t)(int32_t)vformat(&s, c->rcx, &fs, (uint64_t*)ARG(c, ap_idx)));
}
static void h___stdio_common_vfprintf(y0_ctx* c) { fprintf_common(c, 0, 4); }

typedef struct { const uint8_t* p; int wide; size_t pos, lim; cfile* f; int pend; } scansrc;
static int sget(scansrc* s) {
    if (s->pos >= s->lim) { s->pos++; return EOF; }
    int ch;
    if (s->f) {
        if (s->pend != EOF - 1) { ch = s->pend; s->pend = EOF - 1; }
        else ch = cf_getc(s->f);
        if (ch == EOF) { s->pos++; return EOF; }
    } else {
        ch = s->wide ? ((const wch*)s->p)[s->pos] : s->p[s->pos];
        if (!ch) { s->pos++; return EOF; }
    }
    s->pos++;
    return ch;
}
static void sunget(scansrc* s, int ch) {
    s->pos--;
    if (ch == EOF) return;
    if (s->f) s->pend = ch;
}
static int is_ws(int ch) { return ch == ' ' || (ch >= 9 && ch <= 13); }
static int dig_val(int ch) {
    if (ch >= '0' && ch <= '9') return ch - '0';
    if (ch >= 'a' && ch <= 'z') return ch - 'a' + 10;
    if (ch >= 'A' && ch <= 'Z') return ch - 'A' + 10;
    return 99;
}
static int64_t vscan(scansrc* src, uint64_t opts, fmtsrc* f, uint64_t* ap) {
    int assigned = 0, any = 0;
    int secure = (opts & 1) != 0;
    for (size_t i = 0;;) {
        uint32_t fc = fat(f, i);
        if (!fc) break;
        if (is_ws((int)fc)) {
            while (is_ws((int)fat(f, i))) i++;
            int ch;
            while ((ch = sget(src)) != EOF && is_ws(ch)) {}
            sunget(src, ch);
            continue;
        }
        if (fc != '%' || fat(f, i + 1) == '%') {
            if (fc == '%') { i++; int ch; while ((ch = sget(src)) != EOF && is_ws(ch)) {} if (ch != '%') { sunget(src, ch); goto done; } i++; continue; }
            int ch = sget(src);
            if (ch != (int)fc) { sunget(src, ch); if (ch == EOF && !any) return EOF; goto done; }
            i++;
            continue;
        }
        i++;
        int skip = 0, width = 0, size = 4, wchar_arg = -1;
        if (fat(f, i) == '*') { skip = 1; i++; }
        while (fat(f, i) >= '0' && fat(f, i) <= '9') width = append_digit(width, (int)(fat(f, i++) - '0'));
        for (;;) {
            uint32_t q = fat(f, i);
            if (q == 'h') { i++; if (fat(f, i) == 'h') { i++; size = 1; } else { size = 2; wchar_arg = 0; } }
            else if (q == 'l') { i++; if (fat(f, i) == 'l') { i++; size = 8; } else { size = 5; wchar_arg = 1; } }
            else if (q == 'L' || q == 'j' || q == 'z' || q == 't') { i++; size = 8; }
            else if (q == 'w') { i++; wchar_arg = 1; }
            else if (q == 'I') {
                if (fat(f, i + 1) == '6' && fat(f, i + 2) == '4') { i += 3; size = 8; }
                else if (fat(f, i + 1) == '3' && fat(f, i + 2) == '2') { i += 3; size = 4; }
                else { i++; size = 8; }
            } else break;
        }
        uint32_t conv = fat(f, i++);
        if (!conv) break;
        if (conv != 'c' && conv != '[' && conv != 'n' && conv != 'C') {
            int ch;
            while ((ch = sget(src)) != EOF && is_ws(ch)) {}
            if (ch == EOF) { if (!any) return EOF; goto done; }
            sunget(src, ch);
        }
        if (!width) width = (conv == 'c' || conv == 'C') ? 1 : INT_MAX;
        switch (conv) {
        case 'n':
            if (!skip) { uint64_t d = *ap++; int64_t v = (int64_t)src->pos; if (size == 8) *(int64_t*)d = v; else if (size == 2) *(int16_t*)d = (int16_t)v; else if (size == 1) *(int8_t*)d = (int8_t)v; else *(int32_t*)d = (int32_t)v; }
            continue;
        case 'd': case 'i': case 'u': case 'o': case 'x': case 'X': case 'p': {
            int base = conv == 'o' ? 8 : (conv == 'x' || conv == 'X' || conv == 'p') ? 16 : conv == 'i' ? 0 : 10;
            if (conv == 'p') size = 8;
            int neg = 0, n = 0, ch = sget(src);
            if ((ch == '-' || ch == '+') && n < width) { neg = ch == '-'; n++; ch = sget(src); }
            uint64_t v = 0;
            int digits = 0;
            if ((base == 0 || base == 16) && ch == '0' && n < width) {
                n++;
                digits = 1;
                ch = sget(src);
                if ((ch == 'x' || ch == 'X') && n < width) { base = 16; n++; ch = sget(src); digits = 0; }
                else if (base == 0) base = 8;
            }
            if (!base) base = 10;
            while (ch != EOF && n < width && dig_val(ch) < base) { v = v * (uint64_t)base + (uint64_t)dig_val(ch); digits++; n++; ch = sget(src); }
            sunget(src, ch);
            if (!digits) goto done;
            any = 1;
            if (neg) v = 0 - v;
            if (!skip) {
                uint64_t d = *ap++;
                if (size == 8) *(uint64_t*)d = v;
                else if (size == 2) *(uint16_t*)d = (uint16_t)v;
                else if (size == 1) *(uint8_t*)d = (uint8_t)v;
                else *(uint32_t*)d = (uint32_t)v;
                assigned++;
            }
            continue;
        }
        case 'e': case 'E': case 'f': case 'F': case 'g': case 'G': case 'a': case 'A': {
            char b[512];
            int n = 0, ch = sget(src);
            while (ch != EOF && n < width && n < 510) {
                int ok = isdigit(ch) || ch == '.' || ((ch == '-' || ch == '+') && (n == 0 || b[n - 1] == 'e' || b[n - 1] == 'E' || b[n - 1] == 'p' || b[n - 1] == 'P'))
                         || strchr("eExXpPabcdefABCDEFinftyINFTYNnAa", ch);
                if (!ok) break;
                b[n++] = (char)ch;
                ch = sget(src);
            }
            b[n] = 0;
            char* end;
            double v = strtod(b, &end);
            int used = (int)(end - b);
            sunget(src, ch);
            for (int k = n - 1; k >= used; k--) { if (src->f) { src->pos--; if (k == n - 1) {} } else src->pos--; }
            if (src->f && used < n) src->pend = EOF - 1;
            if (!used) goto done;
            any = 1;
            if (!skip) {
                uint64_t d = *ap++;
                if (size == 5 || size == 8) *(double*)d = v; else *(float*)d = (float)v;
                assigned++;
            }
            continue;
        }
        case 's': case 'S': case 'c': case 'C': case '[': {
            int w = (conv == 'S' || conv == 'C') ? !f->wide : (wchar_arg >= 0 ? wchar_arg : f->wide);
            uint8_t set[256] = { 0 };
            int inv = 0;
            if (conv == '[') {
                if (fat(f, i) == '^') { inv = 1; i++; }
                if (fat(f, i) == ']') { set[']'] = 1; i++; }
                while (fat(f, i) && fat(f, i) != ']') {
                    uint32_t a = fat(f, i);
                    if (fat(f, i + 1) == '-' && fat(f, i + 2) && fat(f, i + 2) != ']') {
                        uint32_t b2 = fat(f, i + 2);
                        for (uint32_t k = a; k <= b2 && k < 256; k++) set[k] = 1;
                        i += 3;
                    } else { if (a < 256) set[a] = 1; i++; }
                }
                if (fat(f, i) == ']') i++;
            }
            uint64_t d = skip ? 0 : *ap++;
            uint32_t cap = UINT32_MAX;
            if (!skip && secure) cap = (uint32_t)*ap++;
            if (!skip && (!cap || !d)) { t_errno = 22; goto done; }
            int n = 0, ch;
            uint32_t o = 0;
            while (n < width && (ch = sget(src)) != EOF) {
                int stop = conv == 's' || conv == 'S' ? is_ws(ch) : conv == '[' ? (ch < 256 ? (set[ch] == inv) : !inv) : 0;
                if (stop) { sunget(src, ch); break; }
                n++;
                if (d) {
                    if (o + 1 > cap) { if (w) *(wch*)d = 0; else *(char*)d = 0; goto done; }
                    if (w) ((wch*)d)[o++] = (wch)ch; else ((char*)d)[o++] = (char)ch;
                }
            }
            if (!n) { if (!any && sget(src) == EOF) return EOF; goto done; }
            if (n < width && (conv == 'c' || conv == 'C')) goto done;
            any = 1;
            if (d && conv != 'c' && conv != 'C') {
                if (o + 1 > cap) { if (w) *(wch*)d = 0; else *(char*)d = 0; goto done; }
                if (w) ((wch*)d)[o] = 0; else ((char*)d)[o] = 0;
            }
            if (d) assigned++;
            continue;
        }
        default: goto done;
        }
    }
done:
    return assigned;
}
static void h___stdio_common_vsscanf(y0_ctx* c) {
    scansrc s = { (const uint8_t*)c->rdx, 0, 0, (size_t)c->r8, NULL, EOF - 1 };
    fmtsrc f = { (const uint8_t*)c->r9, 0 };
    if (!c->rdx || !c->r9) { t_errno = 22; RET(c, (uint32_t)EOF); return; }
    RET(c, (uint32_t)(int32_t)vscan(&s, c->rcx, &f, (uint64_t*)ARG(c, 5)));
}
static void h___stdio_common_vswscanf(y0_ctx* c) {
    scansrc s = { (const uint8_t*)c->rdx, 1, 0, (size_t)c->r8, NULL, EOF - 1 };
    fmtsrc f = { (const uint8_t*)c->r9, 1 };
    if (!c->rdx || !c->r9) { t_errno = 22; RET(c, (uint32_t)EOF); return; }
    RET(c, (uint32_t)(int32_t)vscan(&s, c->rcx, &f, (uint64_t*)ARG(c, 5)));
}

#define S2(n, A, B) static void h_##n(y0_ctx* c) { RET(c, n((A)c->rcx, (B)c->rdx)); }
#define S3(n, A, B, C) static void h_##n(y0_ctx* c) { RET(c, n((A)c->rcx, (B)c->rdx, (C)c->r8)); }
typedef const char* cs;
static char* guest_dup(const char* s) { size_t n = strlen(s) + 1; char* d = hn_guest_alloc(n, 0); if (d) memcpy(d, s, n); else t_errno = 12; return d; }
// Microsoft's give -1, 0 or 1, macOS' the difference.
static uint32_t sign(int v) { return (uint32_t)((v > 0) - (v < 0)); }
typedef char* ms;
// The engines copy the whole state of the game after every step, in one call of up to milliseconds.
enum { LONG_COPY = 1 << 18 };
int hn_w32_copy_outside(void* to, const void* from, size_t n);
static void h_memcpy(y0_ctx* c) {
    void* to = (void*)c->rcx; const void* from = (const void*)c->rdx; size_t n = (size_t)c->r8;
    if (n && (n < LONG_COPY || !hn_w32_copy_outside(to, from, n))) memmove(to, from, n);
    RET(c, to);
}
S3(memmove, void*, const void*, size_t) S3(memchr, const void*, int, size_t)
S3(strncpy, ms, cs, size_t) S3(strncat, ms, cs, size_t)
S2(strchr, cs, int) S2(strrchr, cs, int) S2(strstr, cs, cs) S2(strspn, cs, cs) S2(strcspn, cs, cs) S2(strpbrk, cs, cs)
static void h_memset(y0_ctx* c) { RET(c, memset((void*)c->rcx, (int)c->rdx, (size_t)c->r8)); }
static void h_memcmp(y0_ctx* c) { RET(c, sign(memcmp((const void*)c->rcx, (const void*)c->rdx, (size_t)c->r8))); }
static void h_strcmp(y0_ctx* c) { RET(c, sign(strcmp((cs)c->rcx, (cs)c->rdx))); }
static void h_strncmp(y0_ctx* c) { RET(c, sign(strncmp((cs)c->rcx, (cs)c->rdx, (size_t)c->r8))); }
static void h__stricmp(y0_ctx* c) { RET(c, (uint32_t)strcasecmp((cs)c->rcx, (cs)c->rdx)); }
static void h__strnicmp(y0_ctx* c) { RET(c, (uint32_t)strncasecmp((cs)c->rcx, (cs)c->rdx, (size_t)c->r8)); }
static void h__strdup(y0_ctx* c) { RET(c, c->rcx ? guest_dup((cs)c->rcx) : NULL); }
static __thread char* tok_save;
static void h_strtok(y0_ctx* c) { RET(c, strtok_r((char*)c->rcx, (cs)c->rdx, &tok_save)); }
static int copy_s(char* d, size_t dsz, const char* s, size_t n) {
    if (!d || !dsz) return t_errno = 22;
    if (!s) { d[0] = 0; return t_errno = 22; }
    size_t l = strnlen(s, n);
    if (l >= dsz) { d[0] = 0; return t_errno = 34; }
    memcpy(d, s, l);
    d[l] = 0;
    return 0;
}
static void h_strcpy_s(y0_ctx* c) { RET(c, copy_s((char*)c->rcx, (size_t)c->rdx, (cs)c->r8, SIZE_MAX)); }
static void h_strncpy_s(y0_ctx* c) {
    char* d = (char*)c->rcx;
    size_t dsz = (size_t)c->rdx, n = (size_t)c->r9;
    const char* s = (cs)c->r8;
    if (n == (size_t)-1 && d && dsz && s) { size_t l = strnlen(s, dsz - 1); memcpy(d, s, l); d[l] = 0; RET(c, strlen(s) >= dsz ? 80 : 0); return; }
    if (!n && d && dsz) { d[0] = 0; RET(c, 0); return; }
    RET(c, copy_s(d, dsz, s, n));
}

static uint16_t ctab[257];
static uint16_t* ct(void) {
    if (!ctab[1 + 'A']) {
        for (int ch = 0; ch < 128; ch++) {
            uint16_t v = 0;
            if (isupper(ch)) v |= 1 | 0x100;
            if (islower(ch)) v |= 2 | 0x100;
            if (isdigit(ch)) v |= 4;
            if (isspace(ch)) v |= 8;
            if (ispunct(ch)) v |= 0x10;
            if (iscntrl(ch)) v |= 0x20;
            if (ch == ' ' || ch == '\t') v |= 0x40;
            if (isxdigit(ch)) v |= 0x80;
            ctab[1 + ch] = v;
        }
    }
    return ctab + 1;
}
static uint16_t ctype_of(int ch) { return ch >= -1 && ch < 256 ? ct()[ch] : 0; }
static uint32_t crt_cp;
#define CT(n, m) static void h_##n(y0_ctx* c) { RET(c, ctype_of((int)c->rcx) & (m)); }
CT(isupper, 1) CT(isdigit, 4) CT(isspace, 8) CT(isalnum, 0x107)
static void h_toupper(y0_ctx* c) { int ch = (int)c->rcx; RET(c, (uint32_t)(ch >= 'a' && ch <= 'z' ? ch - 32 : ch)); }
#define WCT(n) static void h_##n(y0_ctx* c) { RET(c, (uint32_t)(n((wint_t)(uint16_t)c->rcx) != 0)); }
WCT(iswalpha) WCT(iswdigit) WCT(iswspace) WCT(iswalnum)
static void h_tolower(y0_ctx* c) { int ch = (int)c->rcx; RET(c, (uint32_t)(ch >= 'A' && ch <= 'Z' ? ch + 32 : ch)); }
static uint16_t wlo(uint16_t ch) { return (uint16_t)towlower(ch); }
static void h_towlower(y0_ctx* c) { RET(c, wlo((uint16_t)c->rcx)); }

static int wcmp(const wch* a, const wch* b, size_t n, int ci) {
    for (size_t i = 0; i < n; i++) {
        uint16_t x = a[i], y = b[i];
        if (ci) { x = wlo(x); y = wlo(y); }
        if (x != y) return x < y ? -1 : 1;
        if (!x) return 0;
    }
    return 0;
}
static void h_wcscmp(y0_ctx* c) { RET(c, (uint32_t)wcmp((const wch*)c->rcx, (const wch*)c->rdx, SIZE_MAX, 0)); }
static void h_wcsncmp(y0_ctx* c) { RET(c, (uint32_t)wcmp((const wch*)c->rcx, (const wch*)c->rdx, (size_t)c->r8, 0)); }
static void h__wcsicmp(y0_ctx* c) { RET(c, (uint32_t)wcmp((const wch*)c->rcx, (const wch*)c->rdx, SIZE_MAX, 1)); }
static void h__wcsnicmp(y0_ctx* c) { RET(c, (uint32_t)wcmp((const wch*)c->rcx, (const wch*)c->rdx, (size_t)c->r8, 1)); }
static void h_wcschr(y0_ctx* c) { const wch* s = (const wch*)c->rcx; wch ch = (wch)c->rdx; for (;; s++) { if (*s == ch) { RET(c, s); return; } if (!*s) break; } RET(c, 0); }
static void h_wcsstr(y0_ctx* c) {
    const wch* h = (const wch*)c->rcx;
    const wch* n = (const wch*)c->rdx;
    size_t nl = wlen(n);
    if (!nl) { RET(c, h); return; }
    for (; *h; h++) if (!wcmp(h, n, nl, 0) || (wnlen(h, nl) == nl && !memcmp(h, n, nl * 2))) { RET(c, h); return; }
    RET(c, 0);
}
static int wcopy_s(wch* d, size_t dsz, const wch* s, size_t n) {
    if (!d || !dsz) return t_errno = 22;
    if (!s) { d[0] = 0; return t_errno = 22; }
    size_t l = wnlen(s, n);
    if (l >= dsz) { d[0] = 0; return t_errno = 34; }
    memcpy(d, s, l * 2);
    d[l] = 0;
    return 0;
}
static void h_wcscpy_s(y0_ctx* c) { RET(c, wcopy_s((wch*)c->rcx, (size_t)c->rdx, (const wch*)c->r8, SIZE_MAX)); }
static void h_wcsncpy_s(y0_ctx* c) {
    wch* d = (wch*)c->rcx;
    size_t dsz = (size_t)c->rdx, n = (size_t)c->r9;
    const wch* s = (const wch*)c->r8;
    if (n == (size_t)-1 && d && dsz && s) { size_t l = wnlen(s, dsz - 1); memcpy(d, s, l * 2); d[l] = 0; RET(c, wlen(s) >= dsz ? 80 : 0); return; }
    if (!n && d && dsz) { d[0] = 0; RET(c, 0); return; }
    RET(c, wcopy_s(d, dsz, s, n));
}
static size_t w2tmp(const wch* w, char* out, size_t cap) {
    size_t i = 0;
    for (; w[i] && i < cap - 1; i++) out[i] = w[i] < 0x80 ? (char)w[i] : '\x7f';
    out[i] = 0;
    return i;
}

static int64_t parse_int(const char* s, char** end, int base, int bits, int sgn) {
    const char* p = s;
    while (isspace((uint8_t)*p)) p++;
    int neg = 0;
    if (base < 0 || base == 1 || base > 36) { t_errno = 22; if (end) *end = (char*)s; return 0; }
    if (*p == '+' || *p == '-') neg = *p++ == '-';
    errno = 0;
    char* e;
    uint64_t m = strtoull(p, &e, base);
    if (e == p) { if (end) *end = (char*)s; return 0; }
    if (end) *end = e;
    int range = errno == ERANGE;
    uint64_t lim = sgn ? (bits == 64 ? (uint64_t)INT64_MAX : (uint64_t)INT32_MAX) + (neg ? 1 : 0) : (bits == 64 ? UINT64_MAX : UINT32_MAX);
    if (range || m > lim) {
        t_errno = 34;
        if (sgn) return neg ? (bits == 64 ? INT64_MIN : INT32_MIN) : (bits == 64 ? INT64_MAX : INT32_MAX);
        return bits == 64 ? (int64_t)UINT64_MAX : (int64_t)UINT32_MAX;
    }
    uint64_t v = neg ? 0 - m : m;
    if (!sgn && bits == 32) v &= 0xffffffffu;
    return (int64_t)v;
}
static void h_strtol(y0_ctx* c) { RET(c, (uint32_t)(int32_t)parse_int((cs)c->rcx, (char**)c->rdx, (int)c->r8, 32, 1)); }
static void h_strtoul(y0_ctx* c) { RET(c, (uint32_t)parse_int((cs)c->rcx, (char**)c->rdx, (int)c->r8, 32, 0)); }
static void h_atoi(y0_ctx* c) { RET(c, (uint32_t)(int32_t)parse_int((cs)c->rcx, NULL, 10, 32, 1)); }
static void h_atol(y0_ctx* c) { h_atoi(c); }
static void h_atoll(y0_ctx* c) { RET(c, parse_int((cs)c->rcx, NULL, 10, 64, 1)); }
static void h__atoi64(y0_ctx* c) { h_atoll(c); }
static const char* loc_num(const char* s, char* buf, size_t cap) {
    if (crt_dec == '.') return s;
    size_t i = 0;
    for (; s[i] && i + 1 < cap; i++) buf[i] = s[i] == '.' ? '#' : s[i] == crt_dec ? '.' : s[i];
    buf[i] = 0;
    return buf;
}
static double parse_dbl(const char* s, char** end) {
    char b[512];
    const char* p = loc_num(s, b, sizeof b);
    char* e;
    errno = 0;
    double v = strtod(p, &e);
    if (end) *end = (char*)s + (e - p);
    if (errno == ERANGE) t_errno = 34;
    return v;
}
static void h_strtod(y0_ctx* c) { RETD(c, parse_dbl((cs)c->rcx, (char**)c->rdx)); }
static void h_atof(y0_ctx* c) { RETD(c, parse_dbl((cs)c->rcx, NULL)); }
static void wparse(y0_ctx* c, int kind) {
    char b[512];
    const wch* w = (const wch*)c->rcx;
    w2tmp(w, b, sizeof b);
    char* e = b;
    int64_t v = 0;
    double d = 0;
    if (kind == 0) v = (int32_t)parse_int(b, &e, (int)c->r8, 32, 1);
    else if (kind == 1) v = (uint32_t)parse_int(b, &e, (int)c->r8, 32, 0);
    else if (kind == 2) v = parse_int(b, &e, (int)c->r8, 64, 1);
    else if (kind == 3) v = parse_int(b, &e, (int)c->r8, 64, 0);
    else d = parse_dbl(b, &e);
    if (c->rdx) *(const wch**)c->rdx = w + (e - b);
    if (kind == 4) RETD(c, d);
    else RET(c, kind < 2 ? (uint64_t)(uint32_t)v : (uint64_t)v);
}
static void h_wcstol(y0_ctx* c) { wparse(c, 0); }
static void h_wcstoul(y0_ctx* c) { wparse(c, 1); }

int k32_cp_a2w(uint32_t cp, const char* s, int n, uint16_t* out, int cap);
int k32_cp_w2a(uint32_t cp, const uint16_t* s, int n, char* out, int cap);
int k32_cp_lead(uint32_t cp, uint8_t b);
static int crt_w2a(const wch* s, int n, char* out, int cap) {
    if (crt_cp) return k32_cp_w2a(crt_cp, s, n, out, cap);
    if (n < 0) n = (int)wlen(s) + 1;
    for (int i = 0; i < n; i++) if (s[i] > 255) return -1;
    if (!out) return n;
    int k = n < cap ? n : cap;
    for (int i = 0; i < k; i++) out[i] = (char)s[i];
    return k;
}
static void h_wcstombs(y0_ctx* c) {
    const wch* s = (const wch*)c->rdx;
    char* d = (char*)c->rcx;
    if (!s) { t_errno = 22; RET(c, -1); return; }
    size_t n = (size_t)c->r8, l = wlen(s);
    if (l > INT_MAX) { t_errno = 42; RET(c, -1); return; }
    int need = l ? crt_w2a(s, (int)l, NULL, 0) : 0;
    if (need < 0) { t_errno = 42; RET(c, -1); return; }
    if (!d) { RET(c, need); return; }
    char* tmp = malloc((size_t)need + 1);
    if (!tmp) { t_errno = 12; RET(c, -1); return; }
    if (l) crt_w2a(s, (int)l, tmp, need);
    size_t k = (size_t)need < n ? (size_t)need : n;
    memcpy(d, tmp, k);
    if (k < n) d[k] = 0;
    free(tmp);
    RET(c, k);
}

static __thread uint32_t holdrand = 1;
static void h_srand(y0_ctx* c) { holdrand = (uint32_t)c->rcx; }
static void h_rand(y0_ctx* c) { holdrand = holdrand * 214013u + 2531011u; RET(c, (holdrand >> 16) & 0x7fff); }
static void h_div(y0_ctx* c) {
    int32_t a = (int32_t)c->rcx, b = (int32_t)c->rdx;
    if (!b) { RET(c, 0); return; }
    if (a == INT32_MIN && b == -1) { RET(c, (uint32_t)INT32_MIN); return; }
    RET(c, (uint64_t)(uint32_t)(a / b) | (uint64_t)(uint32_t)(a % b) << 32);
}
static void h_ldiv(y0_ctx* c) { h_div(c); }

const char* k32_locale_lookup(const char* name, uint32_t* lcid, uint32_t* acp, const char** lang, const char** ctry, const char** dec, const char** thou);
int k32_cp_valid(uint32_t cp);
static char crt_dec = '.';

typedef struct { int32_t sec, min, hour, mday, mon, year, wday, yday, isdst; } wtm;
static void to_wtm(const struct tm* t, wtm* w) { *w = (wtm){ t->tm_sec, t->tm_min, t->tm_hour, t->tm_mday, t->tm_mon, t->tm_year, t->tm_wday, t->tm_yday, t->tm_isdst }; }
static void from_wtm(const wtm* w, struct tm* t) { memset(t, 0, sizeof *t); t->tm_sec = w->sec; t->tm_min = w->min; t->tm_hour = w->hour; t->tm_mday = w->mday; t->tm_mon = w->mon; t->tm_year = w->year; t->tm_wday = w->wday; t->tm_yday = w->yday; t->tm_isdst = w->isdst; }
static __thread wtm tm_buf;
static void h__time64(y0_ctx* c) { int64_t t = (int64_t)time(NULL); if (c->rcx) *(int64_t*)c->rcx = t; RET(c, t); }
static int tm_conv(int64_t t, wtm* out, int local) {
    if (t < 0 || t > 32535215999ll) { memset(out, 0xff, sizeof *out); t_errno = 22; return 22; }
    time_t tt = (time_t)t;
    struct tm r;
    if (!(local ? localtime_r(&tt, &r) : gmtime_r(&tt, &r))) return 22;
    to_wtm(&r, out);
    return 0;
}
static void h__gmtime64(y0_ctx* c) { RET(c, c->rcx && !tm_conv(*(int64_t*)c->rcx, &tm_buf, 0) ? &tm_buf : NULL); }
static void h__gmtime64_s(y0_ctx* c) { RET(c, c->rcx && c->rdx ? tm_conv(*(int64_t*)c->rdx, (wtm*)c->rcx, 0) : 22); }
static void h__localtime64_s(y0_ctx* c) { RET(c, c->rcx && c->rdx ? tm_conv(*(int64_t*)c->rdx, (wtm*)c->rcx, 1) : 22); }
static void mk(y0_ctx* c, int gm, int bits) {
    if (!c->rcx) { t_errno = 22; RET(c, -1); return; }
    wtm* w = (wtm*)c->rcx;
    struct tm t;
    from_wtm(w, &t);
    time_t r = gm ? timegm(&t) : mktime(&t);
    if (r == (time_t)-1) { RET(c, (uint64_t)-1); return; }
    to_wtm(&t, w);
    RET(c, bits == 32 ? (uint64_t)(uint32_t)(int32_t)r : (uint64_t)(int64_t)r);
}
static void h__mkgmtime64(y0_ctx* c) { mk(c, 1, 64); }
static void asctime_into(char* b, const wtm* w) {
    static const char* d[] = { "Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat" };
    static const char* m[] = { "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec" };
    snprintf(b, 26, "%s %s %02d %02d:%02d:%02d %d\n", d[(w->wday % 7 + 7) % 7], m[(w->mon % 12 + 12) % 12], w->mday, w->hour, w->min, w->sec, w->year + 1900);
}
static __thread char asc_buf[32];
static void h__ctime64(y0_ctx* c) { wtm w; if (!c->rcx || tm_conv(*(int64_t*)c->rcx, &w, 1)) { RET(c, 0); return; } asctime_into(asc_buf, &w); RET(c, asc_buf); }

static uint16_t win_mode(const struct stat* st) {
    uint16_t m = S_ISDIR(st->st_mode) ? 0x4000 : S_ISREG(st->st_mode) ? 0x8000 : 0x2000;
    m |= 0x100;
    if (st->st_mode & S_IWUSR) m |= 0x80;
    if (S_ISDIR(st->st_mode)) m |= 0x40;
    m |= (uint16_t)((m & 0x1c0) >> 3 | (m & 0x1c0) >> 6);
    return m;
}
static void fill_stat(uint8_t* b, const struct stat* st, int big_size, int big_time) {
    uint32_t dev = 2;
    uint16_t mode = win_mode(st);
    int16_t nlink = 1;
    memset(b, 0, !big_time ? 36 : !big_size ? 48 : 56);
    memcpy(b, &dev, 4);
    memcpy(b + 6, &mode, 2);
    memcpy(b + 8, &nlink, 2);
    memcpy(b + 16, &dev, 4);
    int64_t a = st->st_atimespec.tv_sec, m = st->st_mtimespec.tv_sec, cr = st->st_birthtimespec.tv_sec;
    if (!big_time) {
        int32_t sz = (int32_t)st->st_size, a3 = (int32_t)a, m3 = (int32_t)m, c3 = (int32_t)cr;
        memcpy(b + 20, &sz, 4); memcpy(b + 24, &a3, 4); memcpy(b + 28, &m3, 4); memcpy(b + 32, &c3, 4);
    } else if (!big_size) {
        int32_t sz = (int32_t)st->st_size;
        memcpy(b + 20, &sz, 4); memcpy(b + 24, &a, 8); memcpy(b + 32, &m, 8); memcpy(b + 40, &cr, 8);
    } else {
        int64_t sz = st->st_size;
        memcpy(b + 24, &sz, 8); memcpy(b + 32, &a, 8); memcpy(b + 40, &m, 8); memcpy(b + 48, &cr, 8);
    }
}
static int stat_path(const char* p, struct stat* st) {
    char hp[1024];
    if (!p || !*p || !k32_to_host(p, hp)) { t_errno = 2; return -1; }
    size_t l = strlen(p);
    if (l > 1 && (p[l - 1] == '\\' || p[l - 1] == '/') && !(l == 3 && p[1] == ':')) {
        if (HN_WITHOUT_TURN(stat(hp, st)) || !S_ISDIR(st->st_mode)) { t_errno = 2; return -1; }
        return 0;
    }
    if (HN_WITHOUT_TURN(stat(hp, st))) { seterr(errno); return -1; }
    return 0;
}
static void stat_any(y0_ctx* c, int wide, int bs, int bt) {
    if (!c->rcx || !c->rdx) { t_errno = 22; RET(c, (uint32_t)-1); return; }
    char p[1024];
    if (wide) w2n((const wch*)c->rcx, p, sizeof p); else snprintf(p, sizeof p, "%s", (cs)c->rcx);
    struct stat st;
    if (stat_path(p, &st)) { RET(c, (uint32_t)-1); return; }
    fill_stat((uint8_t*)c->rdx, &st, bs, bt);
    RET(c, 0);
}
static void h__stat64i32(y0_ctx* c) { stat_any(c, 0, 0, 1); }
static void h__wassert(y0_ctx* c) {
    char m[512], f[512];
    w2n((const wch*)c->rcx, m, sizeof m);
    w2n((const wch*)c->rdx, f, sizeof f);
    char what[1100];
    snprintf(what, sizeof what, "the game's own check failed: %s (%s:%u)", m, f, (unsigned)c->r8);
    flush_all();
    hn_w32_stop(74, what);
}

static void h___std_type_info_destroy_list(y0_ctx* c) { }
static void h___std_exception_copy(y0_ctx* c) {
    if (!c->rcx || !c->rdx) return;
    uint64_t* src = (uint64_t*)c->rcx;
    uint64_t* dst = (uint64_t*)c->rdx;
    if (src[1] && src[0]) { dst[0] = (uint64_t)guest_dup((const char*)src[0]); dst[1] = 1; }
    else { dst[0] = src[0]; dst[1] = 0; }
}
static void h___std_exception_destroy(y0_ctx* c) { if (!c->rcx) return; uint64_t* d = (uint64_t*)c->rcx; if (d[1]) hn_guest_free((void*)d[0]); d[0] = 0; d[1] = 0; }
static void h___std_terminate(y0_ctx* c) { h_terminate(c); }
uint64_t k32_create_thread(uint64_t stack, uint64_t start, uint64_t param, uint32_t flags, uint32_t* tid);
_Noreturn void k32_exit_thread(uint32_t code);
static void h__beginthreadex(y0_ctx* c) {
    if (!c->r8) { t_errno = 22; RET(c, 0); return; }
    uint64_t h = k32_create_thread(c->rdx, c->r8, c->r9, (uint32_t)ARG(c, 4), (uint32_t*)ARG(c, 5));
    if (!h) t_errno = 11;
    RET(c, h);
}
static void h__endthreadex(y0_ctx* c) { k32_exit_thread((uint32_t)c->rcx); }

// What the program offers the game. HN_EXPORT is in host.h.
HN_EXPORT(_errno)
HN_EXPORT(strerror)
HN_EXPORT(strerror_s)
HN_EXPORT(_configure_narrow_argv)
HN_EXPORT(_initialize_narrow_environment)
HN_EXPORT(getenv)
HN_EXPORT(_initialize_onexit_table)
HN_EXPORT(_register_onexit_function)
HN_EXPORT(_execute_onexit_table)
HN_EXPORT(_crt_atexit)
HN_EXPORT(_crt_at_quick_exit)
HN_EXPORT(exit)
HN_EXPORT(_exit)
HN_EXPORT(_cexit)
HN_EXPORT(abort)
HN_EXPORT(terminate)
HN_EXPORT(_invalid_parameter_noinfo)
HN_EXPORT(_invalid_parameter_noinfo_noreturn)
HN_EXPORT(_initterm)
HN_EXPORT(_initterm_e)
HN_EXPORT(_callnewh)
HN_EXPORT(_set_purecall_handler)
HN_EXPORT(_purecall)
HN_EXPORT(_seh_filter_dll)
HN_EXPORT(raise)
HN_EXPORT(_controlfp_s)
HN_EXPORT(_control87)
HN_EXPORT(_clearfp)
HN_EXPORT(_fpreset)
HN_EXPORT(__acrt_iob_func)
HN_EXPORT(fopen)
HN_EXPORT(fopen_s)
HN_EXPORT(fclose)
HN_EXPORT(fgets)
HN_EXPORT(fread)
HN_EXPORT(fwrite)
HN_EXPORT(fseek)
HN_EXPORT(ftell)
HN_EXPORT(fflush)
HN_EXPORT(__stdio_common_vsprintf)
HN_EXPORT(__stdio_common_vswprintf)
HN_EXPORT(__stdio_common_vsprintf_s)
HN_EXPORT(__stdio_common_vswprintf_s)
HN_EXPORT(__stdio_common_vsnwprintf_s)
HN_EXPORT(__stdio_common_vfprintf)
HN_EXPORT(__stdio_common_vsscanf)
HN_EXPORT(__stdio_common_vswscanf)
HN_EXPORT(memcpy)
HN_EXPORT(memmove)
HN_EXPORT(memchr)
HN_EXPORT(memset)
HN_EXPORT(memcmp)
HN_EXPORT(strncpy)
HN_EXPORT(strncat)
HN_EXPORT(strchr)
HN_EXPORT(strrchr)
HN_EXPORT(strstr)
HN_EXPORT(strspn)
HN_EXPORT(strcspn)
HN_EXPORT(strpbrk)
HN_EXPORT(strcmp)
HN_EXPORT(strncmp)
HN_EXPORT(_stricmp)
HN_EXPORT(_strnicmp)
HN_EXPORT(_strdup)
HN_EXPORT(strtok)
HN_EXPORT(strcpy_s)
HN_EXPORT(strncpy_s)
HN_EXPORT(isupper)
HN_EXPORT(isdigit)
HN_EXPORT(isspace)
HN_EXPORT(isalnum)
HN_EXPORT(toupper)
HN_EXPORT(tolower)
HN_EXPORT(iswalpha)
HN_EXPORT(iswdigit)
HN_EXPORT(iswspace)
HN_EXPORT(iswalnum)
HN_EXPORT(towlower)
HN_EXPORT(wcscmp)
HN_EXPORT(wcsncmp)
HN_EXPORT(_wcsicmp)
HN_EXPORT(_wcsnicmp)
HN_EXPORT(wcschr)
HN_EXPORT(wcsstr)
HN_EXPORT(wcscpy_s)
HN_EXPORT(wcsncpy_s)
HN_EXPORT(strtol)
HN_EXPORT(strtoul)
HN_EXPORT(atoi)
HN_EXPORT(atol)
HN_EXPORT(_atoi64)
HN_EXPORT(strtod)
HN_EXPORT(atof)
HN_EXPORT(wcstol)
HN_EXPORT(wcstoul)
HN_EXPORT(wcstombs)
HN_EXPORT(srand)
HN_EXPORT(rand)
HN_EXPORT(div)
HN_EXPORT(ldiv)
HN_EXPORT(_time64)
HN_EXPORT(_gmtime64)
HN_EXPORT(_gmtime64_s)
HN_EXPORT(_localtime64_s)
HN_EXPORT(_mkgmtime64)
HN_EXPORT(_ctime64)
HN_EXPORT(_stat64i32)
HN_EXPORT(_wassert)
HN_EXPORT(__std_type_info_destroy_list)
HN_EXPORT(__std_exception_copy)
HN_EXPORT(__std_exception_destroy)
HN_EXPORT(__std_terminate)
HN_EXPORT(_beginthreadex)
HN_EXPORT(_endthreadex)
