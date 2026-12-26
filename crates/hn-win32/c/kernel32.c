// From decanter's host/kernel32.c (MIT, see LICENSE and README.md), cut down to what the game imports.
#include "k32.h"
#include <errno.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>

static char cmdline_a[2048];

static char** envv;
static int envn;
static pthread_mutex_t env_m = PTHREAD_MUTEX_INITIALIZER;

static int env_find(const char* name) {
    size_t l = strlen(name);
    for (int i = 0; i < envn; i++) if (!strncasecmp(envv[i], name, l) && envv[i][l] == '=') return i;
    return -1;
}
static void env_set(const char* name, const char* val) {
    pthread_mutex_lock(&env_m);
    int i = env_find(name);
    if (!val) {
        if (i >= 0) { free(envv[i]); envv[i] = envv[--envn]; }
        pthread_mutex_unlock(&env_m);
        return;
    }
    size_t n = strlen(name) + strlen(val) + 2;
    char* s = malloc(n);
    snprintf(s, n, "%s=%s", name, val);
    if (i >= 0) { free(envv[i]); envv[i] = s; }
    else { envv = realloc(envv, sizeof *envv * (size_t)(envn + 1)); envv[envn++] = s; }
    pthread_mutex_unlock(&env_m);
}
static int env_get(const char* name, char* out, size_t cap) {
    pthread_mutex_lock(&env_m);
    int i = env_find(name);
    if (i < 0) { pthread_mutex_unlock(&env_m); return -1; }
    snprintf(out, cap, "%s", strchr(envv[i], '=') + 1);
    pthread_mutex_unlock(&env_m);
    return (int)strlen(out);
}
static int env_cmp(const void* a, const void* b) { return strcasecmp(*(char* const*)a, *(char* const*)b); }
static void env_init(void) {
    char n[16];
    snprintf(n, sizeof n, "%ld", sysconf(_SC_NPROCESSORS_ONLN));
    const char* defs[][2] = {
        { "ALLUSERSPROFILE", "C:\\ProgramData" }, { "APPDATA", "C:\\Users\\Player\\AppData\\Roaming" },
        { "CommonProgramFiles", "C:\\Program Files\\Common Files" }, { "CommonProgramFiles(x86)", "C:\\Program Files (x86)\\Common Files" },
        { "COMPUTERNAME", "HALO-NATIVE" }, { "ComSpec", "C:\\Windows\\system32\\cmd.exe" }, { "HOMEDRIVE", "C:" },
        { "HOMEPATH", "\\Users\\Player" }, { "LOCALAPPDATA", "C:\\Users\\Player\\AppData\\Local" }, { "NUMBER_OF_PROCESSORS", n },
        { "OS", "Windows_NT" }, { "Path", "C:\\Windows\\system32;C:\\Windows;C:\\Windows\\System32\\Wbem" },
        { "PATHEXT", ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC" }, { "PROCESSOR_ARCHITECTURE", "AMD64" },
        { "PROCESSOR_IDENTIFIER", "Intel64 Family 6 Model 60 Stepping 3, GenuineIntel" }, { "PROCESSOR_LEVEL", "6" },
        { "PROCESSOR_REVISION", "3c03" }, { "ProgramData", "C:\\ProgramData" }, { "ProgramFiles", "C:\\Program Files" },
        { "ProgramFiles(x86)", "C:\\Program Files (x86)" }, { "ProgramW6432", "C:\\Program Files" }, { "PUBLIC", "C:\\Users\\Public" },
        { "SystemDrive", "C:" }, { "SystemRoot", "C:\\Windows" }, { "TEMP", "C:\\Users\\Player\\AppData\\Local\\Temp" },
        { "TMP", "C:\\Users\\Player\\AppData\\Local\\Temp" }, { "USERDOMAIN", "HALO-NATIVE" }, { "USERNAME", "Player" },
        { "USERPROFILE", "C:\\Users\\Player" }, { "windir", "C:\\Windows" },
    };
    for (size_t i = 0; i < sizeof defs / sizeof *defs; i++) env_set(defs[i][0], defs[i][1]);
    qsort(envv, (size_t)envn, sizeof *envv, env_cmp);
}

static uint32_t ret_str_a(const char* s, char* out, uint32_t cap) {
    size_t n = strlen(s);
    if (!out || n + 1 > cap) return (uint32_t)n + 1;
    memcpy(out, s, n + 1);
    return (uint32_t)n;
}

static void h_GetEnvironmentVariableA(y0_ctx* c) {
    if (!c->rcx || (!c->rdx && (uint32_t)c->r8)) { SETERR(87); RET(c, 0); return; }
    char v[4096];
    if (env_get((const char*)c->rcx, v, sizeof v) < 0) { SETERR(203); RET(c, 0); return; }
    RET(c, ret_str_a(v, (char*)c->rdx, (uint32_t)c->r8));
}
void k32_expand_env(const char* in, char* out, size_t cap);
int k32_getenv(const char* name, char* out, size_t cap) { return env_get(name, out, cap); }
void k32_setenv(const char* name, const char* val) { env_set(name, val); }
char* k32_env_strings(void) {
    pthread_mutex_lock(&env_m);
    size_t total = 1;
    for (int i = 0; i < envn; i++) total += strlen(envv[i]) + 1;
    char* b = malloc(total);
    if (!b) { pthread_mutex_unlock(&env_m); SETERR(8); return NULL; }
    size_t o = 0;
    for (int i = 0; i < envn; i++) { size_t l = strlen(envv[i]) + 1; memcpy(b + o, envv[i], l); o += l; }
    b[o] = 0;
    pthread_mutex_unlock(&env_m);
    return b;
}
const char* k32_cmdline(void) { return cmdline_a; }
void k32_expand_env(const char* in, char* out, size_t cap) {
    size_t o = 0;
    for (const char* p = in; *p && o + 1 < cap;) {
        if (*p == '%') {
            const char* e = strchr(p + 1, '%');
            if (e && e > p + 1) {
                char name[256], v[4096];
                snprintf(name, sizeof name, "%.*s", (int)(e - p - 1), p + 1);
                if (env_get(name, v, sizeof v) >= 0) {
                    size_t l = strlen(v);
                    if (o + l >= cap) l = cap - o - 1;
                    memcpy(out + o, v, l);
                    o += l;
                    p = e + 1;
                    continue;
                }
                size_t l = (size_t)(e - p);
                if (o + l >= cap) l = cap - o - 1;
                memcpy(out + o, p, l);
                o += l;
                p = e;
                continue;
            }
        }
        out[o++] = *p++;
    }
    out[o] = 0;
}
static void* env_block(int wide) {
    pthread_mutex_lock(&env_m);
    size_t total = 2;
    for (int i = 0; i < envn; i++) total += strlen(envv[i]) + 1;
    uint8_t* b = k32_alloc(0x100000, total * (wide ? 2 : 1) + 4, 1);
    if (!b) { pthread_mutex_unlock(&env_m); SETERR(8); return NULL; }
    size_t o = 0;
    for (int i = 0; i < envn; i++) {
        if (wide) o += k32_u2w(envv[i], (uint16_t*)b + o, total - o) + 1;
        else { size_t l = strlen(envv[i]) + 1; memcpy(b + o, envv[i], l); o += l; }
    }
    pthread_mutex_unlock(&env_m);
    return b;
}
static void h_GetEnvironmentStrings(y0_ctx* c) { RET(c, env_block(0)); }
static void h_GetEnvironmentStringsW(y0_ctx* c) { RET(c, env_block(1)); }
static void h_FreeEnvironmentStringsA(y0_ctx* c) { k32_free((void*)c->rcx); RET(c, 1); }
static void h_FreeEnvironmentStringsW(y0_ctx* c) { k32_free((void*)c->rcx); RET(c, 1); }

static void h_GetCommandLineA(y0_ctx* c) { RET(c, cmdline_a); }
static void h_GetStartupInfoW(y0_ctx* c) {
    if (!c->rcx) return;
    memset((void*)c->rcx, 0, 104);
    *(uint32_t*)c->rcx = 104;
    *(uint64_t*)(c->rcx + 80) = (uint64_t)-10;
    *(uint64_t*)(c->rcx + 88) = (uint64_t)-11;
    *(uint64_t*)(c->rcx + 96) = (uint64_t)-12;
}
static void h_GetStartupInfoA(y0_ctx* c) { h_GetStartupInfoW(c); }

static void h_GetSystemInfo(y0_ctx* c) {
    if (!c->rcx) return;
    uint8_t* si = (uint8_t*)c->rcx;
    memset(si, 0, 48);
    uint32_t ncpu = (uint32_t)sysconf(_SC_NPROCESSORS_ONLN);
    *(uint16_t*)si = 9;
    *(uint32_t*)(si + 4) = 4096;
    *(uint64_t*)(si + 8) = 0x10000;
    *(uint64_t*)(si + 16) = 0x7ffffffeffffull;
    *(uint64_t*)(si + 24) = ncpu >= 64 ? UINT64_MAX : (1ull << ncpu) - 1;
    *(uint32_t*)(si + 32) = ncpu;
    *(uint32_t*)(si + 36) = 8664;
    *(uint32_t*)(si + 40) = 65536;
    *(uint16_t*)(si + 44) = 6;
    *(uint16_t*)(si + 46) = 0x3c03;
}
static void h_IsProcessorFeaturePresent(y0_ctx* c) {
    uint32_t f = (uint32_t)c->rcx;
    static const uint8_t yes[] = { 2, 3, 6, 7, 8, 9, 10, 12, 13, 17, 18, 20, 23, 28, 36, 37, 38, 39, 40 };
    int r = 0;
    for (size_t i = 0; i < sizeof yes; i++) if (yes[i] == f) r = 1;
    RET(c, r);
}

static void h_GetSystemDirectoryA(y0_ctx* c) { RET(c, ret_str_a("C:\\Windows\\system32", (char*)c->rcx, (uint32_t)c->rdx)); }
static void h_GetWindowsDirectoryA(y0_ctx* c) { RET(c, ret_str_a("C:\\Windows", (char*)c->rcx, (uint32_t)c->rdx)); }

static uint32_t error_mode;
static void h_SetErrorMode(y0_ctx* c) { uint32_t o = error_mode; error_mode = (uint32_t)c->rcx; RET(c, o); }
static void h_IsDebuggerPresent(y0_ctx* c) { RET(c, 0); }
static void h_OutputDebugStringA(y0_ctx* c) { if (!c->rcx) return; y0_log("ODS: %s", (const char*)c->rcx); }

static void h_SetPriorityClass(y0_ctx* c) {
    if (c->rcx != (uint64_t)-1) { SETERR(6); RET(c, 0); return; }
    uint32_t pc = (uint32_t)c->rdx;
    switch (pc) {
    case 0x40: case 0x4000: case 0x20: case 0x8000: case 0x80: case 0x100: break;
    case 0x100000: case 0x200000: break; // background mode, on and off: remembered nowhere, as nothing asks for it
    default: SETERR(87); RET(c, 0); return;
    }
    // Never reaches macOS: every thread that takes turns has one priority (plan 1.2).
    RET(c, 1);
}
static void h_TerminateProcess(y0_ctx* c) {
    if (c->rcx != (uint64_t)-1) { SETERR(6); RET(c, 0); return; }
    fflush(NULL);
    _exit((int)c->rdx);
}
static void h_ExitProcess(y0_ctx* c) { fflush(NULL); _exit((int)c->rcx); }
static void h_SetHandleCount(y0_ctx* c) { RET(c, (uint32_t)c->rcx); }
static void h_EncodePointer(y0_ctx* c) { RET(c, c->rcx); }
static void h_DecodePointer(y0_ctx* c) { RET(c, c->rcx); }

static uint64_t unhandled_filter;
static void h_SetUnhandledExceptionFilter(y0_ctx* c) { uint64_t o = unhandled_filter; unhandled_filter = c->rcx; RET(c, o); }
static void h_UnhandledExceptionFilter(y0_ctx* c) {
    if (unhandled_filter) { uint64_t a[1] = { c->rcx }; RET(c, (uint32_t)y0_guest_call(c, unhandled_filter, 1, a)); return; }
    RET(c, 0);
}
void k32_init(const char* command_line) {
    snprintf(cmdline_a, sizeof cmdline_a, "%s", command_line);
    env_init();
}

// What the program offers the game. HN_EXPORT is in host.h.
HN_EXPORT(GetEnvironmentVariableA)
HN_EXPORT(GetEnvironmentStrings)
HN_EXPORT(GetEnvironmentStringsW)
HN_EXPORT(FreeEnvironmentStringsA)
HN_EXPORT(FreeEnvironmentStringsW)
HN_EXPORT(GetCommandLineA)
HN_EXPORT(GetStartupInfoW)
HN_EXPORT(GetStartupInfoA)
HN_EXPORT(GetSystemInfo)
HN_EXPORT(IsProcessorFeaturePresent)
HN_EXPORT(GetSystemDirectoryA)
HN_EXPORT(GetWindowsDirectoryA)
HN_EXPORT(SetErrorMode)
HN_EXPORT(IsDebuggerPresent)
HN_EXPORT(OutputDebugStringA)
HN_EXPORT(SetPriorityClass)
HN_EXPORT(TerminateProcess)
HN_EXPORT(ExitProcess)
HN_EXPORT(EncodePointer)
HN_EXPORT(DecodePointer)
HN_EXPORT(SetUnhandledExceptionFilter)
HN_EXPORT(UnhandledExceptionFilter)
HN_EXPORT(SetHandleCount)
