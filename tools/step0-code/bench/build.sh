#!/bin/zsh
# usage: build.sh BUILD REFS MINGW_BIN   (Step 0's two Windows programs; REFS is no longer read)
set -e
here=${0:A:h}; O=$1/bench; M=$3
mkdir -p $O/obj; cd $O/obj
"$M/x86_64-w64-mingw32-clang" -O2 -I$here $here/windows.c -o $O/bench.exe &
"$M/aarch64-w64-mingw32-clang" -O2 $here/load_library.c -o $O/load_library.exe &
wait
ls -la $O
