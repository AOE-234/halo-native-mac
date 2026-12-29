#!/bin/zsh
# Check: match, pause, back to the lobby and on to another game, with a built Halo Native.app. Exit 0: what it says passed.
# usage: checks/LOBBY-SWITCH.zsh [--app PATH]                        unseen and silent: two games, one after the other,
#                                                                    each a program of its own as the lobby starts them.
#                                                                    Then a mission twice from its beginning: the first
#                                                                    run's checkpoint is still there and can be played on
#        checks/LOBBY-SWITCH.zsh [--app PATH] --window A.json B.json  ON THE SCREEN, only while the player is away: lobby, match A
#                                                                    with the pause menu, lobby, match B with it, lobby
# A.json and B.json are Match.json files as the lobby writes them into its private folder; theirs is replaced by ours.
# NOT checked here: choosing a match in the lobby, "Return to lobby" in the pause menu, or the lobby taking the controllers
# back. What the lobby's buttons do to a checkpoint: SAVES.zsh. The app can press them in its window, by --lobby-script and
# --pause-script (crates/hn-app/src/options.rs), which needs the screen and the player away.
set -eu -o pipefail
here=${0:A:h:h}
source $here/checks/lib/common.zsh
build=$(git -C $here rev-parse --path-format=absolute --git-common-dir); build=${build:h}/build
halo="$HOME/Desktop/Projects/Halo"
game="$halo/Library/Halo The Master Chief Collection"
fresh=$here/tools/step0-shaders/fresh-app.sh
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }

lock="$HOME/bin/build-lock.zsh"
app="$build/final/Halo Native.app" window=0 requests=() orig_args=("$@")
while (( $# )); do
  case $1 in
    --app) [[ -n ${2:-} ]] || fail "--app needs a path"; app=${2:A}; shift 2 ;;
    --window) (( $# >= 3 )) || fail "--window needs two Match.json files"; window=1; requests=(${2:A} ${3:A}); shift 3 ;;
    *) fail "usage: checks/LOBBY-SWITCH.zsh [--app PATH] [--window A.json B.json]" ;;
  esac
done
program="$app/Contents/MacOS/Halo Native" parts="$app/Contents/Resources"
[[ -x $program ]] || fail "no app at $app (build it: checks/final-gate.zsh build)"
for file in $requests; do [[ -f $file ]] || fail "no file $file"; done

# On the screen it is the Mac's one game, in the order the timed runs take their locks: the game lock, the whole Mac (no
# new unseen run starts), then every game slot (the unseen runs already going have ended).
if (( window )) && [[ -z ${HN_LOBBY_LOCKED:-} ]]; then
  exec lockf -k -t 3600 "$build/halo-game.lock" "$lock" --exclusive --wait 1800 -- \
    zsh $here/tools/game-slot.zsh --drain -- env HN_LOBBY_LOCKED=1 zsh ${0:A} "${orig_args[@]}"
fi

work=$build/lobby-switch
mkdir -p $work
run=$(mktemp -d $work/$(date +%m%d-%H%M%S).XXXXXX)
mkdir $run/private
copy=
trap '[[ -z $copy ]] || clean_metal_cache "$copy"; rm -rf $run/apps' EXIT
trap 'exit 130' INT TERM
# No network, no Rosetta, nothing written into the player's folders.
{ print '(version 1) (allow default) (deny network*)'
  print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))'
  print "(deny file-write* (subpath \"$halo\") (subpath \"$HOME/Desktop/Games\"))"
} > $run/box.sb
copy=$($fresh make $run "$program")
where=(--game "$game" --private $run/private --archive $parts/Pipelines --fonts $parts/Fonts --menu $parts)

# step NAME VERB OPTIONS...: one program, to its end.
# An unseen run takes a game slot, which waits while the player plays or a timed run is on. On the screen the locks above hold.
slot=(); (( window )) || slot=(zsh $here/tools/game-slot.zsh --wait 3600 --)
step() {
  local name=$1; shift
  $slot $fresh run $copy $run/$name $run/box.sb "$@" || fail "$name: $(tail -3 $run/$name.log)"
}
played() { # NAME: the match ran to where it was told to, and drew without errors
  grep -q '^played.* graphics errors 0;' $run/$1.log && tail -1 $run/$1.log | grep -q '^stop 0:' ||
    fail "$1: $(tail -3 $run/$1.log)"
  pass "$1: $(grep -m1 '^played' $run/$1.log | cut -d';' -f1,3)"
}
lobby() { # NAME
  step $1 lobby --strict $where --seconds 15
  grep -q '^lobby: ready true' $run/$1.log || fail "$1: the lobby was not ready: $(tail -3 $run/$1.log)"
  pass "$1: $(grep -m1 '^lobby:' $run/$1.log)"
}
paused_match() { # NAME REQUEST
  step $1 play --strict --request $2 $where --window --quiet-speakers --yield --menu-at 300 --seconds 30
  ! grep -qE 'somebody (is using|used) (the|this) Mac' $run/$1.log || fail "$1: stopped, somebody is using the Mac"
  grep -q 'the menu is open' $run/$1.log && grep -q 'the menu is closed' $run/$1.log || fail "$1: the pause menu did not open and close"
  played $1
}

before=$(reports)
print "commit $(git -C $here rev-parse HEAD), $app, logs in $run"
if (( window )); then
  ! busy_games > /dev/null || fail "a game is open"
  lobby lobby-1
  paused_match match-a $requests[1]
  lobby lobby-2
  paused_match match-b $requests[2]
  lobby lobby-3
else
  # Once: it gets every game in the app ready.
  step get-ready get-ready $where
  for engine in halo3 haloreach; do
    step $engine play --strict --engine $engine $where --mute --end-tick 600
    played $engine
  done
  # Nobody loses a checkpoint by starting its mission again.
  saves="$run/private/Saved games"
  # Quoted below, or zsh leaves the empty word out.
  mission=(play --strict --engine halo3 $where --mute --mode 1 --map 70 --players 1 --variant "" --end-tick 600)
  step mission-1 "${mission[@]}"; played mission-1
  first=$(shasum -a 256 < $saves/halo3-70.save) || fail "mission-1 left no checkpoint"
  step mission-2 "${mission[@]}"; played mission-2
  older=($saves/older/halo3-70-*.save(N))
  (( $#older == 1 )) && [[ $(shasum -a 256 < $older) == $first ]] || fail "the first run's checkpoint is lost: $older"
  step mission-on "${mission[@]}" --resume $older; played mission-on
  pass "the checkpoint of the first run lies in older, byte for byte, and the game goes on from it"
fi
sleep 2 # a report is written a moment later
new=$(new_reports "$before" | our_reports)
[[ -z $new ]] || fail "new crash reports: $new"
pass "0 new crash reports"
(( window )) && print "NOT CHECKED: choosing in the lobby, leaving a match from the pause menu, controllers coming back" ||
  print "NOT CHECKED: the lobby, the pause menu and the way back to the lobby (need the screen: --window)"
print "PASSED LOBBY-SWITCH ($( (( window )) && print on screen || print unseen part only))"
