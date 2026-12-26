// From decanter's host/advapi.c (MIT, see LICENSE and README.md), cut down to what the game imports.
#include "k32.h"
#include <ctype.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <unistd.h>

enum { REG_NONE, REG_SZ, REG_EXPAND_SZ, REG_BINARY, REG_DWORD, REG_DWORD_BE, REG_LINK, REG_MULTI_SZ, REG_QWORD = 11 };

typedef struct rval { uint16_t* name; uint32_t type, size; uint8_t* data; } rval;
typedef struct rkey {
    uint16_t* name;
    struct rkey* parent;
    struct rkey** sub;
    int nsub, capsub;
    rval* vals;
    int nval, capval;
    int dead;
    uint64_t mtime;
} rkey;

static pthread_mutex_t rm = PTHREAD_MUTEX_INITIALIZER;
static rkey* roots[7];
static rkey* hkeys[4096];
#define HK_BASE 0x7e000000ull

static uint16_t up(uint16_t c) {
    if (c >= 'a' && c <= 'z') return c - 32;
    if (c >= 0xe0 && c <= 0xfe && c != 0xf7) return c - 32;
    return c;
}
static int wicmp(const uint16_t* a, const uint16_t* b) {
    for (;; a++, b++) {
        uint16_t x = up(*a), y = up(*b);
        if (x != y || !x) return (int)x - (int)y;
    }
}
static int wicmpn(const uint16_t* a, const uint16_t* b, size_t n) {
    for (size_t i = 0; i < n; i++) {
        uint16_t x = up(a[i]), y = up(b[i]);
        if (x != y) return (int)x - (int)y;
        if (!x) return 0;
    }
    return b[n] ? -1 : 0;
}
static uint16_t* wdupn(const uint16_t* s, size_t n) {
    uint16_t* d = malloc((n + 1) * 2);
    memcpy(d, s, n * 2);
    d[n] = 0;
    return d;
}
static uint16_t* wdup(const uint16_t* s) { return wdupn(s, k32_wlen(s)); }

static rkey* key_new(rkey* parent, const uint16_t* name, size_t n) {
    rkey* k = calloc(1, sizeof *k);
    k->name = wdupn(name, n);
    k->parent = parent;
    k->mtime = k32_filetime_now();
    if (parent) {
        if (parent->nsub == parent->capsub) {
            parent->capsub = parent->capsub ? parent->capsub * 2 : 4;
            parent->sub = realloc(parent->sub, (size_t)parent->capsub * sizeof *parent->sub);
        }
        int i = parent->nsub;
        while (i > 0 && wicmp(parent->sub[i - 1]->name, k->name) > 0) { parent->sub[i] = parent->sub[i - 1]; i--; }
        parent->sub[i] = k;
        parent->nsub++;
    }
    return k;
}
static rkey* child(rkey* k, const uint16_t* name, size_t n) {
    for (int i = 0; i < k->nsub; i++) if (!wicmpn(name, k->sub[i]->name, n)) return k->sub[i];
    return NULL;
}
static rval* val_find(rkey* k, const uint16_t* name) {
    static const uint16_t empty[1] = { 0 };
    if (!name) name = empty;
    for (int i = 0; i < k->nval; i++) if (!wicmp(k->vals[i].name, name)) return &k->vals[i];
    return NULL;
}

