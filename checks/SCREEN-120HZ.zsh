#!/bin/zsh
# Unified 7-game 120 Hz screen-timing check on ONE batched --exclusive pass.
# usage: checks/SCREEN-120HZ.zsh [--probe | --full] [--repeats N] [--app PATH] [--out DIR] [ENGINE...]
#   --full   (default) 2 x 60 s per scene (condensed overnight Smooth gate)
#   --probe  1 x 15 s per scene (fast triage to see which engines hold 120 Hz on 1 core)
#   --repeats  runs per scene, 1 or more, instead of the 2 or 1 above; the limits stay the same
#   --app    path to Halo Native.app (default: build/final/Halo Native.app)
#   --out    folder for the logs and the matches' private files (default: build/screen-120hz)
#   ENGINE   optional filter: halo3 halo3odst haloreach halo4 groundhog halo1 halo2, or a scene such as h3-storm
#
# Runs on the 3840 x 2160, 120 Hz screen if it is there, or else on all of the biggest 120 Hz screen (a MacBook's own:
# 3456 x 2234), and prints which it was for every run. With --quiet-speakers and --yield (stops cleanly if
# The player touches the Mac). Holds halo-game.lock + build-lock.zsh --exclusive for ONE batched
# pass so no other builds contend. Zero crash reports allowed.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
build=$(git -C $here rev-parse --path-format=absolute --git-common-dir); build=${build:h}/build
halo="$HOME/Desktop/Projects/Halo"
lock="$HOME/bin/build-lock.zsh"
judge=$here/checks/screen-120hz-judge.py
script=$here/checks/h3-tour.csv
game="$halo/Library/Halo The Master Chief Collection"

repeats=2
asked=
window_secs=60
app="$build/final/Halo Native.app"
out=$build/screen-120hz
filters=()
orig_args=("$@")   # the loop below uses "$@" up; the locked re-run needs all of it
while (( $# )); do
  case $1 in
    --full) repeats=2; window_secs=60; shift ;;
    --probe) repeats=1; window_secs=15; shift ;;
    --repeats)
      [[ ${2:-} == [1-9]* && $2 != *[^0-9]* ]] || { print -ru2 -- "--repeats needs a number from 1 up"; exit 2 }
      asked=$2; shift 2 ;;
    --app)
      [[ -n ${2:-} ]] || { print -ru2 -- "--app needs the path to Halo Native.app"; exit 2 }
      app=$2; shift 2 ;;
    --out)
      [[ -n ${2:-} ]] || { print -ru2 -- "--out needs a folder"; exit 2 }
      out=${2:a}; shift 2 ;;
    --help|-h) sed -n '2,14p' $0; exit 0 ;;
    *) filters+=($1); shift ;;
  esac
done
repeats=${asked:-$repeats}

program="$app/Contents/MacOS/Halo Native"
parts="$app/Contents/Resources"
[[ -x $program ]] || { print -ru2 "MISSING app: $program"; exit 2 }
where=(--game $game --archive $parts/Pipelines --fonts $parts/Fonts --menu $parts)
run_secs=$(( window_secs + 6 ))
logs=$out/logs
private=$out/runtime
mkdir -p $logs $private


# Format: "LABEL ENGINE WALL_CLOCK EXTRA_ARGS..."
scenes=(
  "h3-guardian-4p halo3 0 --mode 3 --map 81 --players 4"
  "h3-valhalla-4p halo3 0 --mode 3 --map 89 --players 4"
  "h3-storm-4p halo3 0 --mode 1 --map 73 --players 4 --variant ''"
  "odst-tayari-ff-4p halo3odst 0 --mode 5 --map 168 --insertion 4 --players 4 --variant game_variants/odst_ff_standard_1set.bin"
  "reach-countdown-4p haloreach 0 --mode 3 --map 192 --players 4 --variant game_variants/slayer_054.bin"
  "reach-corvette-ff-4p haloreach 0 --mode 5 --map 211 --insertion 0 --players 4 --variant game_variants/hr_ff_standard_1set.bin"
  "h4-haven-4p halo4 0 --mode 3 --map 118 --players 4 --variant game_variants/H4_SLAYER_132.bin"
  "gh-lockdown-4p groundhog 0 --mode 3 --map 155 --players 4 --variant game_variants/H2A_100_100_Slayer_BASE_TeamSlayer_137.bin"
  "h1-bloodgulch-4p halo1 1 --mode 3 --map 20 --players 4 --variant game_variants/01_slayer.bin"
  "h2-lockout-4p halo2 1 --mode 3 --map 44 --players 4 --variant game_variants/01_slayer.bin"
)

