#!/bin/zsh
# The last check of the one app with all seven games. Exit 0: everything below passed.
# usage: checks/final-gate.zsh [all | build | software | games [NAME...] | list]
# needs, in the main project's build folder: the converted engines (*-objs), the pipelines (*-archive), step0-reference; and
#        the player's collection, which is only read
# leaves: build/final/{Halo Native.app, frames, logs}. What it makes to run the games goes again.
#        With HN_KEEP_METAL_CACHE=1 macOS's Metal caches of the app copies stay.
#
# Each match is unseen and silent, in an app copy of its own that Apple's driver has never seen, with private folders of
# its own, four at a time (tools/game-slot.zsh). It is played three times, always without a network, without Rosetta and
# without the right to write into the player's folders:
#   1  the driver may still make its own small programs for clears and copies. Looked at with vmmap.
#   2  nothing may be compiled.
#   3  only if 2 compiled nothing: the compiler is out of reach as well.
# Nothing is timed, and nothing here is expected to crash: a stop is an exit code.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
self=${0:A} here=${0:A:h:h}
B=$(git -C $here rev-parse --path-format=absolute --git-common-dir); B=${B:h}/build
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
sealed=71aa5bc84ea2b03dd86f04385aed7e4968d1f93995ea03ce1b26dfd5f6505d54
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
cd $here

# name | engine | players | mode | map | rules | steps | pictures at | more words. Halo CE and Halo 2 count 60 steps for each
# second by the clock. A name that ends in "-view" also presses View after the film, which changes to the Anniversary
# graphics and back: Metropolis (33) has the lit smoke, and is classic when its film ends. Halo CE's ten missions press it
# three times, for a press during a film does nothing, so at least one of the three pictures is Anniversary. Look at them.
# Missions of ODST, Reach and Halo 4 begin at a later rally point: their opening films last minutes.
jobs=(
  "h1-coop-4p|halo1|4|1|0||1200|600,1100|--smooth"
  "h1-mp-4p|halo1|4|3|20|game_variants/01_slayer.bin|900|800|--smooth"
  "h1-0-view|halo1|1|1|0||3300|1600,2400,3200|--smooth"
  "h1-1-view|halo1|1|1|1||3300|1600,2400,3200|--smooth"
  "h1-2-view|halo1|1|1|2||3300|1600,2400,3200|--smooth"
  "h1-3-view|halo1|1|1|3||3300|1600,2400,3200|--smooth"
  "h1-4-view|halo1|1|1|4||3300|1600,2400,3200|--smooth"
  "h1-5-view|halo1|1|1|5||3300|1600,2400,3200|--smooth"
  "h1-6-view|halo1|1|1|6||3300|1600,2400,3200|--smooth"
  "h1-7-view|halo1|1|1|7||3300|1600,2400,3200|--smooth"
  "h1-8-view|halo1|1|1|8||3300|1600,2400,3200|--smooth"
  "h1-9-view|halo1|1|1|9||3300|1600,2400,3200|--smooth"
  "h2-coop-4p|halo2|4|1|31||1200|600,1100|--smooth"
  "h2-mp-4p|halo2|4|3|44|game_variants/01_slayer.bin|900|800|--smooth"
  "h2-31|halo2|1|1|31||900|800|--smooth"
  "h2-33-view|halo2|1|1|33||2100|800,2000|--smooth"
  "h2-51|halo2|2|3|51|game_variants/01_slayer.bin|900|800|--smooth"
  "h2-55|halo2|2|3|55|game_variants/01_slayer.bin|900|800|--smooth"
  "h3-coop-4p|halo3|4|1|70||1200|600,1100|--smooth"
  "odst-coop-4p|halo3odst|4|1|168||1500|900,1400|--insertion 1"
  "odst-ff-4p|halo3odst|4|5|168|game_variants/odst_ff_standard_1set.bin|900|800|--insertion 4"
  "reach-coop-4p|haloreach|4|1|180||1500|900,1400|--insertion 1"
  "reach-mp-4p|haloreach|4|3|192|game_variants/slayer_054.bin|900|800|"
  "h4-coop-4p|halo4|4|1|104||1500|1100,1400|--insertion 1 --smooth"
  "h4-ops-4p|halo4|4|2|140|spops_variants/e1_m1_chopperbowl_vehicle_destroy_132.bin|2000|1900|--mission 0 --smooth"
  "h4-mp-4p|halo4|4|3|118|game_variants/H4_SLAYER_132.bin|1100|1000|--smooth"
  "gh-mp-4p|groundhog|4|3|155|game_variants/H2A_100_100_Slayer_BASE_TeamSlayer_137.bin|1100|1000|--smooth"
)
kept=(h1-coop-4p h2-coop-4p h3-coop-4p odst-coop-4p reach-coop-4p h4-coop-4p gh-mp-4p)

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
  [[ ! -e $app ]] || rm -r $app
  crates/hn-app/bundle.zsh $CARGO_TARGET_DIR/release/hn-app $B $fonts $app $halo/work/build $collection > $logs/bundle.log 2>&1 || fail "$(tail $logs/bundle.log)"
  pass "one app: $app, $(du -sh $app | cut -f1)"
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

