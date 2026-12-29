#!/bin/zsh
# Check: nobody loses a checkpoint by what they press between two matches. Exit 0: every mission asked for passed.
# usage: checks/SAVES.zsh [--app PATH] [--workers N] [GAME...]    GAME: halo1 halo2 halo3 halo3odst haloreach halo4 (all)
#        about four minutes for each game, N of them at a time (2)
# needs: a finished Halo Native.app (default: build/final), and the player's collection, which is only read
# leaves: build/saves/DATE with the log of every match. Its private folders are made up, and go again.
#
# With the lobby's own code (crates/hn-menu/examples/lobby-run.rs) and the app's own match program, unseen and silent:
#   two players play for 45 seconds and return    their checkpoint is remembered byte for byte
#   one of them presses PLAY AGAIN and returns    it is still there, although this match saved one of its own
#   Continue, for two                             goes on from exactly that one
#   Restart                                       from the beginning, and it is still there
# Until 27 December PLAY AGAIN wrote over it (R03-01), and no check pressed anything between two matches. Until 28 December
# it still did if less than a minute had been played, as here, and this check hid that: it changed the note to ten minutes.
# NOT CHECKED here: the lobby's window, the pause menu's own buttons (its Restart and Return are only their exit codes), a
# full disk, a power cut. Nothing here is expected to crash: a stop is an exit code.
set -eu -o pipefail
self=${0:A} here=${0:A:h:h}
source $here/checks/lib/common.zsh
build=${HN_BUILD:-$(git -C $here rev-parse --path-format=absolute --git-common-dir)/../build}; build=${build:A}
halo="$HOME/Desktop/Projects/Halo"
game="$halo/Library/Halo The Master Chief Collection"
lock="$HOME/bin/build-lock.zsh"
fresh=$here/tools/step0-shaders/fresh-app.sh
fail() { print -r -- "FAILED: $*"; exit 1 }

# lobby-run calls this for every match, with REQUEST SECONDS NAME. HN_SAVES_RUN is the mission's folder.
if [[ ${1:-} == --match ]]; then
  run=$HN_SAVES_RUN out=$HN_SAVES_RUN/$4
  zsh $here/tools/game-slot.zsh --max ${HN_PLACES:-4} --wait 7200 -- \
    perl -e 'alarm shift; exec @ARGV' 420 $fresh run $HN_SAVES_COPY $out $run/box.sb play --strict --request $2 --mute --seconds $3 \
    --game "$game" --private $run/private --archive "$MENU/Pipelines" --fonts "$MENU/Fonts" --menu "$MENU" \
    --input $run/input.csv || { code=$?; tail -2 $out.log | cut -c1-300; exit $code }
  # The whole judgement of a match, sound too, is made where matches are played for their own sake. Here: it was one.
  grep -q '^played.* graphics errors 0;' $out.log && moves $out.log || { print "$4: not a good match"; exit 1 }
  exit 0
fi

typeset -A missions=(halo1 0 halo2 31 halo3 70 halo3odst 168 haloreach 180 halo4 104)
app="$build/final/Halo Native.app" games=() workers=2
while (( $# )); do
  case $1 in
    --app) [[ -n ${2:-} ]] || fail "--app needs a path"; app=${2:A}; shift 2 ;;
    --workers) [[ ${2:-} == <1-4> ]] || fail "--workers is 1 to 4"; workers=$2; shift 2 ;;
    *) [[ -n ${missions[$1]:-} ]] || fail "no missions in: $1"; games+=($1); shift ;;
  esac
done
(( $#games )) || games=(halo1 halo2 halo3 halo3odst haloreach halo4)
program="$app/Contents/MacOS/Halo Native"
[[ -x $program ]] || fail "no app at $app"
export MENU="$app/Contents/Resources" COLLECTION=$game CARGO_NET_OFFLINE=true PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$build/saves/target}

mkdir -p $build/saves
work=$(mktemp -d $build/saves/$(date +%m%d-%H%M%S).XXXXXX)
place=("$lock" --slot --max 3 --wait 7200 --); [[ -z ${HN_HAS_SLOT:-} ]] || place=()
[[ -n ${HN_LOBBY_RUN:-} ]] ||
  $place cargo build --locked --manifest-path $here/Cargo.toml -p hn-menu --example lobby-run > $work/build.log 2>&1 ||
  fail "$(tail -20 $work/build.log)"
lobby=${HN_LOBBY_RUN:-$CARGO_TARGET_DIR/debug/examples/lobby-run}

mission() { # GAME
  local run=$work/$1 code=0
  mkdir -p $run/private
  { print '(version 1) (allow default) (deny network*)'
    print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))'
    print "(deny file-write* (subpath \"$halo\") (subpath \"$HOME/Desktop/Games\") (subpath \"$HOME/Library/Application Support/Halo Native\"))"
  } > $run/box.sb
  # Everybody presses Y now and then: it leaves an opening film. Then they walk.
  awk 'BEGIN {for (t = 60; t < 1500; t += 90) for (up = 0; up < 2; up++) for (s = 0; s < 2; s++)
    print t + 15 * up "," s (up ? ",0,0,0,0,20000,0,0" : ",32768,0,0,0,0,0,0")}' > $run/input.csv
  local copy=$($fresh make $run "$program")
  # A script of its own is what lobby-run can start.
  print -r -- "#!/bin/zsh
exec zsh ${(qq)self} --match \"\$@\"" > $run/match; chmod +x $run/match
  HN_SAVES_RUN=$run HN_SAVES_COPY=$copy PRIVATE=$run/private \
    $lobby $1 $missions[$1] $run/match play:45:2 play:20:1 continue:20:2 restart:20 || code=$?
  clean_metal_cache $copy
  rm -rf $run/apps $run/private
  return $code
}

before=$(reports) bad=() names=() pids=()
print "commit $(git -C $here rev-parse HEAD), $app, logs in $work"
finish() { # the mission that was begun first
  wait $pids[1] || bad+=($names[1])
  cat $work/$names[1].txt; shift pids names
}
for one in $games; do
  (( $#pids < workers )) || finish
  mission $one > $work/$one.txt 2>&1 & pids+=($!); names+=($one)
done
while (( $#pids )); do finish; done
sleep 2 # a report is written a moment later
new=$(new_reports "$before" | our_reports)
[[ -z $new ]] || bad+=("new crash reports: $new")
(( ! $#bad )) || fail "$bad"
print "PASSED SAVES: $games"