want_engine() {
  (( ! $#filters )) && return 0
  (( $filters[(Ie)$1] || $filters[(Ie)$2] || $filters[(Ie)${2%-4p}] ))
}

run_batch() {
  local before after entry parts_arr label engine wall extra i bad=() ran=0 size sizes=() screens
  before=$(reports)
  print "SCREEN-120HZ: app=$app repeats=$repeats window=${window_secs}s"
  for entry in "${scenes[@]}"; do
    parts_arr=("${(@Q)${(z)entry}}")
    label=$parts_arr[1] engine=$parts_arr[2] wall=$parts_arr[3] extra=("${(@)parts_arr[4,-1]}")
    want_engine $engine $label || continue
    (( ran += 1 ))
    for (( i = 1; i <= repeats; i++ )); do
      local tag="${label}-${i}"
      local csv="$logs/${tag}.csv" log="$logs/${tag}.log"
      mkdir -p "$private/$engine"
      rm -f "$csv" "$log"
      if ! "$program" play --strict --engine "$engine" "${where[@]}" --private "$private/$engine" \
          --window --quiet-speakers --yield --smooth \
          "${extra[@]}" --seconds "$run_secs" --input "$script" --log "$csv" \
          > "$log" 2>&1; then
        if grep -qE 'somebody (is using|used) (the|this) Mac' "$log"; then
          print "STOPPED ${tag}: the player touched the Mac (--yield)"
          bad+=($tag)
          break 2
        fi
        print "FAIL ${tag}: $(tail -2 "$log" | tr '\n' ' ' | cut -c1-220)"
        bad+=($tag)
        continue
      fi
      if grep -qE 'somebody (is using|used) (the|this) Mac' "$log"; then
        print "STOPPED ${tag}: the player touched the Mac (--yield)"
        bad+=($tag)
        break 2
      fi
      if ! grep -q '^played.* graphics errors 0;' "$log"; then
        print "FAIL ${tag}: $(grep -m1 '^played' "$log" || print 'no line "played" in the log')"
        bad+=($tag)
      fi
      print "${tag}: $(grep -oE '(screen|window): .*' "$log" | tr '\n' ';' || print 'no line "screen" in the log')"
      size=$(grep -m1 -oE 'screen: .*' "$log" | grep -m1 -oE '[0-9]{3,}x[0-9]{3,}' | head -1 || true)
      case $size in
        3840x2160) sizes+=("4K (3840x2160)") ;;
        3456x2234) sizes+=("MacBook (3456x2234), NOT 4K") ;;
        *) sizes+=("${size:-unknown screen}, NOT 4K") ;;
      esac
      local jflags=(--seconds "$window_secs")
      (( wall )) && jflags+=(--wall-clock)
      if ! python3 -I "$judge" "${jflags[@]}" "$csv"; then
        bad+=($tag)
      fi
    done
  done
  sleep 2
  after=$(new_reports "$before")
  if [[ -n "$after" ]]; then
    print "FAIL: new macOS crash report(s) detected:"
    print -r -- "$after"
    exit 1
  fi
  (( ran )) || { print "FAILED: no scene matched '$filters'"; exit 1 }
  screens=${(j:; :)${(u)sizes}}
  (( ! $#bad )) || { print "FAILED scenes: $bad (screen: ${screens:-none reached})"; exit 1 }
  print "PASS SCREEN-120HZ on $screens ($ran scenes, 0 crashes)"
}

# A filter that matches no scene is said at once, without waiting for the Mac.
matched=0
for entry in "${scenes[@]}"; do
  words=(${(z)entry}); words=("${(@Q)words}")
  ! want_engine $words[2] $words[1] || matched=1
done
(( matched )) || { print "FAILED: no scene matched '$filters'"; exit 1 }

if [[ -n ${HN_SCREEN_LOCKED:-} ]]; then
  run_batch
else
  exec lockf -k -t 3600 "$build/halo-game.lock" "$lock" --exclusive --wait 1800 -- \
    zsh $here/tools/game-slot.zsh --drain -- env HN_SCREEN_LOCKED=1 "$0" "${orig_args[@]}"
fi
