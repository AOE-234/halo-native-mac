#!/bin/zsh
# usage: build2.sh OUT JOB1_TOOLS REFS   (every variant at once)
set -e
here=${0:A:h}; O=$1; T=$2; R=$3
mkdir -p $O/obj; cd $O/obj
C=(clang -arch arm64 -mcpu=apple-m5 -std=gnu11 -O2 -w -fno-strict-aliasing -fwrapv -ffp-contract=off -fPIC -I$here -I$T -I$R/decanter/include)
G=(-DNAN_BY_CHIP -DWHOLE_VECTORS -DDIRECT); BASE=(-DSOURCE='"'$O/gen/base.c'"'); NEW=(-DSOURCE='"'$O/gen/frame.c'"' -DFEWER)
IN=('-DCALLEE=__attribute__((always_inline)) inline')
v() { local n=$1; shift; $C -DNAME=$n $G "$@" -c $here/run2.c -o $n.o & }
v job1_software $BASE -DORDER_SOFTWARE
v job1_switch $BASE -DORDER_SWITCH
v job1_plain $BASE
$C -DNAME=job1_plain_harness -DNAN_BY_CHIP -DWHOLE_VECTORS $BASE -c $here/run2.c -o job1_plain_harness.o &
v plain_few $NEW
v plain_better $NEW $IN
v switch_better $NEW $IN -DORDER_SWITCH
v solo_better $NEW $IN -DSOLO
v order_check $NEW $IN -DORDER2_ACCESS -DORDER2_TUNED
v order_halves $NEW $IN -DORDER2_ACCESS -DORDER2_VLOAD_HALVES -DORDER2_NO_CHECK
v order_barrier $NEW $IN -DORDER2_ACCESS -DORDER2_LOAD_BARRIER -DORDER2_NO_CHECK
v order_best $NEW $IN -DORDER2_ACCESS -DORDER2_TUNED -DORDER2_NO_CHECK
v solo_stopped $NEW $IN -DORDER_SWITCH
v order_count $NEW $IN -DORDER2_ACCESS -DORDER2_COUNT
$C -Wall -c $here/solo.c -o solo.o & $C -c $here/bench2.c -o bench2.o & $C -DAS_WINE_LIBRARY -c $here/bench2.c -o bench2_library.o &
$C -DCOUNT_CROSSINGS -c $here/bench2.c -o bench2_count.o &
$C -DNAN_BY_CHIP -DWHOLE_VECTORS -DFEWER -DSOLO -c $O/gen/wait.c -o wait.o & $C -c $here/contend.c -o contend.o &
wait
L=(job1_software.o job1_switch.o job1_plain.o job1_plain_harness.o plain_few.o plain_better.o switch_better.o solo_better.o order_check.o order_halves.o order_barrier.o order_best.o solo_stopped.o solo.o)
clang -arch arm64 $L bench2.o -o $O/bench2
clang -arch arm64 -dynamiclib $L bench2_library.o -o $O/step0.so
clang -arch arm64 order_count.o bench2_count.o -o $O/bench_count
clang -arch arm64 solo_better.o solo.o wait.o contend.o -o $O/contend
