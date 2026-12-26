// What converted functions with handlers (convert/eh.py) and hn-eh agree on. The Rust side is src/frame.rs.
#pragma once
#include "hn_abi.h"

enum { HN_EH_CXX = 1, HN_EH_SEH = 2, HN_EH_JUMP = 3 };  // the tables of __CxxFrameHandler3 and __C_specific_handler; only setjmp

typedef struct hn_eh_function {
    uint64_t base;         // of the image
    uint32_t start, info;  // offsets of the function and its table
    uint8_t kind, funclet; // funclet: catch or clean-up code, which works on another function's frame
} hn_eh_function;

typedef struct hn_eh_flight hn_eh_flight;  // one exception, or one longjmp, on its way

// One open function. They hang on the registers of their fiber (ctx->host), newest first.
typedef struct hn_eh_frame {
    struct hn_eh_frame *prev;
    const hn_eh_function *function;
    uint64_t rsp;          // the game's stack pointer in the body. The return address of the call it is in lies 8 below
    uint64_t frame;        // what Windows calls the establisher frame
    void *native;          // the macOS frame
    hn_eh_flight *caught;  // set while its catch code runs
    uint64_t resume;       // where it goes on
    int32_t outer;         // state outside the try block whose catch code runs
    uint32_t cleaning;     // set while its clean-up code runs
} hn_eh_frame;

_Static_assert(sizeof(hn_eh_function) == 24 && sizeof(hn_eh_frame) == 64, "hn_eh sizes");
_Static_assert(offsetof(hn_eh_function, info) == 12 && offsetof(hn_eh_function, kind) == 16, "hn_eh_function");
_Static_assert(offsetof(hn_eh_frame, rsp) == 16 && offsetof(hn_eh_frame, caught) == 40 && offsetof(hn_eh_frame, outer) == 56, "hn_eh_frame");

#ifdef __cplusplus
// The only thing that is ever thrown in C++. Nothing but converted functions with handlers catches it.
struct hn_unwind { hn_eh_flight *flight; };
extern "C" {
#endif
// After a native catch, outside of it. Runs the function's clean-up code and throws on, or comes back when the function goes on.
void hn_eh_land(hn_eh_frame *frame, hn_guest_ctx *ctx, hn_eh_flight *flight);
// Runs the catch code hn_eh_land chose. Afterwards frame->resume is set.
void hn_eh_catch(hn_eh_frame *frame, hn_guest_ctx *ctx);
// The function should go on at a place that is not a way into it: exit code 70.
_Noreturn void hn_eh_lost(const hn_eh_frame *frame);
#ifdef __cplusplus
}
#endif
