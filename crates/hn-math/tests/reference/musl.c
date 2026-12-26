// The answers of musl 1.2.3 itself, compiled from its own C, for the same NAME.in files as hn-math-check.
//   musl DIR OUT      writes OUT/NAME.out. The names of musl's functions are changed by musl-names.h.
#include <stdint.h>
#include <stdio.h>
#include <string.h>

float m_acosf(float), m_asinf(float), m_atan2f(float, float), m_atanf(float), m_ceilf(float), m_cosf(float), m_expf(float),
    m_floorf(float), m_fmodf(float, float), m_log10f(float), m_logf(float), m_powf(float, float), m_sinf(float), m_sqrtf(float),
    m_tanf(float);
double m_floor(double), m_fmod(double, double), m_ldexp(double, int), m_log(double), m_pow(double, double), m_sin(double),
    m_sqrt(double);

static float f(uint64_t v) { uint32_t u = (uint32_t)v; float x; memcpy(&x, &u, 4); return x; }
static double d(uint64_t v) { double x; memcpy(&x, &v, 8); return x; }
static uint64_t fb(float x) { uint32_t u; memcpy(&u, &x, 4); return u; }
static uint64_t db(double x) { uint64_t u; memcpy(&u, &x, 8); return u; }

#define F1(n) static uint64_t n(uint64_t a, uint64_t b) { (void)b; return fb(m_##n(f(a))); }
#define F2(n) static uint64_t n(uint64_t a, uint64_t b) { return fb(m_##n(f(a), f(b))); }
#define D1(n) static uint64_t n(uint64_t a, uint64_t b) { (void)b; return db(m_##n(d(a))); }
#define D2(n) static uint64_t n(uint64_t a, uint64_t b) { return db(m_##n(d(a), d(b))); }
F1(acosf) F1(asinf) F2(atan2f) F1(atanf) F1(ceilf) F1(cosf) F1(expf) F1(floorf) F2(fmodf) F1(log10f) F1(logf) F2(powf)
F1(sinf) F1(sqrtf) F1(tanf) D1(floor) D2(fmod) D1(log) D2(pow) D1(sin) D1(sqrt)
static uint64_t ldexp(uint64_t a, uint64_t b) { return db(m_ldexp(d(a), (int)b)); }

#define N(n) {#n, n}
static const struct { const char *name; uint64_t (*call)(uint64_t, uint64_t); } all[] = {
    N(acosf), N(asinf), N(atan2f), N(atanf), N(ceilf), N(cosf), N(expf), N(floor), N(floorf), N(fmod), N(fmodf), N(ldexp),
    N(log), N(log10f), N(logf), N(pow), N(powf), N(sin), N(sinf), N(sqrt), N(sqrtf), N(tanf)};

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    uint64_t fpcr;
    __asm__("mrs %0, fpcr" : "=r"(fpcr));
    __asm__("msr fpcr, %0" : : "r"(fpcr | 2)); // AH, as in the app
    for (size_t i = 0; i < sizeof all / sizeof *all; i++) {
        char path[1024];
        uint64_t args[2], y;
        snprintf(path, sizeof path, "%s/%s.in", argv[1], all[i].name);
        FILE *in = fopen(path, "rb");
        snprintf(path, sizeof path, "%s/%s.out", argv[2], all[i].name);
        FILE *out = in ? fopen(path, "wb") : NULL;
        if (!out) { perror(path); return 2; }
        while (fread(args, 16, 1, in) == 1) {
            y = all[i].call(args[0], args[1]);
            if (fwrite(&y, 8, 1, out) != 1) { perror(path); return 2; }
        }
        if (ferror(in) || fclose(out)) { perror(path); return 2; }
        fclose(in);
    }
    return 0;
}
