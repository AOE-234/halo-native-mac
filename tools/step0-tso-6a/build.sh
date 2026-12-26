#!/bin/zsh
# usage: build.sh OUT_DIR   Builds the tests. The programs get only com.apple.security.hypervisor, an open
# entitlement (QEMU's own build signs itself the same way, scripts/entitlement.sh), signed locally with no account.
set -e
here=${0:A:h}; out=${1:?output folder}; mkdir -p $out
C=(clang -arch arm64 -mcpu=apple-m5 -O2 -fno-stack-protector -Wall -Wextra)
$C $here/guest.c $here/guest_order_test.c -framework Hypervisor -o $out/guest_order_test
codesign -f -s - --entitlements $here/guest.entitlements $out/guest_order_test
$C $here/order_ops.c -o $out/order_ops
$C $here/guest.c $here/guest_memory.c -framework Hypervisor -o $out/guest_memory
codesign -f -s - --entitlements $here/guest.entitlements $out/guest_memory
