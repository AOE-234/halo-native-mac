#!/bin/zsh
# Check for P2.2, the Windows functions joined to the real turns, maths, sound, controllers and folders (docs/plan.md, M2).
# Exit 0 means everything below passed. usage: checks/P2.2.zsh [TARGET_DIR]      about 20 seconds
# needs: build/step0-reference (the player's own files, only read). Muted: no sound device is opened.
# Nothing here is expected to crash: the planted fault ends with exit code 66, every stop with 70.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
lock="$HOME/bin/build-lock.zsh"
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  exec "$lock" --slot --max 3 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} "$@"
fi
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
target=${1:-$main/build/p2-2/target}; mkdir -p $target; target=${target:A}
game="$main/build/step0-reference/Library/Halo The Master Chief Collection"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$target CARGO_NET_OFFLINE=true
export TSAN_OPTIONS=halt_on_error=0:abort_on_error=0:exitcode=66
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
tmp=$(mktemp -d); tmp=${tmp:A}; trap 'rm -rf $tmp' EXIT
export TMPDIR=$tmp # the tests' own files go with it
crates=(-p hn-turn -p hn-image -p hn-win32)
print "commit $(git -C $here rev-parse HEAD), $(git -C $here status --porcelain | wc -l | tr -d ' ') uncommitted paths"

# A copy of the workspace's two files, so that Cargo.lock stays the integrator's. The crates are the real ones.
work=$tmp/ws; mkdir -p $work/crates; cp $here/Cargo.{toml,lock} $work/
for crate in $here/crates/*(/); do ln -s $crate $work/crates/; done
ln -s $here/offline $work/offline
cd $work

part_tsan() {
  step "four threads with files, events, threads, fibers and locks: 10 seconds under ThreadSanitizer"
  RUSTC_BOOTSTRAP=1 RUSTFLAGS="-Zsanitizer=thread -Cunsafe-allow-abi-mismatch=sanitizer --cfg hn_tsan" \
    CARGO_TARGET_DIR=$target/thread cargo build --release --target aarch64-apple-darwin -p hn-win32 --example stress 2>&1 | tail -1
  local tsan=$target/thread/aarch64-apple-darwin/release/examples/stress args want code findings try
  for args want in "10" 0 "1 race" 66; do
    # This build needs game memory low down, where macOS now and then (2 of 80) has put its own before the program starts.
    # Only that, said in these words before the first round, is tried again.
    for try in {1..5}; do
      code=0; timeout 60 $tsan ${=args} > $tmp/tsan 2>&1 || code=$?
      grep -qE 'macOS did not give the (address space for game memory|addresses for thread blocks)' $tmp/tsan || break
      print "start $try: macOS has the addresses, once more"
    done
    findings=$(grep -c '^SUMMARY' $tmp/tsan || true)
    print "stress $args: exit $code (wanted $want), $findings findings"
    grep -m2 -E ' rounds,|^SUMMARY|^HANG|^stop' $tmp/tsan || true
    [[ $code == $want ]] || fail "ThreadSanitizer run $args"
    if [[ $want == 0 ]]; then [[ $findings == 0 ]] || fail "findings"; else (( findings > 0 )) || fail "the planted fault was not found"; fi
  done
}
( part_tsan ) > $tmp/part-tsan 2>&1 & sanitizer=$!

step "format, clippy, tests"
cargo fmt $crates -- --check
cargo clippy $crates --all-targets -- -D warnings 2>&1 | tail -1
cargo clippy -p hn-turn --all-targets --all-features -- -D warnings 2>&1 | tail -1
timeout 100 cargo test $crates > $tmp/tests 2>&1 || { tail -30 $tmp/tests; fail "a test" }
grep -E '^test .*(ok|ignored)$' $tmp/tests
[[ $(grep -c '^test .* ok$' $tmp/tests) -ge 31 ]] || fail "tests are missing"
timeout 60 cargo test -p hn-win32 --test wiring the_real_mixer -- --nocapture 2>/dev/null | grep 'with the class for sound'

step "no memory that can be written and run, while the threads are at work"
cargo build --release -p hn-win32 --example stress --example load_game 2>&1 | tail -1
stress=$target/release/examples/stress; load=$target/release/examples/load_game
timeout 60 $stress 4 > $tmp/live 2>&1 & pid=$!
sleep 1.5
child=$(pgrep -P $pid) || fail "the stress run is gone"
vmmap $child > $tmp/vmmap || fail "vmmap"
wait $pid || fail "the stress run: $(<$tmp/live)"
cat $tmp/live
regions=$(grep -cE ' [r-][w-][x-]/[r-][w-][x-] ' $tmp/vmmap) || fail "vmmap said nothing"
ours=$(grep -E ' 5a[0-9a-f]{10}-5[ab][0-9a-f]{10} ' $tmp/vmmap | grep -cE ' [r-][w-][x-]/') || fail "vmmap shows no game memory"
bad=$(grep -cE ' [r-]wx/' $tmp/vmmap) || true
print "$regions regions, $ours of them game memory; writable and executable: $bad"
[[ $bad == 0 ]] || fail "writable and executable memory"

step "halo3.dll: which imports still stop"
files=("$game"/MCC/Binaries/Win64/bink2w64.dll "$game"/halo3/waves/{WavesLibDLL,L360,Q10,WaveShell-Xbox}.dll "$game"/halo3/halo3.dll)
$load $files > $tmp/loaded || fail "loading"
grep '^halo3.dll' $tmp/loaded
sed -n 's/^stop //p' $tmp/loaded | sort > $tmp/stops
print "$(wc -l < $tmp/stops | tr -d ' ') stop by name: $(tr '\n' ' ' < $tmp/stops)"
grep -qE '^halo3.dll .* 403 imports \(28 delayed\): 368 real, 23 stop by name, 12 in another image' $tmp/loaded || fail "other numbers"
! grep -iE 'crt-math|xaudio2|dinput8|xinput' $tmp/stops || fail "a part that is joined still stops"

step "licences, libraries, network"
cargo tree -p hn-win32 -e normal,build,dev --prefix none --no-dedupe --format '{p}|{l}' | sort -u | sed 's/ (.*|/|/' > $tmp/tree
print "$(wc -l < $tmp/tree | tr -d ' ') crates; licences: $(sed 's/.*|//' $tmp/tree | sort -u | tr '\n' ';')"
! grep -E 'GPL' $tmp/tree || fail "GPL or LGPL"
! grep -vE '^hn-|\|.*(MIT|Apache-2.0|Zlib)' $tmp/tree || fail "a licence that is not expected"
! grep -rnwE 'L?GPL|GNU (Lesser )?General Public' $here/crates/hn-{turn,image,win32} || fail "GPL or LGPL"
for program in $stress $load; do
  [[ $(lipo -archs $program) == arm64 ]] || fail "not arm64 only"
  ! otool -L $program | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' || fail "a library that is not macOS's own"
  nm -u $program > $tmp/undefined; [[ -s $tmp/undefined ]] || fail "nm said nothing"
  no_network $program || fail "network functions"
  print "${program:t}: no network function among $(wc -l < $tmp/undefined | tr -d ' ') from macOS"
done

step "nothing of Halo 3 in shared code (plan 6)"
python3 -I $here/tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"

code=0; wait $sanitizer || code=$?
cat $tmp/part-tsan
[[ $code == 0 ]] || fail "the ThreadSanitizer part"

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|load_game|stress|windows|wiring|loader|clang|rustc|cargo|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P2.2 PASSED"
