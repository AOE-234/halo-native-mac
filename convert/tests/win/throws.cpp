// C++ exceptions, piece by piece. The same file runs twice: converted from a Windows DLL, and compiled by Apple's clang, which
// gives the expected answers. It depends on nothing: `report` prints a line, `call_back` calls a function from the host.
#ifdef _WIN32
extern "C" {
__declspec(dllimport) void report(const char *what, long long a, long long b);
__declspec(dllimport) int call_back(int (*function)(int), int n);
#define EXPORT extern "C" __declspec(dllexport)
}
extern "C" const void *const type_info_table[2] __asm__("??_7type_info@@6B@") = {0, 0};  // only its address is used
extern "C" int _fltused = 0;
void operator delete(void *, unsigned long long) noexcept {}  // nothing here is on a heap
#else
extern "C" {
void report(const char *what, long long a, long long b);
int call_back(int (*function)(int), int n);
}
#define EXPORT extern "C"
#endif
#define NOINLINE __attribute__((noinline))

// volatile: clang for Windows keeps such a counter in a stack slot from one clean-up function to the next, although the
// destructor of a thrown object may run in between.
static volatile int live, ended, order;
struct Probe {
    int id;
    explicit Probe(int i) : id(i) { live = live + 1; }
    Probe(const Probe &o) : id(o.id) { live = live + 1; }
    ~Probe() { live = live - 1; ended = ended + 1; order = order * 10 + id; }
};
struct Error {
    int code;
    explicit Error(int c) : code(c) { live = live + 1; }
    Error(const Error &o) : code(o.code + 1000) { live = live + 1; }
    virtual ~Error() { live = live - 1; }
    virtual int kind() const { return 1; }
};
struct Special : Error {
    explicit Special(int c) : Error(c) {}
    int kind() const override { return 2; }
};
struct Left { int left = 11; virtual ~Left() {} };
struct Right { int right = 22; virtual ~Right() {} };
struct Both : Left, Right { int both = 33; };
struct Shared { int shared = 44; virtual ~Shared() {} };
struct One : virtual Shared { int one = 55; };
struct Two : virtual Shared { int two = 66; };
struct Diamond : One, Two { int diamond = 77; };
struct Other {};
struct Big { long long words[9]; };

NOINLINE static int deep(int n) {
    Probe p(n);
    if (!n) throw Error(77);
    return deep(n - 1) + 1;
}
NOINLINE static void again() {
    try { throw 5; } catch (...) { throw; }
}
NOINLINE static int while_constructing() {
    struct Half { Probe a{8}, b{9}; Half() { throw Other(); } };
    try { Half h; } catch (Other &) { return live; }
    return -1;
}
NOINLINE static int part_of_an_array() {
    static int made;
    struct Item { Probe p{1}; Item() { if (++made == 3) throw made; } };
    made = 0;
    try { Item items[5]; } catch (int n) { return n * 100 + live; }
    return -1;
}
struct Careful { ~Careful() { try { deep(2); } catch (Error &e) { order = order * 100 + e.code; } } };
NOINLINE static void with_careful() {
    Careful c;
    Probe p(4);
    throw 6;
}
NOINLINE static int kept(int a, int b, int c, int d) {  // what lives in registers around a catch
    long long sum = 0;
    double part = a * 0.5;
    for (int i = 0; i < 20; i++) {
        try {
            sum += a * i;
            if (i % 4 == b % 4) deep(i % 3);
            sum += c;
            part += 0.25;
        } catch (Error &) {
            sum -= d;
            continue;
        }
        sum ^= i;
    }
    return (int)(sum + (long long)(part * 8));
}
NOINLINE static int from_a_catch(int n) {
    int seen = 0;
    try {
        Probe outer(1);
        try {
            Probe inner(2);
            throw Error(n);
        } catch (Error &e) {
            Probe p(3);
            seen = e.code;
            throw Special(e.code * 2);
        }
    } catch (Error &e) { seen = seen * 100 + e.code + e.kind(); }
    return seen;
}
NOINLINE static int catch_in_catch() {
    int seen = 0;
    try { throw Error(1); } catch (Error &a) {
        try { throw; } catch (Error &b) { b.code += 5; seen = b.code; }  // the same object: it stays for `a`
        try { throw Error(3); } catch (Error &c) { seen = seen * 10 + c.code; }
        seen = seen * 10 + a.code;
    }
    return seen;
}
NOINLINE static int returns_from_catch(int n) {
    for (;;) {
        try { if (n > 3) throw n; return -1; } catch (int v) { if (v > 5) return v; n += 1; }
    }
}
static int thrower(int n) {
    Probe p(5);
    if (n == 0) throw Special(9);
    return call_back(thrower, n - 1) + 1;
}
struct Quiet { ~Quiet() noexcept {} };
NOINLINE static int promise() noexcept { Quiet q; try { again(); } catch (int n) { return n; } return 0; }

