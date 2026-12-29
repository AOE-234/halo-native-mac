#!/bin/zsh
# Check: a checkpoint outlives the two bad ends that nobody can press. Exit 0: both passed.
# usage: checks/LOG-OUT.zsh [--app PATH] [GAME]    GAME: halo1 halo2 halo3 halo3odst haloreach halo4 (halo3). About two minutes
# needs: a finished Halo Native.app (default: build/final), and the player's collection, which is only read
# leaves: build/log-out/DATE with the logs. Its private folders are made up
#
#   log-out  the Mac logs out in the middle of a mission: the match gets SIGTERM, only the program that was started here. It
#            ends by itself in order within 1.6 seconds, its last checkpoint is on the disk, and a new match goes on from it
#   full     no checkpoint can be written, as on a full disk: the match says so and goes on, although its log cannot be
#            written either
# Unseen and silent. Nothing here is expected to crash: a stop is an exit code. NOT CHECKED: a real log-out, a power cut.
set -eu -o pipefail
here=${0:A:h:h}
source $here/checks/lib/common.zsh
build=${HN_BUILD:-$(git -C $here rev-parse --path-format=absolute --git-common-dir)/../build}; build=${build:A}
halo="$HOME/Desktop/Projects/Halo"
fresh=$here/tools/step0-shaders/fresh-app.sh
fail() { print -r -- "FAILED: $*"; exit 1 }
zmodload zsh/datetime

app="$build/final/Halo Native.app" game=halo3
while (( $# )); do
  case $1 in
    --app) [[ -n ${2:-} ]] || fail "--app needs a path"; app=${2:A}; shift 2 ;;
    *) game=$1; shift ;;
  esac
done
typeset -A at=(halo1 "0 0" halo2 "31 0" halo3 "70 0" halo3odst "168 1" haloreach "180 1" halo4 "104 1") # mission, rally point
[[ -n ${at[$game]:-} ]] || fail "no missions in: $game"
parts="$app/Contents/Resources" where=(${=at[$game]})
[[ -x "$app/Contents/MacOS/Halo Native" ]] || fail "no app at $app"
mkdir -p $build/log-out
work=$(mktemp -d $build/log-out/$(date +%m%d-%H%M%S).XXXXXX)
mkdir -p $work/private $work/full
{ print '(version 1) (allow default) (deny network*)'
  print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))'
  print "(deny file-write* (subpath \"$halo\") (subpath \"$HOME/Desktop/Games\") (subpath \"$HOME/Library/Application Support/Halo Native\"))"
} > $work/box.sb
awk 'BEGIN {for (t = 60; t < 1500; t += 90) for (up = 0; up < 2; up++) for (s = 0; s < 2; s++)
  print t + 15 * up "," s (up ? ",0,0,0,0,20000,0,0" : ",32768,0,0,0,0,0,0")}' > $work/input.csv
words=(play --strict --engine $game --mode 1 --map $where[1] --insertion $where[2] --players 2 --variant "" --mute
  --game "$halo/Library/Halo The Master Chief Collection" --archive "$parts/Pipelines" --fonts "$parts/Fonts" --input $work/input.csv)
slot=(zsh $here/tools/game-slot.zsh --max ${HN_PLACES:-4} --wait 7200 --)
copy=$($fresh make $work "$app/Contents/MacOS/Halo Native")
trap 'clean_metal_cache $copy; [[ $copy != $work/apps/* ]] || rm -rf $work/apps' EXIT
before=$(reports)
print "commit $(git -C $here rev-parse HEAD), $app, logs in $work"

$slot perl -e 'alarm shift; exec @ARGV' 420 $fresh run $copy $work/told $work/box.sb "${words[@]}" --private $work/private --seconds 200 & match=$!
until grep -qs '^\[app\] .*Playing, step' $work/told.log; do
  kill -0 $match 2>/dev/null || fail "the match did not begin: $(tail -2 $work/told.log 2>/dev/null)"
  sleep 0.5
done
sleep 25
pid=$(app_pid $copy) || fail "no match to tell: $(tail -2 $work/told.log)"
since=$EPOCHREALTIME code=0
kill -TERM $pid
while kill -0 $pid 2>/dev/null; do sleep 0.02; done
took=$(( EPOCHREALTIME - since ))
wait $match || code=$?
printf 'log-out: ended after %.2f s, exit %d: %s\n' $took $code "$(grep -a '^stop' $work/told.log | tail -1)"
(( code == 0 && took <= 1.6 )) || fail "not in order, or too late"
save="$work/private/Saved games/$game-$where[1].save"
[[ -s $save ]] || fail "no checkpoint on the disk"
cp $save $work/kept.save
$slot perl -e 'alarm shift; exec @ARGV' 420 $fresh run $copy $work/on $work/box.sb "${words[@]}" --private $work/private --seconds 12 --resume $work/kept.save ||
  fail "the match after it: $(tail -2 $work/on.log)"
grep -q 'going on from a saved game' $work/on.log && grep -q '^played.* graphics errors 0;' $work/on.log && moves $work/on.log ||
  fail "it does not go on from the checkpoint"
print "PASS log-out"

# A folder that takes no file, as on a full disk, and a log that nobody takes. (A match does not begin without the folder.)
mkdir -m 500 "$work/full/Saved games"
$slot sandbox-exec -f $work/box.sb zsh -c '"$@" 2> >(exec true) > $0' $work/full.log $copy/Contents/MacOS/probe "${words[@]}" --private $work/full --seconds 20 ||
  fail "a match ends when it cannot save: $(tail -2 $work/full.log)"
grep -q 'this checkpoint is not saved' $work/full.log || fail "nobody was told that the checkpoint is not saved"
grep -q '^played.* graphics errors 0;' $work/full.log && moves $work/full.log || fail "it did not go on"
print "PASS full disk"
sleep 2 # a report is written a moment later
new=$(new_reports "$before" | our_reports)
[[ -z $new ]] || fail "new crash reports: $new"
print "PASSED LOG-OUT: $game"
