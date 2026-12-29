#!/bin/zsh
# Check for Track 4A-3: every pipeline of ODST's 11 maps in one Metal 4 archive. Exit 0: all passed. Runs no game.
# usage: checks/ODST-FULL-ARCHIVE.zsh
# needs: build/step0-shaders (airconv, LLVM 15), build/odst-reach/{texts,compiled}, build/odst/pipelines.json, build/warm-target
# leaves: build/odst-archive (pipelines.json, odst.package, archive, SHA256SUMS) and build/odst-full/logs
# Nothing here is expected to crash: Metal gets no file whose SHA-256 was not confirmed, and no window is opened.
set -eu -o pipefail
zmodload zsh/datetime
here=${0:A:h:h}
source $here/checks/lib/common.zsh
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
# HN_BUILD: another build folder with the same contents, for work beside others.
B=${HN_BUILD:-$main/build}; B=${B:A}; work=$B/odst-full logs=$B/odst-full/logs new=$B/odst-full/new
out=$B/odst-archive
game="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
lock="$HOME/bin/build-lock.zsh"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$work/target CARGO_NET_OFFLINE=true
source $here/offline/hn-build/airconv/env.zsh $B
release=$CARGO_TARGET_DIR/release
list=$release/hn-odst-reach-pipelines build=$release/hn-build stage=$release/examples/stage
fresh=$here/tools/step0-shaders/fresh-app.sh blocked=$here/tools/step0-shaders/no-compile.sb
app_version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' $here/Cargo.toml)
total=6954
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
compiles() { sed -n 's/^compiles: //p' $logs/$1.compiler.txt }