part_software() {
  cargo fmt --all -- --check > /dev/null || fail "format"
  cargo clippy --workspace --all-targets --locked -- -D warnings > $logs/clippy.log 2>&1 || fail "$(tail -40 $logs/clippy.log)"
  cargo clippy -p hn-app --all-targets --all-features --locked -- -D warnings >> $logs/clippy.log 2>&1 || fail "$(tail -40 $logs/clippy.log)"
  cargo test --workspace --locked --no-fail-fast > $logs/tests.log 2>&1 || fail "$(grep -E 'panicked|FAILED|failed|^error' $logs/tests.log | head -20)"
  pass "formatted, no lints, $(awk '/^test result: ok/ {n += $4; i += $8} END {print n " tests, " i " left out by their own mark"}' $logs/tests.log)"
}

# The four players' script, with Y pressed for a quarter of a second at a few steps: Y leaves an opening film.
# More steps after the file: player 1 presses View there.
part_script() { # file [step...]
  python3 -I - $reference/input-4p.csv $@ <<'P'
import sys
rows, held = [], {}
for line in open(sys.argv[1]):
    if line[0] != "#":
        t, seat, rest = line.strip().split(",", 2)
        rows.append((int(t), int(seat), rest))
rows.sort(key=lambda r: r[0])
out, presses = list(rows), [150, 300, 450, 600]
for seat in range(4):
    for t in presses:
        last = [r[2] for r in rows if r[1] == seat and r[0] <= t + 15]
        out = [r for r in out if not (r[1] == seat and t <= r[0] <= t + 15)]
        out += [(t, seat, "32768,0,0,0,0,0,0"), (t + 15, seat, last[-1] if last else "0,0,0,0,0,0,0")]
for t in map(int, sys.argv[3:]):
    last = [r[2] for r in out if r[1] == 0 and r[0] <= t + 15]
    out = [r for r in out if not (r[1] == 0 and t <= r[0] <= t + 15)]
    out += [(t, 0, "32,0,0,0,0,0,0"), (t + 15, 0, last[-1] if last else "0,0,0,0,0,0,0")]
out.sort(key=lambda r: r[0])
open(sys.argv[2], "w").write("# input-4p.csv with Y at " + str(presses) + ", View at " + str(sys.argv[3:]) + "\n" + "".join(f"{t},{s},{r}\n" for t, s, r in out))
P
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
  local name=$1 run=$2 row f k code box out copy watcher last script=script.csv
  [[ $name != *-view ]] || script=view.csv
  [[ $name != h1-*-view ]] || script=views.csv
  row=${(M)jobs:#$name\|*}
  f=("${(@s:|:)row}")
  (( $#f == 9 )) || fail "no job is called $name"
  mkdir -p $run/$name/private; boxes $run/$name
  copy=$($fresh make $run/$name $program)
  for k in 1 2 3; do
    out=$logs/games/$name-$k code=0 watcher= box=open
    (( k < 3 )) || box=blocked
    if (( k == 1 )); then
      ( while ! grep -qs '^\[app\] .*[Pp]laying' $out.log; do sleep 0.5; done
        sleep 2; pid=$(app_pid $copy) && vmmap -w $pid > $logs/games/$name.vmmap 2>&1 ) & watcher=$!
    fi
    perl -e 'alarm shift; exec @ARGV' 300 $fresh run $copy $out $run/$name/$box.sb play --engine $f[2] --mute \
      --game $collection --private $run/$name/private --archive $parts/Pipelines --fonts $parts/Fonts \
      --players $f[3] --mode $f[4] --map $f[5] --variant "$f[6]" --end-tick $f[7] --input $run/$script \
      --shots $f[8] --frames $run/$name/frames-$k ${=f[9]} || code=$?
    [[ -z $watcher ]] || { kill $watcher 2>/dev/null || true; wait $watcher 2>/dev/null || true }
    last=$(tail -1 $out.log | cut -c1-200)
    print "$name launch $k: exit $code, compiles $(compiles $out), $(grep -m1 '^played' $out.log | cut -d';' -f1,3), $last"
    [[ $code == 0 && $last == 'stop 0: the match is over' ]] && grep -q '^played.* graphics errors 0;' $out.log || fail "$name, launch $k"
    ! grep -q MISSING $out.log || fail "$name: a pipeline is missing from the list"
    (( k == 1 )) || [[ $(compiles $out) == 0 ]] || fail "$name: launch $k compiled; not started with the compiler out of reach"
  done
  grep -q ' r-x/' $logs/games/$name.vmmap || fail "$name: vmmap saw nothing"
  ! grep -E ' [r-]wx/' $logs/games/$name.vmmap || fail "$name: memory that can be both written and run"
  grep -qE '^Code Type: +ARM64' $logs/games/$name.vmmap || fail "$name: not running as an ARM64 program"
  ! grep -E '/libexec/(rosetta|oah)' $logs/games/$name.vmmap || fail "$name: Rosetta is in the program"
  mkdir -p $frames
  for k in $run/$name/frames-3/*.png; do cp $k $frames/$name-${k:t}; done
  # A picture of one color packs into almost nothing. It would mean that nobody saw the game draw.
  for k in $run/$name/frames-3/*.png; do (( $(stat -f %z $k) > 100000 )) || fail "$name: ${k:t} shows nothing"; done
  if (( ${kept[(Ie)$name]} )); then k=($run/$name/frames-3/*.png(On)); cp $k[1] $frames/$name.png; fi
  pass "$name"
}

# Guardian, two players, against the recording of the original game.
part_referee() {
  local run=$1/referee where
  mkdir -p $run/private/halo3-2/autosave; boxes $run
  where=(--game $collection --mute --private $run/private --archive $parts/Pipelines --fonts $parts/Fonts)
  HN_REFEREE_DIR=$run HN_REFEREE_FILMS=$run/private/halo3-2/autosave HN_REFEREE_SEED=4660 HN_REFEREE_END_TICK=2000 \
    HN_REFEREE_SHOT_TICKS=300,900,1500 sandbox-exec -f $run/open.sb $recorder play $where --input $reference/input-a.csv \
    > $logs/games/referee.log 2>&1 || fail "$(tail -5 $logs/games/referee.log)"
  python3 referee/compare_runs.py --native $reference/runs/fix1 $run --json $logs/compared.json > /dev/null || fail "$(<$logs/compared.json)"
  python3 -I - $logs/compared.json <<'P' || fail "the referee"
import json, sys
c = json.load(open(sys.argv[1])); f = c["film"]
n, bad, records, wrong = c["ticks_compared"], c["simulation_seed"]["ticks_different"], f["records_compared"], f["records_different"]
print(f"PASS referee: {n - bad:,}/{n:,} seeds, {records - wrong:,}/{records:,} film records")
sys.exit((n, bad, records, wrong) != (2000, 0, 1870, 0))
P
}

part_games() {
  local names=($@) name bad=() k
  (( $#names )) || names=(referee ${jobs%%|*})
  mkdir -p $logs/games
  run=$(mktemp -d $W/run.XXXXXX) # not local: the trap comes after the function
  # Everything in this folder is this run's own, and so are the Metal caches of the app copies in it.
  trap 'for k in $run/*/apps/*.app(N); do clean_metal_cache $k; done; rm -rf $run' EXIT
  part_script $run/script.csv
  part_script $run/view.csv 900
  part_script $run/views.csv 900 1700 2500
  local started=()
  for name in $names; do
    if [[ $name == referee ]]; then set -- referee $run; else set -- job $name $run; fi
    zsh tools/game-slot.zsh --max 4 --wait 7200 -- $self --part $@ > $logs/games/$name.txt 2>&1 & started+=($!)
  done
  for (( k = 1; k <= $#names; k++ )); do wait $started[k] || bad+=($names[k]); cat $logs/games/$names[k].txt; done
  (( $#bad == 0 )) || fail "games: $bad"
  pass "$#names of $#names runs"
}

mkdir -p $logs
case ${1:-all} in
  list) print -l referee ${jobs%%|*}; exit ;;
  --part) part_$2 ${@:3}; exit ;;
  all|build|software|games) ;;
  *) fail "usage: checks/final-gate.zsh [all | build | software | games [NAME...] | list]" ;;
esac
before=$(reports) bad=()
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths"
slot=("$lock" --slot --max 3 --wait 3600 --)
case ${1:-all} in
  build) $slot $self --part build ;;
  software) $self --part seal; $self --part program; $slot $self --part software ;;
  games) ( part_games ${@:2} ) || bad+=(games) ;;
  all)
    $slot $self --part build
    $slot $self --part software > $logs/software.txt 2>&1 & software=$!
    for part in seal program; do $self --part $part || bad+=($part); done
    ( part_games ) || bad+=(games)
    wait $software || bad+=(software); cat $logs/software.txt ;;
esac
sleep 5 # macOS writes a report a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
[[ -z $new ]] || bad+=("new crash reports: $new")
(( $#bad == 0 )) || fail "$bad"
pass "0 new crash reports"
print "PASSED final-gate (${1:-all}), in $SECONDS s"
