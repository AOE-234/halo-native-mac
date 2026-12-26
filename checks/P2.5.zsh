#!/bin/zsh
# Check for P2.5 and P5.1, sound (docs/plan.md). Exit 0 means everything below passed. Takes under a minute.
# usage: checks/P2.5.zsh [TARGET_DIR]
# Silent: nothing here opens a sound device. The live part runs with --mute and refuses to start without it.
# X3DAudio is compared with the player's own xaudio2_9redist.dll, read as a file and run in the Unicorn emulator (GPL, a
# separate test program that uv already has; not part of the app, not in git). Without either it says NOT CHECKED.
# Nothing here is expected to crash.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
target=${1:-$main/build/p2-5/target}; target=${target:A}
export PATH="$HOME/.cargo/bin:$PATH" CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=$target
cd $here
crate=crates/hn-audio
manifest=(--locked --manifest-path $crate/Cargo.toml)
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
mkdir -p $target
tmp=$(mktemp -d $target/check.XXXXXX); trap 'rm -rf $tmp' EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), target $target"

step "no test can reach the speakers"
! grep -rnE 'Output::Speakers|Kind::Speakers' $crate/tests $crate/examples || fail "a test names the speakers"

step "tests (sound compared sample by sample, callbacks, a simulated minute), clippy, format"
cargo test $manifest
cargo test $manifest --test hn_callbacks -- --nocapture a_minute | grep '60 s:'
cargo clippy $manifest --all-targets -- -D warnings
cargo fmt --manifest-path $crate/Cargo.toml --check

step "live and muted: 4 seconds of 24 voices beside a busy game thread"
cargo build $manifest --release --examples
live=$target/release/examples/mute_check
code=0; $live 2> $tmp/refused || code=$?
[[ $code == 2 ]] || fail "it starts without --mute (exit $code)"
$live --mute 4

step "X3DAudio beside the original: 20000 cases"
dll="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection/MCC/Binaries/Win64/xaudio2_9redist.dll"
unicorn=(uv run -q --offline --no-project --with unicorn==2.1.4 python -I)
if [[ -r $dll ]] && $unicorn -c 'import unicorn' 2> /dev/null; then
  $unicorn $crate/tests/reference/x3daudio.py $dll 20000 $tmp/cases
  $target/release/examples/x3d_compare $tmp/cases
  # One changed bit in the first answer's Doppler factor has to be found.
  python3 -I -c 'import sys; f = open(sys.argv[1], "r+b"); f.seek(2048 + 256 + 38); b = f.read(1)[0]; f.seek(-1, 1); f.write(bytes([b ^ 64]))' $tmp/cases
  code=0; $target/release/examples/x3d_compare $tmp/cases > $tmp/planted || code=$?
  [[ $code == 1 && $(tail -1 $tmp/planted) == *", 1 cases differ" ]] || fail "the changed bit was not found"
  print "a changed bit is found"
else print "X3DAudio: NOT CHECKED, no original file or no emulator here"; fi

step "licences: no GPL, no LGPL, no FFmpeg"
cargo tree $manifest -e normal,build,dev --target all --prefix none --format '{p}|{l}' | sort -u | tee $tmp/tree
[[ $(cut -d' ' -f1 $tmp/tree | sort -u | tr '\n' ' ') == "hn-abi hn-audio libc " ]] || fail "another crate"
! grep -E '\|.*GPL' $tmp/tree || fail "GPL or LGPL"
nm $target/release/examples/mute_check > $tmp/names
[[ -s $tmp/names ]] || fail "nm listed nothing"
! grep -iE ' _?(av(codec|format|util)?_|sws_|swr_|ffmpeg)' $tmp/names || fail "FFmpeg"

step "arm64 only, macOS libraries only"
for app in $target/release/examples/{mute_check,x3d_compare}; do
  [[ $(lipo -archs $app) == arm64 ]] || fail "not arm64 only"
  otool -L $app
  ! otool -L $app | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' || fail "a library that is not macOS's own"
  no_network $app || fail "a way to the network"
done
otool -L $live | grep -q AudioToolbox || fail "Core Audio is not linked"

step "nothing of Halo 3 in shared code"
python3 -I tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|mute_check|x3d_compare|clang|rustc|cargo|python|uv|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P2.5 PASSED"
