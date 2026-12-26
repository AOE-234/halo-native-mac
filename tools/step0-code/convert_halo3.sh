#!/bin/zsh
# usage: convert_halo3.sh BUILD REFS   Converts halo3.dll to C with both converters at the same time. The only change: mfence stops loudly.
B=$1; R=$2; here=${0:A:h}; export PYTHONDONTWRITEBYTECODE=1; cd $B
Y0_EXE=$B/dll/halo3.dll Y0_OUT=$B/dec/halo3 /usr/bin/time -l venv/bin/python $here/convert_decanter.py $R/decanter/recomp > logs/dec-halo3-stock.log 2>&1 &
/usr/bin/time -l venv/bin/python $R/installation08/i08/recomp/tools/recomp.py $B/dll/halo3.dll $B/i08/halo3 > logs/i08-halo3-stock.log 2>&1 &
wait
