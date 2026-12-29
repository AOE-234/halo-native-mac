#!/bin/zsh
# BOOT-ODST-REACH: Halo 3: ODST and Halo: Reach as native programs, each started for real, unseen and silent.
# usage: checks/BOOT-ODST-REACH.zsh PART      parts, in the order they need each other:
#   lift      converts and compiles both engines again, with exceptions and our rules for groups and pace (minutes)
#   odst_archive, reach_archive   the pipelines of all maps (6,954; 52,383 in shards), and the startup texts
#   build     the program
#   program   what it is linked with, and the licences
#   tests     format, lints, tests
#   sweep odst|reach   starts every map
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
self=${0:A} here=${0:A:h:h}
B=$(git -C $here rev-parse --path-format=absolute --git-common-dir); B=${B:h}/build
W=$B/boot-odst-reach logs=$B/boot-odst-reach/logs
lock="$HOME/bin/build-lock.zsh"
G="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH" PYTHONDONTWRITEBYTECODE=1
export CARGO_TARGET_DIR=$W/target CARGO_NET_OFFLINE=true
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
mkdir -p $logs
cd $here

part=${1:-}
[[ $part == (lift|odst_archive|reach_archive|build|program|tests|sweep|batch) ]] || fail "usage: checks/BOOT-ODST-REACH.zsh PART"
(( $(df -g $B | awk 'NR==2 {print $4}') > 100 )) || fail "less than 100 GB free"
if [[ $part == (lift|odst_archive|reach_archive|build|tests) && -z ${HN_HAS_SLOT:-} ]]; then
  exec "$lock" --slot --max 3 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} "$@"
fi
program=$CARGO_TARGET_DIR/release/boot_odst_reach fresh=$here/tools/step0-shaders/fresh-app.sh
couch="$HOME/Desktop/Projects/Halo/work/build/Content.json"

part_lift() {
  tools/relift-coop-engines.zsh $B odst reach
  pass "both engines converted and compiled"
}

# The tools, and the list of one game made anew from its maps.
tools() {
  source $here/offline/hn-build/airconv/env.zsh $B
  hlsl=$B/odst-reach/texts dxbc=$B/odst-reach/compiled build=$CARGO_TARGET_DIR/release/hn-build
  cargo build -q --release --locked -p hn-build -p hn-metal --features hn-build/airconv --bin hn-build --example stage
  cargo build -q --release --locked -p hn-odst-reach-pipelines
  rm -rf $W/list-$1
  $CARGO_TARGET_DIR/release/hn-odst-reach-pipelines $1 $G/$2/maps $hlsl $dxbc $W/list-$1 > $logs/$1-list.log
  grep "$3" $logs/$1-list.log || fail "$(tail -1 $logs/$1-list.log)"
}

