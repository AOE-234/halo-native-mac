#!/bin/zsh
# Check for Track 4B, Halo 4 and Groundhog. Exit 0 means everything below passed.
# usage: checks/H4-GH.zsh [BUILD]     BUILD: the main project's build folder. The log is BUILD/h4-gh/check.log.
# It reads what tools/relift-coop-engines.zsh (h4 gh) and the extractor made; it does not convert. Nothing here runs a game,
# opens a sound device or is expected to crash. The game's files are only read.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
build=${1:-$main/build}; build=${build:A}
lock="$HOME/bin/build-lock.zsh"
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  mkdir -p $build/h4-gh
  "$lock" --slot --max 3 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} $build 2>&1 | tee $build/h4-gh/check.log
  exit $pipestatus[1]
fi

export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$build/h4-gh/target
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
cd $here
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths"

crates=(crates/hn-h4 crates/hn-groundhog offline/hn-h4-gh-pipelines)
# The crates are in the root workspace, so they take its Cargo.lock and nothing is written beside them.
for crate in $crates; do
  step "$crate: clippy, tests"
  cargo clippy --locked --offline --quiet --manifest-path $crate/Cargo.toml --all-targets -j 6 -- -D warnings
  cargo test --locked --offline --manifest-path $crate/Cargo.toml -j 6 2>&1 | grep -E "^test |test result|^error|panicked"
  step "$crate: licences (no GPL, no LGPL)"
  cargo metadata --locked --offline --format-version 1 --manifest-path $crate/Cargo.toml | metadata_licences_ok || fail "a licence"
done

step "no socket or connect in the test programs and the game libraries"
programs=($CARGO_TARGET_DIR/debug/build/hn-(h4|groundhog)/*/out/*(.x))
(( $#programs >= 4 )) || fail "test programs not found"
archives=($build/h4-objs/libhalo4.a $build/gh-objs/libgroundhog.a)
for file in $programs $archives; do
  [[ -f $file ]] || fail "$file is missing"
  no_network $file || fail "$file asks for a way to the network"
done
print "$#programs test programs and $#archives libraries: none"

step "libraries: one visible name each, and every function converted"
for name out count in halo4 h4-objs 44177 groundhog gh-objs 44231; do
  names=$(nm -gU $build/$out/lib$name.a | awk 'NF==3 {print $3}')
  [[ $names == _hn_converted_$name ]] || fail "lib$name.a shows: $names"
  python3 -I - $build/$out/$name.manifest.json $count <<'END' || fail "$name: the conversion is not whole"
import json, sys
m = json.load(open(sys.argv[1]))
print(f"{m['image']}: {m['functions']} functions, {m['unconverted']} unconverted, {len(m['left_out'])} left out, {len(m['handlers'])} with handlers")
sys.exit(bool(m["unconverted"] or m["left_out"] or m["untraced_jumps"]) or m["functions"] != int(sys.argv[2]))
END
  ls -l $build/$out/lib$name.a
done

step "pipeline lists"
for folder maps shaders compute in h4 50 10306 29 gh 10 8812 27; do
  for file n in pipelines $maps starter 1; do
    python3 -I - $build/$folder/$file.json $n $shaders $compute <<'END' || fail "$folder/$file.json"
import json, sys
path, maps, shaders, compute = sys.argv[1], *map(int, sys.argv[2:])
d = json.load(open(path))
with_shaders = d["maps"] if maps == 1 else [m for m in d["maps"] if m not in ("campaign.map", "shared.map")]
ids = [s["id"] for s in d["shaders"]]
known, compute_ones = set(ids), [p for p in d["pipelines"] if p["kind"] == "compute"]
print(f"{path}: {len(with_shaders)} maps, {len(ids)} shaders, {len(d['pipelines'])} pipelines, {len(compute_ones)} of them compute, {len(d['texts'])} texts")
bad = len(with_shaders) != maps or len(set(ids)) != len(ids) or len(d["texts"]) != 5 or not d["not_listed"]
bad |= any(p["kind"] not in ("compute", "render") for p in d["pipelines"]) or any(p["cs"] not in known for p in compute_ones)
bad |= any(p[s] is not None and p[s] not in known for p in d["pipelines"] if p["kind"] == "render" for s in ("vs", "ps"))
if maps > 1:
    bad |= len(ids) != shaders or len(compute_ones) != compute
sys.exit(bool(bad))
END
  done
done

step "no crash report"
[[ $(reports) == $before ]] || fail "a new report in ~/Library/Logs/DiagnosticReports (look at it: another track may have made it)"
print "PASS"
