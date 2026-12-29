#!/bin/zsh
# Check for P2.7: every pipeline of the 38 Halo 3 maps in Metal 4 archives (docs/plan.md, M2). Exit 0: all passed.
# usage: checks/P2.7.zsh [WORK_DIR]
# needs: build/step0-shaders (airconv, LLVM 15, the four texts), build/step0-reference (maps, captures), build/p1-6
# leaves: build/halo3-archive (manifest.json and shard-NN, which the app loads, startup.texts, and the whole list with its
#         package, for `contains`) and WORK_DIR/logs
#
# The list and the package are made anew every time. The archive takes a minute, because Metal gets one pipeline after
# another (docs/tried.md), so it is built only if the finished one is not for exactly this package, macOS and app version.
# Nothing here is expected to crash. Metal never gets a file whose SHA-256 was not confirmed, and no window is opened.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
zmodload zsh/datetime
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
# HN_BUILD: another build folder with the same contents, for work beside others.
B=${HN_BUILD:-$main/build}; B=${B:A}
work=${1:-$B/p2-7}; work=${work:A}
part=${2:-all}
out=$B/halo3-archive logs=$work/logs new=$work/new
lock="$HOME/bin/build-lock.zsh"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$work/target CARGO_NET_OFFLINE=true
source $here/offline/hn-build/airconv/env.zsh $B
release=$work/target/release
stage=$release/examples/stage build=$release/hn-build list=$release/hn-pipelines
fresh=$here/tools/step0-shaders/fresh-app.sh blocked=$here/tools/step0-shaders/no-compile.sb
reference=$B/step0-reference captures=$B/step0-reference/captures
maps="$reference/Library/Halo The Master Chief Collection/halo3/maps"
cd $here
app_version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
mkdir -p $logs

# What the finished folder was built for, and that each of its files is still the one that was built.
finished() {
  [[ -f $out/SHA256SUMS && -f $out/manifest.json ]] || return 1
  (cd $out && shasum -s -a 256 -c SHA256SUMS) || return 1
  cmp -s $new/halo3.package $out/halo3.package || return 1
  local s
  for s in $out/shard-??/archive/stamp; do
    grep -qx "os $(sysctl -n kern.osversion)" $s && grep -qx "app $app_version" $s || return 1
  done
}

