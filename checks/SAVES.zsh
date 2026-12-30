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
#   one player plays, plays again and continues   the same, beside it
# Continue has to go on where the checkpoint was made, for one and for two players, and not at the section's beginning: the
# first match makes a checkpoint at step 1500 (--checkpoint-at), and the match that goes on has to begin there or later.
# Halo 2 still begins again for two: that has to be so, or the lobby's words are wrong. Its checkpoint is kept like any other.
# Until 29 December all but Halo CE began again for two, and no check looked.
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
# goes_on REQUEST: is it a match that goes on from a saved game?
goes_on() { python3 -I -c 'import json, sys; sys.exit(not json.load(open(sys.argv[1])).get("resume"))' $1 }
# went_on MATCH-0.log LOG: the first match's checkpoint was made in play, and LOG's first picture is no earlier than that step.
# At its end a match may hand over an older one once more, so only what comes before that counts: a film refuses a checkpoint.
# Only an engine that counts its own steps can say so. Halo CE and Halo 2 have them in the saved game (steps_in).
went_on() {
  awk '/^\[app\] a checkpoint at step/ {at = $NF} /^\[mcc\] a checkpoint is asked for/ {asked = 1} /^\[mcc\] ending the match/ {asked = 0}
    /^\[app\] saved game in/ && asked && NR == FNR {made = 1} /^picture [0-9]+ at step/ && NR != FNR && !first {first = $5 + 0}
    END {if (!at || !made) {print "the first match made no checkpoint in play"; exit 1}
      print "it goes on at step " first ", and the checkpoint was made at " at; exit !(first >= at)}' $1 $2
}
# steps_in GAME FOLDER: the engine's own count of steps in the newest saved game there (CE 30 a second, Halo 2 60).
typeset -A counter=(halo1 0x47d348 halo2 0x36a0)
steps_in() {
  local newest=($2/**/*.save(.om[1]))
  python3 -I -c 'import struct, sys; print(struct.unpack_from("<I", open(sys.argv[1], "rb").read(), int(sys.argv[2], 0))[0])' $newest $counter[$1]
}

# Films of Reach outlast the first match, and a film refuses a checkpoint: that match alone begins at the first rally point.
typeset -A begins=(haloreach "--insertion 1") asks=(halo2 1700)  # asks: another step than 1500, for the same reason

# lobby-run calls this for every match, with REQUEST SECONDS NAME. HN_SAVES_RUN is the mission's folder.
if [[ ${1:-} == --match ]]; then
  run=$HN_SAVES_RUN out=$HN_SAVES_RUN/$4 more=() on='' counts=${counter[$HN_SAVES_GAME]:-}
  [[ $4 != match-0 ]] || more=(--checkpoint-at ${asks[$HN_SAVES_GAME]:-1500} ${=begins[$HN_SAVES_GAME]:-})
  if goes_on $2; then
    on=1 more=(--shots 1 --frames $out.pictures)
    [[ -z $counts ]] || more=(--checkpoint-at 300)
  fi
  zsh $here/tools/game-slot.zsh --max ${HN_PLACES:-4} --wait 7200 -- \
    perl -e 'alarm shift; exec @ARGV' 420 $fresh run $HN_SAVES_COPY $out $run/box.sb play --strict --request $2 --mute --seconds $3 \
    --game "$game" --private $run/private --archive "$MENU/Pipelines" --fonts "$MENU/Fonts" --menu "$MENU" \
    --input $run/input.csv $more || { code=$?; tail -2 $out.log | cut -c1-300; exit $code }
  # The whole judgement of a match, sound too, is made where matches are played for their own sake. Here: it was one.
  grep -q '^played.* graphics errors 0;' $out.log && moves $out.log || { print "$4: not a good match"; exit 1 }
  saved=$run/private/Saved\ games
  if [[ -n $counts && $4 == match-0 ]]; then
    steps_in $HN_SAVES_GAME $saved > $run/first-steps
  elif [[ -n $counts && -n $on ]]; then
    first=$(<$run/first-steps) now=$(steps_in $HN_SAVES_GAME $saved)
    print "the checkpoint made after it is at the engine's step $now, and the first was at $first"
    # Begun again, Halo 2's film runs and refuses the second one, and the count is that of the mission's start.
    on=$(( now > first + 50 ))
    if [[ $run == *halo2-2 ]]; then
      # Halo 2 begins again for several players. The lobby says so, and their checkpoint is kept.
      (( ! on )) || { print "Halo 2 goes on for two: take Progress::begins_again out, and this"; exit 1 }
      print "Halo 2 began again for two, as the lobby says"
    else (( on && first > 150 )) || exit 1; fi
  elif [[ -n $on ]]; then went_on $run/match-0.log $out.log || exit 1; fi
  exit 0
fi

typeset -A missions=(halo1 0 halo2 35 halo3 70 halo3odst 167 haloreach 180 halo4 106)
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

typeset -A steps=(2 "play:45:2 play:20:1 continue:20:2 restart:20" 1 "play:30:1 play:20:1 continue:10:1")
mission() { # GAME PLAYERS
  local run=$work/$1-$2 code=0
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
  HN_SAVES_RUN=$run HN_SAVES_COPY=$copy HN_SAVES_GAME=$1 PRIVATE=$run/private \
    $lobby $1 $missions[$1] $run/match ${=steps[$2]} || code=$?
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
  { mission $one 1 > $work/$one-1.txt 2>&1 & alone=$!; code=0; mission $one 2 > $work/$one-2.txt 2>&1 || code=$?
    wait $alone || code=1; cat $work/$one-[12].txt; exit $code } > $work/$one.txt & pids+=($!); names+=($one)
done
while (( $#pids )); do finish; done
sleep 2 # a report is written a moment later
new=$(new_reports "$before" | our_reports)
[[ -z $new ]] || bad+=("new crash reports: $new")
(( ! $#bad )) || fail "$bad"
print "PASSED SAVES: $games"
