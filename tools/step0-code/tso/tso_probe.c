// Asks macOS for the chip's Intel memory order on this thread and reports what it says.
#include <mach/mach.h>
#include <mach/mach_error.h>
#include <mach/mach_traps.h>
#include <stdio.h>
int main(void) {
    kern_return_t on = thread_set_x86_64_compat(1);
    printf("enable:  %d (%s)\n", on, mach_error_string(on));
    kern_return_t off = thread_set_x86_64_compat(0);
    printf("disable: %d (%s)\n", off, mach_error_string(off));
    return on == KERN_SUCCESS ? 0 : 1;
}
