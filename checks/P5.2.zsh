#!/bin/zsh
# Check for P5.2, controllers, keyboard, mouse and rumble (docs/plan.md, M5). Exit 0 means everything below passed.
# Takes about 15 seconds from nothing. usage: checks/P5.2.zsh [TARGET_DIR]
# It listens for controllers for one second and sends no rumble. It never looks at the keyboard or mouse.
# Nothing here is expected to crash.
# Not covered, because it needs hands and hardware: a physical controller's reports, its motors, and button delay.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
target=${1:-$main/build/p5-2/target}; target=${target:A}
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$target CARGO_NET_OFFLINE=true
cd $here
crate=crates/hn-input
manifest=(--locked --manifest-path $crate/Cargo.toml)
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
tmp=$(mktemp -d); trap 'rm -rf $tmp' EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), target $target"

step "tests, clippy, format"
cargo test $manifest
cargo clippy $manifest --all-targets -- -D warnings
cargo fmt --manifest-path $crate/Cargo.toml --check
cargo build $manifest --release --examples
tools=$target/release/examples

step "the referee's own recordings, one to four players, through XInputGetState"
for players in 1 2 3 4; do
  python3 -I referee/make_input.py $tmp/in.csv 7 3600 $players
  $tools/play-script $tmp/in.csv $players 3600 > $tmp/out
  $tools/play-script $tmp/in.csv $players 3600 | cmp - $tmp/out || fail "two runs differ"
  # What to expect, worked out apart from our code: every seat at rest at tick 0, then each row that changes something.
  # Of two rows for one seat in one tick the later one counts, but make_input.py never writes that.
  awk -F, -v players=$players '
    BEGIN { for (s = 0; s < players; s++) { last[s] = "0,0,0,0,0,0,0"; print "0," s "," last[s] } }
    /^#/ { next }
    { state = $3; for (i = 4; i <= 9; i++) state = state "," $i }
    state != last[$2] { print; last[$2] = state }' $tmp/in.csv > $tmp/expected
  cmp $tmp/out $tmp/expected || fail "$players players: the game does not get what was recorded"
  print "$players players: $(wc -l < $tmp/out | tr -d ' ') changes, all as recorded, twice"
done

step "the live framework starts, listens for a second and stops"
$tools/pads 1

step "licences"
cargo tree $manifest --target all -e normal,build,dev --prefix none --no-dedupe --format '{p}|{l}' | sort -u > $tmp/tree
# A choice ("A OR B", "A/B") passes if one side is on the list. Anything else has to be on it as it stands.
licence_ok() {
  local one
  for one in ${(s:|:)${1//( OR |\/)/|}}; do
    [[ $one == (MIT|Apache-2.0|BSD-2-Clause|BSD-3-Clause|Zlib) ]] && return 0
  done
  return 1
}
for ok in MIT "MIT OR Apache-2.0" MIT/Apache-2.0; do licence_ok "$ok" || fail "the licence rule refuses $ok"; done
for no in "" MPL-2.0 "MIT AND MPL-2.0" MITX; do ! licence_ok "$no" || fail "the licence rule accepts '$no'"; done
outside=0
while IFS='|' read -r package licence; do
  [[ -z $package || $package == hn-*"($here/"* ]] && continue
  package=${package% \(proc-macro\)}
  print -r -- "  $package: ${licence:-NONE}"
  outside=$((outside + 1))
  [[ $licence != *GPL* ]] || fail "$package is GPL or LGPL"
  licence_ok "$licence" || fail "$package: licence not on the list"
done < $tmp/tree
(( outside )) || fail "cargo tree listed nothing"

step "arm64 only, macOS libraries only"
for program in $tools/pads $tools/play-script; do
  [[ $(lipo -archs $program) == arm64 ]] || fail "not arm64 only"
  otool -L $program | tee $tmp/libraries
  ! tail -n +2 $tmp/libraries | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' || fail "a library that is not macOS's own"
  no_network $program || fail "a way to the network"
done
otool -L $tools/pads | grep -q GameController.framework || fail "GameController is not linked"
otool -L $tools/pads | grep -q CoreHaptics.framework || fail "Core Haptics is not linked"

step "nothing of Halo 3 in shared code (plan 6)"
python3 -I tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|pads|play-script|native|xinput|clang|rustc|cargo|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P5.2 PASSED"
