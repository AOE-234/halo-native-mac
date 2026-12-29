#!/bin/zsh
# Check for Track 4B-2: every pipeline Halo 4 and Groundhog can ask for, listed and converted.
# usage: checks/H4-GH-PIPELINES.zsh [BUILD]     BUILD: the main project's build folder. Exit 0: all passed.
# needs: BUILD/step0-shaders (airconv, LLVM 15), BUILD/odst-reach/compiled, the games' own files, which are only read
# leaves: BUILD/{h4,gh}/{pipelines,starter}.json, BUILD/h4-gh-p/logs
#
# The lists and packages are made anew every time, the two games side by side. That the archives have all of them, and load
# with the compiler blocked: SHARDED-ARCHIVES.zsh h4 and gh. (This check had an archive of one map each until Haven alone,
# 37,166, was more than one archive can hold.) Nothing here is expected to crash, runs a game or opens a window.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
zmodload zsh/datetime
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
build=${1:-$main/build}; build=${build:A}
part=${2:-all}
work=$build/h4-gh-p logs=$build/h4-gh-p/logs new=$build/h4-gh-p/new
lock="$HOME/bin/build-lock.zsh"
collection="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$work/target CARGO_NET_OFFLINE=true
source $here/offline/hn-build/airconv/env.zsh $build
release=$work/target/release
hnbuild=$release/hn-build list=$release/hn-h4-gh-pipelines
typeset -A short=(halo4 h4 groundhog gh)
cd $here
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
mkdir -p $logs

# Runs PART for both games at once and shows what each said.
both() {
  local first second bad=()
  ( $1 halo4 ) > $new/$1-halo4.txt 2>&1 &
  first=$!
  ( $1 groundhog ) > $new/$1-groundhog.txt 2>&1 &
  second=$!
  wait $first || bad+=(halo4); cat $new/$1-halo4.txt
  wait $second || bad+=(groundhog); cat $new/$1-groundhog.txt
  (( ! $#bad )) || fail "$1: $bad"
}

converted() { # LOG TOTAL
  grep -q "^$2 of $2 pipelines .* all accepted by metal-validate and metal-objdump" $1 || fail "convert: $(tail -c 800 $1)"
}

make_game() {
  local g=$1 s=$short[$1] dir=$new/$1 one all job
  mkdir -p $dir $build/$s
  $list $g $collection $build/odst-reach/compiled $dir > $logs/$g.list.log 2>&1 || fail "$g: $(tail -3 $logs/$g.list.log)"
  local counts=($(sed -n 's/^TOTAL: \([0-9]*\) draw and \([0-9]*\) compute.*/\1 \2/p' $logs/$g.list.log))
  (( $#counts == 4 && counts[1] > 10000 && counts[2] > 20 && counts[3] > 5000 && counts[4] > 20 )) || fail "$g: counts $counts"
  python3 -I checks/left-out.py $g $dir/left-out.tsv || fail "$g: the list leaves out something new"
  if [[ $g == halo4 ]]; then python3 -I checks/vision.py $dir/pipelines.json || fail "Promethean Vision"; fi
  all=$(( counts[1] + counts[2] )) one=$(( counts[3] + counts[4] ))
  # The whole list and the one map do not depend on each other.
  $hnbuild convert $dir/pipelines.json $dir/pipelines.pack $dir/all.package $dir/all-metallibs > $logs/$g.convert-all.log 2>&1 &
  job=$!
  local starter_code=0 all_code=0
  $hnbuild convert $dir/starter.json $dir/starter.pack $dir/$s.package $dir/metallibs > $logs/$g.convert.log 2>&1 || starter_code=$?
  wait $job || all_code=$?
  (( starter_code == 0 && all_code == 0 )) || fail "$g: convert ended with $all_code (all maps) and $starter_code (one map): $(tail -c 800 $logs/$g.convert-all.log $logs/$g.convert.log)"
  converted $logs/$g.convert-all.log $all; converted $logs/$g.convert.log $one
  pass "$g, all maps: $counts[1] draw and $counts[2] compute pipelines; $(sed 's/; package.*//' $logs/$g.convert-all.log)"
  pass "$g, one map: $(sed 's/; package.*//' $logs/$g.convert.log)"
  mv $dir/pipelines.json $dir/starter.json $build/$s/
}

part_build() {
  rm -rf $new; mkdir -p $new
  clone_warm $build/warm-target $work/target
  # Private copies of the source, because Cargo writes lock files. The crate takes the project's versions.
  local tree=$new/tree crate=offline/hn-h4-gh-pipelines
  mkdir $tree; cp -cR Cargo.toml Cargo.lock crates offline $tree/; cp Cargo.lock $tree/$crate/Cargo.lock
  (cd $tree && cargo build -q --release -p hn-build --features hn-build/airconv --bin hn-build)
  (cd $tree/$crate
    cargo build -q --release
    cargo clippy -q --all-targets -- -D warnings
    cargo test -q > $logs/tests.log 2>&1 || { cat $logs/tests.log; fail "tests" }
    cargo tree -e normal --prefix none --no-dedupe --format '{p}|{l}' | sort -u > $logs/crates.log)
  licences_ok $logs/crates.log || fail "a licence"
  ! grep -rnE '[0-9a-fA-F]{32}' $crate/src || fail "a shader's name is written in the list's source"
  pass "clippy without warnings, $(awk '/^test result: ok/ {n += $4} END {print n}' $logs/tests.log) tests, 0 GPL or LGPL"
  both make_game
}

if [[ $part != all ]]; then part_$part; exit; fi
before=$(reports)
{
  print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, macOS $(sysctl -n kern.osversion)"
  "$lock" --slot --max 3 --wait 3600 -- ${0:A} $build build
  rm -rf $new
  sleep 2
  crashes=$(comm -13 <(print -r -- "$before") <(reports) | our_reports)
  [[ -z $crashes ]] || fail "new crash reports: $crashes"
  pass "0 new crash reports"
  print "RESULT: PASS"
} 2>&1 | tee $logs/check.log
