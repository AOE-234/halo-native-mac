#!/bin/zsh
# Track 4C: the complete Metal 4 archives of Reach, Groundhog and Halo 4, cut into shards of at most 10,000 pipelines
# (one archive cannot hold a whole game: docs/tried.md).
# usage: checks/SHARDED-ARCHIVES.zsh reach|gh|h4     one game at a time. Exit 0: all passed. Runs no game, opens no window.
# needs: build/{reach,gh,h4}/pipelines.json, build/odst-reach/{texts,compiled}, build/step0-shaders, build/p1-6 (control)
# HN_BUILD: another build folder with the same contents, for work beside others.
# leaves: build/{game}-archive/{manifest.json,shard-NN/} and build/sharded-build/logs. Remove build/sharded-build/target
#         when the last game is done.
#
# Reach's archive is cut from its list. Halo 4's and Groundhog's grew by offline/hn-h4-gh-pipelines/more_shards.zsh, so for
# them the list is made again and every pipeline of it has to be in the shards already.
# A shard that is finished for this package, macOS and app version is not built again. Every shard is loaded in a new app
# with the compiler and Metal's caches blocked, and a copy with one changed byte must be refused.
set -eu -o pipefail
zmodload zsh/datetime
here=${0:A:h:h}
source $here/checks/lib/common.zsh
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
B=${HN_BUILD:-$main/build}; B=${B:A}; work=$B/sharded-build
lock="$HOME/bin/build-lock.zsh"
collection="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$work/target CARGO_NET_OFFLINE=true
source $here/offline/hn-build/airconv/env.zsh $B
release=$CARGO_TARGET_DIR/release
stage=$release/examples/stage hnbuild=$release/hn-build
fresh=$here/tools/step0-shaders/fresh-app.sh blocked=$here/tools/step0-shaders/no-compile.sb
app_version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' $here/Cargo.toml)
fail() { print -r -- "FAILED: $*"; exit 1 }
pass() { print -r -- "PASS $*" }
room() { (( $(df -g $B | awk 'NR==2 {print $4}') > 100 )) || fail "less than 100 GB free" }

game=${1:-} part=${2:-all}
[[ $game == (reach|gh|h4) ]] || fail "usage: checks/SHARDED-ARCHIVES.zsh reach|gh|h4"
typeset -A wanted=(reach 52383 gh 47982 h4 89046)
logs=$work/logs/$game new=$work/new-$game out=$B/$game-archive
package=$game.package

# finished DIR PACKAGE: the shard was built for that package on this macOS, and each of its files is still the one built.
finished() {
  [[ -f $1/SHA256SUMS && -f $1/archive/stamp ]] || return 1
  (cd $1 && shasum -s -a 256 -c SHA256SUMS) || return 1
  local s=$1/archive/stamp
  grep -qx "package $2" $s && grep -qx "os $(sysctl -n kern.osversion)" $s && grep -qx "app $app_version" $s
}

# The builder and loader from a private copy, so that Cargo writes no lock file in the worktree.
part_tools() {
  clone_warm $B/warm-target $CARGO_TARGET_DIR
  rm -rf $work/src; mkdir $work/src
  copy_worktree $here $work/src
  (cd $work/src && cargo build -q --release -p hn-build -p hn-metal --features hn-build/airconv --bin hn-build --example stage &&
    cargo build -q --release -p hn-odst-reach-pipelines -p hn-h4-gh-pipelines)
}