# As checks/ODST-FULL-ARCHIVE.zsh: its own second part then loads the result in fresh apps.
part_odst_archive() {
  local hlsl dxbc build total=6954 next=$B/odst-archive.new out=$B/odst-archive load=$W/odst-load.zsh v
  v=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
  tools odst halo3odst "^ODST: $total pipelines from 11 maps"
  rm -rf $next $W/metallibs; mkdir $next
  $build convert $W/list-odst/pipelines.json $W/list-odst/shaders.pack $next/odst.package $W/metallibs > $logs/odst-convert.log 2>&1 ||
    fail "$(tail -5 $logs/odst-convert.log)"
  grep "^$total of $total pipelines .* all accepted by metal-validate and metal-objdump" $logs/odst-convert.log || fail "converting"
  $build archive $next/odst.package $next/archive $v > $logs/odst-archive.log 2>&1 || fail "$(tail -5 $logs/odst-archive.log)"
  grep "^built $total of $total pipelines" $logs/odst-archive.log || fail "archive"
  cp $W/list-odst/pipelines.json $next/
  (cd $next && shasum -a 256 pipelines.json odst.package archive/* > SHA256SUMS)
  $build texts $hlsl $dxbc $next/startup.texts \
    ps_5_0-a7f9dd8add89 ps_5_0-e411c609544b ps_5_0-f66d8c76de66 vs_5_0-9a7807f30985
  rm -rf $out.old; mv $out $out.old; mv $next $out; rm -r $out.old
  (cd $out && shasum -s -a 256 -c SHA256SUMS) || fail "the finished folder does not confirm"
  mv $W/list-odst/pipelines.json $W/list-odst/starter.json $B/odst/
  rm -r $W/list-odst $W/metallibs
  sed -e "s|^here=.*|here=$here|" -e 's|work=$main/build/odst-full |work=$main/build/boot-odst-reach/odst |' \
    -e 's|logs=$main/build/odst-full/logs|logs=$main/build/boot-odst-reach/logs/odst-load|' \
    -e 's|CARGO_TARGET_DIR=$work/target|HN_NOTHING=|' checks/ODST-FULL-ARCHIVE.zsh > $load
  (( $(diff checks/ODST-FULL-ARCHIVE.zsh $load | grep -c '^>') == 3 )) || fail "checks/ODST-FULL-ARCHIVE.zsh has changed"
  mkdir -p $logs/odst-load $W/odst
  zsh $load part load
  rm -r $load; rmdir $W/odst
}

# The loader wants every file as it was built. The two startup texts files lie beside, and are confirmed by their own seal.
part_reach_archive() {
  local hlsl dxbc build list=$W/list-reach shards=$W/shards.zsh
  tools reach haloreach '^Reach: 52383 pipelines from 42 maps'
  mv $list/pipelines.json $list/starter.json $B/reach/
  rm -r $list
  # Track 4C's way of cutting, building and loading shards, with our folders.
  sed -e "s|^here=.*|here=$here|" -e 's|work=$main/build/sharded-build|work=$main/build/boot-odst-reach/shards|' \
    -e 's| CARGO_TARGET_DIR=$work/target||' checks/SHARDED-ARCHIVES.zsh > $shards
  (( $(diff checks/SHARDED-ARCHIVES.zsh $shards | grep -c '^>') == 3 )) || fail "checks/SHARDED-ARCHIVES.zsh has changed"
  mkdir -p $W/shards/logs/reach
  zsh $shards reach build
  zsh $shards reach load
  $build texts $hlsl $dxbc $B/reach-archive/startup.texts \
    ps_5_0-a7f9dd8add89 ps_5_0-6f3188ad359e ps_5_0-f66d8c76de66 vs_5_0-9a7807f30985 vs_5_0-eb1f2cfaaa10
  mv $W/shards/logs/reach $logs/reach-shards.new; rm -rf $logs/reach-shards; mv $logs/reach-shards.new $logs/reach-shards
  rm -r $W/shards $shards
}

# One program for both games, in an app of its own per game. Only the program, not hn-app's own.
part_build() {
  local s=$B/shared-objs fonts=$B/step0-reference/runs/fix1/Game/drive_c/Couch/Fonts game app
  export HN_GAME_LIBS=$B/odst-objs/libhalo3odst.a:$B/reach-objs/libhaloreach.a:$s/libbink2w64.a:$s/libwaves_l360.a:$s/libwaves_q10.a:$s/libwaves_waveshell_xbox.a:$s/libwaves_waveslibdll.a
  cargo build --release --locked -p hn-app --features odst-reach --bin boot_odst_reach > $logs/build.log 2>&1 || fail "$(tail -40 $logs/build.log)"
  pass "$(ls -l $CARGO_TARGET_DIR/release/boot_odst_reach | awk '{print $5}') bytes: $CARGO_TARGET_DIR/release/boot_odst_reach"
}

# What the program is made of.
part_program() {
  [[ $(lipo -archs $program) == arm64 ]] || fail "$(lipo -archs $program)"
  otool -L $program | tail -n +2 > $logs/otool.log
  ! grep -vE '^	(/usr/lib/|/System/Library/)' $logs/otool.log || fail "a library that is not macOS's"
  nm -u $program > $logs/imports.log
  no_network $program || fail "a way to the network"
  ! codesign -d --entitlements - $program 2>/dev/null | grep -q 'allow-jit\|unsigned-executable' || fail "a JIT permission"
  pass "arm64 only, $(wc -l < $logs/otool.log | tr -d ' ') libraries, all macOS's own; 0 network functions among $(wc -l < $logs/imports.log | tr -d ' ') imports; no JIT permission"
  cargo tree -p hn-app --features odst-reach -e normal --prefix none --format '{p}|{l}' | sort -u > $logs/licences.log
  licences_ok $logs/licences.log || fail "licences"
  pass "$(wc -l < $logs/licences.log | tr -d ' ') crates, 0 GPL, LGPL or without a licence"
}

part_tests() {
  local crates=(-p hn-odst -p hn-reach -p hn-odst-reach-pipelines)
  cargo fmt $crates -p hn-app --check || fail "format"
  cargo clippy --release --locked $crates --all-targets -- -D warnings > $logs/clippy.log 2>&1 || fail "$(tail -40 $logs/clippy.log)"
  cargo clippy --release --locked -p hn-app --features odst-reach --bin boot_odst_reach -- -D warnings > $logs/clippy-app.log 2>&1 || fail "$(tail -40 $logs/clippy-app.log)"
  cargo test --release --locked $crates > $logs/tests.log 2>&1 || fail "$(grep -E 'panicked|FAILED|error' $logs/tests.log | head)"
  pass "formatted, no lints, $(awk '/^test result: ok/ {n += $4} END {print n}' $logs/tests.log) tests"
}

# sweep odst|reach [FILTER]: every map of a game (missions, Slayer or Firefight, and the films the menu leaves out),
# 300 steps of play each, unseen and silent. One new app: its first start lets Apple's driver make its small programs and
# is looked at with vmmap; from then on the compiler, the network and Rosetta are out of reach.
part_sweep() {
  local g=$1 filter=${2:-.} tag=sweep-$1 tmp=$W/sweep-$1 lines i
  rm -rf $tmp $logs/$tag; mkdir -p $tmp $logs/$tag $W/frames
  grep -v 'com\\.apple\\.metal(fe)' $here/tools/step0-shaders/no-compile.sb > $tmp/blocked.sb
  print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))' >> $tmp/blocked.sb
  # The warm-up launches: the compiler in reach, everything else closed as above.
  { print '(version 1) (allow default) (deny network*)'
    print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))'
    print "(deny file-write* (subpath \"$HOME/Desktop/Projects/Halo\") (subpath \"$HOME/Desktop/Games\"))"
  } > $tmp/open.sb
  grep -q MTLCompiler $tmp/blocked.sb && grep -q network $tmp/blocked.sb || fail "the sandbox"
  { $program $g choices $couch | awk -F'\t' '$2 == "campaign" || $2 == "slayer" || $2 == "firefight"'
    local film='campaign\t--mode\t1\t--players\t1\t--variant\t\t--map'
    if [[ $g == odst ]]; then print "c100.map\t$film\t166\nc200.map\t$film\t176"
    else print "m05.map\t$film\t178\nm70_a.map\t$film\t188"; fi
  } | awk -F'\t' '!seen[$1 $2]++' > $tmp/all.tsv
  # And one map with four players on one screen.
  grep -E '^(sc100.map	firefight|20_sword_slayer.map	slayer)' $tmp/all.tsv |
    sed -E 's/	(firefight|slayer)	/	four	/; s/--players	[0-9]/--players	4/' >> $tmp/all.tsv
  grep -E $filter $tmp/all.tsv > $logs/$tag/choices.tsv
  $fresh make $tmp $program > $tmp/app
  lines=("${(@f)$(<$logs/$tag/choices.tsv)}")
  # Twelve starts to a turn of the Mac's one game lock.
  for ((i = 1; i <= $#lines; i += 12)); do
    lockf -k -t 7200 $B/halo-game.lock $self batch $g $i "${(@)lines[i,i+11]}"
  done
  local app=$(<$tmp/app)
  clean_metal_cache "$app"
  rm -rf $tmp
  local good=$(grep -c '^PASS' $logs/$tag/summary.txt) maps=$(grep '^PASS' $logs/$tag/summary.txt | sed 's/^PASS \([^ ]*\)-[a-z]* .*/\1/' | sort -u | wc -l | tr -d ' ')
  cat $logs/$tag/summary.txt
  [[ $good == $#lines ]] && ! grep -q '^FAIL' $logs/$tag/summary.txt || fail "$g: $good of $#lines starts"
  pass "$g: $maps maps, $good starts: 0 compiles, 0 missing pipelines, 0 loud stops, 0 crashes"
}

part_batch() {
  local g=$1 at=$2 tag=sweep-$1 tmp=$W/sweep-$1 fonts=$B/step0-reference/runs/fix1/Game/drive_c/Couch/Fonts
  local app=$(<$tmp/app) line w n l code play compiled verdict pid rwx seen
  shift 2
  one() { # NAME PROFILE: the words are in w
    $fresh run $app $logs/$tag/$1 $2 $g play --game "$G" --private $tmp/private --archive $B/$g-archive --fonts $fonts --mute \
      "${(@)w[3,-1]}" --seed 4660 --end-tick 300 --shots 300 --frames $tmp/frames/$1 --record-uploads $logs/$tag/$1.uploads
  }
  # A warm-up launch of the map in words w: exit 0 and played to the end. Its compile count is left in `compiled`.
  warm() { # NAME
    code=0; one $1 $tmp/open.sb || code=$?
    compiled=$(sed -n 's/^compiles: //p' $logs/$tag/$1.compiler.txt)
    rm -rf $tmp/frames/$1
    [[ $code == 0 ]] && grep -q '^stop 0:' $logs/$tag/$1.log
  }
  for line in "$@"; do
    w=("${(@ps:\t:)line}") n=${w[1]:r}-${w[2]}
    # With the compiler blocked, Apple's driver may abort on a small program it still lacks. So a map is blocked only
    # after a launch of this app on this map, unblocked, that compiled nothing.
    if [[ $at == 1 && $line == $1 ]]; then
      warm $n-first & pid=$!
      for ((i = 0; i < 600; i++)); do ! grep -q ' playing,' $logs/$tag/$n-first.log 2>/dev/null || break; sleep 0.1; done
      seen=$(app_pid $app) && vmmap $seen > $logs/$tag/vmmap.txt 2>/dev/null || true
      wait $pid || { print "FAIL $n | the first start did not finish: $(tail -1 $logs/$tag/$n-first.log)" >> $logs/$tag/summary.txt; continue }
      compiled=$(sed -n 's/^compiles: //p' $logs/$tag/$n-first.compiler.txt)
      rwx=$(grep -cE ' rwx/' $logs/$tag/vmmap.txt || true)
      # /usr/lib/libRosetta.dylib is in every native program (Finder too). Rosetta itself lives in the other two folders.
      [[ $(wc -l < $logs/$tag/vmmap.txt) -gt 500 && $rwx == 0 ]] && grep -qE '^Code Type: +ARM64$' $logs/$tag/vmmap.txt &&
        ! grep -qE '/libexec/(rosetta|oah)' $logs/$tag/vmmap.txt ||
        print "FAIL vmmap: $rwx regions both made and run, or not a native program" >> $logs/$tag/summary.txt
    else
      warm $n-first || { print "FAIL $n | the first start did not finish: $(tail -1 $logs/$tag/$n-first.log)" >> $logs/$tag/summary.txt; continue }
    fi
    if [[ $compiled != 0 ]]; then
      warm $n-second && [[ $compiled == 0 ]] ||
        { print "FAIL $n | NOT CHECKED with the compiler blocked: the second start compiled ${compiled:-?}" >> $logs/$tag/summary.txt; continue }
    fi
    code=0; one $n $tmp/blocked.sb || code=$?
    l=$logs/$tag/$n.log compiled=$(sed -n 's/^compiles: //p' $logs/$tag/$n.compiler.txt)
    play=$(sed -n 's/^active play: //p' $l) verdict=FAIL
    [[ $code == 0 && $compiled == 0 && -n $play ]] && grep -q '^stop 0:' $l && grep -q 'graphics errors 0;' $l &&
      ! grep -q MISSING $l && [[ -s $(print $tmp/frames/$n/*300*.png(N)) ]] && verdict=PASS
    [[ $verdict == FAIL ]] || mv $tmp/frames/$n/*300*.png $W/frames/$g-$n.png
    print "$verdict $n | exit $code | compiles $compiled | $play | $(grep '^stop' $l | cut -c1-160)" >> $logs/$tag/summary.txt
  done
}

part_$part "${@:2}"
