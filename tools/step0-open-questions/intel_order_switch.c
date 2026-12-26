#include <os/arch/arm64.h>
#include <mach/mach.h>
#include <mach/mach_traps.h>
#include <stdio.h>
int main(void){printf("os_cross_arch_is_supported(X86_64)=%d\n",os_cross_arch_is_supported(OS_CROSS_ARCH_X86_64));
kern_return_t k=thread_set_x86_64_compat(1);printf("thread_set_x86_64_compat(1)=%d (%s)\n",k,mach_error_string(k));return 0;}
