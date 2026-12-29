#!/bin/zsh
# Check for P2.4, window, pacing and frame log (docs/plan.md, M2). Exit 0 means everything below passed. About a minute.
# usage: checks/P2.4.zsh [TARGET_DIR]
# Opens NO window, so it may run while the player uses the Mac. The live part is a separate command, for when nobody is there:
#   TARGET_DIR/release/examples/hn-present-check --smoke-10s --out FILE.csv
# Nothing here is expected to crash: Metal's checks write to the log instead of stopping the program.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
target=${1:-$main/build/p2-4/target}; target=${target:A}
lock="$HOME/bin/build-lock.zsh"
# The whole check holds one build slot. HN_HAS_SLOT is for a caller that already holds one.
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  exec "$lock" --slot --max 3 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} $target
fi
export PATH="$HOME/.cargo/bin:$PATH" CARGO_NET_OFFLINE=true
cd $here
crate=crates/hn-present
manifest=(--locked --manifest-path $crate/Cargo.toml)
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
mkdir -p $target
tmp=$(mktemp -d $target/check.XXXXXX); trap 'rm -rf $tmp' EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), target $target"

metal_checks=(env MTL_DEBUG_LAYER=1 MTL_DEBUG_LAYER_ERROR_MODE=nslog MTL_DEBUG_LAYER_WARNING_MODE=nslog)
# Every line that is not on this list counts as a complaint, whatever its words.
harmless='^[0-9: .-]+hn[-_]present[^ ]* Metal (API|GPU) Validation Enabled$'
complaints() { grep -Ev "$harmless" $1 || true }

