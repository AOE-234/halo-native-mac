#!/bin/zsh
# Check for BOOT-H4-GH: Halo 4 and Halo 2 Anniversary multiplayer (Groundhog) play real matches natively. Exit 0: passed.
# usage: checks/BOOT-H4-GH.zsh [WORK_DIR]          the program, the tests, and Haven, Dawn and Lockdown (up to three launches each)
#        checks/BOOT-H4-GH.zsh WORK_DIR sweep [FIRST LAST]   every map of both games, twice: about an hour of the game lock;
#        or only maps FIRST to LAST of `checks/BOOT-H4-GH.zsh WORK_DIR list`
# needs, in the main project's build folder: h4-objs, gh-objs (tools/relift-coop-engines.zsh), shared-objs, h4-archive,
#        gh-archive (more_shards.zsh there), step0-reference; and the player's collection, which is only read
# leaves: WORK_DIR/checks/DATE with the logs, the pictures and the app of this run. It deletes nothing: the last line names
#         that folder and the app's Metal cache, which can go afterwards.
#
# Every match is unseen and silent. Nothing here is expected to crash. As in P2.6, Apple's driver may compile its own small
# programs in an app's first launch; a map is played with the compiler, the network and Rosetta out of reach only after a
# launch of the same app on the same map that compiled nothing.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
build=$(git -C $here rev-parse --path-format=absolute --git-common-dir); build=${build:h}/build
work=${1:-$build/boot-h4-gh}; work=${work:A}
what=${2:-short}
halo="$HOME/Desktop/Projects/Halo"
lock="$HOME/bin/build-lock.zsh"
fresh=$here/tools/step0-shaders/fresh-app.sh
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$work/target CARGO_NET_OFFLINE=true
export HN_GAME_LIBS=$build/h4-objs/libhalo4.a:$build/gh-objs/libgroundhog.a:$build/shared-objs/libbink2w64.a

slayer4=game_variants/H4_SLAYER_132.bin slayer2=game_variants/H2A_100_100_Slayer_BASE_TeamSlayer_137.bin
# Game, map, mode (1 campaign, 2 Spartan Ops, 3 multiplayer), mission, rules, steps, rally point. The campaign's opening
# films last minutes and Y does not leave them, so its missions begin at a later rally point, in play.
starters=("halo4 118 3 -1 $slayer4 1100 0" "groundhog 155 3 -1 $slayer2 1100 0" "halo4 104 1 -1 - 1200 1")
all=()
for map in {104..111}; do all+=("halo4 $map 1 -1 - 1200 $(( map == 110 ? 2 : 1 ))"); done
for map in {114..138}; do all+=("halo4 $map 3 -1 $slayer4 1100 0"); done
for map in {155..163} 177; do all+=("groundhog $map 3 -1 $slayer2 1100 0"); done
map=140
for mission in 0:e1_m1_chopperbowl_vehicle_destroy 1:e1_m4_sniperalley_destroy 2:e1_m3_fortsw_shutdown 3:e1_m4_temple_escape \
    4:e1_m5_scurve_destroy 5:e2_m1_cathedral 11:e3_m2_complex_destroy 12:e3_m3_valhalla 25:e6_m1_factory 26:e6_m2_mezzanine_infiltrate \
    27:e6_m3_caverns_recon 28:e6_m4_vortex 29:e6_m5_breach_destroy 30:e7_m1_hillside_abort 31:e7_m2_engine_recovery; do
  all+=("halo4 $map 2 ${mission%%:*} spops_variants/${mission#*:}_132.bin 2000 0"); (( map += 1 ))
done
# The prologue and the epilogue, which are films.
for map in 103 112; do all+=("halo4 $map 1 -1 - 1200 0"); done
if [[ $what == list ]]; then print -l $all; exit; fi

compiles() { sed -n 's/^compiles: //p' $1.compiler.txt }
# One match. Prints a line; fails unless it reached its last step without a loud stop or a graphics error.
play() { # app, name, sandbox file or -, "game map mode mission rules steps rally"
  local app=$1 name=$2 box=$3 m=(${=4}) code=0 archive=h4 more=()
  [[ $m[1] == groundhog ]] && archive=gh
  [[ $m[4] == -1 ]] || more=(--mission $m[4])
  local rules=$m[5]; [[ $rules == - ]] && rules=
  perl -e 'alarm shift; exec @ARGV' 120 $fresh run $app $runs/$name $box $m[1] --mute \
    --game "$halo/Library/Halo The Master Chief Collection" --private $work/private --archive $build/$archive-archive \
    --fonts $build/step0-reference/runs/fix1/Game/drive_c/Couch/Fonts --map $m[2] --mode $m[3] --variant "$rules" $more \
    --players ${PLAYERS:-2} --input $build/step0-reference/input-a.csv \
    --end-tick $m[6] --insertion $m[7] --shots $(( m[6] - 100 )) --frames $runs/frames/$name || code=$?
  local played="$(grep -m1 '^played' $runs/$name.log | cut -d';' -f1,3)"
  print "$name exit $code, compiles $(compiles $runs/$name), $played"
  [[ $code == 0 && $played == *"graphics errors 0"* ]] && tail -1 $runs/$name.log | grep -qx 'stop 0: the match is over'
}
launches() { # app, match...
  local app=$1 match name ok=0; shift
  for match in $@; do
    name="${${=match}[1]}-${${=match}[2]}"
    play $app $name-1 - $match || { ok=1; continue }
    if [[ $(compiles $runs/$name-1) != 0 ]]; then
      play $app $name-2 - $match || { ok=1; continue }
      [[ $(compiles $runs/$name-2) == 0 ]] || { print "NOT CHECKED with the compiler blocked: $name still compiled in its second launch"; ok=1; continue }
    fi
    play $app $name-3 $runs/blocked.sb $match && [[ $(compiles $runs/$name-3) == 0 ]] || ok=1
  done
  return $ok
}
if [[ $what == turn ]]; then # one turn of the game lock: app, folder of the run, matches
  runs=$4; launches $3 ${@:5}; exit
