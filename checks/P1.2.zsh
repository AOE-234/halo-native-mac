#!/bin/zsh
# Check for P1.2, exceptions and setjmp (docs/plan.md, M1). Exit 0 means everything below passed.
# usage: checks/P1.2.zsh [WORK_DIR]      WORK_DIR/target is the Cargo target
#        HN_PARTS="rules lab": only these parts, which is never a pass
# About a minute. Nothing here is expected to crash: a throw that nobody may catch ends with a sentence and exit code 70.
# Not done here, on the player's 7:24 PM order of 24 December 2026: 100,000 throws (10,000 instead) and the speed of 24 functions.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
out=${1:-$main/build/p1-2}; mkdir -p $out/logs; out=${out:A}
lock="$HOME/bin/build-lock.zsh"
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  exec "$lock" --slot --max 3 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} $out
fi

export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH" PYTHONDONTWRITEBYTECODE=1 CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=$out/target
game="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
dlls=($game/halo3/halo3.dll $game/MCC/Binaries/Win64/bink2w64.dll $game/halo3/waves/{L360,Q10,WaveShell-Xbox,WavesLibDLL}.dll)
python=(uv run --offline --no-project --quiet --with unicorn==2.1.4 --with capstone==5.0.9 --with pefile==2024.8.26 python)
bin=$main/build/toolchain/bin
cd $here
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
tmp=$(mktemp -d); trap 'rm -rf $tmp' EXIT
print "commit $(git rev-parse HEAD), $(git status --porcelain | wc -l | tr -d ' ') uncommitted paths, $(clang --version | head -1)"

