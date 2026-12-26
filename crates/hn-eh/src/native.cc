// The three things Rust cannot say. raise.rs decides everything before any of this runs.
#include "hn_eh.h"
#include <exception>
#include <unwind.h>

struct walk { uintptr_t to; int frames; bool there; };

static _Unwind_Reason_Code step(_Unwind_Context *at, void *p) {
    walk &w = *static_cast<walk *>(p);
    w.frames++;
    // ARM64 x29 identifies the actual frame, even on disjoint fiber stacks.
    w.there = w.to && _Unwind_GetGR(at, 29) == w.to;
    return w.there ? _URC_END_OF_STACK : _URC_NO_REASON;
}

extern "C" {
// Frames between here and the function whose frame pointer this is, or minus their number if the way ends before it.
int hn_eh_native_walk(void *native) {
    walk w{reinterpret_cast<uintptr_t>(native), 0, false};
    _Unwind_Backtrace(step, &w);
    return w.there ? w.frames : -w.frames;
}

[[noreturn]] void hn_eh_native_throw(hn_eh_flight *flight) { throw hn_unwind{flight}; }

void hn_eh_native_net(void (*stop)()) { std::set_terminate(stop); }
}
