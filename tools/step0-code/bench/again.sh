#!/bin/zsh
# usage: again.sh BUILD REFS MINGW TAG SAMPLES   Regenerate, build and check quickly (not a timing of record).
S=${0:A:h}; B=$1
PYTHONDONTWRITEBYTECODE=1 $B/venv/bin/python $S/make_cases.py $2/decanter/recomp $B/dll/halo3.dll $B/i08/halo3 $B/candidates.json $B/bench | tail -1
$S/build.sh $B $2 $3 2>&1 | grep -E "error|undefined"
STEP0_CASES=$B/bench/cases.bin STEP0_OUT=$B/results/quick-$4.csv STEP0_SAMPLES=$5 $B/bench/bench_mac; echo "exit $?"
grep -c "^#same" $B/results/quick-$4.csv; grep "^#WRONG" $B/results/quick-$4.csv | head
python3 - $B/results/quick-$4.csv $B/results/summary-again.json <<'P'
import csv,sys,json,collections,statistics as st,math
t=collections.defaultdict(list)
for r in csv.DictReader(x for x in open(sys.argv[1]) if x[0]!='#'): t[r['case'],r['build']].append(int(r['ns'])/int(r['calls']))
f=json.load(open(sys.argv[2]))['table']; cases=list(f)
for b in dict.fromkeys(b for c,b in t if c!='clock_check'):
    v=[f[c]['couch_as_shipped']['min']/min(t[c,b]) for c in cases]; print(f"{b:32s} {math.exp(st.fmean(map(math.log,v))):5.2f} ",' '.join(f'{x:5.2f}' for x in v))
P