// The order in which arguments are worked out is not promised, so these are told what to read afterwards.
static void tell(const char *what, long long a) { report(what, a, order); order = 0; report("  left", live, 0); }
EXPORT void language() {
    try { throw 42; } catch (int v) { report("int", v, 0); }
    try { throw 'x'; } catch (int) { report("wrong", 0, 0); } catch (char c) { report("char", c, 0); }
    try { throw 1LL << 40; } catch (long long v) { report("long", v, 0); }
    try { throw 2.5; } catch (float) { report("wrong", 0, 0); } catch (double d) { report("double", (long long)(d * 10), 0); }
    try { throw "words"; } catch (const char *s) { report("text", s[0], s[4]); }
    try { throw Big{{1, 2, 3, 4, 5, 6, 7, 8, 9}}; } catch (Big b) { report("big", b.words[0], b.words[8]); }
    order = 0;
    ended = 0;
    try { deep(4); } catch (Error &e) { report("deep", e.code, live); }
    report("clean-up", ended, order);
    report("nothing left", live, 0);
    try { throw Special(3); } catch (Error &e) { report("by base reference", e.kind(), e.code); }
    report("nothing left", live, 0);
    try { throw Special(4); } catch (Error e) { report("by value", e.kind(), e.code); }
    report("nothing left", live, 0);
    {
        Special s(5);
        Both b;
        try { throw &s; } catch (Error *p) { report("by pointer", p->kind(), p->code); }
        try { throw &b; } catch (Right *p) { report("pointer to the second base", p->right, 0); }
    }
    try { throw (Error *)nullptr; } catch (Error *p) { report("null pointer", p == nullptr, 0); }
    try { throw Both(); } catch (Right &r) { report("second base", r.right, 0); }
    try { throw Diamond(); } catch (Shared &s) { report("virtual base", s.shared, 0); }
    try { throw Diamond(); } catch (Two t) { report("virtual base by value", t.two, t.shared); }
    try { static const int five = 5; throw &five; } catch (int *) { report("wrong", 0, 0); } catch (const int *p) { report("const", *p, 0); }
    try { again(); } catch (int v) { report("again", v, 0); }
    tell("while constructing", while_constructing());
    tell("part of an array", part_of_an_array());
    order = 0;
    try { with_careful(); } catch (int v) { report("throw in a destructor", v, order); }
    order = 0;
    tell("throw from a catch", from_a_catch(7));
    tell("catch in a catch", catch_in_catch());
    report("kept", kept(3, 5, 7, 11), kept(-2, 2, 9, 1));
    report("return from a catch", returns_from_catch(4), returns_from_catch(1));
    report("promise", promise(), 0);
    order = 0;
    try { thrower(3); } catch (Error &e) { report("through the host", e.code * 10 + e.kind(), order); }
    try { try { throw 1; } catch (int) { throw 2.5; } } catch (double d) { report("another type", (long long)(d * 10), 0); }
    int caught = 0;
    for (int i = 0; i < 300; i++) try { Probe p(i & 7); if (i % 3 == 0) throw i; } catch (int) { caught++; }
    report("loop", caught, live);
    try { throw Other(); } catch (...) { report("anything", live, 0); }
}

// --- the mixed frames: a function that catches, three that only clean up, the host, a macOS trampoline, plain functions ---
NOINLINE static int plain(int n) {  // no handler: converted to C
    volatile int keep[8];
    keep[n & 7] = n;
    if (n > 0) return plain(n - 1) + keep[n & 7];
    throw Error(n + 21);
}
NOINLINE static int third(int n) { Probe p(3); return call_back(plain, n) + p.id; }
NOINLINE static int second(int n) { Probe p(2); return third(n) + p.id; }
NOINLINE static int first(int n) { Probe p(1); return second(n) + p.id; }
/// Hands back how many of the throws were caught with every destructor run once, in order.
EXPORT int chain(int throws) {
    int good = 0;
    const int others = live;  // of another fiber
    for (int i = 0; i < throws; i++) {
        order = 0;
        try { first(i % 7); } catch (Error &e) { good += e.code == 21 && order == 321 && live == others + 1; }
        good -= live != others;
    }
    return good;
}
/// Calls the host from inside a try block, and catches what comes from there.
EXPORT int open_call(int (*function)(int), int n) {
    try { Probe p(1); return call_back(function, n); } catch (int v) { return v; } catch (Error &e) { return -e.code; }
}

#ifdef _WIN32
// --- what must not work. Each ends the program before anything native is thrown ---
struct Bad { ~Bad() noexcept(false) { if (live >= 0) throw 2; } };  // `if`: else clang sees that the catch is never reached
EXPORT int nobody(int n) { Probe p(1); return plain(n); }
EXPORT int nothing_to_throw(int) { throw; }
EXPORT int broken_promise(int n) noexcept { return plain(n); }
EXPORT int out_of_clean_up(int) { try { Bad b; throw 1; } catch (...) { return 1; } return 0; }
#endif