# Three parts that do not depend on each other run side by side, each cargo with its own target folder.
part_test() {
  step "tests, with Metal's checks on"
  $metal_checks env CARGO_TARGET_DIR=$target/test CARGO_BUILD_JOBS=5 cargo test $manifest
}
part_clippy() {
  step "clippy, format"
  CARGO_TARGET_DIR=$target/clippy CARGO_BUILD_JOBS=5 cargo clippy $manifest --all-targets -- -D warnings
  cargo fmt --manifest-path $crate/Cargo.toml --check
}
part_build() {
  step "the check program"
  CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=5 cargo build $manifest --release --lib --example hn-present-check
}
parts=(part_test part_clippy part_build); pids=()
for part in $parts; do ( $part ) > $tmp/$part.log 2>&1 & pids+=($!); done
bad=()
for i in {1..$#parts}; do
  wait $pids[i] || bad+=($parts[i])
  cat $tmp/$parts[i].log
done
(( ! $#bad )) || fail "$bad"
! grep -E '^[0-9]{4}-[0-9]{2}-[0-9]{2} ' $tmp/part_test.log | grep -Ev "$harmless" || fail "Metal complained during the tests"
print "tests passed: $(awk '/^test result: ok/ { n += $4 } END { print n }' $tmp/part_test.log)"

app=$target/release/examples/hn-present-check
step "60 pictures at 3840 x 2160 off screen, read back, with Metal's checks on"
print '2026-12-24 12:00:00.000 hn-present-check[1:2] -[MTLDebugBlitCommandEncoder x]:1: failed assertion' > $tmp/planted
[[ -n $(complaints $tmp/planted) ]] || fail "a complaint would not be noticed"
$metal_checks $app headless 60 $tmp/last.ppm > $tmp/out 2> $tmp/err || { cat $tmp/out $tmp/err; fail "the headless run" }
cat $tmp/out $tmp/err
grep -q 'Metal API Validation Enabled' $tmp/err || fail "Metal's checks were not on"
[[ -z $(complaints $tmp/err) ]] || fail "Metal complained: $(complaints $tmp/err)"
[[ $(grep -c '^off screen, .*: 60/60 different pictures at 3840 x 2160, numbers and colours right, 60 log lines' $tmp/out) == 2 ]] || fail "not 60 of 60, both ways"
[[ $(grep -c '^unattached layer, .*: 60 handed over, 60 drawn, ' $tmp/out) == 3 ]] || fail "not 60 of 60 in all three modes"
[[ $(stat -f %z $tmp/last.ppm) == $((3840 * 2160 * 3 + 17)) ]] || fail "the saved picture has the wrong size"

step "the same with the shader checks on as well"
$metal_checks env MTL_SHADER_VALIDATION=1 MTL_SHADER_VALIDATION_REPORT_TO_STDERR=1 $app headless 60 > $tmp/out 2> $tmp/err || { cat $tmp/out $tmp/err; fail "the headless run" }
cat $tmp/err
grep -q 'Metal GPU Validation Enabled' $tmp/err || fail "Metal's shader checks were not on"
[[ -z $(complaints $tmp/err) ]] || fail "Metal complained: $(complaints $tmp/err)"

step "the judge gives Step 0's 30 real runs the very answers of review 04r2"
step0=$main/build/step0-screen
runs=($step0/runs/*.csv)
(( $#runs == 30 )) || fail "$#runs runs instead of 30"
$app analyze $runs > $tmp/ours.txt
cmp $tmp/ours.txt $step0/validation/analyze-repaired.txt || fail "another answer"
print "30 runs, $(wc -l < $tmp/ours.txt | tr -d ' ') lines, no difference"
ours=($target/test/**/tmp/ours.csv(N))
(( $#ours == 1 )) || fail "the tests left $#ours files for Step 0's program"
if [[ -x $step0/target/release/step0-screen ]]; then
  $step0/target/release/step0-screen analyze $ours[1] > $tmp/theirs.txt || fail "Step 0's program refuses our log"
  $app analyze $ours[1] | cmp - $tmp/theirs.txt || fail "Step 0's program judges our log otherwise"
  print "Step 0's own program reads our log and says the same"
else print "NOT CHECKED: Step 0's own program is not there any more"; fi

step "exit codes, without a window"
expect() {
  local want=$1 code=0; shift
  $app "$@" > $tmp/out 2>&1 || code=$?
  [[ $code == $want ]] || { cat $tmp/out; fail "exit $code instead of $want: $*" }
}
sed 's/^# valid=yes$/# valid=no/' $runs[1] > $tmp/no.csv
expect 1 analyze $tmp/no.csv
expect 2
expect 2 headless 0
# None of these can open a window: wrong use is found before anything else happens.
expect 2 --smoke-10s
expect 2 --smoke-10s --out $tmp/x.csv --idle 0
expect 2 --smoke-10s --out $tmp/x.csv --mode fast
[[ ! -e $tmp/x.csv ]] || fail "a run took place"
print "1, 2 as they should be"

step "licences"
for features in normal normal,build,dev; do
  cargo tree $manifest -e $features --target all --prefix none --no-dedupe --format '{p}|{l}' | sort -u > $tmp/tree
  (( $(wc -l < $tmp/tree) > 5 )) || fail "cargo tree listed nothing"
  while IFS='|' read -r package licence; do
    package=${package% \(proc-macro\)}
    [[ -z $package || $package == hn-*"($here/"* ]] && continue
    [[ $licence != *GPL* ]] || fail "$package is GPL or LGPL"
    ok=
    for one in ${(s: OR :)licence}; do [[ $one == (MIT|Apache-2.0|BSD-2-Clause|BSD-3-Clause|Zlib) ]] && ok=1; done
    [[ -n $ok ]] || fail "$package: licence '$licence' is not on the list"
    [[ $features == normal ]] || continue
    grep -qF "| \`${package%% *}\` |" NOTICES.md && noted= || noted=" (NOTICES.md: for the integrator)"
    print -r -- "  $package: $licence$noted"
  done < $tmp/tree
done

step "arm64, macOS's own libraries only"
[[ $(lipo -archs $app) == arm64 ]] || fail "not arm64 only"
otool -L $app
! otool -L $app | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' || fail "a library that is not macOS's own"
no_network $app || fail "a way to the network"

step "nothing of Halo 3 in shared code; no shader text compiled by the library"
python3 -I tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"
! grep -rn 'newLibraryWithSource' $crate/src || fail "the library compiles shader text"

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn[-_]present|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P2.4 PASSED off screen. NOT CHECKED: the live window (--smoke-10s, then 3 x 25 s), which needs the player to be away"
