#!/bin/zsh
# usage: run_all.sh BUILD ROUNDS SAMPLES TAG   (run under build-lock.zsh --exclusive)
B=$1; mkdir -p $B/results
for r in {1..$2}; do
  echo "round $r: $(uptime | sed 's/.*load/load/')"
  STEP0_CASES=$B/bench/cases.bin STEP0_OUT=$B/results/mac-$4-$r.csv STEP0_SAMPLES=$3 $B/bench/bench_mac; echo "our own program: exit $?"
  ${0:A:h}/run_couch.sh $B $3 $4-$r 2>&1 | grep exit
done
