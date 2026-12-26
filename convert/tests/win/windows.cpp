// __try, setjmp, and the errors of Microsoft's C++ library. The expected answers are in windows.expected. They follow Microsoft's
// documentation: "try-except statement", "try-finally statement", "RaiseException function", "AbnormalTermination",
// "longjmp", "Exception handling differences" (/EHsc: catch (...) and destructors are for C++ exceptions only).
typedef unsigned long long u64;
struct Record { unsigned code, flags; Record *next; void *address; unsigned count; u64 values[15]; };
struct Pointers { Record *record; void *context; };
extern "C" {
__declspec(dllimport) void report(const char *what, long long a, long long b);
__declspec(dllimport) int call_back(int (*function)(int), int n);
__declspec(dllimport) void RaiseException(unsigned code, unsigned flags, unsigned count, const u64 *values);
__declspec(dllimport) void *AddVectoredExceptionHandler(unsigned first, long (*handler)(Pointers *));
__declspec(dllimport) unsigned RemoveVectoredExceptionHandler(void *handle);
__declspec(dllimport) void RtlCaptureContext(void *context);
__declspec(dllimport) void *RtlLookupFunctionEntry(u64 place, u64 *base, void *history);
__declspec(dllimport) void *RtlVirtualUnwind(unsigned kind, u64 base, u64 place, void *entry, void *context, void **data, u64 *frame, void *saved);
__declspec(dllimport) int __intrinsic_setjmp(void *buffer, void *frame) __attribute__((returns_twice));
__declspec(dllimport) __declspec(noreturn) void longjmp(void *buffer, int value);
unsigned long _exception_code(void);
void *_exception_info(void);
int _abnormal_termination(void);
}
extern "C" const void *const type_info_table[2] __asm__("??_7type_info@@6B@") = {0, 0};  // only its address is used
void operator delete(void *, unsigned long long) noexcept {}
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __attribute__((noinline))
namespace std {
class exception { public: virtual ~exception(); virtual const char *what() const; const char *words; bool own; };
class logic_error : public exception { public: ~logic_error(); };
class bad_function_call : public exception { public: ~bad_function_call(); };
__declspec(dllimport) void __cdecl _Xlength_error(const char *);
__declspec(dllimport) void __cdecl _Xout_of_range(const char *);
__declspec(dllimport) void __cdecl _Xbad_function_call();
__declspec(dllimport) void __cdecl _Xbad_alloc();
__declspec(dllimport) bool __cdecl uncaught_exception();
}
std::exception::~exception() {}
const char *std::exception::what() const { return "the wrong one"; }
std::logic_error::~logic_error() {}
std::bad_function_call::~bad_function_call() {}

static int steps;
static void step(int n) { steps = steps * 10 + n; }
struct Probe { int id; explicit Probe(int i) : id(i) {} ~Probe() { step(id); } };
NOINLINE static void raise(unsigned code, u64 a) { const u64 values[2] = {a, a + 1}; RaiseException(code, 0, 2, values); }

NOINLINE static long look(void *p, unsigned wanted) {
    const Record *r = ((Pointers *)p)->record;
    if (r->code != wanted) return 0;
    report("filter", r->count, (long long)(r->values[0] * 100 + r->values[1]));
    return 1;
}
NOINLINE static int simple(unsigned code) {
    __try { raise(code, 7); } __except (look(_exception_info(), 0xE0000001)) { return (int)(_exception_code() & 0xFFFF); }
    return -1;
}
NOINLINE static void finals(bool raises) {
    __try {
        __try { if (raises) raise(0xE0000002, 1); step(1); } __finally { step(_abnormal_termination() ? 3 : 2); }
    } __finally { step(_abnormal_termination() ? 5 : 4); }
}
NOINLINE static int nested() {
    __try {
        __try { finals(true); } __except (0) { return -1; }
    } __except (_exception_code() == 0xE0000002) { step(6); return steps; }
    return -2;
}
NOINLINE static int goes_on() {
    __try { raise(0xE0000003, 1); step(8); } __except (-1) { return -1; }
    return steps;
}
NOINLINE static int cxx_only() {  // /EHsc: neither the destructor nor catch (...) sees it
    try { Probe p(1); raise(0xE0000004, 1); } catch (...) { return -1; }
    return -2;
}
NOINLINE static int around_cxx() {
    __try { return cxx_only(); } __except (1) { return (int)(_exception_code() & 0xFF); }
}
NOINLINE static int throws(int n) { Probe p(n); throw n; }
NOINLINE static int takes_cxx() {
    __try { return throws(3); } __except (_exception_code() == 0xE06D7363) { return steps; }
}
static long vectored(Pointers *p) { step(9); return p->record->code == 0xE0000005 ? -1 : 0; }

