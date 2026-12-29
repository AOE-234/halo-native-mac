#!/bin/zsh
# Check for Track 4A-2: every pipeline of ODST's 11 and Reach's 42 maps is listed and converts. Exit 0: all passed. Runs no
# game. The archives, and loading them with the compiler blocked: ODST-FULL-ARCHIVE.zsh and SHARDED-ARCHIVES.zsh reach, for
# all maps. (This check had an archive of one map each until Reach's m10 alone, 30,033, was more than one archive can hold.)
# usage: checks/ODST-REACH-PIPELINES.zsh         the check
#        checks/ODST-REACH-PIPELINES.zsh make    first writes the lists in build/odst and build/reach anew
# needs: build/step0-shaders (airconv, LLVM 15), build/odst-reach/texts and build/odst-reach/compiled (startup texts)
# leaves: build/odst-reach/pipelines-logs
#
# The lists are made and converted anew every time.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
zmodload zsh/datetime
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
# HN_BUILD: another build folder with the same contents, for work beside others.
B=${HN_BUILD:-$main/build}; B=${B:A}; work=$B/odst-reach-p/check logs=$B/odst-reach/pipelines-logs
new=$work/new crate=$here/offline/hn-odst-reach-pipelines
game="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
lock="$HOME/bin/build-lock.zsh"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$B/odst-reach-p/target CARGO_NET_OFFLINE=true
source $here/offline/hn-build/airconv/env.zsh $B
release=$CARGO_TARGET_DIR/release
list=$release/hn-odst-reach-pipelines build=$release/hn-build
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }

# Per game: its folder, the starter map, pipelines in all, in the starter, maps, startup texts, waiting for the converter.
typeset -A facts=(odst "halo3odst h100 6954 5125 11 4 0" reach "haloreach m10 52383 32140 42 5 0")

code() {
  cd $crate
  cargo fmt --check
  cargo clippy -q --all-targets -- -D warnings
  cargo test -q > $logs/tests.log 2>&1 || { cat $logs/tests.log; fail "tests" }
  # A listed shader comes from a map or a startup text, never from the source.
  ! grep -rnE '[0-9a-fA-F]{32}' src build.rs || fail "a shader's name is written in the list's source"
  local crates=$(cargo tree -e normal --prefix none --no-dedupe --format '{p}|{l}' | sort -u)
  print -r -- $crates > $logs/crates.log
  licences_ok $logs/crates.log || fail "a licence"
  pass "clippy without warnings, $(awk '/^test result: ok/ {n += $4} END {print n}' $logs/tests.log) tests, 0 GPL or LGPL"
}

# convert GAME LIST PIPELINES
convert() {
  local log=$logs/$1-$2-convert.log
  $build convert $new/$1/$2.json $new/$1/shaders.pack $new/$1/$2.package $new/$1/work-$2 > $log 2>&1 || fail "$(<$log)"
  grep -q "^$3 of $3 pipelines .* all accepted by metal-validate and metal-objdump" $log || fail "$(<$log)"
}

game() {
  local g=$1 f=(${=facts[$1]}) file
  $list $g "$game/$f[1]/maps" $B/odst-reach/texts $B/odst-reach/compiled $new/$g > $logs/$g-list.log
  for file in pipelines starter; do
    cmp $new/$g/$file.json $B/$g/$file.json || fail "build/$g/$file.json is not what the maps give"
  done
  python3 -I $here/checks/left-out.py $g $new/$g/left-out.tsv || fail "$g: the list leaves out something new"
  python3 -I - $B/$g $f <<'P' || fail "$g: the list"
import json, pathlib, sys
folder, engine, first, total, starter, maps, texts, waiting = pathlib.Path(sys.argv[1]), *sys.argv[2:]
whole, one = (json.loads((folder / f"{n}.json").read_text()) for n in ("pipelines", "starter"))
for part in (whole, one):
    assert part["engine"] == engine and len(part["startup_texts"]) == int(texts)
    assert all(p["rules"] and set(p["rules"]) <= set(part["rules"]) for p in part["pipelines"])
assert (len(whole["pipelines"]), len(whole["maps"])) == (int(total), int(maps))
assert (len(one["pipelines"]), one["maps"]) == (int(starter), [first])
assert len(whole.get("waiting_for_converter", [])) == int(waiting)
P
  pass "$(tail -1 $logs/$g-list.log)"
  convert $g pipelines $f[3]
  pass "$g, all maps: $(sed 's/; package.*//' $logs/$g-pipelines-convert.log)"
  convert $g starter $f[4]
  pass "$g, $f[2]: $(sed 's/; package.*//' $logs/$g-starter-convert.log)"
}

part_build() {
  rm -rf $new; mkdir -p $new
  clone_warm $B/warm-target $CARGO_TARGET_DIR
  # hn-build comes from a private copy of the working tree: cargo would otherwise write the root Cargo.lock.
  rm -rf $work/src.new; mkdir $work/src.new
  copy_worktree $here $work/src.new
  rm -rf $work/src; mv $work/src.new $work/src
  (cd $work/src && cargo build -q --release -p hn-build --features hn-build/airconv --bin hn-build)
  (cd $crate && cargo build -q --release)
  if [[ $mode == make ]]; then
    local g f
    for g in odst reach; do
      f=(${=facts[$g]})
      $list $g "$game/$f[1]/maps" $B/odst-reach/texts $B/odst-reach/compiled $new/$g > /dev/null
      mkdir -p $B/$g
      mv $new/$g/pipelines.json $new/$g/starter.json $B/$g/
    done
  fi
  # They do not depend on each other.
  ( code ) > $new/code.txt 2>&1 & local one=$!
  ( game odst ) > $new/odst.txt 2>&1 & local two=$!
  ( game reach ) > $new/reach.txt 2>&1 & local three=$!
  local bad=()
  wait $one || bad+=(code); cat $new/code.txt
  wait $two || bad+=(odst); cat $new/odst.txt
  wait $three || bad+=(reach); cat $new/reach.txt
  (( ! $#bad )) || fail "$bad"
}

mode=${1:-check}
if [[ $mode == part ]]; then mode=$3; part_$2; exit; fi
[[ $mode == check || $mode == make ]] || fail "usage: checks/ODST-REACH-PIPELINES.zsh [make]"
(( $(df -g $B | awk 'NR==2 {print $4}') > 100 )) || fail "less than 100 GB free"
mkdir -p $logs $work
before=$(reports)
print "commit $(git -C $here rev-parse HEAD), $(git -C $here status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), macOS $(sysctl -n kern.osversion)"
"$lock" --slot --max 3 --wait 3600 -- ${0:A} part build $mode
rm -rf $new $work/src
sleep 2
crashes=$(comm -13 <(print -r -- "$before") <(reports) | our_reports)
[[ -z $crashes ]] || fail "new crash reports: $crashes"
pass "0 new crash reports"
print "RESULT: PASS"
