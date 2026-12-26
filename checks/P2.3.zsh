#!/bin/zsh
# Check for P2.3, the match host and Halo 3's own numbers (docs/plan.md, M2). Exit 0 means everything below passed.
# usage: checks/P2.3.zsh [TARGET_DIR]      Under 20 seconds, so it needs no build slot.
# needs: Halo Couch's folder, and build/step0-reference in the main project folder. Both are only read.
# Nothing here is expected to crash.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
target=${1:-$main/build/p2-3/target}; target=${target:A}
halo="$HOME/Desktop/Projects/Halo"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$target CARGO_NET_OFFLINE=true
export HN_COLLECTION="$halo/Library/Halo The Master Chief Collection" HN_LISTING="$halo/work/catalog/halo3.tsv"
export HN_MENU="$halo/work/build/Content.json"
export HN_RECORDED_ENGINE=$main/build/step0-reference/runs/fix1/Game/drive_c/Couch/ref/engine-00001.bin
cd $here
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
mkdir -p $target
tmp=$(mktemp -d $target/check.XXXXXX); trap 'rm -rf $tmp' EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), target $target"
for file in $HN_COLLECTION/halo3/halo3.dll $HN_LISTING $HN_MENU $HN_RECORDED_ENGINE; do
  [[ -f $file ]] || fail "$file is missing"
done

step "the original that ours is compared with is today's app's, apart from the referee's seed"
[[ -z $(git status --porcelain referee) ]] || fail "referee/ has changes"
for file in engine options; do
  diff "$halo/work/rust/host/src/$file.rs" referee/host/src/$file.rs > $tmp/$file.diff || [[ $? == 1 ]]
done
[[ $(grep -c '^<' $tmp/engine.diff) == 1 && $(grep '^<' $tmp/engine.diff) == *GetTickCount64* ]] || fail "engine.rs differs elsewhere"
! grep -q '^<' $tmp/options.diff || fail "options.rs lost something"

passed=0
for crate in hn-mcc hn-h3; do
  manifest=(--locked --manifest-path crates/$crate/Cargo.toml)
  step "$crate: tests, clippy, format"
  cargo test $manifest -- --include-ignored --show-output > $tmp/$crate.log 2>&1 || { cat $tmp/$crate.log; fail "$crate tests" }
  grep -E '^(test |test result|[0-9]+ (matches|choices))' $tmp/$crate.log
  ! grep -qE '[1-9][0-9]* (failed|ignored)' $tmp/$crate.log || fail "a test did not run"
  passed=$((passed + $(grep -c '^test .* ok$' $tmp/$crate.log)))
  cargo clippy $manifest --all-targets -- -D warnings
  cargo fmt --manifest-path crates/$crate/Cargo.toml --check
  cargo build $manifest --release
done
[[ -z $(git status --porcelain referee) ]] || fail "referee/ was changed"
print "$passed tests passed"
for name in every_byte_is_the_same_as_the_original_hosts the_block_of_a_recorded_match_is_ours; do
  grep -q "^test $name ... ok$" $tmp/hn-h3.log || fail "$name did not run"
done

step "offline: no function that could open a connection"
for library in $target/release/libhn_{mcc,h3}.rlib; do
  nm -u $library 2>/dev/null | sort -u > $tmp/undefined
  [[ -s $tmp/undefined ]] || fail "nm listed nothing for $library"
  ! grep -E '_(socket|connect|bind|listen|accept|sendto|recvfrom|getaddrinfo|gethostbyname|nw_[a-z_]+|CFSocket.*|CFStreamCreatePair.*)$|std[^ ]*3net' $tmp/undefined || fail "$library can reach a network"
done

step "licences"
for crate in hn-mcc hn-h3; do
  cargo tree --locked --manifest-path crates/$crate/Cargo.toml -e normal,build,dev --target all --prefix none --no-dedupe --format '{p}|{l}'
done | sort -u > $tmp/tree
while IFS='|' read -r package licence; do
  [[ -z $package || $package == hn-* ]] && continue
  package=${package% \(proc-macro\)}
  [[ $licence != *GPL* && $licence == *(MIT|Apache-2.0)* ]] || fail "$package: licence '$licence'"
  noted=; grep -qF "| \`${package%% *}\` |" NOTICES.md || noted=" (for the integrator: not in NOTICES.md yet)"
  print -r -- "  $package: $licence$noted"
done < $tmp/tree

step "nothing of Halo 3 in shared code (plan 6)"
python3 -I tools/halo3-only/scan.py --self-test || fail "the scan does not find what it should"
python3 -I tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|original_host|local_mcc_files|rustc|cargo|clang|python|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P2.3 PASSED"