NOINLINE static int asks_while_cleaning() {
    static int during;
    struct Asks { ~Asks() { during = std::uncaught_exception(); } };
    during = 0;
    try { Asks a; throw 1; } catch (int) { return during * 10 + std::uncaught_exception(); }
}

alignas(16) static unsigned char buffer[256];
NOINLINE static void jump_from(int n, int value) { Probe p(n); if (n > 1) jump_from(n - 1, value); longjmp(buffer, value); }
NOINLINE static int jumps(int value, bool cleans, int a, int b) {
    volatile int before = 5;
    int kept = a * b;
    int got = __intrinsic_setjmp(buffer, cleans ? buffer : nullptr);
    if (got == 0) { before = 6; jump_from(3, value); }
    return got * 1000 + before * 100 + kept;
}
NOINLINE static int jumps_often() {
    volatile int rounds = 0, sum = 0;
    int got = __intrinsic_setjmp(buffer, buffer);
    sum = sum + got;
    rounds = rounds + 1;
    if (rounds < 50) longjmp(buffer, rounds);
    return sum;
}
NOINLINE static void jump_over_finally() { __try { jump_from(1, 4); } __finally { step(7); } }
NOINLINE static int jumps_over_finally() {
    if (int got = __intrinsic_setjmp(buffer, buffer)) return got;
    jump_over_finally();
    return -1;
}
NOINLINE static void jump_out_of_catch() { try { throw 1; } catch (int) { Probe p(6); longjmp(buffer, 8); } }
NOINLINE static int jumps_out_of_catch() {
    if (int got = __intrinsic_setjmp(buffer, buffer)) return got;
    jump_out_of_catch();
    return -1;
}
NOINLINE static int walks() {  // as a crash report does: how many functions of this DLL are open?
    alignas(16) u64 context[0x4D0 / 8];
    u64 &place = context[0xF8 / 8], base, frame;
    void *data;
    int n = 0;
    for (RtlCaptureContext(context); void *entry = RtlLookupFunctionEntry(place, &base, nullptr); n++)
        RtlVirtualUnwind(0, base, place, entry, context, &data, &frame, nullptr);
    return base == 0 ? n : -1;
}
NOINLINE static int walk_from(int n) { volatile int more = 0; return (n ? walk_from(n - 1) : walks()) + more; }
static int jump_back(int value) { longjmp(buffer, value); }
NOINLINE static int jumps_over_the_host() {
    if (int got = __intrinsic_setjmp(buffer, buffer)) return got;
    return call_back(jump_back, 12);
}

// The order in which arguments are worked out is not promised, so this one is told what to read afterwards.
static void tell(const char *what, long long a) { report(what, a, steps); steps = 0; }
EXPORT void windows() {
    report("except", simple(0xE0000001), 0);
    steps = 0; finals(false); report("finally, normal", steps, 0);
    steps = 0; report("finally, raised", nested(), 0);
    steps = 0; report("goes on", goes_on(), 0); steps = 0;
    tell("around C++", around_cxx());
    steps = 0; report("takes C++", takes_cxx(), 0); steps = 0;
    void *handle = AddVectoredExceptionHandler(1, vectored);
    raise(0xE0000005, 1);
    tell("vectored", simple(0xE0000001));
    steps = (int)RemoveVectoredExceptionHandler(handle);
    const int twice = (int)RemoveVectoredExceptionHandler(handle);
    report("taken off", steps, twice);
    steps = 0;
    tell("setjmp", jumps(2, true, 6, 7));
    tell("setjmp, no clean-up", jumps(0, false, 6, 7));
    report("setjmp, often", jumps_often(), 0);
    tell("setjmp, finally", jumps_over_finally());
    tell("setjmp, catch", jumps_out_of_catch());
    report("setjmp, the host", jumps_over_the_host(), 0);
    report("walk", walk_from(4), 0);
    report("uncaught", asks_while_cleaning(), 0);
    try { std::_Xlength_error("too long"); } catch (std::logic_error &e) { report("length_error", e.what()[0], e.what()[4]); }
    try { std::_Xout_of_range("range"); } catch (std::exception &e) { report("out_of_range", e.what()[0], e.what()[1]); }
    try { std::_Xbad_function_call(); } catch (std::logic_error &) { report("wrong", 0, 0); } catch (std::exception e) { report("bad_function_call", e.words[0], e.words[4]); }
    try { std::_Xbad_alloc(); } catch (...) { report("bad_alloc", 1, 0); }
}
NOINLINE static int fills_and_ends() { return __intrinsic_setjmp(buffer, buffer); }
EXPORT int old_jump(int) { fills_and_ends(); longjmp(buffer, 1); }
EXPORT int raises(int) { raise(0xE0000009, 1); return 0; }
