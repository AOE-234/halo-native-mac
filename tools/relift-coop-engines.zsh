#!/bin/zsh
# Converts the engines again, with the rules for 3 and 4 players (crates/hn-coop/rules.txt), and archives them for the app.
# usage: tools/relift-coop-engines.zsh BUILD [ENGINE...]      ENGINE: h3 odst reach h4 gh h1 h2 mopp, or none for all
# BUILD is the folder that gets h3-objs/libhalo3.a and so on: the main project's build folder, when nothing links against it.
# An archive is only replaced, in one step, once its new one is whole and checked. MOPP is Halo 2's
# physics library: no rules, but one function of it lost its status flags. The other companions stay. The app has to have hn_coop_large_group (crates/hn-coop). Nothing here runs a game.
# With BUILD/pgo-profiles/NAME.profdata, such as halo4.profdata, clang lays the code out for what a match really calls (tools/pgo).
# The profile belongs to the C it was recorded with: after a change in convert/ the build stops until it is recorded again.
# HN_NO_PROFILE=1 leaves it out, HN_ENGINE_FLAGS=-fprofile-generate makes the engines that record.
# Two engines at a time (HN_SIDE) share as many jobs as the Mac has cores (HN_JOBS). A second run of this script waits for
# the first, or stops at once if its caller holds a build place: waiting with one could block a timed run and the first alike.
set -eu -o pipefail
here=${0:A:h:h}
(( $# )) || { sed -n '3,6s/^# //p' ${0:A}; exit 2 }
lock="$HOME/bin/build-lock.zsh"
build=${1:A} engines=(${@:2})
(( $#engines )) || engines=(h3 odst reach h4 gh h1 h2 mopp)
[[ -d $build ]] || { print "no folder $build"; exit 2 }
jobs=${HN_JOBS:-$(sysctl -n hw.ncpu)} side=${HN_SIDE:-2}
[[ $jobs == <1-> && $side == <1-> ]] || { print "HN_JOBS and HN_SIDE are numbers from 1 up"; exit 2 }
(( side <= $#engines )) || side=$#engines
each=$(( jobs / side )); (( each )) || each=1
if [[ -z ${HN_RELIFTS:-} ]]; then
  main=$(git -C $here rev-parse --path-format=absolute --git-common-dir)
  one=(lockf -k -t 7200 ${main:h}/build/relift.lock) place=("$lock" --slot --max 3 --wait 3600 --)
  [[ -z ${HN_HAS_SLOT:-} ]] || { one[4]=0; place=() }
  exec $one $place env HN_HAS_SLOT=1 HN_RELIFTS=1 ${0:A} $build $engines
fi

export PATH="$HOME/.local/bin:$PATH" PYTHONDONTWRITEBYTECODE=1
game="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
python=(uv run --offline --no-project --quiet --with unicorn==2.1.4 --with capstone==5.0.9 --with pefile==2024.8.26 python)
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
export B=$main/build  # offline/hn-h1-pipelines/convert.py reads games-prep/inventory.json there
rules=crates/hn-coop/rules.txt
cd $here
fail() { print -r -- "FAILED: $*"; exit 1 }
(( $(df -g $build | awk 'NR==2 {print $4}') >= 100 )) || fail "less than 100 GB free"

# These two drivers had their own copies of what convert/ now does itself (status flags, waiting loops, PAUSE).
for driver in offline/hn-{h4-gh,h1}-pipelines/convert.py; do
  [[ ! -f $driver ]] || ! grep -nE '^(waits\.heads|liftfn\.FnLifter\.flag_sets) = ' $driver ||
    fail "$driver: take out its flag_sets and heads, and WAIT_AGAIN from its lift_insn. convert/ has them"
done

# Functions of ours that stand in for one of the engine's, from the crate that has them: NAME=PLACE:BYTES. The places in
# rules.txt are not among them any more.
own_rules() {
  $python - $1 $2 <<'END'
import pathlib, re, sys
sys.path.insert(0, "convert")
import coop
taken = {r.rva for r in coop.read(pathlib.Path("crates/hn-coop/rules.txt")).get(sys.argv[2], ("", []))[1]}
for file in sorted(pathlib.Path(sys.argv[1]).glob("*.rs")):
    text = file.read_text()
    place = re.search(r"^pub const PLACE: u32 = (0x[0-9a-f_]+);", text, re.M)
    first = re.search(r"^pub const STARTS_WITH: \[u8; \d+\] = \[([^\]]*)\];", text, re.M)
    name = re.search(r"^\s+native pub fn (hn_\w+)\(", text, re.M)
    if place and first and name and int(place[1], 16) not in taken:
        print(f"{name[1]}={place[1].replace('_', '')}:{''.join(re.findall('0x([0-9a-f]{2})', first[1]))}")
END
}

lift() {  # name, image slot, crate, driver, where the archive goes, where the manifest goes, then words for engine.py
  local name=$1 slot=$2 crate=$3 driver=$4 archive=$build/$5 manifest=$build/$6 began=$SECONDS work rule
  local compile=(convert/compile.py) words=(${@:7}) kept=() dll=$game/$name/$name.dll profile=$build/pgo-profiles/$name.profdata
  [[ $name != mopp ]] || dll=$game/halo2/MOPP.dll
  [[ -f $driver ]] || driver=convert/engine.py
  [[ $slot != 0 || $name == halo3 ]] || compile=(offline/hn-h4-gh-pipelines/compile.py)
  mkdir -p ${archive:h} ${manifest:h}
  work=$(mktemp -d ${archive:h}/new.XXXXXX)  # only this folder is removed
  {
    for rule in ${(f)"$(own_rules crates/$crate/src $name.dll)"}; do
      words+=(--rule "$name.dll:$rule"); kept+=(--rule ${rule%%=*})
    done
    [[ $name != halo3 ]] || kept+=(--hooks 9)
    # The archive that is there may have functions of ours that this checkout does not: a frame clock that is not merged yet.
    if [[ -f $archive ]]; then
      for rule in ${(f)"$(nm $archive 2>/dev/null | sed -n 's/^ *U _\(hn_.*\)/\1/p' | sort -u | grep -vE '^hn_(eh_|hook_[0-9]|coop_|slot_tables$|guest_function$|.*_group_rule$)' || true)"}; do
        (( $kept[(Ie)$rule] )) || fail "$archive has $rule, and crates/$crate/src does not say where it goes"
      done
    fi
    print -r -- "== $name: ${driver:t}, slot $slot, ${kept:-no rules of ours}"
    $python $driver --out $work --jobs $each --coop $rules $words "$dll=$slot"
    $python - $work/$name/manifest.json $rules $name.dll <<'END'
import json, pathlib, sys
sys.path.insert(0, "convert")
import coop
m = json.loads(pathlib.Path(sys.argv[1]).read_text())
wanted = [hex(r.rva) for r in coop.read(pathlib.Path(sys.argv[2])).get(sys.argv[3], ("", []))[1]]
print(f"{m['functions']} functions, {m['unconverted']} instructions not converted, rules for large groups: {m['coop_rules']}")
sys.exit(bool(m["unconverted"] or m["untraced_jumps"] or m["left_out"]) or m["coop_rules"] != wanted)
END
    [[ ! -f $profile || -n ${HN_NO_PROFILE:-} || ${HN_ENGINE_FLAGS:-} == *-fprofile-generate* ]] || { kept+=(--profile $profile); print "with ${profile:t}" }
    $python $compile --include crates/hn-abi/include --jobs $each $kept $work/$name
    if [[ $slot == 0 && $name != halo3 ]]; then
      # One object with only the table to be seen, because both have the same slot.
      clang -arch arm64 -mcpu=apple-m5 -std=gnu11 -O2 -w -Iconvert/include -Icrates/hn-abi/include -c $work/$name/image.c -o $work/$name/image.o
      ld -r -arch arm64 -exported_symbol _hn_converted_$name -o $work/$name.o $work/$name/*.o
      ar -rcs $work/new.a $work/$name.o
    else
      libtool -static -no_warning_for_no_symbols -o $work/new.a $work/$name/*.o
    fi
    # Read whole before it is searched: with pipefail, a grep that stops early would fail the line.
    local names=$(nm $work/new.a 2>/dev/null)
    grep -q " S _hn_converted_$name\$" <<< $names || fail "no table in the new archive of $name"
    if grep -q "^\[$name.dll " $rules; then grep -q ' U _hn_coop_large_group$' <<< $names || fail "$name never asks for the size of the group"; fi
    ! grep -qE ' U _(socket|connect)(\$|$)' <<< $names || fail "a network function in $name"
    mv -f $work/$name/manifest.json $manifest
    mv -f $work/new.a $archive
    print -r -- "== $name: done in $((SECONDS - began)) s, $(stat -f %z $archive) bytes: $archive"
  } always { rm -rf $work }
}

one() {
  case $1 in
    h3) lift halo3 0 hn-h3 convert/engine.py h3-objs/libhalo3.a h3-objs/libhalo3.manifest.json --hooks referee/hooks/halo3.toml ;;
    odst) lift halo3odst 6 hn-odst offline/hn-odst-reach-pipelines/engine_with_tables.py odst-objs/libhalo3odst.a odst-objs/libhalo3odst.manifest.json ;;
    reach) lift haloreach 7 hn-reach offline/hn-odst-reach-pipelines/engine_with_tables.py reach-objs/libhaloreach.a reach-objs/libhaloreach.manifest.json ;;
    h4) lift halo4 0 hn-h4 offline/hn-h4-gh-pipelines/convert.py h4-objs/libhalo4.a h4-objs/halo4.manifest.json ;;
    gh) lift groundhog 0 hn-groundhog offline/hn-h4-gh-pipelines/convert.py gh-objs/libgroundhog.a gh-objs/groundhog.manifest.json ;;
    h1) lift halo1 11 hn-h1 offline/hn-h1-pipelines/convert.py h1-objs/slots11-13/libhalo1.a h1-objs/slots11-13/halo1.manifest.json ;;
    h2) lift halo2 10 hn-h2 offline/hn-h2-pipelines/h2lift.py h2-objs/slots10-14-16/libhalo2.a h2-objs/slots10-14-16/libhalo2.manifest.json ;;
    mopp) lift mopp 14 hn-h2 offline/hn-h2-pipelines/h2lift.py h2-objs/slots10-14-16/libmopp.a h2-objs/slots10-14-16/libmopp.manifest.json ;;
  esac
}
for engine in $engines; do [[ $engine == (h3|odst|reach|h4|gh|h1|h2|mopp) ]] || fail "no engine $engine"; done
logs=$(mktemp -d) running=() bad=(); trap 'rm -rf $logs' EXIT
finish() { # waits for the engine that was begun first, and prints what it said
  local pid=${running[1]%%:*} engine=${running[1]#*:}
  wait $pid || bad+=($engine)
  shift running
  cat $logs/$engine
}
for engine in $engines; do
  (( $#running < side )) || finish
  one $engine > $logs/$engine 2>&1 & running+=($!:$engine)
done
while (( $#running )); do finish; done
(( ! $#bad )) || fail "$bad"
print "RELIFT DONE: $engines"
