#!/bin/zsh
# game-slot.zsh: lets 3 (at most 4) isolated, unseen, silent game runs go side by side.
#
# usage: tools/game-slot.zsh [--max N] [--wait 3600] -- CMD...
#        tools/game-slot.zsh --drain [--wait 1800] -- CMD...   for a timed run that already has halo-game.lock and
#        build-lock --exclusive: waits until the slot runs have ended, holds all four slots, then runs CMD.
#   --max N    how many may run at once: 1 to 4. Default 3, or 2 if the Mac has under 48 GB or under half free.
#              4 is for sweeps that ask for it.
#   --wait S   give up after S seconds without a free slot (default 3600)
#
# ONLY for right-or-wrong runs that are headless, --mute and time nothing. Each needs its own app copy
# (tools/step0-shaders/fresh-app.sh make) and its own --private and referee folders: this script cannot see that.
# Never for --window, --exclusive, stress, screen, timing, frame-rate or memory runs: those stay behind build/halo-game.lock and
# build-lock.zsh --exclusive. Heavy builds still go through build-lock.zsh --slot (it may be inside CMD or around
# this script).
#
# A slot is a lockf lock on build/halo-game-slot-<k>.lock, held until CMD and everything it started have ended.
# Before taking one it waits while the player plays (Halo Couch, Smash Couch, BO2 Couch, Steam, ~/Desktop/Games) and
# while an exclusive timing run holds build-lock. A run already started is not stopped if the player starts to play.
# A run behind the older build/halo-game.lock can be one more game beside these. Timed runs keep both kinds out: they
# hold build-lock --exclusive, which stops new slot runs here, and use --drain for those already going.
# Proofs (work/reports/50 and 54): 2 and 4 Halo 3 runs side by side kept the reference seeds and film;
# 2.6 GB max RSS each (4.7 GB footprint).
#
# Exit: CMD's own; 2 refused; 75 no slot within --wait. CMD finds its slot number in HN_GAME_SLOT.
set -eu -o pipefail
zmodload zsh/datetime
source ${0:A:h:h}/checks/lib/common.zsh

refuse() { print -ru2 -- "REFUSED: $*"; exit 2 }
max= wait_secs=3600 drain=0
while (( $# )); do
  case $1 in
    --max) (( $# > 1 )) || refuse "--max needs a number"; max=$2; shift 2 ;;
    --wait) (( $# > 1 )) || refuse "--wait needs seconds"; wait_secs=$2; shift 2 ;;
    --drain) drain=1; shift ;;
    --exclusive) refuse "--exclusive runs are timed: use build-lock.zsh --exclusive and build/halo-game.lock" ;;
    --) shift; break ;;
    *) refuse "unknown option $1 (the command goes after --)" ;;
  esac
done
if [[ -z $max ]]; then
  max=2
  free=$(memory_pressure -Q 2>/dev/null | sed -n 's/.*free percentage: *\([0-9]*\)%.*/\1/p') || free=
  if (( $(sysctl -n hw.memsize) >= 48 * 1024 ** 3 )) && [[ $free == <50-100> ]]; then max=3; fi
fi
[[ $max == [1-4] ]] || refuse "--max is 1 to 4, not $max"
[[ $wait_secs == <-> ]] || refuse "--wait takes whole seconds, not $wait_secs"
(( $# )) || refuse "give a command after --"
(( drain )) || for word in "$@"; do
  [[ $word != (--exclusive|--window|--fullscreen|screen|memory|timing|stress|--stress) ]] ||
    refuse "'$word' means a visible or timed run, which may not share the Mac"
done

# The main project's build folder, the same from every worktree.
common=$(git -C ${0:A:h} rev-parse --path-format=absolute --git-common-dir)
build=${common:h}/build
mkdir -p $build

deadline=$(( EPOCHSECONDS + wait_secs ))

if (( drain )); then
  held=()
  for k in 1 2 3 4; do
    exec {fd}>>$build/halo-game-slot-$k.lock
    until /usr/bin/lockf -s -t 0 $fd; do
      if (( EPOCHSECONDS >= deadline )); then
        print -ru2 -- "game-slot: gave up after ${wait_secs}s, slot $k is still running"
        exit 75
      fi
      sleep 0.5
    done
    held+=($fd)
  done
  exec "$@"
fi

# Why no run may start now, or nothing.
busy() {
  local game pid
  if game=$(busy_games); then print -r -- "a game or Steam is open: ${game:t}"; return 0; fi
  local mark=${COVE_BUILD_LOCK_DIR:-/private/tmp/cove-build-locks}/exclusive.lock/pid
  if [[ -r $mark ]]; then
    pid=$(<$mark)
    if [[ $pid == <-> ]] && kill -0 $pid 2>/dev/null; then print "an exclusive timing run is on"; fi
  fi
}

said= why=
while true; do
  why=$(busy)
  if [[ -z $why ]]; then
    for (( k = 1; k <= max; k++ )); do
      exec {fd}>>$build/halo-game-slot-$k.lock
      # The lock belongs to the open file, so it stays with this shell and then with CMD.
      if /usr/bin/lockf -s -t 0 $fd; then
        # A timed run may have begun between the look above and taking the slot.
        why=$(busy)
        if [[ -n $why ]]; then exec {fd}>&-; break; fi
        export HN_GAME_SLOT=$k
        exec "$@"
      fi
      exec {fd}>&-
    done
    [[ -n $why ]] || why="all $max slots are taken"
  fi
  [[ $why == $said ]] || { print -ru2 -- "game-slot: waiting, $why"; said=$why }
  if (( EPOCHSECONDS >= deadline )); then
    print -ru2 -- "game-slot: gave up after ${wait_secs}s, $why"
    exit 75
  fi
  # Each look starts about ten programs. Ten in line that looked twice a second took half of the processor (27 Dec).
  sleep $(( 4 + RANDOM % 3 ))
done