# Until the integrator adds the crate to the workspace, a copy of Cargo.toml has it.
work=$here
if ! grep -qE '^ *"crates/hn-eh"' Cargo.toml; then
  work=$tmp/ws; mkdir -p $work/crates $work/offline
  sed 's|# "crates/hn-eh",|"crates/hn-eh",|' Cargo.toml > $work/Cargo.toml
  cp Cargo.lock $work/
  for crate in crates/*(/) offline/*(/); do ln -s $here/$crate $work/$crate; done
fi

# Every function in these objects has unwind data.
unwind_data() {
  python3 -I - $* <<'END'
import re, subprocess, sys
functions = entries = 0
for f in sys.argv[1:]:
    sections = subprocess.run(["otool", "-l", f], capture_output=True, text=True, check=True).stdout
    size = re.search(r"sectname __compact_unwind\n.*\n +addr .*\n +size (0x[0-9a-f]+)", sections)
    here = {x.split()[-1] for x in subprocess.run(["nm", f], capture_output=True, text=True, check=True).stdout.splitlines() if re.search(r" [Tt] _[fg]_[0-9a-f]+$", x)}
    count = int(size[1], 16) // 32 if size else 0
    functions, entries = functions + len(here), entries + count
    if count < len(here):
        sys.exit(f"{f}: {len(here)} functions, unwind data for {count}")
print(f"{functions} functions in {len(sys.argv) - 1} objects, unwind data for {entries}")
sys.exit(not functions)
END
}

part_rules() {
  step "ruff, ty, the scan for one game's numbers, the converter's own tests"
  ruff check --no-cache convert
  libraries=$($python -c 'import capstone, pathlib; print(pathlib.Path(capstone.__file__).parents[1])')
  ty check --error-on-warning --extra-search-path $libraries --extra-search-path convert convert
  python3 tools/halo3-only/scan.py .
  $python -m unittest discover -s convert/tests 2>&1 | tail -3
  step "rules that keep std::terminate out (plan 1.2)"
  python3 -I - <<'END'
import pathlib, re, sys
bad = []
for f in pathlib.Path("crates").rglob("*.s"):
    lines = [x.split("//")[0].strip() for x in f.read_text().splitlines()]
    starts = [k for k, x in enumerate(lines) if re.fullmatch(r"(_\w+|\\name):", x)]
    opens = {"PUSH", ".cfi_startproc"}
    bad += [f"{f}: {lines[k]} has no .cfi lines" for k in starts if lines[k + 1] not in opens]
    if "\n".join(lines).count(".cfi_startproc") < 1 or not starts:
        bad.append(f"{f}: nothing to look at")
    print(f"{f}: {len(starts)} labels, all with .cfi lines" if not bad else bad)
looked = 0
for f in pathlib.Path("crates").rglob("*.rs"):
    text = f.read_text()
    for m in re.finditer(r'extern "C" fn (\w+)[^;{]*\{', text):
        looked, depth, end = looked + 1, 1, m.end()
        while depth and end < len(text):
            depth += {"{": 1, "}": -1}.get(text[end], 0)
            end += 1
        if re.search(r"\b(call_guest|call_guest_at|enter_guest|hn_call_guest|hn_dispatch)\s*\(", text[m.end():end]):
            bad.append(f'{f}: {m[1]} calls the game and is a plain extern "C"')
print(f'{looked} plain extern "C" functions in Rust, none calls the game' if not bad else "\n".join(bad))
if "-fexceptions" not in pathlib.Path("convert/compile.py").read_text() or '"-fexceptions"' not in pathlib.Path("crates/hn-win32/build.rs").read_text():
    bad.append("C without -fexceptions")
sys.exit(bool(bad))
END
}

lab_run() {  # what every build of the test DLLs has to do
  local lab=$out/target/$1/examples/eh_lab name code
  for name in language windows; do
    timeout 20 $lab $tmp/lab $name > $tmp/$name || fail "$name: exit $?"
  done
  diff $tmp/language.expected $tmp/language || fail "C++: other answers than Apple's clang"
  diff convert/tests/win/windows.expected $tmp/windows || fail "__try, setjmp and library errors: other answers"
  print "$(wc -l < $tmp/language | tr -d ' ') answers as Apple's clang, $(wc -l < $tmp/windows | tr -d ' ') as Microsoft's documentation"
  timeout 40 $lab $tmp/lab chain 10000 || fail "the mixed frames"
  for name what in \
    nobody "nobody catches a C++ exception of type .?AUError@@" \
    nothing_to_throw "\`throw;\` at throws.dll" \
    broken_promise "nobody catches a C++ exception" \
    out_of_clean_up "would leave clean-up code" \
    old_jump "longjmp at windows.dll" \
    raises "nobody catches exception 0xe0000009" \
    end_of_the_stack "the macOS stack ends after"; do
    code=0; timeout 20 $lab $tmp/lab bad $name > /dev/null 2> $tmp/err || code=$?
    print "exit $code, $(<$tmp/err)"
    [[ $code == 70 && $(<$tmp/err) == "stop 70: "*"$what"* && $(wc -l < $tmp/err) -eq 1 ]] || fail $name
  done
}
lab_link() {  # debug or release, then a word for the linker
  local args=(-Cmetadata=$(cat $tmp/lab/c/*/*.o | shasum | cut -c1-16)) object
  [[ -z ${2:-} ]] || args+=(-Clink-arg=$2)
  for object in $tmp/lab/c/*/*.o; do args+=(-Clink-arg=$object); done
  (cd $work; cargo rustc -p hn-eh --example eh_lab --features lab ${${1:#debug}:+--release} -- $args 2>&1 | tail -1)
}
part_lab() {
  step "format, clippy, tests"
  (cd $work
    cargo fmt -p hn-eh -- --check
    cargo clippy -p hn-eh --all-targets --features lab -- -D warnings 2>&1 | tail -1
    timeout 100 cargo test -p hn-eh 2>&1 | grep -E '^test |FAILED|panicked|^error' | tee $tmp/tests)
  ! grep -qE 'FAILED|panicked|^error' $tmp/tests || fail "a test"
  [[ $(grep -c '^test .* ok$' $tmp/tests) -ge 5 ]] || fail "tests are missing"

  step "two Windows DLLs from our own source, converted like an engine"
  local lab=$tmp/lab n dll; mkdir $lab
  library() { print -l "LIBRARY $1.dll" EXPORTS "${@:2}" > $lab/$1.def; $bin/llvm-dlltool -m i386:x86-64 -d $lab/$1.def -l $lab/$1.lib }
  library report report call_back
  library VCRUNTIME140 __CxxFrameHandler3 __C_specific_handler _CxxThrowException __intrinsic_setjmp longjmp __std_terminate
  library KERNEL32 RaiseException AddVectoredExceptionHandler RemoveVectoredExceptionHandler RtlCaptureContext RtlLookupFunctionEntry RtlVirtualUnwind
  library MSVCP140 '"?_Xlength_error@std@@YAXPEBD@Z"' '"?_Xout_of_range@std@@YAXPEBD@Z"' '"?_Xbad_function_call@std@@YAXXZ"' '"?_Xbad_alloc@std@@YAXXZ"' '"?uncaught_exception@std@@YA_NXZ"'
  for n in throws windows; do
    clang++ --target=x86_64-pc-windows-msvc -std=c++20 -O2 -fexceptions -fcxx-exceptions -fms-extensions -fno-builtin -fno-stack-protector \
      -mno-stack-arg-probe -w -c convert/tests/win/$n.cpp -o $lab/$n.obj
    $bin/lld-link /nologo /Brepro /dll /noentry /base:0x180000000 /out:$lab/$n.dll $lab/$n.obj $lab/*.lib
  done
  $python convert/engine.py --out $lab/c --jobs 1 $lab/throws.dll $lab/windows.dll | cut -c1-120
  print '#include <cstdio>\nextern "C" {\nvoid report(const char *w, long long a, long long b) { printf("%s %lld %lld\\n", w, a, b); }
int call_back(int (*f)(int), int n) { return f(n); }\nvoid language();\n}\nint main() { language(); }' > $lab/native.cpp
  clang++ -std=c++20 -O2 -w $lab/native.cpp convert/tests/win/throws.cpp -o $lab/native
  $lab/native > $tmp/language.expected

  step "without ThinLTO"
  python3 convert/compile.py --include crates/hn-abi/include $lab/c/*(/)
  unwind_data $lab/c/*/(code|handlers)_*.o
  lab_link debug; lab_run debug
  step "with ThinLTO, as a release build"
  python3 convert/compile.py --include crates/hn-abi/include --flag=-flto=thin $lab/c/*(/)
  lab_link release -flto=thin; lab_run release

  step "licences and libraries"
  (cd $work; cargo tree -p hn-eh -e normal,build --prefix none --no-dedupe --format '{p}|{l}') | sort -u | sed 's/ (.*|/|/' | tee $tmp/tree
  ! grep -vE '^hn-(abi|eh|image) |^libc .*\|MIT OR Apache-2.0$' $tmp/tree || fail "a crate that is not expected"
  ! grep -rnwE 'L?GPL|GNU (Lesser )?General Public' crates/hn-eh convert --include='*.rs' --include='*.py' --include='*.cc' --include='*.h' || fail "GPL or LGPL"
  ! otool -L $out/target/debug/examples/eh_lab | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' || fail "a library that is not macOS's own"
  [[ $(lipo -archs $out/target/debug/examples/eh_lab) == arm64 ]] || fail "not arm64 only"
  no_network $out/target/debug/examples/eh_lab || fail "a way to the network"
}

part_engine() {
  step "every function of halo3.dll and its companions, with the referee's hooks and the group rule"
  # The crate that owns the rule also has its place and first bytes.
  local source=crates/hn-h3/src/group.rs
  local place=$(sed -n 's/^pub const PLACE: u32 = \(0x[0-9a-f]*\);.*/\1/p' $source)
  local bytes=$(sed -n 's/^pub const STARTS_WITH: \[u8; [0-9]*\] = \[\(.*\)\];.*/\1/p' $source | sed 's/0x//g; s/[, ]//g')
  # Side by side, 8 processes in all. The number behind each companion is its image slot, as when one run converts them all.
  $python convert/engine.py --out $tmp/engines --hooks referee/hooks/halo3.toml --rule "halo3.dll:hn_h3_group_rule=$place:$bytes" --jobs 6 "$dlls[1]=0" > $tmp/converted &
  local engine=$! companions=() n
  for n in {2..$#dlls}; do companions+=("$dlls[n]=$((n - 1))"); done
  $python convert/engine.py --out $tmp/engines --jobs 2 $companions > $tmp/converted-too
  wait $engine
  python3 -I - $tmp/engines <<'END'
import json, pathlib, re, sys
total = 0
for f in sorted(pathlib.Path(sys.argv[1]).glob("*/manifest.json")):
    m = json.loads(f.read_text())
    text = "".join(c.read_text() for c in sorted(f.parent.glob("handlers_*.cc")))
    records, base = text.count("hn_eh_function E_="), int(m["base"], 16)
    ways = {int(x, 16) - base for x in re.findall(r"case (0x[0-9a-f]+)ULL:goto L_", "\n".join(x for x in text.split("\n") if x.startswith("if(e_.resume)")))}
    lost = [x for x in m["code_addresses_inside_functions"] if int(x, 16) not in ways]
    e = m["exceptions"]
    total += records
    print(f'{m["image"]}: {m["functions"]} functions, {m["unconverted"]} unconverted, {e}, {records} as C++, {len(ways)} ways back, {len(lost)} not covered, {m["hooks"]} hooks')
    if m["unconverted"] or m["untraced_jumps"] or m["left_out"] or lost or records != e["cxx"] + e["seh"] + e["setjmp"]:
        sys.exit("not as it should be")
    if m["image"] == "halo3.dll" and (len(m["handlers"]), e["cxx"], e["seh"], m["hooks"]) != (814, 801, 13, 10):
        sys.exit("halo3.dll has 801 + 13 handler functions, 9 hooks and 1 rule")
print(total, "functions with handlers or setjmp")
END
  python3 convert/compile.py --include crates/hn-abi/include --jobs 8 --only 'handlers*' $tmp/engines/*(/)
  unwind_data $tmp/engines/*/handlers_*.o
  local rule=$(grep -l 'hn_h3_group_rule(' $tmp/engines/halo3/*.c)
  python3 convert/compile.py --include crates/hn-abi/include --only ${${rule:t}:r} $tmp/engines/halo3
  nm ${rule:r}.o | grep -q ' U _hn_h3_group_rule$' || fail "nothing calls the group rule"
  print "the group rule stands in for the function at $place (${rule:t})"
}

part_refusal() {
  step "a rule with one wrong byte is refused"
  local place=$(sed -n 's/^pub const PLACE: u32 = \(0x[0-9a-f]*\);.*/\1/p' crates/hn-h3/src/group.rs)
  $python - $dlls[1] $place <<'END'
import sys
sys.path.insert(0, "convert")
import hooks, image
img, rva = image.Image(sys.argv[1]), int(sys.argv[2], 16)
right = bytes(img.file_bytes(rva, 4))
for n in range(5):
    wrong = bytes(b ^ (k == n) for k, b in enumerate(right))
    try:
        hooks.rule(f"name={rva:#x}:{wrong.hex()}", img, {rva}, hooks.Hooks())
    except hooks.BadHook:
        assert n < 4
    else:
        assert n == 4
print("4 of 4 refused, the right one taken")
END
}

parts=(${=HN_PARTS:-rules lab engine refusal}) started=()
for part in $parts; do
  part_$part > $tmp/$part.log 2>&1 &
  started+=($!)
done
ended=0
for k in {1..$#parts}; do
  wait $started[k] || { ended=1; print "FAILED PART: $parts[k]" }
  cat $tmp/$parts[k].log
done
(( ended == 0 )) || fail "see above"
step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|eh_lab|native|clang|rustc|cargo|python|ld|lld|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
if [[ -z ${HN_PARTS:-} ]]; then print "P1.2 PASSED"; else print "only a part was run: $HN_PARTS"; fi
