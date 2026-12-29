#!/bin/zsh
# The last check of the one app with all seven games, once for each version, 45 minutes at most. Exit 0: everything below
# passed. Exit 3: nothing failed, but the Mac was too slow to judge a match, and the round is open until it has been played again.
# usage: checks/final-gate.zsh [all | build | software | archives | recordings | games [NAME...] | list]
#        all: everything, the games by what changed since the last version that passed (checks/changed.py). Whatever has passed
#        with this very app is not done again, so after a stop or a repair of a check the same command goes on.
#        HN_PLACES=3: at most three games at once (4). HN_MINUTES=45: no further map begins 4 minutes before that
# needs, in the main project's build folder: the converted engines (*-objs), the pipelines (*-archive), step0-reference; and
#        the player's collection, which is only read
# leaves: build/final/{Halo Native.app, frames, logs, passed, pieces}, and checks/last-passed.json, to be committed. What it
#        makes to run the games goes again. With HN_KEEP_METAL_CACHE=1 macOS's Metal caches of the app copies stay.
#
# Its parts, what each alone catches and how long it takes: checks/README.md.
# The match runs are unseen and silent, each in an app copy of its own that Apple's driver has never seen, with private
# folders of its own. One for each game is played three times, always without a network, without Rosetta and without the
# right to write into the player's folders:
#   1  the driver may still make its own small programs for clears and copies. Looked at with vmmap.
#   2  nothing may be compiled.
#   3  only if 2 compiled nothing: the compiler is out of reach as well.
# Nothing is timed, and nothing here is expected to crash: a stop is an exit code.
#
# One run at a time for all copies of the project, and only with the app that was built from this copy's sources. The last
# lines name what was NOT checked: read them before you call anything finished.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
source ${0:A:h}/lib/gate.zsh
self=${0:A} here=${0:A:h:h}
B=$(git -C $here rev-parse --path-format=absolute --git-common-dir); B=${HN_BUILD:-${B:h}/build}
W=$B/final logs=$B/final/logs frames=$B/final/frames app="$B/final/Halo Native.app"
program="$app/Contents/MacOS/Halo Native" parts="$app/Contents/Resources" recorder=$W/recorder
halo="$HOME/Desktop/Projects/Halo"
collection="$halo/Library/Halo The Master Chief Collection"
lock="$HOME/bin/build-lock.zsh"
reference=$B/step0-reference fresh=$here/tools/step0-shaders/fresh-app.sh
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:/opt/homebrew/bin:$PATH" CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR=${HN_FINAL_TARGET:-$W/target} RUST_MIN_STACK=16777216
s=$B/shared-objs
libs=($B/h3-objs/libhalo3.a $B/odst-objs/libhalo3odst.a $B/reach-objs/libhaloreach.a $B/h4-objs/libhalo4.a $B/gh-objs/libgroundhog.a
  $B/h1-objs/slots11-13/*.a $B/h2-objs/slots10-14-16/*.a $s/libbink2w64.a $s/libwaves_{l360,q10,waveshell_xbox,waveslibdll}.a)
sealed=3b46b5052b05bcb0aad5a5742da4e45a4261333af93e7441e5d27733f67fd2f6
export HN_PLACES=${HN_PLACES:-4}; places=$HN_PLACES
export HN_SLOTS=$places
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
cd $here

# name | engine | players | mode | map | rules | steps | pictures at | more words. Halo CE and Halo 2 count 60 steps for each
# second by the clock. One for each game, and which kind it is stands in changed.py. Every other map and kind: random-play.py.
# "h2-33-view" presses View after the film, which changes to the Anniversary graphics: Metropolis (33) has the lit smoke.
# "h2-33-still" stands still there: steady.py looks whether they came (one picture before View) and nothing comes and goes.
jobs=(
  "h1-mp-4p|halo1|4|3|20|game_variants/01_slayer.bin|900|800|--smooth"
  "h2-33-view|halo2|1|1|33||2100|800,2000|--smooth"
  "h2-33-still|halo2|1|1|33||1070|940,1000,1006,1012,1018,1024,1030,1036,1042,1048,1054|"
  "h3-coop-4p|halo3|4|1|70||1200|600,1100|--smooth"
  "odst-ff-4p|halo3odst|4|5|168|game_variants/odst_ff_standard_1set.bin|900|800|--insertion 4"
  "reach-mp-4p|haloreach|4|3|192|game_variants/slayer_054.bin|900|800|"
  "h4-mp-4p|halo4|4|3|118|game_variants/H4_SLAYER_132.bin|1100|1000|--smooth"
  "gh-mp-4p|groundhog|4|3|155|game_variants/H2A_100_100_Slayer_BASE_TeamSlayer_137.bin|1100|1000|--smooth"
)

part_build() {
  local fonts=$reference/runs/fix1/Game/drive_c/Couch/Fonts
  export HN_GAME_LIBS=${(j/:/)libs}
  (( $#libs == 17 )) || fail "$#libs libraries instead of 17"
  (( $(df -k $B | awk 'END {print $4}') >= 100000000 )) || fail "less than 100 GB free"
  # The same program with the referee's hooks, which record, and the one for playing.
  CARGO_TARGET_DIR=$CARGO_TARGET_DIR/referee cargo build --release --locked --manifest-path referee/hooks/Cargo.toml > $logs/build.log 2>&1 || fail "$(tail -20 $logs/build.log)"
  # The recorder has a target folder of its own: the two builds differ only in features, and in one folder each would undo
  # the other's and link again every time.
  HN_HOOKS_LIB=$CARGO_TARGET_DIR/referee/release/libreferee_hooks.a CARGO_TARGET_DIR=$CARGO_TARGET_DIR/referee-app cargo build --release --locked -p hn-app --bin hn-app --no-default-features >> $logs/build.log 2>&1 || fail "$(tail -20 $logs/build.log)"
  cp -c $CARGO_TARGET_DIR/referee-app/release/hn-app $recorder.new; mv $recorder.new $recorder
  cargo build --release --locked -p hn-app --bin hn-app >> $logs/build.log 2>&1 || fail "$(tail -20 $logs/build.log)"
  rm -f $W/built-from
  [[ ! -e $app ]] || rm -r $app
  crates/hn-app/bundle.zsh $CARGO_TARGET_DIR/release/hn-app $B $fonts $app $halo/work/build $collection > $logs/bundle.log 2>&1 || fail "$(tail $logs/bundle.log)"
  built_from
  pass "one app: $app, $(du -sh $app | cut -f1), program $(shasum -a 256 $program | cut -c1-16)"
}

part_program() {
  local engine
  [[ $(lipo -archs $program) == arm64 ]] || fail "$(lipo -archs $program)"
  otool -L $program | tail -n +2 > $logs/otool.log
  ! grep -vE '^	(/usr/lib/|/System/Library/)' $logs/otool.log || fail "a library that is not macOS's"
  nm -u $program > $logs/imports.log
  [[ -s $logs/imports.log ]] || fail "nm said nothing"
  no_network $program || fail "a way to the network"
  # Defined names only. Not -g: most converted engines are private to the program, and -g would not show them.
  nm -U $CARGO_TARGET_DIR/release/hn-app > $logs/names.log 2>/dev/null
  for engine in halo1 halo2 groundhog halo3 halo3odst haloreach halo4; do
    grep -q " _hn_converted_$engine\$" $logs/names.log || fail "$engine is not in the program"
    [[ -d $parts/Pipelines/$engine ]] || fail "$engine has no pipelines in the app"
  done
  codesign --verify --strict $app || fail "the signature"
  ! codesign -d --entitlements - $app 2>/dev/null | grep -q 'allow-jit\|unsigned-executable\|disable-library' || fail "a right to make code"
  otool -l $program | awk '/segname/ {n = $2} /initprot/ && $2 == "0x00000007" {print n; bad = 1} END {exit bad}' || fail "a part both writable and runnable"
  plutil -extract NSBluetoothAlwaysUsageDescription raw $app/Contents/Info.plist > /dev/null || fail "no words for Bluetooth"
  [[ ! -e $app/Contents/Frameworks ]] && ! find $app -name '*.dylib' -o -name '*.dll' -o -name '*.exe' | grep . || fail "programs or libraries in the app"
  pass "arm64 only, seven engines, $(wc -l < $logs/otool.log | tr -d ' ') libraries, all macOS's own; 0 network functions among $(wc -l < $logs/imports.log | tr -d ' ') imports; no JIT right"
  cargo tree --locked -p hn-app --all-features -e normal,build --prefix none --format '{p}|{l}' | sort -u > $logs/licences.log
  licences_ok $logs/licences.log || fail "a licence"
  pass "$(wc -l < $logs/licences.log | tr -d ' ') crates, 0 GPL, LGPL or without a licence"
  python3 -I tools/halo3-only/scan.py . > $logs/halo3-only.log || fail "$(<$logs/halo3-only.log)"
  pass "$(tail -1 $logs/halo3-only.log)"
}

# As on the job's page: the sums of all files of the referee in git, in order, summed.
part_seal() {
  local files=("${(@f)$(git ls-files referee)}")
  [[ $#files == 64 && $(shasum -a 256 $files | shasum -a 256 | cut -d' ' -f1) == $sealed ]] || fail "the referee has changed ($#files files)"
  pass "referee: 64 files, $sealed"
}
# What it compares with lies outside git and cannot be made again.
part_recordings() {
  local said
  said=$(checks/recordings.py $reference) || fail "$said"
  pass "$said"
}
# How complete a list is belongs into ARCHIVES.zsh too, where it has just been written.
part_archives() { checks/ARCHIVES.zsh --app $app }
part_guards() {
  checks/guards.py > $logs/guards.log 2>&1 || fail "$(tail -20 $logs/guards.log)"
  pass "the checks refuse what they must: $(sed -n 's/^Ran \([0-9]* tests\).*/\1/p' $logs/guards.log)"
}
part_software() {
  cargo fmt --all -- --check > /dev/null || fail "format"
  python3 -I checks/STRICT.py || fail "a game that would not stop at a missing piece"
  cargo clippy --workspace --all-targets --locked -- -D warnings > $logs/clippy.log 2>&1 || fail "$(tail -40 $logs/clippy.log)"
  cargo clippy -p hn-app --all-targets --all-features --locked -- -D warnings >> $logs/clippy.log 2>&1 || fail "$(tail -40 $logs/clippy.log)"
  cargo test --workspace --locked --no-fail-fast > $logs/tests.log 2>&1 || fail "$(grep -E 'panicked|FAILED|failed|^error' $logs/tests.log | head -20)"
  pass "formatted, no lints, $(awk '/^test result: ok/ {n += $4; i += $8} END {print n " tests, " i " left out by their own mark"}' $logs/tests.log)"
}

