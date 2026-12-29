#!/bin/zsh
# Check for P2.6: Halo Native.app plays a real two-player match on Guardian. Exit 0: all passed. About two minutes.
# usage: checks/P2.6.zsh [WORK_DIR]
# needs, in the main project's build folder: h3-objs and shared-objs (crates/hn-app/objects.zsh), halo3-archive
#        (checks/P2.7.zsh), step0-reference (the original run fix1); and the player's collection, which is only read
# leaves: WORK_DIR/Halo Native.app, WORK_DIR/frames, WORK_DIR/logs
#
# Every match is unseen and silent. Nothing here is expected to crash: a stop is an exit code. A new app may let Apple's
# driver compile its own small programs once; only if the second launch compiled nothing is there a third one with the
# compiler, the network and Rosetta out of reach.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
build=$(git -C $here rev-parse --path-format=absolute --git-common-dir); build=${build:h}/build
work=${1:-$build/p2-6}; work=${work:A}
halo="$HOME/Desktop/Projects/Halo"
lock="$HOME/bin/build-lock.zsh"
mkdir -p $work
# A place among the heavy builds for each build. The Mac's one game lock is taken only around the matches, further down,
# and never while holding a build place: a timed run holds that lock while it waits for the whole Mac.
slot=("$lock" --slot --max 3 --wait 3600 --)
# compare_runs.py needs a newer Python than the one that comes with Xcode.
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH" CARGO_TARGET_DIR=$work/target CARGO_NET_OFFLINE=true
objects=$build/shared-objs
export HN_GAME_LIBS=$build/h3-objs/libhalo3.a:$objects/libbink2w64.a:$objects/libwaves_l360.a:$objects/libwaves_q10.a:$objects/libwaves_waveshell_xbox.a:$objects/libwaves_waveslibdll.a
logs=$work/logs frames=$work/frames app="$work/Halo Native.app" reference=$build/step0-reference
fresh=$here/tools/step0-shaders/fresh-app.sh
mkdir -p $logs $frames
rm -f $logs/{build,bundle,otool,imports,licences,halo3-only,clippy,tests,files,vmmap,recorded}.log $logs/compared.json $logs/launch-*(N)
tmp=$(mktemp -d $work/check.XXXXXX); new=
clean() {
  rm -rf $tmp
  # The new app's own Metal cache. Its name was never used before (fresh-app.sh makes sure).
  clean_metal_cache "$new"
  return 0
}
trap clean EXIT
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
# Crash reports, and the ones macOS writes when the GPU had to start over.
before=$(reports)
cd $here
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(rustc -V)"

# Two programs: the app with our hooks, and the same with the referee's, which record.
CARGO_TARGET_DIR=$work/target/referee $slot cargo build --release --locked --manifest-path referee/hooks/Cargo.toml > $logs/build.log 2>&1 || fail "$(tail -20 $logs/build.log)"
HN_HOOKS_LIB=$work/target/referee/release/libreferee_hooks.a $slot cargo build --release --locked -p hn-app --no-default-features >> $logs/build.log 2>&1 || fail "$(tail -20 $logs/build.log)"
cp -c $work/target/release/hn-app $tmp/recorder
$slot cargo build --release --locked -p hn-app >> $logs/build.log 2>&1 || fail "$(tail -20 $logs/build.log)"
rm -rf $app
crates/hn-app/bundle.zsh $work/target/release/hn-app $build $reference/runs/fix1/Game/drive_c/Couch/Fonts $app > $logs/bundle.log 2>&1 || fail "$(<$logs/bundle.log)"
program="$app/Contents/MacOS/Halo Native"
parts="$app/Contents/Resources"
where=(--game "$halo/Library/Halo The Master Chief Collection" --mute)

