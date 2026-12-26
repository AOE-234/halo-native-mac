// What the converted functions with handlers include instead of converted.h. They are C++ (convert/eh.py).
#pragma once
#include <arm_neon.h>
#include <fenv.h>
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#define restrict __restrict
extern "C" {
#include "converted.h"
#include "hn_eh.h"
}

// Opens the record of this function: the stack pointer of its body and its frame, both known from its unwind data.
#define EH_OPEN(function_, rsp_, frame_) hn_eh_frame e_; e_.prev = (hn_eh_frame *)c->host; e_.function = &function_; e_.rsp = (rsp_); e_.frame = (frame_); \
    e_.native = __builtin_frame_address(0); e_.caught = nullptr; e_.resume = 0; e_.outer = 0; e_.cleaning = 0; c->host = &e_
#define EH_CLOSE c->host = e_.prev
// Whoever called this function finds xmm6 to xmm15 of the block as they were, also after a catch.
#define EH_KEEP_VECTORS y0_xmm k_[10]; memcpy(k_, &c->xmm[6], sizeof k_)
#define EH_GO_ON if (__builtin_expect(e_.caught || e_.resume, 0)) { if (e_.caught) hn_eh_catch(&e_, (hn_guest_ctx *)c); memcpy(&c->xmm[6], k_, sizeof k_); }