boxes() { # folder
  { print '(version 1) (allow default) (deny network*)'
    print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))'
    print "(deny file-write* (subpath \"$halo\") (subpath \"$HOME/Desktop/Games\"))"
  } > $1/open.sb
  # The app's own Metal cache, with the driver's small programs, stays readable (P2.6).
  { cat $1/open.sb; grep '^[(]deny mach-lookup' tools/step0-shaders/no-compile.sb } > $1/blocked.sb
  grep -q MTLCompiler $1/blocked.sb || fail "the sandbox does not name the compiler"
}
compiles() { sed -n 's/^compiles: //p' $1.compiler.txt }

# Holds one slot. Prints its lines at the end.
part_job() {
  local name=$1 run=$2 row f k code box out copy watcher last script=script.csv launches=(1 2 3)
  [[ $name != *-view ]] || script=view.csv
  [[ $name != *-still ]] || { script=still.csv; launches=(1) }
  row=${(M)jobs:#$name\|*}
  f=("${(@s:|:)row}")
  (( $#f == 9 )) || fail "no job is called $name"
  mkdir -p $run/$name/private; boxes $run/$name
  copy=$($fresh make $run/$name $program)
  for k in $launches; do
    out=$logs/games/$name-$k code=0 watcher= box=open
    (( k < 3 )) || box=blocked
    if (( k == 1 )); then
      ( while ! grep -qs '^\[app\] .*[Pp]laying' $out.log; do sleep 1; done
        sleep 2; pid=$(app_pid $copy) && vmmap -w $pid > $logs/games/$name.vmmap 2>&1 ) & watcher=$!
    fi
    perl -e 'alarm shift; exec @ARGV' 300 $fresh run $copy $out $run/$name/$box.sb play --strict --engine $f[2] --mute \
      --game $collection --private $run/$name/private --archive $parts/Pipelines --fonts $parts/Fonts \
      --players $f[3] --mode $f[4] --map $f[5] --variant "$f[6]" --end-tick $f[7] --input $run/$script \
      --shots $f[8] --frames $run/$name/frames-$k ${=f[9]} || code=$?
    [[ -z $watcher ]] || { kill $watcher 2>/dev/null || true; wait $watcher 2>/dev/null || true }
    last=$(tail -1 $out.log | cut -c1-200)
    print "$name launch $k: exit $code, compiles $(compiles $out), $(grep -m1 '^played' $out.log | cut -d';' -f1,3,5), $last"
    [[ $code == 0 && $last == 'stop 0: the match is over' ]] && grep -q '^played.* graphics errors 0;' $out.log || fail "$name, launch $k"
    ! grep -q MISSING $out.log || fail "$name: a pipeline is missing from the list"
    (( k == 1 )) || [[ $(compiles $out) == 0 ]] || fail "$name: launch $k compiled; not started with the compiler out of reach"
    judged $f[2] $out.log || fail "$name, launch $k: see the line above"
    [[ $name != *-still ]] || steady "$name, launch $k" $out.log $run/$name/frames-$k/*.png
  done
  grep -q ' r-x/' $logs/games/$name.vmmap || fail "$name: vmmap saw nothing"
  ! grep -E ' [r-]wx/' $logs/games/$name.vmmap || fail "$name: memory that can be both written and run"
  grep -qE '^Code Type: +ARM64' $logs/games/$name.vmmap || fail "$name: not running as an ARM64 program"
  ! grep -E '/libexec/(rosetta|oah)' $logs/games/$name.vmmap || fail "$name: Rosetta is in the program"
  mkdir -p $frames
  for k in $run/$name/frames-$launches[-1]/*.png; do cp $k $frames/$name-${k:t}; done
  # A picture of one color packs into almost nothing. It would mean that nobody saw the game draw.
  for k in $run/$name/frames-$launches[-1]/*.png; do (( $(stat -f %z $k) > 100000 )) || fail "$name: ${k:t} shows nothing"; done
  pass "$name"
}

# Guardian, two players, against the recording of the original game.
part_referee() {
  local run=$1/referee where
  mkdir -p $run/private/halo3-2/autosave; boxes $run
  where=(--game $collection --mute --private $run/private --archive $parts/Pipelines --fonts $parts/Fonts)
  HN_REFEREE_DIR=$run HN_REFEREE_FILMS=$run/private/halo3-2/autosave HN_REFEREE_SEED=4660 HN_REFEREE_END_TICK=2000 \
    HN_REFEREE_SHOT_TICKS=300,900,1500 sandbox-exec -f $run/open.sb $recorder play --strict $where --input $reference/input-a.csv \
    > $logs/games/referee.log 2>&1 || fail "$(tail -5 $logs/games/referee.log)"
  python3 referee/compare_runs.py --native $reference/runs/fix1 $run --json $logs/compared.json > /dev/null || fail "$(<$logs/compared.json)"
  python3 -I - $logs/compared.json <<'P' || fail "the referee"
import json, sys
c = json.load(open(sys.argv[1])); f = c["film"]
n, bad, records, wrong = c["ticks_compared"], c["simulation_seed"]["ticks_different"], f["records_compared"], f["records_different"]
print(f"PASS referee: {n - bad:,}/{n:,} seeds, {records - wrong:,}/{records:,} film records")
print("     pictures, by the average of squares: " + ", ".join(f"{k[6:11]}: mean {v['mean']}, 99% {v['99_percent']}" for k, v in c["frames"].items()))
sys.exit((n, bad, records, wrong, c["kinds"][0]) != (2000, 0, 1870, 0, "original"))
P
}

part_games() {
  local names=($@) name bad=() slow=() k
  (( $#names )) || names=(referee ${jobs%%|*})
  [[ -z ${HN_PASSED:-} ]] || for name in $names; do [[ ! -e $HN_PASSED/$name ]] || names=(${names:#$name}); done
  mkdir -p $logs/games
  run=$(mktemp -d $W/run.XXXXXX) mine=$run
  part_script $run/script.csv
  part_script $run/view.csv 900
  part_still $run/still.csv
  zmodload zsh/parameter
  local started=() running=()
  for name in $names; do
    # No more at a time than there are slots.
    while running=(${(M)${(v)jobstates}:#running*}); (( $#running >= places )); do sleep 3; done
    if [[ $name == referee ]]; then set -- referee $run; else set -- job $name $run; fi
    zsh tools/game-slot.zsh --max $places --wait 7200 -- $self --part $@ > $logs/games/$name.txt 2>&1 & started+=($!)
  done
  for (( k = 1; k <= $#names; k++ )); do
    name=$names[k]
    ended $name wait $started[k]
    cat $logs/games/$name.txt
    [[ -z ${HN_PASSED:-} || -n ${(M)bad:#$name} || -n ${(M)slow:#$name} ]] || : > $HN_PASSED/$name
  done
  (( $#bad == 0 )) || fail "games: $bad"
  judged_all games
  pass "$#names of $#names runs"
}

mkdir -p $logs
# Everything in this folder is part_games' own, and so are the Metal caches of its app copies. Not in the function: there
# `exit` ends a trap after the first function it calls.
mine=
trap '[[ -z $mine ]] || { for k in $mine/*/apps/*.app(N); do clean_metal_cache $k; done; rm -rf $mine }' EXIT
asked=${1:-all}
case $asked in
  list) print -l referee ${jobs%%|*}; exit ;;
  --part) part_$2 ${@:3}; exit ;;
  all|build|software|archives|recordings|games) ;;
  *) fail "usage: checks/final-gate.zsh [all | build | software | archives | recordings | games [NAME...] | list]" ;;
esac
alone "$@"
print "$here, $(git rev-parse --short HEAD), $asked, since $(date '+%H:%M')" > $W/gate.txt
before=$(reports) bad=() slow=() ran=($asked)
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths"
slot=("$lock" --slot --max 3 --wait 3600 --)
part() { ended $1 $self --part $@ }
if [[ $asked == all ]] && ! ( same_app ) > /dev/null; then $slot $self --part build; fi
[[ $asked == (build|recordings) ]] || same_app
case $asked in
  build) $slot $self --part build ;;
  software) $self --part guards; $self --part seal; $self --part program; $slot $self --part software ;;
  archives|recordings) part $asked ;;
  games) part games ${@:2} ;;
  all)
    ran=(software archives recordings games saves random)
    passed=$W/passed/$(identity | cut -c1-12)
    mkdir -p $passed; touch $passed/matches
    # A crash report counts until somebody has read it and written its name into reports-of-others, also in the next run.
    [[ -e $passed/reports-before ]] || print -r -- $before > $passed/reports-before
    before=$(sort -u $passed/reports-before $passed/reports-of-others(N))
    [[ -s $passed/seed ]] || print $(( $(date +%s) % 1000000 )) > $passed/seed
    print "seed $(<$passed/seed), receipts in $passed"
    python3 checks/changed.py plan $app $passed/plan --seed $(<$passed/seed) $libs | tee $logs/plan.txt
    for one in guards seal recordings program archives; do begin $one $self --part $one; done
    begin software $slot $self --part software
    export HN_PASSED=$passed
    names=(${(f)"$(<$passed/plan/games)"}) saves=(${(f)"$(<$passed/plan/saves)"}) halo3=(${(f)"$(<$passed/plan/halo3)"})
    (( ! $#names )) || begin games $self --part games $names
    for one in $saves; do begin saves-$one checks/SAVES.zsh --app $app $one; done
    (( ! $#saves )) || begin log-out checks/LOG-OUT.zsh --app $app $saves[-1]
    (( ! $#halo3 )) || begin halo3 checks/H3-FINAL.zsh --app $app $halo3
    # The maps come last, and as many as there is time for.
    [[ -z ${begun[games]:-} ]] || collect games
    [[ ! -s $passed/plan/matches ]] || begin random checks/random-play.py $app --plan $passed/plan/matches --done $passed/matches \
      --seed $(<$passed/seed) --workers $places --until $(( $(date +%s) - SECONDS + (${HN_MINUTES:-45} - 4) * 60 ))
    for one in ${(k)begun}; do collect $one; done ;;
esac
sleep 5 # macOS writes a report a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
[[ -z $new ]] || bad+=("new crash reports: $new")
if [[ $asked != recordings ]]; then
  if ( same_app ); then pass "the app is still the one that was built from this copy"; else bad+=("the app itself"); fi
  installed
fi
[[ $asked != all ]] || times
unchecked $ran
(( $#bad == 0 )) || fail "$bad"
pass "0 new crash reports"
judged_all "final-gate ($asked)"
if [[ $asked == all ]]; then
  if [[ -z $(git status --porcelain -- crates offline Cargo.toml Cargo.lock) ]]; then
    python3 checks/changed.py passed $passed/plan $(git rev-parse HEAD) $passed/matches
  else
    print "NOT WRITTEN DOWN as passed: the app was built from something that is not committed"
  fi
fi
print "PASSED final-gate ($asked), in $SECONDS s. That is not everything: see NOT CHECKED above"
