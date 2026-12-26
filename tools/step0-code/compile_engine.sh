#!/bin/zsh
# usage: compile_engine.sh BUILD REFS dec|i08   Compiles every converted function of halo3.dll; prints failures, size and time.
B=$1; R=$2; O=$B/obj-$3; mkdir -p $O; J=${CARGO_BUILD_JOBS:-6}; t=$SECONDS
if [[ $3 == dec ]]; then src=($B/dec/halo3/lifted/*.c); f=(-std=gnu11 -DY0_TSO -I$R/decanter/include -I$B/dec/halo3/lifted)
else src=($B/i08/halo3/*.c); f=(-fwrapv -ffp-contract=off -I$R/installation08/i08/recomp/rt -I$B/i08/halo3); fi
# Largest first, so no big file is left running alone at the end. Files over 6 MB use -O1, as decanter's own Makefile does.
ls -S $src | xargs -P $J -I{} zsh -c 'o='$O'/${1:t:r}.o; l=-O2; (( $(stat -f%z $1) > 6000000 )) && l=-O1; shift; clang -arch arm64 -mcpu=apple-m5 -w -fno-strict-aliasing $l "$@" -c $0 -o $o || echo "FAILED $0"' {} {} $f
echo "$3: ${#src} files, $(ls $O/*.o | wc -l | tr -d ' ') objects, $(( SECONDS - t )) s, code $(size $O/*.o | awk 'NR>1{s+=$1}END{printf "%.1f MB", s/1e6}')"
