#!/bin/zsh
# Check for P1.0, the skeleton (docs/plan.md, M1). Exit 0 means everything below passed.
# usage: checks/P1.0.zsh [TARGET_DIR]      needs: build/toolchain in the main project folder
# Nothing here is expected to crash: every stop it asks for is a plain exit.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
target=${1:-$main/build/p1-0/target}; target=${target:A}
lock="$HOME/bin/build-lock.zsh"
# The whole check holds one build slot. HN_HAS_SLOT is for a caller that already holds one.
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  exec "$lock" --slot --max 2 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} $target
fi

export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$target CARGO_NET_OFFLINE=true
unset HN_HOOKS_LIB
cd $here
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
tmp=$(mktemp -d); trap 'rm -rf $tmp' EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), target $target"

# Three parts that do not depend on each other run side by side, each cargo with its own target folder.
part_build() {
  step "build, test, clippy"
  cargo build --release --locked
  cargo test --locked
  # Pipeline descriptions as files: only the offline tools turn this feature on.
  cargo test --locked -p hn-abi --features serde --test hn_pipeline_files
  cargo clippy --all-targets --all-features --locked -- -D warnings
}
part_other_hooks() {
  step "the app again, with another hook library"
  export CARGO_BUILD_JOBS=4
  CARGO_TARGET_DIR=$target/other-hooks cargo build --release --locked --manifest-path checks/P1.0-hooks/Cargo.toml
  HN_HOOKS_LIB=$target/other-hooks/release/libp1_0_hooks.a CARGO_TARGET_DIR=$target/other-app \
    cargo build --release --locked -p hn-app --no-default-features
}
part_tools() {
  step "Windows test-program tools"
  tools=$main/build/toolchain/bin
  $tools/lld-link --version
  # llvm-dlltool has no version of its own: it prints its help and exits 1. llvm-ar is the same program.
  $tools/llvm-dlltool --version > $tmp/dlltool 2>&1 || true
  grep -m1 'OVERVIEW: llvm-dlltool' $tmp/dlltool
  $tools/llvm-ar --version | grep version
  # So it also has to do its job: an import library, and a small DLL linked against it.
  print 'LIBRARY KERNEL32.dll\nEXPORTS\nGetTickCount' > $tmp/k.def
  print '__declspec(dllimport) unsigned GetTickCount(void); __declspec(dllexport) unsigned now(void) { return GetTickCount(); }' > $tmp/t.c
  xcrun clang --target=x86_64-pc-windows-msvc -O2 -c $tmp/t.c -o $tmp/t.obj
  $tools/llvm-dlltool -m i386:x86-64 -d $tmp/k.def -l $tmp/k.lib
  $tools/lld-link /nologo /dll /noentry /out:$tmp/t.dll $tmp/t.obj $tmp/k.lib
  $tools/llvm-readobj --coff-imports $tmp/t.dll | grep 'Symbol: GetTickCount'
}
parts=(part_build part_other_hooks part_tools); pids=()
for part in $parts; do ( $part ) > $tmp/$part.log 2>&1 & pids+=($!); done
bad=()
for i in {1..$#parts}; do
  wait $pids[i] || bad+=($parts[i])
  cat $tmp/$parts[i].log
done
(( ! $#bad )) || fail "$bad"

app=$target/release/hn-app
step "self-test"
$app --self-test

step "an unfinished function prints its name and exits 70"
code=0; $app --test-loud-stop > $tmp/out 2> $tmp/err || code=$?
print "exit $code, stderr: $(<$tmp/err)"
[[ $code == 70 ]] || fail "expected exit 70"
[[ $(<$tmp/err) == "stop 70: unfinished function TEST.dll!NotWrittenYet" && ! -s $tmp/out ]] || fail "wrong words"

step "licences: every outside crate, optional and build-time ones included"
cargo tree --workspace --all-features --target all -e normal,build,dev --locked --prefix none --no-dedupe --format '{p}|{l}' | sort -u > $tmp/tree
# A choice ("A OR B") passes if one side is on our list. AND, WITH and anything else has to be named here in full.
licence_ok() {
  local one
  # Unicode-3.0 covers the character tables of a crate that only the optional serde feature uses while building.
  [[ $1 == "(MIT OR Apache-2.0) AND Unicode-3.0" ]] && return 0
  [[ $1 == *(AND|WITH|\(|\))* ]] && return 1
  for one in ${(s: OR :)1}; do
    [[ $one == (MIT|Apache-2.0|BSD-2-Clause|BSD-3-Clause|Zlib) ]] && return 0
  done
  return 1
}
for ok in MIT "MIT OR Apache-2.0" "Unlicense OR MIT" BSD-3-Clause; do licence_ok "$ok" || fail "the licence rule refuses $ok"; done
for no in "" "MIT AND MPL-2.0" MPL-2.0 MITX "Apache-2.0 WITH LLVM-exception" "(MIT OR Zlib) AND MPL-2.0"; do
  ! licence_ok "$no" || fail "the licence rule accepts '$no'"
done
outside=0
while IFS='|' read -r package licence; do
  [[ -z $package || $package == hn-*"($here/"* ]] && continue
  package=${package% \(proc-macro\)}
  print -r -- "  $package: ${licence:-NONE}"
  outside=$((outside + 1))
  [[ $licence != *GPL* ]] || fail "$package is GPL or LGPL"
  licence_ok "$licence" || fail "$package: licence not on the list"
  grep -qF "| \`${${package%% *}}\` |" NOTICES.md || fail "$package is not in NOTICES.md"
done < $tmp/tree
(( outside )) || fail "cargo tree listed nothing"
cargo metadata --format-version 1 --no-deps --locked > $tmp/metadata
! grep -q '/referee/' $tmp/metadata || fail "referee/ is in the workspace"

step "nothing of Halo 3 in shared code (plan 6)"
python3 -I tools/halo3-only/scan.py --self-test || fail "the scan does not find what it should"
python3 -I tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"

step "one arm64 program, macOS libraries only"
lipo -info $app
[[ $(lipo -archs $app) == arm64 ]] || fail "not arm64 only"
otool -L $app
! otool -L $app | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' || fail "a library that is not macOS's own"
no_network $app || fail "a way to the network"

step "hooks: finished machine code, one library at a time"
# With Rust's LTO on, the library would hold LLVM bitcode instead of Mach-O objects.
mkdir $tmp/rlib
( cd $tmp/rlib && ar x $target/release/libhn_hooks_default.rlib && file *.o ) | tee $tmp/objects
[[ -s $tmp/objects ]] || fail "no hook library built"
! grep -v ': *Mach-O 64-bit object arm64$' $tmp/objects || fail "LTO could still change the hook library"
[[ $(nm $app | grep -cE ' T _hn_(hook_[0-8]|thread_block)$') == 10 ]] || fail "expected 9 hooks and hn_thread_block"
$target/other-app/release/hn-app --self-test 2>&1 | tee $tmp/other
grep -qx 'other hooks ran: \[0, 1, 2, 3, 4, 5, 6, 7, 8\]' $tmp/other || fail "the other library was not used"
$app --self-test > $tmp/own 2>&1
! grep -q 'other hooks' $tmp/own || fail "the app has the wrong hooks"

step "the C header agrees with the Rust"
print '#include "hn_abi.h"' | xcrun clang -arch arm64 -std=gnu11 -Wall -Werror -fsyntax-only -Icrates/hn-abi/include -xc -

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|lld|llvm|p1|clang|rustc|cargo|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P1.0 PASSED"
