#!/bin/zsh
# Check for P1.6: shaders, the Metal 4 archive and the warm-up (docs/plan.md, M1). Exit 0 means everything below passed.
# usage: checks/P1.6.zsh [WORK_DIR]
# needs: build/step0-shaders (airconv, LLVM 15, the four texts), build/step0-reference (captures), build/p1-6/texts
# leaves: WORK_DIR/pipelines (package, archive, text table) and WORK_DIR/logs
#
# Nothing here is expected to crash. A damaged archive is only ever given to the code that compares checksums. The compiler
# is blocked only for loading complete pipelines, and for the warm-up of an app whose last open launch compiled nothing.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
work=${1:-$main/build/p1-6}; work=${work:A}
lock="$HOME/bin/build-lock.zsh"
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  exec "$lock" --slot --max 2 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} $work
fi
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$work/target CARGO_NET_OFFLINE=true
source $here/offline/hn-build/airconv/env.zsh $main/build
cd $here
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
before=$(reports)
tmp=$(mktemp -d) logs=$work/logs out=$work/pipelines
mkdir -p $logs $out
caches=$(getconf DARWIN_USER_CACHE_DIR)
clean() {
  # Only the apps that this run made, by their exact names, and their Metal caches.
  for app in $tmp/apps/local.halonative.*.app(N); do rm -rf $caches${app:t:r}; done
  rm -rf $tmp
}
trap clean EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), macOS $(sysctl -n kern.osversion)"

crates=(crates/hn-shaders crates/hn-metal offline/hn-build)
for c in $crates; do cargo fmt --check --manifest-path $c/Cargo.toml; done
for c in $crates; do cargo clippy -q --release --all-targets --manifest-path $c/Cargo.toml --locked -- -D warnings; done
# Each by itself: behind a loop's "||" only its last round would count.
: > $logs/tests.log
for c in $crates; do
  cargo test -q --release --manifest-path $c/Cargo.toml --locked >> $logs/tests.log 2>&1 || { cat $logs/tests.log; fail "tests of $c" }
done
cargo build -q --release --locked --manifest-path crates/hn-metal/Cargo.toml --example stage
cargo build -q --release --locked --manifest-path offline/hn-build/Cargo.toml
pass "clippy without warnings, $(grep -h '^test result: ok' $logs/tests.log | awk '{n += $4} END {print n}') tests (D3DReflect answers and input signatures included)"
stage=$work/target/release/examples/stage build=$work/target/release/hn-build
fresh=$here/tools/step0-shaders/fresh-app.sh blocked=$here/tools/step0-shaders/no-compile.sb
package=$out/halo3-captured.package

# What ships: Apple's libraries only, no copyleft, and the compiler in one file only.
otool -L $stage | tail -n +2 | grep -v '^	/System/Library/\|^	/usr/lib/' && fail "the runtime links something that is not Apple's"
nm $stage 2>/dev/null | grep -qi 'airconv\|LLVMContext\|dxbc_parser' && fail "airconv or LLVM is in the runtime"
for c in crates/hn-shaders crates/hn-metal; do cargo metadata --format-version 1 --locked --manifest-path $c/Cargo.toml; done > $tmp/crates.json
python3 -I - $tmp/crates.json <<'P'
import json, sys
all = {p["name"]: p["license"] for l in open(sys.argv[1]) for p in json.loads(l)["packages"]}
bad = {n: l for n, l in all.items() if (l is None and not n.startswith("hn-")) or "GPL" in (l or "")}
print(f"     {len(all)} runtime crates, GPL/LGPL or no licence: {bad or 'none'}")
sys.exit(bool(bad))
P
[[ "$(grep -rl 'MTL4Compiler' crates/hn-metal/src crates/hn-shaders/src)" == crates/hn-metal/src/prepare.rs ]] || fail "a compiler outside prepare.rs"
pass "runtime: only macOS libraries, no airconv, LLVM, GPL or LGPL; the compiler is only in prepare.rs"

# The captured pipelines, converted; then one whole archive and one with three left out.
$build captures $main/build/step0-reference/captures $out/pipelines.json $out/captured.pack
$build convert $out/pipelines.json $out/captured.pack $package $tmp/metallibs
$build archive $package $out/archive p1.6
left=p010,p200,p390
$build archive $package $tmp/left-out p1.6 --leave-out $left

app() { $fresh make $tmp $stage }
compiles() { sed -n 's/^compiles: //p' $logs/$1.compiler.txt }
# label, app, sandbox, wanted exit code, then the program's arguments
launch() {
  local label=$1 a=$2 box=$3 want=$4 code=0; shift 4
  $fresh run $a $logs/$label $box "$@" || code=$?
  [[ $code == $want ]] || { cat $logs/$label.log; fail "$label: exit $code, not $want" }
}
names() { python3 -I -c 'import re, sys; print(",".join(re.findall(r"^\s*(p\d{3}) \(", open(sys.argv[1], errors="replace").read(), re.M)))' $1 }

