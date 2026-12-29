#!/bin/zsh
# Check for P1.1, the converter (docs/plan.md, M1). Exit 0 means everything below passed.
# usage: checks/P1.1.zsh [OUT_DIR]      HN_REFEREE=FOLDER: a referee folder with l1_check.py, when this copy has none
#                                       HN_KEEP=1: keep the converted C and objects (about 330 MB) in OUT_DIR/engines
# Nothing here runs a game or is expected to crash. Not done here, on the player's 7:24 PM order of 24 December 2026: a second full
# conversion (one small DLL is converted twice instead) and the speed of Step 0's 14 functions.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
out=${1:-$main/build/p1-1}; mkdir -p $out/logs; out=${out:A}
lock="$HOME/bin/build-lock.zsh"
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  exec "$lock" --slot --max 3 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} $out
fi

export PATH="$HOME/.local/bin:$PATH" PYTHONDONTWRITEBYTECODE=1
game="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
waves=($game/halo3/waves/{L360,Q10,WaveShell-Xbox,WavesLibDLL}.dll)
bink=$game/MCC/Binaries/Win64/bink2w64.dll
dlls=($game/halo3/halo3.dll $bink $waves)
python=(uv run --offline --no-project --quiet --with unicorn==2.1.4 --with capstone==5.0.9 --with pefile==2024.8.26 python)
referee=${HN_REFEREE:-$here/referee}
table=$main/build/r1-3/numbers/reciprocals
cd $here
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
tmp=$(mktemp -d); trap 'rm -rf $tmp' EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(clang --version | head -1)"

part_tests() {
  step "ruff, ty, the scan for one game's numbers"
  ruff check --no-cache convert
  libraries=$($python -c 'import capstone, pathlib; print(pathlib.Path(capstone.__file__).parents[1])')
  ty check --error-on-warning --extra-search-path $libraries --extra-search-path convert convert
  python3 tools/halo3-only/scan.py .
  step "escape cases (107 of the recheck, its 5 harmless ones, Step 0's, the gaps), frames, wait loops, hook lists"
  $python -m unittest discover -s convert/tests
  step "one DLL twice, with different numbers of processes"
  $python convert/engine.py --out $tmp/one --jobs 2 "$bink=1"
  $python convert/engine.py --out $tmp/two --jobs 5 "$bink=1"
  diff -r $tmp/one $tmp/two && print "byte-identical"
}
part_engines() {
  step "every function of the six DLLs, with the nine hooks"
  $python convert/tests/hook_fixture.py $dlls[1] $tmp/hooks.toml
  $python convert/engine.py --out $out/engines --hooks $tmp/hooks.toml --jobs 8 $dlls
  $python - $out/engines <<'END'
import json, pathlib, sys
made = [json.loads(f.read_text()) for f in sorted(pathlib.Path(sys.argv[1]).glob("*/manifest.json"))]
bad = [m["image"] for m in made if m["unconverted"] or m["untraced_jumps"] or m["left_out"]]
halo3 = next(m for m in made if m["image"] == "halo3.dll")
print(f"{len(made)} DLLs, {sum(m['functions'] for m in made)} functions, {sum(m['instructions'] for m in made)} instructions, "
      f"{sum(m['computed_jumps'] for m in made)} computed jumps all followed, {sum(m['bytes_of_c'] for m in made)} bytes of C")
sys.exit(bool(bad) or len(made) != 6 or halo3["listed_functions"] != 18065 or halo3["hooks"] != 9)
END
  $python convert/compile.py --include crates/hn-abi/include --jobs 10 --hooks 9 $out/engines/*(/)
}
part_referee() {
  if [[ ! -f $referee/l1_check.py ]]; then
    step "NOT RUN: the referee's comparison (no $referee/l1_check.py yet)"
    return
  fi
  step "the referee's instruction comparison (L1), then whole functions in the engine's form"
  $python $referee/l1_check.py --converter "$python $here/convert/referee_job.py" --out $tmp/l1 --table $table --allow-open fex,snippets,app \
    --examples 1 --inputs 96 $dlls
  $python convert/tests/whole.py $referee --converter "$python $here/convert/referee_job.py --whole" --out $tmp/l2 --table $table --dll $dlls[1] --pick 200 --inputs 32 --seed 2
  $python convert/tests/whole.py $referee --converter "$python $here/convert/referee_job.py --whole --inner" --out $tmp/l2i --table $table --dll $dlls[1] --pick 200 --inputs 32 --seed 3
}

started=()
for part in tests engines referee; do
  part_$part > $tmp/$part.log 2>&1 &
  started+=($!)
done
ended=0
for part in tests engines referee; do
  wait $started[1] || { ended=1; print "FAILED PART: $part" }
  shift started
  cat $tmp/$part.log
done
[[ -n ${HN_KEEP:-} ]] || rm -rf $out/engines
(( ended == 0 )) || fail "see above"
[[ $(reports) == $before ]] || fail "a new crash report appeared: $(comm -13 <(print -r -- $before) <(reports))"
print "no new crash report"
if [[ -f $referee/l1_check.py ]]; then print "P1.1 PASSED"; else print "P1.1 PASSED, except the referee's comparison, which was not there"; fi