part_build() {
  local begin=$EPOCHREALTIME
  rm -rf $new $work/src; mkdir -p $new $work/src
  clone_warm $B/warm-target $CARGO_TARGET_DIR
  # A private copy of the working tree, so cargo never writes the root Cargo.lock.
  copy_worktree $here $work/src
  (cd $work/src && cargo build -q --release -p hn-build -p hn-metal --features hn-build/airconv --bin hn-build --example stage)
  (cd $work/src/offline/hn-odst-reach-pipelines && cargo build -q --release)
  printf 'tools built in %.0f s\n' $(( EPOCHREALTIME - begin ))

  # The list is made anew from the maps (it also gives the shaders' bytes) and must equal build/odst/pipelines.json.
  $list odst "$game/halo3odst/maps" $B/odst-reach/texts $B/odst-reach/compiled $new/list > $logs/list.log
  cmp $new/list/pipelines.json $B/odst/pipelines.json || fail "build/odst/pipelines.json is not what the maps give"
  python3 -I - $B/odst/pipelines.json $total <<'P' || fail "the list"
import json, sys
d = json.load(open(sys.argv[1]))
assert d["engine"] == "halo3odst"
assert (len(d["pipelines"]), len(d["maps"]), len(d["startup_texts"])) == (int(sys.argv[2]), 11, 4)
assert not d.get("waiting_for_converter")
P
  pass "list: $total pipelines, 11 maps, 4 startup texts, equal to build/odst/pipelines.json"

  begin=$EPOCHREALTIME
  $build convert $new/list/pipelines.json $new/list/shaders.pack $new/odst.package $new/metallibs > $logs/convert.log 2>&1 ||
    fail "$(<$logs/convert.log)"
  grep -q "^$total of $total pipelines .* all accepted by metal-validate and metal-objdump" $logs/convert.log || fail "$(<$logs/convert.log)"
  printf 'convert %.1f s\n' $(( EPOCHREALTIME - begin )) | tee $logs/times.log
  pass "$(<$logs/convert.log)"

  local next=$out.new
  rm -rf $next; mkdir $next
  cp $B/odst/pipelines.json $next/
  mv $new/odst.package $next/
  begin=$EPOCHREALTIME
  $build archive $next/odst.package $next/archive $app_version > $logs/archive.log 2>&1 || fail "$(<$logs/archive.log)"
  grep -q "^built $total of $total pipelines" $logs/archive.log || fail "$(<$logs/archive.log)"
  printf 'archive %.1f s\n' $(( EPOCHREALTIME - begin )) | tee -a $logs/times.log
  (cd $next && shasum -a 256 pipelines.json odst.package archive/* > SHA256SUMS)
  # The texts the engine compiles at its start lie beside the archive, under their own seal.
  if [[ -f $out/startup.texts ]]; then cp $out/startup.texts $next/; fi
  # The old folder goes only when the new one is whole.
  if [[ -d $out ]]; then mv $out $out.old; fi
  mv $next $out
  rm -rf $out.old
  (cd $out && shasum -s -a 256 -c SHA256SUMS) || fail "the finished folder does not confirm"
  pass "$(sed 's/: .*//' $logs/archive.log)"
}

# New apps, never run before, that reach neither the compiler nor Metal's caches.
part_load() {
  local tmp=$work/load a i
  rm -rf $tmp; mkdir -p $tmp
  {
    a=$($fresh make $tmp $stage)
    $fresh run $a $logs/load $blocked load $out/odst.package $out/archive $app_version || fail "loading: $(head -c 2000 $logs/load.log)"
    grep -qx 'checksum confirmed' $logs/load.log && grep -q "^loaded $total of $total pipelines" $logs/load.log || fail "$(<$logs/load.log)"
    [[ $(compiles load) == 0 ]] || fail "$(compiles load) compiles"
    pass "new app, compiler and Metal caches blocked: $(grep '^loaded' $logs/load.log), 0 missing, 0 compiles"
    : > $logs/load-times.log
    for i in 1 2 3; do
      a=$($fresh make $tmp $stage)
      sandbox-exec -f $blocked $a/Contents/MacOS/probe load $out/odst.package $out/archive $app_version |
        grep '^loaded' >> $logs/load-times.log
    done
    cat $logs/load-times.log
    # The counter has to count: an app that does compile, with the 391 of P1.6.
    a=$($fresh make $tmp $stage)
    $fresh run $a $logs/control - prepare $B/p1-6/pipelines/halo3-captured.package $tmp/control odst-full || fail "control"
    (( $(compiles control) >= 391 )) || fail "the counter saw only $(compiles control) compiles"
    pass "control: the same counter sees $(compiles control) compiles when an app does compile"
    # A changed COPY. It gets as far as the checksum and not as far as Metal.
    cp -cR $out/archive $tmp/damaged
    python3 -I - $tmp/damaged/pipelines-*.mtl4archive <<'P'
import sys
with open(sys.argv[1], "r+b") as f:
    size = f.seek(0, 2)
    f.seek(size // 2); b = f.read(1)
    f.seek(size // 2); f.write(bytes([b[0] ^ 1]))
P
    a=$($fresh make $tmp $stage)
    local code=0
    $fresh run $a $logs/damaged $blocked load $out/odst.package $tmp/damaged $app_version || code=$?
    [[ $code == 2 ]] && grep -q 'not opened' $logs/damaged.log && ! grep -q 'checksum confirmed' $logs/damaged.log ||
      fail "damaged copy: exit $code, $(<$logs/damaged.log)"
    pass "a copy with one byte changed: refused by its SHA-256, not opened"
  } always {
    # Only the apps that this run made, by their exact names, and their Metal caches.
    for a in $tmp/apps/local.halonative.*.app(N); do rm -rf "$(getconf DARWIN_USER_CACHE_DIR)${a:t:r}"; done
    rm -rf $tmp
  }
}

if [[ ${1:-} == part ]]; then part_$2; exit; fi
(( $(df -g $B | awk 'NR==2 {print $4}') > 100 )) || fail "less than 100 GB free"
mkdir -p $logs
before=$(reports)
print "commit $(git -C $here rev-parse HEAD), $(git -C $here status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), macOS $(sysctl -n kern.osversion)"
"$lock" --slot --max 3 --wait 3600 -- ${0:A} part build
# Right-or-wrong load check: never takes the whole Mac, so its load times are not a timing result.
print "load times taken beside other builds (--slot): not a timing result"
"$lock" --slot --max 3 --wait 3600 -- ${0:A} part load
rm -rf $new $work/src
sleep 2
crashes=$(comm -13 <(print -r -- "$before") <(reports) | our_reports)
[[ -z $crashes ]] || fail "new crash reports: $crashes"
pass "0 new crash reports"
print "archive: $(stat -f '%z bytes, %N' $out/archive/*.mtl4archive)"
print "package: $(stat -f '%z bytes' $out/odst.package)"
print "RESULT: PASS"
