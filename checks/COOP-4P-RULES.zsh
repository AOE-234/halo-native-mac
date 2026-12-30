#!/bin/zsh
# Check for 3 and 4 players in campaigns, for going on together from a saved game (the `goes-on` rules) and Spartan Ops (crates/hn-coop, convert/coop.py), and for the converter's status
# flags, waiting loops and PAUSE. Exit 0 means everything below passed. Nothing here runs a game or is expected to crash.
# usage: checks/COOP-4P-RULES.zsh          under a minute
#        checks/COOP-4P-RULES.zsh full     also converts and compiles all seven engines whole (15 minutes), into a private folder
# Only build/coop-4p/check.log is kept. The archives in build/*-objs are not touched.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
if [[ -z ${HN_LOGGED:-} ]]; then
  mkdir -p $main/build/coop-4p
  HN_LOGGED=1 ${0:A} "$@" 2>&1 | tee $main/build/coop-4p/check.log
  exit 0
fi
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH" PYTHONDONTWRITEBYTECODE=1 CARGO_NET_OFFLINE=true
halo="$HOME/Desktop/Projects/Halo"
game="$halo/Library/Halo The Master Chief Collection"
python=(uv run --offline --no-project --quiet --with unicorn==2.1.4 --with capstone==5.0.9 --with pefile==2024.8.26 python)
rules=crates/hn-coop/rules.txt
cd $here
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
archives() { stat -f '%N %z %m' $main/build/*-objs/**/*.a }
stood=$(archives)
mkdir -p $main/build/coop-4p-test
work=$(mktemp -d $main/build/coop-4p-test/check.XXXXXX)
trap 'rm -rf $work; rmdir $main/build/coop-4p-test 2>/dev/null || true' EXIT
export CARGO_TARGET_DIR=$work/target
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(clang --version | head -1)"

