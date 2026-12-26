#!/bin/zsh
# usage: build_bench.sh OUT_DIR JOB1_BUILD JOB1_BENCH_SOURCE REFS   Reads Job 1's objects and converted source; writes only OUT_DIR.
set -e
here=${0:A:h}; out=$1; J=$2/bench; S=$3; R=$4
C=(clang -arch arm64 -mcpu=apple-m5 -std=gnu11 -O2 -w -fno-strict-aliasing -fwrapv -ffp-contract=off -fPIC -I$S -I$R/decanter/include)
$C -DNAME=barrier -DBARRIER -DSOURCE='"'$J/dec_safe.c'"' -c $here/software_variant.c -o $out/barrier.o &
$C -DNAME=lanes -DLANES -DSOURCE='"'$J/dec_safe.c'"' -c $here/software_variant.c -o $out/lanes.o &
$C -DNAME=reread -DREREAD -DSOURCE='"'$J/dec_safe.c'"' -c $here/software_variant.c -o $out/reread.o &
wait
clang -arch arm64 -mcpu=apple-m5 -O2 -fno-stack-protector -fno-builtin -Wall -Wextra -I$S $here/guest.c $here/guest_bench.c \
  $out/{barrier,reread,lanes}.o $J/obj/{safe,fexrule,switch,plain}.o -framework Hypervisor -o $out/guest_bench
codesign -f -s - --entitlements $here/guest.entitlements $out/guest_bench
