// Ours: the parts of host.h that need C, a thread variable and messages with any number of arguments.
#include "host.h"
#include <mach/mach.h>
#include <stdarg.h>
#include <sys/sysctl.h>

__thread y0_ctx* y0_tls_ctx;
// For Rust, which has no thread variables that C can share.
y0_ctx* hn_w32_caller(void) { return y0_tls_ctx; }
void hn_w32_set_caller(y0_ctx* c) { y0_tls_ctx = c; }

void y0_fatal(const char* fmt, ...) {
    char what[2048];
    va_list args;
    va_start(args, fmt);
    vsnprintf(what, sizeof what, fmt, args);
    va_end(args);
    hn_loud_stop(what);
}

void y0_log(const char* fmt, ...) {
    static int on = -1;
    if (on < 0) on = getenv("HN_WIN32_TRACE") != NULL;
    if (!on) return;
    char line[2048];
    va_list args;
    va_start(args, fmt);
    vsnprintf(line, sizeof line, fmt, args);
    va_end(args);
    fprintf(stderr, "[win32] %s\n", line);
}

// Bytes of memory in this Mac, and how many are free. From decanter's host/k32_mem.c (MIT, see LICENSE and README.md).
void hn_w32_memory_status(uint64_t* total, uint64_t* available) {
    size_t length = sizeof *total;
    if (sysctlbyname("hw.memsize", total, &length, NULL, 0)) y0_fatal("macOS does not say how much memory there is");
    vm_statistics64_data_t vs;
    mach_msg_type_number_t n = HOST_VM_INFO64_COUNT;
    if (host_statistics64(mach_host_self(), HOST_VM_INFO64, (host_info64_t)&vs, &n) != KERN_SUCCESS) y0_fatal("macOS does not say how much memory is free");
    *available = ((uint64_t)vs.free_count + vs.inactive_count + vs.purgeable_count) * (uint64_t)vm_kernel_page_size;
}
