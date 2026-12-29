#!/bin/zsh
# build [h1|h2], inspect, archive h1 0, archive h2 31, then play h1 20 etc.
# sweep requires successful unblocked play first. Archived objects, temporary
# apps, and all boot traces stay under the private project build directory.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
cd ${0:A:h:h}
B=$(git rev-parse --path-format=absolute --git-common-dir)
B=${B:h}/build
SLOTS=${B:h}/tools/game-slot.zsh
# HN_BOOT_ROOT: another folder with boot-h1-h2 and the archives, and links to the rest, for work beside others.
A=${HN_BOOT_ROOT:-$B}
D=$A/boot-h1-h2
T=${HN_BOOT_TARGET:-$D/target}
L="$HOME/bin/build-lock.zsh"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$T CARGO_NET_OFFLINE=true
export CARGO_BUILD_BUILD_DIR=$T/intermediate
mkdir -p "$D/logs" "$D/frames"
program=$T/release/boot_h1_h2
case "$1" in
build)
  (( $(df -k "$B"|awk 'END{print $4}') >= 100000000 )) || exit 2
  clone_warm "$B/warm-target" "$T"
  exec "$L" --slot --max 3 --wait 3600 -- "${0:A}" compile ${@:2}
;;
compile)
  # build h1, or build h2: the pipelines of that game alone.
  titles=(${@:2}); (( $#titles )) || titles=(h1 h2)
  for title in $titles; do
    (cd "$A/$title-archive"; shasum -a 256 -c SHA256SUMS) > "$D/logs/$title-sums.log"
  done
  (( ! ${titles[(Ie)h1]} )) || cargo run --locked --release -j9 -p hn-h1-pipelines --example ce_manifest -- "$B/h1-archive"
  halo1="$B/step0-reference/Library/Halo The Master Chief Collection/halo1"
  [[ -f $B/h1-anniversary/permutations.json ]] || cargo run --locked --release -j9 -p hn-h1-pipelines -- shipped "$halo1" "$B/h1-anniversary"
  for title in h1 h2; do
    asked=("$D"/texts/$title/*/ask.json(N)) made=("$D"/texts/$title/*/code.dxbc(N))
    (( ${#asked} == ${#made} )) || zsh offline/hn-h2-pipelines/compile_texts.zsh "$A" $title
  done
  cargo run --locked --release -j9 -p hn-h2-pipelines --example boot_text -- "$A" "$T"
  source offline/hn-build/airconv/env.zsh $B
  cargo build --locked --release -j9 -p hn-build --features airconv
  unset AIRCONV_BUILD LLVM15
  t=$T tool=$T/release/hn-build
  game="$B/step0-reference/Library/Halo The Master Chief Collection/halo2"
  pipelines() { cargo run --locked --release -j9 -p hn-h2-pipelines --bin hn-h2-pipelines -- "$@"; }
  mkdir -p "$t/observed/h1" "$t/observed/h2/loading"
  mv "$t/loading.json" "$t/observed/h2/loading/draw.json"
  mv "$t/loading.pack" "$t/observed/h2/loading/shaders.pack"
  # The draws of both by rule.
  rm -f "$t"/observed/h[12]/rules-*/draw.json(N)
  if (( ${titles[(Ie)h1]} )); then
    cargo run --locked --release -j9 -p hn-h1-pipelines -- live "$halo1" "$D" "$B/h1-archive/texts.bin" "$t/observed/h1" | tee "$D/logs/h1-rules.log"
    # What the rules leave out, and what the maps have that the rules do not.
    python3 -I checks/left-out.py h1 "$t/observed/h1/left-out.tsv"
    python3 -I offline/hn-h1-pipelines/maps.py "$halo1" "$B/h1-anniversary/permutations.json" "$D/texts/h1" \
      "$t/observed/h1/maps.tsv" "$t"/observed/h1/{recorded,rules-*}/draw.json
    python3 -I checks/left-out.py h1-maps "$t/observed/h1/maps.tsv"
  fi
  if (( ${titles[(Ie)h2]} )); then
    pipelines live "$game" "$B/h2" "$D" "$t/observed/h2" | tee "$D/logs/h2-rules.log"
    python3 -I checks/left-out.py h2 "$t/observed/h2/left-out.tsv"
    # The lit smoke, whose hull and domain shaders are shaders of our own.
    pipelines lit "$B/h2" "$t/observed/h2/lit"
  fi
  for title in $titles; do
    if [[ $title == h1 ]]; then
      version=h1-ce parts=("$t"/observed/h1/recorded "$t"/observed/h1/rules-*/draw.json(:h) "$t/observed/h1/kept")
    else
      version=0.1.0 parts=("$t"/observed/h2/{recorded,loading} "$t"/observed/h2/rules-*/draw.json(:h) "$t"/observed/h2/{lit,kept})
    fi
    copies=("$D/uploads/$title"/*.json(N))
    if (( ${#copies} )); then jq -cs 'add|unique' $copies >"$t/$title-uploads.json"; else print '[]' >"$t/$title-uploads.json"; fi
    # Beside the original list in the title's archive folder, never in it: H1.zsh and H2.zsh seal that one.
    out=$A/$title-archive/played
    same=1 i=0
    [[ -f $out/SHA256SUMS ]] || same=0
    texts=$t/h2.texts; [[ $title == h2 ]] || texts=$t/observed/h1/startup.texts
    cmp -s "$texts" "$out/startup.texts" || same=0
    cmp -s "$t/$title-uploads.json" "$out/uploads.json" || same=0
    [[ $title == h1 ]] || cmp -s offline/hn-h2-pipelines/src/lit_particles.metal "$t/observed/h2/lit/done.metal" || same=0
    for part in $parts; do
      # A short archive (offline/shorten.zsh) keeps what was asked for beside what it has.
      built=$out/shard-${(l:3::0:)i}/asked.json
      [[ -f $built ]] || built=${built:h}/pipelines.json
      cmp -s "$part/draw.json" "$built" || same=0
      i=$((i+1))
    done
    [[ ! -e $out/shard-${(l:3::0:)i} ]] || same=0
    (( ! same )) || continue
    new=$out.new
    [[ ! -e $new ]] || rm -r "$new"
    mkdir "$new"
    cp "$texts" "$new/startup.texts"
    cp "$t/$title-uploads.json" "$new/uploads.json"
    sum() { shasum -a 256 "$1" | cut -d' ' -f1; }
    # Three parts at a time.
    print -rl -- $parts | xargs -P 3 -I {} "${0:A}" part {} "$tool" "$version"
    i=0 shards=()
    for part in $parts; do
      dir=shard-${(l:3::0:)i}
      mkdir "$new/$dir"
      cp -c "$part/draw.package" "$new/$dir/"
      cp -c "$part/draw.json" "$new/$dir/pipelines.json"
      cp -cR "$part/archive" "$new/$dir/archive"
      file=($new/$dir/archive/*.mtl4archive)
      shards+=$(jq -c --arg dir $dir --arg file "archive/${file[1]:t}" --arg a $(sum $file[1]) \
        --arg s $(sum "$new/$dir/archive/stamp") --arg p $(sum "$new/$dir/draw.package") \
        '{directory:$dir,pipelines:(.pipelines|length|select(.>0 and .<=10000)),archive:$file,sha256:$a,stamp_sha256:$s,package_sha256:$p}' "$part/draw.json")
      i=$((i+1))
    done
    print -rl -- $shards | jq -s '{schema:1,pipelines:(map(.pipelines)|add),shards:.}' >"$new/manifest.json"
    (cd "$new"; shasum -a 256 **/*(.) >"$t/$title-played.sums"; mv "$t/$title-played.sums" SHA256SUMS)
    [[ ! -e $out ]] || mv "$out" "$out.old"
    mv "$new" "$out"
    [[ ! -e $out.old ]] || rm -r "$out.old"
    print "$title-archive is whole again: offline/shorten.zsh before it goes into an app"
  done
  libs=($B/h1-objs/slots11-13/*.a $B/h2-objs/slots10-14-16/*.a $B/shared-objs/libbink2w64.a)
  (( ${#libs} == 8 )) || exit 2
  HN_GAME_LIBS=${(j/:/)libs} cargo build --locked --release -j9 -p hn-app --features boot-classic --bin boot_h1_h2
;;
part)
  # Invoked by compile only: one part's shaders and its archive, unless they are there from before.
  part=$2 tool=$3 ours=offline/hn-h2-pipelines/src/lit_particles.metal
  if [[ ${part:t} == lit ]] && ! cmp -s "$ours" "$part/done.metal"; then rm -f "$part/done.json"; fi
  if ! cmp -s "$part/draw.json" "$part/done.json"; then
    [[ ! -e $part/archive ]] || rm -r "$part/archive"
    if [[ ${part:t} == lit ]]; then
      "$tool" convert "$part/convert.json" "$part/shaders.pack" "$part/convert.package" "$part/libs"
      "${tool:h}/hn-h2-pipelines" lit-package "$part" "$ours"
      cp "$ours" "$part/done.metal"
    else
      "$tool" convert "$part/draw.json" "$part/shaders.pack" "$part/draw.package" "$part/libs"
    fi
    "$tool" contains "$part/draw.package" "$part/draw.json"
    "$tool" archive "$part/draw.package" "$part/archive" "$4"
    cp "$part/draw.json" "$part/done.json"
  fi
;;
inspect)
  lipo -archs "$program" >$D/logs/arch.log
  [[ $(<$D/logs/arch.log) == arm64 ]] || exit 1
  otool -L "$program" | tail -n +2 >$D/logs/otool.log
  if grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' $D/logs/otool.log; then exit 1; fi
  no_network "$program" || exit 1
  codesign --verify --strict "$program"
  codesign -d --entitlements - "$program" >$D/logs/rights.log 2>&1
  if grep -E 'allow-jit|unsigned-executable' $D/logs/rights.log; then exit 1; fi
  cargo tree --locked -p hn-app -p hn-h1 -p hn-h2 --features hn-app/boot-classic -e normal --prefix none --format '{p}|{l}' | sort -u >$D/logs/licenses.log
  licences_ok $D/logs/licenses.log
  print 'arm64, macOS libraries, no socket/connect imports, JIT entitlement or GPL/LGPL dependencies'
;;
archive|attach|audit|discover|play)
  [[ "$2" == h[12] && "$3" == <-> ]] || exit 2
  exec lockf -k -t 7200 "$B/halo-game.lock" "${0:A}" locked "$@"
;;
discover-many)
  # discover-many h1:0 h2:44:4 ... : one turn for a whole list, TITLE:MAP[:PLAYERS]. Recording only, never a pass.
  shift
  exec lockf -k -t 7200 "$B/halo-game.lock" "${0:A}" recording "$@"
;;
recording)
  shift
  ! busy_games || exit 3
  dir=$(mktemp -d "$D/logs/recording.XXXXXX")
  print -r -- "$dir"
  sb=$T/recording.sb
  {
    print '(version 1) (allow default) (deny network*)'
    print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))'
    print "(deny file-write* (subpath \"$HOME/Desktop/Projects/Halo\") (subpath \"$HOME/Desktop/Games\"))"
  } >$sb
  for job in "$@"; do
    f=(${(s/:/)job})
    code=0
    sandbox-exec -f "$sb" "$program" --mute "$B" $f[1] discover ${f[2,-1]} >"$dir/$job.log" 2>&1 || code=$?
    print "$job exit $code: $(tail -1 "$dir/$job.log" | cut -c1-300)"
  done
;;
sweep)
  # sweep h1|h2 [MAP[:PLAYERS] ...]: strict runs, 5 seconds of play each, side by side.
  #   first    every map once. Apple's driver may still make small programs of its own for copies and clears.
  #   second   every map again: 0 compiles, or the map fails and is not started a third time. (Blocked from its compiler,
  #            the driver could abort, and we start nothing that may crash.)
  #   blocked  the maps that passed, with the compiler out of reach: 0 compiles, exit 0.
  # Every run is `play`, which ends with exit code 71 at the first pipeline that was not built ahead.
  title=$2
  case "$title" in
    h1) maps=({0..28}) ;;
    h2) maps=({30..68}) ;;
    *) exit 2 ;;
  esac
  (( $# < 3 )) || maps=("${@:3}")
  proof=$(mktemp -d "$D/logs/$title-sweep.XXXXXX")
  print -r -- "$proof"
  # Three workers side by side, each with an app, private folder and pictures of its own.
  workers=()
  for k in 1 2 3; do
    (( k <= ${#maps} )) || break
    mine=()
    for (( i = k; i <= ${#maps}; i += 3 )); do mine+=$maps[i]; done
    "${0:A}" worker "$proof" $k "$title" $mine &
    workers+=$!
  done
  for w in $workers; do wait $w || true; done
  passed=("$proof"/passed-*.txt(N)) left=()
  (( ! $#passed )) || left=($(cat $passed))
  print "${#left} of ${#maps} maps passed all three: $left" | tee -a "$proof/results.txt"
  (( ${#left} == ${#maps} ))
;;
worker)
  # Invoked by sweep only: worker PROOF NUMBER TITLE MAPS...
  proof=$2 k=$3 title=$4 left=(${@:5})
  root=$(mktemp -d "$T/worker-$k.XXXXXX")
  app=$("$PWD/tools/step0-shaders/fresh-app.sh" make "$root" "$program")
  trap 'mv "$root"/boot-h1-h2/frames/*.png(N) "$D/frames/" 2>/dev/null; clean_metal_cache "$app"; rm -rf "$root"' EXIT
  trap 'exit 130' INT TERM
  mkdir -p "$root/boot-h1-h2/frames"
  cp -cR "$D/private" "$root/boot-h1-h2/private"
  ln -s "$D/draws" "$D/uploads" "$root/boot-h1-h2/"
  ln -s "$A/$title-archive" "$B/h2" "$B/step0-reference" "$root/"
  # One slot per stage. A stage writes "STAGE MAP exit N compiles N" lines.
  for stage in first second blocked; do
    (( ${#left} )) || break
    zsh "$SLOTS" --max 3 --wait 7200 -- "${0:A}" stage "$app" "$proof" $stage "$title" "$root" $k $left
    if [[ $stage == first ]]; then
      left=($(awk -v s=$stage '$1==s && $4==0 {print $2}' "$proof/visits-$k.txt"))
    else
      left=($(awk -v s=$stage '$1==s && $4==0 && $6==0 {print $2}' "$proof/visits-$k.txt"))
    fi
  done
  print -r -- $left >"$proof/passed-$k.txt"
;;
stage)
  # Invoked by worker only, with a slot: every map in turn.
  app=$2 proof=$3 stage=$4 title=$5 root=$6 k=$7
  for job in ${@:8}; do
    code=0
    "${0:A}" visit "$app" "$proof/$stage-$job" $stage "$title" "$root" ${(s/:/)job} || code=$?
    compiles=$(sed -n 's/^compiles: //p' "$proof/$stage-$job.compiler.txt" 2>/dev/null)
    print "$stage $job exit $code compiles ${compiles:-?}" >>"$proof/visits-$k.txt"
    print "$stage $title $job: exit $code, compiles ${compiles:-?}, $(tail -1 "$proof/$stage-$job.log" | cut -c1-160)" | tee -a "$proof/results.txt"
  done
;;
visit)
  # Invoked by sweep only. The app's own driver cache must remain readable
  # after warm-up (docs/plan.md, the no-compile check, step 4).
  ! busy_games || exit 3
  app=$2 tag=$3 stage=$4 title=$5
  root=$6
  sb=$root/sweep.sb
  {
    print '(version 1) (allow default) (deny network*)'
    print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))'
    print "(deny file-write* (subpath \"$HOME/Desktop/Projects/Halo\") (subpath \"$HOME/Desktop/Games\"))"
    if [[ $stage == blocked ]]; then
      grep '^[(]deny mach-lookup' "$PWD/tools/step0-shaders/no-compile.sb"
    fi
  } >$sb
  "$PWD/tools/step0-shaders/fresh-app.sh" run "$app" "$tag" "$sb" --mute "$root" "$title" play ${@:7}
;;
locked)
  shift
  ! busy_games || exit 3
  fresh=$PWD/tools/step0-shaders/fresh-app.sh
  sb=$T/offline.sb
  {
    print '(version 1) (allow default) (deny network*)'
    print '(deny process-exec* file-read-data (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))'
    print "(deny file-write* (subpath \"$HOME/Desktop/Projects/Halo\") (subpath \"$HOME/Desktop/Games\"))"
  } >$sb
  if [[ $1 == archive ]]; then
    tail -n +2 "$PWD/tools/step0-shaders/no-compile.sb" >>$sb
  fi
  dir=$(mktemp -d "$D/logs/$2-$3-$1.XXXXXX")
  app=$("$fresh" make "$T" "$program")
  child=
  trap '[[ -z $child ]] || kill $child 2>/dev/null || true; clean_metal_cache "$app"; rm -rf "$app"' EXIT
  trap 'exit 130' INT TERM
  print -r -- "$dir"
  if [[ $1 == audit ]]; then
    # The whole map of memory, seen from outside while a match is being played.
    sandbox-exec -f "$sb" "$app/Contents/MacOS/probe" --mute "$B" "$2" play "$3" >"$dir/run.log" 2>&1 &
    child=$!
    for n in {1..200}; do
      ! grep -q "playing $2 map" "$dir/run.log" || break
      sleep 0.2
    done
    grep -q "playing $2 map" "$dir/run.log" || exit 1
    rc=0 code=0
    vmmap -w "$child" >"$dir/vmmap.log" 2>&1 || rc=$?
    wait $child || code=$?
    child=
    tail -2 "$dir/run.log"
    (( rc == 0 && code == 0 )) || exit 1
    grep -q ' r-x/' "$dir/vmmap.log"
    if grep -E ' [r-]wx/' "$dir/vmmap.log"; then exit 1; fi
    print "$2 map $3 in play: 0 regions both writable and executable"
    exit 0
  fi
  code=0
  "$fresh" run "$app" "$dir/run" "$sb" --mute "$B" "$2" "$1" "$3" ${4:-} || code=$?
  cat "$dir/run.compiler.txt"
  tail -12 "$dir/run.log"
  (( code == 0 )) || exit $code
  if [[ $1 == archive ]]; then grep -qx 'compiles: 0' "$dir/run.compiler.txt"; fi
;;
*) print -u2 'build | inspect | archive|attach|audit|play h1|h2 MAP | sweep h1|h2'; exit 2;;
esac