make_archive() {
  $list build $maps $captures $new/pipelines.json $B/p1-6/texts $new/shaders.pack > $logs/list.log
  local total=$(sed -n 's/^TOTAL \([0-9]*\) .*/\1/p' $logs/list.log)
  ! grep -q '^MISSING' $logs/list.log || fail "a shader without bytes"
  $build convert $new/pipelines.json $new/shaders.pack $new/halo3.package $new/metallibs > $logs/convert.log 2>&1 ||
    fail "$(<$logs/convert.log)"
  grep -q "^$total of $total pipelines .* all accepted by metal-validate and metal-objdump" $logs/convert.log || fail "convert"
  pass "$(<$logs/convert.log)"
  if finished; then
    pass "the finished archive is for exactly this package, macOS and app version: not built again"
    return
  fi
  local texts=(ps_5_0-a7f9dd8add89 ps_5_0-a2965d732bce ps_5_0-f66d8c76de66 vs_5_0-9a7807f30985)
  local next=$out.new
  rm -rf $next; mkdir $next
  # One archive does not hold them all any more (docs/tried.md): as many of the same size as it takes, 10,000 at most.
  python3 -I - $new/pipelines.json $next <<'P'
import json, pathlib, sys
whole, out = json.loads(pathlib.Path(sys.argv[1]).read_text()), pathlib.Path(sys.argv[2])
items = whole["pipelines"]
count = -(-len(items) // 10000)
size = -(-len(items) // count)
for n in range(count):
    folder = out / f"shard-{n:02}"
    folder.mkdir()
    part = whole | {"pipelines": items[n * size : (n + 1) * size]}
    (folder / "pipelines.json").write_text(json.dumps(part, separators=(",", ":")))
P
  cp $new/pipelines.json $new/halo3.package $next/
  $build texts $B/step0-shaders/hlsl $B/p1-6/texts $next/startup.texts $texts > $logs/texts.log
  local dir n sum=0
  for dir in $next/shard-??; do
    n=$(jq '.pipelines|length' $dir/pipelines.json) sum=$((sum + n))
    $build convert $dir/pipelines.json $new/shaders.pack $dir/halo3.package $new/metallibs-${dir:t} > $logs/convert-${dir:t}.log 2>&1 ||
      fail "$(<$logs/convert-${dir:t}.log)"
    $build contains $dir/halo3.package $dir/pipelines.json > /dev/null || fail "${dir:t}: not its list"
    $build archive $dir/halo3.package $dir/archive $app_version > $logs/archive-${dir:t}.log 2>&1 || fail "$(<$logs/archive-${dir:t}.log)"
    grep -q "^built $n of $n pipelines" $logs/archive-${dir:t}.log || fail "$(<$logs/archive-${dir:t}.log)"
  done
  (( sum == total )) || fail "$sum pipelines in the shards, $total in the list"
  python3 -I offline/hn-h4-gh-pipelines/more_shards.py manifest $next halo3 $app_version $(sysctl -n kern.osversion)
  (cd $next && shasum -a 256 *.json halo3.package startup.texts shard-??/*.* shard-??/archive/* > SHA256SUMS)
  # The old folder goes only when the new one is whole.
  if [[ -d $out ]]; then mv $out $out.old; fi
  mv $next $out
  rm -rf $out.old
  finished || fail "the finished folder does not confirm"
  pass "$(cat $logs/archive-shard-??.log)"
}

captured() {
  $list check $1 $captures > $logs/captured.log || fail "$(tail -3 $logs/captured.log)"
  grep -q '^391 of 391 captured pipelines are in the list' $logs/captured.log || fail "not 391 in the list"
  $build captures $captures $new/captured.json $new/captured.pack > /dev/null
  $build contains $out/halo3.package $new/captured.json > $logs/contains.log 2>&1 || fail "$(<$logs/contains.log)"
  grep -q '^391 of 391' $logs/contains.log || fail "not 391 in the package"
  pass "captured pipelines: $(<$logs/contains.log), and in the list with the same state"
}

code() {
  cargo fmt --check -p hn-build -p hn-pipelines
  cargo clippy -q --locked --all-targets -p hn-build -p hn-pipelines --features hn-build/airconv -- -D warnings
  cargo test -q --release --locked -p hn-build -p hn-pipelines -p hn-shaders -p hn-metal --features hn-build/airconv \
    > $logs/tests.log 2>&1 || { cat $logs/tests.log; fail "tests" }
  ! grep -rnE '[0-9a-fA-F]{32}' offline/hn-pipelines/src || fail "a shader's name is written in the list's source"
  otool -L $stage | tail -n +2 | grep -v '^	/System/Library/\|^	/usr/lib/' && fail "the runtime links something that is not Apple's"
  nm $stage 2>/dev/null | grep -qi 'airconv\|LLVMContext\|dxbc_parser' && fail "airconv or LLVM is in the runtime"
  local crates=$(cargo tree --locked -p hn-metal -p hn-shaders -e normal --prefix none --no-dedupe --format '{p}|{l}' | sort -u)
  ! print -r -- $crates | grep 'GPL' || fail "GPL or LGPL in the runtime"
  ! print -r -- $crates | grep -v '^hn-' | grep '|$' || fail "a runtime crate without a licence"
  pass "clippy without warnings, $(awk '/^test result: ok/ {n += $4} END {print n}' $logs/tests.log) tests; runtime: $(print -r -- $crates | grep -c .) crates, 0 GPL or LGPL, only macOS libraries, no airconv or LLVM"
}

part_build() {
  rm -rf $new; mkdir -p $new
  cargo build -q --release --locked -p hn-pipelines -p hn-build -p hn-metal --features hn-build/airconv \
    --bin hn-pipelines --bin hn-build --example stage
  # They do not depend on each other. Cargo's own work stays in one part, because it locks its folder.
  ( code ) > $new/code.txt 2>&1 & local one=$!
  ( make_archive ) > $new/archive.txt 2>&1 & local two=$!
  local bad=()
  wait $one || bad+=(code); cat $new/code.txt
  wait $two || bad+=(archive); cat $new/archive.txt
  (( ! $#bad )) || fail "$bad"
  captured $out/pipelines.json
  # A changed COPY. It gets as far as the checksum and not as far as Metal.
  cp -cR $out/shard-00/archive $new/damaged
  python3 -I - $new/damaged/pipelines-*.mtl4archive <<'P'
import sys
with open(sys.argv[1], "r+b") as f:
    size = f.seek(0, 2)
    f.seek(size // 2); b = f.read(1)
    f.seek(size // 2); f.write(bytes([b[0] ^ 1]))
P
  local code=0; $stage load $out/shard-00/halo3.package $new/damaged $app_version > $logs/damaged.log 2>&1 || code=$?
  [[ $code == 2 ]] && grep -q 'not opened' $logs/damaged.log && ! grep -q 'checksum confirmed' $logs/damaged.log ||
    fail "damaged copy: exit $code, $(<$logs/damaged.log)"
  pass "a copy with one byte changed: refused by its SHA-256, not opened"
}

compiles() { sed -n 's/^compiles: //p' $logs/$1.compiler.txt }

# New apps, never run before, that reach neither the compiler nor Metal's caches.
part_load() {
  local tmp=$new/load total a i begin wall dir
  mkdir -p $tmp
  {
    for dir in $out/shard-??; do
      total=$(jq '.pipelines|length' $dir/pipelines.json)
      a=$($fresh make $tmp $stage)
      $fresh run $a $logs/load $blocked load $dir/halo3.package $dir/archive $app_version || fail "loading: $(head -c 2000 $logs/load.log)"
      grep -qx 'checksum confirmed' $logs/load.log && grep -q "^loaded $total of $total pipelines" $logs/load.log || fail "$(<$logs/load.log)"
      [[ $(compiles load) == 0 ]] || fail "$(compiles load) compiles"
      pass "${dir:t}: new app, compiler and Metal caches blocked: $(grep '^loaded' $logs/load.log), 0 missing, 0 compiles"
    done
    : > $logs/load-times.log
    for i in 1 2 3; do
      a=$($fresh make $tmp $stage)
      begin=$EPOCHREALTIME
      sandbox-exec -f $blocked $a/Contents/MacOS/probe load $out/shard-00/halo3.package $out/shard-00/archive $app_version > $tmp/$i.log
      wall=$(( (EPOCHREALTIME - begin) * 1000 ))
      printf '%s; whole program %.0f ms\n' "$(grep '^loaded' $tmp/$i.log)" $wall >> $logs/load-times.log
    done
    cat $logs/load-times.log
    # The counter has to count: an app that does compile, with the 391 of P1.6.
    a=$($fresh make $tmp $stage)
    $fresh run $a $logs/control - prepare $B/p1-6/pipelines/halo3-captured.package $tmp/control p2.7 || fail "control"
    (( $(compiles control) >= 391 )) || fail "the counter saw only $(compiles control) compiles"
    pass "control: the same counter sees $(compiles control) compiles when an app does compile"
  } always {
    # Only the apps that this run made, by their exact names, and their Metal caches.
    for a in $tmp/apps/local.halonative.*.app(N); do rm -rf "$(getconf DARWIN_USER_CACHE_DIR)${a:t:r}"; done
    rm -rf $tmp
  }
}

if [[ $part != all ]]; then part_$part; exit; fi
before=$(reports)
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), macOS $(sysctl -n kern.osversion)"
"$lock" --slot --max 3 --wait 3600 -- ${0:A} $work build
# Right-or-wrong load check: never takes the whole Mac, so its load times are not a timing result.
print "load times taken beside other builds (--slot): not a timing result"
"$lock" --slot --max 3 --wait 3600 -- ${0:A} $work load
rm -rf $new
sleep 2
crashes=$(comm -13 <(print -r -- "$before") <(reports) | our_reports)
[[ -z $crashes ]] || fail "new crash reports: $crashes"
pass "0 new crash reports"
print "archive: $(stat -f '%z bytes, %N' $out/shard-??/archive/*.mtl4archive)"
print "RESULT: PASS"
