#!/bin/zsh
# usage: more_check.sh BUILD REFS   Checks every build, in our own program, in the signed loader with the chip switch on, and in the translator,
# on the inputs of more_inputs.py. Needs again.sh to have built everything. Not a timing.
here=${0:A:h}; B=$1; O=$B/more; T=$B/couch/runtime/Players/bench; export PYTHONDONTWRITEBYTECODE=1
rm -f $O/wrong.bin $T/wrong-more.bin
$B/venv/bin/python $here/more_inputs.py make $2/decanter/recomp $B/dll/halo3.dll $O || exit 1
STEP0_CASES=$O/cases.bin STEP0_OUT=$O/mac.csv STEP0_WRONG=$O/wrong.bin STEP0_SAMPLES=1 $B/bench/bench_mac & own=$!
$here/run_couch.sh $B 1 more $O/cases.bin 2>&1 | grep exit
wait $own; echo "our own program: exit $?"
echo "== our own program"; $B/venv/bin/python $here/more_inputs.py judge $O $O/mac.csv $O/wrong.bin $B/results/fex-more.csv $B/results/fex-soft-more.csv; one=$?
echo "== in the signed loader"; $B/venv/bin/python $here/more_inputs.py judge $O $B/results/loader-more.csv $T/wrong-more.bin $B/results/fex-more.csv; two=$?
exit $(( one || two ))
