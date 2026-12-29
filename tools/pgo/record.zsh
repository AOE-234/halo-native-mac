#!/bin/zsh
# Records what the engines call in a match with four players, for tools/relift-coop-engines.zsh to lay their code out by.
# usage: tools/pgo/record.zsh BUILD APP WORK ENGINE...     ENGINE: h4 gh reach
#   BUILD  gets BUILD/pgo-profiles/NAME.profdata; its other engines and companions go into the program that records
#   APP    a finished Halo Native.app: only its pipelines, letters and menu are used
#   WORK   an empty or missing folder for all the rest, about 1 GB. It stays: delete it when the profiles are good
# The matches are silent, without a window and a clock: counting is not timing, so they may run while the Mac is in use.
# Record again after every change in convert/ or crates/hn-coop/rules.txt. About eight minutes for three engines.
# Profiles come from the player's own game files: they stay in the build folder and never go into git.
set -eu -o pipefail
setopt no_bg_nice  # zsh lowers what it starts beside itself, and the matches are to run as they always do
here=${0:A:h:h:h}
(( $# >= 4 )) || { sed -n '3,6s/^# //p' ${0:A}; exit 2 }
build=${1:A} app=${2:A} work=${3:A} engines=(${@:4})
fail() { print -r -- "FAILED: $*"; exit 1 }
[[ -d $build/shared-objs && -d $app/Contents/Resources/Pipelines ]] || fail "no build folder or no app"
[[ ! -e $work || -z "$(ls -A $work)" ]] || fail "$work is not empty"
[[ $work != *' '* ]] || fail "no spaces in $work: the compiler gets it in a list of words"
(( $(df -g $build | awk 'NR==2 {print $4}') >= 100 )) || fail "less than 100 GB free"
lock="$HOME/bin/build-lock.zsh"
game="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH" CARGO_NET_OFFLINE=true RUST_MIN_STACK=16777216
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$work/target}
mkdir -p $work $build/pgo-profiles
cd $here

# folder, name, engine of the app, words of the match
typeset -A archive=(h4 h4-objs/libhalo4.a gh gh-objs/libgroundhog.a reach reach-objs/libhaloreach.a)
typeset -A name=(h4 halo4 gh groundhog reach haloreach)
typeset -A match=(
  h4 '--mode 3 --map 118 --variant game_variants/H4_SLAYER_132.bin'
  gh '--mode 3 --map 155 --variant game_variants/H2A_100_100_Slayer_BASE_TeamSlayer_137.bin'
  reach '--mode 3 --map 192 --variant game_variants/slayer_054.bin'
)
for e in $engines; do [[ -n ${name[$e]:-} ]] || fail "no engine $e"; done

HN_ENGINE_FLAGS=-fprofile-generate tools/relift-coop-engines.zsh $work $engines
clang -arch arm64 -O2 -Wall -Wextra -fprofile-generate -c tools/pgo/dump.c -o $work/dump.o
s=$build/shared-objs
libs=($build/{h3-objs/libhalo3,odst-objs/libhalo3odst,reach-objs/libhaloreach,h4-objs/libhalo4,gh-objs/libgroundhog}.a $build/h1-objs/slots11-13/*.a
  $build/h2-objs/slots10-14-16/*.a $s/libbink2w64.a $s/libwaves_{l360,q10,waveshell_xbox,waveslibdll}.a)
for e in $engines; do libs[(ie)$build/$archive[$e]]=$work/$archive[$e]; done
libs+=($work/dump.o "$(clang -print-runtime-dir)/libclang_rt.profile_osx.a")
[[ $libs[-1] != *:* ]] || fail "a colon in $libs[-1]"
HN_GAME_LIBS=${(j/:/)libs} "$lock" --slot --max 3 --wait 3600 -- cargo build --release --locked -p hn-app --bin hn-app
program=$work/recorder; cp -c $CARGO_TARGET_DIR/release/hn-app $program
parts=$app/Contents/Resources started=()
for e in $engines; do
  mkdir -p $work/private/$e
  HN_FROM=9 HN_DUMP=30 LLVM_PROFILE_FILE=$work/$e.profraw zsh tools/game-slot.zsh --max 4 --wait 3600 -- $program play --strict --engine $name[$e] --mute \
    --game $game --private $work/private/$e --archive $parts/Pipelines --fonts $parts/Fonts --menu $parts --players 4 ${=match[$e]} \
    --seed 4660 --smooth --end-tick 1400 --input checks/h3-tour.csv > $work/$e.log 2>&1 & started+=($!)
done
for (( k = 1; k <= $#engines; k++ )); do
  e=$engines[k]
  wait $started[k] && grep -q '^\[record\] written' $work/$e.log || fail "$e: $(tail -3 $work/$e.log)"
  python3 -I tools/pgo/seen.py $work/$e.profraw $work/$e.profdata
  mv -f $work/$e.profdata $build/pgo-profiles/$name[$e].profdata
done
print "RECORDED: $engines. Now: tools/relift-coop-engines.zsh $build $engines"
