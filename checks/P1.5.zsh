#!/bin/zsh
# Check for P1.5, the numbers (docs/plan.md 1.7 and M1). Exit 0 means everything below passed. Takes about 20 seconds.
# usage: checks/P1.5.zsh [TARGET_DIR]
# needs, in build/p1-5 of the main project folder (checked by checksum, never run or built into the app):
#   musl-1.2.3.tar.gz                     https://musl.libc.org/releases/musl-1.2.3.tar.gz
#   py/mpmath-1.3.0-py3-none-any.whl      from PyPI, BSD licence
# Today's app's answers, when the referee has recorded them (formats: crates/hn-math/examples/hn-math-check.rs):
#   HN_RECORDED_MATHS=DIR                 DIR/NAME.in and DIR/NAME.out for the 22 functions
#   HN_RECORDED_RECIPROCALS=DIR           the folder referee/code_compare/reciprocals.py describes
# Nothing here is expected to crash.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
stuff=$main/build/p1-5
target=${1:-$stuff/target}; target=${target:A}
export PATH="$HOME/.cargo/bin:$PATH" CARGO_NET_OFFLINE=true
cd $here
crate=crates/hn-math
ref=$here/$crate/tests/reference
manifest=(--locked --manifest-path $crate/Cargo.toml)
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
mkdir -p $target
tmp=$(mktemp -d $target/check.XXXXXX); trap 'rm -rf $tmp' EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), target $target"