part_build() {
  rm -rf $new $out.new; mkdir -p $new/lists $out.new
  local pack
  if [[ $game == reach ]]; then
    $release/hn-odst-reach-pipelines reach "$collection/haloreach/maps" $B/odst-reach/texts $B/odst-reach/compiled \
      $new/lists > $logs/list.log 2>&1 || fail "$(tail -3 $logs/list.log)"
    pack=$new/lists/shaders.pack
  else
    local -A full=(gh groundhog h4 halo4)
    $release/hn-h4-gh-pipelines $full[$game] "$collection" $B/odst-reach/compiled $new/lists > $logs/list.log 2>&1 || fail "$(tail -3 $logs/list.log)"
    pack=$new/lists/pipelines.pack
  fi
  cmp $new/lists/pipelines.json $B/$game/pipelines.json || fail "build/$game/pipelines.json is not what the maps give"
  if [[ $game != reach ]]; then
    python3 -I $here/offline/hn-h4-gh-pipelines/more_shards.py split $new/lists/pipelines.json $out $new/more $game > $logs/more.log 2>&1 ||
      fail "$(<$logs/more.log)"
    grep -q ' listed, 0 new in 0 shards$' $logs/more.log || fail "not in the archive, add them with more_shards.zsh: $(tail -1 $logs/more.log)"
    # A short archive (offline/shorten.zsh) has fewer, and beside each piece what was asked for.
    python3 -I - $out $wanted[$game] <<'P' || fail "the archive was not made for $wanted[$game] pipelines"
import json, pathlib, sys
out = pathlib.Path(sys.argv[1])
m = json.loads((out / "manifest.json").read_text())
count = lambda file: len(json.loads(file.read_text())["pipelines"])
asked = 0
for s in m["shards"]:
    piece = out / s["dir"]
    assert count(piece / "pipelines.json") == s["pipelines"], s["dir"]
    whole = piece / "asked.json"
    asked += count(whole) if whole.is_file() else s["pipelines"]
sys.exit(not (m["pipelines"] == sum(s["pipelines"] for s in m["shards"]) and asked == int(sys.argv[2])))
P
    pass "$(<$logs/more.log): all in the archive's $wanted[$game]"
    rm -rf $new $out.new
    return
  fi

  # Contiguous shards. Names are numbered over the whole list, so that no two shards share one.
  python3 -I - $B/$game/pipelines.json $out.new $wanted[$game] <<'P' || fail "the split"
import json, pathlib, sys
source, out, total = sys.argv[1], pathlib.Path(sys.argv[2]), int(sys.argv[3])
whole = json.loads(pathlib.Path(source).read_text())
items = whole["pipelines"]
assert len(items) == total, (len(items), total)
drop = {"rules", "tags", "fixed", "maps"}
named = [{"name": f'{p["rules"][0]}-{i:05}', "desc": {k: v for k, v in p.items() if k not in drop}}
         for i, p in enumerate(items)]
count = -(-total // 10000)
size = -(-total // count)
for n in range(count):
    part = named[n * size:(n + 1) * size]
    assert 0 < len(part) <= 10000
    folder = out / f"shard-{n:02}"
    folder.mkdir()
    text = {"schema": 1, "source": f"shard {n} of {count} of {len(whole['maps'])} maps", "pipelines": part}
    (folder / "pipelines.json").write_text(json.dumps(text, separators=(",", ":")))
assert sum(len(named[n * size:(n + 1) * size]) for n in range(count)) == total
P

  # Conversion uses every core, so one shard after another.
  local dir s n log digest
  for dir in $out.new/shard-??; do
    s=${dir:t} log=$logs/${dir:t}-convert.log
    n=$(python3 -I -c 'import json,sys; print(len(json.load(open(sys.argv[1]))["pipelines"]))' $dir/pipelines.json)
    local begin=$EPOCHREALTIME
    $hnbuild convert $dir/pipelines.json $pack $dir/$package $new/work-$s > $log 2>&1 || fail "$s: $(head -c 800 $log)"
    grep -q "^$n of $n pipelines .* all accepted by metal-validate and metal-objdump" $log || fail "$s: $(head -c 800 $log)"
    printf 'converted %s in %.0f s: %s\n' $s $(( EPOCHREALTIME - begin )) "$(sed 's/; package.*//' $log)"
    rm -rf $new/work-$s
  done

  # Metal gets one pipeline after another in each process; the shards do not depend on each other. Three at a time.
  local -a running=() names=()
  local i k bad=()
  build_one() {
    local dir=$1 s=${1:t} digest
    digest=$(sed -n 's/.*; package \([0-9a-f]*\)$/\1/p' $logs/$s-convert.log)
    if finished $out/$s $digest; then
      rm -rf $dir/archive; cp -cR $out/$s/archive $dir/archive
      print "$s: the finished archive is for exactly this package, macOS and app version: not built again" > $logs/$s-archive.log
    else
      $hnbuild archive $dir/$package $dir/archive $app_version > $logs/$s-archive.log 2>&1 || return 1
    fi
    (cd $dir && shasum -a 256 pipelines.json $package archive/* > SHA256SUMS)
    finished $dir $digest
  }
  local all=($out.new/shard-??)
  for (( i = 1; i <= $#all; i += 3 )); do
    running=() names=()
    for dir in ${all[i,i+2]}; do
      build_one $dir & running+=($!) names+=(${dir:t})
    done
    for k in {1..$#running}; do
      wait $running[$k] || bad+=($names[$k])
      print -r -- "$names[$k]: $(sed 's/: \/.*//' $logs/$names[$k]-archive.log | head -c 800)"
    done
  done
  (( ! $#bad )) || fail "archive: $bad"

  python3 -I - $out.new $game $wanted[$game] $app_version $(sysctl -n kern.osversion) <<'P' || fail "the manifest"
import hashlib, json, pathlib, sys
out, game, total, app, os_ = pathlib.Path(sys.argv[1]), sys.argv[2], int(sys.argv[3]), sys.argv[4], sys.argv[5]
shards = []
for folder in sorted(out.glob("shard-??")):
    files = sorted(p for p in folder.rglob("*") if p.is_file() and p.name != "SHA256SUMS")
    shards.append({"dir": folder.name,
                   "pipelines": len(json.loads((folder / "pipelines.json").read_text())["pipelines"]),
                   "package": f"{game}.package",
                   "sha256": {str(p.relative_to(folder)): hashlib.sha256(p.read_bytes()).hexdigest() for p in files}})
assert sum(s["pipelines"] for s in shards) == total
(out / "manifest.json").write_text(json.dumps(
    {"schema": 1, "game": game, "pipelines": total, "app": app, "os": os_, "shards": shards}, indent=1) + "\n")
P
  # The texts the engine compiles at its start lie beside the shards.
  if [[ -f $out/startup.texts ]]; then cp $out/startup.texts $out.new/; fi
  # So do the notes of what each map draws with (crates/hn-metal/src/drawn.rs). They name pipelines, not shards.
  if [[ -d $out/drawn ]]; then cp -cR $out/drawn $out.new/drawn; fi
  rm -rf $out.old
  if [[ -d $out ]]; then mv $out $out.old; fi
  mv $out.new $out; rm -rf $out.old $new
}

# One shard in a new app: it loads with nothing compiled, and a copy with one changed byte is refused.
load_shard() { # FOLDER TMP
  local dir=$1 tmp=$2 s=${1:t} n a code file
  n=$(python3 -I -c 'import json,sys; print(len(json.load(open(sys.argv[1]))["pipelines"]))' $dir/pipelines.json)
  a=$($fresh make $tmp $stage)
  $fresh run $a $logs/$s-load $blocked load $dir/$package $dir/archive $app_version || fail "$s: $(head -c 800 $logs/$s-load.log)"
  grep -qx 'checksum confirmed' $logs/$s-load.log && grep -q "^loaded $n of $n pipelines" $logs/$s-load.log ||
    fail "$s: $(head -c 800 $logs/$s-load.log)"
  grep -qx 'compiles: 0' $logs/$s-load.compiler.txt || fail "$s: $(<$logs/$s-load.compiler.txt)"
  pass "$s: new app, compiler blocked: $(grep '^loaded' $logs/$s-load.log), 0 compiles"

  # One byte changed in a copy: the loader must say no before Metal sees the file.
  cp -cR $dir $tmp/damaged-$s
  file=($tmp/damaged-$s/archive/*.mtl4archive)
  python3 -I - $file <<'P'
import sys
with open(sys.argv[1], "r+b") as f:
    f.seek(0, 2)
    at = f.tell() // 2
    f.seek(at)
    byte = f.read(1)[0]
    f.seek(at)
    f.write(bytes([byte ^ 1]))
P
  a=$($fresh make $tmp $stage)
  code=0
  $fresh run $a $logs/$s-damaged $blocked load $tmp/damaged-$s/$package $tmp/damaged-$s/archive $app_version || code=$?
  [[ $code == 2 ]] && grep -q '^REFUSED: ' $logs/$s-damaged.log && ! grep -q '^loaded' $logs/$s-damaged.log ||
    fail "$s: the changed copy was not refused (exit $code): $(head -c 800 $logs/$s-damaged.log)"
  pass "$s: one byte changed: $(head -c 200 $logs/$s-damaged.log), exit 2"
  rm -rf $tmp/damaged-$s
}

# The manifest's checksums, then each shard in a new app that reaches neither the compiler nor Metal's caches.
part_load() {
  local tmp=$work/load-$game dir a
  rm -rf $tmp; mkdir -p $tmp
  {
    python3 -I - $out <<'P' || fail "the manifest's checksums"
import hashlib, json, pathlib, sys
out = pathlib.Path(sys.argv[1])
for shard in json.loads((out / "manifest.json").read_text())["shards"]:
    for name, want in shard["sha256"].items():
        assert hashlib.sha256((out / shard["dir"] / name).read_bytes()).hexdigest() == want, (shard["dir"], name)
P
    # The shards do not depend on each other: three at a time, each with its own apps and its own damaged copy.
    local shards=($out/shard-??) i k
    local -a running names bad
    bad=()
    for (( i = 1; i <= $#shards; i += 3 )); do
      running=() names=()
      for dir in ${shards[i,i+2]}; do
        load_shard $dir $tmp > $tmp/${dir:t}.said 2>&1 & running+=($!) names+=(${dir:t})
      done
      for k in {1..$#running}; do
        wait $running[$k] || bad+=($names[$k])
        cat $tmp/$names[$k].said
      done
    done
    (( ! $#bad )) || fail "load: $bad"
    # The counter has to count: an app that does compile.
    a=$($fresh make $tmp $stage)
    $fresh run $a $logs/control - prepare $B/p1-6/pipelines/halo3-captured.package $tmp/control sharded || fail "control"
    (( $(sed -n 's/^compiles: //p' $logs/control.compiler.txt) >= 391 )) || fail "the counter does not count"
    pass "control: the same counter sees $(sed -n 's/^compiles: //p' $logs/control.compiler.txt) compiles when an app does compile"
  } always {
    # Only the apps that this run made, by their exact names, and their Metal caches.
    for a in $tmp/apps/local.halonative.*.app(N); do rm -rf "$(getconf DARWIN_USER_CACHE_DIR)${a:t:r}"; done
    rm -rf $tmp
  }
}

if [[ $part != all ]]; then part_$part; exit; fi
room
mkdir -p $logs
before=$(reports)
{
  print "commit $(git -C $here rev-parse HEAD), macOS $(sysctl -n kern.osversion), $(df -g $B | awk 'NR==2 {print $4}') GB free"
  "$lock" --slot --max 3 --wait 3600 -- ${0:A} $game tools
  "$lock" --slot --max 3 --wait 3600 -- ${0:A} $game build
  # Right-or-wrong load check: never takes the whole Mac, so its load times are not a timing result.
  print "load times taken beside other builds (--slot): not a timing result"
  "$lock" --slot --max 3 --wait 3600 -- ${0:A} $game load
  rm -rf $work/src
  sleep 2
  crashes=$(comm -13 <(print -r -- "$before") <(reports) | our_reports)
  [[ -z $crashes ]] || fail "new crash reports: $crashes"
  pass "0 new crash reports"
  print "$(du -sh $out | cut -f1) $out, $(df -g $B | awk 'NR==2 {print $4}') GB free"
  print "RESULT: PASS"
} 2>&1 | tee $logs/check.log