static void hexw(FILE* f, const uint8_t* p, size_t n) { for (size_t i = 0; i < n; i++) fprintf(f, "%02x", p[i]); }
static void save_key(FILE* f, rkey* k, int depth) {
    fprintf(f, "K %d ", depth);
    hexw(f, (const uint8_t*)k->name, k32_wlen(k->name) * 2);
    fputc('\n', f);
    for (int i = 0; i < k->nval; i++) {
        fprintf(f, "V %u ", k->vals[i].type);
        hexw(f, (const uint8_t*)k->vals[i].name, k32_wlen(k->vals[i].name) * 2);
        fputs(" :", f);
        hexw(f, k->vals[i].data, k->vals[i].size);
        fputc('\n', f);
    }
    for (int i = 0; i < k->nsub; i++) save_key(f, k->sub[i], depth + 1);
}
static char reg_path[1100];
// Snapshot the registry under rm. Serialize disk writes off the turn and
// discard an older snapshot if a newer one has already reached disk.
static pthread_mutex_t disk = PTHREAD_MUTEX_INITIALIZER;
static uint64_t saved;
static int flush_registry(const char* bytes, size_t len, uint64_t number) {
    pthread_mutex_lock(&disk);
    if (number > saved) {
        char tmp[1200];
        snprintf(tmp, sizeof tmp, "%s.XXXXXX", reg_path);
        int fd = mkstemp(tmp);
        if (fd >= 0) {
            FILE* f = fdopen(fd, "w");
            int ok = f && fwrite(bytes, 1, len, f) == len;
            if (f) { if (fclose(f)) ok = 0; } else close(fd);
            if (ok && !rename(tmp, reg_path)) saved = number;
            else unlink(tmp);
        }
    }
    pthread_mutex_unlock(&disk);
    return 0;
}
static void reg_save(void) {
    static uint64_t number;
    if (!reg_path[0]) return;
    char* bytes = NULL;
    size_t len = 0;
    FILE* f = open_memstream(&bytes, &len);
    if (!f) return;
    for (int i = 1; i < 6; i++) if (i != 4) { fprintf(f, "R %d\n", i); save_key(f, roots[i], 0); }
    int failed = ferror(f);
    if (!fclose(f) && !failed) {
        uint64_t version = ++number;
        pthread_mutex_unlock(&rm);
        (void)HN_WITHOUT_TURN(flush_registry(bytes, len, version));
        pthread_mutex_lock(&rm);
    }
    free(bytes);
}
static size_t unhex(const char* s, uint8_t* out, size_t cap) {
    size_t n = 0;
    while (n < cap && isxdigit((unsigned char)s[0]) && isxdigit((unsigned char)s[1])) {
        unsigned v;
        sscanf(s, "%2x", &v);
        out[n++] = (uint8_t)v;
        s += 2;
    }
    return n;
}
static void set_val(rkey* k, const uint16_t* name, uint32_t type, const void* data, uint32_t size);
static void reg_load(void) {
    FILE* f = fopen(reg_path, "r");
    if (!f) return;
    char* line = NULL;
    size_t cap = 0;
    rkey* stack[256] = { 0 };
    rkey* cur = NULL;
    size_t bcap = 1 << 20;
    uint8_t* buf = malloc(bcap);
    if (!buf) { fclose(f); return; }
    ssize_t len;
    while ((len = getline(&line, &cap, f)) > 0) {
        if (len < 3 || line[1] != ' ') continue;
        if ((size_t)len / 2 + 2 > bcap) {
            uint8_t* grown = realloc(buf, (size_t)len);
            if (!grown) break;
            buf = grown;
            bcap = (size_t)len;
        }
        if (line[0] == 'R') {
            int r = atoi(line + 2);
            cur = r >= 1 && r <= 5 && r != 4 ? roots[r] : NULL;
            stack[0] = cur;
            continue;
        }
        if (!stack[0]) continue;
        if (line[0] == 'K') {
            int depth = atoi(line + 2);
            const char* h = strchr(line + 2, ' ');
            if (!h || depth < 0 || depth > 254) { cur = NULL; continue; }
            if (depth == 0) { cur = stack[0]; continue; }
            if (!stack[depth - 1]) { cur = NULL; continue; }
            size_t n = unhex(h + 1, buf, bcap) / 2;
            rkey* k = child(stack[depth - 1], (uint16_t*)buf, n);
            cur = stack[depth] = k ? k : key_new(stack[depth - 1], (uint16_t*)buf, n);
            stack[depth + 1] = NULL;
        } else if (line[0] == 'V' && cur) {
            uint32_t type = (uint32_t)strtoul(line + 2, NULL, 10);
            const char* h = strchr(line + 2, ' ');
            const char* d = h ? strstr(h, " :") : NULL;
            if (!d) continue;
            size_t n = unhex(h + 1, buf, bcap) / 2;
            uint16_t* name = wdupn((uint16_t*)buf, n);
            size_t dn = unhex(d + 2, buf, bcap);
            set_val(cur, name, type, buf, (uint32_t)dn);
            free(name);
        }
    }
    free(buf);
    free(line);
    fclose(f);
}