# Runs functions side by side, each with its own log, and prints the logs in order.
together() {
  local part i; local -a pids bad
  for part in $@; do ( $part ) > $tmp/$part.log 2>&1 & pids+=($!); done
  for i in {1..$#}; do
    wait $pids[i] || bad+=($argv[i])
    cat $tmp/$argv[i].log
  done
  (( ! $#bad )) || fail "$bad"
}

tool=$target/release/examples/hn-math-check
wheel=$stuff/py/mpmath-1.3.0-py3-none-any.whl
print "7d5b0b6062521e4627e099e4c9dc8248d32a30285e959b7eecaa780cf8cfd4a4  $stuff/musl-1.2.3.tar.gz
a0b2b9fe80bbcd81a6647ff13108738cfb482d481d826cc0e02f5b35e5c88d2c  $wheel" | shasum -a 256 -c - || fail "a reference is missing or changed"
mkdir $tmp/musl $tmp/samples $tmp/ours $tmp/theirs $tmp/unfused $tmp/recording
tar xzf $stuff/musl-1.2.3.tar.gz -C $tmp/musl --strip-components 1

part_test() {
  step "tests, clippy, format"
  export CARGO_TARGET_DIR=$target/debug-only
  cargo test $manifest
  cargo clippy $manifest --all-targets -- -D warnings
  cargo fmt --manifest-path $crate/Cargo.toml --check
}
part_build() { CARGO_TARGET_DIR=$target cargo build $manifest --release --lib --example hn-math-check }
part_musl() { $ref/build-musl.zsh $tmp/musl $tmp/musl-answers }
part_unfused() { $ref/build-musl.zsh $tmp/musl $tmp/musl-unfused -ffp-contract=off -U__FP_FAST_FMA }
together part_test part_build part_musl part_unfused

part_maths() {
  step "22 functions: the same bits as musl's own C, compiled for Arm with clang's fused steps"
  $tool samples $tmp/samples
  $tmp/musl-answers $tmp/samples $tmp/theirs &
  $tmp/musl-unfused $tmp/samples $tmp/unfused &
  $tool answer $tmp/samples $tmp/ours
  wait
  $tool compare $tmp/samples $tmp/theirs
  step "the comparison notices the same C without fused steps, and one changed bit"
  local code=0
  $tool compare $tmp/samples $tmp/unfused > $tmp/unfused.log || code=$?
  tail -1 $tmp/unfused.log
  (( code == 1 )) || fail "unfused answers passed (exit $code)"
  python3 -I -c 'import sys; f = open(sys.argv[1], "r+b"); f.seek(8 * 50000); b = f.read(1)[0]; f.seek(8 * 50000); f.write(bytes([b ^ 1]))' $tmp/theirs/sinf.out
  code=0; $tool compare $tmp/samples $tmp/theirs > $tmp/planted.log || code=$?
  tail -1 $tmp/planted.log
  [[ $code == 1 && $(tail -1 $tmp/planted.log) == *", 1 differ" ]] || fail "the changed bit was not found"
  step "22 functions: distance from the true value (mpmath, 140 bits), special cases, signs"
  python3 -I $ref/accuracy.py $wheel $tmp/samples $tmp/ours
}
part_reciprocals() {
  step "rcpps and rsqrtps: every fraction, 4 exponents, both signs, special values"
  $tool reciprocals
}
part_table() {
  step "the table made from a recording: good and bad ones, in memory"
  $tool table-self-test
}
part_recording() {
  step "the same from files in the referee's layout"
  $tool made-up-recording $tmp/recording
  $tool table $tmp/recording $tmp/table.bin
  [[ -s $tmp/table.bin ]] || fail "no table written"
  print -n x >> $tmp/recording/rsqrt-samples.bin
  local code=0; $tool table $tmp/recording $tmp/no.bin || code=$?
  [[ $code == 2 && ! -e $tmp/no.bin ]] || fail "a changed recording was not refused (exit $code)"
}
together part_maths part_reciprocals part_table part_recording

step "today's app's answers"
if [[ -n ${HN_RECORDED_MATHS:-} ]]; then $tool compare $HN_RECORDED_MATHS $HN_RECORDED_MATHS || fail "not the same as today's app"
else print "maths: NOT CHECKED, no recording yet (R1.3)"; fi
if [[ -n ${HN_RECORDED_RECIPROCALS:-} ]]; then $tool table $HN_RECORDED_RECIPROCALS $stuff/reciprocals.bin || fail "no table from today's app"
else print "reciprocals: NOT CHECKED, no recording yet (R1.3)"; fi

step "halo3.dll imports exactly these from Windows' maths library"
halo3="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection/halo3/halo3.dll"
uv run -q --offline --no-project --with pefile python -I -c '
import sys, pefile
pe = pefile.PE(sys.argv[1], fast_load=True)
pe.parse_data_directories([pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_IMPORT"]])
for dll in pe.DIRECTORY_ENTRY_IMPORT:
    if dll.dll == b"api-ms-win-crt-math-l1-1-0.dll":
        print("\n".join(sorted(i.name.decode() for i in dll.imports)))' $halo3 > $tmp/imports
{ print _set_FMA3_enable; print -l $tmp/samples/*.in(:t:r) } | LC_ALL=C sort > $tmp/written
diff $tmp/imports $tmp/written || fail "another list"
print "$(wc -l < $tmp/imports | tr -d ' '): ${(f)$(<$tmp/imports)}"

step "our own arithmetic: no maths function of macOS or another crate"
nm -u $target/release/libhn_math.rlib 2>/dev/null | sort -u > $tmp/undefined
[[ -s $tmp/undefined ]] || fail "nm listed nothing"
! grep -E '^ *_(a?(sin|cos|tan)|atan2|exp|exp2|log|log2|log10|pow|fmod|fma|ldexp|scalbn|floor|ceil|sqrt|rint|trunc)f?$' $tmp/undefined || fail "calls macOS's maths"
cargo tree $manifest -e normal --prefix none --format '{p}|{l}' | sort -u | tee $tmp/tree
[[ $(cut -d' ' -f1 $tmp/tree | sort -u | tr '\n' ' ') == "hn-abi hn-math libc " ]] || fail "another crate in the app"
cargo tree $manifest -e normal,build,dev --target all --prefix none --format '{p}|{l}' | sort -u | while IFS='|' read -r package licence; do
  [[ $package == hn-* ]] && continue
  [[ $licence != *GPL* && $licence == *(MIT|Apache-2.0)* ]] || fail "$package: licence '$licence'"
  grep -qF "| \`${package%% *}\` |" NOTICES.md || fail "$package is not in NOTICES.md"
done
grep -q "Copyright © 2005-2020 Rich Felker" $crate/LICENSE-musl || fail "musl's notice is missing"

step "nothing of Halo 3 in shared code, and the C header compiles"
python3 -I tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"
print '#include "hn_math.h"' | xcrun clang -arch arm64 -std=gnu11 -Wall -Werror -fsyntax-only -Icrates/hn-abi/include -I$crate/include -xc -

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|musl|clang|rustc|cargo|python|uv|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P1.5 PASSED (what needs R1.3's recordings is marked NOT CHECKED above)"
