// Intel's rcpps and rsqrtps for converted C. Rust: crates/hn-math/src/reciprocal.rs
#pragma once
#include "hn_abi.h"

hn_xmm hn_rcpps(hn_xmm x);
hn_xmm hn_rsqrtps(hn_xmm x);
