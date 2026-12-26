#!/bin/zsh
# Check for P2.1, Direct3D 11 on Metal 4 (crates/hn-d3d11). Exit 0 means everything below passed.
# usage: checks/P2.1.zsh [WORK_DIR]
# needs, in the main project folder: build/step0-shaders-2b (archive), build/step0-reference/captures (draws),
#        build/halo3-archive (checks/P2.7.zsh, for the bridge to hn-metal's archive)
#
# Nothing here is expected to crash: every stop it asks for is a plain exit. Apple's driver compiles small programs of
# its own the first time a new app draws, and with the compiler blocked that may abort. So a new app draws twice with
# nothing blocked, and only if the second launch compiled nothing is it launched with the compiler out of reach.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
work=${1:-$main/build/p2-1}; work=${work:A}
lock="$HOME/bin/build-lock.zsh"
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  exec "$lock" --slot --max 3 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} $work
fi

export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$work/target CARGO_NET_OFFLINE=true
archive=$main/build/step0-shaders-2b captures=$main/build/step0-reference/captures tools=$here/tools/step0-shaders
crate=(--manifest-path $here/crates/hn-d3d11/Cargo.toml --locked)
logs=$work/logs; mkdir -p $logs; rm -f $logs/*(N.)
tmp=$(mktemp -d $work/check.XXXXXX); app=
clean() {
  rm -rf $tmp
  # The new app's own Metal cache. Its name was never used before (fresh-app.sh makes sure).
  [[ -z ${HN_KEEP_METAL_CACHE:-} && $app == */local.halonative.job2b.*.app ]] && rm -rf "$(getconf DARWIN_USER_CACHE_DIR)${${app:t}:r}"
  return 0
}
trap clean EXIT
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
crashes() { reports | grep -E '^(probe|replay|calls|compute|hn_d3d11|MTLCompilerService|gpuEvent)' || true }
before=$(crashes)
print "commit $(git -C $here rev-parse HEAD), $(git -C $here status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(rustc -V)"
export HN_ARCHIVE_DIR=$archive

