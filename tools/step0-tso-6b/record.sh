#!/bin/zsh
# usage: record.sh OUT ROUNDS SAMPLES TAG   (run under build-lock.zsh --exclusive)
O=$1
for r in {1..$2}; do
  echo "round $r: $(uptime | sed 's/.*load/load/')"
  STEP0_CASES=$O/cases.bin STEP0_OUT=$O/results/mac-$4-$r.csv STEP0_SAMPLES=$3 $O/bench2; echo "our own program: exit $?"
  ${0:A:h}/run_couch.sh $O $3 $4-$r 2>&1 | grep exit
done
