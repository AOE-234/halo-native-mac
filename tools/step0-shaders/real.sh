#!/bin/zsh
# real.sh BUILD_DIR CAPTURES_DIR [PLANTED,MISSES]
# Part 2b: Job 3's real pipelines and draws, in brand-new apps. Run check.sh first; this uses its list,
# archives and planted misses (BUILD_DIR/out/real). Results: BUILD_DIR/out/apps and BUILD_DIR/comparisons.
#
# Nothing here is expected to crash. Apple's driver compiles small programs of its own the first time an
# app starts a render pass or a copy, and with the compiler blocked that may abort. So whatever draws is
# launched with nothing blocked first, then again to see that it now compiles nothing, and only then with
# the compiler blocked. If the second launch still compiles, the blocked one is not started: NOT CHECKED.
set -u
B="${1:?build dir}" REF="${2:?captures}" LEFT="${3:-}"
HERE="${0:A:h}" R="$B/target/release" IN="$B/out/real" OUT="$B/out/apps" SB="${0:A:h}/no-compile.sb"
HOLD=("$HOME/bin/build-lock.zsh" --slot --max 2 --wait 3600 --)
export UV_CACHE_DIR="$B/tools/uv-cache"
rm -rf "$OUT"; mkdir -p "$OUT"
bad=0
verdict() { if [[ "$2" == 0 ]]; then print "PASS $1"; else print "FAIL $1"; bad=1; fi }
compiles() { sed -n 's/^compiles: //p' "$OUT/$1.compiler.txt" }
run() { $HOLD "$HERE/fresh-app.sh" run "$@" }
make() { "$HERE/fresh-app.sh" make "$OUT" "$1" }
since="$OUT/started"; touch "$since"
# Only the compiler out of reach; this app's own Metal cache stays readable.
grep -v 'com\\.apple\\.metal(fe)' "$SB" > "$OUT/no-compiler.sb"

# 1. The counter has to count: a program that compiles the list, and the same with the compiler blocked.
control() { # label, profile, want
  local app="$(make "$R/h3-probe")"
  run "$app" "$OUT/$1" "$2" "$IN/resolved.json"
  local got="$(grep -a '^got ' "$OUT/$1.log")" n="$(compiles "$1")"
  [[ "$got" == "got $3 of "* && "$n" -ge "$4" ]]
  verdict "control, compiling the plain way, $1: $got, $n compiles counted" $?
}
total="$(python3 -I -c 'import json,sys; print(len(json.load(open(sys.argv[1]))["pipelines"]))' "$IN/resolved.json")"
control compiler-open - "$total" "$total"
control compiler-blocked "$SB" 0 0

# 2. Loading, in an app that never ran, compiler and Metal's caches both out of reach.
load() { # label, archive, planted misses
  local app="$(make "$R/h3-load")"
  run "$app" "$OUT/load-$1" "$SB" "$IN/resolved.json" "$2" "$OUT/load-$1.json"
  python3 -I - "$OUT/load-$1.json" "$3" <<'P'
import json, sys
r = json.load(open(sys.argv[1]))
want = sorted(i for i in sys.argv[2].split(",") if i)
got = sorted(m.split(":")[0] for m in r["missing"])
print(f"     {r['loaded']} of {r['asked']} loaded, missing {got}, {r['total_ms']:.0f} ms, longest {r['longest_ms']:.2f} ms")
sys.exit(not (got == want and r["loaded"] == r["asked"] - len(want) > 0))
P
  local ok=$?; [[ "$(compiles "load-$1")" == 0 ]] || ok=1
  verdict "fresh blocked app, $1: loads all but the planted misses, $(compiles "load-$1") compiles" $ok
}
load metal4 "$IN/all/pipelines.mtl4archive" ""
load metal4-misses "$IN/m4/pipelines.mtl4archive" "$LEFT"
load metaltt-misses "$IN/tt/pipelines.mtl4archive" "$LEFT"

# 3 and 4. Launch open, launch open again, launch blocked.
thrice() { # label, blocked launches need: archive or nothing
  local label="$1" app="$(make "$R/h3-replay")"; shift
  run "$app" "$OUT/$label-1-open" - "$@"; verdict "$label, first launch: all done, $(compiles "$label-1-open") compiles by Apple's driver" $?
  run "$app" "$OUT/$label-2-open" - "$@"; verdict "$label, second launch: all done" $?
  if [[ "$(compiles "$label-2-open")" != 0 ]]; then
    verdict "$label, compiler blocked: NOT CHECKED, the second launch still compiled $(compiles "$label-2-open")" 1; return
  fi
  run "$app" "$OUT/$label-3-blocked" "$OUT/no-compiler.sb" "$@"
  verdict "$label, third launch, compiler blocked: all done, $(compiles "$label-3-blocked") compiles" $?
}
thrice operations ops "$OUT/operations.json"
tail -n +1 "$OUT"/operations-3-blocked.log
thrice draws draws "$IN/resolved.json" "$IN/all/pipelines.mtl4archive" "$REF" "$OUT/draws"
tail -n +1 "$OUT"/draws-3-blocked.log

# 5. What the blocked launch drew, against the original.
$HOLD uv run --python 3.13 --script "$HERE/compare.py" "$REF" "$OUT/draws" "$B/comparisons" | tee "$OUT/compare.txt"
verdict "comparison ran" $pipestatus[1]
crashes="$(find ~/Library/Logs/DiagnosticReports -newer "$since" \( -name 'probe*' -o -name 'h3-*' \) | wc -l | tr -d ' ')"
verdict "new crash reports from these programs: $crashes" "$crashes"
(( bad )) && print "RESULT: FAIL" || print "RESULT: PASS"
exit $bad
