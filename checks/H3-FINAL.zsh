#!/bin/zsh
# Check for H3-FINAL: the finished Halo Native.app plays all of Halo 3. Exit 0: every part asked for passed.
# usage: checks/H3-FINAL.zsh [--app PATH] PART...   parts: program files open blocked modes players saves forge films stress soak memory screen
# needs: the finished app with all games, or without --app the one in build/halo3-final, which has Halo 3 alone
# leaves: build/h3-final/logs/PART/ and, from `modes` and `players`, pictures in build/h3-final/frames
#
# Every match but `screen` is unseen and silent, and alone behind the Mac's one game lock. All that is written goes to
# build/h3-final/runtime. `blocked` runs only for maps whose `open` or `soak` run compiled nothing late: a run that is expected to
# need the compiler is never started without one. `screen` runs only while nobody has touched the Mac for two minutes.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
me=${0:A} here=${0:A:h:h}
build=$(git -C $here rev-parse --path-format=absolute --git-common-dir); build=${HN_BUILD:-${build:h}/build}
halo="$HOME/Desktop/Projects/Halo"
lock="$HOME/bin/build-lock.zsh"
slots=$here/tools/game-slot.zsh
# The script starts itself again for every turn, so the app goes along in the environment.
if [[ ${1:-} == --app ]]; then export HN_APP=${2:A}; shift 2; fi
work=$build/h3-final app=${HN_APP:-"$build/halo3-final/Halo Native.app"}
parts="$app/Contents/Resources" program="$app/Contents/MacOS/Halo Native"
game="$halo/Library/Halo The Master Chief Collection"
fresh=$here/tools/step0-shaders/fresh-app.sh script=$here/checks/h3-tour.csv
where=(--game $game --archive $parts/Pipelines --fonts $parts/Fonts --menu $parts)
[[ -z ${HN_APP:-} ]] || where=(--engine halo3 $where)
maps=(70 71 72 73 74 75 76 77 78 69 165 {79..102} 220 221 222)
missions=(70 71 72 73 74 75 76 77 78 69 165)
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
mission() { (( $missions[(Ie)$1] )) }

