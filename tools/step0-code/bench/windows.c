// The same cases on the original Intel instructions, for Halo Couch's translator. Built as an x86-64 Windows program.
#include "cases.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

typedef struct { uint64_t sp, arg[4], buffer, calls, fn, save; float xmm[16][4]; uint64_t x0[2]; } call_block;
void run_calls(call_block *b);  // calls b->fn b->calls times with fresh registers and stack arguments
uint64_t multiply_chain(void);
__asm__(".intel_syntax noprefix\n.text\n.globl run_calls\nrun_calls:\n"
        "push rbx\npush rsi\npush rdi\npush rbp\npush r12\npush r13\npush r14\npush r15\nsub rsp, 168\n"
        "movups [rsp], xmm6\nmovups [rsp+16], xmm7\nmovups [rsp+32], xmm8\nmovups [rsp+48], xmm9\nmovups [rsp+64], xmm10\n"
        "movups [rsp+80], xmm11\nmovups [rsp+96], xmm12\nmovups [rsp+112], xmm13\nmovups [rsp+128], xmm14\nmovups [rsp+144], xmm15\n"
        "mov rsi, rcx\nmov [rsi+64], rsp\nmov rbx, [rsi+48]\nmov rdi, [rsi+56]\nmov r12, [rsi+40]\n"
        "xor ebp, ebp\nxor r13d, r13d\nxor r14d, r14d\nxor r15d, r15d\n"
        "movups xmm6, [rsi+72+96]\nmovups xmm7, [rsi+72+112]\nmovups xmm8, [rsi+72+128]\nmovups xmm9, [rsi+72+144]\nmovups xmm10, [rsi+72+160]\n"
        "movups xmm11, [rsi+72+176]\nmovups xmm12, [rsi+72+192]\nmovups xmm13, [rsi+72+208]\nmovups xmm14, [rsi+72+224]\nmovups xmm15, [rsi+72+240]\n"
        "mov rsp, [rsi]\nadd rsp, 8\n"
        "1:\nxor eax, eax\nmov [rsp], rax\nmov [rsp+8], rax\nmov [rsp+16], rax\nmov [rsp+24], rax\n"
        "lea r10, [r12+0x80000]\nmov [rsp+32], r10\nmov qword ptr [rsp+40], 48\nlea r10, [r12+0xa0000]\nmov [rsp+48], r10\nmov qword ptr [rsp+56], 48\n"
        "mov rcx, [rsi+8]\nmov rdx, [rsi+16]\nmov r8, [rsi+24]\nmov r9, [rsi+32]\nxor r10d, r10d\nxor r11d, r11d\n"
        "movups xmm0, [rsi+72]\nmovups xmm1, [rsi+72+16]\nmovups xmm2, [rsi+72+32]\nmovups xmm3, [rsi+72+48]\nmovups xmm4, [rsi+72+64]\nmovups xmm5, [rsi+72+80]\n"
        "call rdi\ndec rbx\njnz 1b\n"
        "movups [rsi+72+256], xmm0\nmov rsp, [rsi+64]\n"
        "movups xmm6, [rsp]\nmovups xmm7, [rsp+16]\nmovups xmm8, [rsp+32]\nmovups xmm9, [rsp+48]\nmovups xmm10, [rsp+64]\n"
        "movups xmm11, [rsp+80]\nmovups xmm12, [rsp+96]\nmovups xmm13, [rsp+112]\nmovups xmm14, [rsp+128]\nmovups xmm15, [rsp+144]\n"
        "add rsp, 168\npop r15\npop r14\npop r13\npop r12\npop rbp\npop rdi\npop rsi\npop rbx\nret\n"
        ".globl multiply_chain\nmultiply_chain:\nmov rax, 3\nmov ecx, 1000000\n2:\nimul rax, rax\ndec ecx\njnz 2b\nret\n.att_syntax\n");

static double per_ns;
static uint64_t now(void) { LARGE_INTEGER t; QueryPerformanceCounter(&t); return (uint64_t)((double)t.QuadPart * per_ns); }
static void need(int ok, const char *what) { if (!ok) { fprintf(stderr, "bench: %s (%lu)\n", what, GetLastError()); ExitProcess(3); } }

int main(int argc, char **argv) {
    need(argc == 5, "usage: bench CASES OUT SAMPLES LABEL");
    LARGE_INTEGER f;
    QueryPerformanceFrequency(&f);
    per_ns = 1e9 / (double)f.QuadPart;
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
    FILE *in = fopen(argv[1], "rb"), *out = fopen(argv[2], "w");
    need(in && out, "cannot open files");
    int samples = atoi(argv[3]);
    bench_head h;
    need(fread(&h, sizeof h, 1, in) == 1, "short file");
    bench_case *cases = calloc(h.cases, sizeof *cases);
    uint8_t *fills = malloc(FILLS * h.buffer_size);
    need(fread(cases, sizeof *cases, h.cases, in) == h.cases && fread(fills, h.buffer_size, FILLS, in) == FILLS, "short file");
    need(VirtualAlloc((void *)h.image, h.image_size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) == (void *)h.image, "image memory");
    need(VirtualAlloc((void *)h.buffer, h.buffer_size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) == (void *)h.buffer, "buffer memory");
    need(VirtualAlloc((void *)h.stack, h.stack_size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) == (void *)h.stack, "stack memory");
    need(fread((void *)h.image, 1, h.image_size, in) == h.image_size, "short file");
    DWORD old;
    need(VirtualProtect((void *)(h.image + h.text), h.text_size, PAGE_EXECUTE_READ, &old), "code pages");
    FlushInstructionCache(GetCurrentProcess(), (void *)h.image, h.image_size);
    fprintf(out, "case,build,sample,ns,calls\n");
    uint64_t *ns = calloc((size_t)samples, 8);
    for (int i = 0; i < 30; i++) multiply_chain();
    for (uint64_t n = 0; n < h.cases; n++) {
        const bench_case *k = &cases[n];
        for (int s = -20; s < samples; s++) {
            static _Alignas(16) call_block b;
            memset(&b, 0, sizeof b);
            b.sp = h.sp; memcpy(b.arg, k->arg, sizeof b.arg); b.buffer = h.buffer; b.calls = k->calls; b.fn = h.image + k->rva;
            for (int i = 0; i < 16; i++) b.xmm[i][0] = k->start + (float)i / 8;
            memcpy((void *)h.buffer, fills + k->fill * h.buffer_size, h.buffer_size);
            uint64_t t = now();
            run_calls(&b);
            t = now() - t;
            if (s >= 0) ns[s] = t;
            if (s == -20 || s == samples - 1) {
                uint64_t got = digest((void *)h.buffer, h.buffer_size);
                if (got != k->want_memory || b.x0[0] != k->want_x0 || b.x0[1] != k->want_x0_high)
                    fprintf(out, "#WRONG,%s,%s,case %llu,memory %llx want %llx,xmm0 %llx:%llx want %llx:%llx\n", k->name, argv[4], n, got, k->want_memory,
                            b.x0[1], b.x0[0], k->want_x0_high, k->want_x0);
                else if (s >= 0) fprintf(out, "#same,%s,%s\n", k->name, argv[4]);
            }
        }
        for (int s = 0; s < samples; s++) fprintf(out, "%s,%s,%d,%llu,%llu\n", k->name, argv[4], s, ns[s], k->calls);
    }
    for (int s = 0; s < 50; s++) { uint64_t t = now(); multiply_chain(); fprintf(out, "clock_check,%s,%d,%llu,1000000\n", argv[4], s, now() - t); }
    fprintf(out, "#done\n");
    fclose(out);
    return 0;
}