step "format, lints, build"
cargo fmt --manifest-path $here/crates/hn-d3d11/Cargo.toml --check
cargo clippy $crate --release --all-targets -- -D warnings 2>&1 | tail -1
cargo build $crate --release --example replay 2>&1 | tail -1
cargo test $crate --release --no-run --message-format=json 2>/dev/null > $tmp/tests.json
tests=(${(f)"$(python3 -I -c '
import json, sys
for l in open(sys.argv[1]):
    m = json.loads(l)
    if m.get("executable") and m["profile"]["test"] and "example" not in m["target"]["kind"]: print(m["executable"])
' $tmp/tests.json)"})
[[ $#tests == 6 ]] || fail "expected 6 test programs, got: $tests"
# lit_smoke returns without exercising Metal unless it has the two original domain shaders.
if [[ -z ${HN_LIT_DIR:-} ]]; then
  packages=($main/build/h2-archive/played/shard-*/draw.package(N))
  for p in ${(Oa)packages}; do
    if LC_ALL=C grep -aq h2_lit_expand $p; then
      export HN_LIT_DIR=${p:h}
      break
    fi
  done
fi
[[ -f ${HN_LIT_DIR:-}/draw.package ]] || fail "missing lit smoke package"
export HN_LIT_SDC="$main/build/step0-reference/Library/Halo The Master Chief Collection/halo2/prebuild/shaders_2_cache/prebuild/common_pc_sm50_particles.sdc"

replay=$work/target/release/examples/replay
# With Metal's checks on. All a program may say on standard error is that they are on.
checked() { # log name, program, arguments
  local log=$logs/$1; shift
  MTL_DEBUG_LAYER=1 MTL_DEBUG_LAYER_ERROR_MODE=nslog "$@" > $log.log 2> $log.metal.log || { tail -30 $log.log $log.metal.log; return 1 }
  local said=$(grep -c 'Metal API Validation Enabled' $log.metal.log) more=$(grep -vc 'Metal API Validation Enabled' $log.metal.log || true)
  print "${log:t}: Metal's checks on in $said program, $more complaints"
  [[ $said == 1 && $more == 0 ]] || { head -20 $log.metal.log; return 1 }
}
part_tests() {
  step "tests"
  local t bad=0
  for t in $tests; do
    if [[ ${t:t} == hn_d3d11-* ]]; then
      $t > $logs/unit.log 2>&1 || bad=1 # no Metal in these
    else
      checked ${${t:t}%-*} $t --nocapture || bad=1
    fi
  done
  grep -h '^test result\|instructions reached\| numbers, ' $logs/{unit,calls,compute,lit_smoke,shortcuts}.log
  [[ $(grep -c ' numbers, .*0 off,' $logs/lit_smoke.log) == 2 ]] || bad=1
  return $bad
}
part_debug_draws() { step "all draws, Metal's checks on"; checked draws-checked $replay draws $archive $captures $tmp/checked; tail -2 $logs/draws-checked.log }
part_chains() { step "many draws in one pass, Metal's checks on"; checked chains $replay chains $archive $captures; tail -3 $logs/chains.log }
part_launches() {
  step "three launches of an app that never ran"
  local compiled
  compiles() { sed -n 's/^compiles: //p' $logs/$1.compiler.txt }
  $tools/fresh-app.sh run $app $logs/launch-1-open - draws $archive $captures $tmp/1
  $tools/fresh-app.sh run $app $logs/launch-2-open - draws $archive $captures $tmp/2
  print "small programs of Apple's driver: $(compiles launch-1-open) in the first launch, $(compiles launch-2-open) in the second"
  # The first number shows that the counter sees compiles at all.
  [[ $(compiles launch-1-open) -gt 0 ]] || { print "the counter counted nothing"; return 1 }
  [[ $(compiles launch-2-open) == 0 ]] || { print "NOT CHECKED with the compiler blocked: the second launch still compiled"; return 1 }
  # Only the compiler out of reach; this app's own Metal cache, with Apple's small programs, stays readable.
  grep -v 'com\\.apple\\.metal(fe)' $tools/no-compile.sb > $tmp/blocked.sb
  grep -q MTLCompiler $tmp/blocked.sb
  $tools/fresh-app.sh run $app $logs/launch-3-blocked $tmp/blocked.sb draws $archive $captures $tmp/3
  print "third launch, compiler out of reach: $(compiles launch-3-blocked) compiles"
  [[ $(compiles launch-3-blocked) == 0 ]] || return 1
  cat $logs/launch-3-blocked.log

  step "what the third launch drew, against the original"
  cp -c -R $archive/tools/uv-cache $tmp/uv-cache # a copy of our own, so that nothing is written there
  UV_CACHE_DIR=$tmp/uv-cache uv run --offline --python 3.13 --script $tools/compare.py $captures $tmp/3 $tmp/scores > $logs/compare.log 2>&1 || { tail $logs/compare.log; return 1 }
  python3 -I - $tmp/scores/scores.json $tmp/3/draws.json <<'P' | tee $logs/score.log
import json, sys
scores, draws = json.load(open(sys.argv[1])), json.load(open(sys.argv[2]))["draws"]
drawn = sum(d["failed"] is None for d in draws)
same = sum(s["wrong"] == 0 for s in scores)
flip = max(s["flip"] for s in scores)
off = [(s["draw"], t["target"], t["max_gap"] * 0xFFFFFF) for s in scores for t in s["targets"] if t["wrong"]]
flags = sum(s["moved"] != s["changed"] for s in scores)
print(f"{drawn} of {len(draws)} drawn, {len(scores)} compared, {same} identical, worst FLIP {flip:.3g}")
for draw, target, steps in off:
    print(f"  {draw} {target}: off by {steps:.2f} steps of 24-bit depth at most")
good = drawn == len(draws) == len(scores) == 763 and same >= 761 and flip <= 2.2e-7 and flags == 0
good &= all(target == "depth" and steps < 2.01 for _, target, steps in off)
sys.exit(not good)
P
}
part_program() {
  step "what the program is made of"
  lipo -archs $replay | grep -x arm64
  otool -L $replay | tail -n +2 | tee $logs/otool.log
  if grep -vE '^	(/usr/lib/|/System/Library/)' $logs/otool.log; then print "not macOS's own"; return 1; fi
  no_network $replay || { print "a way to the network"; return 1 }
  # No way to make a pipeline from source or outside the archive.
  if strings -a $replay | grep -E 'MTL4Compiler|newCompilerWithDescriptor|newLibraryWithSource|newComputePipelineStateWithFunction'; then return 1; fi
  cargo metadata $crate --format-version 1 | python3 -I -c '
import json, sys
p = {q["name"]: q["license"] for q in json.load(sys.stdin)["packages"] if q["source"]}
bad = [n for n, l in p.items() if not l or "GPL" in l]
print(len(p), "libraries of others:", ", ".join(sorted(set(p.values()))), "| GPL, LGPL or none:", bad)
sys.exit(bool(bad))'
}
app=$($tools/fresh-app.sh make $tmp $replay)
# They do not depend on each other, so they run side by side.
parts=(part_program part_tests part_debug_draws part_chains part_launches); pids=()
for part in $parts; do ( trap - EXIT; $part ) > $tmp/$part.log 2>&1 & pids+=($!); done
bad=()
for i in {1..$#parts}; do
  wait $pids[i] || bad+=($parts[i])
  cat $tmp/$parts[i].log
done
(( $#bad == 0 )) || fail "$bad"
sleep 2 # a crash report is written a moment later
new=$(comm -13 <(print -r -- $before) <(crashes))
[[ -z $new ]] || fail "crash reports: $new"
print "0 crash reports"
print "PASSED P2.1"
