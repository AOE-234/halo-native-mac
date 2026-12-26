#!/bin/zsh
# usage: run_audit.sh BUILD REFS DLL...   (converts each DLL with both converters, all side by side)
export PYTHONDONTWRITEBYTECODE=1
here=${0:A:h}; B=$1; R=$2; shift 2
mkdir -p $B/audit $B/i08 $B/logs
for d in "$@"; do
  n=${d:r}; [[ $d == *.flt ]] && n=mss64dsp
  if [[ ! -s $B/audit/$n.dec.json ]]; then
    ( $B/venv/bin/python $here/audit_decanter.py $R/decanter/recomp $B/dll/$d $B/audit/$n.dec.json > $B/logs/audit-dec-$n.log 2>&1; echo "$n decanter exit $?" ) &
  fi
  if [[ ! -s $B/i08/$n/unimpl.txt ]]; then
    ( $B/venv/bin/python $R/installation08/i08/recomp/tools/recomp.py $B/dll/$d $B/i08/$n > $B/logs/audit-i08-$n.log 2>&1; echo "$n i08 exit $?" ) &
  fi
done
wait