static void set_val(rkey* k, const uint16_t* name, uint32_t type, const void* data, uint32_t size) {
    static const uint16_t empty[1] = { 0 };
    rval* v = val_find(k, name ? name : empty);
    if (!v) {
        if (k->nval == k->capval) { k->capval = k->capval ? k->capval * 2 : 4; k->vals = realloc(k->vals, (size_t)k->capval * sizeof *k->vals); }
        v = &k->vals[k->nval++];
        v->name = wdup(name ? name : empty);
        v->data = NULL;
    }
    free(v->data);
    v->type = type;
    v->size = size;
    v->data = malloc(size ? size : 1);
    if (size) memcpy(v->data, data, size);
    k->mtime = k32_filetime_now();
}
static void set_sz(rkey* k, const char* name, uint32_t type, const char* s) {
    uint16_t n[256], w[1024];
    k32_u2w(name, n, 256);
    size_t l = k32_u2w(s, w, 1024);
    set_val(k, n, type, w, (uint32_t)(l + 1) * 2);
}
static void set_dw(rkey* k, const char* name, uint32_t v) { uint16_t n[256]; k32_u2w(name, n, 256); set_val(k, n, REG_DWORD, &v, 4); }
static rkey* mkpath(rkey* k, const char* path) {
    uint16_t w[512];
    size_t n = k32_u2w(path, w, 512);
    size_t s = 0;
    for (size_t i = 0; i <= n; i++) {
        if (i == n || w[i] == '\\') {
            if (i > s) { rkey* c = child(k, w + s, i - s); k = c ? c : key_new(k, w + s, i - s); }
            s = i + 1;
        }
    }
    return k;
}

