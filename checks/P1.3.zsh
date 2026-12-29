#!/bin/zsh
# Check for P1.3, turns, threads and fibers (docs/plan.md, M1). Exit 0 means everything below passed.
# usage: checks/P1.3.zsh [WORK_DIR]     about a minute and a half; WORK_DIR/logs keeps the raw output
# needs, in the main project folder: refs/decanter, build/step0-tso-6b (gen, results), build/step0-code
#   (i08, candidates.json) and halo3.dll in build/step0-reference/analysis. All are only read.
# Nothing here is expected to crash: every planted fault ends with exit code 66.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); B=${main:h}/build
work=${1:-$B/p1-3}; mkdir -p $work/logs $work/bench; work=${work:A}; logs=$work/logs
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$work/target CARGO_NET_OFFLINE=true PYTHONDONTWRITEBYTECODE=1
export ASAN_OPTIONS=abort_on_error=0:exitcode=66 UBSAN_OPTIONS=abort_on_error=0:halt_on_error=1:exitcode=66
export TSAN_OPTIONS=halt_on_error=0:abort_on_error=0:exitcode=66
crate=$here/crates/hn-turn; toml=(--manifest-path $crate/Cargo.toml); step0=$here/tools/step0-tso-6b; old=$B/step0-tso-6b
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
lock="$HOME/bin/build-lock.zsh"

# This script runs itself twice: the builds and sanitizers with a place among the heavy builds, then the timed part with
# the Mac to itself.
if [[ -z ${HN_P13:-} ]]; then
  before=$(reports)
  print "commit $(git -C $here rev-parse HEAD), $(git -C $here status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V)"
  "$lock" --slot --max 3 --wait 3600 -- env HN_P13=untimed ${0:A} $work
  "$lock" --exclusive --wait 3600 -- zsh $here/tools/game-slot.zsh --drain -- env HN_P13=timed ${0:A} $work
  step "crash reports"
  sleep 5 # macOS writes them a moment later
  new=$(new_reports "$before")
  print -r -- "new reports from any program: ${new:-none}"
  ! print -r -- $new | grep -qE '^(hn|turn_lab|solo_test|contend|bench2|clang|rustc|cargo|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
  print "P1.3 PASSED"
  exit 0
fi
cd $here

