#!/bin/zsh
# Check for Track 5: every controller Smash Native knows, in Rust. Exit 0 means everything below passed.
# Under a minute on a warm target folder. usage: checks/CTRL-PARITY.zsh [TARGET_DIR]
# It looks for controllers for two seconds and sends no rumble. Nothing here is expected to crash.
# Not covered, because it needs hands and hardware: any physical controller, its lights and motors, and Bluetooth.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
target=${1:-$main/build/ctrl-parity/target}; target=${target:A}
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$target CARGO_NET_OFFLINE=true
cd $here
crate=(--locked -p hn-input)
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
tmp=$(mktemp -d); trap 'rm -rf $tmp' EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), target $target"

step "tests"
cargo test $crate | tee $tmp/tests
# A test that is renamed or left out must not go unnoticed: each subject has to have run.
for subject in proto::ds3 proto::switch1 proto::switch2 proto::joycons proto::hid proto::steam proto::gip proto::xusb \
  proto::erm arbiter hub seating pairing glyphs native mac::runner mac::usb mac::ble haptics script; do
  grep -qE "^test ${subject}::tests::.* ok$" $tmp/tests || fail "no test of $subject ran"
done
for name in game_code_gets_its_controllers nintendo_buttons_go_by_place every_reader_starts_and_ends announced_controllers_join_play_and_leave; do
  grep -qE "^test (.*::)?$name \.\.\. ok$" $tmp/tests || fail "$name did not run"
done

step "clippy, format"
cargo clippy $crate --all-targets -- -D warnings
cargo fmt --manifest-path crates/hn-input/Cargo.toml --check

step "those who use it still build, with the lock file as it was"
cargo check --locked -p hn-app -p hn-win32 -p hn-menu
git diff --quiet HEAD -- Cargo.lock Cargo.toml || fail "Cargo.lock or Cargo.toml changed"

step "every reader starts, looks for two seconds and stops"
cargo build $crate --examples
pads=$target/debug/examples/pads
$pads 2

step "licences"
cargo tree $crate --target all -e normal,build,dev --prefix none --no-dedupe --format '{p}|{l}' | sort -u > $tmp/tree
awk -F'|' 'NF && $1 !~ /^hn-/ {
  n++; if ($2 ~ /GPL/ || $2 !~ /MIT|Apache-2.0|Zlib/) { print "not allowed: " $0; bad = 1 }
} END { print n " outside crates, 0 GPL or LGPL"; exit bad || !n }' $tmp/tree
grep -q "Copyright (c) 2026 seedds" crates/hn-input/NOTICE.md || fail "Smash Native's licence is missing"
# One file may be Objective-C: guard.m, which turns an Objective-C exception from Apple's code into an error. Rust cannot.
! find crates/hn-input \( -name '*.c' -o -name '*.m' -o -name '*.mm' -o -name '*.h' -o -name '*.cpp' \) | grep -vxF crates/hn-input/c/guard.m || fail "not only Rust"

step "arm64 only, macOS libraries only, no network"
[[ $(lipo -archs $pads) == arm64 ]] || fail "not arm64 only"
otool -L $pads | tee $tmp/libraries
! tail -n +2 $tmp/libraries | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' || fail "a library that is not macOS's own"
for framework in GameController CoreHaptics IOKit IOUSBHost CoreBluetooth; do
  grep -q "$framework.framework" $tmp/libraries || fail "$framework is not linked"
done
nm -u $pads > $tmp/undefined
[[ -s $tmp/undefined ]] || fail "nm listed nothing"
no_network $pads || fail "it can reach a network"

step "nothing of Halo 3 in shared code"
python3 -I tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|pads|play-script|native|xinput|clang|rustc|cargo|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "CTRL-PARITY PASSED"
