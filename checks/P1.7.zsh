#!/bin/zsh
# Check for P1.7, the pipeline list from the map files (docs/plan.md, M1). Exit 0 means everything below passed.
# usage: checks/P1.7.zsh [OUTPUT_DIR]      needs: build/step0-reference in the main project folder, only read
# Takes about 20 seconds, so it holds no build slot. Nothing here is expected to crash.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
out=${1:-$main/build/p1-7}; out=${out:A}
crate=$here/offline/hn-pipelines
captures=$main/build/step0-reference/captures
maps="$main/build/step0-reference/Library/Halo The Master Chief Collection/halo3/maps"
list=$out/all-38-maps-pipelines.json

export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$out/target CARGO_NET_OFFLINE=true
cd $here
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
tmp=$(mktemp -d); trap 'rm -rf $tmp' EXIT
mkdir -p $out
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(cargo -V), output $out"

step "format, build, test, clippy"
cargo fmt --check --manifest-path $crate/Cargo.toml
cargo build --release --locked --manifest-path $crate/Cargo.toml
cargo test --locked --manifest-path $crate/Cargo.toml
cargo clippy --all-targets --locked --manifest-path $crate/Cargo.toml -- -D warnings
tool=$CARGO_TARGET_DIR/release/hn-pipelines

step "the list from all 38 maps"
$tool build "$maps" $captures $list | tee $out/build.log
[[ $(grep -cE '^  [a-z0-9_]+ +[0-9]+ pipelines$' $out/build.log) == 38 ]] || fail "not 38 maps"

step "again, with every captured draw hidden: the same bytes"
# Only the shaders the original created are left, for the text shaders. No captured pipeline or state can be read.
for one in $captures/*(/); do
  mkdir -p $tmp/blind/${one:t}
  ln -s $one/shaders $one/shaders.json $tmp/blind/${one:t}/
done
$tool build "$maps" $tmp/blind $tmp/again.json > $tmp/again.log
cmp $list $tmp/again.json || fail "the list depends on the captures, or changes from run to run"
cmp $out/build.log $tmp/again.log || fail "the summary changes from run to run"
shasum -a 256 $list

step "nothing is left out that nobody has accepted"
python3 -I $here/checks/left-out.py halo3 ${list:r}.left-out.tsv || fail "the list leaves out something new"

step "every captured pipeline is in it, with the same state"
code=0; $tool check $list $captures > $out/check.log || code=$?
cat $out/check.log
[[ $code == 0 ]] || fail "the capture check ended with $code"
grep -qF '391 of 391 captured pipelines are in the list' $out/check.log || fail "not 391 of 391"
grep -qF '(386 of 386 draw, 5 of 5 compute;' $out/check.log || fail "not 386 draws and 5 compute"

step "the capture check notices a missing pipeline and a wrong state"
python3 -I - $list $tmp <<'PY'
import json, sys
whole = json.load(open(sys.argv[1]))
def save(name, pipelines):
    json.dump({**whole, "pipelines": pipelines}, open(f"{sys.argv[2]}/{name}.json", "w"))
save("missing", [p for p in whole["pipelines"] if p["rules"] != ["shadow-apply"]])
def other_target(p):
    return {**p, "dsv_format": 45} if p["rules"] == ["patchy-fog"] else p
save("wrong", [other_target(p) for p in whole["pipelines"]])
save("states", [{**p, "fixed": []} if p["rules"] == ["water"] else p for p in whole["pipelines"]])
PY
for wrong expected in missing 388 wrong 390 states 390; do
  code=0; $tool check $tmp/$wrong.json $captures > $tmp/$wrong.log || code=$?
  print "$wrong: exit $code, $(tail -1 $tmp/$wrong.log | cut -d' ' -f1-3)"
  [[ $code == 3 ]] && grep -q "^$expected of 391" $tmp/$wrong.log || fail "the '$wrong' list should have $expected"
done

step "nothing added by hand"
! grep -rnE '[0-9a-fA-F]{32}' $crate/src || fail "a shader's name is written in the source"
! grep -rnE 'draw-states|pipelines\.json' $crate/src --include='*.rs' --exclude=check.rs || fail "a rule reads captured draws"

step "size against K5"
python3 -I - $list <<'PY'
import collections, json, sys
data = json.load(open(sys.argv[1]))
pipelines = data["pipelines"]
total = len(pipelines)
assert all(p["rules"] and set(p["rules"]) <= set(data["rules"]) for p in pipelines), "an entry without a rule"
assert set(data["rules"]) == {r for p in pipelines for r in p["rules"]}, "a rule that lists nothing"
assert len(data["maps"]) == 38
print("maps that use a pipeline:", dict(sorted(collections.Counter(
    "all 38" if p["maps"] == 38 else "10 to 37" if p["maps"] > 9 else "2 to 9" if p["maps"] > 1 else "1"
    for p in pipelines if p["maps"]).items())))
print(f"both shader variants of biased 24-bit depth: {sum(p.get('depth_output') == 'shader' for p in pipelines)} extra")
scale = total / 391
print(f"K5: {total} of 60000 pipelines. By Step 0's 391 (13 MB, 6.3 s, 21 ms) that is about "
      f"{13 * scale:.0f} MB of 3000, {6.3 * scale / 60:.1f} minutes of 20, {0.021 * scale:.2f} s of 5 to load")
assert total <= 60000, "above K5's ceiling"
PY

step "licences"
cargo tree --all-features --target all -e normal,build,dev --locked --prefix none --no-dedupe --format '{p}|{l}' \
  --manifest-path $crate/Cargo.toml | sort -u > $tmp/tree
outside=0
while IFS='|' read -r package licence; do
  [[ -z $package || $package == hn-*"($here/"* ]] && continue
  package=${package% \(proc-macro\)}
  print -r -- "  $package: ${licence:-NONE}"
  outside=$((outside + 1))
  [[ -n $licence && $licence != *GPL* ]] || fail "$package: no licence, or GPL or LGPL"
  # The integrator has looked at every crate in this file.
  grep -qF "| \`${${package%% *}}\` |" NOTICES.md || fail "$package is not in NOTICES.md"
done < $tmp/tree
(( outside )) || fail "cargo tree listed nothing"

step "Halo 3 only where it may be (plan 6)"
python3 -I tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|rustc|cargo|clippy|python|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P1.7 PASSED"