part_load() {
  launch load $(app) $blocked 0 load $package $out/archive p1.6
  grep -q '^loaded 391 of 391' $logs/load.log && [[ $(compiles load) == 0 ]] || fail "loading: $(<$logs/load.log), $(compiles load) compiles"
  pass "new app, compiler and Metal caches blocked: $(grep '^loaded' $logs/load.log), 0 compiles"
}
part_control() { # The counter has to count: the prepare step does compile.
  launch control $(app) - 0 prepare $package $tmp/control p1.6
  (( $(compiles control) >= 391 )) || fail "only $(compiles control) compiles seen in the control"
  pass "control: the same counter sees $(compiles control) compiles when an app does compile"
}
part_left_out() {
  launch left-out $(app) $blocked 71 load $package $tmp/left-out p1.6
  [[ $(names $logs/left-out.log) == $left && $(compiles left-out) == 0 ]] || fail "left out: named $(names $logs/left-out.log)"
  pass "3 left out on purpose: exit 71, exactly $left named, 0 compiles"
}
part_warm_up() {
  local a=$(app) n
  launch warm-up-1 $a - 0 warm-up $package
  launch warm-up-2 $a - 0 warm-up $package
  [[ $(compiles warm-up-2) == 0 ]] || fail "warm-up: the second launch compiled $(compiles warm-up-2); the blocked launch was not started"
  grep -v 'com\\.apple\\.metal(fe)' $blocked > $tmp/no-compiler.sb # This app's own Metal cache stays readable.
  launch warm-up-3 $a $tmp/no-compiler.sb 0 warm-up $package
  [[ $(compiles warm-up-3) == 0 ]] || fail "warm-up: the third launch compiled"
  pass "warm-up: launch 1 $(compiles warm-up-1) compiles, launch 2 0, launch 3 with the compiler blocked 0 ($(<$logs/warm-up-3.log))"
  launch passes $a - 0 passes $package
  [[ $(compiles passes) == 0 ]] || fail "render passes of other sizes: $(compiles passes) compiles"
  pass "render passes with sizes, levels, slices and uses that the warm-up does not have: 0 compiles"
}
part_damaged() { # A changed COPY, which never gets as far as Metal.
  cp -cR $out/archive $tmp/damaged
  python3 -I - $tmp/damaged/pipelines-*.mtl4archive <<'P'
import sys
with open(sys.argv[1], "r+b") as f:
    size = f.seek(0, 2)
    f.seek(size // 2); b = f.read(1)
    f.seek(size // 2); f.write(bytes([b[0] ^ 1]))
P
  local code=0; $stage load $package $tmp/damaged p1.6 > $logs/damaged.log 2>&1 || code=$?
  [[ $code == 2 ]] && grep -q 'not opened' $logs/damaged.log && ! grep -q 'checksum confirmed' $logs/damaged.log || fail "damaged copy: exit $code, $(<$logs/damaged.log)"
  pass "a copy with one byte changed: refused by its SHA-256, not opened"
}
part_new_macos() {
  local d=$tmp/start a=$(app)
  cp -cR $out/archive $d
  launch start-1 $a - 0 start $package $d p1.6
  python3 -I - $d/stamp <<'P'
import hashlib, re, sys
text = open(sys.argv[1]).read()
body = re.sub(r"^os .*$", "os 1A1", text[: text.index("end ")], flags=re.M)
open(sys.argv[1], "w").write(body + f"end {hashlib.sha256(body.encode()).hexdigest()}\n")
P
  launch start-2 $a - 0 start $package $d p1.6
  launch start-3 $a - 0 start $package $d p1.6
  local all="$(grep -h '^rebuilds' $logs/start-{1,2,3}.log | tr '\n' ' ')"
  [[ $all == "rebuilds: 0 rebuilds: 1 rebuilds: 0 " ]] && grep -q "macOS changed from 1A1 to $(sysctl -n kern.osversion)" $logs/start-2.log &&
    grep -q '^prepared 391' $logs/start-2.log || fail "saved macOS build changed: $all"
  pass "saved macOS build number changed: $(grep Preparing $logs/start-2.log); 0, 1 and 0 rebuilds on three launches"
}
part_stops() {
  local code=0
  $stage pass $package listed > $logs/pass-listed.log 2>&1 || fail "a listed pass shape is refused"
  $stage pass $package unlisted > $logs/pass-unlisted.log 2>&1 || code=$?
  [[ $code == 71 ]] && ! grep -q '^allowed' $logs/pass-unlisted.log || fail "unlisted pass: exit $code"
  pass "a pass shape that is not on the list: exit 71, no Metal device made"
  code=0; $stage tessellation > $logs/tessellation.log 2>&1 || code=$?
  [[ $code == 70 ]] || fail "hull shader: exit $code"
  pass "a pipeline with hull and domain shaders: exit 70 ($(tail -1 $logs/tessellation.log))"
}
part_texts() {
  local hlsl=$main/build/step0-shaders/hlsl code=0 n
  local texts=(ps_5_0-a7f9dd8add89 ps_5_0-a2965d732bce ps_5_0-f66d8c76de66 vs_5_0-9a7807f30985)
  $build texts $hlsl $work/texts $out/startup.texts $texts > $logs/texts.log
  for n in $texts; do
    $stage text $out/startup.texts $hlsl/$n.hlsl ${n%%-*} >> $logs/texts.log 2>&1 || fail "text $n: $(<$logs/texts.log)"
  done
  (cat $hlsl/$texts[1].hlsl; print) > $tmp/unknown.hlsl
  $stage text $out/startup.texts $tmp/unknown.hlsl ps_5_0 > $logs/text-unknown.log 2>&1 || code=$?
  [[ $code == 70 ]] || fail "unknown text: exit $code"
  pass "the 4 startup texts are found; the first with one more line end: exit 70"
}
# They do not depend on each other, so they run side by side.
parts=(load control left_out warm_up damaged new_macos stops texts); pids=()
for p in $parts; do ( part_$p ) > $tmp/$p.txt 2>&1 & pids+=($!); done
bad=()
for i in {1..$#parts}; do wait $pids[i] || bad+=($parts[i]); cat $tmp/$parts[i].txt; done
sleep 2
new=$(comm -13 <(print -r -- "$before") <(reports) | our_reports)
[[ -z $new ]] || { print "new crash reports: $new"; bad+=(crashes) }
(( ! $#bad )) || fail "$bad"
pass "0 new crash reports"
print "archive: $(ls $out/archive/*.mtl4archive)"
print "RESULT: PASS"