part_program() {
  [[ $(lipo -archs $program) == arm64 ]] || { lipo -info $program; return 1 }
  otool -L $program | tail -n +2 > $logs/otool.log
  ! grep -vE '^	(/usr/lib/|/System/Library/)' $logs/otool.log || return 1
  nm -u $program > $logs/imports.log
  no_network $program || return 1
  # Nothing asks for the right to make code while it runs.
  ! codesign -d --entitlements - $app 2>/dev/null | grep -q 'allow-jit\|unsigned-executable' || return 1
  pass "arm64 only, $(wc -l < $logs/otool.log | tr -d ' ') libraries, all macOS's own; no way to the network among $(wc -l < $logs/imports.log | tr -d ' ') imports; no JIT permission"
  cargo tree -p hn-app -e normal --prefix none --format '{p}|{l}' | sort -u > $logs/licences.log
  licences_ok $logs/licences.log || return 1
  pass "$(wc -l < $logs/licences.log | tr -d ' ') crates, 0 GPL, LGPL or without a licence"
  python3 tools/halo3-only/scan.py . > $logs/halo3-only.log || { cat $logs/halo3-only.log; return 1 }
  pass "Halo 3's own numbers are only in its own crate: $(tail -1 $logs/halo3-only.log)"
}
part_tests() {
  local crates=(-p hn-app -p hn-d3d11 -p hn-eh -p hn-win32 -p hn-mcc -p hn-h3 -p hn-metal)
  cargo fmt $crates --check || return 1
  $slot cargo clippy --release --locked $crates --all-targets -- -D warnings > $logs/clippy.log 2>&1 || { tail -40 $logs/clippy.log; return 1 }
  $slot cargo test --release --locked $crates > $logs/tests.log 2>&1 || { grep -E 'panicked|FAILED|failed|error' $logs/tests.log | head -20; return 1 }
  pass "formatted, no lints, $(awk '/^test result: ok/ {n += $4} END {print n}' $logs/tests.log) tests"
}
part_files() {
  $program files $halo/work/catalog/halo3.tsv $where --private $tmp/files > $logs/files.log 2>&1 || { cat $logs/files.log; return 1 }
  local ms=$(sed -n 's/^716 of 716 files read by the engine as today, in \([0-9]*\) ms$/\1/p' $logs/files.log)
  [[ -n $ms ]] && (( ms < 1000 )) || { cat $logs/files.log; return 1 }
  pass "$(<$logs/files.log)"
}
compiles() { sed -n 's/^compiles: //p' $logs/launch-$1.compiler.txt }
launch() { # number, sandbox file or -, last step, more options
  $fresh run $new $logs/launch-$1 $2 play --strict $where --private $tmp/play --archive $parts/Pipelines --fonts $parts/Fonts \
    --input $reference/input-a.csv --end-tick $3 ${@:4} || { tail -5 $logs/launch-$1.log; return 1 }
  grep -q ' graphics errors 0;' $logs/launch-$1.log && tail -1 $logs/launch-$1.log | grep -qx 'stop 0: the match is over'
}
part_launches() {
  new=$1
  # Watches the first launch from outside: is there memory that can be both written and run?
  ( for i in {1..600}; do ! grep -q '^\[app\] playing' $logs/launch-1.log 2>/dev/null || break; sleep 0.5; done
    pid=$(app_pid $new) && vmmap -w $pid > $logs/vmmap.log 2>&1 || true ) & local watcher=$!
  local first=0
  launch 1 - 600 --shots 60,300,600 --frames $frames || first=1
  # A match that never began leaves the watcher looking; one that did has let it go on to vmmap, which ends by itself.
  grep -q '^\[app\] playing' $logs/launch-1.log 2>/dev/null || kill $watcher 2>/dev/null || true
  wait $watcher 2>/dev/null || true
  (( ! first )) || return 1
  (( $(grep -c ' r-x/' $logs/vmmap.log) > 0 )) || { print "vmmap saw nothing"; head -5 $logs/vmmap.log; return 1 }
  ! grep -E ' [r-]wx/' $logs/vmmap.log || return 1
  pass "during the match 0 of $(grep -cE ' [r-][w-][x-]/' $logs/vmmap.log) memory regions are both writable and runnable"
  launch 2 - 600 || return 1
  print "compiled by Apple's driver: $(compiles 1) in the first launch, $(compiles 2) in the second"
  [[ $(compiles 1) -gt 0 ]] || { print "the counter counted nothing"; return 1 }
  [[ $(compiles 2) == 0 ]] || { print "NOT CHECKED with the compiler blocked: the second launch still compiled"; return 1 }
  # The driver works off its list for a moment after the warm-up. From then on the first launch should make nothing.
  # Known and open: one, for a clear of a 480 x 180 target while the map loads (work/reports/36). More than that fails.
  python3 -I - $logs/launch-1.log $logs/launch-1.compiles.txt <<'P' || return 1
import datetime, re, sys
over = int(re.search(r"over at (\d+)", open(sys.argv[1]).read())[1])
when = [datetime.datetime.strptime(l[:23], "%Y-%m-%d %H:%M:%S.%f").timestamp() * 1000 for l in open(sys.argv[2]) if "Compiling Shader" in l]
late = sum(t > over + 1500 for t in when)
print(f"{'PASS' if not late else 'OPEN:' if late == 1 else 'FAIL'} first launch: {len(when)} small programs of the driver, the last {max(when) - over:.0f} ms after the warm-up, {late} later than 1.5 s")
sys.exit(late > 1)
P
  # This app's own Metal cache, with the driver's small programs, stays readable.
  grep -v 'com\\.apple\\.metal(fe)' $here/tools/step0-shaders/no-compile.sb > $tmp/blocked.sb
  print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))' >> $tmp/blocked.sb
  grep -q MTLCompiler $tmp/blocked.sb || return 1
  launch 3 $tmp/blocked.sb 600 || return 1
  [[ $(compiles 3) == 0 ]] || return 1
  pass "third launch, compiler, network and Rosetta out of reach: 0 compiles, $(grep '^played' $logs/launch-3.log | cut -d';' -f1)"
}
part_referee() {
  local run=$tmp/recorded
  mkdir -p $run/private/halo3-2/autosave
  HN_REFEREE_DIR=$run HN_REFEREE_FILMS=$run/private/halo3-2/autosave HN_REFEREE_SEED=4660 HN_REFEREE_END_TICK=2000 \
    HN_REFEREE_SHOT_TICKS=300,900,1500 $tmp/recorder play --strict $where --private $run/private --archive $parts/Pipelines \
    --fonts $parts/Fonts --input $reference/input-a.csv > $logs/recorded.log 2>&1 || { tail -5 $logs/recorded.log; return 1 }
  python3 referee/compare_runs.py --native $reference/runs/fix1 $run --json $logs/compared.json > /dev/null || { cat $logs/compared.json; return 1 }
  python3 -I - $logs/compared.json <<'P'
import json, sys
c = json.load(open(sys.argv[1])); f = c["film"]
print(f"PASS referee: {c['ticks_compared']} steps, {c['simulation_seed']['ticks_different']} seeds differ; "
      f"{f['records_compared']} film records, {f['records_different']} differ, SHA-256 {f['records_sha256'][1][:16]}; frames "
      + ", ".join(f"{n[6:11]}: mean {v['mean']}, 99% {v['99_percent']}" for n, v in c["frames"].items()))
P
}

app_new=$($fresh make $tmp $program); new=$app_new
# The matches need the Mac's one game lock, so they follow each other. The rest runs beside them.
( trap - EXIT; part_program ) > $tmp/program.log 2>&1 & one=$!
( trap - EXIT; part_tests ) > $tmp/tests.log 2>&1 & two=$!
bad=()
exec {game}>>$build/halo-game.lock
/usr/bin/lockf -s -t 3600 $game || fail "another game has held the game lock for an hour"
# set -e is off inside a part that stands before "||": each line of these three ends in its own "|| return 1".
for part in files launches referee; do ( trap - EXIT; part_$part $app_new ) || bad+=($part); done
exec {game}>&-
wait $one || bad+=(program); cat $tmp/program.log
wait $two || bad+=(tests); cat $tmp/tests.log
sleep 2 # a report is written a moment later
new_reports=$(comm -13 <(print -r -- $before) <(reports))
[[ -z $new_reports ]] || bad+=("new reports: $new_reports")
(( $#bad == 0 )) || fail "$bad"
pass "0 crash reports, 0 GPU restarts"
print "PASSED P2.6"