part_converter() {
  step "ruff, ty, the scan for one game's numbers, the converter's own tests"
  ruff check --no-cache convert
  local libraries=$($python -c 'import capstone, pathlib; print(pathlib.Path(capstone.__file__).parents[1])')
  ty check --error-on-warning --extra-search-path $libraries --extra-search-path convert --extra-search-path convert/tests convert
  python3 tools/halo3-only/scan.py .
  $python -m unittest discover -s convert/tests 2>&1 | tail -3
}
part_crate() {
  step "hn-coop: format, clippy, tests, licences"
  # Until the integrator adds the crate to the workspace, a copy of Cargo.toml has it.
  local ws=$work/ws crate
  mkdir -p $ws/crates $ws/offline
  cp Cargo.toml Cargo.lock $ws/
  grep -qE '^ *"crates/hn-coop"' Cargo.toml || sed 's|^members = \[|&\n    "crates/hn-coop",|' Cargo.toml > $ws/Cargo.toml
  for crate in crates/*(/) offline/*(/); do ln -s $here/$crate $ws/$crate; done
  cd $ws
  cargo fmt -p hn-coop -- --check
  cargo clippy -q -p hn-coop --all-targets -- -D warnings
  cargo test -q -p hn-coop 2>&1 | grep 'test result' | head -1 | tee $work/tests
  grep -qE 'ok\. 11 passed; 0 failed' $work/tests || fail "tests are missing or failed"
  cargo build -q -p hn-coop
  local names=$(nm $CARGO_TARGET_DIR/debug/libhn_coop.rlib 2>/dev/null)
  grep -q ' T _hn_coop_large_group$' <<< $names || fail "hn-coop does not have hn_coop_large_group"
  ! grep -qE ' U _(socket|connect)(\$|$)' <<< $names || fail "a network function"
  local tree=$(cargo tree -p hn-coop -e normal,build --prefix none --no-dedupe --format '{p}|{l}' | sed 's/ (.*|/|/' | sort -u)
  print -r -- $tree
  ! grep -vE '^hn-(abi|coop) |^libc .*\|MIT OR Apache-2.0$' <<< $tree || fail "a crate that is not expected"
  cd $here
  ! grep -rnwE 'L?GPL|GNU (Lesser )?General Public' crates/hn-coop convert --include='*.rs' --include='*.py' --include='*.txt' --include='*.h' || fail "GPL or LGPL"
}
part_same() {
  step "the list has every rule of Halo Couch's coop.rs, and beside them only the four for going on together"
  $python - $rules "$halo/work/rust/host/src/coop.rs" <<'END'
import pathlib, re, sys
sys.path.insert(0, "convert")
import coop
text = pathlib.Path(sys.argv[2]).read_text()
local = re.search(r"const LOCAL: &\[u8\] = &\[([^\]]*)\]", text)[1]
def numbers(t):
    return bytes(int(x, 0) for x in re.findall(r"0x[0-9a-f]+|\d+", t))
def value(t):
    again = re.match(r"\[(\w+); (\d+)\]", t)
    return numbers(local) if t == "LOCAL" else numbers(again[1]) * int(again[2]) if again else numbers(t)
theirs = {}
for title, body in re.findall(r'"(halo\w+)" => &\[(.*?)\],\n\s*(?="halo|_ =>)', text, re.S):
    for rva, stock, large in re.findall(r"\(\s*(0x[0-9a-f]+),\s*&(\[[^\]]*\]),\s*(?:&(?=\[))?(\[[^\]]*\]|LOCAL),?\s*\)", body):
        theirs[title + ".dll", int(rva, 16)] = (value(stock), value(large))
ours = {(name, r.rva): (r.stock, r.large) for name, (_, rules) in coop.read(pathlib.Path(sys.argv[1])).items() for r in rules if r.ask == coop.ASK}
on = [name for name, (_, rules) in coop.read(pathlib.Path(sys.argv[1])).items() for r in rules if r.ask != coop.ASK]
print(f"{len(theirs)} there, {len(ours)} here, and going on together: {on}")
sys.exit(ours != theirs or len(ours) != 12 or on != ["halo3.dll", "halo3odst.dll", "haloreach.dll", "halo4.dll"])
END
}
part_real() {  # one DLL
  step "$1: both forms of every function, converted, compiled and run next to Unicorn; every wrong byte refused"
  $python convert/tests/coop_real.py $rules "$game" $work/real $1.dll
}
part_refused() {
  step "the whole converter refuses each game's file when one byte of a rule is another, and leaves nothing"
  local name code
  for name in halo1 halo2 halo3 halo3odst haloreach halo4; do
    # The same list, with the first byte of this game's last rule changed.
    $python - $rules $name.dll > $work/$name.txt <<'END'
import pathlib, sys
sys.path.insert(0, "convert")
import coop
(sha, rules) = coop.read(pathlib.Path(sys.argv[1]))[sys.argv[2]]
r = rules[-1]
print(f"[{sys.argv[2]} {sha}]\n{r.rva:x} {bytes([r.stock[0] ^ 1, *r.stock[1:]]).hex()} {r.large.hex()} wrong on purpose")
END
    code=0; $python convert/engine.py --out $work/refused --jobs 1 --coop $work/$name.txt "$game/$name/$name.dll" > $work/$name.out 2>&1 || code=$?
    print "exit $code, $(<$work/$name.out)"
    [[ $code == 1 && $(<$work/$name.out) == "coop: $name.dll: at 0x"*"the file has"* && ! -e $work/refused ]] || fail "$name was not refused"
  done
}
part_full() {
  step "all seven engines whole, with tools/relift-coop-engines.zsh"
  mkdir $work/full
  tools/relift-coop-engines.zsh $work/full
}

parts=(converter crate same refused "real halo1" "real halo2" "real halo3" "real halo3odst" "real haloreach" "real halo4")
[[ ${1:-} != full ]] || parts+=(full)
started=()
for k in {1..$#parts}; do
  part_${=parts[k]} > $work/$k.log 2>&1 &
  started+=($!)
done
ended=0
for k in {1..$#parts}; do
  wait $started[k] || { ended=1; print "FAILED PART: $parts[k]" }
  cat $work/$k.log
done
(( ended == 0 )) || fail "see above"
[[ $(archives) == $stood ]] || print "note: another job wrote to build/*-objs meanwhile; this check does not"
sleep 5  # macOS writes crash reports a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new crash reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(code|hn|native|clang|rustc|cargo|python|ld|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "COOP-4P-RULES PASSED${1:+ ($1)}, in $SECONDS s"