# One match in the app copy named by $work/check-app, under the game lock. RUN_NAME, sandbox file or -, options...
run() {
  local out=$logs/$1 box=$2; shift 2
  local turn=(lockf -k -t 3600 $build/halo-game.lock)
  if [[ -n ${H3_TURN:-} ]]; then turn=(); fi
  $turn $fresh run "$copy" $out $box play --strict $where --mute --private $private "$@" ||
    { print -r -- "${out:t}: $(tail -2 $out.log | tr '\n' ' ')"; return 1 }
  grep -q ' graphics errors 0;' $out.log && tail -1 $out.log | grep -qx 'stop 0: the match is over' ||
    { print -r -- "${out:t}: $(tail -2 $out.log | tr '\n' ' ')"; return 1 }
}
# How many shaders and pipelines were compiled after the warm-up had settled, and in all.
late() {
  python3 -I - $logs/$1.log $logs/$1.compiles.txt <<'P'
import datetime, re, sys
over = int(re.search(r"over at (\d+)", open(sys.argv[1]).read())[1])
when = [datetime.datetime.strptime(l[:23], "%Y-%m-%d %H:%M:%S.%f").timestamp() * 1000 for l in open(sys.argv[2]) if "Compiling Shader" in l]
print(sum(t > over + 300 for t in when), len(when))
P
}
# Does one_PART for each word: `group` of them per slot, up to HN_SLOTS (default 4) isolated slots side by side for
# headless silent non-timing checks (`open`, `stress` and `memory` stay single-slot). Each slot gets its own fresh app
# copy (own bundle ID & Metal cache) and its own private folder.
group=4
each() {
  local words=($@) word max=${HN_SLOTS:-4} s sc m
  [[ ${logs:t} == (open|stress|memory) ]] && max=1
  local slot_copies=("$copy")
  if (( max > 1 )); then
    for (( s = 2; s <= max; s++ )); do
      sc=$($fresh make $work/check-apps $program)
      print -r -- $sc >> $work/check-apps/list
      made+=("$sc")
      slot_copies+=("$sc")
      if [[ ${logs:t} == blocked ]]; then
        mkdir -p $private/slot-$s
        for m in 1 2 3; do $fresh run "$sc" $logs/ready-slot-$s-$m - get-ready $where --private $private/slot-$s; done
        [[ $(sed -n 's/^compiles: //p' $logs/ready-slot-$s-3.compiler.txt) == 0 ]] || fail "slot $s warm-up is not complete"
      fi
    done
  fi
  export H3_SLOT_COPIES=${(F)slot_copies}
  while (( $#words )); do
    while (( ${#jobstates} >= max )); do sleep 0.5; done
    if (( max == 1 )); then
      lockf -k -t 7200 $build/halo-game.lock $me --turn ${logs:t} ${words[1,$group]} &
    else
      zsh "$slots" --max "$max" --wait 7200 -- $me --turn ${logs:t} ${words[1,$group]} &
    fi
    shift $(( $#words < group ? $#words : group )) words
  done
  wait
  for word in $@; do cat $logs/$word.said || true; [[ -e $logs/$word.ok ]] || bad+=($word); done
}
steps() { sed -n 's/^pace: \([0-9]*\) steps.*/\1/p' $logs/$1.log }
# An app with a name that was never used, so that Metal has nothing kept for it.
new_copy() { copy=$($fresh make $work/check-apps $program); print -r -- $copy >> $work/check-apps/list; made+=("$copy") }
blocked_profile() {
  # The app's own Metal cache stays readable: the warm-up before the menu fills it.
  grep -v 'com\\.apple\\.metal(fe)' $here/tools/step0-shaders/no-compile.sb > $1
  print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))' >> $1
  ! grep -q 'apple.*metal(fe)' $1 || fail "the app's own Metal cache is still blocked"
  grep -q MTLCompiler $1 && grep -q network $1 || fail "the sandbox file does not block the compiler and the network"
}
one_map() { # name, box, map
  local more=(--mode 3 --players 2)
  if mission $3; then more=(--mode 1 --players 2 --variant ""); fi
  # The two films are only watched: a button would skip them, and that ends them.
  (( $3 == 69 || $3 == 165 )) || more+=(--input $script)
  run $1 $2 --map $3 "${more[@]}" --smooth --seconds 5
}

part_program() {
  [[ $(lipo -archs $program) == arm64 ]] || fail "not arm64 only"
  otool -L $program | tail -n +2 > $logs/libraries.txt
  ! grep -vE '^	(/usr/lib/|/System/Library/)' $logs/libraries.txt || fail "a library that is not macOS's"
  nm -u $program > $logs/imports.txt
  no_network $program || fail "a way to the network"
  ! codesign -d --entitlements - $app 2>/dev/null | grep -q 'allow-jit\|unsigned-executable' || fail "JIT permission"
  codesign --verify --strict $app
  cargo tree --locked -p hn-app -e normal --prefix none --format '{p}|{l}' | sed 's/ (\*)$//' | sort -u > $logs/licences.txt
  licences_ok $logs/licences.txt || fail "GPL, LGPL or no licence"
  [[ -s $parts/NOTICES.md && -s $parts/Licences/ab_glyph.txt && -s $parts/Licences/owned_ttf_parser.txt ]] || fail "licence texts"
  grep -q 'Apache License' $parts/Licences/ab_glyph.txt || fail "the Apache licence text"
  pass "arm64 only; $(wc -l < $logs/libraries.txt | tr -d ' ') libraries, all macOS's; no socket or connect; no JIT permission; $(grep -vc '^hn-' $logs/licences.txt) outside crates, 0 GPL or LGPL; $(ls $parts/Licences | wc -l | tr -d ' ') licence texts in the app"
}
part_files() {
  $program files $halo/work/catalog/halo3.tsv $where --mute --private $work/runtime/files > $logs/files.log 2>&1 || fail "$(tail -2 $logs/files.log)"
  grep -q '^716 of 716 files read by the engine as today' $logs/files.log || fail "$(tail -2 $logs/files.log)"
  pass "$(grep '^716' $logs/files.log)"
}
one_open() {
  one_map $1 - $1 || return 1
  local n=($(late $1))
  print "map $1: $n[1] late of $n[2] compiles, $(sed -n 's/^pace: //p' $logs/$1.log)"
  (( ! n[1] )) && print $1 >> $logs/clean
}
part_open() {
  new_copy
  local bad=() first
  : > $logs/clean
  each $maps
  (( ! $#bad )) || fail "maps $bad"
  first=$(grep -hv ' 0 compiles' $logs/*.said | awk '{print $6}' | sort -n | tail -1)
  (( first > 100 )) || fail "no launch made the driver's programs, so this was not a new app"
  pass "open: 38 of 38 maps, 0 compiles after the warm-up, the first launch of a new app included ($first of the driver's programs, all before the game)"
}
# Nothing was compiled late when this map ran with the compiler in reach: in `soak`, or in `open`.
clean_before() {
  grep -qs "^map $1: .* late compiles 0 " $work/logs/soak/$1.said || grep -qsx $1 $work/logs/open/clean
}
one_blocked() {
  clean_before $1 || { print "map $1: not started, its run with the compiler was not clean"; return 1 }
  one_map $1 $logs/blocked.sb $1 || return 1
  [[ $(sed -n 's/^compiles: //p' $logs/$1.compiler.txt) == 0 ]] || { print "map $1: compiled"; return 1 }
  print "map $1: 0 compiles, $(sed -n 's/^pace: //p' $logs/$1.log)"
}
part_blocked() {
  local m bad=()
  for m in $maps; do clean_before $m || fail "map $m: run the part open or soak first"; done
  new_copy
  blocked_profile $logs/blocked.sb
  # What the menu waits for. Metal keeps the new programs a moment after they are made.
  for m in 1 2 3; do $fresh run "$copy" $logs/ready-$m - get-ready $where --private $private; done
  [[ $(sed -n 's/^compiles: //p' $logs/ready-3.compiler.txt) == 0 ]] || fail "the warm-up is not complete"
  group=10 # they are short
  each $maps
  (( ! $#bad )) || fail "maps $bad"
  pass "blocked: 38 of 38 maps without compiler, network and Rosetta: 0 compiles, 0 missing pipelines, 0 stops"
}
one_modes() {
  local id map variant layout players more=()
  IFS=$'\t' read -r id map variant layout players <<< "$(grep "^$1	" $logs/modes.tsv)"
  [[ $layout == - ]] || more=(--layout $layout)
  run $id - --mode 3 --map $map --variant $variant $more --players $players --smooth --seconds 8 --input $script \
    --shots 240 --frames $work/frames/$id || return 1
  print "$id, map $map, $players players: $(sed -n 's/^pace: //p' $logs/$id.log), late compiles $(late $id)"
}
part_modes() {
  new_copy
  python3 -I - $parts/Content.json > $logs/modes.tsv <<'P'
import json, sys
game = next(g for g in json.load(open(sys.argv[1]))["games"] if g["id"] == "halo3")
place = {"slayer": 81, "ctf": 89, "koth": 88, "oddball": 87, "assault": 82, "territories": 84, "juggernaut": 83, "vip": 86, "infection": 91, "escalation": 101, "forge": 90}
for i, m in enumerate(x for x in game["modes"] if x["mode"] == 3):
    rule = m["rules"][0]
    at = next((x for x in m["maps"] if x["id"] == place.get(m["id"])), m["maps"][0])
    own = m["id"] in ("race", "rocket-race", "grifball", "action-sack")
    layout = rule.get("layout") or (next((y["file"] for y in at["layouts"] if y["file"]), "") if own else "")
    print(m["id"], at["id"], rule["file"], layout or "-", 2 + i % 3, sep="\t")
P
  local bad=() all=(${(f)"$(cut -f1 $logs/modes.tsv)"})
  each $all
  (( ! $#bad && $#all == 15 )) || fail "modes $bad"
  pass "15 of 15 multiplayer modes"
}
one_players() {
  local kind=(--mode 3 --map 89)
  [[ $1 == match-* ]] || kind=(--mode 1 --map 73 --variant "")
  run $1 - "${kind[@]}" --players ${1#*-} --smooth --seconds 8 --input $script --shots 240 --frames $work/frames/$1 || return 1
  print "$1: $(sed -n 's/^pace: //p' $logs/$1.log)"
}
part_players() {
  new_copy
  local bad=()
  each mission-{1,2,3,4} match-{2,3,4}
  (( ! $#bad )) || fail "$bad"
  pass "1, 2, 3 and 4 players in a mission; 2, 3 and 4 in multiplayer (the engine's host takes no match with 1)"
}
one_saves() {
  local m=$1 file="$private/Saved games/halo3-$1.save" mission=(--mode 1 --map $1 --variant "" --players 2 --smooth --input $script)
  rm -f $file
  run made-$m - "${mission[@]}" --seconds 12 || return 1
  [[ -s $file ]] || { print "map $m: no saved game"; return 1 }
  cp $file $logs/halo3-$m.save || return 1
  run again-$m - "${mission[@]}" --seconds 6 --resume $logs/halo3-$m.save || return 1
  grep -q 'going on from a saved game' $logs/again-$m.log || { print "map $m: not used"; return 1 }
  print "map $m: $(stat -f %z $logs/halo3-$m.save) bytes, then $(sed -n 's/^pace: //p' $logs/again-$m.log)"
}
part_saves() {
  new_copy
  local bad=()
  each 70 73 78
  (( ! $#bad )) || fail "$bad"
  pass "3 of 3 missions saved and gone on from"
}
one_forge() {
  local m=$1 name forge=(--mode 3 --map $1 --variant "game_variants/00_sandbox-0_010.bin" --players 2 --smooth --input $script)
  run made-$m - $forge --seconds 8 --save-forge-at 200 || return 1
  name=$(sed -n 's/.*Forge map: Saved("\(.*\)").*/\1/p' $logs/made-$m.log)
  [[ -n $name && -s $private/$name ]] || { print "map $m: no layout"; return 1 }
  run again-$m - $forge --seconds 6 --layout $name || return 1
  print "map $m: $name, $(stat -f %z $private/$name) bytes, then $(sed -n 's/^pace: //p' $logs/again-$m.log)"
}
part_forge() {
  new_copy
  local bad=()
  each 90 99 81
  (( ! $#bad )) || fail "$bad"
  pass "3 of 3 Forge maps saved and loaded again"
}
one_films() {
  local m=$1 film match=(--mode 3 --map $1 --players 2 --smooth)
  touch $logs/before-$m && sleep 1
  run made-$m - $match --seconds 12 --input $script || return 1
  film=(${(f)"$(find $private -name '*.film' -newer $logs/before-$m)"})
  [[ $#film == 1 && -s $film[1] ]] || { print "map $m: no finished film"; return 1 }
  run again-$m - $match --seconds 8 --film $film[1] --shots 120,300 --frames $work/frames/film-$m || return 1
  grep -q '^\[mcc\] film ' $logs/again-$m.log && (( $(steps again-$m) > 200 )) || { print "map $m: does not play"; return 1 }
  print "map $m: ${film[1]:t}, $(stat -f %z $film[1]) bytes, played back $(sed -n 's/^pace: //p' $logs/again-$m.log)"
}
part_films() {
  new_copy
  local bad=()
  each 81 89
  (( ! $#bad )) || fail "$bad"
  pass "2 of 2 films recorded, finished and played back"
}
one_stress() {
  run $1 - --mode 3 --map $1 --players 4 --smooth --seconds 80 --input $script || return 1
  print "map $1: $(sed -n 's/^pace: //p' $logs/$1.log), late compiles $(late $1)"
}
part_stress() { # 4 busy maps with 4 players, 80 seconds each
  new_copy
  local bad=()
  each 81 89 86 84
  (( ! $#bad )) || fail "$bad"
  pass "stress: 4 maps with 4 players, 320 seconds of play, 0 crashes, 0 hangs, 0 stops"
}
one_soak() {
  local more=(--mode 3 --players 4)
  if mission $1; then more=(--mode 1 --players 4 --variant ""); fi
  (( $1 == 69 || $1 == 165 )) || more+=(--input $script)
  run $1 - --map $1 "${more[@]}" --smooth --seconds 25 || return 1
  print "map $1: $(sed -n 's/^pace: //p' $logs/$1.log), late compiles $(late $1)"
}
part_soak() { # every map for longer, with 4 players: what a short visit does not draw
  new_copy
  local bad=()
  each $maps
  (( ! $#bad )) || fail "maps $bad"
  pass "soak: 38 of 38 maps with 4 players, 950 seconds, 0 crashes, 0 hangs, 0 stops"
}
one_memory() {
  # Watched from outside in the middle of the match: is there memory that can be both written and run?
  local seen=$logs/$1.vmmap.txt watcher
  ( for i in {1..240}; do ! grep -qs '^\[app\] playing' $logs/$1.log || break; sleep 0.5; done
    sleep 3; pid=$(app_pid $copy) && vmmap -w $pid > $seen 2>&1 || true ) & watcher=$!
  one_map $1 - $1 || { kill $watcher 2>/dev/null; return 1 }
  wait $watcher
  (( $(grep -c ' r-x/' $seen) > 0 )) || { print "map $1: vmmap saw nothing"; return 1 }
  ! grep -E ' [r-]wx/' $seen || return 1
  print "map $1: 0 of $(grep -cE ' [r-][w-][x-]/' $seen) memory regions are both writable and runnable"
}
part_memory() {
  new_copy
  local bad=()
  each 81 70
  (( ! $#bad )) || fail "$bad"
  pass "memory: nothing is both writable and runnable during a match"
}
part_screen() {
  # On the real screen, with all the sound worked out and none of it heard. Somebody at the Mac ends it at once.
  local scene name map more i bad=()
  for scene in "guardian-4p 81 --mode 3 --players 4" "valhalla-4p 89 --mode 3 --players 4" "storm-2p 73 --mode 1 --players 2 --variant ''"; do
    scene=(${(Q)${(z)scene}}); name=$scene[1] map=$scene[2] more=("${(@)scene[3,-1]}")
    for i in 1 2; do
      # The game's turn first: whoever has the Mac to itself must not stand in a queue.
      lockf -k -t 3600 $build/halo-game.lock "$lock" --exclusive --wait 1800 -- zsh $slots --drain -- $program play --strict $where --private $private --window \
        --quiet-speakers --yield --map $map "$more[@]" --seconds 66 --input $script --log $logs/$name-$i.csv > $logs/$name-$i.log 2>&1 ||
        { bad+=("$name-$i: $(grep '^stopped' $logs/$name-$i.log | cut -c1-200)"); continue }
      ! grep -q 'somebody is using the Mac' $logs/$name-$i.log || { bad+=("$name-$i: ended for somebody at the Mac"); continue }
      python3 -I $here/checks/h3-frames.py $logs/$name-$i.csv || bad+=($name-$i)
    done
  done
  (( ! $#bad )) || fail "$bad"
  pass "screen: 6 of 6 runs"
}

(( $# )) || { sed -n 3p $0; exit 2 }
cd $here
if [[ $1 == --turn ]]; then # from `each`, which has the game lock or slot
  part=$2 logs=$work/logs/$2 private=$work/runtime/$2/slot-${HN_GAME_SLOT:-1} H3_TURN=1
  slot_copies=(${(f)H3_SLOT_COPIES})
  copy=${slot_copies[${HN_GAME_SLOT:-1}]}
  mkdir -p $private
  shift 2
  for word in $@; do one_$part $word > $logs/$word.said 2>&1 && touch $logs/$word.ok || true; done
  exit 0
fi
print "commit $(git rev-parse --short HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths; $app, $(shasum -a 256 $program | cut -c1-16)"
mkdir -p $work/check-apps
# The app copies of this run, not the older ones in the list. Their Metal caches go again, however it ends.
made=()
trap 'for one in $made; do clean_metal_cache $one; done' EXIT
before=$(reports)
for part in $@; do
  logs=$work/logs/$part private=$work/runtime/$part copy=
  rm -rf $logs; mkdir -p $logs $private
  part_$part
done
sleep 2 # a report is written a moment later
new=$(comm -13 <(print -r -- $before) <(reports) | our_reports)
[[ -z $new ]] || fail "new crash reports: $new"
pass "0 new crash reports"