static void reg_init(void) {
    static int done;
    if (done) return;
    done = 1;
    static const uint16_t nm[1] = { 0 };
    for (int i = 1; i < 6; i++) roots[i] = key_new(NULL, nm, 0);
    roots[0] = mkpath(roots[2], "SOFTWARE\\Classes");
    roots[4] = roots[3];
    rkey* users_def = mkpath(roots[3], ".DEFAULT");
    (void)users_def;
    rkey* cv = mkpath(roots[2], "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    set_sz(cv, "ProductName", REG_SZ, "Windows 10 Pro");
    set_sz(cv, "EditionID", REG_SZ, "Professional");
    set_sz(cv, "InstallationType", REG_SZ, "Client");
    set_sz(cv, "CurrentVersion", REG_SZ, "6.3");
    set_sz(cv, "CurrentBuild", REG_SZ, "19045");
    set_sz(cv, "CurrentBuildNumber", REG_SZ, "19045");
    set_sz(cv, "DisplayVersion", REG_SZ, "22H2");
    set_sz(cv, "ReleaseId", REG_SZ, "2009");
    set_sz(cv, "SystemRoot", REG_SZ, "C:\\Windows");
    set_sz(cv, "RegisteredOwner", REG_SZ, "Player");
    set_dw(cv, "CurrentMajorVersionNumber", 10);
    set_dw(cv, "CurrentMinorVersionNumber", 0);
    set_dw(cv, "UBR", 3803);
    rkey* wcv = mkpath(roots[2], "SOFTWARE\\Microsoft\\Windows\\CurrentVersion");
    set_sz(wcv, "ProgramFilesDir", REG_SZ, "C:\\Program Files");
    set_sz(wcv, "ProgramFilesDir (x86)", REG_SZ, "C:\\Program Files (x86)");
    set_sz(wcv, "CommonFilesDir", REG_SZ, "C:\\Program Files\\Common Files");
    set_sz(wcv, "ProgramW6432Dir", REG_SZ, "C:\\Program Files");
    rkey* cpu = mkpath(roots[2], "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");
    char brand[128] = "Apple Silicon";
    size_t bl = sizeof brand;
    sysctlbyname("machdep.cpu.brand_string", brand, &bl, NULL, 0);
    set_sz(cpu, "ProcessorNameString", REG_SZ, brand);
    set_sz(cpu, "VendorIdentifier", REG_SZ, "GenuineIntel");
    set_sz(cpu, "Identifier", REG_SZ, "Intel64 Family 6 Model 60 Stepping 3");
    set_dw(cpu, "~MHz", 3200);
    mkpath(roots[1], "Software\\Microsoft\\Windows\\CurrentVersion");
    rkey* desk = mkpath(roots[1], "Control Panel\\Desktop");
    set_sz(desk, "WheelScrollLines", REG_SZ, "3");
    mkpath(roots[1], "Environment");
    mkpath(roots[1], "Software\\Classes");
    const char* ur = k32_user_root();
    if (ur && *ur) {
        snprintf(reg_path, sizeof reg_path, "%s/registry.txt", ur);
        reg_load();
    }
    rkey* cr = mkpath(roots[2], "SOFTWARE\\Microsoft\\Cryptography");
    if (!val_find(cr, (const uint16_t[]){ 'M', 'a', 'c', 'h', 'i', 'n', 'e', 'G', 'u', 'i', 'd', 0 })) {
        uint8_t g[16];
        arc4random_buf(g, 16);
        char s[40];
        snprintf(s, sizeof s, "%02x%02x%02x%02x-%02x%02x-4%x%02x-%x%x%02x-%02x%02x%02x%02x%02x%02x", g[0], g[1], g[2], g[3], g[4], g[5], g[6] & 15, g[7],
                 8 | (g[8] & 3), g[8] >> 4, g[9], g[10], g[11], g[12], g[13], g[14], g[15]);
        set_sz(cr, "MachineGuid", REG_SZ, s);
        reg_save();
    }
}

static rkey* hk_get(uint64_t h) {
    uint32_t lo = (uint32_t)h, hi = (uint32_t)(h >> 32);
    if (lo >= 0x80000000u && lo <= 0x80000005u && (hi == 0 || hi == 0xffffffffu)) { reg_init(); return roots[lo - 0x80000000u]; }
    if (h >= HK_BASE && h < HK_BASE + 4096) return hkeys[h - HK_BASE];
    return NULL;
}
static uint64_t hk_new(rkey* k) {
    for (int i = 1; i < 4096; i++) if (!hkeys[i]) { hkeys[i] = k; return HK_BASE + (uint64_t)i; }
    return 0;
}
static int is_str(uint32_t t) { return t == REG_SZ || t == REG_EXPAND_SZ || t == REG_MULTI_SZ; }

static long walk(rkey* k, const uint16_t* path, int create, rkey** out, int* created) {
    if (created) *created = 0;
    if (!k) return 6;
    if (k->dead) return 1018;
    if (!path) { *out = k; return 0; }
    size_t n = k32_wlen(path), s = 0;
    while (s < n && path[s] == '\\') s++;
    for (size_t i = s; i <= n; i++) {
        if (i == n || path[i] == '\\') {
            if (i > s) {
                rkey* c = child(k, path + s, i - s);
                if (!c) {
                    if (!create) return 2;
                    c = key_new(k, path + s, i - s);
                    if (created) *created = 1;
                }
                k = c;
            }
            s = i + 1;
        }
    }
    *out = k;
    return 0;
}

static long reg_open(uint64_t h, const uint16_t* sub, uint64_t* out, int create, uint32_t* disp) {
    if (!out) return 87;
    pthread_mutex_lock(&rm);
    rkey* k = NULL;
    int created = 0;
    long e = walk(hk_get(h), sub, create, &k, &created);
    if (!e) { *out = hk_new(k); if (!*out) e = 1450; }
    if (!e && created) reg_save();
    pthread_mutex_unlock(&rm);
    if (disp && !e) *disp = created ? 1 : 2;
    return e;
}

static uint16_t* aw(const char* s, uint16_t* buf, int cap) {
    if (!s) return NULL;
    int n = k32_a2w(s, -1, buf, cap);
    if (n <= 0) buf[0] = 0;
    return buf;
}

static void h_RegOpenKeyExA(y0_ctx* c) { uint16_t w[512]; RET(c, reg_open(c->rcx, aw((const char*)c->rdx, w, 512), (uint64_t*)ARG(c, 4), 0, NULL)); }
static void h_RegCloseKey(y0_ctx* c) {
    uint64_t h = c->rcx;
    uint32_t lo = (uint32_t)h;
    if (lo >= 0x80000000u && lo <= 0x80000006u) { RET(c, 0); return; }
    pthread_mutex_lock(&rm);
    long e = h >= HK_BASE && h < HK_BASE + 4096 && hkeys[h - HK_BASE] ? 0 : 6;
    if (!e) hkeys[h - HK_BASE] = NULL;
    pthread_mutex_unlock(&rm);
    RET(c, e);
}

static long get_key(uint64_t h, rkey** k) {
    *k = hk_get(h);
    if (!*k) return 6;
    if ((*k)->dead) return 1018;
    return 0;
}

static uint8_t* ansi_data(const rval* v, uint32_t* n) {
    uint8_t* out = malloc((size_t)v->size * 2 + 2);
    int k = v->size >= 2 ? k32_w2a((const uint16_t*)v->data, (int)(v->size / 2), (char*)out, (int)v->size * 2 + 2) : 0;
    *n = (uint32_t)(k > 0 ? k : 0);
    return out;
}
static long copy_out(const uint8_t* src, uint32_t n, uint8_t* data, uint32_t* size) {
    if (data && !size) return 998;
    if (!size) return 0;
    if (data && *size < n) { *size = n; return 234; }
    if (data) memcpy(data, src, n);
    *size = n;
    return 0;
}
static long query_value(uint64_t h, const uint16_t* name, uint32_t* type, uint8_t* data, uint32_t* size, int ansi) {
    pthread_mutex_lock(&rm);
    rkey* k;
    long e = get_key(h, &k);
    rval* v = e ? NULL : val_find(k, name);
    if (!e && !v) e = 2;
    if (e) { pthread_mutex_unlock(&rm); return e; }
    if (type) *type = v->type;
    if (ansi && is_str(v->type)) {
        uint32_t n;
        uint8_t* a = ansi_data(v, &n);
        e = copy_out(a, n, data, size);
        free(a);
    } else e = copy_out(v->data, v->size, data, size);
    pthread_mutex_unlock(&rm);
    return e;
}
static void h_RegQueryValueExA(y0_ctx* c) { uint16_t w[512]; RET(c, query_value(c->rcx, aw((const char*)c->rdx, w, 512), (uint32_t*)c->r9, (uint8_t*)ARG(c, 4), (uint32_t*)ARG(c, 5), 1)); }

static long put_name(const uint16_t* name, void* out, uint32_t* cch, int ansi, int count_null) {
    if (!out || !cch) return 87;
    if (ansi) {
        char tmp[1024];
        int n = k32_w2a(name, (int)k32_wlen(name) + 1, tmp, sizeof tmp);
        if (n <= 0) { tmp[0] = 0; n = 1; }
        if ((uint32_t)n > *cch) { if (count_null) *cch = (uint32_t)n; return 234; }
        memcpy(out, tmp, (size_t)n);
        *cch = (uint32_t)n - 1;
    } else {
        uint32_t n = (uint32_t)k32_wlen(name) + 1;
        if (n > *cch) { if (count_null) *cch = n; return 234; }
        memcpy(out, name, n * 2);
        *cch = n - 1;
    }
    return 0;
}
static long enum_key(uint64_t h, uint32_t i, void* name, uint32_t* cch, uint64_t* ft, int ansi) {
    pthread_mutex_lock(&rm);
    rkey* k;
    long e = get_key(h, &k);
    if (!e && i >= (uint32_t)k->nsub) e = 259;
    if (!e) {
        e = put_name(k->sub[i]->name, name, cch, ansi, 0);
        if (!e && ft) *ft = k->sub[i]->mtime;
    }
    pthread_mutex_unlock(&rm);
    return e;
}
static void h_RegEnumKeyExA(y0_ctx* c) { RET(c, enum_key(c->rcx, (uint32_t)c->rdx, (void*)c->r8, (uint32_t*)c->r9, (uint64_t*)ARG(c, 7), 1)); }

static void query_info(y0_ctx* c, int ansi) {
    pthread_mutex_lock(&rm);
    rkey* k;
    long e = get_key(c->rcx, &k);
    if (e) { pthread_mutex_unlock(&rm); RET(c, e); return; }
    if (c->rdx && c->r8) { if (ansi) *(char*)c->rdx = 0; else *(uint16_t*)c->rdx = 0; *(uint32_t*)c->r8 = 0; }
    uint32_t maxsub = 0, maxval = 0, maxdata = 0;
    for (int i = 0; i < k->nsub; i++) { uint32_t l = (uint32_t)k32_wlen(k->sub[i]->name); if (l > maxsub) maxsub = l; }
    for (int i = 0; i < k->nval; i++) {
        uint32_t l = (uint32_t)k32_wlen(k->vals[i].name);
        if (l > maxval) maxval = l;
        if (k->vals[i].size > maxdata) maxdata = k->vals[i].size;
    }
    uint32_t* p;
    if ((p = (uint32_t*)ARG(c, 4))) *p = (uint32_t)k->nsub;
    if ((p = (uint32_t*)ARG(c, 5))) *p = maxsub;
    if ((p = (uint32_t*)ARG(c, 6))) *p = 0;
    if ((p = (uint32_t*)ARG(c, 7))) *p = (uint32_t)k->nval;
    if ((p = (uint32_t*)ARG(c, 8))) *p = maxval;
    if ((p = (uint32_t*)ARG(c, 9))) *p = maxdata;
    if ((p = (uint32_t*)ARG(c, 10))) *p = 0x14;
    uint64_t* ft = (uint64_t*)ARG(c, 11);
    if (ft) *ft = k->mtime;
    pthread_mutex_unlock(&rm);
    RET(c, 0);
}
static void h_RegQueryInfoKeyA(y0_ctx* c) { query_info(c, 1); }

// What the program offers the game. HN_EXPORT is in host.h.
HN_EXPORT(RegOpenKeyExA)
HN_EXPORT(RegCloseKey)
HN_EXPORT(RegQueryValueExA)
HN_EXPORT(RegEnumKeyExA)
HN_EXPORT(RegQueryInfoKeyA)