fi

runs=$work/checks/$(date +%m%d-%H%M%S)-$what${3:+-$3-$4}
mkdir -p $runs/frames $work/private
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
before=$(reports)
cd $here
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths"
"$lock" --slot --max 3 --wait 3600 -- cargo build --release --locked -p hn-app --bin boot_h4_gh > $runs/build.log 2>&1 || fail "$(tail -20 $runs/build.log)"
program=$CARGO_TARGET_DIR/release/boot_h4_gh
app=$($fresh make $runs $program)
# This app's own Metal cache, with the driver's small programs, stays readable (P2.6).
grep -v 'com\\.apple\\.metal(fe)' tools/step0-shaders/no-compile.sb > $runs/blocked.sb
print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))' >> $runs/blocked.sb
grep -q MTLCompiler $runs/blocked.sb

part_program() {
  [[ $(lipo -archs $program) == arm64 ]] || { lipo -info $program; return 1 }
  otool -L $program | tail -n +2 > $runs/otool.log
  ! grep -vE '^	(/usr/lib/|/System/Library/)' $runs/otool.log || return 1
  nm -u $program > $runs/imports.log
  no_network $program || return 1
  ! codesign -d --entitlements - $program 2>/dev/null | grep -q 'allow-jit\|unsigned-executable' || return 1
  cargo tree -p hn-app -e normal --prefix none --format '{p}|{l}' | sort -u > $runs/licences.log
  licences_ok $runs/licences.log || return 1
  pass "arm64 only, $(wc -l < $runs/otool.log | tr -d ' ') libraries, all macOS's own; no way to the network among $(wc -l < $runs/imports.log | tr -d ' ') imports; no JIT permission; $(wc -l < $runs/licences.log | tr -d ' ') crates, 0 GPL, LGPL or without a licence"
  python3 tools/halo3-only/scan.py . > $runs/halo3-only.log || { cat $runs/halo3-only.log; return 1 }
  pass "$(tail -1 $runs/halo3-only.log)"
}
part_tests() {
  local crates=(-p hn-app -p hn-h4 -p hn-groundhog -p hn-d3d11)
  cargo fmt -p hn-app --check || return 1
  cargo clippy --release --locked $crates --all-targets -- -D warnings > $runs/clippy.log 2>&1 || { tail -40 $runs/clippy.log; return 1 }
  # hn-app's other program is Halo 3's and needs its code.
  { cargo test --release --locked $crates[3,-1] && cargo test --release --locked -p hn-app --bin boot_h4_gh } > $runs/tests.log 2>&1 || { grep -E 'panicked|FAILED|failed|error' $runs/tests.log | head -20; return 1 }
  (cd offline/hn-h4-gh-pipelines && cargo clippy -q --release --all-targets -- -D warnings && cargo test --release) >> $runs/tests.log 2>&1 || { tail -20 $runs/tests.log; return 1 }
  pass "formatted, no lints, $(awk '/^test result: ok/ {n += $4} END {print n}' $runs/tests.log) tests"
}
part_memory() {
  local pid tries=0
  while ! grep -qs '^\[app\] .*: Playing' $runs/halo4-118-1.log; do
    # The run's compile count is written when it has ended: then this line is not going to come.
    [[ ! -e $runs/halo4-118-1.compiler.txt ]] || { print "halo4 118 ended without playing"; return 1 }
    (( (tries += 1) < 1200 )) || { print "halo4 118 did not start playing"; return 1 }
    sleep 0.5
  done
  pid=$(app_pid $app) && vmmap -w $pid > $runs/vmmap.log 2>&1 || true
  (( $(grep -c ' r-x/' $runs/vmmap.log) > 0 )) || { print "vmmap saw nothing"; return 1 }
  ! grep -E ' [r-]wx/' $runs/vmmap.log || return 1
  pass "during a match 0 of $(grep -cE ' [r-][w-][x-]/' $runs/vmmap.log) memory regions are both writable and runnable"
}

bad=() jobs_of=() names=()
matches=($starters); [[ $what == sweep ]] && matches=("${(@)all[${3:-1},${4:--1}]}")
if [[ $what == short ]]; then
  for part in program tests memory; do part_$part > $runs/$part.txt 2>&1 & jobs_of+=($!); names+=($part); done
fi
# Several maps in each turn of the Mac's one game lock.
while (( $#matches )); do
  lockf -k -t 7200 $build/halo-game.lock $here/checks/BOOT-H4-GH.zsh $work turn $app $runs "${(@)matches[1,12]}" || bad+=(matches)
  matches=("${(@)matches[13,-1]}")
done
for (( i = 1; i <= $#jobs_of; i++ )); do wait $jobs_of[i] || bad+=($names[i]); cat $runs/$names[i].txt; done
sleep 2 # a report is written a moment later
new_reports=$(comm -13 <(print -r -- $before) <(reports) | our_reports)
[[ -z $new_reports ]] || bad+=("new reports: $new_reports")
print "left: $runs and $(getconf DARWIN_USER_CACHE_DIR)${${app:t}:r}"
(( $#bad == 0 )) || fail "${(u)bad}"
pass "0 crash reports, 0 GPU restarts"
print "PASSED BOOT-H4-GH ($what${3:+, maps $3 to $4})"
