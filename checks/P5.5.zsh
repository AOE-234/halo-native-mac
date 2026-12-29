#!/bin/zsh
# Check for P5.5, the menu (docs/plan.md, M5). Exit 0 means everything below passed. Takes well under a minute.
# usage: checks/P5.5.zsh [TARGET_DIR]      HN_HALO_FOLDER names another Halo Couch folder; it is only read.
# It opens no window, starts no game and listens to no controller. Nothing here is expected to crash.
# The menu is painted into bitmaps in memory; the picture of the lobby goes to PREVIEW.
# Not covered: the window on a screen with a real mouse, keyboard and controllers, and a match really starting.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
target=${1:-$main/build/p5-5/target}; target=${target:A}
halo=${HN_HALO_FOLDER:-"$HOME/Desktop/Projects/Halo"}
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$target CARGO_NET_OFFLINE=true HN_HALO_FOLDER=$halo
export HN_MENU_PREVIEW=${HN_MENU_PREVIEW:-${target:h}/menu-preview.png}
cd $here
crate=crates/hn-menu
manifest=(--locked --manifest-path $crate/Cargo.toml)
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
# The player's files must be the same before and after: name, size and time of everything these tests go near.
theirs() {
  find $halo/work/build/Content.json $halo/work/build/Assets $halo/work/build/Fonts $halo/work/catalog $halo/runtime/Players/Lobby.json -type f -exec stat -f '%N %z %m' {} + | sort
  stat -f '%N %m' $halo/runtime $halo/runtime/Players
}
before=$(reports)
tmp=$(mktemp -d); trap 'rm -rf $tmp' EXIT
theirs > $tmp/theirs
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), target $target"

part_tests() {
  step "tests, side by side"
  cargo test $manifest --no-run --message-format json > $tmp/built
  python3 -I -c '
import json, sys
for line in open(sys.argv[1]):
    m = json.loads(line)
    if m.get("executable") and m["target"]["kind"] == ["test"]:
        print(m["target"]["name"], m["executable"])' $tmp/built > $tmp/programs
  # By name, so that one that was deleted fails as well. A new one is added here.
  local wanted=(buttons catalog checkpoints desk old_files paint places plan room)
  local found=(${(f)"$(cut -d' ' -f1 $tmp/programs | sort)"})
  [[ "$found" == "$wanted" ]] || fail "test programs: $found; wanted: $wanted"
  local name program names=() pids=() bad=()
  while read -r name program; do
    ( cd $crate; $program --nocapture ) > $tmp/test-$name 2>&1 & pids+=($!); names+=($name)
  done < $tmp/programs
  for i in {1..$#pids}; do
    wait $pids[i] || bad+=($names[i])
    step "tests: $names[i]"; cat $tmp/test-$names[i]
  done
  (( ! $#bad )) || fail "tests: $bad"

  step "arm64 only, macOS libraries only"
  program=$(sed -n 's/^paint //p' $tmp/programs)
  [[ $(lipo -archs $program) == arm64 ]] || fail "not arm64 only"
  otool -L $program | tee $tmp/libraries
  ! tail -n +2 $tmp/libraries | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' || fail "a library that is not macOS's own"
  no_network $program || fail "it can reach a network"
}
part_clippy() {
  step "clippy, format"
  # A folder of its own, so that it does not wait for the tests to build.
  CARGO_TARGET_DIR=$target/clippy cargo clippy $manifest --all-targets -- -D warnings
  cargo fmt --manifest-path $crate/Cargo.toml --check
}
part_licences() {
  step "licences"
  cargo tree $manifest --target all -e normal,build,dev --prefix none --no-dedupe --format '{p}|{l}' | sort -u > $tmp/tree
  # A choice ("A OR B") passes if one side is on the list. Anything else has to be on it as it stands.
  licence_ok() {
    local one
    # Unicode-3.0 covers the character tables of a crate that serde uses only while building, as in P1.0.
    [[ $1 == "(MIT OR Apache-2.0) AND Unicode-3.0" ]] && return 0
    [[ $1 == *(AND|WITH|\(|\))* ]] && return 1
    for one in ${(s: OR :)1}; do
      [[ $one == (MIT|Apache-2.0|BSD-2-Clause|BSD-3-Clause|Zlib) ]] && return 0
    done
    return 1
  }
  for ok in MIT "MIT OR Apache-2.0" "Unlicense OR MIT"; do licence_ok "$ok" || fail "the licence rule refuses $ok"; done
  for no in "" MPL-2.0 "MIT AND MPL-2.0" MITX; do ! licence_ok "$no" || fail "the licence rule accepts '$no'"; done
  local outside=0
  while IFS='|' read -r package licence; do
    [[ -z $package || $package == hn-*"($here/"* ]] && continue
    package=${package% \(proc-macro\)}
    print -r -- "  $package: ${licence:-NONE}"
    outside=$((outside + 1))
    [[ $licence != *GPL* ]] || fail "$package is GPL or LGPL"
    licence_ok "$licence" || fail "$package: licence not on the list"
  done < $tmp/tree
  (( outside )) || fail "cargo tree listed nothing"
  print "$outside outside crates, 0 GPL or LGPL"
}
part_scan() {
  step "nothing of Halo 3 in shared code (plan 6)"
  python3 -I tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"
}
parts=(part_tests part_clippy part_licences part_scan); pids=(); bad=()
for part in $parts; do ( $part ) > $tmp/$part.log 2>&1 & pids+=($!); done
for i in {1..$#parts}; do
  wait $pids[i] || bad+=($parts[i])
  cat $tmp/$parts[i].log
done
(( ! $#bad )) || fail "$bad"

step "the player's files are as they were"
theirs | cmp - $tmp/theirs || fail "something in $halo changed"
print "$(wc -l < $tmp/theirs | tr -d ' ') paths, same size and time"

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|buttons|catalog|checkpoints|desk|old_files|paint|places|plan|room|clang|rustc|cargo|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P5.5 PASSED"