# --- everything that is not timed, side by side ---
if [[ $HN_P13 == untimed ]]; then
part_rust() {
  step "clippy, tests, licences"
  cargo clippy $toml --all-targets --locked -- -D warnings
  cargo clippy $toml --all-targets --all-features --locked -- -D warnings
  cargo test $toml --locked
  cargo tree $toml -e normal,build,dev --locked --prefix none --format '{p}|{l}' | sort -u
  ! cargo tree $toml -e normal,build,dev --locked --prefix none --format '{l}' | grep GPL || return 1
  step "only documented macOS functions"
  cargo rustc $toml --release --locked --lib --crate-type staticlib
  cargo build $toml --release --locked --example turn_lab --features trial
  ! grep -rnE 'dlsym|fixedpriority|__ulock|bsdthread' $crate/src || return 1
  step "backtraces and exceptions through the trampolines"
  $work/target/release/examples/turn_lab unwind
}
sanitizer() { # NAME TRIAL-THAT-MUST-BE-CAUGHT
  local lab=$work/target/$1/aarch64-apple-darwin/release/examples/turn_lab code
  step "$1 sanitizer"
  RUSTC_BOOTSTRAP=1 RUSTFLAGS="-Zsanitizer=$1 -Cunsafe-allow-abi-mismatch=sanitizer" CARGO_TARGET_DIR=$work/target/$1 \
    cargo build $toml --release --locked --target aarch64-apple-darwin --example turn_lab --features trial
  for trial want in churn 0 forced 0 $2 66; do
    code=0; $lab $trial 200 > $logs/$1-$trial.log 2>&1 || code=$?
    print "$1, $trial: exit $code (wanted $want), $(grep -c '^SUMMARY' $logs/$1-$trial.log || true) findings"
    grep -m2 -E '^SUMMARY|^threads|^forced cases' $logs/$1-$trial.log
    [[ $code == $want ]] || return 1
  done
}
part_thread() { sanitizer thread race }
part_address() { sanitizer address forced-old }
part_step0() {
  step "Step 0's programs"
  local out=$work/bench tools=$here/tools/step0-code/bench
  # The case file of Step 0, made again from halo3.dll. make_cases.py then goes on to a second converter's files, which
  # are gone and not needed; so its exit code says nothing, and the file is judged by itself. The benchmarks also compare
  # every result with the answers in it.
  [[ -s $out/cases.bin ]] || (cd $out && uv run --no-project --offline --with unicorn --with capstone --with pefile python \
    $here/tools/step0-code/bench/make_cases.py ${main:h}/refs/decanter/recomp $B/step0-reference/analysis/halo3.dll \
    $B/step0-code/i08/halo3 $B/step0-code/candidates.json $out > $out/cases.log 2>&1) || true
  [[ $(stat -f %z $out/cases.bin) == 78808920 ]]
  mkdir -p $out/gen; cp $old/gen/*.c $out/gen/
  $step0/build2.sh $out $tools ${main:h}/refs
}
parts=(part_rust part_thread part_address part_step0); pids=()
for part in $parts; do ( $part ) > $logs/$part.log 2>&1 & pids+=($!); done
bad=()
for i in {1..$#parts}; do
  wait $pids[i] || bad+=($parts[i])
  grep -vE '^ +(Compiling|Finished|Running|Checking)|^$|^running|^warning: ignoring' $logs/$parts[i].log || true
done
(( ! $#bad )) || fail "$bad, see $logs"
exit 0
fi

# --- timed, one after the other ---
cd $work/bench
turn=$work/target/release/libhn_turn.a
rest=(obj/{job1_software,job1_switch,job1_plain,job1_plain_harness,plain_few,plain_better,switch_better,solo_better,order_check,order_halves,order_barrier,order_best,solo_stopped}.o)
clang -arch arm64 $rest obj/bench2.o $turn -o bench2-turn
clang -arch arm64 $rest obj/bench2.o obj/solo.o -o bench2-solo
clang -arch arm64 obj/{solo_better,wait,contend}.o $turn -o contend-turn
clang -arch arm64 -O2 -w $step0/solo_test.c $turn -o solo_test

step "busy beside waiting"
$work/target/release/examples/turn_lab waiters 9 | tee $logs/waiters.log
step "memory order"
./solo_test | tee $logs/order.log
awk '/looks/ {n++; b[n]=$NF; l[n]=$0} END {exit !(n==4 && b[1]>0 && b[2]==0 && b[3]==0 && l[2] ~ /1280000/ && l[3] ~ /1280000/)}' $logs/order.log ||
  fail "an order break, fewer looks than 1.28 million, or a control that shows nothing"
step "several busy threads, real wait loops, chains"
STEP0_CASES=cases.bin ./contend-turn | tee $logs/contend.log
[[ $(grep -c '^1800 of 1800 waits ended' $logs/contend.log) == 2 ]] || fail "a wait did not end"
# Step 0 measured 8 to 90 us here. Not in the plan's list, but one such wait too long is a frame lost.
awk '/own wait loop/ {n++; sub(/.*median /,""); if ($1 > 150) bad=1} END {exit !(n==3 && !bad)}' $logs/contend.log ||
  fail "a real wait loop goes on too late"
grep -q 'wrong 0$' $logs/contend.log || fail "wrong results"
awk '/^mean / {gsub("%",""); exit !($2>=90 && $3>=90 && $4>=90)}' $logs/contend.log || fail "2, 3 or 4 busy threads below 90%"
step "one thread, against today's app"
for r in 1 2 3; do for which in turn solo; do
  STEP0_CASES=cases.bin STEP0_SAMPLES=60 STEP0_OUT=$logs/speed-$which-$r.csv ./bench2-$which
done; done
# Today's app is Step 0's record of it (8 rounds). quick.py takes out the clock speed. Our old solo.c runs in the same
# rounds: it has to come out as it did in Step 0 (1.33 to 1.36), or the record no longer fits this Mac.
for which in turn solo; do
  python3 -I $step0/quick.py couch_as_shipped $old/results/fex-rec2-*.csv $logs/speed-$which-*.csv > $logs/speed-$which.txt
  print "$which: $(sed -n 1p $logs/speed-$which.txt); $(grep '^solo_better' $logs/speed-$which.txt)"
done
speed_ok $logs/speed-solo.txt 1.33 1.36 || fail "the old solo.c is not at 1.33 to 1.36 as in Step 0, so today's numbers say nothing: $(grep '^solo_better' $logs/speed-solo.txt)"
speed_ok $logs/speed-turn.txt 1.30 99 || fail "one thread below 1.30"
grep -q ' 0 wrong' $logs/speed-turn.txt || fail "wrong results"
