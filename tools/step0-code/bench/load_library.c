// Runs the benchmark library inside Halo Couch's loader, the way Wine's sound system loads its Mac half.
#include <stdint.h>
#include <stdio.h>
#include <windows.h>
#include <winternl.h>
enum { LOAD_BY_NAME = 1002 };  // MemoryWineLoadUnixLibByName in the runtime's winternl.h
typedef NTSTATUS WINAPI query_fn(HANDLE, const void *, int, void *, SIZE_T, SIZE_T *);
typedef NTSTATUS WINAPI call_fn(uint64_t, unsigned, void *);
int main(void) {
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    query_fn *query = (query_fn *)(void *)GetProcAddress(nt, "NtQueryVirtualMemory");
    call_fn **call = (call_fn **)(void *)GetProcAddress(nt, "__wine_unix_call_dispatcher");
    WCHAR text[] = L"step0.so";
    UNICODE_STRING name = {sizeof text - 2, sizeof text, text};
    uint64_t got[2] = {0, 0};
    if (!query || !call) { puts("bench: this is not Wine"); return 3; }
    NTSTATUS s = query(GetCurrentProcess(), &name, LOAD_BY_NAME, got, sizeof got, NULL);
    if (s) { printf("bench: library not loaded, %lx\n", (unsigned long)s); return 3; }
    return (int)(*call)(got[1], 0, NULL);
}
