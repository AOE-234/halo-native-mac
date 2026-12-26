#!/bin/zsh
# usage: build.sh BUILD REFS MINGW_BIN   (every object at once)
set -e
here=${0:A:h}; O=$1/bench; R=$2; M=$3
mkdir -p $O/obj; cd $O/obj; rm -f *.o(N)
C=(clang -arch arm64 -mcpu=apple-m5 -std=gnu11 -O2 -w -fno-strict-aliasing -fwrapv -ffp-contract=off -fPIC -I$here -I$R/decanter/include -I$R/installation08/i08/recomp/rt)
$C -DNAME=safe -DNAN_BY_CHIP -DWHOLE_VECTORS -DSOURCE='"'$O/dec_safe.c'"' -DORDER_SOFTWARE -c $here/run_decanter.c -o safe.o &
$C -DNAME=stock  -DSOURCE='"'$O/dec_stock.c'"' -DY0_TSO        -c $here/run_decanter.c -o stock.o &
$C -DNAME=switch -DNAN_BY_CHIP -DWHOLE_VECTORS -DSOURCE='"'$O/dec_safe.c'"'  -DORDER_SWITCH  -c $here/run_decanter.c -o switch.o &
$C -DNAME=plain -DNAN_BY_CHIP  -DWHOLE_VECTORS -DSOURCE='"'$O/dec_safe.c'"'                  -c $here/run_decanter.c -o plain.o &
$C -DNAME=stockplain -DSOURCE='"'$O/dec_stock.c'"'              -c $here/run_decanter.c -o stockplain.o &
$C -DNAME=nancheck -DWHOLE_VECTORS -DSOURCE='"'$O/dec_safe.c'"'             -c $here/run_decanter.c -o nancheck.o &
$C -DNAME=fexrule -DNAN_BY_CHIP -DWHOLE_VECTORS -DSOURCE='"'$O/dec_safe.c'"' -DORDER_SOFTWARE -DVECTORS_UNORDERED -c $here/run_decanter.c -o fexrule.o &
$C -DNAME=handlers -DSOURCE='"'$O/dec_handlers.c'"' -DY0_TSO -c $here/run_decanter.c -o handlers.o &
$C -DNAME=i08    -DSOURCE='"'$O/i08.c'"'                       -c $here/run_i08.c -o i08.o &
$C -c $here/mac.c -o mac.o & $C -DAS_WINE_LIBRARY -c $here/mac.c -o mac_library.o &
"$M/x86_64-w64-mingw32-clang" -O2 -I$here $here/windows.c -o $O/bench.exe &
"$M/aarch64-w64-mingw32-clang" -O2 $here/load_library.c -o $O/load_library.exe &
wait
clang -arch arm64 {safe,stock,stockplain,nancheck,fexrule,handlers,switch,plain,i08}.o mac.o -o $O/bench_mac
clang -arch arm64 -dynamiclib {safe,stock,stockplain,nancheck,fexrule,handlers,switch,plain,i08}.o mac_library.o -o $O/step0.so
ls -la $O
